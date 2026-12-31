//! Shared by input logs, checkpoints, admission, recordings and settlement.
//! Only effective race settings belong here. Component revisions describe
//! changes in algorithm semantics that cannot be inferred from data.
use crate::{
    host::inputs::{Policy, Roster},
    EquipmentItem, Era, Race, RaceMode, SpeedGrade,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Speed input timing, boost eligibility, team slot locks and charger catch-up.
pub const PHYSICS_REVISION: u16 = 8;
/// Revision 3 clears the nonclassic drift tail even on separating overlaps.
pub const CONTACT_REVISION: u16 = 3;
/// Separate use and swap, resolve each cube and preserve aim order in ordinary P3563 rooms.
pub const ITEM_REVISION: u16 = 51;
/// Revision 2 separates team item victories from the speed points table.
pub const TEAM_REVISION: u16 = 2;
pub const TEAM_POINTS: [u8; 8] = [10, 8, 6, 5, 4, 3, 2, 1];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleSource {
    Legacy {
        character: String,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        kart_id: Option<u16>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        character_id: Option<u16>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        goggle: Option<EquipmentItem>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        head_band: Option<EquipmentItem>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        balloon: Option<EquipmentItem>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        pet_id: Option<u16>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        flying_pet_id: Option<u16>,
    },
    ContentV1 {
        driving_profile: u16,
        room_rules: [u8; 32],
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRules {
    pub revision: u16,
    pub ids: Vec<u8>,
    pub points: [u8; 8],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRules {
    pub revision: u16,
    pub seed: u32,
    /// The display can independently check the exact ordered pickup layout.
    pub layout: [u8; 32],
    /// Layout, launch parameters, boost durations, tables and motion rules.
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerRules {
    pub kart: String,
    pub source: RuleSource,
    pub era: Era,
    pub vehicle: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchRules {
    /// Ordered seats after the primary. Shared grids retain their original wire bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peers: Vec<PeerRules>,
    pub physics: u16,
    /// The primary vehicle can follow another car. Mixed grids already
    /// require the full field regardless of which seats can draft.
    pub kart_draft: bool,
    pub mode: RaceMode,
    pub speed: SpeedGrade,
    pub era: Era,
    pub kart: String,
    pub source: RuleSource,
    pub tick_ms: u32,
    pub countdown_ms: u32,
    pub laps: u32,
    pub policy: Policy,
    // Require explicit null for disabled features. Never infer them from
    // local settings when a peer omitted a field.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub teams: Option<TeamRules>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub contact: Option<u16>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub items: Option<ItemRules>,
}

impl MatchRules {
    /// A freshly loaded race has no network queue, teams or interactions.
    pub(crate) fn solo(race: &Race) -> Self {
        let ([_, kart, character], laps) = race.selection();
        let source = if let Some(c) = race.content() {
            RuleSource::ContentV1 {
                driving_profile: c.inputs.vehicle.profile.revision(),
                room_rules: c.identity.room_rules,
            }
        } else {
            RuleSource::Legacy {
                character: character.clone(),
                kart_id: race.loadout.kart_item_id,
                character_id: race.loadout.rider.character,
                goggle: race.loadout.goggle.clone(),
                head_band: race.loadout.head_band.clone(),
                balloon: race.loadout.balloon.clone(),
                pet_id: race
                    .equipment
                    .as_ref()
                    .and_then(|gear| gear.pet.as_ref())
                    .map(|pet| pet.id),
                // The vehicle digest already binds the applied driving packet.
                // Distinct pets may nevertheless have identical driving stats.
                flying_pet_id: race
                    .equipment
                    .as_ref()
                    .and_then(|gear| gear.flying_pet.as_ref())
                    .map(|pet| pet.id),
            }
        };
        Self {
            peers: vec![],
            physics: PHYSICS_REVISION,
            kart_draft: race
                .legacy()
                .ok()
                .and_then(|legacy| legacy.preparation.as_ref())
                .and_then(|cache| cache.driving_parameters())
                .and_then(|(spec, _)| spec["draftTick"].as_f64())
                .is_some_and(|ms| ms >= 1.),
            mode: race.mode,
            speed: race.speed,
            era: race.era,
            kart: kart.clone(),
            source,
            tick_ms: crate::TICK_MS,
            countdown_ms: openkart_race_engine::GRID_COUNTDOWN_MS,
            laps,
            policy: Policy {
                ahead: 0,
                hold_steps: 0,
            },
            teams: None,
            contact: None,
            items: None,
        }
    }

    pub(crate) fn with_grid(mut self, roster: &Roster, policy: Policy) -> Self {
        self.policy = policy;
        self.teams = roster.teams().map(|ids| TeamRules {
            revision: TEAM_REVISION,
            ids: ids.to_vec(),
            points: TEAM_POINTS,
        });
        self
    }

    /// Compact UTF-8 JSON in declaration order. No maps or floating-point
    /// fields. Hash the entire typed value, never the peer's original bytes.
    pub fn digest(&self) -> [u8; 32] {
        Sha256::new()
            .chain_update(b"openkart.match/1\0")
            .chain_update(serde_json::to_vec(self).expect("serializable match rules"))
            .finalize()
            .into()
    }

    /// Compare typed data first. Only compute a diagnostic path on failure,
    /// so adding a rule never requires editing a second comparison list.
    pub fn validate(&self, other: &Self) -> Result<(), String> {
        if self == other {
            return Ok(());
        }
        fn difference(a: &serde_json::Value, b: &serde_json::Value, mut path: String) -> String {
            if let (Some(left), Some(right)) = (a.as_object(), b.as_object()) {
                for (key, value) in left {
                    if let Some(peer) = right.get(key) {
                        if peer != value {
                            path.push('.');
                            path.push_str(key);
                            return difference(value, peer, path);
                        }
                    }
                }
            }
            path
        }
        let field = difference(
            &serde_json::to_value(self).unwrap(),
            &serde_json::to_value(other).unwrap(),
            "rules".into(),
        );
        Err(format!("Incompatible {field}"))
    }
}

#[cfg(test)]
pub(crate) fn sample(policy: Policy) -> MatchRules {
    MatchRules {
        peers: vec![],
        physics: PHYSICS_REVISION,
        kart_draft: false,
        mode: RaceMode::TimeAttack,
        speed: SpeedGrade::Standard,
        era: Era::Modern,
        kart: "box".into(),
        source: RuleSource::ContentV1 {
            driving_profile: 1,
            room_rules: [42; 32],
        },
        tick_ms: crate::TICK_MS,
        countdown_ms: openkart_race_engine::GRID_COUNTDOWN_MS,
        laps: 1,
        policy,
        teams: None,
        contact: None,
        items: None,
    }
}

#[test]
fn published_component_revisions() {
    assert_eq!(ITEM_REVISION, 51);
    assert_eq!(PHYSICS_REVISION, 8);
    assert_eq!(CONTACT_REVISION, 3);
    assert_eq!(TEAM_REVISION, 2);
}

#[cfg(all(test, unix))]
#[test]
fn grid_manifest_retains_selected_mode_and_rules_when_contact_is_enabled() -> Result<(), String> {
    use crate::{
        authority::Limits,
        host::inputs::{Entry, ParticipantId, RaceId, VehicleId},
        PreparedRace,
    };

    let (_dir, path) = crate::world_session::content::fixture();
    let collection = openkart_content::Collection::open(&path).unwrap();
    let seats = Roster::new(
        RaceId(42),
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 10),
            })
            .collect(),
    )?;
    let policy = Policy {
        ahead: 2,
        hold_steps: 1,
    };
    let limits = Limits {
        loading_steps: 10,
        grace_steps: 10,
        first_finish_steps: None,
        finish_steps: 500,
    };
    for (mode, team) in [
        (RaceMode::SpeedSolo, false),
        (RaceMode::SpeedTeam, true),
        (RaceMode::ItemSolo, false),
        (RaceMode::ItemTeam, true),
    ] {
        let mut race =
            PreparedRace::static_driver(&collection, "ring", "box", "pilot", false, mode)?;
        let roster = if team {
            seats.clone().with_teams(vec![2, 1])?
        } else {
            seats.clone()
        };
        let mut expected = MatchRules {
            mode,
            kart: race.0.selection().0[1].clone(),
            source: RuleSource::ContentV1 {
                driving_profile: 1,
                room_rules: race.content_identity().unwrap().1.room_rules,
            },
            teams: team.then(|| TeamRules {
                revision: TEAM_REVISION,
                ids: vec![2, 1],
                points: TEAM_POINTS,
            }),
            ..sample(policy)
        };
        let mut grid = race.authority(roster, policy, limits)?;
        assert_eq!(grid.manifest().rules, expected);
        grid.enable_car_contact()?;
        expected.contact = Some(CONTACT_REVISION);
        assert_eq!(grid.manifest().rules, expected);
    }
    Ok(())
}

#[test]
fn item_revision_rejects_older_rules() {
    let mut current = sample(Policy {
        ahead: 1,
        hold_steps: 1,
    });
    current.mode = RaceMode::ItemSolo;
    current.items = Some(ItemRules {
        revision: ITEM_REVISION,
        seed: 42,
        layout: [0; 32],
        digest: [0; 32],
    });
    let mut previous = current.clone();
    for revision in 0..ITEM_REVISION {
        previous.items.as_mut().unwrap().revision = revision;
        assert_eq!(
            current.validate(&previous),
            Err("Incompatible rules.items.revision".into())
        );
        assert_ne!(current.digest(), previous.digest());
    }
}

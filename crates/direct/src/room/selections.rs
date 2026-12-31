//! Collect each driver’s race equipment before constructing the shared grid.
//! The ordinary manifest check and ticket rotation still happen after loading.
use super::*;
use tokio::sync::mpsc::Receiver;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub kart: Option<String>,
    pub character: Option<String>,
    pub rider_color: Option<u32>,
    #[serde(default)]
    pub equipment: RaceEquipmentSelection,
}

impl Choice {
    fn valid(&self) -> bool {
        [&self.kart, &self.character]
            .into_iter()
            .flatten()
            .all(|s| {
                !s.strip_prefix("kart_/").unwrap_or(s).is_empty()
                    && s.len() <= 128
                    && !matches!(s.as_str(), "." | "..")
                    && !s
                        .strip_prefix("kart_/")
                        .unwrap_or(s)
                        .contains(['/', '\\', ':'])
                    && !s.chars().any(char::is_control)
            })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pick {
    seat: u8,
    token: Token,
    choice: Choice,
}

impl Pick {
    fn allowed(&self, tickets: &[Ticket], viewer: &Ticket) -> bool {
        let ticket = match self.seat.checked_sub(1) {
            Some(i) => tickets.get(usize::from(i)),
            None => Some(viewer),
        };
        ticket.is_some_and(|t| t.owns(self.seat, &self.token)) && self.choice.valid()
    }
}

impl Rules {
    fn apply_choices(&mut self, count: u8, choices: &[Choice]) -> Result<(), String> {
        self.validate_grid(count).map_err(|e| e.to_string())?;
        if choices.len() != usize::from(count) || !choices.iter().all(Choice::valid) {
            return Err("Invalid room driver selections".into());
        }
        let base = self.rider.take().unwrap_or_default();
        let rows = self.riders.get_or_insert_with(|| vec![base; choices.len()]);
        for (row, choice) in rows.iter_mut().zip(choices) {
            let mut gear = choice.equipment.clone();
            if row.kart.is_some() && row.kart != choice.kart {
                // Never fit the original kart's build to a host-specified replacement.
                gear.kart_item_id = None;
                gear.factory_abilities = None;
                gear.classic_progression = None;
                gear.classic_coating_slot = None;
                gear.xun_progression = None;
                gear.x_v1_parts = None;
                gear.xun_parts = None;
                gear.plant_parts = None;
                gear.exceed = None;
            }
            if row.character.is_some() {
                gear.character_id = None;
            }
            if let Some(host) = row.equipment.take() {
                gear = gear.overlay(*host);
            }
            row.equipment = (gear != RaceEquipmentSelection::default()).then(|| Box::new(gear));
            row.rider_color = row.rider_color.or(choice.rider_color);
            if row.kart.is_none() {
                row.kart.clone_from(&choice.kart);
            }
            if row.character.is_none() {
                row.character.clone_from(&choice.character);
            }
        }
        Ok(())
    }

    /// Resolve the whole field before selecting the local display vehicle.
    /// Do not read a local profile for spectators, fixed rooms or retries.
    pub fn select_drivers(
        &mut self,
        addr: &str,
        file: &Path,
        pin: &str,
        saved: impl FnOnce() -> Result<Choice, String>,
    ) -> Result<(), String> {
        let mut invite = Invite::load(file)?;
        let Some(choices) = invite.choices.take() else {
            return Ok(());
        };
        if transport::fingerprint(&invite.cert) != pin || invite.seat > invite.count {
            return Err(transport::invalid_invitation());
        }
        self.validate_grid(invite.count)
            .map_err(|e| e.to_string())?;
        if !choices.is_empty() {
            return self.apply_choices(invite.count, &choices);
        }
        let choice = if invite.seat == 0 {
            Choice::default()
        } else {
            saved()?
        };
        if !choice.valid() {
            return Err("Invalid saved kart or character ID".into());
        }
        let pick = Pick {
            seat: invite.seat,
            token: invite.token,
            choice,
        };
        let address = addr.parse().map_err(|_| "Invalid room address")?;
        eprintln!("{}", crate::player_text("waiting_for_loadouts"));
        let choices = runtime()
            .map_err(|e| e.to_string())?
            .block_on(async {
                tokio::time::timeout(
                    TICK * LIMITS.loading_steps + Duration::from_secs(5),
                    transport::select_riders(address, &invite.cert, pin, RaceId(invite.race), pick),
                )
                .await
            })
            .map_err(|_| "Driver selection timed out")?
            .map_err(|e| format!("Driver selection failed: {e}"))?;
        self.apply_choices(invite.count, &choices)?;
        invite.choices = Some(choices);
        invite.save(file).map_err(|e| e.to_string())
    }
}

pub(super) struct Lobby {
    requests: Receiver<(Pick, transport::Pending)>,
    frozen: Option<Vec<u8>>,
}

impl Lobby {
    pub(super) fn new(requests: Receiver<(Pick, transport::Pending)>) -> Self {
        Self {
            requests,
            frozen: None,
        }
    }

    pub(super) fn collect(
        &mut self,
        rules: &Rules,
        race: RaceId,
        tickets: &[Ticket],
        viewer: &Ticket,
    ) -> Outcome<Rules> {
        let mut choices = vec![Choice::default(); tickets.len()];
        let mut waiting: Vec<Option<transport::Pending>> =
            (0..=tickets.len()).map(|_| None).collect();
        let deadline = Instant::now() + TICK * LIMITS.loading_steps;
        while waiting[1..].iter().any(Option::is_none) {
            if Instant::now() >= deadline {
                return Err("Driver selection timed out".into());
            }
            let Ok((pick, pending)) = self.requests.try_recv() else {
                sleep(TICK);
                continue;
            };
            if !pick.allowed(tickets, viewer) {
                pending.reject(&transport::invalid_invitation());
                continue;
            }
            let seat = usize::from(pick.seat);
            if seat > 0 {
                choices[seat - 1] = pick.choice;
            }
            waiting[seat] = Some(pending);
        }
        let mut selected = rules.clone();
        selected.apply_choices(tickets.len() as u8, &choices)?;
        let reply = encode(race, &choices)?;
        for pending in waiting.into_iter().flatten() {
            pending.reply(reply.clone());
        }
        self.frozen = Some(reply);
        Ok(selected)
    }

    pub(super) fn reply_to_late_joiners(&mut self, tickets: &[Ticket], viewer: &Ticket) {
        for _ in 0..8 {
            let Ok((pick, pending)) = self.requests.try_recv() else {
                break;
            };
            if let Some(bytes) = self
                .frozen
                .as_ref()
                .filter(|_| pick.allowed(tickets, viewer))
            {
                pending.reply(bytes.clone());
            } else {
                pending.reject(&transport::invalid_invitation());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_choices_only_fill_missing_fields_on_their_own_seat() -> Outcome<()> {
        let saved = Choice {
            kart: Some("waveX".into()),
            character: Some("brodi".into()),
            rider_color: Some(1),
            equipment: RaceEquipmentSelection {
                pet_id: Some(EquipmentItem::Id(178)),
                balloon_id: Some(EquipmentItem::Id(1)),
                kart_item_id: Some(123),
                ..Default::default()
            },
        };
        let mut rules: Rules = serde_json::from_str(r#"{"rider":{"petId":87},"contact":true}"#)?;
        rules.apply_choices(2, &[saved.clone(), Choice::default()])?;
        assert_eq!(
            (rules.at(0).kart(), rules.at(0).character()),
            ("waveX", "brodi")
        );
        assert_eq!(
            (rules.at(1).kart(), rules.at(1).character()),
            (KART, CHARACTER)
        );
        assert!(rules.contact && rules.rider.is_none());
        let gear = rules.at(0).equipment().unwrap();
        assert_eq!(gear.pet_id, Some(EquipmentItem::Id(87)));
        assert_eq!(gear.balloon_id, Some(EquipmentItem::Id(1)));
        assert_eq!(rules.at(1).equipment().unwrap().balloon_id, None);
        assert_eq!(rules.at(0).rider_color(), Some(1));
        assert!(rules.riders.unwrap().iter().all(|r| r.pet_id == Some(87)));
        let mut fixed: Rules =
            serde_json::from_str(r#"{"riders":[{"kart":"cotton_9th"},{"character":"dao"}]}"#)?;
        fixed.apply_choices(2, &[saved.clone(), saved])?;
        assert_eq!(fixed.at(0).equipment().unwrap().kart_item_id, None);
        assert_eq!(fixed.at(1).equipment().unwrap().kart_item_id, Some(123));
        assert_eq!(
            (fixed.at(0).kart(), fixed.at(0).character()),
            ("cotton_9th", "brodi")
        );
        assert_eq!(
            (fixed.at(1).kart(), fixed.at(1).character()),
            ("waveX", "dao")
        );
        Ok(())
    }
}

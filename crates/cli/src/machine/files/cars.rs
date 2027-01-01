//! The on-disk profile selects the car. Only the garage stores its build.
//! Runtime and API consumers see a resolved selection, including legacy saves.
use super::{check, documents, input, Failure, FileChange, Result};
use crate::{selection::stock_vehicle, Profile, RaceEquipmentSelection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Build {
    pub equipment: RaceEquipmentSelection,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stock_exceed: bool,
}
impl Build {
    fn extract(player: &Profile) -> Result<Option<Self>> {
        let mut fields = serde_json::json!(player.equipment);
        let driver =
            serde_json::json!(stock_vehicle(player.equipment.clone()).map_err(Failure::legacy)?);
        fields
            .as_object_mut()
            .unwrap()
            .retain(|key, _| driver.get(key).is_none());
        if !player.stock_exceed
            && fields
                .as_object()
                .unwrap()
                .keys()
                .all(|key| key == "kartItemId")
        {
            return Ok(None);
        }
        let equipment = serde_json::from_value(fields).map_err(|_| documents::invalid("garage"))?;
        Ok(Some(Self {
            equipment,
            stock_exceed: player.stock_exceed,
        }))
    }
}

type Cars = BTreeMap<String, Build>;

fn location(profile: &Path) -> PathBuf {
    if profile
        .file_name()
        .is_some_and(|n| n == "config.player.json")
    {
        profile.with_file_name("garage.json")
    } else {
        let mut name = profile.as_os_str().to_owned();
        name.push(".garage.json");
        PathBuf::from(name)
    }
}

fn read(path: &Path) -> Result<(Option<Vec<u8>>, Cars)> {
    if check(path, "garage", false)?.is_none() {
        return Ok((None, Cars::new()));
    }
    let bytes = input(path, "garage", None)?;
    let cars: Cars = documents::strict_json(&bytes, "garage")?;
    for build in cars.values() {
        let player = Profile {
            equipment: build.equipment.clone(),
            stock_exceed: build.stock_exceed,
            ..Default::default()
        };
        // Early garages also held paint and tire marks. Accept those fields
        // until the selected car is saved, then keep them on the rider.
        let mut personal = driver(&player)?.equipment;
        personal.color_id = None;
        personal.skid_mark_id = None;
        personal.kart_item_id = None;
        if personal != RaceEquipmentSelection::default()
            || (Build::extract(&player)?.is_none()
                && build.equipment.color_id.is_none()
                && build.equipment.skid_mark_id.is_none())
        {
            return Err(documents::invalid("garage"));
        }
    }
    Ok((Some(bytes), cars))
}

pub(crate) fn cars(profile: &Path) -> std::result::Result<Cars, String> {
    read(&location(profile))
        .map(|(_, cars)| cars)
        .map_err(|e| format!("{}: {}", location(profile).display(), e.message))
}

pub(crate) fn for_kart(profile: &Path, id: &str) -> std::result::Result<Build, String> {
    let mut build = cars(profile)?.remove(id).unwrap_or_default();
    build.equipment.color_id = None;
    build.equipment.skid_mark_id = None;
    Ok(build)
}

// Older partial profiles may select by catalog row alone or inherit the
// config's model. Keep those namespaces distinct from model names.
fn key(player: &Profile) -> String {
    player.kart.clone().unwrap_or_else(|| {
        player
            .equipment
            .kart_item_id
            .map_or_else(|| "@default".into(), |id| format!("@row:{id}"))
    })
}

fn driver(player: &Profile) -> Result<Profile> {
    let mut base = player.clone();
    base.equipment = stock_vehicle(player.equipment.clone()).map_err(Failure::legacy)?;
    if player.kart.is_none() {
        base.equipment.kart_item_id = player.equipment.kart_item_id;
    }
    base.stock_exceed = false;
    Ok(base)
}

fn revision(profile: &[u8], garage: Option<&[u8]>) -> String {
    match garage {
        None => super::revision(profile),
        Some(bytes) => super::revision(&[profile, b"\0garage\0", bytes].concat()),
    }
}

pub(crate) struct Snapshot {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    entries: Cars,
}

impl Snapshot {
    pub(crate) fn open(profile: &Path) -> Result<Self> {
        let path = location(profile);
        let (bytes, entries) = read(&path)?;
        Ok(Self {
            path,
            bytes,
            entries,
        })
    }

    pub(crate) fn revision(&self, profile: &[u8]) -> String {
        revision(profile, self.bytes.as_deref())
    }

    pub(crate) fn resolve(&self, mut profile: Profile) -> Result<Profile> {
        if let Some(build) = self.entries.get(&key(&profile)) {
            profile = driver(&profile)?;
            let mut vehicle = build.equipment.clone();
            if profile.equipment.color_id.is_some() {
                vehicle.color_id = None;
            }
            if profile.equipment.skid_mark_id.is_some() {
                vehicle.skid_mark_id = None;
            }
            profile.equipment = profile.equipment.overlay(vehicle);
            profile.stock_exceed = build.stock_exceed;
        }
        Ok(profile)
    }

    // Change the selected ID before applying any explicit edits, so omitted
    // slots come from the destination car and never from the outgoing one.
    pub(crate) fn select(
        &self,
        profile: &Profile,
        id: Option<String>,
        row: Option<u16>,
    ) -> Result<Profile> {
        let mut selected = driver(profile)?;
        selected.kart = id;
        selected.equipment.kart_item_id = row;
        self.resolve(selected)
    }

    pub(super) fn save(
        self,
        path: &Path,
        before: Option<Vec<u8>>,
        player: &Profile,
        changes: Vec<Value>,
        dry_run: bool,
    ) -> Result<Value> {
        let mut entries = self.entries.clone();
        let raw = before
            .as_deref()
            .map(|b| documents::profile(b, super::PROFILE))
            .transpose()?;
        // A legacy build is imported exactly once, on the first successful save.
        if let Some(old) = &raw {
            if let Some(build) = Build::extract(old)? {
                entries.entry(key(old)).or_insert(build);
            }
        }
        let id = key(player);
        if let Some(build) = Build::extract(player)? {
            entries.insert(id, build);
        } else {
            entries.remove(&id);
        }
        let clean = driver(player)?;
        let after = match &before {
            Some(bytes) if raw.as_ref() == Some(&clean) => bytes.clone(),
            _ => clean.bytes(),
        };
        let changed = entries != self.entries;
        let garage = if changed {
            Some(serde_json::to_vec(&entries).map_err(|_| documents::invalid("garage"))?)
        } else {
            self.bytes.clone()
        };
        if garage.as_ref().is_some_and(|b| b.len() > super::LIMIT) {
            return Err(documents::invalid("garage"));
        }
        let rev = before.as_deref().map(|b| self.revision(b));
        let next = revision(&after, garage.as_deref());
        let mut report = FileChange {
            path,
            field: super::PROFILE,
            before,
            after,
            changes,
        }
        .commit(dry_run, || {
            // The profile lock also serializes garage-only edits. Check the
            // sidecar revision again after acquiring it.
            if read(&self.path)?.0 != self.bytes {
                return Err(super::conflict());
            }
            if changed {
                FileChange {
                    path: &self.path,
                    field: "garage",
                    before: self.bytes,
                    after: garage.unwrap(),
                    changes: vec![],
                }
                .finish(false)?;
            }
            Ok(())
        })?;
        report["revision"] = json!(rev);
        report["resultRevision"] = json!(next);
        if changed {
            report["changed"] = json!(true);
            report["committed"] = json!(!dry_run);
        }
        Ok(report)
    }
}

pub(crate) fn create(path: &Path, profile: &Profile, dry_run: bool) -> Result<Value> {
    let path = std::path::absolute(path).map_err(super::io_error(super::PROFILE))?;
    if check(&path, super::PROFILE, true)?.is_some() {
        return Err(super::io_error(super::PROFILE)(
            std::io::ErrorKind::AlreadyExists.into(),
        ));
    }
    let garage = Snapshot::open(&path)?;
    let resolved = if Build::extract(profile)?.is_some() {
        profile.clone()
    } else {
        garage.resolve(profile.clone())?
    };
    garage.save(
        &path,
        None,
        &resolved,
        vec![json!({"path":"","before":null,"after":resolved})],
        dry_run,
    )
}

pub(crate) fn init(path: &Path, profile: &Profile) -> std::result::Result<(), String> {
    create(path, profile, false).map(|_| ()).map_err(|e| {
        if e.code == "already_exists" {
            "profile already exists (use profile edit or choose a new path)".into()
        } else {
            format!("{}: {}", path.display(), e.message)
        }
    })
}

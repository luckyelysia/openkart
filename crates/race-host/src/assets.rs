pub(crate) use crate::AssetKind;
use crate::{
    discovery::{item_table_base_candidates, item_table_overlay_candidates},
    Region,
};
use openkart_archive::{
    decode_pack_index, pack_mounts, pack_region, rho5_part_name, PackMount, Rho5Archive, RhoArchive,
};
use openkart_resources::parameters::legacy_stock;
use openkart_resources::track_config::P2626_ADVERTISEMENT_COMMON;
use openkart_resources::{
    binary_xml, parse_decimal_number, text_archive_xml, text_xml_root, Reader,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

const PARAMETER_FILES: [&str; 8] = [
    "param@cn.bml",
    "param@cn.eml",
    "param@cn.kml",
    "param@cn.xml",
    "param.bml",
    "param.eml",
    "param.kml",
    "param.xml",
];

pub(crate) fn p2626_crazy_course(base: &str) -> bool {
    matches!(base, "factory_I04" | "world_I03" | "gold_I03" | "ice_I03")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KartLinkedCharacter {
    pub name: String,
    pub animation_type: u8,
    pub always: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct KartPresentationMetadata {
    pub animation_type: u8,
    pub grade: Option<f64>,
    pub hide_character: bool,
    pub fixed_plate_id: Option<u16>,
    pub linked_character: Option<KartLinkedCharacter>,
}

impl AssetKind {
    fn roots(self) -> &'static [&'static str] {
        match self {
            Self::Track => &["track_", "track"],
            Self::Kart => &["kart_", "kart"],
            Self::Character => &["character_", "character"],
        }
    }

    fn matches_root(self, segment: &str) -> bool {
        self.roots()
            .iter()
            .any(|root| segment.eq_ignore_ascii_case(root))
    }

    fn expected_layout(self, id: &str) -> String {
        match self {
            Self::Track => {
                format!("no track.1s or localized track_*.1s under track/{id}/ or track_/{id}/")
            }
            Self::Kart => format!("no model.1s under kart/{id}/ or kart_/{id}/"),
            Self::Character => {
                format!("no model.1s under character/{id}/ or character_/{id}/")
            }
        }
    }
}

#[derive(Clone)]
struct MountInfo {
    file_name: String,
    key: u32,
    mount_path: String,
    media_size: Option<f64>,
    data_hash: Option<u32>,
}

// Every texture lookup tries several localized candidates. Index the
// immutable declaration once, preserving manifest order for equal prefixes.
struct MountIndex {
    rows: Arc<[MountInfo]>,
    prefixes: HashMap<String, Vec<usize>>,
}

impl MountIndex {
    fn new(rows: Arc<[MountInfo]>) -> Self {
        let mut prefixes = HashMap::<String, Vec<usize>>::new();
        for (i, row) in rows.iter().enumerate() {
            prefixes
                .entry(row.mount_path.to_ascii_lowercase())
                .or_default()
                .push(i);
        }
        Self { rows, prefixes }
    }

    fn candidates<'a>(&'a self, path: &'a str) -> impl Iterator<Item = (&'a MountInfo, &'a str)> {
        // Match mount_relative exactly. A directory only matches descendants,
        // and the empty prefix receives the full path after all deeper owners.
        path.rmatch_indices('/')
            .map(|(i, _)| i)
            .filter(|i| *i != 0)
            .chain(std::iter::once(0))
            .flat_map(move |len| {
                let key = path[..len].to_ascii_lowercase();
                let relative = if len == 0 { path } else { &path[len + 1..] };
                self.prefixes
                    .get(&key)
                    .into_iter()
                    .flatten()
                    .map(move |&index| (&self.rows[index], relative))
            })
    }
}

impl From<PackMount<'_>> for MountInfo {
    fn from(mount: PackMount<'_>) -> Self {
        Self {
            file_name: mount.file_name.to_owned(),
            key: mount.key,
            mount_path: mount.mount_path,
            media_size: mount.media_size,
            data_hash: mount.data_hash,
        }
    }
}

pub(crate) struct AssetRead {
    pub(crate) path: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) absence_authoritative: bool,
}

pub(crate) struct ExactPackFile {
    pub bytes: Vec<u8>,
    pub source_kind: &'static str,
    pub source_name: String,
    pub container: String,
    pub authoritative: bool,
}

#[derive(Clone)]
struct Rho5Container {
    name: String,
    archive: Arc<std::sync::Mutex<Rho5Archive>>,
    absence_authoritative: bool,
}

impl Rho5Container {
    // Per-grid readers share the immutable index. Only file cursor access
    // and actual reads need serialization, never a whole seat bootstrap.
    fn reader(&self) -> Result<std::sync::MutexGuard<'_, Rho5Archive>, String> {
        self.archive
            .lock()
            .map_err(|_| "Archive reader failed".into())
    }
}

/// Complete DataPack provenance matching `engine/archive/src/command.rs`:
/// only exact contiguous part counts (`datapack1: 2`, `datapack2: 22`,
/// `datapack3: 32`, `datapack4: 7`) authorize missing-sibling defaults.
pub(crate) fn is_complete_data_pack(name: &str, part_ids: &[u32]) -> bool {
    let expected = match name.to_ascii_lowercase().as_str() {
        "datapack1" => 2usize,
        "datapack2" => 22,
        "datapack3" => 32,
        "datapack4" => 7,
        _ => 0,
    };
    if expected == 0 {
        return false;
    }
    let mut unique = part_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    unique.len() == expected
        && unique
            .iter()
            .enumerate()
            .all(|(index, id)| *id == index as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackIndex {
    P219Cn,
    P872Cn,
    P1141Cn,
    P1243Cn,
    P1616Cn,
    P2626Cn,
    P3563Cn,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LegacyTimeAttack {
    pub(crate) records: &'static str,
    pub(crate) era: crate::Era,
    pub(crate) stock: fn(u16, &str, u8) -> Result<legacy_stock::StockRow, String>,
}

impl PackIndex {
    fn identify(digest: &str, region: &str) -> Self {
        match (digest, region) {
            ("7850d362ea9b67c7a0bc861ccf70915da7d6d5ebdd790bdf37b79aaaf094d15c", "cn") => {
                Self::P219Cn
            }
            ("87d914c04bfaa623d92dec7c4415bd022e8caa58ce19ca934b00bf5545258bf3", "cn") => {
                Self::P872Cn
            }
            ("217dcaa43cad4f03acfa9eafcd48f0b22a957f884d5c27e307e21880dc2fbd65", "cn") => {
                Self::P1141Cn
            }
            ("9ddd7a52f913b79608c35a65fd16187372e978cb37d7111ca1fbcea6d4d6a48d", "cn") => {
                Self::P1243Cn
            }
            ("a6cbe7df36ca99713ac140218d54b092d9270c1e4e1c478930c3912a3f831622", "cn") => {
                Self::P1616Cn
            }
            ("b825fb27a17ed4e4a3d26478fa9f531d11f8028e844b99d1c0a86ba0cb82bda6", "cn") => {
                Self::P2626Cn
            }
            ("a6295409b6f479cac3558e7659cb4d3e23f57d15d297eb1a37e7ff6c4fe64cd1", "cn") => {
                Self::P3563Cn
            }
            _ => Self::Other,
        }
    }
}

// Paths here are the actual winning virtual members, never a logical
// base/overlay selector. A Client pins the mount order, pack and region.
// Keep errors from parsing distinct from I/O errors: discovery ignores the
// former while equipment reports them with the selected path.
#[derive(Clone)]
struct ItemTable {
    raw: Result<Arc<Value>, String>,
    equipment: Result<Arc<Value>, String>,
}

impl ItemTable {
    fn parse(bytes: &[u8], training_kart: Option<&str>) -> Self {
        let parse = |bytes: &[u8]| {
            match training_kart {
                Some(kart) if bytes.starts_with(&[0xff, 0xfe]) => {
                    // Keep linked characters, colors, plates and matching karts in order.
                    openkart_resources::xml_parser::text_xml_filtered(bytes, false, &|node| {
                        match node["name"].as_str() {
                            Some("character" | "color" | "plate") => true,
                            Some("kart") => table_attr(node, "name")
                                .is_some_and(|name| name.trim().eq_ignore_ascii_case(kart)),
                            _ => false,
                        }
                    })
                }
                _ => read_pack_document(bytes),
            }
            .map(Arc::new)
        };
        let raw = parse(bytes);
        let body = crate::host::bootstrap::table_bytes(bytes);
        let equipment = if body.len() == bytes.len() {
            raw.clone()
        } else {
            parse(body)
        };
        Self { raw, equipment }
    }
}

pub(crate) const P2626_RACE_PART: &str = "DataPack1_00000.rho5";

const P2626_RACE_MEMBERS: [(&str, &str); 6] = [
    (
        "etc_/riderSchool/riderSchool@cn.xml",
        "1913678892828a43cad84236b69afd1224c903b723cfd8c265d49e2c0fad3f72",
    ),
    (
        "etc_/riderSchool/riderSchoolLocale@cn.xml",
        "08fdd9a69eaaff40c01c276dc7fad63b89a719582ae447bdeca0822887404d75",
    ),
    (
        "etc_/toon.png",
        "624d55a6b0982ee131d68e0cb393daf8296c27ab0dfb567d123acf2067778b6c",
    ),
    (
        P2626_ADVERTISEMENT_COMMON,
        "3b563f3996a8fbf6acb90889a2c186c5cdd2932ad407e9be3340470c45708061",
    ),
    (
        "etc_/lensFlare.png",
        "29076a8371f8df1a806ef029e41c03d6d3efbbb085da79d7583b5796a1548e29",
    ),
    (
        "etc_/rain.png",
        "9c0fef2164253f733f2f5230dc53a5a4c659d014292ef0cb87b87808a29e5dbe",
    ),
];
type P2626RaceFiles = HashMap<&'static str, Vec<u8>>;

// These parts are outside the declared mounts. Their contents may supplement
// registered courses, but cannot establish the absence of another resource.
const P2626_TRACK_PARTS: [&str; 8] = [
    "bf83487edb4f85be2e904cd980f76d88112778fa2bc03de8819a0e947cbb082d",
    "782cebbd5c9dba6803f1a60b9d90cfeba19dd7a4a8130e910fd785fe43996af5",
    "8de2cb9c471523be8d004a92bb425a99645e992577b00d76b9f153da0ae31f2a",
    "7195ffcad9ba48265b2609e76ae0acb77496d65f0f766afc4a5867b46ef5e344",
    "305be0cd829edaf91c8128c7fed4f83a04d3492e1e516307ef00b72640582eaf",
    "efd08cbe68e06159e9f293e4e04328aa7a909bdfc4b8c604d141914c9f53ea52",
    "7860cef785b92ab0ab383149909be269a64b02f6743a7f1cf825bb8a1bc79e0d",
    "a25a458e2312e677754c8ceb30961a9fad1121da44dd6c4b932be1a192a7685b",
];

struct P2626Tracks {
    themes: BTreeMap<String, String>,
    paths: BTreeMap<String, String>,
    archive: std::sync::Mutex<Rho5Archive>,
}

impl P2626Tracks {
    fn open(directory: &Path, table: &Value) -> Result<Self, String> {
        let mut files = Vec::new();
        for (part, digest) in P2626_TRACK_PARTS.iter().enumerate() {
            let file = directory.join(format!("DataPack3_{part:05}.rho5"));
            if file.try_exists().map_err(|e| e.to_string())? {
                verify_pack_file(&file, digest)?;
                files.push(file);
            }
        }
        let archive = Rho5Archive::open(&files, Some("cn"))?;
        let themes = rows(table, "track")
            .filter_map(|row| {
                Some((
                    table_attr(row, "id")?.to_owned(),
                    table_attr(row, "theme")?.to_owned(),
                ))
            })
            .collect();
        let courses: HashSet<_> = rows(table, "track")
            .filter(|row| !matches!(table_attr(row, "externalDriving"), Some("true" | "1")))
            .filter_map(|row| table_attr(row, "id"))
            .filter(|id| archive.contains(&format!("track_/{id}/track.1s")))
            .collect();
        let reverse: HashSet<_> = rows(table, "track_rvs")
            .filter_map(|row| table_attr(row, "refId"))
            .collect();
        let mut paths = BTreeMap::new();
        for path in archive.entries() {
            let relative = path
                .strip_prefix("track_/")
                .ok_or("unexpected track archive root")?;
            let Some((id, member)) = relative.split_once('/') else {
                continue;
            };
            if courses.contains(id) && (member != "track_rvs.1s" || reverse.contains(id)) {
                paths.insert(path.to_ascii_lowercase(), path.to_owned());
            }
        }
        Ok(Self {
            themes,
            paths,
            archive: std::sync::Mutex::new(archive),
        })
    }

    fn find(&self, path: &str) -> Result<Option<ExactPackFile>, String> {
        let Some(path) = self.paths.get(&path.to_ascii_lowercase()) else {
            return Ok(None);
        };
        let mut archive = self.archive.lock().map_err(|_| "Archive reader failed")?;
        Ok(Some(ExactPackFile {
            source_name: archive
                .source_name(path)
                .ok_or("missing course owner")?
                .to_owned(),
            bytes: archive
                .read(path)
                .map_err(|error| format!("{path}: {error}"))?,
            source_kind: "rho5",
            container: "rho5:datapack3".into(),
            authoritative: false,
        }))
    }
}

pub(crate) struct Client<'a> {
    directory: Cow<'a, Path>,
    layout: Option<(PackIndex, bool)>,
    declared_mounts: Result<Arc<MountIndex>, String>,
    pub(crate) equipment_catalog:
        Option<Arc<openkart_resources::equipment::catalog::EquipmentCatalog>>,
    pack_region: String,
    index: PackIndex,
    region_override: Region,
    archives: HashMap<(String, u32), RhoArchive>,
    item_tables: HashMap<String, ItemTable>,
    pub(crate) paints: Option<Arc<crate::discovery::PaintTable>>,
    pub(crate) item_names: Option<(Vec<String>, Arc<crate::discovery::ItemNames>)>,
    pub(crate) story_sweep: bool,
    training_kart: Option<String>,
    rho5: Option<Vec<Rho5Container>>,
    p2626_race_files: Option<P2626RaceFiles>,
    p2626_tracks: Option<Arc<P2626Tracks>>,
    #[cfg(test)]
    equipment_reads: Option<std::collections::BTreeSet<String>>,
    #[cfg(test)]
    omit_asset_suggestions: bool,
}

impl<'a> Client<'a> {
    #[cfg(test)]
    pub(crate) fn open(directory: &'a Path) -> Result<Self, String> {
        Self::open_with_region(directory, Region::Auto)
    }

    pub(crate) fn open_with_region(
        directory: &'a Path,
        region_override: Region,
    ) -> Result<Self, String> {
        Self::open_index(Cow::Borrowed(directory), region_override)
    }

    /// Bind one candidate to this directory, parsed index and region. In-place
    /// replays use the same pack as the already-loaded world. A new candidate
    /// reads a fresh index even when the path and region are the same.
    pub(crate) fn open_race(directory: PathBuf, region: Region) -> Result<Client<'static>, String> {
        Client::open_index(Cow::Owned(directory), region)
    }

    fn open_index(directory: Cow<'a, Path>, region_override: Region) -> Result<Self, String> {
        let index = directory.join("aaa.pk");
        let mut data = Vec::new();
        File::open(&index)
            .and_then(|file| file.take(32 * 1024 * 1024 + 1).read_to_end(&mut data))
            .map_err(|e| format!("{}: {e}", index.display()))?;
        let payload = decode_pack_index(&data)?;
        let mut reader = Reader::new(&payload, 1_000_000);
        let manifest = binary_xml(&mut reader)?;
        reader.finish()?;
        let region = pack_region(&manifest);
        Ok(Self {
            directory,
            equipment_catalog: None,
            layout: None,
            declared_mounts: pack_mounts(&manifest).map(|rows| {
                Arc::new(MountIndex::new(
                    rows.into_iter().map(MountInfo::from).collect(),
                ))
            }),
            index: PackIndex::identify(&format!("{:x}", Sha256::digest(&data)), &region),
            pack_region: region,
            region_override,
            archives: HashMap::new(),
            item_tables: HashMap::new(),
            paints: None,
            item_names: None,
            story_sweep: false,
            training_kart: None,
            rho5: None,
            p2626_race_files: None,
            p2626_tracks: None,
            #[cfg(test)]
            equipment_reads: None,
            #[cfg(test)]
            omit_asset_suggestions: false,
        })
    }

    /// Fork only complete, unfiltered tables from this grid. Individual RHO
    /// handles, chosen kart, mutations and world state belong to each seat.
    pub(crate) fn grid_reader(&self) -> Self {
        assert!(self.training_kart.is_none());
        Self {
            directory: self.directory.clone(),
            layout: self.layout,
            declared_mounts: self.declared_mounts.clone(),
            pack_region: self.pack_region.clone(),
            index: self.index,
            region_override: self.region_override,
            archives: HashMap::new(),
            rho5: self.rho5.clone(),
            p2626_race_files: self.p2626_race_files.clone(),
            p2626_tracks: self.p2626_tracks.clone(),
            item_tables: self.item_tables.clone(),
            equipment_catalog: self.equipment_catalog.clone(),
            paints: self.paints.clone(),
            item_names: self.item_names.clone(),
            story_sweep: false,
            training_kart: None,
            #[cfg(test)]
            equipment_reads: None,
            #[cfg(test)]
            omit_asset_suggestions: self.omit_asset_suggestions,
        }
    }

    /// Keep the pack identity and mount table while releasing archive indexes
    /// and open files used by the completed loading or drawing batch.
    pub(crate) fn release_archives(&mut self) {
        self.archives.clear();
        self.release_item_tables();
        self.rho5 = None;
        self.layout = None;
        self.p2626_race_files = None;
        self.p2626_tracks = None;
    }

    // Catalog scans can open hundreds of individual RHO files. Only the
    // supplemental index and shared tables are needed by the next phase.
    pub(crate) fn finish_discovery(&mut self) {
        self.archives = HashMap::new();
    }

    pub(crate) fn select_training_kart(&mut self, kart: &str) {
        self.clear_tables();
        self.training_kart = Some(kart.to_owned());
    }

    fn clear_tables(&mut self) {
        self.item_tables.clear();
        self.paints = None;
        self.item_names = None;
        self.equipment_catalog = None;
    }

    pub(crate) fn release_item_tables(&mut self) {
        // A batch constructs multiple worlds from the same selected rows.
        if self.training_kart.is_none() && !self.story_sweep {
            self.clear_tables();
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn directory(&self) -> &Path {
        self.directory.as_ref()
    }

    pub(crate) fn region(&self) -> &str {
        self.region_override.locale().unwrap_or(&self.pack_region)
    }

    pub(crate) fn pack_region(&self) -> &str {
        &self.pack_region
    }

    pub(crate) fn is_p219(&self) -> bool {
        self.index == PackIndex::P219Cn
    }

    pub(crate) fn is_p872(&self) -> bool {
        self.index == PackIndex::P872Cn
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn is_p1141(&self) -> bool {
        self.index == PackIndex::P1141Cn
    }

    pub(crate) fn is_p1141_to_p1616(&self) -> bool {
        matches!(
            self.index,
            PackIndex::P1141Cn | PackIndex::P1243Cn | PackIndex::P1616Cn
        )
    }

    pub(crate) fn is_p3563(&self) -> bool {
        self.index == PackIndex::P3563Cn
    }

    #[cfg(all(test, feature = "desktop"))]
    pub(crate) fn sweep_pack(&self) -> &'static str {
        match self.index {
            PackIndex::P219Cn => "P219",
            PackIndex::P872Cn => "P872",
            PackIndex::P1141Cn => "P1141",
            PackIndex::P1243Cn => "P1243",
            PackIndex::P1616Cn => "P1616",
            PackIndex::P2626Cn => "P2626",
            PackIndex::P3563Cn => "P3563",
            PackIndex::Other => "unknown",
        }
    }

    // These indices share the license-era archive and HUD layout. Only the
    // matching regional time-attack tables can supply their S-series rows.
    pub(crate) fn legacy_time_attack(&self) -> Option<LegacyTimeAttack> {
        match (self.index, self.region()) {
            (PackIndex::P1141Cn, "cn") => Some(LegacyTimeAttack {
                records: "p1141-cn",
                stock: legacy_stock::p1141_stock,
                era: crate::Era::Classic,
            }),
            (PackIndex::P1243Cn, "cn") => Some(LegacyTimeAttack {
                records: "p1243-cn",
                stock: legacy_stock::p1243_stock,
                era: crate::Era::Peak,
            }),
            (PackIndex::P1616Cn, "cn") => Some(LegacyTimeAttack {
                records: "p1616-cn",
                stock: legacy_stock::p1616_stock,
                era: crate::Era::Wide,
            }),
            _ => None,
        }
    }

    pub(crate) fn is_p2626(&self) -> bool {
        self.index == PackIndex::P2626Cn
    }

    pub(crate) fn region_override(&self) -> Option<&'static str> {
        self.region_override.locale()
    }

    /// Modern packs mount `kart_`/`etc_` resource roots (either directly or in
    /// supplemental archives); classic packs keep plain `kart`/`etc` mounts.
    /// Matching is done on exact top-level mount roots, never with trailing
    /// slashes, and fails closed when neither layout is recognized.
    pub(crate) fn modern_layout(&mut self) -> Result<bool, String> {
        // A mixed grid asks for the same immutable archive layout at selection
        // and bootstrap. Cache only successful scans, until archive release.
        if let Some((_, layout)) = self.layout.filter(|(index, _)| *index == self.index) {
            return Ok(layout);
        }
        let layout = self.detect_layout()?;
        self.layout = Some((self.index, layout));
        Ok(layout)
    }

    fn detect_layout(&mut self) -> Result<bool, String> {
        let mounts = self.mounts()?;
        let mut modern = false;
        let mut classic = false;
        for mount in mounts.iter() {
            match layout_of_root(&mount.mount_path) {
                Some(true) => modern = true,
                Some(false) => classic = true,
                None => {}
            }
        }
        if modern && classic && !self.is_p2626() {
            return Err(
                "pack mixes classic and modern resource roots; refusing ambiguous layout".into(),
            );
        }
        if modern {
            return Ok(true);
        }
        if classic {
            return Ok(false);
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter().flatten() {
            for entry in container.reader()?.entries() {
                // Only kart[_] and etc[_] can identify a supplemental root.
                if !matches!(entry.as_bytes().first(), Some(b'k' | b'K' | b'e' | b'E')) {
                    continue;
                }
                let Some((root, _)) = entry.split_once(['/', '\\']) else {
                    continue;
                };
                match layout_of_root(root) {
                    Some(true) => modern = true,
                    Some(false) => classic = true,
                    None => {}
                }
            }
        }
        if modern && classic {
            return Err("pack supplemental archives mix classic and modern resource roots".into());
        }
        if modern {
            return Ok(true);
        }
        if classic {
            return Ok(false);
        }
        Err(
            "unrecognized pack layout: expected top-level kart/etc or kart_/etc_ resource roots"
                .into(),
        )
    }

    /// Pack identity for HUD resource diagnostics and race records. The
    /// admitted P2626 index has a modern HUD but keeps its own parameter path.
    pub(crate) fn resource_version(&mut self) -> Result<&'static str, String> {
        Ok(if self.is_p2626() {
            "p2626"
        } else if self.modern_layout()? {
            "p3553"
        } else {
            "p872"
        })
    }

    fn item_table(&mut self, path: &str) -> Result<Option<&ItemTable>, String> {
        if !self.item_tables.contains_key(path) {
            let Some(bytes) = self.find(path)? else {
                return Ok(None);
            };
            self.item_tables.insert(
                path.to_owned(),
                ItemTable::parse(&bytes, self.training_kart.as_deref()),
            );
        }
        Ok(self.item_tables.get(path))
    }

    pub(crate) fn catalog_table(&mut self, path: &str) -> Result<Option<Arc<Value>>, String> {
        self.item_table(path)?
            .map(|table| table.raw.clone())
            .transpose()
            .map_err(|err| format!("invalid item table: {err}"))
    }

    pub(crate) fn race_equipment_table(
        &mut self,
        localized: bool,
    ) -> Result<Option<Arc<Value>>, String> {
        let locale = localized.then(|| self.region().to_ascii_lowercase());
        for path in crate::discovery::race_item_table_candidates(locale.as_deref()) {
            if let Some(table) = self.equipment_table(&path)? {
                return Ok(Some(table));
            }
        }
        Ok(None)
    }

    fn equipment_table(&mut self, path: &str) -> Result<Option<Arc<Value>>, String> {
        self.item_table(path)?
            .map(|table| table.equipment.clone())
            .transpose()
            .map_err(|err| format!("{path}: {err}"))
    }

    /// Reads the pack's item table and returns the authored engine grade for a
    /// kart asset id. Legacy item tables that do not author a grade return
    /// `None` so the caller keeps the classic policy grade.
    pub(crate) fn kart_animation_and_grade(
        &mut self,
        kart: &str,
    ) -> Result<KartPresentationMetadata, String> {
        let locales = localized_order(&self.pack_region);
        let mut candidates = item_table_base_candidates();
        candidates.extend(item_table_overlay_candidates(&locales[..1]));
        kart_presentation_from_tables(
            kart,
            candidates.into_iter().map(|path| {
                // A read failure was always fatal here. An undecodable
                // optional presentation table still permits the next one.
                let table = self
                    .item_table(&path)
                    .map_err(|err| format!("{path}: {err}"))?;
                Ok(table.and_then(|table| match &table.raw {
                    Ok(root) => Some(Arc::clone(root)),
                    Err(error) => {
                        eprintln!("kart {kart}: ignoring invalid {path}: {error}");
                        None
                    }
                }))
            }),
        )
    }

    #[cfg(test)]
    pub(crate) fn omit_asset_suggestions(&mut self) {
        self.omit_asset_suggestions = true;
    }

    #[cfg(test)]
    pub(crate) fn begin_equipment_reads(&mut self) {
        self.equipment_reads = Some(Default::default());
    }

    #[cfg(test)]
    pub(crate) fn end_equipment_reads(&mut self) -> std::collections::BTreeSet<String> {
        self.equipment_reads
            .take()
            .expect("equipment trace was started")
    }

    #[cfg(test)]
    fn record_equipment_read(&mut self, path: &str) {
        if let Some(reads) = &mut self.equipment_reads {
            reads.insert(path.replace('\\', "/").to_lowercase());
        }
    }

    pub(crate) fn find(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.find_with_provenance(path)?.map(|(bytes, _)| bytes))
    }

    pub(crate) fn track_config_bytes(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(file) = self.find_exact(path)? else {
            return Ok(None);
        };
        // Normal exact lookup stops at a declared owner on this layout. A
        // second copy in the supplemental directory makes weather ambiguous.
        if self.is_p2626() && file.source_kind == "rho" && path.starts_with("track_/") {
            let tracks = self.p2626_tracks()?;
            let archive = tracks.archive.lock().map_err(|_| "Archive reader failed")?;
            if archive.contains(path) {
                return Err(format!("{path}: multiple exact pack owners"));
            }
        }
        Ok(Some(file.bytes))
    }

    /// Resolve HUD assets in both archive families using the selected locale.
    pub(crate) fn find_exact(&mut self, path: &str) -> Result<Option<ExactPackFile>, String> {
        let mut found = None;
        let insert = |found: &mut Option<ExactPackFile>, file| {
            if found.is_some() {
                return Err(format!("{path}: multiple exact pack owners"));
            }
            *found = Some(file);
            Ok(())
        };
        for mount in self.mounts()?.iter() {
            let Some(relative) = mount_relative(&mount.mount_path, path) else {
                continue;
            };
            let archive = self.archive_for(mount)?;
            if let Some(bytes) = archive
                .try_read(relative)
                .map_err(|error| format!("{path}: {error}"))?
            {
                let source_name = mount.file_name.clone();
                insert(
                    &mut found,
                    ExactPackFile {
                        bytes,
                        source_kind: "rho",
                        container: format!("rho:{}", source_name.to_ascii_lowercase()),
                        source_name,
                        authoritative: true,
                    },
                )?;
            }
        }
        if self.is_p2626() {
            if found.is_some() {
                #[cfg(test)]
                self.record_equipment_read(path);
                return Ok(found);
            }
            if mount_relative("track_", path).is_some() {
                return self.p2626_tracks()?.find(path);
            }
            if mount_relative("kart_", path).is_some() {
                self.ensure_p2626_karts()?;
            } else {
                let member = self.p2626_race_member(path)?;
                #[cfg(test)]
                if member.is_some() {
                    self.record_equipment_read(path);
                }
                return Ok(member.map(|bytes| ExactPackFile {
                    bytes,
                    source_kind: "rho5",
                    source_name: P2626_RACE_PART.into(),
                    container: "rho5:datapack1".into(),
                    authoritative: false,
                }));
            }
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter_mut().flatten() {
            let mut archive = container.reader()?;
            if let Some(source_name) = archive.source_name(path).map(str::to_owned) {
                let bytes = archive
                    .read(path)
                    .map_err(|error| format!("{path}: {error}"))?;
                insert(
                    &mut found,
                    ExactPackFile {
                        bytes,
                        source_kind: "rho5",
                        source_name,
                        container: format!("rho5:{}", container.name),
                        authoritative: container.absence_authoritative,
                    },
                )?;
            }
        }
        #[cfg(test)]
        if found.is_some() {
            self.record_equipment_read(path);
        }
        Ok(found)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn validate_environment_source(
        &self,
        image: openkart_race_engine::race_environment::EnvironmentImage,
        modern: bool,
        file: &ExactPackFile,
    ) -> Result<(), String> {
        use openkart_race_engine::race_environment::EnvironmentImage;
        if self.is_p2626() && matches!(image, EnvironmentImage::Rain | EnvironmentImage::Lens) {
            let path = image.path(modern);
            // Only the selected pack's digest-verified member can satisfy
            // this layout. Other modern packs keep their own part checks.
            if modern
                && file.source_kind == "rho5"
                && file.source_name == P2626_RACE_PART
                && file.container == "rho5:datapack1"
                && !file.authoritative
                && self
                    .p2626_race_files
                    .as_ref()
                    .and_then(|files| files.get(path))
                    == Some(&file.bytes)
            {
                return Ok(());
            }
            return Err(format!("Unverified P2626 environment texture {path}"));
        }
        image
            .validate_source(
                modern,
                file.source_kind,
                &file.source_name,
                &file.container,
                file.authoritative,
            )
            .map_err(|err| err.to_string())
    }

    pub(crate) fn find_ui(
        &mut self,
        candidates: &[String],
    ) -> Result<Option<(String, Vec<u8>)>, String> {
        if let Some(region) = self.region_override() {
            for path in ui_override_candidates(candidates, region) {
                if let Some(bytes) = self.find(&path)? {
                    return Ok(Some((path, bytes)));
                }
            }
            return Ok(None);
        }
        for path in candidates {
            if let Some(localized) = ui_locale_path(path, self.region()) {
                if let Some(bytes) = self.find(&localized)? {
                    return Ok(Some((localized, bytes)));
                }
            }
            if let Some(bytes) = self.find(path)? {
                return Ok(Some((path.clone(), bytes)));
            }
            if let Some((base, extension)) = path
                .rsplit_once('.')
                .and_then(|(stem, ext)| Some((stem.strip_suffix("@zz")?, ext)))
            {
                let plain = format!("{base}.{extension}");
                if let Some(bytes) = self.find(&plain)? {
                    return Ok(Some((plain, bytes)));
                }
            }
        }
        Ok(None)
    }

    /// List every virtual path equal to or below `prefix`, preserving the
    /// authored spelling and casing from the pack. Mounted archives are
    /// searched first. The mixed pack also has course and kart directories
    /// split between mounted and supplemental archives.
    pub(crate) fn entries_with_prefix(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        let needle = prefix
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();
        if needle.is_empty() {
            return Err("empty resource prefix".into());
        }
        let matches = |path: &str| {
            path.eq_ignore_ascii_case(&needle) || mount_relative(&needle, path).is_some()
        };
        let mut out = Vec::new();
        let mounts = self.mounts()?;
        for mount in mounts.iter() {
            if !mount_relevant(&mount.mount_path, &needle) {
                continue;
            }
            for entry in self.archive_for(mount)?.entries() {
                let full = join_virtual(&mount.mount_path, entry);
                if matches(&full) {
                    out.push(full);
                }
            }
        }
        if self.is_p2626() && (needle == "track_" || needle.starts_with("track_/")) {
            out.extend(
                self.p2626_tracks()?
                    .paths
                    .values()
                    .filter(|p| matches(p))
                    .cloned(),
            );
        }
        let supplemental_karts =
            self.is_p2626() && (needle == "kart_" || needle.starts_with("kart_/"));
        if supplemental_karts {
            self.ensure_p2626_karts()?;
        }
        if out.is_empty() || supplemental_karts {
            self.ensure_rho5()?;
            if let Some(archives) = &self.rho5 {
                for container in archives {
                    for entry in container.reader()?.entries() {
                        let normalized = normalized_path(entry);
                        if matches(&normalized) {
                            out.push(normalized.into_owned());
                        }
                    }
                }
            }
        }
        out.sort_by_cached_key(|path| path.to_ascii_lowercase());
        out.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        Ok(out)
    }

    fn find_with_provenance(&mut self, path: &str) -> Result<Option<(Vec<u8>, bool)>, String> {
        if let Some(bytes) = self.find_in_mounts(path)? {
            #[cfg(test)]
            self.record_equipment_read(path);
            return Ok(Some((bytes, true)));
        }
        self.ensure_rho5()?;
        let found = self.find_in_rho5_with_provenance(path)?;
        #[cfg(test)]
        if found.is_some() {
            self.record_equipment_read(path);
        }
        Ok(found)
    }

    pub(crate) fn read_track(&mut self, id: &str) -> Result<AssetRead, String> {
        if let Some((id, variant)) = id.split_once(':') {
            if self.is_p2626() && variant == "track_crz" && p2626_crazy_course(id) {
                let table = document(self, "track_/common/track@zz.bml")?;
                if !rows(&table, "track").any(|r| table_attr(r, "id") == Some(id))
                    || !rows(&table, "track_crz").any(|r| table_attr(r, "refId") == Some(id))
                {
                    return Err(format!("unregistered track variant {id}:{variant}"));
                }
                let path = format!("track_/{id}/track_crz.1s");
                let file = self
                    .find_exact(&path)?
                    .ok_or_else(|| format!("Missing authored track variant {id}:{variant}"))?;
                if !file
                    .source_name
                    .eq_ignore_ascii_case(&format!("track_{id}.rho"))
                {
                    return Err(format!("wrong archive for {path}: {}", file.source_name));
                }
                return Ok(AssetRead {
                    path,
                    bytes: file.bytes,
                    absence_authoritative: file.authoritative,
                });
            }
            let candidates = AssetKind::Track
                .roots()
                .iter()
                .map(|root| format!("{root}/{id}/{variant}.1s"))
                .collect::<Vec<_>>();
            return self
                .find_first_with_provenance(&candidates)?
                .ok_or_else(|| format!("Missing authored track variant {id}:{variant}"));
        }
        self.read_asset_with_provenance(AssetKind::Track, id)
    }

    pub(crate) fn read_kart(&mut self, id: &str) -> Result<(String, Vec<u8>), String> {
        if !self.is_p2626() {
            let candidates = asset_candidates(AssetKind::Kart, id, &self.pack_region);
            if let Some(asset) = self.find_first(&candidates)? {
                return Ok(asset);
            }
            if let Some(asset) = self.read_shared_kart(id)? {
                return Ok(asset);
            }
            if let Some(asset) = self.scan_asset_file(AssetKind::Kart, id)? {
                return Ok((asset.path, asset.bytes));
            }
            return Err(self.missing_asset_error(AssetKind::Kart, id)?);
        }
        let mut selected = None;
        for root in AssetKind::Kart.roots() {
            let name = match id.split_once('/') {
                Some((namespace, _)) if namespace != *root => continue,
                Some((_, name)) => name,
                None => id,
            };
            let candidates = asset_files(AssetKind::Kart, &self.pack_region)
                .iter()
                .map(|file| format!("{root}/{name}/{file}"))
                .collect::<Vec<_>>();
            let asset = match self.find_first(&candidates)? {
                Some(asset) => Some(asset),
                None => self.read_shared_kart(&format!("{root}/{name}"))?,
            };
            if let Some(asset) = asset {
                if selected.is_some() {
                    return Err(format!(
                        "ambiguous P2626 kart {id:?}; choose kart/{id} or kart_/{id}"
                    ));
                }
                selected = Some(asset);
            }
        }
        match selected {
            Some(asset) => Ok(asset),
            None => Err(self.missing_asset_error(AssetKind::Kart, id)?),
        }
    }

    pub(crate) fn read_character(&mut self, id: &str) -> Result<(String, Vec<u8>), String> {
        if self.is_p2626() && id.eq_ignore_ascii_case("invisible") {
            // This character owns only its parameter file. Keep the item identity
            // separate from the directory supplying the model, textures and clips.
            let parameter = "character_/invisible/parameter.bml";
            let root = document(self, parameter)?;
            let folder = table_attr(&root, "addModelFolder")
                .filter(|&folder| root["name"] == "Character" && folder == "bazzi")
                .ok_or_else(|| format!("{parameter}: invalid shared character folder"))?;
            let path = format!("character_/{folder}/model.1s");
            let model = self
                .find_exact(&path)?
                .ok_or_else(|| format!("missing shared character model {path}"))?;
            return Ok((path, model.bytes));
        }
        self.read_asset(AssetKind::Character, id)
    }

    pub(crate) fn disable_character_root(&self, id: Option<u16>) -> bool {
        self.is_p2626() && id == Some(84)
    }

    pub(crate) fn find_parameter(
        &mut self,
        root: &str,
    ) -> Result<Option<(String, Vec<u8>)>, String> {
        let candidates = parameter_candidates(root);
        self.find_first(&candidates)
    }

    fn read_asset(&mut self, kind: AssetKind, id: &str) -> Result<(String, Vec<u8>), String> {
        let read = self.read_asset_with_provenance(kind, id)?;
        Ok((read.path, read.bytes))
    }

    fn read_asset_with_provenance(
        &mut self,
        kind: AssetKind,
        id: &str,
    ) -> Result<AssetRead, String> {
        let candidates = asset_candidates(kind, id, &self.pack_region);
        if let Some(found) = self.find_first_with_provenance(&candidates)? {
            return Ok(found);
        }
        if let Some(found) = self.scan_asset_file(kind, id)? {
            return Ok(found);
        }
        Err(self.missing_asset_error(kind, id)?)
    }

    pub(crate) fn find_first(
        &mut self,
        candidates: &[String],
    ) -> Result<Option<(String, Vec<u8>)>, String> {
        Ok(self
            .find_first_with_provenance(candidates)?
            .map(|read| (read.path, read.bytes)))
    }

    fn find_first_with_provenance(
        &mut self,
        candidates: &[String],
    ) -> Result<Option<AssetRead>, String> {
        for candidate in candidates {
            if let Some(bytes) = self.find_in_mounts(candidate)? {
                #[cfg(test)]
                self.record_equipment_read(candidate);
                return Ok(Some(AssetRead {
                    path: candidate.clone(),
                    bytes,
                    absence_authoritative: true,
                }));
            }
        }
        self.ensure_rho5()?;
        for candidate in candidates {
            if let Some((bytes, absence_authoritative)) =
                self.find_in_rho5_with_provenance(candidate)?
            {
                #[cfg(test)]
                self.record_equipment_read(candidate);
                return Ok(Some(AssetRead {
                    path: candidate.clone(),
                    bytes,
                    absence_authoritative,
                }));
            }
        }
        Ok(None)
    }

    fn find_in_mounts(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let mounts = self.declared_mounts.clone()?;
        let verify_owners = self.is_p2626();
        let mut found = None;
        for (mount, relative) in mounts.candidates(path) {
            let archive = self.archive_for(mount)?;
            let Some(bytes) = archive
                .try_read(relative)
                .map_err(|err| format!("{path}: {err}"))?
            else {
                continue;
            };
            if !verify_owners {
                return Ok(Some(bytes));
            }
            if let Some((previous, owner)) = &found {
                if *previous != bytes {
                    return Err(format!(
                        "{path}: conflicting declared mounts {owner} and {}",
                        mount.file_name
                    ));
                }
            } else {
                found = Some((bytes, mount.file_name.clone()));
            }
        }
        Ok(found.map(|(bytes, _)| bytes))
    }

    fn p2626_race_archive(&self) -> Result<Rho5Archive, String> {
        let file = self.directory.join(P2626_RACE_PART);
        verify_pack_file(
            &file,
            "beff3273cfd48b6f94005a3acaa7b90cef5baef6294eae8ba5cf90b85f471368",
        )?;
        Rho5Archive::open(&[file], Some("cn"))
    }

    // Keep the selected opponent out of the shared race cache and generic lookup.
    pub(crate) fn p2626_school_opponent(
        &self,
        step: u8,
        recording: &str,
    ) -> Result<(Value, Vec<u8>), String> {
        if !self.is_p2626() || self.region() != "cn" {
            return Err("Expected P2626 CN school".into());
        }
        let name = token(recording)?;
        let mut archive = self.p2626_race_archive()?;
        let mut read = |member: String| {
            let path = format!("etc_/riderSchool/outRun/{member}");
            archive
                .read(&path)
                .map_err(|e| format!("{P2626_RACE_PART}: {path}: {e}"))
        };
        let doc = read_pack_document(&read(format!("outRun{step}.xml"))?)?;
        Ok((doc, read(format!("{name}.ksv"))?))
    }

    // Only these race assets may come from the unlisted part. In particular,
    // its item table must never override the declared mount.
    fn p2626_race_member(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(&(name, _)) = P2626_RACE_MEMBERS
            .iter()
            .find(|(name, _)| path.eq_ignore_ascii_case(name))
        else {
            return Ok(None);
        };
        if self.p2626_race_files.is_none() {
            let mut archive = self
                .p2626_race_archive()
                .map_err(|e| format!("{path}: {e}"))?;
            let mut files = P2626RaceFiles::new();
            for (member, digest) in P2626_RACE_MEMBERS {
                let bytes = archive
                    .read(member)
                    .map_err(|e| format!("{P2626_RACE_PART}: {member}: {e}"))?;
                if format!("{:x}", Sha256::digest(&bytes)) != digest {
                    return Err(format!(
                        "{P2626_RACE_PART}: unexpected member digest for {member}"
                    ));
                }
                files.insert(member, bytes);
            }
            self.p2626_race_files = Some(files);
        }
        Ok(self
            .p2626_race_files
            .as_ref()
            .and_then(|files| files.get(name))
            .cloned())
    }

    pub(crate) fn p2626_track_theme(&mut self, track: &str) -> Result<Option<&str>, String> {
        self.p2626_tracks()?
            .themes
            .get(track)
            .map(|theme| token(theme))
            .transpose()
    }

    fn p2626_tracks(&mut self) -> Result<&P2626Tracks, String> {
        if self.p2626_tracks.is_none() {
            let table = self
                .find_in_mounts("track_/common/track@zz.bml")?
                .ok_or("missing track table")?;
            let tracks = P2626Tracks::open(&self.directory, &read_pack_document(&table)?)?;
            self.p2626_tracks = Some(Arc::new(tracks));
        }
        Ok(self.p2626_tracks.as_deref().unwrap())
    }

    // The mixed layout has two specific supplemental vehicle parts. Never
    // infer ownership from a directory glob or the modern part count.
    fn ensure_p2626_karts(&mut self) -> Result<(), String> {
        if self.rho5.is_some() {
            return Ok(());
        }
        let mut files = Vec::new();
        for (name, hash) in [
            (
                "DataPack2_00000.rho5",
                "ec52a9cd57e668e0b254ecc7718064af62957455d144c3ad9494d0d404b10033",
            ),
            (
                "DataPack2_00001.rho5",
                "032e765e4d14f0211bad352ea79087ffcdf9f23f9022059f985288b6e8674e57",
            ),
        ] {
            let file = self.directory.join(name);
            verify_pack_file(&file, hash)?;
            files.push(file);
        }
        let archive = Rho5Archive::open(&files, Some("cn"))?;
        if !archive.entries().all(|name| name.starts_with("kart_/")) {
            return Err("Unexpected P2626 vehicle archive root".into());
        }
        self.rho5 = Some(vec![Rho5Container {
            name: "datapack2".into(),
            archive: Arc::new(std::sync::Mutex::new(archive)),
            absence_authoritative: false,
        }]);
        Ok(())
    }

    fn find_in_rho5_with_provenance(
        &mut self,
        path: &str,
    ) -> Result<Option<(Vec<u8>, bool)>, String> {
        if self.is_p2626() {
            if mount_relative("track_", path).is_some() {
                return Ok(self
                    .p2626_tracks()?
                    .find(path)?
                    .map(|file| (file.bytes, file.authoritative)));
            }
            if mount_relative("kart_", path).is_none() {
                return Ok(self.p2626_race_member(path)?.map(|bytes| (bytes, false)));
            }
            self.ensure_p2626_karts()?;
        }
        let Some(archives) = self.rho5.as_mut() else {
            return Ok(None);
        };
        for container in archives {
            let mut archive = container.reader()?;
            if archive.contains(path) {
                return archive
                    .read(path)
                    .map(|bytes| Some((bytes, container.absence_authoritative)))
                    .map_err(|err| format!("{path}: {err}"));
            }
        }
        Ok(None)
    }

    fn mounts(&self) -> Result<Arc<[MountInfo]>, String> {
        self.declared_mounts.clone().map(|index| index.rows.clone())
    }

    fn archive_for(&mut self, mount: &MountInfo) -> Result<&mut RhoArchive, String> {
        let key = (mount.file_name.clone(), mount.key);
        if !self.archives.contains_key(&key) {
            let filename = self.directory.join(&mount.file_name);
            let archive = RhoArchive::open(&filename, mount.key, mount.media_size, mount.data_hash)
                .map_err(|err| format!("{}: {err}", filename.display()))?;
            let archive = if self.is_p2626() {
                archive.with_legacy_payload()
            } else {
                archive
            };
            self.archives.insert(key.clone(), archive);
        }
        Ok(self.archives.get_mut(&key).expect("archive was inserted"))
    }

    fn ensure_rho5(&mut self) -> Result<(), String> {
        if self.rho5.is_some() {
            return Ok(());
        }
        // The ordinary P2626 entry uses the declared mounts. Its unlisted
        // parts must not acquire ownership from the P3563 part-count rule.
        if self.is_p2626() {
            return Ok(());
        }
        let mut groups: BTreeMap<String, Vec<(u32, PathBuf)>> = BTreeMap::new();
        let entries = fs::read_dir(&self.directory)
            .map_err(|err| format!("{}: {err}", self.directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("{}: {err}", self.directory.display()))?;
            let name = entry.file_name().to_string_lossy().to_string();
            let Some((group, part)) = rho5_part_name(&name) else {
                continue;
            };
            if !entry.path().is_file() {
                continue;
            }
            groups
                .entry(group.to_ascii_lowercase())
                .or_default()
                .push((part, entry.path()));
        }
        let region = (self.pack_region != "unknown").then_some(self.pack_region.as_str());
        let mut archives = Vec::new();
        for (group, mut parts) in groups {
            parts.sort_by_key(|(part, _)| *part);
            let part_ids: Vec<u32> = parts.iter().map(|(part, _)| *part).collect();
            let absence_authoritative = is_complete_data_pack(&group, &part_ids);
            let files: Vec<PathBuf> = parts.into_iter().map(|(_, path)| path).collect();
            archives.push(Rho5Container {
                name: group,
                archive: Arc::new(std::sync::Mutex::new(Rho5Archive::open(&files, region)?)),
                absence_authoritative,
            });
        }
        self.rho5 = Some(archives);
        Ok(())
    }

    fn scan_asset_file(&mut self, kind: AssetKind, id: &str) -> Result<Option<AssetRead>, String> {
        let mut names = Vec::new();
        let dirs = kind
            .roots()
            .iter()
            .map(|root| format!("{root}/{id}"))
            .collect::<Vec<_>>();
        let ordinary = kind == AssetKind::Track && self.is_p2626() && p2626_crazy_course(id);
        let matches = |dir: &str, path: &str| {
            mount_relative(dir, path).is_some_and(|file| {
                !file.contains('/')
                    && !(ordinary && file.eq_ignore_ascii_case("track_crz.1s"))
                    && asset_file_name_matches(kind, file)
            })
        };
        let mounts = self.mounts()?;
        for dir in &dirs {
            for mount in mounts
                .iter()
                .filter(|mount| mount_relevant(&mount.mount_path, dir))
            {
                for entry in self.archive_for(mount)?.entries() {
                    let full = join_virtual(&mount.mount_path, entry);
                    if matches(dir, &full) {
                        names.push(full);
                    }
                }
            }
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter().flatten() {
            for entry in container.reader()?.entries() {
                let path = normalized_path(entry);
                if dirs.iter().any(|dir| matches(dir, &path)) {
                    names.push(path.into_owned());
                }
            }
        }
        names.sort_by_key(|name| name.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        for name in names {
            if let Some((bytes, absence_authoritative)) = self.find_with_provenance(&name)? {
                return Ok(Some(AssetRead {
                    path: name,
                    bytes,
                    absence_authoritative,
                }));
            }
        }
        Ok(None)
    }

    pub(crate) fn available_ids(&mut self, kind: AssetKind) -> Result<Vec<String>, String> {
        self.matching_ids(kind, None, true)
    }

    // Share the catalog's admission and canonical spelling rules. Only an
    // ID-specific mount can be ruled out by its prefix alone.
    pub(crate) fn matching_ids(
        &mut self,
        kind: AssetKind,
        exact: Option<&str>,
        validate_siblings: bool,
    ) -> Result<Vec<String>, String> {
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        let qualified = self.is_p2626() && kind == AssetKind::Kart;
        if qualified {
            self.ensure_p2626_karts()?;
        }
        let matches = |id: &str| exact.is_none_or(|q| q.eq_ignore_ascii_case(id));
        let mut add = |root: &str, id: &str| {
            if !matches(id) {
                return;
            }
            let id = if qualified {
                format!("{root}/{id}")
            } else {
                id.to_owned()
            };
            if seen.insert(id.to_ascii_lowercase()) {
                ids.push(id);
            }
        };
        let mounts = self.mounts()?;
        for mount in mounts.iter() {
            let mut parts = path_parts(&mount.mount_path);
            let Some(root) = parts.next().filter(|root| kind.matches_root(root)) else {
                continue;
            };
            if let Some(id) = parts.next() {
                if !matches(id) && !validate_siblings {
                    // Missing or truncated siblings must still surface in
                    // catalog order, even when the requested ID is present.
                    let meta = fs::metadata(self.directory.join(&mount.file_name))
                        .map_err(|e| e.to_string())?;
                    if !meta.is_file() || mount.media_size != Some(meta.len() as f64) {
                        return Err("unverified sibling archive".into());
                    }
                    continue;
                }
                if self.archive_for(mount)?.entries().any(|entry| {
                    path_parts(entry)
                        .next_back()
                        .is_some_and(|name| asset_file_name_matches(kind, name))
                }) {
                    add(root, id);
                }
            } else {
                for entry in self.archive_for(mount)?.entries() {
                    let mut parts = path_parts(entry);
                    if let (Some(id), Some(name)) = (parts.next(), parts.next_back()) {
                        if asset_file_name_matches(kind, name) {
                            add(root, id);
                        }
                    }
                }
            }
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter().flatten() {
            for entry in container.reader()?.entries() {
                let mut parts = path_parts(entry);
                let Some(root) = parts.next().filter(|root| kind.matches_root(root)) else {
                    continue;
                };
                if let Some(id) = parts.next() {
                    if matches(id) && asset_file_name_matches(kind, parts.next_back().unwrap_or(id))
                    {
                        add(root, id);
                    }
                }
            }
        }
        if self.is_p2626() && kind == AssetKind::Track {
            for path in self.p2626_tracks()?.paths.values() {
                if let Some(root) = path.strip_suffix("/track.1s") {
                    if let Some(id) = root.strip_prefix("track_/") {
                        add("track_", id);
                    }
                }
            }
        }
        drop(add);
        if kind == AssetKind::Character
            && self.is_p2626()
            && matches("invisible")
            && !seen.contains("invisible")
        {
            // As with shared karts, an unavailable alias must not remove the
            // ordinary entries from the catalog. Loading it still fails hard.
            let model = self
                .read_character("invisible")
                .and_then(|(_, bytes)| openkart_resources::parse_model(&bytes, "model"));
            if model.is_ok_and(|g| {
                g.root_id()
                    .and_then(|id| g.model_node_view(id))
                    .is_some_and(|node| node.class() == "ReCharacter")
            }) {
                ids.push("invisible".into());
            }
        }
        if kind == AssetKind::Kart && (qualified || exact.is_none() || ids.is_empty()) {
            let mut validated = HashMap::new();
            for table in crate::discovery::item_table_roots(self) {
                for kart in table["children"].as_array().into_iter().flatten() {
                    if kart["name"].as_str() != Some("kart") {
                        continue;
                    }
                    let Some(id) = crate::discovery::attr(kart, "name")
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                    else {
                        continue;
                    };
                    if !matches(id) {
                        continue;
                    }
                    let logical_ids = if qualified {
                        kind.roots()
                            .iter()
                            .map(|root| format!("{root}/{id}"))
                            .collect()
                    } else {
                        vec![id.to_owned()]
                    };
                    for logical in logical_ids {
                        if seen.contains(&logical.to_ascii_lowercase()) {
                            continue;
                        }
                        let valid = self.with_shared_kart(&logical, |client, candidates| {
                            // For one fixed pack/locale every shared folder has
                            // the same ordered candidates. Cache only the actual
                            // winning member, never the logical kart or its params.
                            for path in candidates {
                                if let Some(&valid) = validated.get(&path.to_ascii_lowercase()) {
                                    return Ok(Some((path.clone(), valid)));
                                }
                            }
                            let Some((path, model)) = client.find_first(candidates)? else {
                                return Ok(None);
                            };
                            let valid = openkart_resources::parse_model(&model, "model").is_ok();
                            validated.insert(path.to_ascii_lowercase(), valid);
                            Ok(Some((path, valid)))
                        });
                        if matches!(valid, Ok(Some((_, true))))
                            && seen.insert(logical.to_ascii_lowercase())
                        {
                            ids.push(logical);
                        }
                    }
                }
            }
        }
        Ok(ids)
    }

    fn read_shared_kart(&mut self, id: &str) -> Result<Option<(String, Vec<u8>)>, String> {
        self.with_shared_kart(id, |client, candidates| client.find_first(candidates))
    }

    /// Keep the logical kart's winning member for both model selection and
    /// configuration. Only the declared CN vehicle overlay has single-byte XML.
    pub(crate) fn kart_parameter_document(
        &mut self,
        root: &str,
    ) -> Result<Option<(String, Value)>, String> {
        let Some((path, bytes)) = self.find_parameter(root)? else {
            return Ok(None);
        };
        let document = if self.is_p2626() && self.region() == "cn" && bytes.starts_with(b"<") {
            // Exact lookup rejects duplicate declared owners, even identical
            // copies. A supplemental namesake cannot authorize this encoding.
            let file = self
                .find_exact(&path)?
                .ok_or_else(|| format!("{path}: missing parameter owner"))?;
            if !file.authoritative
                || file.source_kind != "rho"
                || file.source_name != "character_dao.rho.gz"
                || file.bytes != bytes
            {
                return Err(format!("{path}: unexpected kart parameter owner"));
            }
            parse_single_byte_kart(&path, &bytes).map_err(|e| format!("{path}: {e}"))?
        } else {
            crate::host::bootstrap::parse_xml_bytes(&path, &bytes)?
        };
        Ok(Some((path, document)))
    }

    pub(crate) fn shared_model_folder(&mut self, logical: &str) -> Result<Option<String>, String> {
        Ok(self.kart_model_layers(logical)?.0)
    }

    pub(crate) fn kart_model_layers(
        &mut self,
        logical: &str,
    ) -> Result<(Option<String>, Option<[u32; 2]>), String> {
        let Some((_, document)) = self.kart_parameter_document(logical)? else {
            return Ok((None, None));
        };
        let body = if document["name"].as_str() == Some("BodyParam") {
            Some(&document)
        } else {
            document["children"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|node| node["name"] == "BodyParam")
        };
        let shared = self.shared_kart_folder(
            logical,
            body.and_then(|node| table_attr(node, "addModelFolder")),
        )?;
        // As in driver_appearance, a known single-palette body has no
        // secondary paint. A missing body or an authored color stays strict.
        let secondary = (self.is_p219()
            && body.is_some_and(|node| {
                table_attr(node, "secondColor").is_none()
                    && table_attr(node, "secondHighColor").is_none()
            }))
        .then_some([0, 0]);
        Ok((shared, secondary))
    }

    pub(crate) fn shared_kart_folder(
        &mut self,
        root: &str,
        authored: Option<&str>,
    ) -> Result<Option<String>, String> {
        let Some(folder) = authored.map(str::trim).filter(|folder| !folder.is_empty()) else {
            return Ok(None);
        };
        if !folder
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(format!("invalid addModelFolder {folder:?} for {root}"));
        }
        let (parent, _) = root.rsplit_once('/').ok_or("missing kart model root")?;
        let shared = format!("{parent}/{folder}");
        // A declared provider in the mixed layout can be an older kart.
        // Resolve its model once per request and use that root for all layers.
        if self.is_p2626() && parent == "kart_" {
            let classic = format!("kart/{folder}");
            if self.find(&format!("{shared}/model.1s"))?.is_none()
                && self.find(&format!("{classic}/model.1s"))?.is_some()
            {
                return Ok(Some(classic));
            }
        }
        Ok(Some(shared))
    }

    fn with_shared_kart<T>(
        &mut self,
        id: &str,
        mut resolve: impl FnMut(&mut Self, &[String]) -> Result<Option<(String, T)>, String>,
    ) -> Result<Option<(String, T)>, String> {
        for root in AssetKind::Kart.roots() {
            let logical = match id.split_once('/') {
                Some((namespace, _)) if namespace != *root => continue,
                Some(_) => id.to_owned(),
                None => format!("{root}/{id}"),
            };
            let Some(shared) = self.shared_model_folder(&logical)? else {
                continue;
            };
            let candidates = asset_files(AssetKind::Kart, &self.pack_region)
                .iter()
                .map(|file| format!("{shared}/{file}"))
                .collect::<Vec<_>>();
            if let Some((source, model)) = resolve(self, &candidates)? {
                let (_, file) = source
                    .rsplit_once('/')
                    .ok_or("invalid shared kart model path")?;
                // Keep the selected owner for BodyParam and ItemKart lookups.
                return Ok(Some((format!("{logical}/{file}"), model)));
            }
        }
        Ok(None)
    }

    fn closest_available(
        &mut self,
        kind: AssetKind,
        requested: &str,
    ) -> Result<Vec<String>, String> {
        let ranked = rank_ids(requested, &self.available_ids(kind)?);
        let mut out = Vec::new();
        for id in ranked {
            if out.len() >= 5 {
                break;
            }
            if self.has_asset(kind, &id)? {
                out.push(id);
            }
        }
        Ok(out)
    }

    fn has_asset(&mut self, kind: AssetKind, id: &str) -> Result<bool, String> {
        let candidates = asset_candidates(kind, id, &self.pack_region);
        Ok(self.find_first(&candidates)?.is_some())
    }

    fn missing_asset_error(&mut self, kind: AssetKind, id: &str) -> Result<String, String> {
        // Batch tests report the authored ID and missing path for each row.
        #[cfg(test)]
        if self.omit_asset_suggestions {
            return Ok(format_missing_asset_error(kind, id, &self.directory, &[]));
        }
        let suggestions = self.closest_available(kind, id)?;
        Ok(format_missing_asset_error(
            kind,
            id,
            &self.directory,
            &suggestions,
        ))
    }
}

fn verify_pack_file(path: &Path, expected: &str) -> Result<(), String> {
    let check = || -> std::io::Result<_> {
        let mut hash = Sha256::new();
        std::io::copy(
            &mut File::open(path)?.take(512 * 1024 * 1024 + 1),
            &mut hash,
        )?;
        Ok(hash.finalize())
    };
    let actual = check().map_err(|err| format!("{}: {err}", path.display()))?;
    if format!("{actual:x}") != expected {
        return Err(format!("{}: unexpected archive digest", path.display()));
    }
    Ok(())
}

/// Classifies a mount path by its exact top-level resource root. Underscored
/// roots are modern; plain roots are classic. Other roots (track/character/etc
/// prefixes) carry no layout information.
fn layout_of_root(mount_path: &str) -> Option<bool> {
    let root = mount_path.trim_matches('/').split(['/', '\\']).next()?;
    if root.eq_ignore_ascii_case("kart_") || root.eq_ignore_ascii_case("etc_") {
        Some(true)
    } else if root.eq_ignore_ascii_case("kart") || root.eq_ignore_ascii_case("etc") {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn parse_pack_document(bytes: &[u8]) -> Option<serde_json::Value> {
    read_pack_document(bytes).ok()
}

pub(crate) fn read_pack_document(bytes: &[u8]) -> Result<serde_json::Value, String> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return text_xml_root(bytes, false);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if body.trim_ascii_start().starts_with(b"<") {
        return text_archive_xml(body);
    }
    let mut reader = Reader::new(bytes, 4_000_000);
    let root = binary_xml(&mut reader)?;
    reader.finish()?;
    Ok(root)
}

// Shared by scenario and item tables. Keep the original pack diagnostics.
pub(crate) fn token(s: &str) -> Result<&str, String> {
    if s.is_empty()
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        Err("invalid story identifier".into())
    } else {
        Ok(s)
    }
}
pub(crate) fn document(client: &mut Client<'_>, path: &str) -> Result<Value, String> {
    let file = client
        .find_exact(path)?
        .ok_or_else(|| format!("missing story resource {path}"))?;
    read_pack_document(&file.bytes).map_err(|e| format!("{path}: {e}"))
}
pub(crate) fn rows<'a>(v: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    v["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |r| r["name"] == kind)
}
pub(crate) fn required<'a>(node: &'a Value, key: &str) -> Result<&'a str, String> {
    table_attr(node, key).ok_or_else(|| format!("story field {key} missing"))
}

pub(crate) fn table_attr<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|attribute| attribute["name"].as_str() == Some(key))
        .and_then(|attribute| attribute["value"].as_str())
}

pub(crate) fn kart_presentation_from_tables<T: std::borrow::Borrow<serde_json::Value>>(
    kart: &str,
    tables: impl IntoIterator<Item = Result<Option<T>, String>>,
) -> Result<KartPresentationMetadata, String> {
    let mut animation = None;
    let mut grade = None;
    let mut hide_character = false;
    let mut fixed_plate_id = None;
    let mut linked_character = None;
    for table in tables {
        let Some(root) = table? else { continue };
        let root = root.borrow();
        grade = grade.or_else(|| kart_grade_in_table(root, kart));
        let kart_row = kart_in_table(root, kart);
        if let Some(value) = kart_row
            .and_then(|node| table_attr(node, "characterAniType"))
            .filter(|_| animation.is_none())
        {
            animation.get_or_insert(
                value
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid characterAniType {value}"))?,
            );
        }
        if let Some(kart_row) = kart_row {
            fixed_plate_id = fixed_plate_id.or_else(|| {
                table_attr(kart_row, "fixedPlateId")
                    .and_then(|value| value.trim().parse::<u16>().ok())
            });
            hide_character |= matches!(table_attr(kart_row, "hideChar"), Some("true" | "1"));
            if linked_character.is_none() {
                linked_character = linked_character_in_table(root, kart_row)?;
            }
        }
    }
    Ok(KartPresentationMetadata {
        animation_type: animation.unwrap_or(0),
        grade,
        hide_character,
        fixed_plate_id,
        linked_character,
    })
}

/// A catalog namespace selects the model file. Item tables use the bare name.
pub(crate) fn kart_model_id(kart: &str) -> &str {
    kart.strip_prefix("kart/")
        .or_else(|| kart.strip_prefix("kart_/"))
        .unwrap_or(kart)
}

/// Keep the numeric identity and generation from one registration. An
/// overlay can bind the same name to another id or reuse a base id.
pub(crate) fn registered_kart<'a>(
    tables: impl IntoIterator<Item = &'a serde_json::Value>,
    kart: &str,
) -> Option<(u16, &'a str, u16)> {
    tables.into_iter().find_map(|table| {
        let row = kart_in_table(table, kart)?;
        let number = |key| {
            let value = table_attr(row, key)?;
            value
                .trim()
                .parse::<u16>()
                .inspect_err(|_| {
                    eprintln!("kart {kart}: ignoring registration with invalid {key} {value:?}");
                })
                .ok()
        };
        let grade = number("engineGrade")?;
        let id = number("id")?;
        Some((id, table_attr(row, "name")?.trim(), grade))
    })
}

pub(crate) fn kart_in_table<'a>(
    root: &'a serde_json::Value,
    kart: &str,
) -> Option<&'a serde_json::Value> {
    root["children"]
        .as_array()?
        .iter()
        .filter(|node| node["name"].as_str() == Some("kart"))
        .find(|node| {
            table_attr(node, "name").is_some_and(|name| name.trim().eq_ignore_ascii_case(kart))
        })
}
fn kart_grade_in_table(root: &serde_json::Value, kart: &str) -> Option<f64> {
    let raw = table_attr(kart_in_table(root, kart)?, "engineGrade")?;
    let grade = parse_decimal_number(raw)
        .filter(|grade| grade.is_finite() && grade.fract() == 0. && (0. ..=9.).contains(grade));
    if grade.is_none() {
        eprintln!("kart {kart}: ignoring invalid presentation engineGrade {raw:?}");
    }
    grade
}

fn linked_character_in_table(
    root: &serde_json::Value,
    kart_row: &serde_json::Value,
) -> Result<Option<KartLinkedCharacter>, String> {
    let Some(value) = table_attr(kart_row, "linkCharacterId")
        .filter(|value| !value.trim().is_empty() && *value != "0")
    else {
        return Ok(None);
    };
    let id = value
        .parse::<u16>()
        .map_err(|_| "Invalid linkCharacterId in item table")?;
    let character = root["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| {
            row["name"] == "character"
                && table_attr(row, "id").and_then(|value| value.parse::<u16>().ok()) == Some(id)
        })
        .ok_or("linked character item is missing from item table")?;
    let name = table_attr(character, "name")
        .map(str::trim)
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
        .ok_or("linked character item has no model name")?
        .to_owned();
    let animation_type = table_attr(character, "characterAniType")
        .map(str::parse::<u8>)
        .transpose()
        .map_err(|_| "Invalid linked character animation type")?
        .unwrap_or(0);
    Ok(Some(KartLinkedCharacter {
        name,
        animation_type,
        always: matches!(
            table_attr(kart_row, "alwaysLinkCharacter"),
            Some("true" | "1")
        ),
    }))
}

fn asset_candidates(kind: AssetKind, id: &str, region: &str) -> Vec<String> {
    let files = asset_files(kind, region);
    let mut out = Vec::new();
    for root in kind.roots() {
        for file in &files {
            out.push(format!("{root}/{id}/{file}"));
        }
    }
    out
}

fn parse_single_byte_kart(path: &str, bytes: &[u8]) -> Result<Value, String> {
    // Bind the exception to the original members, including their declaration.
    // Even a printable edit may change a driving parameter or redirect a model.
    let expected = match path.to_ascii_lowercase().as_str() {
        "kart_/porschetaycan4s/param@cn.xml" => {
            "42d61b7169fe19e71758004b6f5ecb486ed1e68990b28c4c6b1eb30155685d56"
        }
        "kart_/ventusx/param@cn.xml" => {
            "093b850a11005f66eb37bc77916c052d507854d95edb886b499a576f6f52c169"
        }
        "kart_/cottonv1/param@cn.xml" => {
            "23c2f1c31af2edad007685c5bedc29c6d64897164f8b894e501b0a2c9c00fed9"
        }
        "kart_/cottonv1_be/param@cn.xml" => {
            "a4e4dd7b36fc8f75c48c75cc3f336b3c627ec61a833a2fd2dd690141492829b7"
        }
        _ => return Err("unexpected single-byte kart parameter path".into()),
    };
    if !bytes.starts_with(b"<?xml version='1.0' encoding='UTF-16'?>")
        || !bytes
            .iter()
            .all(|&b| matches!(b, b' '..=b'~' | b'\t' | b'\r' | b'\n'))
        || format!("{:x}", Sha256::digest(bytes)) != expected
    {
        return Err("invalid single-byte kart parameters".into());
    }
    text_archive_xml(bytes)
}

fn parameter_candidates(root: &str) -> Vec<String> {
    PARAMETER_FILES
        .iter()
        .map(|name| format!("{root}/{name}"))
        .collect()
}

fn ui_locale_path(path: &str, region: &str) -> Option<String> {
    if region.len() != 2 || region == "zz" {
        return None;
    }
    let (stem, extension) = path.rsplit_once('.')?;
    let base = stem.strip_suffix("@zz")?;
    Some(format!("{base}@{region}.{extension}"))
}

fn ui_override_candidates(paths: &[String], region: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for suffix in [format!("@{region}"), "@zz".into(), String::new()] {
        for path in paths {
            let candidate = match path.rsplit_once('.') {
                Some((stem, extension)) => {
                    let base = stem
                        .rsplit_once('@')
                        .filter(|(_, locale)| ["cn", "kr", "tw", "en", "zz"].contains(locale))
                        .map_or(stem, |(base, _)| base);
                    format!("{base}{suffix}.{extension}")
                }
                None => path.clone(),
            };
            if seen.insert(candidate.clone()) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}

fn localized_order(region: &str) -> Vec<String> {
    let mut regions = Vec::new();
    let region = region.to_ascii_lowercase();
    if !region.is_empty() && region != "unknown" {
        regions.push(region);
    }
    for name in ["cn", "kr", "tw", "jp", "ru", "th", "vn"] {
        if !regions.iter().any(|existing| existing == name) {
            regions.push(name.to_owned());
        }
    }
    regions
}

fn asset_files(kind: AssetKind, region: &str) -> Vec<String> {
    let stem = match kind {
        AssetKind::Track => "track",
        AssetKind::Kart | AssetKind::Character => "model",
    };
    let mut out = vec![format!("{stem}.1s")];
    for suffix in localized_order(region) {
        out.push(format!("{stem}_{suffix}.1s"));
    }
    out
}

fn asset_file_name_matches(kind: AssetKind, name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 8 || !bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".1s") {
        return false;
    }
    match kind {
        AssetKind::Track => {
            bytes[..5].eq_ignore_ascii_case(b"track")
                && !bytes
                    .windows(3)
                    .any(|part| part.eq_ignore_ascii_case(b"rvs"))
        }
        AssetKind::Kart | AssetKind::Character => {
            bytes[..5].eq_ignore_ascii_case(b"model") && bytes[5] != b'2'
        }
    }
}

fn normalized_path(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

fn path_parts(path: &str) -> impl DoubleEndedIterator<Item = &str> {
    path.split(['/', '\\']).filter(|part| !part.is_empty())
}

fn join_virtual(mount_path: &str, entry: &str) -> String {
    let mount = mount_path.trim_matches('/').replace('\\', "/");
    let entry = entry.trim_start_matches('/').replace('\\', "/");
    if mount.is_empty() {
        entry
    } else if entry.is_empty() {
        mount
    } else {
        format!("{mount}/{entry}")
    }
}

fn mount_relative<'a>(prefix: &str, path: &'a str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(path);
    }
    (path
        .get(..prefix.len())
        .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
        && path.as_bytes().get(prefix.len()) == Some(&b'/'))
    .then(|| &path[prefix.len() + 1..])
}

fn mount_relevant(mount_path: &str, dir: &str) -> bool {
    let mount = mount_path.trim_matches('/');
    let dir = dir.trim_matches('/');
    mount.eq_ignore_ascii_case(dir)
        || mount_relative(mount, dir).is_some()
        || (!dir.is_empty() && mount_relative(dir, mount).is_some())
}

fn rank_ids(requested: &str, available: &[String]) -> Vec<String> {
    let mut ranked = available.to_vec();
    let query = requested.to_ascii_lowercase();
    ranked.sort_by_cached_key(|id| {
        let candidate = id.to_ascii_lowercase();
        (
            match_class(&query, &candidate),
            crate::levenshtein(&query, &candidate),
            candidate.len().abs_diff(query.len()),
            candidate,
        )
    });
    ranked
}

fn match_class(query: &str, candidate: &str) -> u8 {
    if candidate == query {
        0
    } else if candidate.contains(query) || query.contains(candidate) {
        1
    } else {
        2
    }
}

fn format_missing_asset_error(
    kind: AssetKind,
    id: &str,
    directory: &Path,
    suggestions: &[String],
) -> String {
    let mut message = format!(
        "missing {} asset \"{}\" in pack {}: {}",
        kind.label(),
        id,
        directory.display(),
        kind.expected_layout(id)
    );
    if suggestions.is_empty() {
        message.push_str(&format!(
            "; no {} assets were found in this pack",
            kind.label()
        ));
    } else {
        message.push_str(&format!(
            "; available {} IDs include: {}",
            kind.label(),
            suggestions.join(", ")
        ));
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn p2626_missing_shared_character_and_crazy_member_fail_closed() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let mut c = Client::open_with_region(Path::new(&data), Region::Cn)?;
        assert!(c.is_p2626());
        // Keep a valid ordinary track in the requested directory but remove
        // its variant, and leave the character parameter without its model.
        let mut mounts = c.mounts()?.to_vec();
        mounts.retain(|m| {
            !matches!(
                m.mount_path.as_str(),
                "character_/bazzi" | "track_/factory_I04"
            )
        });
        let mut ordinary = mounts
            .iter()
            .find(|m| m.mount_path == "track_/transFormer_I01")
            .ok_or("missing ordinary track")?
            .clone();
        ordinary.mount_path = "track_/factory_I04".into();
        mounts.push(ordinary);
        c.declared_mounts = Ok(Arc::new(MountIndex::new(mounts.into())));
        assert_eq!(
            c.read_character("invisible").unwrap_err(),
            "missing shared character model character_/bazzi/model.1s"
        );
        assert!(c.read_character("dao").is_ok());
        let characters = c.available_ids(AssetKind::Character)?;
        assert!(characters.iter().any(|s| s == "dao"));
        assert!(!characters.iter().any(|s| s == "invisible"));
        assert_eq!(
            c.read_track("factory_I04")?.path,
            "track_/factory_I04/track.1s"
        );
        assert_eq!(
            c.read_track("factory_I04:track_crz").err().as_deref(),
            Some("Missing authored track variant factory_I04:track_crz")
        );
        // A different course can even have the same number of item cubes.
        let mut mounts = c.mounts()?.to_vec();
        mounts.retain(|m| m.mount_path != "track_/factory_I04");
        let other = mounts
            .iter_mut()
            .find(|m| m.mount_path == "track_/gold_I03")
            .ok_or("missing other variant")?;
        other.mount_path = "track_/factory_I04".into();
        c.declared_mounts = Ok(Arc::new(MountIndex::new(mounts.into())));
        assert!(c
            .read_track("factory_I04:track_crz")
            .err()
            .is_some_and(|e| e.starts_with("wrong archive")));
        Ok(())
    }

    #[test]
    fn indexed_mounts_keep_all_owners_and_longest_prefix_first() {
        let rows = [
            "", "Kart", "kart/a", "KART/A", "kart/ä", "kart_", "kart/", "",
        ]
        .into_iter()
        .enumerate()
        .map(|(key, prefix)| MountInfo {
            file_name: String::new(),
            key: key as u32,
            mount_path: prefix.into(),
            media_size: None,
            data_hash: None,
        })
        .collect();
        let index = MountIndex::new(rows);
        for path in [
            "kart/a/model.1s",
            "KART/A",
            "kart_/a/b",
            "kart/Ä/a",
            "kart/ä/b",
            "kart//x",
            "/x",
            "kart",
            "",
        ] {
            let mut expected: Vec<_> = index
                .rows
                .iter()
                .filter_map(|row| mount_relative(&row.mount_path, path).map(|name| (row, name)))
                .collect();
            expected.sort_by_key(|(row, _)| std::cmp::Reverse(row.mount_path.len()));
            assert_eq!(
                index
                    .candidates(path)
                    .map(|(row, name)| (row.key, name))
                    .collect::<Vec<_>>(),
                expected
                    .into_iter()
                    .map(|(row, name)| (row.key, name))
                    .collect::<Vec<_>>(),
                "{path}"
            );
        }
    }

    #[test]
    fn item_table_preserves_legacy_bom_and_training_filters() {
        let xml = r#"<?xml version="1.0" encoding="UTF-16"?><items><kart name="one"/><kart name="two"/><color/><character/><plate id="7"/></items>"#;
        let bytes: Vec<_> = [0xff, 0xfe]
            .into_iter()
            .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let full = ItemTable::parse(&bytes, None);
        assert!(Arc::ptr_eq(
            full.raw.as_ref().unwrap(),
            full.equipment.as_ref().unwrap()
        ));
        assert_eq!(full.raw.unwrap()["children"].as_array().unwrap().len(), 5);
        let legacy = ItemTable::parse(&[&[0xef, 0xbb, 0xbf][..], &bytes].concat(), Some("two"));
        assert!(legacy.raw.is_err());
        let filtered = legacy.equipment.unwrap();
        let rows = filtered["children"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(table_attr(&rows[3], "id"), Some("7"));
        assert_eq!(table_attr(&rows[0], "name"), Some("two"));
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_incomplete_pack_reports_the_original_first_error() {
        let source = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let pack = tempfile::tempdir().unwrap();
        fs::copy(source.join("aaa.pk"), pack.path().join("aaa.pk")).unwrap();
        fs::write(pack.path().join("track_.rho"), b"broken").unwrap();
        let discover = |selectors| {
            crate::RacePack::discover_for_race(pack.path(), Region::Cn, selectors, &mut |_| {})
                .err()
                .unwrap()
        };
        let first = discover(None);
        assert!(first.contains(".rho"));
        assert_eq!(
            discover(Some(["village_R01", "dragonSaberX", "bazzi"])),
            first
        );
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_tables_are_scoped_to_client_and_training_selection() -> Result<(), String> {
        use crate::discovery::{load_item_names, region_order, PaintTable};
        let directory = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let mut client = Client::open_with_region(&directory, Region::Cn)?;
        let locales = region_order(client.region(), true);
        let paints = PaintTable::load(&mut client);
        let names = load_item_names(&mut client, &locales);
        let base = client.catalog_table("etc_/itemTable.kml")?.unwrap();
        client.finish_discovery();
        client.begin_equipment_reads();
        assert!(Arc::ptr_eq(
            &base,
            &client.equipment_table("etc_/itemTable.kml")?.unwrap()
        ));
        assert!(Arc::ptr_eq(&names, &load_item_names(&mut client, &locales)));
        crate::host::cosmetics::equipment_catalog(&mut client)?;
        client.kart_animation_and_grade("dragonSaberX")?;
        assert!(Arc::ptr_eq(&paints, &PaintTable::load(&mut client)));
        assert!(client.end_equipment_reads().is_empty());
        client.release_item_tables();
        assert!(
            client.paints.is_none()
                && client.item_names.is_none()
                && client.equipment_catalog.is_none()
        );
        assert!(!Arc::ptr_eq(
            &base,
            &client.catalog_table("etc_/itemTable.kml")?.unwrap()
        ));
        for region in [Region::Cn, Region::Auto] {
            let mut next = Client::open_with_region(&directory, region)?;
            assert!(!Arc::ptr_eq(
                &base,
                &next.catalog_table("etc_/itemTable.kml")?.unwrap()
            ));
        }
        client.select_training_kart("dragonSaberX");
        let training = client.catalog_table("etc_/itemTable.kml")?.unwrap();
        client.select_training_kart("cotton6R");
        assert!(!Arc::ptr_eq(
            &training,
            &client.catalog_table("etc_/itemTable.kml")?.unwrap()
        ));
        Ok(())
    }

    #[test]
    fn race_client_pins_index_across_replays_and_reloads_for_new_candidates() {
        struct TestPack(PathBuf);
        impl Drop for TestPack {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let directory =
            std::env::temp_dir().join(format!("openkart-race-client-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let pack = TestPack(directory);
        let index_path = pack.0.join("aaa.pk");
        // Empty binary XML root with no attributes or children.
        let payload = [0; 16];
        let mut wire = ((6 + payload.len()) as u32).to_le_bytes().to_vec();
        wire.extend([0x53, 0]);
        wire.extend(openkart_archive::checksum(&payload, 0).to_le_bytes());
        wire.extend(payload);
        fs::write(&index_path, &wire).unwrap();

        let mut client = Client::open_race(pack.0.clone(), Region::Cn).unwrap();
        let mounts = client.mounts().unwrap();
        client.rho5 = Some(Vec::new());
        client.p2626_race_files = Some(P2626RaceFiles::new());
        let mut selection = crate::RacePack {
            records: crate::Records::Disabled,
            directory: Some(pack.0.clone()),
            region: Region::Cn,
            prepared: Some(client),
        };
        fs::remove_file(&index_path).unwrap();
        let mut client = selection.take_client().unwrap();
        assert!(Arc::ptr_eq(&mounts, &client.mounts().unwrap()));
        assert!(selection.take_client().is_err());
        let a = b"<?xml version='1.0' encoding='UTF-16'?><a/>";
        let b = b"<?xml version='1.0' encoding='UTF-16'?><b/>";
        client
            .item_tables
            .insert("base".into(), ItemTable::parse(a, None));
        client
            .item_tables
            .insert("overlay".into(), ItemTable::parse(b, None));
        client
            .item_tables
            .insert("invalid".into(), ItemTable::parse(&[0xff, 0xfe, 0], None));
        let first = client.catalog_table("base").unwrap().unwrap();
        assert!(Arc::ptr_eq(
            &first,
            &client.equipment_table("base").unwrap().unwrap()
        ));
        assert_eq!(
            client.catalog_table("overlay").unwrap().unwrap()["name"],
            "b"
        );
        assert!(client
            .catalog_table("invalid")
            .unwrap_err()
            .contains("invalid item table"));
        assert!(client
            .equipment_table("invalid")
            .unwrap_err()
            .starts_with("invalid: "));
        client.release_archives();
        assert!(client.item_tables.is_empty());
        assert!(Arc::ptr_eq(&mounts, &client.mounts().unwrap()));
        assert_eq!(client.region(), "cn");
        assert!(client.rho5.is_none() && client.p2626_race_files.is_none());
        assert!(Client::open_race(pack.0.clone(), Region::Cn).is_err());

        fs::write(index_path, wire).unwrap();
        let retry = selection.take_client().unwrap();
        assert_eq!(retry.region(), "cn");
        assert!(retry.item_tables.is_empty());
        assert!(!Arc::ptr_eq(&mounts, &retry.mounts().unwrap()));
        let next = Client::open_race(pack.0.clone(), Region::Kr).unwrap();
        assert_eq!(next.region(), "kr");
        assert!(!Arc::ptr_eq(&mounts, &next.mounts().unwrap()));
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn resolve(candidates: &[String], available: &[&str]) -> Option<String> {
        let available = strings(available);
        candidates
            .iter()
            .find(|candidate| {
                available
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(candidate))
            })
            .cloned()
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_declared_owners_and_verified_toon_from_local_pack() {
        let dir = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
        let mut client = Client::open(Path::new(&dir)).unwrap();
        assert!(client.modern_layout().unwrap());
        assert_eq!(client.resource_version().unwrap(), "p2626");
        assert!(client
            .read_kart("kart/cotton_9th")
            .unwrap()
            .0
            .starts_with("kart/"));
        let table = client.find_exact("etc_/itemTable.kml").unwrap().unwrap();
        assert_eq!(table.source_name, "character_erini.rho.gz");
        assert_eq!(
            format!("{:x}", Sha256::digest(&table.bytes)),
            "ea2faf2034c92ae2490eb741b6c0c3cbc1c9897bf5711d41edb7d904c01136bb"
        );
        assert_eq!(
            client.find("etc_/itemTable.kml").unwrap().unwrap(),
            table.bytes
        );
        assert!(client
            .p2626_race_member("etc_/itemTable.kml")
            .unwrap()
            .is_none());
        let common = client.find_exact("etc_/ppl.xml").unwrap().unwrap();
        assert_eq!(common.source_name, "DataPack1_00000.rho5");
        assert!(!common.authoritative);
        assert_eq!(
            text_archive_xml(&common.bytes).unwrap()["name"],
            "pplCommon"
        );
        assert_eq!(client.find("etc_/ppl.xml").unwrap().unwrap(), common.bytes);
        assert!(client.find("etc/ppl.xml").unwrap().is_none());
        for path in ["etc_/rain.png", "etc_/lensFlare.png"] {
            let file = client.find_exact(path).unwrap().unwrap();
            assert_eq!(file.source_name, P2626_RACE_PART);
            assert!(!file.authoritative);
            assert_eq!(file.bytes, client.find(path).unwrap().unwrap());
        }
        #[cfg(feature = "desktop")]
        for image in [
            openkart_race_engine::race_environment::EnvironmentImage::Lens,
            openkart_race_engine::race_environment::EnvironmentImage::Rain,
        ] {
            let mut file = client.find_exact(image.path(true)).unwrap().unwrap();
            client
                .validate_environment_source(image, true, &file)
                .unwrap();
            image.decode_for_layout(true, &file.bytes).unwrap();
            file.bytes[0] ^= 1;
            assert!(client
                .validate_environment_source(image, true, &file)
                .is_err());
            file.bytes[0] ^= 1;
            file.source_name = "DataPack1_00001.rho5".into();
            assert!(client
                .validate_environment_source(image, true, &file)
                .is_err());
        }
        assert!(client.p2626_race_member("etc_/snow.png").unwrap().is_none());
        let toon = client.find_exact("etc_/toon.png").unwrap().unwrap();
        assert_eq!(toon.source_name, "DataPack1_00000.rho5");
        assert!(!toon.authoritative);
        assert!(client.find("etc/toon.png").unwrap().is_none());
        assert_eq!(client.find("etc_/toon.png").unwrap().unwrap(), toon.bytes);
        assert!(verify_pack_file(
            &Path::new(&dir).join("DataPack1_00001.rho5"),
            "beff3273cfd48b6f94005a3acaa7b90cef5baef6294eae8ba5cf90b85f471368"
        )
        .unwrap_err()
        .contains("unexpected archive digest"));
        client.index = PackIndex::Other;
        assert!(client
            .modern_layout()
            .unwrap_err()
            .contains("mixes classic and modern"));
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_single_byte_kart_requires_an_intact_unique_declared_member() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
        let mut client = Client::open(Path::new(&data))?;
        let root = "kart_/cottonV1";
        let (path, bytes) = client.find_parameter(root)?.unwrap();
        assert!(crate::host::bootstrap::parse_xml_bytes(&path, &bytes).is_err());
        let original = parse_single_byte_kart(&path, &bytes)?;
        assert_eq!(client.kart_parameter_document(root)?.unwrap().1, original);
        assert_eq!(table_attr(&original, "TachometerName"), Some("dual_v1"));
        let (other, _) = client.find_in_rho5_with_provenance(&path)?.unwrap();
        let alternate = crate::host::bootstrap::parse_xml_bytes(&path, &other)?;
        assert_ne!(table_attr(&alternate, "TachometerName"), Some("dual_v1"));
        assert!(parse_single_byte_kart(&path, &other).is_err());
        assert!(parse_single_byte_kart("kart_/cottonV1_BE/param@cn.xml", &bytes).is_err());
        assert!(parse_single_byte_kart("kart_/cottonV1/param.xml", &bytes).is_err());
        assert!(parse_single_byte_kart(&path, &bytes[..bytes.len() - 1]).is_err());
        for (needle, replacement) in [
            ("UTF-16", "UTF-8"),
            ("1.0", "1.1"),
            ("154", "155"),
            ("154", "1\0 54"),
            ("154", "1\u{7f}54"),
            ("154", "1é54"),
            ("154", "1\u{b}54"),
        ] {
            let altered = std::str::from_utf8(&bytes)
                .unwrap()
                .replacen(needle, replacement, 1);
            assert!(parse_single_byte_kart(&path, altered.as_bytes()).is_err());
        }

        let (utf_path, utf_bytes) = client.find_parameter("kart_/baramX")?.unwrap();
        assert!(utf_bytes.starts_with(&[255, 254]));
        assert_eq!(
            client.kart_parameter_document("kart_/baramX")?.unwrap().1,
            crate::host::bootstrap::parse_xml_bytes(&utf_path, &utf_bytes)?
        );
        client.region_override = Region::Kr;
        assert!(client.kart_parameter_document(root).is_err());
        client.region_override = Region::Cn;
        let mut mounts = client.mounts()?.to_vec();
        let owner = mounts
            .iter()
            .find(|m| {
                m.file_name == "character_dao.rho.gz"
                    && mount_relative(&m.mount_path, &path).is_some()
            })
            .unwrap()
            .clone();
        mounts.push(owner);
        client.declared_mounts = Ok(Arc::new(MountIndex::new(mounts.into())));
        assert!(client
            .kart_parameter_document(root)
            .unwrap_err()
            .contains("multiple exact pack owners"));
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_kart_parts_keep_declared_parameters_and_shared_owners() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
        let mut client = Client::open(Path::new(&data))?;
        assert!(client.is_p2626());
        let ids = client.available_ids(AssetKind::Kart)?;
        for (id, provider) in [
            ("kart/burst13", "kart/burst12"),
            ("kart_/duck3R", "kart/duck3"),
            ("kart_/yubusV1", "kart_/cottonV1"),
        ] {
            assert!(ids.iter().any(|name| name == id), "{id}");
            assert_eq!(client.shared_model_folder(id)?.as_deref(), Some(provider));
            let (path, model) = client.read_kart(id)?;
            assert_eq!(path, format!("{id}/model.1s"));
            assert_eq!(model, client.read_kart(provider)?.1);
        }
        let declared = client.find_exact("kart_/cottonV1/param@cn.xml")?.unwrap();
        assert_eq!(declared.source_kind, "rho");
        assert_eq!(
            client.find_parameter("kart_/cottonV1")?.unwrap().1,
            declared.bytes
        );
        for (id, part) in [
            ("kart_/slrProX", "DataPack2_00000.rho5"),
            ("kart_/cottonV1", "DataPack2_00001.rho5"),
        ] {
            let file = client.find_exact(&format!("{id}/model.1s"))?.unwrap();
            assert_eq!(file.source_name, part);
            assert!(!file.authoritative);
            assert_eq!(file.bytes, client.read_kart(id)?.1);
            assert!(ids.iter().any(|name| name == id));
        }
        assert!(client
            .shared_kart_folder("kart_/duck3R", Some("../duck3"))
            .is_err());
        client.omit_asset_suggestions();
        assert!(client.read_kart("kart/duck3R").is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_registered_course_members_keep_their_owners() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let mut client = Client::open_with_region(Path::new(&data), Region::Cn)?;
        assert!(client.is_p2626());
        let ids = client.available_ids(AssetKind::Track)?;
        assert!(!ids.iter().any(|id| id == "moonhill_P01"));
        assert!(client.find("track_/moonhill_P01/track.1s")?.is_none());
        for (id, part) in [
            ("abyss_I01", 0),
            ("god_I01", 1),
            ("god_R02", 2),
            ("village_I13", 3),
            ("camelot_I02", 4),
            ("camelot_I03", 5),
            ("olympos_S03", 6),
            ("mine_R05", 7),
        ] {
            assert!(ids.iter().any(|name| name == id));
            let asset = client.read_track(id)?;
            assert_eq!(asset.path, format!("track_/{id}/track.1s"));
            let file = client.find_exact(&asset.path)?.ok_or("missing course")?;
            assert_eq!(file.source_name, format!("DataPack3_{part:05}.rho5"));
            assert!(!file.authoritative && !asset.absence_authoritative);
            assert!(file.bytes == asset.bytes);
            openkart_resources::parse_track(&asset.bytes)?;
        }
        let card = client
            .find_exact("track_/god_I01/xt_trackCard.png")?
            .unwrap();
        assert!(card.authoritative);
        assert_eq!(card.source_kind, "rho");
        let reverse = client.read_track("village_I13:track_rvs")?;
        assert_eq!(reverse.path, "track_/village_I13/track_rvs.1s");
        assert!(reverse.bytes != client.read_track("village_I13")?.bytes);

        // A valid part alone grants neither an unregistered reverse course
        // nor a missing ordinary course.
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let part = "DataPack3_00003.rho5";
        fs::copy(Path::new(&data).join(part), dir.path().join(part)).map_err(|e| e.to_string())?;
        let mut table = document(&mut client, "track_/common/track@zz.bml")?;
        table["children"]
            .as_array_mut()
            .unwrap()
            .retain(|row| row["name"] != "track_rvs");
        let limited = P2626Tracks::open(dir.path(), &table)?;
        assert!(limited.find("track_/village_I13/track.1s")?.is_some());
        assert!(limited.find(&reverse.path)?.is_none());
        assert!(limited.find("track_/god_I01/track.1s")?.is_none());
        fs::rename(
            dir.path().join(part),
            dir.path().join("DataPack3_00001.rho5"),
        )
        .map_err(|e| e.to_string())?;
        assert!(P2626Tracks::open(dir.path(), &table)
            .err()
            .is_some_and(|e| e.contains("unexpected archive digest")));
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_rejects_missing_or_wrong_advertisement_part() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let index = dir.path().join("aaa.pk");
        fs::copy(Path::new(&data).join("aaa.pk"), &index).map_err(|e| e.to_string())?;
        let mut client = Client::open(dir.path())?;
        assert!(client.is_p2626());
        let missing = client
            .p2626_race_member(P2626_ADVERTISEMENT_COMMON)
            .unwrap_err();
        assert!(missing.contains("etc_/ppl.xml") && missing.contains(P2626_RACE_PART));
        fs::copy(&index, dir.path().join(P2626_RACE_PART)).map_err(|e| e.to_string())?;
        let wrong = client
            .p2626_race_member(P2626_ADVERTISEMENT_COMMON)
            .unwrap_err();
        assert!(wrong.contains("unexpected archive digest"));
        assert!(client
            .ensure_p2626_karts()
            .unwrap_err()
            .contains("DataPack2_00000.rho5"));
        fs::copy(&index, dir.path().join("DataPack2_00000.rho5")).map_err(|e| e.to_string())?;
        assert!(client
            .ensure_p2626_karts()
            .unwrap_err()
            .contains("unexpected archive digest"));
        assert!(client.rho5.is_none());
        assert!(client.p2626_race_files.is_none());
        Ok(())
    }

    #[test]
    fn p1243_requires_the_exact_cn_index() {
        let digest = "9ddd7a52f913b79608c35a65fd16187372e978cb37d7111ca1fbcea6d4d6a48d";
        assert_eq!(PackIndex::identify(digest, "cn"), PackIndex::P1243Cn);
        assert_eq!(PackIndex::identify(digest, "kr"), PackIndex::Other);
        assert_eq!(PackIndex::identify(&digest[1..], "cn"), PackIndex::Other);
    }

    #[test]
    fn p2626_index_identity_requires_exact_digest_and_region() {
        let digest = "b825fb27a17ed4e4a3d26478fa9f531d11f8028e844b99d1c0a86ba0cb82bda6";
        assert_eq!(PackIndex::identify(digest, "cn"), PackIndex::P2626Cn);
        assert_eq!(PackIndex::identify(digest, "tw"), PackIndex::Other);
        assert_eq!(
            PackIndex::identify(&digest.replace('b', "0"), "cn"),
            PackIndex::Other
        );
    }

    #[test]
    fn ui_override_checks_all_regional_variants_before_shared_and_plain_files() {
        let candidates =
            ui_override_candidates(&strings(&["gui_/meter@cn.png", "gui/meter.png"]), "kr");
        assert_eq!(
            candidates,
            strings(&[
                "gui_/meter@kr.png",
                "gui/meter@kr.png",
                "gui_/meter@zz.png",
                "gui/meter@zz.png",
                "gui_/meter.png",
                "gui/meter.png",
            ])
        );
        assert_eq!(
            ui_override_candidates(&strings(&["stage_/common/action/start@zz.1s"]), "zz"),
            strings(&[
                "stage_/common/action/start@zz.1s",
                "stage_/common/action/start.1s"
            ])
        );
    }

    #[test]
    fn asset_candidates_cover_plain_and_underscored_roots_and_localized_files() {
        let tracks = asset_candidates(AssetKind::Track, "village_R01", "cn");
        assert!(tracks.contains(&"track_/village_R01/track.1s".to_owned()));
        assert!(tracks.contains(&"track/village_R01/track.1s".to_owned()));
        assert!(tracks.contains(&"track_/village_R01/track_cn.1s".to_owned()));
        assert!(tracks.contains(&"track/village_R01/track_cn.1s".to_owned()));
        let karts = asset_candidates(AssetKind::Kart, "practiceR4", "cn");
        assert!(karts.contains(&"kart_/practiceR4/model.1s".to_owned()));
        assert!(karts.contains(&"kart/practiceR4/model.1s".to_owned()));
        let characters = asset_candidates(AssetKind::Character, "dao", "cn");
        assert!(characters.contains(&"character_/dao/model.1s".to_owned()));
        assert!(characters.contains(&"character/dao/model.1s".to_owned()));
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_catalog_enumerates_all_readable_shared_model_karts() {
        let directory = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(Path::new(&directory), Region::Cn).unwrap();
        let ids = client.available_ids(AssetKind::Kart).unwrap();
        assert_eq!(
            ids.len(),
            1447,
            "expected 1,310 existing karts + 137 shared-model karts"
        );
        for id in ["cotton6R", "jewelKart1R", "paragon1R", "bike5R", "dragon7R"] {
            assert!(ids.iter().any(|candidate| candidate == id), "missing {id}");
            let (path, bytes) = client.read_kart(id).unwrap();
            openkart_resources::parse_model(&bytes, "model")
                .unwrap_or_else(|error| panic!("{path}: {error}"));
        }
    }

    #[test]
    fn root_and_track_file_fallbacks_resolve_late_candidates() {
        let tracks = asset_candidates(AssetKind::Track, "village_R01", "cn");
        let found = resolve(&tracks, &["track/village_R01/track_cn.1s"]).unwrap();
        assert_eq!(found, "track/village_R01/track_cn.1s");
        let karts = asset_candidates(AssetKind::Kart, "practiceR4", "cn");
        let found = resolve(&karts, &["kart/practiceR4/model.1s"]).unwrap();
        assert_eq!(found, "kart/practiceR4/model.1s");
        let characters = asset_candidates(AssetKind::Character, "dao", "cn");
        let found = resolve(&characters, &["character/dao/model_cn.1s"]).unwrap();
        assert_eq!(found, "character/dao/model_cn.1s");
        assert!(resolve(&characters, &["unrelated/model.1s"]).is_none());
    }

    #[test]
    fn parameter_candidates_cover_all_supported_formats_in_order() {
        let candidates = parameter_candidates("kart_/practiceR4");
        let expected: Vec<String> = PARAMETER_FILES
            .iter()
            .map(|name| format!("kart_/practiceR4/{name}"))
            .collect();
        assert_eq!(candidates, expected);
        for available in [
            "kart_/practiceR4/param@cn.bml",
            "kart_/practiceR4/param@cn.eml",
            "kart_/practiceR4/param@cn.kml",
            "kart_/practiceR4/param@cn.xml",
            "kart_/practiceR4/param.bml",
            "kart_/practiceR4/param.eml",
            "kart_/practiceR4/param.kml",
            "kart_/practiceR4/param.xml",
        ] {
            assert_eq!(
                resolve(&candidates, &[available]).as_deref(),
                Some(available)
            );
        }
        assert_eq!(
            resolve(
                &candidates,
                &[
                    "kart_/practiceR4/param@cn.xml",
                    "kart_/practiceR4/param.xml"
                ]
            )
            .as_deref(),
            Some("kart_/practiceR4/param@cn.xml")
        );
    }

    #[test]
    fn paths_and_suggestions_preserve_authored_spelling() {
        assert_eq!(
            path_parts(r"//Kart_\a//b\").collect::<Vec<_>>(),
            ["Kart_", "a", "b"]
        );
        assert!(asset_file_name_matches(AssetKind::Kart, "MoDeL_tw.1S"));
        assert!(!asset_file_name_matches(AssetKind::Kart, "model2.1s"));
        assert!(!asset_file_name_matches(AssetKind::Track, "Track_Rvs.1s"));
        assert_eq!(crate::levenshtein("赛车", "飞车"), 1);
        assert_eq!(crate::levenshtein("", "赛车"), 2);
        assert_eq!(
            rank_ids("a", &strings(&["Ab", "aB", "A"])),
            ["A", "Ab", "aB"]
        );
    }

    #[test]
    fn missing_asset_errors_name_the_kind_id_and_nearby_ids() {
        let available = strings(&[
            "practiceR4",
            "mancarXUN",
            "battleKart",
            "alphaKart",
            "betaKart",
            "gammaKart",
            "deltaKart",
        ]);
        let ranked = rank_ids("practiceR5", &available);
        assert_eq!(ranked[0], "practiceR4");
        let suggestions = &ranked[..5];
        let error = format_missing_asset_error(
            AssetKind::Kart,
            "practiceR5",
            Path::new("pack"),
            suggestions,
        );
        assert!(error.contains("missing kart asset \"practiceR5\""));
        assert!(error.contains("pack"));
        assert!(error.contains("kart/practiceR5/ or kart_/practiceR5/"));
        let listed = error.split("include: ").nth(1).unwrap();
        assert_eq!(listed.split(", ").count(), 5);
        assert!(listed.contains("practiceR4"));
        let empty =
            format_missing_asset_error(AssetKind::Track, "missing_track", Path::new("pack"), &[]);
        assert!(empty.contains("missing track asset \"missing_track\""));
        assert!(empty.contains("no track assets were found in this pack"));
        let character = format_missing_asset_error(
            AssetKind::Character,
            "missing_character",
            Path::new("pack"),
            &strings(&["dao", "heroDao"]),
        );
        assert!(character.contains("missing character asset \"missing_character\""));
        assert!(character.contains("dao, heroDao"));
    }

    #[test]
    fn layout_classification_matches_exact_top_level_roots() {
        assert_eq!(layout_of_root("KaRt_\\Test"), Some(true));
        assert_eq!(layout_of_root("EtC\\Test"), Some(false));
        assert_eq!(layout_of_root("kart_"), Some(true));
        assert_eq!(layout_of_root("etc_"), Some(true));
        assert_eq!(layout_of_root("kart_/practiceR4"), Some(true));
        assert_eq!(layout_of_root("etc_/itemTable.kml"), Some(true));
        assert_eq!(layout_of_root("/kart_/"), Some(true));
        assert_eq!(layout_of_root("kart"), Some(false));
        assert_eq!(layout_of_root("etc"), Some(false));
        assert_eq!(layout_of_root("kart/practiceR4"), Some(false));
        assert_eq!(layout_of_root("etc/itemTable.bml"), Some(false));
        assert_eq!(layout_of_root("track_"), None);
        assert_eq!(layout_of_root("track_/village_R01"), None);
        assert_eq!(layout_of_root("character_bazzi"), None);
        assert_eq!(layout_of_root("kart_extra"), None);
        assert_eq!(layout_of_root("kartx"), None);
    }

    #[test]
    fn malformed_and_absent_grades_still_allow_a_graded_overlay() {
        let row = |grade: &str| {
            read_pack_document(
                format!("<?xml version='1.0' encoding='UTF-16'?><itemtable><kart name='same' id='5' {grade}/></itemtable>").as_bytes(),
            )
            .unwrap()
        };
        let overlay = row("engineGrade='4'");
        for base in [row(""), row("engineGrade='bad'")] {
            assert_eq!(registered_kart([&base], "same"), None);
            assert_eq!(
                registered_kart([&base, &overlay], "same"),
                Some((5, "same", 4))
            );
            let metadata =
                kart_presentation_from_tables("same", [Ok(Some(&base)), Ok(Some(&overlay))])
                    .unwrap();
            assert_eq!(metadata.grade, Some(4.0));
        }
        let first = row("engineGrade='3'");
        assert_eq!(
            registered_kart([&first, &overlay], "same"),
            Some((5, "same", 3))
        );
    }

    #[test]
    fn kart_grade_reads_authored_engine_grade_from_item_table_rows() {
        let table = serde_json::json!({
            "name": "itemtable",
            "children": [
                {"name": "kart", "attributes": [
                    {"name": "id", "value": "1170"},
                    {"name": "name", "value": "dragonSaberX"},
                    {"name": "engineGrade", "value": "7"}
                ]},
                {"name": "kart", "attributes": [
                    {"name": "id", "value": "82"},
                    {"name": "name", "value": "legacyOnly"}
                ]}
            ]
        });
        assert_eq!(kart_grade_in_table(&table, "dragonSaberX"), Some(7.0));
        assert_eq!(kart_grade_in_table(&table, "DRAGONSABERX"), Some(7.0));
        assert_eq!(kart_grade_in_table(&table, "legacyOnly"), None);
        assert_eq!(kart_grade_in_table(&table, "missing"), None);
    }

    #[test]
    fn kart_presentation_reads_later_localized_hide_and_link_fields() {
        let early = parse_pack_document(
            br#"<?xml version='1.0' encoding='UTF-16'?><itemtable>
            <kart name="test" engineGrade="7" characterAniType="2"/>
        </itemtable>"#,
        );
        let localized = parse_pack_document(
            br#"<?xml version='1.0' encoding='UTF-16'?><itemtable>
            <kart name="test" hideChar="true" linkCharacterId="17" characterAniType="4"/>
            <character id="17" name="bb9"/>
        </itemtable>"#,
        );
        let presentation =
            kart_presentation_from_tables("test", [Ok(early), Ok(localized)]).unwrap();
        assert_eq!(presentation.animation_type, 2);
        assert_eq!(presentation.grade, Some(7.));
        assert!(presentation.hide_character);
        assert_eq!(presentation.linked_character.unwrap().name, "bb9");
    }

    #[test]
    fn kart_item_table_resolves_linked_character_and_hidden_rider_flags() {
        let table = serde_json::json!({
            "name": "itemtable",
            "children": [
                {"name": "kart", "attributes": [
                    {"name": "id", "value": "944"},
                    {"name": "name", "value": "goldenball9"},
                    {"name": "characterAniType", "value": "2"},
                    {"name": "hideChar", "value": "true"},
                    {"name": "linkCharacterId", "value": "17"},
                    {"name": "alwaysLinkCharacter", "value": "1"}
                ]},
                {"name": "character", "attributes": [
                    {"name": "id", "value": "17"},
                    {"name": "name", "value": "bb9"},
                    {"name": "characterAniType", "value": "3"}
                ]}
            ]
        });
        let kart = kart_in_table(&table, "goldenball9").unwrap();
        assert_eq!(table_attr(kart, "hideChar"), Some("true"));
        assert_eq!(
            linked_character_in_table(&table, kart).unwrap(),
            Some(KartLinkedCharacter {
                name: "bb9".into(),
                animation_type: 3,
                always: true,
            })
        );
    }

    #[test]
    fn complete_data_pack_matches_reference_exact_part_counts() {
        assert!(is_complete_data_pack("DataPack1", &[0, 1]));
        assert!(is_complete_data_pack(
            "datapack2",
            &(0..22).collect::<Vec<_>>()
        ));
        assert!(is_complete_data_pack(
            "datapack3",
            &(0..32).collect::<Vec<_>>()
        ));
        assert!(is_complete_data_pack(
            "datapack4",
            &(0..7).collect::<Vec<_>>()
        ));
        // Exact reference contract: DataPack4 complete count is 7, not 8.
        assert!(!is_complete_data_pack(
            "datapack4",
            &(0..8).collect::<Vec<_>>()
        ));
        assert!(!is_complete_data_pack(
            "datapack4",
            &(0..6).collect::<Vec<_>>()
        ));
        assert!(!is_complete_data_pack("datapack1", &[0, 2]));
        assert!(!is_complete_data_pack("custompack", &[0, 1]));
    }
}

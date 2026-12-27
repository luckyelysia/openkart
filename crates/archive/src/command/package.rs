//! Package discovery, directory mounts and archive source planning.
use super::descriptor::{
    ArchiveSource, MergePart, MergedEntry, NamedPart, NamespaceMount, PartSource, ScheduledMount,
    SourceKind,
};
use super::request::VersionRequest;
use super::Owner;
use crate::mounts::{self, mounts, part_name, PackFolder, PackMount};
use crate::{allocate_path, encode_reply, err, join, loose_path, path_extension, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Serialize)]
struct ArchivePartition {
    loose: Vec<usize>,
    manifests: Vec<usize>,
    rho: Vec<usize>,
    rho5: Vec<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScheduledSource<'a> {
    expected: &'a Value,
    key: &'a Value,
    mount_path: &'a Value,
    source: usize,
}

#[derive(Serialize)]
struct LibrarySchedule<'a> {
    errors: Vec<String>,
    missing: usize,
    schedule: Vec<ScheduledSource<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveEntrySource<'a> {
    container_id: &'a str,
    entry: usize,
    extension: String,
    index: usize,
    kind: &'static str,
    name: String,
    path: String,
    source_name: &'a str,
}

#[derive(Serialize)]
struct PackMounts<'a> {
    mounts: Vec<PackMount<'a>>,
    region: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AllocatedPath {
    collision: bool,
    path: String,
}

#[derive(Serialize)]
struct MountedEntry {
    canonical: String,
    collision: bool,
    extension: String,
    path: String,
}

#[derive(Serialize)]
struct Rho5Plan<'a> {
    name: String,
    parts: Vec<PartPlan<'a>>,
}

#[derive(Serialize)]
struct PartPlan<'a> {
    id: u32,
    name: &'a str,
    size: usize,
    source: usize,
}

#[derive(Serialize)]
struct MergedIndex<'a> {
    files: Vec<MergedEntry<'a>>,
    name: &'a Value,
    parts: Vec<MergePart<'a>>,
    region: &'a Value,
}

pub(super) fn source_label(name: &str, kind: &str) -> Result<Vec<u8>> {
    encode_reply(if kind == "rho5" {
        format!("rho5:{}", name.to_lowercase())
    } else if kind == "loose" {
        format!("loose:{}", name.to_lowercase())
    } else {
        name.to_lowercase()
    })
}

pub(super) fn version(value: Option<&str>, change: VersionRequest) -> Result<Vec<u8>> {
    let text = value.unwrap_or("");
    match change {
        VersionRequest::Archive => encode_reply(text.to_string()),
        VersionRequest::Is => encode_reply(mounts::resource_version(text)),
        VersionRequest::Normalize => {
            let version = text.split('-').next().unwrap_or("");
            encode_reply(if mounts::resource_version(version) {
                version.to_string()
            } else {
                "unknown".to_string()
            })
        }
        VersionRequest::Region => encode_reply((text != "unknown").then(|| text.to_uppercase())),
        VersionRequest::Unknown => Err(err("RESOURCE_VERSION_OPERATION")),
    }
}

pub(super) fn library_partition(names: Vec<&str>) -> Result<Vec<u8>> {
    let mut rho = Vec::new();
    let mut rho5 = Vec::new();
    let mut manifests = Vec::new();
    let mut loose = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        let name = name.to_lowercase();
        if name.ends_with(".rho") {
            rho.push(i);
        } else if name.ends_with(".rho5")
            && name
                .rsplit_once('_')
                .map(|(_, tail)| tail.len() == 10 && tail[..5].bytes().all(|b| b.is_ascii_digit()))
                .unwrap_or(false)
        {
            rho5.push(i);
        } else if name == "aaa.pk" {
            manifests.push(i);
        } else {
            loose.push(i);
        }
    }
    encode_reply(ArchivePartition {
        rho,
        rho5,
        manifests,
        loose,
    })
}

pub(super) fn library_schedule(
    files: Vec<&str>,
    mounts: Vec<ScheduledMount<'_>>,
) -> Result<Vec<u8>> {
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, file) in files.into_iter().enumerate() {
        by_name.entry(file.to_lowercase()).or_default().push(index);
    }
    let mut used = HashSet::new();
    let mut schedule = Vec::new();
    let mut errors = Vec::new();
    let mut missing = 0;
    for mount in mounts {
        let key = mount.file_name.to_lowercase();
        if used.contains(&key) {
            continue;
        }
        match by_name.get(&key).map(Vec::as_slice).unwrap_or_default() {
            [] => missing += 1,
            [source] => {
                used.insert(key);
                schedule.push(ScheduledSource {
                    source: *source,
                    mount_path: mount.mount_path,
                    key: mount.key,
                    expected: mount.expected,
                });
            }
            _ => errors.push(format!(
                "{}: duplicate file names in selection; cannot determine mount target.",
                mount.file_name
            )),
        }
    }
    encode_reply(LibrarySchedule {
        schedule,
        errors,
        missing,
    })
}

pub(super) fn archive_source_plan(
    mounts: HashMap<&str, &str>,
    rho: Vec<ArchiveSource<'_>>,
    rho5: Vec<ArchiveSource<'_>>,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (kind, indexes) in [("rho", rho), ("rho5", rho5)] {
        for (index, archive) in indexes.into_iter().enumerate() {
            let name = archive.name;
            let mount = mounts
                .get(name)
                .map(|mount| (*mount).to_owned())
                .unwrap_or_else(|| {
                    if name.to_lowercase().ends_with(".rho") {
                        name[..name.len() - 4].replace('_', "/")
                    } else {
                        name.replace('_', "/")
                    }
                });
            for (entry, file) in archive.files.into_iter().enumerate() {
                let (path, source_name) = if kind == "rho" {
                    (format!("{}/{}", mount, file.path), name)
                } else {
                    let part = archive
                        .parts
                        .iter()
                        .find(|part| part.id == file.part_id)
                        .ok_or("RHO5_INDEX_PART")?;
                    (file.path.to_string(), part.name)
                };
                let file_name = file.name.map_or_else(
                    || path.rsplit('/').next().unwrap_or("").to_owned(),
                    str::to_owned,
                );
                out.push(ArchiveEntrySource {
                    kind,
                    index,
                    entry,
                    source_name,
                    container_id: name,
                    name: file_name,
                    extension: path.rsplit('.').next().unwrap_or("").to_lowercase(),
                    path,
                });
            }
        }
    }
    encode_reply(out)
}

pub(super) fn pack_mounts_at(
    folder: PackFolder<'_>,
    parent: &str,
    depth: usize,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    mounts(&folder, parent, depth, &mut out)?;
    encode_reply(out)
}

pub(super) fn pack_mounts(root: Result<PackFolder<'_>>) -> Result<Vec<u8>> {
    let root = root?;
    let mut out = Vec::new();
    mounts(&root, "", 0, &mut out)?;
    encode_reply(PackMounts {
        mounts: out,
        region: root.region(),
    })
}

pub(super) fn mount_create(o: &mut Owner, paths: Vec<String>) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.mount_paths.insert(id, paths);
    encode_reply(id)
}

pub(super) fn mount_for(o: &Owner, id: u32, path: &str) -> Result<Vec<u8>> {
    let mounts = o
        .mount_paths
        .get(&id)
        .ok_or_else(|| err("RESOURCE_MOUNTS_DISPOSED"))?;
    let key = path.to_lowercase();
    let mut best = None;
    let mut longest = 0;
    for (i, mount) in mounts.iter().enumerate() {
        let path = mount.to_lowercase();
        if (key == path || key.starts_with(&(path + "/")))
            && (best.is_none() || mount.encode_utf16().count() > longest)
        {
            best = Some(i);
            longest = mount.encode_utf16().count();
        }
    }
    encode_reply(best)
}

pub(super) fn mount_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.mount_paths.remove(&id);
    encode_reply(())
}

pub(super) fn namespace_start(o: &mut Owner) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.namespaces.insert(id, HashSet::new());
    encode_reply(id)
}

pub(super) fn namespace_allocate(
    o: &mut Owner,
    id: u32,
    path: &str,
    source: &str,
) -> Result<Vec<u8>> {
    let paths = o
        .namespaces
        .get_mut(&id)
        .ok_or_else(|| err("RESOURCE_NAMESPACE_DISPOSED"))?;
    let (path, collision) = allocate_path(paths, path, source);
    encode_reply(AllocatedPath { collision, path })
}

pub(super) fn namespace_mount_entries(
    o: &mut Owner,
    id: u32,
    kind: Result<SourceKind>,
    root: &str,
    entries: Result<Vec<NamespaceMount<'_>>>,
) -> Result<Vec<u8>> {
    let paths = o
        .namespaces
        .get_mut(&id)
        .ok_or("RESOURCE_NAMESPACE_DISPOSED")?;
    let rows = entries?;
    let kind = kind?;
    let admitted: Vec<_> = rows
        .into_iter()
        .map(|entry| {
            let (canonical, extension) = match kind {
                SourceKind::Rho => (join(root, entry.path), entry.extension.to_lowercase()),
                SourceKind::Rho5 => (entry.path.to_owned(), entry.extension.to_owned()),
                SourceKind::Loose => (loose_path(entry.path, root), path_extension(entry.name)),
            };
            let (path, collision) = allocate_path(paths, &canonical, entry.source);
            MountedEntry {
                canonical,
                collision,
                extension,
                path,
            }
        })
        .collect();
    encode_reply(admitted)
}

pub(super) fn namespace_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.namespaces.remove(&id);
    encode_reply(())
}

pub(super) fn rho_source_check(matches: bool) -> Result<Vec<u8>> {
    if !matches {
        return Err(err("RHO_INDEX_SOURCE"));
    }
    encode_reply(())
}

pub(super) fn rho_mount_check(size: bool, hash: bool) -> Result<Vec<u8>> {
    if !size {
        return Err(err("RHO_MOUNT_MEDIA_SIZE"));
    }
    if !hash {
        return Err(err("RHO_MOUNT_DATA_HASH"));
    }
    encode_reply(())
}

pub(super) fn rho5_region(matches: Option<&[Value]>) -> Result<Vec<u8>> {
    let matches = matches.ok_or("RHO5_REGION")?;
    if matches.len() != 1 {
        return Err(err("RHO5_REGION"));
    }
    encode_reply(&matches[0])
}

pub(super) fn rho5_groups(names: Vec<&str>) -> Result<Vec<u8>> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        if let Some((group, _)) = part_name(name) {
            if let Some((_, ids)) = groups.iter_mut().find(|(g, _)| *g == group) {
                ids.push(i);
            } else {
                groups.push((group, vec![i]));
            }
        }
    }
    encode_reply(groups)
}

pub(super) fn rho5_missing(ids: Vec<u32>) -> Result<Vec<u8>> {
    let mut missing = Vec::new();
    if let (Some(&first), Some(&last)) = (ids.first(), ids.last()) {
        let present: HashSet<_> = ids.iter().copied().collect();
        for i in first..=last {
            if !present.contains(&i) {
                missing.push(i);
            }
        }
    }
    encode_reply(missing)
}

pub(super) fn rho5_plan(files: Result<Vec<PartSource<'_>>>) -> Result<Vec<u8>> {
    let files = files?;
    if files.is_empty() || files.len() > 512 {
        return Err(err("RHO5_PART_COUNT"));
    }
    let mut name = String::new();
    let mut ids = HashSet::new();
    let mut parts = Vec::new();
    for (source, file) in files.into_iter().enumerate() {
        let (group, id) = part_name(file.name).ok_or("RHO5_FILENAME")?;
        if file.size == 0 || file.size > 0x7fffffff {
            return Err(err("RHO5_PART_SIZE"));
        }
        if source == 0 {
            name = group;
        } else if group.to_lowercase() != name.to_lowercase() {
            return Err(err("RHO5_MIXED_GROUPS"));
        }
        if !ids.insert(id) {
            return Err(err("RHO5_DUPLICATE_PART"));
        }
        parts.push(PartPlan {
            source,
            id,
            name: file.name,
            size: file.size,
        });
    }
    parts.sort_by_key(|part| part.id);
    encode_reply(Rho5Plan { name, parts })
}

pub(super) fn rho5_match(
    files: Option<Vec<NamedPart<'_>>>,
    parts: Option<Vec<NamedPart<'_>>>,
) -> Result<Vec<u8>> {
    let files = files.ok_or("RHO5_INDEX_PARTS")?;
    let parts = parts.ok_or("RHO5_INDEX_PARTS")?;
    if files.len() != parts.len() {
        return Err(err("RHO5_INDEX_PARTS"));
    }
    let mut names = HashMap::new();
    for (index, file) in files.iter().enumerate() {
        if names.insert(file.name, index).is_some() {
            return Err(err("RHO5_INDEX_PARTS"));
        }
    }
    let mut matches = Vec::new();
    for part in parts {
        let index = *names.get(part.name).ok_or("RHO5_INDEX_PARTS")?;
        if files[index].size != part.size {
            return Err(err("RHO5_INDEX_PARTS"));
        }
        matches.push((part.id, index));
    }
    encode_reply(matches)
}

pub(super) fn rho5_merge(
    parts: Option<Vec<MergePart<'_>>>,
    name: &Value,
    region: &Value,
) -> Result<Vec<u8>> {
    let mut parts = parts.ok_or("RHO5_PART_COUNT")?;
    let mut paths = HashSet::new();
    let mut files = Vec::new();
    for part in &mut parts {
        for entry in std::mem::take(&mut part.entries) {
            if !paths.insert(entry.path.as_str().unwrap_or("")) {
                return Err(err("RHO5_DUPLICATE_PATH"));
            }
            files.push(entry);
            if files.len() > 500000 {
                return Err(err("RHO5_FILE_COUNT"));
            }
        }
    }
    encode_reply(MergedIndex {
        files,
        name,
        parts,
        region,
    })
}

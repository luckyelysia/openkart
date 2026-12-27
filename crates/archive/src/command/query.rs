//! Path queries, file indexes, resource caches and owner statistics.
use super::descriptor::PathRequest;
use super::request::CacheRequest;
use super::Owner;
use crate::lookup::{Lookup, LookupEntry, Query};
use crate::{
    application_library, encode_reply, err, loose_path, path_extension, safe_part, safe_path,
    Result,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Cache {
    by_name: HashMap<String, usize>,
    pending: HashSet<String>,
    disposed: bool,
}

impl Cache {
    fn new(names: impl Iterator<Item = String>) -> Self {
        let by_name = names
            .enumerate()
            .map(|(index, name)| (name, index))
            .collect();
        Self {
            by_name,
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub(super) struct FileIndex {
    exact: HashMap<String, usize>,
    folded: HashMap<String, usize>,
}

pub(super) struct SavedArchives {
    rho: HashMap<String, usize>,
    rho5: HashMap<String, usize>,
}

impl SavedArchives {
    fn names(names: impl Iterator<Item = String>) -> HashMap<String, usize> {
        names
            .enumerate()
            .map(|(index, name)| (name, index))
            .collect()
    }

    fn find(&self, kind: &str, name: &str) -> Option<usize> {
        let names = match kind {
            "rho" => &self.rho,
            "rho5" => &self.rho5,
            _ => return None,
        };
        names.get(name).copied()
    }
}

#[derive(Serialize)]
struct CacheStart {
    key: String,
    start: bool,
}

#[derive(Serialize)]
struct Quota {
    enough: bool,
    free: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveStats {
    blocks: usize,
    caches: usize,
    command_capacity_bytes: usize,
    file_indexes: usize,
    hashes: usize,
    inflaters: usize,
    input_capacity_bytes: usize,
    json_capacity_bytes: usize,
    last_command_capacity_bytes: usize,
    last_input_capacity_bytes: usize,
    last_output_capacity_bytes: usize,
    lookups: usize,
    max_command_capacity_bytes: usize,
    max_input_capacity_bytes: usize,
    max_output_capacity_bytes: usize,
    mounts: usize,
    namespaces: usize,
    output_capacity_bytes: usize,
    resident_entries: usize,
    rho: usize,
    saved: usize,
    transient_bytes: usize,
    transient_capacity_bytes: usize,
}

pub(super) fn validate_path(
    path: &str,
    rho5: bool,
    empty: bool,
    filename: bool,
    code: &str,
) -> Result<Vec<u8>> {
    let allowed = if rho5 {
        safe_path(path)
    } else if empty && path.is_empty() {
        true
    } else {
        safe_part(path)
    };
    if !allowed || filename && path.contains(':') {
        return Err(err(code));
    }
    encode_reply(path)
}

pub(super) fn rho_extension(word: u32) -> Result<Vec<u8>> {
    let mut extension = String::new();
    for byte in word.to_le_bytes() {
        if byte == 0 {
            break;
        }
        if !(32..=126).contains(&byte) {
            return Err(err("RHO_EXTENSION"));
        }
        extension.push(byte as char);
    }
    encode_reply(extension)
}

pub(super) fn path(path: &str, request: PathRequest<'_>) -> Result<Vec<u8>> {
    match request {
        PathRequest::Extension => encode_reply(path_extension(path)),
        PathRequest::Label => {
            let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty()).collect();
            encode_reply(if parts.len() > 1 {
                parts[parts.len() - 2].into()
            } else {
                parts
                    .first()
                    .map(|p| {
                        p.rfind('.')
                            .filter(|&i| i + 1 < p.len())
                            .map(|i| p[..i].to_string())
                            .unwrap_or_else(|| p.to_string())
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Unknown".into())
            })
        }
        PathRequest::Stem => encode_reply(if path.to_lowercase().ends_with(".rho") {
            &path[..path.len() - 4]
        } else {
            path
        }),
        PathRequest::Costume => {
            let p = path.replace('\\', "/");
            let lower = p.to_lowercase();
            encode_reply(
                lower
                    .rfind("/costume/")
                    .map(|i| p[i + 1..].to_string())
                    .unwrap_or_else(|| p.rsplit('/').next().unwrap_or("").into()),
            )
        }
        PathRequest::Complete(ids) => {
            let count = match path.to_lowercase().as_str() {
                "datapack1" => 2,
                "datapack2" => 22,
                "datapack3" => 32,
                "datapack4" => 7,
                _ => 0,
            };
            encode_reply(
                count != 0
                    && ids.len() == count
                    && ids.iter().enumerate().all(|(i, id)| *id == Some(i as u64)),
            )
        }
        PathRequest::Unique(entries) => {
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            for (i, p) in entries.iter().enumerate() {
                let directory = p[..p.rfind('/').unwrap_or(0)].to_lowercase();
                if let Some((_, ids)) = groups.iter_mut().find(|(k, _)| *k == directory) {
                    ids.push(i);
                } else {
                    groups.push((directory, vec![i]));
                }
            }
            encode_reply(
                groups
                    .into_iter()
                    .filter(|(_, g)| g.len() == 1)
                    .map(|(_, g)| g[0])
                    .collect::<Vec<_>>(),
            )
        }
        PathRequest::LooseRoot(paths) => {
            let roots: Vec<String> = paths
                .iter()
                .filter_map(|p| {
                    let p = p.replace('\\', "/");
                    let first = p.split('/').next().unwrap_or("");
                    if first.is_empty() {
                        None
                    } else {
                        Some(first.into())
                    }
                })
                .collect();
            encode_reply(
                if !roots.is_empty() && roots.iter().all(|p| p == &roots[0]) {
                    roots[0].clone()
                } else {
                    String::new()
                },
            )
        }
        PathRequest::LoosePath(root) => encode_reply(loose_path(path, root)),
        PathRequest::Unknown => Err(err("RESOURCE_PATH_OPERATION")),
    }
}

pub(super) fn rho_files_create(o: &mut Owner, paths: Vec<&str>) -> Result<Vec<u8>> {
    let mut exact = HashMap::new();
    let mut folded = HashMap::new();
    for (i, path) in paths.into_iter().enumerate() {
        exact.entry(path.to_owned()).or_insert(i);
        folded.entry(path.to_lowercase()).or_insert(i);
    }
    o.next += 1;
    let id = o.next;
    o.file_indexes.insert(id, FileIndex { exact, folded });
    encode_reply(id)
}

pub(super) fn rho_files_find(
    o: &Owner,
    id: u32,
    path: &str,
    mount: Option<&str>,
    folded: bool,
) -> Result<Vec<u8>> {
    let FileIndex {
        exact,
        folded: insensitive,
    } = o
        .file_indexes
        .get(&id)
        .ok_or_else(|| err("RESOURCE_ARCHIVE_INDEX_DISPOSED"))?;
    let path = if let Some(prefix) = mount {
        path.get(prefix.len() + 1..).unwrap_or("")
    } else {
        path
    };
    encode_reply(if folded {
        insensitive.get(&path.to_lowercase())
    } else {
        exact.get(path)
    })
}

pub(super) fn rho_files_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.file_indexes.remove(&id);
    encode_reply(())
}

pub(super) fn saved_create(o: &mut Owner, rho: Vec<&str>, rho5: Vec<&str>) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.saved.insert(
        id,
        SavedArchives {
            rho: SavedArchives::names(rho.into_iter().map(str::to_lowercase)),
            rho5: SavedArchives::names(rho5.into_iter().map(str::to_lowercase)),
        },
    );
    encode_reply(id)
}

pub(super) fn saved_find(o: &Owner, id: u32, kind: &str, name: &str) -> Result<Vec<u8>> {
    encode_reply(
        o.saved
            .get(&id)
            .and_then(|saved| saved.find(kind, &name.to_lowercase())),
    )
}

pub(super) fn saved_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.saved.remove(&id);
    encode_reply(())
}

pub(super) fn cache_create(o: &mut Owner, names: Vec<&str>) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.caches
        .insert(id, Cache::new(names.into_iter().map(str::to_lowercase)));
    encode_reply(id)
}

pub(super) fn cache(
    o: &mut Owner,
    id: u32,
    key: &str,
    operation: CacheRequest<'_>,
) -> Result<Vec<u8>> {
    let c = o
        .caches
        .get_mut(&id)
        .ok_or_else(|| err("RESOURCE_CACHE_DISPOSED"))?;
    let key = key.to_lowercase();
    match operation {
        CacheRequest::Dispose => {
            c.disposed = true;
            encode_reply(())
        }
        CacheRequest::Forget => {
            c.pending.remove(&key);
            encode_reply(())
        }
        CacheRequest::Start => {
            if c.disposed {
                return Err(err("RESOURCE_CACHE_DISPOSED"));
            }
            encode_reply(CacheStart {
                start: c.pending.insert(key.clone()),
                key,
            })
        }
        CacheRequest::Resolve(names) => {
            if c.disposed {
                return Err(err("RESOURCE_CACHE_DISPOSED"));
            }
            let mut seen = HashSet::new();
            let mut ids = Vec::new();
            for name in names? {
                let key = name.to_lowercase();
                let id = c
                    .by_name
                    .get(&key)
                    .ok_or_else(|| err("RESOURCE_CONTAINER_UNKNOWN"))?;
                if seen.insert(key) {
                    ids.push(*id);
                }
            }
            encode_reply(ids)
        }
        CacheRequest::Unknown => Err(err("RESOURCE_CACHE_OPERATION")),
    }
}

pub(super) fn cache_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.caches.remove(&id);
    encode_reply(())
}

pub(super) fn quota(quota: Option<f64>, usage: Option<f64>, size: f64) -> Result<Vec<u8>> {
    let quota = quota.ok_or("RESOURCE_QUOTA_UNKNOWN")?;
    let usage = usage.ok_or("RESOURCE_QUOTA_UNKNOWN")?;
    let free = (quota - usage).max(0.0);
    encode_reply(Quota {
        enough: free >= size,
        free,
    })
}

pub(super) fn lookup_create(
    o: &mut Owner,
    entries: Vec<LookupEntry>,
    mounts: HashSet<String>,
) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.lookups.insert(id, Lookup::new(entries, mounts));
    encode_reply(id)
}

pub(super) fn lookup(o: &mut Owner, id: u32, query: Query<'_>) -> Result<Vec<u8>> {
    o.lookups
        .get_mut(&id)
        .ok_or("RESOURCE_LOOKUP_DISPOSED")?
        .dispatch(query)
}

pub(super) fn lookup_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.lookups.remove(&id);
    encode_reply(())
}

pub(super) fn application_mount_has(o: &Owner, id: u32, path: &str) -> Result<Vec<u8>> {
    let mounts = o.mount_paths.get(&id).ok_or("RESOURCE_MOUNTS_DISPOSED")?;
    encode_reply(application_library::has_mount(mounts, path))
}

pub(super) fn application_folder(o: &Owner, id: u32, path: &str) -> Result<Vec<u8>> {
    let mounts = o.mount_paths.get(&id).ok_or("RESOURCE_MOUNTS_DISPOSED")?;
    encode_reply(application_library::folder(mounts, path)?)
}

pub(super) fn stats(o: &Owner) -> Result<Vec<u8>> {
    let command = o.command.capacity() + o.in_flight_capacities[0];
    let input = o.input.capacity() + o.in_flight_capacities[1];
    encode_reply(ArchiveStats {
        blocks: o.block_tables.len(),
        caches: o.caches.len(),
        command_capacity_bytes: command,
        file_indexes: o.file_indexes.len(),
        hashes: o.hashes.len(),
        inflaters: o.inflaters.len(),
        input_capacity_bytes: input,
        json_capacity_bytes: o.json.capacity(),
        last_command_capacity_bytes: o.last_capacities[0],
        last_input_capacity_bytes: o.last_capacities[1],
        last_output_capacity_bytes: o.last_capacities[2],
        lookups: o.lookups.len(),
        max_command_capacity_bytes: o.max_capacities[0],
        max_input_capacity_bytes: o.max_capacities[1],
        max_output_capacity_bytes: o.max_capacities[2],
        mounts: o.mount_paths.len(),
        namespaces: o.namespaces.len(),
        output_capacity_bytes: o.output.capacity(),
        resident_entries: o.lookups.values().map(|lookup| lookup.entries.len()).sum(),
        rho: o.rho.len(),
        saved: o.saved.len(),
        transient_bytes: o.command.len() + o.input.len() + o.output.len() + o.json.len(),
        transient_capacity_bytes: command + input + o.output.capacity() + o.json.capacity(),
    })
}

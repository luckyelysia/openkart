use super::{AssetKind, PARAMETER_FILES};
use crate::discovery::{item_table_base_candidates, item_table_overlay_candidates};
use std::{borrow::Cow, collections::HashSet};

pub(super) fn kart_table_candidates(region: &str) -> Vec<String> {
    let locales = localized_order(region);
    let mut candidates = item_table_base_candidates();
    candidates.extend(item_table_overlay_candidates(&locales[..1]));
    candidates
}

pub(super) fn asset_candidates(kind: AssetKind, id: &str, region: &str) -> Vec<String> {
    let files = asset_files(kind, region);
    let mut out = Vec::new();
    for root in kind.roots() {
        for file in &files {
            out.push(format!("{root}/{id}/{file}"));
        }
    }
    out
}

pub(super) fn parameter_candidates(root: &str) -> Vec<String> {
    PARAMETER_FILES
        .iter()
        .map(|name| format!("{root}/{name}"))
        .collect()
}

// Without an override, exhaust each path before moving to the next one.
pub(super) fn ui_path_candidates<'a>(
    path: &'a str,
    region: &str,
) -> impl Iterator<Item = Cow<'a, str>> {
    let shared = path
        .rsplit_once('.')
        .and_then(|(stem, ext)| Some((stem.strip_suffix("@zz")?, ext)));
    let localized = shared
        .filter(|_| region.len() == 2 && region != "zz")
        .map(|(base, ext)| Cow::Owned(format!("{base}@{region}.{ext}")));
    let plain = shared
        .into_iter()
        .map(|(base, ext)| Cow::Owned(format!("{base}.{ext}")));
    localized
        .into_iter()
        .chain([Cow::Borrowed(path)])
        .chain(plain)
}

pub(super) fn ui_override_candidates(paths: &[String], region: &str) -> Vec<String> {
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

pub(super) fn asset_files(kind: AssetKind, region: &str) -> Vec<String> {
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

pub(super) fn asset_file_name_matches(kind: AssetKind, name: &str) -> bool {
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

pub(super) fn normalized_path(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

pub(super) fn path_parts(path: &str) -> impl DoubleEndedIterator<Item = &str> {
    path.split(['/', '\\']).filter(|part| !part.is_empty())
}

pub(super) fn join_virtual(mount_path: &str, entry: &str) -> String {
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

pub(super) fn mount_relative<'a>(prefix: &str, path: &'a str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(path);
    }
    (path
        .get(..prefix.len())
        .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
        && path.as_bytes().get(prefix.len()) == Some(&b'/'))
    .then(|| &path[prefix.len() + 1..])
}

pub(super) fn mount_relevant(mount_path: &str, dir: &str) -> bool {
    let mount = mount_path.trim_matches('/');
    let dir = dir.trim_matches('/');
    mount.eq_ignore_ascii_case(dir)
        || mount_relative(mount, dir).is_some()
        || (!dir.is_empty() && mount_relative(dir, mount).is_some())
}

#[test]
fn ui_override_deduplicates_aliases_but_keeps_case_and_region_order() {
    let paths = ["Map@cn.1s", "Map@zz.1s", "map.1s", "Map.1s"];
    assert_eq!(
        ui_override_candidates(&paths.map(String::from), "kr"),
        [
            "Map@kr.1s",
            "map@kr.1s",
            "Map@zz.1s",
            "map@zz.1s",
            "Map.1s",
            "map.1s"
        ]
    );
}

#[test]
fn default_ui_only_expands_shared_paths() {
    let paths = |path, region| ui_path_candidates(path, region).collect::<Vec<_>>();
    assert_eq!(paths("A@zz.png", "kr"), ["A@kr.png", "A@zz.png", "A.png"]);
    assert_eq!(paths("A@zz.png", "zz"), ["A@zz.png", "A.png"]);
    assert_eq!(paths("A@cn.png", "kr"), ["A@cn.png"]);
}

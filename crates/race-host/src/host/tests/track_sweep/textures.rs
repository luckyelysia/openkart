use super::{line, PACKS};
use crate::{
    assets::Client,
    host::{
        textures::{decode_image, scene_texture_candidates},
        world::track_texture_directories,
    },
};
use openkart_race_engine::race_track_events::TRACK_EVENT_TEXTURE_ROOT;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

fn models(client: &mut Client<'_>, full: bool) -> Result<BTreeSet<String>, String> {
    let mut paths = BTreeSet::new();
    for directory in ["track_", "track"] {
        for path in client.entries_with_prefix(directory)? {
            let Some((root, file)) = path.rsplit_once('/') else {
                continue;
            };
            if root.matches('/').count() != 1 {
                continue;
            }
            let file = file.to_ascii_lowercase();
            if (file.starts_with("track") && file.ends_with(".1s"))
                || (full && file == "skydome.1s")
            {
                paths.insert(path);
            }
        }
    }
    if full {
        paths.extend(
            client
                .entries_with_prefix(TRACK_EVENT_TEXTURE_ROOT)?
                .into_iter()
                .filter(|path| path.to_ascii_lowercase().ends_with(".1s")),
        );
    }
    Ok(paths)
}

fn is_ad(name: &str) -> bool {
    name.rsplit(['/', '\\'])
        .next()
        .is_some_and(|stem| stem.to_ascii_lowercase().starts_with("ad_"))
}

fn texture_names(
    client: &mut Client<'_>,
    path: &str,
    full: bool,
) -> Result<BTreeSet<String>, String> {
    let file = client
        .find_exact(path)?
        .ok_or_else(|| format!("Missing {path}"))?;
    let graph = openkart_resources::parse_track(&file.bytes).map_err(|e| format!("{path}: {e}"))?;
    let names =
        openkart_resources::track_summary::run(&graph, "authoredTextureNames", None, false, false)?;
    Ok(names
        .as_array()
        .ok_or("missing texture list")?
        .iter()
        .filter_map(|row| row["name"].as_str())
        .filter(|name| !name.is_empty() && (full || is_ad(name)))
        .map(str::to_owned)
        .collect())
}

#[test]
fn all_track_advertisements() -> Result<(), String> {
    let output = std::env::var_os("OPENKART_TEST_TEXTURE_REPORT");
    let full = output.is_some();
    let mut report = String::from("pack\tmodel\tname\tissue\tresolved_path\n");
    let mut known = super::read_baseline(super::BASELINE)?;
    known.extend(super::read_baseline(include_str!("model-textures.tsv"))?);
    let mut failures = Vec::new();
    let mut scanned = 0;
    for pack in PACKS {
        let Some(data) = std::env::var_os(format!("OPENKART_TEST_{pack}_DATA")).map(PathBuf::from)
        else {
            continue;
        };
        let mut client = Client::open(&data)?;
        let paths = models(&mut client, full)?;
        if client.is_p3563() {
            // Directly mounted course, supplemental course and supplemental variant.
            for path in [
                "track_/transFormer_R01/track.1s",
                "track_/ice_D01/track.1s",
                "track_/abyss_R02/track_rvs.1s",
            ] {
                assert!(paths.contains(path), "missing from enumeration: {path}");
            }
        }
        let mut decoded = BTreeMap::new();
        let mut ads = 0;
        let mut bindings = 0;
        for path in &paths {
            let names = texture_names(&mut client, path, full)?;
            if names.is_empty() {
                continue;
            }
            let (root, file) = path.rsplit_once('/').ok_or("invalid model path")?;
            let model = file.trim_end_matches(".1s");
            let id = root.rsplit('/').next().unwrap_or(root);
            let course = if model == "track" {
                id.to_owned()
            } else {
                format!("{id}:{model}")
            };
            let event = path.starts_with("item/");
            let dirs = if event {
                vec![TRACK_EVENT_TEXTURE_ROOT.to_owned()]
            } else {
                let (_, id) = root.split_once('/').ok_or("invalid course root")?;
                track_texture_directories(&mut client, root, id, false)?
            };
            for name in names {
                bindings += 1;
                ads += usize::from(is_ad(&name));
                let explicit = !event
                    || name
                        .replace('\\', "/")
                        .rsplit_once('/')
                        .is_some_and(|(dir, _)| dir.eq_ignore_ascii_case(TRACK_EVENT_TEXTURE_ROOT));
                let candidates = scene_texture_candidates(&name, &dirs, explicit);
                let (issue, key) =
                    match crate::host::textures::find_scene_texture(&mut client, &candidates)? {
                        None => ("missing", String::new()),
                        Some((key, data)) => {
                            let visible = match decoded.entry(key.clone()) {
                                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                                std::collections::btree_map::Entry::Vacant(entry) => {
                                    let (_, pixels) = decode_image(&key, &data)
                                        .map_err(|e| format!("{pack} {path}: {key}: {e}"))?;
                                    *entry.insert(
                                        pixels
                                            .chunks_exact(4)
                                            .any(|p| p[3] != 0 && p[..3] != [255; 3]),
                                    )
                                }
                            };
                            if visible {
                                continue;
                            }
                            ("white-or-transparent", key)
                        }
                    };
                let unexpected = issue == "missing"
                    && !known.contains(&format!("{pack}\t{course}\ttexture\t{name}"));
                if is_ad(&name) || unexpected {
                    failures.push(format!("{pack} {path}: {issue} {name}"));
                }
                if full {
                    writeln!(
                        report,
                        "{pack}\t{}\t{}\t{issue}\t{}",
                        line(path),
                        line(&name),
                        line(&key)
                    )
                    .unwrap();
                }
            }
        }
        eprintln!(
            "{pack}: {} models, {bindings} references ({ads} ads), {} textures",
            paths.len(),
            decoded.len()
        );
        assert!(ads > 0, "{pack}: no advertisement references");
        scanned += 1;
    }
    if let Some(output) = output {
        if scanned == 0 {
            return Err("set OPENKART_TEST_P*_DATA to generate the texture report".into());
        }
        std::fs::write(output, report).map_err(|e| e.to_string())?;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

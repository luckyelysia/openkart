//! Resolve each chapter/step/difficulty without launching a race or writing progress.
use super::*;
use std::collections::BTreeMap;

pub fn audit(data: &Path, region: Region) -> Result<Value, String> {
    let (mut pack, catalog) = RacePack::discover(data, region, &mut |_| {})?;
    let c = pack.prepared.as_mut().ok_or("missing pack")?;
    let base = root(c);
    let chapters = document(c, &format!("{base}/scenario.bml"))?;
    let mut all = Vec::new();

    let mut checks = admission::Checks::default();
    let mut step_count = 0;
    for chapter in rows(&chapters, "Chapter") {
        let ch = required(chapter, "name")?;
        for mut step in checks.chapter(&mut pack, &catalog, ch)? {
            step_count += 1;
            all.append(
                step["admissions"]
                    .as_array_mut()
                    .ok_or("missing story admissions")?,
            );
        }
    }
    let c = pack.prepared.as_mut().ok_or("missing pack")?;
    // Audit includes every installed course, even if all its missions were
    // rejected before reading the track (for example, an oversized grid).
    checks
        .track_checks
        .retain(|track, _| checks.tracks.get(track) == Some(&true));
    for (track, found) in &checks.tracks {
        if *found {
            checks.track_checks.entry(track.clone()).or_insert_with(|| {
                admission::check_track(c, track).unwrap_or_else(|e| json!({"error":e}))
            });
        }
    }
    let mut balloons = BTreeMap::new();
    let equipment = crate::host::cosmetics::equipment_catalog(c)?;
    for item in equipment.items(openkart_resources::equipment::catalog::EquipmentSlot::Balloon)? {
        let result = (|| -> Result<Value, String> {
            let name = item
                .internal
                .as_deref()
                .filter(|s| crate::host::cosmetics::decoration_name(s))
                .ok_or("invalid balloon name")?;
            let motion = crate::host::cosmetics::balloon_parameters(|k| item.row.attr(k))?;
            let mut count = 0;
            for root in ["stuff2_", "stuff"] {
                if let Some(f) = c.find_exact(&format!("{root}/balloon/{name}/balloon.1s"))? {
                    let g = openkart_resources::parse_track(&f.bytes)?;
                    openkart_resources::scene_settings(&g)?;
                    count += 1;
                }
            }
            if count != 1 {
                return Err(format!("{count} exact balloon models"));
            }
            Ok(
                json!({"motion":motion,"effect":item.row.attr("effect"),"prob":item.row.attr("prob")}),
            )
        })();
        balloons.insert(item.id,result.unwrap_or_else(|e|json!({"error":e,"motion":crate::host::cosmetics::balloon_parameters(|k|item.row.attr(k)).ok(),"effect":item.row.attr("effect"),"prob":item.row.attr("prob")})));
    }

    Ok(
        json!({"chapters":rows(&chapters,"Chapter").count(),"steps":step_count,
        "tracks":checks.tracks,"track_checks":checks.track_checks,"balloons":balloons,
        "item_models":checks.models,"missions":all}),
    )
}

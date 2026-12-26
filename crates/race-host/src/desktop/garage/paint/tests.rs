use super::*;

#[test]
fn controls_cover_all_pointer_states() {
    assert_eq!(
        [
            button_state(false, false, false),
            button_state(false, true, false),
            button_state(false, true, true),
            button_state(true, true, true)
        ],
        [0, 1, 2, 3]
    );
}

#[test]
#[ignore = "requires a local Data pack and graphics adapter"]
fn garage_pack() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let kart = std::env::var("OPENKART_GARAGE_KART").ok();
    let mut menu = Menu::new(&mut pack, &catalog, kart.as_deref(), Some("village_I01"))?;
    let stage = &menu.pages[0].stage;
    eprintln!(
        "{} {:?} {:?} {:?} arrows={:?}",
        stage.dialect,
        stage.size,
        stage.anchor,
        stage.preview,
        stage
            .arrows
            .each_ref()
            .map(|a| a.iter().filter(|s| s.is_some()).count())
    );
    assert!(stage.preview.is_some());
    assert!(stage.arrows.iter().flatten().all(Option::is_some));
    let mut paint = Paint::default();
    for page in &menu.pages {
        for [w, h] in [[640, 480], [1120, 720], [5120, 2880], [2880, 5120]] {
            let physical = PhysicalSize::new(w, h);
            let size = buffer_size(physical);
            paint.buttons.clear();
            for (key, rect) in Layout::new(&page.stage).buttons() {
                let (x, y, bw, bh) = viewport_rect_for_logical_bounds(size, page.stage.size, rect);
                paint.buttons.push(([x, y, bw, bh], key));
            }
            for &([x, y, bw, bh], key) in &paint.buttons {
                let center = [
                    (x + bw / 2.) * w as f64 / size[0] as f64,
                    (y + bh / 2.) * h as f64 / size[1] as f64,
                ];
                assert_eq!(paint.hit(physical, center), Some(key));
            }
            assert_eq!(paint.hit(physical, [0., 0.]), None);
        }
    }
    let rider = "bazzi";
    let equipment: crate::RaceEquipmentSelection = std::env::var("OPENKART_GARAGE_EQUIPMENT")
        .map(|s| serde_json::from_str(&s).unwrap())
        .unwrap_or_default();
    menu.set_preview(rider.into(), equipment.clone(), None);
    let (kart, track) = menu.selection();
    let size = [1120, 720];
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    paint.preview.update(&mut gpu, &menu)?;
    if let Some(crate::EquipmentItem::Id(id)) = &equipment.color_id {
        assert_eq!(paint.preview.rendered[0], Some(*id));
    }
    let image = paint.preview.image.as_ref().ok_or("preview missing")?;
    assert!(image.2.chunks_exact(4).any(|p| p[3] != 0));
    let selected_color = match equipment.color_id {
        Some(crate::EquipmentItem::Id(id)) => Some(
            catalog
                .palette_color(u32::from(id))
                .ok_or("missing palette")?,
        ),
        _ => None,
    };
    let race = Race::load_from_pack(
        pack.with_records(crate::Records::Disabled),
        track,
        kart,
        rider,
        crate::RaceOptions::new(1),
        Some(equipment),
        None,
        &mut |_| {},
    )?;
    eprintln!("race={:?}", race.ids);
    assert_eq!(race.ids, [track, kart, rider]);
    let visuals = race.legacy()?.visuals.as_ref().ok_or("missing visuals")?;
    assert_eq!(
        visuals.kart_paint,
        selected_color.or_else(|| catalog.actor_paint(AssetKind::Kart, kart))
    );
    assert_eq!(
        visuals.character_paint,
        selected_color.or_else(|| catalog.actor_paint(AssetKind::Character, rider))
    );
    if std::env::var_os("OPENKART_GARAGE_TIMING").is_none() {
        return Ok(());
    }
    let mut app = Desktop::new(
        Some(race),
        DesktopOptions::new(size[0], size[1]),
        None,
        None,
    )?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    let client = app.race.as_mut().unwrap().scene_client()?;
    app.mount_candidate(gpu, client)?;
    app.world.as_mut().unwrap().legacy()?.offscreen = true;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    let mut worst = Duration::ZERO;
    for i in 0..361 {
        let now = Instant::now();
        app.pacing = FramePacing::new(now - Duration::from_millis(16));
        app.draw_candidate(|| now)?;
        let elapsed = now.elapsed();
        if i == 0 {
            eprintln!("race first={elapsed:?}");
        } else {
            worst = worst.max(elapsed);
        }
    }
    eprintln!("worst={worst:?} ticks={}", app.ticks);
    assert!(app.ticks > 0);
    Ok(())
}

#[test]
#[ignore = "requires a local Data pack and graphics adapter"]
fn independent_rider_color_invalidates_preview() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, Some("village_I01"))?;
    let equipment = crate::RaceEquipmentSelection {
        color_id: Some(crate::EquipmentItem::Id(1)),
        ..Default::default()
    };
    let shared = catalog.palette_color(1).ok_or("missing shared paint")?;
    let rider_id = 2;
    let rider = catalog
        .palette_color(rider_id)
        .ok_or("missing rider paint")?;
    assert_ne!(rider, shared);
    let (kart, track) = menu.selection();
    let mut race = Race::load_from_pack(
        pack.with_records(crate::Records::Disabled),
        track,
        kart,
        "bazzi",
        crate::RaceOptions::new(1),
        Some(equipment.clone()),
        None,
        &mut |_| {},
    )?;
    race.set_rider_paint(rider)?;
    race.set_rider_color_id(rider_id)?;
    let visuals = race.legacy()?.visuals.as_ref().ok_or("missing visuals")?;
    assert_eq!(visuals.kart_paint, Some(shared));
    assert_eq!(visuals.character_paint, Some(rider));

    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen([640, 480], true)).map_err(|e| e.to_string())?;
    let mut preview = preview::Preview::default();
    menu.set_preview("bazzi".into(), equipment.clone(), None);
    preview.update(&mut gpu, &menu)?;
    let before = preview.image.as_ref().unwrap().2.clone();
    menu.set_preview("bazzi".into(), equipment.clone(), Some(rider_id));
    preview.update(&mut gpu, &menu)?;
    assert!(
        before != preview.image.as_ref().unwrap().2,
        "rider-only edit left preview unchanged"
    );
    assert_eq!(
        catalog.palette_color(u32::from(preview.rendered[0].unwrap())),
        visuals.kart_paint
    );
    assert_eq!(preview.rider_paint, visuals.character_paint);
    menu.set_preview("bazzi".into(), equipment, None);
    preview.update(&mut gpu, &menu)?;
    assert!(before == preview.image.as_ref().unwrap().2);
    Ok(())
}

#[test]
#[ignore = "requires a local Data pack and graphics adapter"]
fn preview_first_frame() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, Some("village_I01"))?;
    menu.set_preview(
        "bazzi".into(),
        crate::RaceEquipmentSelection {
            color_id: Some(crate::EquipmentItem::Id(1)),
            ..Default::default()
        },
        Some(2),
    );
    let mut gpu = pollster::block_on(BevyRenderer::offscreen([1120, 720], true))
        .map_err(|e| e.to_string())?;
    let mut preview = preview::Preview::default();
    let start = Instant::now();
    preview.update(&mut gpu, &menu)?;
    eprintln!("elapsed_us {}", start.elapsed().as_micros());
    let image = preview.image.as_ref().ok_or("missing image")?;
    assert_eq!([image.0, image.1], [1120, 720]);
    assert!(image.2.chunks_exact(4).any(|p| p[3] != 0));
    assert_eq!(preview.rendered[0], Some(1));
    assert_eq!(preview.rider_paint, catalog.palette_color(2));
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    image.2.hash(&mut hasher);
    eprintln!("hash {}", hasher.finish());
    Ok(())
}

#[test]
#[ignore = "requires a local Data pack and graphics adapter"]
fn preview_switches_release_scene_resources() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, Some("village_I01"))?;
    let equipment = crate::RaceEquipmentSelection {
        color_id: Some(crate::EquipmentItem::Id(1)),
        ..Default::default()
    };
    let mut gpu = pollster::block_on(BevyRenderer::offscreen([1120, 720], true))
        .map_err(|e| e.to_string())?;
    let mut preview = preview::Preview::default();
    let idle = gpu.simulation_stats(0).unwrap();
    let mut images: Vec<Vec<u8>> = Vec::new();
    for i in 0..=64 {
        if i > 0 {
            menu.browse(if i % 2 == 1 { 1 } else { -1 });
        }
        let color = (i % 4 >= 2).then_some(2);
        menu.set_preview("bazzi".into(), equipment.clone(), color);
        preview.update(&mut gpu, &menu)?;
        assert_eq!(preview.rendered[0], Some(1));
        assert_eq!(
            preview.rider_paint,
            color.and_then(|id| catalog.palette_color(id))
        );
        let pixels = &preview.image.as_ref().unwrap().2;
        if i < 4 {
            assert!(pixels.chunks_exact(4).any(|p| p[3] != 0));
            assert!(images.iter().all(|previous| previous != pixels));
            images.push(pixels.clone());
        } else {
            assert!(&images[i % 4] == pixels);
        }
        let sim = gpu.simulation_stats(0).unwrap();
        assert_eq!(sim[13], 0);
        assert_eq!(&sim[2..12], &idle[2..12]);
        assert_eq!(&sim[14..], &idle[14..]);
        let stats: serde_json::Value =
            serde_json::from_str(&gpu.scene_resource_stats().unwrap()).unwrap();
        assert_eq!(stats["residentViews"], 0);
        assert_eq!(stats["sceneCapacity"], serde_json::json!([]));
        assert_eq!(stats["assets"]["liveGeometries"], 0);
        assert_eq!(stats["assets"]["standardMeshes"]["live"], 0);
        assert_eq!(stats["deviceAssets"]["standardImages"]["liveLeases"], 0);
        assert_eq!(stats["attachments"]["targets"], 0);
    }
    let generation = gpu.simulation_stats(0).unwrap()[12];
    let start = Instant::now();
    for _ in 0..360 {
        preview.update(&mut gpu, &menu)?;
    }
    eprintln!("unchanged frame {:?}", start.elapsed() / 360);
    assert_eq!(gpu.simulation_stats(0).unwrap()[12], generation);
    Ok(())
}

#[cfg(unix)]
fn linked_pack(dir: &std::path::Path) -> std::io::Result<tempfile::TempDir> {
    let tmp = tempfile::tempdir()?;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        std::os::unix::fs::symlink(entry.path(), tmp.path().join(entry.file_name()))?;
    }
    Ok(tmp)
}

// Never open a destination from the mirrored directory for writing. Even a
// staging filename could be a symlink to an original pack file.
#[cfg(unix)]
fn replace_archive(
    original: &std::path::Path,
    archive: &std::path::Path,
) -> std::io::Result<std::fs::File> {
    let mut replacement = tempfile::NamedTempFile::new_in(archive.parent().unwrap())?;
    std::io::copy(&mut std::fs::File::open(original)?, &mut replacement)?;
    Ok(replacement.persist(archive)?)
}

#[cfg(unix)]
#[test]
#[ignore = "requires a local P3563 Data pack and graphics adapter"]
fn preview_reloads_changed_pack_and_retries_failed_tables() -> Result<(), Box<dyn std::error::Error>>
{
    use std::fs;
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap()).canonicalize()?;
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, Some("village_I01"))?;
    let table = pack
        .take_client()?
        .find_exact("etc_/itemTable.kml")?
        .unwrap();
    assert_eq!(table.source_kind, "rho5");
    let tmp = linked_pack(&dir)?;
    let archive = tmp.path().join(&table.source_name);
    let original = dir.join(&table.source_name);
    let equipment = crate::RaceEquipmentSelection {
        color_id: Some(crate::EquipmentItem::Id(1)),
        ..Default::default()
    };
    menu.set_preview("bazzi".into(), equipment, None);
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen([640, 480], true)).map_err(|e| e.to_string())?;
    let mut preview = preview::Preview::default();
    preview.update(&mut gpu, &menu)?;
    let before = preview.image.as_ref().unwrap().2.clone();
    let mut generation = gpu.simulation_stats(0).unwrap()[12];
    let mut stale = Vec::new();
    for change in ["directory", "region", "replacement"] {
        match change {
            "directory" => menu.pages[0].stage.source.0 = tmp.path().to_owned(),
            "region" => menu.pages[0].stage.source.1 = crate::Region::Cn,
            _ => {
                replace_archive(&original, &archive)?;
            }
        }
        preview.update(&mut gpu, &menu)?;
        let next = gpu.simulation_stats(0).unwrap()[12];
        if next == generation {
            stale.push(change);
        }
        generation = next;
    }
    for fault in ["deleted", "damaged"] {
        if fault == "deleted" {
            fs::remove_file(&archive)?;
        } else {
            // Damage only the copied payload, keeping the archive header readable.
            let mut bytes = fs::read(&original)?;
            let half = bytes.len() / 2;
            bytes[half..].fill(0);
            // The replacement above is a private regular file, never a link.
            assert!(!archive.is_symlink());
            fs::write(&archive, bytes)?;
            let mut broken = Client::open_race(tmp.path().to_owned(), crate::Region::Cn)?;
            broken.available_ids(AssetKind::Character)?;
            assert!(broken.race_equipment_table(false).is_err());
        }
        menu.browse(1);
        if preview.update(&mut gpu, &menu).is_ok() || preview.image.is_some() {
            stale.push(fault);
        }
        replace_archive(&original, &archive)?;
        preview.update(&mut gpu, &menu)?;
        assert_eq!(preview.rendered[0], Some(1));
        menu.browse(-1);
        preview.update(&mut gpu, &menu)?;
        assert!(before == preview.image.as_ref().unwrap().2);
    }
    assert!(stale.is_empty(), "stale preview after {stale:?}");
    Ok(())
}

#[cfg(unix)]
#[test]
#[ignore = "requires a local P2626 Data pack and graphics adapter"]
fn preview_reloads_in_place_compressed_table() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Seek, Write};
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap()).canonicalize()?;
    let (mut pack, catalog) = RacePack::discover(&dir, crate::Region::Auto, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, Some("village_I01"))?;
    let table = pack
        .take_client()?
        .find_exact("etc_/itemTable.kml")?
        .unwrap();
    assert!(table.source_name.to_ascii_lowercase().ends_with(".rho.gz"));
    let tmp = linked_pack(&dir)?;
    let original = dir.join(&table.source_name);
    let mut copy = replace_archive(&original, &tmp.path().join(&table.source_name))?;
    menu.pages[0].stage.source.0 = tmp.path().to_owned();
    menu.set_preview(
        "bazzi".into(),
        crate::RaceEquipmentSelection {
            color_id: Some(crate::EquipmentItem::Id(1)),
            ..Default::default()
        },
        Some(2),
    );
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen([640, 480], true)).map_err(|e| e.to_string())?;
    let mut preview = preview::Preview::default();
    preview.update(&mut gpu, &menu)?;
    let before = preview.image.as_ref().unwrap().2.clone();
    let parent = tmp.path().metadata()?.modified()?;
    copy.rewind()?;
    copy.write_all(&[0; 32])?;
    assert_eq!(tmp.path().metadata()?.modified()?, parent);
    assert!(
        preview.update(&mut gpu, &menu).is_err(),
        "stale compressed table"
    );
    assert!(preview.image.is_none());
    copy.rewind()?;
    std::io::copy(&mut std::fs::File::open(original)?, &mut copy)?;
    preview.update(&mut gpu, &menu)?;
    assert_eq!(preview.rendered[0], Some(1));
    assert_eq!(preview.rider_paint, catalog.palette_color(2));
    assert!(before == preview.image.as_ref().unwrap().2);
    Ok(())
}

use super::*;

#[test]
fn pack_xml_sniffs_whitespace_without_trimming_the_parser_input() {
    let xml = b"<?xml version='1.0' encoding='UTF-16'?><x/>";
    let bom = b"\xef\xbb\xbf";
    let error = |bytes: &[u8]| read_pack_document(bytes).unwrap_err();
    for prefix in [b"".as_slice(), bom] {
        let body = [prefix, xml].concat();
        assert_eq!(read_pack_document(&body).unwrap()["name"], "x");
        let spaced = [prefix, b" \r\n", xml].concat();
        assert_eq!(error(&spaced), "XML expects <?xml at 0");
    }
    assert_eq!(error(b"<\xff"), "Invalid archive XML UTF-8");
    // A BOM that didn't identify text still belongs to the binary length field.
    let raw = [bom.as_slice(), &[0; 16]].concat();
    let count = u32::from_le_bytes([0xef, 0xbb, 0xbf, 0]);
    assert_eq!(
        error(&raw),
        format!("resource count {count} exceeds 4000000")
    );
}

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
            m.file_name == "character_dao.rho.gz" && mount_relative(&m.mount_path, &path).is_some()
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
            kart_presentation_from_tables("same", [Ok(Some(&base)), Ok(Some(&overlay))]).unwrap();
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
    let presentation = kart_presentation_from_tables("test", [Ok(early), Ok(localized)]).unwrap();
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

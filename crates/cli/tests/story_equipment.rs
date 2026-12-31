//! Opt-in headless checks using a temporary profile, YAML and record directory.
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(dir: &Path, version: u16, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openkart"))
        .current_dir(dir)
        .env("OPENKART_GHOST_DIR", dir.join("ghosts"))
        .args([
            "run",
            "--config",
            "config.yaml",
            "--headless",
            "--ticks",
            "1",
            "--client",
        ])
        .arg(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap())
        .args(args)
        .output()
        .unwrap()
}

fn start(dir: &Path, version: u16, args: &[&str]) -> Value {
    let output = run(dir, version, args);
    assert!(output.status.success(), "{version} {args:?}: {output:?}");
    let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["ticks"], 1);
    assert_eq!(summary["new_record"], false);
    summary["race_metadata"].clone()
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_uses_stock_karts_and_only_explicit_gear_while_normal_races_keep_the_build() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let skills = json!({"level":5, "research":4, "skills":[
        {"id":7,"points":5}, {"id":0,"points":0}, {"id":0,"points":0}
    ]});
    let mut gear = json!({
        "kartItemId":1603, "xunProgression":skills,
        "ridColorId":6, "specialKitId":8, "rpLucciBonusId":5,
        "xunParts":{"engine":30,"handle":30,"wheel":30,"booster":30},
        "partsBoosterEffect12Id":1, "partsTailLamp12Id":1, "petId":1, "goggleId":1
    });
    let profile = json!({
        "format":"openkart.profile/1", "kart":"cottonXUN_20year", "character":"bazzi",
        "riderColor":1, "equipment":gear
    });
    fs::write(dir.join("driver.json"), profile.to_string()).unwrap();
    fs::write(
        dir.join("config.yaml"),
        "profile: driver.json
region: cn
loadout:
  default:
    balloonId: 1
  byKart:
    cottonXUN_20year:
      partsCoating12Id: 1
",
    )
    .unwrap();

    for (mission, kart, character) in [
        ("chapter3:12:0", 849, 2),
        ("chapter3:3:0", 888, 2),
        ("chapter_boomhill:1:0", 1603, 54),
    ] {
        let meta = start(dir, 3563, &["--story", mission]);
        assert_eq!(
            meta["equipment"],
            json!({"kartItemId":kart, "characterId":character})
        );
        assert_eq!(meta["performanceModified"], false);
        assert_ne!(meta["characterColorId"], 1);
    }

    let fixed = "chapter3:12:0";
    fs::write(dir.join("once.json"), r#"{"balloonId":2}"#).unwrap();
    let args = [
        "--story",
        fixed,
        "--race-equipment",
        "once.json",
        "--rider-color",
        "1",
    ];
    let explicit = start(dir, 3563, &args);
    assert_eq!(explicit["equipment"]["balloonId"], 2);
    assert_eq!(explicit["characterColorId"], 1);
    let v1 = start(
        dir,
        3563,
        &[
            "--story",
            "chapter_NewChina2:17:0",
            "--wrap",
            "partsCoating:1",
        ],
    );
    assert_eq!(v1["equipment"]["partsCoatingId"], "partsCoating:1");

    fs::write(
        dir.join("once.json"),
        json!({"xunProgression":skills}).to_string(),
    )
    .unwrap();
    let error = run(dir, 3563, &args);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("Xun speed skills require"));
    let error = run(dir, 3563, &["--story", fixed, "--exhaust", "1"]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("incompatible with kart"));

    let normal = start(dir, 3563, &["--track", "village_R01"]);
    gear["balloonId"] = json!(1);
    gear["partsCoating12Id"] = json!(1);
    assert_eq!(normal["equipment"], gear);
    assert_eq!(normal["performanceModified"], true);
    assert_eq!(normal["characterColorId"], 1);

    // A mission that selects the player's own kart still starts stock.
    let same = json!({"format":"openkart.profile/1",
        "equipment":{"kartItemId":849, "petId":1, "partsCoatingId":1}});
    fs::write(dir.join("driver.json"), same.to_string()).unwrap();
    let meta = start(dir, 3563, &["--story", fixed]);
    assert_eq!(meta["equipment"], json!({"kartItemId":849,"characterId":2}));
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn story_allows_stock_rows_in_fixed_and_free_missions_on_p2626() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("config.yaml"),
        "profile: driver.json\nregion: cn\nloadout:\n  default:\n    balloonId: 1\n",
    )
    .unwrap();
    fs::write(
        dir.join("driver.json"),
        json!({
            "format":"openkart.profile/1",
            "equipment":{"kartItemId":849, "characterId":1, "petId":1, "partsCoatingId":1}
        })
        .to_string(),
    )
    .unwrap();
    for (mission, character) in [("chapter3:12:0", 2), ("chapter_boomhill:1:0", 54)] {
        let meta = start(dir, 2626, &["--story", mission]);
        assert_eq!(meta["kartItemId"], 849);
        assert_eq!(meta["equipment"], json!({"characterId":character}));
        assert_eq!(meta["performanceModified"], false);
    }
    fs::write(dir.join("once.json"), r#"{"petId":1}"#).unwrap();
    let error = run(
        dir,
        2626,
        &[
            "--story",
            "chapter_boomhill:1:0",
            "--race-equipment",
            "once.json",
        ],
    );
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("P2626 admits stock vehicles"));
}

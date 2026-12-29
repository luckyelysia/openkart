use super::*;
use crate::{RacePack, Region};
use openkart_native_ui::host_tree::FlatTreeBuilder;
use openkart_race_hud::display::DisplayLayout;
use openkart_rules::lifecycle_rules::checkpoint::CheckpointSurface;

#[test]
fn story_legacy_warnings() {
    for layout in [
        Layout::P872,
        Layout::P1141,
        Layout::P1243,
        Layout::P1616,
        Layout::P2626,
    ] {
        for (kind, threshold, latched) in [
            ("TimeAttack", 10000, true),
            ("Delivery", 10000, true),
            ("CheckpointMaxSpeed", 5000, false),
            ("CheckpointTimeAttack", 5000, false),
            ("AiKart", 5000, false),
        ] {
            let mut red = false;
            assert_eq!(
                [threshold + 1, threshold, threshold - 1, threshold + 1].map(|ms| {
                    red = layout.warning(kind, ms, red);
                    red
                }),
                [false, true, true, latched],
                "{layout:?} {kind}"
            );
        }
    }
}

fn assemble(client: &mut Client<'_>, m: &Mission, fonts: &FontBank) -> Result<Panels, String> {
    let mut builder = FlatTreeBuilder::new();
    for window in windows(client, m)? {
        builder.emit(&window, None);
    }
    let mut source = serde_json::json!({"nodes":builder.nodes});
    let mut hud = Panels::bind(&mut source, fonts, client)?;
    hud.update(m, 0);
    assert_eq!(
        m.report.limit_ms.is_some(),
        hud.nodes.contains_key("storyClock")
    );
    Ok(hud)
}

fn check_clock(hud: &mut Panels, mission: &mut Mission, layout: Layout) -> Result<(), String> {
    let limit = mission.report.limit_ms.unwrap();
    let display = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true);
    assert_eq!(hud.clock, Some(layout));
    for (left, red) in [
        (62030, false),
        (10001, false),
        (10000, true),
        (9999, true),
        (0, true),
    ] {
        mission.last_tick = Some((1, limit - left));
        hud.update(mission, limit - left);
        let mut pending = HashMap::new();
        hud.patch(&display, &mut pending, &mut BTreeMap::new());
        for (face, visible) in [("storylefttime", !red), ("storylefttimered", red)] {
            let assert_visible = |name: &str| {
                assert_eq!(
                    pending[&(hud.nodes[name], "visible")],
                    visible.to_string(),
                    "{name}"
                )
            };
            if layout == Layout::P2626 {
                assert_visible(face);
            } else {
                for part in ["min", "sec", "mil", "dot0", "dot1"] {
                    assert_visible(&format!("{face}{part}"));
                }
                if layout != Layout::P1616 {
                    assert_visible(&format!("{face}dot2"));
                    assert_visible(&format!("{face}dot3"));
                }
            }
            if left == 62030 {
                let minutes = if layout == Layout::P2626 { "01" } else { " 1" };
                for (part, expected) in [("min", minutes), ("sec", "02"), ("mil", "03")] {
                    assert_eq!(
                        pending[&(hud.nodes[&format!("{face}{part}")], "text")],
                        expected
                    );
                }
            }
        }
    }
    mission.restart()?;
    hud.update(mission, 0);
    assert!(!hud.red);
    Ok(())
}

fn check_bonus(hud: &mut Panels, mission: &mut Mission) -> Result<(), String> {
    let threshold = if hud.clock == Some(Layout::P3563) {
        11000
    } else {
        5000
    };
    let now = mission.report.limit_ms.unwrap().saturating_sub(threshold);
    hud.update(mission, now);
    assert!(hud.red);
    let cp = mission.checkpoint.as_mut().unwrap();
    cp.bind(["checkPoint1"])?;
    cp.surface(CheckpointSurface {
        tag: "checkPoint1",
        lap: 1.,
        speed: Some(120.),
        elapsed: Some(now.into()),
    })?;
    let bonus = cp.bonus_ms();
    assert!(bonus > 0);
    *mission.report.limit_ms.as_mut().unwrap() += bonus;
    for (age, visible) in [(0, true), (2000, true), (2001, false)] {
        hud.update(mission, now + age);
        assert!(!hud.red);
        assert_eq!(
            hud.values[&(hud.nodes["timeCheckPanel"], "visible")],
            visible.to_string()
        );
        assert_eq!(
            hud.values[&(hud.nodes["timeCheckLeft"], "text")],
            format!("+{:2}", bonus / 1000)
        );
    }
    mission.restart()?;
    hud.update(mission, 0);
    assert_eq!(
        hud.values[&(hud.nodes["timeCheckPanel"], "visible")],
        "false"
    );
    Ok(())
}

#[test]
#[ignore = "requires CN OPENKART_TEST_P*_DATA packs"]
fn story_pack_clocks() -> Result<(), String> {
    for (version, layout, drive, gate) in [
        (
            872,
            Layout::P872,
            "Castle_Episode4:2:0",
            "Castle_Episode3:1:0",
        ),
        (
            1141,
            Layout::P1141,
            "chapter_brodi:2:0",
            "chapter_brodi:4:0",
        ),
        (
            1243,
            Layout::P1243,
            "chapter_northeu:2:0",
            "chapter_brodi:4:0",
        ),
        (
            1616,
            Layout::P1616,
            "chapter_flowerBazzi:1:0",
            "chapter_flowerBazzi:2:0",
        ),
        (
            2626,
            Layout::P2626,
            "chapter_sword:1:0",
            "chapter_sword:5:0",
        ),
    ] {
        let dir =
            std::env::var(format!("OPENKART_TEST_P{version}_DATA")).map_err(|e| e.to_string())?;
        let (mut pack, _) =
            RacePack::discover(std::path::Path::new(&dir), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission(drive)?;
        let mut bonus = pack.story_mission(gate)?;
        let delivery = if version == 1243 {
            Some(pack.story_mission("chapter4:19:0")?)
        } else {
            None
        };
        let c = pack.prepared.as_mut().unwrap();
        let modern = c.modern_layout()?;
        let fonts = crate::host::hud::load_pack_fonts(c, modern)?;
        let mut hud = assemble(c, &mission, &fonts)?;
        let empty = serde_json::Map::new();
        let controls = windows(c, &mission)?;
        assert!(hud
            .verify(&mission, &controls, &empty)
            .unwrap_err()
            .contains("texture"));
        assert!(Panels::default()
            .verify(&mission, &controls, &empty)
            .unwrap_err()
            .contains("clock"));
        check_clock(&mut hud, &mut mission, layout)?;
        if let Some(delivery) = delivery {
            let mut panels = windows(c, &delivery)?;
            let label = named(panels.last_mut().unwrap(), "storyGoal")?;
            assert_eq!(xml_attr(label, "textRender"), Some("bold"));
            assert!(assemble(c, &delivery, &fonts)?
                .nodes
                .contains_key("storyHits"));
        }
        check_bonus(&mut assemble(c, &bonus, &fonts)?, &mut bonus)?;
        let path = if modern {
            "stage_/snDriveGame/mq_window@zz.bml"
        } else {
            "stage_/snDriveGame/stage_window.bml"
        };
        let mut root = document(c, path)?;
        let clock = named(&mut root, "lefttimeinfo")?;
        let missing = if modern {
            "lefttimered"
        } else {
            "LeftTimeDot1Red"
        };
        named(clock, missing)?.take();
        assert!(layout.prepare(clock, false).unwrap_err().contains(missing));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA pointing at the CN client"]
fn story_p3563_checkpoint_bonus() -> Result<(), String> {
    let dir = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(std::path::Path::new(&dir), Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("chapter1:12:0")?;
    let client = pack.prepared.as_mut().unwrap();
    let fonts = crate::host::hud::load_pack_fonts(client, true)?;
    check_bonus(&mut assemble(client, &mission, &fonts)?, &mut mission)
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_screen_image_expires_during_results_and_returns_on_retry() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(std::path::Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("chapter_NewChina2:18:0")?;
    let client = pack.prepared.as_mut().unwrap();
    let fonts = crate::host::hud::load_pack_fonts(client, true)?;
    let mut hud = assemble(client, &mission, &fonts)?;
    let limit = mission.report.limit_ms.unwrap();
    for crossing in [true, false] {
        let at = if crossing { limit } else { limit + 1 };
        mission.report.resolve(at.into(), crossing, false, None);
        assert_eq!(mission.report.passed, Some(crossing));
        for (age, visible) in [(0, true), (2999, true), (3000, false), (3001, false)] {
            hud.update(&mission, at + age);
            for (width, name) in [(1024, "screenImg_1600"), (1800, "screenImg_1920")] {
                let layout = DisplayLayout::from_metrics([width, 768], 1., [1024., 768.], true);
                let mut pending = HashMap::new();
                hud.patch(&layout, &mut pending, &mut BTreeMap::new());
                assert_eq!(pending[&(hud.nodes[name], "visible")], visible.to_string());
            }
        }
        mission.restart()?;
        hud.update(&mission, 0);
        let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true);
        let mut pending = HashMap::new();
        hud.patch(&layout, &mut pending, &mut BTreeMap::new());
        assert_eq!(pending[&(hud.nodes["screenImg_1600"], "visible")], "true");
    }
    Ok(())
}

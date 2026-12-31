//! School cues use the same scene camera, localized textures and viewport as
//! other race actions. Only the lesson script decides when to start or clear one.
use super::{scene, BevyRenderer, Client, HudRenderer};
use crate::lessons::Kind;
use std::collections::BTreeMap;

pub(super) struct Hints {
    session: u32,
    driving: bool,
    cue: Option<(&'static str, u32)>,
    pub(super) scenes: BTreeMap<&'static str, scene::ClassicAction>,
}

impl HudRenderer {
    pub(crate) fn preload_lesson_hints(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        names: impl Iterator<Item = &'static str>,
    ) -> Result<(), String> {
        if let Some(hints) = &mut self.lesson {
            for name in names {
                hints.load(renderer, client, name)?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn loaded_lesson_hints(&self) -> Vec<&'static str> {
        self.lesson
            .as_ref()
            .unwrap()
            .scenes
            .keys()
            .copied()
            .collect()
    }

    pub(crate) fn set_lesson_hint(&mut self, cue: Option<(&'static str, u32)>) {
        if let Some(hints) = &mut self.lesson {
            hints.cue = cue;
        }
    }
}

impl Hints {
    pub(super) fn new(session: u32, kind: Kind) -> Self {
        Self {
            session,
            driving: kind == Kind::Driving,
            cue: None,
            scenes: BTreeMap::new(),
        }
    }

    fn load(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        name: &'static str,
    ) -> Result<(), String> {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.scenes.entry(name) {
            // Direction keys already carry @zz. find_ui chooses the CN
            // animation before the zero-duration shared placeholder.
            let path = format!("stage_/common/action/{name}.1s");
            let action =
                scene::load_classic_action(renderer, client, self.session, name, &[&path])?;
            entry.insert(action);
        }
        Ok(())
    }

    pub(super) fn prepare(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        now: f64,
        visible: bool,
    ) -> Result<(), String> {
        let cue = self.cue.filter(|_| visible);
        if let Some((name, _)) = cue {
            self.load(renderer, client, name)?;
        }
        for (&name, action) in &mut self.scenes {
            let start = cue
                .filter(|&(id, at)| id == name && now >= f64::from(at))
                .map(|(_, at)| f64::from(at));
            if self.driving && client.is_p3563() {
                // Runner zero requests an unlimited lifetime.
                // Leave playback to the authored controllers until the
                // next ShowAction or ClearActions, including the OK cue.
                action.update(renderer, now, start)?;
            } else {
                let start = start.map(|at| {
                    if self.driving && name != "ok@zz" && action.duration > 0. {
                        at + ((now - at) / action.duration).floor() * action.duration
                    } else {
                        at
                    }
                });
                action.update_feedback(renderer, now, start)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an offscreen GPU"]
fn school_cues_load_and_clear_on_the_projected_clock() -> Result<(), String> {
    use openkart_race_hud::DisplayLayout;
    let path = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
    let mut renderer =
        pollster::block_on(BevyRenderer::offscreen([480, 270], true)).map_err(super::msg)?;
    let session = renderer.simulation_begin().map_err(super::msg)?;
    let layout = DisplayLayout::from_metrics([480, 270], 1., [800., 600.], true);
    let mut hud = HudRenderer {
        lesson: Some(Hints::new(session, Kind::Driving)),
        ..Default::default()
    };
    {
        let mut check = |cue, now, expected| -> Result<(), String> {
            hud.set_lesson_hint(cue);
            let hints = hud.lesson.as_mut().unwrap();
            hints.prepare(&mut renderer, &mut client, now, true)?;
            let mut commands = vec![];
            for action in hints.scenes.values() {
                action.emit(1, &layout, &mut commands);
            }
            assert_eq!(!commands.is_empty(), expected, "{cue:?} at {now}");
            Ok(())
        };
        for name in ["앞으로1@zz", "뒤로1@zz", "오른쪽1@zz", "왼쪽1@zz"] {
            check(Some((name, 7000)), 7200., true)?;
            check(Some((name, 7000)), 12000., true)?;
            check(Some(("ok@zz", 12000)), 12100., true)?;
            check(Some(("ok@zz", 12000)), 13999., true)?;
            check(None, 14000., false)?;
        }
        check(None, 0., false)?;
    }
    let hints = hud.lesson.as_mut().unwrap();
    hints.driving = false;
    for name in [
        "아이템_미사일",
        "아이템_실드",
        "아이템",
        "아이템_날개",
        "아이템_우주선날림",
        "좌우연타",
        "좌회전",
        "우회전",
        "좌드립",
        "우드립",
        "슬로우",
    ] {
        hints.cue = Some((name, 3000));
        hints.prepare(&mut renderer, &mut client, 3100., true)?;
        assert_eq!(hints.scenes[name].duration, 2900.);
        hints.prepare(&mut renderer, &mut client, 5900., true)?;
        let mut commands = vec![];
        hints.scenes[name].emit(1, &layout, &mut commands);
        assert!(commands.is_empty());
    }
    hud.dispose(&mut renderer);
    renderer.simulation_end(session).map_err(super::msg)
}

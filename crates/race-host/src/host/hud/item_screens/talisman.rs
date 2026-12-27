use super::*;

const DIRECTIONS: [&str; 4] = ["left", "right", "up", "down"];
const VARIANTS: [&str; 4] = ["normal", "normal_big", "press", "press_big"];

impl ItemScreens {
    pub(super) fn load_arrows(
        &mut self,
        mut load: impl FnMut(&str) -> Result<u32, &'static str>,
    ) -> Vec<String> {
        let mut failures = BTreeMap::new();
        let mut warnings = Vec::new();
        for (images, dir) in self.arrows.iter_mut().zip(DIRECTIONS) {
            for (slot, suffix) in images.iter_mut().zip(VARIANTS) {
                let path = format!("item/talisman/talisman_{dir}_{suffix}.png");
                match load(&path) {
                    Ok(id) => *slot = Some(id),
                    Err(stage) => failures.entry(stage).or_insert((path, 0)).1 += 1,
                }
            }
            if images.iter().all(Option::is_none) {
                warnings.push(format!("{dir} direction unavailable"));
            }
        }
        for (stage, (first, count)) in failures {
            warnings.push(format!("{stage}: {count} failed, first {first}"));
        }
        warnings
    }

    pub(super) fn take_arrows(&mut self) -> impl Iterator<Item = u32> + '_ {
        self.arrows.iter_mut().flatten().filter_map(Option::take)
    }

    fn arrow(&self, key: u8, big: bool, pressed: bool) -> Option<&u32> {
        let images = self.arrows.get(key as usize)?;
        let variant = usize::from(big) + 2 * usize::from(pressed);
        // Flip size before pressed state, then try changing both.
        (0..4).find_map(|mask| images[variant ^ mask].as_ref())
    }

    pub(super) fn emit_talisman(
        &self,
        target: u32,
        physical @ [width, height]: [f64; 2],
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) {
        let Some(t) = self.talisman else { return };
        // item/talisman/uiEffect.bml, five centered panels with a big child.
        let scale = (width / 1024.).min(height / 768.);
        for (i, key) in t.keys.into_iter().enumerate() {
            let big = (usize::from(t.settled)..=usize::from(t.matched)).contains(&i);
            let pressed = i < usize::from(t.matched) || (i == usize::from(t.matched) && t.wrong());
            let Some(&image) = self.arrow(key, big, pressed) else {
                continue;
            };
            let x = width * 0.5 + (i as f64 - 2.) * 154. * scale;
            let y = height * 0.5 - 165. * scale;
            let [a, b] = if big { [162., 248.] } else { [104., 160.] };
            let rect = [-a / 2., -b / 2., a, b];
            let transform = [scale, 0., 0., scale, x, y];
            sprite(target, image, rect, transform, physical, commands, bytes);
        }
    }
}

#[test]
fn paths_and_variants_match_every_direction() {
    let mut screens = ItemScreens::default();
    let mut paths = Vec::new();
    let warnings = screens.load_arrows(|path| {
        paths.push(path.to_owned());
        Ok(paths.len() as u32 - 1)
    });
    assert!(warnings.is_empty());
    for id in 0..16 {
        let dir = ["left", "right", "up", "down"][id / 4];
        let suffix = ["normal", "normal_big", "press", "press_big"][id % 4];
        let image = screens.arrow((id / 4) as u8, id & 1 != 0, id & 2 != 0);
        let path = format!("item/talisman/talisman_{dir}_{suffix}.png");
        assert_eq!(paths[*image.unwrap() as usize], path);
    }
}

#[test]
fn total_failure_reports_each_direction_and_stage_once_per_load() {
    let mut screens = ItemScreens::default();
    let stages = ["absent", "lookup", "decode", "upload"];
    for _ in 0..2 {
        let mut errors = stages.into_iter().cycle();
        let warnings = screens.load_arrows(|_| Err(errors.next().unwrap()));
        assert_eq!(warnings.len(), 8);
        for (key, dir) in DIRECTIONS.into_iter().enumerate() {
            assert!(warnings.contains(&format!("{dir} direction unavailable")));
            assert!(screens.arrow(key as u8, true, true).is_none());
        }
        for (stage, suffix) in stages.into_iter().zip(VARIANTS) {
            let path = format!("item/talisman/talisman_left_{suffix}.png");
            assert!(warnings.contains(&format!("{stage}: 4 failed, first {path}")));
        }
        assert_eq!(screens.take_arrows().count(), 0);
    }
}

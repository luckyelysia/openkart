//! Read the four authored button states from separate images or a BML atlas.
use openkart_native_ui::{host_tree::xml_attr, tree_source::image_state};
use serde_json::Value;
use std::collections::HashMap;

pub(super) struct Sprite(pub u32, pub u32, pub Vec<u8>);

impl Sprite {
    fn crop(&self, uv: &str) -> Option<Self> {
        let [l, t, r, b]: [u32; 4] = uv
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()?;
        if l >= r || t >= b || r > self.0 || b > self.1 {
            return None;
        }
        let mut pixels = Vec::new();
        for y in t..b {
            let at = (y as usize * self.0 as usize + l as usize) * 4;
            pixels.extend_from_slice(self.2.get(at..at + (r - l) as usize * 4)?);
        }
        Some(Self(r - l, b - t, pixels))
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "no desktop button skin consumer yet")
)]
pub(super) fn button_images(
    control: &Value,
    frame: &Value,
    mut load: impl FnMut(&str) -> Option<Sprite>,
) -> [Option<Sprite>; 4] {
    let mut sheets = HashMap::new();
    let states: [&[&str]; 4] = [
        &["Normal"],
        &["MouseOn", "MouseOver"],
        &["Clicked"],
        &["Disabled", "Disable"],
    ];
    std::array::from_fn(|i| {
        if let Some(stem) = xml_attr(control, "autoLoadImage") {
            return load(&image_state(stem, i as u32 + 1));
        }
        let state = frame["children"]
            .as_array()?
            .iter()
            .find(|n| n["name"].as_str().is_some_and(|s| states[i].contains(&s)))?;
        let texture = xml_attr(state, "texture")?;
        sheets
            .entry(texture)
            .or_insert_with(|| load(texture))
            .as_ref()?
            .crop(xml_attr(state, "clientUV")?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn atlas_states_share_a_sheet_and_reject_invalid_rectangles() {
        let state = |name: &str, uv: &str| {
            json!({"name":name,"attributes":[
                {"name":"texture","value":"buttons"},{"name":"clientUV","value":uv}
            ]})
        };
        let frame = json!({"children":[
            state("Normal","0 0 1 2"), state("MouseOver","1 0 2 1"),
            state("Clicked","0 0 0 0"), state("Disable","0 0 3 2")
        ]});
        let mut reads = 0;
        let [normal, over, clicked, disabled] = button_images(&Value::Null, &frame, |token| {
            assert_eq!(token, "buttons");
            reads += 1;
            Some(Sprite(2, 2, (0..16).collect()))
        });
        assert_eq!(reads, 1);
        let Sprite(w, h, rgba) = normal.unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(rgba, [0, 1, 2, 3, 8, 9, 10, 11]);
        assert_eq!(over.unwrap().2, [4, 5, 6, 7]);
        assert!(clicked.is_none() && disabled.is_none());
    }

    #[test]
    fn auto_load_keeps_the_locale_suffix() {
        let control = json!({"attributes":[{"name":"autoLoadImage","value":"button@zz"}]});
        let mut tokens = vec![];
        button_images(&control, &Value::Null, |token| {
            tokens.push(token.to_owned());
            None
        });
        assert_eq!(
            tokens,
            ["button1@zz", "button2@zz", "button3@zz", "button4@zz"]
        );
    }
}

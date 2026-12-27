//! Ordered steering hazards on the boomhill course. Keep raw key state so
//! a direction already held at effect onset is also restored at expiration.
use super::*;
use crate::action;
type Edge = (u32, bool, Option<f64>);

pub(crate) fn handles(track: &str, record: &Value) -> bool {
    record["reason"] == "route-event-listener-unclosed"
        && record["occurrence"]["detail"]
            .as_str()
            .and_then(|s| s.split_once(':'))
            .is_some_and(|(_, s)| errata::owns_devil_event(track, s))
}
#[derive(Default)]
pub(crate) struct Steering {
    times: Vec<(u64, u64)>,
    held: [bool; 2],
    flipped: bool,
}
impl Steering {
    pub fn observe(&mut self, tag: &str, now: u32, delay: u32, duration: u32) {
        if tag
            .strip_prefix("event:devil")
            .and_then(|s| s.parse::<usize>().ok())
            == Some(self.times.len())
            && self.times.len() < errata::DEVIL_EVENTS.len()
        {
            let start = u64::from(now) + u64::from(delay);
            self.times.push((start, start + u64::from(duration)));
        }
    }
    pub fn inverted(&self, now: u32) -> bool {
        let now = u64::from(now);
        self.times.iter().any(|&(a, b)| now >= a && now < b)
    }
    pub fn edges(
        &mut self,
        now: u32,
        cancel: bool,
        edges: impl Iterator<Item = Edge>,
    ) -> Vec<Edge> {
        let inverted = self.inverted(now);
        let mut result = vec![];
        let mut input = edges.peekable();
        if cancel {
            self.held = [false; 2];
        }
        if inverted != self.flipped && self.held[0] != self.held[1] {
            let at = input.peek().and_then(|e| e.2);
            let key = u32::from(self.held[1]) ^ u32::from(self.flipped);
            result.extend([(key, false, at), (key ^ 1, true, at)]);
        }
        self.flipped = inverted;
        for (mut key, down, t) in input {
            if matches!(key, action::LEFT | action::RIGHT) {
                self.held[key as usize] = down;
                key ^= u32::from(inverted);
            }
            result.push((key, down, t));
        }
        result
    }
}
#[test]
fn ordered_hazards_restore_held_turn() {
    let mut keys = Steering::default();
    keys.observe("event:devil2", 0, 1000, 3000);
    assert!(keys.times.is_empty());
    keys.observe("event:devil0", 10, 1000, 3000);
    keys.observe("event:devil0", 100, 1000, 3000);
    let left = (action::LEFT, true, None);
    assert_eq!(keys.edges(1009, false, [left].into_iter()), [left]);
    assert_eq!(
        keys.edges(1010, false, std::iter::empty()),
        [(0, false, None), (1, true, None)]
    );
    assert_eq!(
        keys.edges(4010, false, std::iter::empty()),
        [(1, false, None), left]
    );
}

#[test]
fn unreachable_and_empty_windows_still_advance_event_order() {
    let mut keys = Steering::default();
    keys.observe("event:devil0", 10, u32::MAX, 100);
    assert!(!keys.inverted(10));
    keys.observe("event:devil1", 11, 0, 0);
    assert!(!keys.inverted(11));
    keys.observe("event:devil2", 12, 1, 1);
    assert!(!keys.inverted(12));
    assert!(keys.inverted(13));
    assert!(!keys.inverted(14));
    assert!(!keys.inverted(u32::MAX));
}

#[test]
fn last_level_millisecond_distinguishes_future_and_active_windows() {
    let mut keys = Steering::default();
    keys.observe("event:devil0", u32::MAX, 1, u32::MAX);
    assert!(!keys.inverted(u32::MAX));
    keys.observe("event:devil1", u32::MAX, 0, u32::MAX);
    assert!(keys.inverted(u32::MAX));
}

#[test]
fn overlapping_windows_restore_once_and_cancel_clears_held_turn() {
    let mut keys = Steering::default();
    keys.observe("event:devil0", 0, 0, 10);
    let left = (action::LEFT, true, None);
    let right = (action::RIGHT, true, None);
    assert_eq!(keys.edges(0, false, [left].into_iter()), [right]);
    keys.observe("event:devil1", 5, 0, 10);
    assert!(keys.edges(5, false, std::iter::empty()).is_empty());
    assert!(keys.edges(10, false, std::iter::empty()).is_empty());
    assert_eq!(
        keys.edges(15, false, std::iter::empty()),
        [(action::RIGHT, false, None), left]
    );
    keys.observe("event:devil2", 16, 0, 1);
    assert!(keys.edges(16, true, std::iter::empty()).is_empty());
    assert_eq!(keys.edges(17, false, [right].into_iter()), [right]);
}

#[test]
fn only_exact_story_listeners_are_claimed() {
    let mut record = json!({"reason":"route-event-listener-unclosed","occurrence":{}});
    for tag in ["event:devil0", "event:devil1", "event:devil2"] {
        record["occurrence"]["detail"] = format!("section:{tag}").into();
        assert!(handles("village_C114", &record));
        assert!(!handles("village_C115", &record));
    }
    record["reason"] = "other".into();
    assert!(!handles("village_C114", &record));
    record["reason"] = "route-event-listener-unclosed".into();
    for detail in [
        "event:devil0",
        "section:event:devil3",
        "section:event:devil00",
        "section:event:devil1:extra",
    ] {
        record["occurrence"]["detail"] = detail.into();
        assert!(!handles("village_C114", &record));
    }
}

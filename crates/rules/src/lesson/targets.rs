//! School target callbacks. Static targets occupy slots after the driver in
//! the item resolver only. They never enter the grid's lap or rank tables.
use crate::race_items::{Item, ItemEvent, Outcome};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Drill {
    Missile,
    Magnet,
    Water,
    Series,
    ExamSeries,
    ExamPair,
    ExamMissile,
    ExamMagnet,
    ExamWater,
    ClassicMissile,
    ClassicWater,
    ClassicMagnet,
}

impl Drill {
    pub fn limit_ms(self) -> u32 {
        match self {
            Self::Missile | Self::ClassicMissile | Self::ExamMissile => 30000,
            Self::Magnet => 5500,
            Self::Water | Self::ExamMagnet => 8000,
            Self::ExamPair => 60000,
            Self::Series => 23500,
            Self::ExamSeries => 27000,
            Self::ClassicWater | Self::ExamWater => 11000,
            Self::ClassicMagnet => 5000,
        }
    }

    pub fn slot(self) -> Option<Item> {
        match self {
            Self::Missile | Self::ClassicMissile | Self::ExamMissile => Some(Item::Rocket),
            Self::Magnet | Self::ClassicMagnet | Self::ExamMagnet => Some(Item::Magnet),
            Self::Water | Self::ClassicWater | Self::ExamWater => Some(Item::WaterBomb),
            Self::Series | Self::ExamSeries | Self::ExamPair => None,
        }
    }

    pub fn series(self) -> bool {
        matches!(self, Self::Series | Self::ExamSeries | Self::ExamPair)
    }

    fn target_count(self) -> usize {
        match self {
            Self::Series | Self::ExamSeries => 5,
            Self::ExamPair => 2,
            _ => 1,
        }
    }

    pub fn unlimited(self) -> bool {
        matches!(
            self,
            Self::Missile | Self::Magnet | Self::ClassicMissile | Self::ExamMissile
        )
    }

    pub fn prompt(self) -> Option<&'static str> {
        matches!(self, Self::Missile | Self::ClassicMissile)
            .then_some("\u{c544}\u{c774}\u{d15c}_\u{bbf8}\u{c0ac}\u{c77c}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicEvent {
    Section,
    TargetDied,
    Item { item: Item, state: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Script {
    drill: Drill,
    prompted: bool,
    hits: u8,
}

impl Script {
    pub fn new(drill: Drill) -> Self {
        Self {
            drill,
            prompted: false,
            hits: 0,
        }
    }

    pub fn start(&mut self) -> Option<&'static str> {
        if std::mem::replace(&mut self.prompted, true) {
            return None;
        }
        self.drill.prompt()
    }

    /// Classic school dispatch checks the item type against the original
    /// slot, even if the current slot was consumed. Route tags are separate.
    pub fn classic(&mut self, event: ClassicEvent) {
        let ClassicEvent::Item { item, state } = event else {
            return;
        };
        if matches!(
            self.drill,
            Drill::ClassicMissile | Drill::ClassicWater | Drill::ClassicMagnet
        ) && Some(item) == self.drill.slot()
            && matches!(
                (item, state),
                (Item::Rocket | Item::WaterBomb, 2) | (Item::Magnet, 1)
            )
        {
            self.hits = 1;
        }
    }

    /// A magnetic beam applies force on acquisition and has no delayed
    /// impact. Require the resolved beam and its original recipient together.
    pub fn resolve(&mut self, event: &ItemEvent, pulling: bool) {
        if event.owner != 0 {
            return;
        }
        match (self.drill, event.target, event.item, event.outcome) {
            (Drill::ClassicMissile, 1, Item::Rocket, Outcome::Hit)
            | (Drill::ClassicWater, 1, Item::WaterBomb, Outcome::Hit) => {
                self.classic(ClassicEvent::Item {
                    item: event.item,
                    state: 2,
                });
            }
            (Drill::ClassicMagnet, 1, Item::Magnet, Outcome::Cast) if pulling => {
                self.classic(ClassicEvent::Item {
                    item: event.item,
                    state: 1,
                });
            }
            (Drill::Missile | Drill::ExamMissile, 1, Item::Rocket, Outcome::Hit)
            | (Drill::Water | Drill::ExamWater, 1, Item::WaterBomb, Outcome::Hit) => self.hits = 1,
            (Drill::Magnet | Drill::ExamMagnet, 1, Item::Magnet, Outcome::Cast) if pulling => {
                self.hits = 1
            }
            (drill, target @ 1.., Item::Rocket, Outcome::Hit)
                if drill.series() && usize::from(target) <= drill.target_count() =>
            {
                self.hits |= 1 << (target - 1);
            }
            _ => {}
        }
    }

    pub fn removed(&self, index: usize) -> bool {
        (matches!(self.drill, Drill::Missile | Drill::ExamMissile) || self.drill.series())
            && index < self.drill.target_count()
            && self.hits & (1 << index) != 0
    }

    pub fn verdict(&self, finished: bool, elapsed_ms: u32, left: bool) -> Option<bool> {
        if left || elapsed_ms > self.drill.limit_ms() {
            return Some(false);
        }
        let complete = self.hits == (1 << self.drill.target_count()) - 1;
        match self.drill {
            Drill::Missile | Drill::ClassicMissile | Drill::ExamMissile => complete.then_some(true),
            Drill::ExamSeries | Drill::ExamPair if complete => Some(true),
            _ => finished.then_some(complete),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(target: u8, item: Item, outcome: Outcome) -> ItemEvent {
        ItemEvent {
            id: 1,
            owner: 0,
            target,
            item,
            outcome,
            cast: Some(0),
        }
    }

    #[test]
    fn exam_pair_ignores_duplicates_and_other_recipients() {
        let mut s = Script::new(Drill::ExamPair);
        let hit = |target| event(target, Item::Rocket, Outcome::Hit);
        for e in [
            hit(2),
            hit(2),
            hit(3),
            ItemEvent { owner: 1, ..hit(1) },
            event(1, Item::Rocket, Outcome::Cast),
        ] {
            s.resolve(&e, false);
        }
        assert_eq!(s.verdict(false, 60000, false), None);
        assert_eq!(s.verdict(true, 60000, false), Some(false));
        s.resolve(&hit(1), false);
        assert_eq!(s.verdict(false, 60000, false), Some(true));
        assert_eq!(s.verdict(false, 60001, false), Some(false));
    }

    #[test]
    fn exam_series_needs_five_distinct_hits_before_timeout() {
        let mut script = Script::new(Drill::ExamSeries);
        let hit = |target| event(target, Item::Rocket, Outcome::Hit);
        for _ in 0..5 {
            script.resolve(&hit(6), false);
        }
        assert_eq!(script, Script::new(Drill::ExamSeries));
        assert_eq!(script.verdict(true, 27000, false), Some(false));
        assert_eq!(script.verdict(false, 27001, false), Some(false));
        for target in [4, 2, 3, 1, 2] {
            script.resolve(&hit(target), false);
            assert!(script.removed(target as usize - 1));
        }
        script.resolve(&event(5, Item::Rocket, Outcome::Cast), false);
        script.resolve(&ItemEvent { owner: 1, ..hit(5) }, false);
        assert_eq!(script.verdict(false, 27000, false), None);
        assert_eq!(script.verdict(true, 27000, false), Some(false));
        assert_eq!(script.verdict(false, 27001, false), Some(false));
        script.resolve(&hit(5), false);
        assert!(!script.removed(5));
        for t in [26999, 27000, 27001] {
            assert_eq!(script.verdict(false, t, false), Some(t <= 27000));
        }
        assert_eq!(script.verdict(false, 27000, true), Some(false));
    }

    #[test]
    fn classic_callbacks_require_matching_slot_state_and_finish() {
        for (drill, item, state, limit) in [
            (Drill::ClassicMissile, Item::Rocket, 2, 30000),
            (Drill::ClassicWater, Item::WaterBomb, 2, 11000),
            (Drill::ClassicMagnet, Item::Magnet, 1, 5000),
        ] {
            let mut s = Script::new(drill);
            let immediate = item == Item::Rocket;
            assert_eq!(drill.unlimited(), immediate);
            assert_eq!(s.start(), immediate.then_some("아이템_미사일"));
            assert_eq!(s.start(), None);
            s.classic(ClassicEvent::Section);
            s.classic(ClassicEvent::TargetDied);
            s.classic(ClassicEvent::Item {
                item,
                state: 3 - state,
            });
            let other = if immediate {
                Item::WaterBomb
            } else {
                Item::Rocket
            };
            s.classic(ClassicEvent::Item {
                item: other,
                state: 2,
            });
            assert_eq!(s.verdict(false, 1, false), None);
            assert_eq!(s.verdict(true, limit, false), (!immediate).then_some(false));
            s.classic(ClassicEvent::Item { item, state });
            assert_eq!(s.verdict(false, 1, false), immediate.then_some(true));
            for t in [limit - 1, limit, limit + 1] {
                assert_eq!(s.verdict(!immediate, t, false), Some(t <= limit));
            }
            assert_eq!(s.verdict(true, limit, true), Some(false));
        }
    }

    #[test]
    fn classic_receipts_require_a_local_resolved_target() {
        for drill in [
            Drill::ClassicMissile,
            Drill::ClassicWater,
            Drill::ClassicMagnet,
        ] {
            let item = drill.slot().unwrap();
            let beam = item == Item::Magnet;
            let outcome = if beam { Outcome::Cast } else { Outcome::Hit };
            let mut script = Script::new(drill);
            script.resolve(&event(1, item, Outcome::Cast), false);
            assert_eq!(script, Script::new(drill));
            for receipt in [
                event(1, item, Outcome::Miss),
                event(1, item, Outcome::Blocked),
                event(1, Item::Shield, Outcome::Hit),
                event(1, Item::Magnet, Outcome::Hit),
                event(0, item, outcome),
                event(2, item, outcome),
                ItemEvent {
                    owner: 1,
                    ..event(1, item, outcome)
                },
            ] {
                script.resolve(&receipt, beam);
                assert_eq!(script, Script::new(drill));
            }
            script.resolve(&event(1, item, outcome), beam);
            assert_eq!(script.verdict(true, 1, false), Some(true));
            assert!(!script.removed(0));
        }
    }

    #[test]
    fn target_identity_and_deadline_override_launch_and_goal() {
        for (drill, item, limit) in [
            (Drill::Missile, Item::Rocket, 30000),
            (Drill::Water, Item::WaterBomb, 8000),
            (Drill::Magnet, Item::Magnet, 5500),
            (Drill::Series, Item::Rocket, 23500),
        ] {
            let mut s = Script::new(drill);
            let beam = item == Item::Magnet;
            let outcome = if beam { Outcome::Cast } else { Outcome::Hit };
            s.resolve(&event(1, item, Outcome::Cast), false);
            s.resolve(&event(0, item, outcome), true);
            s.resolve(&event(6, item, outcome), true);
            s.resolve(&event(1, item, Outcome::Miss), true);
            assert_eq!(s.verdict(false, 1, false), None);
            let goal = drill != Drill::Missile;
            assert_eq!(s.verdict(true, limit, false), goal.then_some(false));
            if drill == Drill::Series {
                for i in [3, 1, 2, 4, 3] {
                    s.resolve(&event(i, item, outcome), false);
                }
                s.resolve(&event(5, Item::Magnet, Outcome::Cast), true);
                assert_eq!(s.verdict(true, limit, false), Some(false));
                s.resolve(&event(5, item, outcome), false);
                assert!(!s.removed(5));
            } else {
                s.resolve(&event(1, item, outcome), beam);
            }
            assert_eq!(s.verdict(false, limit, false), (!goal).then_some(true));
            assert_eq!(s.verdict(goal, limit, false), Some(true));
            assert_eq!(s.verdict(goal, limit + 1, false), Some(false));
            assert_eq!(s.verdict(goal, limit, true), Some(false));
        }
    }
}

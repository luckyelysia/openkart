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
    P2626Magnet,
    P2626Water,
    P2626Missile,
    P2626Series,
}

impl Drill {
    pub fn limit_ms(self) -> u32 {
        match self {
            Self::Missile | Self::ClassicMissile | Self::ExamMissile | Self::P2626Missile => 30000,
            Self::Magnet => 5500,
            Self::P2626Magnet => 4700,
            Self::Water | Self::ExamMagnet => 8000,
            Self::ExamPair => 60000,
            Self::Series => 23500,
            Self::P2626Series => 24000,
            Self::ExamSeries => 27000,
            Self::ClassicWater | Self::ExamWater | Self::P2626Water => 11000,
            Self::ClassicMagnet => 5000,
        }
    }

    pub fn slot(self) -> Option<Item> {
        match self {
            Self::Missile | Self::ClassicMissile | Self::ExamMissile | Self::P2626Missile => {
                Some(Item::Rocket)
            }
            Self::Magnet | Self::ClassicMagnet | Self::ExamMagnet | Self::P2626Magnet => {
                Some(Item::Magnet)
            }
            Self::Water | Self::ClassicWater | Self::ExamWater | Self::P2626Water => {
                Some(Item::WaterBomb)
            }
            Self::Series | Self::ExamSeries | Self::ExamPair | Self::P2626Series => None,
        }
    }

    pub fn p2626(self) -> bool {
        matches!(
            self,
            Self::P2626Magnet | Self::P2626Water | Self::P2626Missile | Self::P2626Series
        )
    }

    pub fn series(self) -> bool {
        matches!(
            self,
            Self::Series | Self::ExamSeries | Self::ExamPair | Self::P2626Series
        )
    }

    fn target_count(self) -> usize {
        match self {
            Self::Series | Self::ExamSeries | Self::P2626Series => 5,
            Self::ExamPair => 2,
            _ => 1,
        }
    }

    pub fn unlimited(self) -> bool {
        matches!(
            self,
            Self::Missile
                | Self::Magnet
                | Self::ClassicMissile
                | Self::ExamMissile
                | Self::P2626Missile
                | Self::P2626Magnet
        )
    }

    pub fn prompt(self) -> Option<&'static str> {
        matches!(
            self,
            Self::Missile | Self::ClassicMissile | Self::P2626Missile
        )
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
    water_target_retired: bool,
    series_retired: u8,
}

impl Script {
    pub fn new(drill: Drill) -> Self {
        Self {
            drill,
            prompted: false,
            hits: 0,
            water_target_retired: false,
            series_retired: 0,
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
            // Only the driver and one dummy exist here. Either can receive
            // the bomb. The course counts a resolved hit, never the launch.
            (Drill::Water | Drill::P2626Water, 0 | 1, Item::WaterBomb, Outcome::Hit)
            | (
                Drill::Missile | Drill::ExamMissile | Drill::P2626Missile,
                1,
                Item::Rocket,
                Outcome::Hit,
            )
            | (Drill::ExamWater, 1, Item::WaterBomb, Outcome::Hit) => self.hits = 1,
            (
                Drill::Magnet | Drill::ExamMagnet | Drill::P2626Magnet,
                1,
                Item::Magnet,
                Outcome::Cast,
            ) if pulling => self.hits = 1,
            // Six recipients include a reusable iron target. Score five
            // resolved impacts, independently of which dummies retire.
            (Drill::Series | Drill::P2626Series, target @ 1..=6, Item::Rocket, Outcome::Hit) => {
                self.hits = self.hits.saturating_add(1);
                if target <= 5 {
                    self.series_retired |= 1 << (target - 1);
                }
            }
            (drill, target @ 1.., Item::Rocket, Outcome::Hit)
                if matches!(drill, Drill::ExamSeries | Drill::ExamPair)
                    && usize::from(target) <= drill.target_count() =>
            {
                self.hits |= 1 << (target - 1);
            }
            _ => {}
        }
    }

    /// The school bomb scores on impact. The dummy leaves only once
    /// its reaction ends, independently of the driver's own recovery.
    pub fn target_recovered(&mut self) {
        if matches!(self.drill, Drill::Water | Drill::P2626Water) {
            self.water_target_retired = true;
        }
    }

    pub fn removed(&self, index: usize) -> bool {
        if matches!(self.drill, Drill::Series | Drill::P2626Series) {
            return index < 5 && self.series_retired & (1 << index) != 0;
        }
        if self.water_target_retired {
            return index == 0;
        }
        (matches!(self.drill, Drill::Missile | Drill::ExamMissile) || self.drill.series())
            && index < self.drill.target_count()
            && self.hits & (1 << index) != 0
    }

    /// P2626 judges the previous objective before dispatching this update's
    /// callbacks. For P3563 the same simulation pass advances the lap
    /// and the item objects. Judge the two committed results together.
    pub fn advance(
        &mut self,
        finished: bool,
        elapsed_ms: u32,
        left: bool,
        events: &[ItemEvent],
        pulling: bool,
    ) -> Option<bool> {
        if self.drill.p2626() {
            if let Some(result) = self.verdict(finished, elapsed_ms, left) {
                return Some(result);
            }
        }
        for event in events {
            self.resolve(event, pulling);
        }
        if self.drill.p2626() {
            None
        } else {
            self.verdict(finished, elapsed_ms, left)
        }
    }

    pub fn verdict(&self, finished: bool, elapsed_ms: u32, left: bool) -> Option<bool> {
        if left || elapsed_ms > self.drill.limit_ms() {
            return Some(false);
        }
        if matches!(self.drill, Drill::Series | Drill::P2626Series) {
            return finished.then_some(self.hits >= 5);
        }
        let complete = self.hits == (1 << self.drill.target_count()) - 1;
        match self.drill {
            Drill::Missile | Drill::ClassicMissile | Drill::ExamMissile | Drill::P2626Missile => {
                complete.then_some(true)
            }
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
            item_uid: None,
            id: 1,
            owner: 0,
            target,
            item,
            outcome,
            cast: Some(0),
        }
    }

    #[test]
    fn p2626_series_counts_rocket_hits_before_the_crossing() {
        let rocket = |target| event(target, Item::Rocket, Outcome::Hit);
        for time in [23999, 24000, 24001] {
            let mut s = Script::new(Drill::P2626Series);
            for e in [
                event(1, Item::Rocket, Outcome::Cast),
                event(1, Item::Rocket, Outcome::Miss),
                event(1, Item::Rocket, Outcome::Blocked),
                event(6, Item::Magnet, Outcome::Hit),
                rocket(0),
                rocket(7),
                ItemEvent {
                    owner: 1,
                    ..rocket(2)
                },
                rocket(1),
                rocket(2),
                rocket(3),
                rocket(6),
            ] {
                s.resolve(&e, true);
            }
            assert!(s.removed(0) && s.removed(1) && s.removed(2));
            assert!(!s.removed(3) && !s.removed(5));
            assert_eq!(
                s.advance(true, time, false, &[rocket(6)], false),
                Some(false)
            );
            assert_eq!(s.advance(false, 23000, false, &[rocket(6)], false), None);
            assert!(!s.removed(5));
            assert_eq!(s.verdict(true, time, false), Some(time <= 24000));
            assert_eq!(
                s.verdict(false, time, false),
                (time > 24000).then_some(false)
            );
            assert_eq!(s.verdict(true, time, true), Some(false));
            s.resolve(&rocket(4), false);
            assert_eq!(s.verdict(true, time, false), Some(time <= 24000));
        }
    }

    #[test]
    fn p2626_judges_before_callbacks_at_the_deadline() {
        for (drill, item, limit) in [
            (Drill::P2626Magnet, Item::Magnet, 4700),
            (Drill::P2626Water, Item::WaterBomb, 11000),
            (Drill::P2626Missile, Item::Rocket, 30000),
        ] {
            let missile = item == Item::Rocket;
            let pulling = item == Item::Magnet;
            let outcome = if pulling { Outcome::Cast } else { Outcome::Hit };
            let hit = event(1, item, outcome);
            let mut s = Script::new(drill);
            assert_eq!(drill.limit_ms(), limit);
            assert_eq!(drill.slot(), Some(item));
            assert_eq!(drill.unlimited(), item != Item::WaterBomb);
            s.classic(ClassicEvent::Section);
            s.classic(ClassicEvent::TargetDied);
            s.resolve(&event(1, item, Outcome::Cast), false);
            for e in [
                event(1, item, Outcome::Blocked),
                event(1, item, Outcome::Miss),
                event(1, Item::Shield, Outcome::Hit),
                event(2, item, outcome),
                ItemEvent { owner: 1, ..hit },
            ] {
                s.resolve(&e, pulling);
            }
            if item != Item::WaterBomb {
                s.resolve(&event(0, item, outcome), pulling);
            }
            assert_eq!(s, Script::new(drill));
            assert_eq!(s.verdict(true, limit, false), (!missile).then_some(false));
            assert_eq!(s.verdict(false, limit, false), None);
            assert_eq!(s.verdict(false, limit + 1, false), Some(false));

            let mut same_tick = s;
            assert_eq!(
                same_tick.advance(true, limit, false, &[hit], pulling),
                (!missile).then_some(false)
            );
            assert_eq!(
                same_tick.advance(false, limit + 1, false, &[], false),
                Some(false)
            );

            assert_eq!(s.advance(false, limit - 2, false, &[hit], pulling), None);
            for now in [limit - 1, limit, limit + 1] {
                assert_eq!(
                    s.advance(!missile, now, false, &[], false),
                    Some(now <= limit)
                );
            }
            assert_eq!(s.verdict(false, limit, false), missile.then_some(true));
            assert_eq!(s.verdict(true, limit, true), Some(false));
        }
    }

    #[test]
    fn school_series_scores_received_hits_independently_of_visible_dummies() {
        let mut s = Script::new(Drill::Series);
        let hit = |target| event(target, Item::Rocket, Outcome::Hit);
        for target in [1, 2, 3, 6] {
            assert_eq!(s.advance(false, 20000, false, &[hit(target)], false), None);
        }
        for e in [
            event(4, Item::Rocket, Outcome::Blocked),
            event(5, Item::Magnet, Outcome::Hit),
            hit(0),
            hit(7),
        ] {
            assert_eq!(s.advance(true, 23500, false, &[e], false), Some(false));
        }
        // The fifth impact can be on the reusable post, including on the crossing tick.
        for (ms, left, pass) in [
            (23501, false, false),
            (23500, true, false),
            (23500, false, true),
        ] {
            let mut crossing = s;
            assert_eq!(
                crossing.advance(true, ms, left, &[hit(6)], false),
                Some(pass)
            );
        }
        assert!(s.removed(0) && s.removed(1) && s.removed(2));
        assert!(!s.removed(3) && !s.removed(4) && !s.removed(5));
    }

    #[test]
    fn school_target_results_join_the_same_step_hit_lap_and_deadline() {
        for (drill, item, outcome, pull) in [
            (Drill::Missile, Item::Rocket, Outcome::Hit, false),
            (Drill::Magnet, Item::Magnet, Outcome::Cast, true),
            (Drill::Water, Item::WaterBomb, Outcome::Hit, false),
        ] {
            let limit = drill.limit_ms();
            let goal = drill != Drill::Missile;
            let receipt = event(1, item, outcome);
            for (ms, left, pass) in [
                (limit, false, true),
                (limit, true, false),
                (limit + 1, false, false),
            ] {
                let mut script = Script::new(drill);
                assert_eq!(script.advance(goal, ms, left, &[receipt], pull), Some(pass));
            }
            for e in [
                event(1, item, Outcome::Blocked),
                event(1, item, Outcome::Miss),
                event(1, item, Outcome::Cast),
                event(1, Item::Shield, Outcome::Hit),
            ] {
                let mut script = Script::new(drill);
                assert_eq!(
                    script.advance(true, limit, false, &[e], false),
                    goal.then_some(false)
                );
            }
        }
    }

    #[test]
    fn school_water_scores_a_hit_and_tracks_dummy_recovery_separately() {
        let mut s = Script::new(Drill::Water);
        s.resolve(&event(0, Item::WaterBomb, Outcome::Cast), false);
        assert_eq!(s.verdict(true, 8000, false), Some(false));
        s.resolve(&event(0, Item::WaterBomb, Outcome::Hit), false);
        assert_eq!(s.verdict(true, 8000, false), Some(true));
        assert!(!s.removed(0));
        s.resolve(&event(1, Item::WaterBomb, Outcome::Hit), false);
        assert!(!s.removed(0));
        s.target_recovered();
        assert!(s.removed(0));
        assert_eq!(s.verdict(true, 8001, false), Some(false));
    }

    #[test]
    fn p2626_bomb_counts_a_resolved_self_hit_but_not_placement() {
        let mut retired = Script::new(Drill::P2626Water);
        retired.target_recovered();
        assert!(retired.removed(0));
        assert_eq!(retired.verdict(true, 1000, false), Some(false));

        let mut s = Script::new(Drill::P2626Water);
        s.resolve(&event(0, Item::WaterBomb, Outcome::Cast), false);
        assert_eq!(s.verdict(true, 1000, false), Some(false));
        s.resolve(&event(0, Item::WaterBomb, Outcome::Hit), false);
        assert_eq!(s.verdict(false, 2000, false), None);
        assert_eq!(s.verdict(true, 11000, false), Some(true));
        assert!(!s.removed(0));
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
            s.resolve(&event(0, item, Outcome::Blocked), true);
            s.resolve(&event(7, item, outcome), true);
            s.resolve(&event(1, item, Outcome::Miss), true);
            assert_eq!(s.verdict(false, 1, false), None);
            let goal = drill != Drill::Missile;
            assert_eq!(s.verdict(true, limit, false), goal.then_some(false));
            if drill == Drill::Series {
                for i in [3, 1, 2, 4] {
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

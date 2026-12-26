//! Scripted school races. Route callbacks request attacks. Only the item
//! resolver can report a hit, and only the route owner can report a finish.
use crate::race_items::{Item, Outcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exercise {
    Pickup,
    Booster,
    Escape,
    Shield,
    Team,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rider {
    Local,
    Partner,
    Rival,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attack {
    Wave,
    Fly,
    TimedBomb,
    Ufo,
}

impl Exercise {
    /// Check the authored route in traversal order before accepting any input.
    pub fn route(self) -> &'static [(u32, &'static str)] {
        match self {
            Self::Pickup | Self::Booster => &[],
            Self::Escape => &[(2, "waterbomb"), (4, "waterfly")],
            Self::Shield => &[(1, "waterfly")],
            Self::Team => &[(4, "swaterbomb"), (12, "ufo")],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Script {
    exercise: Exercise,
    stage: u8,
    objective: bool,
    partner_first: bool,
    rival_finished: bool,
}

impl Script {
    pub fn new(exercise: Exercise) -> Self {
        Self {
            exercise,
            stage: 0,
            objective: false,
            partner_first: false,
            rival_finished: false,
        }
    }

    pub fn enter(&mut self, rider: Rider, tag: &str) -> Option<Attack> {
        use Exercise::*;
        match (self.exercise, rider, tag) {
            (Escape, _, "waterbomb") if self.stage == 0 => {
                self.stage = 1;
                Some(Attack::Wave)
            }
            (Escape, _, "waterfly") if self.stage == 1 => {
                self.stage = 2;
                self.objective = true;
                Some(Attack::Fly)
            }
            (Shield, Rider::Local, "waterfly") if self.stage == 0 => {
                self.stage = 1;
                Some(Attack::Fly)
            }
            // These callbacks are independent. Their order comes from the course.
            (Team, Rider::Partner, "swaterbomb") => Some(Attack::TimedBomb),
            (Team, Rider::Partner, "ufo") => Some(Attack::Ufo),
            _ => None,
        }
    }

    /// Only a committed cube grant counts. Contact, use and course hints
    /// are independent of the inventory receipt.
    pub fn item(&mut self, first: Rider, item: Item, outcome: Outcome) -> Option<&'static str> {
        match outcome {
            Outcome::Pickup(_) if self.exercise == Exercise::Pickup && first == Rider::Local => {
                self.objective = true;
                None
            }
            Outcome::Cast
                if self.exercise == Exercise::Booster
                    && first == Rider::Local
                    && item == Item::Booster =>
            {
                self.objective = true;
                None
            }
            Outcome::Hit => self.hit(first, item),
            _ => None,
        }
    }

    /// The shield's first identity belongs to the defending rider.
    pub fn hit(&mut self, first: Rider, item: Item) -> Option<&'static str> {
        match self.exercise {
            Exercise::Escape => Some("\u{c88c}\u{c6b0}\u{c5f0}\u{d0c0}"),
            Exercise::Shield if first == Rider::Local && item == Item::Shield => {
                self.objective = true;
                None
            }
            _ => None,
        }
    }

    pub fn goal(&mut self, rider: Rider, place: u8) {
        if self.exercise != Exercise::Team {
            return;
        }
        match rider {
            Rider::Partner if place == 0 => self.partner_first = true,
            Rider::Rival => self.rival_finished = true,
            _ => {}
        }
    }

    /// Read every goal on this tick before deciding. Failure overrides a win.
    pub fn verdict(&self, finished: bool, elapsed: u32, limit: u32, left: bool) -> Option<bool> {
        if left || self.rival_finished || elapsed > limit {
            Some(false)
        } else if finished || self.partner_first {
            Some(self.objective || self.partner_first)
        } else {
            None
        }
    }
}

impl Attack {
    pub fn prompt(self, exercise: Exercise) -> Option<&'static str> {
        match (exercise, self) {
            (Exercise::Shield, Self::Fly) => Some("\u{c544}\u{c774}\u{d15c}_\u{c2e4}\u{b4dc}"),
            (Exercise::Team, Self::TimedBomb) => Some("\u{c544}\u{c774}\u{d15c}_\u{b0a0}\u{ac1c}"),
            (Exercise::Team, Self::Ufo) => {
                Some("\u{c544}\u{c774}\u{d15c}_\u{c6b0}\u{c8fc}\u{c120}\u{b0a0}\u{b9bc}")
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;

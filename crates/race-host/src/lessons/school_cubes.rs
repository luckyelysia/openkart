//! Fixed single-slot prizes in the P2626 school. The collision callback
//! scores immediately. The slot manager processes its receipt one update
//! later, after input, even when the driver has already left the cube.
use crate::item_media::RaceItems;
use openkart_rules::race_items::{diff, Item, Point};

const RADIUS: f64 = 2.;
const RECOVERY_MS: u32 = 2000;

struct Cube {
    position: Point,
    prize: Item,
    ready: u32,
}

pub(super) struct Cubes {
    boxes: Vec<Cube>,
    pending: Option<usize>,
}

impl Cubes {
    pub(super) fn take(bank: &mut RaceItems, prizes: &[Item]) -> Result<Self, &'static str> {
        let rules = &mut bank.rules;
        if rules.cubes.len() != prizes.len()
            || rules.radius != RADIUS
            || rules.cube_ms != RECOVERY_MS
        {
            return Err("Unexpected school cube parameters");
        }
        for (i, &p) in rules.cubes.iter().enumerate() {
            if rules.cubes[..i]
                .iter()
                .any(|&q| diff(p, q) <= (2. * RADIUS).powi(2))
            {
                return Err("Overlapping school prizes");
            }
        }
        // Keep these out of the ordinary same-update pickup pass.
        let boxes = std::mem::take(&mut rules.cubes)
            .into_iter()
            .zip(prizes)
            .map(|(position, &prize)| Cube {
                position,
                prize,
                ready: 0,
            })
            .collect();
        Ok(Self {
            boxes,
            pending: None,
        })
    }

    pub(super) fn reset(&mut self) {
        self.pending = None;
        for cube in &mut self.boxes {
            cube.ready = 0;
        }
    }

    pub(super) fn update(
        &mut self,
        now: u32,
        position: Option<Point>,
        slot: &mut Option<Item>,
    ) -> bool {
        if let Some(index) = self.pending.take() {
            let cube = &mut self.boxes[index];
            cube.ready = now + RECOVERY_MS;
            slot.get_or_insert(cube.prize);
        }
        self.pending = position.and_then(|p| {
            self.boxes
                .iter()
                .position(|cube| now >= cube.ready && diff(cube.position, p) <= RADIUS.powi(2))
        });
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_precedes_grant_and_recovery_starts_at_delivery() {
        let mut cubes = Cubes {
            boxes: vec![Cube {
                position: [0.; 3],
                prize: Item::Booster,
                ready: 0,
            }],
            pending: None,
        };
        let mut slot = None;
        let edge = Some([0., 2., 0.]);
        assert!(!cubes.update(0, Some([0., 2.001, 0.]), &mut slot));
        assert!(cubes.update(16, edge, &mut slot));
        assert!(slot.is_none());
        assert!(!cubes.update(32, edge, &mut slot));
        assert_eq!(slot, Some(Item::Booster));
        assert!(!cubes.update(2031, edge, &mut slot));
        slot = Some(Item::Rocket);
        assert!(cubes.update(2032, edge, &mut slot));
        assert!(!cubes.update(2048, None, &mut slot));
        assert_eq!(slot, Some(Item::Rocket));
        cubes.reset();
        assert!(cubes.update(16, edge, &mut slot));
        cubes.reset();
        slot = None;
        assert!(!cubes.update(32, None, &mut slot));
        assert!(slot.is_none());
    }
}

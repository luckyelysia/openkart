//! One weighted draw implementation for authored lists and rank tables.
use super::*;
#[derive(Clone, Serialize)]
pub struct Draws {
    pub tiers: [Vec<String>; 4],
}
impl Draws {
    pub fn for_field(
        teams: bool,
        read: impl FnOnce(&str) -> Result<Self, String>,
    ) -> Result<Self, String> {
        read(if teams { "team2" } else { "indi2" })
    }

    pub fn list(names: &[String]) -> Self {
        Self {
            tiers: std::array::from_fn(|_| names.to_vec()),
        }
    }
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.tiers.iter().flatten()
    }
    pub fn choose(&self, rng: &mut u32, field: &[Racer], car: &Racer) -> (&str, u32) {
        let leader = Racer::leader(field).map_or(car, |(_, leader)| leader);
        let tier = rank_tier(car.slot == leader.slot, leader.distance - car.distance);
        let pool = &self.tiers[tier];
        let (i, chance) = draw(rng, pool.len() as u32);
        (&pool[i], chance)
    }
}

// Keep the leader's dedicated column and the existing item authority's
// 300/500 distance bands for the rest of the field (including two cars).
fn rank_tier(leading: bool, gap: f64) -> usize {
    if leading {
        0
    } else if gap >= 500. {
        3
    } else if gap >= 300. {
        2
    } else {
        1
    }
}
#[test]
fn rank_groups() {
    assert_eq!(rank_tier(true, 0.), 0);
    for (gap, expected) in [(0., 1), (299.9, 1), (300., 2), (499.9, 2), (500., 3)] {
        assert_eq!(rank_tier(false, gap), expected);
    }
}

#[test]
fn draw_uses_active_leader_and_slot_tiebreak_before_distance_bands() {
    use super::test_fixtures::racer;
    let draws = Draws {
        tiers: ["top", "high", "mid", "low"].map(|s| vec![s.into(); 100]),
    };
    for (gap, expected) in [
        (0., "high"),
        (99., "high"),
        (100., "high"),
        (101., "high"),
        (299., "high"),
        (300., "mid"),
        (301., "mid"),
        (499., "mid"),
        (500., "low"),
        (501., "low"),
    ] {
        let mut field = [racer(1, 0.), racer(0, gap), racer(2, 2000.)];
        field[2].active = false;
        for (car, name) in [(&field[0], expected), (&field[1], "top")] {
            let mut seed = 42;
            assert_eq!(draws.choose(&mut seed, &field, car), (name, 8), "gap {gap}");
            assert_eq!(seed, 378_494_188);
        }
    }
}

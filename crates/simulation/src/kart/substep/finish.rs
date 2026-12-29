use super::*;

impl Step {
    pub(super) fn finish_standard_in(
        &self,
        environment: &mut impl environment::StepEnvironment,
        k: &mut Kart,
    ) -> Result<(), i32> {
        let mask = k.recovery_queries();
        let mut hits = 0;
        for i in 0..4 {
            if mask & (1 << i) != 0
                && self
                    .ray_in(
                        environment,
                        v(&k.special_queries, i * 6),
                        v(&k.special_queries, i * 6 + 3),
                        false,
                    )?
                    .is_some()
            {
                hits += 1;
            }
        }
        if mask != 0 {
            k.recovery_finish(hits);
        }
        let road = self.road(self.road_id(self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32));
        k.slip_alignment(if road.frame_grip {
            k.values[kart_word::SLIP_MODE_DRAG] == 2.
        } else {
            road.kind == 9.
        });
        k.orientation(
            self.dt,
            (if k.flag(Flag::FreeOrientationLatch)
                || k.n(RuntimeField::MotionMode) == 4.0
                || k.n(RuntimeField::MotionMode) == 6.0
            {
                1
            } else {
                0
            }) | (if self.io[step_word::PRESS_MODE] == 1.0 {
                2
            } else {
                0
            }),
        );
        if k.flag(Flag::CollisionMotionHit) || self.io[step_word::OBSTACLE_RESPONSE_HIT] != 0.0 {
            k.begin_wall();
            k.begin_instant_wall(uint(k.n(RuntimeField::CurrentUpdateMs)));
        }
        k.end_substep(self.dt, false);
        Ok(())
    }
}

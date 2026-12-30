use super::*;

impl Step {
    // A charge strip is sampled from the last wheel contact once per frame.
    // The first wheel query of this frame will replace that contact.
    pub(super) fn latch_charge_surface(&mut self, k: &Kart) {
        let triangle = self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32;
        self.charge_surface = self.configured
            && k.values[GROUNDED] != 0.
            && triangle >= 0
            && self.road(self.road_id(triangle)).kind == 11.;
    }

    pub(super) fn apply_surface(&mut self, k: &mut Kart) {
        let road = self.road(self.road_id(self.io[step_word::PRIMARY_WHEEL_TRIANGLE] as i32));
        let grounded =
            k.values[GROUNDED] != 0.0 || k.flag(Flag::MrContact) || k.flag(Flag::HwContact);
        if !road.frame_grip {
            k.values[kart_word::SLIP_MODE_DRAG] = road.grip_mode();
        }
        k.values[kart_word::ADDED_ACCELERATION] = if k.mode[mode_word::POLICY_ENABLED] != 0.
            && k.mode[mode_word::MODE_CONTACT_POLICY] != 0.
        {
            k.mode[mode_word::MODE_FORCE_CONTACT]
        } else {
            0.
        };
        k.values[kart_word::SURFACE_KIND] = 0.0;
        if grounded {
            if !self.full {
                k.ground_forces(self.dt);
            }
            let kind = match road.kind as u32 {
                5 => 1,
                6 => 2,
                2 => 3,
                7 => 4,
                8 => 5,
                _ => 0,
            };
            k.values[kart_word::NORMAL_Y] = road.strength;
            k.values[kart_word::NORMAL_Z] = road.forward_only;
            k.values[kart_word::CONTACT_AUX] = road.valid;
            let target = if kind == 1 || kind == 2 || kind == 5 {
                road.target
            } else {
                v(&self.io, step_word::WHEEL_AUXILIARY)
            };
            put(&mut k.values, kart_word::CONTACT_MOTION, target);
            k.road_consumers(self.dt, kind);
        } else if !self.full {
            k.air();
            k.flags[Flag::ActiveDrift as usize] = 0;
            k.flags[Flag::OneSubstepDrift as usize] = 0;
            k.flags[Flag::TriggerPhase as usize] = 0;
            k.set(RuntimeField::SteeringEnvelope, 0.0);
        }
        k.tachometer_inc(self.full);
        let accepted = k.values[GROUNDED] != 0.0
            && k.n(RuntimeField::MotionMode) == 0.0
            && !k.flag(Flag::RaceMotionLocked)
            && !k.flag(Flag::FullPhysicsBypass)
            && !k.flag(Flag::PressProtected1C0)
            && k.n(RuntimeField::PressState) == 0.0
            && self.io[step_word::PRESS_MODE] == 0.0
            && !k.flag(Flag::MrContact)
            && !k.flag(Flag::HwContact)
            && self.io[step_word::RAIL_WHEEL_TRIANGLE] < 0.0
            && road.kind == 0.0
            && !road.blocks_ground_boost
            && !road.rail;
        if self.io[step_word::GROUND_BOOST_REQUEST] != 0.0 {
            self.io[step_word::GROUND_BOOST_REQUEST] = 0.0;
            self.io[step_word::GROUND_BOOST_RESULT_READY] = 1.0;
            self.io[step_word::GROUND_BOOST_ACCEPTED] = if accepted { 1.0 } else { 0.0 };
            if accepted {
                self.io[step_word::GROUND_BOOST_ACTIVE] = 1.0;
                self.io[step_word::GROUND_BOOST_STRENGTH] =
                    self.io[step_word::REQUESTED_GROUND_BOOST_STRENGTH];
                self.io[step_word::GROUND_BOOST_MS] = self.io[step_word::REQUESTED_GROUND_BOOST_MS];
            }
        }
        if !accepted {
            self.io[step_word::GROUND_BOOST_ACTIVE] = 0.0;
        }
        if self.io[step_word::GROUND_BOOST_ACTIVE] != 0.0 {
            k.boost_surface(
                self.io[step_word::GROUND_BOOST_STRENGTH],
                v(&k.values, FORWARD),
            );
            self.io[step_word::GROUND_BOOST_MS] =
                max(0.0, self.io[step_word::GROUND_BOOST_MS] - self.dt * 1000.0);
            if self.io[step_word::GROUND_BOOST_MS] == 0.0 {
                self.io[step_word::GROUND_BOOST_ACTIVE] = 0.0;
            }
        }
        k.values[kart_word::SURFACE_DRAG] = road.drag;
        k.drag(self.full);
    }
}

use super::*;

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    /// Stationary timer and item-motion ownership on the primary driver.
    pub fn stationary_fixture(&self) -> core::Result<(u32, bool)> {
        let life = self
            .world
            .get::<Lifecycle>(self.owner)
            .ok_or("Missing grid owner")?;
        let driver = life.driver.as_ref().ok_or("Missing driver")?;
        Ok((life.clock.low_speed, driver.item_stunned()))
    }

    pub fn geometry_fixture(&mut self) -> (Option<u32>, u64) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        let mut query = self.world.query::<&core::physics::Geometry>();
        for geometry in query.iter(&self.world) {
            geometry.active_triangles().hash(&mut hash);
            for word in geometry.obstacle_state().iter().chain(geometry.vertices()) {
                word.to_bits().hash(&mut hash);
            }
        }
        (
            self.field().course.as_ref().and_then(GridCourse::road_time),
            hash.finish(),
        )
    }
    pub fn course_fixture(&self) -> [usize; 4] {
        self.field().course.as_ref().unwrap().capabilities()
    }
    pub fn zone_fixture(&self) -> Option<(u32, usize)> {
        self.field().course.as_ref()?.zone_contact(0)
    }
    /// Simulate a stale binding during the final car's turn.
    pub fn retire_last_fixture_car(&mut self) {
        let binding = self.field().peers.last().unwrap().0;
        assert!(core::release_vehicle(&mut self.world, binding));
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    /// Place the driver just before a section's inbound gate. The next
    /// ordinary input must cross it and dispatch any registered surface.
    pub fn approach_section_fixture(&mut self, section: usize) -> core::Result<[f64; 3]> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        let (position, velocity, destination) = kernel.route(|route| {
            let s = route.buffer(0, 0, section * 8, 8, None)?;
            if s[4] == 0. || s[6] == 0. {
                return Err("Expected connected route section");
            }
            let inbound = route.buffer(3, 0, s[5] as usize * 2, 2, None)?;
            let gate = route.buffer(2, 0, inbound[1] as usize * 22, 22, None)?;
            let outgoing = route.buffer(3, 0, s[3] as usize * 2, 2, None)?;
            let target = route.buffer(0, 0, outgoing[0] as usize * 8, 8, None)?;
            let frame = route.buffer(1, 0, target[1] as usize * 9, 3, None)?;
            let mut state = route.state(0)?;
            state[0] = inbound[0];
            state[1] = 1.;
            route.replace_state(0, state)?;
            let position = std::array::from_fn(|i| {
                gate[..18].chunks_exact(3).map(|v| v[i]).sum::<f64>() / 6. - gate[18 + i] * 0.2
            });
            let velocity = std::array::from_fn(|i| gate[18 + i] * 60.);
            Ok((position, velocity, [frame[0], frame[1], frame[2]]))
        })?;
        self.contact_fixture(0, position, velocity)?;
        Ok(destination)
    }

    pub fn fixture_unverified_finish(&mut self) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|route| {
            let mut state = route.state(0)?;
            state[1] = 99.;
            route.replace_state(0, state)
        })
    }

    pub fn seed_event_fixture(&mut self) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|track| {
            track.buffer(5, 0, 0, 2, Some(&[0., 0.]))?;
            if track.event(2, 0) != 1 {
                return Err("Missing event");
            }
            Ok(())
        })
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    pub fn transform_slot_fixture(&mut self) -> core::Result<usize> {
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(self.primary, |phase| Ok(phase.transform_slot_fixture()))
    }

    pub fn boost_words_fixture(&mut self, index: usize) -> core::Result<[f64; 5]> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field()
                .peers
                .get(index - 1)
                .ok_or("Unknown grid car")?
                .0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| {
            Ok([267, 312, 269, 355, 356].map(|i| phase.values()[i]))
        })
    }

    /// Change only the progress sample seen by the next grid step.
    pub fn progress_fixture(&mut self, index: usize, distance: f64) -> core::Result<()> {
        let mut field = self
            .world
            .get_mut::<RaceField>(self.owner)
            .ok_or("Missing race field")?;
        field
            .progress
            .frames
            .get_mut(index)
            .ok_or("Unknown grid car")?
            .continuous_distance = distance;
        Ok(())
    }

    pub fn catch_up_fixture(&mut self, index: usize) -> core::Result<[f64; 2]> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field().peers[index - 1].0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| Ok(phase.catch_up_scales()))
    }

    pub fn team_drift_fixture(
        &mut self,
        index: usize,
        pending: f64,
        slot: Option<f64>,
    ) -> core::Result<()> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field()
                .peers
                .get(index - 1)
                .ok_or("Unknown grid car")?
                .0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| {
            phase.team_drift_fixture(pending, slot);
            Ok(())
        })
    }

    pub fn team_duration_fixture(&mut self, index: usize) -> core::Result<(f64, Option<u32>)> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field()
                .peers
                .get(index - 1)
                .ok_or("Unknown grid car")?
                .0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| Ok(phase.team_duration_fixture()))
    }

    pub fn draft_scale_fixture(&mut self, index: usize) -> core::Result<f64> {
        let binding = if index == 0 {
            self.primary
        } else {
            self.field().peers[index - 1].0
        };
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.physics_for(binding, |phase| {
            Ok(phase.values()[openkart_simulation::peer_driving::DRAFT_SCALE])
        })
    }

    /// Set up a controlled encounter without altering route progress.
    pub fn contact_fixture(
        &mut self,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> core::Result<()> {
        Self::place_car(
            &mut self.world,
            self.owner,
            &mut self.access,
            index,
            position,
            velocity,
        )
    }

    fn place_car(
        world: &mut World,
        owner: Entity,
        access: &mut Access,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, mut owners) = access.get_mut(world);
        let (mut first, _, mut field) = owners.get_mut(owner).map_err(|_| "Missing grid owner")?;
        let (binding, life) = if index == 0 {
            (kernel.primary_vehicle()?, &mut *first)
        } else {
            let (binding, life) = &mut field.peers[index - 1];
            (*binding, life)
        };
        kernel.with_vehicle(binding, |k| {
            k.buffer(1, 0, 0, 0, 3, Some(&position))?;
            k.buffer(1, 0, 0, 3, 3, Some(&velocity))?;
            Ok(())
        })?;
        life.driver.as_mut().unwrap().previous = position;
        Ok(())
    }
}

impl RaceField {
    #[cfg(feature = "test-fixtures")]
    pub(crate) fn contact_fixture(
        world: &mut World,
        session: u32,
        race: u32,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Result<(), RuntimeError> {
        let owner = validate_frame_owner(world, session, race)?;
        let mut access = SystemState::new(world);
        StaticGrid::place_car(world, owner, &mut access, index, position, velocity)?;
        Ok(())
    }
}

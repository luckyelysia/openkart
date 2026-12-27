//! Optional bevy_ecs owner and single-thread schedules. No renderer or platform calls.
use super::{
    commit_snapshot, pair_actor, prepare_actor, update_actor, valid_bounds, valid_matrices,
    Dynamic, ObstacleOwner,
};
use crate::ecs_storage::{with_world, Read, Row, Rows, Write};
use bevy_ecs::prelude::*;

// Stable component data are shared with the authored handle cache, never copied.
type Geometry = Row<Option<Dynamic>>;
#[derive(Component)]
struct ObstacleActor;
#[derive(Resource, Default)]
struct Command {
    time: u32,
    paired: u32,
    position: [f64; 3],
    result: i32,
    warmup: bool,
    prepares: u32,
    updates: u32,
    pairs: u32,
    commits: u32,
    actors: usize,
}
// Mutations through borrowed views do not set Bevy change ticks. Always run
// the same checks; deferred optimization (ecs-change-writers): revisioned writer ports
// could enable Changed<T> pruning (gain not yet measured), after alias/live-edit,
// frame-order, numerical and performance A/B. No unobserved writes may be skipped.
fn prepare_system(actors: Query<&Geometry, With<ObstacleActor>>, mut c: ResMut<Command>) {
    if c.warmup {
        return;
    }
    c.result = -1;
    if actors.iter().count() != c.actors {
        return;
    }
    if actors
        .iter()
        .any(|g| g.read().as_ref().is_none_or(|d| !valid_bounds(d)))
    {
        return;
    }
    let mut count = 0;
    for geometry in &actors {
        let mut geometry = geometry.write();
        if prepare_actor(geometry.as_mut().unwrap(), c.time, c.paired, &c.position) {
            count += 1;
        }
    }
    c.result = count;
    c.prepares += 1;
}
fn update_system(actors: Query<&Geometry, With<ObstacleActor>>, mut c: ResMut<Command>) {
    if c.warmup {
        return;
    }
    c.result = -1;
    if actors.iter().count() != c.actors {
        return;
    }
    if actors
        .iter()
        .any(|g| g.read().as_ref().is_none_or(|d| !valid_matrices(d)))
    {
        return;
    }
    for geometry in &actors {
        let mut geometry = geometry.write();
        update_actor(geometry.as_mut().unwrap(), c.time);
    }
    c.result = 0;
    c.updates += 1;
}

#[derive(Resource)]
struct Snapshot(ObstacleOwner);
// Authored handles define pair order and the eight-pair cap; do not rely on
// archetype iteration order. A compact indexed join must preserve tie and
// disposal order and full-frame behavior.
#[derive(Resource)]
struct Order {
    actors: Vec<(usize, Entity)>,
    snapshot: Entity,
}
fn pair_system(
    geometry: Query<&Geometry>,
    order: Res<Order>,
    snapshot: Res<Snapshot>,
    mut c: ResMut<Command>,
) {
    if c.warmup {
        return;
    }
    c.result = -1;
    let mut state = snapshot.0.try_write().expect("Reentrant ECS pairing");
    let mut selected = 0;
    let mut count = 0;
    // Authored stable handles define winner/tie and the eight-pair cap.
    for (handle, entity) in &order.actors {
        if selected >= 8 {
            break;
        }
        let Ok(g) = geometry.get(*entity) else { return };
        let value = g.read();
        let Some(d) = value.as_ref() else {
            return;
        };
        if pair_actor(d, &mut state, *handle, &mut selected, &mut count).is_err() {
            return;
        }
    }
    state.set_selected_count(selected);
    state.pending_count = count;
    c.result = count as i32;
    c.pairs += 1;
}
fn commit_system(
    geometry: Query<&Geometry>,
    order: Res<Order>,
    snapshot: Res<Snapshot>,
    mut c: ResMut<Command>,
) {
    if c.warmup {
        return;
    }
    c.result = -1;
    let Ok(g) = geometry.get(order.snapshot) else {
        return;
    };
    let mut value = g.write();
    let Some(d) = value.as_mut() else {
        return;
    };
    let mut state = snapshot.0.try_write().expect("Reentrant ECS commit");
    c.result = commit_snapshot(d, &mut state);
    c.commits += 1;
}

pub(super) struct Owners {
    rows: Rows<Option<Dynamic>>,
    registered: bool,
    prepare_schedule: Option<Schedule>,
    update_schedule: Option<Schedule>,
    pair_schedule: Option<Schedule>,
    commit_schedule: Option<Schedule>,
}
impl Owners {
    pub fn new() -> Self {
        Self {
            rows: Rows::new(),
            registered: false,
            prepare_schedule: None,
            update_schedule: None,
            pair_schedule: None,
            commit_schedule: None,
        }
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn get(&self, id: usize) -> Option<Read<'_, Option<Dynamic>>> {
        self.rows.get(id)
    }
    pub fn get_mut(&mut self, id: usize) -> Option<Write<'_, Option<Dynamic>>> {
        self.rows.get_mut(id)
    }
    pub fn iter(&self) -> impl Iterator<Item = Read<'_, Option<Dynamic>>> {
        self.rows.iter()
    }
    pub fn despawn(&mut self, id: usize) {
        self.rows.despawn(id);
    }
    pub fn configure_actors(
        &mut self,
        snapshot: usize,
        first: usize,
        count: usize,
        state: ObstacleOwner,
    ) -> Result<(), ()> {
        let [prepare, update, pair, commit] = with_world(|world| {
            for id in first..first + count {
                world
                    .entity_mut(self.rows.entity(id).ok_or(())?)
                    .insert(ObstacleActor);
            }
            world.insert_resource(Snapshot(state));
            world.insert_resource(Order {
                actors: (first..first + count)
                    .map(|id| (id, self.rows.entity(id).unwrap()))
                    .collect(),
                snapshot: self.rows.entity(snapshot).ok_or(())?,
            });
            // Deferred optimization (ecs-parallel-systems): execution is synchronous
            // and single-threaded; worker/shared-memory execution needs phase/alias/order proofs and
            // measured benefit for the admitted 14 actors (not yet measured).
            Ok::<_, ()>(obstacle_schedules!(world, count))
        })?;
        self.prepare_schedule = Some(prepare);
        self.update_schedule = Some(update);
        self.pair_schedule = Some(pair);
        self.commit_schedule = Some(commit);
        Ok(())
    }
    pub fn prepare(&mut self, time: u32, paired: u32, position: [f64; 3]) -> i32 {
        let Some(schedule) = self.prepare_schedule.as_mut() else {
            return -1;
        };
        with_world(|world| {
            {
                let mut c = world.resource_mut::<Command>();
                c.time = time;
                c.paired = paired;
                c.position = position;
            }
            schedule.run(world);
            world.resource::<Command>().result
        })
    }
    pub fn update(&mut self, time: u32) -> i32 {
        let Some(schedule) = self.update_schedule.as_mut() else {
            return -1;
        };
        with_world(|world| {
            world.resource_mut::<Command>().time = time;
            schedule.run(world);
            world.resource::<Command>().result
        })
    }
    pub fn pair(&mut self) -> i32 {
        let Some(schedule) = self.pair_schedule.as_mut() else {
            return -1;
        };
        with_world(|world| {
            schedule.run(world);
            world.resource::<Command>().result
        })
    }
    pub fn commit(&mut self) -> i32 {
        let Some(schedule) = self.commit_schedule.as_mut() else {
            return -1;
        };
        with_world(|world| {
            schedule.run(world);
            world.resource::<Command>().result
        })
    }
    pub fn stat(&self, kind: u32) -> u32 {
        if kind == 0 {
            return self.rows.entities();
        }
        if self.rows.len() == 0 {
            return 0;
        }
        with_world(|world| {
            let c = world.resource::<Command>();
            match kind {
                1 => c.actors as u32,
                2 => c.prepares,
                3 => c.updates,
                4 => c.pairs,
                5 => c.commits,
                _ => 0,
            }
        })
    }
}
impl FromIterator<Option<Dynamic>> for Owners {
    fn from_iter<T: IntoIterator<Item = Option<Dynamic>>>(iter: T) -> Self {
        let rows: Rows<_> = iter.into_iter().collect();
        with_world(|w| w.insert_resource(Command::default()));
        Self {
            rows,
            registered: true,
            prepare_schedule: None,
            update_schedule: None,
            pair_schedule: None,
            commit_schedule: None,
        }
    }
}

impl Drop for Owners {
    fn drop(&mut self) {
        if self.registered {
            with_world(|world| {
                world.remove_resource::<Snapshot>();
                world.remove_resource::<Order>();
                world.remove_resource::<Command>();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        dynamic_configure, dynamic_dispose, dynamic_ecs_stat, empty_arena, obstacle_word,
        obstacle_world_commit, obstacle_world_configure, obstacle_world_pair,
        obstacle_world_prepare, obstacle_world_update, with_dynamic, ObstacleWorld, DYNAMIC,
    };
    use super::*;

    fn assert_released() {
        with_world(|world| {
            assert_eq!(world.query::<&Geometry>().iter(world).count(), 0);
            assert_eq!(world.query::<&ObstacleActor>().iter(world).count(), 0);
            assert!(!world.contains_resource::<Snapshot>());
            assert!(!world.contains_resource::<Order>());
            assert!(!world.contains_resource::<Command>());
        });
    }

    fn configure(press: f64) {
        assert_released();
        DYNAMIC.with(|arena| arena.borrow_mut().capacities[..2].fill(1));
        assert_eq!(dynamic_configure(2), 0);
        with_dynamic(0, (), |d| d.active = 0);
        with_dynamic(1, (), |d| {
            d.source[..9].copy_from_slice(&[-1., 0., -1., 1., 0., -1., 0., 0., 1.]);
            for diagonal in [0, 5, 10, 15] {
                d.source[9 + diagonal] = 1.;
            }
            d.obstacle[obstacle_word::BOUNDS].copy_from_slice(&[-1., -1., -1., 1., 1., 1.]);
            d.obstacle[obstacle_word::PRESS_MODE] = press;
        });
        assert_eq!(obstacle_world_configure(0, 1, 1), 0);
        assert_eq!(dynamic_ecs_stat(0), 2);
        assert_eq!(dynamic_ecs_stat(1), 1);
        assert_eq!(phases(), [0; 4]);
    }

    fn teardown() {
        DYNAMIC.with(|arena| *arena.borrow_mut() = empty_arena());
        assert_released();
        assert_eq!(dynamic_ecs_stat(0), 0);
        assert_eq!(phases(), [0; 4]);
    }

    fn phases() -> [u32; 4] {
        [2, 3, 4, 5].map(|kind| dynamic_ecs_stat(kind))
    }

    fn published() -> (usize, f64) {
        with_dynamic(0, None, |d| Some((d.active, d.properties[1]))).unwrap()
    }

    fn staged() -> (usize, f64) {
        with_world(|world| {
            let state = world.resource::<Snapshot>().0.try_read().unwrap();
            (state.pending_count, state.io[ObstacleWorld::SELECTED_COUNT])
        })
    }

    #[test]
    fn schedules_only_publish_staged_actor_properties_at_commit() {
        configure(7.);
        for (frame, press, previous) in [(1, 7., (0, 0.)), (2, 9., (1, 7.))] {
            let prev = frame - 1;
            with_dynamic(1, (), |d| d.obstacle[obstacle_word::PRESS_MODE] = press);
            assert_eq!(obstacle_world_prepare(frame * 17, 0), 1);
            assert_eq!(phases(), [frame, prev, prev, prev]);
            assert_eq!(staged(), (0, 0.));
            assert_eq!(obstacle_world_update(frame * 17), 0);
            assert_eq!(phases(), [frame, frame, prev, prev]);
            assert_eq!(staged(), (0, 0.));
            assert_eq!(obstacle_world_pair(), 1);
            assert_eq!(phases(), [frame, frame, frame, prev]);
            assert_eq!(staged(), (1, 1.));
            assert_eq!(published(), previous);
            with_dynamic(1, (), |d| d.properties[1] = -1.);
            assert_eq!(obstacle_world_commit(), 1);
            assert_eq!(phases(), [frame; 4]);
            assert_eq!(staged(), (0, 1.));
            assert_eq!(published(), (1, press));
        }
        teardown();
    }

    #[test]
    fn separate_thread_registry_can_drop_owners_while_a_pair_is_pending() {
        configure(3.);
        assert_eq!(obstacle_world_prepare(100, 0), 1);
        assert_eq!(obstacle_world_update(100), 0);
        assert_eq!(obstacle_world_pair(), 1);
        std::thread::spawn(|| {
            configure(5.);
            assert_eq!(obstacle_world_prepare(200, 0), 1);
            assert_eq!(obstacle_world_update(200), 0);
            assert_eq!(obstacle_world_pair(), 1);
            assert_eq!(obstacle_world_commit(), 1);
            assert_eq!(published(), (1, 5.));
            teardown();
        })
        .join()
        .unwrap();
        assert_eq!(phases(), [1, 1, 1, 0]);
        assert_eq!(staged(), (1, 1.));
        assert_eq!(obstacle_world_commit(), 1);
        assert_eq!(published(), (1, 3.));
        teardown();
    }

    #[test]
    fn disposed_rows_fail_without_counting_successful_phases() {
        configure(3.);
        assert_eq!(dynamic_dispose(1), 0);
        assert_eq!(dynamic_dispose(1), -1);
        assert_eq!(dynamic_ecs_stat(0), 1);
        assert_eq!(obstacle_world_prepare(100, 0), -1);
        assert_eq!(obstacle_world_update(100), -1);
        assert_eq!(obstacle_world_pair(), -1);
        assert_eq!(dynamic_dispose(0), 0);
        assert_eq!(obstacle_world_commit(), -1);
        assert_eq!(phases(), [0; 4]);
        teardown();
    }
}

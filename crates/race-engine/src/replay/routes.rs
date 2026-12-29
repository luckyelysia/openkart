use super::{error, input, Answer};
use bevy::prelude::*;
use openkart_simulation::{
    app_runtime::{with_kernel, Kernel},
    race_driver::RoutePresentation,
};
use serde::Serialize;
use serde_json::json;
#[derive(Clone, Copy, Serialize)]
struct Surface {
    rain: bool,
    snow: bool,
    lensflare: bool,
    flash: u32,
}
impl Surface {
    fn accept(&mut self, tag: &str) {
        let mut state = self.presentation();
        state.accept_tag(tag);
        self.rain = state.rain.unwrap_or(self.rain);
        self.snow = state.snow.unwrap_or(self.snow);
        self.lensflare = state.lens;
        self.flash = state.flash;
    }

    fn presentation(self) -> RoutePresentation {
        RoutePresentation {
            rain: Some(self.rain),
            snow: Some(self.snow),
            lens: self.lensflare,
            flash: self.flash,
            // Observed route sampling does not trigger live course audio.
            rain_stops: 0,
        }
    }
}

#[derive(Serialize)]
pub(super) struct RouteSnapshot {
    pub(super) route: [f64; 9],
    surface: Surface,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RouteRecord {
    time_ms: f64,
    lap: f64,
    distance: f64,
    surface: Surface,
}

pub(super) trait PlaybackAccess {
    fn source_stamps(&self, id: u32) -> Result<Vec<f64>, String>;
    fn route_stamps(&self, id: u32, from: f64, to: f64) -> Result<Vec<[f64; 9]>, String>;
    fn sample_position(&mut self, id: u32, time: f64) -> Result<[f64; 3], String>;
}
pub(super) struct Routes {
    pub(super) actor: u32,
    session: u32,
    surfaces: Vec<String>,
    surface: Surface,
    initial_rain: bool,
    initial_snow: bool,
    records: Vec<RouteRecord>,
    previous: Option<[f64; 3]>,
    live: bool,
    live_start: Option<[f64; 3]>,
    elapsed: f64,
    playback: Option<u32>,
}
impl Routes {
    pub(super) fn binding(&self) -> (u32, u32) {
        (self.session, self.actor)
    }
    pub(super) fn new(
        world: &mut World,
        actor: u32,
        a: &[f64],
        text: &str,
    ) -> Result<Self, String> {
        if a.len() != 2 {
            return Err(error("Invalid native replay route binding"));
        }
        let session = a[0] as u32;
        crate::simulation::validate(world, session)
            .map_err(|_| error("Foreign native replay route world"))?;
        let value = input(text)?;
        let surfaces = value["surfaces"]
            .as_array()
            .ok_or_else(|| error("Native replay route surface table required"))?
            .iter()
            .map(|s| {
                s.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| error("Invalid replay route surface"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let rain = a[1] != 0.;
        let snow = value["snowOnStart"] == true;
        with_kernel(world, |kernel| {
            kernel.route(|route| route.replay_validate(actor, &surfaces))
        })
        .map_err(error)?;
        Ok(Self {
            actor,
            session,
            surfaces,
            surface: Surface {
                rain,
                snow,
                lensflare: false,
                flash: 0,
            },
            initial_rain: rain,
            initial_snow: snow,
            records: Vec::new(),
            previous: None,
            live: false,
            live_start: None,
            elapsed: f64::NEG_INFINITY,
            playback: None,
        })
    }
    fn seed<K: Kernel>(
        &mut self,
        kernel: &mut K,
        position: [f64; 3],
    ) -> Result<RouteSnapshot, String> {
        self.surface = Surface {
            rain: self.initial_rain,
            snow: self.initial_snow,
            lensflare: false,
            flash: 0,
        };
        let section = kernel
            .route(|phase| phase.replay_seed(self.actor, position, &self.surfaces))
            .map_err(error)?;
        self.previous = Some(position);
        if !self.surfaces[section].is_empty() {
            self.surface
                .accept(&format!("{}:in:next", self.surfaces[section]));
        }
        self.state(kernel)
    }
    fn state<K: Kernel>(&self, kernel: &mut K) -> Result<RouteSnapshot, String> {
        let route = kernel
            .route(|phase| phase.replay_state(self.actor))
            .map_err(error)?;
        Ok(RouteSnapshot {
            route,
            surface: self.surface,
        })
    }
    fn advance<K: Kernel>(
        &mut self,
        kernel: &mut K,
        position: [f64; 3],
    ) -> Result<RouteSnapshot, String> {
        let previous = self
            .previous
            .ok_or_else(|| error("Native replay route must be seeded"))?;
        if position != previous {
            let tags = kernel
                .route(|phase| {
                    if self.live {
                        phase.replay_advance_plain(self.actor, previous, position, &self.surfaces)
                    } else {
                        phase.replay_advance(self.actor, previous, position, &self.surfaces)
                    }
                })
                .map_err(error)?;
            for tag in tags {
                self.surface.accept(&tag);
            }
        }
        self.previous = Some(position);
        self.state(kernel)
    }
    fn sample_record(&self, time: f64) -> Result<&RouteRecord, String> {
        if !time.is_finite() {
            return Err(error("Invalid replay route sample time"));
        }
        if self.records.is_empty() {
            return Err(error("Replay is missing a track trajectory"));
        }
        let (mut left, mut right) = (0, self.records.len());
        while left < right {
            let middle = (left + right) >> 1;
            let at = self.records[middle].time_ms;
            if !at.is_finite() {
                return Err(error("Invalid replay route sample time"));
            }
            if at <= time {
                left = middle + 1;
            } else {
                right = middle;
            }
        }
        Ok(&self.records[left.saturating_sub(1)])
    }

    #[cfg(any(test, feature = "desktop"))]
    pub(super) fn environment_at(&self, time: f64) -> Option<RoutePresentation> {
        let surface = if !self.records.is_empty() {
            self.sample_record(time).ok()?.surface
        } else {
            self.previous?;
            self.surface
        };
        Some(surface.presentation())
    }

    fn advance_live<K: Kernel>(
        &mut self,
        kernel: &mut K,
        playback: &mut impl PlaybackAccess,
        playback_id: u32,
        elapsed: f64,
        position: [f64; 3],
    ) -> Result<RouteSnapshot, String> {
        if !self.live {
            return Err(error("Invalid ghost route frame"));
        }
        if elapsed < self.elapsed {
            self.seed(
                kernel,
                self.live_start
                    .ok_or_else(|| error("Ghost route owner must be seeded at race start."))?,
            )?;
            self.elapsed = f64::NEG_INFINITY;
        }
        if elapsed == self.elapsed {
            return self.state(kernel);
        }
        let stamps = playback.route_stamps(playback_id, self.elapsed, elapsed)?;
        // A jump changes the occupied section without crossing the gates or
        // applying their surface effects. Compare poses before consuming stamps.
        if self
            .previous
            .is_some_and(|from| openkart_simulation::track::replay::is_live_jump(from, position))
        {
            kernel
                .route(|phase| phase.replay_rebind(self.actor, position, &self.surfaces))
                .map_err(error)?;
            self.previous = Some(position);
        } else {
            for stamp in stamps {
                self.advance(
                    kernel,
                    [stamp[1], stamp[3], crate::actor_math::f(-stamp[2])],
                )?;
            }
            self.advance(kernel, position)?;
        }
        self.elapsed = elapsed;
        self.state(kernel)
    }

    pub(super) fn advance_playback<K: Kernel>(
        &mut self,
        kernel: &mut K,
        playback: &mut impl PlaybackAccess,
        active_session: Option<u32>,
        time: Option<f64>,
    ) -> Result<RouteSnapshot, String> {
        if active_session != Some(self.session) {
            return Err(error("Released native replay route world"));
        }
        let playback_id = self
            .playback
            .ok_or_else(|| error("Native ghost route playback is unbound"))?;
        let time = time.ok_or_else(|| error("Invalid ghost route phase"))?;
        let position = playback.sample_position(playback_id, time)?;
        self.advance_live(
            kernel,
            playback,
            playback_id,
            time,
            [position[0], position[2], crate::actor_math::f(-position[1])],
        )
    }

    pub(super) fn command<K: Kernel>(
        &mut self,
        kernel: &mut K,
        playback: &mut impl PlaybackAccess,
        active_session: Option<u32>,
        op: u32,
        a: &[f64],
        _text: &str,
    ) -> Answer {
        if active_session != Some(self.session) {
            return Err(error("Released native replay route world"));
        }
        match op {
            8 => {
                let handle = a
                    .first()
                    .copied()
                    .ok_or_else(|| error("Missing native replay source"))?
                    as u32;
                let stamps = playback.source_stamps(handle)?;
                self.command(kernel, playback, active_session, 3, &stamps, "")
            }
            0 => {
                if a.len() != 3 {
                    return Err(error("Invalid replay route seed"));
                }
                self.seed(kernel, a.try_into().unwrap())
                    .map(|state| json!(state))
            }
            1 => {
                if a.len() != 3 {
                    return Err(error("Invalid replay route advance"));
                }
                self.advance(kernel, a.try_into().unwrap())
                    .map(|state| json!(state))
            }
            2 => self.state(kernel).map(|state| json!(state)),
            3 => {
                let (rows, remainder) = a.as_chunks::<4>();
                if rows.is_empty() || !remainder.is_empty() {
                    return Err(error("Replay is missing a track trajectory"));
                }
                // Check the whole input before seed resets weather or touches the track.
                let route_z = |y: f64| crate::actor_math::f(-y);
                let mut last_time = f64::NEG_INFINITY;
                for s in rows {
                    if !s[0].is_finite() || s[0] < last_time {
                        return Err(error("Invalid replay route sample time"));
                    }
                    if !s[1..].iter().all(|v| v.is_finite()) || !route_z(s[2]).is_finite() {
                        return Err(error("Invalid replay route position"));
                    }
                    last_time = s[0];
                }

                let mut records = Vec::with_capacity(rows.len());
                for s in rows {
                    let position = [s[1], s[3], route_z(s[2])];
                    let state = if records.is_empty() {
                        self.seed(kernel, position)?
                    } else {
                        self.advance(kernel, position)?
                    };
                    records.push(RouteRecord {
                        time_ms: s[0],
                        lap: state.route[1],
                        distance: state.route[4],
                        surface: state.surface,
                    });
                }
                self.records = records;
                Ok(json!(self.records.len()))
            }
            4 => self
                .sample_record(a.first().copied().unwrap_or(0.))
                .map(|record| json!(record)),
            6 => {
                if a.len() != 3 && a.len() != 4 {
                    return Err(error("Invalid ghost route seed"));
                }
                self.live = true;
                self.playback = a.get(3).copied().map(|v| v as u32);
                self.live_start = Some(a[..3].try_into().unwrap());
                self.elapsed = f64::NEG_INFINITY;
                self.seed(kernel, a[..3].try_into().unwrap())
                    .map(|state| json!(state))
            }
            5 => {
                if a.len() != 5 {
                    return Err(error("Invalid ghost route frame"));
                }
                self.advance_live(
                    kernel,
                    playback,
                    a[0] as u32,
                    a[1],
                    a[2..5].try_into().unwrap(),
                )
                .map(|state| json!(state))
            }
            7 => self
                .advance_playback(kernel, playback, active_session, a.first().copied())
                .map(|state| json!(state)),
            _ => Err(error("Invalid native replay route operation")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_simulation::app_runtime::{self as core, route::TrackColumns};

    struct Source(Vec<f64>);

    impl PlaybackAccess for Source {
        fn source_stamps(&self, id: u32) -> Result<Vec<f64>, String> {
            assert_eq!(id, 1);
            Ok(self.0.clone())
        }
        fn route_stamps(&self, _: u32, _: f64, _: f64) -> Result<Vec<[f64; 9]>, String> {
            Ok(self
                .0
                .chunks_exact(9)
                .map(|s| s.try_into().unwrap())
                .collect())
        }
        fn sample_position(&mut self, _: u32, _: f64) -> Result<[f64; 3], String> {
            unreachable!()
        }
    }

    fn crossing_route() -> (World, Routes) {
        let mut world = World::new();
        core::prepare_world(&mut world);
        assert_eq!(
            core::batch_in_world(&mut world, &[51], &[2., 0., 1., 1., 0., 0.]).unwrap(),
            [0.]
        );
        // A single gate at z = 100 separates flash and norain.
        let mut upload = |kind, data: &[f64]| {
            core::buffer_in_world(&mut world, 3, kind, 0, 0, data.len(), Some(data)).unwrap();
        };
        upload(
            0,
            &[
                100., 0., 0., 0., 1., 0., 0., 2., 100., 0., 0., 1., 0., 0., 0., 3.,
            ],
        );
        upload(
            2,
            &[
                -10., -10., 100., 10., -10., 100., 10., 10., 100., -10., -10., 100., 10., 10.,
                100., -10., 10., 100., 0., 0., 1., 0.,
            ],
        );
        upload(3, &[1., 0.]);
        let mut routes = recorded_routes();
        routes.surfaces = vec!["flash".into(), "norain".into()];
        (world, routes)
    }

    #[test]
    fn live_jump_skips_intermediate_gates_but_exact_threshold_crosses() {
        let (mut world, mut routes) = crossing_route();
        let mut source = Source(vec![5., 0., -110., 0., 0., 0., 0., 0., 0.]);
        with_kernel(&mut world, |kernel| {
            routes
                .command(kernel, &mut source, Some(7), 6, &[0., 0., 25.], "")
                .unwrap();
            // No projection frames in this fixture. A missed landing keeps the old section.
            let before = routes.state(kernel).unwrap();
            let jump = routes
                .advance_live(kernel, &mut source, 1, 10., [0., 0., 126.])
                .unwrap();
            assert_eq!(jump.route, before.route);
            assert_eq!(jump.surface.presentation(), before.surface.presentation());
            assert_eq!(routes.previous, Some([0., 0., 126.]));
            // Seek backwards to replay from the seed, this time moving exactly 100.
            let normal = routes
                .advance_live(kernel, &mut source, 1, 9., [0., 0., 125.])
                .unwrap();
            assert_eq!(normal.route[0], 1.);
            assert!(!normal.surface.rain);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn invalid_replacements_and_queries_leave_route_weather_and_kernel_untouched() {
        let (mut world, mut routes) = crossing_route();
        let mut source = Source(vec![10., 0., -25., 0., 10., 0., -125., 0.]);
        let mut track = world.query::<&TrackColumns>();
        let before = track.single(&world).unwrap().access_revision();
        with_kernel(&mut world, |kernel| {
            assert_eq!(
                routes.command(kernel, &mut source, Some(7), 8, &[1.], ""),
                Ok(json!(2))
            );
            Ok(())
        })
        .unwrap();
        let revision = track.single(&world).unwrap().access_revision();
        assert!(revision > before);
        let records = json!(routes.records);
        let weather = routes.surface.presentation();
        assert_eq!((weather.flash, weather.rain), (2, Some(false)));
        assert_eq!(routes.previous, Some([0., 0., 125.]));
        with_kernel(&mut world, |kernel| {
            for rows in [&[][..], &[10., 0., -25., 0., 11.]] {
                assert_eq!(
                    routes.command(kernel, &mut source, Some(7), 3, rows, ""),
                    Err(error("Replay is missing a track trajectory"))
                );
            }
            for (column, value) in [
                (0, 9.),
                (0, f64::NAN),
                (0, f64::INFINITY),
                (1, f64::NEG_INFINITY),
                (2, f64::MAX),
                (2, f64::NAN),
                (3, f64::INFINITY),
            ] {
                let mut rows = vec![10., 0., -25., 0., 11., 0., -50., 0.];
                rows[4 + column] = value;
                assert!(routes
                    .command(kernel, &mut source, Some(7), 3, &rows, "")
                    .is_err());
                source.0 = rows;
                assert!(routes
                    .command(kernel, &mut source, Some(7), 8, &[1.], "")
                    .is_err());
            }
            for time in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                assert!(routes
                    .command(kernel, &mut source, Some(7), 4, &[time], "")
                    .is_err());
                assert!(routes.environment_at(time).is_none());
            }
            for (time, index) in [(30., 1), (0., 0), (10., 1)] {
                assert_eq!(
                    routes
                        .command(kernel, &mut source, Some(7), 4, &[time], "")
                        .unwrap(),
                    records[index]
                );
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(json!(routes.records), records);
        assert_eq!(routes.surface.presentation(), weather);
        assert_eq!(routes.previous, Some([0., 0., 125.]));
        assert_eq!(track.single(&world).unwrap().access_revision(), revision);
    }

    #[test]
    fn advance_failure_propagates_without_publishing_partial_records() {
        let (mut world, mut routes) = crossing_route();
        let records = json!(routes.records);
        routes.surfaces[1].clear();
        with_kernel(&mut world, |kernel| {
            let rows = [0., 0., -25., 0., 1., 0., -125., 0.];
            assert_eq!(
                routes.command(kernel, &mut Source(vec![]), Some(7), 3, &rows, ""),
                Err(error("Native route surface notification is empty"))
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(json!(routes.records), records);
    }

    fn recorded_routes() -> Routes {
        let mut surface = Surface {
            rain: true,
            snow: false,
            lensflare: false,
            flash: 0,
        };
        let mut routes = Routes {
            actor: 8,
            session: 7,
            surfaces: vec![],
            surface,
            initial_rain: true,
            initial_snow: false,
            records: vec![],
            previous: None,
            live: false,
            live_start: None,
            elapsed: f64::NEG_INFINITY,
            playback: None,
        };
        for (time_ms, lap, distance, tag) in [
            (10., 1., 20., "flash:in:next"),
            (10., 1., 21., "norain:in:next"),
            (24., 2., 40., "lensflare:in:next"),
        ] {
            surface.accept(tag);
            routes.records.push(RouteRecord {
                time_ms,
                lap,
                distance,
                surface,
            });
        }
        routes
    }

    #[test]
    fn observed_weather_requires_the_registered_route_session() {
        use crate::replay::{self, Owner, Owners, ReplayRouteReadParams, RouteHandle, RouteState};
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let route = recorded_routes();
        let (session, actor) = route.binding();
        let id = 1;
        let state = RouteState {
            id,
            world: world.id(),
            route,
        };
        let handle = RouteHandle {
            world: world.id(),
            entity: world.spawn(state).id(),
            actor,
            session,
        };
        let mut owners = Owners::default();
        owners.entries.insert(id, Owner::Routes(handle));
        world.insert_resource(owners);
        let mut access = SystemState::<ReplayRouteReadParams>::new(&mut world);
        let routes = access.get(&world);
        replay::validate_environment_route(&world, session, id).unwrap();
        assert_eq!(
            routes.environment(session, id, 10).unwrap().rain,
            Some(false)
        );
        assert!(replay::validate_environment_route(&world, session + 1, id).is_err());
        assert!(routes.environment(session + 1, id, 10).is_none());
    }

    #[test]
    fn route_records_preserve_duplicate_order_and_surface_wire_shape() {
        let mut routes = recorded_routes();
        assert_eq!(routes.sample_record(0.).unwrap().distance, 20.);
        assert_eq!(
            json!(routes.sample_record(10.).unwrap()),
            json!({
                "timeMs":10.,"lap":1.,"distance":21.,
                "surface":{"rain":false,"snow":false,"lensflare":false,"flash":1}
            })
        );
        assert_eq!(routes.sample_record(24.).unwrap().lap, 2.);
        let changed = routes.environment_at(10.).unwrap();
        assert_eq!(changed.rain, Some(false));
        assert_eq!(changed.flash, 1);
        assert!(!changed.lens);
        assert!(routes.environment_at(24.).unwrap().lens);
        routes.records[1].time_ms = f64::NAN;
        assert!(routes.sample_record(10.).is_err());
        assert!(routes.environment_at(10.).is_none());
    }
}

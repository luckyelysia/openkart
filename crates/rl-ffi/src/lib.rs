//! Thread-local C ABI for NumPy and native trainers. See openkart_rl.h.
mod policy;
use openkart_rl::{
    Action, Env, PreparedRace, RaceMode, RaceOptions, Region, Snapshot, SpeedGrade, Status, VecEnv,
    WIDTH,
};
use policy::{column, project, FEATURES, TAIL};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{c_char, CStr, CString},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    data: String,
    track: String,
    kart: String,
    character: String,
    region: Region,
    speed: String,
    #[serde(default)]
    era: openkart_rl::Era,
    mode: String,
    laps: u32,
    count: usize,
    threads: usize,
    limit: u32,
    preroll: u32,
    policy: bool,
}

impl Config {
    fn options(&self) -> Result<RaceOptions, String> {
        let mut options = RaceOptions::new(self.laps);
        options.era = self.era;
        options.mode = RaceMode::parse(&self.mode)?;
        options.speed = SpeedGrade::parse(&self.speed)?;
        Ok(options)
    }
}

#[test]
fn v1_uses_shared_era_selection() {
    let mut value = serde_json::json!({
        "data":"pack","track":"course","kart":"example","character":"driver",
        "region":"auto","speed":"standard","mode":"time-attack","laps":1,
        "count":1,"threads":1,"limit":10,"preroll":0,"policy":false
    });
    let options = |v: &serde_json::Value| {
        serde_json::from_value::<Config>(v.clone())
            .unwrap()
            .options()
            .unwrap()
    };
    let defaults = options(&value);
    assert_eq!(defaults, RaceOptions::new(1));
    assert_eq!(defaults.ghost, openkart_rl::GhostMode::Off);
    assert_eq!(defaults.era, openkart_rl::Era::Auto);
    assert_eq!(
        defaults.speed.driving_era(defaults.era),
        openkart_rl::Era::Modern
    );
    let caps: serde_json::Value =
        serde_json::from_slice(unsafe { CStr::from_ptr(okrl_v1_describe()) }.to_bytes()).unwrap();
    assert_eq!(caps["era"]["default"], "auto");
    assert_eq!(caps["era"]["optional"], true);
    assert_eq!(caps["era"]["autoBySpeed"]["standard"], "modern");
    assert_eq!(caps["abi"], "okrl_v1");
    assert_eq!(caps["tickMs"], 16);
    assert_eq!(caps["rawWidths"], serde_json::json!([48, 7]));
    assert_eq!(caps["policyWidths"], serde_json::json!([40, 40, 6]));
    assert_eq!(caps["threadAffine"], true);
    assert_eq!(
        caps["actionBits"],
        serde_json::json!([
            "forward",
            "brake",
            "left",
            "right",
            "drift",
            "boost",
            "instantBoost",
            "swap"
        ])
    );
    assert_eq!(
        caps["snapshot"],
        serde_json::json!({"singleRow": true, "staticSceneOnly": true})
    );
    for key in ["equipment", "ghost"] {
        let mut unsupported = value.clone();
        unsupported[key] = serde_json::json!({});
        assert!(serde_json::from_value::<Config>(unsupported).is_err());
    }
    for era in openkart_rl::Era::ALL {
        value["era"] = serde_json::json!(era);
        assert!(caps["era"]["enum"]
            .as_array()
            .unwrap()
            .contains(&value["era"]));
        assert_eq!(options(&value).era, era);
    }
    value["era"] = serde_json::json!("unknown");
    assert!(serde_json::from_value::<Config>(value).is_err());
}

#[cfg(test)]
mod entry_tests {
    use super::*;

    // okrl_operation in openkart_rl.h
    const RESET: u32 = 0;
    const STEP: u32 = 1;
    const RESET_AT: u32 = 2;
    const SAVE: u32 = 3;
    const RESTORE: u32 = 4;
    const LAST: u32 = 5;

    fn create(count: usize, policy: bool) -> u64 {
        assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
        let config = serde_json::json!({
            "data": std::env::var("OPENKART_TEST_P3563_DATA").unwrap(),
            "track": "village_R01", "kart": "dragonSaberX", "character": "bazzi",
            "region": "cn", "speed": "standard", "mode": "time-attack", "laps": 1,
            "count": count, "threads": 2, "limit": 210, "preroll": 200, "policy": policy
        });
        let text = CString::new(config.to_string()).unwrap();
        let id = unsafe { okrl_v1_create(text.as_ptr()) };
        assert_ne!(id, 0, "{}", error());
        id
    }

    fn error() -> String {
        unsafe { CStr::from_ptr(okrl_v1_error()) }
            .to_string_lossy()
            .into_owned()
    }

    fn call(id: u64, op: u32, arg: u32, masks: &[u8], out: &mut [f32]) -> i32 {
        // Both slices remain live and disjoint throughout the synchronous call.
        unsafe {
            okrl_v1_call(
                id,
                op,
                arg,
                masks.as_ptr(),
                masks.len(),
                out.as_mut_ptr(),
                out.len(),
            )
        }
    }

    // Exercise the actual ABI without the optional local data pack.
    #[cfg(unix)]
    fn synthetic_policy(count: usize) -> Result<u64, String> {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let src = std::env::temp_dir().join(format!("okrl-{}-{id}", std::process::id()));
        let script = include_str!("../../../docs/content-v1/example.md")
            .split_once("<<'PY'\n")
            .unwrap()
            .1
            .split_once("\nPY\n")
            .unwrap()
            .0;
        let generated = std::process::Command::new("python3")
            .args(["-c", script])
            .arg(&src)
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .output()
            .unwrap();
        assert!(
            generated.status.success(),
            "{}",
            String::from_utf8_lossy(&generated.stderr)
        );
        let race = PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2));
        std::fs::remove_dir_all(&src).unwrap();
        let trainer = Trainer::from_race(race?, count, 2, 320, 0, true)?;
        HANDLES.with(|handles| handles.borrow_mut().insert(id, trainer));
        Ok(id)
    }

    #[cfg(unix)]
    #[test]
    fn bad_arguments_leave_storage_and_handle_usable() -> Result<(), String> {
        for count in [1, 2] {
            let id = synthetic_policy(count)?;
            let mut rows = vec![0.; count * (2 * FEATURES + TAIL)];
            let masks = vec![1; count];
            assert_eq!(call(id, STEP, 250, &masks, &mut rows), 1);
            assert_eq!(call(id, LAST, 0, &[], &mut rows), 1);
            let before = rows.clone();
            let checkpoint_error = if count == 1 {
                "no checkpoint"
            } else {
                "checkpoint requires one row"
            };
            for (op, arg, message) in [
                (STEP, 0, "repeat must be positive"),
                (RESET_AT, count as u32, "invalid operation or row"),
                (RESTORE, 0, checkpoint_error),
                (99, 0, "invalid operation or row"),
            ] {
                rows.fill(-17.);
                assert_eq!(call(id, op, arg, &masks, &mut rows), 0);
                assert_eq!(error(), message);
                assert!(rows.iter().all(|&v| v == -17.));
                assert_eq!(call(id, LAST, 0, &[], &mut rows), 1);
                assert_eq!(rows, before);
            }
            assert_eq!(call(id, STEP, 1, &masks, &mut rows), 1);
            assert_eq!(call(id, RESET_AT, 0, &[], &mut rows), 1);
            assert_eq!(okrl_v1_drop(id), 1);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn policy_columns_match_single_row_through_autoreset() -> Result<(), String> {
        let single = synthetic_policy(1)?;
        let batch = synthetic_policy(2)?;
        let mut row = [0.; 86];
        let mut rows = [0.; 172];
        for repeat in [250, 40, 40] {
            assert_eq!(call(single, STEP, repeat, &[1], &mut row), 1);
            assert_eq!(call(batch, STEP, repeat, &[1, 1], &mut rows), 1);
            for i in 0..2 {
                assert_eq!(rows[i * 40..][..40], row[..40]);
                assert_eq!(rows[80 + i * 40..][..40], row[40..80]);
                assert_eq!(rows[160 + i * 6..][..6], row[80..]);
            }
            assert_eq!(row[48], row[83] / 3500.);
        }
        assert_eq!(row[81], 2.);
        assert_eq!(okrl_v1_drop(single), 1);
        assert_eq!(okrl_v1_drop(batch), 1);
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
    fn raw_checkpoint_replays_from_a_held_action_and_reset_restores_preroll() {
        let id = create(1, false);
        let mut row = [0.; WIDTH + 7];
        assert_eq!(call(id, LAST, 0, &[], &mut row), 1);
        let initial = row;
        assert_eq!(&initial[WIDTH..WIDTH + 2], &[200., 200.]);
        assert_eq!(call(id, STEP, 4, &[1], &mut row), 1);
        let held = row;
        assert_eq!(call(id, SAVE, 0, &[], &mut row), 1, "{}", error());
        assert_eq!(call(id, STEP, 8, &[5], &mut row), 1);
        let end = row;
        assert_eq!(&end[WIDTH..], &[6., 210., 0., 0., 0., 1., 0.]);
        assert_eq!(call(id, RESTORE, 0, &[], &mut row), 1);
        assert_eq!(row, held);
        assert_eq!(call(id, STEP, 8, &[5], &mut row), 1);
        assert_eq!(row.map(f32::to_bits), end.map(f32::to_bits));
        assert_eq!(call(id, RESET, 0, &[], &mut row), 1);
        assert_eq!(row, initial);
        assert_eq!(okrl_v1_drop(id), 1);
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
    fn batch_resets_only_expired_rows_and_has_no_checkpoint() {
        let id = create(3, true);
        let mut rows = [0.; 3 * (2 * FEATURES + TAIL)];
        assert_eq!(call(id, LAST, 0, &[], &mut rows), 1);
        let initial = rows;
        for op in [SAVE, RESTORE] {
            assert_eq!(call(id, op, 0, &[], &mut rows), 0);
            assert_eq!(error(), "checkpoint requires one row");
        }
        assert_eq!(call(id, STEP, 6, &[1, 1, 1], &mut rows), 1);
        let active = rows;
        // Rows 0 and 1 share a worker. Row 2 is on a separate worker.
        assert_eq!(call(id, RESET_AT, 1, &[], &mut rows), 1);
        for i in 0..3 {
            let range = i * FEATURES..(i + 1) * FEATURES;
            let expected = if i == 1 { &initial } else { &active };
            assert_eq!(rows[range.clone()], expected[range]);
        }
        assert_eq!(call(id, STEP, 4, &[1, 1, 1], &mut rows), 1);
        let (next, rest) = rows.split_at(3 * FEATURES);
        let (last, tails) = rest.split_at(3 * FEATURES);
        for i in 0..3 {
            let range = i * FEATURES..(i + 1) * FEATURES;
            let tail = &tails[i * TAIL..][..TAIL];
            if i == 1 {
                assert_eq!(tail[1], 0.);
                assert_eq!(next[range.clone()], last[range.clone()]);
                assert_ne!(next[range.clone()], initial[range]);
            } else {
                assert_eq!(&tail[1..3], &[2., 5.]);
                assert_eq!(next[range.clone()], initial[range.clone()]);
                assert_ne!(next[range.clone()], last[range]);
            }
        }
        assert_eq!(okrl_v1_drop(id), 1);
    }
}

enum Backend {
    One(Box<Env>, Option<Box<Snapshot>>),
    Many(VecEnv),
}

struct Trainer {
    backend: Backend,
    actions: Vec<Action>,
    distances: Vec<f32>,
    policy: bool,
    preroll: u32,
    failed: bool,
}

impl Trainer {
    fn new(c: Config) -> Result<Self, String> {
        if c.count == 0
            || c.threads == 0
            || c.laps == 0
            || c.limit <= c.preroll
            || c.count > isize::MAX as usize / (4 * (2 * FEATURES + TAIL))
        {
            return Err("invalid batch size, thread count, laps or episode length".into());
        }
        let options = c.options()?;
        let race = PreparedRace::load(
            c.data.as_ref(),
            &c.track,
            &c.kart,
            &c.character,
            options,
            c.region,
        )?;
        Self::from_race(race, c.count, c.threads, c.limit, c.preroll, c.policy)
    }

    fn from_race(
        race: PreparedRace,
        count: usize,
        threads: usize,
        limit: u32,
        preroll: u32,
        policy: bool,
    ) -> Result<Self, String> {
        let backend = if count == 1 {
            Backend::One(Box::new(Env::new(race, limit)?), None)
        } else {
            Backend::Many(VecEnv::new(race, count, limit, threads)?)
        };
        let mut trainer = Self {
            backend,
            actions: vec![Action::default(); count],
            distances: vec![0.; count],
            policy,
            preroll,
            failed: false,
        };
        if preroll != 0 {
            trainer.reset(None)?;
        }
        Ok(trainer)
    }

    fn reset(&mut self, row: Option<usize>) -> Result<(), String> {
        match &mut self.backend {
            Backend::One(e, _) => {
                e.reset_with_preroll(self.preroll)?;
            }
            Backend::Many(e) => match row {
                Some(i) => {
                    e.reset_at_with_preroll(i, self.preroll)?;
                }
                None => {
                    e.reset_with_preroll(self.preroll)?;
                }
            },
        }
        Ok(())
    }

    fn visit(&self, mut f: impl FnMut(usize, &[f32], Status)) {
        match &self.backend {
            Backend::One(e, _) => {
                let step = e.last();
                f(0, &step.observation.row(), step.status);
            }
            Backend::Many(e) => {
                let b = e.last();
                for (i, row) in b.observations.chunks_exact(WIDTH).enumerate() {
                    f(i, row, b.statuses[i]);
                }
            }
        }
    }

    fn run(&mut self, op: u32, arg: u32, masks: &[u8], output: &mut [f32]) -> Result<(), String> {
        let count = self.actions.len();
        let stepping = op == 1;
        match op {
            0 => self.reset(None)?,
            1 => {
                for (action, &mask) in self.actions.iter_mut().zip(masks) {
                    *action = Action::from_mask(mask);
                }
                match &mut self.backend {
                    Backend::One(e, _) => {
                        self.distances[0] = e.last().observation.distance;
                        e.step_repeat(self.actions[0], arg)?;
                    }
                    Backend::Many(e) => {
                        for (dst, row) in self
                            .distances
                            .iter_mut()
                            .zip(e.last().observations.chunks_exact(WIDTH))
                        {
                            *dst = row[column::DISTANCE];
                        }
                        e.step_repeat(&self.actions, arg)?;
                    }
                }
            }
            2 => self.reset(Some(arg as usize))?,
            3 | 4 => {
                let Backend::One(e, slot) = &mut self.backend else {
                    return Err("checkpoint requires one row".into());
                };
                if op == 3 {
                    *slot = Some(Box::new(e.snapshot()?));
                } else {
                    e.restore(slot.as_ref().ok_or("no checkpoint")?)?;
                }
            }
            5 => {}
            _ => unreachable!("validated operation"),
        }
        if !self.policy {
            self.visit(|i, row, s| {
                let dst = &mut output[i * (WIDTH + 7)..][..WIDTH + 7];
                dst[..WIDTH].copy_from_slice(row);
                dst[WIDTH..].copy_from_slice(&s.row());
            });
            return Ok(());
        }
        let (next, rest) = output.split_at_mut(count * FEATURES);
        let (last, tails) = rest.split_at_mut(count * FEATURES);
        let mut done = false;
        self.visit(|i, row, status| {
            project(&mut last[i * FEATURES..][..FEATURES], row, status);
            let tail = &mut tails[i * TAIL..][..TAIL];
            if stepping {
                tail.copy_from_slice(&policy::transition(
                    row,
                    status,
                    self.distances[i],
                    arg,
                    self.preroll,
                ));
                done |= status.done();
            } else {
                tail.fill(0.);
            }
        });
        if done {
            match &mut self.backend {
                Backend::One(e, _) => {
                    e.reset_with_preroll(self.preroll)?;
                }
                Backend::Many(e) => {
                    e.reset_done(self.preroll)?;
                }
            }
            self.visit(|i, row, status| {
                project(&mut next[i * FEATURES..][..FEATURES], row, status)
            });
        } else {
            next.copy_from_slice(last);
        }
        Ok(())
    }
}

// A handle never dereferences a foreign pointer or transfers a Bevy world.
// An ID from another thread cannot resolve, even if the row count matches.
thread_local! {
    static HANDLES:RefCell<HashMap<u64,Trainer>>=RefCell::new(HashMap::new());
    static ERROR:RefCell<CString>=RefCell::new(CString::default());
}
static NEXT: AtomicU64 = AtomicU64::new(1);

fn guard<T: Default>(f: impl FnOnce() -> Result<T, String>) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("training panic".into()))
    {
        Ok(value) => value,
        Err(message) => {
            ERROR.with(|e| *e.borrow_mut() = CString::new(message.replace('\0', " ")).unwrap());
            T::default()
        }
    }
}

/// Borrowed immutable JSON, valid until the library unloads.
#[no_mangle]
pub extern "C" fn okrl_v1_describe() -> *const c_char {
    static DESCRIPTION: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    guard(|| {
        Ok(DESCRIPTION
            .get_or_init(|| {
                use openkart_rl::{Era, TICK_MS};
                let by_speed: serde_json::Map<_, _> = SpeedGrade::ALL
                    .into_iter()
                    .map(|speed| {
                        (
                            speed.as_str().to_owned(),
                            serde_json::json!(speed.driving_era(Era::Auto)),
                        )
                    })
                    .collect();
                CString::new(serde_json::json!({
            "abi":"okrl_v1","driveSchema":"openkart.drive/1","tickMs":TICK_MS,
            "rawWidths":[WIDTH,7],"policyWidths":[FEATURES,FEATURES,TAIL],
            "featureRevision":1,"rewardRevision":1,"threadAffine":true,
            "actionBits":["forward","brake","left","right","drift","boost","instantBoost","swap"],
            "snapshot":{"singleRow":true,"staticSceneOnly":true},
            "era":{"optional":true,"default":Era::default(),"enum":Era::ALL,"autoBySpeed":by_speed}
        }).to_string()).unwrap()
            })
            .as_ptr())
    })
}

#[no_mangle]
pub extern "C" fn okrl_v1_error() -> *const c_char {
    ERROR.with(|e| e.borrow().as_ptr())
}

/// # Safety
/// config must point to a readable NUL-terminated JSON string.
#[no_mangle]
pub unsafe extern "C" fn okrl_v1_create(config: *const c_char) -> u64 {
    guard(|| {
        if config.is_null() {
            return Err("null configuration".into());
        }
        let config = unsafe { CStr::from_ptr(config) };
        let trainer =
            Trainer::new(serde_json::from_slice(config.to_bytes()).map_err(|e| e.to_string())?)?;
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "handle exhaustion")?;
        HANDLES.with(|handles| handles.borrow_mut().insert(id, trainer));
        Ok(id)
    })
}

/// # Safety
/// Provide disjoint buffers of the declared lengths. Input contains valid
/// bytes. Output is aligned, writable float storage, exclusive for this call.
#[no_mangle]
pub unsafe extern "C" fn okrl_v1_call(
    id: u64,
    op: u32,
    arg: u32,
    input: *const u8,
    n: usize,
    output: *mut f32,
    len: usize,
) -> i32 {
    guard(|| {
        HANDLES.with(|handles| {
            let mut handles = handles.borrow_mut();
            let t = handles.get_mut(&id).ok_or("closed or foreign handle")?;
            if t.failed {
                return Err("discard failed environment".into());
            }
            let count = t.actions.len();
            let width = if t.policy {
                2 * FEATURES + TAIL
            } else {
                WIDTH + 7
            };
            if len != count * width
                || output.is_null()
                || !output.is_aligned()
                || (op == 1 && (n != count || input.is_null()))
            {
                return Err("invalid training buffer".into());
            }
            // Reject invalid calls before writing to the caller's buffer or
            // marking a potentially mutating operation in progress.
            match op {
                1 if arg == 0 => return Err("repeat must be positive".into()),
                2 if arg as usize >= count => return Err("invalid operation or row".into()),
                3 | 4 if count != 1 => return Err("checkpoint requires one row".into()),
                4 if matches!(t.backend, Backend::One(_, None)) => {
                    return Err("no checkpoint".into())
                }
                0..=5 => {}
                _ => return Err("invalid operation or row".into()),
            }
            let masks = if op == 1 {
                unsafe { std::slice::from_raw_parts(input, n) }
            } else {
                &[]
            };
            // Callers may provide uninitialized storage (e.g. numpy.empty).
            let out = unsafe {
                output.write_bytes(0, len);
                std::slice::from_raw_parts_mut(output, len)
            };
            t.failed = true;
            let result = t.run(op, arg, masks, out);
            t.failed = result.is_err() && matches!(op, 0..=2);
            result.map(|_| 1)
        })
    })
}

#[no_mangle]
pub extern "C" fn okrl_v1_drop(id: u64) -> i32 {
    guard(|| {
        HANDLES.with(|handles| {
            handles
                .borrow_mut()
                .remove(&id)
                .map(|_| 1)
                .ok_or_else(|| "closed or foreign handle".into())
        })
    })
}

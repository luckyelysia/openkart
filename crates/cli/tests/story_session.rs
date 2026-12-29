//! Story objectives can settle before a lap crossing. Use the public session
//! client to check both scopes, including the exact tick-limit boundary.
use std::{fs, process::Command};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and Python 3"]
fn story_session_publishes_a_single_finish_before_settlement() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("session.py"),
        include_str!("../../../examples/session.py"),
    )
    .unwrap();
    let result = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .current_dir(dir.path())
        .args(["-B", "-c", r#"
import session, sys
binary, data = sys.argv[1:]
def run(scope, ticks):
    events = []
    args = ["--headless", "--client", data, "--story", "chapter1:8:0",
            "--story-idle", "--events-scope", scope, "--ticks", str(ticks)]
    assert session.watch(binary, args, events.append, timeout=120) == 0
    end = events[-1]
    assert end["type"] == "end" and end["lifecycleGaps"] == 0, end
    return events

baseline = run("lifecycle", 37700)
count = baseline[-1]["hostCalls"]
assert 1 < count < 37700, baseline[-1]
for scope, ticks in [("drive", count - 1), ("drive", count), ("lifecycle", count), ("lifecycle", 37700)]:
    events = baseline if ticks == 37700 else run(scope, ticks)
    complete = ticks == count or ticks == 37700
    expected = ["ready", "started"] + (["finished", "settled"] if complete else [])
    order = [e["type"] for e in events if e["type"] in ("ready", "started", "finished", "settled")]
    assert events[-1]["outcome"] == ("finished" if complete else "tickLimit")
    if scope == "drive":
        last = next(e for e in reversed(events) if e["type"] == "step")
        status = last["status"]
        assert status["terminated"] == complete and status["truncated"] != complete, status
        assert last["observation"]["finished"] == complete, last
        if complete:
            settled = next(e for e in events if e["type"] == "settled")
            assert status["finishMs"] == settled["finishMs"] and settled["resultsReady"]
            assert last["seq"] < next(e["seq"] for e in events if e["type"] == "finished")
    assert order == expected, (scope, ticks, order)
"#])
        .arg(env!("CARGO_BIN_EXE_openkart"))
        .arg(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap())
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

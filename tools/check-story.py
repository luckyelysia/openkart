"""P3563 CN. Exercise ordinary input and validate outcomes without saving game state."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

# Test one mission per family and exercise AI types 34 and 35 separately.
# Pin the sample so adding a chapter cannot silently replace a regression case.
CASES = [
    ("chapter1:1:0", "TimeAttack", "timeout"),
    ("chapter1:3:0", "Shadow", "timeout"),
    ("chapter1:7:0", "Delivery", "timeout"),
    ("chapter1:8:0", "Tracing", "lostContact"),
    ("chapter1:11:0", "KnockOut", "eliminated"),
    ("chapter1:12:0", "CheckpointTimeAttack", "timeout"),
    ("chapter2:2:0", "CheckpointMaxSpeed", "timeout"),
    ("chapter2:3:0", "AiKart", "opponentFinished"),
    ("chapter4:6:0", "Escape", "caught"),
    ("chapter_NewChina2:8:0", "AiKart", "opponentFinished"),
    ("chapter_black1:20:0", "ItemAttack", "timeout"),
    ("chapter_black3:6:0", "StayZone", "timeout"),
    ("chapter_fengshen:3:0", "ItemAttackCheckPoint", "timeout"),
]


class StoryError(RuntimeError):
    """A validation error safe to print without the client report."""


def require(condition, message):
    if not condition:
        raise StoryError(message)


def validate(row, mission):
    require("error" not in row, "mission failed to start")
    run = row["run"]
    story = run["story"]
    require(row["mission"] == story["mission"] == mission, "wrong mission")
    require(run["mode"] == "story" and run["elapsed_ms"] > 0, "story clock did not start")
    require(run["new_record"] is False and run["ghost"] in ("off", "story")
            and run["best_ms"] is None, "unexpected story record or ghost")
    reason = story["reason"]
    require((story["passed"] is None) == (reason is None) == (story["finish_ms"] is None),
            "incomplete verdict")
    if reason is not None:
        wins = {"finishLine", "heldZone", "overtook", "escaped", "allSpeedGates", "survived"}
        losses = {"timeout", "collisionLimit", "zoneNotHeld", "missedGate", "remainingTargets",
                  "opponentFinished", "speedBelowTarget", "eliminated", "lostContact", "caught"}
        require(reason in wins | losses and story["passed"] is (reason in wins), "wrong verdict")
    if reason == "timeout":
        require(story["finish_ms"] > story["limit_ms"], "premature timeout")
    if reason == "speedBelowTarget":
        speed, target = story["checkpoint_speed"]
        require(speed < target, "speed target met")
    if reason == "collisionLimit":
        require(story["collisions"] >= story["collision_limit"] > 0, "invalid collision limit")
    if reason == "caught":
        require(story["lead_m"] < 0, "invalid pursuit lead")
    if reason == "finishLine":
        require(run["completed_laps"] >= run["laps"], "incomplete laps")
    return story


def sample(rows, idle):
    require(len(rows) == len(CASES), "wrong sample size")
    for row, (mission, kind, expected) in zip(rows, CASES):
        # The first time trial has no deadline, so use the next one for idle.
        if idle and kind == "TimeAttack":
            mission = "chapter1:2:0"
        story = validate(row, mission)
        require(story["kind"] == kind, f"{mission} wrong family")
        require(row["run"]["inputSource"] == ("storyIdle" if idle else "storyPilot"),
                f"{mission} wrong input")
        if idle:
            require(story["passed"] is False and story["reason"] == expected,
                    f"{mission} wrong idle result")
        if kind == "AiKart":
            require((story["ai_paths"] > 0) == (mission == "chapter_NewChina2:8:0"),
                    f"{mission} wrong AI paths")
        print(mission, kind, row["run"]["inputSource"], story["reason"] or "unfinished")


def check_scripted(output):
    # Single-threaded libtest can put --nocapture output between the name and ok.
    passed = []
    pending = None
    lines = output.rstrip().splitlines()
    require(lines and lines[-1].startswith("test result: "), "invalid test summary")
    summary = lines.pop()
    for line in lines:
        require(not line.startswith("test result: "), "invalid test summary")
        match = re.fullmatch(r"test (\S+) \.\.\.(?: |$)(.*)", line)
        if match:
            require(pending is None, "missing test result")
            pending, line = match.groups()
        if pending is not None:
            require(not line.startswith(("ignored", "FAILED")), "scripted test did not pass")
            if line == "ok":
                passed.append(pending)
                pending = None
    require(pending is None and passed.count("story::outcomes::story_p3563_outcomes") == 1,
            "story_p3563_outcomes did not pass")
    require(summary.startswith(
        f"test result: ok. {len(passed)} passed; 0 failed; 0 ignored;"), "invalid test summary")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe")
    parser.add_argument("data")
    parser.add_argument("--all", action="store_true", help="also check every driving entry")
    parser.add_argument("--scripted", action="store_true",
                        help="run the Rust tests with simulated inputs instead of driving")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory() as ghosts:
            check(args, dict(os.environ, OPENKART_GHOST_DIR=ghosts,
                             OPENKART_CONFIG=str(Path(ghosts) / "config.yaml")))
    except StoryError as exc:
        raise SystemExit(str(exc)) from None
    except subprocess.CalledProcessError as exc:
        raise SystemExit(f"story command failed with exit code {exc.returncode}") from None
    except (OSError, RuntimeError, ValueError, KeyError, TypeError):
        raise SystemExit("cannot run story checks or read their output") from None


def check(args, env):
    def invoke(choice, *flags, stdin=""):
        return subprocess.run(
            [args.exe, "run", "--client", args.data, "--story", choice, *flags],
            input=stdin, text=True, capture_output=True, check=True, env=env,
        ).stdout

    def sweep(ids, ticks, *flags):
        raw = invoke("sweep", "--headless", "--ticks", str(ticks), *flags,
                     stdin="".join(key + "\n" for key in ids))
        result = [json.loads(line) for line in raw.splitlines()]
        require([row["mission"] for row in result] == ids, "wrong sweep order or count")
        return result

    if args.scripted:
        env["OPENKART_P3563_DATA"] = str(Path(args.data).resolve())
        env.pop("OPENKART_STORY_PROBES", None)
        if args.all:
            entries = json.loads(invoke("audit"))["missions"]
            ready = [r for r in entries if r["status"] == "resolved"]
            missing = [r for r in entries
                       if r["status"] not in ("resolved", "requires_multiplayer")]
            if not ready:
                raise SystemExit("No driving missions resolved")
            env["OPENKART_STORY_PROBES"] = "\n".join(
                f"{r['mission']} {r['runtime_kind']}" for r in ready)
        result = subprocess.run(
            ["cargo", "test", "--locked", "-p", "openkart-race-host", "--features", "desktop",
             "--lib", "story_p3563_", "--", "--ignored", "--nocapture",
             "--test-threads=1", "--format=pretty", "--color=never"],
            cwd=Path(__file__).resolve().parents[1], env=env, text=True, capture_output=True,
        )
        require(result.returncode == 0, f"cargo test failed with exit code {result.returncode}")
        check_scripted(result.stdout)
        if args.all:
            if missing:
                raise SystemExit(f"{len(missing)} unresolved driving missions")
            print(len(ready), "scripted wins on original courses")
        return

    # A second choice on stdin must never start a second race.
    flags = ["--headless", "--story-idle", "--ticks", "37700"]
    play = [args.exe, "run", "--client", args.data, "--story", "play", *flags]
    result = subprocess.run(play, input="chapter_NewChina2\n5\nchapter1\n8\n",
                            text=True, capture_output=True, check=True, env=env)
    key = "chapter_NewChina2:5"
    require(f"--story {key}" in result.stderr and "--client" in result.stderr, "wrong replay hint")
    selected = validate({"mission": key, "run": json.loads(result.stdout)}, key)
    require(selected["reason"] == "caught", "wrong selected result")
    bad = subprocess.run(play, input="chapter1\ninvalid\nchapter1\n8\n",
                         text=True, capture_output=True, env=env)
    require(bad.returncode and not bad.stdout and "invalid selection" in bad.stderr,
            "invalid selection was not rejected")
    print("Single mission and invalid selection verified", flush=True)

    for idle in (True, False):
        print("Headless story sweep", "idle" if idle else "pilot", flush=True)
        ids = [case[0] for case in CASES]
        if idle:
            ids[0] = "chapter1:2:0"
        sample(sweep(ids, 37700, "--story-idle" if idle else "--story-drive"), idle)

    key = "chapter_NewMoonhill:1:0"
    run = json.loads(invoke(key, "--headless", "--story-drive", "--ticks", "37700"))
    require(validate({"mission": key, "run": run}, key)["passed"] is True, "pilot did not win")
    print(key, run["completed_laps"], run["story"]["finish_ms"])
    if args.all:
        entries = json.loads(invoke("audit"))["missions"]
        ids = [r["mission"] for r in entries if r["status"] != "requires_multiplayer"]
        require(ids, "no driving missions")
        errors = []
        for index, row in enumerate(sweep(ids, 225), 1):
            try:
                validate(row, row["mission"])
            except StoryError as exc:
                errors.append(f"mission {index}: {exc}")
        if errors:
            raise SystemExit("\n".join(errors))
        print(len(ids), "started")


if __name__ == "__main__":
    main()

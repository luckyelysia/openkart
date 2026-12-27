"""Synthetic CLI and libtest transcripts only. Run with and without python -O."""
import contextlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import unittest
from unittest.mock import patch

CHECK = runpy.run_path(str(Path(__file__).with_name("check-story.py")))
OUTCOMES = "story::outcomes::story_p3563_outcomes"
SUMMARY = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out"
OK = f"test {OUTCOMES} ... ok\n{SUMMARY}"
AUDIT = {"missions": [{"mission": "a", "status": "resolved", "runtime_kind": "Shadow"},
                      {"mission": "b", "status": "requires_multiplayer"},
                      {"mission": "c", "status": "resolved", "runtime_kind": "Escape"}]}


def result(output="", code=0, stderr=""):
    return subprocess.CompletedProcess([], code, output, stderr)


def row(key, kind="", reason=None, idle=False):
    story = dict(mission=key, kind=kind, reason=reason, lead_m=-1, limit_ms=10,
                 finish_ms=11 if reason else None, passed=reason == "finishLine" if reason else None,
                 ai_paths=int(key == "chapter_NewChina2:8:0"))
    run = dict(story=story, mode="story", elapsed_ms=11, new_record=False, best_ms=None,
               ghost="off", completed_laps=2, laps=2, inputSource="storyIdle" if idle else "storyPilot")
    return dict(mission=key, run=run)


def sweep(rows):
    return result("\n".join(map(json.dumps, rows)))


class StoryTest(unittest.TestCase):
    def invoke(self, replies, *flags, error=None):
        output = io.StringIO()
        with patch.object(sys, "argv", ["check-story.py", "fake", "data", *flags]), \
                patch.dict(os.environ, OPENKART_CONFIG="stale.yaml", OPENKART_GHOST_DIR="stale-ghosts"), \
                patch("subprocess.run", side_effect=replies) as run, contextlib.redirect_stdout(output):
            if error:
                with self.assertRaisesRegex(SystemExit, error):
                    CHECK["main"]()
                self.assertNotIn("scripted wins", output.getvalue())
            else:
                CHECK["main"]()
        calls = run.call_args_list
        for call in calls:
            env = call.kwargs["env"]
            directory = Path(env["OPENKART_GHOST_DIR"])
            self.assertNotEqual(directory, Path("stale-ghosts"))
            self.assertEqual(env["OPENKART_CONFIG"], str(directory / "config.yaml"))
            self.assertFalse(directory.exists())
        return output.getvalue(), calls

    def setUp(self):
        selected = row("chapter_NewChina2:5", "Escape", "caught", True)["run"]
        self.play = [result(json.dumps(selected), 0, "--client data --story chapter_NewChina2:5"),
                     result("", 1, "invalid selection")]
        self.idle = [row(key, kind, reason, True) for key, kind, reason in CHECK["CASES"]]
        self.idle[0] = row("chapter1:2:0", "TimeAttack", "timeout", True)
        self.pilot = [row(key, kind) for key, kind, _ in CHECK["CASES"]]
        self.win = row("chapter_NewMoonhill:1:0", reason="finishLine")["run"]

    def ordinary(self):
        return self.play + [sweep(self.idle), sweep(self.pilot), result(json.dumps(self.win))]

    def test_all_driving_entries(self):
        replies = self.ordinary() + [result(json.dumps(AUDIT)), sweep([row("a"), row("c")])]
        output, calls = self.invoke(replies, "--all")
        self.assertIn("2 started", output)
        self.assertEqual(calls[-1].kwargs["input"], "a\nc\n")
        for rows in ([row("c"), row("a")], [row("a")]):
            self.invoke(replies[:-1] + [sweep(rows)], "--all", error="order or count")

    def test_play_and_invalid_selection(self):
        self.invoke([result(self.play[0].stdout)], error="replay hint")
        self.invoke([self.play[0], result()], error="invalid selection")

    def test_timeout_equality_and_records(self):
        self.idle[0]["run"]["story"]["finish_ms"] = 10
        self.invoke(self.ordinary(), error="premature timeout")
        self.idle[0]["run"]["story"]["finish_ms"] = 11
        for changes in (dict(new_record=True), dict(best_ms=1), dict(ghost="personal")):
            self.pilot[0]["run"] = dict(row("chapter1:1:0", "TimeAttack")["run"], **changes)
            self.invoke(self.ordinary(), error="record or ghost")

    def test_wrong_verdict(self):
        self.win["story"]["passed"] = False
        self.invoke(self.ordinary(), error="wrong verdict")
        self.win["story"]["reason"] = "timeout"
        self.invoke(self.ordinary(), error="pilot did not win")
        self.idle[0]["run"]["story"]["reason"] = "lostContact"
        self.invoke(self.ordinary(), error="wrong idle result")

    def test_scripted_scope(self):
        with patch.dict(os.environ, OPENKART_STORY_PROBES="stale"):
            _, calls = self.invoke([result(OK)], "--scripted")
        self.assertNotIn("OPENKART_STORY_PROBES", calls[0].kwargs["env"])
        for flag in ("--locked", "story_p3563_", "--ignored", "--nocapture",
                     "--test-threads=1", "--format=pretty", "--color=never"):
            self.assertIn(flag, calls[0].args[0])
        log = (f"test {OUTCOMES} ... START a Shadow\nPASS a Shadow finishLine\nok\n"
               "test story::items::story_p3563_pack ... ok\n" + SUMMARY.replace("1 passed", "2 passed"))
        output, calls = self.invoke([result(json.dumps(AUDIT)), result(log)], "--scripted", "--all")
        self.assertIn("2 scripted wins", output)
        self.assertEqual(calls[-1].kwargs["env"]["OPENKART_STORY_PROBES"], "a Shadow\nc Escape")

    def test_unresolved_audit(self):
        missing = {"mission": "d", "status": "missing", "error": "private detail"}
        audit = result(json.dumps({"missions": AUDIT["missions"] + [missing]}))
        self.invoke([audit, result(OK)], "--scripted", "--all", error="^1 unresolved driving missions$")
        self.invoke([result('{"missions": []}')], "--scripted", "--all", error="No driving missions")

    def test_no_false_scripted_wins(self):
        for log, code in [("", 0), (SUMMARY.replace("1 passed", "0 passed"), 0),
                          (OK.splitlines()[0], 0),
                          (OK.replace(OUTCOMES, OUTCOMES + "_extra"), 0),
                          (OK.replace("... ok", "... ignored, needs data"), 0),
                          (OK.replace("... ok", "... FAILED"), 0),
                          (OK.replace("1 passed", "0 passed"), 0),
                          (OK.replace("... ok", "... START\ntest other ... ok"), 0), (OK, 1)]:
            with self.subTest(log=log, code=code):
                self.invoke([result(json.dumps(AUDIT)), result(log, code)], "--scripted", "--all",
                            error="did not pass|missing test result|invalid test summary|cargo test failed")


if __name__ == "__main__":
    unittest.main()

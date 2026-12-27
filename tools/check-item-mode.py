"""Exercise the installed CN 3563 item pack in the host, renderer and direct room."""

import argparse
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Cross-pack tests are only part of a complete run with every original pack.
# Each entry lists the test path, the versions that stay unrun in single-pack
# mode, and the P3563-only test that preserves its P3563 branch.
CROSS_PACK = [
    (
        "story::items::story_item_identity_does_not_require_an_engine_grade",
        ("P872", "P1141", "P1243", "P1616"),
        None,
    ),
    (
        "story::items::stage_tests::story_npc_schedule_keeps_the_players_pool_separate_in_both_packs",
        ("P872",),
        "p3563_story_npc_schedule_keeps_players_pool_separate",
    ),
    (
        "item_media::sweep::emp::concurrent_pickups_ignore_seat_order",
        ("P1141", "P1616"),
        None,
    ),
    (
        "item_media::sweep::emp::emp_distinguishes_ordinary_and_area_drag",
        ("P1243",),
        "p3563_ordinary_and_area_emp",
    ),
    (
        "item_media::sweep::magnet_rewards_can_strike_during_launch::p2626",
        ("P2626",),
        None,
    ),
    (
        "item_media::sweep::area_ufo_uses_the_rank_pool_and_the_recipients_bonus",
        ("P872", "P1141", "P1243", "P1616", "P2626"),
        None,
    ),
    (
        "item_media::sweep::optional_media_preserves_definitions_and_hit_motion",
        ("P872",),
        "p3563_optional_media_preserves_definitions_and_hit_motion",
    ),
    (
        "item_media::sweep::rocket_pair_never_grants_resistance_in_either_pack",
        ("P872",),
        "p3563_rocket_pair_never_grants_resistance",
    ),
    (
        "story::items::stage_tests::story_prizes_require_an_exact_shield_token",
        ("P872", "P1141", "P1243", "P1616"),
        None,
    ),
    (
        "story::items::stage_tests::story_cloud_crossings_follow_the_cast_variant",
        ("P872", "P1141", "P1243", "P1616", "P2626"),
        None,
    ),
    (
        "item_media::sweep::contact::ordinary_siren_contact_and_next_pickup_replay",
        ("P872", "P1141", "P1243", "P1616", "P2626"),
        None,
    ),
    (
        "item_media::sweep::story_npc_schedule_loads_all_item_missions",
        ("P872", "P1141", "P1243", "P1616"),
        "p3563_story_item_evidence_matches_catalog",
    ),
]

REQUIRED_P3563 = [
    "item_media::sweep::all_item_stages",
    "item_media::sweep::p3563_story_item_evidence_matches_catalog",
    "item_media::sweep::p3563_grid_cloud_sources_cover_natural_states",
    "item_media::sweep::p3563_optional_media_preserves_definitions_and_hit_motion",
    "item_media::sweep::p3563_rocket_pair_never_grants_resistance",
    "item_media::sweep::p3563_ordinary_and_area_emp",
    "item_media::sweep::pack_inventory_consumes_one_press_and_binds_the_selected_variant",
    "story::items::p3563_story_npc_schedule_keeps_players_pool_separate",
    "story::items::stage_tests::p3563_stage_items",
    "story::items::story_p3563_pack",
    "world_session::m1_world::grid_item_motion_escape_and_rewind",
    "world_session::m1_world::shared_grid_equipment_uses_the_selected_rider_for_every_slot",
]

REQUIRED_CROSS_PACK = [
    item[0] for item in CROSS_PACK
]

REQUIRED_FULL_EXTRA = [
    "world::scene::classic_camera_tests::item_scene_sweep::item_scene_sweep",
    "world::scene::view_prepare::tests::desktop_item_playback_uses_the_simulation_epoch_and_leaves_world_sources_alone",
]

REQUIRED_DIRECT = [
    "room::native::tests::shared_rider_defaults_and_recording_round_trip",
    "room::native::tests::shared_rider_changes_authoritative_pickup_and_admission",
    "room::native::tests::omitted_box_list_uses_course_markers_and_keeps_item_play_enabled",
    "room::native::tests::item_room_transfers_authoritative_view_with_track_markers",
    "room::native::tests::native_client_and_automatic_driver_agree_through_team_settlement",
    "room::m6::m7_m6_faults",
]

SUMMARY = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;",
    re.M,
)
TEST_LINE = re.compile(r"^test (\S+) \.\.\. (.*)$")


def preflight_pack(version, path, source):
    resolved = Path(path).resolve()
    if not resolved.is_dir() or not (resolved / "aaa.pk").is_file():
        raise SystemExit(
            f"error: {source} must point to a Data directory containing aaa.pk"
        )
    return resolved


def parse_test_output(text):
    cases = {}
    pending = None
    for line in text.splitlines():
        match = TEST_LINE.match(line)
        if match:
            if pending is not None:
                raise RuntimeError(f"unfinished test: {pending}")
            pending, line = match.groups()
            if pending in cases:
                raise RuntimeError(f"duplicate test: {pending}")
        if pending is None:
            continue
        status = line.strip()
        if status.startswith("ignored, "):
            status = "ignored"
        if status in ("ok", "FAILED", "ignored"):
            cases[pending] = status
            pending = None
    if pending is not None:
        raise RuntimeError(f"unfinished test: {pending}")
    summaries = SUMMARY.findall(text)
    # Each invocation selects exactly one --lib test binary.
    if len(summaries) != 1:
        raise RuntimeError(f"expected one test result summary, got {len(summaries)}")
    result, *counts = summaries[0]
    passed, failed, ignored = map(int, counts)
    if (result == "FAILED") != bool(failed):
        raise RuntimeError("test result summary contradicts failure count")
    actual = (
        sum(status == "ok" for status in cases.values()),
        sum(status == "FAILED" for status in cases.values()),
        sum(status == "ignored" for status in cases.values()),
    )
    if (passed, failed, ignored) != actual:
        raise RuntimeError(
            "test result summary does not match named tests: "
            f"summary={(passed, failed, ignored)} names={actual}"
        )
    return cases, passed, failed, ignored


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "data", type=Path, help="client Data directory containing aaa.pk"
    )
    parser.add_argument(
        "--full",
        action="store_true",
        help="run all six packs plus the model archive, network and race replay checks",
    )
    parser.add_argument(
        "--drive",
        action="store_true",
        help="also load each story item race and drive the first 450 ticks",
    )
    args = parser.parse_args()
    data = args.data.resolve()
    if not (data / "aaa.pk").is_file():
        parser.error("expected a Data directory containing aaa.pk")
    env = dict(
        os.environ,
        OPENKART_P3563_DATA=str(data),
        OPENKART_TEST_P3563_DATA=str(data),
    )
    if args.full:
        for version in (872, 1141, 1243, 1616, 2626):
            key = f"OPENKART_TEST_P{version}_DATA"
            if not env.get(key):
                raise SystemExit(
                    f"error: --full requires {key} pointing at the P{version} "
                    "Data directory containing aaa.pk"
                )
            env[key] = str(preflight_pack(version, env[key], key))
    else:
        # Single-pack mode must not leak old pack locations into the run.
        for version in (872, 1141, 1243, 1616, 2626):
            env.pop(f"OPENKART_TEST_P{version}_DATA", None)
            env.pop(f"OPENKART_P{version}_DATA", None)

    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="openkart-item-mode-", dir="/tmp") as temp:
        report = Path(temp) / "item-report.json"
        env.update(
            OPENKART_GHOST_DIR=temp,
            OPENKART_ITEM_REPORT=str(report),
        )

        failures = []
        passed_by_package = {}
        totals = [0, 0, 0]

        def run(package, *filters, skips=()):
            command = [
                "cargo",
                "test",
                "--locked",
                "-p",
                package,
                "--features",
                "openkart-race-host/desktop"
                if package == "openkart-direct"
                else "desktop",
                "--lib",
                "--",
                *filters,
            ]
            for skip in skips:
                command.extend(["--skip", skip])
            command.extend(["--include-ignored"])
            if package != "openkart-direct":
                command.append("--nocapture")
            command.append("--test-threads=1")
            print("+", " ".join(command), flush=True)
            # Keep raw Cargo and --nocapture logs out of the diagnostics.
            process = subprocess.run(
                command,
                cwd=ROOT,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )
            code = process.returncode
            cases, passed, failed, ignored = parse_test_output(process.stdout)
            for owner, names in passed_by_package.items():
                if overlap := names.intersection(cases):
                    raise RuntimeError(f"duplicate test in {owner} and {package}: {min(overlap)}")
            passed_by_package[package] = {name for name in cases if cases[name] == "ok"}
            totals[0] += passed
            totals[1] += failed
            totals[2] += ignored
            ran = passed + failed + ignored
            print(
                f"{package}: {passed} passed, {failed} failed, "
                f"{ignored} ignored, {ran} ran (cargo exit {code})",
                flush=True,
            )
            if ran == 0:
                raise RuntimeError(
                    f"{package}: selected filters ran zero tests: {filters}"
                )
            if ignored:
                raise RuntimeError(
                    f"{package}: {ignored} selected test(s) stayed ignored"
                )
            if code != 0 or failed:
                failures.append(
                    (
                        package,
                        [name for name, status in cases.items() if status == "FAILED"],
                    )
                )

        if not args.full:
            print(
                "P3563 single-pack scope; unrun cross-pack cases and versions:",
                flush=True,
            )
            for name, versions, covered in CROSS_PACK:
                detail = f"requires {', '.join(versions)}"
                if covered:
                    detail += f"; P3563 branch covered by {covered}"
                print(f"  skipped {name} ({detail})", flush=True)

        run(
            "openkart-race-host",
            "story::items::",
            "item_media::",
            "pack_item_cues_survive_preload",
            "grid_item_motion_escape_and_rewind",
            "shared_grid_equipment_uses_the_selected_rider",
            "host::world::reticle::",
            "hud::ui::scanner::",
            *(["m4c_"] if args.full else []),
            skips=() if args.full else tuple(item[0] for item in CROSS_PACK),
        )
        if args.full:
            run("openkart-race-engine", "item_scene_sweep", "desktop_item_playback")
            run(
                "openkart-direct",
                "item_room_transfers",
                "shared_rider_",
                "omitted_box_list",
                "m7_m6_faults",
                "native_client_and_automatic_driver_agree",
            )
        required = {"openkart-race-host": REQUIRED_P3563}
        if args.full:
            required["openkart-race-host"] = REQUIRED_P3563 + REQUIRED_CROSS_PACK
            required["openkart-race-engine"] = REQUIRED_FULL_EXTRA
            required["openkart-direct"] = REQUIRED_DIRECT
        missing_names = []
        for package, names in required.items():
            missing = set(names).difference(passed_by_package.get(package, ()))
            missing_names.extend(f"{package}: {name}" for name in sorted(missing))
        if missing_names and not failures:
            raise RuntimeError(
                "required tests did not run or were skipped: "
                + ", ".join(missing_names)
            )

        result = None
        if report.is_file():
            result = json.loads(report.read_text())
        elif not failures:
            raise RuntimeError("missing item report")
        if result is not None and args.drive and not failures:
            race = subprocess.run(
                [
                    "cargo",
                    "run",
                    "--locked",
                    "-p",
                    "openkart-cli",
                    "--bin",
                    "openkart",
                    "--",
                    "--config",
                    str(Path(temp) / "config.yaml"),
                    "run",
                    "--client",
                    str(data),
                    "--story",
                    "sweep",
                    "--headless",
                    "--story-drive",
                    "--ticks",
                    "450",
                ],
                input="\n".join(result["missions"]) + "\n",
                text=True,
                stdout=subprocess.PIPE,
                cwd=ROOT,
                env=env,
                stderr=subprocess.PIPE,
            )
            if race.returncode:
                raise RuntimeError(f"story drive failed (cargo exit {race.returncode})")
            rows = [json.loads(line) for line in race.stdout.splitlines()]
            if [row["mission"] for row in rows] != result["missions"]:
                raise RuntimeError("unexpected mission list in story sweep")
            missing = []
            for row in rows:
                # This course is absent from the CN 3563 release. Preserve its
                # exact diagnostic and reject any new or different failure.
                if (
                    row.get("error")
                    == (
                        "story xyy_1:9:0 requires the missing track model xyy_I01/track.1s"
                    )
                    and row["mission"] == "xyy_1:9:0"
                ):
                    print(f"Unavailable: {row['error']}")
                    missing.append(row["mission"])
                    continue
                items = row.get("run", {}).get("story", {}).get("items", {})
                if not (items.get("cubes") and items.get("model_count")):
                    raise RuntimeError("failed to load item race")
            (target / "item-missions.jsonl").write_text(race.stdout)
            print(
                f"{len(rows) - len(missing)}/{len(rows)} story item races loaded and driven"
            )
        if result is not None:
            output = (target / report.name).relative_to(ROOT)
            (target / report.name).write_bytes(report.read_bytes())
            print(
                f"{result['levels']} mission configurations, {len(result['items'])} items, "
                f"{result['authoredModelColumns']} model references. Report saved to {output}"
            )
        summary = (
            f"{totals[0]}/{totals[0] + totals[1]} tests passed; "
            f"{totals[1]} failed, {totals[2]} ignored"
        )
        print(summary)
        if failures:
            details = "; ".join(
                f"{package}: {', '.join(names) if names else 'cargo exited unsuccessfully'}"
                for package, names in failures
            )
            raise SystemExit(f"error: failing test runs: {details} ({summary})")


if __name__ == "__main__":
    try:
        main()
    except RuntimeError as error:
        raise SystemExit(f"error: {error}") from None

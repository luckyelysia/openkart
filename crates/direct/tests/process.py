"""Run after cargo build --locked -p openkart-direct --bins (POSIX). Pass --release to both for optimized binaries."""

import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if not __debug__:
    raise SystemExit(
        "Direct verification requires Python assertions. Disable -O and PYTHONOPTIMIZE."
    )

n = int(sys.argv[1])
root = Path(tempfile.mkdtemp(prefix=f"direct-{n}-"))
print(root, flush=True)
assert os.environ["OPENKART_GHOST_DIR"]
bins = Path("target/release" if "--release" in sys.argv else "target/debug")


def check_preflight():
    # Make only the first two spawns overlap. Extra drivers must not take the blame.
    content = root / "content"
    script = Path("docs/content-v1/example.md").read_text().split("<<'PY'\n", 1)[1].split("\nPY\n", 1)[0]
    subprocess.run([sys.executable, "-c", script, content], check=True, stdout=subprocess.DEVNULL)
    route = content / "tracks/ring/route.json"
    doc = json.loads(route.read_text())
    second = doc["spawns"][1]
    doc["spawns"][1] = [-4, 0, -57.5]
    route.write_text(json.dumps(doc))
    profile = root / "profile.json"
    profile.write_text(json.dumps({"format": "openkart.profile/1", "nickname": "Eight"}))
    rules = root / "rules.json"
    errors = []
    for name, count, settings, seat, cause in [
        ("profile", 2, {}, "8", "Seat profile outside"),
        ("row", 2, {"riders": [{}]}, "2", "one rider per grid slot"),
        ("team", 2, {"teams": [1]}, "2", "one valid ID per racer"),
        ("reader", 3, {"riders": [{}, {"kart": "missing"}, {}]}, "2", "kart=missing"),
        *[(f"overlap-{n}", n, {"riders": [{}] * n}, "all", "Grid footprints overlap") for n in (3, 8)],
        ("double", 2, {"riders": [{}, {"kart": "missing"}]}, "all", "Unsupported grid corner"),
    ]:
        if name == "double":
            # The first spawn fails before the host consumes its peeked peer error.
            doc["spawns"][:2] = [[-4, 0, -48.25], second]
            route.write_text(json.dumps(doc))
        rules.write_text(json.dumps(settings))
        extra = ["--seat-profile", "8", profile] if name == "profile" else []
        room = root / name
        result = subprocess.run(
            [bins / "direct-server", "--rules", rules, *extra, "--content", content,
             "--kart", "box", "--character", "pilot", "127.0.0.1:0", str(count), "ring", room],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=15,
        )
        log = result.stdout
        assert result.returncode and not room.exists() and not re.search(r"^(listen=|ready=|start)", log, re.M), log
        print(name, log.splitlines()[0])
        if f"seat={seat} " not in log or cause not in log:
            errors.append(name)

    # A local roster error must surface before the client attempts a connection.
    invite = root / "invite.json"
    invite.write_text(json.dumps({"race": 42, "count": 2, "seat": 1, "cert": [], "token": [0] * 32}))
    rules.write_text(json.dumps({"teams": [1]}))
    result = subprocess.run(
        [bins / "direct-client", "--rules", rules, "--content", content, "--kart", "box",
         "--character", "pilot", "127.0.0.1:1", "ring", invite, "0" * 64],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=15,
    )
    log = result.stdout
    print("client-team", log.strip())
    assert result.returncode and "ready=" not in log, log
    expected = "seat=2 source=default kart=box character=pilot mode=speed-team pack=content track=ring"
    if expected not in log or "one valid ID per racer" not in log or "GridError" in log:
        errors.append("client-team")
    assert not errors, errors


if "--preflight" in sys.argv:
    check_preflight()
    sys.exit(0)


pack = sys.argv[sys.argv.index("--pack") + 1] if "--pack" in sys.argv else "P3563"
assert pack in ("P219", "P2626", "P3563")
stock = pack != "P3563"
data = os.environ[f"OPENKART_TEST_{pack}_DATA"]
mode = sys.argv[sys.argv.index("--mode") + 1] if "--mode" in sys.argv else None
if mode is not None:
    assert n == (2 if stock else 4) and mode in ("speed-solo", "speed-team", "item-solo", "item-team")
    assert not {"--m6", "--dnf", "--slow-rejoin"} & set(sys.argv)
extended = not stock and (mode is not None or "--m6" in sys.argv)
track = "desert_I01" if extended else "village_R01"
flags = []
if stock:
    # Two independent stock clients, using the course's own item boxes.
    assert mode and (pack != "P219" or mode.startswith("speed-"))
    track = "desert_I01"
    rules = root / "rules.json"
    kart = "practice0" if pack == "P219" else "kart/cotton_9th"
    rider = {"kart": kart, "character": "dao"}
    config = {"rider": rider}
    if mode.endswith("-team"):
        config["teams"] = [1, 2]
    if mode.startswith("item-"):
        config["items"] = {"seed": 1}
    flags = ["--rules", rules]
elif extended:
    if not mode:
        assert n in (2, 8)
    rules = root / "rules.json"
    config = {"contact": True}
    if not mode or mode.endswith("-team"):
        config["teams"] = [1, 2] * (n // 2)
    if not mode or mode.startswith("item-"):
        # At the first pickup a small difference in input arrival can move
        # the first seat between the leader and chase tables. Roll 94 is
        # Scanning in both. The fourth seat needs the chase table for a fly.
        seed, box_x = (1825, 535.3) if n == 2 else (1459, 539.3)
        config["items"] = {"seed": seed, "boxes": [[box_x, 30.2, -638.59]]}
    if n == 2:
        config["rider"] = {
            "kart": "dragonSaberX",
            "character": "brodi",
            "headBandId": 55,
            "balloonId": 1,
        }
    rules.write_text(json.dumps(config))
    flags = ["--rules", rules]
room = root / "room"
children = []


def spawn(name, role, *args):
    with (root / name).open("w") as log:
        child = subprocess.Popen(
            [bins / f"direct-{role}", *flags, *args], stdout=log, stderr=subprocess.STDOUT
        )
    children.append(child)
    return child


def wait_line(name, prefix, interval=0.05):
    for _ in range(round(25 / interval)):
        for line in (root / name).read_text().splitlines():
            if line.startswith(prefix):
                return line
        time.sleep(interval)
    raise RuntimeError((root / name).read_text())


def reject_before_ready(name, settings, course, expected, reason):
    rules.write_text(json.dumps(settings))
    child = spawn(name, "server", "127.0.0.1:0", "2", course, data, room)
    assert child.wait(25) != 0
    log = (root / name).read_text()
    assert not room.exists() and not re.search(r"^(listen=|ready=|start)", log, re.M), log
    assert expected in log and reason in log, log
    print(name, expected, reason, "rejected before ready")


try:
    if stock:
        if pack == "P219":
            reject_before_ready(
                "default", {}, track,
                "seat=1 source=default kart=dragonSaberX character=bazzi mode=speed-solo",
                "missing kart asset",
            )
            reject_before_ready(
                "identity", dict(config, items={"seed": 1}), "village_I01",
                f"seat=1 source=explicit kart=practice0 character=dao mode={mode.replace('speed', 'item')}",
                "missing kart item identity",
            )
        reject_before_ready(
            "peer", {"riders": [rider, dict(rider, kart="missingKart")], "teams": [1, 2]},
            "village_R01", "seat=2 source=explicit kart=missingKart character=dao mode=speed-team",
            "no stock registration" if pack == "P2626" else "missing kart asset",
        )
        reject_before_ready(
            "team", {"rider": rider, "teams": [1, 0]}, track,
            f"seat=2 source=explicit kart={kart} character=dao mode=speed-team",
            "one valid ID per racer",
        )
        rules.write_text(json.dumps(config))
    # Only the host has this path. Drivers and spectators must be able to
    # connect and rejoin after it disappears, using the frozen invite labels.
    profile = root / "private-player.json"
    profile.write_text(
        json.dumps({"format": "openkart.profile/1", "nickname": "  SeatOne  ", "kart": "PrivateKart"})
    )
    server = spawn(
        "server", "server", "--seat-profile", "1", profile, "127.0.0.1:0", str(n), track, data, room
    )
    line = wait_line("server", "listen=")
    addr, pin = [x.split("=")[1] for x in line.split()]

    def client(i, name=None, file=None, cert=pin, course=track):
        return spawn(name or str(i), "client", addr, course, data, file or room / f"{i}.json", cert)

    profile.unlink()
    expected_names = ["SeatOne", *(f"Player {i}" for i in range(2, n + 1))]

    def check_invites():
        for seat in [*range(1, n + 1), "watch"]:
            raw = (room / f"{seat}.json").read_text()
            assert json.loads(raw)["nicknames"] == expected_names
            assert "PrivateKart" not in raw and profile.name not in raw

    check_invites()
    initial = json.loads((room / "1.json").read_text())

    def reject(name, **changes):
        file = root / f"{name}.json"
        file.write_text(json.dumps(dict(initial, **changes)))
        assert client(1, name, file).wait(15) != 0

    if n == 2 and not stock:
        reject("wrong", token=[0] * 32)
        reject("cross", seat=2)
        reject("old", race=initial["race"] ^ 1)
        assert client(1, "pin", cert="0" * 64).wait(15) != 0
        assert client(1, "track", course="village_R02").wait(15) != 0
        assert "incompatible track" in (root / "track").read_text()
        for name in ("wrong", "cross", "old"):
            assert "Invalid invitation or agreement" in (root / name).read_text()
        if extended:
            # Same track, kart and seed. A rider disagreement still prevents admission.
            rules.write_text(json.dumps(dict(config, rider={"kart": "dragonSaberX"})))
            assert client(1, "rider").wait(15) != 0
            rider_log = (root / "rider").read_text()
            expected = 'Error: "Room rejected: Incompatible rules.items.digest"'
            assert expected in rider_log.splitlines(), rider_log
            rules.write_text(json.dumps(config))
    clients = {i: client(i) for i in range(1, n + 1)}
    wait_line("server", "start")
    if mode:
        clients["watch"] = client("watch")
        wait_line("watch", "baseline=")
    else:
        reject("reuse")
        if n == 2 or extended:
            if extended:
                time.sleep(5)
            viewer = client("watch")
            wait_line("watch", "baseline=")
            viewer.kill()
            viewer.wait()
            clients["watch-again"] = client("watch", "watch-again")
            wait_line("watch-again", "baseline=")
        time.sleep(7)
        clients[1].kill()
        clients[1].wait()
        (root / "1").rename(root / "killed")
        before = json.loads((room / "1.json").read_text())
        clients[1] = client(1)
        if "--slow-rejoin" in sys.argv:
            # Stall an actual client during reload with the race still advancing.
            wait_line("1", "Reconnect preparation acknowledged", interval=0.001)
            clients[1].send_signal(signal.SIGSTOP)
            time.sleep(5.2)
            assert before == json.loads((room / "1.json").read_text())
            clients[1].send_signal(signal.SIGCONT)
        wait_line("1", "baseline=")
        assert before["token"] != json.loads((room / "1.json").read_text())["token"]
        reject("reconnect-reuse", **before)
        assert "Reconnect preparation acknowledged" not in (root / "reconnect-reuse").read_text()
    if n == 8 and "--dnf" in sys.argv:
        slow = clients.pop(8)
        slow.send_signal(signal.SIGSTOP)
        time.sleep(6)
        slow.kill()
        slow.wait()
        current = (room / "8.json").read_bytes()
        assert client(8, "expired").wait(15) != 0
        assert "Driver marked DNF" in (root / "expired").read_text()
        assert "Reconnect preparation acknowledged" not in (root / "expired").read_text()
        assert (room / "8.json").read_bytes() == current
    assert server.wait(210) == 0
    result = wait_line("server", "result=")
    assert [line for line in (root / "server").read_text().splitlines() if line.startswith("result=")] == [result]
    finish = json.loads(result[7:])
    ranked = finish["ranked"]
    assert sorted([e["slot"] + 1 for e in ranked] + finish["dnf"]) == list(range(1, n + 1))
    if extended and n >= 4 and "--dnf" not in sys.argv and finish["dnf"]:
        # Contact can leave a bot behind the pack. Only accept a finish
        # deadline with live input, never a disconnect or missing result.
        assert finish["steps"] == ranked[0]["step"] + 601
    else:
        assert finish["dnf"] == ([8] if 8 not in clients and n == 8 else [])
    for i, child in clients.items():
        assert child.wait(10) == 0
        lines = (root / str(i)).read_text().splitlines()
        assert [line for line in lines if line.startswith("result=")] == [result]
    if n == 2 or extended:
        watched = (root / ("watch" if mode else "watch-again")).read_text().splitlines()
        assert any(line.startswith("snapshot=") for line in watched)
        assert any(line.startswith("gate=") for line in watched)

    check_invites()
    replay = room / "race.okr"
    for path in (replay, room / "results.wal"):
        payload = path.read_bytes()
        assert all(token not in payload for token in (b"PrivateKart", b"SeatOne", profile.name.encode()))
    verify = [bins / "direct-server", "--verify"]
    assert (
        subprocess.check_output([*verify, replay, data], text=True).strip()
        == f"race={initial['race']} {result}"
    )
    if "--slow-rejoin" in sys.argv:
        import hashlib

        record = json.loads(replay.read_bytes().split(b"\n", 1)[1])
        protected = [row for row in record["steps"] if row.get("reloading", 0) & 1]
        assert protected and all(row["inputs"][0] == "Neutral" for row in protected)
        print("protected steps", len(protected))
        del protected[0]["reloading"]
        body = json.dumps(record, separators=(",", ":")).encode()
        damaged = root / "missing-grant.okr"
        damaged.write_bytes(hashlib.sha256(body).hexdigest().encode() + b"\n" + body)
        rejected = subprocess.run([*verify, damaged, data], check=False, capture_output=True)
        assert rejected.returncode and b"replay divergence" in rejected.stderr
    if n == 2:
        import hashlib

        damaged = root / "damaged.okr"
        raw = replay.read_bytes()
        damaged.write_bytes(raw[:-1])
        assert (
            subprocess.run([*verify, damaged, data], check=False, capture_output=True).returncode
            != 0
        )
        for field, reason in [
            ("agreement", b"incompatible vehicle"),
            ("rules", b"rules.laps"),
            ("steps", b"divergence at step 0"),
        ]:
            record = json.loads(raw.split(b"\n", 1)[1])
            if field == "agreement":
                record["agreement"]["vehicle"][0] ^= 1
            elif field == "rules":
                agreement = record["agreement"]
                agreement["rules"]["laps"] += 1
                encoded = json.dumps(agreement["rules"], ensure_ascii=False, separators=(",", ":")).encode()
                agreement["rules_digest"] = list(hashlib.sha256(b"openkart.match/1\0" + encoded).digest())
            else:
                record["steps"][0]["digest"] = "wrong"
            body = json.dumps(record, separators=(",", ":")).encode()
            damaged.write_bytes(hashlib.sha256(body).hexdigest().encode() + b"\n" + body)
            rejected = subprocess.run([*verify, damaged, data], check=False, capture_output=True)
            assert rejected.returncode and reason in rejected.stderr, rejected.stderr
    journal = room / "results.wal"
    pending = root / "pending.wal"
    pending.write_bytes(journal.read_bytes().splitlines(keepends=True)[0])
    for path in (journal, pending):
        recovered = subprocess.check_output([bins / "direct-server", "--recover", path], text=True)
        assert recovered.strip() == f"race={initial['race']} {result}"
    assert pending.read_bytes() == journal.read_bytes()
    if stock:
        recorded = json.loads(replay.read_bytes().split(b"\n", 1)[1])
        assert recorded["agreement"]["rules"]["mode"] == mode
        assert len(ranked) == 2 and bool(finish.get("teams")) == ("teams" in config)
        print(pack, mode, "race", initial["race"], result, "OKR and WAL verified")
    if extended:
        print("race", initial["race"], result)
        teams = config.get("teams")
        assert ranked and [e["rank"] for e in ranked] == list(range(1, len(ranked) + 1))
        if teams:
            scores = {team: 0 for team in teams}
            best = {team: None for team in teams}
            for event in ranked:
                team = teams[event["slot"]]
                scores[team] += [10, 8, 6, 5, 4, 3, 2, 1][event["rank"] - 1]
                best[team] = best[team] or event["rank"]
            assert {t["team_id"]: (t["points"], t["best_rank"]) for t in finish["teams"]} == {
                team: (scores[team], best[team]) for team in teams
            }
            winner = teams[ranked[0]["slot"]]
            if "items" not in config and scores[1] != scores[2]:
                winner = max(scores, key=scores.get)
            assert finish["winning_team"] == winner == finish["teams"][0]["team_id"]
        else:
            assert not finish.get("teams") and finish.get("winning_team") is None

        def snapshots(name):
            lines = (root / name).read_text().splitlines()
            frames = {}
            for line in lines:
                if line.startswith("snapshot="):
                    step, race, rest = line.split(" ", 2)
                    assert race == f"race={initial['race']}"
                    frames[int(step[9:])] = rest
            return frames

        live = snapshots("2")
        if finish["dnf"] and "--dnf" not in sys.argv:
            cars = live[finish["steps"]].split(" world=")[0]
            ack = re.findall(r"\], (\d+), (?:true|false)\)", cars)
            assert len(ack) == n
            assert all(int(ack[i - 1]) >= finish["steps"] - 4 for i in finish["dnf"])
        for name in map(str, clients):
            frames = snapshots(name)
            # Connection-specific first step may fall between periodic frames.
            common = live.keys() & frames.keys()
            assert len(common) > 20 and finish["steps"] in common
            if name in ("watch", "watch-again"):
                # No input acknowledgements on spectator links. Every other field must match.
                for i in common:
                    cars, world = live[i].split(" world=")
                    public, count = re.subn(r"\], \d+, (true|false)\)", r"], 0, \1)", cars)
                    assert count == n and frames[i] == f"{public} world={world}"
            else:
                assert all(live[i] == frames[i] for i in common)
        worlds = [json.loads(frame.split(" world=")[1]) for frame in live.values()]
        for world in worlds:
            assert world["teams"] == teams
            assert (world["items"] is not None) == ("items" in config)
            assert ("team_nitro_pools" in world) == (mode == "speed-team")
        events = [
            json.loads(line[6:])
            for line in (root / "2").read_text().splitlines()
            if line.startswith("event=")
        ]
        ids = [next(iter(e.values()))["id"] for e in events]
        assert ids == sorted(set(ids))
        assert any("Contact" in e for e in events)
        items = [e["Item"] for e in events if "Item" in e]
        if mode:
            print("contacts", len(events) - len(items), "items", items)
        if "items" not in config:
            assert not items
        else:
            assert [i["outcome"] for i in items[:3]] == [{"Pickup": 0}, "Cast", "Hit"]
            assert items[2]["cast"] == items[1]["id"]
            assert items[0]["item"] == ("WaterFly" if n >= 4 else "Scanning")
            views = [w["items"]["view"] for w in worlds]
            if n >= 4:
                assert any(w["items"]["flights"] for w in worlds)
                # The half-second history overlaps several snapshots. Check
                # distinct cues and allow one 16 ms tick at the warning boundary.
                cues = {
                    cue["serial"]: cue
                    for view in views
                    for cue in view["cues"]
                    if cue["item"] == "WaterFly" and cue["target"] == items[1]["target"]
                }
                launch, warning, hit = [cues[key] for key in sorted(cues)]
                assert [c["phase"] for c in (launch, warning, hit)] == ["use", "warn", "hit"]
                assert 984 <= hit["time"] - warning["time"] <= 1000
                # A reliable baseline repeats the same throw until it ages out.
                # Sounds and hits alone do not prove the driver request arrived.
                serials = set()
                for view in views:
                    throws = [
                        action for action in view["driver_actions"]
                        if action["item"] == "WaterFly" and action["time"] == launch["time"]
                    ]
                    assert len(throws) == int(0 <= view["now"] - launch["time"] <= 250)
                    for action in throws:
                        assert action["slot"] == items[1]["owner"]
                        assert action["request"] == "Throw"
                        serials.add(action["serial"])
                assert len(serials) == 1
                if mode:
                    owner, target = items[1]["owner"], items[1]["target"]
                    assert owner != target and (not teams or teams[owner] != teams[target])
                    assert launch["cast"] == items[1]["id"]
                    assert any(
                        w["items"]["cars"][target]["hit_until"] > step
                        for step, w in zip(live, worlds)
                    )
                    assert worlds[-1]["items"]["cars"][target]["hit_until"] <= finish["steps"]
            else:
                # A scan applies immediately to its owner, without a projectile.
                assert not any(w["items"]["flights"] for w in worlds)
                owner = items[1]["owner"]
                starts = {
                    cue["time"]
                    for view in views
                    for cue in view["cues"]
                    if cue["item"] == "Scanning" and cue["phase"] == "use"
                    and cue["cast"] == items[1]["id"] and cue["owner"] == owner
                }
                assert len(starts) == 1, starts
                start = starts.pop()
                end = start + 8000
                # Check each received snapshot against the cast clock. Require
                # samples near both edges even if a periodic snapshot is lost.
                times = [view["now"] for view in views]
                assert any(start <= t < start + 96 for t in times)
                assert any(end - 96 <= t < end for t in times)
                assert any(end <= t < end + 96 for t in times)
                for view in views:
                    now = view["now"]
                    active = start <= now < end
                    assert view["scan_mask"] == (1 << owner if active else 0), now
                    assert len(view["scanned"]) == (n if active else 0), now
        if not mode:
            corrupt = root / "corrupt.wal"
            bad = re.sub(rb'"points":\d+', b'"points":99', journal.read_bytes(), count=1)
            assert bad != journal.read_bytes()
            corrupt.write_bytes(bad)
            assert (
                subprocess.run(
                    [bins / "direct-server", "--recover", corrupt], check=False, capture_output=True
                ).returncode
                != 0
            )
            assert corrupt.read_bytes() == bad
            stats = re.findall(
                r"seat=(\d+) tx_B_pkt=(\d+)/\d+ rx_B_pkt=(\d+)/", (root / "server").read_text()
            )
            seconds = finish["steps"] * 0.016
            for seat in [*range(n + 1), "total"]:
                rows = [row[1:] for row in stats if seat == "total" or int(row[0]) == seat]
                assert len(rows) == (n + 3 if seat == "total" else 1 + (seat in (0, 1)))
                print(seat, "tx/rx B/s", [round(sum(map(int, col)) / seconds) for col in zip(*rows)])
    timing = wait_line("server", "host_us=")
    print(timing, wait_line("server", "queue_p50_p95_max=") if extended else "")
    if "--check-deadlines" in sys.argv and "deadlines_met=true" not in timing.split():
        raise RuntimeError(f"Room missed its step budget over {finish['steps']} steps")
    print("PASS", root)
finally:
    for child in children:
        if child.poll() is None:
            child.kill()
        child.wait()
    # Keep diagnostics and the replay, but no live or copied bearer invites.
    for path in [
        *room.glob("*.json"),
        *room.glob("*.tmp"),
        *(root / f"{name}.json" for name in ("wrong", "cross", "old", "reuse", "reconnect-reuse")),
    ]:
        path.unlink(missing_ok=True)

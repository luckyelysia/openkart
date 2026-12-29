"""Linux P3563 CN desktop regression. Requires Xvfb, xwininfo, XTest and a Vulkan driver."""
import argparse
import ctypes as c
import json
import os
from pathlib import Path
import re
import signal
import subprocess as sp
import tempfile
import time


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def wait_for(probe, process, description):
    deadline = time.monotonic() + 180
    while process.poll() is None and time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(0.1)
    raise RuntimeError(f"Missing {description}, process status {process.poll()}")


def exercise(binary, data, root, env, server):
    # Never send input to the user's display. This server is owned by this test.
    x = c.CDLL("libX11.so.6")
    xt = c.CDLL("libXtst.so.6")
    x.XOpenDisplay.restype = c.c_void_p
    display = c.c_void_p(x.XOpenDisplay(env["DISPLAY"].encode()))
    require(display, "Cannot open private display")
    up = x.XKeysymToKeycode(display, x.XStringToKeysym(b"Up"))
    require(up, "Missing Up key")

    def window():
        require(server.poll() is None, "Private X server exited")
        tree = sp.check_output(["xwininfo", "-root", "-tree"], env=env, text=True)
        return re.search(r'\b(0x[0-9a-f]+) "OpenKart ', tree)

    out, log = root / "out", root / "log"
    client = ["--client", str(data)]
    cmd = [binary, "run", *client, "--story", "play", "--width", "640",
           "--height", "480", "--windowed"]
    with out.open("wb") as stdout, log.open("wb") as stderr:
        menu = sp.Popen(cmd, stdin=sp.PIPE, stdout=stdout, stderr=stderr, env=env,
                        text=True, start_new_session=True)

    def send(keys):
        menu.stdin.write(keys + "\n")
        menu.stdin.flush()

    def refreshed(marker, prompt):
        text = log.read_text(errors="replace")
        tail = text.rpartition(marker)[2]
        return marker in text and "progress --story-only" in tail and prompt in tail and tail

    mission = "chapter_NewChina:17"
    expected = {"last": mission, "passed": [mission]}

    def verify(index, reason, won):
        reports = [json.loads(line) for line in out.read_text().splitlines()]
        require(len(reports) == index, f"Expected {index} completed children")
        row = reports[-1]
        require((row["host"], row["inputSource"], row["outcome"]) ==
                ("desktop", "local", "finished"), "Missing desktop receipt")
        story = row["story"]
        require((story["mission"], story["reason"], story["passed"]) ==
                (mission, reason, won), f"Unexpected race outcome {story}")
        print(index, mission, reason, story["finish_ms"], flush=True)
        saved = json.loads(sp.check_output(
            [binary, "progress", "--story-only", "--json", *client], env=env))
        require(saved == expected, f"Incorrect progress after {reason}: {saved}")
        files = list((root / ".openkart" / "progress").glob("*/story-v1.json"))
        require(len(files) == 1 and json.loads(files[0].read_text()) == expected,
                "Incorrect story save on disk")

    try:
        send("chapter_NewChina\nn\n17")
        win = wait_for(window, menu, "race window")
        x.XSetInputFocus(display, c.c_ulong(int(win[1], 16)), 1, 0)
        xt.XTestFakeKeyEvent(display, up, 1, 0)
        x.XSync(display, 0)
        refreshed_page = wait_for(lambda: refreshed("Passed ·", "Select step ID"),
                                  menu, "automatic refresh after victory")
        xt.XTestFakeKeyEvent(display, up, 0, 0)
        x.XSync(display, 0)
        verify(1, "overtook", True)
        require(re.search(r"^17\s.*passed\]", refreshed_page, re.M), "Missing pass badge")
        send("b\nr")
        retry = wait_for(lambda: refreshed("Failed ·", "Select chapter ID"),
                         menu, "return from replay")
        verify(2, "lostContact", False)
        require("resume " + mission in retry, "Missing resume entry")
        send("q")
        require(menu.wait(timeout=20) == 0, "Story browser failed to exit")
    finally:
        if menu.poll() is None:
            os.killpg(menu.pid, signal.SIGTERM)
            menu.wait(timeout=15)
        x.XCloseDisplay(display)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("data", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = dict(os.environ, HOME=tmp, USERPROFILE=tmp, XDG_RUNTIME_DIR=tmp,
                   OPENKART_GHOST_DIR=str(root / "ghost"))
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "OPENKART_CONFIG"):
            env.pop(name, None)
        with sp.Popen(["Xvfb", "-displayfd", "1", "-screen", "0", "1024x768x24",
                       "-nolisten", "tcp", "-noreset"], stdout=sp.PIPE, env=env) as server:
            try:
                number = server.stdout.readline().strip()
                require(number.isdigit(), "Xvfb failed to allocate a display")
                env["DISPLAY"] = ":" + number.decode()
                exercise(args.binary.resolve(), args.data.resolve(), root, env, server)
            finally:
                server.terminate()


if __name__ == "__main__":
    main()

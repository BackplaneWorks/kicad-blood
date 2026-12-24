#!/usr/bin/env python3
"""Exercise review IPC with the actual GPUI editor on an isolated Linux display.

python3 scripts/review-shots.py board.kicad_pcb target/review --request focus.json
For the three reference boards the request is optional. Use --baseline to
capture a camera pan without focus. Requires Xvfb, i3, ImageMagick and a
built editor (KICAD_BLOOD, default target/release/kicad-blood).
"""
import argparse
import base64
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import socket
import statistics
import struct
import subprocess
import tempfile
import time

CASES = {
    "usb-test-board": ("U7", ["/CTRL_D-", "/CTRL_D+"], "Check USB pair spacing"),
    "fm1_main": ("U301", ["/I2S.MCLK", "/I2S.BCLK"], "Check audio clock routing"),
    "quad_power_profiler": ("U804", ["/Acquisition/CH4_R2_N", "/Acquisition/CH4_R3_N"],
                            "Review channel 4 range control"),
}


def request(args):
    if args.request:
        return json.loads(args.request.read_text())
    ref, nets, label = CASES[args.board.stem.lower()]
    return dict(nets=nets, refs=[ref], callouts=[dict(ref=ref, label=label)],
                dim_others=0.18, zoom=True, margin_mm=4)


@contextmanager
def process(command, env, log, **kw):
    p = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT, **kw)
    try:
        yield p
    finally:
        p.terminate()
        try:
            p.wait(timeout=4)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


@contextmanager
def desktop(root, log, theme):
    xvfb = os.getenv("XVFB") or shutil.which("Xvfb") or Path.home() / ".local/xvfb-root/usr/bin/Xvfb"
    env = dict(os.environ, HOME=str(root), XDG_RUNTIME_DIR=str(root),
               XDG_CACHE_HOME=str(root / "cache"), XDG_CONFIG_HOME=str(root / "config"),
               XDG_DATA_HOME=str(root / "data"), KICAD_BLOOD_THEME=theme,
               PYTHONDONTWRITEBYTECODE="1")
    for key in ("I3SOCK", "DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY", "DISPLAY"):
        env.pop(key, None)
    config = root / "i3.conf"
    config.write_text(f"font pango:monospace 8\ndefault_border none\nipc-socket {root}/i3.sock\n")
    with tempfile.TemporaryFile(dir=root) as fd:
        cmd = [xvfb, "-displayfd", str(fd.fileno()), "-screen", "0",
               os.getenv("SHOT_SIZE", "1600x1000") + "x24", "-nolisten", "tcp",
               "-xkbdir", "/usr/share/X11/xkb"]
        with process(cmd, env, log, pass_fds=(fd.fileno(),)) as server:
            for _ in range(200):
                display = os.pread(fd.fileno(), 32, 0).strip()
                if display.isdigit():
                    break
                if server.poll() is not None:
                    raise RuntimeError("Xvfb failed, see log")
                time.sleep(0.05)
            else:
                raise TimeoutError("display")
            env["DISPLAY"] = ":" + display.decode()
            with process(["i3", "-c", config], env, log) as wm:
                for _ in range(200):
                    if (root / "i3.sock").exists():
                        yield env
                        return
                    if wm.poll() is not None:
                        break
                    time.sleep(0.05)
                raise RuntimeError("i3 did not start")


def call(path, cmd, **params):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(45)
        sock.connect(str(path))
        req = dict(id=1, actor="agent:review-qa", cmd=cmd, params=params)
        sock.sendall(json.dumps(req).encode() + b"\n")
        with sock.makefile("rb") as stream:
            response = json.loads(stream.readline())
    if not response["ok"]:
        raise RuntimeError(response["error"])
    return response["result"]


def capture(args, env, path, editor):
    def frame():
        return call(path, "GetReviewFocus", frame_stats_only=True)

    def shot(name, after=0):
        deadline = time.monotonic() + 20
        while True:
            stats = frame()
            if stats["presented"] > after and stats["complete"]:
                break
            if time.monotonic() > deadline:
                raise TimeoutError(f"{name}: no complete frame after {after}: {stats}")
            time.sleep(0.025)
        time.sleep(0.08)
        subprocess.run(["import", "-window", "root", args.out / (name + ".png")],
                       check=True, env=env, timeout=15)

    for _ in range(300):
        if editor.poll() is not None:
            raise RuntimeError("editor exited, see log")
        try:
            call(path, "camera.get")
            break
        except (FileNotFoundError, ConnectionRefusedError, RuntimeError):
            time.sleep(0.05)
    else:
        raise TimeoutError("board did not open")
    shot("before")
    if not args.baseline:
        focus = request(args)
        doc = "sch" if args.board.suffix == ".kicad_sch" else "pcb"
        initial = call(path, "GetReviewFocus", doc_id=doc)
        before = frame()["presented"]
        result = call(path, "SetReviewFocus", doc_id=doc, spec=focus)
        state = call(path, "GetReviewFocus", doc_id=doc)
        if state["spec"] != focus or state["revision"] <= initial["revision"]:
            raise RuntimeError(f"focus readback mismatch: {state}")
        if result.get("missing"):
            raise RuntimeError(f"unresolved review targets: {result['missing']}")
        (args.out / "resolved.json").write_text(json.dumps(result, indent=2))
        shot("live", before)
        snap = call(path, "RenderReviewView", doc_id=doc, spec=focus, width=1600, height=1000)
        if not state["active"] or not snap["active"]:
            raise RuntimeError("focus missing from live view or snapshot")
        for key in ("nets", "refs", "bounds_mm", "callouts", "missing"):
            if state[key] != snap[key]:
                raise RuntimeError(f"live and snapshot {key} differ: {state[key]} vs {snap[key]}")
        if not args.request:
            colors = {net["color"] for net in snap["nets"]}
            if len(colors) != len(focus["nets"]) or set(snap["refs"]) != set(focus["refs"]):
                raise RuntimeError("missing reference or distinct net colors")
            if [c["label"] for c in snap["callouts"]] != [c["label"] for c in focus["callouts"]]:
                raise RuntimeError("callout text changed")
        png = base64.b64decode(snap["png_base64"], validate=True)
        if not png.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ValueError("expected PNG")
        if struct.unpack(">II", png[16:24]) != (1600, 1000):
            raise ValueError("wrong snapshot dimensions")
        (args.out / "snapshot.png").write_bytes(png)

    camera = call(path, "camera.get")
    x, y = camera["center_mm"]
    scale = camera["px_per_mm"]
    samples = {}
    for step in range(80):
        call(path, "camera.set", center_mm=[x + step * 2 / scale, y], px_per_mm=scale)
        time.sleep(0.008)
        f = frame()
        if f["complete"] and f["interval_ms"]:
            samples[f["presented"]] = f
    call(path, "camera.set", **camera)
    frames = list(samples.values())[2:]
    if len(frames) < 3:
        raise RuntimeError("too few complete frames to measure pan")
    (args.out / "frames.json").write_text(json.dumps(frames, indent=2))
    print(args.board.name, "sampled frames", len(frames), "sampled fps", round(1000 / statistics.mean(
        f["interval_ms"] for f in frames), 1), "median CPU paint (ms)",
        round(statistics.median(f["paint_ms"] for f in frames), 2))
    if not args.baseline:
        before = frame()["presented"]
        call(path, "ClearReviewFocus", doc_id=doc)
        cleared = call(path, "GetReviewFocus", doc_id=doc)
        if cleared["active"] or cleared["spec"] is not None or cleared["revision"] <= state["revision"]:
            raise RuntimeError(f"focus still active: {cleared}")
        if cleared["seq"] != initial["seq"]:
            raise RuntimeError("review changed the document sequence")
        shot("cleared", before)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--request", type=Path)
    parser.add_argument("--theme", choices=["light", "dark", "kicad-dark"], default="dark")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    app = os.getenv("KICAD_BLOOD", Path(__file__).resolve().parents[1] / "target/release/kicad-blood")
    with tempfile.TemporaryDirectory(prefix="review-") as tmp, (args.out / "editor.log").open("w+b") as log:
        root = Path(tmp)
        path = root / "ipc.sock"
        with desktop(root, log, args.theme) as env:
            cmd = [app, "--ipc", path, "--timings", args.board.resolve(strict=True)]
            with process(cmd, env, log) as editor:
                capture(args, env, path, editor)


if __name__ == "__main__":
    main()

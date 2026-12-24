#!/usr/bin/env -S uv run -q --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["numpy", "pillow"]
# ///
"""Plays games with the same buttons in one of our emulators and in another one,
and says how alike they are. See README.md beside this file."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import zipfile
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).parent
ENDS = {"snes": (".sfc", ".smc"), "nes": (".nes",)}
B, Y, SELECT, START, UP, DOWN, LEFT, RIGHT, A, X, L, R = (1 << i for i in range(12))
# Y and X are not on a controller of the NES, and some cores fire quickly with them.
NOT_THERE = {"snes": 0, "nes": Y | X}
SMALL = 32 * 28 * 3


def buttons(frames):
    """Through titles and menus first, and then some of everything."""
    plan = [(t, t + 8, START) for t in range(180, 1500, 120)]
    for t in range(240, 1500, 240):
        plan += [(t, t + 8, A), (t + 120, t + 128, B)]
    for n, t in enumerate(range(1500, frames, 600)):
        steps = [(0, 300, RIGHT), (60, 90, B), (130, 160, A), (200, 240, B), (250, 262, Y),
                 (280, 290, X), (310, 350, LEFT), (360, 390, UP), (400, 430, DOWN), (440, 450, A),
                 (460, 470, L), (480, 490, R), (500, 590, RIGHT), (530, 560, B)]
        if n % 2:
            steps.append((594, 599, START))
        plan += [(t + a, t + b, k) for a, b, k in steps]
    return plan


def games(o, words):
    ends = (*ENDS[o.system], ".zip")
    found = [p for p in o.roms.rglob("*") if p.suffix.lower() in ends and not p.name.startswith(".")]
    wanted = [p for p in found if not words or any(w.lower() in p.stem.lower() for w in words)]
    return sorted(wanted, key=lambda p: p.stem.lower())


def unpacked(path, ends, to):
    data, end = path.read_bytes(), path.suffix.lower()
    if end == ".zip":
        with zipfile.ZipFile(path) as z:
            name = next(n for n in z.namelist() if n.lower().endswith(ends))
            data, end = z.read(name), Path(name).suffix.lower()
    file = to / f"game{end}"
    file.write_bytes(data)
    return file


def play(o, path, who, later=0, pictures=()):
    """Small pictures, how loud each frame is, and the asked-for pictures."""
    box = o.work / "played" / o.system / f"{path.stem}.{o.frames}.z"
    keep = who == "theirs" and not pictures
    if keep and box.exists():
        data = zlib.decompress(box.read_bytes())
    else:
        with tempfile.TemporaryDirectory(dir=o.work) as d:
            d = Path(d)
            plan = [(a + later, b + later, k & ~NOT_THERE[o.system]) for a, b, k in buttons(o.frames)]
            (d / "plan").write_text("".join(f"{a} {b} {k}\n" for a, b, k in plan if k))
            for extra in o.system_files:
                shutil.copy(extra, d)
            last = max(pictures) + 1 if pictures else o.frames
            command = [o.mine, "film"] if who == "mine" else [o.work / "player", o.core]
            command += [unpacked(path, ENDS[o.system], d), d / "x", last, d / "plan"]
            if pictures:
                command.append(",".join(map(str, pictures)))
            done = subprocess.run(["nice", *map(str, command)], capture_output=True, text=True,
                                  timeout=600, env=dict(os.environ, REFDIR=str(d)))
            if done.returncode:
                raise RuntimeError(f"{who}: {(done.stderr + done.stdout).strip()[-200:]}")
            data = (d / "x.thumbs").read_bytes() + (d / "x.loud").read_bytes()
            shown = [Image.open(d / f"x-{n}.ppm").convert("RGB") for n in pictures]
        if pictures:
            return shown
        if keep:
            box.parent.mkdir(parents=True, exist_ok=True)
            box.write_bytes(zlib.compress(data))
    n = len(data) // (SMALL + 4)
    small = np.frombuffer(data[: n * SMALL], np.uint8).reshape(-1, 28, 32, 3).astype(np.float32)
    return small, np.frombuffer(data[n * SMALL :], np.float32)


def near(a, b):
    """For every tenth picture of a: how far the most similar one of b at that time is."""
    a, b = (v.reshape(len(v), -1) for v in (a, b))
    return np.array([np.abs(b[max(0, i - 75) : i + 75 : 3] - a[i]).mean(1).min()
                     for i in range(30, len(a), 10)])


def compare(o, path):
    best = None
    theirs, heard = play(o, path, "theirs")
    half = lambda v: (v[:, ::2, ::2] + v[:, 1::2, ::2] + v[:, ::2, 1::2] + v[:, 1::2, 1::2]) / 4
    # One menu that opens a moment later sends a game another way: try again
    # with the buttons a little earlier and later.
    for later in (0, -2, 3, -6, 6):
        mine, loud = play(o, path, "mine", later)
        alike = [near(half(mine), half(theirs)) < 7, near(half(theirs), half(mine)) < 7]
        bad = np.convolve(~alike[0], np.ones(12), "valid") >= 11
        result = {
            "game": path.stem,
            "same": round(float(np.mean([v.mean() for v in alike])), 3),
            "playing": round(float(np.mean([v[147:].mean() for v in alike])), 3),
            "differs_from": int(bad.argmax()) * 10 + 30 if bad.any() else None,
            "moves": [round(float(np.abs(np.diff(v[1500:], axis=0)).mean()), 3) for v in (mine, theirs)],
            "loud": [round(float(np.sqrt((v**2).mean())), 4) for v in (loud, heard)],
            "later": later,
        }
        if best is None or result["same"] > best["same"] + 0.02:
            best = result
        if best["same"] >= 0.93:
            break
    return best


def do_all(o):
    done = {json.loads(line)["game"] for line in o.out.open()} if o.out.exists() else set()
    with o.out.open("a") as out, ThreadPoolExecutor(o.jobs) as pool:

        def one(path):
            try:
                result = compare(o, path)
            except Exception as e:
                result = {"game": path.stem, "error": str(e)}
            out.write(json.dumps(result) + "\n")
            out.flush()

        list(pool.map(one, [p for p in games(o, o.words) if p.stem not in done]))
    show(o)


def show(o):
    results = [json.loads(line) for line in o.out.open()]
    played = sorted((r for r in results if "same" in r), key=lambda r: r["same"])
    print(len(results), "games,", sum(r["same"] >= 0.95 for r in played), "with 95 % or more alike")
    for r in results:
        if "error" in r:
            print(f"  {r['game']}: {r['error']}")
    for r in played:
        if r["same"] < 0.95:
            print(f"  {r['same']:.2f} playing {r['playing']:.2f} from {r['differs_from']}"
                  f" moves {r['moves']} loud {r['loud']}  {r['game']}")


def sheet(o):
    """Ours over theirs, at the frames of WORD@FRAME,FRAME."""
    rows = []
    for word in o.words:
        name, _, frames = word.partition("@")
        path, frames = games(o, [name])[0], [int(f) for f in frames.split(",")]
        rows += [(f"{who} {path.stem[:20]}", frames, play(o, path, who, 0, frames)) for who in ("mine", "theirs")]
    all_ = Image.new("RGB", (max(len(f) for _, f, _ in rows) * 194, len(rows) * 170), (60, 0, 0))
    draw = ImageDraw.Draw(all_)
    for y, (name, frames, pictures) in enumerate(rows):
        for x, (frame, picture) in enumerate(zip(frames, pictures)):
            all_.paste(picture.resize((192, 168)), (x * 194, y * 170))
            draw.text((x * 194 + 2, y * 170 + 1), f"{frame} {name if x == 0 else ''}", fill=(255, 255, 0))
    all_.save(o.out)
    print(o.out)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("what", choices=["all", "show", "sheet"])
    p.add_argument("system", choices=ENDS)
    p.add_argument("out", type=Path, help="results (.jsonl), or a picture for sheet")
    p.add_argument("words", nargs="*", help="only games with one of these in the name")
    p.add_argument("--mine", type=Path, help="our emulator, built with --release")
    p.add_argument("--core", type=Path, help="the other one, as a libretro core")
    p.add_argument("--headers", type=Path, help="the folder with libretro.h, which each core has")
    p.add_argument("--roms", type=Path, help="the folder with your games")
    p.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()) / "rex-compare")
    p.add_argument("--system-files", type=Path, nargs="*", default=[], help="files that the core wants")
    p.add_argument("--frames", type=int, default=3300)
    p.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 4) // 2))
    o = p.parse_args()
    if o.what == "show":
        return show(o)
    if not (o.mine and o.core and o.headers and o.roms):
        p.error("--mine, --core, --headers and --roms are needed")
    o.work.mkdir(parents=True, exist_ok=True)
    subprocess.run(["cc", "-O2", "-I", o.headers, "-o", o.work / "player", HERE / "player.c", "-lm"], check=True)
    do_all(o) if o.what == "all" else sheet(o)


main()

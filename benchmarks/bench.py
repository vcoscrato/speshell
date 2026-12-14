"""Compare two real shells, one fresh Sway session per implementation."""

import json
import os
import re
import subprocess as sp
import sys
import time
from collections import Counter
from datetime import date
from pathlib import Path
from statistics import median

ARCHIVE = "042a13f713fd4782c49f66def78a720ca4a83c92"  # quickshell branch
SCENES = ("Idle", "Clock", "Launcher")


def usage(pid):
    """Process tree CPU ticks (including reaped children) and PSS in KiB."""
    root = Path("/proc") / str(pid)
    stat = (root / "stat").read_text().rsplit(")", 1)[1].split()
    ticks = sum(map(int, stat[11:15]))
    pss = next(
        int(line.split()[1]) for line in (root / "smaps_rollup").read_text().splitlines() if line.startswith("Pss:")
    )
    for children in root.glob("task/*/children"):
        try:
            for child in children.read_text().split():
                cpu, memory = usage(child)
                ticks += cpu
                pss += memory
        except (FileNotFoundError, ProcessLookupError):
            pass  # a short-lived helper exited
    return ticks, pss


def sample(pid, trace):
    trace.seek(0, os.SEEK_END)
    ticks, _ = usage(pid)
    start = time.monotonic()
    time.sleep(8)
    elapsed = time.monotonic() - start
    end, memory = usage(pid)
    # Sway logs client submissions. Count the busiest surface, so a bar redraw
    # during an animation doesn't get counted as another animation frame.
    buffers = Counter(re.findall(rb"wl_surface#(\d+)\.attach\(wl_buffer#", trace.read()))
    cpu = (end - ticks) * 100 / os.sysconf("SC_CLK_TCK") / elapsed
    return memory / 1024, cpu, max(buffers.values(), default=0) / elapsed


def measure(legacy):
    if not Path("/.dockerenv").exists() or not Path("/out/sway.log").is_file():
        sys.exit("Run through just bench")
    if legacy:
        sp.run(["tar", "xf", "-"], check=True)
        sp.run(["just", "shaders"], check=True, stdout=sp.DEVNULL)
        command = ["quickshell", "-p", "/shell"]
        ipc = ["quickshell", "ipc", "-p", "/shell", "call", "--"]
    else:
        command = ["speshell"]
        ipc = ["speshell", "msg"]

    def call(*args):
        response = sp.check_output([*ipc, *args], text=True, timeout=5, stderr=sp.DEVNULL).strip()
        if response.startswith("error:"):
            sys.exit(response)
        return response

    config = Path("/root/.config/speshell/config.ini")
    config.parent.mkdir(parents=True, exist_ok=True)
    config.write_text("[Power]\nmode = balanced\nsaverOnBattery = false\n")
    results = {}
    with Path("/out/sway.log").open("rb") as trace, Path("/out/shell.log").open("w") as log:
        proc = sp.Popen(command, stdout=log, stderr=log)
        time.sleep(5)
        if proc.poll() is not None or call("theme", "get") != "cosmos":
            sys.exit("Could not start Cosmos")
        latency = []
        for _ in range(30):
            start = time.monotonic()
            if "clock\t" not in call("panel", "list"):
                sys.exit("Clock panel unavailable")
            latency.append(1000 * (time.monotonic() - start))
        results["Panel list (ms)"] = round(median(latency[5:]), 2)
        for scene in SCENES:
            print(f"{command[0]} · {scene}", file=sys.stderr, flush=True)
            if scene == "Clock":
                call("panel", "open", "clock")
            elif scene == "Launcher":
                call("panel", "close")
                time.sleep(1)
                call("launcher", "open")
            time.sleep(4)
            samples = [sample(proc.pid, trace) for _ in range(3)]
            memory, cpu, rate = map(median, zip(*samples, strict=True))
            results[f"{scene} PSS (MiB)"] = round(memory, 1)
            results[f"{scene} CPU (%)"] = round(cpu, 1)
            if scene != "Idle":
                if rate < 2:
                    sys.exit(f"No continuous animation for {scene}")
                results[f"{scene} buffers/s"] = round(rate, 1)
        proc.terminate()
        proc.wait(timeout=5)
    versions = sp.check_output(["pacman", "-Q", "quickshell", "qt6-base", "mesa"], text=True).splitlines()
    print(json.dumps([versions, results]))


def compare(binary, machine):
    if machine not in ("", "desktop", "laptop"):
        sys.exit("Use just bench [desktop|laptop]")
    paths = ["Cargo.toml", "Cargo.lock", "build.rs", "src", "shell"]
    revision = sp.check_output(["git", "log", "-1", "--format=%h", "--", *paths], text=True).strip()
    if sp.check_output(["git", "status", "--porcelain", "--", *paths]):
        revision += "-dirty"
    if sp.call(["git", "cat-file", "-e", ARCHIVE]):
        sys.exit("The Quickshell baseline is missing. Use a full clone or fetch the quickshell branch.")
    archive = sp.check_output(["git", "archive", ARCHIVE, "shell", "justfile"])
    image = sp.check_output(["docker", "build", "-q", "--target", "benchmark", "tests"], text=True).strip()
    run = ["docker", "run", "-i", "--rm", "--network=none", "--shm-size=512m", "--tmpfs", "/out"]
    run += ["-v", f"{Path(binary).resolve()}:/usr/local/bin/speshell:ro", "-v", f"{Path.cwd()}/shell:/speshell:ro"]
    run += ["-v", f"{Path(__file__).resolve()}:/bench.py:ro", image, "--bare", "python", "/bench.py"]
    versions, old = json.loads(sp.check_output([*run, "--quickshell"], input=archive))
    _, new = json.loads(sp.check_output([*run, "--native"], input=b""))
    cpu = next(
        line.split(":", 1)[1].strip()
        for line in Path("/proc/cpuinfo").read_text().splitlines()
        if line.startswith("model name")
    )
    rows = [
        " · ".join([cpu, date.today().isoformat(), *versions]),
        "",
        f"| Metric | Quickshell `{ARCHIVE[:7]}` | Rust/Slint `{revision}` |",
        "| --- | ---: | ---: |",
    ]
    rows.extend(f"| {key} | {old[key]} | {new[key]} |" for key in old)
    table = "\n".join(rows)
    print(table)
    if machine:
        path = Path(__file__).with_name("README.md")
        text = path.read_text()
        start, end = f"<!-- bench:{machine} -->", f"<!-- /bench:{machine} -->"
        before, after = text.split(start)
        _, after = after.split(end)
        path.write_text(f"{before}{start}\n{table}\n{end}{after}")


if __name__ == "__main__":
    if sys.argv[1] in ("--native", "--quickshell"):
        measure(sys.argv[1] == "--quickshell")
    else:
        compare(*sys.argv[1:])

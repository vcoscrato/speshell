"""Compare two real shells, one fresh Sway session per implementation."""

import json
import os
import re
import subprocess as sp
import sys
import time
from datetime import date
from pathlib import Path
from shutil import which
from statistics import median

ARCHIVE = "042a13f713fd4782c49f66def78a720ca4a83c92"  # quickshell branch
SCENES = ("Idle", "Clock", "Launcher", "After closing")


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


def battery_watts():
    """The whole machine's draw from its batteries in watts, or None unless one discharges."""
    watts = None
    for supply in Path("/sys/class/power_supply").glob("*"):
        try:
            if (supply / "type").read_text().strip() != "Battery":
                continue
            if (supply / "status").read_text().strip() != "Discharging":
                continue
            if (power := supply / "power_now").is_file():
                draw = int(power.read_text()) / 1e6
            else:
                draw = int((supply / "current_now").read_text()) * int((supply / "voltage_now").read_text()) / 1e12
        except (FileNotFoundError, ValueError):
            continue
        watts = (watts or 0) + draw
    return watts


def measure_scene(pid, trace, surface, battery):
    ticks, _ = usage(pid)
    trace.seek(0, os.SEEK_END)
    start = time.monotonic()
    memory, watts = [], []
    for second in range(1, 25):
        time.sleep(1)
        if battery:
            if (draw := battery_watts()) is None:
                sys.exit("The battery stopped discharging during the run")
            watts.append(draw)
        if second % 8 == 0:
            end, pss = usage(pid)
            memory.append(pss)
    elapsed = time.monotonic() - start
    cpu_seconds = (end - ticks) / os.sysconf("SC_CLK_TCK")
    metrics = {
        "PSS (MiB)": round(median(memory) / 1024, 1),
        "CPU (%)": round(cpu_seconds * 100 / elapsed, 2) if cpu_seconds else "0 ticks",
    }
    if battery:
        metrics["battery draw (W)"] = round(sum(watts) / len(watts), 2)
    if surface:
        submissions = trace.read().count(b"wl_surface#" + surface + b".attach(wl_buffer#")
        # Saver stills the theme's effects, so only maximum must animate.
        if not battery and submissions < elapsed * 2:
            sys.exit("Expected continuous animation on the selected surface")
        metrics["buffers/s"] = round(submissions / elapsed, 1)
        metrics["CPU ms/buffer"] = round(cpu_seconds * 1000 / submissions, 3) if submissions else "–"
    return metrics


def display():
    # Use only the geometry of the focused output. No clients connect to the real desktop.
    if mode := os.getenv("BENCH_MODE"):
        if not re.fullmatch(r"\d+x\d+@\d+(?:\.\d+)?", mode):
            sys.exit("BENCH_MODE must look like 1920x1080@300")
        return mode
    if which("hyprctl") and os.getenv("HYPRLAND_INSTANCE_SIGNATURE"):
        for output in json.loads(sp.check_output(["hyprctl", "-j", "monitors"])):
            if output["focused"]:
                return f"{output['width']}x{output['height']}@{output['refreshRate']:.3f}"
    sys.exit("Set BENCH_MODE to the output resolution and refresh rate, e.g. 1920x1080@300")


def gpu_args():
    nodes = sorted(Path("/dev/dri").glob("renderD*"))
    if chosen := os.getenv("BENCH_GPU"):
        nodes = [n for n in nodes if n == Path(chosen)]
    if len(nodes) > 1:
        nodes = [
            n
            for n in nodes
            if (flag := Path("/sys/class/drm") / n.name / "device/boot_vga").is_file()
            and flag.read_text().strip() == "1"
        ]
    if len(nodes) != 1:
        sys.exit("Select a GPU with BENCH_GPU=/dev/dri/renderD…")
    node = nodes[0]
    args = [f"--device={node}", "-e", f"WLR_RENDER_DRM_DEVICE={node}", "-e", "WLR_RENDERER=gles2"]
    device = (Path("/sys/class/drm") / node.name / "device").resolve()
    if (device / "vendor").read_text().strip() != "0x10de":
        return args  # Mesa is in the image.

    # NVIDIA's userspace libraries must match the host kernel driver.
    info = (Path("/proc/driver/nvidia/gpus") / device.name / "information").read_text()
    minor = re.search(r"Device Minor:\s*(\d+)", info)[1]
    args += [f"--device=/dev/nvidia{minor}", "--device=/dev/nvidiactl", "--device=/dev/nvidia-modeset"]
    vendor = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json"
    args += ["-e", f"__EGL_VENDOR_LIBRARY_FILENAMES={vendor}"]
    version = Path("/sys/module/nvidia/version").read_text().strip()
    libs = ["allocator", "eglcore", "glcore", "glsi", "glvkspirv", "gpucomp", "tls"]
    files = [vendor, "/usr/lib/libEGL_nvidia.so.0", "/usr/lib/gbm/nvidia-drm_gbm.so"]
    files.extend(f"/usr/lib/libnvidia-{lib}.so.{version}" for lib in libs)
    for plugin in ("gbm", "wayland", "wayland2"):
        files.append(f"/usr/lib/libnvidia-egl-{plugin}.so.1")
        files.extend(Path("/usr/share/egl/egl_external_platform.d").glob(f"*_nvidia_{plugin}.json"))
    for file in files:
        if Path(file).is_file():
            args += ["-v", f"{file}:{file}:ro"]
    return args


def measure(legacy):
    if not Path("/.dockerenv").exists() or not Path("/out/sway.log").is_file():
        sys.exit("Run through just bench")
    mode = os.environ["BENCH_MODE"]
    sp.run(["swaymsg", "-q", f"output HEADLESS-1 mode --custom {mode}Hz"], check=True)
    output = json.loads(sp.check_output(["swaymsg", "-t", "get_outputs"]))[0]["current_mode"]
    actual = f"{output['width']}x{output['height']}@{output['refresh'] / 1000:.3f}"
    size, hz = mode.split("@")
    if size != actual.split("@")[0] or abs(output["refresh"] - float(hz) * 1000) > 1.01:
        sys.exit(f"Requested {mode}, Sway selected {actual}")
    if legacy:
        sp.run(["tar", "xf", "-"], check=True)
        sp.run(["just", "shaders"], check=True, stdout=sp.DEVNULL)
        os.environ["QT_LOGGING_RULES"] = "qt.rhi.general=true"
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

    # Without UPower in the container, neither shell knows it runs on battery. The battery run
    # sets saver, the mode saverOnBattery picks there by default.
    battery = os.getenv("BENCH_POWER") == "battery"
    if battery and battery_watts() is None:
        sys.exit("The container cannot read the discharging battery")
    config = Path("/root/.config/speshell/config.ini")
    config.parent.mkdir(parents=True, exist_ok=True)
    config.write_text(f"[Power]\nmode = {'saver' if battery else 'maximum'}\nsaverOnBattery = false\n")
    results = {}
    with Path("/out/sway.log").open("rb") as trace, Path("/out/shell.log").open("w") as log:
        proc = sp.Popen(command, stdout=log, stderr=log)
        time.sleep(5)
        if proc.poll() is not None or call("theme", "get") != "cosmos":
            sys.exit("Could not start Cosmos")
        if legacy:
            renderer = re.search(r"RENDERER: (.+?) VERSION:", Path("/out/shell.log").read_text(errors="replace"))
            if not renderer:
                sys.exit("Quickshell did not report an OpenGL renderer")
            gpu = renderer[1]
        else:
            gpu = call("gl").split(" | ")[0]
        if not gpu or re.search(r"llvmpipe|softpipe|software|need the GL|swrast", gpu, re.I):
            sys.exit(f"Hardware rendering required, got {gpu!r}")
        print(f"{gpu} · {actual} Hz", file=sys.stderr)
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
            elif scene == "After closing":
                call("launcher", "close")
            time.sleep(4)
            surface = None
            if scene in ("Clock", "Launcher"):
                # Quickshell expands the bar for the clock. Native uses a separate panel.
                namespace = "launcher" if scene == "Launcher" else "bar" if legacy else "panel"
                trace.seek(0)
                ids = re.findall(
                    rb'get_layer_surface\([^\n]*?wl_surface#(\d+),[^\n]*"speshell-' + namespace.encode() + rb'"',
                    trace.read(),
                )
                if not ids:
                    sys.exit(f"No {namespace} layer surface")
                surface = ids[-1]
            for key, value in measure_scene(proc.pid, trace, surface, battery).items():
                results[f"{scene} {key}"] = value
        proc.terminate()
        proc.wait(timeout=5)
    packages = ["quickshell", "qt6-base"]
    if "NVIDIA" not in gpu:
        packages.append("mesa")
    versions = sp.check_output(["pacman", "-Q", *packages], text=True).splitlines()
    print(json.dumps([gpu, actual, versions, results]))


def compare(binary, machine):
    if machine not in ("", "desktop", "laptop", "laptop-battery"):
        sys.exit("Use just bench [desktop|laptop|laptop-battery]")
    battery = machine == "laptop-battery"
    if battery and battery_watts() is None:
        sys.exit("Unplug the charger: laptop-battery measures the machine on battery")
    if not battery and battery_watts() is not None:
        sys.exit("Plug in the charger, or use just bench laptop-battery")
    paths = ["Cargo.toml", "Cargo.lock", "build.rs", "src", "shell"]
    revision = sp.check_output(["git", "log", "-1", "--format=%h", "--", *paths], text=True).strip()
    if sp.check_output(["git", "status", "--porcelain", "--", *paths]):
        revision += "-dirty"
    if sp.call(["git", "cat-file", "-e", ARCHIVE]):
        sys.exit("The Quickshell baseline is missing. Use a full clone or fetch the quickshell branch.")
    mode, gpu_options = display(), gpu_args()
    archive = sp.check_output(["git", "archive", ARCHIVE, "shell", "justfile"])
    image = sp.check_output(["docker", "build", "-q", "--target", "benchmark", "tests"], text=True).strip()
    run = ["docker", "run", "-i", "--rm", "--network=none", "--shm-size=512m", "--tmpfs", "/out"]
    run += gpu_options + ["-e", f"BENCH_MODE={mode}", "-e", f"BENCH_POWER={'battery' if battery else 'ac'}"]
    run += ["-v", f"{Path(binary).resolve()}:/usr/local/bin/speshell:ro", "-v", f"{Path.cwd()}/shell:/speshell:ro"]
    run += ["-v", f"{Path(__file__).resolve()}:/bench.py:ro", image, "--bare", "python", "/bench.py"]
    gpu, actual, versions, old = json.loads(sp.check_output([*run, "--quickshell"], input=archive))
    new_gpu, new_mode, _, new = json.loads(sp.check_output([*run, "--native"], input=b""))
    if (gpu, actual) != (new_gpu, new_mode):
        sys.exit(f"Mismatched devices or modes: {gpu} {actual} vs {new_gpu} {new_mode}")
    if "NVIDIA" in gpu:
        versions.append("NVIDIA " + Path("/sys/module/nvidia/version").read_text().strip())
    cpu = next(
        line.split(":", 1)[1].strip()
        for line in Path("/proc/cpuinfo").read_text().splitlines()
        if line.startswith("model name")
    )
    rows = [
        f"{cpu} · {gpu} · {actual} Hz{' · on battery, saver mode' if battery else ''} · {date.today().isoformat()}",
        "",
        " · ".join(versions),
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

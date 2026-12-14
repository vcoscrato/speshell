# Speshell benchmarks

`just bench` compares the local release build with the [Quickshell archive](https://github.com/vcoscrato/speshell/tree/quickshell).
Use `just bench desktop` or `just bench laptop` to replace only that machine’s table,
and `just bench laptop-battery` on battery for the laptop’s saver comparison.
Run from a full clone with Python 3, Docker, GPU access and the [build dependencies](../README.md#development).
Allow about four minutes after building. Plug in the laptop, except for its battery run, and close busy apps.

The test uses the focused Hyprland output’s resolution and refresh rate, at scale 1.
It selects the only GPU or the boot GPU. To choose explicitly, or set a mode outside Hyprland, use
`BENCH_MODE=1920x1080@300 BENCH_GPU=/dev/dri/renderD128 just bench`.
On NVIDIA the container mounts the matching Arch driver libraries read-only.

## Reading the results

Each shell runs Cosmos in **maximum** mode in its own offline, headless Sway session.
The script checks both GL renderers and output modes and rejects software rendering.
The Rust revision identifies the latest commit affecting the shell or its build inputs.
Each table records one run, Quickshell first, without the apps and services of a full
desktop session. Repeat the run before drawing conclusions from small differences.

- **Buffers/s** counts Wayland buffer attachments on the animated surface. The clock uses
  Quickshell’s bar and Rust’s panel. Headless timers can exceed the requested refresh rate.
  **This test cannot measure displayed FPS, missed refreshes or input latency.**
- **CPU** covers the shell and its helpers over 24 seconds after four seconds to settle.
  100% uses one logical core. `0 ticks` means no CPU time registered at the kernel’s sampling resolution.
  **CPU ms/buffer** divides that same CPU time by submissions so different rates are visible in the comparison.
- **PSS** is the median of three memory readings eight seconds apart, with shared pages
  apportioned across processes. The last scene checks what remains after closing the launcher.
  These process measurements exclude the compositor, GPU execution time and dedicated VRAM.
- **Panel list** is the median of 25 command-line round trips after five warmups, including process startup.

## Desktop

<!-- bench:desktop -->
AMD Ryzen 9 7900 12-Core Processor · NVIDIA GeForce RTX 3070/PCIe/SSE2 · 1920x1080@300.000 Hz · 2026-12-14

quickshell 0.3.2-1 · qt6-base 6.12.1-2 · NVIDIA 620.85.02

| Metric | Quickshell `042a13f` | Rust/Slint `918c76f` |
| --- | ---: | ---: |
| Panel list (ms) | 17.69 | 2.06 |
| Idle PSS (MiB) | 275.5 | 133.1 |
| Idle CPU (%) | 0.04 | 0 ticks |
| Clock PSS (MiB) | 272.5 | 138.9 |
| Clock CPU (%) | 7.37 | 9.29 |
| Clock buffers/s | 291.8 | 272.0 |
| Clock CPU ms/buffer | 0.253 | 0.342 |
| Launcher PSS (MiB) | 312.2 | 152.6 |
| Launcher CPU (%) | 9.7 | 6.62 |
| Launcher buffers/s | 284.9 | 286.0 |
| Launcher CPU ms/buffer | 0.341 | 0.232 |
| After closing PSS (MiB) | 289.4 | 152.4 |
| After closing CPU (%) | 0 ticks | 0.04 |
<!-- /bench:desktop -->

## Laptop

<!-- bench:laptop -->
Intel(R) Core(TM) i7-9850H CPU @ 2.60GHz · Mesa Intel(R) UHD Graphics 630 (CFL GT2) · 1920x1080@59.977 Hz · 2026-12-14

quickshell 0.3.2-1 · qt6-base 6.12.1-2 · mesa 1:26.3.1-3

| Metric | Quickshell `042a13f` | Rust/Slint `918c76f` |
| --- | ---: | ---: |
| Panel list (ms) | 21.18 | 2.15 |
| Idle PSS (MiB) | 209.8 | 130.2 |
| Idle CPU (%) | 0.08 | 0 ticks |
| Clock PSS (MiB) | 227.8 | 129.9 |
| Clock CPU (%) | 4.41 | 4.08 |
| Clock buffers/s | 61.8 | 60.8 |
| Clock CPU ms/buffer | 0.715 | 0.671 |
| Launcher PSS (MiB) | 254.9 | 130.5 |
| Launcher CPU (%) | 4.83 | 2.83 |
| Launcher buffers/s | 61.7 | 61.2 |
| Launcher CPU ms/buffer | 0.783 | 0.463 |
| After closing PSS (MiB) | 230.0 | 130.6 |
| After closing CPU (%) | 0 ticks | 0 ticks |
<!-- /bench:laptop -->

## Laptop on battery

On battery both shells default to **saver** (`saverOnBattery`): no theme effects and no
interface motion. The container cannot see UPower, so this run sets saver itself and the
real session supplies the battery’s CPU and GPU limits and power profile. Buffers/s may be
zero here, as nothing animates. **Battery draw** averages the whole machine’s discharge
each second, screen and other processes included, so compare the two columns rather than
reading it as the shell’s own cost. The battery drains across the run, Quickshell first.

<!-- bench:laptop-battery -->
Intel(R) Core(TM) i7-9850H CPU @ 2.60GHz · Mesa Intel(R) UHD Graphics 630 (CFL GT2) · 1920x1080@59.977 Hz · on battery, saver mode · 2026-12-14

quickshell 0.3.2-1 · qt6-base 6.12.1-2 · mesa 1:26.3.1-3

| Metric | Quickshell `042a13f` | Rust/Slint `918c76f` |
| --- | ---: | ---: |
| Panel list (ms) | 65.41 | 6.52 |
| Idle PSS (MiB) | 212.6 | 131.3 |
| Idle CPU (%) | 0.16 | 0.04 |
| Idle battery draw (W) | 14.62 | 12.55 |
| Clock PSS (MiB) | 223.7 | 129.9 |
| Clock CPU (%) | 0 ticks | 0 ticks |
| Clock battery draw (W) | 14.25 | 12.05 |
| Clock buffers/s | 0.0 | 0.0 |
| Clock CPU ms/buffer | – | – |
| Launcher PSS (MiB) | 234.1 | 130.5 |
| Launcher CPU (%) | 0.29 | 0.29 |
| Launcher battery draw (W) | 14.7 | 12.17 |
| Launcher buffers/s | 2.0 | 2.0 |
| Launcher CPU ms/buffer | 1.429 | 1.429 |
| After closing PSS (MiB) | 223.8 | 130.6 |
| After closing CPU (%) | 0 ticks | 0.04 |
| After closing battery draw (W) | 13.06 | 12.02 |
<!-- /bench:laptop-battery -->

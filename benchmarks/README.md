# Speshell benchmarks

`just bench` compares the local release build with the [Quickshell archive](https://github.com/vcoscrato/speshell/tree/quickshell).
Use `just bench desktop` or `just bench laptop` to replace only that machine’s table.
Run from a full clone with Python 3, Docker, GPU access and the [build dependencies](../README.md#development).
Allow about four minutes after building. Plug in the laptop and close busy apps.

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
Run `just bench laptop` on the laptop to record its first comparison.
<!-- /bench:laptop -->

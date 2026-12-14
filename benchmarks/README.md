# Speshell benchmarks

`just bench` prints a comparison of this checkout’s release build and the archived
[Quickshell implementation](https://github.com/vcoscrato/speshell/tree/quickshell).
Run it at the repository root in a full clone with Python 3, Docker
and the [build dependencies](../README.md#development).
Allow about three minutes after the builds. Plug in the laptop and close busy apps.

Use `just bench desktop` or `just bench laptop` to replace only that machine’s
table below. The Rust revision identifies the last commit that changed the
shell or its build inputs. Each shell gets a fresh, offline Docker session.
The running desktop stays in place.

Each shell runs Cosmos in balanced mode on a 1920 × 1080 Sway display using
Mesa software rendering with four worker threads. Results are medians of three
eight-second samples per scene. PSS includes helpers and apportions shared
memory across processes. CPU uses 100% per logical core. Buffers/s counts
submissions from the busiest surface. Panel list is the median of 25 CLI round
trips after five warmups. GPU performance and battery life require separate
measurements.

## Desktop

<!-- bench:desktop -->
AMD Ryzen 9 7900 12-Core Processor · 2026-12-14 · quickshell 0.3.2-1 · qt6-base 6.12.1-2 · mesa 1:26.3.1-3

| Metric | Quickshell `042a13f` | Rust/Slint `e4039af` |
| --- | ---: | ---: |
| Panel list (ms) | 17.95 | 2.17 |
| Idle PSS (MiB) | 360.4 | 214.1 |
| Idle CPU (%) | 0.1 | 0.0 |
| Clock PSS (MiB) | 375.2 | 225.2 |
| Clock CPU (%) | 64.0 | 46.6 |
| Clock buffers/s | 60.9 | 60.0 |
| Launcher PSS (MiB) | 518.5 | 260.2 |
| Launcher CPU (%) | 227.2 | 248.5 |
| Launcher buffers/s | 57.2 | 61.1 |
<!-- /bench:desktop -->

## Laptop

<!-- bench:laptop -->
Run `just bench laptop` on the laptop to record its first comparison.
<!-- /bench:laptop -->

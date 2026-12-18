# Speshell

The workspace builds a Wayland shell (`speshell`) and an independent Arch CLI and library
(`speshell-system`). [README.md](README.md) covers setup, configuration, machine modules and packaging.
[benchmarks/](benchmarks/README.md) holds the comparison script and measurements. The `quickshell` branch is the archived implementation.

## Where to work

- `src/main.rs` starts the shell. `src/main.slint` exports its windows. `build.rs` compiles Slint and embeds shaders.
- `src/<feature>/` pairs a Rust service with its Slint views. `src/bar/panels.{rs,slint}` connects panels to the dropdown.
- `src/components/` holds shared widgets, glyphs (`icons.rs`) and theme tokens. `src/platform/` owns Wayland, rendering and the event loop.
- `src/core/` contains settings, D-Bus, process launch, window state and IPC. Register verbs in the feature with `ipc::register` and expose commands in `core/cli.rs`.
- `core/compositor.rs` is the only code that talks to the compositor (Hyprland's IPC). Features use its API in their own terms and hide what isn't available. Keep compositor names, JSON and dispatchers inside it.
- `src/themes/` contains effects and painting shaders. `shell/themes/` contains palettes and rendered wallpapers. `shell/` installs to `/usr/share/speshell`, overridable with `SPESHELL_DIR`.
- `system/src/` parses modules (`config.rs`), inspects the machine (`machine.rs`), plans and applies changes (`plan.rs`, `apply.rs`). `main.rs` is the CLI.
- `justfile` lists local tasks. `packaging/PKGBUILD` stages both packages. `.github/workflows/binary.yml` runs the build and publication scripts in `packaging/`.

## Working on the shell

- Add settings in `src/core/settings/schema.rs` and `shell/config.example.ini`.
- Each window has its own Slint globals. `core::windows::publish` replays the latest callback per key to new windows. Give data and handlers separate keys.
- Subscribe to events with `slint::spawn_local`. For work tied to a view, drop its `core::spawn` handle on close. Verify the sender with `bus::Owner` before acting on system signals.
- Run `just lint test`. Use `just smoke` for an isolated Sway session with test services (`tests/`). `just run` shares the live compositor.
- For effects, check `speshell msg fx-shaders` and `speshell msg fx-check SCENE THEME out=DIR` in an isolated GL session. After changing a painting shader, regenerate its JPEG with `just paint THEME`.

# Development

`just build` writes `release/speshell` and `release/speshell-system` under `CARGO_TARGET_DIR` (default `target/`).
`just format` formats Rust and Python. `just lint test` also needs ShellCheck,
Ruff and Arch’s libalpm. The [system manager](system.md) is an independent
workspace member under `system/`. Build the [headless rig](../tests/rig/README.md) once with
`tests/rig/rig.sh build`, then run `just smoke`.

## Add a feature

Keep the Rust service and Slint views together under `src/FEATURE/`. The package
copies `shell/` into `/usr/share/speshell`. An absolute `SPESHELL_DIR` overrides
the build-time path or checkout assets.

1. Define settings and defaults in the [schema](../src/core/settings/schema.rs)
   and document them in [config.example.ini](../shell/config.example.ini).
   Subscribe with `settings::on_change`. Use `settings::set_property` for
   persistent changes. A bad edit keeps the last valid config.
2. Give the service a phase enum and derive UI flags from it. Subscribe to
   events with `slint::spawn_local`. Use `core::spawn` for view-owned work
   and drop the handle on close. Send blocking work to a thread and return
   via `slint::invoke_from_event_loop`, checking that the view still exists.
   For signals that trigger system actions verify the current unique sender
   with [bus::Owner](../src/core/bus.rs).
3. Export the feature’s Slint global in [main.slint](../src/main.slint).
   Route actions back to the service. Slint gives each window its own globals.
   The [window registry](../src/core/windows.rs) replays the latest callback
   per key to new windows. Keep handlers and data under separate keys.

   ```rust
   windows::publish("clock.calendar", move |w| {
       w.global::<crate::Clock>().set_has_calendar(has_calendar);
   });
   ```

4. Share `Rc<VecModel<_>>` lists and update changed rows with `components::sync_rows`.
   Register visibility and availability in [panels.rs](../src/bar/panels.rs),
   host content in [PanelWindow](../src/bar/panels.slint) and call `Panels.toggle`.
5. Register verbs with `core::ipc::register`. Add user commands and tests to
   [cli.rs](../src/core/cli.rs). `speshell msg` lists live verbs.

Gate hardware and compositor features at runtime. Check optional tools with
`has_command`. Use `core::launch::run` for apps in their own systemd scopes
and `core::command` for subprocesses. Put multiline scripts in `shell/FEATURE/`.
Use [the theme guide](themes.md) for GL work. `SPESHELL_RENDERER=software`
selects the fallback without effects.

## Live previews

Prefer the rig. For a brief preview use an empty `XDG_CACHE_HOME` with
`DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null just run`. The recipe starts a
private session bus, socket, runtime, config and data under `$XDG_CACHE_HOME/speshell-dev`.
It uses the absolute Wayland display and copies config without NightLight enabled.
Keep the system bus disconnected unless required. Never run palette generation,
gsettings or matugen against the owner’s config. Stop the preview with
`SPESHELL_SOCKET="$XDG_CACHE_HOME/speshell-dev/run/ipc.sock" speshell msg quit`.
See the [desktop rules](../AGENTS.md#protect-the-desktop).

## Rolling Arch packages

[GitHub Actions](../.github/workflows/binary.yml) builds only the packages
affected by a push. Each package keeps the `r<count>.g<hash>` version of the
last commit that changed it. Shared build inputs trigger both builds.

On `main`, the workflow tags the pushed commit and publishes the tested Arch
packages, binary archives, offline sources and checksums on [GitHub Releases](https://github.com/vcoscrato/speshell/releases).
It verifies the public downloads before updating the AUR, manager first.
Other branches produce test artifacts. Documentation-only pushes skip packaging.

Set the repository secret `AUR_SSH_PRIVATE_KEY` to a key with access to both
AUR packages. The built-in GitHub token publishes releases. If publication
fails, choose **Re-run failed jobs** in Actions to reuse the tested build.

For an offline rebuild, extract the source archive and run
`SPESHELL_DIR=/usr/share/speshell cargo build --release --locked --offline`
in `source/` with the Arch build dependencies installed. The local
[PKGBUILD](../packaging/PKGBUILD) still supports source builds of both
packages via `just local-package-install`.

## Roadmap

Explore declaring desktop capabilities in shared machine modules, with per-host
choices for hardware, models and power settings. Keep the CLI usable from a TTY.

# Development

`just build` compiles the shell and [system manager](system.md) into
`target/release/` or `$CARGO_TARGET_DIR/release/`. Install Arch’s libalpm,
ShellCheck and Ruff for `just lint test`. Run `just format` before committing.

## Desktop tests

`just smoke` builds and runs an isolated Sway desktop in Docker. The test
checks startup recovery, popup placement, themes, input, media controls and
tray handover. Logs and screenshots go to `~/.cache/speshell-dev/smoke/`
or the directory you pass. To explore the same desktop with synthetic data,
run `just smoke /path/to/output bash -i` and start `speshell &` inside it.

`just run` previews the checkout on your display with a private session bus,
config and data. It still shares the compositor. Use Docker for clipboard,
lock, notification, hardware and output tests.

## Adding a feature

Keep Rust and Slint together in `src/FEATURE/`. Runtime assets in `shell/`
install under `/usr/share/speshell`. `SPESHELL_DIR` overrides that location.

- Define settings in the [schema](../src/core/settings/schema.rs) and
  [example config](../shell/config.example.ini). Use `settings::on_change`
  and `settings::set_property` to keep the UI in sync.
- Subscribe to events with `slint::spawn_local`. For work scoped to an open
  view, drop its `core::spawn` handle on close. Check the sender with
  [bus::Owner](../src/core/bus.rs) before acting on system signals.
- Each window has its own Slint globals. [windows::publish](../src/core/windows.rs)
  replays the latest callback per key to new windows. Use separate keys for
  data and handlers. Update shared models with `components::sync_rows`.
- Register [panels](../src/bar/panels.rs) and add their contents to
  [PanelWindow](../src/bar/panels.slint). See [themes](themes.md) for GL work.
- Register IPC verbs with `core::ipc::register` and CLI commands in
  [cli.rs](../src/core/cli.rs). Launch apps with `core::launch::run`.

## Arch packages

[Actions](../.github/workflows/binary.yml) builds only changed packages.
Each version comes from the last commit affecting that package. On `main`,
the workflow tags the pushed commit, verifies the [release downloads](https://github.com/vcoscrato/speshell/releases)
and updates the AUR, manager first. Set `AUR_SSH_PRIVATE_KEY` for both packages.
Use **Re-run failed jobs** to retry publication with the same build.

`just local-package-install` includes uncommitted changes. To rebuild a release
offline, extract the source archive and run the following inside `source/`.

```sh
SPESHELL_DIR=/usr/share/speshell cargo build --release --locked --offline
```

## Roadmap

Explore declaring desktop capabilities in shared machine modules, with per-host
choices for hardware, models and power settings. Keep the CLI usable from a TTY.

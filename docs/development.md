# Working on Speshell

Build with `just build`. The executable is `target/release/speshell`, or
`$CARGO_TARGET_DIR/release/speshell` if you set a target directory. The checkout
provides the scripts, icons and theme assets in `shell/`. The Arch package sets
`SPESHELL_DIR` at build time. An absolute path in the same environment variable
at runtime overrides either location.

## Follow a change from disk to screen

1. [main.rs](../src/main.rs) handles the CLI before starting Wayland. The greeter
   has its own startup path. On the desktop the lock, polkit, notifications and
   power services can run while a configuration error is on screen.
2. [The schema](../src/core/settings/schema.rs) reads typed settings. Define a
   new setting and its default in `Builder::build` and document it in
   [config.example.ini](../shell/config.example.ini). The first valid load starts
   the remaining services. Later invalid edits keep the last valid settings.
3. Services subscribe with `settings::on_change`. Use `settings::set_property`
   for a panel action that changes a setting. For service data, use
   `core::files::write_atomic` to replace a file or `write_new` for creation only.
4. A service publishes a snapshot to the [window registry](../src/core/windows.rs).
   Each key retains its latest callback. Slint gives each window a separate
   instance of every global, so the registry replays the callbacks when a new
   output or dialog appears.

For example, the clock service publishes the calendar button's availability.

```rust
windows::publish("clock.calendar", move |w| {
    w.global::<crate::Clock>().set_has_calendar(has_calendar);
});
```

Keep callbacks and changing values under separate keys. For lists, share an
`Rc<VecModel<_>>` between windows and use `components::sync_rows` to update
changed rows without interrupting unrelated animations.

## Add a panel

Keep the service, Slint global and panel together in one feature directory.
Export the global from [main.slint](../src/main.slint). Register the panel's
visibility callback in Rust with `bar::panels::register` and add the name and
availability check to [panels.rs](../src/bar/panels.rs). Instantiate its content
in [PanelWindow](../src/bar/panels.slint) and use a bar button to call
`Panels.toggle`. Start work specific to the panel when it opens and drop its
timers and subscriptions when it closes.

Register commands with `core::ipc::register`. The socket accepts one UTF-8
command terminated by a newline per connection. A reply ends when the
connection closes. `speshell msg` lists the available commands. The public CLI
grammar and its tests live in [cli.rs](../src/core/cli.rs).

## Keep the event loop responsive

- Use `slint::spawn_local` for asynchronous work and `core::spawn` for work
  owned by a view. Dropping its task handle cancels the subscription.
- Use [bus.rs](../src/core/bus.rs) for the shared session and system buses.
  Verify the current owner of signals that trigger system actions.
- Use `core::command` for a child process and `core::launch::run` for a user app.
  A launched app gets its own systemd scope and the original environment.
- Decode large images and perform other blocking work off the UI thread.
  Send results back through `slint::invoke_from_event_loop`. Check that the
  request still belongs to the current view before applying its result.

## Render and verify

The [platform](../src/platform/mod.rs) creates a Wayland surface when a Slint
window is shown and frees its buffers when hidden. Frame callbacks pace
animations. [Input](../src/platform/seat.rs) and [wallpaper surfaces](../src/platform/wallpaper.rs)
have separate lifecycles. The GL renderer shares its context with the effects.
`SPESHELL_RENDERER=software` selects the CPU fallback without GPU effects.

Run `just lint test` and use the [headless rig](../tests/rig/README.md) for
desktop behavior. See [theme development](../shell/themes/README.md) for
shader sources, painting wallpapers and comparing deterministic frames.

## Arch releases

`speshell-git` tracks the repository. The [AUR workflow](../.github/workflows/aur.yml)
updates its recipe when the PKGBUILD changes. It never builds Rust.

Use **Actions → Binary release → Run workflow** on `main` for `speshell-bin`.

1. Enter a new version such as `0.1.0`. Leave **Publish** off for a rehearsal.
   Download the resulting artifact to inspect the PKGBUILD and .SRCINFO or try
   the package in the [rig](../tests/rig/README.md).
2. To release, run the workflow with **Publish** on. The repository needs
   permission for its workflow token to write contents. The existing
   `AUR_SSH_PRIVATE_KEY` must belong to the AUR account maintaining both packages.
3. The workflow creates `v0.1.0` at the selected commit and attaches the release
   archive and installable Arch package. The AUR receives only a recipe and
   .SRCINFO. The recipe verifies the archive's SHA-256 and installs it without
   compiling Rust. If AUR publication fails, rerun the same workflow run on the
   same commit. It reuses the published archive. Use a new version for new code.

[The build script](../packaging/binary.sh) uses the source package's dependency
list, build and installation functions. Keep shared metadata above `source=`
in [PKGBUILD](../packaging/PKGBUILD). The workflow checks the binary package
as an unprivileged user before publishing. Running on the default branch lets
releases share the Cargo cache across versions. A compiler change starts a
new cache and lockfile changes reuse compatible dependencies.

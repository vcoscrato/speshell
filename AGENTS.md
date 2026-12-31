# Speshell

The workspace builds a Wayland shell (`speshell`) and an independent Arch CLI and library
(`speshell-system`). [README.md](README.md) covers setup and use.
[benchmarks/](benchmarks/README.md) holds the comparison script and measurements. The `quickshell` branch is the archived implementation.

## Where to work

- `src/main.rs` starts the shell. `src/main.slint` exports its windows. `build.rs` compiles Slint and stamps the version.
- `src/<feature>/` pairs a Rust service with its Slint views. `src/bar/panels.{rs,slint}` connects panels to the dropdown, `dashboard.{rs,slint}` to the dashboard, and `pill.{rs,slint}` shows what is under way without a bar.
- `src/components/` holds shared widgets, glyphs (`icons.rs`) and theme tokens. `src/platform/` owns Wayland, rendering and the event loop.
- `src/core/` contains what features share: settings, D-Bus, installed apps, pictures, process launch, window state and IPC. A feature declares each of its commands as an `ipc::Command` constant, listed in `ipc::COMMANDS`. `.public(..)` makes one a `speshell NAME` command too.
- `core/compositor.rs` is the only code that talks to the compositor (Hyprland's IPC). Features use its API in their own terms and hide what isn't available. Keep compositor names, JSON and dispatchers inside it.
- `src/themes/` contains the themes' effects, the engine that draws them (`fx/`) and the painting shaders (lowercase names). `shell/themes/` contains palettes and the pictures rendered from those: wallpapers, by `light/` and `dark/` version, and the `skies/` of the panels. `shell/` installs to `/usr/share/speshell`, overridable with `SPESHELL_DIR`.
- `src/tools/recorder/` records the screen and keeps clips: `platform/film.rs` takes the pictures, `encoder.rs` and `reel.rs` make the video with GStreamer. They work in a process of their own (`worker.rs`), as recordings go on while the shell restarts. `mod.rs` is the shell's side of it.
- `system/src/` parses modules (`config.rs`), inspects the machine (`machine.rs`), plans and applies changes (`plan.rs`, `apply.rs`). `main.rs` is the CLI.
- `site/` is the website. It runs the shell's own source in the browser, on a made-up computer: `site/shell/src/desktop/` has that computer's services (D-Bus, PulseAudio, Hyprland), programs and files, the rest of `site/shell/` stands in for Wayland and std, and `RULES` in `site/build.py` change the odd line. Never copy a feature there: give the computer what the feature asks for. `just lint` compiles it, and the browser's console names calls nothing answers. `just site --dev --serve` shows it.
- `justfile` lists local tasks. `packaging/PKGBUILD` stages both packages. `.github/workflows/binary.yml` runs the build and publication scripts in `packaging/`.

## Working on the shell

- Add settings in `src/core/settings/schema.rs` and `shell/config.example.ini`.
- A bar widget is a name in `BarWidget` and what it shows in `Widget` (both in `src/bar/widgets.slint`), and its name for the config in `schema.rs`.
- A dropdown panel is a name in `PanelName` (`src/bar/open.slint`), a `Panel` constant in its feature, listed in `PANELS` (`src/bar/panels.rs`), and what it shows in `PanelBody` (`src/bar/body.slint`).
- What the launcher does when asked by name ("mute", a speaker, a meeting) is an `Ask` (`src/launcher/asks.rs`) in its feature's `asks`, listed in `all`.
- A state the views tell apart is an enum in the feature's Slint file, which Rust uses too, never a word in a string.
- A panel, toast or launcher is a `Surface`. Its window leaves `Shadow.room` around it and gives the same as `LayerSpec.room`, which keeps the pointer out of it.
- Each window has its own Slint globals. `core::windows::publish` replays the latest callback per key to new windows. Give data and handlers separate keys.
- The dropdown, launcher, OSD and toasts each have one window, made at startup and kept hidden between uses.
- Subscribe to events with `slint::spawn_local`. For work tied to a view, drop its `core::spawn` handle on close. A system service's state comes from a `bus::Mirror`, which only trusts the owner of the service's name; elsewhere verify the sender with `bus::Owner`.
- The time is `clock::now()`, which knows of a new time zone at once.
- Run `just lint test`. `Cargo.toml` lists the lints beyond Clippy's own. Use `just smoke` for an isolated Sway session with test services (`tests/`). `just run` shares the live compositor.
- For effects, check `speshell msg fx-shaders` and `speshell msg fx-check SCENE THEME out=DIR` in an isolated GL session. After changing a painting shader, regenerate its JPEGs with `just paint THEME`.

## Writing effects

A built-in theme is a folder `src/themes/NAME/` (`mod.rs`, `emblem.svg`, `shaders/`), a line in the `themes!` list of
`src/themes/mod.rs`, and its palette and wallpapers in `shell/themes/NAME/`. `mod.rs` declares each shader once, which
makes a struct of its parameters, and has `knob`, `interactions`, `launcher_transition` and `wallpaper_transition`.
Read Cosmos first.

```rust
shaders! {
    colors(theme) { ember = mix(theme.red, theme.yellow, 0.3); }  // the theme's own colors, for every shader
    Clock: Hands = "Clock.frag" {}                                // the clock face; the engine fills in the hands
    Bit[many]: Particle = "Bits.frag" {}                          // all particles, in one draw call
    Glint = "Glint.frag" { k: f32 }
}
frame.draw(Glint { k }.at(Rect::about(center, 120.0)).opacity(0.8));
```

```glsl
vec4 draw() { // Glint.frag: this pixel's color, premultiplied
    return vec4(ember, 1.0) * u.k * smoothstep(1.0, 0.0, length(uv * 2.0 - 1.0));
}
```

- `fx/shaders/prelude.glsl` says what a shader can read. Its colors come from `theme` and the `colors` its theme mixes, once a scene on the CPU.
- Drawing is a call: keep the state that moves, not things to draw. `Frame::fill` works a texture out once for later draws to sample.
- The theme's line in `themes!` names its paintings, one for all day or a `light` and a `dark` one. The numbers are the part of it the weather shows. `shaders/sky.frag` paints behind the clock and the launcher's search. All of them write `vec3 paint(vec2 q)`, after the helpers in `fx/shaders/landscape.glsl`.
- One place by day and by night is one shader, `shaders/scenery.glsl`, with `either(day, night)` where they differ. Two places are a `NAME.frag` each, and `scenery.glsl` has what they share.
- In a painting, `cover` and `band` take screen derivatives, which break inside a branch or after an early return. Use `fill` there.
- Effects draw the same by day and night: in a light version their `theme.text` is white and `theme.crust` still a dark ink (`Palette::for_effects`).
- A new frame of an effect may go over the window's last picture, so draw in `render` and step in `advance`.

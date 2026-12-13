# Themes

The themes Speshell ships, each a folder here: its `theme.ini` (name, the description the theme gallery shows, palette) and its wallpapers, each a `<painting>.jpg` (the first by name is the theme's default). Each also has effects, built into Speshell from `src/themes/<theme>/`: the Rust that drives them and, in its `shaders/`, their GLSL and the shaders that paint the wallpapers. Everything here is original work.

| Theme | Wallpaper (painting) | Launcher | Wallpaper change | Controls | Clock face |
|---|---|---|---|---|---|
| Cosmos (default) | `spiral-galaxy` | Opens out of a flaring star; while open, an orrery turns round it: planets with their own surfaces pass behind it and below it, one with a moon and the giant in rings, dust drifts in a belt, stars twinkle, and a comet swings by now and then | Supernova: a filamented shock front flinging comets of ejecta, with sparks in its wake | Planet knobs with a moon; star dust trails, glints, constellations drawn out from what you pick, off it so they leave its label clear | An orrery: the hour's planet and the minute's ringed giant circle the sun, held to it like hands, and a comet runs the seconds |
| Fire | `ember-dusk` | An ember flares and throws sparks, and the panel burns in behind its edge; a low bed of flame simmers along its top, tongues licking up out of it in front of a deeper row, throwing embers and now and then a curl of smoke, their light warm on the air over it; closing, a hole burns out through it in tongues | Burns away from the middle in tongues of flame, leaving char that clears behind them and embers drifting up off the burnt ground | Ember knobs that flame when held; the track burns behind them, sparks, smoke; what you pick flickers alight under a see-through flame, embers rising off it clear of the text | Charcoal cracked with embers inside a ring of flames; forged blades for hands and an ember running the seconds |
| Air | `cloud-sea` | Unwinds out of a whirlwind; a breeze with leaves circles it | Whirlwind eye with a torn, wind-blown edge | Spinning wind-ball knobs; a gust of breath from behind blows a dragged knob along, carrying specks and leaves; curls of wind | Cloud banks and circling wind over a compass rose; a leaf and a feather for hands, and a leaf riding round with the seconds |
| Water | `polar-night` | A water whip coils into it and clears through rippling caustics; two streams chase its border among orbs, currents, and mist held in the air | A drop lands: a crown splashes, its spikes shedding teardrops and drops flung in clumps, a jet leaps, and its ripple spreads | Drop knobs that stretch as they move; water pours off as a slider goes down and rains onto it as it goes up, ripples; a drop splashes a crown of clear water up from what you pick, the text showing through it, flinging drops that ripple where they land | A pool with drifting caustics; glassy currents for hands round a whirlpool, and a drop each second that ripples |
| Earth | `jade-valley` | Punches up out of cracked ground as a carved stone slab that cracks on landing and breaks apart from there, its chunks knocked away and falling; faceted boulders, lit from one side, hover with pebbles and dust rings | Struck: cracks run out from the impact and branch, and the shards break loose one by one and fall away in dust | Rolling stone knobs; kicked-up rock chips and dust; what you pick throws pebbles, chips, and grit that bounce where they land, over a burst of dust | Layered, cracked stone with jade at the hours; a pale stone hour hand and a jade minute hand, and a gold pebble rolling in a groove |
| Relâmpago | `thunder-road` | Races in from the left, stretched by its speed, in a glossy red streak with a bolt decal through it, brakes with sparks and skid marks, and squashes to a stop in a comic starburst and billowing cartoon tire smoke as lightning strikes it twice; while open, comic speed lines trail behind it in gusts, electricity crackles on its border, and now and then a forked bolt strikes its top, bursting where it lands and sending a charge racing round the border; tears away on two trails of fire | A fat forked cartoon bolt, a new one each time, strikes; the picture jolts through a halftone impact frame, a starburst bursts where it lands, and the old wallpaper splits along it; arcs snap across the gap as the inked, scorched, glowing halves are flung apart, tipping outward, throwing sparks | Cartoon racing-wheel knobs that blur and trail speed dashes, carrying a stepped bolt decal along the filled track, charged while held; fat sparks, zigzag arcs, a starburst on release, forked bolts and glints on what you pick | A tachometer with a redline; needles on a checkered cap, and a bolt striking out to each second |
| Sugar | `macaron-rain` | Opens at once, and while you use it a piping bag pipes a shell border of frosting round it, slowly, outside its edge, then lifts away; glacé cherries drop onto its corners and the middles of its long sides one by one, and now and then catch the light; eaten away in bites that show the sponge inside and throw crumbs | Glaze pours down over it, faster in some places than others and in tongues that race ahead, glossy with a lit rim along its edge, drips of every length and width hanging from it, some swelling into beads that let go and fall, and slides off thinning to a translucent tail | Frosting piped along the filled track, ending at the knob in a kiss of meringue; a piping bag comes down onto it as the pointer nears and pipes as the value rises, and an offset spatula scrapes the frosting back as it falls; a switch is an éclair with a chocolate disc for its thumb, glazed in strawberry fondant behind the disc when on and bare when off; a glint now and then, powdered sugar sifted down over what you pick | A raspberry tart from above: a fluted shell dusted with powdered sugar, glazed vanilla cream, raspberries at the hours, larger at the quarters, lancet hands of dark chocolate, and a thread of coulis for the seconds |
| Christmas | `fir-village` | Thaws in through frost that leaves a rime of feathers; fairy lights are hung round it swag by swag as snow falls and drifts on its top; wrapped as a present with a ribbon and bow, and lifted away as the lights drop off | Frost ferns creep over it from the edges and corners until it is frosted over, then warmth spreads from several spots, slowly at first and then faster, thawing it onto the new one | Fairy lights strung along the sliders behind a rolling glass bauble; a switch's string of bulbs comes on one by one; snowflakes crystallize where you click and break into tiny flakes that drift down | An evergreen wreath from above, with holly and berries at the hours and a red bow at six; gilt hands, the minute hand ending in a star; snowflakes fall inside, and a bead of light runs round with the seconds |

## Making themes

Names are lowercase-kebab for theme folders and paintings, and a painting is named for its scene (`ember-dusk`); an effect's shaders take the name of the part that draws them (`LauncherTransition.frag`), in PascalCase, which keeps them apart from the paintings.

- **Original work only.** No fan art, photos, fonts, or code under another license. Wallpapers are painted by shaders, so their whole source is in the repository.
- **A wallpaper is committed with its painting.** After editing `src/themes/<theme>/shaders/<painting>.frag`, run `just paint <theme>` and commit the `.jpg` in the same change.
- **The effects keep their references.** Before and after a change, render the `fx-check` scenes (below) and compare the frames; only the effect you meant to change may differ.
- **Stay within the GPU budget:** under 0.5 ms per frame at 1080p in every phase (see [Cost](#cost)).

**Retune a palette.** Edit `<theme>/theme.ini`. The shipped `cosmos/theme.ini` defines the color names and defaults at build time. An omitted `accent` follows the theme’s `peach`. Open the theme gallery (`!theme` in the launcher) to see it previewed. A theme of your own under `~/.config/speshell/themes/<name>/` is a `theme.ini` and pictures; it wears a shipped theme's effects with `effects = <theme>`, or none with `effects = none`.

**Paint a wallpaper.** `just paint` starts a shell of its own, renders each painting offscreen in its GL context, and writes the JPEGs here:

```bash
just paint fire                          # renders src/themes/fire/shaders/ember-dusk.frag into fire/ember-dusk.jpg
WIDTH=1920 HEIGHT=1080 just paint fire   # quicker draft while iterating
PAINT_OUT=/tmp/try just paint fire       # somewhere else than the theme's folder
just paint                               # every theme's
```

Start a new painting from an existing one: it shows the uniform block (`resolution`, the size in px), the `common.glsl` and `landscape.glsl` includes, and the header comment that describes the scene.

**Add a theme.** Create `shell/themes/<theme>/` with a `theme.ini`, and `src/themes/<theme>/` with its effects and a painting in `shaders/`; declare the module in `src/themes/mod.rs`, add the theme to `fx::Theme` (`src/themes/fx/theme.rs`), which names it and makes each of its parts, run `just paint <theme>`, and add it to the table above.

**Build or change effects.** Copy the closest theme's module, follow [Effects](#effects) below, and check them with `fx-check`.

## Effects

Each theme animates the launcher, wallpaper changes, controls and clock face. Its Rust code drives the shaders in the shell's GL context. Effects draw into textures that Slint clips and fades with the rest of the interface, or directly over a finished window. The static backdrops give the `fx-check` scenes a consistent background.

```
src/themes/<theme>/
├── mod.rs              the parts it exports, and colour recipes several parts share
├── launcher.rs         LauncherTransition: the launcher opening, staying open, and closing
├── wallpaper.rs        WallpaperTransition: the change from one wallpaper to the next
├── backdrop.rs         backdrop(): the static background in fx-check scenes
├── interactions.rs     Interactions: the effects on Speshell's controls
├── knob.rs             Knob: the thumb of Speshell's sliders and switches
├── clock.rs            clock_face(): the clock panel's face
├── <piece>.rs          pieces the parts use (flames, wind, debris, ...)
└── shaders/
    ├── <Part>.frag     a part's shader; <Part>.<piece>.frag when it draws more than one
    ├── <Name>.vert     a vertex shader that fits pieces to their quads
    ├── <Name>.glsl     GLSL several shaders include: uniforms, placement, constants, shapes
    └── <painting>.frag a wallpaper's painting
```

The GLSL 440 shaders retain Qt's uniform layout with `qt_TexCoord0` in, `fragColor` out, a std140 uniform block at binding 0 that starts with `qt_Matrix` and `qt_Opacity`, and samplers from binding 1. `build.rs` embeds them all in the binary, inlining their `#include`s, so a change to one rebuilds the shell; a part names its shader `"<theme>/<Name>.frag"`. Shaders include the shared library by relative path, `#include "../../fx/shaders/common.glsl"`, which defines `PI` and `TAU`, noise, distances, an ease that overshoots and settles (`backOut`), and a clock face's angles (`at`, `turnOf`, `handFrame`). Register a custom vertex shader in `fx::vertex_shader` so the renderer and `msg fx-shaders` link the same pair. A vertex shader defines `VERTEX_SHADER` before its includes, which leaves out the helpers that need derivatives (`band`, `cover`).

Speshell must run smoothly on an integrated GPU, so a shader that fills the screen must not loop over every piece of the effect for every pixel. Work that does not depend on the pixel goes where it runs once:

- **Pieces on their own quads.** Many small things (debris, shards, boulders) each get a quad, or a box or diamond in one strip of a grid (`ShaderItem::grid`), that a vertex shader fits to where the piece is, so a pixel pays only for the pieces over it; one strip draws many pieces at once, where an item for each would cost a draw apiece: `air/shaders/Debris.vert`, `earth/shaders/Boulders.vert`.
- **Tables.** What is the same for every pixel this frame (where droplets are), or for the whole transition (a layout, a path), is drawn once into a float layer (`Frame::draw_into`) that the main shader reads unfiltered: Water's launcher drops, Relâmpago's tear.
- **Low resolution.** A smooth field is drawn small and read back filtered: Air's wind drift.

`hash()` is chaotic enough that two shaders compiled apart can round it differently, so make each random choice in one shader and read it from there.

## Effects API

The layer is `src/themes/fx/`; a theme's module uses it, and the shell's windows host what it makes. `fx::Theme` (`theme.rs`) is the table of themes: for the theme a `theme.ini` names in `effects`, it makes each part with the active palette, and the shell drops a part when the theme changes.

**Drawing.** `ShaderItem` (`item.rs`) is one shader over a rect, or over a grid of quads: `ShaderItem::new("<theme>/<Name>.frag")` (`with_vertex` for a vertex shader of its own), placed with `set_rect` in logical px, its uniforms set by member name with `set` and its samplers with `set_texture`. Each frame a part's `render` draws its items, in order, into the `Frame` (`target.rs`) it is given, with `frame.draw(&mut [&mut item, ...])`; `frame.draw_into(layer, size, items)` draws into a `Texture` (`gpu.rs`) that later items sample, as a table or a low-resolution field.

**Colours.** Every part is made with `Palette` (`palette.rs`), the active theme's colours as the shell names them (`bg`, `crust`, `text`, `accent`, `peach`, `sky`, ...). Any theme may wear any effects, so take every colour from it, picking slots by meaning: fire from the warm colours, water from the blues, stone from the neutrals. Blend with `mix` and `alpha`, brighten with `Color::lighter` where light burns brighter than any theme colour (a flame's core, foam), and take a glint or sheen from `text`, the lightest colour, never pure white.

**Time.** Take time from the `EffectClock` (`clock.rs`) a part is made with, never from the wall clock. It ticks at the frame rate of the user's power mode (`[Power] mode`: every frame the display shows at `maximum`; at `balanced`, 60 Hz, or 30 on battery) and follows their speed for that kind of effect (`[Appearance] launcherTransitionSpeed`, `wallpaperTransitionSpeed`, or `controlEffectsSpeed`; a clock face's runs at 1), so its `clock`, `sim_time`, and the `dt` it returns already run fast or slow. Never assume a frame lasts 1/60 s: a simulation that steps once per frame steps by the time since its last step, as Fire's flames do. With transitions off, or in power saver, the shell makes none; power saver also drops the interactions and the knob, keeping only the still backdrop and a still clock face.

**Every part** is an `Effect`: `advance(dt)` steps it by real time, `render(frame)` draws it, `animating()` says whether another frame would differ (the shell draws none while nothing animates), `set_frame_rate` follows a change of power mode, and `finished()` says when a transition is done, after which the shell drops it. **Stages** (`stage.rs`, `knob.rs`) carry what parts of a kind share, so a part keeps only its own:

- `LauncherStage`: the launcher transition's timing. While active, `enter` runs 0..1 over `enter_time`, once a reopen mid-exit has run `leave` back to 0; once not, `leave` runs 0..1 over `exit_time`, then `tail_time`, and with nothing lingering it is finished. `PanelCapture` holds the panel's picture for the shaders.
- `WallpaperStage`: the wallpaper transition's timing, finished once its clock reaches `duration`.
- `Face`: a clock face drawn by one shader, the time as its uniforms: `area`, its size; `hourTurn`, `minuteTurn`, and `secondTurn`, from `ClockTime`; `ticking`, 1 while the second hand runs; `sinceTick`; and `time`. A face sets its colours and shader.
- `BackdropStage`: a backdrop, with `size` and `cBase` (`bg`) as uniforms. A backdrop sets its other colours and shader.
- `KnobStage`: a knob's hover and press glow, and `size`, the side of the thumb's square; `Spring` and `Smoothed` ease what follows the hand.
- `Particles` (`particles.rs`): a pool of short-lived particles whose clock runs only while one lives; `emit` starts one of a kind with a random seed.

**Launcher transition** (`LauncherEffect`). Made when the launcher opens and dropped after it hides, over the launcher's full-screen surface. The shell gives it the panel's picture (`set_panel_image`, again while `capturing()` when the panel changes) and its rect (`set_panel_rect`, which changes as the result list grows or shrinks), and `set_active(false)` once the launcher closes (true again if it reopens during the exit). While `capturing()`, the shell hides its own panel and the transition draws it. `closing_finished()` ends the exit, and the shell hides the launcher then, so every exit must finish. The panel's rect changes with what it shows, so the transition must look right on any rect.

**Wallpaper transition.** Made once the new wallpaper has loaded, over the whole screen: it gets the old picture as a texture (at startup, the default wallpaper; when a change cuts the last transition short, the frame that was on screen) and draws it going away over the new one, already showing beneath, which Water and Christmas also sample. It finishes when done; the shell drops it after 5 s at normal speed otherwise. The theme gallery plays it whenever it previews a theme, often several in a row, each over the last cut short.

**Backdrop.** Painted over the theme's base colour behind the bar, its dropdowns, and the launcher, clipped to each surface's rounded shape; the panels and text sit on it. It is at least 1050 px tall and shows its top, so a short surface such as the bar gets the top band of the painting: keep the busy parts low, below where text sits on a tall dropdown, and the top calm enough for a 28 px bar across a whole screen. The shell renders it once and keeps the pixels, so it must not animate. Keep it within a few percent of `bg` wherever text may land.

**Interactions** (`InteractionEffect`). Small effects where the user's hand is on Speshell: dragging a slider, flipping a switch, picking something. Made over each screen's bar and its dropdown, above their content, taking no input; points and rects are in the window's logical px:

| Method | Called when |
|---|---|
| `slide(at, dx)` | A slider's knob, centred at `at`, moved `dx` px under the user's drag or wheel. Called for each step of the move. |
| `release(at)` | The user let go of a slider's knob. |
| `pick(area, at)` | The user picked something: an audio device, a segment, a menu choice, a theme, a workspace, a bar button. `at` is where the pointer clicked, which may lie outside `area`, or the middle of `area` for a keyboard pick; start the effect there. |
| `toggle(area, on)` | The user turned a switch on or off; its thumb ends at the right end of `area` when on and the left when off. |

Keep each effect brief (under a second) and small around the control; the panel stays usable under it. Draw nothing and run nothing while idle. With `[Appearance] controlEffectsSpeed` at 0 the shell makes no interactions.

**Knob** (`KnobEffect`). The thumb of Speshell's sliders and switches, filling the thumb's square, which it may draw outside of (`bounds`). The shell tells it the control's state as a `Hand` (pressed, hovered, a switch's checked state, the thumb's travel along its track in px, which moves only under the user's hand, the pointer while it moves over the control, and a switch's whole area), and draws it with `render(frame, at)`. Like the backdrop it stays with transitions off, so animate it only while held or hovered.

**Clock** (`ClockEffect`). The clock panel's face, filling a square of about 160 to 200 px, and the theme gallery's and lock screen's, up to 400 px. It gets the time with `set_time(hours, minutes, seconds)` once a second, and `set_running(false)` in power saver: then show hours and minutes, no seconds, and keep still, since the face is redrawn only when the minute changes. `ClockTime` turns the time into what a face draws: each hand's turns from twelve, the hour and minute hands creeping with the time and the second hand ticking into each second over a fifth of a second; `clock`, the ambient time anything else moves by; and `sinceTick`, for anything that answers the tick. The face must read at a glance at its smallest: hour and minute hands told apart by length and weight, and the hours marked.

## Checking effects

`speshell msg fx-check SCENE THEME out=DIR` renders a scene offscreen, frame by frame at fixed steps, into PNGs in `DIR`: `clock`, `launcher`, `wallpaper`, `controls`, `picks`, and `paint` (the paintings). Run it against a shell of your own (`just run`, then `SPESHELL_SOCKET=~/.cache/speshell-dev/run/ipc.sock speshell msg fx-check …`), before and after a change, and compare the frames with `cmp`: they come out the same byte for byte on the same machine.

## Style

Effects draw in flat, anti-aliased colour bands for a cel-shaded look, and shape the captured panel or outgoing wallpaper with a second shader. Ambient animation while the launcher is open stays outside the panel or is masked from it. Air sets the bar for polish: layered depth, small secondary particles, and organic randomness rather than regular, repeated shapes.

## Cost

The budget is 0.5 ms of GPU time per frame at 1080p on an RTX 3070; on another GPU, compare against the effect before the change rather than the ms. `fx-check` logs each frame's GPU time for the effect's draws, and `speshell msg frames` the frames each window drew and how long they took since it was last asked. Nothing runs while the launcher is hidden, the wallpaper is still, no control effect is playing, and the clock panel and the theme gallery are closed. The backdrop renders once when a surface first shows or the theme changes.

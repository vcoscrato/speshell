# Themes

The themes Speshell ships, each a folder: its `theme.ini` (name, the description the theme gallery shows, palette), its wallpapers, each a `<painting>.jpg` beside `<painting>.frag`, the shader that paints it (the first by name is the theme's default), and its [effects](#effects). `common/` holds what they share, so no theme takes that name: the effects' types and GLSL library, and `landscape.glsl`, the paintings' helpers. The services, windows, and scripts that run themes sit beside the folders. Everything here is original work.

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

Names are lowercase-kebab for theme folders and paintings, and a painting is named for its scene (`ember-dusk`); QML components are PascalCase, and an effect's shaders take the name of the QML that draws them, which keeps them apart from the paintings. A theme can wear another's effects with `effects = <theme>` in its `theme.ini`.

- **Original work only.** No fan art, photos, fonts, or code under another license. Wallpapers are painted by shaders, so their whole source is in the repository.
- **A wallpaper is committed with its painting.** After editing a theme's `<painting>.frag`, run `just paint <theme>` and commit the `.jpg` in the same change.
- **`just check` passes** before effects changes are merged. It fails on any QML error or warning, or a transition that never finishes.
- **Stay within the GPU budget:** under 0.5 ms per frame at 1080p in every phase (see [Cost](#cost)).
- **Compiled shaders are build output.** `just shaders` writes the effects' to git-ignored `qsb/` folders beside their sources, and the package build runs it. Paintings compile into the previews' cache, since only `just paint` uses them.

**Retune a palette.** Edit `<theme>/theme.ini`. Its keys are listed in `cosmos/theme.ini`; missing ones fall back to Cosmos. Open the theme gallery (`!theme` in the launcher) to see it previewed, or `just shot <theme> themes`.

**Paint a wallpaper.**

```bash
just paint fire                          # renders fire/ember-dusk.frag into fire/ember-dusk.jpg
WIDTH=1920 HEIGHT=1080 just paint fire   # quicker draft while iterating
just paint                               # every theme's
```

Start a new painting from an existing one: it shows the uniform block, the `common.glsl` and `landscape.glsl` includes, and the header comment that describes the scene.

**Add a theme.** Create `<theme>/` with a `theme.ini` and a painting, run `just paint <theme>`, give it effects, and add it to the table above.

**Build or change effects.** Copy the closest theme's effect files, follow [Effects](#effects) below, and iterate with the previews in [preview/](../../preview/README.md). They reach `common/` as `../common`, so for themes of your own under `~/.config/speshell/themes`, link it there once: `ln -s /usr/share/speshell/themes/common ~/.config/speshell/themes/common`.

## Effects

A theme's effects are the parts its folder holds, which animate the launcher, wallpaper changes, and Speshell's controls, paint the backdrop of its surfaces, and draw the clock panel's face. Every shipped theme has these files; a part that draws with a shader another part shares has no `.frag` of its own. Each shader sits beside the QML that draws it, under the same name:

```
<theme>/
├── theme.ini                     name, description, palette, and `effects = <theme>` to wear another's (or `none`)
├── <painting>.jpg/.frag          a wallpaper and the shader that paints it
├── LauncherTransition.qml/.frag  the launcher opening, staying open, and closing
├── WallpaperTransition.qml/.frag the change from one wallpaper to the next
├── Backdrop.qml/.frag            the still painting behind the bar, its dropdowns, and the launcher
├── Interactions.qml/.frag        the effects on Speshell's controls
├── Knob.qml/.frag                the thumb of Speshell's sliders and switches
├── Clock.qml/.frag               the clock panel's face
├── <Part>.qml/.frag              pieces the parts use (Flames, Wind, Whip, Bits, ...)
├── <Name>.glsl                   GLSL several shaders include: uniforms, placement, constants, shapes
├── <Name>.js                     color recipes several parts share (Cosmos, Flame, Water, Stone, Bolt, Sugar, Christmas)
└── qsb/                          git-ignored: `just shaders` compiles each `<Name>.frag` to `qsb/<Name>.qsb`, and each `<Name>.vert` to `qsb/<Name>.vert.qsb`
```

A QML file that draws more than one shader names the others `<Qml>.<piece>.frag` (`LauncherTransition.ground.frag`); a shader several parts share is named for what it draws (`Portal.frag`, `Burn.frag`). GLSL that a vertex shader and its fragment shaders share is named for them (`Boulders.glsl`, `LauncherTransition.ground.glsl`), and GLSL that shaders of several parts or pieces share for what it holds (`Star.glsl`, `Bag.glsl`, `Shatter.glsl`). QML reaches `common/` by relative path, `import "../common"` for the types below and `import "../common/Colors.js" as Colors`, and shaders include the shared library the same way: `#include "../common/common.glsl"`, which defines `PI` and `TAU`, noise, distances, an ease that overshoots and settles (`backOut`), and a clock face's angles (`at`, `turnOf`, `handFrame`). A part loads its shader as `Qt.resolvedUrl("qsb/<Name>.qsb")`. A vertex shader defines `VERTEX_SHADER` before its includes, which leaves out the helpers that need derivatives (`band`, `cover`).

Speshell must run smoothly on an integrated GPU, so a shader that fills the screen must not loop over every piece of the effect for every pixel. Work that does not depend on the pixel goes where it runs once:

- **Pieces on their own quads.** Many small things (debris, shards, boulders) each get a quad, or a box or diamond in one strip of a `GridMesh`, that a vertex shader fits to where the piece is, so a pixel pays only for the pieces over it; one strip draws many pieces at once, where an item for each would cost a draw apiece: `air/Debris.vert`, `earth/Boulders.vert`, `earth/WallpaperTransition.vert`.
- **Tables.** What is the same for every pixel this frame (where droplets are), or for the whole transition (a layout, a path), is drawn once by a small `ShaderEffect` into a float `ShaderEffectSource` (`format: ShaderEffectSource.RGBA32F`, `smooth: false`, `hideSource: true`, an explicit `textureSize`) that the main shader reads: `water/LauncherTransition.drops.frag`, `relampago/WallpaperTransition.tear.frag`.
- **Low resolution.** A smooth field is drawn small and read back filtered: `air/Wind.drift.frag`.

`hash()` is chaotic enough that two shaders compiled apart can round it differently, so make each random choice in one shader and read it from there.

## Effects API

Speshell loads each part from its file in the theme's folder: `LauncherTransition.qml`, `WallpaperTransition.qml`, `Backdrop.qml`, `Interactions.qml`, `Knob.qml`, and `Clock.qml`. Every part is optional: a missing one is left out, and one that fails to load is reported and left out. A theme whose `theme.ini` says `effects = <theme>` wears that theme's parts instead of its own folder's, and `effects = none` turns them off. Speshell finds themes in its own `themes/` (`/usr/share/speshell/themes` when installed) and `~/.config/speshell/themes`; a user folder holding effects replaces the shipped effects of the same name, and one without keeps them.

**Colors.** Every part receives `theme`, the active palette as `Theme.qml` names it (`bg`, `crust`, `text`, `accent`, `peach`, `sky`, ...). Any theme may use any effects, so take every color from it, picking slots by meaning: fire from the warm colors, water from the blues, stone from the neutrals. Blend with `mix` and `alpha` from `common/Colors.js`, brighten with `Qt.lighter` where light burns brighter than any theme color (a flame's core, foam), and take a glint or sheen from `text`, the lightest color, never pure white. Speshell sets `theme` just after creating a part, before it draws; declare it as `property var theme: Colors.fallback`, Cosmos's palette by the same names, so colors read from it from the start. The stages below that carry a part's API declare it already.

**Stages.** Types in `common/` carry what parts of a kind share, so a part declares only its own:

- `LauncherStage`: the launcher transition's API, an `EffectClock` as `clock`, the panel captured as `panelTexture` while `capturing` (by default while it comes and goes), and the usual timing. While `active`, `enter` runs 0..1 over `enterTime`, once a reopen mid-exit has run `leave` back to 0; once not, `leave` runs 0..1 over `exitTime`, and `tailTime` after it ends, and while nothing is `lingering`, it emits `closingFinished()`. `advanced(dt)` follows each step, for the part's own.
- `WallpaperStage`: the wallpaper transition's API, `clock`, the old wallpaper captured once as `outgoingTexture`, and `finished()` once `clock.clock` reaches `duration`; progress is a binding on `clock.clock`.
- `Face`: a clock face drawn by one shader, which gets the time as uniforms: `area`, its size; `hourTurn`, `minuteTurn`, and `secondTurn`, from `ClockTime`; `ticking`, 1 while the second hand runs; `sinceTick`; and `time`. A face sets its colors and `fragmentShader`.
- `BackdropStage`: the backdrop's API, with `size` and `cBase` (`theme.bg`) as uniforms. A backdrop sets its other colors and `fragmentShader`.
- `KnobStage`: the knob's API, and `size`, the side of the thumb's square.
- `Particle`: a `Particles` delegate drawn by one shader, with `age`, `seed`, `kind`, and `size`, its width, as uniforms.

**Launcher transition.** Created when the launcher opens and destroyed after it hides. It fills the launcher's full-screen surface above the panel and receives:

| Property | Meaning |
|---|---|
| `panel` | The launcher panel. Capture it with a `ShaderEffectSource` (`hideSource: true`) to draw it yourself. |
| `panelRect` | The panel's geometry. It changes as the result list grows or shrinks. |
| `panelRadius` | The panel's corner radius. |
| `active` | `false` once the launcher closes; `true` again if it reopens during the exit. |
| `theme` | The active palette. |

Emit `closingFinished()` when the exit is done; Speshell hides the launcher anyway after 2.5 s at normal speed (longer at slower `launcherTransitionSpeed`). Input is ignored during the exit.

The lock and login screens play the same transition on their password card, the panel then: it comes in as the screen appears, plays round the card while it shows, and leaves once the password is accepted, the session unlocking or starting when it emits `closingFinished()`, or after the same timeout. The card is smaller than the launcher, about as wide as a panel and a few rows tall, so the transition must look right on any `panelRect`.

**Wallpaper transition.** Created once the new wallpaper has loaded, filling the screen above both images:

| Property | Meaning |
|---|---|
| `outgoing` | The old image, on top; at startup, the default wallpaper; and when a change cuts the last transition short, the frame that was on screen. Hide it (`hideSource: true`) and draw it going away. |
| `incoming` | The new image, already showing beneath. |
| `theme` | The active palette, already the new wallpaper's theme. |

Emit `finished()` when done; Speshell removes it after 5 s at normal speed otherwise. Without a wallpaper transition the old image fades out. The theme gallery plays it too, whenever it previews the theme, often several in a row, each over the last cut short; capture `outgoing` once, as it starts.

**Backdrop.** Painted over the theme's base color and clipped to each surface's rounded shape, behind the bar, its dropdowns, and the launcher; the panels and text sit on it. Speshell paints it at least 1050 px tall (`Theme.backdropHeight`) and shows its top, so a short surface such as the bar or the launcher gets the top band of the painting: keep the busy parts low, below where text sits on a tall dropdown, and the top calm enough for a 28 px bar across a whole screen. It receives `theme`. Speshell renders it once into a texture and redraws it only when its properties change, so it must not animate. Keep it within a few percent of `theme.bg` wherever text may land: it sits behind every panel, including the calendar and the notes.

**Interactions.** Small effects where the user's hand is on Speshell: dragging a slider, flipping a switch, picking something. Created over each screen's bar and its dropdown, above their content, and given no input. It receives `theme`, and Speshell calls its functions, with points and rects in its own coordinates:

| Function | Called when |
|---|---|
| `slide(point at, real dx)` | A slider's knob, centered at `at`, moved `dx` px under the user's drag or wheel. Called for each step of the move. |
| `release(point at)` | The user let go of a slider's knob. |
| `pick(rect area, point at)` | The user picked something: an audio device (its radio dot), a segment, a menu choice, a theme, a workspace, a bar button. `at` is where the pointer clicked, which may lie outside `area` (a device row clicked on its name picks its radio dot), or the middle of `area` for a keyboard pick or a menu choice; start the effect there, since a wide control's middle can be far from the pointer. |
| `toggle(rect area, bool on)` | The user turned a switch on or off; its thumb ends at the right end of `area` when on and the left when off. |

Keep each effect brief (under a second) and small around the control; the panel stays usable under it. Draw nothing and run nothing while idle: `common/Particles.qml` is a pool of short-lived particles whose clock runs only while one lives; `emit(kind, p)` starts one of a kind with a random `seed`, and `rnd(a, b)` picks a number for it. Its clock follows `[Appearance] controlEffectsSpeed`, and with that at 0 Speshell does not create interactions.

**Knob.** The thumb of Speshell's sliders and switches, filling the thumb's square; it may draw outside it. It receives `theme`, `pressed`, `hovered`, `checked` (a switch's state; always `true` on a slider), and `travel`, the thumb's position along its track in px, which moves only under the user's hand: roll or spin it by that. A knob that declares `property point pointer` is also told where the pointer is while it moves over the control, in the knob's own coordinates. A knob that declares `property rect switchArea` is told, on a switch, the whole switch in its own coordinates, so it can draw the switch's body as well as its thumb; it stays empty on a slider. Like the backdrop, it stays with transitions off, so animate it only while held or hovered.

**Clock.** The clock panel's face, filling a square of about 160 to 200 px, and the theme gallery's preview of the theme, up to 400 px, where it is created for a theme that is not yet in use. It receives `theme` and the time as `hours` (0–23), `minutes`, and `seconds`, which change once a second, and `running`, which is false in power saver: then show hours and minutes, no seconds, and keep still, since the face is redrawn only when the minute changes. `common/ClockTime.qml` turns them into what a face draws: each hand's turns from twelve, the hour and minute hands creeping with the time and the second hand ticking into each second over a fifth of a second; `clock`, the ambient time anything else moves by; and `sinceTick`, for anything that answers the tick. The face must read at a glance at its smallest: hour and minute hands told apart by length and weight, and the hours marked. Without a clock part, Speshell draws a plain dial in the theme's colors.


Speshell destroys a transition inside its finishing signal, so nothing may run after the emit. Take time from `EffectClock`, never from your own timers or `Date`. It ticks at the frame rate of the user's power mode (`[Power] mode`, exposed as `frameRate`: every frame the display shows at `maximum`, 60 Hz at `balanced`) and follows their speed for that kind of effect (`[Appearance] launcherTransitionSpeed`, `wallpaperTransitionSpeed`, or `controlEffectsSpeed`, exposed as `timeScale`; a clock face's runs at 1), so its `clock`, `simTime`, and `dt` already run fast or slow. Never assume a frame lasts 1/60 s: a simulation that steps once per frame should step by the time since its last step, as `fire/Flames.qml` does. With transitions off, or in power saver, Speshell does not create them; power saver also drops the interactions and the knob, keeping only the still backdrop, and a still clock face.

## Style

Effects draw in flat, anti-aliased color bands for a cel-shaded look, and shape the captured panel or outgoing wallpaper with a second shader. Ambient animation while the launcher is open stays outside the panel or is masked from it. Air sets the bar for polish: layered depth, small secondary particles, and organic randomness rather than regular, repeated shapes.

## Cost

`just bench` measures each theme's GPU time per frame at 1080p, phase by phase, and `just bench -a HEAD` compares it with the last commit. The 0.5 ms budget is for an RTX 3070; on another GPU, compare against a ref rather than the ms. Nothing runs while the launcher is hidden, the wallpaper is still, no control effect is playing, and the clock panel and the theme gallery are closed. The backdrop renders once when a surface first shows or the theme changes.

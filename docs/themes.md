# Themes

Open `!theme` or `!wallpaper` in the launcher. Type to filter, use the arrows
to preview, Enter to choose and Esc to go back.

## Customize a theme

Add images to `~/.config/speshell/themes/NAME/`. A built-in name extends that
theme’s wallpapers. A local `theme.ini` replaces the shipped file.

```ini
[Theme]
name = Sunset
description = Dusk over the sea
effects = fire

[Colors]
base = #1d1315
text = #f3e3d3
accent = #f0702f
```

Use a built-in theme ID or `none` for effects. See the [Cosmos palette](../shell/themes/cosmos/theme.ini)
for keys and defaults. An omitted accent follows `peach`.

On a palette change Speshell updates GTK’s color scheme and writes
`~/.local/share/speshell/palette.json`. With a matugen config it also runs
`matugen json`. Templates can use Speshell names (`{{colors.accent.default.hex}}`),
Material roles, base16, tints such as `green_30` and `{{mode}}`.

## Add a built-in theme

1. Put the palette and wallpapers in `shell/themes/NAME/`. Register the Rust
   module in [themes](../src/themes/mod.rs) and its effects in [Theme](../src/themes/fx/theme.rs).
2. Start with an existing lowercase painting shader in `src/themes/NAME/shaders/`.
   Render a draft with `WIDTH=1920 HEIGHT=1080 PAINT_OUT=~/.cache/speshell-explore/draft just paint NAME`.
   Run `just paint NAME` for the final JPEG. Commit both files.
3. Follow an existing theme for the clock, controls, launcher, backdrop and
   wallpaper. Keep text legible over the static backdrop. Test resizing the
   launcher, closing mid-animation and scrolling quickly through previews.

[build.rs](../build.rs) embeds GLSL and expands includes. Keep the std140 block
at binding 0 starting with `qt_Matrix` and `qt_Opacity`. Samplers start at 1.
Register custom vertex shaders in `fx::vertex_shader` and define `VERTEX_SHADER`
before includes. Use grids for particles and `Frame::draw_into` for shared
tables or low-resolution fields. Avoid per-pixel loops over every particle.

## Verify effects

Use an isolated GL shell and its private `SPESHELL_SOCKET`. Run
`speshell msg fx-shaders` to check shader pairs. Render fixed frames with
`speshell msg fx-check SCENE THEME out=DIR` for `clock`, `launcher`,
`wallpaper`, `controls`, `picks` or `paint`.

For local regression checks, replay `commands.txt` and `commands-controls.txt`
in `~/.cache/speshell-explore/ref/` with `out=` redirected to scratch. Use
`__EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/10_nvidia.json`
on the reference machine. Compare PNGs with `cmp`. Only intended changes may differ.

Target 0.5 ms of GPU time per frame at 1080p on the RTX 3070. Compare before
and after on other GPUs. Check `speshell msg frames` for unexpected idle redraws.

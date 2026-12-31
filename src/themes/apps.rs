//! The theme's colors for the other apps: palette.json, which matugen fills their templates from.

use std::process::Stdio;

use serde_json::{Map, Value, json};
use slint::Color;

use super::palette::{Palette, WHITE, contrast, hex, mix, readable, readable_on};
use crate::core::{self, Coalesce, launch, paths};
use crate::notifications::{self, Weight};

thread_local! {
    static EXPORTING: Coalesce = Coalesce::default();
}

/// Gives the apps the active theme's colors.
pub(super) fn export() {
    EXPORTING.with(|e| {
        e.run(async || {
            let (text, dark) = colors(&super::active().palette);
            if let Err(e) = write(&text, dark).await {
                notifications::notice("app-themes", "Apps did not take the theme", &e, Weight::Usual);
            }
        });
    });
}

async fn write(text: &str, dark: bool) -> Result<(), String> {
    let path = paths::data_dir().join("palette.json");
    if std::fs::read_to_string(&path).is_ok_and(|t| t.trim_end_matches('\n') == text) {
        return Ok(());
    }
    let next = path.with_extension("json.next");
    std::fs::create_dir_all(paths::data_dir()).and_then(|()| std::fs::write(&next, format!("{text}\n"))).map_err(|e| e.to_string())?;
    let mode = if dark { "dark" } else { "light" };
    if launch::has_command("gsettings") {
        let _ = core::command("gsettings").args(["set", "org.gnome.desktop.interface", "color-scheme", &format!("prefer-{mode}")]).status().await;
    }
    let config_home = paths::config_home();
    if config_home.join("matugen/config.toml").is_file() && launch::has_command("matugen") {
        let out = core::command("matugen")
            .arg("json")
            .arg(&next)
            .args(["-m", mode, "-q"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            let _ = std::fs::remove_file(&next);
            let errors = strip_escapes(String::from_utf8_lossy(&out.stderr).trim());
            return Err(if errors.is_empty() { format!("matugen exited with {}", out.status.code().unwrap_or(-1)) } else { errors });
        }
    }
    std::fs::rename(&next, &path).map_err(|e| e.to_string())?;
    eprintln!("speshell: palette.json: {mode}");
    Ok(())
}

fn strip_escapes(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            while chars.next().is_some_and(|c| c.is_ascii_digit() || c == ';') {}
        } else {
            out.push(c);
        }
    }
    out
}

/// Named colors, tints, Material roles and base16, as matugen reads them, and whether they are dark.
fn colors(p: &Palette) -> (String, bool) {
    let dark = !p.is_light();
    let deep = if dark { p.crust } else { p.text };
    let bright = if dark { p.text } else { p.base };
    // Apps write in the hues, which on a light panel only read once deepened.
    let hue = |c: Color| if dark { c } else { readable(c, p.base, p.text) };
    let slot = |c: Color| json!({ "default": { "color": hex(c) }, "dark": { "color": hex(c) }, "light": { "color": hex(c) } });

    let mut colors: Map<String, Value> = p.colors().map(|(name, c)| (name.into(), slot(c))).collect();
    let mut set = |name: String, c: Color| colors.insert(name, slot(c));
    for (name, hue) in p.colors() {
        if ["red", "peach", "yellow", "green", "teal", "sky", "blue", "pink", "accent"].contains(&name) {
            for percent in [15, 30, 50] {
                set(format!("{name}_{percent}"), mix(p.base, hue, percent as f32 / 100.0));
            }
        }
    }
    for (role, c) in [
        // Chromium darkens a tab strip that a white tab wouldn't show on, and turns cream orange.
        ("frame", if contrast(p.base, WHITE) < 1.3 { p.surface0 } else { p.base }),
        ("source_color", p.accent),
        ("surface_tint", p.accent),
        ("background", p.base),
        ("surface", p.base),
        ("surface_dim", p.base),
        ("surface_bright", p.surface1),
        ("surface_container_lowest", p.crust),
        ("surface_container_low", p.mantle),
        ("surface_container", p.surface0),
        ("surface_container_high", p.surface1),
        ("surface_container_highest", p.surface2),
        ("surface_variant", p.surface0),
        ("on_background", p.text),
        ("on_surface", p.text),
        ("on_surface_variant", p.subtext0),
        ("outline", p.overlay0),
        ("outline_variant", p.surface1),
        ("inverse_surface", p.text),
        ("inverse_on_surface", p.base),
        ("inverse_primary", mix(p.accent, deep, 0.4)),
        ("shadow", Color::from_rgb_u8(0, 0, 0)),
        ("scrim", Color::from_rgb_u8(0, 0, 0)),
    ] {
        set(role.into(), c);
    }
    for (role, fill) in [("primary", p.accent), ("secondary", p.blue), ("tertiary", p.pink), ("error", p.red)] {
        set(role.into(), fill);
        set(format!("on_{role}"), readable_on(fill, bright, deep));
        set(format!("{role}_container"), mix(p.base, fill, 0.3));
        set(format!("on_{role}_container"), p.text);
        if role != "error" {
            set(format!("{role}_fixed"), mix(fill, p.text, 0.6));
            set(format!("{role}_fixed_dim"), mix(fill, p.text, 0.3));
            set(format!("on_{role}_fixed"), deep);
            set(format!("on_{role}_fixed_variant"), mix(deep, fill, 0.4));
        }
    }
    let base16 = [
        p.base,
        p.mantle,
        p.surface0,
        p.surface1,
        p.surface2,
        p.text,
        p.rosewater,
        p.subtext1,
        hue(p.red),
        hue(p.peach),
        hue(p.yellow),
        hue(p.green),
        hue(p.teal),
        hue(p.blue),
        hue(p.pink),
        hue(p.accent),
    ];
    let base16: Map<String, Value> = base16.iter().enumerate().map(|(i, c)| (format!("base0{i:x}"), slot(*c))).collect();
    let root = json!({ "mode": if dark { "dark" } else { "light" }, "is_dark_mode": dark, "colors": colors, "base16": base16 });
    (serde_json::to_string_pretty(&root).unwrap_or_default(), dark)
}

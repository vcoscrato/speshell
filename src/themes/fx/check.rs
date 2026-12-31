//! What `msg` can ask of the effects: whether their shaders build (`fx-shaders`), the GL renderer (`gl`), and
//! pictures (`fx-check`), of paintings and scenes in the builds that have them.

use glow::HasContext;

use crate::themes::fx::{Theme, gpu};

/// The GL renderer and version the shell drew with.
pub fn renderer() -> String {
    crate::platform::gl::make_current();
    let gl = &gpu().gl;
    unsafe { format!("{} | {}", gl.get_parameter_string(glow::RENDERER), gl.get_parameter_string(glow::VERSION)) }
}

/// Builds every theme's effect shaders on this driver.
pub fn all_shaders() -> String {
    crate::platform::gl::make_current();
    let (gpu, start) = (gpu(), std::time::Instant::now());
    let shaders: std::collections::BTreeMap<&str, _> = Theme::ALL.iter().flat_map(|t| t.shaders()).map(|s| (s.name, gpu.program(s).is_some())).collect();
    let failed: Vec<&str> = shaders.iter().filter(|s| !s.1).map(|s| *s.0).collect();
    gpu.collect();
    format!("{} built in {:?}; failed: {failed:?}", shaders.len() - failed.len(), start.elapsed())
}

/// Runs `fx-check SCENE THEME out=DIR [key=value ...]`.
#[cfg(feature = "paint")]
pub fn run(args: &str) -> String {
    draw(args).unwrap_or_else(|e| format!("error: {e}"))
}

#[cfg(not(feature = "paint"))]
pub fn run(_: &str) -> String {
    "error: fx-check needs a build with the feature paint, or diagnostics".into()
}

#[cfg(feature = "paint")]
fn draw(args: &str) -> Result<String, String> {
    if !crate::themes::effects_can_draw() {
        return Err("effects need desktop GL".into());
    }
    let mut words = args.split_whitespace();
    let (Some(scene), Some(theme)) = (words.next(), words.next()) else {
        return Err("usage: fx-check SCENE THEME out=DIR [key=value ...]".into());
    };
    let theme = Theme::named(theme).ok_or_else(|| format!("unknown theme {theme}"))?;
    let opts: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
    let get = |k: &str| opts.iter().find(|o| o.0 == k).map(|o| o.1);
    match scene {
        "paint" => super::painting::run(theme, get),
        #[cfg(feature = "diagnostics")]
        _ => super::scenes::run(scene, theme, get),
        #[cfg(not(feature = "diagnostics"))]
        _ => Err(format!("a build without the feature diagnostics has no scene {scene}")),
    }
}

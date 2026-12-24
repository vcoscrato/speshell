//! Starting apps, which are the page's.
use std::path::Path;

use super::compositor;
use crate::platform::host;

pub fn run(_: &str, argv: &[String], _: Option<&str>) {
    host().run(&compositor::focused_output(), argv.to_vec());
}

/// The programs here: those `desktop` answers for.
pub fn has_command(name: &str) -> bool {
    matches!(name, "curl" | "wtype" | "speshell-system" | "terminal")
}

pub fn in_terminal(name: &str, args: &[String], dir: Option<&str>) {
    let argv: Vec<String> = std::iter::once("terminal".to_string()).chain(args.iter().cloned()).collect();
    run(name, &argv, dir);
}

pub fn edit(path: &Path) {
    run("editor", &["editor".into(), path.display().to_string()], None);
}

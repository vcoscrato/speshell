use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    slint_build::compile_with_config("src/main.slint", slint_build::CompilerConfiguration::new().with_style("fluent".into())).unwrap();
    shaders();
    version();
}

// The shaders, embedded with their includes inlined: each theme's (its effects, PascalCase,
// and its paintings, lowercase) from src/themes/<theme>/shaders as "<theme>/<file>", and the
// effects layer's own (Qt's default vertex shader, the un-premultiply pass) from
// src/themes/fx/shaders by file name.
fn shaders() {
    let themes = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/themes");
    let is_shader = |name: &str| name.ends_with(".frag") || name.ends_with(".vert");
    let mut entries = Vec::new();
    for dir in std::fs::read_dir(&themes).unwrap().flatten() {
        let shaders = dir.path().join("shaders");
        if !shaders.is_dir() {
            continue;
        }
        println!("cargo:rerun-if-changed={}", shaders.display());
        let theme = dir.file_name().to_string_lossy().into_owned();
        for f in std::fs::read_dir(&shaders).unwrap().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if is_shader(&name) && (name != "rect.frag" || cfg!(feature = "diagnostics")) {
                let key = if theme == "fx" { name } else { format!("{theme}/{name}") };
                entries.push((key, inline(&f.path())));
            }
        }
    }
    entries.sort();
    let mut out = String::from("pub static SHADERS: &[(&str, &str)] = &[\n");
    for (name, src) in entries {
        writeln!(out, "    ({name:?}, {src:?}),").unwrap();
    }
    out.push_str("];\n");
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("fx_shaders.rs"), out).unwrap();
}

fn inline(path: &Path) -> String {
    println!("cargo:rerun-if-changed={}", path.display());
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut out = String::new();
    for line in src.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("#include") {
            let file = rest.trim().trim_matches('"');
            out.push_str(&inline(&path.parent().unwrap().join(file)));
        } else if !line.contains("GL_GOOGLE_include_directive") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

// SPESHELL_VERSION: the revision built, as the package's pkgver names it (r<commits>.g<hash>),
// for Relaunch and config errors. Source bundles carry the revision in Cargo config.
fn version() {
    println!("cargo:rerun-if-env-changed=SPESHELL_REVISION");
    if let Ok(version) = std::env::var("SPESHELL_REVISION") {
        println!("cargo:rustc-env=SPESHELL_VERSION={version}");
        return;
    }
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(std::env::var("CARGO_MANIFEST_DIR").unwrap()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let revision = git(&["rev-list", "--count", "HEAD"]).zip(git(&["rev-parse", "--short=7", "HEAD"]));
    let version = revision.map_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap(), |(count, hash)| format!("r{count}.g{hash}"));
    println!("cargo:rustc-env=SPESHELL_VERSION={version}");
    // Built again when HEAD moves: its file, and the branch it names.
    for path in ["HEAD", "refs/heads"].into_iter().filter_map(|p| git(&["rev-parse", "--path-format=absolute", "--git-path", p])) {
        println!("cargo:rerun-if-changed={path}");
    }
}

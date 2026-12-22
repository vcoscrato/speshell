use std::process::Command;

fn main() {
    slint_build::compile_with_config("src/main.slint", slint_build::CompilerConfiguration::new().with_style("fluent".into())).unwrap();
    version();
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

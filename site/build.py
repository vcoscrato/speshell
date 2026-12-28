#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["fonttools==4.69.1", "markdown==3.11.5"]
# ///
"""Builds the website into a folder.

Its desktop is the shell itself, compiled for the browser: the shell's sources, with the files in
`shell/src` in place of those that reach the system, and `RULES` for the few lines in the others
that do. A rule that no longer fits stops the build.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).parent
ROOT = HERE.parent
SOURCE = "https://github.com/vcoscrato/speshell"
WORK = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "site"
CRATE = WORK / "crate"

FONTS = Path("/usr/share/fonts/noto")
# Latin, Greek and Cyrillic, punctuation, arrows, and the keys' signs.
LETTERS = "U+20-7E,U+A0-17F,U+192,U+2C6-2DD,U+370-3FF,U+400-45F,U+2000-206F,U+20A0-20BF,U+2100-214F,U+2190-21FF,U+2200-22FF,U+2300-23FF"

# What std's paths ask the disk on their own, which `os` answers under another name.
DISK = re.compile(r"\.(is_file|is_dir|is_absolute|exists|symlink_metadata|canonicalize|metadata)\(\)")

# File, what is there, and what a page has instead.
RULES = [
    # lib.rs has the rest of what starts the shell here.
    ("main.rs", re.compile(r"^(//!.*\n)+"), ""),
    ("main.rs", "mod greeter;\n", ""),
    ("main.rs", re.compile(r"\nfn main\(\) \{\n.*?\n\}\n", re.S), ""),
    ("core/bus.rs", "shared(&SESSION, Builder::session)", "shared(&SESSION, crate::desktop::bus::connect)"),
    ("core/bus.rs", "shared(&SYSTEM, Builder::system)", "shared(&SYSTEM, crate::desktop::bus::connect)"),
    # logind's hold on sleep, which is a file descriptor.
    ("power/session.rs", "zvariant::{OwnedFd, ", "zvariant::{OwnedValue as OwnedFd, "),
    # Its pictures come over the network.
    (
        "themes/skies.rs",
        '    windows::publish("theme.skies", move |w| w.global::<crate::Skies>().set_worn(name.clone()));',
        "    let paths: Vec<_> = WORN.with_borrow(|worn| worn.paths.values().cloned().collect());\n"
        "    let _ = slint::spawn_local(async move {\n"
        "        crate::core::pictures::bring(paths).await;\n"
        '        windows::publish("theme.skies", move |w| w.global::<crate::Skies>().set_worn(name.clone()));\n'
        "    });",
    ),
]

# Crates that know only of real computers, and what makes them fit a page.
CRATES = {
    "zbus": [
        (
            "Cargo.toml",
            re.compile(r"(?ms)^\[dependencies\.async-io\]\n.*?(?=^\[)"),
            '[dependencies.async-io]\npackage = "os"\npath = "../os"\noptional = true\n\n',
        ),
        ("Cargo.toml", re.compile(r"(?ms)^\[dependencies\.(async-process|blocking)\]\n.*?(?=^\[)"), ""),
        ("Cargo.toml", '    "async-process",\n    "blocking",\n', ""),
        (
            "src/abstractions/executor.rs",
            "Self::from_async_io(blocking::unblock(f))",
            'panic!("{}", std::any::type_name_of_val(&f))',
        ),
        ("src/connection/handshake/mod.rs", re.compile(r"(?s)(let id = \{).*?(\n    \};)"), r"\1 String::new()\2"),
        # Its own half of a pair of sockets is all that ever asks.
        (
            "src/connection/handshake/server.rs",
            re.compile(r"(?s)(let auth_ok = )\{.*?\n        \};"),
            r"\1sasl_id.is_empty();",
        ),
        ("src/connection/builder.rs", '#[cfg(any(unix, not(feature = "tokio")))]', "#[cfg(unix)]"),
        ("src/fdo/peer.rs", "        get_platform_machine_id()\n", "        Ok(String::new())\n"),
        # Only a socket that is given to it leads anywhere.
        (
            "src/address/mod.rs",
            re.compile(r"            _ => \{\n"),
            "            _ => {\n                return Err(Error::Unsupported);\n",
        ),
        (
            "src/address/transport/mod.rs",
            re.compile(
                r"(?s)(async fn connect\(self, address: Address\) -> Result<Stream> \{).*?(\n    \}\n\n    // Helper for)"
            ),
            r"\1 Err(Error::Address(address.to_string()))\2",
        ),
        (
            "src/address/transport/mod.rs",
            re.compile(r'(?s)#\[cfg\(feature = "async-io"\)\]\nfn unix_stream_to_async_io.*?\n\}\n'),
            "",
        ),
    ],
    "pulseaudio": [
        ("Cargo.toml", re.compile(r"(?ms)^\[dependencies\.(mio|futures)\]\n.*?(?=^\[)"), ""),
        ("src/lib.rs", re.compile(r"(?m)^(mod client;|pub use client::\*;)\n"), ""),
    ],
}


def run(*command, **options):
    subprocess.run([str(c) for c in command], check=True, **options)


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True, cwd=ROOT).stdout.strip()


def check_tools():
    """Says at once what is missing, not halfway through."""
    missing = [tool for tool in ("cargo", "rustc", "magick") if not shutil.which(tool)]
    if not FONTS.is_dir():
        missing.append("noto-fonts")
    if "rustc" not in missing:
        target = output("rustc", "--print", "target-libdir", "--target", "wasm32-unknown-unknown")
        if not Path(target).is_dir():
            missing.append("Rust's wasm32-unknown-unknown target")
    if missing:
        raise SystemExit(f"The website can't be built without: {', '.join(missing)}")


def put(path, data):
    """Writes a file unless it has that already, so that cargo builds only what changed."""
    data = data.encode() if isinstance(data, str) else data
    if not path.is_file() or path.read_bytes() != data:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def change(text, there, instead, file):
    pattern = there if isinstance(there, re.Pattern) else re.compile(re.escape(there))
    found = len(pattern.findall(text))
    if not found or (found > 1 and there is not pattern):
        raise SystemExit(f"{file}: a rule fits {found} times: {pattern.pattern}")
    return pattern.sub(instead if there is pattern else lambda _: instead, text)


def check_sources(wanted, folder, rules):
    """A renamed file would otherwise silently skip every rule for it."""
    for file, _, _ in rules:
        if f"{folder}/{file}" not in wanted:
            raise SystemExit(f"Missing source for website rule: {folder}/{file}")


def fit(name, text):
    for file, there, instead in RULES:
        if file == name:
            text = change(text, there, instead, f"src/{file}")
    if not name.endswith(".rs"):
        return text
    text, disk = DISK.subn(r".web_\1()", text)
    return text + ("\nuse std::WebPath as _;\n" if disk else "")


def borrow(wanted):
    """Puts copies of the CRATES beside the shell's, at the versions it has."""
    packages = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    for name, rules in CRATES.items():
        folder = Path(next(p["manifest_path"] for p in packages if p["name"] == name)).parent
        for path in [folder / "Cargo.toml", folder / "README.md", *(folder / "src").rglob("*.rs")]:
            text, file = path.read_text(), str(path.relative_to(folder))
            for there, instead in (rule[1:] for rule in rules if rule[0] == file):
                text = change(text, there, instead, f"{name}/{file}")
            wanted[f"{name}/{file}"] = (("#![allow(warnings)]\n" if file == "src/lib.rs" else "") + text).encode()
        check_sources(wanted, name, rules)


def assemble():
    """Lays the crate out: the shell's sources, the site's over them."""
    wanted = {}
    for path in (ROOT / "src").rglob("*"):
        name = str(path.relative_to(ROOT / "src"))
        if path.is_file() and not name.startswith("greeter/"):
            wanted[f"src/{name}"] = (
                fit(name, path.read_text()) if path.suffix in {".rs", ".slint"} else path.read_bytes()
            )
    check_sources(wanted, "src", RULES)
    for path in (HERE / "shell").rglob("*"):
        if path.is_file():
            wanted[str(path.relative_to(HERE / "shell"))] = path.read_bytes()
    # The shell's modules and how it starts are as its main.rs has them.
    wanted["src/lib.rs"] = wanted["src/lib.rs"].replace(b'include!("main.rs");\n', wanted.pop("src/main.rs").encode())
    wanted["build.rs"] = (ROOT / "build.rs").read_bytes()
    for path in (ROOT / "shell").glob("**/*.ini"):  # The defaults the shell has within it.
        wanted[str(path.relative_to(ROOT))] = path.read_bytes()
    borrow(wanted)
    for path in CRATE.rglob("*"):
        if path.is_file() and str(path.relative_to(CRATE)) not in wanted and path.name != "Cargo.lock":
            path.unlink()
    for name, data in wanted.items():
        put(CRATE / name, data)


def cargo(*command):
    """Runs cargo for the browser's shell."""
    assemble()
    count, commit = output("git", "rev-list", "--count", "HEAD"), output("git", "rev-parse", "--short=7", "HEAD")
    # What is published names no folder of whoever builds it.
    flags = f"{os.environ.get('RUSTFLAGS', '')} --remap-path-prefix={Path.home()}=~".strip()
    env = os.environ | {
        "CARGO_TARGET_DIR": str(WORK / "cargo"),
        "SPESHELL_REVISION": f"r{count}.g{commit}",
        "RUSTFLAGS": flags,
        "SPESHELL_DIR": "/speshell",
    }
    run("cargo", *command, "--locked", "--target", "wasm32-unknown-unknown", cwd=CRATE, env=env)


def wasm_bindgen():
    """The tool at the version the site's code has, as no other fits. It is built once for each."""
    lock = (HERE / "shell/Cargo.lock").read_text()
    version = re.search(r'name = "wasm-bindgen"\nversion = "(.+)"', lock)[1]
    folder = WORK / f"wasm-bindgen-{version}"
    if not (folder / "bin/wasm-bindgen").is_file():
        package = f"wasm-bindgen-cli@{version}"
        run("cargo", "install", "--quiet", "--locked", "--root", folder, "--target-dir", WORK / "cargo", package)
    return folder / "bin/wasm-bindgen"


def compile_shell(out, dev):
    cargo("build", *([] if dev else ["--release"]))
    built = WORK / "cargo/wasm32-unknown-unknown" / ("debug" if dev else "release") / "speshell_web.wasm"
    slim = [] if dev else ["--remove-name-section", "--remove-producers-section"]
    run(
        wasm_bindgen(),
        "--target",
        "web",
        "--no-typescript",
        *slim,
        "--out-name",
        "shell",
        "--out-dir",
        out / "shell",
        built,
    )
    if not dev and str(Path.home()).encode() in (out / "shell/shell_bg.wasm").read_bytes():
        raise SystemExit("The shell has the path of a folder of yours in it.")


def subset(name, out, characters):
    """A font with only the characters the site can show."""
    if out.is_file():
        return
    out.parent.mkdir(parents=True, exist_ok=True)
    features = "--layout-features=kern,liga,tnum,mark,mkmk,ccmp,locl"
    run(
        sys.executable,
        "-m",
        "fontTools.subset",
        FONTS / name,
        f"--unicodes={characters}",
        features,
        "--no-hinting",
        f"--output-file={out}",
    )


def picture(path, out, size, quality):
    """A copy of a picture no wider than `size`, made once."""
    if not out.is_file() or out.stat().st_mtime < path.stat().st_mtime:
        out.parent.mkdir(parents=True, exist_ok=True)
        run(
            "magick",
            path,
            "-resize",
            f"{size}x>",
            "-sampling-factor",
            "4:2:0",
            "-quality",
            quality,
            "-interlace",
            "JPEG",
            out,
        )


def furnish(out):
    """The files of the computer in the page: texts in one list, pictures for the browser to fetch."""
    files = []
    for path in sorted((HERE / "desktop").rglob("*")):
        if path.is_file():
            files.append(["/" + str(path.relative_to(HERE / "desktop")), path.read_text()])
    themes = ROOT / "shell/themes"
    for path in sorted(themes.rglob("*")):
        name = path.relative_to(ROOT / "shell")
        if path.suffix == ".ini":
            files.append([f"/speshell/{name}", path.read_text()])
        elif path.suffix == ".jpg":
            files.append([f"/speshell/{name}", ""])
            whole = out / "speshell" / name
            if "skies" in path.parts:
                put(whole, path.read_bytes())
            else:
                picture(path, whole, 2560, 82)
                picture(path, whole.with_suffix(".small.jpg"), 800, 78)
    put(out / "shell/files.json", json.dumps(files, ensure_ascii=False, separators=(",", ":")))
    for name in ("NotoSans-Regular", "NotoSans-Medium", "NotoSans-Bold", "NotoSans-Italic", "NotoSansMono-Regular"):
        subset(f"{name}.ttf", out / "fonts" / f"{name}.ttf", LETTERS)


def palette():
    """Cosmos's colors as style variables, for the page to start in."""
    lines = (ROOT / "shell/themes/cosmos/theme.ini").read_text().splitlines()
    colors = dict(re.findall(r"^(\w+)\s*=\s*(#[0-9a-f]{6})", "\n".join(lines), re.M))
    colors.setdefault("accent", colors["peach"])
    colors.setdefault("highlight", colors["accent"])
    colors.setdefault("mark", colors["sky"])
    return "\n".join(f"  --{name}: {color};" for name, color in colors.items())


def themes():
    """A button for each theme, Cosmos's first as the page wears it."""
    buttons = []
    for emblem in sorted((ROOT / "src/themes").glob("*/emblem.svg"), key=lambda e: (e.parent.name != "cosmos", e)):
        theme = emblem.parent.name
        name = re.search(r"(?m)^name\s*=\s*(.+)$", (ROOT / f"shell/themes/{theme}/theme.ini").read_text())[1]
        picture = f'<img src="themes/{theme}.svg" alt="" width="22" height="22">'
        buttons.append(
            f'<button type="button" data-theme-id="{theme}" aria-label="{name}" title="{name}">{picture}</button>'
        )
    return "".join(buttons)


def memory():
    """What the shell takes at rest, in MiB, as last measured on a desktop."""
    measured = re.search(r"(?m)^\| Idle PSS \(MiB\) \|.*\| ([\d.]+) \|$", (ROOT / "benchmarks/README.md").read_text())
    return str(round(float(measured[1])))


def documentation(readme):
    """The README as a page, with its parts listed beside it."""
    import markdown

    text = readme[readme.index("## Install") :]
    text = text[: text.index("## Development")] if "## Development" in text else text
    text = re.sub(r"\]\((?!https?:|#)([^)]+)\)", rf"]({SOURCE}/blob/main/\1)", text)
    page = markdown.Markdown(extensions=["tables", "fenced_code", "toc"])
    body = page.convert(text)
    links = [f'<a href="#{part["id"]}">{part["name"]}</a>' for part in page.toc_tokens]
    return body, "\n".join(links)


def pages(out):
    for path in (HERE / "page").iterdir():
        if path.suffix in {".js", ".css"}:
            put(out / path.name, path.read_text().replace("@COLORS@", palette()).replace("@MEMORY@", memory()))
    readme = (ROOT / "README.md").read_text()
    page = (HERE / "page/index.html").read_text()
    put(out / "index.html", page.replace("@THEMES@", themes()).replace("@MEMORY@", memory()))
    body, links = documentation(readme)
    put(out / "docs.html", (HERE / "page/docs.html").read_text().replace("@LINKS@", links).replace("@BODY@", body))
    for emblem in (ROOT / "src/themes").glob("*/emblem.svg"):
        put(out / f"themes/{emblem.parent.name}.svg", emblem.read_bytes())
    for still in (HERE / "page/pictures").glob("*.jpg"):
        put(out / "pictures" / still.name, still.read_bytes())


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("out", nargs="?", type=Path, default=WORK / "out", help="where the site goes")
    parser.add_argument("--check", action="store_true", help="only see whether the shell still compiles for it")
    parser.add_argument("--dev", action="store_true", help="build the shell quickly, and big")
    parser.add_argument("--pages", action="store_true", help="only the pages and files, with the shell built before")
    parser.add_argument("--serve", action="store_true", help="then show it at http://localhost:8080")
    args = parser.parse_args()
    if args.check:
        return cargo("check", "--quiet")
    check_tools()
    args.out.mkdir(parents=True, exist_ok=True)
    furnish(args.out)
    pages(args.out)
    if not args.pages:
        compile_shell(args.out, args.dev)
    if args.serve:
        run(sys.executable, "-m", "http.server", "--bind", "127.0.0.1", "--directory", args.out, "8080")
    print(args.out)


if __name__ == "__main__":
    main()

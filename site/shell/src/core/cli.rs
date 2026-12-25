//! What a terminal has after `speshell`.
use super::ipc;

pub fn answer(line: &str) -> String {
    let line = line.trim();
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    let public = || ipc::COMMANDS.iter().filter_map(|c| Some((c, c.alone?)));
    match (name, public().find(|(c, _)| c.name == name)) {
        ("msg", _) => ipc::dispatch(rest),
        ("" | "help", _) => public().map(|(c, _)| format!("speshell {} {}", c.name, c.usage).trim_end().to_string()).collect::<Vec<_>>().join("\n"),
        (_, Some((_, alone))) => ipc::dispatch(format!("{name} {}", if rest.is_empty() { alone } else { rest }).trim_end()),
        _ => format!("speshell: unknown command: {name}"),
    }
}

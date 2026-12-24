//! The shell's shared services that a page has a use for.
pub mod compositor;
pub mod config_error;
pub mod desktop;
pub mod files;
pub mod icon_theme;
pub mod ipc;
pub mod launch;
pub mod paths;
mod process;
pub mod settings;
mod tasks;
pub mod watch;
pub mod windows;

pub use process::command;
pub use tasks::{Coalesce, Listeners, Task, all, spawn, within};

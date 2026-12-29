//! Shared shell services and event-loop helpers.
pub mod behind;
pub mod bus;
pub mod cli;
pub mod compositor;
pub mod config_error;
pub mod desktop;
pub mod files;
pub mod http;
pub mod icon_theme;
pub mod ipc;
pub mod launch;
pub mod paths;
pub mod pictures;
pub mod pipewire;
mod process;
pub mod settings;
mod tasks;
pub mod watch;
pub mod windows;

pub use process::{adopt, command, exited, pss_kb, with_pdeathsig, writer};
pub use tasks::{Coalesce, Listeners, Task, all, spawn, within};

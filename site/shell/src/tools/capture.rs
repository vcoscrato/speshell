//! A page can't see the screen, so its tools only say what they would do.
use std::io;

use super::Tool;
use crate::notifications;

pub(super) async fn run(tool: Tool, _: bool) -> io::Result<()> {
    let there = if tool == Tool::Clip { "this would keep its last 30 seconds, for you to save." } else { "you would now select an area." };
    notifications::toast(tool.spec().title, &format!("A web page can’t see your screen. On your computer, {there}"), &[], None);
    Ok(())
}

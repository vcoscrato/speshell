//! A page can't see the screen, so its tools only say what they would do.
use std::io;

use super::Tool;
use crate::notifications;

pub(super) async fn run(tool: Tool, _: bool) -> io::Result<()> {
    notifications::toast(tool.spec().title, "A web page can’t see your screen. On your computer, you would now select an area.", &[], None);
    Ok(())
}

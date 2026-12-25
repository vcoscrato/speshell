//! A page can't see the screen, so its tools only say what they would do.
use std::io;

use crate::notifications;

pub(super) async fn run(id: &str, _: &str) -> io::Result<()> {
    let title = super::rows().into_iter().find(|t| t.id == id).map_or("", |t| t.title);
    notifications::toast(title, "A web page can’t see your screen. On your computer, you would now select an area.", &[], None);
    Ok(())
}

//! Mouse cursors: maps Slint's internal `MouseCursorInner` to `CursorIcon`, which
//! `ThemedPointer` applies via `wp_cursor_shape_v1` or falls back to an XCursor theme
//! over `wl_cursor` (`XCURSOR_THEME` / `XCURSOR_SIZE` / `"default"`).

use std::{env, path::PathBuf};

use i_slint_core::{
    cursor::{MouseCursorHandling, MouseCursorInner},
    items::BuiltInMouseCursor,
};
use smithay_client_toolkit::seat::pointer::{CursorIcon, PointerThemeError, ThemedPointer};
use wayland_client::Connection;

/// What the platform should display for the pointer on a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cursor {
    Icon(CursorIcon),
    Hidden,
}

impl Default for Cursor {
    fn default() -> Self {
        Self::Icon(CursorIcon::Default)
    }
}

/// Converts Slint's requested cursor into what the Wayland pointer should show and
/// how Slint should handle it.
pub(super) fn map(cursor: MouseCursorInner) -> (Cursor, MouseCursorHandling) {
    match cursor {
        MouseCursorInner::CustomMouseCursor { image, hotspot_x, hotspot_y } => (Cursor::Hidden, MouseCursorHandling::Render { image, hotspot_x, hotspot_y }),
        MouseCursorInner::BuiltIn(BuiltInMouseCursor::None) => (Cursor::Hidden, MouseCursorHandling::Platform),
        MouseCursorInner::BuiltIn(c) => (Cursor::Icon(to_icon(c)), MouseCursorHandling::Platform),
        _ => (Cursor::Icon(CursorIcon::Default), MouseCursorHandling::Platform),
    }
}

fn to_icon(cursor: BuiltInMouseCursor) -> CursorIcon {
    match cursor {
        BuiltInMouseCursor::Default | BuiltInMouseCursor::None => CursorIcon::Default,
        BuiltInMouseCursor::Help => CursorIcon::Help,
        BuiltInMouseCursor::Pointer => CursorIcon::Pointer,
        BuiltInMouseCursor::Progress => CursorIcon::Progress,
        BuiltInMouseCursor::Wait => CursorIcon::Wait,
        BuiltInMouseCursor::Crosshair => CursorIcon::Crosshair,
        BuiltInMouseCursor::Text => CursorIcon::Text,
        BuiltInMouseCursor::Alias => CursorIcon::Alias,
        BuiltInMouseCursor::Copy => CursorIcon::Copy,
        BuiltInMouseCursor::Move => CursorIcon::Move,
        BuiltInMouseCursor::NoDrop => CursorIcon::NoDrop,
        BuiltInMouseCursor::NotAllowed => CursorIcon::NotAllowed,
        BuiltInMouseCursor::Grab => CursorIcon::Grab,
        BuiltInMouseCursor::Grabbing => CursorIcon::Grabbing,
        BuiltInMouseCursor::ColResize => CursorIcon::ColResize,
        BuiltInMouseCursor::RowResize => CursorIcon::RowResize,
        BuiltInMouseCursor::NResize => CursorIcon::NResize,
        BuiltInMouseCursor::EResize => CursorIcon::EResize,
        BuiltInMouseCursor::SResize => CursorIcon::SResize,
        BuiltInMouseCursor::WResize => CursorIcon::WResize,
        BuiltInMouseCursor::NeResize => CursorIcon::NeResize,
        BuiltInMouseCursor::NwResize => CursorIcon::NwResize,
        BuiltInMouseCursor::SeResize => CursorIcon::SeResize,
        BuiltInMouseCursor::SwResize => CursorIcon::SwResize,
        BuiltInMouseCursor::EwResize => CursorIcon::EwResize,
        BuiltInMouseCursor::NsResize => CursorIcon::NsResize,
        BuiltInMouseCursor::NeswResize => CursorIcon::NeswResize,
        BuiltInMouseCursor::NwseResize => CursorIcon::NwseResize,
        _ => CursorIcon::Default,
    }
}

/// Applies `cursor` through `ThemedPointer` (`wp_cursor_shape_v1`, or `wl_cursor` theme
/// fallback). If a non-default icon is missing from the XCursor theme, falls back to the
/// default arrow.
pub(super) fn apply(pointer: &ThemedPointer<()>, conn: &Connection, cursor: Cursor) {
    match cursor {
        Cursor::Hidden => {
            let _ = pointer.hide_cursor();
        }
        Cursor::Icon(icon) => {
            if let Err(PointerThemeError::CursorNotFound) = pointer.set_cursor(conn, icon)
                && icon != CursorIcon::Default
            {
                let _ = pointer.set_cursor(conn, CursorIcon::Default);
            }
        }
    }
}

/// Resolves `(theme_name, size)` from `XCURSOR_THEME` and `XCURSOR_SIZE`, falling back
/// to `"default"` if `XCURSOR_THEME` is unset, empty, or missing on disk, and to 24 px
/// if `XCURSOR_SIZE` is unset or invalid.
pub(super) fn theme_spec() -> (String, u32) {
    let size = env::var("XCURSOR_SIZE").ok().and_then(|s| s.parse::<u32>().ok()).filter(|&n| n > 0).unwrap_or(24);
    let name = env::var("XCURSOR_THEME").ok().filter(|s| !s.is_empty() && theme_exists(s)).unwrap_or_else(|| "default".into());
    (name, size)
}

fn theme_exists(name: &str) -> bool {
    let home = crate::core::paths::home();
    if let Ok(path) = env::var("XCURSOR_PATH")
        && !path.is_empty()
    {
        return path.split(':').filter(|p| !p.is_empty()).any(|dir| PathBuf::from(dir).join(name).is_dir());
    }
    let mut dirs: Vec<_> = crate::core::paths::data_dirs().into_iter().map(|dir| dir.join("icons")).collect();
    dirs.push(home.join(".icons"));
    dirs.push(PathBuf::from("/usr/share/pixmaps"));
    dirs.push(home.join(".cursors"));
    dirs.push(PathBuf::from("/usr/share/cursors/xorg-x11"));
    dirs.into_iter().any(|d| d.join(name).is_dir())
}

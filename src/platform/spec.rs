//! What a window is to the compositor: a layer surface, as its spec has it, or a lock screen.
use std::cell::RefCell;

use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

#[derive(Clone)]
pub struct LayerSpec {
    pub namespace: String,
    pub layer: Layer,
    pub anchor: Anchor,
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    /// top, right, bottom, left
    pub margin: (i32, i32, i32, i32),
    /// The see-through rim the window draws its shadow in: top, right, bottom, left. The size,
    /// margin and exclusive zone here leave it out, and the pointer goes through it.
    pub room: (i32, i32, i32, i32),
    pub keyboard: KeyboardInteractivity,
    pub input: bool,
    pub output: Option<String>,
}

impl Default for LayerSpec {
    fn default() -> Self {
        Self {
            namespace: "speshell".into(),
            layer: Layer::Overlay,
            anchor: Anchor::empty(),
            size: (0, 0),
            exclusive_zone: 0,
            margin: (0, 0, 0, 0),
            room: (0, 0, 0, 0),
            keyboard: KeyboardInteractivity::None,
            input: true,
            output: None,
        }
    }
}

impl LayerSpec {
    /// Over all of an output, bars and all.
    pub fn over(namespace: &str, screen: impl Into<String>) -> Self {
        Self { namespace: namespace.into(), anchor: Anchor::all(), exclusive_zone: -1, output: output(screen), ..Self::default() }
    }
}

/// The output of this name. Where it is empty, the compositor picks one.
pub fn output(name: impl Into<String>) -> Option<String> {
    Some(name.into()).filter(|name| !name.is_empty())
}

pub(super) enum WindowKind {
    Layer(RefCell<LayerSpec>),
    /// A lock screen, on the output named.
    Lock(String),
}

thread_local! {
    static NEXT_KIND: RefCell<Option<WindowKind>> = const { RefCell::new(None) };
}

/// What the window being made is to be.
pub(super) fn next_kind() -> WindowKind {
    NEXT_KIND.take().unwrap_or_else(|| WindowKind::Layer(RefCell::default()))
}

fn with_kind<T>(kind: WindowKind, create: impl FnOnce() -> T) -> T {
    NEXT_KIND.set(Some(kind));
    let made = create();
    NEXT_KIND.set(None);
    made
}

pub fn with_spec<T>(spec: LayerSpec, create: impl FnOnce() -> T) -> T {
    with_kind(WindowKind::Layer(RefCell::new(spec)), create)
}

pub fn with_lock<T>(output: impl Into<String>, create: impl FnOnce() -> T) -> T {
    with_kind(WindowKind::Lock(output.into()), create)
}

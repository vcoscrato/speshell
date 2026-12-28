//! The clipboard: the shell's own, which the browser's gets a copy of when it lets a page write to it.
use std::{cell::RefCell, rc::Rc, sync::Arc};

use slint::platform::Clipboard;

pub const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "TEXT", "STRING"];

/// What a copy holds, by format.
pub type Formats = Vec<(String, Arc<[u8]>)>;

/// What an app offers, and the formats' names.
pub struct Offer(Formats, Vec<String>);

impl Offer {
    pub fn mimes(&self) -> &[String] {
        &self.1
    }

    pub async fn read(&self, mime: &str, limit: usize) -> Option<Vec<u8>> {
        self.0.iter().find(|(m, _)| m == mime).map(|(_, data)| data.to_vec()).filter(|d| d.len() <= limit)
    }
}

pub enum Selection {
    /// An app's.
    Theirs(Rc<Offer>),
    /// The shell's own.
    #[allow(dead_code)]
    Ours(bool),
    #[allow(dead_code)]
    Empty,
}

type Watcher = Rc<dyn Fn(Selection)>;

thread_local! {
    static HELD: RefCell<Arc<Formats>> = RefCell::default();
    static LOCAL: RefCell<Option<String>> = const { RefCell::new(None) };
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

pub fn supported() -> bool {
    true
}

pub fn watch(f: impl Fn(Selection) + 'static) {
    WATCHER.set(Some(Rc::new(f)));
}

pub fn text() -> Option<String> {
    if let Some(local) = LOCAL.with_borrow(Clone::clone) {
        return Some(local);
    }
    HELD.with_borrow(|held| held.iter().find(|(mime, _)| TEXT.contains(&mime.as_str())).map(|(_, data)| String::from_utf8_lossy(data).into_owned()))
}

/// Takes the clipboard for the shell.
pub fn set(formats: Formats) -> bool {
    HELD.set(Arc::new(formats));
    if let Some(text) = text() {
        super::host().copied(&text);
    }
    true
}

/// Holds `formats` for a paste, which the page's apps read at once.
pub fn lend(formats: Formats, _primary: bool) -> Option<(Arc<Formats>, async_channel::Receiver<()>)> {
    let loan = Arc::new(formats);
    HELD.set(loan.clone());
    let (read, reads) = async_channel::bounded(1);
    read.try_send(()).ok()?;
    Some((loan, reads))
}

pub fn lends(loan: &Arc<Formats>) -> bool {
    HELD.with_borrow(|held| Arc::ptr_eq(held, loan))
}

pub fn take_back(loan: &Arc<Formats>) {
    if lends(loan) {
        HELD.take();
    }
}

/// What an app copied.
pub fn copied(text: &str) {
    let formats: Formats = vec![(TEXT[0].into(), text.as_bytes().into())];
    HELD.set(Arc::new(formats.clone()));
    if let Some(watcher) = WATCHER.with_borrow(Clone::clone) {
        let names = formats.iter().map(|(mime, _)| mime.clone()).collect();
        watcher(Selection::Theirs(Rc::new(Offer(formats, names))));
    }
}

pub fn copy(text: &str, clipboard: Clipboard) {
    if clipboard == Clipboard::DefaultClipboard {
        copied(text);
    }
}

/// Runs `paste` with `text` as if it were on the clipboard.
pub fn paste_local(text: &str, paste: impl FnOnce()) {
    LOCAL.set(Some(text.into()));
    paste();
    LOCAL.set(None);
}

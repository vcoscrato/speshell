//! Following files.
use std::{
    cell::Cell,
    ffi::OsStr,
    future::poll_fn,
    path::Path,
    rc::Rc,
    task::{Poll, Waker},
};

pub fn matching(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) {
    std::mem::forget(matching_task(dir, pred, changed));
}

pub fn file(path: &Path, changed: impl Fn() + 'static) {
    std::mem::forget(file_task(path, changed));
}

pub fn file_task(path: &Path, changed: impl Fn() + 'static) -> Option<super::Task> {
    let name = path.file_name()?.to_os_string();
    matching_task(path.parent()?, move |n| n == name, changed)
}

pub fn matching_task(dir: &Path, pred: impl Fn(&OsStr) -> bool + 'static, changed: impl Fn() + 'static) -> Option<super::Task> {
    let dir = dir.to_path_buf();
    let (hit, waker) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None::<Waker>)));
    std::fs::on_change({
        let (hit, waker) = (hit.clone(), waker.clone());
        move |path| {
            if path.parent() == Some(&dir) && path.file_name().is_some_and(&pred) {
                hit.set(true);
                waker.take().map(Waker::wake);
            }
        }
    });
    Some(super::spawn(async move {
        loop {
            poll_fn(|cx| {
                waker.set(Some(cx.waker().clone()));
                if hit.replace(false) { Poll::Ready(()) } else { Poll::Pending }
            })
            .await;
            changed();
        }
    }))
}

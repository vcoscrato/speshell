//! The computer's accounts, as its user databases have them.

use std::{
    ffi::{CStr, c_char, c_int},
    ptr,
};

pub struct Account {
    pub uid: u32,
    pub name: String,
    /// The full name, or else the account's.
    pub label: String,
}

impl Account {
    /// By its fields; the full name comes first in `gecos`.
    fn new(uid: u32, name: &str, gecos: &str) -> Self {
        let full = gecos.split(',').next().unwrap_or("").trim();
        Self { uid, name: name.into(), label: if full.is_empty() { name } else { full }.into() }
    }
}

/// The account name the shell runs as.
pub fn current_user() -> String {
    by_uid(unsafe { libc::getuid() }).map_or_else(|| std::env::var("USER").unwrap_or_default(), |account| account.name)
}

pub fn by_uid(uid: u32) -> Option<Account> {
    look_up(|pw, buf, len, found| unsafe { libc::getpwuid_r(uid, pw, buf, len, found) })
}

fn by_name(name: &CStr) -> Option<Account> {
    look_up(|pw, buf, len, found| unsafe { libc::getpwnam_r(name.as_ptr(), pw, buf, len, found) })
}

/// Asks libc for an account with one of its `getpw*_r`.
fn look_up(ask: impl FnOnce(*mut libc::passwd, *mut c_char, usize, *mut *mut libc::passwd) -> c_int) -> Option<Account> {
    // SAFETY: `ask` fills `pw` with pointers into `buf`, read before either goes.
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut found: *mut libc::passwd = ptr::null_mut();
        let mut buf = vec![0 as c_char; 16 * 1024];
        if ask(&mut pw, buf.as_mut_ptr(), buf.len(), &mut found) != 0 || found.is_null() || pw.pw_name.is_null() {
            return None;
        }
        let text = |field: *const c_char| if field.is_null() { "".into() } else { CStr::from_ptr(field).to_string_lossy() };
        Some(Account::new(pw.pw_uid, &text(pw.pw_name), &text(pw.pw_gecos)))
    }
}

/// The accounts in /etc/passwd, each with its group and login shell.
fn listed() -> Vec<(Account, u32, String)> {
    let read = |line: &str| {
        let [name, _, uid, gid, gecos, _, shell] = line.split(':').collect::<Vec<_>>()[..] else { return None };
        Some((Account::new(uid.parse().ok()?, name, gecos), gid.parse().ok()?, shell.trim().into()))
    };
    std::fs::read_to_string("/etc/passwd").unwrap_or_default().lines().filter_map(read).collect()
}

/// The accounts of people, who can log in.
pub fn people() -> Vec<Account> {
    let logs_in = |shell: &str| !shell.ends_with("nologin") && !shell.ends_with("false");
    listed().into_iter().filter(|(a, _, shell)| (1000..60000).contains(&a.uid) && logs_in(shell)).map(|(a, ..)| a).collect()
}

/// The uids of a group's members: those it lists, and those whose own group it is.
pub fn group_members(gid: u32) -> Vec<u32> {
    let mut uids = Vec::new();
    // SAFETY: getgrgid_r fills `gr` with pointers into `buf`, read before either goes; the members end with NULL.
    unsafe {
        let mut gr: libc::group = std::mem::zeroed();
        let mut found: *mut libc::group = ptr::null_mut();
        let mut buf = vec![0 as c_char; 64 * 1024];
        if libc::getgrgid_r(gid, &mut gr, buf.as_mut_ptr(), buf.len(), &mut found) == 0 && !found.is_null() && !gr.gr_mem.is_null() {
            let mut member = gr.gr_mem;
            while !(*member).is_null() {
                uids.extend(by_name(CStr::from_ptr(*member)).map(|a| a.uid));
                member = member.add(1);
            }
        }
    }
    uids.extend(listed().into_iter().filter(|(_, own, _)| *own == gid).map(|(a, ..)| a.uid));
    uids
}

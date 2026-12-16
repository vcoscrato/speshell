//! Checking a password with PAM, as a login does, on a thread of its own. The conversation
//! answers PAM's first question with the password typed; any other question (a one-time
//! code, a new password) goes to the screen, and the thread waits for its answer. What PAM
//! says comes back as it says it. libpam is called directly: six functions and two structs,
//! where a crate would wrap the same calls in a password-only conversation.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr,
    sync::mpsc,
};

/// A password, or another answer, in memory the shell zeroes when it lets go of it. The text
/// field it was typed in is Slint's, which frees its copy without zeroing it.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(text: &str) -> Secret {
        let mut bytes = Vec::with_capacity(text.len());
        bytes.extend_from_slice(text.as_bytes());
        Secret(bytes)
    }

    /// Takes bytes to zero when they go, as a message holding a password.
    pub fn from_bytes(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: a valid, aligned byte of our own buffer; volatile so it isn't elided.
            unsafe { ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// What a check tells the screen.
pub enum Event {
    /// PAM said something: a faillock wait, an error, a notice.
    Said { text: String, error: bool },
    /// PAM asks another question; `answer` takes the reply.
    Asks { prompt: String, visible: bool },
    /// The check ended.
    Done(Outcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    /// The password was wrong.
    Failed,
    /// Too many tries.
    MaxTries,
    /// PAM couldn't check, or the check was cancelled.
    Error,
}

/// A check under way. Dropping it cancels a question PAM is waiting on.
pub struct Check {
    answers: mpsc::Sender<Secret>,
}

impl Check {
    /// Answers the question PAM asked last.
    pub fn answer(&self, reply: Secret) {
        let _ = self.answers.send(reply);
    }
}

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type Converse = unsafe extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Option<Converse>,
    appdata_ptr: *mut c_void,
}

enum PamHandle {}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, conv: *const PamConv, pamh: *mut *mut PamHandle) -> c_int;
    fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_setcred(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(pamh: *mut PamHandle, status: c_int) -> c_int;
}

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_AUTH_ERR: c_int = 7;
const PAM_MAXTRIES: c_int = 11;
const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_REFRESH_CRED: c_int = 0x0010;
const PAM_MAX_NUM_MSG: c_int = 32;

/// The conversation's side of a check, on its thread.
struct Conversation {
    /// The password typed before PAM started, for its first question.
    first: Option<Secret>,
    answers: mpsc::Receiver<Secret>,
    tell: Box<dyn Fn(Event) + Send>,
}

/// Copies `bytes` into memory PAM frees (and overwrites) itself.
fn malloc_copy(bytes: &[u8]) -> *mut c_char {
    // SAFETY: a fresh allocation of len + 1 bytes, filled and NUL-terminated.
    unsafe {
        let p = libc::malloc(bytes.len() + 1) as *mut u8;
        if !p.is_null() {
            ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            *p.add(bytes.len()) = 0;
        }
        p as *mut c_char
    }
}

unsafe extern "C" fn converse(n: c_int, msgs: *mut *const PamMessage, resp: *mut *mut PamResponse, data: *mut c_void) -> c_int {
    if n <= 0 || n > PAM_MAX_NUM_MSG || msgs.is_null() || resp.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    // SAFETY: PAM passes back the Conversation given to pam_start, alive on this thread for
    // the whole check, and n messages (Linux-PAM's array of pointers).
    unsafe {
        let conv = &mut *(data as *mut Conversation);
        let replies = libc::calloc(n as usize, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
        if replies.is_null() {
            return PAM_BUF_ERR;
        }
        for i in 0..n as usize {
            let msg = &**msgs.add(i);
            let text = if msg.msg.is_null() { String::new() } else { CStr::from_ptr(msg.msg).to_string_lossy().into_owned() };
            match msg.msg_style {
                PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => {
                    let reply = match conv.first.take() {
                        Some(first) => Some(first),
                        None => {
                            (conv.tell)(Event::Asks { prompt: text, visible: msg.msg_style == PAM_PROMPT_ECHO_ON });
                            conv.answers.recv().ok()
                        }
                    };
                    let Some(reply) = reply else {
                        drop_replies(replies, n as usize);
                        return PAM_CONV_ERR;
                    };
                    let copy = malloc_copy(reply.bytes());
                    if copy.is_null() {
                        drop_replies(replies, n as usize);
                        return PAM_BUF_ERR;
                    }
                    (*replies.add(i)).resp = copy;
                }
                PAM_ERROR_MSG | PAM_TEXT_INFO => {
                    if !text.trim().is_empty() {
                        (conv.tell)(Event::Said { text, error: msg.msg_style == PAM_ERROR_MSG });
                    }
                }
                _ => {
                    drop_replies(replies, n as usize);
                    return PAM_CONV_ERR;
                }
            }
        }
        *resp = replies;
        PAM_SUCCESS
    }
}

/// Zeroes and frees the replies given so far, when the conversation fails half way.
unsafe fn drop_replies(replies: *mut PamResponse, n: usize) {
    // SAFETY: `replies` holds n entries from calloc, each resp NULL or from malloc_copy.
    unsafe {
        for i in 0..n {
            let r = (*replies.add(i)).resp;
            if !r.is_null() {
                let len = libc::strlen(r);
                for k in 0..len {
                    ptr::write_volatile(r.add(k), 0);
                }
                libc::free(r as *mut c_void);
            }
        }
        libc::free(replies as *mut c_void);
    }
}

/// Checks `user` through PAM's `service`, answering its first prompt with `first` if given.
pub fn check(service: &str, user: &str, first: Option<Secret>, tell: impl Fn(Event) + Send + 'static) -> Check {
    let (answers, receiver) = mpsc::channel();
    let (service, user) = (CString::new(service).unwrap_or_default(), CString::new(user).unwrap_or_default());
    std::thread::spawn(move || {
        let mut conversation = Conversation { first, answers: receiver, tell: Box::new(tell) };
        let conv = PamConv { conv: Some(converse), appdata_ptr: &mut conversation as *mut Conversation as *mut c_void };
        let mut handle: *mut PamHandle = ptr::null_mut();
        // SAFETY: valid C strings and a conversation that outlive the handle, which is used on
        // this thread only and ended with pam_end.
        let rc = unsafe {
            let started = pam_start(service.as_ptr(), user.as_ptr(), &conv, &mut handle);
            if started != PAM_SUCCESS {
                if !handle.is_null() {
                    pam_end(handle, started);
                }
                started
            } else {
                let rc = pam_authenticate(handle, 0);
                if rc == PAM_SUCCESS {
                    // Refreshes credentials that expire, as a Kerberos ticket.
                    pam_setcred(handle, PAM_REFRESH_CRED);
                }
                pam_end(handle, rc);
                rc
            }
        };
        let outcome = match rc {
            PAM_SUCCESS => Outcome::Success,
            PAM_AUTH_ERR => Outcome::Failed,
            PAM_MAXTRIES => Outcome::MaxTries,
            _ => Outcome::Error,
        };
        conversation.first = None;
        (conversation.tell)(Event::Done(outcome));
    });
    Check { answers }
}

/// The user the shell runs as: the account name, and the full name from its GECOS field
/// (the account name without one).
pub fn current_user() -> (String, String) {
    user_by_uid(unsafe { libc::getuid() }).unwrap_or_else(|| {
        let name = std::env::var("USER").unwrap_or_default();
        (name.clone(), name)
    })
}

/// A user's account name and full name, by uid.
pub fn user_by_uid(uid: u32) -> Option<(String, String)> {
    // SAFETY: getpwuid_r fills `pw` with pointers into `buf`, read before either goes.
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut found: *mut libc::passwd = ptr::null_mut();
        let mut buf = vec![0 as c_char; 16 * 1024];
        if libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut found) != 0 || found.is_null() || pw.pw_name.is_null() {
            return None;
        }
        let name = CStr::from_ptr(pw.pw_name).to_string_lossy().into_owned();
        let full = if pw.pw_gecos.is_null() {
            String::new()
        } else {
            CStr::from_ptr(pw.pw_gecos).to_string_lossy().split(',').next().unwrap_or("").trim().to_string()
        };
        Some((name.clone(), if full.is_empty() { name } else { full }))
    }
}

pub fn clean_prompt(prompt: &str) -> String {
    prompt.trim().trim_end_matches(':').trim().to_string()
}

pub fn append_line(buf: &mut String, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(text);
}

/// The uids of a group's members (both supplementary `gr_mem` and primary `pw_gid` in /etc/passwd).
pub fn group_members(gid: u32) -> Vec<u32> {
    let mut uids = Vec::new();
    unsafe {
        let mut gr: libc::group = std::mem::zeroed();
        let mut found: *mut libc::group = ptr::null_mut();
        let mut buf = vec![0 as c_char; 64 * 1024];
        if libc::getgrgid_r(gid, &mut gr, buf.as_mut_ptr(), buf.len(), &mut found) == 0 && !found.is_null() && !gr.gr_mem.is_null() {
            let mut member = gr.gr_mem;
            while !(*member).is_null() {
                let mut pw: libc::passwd = std::mem::zeroed();
                let mut user: *mut libc::passwd = ptr::null_mut();
                let mut pbuf = vec![0 as c_char; 16 * 1024];
                if libc::getpwnam_r(*member, &mut pw, pbuf.as_mut_ptr(), pbuf.len(), &mut user) == 0 && !user.is_null() && !uids.contains(&pw.pw_uid) {
                    uids.push(pw.pw_uid);
                }
                member = member.add(1);
            }
        }
    }
    if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let mut fields = line.split(':');
            if let (Some(_), Some(_), Some(uid), Some(pgid)) = (fields.next(), fields.next(), fields.next(), fields.next())
                && pgid.parse::<u32>() == Ok(gid)
                && let Ok(uid) = uid.parse::<u32>()
                && !uids.contains(&uid)
            {
                uids.push(uid);
            }
        }
    }
    uids
}

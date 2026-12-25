// SPDX-License-Identifier: MIT
//! Whether the person at the computer is the user. On Linux PAM says so, by the
//! rules that this system has for logging in on a console. That works without root.
use libc::{c_char, c_int, c_void};
use std::ffi::{CStr, CString};
use std::io::{Error, Result};

const SUCCESS: c_int = 0;
const CONVERSATION_FAILED: c_int = 19;
const ASK_HIDDEN: c_int = 1;
const ASK_SHOWN: c_int = 2;
const REFRESH: c_int = 0x10;
/// Rules for BlackWind alone, if somebody made some, or else those of consoles.
const SERVICES: [&str; 2] = ["blackwind", "login"];
const FOLDERS: [&str; 3] = ["/etc/pam.d", "/usr/etc/pam.d", "/usr/lib/pam.d"];

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

type Converse = extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conversation {
    converse: Converse,
    data: *mut c_void,
}

type Session = *mut c_void;

struct Pam {
    start: unsafe extern "C" fn(*const c_char, *const c_char, *const Conversation, *mut Session) -> c_int,
    authenticate: unsafe extern "C" fn(Session, c_int) -> c_int,
    set_credentials: unsafe extern "C" fn(Session, c_int) -> c_int,
    end: unsafe extern "C" fn(Session, c_int) -> c_int,
}

impl Pam {
    fn load() -> Result<Pam> {
        #[allow(clippy::missing_transmute_annotations)] // the fields say it
        // SAFETY: these are its functions with the types that its headers give them. It
        // stays loaded.
        unsafe {
            let library = libc::dlopen(c"libpam.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
            if library.is_null() {
                return Err(Error::other("libpam.so.0 is missing"));
            }
            let find = |name: &CStr| match libc::dlsym(library, name.as_ptr()) {
                at if at.is_null() => Err(Error::other("libpam.so.0 lacks a function")),
                at => Ok(at),
            };
            Ok(Pam {
                start: std::mem::transmute::<*mut c_void, _>(find(c"pam_start")?),
                authenticate: std::mem::transmute::<*mut c_void, _>(find(c"pam_authenticate")?),
                set_credentials: std::mem::transmute::<*mut c_void, _>(find(c"pam_setcred")?),
                end: std::mem::transmute::<*mut c_void, _>(find(c"pam_end")?),
            })
        }
    }
}

/// Text that doesn't stay in memory when it isn't needed any more.
pub struct Secret(String);

impl Secret {
    pub fn new() -> Secret {
        // So long that it never moves, which would leave a copy.
        Secret(String::with_capacity(4 * Secret::MAX))
    }

    /// In characters. What comes after that is ignored.
    pub const MAX: usize = 256;

    pub fn push(&mut self, text: &str) {
        text.chars().take(Secret::MAX.saturating_sub(self.len())).for_each(|c| self.0.push(c));
    }

    pub fn pop(&mut self) {
        self.0.pop();
    }

    pub fn len(&self) -> usize {
        self.0.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        // SAFETY: zeros are text, and all of this belongs to the string.
        unsafe {
            let all = self.0.as_mut_vec();
            let (at, room) = (all.as_mut_ptr(), all.capacity());
            (0..room).for_each(|i| at.add(i).write_volatile(0));
        }
        self.0.clear();
    }

    pub fn is(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl Default for Secret {
    fn default() -> Self {
        Secret::new()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Verdict {
    pub right: bool,
    /// What the system wants the user to know, such as that there were too many tries.
    pub says: Vec<String>,
}

struct Talk<'a> {
    password: &'a Secret,
    /// It was given once. Another question isn't about the password.
    given: bool,
    says: Vec<String>,
}

extern "C" fn converse(
    count: c_int,
    messages: *const *const Message,
    to: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if count <= 0 || count > 32 || messages.is_null() || to.is_null() {
        return CONVERSATION_FAILED;
    }
    // SAFETY: PAM gives this many messages, passes on our data, and frees the answers.
    unsafe {
        let talk = &mut *data.cast::<Talk>();
        let answers = libc::calloc(count as usize, size_of::<Response>()).cast::<Response>();
        if answers.is_null() {
            return CONVERSATION_FAILED;
        }
        *to = answers;
        for i in 0..count as usize {
            let m = &**messages.add(i);
            let text: &[u8] = match m.style {
                ASK_HIDDEN if !std::mem::replace(&mut talk.given, true) => talk.password.0.as_bytes(),
                ASK_HIDDEN | ASK_SHOWN => &[],
                _ => {
                    if !m.text.is_null() {
                        talk.says.push(CStr::from_ptr(m.text).to_string_lossy().trim().to_string());
                    }
                    continue;
                }
            };
            // With the zero at the end.
            let copy = libc::calloc(text.len() + 1, 1).cast::<u8>();
            if !copy.is_null() {
                copy.copy_from_nonoverlapping(text.as_ptr(), text.len());
            }
            (*answers.add(i)).text = copy.cast();
        }
    }
    SUCCESS
}

fn service() -> Option<&'static str> {
    SERVICES.into_iter().find(|s| FOLDERS.iter().any(|f| std::path::Path::new(f).join(s).is_file()))
}

/// Whether [`check_password`] can work here at all. Without that, nobody should lock
/// anything.
pub fn can_check_passwords() -> Result<()> {
    service().ok_or_else(|| Error::other("PAM has no rules for logging in, such as /etc/pam.d/login"))?;
    name()?;
    Pam::load().map(drop)
}

/// The name of the user that this program runs as.
fn name() -> Result<CString> {
    let mut room = vec![0; 16 * 1024];
    // SAFETY: all of it is ours, and the name points into the room, which is still there.
    unsafe {
        let (mut entry, mut found) = (std::mem::zeroed::<libc::passwd>(), std::ptr::null_mut());
        libc::getpwuid_r(libc::getuid(), &mut entry, room.as_mut_ptr(), room.len(), &mut found);
        if found.is_null() || entry.pw_name.is_null() {
            return Err(Error::other("this user has no name"));
        }
        Ok(CStr::from_ptr(entry.pw_name).to_owned())
    }
}

/// Whether this is the password of the user that this program runs as. After a wrong
/// one this takes seconds, on purpose.
pub fn check_password(password: &Secret) -> Result<Verdict> {
    let service = service().ok_or_else(|| Error::other("PAM has no rules for logging in"))?;
    let (service, user, pam) = (CString::new(service)?, name()?, Pam::load()?);
    let mut talk = Talk { password, given: false, says: vec![] };
    let conversation = Conversation { converse, data: (&raw mut talk).cast() };
    let mut session = std::ptr::null_mut();
    // SAFETY: everything that PAM gets stays until the end.
    let result = unsafe {
        let mut result = (pam.start)(service.as_ptr(), user.as_ptr(), &conversation, &mut session);
        if result == SUCCESS {
            result = (pam.authenticate)(session, 0);
            if result == SUCCESS {
                // For tickets that run out, and so on. It doesn't matter if there is nothing.
                (pam.set_credentials)(session, REFRESH);
            }
            (pam.end)(session, result);
        }
        result
    };
    Ok(Verdict { right: result == SUCCESS, says: talk.says })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets() {
        let mut s = Secret::new();
        s.push("aé");
        s.push("日");
        assert!(s.is("aé日") && s.len() == 3);
        s.pop();
        assert!(s.is("aé"));
        let room = s.0.capacity();
        s.push(&"日".repeat(1000));
        assert_eq!((s.len(), s.0.capacity()), (Secret::MAX, room));
        let at = s.0.as_ptr();
        s.clear();
        assert!(s.is_empty() && (0..room).all(|i| unsafe { at.add(i).read_volatile() } == 0));
    }

    /// What PAM would do.
    #[test]
    fn conversation() {
        let mut password = Secret::new();
        password.push("pass");
        let mut talk = Talk { password: &password, given: false, says: vec![] };
        let texts = [(3, c"Too many tries \n"), (1, c"Password: "), (1, c"Code: "), (2, c"Name: ")];
        let messages = texts.map(|(style, t)| Message { style, text: t.as_ptr() });
        let list: Vec<*const Message> = messages.iter().map(|m| m as *const _).collect();
        let mut answers = std::ptr::null_mut();
        assert_eq!(converse(4, list.as_ptr(), &mut answers, (&raw mut talk).cast()), SUCCESS);
        let text = |i: usize| unsafe {
            let at = (*answers.add(i)).text;
            (!at.is_null()).then(|| CStr::from_ptr(at).to_str().unwrap().to_string())
        };
        assert_eq!([0, 1, 2, 3].map(text), [None, Some("pass".into()), Some("".into()), Some("".into())]);
        assert_eq!(talk.says, ["Too many tries"]);
        assert_eq!(converse(0, list.as_ptr(), &mut answers, (&raw mut talk).cast()), CONVERSATION_FAILED);
    }
}

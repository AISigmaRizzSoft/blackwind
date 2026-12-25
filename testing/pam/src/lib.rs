// SPDX-License-Identifier: MIT
//! Takes the place of `libpam.so.0` in tests of the lock screen, which can't know
//! anybody's password. Here it is always "bird". testing/vm/screen.py uses the real one.
use libc::{c_char, c_int, c_void};
use std::ffi::CStr;

#[repr(C)]
pub struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
pub struct Response {
    text: *mut c_char,
    code: c_int,
}

type Converse = extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Conversation {
    converse: Converse,
    data: *mut c_void,
}

/// # Safety
/// As PAM has it.
#[no_mangle]
pub unsafe extern "C" fn pam_start(
    _service: *const c_char,
    _user: *const c_char,
    conversation: *const Conversation,
    session: *mut *mut Conversation,
) -> c_int {
    *session = Box::into_raw(Box::new(*conversation));
    0
}

/// # Safety
/// As PAM has it.
#[no_mangle]
pub unsafe extern "C" fn pam_authenticate(session: *mut Conversation, _flags: c_int) -> c_int {
    let question = Message { style: 1, text: c"Password: ".as_ptr() };
    let (list, mut answer) = ([&raw const question], std::ptr::null_mut::<Response>());
    if ((*session).converse)(1, list.as_ptr(), &mut answer, (*session).data) != 0 || answer.is_null() {
        return 19;
    }
    let text = (*answer).text;
    let right = !text.is_null() && CStr::from_ptr(text) == c"bird";
    libc::free(text.cast());
    libc::free(answer.cast());
    if !right {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    if right {
        0
    } else {
        7
    }
}

/// # Safety
/// As PAM has it.
#[no_mangle]
pub unsafe extern "C" fn pam_setcred(_session: *mut Conversation, _flags: c_int) -> c_int {
    0
}

/// # Safety
/// As PAM has it.
#[no_mangle]
pub unsafe extern "C" fn pam_end(session: *mut Conversation, _status: c_int) -> c_int {
    drop(Box::from_raw(session));
    0
}

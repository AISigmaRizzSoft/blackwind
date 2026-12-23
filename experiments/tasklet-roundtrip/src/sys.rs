// SPDX-License-Identifier: MIT
//! Memory files and passing them over a Unix socket.
use std::fs::File;
use std::io::{Error, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;

const SEALS: i32 = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
const MFD_EXEC: u32 = 0x10;

fn check(r: i32) -> Result<i32> {
    if r < 0 { Err(Error::last_os_error()) } else { Ok(r) }
}

pub fn memfd(flags: u32) -> Result<File> {
    let fd = check(unsafe { libc::memfd_create(c"bw".as_ptr(), flags | libc::MFD_CLOEXEC) })?;
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub fn sealed_code(code: &[u8]) -> Result<File> {
    let mut f = memfd(libc::MFD_ALLOW_SEALING | MFD_EXEC)?;
    f.write_all(code)?;
    check(unsafe { libc::fcntl(f.as_raw_fd(), libc::F_ADD_SEALS, SEALS) })?;
    Ok(f)
}

pub fn is_sealed(f: &File) -> bool {
    let got = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GET_SEALS) };
    got >= 0 && got & SEALS == SEALS
}

pub fn map(f: &File, len: usize, prot: i32) -> Result<*mut u8> {
    let p = unsafe { libc::mmap(std::ptr::null_mut(), len, prot, libc::MAP_SHARED, f.as_raw_fd(), 0) };
    if p == libc::MAP_FAILED { Err(Error::last_os_error()) } else { Ok(p.cast()) }
}

/// Send one word and one file.
pub fn send(s: &UnixStream, word: u64, f: &File) -> Result<()> {
    with_msg(word, |m, _| unsafe {
        let c = libc::CMSG_FIRSTHDR(m);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(4) as _;
        libc::CMSG_DATA(c).cast::<i32>().write_unaligned(f.as_raw_fd());
        check(libc::sendmsg(s.as_raw_fd(), m, 0) as i32).map(|_| ())
    })
}

pub fn recv(s: &UnixStream) -> Result<(u64, File)> {
    with_msg(0, |m, word| unsafe {
        let n = check(libc::recvmsg(s.as_raw_fd(), m, libc::MSG_CMSG_CLOEXEC) as i32)?;
        let c = libc::CMSG_FIRSTHDR(m);
        if n != 8 || c.is_null() || (*c).cmsg_type != libc::SCM_RIGHTS {
            return Err(Error::other("expected a word and a file"));
        }
        Ok((*word, File::from_raw_fd(libc::CMSG_DATA(c).cast::<i32>().read_unaligned())))
    })
}

fn with_msg<T>(mut word: u64, f: impl FnOnce(*mut libc::msghdr, *const u64) -> Result<T>) -> Result<T> {
    let word: *mut u64 = &mut word;
    let mut control = [0u64; 4];
    let mut iov = libc::iovec { iov_base: word.cast(), iov_len: 8 };
    let mut m: libc::msghdr = unsafe { std::mem::zeroed() };
    m.msg_iov = &mut iov;
    m.msg_iovlen = 1;
    m.msg_control = control.as_mut_ptr().cast();
    m.msg_controllen = unsafe { libc::CMSG_SPACE(4) } as _;
    f(&mut m, word)
}

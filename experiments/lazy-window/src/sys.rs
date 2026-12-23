// SPDX-License-Identifier: MIT
//! Sealed memory files, and messages that carry files.
use crate::Msg;
use std::fs::File;
use std::io::{Error, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Contents can never change.
pub const FROZEN: i32 = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK;
/// Contents may change but the file can't shrink. Reading a mapping of a file
/// that shrank kills the reader, so the compositor insists on this.
pub const FIXED: i32 = libc::F_SEAL_SHRINK;

fn check(r: i32) -> Result<i32> { if r < 0 { Err(Error::last_os_error()) } else { Ok(r) } }

pub fn memfd() -> Result<File> {
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    Ok(unsafe { File::from_raw_fd(check(libc::memfd_create(c"bw".as_ptr(), flags))?) })
}

pub fn seal(f: &File, seals: i32) -> Result<()> {
    check(unsafe { libc::fcntl(f.as_raw_fd(), libc::F_ADD_SEALS, seals) }).map(|_| ())
}

pub fn frozen(bytes: &[u8]) -> Result<File> {
    let mut f = memfd()?;
    f.write_all(bytes)?;
    seal(&f, FROZEN)?;
    Ok(f)
}

pub fn has_seals(f: &File, seals: i32) -> bool {
    let got = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GET_SEALS) };
    got >= 0 && got & seals == seals
}

/// A shared mapping of whole pixels or bytes.
pub struct Map { at: *mut u8, len: usize }

impl Map {
    pub fn new(f: &File, len: usize, write: bool) -> Result<Map> {
        if len == 0 || f.metadata()?.len() < len as u64 { return Err(Error::other("file too small")); }
        let prot = if write { libc::PROT_READ | libc::PROT_WRITE } else { libc::PROT_READ };
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, prot, libc::MAP_SHARED, f.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED { return Err(Error::last_os_error()); }
        Ok(Map { at: p.cast(), len })
    }
    pub fn bytes(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.at, self.len) } }
    /// The other side may change pixels while we read them. That can only show
    /// a wrong color, never a wrong size.
    pub fn pixels(&self) -> &[u32] { unsafe { std::slice::from_raw_parts(self.at.cast(), self.len / 4) } }
    pub fn pixels_mut(&mut self) -> &mut [u32] { unsafe { std::slice::from_raw_parts_mut(self.at.cast(), self.len / 4) } }
}

impl Drop for Map {
    fn drop(&mut self) { unsafe { libc::munmap(self.at.cast(), self.len); } }
}

/// A connection that keeps message boundaries.
pub struct Conn(pub OwnedFd);

pub fn pair() -> Result<(Conn, Conn)> {
    let mut fds = [0i32; 2];
    check(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) })?;
    Ok(unsafe { (Conn(OwnedFd::from_raw_fd(fds[0])), Conn(OwnedFd::from_raw_fd(fds[1]))) })
}

const MAX_FILES: usize = 3;

impl Conn {
    pub fn send(&self, kind: u32, args: &[u32], files: &[&File]) -> Result<()> {
        let mut msg: Msg = [0; 8];
        msg[0] = kind;
        msg[1..1 + args.len()].copy_from_slice(args);
        assert!(files.len() <= MAX_FILES);
        with_header(&mut msg, |m| unsafe {
            if files.is_empty() {
                (*m).msg_controllen = 0;
            } else {
                let bytes = files.len() as u32 * 4;
                (*m).msg_controllen = libc::CMSG_SPACE(bytes) as _;
                let c = libc::CMSG_FIRSTHDR(m);
                (*c).cmsg_level = libc::SOL_SOCKET;
                (*c).cmsg_type = libc::SCM_RIGHTS;
                (*c).cmsg_len = libc::CMSG_LEN(bytes) as _;
                for (i, f) in files.iter().enumerate() {
                    libc::CMSG_DATA(c).cast::<i32>().add(i).write_unaligned(f.as_raw_fd());
                }
            }
            check(libc::sendmsg(self.0.as_raw_fd(), m, libc::MSG_NOSIGNAL) as i32).map(|_| ())
        })
    }

    pub fn recv(&self) -> Result<(Msg, Vec<File>)> {
        let mut msg: Msg = [0; 8];
        let mut files = Vec::new();
        let n = with_header(&mut msg, |m| unsafe {
            let n = check(libc::recvmsg(self.0.as_raw_fd(), m, libc::MSG_CMSG_CLOEXEC) as i32)?;
            let c = libc::CMSG_FIRSTHDR(m);
            if !c.is_null() && (*c).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                for i in 0..count {
                    files.push(File::from_raw_fd(libc::CMSG_DATA(c).cast::<i32>().add(i).read_unaligned()));
                }
            }
            Ok(n)
        })?;
        if n as usize != size_of::<Msg>() { return Err(Error::other("connection closed or short message")); }
        Ok((msg, files))
    }
}

fn with_header<T>(msg: &mut Msg, f: impl FnOnce(*mut libc::msghdr) -> Result<T>) -> Result<T> {
    let mut control = [0u64; 8];
    let mut iov = libc::iovec { iov_base: msg.as_mut_ptr().cast(), iov_len: size_of::<Msg>() };
    let mut m: libc::msghdr = unsafe { std::mem::zeroed() };
    m.msg_iov = &mut iov;
    m.msg_iovlen = 1;
    m.msg_control = control.as_mut_ptr().cast();
    m.msg_controllen = unsafe { libc::CMSG_SPACE(4 * MAX_FILES as u32) } as _;
    f(&mut m)
}

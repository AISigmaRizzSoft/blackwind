// SPDX-License-Identifier: MIT
//! The only crate that talks to the operating system.
//!
//! Each platform module provides the same items, and the build picks one:
//!
//! - [`Handle`]: an owned reference to a system object that can be sent to
//!   another process.
//! - [`Channel`]: a two-way connection that keeps message boundaries and
//!   carries handles.
//! - [`SharedMemory`]: memory two processes can map.
//! - [`Pipe`]: a stream of bytes, whose ends can be sent as handles.
//! - [`Process`]: a started program.
//! - [`Library`]: functions from a shared library of ours.
//! - [`wait`]: sleep until any [`Source`] is ready.
//! - [`Naps`]: whether the computer was asleep.
//! - `auth`: whether a password is the user's.
//! - `console`: the computer's own screen and input, if that feature is on.
//! - [`successor`]: going on as a newer version of the same program.
//! - `gpu`: pictures in the memory of graphics cards. A computer may have none.
//!
//! Nothing outside this crate may use platform APIs directly. Interface layers
//! whose protocol is itself tied to a platform get what they need from `unix`,
//! which nothing else may use.

#[cfg(target_os = "linux")]
pub mod auth;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(all(target_os = "linux", feature = "console"))]
pub mod console;
#[cfg(target_os = "linux")]
pub mod gpu;
#[cfg(target_os = "linux")]
pub mod paint;
#[cfg(target_os = "linux")]
pub mod successor;
#[cfg(target_os = "linux")]
pub mod unix;

#[cfg(not(target_os = "linux"))]
compile_error!("bwos has no implementation for this platform yet");

/// Largest message a [`Channel`] carries.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Most handles one message carries.
pub const MAX_HANDLES: usize = 8;

/// Result of a non-blocking receive.
pub enum Received {
    Message(Vec<u8>, Vec<Handle>),
    Empty,
    /// The other side is gone, or sent something that breaks the rules above.
    Closed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

/// Something to [`wait`] for.
pub struct Wait<'a> {
    pub source: &'a dyn Source,
    /// Wake when there is something to read. It always wakes when closed.
    pub readable: bool,
    /// Wake when there is room to send.
    pub writable: bool,
}

impl<'a> Wait<'a> {
    pub fn read(source: &'a dyn Source) -> Self {
        Wait { source, readable: true, writable: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn pipes_never_block() {
        let (from, to) = pipe().unwrap();
        let mut part = [0; 9];
        assert_eq!(from.read(&mut part).unwrap(), None);
        // An end that went through another process.
        let to = Pipe::from_handle(to.into_handle()).unwrap();
        assert_eq!(to.write(b"hey").unwrap(), Some(3));
        assert_eq!(from.read(&mut part).unwrap(), Some(3));
        while to.write(&[0; 4096]).unwrap().is_some() {}
        drop(to);
        while from.read(&mut part).unwrap().unwrap() > 0 {}
        let (from, to) = pipe().unwrap();
        drop(from);
        assert!(to.write(b"hey").is_err());
    }

    #[test]
    fn channel_carries_messages_and_handles() {
        let (a, b) = Channel::pair().unwrap();
        assert!(matches!(b.recv().unwrap(), Received::Empty));
        let memory = SharedMemory::create(4096).unwrap();
        memory.store(3, 77);
        a.send(b"one", &[&memory.handle().unwrap()]).unwrap();
        a.send(b"two", &[]).unwrap();
        assert_eq!(wait(&[Wait::read(&b)], None).unwrap(), [true]);
        let Received::Message(bytes, mut handles) = b.recv().unwrap() else { panic!() };
        assert_eq!(bytes, b"one");
        let opened = SharedMemory::open(handles.remove(0), Access::ReadOnly).unwrap();
        assert_eq!(opened.load(3), 77);
        assert!(matches!(b.recv().unwrap(), Received::Message(m, h) if m == b"two" && h.is_empty()));
        drop(a);
        // Processes that other tests start may have a copy for a moment.
        assert_eq!(wait(&[Wait::read(&b)], None).unwrap(), [true]);
        assert!(matches!(b.recv().unwrap(), Received::Closed));
    }

    #[test]
    fn full_channel_does_not_block() {
        let (a, _b) = Channel::pair().unwrap();
        let sent = (0..100_000).take_while(|_| a.try_send(&[0; 1024], &[]).unwrap()).count();
        assert!(sent > 0 && sent < 100_000);
        assert!(a.try_send(&vec![0; MAX_MESSAGE + 1], &[]).is_err());
    }

    #[test]
    fn restricted_memory_cannot_be_opened_for_writing() {
        let memory = SharedMemory::create(4096).unwrap();
        memory.restrict_writes().unwrap();
        memory.store(0, 5); // the creator still can
        assert!(SharedMemory::open(memory.handle().unwrap(), Access::ReadWrite).is_err());
        assert_eq!(SharedMemory::open(memory.handle().unwrap(), Access::ReadOnly).unwrap().load(0), 5);
    }

    #[test]
    #[should_panic]
    fn memory_access_is_bounds_checked() {
        SharedMemory::create(4096).unwrap().load(1024);
    }

    #[test]
    fn wait_times_out() {
        let (a, _b) = Channel::pair().unwrap();
        assert_eq!(wait(&[Wait::read(&a)], Some(Duration::from_millis(5))).unwrap(), [false]);
    }

    #[test]
    fn process_exit_is_waitable() {
        let (_ours, theirs) = Channel::pair().unwrap();
        let mut p = Process::spawn("/bin/sh".as_ref(), &["-c".into(), "exit 7".into()], &[], theirs, None).unwrap();
        assert_eq!(wait(&[Wait::read(&p)], Some(Duration::from_secs(5))).unwrap(), [true]);
        assert_eq!(p.exit_code().unwrap(), Some(7));
    }
}

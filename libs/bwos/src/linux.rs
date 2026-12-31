// SPDX-License-Identifier: MIT
//! Linux: Unix sockets, sealed memory files, pidfds and poll.
use crate::{Access, Received, Wait, MAX_HANDLES, MAX_MESSAGE};
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::mem::ManuallyDrop;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

pub(crate) const CHANNEL_VAR: &str = "BW_CHANNEL";

fn check(r: i32) -> Result<i32> {
    if r < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(r)
    }
}

pub struct Handle(pub(crate) OwnedFd);

/// Handles are numbers between a program and our shared libraries, as each has its own copy of this crate.
impl Handle {
    pub fn number(&self) -> i64 {
        self.0.as_raw_fd().into()
    }
    /// Whoever gets the number has to close it.
    pub fn into_number(self) -> i64 {
        std::os::fd::IntoRawFd::into_raw_fd(self.0).into()
    }
    /// # Safety
    /// It has to come from [`Handle::into_number`], and only once.
    pub unsafe fn from_number(n: i64) -> Handle {
        Handle(unsafe { OwnedFd::from_raw_fd(n as RawFd) })
    }
    /// Use someone else's handle for a moment.
    ///
    /// # Safety
    /// It has to stay open for as long.
    pub unsafe fn borrowed(n: i64) -> ManuallyDrop<Handle> {
        ManuallyDrop::new(unsafe { Handle::from_number(n) })
    }
}

/// Something in a shared library to wait for.
pub struct Elsewhere(RawFd);

impl Elsewhere {
    pub fn new(number: i64) -> Elsewhere {
        Elsewhere(number as RawFd)
    }
}

impl Source for Elsewhere {
    fn raw(&self) -> RawFd {
        self.0
    }
}

/// Something in a shared library that says what to wait for each time.
pub struct Live(pub Box<dyn Fn() -> i64>);

impl Source for Live {
    fn raw(&self) -> RawFd {
        self.0() as RawFd
    }
}

/// The other way round, for [`Elsewhere`].
pub fn number_of(source: &dyn Source) -> i64 {
    source.raw().into()
}

/// Something [`wait`] can watch.
pub trait Source {
    #[doc(hidden)]
    fn raw(&self) -> RawFd;
}

/// Sleep until a source is ready or closed. Returns readiness per source; all
/// false means the timeout passed.
pub fn wait(sources: &[Wait], timeout: Option<Duration>) -> Result<Vec<bool>> {
    let mut fds: Vec<libc::pollfd> = sources
        .iter()
        .map(|w| libc::pollfd {
            fd: w.source.raw(),
            events: if w.readable { libc::POLLIN } else { 0 } | if w.writable { libc::POLLOUT } else { 0 },
            revents: 0,
        })
        .collect();
    let deadline = timeout.map(|t| Instant::now() + t);
    loop {
        let ms = match deadline {
            // Round up, so a short timeout doesn't become a busy loop.
            Some(d) => {
                d.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000).min(i32::MAX as u128) as i32
            }
            None => -1,
        };
        match check(unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) }) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            r => r?,
        };
        return Ok(fds.iter().map(|f| f.revents != 0).collect());
    }
}

pub struct Channel(OwnedFd);

impl Source for Channel {
    fn raw(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl Channel {
    pub fn pair() -> Result<(Channel, Channel)> {
        let mut fds = [0; 2];
        let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        check(unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, fds.as_mut_ptr()) })?;
        Ok(unsafe { (Channel(OwnedFd::from_raw_fd(fds[0])), Channel(OwnedFd::from_raw_fd(fds[1]))) })
    }

    /// The channel this process was started with. Can be taken once.
    pub fn inherited() -> Result<Channel> {
        static TAKEN: AtomicBool = AtomicBool::new(false);
        let missing = || Error::new(ErrorKind::NotFound, "not started by systemb");
        let fd: RawFd = std::env::var(CHANNEL_VAR).ok().and_then(|v| v.parse().ok()).ok_or_else(missing)?;
        if TAKEN.swap(true, Ordering::Relaxed) {
            return Err(Error::other("channel already taken"));
        }
        check(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
        Ok(Channel(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub fn into_handle(self) -> Handle {
        Handle(self.0)
    }

    pub fn from_handle(h: Handle) -> Channel {
        Channel(h.0)
    }

    /// Send without blocking. False means the channel is full.
    pub fn try_send(&self, bytes: &[u8], handles: &[&Handle]) -> Result<bool> {
        if bytes.is_empty() || bytes.len() > MAX_MESSAGE || handles.len() > MAX_HANDLES {
            return Err(Error::new(ErrorKind::InvalidInput, "message size"));
        }
        let mut control = [0u64; 8];
        let mut iov = libc::iovec { iov_base: bytes.as_ptr() as *mut _, iov_len: bytes.len() };
        let r = unsafe {
            let mut m: libc::msghdr = std::mem::zeroed();
            m.msg_iov = &mut iov;
            m.msg_iovlen = 1;
            if !handles.is_empty() {
                let size = 4 * handles.len() as u32;
                m.msg_control = control.as_mut_ptr().cast();
                m.msg_controllen = libc::CMSG_SPACE(size) as _;
                assert!(m.msg_controllen as usize <= size_of_val(&control));
                let c = libc::CMSG_FIRSTHDR(&m);
                (*c).cmsg_level = libc::SOL_SOCKET;
                (*c).cmsg_type = libc::SCM_RIGHTS;
                (*c).cmsg_len = libc::CMSG_LEN(size) as _;
                for (i, h) in handles.iter().enumerate() {
                    libc::CMSG_DATA(c).cast::<RawFd>().add(i).write_unaligned(h.0.as_raw_fd());
                }
            }
            check(libc::sendmsg(self.raw(), &m, libc::MSG_NOSIGNAL) as i32)
        };
        match r {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Send, waiting for room if needed.
    pub fn send(&self, bytes: &[u8], handles: &[&Handle]) -> Result<()> {
        while !self.try_send(bytes, handles)? {
            wait(&[Wait { source: self, readable: true, writable: true }], None)?;
        }
        Ok(())
    }

    pub fn recv(&self) -> Result<Received> {
        let mut bytes = vec![0u8; MAX_MESSAGE];
        let mut control = [0u64; 8];
        let mut handles = Vec::new();
        let mut iov = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: bytes.len() };
        let (n, flags) = unsafe {
            let mut m: libc::msghdr = std::mem::zeroed();
            m.msg_iov = &mut iov;
            m.msg_iovlen = 1;
            m.msg_control = control.as_mut_ptr().cast();
            m.msg_controllen = libc::CMSG_SPACE(4 * MAX_HANDLES as u32) as _;
            let n = match check(libc::recvmsg(self.raw(), &mut m, libc::MSG_CMSG_CLOEXEC) as i32) {
                Ok(n) => n as usize,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(Received::Empty),
                Err(e) if e.kind() == ErrorKind::ConnectionReset => return Ok(Received::Closed),
                Err(e) => return Err(e),
            };
            let mut c = libc::CMSG_FIRSTHDR(&m);
            while !c.is_null() {
                if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                    let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                    for i in 0..count {
                        let fd = libc::CMSG_DATA(c).cast::<RawFd>().add(i).read_unaligned();
                        handles.push(Handle(OwnedFd::from_raw_fd(fd)));
                    }
                }
                c = libc::CMSG_NXTHDR(&m, c);
            }
            (n, m.msg_flags)
        };
        // Empty messages can't be sent, so zero bytes means end of stream.
        if n == 0 || flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
            return Ok(Received::Closed);
        }
        bytes.truncate(n);
        Ok(Received::Message(bytes, handles))
    }
}

/// One end of a stream of bytes. Never blocks.
pub struct Pipe(File);

impl Source for Pipe {
    fn raw(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

/// The end to read from, and the one to write to.
pub fn pipe() -> Result<(Pipe, Pipe)> {
    let mut fds = [0; 2];
    check(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) })?;
    let [from, to] = fds.map(|fd| Pipe(unsafe { File::from_raw_fd(fd) }));
    Ok((from, to))
}

impl Pipe {
    pub fn from_handle(h: Handle) -> Result<Pipe> {
        let fd = h.0.as_raw_fd();
        let flags = check(unsafe { libc::fcntl(fd, libc::F_GETFL) })?;
        check(unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) })?;
        Ok(Pipe(h.0.into()))
    }

    pub fn into_handle(self) -> Handle {
        Handle(self.0.into())
    }

    /// Read some bytes. None if there are none yet, and zero at the end.
    pub fn read(&self, to: &mut [u8]) -> Result<Option<usize>> {
        retry(|| (&self.0).read(to))
    }

    /// Write some of the bytes. None if there is no room now.
    pub fn write(&self, from: &[u8]) -> Result<Option<usize>> {
        retry(|| (&self.0).write(from))
    }
}

fn retry(mut f: impl FnMut() -> Result<usize>) -> Result<Option<usize>> {
    loop {
        match f() {
            Ok(n) => return Ok(Some(n)),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Memory shared between processes, accessed as 32-bit words.
///
/// The other side may write at any time, so every access is atomic and bounds
/// checked. The size is fixed when it is created and can't change, because
/// touching memory that shrank would kill the reader.
pub struct SharedMemory {
    file: OwnedFd,
    at: *mut AtomicU32,
    words: usize,
    access: Access,
}

pub(crate) const FIXED_SIZE: i32 = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW;

// SAFETY: the memory is only reached through atomics, and belongs to this until it is dropped.
unsafe impl Send for SharedMemory {}
unsafe impl Sync for SharedMemory {}

impl SharedMemory {
    /// `bytes` is rounded up to a whole word.
    pub fn create(bytes: usize) -> Result<Self> {
        let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
        let file = unsafe { File::from_raw_fd(check(libc::memfd_create(c"blackwind".as_ptr(), flags))?) };
        file.set_len(bytes.div_ceil(4) as u64 * 4)?;
        check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, FIXED_SIZE) })?;
        Self::open(Handle(file.into()), Access::ReadWrite)
    }

    /// Map memory received from another process. Refuses anything that isn't
    /// fixed-size shared memory.
    pub fn open(handle: Handle, access: Access) -> Result<Self> {
        let seals = check(unsafe { libc::fcntl(handle.0.as_raw_fd(), libc::F_GET_SEALS) })?;
        if seals & FIXED_SIZE != FIXED_SIZE {
            return Err(Error::new(ErrorKind::InvalidData, "memory size is not fixed"));
        }
        let file = File::from(handle.0);
        let words = file.metadata()?.len() as usize / 4;
        if words == 0 {
            return Err(Error::new(ErrorKind::InvalidData, "memory is empty"));
        }
        let prot = libc::PROT_READ | if access == Access::ReadWrite { libc::PROT_WRITE } else { 0 };
        let at = unsafe { libc::mmap(std::ptr::null_mut(), words * 4, prot, libc::MAP_SHARED, file.as_raw_fd(), 0) };
        if at == libc::MAP_FAILED {
            return Err(Error::last_os_error());
        }
        Ok(SharedMemory { file: file.into(), at: at.cast(), words, access })
    }

    /// A handle to send to another process.
    pub fn handle(&self) -> Result<Handle> {
        Ok(Handle(self.file.try_clone()?))
    }

    /// Where it is, how many words it has, the number of its handle, and whether it can be written. For our shared
    /// libraries, like the numbers of handles.
    pub fn parts(&self) -> (*const (), usize, i64, bool) {
        (self.at.cast_const().cast(), self.words, self.file.as_raw_fd().into(), self.access == Access::ReadWrite)
    }

    /// Use someone else's for a moment.
    ///
    /// # Safety
    /// The parts have to come from [`SharedMemory::parts`], and that memory has to stay for as long.
    pub unsafe fn borrowed((at, words, file, writable): (*const (), usize, i64, bool)) -> ManuallyDrop<SharedMemory> {
        let access = if writable { Access::ReadWrite } else { Access::ReadOnly };
        let file = unsafe { OwnedFd::from_raw_fd(file as RawFd) };
        ManuallyDrop::new(SharedMemory { file, at: at.cast_mut().cast(), words, access })
    }

    /// From now on nobody else can open this for writing. Existing mappings,
    /// including this one, are not affected.
    pub fn restrict_writes(&self) -> Result<()> {
        check(unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_FUTURE_WRITE) })?;
        Ok(())
    }

    /// Size in 32-bit words.
    pub fn words(&self) -> usize {
        self.words
    }

    fn atoms(&self) -> &[AtomicU32] {
        // The mapping is valid for `words`, never moves and lives as long as self.
        unsafe { std::slice::from_raw_parts(self.at, self.words) }
    }

    /// Where it begins, for a driver that copies from it.
    pub(crate) fn address(&self) -> *const u32 {
        self.at.cast()
    }

    fn writable(&self) -> &[AtomicU32] {
        assert!(self.access == Access::ReadWrite, "memory is read-only");
        self.atoms()
    }

    /// Everything the other side stored before the value read here is visible.
    pub fn load(&self, word: usize) -> u32 {
        self.atoms()[word].load(Ordering::Acquire)
    }

    pub fn store(&self, word: usize, value: u32) {
        self.writable()[word].store(value, Ordering::Release)
    }

    /// Bulk copy with no ordering, for pixels.
    pub fn copy_out(&self, start: usize, to: &mut [u32]) {
        let from = &self.atoms()[start..start + to.len()];
        to.iter_mut().zip(from).for_each(|(t, f)| *t = f.load(Ordering::Relaxed));
    }

    pub fn copy_in(&self, start: usize, from: &[u32]) {
        let to = &self.writable()[start..start + from.len()];
        to.iter().zip(from).for_each(|(t, f)| t.store(*f, Ordering::Relaxed));
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.at.cast(), self.words * 4) };
    }
}

/// A started program. Dropping it kills the program.
pub struct Process {
    pub(crate) id: libc::pid_t,
    pub(crate) pidfd: OwnedFd,
    /// Once it has ended and the system has forgotten it.
    pub(crate) exit: Option<i32>,
}

/// Readable once the process has exited.
impl Source for Process {
    fn raw(&self) -> RawFd {
        self.pidfd.as_raw_fd()
    }
}

impl Process {
    /// Start a program that can pick up `channel` with [`Channel::inherited`].
    /// Its output, and that of programs it starts, goes to `log` or else where
    /// ours goes.
    pub fn spawn(
        program: &Path,
        args: &[String],
        env: &[(&str, &str)],
        channel: Channel,
        log: Option<File>,
    ) -> Result<Process> {
        let fd = channel.raw();
        let mut command = Command::new(program);
        command.args(args).envs(env.iter().copied()).env(CHANNEL_VAR, fd.to_string()).stdin(Stdio::null());
        if let Some(log) = log {
            command.stdout(log.try_clone()?).stderr(log);
        }
        // Runs in the child only; fcntl is safe between fork and exec.
        unsafe { command.pre_exec(move || check(libc::fcntl(fd, libc::F_SETFD, 0)).map(|_| ())) };
        Process::start(command)
    }

    fn start(mut command: Command) -> Result<Process> {
        let mut child = command.spawn()?;
        let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) } as RawFd;
        match check(pidfd) {
            Ok(fd) => Ok(Process { id: child.id() as _, pidfd: unsafe { OwnedFd::from_raw_fd(fd) }, exit: None }),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }

    /// Its number among all processes.
    pub fn number(&self) -> u32 {
        self.id as u32
    }

    /// None while running. Death by signal N is reported as 128 + N.
    pub fn exit_code(&mut self) -> Result<Option<i32>> {
        self.wait_for(libc::WNOHANG)
    }

    /// The system only says it once.
    fn wait_for(&mut self, how: i32) -> Result<Option<i32>> {
        while self.exit.is_none() {
            let mut status = 0;
            // SAFETY: it is our child, and nobody else waits for it.
            match check(unsafe { libc::waitpid(self.id, &mut status, how) }) {
                Ok(0) => break,
                Ok(_) => {
                    let s = ExitStatus::from_raw(status);
                    self.exit = Some(s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)));
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(self.exit)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.exit.is_none() && !crate::successor::is_trial() {
            // SAFETY: its number stays taken until we have waited for it.
            unsafe { libc::kill(self.id, libc::SIGKILL) };
            let _ = self.wait_for(0);
        }
    }
}

/// An app that has nothing to do with us, together with everything that it starts.
///
/// Between us and the app is its keeper, a process that does nothing but wait. Whatever is left behind by a program
/// that ends becomes a child of the keeper, also if it tried to detach itself. So the keeper is among the
/// [`crate::starters_of`] each of the app's processes, and stays until the last one has ended. Only what other
/// programs start for the app isn't part of it.
///
/// Wait for it to know when the app has ended, and after that, when all that it has left behind has ended too.
/// Dropping it kills the app, but not what it has left behind.
pub struct App {
    pub(crate) keeper: Process,
    /// The keeper writes here how the app has ended. None if a version without keepers started it.
    pub(crate) end: Option<OwnedFd>,
    pub(crate) exit: Option<i32>,
}

impl Source for App {
    fn raw(&self) -> RawFd {
        self.end.as_ref().filter(|_| self.exit.is_none()).map_or(self.keeper.raw(), |e| e.as_raw_fd())
    }
}

impl App {
    /// Start it in the user's home. It is told to end when we are gone.
    ///
    /// It gets a process session of its own, which programs that it starts share.
    /// That is how a layer knows which connections belong to one app.
    pub fn spawn(program: &str, args: &[String], env: &[(&str, &str)]) -> Result<App> {
        let mut command = Command::new(program);
        command.args(args).envs(env.iter().copied()).env_remove(CHANNEL_VAR).stdin(Stdio::null());
        if let Some(home) = std::env::var_os("HOME").filter(|h| Path::new(h).is_dir()) {
            command.current_dir(home);
        }
        let mut ends = [0; 2];
        check(unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) })?;
        // SAFETY: nobody else has them.
        let [end, theirs] = ends.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
        let to = theirs.as_raw_fd();
        // SAFETY: runs in the child only, and all of it is plain system calls.
        unsafe {
            command.pre_exec(move || {
                check(libc::setsid())?;
                check(libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1))?;
                check(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL))?;
                // What is meant for the app doesn't end its keeper.
                let (mut all, mut before) = (std::mem::zeroed(), std::mem::zeroed());
                libc::sigfillset(&mut all);
                check(libc::sigprocmask(libc::SIG_SETMASK, &all, &mut before))?;
                match check(libc::fork())? {
                    0 => {
                        check(libc::sigprocmask(libc::SIG_SETMASK, &before, std::ptr::null_mut()))?;
                        check(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM)).map(|_| ())
                    }
                    app => keep(app, to),
                }
            })
        };
        Ok(App { keeper: Process::start(command)?, end: Some(end), exit: None })
    }

    /// Tell it, and what it has started, that it should end.
    pub fn ask_to_end(&mut self) {
        // The keeper leads their group, and its number stays taken as long as we have it.
        if self.exit_code().is_ok_and(|e| e.is_none()) {
            unsafe { libc::kill(-self.keeper.id, libc::SIGTERM) };
        }
    }

    /// None while the app itself is running. Death by signal N is reported as 128 + N.
    pub fn exit_code(&mut self) -> Result<Option<i32>> {
        let Some(end) = &self.end else { return self.keeper.exit_code() };
        if self.exit.is_none() {
            let mut code = [0; 4];
            // SAFETY: there is room for as much.
            match check(unsafe { libc::read(end.as_raw_fd(), code.as_mut_ptr().cast(), 4) } as i32) {
                Ok(4) => self.exit = Some(i32::from_ne_bytes(code)),
                // Somebody has killed the keeper, and the app with it.
                Ok(_) => self.exit = Some(128 + libc::SIGKILL),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(self.exit)
    }

    /// Whether any of its processes is left.
    pub fn is_there(&mut self) -> bool {
        matches!(self.keeper.exit_code(), Ok(None))
    }

    /// Its number among the [`crate::starters_of`] its processes.
    pub fn number(&self) -> u32 {
        self.keeper.id as u32
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // One without a keeper is killed as any other process.
        if self.end.is_some() && self.is_there() && !crate::successor::is_trial() {
            // SAFETY: its number stays taken until we have waited for it.
            unsafe { libc::kill(self.keeper.id, libc::SIGUSR1) };
            let _ = self.keeper.wait_for(0);
        }
    }
}

/// What the keeper of an app does, with all signals blocked. This is still a copy of the program that starts the app,
/// so it only makes plain system calls.
fn keep(app: libc::pid_t, to: RawFd) -> ! {
    // SAFETY: nothing here touches memory other than its own variables.
    unsafe {
        // Somebody may wait until all copies of the others are closed.
        libc::syscall(libc::SYS_close_range, 0, to - 1, 0);
        libc::syscall(libc::SYS_close_range, to + 1, u32::MAX, 0);
        libc::chdir(c"/".as_ptr());
        libc::prctl(libc::PR_SET_NAME, c"bw-app".as_ptr());
        let mut wanted = std::mem::zeroed();
        libc::sigemptyset(&mut wanted);
        libc::sigaddset(&mut wanted, libc::SIGCHLD);
        libc::sigaddset(&mut wanted, libc::SIGUSR1);
        let (mut is_running, mut is_dropped) = (true, false);
        loop {
            let mut status = 0;
            match libc::waitpid(-1, &mut status, libc::WNOHANG) {
                0 if is_dropped && !is_running => libc::_exit(0),
                0 => {
                    if libc::sigwaitinfo(&wanted, std::ptr::null_mut()) == libc::SIGUSR1 {
                        is_dropped = true;
                        // One that belongs to another user now can't be killed.
                        if is_running && libc::kill(app, libc::SIGKILL) < 0 {
                            libc::_exit(0);
                        }
                    }
                }
                p if p == app => {
                    is_running = false;
                    let signal = libc::WTERMSIG(status);
                    let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { 128 + signal };
                    libc::write(to, (&raw const code).cast(), 4);
                    libc::close(to);
                }
                // None is left.
                p if p < 0 => libc::_exit(0),
                _ => {}
            }
        }
    }
}

/// The folder for what the user has set. It may not exist yet.
pub fn settings_folder() -> Option<PathBuf> {
    let folder = variable("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(home_folder()?.join(".config")))?;
    Some(folder.join("blackwind"))
}

/// The folder for what the user has installed or made. It may not exist yet.
pub fn data_folder() -> Option<PathBuf> {
    let folder = variable("XDG_DATA_HOME").map(PathBuf::from).filter(|f| f.is_absolute());
    Some(folder.or_else(|| Some(home_folder()?.join(".local/share")))?.join("blackwind"))
}

/// The same, and then those for what is installed for all users.
pub fn data_folders() -> Vec<PathBuf> {
    let system = variable("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let system: Vec<PathBuf> = std::env::split_paths(&system).filter(|f| f.is_absolute()).collect();
    data_folder().into_iter().chain(system.into_iter().map(|f| f.join("blackwind"))).collect()
}

/// A folder for what programs remember by themselves. Only the user can read it.
pub fn state_folder() -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let var = |n| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let folder = var("XDG_STATE_HOME").or_else(|| Some(var("HOME")?.join(".local/state")));
    let folder = folder.ok_or_else(|| Error::other("neither XDG_STATE_HOME nor HOME is set"))?.join("blackwind");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
    Ok(folder)
}

/// A folder for files that only the user can read, and that are gone after they log out.
pub fn private_folder() -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| Error::other("XDG_RUNTIME_DIR is not set"))?;
    let folder = Path::new(&folder).join("blackwind");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    let about = std::fs::symlink_metadata(&folder)?;
    match about.is_dir() && about.uid() == crate::unix::user() && about.mode() & 0o077 == 0 {
        true => Ok(folder),
        false => Err(Error::other(format!("{} isn't private", folder.display()))),
    }
}

fn variable(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

pub fn home_folder() -> Option<PathBuf> {
    variable("HOME").map(PathBuf::from).filter(|h| h.is_absolute())
}

/// The user's own folder for a purpose, by its English name. They may have given it another name.
fn own_folder(purpose: &str, home: &Path) -> Option<PathBuf> {
    let settings = variable("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let named = std::fs::read_to_string(settings.join("user-dirs.dirs")).ok();
    let own = named.and_then(|t| named_in(&t, purpose, home)).unwrap_or_else(|| home.join(purpose));
    // Programs say that a folder isn't used by naming all of the user's files.
    (own != home && own.is_absolute()).then_some(own)
}

/// Where the user keeps pictures, and where the system has some for the desktop.
/// Not all of them have to exist.
pub fn picture_folders() -> Vec<PathBuf> {
    let own = own_folder("Pictures", &home_folder().unwrap_or_default());
    own.into_iter().chain(wallpaper_folders()).filter(|f| f.is_absolute()).collect()
}

/// Where the system has pictures for the desktop. Not all of them have to exist.
pub fn wallpaper_folders() -> Vec<PathBuf> {
    let home = home_folder().unwrap_or_default();
    let data = variable("XDG_DATA_HOME").map_or(home.join(".local/share"), PathBuf::from);
    let system = variable("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let all = std::iter::once(data).chain(std::env::split_paths(&system)).map(|d| d.join("backgrounds"));
    all.filter(|f| f.is_absolute()).collect()
}

/// The folders that users keep their files in, as far as they exist. Home comes first.
pub fn user_folders() -> Vec<PathBuf> {
    let Some(home) = home_folder() else { return vec![] };
    let mut all = vec![home.clone()];
    for purpose in ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"] {
        all.extend(own_folder(purpose, &home).filter(|f| !all.contains(f) && f.is_dir()));
    }
    all
}

/// Where disks, sticks and shares are that the system doesn't need for itself.
pub fn drives() -> Vec<PathBuf> {
    drives_in(&std::fs::read_to_string("/proc/self/mounts").unwrap_or_default())
}

fn drives_in(mounts: &str) -> Vec<PathBuf> {
    const SHARES: [&str; 6] = ["nfs", "nfs4", "cifs", "smb3", "fuse.sshfs", "fuse.rclone"];
    const SYSTEM: [&str; 9] = ["/boot", "/efi", "/etc", "/nix", "/run/host", "/snap", "/usr", "/var", "/tmp"];
    let mut all: Vec<PathBuf> = vec![];
    for line in mounts.lines() {
        let mut words = line.split(' ');
        let (Some(from), Some(place), Some(kind)) = (words.next(), words.next(), words.next()) else { continue };
        // Spaces and a few others are written as numbers.
        let at = ["\\040", "\\011", "\\012", "\\134"].iter().zip([" ", "\t", "\n", "\\"]);
        let at = at.fold(place.to_string(), |at, (code, real)| at.replace(code, real));
        let at = PathBuf::from(at);
        let is_disk = from.starts_with("/dev/") && !from.starts_with("/dev/loop");
        let is_system =
            [Path::new("/"), Path::new("/home")].contains(&&*at) || SYSTEM.iter().any(|s| at.starts_with(s));
        if (is_disk || SHARES.contains(&kind)) && !is_system && !all.contains(&at) {
            all.push(at);
        }
    }
    all
}

/// The folder with this purpose in the text of `user-dirs.dirs`.
fn named_in(text: &str, purpose: &str, home: &Path) -> Option<PathBuf> {
    // One of them goes by a shorter name.
    let name = if purpose == "Downloads" { "DOWNLOAD".into() } else { purpose.to_uppercase() };
    let start = format!("XDG_{name}_DIR=");
    let value = text.lines().rev().find_map(|l| l.trim().strip_prefix(&*start))?;
    let value = value.trim().trim_matches('"');
    Some(match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_matches('/')),
        None => value.into(),
    })
}

/// A moment in the user's time zone. Months and weekdays count from 0, weekdays
/// from Sunday.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: usize,
    pub day: u32,
    pub weekday: usize,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

pub fn local_time() -> LocalTime {
    local_time_at(std::time::SystemTime::now())
}

pub fn local_time_at(when: std::time::SystemTime) -> LocalTime {
    let now = match when.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => after.as_secs() as libc::time_t,
        Err(before) => -(before.duration().as_secs() as libc::time_t),
    };
    // All zeros is a valid value, and the call fills it in.
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut t) };
    LocalTime {
        year: t.tm_year + 1900,
        month: t.tm_mon as usize % 12,
        day: t.tm_mday as u32,
        weekday: t.tm_wday as usize % 7,
        hour: t.tm_hour as u32,
        minute: t.tm_min as u32,
        second: t.tm_sec as u32,
    }
}

/// Notices when the computer has been asleep. [`wait`] wakes for it then.
pub struct Naps {
    timer: OwnedFd,
    /// The time spent asleep so far.
    asleep: Duration,
}

impl Source for Naps {
    fn raw(&self) -> RawFd {
        self.timer.as_raw_fd()
    }
}

impl Naps {
    pub fn new() -> Result<Naps> {
        // SAFETY: a new descriptor, which nobody else has.
        let timer = unsafe {
            let fd = libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_NONBLOCK | libc::TFD_CLOEXEC);
            if fd < 0 {
                return Err(Error::last_os_error());
            }
            OwnedFd::from_raw_fd(fd)
        };
        let naps = Naps { timer, asleep: time_asleep() };
        naps.arm()?;
        Ok(naps)
    }

    /// Far away, but the kernel ends it early when the clock is set, which waking up does.
    fn arm(&self) -> Result<()> {
        // SAFETY: plain numbers.
        let set = unsafe {
            let mut far: libc::itimerspec = std::mem::zeroed();
            far.it_value.tv_sec = libc::time_t::MAX / 2;
            let flags = libc::TFD_TIMER_ABSTIME | libc::TFD_TIMER_CANCEL_ON_SET;
            libc::timerfd_settime(self.timer.as_raw_fd(), flags, &far, std::ptr::null_mut())
        };
        // It says so once more if the clock was set just now.
        if set < 0 && Error::last_os_error().raw_os_error() != Some(libc::ECANCELED) {
            return Err(Error::last_os_error());
        }
        Ok(())
    }

    /// Whether it was asleep since the last call.
    pub fn just_ended(&mut self) -> bool {
        let mut count = 0u64;
        // SAFETY: it writes these 8 bytes at most. Setting the clock is an error here.
        let read = unsafe { libc::read(self.timer.as_raw_fd(), (&raw mut count).cast(), 8) };
        if read >= 0 || Error::last_os_error().kind() != ErrorKind::WouldBlock {
            let _ = self.arm();
        }
        // The clock is also set for other reasons.
        let asleep = time_asleep();
        let longer = asleep > self.asleep + Duration::from_millis(500);
        self.asleep = asleep;
        longer
    }
}

/// One clock goes on while the computer sleeps, the other one doesn't.
fn time_asleep() -> Duration {
    let now = |clock| {
        // SAFETY: it only writes to this.
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(clock, &mut t) };
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    };
    let awake = now(libc::CLOCK_MONOTONIC);
    now(libc::CLOCK_BOOTTIME).saturating_sub(awake)
}

/// One of our own shared libraries. It stays loaded until the program ends.
pub struct Library {
    handle: *mut libc::c_void,
    path: std::path::PathBuf,
}

impl Library {
    /// Find `x` as `libx.so`, next to the program or library that asks, or in the folder `lib` next to that one.
    /// Nowhere else, so that nothing with the same name gets in the way.
    pub fn open(name: &str) -> std::result::Result<Library, String> {
        let file = format!("lib{name}.so");
        let here = here().ok_or("can't find out where this program is")?;
        let mut folders = vec![here.clone(), here.with_file_name("lib")];
        // Tests and examples are one folder further down.
        if here.ends_with("deps") || here.ends_with("examples") {
            folders.extend(here.parent().map(Into::into));
        }
        let path = folders.iter().map(|f| f.join(&file)).find(|p| p.is_file());
        let path = path.ok_or(format!("{file} is missing. It should be in {}", here.display()))?;
        let text = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: loading runs the library's own start code. Rust libraries have none that matters.
        let handle = unsafe { libc::dlopen(text.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            let why = unsafe { libc::dlerror() };
            let why = (!why.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(why) }.to_string_lossy().into_owned());
            return Err(why.unwrap_or(format!("{file} can't be loaded")));
        }
        Ok(Library { handle, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn symbol(&self, name: &str) -> Option<*const std::ffi::c_void> {
        let name = std::ffi::CString::new(name).ok()?;
        let at = unsafe { libc::dlsym(self.handle, name.as_ptr()) };
        (!at.is_null()).then_some(at.cast_const())
    }
}

/// The folder of the program or library that this copy of the code is in.
fn here() -> Option<std::path::PathBuf> {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    let found = unsafe { libc::dladdr(here as *const libc::c_void, &mut info) };
    let file =
        (found != 0 && !info.dli_fname.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(info.dli_fname) })?;
    let file: &std::ffi::OsStr = std::os::unix::ffi::OsStrExt::from_bytes(file.to_bytes());
    // For a program this is only how it was called.
    let real = std::fs::canonicalize(file).ok().filter(|_| Path::new(file).components().count() > 1);
    real.or_else(|| std::env::current_exe().ok())?.parent().map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_folder() {
        let read = |text| named_in(text, "Pictures", Path::new("/home/me"));
        let text =
            "# XDG_PICTURES_DIR=\"/old\"\nXDG_MUSIC_DIR=\"$HOME/Musik\"\nXDG_PICTURES_DIR=\"$HOME/Meine Bilder\"\n";
        assert_eq!(read(text).unwrap(), Path::new("/home/me/Meine Bilder"));
        assert_eq!(read("XDG_PICTURES_DIR=\"/data/pictures\"").unwrap(), Path::new("/data/pictures"));
        assert_eq!(read("XDG_PICTURES_DIR=\"$HOME/\"").unwrap(), Path::new("/home/me"));
        assert_eq!(read("XDG_MUSIC_DIR=\"$HOME/Musik\""), None);
    }

    #[test]
    fn drives_of_the_user() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\n/dev/sda1 /boot/efi vfat rw 0 0\nproc /proc proc rw 0 0\n\
            /dev/sda3 /home ext4 rw 0 0\n/dev/sdb1 /run/media/me/My\\040stick vfat rw 0 0\n\
            /dev/loop3 /mnt/image iso9660 ro 0 0\nnas:/all /mnt/nas nfs4 rw 0 0\n/dev/sdc1 /games ext4 rw 0 0\n\
            /dev/sdc1 /games ext4 rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n";
        let expected = ["/run/media/me/My stick", "/mnt/nas", "/games"].map(PathBuf::from);
        assert_eq!(drives_in(mounts), expected);
    }
}

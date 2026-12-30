// SPDX-License-Identifier: MIT
//! For interface layers whose protocol passes file descriptors around, such as
//! Wayland and X11.
use crate::{Channel, Handle, Source};
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, FileExt, FileTypeExt};
use std::path::{Path, PathBuf};

impl From<OwnedFd> for Handle {
    fn from(fd: OwnedFd) -> Self {
        Handle(fd)
    }
}

impl From<Handle> for OwnedFd {
    fn from(h: Handle) -> Self {
        h.0
    }
}

/// Lets [`crate::wait`] watch any file descriptor.
pub struct Watch<T: AsFd>(pub T);

impl<T: AsFd> Source for Watch<T> {
    fn raw(&self) -> RawFd {
        self.0.as_fd().as_raw_fd()
    }
}

/// Run another program in place of this one, as the same process. Only returns if that fails.
pub fn become_program(program: &str, args: &[String], env: &[(&str, std::ffi::OsString)]) -> Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(program).args(args).envs(env.iter().map(|(k, v)| (k, v))).exec()
}

/// Create a folder that other users can't look into.
pub fn private_dir(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// For interfaces in C.
pub fn into_fd(handle: Handle) -> RawFd {
    handle.0.into_raw_fd()
}

/// To wait for it outside of [`crate::wait`].
pub fn fd_of(source: &dyn crate::Source) -> RawFd {
    source.raw()
}

/// What the system's steady clock (`CLOCK_MONOTONIC`) says, to compare with other programs.
pub fn uptime() -> std::time::Duration {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // Can't fail, as every Linux has that clock.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

/// Whether there is such a descriptor.
pub fn is_open(fd: RawFd) -> bool {
    unsafe { libc::fcntl(fd, libc::F_GETFD) >= 0 }
}

/// # Safety
/// It has to belong to the caller.
pub unsafe fn from_fd(fd: RawFd) -> Option<Handle> {
    (fd >= 0).then(|| Handle(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// Where programs of the same user connect to get a [`Channel`].
pub struct Listener(OwnedFd);

impl From<OwnedFd> for Listener {
    fn from(fd: OwnedFd) -> Listener {
        Listener(fd)
    }
}

impl std::os::fd::AsRawFd for Listener {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl Source for Listener {
    fn raw(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

/// A socket for messages, and the address of one in the file system.
fn message_socket(path: &Path) -> Result<(OwnedFd, libc::sockaddr_un)> {
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as _;
    let bytes = path.as_os_str().as_encoded_bytes();
    // One stays zero, for the end.
    if bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return Err(ErrorKind::InvalidInput.into());
    }
    address.sun_path.iter_mut().zip(bytes).for_each(|(a, b)| *a = *b as _);
    let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    let fd = unsafe { libc::socket(libc::AF_UNIX, kind, 0) };
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    Ok((unsafe { OwnedFd::from_raw_fd(fd) }, address))
}

const ADDRESS: libc::socklen_t = size_of::<libc::sockaddr_un>() as _;

impl Listener {
    /// Fails if somebody is listening there already.
    pub fn bind(path: &Path) -> Result<Listener> {
        if connect(path).is_ok() {
            return Err(ErrorKind::AddrInUse.into());
        }
        // Left over from one that crashed.
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
            std::fs::remove_file(path)?;
        }
        let (fd, address) = message_socket(path)?;
        let raw = fd.as_raw_fd();
        if unsafe { libc::bind(raw, (&raw const address).cast(), ADDRESS) } < 0 || unsafe { libc::listen(raw, 64) } < 0
        {
            return Err(Error::last_os_error());
        }
        Ok(Listener(fd))
    }

    /// The next program that wants to connect, and its process number. Those of
    /// other users are turned away. None if there is nobody.
    pub fn accept(&self) -> Option<(Channel, u32)> {
        loop {
            let flags = libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
            let nobody = std::ptr::null_mut();
            let fd = unsafe { libc::accept4(self.0.as_raw_fd(), nobody, std::ptr::null_mut(), flags) };
            if fd < 0 {
                match Error::last_os_error().kind() {
                    ErrorKind::Interrupted | ErrorKind::ConnectionAborted => continue,
                    _ => return None,
                }
            }
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            match peer(&fd) {
                Ok((who, process)) if who == user() => return Some((Channel::from_handle(fd.into()), process)),
                _ => {}
            }
        }
    }
}

/// Connect to a [`Listener`].
pub fn connect(path: &Path) -> Result<Channel> {
    let (fd, address) = message_socket(path)?;
    if unsafe { libc::connect(fd.as_raw_fd(), (&raw const address).cast(), ADDRESS) } < 0 {
        return Err(Error::last_os_error());
    }
    Ok(Channel::from_handle(fd.into()))
}

/// The user this program runs as.
pub fn user() -> u32 {
    unsafe { libc::geteuid() }
}

/// Whose process is at the other end of a socket: user and process number.
pub fn peer(socket: &impl AsFd) -> Result<(u32, u32)> {
    let mut c = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut size = size_of_val(&c) as libc::socklen_t;
    let fd = socket.as_fd().as_raw_fd();
    let to = (&raw mut c).cast();
    if unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, to, &mut size) } < 0 {
        return Err(Error::last_os_error());
    }
    Ok((c.uid, c.pid as u32))
}

/// Which login or terminal session a process belongs to. Programs that start
/// others, such as a browser with its helpers, usually share it with them.
/// True if it is ours as well, which says little.
pub fn session_of(process: u32) -> Option<(u32, bool)> {
    let get = |p: i32| unsafe { libc::getsid(p) };
    let id = get(i32::try_from(process).ok().filter(|p| *p > 0)?);
    (id > 0).then(|| (id as u32, id == get(0)))
}

/// The process that started this one, and so on, without the first of all.
pub fn starters_of(process: u32) -> Vec<u32> {
    let parent = |p: &u32| {
        let text = std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
        // The name before it may have anything in it.
        text.rsplit_once(") ")?.1.split(' ').nth(1)?.parse().ok().filter(|p| *p > 1)
    };
    std::iter::successors(parent(&process), parent).take(64).collect()
}

/// The file that a process runs.
pub fn program_of(process: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{process}/exe")).ok()
}

/// The program that this one runs, if it only runs others that weren't made for this system: `game.exe` in Wine.
pub fn guest_of(process: u32) -> Option<String> {
    let runs = program_of(process)?;
    if !runs.file_name()?.as_encoded_bytes().starts_with(b"wine") {
        return None;
    }
    let line = std::fs::read(format!("/proc/{process}/cmdline")).ok()?;
    guest_in(&line)
}

fn guest_in(line: &[u8]) -> Option<String> {
    // Wine puts the program there as Windows would name it, or it is still on the way to that.
    line.split(|b| *b == 0).take(3).find_map(|word| {
        let name = std::str::from_utf8(word).ok()?.rsplit(['\\', '/']).next()?;
        (name.len() > 4 && name.to_ascii_lowercase().ends_with(".exe")).then(|| name.into())
    })
}

/// The package that the system confines this process to. On Linux that is a Flatpak, whose processes all have a file
/// that they can't change.
pub fn package_of(process: u32) -> Option<String> {
    let file = File::open(format!("/proc/{process}/root/.flatpak-info")).ok()?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(file, 1 << 20), &mut text).ok()?;
    package_in(&text)
}

/// One of the processes in a package
pub fn process_in(package: &str) -> Option<u32> {
    let all = std::fs::read_dir("/proc").ok()?.flatten();
    all.filter_map(|e| e.file_name().to_str()?.parse().ok()).find(|p| package_of(*p).as_deref() == Some(package))
}

fn package_in(text: &str) -> Option<String> {
    let app = text.lines().skip_while(|l| l.trim() != "[Application]").skip(1).take_while(|l| !l.starts_with('['));
    let name = app.filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "name")?.1.trim();
    (!name.is_empty()).then(|| name.into())
}

/// A read-only file that holds these bytes, to hand to apps.
pub fn sealed_file(bytes: &[u8]) -> Result<OwnedFd> {
    let file = memory_file()?;
    file.write_all_at(bytes, 0)?;
    seal(&file, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE)?;
    Ok(file.into())
}

fn memory_file() -> Result<File> {
    let fd = unsafe { libc::memfd_create(c"blackwind".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// What nobody can do with a memory file from now on.
fn seal(file: &File, seals: i32) -> Result<()> {
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals | libc::F_SEAL_SEAL) } < 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

/// System V shared memory of an app, which some X11 apps use for images.
///
/// Unlike [`AppMemory`] it can be mapped: such a segment can't shrink.
pub struct SystemVMemory {
    id: i32,
    at: *mut u8,
    size: usize,
    writable: bool,
}

impl SystemVMemory {
    /// Only takes segments that this user made.
    pub fn attach(id: i32, writable: bool) -> Result<Self> {
        let mut info: libc::shmid_ds = unsafe { std::mem::zeroed() };
        if unsafe { libc::shmctl(id, libc::IPC_STAT, &mut info) } < 0 {
            return Err(Error::last_os_error());
        }
        if info.shm_perm.cuid != user() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let at = unsafe { libc::shmat(id, std::ptr::null(), if writable { 0 } else { libc::SHM_RDONLY }) };
        if at as isize == -1 {
            return Err(Error::last_os_error());
        }
        // Ask again: another segment may have got this number in between.
        let same = unsafe { libc::shmctl(id, libc::IPC_STAT, &mut info) } == 0 && info.shm_perm.cuid == user();
        let memory = SystemVMemory { id, at: at.cast(), size: info.shm_segsz, writable };
        if same {
            Ok(memory)
        } else {
            Err(ErrorKind::PermissionDenied.into())
        }
    }

    /// One that nobody has any more.
    pub fn gone(id: i32) -> Self {
        SystemVMemory { id, at: std::ptr::null_mut(), size: 0, writable: false }
    }

    pub fn id(&self) -> i32 {
        self.id
    }

    pub fn is_writable(&self) -> bool {
        self.writable
    }

    /// None if it doesn't have that many bytes there. The app may write at the
    /// same time, so this is a copy.
    pub fn read(&self, offset: usize, length: usize) -> Option<Vec<u8>> {
        self.has(offset, length)?;
        let mut out = vec![0u8; length];
        // By the C library, since Rust may not look at memory that changes.
        unsafe { libc::memcpy(out.as_mut_ptr().cast(), self.at.add(offset).cast(), length) };
        Some(out)
    }

    pub fn write(&self, offset: usize, bytes: &[u8]) -> Option<()> {
        self.has(offset, bytes.len()).filter(|_| self.writable)?;
        unsafe { libc::memcpy(self.at.add(offset).cast(), bytes.as_ptr().cast(), bytes.len()) };
        Some(())
    }

    fn has(&self, offset: usize, length: usize) -> Option<()> {
        (offset.checked_add(length)? <= self.size).then_some(())
    }
}

impl Drop for SystemVMemory {
    fn drop(&mut self) {
        if !self.at.is_null() {
            unsafe { libc::shmdt(self.at.cast()) };
        }
    }
}

/// Memory an app shares with us, which it may shrink at any time.
///
/// It is read with file reads and never mapped: touching a mapping of a file
/// that shrank would kill this process, and with it every other app.
pub struct AppMemory(File);

impl AppMemory {
    /// Refuses files that aren't in memory, since reading them could block.
    pub fn new(fd: OwnedFd) -> Result<Self> {
        // Only memory files support seals.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) } < 0 {
            return Err(Error::new(ErrorKind::InvalidData, "not a memory file"));
        }
        Ok(AppMemory(File::from(fd)))
    }

    /// Fails if the app has made the file too small.
    pub fn read(&self, offset: u64, to: &mut [u32]) -> Result<()> {
        // Any bytes are valid pixels.
        let bytes = unsafe { std::slice::from_raw_parts_mut(to.as_mut_ptr().cast::<u8>(), to.len() * 4) };
        self.0.read_exact_at(bytes, offset)
    }

    /// New memory of a size that stays, for an app.
    pub fn create(size: u64) -> Result<Self> {
        let file = memory_file()?;
        file.set_len(size)?;
        seal(&file, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW)?;
        Ok(AppMemory(file))
    }

    /// None if it doesn't have that many bytes there.
    pub fn read_bytes(&self, offset: usize, length: usize) -> Option<Vec<u8>> {
        self.has(offset, length)?;
        let mut out = vec![0; length];
        self.0.read_exact_at(&mut out, offset as u64).ok()?;
        Some(out)
    }

    pub fn write_bytes(&self, offset: usize, bytes: &[u8]) -> Option<()> {
        // Writing would make the file longer.
        self.has(offset, bytes.len())?;
        self.0.write_all_at(bytes, offset as u64).ok()
    }

    fn has(&self, offset: usize, length: usize) -> Option<()> {
        (offset.checked_add(length)? as u64 <= self.0.metadata().ok()?.len()).then_some(())
    }
}

impl AsFd for AppMemory {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// Make a number stand for another open file, for a library that has one and doesn't let go of it.
///
/// # Safety
/// The number has to be open, and what it stands for must be exchangeable for whoever owns it.
pub unsafe fn replace(number: RawFd, with: &impl AsFd) -> Result<()> {
    // SAFETY: only affects the number, for which the caller answers.
    match unsafe { libc::dup3(with.as_fd().as_raw_fd(), number, libc::O_CLOEXEC) } {
        -1 => Err(Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_memory_survives_shrinking() {
        let fd = unsafe { libc::memfd_create(c"app".as_ptr(), libc::MFD_CLOEXEC) };
        let file = unsafe { File::from_raw_fd(fd) };
        file.set_len(4096).unwrap();
        let memory = AppMemory::new(file.try_clone().unwrap().into()).unwrap();
        let mut to = [1; 8];
        memory.read(4000, &mut to).unwrap();
        assert_eq!(to, [0; 8]);
        file.set_len(4004).unwrap();
        assert!(memory.read(4000, &mut to).is_err());
        assert!(AppMemory::new(File::open("/dev/zero").unwrap().into()).is_err());
    }

    #[test]
    fn guests_and_packages() {
        let guest = |line: &str| guest_in(line.as_bytes());
        assert_eq!(guest("C:\\Games\\My Game.exe\0-x\0").as_deref(), Some("My Game.exe"));
        assert_eq!(guest("wine\0/home/me/a.EXE\0").as_deref(), Some("a.EXE"));
        assert_eq!((guest("wineserver\0"), guest("")), (None, None));
        let text = "[Application]\nname=org.example.App\nruntime=x\n[Instance]\nname=no\n";
        assert_eq!(package_in(text).as_deref(), Some("org.example.App"));
        assert_eq!(package_in("[Instance]\nname=no\n"), None);
        assert_eq!((package_of(std::process::id()), guest_of(std::process::id())), (None, None));
    }
}

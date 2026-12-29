// SPDX-License-Identifier: MIT
//! Graphics memory that apps draw to by themselves, for compatibility layers.
//!
//! Nothing here draws. Apps get the graphics card's device from their layer, use
//! it with their own drivers, and hand over memory with finished pictures.
use crate::linux::FIXED_SIZE;
use crate::Source;
use std::cell::OnceCell;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn check<T: Default + PartialOrd>(r: T) -> Result<T> {
    if r < T::default() {
        Err(Error::last_os_error())
    } else {
        Ok(r)
    }
}

/// A graphics card, as far as drawing goes. It has no screens.
pub struct RenderDevice {
    path: PathBuf,
    driver: OnceCell<Option<Rc<Driver>>>,
}

fn open(path: &Path) -> Result<OwnedFd> {
    Ok(OpenOptions::new().read(true).write(true).custom_flags(libc::O_CLOEXEC).open(path)?.into())
}

fn driver(fd: &OwnedFd) -> Result<String> {
    /// `struct drm_version`.
    #[repr(C)]
    struct Version {
        numbers: [c_int; 3],
        name_len: usize,
        name: *mut u8,
        others: [usize; 4],
    }
    let mut name = [0u8; 32];
    let (name_len, at) = (name.len(), name.as_mut_ptr());
    let mut v = Version { numbers: [0; 3], name_len, name: at, others: [0; 4] };
    check(unsafe { libc::ioctl(fd.as_raw_fd(), 0xc040_6400, &mut v) })?;
    Ok(String::from_utf8_lossy(&name[..v.name_len.min(32)]).into_owned())
}

/// The generation of a card from AMD.
fn amd_family(fd: &OwnedFd) -> Result<u32> {
    /// `struct drm_amdgpu_info`.
    #[repr(C)]
    struct Info {
        to: *mut u32,
        size: u32,
        query: u32,
        more: [u32; 4],
    }
    let mut device = [0u32; 5];
    let mut info = Info { to: device.as_mut_ptr(), size: 20, query: 0x16, more: [0; 4] };
    check(unsafe { libc::ioctl(fd.as_raw_fd(), 0x4020_6445, &mut info) })?;
    Ok(device[4])
}

/// Whether apps can be told to draw into memory that we can read. Older drivers
/// arrange pixels in their own way and don't say so.
fn usable(fd: &OwnedFd) -> std::result::Result<(), String> {
    let name = driver(fd).map_err(|e| e.to_string())?;
    match &name[..] {
        "amdgpu" => match amd_family(fd) {
            Ok(141..) => Ok(()),
            Ok(n) => Err(format!("it is from before GFX9 (family {n})")),
            Err(e) => Err(e.to_string()),
        },
        "radeon" | "nouveau" | "nvidia-drm" | "virtio_gpu" => Err(format!("its driver is {name}")),
        _ => Ok(()),
    }
}

impl RenderDevice {
    /// The card that the user chose, whatever it is.
    pub fn at(path: &Path) -> Result<RenderDevice> {
        open(path)?;
        Ok(RenderDevice { path: path.into(), driver: OnceCell::new() })
    }

    /// This one, unless it is known to cause trouble.
    pub(crate) fn usable(path: &Path) -> Result<RenderDevice> {
        let problem = |e: String| Error::other(format!("{}: {e}", path.display()));
        open(path).map_err(|e| e.to_string()).and_then(|fd| usable(&fd)).map_err(problem)?;
        RenderDevice::at(path)
    }

    /// The computer's main one. The error says why there is none.
    pub fn find() -> Result<RenderDevice> {
        let mut all: Vec<PathBuf> = std::fs::read_dir("/dev/dri")?.flatten().map(|e| e.path()).collect();
        all.retain(|p| p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"renderD")));
        let main = |p: &PathBuf| {
            let about = Path::new("/sys/class/drm").join(p.file_name().unwrap_or_default()).join("device/boot_vga");
            std::fs::read_to_string(about).is_ok_and(|s| s.trim() == "1")
        };
        all.sort_by_key(|p| (!main(p), p.clone()));
        let mut why = "there is none".to_string();
        for path in all {
            match RenderDevice::usable(&path) {
                Ok(device) => return Ok(device),
                Err(e) => why = e.to_string(),
            }
        }
        Err(Error::new(ErrorKind::NotFound, why))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The system's number for it, which apps recognize it by.
    pub fn number(&self) -> Result<u64> {
        Ok(std::fs::metadata(&self.path)?.rdev())
    }

    /// For an app, to draw with.
    pub fn handle(&self) -> Result<OwnedFd> {
        open(&self.path)
    }

    /// Loaded when it is needed, which may be never.
    pub(crate) fn driver(&self) -> Result<Rc<Driver>> {
        let load = || Driver::load(self).inspect_err(|e| eprintln!("gpu: {e}")).ok().map(Rc::new);
        self.driver.get_or_init(load).clone().ok_or(ErrorKind::Unsupported.into())
    }

    /// Whether apps can ask its driver for memory with the pixels line by line.
    /// With drivers that can't do that, Mesa crashes Wayland apps that try. If
    /// we have no way to find out, we hope for the best.
    pub fn makes_lines(&self) -> bool {
        let Ok(driver) = self.driver() else { return true };
        unsafe {
            let memory = (driver.create_as)(driver.device, 64, 64, WITH_ALPHA, &0, 1);
            if !memory.is_null() {
                (driver.destroy)(memory);
            }
            !memory.is_null()
        }
    }

    /// Memory for a picture. Apps usually bring their own.
    pub fn allocate(&self, width: u32, height: u32, alpha: bool) -> Result<GraphicsMemory> {
        self.make(width, height, if alpha { WITH_ALPHA } else { WITHOUT_ALPHA }, RENDERING | LINEAR)
    }

    /// Memory to draw on ourselves.
    pub(crate) fn canvas(&self, width: u32, height: u32, for_monitor: bool) -> Result<GraphicsMemory> {
        self.make(width, height, WITHOUT_ALPHA, RENDERING | LINEAR | if for_monitor { SCANOUT } else { 0 })
    }

    fn make(&self, width: u32, height: u32, format: u32, usage: u32) -> Result<GraphicsMemory> {
        let driver = self.driver()?;
        let (fd, stride) = unsafe {
            let memory = (driver.create)(driver.device, width, height, format, usage);
            if memory.is_null() {
                return Err(Error::other("it has no memory for a picture"));
            }
            let (fd, stride) = ((driver.handle)(memory), (driver.stride)(memory));
            (driver.destroy)(memory);
            if fd < 0 {
                return Err(ErrorKind::OutOfMemory.into());
            }
            (OwnedFd::from_raw_fd(fd), stride)
        };
        let layout = Layout { width: width as usize, height: height as usize, offset: 0, stride: stride as usize };
        self.open(fd, layout)
    }

    /// Memory that an app made with this card.
    pub fn open(&self, fd: OwnedFd, layout: Layout) -> Result<GraphicsMemory> {
        let memory = GraphicsMemory::open(fd, layout)?;
        self.adopt(&memory)?;
        Ok(memory)
    }

    /// The same for memory that came another way.
    pub fn adopt(&self, memory: &GraphicsMemory) -> Result<()> {
        if !matches!(memory.way(), Way::Mapped { writable: true, .. }) {
            // Some drivers keep the processor out. The card can copy it for us.
            match (self.import(memory), memory.way()) {
                (Ok(way), _) => _ = memory.better.set(way),
                (Err(e), Way::Denied) => return Err(e),
                (Err(_), _) => {}
            }
        }
        Ok(())
    }

    fn import(&self, memory: &GraphicsMemory) -> Result<Way> {
        let (driver, layout) = (self.driver()?, memory.layout);
        let whole = |n: usize| u32::try_from(n).map_err(|_| Error::from(ErrorKind::InvalidData));
        let mut from = Import {
            size: [whole(layout.width)?, whole(layout.height)?],
            format: WITH_ALPHA,
            parts: 1,
            fds: [memory.raw(), -1, -1, -1],
            strides: [whole(layout.stride)? as c_int, 0, 0, 0],
            offsets: [whole(layout.offset)? as c_int, 0, 0, 0],
            modifier: 0,
        };
        let imported = unsafe { (driver.import)(driver.device, 0x5504, (&raw mut from).cast(), RENDERING) };
        if imported.is_null() {
            return Err(Error::other("the graphics driver doesn't take it"));
        }
        Ok(Way::Driver(driver, imported))
    }
}

/// How a picture is arranged: lines of pixels with four bytes each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Layout {
    pub width: usize,
    pub height: usize,
    /// Bytes before the first line.
    pub offset: usize,
    /// Bytes from one line to the next.
    pub stride: usize,
}

impl Layout {
    /// How many bytes there have to be. None if it makes no sense.
    fn end(&self) -> Option<usize> {
        let line = self.width.checked_mul(4).filter(|n| (1..=self.stride).contains(n))?;
        self.height.checked_sub(1)?.checked_mul(self.stride)?.checked_add(self.offset)?.checked_add(line)
    }
}

const WITH_ALPHA: u32 = u32::from_le_bytes(*b"AR24");
const WITHOUT_ALPHA: u32 = u32::from_le_bytes(*b"XR24");
const RENDERING: u32 = 1 << 2;
const LINEAR: u32 = 1 << 4;
const SCANOUT: u32 = 1 << 0;

/// Mesa's library for graphics memory. Loaded when it is needed, which is rare,
/// so that nothing depends on it. The names and types are from gbm.h, which
/// doesn't change them.
pub(crate) struct Driver {
    pub(crate) device: *mut c_void,
    create: Create,
    create_as: CreateAs,
    import: ImportMemory,
    handle: GetHandle,
    stride: GetStride,
    map: Map,
    unmap: Unmap,
    destroy: Destroy,
    /// Has to stay open as long as the device.
    _file: OwnedFd,
}

type Open = unsafe extern "C" fn(c_int) -> *mut c_void;
type Create = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32) -> *mut c_void;
type CreateAs = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u64, c_uint) -> *mut c_void;
type ImportMemory = unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32) -> *mut c_void;
type GetHandle = unsafe extern "C" fn(*mut c_void) -> c_int;
type GetStride = unsafe extern "C" fn(*mut c_void) -> u32;
type Map = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32, *mut u32, *mut *mut c_void) -> *mut c_void;
type Unmap = unsafe extern "C" fn(*mut c_void, *mut c_void);
type Destroy = unsafe extern "C" fn(*mut c_void);

/// `struct gbm_import_fd_modifier_data`.
#[repr(C)]
struct Import {
    size: [u32; 2],
    format: u32,
    parts: u32,
    fds: [c_int; 4],
    strides: [c_int; 4],
    offsets: [c_int; 4],
    modifier: u64,
}

impl Driver {
    fn load(from: &RenderDevice) -> Result<Driver> {
        let file = from.handle()?;
        unsafe {
            let library = libc::dlopen(c"libgbm.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if library.is_null() {
                return Err(Error::other("libgbm is missing"));
            }
            let find = |name: &CStr| {
                let at = libc::dlsym(library, name.as_ptr());
                if at.is_null() {
                    Err(Error::other("libgbm is too old"))
                } else {
                    Ok(at)
                }
            };
            let open = std::mem::transmute::<*mut c_void, Open>(find(c"gbm_create_device")?);
            let mut driver = Driver {
                device: std::ptr::null_mut(),
                create: std::mem::transmute::<*mut c_void, Create>(find(c"gbm_bo_create")?),
                create_as: std::mem::transmute::<*mut c_void, CreateAs>(find(c"gbm_bo_create_with_modifiers")?),
                import: std::mem::transmute::<*mut c_void, ImportMemory>(find(c"gbm_bo_import")?),
                handle: std::mem::transmute::<*mut c_void, GetHandle>(find(c"gbm_bo_get_fd")?),
                stride: std::mem::transmute::<*mut c_void, GetStride>(find(c"gbm_bo_get_stride")?),
                map: std::mem::transmute::<*mut c_void, Map>(find(c"gbm_bo_map")?),
                unmap: std::mem::transmute::<*mut c_void, Unmap>(find(c"gbm_bo_unmap")?),
                destroy: std::mem::transmute::<*mut c_void, Destroy>(find(c"gbm_bo_destroy")?),
                _file: file,
            };
            driver.device = open(driver._file.as_raw_fd());
            if driver.device.is_null() {
                return Err(Error::other("libgbm doesn't know the graphics card"));
            }
            Ok(driver)
        }
    }
}

const READ: u64 = 1;
const WRITE: u64 = 2;
const END: u64 = 4;

/// Memory with a picture that an app made with the graphics card.
///
/// As a [`Source`], it is readable once the card has finished drawing.
pub struct GraphicsMemory {
    file: File,
    layout: Layout,
    size: usize,
    way: Way,
    /// Found later, see [`RenderDevice::adopt`]
    better: OnceCell<Way>,
}

/// How to get at the pixels.
enum Way {
    /// `plain` if it isn't memory of a card, but shared memory.
    Mapped { at: *mut u8, size: usize, plain: bool, writable: bool },
    /// Through the driver.
    Driver(Rc<Driver>, *mut c_void),
    /// The driver doesn't let us map it.
    Denied,
}

impl Drop for Way {
    fn drop(&mut self) {
        match self {
            Way::Mapped { at, size, .. } => drop(unsafe { libc::munmap(at.cast(), *size) }),
            Way::Driver(d, memory) => unsafe { (d.destroy)(*memory) },
            Way::Denied => {}
        }
    }
}

impl Source for GraphicsMemory {
    fn raw(&self) -> RawFd {
        self.file.as_raw_fd()
    }
}

impl GraphicsMemory {
    fn way(&self) -> &Way {
        self.better.get().unwrap_or(&self.way)
    }

    fn open(fd: OwnedFd, layout: Layout) -> Result<GraphicsMemory> {
        let raw = fd.as_raw_fd();
        // Both kinds can't shrink, which would kill us.
        let seals = unsafe { libc::fcntl(raw, libc::F_GET_SEALS) };
        let plain = seals >= 0 && seals & FIXED_SIZE == FIXED_SIZE;
        if !plain {
            // Nothing has begun, so this doesn't wait for the card. Other files
            // don't know what it means.
            sync(raw, READ | END)?;
        }
        let size = check(unsafe { libc::lseek(raw, 0, libc::SEEK_END) } as i64)? as usize;
        if layout.end().is_none_or(|e| e > size) {
            return Err(ErrorKind::InvalidData.into());
        }
        let map = |prot| unsafe { libc::mmap(std::ptr::null_mut(), size, prot, libc::MAP_SHARED, raw, 0) };
        let mut at = map(libc::PROT_READ | libc::PROT_WRITE);
        let writable = at != libc::MAP_FAILED;
        if !writable {
            at = map(libc::PROT_READ);
        }
        let way = match at {
            libc::MAP_FAILED => Way::Denied,
            at => Way::Mapped { at: at.cast(), size, plain, writable },
        };
        Ok(GraphicsMemory { file: fd.into(), layout, size, way, better: OnceCell::new() })
    }

    /// Shared memory that takes the place of a card's, for tests.
    pub fn plain(layout: Layout) -> Result<GraphicsMemory> {
        let size = layout.end().ok_or(ErrorKind::InvalidInput)?;
        GraphicsMemory::open(crate::SharedMemory::create(size)?.handle()?.into(), layout)
    }

    /// Memory that came from another process, which had it from an app. Reading
    /// it may turn out to be impossible, see [`GraphicsMemory::is_readable`].
    pub fn receive(handle: crate::Handle, layout: Layout) -> Result<GraphicsMemory> {
        if layout.width == 0 || layout.height == 0 || layout.stride / 4 < layout.width {
            return Err(ErrorKind::InvalidData.into());
        }
        GraphicsMemory::open(handle.0, layout)
    }

    /// To send it to another process.
    pub fn to_send(&self) -> Result<crate::Handle> {
        Ok(crate::Handle(self.handle()?))
    }

    /// Whether [`GraphicsMemory::read`] works.
    pub fn is_readable(&self) -> bool {
        !matches!(self.way(), Way::Denied)
    }

    /// Whether it isn't a card's at all, as in tests.
    pub(crate) fn is_plain(&self) -> bool {
        matches!(self.way(), Way::Mapped { plain: true, .. })
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub(crate) fn raw_handle(&self) -> &File {
        &self.file
    }

    /// All bytes, also those that aren't part of the picture.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Another handle of the same memory.
    pub fn handle(&self) -> Result<OwnedFd> {
        Ok(self.file.try_clone()?.into())
    }

    /// Whether the card has finished drawing.
    pub fn is_finished(&self) -> bool {
        let mut p = libc::pollfd { fd: self.raw(), events: libc::POLLIN, revents: 0 };
        // If asking fails, waiting won't help either.
        unsafe { libc::poll(&mut p, 1, 0) != 0 }
    }

    /// Copy parts of lines out, from this column on. Each goes to the slice that
    /// comes with its number. Waits for the card.
    pub fn read<'a>(&self, x: usize, lines: impl Iterator<Item = (usize, &'a mut [u32])>) -> Result<()> {
        let mut lines: Vec<_> = lines.collect();
        let part = self.part(x, lines.iter().map(|(n, l)| (*n, l.len())))?;
        self.access(part, READ, |at, stride| {
            for (number, to) in &mut lines {
                unsafe { copy_uncached(at.add((*number - part.1) * stride), to) };
            }
        })
    }

    /// The other way around. Fails if the memory can't be written.
    pub fn write<'a>(&self, x: usize, lines: impl Iterator<Item = (usize, &'a [u32])>) -> Result<()> {
        let lines: Vec<_> = lines.collect();
        let part = self.part(x, lines.iter().map(|(n, l)| (*n, l.len())))?;
        self.access(part, READ | WRITE, |at, stride| {
            for (number, from) in &lines {
                let to = unsafe { at.add((number - part.1) * stride) };
                unsafe { libc::memcpy(to.cast(), from.as_ptr().cast(), from.len() * 4) };
            }
        })
    }

    /// The smallest rectangle with these parts of lines: x, y, width and height.
    fn part(&self, x: usize, lines: impl Iterator<Item = (usize, usize)>) -> Result<Part> {
        let (mut first, mut end, mut width) = (usize::MAX, 0, 0);
        for (n, length) in lines {
            (first, end, width) = (first.min(n), end.max(n + 1), width.max(length));
        }
        let fits = end <= self.layout.height && x.checked_add(width).is_some_and(|e| e <= self.layout.width);
        if !fits {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok((x, first.min(end), width, end - first.min(end)))
    }

    /// Do something with a rectangle, which begins at the address that `with`
    /// gets, together with the bytes from one line to the next.
    fn access(&self, (x, y, width, height): Part, flags: u64, with: impl FnOnce(*mut u8, usize)) -> Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        match self.way() {
            Way::Denied => Err(ErrorKind::PermissionDenied.into()),
            Way::Mapped { writable: false, .. } if flags & WRITE != 0 => Err(ErrorKind::PermissionDenied.into()),
            Way::Mapped { at, plain, .. } => {
                if !plain {
                    sync(self.raw(), flags)?;
                }
                let Layout { offset, stride, .. } = self.layout;
                with(unsafe { at.add(offset + y * stride + x * 4) }, stride);
                if *plain {
                    Ok(())
                } else {
                    sync(self.raw(), flags | END)
                }
            }
            Way::Driver(d, memory) => unsafe {
                let (mut stride, mut map) = (0, std::ptr::null_mut());
                let [x, y, width, height] = [x, y, width, height].map(|v| v as u32);
                let at = (d.map)(*memory, x, y, width, height, flags as u32, &mut stride, &mut map);
                if at.is_null() || at == libc::MAP_FAILED {
                    return Err(Error::other("the graphics driver can't copy that"));
                }
                with(at.cast(), stride as usize);
                (d.unmap)(*memory, map);
                Ok(())
            },
        }
    }
}

/// x, y, width and height.
type Part = (usize, usize, usize, usize);

/// Tell the driver that we begin or end using memory. Beginning waits for the
/// card. Only graphics memory knows this.
fn sync(fd: RawFd, flags: u64) -> Result<()> {
    loop {
        match check(unsafe { libc::ioctl(fd, 0x4008_6200, &flags) }) {
            Err(e) if [ErrorKind::Interrupted, ErrorKind::WouldBlock].contains(&e.kind()) => {}
            r => return r.map(drop),
        }
    }
}

/// Copy from memory that the processor doesn't keep in its cache, as most
/// graphics memory. Plain copies would fetch each few bytes one by one.
///
/// # Safety
/// `from` must be valid for as many bytes as `to` has. It may change meanwhile.
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
unsafe fn copy_uncached(from: *const u8, to: &mut [u32]) {
    let (mut from, mut at, mut left) = (from, to.as_mut_ptr().cast::<u8>(), to.len() * 4);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        unsafe {
            let head = from.align_offset(16).min(left);
            libc::memcpy(at.cast(), from.cast(), head);
            (from, at, left) = (from.add(head), at.add(head), left - head);
            let blocks = left / 64;
            stream(from, at, blocks);
            (from, at, left) = (from.add(blocks * 64), at.add(blocks * 64), left - blocks * 64);
        }
    }
    unsafe { libc::memcpy(at.cast(), from.cast(), left) };
}

/// # Safety
/// Both must be valid for this many blocks of 64 bytes, and `from` aligned to 16.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn stream(from: *const u8, to: *mut u8, blocks: usize) {
    use std::arch::x86_64::{__m128i, _mm_mfence, _mm_storeu_si128, _mm_stream_load_si128};
    unsafe {
        // Earlier ones may have fetched what was there before.
        _mm_mfence();
        for i in 0..blocks {
            let (f, t) = (from.add(i * 64).cast::<__m128i>(), to.add(i * 64).cast::<__m128i>());
            // All of a block at once, as it stays only for a moment.
            let v = [0, 1, 2, 3].map(|n| _mm_stream_load_si128(f.add(n)));
            (0..4).for_each(|n| _mm_storeu_si128(t.add(n), v[n]));
        }
    }
}

/// A signal in memory that an app shares with us: a number that is 1 once it was
/// given (the format of libxshmfence).
///
/// Used through the file, since a mapping would kill us if the app shrank it.
pub struct SharedFence(File);

impl std::os::fd::AsRawFd for SharedFence {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl SharedFence {
    pub fn new(fd: OwnedFd) -> Result<SharedFence> {
        let file = File::from(fd);
        // Reading from a pipe or the like could block.
        if !file.metadata()?.is_file() || file.metadata()?.len() < 4 {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(SharedFence(file))
    }

    pub fn create(given: bool) -> Result<SharedFence> {
        let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
        let file = unsafe { File::from_raw_fd(check(libc::memfd_create(c"fence".as_ptr(), flags))?) };
        file.set_len(4096)?;
        check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, FIXED_SIZE) })?;
        file.write_all_at(&(given as i32).to_ne_bytes(), 0)?;
        Ok(SharedFence(file))
    }

    pub fn handle(&self) -> Result<OwnedFd> {
        Ok(self.0.try_clone()?.into())
    }

    pub fn is_given(&self) -> bool {
        let mut v = [0; 4];
        self.0.read_exact_at(&mut v, 0).is_ok() && i32::from_ne_bytes(v) == 1
    }

    pub fn reset(&self) {
        if self.is_given() {
            let _ = self.0.write_all_at(&[0; 4], 0);
        }
    }

    /// Give the signal, and wake up who waits for it.
    pub fn give(&self) {
        if self.0.write_all_at(&1i32.to_ne_bytes(), 0).is_err() {
            return;
        }
        // The kernel wants an address to know which memory it is about. It
        // doesn't mind if there is nothing any more.
        unsafe {
            let (protection, fd) = (libc::PROT_READ | libc::PROT_WRITE, self.0.as_raw_fd());
            let at = libc::mmap(std::ptr::null_mut(), 4, protection, libc::MAP_SHARED, fd, 0);
            if at != libc::MAP_FAILED {
                libc::syscall(libc::SYS_futex, at, libc::FUTEX_WAKE, i32::MAX);
                libc::munmap(at, 4);
            }
        }
    }
}

/// Microseconds on the clock that graphics drivers use.
pub fn clock() -> u64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

/// More handles than this at once are too many for one message.
const HANDLES: usize = 16;

/// Read from a stream, and take the handles that came along.
pub fn read_with_handles(mut stream: &UnixStream, to: &mut [u8], handles: &mut Vec<OwnedFd>) -> Result<usize> {
    if to.is_empty() {
        return stream.read(to);
    }
    let mut control = [0u64; 16];
    let mut part = libc::iovec { iov_base: to.as_mut_ptr().cast(), iov_len: to.len() };
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen) = (&mut part, 1);
        m.msg_control = control.as_mut_ptr().cast();
        m.msg_controllen = libc::CMSG_SPACE(4 * HANDLES as u32) as _;
        let n = check(libc::recvmsg(stream.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC) as i64)?;
        let mut c = libc::CMSG_FIRSTHDR(&m);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                for i in 0..count {
                    let fd = libc::CMSG_DATA(c).cast::<RawFd>().add(i).read_unaligned();
                    handles.push(OwnedFd::from_raw_fd(fd));
                }
            }
            c = libc::CMSG_NXTHDR(&m, c);
        }
        if m.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(Error::other("sent too many handles at once"));
        }
        Ok(n as usize)
    }
}

/// Write to a stream, with handles that arrive together with the first byte.
pub fn write_with_handles(mut stream: &UnixStream, bytes: &[u8], handles: &[OwnedFd]) -> Result<usize> {
    if handles.is_empty() || handles.len() > HANDLES || bytes.is_empty() {
        return stream.write(bytes);
    }
    let mut control = [0u64; 16];
    let mut part = libc::iovec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen) = (&mut part, 1);
        m.msg_control = control.as_mut_ptr().cast();
        m.msg_controllen = libc::CMSG_SPACE(4 * handles.len() as u32) as _;
        let c = libc::CMSG_FIRSTHDR(&m);
        ((*c).cmsg_level, (*c).cmsg_type) = (libc::SOL_SOCKET, libc::SCM_RIGHTS);
        (*c).cmsg_len = libc::CMSG_LEN(4 * handles.len() as u32) as _;
        for (i, h) in handles.iter().enumerate() {
            libc::CMSG_DATA(c).cast::<RawFd>().add(i).write_unaligned(h.as_raw_fd());
        }
        Ok(check(libc::sendmsg(stream.as_raw_fd(), &m, libc::MSG_NOSIGNAL) as i64)? as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(bytes: u64, sealed: bool) -> File {
        let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
        let file = unsafe { File::from_raw_fd(libc::memfd_create(c"test".as_ptr(), flags)) };
        file.set_len(bytes).unwrap();
        if sealed {
            assert_eq!(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, FIXED_SIZE) }, 0);
        }
        file
    }

    const LAYOUT: Layout = Layout { width: 100, height: 3, offset: 4, stride: 500 };

    #[test]
    fn copies_every_length_and_place() {
        let m = GraphicsMemory::plain(LAYOUT).unwrap();
        let all: Vec<u32> = (0..100).map(|i: u32| i.wrapping_mul(0x0101_0101)).collect();
        m.write(0, (0..3).map(|y| (y, &all[..]))).unwrap();
        for x in 0..20 {
            for length in 0..70 {
                let mut to = vec![7; length];
                m.read(x, [(2, &mut to[..])].into_iter()).unwrap();
                assert_eq!(to, all[x..x + length]);
            }
        }
        // Not beyond the end.
        for (x, y, length) in [(93, 0, 8), (0, 3, 8), (usize::MAX, 0, 8), (101, 0, 0)] {
            assert!(m.read(x, [(y, &mut vec![7; length][..])].into_iter()).is_err());
        }
    }

    #[test]
    fn only_memory_that_stays() {
        let open = |f: File, l: Layout| GraphicsMemory::open(f.into(), l).is_ok();
        assert!(open(memory(1404, true), LAYOUT));
        assert!(!open(memory(1403, true), LAYOUT));
        assert!(!open(memory(1404, false), LAYOUT));
        assert!(!open(File::open("/dev/zero").unwrap(), LAYOUT));
        for (height, stride) in [(3, 399), (0, 500), (usize::MAX, 500), (3, usize::MAX)] {
            assert!(!open(memory(4096, true), Layout { height, stride, ..LAYOUT }));
        }
    }

    #[test]
    fn fence_survives_shrinking() {
        let file = memory(4096, false);
        let fence = SharedFence::new(file.try_clone().unwrap().into()).unwrap();
        assert!(!fence.is_given());
        fence.give();
        assert!(fence.is_given());
        fence.reset();
        assert!(!fence.is_given());
        file.set_len(0).unwrap();
        fence.give();
        fence.reset();
    }

    #[test]
    fn handles_come_with_their_bytes() {
        let (a, b) = UnixStream::pair().unwrap();
        let fence = SharedFence::create(true).unwrap();
        assert_eq!(write_with_handles(&a, b"hello", &[fence.handle().unwrap()]).unwrap(), 5);
        let (mut to, mut handles) = ([0; 9], vec![]);
        assert_eq!(read_with_handles(&b, &mut to, &mut handles).unwrap(), 5);
        assert!(SharedFence::new(handles.pop().unwrap()).unwrap().is_given());
    }
}

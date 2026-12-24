// SPDX-License-Identifier: MIT
//! Puts pictures together with the graphics card.
//!
//! This is all that BlackWind needs of OpenGL ES 2: rectangles of pixels, one
//! over the other, in their own size. The libraries are Mesa's or another
//! driver's, and loaded when they are needed, so that nothing depends on them.
use crate::gpu::{Driver, GraphicsMemory, Layout, RenderDevice};
use crate::{Handle, SharedMemory};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::AsRawFd;
use std::rc::Rc;

/// Where a picture goes, from the upper left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Place {
    pub fn touches(&self, o: &Place) -> bool {
        let apart = |a: i32, size: u32, b: i32| a as i64 + size as i64 <= b as i64;
        let beside = apart(self.x, self.width, o.x) || apart(o.x, o.width, self.x);
        !beside && !apart(self.y, self.height, o.y) && !apart(o.y, o.height, self.y)
    }
}

macro_rules! functions {
    ($($name:ident: $symbol:literal ($($t:ty),*) $(-> $r:ty)?;)*) => {
        /// The functions, by address.
        struct Functions { $($name: unsafe extern "C" fn($($t),*) $(-> $r)?,)* }

        impl Functions {
            unsafe fn load(get: GetProcAddress) -> Result<Functions> {
                Ok(Functions { $($name: {
                    let at = unsafe { get($symbol.as_ptr()) };
                    if at.is_null() {
                        return Err(Error::other(format!("the graphics driver has no {:?}", $symbol)));
                    }
                    unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($t),*) $(-> $r)?>(at) }
                },)* })
            }
        }
    };
}

type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type Pointer = *mut c_void;

functions! {
    get_display: c"eglGetPlatformDisplayEXT" (c_uint, Pointer, *const c_int) -> Pointer;
    initialize: c"eglInitialize" (Pointer, *mut c_int, *mut c_int) -> c_uint;
    terminate: c"eglTerminate" (Pointer) -> c_uint;
    query_string: c"eglQueryString" (Pointer, c_int) -> *const c_char;
    bind_api: c"eglBindAPI" (c_uint) -> c_uint;
    create_context: c"eglCreateContext" (Pointer, Pointer, Pointer, *const c_int) -> Pointer;
    destroy_context: c"eglDestroyContext" (Pointer, Pointer) -> c_uint;
    make_current: c"eglMakeCurrent" (Pointer, Pointer, Pointer, Pointer) -> c_uint;
    create_image: c"eglCreateImageKHR" (Pointer, Pointer, c_uint, Pointer, *const c_int) -> Pointer;
    destroy_image: c"eglDestroyImageKHR" (Pointer, Pointer) -> c_uint;
    active_texture: c"glActiveTexture" (c_uint);
    attach_shader: c"glAttachShader" (c_uint, c_uint);
    bind_attribute: c"glBindAttribLocation" (c_uint, c_uint, *const c_char);
    bind_framebuffer: c"glBindFramebuffer" (c_uint, c_uint);
    bind_renderbuffer: c"glBindRenderbuffer" (c_uint, c_uint);
    bind_texture: c"glBindTexture" (c_uint, c_uint);
    blend: c"glBlendFunc" (c_uint, c_uint);
    check_framebuffer: c"glCheckFramebufferStatus" (c_uint) -> c_uint;
    clear: c"glClear" (c_uint);
    scissor: c"glScissor" (c_int, c_int, c_int, c_int);
    clear_color: c"glClearColor" (f32, f32, f32, f32);
    compile: c"glCompileShader" (c_uint);
    create_program: c"glCreateProgram" () -> c_uint;
    create_shader: c"glCreateShader" (c_uint) -> c_uint;
    delete_framebuffers: c"glDeleteFramebuffers" (c_int, *const c_uint);
    delete_renderbuffers: c"glDeleteRenderbuffers" (c_int, *const c_uint);
    delete_textures: c"glDeleteTextures" (c_int, *const c_uint);
    disable: c"glDisable" (c_uint);
    draw: c"glDrawArrays" (c_uint, c_int, c_int);
    enable: c"glEnable" (c_uint);
    enable_attribute: c"glEnableVertexAttribArray" (c_uint);
    finish: c"glFinish" ();
    flush: c"glFlush" ();
    framebuffer_renderbuffer: c"glFramebufferRenderbuffer" (c_uint, c_uint, c_uint, c_uint);
    framebuffer_texture: c"glFramebufferTexture2D" (c_uint, c_uint, c_uint, c_uint, c_int);
    new_framebuffers: c"glGenFramebuffers" (c_int, *mut c_uint);
    new_renderbuffers: c"glGenRenderbuffers" (c_int, *mut c_uint);
    new_textures: c"glGenTextures" (c_int, *mut c_uint);
    error: c"glGetError" () -> c_uint;
    get_integer: c"glGetIntegerv" (c_uint, *mut c_int);
    program_value: c"glGetProgramiv" (c_uint, c_uint, *mut c_int);
    get_string: c"glGetString" (c_uint) -> *const c_char;
    uniform_at: c"glGetUniformLocation" (c_uint, *const c_char) -> c_int;
    link: c"glLinkProgram" (c_uint);
    read_pixels: c"glReadPixels" (c_int, c_int, c_int, c_int, c_uint, c_uint, Pointer);
    shader_source: c"glShaderSource" (c_uint, c_int, *const *const c_char, *const c_int);
    texture_image: c"glTexImage2D"
        (c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    texture_parameter: c"glTexParameteri" (c_uint, c_uint, c_int);
    texture_part: c"glTexSubImage2D"
        (c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    uniform: c"glUniform4f" (c_int, f32, f32, f32, f32);
    use_program: c"glUseProgram" (c_uint);
    attribute: c"glVertexAttribPointer" (c_uint, c_int, c_uint, u8, c_int, *const c_void);
    viewport: c"glViewport" (c_int, c_int, c_int, c_int);
    image_texture: c"glEGLImageTargetTexture2DOES" (c_uint, Pointer);
    image_renderbuffer: c"glEGLImageTargetRenderbufferStorageOES" (c_uint, Pointer);
}

const NOTHING: Pointer = std::ptr::null_mut();
const TEXTURE: c_uint = 0x0de1;
const FRAMEBUFFER: c_uint = 0x8d40;
const RENDERBUFFER: c_uint = 0x8d41;
const COLOR: c_uint = 0x8ce0;
const BLEND: c_uint = 0x0be2;
const SCISSOR: c_uint = 0x0c11;
/// Our pixels are 0xAARRGGBB, which is this order in memory.
const BGRA: c_uint = 0x80e1;
const BYTES: c_uint = 0x1401;

const VERTICES: &CStr = c"attribute vec2 corner; uniform vec4 place; varying vec2 at;
void main() { at = corner; gl_Position = vec4(place.xy + corner * place.zw, 0.0, 1.0); }";
const FRAGMENTS: &CStr = c"precision mediump float; varying highp vec2 at; uniform sampler2D pixels;
void main() { gl_FragColor = texture2D(pixels, at); }";
static CORNERS: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];

/// The driver, set up for drawing.
struct Gl {
    f: Functions,
    display: Pointer,
    context: Pointer,
    place: c_int,
    /// Whether it wants to be told how pixels are arranged.
    names_arrangement: bool,
    largest: u32,
    /// Has to go last.
    _driver: Option<Rc<Driver>>,
}

impl Drop for Gl {
    fn drop(&mut self) {
        unsafe {
            (self.f.make_current)(self.display, NOTHING, NOTHING, NOTHING);
            (self.f.destroy_context)(self.display, self.context);
            (self.f.terminate)(self.display);
        }
    }
}

impl Gl {
    fn load(driver: Option<Rc<Driver>>) -> Result<Gl> {
        unsafe {
            let library = libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if library.is_null() {
                return Err(Error::other("libEGL is missing"));
            }
            let get = libc::dlsym(library, c"eglGetProcAddress".as_ptr());
            if get.is_null() {
                return Err(Error::other("libEGL is too old"));
            }
            let f = Functions::load(std::mem::transmute::<Pointer, GetProcAddress>(get))?;
            // By the card, or without anything, which leaves it to the processor.
            let display = match &driver {
                Some(d) => (f.get_display)(0x31d7, d.device, std::ptr::null()),
                None => (f.get_display)(0x31dd, NOTHING, std::ptr::null()),
            };
            if display.is_null() || (f.initialize)(display, &mut 0, &mut 0) == 0 {
                return Err(Error::other("EGL doesn't work with the graphics card"));
            }
            let mut gl =
                Gl { f, display, context: NOTHING, place: 0, names_arrangement: false, largest: 0, _driver: driver };
            gl.start()?;
            Ok(gl)
        }
    }

    unsafe fn start(&mut self) -> Result<()> {
        let f = &self.f;
        let failed = |what| Err(Error::other(format!("the graphics driver can't {what}")));
        unsafe {
            let can = CStr::from_ptr((f.query_string)(self.display, 0x3055)).to_string_lossy();
            let has = |name| can.split(' ').any(|e| e == name);
            if !has("EGL_KHR_surfaceless_context") || !has("EGL_KHR_no_config_context") {
                return failed("draw without a window");
            }
            if self._driver.is_some() && !has("EGL_EXT_image_dma_buf_import") {
                return failed("use memory of others");
            }
            self.names_arrangement = has("EGL_EXT_image_dma_buf_import_modifiers");
            (f.bind_api)(0x30a0);
            // Version 2.
            self.context = (f.create_context)(self.display, NOTHING, NOTHING, [0x3098, 2, 0x3038].as_ptr());
            if self.context.is_null() || (f.make_current)(self.display, NOTHING, NOTHING, self.context) == 0 {
                return failed("draw with OpenGL ES 2");
            }
            let text = (f.get_string)(0x1f03);
            let can = if text.is_null() { "".into() } else { CStr::from_ptr(text).to_string_lossy() };
            if !can.split(' ').any(|e| e == "GL_EXT_texture_format_BGRA8888") {
                return failed("take our kind of pixels");
            }
            let mut largest = 0;
            (f.get_integer)(0x0d33, &mut largest);
            self.largest = largest.max(0) as u32;

            let program = (f.create_program)();
            for (kind, text) in [(0x8b31, VERTICES), (0x8b30, FRAGMENTS)] {
                let shader = (f.create_shader)(kind);
                (f.shader_source)(shader, 1, &text.as_ptr(), std::ptr::null());
                (f.compile)(shader);
                (f.attach_shader)(program, shader);
            }
            (f.bind_attribute)(program, 0, c"corner".as_ptr());
            (f.link)(program);
            let mut good = 0;
            (f.program_value)(program, 0x8b82, &mut good);
            if good == 0 {
                return failed("run our program");
            }
            (f.use_program)(program);
            self.place = (f.uniform_at)(program, c"place".as_ptr());
            (f.enable_attribute)(0);
            (f.attribute)(0, 2, 0x1406, 0, 0, CORNERS.as_ptr().cast());
            (f.active_texture)(0x84c0);
            // Colors are premultiplied.
            (f.blend)(1, 0x0303);
        }
        Ok(())
    }

    fn check(&self, what: &str) -> Result<()> {
        match unsafe { (self.f.error)() } {
            0 => Ok(()),
            e => Err(Error::other(format!("the graphics driver can't {what} (error {e:#x})"))),
        }
    }

    /// Memory of the card, as something that OpenGL understands.
    fn image(&self, memory: &GraphicsMemory) -> Result<Pointer> {
        let Layout { width, height, offset, stride } = memory.layout();
        let mut about = vec![0x3057, width as c_int, 0x3056, height as c_int];
        about.extend([0x3271, c_uint::from_le_bytes(*b"AR24") as c_int, 0x3272, memory.raw_handle().as_raw_fd()]);
        about.extend([0x3273, offset as c_int, 0x3274, stride as c_int]);
        let create = |about: &[c_int]| unsafe {
            (self.f.create_image)(self.display, NOTHING, 0x3270, NOTHING, [about, &[0x3038]].concat().as_ptr())
        };
        let mut image = NOTHING;
        if self.names_arrangement {
            // Line by line.
            image = create(&[&about[..], &[0x3443, 0, 0x3444, 0]].concat());
        }
        if image.is_null() {
            image = create(&about);
        }
        if image.is_null() {
            return Err(Error::other("the graphics driver doesn't take this memory"));
        }
        Ok(image)
    }
}

/// Draws with one graphics card.
pub struct Painter {
    gl: Rc<Gl>,
    card: Option<RenderDevice>,
}

/// Pixels that can be drawn.
pub struct Picture {
    gl: Rc<Gl>,
    texture: c_uint,
    size: (u32, u32),
    /// If the pixels are in memory of others.
    image: Pointer,
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { (self.gl.f.delete_textures)(1, &self.texture) };
        if !self.image.is_null() {
            unsafe { (self.gl.f.destroy_image)(self.gl.display, self.image) };
        }
    }
}

impl Picture {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// Something to draw on. Lines go from top to bottom in its memory.
pub struct Canvas {
    gl: Rc<Gl>,
    size: (u32, u32),
    framebuffer: c_uint,
    renderbuffer: c_uint,
    texture: Option<Picture>,
    /// To show it somewhere.
    memory: Option<GraphicsMemory>,
    /// For whoever draws, to remember what is on it. Zero at first.
    pub shows: Cell<u64>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            (self.gl.f.delete_framebuffers)(1, &self.framebuffer);
            (self.gl.f.delete_renderbuffers)(1, &self.renderbuffer);
        }
    }
}

impl Canvas {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// None if the processor draws. As a source, it is readable once the card has
    /// finished.
    pub fn memory(&self) -> Option<&GraphicsMemory> {
        self.memory.as_ref()
    }

    /// All pixels. Waits for the card, so this is for tests.
    pub fn pixels(&self) -> Vec<u32> {
        let (w, h) = self.size;
        let mut all = vec![0u32; (w * h) as usize];
        unsafe {
            (self.gl.f.bind_framebuffer)(FRAMEBUFFER, self.framebuffer);
            (self.gl.f.finish)();
            // Red and blue are the other way around here.
            (self.gl.f.read_pixels)(0, 0, w as c_int, h as c_int, 0x1908, BYTES, all.as_mut_ptr().cast());
        }
        all.iter().map(|p| p & 0xff00_ff00 | (p & 0xff) << 16 | p >> 16 & 0xff).collect()
    }
}

impl Painter {
    pub fn new(card: RenderDevice) -> Result<Painter> {
        let gl = Gl::load(Some(card.driver()?))?;
        Ok(Painter { gl: Rc::new(gl), card: Some(card) })
    }

    /// Without a card. The processor does the same more slowly, for tests.
    pub fn without_card() -> Result<Painter> {
        Ok(Painter { gl: Rc::new(Gl::load(None)?), card: None })
    }

    /// What draws, for the log.
    pub fn name(&self) -> String {
        let text = unsafe { (self.gl.f.get_string)(0x1f01) };
        if text.is_null() {
            return "?".into();
        }
        unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
    }

    fn picture(&self, size: (u32, u32)) -> Result<Picture> {
        if size.0 == 0 || size.1 == 0 || size.0.max(size.1) > self.gl.largest {
            return Err(Error::new(ErrorKind::InvalidInput, "a picture is too large for the graphics card"));
        }
        let f = &self.gl.f;
        let mut texture = 0;
        unsafe {
            (f.new_textures)(1, &mut texture);
            (f.bind_texture)(TEXTURE, texture);
            // As it is, without smoothing or repeating.
            for (what, value) in [(0x2800, 0x2600), (0x2801, 0x2600), (0x2802, 0x812f), (0x2803, 0x812f)] {
                (f.texture_parameter)(TEXTURE, what, value);
            }
        }
        Ok(Picture { gl: self.gl.clone(), texture, size, image: NOTHING })
    }

    /// Without pixels yet, for [`Painter::fill`].
    pub fn empty(&self, size: (u32, u32)) -> Result<Picture> {
        let p = self.picture(size)?;
        let (w, h) = (size.0 as c_int, size.1 as c_int);
        unsafe { (self.gl.f.texture_image)(TEXTURE, 0, BGRA as c_int, w, h, 0, BGRA, BYTES, std::ptr::null()) };
        self.gl.check("make room for a picture")?;
        Ok(p)
    }

    /// Copy the first pixels of memory to the card. There are no gaps between
    /// lines.
    pub fn fill(&self, p: &Picture, from: &SharedMemory) -> Result<()> {
        self.fill_lines(p, from, 0, p.size.1)
    }

    /// The same for some of the lines: from which on, and how many.
    pub fn fill_lines(&self, p: &Picture, from: &SharedMemory, first: u32, lines: u32) -> Result<()> {
        let (w, h) = p.size;
        if from.words() < w as usize * h as usize || first.checked_add(lines).is_none_or(|end| end > h) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let f = &self.gl.f;
        unsafe {
            (f.bind_texture)(TEXTURE, p.texture);
            // The memory can't shrink. If somebody changes it meanwhile, they get
            // to see a mix.
            let at = from.address().add(first as usize * w as usize);
            (f.texture_part)(TEXTURE, 0, 0, first as c_int, w as c_int, lines as c_int, BGRA, BYTES, at.cast());
        }
        self.gl.check("copy a picture")
    }

    /// The same for pixels that are here already.
    pub fn fill_with(&self, p: &Picture, pixels: &[u32]) -> Result<()> {
        let (w, h) = p.size;
        if pixels.len() < w as usize * h as usize {
            return Err(ErrorKind::InvalidInput.into());
        }
        let f = &self.gl.f;
        unsafe {
            (f.bind_texture)(TEXTURE, p.texture);
            (f.texture_part)(TEXTURE, 0, 0, 0, w as c_int, h as c_int, BGRA, BYTES, pixels.as_ptr().cast());
        }
        self.gl.check("copy a picture")
    }

    /// Use memory of the card as it is, without a copy. Fails if this card can't.
    pub fn borrow(&self, memory: &GraphicsMemory) -> Result<Picture> {
        if self.card.is_none() || memory.is_plain() {
            return Err(ErrorKind::Unsupported.into());
        }
        let Layout { width, height, .. } = memory.layout();
        let mut p = self.picture((width as u32, height as u32))?;
        p.image = self.gl.image(memory)?;
        self.renew(&p)?;
        Ok(p)
    }

    /// Others have drawn in the memory that was borrowed.
    pub fn renew(&self, p: &Picture) -> Result<()> {
        if !p.image.is_null() {
            unsafe {
                (self.gl.f.bind_texture)(TEXTURE, p.texture);
                (self.gl.f.image_texture)(TEXTURE, p.image);
            }
        }
        self.gl.check("draw this memory")
    }

    /// Memory of an app. If the processor can't read it, the card helps.
    pub fn receive(&self, handle: Handle, layout: Layout) -> Result<GraphicsMemory> {
        let memory = GraphicsMemory::receive(handle, layout)?;
        match &self.card {
            Some(card) if !memory.is_readable() => {
                let again = card.open(memory.handle()?, layout);
                // Drawing it may still work.
                Ok(again.unwrap_or(memory))
            }
            _ => Ok(memory),
        }
    }

    /// Something to draw on. If it is for a monitor, that can show it as it is.
    pub fn canvas(&self, size: (u32, u32), for_monitor: bool) -> Result<Canvas> {
        let f = &self.gl.f;
        let gl = self.gl.clone();
        let mut c = Canvas { gl, size, framebuffer: 0, renderbuffer: 0, texture: None, memory: None, shows: 0.into() };
        unsafe {
            (f.new_framebuffers)(1, &mut c.framebuffer);
            match &self.card {
                Some(card) => {
                    let memory = card.canvas(size.0, size.1, for_monitor)?;
                    let image = self.gl.image(&memory)?;
                    (f.new_renderbuffers)(1, &mut c.renderbuffer);
                    (f.bind_renderbuffer)(RENDERBUFFER, c.renderbuffer);
                    (f.image_renderbuffer)(RENDERBUFFER, image);
                    (f.destroy_image)(self.gl.display, image);
                    (f.bind_framebuffer)(FRAMEBUFFER, c.framebuffer);
                    (f.framebuffer_renderbuffer)(FRAMEBUFFER, COLOR, RENDERBUFFER, c.renderbuffer);
                    c.memory = Some(memory);
                }
                None => {
                    let texture = self.empty(size)?;
                    (f.bind_framebuffer)(FRAMEBUFFER, c.framebuffer);
                    (f.framebuffer_texture)(FRAMEBUFFER, COLOR, TEXTURE, texture.texture, 0);
                    c.texture = Some(texture);
                }
            }
            if (f.check_framebuffer)(FRAMEBUFFER) != 0x8cd5 {
                return Err(Error::other("the graphics driver can't draw on that"));
            }
        }
        self.gl.check("make something to draw on")?;
        Ok(c)
    }

    /// Draw pictures from back to front, on one color. The flag says whether they
    /// are transparent. Doesn't wait for the card. Whoever uses the memory next
    /// does, as drivers take care of that among themselves. Only these parts
    /// change, which have to be inside.
    pub fn draw<'a>(
        &self,
        on: &Canvas,
        background: u32,
        parts: &[Place],
        pictures: impl Iterator<Item = (&'a Picture, Place, bool)> + Clone,
    ) -> Result<()> {
        let f = &self.gl.f;
        let (w, h) = (on.size.0 as f32, on.size.1 as f32);
        let part = |shift: u32| (background >> shift & 0xff) as f32 / 255.0;
        unsafe {
            (f.bind_framebuffer)(FRAMEBUFFER, on.framebuffer);
            (f.viewport)(0, 0, on.size.0 as c_int, on.size.1 as c_int);
            (f.clear_color)(part(16), part(8), part(0), 1.0);
            (f.enable)(SCISSOR);
            for part in parts {
                (f.scissor)(part.x, part.y, part.width as c_int, part.height as c_int);
                (f.clear)(0x4000);
                for (picture, place, alpha) in pictures.clone().filter(|p| p.1.touches(part)) {
                    if alpha {
                        (f.enable)(BLEND)
                    } else {
                        (f.disable)(BLEND)
                    }
                    (f.bind_texture)(TEXTURE, picture.texture);
                    let (x, y) = (place.x as f32 * 2.0 / w - 1.0, place.y as f32 * 2.0 / h - 1.0);
                    (f.uniform)(self.gl.place, x, y, place.width as f32 * 2.0 / w, place.height as f32 * 2.0 / h);
                    (f.draw)(5, 0, 4);
                }
            }
            (f.disable)(SCISSOR);
            (f.flush)();
        }
        self.gl.check("draw")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_like_the_processor() {
        // Mesa can always do it. Other computers may not have it.
        let Ok(p) = Painter::without_card() else { return eprintln!("skipped: no EGL") };
        println!("{}", p.name());
        let memory = SharedMemory::create(6 * 4).unwrap();
        memory.copy_in(0, &[0xff10_2030, 0xff40_5060, 0x8040_2000, 0, 0xffff_ffff, 0xff00_00ff]);
        let picture = p.empty((3, 2)).unwrap();
        p.fill(&picture, &memory).unwrap();
        assert!(p.fill(&p.empty((3, 3)).unwrap(), &memory).is_err());
        let canvas = p.canvas((5, 3), false).unwrap();
        let place = |x, y| Place { x, y, width: 3, height: 2 };
        let all = Place { x: 0, y: 0, width: 5, height: 3 };
        let pictures = [(&picture, place(-1, 0), false), (&picture, place(2, 1), true)].into_iter();
        p.draw(&canvas, 0x204060, &[all], pictures).unwrap();
        // Changes nothing but one point, which gets its color back.
        let (one, other) = (Place { x: 3, y: 2, width: 1, height: 1 }, p.empty((3, 2)).unwrap());
        let nothing = [(&other, all, false)].into_iter();
        p.draw(&canvas, 0xffffff, &[one], nothing.clone().take(0)).unwrap();
        assert_eq!(canvas.pixels()[13] & 0xff_ffff, 0xffffff);
        assert_ne!(canvas.pixels()[12] & 0xff_ffff, 0xffffff);
        let again = [(&picture, place(-1, 0), false), (&picture, place(2, 1), true)].into_iter();
        p.draw(&canvas, 0x204060, &[one], again).unwrap();
        // Lines that are the same already, and too many.
        p.fill_lines(&picture, &memory, 1, 1).unwrap();
        assert!(p.fill_lines(&picture, &memory, 1, 2).is_err());
        let got: Vec<u32> = canvas.pixels().iter().map(|p| p & 0xff_ffff).collect();
        let b = 0x204060;
        // Half of the background shines through, premultiplied.
        let mixed = 0x50_4030;
        let wanted = [
            [0x405060, 0x402000, b, b, b],
            [0xffffff, 0x0000ff, 0x102030, 0x405060, mixed],
            [b, b, b, 0xffffff, 0x0000ff],
        ];
        let near = |a: u32, b: u32| (0..3).all(|i| (a >> (8 * i) & 0xff).abs_diff(b >> (8 * i) & 0xff) <= 1);
        assert!(got.iter().zip(wanted.concat()).all(|(a, b)| near(*a, b)), "{got:06x?}");
    }
}

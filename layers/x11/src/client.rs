// SPDX-License-Identifier: MIT
//! The connection of one app: bytes in and out.
use crate::server::*;
use crate::xkb::Reader;
use bwos::unix::{program_of, session_of, starters_of, Watch};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use x11rb_protocol::protocol::xproto::*;
use x11rb_protocol::x11_utils::{RequestHeader, Serialize};

/// An app that lets this much pile up isn't reading.
const MAX_QUEUED: usize = 256 << 20;
/// Stop taking requests while there is this much that it hasn't read.
const ENOUGH: usize = 4 << 20;

pub struct Client {
    pub stream: Watch<UnixStream>,
    /// Past the greeting.
    open: bool,
    /// Requests may be longer than the first version allowed.
    pub long: bool,
    pub keyboard: Reader,
    input: Vec<u8>,
    /// How much of the input was used already.
    used: usize,
    pub output: Vec<u8>,
    pub sequence: u32,
    pub process: u32,
    /// Never the same as another's if it is unknown.
    session: u32,
    /// Everything that BlackWind started without a session of its own shares
    /// ours.
    session_is_ours: bool,
    /// For Windows programs, the folder of the Wine that runs them. On Windows
    /// they all work together, and Wine relies on it: one of its processes keeps
    /// the clipboard, for example.
    wine: Option<PathBuf>,
    /// What its program is called, for the log.
    pub name: String,
    /// Where its program is, if that is a folder of its own and not one for all
    /// kinds of programs.
    folder: Option<PathBuf>,
    /// The process that started it, the one before, and so on.
    starters: Vec<u32>,
}

fn number(b: &[u8]) -> usize {
    u16::from_le_bytes([b[0], b[1]]) as usize
}

fn is_wine(program: &Path) -> bool {
    program.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"wine"))
}

impl Client {
    pub fn new(stream: UnixStream, process: u32) -> Client {
        // Higher than any process number.
        let (session, session_is_ours) = session_of(process).unwrap_or((process | 1 << 31, false));
        let (input, output) = (vec![], vec![]);
        let program = program_of(process);
        let common = ["bin", "sbin", "libexec", "games", "lib"];
        let own = |f: &&Path| f.file_name().is_some_and(|n| !common.iter().any(|c| n == *c));
        let folder = program.as_deref().and_then(Path::parent).filter(own).map(PathBuf::from);
        Client {
            stream: Watch(stream),
            open: false,
            long: false,
            keyboard: Reader::default(),
            input,
            used: 0,
            output,
            sequence: 0,
            process,
            session,
            session_is_ours,
            name: program.as_deref().and_then(Path::file_name).map_or("?".into(), |n| n.to_string_lossy().into()),
            folder,
            wine: program.filter(|p| is_wine(p)).and_then(|p| Some(p.parent()?.into())),
            starters: starters_of(process),
        }
    }

    /// Whether this one was started by that one, maybe not directly.
    pub fn is_from(&self, other: &Client) -> bool {
        self.starters.contains(&other.process)
    }

    /// Whether both belong to the same app. Some have a process for drawing, for
    /// example.
    pub fn is_same_app(&self, other: &Client) -> bool {
        let session = self.session == other.session;
        let wine = self.wine.is_some() && self.wine == other.wine;
        let related = self.is_from(other) || other.is_from(self);
        // Such as Steam and its browser. Without looking at the folder, all that
        // was started from a terminal would count as part of it.
        let together = self.folder.is_some() && self.folder == other.folder;
        self.process == other.process || wine || session && !self.session_is_ours || related && (session || together)
    }

    pub fn listens(&self) -> bool {
        self.output.len() < ENOUGH
    }

    /// Whether there is a request that was read but not handled.
    pub fn has_request(&self) -> bool {
        self.open && matches!(self.frame(), Ok(Some(_)))
    }

    /// Read what there is. False if the app has left.
    pub fn read(&mut self) -> Result<bool> {
        self.input.drain(..self.used);
        self.used = 0;
        let mut part = [0; 65536];
        // Enough for a large image, but not so much that others have to wait.
        for _ in 0..64 {
            match self.stream.0.read(&mut part) {
                Ok(0) => return Ok(false),
                Ok(n) => self.input.extend(&part[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    pub fn write(&mut self) -> Result<()> {
        let mut done = 0;
        while done < self.output.len() {
            match self.stream.0.write(&self.output[done..]) {
                Ok(n) => done += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        self.output.drain(..done);
        if self.output.len() > MAX_QUEUED {
            return Err(Error::other("doesn't read what it is sent"));
        }
        Ok(())
    }

    /// Answer the greeting, once it is there. Who may connect was checked
    /// before, so passwords in it don't matter.
    pub fn greet(&mut self, id: u32, screen: (u32, u32), root_mask: u32) -> Result<()> {
        if self.open || self.input.len() < 12 {
            return Ok(());
        }
        if self.input[0] != b'l' {
            return Err(Error::other("has another byte order"));
        }
        let length = 12 + number(&self.input[6..]).next_multiple_of(4) + number(&self.input[8..]).next_multiple_of(4);
        if self.input.len() < length {
            return Ok(());
        }
        self.used = length;
        self.open = true;
        let mut bytes = Vec::new();
        setup(id, screen, root_mask).serialize_into(&mut bytes);
        let words = (bytes.len() / 4 - 2) as u16;
        bytes[6..8].copy_from_slice(&words.to_le_bytes());
        self.output.extend(bytes);
        Ok(())
    }

    /// Where the next request is: its header, and its body in the input.
    fn frame(&self) -> Result<Option<(RequestHeader, std::ops::Range<usize>)>> {
        let rest = &self.input[self.used..];
        if rest.len() < 4 {
            return Ok(None);
        }
        let (mut words, mut head) = (number(&rest[2..]) as u32, 1);
        if words == 0 && self.long {
            let Some(n) = rest.get(4..8) else { return Ok(None) };
            (words, head) = (u32::from_le_bytes(n.try_into().unwrap()), 2);
        }
        if words < head || words > MAX_REQUEST {
            return Err(Error::other("sent a request of an impossible length"));
        }
        if rest.len() < words as usize * 4 {
            return Ok(None);
        }
        let header = RequestHeader { major_opcode: rest[0], minor_opcode: rest[1], remaining_length: words - head };
        Ok(Some((header, self.used + head as usize * 4..self.used + words as usize * 4)))
    }

    /// The next complete request.
    pub fn request(&mut self) -> Result<Option<(RequestHeader, Vec<u8>)>> {
        if !self.open {
            return Ok(None);
        }
        let Some((header, body)) = self.frame()? else { return Ok(None) };
        self.used = body.end;
        self.sequence = self.sequence.wrapping_add(1);
        Ok(Some((header, self.input[body].to_vec())))
    }
}

fn setup(id: u32, (width, height): (u32, u32), root_mask: u32) -> Setup {
    let visual = |visual_id| Visualtype {
        visual_id,
        class: VisualClass::TRUE_COLOR,
        bits_per_rgb_value: 8,
        colormap_entries: 256,
        red_mask: 0xff0000,
        green_mask: 0xff00,
        blue_mask: 0xff,
    };
    let depth = |depth, visuals| Depth { depth, visuals };
    let depths = vec![
        depth(24, vec![visual(VISUAL), visual(VISUAL_SINGLE)]),
        depth(1, vec![]),
        depth(4, vec![]),
        depth(8, vec![]),
        depth(16, vec![]),
    ];
    let format =
        |depth: u8| Format { depth, bits_per_pixel: crate::surface::bits_per_pixel(depth) as u8, scanline_pad: 32 };
    // As if there were 96 pixels to an inch, which is what apps expect.
    let millimeters = |p: u32| (p as f32 * 25.4 / 96.0).round() as u16;
    Setup {
        status: 1,
        protocol_major_version: 11,
        protocol_minor_version: 0,
        length: 0,
        // Some apps look at this to work around old versions of others.
        release_number: 12101004,
        resource_id_base: id << ID_BITS,
        resource_id_mask: (1 << ID_BITS) - 1,
        motion_buffer_size: 0,
        maximum_request_length: u16::MAX,
        image_byte_order: ImageOrder::LSB_FIRST,
        bitmap_format_bit_order: ImageOrder::LSB_FIRST,
        bitmap_format_scanline_unit: 32,
        bitmap_format_scanline_pad: 32,
        min_keycode: 8,
        max_keycode: 255,
        vendor: b"BlackWind".to_vec(),
        pixmap_formats: [1, 4, 8, 16, 24, 32].map(format).to_vec(),
        roots: vec![Screen {
            root: ROOT,
            default_colormap: COLORMAP,
            white_pixel: 0xffffff,
            black_pixel: 0,
            current_input_masks: root_mask.into(),
            width_in_pixels: width as u16,
            height_in_pixels: height as u16,
            width_in_millimeters: millimeters(width),
            height_in_millimeters: millimeters(height),
            min_installed_maps: 1,
            max_installed_maps: 1,
            root_visual: VISUAL,
            backing_stores: BackingStore::NOT_USEFUL,
            save_unders: false,
            root_depth: 24,
            allowed_depths: depths.into_iter().chain([depth(32, vec![visual(VISUAL_ALPHA)])]).collect(),
        }],
    }
}

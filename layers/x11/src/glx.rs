// SPDX-License-Identifier: MIT
//! The GLX extension: OpenGL for X11 apps.
//!
//! Apps draw by themselves, with the OpenGL library in their own process, and
//! hand over finished pictures. We only say which kinds of windows there are, and
//! keep track of the names that apps give to things. Sending us the commands to
//! draw with, as in the old days, isn't possible. X.org doesn't allow it either
//! unless told to.
use crate::server::*;
use bw_abi::keep;

const BAD_CONTEXT: u8 = GLX.error;
const BAD_GLX_PIXMAP: u8 = GLX.error + 3;
const BAD_CONTEXT_TAG: u8 = GLX.error + 4;
const BAD_PRIVATE_REQUEST: u8 = GLX.error + 8;
const BAD_CONFIG: u8 = GLX.error + 9;
const BAD_PBUFFER: u8 = GLX.error + 10;
const BAD_GLX_WINDOW: u8 = GLX.error + 12;
const BAD_PROFILE: u8 = GLX.error + 13;

const DONT_CARE: u32 = 0xffff_ffff;
const NONE: u32 = 0x8000;
const TRUE_COLOR: u32 = 4;
const TRUE_COLOR_CONFIG: u32 = 0x8002;
/// Attributes that are used in more than one place.
const VISUAL_ID: u32 = 0x800b;
const SCREEN: u32 = 0x800c;
const CONFIG_ID: u32 = 0x8013;
const RENDER_TYPE: u32 = 0x8011;
const RGBA: u32 = 0x8014;
const WIDTH: u32 = 0x801d;
const HEIGHT: u32 = 0x801e;

const EXTENSIONS: &str = "GLX_ARB_context_flush_control GLX_ARB_create_context GLX_ARB_create_context_no_error \
GLX_ARB_create_context_profile GLX_ARB_create_context_robustness GLX_ARB_framebuffer_sRGB GLX_ARB_multisample \
GLX_EXT_create_context_es_profile GLX_EXT_create_context_es2_profile GLX_EXT_framebuffer_sRGB GLX_EXT_libglvnd \
GLX_EXT_no_config_context GLX_EXT_texture_from_pixmap GLX_EXT_visual_info GLX_EXT_visual_rating \
GLX_MESA_copy_sub_buffer GLX_SGIS_multisample GLX_SGIX_fbconfig GLX_SGIX_pbuffer GLX_SGIX_visual_select_group \
GLX_SGI_make_current_read ";

pub enum Glx {
    Context { config: u32, share: u32, kind: u32 },
    Window { window: u32, config: u32 },
    Pixmap { pixmap: u32, config: u32 },
}

keep!(enum Glx { Context { config, share, kind }, Window { window, config }, Pixmap { pixmap, config } });

/// A kind of drawing surface. All have eight bits for each color and for alpha,
/// even where alpha isn't shown: apps that need it to draw shouldn't have to take
/// a window that others shine through.
#[derive(Clone, Copy)]
struct Config {
    id: u32,
    visual: u32,
    double: bool,
    depth: u32,
    stencil: u32,
    samples: u32,
    srgb: bool,
}

const fn config(visual: u32, double: bool) -> Config {
    Config { id: 0, visual, double, depth: 24, stencil: 8, samples: 0, srgb: false }
}

/// What a window with each visual gets if an app only asks for that.
const VISUAL_CONFIGS: [Config; VISUALS.len()] =
    [config(VISUAL, true), config(VISUAL_ALPHA, true), config(VISUAL_SINGLE, false)];

/// The plain ones come first, since apps take the first that is good enough.
fn configs() -> Vec<Config> {
    let mut all = vec![];
    for srgb in [false, true] {
        for samples in [0, 4] {
            for visual in [VISUAL, VISUAL_ALPHA] {
                for double in [true, false] {
                    // The transparent visual is double-buffered, so all of its configs have to be. A context from a
                    // single-buffered one draws to the front, even in a window that swaps.
                    if visual == VISUAL_ALPHA && !double {
                        continue;
                    }
                    for (depth, stencil) in [(24, 8), (24, 0), (16, 0), (0, 0)] {
                        let id = 0x200 + all.len() as u32;
                        let visual = if visual == VISUAL && !double { VISUAL_SINGLE } else { visual };
                        all.push(Config { id, visual, double, depth, stencil, samples, srgb });
                    }
                }
            }
        }
    }
    all
}

fn find_config(id: u32) -> Res<Config> {
    configs().into_iter().find(|c| c.id == id).ok_or(Fail(BAD_CONFIG, id))
}

impl Config {
    fn attributes(&self) -> Vec<(u32, u32)> {
        let on = |b: bool| b as u32;
        let mut all = vec![
            (VISUAL_ID, self.visual),
            (CONFIG_ID, self.id),
            // Apps can show it.
            (0x8012, 1),
            (4, 1),
            // Colors, not indexes.
            (RENDER_TYPE, 1),
            (5, on(self.double)),
            (6, 0),
            (2, 32),
            (3, 0),
            (7, 0),
            (8, 8),
            (9, 8),
            (10, 8),
            (11, 8),
            // The accumulation buffer.
            (14, 0),
            (15, 0),
            (16, 0),
            (17, 0),
            (12, self.depth),
            (13, self.stencil),
            (0x22, TRUE_COLOR_CONFIG),
        ];
        all.extend(self.extras());
        all.extend([
            // How buffers are swapped: not said.
            (0x8060, 0x8063),
            // For windows, pixmaps and pbuffers.
            (0x8010, 7),
            // Pixmaps as textures.
            (0x20d0, 1),
            (0x20d1, 1),
            (0x20d2, 0),
            (0x20d3, 7),
            (0x20d4, DONT_CARE),
            // Limits of pbuffers: none that we would know.
            (0x8016, 0),
            (0x8017, 0),
            (0x8018, 0),
            (0x8019, 0),
            (0x801a, 0),
            (0x20b2, on(self.srgb)),
        ]);
        all
    }

    /// The pairs that visuals have too.
    fn extras(&self) -> [(u32, u32); 10] {
        [
            // No caveats, and no color that means transparent.
            (0x20, NONE),
            (0x23, NONE),
            (0x25, DONT_CARE),
            (0x26, DONT_CARE),
            (0x27, DONT_CARE),
            (0x28, DONT_CARE),
            (0x24, 0),
            (0x186a1, self.samples),
            (0x186a0, (self.samples > 0) as u32),
            // Apps that don't ask for transparent windows shouldn't get them.
            (0x8028, (self.visual == VISUAL_ALPHA) as u32),
        ]
    }

    fn as_visual(&self) -> Vec<u32> {
        let first = [self.visual, TRUE_COLOR, 1, 8, 8, 8, 8, 0, 0, 0, 0, self.double as u32, 0];
        let then = [32, self.depth, self.stencil, 0, 0];
        let pairs = self.extras().into_iter().flat_map(|(k, v)| [k, v]);
        first.into_iter().chain(then).chain(pairs).collect()
    }
}

/// The numbers in a request.
struct Words<'a>(&'a [[u8; 4]]);

impl Words<'_> {
    fn next(&mut self) -> Res<u32> {
        let (first, rest) = self.0.split_first().ok_or(Fail(BAD_LENGTH, 0))?;
        self.0 = rest;
        Ok(u32::from_le_bytes(*first))
    }

    fn all<const N: usize>(&mut self) -> Res<[u32; N]> {
        let mut out = [0; N];
        for o in &mut out {
            *o = self.next()?;
        }
        Ok(out)
    }

    /// A number of pairs, which has to be the rest.
    fn pairs(&mut self) -> Res<Vec<(u32, u32)>> {
        let n = self.next()? as usize;
        if !self.0.len().is_multiple_of(2) || n != self.0.len() / 2 {
            return Err(Fail(BAD_LENGTH, 0));
        }
        (0..n).map(|_| Ok((self.next()?, self.next()?))).collect()
    }
}

fn check_screen(screen: u32) -> Res {
    if screen == 0 {
        Ok(())
    } else {
        Err(Fail(BAD_MATCH, screen))
    }
}

/// Whether there is such a version of OpenGL. The library knows which it can do.
fn check_version(asked: &[(u32, u32)]) -> Res {
    const MAJOR: u32 = 0x2091;
    const MINOR: u32 = 0x2092;
    const PROFILE: u32 = 0x9126;
    const EMBEDDED: u32 = 4;
    // The layer, flags, what happens after a crash and at a switch, and no errors.
    const OTHERS: [u32; 7] = [0x2093, 0x2094, 0x8256, 0x2097, 0x31b3, RENDER_TYPE, SCREEN];
    let (mut major, mut minor, mut profile) = (1, 0, 1);
    for (key, value) in asked {
        match *key {
            MAJOR => major = *value,
            MINOR => minor = *value,
            PROFILE => profile = *value,
            k if OTHERS.contains(&k) => {}
            k => return Err(Fail(BAD_VALUE, k)),
        }
    }
    if ![1, 2, EMBEDDED].contains(&profile) {
        return Err(Fail(BAD_PROFILE, profile));
    }
    let last = match (major, profile) {
        (1, EMBEDDED) => 1,
        (2, EMBEDDED) => 0,
        (3, EMBEDDED) => 2,
        (1, _) => 5,
        (2, _) => 1,
        (3, _) => 3,
        // The library knows about later ones.
        (4.., 1 | 2) => u32::MAX,
        _ => return Err(Fail(BAD_MATCH, major)),
    };
    if minor > last {
        return Err(Fail(BAD_MATCH, minor));
    }
    Ok(())
}

impl Server {
    /// One request. These aren't in the list of parsed ones, since what they have
    /// is only numbers.
    pub fn glx(&mut self, c: u32, minor: u8, body: &[u8]) -> Res {
        let mut words = Words(body.as_chunks().0);
        let w = &mut words;
        match minor {
            // Version, information about the app, and nothing.
            7 => {
                let [_, _] = w.all()?;
                self.answer_numbers(c, [1, 4], &[])
            }
            20 | 33 | 35 => Ok(()),
            14 => {
                check_screen(w.next()?)?;
                let all = VISUAL_CONFIGS.map(|v| v.as_visual());
                self.answer_numbers(c, [all.len() as u32, all[0].len() as u32], &all.concat())
            }
            21 => self.tell_configs(c, w.next()?),
            18 => {
                check_screen(w.next()?)?;
                self.answer_text(c, EXTENSIONS)
            }
            19 => {
                let [screen, name] = w.all()?;
                check_screen(screen)?;
                let text = match name {
                    1 => "BlackWind",
                    2 => "1.4",
                    3 => EXTENSIONS,
                    // The library that apps should load. NVIDIA's own needs its
                    // own extension of the server.
                    0x20f6 => "mesa",
                    _ => return Err(Fail(BAD_VALUE, name)),
                };
                self.answer_text(c, text)
            }

            3 => {
                let [id, visual, screen, share, direct] = w.all()?;
                check_screen(screen)?;
                let known = VISUAL_CONFIGS.iter().any(|v| v.visual == visual);
                let found = configs().into_iter().find(|v| known && v.visual == visual);
                let config = found.ok_or(Fail(BAD_VALUE, visual))?.id;
                self.create_context(c, id, config, share, direct, RGBA)
            }
            24 => {
                let [id, config, screen, kind, share, direct] = w.all()?;
                self.create_config_context(c, id, config, screen, kind, share, direct)
            }
            34 => {
                let [id, config, screen, share, direct] = w.all()?;
                let asked = w.pairs()?;
                check_screen(screen)?;
                // Newer apps may leave the kind of surface open.
                if config != 0 {
                    find_config(config)?;
                }
                check_version(&asked)?;
                let kind = asked.iter().find(|a| a.0 == RENDER_TYPE).map_or(RGBA, |a| a.1);
                self.create_context(c, id, config, share, direct, kind)
            }
            4 => {
                let id = w.next()?;
                self.free(id, BAD_CONTEXT, |t| matches!(t, Thing::Glx(Glx::Context { .. })))
            }
            6 => {
                self.context(w.next()?)?;
                self.answer_numbers(c, [1, 0], &[])
            }
            25 => {
                let id = w.next()?;
                self.tell_context(c, id)
            }
            // Only for drawing through us, except for having no context.
            5 | 26 => {
                let id = if minor == 5 { w.all::<3>()?[1] } else { w.all::<4>()?[3] };
                if id != 0 {
                    self.context(id)?;
                    return Err(Fail(BAD_MATCH, id));
                }
                self.answer_numbers(c, [0, 0], &[])
            }
            8 | 9 => match w.next()? {
                0 => Ok(()),
                tag => Err(Fail(BAD_CONTEXT_TAG, tag)),
            },
            11 => {
                let [tag, drawable] = w.all()?;
                if tag != 0 {
                    return Err(Fail(BAD_CONTEXT_TAG, tag));
                }
                self.surface_of(drawable).map(drop)
            }

            13 => {
                let [screen, visual, pixmap, id] = w.all()?;
                check_screen(screen)?;
                let config = configs().into_iter().find(|v| v.visual == visual).ok_or(Fail(BAD_VALUE, visual))?;
                self.create_glx_pixmap(c, id, pixmap, config)
            }
            22 => {
                let [screen, config, pixmap, id] = w.all()?;
                w.pairs()?;
                check_screen(screen)?;
                self.create_glx_pixmap(c, id, pixmap, find_config(config)?)
            }
            15 | 23 => {
                let id = w.next()?;
                self.free(id, BAD_GLX_PIXMAP, |t| matches!(t, Thing::Glx(Glx::Pixmap { .. })))
            }
            27 => {
                let [screen, config, id] = w.all()?;
                let asked = w.pairs()?;
                check_screen(screen)?;
                let side = |key: u32| asked.iter().rev().find(|a| a.0 == key).map_or(0, |a| a.1);
                self.create_pbuffer(c, id, config, (side(0x8041), side(0x8040)))
            }
            28 => {
                let id = w.next()?;
                self.free(id, BAD_PBUFFER, |t| matches!(t, Thing::Pixmap(_)))
            }
            31 => {
                let [screen, config, window, id] = w.all()?;
                w.pairs()?;
                check_screen(screen)?;
                let config = find_config(config)?;
                if self.window(window)?.visual != config.visual {
                    return Err(Fail(BAD_MATCH, window));
                }
                if !self.may_change(c, window) {
                    return Err(Fail(BAD_ACCESS, window));
                }
                self.insert(c, id, Thing::Glx(Glx::Window { window, config: config.id }))
            }
            32 => {
                let id = w.next()?;
                self.free(id, BAD_GLX_WINDOW, |t| matches!(t, Thing::Glx(Glx::Window { .. })))
            }
            29 => {
                let id = w.next()?;
                self.tell_drawable(c, id)
            }
            // The only thing to change is which events to send, and there are none.
            30 => {
                self.surface_of(w.next()?)?;
                w.pairs().map(drop)
            }

            16 | 17 => self.older_glx(c, w),
            // All others are for drawing through us.
            _ => Err(Fail(BAD_CONTEXT_TAG, 0)),
        }
    }

    /// The names that some of the above had as extensions.
    fn older_glx(&mut self, c: u32, w: &mut Words) -> Res {
        let [code, _tag] = w.all()?;
        match code {
            1024 => {
                let id = w.next()?;
                self.tell_context(c, id)
            }
            65540 => self.tell_configs(c, w.next()?),
            65541 => {
                let [id, config, screen, kind, share, direct] = w.all()?;
                self.create_config_context(c, id, config, screen, kind, share, direct)
            }
            65542 => {
                let [screen, config, pixmap, id] = w.all()?;
                check_screen(screen)?;
                self.create_glx_pixmap(c, id, pixmap, find_config(config)?)
            }
            65543 => {
                let [screen, config, id, width, height] = w.all()?;
                check_screen(screen)?;
                self.create_pbuffer(c, id, config, (width, height))
            }
            65544 => {
                let id = w.next()?;
                self.free(id, BAD_PBUFFER, |t| matches!(t, Thing::Pixmap(_)))
            }
            65545 => self.surface_of(w.next()?).map(drop),
            65546 => {
                let id = w.next()?;
                self.tell_drawable(c, id)
            }
            _ => Err(Fail(BAD_PRIVATE_REQUEST, code)),
        }
    }

    /// Most answers have two numbers, and a list whose length is known from them.
    fn answer_numbers(&mut self, c: u32, first: [u32; 2], list: &[u32]) -> Res {
        let mut bytes = vec![0; 32];
        bytes[0] = 1;
        bytes[8..12].copy_from_slice(&first[0].to_le_bytes());
        bytes[12..16].copy_from_slice(&first[1].to_le_bytes());
        bytes.extend(list.iter().flat_map(|v| v.to_le_bytes()));
        self.reply_bytes(c, bytes);
        Ok(())
    }

    fn answer_pairs(&mut self, c: u32, pairs: &[(u32, u32)]) -> Res {
        let list: Vec<u32> = pairs.iter().flat_map(|(k, v)| [*k, *v]).collect();
        self.answer_numbers(c, [pairs.len() as u32, 0], &list)
    }

    fn answer_text(&mut self, c: u32, text: &str) -> Res {
        let mut bytes = vec![0; 32];
        bytes[0] = 1;
        // With the zero at the end.
        bytes[12..16].copy_from_slice(&(text.len() as u32 + 1).to_le_bytes());
        bytes.extend(text.bytes().chain([0]));
        self.reply_bytes(c, bytes);
        Ok(())
    }

    fn tell_configs(&mut self, c: u32, screen: u32) -> Res {
        check_screen(screen)?;
        let all: Vec<_> = configs().iter().map(Config::attributes).collect();
        let first = [all.len() as u32, all[0].len() as u32];
        let list: Vec<u32> = all.concat().into_iter().flat_map(|(k, v)| [k, v]).collect();
        self.answer_numbers(c, first, &list)
    }

    fn context(&self, id: u32) -> Res<(u32, u32, u32)> {
        match self.things.get(&id) {
            Some(Thing::Glx(Glx::Context { config, share, kind })) => Ok((*config, *share, *kind)),
            _ => Err(Fail(BAD_CONTEXT, id)),
        }
    }

    fn create_context(&mut self, c: u32, id: u32, config: u32, share: u32, direct: u32, kind: u32) -> Res {
        self.check_new(c, id)?;
        if share != 0 {
            self.context(share)?;
        }
        if direct & 0xff == 0 {
            return Err(Fail(BAD_VALUE, 0));
        }
        self.insert(c, id, Thing::Glx(Glx::Context { config, share, kind }))
    }

    #[allow(clippy::too_many_arguments)]
    fn create_config_context(
        &mut self,
        c: u32,
        id: u32,
        config: u32,
        screen: u32,
        kind: u32,
        share: u32,
        direct: u32,
    ) -> Res {
        check_screen(screen)?;
        find_config(config)?;
        self.create_context(c, id, config, share, direct, kind)
    }

    fn tell_context(&mut self, c: u32, id: u32) -> Res {
        let (config, share, kind) = self.context(id)?;
        let visual = find_config(config).map_or(0, |v| v.visual);
        let all = [(0x800a, share), (VISUAL_ID, visual), (SCREEN, 0), (CONFIG_ID, config), (RENDER_TYPE, kind)];
        self.answer_pairs(c, &all)
    }

    fn create_glx_pixmap(&mut self, c: u32, id: u32, pixmap: u32, config: Config) -> Res {
        let depth = self.pixmap(pixmap).map_err(|_| Fail(BAD_DRAWABLE, pixmap))?.borrow().depth;
        let wanted = if config.visual == VISUAL_ALPHA { 32 } else { 24 };
        if depth != wanted {
            return Err(Fail(BAD_MATCH, pixmap));
        }
        self.insert(c, id, Thing::Glx(Glx::Pixmap { pixmap, config: config.id }))
    }

    /// Somewhere to draw that is never shown. The library uses it as a pixmap.
    fn create_pbuffer(&mut self, c: u32, id: u32, config: u32, (width, height): (u32, u32)) -> Res {
        let depth = if find_config(config)?.visual == VISUAL_ALPHA { 32 } else { 24 };
        let side = |v: u32| u16::try_from(v.max(1)).map_err(|_| Fail(BAD_ALLOC, v));
        self.new_pixmap(c, id, side(width)?, side(height)?, depth)
    }

    /// The size of something to draw on, and which kind it is if we know.
    fn surface_of(&self, id: u32) -> Res<((i32, i32), Option<u32>)> {
        let (at, config) = match self.things.get(&id) {
            Some(Thing::Glx(Glx::Window { window, config })) => (*window, Some(*config)),
            Some(Thing::Glx(Glx::Pixmap { pixmap, config })) => (*pixmap, Some(*config)),
            _ => (id, None),
        };
        let size = match (self.windows.get(&at), self.things.get(&at)) {
            (Some(w), _) => (w.w, w.h),
            (_, Some(Thing::Pixmap(p))) => (p.borrow().w, p.borrow().h),
            _ => return Err(Fail(BAD_DRAWABLE, id)),
        };
        Ok((size, config))
    }

    fn tell_drawable(&mut self, c: u32, id: u32) -> Res {
        let ((width, height), config) = self.surface_of(id)?;
        // Not upside down, on this screen, and a texture of the usual kind.
        let mut all = vec![(0x20d4, 0), (WIDTH, width as u32), (HEIGHT, height as u32), (SCREEN, 0), (0x20d6, 0x20dc)];
        all.extend(config.map(|v| (CONFIG_ID, v)));
        self.answer_pairs(c, &all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_of_surfaces() {
        let all = configs();
        let length = all[0].attributes().len();
        for (i, v) in all.iter().enumerate() {
            assert_eq!(v.id, 0x200 + i as u32);
            assert_eq!(v.attributes().len(), length);
            // Apps choose a config by its visual, so the two have to agree on this.
            assert!(VISUAL_CONFIGS.iter().any(|w| (w.visual, w.double) == (v.visual, v.double)));
        }
        for (v, (_, id)) in VISUAL_CONFIGS.iter().zip(VISUALS) {
            assert_eq!(v.visual, id);
        }
    }

    #[test]
    fn versions() {
        let check = |major, minor, profile| check_version(&[(0x2091, major), (0x2092, minor), (0x9126, profile)]);
        assert!(check(4, 6, 1).is_ok() && check(3, 2, 4).is_ok() && check(2, 1, 2).is_ok());
        assert!(check(3, 4, 1).is_err() && check(0, 1, 1).is_err() && check(3, 3, 3).is_err());
        assert!(check_version(&[]).is_ok());
        assert!(check_version(&[(1, 1)]).is_err());
    }

    #[test]
    fn lengths() {
        let bytes = [[2, 0, 0, 0], [1, 0, 0, 0], [5, 0, 0, 0]];
        assert!(Words(&bytes).pairs().is_err());
        assert!(Words(&[[255; 4], [0; 4], [0; 4]]).pairs().is_err());
        assert_eq!(Words(&[[1, 0, 0, 0], [7, 0, 0, 0], [8, 0, 0, 0]]).pairs().unwrap(), [(7, 8)]);
        assert!(Words(&bytes).all::<4>().is_err());
    }
}

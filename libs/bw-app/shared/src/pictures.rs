// SPDX-License-Identifier: MIT
//! Finds pictures and reads them, on a thread of its own: a photo can take a
//! large part of a second.
use bwos::{Pipe, Wait};
use image::imageops::{crop_imm, resize, thumbnail, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};
use interface::News;
use knight::Image;
use std::io::{BufReader, Error, Read, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

/// How the names of files end that we can read.
pub const TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "svg"];
/// Larger files, and pictures larger than this in memory, are not opened.
const MAX_BYTES: u64 = 512 << 20;
const MAX_SIDE: u32 = 32768;
/// How many pictures to list, how much to look at for that, and how deep.
const MAX_FOUND: usize = 2000;
const MAX_ENTRIES: usize = 50_000;
const MAX_DEPTH: usize = 3;

enum Job {
    Find,
    Read(String, (u32, u32)),
}

/// [`News`], which can't leave its thread.
enum Done {
    Found(Vec<String>),
    Read(String, (u32, u32), Option<Vec<u32>>),
}

pub struct Pictures {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    /// Has something to read when there is news.
    woken: Pipe,
}

impl Pictures {
    pub fn new() -> Result<Pictures> {
        let (jobs, todo) = channel();
        let (tell, done) = channel();
        let (woken, wake) = bwos::pipe()?;
        std::thread::Builder::new().name("pictures".into()).spawn(move || work(todo, tell, wake))?;
        Ok(Pictures { jobs, done, woken })
    }

    pub fn find(&self) {
        let _ = self.jobs.send(Job::Find);
    }

    pub fn read(&self, path: &str, size: (u32, u32)) {
        let _ = self.jobs.send(Job::Read(path.into(), size));
    }

    pub fn next(&self) -> Option<News> {
        // First, so that what comes after it wakes us again.
        while matches!(self.woken.read(&mut [0; 64]), Ok(Some(1..))) {}
        Some(match self.done.try_recv().ok()? {
            Done::Found(paths) => News::Pictures(paths),
            Done::Read(path, size, pixels) => {
                let image = pixels.and_then(|p| Image::new(size.0 as usize, size.1 as usize, p));
                News::Picture { path, size, image }
            }
        })
    }

    pub fn wait(&self) -> Wait<'_> {
        Wait::read(&self.woken)
    }
}

fn work(todo: Receiver<Job>, tell: Sender<Done>, wake: Pipe) {
    // Several monitors want the same one.
    let mut last: Option<(String, Option<Picture>)> = None;
    loop {
        let job = match todo.try_recv() {
            Ok(job) => job,
            Err(_) => {
                last = None;
                let Ok(job) = todo.recv() else { return };
                job
            }
        };
        let done = match job {
            Job::Find => Done::Found(find(bwos::wallpaper_folders())),
            Job::Read(path, size) => {
                let (file, most) = match path.starts_with('/') {
                    true => (path.clone(), MAX_SIDE),
                    false => {
                        let images = cliche::wallpaper(&path).map(|w| w.images);
                        let images = images.inspect_err(|e| eprintln!("{e}")).unwrap_or_default();
                        (best(images, size).unwrap_or_default(), cliche::MAX_SIDE)
                    }
                };
                if last.as_ref().is_none_or(|l| l.0 != file) {
                    // Not two at once.
                    drop(last.take());
                    // Files can be anything, and a decoder may have mistakes.
                    let image = std::panic::catch_unwind(|| decode(Path::new(&file), most));
                    let image = image.unwrap_or_else(|_| Err(Error::other("it broke the decoder")));
                    let image = image.inspect_err(|e| eprintln!("{file}: {e}")).ok();
                    last = Some((file.clone(), image));
                }
                let image = last.as_ref().and_then(|l| l.1.as_ref());
                Done::Read(
                    path,
                    size,
                    image.and_then(|i| match i {
                        Picture::Pixels(i) => Some(cover(i, size)),
                        Picture::Svg => draw_svg(Path::new(&file), size)
                            .inspect_err(|e| eprintln!("{file}: {e}"))
                            .ok()
                            .map(|(_, pixels)| pixels),
                    }),
                )
            }
        };
        if tell.send(done).is_err() {
            return;
        }
        // It is full only if there is something to read already.
        let _ = wake.write(&[0]);
    }
}

/// All pictures in these folders, in this order.
fn find(folders: Vec<PathBuf>) -> Vec<String> {
    let mut found = vec![];
    let mut left = MAX_ENTRIES;
    for folder in folders {
        let from = found.len();
        look_in(&folder, MAX_DEPTH, &mut found, &mut left);
        found[from..].sort_by_cached_key(|p: &String| p.to_lowercase());
    }
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|p| seen.insert(p.clone()));
    found
}

fn look_in(folder: &Path, depth: usize, found: &mut Vec<String>, left: &mut usize) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if *left == 0 || found.len() >= MAX_FOUND {
            return;
        }
        *left -= 1;
        let path = entry.path();
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        // Links to folders could lead in circles.
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if depth > 1 {
                look_in(&path, depth - 1, found, left);
            }
            continue;
        }
        let end = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if TYPES.iter().any(|t| end.eq_ignore_ascii_case(t)) && path.is_file() {
            found.extend(path.to_str().map(String::from));
        }
    }
}

enum Picture {
    Pixels(RgbaImage),
    /// Drawn again for each size
    Svg,
}

/// The one with the most fitting shape, and of those the smallest that is large enough
fn best(images: Vec<String>, wanted: (u32, u32)) -> Option<String> {
    if images.len() < 2 {
        return images.into_iter().next();
    }
    let shape = |(w, h): (u32, u32)| (w as f64 / h as f64).ln();
    let rank = |path: &String| {
        // Those that can't be read come last.
        let (size, any_size) = size_of(Path::new(path)).unwrap_or(((0, 0), false));
        if size.0 == 0 || size.1 == 0 {
            return (u32::MAX, false, 0);
        }
        // Small differences don't count.
        let off = ((shape(size) - shape(wanted)).abs() * 20.0).round() as u32;
        let is_small = !any_size && (size.0 < wanted.0 || size.1 < wanted.1);
        let pixels = size.0 as i64 * size.1 as i64;
        (off, is_small, if is_small { -pixels } else { pixels })
    };
    images.into_iter().min_by_key(rank)
}

/// How large a picture is, and whether it could be any other size just as well
fn size_of(path: &Path) -> Result<((u32, u32), bool)> {
    if is_svg(path) {
        return Ok((draw_svg(path, (0, 0))?.0, true));
    }
    let reader = ImageReader::new(BufReader::new(std::fs::File::open(path)?)).with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(Error::other)?;
    let (w, h) = decoder.dimensions();
    let is_turned = decoder.orientation().is_ok_and(|o| {
        matches!(
            o,
            Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
        )
    });
    Ok((if is_turned { (h, w) } else { (w, h) }, false))
}

/// It has no fixed beginning.
fn is_svg(path: &Path) -> bool {
    let mut start = vec![];
    let read = std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut start));
    read.is_ok() && start.windows(4).any(|w| w == b"<svg") && image::guess_format(&start).is_err()
}

/// Another program draws it, which can do no harm. Returns the picture's own size and the pixels.
fn draw_svg(path: &Path, (width, height): (u32, u32)) -> Result<((u32, u32), Vec<u32>)> {
    let mut program = Command::new(bwos::program("bw-svg")?);
    program.args([width.to_string(), height.to_string()]).env_clear().current_dir("/");
    // Tests have their own fonts.
    program.envs(std::env::var_os("KNIGHT_FONTS").and_then(|f| Some(("KNIGHT_FONTS", std::path::absolute(f).ok()?))));
    let made = program.stdin(std::fs::File::open(path)?).stderr(Stdio::inherit()).output()?;
    let numbers = made.stdout.len() / 4;
    if !made.status.success() || numbers != 2 + width as usize * height as usize {
        return Err(Error::other(format!("it can't be drawn: {}", made.status)));
    }
    let mut numbers = made.stdout.chunks_exact(4).map(|n| [n[0], n[1], n[2], n[3]]);
    let mut side = || numbers.next().map_or(0, u32::from_le_bytes);
    let size = (side(), side());
    Ok((size, numbers.map(|[r, g, b, a]| u32::from_be_bytes([a, r, g, b])).collect()))
}

/// Read a file, the way up that the camera was held. Colors come premultiplied.
fn decode(path: &Path, most: u32) -> Result<Picture> {
    // Anything but a file could keep us waiting forever.
    let about = std::fs::metadata(path)?;
    if !about.is_file() || about.len() > MAX_BYTES {
        return Err(Error::other("not a file, or too large"));
    }
    if is_svg(path) {
        // It is drawn as large as it is needed, whatever its own size.
        return Ok(Picture::Svg);
    }
    let mut reader = ImageReader::new(BufReader::new(std::fs::File::open(path)?)).with_guessed_format()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(most), Some(most));
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(Error::other)?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(Error::other)?;
    image.apply_orientation(turned);
    let clear = image.color().has_alpha();
    let mut image = image.into_rgba8();
    if clear {
        for p in image.pixels_mut() {
            let a = p.0[3] as u32;
            p.0[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
        }
    }
    Ok(Picture::Pixels(image))
}

/// The middle of a picture in this size, as 0xAARRGGBB.
fn cover(image: &RgbaImage, (width, height): (u32, u32)) -> Vec<u32> {
    let (w, h) = image.dimensions();
    let scale = (width as f64 / w as f64).max(height as f64 / h as f64);
    let part = |size: u32, all: u32| ((size as f64 / scale).round() as u32).clamp(1, all);
    let (pw, ph) = (part(width, w), part(height, h));
    let part = crop_imm(image, (w - pw) / 2, (h - ph) / 2, pw, ph);
    let sized = if (pw, ph) == (width, height) {
        part.to_image()
    } else if scale < 0.25 {
        // Most of the way in a simple and fast way.
        resize(&thumbnail(&*part, width * 2, height * 2), width, height, FilterType::CatmullRom)
    } else {
        resize(&*part, width, height, FilterType::CatmullRom)
    };
    sized
        .pixels()
        .map(|p| {
            // Sharpening may make a color stronger than its alpha.
            let [r, g, b, a] = p.0.map(|v| v as u32);
            a << 24 | r.min(a) << 16 | g.min(a) << 8 | b.min(a)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bw-pictures-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in/it/too/deep")).unwrap();
        dir
    }

    #[test]
    fn finding() {
        let dir = folder("find");
        for f in ["b.PNG", "a.jpg", "c.txt", "noend", ".hidden.png", "in/it/d.webp", "in/it/too/deep/e.png"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        std::fs::create_dir(dir.join("folder.png")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, dir.join("circle")).unwrap();
        let found = find(vec![dir.join("none"), dir.clone(), dir.clone()]);
        assert_eq!(found, ["a.jpg", "b.PNG", "in/it/d.webp"].map(|f| dir.join(f).to_str().unwrap().to_string()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn covering() {
        // Red on the left, blue on the right, and green at the edges that get lost.
        let image = RgbaImage::from_fn(400, 100, |x, _| match x {
            100..200 => image::Rgba([255, 0, 0, 255]),
            200..300 => image::Rgba([0, 0, 255, 255]),
            _ => image::Rgba([0, 255, 0, 255]),
        });
        for (w, h) in [(200, 100), (20, 10), (50, 25), (600, 300), (2, 1)] {
            let small = cover(&image, (w, h));
            assert_eq!(small.len() as u32, w * h);
            if w > 2 {
                assert_eq!((small[(w / 4) as usize], small[(w * 3 / 4) as usize]), (0xffff0000, 0xff0000ff), "{w}");
            }
        }
        assert_eq!(cover(&RgbaImage::new(1, 5000), (300, 7)), vec![0; 2100]);
    }

    #[test]
    fn wrong_files() {
        let dir = folder("wrong");
        let mut good = std::io::Cursor::new(vec![]);
        RgbaImage::from_pixel(40, 30, image::Rgba([200, 100, 0, 128]))
            .write_to(&mut good, image::ImageFormat::Png)
            .unwrap();
        let (good, file) = (good.into_inner(), dir.join("x.jpg"));
        std::fs::write(&file, &good).unwrap();
        // The name may be wrong.
        let Ok(Picture::Pixels(image)) = decode(&file, MAX_SIDE) else { panic!("it is a picture") };
        assert_eq!(image.get_pixel(3, 3).0, [100, 50, 0, 128]);
        // Themes have a lower limit, but not for SVG.
        assert!(decode(&file, 39).is_err());
        let svg = dir.join("x.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="9"/>"#).unwrap();
        assert!(matches!(decode(&svg, 39), Ok(Picture::Svg)));
        for n in 0..good.len() - 12 {
            std::fs::write(&file, &good[..n]).unwrap();
            assert!(decode(&file, MAX_SIDE).is_err(), "{n}");
        }
        // 60000 pixels wide.
        let mut wide = good.clone();
        wide[16..20].copy_from_slice(&60000u32.to_be_bytes());
        std::fs::write(&file, &wide).unwrap();
        assert!(decode(&file, MAX_SIDE).is_err());
        assert!(decode(&dir, MAX_SIDE).is_err() && decode(Path::new("/dev/zero"), MAX_SIDE).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn through_the_thread() {
        let pictures = Pictures::new().unwrap();
        pictures.read("/no/such.png", (3, 4));
        bwos::wait(&[pictures.wait()], None).unwrap();
        let news = pictures.next();
        assert!(matches!(news, Some(News::Picture { path, size: (3, 4), image: None }) if path == "/no/such.png"));
        assert!(pictures.next().is_none());
    }

    #[test]
    fn the_best_of_several() {
        let dir = std::env::temp_dir().join(format!("bw-best-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |(w, h): (u32, u32)| {
            let path = dir.join(format!("{w}x{h}.png"));
            RgbaImage::new(w, h).save(&path).unwrap();
            path.to_str().unwrap().to_string()
        };
        let mut all: Vec<_> = [(160, 90), (320, 180), (640, 360), (90, 160), (210, 90)].map(make).into();
        all.push("/no/such.png".into());
        for (wanted, name) in [
            ((160, 90), "160x90"),
            ((200, 112), "320x180"),
            // None is large enough.
            ((1920, 1080), "640x360"),
            ((1080, 1920), "90x160"),
            ((3440, 1440), "210x90"),
        ] {
            let found = best(all.clone(), wanted).unwrap();
            assert!(found.ends_with(&format!("/{name}.png")), "{wanted:?}: {found}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

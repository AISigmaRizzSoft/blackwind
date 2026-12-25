// SPDX-License-Identifier: MIT
//! Finds pictures and reads them, on a thread of its own: a photo can take a
//! large part of a second.
use bwos::{Pipe, Wait};
use image::imageops::{crop_imm, resize, thumbnail, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};
use interface::News;
use knight::Image;
use std::io::{BufReader, Error, Result};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

/// How the names of files end that we can read.
pub const TYPES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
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
    let mut last: Option<(String, Option<RgbaImage>)> = None;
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
            Job::Find => Done::Found(find(bwos::picture_folders())),
            Job::Read(path, size) => {
                if last.as_ref().is_none_or(|l| l.0 != path) {
                    // Not two at once.
                    drop(last.take());
                    // Files can be anything, and a decoder may have mistakes.
                    let image = std::panic::catch_unwind(|| decode(Path::new(&path)));
                    let image = image.unwrap_or_else(|_| Err(Error::other("it broke the decoder")));
                    let image = image.inspect_err(|e| eprintln!("{path}: {e}")).ok();
                    last = Some((path.clone(), image));
                }
                let image = last.as_ref().and_then(|l| l.1.as_ref());
                Done::Read(path, size, image.map(|i| cover(i, size)))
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

/// Read a file, the way up that the camera was held. Colors come premultiplied.
fn decode(path: &Path) -> Result<RgbaImage> {
    // Anything but a file could keep us waiting forever.
    let about = std::fs::metadata(path)?;
    if !about.is_file() || about.len() > MAX_BYTES {
        return Err(Error::other("not a file, or too large"));
    }
    let mut reader = ImageReader::new(BufReader::new(std::fs::File::open(path)?)).with_guessed_format()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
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
    Ok(image)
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
        assert_eq!(decode(&file).unwrap().get_pixel(3, 3).0, [100, 50, 0, 128]);
        for n in 0..good.len() - 12 {
            std::fs::write(&file, &good[..n]).unwrap();
            assert!(decode(&file).is_err(), "{n}");
        }
        // 60000 pixels wide.
        let mut wide = good.clone();
        wide[16..20].copy_from_slice(&60000u32.to_be_bytes());
        std::fs::write(&file, &wide).unwrap();
        assert!(decode(&file).is_err());
        assert!(decode(&dir).is_err() && decode(Path::new("/dev/zero")).is_err());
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
}

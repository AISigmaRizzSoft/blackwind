// SPDX-License-Identifier: MIT
//! Copies a theme out of a folder or an archive into an empty folder. Only regular files and folders get there, and
//! only so many.
use crate::bad;
use crate::manifest::{inside, FILE};
use flate2::read::MultiGzDecoder;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufReader, Read, Result, Seek};
use std::path::{Path, PathBuf};
use tar::EntryType;
use zip::{CompressionMethod, ZipArchive};

pub const MAX_BYTES: u64 = 1 << 30;
pub const MAX_FILES: usize = 10_000;
/// Headers of a TAR file take some room too.
const MAX_TAR: u64 = MAX_BYTES + MAX_FILES as u64 * 4096;

struct Target<'a> {
    folder: &'a Path,
    made: BTreeSet<PathBuf>,
    left: u64,
}

impl Target<'_> {
    fn count(&self) -> Result<()> {
        match self.made.len() < MAX_FILES {
            true => Ok(()),
            false => Err(bad("it has more than 10 000 files")),
        }
    }

    fn folder(&mut self, path: &Path) -> Result<()> {
        // An archive may have files without mentioning their folder.
        let parents: Vec<&Path> = path.ancestors().filter(|p| !p.as_os_str().is_empty()).collect();
        for p in parents.into_iter().rev() {
            if !self.made.contains(p) {
                self.count()?;
                std::fs::create_dir(self.folder.join(p))?;
                self.made.insert(p.into());
            }
        }
        Ok(())
    }

    fn file(&mut self, path: &Path, from: impl Read) -> Result<()> {
        self.folder(path.parent().unwrap_or(Path::new("")))?;
        self.count()?;
        if !self.made.insert(path.into()) {
            return Err(bad(format!("it has {} twice", path.display())));
        }
        let mut to = File::create_new(self.folder.join(path))?;
        // What an archive says about sizes may be wrong.
        let size = std::io::copy(&mut from.take(self.left + 1), &mut to)?;
        self.left = self.left.checked_sub(size).ok_or_else(|| bad("it is larger than 1 GiB"))?;
        Ok(())
    }
}

/// Returns the theme's folder, which is `to` or in it.
pub fn unpack(from: &Path, to: &Path) -> Result<PathBuf> {
    let mut target = Target { folder: to, made: BTreeSet::new(), left: MAX_BYTES };
    // Opening a pipe would wait forever.
    let about = std::fs::metadata(from)?;
    if about.is_dir() {
        // The same limits count, so that a wrong folder isn't copied whole.
        if !from.join(FILE).is_file() {
            return Err(bad(format!("there is no {FILE} in this folder, so it isn't a theme")));
        }
        copy(from, Path::new(""), &mut target)?;
        return Ok(to.into());
    }
    if !about.is_file() {
        return Err(bad("this is neither a file nor a folder"));
    }
    let mut file = File::open(from)?;
    let mut start = vec![];
    file.by_ref().take(512).read_to_end(&mut start)?;
    file.rewind()?;
    let file = BufReader::new(file);
    match start.as_slice() {
        [b'P', b'K', 3, 4, ..] | [b'P', b'K', 5, 6, ..] => from_zip(file, &mut target)?,
        [0x1f, 0x8b, ..] => from_tar(MultiGzDecoder::new(file), &mut target)?,
        s if s.get(257..262) == Some(b"ustar") => from_tar(file, &mut target)?,
        _ => return Err(bad("it isn't a ZIP or TAR file")),
    }
    if to.join(FILE).symlink_metadata().is_ok() {
        return Ok(to.into());
    }
    // Many archives have one folder with everything in it.
    let mut top = std::fs::read_dir(to)?;
    match (top.next().transpose()?, top.next()) {
        (Some(only), None) if only.file_type()?.is_dir() => Ok(only.path()),
        _ => Ok(to.into()),
    }
}

fn copy(from: &Path, at: &Path, target: &mut Target) -> Result<()> {
    for entry in std::fs::read_dir(from.join(at))? {
        let entry = entry?;
        let path = at.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            target.folder(&path)?;
            copy(from, &path, target)?;
        } else if kind.is_file() {
            target.file(&path, File::open(entry.path())?)?;
        } else {
            return Err(irregular(&path));
        }
    }
    Ok(())
}

fn irregular(path: &Path) -> std::io::Error {
    bad(format!("{} is neither a regular file nor a folder", path.display()))
}

/// Where something in an archive goes. None for the top itself.
fn place(name: &str) -> Result<Option<PathBuf>> {
    let path = inside(name).ok_or_else(|| bad(format!("{name:?} leads out of the theme")))?;
    Ok(Some(path).filter(|p| !p.as_os_str().is_empty()))
}

fn from_zip(file: impl Read + Seek, target: &mut Target) -> Result<()> {
    let wrong = |e: zip::result::ZipError| bad(format!("the ZIP file can't be read: {e}"));
    let mut zip = ZipArchive::new(file).map_err(wrong)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(wrong)?;
        let name = entry.name().map_err(wrong)?.into_owned();
        let Some(path) = place(&name)? else { continue };
        // The standard for containers has no others.
        if entry.encrypted() || ![CompressionMethod::Stored, CompressionMethod::Deflated].contains(&entry.compression())
        {
            return Err(bad(format!(
                "{} is encrypted, or compressed with something other than Deflate",
                path.display()
            )));
        }
        const KIND: u32 = 0o170000;
        const FILE: u32 = 0o100000;
        const FOLDER: u32 = 0o040000;
        if entry.unix_mode().is_some_and(|m| ![0, FILE, FOLDER].contains(&(m & KIND))) {
            return Err(irregular(&path));
        }
        match entry.is_dir() {
            true => target.folder(&path)?,
            false => target.file(&path, &mut entry)?,
        }
    }
    Ok(())
}

fn from_tar(file: impl Read, target: &mut Target) -> Result<()> {
    let wrong = |e: std::io::Error| bad(format!("the TAR file can't be read: {e}"));
    let mut tar = tar::Archive::new(file.take(MAX_TAR));
    for entry in tar.entries().map_err(wrong)? {
        let entry = entry.map_err(wrong)?;
        let kind = entry.header().entry_type();
        // Notes about the whole archive, such as git leaves there
        if kind == EntryType::XGlobalHeader {
            continue;
        }
        let name = entry.path_bytes().into_owned();
        let name = String::from_utf8(name).map_err(|_| bad("a name in it isn't UTF-8"))?;
        let Some(path) = place(&name)? else { continue };
        match kind {
            EntryType::Directory => target.folder(&path)?,
            EntryType::Regular => target.file(&path, entry)?,
            _ => return Err(irregular(&path)),
        }
    }
    Ok(())
}

// SPDX-License-Identifier: MIT
//! The same things as win32's clipboard and the rest of the desktop call and
//! write them.
use std::io::Cursor;

/// Win32's formats that we know, best first, with what others call them.
/// Predefined ones go by number.
const PAIRS: [(&str, &[&str]); 5] = [
    ("#13", &["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]),
    ("HTML Format", &["text/html"]),
    ("Rich Text Format", &["text/rtf", "application/rtf"]),
    ("PNG", &["image/png"]),
    ("#8", &["image/png", "image/bmp"]),
];

/// Pictures larger than this aren't converted.
const MAX_PIXELS: usize = 64 << 20;

/// What to offer to others when a program has copied something in these formats.
pub fn to_media(formats: &[String]) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    for (_, media) in PAIRS.iter().filter(|(ours, _)| formats.iter().any(|f| f == ours)) {
        all.extend(media.iter().map(|m| m.to_string()));
    }
    all.sort();
    all.dedup();
    all
}

/// The other way around.
pub fn to_win32(media: &[String]) -> Vec<String> {
    let known = |(_, theirs): &&(&str, &[&str])| theirs.iter().any(|t| media.iter().any(|m| m == t));
    PAIRS.iter().filter(known).map(|(ours, _)| ours.to_string()).collect()
}

/// Which of a program's formats to ask for when somebody wants this.
pub fn source_for(media: &str, formats: &[String]) -> Option<&'static str> {
    let fits = |(ours, theirs): &&(&'static str, &[&str])| theirs.contains(&media) && formats.iter().any(|f| f == ours);
    PAIRS.iter().find(fits).map(|p| p.0)
}

/// Which of the formats on offer to ask for when a program wants this.
pub fn media_for(format: &str, media: &[String]) -> Option<String> {
    let (_, theirs) = PAIRS.iter().find(|p| p.0 == format)?;
    theirs.iter().find(|t| media.iter().any(|m| m == *t)).map(|t| t.to_string())
}

/// Convert what a program has copied. None if it makes no sense.
pub fn from_win32(format: &str, media: &str, data: Vec<u8>) -> Option<Vec<u8>> {
    match format {
        "#13" => {
            let units = data.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|u| *u != 0);
            let text: String = char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect();
            Some(text.replace("\r\n", "\n").into_bytes())
        }
        "HTML Format" => Some(html_part(&data)?.to_vec()),
        "Rich Text Format" => Some(data.split(|b| *b == 0).next()?.to_vec()),
        "#8" if media == "image/bmp" => dib_to_bmp(&data),
        "#8" => dib_to_png(&data),
        _ => Some(data),
    }
}

pub fn into_win32(format: &str, media: &str, data: Vec<u8>) -> Option<Vec<u8>> {
    match format {
        "#13" => {
            let text = String::from_utf8_lossy(&data).replace("\r\n", "\n").replace('\n', "\r\n");
            Some(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
        }
        "HTML Format" => Some(wrap_html(&String::from_utf8_lossy(&data)).into_bytes()),
        "Rich Text Format" => Some(data.into_iter().chain([0]).collect()),
        "#8" if media == "image/bmp" => data.get(14..).filter(|d| d.len() >= 40).map(<[u8]>::to_vec),
        "#8" => png_to_dib(&data),
        _ => Some(data),
    }
}

/// HTML on win32's clipboard begins with lines that say where parts of it are,
/// counted in bytes.
fn html_part(data: &[u8]) -> Option<&[u8]> {
    let number = |name: &str| {
        let head = String::from_utf8_lossy(&data[..data.len().min(500)]).into_owned();
        let at = head.find(name)? + name.len();
        head[at..].split(['\r', '\n']).next()?.trim().parse::<usize>().ok()
    };
    let (start, end) = (number("StartHTML:"), number("EndHTML:"));
    let (start, end) = match (start, end) {
        (Some(s), Some(e)) => (s, e),
        _ => (number("StartFragment:")?, number("EndFragment:")?),
    };
    data.get(start..end.min(data.len()))
}

fn wrap_html(html: &str) -> String {
    let (before, after) = ("<!--StartFragment-->", "<!--EndFragment-->");
    // What is copied can be a page or just a part of one.
    let body = match html.contains(before) && html.contains(after) {
        true => html.to_string(),
        false => format!("<html><body>{before}{html}{after}</body></html>"),
    };
    let head = |a: usize, b: usize, c: usize, d: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n"
        )
    };
    let n = head(0, 0, 0, 0).len();
    let at = |mark: &str| body.find(mark).unwrap_or(0);
    head(n, n + body.len(), n + at(before) + before.len(), n + at(after)) + &body
}

struct Dib<'a> {
    width: usize,
    height: usize,
    bits: usize,
    from_top: bool,
    /// Where red, green and blue are in a pixel.
    masks: [u32; 3],
    colors: &'a [u8],
    rows: &'a [u8],
}

fn read_dib(data: &[u8]) -> Option<Dib<'_>> {
    let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let (head, width, height) = (word(0)? as usize, word(4)? as i32, word(8)? as i32);
    let (bits, kind, used) = ((word(12)? >> 16) as usize, word(16)?, word(32)? as usize);
    if !(40..=200).contains(&head) || width <= 0 || height == 0 || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let (width, from_top, height) = (width as usize, height < 0, height.unsigned_abs() as usize);
    let masks = match (kind, bits) {
        (0, 16) => [0x7c00, 0x3e0, 0x1f],
        (0, _) => [0xff0000, 0xff00, 0xff],
        (3, 16 | 32) => [word(40)?, word(44)?, word(48)?],
        // Compressed.
        _ => return None,
    };
    let after = head + if kind == 3 && head == 40 { 12 } else { 0 };
    let count = if bits <= 8 && used == 0 { 1 << bits } else { used.min(256) };
    let rows = data.get(after + count * 4..)?;
    if width.checked_mul(height)? > MAX_PIXELS || rows.len() < (width * bits).div_ceil(32) * 4 * height {
        return None;
    }
    Some(Dib { width, height, bits, from_top, masks, colors: &data[after..after + count * 4], rows })
}

fn dib_to_png(data: &[u8]) -> Option<Vec<u8>> {
    let d = read_dib(data)?;
    let stride = (d.width * d.bits).div_ceil(32) * 4;
    let mut rgb = Vec::with_capacity(d.width * d.height * 3);
    let part = |p: u32, mask: u32| {
        let most = mask.checked_shr(mask.trailing_zeros()).unwrap_or(0).max(1) as u64;
        ((p & mask).checked_shr(mask.trailing_zeros()).unwrap_or(0) as u64 * 255 / most) as u8
    };
    for y in 0..d.height {
        let row = &d.rows[if d.from_top { y } else { d.height - 1 - y } * stride..][..stride];
        for x in 0..d.width {
            if d.bits <= 8 {
                let shift = 8 - d.bits - x * d.bits % 8;
                let i = (row[x * d.bits / 8] >> shift) as usize & ((1 << d.bits) - 1);
                let c = d.colors.get(i * 4..i * 4 + 3).unwrap_or(&[0; 3]);
                rgb.extend([c[2], c[1], c[0]]);
            } else {
                let n = d.bits / 8;
                let p = row[x * n..][..n].iter().rev().fold(0, |a, b| a << 8 | *b as u32);
                rgb.extend(d.masks.map(|m| part(p, m)));
            }
        }
    }
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, d.width as u32, d.height as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().ok()?.write_image_data(&rgb).ok()?;
    Some(out)
}

fn dib_to_bmp(data: &[u8]) -> Option<Vec<u8>> {
    let d = read_dib(data)?;
    let mut out = b"BM".to_vec();
    out.extend((data.len() as u32 + 14).to_le_bytes());
    out.extend([0; 4]);
    out.extend((14 + data.len() as u32 - d.rows.len() as u32).to_le_bytes());
    out.extend(data);
    Some(out)
}

fn png_to_dib(data: &[u8]) -> Option<Vec<u8>> {
    let mut d = png::Decoder::new(Cursor::new(data));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = d.read_info().ok()?;
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    if w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    let n = info.color_type.samples();
    let mut out: Vec<u8> = vec![];
    for v in [40, w as u32, h as u32, 1 | 32 << 16, 0, (w * h * 4) as u32, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    for row in pixels[..info.buffer_size()].chunks_exact(w * n).rev() {
        for p in row.chunks_exact(n) {
            let (r, g, b) = if n < 3 { (p[0], p[0], p[0]) } else { (p[0], p[1], p[2]) };
            out.extend([b, g, r, if n % 2 == 0 { p[n - 1] } else { 255 }]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text() {
        let win = into_win32("#13", "text/plain", "é\nb\r\nc".into()).unwrap();
        assert_eq!(win.len(), 2 * "é..b..c0".chars().count());
        assert_eq!(from_win32("#13", "", win).unwrap(), "é\nb\nc".as_bytes());
        assert_eq!(from_win32("#13", "", vec![65]).unwrap(), b"");

        let html = into_win32("HTML Format", "text/html", "<b>é</b>".into()).unwrap();
        let text = String::from_utf8(html.clone()).unwrap();
        let start: usize = text.split("StartFragment:").nth(1).unwrap()[..10].parse().unwrap();
        assert_eq!(&text[start..start + 9], "<b>é</b>");
        assert!(from_win32("HTML Format", "", html).unwrap().starts_with(b"<html>"));
        assert_eq!(from_win32("HTML Format", "", b"StartHTML:9\nEndHTML:3".into()), None);
    }

    #[test]
    fn pictures() {
        // Two by two, upside down, 24 bits.
        let mut dib: Vec<u8> = vec![];
        [40u32, 2, 2, 1 | 24 << 16, 0, 0, 0, 0, 0, 0].iter().for_each(|w| dib.extend(w.to_le_bytes()));
        dib.extend([1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12, 0, 0]);
        let png = from_win32("#8", "image/png", dib.clone()).unwrap();
        let back = into_win32("#8", "image/png", png).unwrap();
        assert_eq!(back[40..], [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]);
        let bmp = from_win32("#8", "image/bmp", dib.clone()).unwrap();
        assert_eq!((bmp.len(), bmp[10], &bmp[..2]), (70, 54, &b"BM"[..]));
        assert_eq!(into_win32("#8", "image/bmp", bmp), Some(dib.clone()));
        // Cut off or with nonsense in it.
        for n in 0..dib.len() {
            assert!(dib_to_png(&dib[..n]).is_none());
        }
        for (i, v) in (0..40).flat_map(|i| [0, 1, 16, 32, 127, 255].map(|v| (i, v))) {
            let mut bad = dib.clone();
            bad[i] = v;
            let _ = (dib_to_png(&bad), dib_to_bmp(&bad));
        }
    }

    #[test]
    fn names() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(to_win32(&list(&["text/plain", "image/png", "x"])), ["#13", "PNG", "#8"]);
        assert!(to_media(&list(&["#13", "#99"])).contains(&"text/plain".to_string()));
        assert_eq!(source_for("image/png", &list(&["#8"])), Some("#8"));
        assert_eq!(media_for("#8", &list(&["image/bmp"])), Some("image/bmp".into()));
    }
}

// SPDX-License-Identifier: MIT
//! Small, dependency-free renderer for the screen shown when a session fails.

const BACK: u32 = 0xff10151d;
const PANEL: u32 = 0xff1a222d;
const RED: u32 = 0xfff06464;
const TEXT: u32 = 0xffe6edf3;
const MUTED: u32 = 0xffa8b3c2;

/// Render a readable failure screen as XRGB8888 pixels.
pub fn render(width: u32, height: u32, title: &str, detail: &str) -> Vec<u32> {
    let (w, h) = (width as usize, height as usize);
    let mut pixels = vec![BACK; w.saturating_mul(h)];
    if w < 1 || h < 1 {
        return pixels;
    }
    let margin = (w / 10).clamp(20, 96);
    let left = margin.min(w.saturating_sub(1));
    let top = (h / 5).min(h.saturating_sub(1));
    let right = w.saturating_sub(left).max(left + 1);
    let bottom = h.saturating_sub(top).max(top + 1);
    rect(&mut pixels, w, left, top, right - left, bottom - top, PANEL);
    rect(&mut pixels, w, left, top, 5, bottom - top, RED);

    let scale = ((w.saturating_sub(left * 2)) / 500).clamp(1, 3);
    let x = left + 28;
    let mut y = top + 28;
    text(&mut pixels, w, h, x, y, "BLACKWIND", scale, RED);
    y += 14 * scale;
    text(&mut pixels, w, h, x, y, title, scale, TEXT);
    y += 24 * scale;
    rect(&mut pixels, w, x, y, right.saturating_sub(x + 28), 1.max(scale / 2), 0xff394452);
    y += 18 * scale;

    let max_columns = right.saturating_sub(x + 28) / (6 * scale).max(1);
    for line in wrap(detail, max_columns.max(1)).iter().take(12) {
        text(&mut pixels, w, h, x, y, line, scale, MUTED);
        y += 10 * scale;
        if y >= bottom.saturating_sub(12) {
            break;
        }
    }
    pixels
}

fn rect(p: &mut [u32], stride: usize, x: usize, y: usize, w: usize, h: usize, color: u32) {
    let height = p.len() / stride.max(1);
    for yy in y.min(height)..y.saturating_add(h).min(height) {
        for xx in x.min(stride)..x.saturating_add(w).min(stride) {
            p[yy * stride + xx] = color;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn text(p: &mut [u32], stride: usize, height: usize, x: usize, y: usize, value: &str, scale: usize, color: u32) {
    let mut at = x;
    for ch in value.chars() {
        if ch == '\n' {
            continue;
        }
        let rows = glyph(ch.to_ascii_uppercase());
        for (dy, bits) in rows.iter().enumerate() {
            for dx in 0..5 {
                if bits & (1 << (4 - dx)) != 0 {
                    rect(p, stride, at + dx * scale, y + dy * scale, scale, scale, color);
                }
            }
        }
        at = at.saturating_add(6 * scale);
        if at >= stride || y + 7 * scale >= height {
            break;
        }
    }
}

fn wrap(s: &str, columns: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    for word in s.split_whitespace() {
        if !line.is_empty() && line.chars().count() + word.chars().count() + 1 > columns {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        for ch in word.chars() {
            if line.chars().count() >= columns {
                lines.push(std::mem::take(&mut line));
            }
            line.push(ch);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 4, 4, 8],
        ':' => [0, 4, 4, 0, 4, 4, 0],
        ';' => [0, 4, 4, 0, 4, 4, 8],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '\\' => [16, 8, 8, 4, 2, 2, 1],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '[' => [14, 8, 8, 8, 8, 8, 14],
        ']' => [14, 2, 2, 2, 2, 2, 14],
        '!' => [4, 4, 4, 4, 4, 0, 4],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        '=' => [0, 31, 0, 31, 0, 0, 0],
        _ => [0; 7],
    }
}

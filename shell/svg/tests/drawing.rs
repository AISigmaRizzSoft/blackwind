// SPDX-License-Identifier: MIT
//! Pictures that are fine, and those that aren't.
use std::io::Write;
use std::process::{Command, Stdio};

fn draw(size: [&str; 2], inside: &str) -> Option<Vec<u8>> {
    draw_with(size, inside, None)
}

fn draw_with(size: [&str; 2], inside: &str, fonts: Option<&str>) -> Option<Vec<u8>> {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bw-svg"));
    // As libbw_app.so does it
    c.env_clear().envs(fonts.map(|f| ("KNIGHT_FONTS", f)));
    let mut c = c.args(size).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    // It may end before it has read everything.
    let _ = c.stdin.take().unwrap().write_all(inside.as_bytes());
    let made = c.wait_with_output().unwrap();
    made.status.success().then_some(made.stdout)
}

fn svg(inside: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10">{inside}</svg>"#
    )
}

#[test]
fn draws_the_middle() {
    let halves = svg(
        r##"<rect width="10" height="10" fill="#f00"/><rect x="10" width="10" height="10" fill="#00f" opacity="0.5"/>"##,
    );
    let made = draw(["4", "4"], &halves).unwrap();
    assert_eq!(made[..8], [20, 0, 0, 0, 10, 0, 0, 0]);
    assert_eq!(made.len(), 8 + 4 * 4 * 4);
    assert_eq!(made[8..12], [255, 0, 0, 255]);
    // Premultiplied
    let last = &made[made.len() - 4..];
    assert!(last[0] == 0 && last[2] == last[3] && (127..=128).contains(&last[3]), "{last:?}");
    assert_eq!(draw(["0", "0"], &halves).unwrap().len(), 8);
    // Its own size doesn't matter.
    let huge = halves.replace(r#"width="20" height="10""#, r#"width="200000" height="100000" viewBox="0 0 20 10""#);
    assert_eq!(draw(["4", "4"], &huge).unwrap()[8..], made[8..]);
}

#[test]
fn nothing_from_outside() {
    // They are left out.
    let png = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testing/pictures/Night.png");
    assert!(std::path::Path::new(png).is_file());
    for href in [png.to_string(), format!("file://{png}"), "http://127.0.0.1/a.png".into()] {
        let made = draw(["2", "2"], &svg(&format!(r#"<image xlink:href="{href}" width="20" height="10"/>"#))).unwrap();
        assert!(made[8..].iter().all(|b| *b == 0), "{href}");
    }
}

#[test]
fn text() {
    let drawn = |inside: &str, fonts: Option<&str>| {
        let made = draw_with(["80", "40"], &svg(inside), fonts).unwrap();
        made[8..].chunks(4).filter(|p| p[3] > 128).count()
    };
    let ours = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testing/fonts");
    for family in ["DejaVu Sans", "serif", "sans-serif", "monospace", "cursive", "No Such Font"] {
        let text = format!(r#"<text y="9" font-size="10" font-family="{family}">Hi</text>"#);
        assert!(drawn(&text, Some(ours)) > 50, "{family}");
        assert_eq!(drawn(&text, Some("/none")), 0);
    }
    // From another font than the rest
    let kana = r#"<text y="9" font-size="10" font-family="DejaVu Sans">か</text>"#;
    assert!(drawn(kana, Some(ours)) > 50);
    // Fonts that aren't installed are none.
    let own = format!(
        r#"<style>@font-face {{ font-family: Own; src: url("file://{ours}/DejaVuSans.ttf") }}</style>
        <text y="9" font-family="Own">Hi</text>"#
    );
    assert_eq!(drawn(&own, Some("/none")), 0);
    // It works with those of this system, whatever they are.
    drawn(kana, None);
}

#[test]
fn hostile() {
    let entities = r#"<!DOCTYPE svg [<!ENTITY a "b">]>"#.to_string() + &svg("&a;");
    assert_eq!(draw(["2", "2"], &entities), None);
    // Each level doubles what there is to draw.
    let mut bomb = r#"<defs><rect id="a0" width="9" height="9"/>"#.to_string();
    for i in 1..60 {
        let before = i - 1;
        bomb += &format!(r##"<g id="a{i}"><use xlink:href="#a{before}"/><use xlink:href="#a{before}"/></g>"##);
    }
    assert_eq!(draw(["2", "2"], &svg(&(bomb + r##"</defs><use xlink:href="#a59"/>"##))), None);
    assert_eq!(draw(["2", "2"], &svg(&"<g>".repeat(200_000))), None);
    assert_eq!(draw(["2", "2"], "hello"), None);
    assert_eq!(draw(["4000000000", "4000000000"], &svg("")), None);
}

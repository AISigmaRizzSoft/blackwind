// SPDX-License-Identifier: MIT
//! Pictures that are fine, and those that aren't.
use std::io::Write;
use std::process::{Command, Stdio};

fn draw(size: [&str; 2], inside: &str) -> Option<Vec<u8>> {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bw-svg"));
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

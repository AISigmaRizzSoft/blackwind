// SPDX-License-Identifier: MIT
//! Colors that apps ask for by name.

pub fn pixel([r, g, b]: [u16; 3]) -> u32 {
    let c = |v: u16| (v >> 8) as u32;
    c(r) << 16 | c(g) << 8 | c(b)
}

const NAMES: &str = "black 000000 white ffffff red ff0000 green 00ff00 blue 0000ff yellow ffff00 cyan 00ffff \
magenta ff00ff gray bebebe grey bebebe lightgray d3d3d3 lightgrey d3d3d3 darkgray a9a9a9 darkgrey a9a9a9 \
dimgray 696969 dimgrey 696969 slategray 708090 slategrey 708090 lightslategray 778899 darkslategray 2f4f4f \
maroon b03060 purple a020f0 orange ffa500 darkorange ff8c00 orangered ff4500 brown a52a2a pink ffc0cb \
lightpink ffb6c1 hotpink ff69b4 deeppink ff1493 violet ee82ee orchid da70d6 plum dda0dd navy 000080 \
navyblue 000080 midnightblue 191970 royalblue 4169e1 steelblue 4682b4 skyblue 87ceeb lightskyblue 87cefa \
deepskyblue 00bfff dodgerblue 1e90ff cornflowerblue 6495ed lightblue add8e6 powderblue b0e0e6 \
lightsteelblue b0c4de slateblue 6a5acd darkblue 00008b mediumblue 0000cd turquoise 40e0d0 aquamarine 7fffd4 \
darkcyan 008b8b lightcyan e0ffff cadetblue 5f9ea0 darkgreen 006400 forestgreen 228b22 seagreen 2e8b57 \
limegreen 32cd32 lawngreen 7cfc00 springgreen 00ff7f palegreen 98fb98 lightgreen 90ee90 olivedrab 6b8e23 \
darkolivegreen 556b2f yellowgreen 9acd32 greenyellow adff2f khaki f0e68c darkkhaki bdb76b gold ffd700 \
goldenrod daa520 darkgoldenrod b8860b lightyellow ffffe0 lemonchiffon fffacd beige f5f5dc wheat f5deb3 \
tan d2b48c chocolate d2691e sienna a0522d saddlebrown 8b4513 peru cd853f sandybrown f4a460 salmon fa8072 \
coral ff7f50 tomato ff6347 firebrick b22222 darkred 8b0000 indianred cd5c5c darkmagenta 8b008b indigo 4b0082 \
lavender e6e6fa mistyrose ffe4e1 linen faf0e6 ivory fffff0 snow fffafa whitesmoke f5f5f5 gainsboro dcdcdc \
aliceblue f0f8ff azure f0ffff honeydew f0fff0 mintcream f5fffa seashell fff5ee cornsilk fff8dc bisque ffe4c4 \
moccasin ffe4b5 antiquewhite faebd7 oldlace fdf5e6 floralwhite fffaf0 ghostwhite f8f8ff";

/// Red, green and blue, up to 65535.
pub fn named(name: &[u8]) -> Option<[u16; 3]> {
    let name = std::str::from_utf8(name).ok()?.to_ascii_lowercase().replace(' ', "");
    let find = |n: &str| {
        let words: Vec<&str> = NAMES.split(' ').collect();
        let hex = words.as_chunks::<2>().0.iter().find(|p| p[0] == n)?[1];
        let v = u32::from_str_radix(hex, 16).ok()?;
        Some([16, 8, 0].map(|s| (v >> s & 255) as u16))
    };
    let wide = |c: [u16; 3]| Some(c.map(|v| v * 0x101));
    if let Some(c) = find(&name) {
        return wide(c);
    }
    // Shades are numbered: 0 to 100 for gray, 1 to 4 for others.
    let digits = name.find(|c: char| c.is_ascii_digit())?;
    let (base, shade) = (&name[..digits], name[digits..].parse::<usize>().ok()?);
    if base == "gray" || base == "grey" {
        return if shade <= 100 { wide([(shade as f64 * 2.55 + 0.5) as u16; 3]) } else { None };
    }
    let part = [1.0, 0.932, 0.804, 0.548].get(shade.checked_sub(1)?)?;
    wide(find(base)?.map(|v| (v as f32 * part + 0.5) as u16))
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        let hex = |n: &str| super::named(n.as_bytes()).map(super::pixel);
        assert_eq!((hex("Red3"), hex("gray90"), hex("Light Gray")), (Some(0xcd0000), Some(0xe5e5e5), Some(0xd3d3d3)));
        assert_eq!((hex("blue2"), hex("no such"), hex("red5"), hex("gray101")), (Some(0x0000ee), None, None, None));
    }
}

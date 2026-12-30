// SPDX-License-Identifier: MIT
//! What CSS declarations mean, and which ones win.
use crate::css::{self, split, trim, Declaration, Element, Problem, Sheet, Token};
pub use knight::Origin;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// Red, green, blue and alpha from 0 to 1. Not premultiplied.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Color(pub [f32; 4]);

impl Color {
    pub const TRANSPARENT: Color = Color([0.0; 4]);

    pub fn rgb8(r: u8, g: u8, b: u8) -> Color {
        Color([r, g, b, 255].map(|c| c as f32 / 255.0))
    }

    pub fn is_visible(self) -> bool {
        self.0[3] > 0.0
    }

    pub fn fade(self, by: f32) -> Color {
        let [r, g, b, a] = self.0;
        Color([r, g, b, (a * by).clamp(0.0, 1.0)])
    }

    fn mix(self, other: Color, amount: f32) -> Color {
        Color(std::array::from_fn(|i| (self.0[i] * (1.0 - amount) + other.0[i] * amount).clamp(0.0, 1.0)))
    }

    fn hex(s: &str) -> Option<Color> {
        if !s.is_ascii() {
            return None;
        }
        let one = |i: usize| u8::from_str_radix(&s[i..=i], 16).ok().map(|v| v * 17);
        let two = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        let c = match s.len() {
            3 => [one(0)?, one(1)?, one(2)?, 255],
            4 => [one(0)?, one(1)?, one(2)?, one(3)?],
            6 => [two(0)?, two(2)?, two(4)?, 255],
            8 => [two(0)?, two(2)?, two(4)?, two(6)?],
            _ => return None,
        };
        Some(Color(c.map(|c| c as f32 / 255.0)))
    }

    fn named(name: &str) -> Option<Color> {
        Color::hex(match name {
            "transparent" => "0000",
            "black" => "000",
            "white" => "fff",
            "red" => "f00",
            "green" => "008000",
            "blue" => "00f",
            "yellow" => "ff0",
            "orange" => "ffa500",
            "purple" => "800080",
            "gray" | "grey" => "808080",
            "silver" => "c0c0c0",
            _ => return None,
        })
    }
}

/// Top, right, bottom and left.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Sides<T>(pub [T; 4]);

impl Sides<f32> {
    pub fn width(&self) -> f32 {
        self.0[1] + self.0[3]
    }
    pub fn height(&self) -> f32 {
        self.0[0] + self.0[2]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// In degrees. 0 goes up, 90 goes right.
    pub angle: f32,
    pub stops: Vec<(Extent, Color)>,
}

/// How far, of something whose length isn't known yet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Extent {
    #[default]
    Auto,
    Px(f32),
    /// From 0 to 1.
    Part(f32),
}

impl Extent {
    pub(crate) fn of(self, all: f32) -> Option<f32> {
        match self {
            Extent::Auto => None,
            Extent::Px(v) => Some(v),
            Extent::Part(p) => Some(p * all),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Gradient(Gradient),
    /// The app has to know what is there.
    Url(Rc<str>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PictureSize {
    Cover,
    Contain,
    Sides(Extent, Extent),
}

/// Pictures behind a node, the first one on top. The other lists start over when they end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Backdrop {
    pub pictures: Vec<Picture>,
    pub sizes: Vec<PictureSize>,
    pub places: Vec<(Extent, Extent)>,
    /// Across and down.
    pub repeats: Vec<(bool, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

/// The line height that a font asks for itself.
pub const NORMAL: f32 = 0.0;

/// Everything about how a node looks. Lengths are in pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    // Inherited:
    pub color: Color,
    pub caret_color: Option<Color>,
    pub font_family: Rc<Vec<String>>,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    /// Times the font size, or [`NORMAL`].
    pub line_height: f32,
    /// For toolkits that draw icons themselves, or 0 if nobody said.
    pub icon_size: f32,
    /// Whether icons should be the ones in one color, if somebody said.
    pub icon_symbolic: Option<bool>,
    /// Custom properties, with nothing in them resolved yet.
    pub(crate) variables: Rc<BTreeMap<String, Vec<Token>>>,

    // Not inherited:
    pub background: Color,
    pub backdrop: Rc<Backdrop>,
    pub margin: Sides<f32>,
    pub padding: Sides<f32>,
    pub border: Sides<f32>,
    pub border_color: Sides<Option<Color>>,
    pub radius: Sides<f32>,
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    /// Between the widgets in one, across and down. For toolkits as well.
    pub gap: [f32; 2],
    pub shadows: Rc<Vec<Shadow>>,
    pub outline: f32,
    pub outline_offset: f32,
    pub outline_color: Option<Color>,
    pub opacity: f32,
    /// Images are drawn in this color, where they aren't see-through.
    pub image_color: Option<Color>,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            color: Color::rgb8(0, 0, 0),
            caret_color: None,
            font_family: Rc::new(vec!["sans-serif".into()]),
            font_size: 15.0,
            font_weight: 400,
            italic: false,
            line_height: 1.3,
            icon_size: 0.0,
            icon_symbolic: None,
            variables: Rc::default(),
            background: Color::TRANSPARENT,
            backdrop: Rc::default(),
            margin: Sides::default(),
            padding: Sides::default(),
            border: Sides::default(),
            border_color: Sides::default(),
            radius: Sides::default(),
            min_width: 0.0,
            max_width: f32::INFINITY,
            min_height: 0.0,
            gap: [0.0; 2],
            shadows: Rc::default(),
            outline: 0.0,
            outline_offset: 0.0,
            outline_color: None,
            opacity: 1.0,
            image_color: None,
        }
    }
}

impl Style {
    pub(crate) fn font(&self) -> bwtext::Font {
        bwtext::Font {
            family: self.font_family.to_vec(),
            size: self.font_size,
            weight: self.font_weight,
            italic: self.italic,
            line_height: (self.line_height != NORMAL).then_some(self.line_height),
        }
    }

    /// The style of a child nothing is said about.
    fn inherit(&self) -> Style {
        Style {
            color: self.color,
            caret_color: self.caret_color,
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            font_weight: self.font_weight,
            italic: self.italic,
            line_height: self.line_height,
            variables: self.variables.clone(),
            icon_size: self.icon_size,
            icon_symbolic: self.icon_symbolic,
            ..Style::default()
        }
    }

    /// Space between the outer edge and the content.
    pub fn inset(&self) -> Sides<f32> {
        Sides(std::array::from_fn(|i| self.margin.0[i] + self.border.0[i] + self.padding.0[i]))
    }
}

/// How far `var()` and `@name` may lead to each other, and how long a value may
/// get. Stops loops and values that double at each step.
const MAX_LOOKUPS: usize = 32;
const MAX_TOKENS: usize = 4096;

struct Values<'a> {
    style: &'a Style,
    parent: &'a Style,
    colors: &'a HashMap<String, Vec<Token>>,
    root_font: f32,
}

impl Values<'_> {
    /// Replace `var(--x, fallback)`.
    fn resolve(&self, tokens: &[Token], depth: usize, out: &mut Vec<Token>) -> Option<()> {
        if depth > MAX_LOOKUPS {
            return None;
        }
        for t in tokens {
            match t {
                Token::Function(name, arguments) if name == "var" => {
                    let mut parts = arguments.splitn(2, |t| *t == Token::Char(','));
                    let [Token::Ident(name)] = trim(parts.next()?) else { return None };
                    let value = self.style.variables.get(name).map(|v| &v[..]).or(parts.next())?;
                    self.resolve(trim(value), depth + 1, out)?;
                }
                Token::Function(name, arguments) => {
                    let mut inner = vec![];
                    self.resolve(arguments, depth + 1, &mut inner)?;
                    out.push(Token::Function(name.clone(), inner));
                }
                t => out.push(t.clone()),
            }
            if out.len() > MAX_TOKENS {
                return None;
            }
        }
        Some(())
    }

    fn length(&self, t: &Token) -> Option<f32> {
        if matches!(t, Token::Function(name, _) if name == "calc") {
            return self.calc(std::slice::from_ref(t)).and_then(|(n, length)| (length || n == 0.0).then_some(n));
        }
        let Token::Number(n, unit) = t else { return None };
        Some(match unit.as_str() {
            "px" => *n,
            "" if *n == 0.0 => 0.0,
            "pt" => n * 96.0 / 72.0,
            "em" => n * self.style.font_size,
            "rem" => n * self.root_font,
            _ => return None,
        })
    }

    /// Sums and products, and if it's a length. Parentheses can't be nested
    /// deeper than the tokens are.
    fn calc(&self, tokens: &[Token]) -> Option<(f32, bool)> {
        type Value = Option<(f32, bool)>;
        let (mut sum, mut product): (Value, Value) = (None, None);
        let (mut sign, mut by) = (1.0, None);
        let add = |sum: Option<(f32, bool)>, sign: f32, (n, l): (f32, bool)| match sum {
            None => Some((sign * n, l)),
            Some((m, k)) => (k == l).then_some((m + sign * n, l)),
        };
        for t in tokens {
            match t {
                Token::Space => {}
                Token::Char('+' | '-') | Token::Ident(_)
                    if matches!(t, Token::Char(_)) || *t == Token::Ident("-".into()) =>
                {
                    sum = Some(add(sum, sign, product.take().filter(|_| by.is_none())?)?);
                    sign = if *t == Token::Char('+') { 1.0 } else { -1.0 };
                }
                Token::Char(c @ ('*' | '/')) if by.is_none() && product.is_some() => by = Some(*c),
                t => {
                    let (n, l) = match t {
                        Token::Number(n, unit) if unit.is_empty() => (*n, false),
                        Token::Function(name, inner) if name.is_empty() || name == "calc" => self.calc(inner)?,
                        t => (self.length(t)?, true),
                    };
                    product = Some(match (product, by.take()) {
                        (None, None) => (n, l),
                        (Some((m, k)), Some('*')) if !(k && l) => (m * n, k || l),
                        (Some((m, k)), Some('/')) if !l && n != 0.0 => (m / n, k),
                        _ => return None,
                    });
                }
            }
        }
        add(sum, sign, product.filter(|_| by.is_none())?).filter(|(n, _)| n.is_finite())
    }

    fn positive(&self, t: &Token) -> Option<f32> {
        self.length(t).filter(|l| *l >= 0.0)
    }

    fn color(&self, t: &[Token], depth: usize) -> Option<Color> {
        if depth > MAX_LOOKUPS {
            return None;
        }
        match t {
            [Token::Hash(h)] => Color::hex(h),
            [Token::Ident(n)] if n.eq_ignore_ascii_case("currentcolor") => Some(self.style.color),
            [Token::Ident(n)] => Color::named(&n.to_ascii_lowercase()),
            [Token::At(n)] => self.color(trim(self.colors.get(n)?), depth + 1),
            [Token::Function(name, arguments)] => {
                let color = |t| self.color(t, depth + 1);
                let number = |t: &[Token]| match t {
                    [Token::Number(n, u)] if u.is_empty() => Some(*n),
                    [Token::Number(n, u)] if u == "%" => Some(n / 100.0),
                    _ => None,
                };
                // Both rgb(1, 2, 3) and rgb(1 2 3 / 50%).
                let mut parts: Vec<&[Token]> = split(arguments, ',').collect();
                if parts.len() == 1 && name.starts_with("rgb") {
                    let gap = |t: &Token| matches!(t, Token::Space | Token::Char('/'));
                    parts = arguments.split(gap).filter(|p| !p.is_empty()).collect();
                }
                match (name.as_str(), &parts[..]) {
                    ("rgb" | "rgba", [c, a]) => Some(color(c)?.fade(0.0).mix_alpha(number(a)?)),
                    ("rgb" | "rgba", [r, g, b, a @ ..]) if a.len() < 2 => {
                        let part = |t: &[Token]| match t {
                            [Token::Number(n, u)] if u.is_empty() => Some((n / 255.0).clamp(0.0, 1.0)),
                            _ => number(t).map(|n| n.clamp(0.0, 1.0)),
                        };
                        let a = a.first().map_or(Some(1.0), |a| number(a))?.clamp(0.0, 1.0);
                        Some(Color([part(r)?, part(g)?, part(b)?, a]))
                    }
                    ("alpha", [c, a]) => Some(color(c)?.fade(number(a)?)),
                    ("mix", [a, b, amount]) => Some(color(a)?.mix(color(b)?, number(amount)?.clamp(0.0, 1.0))),
                    ("shade", [c, by]) => Some(color(c)?.shade(number(by)?)),
                    ("lighter", [c]) => Some(color(c)?.shade(1.3)),
                    ("darker", [c]) => Some(color(c)?.shade(0.7)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// One to four values for the sides, or for the corners.
    fn sides<T: Copy>(&self, words: &[&[Token]], read: impl Fn(&[Token]) -> Option<T>) -> Option<Sides<T>> {
        let v: Vec<T> = words.iter().map(|w| read(w)).collect::<Option<_>>()?;
        Some(Sides(match v[..] {
            [a] => [a; 4],
            [a, b] => [a, b, a, b],
            [a, b, c] => [a, b, c, b],
            [a, b, c, d] => [a, b, c, d],
            _ => return None,
        }))
    }

    fn extent(&self, t: &Token) -> Option<Extent> {
        match t {
            Token::Number(n, u) if u == "%" => Some(Extent::Part(n / 100.0)),
            Token::Ident(w) if w == "auto" => Some(Extent::Auto),
            t => self.length(t).map(Extent::Px),
        }
    }

    fn picture(&self, t: &[Token]) -> Option<Picture> {
        match t {
            [Token::Function(f, a)] if f == "linear-gradient" => self.gradient(a).map(Picture::Gradient),
            [Token::Function(f, a)] if f == "url" => match trim(a) {
                [Token::Str(s)] => Some(Picture::Url(s.as_str().into())),
                _ => None,
            },
            _ => None,
        }
    }
    fn picture_size(&self, words: &[&[Token]]) -> Option<PictureSize> {
        let one = |w: &[Token]| if let [t] = w { self.extent(t) } else { None };
        match words {
            [[Token::Ident(w)]] if w == "cover" => Some(PictureSize::Cover),
            [[Token::Ident(w)]] if w == "contain" => Some(PictureSize::Contain),
            [w] => Some(PictureSize::Sides(one(w)?, Extent::Auto)),
            [w, h] => Some(PictureSize::Sides(one(w)?, one(h)?)),
            _ => None,
        }
    }
    fn picture_place(&self, words: &[&[Token]]) -> Option<(Extent, Extent)> {
        let (mut across, mut down, mut middle) = (None, None, false);
        for w in words {
            let [t] = w else { return None };
            match t {
                Token::Ident(w) => match w.as_str() {
                    "left" => across = Some(Extent::Part(0.0)),
                    "right" => across = Some(Extent::Part(1.0)),
                    "top" => down = Some(Extent::Part(0.0)),
                    "bottom" => down = Some(Extent::Part(1.0)),
                    "center" => middle = true,
                    _ => return None,
                },
                t if across.is_none() && !middle => across = self.extent(t),
                t => down = self.extent(t),
            }
        }
        (middle || across.is_some() || down.is_some()).then_some(())?;
        Some((across.unwrap_or(Extent::Part(0.5)), down.unwrap_or(Extent::Part(0.5))))
    }
    fn picture_repeat(&self, words: &[&[Token]]) -> Option<(bool, bool)> {
        let one = |w: &&[Token]| match w {
            [Token::Ident(w)] if w == "repeat" => Some((true, true)),
            [Token::Ident(w)] if w == "no-repeat" => Some((false, false)),
            [Token::Ident(w)] if w == "repeat-x" => Some((true, false)),
            [Token::Ident(w)] if w == "repeat-y" => Some((false, true)),
            _ => None,
        };
        match words {
            [w] => one(w),
            [a, b] => Some((one(a)?.0, one(b)?.1)),
            _ => None,
        }
    }

    /// `background` with everything in it.
    fn background(&self, value: &[Token]) -> Option<(Color, Backdrop)> {
        let (mut color, mut b) = (Color::TRANSPARENT, Backdrop::default());
        for layer in split(value, ',') {
            let (mut picture, mut repeat, mut after, mut place, mut size) = (None, None, false, vec![], vec![]);
            for w in words(layer) {
                match w {
                    [Token::Ident(n)] if n == "none" => {}
                    [Token::Char('/')] => after = true,
                    w if self.picture(w).is_some() => picture = self.picture(w),
                    w if self.picture_repeat(&[w]).is_some() => repeat = self.picture_repeat(&[w]),
                    w if after && self.picture_size(&[w]).is_some() => size.push(w),
                    w if self.picture_place(&[w]).is_some() => place.push(w),
                    w => color = self.color(w, 0)?,
                }
            }
            if let Some(p) = picture {
                b.pictures.push(p);
                b.repeats.push(repeat.unwrap_or((true, true)));
                b.places.push(self.picture_place(&place).unwrap_or((Extent::Part(0.0), Extent::Part(0.0))));
                b.sizes.push(self.picture_size(&size).unwrap_or(PictureSize::Sides(Extent::Auto, Extent::Auto)));
            }
        }
        Some((color, b))
    }

    fn gradient(&self, arguments: &[Token]) -> Option<Gradient> {
        let mut parts: Vec<&[Token]> = split(arguments, ',').collect();
        let angle = match parts.first()? {
            [Token::Number(a, u)] if u == "deg" => Some(*a),
            [Token::Ident(to), Token::Space, Token::Ident(a), Token::Space, Token::Ident(b)] if to == "to" => {
                // Not exactly to the corner if it isn't a square.
                Some(match (a.as_str(), b.as_str()) {
                    ("top", "right") | ("right", "top") => 45.0,
                    ("bottom", "right") | ("right", "bottom") => 135.0,
                    ("bottom", "left") | ("left", "bottom") => 225.0,
                    ("top", "left") | ("left", "top") => 315.0,
                    _ => return None,
                })
            }
            [Token::Ident(to), Token::Space, Token::Ident(side)] if to == "to" => Some(match side.as_str() {
                "top" => 0.0,
                "right" => 90.0,
                "bottom" => 180.0,
                "left" => 270.0,
                _ => return None,
            }),
            _ => None,
        };
        if angle.is_some() {
            parts.remove(0);
        }
        let stop = |p: &&[Token]| {
            let (color, at) = match p {
                [color @ .., Token::Space, at] if self.extent(at).is_some() => (color, self.extent(at)?),
                _ => (*p, Extent::Auto),
            };
            Some((at, self.color(trim(color), 0)?))
        };
        let stops: Vec<_> = parts.iter().map(stop).collect::<Option<_>>()?;
        (stops.len() > 1).then_some(())?;
        Some(Gradient { angle: angle.unwrap_or(180.0), stops })
    }

    fn shadow(&self, tokens: &[Token]) -> Option<Shadow> {
        let (mut lengths, mut color, mut inset) = (vec![], None, false);
        for w in words(tokens) {
            match w {
                [Token::Ident(i)] if i == "inset" => inset = true,
                [t] if self.length(t).is_some() => lengths.extend(self.length(t)),
                _ if color.is_none() => color = Some(self.color(w, 0)?),
                _ => return None,
            }
        }
        let (x, y) = (*lengths.first()?, *lengths.get(1)?);
        let blur = lengths.get(2).copied().unwrap_or(0.0).clamp(0.0, 200.0);
        let spread = lengths.get(3).copied().unwrap_or(0.0);
        (lengths.len() < 5).then(|| Shadow { inset, x, y, blur, spread, color: color.unwrap_or(self.style.color) })
    }

    /// Work out one declaration. None if it makes no sense.
    fn apply(&self, name: &str, value: &[Token], s: &mut Style) -> Option<()> {
        let words: Vec<&[Token]> = words(value).collect();
        let one = || if let [t] = value { Some(t) } else { None };
        if let [Token::Ident(word)] = value {
            if matches!(word.as_str(), "inherit" | "initial" | "unset") {
                let first = Style::default();
                let inherited = self.parent.inherit();
                let from = match word.as_str() {
                    "inherit" => self.parent,
                    "initial" => &first,
                    _ => &inherited,
                };
                return copy(name, from, s);
            }
        }
        let color = |t: &[Token]| self.color(t, 0);
        let width = |t: &[Token]| match t {
            [t] => self.positive(t),
            _ => None,
        };
        let side = |prefix: &str, suffix: &str| {
            let middle = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
            ["top", "right", "bottom", "left"].iter().position(|s| *s == middle)
        };
        match name {
            "color" => s.color = color(value)?,
            "caret-color" => s.caret_color = Some(color(value)?),
            "image-color" => s.image_color = Some(color(value)?),
            "opacity" => match one()? {
                Token::Number(n, u) if u.is_empty() => s.opacity = n.clamp(0.0, 1.0),
                _ => return None,
            },
            "font-size" => {
                s.font_size = match one()? {
                    Token::Number(n, u) if u == "%" => self.parent.font_size * n / 100.0,
                    Token::Number(n, u) if u == "em" => self.parent.font_size * n,
                    t => self.length(t)?,
                }
                .clamp(1.0, 500.0);
            }
            "font-weight" => {
                s.font_weight = match one()? {
                    Token::Ident(w) if w == "normal" => 400,
                    Token::Ident(w) if w == "bold" => 700,
                    Token::Ident(w) if w == "bolder" => match self.parent.font_weight {
                        ..350 => 400,
                        350..550 => 700,
                        _ => 900,
                    },
                    Token::Ident(w) if w == "lighter" => match self.parent.font_weight {
                        ..550 => 100,
                        550..750 => 400,
                        _ => 700,
                    },
                    Token::Number(n, u) if u.is_empty() && (1.0..=1000.0).contains(n) => *n as u16,
                    _ => return None,
                }
            }
            "font-style" => {
                s.italic = match one()? {
                    Token::Ident(w) if w == "normal" => false,
                    Token::Ident(w) if w == "italic" || w == "oblique" => true,
                    _ => return None,
                }
            }
            "font-family" => {
                let family = |t: &[Token]| match t {
                    [Token::Str(s)] => Some(s.clone()),
                    // A name can be several words without quotes.
                    _ => t
                        .iter()
                        .map(|t| match t {
                            Token::Ident(i) => Some(i.as_str()),
                            Token::Space => Some(" "),
                            _ => None,
                        })
                        .collect(),
                };
                s.font_family = Rc::new(split(value, ',').map(family).collect::<Option<_>>()?);
            }
            "line-height" => {
                s.line_height = match one()? {
                    Token::Ident(w) if w == "normal" => {
                        s.line_height = NORMAL;
                        return Some(());
                    }
                    Token::Number(n, u) if u.is_empty() => *n,
                    Token::Number(n, u) if u == "%" => n / 100.0,
                    t => self.length(t)? / self.style.font_size,
                }
                .clamp(0.5, 10.0);
            }
            "background-color" => s.background = color(value)?,
            "background" => {
                let (color, backdrop) = self.background(value)?;
                (s.background, s.backdrop) = (color, Rc::new(backdrop));
            }
            "background-image" => {
                let pictures = match value {
                    [Token::Ident(n)] if n == "none" => vec![],
                    _ => split(value, ',').map(|t| self.picture(trim(t))).collect::<Option<_>>()?,
                };
                if !(pictures.is_empty() && s.backdrop.pictures.is_empty()) {
                    Rc::make_mut(&mut s.backdrop).pictures = pictures;
                }
            }
            "background-size" => {
                let each = split(value, ',').map(|t| self.picture_size(&self::words(t).collect::<Vec<_>>()));
                Rc::make_mut(&mut s.backdrop).sizes = each.collect::<Option<_>>()?;
            }
            "background-position" => {
                let each = split(value, ',').map(|t| self.picture_place(&self::words(t).collect::<Vec<_>>()));
                Rc::make_mut(&mut s.backdrop).places = each.collect::<Option<_>>()?;
            }
            "background-repeat" => {
                let each = split(value, ',').map(|t| self.picture_repeat(&self::words(t).collect::<Vec<_>>()));
                Rc::make_mut(&mut s.backdrop).repeats = each.collect::<Option<_>>()?;
            }
            "margin" => s.margin = self.sides(&words, |t| if let [t] = t { self.length(t) } else { None })?,
            "padding" => s.padding = self.sides(&words, width)?,
            "border-width" => s.border = self.sides(&words, width)?,
            "border-color" => s.border_color = self.sides(&words, |t| color(t).map(Some))?,
            "border-radius" => s.radius = self.sides(&words, width)?,
            "border-top-left-radius" => s.radius.0[0] = width(value)?,
            "border-top-right-radius" => s.radius.0[1] = width(value)?,
            "border-bottom-right-radius" => s.radius.0[2] = width(value)?,
            "border-bottom-left-radius" => s.radius.0[3] = width(value)?,
            "min-width" => s.min_width = width(value)?,
            "max-width" => match value {
                [Token::Ident(n)] if n == "none" => s.max_width = f32::INFINITY,
                _ => s.max_width = width(value)?,
            },
            "min-height" => s.min_height = width(value)?,
            "icon-size" | "-gtk-icon-size" => s.icon_size = width(value)?,
            "-gtk-icon-style" => {
                s.icon_symbolic = match one()? {
                    Token::Ident(n) if n == "symbolic" => Some(true),
                    Token::Ident(n) if n == "regular" => Some(false),
                    Token::Ident(n) if n == "requested" => None,
                    _ => return None,
                }
            }
            // The first number of gap is for rows, the other way around than here.
            "border-spacing" | "gap" => {
                let v = words.iter().map(|w| width(w)).collect::<Option<Vec<_>>>()?;
                s.gap = match v[..] {
                    [both] => [both; 2],
                    [a, b] if name == "gap" => [b, a],
                    [a, b] => [a, b],
                    _ => return None,
                };
            }
            "border-style" | "outline-style" => {
                // Only solid lines exist, so this just turns them off.
                match one()? {
                    Token::Ident(w) if w == "solid" => {}
                    Token::Ident(w) if w == "none" && name == "border-style" => s.border = Sides::default(),
                    Token::Ident(w) if w == "none" => s.outline = 0.0,
                    _ => return None,
                }
            }
            "outline-width" => s.outline = width(value)?,
            "outline-offset" => s.outline_offset = self.length(one()?)?,
            "outline-color" => s.outline_color = Some(color(value)?),
            "border" | "outline" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
                let (mut wide, mut colored) = (None, None);
                for w in &words {
                    match w {
                        [Token::Ident(n)] if n == "none" => wide = Some(0.0),
                        [Token::Ident(n)] if n == "solid" => {}
                        [t] if self.positive(t).is_some() => wide = self.positive(t),
                        w => colored = Some(color(w)?),
                    }
                }
                let wide = wide.unwrap_or(1.0);
                match side("border-", "") {
                    Some(i) => (s.border.0[i], s.border_color.0[i]) = (wide, colored),
                    None if name == "border" => (s.border, s.border_color) = (Sides([wide; 4]), Sides([colored; 4])),
                    None => (s.outline, s.outline_color) = (wide, colored),
                }
            }
            "box-shadow" => {
                s.shadows = match value {
                    [Token::Ident(n)] if n == "none" => Rc::default(),
                    _ => Rc::new(split(value, ',').map(|t| self.shadow(t)).collect::<Option<_>>()?),
                }
            }
            _ => {
                if let Some(i) = side("margin-", "") {
                    s.margin.0[i] = self.length(one()?)?;
                } else if let Some(i) = side("padding-", "") {
                    s.padding.0[i] = width(value)?;
                } else if let Some(i) = side("border-", "-width") {
                    s.border.0[i] = width(value)?;
                } else {
                    let i = side("border-", "-color")?;
                    s.border_color.0[i] = Some(color(value)?);
                }
            }
        }
        Some(())
    }
}

impl Color {
    fn mix_alpha(self, a: f32) -> Color {
        let [r, g, b, _] = self.0;
        Color([r, g, b, a.clamp(0.0, 1.0)])
    }

    /// More or less light and colorful, as GTK does it.
    fn shade(self, by: f32) -> Color {
        let [r, g, b, a] = self.0;
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let (light, range) = ((most + least) / 2.0, most - least);
        let full = |l: f32| 1.0 - (2.0 * l - 1.0).abs();
        let saturation = if range > 0.0 { range / full(light) } else { 0.0 };
        let (light, saturation) = ((light * by).clamp(0.0, 1.0), (saturation * by).clamp(0.0, 1.0));
        let new = full(light) * saturation;
        // The hue stays, so each part keeps its place between the least and the most.
        let part = |c: f32| if range > 0.0 { (c - least) / range } else { 0.0 };
        Color([
            light - new / 2.0 + part(r) * new,
            light - new / 2.0 + part(g) * new,
            light - new / 2.0 + part(b) * new,
            a,
        ])
    }
}

/// Values separated by spaces.
fn words(t: &[Token]) -> impl Iterator<Item = &[Token]> {
    t.split(|t| *t == Token::Space).filter(|w| !w.is_empty())
}

/// For `inherit`, `initial` and `unset`.
fn copy(name: &str, from: &Style, to: &mut Style) -> Option<()> {
    match name {
        "color" => to.color = from.color,
        "caret-color" => to.caret_color = from.caret_color,
        "font-size" => to.font_size = from.font_size,
        "font-weight" => to.font_weight = from.font_weight,
        "font-style" => to.italic = from.italic,
        "font-family" => to.font_family = from.font_family.clone(),
        "line-height" => to.line_height = from.line_height,
        "opacity" => to.opacity = from.opacity,
        "image-color" => to.image_color = from.image_color,
        "background-color" => to.background = from.background,
        "background-image" => to.backdrop = from.backdrop.clone(),
        "background" => (to.background, to.backdrop) = (from.background, from.backdrop.clone()),
        "margin" => to.margin = from.margin,
        "padding" => to.padding = from.padding,
        "border" => (to.border, to.border_color) = (from.border, from.border_color),
        "border-width" => to.border = from.border,
        "border-color" => to.border_color = from.border_color,
        "border-radius" => to.radius = from.radius,
        "min-width" => to.min_width = from.min_width,
        "max-width" => to.max_width = from.max_width,
        "min-height" => to.min_height = from.min_height,
        "icon-size" | "-gtk-icon-size" => to.icon_size = from.icon_size,
        "-gtk-icon-style" => to.icon_symbolic = from.icon_symbolic,
        "border-spacing" | "gap" => to.gap = from.gap,
        "box-shadow" => to.shadows = from.shadows.clone(),
        "outline" => {
            (to.outline, to.outline_color, to.outline_offset) = (from.outline, from.outline_color, from.outline_offset);
        }
        _ => return None,
    }
    Some(())
}

/// The styles of all nodes that have the same parent style and match the same
/// rules are the same, so they are only worked out once.
type CacheKey = (*const Style, Vec<u32>);

#[derive(Default)]
pub struct Styles {
    sheets: Vec<(Origin, Sheet)>,
    colors: HashMap<String, Vec<Token>>,
    /// Keeps the parent alive too, so its address isn't reused.
    cache: HashMap<CacheKey, (Rc<Style>, Rc<Style>)>,
    /// Font size of the root, for `rem`.
    root_font: f32,
    pub problems: Vec<Problem>,
}

/// Forget old styles when there are this many.
const MAX_CACHE: usize = 4096;

impl Styles {
    /// Replace all style sheets of one origin.
    pub fn set(&mut self, origin: Origin, text: &str) -> Vec<Problem> {
        let mut sheet = css::parse(text);
        let problems = std::mem::take(&mut sheet.problems);
        self.sheets.retain(|(o, _)| *o != origin);
        self.sheets.push((origin, sheet));
        self.sheets.sort_by_key(|(o, _)| *o);
        self.colors.clear();
        for (_, s) in &self.sheets {
            self.colors.extend(s.colors.iter().cloned());
        }
        self.cache.clear();
        problems
    }

    /// What a name from `@define-color` stands for.
    pub fn named_color(&self, name: &str) -> Option<Color> {
        let style = Style::default();
        let values = Values { style: &style, parent: &style, colors: &self.colors, root_font: style.font_size };
        values.color(&[Token::At(name.into())], 0)
    }

    pub fn style(&mut self, path: &[Element], parent: &Rc<Style>) -> Rc<Style> {
        // Rules in the order they apply: origin, then weight, then position.
        let mut found: Vec<(Origin, u32, u32)> = vec![];
        let mut n = 0;
        for (origin, sheet) in &self.sheets {
            for rule in &sheet.rules {
                let weight = rule.selectors.iter().filter(|s| s.matches(path)).map(|s| s.weight).max();
                found.extend(weight.map(|w| (*origin, w, n)));
                n += 1;
            }
        }
        found.sort();
        let key: CacheKey = (Rc::as_ptr(parent), found.iter().map(|f| f.2).collect());
        if let Some((_, style)) = self.cache.get(&key) {
            return style.clone();
        }
        let rules: Vec<_> = self.sheets.iter().flat_map(|(_, s)| &s.rules).collect();
        let matched: Vec<_> = found.iter().map(|f| rules[f.2 as usize].declarations.clone()).collect();
        let all = || matched.iter().flat_map(|d| d.iter());
        // Important ones come again at the end.
        let ordered: Vec<&Declaration> = all().filter(|d| !d.important).chain(all().filter(|d| d.important)).collect();

        let mut style = parent.inherit();
        let is_root = path.len() == 1;
        // What came before `all` doesn't count.
        let all = ordered.iter().rposition(|d| d.name == "all").filter(|_| !is_root);
        if let Some(at) = all {
            match ordered[at].value[..] {
                [Token::Ident(ref w)] if w == "initial" => style = Style::default(),
                [Token::Ident(ref w)] if w == "inherit" => style = (**parent).clone(),
                _ => {}
            }
        }
        let ordered = &ordered[all.map_or(0, |at| at + 1)..];
        let custom = |d: &&&Declaration| d.name.starts_with("--");
        if ordered.iter().any(|d| custom(&d)) {
            let mut variables = (*style.variables).clone();
            variables.extend(ordered.iter().filter(custom).map(|d| (d.name.clone(), d.value.clone())));
            style.variables = Rc::new(variables);
        }
        // Others depend on the font size and color, so those go first.
        let group = |d: &Declaration| match d.name.as_str() {
            "font-size" => 0,
            "color" => 1,
            _ => 2,
        };
        for g in 0..3 {
            for d in ordered.iter().filter(|d| !custom(d) && group(d) == g) {
                let current = style.clone();
                let root_font = if is_root { current.font_size } else { self.root_font };
                let values = Values { style: &current, parent, colors: &self.colors, root_font };
                let mut tokens = vec![];
                let good = values
                    .resolve(&d.value, 0, &mut tokens)
                    .and_then(|()| values.apply(&d.name, trim(&tokens), &mut style));
                let problem = Problem { line: d.line, text: format!("can't use this value for {}", d.name) };
                if good.is_none() && !self.problems.contains(&problem) {
                    self.problems.push(problem);
                }
            }
            if g == 0 && is_root {
                self.root_font = style.font_size;
            }
        }
        if self.cache.len() > MAX_CACHE {
            self.cache.clear();
        }
        let style = Rc::new(style);
        self.cache.insert(key, (parent.clone(), style.clone()));
        style
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::States;

    fn element<'a>(name: &'a str, states: States) -> Element<'a> {
        Element { name, id: "", classes: &[], states, index: 0, count: 1 }
    }

    /// Styles of a window and a button in it.
    fn styles(css: &str) -> (Rc<Style>, Rc<Style>, Vec<Problem>) {
        let mut s = Styles::default();
        let mut problems = s.set(Origin::App, css);
        let none = States::default();
        let window = s.style(&[element("window", none)], &Rc::default());
        let button = s.style(&[element("window", none), element("button", States::HOVER)], &window);
        problems.append(&mut s.problems);
        (window, button, problems)
    }

    #[test]
    fn shades() {
        // Worked out by hand from the same formula as GTK's.
        let bytes = |c: Color| c.0.map(|v| (v * 255.0).round() as u8);
        assert_eq!(bytes(Color::rgb8(100, 100, 100).shade(1.3)), [130, 130, 130, 255]);
        assert_eq!(bytes(Color::rgb8(255, 0, 0).shade(0.5)), [96, 32, 32, 255]);
        assert_eq!(bytes(Color::rgb8(255, 255, 255).shade(1.3)), [255; 4]);
    }

    #[test]
    fn the_right_declaration_wins() {
        let (_, b, p) = styles(
            "button:hover { padding: 3px } button { padding: 1px 2px; margin: 9px !important; opacity: .5 }
             * { margin: 1px; opacity: 1 } button { opacity: .7 }",
        );
        assert_eq!(p, []);
        assert_eq!((b.padding, b.margin, b.opacity), (Sides([3.0; 4]), Sides([9.0; 4]), 0.7));
    }

    #[test]
    fn origins() {
        let mut s = Styles::default();
        s.set(Origin::Theme, "a { opacity: .3 }");
        s.set(Origin::App, "a:hover { opacity: .5; padding: 1px }");
        s.set(Origin::Base, "a { opacity: .1; padding: 2px; margin: 4px }");
        let a = s.style(&[element("a", States::HOVER)], &Rc::default());
        assert_eq!((a.opacity, a.padding.0[0], a.margin.0[0]), (0.3, 1.0, 4.0));
        s.set(Origin::Extra(2), "a { padding: 5px }");
        s.set(Origin::Extra(1), "a:hover { padding: 6px }");
        assert_eq!(s.style(&[element("a", States::HOVER)], &Rc::default()).padding.0[0], 5.0);
        s.set(Origin::Extra(2), "");
        s.set(Origin::Extra(1), "");
        s.set(Origin::Theme, "");
        assert_eq!(s.style(&[element("a", States::HOVER)], &Rc::default()).opacity, 0.5);
    }

    #[test]
    fn inheritance_units_and_variables() {
        let (w, b, p) = styles(
            "@define-color accent #336699; @define-color soft alpha(@accent, .5);
             window { --gap: 4px; --text: var(--missing, red); font-size: 20px; padding: 1px; color: var(--text) }
             button { font-size: 150%; padding: var(--gap) 1em 1rem; border: 2px solid @soft; background: @accent }",
        );
        assert_eq!(p, []);
        assert_eq!((w.font_size, b.font_size), (20.0, 30.0));
        assert_eq!(b.color, Color([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(b.padding, Sides([4.0, 30.0, 20.0, 30.0]));
        assert_eq!(b.background, Color::rgb8(0x33, 0x66, 0x99));
        assert_eq!(b.border_color.0[2], Some(Color::rgb8(0x33, 0x66, 0x99).fade(0.5)));
    }

    #[test]
    fn values() {
        let (_, b, p) = styles(
            "button { background: linear-gradient(to right, red, #00f 40%, rgb(0 0 0 / 50%));
             box-shadow: inset 0 1px 2px 3px rgba(0, 0, 0, 0.5), 1px 2px black; border-bottom: 3px solid;
             font-family: Noto Sans, \"A, B\", sans-serif; margin: -3px 0; color: mix(black, white, .5) }",
        );
        assert_eq!(p, []);
        let Picture::Gradient(g) = &b.backdrop.pictures[0] else { panic!() };
        assert_eq!((g.angle, g.stops.len(), g.stops[1].0), (90.0, 3, Extent::Part(0.4)));
        assert_eq!(b.shadows.len(), 2);
        assert!(b.shadows[0].inset && b.shadows[0].spread == 3.0);
        assert_eq!(b.border, Sides([0.0, 0.0, 3.0, 0.0]));
        assert_eq!(*b.font_family, ["Noto Sans", "A, B", "sans-serif"]);
        assert_eq!((b.margin.0[0], b.color.0[0]), (-3.0, 0.5));
    }

    #[test]
    fn pictures() {
        let (_, b, p) = styles(
            "button { background: url(\"a.png\") center / cover no-repeat, red; padding: 3px }
             button { background-image: url(\"a.png\"), linear-gradient(red, blue 3px); background-size: 20px auto, 50% }",
        );
        assert_eq!(p, []);
        assert_eq!((b.background, b.backdrop.pictures.len()), (Color::rgb8(255, 0, 0), 2));
        assert_eq!(b.backdrop.places, [(Extent::Part(0.5), Extent::Part(0.5))]);
        assert_eq!(b.backdrop.sizes[1], PictureSize::Sides(Extent::Part(0.5), Extent::Auto));
        assert_eq!(b.backdrop.repeats, [(false, false)]);
        let (w, b, p) = styles(
            "window { color: red } button { padding: 9px; color: blue; background: red; all: unset; margin: 1px }",
        );
        assert_eq!(p, []);
        assert_eq!((b.padding.0[0], b.color, b.background), (0.0, w.color, Color::TRANSPARENT));
        assert_eq!(b.margin.0[0], 1.0);
        let (_, b, _) = styles("button { all: unset; color: red }");
        assert_eq!(b.color, Color::rgb8(255, 0, 0));
    }

    #[test]
    fn sums() {
        let (_, b, p) = styles(
            "window { font-size: 10px; font-weight: bold; --gap: 4px }
             button { min-height: calc(44px * 5 + var(--gap) * 4); min-width: calc((30px - 1em) / 2 - 3 * 2px);
             padding: calc(1px - -2px) calc(2 * calc(1px + 1px)); font-weight: bolder; margin: calc(1px - 4px) }",
        );
        assert_eq!(p, []);
        assert_eq!((b.min_height, b.min_width), (236.0, 4.0));
        assert_eq!((b.padding, b.font_weight, b.margin.0[0]), (Sides([3.0, 4.0, 3.0, 4.0]), 900, -3.0));
        for wrong in ["2px * 2px", "1px + 1", "1px / 0", "1px / 2px", "1px +", "* 2px", "1px 2px", "", "3", "1px + * 2"]
        {
            let (_, b, p) = styles(&format!("button {{ margin: calc({wrong}) }}"));
            assert_eq!((p.len(), b.margin.0[0]), (1, 0.0), "{wrong}");
        }
    }
    #[test]
    fn loops_and_nonsense() {
        let (_, b, p) = styles(
            "@define-color a @b; @define-color b @a; window { --x: var(--y); --y: var(--x) }
             button { color: @a; padding: var(--x); margin: 3; border-radius: -1px; wobble: 1px; opacity: 0.4 }",
        );
        assert_eq!(p.len(), 5, "{p:?}");
        assert_eq!((b.opacity, b.padding.0[0]), (0.4, 0.0));
        // Each one doubles the last.
        let mut css = String::from("window { --v0: 1px 1px;");
        (1..60).for_each(|i| css += &format!("--v{i}: var(--v{0}) var(--v{0});", i - 1));
        assert_eq!(styles(&format!("{css} margin: var(--v59) }}")).2.len(), 1);
    }

    #[test]
    fn random_text_does_no_harm() {
        let words = [
            "button",
            "window",
            "{",
            "}",
            ":",
            ";",
            "(",
            ")",
            "rgb(",
            "var(",
            "--a",
            "@a",
            "@define-color",
            " ",
            "1px",
            "-",
            ".",
            "#",
            "#fff",
            "color",
            "margin",
            "background",
            "linear-gradient(",
            ",",
            "/*",
            "*/",
            "\"",
            "\\",
            "é",
            "%",
            "50%",
            ":hover",
            ":not(",
            ">",
            "!important",
            "box-shadow",
            "1e9",
            "border",
            "inherit",
            "calc(",
            "*",
            "-",
            ")",
        ];
        let mut r = 1u64;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..30 {
                r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text += words[(r >> 33) as usize % words.len()];
            }
            styles(&text);
        }
    }
}

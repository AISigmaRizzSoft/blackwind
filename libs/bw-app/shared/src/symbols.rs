// SPDX-License-Identifier: MIT
//! Draws the symbols on widgets, from a few lines and circles, on a square of 24 by 24.
use interface::symbols::Symbol;
use knight::Image;
use std::f32::consts::TAU;

/// More than any of them is shown with, so that they stay sharp.
const SIDE: usize = 72;
const UNITS: f32 = 24.0;
/// Of the lines
const THICK: f32 = 1.8;

enum Shape {
    /// From one point to the next, and so on
    Line(&'static [(f32, f32)]),
    Circle(f32, f32, f32),
    /// A part of a circle, between two angles in turns, clockwise from the right
    Arc(f32, f32, f32, f32, f32),
    Dot(f32, f32, f32),
    /// Left, top, width, height, and how round the corners are
    Frame(f32, f32, f32, f32, f32),
    /// The left and top of a filled square
    Tile(f32, f32),
    /// Takes away a dot from what came before.
    Hole(f32, f32, f32),
}
use Shape::*;

fn shapes(symbol: Symbol) -> Vec<Shape> {
    const SPEAKER: Shape =
        Line(&[(3.5, 9.5), (7.0, 9.5), (11.5, 5.0), (11.5, 19.0), (7.0, 14.5), (3.5, 14.5), (3.5, 9.5)]);
    let microphone = || {
        vec![
            Frame(9.0, 3.0, 6.0, 11.0, 3.0),
            Arc(12.0, 11.0, 6.5, 0.0, 0.5),
            Line(&[(12.0, 17.5), (12.0, 21.0)]),
            Line(&[(8.5, 21.0), (15.5, 21.0)]),
        ]
    };
    // Two arcs that meet at the corners of the eye
    let eye = || vec![Arc(12.0, 18.0, 10.8, 0.594, 0.906), Arc(12.0, 6.0, 10.8, 0.094, 0.406), Circle(12.0, 12.0, 2.6)];
    match symbol {
        Symbol::Speaker => vec![SPEAKER, Arc(11.5, 12.0, 4.5, 0.86, 1.14), Arc(11.5, 12.0, 8.5, 0.86, 1.14)],
        Symbol::SpeakerOff => vec![SPEAKER, Line(&[(15.5, 9.5), (20.5, 14.5)]), Line(&[(20.5, 9.5), (15.5, 14.5)])],
        Symbol::Microphone => microphone(),
        Symbol::MicrophoneOff => microphone().into_iter().chain([Line(&[(4.0, 3.5), (20.0, 19.5)])]).collect(),
        Symbol::More => vec![Dot(12.0, 5.5, 1.7), Dot(12.0, 12.0, 1.7), Dot(12.0, 18.5, 1.7)],
        Symbol::Sliders => vec![
            Line(&[(3.5, 7.5), (20.5, 7.5)]),
            Dot(9.0, 7.5, 3.0),
            Line(&[(3.5, 16.5), (20.5, 16.5)]),
            Dot(15.0, 16.5, 3.0),
        ],
        Symbol::Tiles => {
            vec![Frame(3.5, 4.0, 7.0, 16.0, 1.5), Frame(13.5, 4.0, 7.0, 6.5, 1.5), Frame(13.5, 13.5, 7.0, 6.5, 1.5)]
        }
        Symbol::Moon => vec![Dot(11.5, 12.5, 8.5), Hole(16.0, 8.5, 7.5)],
        Symbol::Camera => vec![
            Frame(3.0, 7.0, 18.0, 13.0, 2.0),
            Circle(12.0, 13.5, 3.5),
            Line(&[(7.5, 7.0), (9.0, 4.0), (15.0, 4.0), (16.5, 7.0)]),
        ],
        Symbol::Clipboard => vec![
            Frame(5.0, 4.5, 14.0, 16.5, 2.0),
            Line(&[(9.5, 4.0), (14.5, 4.0)]),
            Line(&[(9.0, 10.5), (15.0, 10.5)]),
            Line(&[(9.0, 15.0), (15.0, 15.0)]),
        ],
        Symbol::Gear => vec![
            Circle(12.0, 12.0, 2.8),
            Circle(12.0, 12.0, 6.5),
            Line(&[(12.0, 2.8), (12.0, 5.0)]),
            Line(&[(12.0, 19.0), (12.0, 21.2)]),
            Line(&[(2.8, 12.0), (5.0, 12.0)]),
            Line(&[(19.0, 12.0), (21.2, 12.0)]),
            Line(&[(5.5, 5.5), (7.1, 7.1)]),
            Line(&[(16.9, 16.9), (18.5, 18.5)]),
            Line(&[(5.5, 18.5), (7.1, 16.9)]),
            Line(&[(16.9, 7.1), (18.5, 5.5)]),
        ],
        Symbol::Pencil => {
            vec![Line(&[(4.0, 20.0), (5.0, 15.5), (16.0, 4.5), (19.5, 8.0), (8.5, 19.0), (4.0, 20.0)])]
        }
        Symbol::Lock => vec![
            Frame(5.0, 11.0, 14.0, 9.5, 2.0),
            Line(&[(8.0, 11.0), (8.0, 8.0)]),
            Arc(12.0, 8.0, 4.0, 0.5, 1.0),
            Line(&[(16.0, 8.0), (16.0, 11.0)]),
        ],
        Symbol::Restart => {
            vec![Arc(12.0, 12.0, 8.0, 0.1, 0.88), Line(&[(17.8, 2.6), (17.8, 6.5), (13.9, 6.5)])]
        }
        Symbol::Leave => vec![
            Line(&[(10.0, 4.0), (4.5, 4.0), (4.5, 20.0), (10.0, 20.0)]),
            Line(&[(10.0, 12.0), (20.0, 12.0)]),
            Line(&[(15.5, 7.5), (20.0, 12.0), (15.5, 16.5)]),
        ],
        Symbol::Move => vec![
            Line(&[(12.0, 3.0), (12.0, 21.0)]),
            Line(&[(3.0, 12.0), (21.0, 12.0)]),
            Line(&[(9.2, 5.8), (12.0, 3.0), (14.8, 5.8)]),
            Line(&[(9.2, 18.2), (12.0, 21.0), (14.8, 18.2)]),
            Line(&[(5.8, 9.2), (3.0, 12.0), (5.8, 14.8)]),
            Line(&[(18.2, 9.2), (21.0, 12.0), (18.2, 14.8)]),
        ],
        Symbol::Text => vec![
            Line(&[(5.0, 8.0), (5.0, 5.0), (19.0, 5.0), (19.0, 8.0)]),
            Line(&[(12.0, 5.0), (12.0, 19.5)]),
            Line(&[(9.0, 19.5), (15.0, 19.5)]),
        ],
        Symbol::Rectangle => vec![Frame(3.5, 5.5, 17.0, 13.0, 0.5)],
        Symbol::Ellipse => vec![Circle(12.0, 12.0, 8.0)],
        Symbol::Arrow => vec![Line(&[(4.5, 19.5), (19.0, 5.0)]), Line(&[(10.0, 5.0), (19.0, 5.0), (19.0, 14.0)])],
        Symbol::Line => vec![Line(&[(4.5, 19.5), (19.5, 4.5)])],
        // Like a chessboard
        Symbol::Pixels => vec![Tile(4.0, 4.0), Tile(14.7, 4.0), Tile(9.35, 9.35), Tile(4.0, 14.7), Tile(14.7, 14.7)],
        Symbol::Save => vec![
            Line(&[(12.0, 3.5), (12.0, 14.5)]),
            Line(&[(7.5, 10.0), (12.0, 14.5), (16.5, 10.0)]),
            Line(&[(4.0, 15.5), (4.0, 20.0), (20.0, 20.0), (20.0, 15.5)]),
        ],
        Symbol::Eyedropper => vec![
            Line(&[(12.0, 8.0), (4.8, 15.2), (4.0, 20.0), (8.8, 19.2), (16.0, 12.0)]),
            Line(&[(10.2, 6.2), (17.8, 13.8)]),
            Line(&[(14.0, 10.0), (17.5, 6.5)]),
            Dot(17.6, 6.4, 3.2),
        ],
        Symbol::Check => vec![Line(&[(4.5, 12.5), (10.0, 18.0), (19.5, 6.5)])],
        Symbol::Cross => vec![Line(&[(6.0, 6.0), (18.0, 18.0)]), Line(&[(18.0, 6.0), (6.0, 18.0)])],
        Symbol::Never => vec![Circle(12.0, 12.0, 8.5), Line(&[(6.0, 6.0), (18.0, 18.0)])],
        Symbol::Menu => {
            vec![
                Line(&[(4.0, 6.5), (20.0, 6.5)]),
                Line(&[(4.0, 12.0), (20.0, 12.0)]),
                Line(&[(4.0, 17.5), (20.0, 17.5)]),
            ]
        }
        Symbol::Search => vec![Circle(10.5, 10.5, 6.0), Line(&[(15.0, 15.0), (20.0, 20.0)])],
        Symbol::Palette => vec![
            Arc(12.0, 12.0, 8.5, 0.25, 1.0),
            Arc(17.0, 12.0, 3.5, 0.0, 0.5),
            Line(&[(13.5, 12.0), (12.0, 15.0), (13.5, 18.0), (12.0, 20.5)]),
            Dot(8.0, 9.5, 1.4),
            Dot(12.5, 7.0, 1.4),
            Dot(7.5, 14.5, 1.4),
        ],
        Symbol::Monitor => {
            vec![
                Frame(3.0, 4.5, 18.0, 12.0, 1.5),
                Line(&[(12.0, 16.5), (12.0, 20.0)]),
                Line(&[(8.0, 20.0), (16.0, 20.0)]),
            ]
        }
        Symbol::Keyboard => vec![
            Frame(2.5, 6.0, 19.0, 12.0, 2.0),
            Dot(6.5, 10.0, 1.0),
            Dot(10.2, 10.0, 1.0),
            Dot(13.8, 10.0, 1.0),
            Dot(17.5, 10.0, 1.0),
            Line(&[(8.0, 14.3), (16.0, 14.3)]),
        ],
        Symbol::Plug => vec![
            Line(&[(9.0, 3.5), (9.0, 8.0)]),
            Line(&[(15.0, 3.5), (15.0, 8.0)]),
            Line(&[(5.5, 8.0), (18.5, 8.0)]),
            Line(&[(7.0, 8.0), (7.0, 11.0)]),
            Arc(12.0, 11.0, 5.0, 0.0, 0.5),
            Line(&[(17.0, 8.0), (17.0, 11.0)]),
            Line(&[(12.0, 16.0), (12.0, 21.0)]),
        ],
        // A person
        Symbol::Session => vec![Circle(12.0, 8.0, 4.0), Arc(12.0, 21.0, 7.5, 0.5, 1.0)],
        Symbol::Keys => vec![
            Frame(3.0, 3.5, 8.0, 8.0, 1.5),
            Frame(13.0, 12.5, 8.0, 8.0, 1.5),
            Line(&[(17.0, 4.5), (17.0, 9.5)]),
            Line(&[(14.5, 7.0), (19.5, 7.0)]),
        ],
        Symbol::Window => {
            vec![Frame(3.0, 4.5, 18.0, 15.0, 2.0), Line(&[(3.5, 9.0), (20.5, 9.0)]), Dot(17.5, 6.8, 0.9)]
        }
        Symbol::Apps => vec![
            Frame(4.0, 4.0, 6.5, 6.5, 1.5),
            Frame(13.5, 4.0, 6.5, 6.5, 1.5),
            Frame(4.0, 13.5, 6.5, 6.5, 1.5),
            Frame(13.5, 13.5, 6.5, 6.5, 1.5),
        ],
        Symbol::Eye => eye(),
        Symbol::EyeOff => eye().into_iter().chain([Line(&[(4.5, 4.5), (19.5, 19.5)])]).collect(),
        Symbol::Alone => vec![
            Line(&[(3.5, 8.5), (3.5, 3.5), (8.5, 3.5)]),
            Line(&[(15.5, 3.5), (20.5, 3.5), (20.5, 8.5)]),
            Line(&[(20.5, 15.5), (20.5, 20.5), (15.5, 20.5)]),
            Line(&[(8.5, 20.5), (3.5, 20.5), (3.5, 15.5)]),
            Frame(8.5, 8.5, 7.0, 7.0, 1.0),
        ],
        Symbol::History => vec![Circle(12.0, 12.0, 8.5), Line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)])],
        Symbol::Undo => vec![
            Line(&[(8.5, 4.5), (4.0, 9.0), (8.5, 13.5)]),
            Line(&[(4.0, 9.0), (14.5, 9.0)]),
            Arc(14.5, 14.0, 5.0, 0.75, 1.25),
            Line(&[(14.5, 19.0), (9.0, 19.0)]),
        ],
        Symbol::Redo => vec![
            Line(&[(15.5, 4.5), (20.0, 9.0), (15.5, 13.5)]),
            Line(&[(20.0, 9.0), (9.5, 9.0)]),
            Arc(9.5, 14.0, 5.0, 0.25, 0.75),
            Line(&[(9.5, 19.0), (15.0, 19.0)]),
        ],
    }
}

/// How far a point is outside of a shape, or less than 0 inside
fn distance(shape: &Shape, x: f32, y: f32) -> f32 {
    let to = |cx: f32, cy: f32| (x - cx).hypot(y - cy);
    match *shape {
        Line(points) => {
            let one = |p: &[(f32, f32)]| {
                let ((ax, ay), (bx, by)) = (p[0], p[1]);
                let (dx, dy) = (bx - ax, by - ay);
                let along = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                to(ax + along * dx, ay + along * dy)
            };
            points.windows(2).map(one).fold(f32::MAX, f32::min) - THICK / 2.0
        }
        Circle(cx, cy, r) => (to(cx, cy) - r).abs() - THICK / 2.0,
        Arc(cx, cy, r, from, till) => {
            let turn = ((y - cy).atan2(x - cx) / TAU - from).rem_euclid(1.0);
            let end = |t: f32| to(cx + r * (t * TAU).cos(), cy + r * (t * TAU).sin());
            let far = if turn <= till - from { (to(cx, cy) - r).abs() } else { end(from).min(end(till)) };
            far - THICK / 2.0
        }
        Dot(cx, cy, r) | Hole(cx, cy, r) => to(cx, cy) - r,
        Tile(left, top) => (x - left - 2.65).abs().max((y - top - 2.65).abs()) - 2.65,
        Frame(left, top, w, h, round) => {
            let outside = |at: f32, start: f32, size: f32| (at - start - size / 2.0).abs() - size / 2.0 + round;
            let (dx, dy) = (outside(x, left, w), outside(y, top, h));
            (dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - round).abs() - THICK / 2.0
        }
    }
}

pub fn draw(symbol: Symbol) -> Image {
    let shapes = shapes(symbol);
    let scale = SIDE as f32 / UNITS;
    let pixel = |i: usize| {
        let at = |n: usize| (n as f32 + 0.5) / scale;
        let covered = shapes.iter().fold(0.0, |all: f32, shape| {
            let here = (0.5 - distance(shape, at(i % SIDE), at(i / SIDE)) * scale).clamp(0.0, 1.0);
            if let Hole(..) = shape {
                all.min(1.0 - here)
            } else {
                all.max(here)
            }
        });
        // White, premultiplied
        (covered * 255.0).round() as u32 * 0x01010101
    };
    Image::new(SIDE, SIDE, (0..SIDE * SIDE).map(pixel).collect()).expect("as many pixels as it has")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing() {
        let at = |s: Symbol, x: usize, y: usize| draw(s).pixels()[y * 3 * SIDE + x * 3];
        // In the moon, and in what is missing of it.
        assert_eq!((at(Symbol::Moon, 6, 14), at(Symbol::Moon, 16, 8), at(Symbol::Moon, 0, 0)), (u32::MAX, 0, 0));
        // The circle of the lock's bow goes around the top only.
        assert_eq!((at(Symbol::Lock, 12, 4), at(Symbol::Lock, 12, 8)), (u32::MAX, 0));
    }
}

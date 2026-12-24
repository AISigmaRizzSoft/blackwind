// SPDX-License-Identifier: MIT
//! What the pointer looks like: small drawings made of straight pieces, dark
//! with a light edge so that they show on everything.
use bwwm::Shape;

const SIDE: u32 = 32;
type Point = (f32, f32);

const ARROW: &[Point] = &[(0., 0.), (0., 17.), (4., 13.2), (6.8, 19.4), (9.6, 18.2), (6.9, 12.2), (12.4, 12.2)];
const HAND: &[Point] = &[
    (4., 0.),
    (6., 0.),
    (7., 1.),
    (7., 6.5),
    (13., 8.),
    (15., 9.5),
    (15., 14.),
    (13., 20.),
    (5., 20.),
    (0., 13.),
    (0.4, 11.4),
    (2., 11.4),
    (3., 12.5),
    (3., 1.),
];

/// A line of this width.
fn line(a: Point, b: Point, width: f32) -> Vec<Point> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = (dx * dx + dy * dy).sqrt() / width * 2.;
    let (nx, ny) = (-dy / l, dx / l);
    vec![(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]
}

/// A line with a point at both ends, around the origin.
fn double(dx: f32, dy: f32) -> Vec<Vec<Point>> {
    let end = |s: f32| {
        let at = |along: f32, across: f32| ((dx * along - dy * across) * s, (dy * along + dx * across) * s);
        vec![at(10., 0.), at(5., 4.5), at(5., -4.5)]
    };
    vec![line((-dx * 6., -dy * 6.), (dx * 6., dy * 6.), 2.), end(1.), end(-1.)]
}

fn ring(at: Point, radius: f32) -> Vec<Vec<Point>> {
    let point = |i: u32| {
        let a = i as f32 * std::f32::consts::TAU / 24.;
        (at.0 + a.cos() * radius, at.1 + a.sin() * radius)
    };
    (0..24).map(|i| line(point(i), point(i + 1), 2.2)).collect()
}

fn moved(shape: &[Point], x: f32, y: f32) -> Vec<Point> {
    shape.iter().map(|p| (p.0 + x, p.1 + y)).collect()
}

fn hourglass(x: f32, y: f32, s: f32) -> Vec<Vec<Point>> {
    let p = |a: f32, b: f32| (x + a * s, y + b * s);
    vec![
        line(p(-5., -8.), p(5., -8.), 2. * s),
        line(p(-5., 8.), p(5., 8.), 2. * s),
        vec![p(-4., -7.), p(4., -7.), p(0.6, 0.), p(4., 7.), p(-4., 7.), p(-0.6, 0.)],
    ]
}

/// The pieces, with the pointing pixel at the origin.
fn pieces(shape: Shape) -> Vec<Vec<Point>> {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let arrow_and = |mut more: Vec<Vec<Point>>| {
        more.push(ARROW.to_vec());
        more
    };
    let plus = |x: f32, y: f32| vec![line((x - 4., y), (x + 4., y), 2.), line((x, y - 4.), (x, y + 4.), 2.)];
    match shape {
        Shape::Nothing => vec![],
        Shape::Arrow => arrow_and(vec![]),
        Shape::Copy => arrow_and(plus(14., 5.)),
        Shape::Progress => arrow_and(hourglass(15., 6., 0.6)),
        Shape::Help => arrow_and(vec![
            line((11., 3.), (12.5, 1.5), 2.),
            line((12.5, 1.5), (15.5, 1.5), 2.),
            line((15.5, 1.), (16., 4.), 2.),
            line((16., 4.), (13.5, 6.5), 2.),
            line((13.5, 6.), (13.5, 8.5), 2.),
            line((13.5, 10.), (13.5, 12.), 2.),
        ]),
        Shape::Hand => vec![moved(HAND, -5., 0.)],
        Shape::Text => vec![
            line((0.5, -7.), (0.5, 8.), 1.6),
            line((-2.5, -7.5), (3.5, -7.5), 1.6),
            line((-2.5, 8.5), (3.5, 8.5), 1.6),
        ],
        Shape::Cross => vec![line((-8., 0.5), (9., 0.5), 1.6), line((0.5, -8.), (0.5, 9.), 1.6)],
        Shape::Move => [double(1., 0.), double(0., 1.)].concat(),
        Shape::ResizeX => double(1., 0.),
        Shape::ResizeY => double(0., 1.),
        Shape::ResizeDown => double(half, half),
        Shape::ResizeUp => double(half, -half),
        Shape::Wait => hourglass(0., 0., 1.),
        Shape::Forbidden => {
            let mut all = ring((0., 0.), 7.);
            all.push(line((-5., -5.), (5., 5.), 2.2));
            all
        }
    }
}

fn contains(shape: &[Point], x: f32, y: f32) -> bool {
    let next = shape.iter().cycle().skip(1);
    let crosses = |(a, b): &(&Point, &Point)| (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0;
    shape.iter().zip(next).filter(crosses).count() % 2 == 1
}

/// Size, pointing pixel, and premultiplied pixels.
pub fn picture(shape: Shape) -> ((u32, u32), (u32, u32), Vec<u32>) {
    let pieces = pieces(shape);
    // Arrows need less room before the pointing pixel.
    let hot = if pieces.iter().flatten().all(|p| p.0 >= -6. && p.1 >= -1.) { (7, 2) } else { (15, 15) };
    const FINE: usize = 4;
    let side = SIDE as usize * FINE;
    let at = |i: usize, hot: u32| (i as f32 + 0.5) / FINE as f32 - hot as f32;
    let dark: Vec<bool> = (0..side * side)
        .map(|i| pieces.iter().any(|p| contains(p, at(i % side, hot.0), at(i / side, hot.1))))
        .collect();
    // The edge is what is within a pixel of it.
    let near = |i: usize| {
        let (x, y) = ((i % side) as i32, (i / side) as i32);
        const R: i32 = FINE as i32;
        (-R..=R).any(|dy| {
            (-R..=R).any(|dx| {
                let (x, y) = (x + dx, y + dy);
                let inside = (0..side as i32).contains(&x) && (0..side as i32).contains(&y);
                inside && dx * dx + dy * dy <= R * R && dark[y as usize * side + x as usize]
            })
        })
    };
    let near: Vec<bool> = (0..side * side).map(near).collect();
    let pixel = |i: u32| {
        let (x, y) = ((i % SIDE) as usize * FINE, (i / SIDE) as usize * FINE);
        let cells = (0..FINE * FINE).map(|j| (y + j / FINE) * side + x + j % FINE);
        let (mut all, mut light) = (0, 0);
        for c in cells {
            all += near[c] as u32;
            light += (near[c] && !dark[c]) as u32;
        }
        let v = |n: u32| n * 255 / (FINE * FINE) as u32;
        (v(all) << 24) | (v(light) * 0x10101)
    };
    ((SIDE, SIDE), hot, (0..SIDE * SIDE).map(pixel).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_fit_and_differ() {
        let mut seen = std::collections::HashSet::new();
        for s in Shape::ALL {
            let ((w, h), hot, pixels) = picture(s);
            assert!(hot.0 < w && hot.1 < h && pixels.len() == (w * h) as usize);
            assert!(pixels.iter().all(|p| (0..24).step_by(8).all(|i| p >> i & 255 <= p >> 24)));
            // Nothing is cut off.
            let edge = |i: u32| i.is_multiple_of(w) || i % w == w - 1 || i / w == 0 || i / w == h - 1;
            assert!((0..w * h).filter(|i| edge(*i)).all(|i| pixels[i as usize] == 0), "{s:?}");
            assert!(seen.insert(pixels), "{s:?}");
        }
    }
}

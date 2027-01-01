//! The solid shapes parts can have, as triangles.

use std::f32::consts::{PI, TAU};
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Shape {
    #[default]
    Block,
    Ball,
    /// Lies along X.
    Cylinder,
    /// Stands along Y.
    Pillar,
    /// Slopes up towards the back.
    Wedge,
    /// A character's head: upright and round, with soft edges.
    Head,
}

const ALL: [Shape; 6] = [
    Shape::Block,
    Shape::Ball,
    Shape::Cylinder,
    Shape::Pillar,
    Shape::Wedge,
    Shape::Head,
];

/// A corner of a triangle, on a shape one stud across.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Which triangles make up a shape.
pub struct Model {
    pub shape: Shape,
    pub triangles: Range<u32>,
    /// The same with fewer triangles, for when it looks small.
    pub coarse: Range<u32>,
}

/// How many flat sides round shapes have up close and far away.
const FINE: usize = 28;
const COARSE: usize = 12;

/// Every shape's triangles, and which of them each shape uses.
pub fn all() -> (Vec<Vertex>, Vec<Model>) {
    let mut out = Vec::new();
    let mut add = |shape, sides| {
        let start = out.len() as u32;
        build(shape, sides, &mut out);
        start..out.len() as u32
    };
    let models = ALL.map(|shape| Model {
        shape,
        triangles: add(shape, FINE),
        coarse: add(shape, COARSE),
    });
    (out, models.into())
}

fn build(shape: Shape, sides: usize, out: &mut Vec<Vertex>) {
    let h = 0.5;
    match shape {
        Shape::Block => {
            for axis in 0..3 {
                for side in [-h, h] {
                    let corner = |a: f32, b: f32| {
                        let mut p = Vec3::ZERO;
                        p[axis] = side;
                        p[(axis + 1) % 3] = a;
                        p[(axis + 2) % 3] = b;
                        p
                    };
                    flat(
                        out,
                        &[corner(-h, -h), corner(h, -h), corner(h, h), corner(-h, h)],
                    );
                }
            }
        }
        Shape::Wedge => {
            let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
            flat(
                out,
                &[p(-h, -h, -h), p(h, -h, -h), p(h, -h, h), p(-h, -h, h)],
            );
            flat(out, &[p(-h, -h, h), p(h, -h, h), p(h, h, h), p(-h, h, h)]);
            flat(out, &[p(-h, -h, -h), p(h, -h, -h), p(h, h, h), p(-h, h, h)]);
            for x in [-h, h] {
                flat(out, &[p(x, -h, -h), p(x, -h, h), p(x, h, h)]);
            }
        }
        Shape::Ball => {
            let rings = sides * 4 / 7;
            let ring = |i: usize| {
                let angle = PI * i as f32 / rings as f32 - PI / 2.0;
                let normal = Vec2::from_angle(angle);
                (normal * h, normal)
            };
            lathe(out, sides, &(0..=rings).map(ring).collect::<Vec<_>>());
        }
        Shape::Pillar => lathe(out, sides, &pillar()),
        Shape::Cylinder => {
            let start = out.len();
            lathe(out, sides, &pillar());
            for v in &mut out[start..] {
                // Turning, rather than swapping axes, keeps triangles facing
                // outwards.
                let turn = |[x, y, z]: [f32; 3]| [y, -x, z];
                (v.position, v.normal) = (turn(v.position), turn(v.normal));
            }
        }
        Shape::Head => {
            let round = 0.18;
            let mut rings = vec![(Vec2::new(0.0, -h), Vec2::NEG_Y)];
            for (from, middle) in [(-PI / 2.0, -h + round), (0.0, h - round)] {
                let steps = sides / 5;
                for i in 0..=steps {
                    let normal = Vec2::from_angle(from + PI / 2.0 * i as f32 / steps as f32);
                    rings.push((Vec2::new(h - round, middle) + normal * round, normal));
                }
            }
            rings.push((Vec2::new(0.0, h), Vec2::Y));
            lathe(out, sides, &rings);
        }
    }
}

fn pillar() -> [(Vec2, Vec2); 6] {
    let h = 0.5;
    [
        (Vec2::new(0.0, -h), Vec2::NEG_Y),
        (Vec2::new(h, -h), Vec2::NEG_Y),
        (Vec2::new(h, -h), Vec2::X),
        (Vec2::new(h, h), Vec2::X),
        (Vec2::new(h, h), Vec2::Y),
        (Vec2::new(0.0, h), Vec2::Y),
    ]
}

/// Adds a triangle, turned to face away from the middle.
fn triangle(out: &mut Vec<Vertex>, mut corners: [(Vec3, Vec3); 3]) {
    let [a, b, c] = corners.map(|c| c.0);
    let face = (b - a).cross(c - a);
    if face.length_squared() < 1e-12 {
        return;
    }
    if face.dot(corners[0].1 + corners[1].1 + corners[2].1) < 0.0 {
        corners.swap(1, 2);
    }
    out.extend(corners.map(|(position, normal)| Vertex {
        position: position.to_array(),
        normal: normal.to_array(),
    }));
}

/// Adds a flat side with these corners, in order around it.
fn flat(out: &mut Vec<Vertex>, corners: &[Vec3]) {
    let normal = (corners[1] - corners[0])
        .cross(corners[2] - corners[0])
        .normalize();
    let middle = corners.iter().sum::<Vec3>() / corners.len() as f32;
    // The shapes are all around the origin, though a wedge's slope goes
    // through it, facing up.
    let outwards = middle.dot(normal) + 0.01 * normal.y;
    let normal = if outwards < 0.0 { -normal } else { normal };
    for i in 1..corners.len() - 1 {
        triangle(
            out,
            [corners[0], corners[i], corners[i + 1]].map(|c| (c, normal)),
        );
    }
}

/// Spins an outline around Y. Each ring is a distance from the middle and a
/// height, with the direction the surface faces there.
fn lathe(out: &mut Vec<Vertex>, sides: usize, rings: &[(Vec2, Vec2)]) {
    let spin = |v: Vec2, side: usize| {
        let (sin, cos) = (TAU * (side % sides) as f32 / sides as f32).sin_cos();
        Vec3::new(v.x * cos, v.y, v.x * sin)
    };
    for pair in rings.windows(2) {
        for side in 0..sides {
            let corner = |ring: usize, s: usize| (spin(pair[ring].0, s), spin(pair[ring].1, s));
            let (a, b) = (corner(0, side), corner(0, side + 1));
            let (c, d) = (corner(1, side + 1), corner(1, side));
            triangle(out, [a, b, c]);
            triangle(out, [a, c, d]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed and facing outwards, so nothing looks hollow: the volume,
    /// measured from the triangles, comes out right.
    #[test]
    fn shapes_are_solid() {
        let (vertices, models) = all();
        let both = |m: &Model| {
            [
                (m.shape, m.triangles.clone(), 0.03),
                (m.shape, m.coarse.clone(), 0.09),
            ]
        };
        for (shape, range, slack) in models.iter().flat_map(both) {
            let triangles = &vertices[range.start as usize..range.end as usize];
            let mut volume = 0.0;
            for t in triangles.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(t[i].position));
                volume += a.dot(b.cross(c)) / 6.0;
                for v in t {
                    assert!(Vec3::from(v.position).abs().max_element() < 0.501);
                    assert!((Vec3::from(v.normal).length() - 1.0).abs() < 1e-3);
                }
            }
            let wanted = match shape {
                Shape::Block => 1.0,
                Shape::Ball => PI / 6.0,
                Shape::Cylinder | Shape::Pillar => PI / 4.0,
                Shape::Wedge => 0.5,
                Shape::Head => 0.72,
            };
            assert!((volume - wanted).abs() < slack, "{shape:?} {volume}");
        }
    }
}

//! All models, built from simple shapes in code. Forward is -z, up is y.

use crate::level::hex;
use crate::util::Rng;
use glam::{Affine3A, Mat3, Quat, Vec3, vec2, vec3};
use std::f32::consts::{PI, TAU};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    /// Linear, square-rooted to keep dark shades.
    pub color: [u8; 4],
    /// Own light, gloss, window pattern, share of the instance tint.
    pub mat: [u8; 4],
}

macro_rules! models {
    ($($name:ident),*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(usize)]
        pub enum Model { $($name),* }
        pub const MODELS: &[Model] = &[$(Model::$name),*];
    };
}
models!(
    Tree, TreeFar, Pine, PineFar, Palm, Cactus, Crystal, Rock, Tower, Needle, Twist, Saucer, Pyramid, Dome, Fighter, Flame, Raider, Drone, Turret, Mine, Missile,
    Bolt, Ring, Gate, Shard, Cross, Rocket, Launcher, Battleship, Beam, Steps, StepsFar, Twin, TwinFar, Drum, DrumFar, Cluster, ClusterFar, Crown, House, HouseFar, Arch, Boat, Bird, RockArch, Span
);

#[derive(Clone, Copy)]
struct Paint {
    color: Vec3,
    glow: f32,
    gloss: f32,
    windows: f32,
    tint: f32,
}

fn paint(c: u32) -> Paint {
    Paint { color: hex(c), glow: 0.0, gloss: 0.0, windows: 0.0, tint: 0.0 }
}
impl Paint {
    fn glow(self, glow: f32) -> Paint {
        Paint { glow, ..self }
    }
    fn gloss(self, gloss: f32) -> Paint {
        Paint { gloss, ..self }
    }
    fn windows(self) -> Paint {
        Paint { windows: 1.0, ..self }
    }
    fn tinted(self) -> Paint {
        Paint { tint: 1.0, ..self }
    }
}

struct Builder {
    v: Vec<Vertex>,
    p: Paint,
    at: Affine3A,
}

impl Builder {
    fn new() -> Builder {
        Builder { v: vec![], p: paint(0xffffff), at: Affine3A::IDENTITY }
    }

    fn push(&mut self, p: Vec3, n: Vec3) {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let c = self.p.color;
        self.v.push(Vertex {
            pos: p.into(),
            normal: n.into(),
            color: [b(c.x.sqrt()), b(c.y.sqrt()), b(c.z.sqrt()), 255],
            mat: [b(self.p.glow), b(self.p.gloss), b(self.p.windows), b(self.p.tint)],
        });
    }

    /// A triangle facing away from `inside`; points are already in place.
    fn tri(&mut self, a: Vec3, mut b: Vec3, mut c: Vec3, inside: Vec3, normals: Option<[Vec3; 3]>) {
        let mut n = (b - a).cross(c - a);
        if n.length_squared() < 1e-12 {
            return;
        }
        let mut ns = normals;
        if n.dot((a + b + c) / 3.0 - inside) < 0.0 {
            std::mem::swap(&mut b, &mut c);
            n = -n;
            ns = ns.map(|[x, y, z]| [x, z, y]);
        }
        let n = n.normalize();
        let ns = ns.unwrap_or([n; 3]);
        self.push(a, ns[0]);
        self.push(b, ns[1]);
        self.push(c, ns[2]);
    }

    /// Skin over a row of outlines with equal point counts. The basis of nearly every shape.
    fn loft(&mut self, rings: &[Vec<Vec3>], smooth: bool, caps: bool) {
        let rings: Vec<Vec<Vec3>> = rings.iter().map(|r| r.iter().map(|&p| self.at.transform_point3(p)).collect()).collect();
        let mid: Vec<Vec3> = rings.iter().map(|r| r.iter().sum::<Vec3>() / r.len() as f32).collect();
        let n = rings[0].len();
        let face = |i: usize, j: usize| {
            let (a, b, c, d) = (rings[i][j], rings[i][(j + 1) % n], rings[i + 1][(j + 1) % n], rings[i + 1][j]);
            let f = (c - a).cross(d - b);
            let out = (a + b + c + d) / 4.0 - (mid[i] + mid[i + 1]) / 2.0;
            f.normalize_or_zero() * if f.dot(out) < 0.0 { -1.0 } else { 1.0 }
        };
        let last = rings.len() - 2;
        let normal = |i: usize, j: usize| {
            let j0 = (j + n - 1) % n;
            let (a, b) = (i.min(last), i.saturating_sub(1).min(last));
            (face(a, j) + face(a, j0) + face(b, j) + face(b, j0)).normalize_or(Vec3::Y)
        };
        for i in 0..=last {
            let inside = (mid[i] + mid[i + 1]) / 2.0;
            for j in 0..n {
                let k = (j + 1) % n;
                let (a, b, c, d) = (rings[i][j], rings[i][k], rings[i + 1][k], rings[i + 1][j]);
                let ns = smooth.then(|| [normal(i, j), normal(i, k), normal(i + 1, k), normal(i + 1, j)]);
                self.tri(a, b, c, inside, ns.map(|n| [n[0], n[1], n[2]]));
                self.tri(a, c, d, inside, ns.map(|n| [n[0], n[2], n[3]]));
            }
        }
        if caps {
            for (i, other) in [(0, 1), (last + 1, last)] {
                for j in 0..n {
                    self.tri(mid[i], rings[i][j], rings[i][(j + 1) % n], mid[other], None);
                }
            }
        }
    }

    /// Outlines stacked along y: height and radius of each.
    fn lathe(&mut self, at: Vec3, sides: usize, profile: &[(f32, f32)], smooth: bool) {
        let rings: Vec<Vec<Vec3>> = profile
            .iter()
            .map(|&(y, r)| {
                (0..sides)
                    .map(|i| {
                        let a = (i as f32 + 0.5) / sides as f32 * TAU;
                        at + vec3(a.cos() * r, y, a.sin() * r)
                    })
                    .collect()
            })
            .collect();
        self.loft(&rings, smooth, true);
    }

    fn cuboid(&mut self, c: Vec3, h: Vec3) {
        let ring = |y: f32| vec![c + vec3(-h.x, y, -h.z), c + vec3(h.x, y, -h.z), c + vec3(h.x, y, h.z), c + vec3(-h.x, y, h.z)];
        self.loft(&[ring(-h.y), ring(h.y)], false, true);
    }

    fn ball(&mut self, c: Vec3, r: Vec3, sides: usize, rows: usize, smooth: bool) {
        let rings: Vec<Vec<Vec3>> = (0..=rows)
            .map(|i| {
                let b = (i as f32 / rows as f32 - 0.5) * PI;
                (0..sides)
                    .map(|j| {
                        let a = (j as f32 + 0.5 * (i % 2) as f32 * !smooth as u8 as f32) / sides as f32 * TAU;
                        c + r * vec3(a.cos() * b.cos(), b.sin(), a.sin() * b.cos())
                    })
                    .collect()
            })
            .collect();
        self.loft(&rings, smooth, false);
    }

    /// Lies in the x-y plane.
    fn torus(&mut self, c: Vec3, big: f32, small: f32, n: usize, m: usize) {
        let ring = |i: usize| -> Vec<Vec3> {
            let a = i as f32 / n as f32 * TAU;
            let out = vec3(a.cos(), a.sin(), 0.0);
            (0..m)
                .map(|j| {
                    let b = j as f32 / m as f32 * TAU;
                    c + out * (big + small * b.cos()) + Vec3::Z * small * b.sin()
                })
                .collect()
        };
        for i in 0..n {
            self.loft(&[ring(i), ring(i + 1)], true, false);
        }
    }

    /// Hull part along z: position, half width, half height, height of the middle.
    fn hull(&mut self, x: f32, sides: usize, power: f32, parts: &[(f32, f32, f32, f32)], smooth: bool) {
        let rings: Vec<Vec<Vec3>> = parts
            .iter()
            .map(|&(z, w, h, y)| {
                (0..sides)
                    .map(|i| {
                        let a = (i as f32 + 0.5) / sides as f32 * TAU;
                        let f = |v: f32| v.signum() * v.abs().powf(power);
                        vec3(x + f(a.cos()) * w, y + f(a.sin()) * h, z)
                    })
                    .collect()
            })
            .collect();
        self.loft(&rings, smooth, true);
    }

    /// A blade between two chords given by front and back point, with half thickness.
    fn blade(&mut self, root: (Vec3, Vec3, f32), tip: (Vec3, Vec3, f32)) {
        let out = ((tip.0 + tip.1) - (root.0 + root.1)).normalize();
        let ring = |(f, b, t): (Vec3, Vec3, f32)| {
            let up = out.cross((b - f).normalize()).normalize() * t;
            vec![f, f.lerp(b, 0.3) + up, f.lerp(b, 0.8) + up * 0.8, b, f.lerp(b, 0.8) - up * 0.8, f.lerp(b, 0.3) - up]
        };
        self.loft(&[ring(root), ring(tip)], false, true);
    }

    /// Draws twice, the second time mirrored to the other side.
    fn both(&mut self, f: impl Fn(&mut Builder)) {
        let at = self.at;
        f(self);
        self.at = at * Affine3A::from_mat3(Mat3::from_diagonal(vec3(-1.0, 1.0, 1.0)));
        f(self);
        self.at = at;
    }
}

pub fn build(model: Model) -> Vec<Vertex> {
    let mut b = Builder::new();
    match model {
        Model::Tree => {
            b.p = paint(0x7a5236);
            b.lathe(Vec3::ZERO, 5, &[(0.0, 0.55), (4.5, 0.35)], false);
            b.p = paint(0xffffff).tinted();
            b.ball(vec3(0.0, 6.2, 0.0), vec3(2.9, 2.6, 2.9), 7, 4, false);
            b.p.color *= 1.18;
            b.ball(vec3(0.7, 8.3, 0.4), vec3(1.9, 1.7, 1.9), 6, 3, false);
            b.p.color = hex(0xe0e0e0);
            b.ball(vec3(-1.6, 5.2, 0.9), vec3(1.7, 1.4, 1.7), 6, 3, false);
        }
        Model::TreeFar => {
            b.p = paint(0xf8f8f8).tinted();
            b.lathe(Vec3::ZERO, 5, &[(2.5, 0.6), (5.8, 2.9), (9.6, 0.5)], false);
        }
        Model::Pine => {
            b.p = paint(0x6a4630);
            b.lathe(Vec3::ZERO, 5, &[(0.0, 0.5), (3.0, 0.4)], false);
            for (i, (y, r, h)) in [(2.0, 3.0, 4.6), (5.0, 2.3, 4.2), (8.0, 1.6, 4.4)].into_iter().enumerate() {
                b.p = paint([0xd4d4d4, 0xececec, 0xffffff][i]).tinted();
                b.lathe(vec3(0.0, y, 0.0), 7, &[(-0.5, r * 0.75), (0.0, r), (h, 0.02)], false);
            }
        }
        Model::PineFar => {
            b.p = paint(0xeeeeee).tinted();
            b.lathe(Vec3::ZERO, 5, &[(1.4, 2.6), (12.2, 0.02)], false);
        }
        Model::Palm => {
            b.p = paint(0xa07a50);
            let bend = |y: f32| vec3(y * y * 0.018, y, 0.0);
            for i in 0..4 {
                let y = i as f32 * 2.4;
                b.loft(&[circle(bend(y), 0.42, 5), circle(bend(y + 2.4), 0.3, 5)], false, false);
            }
            b.p = paint(0xffffff).tinted();
            let top = bend(9.6);
            for i in 0..8 {
                let a = i as f32 / 8.0 * TAU;
                let (d, side) = (vec3(a.cos(), 0.0, a.sin()), vec3(-a.sin(), 0.0, a.cos()));
                let leaf = |t: f32, w: f32| {
                    let c = top + d * t * 4.6 + Vec3::Y * (1.1 * (t * 2.6).sin() - t * t * 1.9);
                    vec![c - side * w - Vec3::Y * w * 0.5, c + Vec3::Y * 0.12, c + side * w - Vec3::Y * w * 0.5, c - Vec3::Y * 0.1]
                };
                b.loft(&[leaf(0.0, 0.15), leaf(0.4, 0.75), leaf(1.0, 0.05)], false, false);
            }
        }
        Model::Cactus => {
            b.p = paint(0xf0f0f0).tinted();
            b.lathe(Vec3::ZERO, 7, &[(0.0, 0.8), (6.5, 0.95), (7.8, 0.35)], false);
            for (d, y, h) in [(1.0, 2.8, 3.2), (-1.0, 3.8, 2.4)] {
                b.cuboid(vec3(d * 1.4, y, 0.0), vec3(0.9, 0.42, 0.42));
                b.lathe(vec3(d * 2.2, y - 0.4, 0.0), 6, &[(0.0, 0.5), (h, 0.55), (h + 0.6, 0.2)], false);
            }
        }
        Model::Crystal => {
            b.p = paint(0xffffff).tinted().glow(0.35).gloss(0.8);
            for (x, z, lean, h, r) in [(0.0, 0.0, 0.05, 9.0, 1.3), (1.4, 0.5, -0.35, 5.5, 0.8), (-1.3, 0.7, 0.4, 6.0, 0.9), (0.2, -1.3, 0.15, 4.5, 0.7)] {
                b.at = Affine3A::from_rotation_translation(Quat::from_rotation_z(lean), vec3(x, 0.0, z));
                b.lathe(Vec3::ZERO, 5, &[(-0.5, r * 0.7), (h * 0.7, r), (h, 0.02)], false);
            }
        }
        Model::Rock => {
            b.p = paint(0xffffff).tinted();
            b.ball(vec3(0.0, 0.6, 0.0), vec3(2.7, 1.9, 2.2), 6, 4, false);
            b.ball(vec3(2.0, 0.2, 1.0), vec3(1.3, 1.1, 1.5), 5, 3, false);
        }
        // Buildings are one unit wide to each side and one unit high; they get stretched.
        Model::Tower => {
            b.p = paint(0xb8c4d8).windows().gloss(0.5);
            b.cuboid(vec3(0.0, 0.3, 0.0), vec3(0.95, 0.3, 0.95));
            b.p = paint(0xd2dcec).windows().gloss(0.5);
            b.cuboid(vec3(0.0, 0.7, 0.0), vec3(0.72, 0.18, 0.72));
            b.p = paint(0xffffff).tinted().glow(0.9);
            b.cuboid(vec3(0.0, 0.602, 0.0), vec3(0.98, 0.006, 0.98));
            b.cuboid(vec3(0.0, 0.884, 0.0), vec3(0.75, 0.006, 0.75));
            b.p = paint(0x8894aa);
            b.lathe(Vec3::ZERO, 6, &[(0.88, 0.3), (0.93, 0.25), (0.935, 0.05), (1.12, 0.01)], false);
        }
        // A small house, its roof along z
        Model::House | Model::HouseFar => {
            b.p = paint(0xe8dcc4);
            b.cuboid(vec3(0.0, 1.8, 0.0), vec3(3.2, 2.8, 4.4));
            let gable = |z: f32| vec![vec3(-3.2, 4.6, z), vec3(3.2, 4.6, z), vec3(0.0, 7.4, z)];
            b.loft(&[gable(-4.4), gable(4.4)], false, true);
            b.p = paint(0xffffff).tinted();
            for d in [-1.0, 1.0] {
                let slab = |z: f32| vec![vec3(d * 4.0, 4.0, z), vec3(d * 4.0, 4.5, z), vec3(0.0, 8.0, z), vec3(0.0, 7.4, z)];
                b.loft(&[slab(-5.0), slab(5.0)], false, true);
            }
            if model == Model::House {
                b.p = paint(0x8a7a6c);
                b.cuboid(vec3(1.6, 7.2, 2.4), vec3(0.45, 1.5, 0.45));
                b.p = paint(0x6a4a34);
                b.cuboid(vec3(0.0, 0.8, 4.4), vec3(0.7, 1.4, 0.12));
                b.p = paint(0xffc060).glow(0.55);
                for z in [-2.4, 0.0, 2.4] {
                    b.cuboid(vec3(0.0, 2.6, z), vec3(3.28, 0.7, 0.55));
                }
            }
        }
        // One arch of a stone bridge, ten long in x; the water is at the bottom
        Model::Arch => {
            b.p = paint(0xffffff).tinted();
            b.cuboid(vec3(0.0, 9.0, 0.0), vec3(5.0, 1.0, 2.6));
            b.cuboid(vec3(0.0, 10.5, 2.4), vec3(5.0, 0.5, 0.25));
            b.cuboid(vec3(0.0, 10.5, -2.4), vec3(5.0, 0.5, 0.25));
            for d in [-1.0, 1.0] {
                b.cuboid(vec3(d * 4.4, 3.0, 0.0), vec3(0.6, 5.2, 2.3));
                b.cuboid(vec3(d * 3.3, 6.9, 0.0), vec3(0.6, 1.2, 2.3));
                b.cuboid(vec3(d * 2.2, 7.6, 0.0), vec3(0.6, 0.5, 2.3));
            }
        }
        // A natural arch over the whole route; the opening is the one of `ROCK` in map.rs
        Model::RockArch => {
            let r = &crate::map::ROCK;
            let shake = |i: usize, j: usize| ((i * 37 + j * 101) as f32 * 0.618).fract();
            // One leg up, over the top and down the other
            const N: usize = 30;
            const M: usize = 11;
            let ring = |i: usize| -> Vec<Vec3> {
                let a = i as f32 / N as f32 * PI;
                let (c, h) = (a.cos(), a.sin());
                let (side, low) = (c.signum() * c.abs().sqrt(), if i == 0 || i == N { -22.0 } else { 0.0 });
                let inner = vec3(r.half * side, r.top * h + low, 0.0);
                let outer = vec3(r.wide * side, r.high * h + low, 0.0);
                // Thick and thin places, a hump on one shoulder and wide feet
                let bulk = 1.0 + 0.20 * (a * 5.0 + 0.8).sin().max(-0.4) + 0.42 * (-(a - 2.05).powi(2) * 9.0).exp() + 0.9 * (1.0 - h).powi(3) + 0.16 * (shake(i, 1) - 0.4);
                (0..M)
                    .map(|j| {
                        let b = j as f32 / M as f32 * 2.0 * PI;
                        // Rough outside, but nothing reaches into the opening
                        let out = b.cos() * 0.5 + 0.5;
                        let out = if out > 0.2 { out * bulk * (0.90 + 0.22 * shake(i, j + 2)) } else { out };
                        let deep = r.deep * (0.85 + 0.35 * (bulk - 1.0)) * (0.80 + 0.40 * shake(i + 5, j + 3));
                        inner.lerp(outer, out) + Vec3::Z * b.sin() * deep
                    })
                    .collect()
            };
            for i in 0..N {
                // Layers of rock at the same heights on both legs, like the walls
                let y = r.high * ((i as f32 + 0.5) / N as f32 * PI).sin();
                b.p = paint(if (y / 8.0 + 0.6 * (y / 23.0).sin()).sin() > 0.1 { 0xd6cac0 } else { 0xffffff }).tinted();
                b.loft(&[ring(i), ring(i + 1)], false, false);
            }
        }
        // One arch of a high stone bridge, with half a pier at both ends
        Model::Span => {
            let r = &crate::map::BRIDGE;
            b.p = paint(0xffffff).tinted();
            let deck = r.high - 6.0;
            let cut = |x: f32| vec![vec3(x, r.open(x), -r.deep), vec3(x, deck, -r.deep), vec3(x, deck, r.deep), vec3(x, r.open(x), r.deep)];
            let cuts: Vec<Vec<Vec3>> = (0..=14).map(|i| cut(-(i as f32 / 14.0 * PI).cos() * r.half * 0.999)).collect();
            b.loft(&cuts, false, false);
            b.both(|b| {
                b.cuboid(vec3((r.half + r.wide) / 2.0, (deck - 30.0) / 2.0, 0.0), vec3((r.wide - r.half) / 2.0, (deck + 30.0) / 2.0, r.deep));
            });
            b.p = paint(0xd4ccc4).tinted();
            b.both(|b| {
                // Buttresses, and a band where the arch begins
                b.cuboid(vec3(r.wide - 1.6, 10.0, 0.0), vec3(1.6, 40.0, r.deep + 2.4));
                b.cuboid(vec3((r.half + r.wide) / 2.0, r.spring, 0.0), vec3((r.wide - r.half) / 2.0, 1.2, r.deep + 0.9));
            });
            b.cuboid(vec3(0.0, deck + 1.0, 0.0), vec3(r.wide, 1.0, r.deep + 1.4));
            for d in [-1.0, 1.0] {
                b.cuboid(vec3(0.0, deck + 3.6, d * (r.deep + 0.8)), vec3(r.wide, 1.6, 0.5));
            }
        }
        Model::Boat => {
            b.p = paint(0x9a5a34);
            b.hull(0.0, 6, 0.8, &[(-5.5, 0.2, 0.3, 1.1), (-2.0, 1.5, 0.9, 0.5), (3.0, 1.6, 0.9, 0.5), (4.6, 1.2, 0.8, 0.6)], false);
            b.p = paint(0x6a4a34);
            b.lathe(vec3(0.0, 0.6, -0.6), 5, &[(0.0, 0.14), (11.0, 0.07)], false);
            b.p = paint(0xffffff).tinted();
            b.blade((vec3(0.0, 2.0, -0.3), vec3(0.6, 2.0, 4.4), 0.08), (vec3(0.0, 10.8, -0.4), vec3(0.1, 10.8, 0.1), 0.05));
            b.blade((vec3(0.0, 1.8, -5.0), vec3(0.4, 1.8, -1.0), 0.06), (vec3(0.0, 9.6, -0.9), vec3(0.0, 9.6, -0.8), 0.04));
        }
        // Wings raised; the height of the instance flaps them
        Model::Bird => {
            b.p = paint(0xffffff).tinted();
            b.ball(Vec3::ZERO, vec3(0.13, 0.12, 0.5), 5, 3, false);
            b.both(|b| b.blade((vec3(0.1, 0.0, -0.22), vec3(0.1, 0.0, 0.22), 0.03), (vec3(1.15, 0.55, 0.05), vec3(1.15, 0.55, 0.2), 0.02)));
        }
        // Gets narrower in steps, with ribs up the walls
        Model::Steps | Model::StepsFar => {
            for (i, (low, high, r)) in [(0.0, 0.34, 0.95), (0.34, 0.6, 0.75), (0.6, 0.79, 0.55), (0.79, 0.91, 0.34)].into_iter().enumerate() {
                let (mid, half) = ((low + high) / 2.0, (high - low) / 2.0);
                b.p = paint([0xc8ccd8, 0xd4d8e2, 0xdee2ea, 0xe8ecf2][i]).windows().gloss(0.4);
                b.cuboid(vec3(0.0, mid, 0.0), vec3(r, half, r));
                b.p = paint(0x7c88a0).gloss(0.4);
                for &k in if model == Model::Steps { &[-0.5, 0.0, 0.5][..] } else { &[] } {
                    for side in [-1.0, 1.0] {
                        b.cuboid(vec3(k * r, mid + 0.008, side * r), vec3(0.035, half, 0.035));
                        b.cuboid(vec3(side * r, mid + 0.008, k * r), vec3(0.035, half, 0.035));
                    }
                }
                b.p = if i % 2 == 0 { paint(0xffffff).tinted().glow(0.9) } else { paint(0x8894aa) };
                b.cuboid(vec3(0.0, high, 0.0), vec3(r * 1.03, 0.005, r * 1.03));
            }
            b.p = paint(0x9fb0cc).gloss(0.7);
            b.lathe(Vec3::ZERO, 6, &[(0.91, 0.2), (0.96, 0.1), (1.14, 0.01)], false);
        }
        // Two towers on one base, joined by bridges
        Model::Twin | Model::TwinFar => {
            b.p = paint(0x9aa8c0).windows().gloss(0.4);
            b.cuboid(vec3(0.0, 0.05, 0.0), vec3(0.98, 0.05, 0.98));
            for (x, high) in [(-0.52, 0.96), (0.52, 0.8)] {
                b.p = paint(0xb4c4dc).windows().gloss(0.7);
                b.cuboid(vec3(x, high / 2.0, 0.0), vec3(0.4, high / 2.0, 0.74));
                b.p = paint(0xffffff).tinted().glow(0.9);
                b.cuboid(vec3(x, high, 0.0), vec3(0.42, 0.005, 0.76));
                b.cuboid(vec3(x * 1.79, high / 2.0, 0.0), vec3(0.015, high / 2.0, 0.05));
                if model == Model::TwinFar {
                    continue;
                }
                b.p = paint(0x707c94);
                b.cuboid(vec3(x, high + 0.015, 0.25), vec3(0.22, 0.015, 0.25));
                b.lathe(vec3(x, high, -0.4), 5, &[(0.0, 0.035), (0.13, 0.01)], false);
            }
            for y in [0.36, 0.62] {
                b.p = paint(0xdfe8f4).windows().gloss(0.6);
                b.cuboid(vec3(0.0, y, 0.0), vec3(0.14, 0.022, 0.3));
                b.p = paint(0xffffff).tinted().glow(1.0);
                b.cuboid(vec3(0.0, y - 0.025, 0.0), vec3(0.14, 0.003, 0.32));
            }
        }
        // Round, with balconies and a landing place on the roof
        Model::Drum | Model::DrumFar => {
            b.p = paint(0xc4d0e0).windows().gloss(0.6);
            b.lathe(Vec3::ZERO, 10, &[(0.0, 0.8), (0.7, 0.8)], false);
            b.p = paint(0xa8b8d0).windows().gloss(0.7);
            b.lathe(Vec3::ZERO, 10, &[(0.7, 0.62), (0.93, 0.62)], false);
            for (i, y) in [0.14, 0.28, 0.42, 0.56, 0.7].into_iter().enumerate() {
                // From afar only the shining ones are seen
                if i % 2 == 1 && model == Model::DrumFar {
                    continue;
                }
                b.p = if i % 2 == 0 { paint(0xffffff).tinted().glow(0.8) } else { paint(0x7f8ca6) };
                b.lathe(Vec3::ZERO, 10, &[(y - 0.006, 0.84), (y, 0.94), (y + 0.006, 0.94)], false);
            }
            b.p = paint(0x66728a);
            b.lathe(Vec3::ZERO, 12, &[(0.93, 0.5), (0.96, 0.86), (0.97, 0.86)], false);
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.lathe(Vec3::ZERO, 12, &[(0.963, 0.88), (0.968, 0.88)], false);
            b.lathe(Vec3::ZERO, 8, &[(0.97, 0.3), (0.973, 0.3)], false);
        }
        // Four blocks of different height side by side, with things on their roofs
        Model::Cluster | Model::ClusterFar => {
            for (i, (x, z, high, r)) in [(-0.44, -0.4, 0.95, 0.5), (0.46, -0.46, 0.7, 0.46), (0.42, 0.44, 0.84, 0.44), (-0.5, 0.5, 0.52, 0.42)].into_iter().enumerate() {
                b.p = paint([0xc0ccde, 0xd8dee8, 0xa4b4cc, 0xccd4e0][i]).windows().gloss(0.5);
                b.cuboid(vec3(x, high / 2.0, z), vec3(r, high / 2.0, r));
                b.p = if i == 0 || i == 3 { paint(0xffffff).tinted().glow(0.9) } else { paint(0x8894aa) };
                b.cuboid(vec3(x, high, z), vec3(r * 1.04, 0.005, r * 1.04));
                if model == Model::ClusterFar {
                    continue;
                }
                b.p = paint(0x6c7890);
                b.cuboid(vec3(x - 0.12, high + 0.014, z), vec3(0.16, 0.014, 0.2));
                b.lathe(vec3(x + 0.2, high, z + 0.12), 6, &[(0.0, 0.1), (0.035, 0.1), (0.045, 0.03)], false);
            }
            b.lathe(vec3(-0.44, 0.95, -0.4), 5, &[(0.0, 0.04), (0.15, 0.008)], false);
        }
        // Rooms that stick out half way up, and an open frame on top
        Model::Crown => {
            b.p = paint(0xaebcd4).windows().gloss(0.7);
            b.cuboid(vec3(0.0, 0.42, 0.0), vec3(0.72, 0.42, 0.72));
            b.p = paint(0xe0e6f0).windows().gloss(0.4);
            b.cuboid(vec3(0.0, 0.05, 0.0), vec3(0.95, 0.05, 0.95));
            b.cuboid(vec3(0.16, 0.38, 0.0), vec3(0.78, 0.05, 0.5));
            b.cuboid(vec3(0.0, 0.6, -0.16), vec3(0.5, 0.05, 0.78));
            b.p = paint(0x76839c).gloss(0.5);
            for (x, z) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                b.cuboid(vec3(x * 0.72, 0.49, z * 0.72), vec3(0.06, 0.49, 0.06));
            }
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.cuboid(vec3(0.0, 0.87, 0.0), vec3(0.3, 0.03, 0.3));
            for d in [-0.72, 0.72] {
                b.cuboid(vec3(d, 0.985, 0.0), vec3(0.07, 0.007, 0.79));
                b.cuboid(vec3(0.0, 0.985, d), vec3(0.65, 0.007, 0.07));
            }
        }
        Model::Needle => {
            b.p = paint(0xdfe8f4).windows().gloss(0.6);
            b.lathe(Vec3::ZERO, 12, &[(0.0, 0.62), (0.08, 0.4), (0.55, 0.22), (0.66, 0.26)], true);
            b.p = paint(0x9fb0cc).windows().gloss(0.7);
            b.lathe(Vec3::ZERO, 16, &[(0.64, 0.25), (0.69, 0.95), (0.72, 0.95), (0.77, 0.3)], false);
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.lathe(Vec3::ZERO, 16, &[(0.697, 0.97), (0.713, 0.97)], false);
            b.p = paint(0xc8d4e8).gloss(0.5);
            b.lathe(Vec3::ZERO, 8, &[(0.76, 0.28), (0.82, 0.1), (1.0, 0.01)], false);
        }
        Model::Twist => {
            b.p = paint(0xa8bcd8).windows().gloss(0.8);
            let ring = |i: usize| -> Vec<Vec3> {
                let y = i as f32 / 10.0;
                (0..4)
                    .map(|j| {
                        let a = j as f32 / 4.0 * TAU + y * 1.7;
                        let r = 1.0 - 0.35 * y;
                        vec3(a.cos() * r, y * 0.97, a.sin() * r)
                    })
                    .collect()
            };
            b.loft(&(0..=10).map(ring).collect::<Vec<_>>(), false, true);
            b.p = paint(0xffffff).tinted().glow(0.9);
            for j in 0..4 {
                let edge = |i: usize| circle(ring(i)[j], 0.035, 4);
                b.loft(&(0..=10).map(edge).collect::<Vec<_>>(), false, false);
            }
        }
        Model::Saucer => {
            b.p = paint(0xcfd8e8).windows().gloss(0.4);
            b.lathe(Vec3::ZERO, 10, &[(0.0, 0.5), (0.1, 0.26), (0.8, 0.22), (0.86, 0.4)], true);
            b.p = paint(0x93a3be).gloss(0.6);
            b.lathe(Vec3::ZERO, 18, &[(0.84, 0.35), (0.92, 1.0), (0.94, 1.0), (0.95, 0.85)], false);
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.lathe(Vec3::ZERO, 18, &[(0.923, 1.02), (0.936, 1.02)], false);
            b.p = paint(0x90d8f0).gloss(1.0).glow(0.25);
            b.ball(vec3(0.0, 0.94, 0.0), vec3(0.62, 0.13, 0.62), 12, 6, true);
        }
        Model::Pyramid => {
            b.p = paint(0x8fa4c8).windows().gloss(0.7);
            let ring = |y: f32, r: f32| vec![vec3(-r, y, -r), vec3(r, y, -r), vec3(r, y, r), vec3(-r, y, r)];
            b.loft(&[ring(0.0, 1.0), ring(0.6, 0.5)], false, true);
            b.loft(&[ring(0.64, 0.46), ring(1.0, 0.14)], false, true);
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.loft(&[ring(0.6, 0.47), ring(0.64, 0.45)], false, false);
            b.cuboid(vec3(0.0, 1.01, 0.0), vec3(0.15, 0.012, 0.15));
        }
        Model::Dome => {
            b.p = paint(0xc4ccdc).gloss(0.3);
            b.lathe(Vec3::ZERO, 20, &[(0.0, 1.0), (0.2, 0.97), (0.22, 0.9)], false);
            b.p = paint(0xffffff).tinted().glow(0.9);
            b.lathe(Vec3::ZERO, 20, &[(0.2, 0.985), (0.225, 0.985)], false);
            b.p = paint(0x86c8e8).gloss(1.0).glow(0.18).windows();
            b.ball(vec3(0.0, 0.18, 0.0), vec3(0.88, 0.75, 0.88), 16, 10, false);
        }
        Model::Fighter => fighter(&mut b),
        Model::Flame => {
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.hull(0.0, 8, 1.0, &[(0.0, 0.42, 0.42, 0.0), (0.5, 0.5, 0.5, 0.0), (4.0, 0.02, 0.02, 0.0)], true);
        }
        Model::Raider => {
            let dark = paint(0x4a3a5c).gloss(0.6);
            b.p = dark;
            b.hull(0.0, 6, 1.0, &[(-6.0, 0.1, 0.08, -0.2), (-3.0, 0.8, 0.5, 0.0), (1.5, 1.4, 0.9, 0.1), (4.0, 0.8, 0.5, 0.1)], false);
            b.p = paint(0xff4030).glow(0.8);
            b.hull(0.0, 6, 1.0, &[(-3.0, 0.2, 0.2, 0.4), (-1.2, 0.45, 0.4, 0.65), (0.8, 0.2, 0.2, 0.8)], false);
            b.both(|b| {
                b.p = paint(0x8c2f3c).gloss(0.5);
                // Swept forwards, like claws
                b.blade((vec3(1.0, 0.0, -0.5), vec3(1.0, 0.0, 3.6), 0.3), (vec3(4.6, 1.0, -2.2), vec3(4.6, 1.0, 0.4), 0.15));
                b.p = dark;
                b.blade((vec3(4.6, 1.0, -2.2), vec3(4.6, 1.0, 0.4), 0.16), (vec3(5.2, -1.2, -5.4), vec3(5.2, -1.2, -4.0), 0.05));
                b.p = paint(0xff7030).glow(1.0);
                b.hull(0.9, 6, 1.0, &[(3.4, 0.5, 0.4, 0.1), (4.3, 0.35, 0.3, 0.1)], false);
            });
        }
        Model::Drone => {
            b.p = paint(0x5a6478).gloss(0.6);
            b.ball(Vec3::ZERO, vec3(1.7, 1.5, 1.7), 10, 6, false);
            b.p = paint(0xff3a28).glow(1.0);
            b.ball(vec3(0.0, 0.0, 1.2), Vec3::splat(0.75), 8, 6, true);
            b.p = paint(0xe0a030).gloss(0.4);
            b.at = Affine3A::from_rotation_x(PI / 2.0);
            b.torus(Vec3::ZERO, 2.9, 0.32, 18, 6);
            b.at = Affine3A::IDENTITY;
            b.p = paint(0x8a94a8);
            b.cuboid(Vec3::ZERO, vec3(2.8, 0.18, 0.25));
            b.cuboid(Vec3::ZERO, vec3(0.25, 0.18, 2.8));
        }
        Model::Turret => {
            b.p = paint(0x69748a).gloss(0.3);
            b.lathe(Vec3::ZERO, 8, &[(-9.0, 4.0), (0.0, 3.6), (2.0, 2.6), (2.2, 2.0)], false);
            b.p = paint(0xb8483a).gloss(0.4);
            b.ball(vec3(0.0, 3.2, 0.0), vec3(2.3, 1.8, 2.3), 10, 6, false);
            b.p = paint(0xffa030).glow(1.0);
            b.cuboid(vec3(0.0, 3.8, 1.9), vec3(0.7, 0.22, 0.3));
            b.p = paint(0x3c4458).gloss(0.6);
            for x in [-1.1, 1.1] {
                b.at = Affine3A::from_rotation_translation(Quat::from_rotation_x(1.25), vec3(x, 3.4, 0.6));
                b.lathe(Vec3::ZERO, 6, &[(0.0, 0.4), (4.6, 0.28), (4.7, 0.42), (5.4, 0.42)], false);
            }
        }
        Model::Launcher => {
            b.p = paint(0x5c6780).gloss(0.3);
            b.lathe(Vec3::ZERO, 8, &[(-6.0, 6.5), (1.0, 6.0), (3.0, 4.2)], false);
            b.p = paint(0x7d879c).gloss(0.4);
            b.lathe(Vec3::ZERO, 8, &[(3.0, 2.4), (9.0, 1.7)], false);
            b.p = paint(0xff40a0).glow(1.0);
            b.lathe(Vec3::ZERO, 8, &[(3.0, 4.3), (3.5, 4.1)], false);
            // Two boxes of tubes facing the player, tilted up
            for x in [-3.6, 3.6] {
                b.at = Affine3A::from_rotation_translation(Quat::from_rotation_x(-0.45), vec3(x, 10.0, 0.0));
                b.p = paint(0xa83a50).gloss(0.4);
                b.cuboid(Vec3::ZERO, vec3(2.1, 1.9, 3.6));
                b.p = paint(0xffb040).glow(0.9);
                for (tx, ty) in [(-1.0, -0.9), (1.0, -0.9), (-1.0, 0.9), (1.0, 0.9)] {
                    b.cuboid(vec3(tx, ty, 3.6), vec3(0.6, 0.55, 0.15));
                }
            }
            b.at = Affine3A::from_translation(vec3(0.0, 12.0, 0.0));
            b.p = paint(0xd8dee8);
            b.lathe(Vec3::ZERO, 10, &[(-3.0, 0.7), (0.0, 0.6), (1.2, 3.0), (1.5, 3.0)], false);
            b.p = paint(0xff40a0).glow(1.0);
            b.ball(vec3(0.0, 3.2, 0.0), Vec3::splat(0.6), 6, 4, true);
        }
        Model::Battleship => battleship(&mut b),
        // A cone of light from the origin along -z, one long and one wide
        Model::Beam => {
            b.p = paint(0xffffff).tinted();
            let ring = |z: f32| (0..20).map(|i| vec3((i as f32 / 20.0 * TAU).cos() * -z, (i as f32 / 20.0 * TAU).sin() * -z, z)).collect::<Vec<_>>();
            b.loft(&[ring(-0.02), ring(-0.5), ring(-1.0)], true, false);
        }
        Model::Mine => {
            b.p = paint(0x4c5468).gloss(0.5);
            b.ball(Vec3::ZERO, Vec3::splat(1.9), 10, 6, false);
            b.p = paint(0xffc030).glow(0.9);
            for d in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
                b.at = Affine3A::from_quat(Quat::from_rotation_arc(Vec3::Y, d));
                b.lathe(Vec3::ZERO, 5, &[(1.6, 0.45), (3.0, 0.03)], false);
            }
        }
        Model::Missile => {
            b.p = paint(0xf0f2f6).gloss(0.5);
            b.hull(0.0, 8, 1.0, &[(-2.0, 0.02, 0.02, 0.0), (-1.3, 0.26, 0.26, 0.0), (1.6, 0.26, 0.26, 0.0)], false);
            b.p = paint(0xe05030);
            for i in 0..4 {
                let a = (i as f32 + 0.5) * PI / 2.0;
                let d = vec3(a.cos(), a.sin(), 0.0);
                b.blade((d * 0.2 + Vec3::Z * 0.6, d * 0.2 + Vec3::Z * 1.7, 0.05), (d * 0.9 + Vec3::Z * 1.4, d * 0.9 + Vec3::Z * 1.9, 0.02));
            }
        }
        Model::Bolt => {
            b.p = paint(0xffffff).tinted().glow(1.0);
            b.hull(0.0, 6, 1.0, &[(-3.4, 0.03, 0.03, 0.0), (-1.5, 0.2, 0.2, 0.0), (3.4, 0.05, 0.05, 0.0)], true);
        }
        Model::Ring => {
            b.p = paint(0xffffff).tinted().glow(0.8);
            b.torus(Vec3::ZERO, 9.0, 0.55, 32, 8);
            b.p = paint(0xd8e0f0).gloss(0.6);
            for i in 0..6 {
                b.at = Affine3A::from_rotation_z(i as f32 / 6.0 * TAU);
                b.cuboid(vec3(9.0, 0.0, 0.0), vec3(1.0, 1.3, 0.9));
            }
        }
        Model::Gate => {
            b.p = paint(0xd8e0ee).gloss(0.5);
            for i in 0..12 {
                b.at = Affine3A::from_rotation_z(i as f32 / 12.0 * TAU);
                b.cuboid(vec3(62.0, 0.0, 0.0), vec3(4.5, 12.0, 5.0));
            }
            b.at = Affine3A::IDENTITY;
            b.p = paint(0x60e8ff).glow(1.0);
            b.torus(Vec3::ZERO, 56.0, 1.3, 64, 8);
        }
        Model::Shard => {
            b.p = paint(0xffffff).tinted().gloss(0.4);
            b.blade((vec3(-0.6, 0.0, -0.8), vec3(-0.5, 0.0, 0.9), 0.12), (vec3(0.8, 0.2, -0.2), vec3(0.6, 0.1, 0.5), 0.05));
        }
        Model::Cross => {
            b.p = paint(0x50ff80).glow(0.7);
            b.cuboid(Vec3::ZERO, vec3(3.0, 0.95, 0.8));
            b.cuboid(Vec3::ZERO, vec3(0.95, 3.0, 0.8));
        }
        Model::Rocket => {
            b.at = Affine3A::from_scale_rotation_translation(Vec3::splat(2.0), Quat::from_rotation_x(PI / 2.0), Vec3::ZERO);
            b.p = paint(0xf4f6fa).gloss(0.5);
            b.hull(0.0, 8, 1.0, &[(-2.0, 0.02, 0.02, 0.0), (-1.2, 0.42, 0.42, 0.0), (1.3, 0.42, 0.42, 0.0)], false);
            b.p = paint(0x4090ff).glow(0.6);
            b.hull(0.0, 8, 1.0, &[(0.3, 0.46, 0.46, 0.0), (0.7, 0.46, 0.46, 0.0)], false);
            b.hull(0.0, 8, 1.0, &[(1.3, 0.3, 0.3, 0.0), (1.8, 0.5, 0.5, 0.0)], false);
        }
    }
    b.v
}

fn circle(c: Vec3, r: f32, n: usize) -> Vec<Vec3> {
    (0..n)
        .map(|i| {
            let a = vec2((i as f32 / n as f32 * TAU).cos(), (i as f32 / n as f32 * TAU).sin()) * r;
            c + vec3(a.x, 0.0, a.y)
        })
        .collect()
}

/// 300 long, 104 wide, about 70 high, drawn larger by `map::SHIP_SIZE`; `Enemy::gap` in game.rs knows the same parts.
/// An armoured hull with a head, two flight pods on arms and a block of engines.
fn battleship(b: &mut Builder) {
    let plate = paint(0x949db4).gloss(0.35);
    let hull = paint(0x555d78).gloss(0.35);
    let dark = paint(0x2a2e40).gloss(0.4);
    let red = paint(0xa8323c).gloss(0.4);
    let hot = paint(0xff5038).glow(1.0);
    let amber = paint(0xffb050).glow(0.9);

    // Core from bow to stern
    b.p = hull;
    b.hull(0.0, 8, 0.55, &[(-150.0, 9.0, 4.0, -2.0), (-140.0, 18.0, 9.0, -1.0), (-100.0, 24.0, 14.0, 0.0), (-88.0, 17.0, 10.0, 0.0)], false);
    b.hull(0.0, 8, 0.55, &[(-90.0, 13.0, 8.0, 0.0), (-58.0, 15.0, 10.0, 0.0)], false);
    b.hull(0.0, 8, 0.55, &[(-64.0, 18.0, 12.0, 0.0), (-50.0, 26.0, 18.0, 0.0), (44.0, 28.0, 20.0, 0.0), (62.0, 21.0, 14.0, 0.0)], false);
    b.hull(0.0, 8, 0.55, &[(58.0, 19.0, 13.0, 0.0), (72.0, 31.0, 19.0, 0.0), (108.0, 31.0, 19.0, 0.0), (120.0, 25.0, 15.0, 0.0)], false);

    // Ribs of armour with dark gaps between them
    b.p = plate;
    for i in 0..9 {
        let z = -52.0 + i as f32 * 11.0;
        let w = 27.5 + 2.0 * (i as f32 / 8.0);
        b.hull(0.0, 8, 0.5, &[(z, w - 1.5, w * 0.70 - 1.0, 0.0), (z + 1.5, w + 0.6, w * 0.72, 0.0), (z + 7.0, w + 0.6, w * 0.72, 0.0), (z + 8.0, w - 1.5, w * 0.70 - 1.0, 0.0)], false);
    }
    for (z, w, h) in [(-137.0, 19.5, 10.5), (-124.0, 22.0, 12.6), (-111.0, 24.5, 14.4)] {
        b.hull(0.0, 8, 0.5, &[(z, w, h, 0.0), (z + 9.0, w + 1.2, h + 0.9, 0.0)], false);
    }
    for z in [74.0, 86.0, 98.0] {
        b.hull(0.0, 8, 0.5, &[(z, 32.5, 20.2, 0.0), (z + 8.0, 32.5, 20.2, 0.0)], false);
    }
    // Heat glows in some of the gaps
    b.p = paint(0xff4a28).glow(0.9);
    for i in [1, 4, 7] {
        let z = -52.0 + i as f32 * 11.0 + 8.2;
        b.hull(0.0, 8, 0.5, &[(z, 28.2, 20.0, 0.0), (z + 1.6, 28.2, 20.0, 0.0)], false);
    }
    // A cleft bow like two jaws, with the main gun between them
    b.p = dark;
    b.hull(0.0, 8, 1.0, &[(-152.0, 3.4, 3.4, -5.0), (-120.0, 4.2, 4.2, -5.0)], false);
    b.p = paint(0xff3020).glow(1.0);
    b.hull(0.0, 8, 1.0, &[(-152.6, 2.4, 2.4, -5.0), (-151.8, 2.6, 2.6, -5.0)], false);
    // Tall fins swept back, above and below
    b.p = plate;
    b.blade((vec3(0.0, 18.0, 60.0), vec3(0.0, 18.0, 108.0), 2.6), (vec3(0.0, 42.0, 104.0), vec3(0.0, 42.0, 122.0), 0.8));
    b.blade((vec3(0.0, -17.0, 66.0), vec3(0.0, -17.0, 106.0), 2.6), (vec3(0.0, -30.0, 96.0), vec3(0.0, -30.0, 114.0), 0.8));
    b.p = red;
    b.blade((vec3(0.0, 36.0, 93.0), vec3(0.0, 36.0, 118.5), 1.35), (vec3(0.0, 42.4, 104.6), vec3(0.0, 42.4, 122.4), 0.9));
    // Masts behind the bridge
    b.p = dark;
    for (x, z, h) in [(0.0, 36.0, 13.0), (-3.0, 40.0, 8.0), (3.0, 40.0, 9.0)] {
        b.lathe(vec3(x, 28.0, z), 5, &[(0.0, 0.7), (h, 0.12)], false);
    }
    // Hatches, vents and boxes all over the armour; always the same ones
    let mut rng = Rng::new(7);
    for i in 0..170 {
        let up = if i % 2 == 0 { 1.0 } else { -1.0 };
        let (z, wide, y) = match i % 10 {
            0..=5 => (rng.range(-49.0, 42.0), 16.0, 20.4),
            6 | 7 => (rng.range(-134.0, -104.0), 12.0, 13.6),
            _ => (rng.range(76.0, 104.0), 17.0, 19.6),
        };
        b.p = [hull, dark, plate, plate, hull, red][rng.below(6)];
        let half = vec3(rng.range(0.8, 3.0), rng.range(0.5, 1.5), rng.range(0.8, 3.6));
        b.cuboid(vec3(rng.range(-wide, wide), y * up, z), half);
    }
    // Spine, bridge and red markings
    b.p = hull.windows();
    b.hull(0.0, 8, 0.35, &[(-46.0, 7.0, 3.0, 20.0), (-20.0, 9.0, 4.5, 21.0), (50.0, 9.0, 4.5, 22.0), (66.0, 6.0, 3.0, 19.0)], false);
    b.p = plate.windows();
    b.hull(0.0, 8, 0.45, &[(6.0, 4.0, 2.0, 26.5), (14.0, 6.5, 3.2, 26.8), (32.0, 6.0, 3.0, 26.5)], false);
    b.p = hot;
    b.cuboid(vec3(0.0, 27.6, 8.0), vec3(4.6, 0.5, 1.6));
    b.p = red;
    b.cuboid(vec3(0.0, 14.8, -118.0), vec3(5.0, 1.4, 16.0));
    b.cuboid(vec3(0.0, -14.8, -118.0), vec3(5.0, 1.0, 16.0));

    // The belly is what the player sees most: bays, lights and guns
    b.p = dark;
    b.cuboid(vec3(0.0, -20.6, -5.0), vec3(9.0, 1.6, 42.0));
    b.p = amber;
    for i in 0..7 {
        b.cuboid(vec3(0.0, -22.3, -40.0 + i as f32 * 12.0), vec3(6.0, 0.3, 1.2));
    }

    b.both(|b| {
        // Jaws, eyes and armour blades along the head
        b.p = plate;
        b.blade((vec3(9.0, 1.0, -146.0), vec3(20.0, 1.0, -112.0), 6.0), (vec3(11.0, -4.0, -152.0), vec3(27.0, -6.0, -110.0), 1.2));
        b.p = red;
        b.blade((vec3(20.0, 5.0, -132.0), vec3(24.0, 5.0, -96.0), 2.0), (vec3(33.0, 8.0, -104.0), vec3(33.0, 8.0, -90.0), 0.4));
        b.p = hot;
        b.cuboid(vec3(21.2, 4.2, -126.0), vec3(1.6, 0.6, 6.0));
        b.cuboid(vec3(12.0, 5.2, -143.2), vec3(4.0, 0.5, 2.0));
        // Spikes on the pods, big wings at the stern
        b.p = plate;
        b.blade((vec3(43.5, 2.0, -58.0), vec3(43.5, 2.0, -30.0), 3.0), (vec3(46.0, 1.0, -84.0), vec3(46.0, 1.0, -76.0), 0.4));
        b.blade((vec3(30.0, 4.0, 72.0), vec3(30.0, 4.0, 106.0), 2.4), (vec3(52.0, 15.0, 108.0), vec3(52.0, 15.0, 122.0), 0.6));
        b.p = red;
        b.blade((vec3(47.6, 12.8, 100.8), vec3(47.6, 12.8, 118.8), 1.1), (vec3(52.3, 15.2, 108.4), vec3(52.3, 15.2, 122.4), 0.7));
        // Missile tubes along the shoulders
        for i in 0..12 {
            let z = -44.0 + i as f32 * 7.4;
            b.p = dark;
            b.cuboid(vec3(23.0, 17.4, z), vec3(2.2, 1.4, 2.6));
            b.p = hot;
            b.cuboid(vec3(23.0, 18.9, z), vec3(1.2, 0.15, 1.4));
        }
        // Main batteries: three long barrels each
        for (z, up) in [(-26.0, 1.0), (22.0, 1.0), (-26.0, -1.0), (22.0, -1.0)] {
            b.p = plate;
            b.hull(13.0, 8, 0.6, &[(z - 5.0, 3.6, 1.8, 22.6 * up), (z - 2.0, 5.4, 2.8, 22.8 * up), (z + 5.0, 5.0, 2.6, 22.6 * up)], false);
            for d in [-2.6, 0.0, 2.6] {
                b.p = dark;
                b.hull(13.0 + d, 6, 1.0, &[(z - 19.0, 0.65, 0.65, 24.2 * up), (z - 4.0, 0.85, 0.85, 23.2 * up)], false);
                b.p = hot;
                b.hull(13.0 + d, 6, 1.0, &[(z - 19.4, 0.4, 0.4, 24.2 * up), (z - 18.9, 0.5, 0.5, 24.2 * up)], false);
            }
        }
        // Lit decks between the ribs
        b.p = hull.windows();
        b.cuboid(vec3(27.4, 0.0, -4.0), vec3(1.6, 4.4, 47.0));
        b.cuboid(vec3(12.6, 1.0, -74.0), vec3(1.6, 5.0, 12.0));
        // Arms and flight pod
        b.p = dark;
        for z in [-30.0, 2.0, 34.0] {
            b.cuboid(vec3(33.0, -2.0, z), vec3(8.0, 3.4, 6.0));
        }
        b.p = plate;
        b.hull(43.5, 8, 0.45, &[(-62.0, 6.6, 5.0, -2.0), (-54.0, 8.4, 7.4, -2.0), (52.0, 8.4, 7.4, -2.0), (60.0, 6.8, 5.4, -2.0)], false);
        b.p = dark;
        b.cuboid(vec3(43.5, -2.0, -61.8), vec3(5.4, 3.4, 0.6));
        b.p = amber;
        b.cuboid(vec3(43.5, -4.6, -62.3), vec3(4.8, 0.5, 0.4));
        b.p = hull.windows();
        b.cuboid(vec3(51.0, -2.0, -1.0), vec3(1.0, 3.0, 48.0));
        b.p = red;
        for z in [-44.0, -36.0] {
            b.hull(43.5, 8, 0.45, &[(z, 8.9, 7.9, -2.0), (z + 4.0, 8.9, 7.9, -2.0)], false);
        }
        // Engines
        for (x, y, size) in [(12.0, 9.0, 8.0), (12.0, -9.0, 8.0), (31.0, 0.0, 9.0)] {
            b.p = dark;
            b.hull(x, 10, 1.0, &[(100.0, size * 0.8, size * 0.8, y), (112.0, size, size, y), (130.0, size * 0.86, size * 0.86, y)], false);
            b.p = paint(0xffa040).glow(1.0);
            b.hull(x, 10, 1.0, &[(129.0, size * 0.72, size * 0.72, y), (134.0, size * 0.6, size * 0.6, y), (150.0, 0.3, 0.3, y)], true);
        }
        // Gun turrets above and below
        for z in [-122.0, -46.0, 2.0, 40.0, 90.0] {
            for up in [1.0, -1.0] {
                let (x, y) = if z < -100.0 { (11.0, 14.0) } else { (17.0, 20.0) };
                b.p = red;
                b.ball(vec3(x, y * up, z), vec3(3.4, 2.4, 3.4), 8, 4, false);
                b.p = dark;
                for d in [-1.1, 1.1] {
                    b.hull(x + d, 5, 1.0, &[(z - 10.0, 0.4, 0.4, (y + 2.0) * up), (z - 2.0, 0.6, 0.6, (y + 0.8) * up)], false);
                }
            }
        }
    });
}

/// About 14 long and 15 wide.
fn fighter(b: &mut Builder) {
    let white = paint(0xe9edf4).gloss(0.6);
    let grey = paint(0x8f9bb0).gloss(0.5);
    let dark = paint(0x343c50).gloss(0.5);
    let red = paint(0xf0592a).gloss(0.6);
    let light = paint(0x50d8ff).glow(1.0);

    b.p = white;
    let body = [(-6.6, 0.42, 0.30, -0.12), (-4.2, 0.85, 0.58, -0.02), (-1.6, 1.2, 0.82, 0.05), (1.6, 1.4, 0.9, 0.1), (4.2, 1.15, 0.72, 0.15), (5.4, 0.8, 0.5, 0.2)];
    b.hull(0.0, 10, 0.85, &body, true);
    b.p = red;
    b.hull(0.0, 10, 0.85, &[(-8.6, 0.05, 0.04, -0.2), (-7.6, 0.24, 0.17, -0.16), (-6.6, 0.42, 0.30, -0.12)], true);
    b.p = dark;
    b.hull(0.0, 8, 0.85, &[(5.4, 0.7, 0.42, 0.2), (5.9, 0.4, 0.2, 0.2)], false);
    // Canopy with a frame and a spine behind it
    b.p = paint(0x18345c).gloss(1.0).glow(0.05);
    b.hull(0.0, 12, 1.0, &[(-4.5, 0.12, 0.08, 0.5), (-3.5, 0.48, 0.42, 0.62), (-2.2, 0.66, 0.66, 0.74), (-0.9, 0.62, 0.62, 0.82), (0.2, 0.42, 0.42, 0.88)], true);
    b.p = grey;
    b.hull(0.0, 8, 0.8, &[(-0.5, 0.5, 0.5, 0.8), (1.2, 0.5, 0.45, 0.85), (4.6, 0.2, 0.2, 0.75)], false);
    b.p = light;
    b.cuboid(vec3(0.0, 1.31, 1.4), vec3(0.12, 0.03, 0.9));

    b.both(|b| {
        // Engines
        b.p = grey;
        b.hull(1.95, 10, 0.8, &[(-1.4, 0.62, 0.55, 0.0), (0.2, 0.82, 0.74, 0.05), (4.0, 0.84, 0.78, 0.1), (5.6, 0.66, 0.62, 0.1)], true);
        b.p = dark;
        b.hull(1.95, 10, 0.8, &[(-1.45, 0.5, 0.43, 0.0), (-1.3, 0.5, 0.43, 0.0)], false);
        b.hull(1.95, 10, 1.0, &[(5.5, 0.72, 0.68, 0.1), (6.4, 0.6, 0.56, 0.1)], false);
        b.p = light;
        b.hull(1.95, 10, 1.0, &[(6.3, 0.46, 0.43, 0.1), (6.46, 0.44, 0.41, 0.1)], false);
        b.p = red;
        b.hull(1.95, 10, 0.8, &[(1.4, 0.87, 0.80, 0.07), (2.0, 0.875, 0.81, 0.08)], false);

        // Main wing in three parts
        b.p = white;
        b.blade((vec3(1.6, 0.05, -2.4), vec3(1.6, 0.05, 4.6), 0.26), (vec3(4.4, -0.12, 0.9), vec3(4.4, -0.12, 4.7), 0.15));
        b.p = red;
        b.blade((vec3(4.4, -0.12, 0.9), vec3(4.4, -0.12, 4.7), 0.155), (vec3(5.5, -0.19, 2.2), vec3(5.5, -0.19, 4.75), 0.12));
        b.p = white;
        b.blade((vec3(5.5, -0.19, 2.2), vec3(5.5, -0.19, 4.75), 0.12), (vec3(7.1, -0.28, 4.1), vec3(7.1, -0.28, 5.0), 0.06));
        b.p = light;
        b.blade((vec3(2.8, 0.02, 4.55), vec3(2.8, 0.02, 4.85), 0.09), (vec3(6.6, -0.24, 4.7), vec3(6.6, -0.24, 4.95), 0.06));
        // Wing guns
        b.p = dark;
        b.hull(4.4, 6, 1.0, &[(-1.8, 0.1, 0.1, -0.35), (0.6, 0.13, 0.13, -0.35), (0.7, 0.28, 0.28, -0.32), (3.4, 0.24, 0.24, -0.3)], false);
        // Canards and fins
        b.p = red;
        b.blade((vec3(0.75, 0.05, -4.3), vec3(0.95, 0.05, -2.7), 0.09), (vec3(2.6, 0.22, -2.7), vec3(2.6, 0.22, -2.1), 0.03));
        b.p = white;
        b.blade((vec3(1.9, 0.75, 2.6), vec3(1.9, 0.75, 5.6), 0.14), (vec3(2.75, 2.5, 4.7), vec3(2.75, 2.5, 6.1), 0.07));
        b.p = red;
        b.blade((vec3(2.75, 2.5, 4.7), vec3(2.75, 2.5, 6.1), 0.075), (vec3(3.05, 3.1, 5.3), vec3(3.05, 3.1, 6.3), 0.04));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_clean() {
        for &m in MODELS {
            let v = build(m);
            assert!(!v.is_empty() && v.len() % 3 == 0, "{m:?}");
            for t in v.chunks(3) {
                let p = [0, 1, 2].map(|i| Vec3::from(t[i].pos));
                let n = [0, 1, 2].map(|i| Vec3::from(t[i].normal));
                let face = (p[1] - p[0]).cross(p[2] - p[0]);
                assert!(n.iter().all(|n| (n.length() - 1.0).abs() < 0.01), "{m:?} has a bad normal");
                // The light must come from the side the triangle faces
                assert!(face.dot(n[0] + n[1] + n[2]) > 0.0, "{m:?} has a normal pointing inwards");
            }
        }
    }
}

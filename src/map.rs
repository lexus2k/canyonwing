//! Builds a whole level before it starts: ground, rivers, seas, trees, cities, enemies.
//!
//! `s` is the distance flown; in the world it is -z. A canyon path is laid out first and
//! the mountains are raised around it, so there is always a way through.

use crate::level::{NEON, CEILING, Level, hex, levels};
use crate::mesh::Model;
use crate::util::{Noise, Rng, lerp, smoothstep};
use glam::{Quat, Vec3, vec3};
use std::sync::atomic::{AtomicU32, Ordering};

/// Distance between rows of ground points.
pub const ROW: f32 = 10.0;
/// Rows in one chunk.
pub const CHUNK: usize = 20;
pub const CHUNK_LEN: f32 = ROW * CHUNK as f32;
/// How far the camera sees.
pub const VIEW: f32 = 3200.0;
/// The ground starts this far behind the starting line.
pub const START: f32 = -400.0;
/// The player is held inside this half width.
pub const SIDE: f32 = 760.0;
pub const EDGE: f32 = 3500.0;
const FINE: f32 = 9.0;
const BLOCK: f32 = 70.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Hills,
    Canyon,
    Sea,
    City,
    Forest,
}
const ZONES: [Zone; 5] = [Zone::Hills, Zone::Canyon, Zone::Sea, Zone::City, Zone::Forest];

/// Mountains, hills, sea, trees, city, canyon width.
fn mix_of(z: Zone) -> [f32; 6] {
    match z {
        Zone::Hills => [0.22, 1.0, 0.0, 0.35, 0.0, 1.5],
        Zone::Canyon => [1.0, 0.6, 0.0, 0.25, 0.0, 1.0],
        Zone::Sea => [0.05, 0.4, 1.0, 0.25, 0.0, 1.7],
        Zone::City => [0.1, 0.1, 0.0, 0.04, 1.0, 1.15],
        Zone::Forest => [0.4, 0.9, 0.0, 1.0, 0.0, 1.35],
    }
}

/// The canyon at one row.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    pub x: f32,
    pub half: f32,
    /// Centre of the side canyon; the same as `x` where there is none.
    pub side: f32,
    pub river: f32,
    pub river_half: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Solid {
    /// Half width and height.
    Box(f32, f32),
    Round(f32, f32),
    /// An arch to fly through, and its size.
    Portal(&'static Opening, f32),
}

/// The shape of an arch: `half` the width and the height `top` of the opening, which narrows above
/// `spring`; then half the width, the height and half the depth of the whole.
#[derive(Debug)]
pub struct Opening {
    pub half: f32,
    pub spring: f32,
    pub top: f32,
    round: f32,
    pub wide: f32,
    pub high: f32,
    pub deep: f32,
}

pub const ROCK: Opening = Opening { half: 33.0, spring: 0.0, top: 102.0, round: 4.0, wide: 53.0, high: 132.0, deep: 13.0 };
pub const BRIDGE: Opening = Opening { half: 31.0, spring: 66.0, top: 96.0, round: 2.0, wide: 35.0, high: 108.0, deep: 6.0 };

impl Opening {
    /// Height of the opening at some place.
    pub fn open(&self, x: f32) -> f32 {
        let t = (x / self.half).abs().min(1.0);
        self.spring + (self.top - self.spring) * (1.0 - t.powf(self.round)).sqrt()
    }

    /// Whether a ball touches the stone; `p` is measured from the foot in the middle.
    fn hits(&self, p: Vec3, r: f32) -> bool {
        let x = p.x.abs();
        if x > self.wide + r || p.z.abs() > self.deep + r || p.y > self.high + r {
            return false;
        }
        // Rock is round outside as well
        if self.spring == 0.0 && p.y > r + self.high * (1.0 - ((x - r).max(0.0) / self.wide).powf(self.round)).max(0.0).sqrt() {
            return false;
        }
        x + r > self.half || p.y + r > self.open(x + r)
    }
}

/// An opening that counts when the fighter passes it.
#[derive(Clone, Copy, Debug)]
pub struct Portal {
    pub pos: Vec3,
    pub turn: f32,
    pub shape: &'static Opening,
    pub size: f32,
}

impl Portal {
    /// A place as seen from the arch, in the measure of its shape: across, up, towards the start.
    pub fn local(&self, p: Vec3) -> Vec3 {
        Quat::from_rotation_y(-self.turn) * (p - self.pos) / self.size
    }

    pub fn inside(&self, p: Vec3) -> bool {
        let p = self.local(p);
        p.x.abs() < self.shape.half && p.y < self.shape.open(p.x)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub model: Model,
    pub pos: Vec3,
    pub scale: Vec3,
    pub turn: f32,
    pub tint: Vec3,
    pub solid: Solid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Foe {
    Drone,
    Turret,
    Fighter,
    Mine,
    /// Sends homing missiles; guards cities.
    Launcher,
    /// A huge ship that slowly crosses the route.
    Battleship,
}

/// Battleships fly across the route. Half the length, height and width.
pub const SHIP: Vec3 = vec3(150.0 * SHIP_SIZE, 30.0 * SHIP_SIZE, 52.0 * SHIP_SIZE);
/// The model is 300 long.
pub const SHIP_SIZE: f32 = 1.45;
pub const SHIP_SPEED: f32 = 12.0;
/// Ships appear this far ahead, hidden by the haze.
pub const SHIP_SEEN: f32 = 3150.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gift {
    Shield,
    Missiles,
    Points,
}

/// A spot light on a city building.
#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub pos: Vec3,
    pub color: Vec3,
    /// Where it points on average; upwards for search lights.
    pub dir: Vec3,
    pub phase: f32,
}

/// A stream of lava or water that comes down a canyon wall and ends in the river.
#[derive(Clone, Copy, Debug)]
pub struct Fall {
    /// Distance along the route.
    pub s: f32,
    /// Which wall: -1 left, 1 right.
    pub side: f32,
    /// Lava, or water.
    pub hot: bool,
    /// How far from the river it begins, and where it ends.
    pub reach: f32,
    pub until: f32,
    /// Where it meets the water, and the foot of the wall.
    pub end: Vec3,
    pub foot: Vec3,
}

pub struct Map {
    pub level: usize,
    pub seed: u64,
    pub length: f32,
    /// Sideways position of each column; close together in the middle.
    pub xs: Vec<f32>,
    pub rows: usize,
    pub heights: Vec<f32>,
    /// Light reaching each point, city share.
    pub extra: Vec<[f32; 2]>,
    ways: Vec<Way>,
    pub zones: Vec<(f32, Zone)>,
    /// Objects per chunk.
    pub objects: Vec<Vec<Object>>,
    /// Sorted by distance.
    pub foes: Vec<(Foe, Vec3)>,
    /// Battleships, sorted: where they cross the route, and to which side (-1 left, 1 right).
    /// Apart from the others because they are seen from far away.
    pub ships: Vec<(Vec3, f32)>,
    pub gifts: Vec<(Gift, Vec3)>,
    pub lamps: Vec<Lamp>,
    pub falls: Vec<Fall>,
    /// Arches to fly through, sorted.
    pub portals: Vec<Portal>,
    /// Where birds sit, sorted.
    pub flocks: Vec<Vec3>,
    /// Bird's eye picture: one column per row of ground, `PICTURE` pixels high.
    pub picture: Vec<[u8; 4]>,
}

pub const PICTURE: usize = 128;
/// Half the width of ground shown in the picture.
pub const PICTURE_SIDE: f32 = 860.0;

fn columns() -> Vec<f32> {
    let mut right = vec![];
    let (mut x, mut step) = (0.0, FINE);
    while x < EDGE {
        x += step;
        if x > SIDE + 60.0 {
            step *= 1.05;
        }
        right.push(x);
    }
    right.iter().rev().map(|x| -x).chain([0.0]).chain(right.iter().copied()).collect()
}

/// Waterfalls drop from about this height; the shader knows it.
const CLIFF: f32 = 125.0;

impl Fall {
    /// How far the stream winds to the side at some place; the shader knows the same curve.
    pub fn wind(&self, p: Vec3) -> f32 {
        if !self.hot {
            // Winds down the slope above and falls straight from the cliff
            return (p.y.max(CLIFF) / 31.0 + self.s * 0.7).sin() * 5.0;
        }
        let down = p.y + p.x * self.side;
        (down / 23.0 + self.s * 0.7).sin() * 7.0 + (down / 9.7 + self.s * 1.3).sin() * 2.2
    }
}

/// Streets and blocks are bent: from the ground to an even grid. The shader does the same.
fn grid(x: f32, s: f32) -> (f32, f32) {
    (x + bend(s), s + 22.0 * (x / 170.0).sin())
}

fn bend(s: f32) -> f32 {
    24.0 * (s / 190.0).sin() + 10.0 * (s / 83.0 + 1.0).sin()
}

/// And back.
fn ungrid(u: f32, v: f32) -> (f32, f32) {
    let (mut x, mut s) = (u, v);
    for _ in 0..12 {
        (x, s) = (u - bend(s), v - 22.0 * (x / 170.0).sin());
    }
    (x, s)
}

/// The same numbers as `hash` in the shaders.
fn hash(x: f32, y: f32) -> f32 {
    let (a, b) = ((x * 0.1031).rem_euclid(1.0), (y * 0.1130).rem_euclid(1.0));
    let d = a * (b + 33.33) + b * (a + 33.33);
    let (a, b) = (a + d, b + d);
    ((a + b) * a * 7.13).rem_euclid(1.0)
}

/// Blocks of the city without houses.
fn park(i: i32, j: i32) -> bool {
    hash(i as f32 + 0.5, j as f32 + 0.5) < 0.16
}

/// Which colour of `NEON` a place in the even grid has: quarters of five by five blocks.
fn quarter(u: f32, v: f32) -> usize {
    let size = 5.0 * BLOCK;
    ((u / size).floor() + 2.0 * (v / size).floor()).rem_euclid(4.0) as usize
}

impl Map {
    /// `progress` runs from 0 to 100.
    pub fn build(level: usize, seed: u64, progress: &AtomicU32) -> Map {
        let l = &levels()[level];
        let mut rng = Rng::new(seed.wrapping_mul(31).wrapping_add(level as u64));
        let noise = Noise(rng.next() as u32);
        let xs = columns();
        let rows = (((l.length + VIEW + 600.0 - START) / CHUNK_LEN).ceil() as usize) * CHUNK + 1;
        let zones = lay_zones(l, &mut rng);
        let mixes: Vec<[f32; 6]> = (0..rows).map(|r| zone_mix(&zones, START + r as f32 * ROW)).collect();
        let ways = lay_ways(l, &mut rng, &zones, &mixes);

        let mut heights = vec![0.0; rows * xs.len()];
        let mut extra = vec![[1.0, 0.0]; rows * xs.len()];
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let done = AtomicU32::new(0);
        let per = rows.div_ceil(threads);
        std::thread::scope(|scope| {
            for (t, (hs, es)) in heights.chunks_mut(per * xs.len()).zip(extra.chunks_mut(per * xs.len())).enumerate() {
                let (xs, ways, mixes, done) = (&xs, &ways, &mixes, &done);
                scope.spawn(move || {
                    for (i, (hs, es)) in hs.chunks_mut(xs.len()).zip(es.chunks_mut(xs.len())).enumerate() {
                        let r = t * per + i;
                        let s = START + r as f32 * ROW;
                        for (c, &x) in xs.iter().enumerate() {
                            hs[c] = ground(l, noise, &ways[r], &mixes[r], x, s);
                            es[c][1] = mixes[r][4] * (1.0 - smoothstep(820.0, 960.0, x.abs()));
                        }
                        progress.store(5 + done.fetch_add(1, Ordering::Relaxed) * 60 / rows as u32, Ordering::Relaxed);
                    }
                });
            }
        });

        let mut m = Map { level, seed, length: l.length, xs, rows, heights, extra, ways, zones, objects: vec![], foes: vec![], ships: vec![], gifts: vec![], lamps: vec![], falls: vec![], portals: vec![], flocks: vec![], picture: vec![] };
        m.pour(l);
        m.shade();
        progress.store(75, Ordering::Relaxed);
        m.objects = vec![vec![]; (rows - 1) / CHUNK];
        m.plant(l, noise, &mixes, &mut rng);
        m.drop_rocks(l);
        m.build_cities(l, &mixes, &mut rng);
        m.settle(l);
        progress.store(88, Ordering::Relaxed);
        m.place_foes(l, &mut rng);
        m.light_cities();
        m.raise_arches(l);
        m.paint(l);
        progress.store(100, Ordering::Relaxed);
        m
    }

    pub fn way(&self, s: f32) -> Way {
        let f = ((s - START) / ROW).clamp(0.0, (self.rows - 2) as f32);
        let (a, b, t) = (self.ways[f as usize], self.ways[f as usize + 1], f.fract());
        Way {
            x: lerp(a.x, b.x, t),
            half: lerp(a.half, b.half, t),
            side: lerp(a.side, b.side, t),
            river: lerp(a.river, b.river, t),
            river_half: lerp(a.river_half, b.river_half, t),
        }
    }

    /// Ground height, exactly on the drawn triangles.
    pub fn height(&self, x: f32, s: f32) -> f32 {
        let f = ((s - START) / ROW).clamp(0.0, self.rows as f32 - 1.001);
        let n = self.xs.len();
        let c = self.xs.partition_point(|&v| v <= x).clamp(1, n - 1) - 1;
        let u = ((x - self.xs[c]) / (self.xs[c + 1] - self.xs[c])).clamp(0.0, 1.0);
        let (r, v) = (f as usize, f.fract());
        let h = |r: usize, c: usize| self.heights[r * n + c];
        let (a, b, d, e) = (h(r, c), h(r, c + 1), h(r + 1, c), h(r + 1, c + 1));
        if u + v <= 1.0 { a + (b - a) * u + (d - a) * v } else { e + (d - e) * (1.0 - u) + (b - e) * (1.0 - v) }
    }

    /// Ground or water, whichever is higher.
    pub fn surface(&self, x: f32, s: f32) -> f32 {
        self.height(x, s).max(0.0)
    }

    /// Whether a ball touches a building or a tree.
    pub fn hits_object(&self, p: Vec3, r: f32) -> bool {
        let c = ((-p.z - START) / CHUNK_LEN) as isize;
        (c - 1..=c + 1).filter_map(|c| self.objects.get(usize::try_from(c).ok()?)).flatten().any(|o| {
            let d = p - o.pos;
            match o.solid {
                Solid::Box(w, h) => d.x.abs() < w + r && d.z.abs() < w + r && d.y < h + r,
                Solid::Round(w, h) => d.x * d.x + d.z * d.z < (w + r) * (w + r) && d.y < h + r,
                Solid::Portal(shape, size) => d.x.abs() < 90.0 && shape.hits(Quat::from_rotation_y(-o.turn) * d / size, r / size),
            }
        })
    }

    /// Whether the way is open: the middle of the canyon has to be free from 35 m upwards.
    pub fn check(&self) -> Result<(), String> {
        let mut s = 0.0;
        while s < self.length + 300.0 {
            let w = self.way(s);
            for side in [-0.6, 0.0, 0.6] {
                let x = w.x + side * w.half;
                if self.height(x, s) > 33.0 {
                    return Err(format!("ground blocks the canyon at {s}"));
                }
            }
            for dx in [-14.0, 0.0, 14.0] {
                if self.hits_object(vec3(w.x + dx, 38.0, -s), 4.0) {
                    return Err(format!("a building blocks the canyon at {s}"));
                }
            }
            if w.x.abs() > SIDE - 60.0 {
                return Err(format!("the canyon leaves the map at {s}"));
            }
            s += 5.0;
        }
        Ok(())
    }

    /// Darkens points that lie lower than their surroundings.
    fn shade(&mut self) {
        let n = self.xs.len();
        for r in 0..self.rows {
            for c in 0..n {
                let h = self.heights[r * n + c].max(0.0);
                let mut over = 0.0;
                for (dr, dc) in [(0, 5), (0, -5), (5, 0), (-5, 0), (3, 3), (3, -3), (-3, 3), (-3, -3)] {
                    let (r2, c2) = ((r as isize + dr).clamp(0, self.rows as isize - 1) as usize, (c as isize + dc).clamp(0, n as isize - 1) as usize);
                    over += (self.heights[r2 * n + c2] - h).max(0.0);
                }
                self.extra[r * n + c][0] = 1.0 / (1.0 + over / 8.0 / 45.0);
            }
        }
    }

    fn put(&mut self, o: Object) {
        let c = ((-o.pos.z - START) / CHUNK_LEN) as usize;
        if let Some(list) = self.objects.get_mut(c) {
            list.push(o);
        }
    }

    /// A few falls in every canyon; own random numbers, so the rest of a map stays as it was.
    fn pour(&mut self, l: &Level) {
        let mut rng = Rng::new(self.seed.wrapping_mul(389) ^ 0x1a7a);
        for (i, &(from, kind)) in self.zones.clone().iter().enumerate() {
            let to = self.zones.get(i + 1).map_or(self.length, |z| z.0);
            let mut s = from + rng.range(180.0, 350.0);
            while kind == Zone::Canyon && s < to - 150.0 {
                let mut side = rng.sign();
                for _ in 0..2 {
                    if let Some(f) = if l.lava { self.fall(s, side) } else { self.waterfall(s, side) } {
                        self.falls.push(f);
                        break;
                    }
                    side = -side;
                }
                s += rng.range(380.0, 620.0);
            }
        }
    }

    /// None where the wall is too low.
    fn fall(&self, s: f32, side: f32) -> Option<Fall> {
        // The shader works out this place again: on a row, an even one for the left wall
        let s = (((s / ROW - side.max(0.0)) / 2.0).round() * 2.0 + side.max(0.0)) * ROW;
        let w = self.way(s);
        let at = |o: f32| {
            let x = w.river + side * (w.river_half + o);
            vec3(x, self.height(x, s), -s)
        };
        let find = |h: f32| (0..100).map(|i| i as f32 * 3.0).find(|&o| at(o).y > h);
        let reach = find(125.0)?;
        Some(Fall { s, side, hot: true, reach: reach + 20.0, until: -14.0, end: at(0.0), foot: at(find(28.0)?) })
    }

    /// Cuts a cliff into the wall, with a pool below it and a brook to the river. Only takes ground
    /// away, so the route stays free. None where no high ground lies behind the wall.
    fn waterfall(&mut self, s: f32, side: f32) -> Option<Fall> {
        let mid = ((s - START) / ROW).round() as usize;
        let s = START + mid as f32 * ROW;
        let w = self.way(s);
        let n = self.xs.len();
        let off = |x: f32| (x - w.river) * side - w.river_half;
        // Columns from the river outwards
        let mut out: Vec<usize> = (0..n).filter(|&c| off(self.xs[c]) > 0.0).collect();
        out.sort_by(|&a, &b| off(self.xs[a]).total_cmp(&off(self.xs[b])));
        let high = |k: usize| out.get(k).map(|&c| self.heights[mid * n + c]);
        let top = (0..out.len()).find(|&k| high(k) > Some(115.0))?;
        // Up to where the wall ends
        let rim = (top..top + 14).take_while(|&k| high(k + 1) > high(k)).last().map_or(top, |k| k + 1);
        if rim < top + 2 || high(top) > Some(215.0) || (1..5).any(|k| high(rim + k).is_none_or(|h| h < 130.0)) {
            return None;
        }
        let lip = off(self.xs[out[top]]);
        let foot = off(self.xs[out[top - 1]]);
        if !(25.0..330.0).contains(&foot) {
            return None;
        }
        for r in mid - 5..=mid + 5 {
            let ds = (r as f32 - mid as f32) * ROW;
            for c in 0..n {
                let o = off(self.xs[c]);
                if !(-8.0..lip - 0.5).contains(&o) {
                    continue;
                }
                let h = &mut self.heights[r * n + c];
                let dig = |h: f32, to: f32, k: f32| h.min(lerp(h, to, k));
                // The alcove, the pool in it, the brook
                *h = dig(*h, 8.0, smoothstep(48.0, 22.0, ds.abs()));
                let pool = (ds / 25.0).hypot((o - foot + 14.0) / 27.0);
                *h = dig(*h, -6.0, smoothstep(1.25, 0.65, pool));
                if o < foot - 14.0 {
                    let bend = (o / 19.0 + s).sin() * 7.0 * smoothstep(0.0, 30.0, foot - o);
                    *h = dig(*h, -3.5, smoothstep(17.0, 5.0, (ds - bend).abs()));
                }
            }
        }
        let place = |o: f32, y: f32| vec3(w.river + side * (w.river_half + o), y, -s);
        Some(Fall { s, side, hot: false, reach: off(self.xs[out[rim]]) + 12.0, until: foot - 12.0, end: place(0.0, 0.0), foot: place(foot + 1.0, 0.5) })
    }

    /// Whether lava or water may flow here, and how far along the route its middle is away. The distance
    /// reaches further than the lava, for the space between the points of the ground.
    pub fn fall_at(&self, x: f32, s: f32) -> (bool, Option<f32>) {
        let i = self.falls.partition_point(|f| f.s < s - 64.0);
        let Some(f) = self.falls.get(i).filter(|f| f.s <= s + 64.0) else { return (false, None) };
        let w = self.way(f.s);
        let o = (x - w.river) * f.side - w.river_half;
        ((s - f.s).abs() <= 50.0 && (f.until..f.reach).contains(&o), Some(s - f.s))
    }

    /// Too hot or too wet for anything to stand there.
    fn burnt(&self, x: f32, s: f32) -> bool {
        let (lava, off) = self.fall_at(x, s);
        lava && off.is_some_and(|d| d.abs() < 36.0)
    }

    fn plant(&mut self, l: &Level, noise: Noise, mixes: &[[f32; 6]], rng: &mut Rng) {
        let patch = Noise(noise.0 ^ 77);
        let leaves = l.look.leaves.map(hex);
        for r in 0..self.rows - 2 {
            let s0 = START + r as f32 * ROW;
            let mix = mixes[r];
            let mid = self.way(s0).x;
            for i in -140i32..140 {
                let (x, s) = (i as f32 * 7.0 + rng.range(0.0, 7.0), s0 + rng.range(0.0, ROW));
                let grove = patch.fbm(x / 170.0, s / 170.0, 2);
                // Thick woods with clearings along the route; far to the side only a few trees, hardly seen
                let p = if l.desert {
                    mix[3] * smoothstep(-0.25, 0.45, grove) * 0.25 + 0.002
                } else {
                    mix[3] * smoothstep(-0.14, 0.16, grove) * lerp(0.10, 0.72, smoothstep(400.0, 190.0, (x - mid).abs())) + 0.002
                };
                if !rng.chance(p) {
                    continue;
                }
                let h = self.height(x, s);
                let steep = (self.height(x + 5.0, s) - self.height(x - 5.0, s)).abs().max((self.height(x, s + 5.0) - self.height(x, s - 5.0)).abs()) / 10.0;
                if h < 2.5 || h > 330.0 || steep > 0.9 || self.burnt(x, s) {
                    continue;
                }
                let size = rng.range(0.7, 1.35);
                let kind = rng.f();
                let (model, r, high) = if steep > 0.6 || kind < 0.05 {
                    (Model::Rock, 2.4, 2.5)
                } else if l.desert {
                    if h < 14.0 && kind < 0.5 { (Model::Palm, 1.0, 11.0) } else { (Model::Cactus, 1.2, 8.0) }
                } else if h < 9.0 && mix[2] > 0.4 {
                    (Model::Palm, 1.0, 11.0)
                } else if l.look.night > 0.5 && kind < 0.17 {
                    (Model::Crystal, 1.6, 9.0)
                } else if h > 70.0 || l.look.night > 0.5 || patch.at(x / 260.0, s / 260.0 + 9.0) > 0.1 {
                    (Model::Pine, 1.7, 12.0)
                } else {
                    (Model::Tree, 2.6, 9.5)
                };
                let tint = match model {
                    Model::Rock => hex(l.look.rock[1]),
                    Model::Crystal => leaves[2],
                    _ => leaves[if rng.chance(0.1) && model == Model::Tree { 2 } else { rng.below(2) }] * rng.range(0.8, 1.2),
                };
                let turn = rng.range(0.0, 6.28);
                self.put(Object { model, pos: vec3(x, h - 0.4, -s), scale: Vec3::splat(size), turn, tint, solid: Solid::Round(r * size, high * size) });
            }
        }
    }

    /// Boulders at the foot of the canyon walls; own random numbers.
    fn drop_rocks(&mut self, l: &Level) {
        let mut rng = Rng::new(self.seed.wrapping_mul(211) ^ 0x70c5);
        let tone = l.look.rock.map(hex);
        for (i, &(from, kind)) in self.zones.clone().iter().enumerate() {
            let to = self.zones.get(i + 1).map_or(self.length, |z| z.0);
            let mut s = from + 60.0;
            while kind == Zone::Canyon && s < to {
                s += rng.range(18.0, 60.0);
                let (w, side) = (self.way(s), rng.sign());
                // Where the ground begins to rise
                let Some(o) = (0..40).map(|i| w.half * 0.5 + i as f32 * 4.0).find(|&o| {
                    let x = w.x + side * o;
                    self.height(x + side * 8.0, s) - self.height(x, s) > 5.0
                }) else {
                    continue;
                };
                for _ in 0..1 + rng.below(3) {
                    let (x, s, size) = (w.x + side * (o + rng.range(-9.0, 5.0)), s + rng.range(-12.0, 12.0), 0.8 + 2.2 * rng.f().powi(3));
                    let h = self.height(x, s);
                    if h < 1.5 || h > 40.0 || self.burnt(x, s) {
                        continue;
                    }
                    let scale = Vec3::splat(size) * vec3(1.0, rng.range(0.8, 1.3), 1.0);
                    let tint = tone[rng.below(2)] * rng.range(0.75, 1.0);
                    self.put(Object { model: Model::Rock, pos: vec3(x, h - 0.5 * size, -s), scale, turn: rng.range(0.0, 6.28), tint, solid: Solid::Round(2.4 * size, 2.3 * size) });
                }
            }
        }
    }

    /// Villages, bridges, boats and birds. Few of each; own random numbers.
    fn settle(&mut self, l: &Level) {
        let mut rng = Rng::new(self.seed.wrapping_mul(149) ^ 0x51de);
        let night = l.look.night > 0.5;
        let roofs = if night { [0xdfeaff, 0xc4d4f0, 0xb0c0e8] } else if l.desert { [0xd8a878, 0xc88858, 0xe0b890] } else { [0xc8503a, 0xb0603a, 0x9a4a50] }.map(hex);
        let stone = hex(l.look.rock[1]) * 1.1;
        for (i, &(from, kind)) in self.zones.clone().iter().enumerate() {
            let to = self.zones.get(i + 1).map_or(self.length, |z| z.0).min(self.length);
            let open = matches!(kind, Zone::Hills | Zone::Forest);
            if from < 0.0 || to - from < 400.0 {
                continue;
            }
            for _ in 0..if open { 2 } else { 0 } {
                self.village(rng.range(from + 120.0, to - 120.0), &roofs, &mut rng);
            }
            if open || kind == Zone::City || (kind == Zone::Canyon && rng.chance(0.5)) {
                self.bridge(rng.range(from + 100.0, to - 100.0), stone);
            }
            if kind == Zone::Sea && !night {
                for _ in 0..7 {
                    let s = rng.range(from + 150.0, to - 150.0);
                    let x = self.way(s).x + rng.sign() * rng.range(35.0, 260.0);
                    // Deep water all around
                    if [(-12.0, 0.0), (12.0, 0.0), (0.0, -12.0), (0.0, 12.0)].iter().all(|d| self.height(x + d.0, s + d.1) < -3.0) {
                        let sail = [Vec3::ONE, hex(0xffe0b0), hex(0xf08060)][rng.below(3)];
                        self.put(Object { model: Model::Boat, pos: vec3(x, 0.0, -s), scale: Vec3::splat(rng.range(1.0, 1.6)), turn: rng.range(0.0, 6.28), tint: sail, solid: Solid::Round(3.5, 14.0) });
                    }
                }
            }
            if kind != Zone::City {
                let mut s = from + rng.range(150.0, 400.0);
                while s < to - 100.0 {
                    let w = self.way(s);
                    let x = w.x + rng.sign() * (w.half * rng.range(0.35, 0.6)).clamp(26.0, 60.0);
                    self.flocks.push(vec3(x, self.surface(x, s) + 1.0, -s));
                    s += rng.range(450.0, 800.0);
                }
            }
        }
        self.flocks.sort_by(|a, b| b.z.total_cmp(&a.z));
    }

    fn village(&mut self, s: f32, roofs: &[Vec3; 3], rng: &mut Rng) {
        let w = self.way(s);
        let mid = w.x + rng.sign() * (w.half * 0.6 + rng.range(20.0, 70.0));
        let line = rng.range(0.0, 3.14);
        for _ in 0..34 {
            let (x, s) = (mid + rng.range(-52.0, 52.0), s + rng.range(-60.0, 60.0));
            let w = self.way(s);
            let h = self.height(x, s);
            let steep = (self.height(x + 5.0, s) - self.height(x - 5.0, s)).abs().max((self.height(x, s + 5.0) - self.height(x, s - 5.0)).abs());
            let free = (x - w.x).abs() > 24.0 && (x - w.river).abs() > w.river_half + 9.0 && !self.hits_object(vec3(x, h + 3.0, -s), 6.5);
            if (3.5..70.0).contains(&h) && steep < 3.2 && free {
                let turn = line + rng.below(2) as f32 * 1.57 + rng.range(-0.15, 0.15);
                self.put(Object { model: Model::House, pos: vec3(x, h, -s), scale: Vec3::splat(rng.range(0.9, 1.35)), turn, tint: roofs[rng.below(3)], solid: Solid::Box(4.6, 9.0) });
            }
        }
    }

    /// From bank to bank, far below the way.
    fn bridge(&mut self, s: f32, stone: Vec3) {
        let w = self.way(s);
        if w.river_half < 6.0 || w.river_half > 45.0 || self.height(w.river, s) > -0.5 {
            return;
        }
        let n = ((w.river_half + 10.0) / 5.0).ceil() as i32;
        for i in 0..n {
            let x = w.river + (i as f32 + 0.5 - n as f32 / 2.0) * 10.0;
            // Not where the ground covers it
            if self.height(x, s) < 9.0 {
                self.put(Object { model: Model::Arch, pos: vec3(x, 0.0, -s), scale: Vec3::ONE, turn: 0.0, tint: stone, solid: Solid::Box(5.0, 11.0) });
            }
        }
    }

    /// Natural arches and high bridges across the way. Placed last, where nothing else stands.
    fn raise_arches(&mut self, l: &Level) {
        let mut rng = Rng::new(self.seed.wrapping_mul(733) ^ 0xa2c4);
        let rock = hex(l.look.rock[1]);
        // Narrower in the harder levels
        let size = [1.10, 1.03, 0.98, 0.94][self.level];
        let mut from = 500.0;
        while from < self.length - 700.0 {
            let mut next = from + 200.0;
            for _ in 0..16 {
                let s = from + rng.range(0.0, 420.0);
                let kind = self.zones[self.zones.partition_point(|z| z.0 <= s).max(1) - 1].1;
                let bridge = kind != Zone::Sea && rng.chance(0.55);
                if kind == Zone::City || !self.free_for_arch(s, l) {
                    continue;
                }
                let w = self.way(s);
                let turn = -((self.way(s + 40.0).x - self.way(s - 40.0).x) / 80.0).atan();
                let spots = if bridge { self.spans(vec3(w.x, 0.0, -s), turn) } else { Some(vec![vec3(w.x, 0.0, -s)]) };
                let Some(spots) = spots else { continue };
                let (model, shape, size) = if bridge { (Model::Span, &BRIDGE, 1.0) } else { (Model::RockArch, &ROCK, size) };
                // The ground must leave the opening free
                let across = Quat::from_rotation_y(turn) * Vec3::X * shape.half * size * 0.85;
                if [-1.0, -0.5, 0.0, 0.5, 1.0].iter().any(|&k| self.height(w.x + across.x * k, s - across.z * k) > 34.0) {
                    continue;
                }
                // Rock arches are not even: half of them show their other side
                let seen = turn + if !bridge && rng.chance(0.5) { std::f32::consts::PI } else { 0.0 };
                for pos in spots {
                    self.portals.push(Portal { pos, turn, shape, size });
                    self.put(Object { model, pos, scale: Vec3::splat(size), turn: seen, tint: rock * if bridge { 1.12 } else { 0.95 }, solid: Solid::Portal(shape, size) });
                }
                next = s + rng.range(800.0, 1300.0);
                break;
            }
            from = next;
        }
        self.portals.sort_by(|a, b| b.pos.z.total_cmp(&a.pos.z));
    }

    fn free_for_arch(&self, s: f32, l: &Level) -> bool {
        let far = |z: f32, d: f32| (-z - s).abs() > d;
        let x = |d: f32| self.way(s + d).x;
        // Where the way is nearly straight, away from cities, ships, falls, enemies and gifts
        (x(70.0) - 2.0 * x(0.0) + x(-70.0)).abs() < 9.0
            && [-160.0, 160.0].iter().all(|d| self.zones[self.zones.partition_point(|z| z.0 <= s + d).max(1) - 1].1 != Zone::City)
            && self.ships.iter().all(|p| far(p.0.z, SHIP.z + 130.0))
            && self.falls.iter().all(|f| (f.s - s).abs() > 85.0)
            && self.foes.iter().all(|f| far(f.1.z, if l.gap < 300.0 { 32.0 } else { 45.0 }))
            && self.gifts.iter().all(|g| far(g.1.z, 34.0))
            && self.objects.iter().flatten().all(|o| !matches!(o.model, Model::House | Model::Arch | Model::Boat) || far(o.pos.z, 45.0) || (o.pos.x - x(0.0)).abs() > 420.0)
    }

    /// Arch beside arch until both ends of the bridge rest on high ground.
    fn spans(&self, mid: Vec3, turn: f32) -> Option<Vec<Vec3>> {
        let step = Quat::from_rotation_y(turn) * Vec3::X * BRIDGE.wide * 2.0;
        let mut all = vec![mid];
        for side in [-1.0, 1.0] {
            let end = (0..6).find(|&i| {
                let at = mid + step * side * (i as f32 + 0.5);
                self.height(at.x, -at.z) > BRIDGE.high - 4.0
            })?;
            all.extend((1..=end).map(|i| mid + step * side * i as f32));
        }
        Some(all)
    }

    fn build_cities(&mut self, l: &Level, mixes: &[[f32; 6]], rng: &mut Rng) {
        let accents = if l.desert { [0xffb060, 0x60ffe0, 0xff6040] } else { [0x40e0ff, 0xff50c0, 0xffd060] }.map(hex);
        // More kinds of houses, with their own random numbers
        let mut own = Rng::new(self.seed.wrapping_mul(613) ^ 0x5e1f);
        for j in (START / BLOCK) as i32..((self.rows as f32 * ROW + START) / BLOCK) as i32 - 1 {
            for i in -12i32..12 {
                let (x, s) = ungrid((i as f32 + 0.5) * BLOCK, (j as f32 + 0.5) * BLOCK);
                if mixes[(((s - START) / ROW).max(0.0) as usize).min(self.rows - 1)][4] < 0.6 {
                    continue;
                }
                let free = |m: &Map, x: f32, s: f32, wide: f32| {
                    let clear = [-BLOCK / 2.0, 0.0, BLOCK / 2.0].iter().all(|d| {
                        let w = m.way(s + d);
                        let free = (w.half * 0.55).max(32.0) + wide;
                        (x - w.x).abs() > free && (x - w.side).abs() > free && (x - w.river).abs() > w.river_half + 14.0 + wide
                    });
                    let low = [-1.0, 0.0, 1.0].iter().map(|d| m.height(x + d * wide, s)).fold(f32::MAX, f32::min);
                    (clear && low >= 2.0).then_some(low)
                };
                if park(i, j) {
                    let tree = if l.desert { Model::Palm } else if l.look.night > 0.5 { Model::Pine } else { Model::Tree };
                    for _ in 0..5 {
                        let (x, s, size) = (x + own.range(-23.0, 23.0), s + own.range(-23.0, 23.0), own.range(0.8, 1.3));
                        if let Some(low) = free(self, x, s, 3.0) {
                            let tint = hex(l.look.leaves[own.below(2)]) * own.range(0.8, 1.2);
                            self.put(Object { model: tree, pos: vec3(x, low - 0.3, -s), scale: Vec3::splat(size), turn: own.range(0.0, 6.28), tint, solid: Solid::Round(1.8 * size, 10.0 * size) });
                        }
                    }
                    continue;
                }
                // One house, or two smaller ones at opposite corners of the block
                let wide = rng.range(13.0, 23.0);
                let pair = own.chance(0.3);
                let corner = own.sign();
                // High and low quarters
                let tall = 0.55 + 0.95 * smoothstep(-0.4, 0.5, Noise(self.seed as u32 ^ 0x77).at(x / 260.0, s / 260.0));
                for k in 0..if pair { 2 } else { 1 } {
                    let wide = if pair { own.range(9.5, 13.0) } else { wide };
                    let room = 27.0 - wide;
                    let (x, s) = if pair {
                        let d = if k == 0 { -14.0 } else { 14.0 };
                        (x + d, s + d * corner)
                    } else {
                        (x + own.range(-room, room), s + own.range(-room, room))
                    };
                    let Some(low) = free(self, x, s, wide) else { continue };
                    let high = ((45.0 + 170.0 * rng.f().powf(1.6)) * tall).clamp(28.0, 225.0) * if pair { 0.85 } else { 1.0 };
                    let pick = rng.below(3);
                    let tint = if l.look.neon { hex(NEON[quarter(grid(x, s).0, grid(x, s).1)]) } else { accents[pick] };
                    let kind = if pair { 5 } else { rng.below(6) };
                    let (model, scale, solid) = match kind {
                        0 => (Model::Dome, Vec3::splat(wide), Solid::Round(wide * 0.9, wide * 0.8)),
                        1 => (Model::Needle, vec3(wide, high * 1.2, wide), Solid::Round(wide * 0.35, high * 1.2)),
                        2 => (Model::Saucer, vec3(wide, high * 0.7, wide), Solid::Round(wide, high * 0.7)),
                        3 => (Model::Pyramid, vec3(wide, wide * 2.2, wide), Solid::Box(wide * 0.72, wide * 1.8)),
                        4 => (Model::Twist, vec3(wide * 0.8, high, wide * 0.8), Solid::Round(wide * 0.8, high)),
                        _ => (Model::Tower, vec3(wide * 0.85, high, wide * 0.85), Solid::Box(wide * 0.8, high)),
                    };
                    let (model, scale, solid) = if model == Model::Tower || own.chance(0.3) {
                        let (w, d) = (wide * own.range(0.75, 0.95), wide * own.range(0.75, 0.95));
                        let kind = [Model::Tower, Model::Steps, Model::Twin, Model::Drum, Model::Cluster, Model::Crown][own.below(6)];
                        match kind {
                            Model::Drum => (kind, vec3(w, high, w), Solid::Round(w, high)),
                            _ => (kind, vec3(w, high, d), Solid::Box(w.max(d), high)),
                        }
                    } else {
                        (model, scale, solid)
                    };
                    // In line with the bent street
                    let turn = ((bend(s + 1.0) - bend(s - 1.0)) / 2.0).atan();
                    self.put(Object { model, pos: vec3(x, low - 1.5, -s), scale, turn, tint, solid });
                }
            }
        }
    }

    /// Spot lights on the houses along the route and search lights on their roofs.
    /// Uses its own random numbers, so the rest of a map stays as it was.
    fn light_cities(&mut self) {
        let mut rng = Rng::new(self.seed.wrapping_mul(977) ^ 0x11a3);
        let colors = [0xfff0d0, 0x90dcff, 0xffc880, 0xff90d8].map(hex);
        let neon = levels()[self.level].look.neon;
        let mut lamps = vec![];
        for o in self.objects.iter().flatten() {
            let (Solid::Box(wide, high) | Solid::Round(wide, high)) = o.solid else { continue };
            if !matches!(o.model, Model::Tower | Model::Saucer | Model::Twist | Model::Dome | Model::Pyramid | Model::Steps | Model::Twin | Model::Drum | Model::Cluster | Model::Crown) {
                continue;
            }
            let w = self.way(-o.pos.z);
            let to = w.x - o.pos.x;
            if to.abs() < 330.0 && rng.chance(0.55) {
                // On the wall towards the route, pointing down at the street
                let pos = o.pos + vec3(to.signum() * (wide + 1.5), (high * 0.85).min(58.0), 0.0);
                let dir = vec3(to.signum() * rng.range(0.45, 0.9), -1.0, rng.range(-0.4, 0.4)).normalize();
                let (u, v) = grid(o.pos.x, -o.pos.z);
                let pick = colors[rng.below(4)];
                let color = if neon { hex(NEON[quarter(u, v)]).lerp(Vec3::ONE, 0.12) } else { pick };
                lamps.push(Lamp { pos, color, dir, phase: rng.range(0.0, 6.28) });
            }
            if to.abs() < 600.0 && rng.chance(0.03) {
                lamps.push(Lamp { pos: o.pos + Vec3::Y * high, color: colors[rng.below(2)], dir: vec3(rng.range(-0.25, 0.25), 1.0, rng.range(-0.1, 0.3)).normalize(), phase: rng.range(0.0, 6.28) });
            }
        }
        lamps.sort_by(|a, b| b.pos.z.total_cmp(&a.pos.z));
        self.lamps = lamps;
    }

    fn place_foes(&mut self, l: &Level, rng: &mut Rng) {
        let total: f32 = l.enemies.iter().sum();
        let mut s = 700.0;
        while s < self.length - 350.0 {
            let mut k = rng.f() * total;
            let kind = (0..4)
                .find(|&i| {
                    k -= l.enemies[i];
                    k < 0.0
                })
                .unwrap_or(0);
            let w = self.way(s);
            match kind {
                0 | 2 => {
                    let n = if kind == 0 { 2 + rng.below(3) } else { 1 + rng.below(2) };
                    let y = rng.range(55.0, 120.0);
                    for i in 0..n {
                        let x = w.x + (i as f32 - (n as f32 - 1.0) / 2.0) * 22.0;
                        self.foes.push((if kind == 0 { Foe::Drone } else { Foe::Fighter }, vec3(x, y + (i % 2) as f32 * 14.0, -s)));
                    }
                }
                1 => {
                    for side in if rng.chance(0.5) { vec![-1.0, 1.0] } else { vec![rng.sign()] } {
                        let at = s + rng.range(-40.0, 40.0);
                        let w = self.way(at);
                        let x = (0..12).map(|i| w.x + side * w.half * (0.55 + i as f32 * 0.06)).find(|&x| {
                            let h = self.height(x, at);
                            h > 3.0 && h < 60.0 && !self.burnt(x, at) && !self.hits_object(vec3(x, h + 4.0, -at), 6.0)
                        });
                        if let Some(x) = x {
                            self.foes.push((Foe::Turret, vec3(x, self.height(x, at), -at)));
                        }
                    }
                }
                _ => {
                    for _ in 0..5 {
                        let at = s + rng.range(-90.0, 90.0);
                        let w = self.way(at);
                        self.foes.push((Foe::Mine, vec3(w.x + rng.range(-0.6, 0.6) * w.half, rng.range(45.0, 130.0), -at)));
                    }
                }
            }
            s += l.gap * rng.range(0.75, 1.25);
        }
        self.guard_cities(l);
        self.place_ships(l, rng);
        self.foes.sort_by(|a, b| b.1.z.total_cmp(&a.1.z));

        let mut s = 450.0;
        let mut n = 0;
        while s < self.length - 200.0 {
            let w = self.way(s);
            // Side canyons are worth a visit
            let x = if (w.side - w.x).abs() > w.half * 2.0 && rng.chance(0.7) { w.side } else { w.x + rng.range(-0.45, 0.45) * w.half };
            let gift = [Gift::Points, Gift::Missiles, Gift::Points, Gift::Shield][n % 4];
            self.gifts.push((gift, vec3(x, rng.range(42.0, 100.0), -s)));
            n += 1;
            s += rng.range(330.0, 520.0);
        }
    }

    /// Missile launchers beside the way into every city, inside, and at the way out.
    fn guard_cities(&mut self, l: &Level) {
        for (from, to) in self.cities() {
            let mid = (from + to) / 2.0;
            for (at, n) in [(from + 50.0, l.launchers[0]), (mid, l.launchers[1]), (to - 60.0, l.launchers[2])] {
                for i in 0..n {
                    let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                    let spot = (0..60).find_map(|k| {
                        // Close to the route first, then further along and further out
                        let s = at + (k / 12) as f32 * 14.0;
                        let w = self.way(s);
                        let x = w.x + side * (34.0 + (k % 12) as f32 * 9.0);
                        let h = self.height(x, s);
                        (h > 3.0 && h < 60.0 && !self.hits_object(vec3(x, h + 5.0, -s), 9.0)).then_some(vec3(x, h, -s))
                    });
                    self.foes.extend(spot.map(|p| (Foe::Launcher, p)));
                }
            }
        }
    }

    /// Start and end of every city on the way.
    pub fn cities(&self) -> Vec<(f32, f32)> {
        let end = |i: usize| self.zones.get(i + 1).map_or(self.length, |z| z.0);
        self.zones.iter().enumerate().filter(|(_, z)| z.1 == Zone::City).map(|(i, z)| (z.0, end(i))).filter(|c| c.1 < self.length - 200.0).collect()
    }

    /// Battleships cross high above the route, so there is always room below them.
    fn place_ships(&mut self, l: &Level, rng: &mut Rng) {
        // How far a ship moves until the player gets there
        let run = SHIP_SPEED * SHIP_SEEN / l.speed;
        for i in 1..self.zones.len() - 1 {
            let (from, kind) = self.zones[i];
            let to = self.zones[i + 1].0;
            if to > self.length - 300.0 || !matches!(kind, Zone::Sea | Zone::Hills | Zone::Forest) || (kind != Zone::Sea && rng.chance(0.3)) {
                continue;
            }
            for _ in 0..80 {
                let s = rng.range(from + 120.0, to - 120.0);
                let dir = rng.sign();
                let x = self.way(s).x + rng.range(-50.0, 50.0);
                let mut top: f32 = 0.0;
                for k in 0..=40 {
                    let at = x + dir * lerp(-run - SHIP.x, SHIP.x + 80.0, k as f32 / 40.0);
                    for j in -2..=2 {
                        top = top.max(self.height(at, s + j as f32 * SHIP.z / 2.0));
                    }
                }
                let y = (top + SHIP.y + 14.0).max(rng.range(164.0, 190.0));
                if y < 222.0 {
                    self.ships.push((vec3(x, y, -s), dir));
                    break;
                }
            }
        }
    }

    fn paint(&mut self, l: &Level) {
        let k = &l.look;
        let (g, r, w, sand, snow) = (hex(k.grass[0]), hex(k.rock[1]), hex(k.water[1]), hex(k.sand), hex(k.snow));
        self.picture = vec![[0; 4]; self.rows * PICTURE];
        for row in 0..self.rows {
            let s = START + row as f32 * ROW;
            for y in 0..PICTURE {
                let x = ((y as f32 + 0.5) / PICTURE as f32 * 2.0 - 1.0) * PICTURE_SIDE;
                let h = self.height(x, s);
                let slope = self.height(x + 9.0, s) - h + self.height(x, s + 9.0) - h;
                let base = if h < 0.0 {
                    w
                } else if h < 4.0 {
                    sand
                } else if h > k.snow_line {
                    snow
                } else {
                    g.lerp(r, smoothstep(40.0, 170.0, h))
                };
                let light = if h < 0.0 { 0.9 } else { (0.85 - slope * 0.035).clamp(0.35, 1.5) };
                let c = base * light;
                let b = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8;
                self.picture[y * self.rows + row] = [b(c.x), b(c.y), b(c.z), 255];
            }
        }
        // Arches as a line across the way
        for a in &self.portals {
            for k in -40i32..=40 {
                let at = a.pos + Quat::from_rotation_y(a.turn) * Vec3::X * (k as f32 / 40.0 * a.shape.wide * a.size);
                let col = ((-at.z - START) / ROW) as usize;
                let row = ((at.x / PICTURE_SIDE + 1.0) / 2.0 * PICTURE as f32) as usize;
                if col < self.rows && row < PICTURE {
                    self.picture[row * self.rows + col] = [255, 214, 110, 255];
                }
            }
        }
        for o in self.objects.iter().flatten() {
            let half = match o.solid {
                Solid::Box(w, _) | Solid::Round(w, _) if w > 6.0 => w,
                _ => continue,
            };
            let col = ((-o.pos.z - START) / ROW) as i32;
            let row = ((o.pos.x / PICTURE_SIDE + 1.0) / 2.0 * PICTURE as f32) as i32;
            let n = (half / 10.0) as i32;
            for (a, b) in (-n..=n).flat_map(|a| (-n..=n).map(move |b| (a, b))) {
                let (c, r) = (col + a, row + b);
                if (0..self.rows as i32).contains(&c) && (0..PICTURE as i32).contains(&r) {
                    self.picture[r as usize * self.rows + c as usize] = [235, 240, 250, 255];
                }
            }
        }
    }
}

/// One zone of each kind first, then more by chance, never two alike in a row.
fn lay_zones(l: &Level, rng: &mut Rng) -> Vec<(f32, Zone)> {
    let mut bag = vec![Zone::Canyon, Zone::Sea, Zone::City, Zone::Forest];
    let mut zones = vec![(START, Zone::Hills)];
    let mut s = rng.range(700.0, 1000.0);
    while s < l.length + VIEW {
        let last = zones.last().unwrap().1;
        let next = if !bag.is_empty() {
            bag.swap_remove(rng.below(bag.len()))
        } else {
            loop {
                let mut k = rng.f() * l.zones.iter().sum::<f32>();
                let z = ZONES.iter().zip(l.zones).find(|(_, w)| {
                    k -= w;
                    k < 0.0
                });
                let z = z.map_or(Zone::Canyon, |z| *z.0);
                if z != last {
                    break z;
                }
            }
        };
        zones.push((s, next));
        s += rng.range(1100.0, 1700.0);
    }
    zones
}

fn zone_mix(zones: &[(f32, Zone)], s: f32) -> [f32; 6] {
    let i = zones.partition_point(|z| z.0 <= s).max(1) - 1;
    let here = mix_of(zones[i].1);
    let mut out = here;
    const SOFT: f32 = 170.0;
    let mut blend = |other: [f32; 6], t: f32| {
        for k in 0..6 {
            out[k] = lerp(here[k], other[k], t);
        }
    };
    if i > 0 && s - zones[i].0 < SOFT {
        blend(mix_of(zones[i - 1].1), 1.0 - smoothstep(-SOFT, SOFT, s - zones[i].0));
    } else if i + 1 < zones.len() && zones[i + 1].0 - s < SOFT {
        blend(mix_of(zones[i + 1].1), smoothstep(-SOFT, SOFT, s - zones[i + 1].0));
    }
    out
}

/// The middle of the canyon in every row.
fn lay_track(l: &Level, bend: Noise, rows: usize) -> Vec<f32> {
    let mut free: f32 = 0.0;
    (0..rows)
        .map(|r| {
            let s = START + r as f32 * ROW;
            let calm = smoothstep(0.0, 700.0, s);
            let turn = bend.at(s / 700.0, 0.5) * 2.0 + bend.at(s / 230.0, 7.5) * 0.5;
            // Drawn back only weakly, so the track wanders far to both sides
            free += ((turn * l.bend - free / 1500.0).clamp(-l.bend, l.bend)) * ROW * calm;
            // Softly held on the map: straight up to 450, never beyond 620
            free.signum() * (free.abs().min(450.0) + 170.0 * ((free.abs() - 450.0).max(0.0) / 170.0).tanh())
        })
        .collect()
}

fn lay_ways(l: &Level, rng: &mut Rng, zones: &[(f32, Zone)], mixes: &[[f32; 6]]) -> Vec<Way> {
    // A track that stays near the center is dull: draw until one swings to both sides
    let rows = ((l.length - START) / ROW) as usize;
    let swing = |t: &[f32]| {
        let t = &t[..rows.min(t.len())];
        let (low, high) = t.iter().fold((0f32, 0f32), |(a, b), &x| (a.min(x), b.max(x)));
        let mean = t.iter().map(|x| x.abs()).sum::<f32>() / t.len() as f32;
        (mean / (l.bend * 400.0)).min(-low / (l.bend * 550.0)).min(high / (l.bend * 550.0))
    };
    let mut best = (f32::MIN, Noise(0), vec![]);
    for _ in 0..60 {
        let bend = Noise(rng.next() as u32);
        let track = lay_track(l, bend, mixes.len());
        let s = swing(&track);
        if s > best.0 {
            best = (s, bend, track);
        }
        if s >= 1.0 {
            break;
        }
    }
    let (_, bend, track) = best;
    let mut ways: Vec<Way> = mixes
        .iter()
        .enumerate()
        .map(|(r, mix)| {
            let s = START + r as f32 * ROW;
            let x = track[r];
            // Some stretches are wider, the rest stays narrow
            let open = 1.0 + 0.55 * smoothstep(0.12, 0.42, bend.at(s / 600.0, 11.5));
            let half = l.half * mix[5] * open * (1.0 + 0.2 * bend.at(s / 300.0, 3.5));
            let river_half = 13.0 + 7.0 * bend.at(s / 400.0, 5.5);
            let river = x + bend.at(s / 210.0, 9.5) * (half - river_half - 12.0).max(0.0) * 0.55;
            Way { x, half, side: x, river, river_half }
        })
        .collect();
    // A second canyon leaves the first and comes back, one per canyon zone
    for (i, z) in zones.iter().enumerate() {
        let end = zones.get(i + 1).map_or(f32::MAX, |n| n.0);
        if !matches!(z.1, Zone::Canyon | Zone::Forest | Zone::Hills) || end == f32::MAX || z.0 < 0.0 {
            continue;
        }
        let mid = (z.0 + end) / 2.0;
        let at = ((mid - START) / ROW) as usize;
        let dir = if ways[at.min(ways.len() - 1)].x > 0.0 { -1.0 } else { 1.0 };
        let reach = l.half * 2.3 + rng.range(100.0, 140.0);
        for (r, w) in ways.iter_mut().enumerate() {
            let s = START + r as f32 * ROW;
            let bump = smoothstep(z.0 - 60.0, z.0 + 520.0, s) * (1.0 - smoothstep(end - 520.0, end + 60.0, s));
            if s > z.0 - 60.0 && s < end + 60.0 {
                w.side = (w.x + dir * reach * bump).clamp(-SIDE + 80.0, SIDE - 80.0);
            }
        }
    }
    ways
}

fn ground(l: &Level, noise: Noise, w: &Way, mix: &[f32; 6], x: f32, s: f32) -> f32 {
    let n = |k: u32| Noise(noise.0.wrapping_add(k * 7919));
    let [mount, hill, sea, _, city, _] = *mix;
    let warp = n(1).at(x / 190.0, s / 190.0) * 45.0;
    let ridge = n(2).ridged((x + warp) / 520.0, (s - warp) / 520.0, 5);
    let hills = 0.5 + 0.5 * n(3).fbm(x / 260.0, s / 260.0, 4);
    let mut peak = (110.0 + 400.0 * ridge) * l.height;
    if l.steps > 0.0 {
        // Flat tops and sheer steps
        let step = 62.0;
        let f = (peak / step).fract();
        peak = lerp(peak, ((peak / step).floor() + smoothstep(0.62, 1.0, f)) * step, l.steps * 0.93);
    }
    let far = smoothstep(870.0, 1700.0, x.abs());
    let mount = mount.max(far * 0.75 * (1.0 - sea * 0.75));
    let mut land = 12.0 + hills * hill * 62.0 + mount * peak * (1.0 + 0.45 * far);
    land = lerp(land, 11.0, city * (1.0 - smoothstep(820.0, 1050.0, x.abs())));
    // Islands stand in the sea
    let isle = (n(4).fbm(x / 230.0, s / 230.0, 4) - 0.12).max(0.0);
    land = lerp(land, -24.0 + isle * 420.0 + far * 60.0 * hills, sea);

    let rough = n(5).fbm(x / 60.0, s / 60.0, 3);
    let bank = lerp(95.0, 55.0, l.steps) * (1.0 + 0.35 * rough);
    let main = (x - w.x).abs() - w.half;
    // The side canyon is a little narrower
    let side = (x - w.side).abs() - w.half * 0.85;
    let wall = smoothstep(0.0, 1.0, main.min(side) / bank);
    let floor = lerp(10.0 + rough * 4.0, -16.0, sea);
    let mut h = lerp(floor, land, wall) + rough * 5.0 * wall * (1.0 - city);
    let river = 1.0 - smoothstep(w.river_half, w.river_half + 20.0, (x - w.river).abs() + rough * 3.0);
    h = lerp(h, h.min(-8.0), river);
    debug_assert!(h.is_finite() && CEILING > 0.0);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(level: usize, seed: u64) -> Map {
        Map::build(level, seed, &AtomicU32::new(0))
    }

    #[test]
    fn every_map_has_a_way_through() {
        std::thread::scope(|t| {
            for level in 0..4 {
                t.spawn(move || {
                    for seed in 0..12 {
                        map(level, seed).check().unwrap_or_else(|e| panic!("level {level} seed {seed}: {e}"));
                    }
                });
            }
        });
    }

    #[test]
    fn every_map_has_all_landscapes() {
        for level in 0..4 {
            let m = map(level, 5);
            for z in ZONES {
                assert!(m.zones.iter().any(|a| a.1 == z && a.0 < m.length), "level {level} lacks {z:?}");
            }
            let count = |f: &dyn Fn(Model) -> bool| m.objects.iter().flatten().filter(|o| f(o.model)).count();
            assert!(count(&|k| matches!(k, Model::Tree | Model::Pine | Model::Palm | Model::Cactus)) > 1000);
            assert!(count(&|k| matches!(k, Model::Tower | Model::Needle | Model::Saucer | Model::Dome)) > 20);
            // The river never stops
            for r in 0..(m.length / 20.0) as usize {
                let s = r as f32 * 20.0;
                assert!(m.height(m.way(s).river, s) < 0.0, "level {level}: dry river at {s}");
            }
            // Some mountains are higher than anyone can fly
            assert!((0..m.rows * m.xs.len()).any(|i| m.heights[i] > CEILING && m.xs[i % m.xs.len()].abs() < SIDE));
        }
    }

    #[test]
    fn canyons_are_wide_in_some_places_only() {
        for level in 0..4 {
            let (mut wide, mut all) = (0, 0);
            for seed in 0..6 {
                let m = map(level, seed);
                for (i, z) in m.zones.iter().enumerate().filter(|(_, z)| z.1 == Zone::Canyon && z.0 < m.length) {
                    let end = m.zones.get(i + 1).map_or(m.length, |n| n.0);
                    for k in 0..20 {
                        let w = m.way(lerp(z.0 + 200.0, end - 200.0, k as f32 / 20.0));
                        all += 1;
                        wide += (w.half > levels()[level].half * 1.3) as i32;
                    }
                }
            }
            let share = wide as f32 / all as f32;
            println!("level {level}: {:.0} % of the canyons are wide", share * 100.0);
            assert!((0.12..0.5).contains(&share), "level {level}: {share}");
        }
    }

    #[test]
    fn cities_are_guarded_and_ships_leave_room_below() {
        for level in 0..4 {
            let mut ships = 0;
            for seed in 0..6 {
                let m = map(level, seed);
                for (from, to) in m.cities() {
                    let n = m.foes.iter().filter(|(k, p)| *k == Foe::Launcher && -p.z > from && -p.z < to + 60.0).count();
                    assert!(n > 0, "level {level} seed {seed}: city at {from} has no launcher");
                }
                for (p, _) in &m.ships {
                    ships += 1;
                    assert!(p.y - SHIP.y > 120.0, "too low to fly below");
                }
            }
            assert!(ships >= 6, "level {level}: only {ships} ships on six maps");
        }
    }

    #[test]
    fn cities_have_lamps_of_every_kind() {
        for level in 0..4 {
            let m = map(level, 1);
            let up = m.lamps.iter().filter(|l| l.dir.y > 0.0).count();
            assert!(up > 1 && m.lamps.len() - up > 20, "level {level}: {up} up, {} in all", m.lamps.len());
            assert!(m.lamps.windows(2).all(|w| w[0].pos.z >= w[1].pos.z));
        }
    }

    #[test]
    fn arches_stand_free_and_can_be_flown_through() {
        for level in 0..4 {
            let (mut rocks, mut bridges) = (0, 0);
            for seed in 0..6 {
                let m = map(level, seed);
                for a in &m.portals {
                    let s = -a.pos.z;
                    if (m.way(s).x - a.pos.x).abs() > 1.0 {
                        continue; // Another arch of the same bridge
                    }
                    if a.shape.spring > 0.0 { bridges += 1 } else { rocks += 1 }
                    for (dx, y) in [(0.0, 45.0), (0.0, 80.0), (-15.0, 60.0), (15.0, 60.0)] {
                        for dz in -4..=4 {
                            let p = a.pos + Quat::from_rotation_y(a.turn) * vec3(dx, y, dz as f32 * 5.0);
                            assert!(!m.hits_object(p, 5.0), "level {level} seed {seed}: arch at {s} is blocked at {dx} {y}");
                            assert!(a.inside(p));
                        }
                    }
                    let side = Quat::from_rotation_y(a.turn) * vec3(a.shape.half * a.size + 3.0, 50.0, 0.0);
                    assert!(m.hits_object(a.pos + side, 0.5) && !a.inside(a.pos + side), "the sides are of stone");
                    assert!(m.hits_object(a.pos + Vec3::Y * (a.shape.top * a.size + 5.0), 0.5), "and so is the top");
                    assert!(!m.hits_object(a.pos + Vec3::Y * 150.0, 2.0), "free above");
                    assert!(m.foes.iter().all(|f| !m.hits_object(f.1 + Vec3::Y * 5.0, 1.0) || (f.1.z - a.pos.z).abs() > 30.0), "no enemy in the stone");
                }
            }
            println!("level {level}, six maps: {rocks} rock arches, {bridges} high bridges");
            assert!(rocks >= 12 && bridges >= 6);
        }
    }

    #[test]
    fn valleys_are_alive() {
        for level in 0..4 {
            let count = |m: &Map, model: Model| m.objects.iter().flatten().filter(|o| o.model == model).count();
            let maps: Vec<Map> = (0..4).map(|seed| map(level, seed)).collect();
            let sum = |model: Model| maps.iter().map(|m| count(m, model)).sum::<usize>();
            println!("level {level}, four maps: {} houses, {} arches, {} boats, {} flocks, {} objects", sum(Model::House), sum(Model::Arch), sum(Model::Boat), maps.iter().map(|m| m.flocks.len()).sum::<usize>(), maps.iter().map(|m| m.objects.iter().flatten().count()).sum::<usize>());
            assert!(sum(Model::House) > 30 && sum(Model::Arch) > 10 && (level == 3 || sum(Model::Boat) > 5));
            for m in &maps {
                assert!(m.flocks.len() > 8 && m.flocks.windows(2).all(|f| f[0].z >= f[1].z));
            }
        }
    }

    #[test]
    fn the_bent_city_grid_can_be_undone() {
        for i in -40..40 {
            for j in 0..60 {
                let (u, v) = (i as f32 * 21.0, j as f32 * 290.0);
                let (x, s) = ungrid(u, v);
                let (a, b) = grid(x, s);
                assert!((a - u).abs() < 0.05 && (b - v).abs() < 0.05, "{u} {v} became {a} {b}");
            }
        }
        let parks = (-12..12).flat_map(|i| (0..200).map(move |j| (i, j))).filter(|&(i, j)| park(i, j)).count();
        assert!((500..1000).contains(&parks), "{parks} of 4800 blocks are parks");
    }

    #[test]
    fn lava_and_water_fall_down_the_canyon_walls() {
        for level in 0..4 {
            for seed in 0..4 {
                let m = map(level, seed);
                let canyon = m.zones.iter().any(|z| z.1 == Zone::Canyon);
                assert!(!m.falls.is_empty() || !canyon, "level {level} seed {seed}");
                assert!(m.falls.windows(2).all(|w| w[0].s + 120.0 < w[1].s), "sorted and apart");
                for f in &m.falls {
                    assert_eq!(f.hot, levels()[level].lava);
                    if !f.hot {
                        let at = |back: f32| m.height(f.foot.x + f.side * back, f.s);
                        assert!(at(-6.0) < -2.0, "{f:?} has a pool");
                        assert!(at(14.0) > 100.0, "{f:?} has a cliff: {}", at(14.0));
                        let w = m.way(f.s);
                        assert!((0..20).all(|i| (-2..=2).any(|r| m.height(lerp(w.river, f.foot.x, i as f32 / 20.0), f.s + r as f32 * 5.0) < 0.5)), "{f:?} has a brook");
                        continue;
                    }
                    let top = m.way(f.s);
                    let x = top.river + f.side * (top.river_half + f.reach - 21.0);
                    assert_eq!(m.fall_at(x, f.s), (true, Some(0.0)));
                    assert_eq!((f.s / ROW).rem_euclid(2.0), f.side.max(0.0), "the shader finds the side by this");
                    assert!(m.height(x, f.s) > 100.0, "{f:?}: {}", m.height(x, f.s));
                    assert!(f.end.y < 12.0, "{f:?} ends at the river");
                    assert!(!m.fall_at(top.river - f.side * 40.0, f.s).0, "one wall only");
                }
            }
        }
    }

    #[test]
    fn the_track_wanders_far_from_the_center() {
        // Mean distance before the track was widened, measured on 60 maps per level
        for (level, old) in [45.0, 64.0, 82.0, 92.0].into_iter().enumerate() {
            let l = &levels()[level];
            let (mut sum, mut top, mut worst) = (0.0, 0f32, f32::MAX);
            for seed in 0..60 {
                let mut rng = Rng::new(seed * 31 + level as u64);
                let rows = ((l.length - START) / ROW) as usize;
                let zones = lay_zones(l, &mut rng);
                let mixes: Vec<_> = (0..rows).map(|r| zone_mix(&zones, START + r as f32 * ROW)).collect();
                let ways = lay_ways(l, &mut rng, &zones, &mixes);
                top = ways.iter().map(|w| w.x.abs()).fold(top, f32::max);
                let mean = ways.iter().map(|w| w.x.abs()).sum::<f32>() / rows as f32;
                worst = worst.min(mean);
                sum += mean / 60.0;
                assert!(ways.iter().any(|w| w.x > 100.0) && ways.iter().any(|w| w.x < -100.0), "swings to both sides");
            }
            println!("level {level}: mean distance {sum:.0}, {:.1} times as before, straightest map {:.1} times, at most {top:.0}", sum / old, worst / old);
            assert!(worst > old * 1.5 && top <= 620.0);
        }
    }

    #[test]
    fn same_seed_gives_same_map() {
        let (a, b, c) = (map(1, 9), map(1, 9), map(1, 10));
        assert_eq!(a.heights, b.heights);
        assert_eq!(a.foes.len(), b.foes.len());
        assert_ne!(a.heights, c.heights);
    }
}

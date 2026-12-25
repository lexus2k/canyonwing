//! Random numbers and noise. Own code, so that a seed gives the same map everywhere.

/// SplitMix64.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x5851_f42d_4c95_7f2d)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// 0 to 1.
    pub fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
    pub fn sign(&mut self) -> f32 {
        if self.chance(0.5) { 1.0 } else { -1.0 }
    }
    pub fn dir(&mut self) -> glam::Vec3 {
        let y = self.range(-1.0, 1.0);
        let a = self.range(0.0, std::f32::consts::TAU);
        let r = (1.0 - y * y).sqrt();
        glam::vec3(a.cos() * r, y, a.sin() * r)
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Gradient noise.
#[derive(Clone, Copy)]
pub struct Noise(pub u32);

impl Noise {
    fn grad(&self, x: i32, y: i32, dx: f32, dy: f32) -> f32 {
        let mut h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1) ^ self.0.wrapping_mul(0x9e37_79b1);
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca77);
        h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae3d);
        h ^= h >> 16;
        const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let g = [(1.0, 0.0), (D, D), (0.0, 1.0), (-D, D), (-1.0, 0.0), (-D, -D), (0.0, -1.0), (D, -D)][(h & 7) as usize];
        g.0 * dx + g.1 * dy
    }

    /// About -1 to 1.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let (fx, fy) = (x.floor(), y.floor());
        let (ix, iy) = (fx as i32, fy as i32);
        let (dx, dy) = (x - fx, y - fy);
        let s = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let (u, v) = (s(dx), s(dy));
        let a = lerp(self.grad(ix, iy, dx, dy), self.grad(ix + 1, iy, dx - 1.0, dy), u);
        let b = lerp(self.grad(ix, iy + 1, dx, dy - 1.0), self.grad(ix + 1, iy + 1, dx - 1.0, dy - 1.0), u);
        lerp(a, b, v) * 1.5
    }

    /// About -1 to 1.
    pub fn fbm(&self, x: f32, y: f32, octaves: u32) -> f32 {
        let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0);
        for o in 0..octaves {
            sum += amp * Noise(self.0.wrapping_add(o * 101)).at(x * f, y * f);
            norm += amp;
            amp *= 0.5;
            f *= 2.03;
        }
        sum / norm
    }

    /// Sharp crests, 0 to 1.
    pub fn ridged(&self, x: f32, y: f32, octaves: u32) -> f32 {
        let (mut sum, mut amp, mut norm, mut f, mut prev) = (0.0, 1.0, 0.0, 1.0, 1.0);
        for o in 0..octaves {
            let n = 1.0 - Noise(self.0.wrapping_add(o * 131)).at(x * f, y * f).abs().min(1.0);
            let n = n * n;
            sum += amp * n * prev;
            norm += amp;
            prev = n;
            amp *= 0.5;
            f *= 2.07;
        }
        sum / norm
    }
}

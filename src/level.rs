//! The four levels: how each looks, how it is built and how hard it is.
//! Everything worth tuning is in this file.

use glam::{Vec3, vec3};

/// Colours and light. Colours are written as sRGB hex values.
pub struct Look {
    /// Direction to the sun.
    pub sun: Vec3,
    pub sun_color: u32,
    pub sun_power: f32,
    pub sky_top: u32,
    pub sky_low: u32,
    pub ambient: f32,
    pub grass: [u32; 2],
    pub rock: [u32; 2],
    pub sand: u32,
    pub snow: u32,
    /// Height above which snow lies.
    pub snow_line: f32,
    pub water: [u32; 2],
    pub leaves: [u32; 3],
    /// 0 day, 1 night: stars and lit windows.
    pub night: f32,
    pub planet: u32,
    /// Brightness of the whole picture.
    pub exposure: f32,
    /// Every quarter of a city shines in a colour of its own, see `NEON`.
    pub neon: bool,
    /// Lightning far behind the mountains.
    pub storm: bool,
    /// The sky, 0 to 1: how many clouds, thin veil high above, dust along the horizon. The last is free.
    pub air: [f32; 4],
}

pub struct Level {
    pub name: &'static str,
    pub grade: &'static str,
    pub about: &'static str,
    pub look: Look,
    /// Distance to the gate.
    pub length: f32,
    pub speed: f32,
    /// Half the width of the canyon floor at its narrowest.
    pub half: f32,
    /// How far the canyon turns: sideways metres per metre forward.
    pub bend: f32,
    /// Multiplies mountain height.
    pub height: f32,
    /// 0 smooth slopes, 1 stepped table mountains.
    pub steps: f32,
    /// Chance of hills, canyon, sea, city, forest, after one of each.
    pub zones: [f32; 5],
    /// Metres between enemy groups.
    pub gap: f32,
    /// Chance of drone, turret, fighter, mine field.
    pub enemies: [f32; 4],
    pub enemy_damage: f32,
    /// Seconds between shots of one enemy.
    pub enemy_reload: f32,
    pub missiles: u32,
    /// Missile launchers at the way into a city, inside it, and at the way out.
    pub launchers: [usize; 3],
    /// Hits a battleship takes.
    pub ship_hp: f32,
    /// The pulse goes off by itself when a missile is close.
    pub auto_pulse: bool,
    pub desert: bool,
    /// Lava comes down the canyon walls instead of water.
    pub lava: bool,
}

/// Nobody flies higher than this. Mountains in canyon zones are taller.
pub const CEILING: f32 = 240.0;

pub fn levels() -> &'static [Level; 4] {
    static L: std::sync::OnceLock<[Level; 4]> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        [
            Level {
                name: "Emerald Valley",
                grade: "EASY",
                about: "Wide green valleys and calm rivers. A good place to learn to fly.",
                look: Look {
                    sun: vec3(-0.55, 0.75, 0.25).normalize(),
                    sun_color: 0xfff0cf,
                    sun_power: 2.2,
                    sky_top: 0x1f78e4,
                    sky_low: 0xbfe6fa,
                    ambient: 0.62,
                    grass: [0x58a83c, 0x7dbb48],
                    rock: [0x9a8a78, 0xb5a48c],
                    sand: 0xf0dc9a,
                    snow: 0xffffff,
                    snow_line: 270.0,
                    water: [0x3fd0d8, 0x1668b8],
                    leaves: [0x3f9a3c, 0x5cb540, 0xe88fb0],
                    night: 0.0,
                    planet: 0xdceaf6,
                    exposure: 0.55,
                    neon: false,
                    storm: false,
                    air: [0.62, 0.5, 0.0, 0.0],
                },
                length: 12000.0,
                launchers: [1, 0, 1],
                ship_hp: 55.0,
                auto_pulse: true,
                speed: 115.0,
                half: 70.0,
                bend: 0.34,
                height: 0.85,
                steps: 0.0,
                zones: [3.0, 2.0, 1.0, 1.0, 3.0],
                gap: 520.0,
                enemies: [5.0, 1.5, 1.0, 0.0],
                enemy_damage: 8.0,
                enemy_reload: 2.6,
                missiles: 8,
                desert: false,
                lava: false,
            },
            Level {
                name: "Sunset Archipelago",
                grade: "MEDIUM",
                about: "Island chains, warm seas and coastal star ports under a low sun.",
                look: Look {
                    sun: vec3(0.6, 0.42, -0.62).normalize(),
                    sun_color: 0xffb570,
                    sun_power: 2.6,
                    sky_top: 0x4440b0,
                    sky_low: 0xffa066,
                    ambient: 0.58,
                    grass: [0x79a845, 0xb3b54a],
                    rock: [0x9c6a5c, 0xc08a68],
                    sand: 0xffd99a,
                    snow: 0xffeadd,
                    snow_line: 390.0,
                    water: [0x4fc4c0, 0x2b4d9c],
                    leaves: [0x4f9a48, 0x86ac3e, 0xe8803a],
                    night: 0.25,
                    planet: 0xffd0c0,
                    exposure: 0.55,
                    neon: false,
                    storm: false,
                    air: [0.58, 1.0, 0.0, 0.0],
                },
                length: 14000.0,
                launchers: [2, 0, 1],
                ship_hp: 65.0,
                auto_pulse: false,
                speed: 128.0,
                half: 57.0,
                bend: 0.42,
                height: 0.95,
                steps: 0.0,
                zones: [1.0, 2.0, 4.0, 2.0, 1.0],
                gap: 420.0,
                enemies: [4.0, 2.0, 2.0, 0.7],
                enemy_damage: 10.0,
                enemy_reload: 2.1,
                missiles: 8,
                desert: false,
                lava: false,
            },
            Level {
                name: "Red Canyon",
                grade: "HARD",
                about: "A maze of table mountains. The walls are close and well defended.",
                look: Look {
                    sun: vec3(-0.62, 0.66, -0.2).normalize(),
                    sun_color: 0xffe2b0,
                    sun_power: 1.95,
                    sky_top: 0x2a7fc8,
                    sky_low: 0xe8dcc0,
                    ambient: 0.46,
                    grass: [0xd98d4e, 0xe5a45f],
                    rock: [0xb4472c, 0xdf7f45],
                    sand: 0xe0a45c,
                    snow: 0xf0b070,
                    snow_line: 900.0,
                    water: [0x4fd6b8, 0x1b7a86],
                    leaves: [0x4d9a58, 0x7fae48, 0xd8c04a],
                    night: 0.0,
                    planet: 0xf6e2c8,
                    exposure: 0.55,
                    neon: false,
                    storm: false,
                    air: [0.30, 0.7, 1.0, 0.0],
                },
                length: 16000.0,
                launchers: [2, 1, 2],
                ship_hp: 80.0,
                auto_pulse: false,
                speed: 142.0,
                half: 45.0,
                bend: 0.475,
                height: 1.05,
                steps: 1.0,
                zones: [0.5, 5.0, 1.0, 1.0, 0.7],
                gap: 340.0,
                enemies: [3.0, 3.0, 3.0, 1.5],
                enemy_damage: 12.0,
                enemy_reload: 1.7,
                missiles: 10,
                desert: true,
                lava: true,
            },
            Level {
                name: "Neon Frost",
                grade: "EXTREME",
                about: "Night over frozen peaks and glowing cities. Fast, narrow, merciless.",
                look: Look {
                    sun: vec3(0.45, 0.62, -0.5).normalize(),
                    sun_color: 0xa9c4ff,
                    sun_power: 1.9,
                    sky_top: 0x0a0e3c,
                    sky_low: 0x7a4fb0,
                    ambient: 1.35,
                    grass: [0x4a7fa0, 0x7fb0c8],
                    rock: [0x5e5e9c, 0x8078bc],
                    sand: 0x9fb8d8,
                    snow: 0xe8f2ff,
                    snow_line: 95.0,
                    water: [0x46e0e8, 0x20308c],
                    leaves: [0x3aa098, 0x58c0b8, 0xc060e0],
                    night: 1.0,
                    planet: 0xb0a0ff,
                    exposure: 0.76,
                    neon: true,
                    storm: true,
                    air: [0.50, 0.0, 0.0, 0.0],
                },
                length: 18000.0,
                launchers: [2, 2, 2],
                ship_hp: 95.0,
                auto_pulse: false,
                speed: 156.0,
                half: 38.0,
                bend: 0.55,
                height: 1.15,
                steps: 0.0,
                zones: [0.5, 4.0, 1.0, 3.0, 1.0],
                gap: 270.0,
                enemies: [3.0, 3.0, 4.0, 2.0],
                enemy_damage: 14.0,
                enemy_reload: 1.35,
                missiles: 12,
                desert: false,
                lava: false,
            },
        ]
    })
}

/// sRGB hex to linear.
/// Blue, green, yellow, red. The shader has the same colours.
pub const NEON: [u32; 4] = [0x3090ff, 0x30ff70, 0xffd020, 0xff3040];

pub fn hex(c: u32) -> Vec3 {
    let f = |v: u32| ((v & 255) as f32 / 255.0).powf(2.2);
    vec3(f(c >> 16), f(c >> 8), f(c))
}

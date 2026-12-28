//! The flight itself: steering, weapons, enemies, damage, effects. Knows nothing of
//! windows or drawing, so tests can fly a whole level.

use crate::level::{CEILING, Level, hex, levels};
use crate::map::{Foe, Gift, Map, SHIP, SHIP_SEEN, SHIP_SIZE, SHIP_SPEED, SIDE, VIEW};
use crate::mesh::Model;
use crate::render::{Camera, Frame, Instance, LIGHTS, Light, Puff};
use crate::sound::Sfx;
use crate::util::{Rng, lerp, smoothstep};
use glam::{EulerRot, Quat, Vec2, Vec3, Vec4, vec2, vec3};
use std::sync::Arc;

const BULLET_SPEED: f32 = 620.0;
/// Seconds an explosion lights its surroundings.
const BLAST: f32 = 0.6;
const RELOAD: f32 = 0.085;
/// Seconds until the pulse is ready again, and how far it reaches.
const PULSE_TIME: f32 = 9.0;
const PULSE_RANGE: f32 = 190.0;
/// Steepest heading: metres sideways per metre forward. About 47 degrees.
const MAX_HEADING: f32 = 1.08;
/// How fast a held key changes the heading, per second.
const TURN_RATE: f32 = 1.75;
/// Fastest climb and dive: metres up per metre forward.
const MAX_CLIMB: f32 = 0.52;
/// The search light of a battleship: metres wide per metre of distance, how far it searches,
/// and how fast it moves sideways while it searches and while it follows the fighter.
const HUNT_OPEN: f32 = 0.045;
const HUNT_RANGE: f32 = 1100.0;
const HUNT_SPEED: (f32, f32) = (80.0, 34.0);
const LOCK_RANGE: f32 = 900.0;
/// Pauses after a crash before the next fighter starts.
const WRECK_TIME: f32 = 2.6;
const ARCH_POINTS: u32 = 300;

#[derive(Clone, Copy, Default, Debug)]
pub struct Input {
    /// -1 left, 1 right.
    pub turn: f32,
    /// -1 down, 1 up.
    pub climb: f32,
    /// -1 brake, 1 boost.
    pub speed: f32,
    pub gun: bool,
    /// True only in the step in which the key went down.
    pub missile: bool,
    /// Clears the sky of enemy missiles and shots; also only for one step.
    pub pulse: bool,
}

pub struct Player {
    pub pos: Vec3,
    pub vel: Vec3,
    pub roll: f32,
    pub shield: f32,
    pub lives: u32,
    pub missiles: u32,
    pub boost: f32,
    /// Seconds without damage from shots after a restart.
    pub safe: f32,
    pub since_hit: f32,
    /// 1 is ready.
    pub pulse: f32,
    reload: f32,
    gun_side: f32,
    regrow: f32,
    /// How hard it turns now, -1 to 1; follows the keys softly.
    turning: f32,
}

impl Player {
    /// Sideways metres per metre forward. Stays when the keys are released.
    pub fn heading(&self) -> f32 {
        self.vel.x / -self.vel.z.min(-1.0)
    }
}

pub struct Enemy {
    pub kind: Foe,
    pub pos: Vec3,
    pub vel: Vec3,
    pub hp: f32,
    pub flash: f32,
    home: Vec3,
    /// Battleships: to which side they fly, and which share of their speed is left.
    side: f32,
    drift: f32,
    age: f32,
    reload: f32,
    phase: f32,
    hunt: Hunt,
    /// Battleships: what the parts can still take, in the order of `PARTS`.
    pub parts: [f32; 4],
}

/// A part of a battleship that can be shot off.
pub struct Part {
    pub name: &'static str,
    /// Along the hull from bow to stern, up, and towards the player, in the measure of the model.
    at: Vec3,
    /// What it takes, as a share of the whole ship.
    share: f32,
}

const LIGHT: usize = 0;
const GUNS: [usize; 2] = [1, 2];
const ENGINES: usize = 3;
pub const PARTS: [Part; 4] = [
    Part { name: "SEARCH LIGHT", at: vec3(0.0, -32.0, 12.0), share: 0.14 },
    Part { name: "BOW GUN", at: vec3(-136.0, -5.0, 10.0), share: 0.18 },
    Part { name: "BELLY GUNS", at: vec3(32.0, -23.0, 18.0), share: 0.18 },
    Part { name: "ENGINES", at: vec3(122.0, 0.0, 22.0), share: 0.22 },
];
/// Hits this close to a part count for it.
const PART_SIZE: f32 = 24.0 * SHIP_SIZE;
/// A ship without engines sinks, but the way below it stays free.
const SINK_TO: f32 = 95.0 + SHIP.y;

/// The search light of a battleship that looks for the fighter.
#[derive(Default)]
struct Hunt {
    /// Where it points: sideways from the route, and height.
    aim: Vec2,
    at: Vec3,
    caught: bool,
    /// Follows `caught` softly, for the colour.
    heat: f32,
    /// Seconds without seeing the fighter, then seconds until it can be caught again.
    lost: f32,
    wait: f32,
}

impl Hunt {
    /// True when it has just caught the fighter.
    fn search(&mut self, from: Vec3, p: Vec3, flying: bool, t: f32, map: &Map, dt: f32) -> bool {
        let ahead = p.z - from.z;
        let active = flying && (70.0..HUNT_RANGE).contains(&ahead);
        let z = from.z + ahead.clamp(70.0, HUNT_RANGE);
        let w = map.way(-z);
        let want = if !active {
            vec2((t * 0.7).sin() * 90.0, map.surface(w.x + self.aim.x, -z))
        } else if self.caught {
            vec2(p.x - w.x, p.y)
        } else {
            // Swings across the route, more or less around the fighter
            vec2((p.x - w.x) * 0.7 + (t * 1.3).sin() * (w.half * 0.8).min(60.0), p.y + (t * 0.9).sin() * 14.0)
        };
        let most = if self.caught { HUNT_SPEED.1 } else { HUNT_SPEED.0 } * dt;
        self.aim += (want - self.aim).clamp_length_max(most);
        self.at = vec3(w.x + self.aim.x, self.aim.y, z);
        self.heat += (self.caught as i32 as f32 - self.heat) * (1.0 - (-9.0 * dt).exp());

        let dir = (self.at - from).normalize();
        let d = p - from;
        let along = d.dot(dir);
        let inside = active && (d - dir * along).length() < along * HUNT_OPEN && open_view(map, from, p);
        self.wait -= dt;
        self.lost = if inside { 0.0 } else { self.lost + dt };
        if self.caught && self.lost > 0.35 {
            self.caught = false;
            self.wait = 1.5;
        }
        let new = inside && !self.caught && self.wait <= 0.0;
        self.caught |= new;
        new
    }
}

/// No mountain between two points.
fn open_view(map: &Map, a: Vec3, b: Vec3) -> bool {
    (1..24).all(|i| {
        let q = a.lerp(b, i as f32 / 24.0);
        q.y > map.surface(q.x, -q.z)
    })
}

/// Light of an explosion, a shot or the pulse; fades quickly.
struct Glare {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    span: f32,
    range: f32,
    color: Vec3,
    /// Runs outwards as a ring.
    ring: bool,
}

struct Shot {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    ours: bool,
}

struct Missile {
    pos: Vec3,
    vel: Vec3,
    /// Enemy, and which part of it.
    target: Option<(u64, usize)>,
    life: f32,
    smoke: f32,
}

/// A homing missile of the enemy.
struct Seeker {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    smoke: f32,
}

struct Particle {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    span: f32,
    size: (f32, f32),
    color: Vec4,
    kind: f32,
    turn: f32,
    drag: f32,
    fall: f32,
}

struct Shard {
    pos: Vec3,
    vel: Vec3,
    turn: Quat,
    spin: Vec3,
    life: f32,
    size: f32,
    color: Vec3,
}

/// An enemy that was shot down and falls burning.
struct Wreck {
    model: Model,
    pos: Vec3,
    vel: Vec3,
    turn: Quat,
    spin: Vec3,
    size: f32,
    smoke: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Flying,
    /// Seconds since the crash.
    Wrecked(f32),
    /// Through the gate: seconds since then.
    Won(f32),
    Lost,
}

pub struct Game {
    pub map: Arc<Map>,
    pub level: &'static Level,
    pub player: Player,
    pub phase: Phase,
    pub score: u32,
    pub kills: u32,
    pub time: f32,
    pub enemies: Vec<(u64, Enemy)>,
    /// Shown for a moment: text and seconds left.
    pub message: (String, f32),
    /// The enemy the next missile will follow.
    pub lock: Option<u64>,
    /// And which part of a battleship.
    pub lock_part: usize,
    /// Sounds since the last picture.
    pub sounds: Vec<Sfx>,
    pub autopilot: bool,
    /// For the view behind the menu: nothing attacks.
    pub peaceful: bool,
    shots: Vec<Shot>,
    missiles: Vec<Missile>,
    seekers: Vec<Seeker>,
    alarm: f32,
    particles: Vec<Particle>,
    shards: Vec<Shard>,
    wrecks: Vec<Wreck>,
    /// Metres flown since the last piece of the vapour trails.
    trail: f32,
    spray: f32,
    glares: Vec<Glare>,
    /// When each flock was startled.
    startled: Vec<f32>,
    /// Which arches already gave points.
    passed: Vec<bool>,
    gifts: Vec<(Gift, Vec3, bool)>,
    next_foe: usize,
    next_ship: usize,
    next_id: u64,
    rng: Rng,
    shake: f32,
    hurt: f32,
    white: f32,
    camera: Camera,
    /// Heading of the camera, a little behind that of the fighter.
    camera_heading: f32,
    fov: f32,
}

impl Game {
    pub fn new(map: Arc<Map>) -> Game {
        let level = &levels()[map.level];
        let rng = Rng::new(map.seed ^ 0xabc);
        let gifts = map.gifts.iter().map(|&(g, p)| (g, p, false)).collect();
        let player = Player {
            pos: vec3(map.way(0.0).x, 75.0, 0.0),
            vel: vec3(0.0, 0.0, -level.speed),
            roll: 0.0,
            shield: 100.0,
            lives: 3,
            missiles: level.missiles,
            boost: 0.0,
            safe: 3.0,
            since_hit: 0.0,
            pulse: 1.0,
            reload: 0.0,
            gun_side: 1.0,
            regrow: 0.0,
            turning: 0.0,
        };
        let mut g = Game {
            level,
            player,
            phase: Phase::Flying,
            score: 0,
            kills: 0,
            time: 0.0,
            enemies: vec![],
            message: (level.name.to_uppercase(), 3.0),
            lock: None,
            lock_part: 0,
            sounds: vec![],
            autopilot: false,
            peaceful: false,
            shots: vec![],
            missiles: vec![],
            seekers: vec![],
            alarm: 0.0,
            particles: vec![],
            shards: vec![],
            wrecks: vec![],
            trail: 0.0,
            spray: 0.0,
            glares: vec![],
            startled: vec![f32::MAX; map.flocks.len()],
            passed: vec![false; map.portals.len()],
            gifts,
            next_foe: 0,
            next_ship: 0,
            next_id: 1,
            rng,
            shake: 0.0,
            hurt: 0.0,
            white: 0.0,
            camera: Camera { eye: Vec3::ZERO, look: Vec3::NEG_Z, up: Vec3::Y, fov: 60.0 },
            camera_heading: 0.0,
            fov: 60.0,
            map,
        };
        g.place_camera(1.0);
        g
    }

    /// Distance flown.
    pub fn distance(&self) -> f32 {
        -self.player.pos.z
    }

    /// Moves everything to another place on the map, for pictures and tests.
    pub fn jump(&mut self, s: f32) {
        self.player.pos = vec3(self.map.way(s).x, 75.0, -s);
        self.player.vel = vec3(0.0, 0.0, -self.level.speed);
        self.player.safe = 3.0;
        self.player.roll = 0.0;
        self.player.turning = 0.0;
        self.next_foe = self.map.foes.partition_point(|f| -f.1.z < s + 200.0);
        self.next_ship = self.map.ships.partition_point(|p| -p.0.z < s + 200.0);
        self.enemies.clear();
        self.seekers.clear();
        self.shots.clear();
        self.missiles.clear();
        self.place_camera(1.0);
    }

    /// Steers along the canyon.
    pub fn pilot(&self) -> Input {
        let p = &self.player;
        let s = self.distance();
        let ahead = self.map.way(s + 95.0).x;
        let want = (ahead - p.pos.x) / 95.0;
        let turn = ((want - p.heading()) * 7.0).clamp(-1.0, 1.0);
        let height = 62.0 + 16.0 * (s / 370.0).sin();
        let climb = ((height - p.pos.y) * 0.05).clamp(-1.0, 1.0);
        let target = self.enemies.iter().any(|(_, e)| {
            let d = e.pos - p.pos;
            d.z < -30.0 && d.z > -500.0 && d.truncate().length() < -d.z * 0.12 + 6.0
        });
        Input { turn, climb, speed: 0.0, gun: target, missile: self.lock.is_some() && !self.peaceful && (self.time * 0.5).fract() < 0.01, pulse: self.threat().is_some_and(|d| d < 130.0) }
    }

    pub fn update(&mut self, dt: f32, input: Input) {
        // Small steps keep fast things from passing through thin ones
        let steps = (dt / 0.012).ceil().max(1.0) as usize;
        for i in 0..steps {
            let mut now = if self.autopilot { self.pilot() } else { input };
            now.missile &= i == 0;
            now.pulse &= i == 0;
            self.step(dt / steps as f32, now);
        }
    }

    fn step(&mut self, dt: f32, input: Input) {
        self.time += dt;
        self.message.1 -= dt;
        self.shake *= (-3.5 * dt).exp();
        self.hurt *= (-2.5 * dt).exp();
        self.white *= (-3.0 * dt).exp();
        match self.phase {
            Phase::Flying => self.fly(dt, input),
            Phase::Won(t) => {
                self.phase = Phase::Won(t + dt);
                let auto = Input { speed: 1.0, gun: false, missile: false, pulse: false, climb: 0.25, ..self.pilot() };
                self.steer(dt, auto);
            }
            Phase::Wrecked(t) if t + dt > WRECK_TIME => {
                self.player.lives -= 1;
                if self.player.lives == 0 {
                    self.phase = Phase::Lost;
                } else {
                    self.phase = Phase::Flying;
                    self.player.shield = 100.0;
                    self.player.missiles = self.player.missiles.max(3);
                    let s = (self.distance() - 120.0).max(0.0);
                    self.jump(s);
                    self.white = 0.8;
                    self.say("NEW FIGHTER");
                }
            }
            Phase::Wrecked(t) => {
                self.phase = Phase::Wrecked(t + dt);
                if self.rng.chance(dt * 14.0) {
                    let p = self.player.pos + self.rng.dir() * 4.0;
                    self.puff_smoke(p, Vec3::Y * 9.0, 5.0, 1.8, 0.14);
                }
            }
            Phase::Lost => {}
        }
        self.move_enemies(dt);
        self.move_shots(dt);
        self.move_missiles(dt);
        self.move_seekers(dt);
        self.steam(dt);
        self.move_wrecks(dt);
        self.burn(dt);
        let (here, now) = (self.distance(), self.time);
        for (f, t) in self.map.flocks.iter().zip(&mut self.startled) {
            if *t == f32::MAX && (0.0..250.0).contains(&(-f.z - here)) {
                *t = now;
            }
        }
        self.move_effects(dt);
        self.place_camera(dt);
    }

    fn say(&mut self, s: &str) {
        self.message = (s.into(), 1.6);
    }

    fn steer(&mut self, dt: f32, input: Input) {
        let p = &mut self.player;
        p.boost += (input.speed.max(0.0) - p.boost) * (1.0 - (-3.0 * dt).exp());
        // The keys change the heading; without keys it stays as it is
        p.turning += (input.turn - p.turning) * (1.0 - (-11.0 * dt).exp());
        let heading = (p.heading() + p.turning * TURN_RATE * dt).clamp(-MAX_HEADING, MAX_HEADING);
        let want = self.level.speed * (1.0 + 0.55 * input.speed.max(0.0) - 0.35 * (-input.speed).max(0.0));
        p.vel.z += (-want - p.vel.z) * (1.0 - (-1.8 * dt).exp());
        p.vel.x = heading * -p.vel.z;
        let rise = p.vel.z.abs().max(60.0) * MAX_CLIMB;
        let ease = 1.0 - (-5.0 * dt).exp();
        p.vel.y += (input.climb * rise - p.vel.y) * ease;
        // The air gets thin below the ceiling and at the sides of the map
        p.vel.y = p.vel.y.min((CEILING - p.pos.y) * 2.2);
        p.vel.x = p.vel.x.clamp((-SIDE - p.pos.x) * 1.6, (SIDE - p.pos.x) * 1.6);
        p.pos += p.vel * dt;
        let roll = -p.turning * 0.95;
        p.roll += (roll - p.roll) * (1.0 - (-7.0 * dt).exp());
    }

    pub fn attitude(&self) -> Quat {
        let v = self.player.vel;
        Quat::from_euler(EulerRot::YXZ, -(v.x / -v.z).atan(), (v.y / -v.z).atan() * 0.85, self.player.roll)
    }

    fn fly(&mut self, dt: f32, input: Input) {
        let before = self.player.pos;
        self.steer(dt, input);
        self.pass_arches(before);
        let turn = self.attitude();
        let p = &mut self.player;
        p.safe -= dt;
        p.since_hit += dt;
        p.reload -= dt;
        if p.since_hit > 6.0 {
            p.shield = (p.shield + 4.0 * dt).min(100.0);
        }
        p.regrow += dt;
        if p.regrow > 9.0 {
            p.regrow = 0.0;
            p.missiles = (p.missiles + 1).min(self.level.missiles);
        }

        // Exhaust and wing tips
        let (pos, vel, boost) = (p.pos, p.vel, p.boost);
        if self.rng.chance(dt * 60.0) {
            for x in [-1.95, 1.95] {
                let at = pos + turn * vec3(x, 0.1, 8.0);
                let color = Vec4::new(0.3, 0.75, 1.0, 0.22 + 0.3 * boost);
                self.particles.push(Particle { pos: at, vel: vel * 0.55, life: 0.4, span: 0.4, size: (1.0, 0.3), color, kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
            }
        }
        self.vapour(dt, turn);
        self.splash_behind(dt);

        let s = self.distance();
        if self.map.cities().iter().any(|c| s >= c.0 - 600.0 && s + vel.z * dt < c.0 - 600.0) && !self.peaceful {
            self.message = ("CITY DEFENSES AHEAD".into(), 2.6);
            self.sounds.push(Sfx::Alarm);
        }
        let full = self.player.pulse >= 1.0;
        self.player.pulse = (self.player.pulse + dt / PULSE_TIME).min(1.0);
        if full && (input.pulse || self.level.auto_pulse && self.threat().is_some_and(|d| d < 110.0)) {
            self.pulse();
        }

        let target = self.find_target();
        self.lock = target.map(|t| t.0);
        self.lock_part = target.map_or(0, |t| t.1);
        if input.gun && self.player.reload <= 0.0 {
            self.player.reload = RELOAD;
            self.player.gun_side *= -1.0;
            let at = pos + turn * vec3(4.4 * self.player.gun_side, -0.35, -2.5);
            let aim = self.aim(at, turn);
            self.shots.push(Shot { pos: at, vel: aim * BULLET_SPEED + vec3(0.0, 0.0, vel.z), life: 1.5, ours: true });
            self.flash(at, 1.6, vec3(0.5, 0.9, 1.0));
            // In front of the nose, so it falls on the rock and not on the fighter
            self.glare(at + aim * 26.0, vel, 0.08, 170.0, vec3(0.3, 0.8, 1.0) * 4.5);
            self.sounds.push(Sfx::Gun);
        }
        if input.missile {
            if self.player.missiles > 0 {
                self.player.missiles -= 1;
                self.player.gun_side *= -1.0;
                let at = pos + turn * vec3(3.0 * self.player.gun_side, -1.0, 0.0);
                self.missiles.push(Missile { pos: at, vel: vel + turn * vec3(self.player.gun_side * 12.0, -10.0, -60.0), target: self.lock.map(|id| (id, self.lock_part)), life: 4.0, smoke: 0.0 });
                self.sounds.push(Sfx::Launch);
            } else {
                self.say("NO MISSILES");
                self.sounds.push(Sfx::Empty);
            }
        }

        for i in 0..self.gifts.len() {
            let (kind, at, taken) = self.gifts[i];
            if taken || (at.z - pos.z).abs() > 6.0 || at.distance(pos) > 13.0 {
                continue;
            }
            self.gifts[i].2 = true;
            self.sounds.push(Sfx::Gift);
            match kind {
                Gift::Shield => {
                    self.player.shield = (self.player.shield + 40.0).min(100.0);
                    self.say("SHIELD +40");
                }
                Gift::Missiles => {
                    self.player.missiles = (self.player.missiles + 3).min(self.level.missiles + 4);
                    self.say("MISSILES +3");
                }
                Gift::Points => self.say("+250"),
            }
            self.score += 250;
            let color = gift_color(kind);
            for _ in 0..26 {
                let d = self.rng.dir();
                self.particles.push(Particle {
                    pos: at + d * 6.0,
                    vel: d * 30.0 + vel * 0.8,
                    life: 0.6,
                    span: 0.6,
                    size: (1.4, 0.2),
                    color: color.extend(0.9),
                    kind: 0.0,
                    turn: 0.0,
                    drag: 1.0,
                    fall: 0.0,
                });
            }
        }

        if self.crashed(turn) {
            self.wreck();
        } else if self.distance() > self.map.length {
            self.phase = Phase::Won(0.0);
            self.score += 1000 * self.player.lives + self.player.shield as u32 * 10;
            self.sounds.push(Sfx::Win);
            self.message = ("LEVEL COMPLETE".into(), 5.0);
            self.white = 0.7;
        }
    }

    /// Points for every arch and bridge, once.
    fn pass_arches(&mut self, before: Vec3) {
        let now = self.player.pos;
        let near = self.map.portals.partition_point(|a| a.pos.z > now.z + 150.0);
        let through = self.map.portals[near..]
            .iter()
            .take_while(|a| a.pos.z > now.z - 150.0)
            .position(|a| a.local(before).z > 0.0 && a.local(now).z <= 0.0 && a.inside(now));
        let Some(i) = through.map(|i| i + near).filter(|&i| !self.passed[i]) else { return };
        self.passed[i] = true;
        self.score += ARCH_POINTS;
        self.sounds.push(Sfx::Gift);
        if !self.peaceful {
            let what = if self.map.portals[i].shape.spring > 0.0 { "UNDER THE BRIDGE" } else { "THROUGH THE ARCH" };
            self.message = (format!("{what}  +{ARCH_POINTS}"), 1.4);
        }
    }

    /// Thin white lines from the wing tips in hard turns and at full speed.
    fn vapour(&mut self, dt: f32, turn: Quat) {
        const STEP: f32 = 0.55;
        let (pos, vel) = (self.player.pos, self.player.vel);
        let strength = smoothstep(0.55, 0.95, self.player.turning.abs()).max(0.6 * smoothstep(0.5, 1.0, self.player.boost));
        self.trail += vel.length() * dt;
        while self.trail > STEP {
            self.trail -= STEP;
            if strength < 0.05 {
                continue;
            }
            for x in [-7.1, 7.1] {
                let at = pos + turn * vec3(x, -0.3, 5.0) - vel.normalize() * self.trail;
                let color = Vec4::new(0.85, 0.93, 1.0, 0.26 * strength);
                // The camera is close behind, so a short trail is enough
                self.particles.push(Particle { pos: at, vel: Vec3::ZERO, life: 0.4, span: 0.4, size: (0.5, 1.3), color, kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
            }
        }
    }

    /// Two fans of spray when the fighter flies low over water.
    fn splash_behind(&mut self, dt: f32) {
        let (pos, vel) = (self.player.pos, self.player.vel);
        let strength = smoothstep(24.0, 9.0, pos.y);
        self.spray += vel.length() * dt * strength;
        while self.spray > 3.2 {
            self.spray -= 3.2;
            let at = vec3(pos.x, 0.4, pos.z - 12.0) - vel.normalize() * self.spray;
            if self.map.height(at.x, -at.z) > -0.4 {
                continue;
            }
            // Drawn along by the fighter, or it would be out of sight at once
            for side in [-1.0, 1.0] {
                let out = vec3(side * self.rng.range(8.0, 20.0), self.rng.range(11.0, 21.0) * strength, 0.0) + vel * 0.82;
                self.mist(at + Vec3::X * side * 5.5, out, 0.8, 0.9, 0.6 * strength, 24.0);
            }
        }
    }

    /// White drops in the air: spray and the foot of waterfalls.
    fn mist(&mut self, pos: Vec3, vel: Vec3, size: f32, life: f32, thick: f32, fall: f32) {
        let turn = self.rng.range(0.0, 6.28);
        let color = Vec3::splat(0.95).lerp(vec3(0.45, 0.52, 0.85), self.level.look.night).extend(thick);
        self.particles.push(Particle { pos, vel, life, span: life, size: (size, size * 3.0), color, kind: 3.0, turn, drag: 0.8, fall });
    }

    /// Falls burning, and bursts on the ground or sinks.
    fn move_wrecks(&mut self, dt: f32) {
        let mut wrecks = std::mem::take(&mut self.wrecks);
        wrecks.retain_mut(|w| {
            w.vel.y -= 38.0 * dt;
            w.pos += w.vel * dt;
            w.turn = (Quat::from_scaled_axis(w.spin * dt) * w.turn).normalize();
            w.smoke -= dt;
            if w.smoke <= 0.0 {
                w.smoke = 0.05;
                self.puff_smoke(w.pos, Vec3::Y * 3.0, 1.7, 1.7, 0.13);
                self.particles.push(Particle { pos: w.pos, vel: w.vel * 0.7, life: 0.25, span: 0.25, size: (4.5, 1.5), color: Vec4::new(1.4, 0.6, 0.15, 0.9), kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
            }
            let ground = self.map.height(w.pos.x, -w.pos.z);
            if w.pos.y > ground.max(0.0) && !self.map.hits_object(w.pos, 1.0) {
                return w.pos.z < self.player.pos.z + 60.0;
            }
            if ground < 0.0 && w.pos.y <= 0.0 {
                for _ in 0..12 {
                    let vel = vec3(self.rng.range(-9.0, 9.0), self.rng.range(12.0, 30.0), self.rng.range(-9.0, 9.0));
                    self.mist(vec3(w.pos.x, 0.5, w.pos.z), vel, 2.0, 1.4, 0.8, 26.0);
                }
            } else {
                self.explode(w.pos, 0.65);
            }
            false
        });
        wrecks.append(&mut self.wrecks);
        self.wrecks = wrecks;
    }

    /// Burns every enemy missile and shot around the fighter, and mines too.
    fn pulse(&mut self) {
        let p = self.player.pos;
        self.player.pulse = 0.0;
        self.sounds.push(Sfx::Pulse);
        self.shake += 0.4;
        for (size, life) in [(PULSE_RANGE, 0.55), (PULSE_RANGE * 0.6, 0.7)] {
            let color = Vec4::new(0.35, 0.9, 1.3, 1.0);
            self.particles.push(Particle { pos: p, vel: self.player.vel, life, span: life, size: (4.0, size), color, kind: 2.0, turn: 0.0, drag: 0.0, fall: 0.0 });
        }
        self.glares.push(Glare { pos: p, vel: self.player.vel, life: 0.7, span: 0.7, range: PULSE_RANGE, color: vec3(0.25, 0.8, 1.2) * 5.0, ring: true });
        let near = |x: Vec3| x.distance(p) < PULSE_RANGE;
        self.shots.retain(|s| s.ours || !near(s.pos));
        let gone: Vec<Vec3> = self.seekers.iter().map(|s| s.pos).filter(|&x| near(x)).collect();
        self.seekers.retain(|s| !near(s.pos));
        for at in gone {
            self.score += 50;
            self.explode(at, 0.7);
        }
        let mines: Vec<u64> = self.enemies.iter().filter(|(_, e)| e.kind == Foe::Mine && near(e.pos)).map(|e| e.0).collect();
        mines.into_iter().for_each(|id| self.destroy(id, true));
    }

    /// Distance of the nearest missile that is still coming closer.
    pub fn threat(&self) -> Option<f32> {
        let p = self.player.pos;
        self.seekers.iter().filter(|s| s.pos.z < p.z).map(|s| s.pos.distance(p)).min_by(f32::total_cmp)
    }

    fn move_seekers(&mut self, dt: f32) {
        let (p, v) = (self.player.pos, self.player.vel);
        let flying = self.phase == Phase::Flying;
        self.alarm -= dt;
        if self.threat().is_some() && flying && self.alarm <= 0.0 {
            self.alarm = 0.45;
            self.sounds.push(Sfx::Alarm);
        }
        let mut seekers = std::mem::take(&mut self.seekers);
        seekers.retain_mut(|s| {
            s.life -= dt;
            let from = s.pos;
            let speed = (s.vel.length() + 70.0 * dt).min(self.level.speed * 0.6 + 75.0);
            // Turns slowly, so a sharp turn at the right time shakes it off
            if s.pos.z < p.z - 12.0 && flying {
                let t = s.pos.distance(p) / (speed - v.z);
                let want = (p + v * t * 0.8 - s.pos).normalize();
                s.vel = s.vel.normalize().lerp(want, 1.0 - (-2.4 * dt).exp());
            } else {
                s.life = s.life.min(0.7);
            }
            s.vel = s.vel.normalize() * speed;
            s.pos += s.vel * dt;
            s.smoke -= dt;
            if s.smoke <= 0.0 {
                s.smoke = 0.03;
                let back = s.pos - s.vel.normalize() * 3.5;
                self.puff_smoke(back, Vec3::ZERO, 1.0, 0.9, 0.5);
                self.particles.push(Particle { pos: back, vel: s.vel, life: 0.15, span: 0.15, size: (4.0, 1.5), color: Vec4::new(1.6, 0.35, 0.6, 1.0), kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
            }
            // Both move: measured in the view of the fighter
            if flying && to_segment(p, from + v * dt, s.pos) < 5.0 {
                self.explode(s.pos, 0.8);
                self.damage(self.level.enemy_damage * 2.2);
                return false;
            }
            if s.life <= 0.0 || s.pos.y < self.map.surface(s.pos.x, -s.pos.z) || self.map.hits_object(s.pos, 0.3) {
                self.explode(s.pos, 0.7);
                return false;
            }
            true
        });
        seekers.append(&mut self.seekers);
        self.seekers = seekers;
    }

    /// Nose, tail and wing tips against ground, water, buildings and trees.
    fn crashed(&self, turn: Quat) -> bool {
        [vec3(0.0, -0.4, -7.5), vec3(0.0, -0.6, 5.0), vec3(-6.2, -0.3, 3.5), vec3(6.2, -0.3, 3.5)].iter().any(|&c| {
            let p = self.player.pos + turn * c;
            p.y < self.map.surface(p.x, -p.z) + 0.3 || self.map.hits_object(p, 0.4) || self.enemies.iter().any(|(_, e)| e.kind == Foe::Battleship && e.gap(p) < 0.5)
        })
    }

    fn wreck(&mut self) {
        let p = self.player.pos;
        self.phase = Phase::Wrecked(0.0);
        self.player.shield = 0.0;
        self.lock = None;
        self.explode(p, 1.9);
        for k in 0..26 {
            let d = self.rng.dir();
            let color = hex([0xe9edf4, 0xf0592a, 0x8f9bb0][k % 3]);
            self.shards.push(Shard {
                pos: p + d * 2.0,
                vel: (d + Vec3::Y * 0.7) * self.rng.range(14.0, 46.0) + self.player.vel * 0.22,
                turn: Quat::IDENTITY,
                spin: self.rng.dir() * 9.0,
                life: 3.5,
                size: self.rng.range(0.8, 2.4),
                color,
            });
        }
        self.player.vel = vec3(0.0, 0.0, -1.0);
        self.shake = 2.4;
        self.white = 0.35;
        self.message = (if self.player.lives > 1 { "FIGHTER LOST" } else { "GAME OVER" }.into(), 2.4);
    }

    fn damage(&mut self, amount: f32) {
        if self.phase != Phase::Flying || self.player.safe > 0.0 || self.peaceful {
            return;
        }
        self.player.shield -= amount;
        self.player.since_hit = 0.0;
        self.hurt = 1.0;
        self.shake += 0.7;
        self.sounds.push(Sfx::Hit);
        if self.player.shield <= 0.0 {
            self.wreck();
        }
    }

    /// Where the nose points, bent a little towards an enemy close to the line of fire.
    fn aim(&self, from: Vec3, turn: Quat) -> Vec3 {
        let nose = turn * Vec3::NEG_Z;
        let speed = BULLET_SPEED;
        let missiles = self.seekers.iter().map(|s| (s.pos, s.vel));
        self.enemies
            .iter()
            .flat_map(|(_, e)| e.targets().map(|(_, at)| (at, e.vel)))
            .chain(missiles)
            .filter_map(|(pos, vel)| {
                let t = pos.distance(from) / (speed - self.player.vel.z);
                // The shot also moves forward with the fighter
                let d = (pos + vel * t - from - vec3(0.0, 0.0, self.player.vel.z) * t).normalize();
                let near = d.dot(nose);
                let far = pos.distance(from);
                // Near enemies count more than far ones that are better in line
                (near > 0.985 && pos.z < from.z - 15.0 && far < 900.0).then_some((near - far * 0.00002, d))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(nose, |x| x.1)
    }

    fn find_target(&self) -> Option<(u64, usize)> {
        let p = self.player.pos;
        let nose = self.attitude() * Vec3::NEG_Z;
        self.enemies
            .iter()
            .flat_map(|(id, e)| e.targets().map(move |(part, at)| (id, e, part, at)))
            .filter_map(|(id, e, part, at)| {
                let d = at - p;
                let far = d.length();
                let c = d.dot(nose) / far;
                (e.kind != Foe::Mine && far < LOCK_RANGE && far > 25.0 && c > 0.9).then_some((c - far * 0.00006, (*id, part)))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }

    fn spawn(&mut self, kind: Foe, at: Vec3) {
        if self.peaceful || matches!(self.phase, Phase::Won(_)) {
            return;
        }
        let hp = [2.0, 4.0, 5.0, 1.0, 8.0, self.level.ship_hp][kind as usize];
        let phase = self.rng.range(0.0, 6.28);
        // Fighters come from above
        let pos = if kind == Foe::Fighter { at + vec3(0.0, 160.0, 0.0) } else { at };
        self.enemies.push((self.next_id, Enemy { kind, pos, vel: Vec3::ZERO, hp, flash: 0.0, home: at, side: 1.0, drift: 1.0, age: 0.0, reload: self.rng.range(0.6, 1.0) * self.level.enemy_reload, phase, hunt: Hunt::default(), parts: PARTS.map(|p| if kind == Foe::Battleship { p.share * hp } else { 0.0 }) }));
        self.next_id += 1;
    }

    fn move_enemies(&mut self, dt: f32) {
        while let Some(&(kind, at)) = self.map.foes.get(self.next_foe) {
            // Mines and turrets stand there from afar; flyers appear closer
            let reach = if matches!(kind, Foe::Fighter) { 520.0 } else { 1500.0 };
            if -at.z - self.distance() > reach {
                break;
            }
            self.next_foe += 1;
            self.spawn(kind, at);
        }
        while let Some(&(cross, side)) = self.map.ships.get(self.next_ship).filter(|p| -p.0.z - self.distance() < SHIP_SEEN) {
            self.next_ship += 1;
            // Is above the route when the player gets there
            let left = (-cross.z - self.distance()) / self.level.speed;
            self.spawn(Foe::Battleship, cross - Vec3::X * side * SHIP_SPEED * left);
            if let Some((_, e)) = self.enemies.last_mut().filter(|e| e.1.kind == Foe::Battleship) {
                e.side = side;
            }
        }

        let (p, v) = (self.player.pos, self.player.vel);
        let flying = self.phase == Phase::Flying;
        let mut fire = vec![];
        let mut launch = vec![];
        let mut bumps = vec![];
        let mut spotted = false;
        let mut burnt = vec![];
        for (id, e) in &mut self.enemies {
            e.age += dt;
            e.flash = (e.flash - dt * 7.0).max(0.0);
            let old = e.pos;
            match e.kind {
                Foe::Drone => {
                    let t = e.age * 0.9 + e.phase;
                    // Drifts away slowly, so there is time to aim
                    e.home.z -= dt * 25.0 * (smoothstep(700.0, 300.0, p.z - e.pos.z));
                    e.pos = e.home + vec3(t.sin() * 17.0, (t * 1.6).sin() * 9.0, 0.0);
                    e.pos.y = e.pos.y.max(self.map.surface(e.pos.x, -e.pos.z) + 12.0);
                }
                Foe::Fighter => {
                    let t = e.age;
                    // Stays ahead of the player and weaves; tired after a while
                    let ahead = if t < 13.0 { 190.0 + 60.0 * (t * 0.6 + e.phase).sin() } else { 190.0 + (t - 13.0) * 90.0 };
                    let s = -p.z + ahead;
                    let w = self.map.way(s);
                    let x = lerp(w.x, p.x, 0.4) + (t * 1.1 + e.phase).sin() * w.half * 0.55;
                    let y = lerp(80.0, p.y, 0.6) + (t * 1.7 + e.phase).cos() * 16.0;
                    let y = y.max(self.map.surface(x, s) + 14.0).max(self.map.surface(x, s + 40.0) + 14.0);
                    let k = 1.0 - (-2.2 * dt).exp();
                    e.pos += (vec3(x, y, -s) - e.pos) * k + vec3(0.0, 0.0, if flying { v.z * dt * (1.0 - k) } else { -90.0 * dt });
                }
                Foe::Turret | Foe::Launcher => {}
                Foe::Battleship => {
                    if e.parts[ENGINES] <= 0.0 {
                        // Drifts on, sinks and burns out
                        e.drift += (0.25 - e.drift) * (1.0 - (-0.8 * dt).exp());
                        e.home.y = (e.home.y - 6.0 * dt).max(SINK_TO.min(e.home.y));
                        e.hp -= self.level.ship_hp * 0.06 * dt;
                        if e.hp <= 0.0 {
                            burnt.push(*id);
                        }
                    }
                    e.home.x += e.side * SHIP_SPEED * e.drift * dt;
                    e.pos = e.home + Vec3::Y * (e.age * 0.4 + e.phase).sin() * 2.5;
                    if e.parts[LIGHT] > 0.0 {
                        spotted |= e.hunt.search(e.place(LIGHT), p, flying, e.age + e.phase, &self.map, dt);
                    } else {
                        e.hunt.caught = false;
                    }
                }
                Foe::Mine => e.pos.y = e.home.y + (e.age * 1.3 + e.phase).sin() * 5.0,
            }
            if dt > 0.0 {
                e.vel = (e.pos - old) / dt;
            }
            if !flying {
                continue;
            }
            let d = p - e.pos;
            let far = d.length();
            if e.kind != Foe::Battleship && far < radius(e.kind) + 4.0 {
                bumps.push(*id);
                continue;
            }
            e.reload -= dt;
            if e.kind == Foe::Launcher {
                if e.reload <= 0.0 && d.z > 170.0 && far < 850.0 {
                    e.reload = self.level.enemy_reload * self.rng.range(1.6, 2.2);
                    launch.push(e.pos + Vec3::Y * 13.0);
                }
                continue;
            }
            let ship = e.kind == Foe::Battleship;
            let guns: Vec<usize> = GUNS.into_iter().filter(|&g| e.parts[g] > 0.0).collect();
            if ship && guns.is_empty() {
                continue;
            }
            if e.kind != Foe::Mine && e.reload <= 0.0 && d.z > 70.0 && far < if ship { 800.0 } else { 620.0 } {
                e.reload = self.level.enemy_reload * self.rng.range(0.8, 1.3) * match (ship, e.hunt.caught) {
                    (false, _) => 1.0,
                    (_, true) => 0.3,
                    (_, false) => 0.8,
                } * if ship && guns.len() == 1 { 1.9 } else { 1.0 };
                let blind = ship && e.parts[LIGHT] <= 0.0;
                let t = far / (190.0 - v.z * 0.6);
                let miss = self.rng.dir() * far * if blind { 0.09 } else { 0.022 };
                let gun = if ship { e.place(guns[self.rng.below(guns.len())]) + vec3(self.rng.range(-8.0, 8.0), -3.0, 6.0) } else { e.pos };
                // They only know where the search light points
                let goal = if ship && !e.hunt.caught && !blind { e.hunt.at } else { p };
                fire.push((gun, (goal + v * t + miss - gun) / t));
            }
        }
        burnt.into_iter().for_each(|id| self.destroy(id, true));
        if spotted {
            self.sounds.push(Sfx::Alarm);
        }
        for (from, vel) in fire {
            self.shots.push(Shot { pos: from + vel.normalize() * 4.0, vel, life: 4.0, ours: false });
            self.flash(from, 4.0, vec3(1.0, 0.5, 0.2));
            self.glare(from, Vec3::ZERO, 0.12, 90.0, vec3(1.0, 0.45, 0.15) * 4.0);
            self.sounds.push(Sfx::EnemyGun);
        }
        for from in launch {
            if self.seekers.len() <= self.map.level / 2 + 1 {
                let to = (p - from).normalize();
                self.seekers.push(Seeker { pos: from, vel: (to + Vec3::Y * 0.7).normalize() * 70.0, life: 9.0, smoke: 0.0 });
                self.sounds.push(Sfx::Launch);
                self.explode(from, 0.3);
            }
        }
        for id in bumps {
            self.destroy(id, false);
            self.damage(35.0);
        }
        self.enemies.retain(|(_, e)| {
            let ship = e.kind == Foe::Battleship;
            e.pos.z < p.z + if ship { 120.0 } else { 40.0 } && e.pos.z > p.z - if ship { 3400.0 } else { 1700.0 }
        });
    }

    fn hit(&mut self, id: u64, power: f32, at: Vec3) {
        let Some((_, e)) = self.enemies.iter_mut().find(|e| e.0 == id) else { return };
        e.hp -= power;
        e.flash = 1.0;
        let near = (0..PARTS.len()).filter(|&i| e.parts[i] > 0.0).map(|i| (e.place(i), i)).min_by(|a, b| a.0.distance(at).total_cmp(&b.0.distance(at)));
        if let Some((place, i)) = near.filter(|n| n.0.distance(at) < PART_SIZE) {
            e.parts[i] -= power;
            if e.parts[i] <= 0.0 && e.hp > 0.0 {
                self.score += 300;
                self.explode(place, 1.8);
                self.message = (format!("{} DESTROYED  +300", PARTS[i].name), 1.6);
                for _ in 0..10 {
                    let d = self.rng.dir();
                    let size = self.rng.range(1.5, 5.0);
                    self.shards.push(Shard { pos: place + d * 5.0, vel: d * 34.0 + Vec3::Y * 8.0, turn: Quat::IDENTITY, spin: d * 6.0, life: 2.6, size, color: hex(0x565c78) });
                }
                return;
            }
        }
        if e.hp <= 0.0 {
            self.destroy(id, true);
        }
    }

    fn destroy(&mut self, id: u64, scored: bool) {
        let Some(i) = self.enemies.iter().position(|e| e.0 == id) else { return };
        let (_, e) = self.enemies.swap_remove(i);
        if scored {
            self.kills += 1;
            self.score += [100, 200, 300, 50, 400, 1500][e.kind as usize];
        }
        if e.kind == Foe::Battleship {
            for i in -5..=5 {
                let at = e.pos + vec3(i as f32 * 27.0 * SHIP_SIZE, self.rng.range(-12.0, 12.0), self.rng.range(-20.0, 30.0));
                self.explode(at, 3.2);
            }
            for k in 0..60 {
                let d = self.rng.dir();
                let color = hex([0x565c78, 0xa8323c, 0x343850][k % 3]);
                let pos = e.pos + d * SHIP * 0.8;
                self.shards.push(Shard { pos, vel: d * 40.0 + Vec3::Y * 12.0, turn: Quat::IDENTITY, spin: d * 3.0, life: 4.0, size: self.rng.range(4.0, 15.0), color });
            }
            self.white = 0.3;
            self.message = ("BATTLESHIP DESTROYED  +1500".into(), 2.6);
            return;
        }
        self.explode(e.pos, if e.kind == Foe::Mine { 1.5 } else { 1.1 });
        if let Some((model, size)) = match e.kind {
            Foe::Drone => Some((Model::Drone, 1.35)),
            Foe::Fighter => Some((Model::Raider, 1.0)),
            _ => None,
        } {
            let spin = self.rng.dir() * self.rng.range(2.0, 4.5);
            let vel = e.vel.clamp_length_max(120.0) * 0.6 + self.rng.dir() * 6.0 + Vec3::Y * 4.0;
            self.wrecks.push(Wreck { model, pos: e.pos, vel, turn: Quat::IDENTITY, spin, size, smoke: 0.0 });
        }
        for _ in 0..8 {
            let d = self.rng.dir();
            self.shards.push(Shard { pos: e.pos + d, vel: d * 28.0 + e.vel * 0.5 + Vec3::Y * 10.0, turn: Quat::IDENTITY, spin: d * 11.0, life: 1.8, size: 1.1, color: hex(0x59607a) });
        }
    }

    fn move_shots(&mut self, dt: f32) {
        let mut shots = std::mem::take(&mut self.shots);
        shots.retain_mut(|s| {
            let from = s.pos;
            s.pos += s.vel * dt;
            s.life -= dt;
            if s.ours {
                let struck = self.enemies.iter().find(|(_, e)| e.touched(from, s.pos, 1.2)).map(|e| e.0);
                if let Some(i) = self.seekers.iter().position(|m| to_segment(m.pos, from, s.pos) < 4.5) {
                    let at = self.seekers.swap_remove(i).pos;
                    self.score += 50;
                    self.explode(at, 0.8);
                    return false;
                }
                if let Some(id) = struck {
                    self.sparks(s.pos, vec3(0.6, 0.9, 1.0));
                    self.sounds.push(Sfx::Strike);
                    self.hit(id, 1.0, s.pos);
                    return false;
                }
            } else if self.phase == Phase::Flying && to_segment(self.player.pos, from, s.pos) < 3.6 {
                self.sparks(s.pos, vec3(1.0, 0.6, 0.3));
                self.damage(self.level.enemy_damage);
                return false;
            }
            if s.pos.y < self.map.surface(s.pos.x, -s.pos.z) || self.map.hits_object(s.pos, 0.2) {
                if s.ours {
                    self.sparks(s.pos, vec3(1.0, 0.8, 0.5));
                }
                return false;
            }
            s.life > 0.0
        });
        shots.append(&mut self.shots);
        self.shots = shots;
    }

    fn move_missiles(&mut self, dt: f32) {
        let mut missiles = std::mem::take(&mut self.missiles);
        missiles.retain_mut(|m| {
            m.life -= dt;
            let target = m.target.and_then(|(id, part)| self.enemies.iter().find(|e| e.0 == id).map(|e| (&e.1, part))).map(|(e, part)| {
                let at = e.goal(part, m.pos);
                at + e.vel * (at.distance(m.pos) / 420.0)
            });
            let speed = m.vel.length() + 330.0 * dt;
            let speed = speed.min(self.level.speed + 330.0);
            let want = target.map_or(vec3(0.0, 0.0, -1.0), |t| (t - m.pos).normalize());
            m.vel = m.vel.normalize().lerp(want, 1.0 - (-6.0 * dt).exp()).normalize() * speed;
            let from = m.pos;
            m.pos += m.vel * dt;
            m.smoke -= dt;
            if m.smoke <= 0.0 {
                m.smoke = 0.008;
                let back = m.pos - m.vel.normalize() * 2.4;
                self.puff_smoke(back, Vec3::ZERO, 0.65, 0.42, 0.75);
                self.particles.push(Particle { pos: back, vel: m.vel * 0.8, life: 0.12, span: 0.12, size: (1.8, 0.4), color: Vec4::new(1.0, 0.6, 0.2, 1.0), kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
            }
            let near = self.enemies.iter().any(|(_, e)| e.touched(from, m.pos, 3.0));
            let ground = m.pos.y < self.map.surface(m.pos.x, -m.pos.z) || self.map.hits_object(m.pos, 0.4);
            if near || ground || m.life <= 0.0 {
                self.explode(m.pos, 1.3);
                let hit: Vec<u64> = self.enemies.iter().filter(|(_, e)| e.gap(m.pos) < 24.0).map(|e| e.0).collect();
                hit.into_iter().for_each(|id| self.hit(id, 6.0, m.pos));
                return false;
            }
            true
        });
        missiles.append(&mut self.missiles);
        self.missiles = missiles;
    }

    fn flash(&mut self, pos: Vec3, size: f32, color: Vec3) {
        let vel = self.player.vel;
        self.particles.push(Particle { pos, vel, life: 0.07, span: 0.07, size: (size, size * 0.4), color: color.extend(1.0), kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
    }

    fn glare(&mut self, pos: Vec3, vel: Vec3, life: f32, range: f32, color: Vec3) {
        self.glares.push(Glare { pos, vel, life, span: life, range, color, ring: false });
    }

    fn sparks(&mut self, pos: Vec3, color: Vec3) {
        for _ in 0..7 {
            let vel = self.rng.dir() * self.rng.range(10.0, 34.0);
            self.particles.push(Particle { pos, vel, life: 0.35, span: 0.35, size: (0.8, 0.1), color: (color * 1.6).extend(1.0), kind: 0.0, turn: 0.0, drag: 2.0, fall: 20.0 });
        }
    }

    fn puff_smoke(&mut self, pos: Vec3, vel: Vec3, size: f32, life: f32, shade: f32) {
        let turn = self.rng.range(0.0, 6.28);
        let color = Vec3::splat(shade).extend(0.8);
        self.particles.push(Particle { pos, vel, life, span: life, size: (size, size * 2.6), color, kind: 1.0, turn, drag: 1.0, fall: 0.0 });
    }

    /// Fire and smoke where parts of battleships were.
    fn burn(&mut self, dt: f32) {
        let mut at = vec![];
        for (_, e) in self.enemies.iter().filter(|(_, e)| e.kind == Foe::Battleship) {
            at.extend((0..PARTS.len()).filter(|&i| e.parts[i] <= 0.0).map(|i| (e.place(i), if i == ENGINES { 1.7 } else { 1.0 })));
        }
        for (pos, size) in at {
            if self.rng.chance(dt * 9.0) {
                let d = self.rng.dir() * 5.0 * size;
                self.puff_smoke(pos + d, vec3(0.0, 9.0, 0.0), 5.0 * size, 2.0, 0.16);
                self.particles.push(Particle { pos: pos + d * 0.6, vel: Vec3::Y * 7.0, life: 0.5, span: 0.5, size: (9.0 * size, 3.0), color: Vec4::new(1.5, 0.6, 0.15, 0.9), kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
            }
        }
    }

    /// Where lava meets the river, and the mist of waterfalls.
    fn steam(&mut self, dt: f32) {
        let s = self.distance();
        for i in 0..self.map.falls.len() {
            let f = self.map.falls[i];
            if !(-30.0..900.0).contains(&(f.s - s)) || !self.rng.chance(dt * if f.hot { 7.0 } else { 13.0 }) {
                continue;
            }
            let pos = vec3(f.end.x, 1.5, f.end.z - f.wind(f.end) + self.rng.range(-11.0, 11.0));
            let vel = vec3(self.rng.range(-2.0, 2.0), self.rng.range(7.0, 12.0), 0.0);
            if !f.hot {
                // A cloud of drops stands over the pool
                let foot = f.foot + vec3(-f.side * self.rng.range(2.0, 12.0), self.rng.range(0.0, 5.0), -f.wind(f.foot) + self.rng.range(-13.0, 13.0));
                let vel = vec3(-f.side * self.rng.range(3.0, 9.0), self.rng.range(4.0, 11.0), self.rng.range(-4.0, 4.0));
                self.mist(foot, vel, 5.0, 2.6, 0.30, 0.0);
                continue;
            }
            self.puff_smoke(pos, vel, 2.6, 2.2, 0.85);
            // Sparks where the fall hits the valley
            if f.s - s < 500.0 {
                let pos = f.foot - Vec3::Z * (f.wind(f.foot) + self.rng.range(-6.0, 6.0));
                let vel = vec3(-f.side * self.rng.range(3.0, 14.0), self.rng.range(9.0, 24.0), self.rng.range(-7.0, 7.0));
                self.particles.push(Particle { pos, vel, life: 1.5, span: 1.5, size: (0.75, 0.2), color: Vec4::new(2.2, 0.8, 0.15, 1.0), kind: 0.0, turn: 0.0, drag: 0.5, fall: 16.0 });
            }
        }
    }

    fn explode(&mut self, pos: Vec3, size: f32) {
        let far = pos.distance(self.player.pos);
        self.sounds.push(Sfx::Blast((1.0 - far / 900.0).clamp(0.1, 1.0) * size.min(1.6)));
        self.shake += (1.0 - far / 160.0).max(0.0) * size * 0.6;
        // Explosions side by side share one light
        let range = 150.0 * size.sqrt();
        match self.glares.iter_mut().find(|g| !g.ring && g.span == BLAST && g.span - g.life < 0.08 && g.pos.distance(pos) < 70.0) {
            Some(g) => g.range = (g.range + 25.0).max(range).min(420.0),
            None => self.glare(pos, Vec3::ZERO, BLAST, range, vec3(1.0, 0.55, 0.22) * 8.0),
        }
        // A short white flash, a ring of air, then a ball of fire that turns into smoke and stays
        self.particles.push(Particle { pos, vel: Vec3::ZERO, life: 0.16, span: 0.16, size: (30.0 * size, 14.0 * size), color: Vec4::new(1.6, 1.4, 1.1, 1.0), kind: 0.0, turn: 0.0, drag: 0.0, fall: 0.0 });
        self.particles.push(Particle { pos, vel: Vec3::ZERO, life: 0.5, span: 0.5, size: (3.0, 32.0 * size), color: Vec4::new(1.0, 0.8, 0.6, 0.45), kind: 2.0, turn: 0.0, drag: 0.0, fall: 0.0 });
        for i in 0..(16.0 * size.min(2.0)) as usize {
            let d = self.rng.dir();
            let smoke = i % 3 == 2;
            let speed = self.rng.range(8.0, 30.0) * size;
            let life = if smoke { self.rng.range(2.0, 3.4) } else { self.rng.range(0.7, 1.3) };
            let color = if smoke { Vec3::splat(self.rng.range(0.10, 0.17)) } else { [vec3(2.6, 1.35, 0.35), vec3(2.3, 0.8, 0.14)][i % 2] };
            let turn = self.rng.range(0.0, 6.28);
            let (from, to) = if smoke { (4.0, 11.0) } else { (3.6, 7.5) };
            self.particles.push(Particle { pos: pos + d * 2.0 * size, vel: d * speed + Vec3::Y * 4.0, life, span: life, size: (from * size, to * size), color: color.extend(if smoke { 0.75 } else { 1.0 }), kind: 1.0, turn, drag: 2.8, fall: if smoke { -5.0 } else { -3.0 } });
        }
        for _ in 0..(14.0 * size) as usize {
            let vel = self.rng.dir() * self.rng.range(30.0, 90.0) * size.sqrt();
            let life = self.rng.range(0.4, 1.0);
            self.particles.push(Particle { pos, vel, life, span: life, size: (1.3, 0.2), color: Vec4::new(2.0, 1.1, 0.4, 1.0), kind: 0.0, turn: 0.0, drag: 1.2, fall: 30.0 });
        }
    }

    fn move_effects(&mut self, dt: f32) {
        self.particles.retain_mut(|p| {
            p.life -= dt;
            p.vel *= (-p.drag * dt).exp();
            p.vel.y -= p.fall * dt;
            p.pos += p.vel * dt;
            p.life > 0.0
        });
        self.glares.retain_mut(|g| {
            g.life -= dt;
            g.pos += g.vel * dt;
            g.life > 0.0
        });
        let extra = self.particles.len().saturating_sub(3000);
        self.particles.drain(..extra);
        let map = &self.map;
        self.shards.retain_mut(|s| {
            s.life -= dt;
            s.vel.y -= 32.0 * dt;
            s.pos += s.vel * dt;
            s.turn = (Quat::from_scaled_axis(s.spin * dt) * s.turn).normalize();
            let low = map.surface(s.pos.x, -s.pos.z) + 0.3;
            if s.pos.y < low {
                s.pos.y = low;
                s.vel = vec3(s.vel.x * 0.6, s.vel.y.abs() * 0.35, s.vel.z * 0.6);
                s.spin *= 0.6;
            }
            s.life > 0.0
        });
    }

    fn place_camera(&mut self, dt: f32) {
        let p = &self.player;
        let ease = |k: f32| if dt >= 1.0 { 1.0 } else { 1.0 - (-k * dt).exp() };
        let old = self.camera;
        self.camera_heading += (p.heading() - self.camera_heading) * ease(4.5);
        let a = self.camera_heading.atan() * 0.9;
        let ahead = vec3(a.sin(), 0.0, -a.cos());
        let (eye, look) = match self.phase {
            Phase::Wrecked(t) => {
                // Rises and looks back at the wreck
                let a = t * 0.35;
                (p.pos + vec3(a.sin() * 78.0, 30.0 + t * 7.0, a.cos() * 78.0), p.pos + Vec3::Y * 6.0)
            }
            Phase::Won(t) if t > 0.8 => (vec3(old.eye.x, old.eye.y, old.eye.z - 60.0 * dt.min(0.1)), p.pos),
            _ => (
                p.pos - ahead * (19.0 + p.boost * 4.5) + Vec3::Y * (5.2 - p.vel.y * 0.045),
                p.pos + ahead * 60.0 + Vec3::Y * (2.6 + p.vel.y * 0.13),
            ),
        };
        let k = ease(if matches!(self.phase, Phase::Wrecked(_)) { 2.5 } else { 11.0 });
        // Forward motion is followed without delay, or the fighter would run away
        let mut at = old.eye.lerp(eye, k);
        if !matches!(self.phase, Phase::Wrecked(_)) {
            (at.x, at.z) = (eye.x, eye.z);
        }
        at.y = at.y.max(self.map.surface(at.x, -at.z) + 2.5);
        let look = if matches!(self.phase, Phase::Flying) { look } else { old.look.lerp(look, ease(6.0)) };
        // Wider the faster it goes
        let speed = (-p.vel.z / self.level.speed).clamp(0.65, 1.55);
        self.fov += (60.0 + 34.0 * (speed - 1.0) - self.fov) * ease(3.0);
        let shake = vec3((self.time * 61.0).sin(), (self.time * 73.0).cos(), 0.0) * self.shake.min(2.5) * 0.45;
        let up = Quat::from_rotation_z(p.roll * 0.22) * Vec3::Y;
        self.camera = Camera { eye: at + shake * dt.min(1.0) * 20.0, look: look + shake, up, fov: self.fov };
    }

    /// True while the search light of a battleship holds the fighter.
    pub fn spotted(&self) -> bool {
        self.phase == Phase::Flying && self.enemies.iter().any(|(_, e)| e.hunt.caught)
    }

    /// True if the ground ahead is close.
    pub fn pull_up(&self) -> bool {
        self.phase == Phase::Flying
            && (1..=8).any(|i| {
                let p = self.player.pos + self.player.vel * i as f32 * 0.14;
                p.y < self.map.surface(p.x, -p.z) + 4.0 || self.map.hits_object(p, 5.0) || self.enemies.iter().any(|(_, e)| e.kind == Foe::Battleship && e.gap(p) < 6.0)
            })
    }

    /// A point far along the line of fire.
    pub fn sight(&self, far: f32) -> Vec3 {
        self.player.pos + self.attitude() * Vec3::NEG_Z * far
    }

    /// Beams of the city lamps and of the battleships, and the light where they hit.
    fn spot_lights(&self, models: &mut Vec<(Model, Instance)>, lights: &mut Vec<Light>, glows: &mut Vec<Puff>) {
        let eye = self.camera.eye;
        let night = self.level.look.night;
        let mut spots = vec![];
        let mut hunters = vec![];
        let mut beam = |pos: Vec3, dir: Vec3, long: f32, open: f32, color: Vec3| {
            let wide = long * open;
            models.push((Model::Beam, Instance::new(pos, Quat::from_rotation_arc(Vec3::NEG_Z, dir), vec3(wide, wide, long), color * (0.13 + 0.17 * night), long)));
        };
        let from = self.map.lamps.partition_point(|l| l.pos.z > eye.z + 40.0);
        for l in self.map.lamps[from..].iter().take_while(|l| l.pos.z > eye.z - 1500.0) {
            let t = self.time * 0.45 + l.phase;
            let sway = vec3((t).sin(), 0.0, (t * 0.73).cos()) * 0.22;
            let dir = (l.dir + sway).normalize();
            if dir.y > 0.0 {
                beam(l.pos, dir, 380.0, 0.04, l.color * 0.75);
                continue;
            }
            let ground = self.map.surface(l.pos.x + dir.x * 50.0, -l.pos.z - dir.z * 50.0);
            let long = ((l.pos.y - ground) / -dir.y).clamp(8.0, 140.0);
            beam(l.pos, dir, long * 1.15, 0.27, l.color * 1.6);
            spots.push(Light { pos: l.pos, range: long * 2.2, color: l.color * (1.6 + 3.4 * night), cone: 0.965, dir, ring: 0.0 });
        }
        for (_, e) in self.enemies.iter().filter(|(_, e)| e.kind == Foe::Battleship && e.parts[LIGHT] > 0.0) {
            let pos = e.place(LIGHT);
            let dir = (e.hunt.at - pos).normalize();
            let color = vec3(0.75, 0.9, 1.0).lerp(vec3(1.0, 0.12, 0.08), e.hunt.heat);
            // On to the ground behind the fighter
            let far = e.hunt.at.distance(pos);
            let long = (0..40).map(|i| far + i as f32 * 25.0).find(|&l| (pos + dir * l).y < self.map.surface(pos.x + dir.x * l, -pos.z - dir.z * l)).unwrap_or(far + 1000.0);
            // From inside, the beam would paint the whole picture
            let d = eye - pos;
            let off = (d - dir * d.dot(dir)).length() / d.dot(dir).max(1.0) / HUNT_OPEN;
            beam(pos, dir, long * 1.3, HUNT_OPEN, color * lerp(0.4, 9.0, smoothstep(0.9, 3.5, off)));
            // The lens; dazzles when it points this way
            let glare = 1.0 - smoothstep(0.5, 6.0, off);
            glows.push(Puff { pos: pos + (eye - pos).normalize() * 12.0, size: 24.0 + 55.0 * glare, color: (color * (1.3 + 0.9 * glare)).extend(1.0), kind: [0.0; 4] });
            hunters.push(Light { pos, range: long * 2.0, color: color * (3.0 + 3.0 * night + 2.0 * e.hunt.heat), cone: (1.0 + HUNT_OPEN * HUNT_OPEN).sqrt().recip(), dir, ring: 0.0 });
        }
        spots.retain(|l| l.pos.distance_squared(eye) < 900.0 * 900.0);
        spots.sort_by(|a, b| a.pos.distance_squared(eye).total_cmp(&b.pos.distance_squared(eye)));
        // The hunters matter for the play: no other light may push them out
        hunters.append(lights);
        *lights = hunters;
        lights.append(&mut spots);
        lights.truncate(LIGHTS);
    }

    /// Birds sit on the ground and fly up and away from the route when the fighter comes.
    fn birds(&self, models: &mut Vec<(Model, Instance)>) {
        let here = self.distance();
        let color = if self.level.look.night > 0.5 { vec3(0.75, 0.85, 1.0) } else { vec3(0.95, 0.95, 0.92) };
        for (k, (f, &start)) in self.map.flocks.iter().zip(&self.startled).enumerate() {
            if !(-60.0..700.0).contains(&(-f.z - here)) {
                continue;
            }
            let out = (f.x - self.map.way(-f.z).x).signum();
            let mut rng = Rng::new(k as u64 * 31 + 9);
            for _ in 0..11 {
                let (dx, dz, wait, speed, beat) = (rng.range(-9.0, 9.0), rng.range(-12.0, 12.0), rng.range(0.0, 0.7), rng.range(0.8, 1.2), rng.range(0.0, 6.28));
                let t = (self.time - start - wait).max(0.0) * if start == f32::MAX { 0.0 } else { speed };
                let ease = t * t / (t + 0.6);
                let to = vec3(out * rng.range(7.0, 13.0), rng.range(9.0, 14.0), rng.range(-16.0, -5.0));
                let pos = *f + vec3(dx, 0.0, dz) + to * ease;
                // Not into the ground of a rising bank
                let pos = vec3(pos.x, pos.y.max(self.map.surface(pos.x, -pos.z) + 1.0), pos.z);
                let flap = if t > 0.0 { (self.time * 13.0 + beat).sin() * 1.3 } else { 0.2 };
                let flap = if flap.abs() < 0.15 { 0.15 } else { flap };
                let turn = Quat::from_rotation_y((-to.x).atan2(-to.z));
                models.push((Model::Bird, Instance::new(pos, turn, vec3(3.0, 3.0 * flap, 3.0), color, 0.0)));
            }
        }
    }

    pub fn frame(&self) -> Frame {
        let s = self.distance();
        let eye = self.camera.eye;
        let mut models = vec![];
        let p = &self.player;
        let turn = self.attitude();
        let one = Vec3::ONE;
        let shown = matches!(self.phase, Phase::Flying | Phase::Won(_));
        // Blinks while protected after a restart
        if shown {
            let flash = if p.safe > 0.0 && self.time > 3.5 && (self.time * 9.0).fract() < 0.4 { 0.5 } else { 0.0 };
            models.push((Model::Fighter, Instance::new(p.pos, turn, one, one, flash)));
            let flicker = 0.85 + 0.15 * (self.time * 57.0).sin() + 0.1 * (self.time * 91.0).sin();
            for x in [-1.95, 1.95] {
                let long = (0.8 + p.boost * 1.3 + (-p.vel.z / self.level.speed - 1.0).min(0.0)) * flicker;
                models.push((Model::Flame, Instance::new(p.pos + turn * vec3(x, 0.1, 6.45), turn, vec3(0.95, 0.95, long.max(0.2)), vec3(0.35, 0.75, 1.0), 0.0)));
            }
        }
        for (_, e) in &self.enemies {
            let (model, q) = match e.kind {
                Foe::Drone => (Model::Drone, Quat::from_rotation_z((e.age * 0.9 + e.phase).cos() * -0.3)),
                Foe::Fighter => {
                    let side = e.vel.x.clamp(-90.0, 90.0) / 90.0;
                    (Model::Raider, Quat::from_euler(EulerRot::YXZ, -side * 0.3, e.vel.y.clamp(-60.0, 60.0) * 0.006, -side * 0.9))
                }
                Foe::Turret => {
                    let d = p.pos - e.pos;
                    (Model::Turret, Quat::from_rotation_y(d.x.atan2(d.z)))
                }
                Foe::Launcher => {
                    let d = p.pos - e.pos;
                    (Model::Launcher, Quat::from_rotation_y(d.x.atan2(d.z)))
                }
                Foe::Battleship => (Model::Battleship, Quat::from_rotation_y(-e.side * std::f32::consts::FRAC_PI_2)),
                Foe::Mine => (Model::Mine, Quat::from_euler(EulerRot::YXZ, e.age, e.age * 0.6, 0.0)),
            };
            let size = match e.kind {
                Foe::Drone => 1.35,
                Foe::Battleship => SHIP_SIZE,
                _ => 1.0,
            };
            models.push((model, Instance::new(e.pos, q, Vec3::splat(size), one, if e.kind == Foe::Battleship { e.flash * 0.15 } else { e.flash })));
        }
        for shot in &self.shots {
            let color = if shot.ours { vec3(0.35, 0.95, 1.0) } else { vec3(1.0, 0.35, 0.12) };
            let size = if shot.ours { vec3(0.9, 0.9, 1.3) } else { vec3(3.2, 3.2, 1.0) };
            models.push((Model::Bolt, Instance::new(shot.pos, Quat::from_rotation_arc(Vec3::NEG_Z, shot.vel.normalize()), size, color, 0.0)));
        }
        let mut lights = vec![];
        let mut fires: Vec<(Vec3, Vec3, f32, Vec3)> = vec![];
        for m in &self.missiles {
            let back = -m.vel.normalize();
            fires.push((m.pos + back * 2.6, back, 1.0, vec3(1.0, 0.62, 0.25)));
            models.push((Model::Missile, Instance::new(m.pos, Quat::from_rotation_arc(Vec3::NEG_Z, m.vel.normalize()), Vec3::splat(1.3), one, 0.0)));
        }
        for m in &self.seekers {
            let back = -m.vel.normalize();
            fires.push((m.pos + back * 4.2, back, 1.7, vec3(1.0, 0.25, 0.30)));
            models.push((Model::Missile, Instance::new(m.pos, Quat::from_rotation_arc(Vec3::NEG_Z, m.vel.normalize()), Vec3::splat(2.2), one, 0.0)));
        }
        // Burning tails light the ground, the canyon walls and the fighter
        let mut glows = vec![];
        for (i, &(at, back, size, color)) in fires.iter().enumerate() {
            let flicker = 0.88 + 0.12 * (self.time * 71.0 + i as f32 * 2.0).sin();
            lights.push(Light { pos: at + back * 3.0, range: 75.0 * size.sqrt(), color: color * 5.0 * flicker, cone: -2.0, dir: back, ring: 0.0 });
            let turn = Quat::from_rotation_arc(Vec3::Z, back);
            models.push((Model::Flame, Instance::new(at, turn, vec3(size, size, size * 1.3 * flicker), color, 0.0)));
            glows.push(Puff { pos: at + back * 1.5, size: 6.5 * size * flicker, color: (color * 1.1).extend(0.8), kind: [0.0; 4] });
        }
        for g in &self.glares {
            let left = g.life / g.span;
            if g.ring {
                let ring = g.range * (1.0 - left).sqrt();
                lights.push(Light { pos: g.pos, range: ring + 25.0, color: g.color * left, cone: -2.0, dir: Vec3::Y, ring: ring.max(1.0) });
            } else {
                lights.push(Light { pos: g.pos, range: g.range, color: g.color * left * left, cone: -2.0, dir: Vec3::Y, ring: 0.0 });
            }
        }
        // What shines most here comes first; some places stay free for the city
        let weight = |l: &Light| l.color.max_element() * l.range / (40.0 + l.pos.distance(p.pos));
        lights.retain(|l| l.pos.distance(eye) < l.range + 1500.0);
        lights.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
        lights.truncate(8);
        for f in self.map.falls.iter().filter(|f| self.level.lava && (-40.0..700.0).contains(&(f.s - s))) {
            let flicker = 0.9 + 0.1 * (self.time * 5.0 + f.s).sin();
            let pos = f.foot + vec3(-f.side * 16.0, 10.0, -f.wind(f.foot));
            lights.push(Light { pos, range: 120.0, color: vec3(1.0, 0.32, 0.07) * 3.2 * flicker, cone: -2.0, dir: Vec3::Y, ring: 0.0 });
        }
        self.spot_lights(&mut models, &mut lights, &mut glows);
        self.birds(&mut models);
        for w in &self.wrecks {
            models.push((w.model, Instance::new(w.pos, w.turn, Vec3::splat(w.size), one * 0.45, 0.0)));
        }
        for d in &self.shards {
            models.push((Model::Shard, Instance::new(d.pos, d.turn, Vec3::splat(d.size), d.color, 0.0)));
        }
        for &(kind, at, taken) in &self.gifts {
            if taken || -at.z < s - 30.0 || -at.z > s + 1800.0 {
                continue;
            }
            let spin = Quat::from_rotation_y(self.time * 1.8);
            models.push((Model::Ring, Instance::new(at, Quat::from_rotation_z(self.time * 0.7), one, gift_color(kind), 0.0)));
            match kind {
                Gift::Shield => models.push((Model::Cross, Instance::new(at, spin, one, one, 0.0))),
                Gift::Missiles => models.push((Model::Rocket, Instance::new(at, spin, Vec3::splat(0.9), one, 0.0))),
                Gift::Points => models.push((Model::Crystal, Instance::new(at - Vec3::Y * 2.4, spin, Vec3::splat(0.55), vec3(1.0, 0.75, 0.15), 0.0))),
            }
        }
        if self.map.length - s < VIEW {
            let at = vec3(self.map.way(self.map.length).x, 70.0, -self.map.length);
            models.push((Model::Gate, Instance::new(at, Quat::from_rotation_z(self.time * 0.15), one, one, 0.0)));
        }
        let ahead = (self.camera.look - eye).normalize();
        let puffs = self
            .particles
            .iter()
            .filter(|p| (p.pos - eye).dot(ahead) > 1.5)
            .map(|p| {
                let t = 1.0 - p.life / p.span;
                let mut color = p.color;
                if p.kind == 1.0 {
                    // Fire cools down to smoke
                    let cold = smoothstep(0.25, 0.75, t);
                    color = color.truncate().lerp(color.truncate().min(Vec3::splat(0.3)), cold).extend(color.w * (1.0 - smoothstep(0.55, 1.0, t)));
                } else {
                    color.w *= 1.0 - t;
                }
                // Mist is drawn like smoke
                let kind = if p.kind == 3.0 { 1.0 } else { p.kind };
                Puff { pos: p.pos, size: lerp(p.size.0, p.size.1, if p.kind == 2.0 { t.sqrt() } else { t }), color, kind: [kind, p.turn, (p.turn * 0.159).fract(), 0.0] }
            })
            .chain(glows)
            .collect();
        Frame { camera: self.camera, time: self.time, models, puffs, lights, boost: p.boost, hurt: self.hurt, white: self.white }
    }
}

pub fn gift_color(g: Gift) -> Vec3 {
    match g {
        Gift::Shield => vec3(0.2, 1.0, 0.4),
        Gift::Missiles => vec3(0.2, 0.5, 1.0),
        Gift::Points => vec3(1.0, 0.7, 0.15),
    }
}

fn radius(k: Foe) -> f32 {
    match k {
        Foe::Drone => 4.6,
        Foe::Turret => 5.0,
        Foe::Fighter => 5.6,
        Foe::Mine => 3.4,
        Foe::Launcher => 8.0,
        Foe::Battleship => SHIP.z,
    }
}

impl Enemy {
    /// Where a part of a battleship is.
    pub fn place(&self, part: usize) -> Vec3 {
        let at = PARTS[part].at;
        self.pos + vec3(-at.x * self.side, at.y, at.z) * SHIP_SIZE
    }

    /// What to aim at: the parts that are left, or the middle. With the number of the part.
    pub fn targets(&self) -> impl Iterator<Item = (usize, Vec3)> + '_ {
        let parts = (0..PARTS.len()).filter(|&i| self.parts[i] > 0.0).map(|i| (i, self.place(i)));
        let middle = self.parts.iter().all(|&p| p <= 0.0).then_some((0, self.pos));
        parts.chain(middle)
    }

    /// The part a missile was sent to, or the nearest one that is left.
    fn goal(&self, part: usize, from: Vec3) -> Vec3 {
        if self.parts[part] > 0.0 {
            return self.place(part);
        }
        self.targets().map(|t| t.1).min_by(|a, b| a.distance(from).total_cmp(&b.distance(from))).unwrap_or(self.pos)
    }

    /// Distance from a point to the body. Launchers stand on the ground, ships are boxes.
    fn gap(&self, p: Vec3) -> f32 {
        match self.kind {
            Foe::Battleship => {
                let d = p - self.pos;
                // Along the hull from bow to stern: middle and half size of each part
                let q = vec3(-d.x * self.side, d.y, d.z.abs()) / SHIP_SIZE;
                const BOXES: [(f32, Vec3); 4] = [
                    (-118.0, vec3(34.0, 17.0, 27.0)),
                    (-72.0, vec3(16.0, 11.0, 16.0)),
                    (0.0, vec3(66.0, 25.0, 52.0)),
                    (96.0, vec3(35.0, 21.0, 40.0)),
                ];
                let hull = BOXES.iter().map(|&(at, half)| ((q - Vec3::X * at).abs() - half).max(Vec3::ZERO).length()).fold(f32::MAX, f32::min) * SHIP_SIZE;
                // The search light hangs below it
                if self.parts[LIGHT] > 0.0 { hull.min((p.distance(self.place(LIGHT)) - 8.0).max(0.0)) } else { hull }
            }
            Foe::Launcher => (p.distance(self.pos + Vec3::Y * 7.0) - 8.0).max(0.0),
            k => (p.distance(self.pos) - radius(k)).max(0.0),
        }
    }

    /// Whether something that moved from `a` to `b` came closer than `r`.
    fn touched(&self, a: Vec3, b: Vec3, r: f32) -> bool {
        let n = (a.distance(b) / 2.5).ceil().max(1.0) as usize;
        self.pos.distance_squared(b) < 260.0 * 260.0 && (0..=n).any(|i| self.gap(a.lerp(b, i as f32 / n as f32)) < r)
    }
}

/// Distance from a point to a line between two points.
fn to_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + d * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn game(level: usize, seed: u64) -> Game {
        Game::new(Arc::new(Map::build(level, seed, &AtomicU32::new(0))))
    }

    /// The canyon can really be flown, with the same controls the player has.
    #[test]
    fn autopilot_flies_every_level_without_touching_anything() {
        std::thread::scope(|t| {
            for level in 0..4 {
                t.spawn(move || (0..6).for_each(|seed| fly_through(level, seed)));
            }
        });
    }

    fn fly_through(level: usize, seed: u64) {
        let mut g = game(level, seed);
        g.autopilot = true;
        g.peaceful = true;
        let mut top: f32 = 0.0;
        for _ in 0..60 * 300 {
            g.update(1.0 / 60.0, Input::default());
            top = top.max(g.player.pos.y);
            if g.phase != Phase::Flying {
                break;
            }
        }
        assert!(matches!(g.phase, Phase::Won(_)), "level {level} seed {seed}: {:?} at {}", g.phase, g.distance());
        assert!(top < 100.0, "stays low, between the walls");
    }

    #[test]
    fn height_is_limited() {
        let mut g = game(0, 1);
        g.peaceful = true;
        for _ in 0..600 {
            g.update(1.0 / 60.0, Input { climb: 1.0, ..Default::default() });
        }
        assert!(g.player.pos.y > CEILING - 15.0 && g.player.pos.y <= CEILING, "{}", g.player.pos.y);
    }

    #[test]
    fn keys_move_the_fighter() {
        for (input, axis, sign) in [
            (Input { turn: -1.0, ..Default::default() }, 0, -1.0),
            (Input { turn: 1.0, ..Default::default() }, 0, 1.0),
            (Input { climb: 1.0, ..Default::default() }, 1, 1.0),
            (Input { climb: -1.0, ..Default::default() }, 1, -1.0),
        ] {
            let mut g = game(0, 1);
            let before = g.player.pos;
            for _ in 0..30 {
                g.update(1.0 / 60.0, input);
            }
            assert!((g.player.pos - before)[axis] * sign > 8.0);
            assert!(g.player.pos.z < before.z - 40.0, "always flies forward");
        }
    }

    fn seeker(g: &mut Game, d: Vec3) {
        g.seekers.push(Seeker { pos: g.player.pos + d, vel: vec3(0.0, 0.0, 100.0), life: 9.0, smoke: 0.0 });
    }

    #[test]
    fn homing_missiles_can_be_stopped() {
        let fly = |level: usize, input: Input| {
            let mut g = game(level, 1);
            g.player.safe = 0.0;
            // Off to the side, or they would only be shot down by chance
            seeker(&mut g, vec3(25.0, 10.0, -300.0));
            for i in 0..150 {
                let press = i > 40 && input.pulse;
                g.update(1.0 / 60.0, Input { pulse: press, ..input });
            }
            assert!(g.seekers.is_empty());
            g.player.shield
        };
        assert!(fly(1, Input::default()) < 95.0, "hits whoever does nothing");
        assert_eq!(fly(1, Input { pulse: true, ..Default::default() }), 100.0, "the pulse burns it");
        assert_eq!(fly(0, Input::default()), 100.0, "the easy level does that by itself");
        assert_eq!(fly(1, Input { turn: -1.0, climb: 0.6, ..Default::default() }), 100.0, "a sharp turn escapes it");
    }

    #[test]
    fn missiles_and_cities_shine() {
        let mut g = game(3, 1);
        let (from, to) = g.map.cities()[0];
        g.jump((from + to) / 2.0);
        let f = g.frame();
        assert!(f.lights.iter().any(|l| l.cone > 0.0) && f.lights.len() <= LIGHTS, "{}", f.lights.len());
        assert!(f.models.iter().any(|m| m.0 == Model::Beam));
        g.missiles.push(Missile { pos: g.player.pos, vel: Vec3::NEG_Z * 100.0, target: None, life: 4.0, smoke: 0.0 });
        let first = g.frame().lights[0];
        assert!(first.cone < -1.0 && first.pos.z > g.player.pos.z, "the missile comes first and shines at its tail");
    }

    #[test]
    fn explosions_and_the_pulse_light_the_surroundings() {
        let mut g = game(0, 1);
        let at = g.player.pos - Vec3::Z * 80.0;
        g.explode(at, 1.0);
        let f = g.frame();
        assert!(f.lights[0].pos == at && f.lights[0].cone < -1.0);
        (0..20).for_each(|i| g.explode(at + Vec3::X * i as f32, 1.0));
        assert_eq!(g.glares.len(), 1, "one light for all");
        g.pulse();
        let ring = |g: &Game| g.frame().lights.iter().map(|l| l.ring).fold(0.0, f32::max);
        g.update(0.1, Input::default());
        let first = ring(&g);
        g.update(0.2, Input::default());
        assert!(first > 1.0 && ring(&g) > first + 20.0);
        (0..60).for_each(|_| g.update(1.0 / 60.0, Input::default()));
        assert!(g.glares.is_empty());
    }

    #[test]
    fn an_arch_gives_points_once() {
        let mut g = game(0, 1);
        let i = (0..g.map.portals.len()).find(|&i| (g.map.way(-g.map.portals[i].pos.z).x - g.map.portals[i].pos.x).abs() < 1.0).unwrap();
        let a = g.map.portals[i];
        let ahead = Quat::from_rotation_y(a.turn) * Vec3::NEG_Z;
        for (high, points) in [(170.0, 0), (60.0, ARCH_POINTS), (60.0, ARCH_POINTS)] {
            let mid = a.pos + Vec3::Y * high;
            g.player.pos = mid + ahead * 1.0;
            g.pass_arches(mid - ahead * 1.0);
            assert_eq!(g.score, points, "at {high} m");
        }
    }

    #[test]
    fn shot_down_enemies_fall_to_the_ground() {
        let mut g = game(0, 5);
        put(&mut g, Foe::Drone, vec3(0.0, 0.0, -150.0));
        let id = g.enemies[0].0;
        g.destroy(id, true);
        assert_eq!(g.wrecks.len(), 1);
        let high = g.wrecks[0].pos.y;
        for _ in 0..30 {
            g.move_wrecks(1.0 / 60.0);
        }
        assert!(g.wrecks.first().is_none_or(|w| w.pos.y < high));
        for _ in 0..240 {
            g.move_wrecks(1.0 / 60.0);
        }
        assert!(g.wrecks.is_empty(), "it bursts or sinks");
    }

    #[test]
    fn low_flight_over_water_throws_up_spray() {
        let mut g = game(1, 1);
        let s = (0..1200).map(|i| i as f32 * 10.0).find(|&s| g.map.height(g.map.way(s).x, s + 12.0) < -3.0).unwrap();
        for (high, some) in [(8.0, true), (60.0, false)] {
            g.particles.clear();
            g.player.pos = vec3(g.map.way(s).x, high, -s);
            g.splash_behind(0.1);
            assert_eq!(!g.particles.is_empty(), some, "at {high} m");
        }
    }

    #[test]
    fn the_search_light_can_be_shaken_off() {
        let caught = |turn: f32| {
            let mut g = game(0, 1);
            g.peaceful = true;
            g.player.pos.y = 200.0;
            put(&mut g, Foe::Battleship, vec3(0.0, 40.0, -900.0));
            let mut n = 0;
            while !g.spotted() {
                g.update(1.0 / 60.0, Input::default());
                n += 1;
                assert!(n < 240, "never found");
            }
            assert!(g.sounds.iter().any(|s| matches!(s, Sfx::Alarm)));
            (0..80).for_each(|_| g.update(1.0 / 60.0, Input { turn, ..Default::default() }));
            g.spotted()
        };
        assert!(caught(0.0), "holds whoever does nothing");
        assert!(!caught(1.0) && !caught(-1.0), "a sharp turn escapes it");
    }

    fn ship(level: usize) -> Game {
        let mut g = game(level, 1);
        g.jump(300.0);
        g.player.shield = 1e6;
        g.map = Arc::new(Map::build(level, 1, &AtomicU32::new(0)));
        let at = g.player.pos + vec3(0.0, 100.0, -700.0);
        g.enemies.clear();
        g.spawn(Foe::Battleship, at);
        g
    }

    #[test]
    fn parts_of_a_battleship_can_be_shot_off() {
        for i in 0..PARTS.len() {
            let mut g = ship(1);
            let (id, at) = (g.enemies[0].0, g.enemies[0].1.place(i));
            assert!(g.enemies[0].1.gap(at) < 24.0, "{} is at the ship", PARTS[i].name);
            let n = (PARTS[i].share * g.level.ship_hp).ceil() as usize;
            (0..n).for_each(|_| g.hit(id, 1.0, at));
            let e = &g.enemies[0].1;
            assert!(e.parts[i] <= 0.0 && e.parts.iter().filter(|&&p| p > 0.0).count() == 3, "{}", PARTS[i].name);
            assert!(e.targets().all(|t| t.0 != i) && g.score == 300);
        }
    }

    #[test]
    fn lost_parts_change_what_a_battleship_does() {
        let shots = |dead: &[usize]| {
            let mut g = ship(1);
            dead.iter().for_each(|&i| g.enemies[0].1.parts[i] = 0.0);
            let mut n = 0;
            for _ in 0..1500 {
                g.sounds.clear();
                g.player.shield = 1e6;
                g.player.pos.z = g.enemies[0].1.pos.z + 500.0;
                g.next_foe = usize::MAX;
                g.next_ship = usize::MAX;
                g.update(1.0 / 60.0, Input::default());
                n += g.sounds.iter().filter(|s| matches!(s, Sfx::EnemyGun)).count();
                assert!(!(dead.contains(&LIGHT) && g.spotted()), "blind");
            }
            n
        };
        assert_eq!(shots(&GUNS), 0, "no guns, no shots");
        let (one, all) = (shots(&[GUNS[0]]), shots(&[]));
        println!("shots in 25 s: {one} with one gun, {all} with all");
        assert!(one < all, "fewer guns, fewer shots");
        shots(&[LIGHT]);

        let mut g = ship(1);
        g.enemies[0].1.parts[ENGINES] = 0.0;
        g.autopilot = true;
        let (high, hp) = (g.enemies[0].1.pos.y, g.enemies[0].1.hp);
        (0..150).for_each(|_| g.update(1.0 / 60.0, Input::default()));
        let e = &g.enemies[0].1;
        assert!(e.pos.y < high - 5.0 && e.hp < hp - 5.0, "sinks and burns");
        assert!(e.pos.y - SHIP.y > 85.0, "but leaves room below");
    }

    #[test]
    fn a_battleship_takes_many_hits_and_is_solid() {
        let mut g = game(0, 1);
        // No arch in the line of fire
        let mut empty = Map::build(0, 1, &AtomicU32::new(0));
        empty.objects.iter_mut().for_each(|o| o.clear());
        g.map = Arc::new(empty);
        g.jump(300.0);
        put(&mut g, Foe::Battleship, vec3(0.0, 0.0, -700.0));
        g.enemies[0].1.hp = 40.0;
        g.player.shield = 1e6;
        for _ in 0..90 {
            g.update(1.0 / 60.0, Input { gun: true, speed: -1.0, ..Default::default() });
        }
        assert!(g.enemies.iter().any(|e| e.1.kind == Foe::Battleship), "not at once");
        for _ in 0..240 {
            g.update(1.0 / 60.0, Input { gun: true, speed: -1.0, ..Default::default() });
        }
        assert!(g.score >= 1500, "{}", g.score);

        // It crosses the route instead of flying along
        put(&mut g, Foe::Battleship, vec3(0.0, 90.0, -900.0));
        let ship = |g: &Game| g.enemies.iter().find(|e| e.0 == 999).unwrap().1.pos;
        let before = ship(&g);
        (0..60).for_each(|_| g.update(1.0 / 60.0, Input::default()));
        let way = ship(&g) - before;
        assert!(way.x > SHIP_SPEED * 0.9 && way.z.abs() < 0.1, "{way}");
        g.enemies.clear();

        put(&mut g, Foe::Battleship, vec3(0.0, 0.0, -250.0));
        g.enemies.last_mut().unwrap().1.hp = 1e6;
        for _ in 0..180 {
            g.update(1.0 / 60.0, Input::default());
        }
        assert!(matches!(g.phase, Phase::Wrecked(_)) || g.player.lives < 3);
    }

    /// The computer is a poor fighter; it shows that the levels are not unfair.
    #[test]
    fn levels_can_be_won_under_fire() {
        let won: Vec<usize> = std::thread::scope(|t| {
            let runs: Vec<_> = (0..4)
                .map(|level| {
                    t.spawn(move || {
                        (0..6)
                            .filter(|&seed| {
                                let mut g = game(level, seed);
                                g.autopilot = true;
                                while !matches!(g.phase, Phase::Won(_) | Phase::Lost) {
                                    g.update(1.0 / 60.0, Input::default());
                                }
                                println!("level {level} seed {seed}: {:?} at {:.0} of {}, {} fighters, {} kills", g.phase, g.distance(), g.map.length, g.player.lives, g.kills);
                                g.phase != Phase::Lost
                            })
                            .count()
                    })
                })
                .collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        assert!(won[0] >= 5 && won[1] >= 3, "{won:?} of 6 won");
    }

    #[test]
    fn released_keys_level_the_wings_but_keep_the_direction() {
        for side in [-1.0, 1.0] {
            let mut g = game(0, 1);
            g.peaceful = true;
            g.player.pos.y = 200.0;
            let mut fly = |n: usize, turn: f32, climb: f32| {
                (0..n).for_each(|_| g.update(1.0 / 60.0, Input { turn, climb, ..Default::default() }));
                (g.player.heading(), g.player.roll, g.player.vel.y)
            };
            let (_, banked, _) = fly(18, side, -0.5);
            assert!(banked * side < -0.4, "leans into the turn");
            let (heading, ..) = fly(30, 0.0, 0.0);
            assert!(heading * side > 0.2);
            let (later, roll, rise) = fly(60, 0.0, 0.0);
            assert!((later - heading).abs() < 0.01, "{heading} became {later}");
            assert!(roll.abs() < 0.02 && rise.abs() < 0.5, "level again");
        }
    }

    #[test]
    fn turns_reach_a_steep_angle_quickly() {
        for side in [-1.0, 1.0] {
            let mut g = game(0, 1);
            g.peaceful = true;
            g.player.pos.y = 230.0;
            (0..54).for_each(|_| g.update(1.0 / 60.0, Input { turn: side, ..Default::default() }));
            let angle = (g.player.heading() * side).atan().to_degrees();
            assert!(angle > 45.0, "{angle} degrees after 0.9 seconds");
        }
    }

    #[test]
    fn hitting_the_ground_explodes_and_costs_a_life() {
        let mut g = game(0, 1);
        let down = Input { climb: -1.0, ..Default::default() };
        let mut n = 0;
        while g.phase == Phase::Flying {
            g.update(1.0 / 60.0, down);
            n += 1;
            assert!(n < 600, "never reached the ground");
        }
        assert!(matches!(g.phase, Phase::Wrecked(_)));
        assert!(g.sounds.iter().any(|s| matches!(s, Sfx::Blast(_))) && !g.shards.is_empty());
        for _ in 0..200 {
            g.update(1.0 / 60.0, Input::default());
        }
        assert_eq!((g.phase, g.player.lives), (Phase::Flying, 2));
        while g.phase != Phase::Lost {
            g.update(1.0 / 60.0, down);
            n += 1;
            assert!(n < 6000);
        }
    }

    fn put(g: &mut Game, kind: Foe, d: Vec3) {
        let pos = g.player.pos + d;
        g.enemies.push((999, Enemy { kind, pos, vel: Vec3::ZERO, hp: 2.0, flash: 0.0, home: pos, side: 1.0, drift: 1.0, age: 0.0, reload: 99.0, phase: 0.0, hunt: Hunt::default(), parts: PARTS.map(|p| if kind == Foe::Battleship { p.share * 55.0 } else { 0.0 }) }));
    }

    #[test]
    fn gun_and_missile_destroy_enemies() {
        let mut g = game(0, 1);
        put(&mut g, Foe::Drone, vec3(0.0, 0.0, -300.0));
        for _ in 0..90 {
            g.update(1.0 / 60.0, Input { gun: true, ..Default::default() });
        }
        assert_eq!(g.kills, 1);

        // Another one far behind it, straight in line, must not draw the fire away
        let mut g = game(0, 1);
        put(&mut g, Foe::Mine, vec3(12.0, 6.0, -250.0));
        let far = g.player.pos + vec3(0.0, 0.0, -820.0);
        g.spawn(Foe::Mine, far);
        for _ in 0..40 {
            g.update(1.0 / 60.0, Input { gun: true, ..Default::default() });
        }
        assert!(!g.enemies.iter().any(|e| e.0 == 999), "the near enemy is hit first");

        let mut g = game(0, 1);
        put(&mut g, Foe::Drone, vec3(60.0, 25.0, -400.0));
        g.update(1.0 / 60.0, Input::default());
        assert_eq!(g.lock, Some(999));
        let before = g.player.missiles;
        g.update(1.0 / 60.0, Input { missile: true, ..Default::default() });
        assert_eq!(g.player.missiles, before - 1);
        for _ in 0..150 {
            g.update(1.0 / 60.0, Input::default());
        }
        assert_eq!(g.kills, 1, "the missile follows a target off to the side");
    }
}

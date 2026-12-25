//! All sound is computed here, sample by sample; there are no sound files.

use rodio::Source;
use std::f32::consts::TAU;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RATE: u32 = 44100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sfx {
    Gun,
    EnemyGun,
    Launch,
    Empty,
    Strike,
    Hit,
    /// Loudness.
    Blast(f32),
    Gift,
    Win,
    Click,
    Alarm,
    Pulse,
}

/// What is heard all the time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scene {
    /// 0 silent, 1 cruising, 2 boost.
    pub engine: f32,
    /// Number of the tune.
    pub tune: usize,
    pub music: f32,
}

pub struct Sound {
    scene: Arc<Mutex<Scene>>,
    muted: Arc<AtomicBool>,
    send: Sender<Sfx>,
    _device: rodio::MixerDeviceSink,
}

impl Sound {
    pub fn open() -> Option<Sound> {
        let mut device = rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| log::warn!("no sound: {e}")).ok()?;
        device.log_on_drop(false);
        let scene: Arc<Mutex<Scene>> = Default::default();
        let muted: Arc<AtomicBool> = Default::default();
        let (send, heard) = channel();
        device.mixer().add(Mix::new(scene.clone(), muted.clone(), heard));
        Some(Sound { scene, muted, send, _device: device })
    }
    pub fn set(&self, s: Scene) {
        *self.scene.lock().unwrap() = s;
    }
    pub fn play(&self, s: Sfx) {
        let _ = self.send.send(s);
    }
    pub fn mute(&self, on: bool) {
        self.muted.store(on, Ordering::Relaxed);
    }
}

struct Voice {
    kind: Sfx,
    age: f32,
    phase: f32,
    low: f32,
    side: f32,
}

struct Mix {
    scene: Arc<Mutex<Scene>>,
    muted: Arc<AtomicBool>,
    heard: Receiver<Sfx>,
    want: Scene,
    now: Scene,
    loud: f32,
    n: u64,
    right: Option<f32>,
    seed: u32,
    low: [f32; 6],
    hum: [f32; 3],
    voices: Vec<Voice>,
    echo: Vec<f32>,
}

impl Mix {
    fn new(scene: Arc<Mutex<Scene>>, muted: Arc<AtomicBool>, heard: Receiver<Sfx>) -> Mix {
        Mix {
            scene,
            muted,
            heard,
            want: Scene::default(),
            now: Scene::default(),
            loud: 0.0,
            n: 0,
            right: None,
            seed: 0x9e37_79b9,
            low: [0.0; 6],
            hum: [0.0; 3],
            voices: vec![],
            echo: vec![0.0; RATE as usize * 3 / 8 * 2],
        }
    }

    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    fn pass(&mut self, k: usize, x: f32, cut: f32) -> f32 {
        self.low[k] += (x - self.low[k]) * (1.0 - (-TAU * cut / RATE as f32).exp());
        self.low[k]
    }

    fn frame(&mut self) -> [f32; 2] {
        let dt = 1.0 / RATE as f32;
        if self.n % 256 == 0 {
            if let Ok(s) = self.scene.try_lock() {
                self.want = *s;
            }
            for kind in self.heard.try_iter() {
                // Many at once would only be noise
                if self.voices.len() < 24 {
                    let side = if self.voices.len() % 2 == 0 { -0.25 } else { 0.25 };
                    self.voices.push(Voice { kind, age: 0.0, phase: 0.0, low: 0.0, side });
                }
            }
            self.now.engine += (self.want.engine - self.now.engine) * 0.03;
            self.now.music += (self.want.music - self.now.music) * 0.02;
            if self.now.tune != self.want.tune {
                self.now.music *= 0.9;
                if self.now.music < 0.01 {
                    self.now.tune = self.want.tune;
                }
            }
            let loud = if self.muted.load(Ordering::Relaxed) { 0.0 } else { 1.0 };
            self.loud += (loud - self.loud) * 0.1;
        }
        self.n += 1;
        let white = self.noise();
        let (mut l, mut r) = (0.0, 0.0);

        let e = self.now.engine;
        if e > 0.01 {
            let base = 42.0 + 26.0 * e;
            for (h, k) in self.hum.iter_mut().zip([1.0, 1.503, 3.01]) {
                *h = (*h + base * k * dt).fract();
            }
            let hum = self.hum.map(|h| h * 2.0 - 1.0);
            let body = self.pass(0, hum[0] + hum[1] * 0.6 + hum[2] * 0.2, 130.0 + 220.0 * e);
            let wind = self.pass(1, white, 500.0 + 900.0 * e) - self.low[2];
            self.pass(2, white, 180.0);
            let v = body * 0.10 * e.min(1.2) + wind * 0.10 * e * e.min(2.0);
            (l, r) = (l + v, r + v);
        }

        let mut voices = std::mem::take(&mut self.voices);
        for v in &mut voices {
            let s = voice(v, white, dt);
            l += s * (1.0 - v.side);
            r += s * (1.0 + v.side);
            v.age += dt;
        }
        voices.retain(|v| v.age < 2.4);
        self.voices = voices;

        if self.now.music > 0.003 {
            let (a, b) = self.tune();
            (l, r) = (l + a * self.now.music, r + b * self.now.music);
        }
        [l, r].map(|v| (v * self.loud * 0.9).tanh())
    }

    /// Bass, a running figure and soft chords over four bars.
    fn tune(&mut self) -> (f32, f32) {
        // Root notes per bar as semitones, minor or major, speed
        const TUNES: [([i32; 4], [bool; 4], f32); 4] = [
            ([0, 7, 9, 5], [true, true, false, true], 112.0),
            ([9, 5, 0, 7], [false, true, true, true], 118.0),
            ([4, 5, 4, 2], [false, true, false, false], 126.0),
            ([9, 9, 5, 4], [false, false, true, false], 134.0),
        ];
        let (roots, major, speed) = TUNES[self.now.tune % 4];
        // Kept exact, or long sessions would go out of tune
        let exact = self.n as f64 / RATE as f64;
        let t = exact as f32;
        let beat = (self.n as f64 / RATE as f64 * speed as f64 / 60.0 % 64.0) as f32;
        let bar = (beat / 4.0) as usize % 4;
        let part = (beat / 16.0) as usize;
        let hz = |n: i32| 65.406 * 2f32.powf(n as f32 / 12.0);
        let chord = [0, if major[bar] { 4 } else { 3 }, 7, 12];
        let turn = |f: f32| (exact * f as f64).fract() as f32;
        let saw = |f: f32| turn(f) * 2.0 - 1.0;

        let eighth = beat * 2.0;
        let k = (-eighth.fract() * 3.0).exp();
        let bass_note = hz(roots[bar] - 12 + if eighth as i32 % 4 == 3 { 12 } else { 0 });
        let bass = self.pass(3, saw(bass_note) + saw(bass_note * 1.005), 200.0 + 700.0 * k) * 0.11 * (0.35 + 0.65 * k);

        let six = beat * 4.0;
        let step = [0, 2, 1, 3, 2, 1, 3, 2][six as usize % 8];
        let note = hz(roots[bar] + chord[step] + 24);
        let pluck = (turn(note) * TAU + (turn(note) * 2.0 * TAU).sin() * 0.7).sin() * (-six.fract() * 3.5).exp() * 0.045 * (six.fract() * 30.0).min(1.0);
        let pluck = if part == 0 { 0.0 } else { pluck };

        let pad: f32 = chord[..3].iter().map(|c| saw(hz(roots[bar] + c + 12)) + saw(hz(roots[bar] + c + 12) * 1.007)).sum();
        let pad = self.pass(4, pad, 650.0 + 350.0 * (t * 0.4).sin()) * 0.017;

        let white = self.noise();
        let kick_at = beat.fract() * 60.0 / speed;
        let kick = (TAU * (48.0 * kick_at + 3.2 * (1.0 - (-kick_at * 30.0).exp()))).sin() * (-kick_at * 13.0).exp() * 0.20;
        let snare_at = ((beat + 1.0) / 2.0).fract() * 2.0 * 60.0 / speed;
        let snare = white * (-snare_at * 22.0).exp() * 0.05;
        let hat_low = self.pass(5, white, 6000.0);
        let hat = (white - hat_low) * (-(beat * 2.0 + 0.5).fract() * 9.0).exp() * 0.028;
        let drums = if part == 0 || (beat % 16.0 > 15.0) { 0.0 } else { kick + snare + hat };

        // The running figure echoes from side to side
        let i = self.n as usize * 2 % self.echo.len();
        let (a, b) = (self.echo[i], self.echo[i + 1]);
        self.echo[i] = pluck + b * 0.4;
        self.echo[i + 1] = a * 0.7;
        let mid = bass + pad + drums + pluck;
        (mid + a * 0.6, mid + b * 0.6)
    }
}

fn voice(v: &mut Voice, white: f32, dt: f32) -> f32 {
    let t = v.age;
    let mut tone = |f: f32| {
        v.phase = (v.phase + f * dt).fract();
        v.phase
    };
    let sine = |p: f32| (p * TAU).sin();
    match v.kind {
        Sfx::Gun => {
            let p = tone(350.0 + 1500.0 * (-t * 32.0).exp());
            (sine(p) + 0.4 * (p * 2.0 - 1.0)) * (-t * 24.0).exp() * 0.12
        }
        Sfx::EnemyGun => sine(tone(180.0 + 500.0 * (-t * 14.0).exp())) * (-t * 13.0).exp() * 0.09,
        Sfx::Launch => {
            let cut = 600.0 + 2600.0 * (t * 2.5).min(1.0);
            v.low += (white - v.low) * (1.0 - (-TAU * cut * dt).exp());
            v.low * (t * 18.0).min(1.0) * (-t * 3.0).exp() * 0.32
        }
        Sfx::Empty => (tone(140.0) * 2.0 - 1.0) * if t < 0.12 { 0.06 } else { 0.0 },
        Sfx::Strike => sine(tone(1900.0 - 5000.0 * t.min(0.2))) * (-t * 38.0).exp() * 0.10,
        Sfx::Hit => {
            v.low += (white - v.low) * 0.12;
            (v.low * 1.2 + sine(tone(95.0 - 60.0 * t.min(1.0))) * 0.8) * (-t * 9.0).exp() * 0.42
        }
        Sfx::Blast(loud) => {
            let cut = 2600.0 * (-t * 3.4).exp() + 70.0;
            v.low += (white - v.low) * (1.0 - (-TAU * cut * dt).exp());
            (v.low * 1.5 * (-t * 2.6).exp() + sine(tone(62.0 * (-t * 1.6).exp() + 24.0)) * (-t * 3.4).exp() * 0.7) * loud * 0.5
        }
        Sfx::Gift | Sfx::Win => {
            let (notes, len): (&[f32], f32) = if v.kind == Sfx::Win { (&[523.0, 659.0, 784.0, 1047.0, 784.0, 1047.0, 1319.0], 0.13) } else { (&[784.0, 988.0, 1175.0, 1568.0], 0.065) };
            let i = ((t / len) as usize).min(notes.len() - 1);
            let p = tone(notes[i]);
            (sine(p) + 0.3 * sine(p * 2.0)) * (-(t - i as f32 * len) * 6.0).exp() * 0.12
        }
        Sfx::Alarm => {
            let p = tone(if t < 0.09 { 1250.0 } else { 940.0 });
            sine(p) * if t < 0.18 { 0.09 } else { 0.0 }
        }
        Sfx::Pulse => {
            v.low += (white - v.low) * 0.05;
            (sine(tone(90.0 + 900.0 * (-t * 4.0).exp())) * 0.5 + v.low) * (-t * 4.5).exp() * 0.35
        }
        Sfx::Click => sine(tone(880.0)) * (-t * 60.0).exp() * 0.12,
    }
}

impl Iterator for Mix {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        let [l, r] = self.frame();
        self.right = Some(r);
        Some(l)
    }
}

impl Source for Mix {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZero<u16> {
        NonZero::new(2).unwrap()
    }
    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listen(scene: Scene, sfx: Option<Sfx>) -> f32 {
        let (send, heard) = channel();
        sfx.into_iter().for_each(|s| send.send(s).unwrap());
        let mix = Mix::new(Arc::new(Mutex::new(scene)), Default::default(), heard);
        let v: Vec<f32> = mix.take(RATE as usize * 4).collect();
        assert!(v.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
    }

    #[test]
    fn everything_is_audible_and_not_too_loud() {
        assert_eq!(listen(Scene::default(), None), 0.0);
        for s in [Sfx::Gun, Sfx::EnemyGun, Sfx::Launch, Sfx::Empty, Sfx::Strike, Sfx::Hit, Sfx::Blast(1.0), Sfx::Gift, Sfx::Win, Sfx::Click, Sfx::Alarm, Sfx::Pulse] {
            let v = listen(Scene::default(), Some(s));
            assert!(v > 0.0005 && v < 0.3, "{s:?}: {v}");
        }
        for tune in 0..4 {
            let v = listen(Scene { engine: 1.0, tune, music: 1.0 }, None);
            assert!(v > 0.02 && v < 0.35, "{v}");
        }
    }
}

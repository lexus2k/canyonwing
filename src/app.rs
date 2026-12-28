//! The window, the keyboard, and the way from menu to flight and back.

use crate::game::{Game, Input, Phase};
use crate::map::Map;
use crate::render::{Frame, Quality, Renderer, UiFrame};
use crate::sound::{Scene, Sfx, Sound};
use crate::ui::{Action, Screen, Ui, View};
use anyhow::Result;
use glam::Mat4;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

/// What survives the end of the program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Saved {
    pub best: [u32; 4],
    pub quality: Quality,
    pub invert: bool,
    pub muted: bool,
}

impl Default for Saved {
    fn default() -> Saved {
        Saved { best: [0; 4], quality: Quality::Medium, invert: false, muted: false }
    }
}

impl Saved {
    fn file() -> Option<PathBuf> {
        let dir = if cfg!(windows) {
            PathBuf::from(std::env::var_os("APPDATA")?)
        } else {
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?
        };
        Some(dir.join("canyonwing").join("saved.txt"))
    }

    pub fn load() -> Saved {
        Self::file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Saved::default, |s| Self::parse(&s))
    }

    /// Unknown or broken lines are skipped.
    fn parse(s: &str) -> Saved {
        let mut out = Saved::default();
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
            match (k.trim(), v.trim()) {
                ("best", v) => out.best.iter_mut().zip(v.split(' ')).for_each(|(b, v)| *b = v.parse().unwrap_or(0)),
                ("quality", "low") => out.quality = Quality::Low,
                ("quality", "high") => out.quality = Quality::High,
                ("invert", v) => out.invert = v == "true",
                ("muted", v) => out.muted = v == "true",
                _ => {}
            }
        }
        out
    }

    fn text(&self) -> String {
        let best = self.best.map(|b| b.to_string()).join(" ");
        format!("best={best}\nquality={}\ninvert={}\nmuted={}\n", format!("{:?}", self.quality).to_lowercase(), self.invert, self.muted)
    }

    fn store(&self) {
        let Some(f) = Self::file() else { return };
        let done = f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&f, self.text()));
        if let Err(e) = done {
            log::warn!("cannot save {}: {e}", f.display());
        }
    }
}

struct Running {
    window: Arc<Window>,
    renderer: Renderer,
    input: egui_winit::State,
}

pub struct Options {
    pub level: Option<usize>,
    pub seed: Option<u64>,
    pub size: (u32, u32),
    pub fullscreen: bool,
    pub autopilot: bool,
    /// Leave after this many seconds and report the speed.
    pub bench: Option<f32>,
}

pub struct App {
    opts: Options,
    run: Option<Running>,
    egui: egui::Context,
    ui: Ui,
    sound: Option<Sound>,
    saved: Saved,
    screen: Screen,
    level: usize,
    game: Option<Game>,
    /// The map being built, and how far it is.
    building: Option<(JoinHandle<Map>, Arc<AtomicU32>)>,
    record: bool,
    keys: HashSet<KeyCode>,
    buttons: HashSet<MouseButton>,
    fire_missile: bool,
    fire_pulse: bool,
    quit: bool,
    last: Instant,
    started: Instant,
    frames: Vec<f32>,
    fps: f32,
    pub error: Option<anyhow::Error>,
}

/// One pass of the interface.
pub fn run_ui(ctx: &egui::Context, raw: egui::RawInput, ui: &mut Ui, view: &View) -> (egui::FullOutput, Option<Action>) {
    let mut action = None;
    let out = ctx.run_ui(raw, |root| action = ui.show(root, view));
    (out, action)
}

pub fn ui_frame(ctx: &egui::Context, out: egui::FullOutput) -> UiFrame {
    UiFrame { jobs: ctx.tessellate(out.shapes, out.pixels_per_point), textures: out.textures_delta, scale: out.pixels_per_point }
}

/// Some players want it like in a plane: pull back, here the down key, to climb.
fn up_or_down(climb: f32, invert: bool) -> f32 {
    if invert { -climb } else { climb }
}

fn new_seed() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
    crate::util::Rng::new(now).next() % 1_000_000
}

impl App {
    pub fn new(opts: Options) -> App {
        let saved = Saved::load();
        let sound = Sound::open();
        if let Some(s) = &sound {
            s.mute(saved.muted);
        }
        let mut app = App {
            run: None,
            egui: egui::Context::default(),
            ui: Ui::default(),
            sound,
            saved,
            screen: Screen::Menu,
            level: 0,
            game: None,
            building: None,
            record: false,
            keys: HashSet::new(),
            buttons: HashSet::new(),
            fire_missile: false,
            fire_pulse: false,
            quit: false,
            last: Instant::now(),
            started: Instant::now(),
            frames: vec![],
            fps: 60.0,
            error: None,
            opts,
        };
        // Without a level from the command line, the first one flies by behind the menu
        app.build(app.opts.level.unwrap_or(0));
        if app.opts.level.is_some() {
            app.screen = Screen::Building;
        }
        app
    }

    fn build(&mut self, level: usize) {
        let progress = Arc::new(AtomicU32::new(0));
        let p = progress.clone();
        let seed = self.opts.seed.unwrap_or_else(new_seed);
        self.level = level;
        self.building = Some((std::thread::spawn(move || build_checked(level, seed, &p)), progress));
    }

    fn open(&mut self, el: &ActiveEventLoop) -> Result<Running> {
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Canyon Wing")
                    .with_inner_size(winit::dpi::LogicalSize::new(self.opts.size.0, self.opts.size.1))
                    .with_min_inner_size(winit::dpi::LogicalSize::new(640, 400))
                    .with_fullscreen(self.opts.fullscreen.then_some(Fullscreen::Borderless(None))),
            )?,
        );
        let size = window.inner_size();
        let mut renderer = Renderer::new(Some(window.clone()), (size.width, size.height), self.saved.quality)?;
        if self.opts.bench.is_some() {
            renderer.hurry();
        }
        let input = egui_winit::State::new(self.egui.clone(), egui::ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), None, None);
        Ok(Running { window, renderer, input })
    }

    fn start(&mut self, map: Arc<Map>, screen: Screen) {
        let mut g = Game::new(map);
        g.peaceful = screen != Screen::Play;
        g.autopilot = g.peaceful || self.opts.autopilot;
        if g.peaceful {
            g.message.1 = 0.0;
        }
        self.game = Some(g);
        self.screen = screen;
        self.record = false;
        self.fire_missile = false;
        self.fire_pulse = false;
    }

    fn act(&mut self, a: Action) {
        if let Some(s) = &self.sound {
            s.play(Sfx::Click);
        }
        let map = self.game.as_ref().map(|g| g.map.clone());
        match (a, map) {
            (Action::Choose(level), _) => {
                self.build(level);
                self.screen = Screen::Building;
            }
            (Action::Launch | Action::Retry, Some(m)) => self.start(m, Screen::Play),
            (Action::Menu, Some(m)) => self.start(m, Screen::Menu),
            (Action::Resume, _) => self.screen = Screen::Play,
            (Action::Quality, _) => {
                self.saved.quality = self.saved.quality.next();
                if let Some(r) = &mut self.run {
                    r.renderer.set_quality(self.saved.quality);
                }
                self.saved.store();
            }
            (Action::Invert, _) => {
                self.saved.invert ^= true;
                self.saved.store();
            }
            (Action::Mute, _) => {
                self.saved.muted ^= true;
                if let Some(s) = &self.sound {
                    s.mute(self.saved.muted);
                }
                self.saved.store();
            }
            (Action::Quit, _) => self.quit = true,
            _ => {}
        }
    }

    fn key(&mut self, k: KeyCode) {
        use KeyCode::*;
        let action = match (self.screen, k) {
            (_, F11) => {
                if let Some(r) = &self.run {
                    let full = r.window.fullscreen().is_some();
                    r.window.set_fullscreen((!full).then_some(Fullscreen::Borderless(None)));
                }
                None
            }
            (_, F3) => Some(Action::Quality),
            (_, KeyM) => Some(Action::Mute),
            (_, KeyI) => Some(Action::Invert),
            (Screen::Menu, Digit1 | Numpad1) => Some(Action::Choose(0)),
            (Screen::Menu, Digit2 | Numpad2) => Some(Action::Choose(1)),
            (Screen::Menu, Digit3 | Numpad3) => Some(Action::Choose(2)),
            (Screen::Menu, Digit4 | Numpad4) => Some(Action::Choose(3)),
            (Screen::Briefing, KeyN) => Some(Action::Choose(self.level)),
            (Screen::Briefing | Screen::Result, Escape) => Some(Action::Menu),
            (Screen::Play, Escape | KeyP) => {
                self.screen = Screen::Pause;
                None
            }
            (Screen::Play, KeyX | KeyF | ControlRight) => {
                self.fire_missile = true;
                None
            }
            (Screen::Play, KeyE | KeyC) => {
                self.fire_pulse = true;
                None
            }
            (Screen::Pause, Escape | KeyP) => Some(Action::Resume),
            (Screen::Pause | Screen::Result, KeyR) => Some(Action::Retry),
            (Screen::Play | Screen::Building, _) => None,
            // In every menu the same keys move the highlight and choose
            (_, Enter | NumpadEnter | Space) => self.ui.nav.chosen(),
            _ => {
                let nav = &mut self.ui.nav;
                match k {
                    ArrowLeft | KeyA => nav.step(-1.0, 0.0),
                    ArrowRight | KeyD => nav.step(1.0, 0.0),
                    ArrowUp | KeyW => nav.step(0.0, -1.0),
                    ArrowDown | KeyS => nav.step(0.0, 1.0),
                    Tab => nav.next(),
                    _ => {}
                }
                None
            }
        };
        if let Some(a) = action {
            self.act(a);
        }
    }

    fn input(&mut self) -> Input {
        use KeyCode::*;
        let down = |keys: &[KeyCode]| keys.iter().any(|k| self.keys.contains(k)) as i32 as f32;
        let climb = down(&[ArrowUp, KeyW]) - down(&[ArrowDown, KeyS]);
        let input = Input {
            turn: down(&[ArrowRight, KeyD]) - down(&[ArrowLeft, KeyA]),
            climb: up_or_down(climb, self.saved.invert),
            speed: down(&[ShiftLeft, ShiftRight]) - down(&[KeyQ]),
            gun: self.keys.contains(&Space) || self.buttons.contains(&MouseButton::Left),
            missile: self.fire_missile,
            pulse: self.fire_pulse,
        };
        (self.fire_missile, self.fire_pulse) = (false, false);
        input
    }

    fn advance(&mut self, dt: f32) {
        if self.building.as_ref().is_some_and(|b| b.0.is_finished()) {
            let map = match self.building.take().unwrap().0.join() {
                Ok(m) => Arc::new(m),
                Err(_) => {
                    self.error = Some(anyhow::anyhow!("building the map failed"));
                    return;
                }
            };
            if let Some(r) = &mut self.run {
                r.renderer.load(&map);
            }
            self.ui.set_map(&self.egui, &map);
            let next = match self.screen {
                Screen::Menu => Screen::Menu,
                _ if self.opts.level.take().is_some() => Screen::Play,
                _ => Screen::Briefing,
            };
            self.start(map, next);
            self.last = Instant::now();
        }
        let input = self.input();
        let Some(g) = &mut self.game else { return };
        if self.screen != Screen::Pause {
            g.update(dt, if self.screen == Screen::Play { input } else { Input::default() });
        }
        let sounds = std::mem::take(&mut g.sounds);
        let over = matches!(g.phase, Phase::Won(t) if t > 4.0) || g.phase == Phase::Lost;
        // Behind a menu the flight starts again at the end
        if over && matches!(self.screen, Screen::Menu | Screen::Briefing) {
            let map = g.map.clone();
            self.start(map, self.screen);
        } else if over && self.screen == Screen::Play {
            if matches!(g.phase, Phase::Won(_)) && g.score > self.saved.best[self.level] && !g.autopilot {
                self.saved.best[self.level] = g.score;
                self.record = true;
                self.saved.store();
            }
            self.screen = Screen::Result;
        }
        if let (Some(s), Some(g)) = (&self.sound, &self.game) {
            let flying = self.screen == Screen::Play && matches!(g.phase, Phase::Flying | Phase::Won(_));
            if self.screen == Screen::Play {
                sounds.into_iter().for_each(|x| s.play(x));
            }
            let engine = if flying { (-g.player.vel.z / g.level.speed).clamp(0.4, 1.7) } else { 0.0 };
            s.set(Scene { engine, tune: self.level, music: if self.screen == Screen::Pause { 0.25 } else { 0.8 } });
        }
    }

    fn redraw(&mut self, el: &ActiveEventLoop) {
        let real = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        self.fps += (1.0 / real.max(1e-4) - self.fps) * 0.06;
        if let Some(secs) = self.opts.bench {
            match &self.game {
                None => self.started = Instant::now(),
                Some(_) => self.frames.push(real * 1000.0),
            }
            if self.started.elapsed().as_secs_f32() > secs {
                let mut f = std::mem::take(&mut self.frames);
                f.sort_by(f32::total_cmp);
                let at = |q: f32| f[((f.len() - 1) as f32 * q) as usize];
                println!("{} pictures, middle {:.1} ms, slowest 1 % {:.1} ms", f.len(), at(0.5), at(0.99));
                el.exit();
            }
        }
        self.advance(real.min(0.05));
        if self.error.is_some() {
            el.exit();
            return;
        }
        let Some(r) = &mut self.run else { return };
        // The interface keeps its proportions at every window size
        let size = r.window.inner_size();
        let zoom = (size.height as f32 / 800.0).min(size.width as f32 / 1120.0) / r.window.scale_factor() as f32;
        self.egui.set_zoom_factor(zoom.clamp(0.4, 5.0));
        let frame = self.game.as_ref().map(|g| g.frame()).unwrap_or_else(empty);
        let gpu = format!("{} ({:?})", r.renderer.adapter.name, r.renderer.adapter.backend);
        let view = View {
            screen: self.screen,
            level: self.level,
            progress: self.building.as_ref().map_or(100, |b| b.1.load(Ordering::Relaxed)),
            best: self.saved.best,
            record: self.record,
            quality: self.saved.quality,
            invert: self.saved.invert,
            muted: self.saved.muted,
            game: self.game.as_ref(),
            camera: self.game.as_ref().map_or(Mat4::IDENTITY, |_| frame.camera.matrix(r.renderer.aspect())),
            gpu: &gpu,
            fps: self.fps,
        };
        let mut raw = r.input.take_egui_input(&r.window);
        // Keys are handled in `key`; egui would move a second highlight of its own
        raw.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
        let (mut out, action) = run_ui(&self.egui, raw, &mut self.ui, &view);
        r.input.handle_platform_output(&r.window, std::mem::take(&mut out.platform_output));
        r.window.set_cursor_visible(self.screen != Screen::Play);
        r.renderer.present(&frame, ui_frame(&self.egui, out));
        r.window.request_redraw();
        if let Some(a) = action {
            self.act(a);
        }
        if self.quit {
            el.exit();
        }
    }
}

fn empty() -> Frame {
    let camera = crate::render::Camera { eye: glam::Vec3::ZERO, look: glam::Vec3::NEG_Z, up: glam::Vec3::Y, fov: 60.0 };
    Frame { camera, time: 0.0, models: vec![], puffs: vec![], lights: vec![], boost: 0.0, hurt: 0.0, white: 0.0 }
}

/// Builds a map and makes sure it can be flown; otherwise takes the next number.
pub fn build_checked(level: usize, seed: u64, progress: &AtomicU32) -> Map {
    let mut m = Map::build(level, seed, progress);
    for i in 1..20 {
        match m.check() {
            Ok(()) => break,
            Err(e) => log::warn!("map {}: {e}", m.seed),
        }
        m = Map::build(level, seed + i, progress);
    }
    m
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_some() {
            return;
        }
        match self.open(el) {
            Ok(r) => self.run = Some(r),
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(r) = &mut self.run else { return };
        let _ = r.input.on_window_event(&r.window, &event);
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => r.renderer.resize((s.width, s.height)),
            WindowEvent::RedrawRequested => self.redraw(el),
            WindowEvent::Focused(false) => {
                self.keys.clear();
                self.buttons.clear();
                if self.screen == Screen::Play && !self.opts.autopilot {
                    self.screen = Screen::Pause;
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(c) = event.physical_key {
                    if event.state == ElementState::Released {
                        self.keys.remove(&c);
                    } else if !event.repeat {
                        self.keys.insert(c);
                        self.key(c);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Released {
                    self.buttons.remove(&button);
                } else {
                    self.buttons.insert(button);
                    self.fire_missile |= button == MouseButton::Right && self.screen == Screen::Play;
                    self.fire_pulse |= button == MouseButton::Middle && self.screen == Screen::Play;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(level: Option<usize>) -> App {
        let mut a = App::new(Options { level, seed: Some(1), size: (800, 600), fullscreen: false, autopilot: false, bench: None });
        while a.game.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            a.advance(0.01);
        }
        a
    }

    #[test]
    fn the_game_starts_with_the_menu_and_stays_there() {
        let mut a = started(None);
        a.keys.insert(KeyCode::Space);
        (0..200).for_each(|_| a.advance(0.05));
        assert_eq!(a.screen, Screen::Menu);
        assert_eq!(started(Some(2)).screen, Screen::Play);
    }

    /// Paints the interface once, as the window would.
    fn paint(a: &mut App) {
        let view = View {
            screen: a.screen,
            level: a.level,
            progress: 0,
            best: [0; 4],
            record: false,
            quality: Quality::Low,
            invert: false,
            muted: false,
            game: a.game.as_ref(),
            camera: Mat4::IDENTITY,
            gpu: "",
            fps: 60.0,
        };
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        run_ui(&a.egui, egui::RawInput { screen_rect: Some(area), ..Default::default() }, &mut a.ui, &view);
    }

    fn press(a: &mut App, keys: &[KeyCode]) {
        for &k in keys {
            paint(a);
            a.key(k);
        }
        paint(a);
    }

    #[test]
    fn menus_work_with_keys_alone() {
        use KeyCode::*;
        let mut a = started(None);
        paint(&mut a);
        assert_eq!(a.ui.nav.chosen(), Some(Action::Choose(0)));
        press(&mut a, &[ArrowRight, ArrowRight]);
        assert_eq!(a.ui.nav.chosen(), Some(Action::Choose(2)));
        press(&mut a, &[ArrowLeft, ArrowLeft, ArrowLeft]);
        assert_eq!(a.ui.nav.chosen(), Some(Action::Choose(3)), "goes around the end");
        press(&mut a, &[ArrowDown]);
        assert_eq!(a.ui.nav.chosen(), Some(Action::Quit));
        press(&mut a, &[ArrowUp, ArrowLeft, Enter]);
        assert_eq!((a.screen, a.level), (Screen::Building, 2));
        while a.building.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            a.advance(0.01);
        }
        paint(&mut a);
        assert_eq!((a.screen, a.ui.nav.chosen()), (Screen::Briefing, Some(Action::Launch)));
        press(&mut a, &[Enter]);
        assert_eq!(a.screen, Screen::Play);
    }

    #[test]
    fn escape_pauses_and_leaving_the_menu_resumes() {
        use KeyCode::*;
        let mut a = started(Some(0));
        a.advance(0.05);
        for leave in [Escape, Enter] {
            let before = a.game.as_ref().unwrap().distance();
            press(&mut a, &[Escape]);
            assert_eq!(a.screen, Screen::Pause);
            (0..40).for_each(|_| a.advance(0.05));
            assert_eq!(a.game.as_ref().unwrap().distance(), before, "nothing moves while paused");
            press(&mut a, &[leave]);
            assert_eq!(a.screen, Screen::Play);
            a.advance(0.05);
            let after = a.game.as_ref().unwrap().distance();
            assert!(after > before && after < before + 20.0, "goes on from the same place");
        }
    }

    #[test]
    fn up_and_down_can_be_swapped() {
        assert_eq!((up_or_down(1.0, false), up_or_down(1.0, true), up_or_down(-1.0, true)), (1.0, -1.0, 1.0));
    }

    #[test]
    fn saved_values_come_back() {
        let s = Saved { best: [1, 20, 0, 4000], quality: Quality::High, invert: true, muted: true };
        assert_eq!(Saved::parse(&s.text()), s);
        assert_eq!(Saved::parse("nonsense\nbest=x 7\n"), Saved { best: [0, 7, 0, 0], ..Default::default() });
    }
}

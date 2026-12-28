//! Menus and the display in flight, painted with egui.

use crate::game::{Game, PARTS, Phase, gift_color};
use crate::level::{CEILING, levels};
use crate::map::{Foe, Map, PICTURE, PICTURE_SIDE, ROW, SHIP, START, Zone};
use crate::render::Quality;
use egui::{Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use glam::{Mat4, Vec3};

const CYAN: Color32 = Color32::from_rgb(90, 225, 255);
const ORANGE: Color32 = Color32::from_rgb(255, 140, 50);
const RED: Color32 = Color32::from_rgb(255, 70, 50);
const GREEN: Color32 = Color32::from_rgb(90, 240, 130);
const MAGENTA: Color32 = Color32::from_rgb(255, 70, 190);
const PALE: Color32 = Color32::from_rgb(222, 236, 248);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Screen {
    Menu,
    Building,
    Briefing,
    Play,
    Pause,
    Result,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Build a new map for this level.
    Choose(usize),
    Launch,
    Resume,
    Retry,
    Menu,
    Quality,
    Invert,
    Mute,
    Quit,
}

pub struct View<'a> {
    pub screen: Screen,
    pub level: usize,
    /// 0 to 100.
    pub progress: u32,
    pub best: [u32; 4],
    pub record: bool,
    pub quality: Quality,
    pub invert: bool,
    pub muted: bool,
    pub game: Option<&'a Game>,
    pub camera: Mat4,
    pub gpu: &'a str,
    pub fps: f32,
}

#[derive(Default)]
pub struct Ui {
    map: Option<egui::TextureHandle>,
    pub nav: Nav,
}

/// The highlighted entry of a menu. Keys and mouse move the same highlight.
#[derive(Default)]
pub struct Nav {
    screen: Option<Screen>,
    focus: usize,
    /// Everything that can be chosen, as painted last.
    items: Vec<(Rect, Action)>,
    clicked: Option<Action>,
}

impl Nav {
    fn begin(&mut self, screen: Screen) {
        self.items.clear();
        self.clicked = None;
        if self.screen != Some(screen) {
            self.screen = Some(screen);
            self.focus = 0;
        }
    }

    /// Adds an entry; true if it is the highlighted one.
    fn item(&mut self, ui: &egui::Ui, r: Rect, action: Action) -> bool {
        let i = self.items.len();
        let b = ui.interact(r, ui.scope_id().with(("item", i)), Sense::click());
        self.items.push((r, action));
        // A resting mouse must not hold the highlight against the keys
        if b.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) || b.clicked() {
            self.focus = i;
        }
        if b.clicked() {
            self.clicked = Some(action);
        }
        self.focus == i
    }

    /// Moves the highlight to the nearest entry in a direction, around the end of a row.
    pub fn step(&mut self, x: f32, y: f32) {
        let Some(&(from, _)) = self.items.get(self.focus) else { return };
        let way = |r: &Rect| {
            let d = r.center() - from.center();
            (d.x * x + d.y * y, (d.x * y).abs() + (d.y * x).abs())
        };
        let list = || self.items.iter().enumerate().map(|(i, (r, _))| (i, way(r))).filter(|(_, (_, off))| x == 0.0 || *off < 20.0);
        let ahead = list().filter(|(_, (along, _))| *along > 4.0).min_by(|a, b| (a.1.0 + a.1.1).total_cmp(&(b.1.0 + b.1.1)));
        let around = || list().min_by(|a, b| a.1.0.total_cmp(&b.1.0)).filter(|_| x != 0.0);
        if let Some((i, _)) = ahead.or_else(around) {
            self.focus = i;
        }
    }

    pub fn next(&mut self) {
        self.focus = (self.focus + 1) % self.items.len().max(1);
    }

    pub fn chosen(&self) -> Option<Action> {
        self.items.get(self.focus).map(|i| i.1)
    }
}

fn fade(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn text(p: &Painter, at: Pos2, anchor: Align2, s: impl ToString, size: f32, c: Color32) -> Rect {
    let s = s.to_string();
    p.text(at + vec2(1.0, 1.5), anchor, &s, FontId::proportional(size), Color32::from_black_alpha((c.a() as f32 * 0.7) as u8));
    p.text(at, anchor, s, FontId::proportional(size), c)
}

fn panel(p: &Painter, r: Rect) {
    p.rect_filled(r, CornerRadius::same(10), Color32::from_rgba_unmultiplied(8, 16, 34, 232));
    p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, fade(CYAN, 0.45)), StrokeKind::Inside);
}

fn bar(p: &Painter, r: Rect, share: f32, c: Color32) {
    p.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(130));
    let mut f = r.shrink(2.0);
    f.set_width(f.width() * share.clamp(0.0, 1.0));
    p.rect_filled(f, CornerRadius::same(2), c);
    p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0, fade(PALE, 0.5)), StrokeKind::Inside);
}

fn gradient(p: &Painter, r: Rect, top: Color32, low: Color32) {
    let mut m = Mesh::default();
    for (at, c) in [(r.left_top(), top), (r.right_top(), top), (r.right_bottom(), low), (r.left_bottom(), low)] {
        m.colored_vertex(at, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}

fn button(ui: &egui::Ui, nav: &mut Nav, r: Rect, label: &str, action: Action, main: bool) {
    let hot = nav.item(ui, r, action);
    let p = ui.painter();
    let c = if main { ORANGE } else { CYAN };
    p.rect_filled(r, CornerRadius::same(8), if hot { fade(c, 0.55) } else if main { fade(c, 0.32) } else { Color32::from_rgba_unmultiplied(12, 26, 50, 235) });
    p.rect_stroke(r, CornerRadius::same(8), Stroke::new(if hot { 3.0 } else { 1.2 }, if hot { Color32::WHITE } else { c }), StrokeKind::Inside);
    text(p, r.center(), Align2::CENTER_CENTER, label, 17.0, Color32::WHITE);
}

/// A row of buttons in the middle.
fn row(ui: &egui::Ui, nav: &mut Nav, y: f32, list: &[(&str, Action, bool)]) {
    let (w, gap) = (190.0, 14.0);
    let x = ui.max_rect().center().x - (list.len() as f32 * (w + gap) - gap) / 2.0;
    for (i, (label, action, main)) in list.iter().enumerate() {
        button(ui, nav, Rect::from_min_size(pos2(x + i as f32 * (w + gap), y), vec2(w, 44.0)), label, *action, *main);
    }
}

impl Ui {
    pub fn set_map(&mut self, ctx: &egui::Context, m: &Map) {
        // Wide maps are thinned to a size every graphics card takes
        let skip = m.rows.div_ceil(2048);
        let w = m.rows / skip;
        let px = (0..PICTURE).flat_map(|y| (0..w).map(move |x| m.picture[y * m.rows + x * skip])).map(|c| Color32::from_rgb(c[0], c[1], c[2])).collect();
        let image = egui::ColorImage::new([w, PICTURE], px);
        self.map = Some(ctx.load_texture("map", image, egui::TextureOptions::LINEAR));
    }

    pub fn show(&mut self, ui: &mut egui::Ui, v: &View) -> Option<Action> {
        let full = ui.max_rect();
        let p = ui.painter().clone();
        if let (Some(g), true) = (v.game, matches!(v.screen, Screen::Play | Screen::Pause)) {
            self.flight(&p, full, g, v);
        }
        if v.screen != Screen::Play {
            let dark = if v.screen == Screen::Pause { 120 } else { 70 };
            p.rect_filled(full, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(4, 8, 22, dark));
        }
        let mut nav = std::mem::take(&mut self.nav);
        nav.begin(v.screen);
        match v.screen {
            Screen::Menu => self.menu(ui, &mut nav, v),
            Screen::Building => {
                let c = full.center();
                text(&p, c - vec2(0.0, 60.0), Align2::CENTER_CENTER, levels()[v.level].name, 40.0, Color32::WHITE);
                let step = ["Laying out the canyon", "Raising mountains", "Digging rivers and seas", "Planting forests", "Building space cities"][(v.progress as usize / 21).min(4)];
                text(&p, c, Align2::CENTER_CENTER, step, 20.0, PALE);
                bar(&p, Rect::from_center_size(c + vec2(0.0, 36.0), vec2(420.0, 16.0)), v.progress as f32 / 100.0, CYAN);
            }
            Screen::Briefing => self.briefing(ui, &mut nav, v),
            Screen::Play => {}
            Screen::Pause => {
                let c = full.center();
                text(&p, c - vec2(0.0, 150.0), Align2::CENTER_CENTER, "PAUSED", 52.0, Color32::WHITE);
                controls(&p, c - vec2(0.0, 20.0), v.invert);
                row(ui, &mut nav, c.y + 100.0, &[("Resume  (Esc)", Action::Resume, true), ("Restart  (R)", Action::Retry, false), ("Main menu", Action::Menu, false)]);
                self.options(ui, &mut nav, c.y + 160.0, v, false);
                text(&p, c + vec2(0.0, 226.0), Align2::CENTER_CENTER, CHOOSE, 15.0, PALE);
            }
            Screen::Result => self.result(ui, &mut nav, v),
        }
        let action = nav.clicked;
        self.nav = nav;
        action
    }

    fn options(&self, ui: &egui::Ui, nav: &mut Nav, y: f32, v: &View, quit: bool) {
        let q = format!("Quality: {:?}  (F3)", v.quality);
        let i = format!("Up/down: {}  (I)", if v.invert { "inverted" } else { "normal" });
        let s = format!("Sound: {}  (M)", if v.muted { "off" } else { "on" });
        let mut list = vec![(q.as_str(), Action::Quality, false), (i.as_str(), Action::Invert, false), (s.as_str(), Action::Mute, false)];
        if quit {
            list.push(("Quit", Action::Quit, false));
        }
        row(ui, nav, y, &list);
    }

    fn menu(&self, ui: &egui::Ui, nav: &mut Nav, v: &View) {
        let full = ui.max_rect();
        let p = ui.painter();
        let mid = full.center().x;
        let top = full.top() + full.height() * 0.09;
        text(p, pos2(mid, top + 30.0), Align2::CENTER_CENTER, "CANYON WING", 72.0, Color32::WHITE);
        text(p, pos2(mid, top + 82.0), Align2::CENTER_CENTER, "Choose a level. Every flight gets a new map.", 19.0, CYAN);

        let (w, h, gap) = (228.0f32.min(full.width() / 4.4), 292.0, 16.0);
        let x = mid - (4.0 * (w + gap) - gap) / 2.0;
        let y = full.center().y - h / 2.0 + 14.0;
        for (i, l) in levels().iter().enumerate() {
            let mut r = Rect::from_min_size(pos2(x + i as f32 * (w + gap), y), vec2(w, h));
            let hot = nav.item(ui, r, Action::Choose(i));
            if hot {
                r = r.translate(vec2(0.0, -6.0));
            }
            panel(p, r);
            let k = &l.look;
            let art = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(w - 16.0, 112.0));
            gradient(p, art, hex(k.sky_top), hex(k.sky_low));
            let clip = p.with_clip_rect(art);
            clip.circle_filled(art.min + vec2(art.width() * 0.74, 30.0), 13.0, hex(k.sun_color));
            // A small landscape in the colours of the level
            for (layer, (c, base, high)) in [(k.rock[0], 0.60, 34.0), (k.rock[1], 0.74, 26.0), (k.grass[0], 0.90, 12.0)].into_iter().enumerate() {
                let y = |t: f32| {
                    let a = t * (7.0 + layer as f32 * 3.0) + i as f32 * 2.3 + layer as f32;
                    art.top() + art.height() * base - high * (a.sin() * 0.5 + (a * 2.3).sin() * 0.3).abs().powf(0.8)
                };
                let mut m = Mesh::default();
                for s in 0..=40 {
                    let t = s as f32 / 40.0;
                    m.colored_vertex(pos2(art.left() + art.width() * t, y(t)), hex(c));
                    m.colored_vertex(pos2(art.left() + art.width() * t, art.bottom()), hex(c));
                    if s > 0 {
                        let n = s * 2;
                        m.add_triangle(n - 2, n - 1, n);
                        m.add_triangle(n - 1, n, n + 1);
                    }
                }
                clip.add(Shape::mesh(m));
            }
            let grade = [GREEN, Color32::from_rgb(255, 215, 80), ORANGE, RED][i];
            text(p, r.min + vec2(14.0, 142.0), Align2::LEFT_CENTER, l.name, 20.0, Color32::WHITE);
            text(p, r.min + vec2(14.0, 164.0), Align2::LEFT_CENTER, format!("{}  -  key {}", l.grade, i + 1), 14.0, grade);
            let words = p.layout(l.about.into(), FontId::proportional(14.0), PALE, w - 28.0);
            p.galley(r.min + vec2(14.0, 180.0), words, PALE);
            let best = if v.best[i] > 0 { format!("Best  {}", v.best[i]) } else { "Not finished yet".into() };
            text(p, pos2(r.left() + 14.0, r.bottom() - 18.0), Align2::LEFT_CENTER, best, 14.0, fade(CYAN, 0.9));
            if hot {
                p.rect_stroke(r, CornerRadius::same(10), Stroke::new(3.0, Color32::WHITE), StrokeKind::Inside);
            }
        }
        let below = y + h + 22.0;
        panel(p, Rect::from_center_size(pos2(mid, below + 8.0), vec2(800.0, 28.0)));
        text(p, pos2(mid, below + 8.0), Align2::CENTER_CENTER, KEYS, 15.0, PALE);
        text(p, full.left_bottom() + vec2(10.0, -8.0), Align2::LEFT_BOTTOM, v.gpu, 12.0, fade(PALE, 0.6));
        self.options(ui, nav, below + 34.0, v, true);
        text(p, pos2(mid, below + 98.0), Align2::CENTER_CENTER, CHOOSE, 15.0, PALE);
    }

    /// The whole map as a strip, with what waits there.
    fn briefing(&self, ui: &egui::Ui, nav: &mut Nav, v: &View) {
        let full = ui.max_rect();
        let p = ui.painter();
        let l = &levels()[v.level];
        let mid = full.center();
        text(p, pos2(mid.x, full.top() + 70.0), Align2::CENTER_CENTER, l.name, 52.0, Color32::WHITE);
        text(p, pos2(mid.x, full.top() + 112.0), Align2::CENTER_CENTER, format!("{}  -  {}", l.grade, l.about), 18.0, PALE);
        if let (Some(tex), Some(g)) = (&self.map, v.game) {
            let m = &g.map;
            let w = (full.width() - 90.0).min(1200.0);
            let r = Rect::from_center_size(pos2(mid.x, mid.y + 10.0), vec2(w, (w / 8.5).max(100.0)));
            panel(p, r.expand2(vec2(12.0, 44.0)));
            let u = |s: f32| (s - START) / (m.rows as f32 * ROW);
            let x = |s: f32| r.left() + r.width() * s / m.length;
            p.image(tex.id(), r, Rect::from_min_max(pos2(u(0.0), 0.0), pos2(u(m.length), 1.0)), Color32::WHITE);
            let y = |x: f32| r.center().y + x / PICTURE_SIDE * r.height() / 2.0;
            let way: Vec<Pos2> = (0..=300).map(|i| i as f32 / 300.0 * m.length).map(|s| pos2(x(s), y(m.way(s).x))).collect();
            p.extend(Shape::dashed_line(&way, Stroke::new(1.6, Color32::from_white_alpha(170)), 5.0, 5.0));
            for (k, at) in &m.foes {
                let (c, size) = match k {
                    Foe::Mine => (Color32::YELLOW, 2.4),
                    Foe::Launcher => (MAGENTA, 4.0),
                    _ => (RED, 2.4),
                };
                p.circle(pos2(x(-at.z), y(at.x)), size, c, Stroke::new(0.8, Color32::BLACK));
            }
            for (at, _) in &m.ships {
                p.rect(Rect::from_center_size(pos2(x(-at.z), y(at.x)), vec2(7.0, 24.0)), CornerRadius::same(2), RED, Stroke::new(1.0, Color32::WHITE), StrokeKind::Outside);
            }
            for (k, at) in &m.gifts {
                let c = gift_color(*k);
                let c = Color32::from_rgb((c.x * 255.0) as u8, (c.y * 255.0) as u8, (c.z * 255.0) as u8);
                p.circle_stroke(pos2(x(-at.z), y(at.x)), 3.4, Stroke::new(1.6, c));
            }
            text(p, pos2(r.left(), r.top() - 20.0), Align2::LEFT_CENTER, "START", 14.0, GREEN);
            text(p, pos2(r.right(), r.top() - 20.0), Align2::RIGHT_CENTER, "GATE", 14.0, CYAN);
            text(p, pos2(mid.x, r.top() - 20.0), Align2::CENTER_CENTER, format!("Map {}   -   {:.0} km   -   {} enemies   -   {} battleships", m.seed, m.length / 1000.0, m.foes.len(), m.ships.len()), 14.0, PALE);
            for (i, (s, z)) in m.zones.iter().enumerate().filter(|z| z.1.0 < m.length) {
                let end = m.zones.get(i + 1).map_or(m.length, |n| n.0).min(m.length);
                let name = match z {
                    Zone::Hills => "hills",
                    Zone::Canyon => "canyon",
                    Zone::Sea => "sea",
                    Zone::City => "city",
                    Zone::Forest => "forest",
                };
                let (a, b) = (x(s.max(0.0)), x(end));
                if b - a > 34.0 {
                    text(p, pos2((a + b) / 2.0, r.bottom() + 18.0), Align2::CENTER_CENTER, name, 14.0, PALE);
                }
                if i > 0 {
                    p.vline(a, r.bottom() + 6.0..=r.bottom() + 28.0, Stroke::new(1.0, fade(PALE, 0.4)));
                }
            }
        }
        panel(p, Rect::from_center_size(pos2(mid.x, full.bottom() - 136.0), vec2(800.0, 28.0)));
        text(p, pos2(mid.x, full.bottom() - 136.0), Align2::CENTER_CENTER, KEYS, 15.0, PALE);
        row(ui, nav, full.bottom() - 104.0, &[("Launch", Action::Launch, true), ("New map  (N)", Action::Choose(v.level), false), ("Back  (Esc)", Action::Menu, false)]);
        text(p, pos2(mid.x, full.bottom() - 38.0), Align2::CENTER_CENTER, CHOOSE, 15.0, PALE);
    }

    fn result(&self, ui: &egui::Ui, nav: &mut Nav, v: &View) {
        let c = ui.max_rect().center();
        let p = ui.painter();
        let Some(g) = v.game else { return };
        let won = matches!(g.phase, Phase::Won(_));
        panel(p, Rect::from_center_size(c - vec2(0.0, 40.0), vec2(520.0, 270.0)));
        text(p, c - vec2(0.0, 130.0), Align2::CENTER_CENTER, if won { "LEVEL COMPLETE" } else { "GAME OVER" }, 44.0, if won { GREEN } else { RED });
        let share = (g.distance() / g.map.length * 100.0).min(100.0);
        for (i, (k, val)) in [("Score", g.score.to_string()), ("Enemies destroyed", g.kills.to_string()), ("Distance", format!("{share:.0} %"))].into_iter().enumerate() {
            let y = c.y - 72.0 + i as f32 * 34.0;
            text(p, pos2(c.x - 180.0, y), Align2::LEFT_CENTER, k, 21.0, PALE);
            text(p, pos2(c.x + 180.0, y), Align2::RIGHT_CENTER, val, 23.0, Color32::WHITE);
        }
        if v.record {
            text(p, c + vec2(0.0, 50.0), Align2::CENTER_CENTER, "NEW BEST SCORE", 22.0, ORANGE);
        }
        let mut list = vec![];
        if won && v.level < 3 {
            list.push(("Next level", Action::Choose(v.level + 1), true));
            list.push(("Fly again  (R)", Action::Retry, false));
        } else {
            list.push(("Fly again  (R)", Action::Retry, true));
        }
        list.push(("Main menu  (Esc)", Action::Menu, false));
        row(ui, nav, c.y + 120.0, &list);
        text(p, c + vec2(0.0, 186.0), Align2::CENTER_CENTER, CHOOSE, 15.0, PALE);
    }

    fn flight(&self, p: &Painter, full: Rect, g: &Game, v: &View) {
        let pl = &g.player;
        let on_screen = |w: Vec3| -> Option<Pos2> {
            let c = v.camera * w.extend(1.0);
            (c.w > 1.0).then(|| pos2(full.left() + (c.x / c.w * 0.5 + 0.5) * full.width(), full.top() + (0.5 - c.y / c.w * 0.5) * full.height()))
        };
        if g.phase == Phase::Flying {
            // Two sights in line show where the guns point
            for (far, size) in [(110.0, 19.0), (420.0, 10.0)] {
                if let Some(c) = on_screen(g.sight(far)) {
                    let color = if g.lock.is_some() { ORANGE } else { CYAN };
                    let r = Rect::from_center_size(c, Vec2::splat(size * 2.0));
                    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                        let k = c + vec2(x, y) * size;
                        p.line_segment([k, k - vec2(x * size * 0.55, 0.0)], Stroke::new(2.0, color));
                        p.line_segment([k, k - vec2(0.0, y * size * 0.55)], Stroke::new(2.0, color));
                    }
                    if far > 200.0 {
                        p.circle_filled(r.center(), 1.8, color);
                    }
                }
            }
            for (id, e, part, at) in g.enemies.iter().flat_map(|(id, e)| e.targets().map(move |(part, at)| (id, e, part, at))) {
                let Some(c) = on_screen(at) else { continue };
                let far = at.distance(pl.pos);
                let ship = e.kind == Foe::Battleship;
                let r = (2600.0 / far).clamp(7.0, if ship { 14.0 } else { 46.0 });
                if g.lock == Some(*id) && g.lock_part == part {
                    let a = g.time * 2.0;
                    let k: Vec<Pos2> = (0..4).map(|i| c + Vec2::angled(a + i as f32 * std::f32::consts::FRAC_PI_2) * (r + 9.0)).collect();
                    p.add(Shape::closed_line(k, Stroke::new(2.4, RED)));
                    text(p, c + vec2(r + 14.0, 0.0), Align2::LEFT_CENTER, if ship && e.parts[part] > 0.0 { format!("{} {far:.0}", PARTS[part].name) } else { format!("LOCK {far:.0}") }, 13.0, RED);
                } else if e.kind != Foe::Mine && far < 1100.0 {
                    p.rect_stroke(Rect::from_center_size(c, Vec2::splat(r * 1.7)), CornerRadius::ZERO, Stroke::new(1.0, fade(ORANGE, 0.55)), StrokeKind::Middle);
                }
            }

            // How much the big ones can still take
            for (_, e) in g.enemies.iter().filter(|(_, e)| matches!(e.kind, Foe::Battleship | Foe::Launcher) && e.pos.distance(pl.pos) < 1300.0) {
                let (all, high) = if e.kind == Foe::Battleship { (g.level.ship_hp, 56.0) } else { (8.0, 20.0) };
                if let Some(c) = on_screen(e.pos + Vec3::Y * high) {
                    bar(p, Rect::from_center_size(c, vec2(if all > 10.0 { 110.0 } else { 44.0 }, 8.0)), e.hp / all, if all > 10.0 { RED } else { MAGENTA });
                }
            }
        }

        // Shield, missiles, pulse, fighters left
        let r = Rect::from_min_size(full.left_bottom() + vec2(18.0, -126.0), vec2(270.0, 108.0));
        panel(p, r);
        let share = pl.shield / 100.0;
        let c = if share > 0.5 { GREEN } else if share > 0.25 { ORANGE } else { RED };
        text(p, r.min + vec2(14.0, 20.0), Align2::LEFT_CENTER, "SHIELD", 13.0, PALE);
        bar(p, Rect::from_min_size(r.min + vec2(76.0, 12.0), vec2(180.0, 16.0)), share, c);
        text(p, r.min + vec2(14.0, 44.0), Align2::LEFT_CENTER, "MISSILES", 13.0, PALE);
        for i in 0..pl.missiles.min(16) {
            let m = Rect::from_min_size(r.min + vec2(80.0 + i as f32 * 11.0, 36.0), vec2(6.0, 16.0));
            p.rect_filled(m, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, CYAN);
        }
        text(p, r.min + vec2(14.0, 67.0), Align2::LEFT_CENTER, "PULSE  E", 13.0, PALE);
        let ready = pl.pulse >= 1.0;
        bar(p, Rect::from_min_size(r.min + vec2(76.0, 60.0), vec2(180.0, 14.0)), pl.pulse, if ready { Color32::WHITE } else { fade(CYAN, 0.6) });
        text(p, r.min + vec2(14.0, 91.0), Align2::LEFT_CENTER, "FIGHTERS", 13.0, PALE);
        for i in 0..pl.lives {
            let c = r.min + vec2(88.0 + i as f32 * 24.0, 91.0);
            p.add(Shape::convex_polygon(vec![c + vec2(0.0, -8.0), c + vec2(8.0, 6.0), c + vec2(0.0, 3.0)], ORANGE, Stroke::NONE));
            p.add(Shape::convex_polygon(vec![c + vec2(0.0, -8.0), c + vec2(0.0, 3.0), c + vec2(-8.0, 6.0)], ORANGE, Stroke::NONE));
        }

        // Score and way to go
        text(p, full.left_top() + vec2(22.0, 26.0), Align2::LEFT_CENTER, format!("{:06}", g.score), 32.0, Color32::WHITE);
        text(p, full.left_top() + vec2(24.0, 52.0), Align2::LEFT_CENTER, format!("{} destroyed", g.kills), 14.0, PALE);
        let w = (full.width() * 0.36).min(520.0);
        let r = Rect::from_center_size(pos2(full.center().x, full.top() + 22.0), vec2(w, 10.0));
        bar(p, r, g.distance() / g.map.length, CYAN);
        text(p, r.right_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "GATE", 12.0, CYAN);

        // Height, with the ground below and the limit above
        let r = Rect::from_min_size(pos2(full.right() - 50.0, full.top() + 104.0), vec2(16.0, full.height() - 372.0));
        let y = |h: f32| r.bottom() - r.height() * (h / CEILING).clamp(0.0, 1.0);
        p.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(120));
        let ground = g.map.surface(pl.pos.x, g.distance());
        p.rect_filled(Rect::from_min_max(pos2(r.left(), y(ground)), r.max), CornerRadius::same(3), Color32::from_rgb(150, 105, 60));
        p.rect_filled(Rect::from_min_max(r.min, pos2(r.right(), y(CEILING * 0.92))), CornerRadius::same(3), fade(RED, 0.8));
        p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0, fade(PALE, 0.5)), StrokeKind::Inside);
        let h = pos2(r.left() - 3.0, y(pl.pos.y));
        p.add(Shape::convex_polygon(vec![h, h + vec2(-11.0, -7.0), h + vec2(-11.0, 7.0)], CYAN, Stroke::NONE));
        text(p, h - vec2(16.0, 0.0), Align2::RIGHT_CENTER, format!("{:.0}", pl.pos.y), 16.0, Color32::WHITE);
        text(p, r.center_top() - vec2(0.0, 12.0), Align2::CENTER_CENTER, "MAX", 12.0, RED);
        text(p, r.center_bottom() + vec2(0.0, 14.0), Align2::CENTER_CENTER, "ALT", 12.0, PALE);
        let speed = -pl.vel.z * 9.0;
        text(p, full.right_top() + vec2(-20.0, 26.0), Align2::RIGHT_CENTER, format!("{speed:.0} km/h"), 22.0, if pl.boost > 0.3 { ORANGE } else { Color32::WHITE });
        text(p, full.right_top() + vec2(-20.0, 50.0), Align2::RIGHT_CENTER, format!("{:.0} fps", v.fps), 12.0, fade(PALE, 0.6));

        // The canyon ahead, seen from above, flight direction up
        if let Some(tex) = &self.map {
            let r = Rect::from_min_size(full.right_bottom() + vec2(-168.0, -218.0), vec2(150.0, 200.0));
            let m = &g.map;
            let s = g.distance();
            let (back, ahead) = (150.0, 1450.0);
            let u = |s: f32| (s - START) / (m.rows as f32 * ROW);
            let mut mesh = Mesh::with_texture(tex.id());
            for (at, s, x) in [(r.left_top(), s + ahead, 0.0), (r.right_top(), s + ahead, 1.0), (r.right_bottom(), s - back, 1.0), (r.left_bottom(), s - back, 0.0)] {
                mesh.vertices.push(egui::epaint::Vertex { pos: at, uv: pos2(u(s), x), color: Color32::from_white_alpha(225) });
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(Shape::mesh(mesh));
            let on = |w: Vec3| pos2(r.center().x + w.x / PICTURE_SIDE * r.width() / 2.0, r.bottom() - (-w.z - s + back) / (back + ahead) * r.height());
            let clip = p.with_clip_rect(r);
            for (_, e) in &g.enemies {
                if e.kind == Foe::Battleship {
                    let long = SHIP.x / PICTURE_SIDE * r.width();
                    clip.rect(Rect::from_center_size(on(e.pos), vec2(long, 7.0)), CornerRadius::same(2), RED, Stroke::new(1.0, Color32::WHITE), StrokeKind::Outside);
                } else {
                    clip.circle(on(e.pos), 3.0, RED, Stroke::new(0.8, Color32::BLACK));
                }
            }
            let c = on(pl.pos);
            let turn = egui::emath::Rot2::from_angle(pl.heading().atan());
            let arrow = [vec2(0.0, -8.0), vec2(5.5, 5.0), vec2(-5.5, 5.0)].map(|v| c + turn * v);
            clip.add(Shape::convex_polygon(arrow.to_vec(), Color32::WHITE, Stroke::new(1.0, Color32::BLACK)));
            p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.5, fade(CYAN, 0.7)), StrokeKind::Outside);
        }

        let c = full.center();
        if g.message.1 > 0.0 {
            text(p, pos2(c.x, full.top() + full.height() * 0.2), Align2::CENTER_CENTER, &g.message.0, 40.0, fade(Color32::WHITE, g.message.1 * 2.0));
        }
        let warn = if g.threat().is_some() && g.phase == Phase::Flying {
            if pl.pulse >= 1.0 && !g.level.auto_pulse { "MISSILE - PRESS E" } else { "MISSILE" }
        } else if g.pull_up() {
            "DANGER"
        } else if g.spotted() {
            "SPOTTED - TURN AWAY"
        } else if pl.pos.y > CEILING * 0.92 && g.phase == Phase::Flying {
            "MAXIMUM HEIGHT"
        } else {
            return;
        };
        if (g.time * 5.0).fract() < 0.65 {
            // Not in front of the ship that shines at the player
            let (high, size) = if warn.starts_with("SPOTTED") { (0.085, 20.0) } else { (0.29, 28.0) };
            text(p, pos2(c.x, full.top() + full.height() * high), Align2::CENTER_CENTER, warn, size, RED);
        }
    }
}

const KEYS: &str = "Arrows or WASD: fly    Space: gun    X or F: missile    E: pulse    Shift: boost    Q: brake    Esc: pause    F11: full screen";

const CHOOSE: &str = "Arrow keys: select    Enter or Space: choose";

fn controls(p: &Painter, c: Pos2, invert: bool) {
    let (up, down) = if invert { ("dive", "climb") } else { ("climb", "dive") };
    panel(p, Rect::from_center_size(c, vec2(640.0, 176.0)));
    let left = [("Up / W", up), ("Down / S", down), ("Left / A", "turn left"), ("Right / D", "turn right"), ("Shift", "boost")];
    let right = [("Space, left button", "gun"), ("X, F, right button", "missile"), ("Q", "brake"), ("F11", "full screen"), ("E, middle button", "pulse, stops missiles")];
    for (x, list) in [(-300.0, left), (-20.0, right)] {
        for (i, (k, what)) in list.into_iter().enumerate() {
            let y = c.y - 64.0 + i as f32 * 32.0;
            text(p, pos2(c.x + x, y), Align2::LEFT_CENTER, k, 16.0, CYAN);
            text(p, pos2(c.x + x + if x < 0.0 { 120.0 } else { 170.0 }, y), Align2::LEFT_CENTER, what, 16.0, PALE);
        }
    }
}

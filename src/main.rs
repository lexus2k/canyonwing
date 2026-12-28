#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Canyon Wing: an arcade flight game. See README.md.

mod app;
mod game;
mod level;
mod map;
mod mesh;
mod render;
mod sound;
mod ui;
mod util;

use anyhow::{Context, Result, bail};
use game::{Game, Input};
use render::{Quality, Renderer};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use ui::{Screen, Ui, View};

const HELP: &str = "Canyon Wing - options:
  --level 1..4         start a level at once
  --seed N             use this map number instead of a random one
  --size 1280x800      window or picture size
  --fullscreen         fill the screen
  --autopilot          let the computer fly
  --bench SECONDS      leave after this time and print the speed
Pictures without a window:
  --screenshot FILE    draw one PNG picture
  --at METRES          where on the map (default 300)
  --after SECONDS      fly this long first (default 1)
  --hold KEYS          keys held meanwhile: left,right,up,down,boost,gun,missile,pulse
  --screen NAME        menu, briefing, play, pause or result (default play)
  --quality NAME       low, medium or high (default high)";

struct Shot {
    file: String,
    at: f32,
    after: f32,
    hold: String,
    screen: Screen,
    quality: Quality,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,canyonwing=info")).init();
    let mut opts = app::Options { level: None, seed: None, size: (1280, 800), fullscreen: false, autopilot: false, bench: None };
    let mut shot = Shot { file: String::new(), at: 300.0, after: 1.0, hold: String::new(), screen: Screen::Play, quality: Quality::High };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--level" => {
                let n: usize = value()?.parse()?;
                anyhow::ensure!((1..=4).contains(&n), "levels are 1 to 4");
                opts.level = Some(n - 1);
            }
            "--seed" => opts.seed = Some(value()?.parse()?),
            "--size" => {
                let v = value()?;
                let (w, h) = v.split_once('x').context("size is written like 1280x800")?;
                opts.size = (w.parse()?, h.parse()?);
            }
            "--fullscreen" => opts.fullscreen = true,
            "--autopilot" => opts.autopilot = true,
            "--bench" => opts.bench = Some(value()?.parse()?),
            "--screenshot" => shot.file = value()?,
            "--at" => shot.at = value()?.parse()?,
            "--after" => shot.after = value()?.parse()?,
            "--hold" => shot.hold = value()?,
            "--screen" => {
                shot.screen = match value()?.as_str() {
                    "menu" => Screen::Menu,
                    "briefing" => Screen::Briefing,
                    "play" => Screen::Play,
                    "pause" => Screen::Pause,
                    "result" => Screen::Result,
                    s => bail!("unknown screen {s}"),
                }
            }
            "--quality" => {
                shot.quality = match value()?.as_str() {
                    "low" => Quality::Low,
                    "medium" => Quality::Medium,
                    "high" => Quality::High,
                    s => bail!("unknown quality {s}"),
                }
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            _ => bail!("unknown option {a}\n{HELP}"),
        }
    }
    if !shot.file.is_empty() {
        return screenshot(&opts, &shot);
    }
    let events = winit::event_loop::EventLoop::new()?;
    let mut app = app::App::new(opts);
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

fn screenshot(opts: &app::Options, shot: &Shot) -> Result<()> {
    let level = opts.level.unwrap_or(0);
    let t = std::time::Instant::now();
    let map = Arc::new(app::build_checked(level, opts.seed.unwrap_or(1), &AtomicU32::new(0)));
    log::info!("map built in {:.2} s: {:?}, falls at {:?}, battleships at {:?}", t.elapsed().as_secs_f32(), map.zones, map.falls.iter().map(|f| f.s as i32).collect::<Vec<_>>(), map.ships.iter().map(|s| -s.0.z as i32).collect::<Vec<_>>());
    log::info!("birds at {:?}", map.flocks.iter().map(|f| -f.z as i32).collect::<Vec<_>>());
    log::info!("arches at {:?}", map.portals.iter().map(|a| (-a.pos.z as i32, if a.shape.spring > 0.0 { "bridge" } else { "rock" })).collect::<Vec<_>>());
    for m in [mesh::Model::House, mesh::Model::Arch, mesh::Model::Boat] {
        let mut at: Vec<i32> = map.objects.iter().flatten().filter(|o| o.model == m).map(|o| -o.pos.z as i32 / 100 * 100).collect();
        at.dedup();
        log::info!("{m:?} near {at:?}");
    }
    let mut r = Renderer::new(None, opts.size, shot.quality)?;
    r.load(&map);
    let ctx = egui::Context::default();
    let mut ui = Ui::default();
    ui.set_map(&ctx, &map);
    let mut g = Game::new(map);
    g.autopilot = shot.hold.is_empty() || opts.autopilot;
    g.jump(shot.at);
    let has = |k: &str| shot.hold.split(',').any(|h| h == k);
    let axis = |a, b| has(b) as i32 as f32 - has(a) as i32 as f32;
    for i in 0..(shot.after * 60.0) as u32 {
        let input = Input { turn: axis("left", "right"), climb: axis("down", "up"), speed: axis("brake", "boost"), gun: has("gun"), missile: has("missile") && i % 40 == 20, pulse: has("pulse") && i % 40 == 20 };
        g.update(1.0 / 60.0, input);
    }
    let frame = g.frame();
    let view = View {
        screen: shot.screen,
        level,
        progress: 100,
        best: [0; 4],
        record: true,
        quality: shot.quality,
        invert: false,
        muted: false,
        camera: frame.camera.matrix(r.aspect()),
        game: Some(&g),
        gpu: "",
        fps: 60.0,
    };
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(opts.size.0 as f32, opts.size.1 as f32));
    let raw = egui::RawInput { screen_rect: Some(area), ..Default::default() };
    let (out, _) = app::run_ui(&ctx, raw, &mut ui, &view);
    let image = r.capture(&frame, Some(app::ui_frame(&ctx, out)))?;
    image.save(&shot.file).with_context(|| format!("cannot write {}", shot.file))?;
    Ok(())
}

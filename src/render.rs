//! Draws the world with wgpu: two shadow maps, the scene, glow, then the interface.

use crate::level::{Level, hex, levels};
use crate::map::{CHUNK, CHUNK_LEN, EDGE, Map, ROW, START, VIEW};
use crate::util::Rng;
use crate::mesh::{MODELS, Model, Vertex, build};
use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, Mat4, Quat, Vec3, Vec4, vec3};
use std::sync::Arc;
use wgpu::util::DeviceExt;

const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Beyond this, trees use their simple shape.
const FAR_TREES: f32 = 320.0;
/// The same for houses.
const FAR_HOUSES: f32 = 700.0;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: Mat4,
    inverse: Mat4,
    light: [Mat4; 2],
    eye: Vec4,
    right: Vec4,
    up: Vec4,
    sun: Vec4,
    sun_color: Vec4,
    sky_top: Vec4,
    sky_low: Vec4,
    grass: [Vec4; 2],
    rock: [Vec4; 2],
    sand: Vec4,
    snow: Vec4,
    water: [Vec4; 2],
    planet: Vec4,
    storm: Vec4,
    air: Vec4,
    shadow: Vec4,
    lamps: [Light; LIGHTS],
}

/// A flash every few seconds, always the same ones at the same time: direction, strength, shape.
fn lightning(time: f32) -> Vec4 {
    const EVERY: f32 = 3.75;
    let turn = (time / EVERY).floor();
    let mut rng = Rng::new(turn as u64 * 77 + 5);
    let (wait, side, shape) = (rng.range(0.2, 2.7), rng.range(-0.42, 0.42), rng.range(0.0, 90.0));
    let t = time - turn * EVERY - wait;
    // It flickers: a short one, then a longer one
    let pulse = |t: f32, k: f32| if t > 0.0 { (-t * k).exp() } else { 0.0 };
    let strength = pulse(t, 16.0) * 0.7 + pulse(t - 0.16, 5.0);
    Vec4::new(side, if strength > 0.01 { strength } else { 0.0 }, shape, 0.0)
}

/// The most lights that shine on the scene at once.
pub const LIGHTS: usize = 12;

/// A lamp or a flame that lights what is around it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Light {
    pub pos: Vec3,
    pub range: f32,
    pub color: Vec3,
    /// Cosine of half the opening; below -1 it shines all around.
    pub cone: f32,
    pub dir: Vec3,
    /// Above 0 only a ring this far away is lit.
    pub ring: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GroundVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    /// Light, city, water depth.
    extra: [u8; 4],
}

/// One model somewhere in the world.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Instance {
    rows: [Vec4; 3],
    /// Colour and flash.
    tint: Vec4,
}

impl Instance {
    pub fn new(pos: Vec3, turn: Quat, scale: Vec3, tint: Vec3, flash: f32) -> Instance {
        let m = Mat4::from(Affine3A::from_scale_rotation_translation(scale, turn, pos));
        Instance { rows: [m.row(0), m.row(1), m.row(2)], tint: tint.extend(flash) }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Puff {
    pub pos: Vec3,
    pub size: f32,
    pub color: Vec4,
    /// Kind (0 light, 1 smoke, 2 shock wave), turn, seed.
    pub kind: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: Vec3,
    pub look: Vec3,
    pub up: Vec3,
    /// Vertical, in degrees.
    pub fov: f32,
}

impl Camera {
    pub fn matrix(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh(self.fov.to_radians(), aspect, 1.0, VIEW * 1.6) * Mat4::look_at_rh(self.eye, self.look, self.up)
    }
}

/// Everything that changes from picture to picture.
pub struct Frame {
    pub camera: Camera,
    pub time: f32,
    pub models: Vec<(Model, Instance)>,
    pub puffs: Vec<Puff>,
    /// The most important first.
    pub lights: Vec<Light>,
    pub boost: f32,
    pub hurt: f32,
    pub white: f32,
}

pub struct UiFrame {
    pub jobs: Vec<egui::ClippedPrimitive>,
    pub textures: egui::TexturesDelta,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    Low,
    Medium,
    High,
}

impl Quality {
    /// Share of the window size, samples per pixel, shadow map size.
    fn values(self) -> (f32, u32, u32) {
        match self {
            Quality::Low => (0.7, 1, 1024),
            Quality::Medium => (1.0, 4, 1536),
            Quality::High => (1.0, 4, 3072),
        }
    }
    pub fn next(self) -> Quality {
        match self {
            Quality::Low => Quality::Medium,
            Quality::Medium => Quality::High,
            Quality::High => Quality::Low,
        }
    }
}

struct Targets {
    color: wgpu::TextureView,
    resolved: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    /// Quarter size twice, sixteenth size twice.
    glow: [wgpu::TextureView; 4],
    /// Uniforms and inputs of the seven steps after the scene.
    steps: Vec<(wgpu::Buffer, wgpu::BindGroup, [f32; 2])>,
}

/// The loaded map on the graphics card.
struct Land {
    level: &'static Level,
    ground: wgpu::Buffer,
    index: wgpu::Buffer,
    indices: u32,
    chunk_bytes: u64,
    chunks: usize,
    /// Water triangles per chunk, drawn on the ground grid lifted to the surface.
    water: wgpu::Buffer,
    water_index: wgpu::Buffer,
    water_parts: Vec<std::ops::Range<u32>>,
    objects: Option<wgpu::Buffer>,
    /// Per chunk: model, simple shape, first instance, count.
    parts: Vec<Vec<(Model, Model, u32, u32)>>,
}

struct Pipelines {
    ground: wgpu::RenderPipeline,
    model: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    puff: wgpu::RenderPipeline,
    beam: wgpu::RenderPipeline,
}

pub struct Renderer {
    pub adapter: wgpu::AdapterInfo,
    pub quality: Quality,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: Option<(wgpu::Surface<'static>, wgpu::SurfaceConfiguration)>,
    size: (u32, u32),
    out_format: wgpu::TextureFormat,
    globals_layout: wgpu::BindGroupLayout,
    post_layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    noise: wgpu::TextureView,
    lights: [(wgpu::Buffer, wgpu::BindGroup); 2],
    shadow_view: wgpu::TextureView,
    shadow_size: u32,
    shadow_ground: wgpu::RenderPipeline,
    shadow_model: wgpu::RenderPipeline,
    pipes: Pipelines,
    post: [wgpu::RenderPipeline; 3],
    linear: wgpu::Sampler,
    targets: Targets,
    models: Vec<(wgpu::Buffer, u32)>,
    land: Option<Land>,
    moving: wgpu::Buffer,
    puffs: wgpu::Buffer,
    ui: egui_wgpu::Renderer,
}

fn module(device: &wgpu::Device, name: &str, parts: &[&str]) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(name), source: wgpu::ShaderSource::Wgsl(parts.concat().into()) })
}

fn uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn texture(binding: u32, depth: bool) -> wgpu::BindGroupLayoutEntry {
    let sample_type = if depth { wgpu::TextureSampleType::Depth } else { wgpu::TextureSampleType::Float { filterable: true } };
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

fn sampler(binding: u32, kind: wgpu::SamplerBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(kind), count: None }
}

fn picture(device: &wgpu::Device, (width, height): (u32, u32), format: wgpu::TextureFormat, samples: u32) -> wgpu::TextureView {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if samples == 1 {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

fn filled<T: Pod>(device: &wgpu::Device, data: &[T], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(data), usage })
}

const GROUND: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4];
const MODEL: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Unorm8x4];
const PLACED: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4];
const PUFF: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];

fn layout_of<T>(attributes: &[wgpu::VertexAttribute], each: bool) -> Option<wgpu::VertexBufferLayout<'_>> {
    let step_mode = if each { wgpu::VertexStepMode::Instance } else { wgpu::VertexStepMode::Vertex };
    Some(wgpu::VertexBufferLayout { array_stride: size_of::<T>() as u64, step_mode, attributes })
}

impl Renderer {
    pub fn new(window: Option<Arc<winit::window::Window>>, size: (u32, u32), quality: Quality) -> Result<Renderer> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::all()),
            flags: wgpu::InstanceFlags::from_env_or_default(),
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
            display: window.clone().map(|w| Box::new(w) as Box<_>),
        });
        let surface = window.map(|w| instance.create_surface(w)).transpose()?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface.as_ref(),
            apply_limit_buckets: false,
        }))
        .context("no usable graphics adapter")?;
        let info = adapter.get_info();
        log::info!("GPU: {} ({:?}, {:?})", info.name, info.device_type, info.backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()).using_alignment(adapter.limits()),
            experimental_features: Default::default(),
            memory_hints: Default::default(),
            trace: Default::default(),
        }))?;
        device.on_uncaptured_error(Arc::new(|e| {
            log::error!("GPU: {e}");
            FAULTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));

        let mut out_format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let surface = match surface {
            None => None,
            Some(s) => {
                let caps = s.get_capabilities(&adapter);
                out_format = caps.formats.iter().copied().find(|f| f.is_srgb()).or(caps.formats.first().copied()).ok_or_else(|| anyhow!("window has no pixel format"))?;
                let mut c = s.get_default_config(&adapter, size.0.max(1), size.1.max(1)).ok_or_else(|| anyhow!("window is not supported by this GPU"))?;
                c.format = out_format;
                c.present_mode = wgpu::PresentMode::Fifo;
                s.configure(&device, &c);
                Some((s, c))
            }
        };

        let layout = |entries: &[_]| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries });
        let globals_layout = layout(&[uniform(0), texture(1, true), sampler(2, wgpu::SamplerBindingType::Comparison), texture(3, false), sampler(4, wgpu::SamplerBindingType::Filtering)]);
        let light_layout = layout(&[uniform(0)]);
        let post_layout = layout(&[uniform(0), texture(1, false), texture(2, false), texture(3, false), sampler(4, wgpu::SamplerBindingType::Filtering)]);
        let uniforms = wgpu::BufferUsages::UNIFORM;
        let globals = buffer(&device, size_of::<Globals>() as u64, uniforms);
        let lights = [0, 1].map(|_| {
            let b = buffer(&device, 64, uniforms);
            let entries = &[wgpu::BindGroupEntry { binding: 0, resource: b.as_entire_binding() }];
            let g = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &light_layout, entries });
            (b, g)
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });

        let shadow = module(&device, "shadow", &[include_str!("shaders/shadow.wgsl")]);
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&light_layout)], immediate_size: 0 });
        let shadow_pipe = |vs: &str, buffers: &[Option<wgpu::VertexBufferLayout>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow"),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState { module: &shadow, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState { constant: 1, slope_scale: 1.5, clamp: 0.0 },
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_ground = shadow_pipe("vs_ground", &[layout_of::<GroundVertex>(&GROUND[..1], false)]);
        let shadow_model = shadow_pipe("vs_model", &[layout_of::<Vertex>(&MODEL[..1], false), layout_of::<Instance>(&PLACED[..3], true)]);

        let post_module = module(&device, "post", &[include_str!("shaders/post.wgsl")]);
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&post_layout)], immediate_size: 0 });
        let post = [("fs_bright", HDR), ("fs_blur", HDR), ("fs_final", out_format)].map(|(fs, format)| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&post_pl),
                vertex: wgpu::VertexState { module: &post_module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &post_module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(format.into())] }),
                multiview_mask: None,
                cache: None,
            })
        });

        let models = MODELS
            .iter()
            .map(|&m| {
                let v = build(m);
                (filled(&device, &v, wgpu::BufferUsages::VERTEX), v.len() as u32)
            })
            .collect();
        let vertex = wgpu::BufferUsages::VERTEX;
        let noise = noise_picture(&device, &queue);
        let (shadow_view, shadow_size, globals_bind) = shadow_target(&device, &globals_layout, &globals, &noise, quality);
        let pipes = pipelines(&device, &globals_layout, quality.values().1);
        let targets = targets(&device, &post_layout, &linear, size, quality);
        Ok(Renderer {
            adapter: info,
            quality,
            surface,
            size,
            out_format,
            globals_bind,
            noise,
            lights,
            shadow_view,
            shadow_size,
            shadow_ground,
            shadow_model,
            pipes,
            post,
            targets,
            models,
            land: None,
            moving: buffer(&device, 256 * size_of::<Instance>() as u64, vertex),
            puffs: buffer(&device, 256 * size_of::<Puff>() as u64, vertex),
            ui: egui_wgpu::Renderer::new(&device, out_format, egui_wgpu::RendererOptions::default()),
            globals_layout,
            post_layout,
            globals,
            linear,
            device,
            queue,
        })
    }

    pub fn set_quality(&mut self, q: Quality) {
        self.quality = q;
        (self.shadow_view, self.shadow_size, self.globals_bind) = shadow_target(&self.device, &self.globals_layout, &self.globals, &self.noise, q);
        self.pipes = pipelines(&self.device, &self.globals_layout, q.values().1);
        self.targets = targets(&self.device, &self.post_layout, &self.linear, self.size, q);
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        self.size = size;
        self.configure();
        self.targets = targets(&self.device, &self.post_layout, &self.linear, size, self.quality);
    }

    fn configure(&mut self) {
        if let Some((s, c)) = &mut self.surface {
            (c.width, c.height) = self.size;
            s.configure(&self.device, c);
        }
    }

    /// Draws as fast as it can instead of waiting for the display, to measure the speed.
    pub fn hurry(&mut self) {
        if let Some((_, c)) = &mut self.surface {
            c.present_mode = wgpu::PresentMode::AutoNoVsync;
        }
        self.configure();
    }

    pub fn aspect(&self) -> f32 {
        self.size.0 as f32 / self.size.1.max(1) as f32
    }

    pub fn load(&mut self, map: &Map) {
        let n = map.xs.len();
        let normal = |r: usize, c: usize| {
            let (r0, r1, c0, c1) = (r.saturating_sub(1), (r + 1).min(map.rows - 1), c.saturating_sub(1), (c + 1).min(n - 1));
            let dx = (map.heights[r * n + c1] - map.heights[r * n + c0]) / (map.xs[c1] - map.xs[c0]);
            let ds = (map.heights[r1 * n + c] - map.heights[r0 * n + c]) / ((r1 - r0) as f32 * ROW);
            vec3(-dx, 1.0, ds).normalize()
        };
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let chunks = (map.rows - 1) / CHUNK;
        // How near the foot of a waterfall is
        let foam = |x: f32, s: f32| map.falls.iter().filter(|f| !f.hot).map(|f| 1.0 - (x - f.foot.x).hypot(s - f.s) / 48.0).fold(0.0, f32::max);
        let mut ground = Vec::with_capacity(chunks * (CHUNK + 1) * n);
        let (mut water, mut water_index, mut water_parts) = (vec![], vec![], vec![]);
        for k in 0..chunks {
            for r in k * CHUNK..=(k + 1) * CHUNK {
                for c in 0..n {
                    let h = map.heights[r * n + c];
                    let e = map.extra[r * n + c];
                    // There is no city beside a fall: a small city share marks the ground it flows over
                    let (fall, off) = map.fall_at(map.xs[c], START + r as f32 * ROW);
                    let city = if fall { 0.2 } else { e[1] };
                    let extra = [byte(e[0]), byte(city), byte(-h / 32.0), off.map_or(0, |d| byte(0.5 + d / 136.0))];
                    ground.push(GroundVertex { pos: [map.xs[c], h, -(START + r as f32 * ROW)], normal: normal(r, c).into(), extra });
                }
            }
            let first = water_index.len() as u32;
            for r in k * CHUNK..(k + 1) * CHUNK {
                for c in 0..n - 1 {
                    let corners = [(r, c), (r, c + 1), (r + 1, c), (r + 1, c + 1)];
                    if corners.iter().all(|&(r, c)| map.heights[r * n + c] > 0.0) {
                        continue;
                    }
                    let base = water.len() as u32;
                    for (r, c) in corners {
                        let h = map.heights[r * n + c];
                        water.push(GroundVertex { pos: [map.xs[c], 0.0, -(START + r as f32 * ROW)], normal: [0.0, 1.0, 0.0], extra: [255, 0, byte(-h / 32.0), byte(foam(map.xs[c], START + r as f32 * ROW))] });
                    }
                    water_index.extend([0, 1, 2, 1, 3, 2].map(|i| base + i));
                }
            }
            water_parts.push(first..water_index.len() as u32);
        }
        let mut index = Vec::with_capacity(CHUNK * (n - 1) * 6);
        for r in 0..CHUNK as u32 {
            for c in 0..n as u32 - 1 {
                let a = r * n as u32 + c;
                let d = a + n as u32;
                index.extend([a, a + 1, d, a + 1, d + 1, d]);
            }
        }

        let mut placed = vec![];
        let mut parts = vec![];
        for list in &map.objects {
            let mut list = list.clone();
            list.sort_by_key(|o| o.model);
            let mut part: Vec<(Model, Model, u32, u32)> = vec![];
            for o in &list {
                let far = match o.model {
                    Model::Tree => Model::TreeFar,
                    Model::Pine => Model::PineFar,
                    Model::Steps => Model::StepsFar,
                    Model::Twin => Model::TwinFar,
                    Model::Drum => Model::DrumFar,
                    Model::Cluster => Model::ClusterFar,
                    Model::House => Model::HouseFar,
                    m => m,
                };
                match part.last_mut() {
                    Some(p) if p.0 == o.model => p.3 += 1,
                    _ => part.push((o.model, far, placed.len() as u32, 1)),
                }
                placed.push(Instance::new(o.pos, Quat::from_rotation_y(o.turn), o.scale, o.tint, 0.0));
            }
            parts.push(part);
        }
        let d = &self.device;
        let some = |v: Vec<GroundVertex>| if v.is_empty() { vec![GroundVertex::zeroed()] } else { v };
        water_index.extend([0; 3]);
        self.land = Some(Land {
            level: &levels()[map.level],
            chunk_bytes: ((CHUNK + 1) * n * size_of::<GroundVertex>()) as u64,
            ground: filled(d, &ground, wgpu::BufferUsages::VERTEX),
            indices: index.len() as u32,
            index: filled(d, &index, wgpu::BufferUsages::INDEX),
            chunks,
            water: filled(d, &some(water), wgpu::BufferUsages::VERTEX),
            water_index: filled(d, &water_index, wgpu::BufferUsages::INDEX),
            water_parts,
            objects: (!placed.is_empty()).then(|| filled(d, &placed, wgpu::BufferUsages::VERTEX)),
            parts,
        });
    }

    pub fn draw(&mut self, out: &wgpu::TextureView, f: &Frame, ui: Option<UiFrame>) {
        // Moving models sorted, so that equal ones are drawn together
        let mut models: Vec<&(Model, Instance)> = f.models.iter().collect();
        models.sort_by_key(|m| m.0);
        let mut groups: Vec<(Model, u32, u32)> = vec![];
        for (i, m) in models.iter().enumerate() {
            match groups.last_mut() {
                Some(g) if g.0 == m.0 => g.2 += 1,
                _ => groups.push((m.0, i as u32, 1)),
            }
        }
        let moving: Vec<Instance> = models.iter().map(|m| m.1).collect();
        let mut puffs = f.puffs.clone();
        puffs.sort_by(|a, b| b.pos.distance_squared(f.camera.eye).total_cmp(&a.pos.distance_squared(f.camera.eye)));
        for (buf, bytes) in [(&mut self.moving, bytemuck::cast_slice::<_, u8>(&moving)), (&mut self.puffs, bytemuck::cast_slice(&puffs))] {
            if buf.size() < bytes.len() as u64 {
                *buf = buffer(&self.device, bytes.len() as u64 * 2, wgpu::BufferUsages::VERTEX);
            }
            self.queue.write_buffer(buf, 0, bytes);
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        if let Some(land) = &self.land {
            let globals = self.set_globals(land, f);
            self.shadows(&mut enc, land, &groups, &globals, f);
            self.scene(&mut enc, land, &groups, puffs.len() as u32, f);
        }

        let t = &self.targets;
        let aspect = self.aspect();
        let exposure = self.land.as_ref().map_or(0.55, |l| l.level.look.exposure);
        for (i, (b, _, step)) in t.steps.iter().enumerate() {
            let last = i == t.steps.len() - 1;
            let v = [step[0], step[1], if last { f.boost } else { 0.0 }, f.hurt, aspect, f.white, f.time, exposure];
            self.queue.write_buffer(b, 0, bytemuck::cast_slice(&v));
        }
        // Bright parts, blur across and down, the same again smaller, then everything together
        let plan = [(0, &t.glow[0]), (1, &t.glow[1]), (1, &t.glow[0]), (1, &t.glow[3]), (1, &t.glow[2]), (1, &t.glow[3]), (1, &t.glow[2]), (2, out)];
        for ((pipe, view), (_, bind, _)) in plan.into_iter().zip(&t.steps) {
            let mut pass = flat_pass(&mut enc, view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            pass.set_pipeline(&self.post[pipe]);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }

        let Some(u) = ui else {
            self.queue.submit([enc.finish()]);
            return;
        };
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [self.size.0, self.size.1], pixels_per_point: u.scale };
        for (id, d) in &u.textures.set {
            for d in d.iter() {
                self.ui.update_texture(&self.device, &self.queue, *id, d);
            }
        }
        let extra = self.ui.update_buffers(&self.device, &self.queue, &mut enc, &u.jobs, &screen);
        {
            let mut pass = flat_pass(&mut enc, out, wgpu::LoadOp::Load).forget_lifetime();
            self.ui.render(&mut pass, &u.jobs, &screen);
        }
        self.queue.submit(extra.into_iter().chain([enc.finish()]));
        for id in &u.textures.free {
            self.ui.free_texture(id);
        }
    }

    fn set_globals(&self, land: &Land, f: &Frame) -> Globals {
        let l = &land.level.look;
        let cam = &f.camera;
        let ahead = (cam.look - cam.eye).normalize();
        let right = ahead.cross(cam.up).normalize();
        let view_proj = cam.matrix(self.aspect());
        // Each shadow map covers a ball in front of the camera; it moves in whole texels
        let light = |radius: f32| {
            let mut flat = ahead;
            flat.y *= 0.3;
            let mid = cam.eye + flat.normalize() * radius * 0.86;
            let view = Mat4::look_to_rh(Vec3::ZERO, -l.sun, Vec3::Y);
            let texel = radius * 2.0 / self.shadow_size as f32;
            let c = view.transform_point3(mid);
            let c = vec3((c.x / texel).floor() * texel, (c.y / texel).floor() * texel, c.z);
            let reach = radius + 900.0;
            Mat4::orthographic_rh(c.x - radius, c.x + radius, c.y - radius, c.y + radius, -c.z - reach, -c.z + radius + 300.0) * view
        };
        let radii = [110.0, 900.0];
        let most = [4, 7, LIGHTS][self.quality as usize];
        let count = f.lights.len().min(most);
        let mut lamps = [Light::zeroed(); LIGHTS];
        lamps[..count].copy_from_slice(&f.lights[..count]);
        let g = Globals {
            view_proj,
            inverse: view_proj.inverse(),
            light: radii.map(light),
            eye: cam.eye.extend(f.time),
            right: right.extend(count as f32),
            up: right.cross(ahead).extend(0.0),
            sun: l.sun.extend(l.sun_power),
            sun_color: hex(l.sun_color).extend(l.ambient),
            sky_top: hex(l.sky_top).extend(l.night),
            sky_low: hex(l.sky_low).extend(l.snow_line),
            grass: l.grass.map(|c| hex(c).extend(land.level.steps)),
            rock: l.rock.map(|c| hex(c).extend(l.neon as i32 as f32)),
            sand: hex(l.sand).extend(land.level.lava as i32 as f32),
            snow: hex(l.snow).extend(0.0),
            water: l.water.map(|c| hex(c).extend(0.0)),
            planet: hex(l.planet).extend(0.0),
            storm: if l.storm { lightning(f.time) } else { Vec4::ZERO },
            air: l.air.into(),
            shadow: Vec4::new(1.0 / self.shadow_size as f32, radii[0] * 2.0 / self.shadow_size as f32, radii[1] * 2.0 / self.shadow_size as f32, VIEW),
            lamps,
        };
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        for (i, (b, _)) in self.lights.iter().enumerate() {
            self.queue.write_buffer(b, 0, bytemuck::bytes_of(&g.light[i]));
        }
        g
    }

    fn shadows(&self, enc: &mut wgpu::CommandEncoder, land: &Land, groups: &[(Model, u32, u32)], g: &Globals, f: &Frame) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let s = self.shadow_size;
        for (i, (_, bind)) in self.lights.iter().enumerate() {
            pass.set_viewport((i as u32 * s) as f32, 0.0, s as f32, s as f32, 0.0, 1.0);
            pass.set_scissor_rect(i as u32 * s, 0, s, s);
            let seen = planes(&g.light[i]);
            let list: Vec<usize> = (0..land.chunks).filter(|&k| visible(&seen, k)).collect();
            pass.set_bind_group(0, bind, &[]);
            pass.set_pipeline(&self.shadow_ground);
            pass.set_index_buffer(land.index.slice(..), wgpu::IndexFormat::Uint32);
            for &k in &list {
                pass.set_vertex_buffer(0, land.ground.slice(k as u64 * land.chunk_bytes..));
                pass.draw_indexed(0..land.indices, 0, 0..1);
            }
            pass.set_pipeline(&self.shadow_model);
            self.objects(&mut pass, land, &list, f.camera.eye, i == 1);
            self.moving(&mut pass, groups, |m| !matches!(m, Model::Flame | Model::Bolt | Model::Gate | Model::Beam));
        }
    }

    fn objects(&self, pass: &mut wgpu::RenderPass, land: &Land, chunks: &[usize], eye: Vec3, simple: bool) {
        let Some(placed) = &land.objects else { return };
        for &k in chunks {
            let away = (START + (k as f32 + 0.5) * CHUNK_LEN + eye.z).abs();
            for &(near_model, far_model, first, count) in &land.parts[k] {
                let far = simple || away > if matches!(near_model, Model::Tree | Model::Pine) { FAR_TREES } else { FAR_HOUSES };
                let (v, n) = &self.models[if far { far_model } else { near_model } as usize];
                pass.set_vertex_buffer(0, v.slice(..));
                pass.set_vertex_buffer(1, placed.slice(first as u64 * size_of::<Instance>() as u64..));
                pass.draw(0..*n, 0..count);
            }
        }
    }

    fn moving(&self, pass: &mut wgpu::RenderPass, groups: &[(Model, u32, u32)], keep: impl Fn(Model) -> bool) {
        for &(m, first, count) in groups.iter().filter(|g| keep(g.0)) {
            let (v, n) = &self.models[m as usize];
            pass.set_vertex_buffer(0, v.slice(..));
            pass.set_vertex_buffer(1, self.moving.slice(first as u64 * size_of::<Instance>() as u64..));
            pass.draw(0..*n, 0..count);
        }
    }

    fn scene(&self, enc: &mut wgpu::CommandEncoder, land: &Land, groups: &[(Model, u32, u32)], puffs: u32, f: &Frame) {
        let t = &self.targets;
        let depth = wgpu::RenderPassDepthStencilAttachment {
            view: &t.depth,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
            stencil_ops: None,
        };
        let color = [Some(wgpu::RenderPassColorAttachment {
            view: &t.color,
            depth_slice: None,
            resolve_target: t.resolved.as_ref(),
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: if t.resolved.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store } },
        })];
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &color,
            depth_stencil_attachment: Some(depth),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let seen = planes(&f.camera.matrix(self.aspect()));
        // Near chunks first, so that they cover the far ones
        let here = -f.camera.eye.z;
        let list: Vec<usize> = (0..land.chunks).filter(|&k| (START + k as f32 * CHUNK_LEN) < here + VIEW && visible(&seen, k)).collect();
        pass.set_bind_group(0, &self.globals_bind, &[]);
        pass.set_pipeline(&self.pipes.model);
        self.moving(&mut pass, groups, |m| m != Model::Beam);
        self.objects(&mut pass, land, &list, f.camera.eye, false);
        pass.set_pipeline(&self.pipes.ground);
        pass.set_index_buffer(land.index.slice(..), wgpu::IndexFormat::Uint32);
        for &k in &list {
            pass.set_vertex_buffer(0, land.ground.slice(k as u64 * land.chunk_bytes..));
            pass.draw_indexed(0..land.indices, 0, 0..1);
        }
        pass.set_pipeline(&self.pipes.sky);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&self.pipes.water);
        pass.set_vertex_buffer(0, land.water.slice(..));
        pass.set_index_buffer(land.water_index.slice(..), wgpu::IndexFormat::Uint32);
        for &k in list.iter().rev().filter(|&&k| !land.water_parts[k].is_empty()) {
            pass.draw_indexed(land.water_parts[k].clone(), 0, 0..1);
        }
        pass.set_pipeline(&self.pipes.beam);
        self.moving(&mut pass, groups, |m| m == Model::Beam);
        if puffs > 0 {
            pass.set_pipeline(&self.pipes.puff);
            pass.set_vertex_buffer(0, self.puffs.slice(..));
            pass.draw(0..6, 0..puffs);
        }
    }

    /// Shows a picture in the window. False if the window was not ready.
    pub fn present(&mut self, f: &Frame, ui: UiFrame) -> bool {
        use wgpu::CurrentSurfaceTexture::*;
        let Some((s, _)) = &self.surface else { return false };
        let tex = match s.get_current_texture() {
            Success(t) | Suboptimal(t) => t,
            Outdated | Lost => {
                self.configure();
                return false;
            }
            _ => return false,
        };
        let view = tex.texture.create_view(&Default::default());
        self.draw(&view, f, Some(ui));
        self.queue.present(tex);
        true
    }

    /// Draws a picture without a window.
    pub fn capture(&mut self, f: &Frame, ui: Option<UiFrame>) -> Result<image::RgbaImage> {
        let (w, h) = self.size;
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let t = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.out_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.draw(&t.create_view(&Default::default()), f, ui);
        let row = (w * 4).next_multiple_of(256);
        let buf = buffer(&self.device, (row * h) as u64, wgpu::BufferUsages::MAP_READ);
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
            size,
        );
        self.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| drop(tx.send(r)));
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None })?;
        rx.recv()??;
        let data = buf.slice(..).get_mapped_range()?;
        let px = (0..h).flat_map(|y| data[(y * row) as usize..][..(w * 4) as usize].to_vec()).collect();
        anyhow::ensure!(FAULTS.load(std::sync::atomic::Ordering::Relaxed) == 0, "the graphics card reported errors, see the log");
        image::RgbaImage::from_raw(w, h, px).ok_or_else(|| anyhow!("wrong picture size"))
    }
}

static FAULTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Starts a pass that only draws onto a flat picture.
fn flat_pass<'a>(enc: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPass<'a> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Side planes of what a matrix shows.
fn planes(m: &Mat4) -> [Vec4; 6] {
    let r = |i| m.row(i);
    [r(3) + r(0), r(3) - r(0), r(3) + r(1), r(3) - r(1), r(2), r(3) - r(2)]
}

fn visible(planes: &[Vec4; 6], chunk: usize) -> bool {
    let z = -(START + chunk as f32 * CHUNK_LEN);
    let (low, high) = (vec3(-EDGE - 200.0, -30.0, z - CHUNK_LEN), vec3(EDGE + 200.0, 900.0, z));
    planes.iter().all(|p| {
        let n = p.truncate();
        let far = Vec3::select(n.cmpgt(Vec3::ZERO), high, low);
        n.dot(far) + p.w > 0.0
    })
}

/// Random numbers for `noise` in the shaders; far quicker than computing them for every point.
fn noise_picture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    const N: u32 = 256;
    let mut rng = Rng::new(4711);
    // Half precision, for numbers from 0 to 1
    let half = |v: f32| if v < 0.0001 { 0u16 } else { ((v.to_bits() - 0x3800_0000) >> 13) as u16 };
    let data: Vec<u16> = (0..N * N).map(|_| half(rng.f())).collect();
    let size = wgpu::Extent3d { width: N, height: N, depth_or_array_layers: 1 };
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("noise"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(N * 2), rows_per_image: None };
    queue.write_texture(t.as_image_copy(), bytemuck::cast_slice(&data), layout, size);
    t.create_view(&Default::default())
}

fn shadow_target(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, globals: &wgpu::Buffer, noise: &wgpu::TextureView, q: Quality) -> (wgpu::TextureView, u32, wgpu::BindGroup) {
    // Both maps side by side in one picture
    let size = q.values().2.min(device.limits().max_texture_dimension_2d / 2);
    let view = picture(device, (size * 2, size), DEPTH, 1);
    let around = wgpu::AddressMode::Repeat;
    let repeat = device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: around, address_mode_v: around, mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
    let compare = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&compare) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(noise) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&repeat) },
        ],
    });
    (view, size, bind)
}

fn targets(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, linear: &wgpu::Sampler, size: (u32, u32), q: Quality) -> Targets {
    let (scale, msaa, _) = q.values();
    let s = ((size.0 as f32 * scale) as u32, (size.1 as f32 * scale) as u32);
    let part = |n: u32| (s.0.div_ceil(n), s.1.div_ceil(n));
    let color = picture(device, s, HDR, msaa);
    let resolved = (msaa > 1).then(|| picture(device, s, HDR, 1));
    let glow = [4, 4, 16, 16].map(|n| picture(device, part(n), HDR, 1));
    let scene = resolved.as_ref().unwrap_or(&color);
    let px = |n: u32| (1.0 / part(n).0 as f32, 1.0 / part(n).1 as f32);
    let (near, far, half) = (px(4), px(16), px(2));
    let step = |a: &wgpu::TextureView, b: &wgpu::TextureView, c: &wgpu::TextureView, step: [f32; 2]| {
        let u = buffer(device, 32, wgpu::BufferUsages::UNIFORM);
        let view = wgpu::BindingResource::TextureView;
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: view(a) },
                wgpu::BindGroupEntry { binding: 2, resource: view(b) },
                wgpu::BindGroupEntry { binding: 3, resource: view(c) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(linear) },
            ],
        });
        (u, bind, step)
    };
    let steps = vec![
        step(scene, scene, scene, [half.0, half.1]),
        step(&glow[0], scene, scene, [near.0, 0.0]),
        step(&glow[1], scene, scene, [0.0, near.1]),
        step(&glow[0], scene, scene, [far.0, 0.0]),
        step(&glow[3], scene, scene, [0.0, far.1]),
        step(&glow[2], scene, scene, [far.0 * 1.5, 0.0]),
        step(&glow[3], scene, scene, [0.0, far.1 * 1.5]),
        step(scene, &glow[0], &glow[2], [0.0, 0.0]),
    ];
    Targets { depth: picture(device, s, DEPTH, msaa), color, resolved, glow, steps }
}

fn pipelines(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, msaa: u32) -> Pipelines {
    let m = module(device, "scene", &[include_str!("shaders/common.wgsl"), include_str!("shaders/scene.wgsl")]);
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    let make = |vs: &str, fs: &str, buffers: &[Option<wgpu::VertexBufferLayout>], cull: bool, blend: Option<wgpu::BlendState>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &m, entry_point: Some(vs), compilation_options: Default::default(), buffers },
            primitive: wgpu::PrimitiveState { cull_mode: cull.then_some(wgpu::Face::Back), ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(blend.is_none() && vs != "vs_sky"),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: msaa, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module: &m,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: HDR, blend, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let ground = [layout_of::<GroundVertex>(&GROUND, false)];
    Pipelines {
        ground: make("vs_ground", "fs_ground", &ground, true, None),
        model: make("vs_model", "fs_model", &[layout_of::<Vertex>(&MODEL, false), layout_of::<Instance>(&PLACED, true)], true, None),
        sky: make("vs_sky", "fs_sky", &[], false, None),
        water: make("vs_ground", "fs_water", &ground, false, Some(wgpu::BlendState::ALPHA_BLENDING)),
        beam: make("vs_model", "fs_beam", &[layout_of::<Vertex>(&MODEL, false), layout_of::<Instance>(&PLACED, true)], false, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
        puff: make("vs_puff", "fs_puff", &[layout_of::<Puff>(&PUFF, true)], false, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
    }
}

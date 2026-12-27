struct Lamp {
    at: vec4f,     // position, range
    color: vec4f,  // colour, cosine of half the opening
    dir: vec4f,    // direction, radius of a ring of light or 0
}
struct Globals {
    view_proj: mat4x4f,
    inverse: mat4x4f,
    light0: mat4x4f,
    light1: mat4x4f,
    eye: vec4f,        // position, time
    right: vec4f,      // direction, number of lamps
    up: vec4f,
    sun: vec4f,        // direction, power
    sun_color: vec4f,  // colour, ambient light
    sky_top: vec4f,    // colour, night
    sky_low: vec4f,    // colour, snow line
    grass0: vec4f,     // colour, steps
    grass1: vec4f,
    rock0: vec4f,      // colour, 1 for neon quarters
    rock1: vec4f,
    sand: vec4f,       // colour, 1 for lava instead of waterfalls
    snow: vec4f,
    water0: vec4f,
    water1: vec4f,
    planet: vec4f,
    storm: vec4f,      // lightning: direction, strength, shape
    air: vec4f,        // number of clouds, thin veil, dust, free
    shadow: vec4f,     // size of a shadow texel in the picture, metres per texel near and far, view distance
    lamps: array<Lamp, 12>,
}
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var noise_map: texture_2d<f32>;
@group(0) @binding(4) var noise_sampler: sampler;

fn hash(p: vec2f) -> f32 {
    var q = fract(p * vec2f(0.1031, 0.1130));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x * 7.13);
}

// 0 to 1, from a picture of random numbers
fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return textureSampleLevel(noise_map, noise_sampler, (i + u + 0.5) / 256.0, 0.0).r;
}

fn fbm(p: vec2f) -> f32 {
    return noise(p) * 0.53 + noise(p * 2.1 + 7.7) * 0.27 + noise(p * 4.3 + 3.1) * 0.13 + noise(p * 8.9 + 1.9) * 0.07;
}

// Sky without clouds; distant ground fades into this
fn sky_base(d: vec3f) -> vec3f {
    let t = pow(clamp(d.y, 0.0, 1.0), 0.55);
    var c = mix(g.sky_low.rgb, g.sky_top.rgb, t);
    let s = max(dot(d, g.sun.xyz), 0.0);
    c += g.sun_color.rgb * (pow(s, 6.0) * 0.16 + pow(s, 48.0) * 0.25) * (1.0 - g.sky_top.a * 0.7);
    return c;
}

// Light of a stroke of lightning on the land: strongest on what stands towards it. `n` of length 0
// is for haze, which has no side
fn flash(p: vec3f, n: vec3f) -> vec3f {
    if g.storm.y <= 0.0 {
        return vec3f(0.0);
    }
    let v = normalize(p.xz - g.eye.xz);
    let to = vec2f(sin(g.storm.x), -cos(g.storm.x));
    let near = 0.60 + 0.40 * smoothstep(0.55, 1.0, dot(v, to));
    let side = 0.40 + 0.60 * max(dot(n, normalize(vec3f(to.x, 0.55, to.y))), 0.0);
    return vec3f(0.62, 0.70, 1.15) * g.storm.y * near * side;
}

fn fog(color: vec3f, p: vec3f) -> vec3f {
    let v = p - g.eye.xyz;
    let far = length(v);
    let d = v / far;
    let k = far / (g.shadow.w * 0.66);
    let f = max(1.0 - exp(-pow(k, 2.0)), smoothstep(g.shadow.w * 0.80, g.shadow.w * 0.97, far));
    return mix(color, sky_base(vec3f(d.x, max(d.y, 0.0), d.z)) + flash(p, vec3f(0.0)) * 0.40, f);
}

fn shadow_at(p: vec3f, n: vec3f) -> f32 {
    var c = g.light0 * vec4f(p + n * g.shadow.y * 1.6, 1.0);
    var left = 0.0;
    if any(abs(c.xy) > vec2f(0.985)) || c.z > 1.0 {
        c = g.light1 * vec4f(p + n * g.shadow.z * 1.6, 1.0);
        left = 0.5;
        if any(abs(c.xy) > vec2f(0.985)) || c.z > 1.0 {
            return 1.0;
        }
    }
    let uv = vec2f(c.x * 0.25 + 0.25 + left, 0.5 - c.y * 0.5);
    let t = vec2f(g.shadow.x * 0.5, g.shadow.x);
    var s = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            s += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2f(f32(x), f32(y)) * t, c.z - 0.0006);
        }
    }
    return s / 9.0;
}

// Light from missiles and spot lights
fn lamp_light(p: vec3f, n: vec3f) -> vec3f {
    var sum = vec3f(0.0);
    let count = i32(g.right.w);
    for (var i = 0; i < count; i++) {
        let d = g.lamps[i].at.xyz - p;
        let far2 = dot(d, d);
        let range = g.lamps[i].at.w;
        if far2 >= range * range {
            continue;
        }
        let cone = g.lamps[i].color.w;
        let along = -dot(d, g.lamps[i].dir.xyz);
        if cone > -1.0 && (along <= 0.0 || along * along < cone * cone * far2) {
            continue;
        }
        let far = sqrt(far2);
        let l = d / max(far, 0.01);
        let fall = 1.0 - far / range;
        var k = fall * fall;
        if cone > -1.0 {
            // A clear edge, like a spot on a stage
            k = fall * smoothstep(cone, cone + (1.0 - cone) * 0.35, along / max(far, 0.01));
        }
        let ring = g.lamps[i].dir.w;
        if ring > 0.0 {
            // A wave that runs over the ground
            k = smoothstep(24.0, 0.0, abs(far - ring));
        }
        sum += g.lamps[i].color.rgb * k * smoothstep(-0.25, 0.55, dot(n, l));
    }
    return sum;
}

// Soft steps instead of a smooth falloff give the cartoon look
fn lit(base: vec3f, n: vec3f, p: vec3f, shade: f32, gloss: f32) -> vec3f {
    let l = dot(n, g.sun.xyz);
    let sh = shadow_at(p, n);
    let toon = smoothstep(-0.02, 0.22, l) * 0.62 + smoothstep(0.42, 0.72, l) * 0.38;
    let sky = mix(g.sky_low.rgb, g.sky_top.rgb, 0.45) + 0.12;
    let bounce = g.grass0.rgb * 0.35 + 0.08;
    let ambient = mix(bounce, sky, n.y * 0.5 + 0.5) * g.sun_color.a * shade;
    let v = normalize(g.eye.xyz - p);
    let h = normalize(v + g.sun.xyz);
    let sharp = pow(max(dot(n, h), 0.0), 60.0);
    let spec = smoothstep(0.25, 0.6, sharp) * gloss * sh;
    let rim = pow(1.0 - max(dot(n, v), 0.0), 3.0) * (0.05 + 0.40 * gloss);
    return base * (g.sun_color.rgb * g.sun.w * toon * sh * mix(shade, 1.0, 0.5) + ambient + lamp_light(p, n) + flash(p, n) * 3.4 * mix(0.55, 1.0, shade)) + g.sun_color.rgb * spec * 1.3 + sky * rim * shade * 0.6;
}

// ---------------------------------------------------------------- ground
struct Ground {
    @builtin(position) clip: vec4f,
    @location(0) p: vec3f,
    @location(1) n: vec3f,
    @location(2) extra: vec4f,
}

@vertex
fn vs_ground(@location(0) p: vec3f, @location(1) n: vec3f, @location(2) extra: vec4f) -> Ground {
    return Ground(g.view_proj * vec4f(p, 1.0), p, n, extra);
}

@fragment
fn fs_ground(i: Ground) -> @location(0) vec4f {
    let p = i.p;
    var facet = normalize(cross(dpdx(p), dpdy(p)));
    let smooth_n = normalize(i.n);
    if dot(facet, smooth_n) < 0.0 {
        facet = -facet;
    }
    let far = distance(p, g.eye.xyz);
    let n = normalize(mix(smooth_n, facet, 0.6 * (1.0 - smoothstep(500.0, 1100.0, far))));
    let big = noise(p.xz / 47.0);
    let small = mix(noise(p.xz / 7.0), 0.5, smoothstep(300.0, 900.0, far));

    // Rock in layers
    let layer = sin(p.y / mix(9.0, 6.5, g.grass0.a) + big * 2.4 + small * 0.5);
    let rock = mix(g.rock0.rgb, g.rock1.rgb, smoothstep(-0.25, 0.25, layer)) * (0.92 + 0.16 * small);
    var green = mix(g.grass0.rgb, g.grass1.rgb, smoothstep(0.42, 0.58, big + (small - 0.5) * 0.35));
    // Tufts and flowers near by
    green *= 0.94 + 0.12 * step(0.55, small);
    let flat_part = smoothstep(0.70, 0.78, smooth_n.y + (small - 0.5) * 0.12);
    var c = mix(rock, green, flat_part);
    let snow = smoothstep(0.0, 12.0, p.y - g.sky_low.a + (big - 0.5) * 90.0) * smoothstep(0.52, 0.62, smooth_n.y + (small - 0.5) * 0.1);
    c = mix(c, g.snow.rgb, snow);
    let beach = 1.0 - smoothstep(3.4, 4.4, p.y + (big - 0.5) * 3.0);
    c = mix(c, g.sand.rgb * (0.95 + 0.1 * small), beach);
    c = mix(c, g.water1.rgb * 0.5 + g.sand.rgb * 0.25, smoothstep(-0.5, -9.0, p.y));

    // Paved city ground with streets between the blocks
    var glow = vec3f(0.0);
    let paved = smoothstep(0.45, 0.6, i.extra.y) * smoothstep(0.85, 0.93, smooth_n.y) * smoothstep(4.0, 5.0, p.y);
    if paved > 0.0 {
        let q = abs(fract(vec2f(p.x, -p.z) / 70.0) - 0.5) * 70.0;
        let edge = 35.0 - max(q.x, q.y);
        let street = 1.0 - smoothstep(5.0, 5.6, edge);
        let line = smoothstep(5.0, 5.4, edge) * (1.0 - smoothstep(6.0, 6.4, edge));
        let tiles = 0.92 + 0.08 * step(0.5, hash(floor(p.xz / 7.0)));
        let plaza = mix(vec3f(0.50, 0.54, 0.62), g.grass0.rgb, 0.2) * tiles;
        c = mix(c, mix(plaza, vec3f(0.10, 0.12, 0.17), street), paved);
        glow = vec3f(0.15, 0.75, 1.0) * line * paved * (0.35 + 1.3 * g.sky_top.a);
        // Traffic lights moving along the streets
        let along = select(-p.z, p.x, q.y > q.x);
        let car = step(0.93, noise(vec2f(along / 6.0 + g.eye.w * 5.0, floor((p.x - p.z) / 70.0) * 3.7)));
        glow += vec3f(1.0, 0.75, 0.4) * car * paved * (1.0 - smoothstep(0.6, 1.1, abs(edge - 2.0))) * (0.6 + g.sky_top.a);
    }
    // Slow shadows of clouds
    let cloud = 1.0 - 0.32 * smoothstep(0.50, 0.62, fbm(p.xz / 620.0 + g.eye.w * 0.004)) * (1.0 - g.sky_top.a);
    return vec4f(fog(lit(c, n, p, i.extra.x * cloud, snow * 0.15) + glow, p), 1.0);
}

// ---------------------------------------------------------------- water, on the same grid
@fragment
fn fs_water(i: Ground) -> @location(0) vec4f {
    let p = i.p;
    let depth = i.extra.z * 32.0;
    let t = g.eye.w;
    let far = distance(p, g.eye.xyz);
    let fade = 1.0 - smoothstep(250.0, 1400.0, far);
    let a = noise(p.xz / 9.0 + vec2f(t * 0.5, t * 0.35));
    let b = noise(p.xz / 5.3 + vec2f(-t * 0.6, t * 0.45) + 31.0);
    let n = normalize(vec3f((a - 0.5) * 0.42 * fade, 1.0, (b - 0.5) * 0.42 * fade));
    let v = normalize(g.eye.xyz - p);
    var r = reflect(-v, n);
    r.y = abs(r.y);
    let mirror = sky_base(r);
    let fresnel = 0.05 + 0.75 * pow(1.0 - max(dot(n, v), 0.0), 4.0);
    let sh = shadow_at(p, vec3f(0.0, 1.0, 0.0));
    let light = g.sun_color.rgb * g.sun.w * 0.36 * mix(0.45, 1.0, sh) + g.sun_color.a * 0.45;
    var c = mix(g.water0.rgb, g.water1.rgb, smoothstep(0.5, 11.0, depth)) * light;
    // Bright cartoon ripples
    c += g.water0.rgb * smoothstep(0.075, 0.03, abs(a - b)) * 0.22 * fade * light;
    c = mix(c, mirror, fresnel);
    let glint = pow(max(dot(r, g.sun.xyz), 0.0), 140.0);
    c += g.sun_color.rgb * smoothstep(0.2, 0.55, glint) * 1.8 * sh;
    let edge = depth + (a - 0.5) * 1.6 + sin(t * 1.3 + depth * 2.6) * 0.35;
    let foam = 1.0 - smoothstep(0.7, 1.1, edge);
    c = mix(c, vec3f(0.95) * light, foam * 0.85);
    c += lamp_light(p, n) * 0.2 * (1.0 + 2.5 * smoothstep(0.075, 0.03, abs(a - b)));
    let alpha = max(mix(0.62, 0.97, smoothstep(0.0, 9.0, depth)), foam);
    return vec4f(fog(c, p), alpha);
}

// ---------------------------------------------------------------- models
struct Thing {
    @builtin(position) clip: vec4f,
    @location(0) p: vec3f,
    @location(1) n: vec3f,
    @location(2) color: vec3f,
    @location(3) mat: vec4f,
    @location(4) local: vec3f,
    @location(5) flash: f32,
}

@vertex
fn vs_model(
    @location(0) p: vec3f, @location(1) n: vec3f, @location(2) color: vec4f, @location(3) mat: vec4f,
    @location(4) r0: vec4f, @location(5) r1: vec4f, @location(6) r2: vec4f, @location(7) tint: vec4f,
) -> Thing {
    let q = vec4f(p, 1.0);
    let w = vec3f(dot(r0, q), dot(r1, q), dot(r2, q));
    let size = vec3f(r0.x * r0.x + r1.x * r1.x + r2.x * r2.x, r0.y * r0.y + r1.y * r1.y + r2.y * r2.y, r0.z * r0.z + r1.z * r1.z + r2.z * r2.z);
    let m = n / size;
    let wn = normalize(vec3f(dot(r0.xyz, m), dot(r1.xyz, m), dot(r2.xyz, m)));
    var o: Thing;
    o.clip = g.view_proj * vec4f(w, 1.0);
    o.p = w;
    o.n = wn;
    o.color = color.rgb * color.rgb * mix(vec3f(1.0), tint.rgb, mat.w);
    o.mat = mat;
    o.local = w - vec3f(r0.w, r1.w, r2.w);
    o.flash = tint.a;
    return o;
}

@fragment
fn fs_model(i: Thing) -> @location(0) vec4f {
    let n = normalize(i.n);
    let far = distance(i.p, g.eye.xyz);
    var base = i.color;
    var gloss = i.mat.y;
    var glow = i.color * i.mat.x * 2.6;
    if i.mat.z > 0.5 && abs(n.y) < 0.75 {
        let side = normalize(vec3f(n.z, 0.0, -n.x));
        let q = vec2f(dot(i.local, side) / 3.2 + 0.5, i.local.y / 4.2);
        let cell = floor(q);
        let f = abs(fract(q) - 0.5);
        let near = 1.0 - smoothstep(500.0, 1300.0, far);
        let pane = mix(0.45, step(f.x, 0.36) * step(f.y, 0.28), near);
        let on = step(mix(0.80, 0.42, g.sky_top.a), hash(cell + floor(n.xz * 3.0) * 17.0));
        base = mix(base, vec3f(0.09, 0.16, 0.27), pane * 0.8);
        gloss = mix(gloss * 0.3, 1.0, pane);
        glow += mix(vec3f(1.0, 0.72, 0.36), vec3f(0.35, 0.8, 1.0), step(0.6, hash(cell.yx + 5.0))) * pane * on * mix(0.35, 1.7, g.sky_top.a);
    }
    // Floodlights at the foot of the city buildings; battleships have windows too, but fly far above
    if i.mat.z > 0.5 && i.p.y - i.local.y < 80.0 {
        let o = floor((i.p.xz - i.local.xz) / 9.0);
        let k = hash(o);
        var tone = vec3f(1.0, 0.62, 0.28);
        tone = select(tone, vec3f(0.25, 0.75, 1.0), k > 0.4);
        tone = select(tone, vec3f(1.0, 0.30, 0.75), k > 0.75);
        let side = normalize(vec3f(n.z, 0.001, -n.x));
        let fan = 0.55 + 0.45 * cos(dot(i.local, side) * 0.75);
        glow += tone * (base * 0.8 + 0.06) * exp(-max(i.local.y - 1.5, 0.0) / (11.0 + 8.0 * fan)) * (0.4 + 0.6 * fan) * mix(0.35, 2.3, g.sky_top.a);
    }
    let shade = mix(0.55, 1.0, clamp(i.local.y / 6.0 + 0.4 + i.mat.y, 0.0, 1.0));
    let c = lit(base * (1.0 - i.mat.x * 0.6), n, i.p, shade, gloss) + glow;
    return vec4f(fog(mix(c, vec3f(3.0, 2.6, 2.2), i.flash), i.p), 1.0);
}

// A beam of light in the air. `flash` is its length, `color` its light
@fragment
fn fs_beam(i: Thing) -> @location(0) vec4f {
    let v = normalize(g.eye.xyz - i.p);
    let along = clamp(length(i.local) / i.flash, 0.0, 1.0);
    let soft = pow(abs(dot(normalize(i.n), v)), 1.6);
    let far = distance(i.p, g.eye.xyz);
    let haze = exp(-pow(far / (g.shadow.w * 0.5), 2.0)) * smoothstep(3.0, 40.0, far);
    return vec4f(i.color * soft * pow(1.0 - along, 1.3) * haze, 0.0);
}

// ---------------------------------------------------------------- sky
struct Full {
    @builtin(position) clip: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn vs_sky(@builtin(vertex_index) k: u32) -> Full {
    let q = vec2f(f32((k << 1u) & 2u), f32(k & 2u)) * 2.0 - 1.0;
    return Full(vec4f(q, 1.0, 1.0), q);
}

@fragment
fn fs_sky(i: Full) -> @location(0) vec4f {
    let w = g.inverse * vec4f(i.at, 1.0, 1.0);
    let d = normalize(w.xyz / w.w - g.eye.xyz);
    var c = sky_base(d);
    let night = g.sky_top.a;
    if night > 0.0 && d.y > 0.0 {
        let q = vec2f(atan2(d.x, -d.z), d.y) * 90.0;
        let s = hash(floor(q));
        let star = step(0.975, s) * smoothstep(0.35, 0.05, length(fract(q) - 0.5)) * (0.6 + 0.4 * sin(g.eye.w * 2.0 + s * 900.0));
        // Northern lights
        let band = fbm(vec2f(atan2(d.x, -d.z) * 3.0 + g.eye.w * 0.03, d.y * 1.5));
        let curtain = smoothstep(0.48, 0.70, band) * smoothstep(0.03, 0.22, d.y) * smoothstep(0.75, 0.3, d.y);
        c += (vec3f(star) * 1.6 * smoothstep(0.4, 1.0, night) * smoothstep(0.02, 0.2, d.y) + mix(vec3f(0.05, 0.9, 0.6), vec3f(0.6, 0.2, 1.0), d.y * 2.2) * curtain * 0.55 * (0.7 + 0.3 * sin(d.x * 60.0 + band * 20.0))) * night;
    }
    // A ringed planet and its moon
    let axis = normalize(vec3f(0.42, 0.34, -1.0));
    let u = normalize(cross(vec3f(0.25, 1.0, 0.0), axis));
    let v = cross(axis, u);
    if dot(d, axis) > 0.0 {
        let q = vec2f(dot(d, u), dot(d, v)) / 0.13;
        let r = length(q);
        let soft = mix(0.42, 0.95, night);
        let ring_r = length(vec2f(q.x, q.y * 3.6));
        let ring = smoothstep(1.35, 1.4, ring_r) * smoothstep(2.05, 2.0, ring_r) * (0.55 + 0.45 * step(0.5, fract(ring_r * 6.0)));
        if r < 1.0 {
            let z = sqrt(1.0 - r * r);
            let day = smoothstep(-0.25, 0.55, dot(vec3f(q, z), normalize(vec3f(-0.6, 0.5, 0.5))));
            let stripes = 0.86 + 0.14 * sin(q.y * 15.0 + sin(q.x * 4.0) * 0.8);
            c = mix(c, g.planet.rgb * stripes * day + c * (1.0 - day) * 0.8, soft * smoothstep(1.0, 0.97, r));
        }
        if r > 1.0 || q.y < 0.0 {
            c = mix(c, g.planet.rgb * 1.1, ring * soft * 0.7);
        }
        let m = length(q - vec2f(-2.9, 1.0)) / 0.24;
        c = mix(c, g.planet.rgb, soft * smoothstep(1.0, 0.9, m) * 0.8);
    }
    let sun = dot(d, g.sun.xyz);
    c += g.sun_color.rgb * smoothstep(0.9990, 0.9994, sun) * 6.0 * (1.0 - night * 0.8);
    if d.y > 0.015 {
        let q = d.xz / (d.y + 0.10) * 1.1 + vec2f(g.eye.w * 0.004, -g.eye.z * 0.00004);
        let f = fbm(q);
        let body = smoothstep(0.54, 0.60, f);
        let top = smoothstep(0.60, 0.70, fbm(q - g.sun.xz * 0.10) + 0.02);
        let white = mix(mix(vec3f(1.0), g.sun_color.rgb, 0.45) * 1.1, mix(g.sky_low.rgb, vec3f(0.8, 0.86, 0.95), 0.35), top * 0.6) * mix(1.0, 0.30, night);
        c = mix(c, white, body * smoothstep(0.015, 0.16, d.y) * mix(0.85, 0.35, night));
    }
    return vec4f(c, 1.0);
}

// ---------------------------------------------------------------- sparks, smoke, flashes
struct Puff {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) @interpolate(flat) kind: vec2f,
}

@vertex
fn vs_puff(@builtin(vertex_index) k: u32, @location(0) at: vec4f, @location(1) color: vec4f, @location(2) kind: vec4f) -> Puff {
    var q = array(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0));
    let c = q[k];
    let s = sin(kind.y);
    let o = cos(kind.y);
    let r = vec2f(c.x * o - c.y * s, c.x * s + c.y * o) * at.w;
    let p = at.xyz + g.right.xyz * r.x + g.up.xyz * r.y;
    // Smoke right in front of the camera must not hide everything
    let near = smoothstep(at.w * 0.8, at.w * 2.5 + 4.0, distance(at.xyz, g.eye.xyz));
    return Puff(g.view_proj * vec4f(p, 1.0), c, vec4f(color.rgb, color.a * near), kind.xz);
}

// Light adds up, smoke covers: colour times alpha, and alpha apart
@fragment
fn fs_puff(i: Puff) -> @location(0) vec4f {
    let r = length(i.uv);
    if r > 1.0 {
        discard;
    }
    if i.kind.x < 0.5 {
        let a = pow(1.0 - r, 2.0) * i.color.a;
        return vec4f(i.color.rgb * a, 0.0);
    }
    if i.kind.x < 1.5 {
        let edge = noise(i.uv * 2.6 + i.kind.y * 50.0) * 0.45;
        let a = smoothstep(0.0, 0.10, 1.0 - r - edge) * i.color.a;
        let light = 0.72 + 0.42 * smoothstep(0.0, 0.3, i.uv.y + i.uv.x * 0.4 + edge - 0.2);
        return vec4f(i.color.rgb * light * a, a);
    }
    let a = smoothstep(0.72, 0.92, r) * smoothstep(1.0, 0.95, r) * i.color.a;
    return vec4f(i.color.rgb * a, 0.0);
}

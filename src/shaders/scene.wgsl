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

// Bent streets, see `grid` in map.rs
fn grid(q: vec2f) -> vec2f {
    return vec2f(q.x + 24.0 * sin(q.y / 190.0) + 10.0 * sin(q.y / 83.0 + 1.0), q.y + 22.0 * sin(q.x / 170.0));
}

// Colour of a quarter: blue, green, yellow or red; `quarter` in map.rs and `NEON` in level.rs
fn neon(q: vec2f) -> vec3f {
    let c = floor(q / 350.0);
    let k = c.x + 2.0 * c.y;
    let i = k - 4.0 * floor(k / 4.0);
    if i < 0.5 {
        return vec3f(0.05, 0.32, 1.0);
    } else if i < 1.5 {
        return vec3f(0.04, 1.0, 0.18);
    } else if i < 2.5 {
        return vec3f(1.0, 0.66, 0.03);
    }
    return vec3f(1.0, 0.05, 0.07);
}

struct Lava {
    light: vec3f,
    burnt: f32,
    // Slope of the raised banks along the route
    lean: f32,
}

// A stream of lava. `off` is about how far along the route its middle is away
fn lava(p: vec3f, off: f32) -> Lava {
    let s = -p.z;
    // Falls stand on rows of ten metres: even ones on the left wall, odd ones on the right
    let row = round((s - off) / 10.0);
    let side = select(-1.0, 1.0, abs(row - 2.0 * floor(row / 2.0)) > 0.5);
    let own = row * 10.0;
    let down = p.y + p.x * side;
    let t = g.eye.w;
    // Winds down the wall; `Fall::wind` in map.rs
    let mid = sin(down / 23.0 + own * 0.7) * 7.0 + sin(down / 9.7 + own * 1.3) * 2.2;
    // Parts around an island of rock and joins again
    let island = 58.0 + 26.0 * hash(vec2f(row, 5.0));
    let split = smoothstep(26.0, 9.0, abs(p.y - island));
    let a = s - own - mid;
    let d = select(a + 9.5 * split, a - 9.5 * split, a > 0.0);
    // Wide in the valley, a point at the spring
    let valley = 1.0 - smoothstep(8.0, 45.0, p.y);
    let wide = mix(7.0, 12.0, valley) * (1.0 - 0.38 * split) * smoothstep(126.0, 104.0, p.y);
    let bank = 1.0 - abs(d) / max(2.0 * wide, 0.01) + (noise(vec2f(s / 3.6, down / 6.0)) - 0.5) * 0.26;

    var o: Lava;
    o.burnt = smoothstep(0.02, 0.30, bank);
    o.lean = sign(d) * -1.1 * smoothstep(0.05, 0.28, bank) * (1.0 - smoothstep(0.40, 0.47, bank));
    let melt = smoothstep(0.45, 0.49, bank);
    let middle = smoothstep(0.48, 0.95, bank);
    // Moves down the wall fast and through the valley slowly
    let flow = p.y / 13.0 + p.x * side / 7.0 + t * 0.8;
    let warp = noise(vec2f(s / 6.0, flow * 0.6 + t * 0.15));
    let streak = noise(vec2f(s / 2.8 + warp * 1.8, flow * 0.6 + middle * 0.4));
    // From time to time a hotter wave comes down
    let wave = smoothstep(0.72, 1.0, sin(flow * 0.55 + own));
    let heat = clamp(0.26 + 0.50 * middle + (streak - 0.5) * 0.9 + 0.25 * wave, 0.0, 1.0);
    var tone = mix(vec3f(0.70, 0.06, 0.01), vec3f(1.5, 0.27, 0.03), smoothstep(0.26, 0.36, heat));
    tone = mix(tone, vec3f(2.1, 0.80, 0.11), smoothstep(0.55, 0.64, heat));
    tone = mix(tone, vec3f(2.6, 1.75, 0.55), smoothstep(0.86, 0.94, heat));
    // Crust: dark plates that drift along, with glowing cracks between them. Little on the wall,
    // much in the valley and at the banks
    let q = vec2f(s / 4.6 + warp * 0.8, flow * 1.15);
    let crack = min(abs(noise(q) - 0.5), abs(noise(q * 1.3 + 31.0) - 0.5));
    let cover = mix(0.24, 0.72, valley) + 0.30 * (1.0 - middle) - 0.25 * wave;
    let plate = smoothstep(0.035, 0.075, crack) * smoothstep(-0.06, 0.06, cover - noise(q * 0.55 + 9.0));
    tone = mix(tone, vec3f(0.10, 0.018, 0.012) + vec3f(0.5, 0.07, 0.01) * smoothstep(0.13, 0.05, crack), plate);
    let rim = smoothstep(0.30, 0.46, bank) * (1.0 - melt);
    o.light = tone * melt + vec3f(0.45, 0.07, 0.01) * rim;
    return o;
}

struct Stream {
    color: vec3f,
    // How much of it covers the ground, and how wet the ground beside it is
    cover: f32,
    wet: f32,
    foam: f32,
}

// A waterfall: rapids on the slope above, then a free fall from a cliff, see `waterfall` in map.rs.
// `begin` goes from 0 to 1 where the water springs
fn stream(p: vec3f, off: f32, begin: f32, far: f32) -> Stream {
    let s = -p.z;
    let own = round((s - off) / 10.0) * 10.0;
    let t = g.eye.w;
    let d = s - own - sin(max(p.y, 125.0) / 31.0 + own * 0.7) * 5.0;
    let free = 1.0 - smoothstep(112.0, 135.0, p.y);
    // Spreads on the way down
    let half_wide = (mix(7.5, 12.0, free) + 5.0 * free * (1.0 - p.y / 125.0)) * begin;
    let rough = (noise(vec2f(s / 2.4, p.y / 24.0 + t * 1.3)) - 0.5) * mix(0.5, 0.75, free);
    let bank = 1.0 - abs(d) / max(half_wide, 0.01) + rough;
    // Threads of water, thick and fine; the fine ones would flicker far away
    let fall = p.y / 24.0 + t * 3.0;
    let fine = mix(noise(vec2f(s / 0.42 + 7.0, fall * 1.6)), 0.5, smoothstep(140.0, 420.0, far));
    let threads = noise(vec2f(s / 1.25, fall)) * 0.6 + fine * 0.4;
    let gusts = noise(vec2f(s / 5.0 + own, p.y / 34.0 + t * 1.7));
    // Rock shows between the strands
    let gap = smoothstep(0.40, 0.28, noise(vec2f(s / 3.3 + own * 0.37, p.y / 75.0 + t * 0.12))) * smoothstep(0.0, 25.0, p.y) * free;
    // White steps where the slope breaks the water
    let steps = smoothstep(0.35, 0.60, noise(vec2f(s / 6.0 + 3.0, p.y / 6.5 + 0.6 * sin(s / 3.0) + t * 0.5)));
    var o: Stream;
    o.cover = smoothstep(0.02, 0.22, bank) * (1.0 - 0.9 * gap);
    o.wet = smoothstep(-0.9, 0.0, bank);
    let white = mix(0.35 + 0.65 * steps, 1.0, free) * smoothstep(0.18, 0.62, threads * 0.65 + gusts * 0.35);
    // All white where it strikes the pool
    o.foam = max(white, smoothstep(26.0, 4.0, p.y));
    let deep = mix(g.water0.rgb, g.water1.rgb, 0.35) * 0.75 + 0.10;
    o.color = mix(deep, mix(vec3f(0.93, 0.97, 1.0), g.water0.rgb * 0.5 + 0.5, 0.45 * g.sky_top.a), o.foam);
    return o;
}

struct Wall {
    // Light and dark of the rock
    tone: f32,
    // What lies on the ledges, and how much
    cover: vec4f,
    // Added to the normal
    lean: vec3f,
}

// Ledges, blocks and cracks of a steep wall. All of it fades away with the distance
fn wall(p: vec3f, n: vec3f, big: f32, small: f32, far: f32, green: vec3f) -> Wall {
    let near = 1.0 - smoothstep(250.0, 800.0, far);
    // Along the wall, whichever way it runs
    let across = abs(n.x) > abs(n.z);
    let u = select(p.x, p.z, across);
    let tangent = select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 0.0, 1.0), across);
    // Broad ribs from top to bottom
    let r0 = noise(vec2f(u / 15.0, p.y / 70.0));
    // Layers of uneven height that rise and fall; only some have a ledge, and only in places
    let raw = (p.y + (big - 0.5) * 30.0 + (small - 0.5) * 3.0 + r0 * 7.0) / 13.0;
    let v = raw + 0.30 * sin(raw * 2.3);
    let row = floor(v);
    let t = v - row;
    let k = hash(vec2f(row, 4.0));
    let ledge = smoothstep(0.40, 0.66, noise(vec2f(u / 38.0, row * 3.7)) + (k - 0.5) * 0.35);
    // Broken blocks of very different width with crooked, unfinished cracks; seen close up only
    var tone = 0.5;
    var crack = 0.0;
    var rib = 0.0;
    let close = 1.0 - smoothstep(180.0, 380.0, far);
    if close > 0.01 {
        let wide = 16.0 + 30.0 * k;
        let crooked = (noise(vec2f(u / 5.0, p.y / 4.0)) - 0.5) * 3.4;
        let q = (u + crooked + t * 5.0 * (k - 0.5)) / wide + k * 9.0;
        let block = floor(q);
        tone = mix(0.5, hash(vec2f(block, row)), close);
        let gap = min(fract(q), 1.0 - fract(q)) * wide;
        let which = hash(vec2f(block + step(0.5, fract(q)), row + 0.5));
        let line = max(0.25 + 0.55 * which, far * 0.0020) * smoothstep(0.0, 0.5, abs(t - which));
        crack = (1.0 - smoothstep(line * 0.3, line + 0.05, gap)) * step(0.45, which) * close;
        rib = (r0 - noise(vec2f((u + 3.0) / 15.0, p.y / 70.0))) * close;
    }

    var o: Wall;
    // Dark below a ledge, a bright edge on top of it
    let deep = 0.10 + 0.18 * k;
    let under = (1.0 - smoothstep(0.0, deep, t)) * ledge;
    let edge = smoothstep(0.80, 0.94, t) * ledge;
    o.tone = mix(1.0, (0.90 + 0.18 * tone) * (0.80 + 0.40 * r0) * (1.0 - 0.45 * under) * (1.0 - 0.45 * crack) * (1.0 + 0.10 * edge), near);
    o.lean = (vec3f(0.0, 1.0 * edge - 0.6 * under, 0.0) + tangent * ((tone - 0.5) * 0.40 + rib * 3.2)) * near;
    // Grass, sand or snow
    let night = g.sky_top.a > 0.5;
    let desert = g.grass0.a > 0.0;
    var on_top = green;
    if desert {
        on_top = g.sand.rgb * 0.85;
    } else if night {
        on_top = g.snow.rgb;
    }
    var much = 0.0;
    if edge > 0.02 {
        much = smoothstep(0.45, 0.62, noise(vec2f(u / 21.0, row * 1.9 + 7.0)));
    }
    o.cover = vec4f(on_top, edge * much * near * select(1.0, 0.55, desert));
    return o;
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
    // Meadows with flowers, seen close up only
    if far < 280.0 && g.grass0.a == 0.0 && g.sky_top.a < 0.5 && smooth_n.y > 0.75 && i.extra.y < 0.3 {
        let meadow = smoothstep(0.58, 0.72, noise(p.xz / 34.0 + 40.0));
        let q = p.xz / 1.7;
        let cell = floor(q);
        let k = hash(cell);
        let r = length(fract(q) - 0.3 - 0.4 * vec2f(k, fract(k * 7.0)));
        let kind = fract(k * 13.0);
        var bloom = vec3f(0.95, 0.90, 0.80);
        bloom = select(bloom, vec3f(0.95, 0.62, 0.08), kind > 0.35);
        bloom = select(bloom, vec3f(0.80, 0.16, 0.28), kind > 0.65);
        bloom = select(bloom, vec3f(0.42, 0.30, 0.85), kind > 0.85);
        green = mix(green, bloom, step(r, 0.13 + 0.10 * fract(k * 3.0)) * step(0.70, fract(k * 5.0)) * meadow * 0.75 * (1.0 - smoothstep(110.0, 280.0, far)));
    }
    let flat_part = smoothstep(0.70, 0.78, smooth_n.y + (small - 0.5) * 0.12);
    var stone = rock;
    var chisel = vec3f(0.0);
    let steep = (1.0 - flat_part) * (1.0 - smoothstep(450.0, 800.0, far));
    if steep > 0.01 {
        let w = wall(p, smooth_n, big, small, far, green);
        stone = mix(rock * mix(1.0, w.tone, steep), w.cover.rgb, w.cover.a * steep);
        chisel = w.lean * steep;
    }
    var c = mix(stone, green, flat_part);
    let snow = smoothstep(0.0, 12.0, p.y - g.sky_low.a + (big - 0.5) * 90.0) * smoothstep(0.52, 0.62, smooth_n.y + (small - 0.5) * 0.1);
    c = mix(c, g.snow.rgb, snow);
    let beach = 1.0 - smoothstep(3.4, 4.4, p.y + (big - 0.5) * 3.0);
    c = mix(c, g.sand.rgb * (0.95 + 0.1 * small), beach);
    c = mix(c, g.water1.rgb * 0.5 + g.sand.rgb * 0.25, smoothstep(-0.5, -9.0, p.y));

    // Paved city ground with streets between the blocks
    var glow = vec3f(0.0);
    let paved = smoothstep(0.45, 0.6, i.extra.y) * smoothstep(0.85, 0.93, smooth_n.y) * smoothstep(4.0, 5.0, p.y);
    if paved > 0.0 {
        let k = grid(vec2f(p.x, -p.z)) / 70.0;
        let cell = floor(k);
        let line = floor(k + 0.5);
        let d = abs(k - line) * 70.0;
        // Avenues, streets and lanes; where a street is missing, blocks are joined
        let size = vec2f(hash(vec2f(line.x, 3.7)), hash(vec2f(line.y, 8.3)));
        let half_wide = 2.6 + 1.6 * step(vec2f(0.4), size) + 3.4 * step(vec2f(0.8), size);
        let there = vec2f(hash(vec2f(line.x + 0.3, cell.y)), hash(vec2f(cell.x, line.y + 0.6)));
        let gap = select(vec2f(50.0), d - half_wide, (there > vec2f(0.3)) | (size > vec2f(0.8)));
        let edge = min(gap.x, gap.y);
        let street = 1.0 - smoothstep(0.0, 0.6, edge);
        let kerb = smoothstep(0.0, 0.4, edge) * (1.0 - smoothstep(0.9, 1.3, edge));
        // Every block has its own pavement; some are parks, see `park` in map.rs
        let own = hash(cell + 0.5);
        let tone = fract(own * 23.0);
        var plaza = mix(vec3f(0.20, 0.23, 0.29), vec3f(0.34, 0.31, 0.28), step(0.4, tone));
        plaza = mix(plaza, vec3f(0.27, 0.33, 0.33), step(0.75, tone));
        plaza *= 0.95 + 0.1 * small;
        let to_mid = length(k - cell - 0.5) * 70.0;
        if own < 0.16 {
            let path = 1.0 - smoothstep(1.3, 1.9, min(abs(to_mid - 15.0), abs((k.x - cell.x) - (k.y - cell.y)) * 49.0));
            plaza = mix(green, plaza * 1.2, path);
        } else if own > 0.86 {
            // Rings around a round place
            plaza *= 1.0 + 0.35 * step(0.5, fract(to_mid / 9.0)) * step(to_mid, 27.0);
        }
        c = mix(c, mix(plaza, vec3f(0.07, 0.08, 0.11), street), paved);
        let shine = select(vec3f(0.15, 0.75, 1.0), neon(k * 70.0), g.rock0.a > 0.5);
        glow = shine * (kerb * step(0.35, max(size.x, size.y)) + g.rock0.a * 0.10 * (1.0 - street)) * paved * (0.22 + 1.4 * g.sky_top.a);
        // Traffic lights moving along the streets
        let up = gap.x < gap.y;
        let along = select(k.x, k.y, up) * 70.0;
        let lane = select(line.y + 0.5, line.x, up);
        let car = step(0.93, noise(vec2f(along / 6.0 + g.eye.w * 5.0, lane * 3.7)));
        glow += vec3f(1.0, 0.75, 0.4) * car * paved * street * (1.0 - smoothstep(0.6, 1.1, abs(edge + 1.6))) * (0.6 + g.sky_top.a);
    }
    var bumpy = normalize(n + chisel);
    if i.extra.w > 0.02 && i.extra.y > 0.1 && p.y > -3.0 {
        let off = (i.extra.w - 0.5) * 136.0;
        if g.sand.a > 0.5 {
            let l = lava(p, off);
            c = mix(c, vec3f(0.05, 0.036, 0.036) * (0.7 + 0.6 * small), l.burnt);
            glow += l.light;
            bumpy = normalize(bumpy + vec3f(0.0, 0.0, l.lean));
        } else {
            let w = stream(p, off, smoothstep(0.10, 0.19, i.extra.y), far);
            c = mix(c * mix(1.0, 0.55, w.wet), w.color, w.cover);
            // Water in the shade of the walls still catches the sky
            glow += w.color * w.cover * mix(g.sky_low.rgb, vec3f(0.7), 0.55) * mix(0.42, 0.62, w.foam);
            bumpy = normalize(mix(bumpy, smooth_n, w.cover * 0.8));
        }
    }
    // Slow shadows of clouds
    let cloud = 1.0 - 0.32 * smoothstep(0.50, 0.62, fbm(p.xz / 620.0 + g.eye.w * 0.004)) * (1.0 - g.sky_top.a);
    return vec4f(fog(lit(c, bumpy, p, i.extra.x * cloud, snow * 0.15) + glow, p), 1.0);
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
    // Boiling water below a waterfall, with rings that run outwards
    if i.extra.w > 0.02 {
        let near = i.extra.w + (a - 0.5) * 0.30 + (b - 0.5) * 0.22;
        let rings = smoothstep(0.72, 0.95, sin(i.extra.w * 34.0 + t * 5.0 + a * 4.0)) * smoothstep(0.12, 0.5, i.extra.w) * 0.5;
        c = mix(c, vec3f(0.95) * (light + 0.12), max(smoothstep(0.52, 0.72, near), rings) * 0.9);
    }
    // Waves roll in from deeper water and break up on the way
    let roll = fract(depth * 0.30 + t * 0.10 + (b - 0.5) * 0.5);
    let wave = smoothstep(0.86, 0.94, roll) * smoothstep(1.0, 0.97, roll) * smoothstep(5.0, 1.0, depth) * smoothstep(0.38, 0.55, a) * fade;
    c = mix(c, vec3f(0.95) * light, max(foam * 0.85, wave * 0.6));
    c += flash(p, n) * (g.water0.rgb * 0.7 + 0.15);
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
    // Style of a building, the same all over it: size of a window with its frame and half share of
    // the glass; colour of the wall and every how many floors one has no windows; share of warm light
    @location(6) @interpolate(flat) pane: vec4f,
    @location(7) @interpolate(flat) wall: vec4f,
    @location(8) @interpolate(flat) warm: f32,
}

fn style(o: ptr<function, Thing>, own: f32) {
    let k = fract(own * 13.0);
    if k > 0.8 {
        (*o).pane = vec4f(5.6, 5.6, 0.44, 0.38); // large panes
    } else if k > 0.55 {
        (*o).pane = vec4f(2.7, 9.0, 0.24, 0.43); // tall slits
    } else if k > 0.3 {
        (*o).pane = vec4f(9.0, 4.4, 0.49, 0.24); // long bands
    }
    // Walls of steel, sandstone, dark glass or copper green
    let tone = fract(own * 37.0);
    var wall = vec3f(1.0);
    wall = select(wall, vec3f(1.05, 0.86, 0.68), tone > 0.3);
    wall = select(wall, vec3f(0.42, 0.48, 0.62), tone > 0.55);
    wall = select(wall, vec3f(0.66, 0.92, 0.88), tone > 0.8);
    (*o).wall = vec4f(wall, 6.0 + floor(fract(own * 71.0) * 9.0));
    (*o).warm = 0.15 + 0.8 * fract(own * 91.0);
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
    o.pane = vec4f(3.2, 4.2, 0.36, 0.28);
    o.wall = vec4f(1.0, 1.0, 1.0, 1000.0);
    o.warm = 0.6;
    // Not for battleships: their place changes
    if mat.z > 0.5 && r1.w < 80.0 {
        style(&o, hash(floor(vec2f(r0.w, r2.w) * 0.37)));
    }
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
        base *= i.wall.rgb;
        let q = vec2f(dot(i.local, side) / i.pane.x + 0.5, i.local.y / i.pane.y);
        let cell = floor(q);
        let f = abs(fract(q) - 0.5);
        let near = 1.0 - smoothstep(500.0, 1300.0, far);
        let pane = mix(0.45, step(f.x, i.pane.z) * step(f.y, i.pane.w), near) * (1.0 - step(i.wall.w - 1.0, cell.y % i.wall.w));
        let on = step(mix(0.80, 0.42, g.sky_top.a), hash(cell + floor(n.xz * 3.0) * 17.0));
        base = mix(base, vec3f(0.09, 0.16, 0.27), pane * 0.8);
        gloss = mix(gloss * 0.3, 1.0, pane);
        glow += mix(vec3f(1.0, 0.72, 0.36), vec3f(0.35, 0.8, 1.0), step(i.warm, hash(cell.yx + 5.0))) * pane * on * mix(0.35, 1.7, g.sky_top.a);
    }
    // Floodlights at the foot of the city buildings; battleships have windows too, but fly far above
    if i.mat.z > 0.5 && i.p.y - i.local.y < 80.0 {
        let o = floor((i.p.xz - i.local.xz) / 9.0);
        let k = hash(o);
        var tone = vec3f(1.0, 0.62, 0.28);
        tone = select(tone, vec3f(0.25, 0.75, 1.0), k > 0.4);
        tone = select(tone, vec3f(1.0, 0.30, 0.75), k > 0.75);
        if g.rock0.a > 0.5 {
            let at = i.p.xz - i.local.xz;
            tone = neon(grid(vec2f(at.x, -at.y)));
        }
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

// A bolt behind the mountains and the light around it; `flash` lights the land
fn lightning(side: f32, high: f32) -> vec3f {
    let k = g.storm.z;
    let glow = exp(-side * side * 5.0) * exp(-max(high, 0.0) * 4.5) * g.storm.y;
    let path = (noise(vec2f(high * 11.0, k)) - 0.5) * 0.17 + (noise(vec2f(high * 46.0, k + 9.0)) - 0.5) * 0.035;
    let limb = path + max(0.24 - high, 0.0) * (0.55 + 0.5 * noise(vec2f(high * 30.0, k + 21.0))) * select(-1.0, 1.0, fract(k) > 0.5);
    let bolt = smoothstep(0.0040, 0.0010, abs(side - path)) * smoothstep(0.50, 0.40, high)
        + smoothstep(0.0026, 0.0006, abs(side - limb)) * step(high, 0.24) * 0.7;
    return vec3f(0.42, 0.46, 1.0) * glow * 0.75 + vec3f(3.2, 3.4, 4.6) * bolt * g.storm.y;
}

// One simple cloud: a few round heaps side by side on a flat bottom. `p` is measured from the middle
// of the bottom, in half widths. Gives how deep inside it is, and the light on it
fn heap(p: vec2f, k: f32, light: vec2f) -> vec2f {
    var deep = -1.0;
    var shine = 0.0;
    var all = 0.0001;
    for (var i = 0; i < 5; i++) {
        let x = (f32(i) - 2.0) * 0.36 + (fract(k * (13.0 + f32(i) * 7.0)) - 0.5) * 0.14;
        let r = (0.40 + 0.16 * fract(k * (31.0 + f32(i) * 11.0))) * (1.0 - 0.62 * x * x);
        let o = (p - vec2f(x, r * 0.45)) / r;
        let d = (1.0 - length(o)) * r;
        let w = exp(d * 16.0);
        deep = max(deep, d);
        shine += dot(o, light) * w;
        all += w;
    }
    return vec2f(min(deep, p.y * 0.30 + 0.03), shine / all);
}

fn clouds(under: vec3f, d: vec3f, night: f32) -> vec3f {
    var c = under;
    let side = atan2(d.x, -d.z);
    let near_sun = max(dot(d, g.sun.xyz), 0.0);
    // Thin veil high above, drawn out by the wind
    let v = d.xz / (d.y + 0.22);
    let w = vec2f(v.x * 0.9 + v.y * 0.35, v.y * 0.9 - v.x * 0.35);
    let veil = fbm(vec2f(w.x * 0.8 + noise(w * 1.3) * 0.7, w.y * 3.6) + g.eye.w * 0.006);
    c = mix(c, mix(g.sky_low.rgb, g.sun_color.rgb, 0.5) * 1.05, smoothstep(0.46, 0.78, veil) * smoothstep(0.04, 0.22, d.y) * 0.6 * g.air.y);
    // Two rows of single clouds, the far one small and pale
    let light = normalize(vec2f(g.sun.x * 0.7, g.sun.y + 0.3));
    let warm = mix(vec3f(1.0), g.sun_color.rgb, 0.5) * mix(vec3f(1.45), vec3f(0.20, 0.20, 0.36), night);
    let cool = mix(mix(g.sky_top.rgb, g.sky_low.rgb, 0.7), vec3f(0.75), 0.35) * mix(vec3f(1.15), vec3f(0.17, 0.17, 0.30), night);
    // On a flat picture far ahead, so that their bottoms stay level
    let ahead = max(-d.z, 0.05);
    let flat_sky = d.xy / ahead;
    for (var i = 0; i < 2; i++) {
        let row = f32(i);
        let cell = mix(0.30, 0.50, row);
        let u = flat_sky.x / cell + row * 7.3 + 20.0 - g.eye.z * mix(0.00004, 0.00008, row);
        let k = hash(vec2f(floor(u), 3.0 + row));
        if k > g.air.x {
            continue;
        }
        let own = fract(k * 57.0);
        let half_wide = cell * mix(0.22, 0.38, own);
        let at = vec2f((fract(u) - 0.5) * cell, flat_sky.y - mix(0.10, 0.21, row) - 0.09 * fract(k * 91.0) * (1.0 + row)) / half_wide;
        if abs(at.x) > 1.2 || at.y < -0.2 || at.y > 1.1 {
            continue;
        }
        // Slightly uneven rim
        let h = heap(at + (vec2f(noise(at * 3.1 + k * 99.0), noise(at * 3.1 + k * 55.0)) - 0.5) * 0.14, own, light);
        let body = smoothstep(0.0, 0.07, h.x);
        var tone = mix(cool, warm, smoothstep(-0.35, 0.65, h.y) * smoothstep(-0.05, 0.42, at.y));
        tone += g.sun_color.rgb * pow(near_sun, 10.0) * (1.0 - smoothstep(0.0, 0.2, h.x)) * 0.5 * (1.0 - night);
        if g.storm.y > 0.0 {
            let off = side - g.storm.x;
            tone += vec3f(0.30, 0.33, 0.75) * exp(-off * off * 9.0) * g.storm.y * 0.16;
        }
        tone = mix(tone, sky_base(d), mix(0.40, 0.12, row));
        c = mix(c, tone, body * 0.94 * smoothstep(0.1, 0.3, -d.z));
    }
    // Dust hangs in bands over the desert
    if g.air.z > 0.0 {
        let band = noise(vec2f(side * 2.2 + g.eye.w * 0.01, d.y * 16.0)) * 0.6 + noise(vec2f(side * 5.0, d.y * 38.0)) * 0.4;
        c = mix(c, g.sky_low.rgb * vec3f(1.06, 0.90, 0.72), g.air.z * exp(-d.y * 6.5) * (0.35 + 0.65 * band) * 0.8);
    }
    return c;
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
    if d.y > 0.0 {
        c = clouds(c, d, night);
    }
    if g.storm.y > 0.0 {
        c += lightning(atan2(d.x, -d.z) - g.storm.x, d.y);
    }
    return vec4f(c, 1.0);
}

// ---------------------------------------------------------------- sparks, smoke, flashes
struct Puff {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) @interpolate(flat) kind: vec2f,
    // Height above the middle, however the puff is turned
    @location(3) up: f32,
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
    return Puff(g.view_proj * vec4f(p, 1.0), c, vec4f(color.rgb, color.a * near), kind.xz, r.y / at.w);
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
        // Round heaps, softer to the rim; two sizes turned against each other
        let q = i.uv + i.kind.y * 50.0;
        let lumps = noise(vec2f(q.x * 0.8 + q.y * 0.6, q.y * 0.8 - q.x * 0.6) * 2.3) * 0.65 + noise(vec2f(q.x * 0.5 - q.y * 0.87, q.y * 0.5 + q.x * 0.87) * 5.1) * 0.35;
        let deep = 1.0 - r - lumps * 0.42;
        let a = smoothstep(0.0, 0.34, deep) * i.color.a;
        // Hot things are brightest inside, smoke is lit from above
        let hot = smoothstep(0.8, 1.6, i.color.r);
        let light = mix(0.70 + 0.45 * smoothstep(-0.5, 0.7, i.up + (lumps - 0.5) * 1.2), 0.55 + 1.5 * smoothstep(0.0, 0.6, deep), hot);
        return vec4f(i.color.rgb * light * a, a);
    }
    let a = smoothstep(0.72, 0.92, r) * smoothstep(1.0, 0.95, r) * i.color.a;
    return vec4f(i.color.rgb * a, 0.0);
}

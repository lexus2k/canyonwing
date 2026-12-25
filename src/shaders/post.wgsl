struct Post {
    step: vec4f,    // blur step in texture units, boost, damage
    view: vec4f,    // aspect, fade to white, time
}
@group(0) @binding(0) var<uniform> u: Post;
@group(0) @binding(1) var a: texture_2d<f32>;
@group(0) @binding(2) var b: texture_2d<f32>;
@group(0) @binding(3) var c: texture_2d<f32>;
@group(0) @binding(4) var s: sampler;

struct Full {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs(@builtin(vertex_index) k: u32) -> Full {
    let q = vec2f(f32((k << 1u) & 2u), f32(k & 2u));
    return Full(vec4f(q * 2.0 - 1.0, 0.0, 1.0), vec2f(q.x, 1.0 - q.y));
}

@fragment
fn fs_bright(i: Full) -> @location(0) vec4f {
    var sum = vec3f(0.0);
    for (var k = 0; k < 4; k++) {
        let o = vec2f(f32(k & 1) - 0.5, f32(k >> 1u) - 0.5) * u.step.xy;
        let v = min(textureSampleLevel(a, s, i.uv + o, 0.0).rgb, vec3f(8.0));
        let m = max(v.r, max(v.g, v.b));
        sum += v * smoothstep(1.25, 2.4, m);
    }
    return vec4f(sum / 4.0, 1.0);
}

@fragment
fn fs_blur(i: Full) -> @location(0) vec4f {
    var w = array(0.227, 0.194, 0.121, 0.054, 0.016);
    var sum = textureSampleLevel(a, s, i.uv, 0.0).rgb * w[0];
    for (var k = 1; k < 5; k++) {
        let o = u.step.xy * f32(k);
        sum += (textureSampleLevel(a, s, i.uv + o, 0.0).rgb + textureSampleLevel(a, s, i.uv - o, 0.0).rgb) * w[k];
    }
    return vec4f(sum, 1.0);
}

// Brightness of the whole picture before the brightest parts are bent
const EXPOSURE: f32 = 0.69;

// Keeps colours pure and only bends the brightest part
fn tone(v: vec3f) -> vec3f {
    let x = max(v, vec3f(0.0));
    let peak = max(x.r, max(x.g, x.b));
    let start = 0.72;
    if peak < start {
        return x;
    }
    let d = 1.0 - start;
    let to = 1.0 - d * d / (peak + d - start);
    let c = x * (to / peak);
    return mix(vec3f(to), c, 1.0 / (0.12 * (peak - to) + 1.0));
}

@fragment
fn fs_final(i: Full) -> @location(0) vec4f {
    let m = i.uv - 0.5;
    let out = dot(m, m);
    var v = textureSampleLevel(a, s, i.uv, 0.0).rgb;
    if u.step.z > 0.01 {
        // Speed: the rim of the picture is drawn outwards
        for (var k = 1; k < 7; k++) {
            v += textureSampleLevel(a, s, i.uv - m * out * f32(k) * 0.028 * u.step.z, 0.0).rgb;
        }
        v /= 7.0;
    }
    v += textureSampleLevel(b, s, i.uv, 0.0).rgb * 0.55 + textureSampleLevel(c, s, i.uv, 0.0).rgb * 0.5;
    v = tone(v * EXPOSURE);
    v *= 1.0 - out * 0.42;
    v = mix(v, vec3f(0.9, 0.05, 0.02), clamp(u.step.w * out * 2.4, 0.0, 0.75));
    v = mix(v, vec3f(1.0), u.view.y);
    return vec4f(v, 1.0);
}

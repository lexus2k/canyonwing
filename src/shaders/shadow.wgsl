@group(0) @binding(0) var<uniform> light: mat4x4f;

@vertex
fn vs_ground(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return light * vec4f(p, 1.0);
}

@vertex
fn vs_model(@location(0) p: vec3f, @location(4) r0: vec4f, @location(5) r1: vec4f, @location(6) r2: vec4f) -> @builtin(position) vec4f {
    let q = vec4f(p, 1.0);
    return light * vec4f(dot(r0, q), dot(r1, q), dot(r2, q), 1.0);
}

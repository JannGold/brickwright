struct Scene {
    view_projection: mat4x4f,
    daylight: f32,
    screen: vec2f,
}
@group(0) @binding(0) var<uniform> scene: Scene;

struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) color: vec4f,
    // Where this is on the shape, before it's moved or stretched.
    @location(2) spot: vec3f,
    @location(3) face: f32,
}

fn rotate(q: vec4f, v: vec3f) -> vec3f {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

@vertex
fn vertex(
    @location(0) position: vec3f,
    @location(1) rotation: vec4f,
    @location(2) size: vec3f,
    @location(3) color: vec4f,
    @location(4) face: f32,
    @location(5) spot: vec3f,
    @location(6) normal: vec3f,
) -> Varying {
    var out: Varying;
    out.clip = scene.view_projection * vec4f(position + rotate(rotation, spot * size), 1.0);
    // Dividing keeps normals right on stretched shapes.
    out.normal = rotate(rotation, normalize(normal / size));
    out.color = color;
    out.spot = spot;
    out.face = face;
    return out;
}

// A plain smile, on the front of the head.
fn is_face(spot: vec3f) -> bool {
    if spot.z > 0.0 { return false; }
    let eye = (vec2f(abs(spot.x), spot.y) - vec2f(0.15, 0.13)) / vec2f(0.045, 0.09);
    let mouth = abs(length(spot.xy - vec2f(0.0, 0.02)) - 0.25);
    return length(eye) < 1.0 || (mouth < 0.025 && spot.y < -0.1);
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let sun = normalize(vec3f(0.45, 0.8, 0.6));
    let normal = normalize(in.normal);
    let light = mix(0.3, 1.0, scene.daylight) * (0.5 + 0.55 * max(dot(normal, sun), 0.0));
    var color = in.color.rgb;
    if in.face > 0.5 && is_face(in.spot) { color = vec3f(0.08); }
    return vec4f(min(color * light, vec3f(1.0)), in.color.a);
}

struct Flat {
    @builtin(position) clip: vec4f,
    @location(0) color: vec4f,
    // Pixels from the top left corner.
    @location(1) spot: vec2f,
    @location(2) @interpolate(flat) size: vec2f,
    @location(3) @interpolate(flat) source: vec4f,
}

@group(0) @binding(1) var letters: texture_2d<f32>;

// A rectangle on the screen, in pixels from the top left.
@vertex
fn flat_vertex(
    @builtin(vertex_index) index: u32,
    @location(0) area: vec4f,
    @location(1) color: vec4f,
    @location(2) source: vec4f,
) -> Flat {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    let at = (area.xy + area.zw * corner) / scene.screen;
    var out: Flat;
    out.clip = vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0);
    out.color = color;
    out.spot = area.zw * corner;
    out.size = area.zw;
    out.source = source;
    return out;
}

@fragment
fn flat_fragment(in: Flat) -> @location(0) vec4f {
    var solid = 1.0;
    if in.source.z > 0.0 {
        solid = textureLoad(letters, vec2i(in.source.xy + floor(in.spot)), 0).r;
    } else if in.source.x > 0.0 {
        // How far outside the rounded outline this is.
        let corner = abs(in.spot - in.size / 2.0) - in.size / 2.0 + in.source.x;
        solid = clamp(0.5 + in.source.x - length(max(corner, vec2f(0.0))), 0.0, 1.0);
    }
    return vec4f(in.color.rgb, in.color.a * solid);
}

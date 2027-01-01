struct Scene {
    view_projection: mat4x4f,
    daylight: f32,
    screen: vec2f,
    // From the world to what the sun sees.
    sunlight: mat4x4f,
}
@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(2) var shadows: texture_depth_2d;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;

struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) color: vec4f,
    // Where this is on the shape, before it's moved or stretched.
    @location(2) spot: vec3f,
    @location(3) face: f32,
    // The rest are for drawing surfaces, and are as the part sees them.
    @location(4) @interpolate(flat) side: vec3f,
    @location(5) @interpolate(flat) size: vec3f,
    @location(6) @interpolate(flat) sun: vec3f,
    @location(7) @interpolate(flat) surfaces: u32,
    @location(8) world: vec3f,
    // The material, and then which kind of edges to draw.
    @location(9) @interpolate(flat) finish: u32,
}

const SUN = vec3f(0.45, 0.8, 0.6);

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
    @location(7) surfaces: u32,
    @location(8) finish: u32,
) -> Varying {
    var out: Varying;
    out.world = position + rotate(rotation, spot * size);
    out.finish = finish;
    out.clip = scene.view_projection * vec4f(out.world, 1.0);
    // Dividing keeps normals right on stretched shapes.
    out.normal = rotate(rotation, normalize(normal / size));
    out.color = color;
    out.spot = spot;
    out.face = face;
    out.side = normal;
    out.size = size;
    out.sun = rotate(vec4f(-rotation.xyz, rotation.w), normalize(SUN));
    out.surfaces = surfaces;
    return out;
}

// Draws only how far parts are from the sun.
@vertex
fn shadow_vertex(
    @location(0) position: vec3f,
    @location(1) rotation: vec4f,
    @location(2) size: vec3f,
    @location(5) spot: vec3f,
) -> @builtin(position) vec4f {
    return scene.sunlight * vec4f(position + rotate(rotation, spot * size), 1.0);
}

// How much of the sun reaches this spot, from 0 to 1.
fn sunshine(world: vec3f, normal: vec3f) -> f32 {
    // Starting a little off the surface keeps it from shading itself.
    let seen = scene.sunlight * vec4f(world + normal * 0.12, 1.0);
    let spot = vec2f(seen.x, -seen.y) * 0.5 + 0.5;
    let texel = 1.0 / f32(textureDimensions(shadows).x);
    var lit = 0.0;
    // Each of these blends four dots, so together they cover nine.
    for (var i = 0; i < 4; i++) {
        let near = spot + (vec2f(f32(i & 1), f32(i >> 1)) * 2.0 - 1.0) * 0.6 * texel;
        lit += textureSampleCompareLevel(shadows, shadow_sampler, near, seen.z - 0.00004);
    }
    // Shadows fade out where the sun's picture ends.
    let edge = max(abs(seen.x), abs(seen.y));
    let known = 1.0 - smoothstep(0.85, 0.98, edge);
    return mix(1.0, lit / 4.0, known);
}

fn random(p: vec3i) -> f32 {
    let q = bitcast<vec3u>(p);
    var h = q.x * 374761393u + q.y * 668265263u + q.z * 2147483647u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    return f32((h ^ (h >> 15u)) & 65535u) / 65535.0;
}

// Smooth random bumps one unit apart, from 0 to 1.
fn noise(p: vec3f) -> f32 {
    let cell = vec3i(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let o = vec2i(0, 1);
    let low = mix(mix(random(cell), random(cell + o.yxx), u.x), mix(random(cell + o.xyx), random(cell + o.yyx), u.x), u.y);
    let high = mix(mix(random(cell + o.xxy), random(cell + o.yxy), u.x), mix(random(cell + o.xyy), random(cell + o.yyy), u.x), u.y);
    return mix(low, high, u.z);
}

fn rough(p: vec3f) -> f32 {
    return noise(p) * 0.55 + noise(p * 2.1 + 7.0) * 0.3 + noise(p * 4.3 + 19.0) * 0.15;
}

// These match `finish` in tree.rs.
const WOOD = 1u;
const SLATE = 2u;
const CONCRETE = 3u;
const RUST = 4u;
const PLATE = 5u;
const FOIL = 6u;
const GRASS = 7u;
const ICE = 8u;
const MARBLE = 9u;
const BRICK = 10u;
const COBBLE = 11u;
const SAND = 12u;
const GRANITE = 13u;
const FABRIC = 14u;

// What a material does to the colour of a spot. `p` is in studs from the
// part's corner, and `flat_spot` is the same on the surface.
fn material(kind: u32, p: vec3f, flat_spot: vec2f, size: vec3f) -> vec3f {
    switch kind {
        case WOOD: {
            // The grain follows the longest side.
            var q = p;
            if size.y > size.x && size.y >= size.z { q = p.yzx; }
            else if size.z > size.x { q = p.zxy; }
            let wave = noise(vec3f(q.x * 0.2, q.y * 0.9, q.z * 0.9));
            let rings = sin((q.y * 1.1 + q.z * 1.7 + wave * 2.5) * 7.0) * 0.5 + 0.5;
            let fibre = noise(vec3f(q.x * 0.8, q.y * 11.0, q.z * 11.0));
            return vec3f(0.8 + rings * 0.18 + fibre * 0.22);
        }
        case SLATE: {
            let layers = rough(p * vec3f(0.9, 2.6, 0.9));
            let chips = smoothstep(0.5, 0.56, rough(p * 1.7 + 31.0));
            return vec3f(0.74 + layers * 0.4 + chips * 0.1);
        }
        case CONCRETE: { return vec3f(0.86 + noise(p * 9.0) * 0.14 + rough(p * 0.9) * 0.14); }
        case RUST: {
            let patches = smoothstep(0.42, 0.6, rough(p * 0.9));
            let grit = 0.85 + noise(p * 8.0) * 0.3;
            return mix(vec3f(1.0), vec3f(0.85, 0.5, 0.3), patches) * grit;
        }
        case PLATE: {
            // Raised lozenges, leaning left and right in turn.
            let cell = floor(flat_spot * 2.0);
            let at = fract(flat_spot * 2.0) - 0.5;
            let way = select(-1.0, 1.0, (i32(cell.x) + i32(cell.y)) % 2 == 0);
            let along = (at.x + at.y * way) * 0.707;
            let across = (at.x - at.y * way) * 0.707;
            let raised = length(vec2f(along * 2.4, across * 7.0));
            let top = 1.0 - smoothstep(0.75, 1.0, raised);
            let rim = top * (1.0 - top) * 4.0 * sign(across);
            return vec3f(0.94 + top * 0.12 + rim * 0.2);
        }
        case FOIL: {
            let creases = abs(rough(p * 1.3) - 0.5) * 2.0;
            return vec3f(0.84 + (1.0 - creases) * 0.24 + noise(p * 5.0) * 0.08);
        }
        case GRASS: {
            let blades = noise(p * vec3f(11.0, 4.0, 11.0)) * 0.6 + noise(p * 5.0 + 3.0) * 0.4;
            return vec3f(0.68 + blades * 0.5 + noise(p * 0.5) * 0.14);
        }
        case ICE: {
            let cracks = 1.0 - smoothstep(0.0, 0.05, abs(rough(p * 0.8) - 0.5));
            return vec3f(0.93 + rough(p * 0.5 + 11.0) * 0.14 + cracks * 0.12);
        }
        case MARBLE: {
            let veins = 1.0 - smoothstep(0.0, 0.12, abs(rough(p * 0.6) - 0.5));
            return vec3f(1.05 - veins * 0.22);
        }
        case BRICK: {
            let row = floor(flat_spot.y * 1.5);
            let at = vec2f(fract(flat_spot.x * 0.75 + row * 0.5), fract(flat_spot.y * 1.5));
            let gap = min(min(at.x, 1.0 - at.x) * 1.33, min(at.y, 1.0 - at.y) * 0.67);
            let shade = random(vec3i(i32(floor(flat_spot.x * 0.75 + row * 0.5)), i32(row), 5));
            return mix(vec3f(0.72), vec3f(0.9 + shade * 0.18), smoothstep(0.03, 0.06, gap)) * (0.95 + noise(p * 8.0) * 0.1);
        }
        case COBBLE: {
            let cell = floor(flat_spot * 1.3);
            let at = fract(flat_spot * 1.3);
            var first = 9.0;
            var second = 9.0;
            for (var x = -1; x <= 1; x++) {
                for (var y = -1; y <= 1; y++) {
                    let c = vec3i(vec2i(cell) + vec2i(x, y), 0);
                    let middle = vec2f(f32(x), f32(y)) + vec2f(random(c), random(c + vec3i(0, 0, 9))) * 0.7 + 0.15;
                    let away = length(middle - at);
                    if away < first { second = first; first = away; } else { second = min(second, away); }
                }
            }
            return vec3f(0.7 + smoothstep(0.0, 0.25, second - first) * 0.38);
        }
        case SAND: { return vec3f(0.88 + noise(p * 14.0) * 0.16 + noise(p * vec3f(0.7, 1.0, 2.2)) * 0.1); }
        case GRANITE: { return vec3f(0.84 + smoothstep(0.45, 0.65, noise(p * 7.0)) * 0.2 + noise(p * 3.0 + 5.0) * 0.14); }
        case FABRIC: {
            let threads = sin(flat_spot * 38.0);
            return vec3f(0.96 + threads.x * 0.07 * sign(threads.y) + noise(p * 6.0) * 0.06);
        }
        default: { return vec3f(1.0); }
    }
}

// How dark the line around a side is here. `spot` is in studs from one
// corner of a side this big.
fn line(spot: vec2f, size: vec2f, change: vec2f) -> f32 {
    let inside = min(spot, size - spot);
    let pixel = max(change, vec2f(0.0001));
    let cover = clamp((0.045 - inside) / pixel + 0.5, vec2f(0.0), vec2f(1.0));
    // From far away there would be nothing but lines.
    let clear = 1.0 - smoothstep(vec2f(0.12), vec2f(0.5), change);
    return max(cover.x * clear.x, cover.y * clear.y);
}

const GLUE = 1u;
const WELD = 2u;
const STUDS = 3u;
const INLET = 4u;
const UNIVERSAL = 5u;

// How bright a raised disc makes this spot. `light` points towards the sun
// along the surface, and `blur` is how much of it one pixel covers.
fn disc(spot: vec2f, radius: f32, light: vec2f, blur: f32) -> f32 {
    let soft = max(blur, 0.025);
    let away = length(spot);
    let inside = 1.0 - smoothstep(radius - soft, radius + soft, away);
    // The edge facing the sun is bright and the far one dark.
    let edge = 1.0 - smoothstep(0.0, 0.05 + soft, abs(away - radius));
    let facing = dot(spot / max(away, 0.001), light);
    // Its shadow falls on the far side.
    let shade = 1.0 - smoothstep(radius - soft, radius + 0.05 + soft, length(spot + light * 0.1));
    return 1.0 + 0.05 * inside + 0.3 * edge * facing - 0.22 * shade * (1.0 - inside);
}

// How bright the pattern on a surface makes this spot, in studs from the
// part's corner.
fn pattern(kind: u32, spot: vec2f, light: vec2f, blur: f32) -> f32 {
    let cell = fract(spot) - 0.5;
    switch kind {
        case STUDS: { return disc(cell, 0.3, light, blur); }
        // Lit from the other side, a disc looks like a hole.
        case INLET: { return 2.0 - disc(cell, 0.3, light, blur) - 0.05; }
        case UNIVERSAL: {
            return disc(cell, 0.34, light, blur) * (2.0 - disc(cell, 0.17, light, blur));
        }
        case GLUE: { return disc(fract(spot * 2.0) - 0.5, 0.2, light, blur * 2.0); }
        case WELD: {
            // A groove from corner to corner, both ways.
            let across = min(abs(cell.x - cell.y), abs(cell.x + cell.y)) * 0.707;
            let arm = 1.0 - smoothstep(0.3, 0.34 + blur, max(abs(cell.x), abs(cell.y)));
            return 1.0 - 0.18 * arm * (1.0 - smoothstep(0.03, 0.06 + blur, across));
        }
        default: { return 1.0; }
    }
}

const BLOCK_EDGES = 1u;
const WEDGE_EDGES = 2u;

// Everything that's drawn on the sides of a part.
fn surface(in: Varying) -> vec3f {
    let studs = (in.spot + 0.5) * in.size;
    let change = fwidth(studs);
    let side = abs(in.side);
    var spot = studs.xy;
    var light = in.sun.xy;
    var blur = max(change.x, change.y);
    var number = 2u;
    var size = in.size.xy;
    var across = change.xy;
    var slope = false;
    if side.x > 0.9 {
        spot = studs.zy; light = in.sun.zy; blur = max(change.z, change.y); number = 0u;
        size = in.size.zy; across = change.zy;
    } else if side.y > 0.9 {
        spot = studs.xz; light = in.sun.xz; blur = max(change.x, change.z); number = 1u;
        size = in.size.xz; across = change.xz;
    } else if side.z < 0.9 {
        slope = true;
    }
    if in.side.x + in.side.y + in.side.z < 0.0 { number += 3u; }
    let kind = (in.surfaces >> (number * 4u)) & 15u;
    // Too small to see from far away, where it would only flicker.
    let clear = 1.0 - smoothstep(0.2, 0.6, blur);
    let way = light / max(length(light), 0.001);
    var color = vec3f(1.0);
    // Slopes and round sides have no studs.
    if !slope && in.surfaces != 0u { color *= mix(1.0, pattern(kind, spot, way, blur), clear); }

    let finish = in.finish & 255u;
    if finish != 0u {
        let grain = max(change.x, max(change.y, change.z));
        let detail = 1.0 - smoothstep(0.15, 0.9, grain);
        if detail > 0.0 { color *= mix(vec3f(1.0), material(finish, studs, spot, in.size), detail); }
    }

    let edges = in.finish >> 8u;
    if edges != 0u {
        var dark = line(spot, size, across);
        if edges == WEDGE_EDGES && side.x > 0.9 {
            // Two straight sides and the slope.
            let slant = abs(studs.y / in.size.y - studs.z / in.size.z) * in.size.y * in.size.z / length(in.size.yz);
            dark = max(line(vec2f(in.size.z - spot.x, spot.y), vec2f(1e6), across), line(vec2f(slant, 1e3), vec2f(1e6), vec2f(blur)));
        }
        color *= 1.0 - 0.38 * dark;
    }
    return color;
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
    let sun = normalize(SUN);
    let normal = normalize(in.normal);
    let facing = max(dot(normal, sun), 0.0);
    var lit = 1.0;
    if facing > 0.0 { lit = sunshine(in.world, normal); }
    let light = mix(0.3, 1.0, scene.daylight) * (0.5 + 0.55 * facing * mix(0.5, 1.0, lit));
    var color = in.color.rgb * surface(in);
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

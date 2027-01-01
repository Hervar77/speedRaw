// Corresponds to `develop` in cpu.rs.

struct Params {
    // Matrices row by row.
    to_working: array<vec4<f32>, 3>,
    to_display: array<vec4<f32>, 3>,
    from_display: array<vec4<f32>, 3>,
    gains: vec4<f32>,
    luma: vec4<f32>,
    luma_camera: vec4<f32>,
    base_gain: f32,
    contrast: f32,
    saturation: f32,
    vibrance: f32,
    highlights: f32,
    shadows: f32,
    exposure: f32,
    use_curve: f32,
    origin: vec2<u32>,
    full: vec2<u32>,
    map: vec2<u32>,
    offset: vec2<u32>,
    haze: vec4<f32>,
    clarity: f32,
    dehaze: f32,
    use_mixer: f32,
    use_grading: f32,
    vignette: vec4<f32>,
    grain: vec4<f32>,
    grading: array<vec4<f32>, 4>,
    ranges: vec4<f32>,
    masks: vec4<u32>,
    mask_offset: vec4<u32>,
    tone_map: vec4<f32>,
    curve: array<vec4<f32>, 256>,
    mixer: array<vec4<f32>, 256>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var<storage, read> local_map: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> adjust: array<array<vec4<f32>, 5>>;
@group(0) @binding(5) var<storage, read> weights: array<u32>;
// sRGB to the colors of the monitor, or Rec.2020 to those of a print on it. Red runs fastest.
@group(0) @binding(6) var<storage, read> monitor: array<vec4<f32>>;

const OVERLAY = vec3(0.95, 0.1, 0.15);
const MID: f32 = 0.18;
const UNPRINTABLE = vec3(1.0, 0.0, 0.85);
const DARKEST: f32 = 1.0 / 4096.0;

fn tone(v: vec3<f32>, contrast: f32) -> vec3<f32> {
    var x = max(v, vec3(0.0));
    let gain = params.base_gain;
    if gain > 0.0 {
        x = gain * x * (1.0 + x / gain) / (1.0 + gain * x);
    }
    x = min(x, vec3(1.0));
    if contrast != 1.0 {
        let a = pow(x, vec3(contrast));
        let b = pow((1.0 - x) * MID / (1.0 - MID), vec3(contrast)) * ((1.0 - MID) / MID);
        x = a / (a + b);
    }
    return x;
}

// Corresponds to tone.rs. Matrices row by row.
const ACES_IN = array(vec3(0.59719, 0.35458, 0.04823), vec3(0.07600, 0.90834, 0.01566), vec3(0.02840, 0.13383, 0.83777));
const ACES_OUT = array(vec3(1.60475, -0.53108, -0.07367), vec3(-0.10208, 1.10813, -0.00605), vec3(-0.00327, -0.07276, 1.07602));
const AGX_IN = array(vec3(0.85662715, 0.09512124, 0.048251606), vec3(0.13731897, 0.761242, 0.10143904), vec3(0.11189821, 0.07679942, 0.8113024));
const AGX_OUT = array(vec3(1.1271006, -0.11060664, -0.016493939), vec3(-0.14132976, 1.1578237, -0.016493939), vec3(-0.14132976, -0.11060664, 1.2519364));

fn rows(m: array<vec3<f32>, 3>, v: vec3<f32>) -> vec3<f32> {
    return vec3(dot(m[0], v), dot(m[1], v), dot(m[2], v));
}

fn filmic(light: vec3<f32>) -> vec3<f32> {
    let v = light * params.tone_map.y;
    if params.tone_map.x == 2.0 {
        let x = max(rows(ACES_IN, apply(params.to_display, v)), vec3(0.0));
        let film = (x * (x + 0.0245786) - 0.000090537) / (x * (0.983729 * x + 0.432951) + 0.238081);
        return apply(params.from_display, rows(ACES_OUT, film) * params.tone_map.z);
    }
    let stops = log2(max(rows(AGX_IN, v), vec3(1e-10)));
    let x = clamp((stops + 12.47393) / 16.499999, vec3(0.0), vec3(1.0));
    let y = ((((15.5 * x - 40.14) * x + 31.96) * x - 6.868) * x + 0.4298) * x + 0.1191;
    let film = max(y * x - 0.00232, vec3(0.0));
    return pow(max(rows(AGX_OUT, film), vec3(0.0)), vec3(2.2)) * params.tone_map.z;
}

fn srgb_encode(v: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(v, vec3(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3(0.0031308));
}

fn srgb_decode(v: vec3<f32>) -> vec3<f32> {
    return select(pow((v + 0.055) / 1.055, vec3(2.4)), v / 12.92, v <= vec3(0.04045));
}

fn is_proof() -> bool {
    return (params.mask_offset.w & 4u) != 0u;
}

// Colors outside of sRGB only count for a proof.
fn limited(color: vec3<f32>) -> vec3<f32> {
    return select(max(color, vec3(0.0)), color, is_proof());
}

fn curve(x: f32, channel: u32) -> f32 {
    let position = clamp(x, 0.0, 1.0) * 255.0;
    let i = min(u32(position), 254u);
    let a = params.curve[i][channel];
    let b = params.curve[i + 1u][channel];
    return a + (b - a) * (position - f32(i));
}

fn coefficients(position: vec2<f32>) -> vec4<f32> {
    let last = params.map - 1u;
    let m = clamp(position / vec2<f32>(params.full) * vec2<f32>(params.map) - 0.5, vec2(0.0), vec2<f32>(last));
    let p0 = vec2<u32>(m);
    let p1 = min(p0 + 1u, last);
    let f = m - vec2<f32>(p0);
    let w = params.map.x;
    let top = mix(local_map[p0.y * w + p0.x], local_map[p0.y * w + p1.x], f.x);
    let bottom = mix(local_map[p1.y * w + p0.x], local_map[p1.y * w + p1.x], f.x);
    return mix(top, bottom, f.y);
}

fn cube_root(v: vec3<f32>) -> vec3<f32> {
    return sign(v) * pow(abs(v), vec3(1.0 / 3.0));
}

fn to_oklab(c: vec3<f32>) -> vec3<f32> {
    let lms = cube_root(vec3(
        dot(c, vec3(0.41222146, 0.53633255, 0.051445995)),
        dot(c, vec3(0.2119035, 0.6806995, 0.10739696)),
        dot(c, vec3(0.08830246, 0.28171885, 0.6299787)),
    ));
    return vec3(
        dot(lms, vec3(0.21045426, 0.7936178, -0.004072047)),
        dot(lms, vec3(1.9779985, -2.4285922, 0.4505937)),
        dot(lms, vec3(0.025904037, 0.78277177, -0.80867577)),
    );
}

fn from_oklab(lab: vec3<f32>) -> vec3<f32> {
    let lms = vec3(
        lab.x + 0.39633778 * lab.y + 0.21580376 * lab.z,
        lab.x - 0.105561346 * lab.y - 0.06385417 * lab.z,
        lab.x - 0.08948418 * lab.y - 1.2914855 * lab.z,
    );
    let c = lms * lms * lms;
    return vec3(
        dot(c, vec3(4.0767417, -3.3077116, 0.23096994)),
        dot(c, vec3(-1.268438, 2.6097574, -0.3413194)),
        dot(c, vec3(-0.0041960863, -0.7034186, 1.7076147)),
    );
}

fn mix_colors(color: vec3<f32>) -> vec3<f32> {
    let lab = to_oklab(color);
    let chroma = length(lab.yz);
    // atan2(0, 0) is not defined.
    var angle = 0.0;
    if chroma > 1e-6 {
        angle = atan2(lab.z, lab.y);
    }
    let position = angle / 6.2831855 * 256.0 + 256.0;
    let i = u32(position);
    let m = mix(params.mixer[i % 256u], params.mixer[(i + 1u) % 256u], position - f32(i));
    let sure = smoothstep(0.01, 0.06, chroma);
    let turn = m.x * sure;
    let scale = max(1.0 + m.y * sure, 0.0);
    let ab = vec2(lab.y * cos(turn) - lab.z * sin(turn), lab.y * sin(turn) + lab.z * cos(turn)) * scale;
    return from_oklab(vec3(lab.x * (1.0 + m.z * sure), ab));
}

fn grade(color: vec3<f32>) -> vec3<f32> {
    let lab = to_oklab(limited(color));
    let dark = 1.0 - smoothstep(params.ranges.x, params.ranges.y, lab.x);
    let bright = smoothstep(params.ranges.y, params.ranges.z, lab.x);
    let middle = max(1.0 - dark - bright, 0.0);
    let room = min(lab.x * 4.0, 1.0) * clamp((1.0 - lab.x) * 8.0, 0.0, 1.0);
    let shift = params.grading[0].xyz * dark + params.grading[1].xyz * middle
        + params.grading[2].xyz * bright + params.grading[3].xyz;
    return from_oklab(lab + shift * room);
}

fn hash(p: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(p.x) * 0x9E3779B1u) ^ (bitcast<u32>(p.y) * 0x85EBCA77u);
    h = (h ^ (h >> 15u)) * 0xC2B2AE3Du;
    h = (h ^ (h >> 13u)) * 0x27D4EB2Fu;
    h = h ^ (h >> 16u);
    return (f32(h & 0xFFFFu) + f32(h >> 16u)) / 65535.0 - 1.0;
}

fn grain(at: vec2<f32>) -> f32 {
    let base = floor(at);
    let f = at - base;
    let t = f * f * (3.0 - 2.0 * f);
    let p = vec2<i32>(base);
    let top = mix(hash(p), hash(p + vec2(1, 0)), t.x);
    let bottom = mix(hash(p + vec2(0, 1)), hash(p + vec2(1, 1)), t.x);
    return mix(top, bottom, t.y);
}

fn apply(m: array<vec4<f32>, 3>, v: vec3<f32>) -> vec3<f32> {
    return vec3(dot(m[0].xyz, v), dot(m[1].xyz, v), dot(m[2].xyz, v));
}

// Corresponds to `Lut::look_up`.
fn look_up(color: vec3<f32>) -> vec4<f32> {
    let size = params.mask_offset.z;
    let at = clamp(color, vec3(0.0), vec3(1.0)) * f32(size - 1u);
    let low = vec3<u32>(at);
    let high = min(low + 1u, vec3(size - 1u));
    let t = at - vec3<f32>(low);
    var planes: array<vec4<f32>, 2>;
    for (var b = 0; b < 2; b++) {
        let blue = select(low.b, high.b, b == 1) * size;
        let near = (blue + low.g) * size;
        let far = (blue + high.g) * size;
        planes[b] = mix(
            mix(monitor[near + low.r], monitor[near + high.r], t.r),
            mix(monitor[far + low.r], monitor[far + high.r], t.r),
            t.g,
        );
    }
    return mix(planes[0], planes[1], t.b);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(target_image)) {
        return;
    }
    let source_color = textureLoad(source, params.offset + id.xy, 0).rgb;
    let position = vec2<f32>(params.origin + id.xy) + 0.5;
    var camera = source_color;
    var local: array<vec4<f32>, 4>;
    var shown = 0.0;
    let place = id.xy + params.mask_offset.xy;
    let first = (place.y * params.masks.y + place.x) * params.masks.z;
    for (var m = 0u; m < params.masks.x; m++) {
        let weight = f32((weights[(first + m) / 2u] >> ((m % 2u) * 16u)) & 0xFFFFu) / 65535.0;
        if weight > 0.0 {
            for (var k = 0; k < 4; k++) {
                local[k] += adjust[m][k] * weight;
            }
        }
        if m + 1u == params.masks.w {
            shown = weight;
        }
    }
    var light = local[0].x;
    let highlights = params.highlights + local[0].z;
    let shadows = params.shadows + local[0].w;
    let clarity = params.clarity + local[1].z;
    let dehaze = clamp(params.dehaze + local[1].w, -1.0, 1.0);
    if highlights != 0.0 || shadows != 0.0 || clarity != 0.0 || dehaze != 0.0 {
        let l = log2(max(dot(source_color, params.luma_camera.xyz), DARKEST));
        let m = coefficients(position);
        if dehaze > 0.0 {
            let clear = max(1.0 - dehaze * 0.85 * clamp(m.z * l + m.w, 0.0, 1.0), 0.15);
            camera = (camera - params.haze.xyz) / clear + params.haze.xyz;
        } else if dehaze < 0.0 {
            camera += (params.haze.xyz - camera) * dehaze * -0.18;
        }
        let around = m.x * l + m.y;
        let base = around + params.exposure + local[0].x;
        light += highlights * smoothstep(-2.5, 0.0, base);
        light += shadows * (1.0 - smoothstep(-5.0, -1.8, base));
        let detail = l - around;
        let middle = exp(-((base + 2.5) / 3.0) * ((base + 2.5) / 3.0));
        light += clarity * detail / (1.0 + abs(detail)) * middle;
    }
    if params.vignette.x != 0.0 {
        let v = position / vec2<f32>(params.full) * 2.0 - 1.0;
        light += params.vignette.x * smoothstep(params.vignette.y, params.vignette.z, sqrt(dot(v, v) / 2.0));
    }

    let gains = params.gains.xyz;
    let white = smoothstep(0.85, 1.0, min(camera.r, min(camera.g, camera.b)));
    let strongest = max(gains.r, max(gains.g, gains.b));
    let balanced = camera * (gains + (strongest - gains) * white);
    var working = apply(params.to_working, balanced);
    let warm = local[2].x;
    let magenta = local[2].y;
    if warm != 0.0 || magenta != 0.0 {
        let shift = vec3(0.45 * warm + 0.2 * magenta, -0.35 * magenta, -0.6 * warm + 0.2 * magenta);
        let tint = exp2(shift * (1.0 - white));
        working *= tint / dot(tint, params.luma.xyz);
    }
    working *= exp2(light);
    if params.tone_map.x != 0.0 {
        working = filmic(working);
    }
    var toned = tone(working, params.contrast * exp2(local[0].y));
    if local[1].x != 0.0 || local[1].y != 0.0 {
        let low = local[1].y * -0.12;
        let high = 1.0 - local[1].x * 0.2;
        toned = srgb_decode(clamp((srgb_encode(toned) - low) / (high - low), vec3(0.0), vec3(1.0)));
    }
    if params.use_curve != 0.0 {
        let e = srgb_encode(toned);
        toned = srgb_decode(vec3(curve(e.r, 0u), curve(e.g, 1u), curve(e.b, 2u)));
    }
    if params.use_mixer != 0.0 {
        toned = apply(params.from_display, mix_colors(apply(params.to_display, toned)));
    }
    let luma = dot(toned, params.luma.xyz);
    let high = max(toned.r, max(toned.g, toned.b));
    let low = min(toned.r, min(toned.g, toned.b));
    let paleness = 1.0 - (high - low) / max(high, 1e-4);
    let saturation = max(params.saturation * (1.0 + params.vibrance * 0.8 * paleness) + local[2].z, 0.0);
    var color = apply(params.to_display, luma + (toned - luma) * saturation);
    if params.use_grading != 0.0 {
        color = grade(color);
    }
    if any(local[3] != vec4(0.0)) {
        let lab = to_oklab(limited(color));
        let room = min(lab.x * 4.0, 1.0) * clamp((1.0 - lab.x) * 8.0, 0.0, 1.0);
        color = from_oklab(lab + vec3(0.0, local[3].xy) * room);
    }
    var encoded = srgb_encode(clamp(color, vec3(0.0), vec3(1.0)));
    if is_proof() {
        encoded = sign(color) * srgb_encode(abs(color));
    }
    if params.grain.x != 0.0 {
        let bright = dot(clamp(encoded, vec3(0.0), vec3(1.0)), vec3(0.3, 0.6, 0.1));
        let change = grain(position * params.grain.yz) * params.grain.x * sqrt(max(4.0 * bright * (1.0 - bright), 0.0));
        encoded += change;
        if !is_proof() {
            encoded = clamp(encoded, vec3(0.0), vec3(1.0));
        }
    }
    let level = 0.5 / 255.0;
    if (params.mask_offset.w & 2u) != 0u && any(encoded >= vec3(1.0 - level)) {
        encoded = vec3(1.0, 0.1, 0.1);
    } else if (params.mask_offset.w & 1u) != 0u && all(encoded <= vec3(level)) {
        encoded = vec3(0.15, 0.3, 1.0);
    }
    encoded = mix(encoded, OVERLAY, shown * 0.6);
    if is_proof() {
        // Corresponds to `Proof::show`.
        let wide = apply(params.from_display, sign(encoded) * srgb_decode(abs(encoded)));
        let seen = look_up(srgb_encode(clamp(wide, vec3(0.0), vec3(1.0))));
        encoded = seen.rgb;
        if (params.mask_offset.w & 8u) != 0u && seen.a > 1.0 {
            encoded = UNPRINTABLE;
        }
    } else if params.mask_offset.z > 0u {
        encoded = look_up(encoded).rgb;
    }
    textureStore(target_image, id.xy, vec4(encoded, 1.0));
}

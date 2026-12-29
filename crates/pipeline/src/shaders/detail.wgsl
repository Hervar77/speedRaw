// Corresponds to detail.rs. One program with several steps that run one after another.

struct Level {
    luma_sigma: f32,
    chroma_limit: f32,
    sharpen: f32,
    texture: f32,
    mask: f32,
    step: u32,
    pad: vec2<u32>,
}

struct Params {
    levels: array<Level, 5>,
    slope: f32,
    floor: f32,
    defringe: f32,
    sharpen: f32,
    texture: f32,
    luminance: f32,
    masks: u32,
    mask_stride: u32,
    origin: vec2<u32>,
    size: vec2<u32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> current: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> next: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> rows: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> sum: array<vec4<f32>>;
@group(0) @binding(6) var target_image: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<uniform> level_index: vec4<u32>;
@group(0) @binding(8) var<storage, read> adjust: array<array<vec4<f32>, 5>>;
@group(0) @binding(9) var<storage, read> weights: array<u32>;

const KERNEL = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);

fn index(p: vec2<i32>) -> u32 {
    let q = vec2<u32>(clamp(p, vec2(0), vec2<i32>(params.size) - 1));
    return q.y * params.size.x + q.x;
}

fn stabilize(y: vec3<f32>) -> vec3<f32> {
    let start = sqrt(params.floor);
    let curved = 2.0 / params.slope * (sqrt(params.slope * max(y, vec3(0.0)) + params.floor) - start);
    return select(y / start, curved, y > vec3(0.0));
}

fn unstabilize(t: vec3<f32>) -> vec3<f32> {
    let start = sqrt(params.floor);
    let root = t * params.slope / 2.0 + start;
    return select(t * start, (root * root - params.floor) / params.slope, t > vec3(0.0));
}

fn load(p: vec2<i32>) -> vec3<f32> {
    return textureLoad(source, clamp(p, vec2(0), vec2<i32>(textureDimensions(source)) - 1), 0).rgb;
}

fn defringe(at: vec2<i32>, p: vec3<f32>) -> vec3<f32> {
    let excess = min(p.r, p.b) - p.g;
    if excess <= 0.0 {
        return p;
    }
    var low = 1e9;
    var high = 0.0;
    for (var j = -2; j <= 2; j++) {
        for (var i = -2; i <= 2; i++) {
            let g = load(at + 2 * vec2(i, j)).g;
            low = min(low, g);
            high = max(high, g);
        }
    }
    let contrast = (high - low) / (high + max(low, 0.0) + 0.02);
    let remove = excess * params.defringe * smoothstep(0.35, 0.75, contrast);
    return vec3(p.r - remove, p.g, p.b - remove);
}

@compute @workgroup_size(8, 8)
fn begin(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let at = vec2<i32>(params.origin + id.xy);
    var p = load(at);
    if params.defringe > 0.0 {
        p = defringe(at, p);
    }
    let t = stabilize(p);
    let i = id.y * params.size.x + id.x;
    current[i] = vec4((t.r + 2.0 * t.g + t.b) / 4.0, (t.r - t.b) / 2.0, (2.0 * t.g - t.r - t.b) / 4.0, 0.0);
    sum[i] = vec4(0.0);
}

@compute @workgroup_size(8, 8)
fn blur_rows(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let step = i32(params.levels[level_index.x].step);
    var total = vec4(0.0);
    for (var k = 0; k < 5; k++) {
        total += current[index(vec2<i32>(id.xy) + vec2((k - 2) * step, 0))] * KERNEL[k];
    }
    rows[id.y * params.size.x + id.x] = total;
}

@compute @workgroup_size(8, 8)
fn blur_columns(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let step = i32(params.levels[level_index.x].step);
    var total = vec4(0.0);
    for (var k = 0; k < 5; k++) {
        total += rows[index(vec2<i32>(id.xy) + vec2(0, (k - 2) * step))] * KERNEL[k];
    }
    next[id.y * params.size.x + id.x] = total;
}

@compute @workgroup_size(8, 8)
fn accumulate(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let level = params.levels[level_index.x];
    var luma = 0.0;
    var chroma = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let at = index(vec2<i32>(id.xy) + vec2(i, j) * i32(level.step));
            let d = current[at] - next[at];
            luma += d.x * d.x;
            chroma += (d.y * d.y + d.z * d.z) / 2.0;
        }
    }
    luma /= 9.0;
    chroma /= 9.0;
    let i = id.y * params.size.x + id.x;
    let d = current[i] - next[i];
    var local = vec4(0.0);
    for (var m = 0u; m < params.masks; m++) {
        let word = weights[(i * params.mask_stride + m) / 2u];
        local += adjust[m][4] * (f32((word >> ((m % 2u) * 16u)) & 0xFFFFu) / 65535.0);
    }
    let luminance = clamp(params.luminance + local.z, 0.0, 1.0);
    let limit = level.luma_sigma * (1.3 + 1.3 * luminance);
    let kept = max(1.0 - limit * limit / max(luma, 1e-12), 0.0);
    let keep_luma = 1.0 - (1.0 - (1.0 - luminance) * (1.0 - luminance)) * (1.0 - kept);
    let keep_chroma = max(1.0 - level.chroma_limit / max(chroma, 1e-12), 0.0);
    let edge = luma / (luma + level.mask);
    let relative = abs(d.x) / max(abs(next[i].x), 1.0) / 0.1;
    var texture = params.texture + local.x;
    texture *= select(1.3, 0.85, texture < 0.0);
    let gain = (params.sharpen + local.y) * level.sharpen + texture * level.texture;
    let boost = 1.0 + gain * edge / (1.0 + relative * relative);
    sum[i] += vec4(d.x * keep_luma * max(boost, 0.0), d.yz * keep_chroma, 0.0);
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let i = id.y * params.size.x + id.x;
    let t = sum[i] + current[i];
    let rgb = unstabilize(vec3(t.x - t.z + t.y, t.x + t.z, t.x - t.z - t.y));
    textureStore(target_image, id.xy, vec4(rgb, 1.0));
}

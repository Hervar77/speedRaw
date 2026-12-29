// Corresponds to `resample` in cpu.rs.

struct Params {
    // Row by row, the third row is the denominator.
    matrix: array<vec4<f32>, 3>,
    origin: vec2<u32>,
    region: vec2<u32>,
    source: vec2<u32>,
    output: vec2<u32>,
    grid: vec2<u32>,
    step: f32,
    cubic: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_image: texture_storage_2d<rgba16float, write>;
// Per node: red xy, green xy | blue xy, brightness, unused.
@group(0) @binding(3) var<storage, read> grid: array<array<vec4<f32>, 2>>;

fn area(pos: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let lo = max(pos - size * 0.5, vec2(0.0));
    let hi = min(pos + size * 0.5, vec2<f32>(params.region));
    let first = vec2<u32>(lo);
    let end = clamp(vec2<u32>(ceil(hi)), first + 1u, params.region);
    var sum = vec3(0.0);
    var total = 0.0;
    for (var y = first.y; y < end.y; y++) {
        let wy = max(min(hi.y, f32(y) + 1.0) - max(lo.y, f32(y)), 1e-6);
        for (var x = first.x; x < end.x; x++) {
            let w = wy * max(min(hi.x, f32(x) + 1.0) - max(lo.x, f32(x)), 1e-6);
            sum += textureLoad(source, params.origin + vec2(x, y), 0).rgb * w;
            total += w;
        }
    }
    return sum / total;
}

fn catmull_rom(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4(-t3 + 2.0 * t2 - t, 3.0 * t3 - 5.0 * t2 + 2.0, -3.0 * t3 + 4.0 * t2 + t, t3 - t2);
}

fn cubic(pos: vec2<f32>) -> vec3<f32> {
    let p = pos - 0.5 + vec2<f32>(params.origin);
    let base = floor(p);
    let wx = catmull_rom(p.x - base.x);
    let wy = catmull_rom(p.y - base.y);
    let last = vec2<i32>(params.source) - 1;
    var sum = vec3(0.0);
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let q = clamp(vec2<i32>(base) + vec2(i, j) - 1, vec2(0), last);
            sum += textureLoad(source, q, 0).rgb * wx[i] * wy[j];
        }
    }
    return sum;
}

fn sample(at: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let pos = clamp(at, vec2(0.5), vec2<f32>(params.region) - 0.5);
    if params.cubic != 0u {
        return cubic(pos);
    }
    return area(pos, size);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.output) {
        return;
    }
    let out = vec3(vec2<f32>(id.xy) + 0.5, 1.0);
    let m = params.matrix;
    let w = max(dot(m[2].xyz, out), 1e-3);
    let pos = vec2(dot(m[0].xyz, out), dot(m[1].xyz, out)) / w;
    if any(pos < vec2(-1.0)) || any(pos > vec2<f32>(params.region) + 1.0) {
        textureStore(target_image, id.xy, vec4(0.0, 0.0, 0.0, 1.0));
        return;
    }
    let size = max(vec2(
        length((m[0].xy - pos.x * m[2].xy) / w),
        length((m[1].xy - pos.y * m[2].xy) / w),
    ), vec2(1.0));
    var rgb: vec3<f32>;
    if params.grid.x == 0u {
        rgb = sample(pos, size);
    } else {
        let g = clamp(pos / params.step, vec2(0.0), vec2<f32>(params.grid - 1u));
        let cell = min(vec2<u32>(g), params.grid - 2u);
        let f = g - vec2<f32>(cell);
        let i = cell.y * params.grid.x + cell.x;
        let below = i + params.grid.x;
        var node: array<vec4<f32>, 2>;
        for (var k = 0; k < 2; k++) {
            let top = grid[i][k] + (grid[i + 1u][k] - grid[i][k]) * f.x;
            let bottom = grid[below][k] + (grid[below + 1u][k] - grid[below][k]) * f.x;
            node[k] = top + (bottom - top) * f.y;
        }
        rgb = vec3(sample(node[0].xy, size).r, sample(node[0].zw, size).g, sample(node[1].xy, size).b) * node[1].z;
    }
    textureStore(target_image, id.xy, vec4(rgb, 1.0));
}

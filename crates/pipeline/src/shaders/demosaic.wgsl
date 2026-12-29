// Corresponds to `demosaic` in cpu.rs.

struct Params {
    size: vec2<i32>,
    cfa_size: u32,
    pad: u32,
    white_balance: vec4<f32>,
    // 36 colors, four per vector.
    colors: array<vec4<u32>, 9>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_image: texture_storage_2d<rgba16float, write>;

fn color(p: vec2<i32>) -> u32 {
    let q = vec2<u32>(p) % params.cfa_size;
    let i = q.y * params.cfa_size + q.x;
    return params.colors[i / 4u][i % 4u];
}

fn balanced(p: vec2<i32>) -> f32 {
    return min(textureLoad(source, p, 0).r * params.white_balance[color(p)], 1.0);
}

fn at(p: vec2<i32>, dx: i32, dy: i32) -> f32 {
    let last = params.size - 1;
    let q = abs(p + vec2(dx, dy));
    return balanced(select(q, 2 * last - q, q > last));
}

fn bayer(p: vec2<i32>) -> vec3<f32> {
    let center = at(p, 0, 0);
    let far_h = at(p, -2, 0) + at(p, 2, 0);
    let far_v = at(p, 0, -2) + at(p, 0, 2);
    let near_h = at(p, -1, 0) + at(p, 1, 0);
    let near_v = at(p, 0, -1) + at(p, 0, 1);
    let diagonal = at(p, -1, -1) + at(p, 1, -1) + at(p, -1, 1) + at(p, 1, 1);

    let own = color(p);
    var rgb = vec3(0.0);
    rgb[own] = center;
    if own == 1u {
        let side = color(p + vec2(1, 0));
        rgb[side] = (5.0 * center + 4.0 * near_h - far_h - diagonal + 0.5 * far_v) / 8.0;
        rgb[2u - side] = (5.0 * center + 4.0 * near_v - far_v - diagonal + 0.5 * far_h) / 8.0;
    } else {
        rgb[1] = (4.0 * center + 2.0 * (near_h + near_v) - far_h - far_v) / 8.0;
        rgb[2u - own] = (6.0 * center + 2.0 * diagonal - 1.5 * (far_h + far_v)) / 8.0;
    }
    return rgb;
}

fn xtrans(p: vec2<i32>) -> vec3<f32> {
    let start = clamp(p - 2, vec2(0), params.size - 5);
    var sum = vec3(0.0);
    var weights = vec3(0.0);
    for (var y = 0; y < 5; y++) {
        for (var x = 0; x < 5; x++) {
            let s = start + vec2(x, y);
            let d = vec2<f32>(s - p);
            let weight = 1.0 / max(dot(d, d), 0.25);
            let c = color(s);
            sum[c] += balanced(s) * weight;
            weights[c] += weight;
        }
    }
    var rgb = sum / weights;
    rgb[color(p)] = balanced(p);
    return rgb;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = vec2<i32>(id.xy);
    if any(p >= params.size) {
        return;
    }
    var rgb: vec3<f32>;
    if params.cfa_size == 2u {
        rgb = bayer(p);
    } else {
        rgb = xtrans(p);
    }
    textureStore(target_image, p, vec4(rgb, 1.0));
}

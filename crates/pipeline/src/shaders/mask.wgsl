// Corresponds to `evaluate` in mask.rs.

struct Shape {
    kind: u32,
    combine: u32,
    inverted: u32,
    raster: u32,
    a: vec4<f32>,
    b: vec4<f32>,
}

struct Params {
    matrix: array<vec4<f32>, 3>,
    to_display: array<vec4<f32>, 3>,
    luma_camera: vec4<f32>,
    origin: vec2<u32>,
    size: vec2<u32>,
    raster: vec2<u32>,
    base_gain: f32,
    window: i32,
    count: u32,
    stride: u32,
    pad: vec2<u32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> shapes: array<Shape>;
@group(0) @binding(3) var<storage, read> ranges: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read> raster: array<u32>;
@group(0) @binding(5) var<storage, read_write> weights: array<u32>;

const RASTER_EDGE: f32 = 2048.0;

fn apply(m: array<vec4<f32>, 3>, v: vec3<f32>) -> vec3<f32> {
    return vec3(dot(m[0].xyz, v), dot(m[1].xyz, v), dot(m[2].xyz, v));
}

fn painted(i: u32) -> f32 {
    return f32((raster[i / 2u] >> ((i % 2u) * 16u)) & 0xFFFFu) / 65535.0;
}

fn brightness(luma: f32) -> f32 {
    var x = max(luma, 0.0);
    let gain = params.base_gain;
    if gain > 0.0 {
        x = gain * x * (1.0 + x / gain) / (1.0 + gain * x);
    }
    x = min(x, 1.0);
    if x <= 0.0031308 {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn chroma(c: vec3<f32>) -> vec2<f32> {
    let sum = vec3(
        dot(c, vec3(0.41222146, 0.53633255, 0.051445995)),
        dot(c, vec3(0.2119035, 0.6806995, 0.10739696)),
        dot(c, vec3(0.08830246, 0.28171885, 0.6299787)),
    );
    let lms = sign(sum) * pow(abs(sum), vec3(1.0 / 3.0));
    let l = max(dot(lms, vec3(0.21045426, 0.7936178, -0.004072047)), 0.2);
    let a = dot(lms, vec3(1.9779985, -2.4285922, 0.4505937));
    let b = dot(lms, vec3(0.025904037, 0.78277177, -0.80867577));
    return vec2(a, b) / l;
}

fn strength(shape: Shape, p: vec2<f32>, light: f32, tint: vec2<f32>) -> f32 {
    let a = shape.a;
    let b = shape.b;
    switch shape.kind {
        case 0u: {
            let at = clamp(p * RASTER_EDGE - 0.5, vec2(0.0), vec2<f32>(params.raster) - 1.0);
            let p0 = vec2<u32>(at);
            let p1 = min(p0 + 1u, params.raster - 1u);
            let f = at - vec2<f32>(p0);
            let w = params.raster.x;
            let top = shape.raster + p0.y * w;
            let bottom = shape.raster + p1.y * w;
            return mix(
                mix(painted(top + p0.x), painted(top + p1.x), f.x),
                mix(painted(bottom + p0.x), painted(bottom + p1.x), f.x),
                f.y,
            );
        }
        case 1u: {
            return 1.0 - smoothstep(0.0, 1.0, dot(p - a.xy, a.zw));
        }
        case 2u: {
            let d = p - a.xy;
            let q = vec2(d.x * b.x + d.y * b.y, d.y * b.x - d.x * b.y) * a.zw;
            return 1.0 - smoothstep(b.z, 1.0, length(q));
        }
        case 3u: {
            return smoothstep(a.x - a.z, a.x, light) * (1.0 - smoothstep(a.y, a.y + a.z, light));
        }
        case 4u: {
            return 1.0 - smoothstep(a.z * 0.5, a.z, length(tint - a.xy));
        }
        default: {
            return 0.0;
        }
    }
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let at = vec2<i32>(params.origin + id.xy);
    let position = apply(params.matrix, vec3(vec2<f32>(at) + 0.5, 1.0));
    let place = position.xy / max(position.z, 1e-3);
    let last = vec2<i32>(textureDimensions(source)) - 1;
    var sum = vec3(0.0);
    for (var y = -params.window; y <= params.window; y++) {
        for (var x = -params.window; x <= params.window; x++) {
            sum += textureLoad(source, clamp(at + vec2(x, y), vec2(0), last), 0).rgb;
        }
    }
    let side = f32(2 * params.window + 1);
    sum /= side * side;
    let light = brightness(dot(sum, params.luma_camera.xyz));
    let tint = chroma(apply(params.to_display, sum));

    let index = (id.y * params.size.x + id.x) * params.stride / 2u;
    var word = 0u;
    for (var m = 0u; m < params.stride; m++) {
        var packed = 0u;
        if m < params.count {
            var value = 0.0;
            for (var i = ranges[m].x; i < ranges[m].y; i++) {
                let shape = shapes[i];
                var s = strength(shape, place, light, tint);
                if shape.inverted != 0u {
                    s = 1.0 - s;
                }
                if shape.combine == 0u {
                    value = value + s - value * s;
                } else if shape.combine == 1u {
                    value *= 1.0 - s;
                } else {
                    value *= s;
                }
            }
            if ranges[m].z != 0u {
                value = 1.0 - value;
            }
            packed = u32(clamp(value, 0.0, 1.0) * 65535.0 + 0.5);
        }
        if m % 2u == 0u {
            word = packed;
        } else {
            weights[index + m / 2u] = word | (packed << 16u);
        }
    }
}

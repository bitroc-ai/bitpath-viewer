struct Params {
    image: vec4<f32>,
    center: f32,
    width: f32,
    first: f32,
    maximum: f32,
    entries: u32,
    voi_function: u32,
    invert: u32,
    srgb_target: u32,
}

@group(0) @binding(0) var pixels: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> lut: array<u32>;
@group(0) @binding(2) var<uniform> params: Params;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Vertex {
    let coord = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4<f32>(coord * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), coord);
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    let uv = mix(params.image.xy, params.image.zw, input.uv);
    let dims = vec2<i32>(textureDimensions(pixels));
    let at = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), dims - 1);
    let value = textureLoad(pixels, at, 0).r;
    // Non-finite samples are reserved for pixel padding or invalid input.
    if (bitcast<u32>(value) & 0x7f800000u) == 0x7f800000u {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    var y: f32;
    switch params.voi_function {
        case 1u: { y = (value - params.center) / params.width + 0.5; }
        case 2u: { y = 1.0 / (1.0 + exp(-4.0 * (value - params.center) / params.width)); }
        case 3u: {
            let index = u32(clamp(round(value - params.first), 0.0, f32(params.entries - 1u)));
            y = f32(lut[index]) / params.maximum;
        }
        default: {
            let diff = value - (params.center - 0.5);
            if params.width <= 1.0 {
                y = select(0.0, 1.0, diff > 0.0);
            } else {
                y = diff / (params.width - 1.0) + 0.5;
            }
        }
    }
    y = clamp(y, 0.0, 1.0);
    if params.invert != 0u { y = 1.0 - y; }
    if params.srgb_target != 0u {
        y = select(y / 12.92, pow((y + 0.055) / 1.055, 2.4), y > 0.04045);
    }
    return vec4<f32>(y, y, y, 1.0);
}

// Vectors are in acquisition voxel coordinates. Ray distance and slab thickness are in mm.
struct Params {
    origin: vec4<f32>,
    horizontal: vec4<f32>,
    vertical: vec4<f32>,
    ray: vec4<f32>, // voxel direction per mm, sampling step in mm
    window: vec4<f32>, // centre, width, surface or transfer threshold
    draw: vec4<f32>, // mode, slab thickness, clip plane depth in mm, opacity per mm
    flags: vec4<f32>, // inverted, sRGB target, reserved, VOI function
}

@group(0) @binding(0) var volume: texture_3d<f32>;
@group(0) @binding(2) var maxima: texture_3d<f32>;
@group(0) @binding(1) var<uniform> p: Params;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Vertex {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4<f32>(uv * vec2<f32>(2., -2.) + vec2<f32>(-1., 1.), 0., 1.), uv);
}

fn valid(value: f32) -> bool {
    return (bitcast<u32>(value) & 0x7f800000u) != 0x7f800000u;
}

// Ignore padding when interpolating. An entirely padded neighbourhood remains invalid.
fn sample_at(voxel: vec3<f32>) -> f32 {
    let last = vec3<i32>(textureDimensions(volume)) - 1;
    if any(voxel < vec3<f32>(-0.001)) || any(voxel > vec3<f32>(last) + 0.001) {
        return bitcast<f32>(0x7fc00000u);
    }
    let position = clamp(voxel, vec3<f32>(0.), vec3<f32>(last));
    let base = vec3<i32>(position);
    let fraction = fract(position);
    var sum = 0.;
    var weight = 0.;
    for (var i = 0u; i < 8u; i++) {
        let corner = vec3<i32>(vec3<u32>(i & 1u, (i >> 1u) & 1u, i >> 2u));
        let factors = mix(1. - fraction, fraction, vec3<f32>(corner));
        let value = textureLoad(volume, min(last, base + corner), 0).r;
        if valid(value) {
            let contribution = factors.x * factors.y * factors.z;
            sum += contribution * value;
            weight += contribution;
        }
    }
    if weight < 0.0001 { return bitcast<f32>(0x7fc00000u); }
    return sum / weight;
}

fn gray(value: f32) -> f32 {
    let width = max(p.window.y, 0.001);
    let difference = value - p.window.x;
    var intensity = clamp(difference / width + 0.5, 0., 1.);
    if p.flags.w == 0. {
        let offset = difference + 0.5;
        if width <= 1. {
            intensity = select(0., 1., offset > 0.);
        } else {
            intensity = clamp(offset / (width - 1.) + 0.5, 0., 1.);
        }
    }
    if p.flags.w == 2. { intensity = 1. / (1. + exp(-4. * difference / width)); }
    return select(intensity, 1. - intensity, p.flags.x != 0.);
}

fn output(color: vec3<f32>) -> vec4<f32> {
    var rgb = clamp(color, vec3<f32>(0.), vec3<f32>(1.));
    if p.flags.y != 0. {
        rgb = select(rgb / 12.92, pow((rgb + 0.055) / 1.055, vec3<f32>(2.4)), rgb > vec3<f32>(0.04045));
    }
    return vec4<f32>(rgb, 1.);
}

fn interval(origin: vec3<f32>, ray: vec3<f32>) -> vec2<f32> {
    let last = vec3<f32>(textureDimensions(volume)) - 1.;
    let parallel = abs(ray) < vec3<f32>(1e-10);
    if any(parallel & ((origin < vec3<f32>(0.)) | (origin > last))) {
        return vec2<f32>(1., 0.);
    }
    let safe_ray = select(ray, vec3<f32>(1e-10), parallel);
    let t0 = -origin / safe_ray;
    let t1 = (last - origin) / safe_ray;
    let near = select(min(t0, t1), vec3<f32>(-1e20), parallel);
    let far = select(max(t0, t1), vec3<f32>(1e20), parallel);
    let enter = max(max(near.x, near.y), near.z);
    let leave = min(min(far.x, far.y), far.z);
    return vec2<f32>(max(enter, p.draw.z), leave);
}

fn surface_color(origin: vec3<f32>, ray: vec3<f32>, bounds: vec2<f32>, t: f32, step_size: f32) -> vec3<f32> {
    var low = max(bounds.x, t - step_size);
    var high = t;
    for (var k = 0; k < 5; k++) {
        let mid = (low + high) * 0.5;
        let value = sample_at(origin + ray * mid);
        if valid(value) && value >= p.window.z { high = mid; } else { low = mid; }
    }
    let hit = origin + ray * high;
    let du = normalize(p.horizontal.xyz) * p.horizontal.w;
    let dv = normalize(p.vertical.xyz) * p.vertical.w;
    let gradient = vec3<f32>(
        sample_at(hit + du) - sample_at(hit - du),
        sample_at(hit + dv) - sample_at(hit - dv),
        sample_at(hit + ray) - sample_at(hit - ray)
    );
    var normal = vec3<f32>(0., 0., 1.);
    if valid(dot(gradient, gradient)) && length(gradient) > 0.001 {
        normal = normalize(vec3<f32>(-gradient.xy, abs(gradient.z)));
    }
    let light = normalize(vec3<f32>(-0.45, -0.6, 0.8));
    let diffuse = max(0., dot(normal, light));
    let specular = pow(max(0., dot(normal, normalize(light + vec3<f32>(0., 0., 1.)))), 18.);
    let depth = 1. - 0.24 * clamp((high - bounds.x) / max(1., bounds.y - bounds.x), 0., 1.);
    return vec3<f32>(0.98, 0.88, 0.76) * depth * (0.26 + 0.68 * diffuse) + vec3<f32>(0.13 * specular);
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    let origin = p.origin.xyz + p.horizontal.xyz * (input.uv.x - 0.5) + p.vertical.xyz * (input.uv.y - 0.5);
    let mode = u32(p.draw.x);
    let ray = p.ray.xyz;
    if mode == 0u {
        let value = sample_at(origin);
        if valid(value) { return output(vec3<f32>(gray(value))); }
        return output(vec3<f32>(0.));
    }

    var bounds = vec2<f32>(-0.5, 0.5) * p.draw.y;
    var step_size = p.ray.w;
    if mode >= 4u {
        bounds = interval(origin, ray);
        step_size = max(step_size, (bounds.y - bounds.x) / 2047.);
    } else {
        // Include the slab centre and both boundaries for symmetric projections.
        let pairs = clamp(ceil(p.draw.y / (2. * step_size)), 1., 1023.);
        step_size = p.draw.y / (2. * pairs);
    }
    var count = 0.;
    var signal = 0.;
    var color = vec3<f32>(0.);
    var opacity = 0.;
    for (var i = 0u; i < 2048u; i++) {
        let t = bounds.x + f32(i) * step_size;
        if t > bounds.y + 0.0001 { break; }
        let voxel = origin + t * ray;
        if mode >= 4u {
            let brick = clamp(vec3<i32>(floor(voxel / 8.)), vec3<i32>(0), vec3<i32>(textureDimensions(maxima)) - 1);
            let bound = textureLoad(maxima, brick, 0).r;
            // Keep a small rounding margin for the normalized trilinear sum.
            if bound < p.window.z - max(abs(p.window.z), 1.) * 0.00001 {
                let edge = vec3<f32>(brick * 8) + select(vec3<f32>(0.), vec3<f32>(8.), ray > vec3<f32>(0.));
                let exit = select((edge - voxel) / ray, vec3<f32>(1e20), abs(ray) < vec3<f32>(1e-10));
                let distance = min(exit.x, min(exit.y, exit.z));
                // Resume on the original step lattice, conservatively at or before the boundary.
                i += u32(clamp(floor(distance / step_size) - 1., 0., 2048.));
                continue;
            }
        }
        let value = sample_at(voxel);
        if !valid(value) { continue; }
        if mode < 4u {
            switch mode {
                case 1u: { signal = select(max(signal, value), value, count == 0.); }
                case 2u: { signal = select(min(signal, value), value, count == 0.); }
                default: { signal += value; }
            }
            count += 1.;
            continue;
        }
        if value < p.window.z { continue; }
        if mode == 4u { return output(surface_color(origin, ray, bounds, t, step_size)); }

        let intensity = clamp((value - p.window.z) / max(1., p.window.y), 0., 1.);
        let absorption = 1. - exp(-step_size * p.draw.w * (0.1 + intensity));
        let contribution = (1. - opacity) * absorption;
        color += contribution * mix(vec3<f32>(0.58, 0.25, 0.17), vec3<f32>(1., 0.96, 0.86), intensity);
        opacity += contribution;
        if opacity > 0.985 { break; }
    }
    if mode >= 4u { return output(color); }
    if count == 0. { return output(vec3<f32>(0.)); }
    if mode == 3u { signal /= count; }
    return output(vec3<f32>(gray(signal)));
}

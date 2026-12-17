struct Screen {
    size_points: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

// Vertex colors arrive as unorm8x4 sRGB (gamma) values with premultiplied alpha.
@vertex
fn vs_main(
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
) -> VsOut {
    var out: VsOut;
    out.position = vec4<f32>(
        2.0 * pos.x / screen.size_points.x - 1.0,
        1.0 - 2.0 * pos.y / screen.size_points.y,
        0.0,
        1.0,
    );
    out.uv = uv;
    out.color = color;
    return out;
}

fn gamma_from_linear(c: vec3<f32>) -> vec3<f32> {
    let lower = c * 12.92;
    let higher = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(higher, lower, c < vec3<f32>(0.0031308));
}

fn linear_from_gamma(c: vec3<f32>) -> vec3<f32> {
    let lower = c / 12.92;
    let higher = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(higher, lower, c < vec3<f32>(0.04045));
}

// The texture is Rgba8UnormSrgb, so sampling decodes it; egui blends in gamma space, so encode it back.
fn shade(in: VsOut) -> vec4<f32> {
    let texel = textureSample(tex, samp, in.uv);
    return in.color * vec4<f32>(gamma_from_linear(texel.rgb), texel.a);
}

// Target format without an sRGB encode (Bgra8Unorm and friends): write the gamma value as is.
@fragment
fn fs_gamma(in: VsOut) -> @location(0) vec4<f32> {
    return shade(in);
}

// Target format with an sRGB encode (Bgra8UnormSrgb): hand it the linear value.
@fragment
fn fs_linear(in: VsOut) -> @location(0) vec4<f32> {
    let c = shade(in);
    return vec4<f32>(linear_from_gamma(c.rgb), c.a);
}

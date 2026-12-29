// Yantra present pass: resolves the offscreen frame (3D + HUD) with a compact
// FXAA edge pass, a gentle saturation lift and a soft cinematic vignette, then
// writes it to the swapchain (or to the capture texture for PNG readback).

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn src(uv: vec2<f32>) -> vec3<f32> {
    let c = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
    return textureSampleLevel(src_tex, src_sampler, c, 0.0).rgb;
}

// Perceptual luma (values are linear light; sqrt approximates display gamma).
fn luma(c: vec3<f32>) -> f32 {
    return dot(sqrt(max(c, vec3<f32>(0.0))), vec3<f32>(0.299, 0.587, 0.114));
}

// Compact FXAA: edge direction from the 4 diagonal neighbours, then a short
// blend along that direction, falling back to the tighter blend when the
// result would overshoot the local luma range.
fn fxaa(uv: vec2<f32>, texel: vec2<f32>) -> vec3<f32> {
    let cM = src(uv);
    let cNW = src(uv + vec2<f32>(-1.0, -1.0) * texel);
    let cNE = src(uv + vec2<f32>(1.0, -1.0) * texel);
    let cSW = src(uv + vec2<f32>(-1.0, 1.0) * texel);
    let cSE = src(uv + vec2<f32>(1.0, 1.0) * texel);
    let lM = luma(cM);
    let lNW = luma(cNW);
    let lNE = luma(cNE);
    let lSW = luma(cSW);
    let lSE = luma(cSE);
    let lMin = min(lM, min(min(lNW, lNE), min(lSW, lSE)));
    let lMax = max(lM, max(max(lNW, lNE), max(lSW, lSE)));
    // Flat region: keep the original sample untouched.
    if (lMax - lMin < max(0.045, lMax * 0.12)) {
        return cM;
    }
    let dir = vec2<f32>(
        -((lNW + lNE) - (lSW + lSE)),
        ((lNW + lSW) - (lNE + lSE)),
    );
    let dirReduce = max((lNW + lNE + lSW + lSE) * 0.03125, 0.0078125);
    let rcpDirMin = 1.0 / (min(abs(dir.x), abs(dir.y)) + dirReduce);
    let d = clamp(dir * rcpDirMin, vec2<f32>(-8.0), vec2<f32>(8.0)) * texel;
    let rgbA = 0.5 * (src(uv + d * (1.0 / 3.0 - 0.5)) + src(uv + d * (2.0 / 3.0 - 0.5)));
    let rgbB = rgbA * 0.5 + 0.25 * (src(uv + d * -0.5) + src(uv + d * 0.5));
    let lB = luma(rgbB);
    if (lB < lMin || lB > lMax) {
        return rgbA;
    }
    return rgbB;
}

fn post(uv: vec2<f32>) -> vec3<f32> {
    let dims = vec2<f32>(textureDimensions(src_tex));
    let texel = 1.0 / max(dims, vec2<f32>(1.0));
    var c = fxaa(uv, texel);
    // Gentle saturation lift.
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    c = max(mix(vec3<f32>(l), c, 1.08), vec3<f32>(0.0));
    // Soft cinematic vignette (stronger in the corners, untouched in the centre).
    let d = length(uv - vec2<f32>(0.5));
    let vig = 1.0 - 0.24 * smoothstep(0.32, 0.82, d);
    return c * vig;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(post(in.uv), 1.0);
}

// Used when the swapchain format is not sRGB: encode linear -> sRGB manually.
@fragment
fn fs_gamma(in: VsOut) -> @location(0) vec4<f32> {
    let c = max(post(in.uv), vec3<f32>(0.0));
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    let enc = select(hi, lo, c <= vec3<f32>(0.0031308));
    return vec4<f32>(enc, 1.0);
}

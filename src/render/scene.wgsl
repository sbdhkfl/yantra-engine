// Yantra main scene shader: procedural sky, PBR-lite opaque geometry with
// directional sun, PCF shadow map, hemisphere ambient, height-independent
// exponential fog, ACES tonemapping and stylised animated water.

struct SceneUniform {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,       // xyz, w = time
    sun_dir: vec4<f32>,       // xyz = direction towards sun, w = intensity
    sun_color: vec4<f32>,     // rgb, w = night factor
    ambient_sky: vec4<f32>,   // rgb, w = cloud cover
    ambient_ground: vec4<f32>,// rgb, w = fog density
    sky_top: vec4<f32>,       // rgb, w = exposure
    sky_horizon: vec4<f32>,   // rgb
    sky_ground: vec4<f32>,    // rgb
    fog_color: vec4<f32>,     // rgb, w = shadow strength
    water_color: vec4<f32>,   // rgb, w = shadow texel size (uv)
    misc: vec4<f32>,          // x = ambient intensity, y = aspect, z = shadow map texel, w = unused
    light_pos: array<vec4<f32>, 16>, // xyz = world position, w = radius
    light_col: array<vec4<f32>, 16>, // rgb = colour * intensity
    light_meta: vec4<f32>,    // x = active light count
};

struct DrawUniform {
    model: mat4x4<f32>,
    tint: vec4<f32>,
    emissive: vec4<f32>,   // rgb, w = strength
    params: vec4<f32>,     // uv_scale.x, uv_scale.y, roughness, metallic
    flags: vec4<f32>,      // x = water, y = unlit, z/w spare
};

@group(0) @binding(0) var<uniform> scene: SceneUniform;
@group(0) @binding(1) var shadow_tex: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(0) var<uniform> draw: DrawUniform;
@group(2) @binding(0) var albedo_tex: texture_2d<f32>;
@group(2) @binding(1) var albedo_sampler: sampler;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) shadow_pos: vec4<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var out: VsOut;
    let world = draw.model * vec4<f32>(v.pos, 1.0);
    out.clip = scene.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = normalize((draw.model * vec4<f32>(v.normal, 0.0)).xyz);
    out.uv = v.uv * draw.params.xy;
    out.color = v.color;
    out.shadow_pos = scene.light_view_proj * world;
    return out;
}

fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_shadow(light_pos: vec4<f32>) -> f32 {
    let ndc = light_pos.xyz / light_pos.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let texel = scene.misc.z;
    let inside = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0) * step(ndc.z, 1.0);
    var sum = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let off = vec2<f32>(f32(x), f32(y)) * texel;
            sum += textureSampleCompareLevel(shadow_tex, shadow_sampler, clamp(uv + off, vec2<f32>(0.0), vec2<f32>(1.0)), ndc.z - 0.0016);
        }
    }
    return select(1.0, sum / 9.0, inside > 0.5);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let tex = textureSample(albedo_tex, albedo_sampler, in.uv);
    let mask = in.color.a;
    let base_rgb = in.color.rgb * tex.rgb * mix(vec3<f32>(1.0), draw.tint.rgb, mask);
    let sun_dir = normalize(scene.sun_dir.xyz);
    let n = normalize(in.normal);
    let view_dir = normalize(scene.cam_pos.xyz - in.world_pos);
    let night = scene.sun_color.w;
    var color = vec3<f32>(0.0);

    if (draw.flags.y > 0.5) {
        // Unlit / emissive-only geometry.
        color = base_rgb + draw.emissive.rgb * draw.emissive.w * (0.45 + night * 2.1);
    } else if (draw.flags.x > 0.5) {
        // Stylised river water.
        let t = scene.cam_pos.w;
        let p = in.world_pos.xz;
        let wave_a = sin(p.x * 0.32 + t * 1.25) + sin(p.y * 0.41 - t * 0.85 + p.x * 0.07);
        let wave_b = sin((p.x + p.y) * 0.72 + t * 2.0);
        let ripple = vec2<f32>(
            cos(p.x * 0.32 + t * 1.25) * 0.32 + cos((p.x + p.y) * 0.72 + t * 2.0) * 0.14,
            cos(p.y * 0.41 - t * 0.85 + p.x * 0.07) * 0.32 + cos((p.x + p.y) * 0.72 + t * 2.0) * 0.14
        );
        let wn = normalize(vec3<f32>(ripple.x, 1.0, ripple.y));
        let fresnel = pow(1.0 - clamp(dot(wn, view_dir), 0.0, 1.0), 3.0);
        let refl = mix(scene.sky_horizon.rgb, scene.sky_top.rgb, 0.30);
        let deep = scene.water_color.rgb * scene.water_color.rgb * 2.2;
        let spec = pow(max(dot(wn, normalize(sun_dir + view_dir)), 0.0), 110.0) * scene.sun_dir.w;
        color = mix(deep, refl, clamp(0.10 + fresnel * 0.72 + wave_a * 0.025, 0.0, 0.9));
        color += scene.sun_color.rgb * spec * 1.25;
        color += vec3<f32>(0.025, 0.035, 0.035) * wave_b;
        color *= 1.0 - 0.55 * night;
    } else {
        let shadow = sample_shadow(in.shadow_pos);
        let shadow_factor = mix(1.0, shadow, scene.fog_color.w);
        let ndl = max(dot(n, sun_dir), 0.0);
        let sun = scene.sun_color.rgb * scene.sun_dir.w * ndl * shadow_factor;
        let hemi = mix(scene.ambient_ground.rgb, scene.ambient_sky.rgb, n.y * 0.5 + 0.5);
        // Subtle warm bounce from below on vertical surfaces.
        let bounce = vec3<f32>(0.10, 0.075, 0.05) * (1.0 - abs(n.y)) * (1.0 - night);
        let ambient = hemi * scene.misc.x + bounce;
        let rough = clamp(draw.params.z, 0.04, 1.0);
        let shininess = mix(140.0, 6.0, rough);
        let hvec = normalize(sun_dir + view_dir);
        let spec_power = pow(max(dot(n, hvec), 0.0), shininess);
        let spec_strength = (1.0 - rough) * (1.0 - rough) * (0.25 + 0.65 * draw.params.w);
        let spec = scene.sun_color.rgb * spec_power * spec_strength * shadow_factor * scene.sun_dir.w * 0.55 * step(0.001, ndl);
        color = base_rgb * (sun + ambient) + spec;
        let emis = draw.emissive.rgb * draw.emissive.w * (0.28 + night * 1.85);
        color += emis;

        // Dynamic point lights (unshadowed, smooth fade to zero at radius).
        let lcount = i32(scene.light_meta.x);
        if (lcount > 0) {
            var pl = vec3<f32>(0.0);
            for (var li = 0; li < 16; li = li + 1) {
                if (li >= lcount) {
                    break;
                }
                let lp = scene.light_pos[li];
                let to_l = lp.xyz - in.world_pos;
                let d2 = dot(to_l, to_l);
                let r = max(lp.w, 0.05);
                if (d2 < r * r) {
                    let dist = sqrt(d2);
                    let ldir = to_l / max(dist, 0.0001);
                    let win = clamp(1.0 - dist / r, 0.0, 1.0);
                    let att = win * win / (1.0 + 0.55 * d2);
                    let nl = max(dot(n, ldir), 0.0);
                    pl += scene.light_col[li].rgb * (att * nl * 2.2);
                }
            }
            color += base_rgb * pl;
        }
    }

    let dist = length(scene.cam_pos.xyz - in.world_pos);
    let fog = 1.0 - exp(-dist * scene.ambient_ground.w);
    color = mix(color, scene.fog_color.rgb, clamp(fog, 0.0, 0.94));
    color *= scene.sky_top.w;
    color = aces(color);
    // Alpha comes from DrawCall::alpha (flags.z); 1.0 for every opaque draw.
    return vec4<f32>(color, draw.flags.z);
}

// ---------------------------------------------------------------------------
// Procedural sky (fullscreen triangle)
// ---------------------------------------------------------------------------

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vi: u32) -> SkyOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: SkyOut;
    out.clip = vec4<f32>(x, y, 1.0, 1.0);
    out.ndc = vec2<f32>(x, y);
    return out;
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 4; i = i + 1) {
        v += amp * noise2(p);
        p = p * 2.03 + vec2<f32>(17.1, 9.2);
        amp *= 0.5;
    }
    return v;
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let near_p = scene.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far_p = scene.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let dir = normalize(far_p.xyz / far_p.w - near_p.xyz / near_p.w);
    let sun = normalize(scene.sun_dir.xyz);
    let h = dir.y;
    let night = scene.sun_color.w;

    var col = mix(scene.sky_horizon.rgb, scene.sky_top.rgb, pow(clamp(h * 1.15, 0.0, 1.0), 0.42));
    if (h < 0.0) {
        col = mix(scene.sky_horizon.rgb, scene.sky_ground.rgb, clamp(-h * 6.0, 0.0, 1.0));
    }

    let sd = max(dot(dir, sun), 0.0);
    col += scene.sun_color.rgb * (pow(sd, 6.0) * 0.20 + pow(sd, 48.0) * 0.40) * scene.sun_dir.w * 0.35;
    col += scene.sun_color.rgb * smoothstep(0.9992, 0.9998, sd) * 7.0 * scene.sun_dir.w;

    // Stars at night.
    if (night > 0.05 && h > 0.0) {
        let sp = dir.xz / (h + 0.25) * 110.0;
        let cell = floor(sp);
        let star = hash21(cell);
        let twinkle = 0.65 + 0.35 * sin(scene.cam_pos.w * 2.2 + star * 60.0);
        col += vec3<f32>(0.82, 0.88, 1.0) * smoothstep(0.9965, 1.0, star) * night * twinkle * smoothstep(0.0, 0.15, h);
    }

    // Clouds (two parallax layers).
    if (h > 0.012) {
        let t = scene.cam_pos.w;
        let cp = dir.xz / (h + 0.16);
        let n1 = fbm(cp * 0.85 + vec2<f32>(t * 0.006, t * 0.0025));
        let n2 = fbm(cp * 2.1 + vec2<f32>(-t * 0.010, t * 0.004) + vec2<f32>(4.7, 1.3));
        let density = n1 * 0.72 + n2 * 0.28;
        let cover = scene.ambient_sky.w;
        let c = smoothstep(1.02 - cover, 1.30 - cover * 0.55, density);
        let lit_var = smoothstep(0.35, 0.85, density + 0.12 * sd);
        let day_lit = mix(scene.fog_color.rgb * 0.80, vec3<f32>(1.18, 1.06, 0.94) * (0.62 + 0.38 * scene.sun_dir.w * 0.42), lit_var);
        let day_shadow = mix(scene.sky_top.rgb * 0.85, scene.fog_color.rgb * 0.62, 0.55);
        var cloud_col = mix(day_shadow, day_lit, smoothstep(0.25, 0.75, density));
        cloud_col += scene.sun_color.rgb * pow(sd, 5.0) * 0.40 * (1.0 - night);
        cloud_col = mix(cloud_col, vec3<f32>(0.045, 0.06, 0.12), night * 0.88);
        let horizon_fade = smoothstep(0.012, 0.12, h);
        col = mix(col, cloud_col, c * 0.72 * horizon_fade);
    }

    // Horizon haze.
    let haze = exp(-max(h, 0.0) * 12.0) * 0.42;
    col = mix(col, scene.fog_color.rgb, haze);

    col *= scene.sky_top.w;
    col = aces(col);
    return vec4<f32>(col, 1.0);
}

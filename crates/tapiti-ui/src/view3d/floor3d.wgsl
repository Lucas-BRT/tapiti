// Physically-based 3D dungeon shader shared by native offscreen wgpu and web wgpu canvas.
// Uses hardware-mipmapped PBR textures (trilinear + anisotropic filtering) to eliminate
// distance aliasing/flickering, Cook-Torrance GGX lighting, glTF ORM maps,
// baked SDF ambient occlusion, flickering torch point lights, and animated flame quads.

const PI: f32 = 3.14159265359;

struct Uniforms {
    view_proj: mat4x4<f32>,
    camera_pos_time: vec4<f32>,
    fog_color_torch_count: vec4<f32>,
    // x = architectural tint strength (0.0 Realistic, 0.35 Tinted)
    // y = exposure, z = ambient scale, w = unused
    lighting_params: vec4<f32>,
    torches: array<vec4<f32>, 24>,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

@group(1) @binding(0)
var albedo_tex: texture_2d<f32>;
@group(1) @binding(1)
var normal_tex: texture_2d<f32>;
@group(1) @binding(2)
var orm_tex: texture_2d<f32>;
@group(1) @binding(3)
var tex_sampler: sampler;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) world_tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
};

@vertex
fn vs_scene(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.world_normal = in.normal;
    out.world_tangent = in.tangent;
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

fn distribution_ggx(ndh: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let denom = ndh * ndh * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1e-5);
}

fn geometry_schlick_ggx(ndv: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    return ndv / max(ndv * (1.0 - k) + k, 1e-5);
}

fn geometry_smith(ndv: f32, ndl: f32, roughness: f32) -> f32 {
    return geometry_schlick_ggx(ndv, roughness) * geometry_schlick_ggx(ndl, roughness);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let f = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (vec3<f32>(1.0) - f0) * f;
}

fn eval_pbr_light(
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    albedo: vec3<f32>,
    roughness: f32,
    metallic: f32,
    f0: vec3<f32>,
) -> vec3<f32> {
    let ndl = max(dot(n, l), 0.0);
    if (ndl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let ndv = max(dot(n, v), 1e-4);
    let h = normalize(v + l);
    let ndh = max(dot(n, h), 0.0);
    let hdv = max(dot(h, v), 0.0);

    let ndf = distribution_ggx(ndh, roughness);
    let g = geometry_smith(ndv, ndl, roughness);
    let f = fresnel_schlick(hdv, f0);

    let spec = (ndf * g * f) / max(4.0 * ndv * ndl, 1e-4);
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    return (kd * albedo / PI + spec) * ndl;
}

fn aces_tonemap(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_scene(in: VertexOut, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    let tex_albedo = textureSample(albedo_tex, tex_sampler, in.uv).rgb;
    let nm_sample = textureSample(normal_tex, tex_sampler, in.uv).xyz * 2.0 - vec3<f32>(1.0);
    let orm = textureSample(orm_tex, tex_sampler, in.uv).rgb;

    let tex_ao = orm.r;
    let roughness = clamp(orm.g, 0.08, 0.99);
    let metallic = clamp(orm.b, 0.0, 1.0);

    // Re-orthogonalize TBN frame with double-sided normal orientation.
    let face_sign = select(-1.0, 1.0, is_front);
    let base_n = normalize(in.world_normal) * face_sign;
    let t_raw = in.world_tangent.xyz - base_n * dot(in.world_tangent.xyz, base_n);
    let t_len = length(t_raw);
    let t_vec = select(vec3<f32>(1.0, 0.0, 0.0), t_raw / max(t_len, 1e-5), t_len > 1e-4);
    let b_vec = cross(base_n, t_vec) * in.world_tangent.w;
    let n = normalize(t_vec * nm_sample.x + b_vec * nm_sample.y + base_n * max(nm_sample.z, 0.05));

    // Realistic stone albedo vs optional architectural room-type tint overlay.
    let tint_strength = clamp(u.lighting_params.x, 0.0, 1.0);
    let tint_linear = pow(max(in.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    let tinted_albedo = tex_albedo * (vec3<f32>(0.42) + 1.25 * tint_linear);
    let base_color = mix(tex_albedo, tinted_albedo, tint_strength);

    // Combine procedural crevice AO with SDF wall-base vertex AO (`in.color.a`).
    let vertex_ao = clamp(in.color.a, 0.35, 1.0);
    let ao = mix(1.0, tex_ao, 0.85) * vertex_ao;

    let v = normalize(u.camera_pos_time.xyz - in.world_pos);
    let f0 = mix(vec3<f32>(0.04), base_color, metallic);

    // Primary overhead key light + cool fill light to preserve masonry relief in shadow.
    let key_dir = normalize(vec3<f32>(0.42, 0.86, 0.28));
    let fill_dir = normalize(vec3<f32>(-0.55, 0.44, -0.40));
    var radiance = eval_pbr_light(n, v, key_dir, base_color, roughness, metallic, f0)
        * vec3<f32>(1.35, 1.28, 1.18);
    radiance = radiance + eval_pbr_light(n, v, fill_dir, base_color, roughness, metallic, f0)
        * vec3<f32>(0.34, 0.39, 0.48);

    // Hemisphere ambient diffuse + metallic environment sheen modulated by combined AO.
    let amb_scale = max(u.lighting_params.z, 0.1);
    let hemi = mix(
        vec3<f32>(0.09, 0.085, 0.105),
        vec3<f32>(0.24, 0.23, 0.25),
        n.y * 0.5 + 0.5,
    ) * amb_scale;
    let amb_diff = (1.0 - metallic) * base_color * hemi * ao;
    let amb_spec = f0 * hemi * (1.0 - roughness * 0.68) * 0.55 * ao;
    radiance = radiance + amb_diff + amb_spec;

    // Warm flickering torch point lights (nearest 24 torches packed on CPU).
    let torch_count = min(u32(u.fog_color_torch_count.w), 24u);
    let time = u.camera_pos_time.w;
    for (var i = 0u; i < torch_count; i = i + 1u) {
        let t_pos = u.torches[i].xyz;
        let phase = u.torches[i].w;
        let delta = t_pos - in.world_pos;
        let d2 = dot(delta, delta);
        if (d2 < 102400.0) {
            let d = sqrt(max(d2, 4.0));
            let ldir = delta / d;
            let r_ratio = d2 / 102400.0;
            let smooth_window = max(1.0 - r_ratio * r_ratio, 0.0);
            let atten = (smooth_window * smooth_window) / (1.0 + d2 * 0.00024);
            let flicker = 0.87
                + 0.08 * sin(time * 7.2 + phase * 31.4159)
                + 0.05 * sin(time * 16.4 + phase * 53.0);
            let torch_rad = vec3<f32>(4.2, 1.95, 0.68) * (atten * flicker);
            radiance = radiance + eval_pbr_light(n, v, ldir, base_color, roughness, metallic, f0) * torch_rad;
        }
    }

    // Distance atmospheric fog (linearized to match PBR radiance space).
    let dist_cam = length(in.world_pos - u.camera_pos_time.xyz);
    let fog_factor = clamp((dist_cam - 950.0) / 4800.0, 0.0, 0.72);
    let fog_linear = pow(max(u.fog_color_torch_count.xyz, vec3<f32>(0.0)), vec3<f32>(2.2));
    let exposure = max(u.lighting_params.y, 0.2);
    let mapped = aces_tonemap(radiance * exposure);
    let final_rgb = mix(mapped, fog_linear, fog_factor);
    return vec4<f32>(final_rgb, 1.0);
}

// ---- Animated Torch Flame Pass ----------------------------------------------------------------

struct FlameOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) phase: f32,
};

@vertex
fn vs_flame(in: VertexIn) -> FlameOut {
    let time = u.camera_pos_time.w;
    let phase = in.color.a;
    let tip = clamp(1.0 - in.uv.y, 0.0, 1.0);
    let sway_x = sin(time * 8.4 + phase * 6.2831853) * 0.55 * tip * tip;
    let sway_z = cos(time * 6.9 + phase * 12.56637) * 0.45 * tip * tip;
    let stretch_y = sin(time * 13.5 + phase * 18.84955) * 0.42 * tip;
    let pos = in.position + vec3<f32>(sway_x, stretch_y, sway_z);

    var out: FlameOut;
    out.clip_pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.uv = in.uv;
    out.phase = phase;
    return out;
}

@fragment
fn fs_flame(in: FlameOut) -> @location(0) vec4<f32> {
    let time = u.camera_pos_time.w;
    let v_up = clamp(1.0 - in.uv.y, 0.0, 1.0);
    let wave = sin(v_up * 7.5 - time * 11.0 + in.phase * 19.0) * 0.07 * v_up;
    let dx = abs(in.uv.x - 0.5 + wave);

    let half_w = 0.44 * sin(v_up * PI) * (1.15 - 0.55 * v_up);
    let edge = 1.0 - smoothstep(half_w * 0.35, max(half_w, 0.02), dx);
    let mask = edge * smoothstep(0.0, 0.14, v_up) * (1.0 - smoothstep(0.76, 1.0, v_up));
    if (mask < 0.02) {
        discard;
    }

    let core = smoothstep(0.32, 0.92, mask * (1.0 - 0.55 * v_up));
    let outer_col = vec3<f32>(1.65, 0.34, 0.04);
    let mid_col = vec3<f32>(3.1, 1.35, 0.22);
    let core_col = vec3<f32>(4.6, 3.8, 2.0);
    let flame_hdr = mix(mix(outer_col, mid_col, mask), core_col, core);
    let mapped = aces_tonemap(flame_hdr);
    return vec4<f32>(mapped, clamp(mask * 0.95, 0.0, 1.0));
}

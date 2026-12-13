// Terrain: the standard PBR material with a tiling detail texture blended
// into the base colour near the camera (see detail.rs).

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var detail_sampler: sampler;

// Detail fades out over this distance (metres).
const FADE_M: f32 = 2500.0;

fn detail(uv: vec2<f32>) -> f32 {
    return textureSample(detail_texture, detail_sampler, uv).r - 0.5;
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

@if(VERTEX_UVS_B) {
    // Fine grain, field-sized patches and broad variation; sampled
    // unconditionally (derivatives need uniform control flow).
    let m = detail(in.uv_b * 8.0) * 0.45 + detail(in.uv_b) * 0.6 + detail(in.uv_b * 0.125) * 0.5;
    let d = distance(in.world_position.xyz, view.world_position);
    let fade = clamp(1.0 - d / FADE_M, 0.0, 1.0);
    let k = max(1.0 + m * 2.0 * fade, 0.0);
    pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * k, pbr_input.material.base_color.a);
}

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}

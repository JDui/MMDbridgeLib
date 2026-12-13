use super::*;

/// Retain finite triangles and their original material assignment. Unreferenced
/// malformed vertices are made GPU-safe, never used to invent visible geometry.
pub(super) fn sanitize_render_input(mut input: RenderInput) -> CoreResult<RenderInput> {
    let invalid = input.vertices.iter().map(|vertex| !vertex.position.is_finite()).collect::<Vec<_>>();
    if !invalid.iter().any(|value| *value) { return Ok(input); }
    let old = std::mem::take(&mut input.indices);
    let mut ranges = Vec::new();
    let mut cursor = 0;
    for triangle in old.chunks_exact(3) {
        let start = cursor; cursor += 3;
        if triangle.iter().any(|index| *index as usize >= invalid.len()) {
            return Err(CoreError::ThumbnailRender("网格索引超出顶点范围".into()));
        }
        if triangle.iter().any(|index| invalid[*index as usize]) { continue; }
        input.indices.extend_from_slice(triangle);
        let material_index = input.material_ranges.iter().find(|range| start >= range.start && start + 3 <= range.start + range.count)
            .map(|range| range.material_index).unwrap_or(0);
        match ranges.last_mut() {
            Some(MaterialRange { material_index: previous, count, .. }) if *previous == material_index => *count += 3,
            _ => ranges.push(MaterialRange { start:input.indices.len()-3,count:3,material_index }),
        }
    }
    if input.indices.is_empty() { return Err(CoreError::ThumbnailRender("没有坐标有效的可渲染三角形".into())); }
    input.diagnostics.push(format!("InvalidGeometryOmitted:Vertices:{}:Triangles:{}", invalid.iter().filter(|value| **value).count(), (old.len()-input.indices.len())/3));
    for (vertex, invalid) in input.vertices.iter_mut().zip(invalid) {
        if invalid { vertex.position = Vec3::ZERO; }
        if !vertex.normal.is_finite() { vertex.normal = Vec3::Y; }
    }
    input.material_ranges = ranges;
    Ok(input)
}

/// A bone-only file is a valid rig asset. Render the actual rest skeleton as
/// explicit proxy geometry rather than failing a mesh-only validation.
pub(super) fn skeleton_preview(bones: Vec<(Vec3, i32)>) -> CoreResult<RenderInput> {
    let finite = bones.iter().map(|(position, _)| *position).filter(|p| p.is_finite()).collect::<Vec<_>>();
    if finite.is_empty() { return Err(CoreError::ThumbnailRender("资产既无可渲染网格，也无有效骨架".into())); }
    let minimum = finite.iter().copied().reduce(Vec3::min).unwrap();
    let maximum = finite.iter().copied().reduce(Vec3::max).unwrap();
    let radius = ((maximum-minimum).max_element()*0.003).max(0.001);
    let mut vertices = Vec::new(); let mut indices = Vec::new();
    let mut octahedron = |a:Vec3,b:Vec3| {
        let axis = (b-a).normalize_or_zero();
        let u = if axis == Vec3::ZERO { Vec3::X } else { axis.any_orthonormal_vector() };
        let v = if axis == Vec3::ZERO { Vec3::Z } else { axis.cross(u).normalize_or_zero() };
        let center = (a+b)*0.5;
        let points = [a-axis*radius-Vec3::Y*if axis == Vec3::ZERO {radius} else {0.0},
            b+axis*radius+Vec3::Y*if axis == Vec3::ZERO {radius} else {0.0},center+u*radius,center+v*radius,center-u*radius,center-v*radius];
        let base = vertices.len() as u32;
        for position in points { vertices.push(SkinnedVertex {position,normal:(position-center).normalize_or_zero(),color:[1.0;4]}); }
        for (a,b,c) in [(0,2,3),(0,3,4),(0,4,5),(0,5,2),(1,3,2),(1,4,3),(1,5,4),(1,2,5)] { indices.extend([base+a,base+b,base+c]); }
    };
    for (index,(position,parent)) in bones.iter().enumerate() {
        if !position.is_finite() { continue; }
        let parent = usize::try_from(*parent).ok().filter(|parent| *parent != index).and_then(|parent| bones.get(parent)).map(|(p,_)| *p).filter(|p| p.is_finite());
        octahedron(*position,parent.unwrap_or(*position));
    }
    let count = indices.len(); let n = vertices.len();
    Ok(RenderInput { vertices,uvs:vec![[0.0;2];n],sphere_uvs:vec![[0.0;2];n],indices,
        material_ranges:vec![MaterialRange {start:0,count,material_index:0}],materials:vec![RenderMaterial {
            name:"Skeleton rest preview".into(),texture_path:String::new(),sphere_texture_path:String::new(),toon_texture_path:String::new(),shared_toon_index:None,sphere_mode:0,
            diffuse:[0.32,0.75,0.85,1.0],ambient:[0.25,0.4,0.45,1.0],specular:[0.0;4],texture_factor:[1.0;4],sphere_factor:[1.0;4],toon_factor:[1.0;4],toon_enabled:false,vertex_color_mode:0,
        }],camera:None,scene_view:false,subject_weights:vec![1.0;n],diagnostics:vec!["SkeletonOnlyRestPreview".into()] })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatibility_preview_keeps_valid_triangles_and_real_skeletons() {
        let bytes = super::super::test_fixtures::pmx(false,1,0,false);
        let mut model = parse_pmx_model(&bytes).unwrap();
        model.geometry.positions.extend_from_slice(&[f32::NAN,0.0,0.0]);
        // Exercise common sanitization using a valid input, retaining its ranges.
        let mut input = render_input_from_pmx(&bytes,&parse_pmx_model(&bytes).unwrap()).unwrap();
        input.vertices.push(SkinnedVertex {position:Vec3::NAN,normal:Vec3::Y,color:[1.0;4]});
        input.uvs.push([0.0;2]); input.sphere_uvs.push([0.0;2]); input.subject_weights.push(0.0);
        input.indices.extend([0,1,3]);
        input.material_ranges[0].count = 6;
        let output = sanitize_render_input(input).unwrap();
        assert_eq!(output.indices,vec![0,1,2]);
        assert_eq!(output.material_ranges[0].count,3);
        assert!(output.vertices.iter().all(|v| v.position.is_finite()));
        assert!(output.diagnostics.iter().any(|d| d.contains("Triangles:1")));
        assert_eq!(crate::auto_tags::subject_palette(&[],0,0,&output.diagnostics).status,"incomplete_geometry");
        model.geometry.indices.clear();
        let skeleton = render_input_from_pmx(&bytes,&model).unwrap();
        assert!(skeleton.diagnostics.iter().any(|d| d == "SkeletonOnlyRestPreview"));
        assert!(!skeleton.indices.is_empty());
        assert_eq!(crate::auto_tags::subject_palette(&[],0,0,&skeleton.diagnostics).status,"incomplete_geometry");
        assert!(skeleton_preview(vec![(Vec3::NAN,-1)]).is_err());
    }
}

use glam::Quat;
use mmd_anim_format::vmd::VmdImportResult;

/// Legacy pose exports use all-zero rotations. Normalize finite rotations in
/// f64 to avoid f32 norm overflow; discard non-finite keyframes, not whole clips.
pub(crate) fn sanitize_vmd_animation(animation: &mut VmdImportResult) -> Vec<String> {
    let (mut zero, mut normalized, mut invalid) = (0,0,0);
    animation.bone_keyframes.retain_mut(|frame| {
        if !frame.position.is_finite() || !frame.rotation.is_finite() { invalid += 1; return false; }
        let values = frame.rotation.to_array().map(f64::from);
        let norm = values.iter().map(|value| value*value).sum::<f64>().sqrt();
        if norm == 0.0 { frame.rotation=Quat::IDENTITY; zero += 1; }
        else {
            if (norm-1.0).abs() > 1.0e-6 { normalized += 1; }
            frame.rotation=Quat::from_array(values.map(|value| (value/norm) as f32));
        }
        true
    });
    let before=animation.morph_keyframes.len();
    animation.morph_keyframes.retain(|(_,_,weight)| weight.is_finite());
    invalid += before-animation.morph_keyframes.len();
    let mut diagnostics=Vec::new();
    for (count,label) in [(zero,"ZeroVmdRotationsAsIdentity"),(normalized,"NormalizedVmdRotations"),(invalid,"InvalidVmdKeyframesOmitted")] {
        if count>0 { diagnostics.push(format!("{label}:{count}")); }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatibility_vmd_zero_and_extreme_rotations_build_finite_tracks() {
        let mut bytes=b"Vocaloid Motion Data 0002\0\0\0\0\0".to_vec(); bytes.extend([0;20]); bytes.extend(3u32.to_le_bytes());
        for (frame,rotation) in [[0.0;4],[f32::MAX;4],[f32::NAN,0.0,0.0,0.0]].into_iter().enumerate() {
            let mut name=[0;15]; name[0]=b'a'; bytes.extend(name); bytes.extend((frame as u32).to_le_bytes()); bytes.extend([0;12]);
            for value in rotation { bytes.extend(value.to_le_bytes()); } bytes.extend([20;64]);
        }
        bytes.extend(0u32.to_le_bytes());
        let context=mmd_anim_format::vmd::parse_vmd_shared_context(&bytes).unwrap();
        let mut animation=context.import_result().clone();
        let diagnostics=sanitize_vmd_animation(&mut animation);
        assert_eq!(animation.bone_keyframes.len(),2);
        assert!(diagnostics.iter().any(|item| item == "ZeroVmdRotationsAsIdentity:1"));
        assert!(animation.bone_keyframes.iter().all(|frame| frame.rotation.is_finite() && (frame.rotation.length()-1.0).abs()<1.0e-5));
        let bones=std::collections::HashMap::from([(b"a".to_vec(),mmd_anim_runtime::BoneIndex(0))]);
        let clip=mmd_anim_format::vmd::build_pair_clip(&animation,&bones,&Default::default(),&Default::default(),0);
        let _=clip.sample_at(0.0);
    }
}

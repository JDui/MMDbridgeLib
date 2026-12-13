use std::{borrow::Cow, fs::File, io::Read, path::Path};

use mmd_anim_format::{PmdParsedModel, PmxParsedModel, pmx};
use mmd_anim_runtime::{BoneIndex, ModelArena, MorphIndex};
use std::collections::HashMap;

pub(crate) const MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) struct ModelSourceProblem {
    pub code: &'static str,
    pub message: String,
}

// Diagnose only facts proven by the container header and byte bounds. A PMM
// project cannot supply model geometry, and missing vertex bytes cannot be padded.
pub(crate) fn pmx_source_problem(bytes: &[u8]) -> Option<ModelSourceProblem> {
    if bytes.starts_with(b"Polygon Movie maker 0001") || bytes.starts_with(b"Polygon Movie maker 0002") {
        return Some(ModelSourceProblem {
            code: "ModelSourceFormatMismatch",
            message: "文件内容是 MMD PMM 工程，不能作为 PMX 模型渲染；请使用工程引用的实际 PMX/PMD 模型文件".into(),
        });
    }
    let (header, position) = pmx::read_header(bytes).ok()?;
    if header.extra_uv_count > 4 || ![1, 2, 4].contains(&header.bone_index_size) { return None; }
    let mut layout = Layout { bytes, position };
    for _ in 0..4 { layout.text().ok()?; }
    let vertices = layout.u32().ok()?;
    if vertices > 1_000_000 { return None; }
    let minimum_stride = 37 + header.bone_index_size as usize + header.extra_uv_count as usize * 16;
    let required = vertices.checked_mul(minimum_stride)?;
    let available = layout.remaining();
    (required > available).then(|| ModelSourceProblem {
        code: "ModelSourceTruncated",
        message: format!("PMX 顶点区段不完整：声明 {vertices} 个顶点，至少需要 {required} 字节，文件仅余 {available} 字节（至少缺少 {} 字节）；请从原压缩包恢复完整文件", required - available),
    })
}

// Check lengths before the shared codec allocates geometry or legacy PMD arrays.
// This pass retains no model data; decoding stays in mmd-anim-format.
pub(crate) fn read_source(path: &Path) -> Result<Vec<u8>, std::io::Error> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_SOURCE_BYTES {
        return Err(std::io::Error::other("文件超过 512 MiB 解析上限"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(std::io::Error::other("文件读取期间超过 512 MiB 解析上限"));
    }
    Ok(bytes)
}

pub(crate) fn parse_pmx_model(bytes: &[u8]) -> Result<PmxParsedModel, String> {
    let normalized = prepare_pmx_bytes(bytes)?;
    let mut repaired_tail = false;
    let mut model = match mmd_anim_format::parse_pmx_model(&normalized) {
        Ok(model) => model,
        Err(mmd_anim_format::error::ImportError::UnexpectedEof(_)) => {
            let missing = legacy_joint_tail(&normalized).ok_or_else(|| "PMX 数据截断，无法安全恢复".to_owned())?;
            let mut repaired = normalized.to_vec();
            // This optional spring component is incomplete; use the neutral
            // value explicitly instead of interpreting its partial float bytes.
            let start = repaired.len() - (4 - missing);
            repaired[start..].fill(0); repaired.resize(repaired.len() + missing, 0);
            repaired_tail = true;
            mmd_anim_format::parse_pmx_model(&repaired).map_err(|error| error.to_string())?
        },
        Err(error) => return Err(error.to_string()),
    };
    for (changed, code, message) in [
        (matches!(normalized, Cow::Owned(_)), "PMX_LEGACY_SIGNATURE", "Nonstandard PMX signature normalized in memory; source unchanged."),
        (repaired_tail, "PMX_LEGACY_JOINT_TAIL", "Incomplete final joint spring component defaulted to zero in memory; source unchanged."),
    ] {
        if changed { model.diagnostics.push(pmx::PmxParserDiagnostic { level:"warning".into(),code:code.into(),message:message.into() }); }
    }
    Ok(model)
}

pub(crate) fn prepare_pmx_bytes(bytes: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    let mut prepared = Cow::Borrowed(bytes);
    // Some legacy exporters alter only the signature's fourth byte. Never
    // reinterpret unrelated signatures, and retain every structural bound.
    if bytes.starts_with(b"PMX") && bytes.len() >= 17 && bytes[3] != b' ' {
        prepared.to_mut()[3] = b' ';
    }
    if let Some(problem) = pmx_source_problem(&prepared) { return Err(problem.message); }
    validate_pmx(&prepared)?;
    Ok(prepared)
}

// Only the last f32 of the last joint may be incomplete, with 1..3 existing
// bytes. Do not pad geometry, strings, counts, or arbitrary truncated data.
fn legacy_joint_tail(bytes: &[u8]) -> Option<usize> {
    let (h, p) = pmx::read_header(bytes).ok()?;
    let p = pmx::skip_model_info(bytes, &h, p).ok()?;
    let p = pmx::skip_vertices(bytes, &h, p).ok()?;
    let p = pmx::skip_faces(bytes, h.vertex_index_size, p).ok()?;
    let p = pmx::skip_textures(bytes, h.encoding, p).ok()?;
    let p = pmx::skip_materials(bytes, &h, p).ok()?;
    let (_, p) = pmx::read_bones(bytes, &h, p).ok()?;
    let p = pmx::skip_morphs(bytes, &h, p).ok()?;
    let mut r = Layout { bytes, position:p };
    let frames = r.count(13, 65_536).ok()?;
    for _ in 0..frames {
        r.text().ok()?; r.text().ok()?; r.skip(1).ok()?;
        let items = r.count(1, 1_000_000).ok()?;
        for _ in 0..items {
            let kind = r.u8().ok()?;
            r.skip(match kind { 0 => h.bone_index_size as usize, 1 => h.morph_index_size as usize, _ => return None }).ok()?;
        }
    }
    let bodies = r.count(8 + h.bone_index_size as usize + 61, 65_536).ok()?;
    for _ in 0..bodies { r.text().ok()?; r.text().ok()?; r.skip(h.bone_index_size as usize + 61).ok()?; }
    let joints = r.u32().ok()?;
    if joints == 0 || joints > 65_536 { return None; }
    for index in 0..joints {
        r.text().ok()?; r.text().ok()?;
        r.skip(1 + h.rigidbody_index_size as usize * 2 + 92).ok()?;
        if index + 1 == joints && (1..=3).contains(&r.remaining()) {
            return Some(4 - r.remaining());
        }
        r.skip(4).ok()?;
    }
    None
}

pub(crate) fn parse_pmd_model(bytes: &[u8]) -> Result<PmdParsedModel, String> {
    validate_pmd(bytes)?;
    mmd_anim_format::parse_pmd_model(bytes).map_err(|error| error.to_string())
}

pub(crate) fn is_model_path(path: &Path) -> bool {
    path.extension().and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("pmx") || value.eq_ignore_ascii_case("pmd"))
}

pub(crate) struct ModelRuntime {
    pub model: ModelArena,
    pub bone_name_to_index: HashMap<Vec<u8>, BoneIndex>,
    pub morph_name_to_index: HashMap<Vec<u8>, MorphIndex>,
    pub ik_solver_bone_name_to_index: HashMap<Vec<u8>, usize>,
}

pub(crate) fn import_model_runtime(bytes: &[u8]) -> Result<ModelRuntime, String> {
    if bytes.starts_with(b"Pmd") {
        validate_pmd(bytes)?;
        let value = mmd_anim_format::import_pmd_runtime(bytes).map_err(|error| error.to_string())?;
        Ok(ModelRuntime { model: value.model, bone_name_to_index: value.bone_name_to_index,
            morph_name_to_index: value.morph_name_to_index, ik_solver_bone_name_to_index: value.ik_solver_bone_name_to_index })
    } else {
        let (value, _) = crate::pmx_runtime::import_pmx_runtime_compatible(bytes).map_err(|error| error.to_string())?;
        Ok(ModelRuntime { model: value.model, bone_name_to_index: value.bone_name_to_index,
            morph_name_to_index: value.morph_name_to_index, ik_solver_bone_name_to_index: value.ik_solver_bone_name_to_index })
    }
}

struct Layout<'a> { bytes: &'a [u8], position: usize }

impl<'a> Layout<'a> {
    fn remaining(&self) -> usize { self.bytes.len().saturating_sub(self.position) }
    fn skip(&mut self, size: usize) -> Result<(), String> {
        self.position = self.position.checked_add(size).filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| "模型数据截断或区段长度无效".to_owned())?;
        Ok(())
    }
    fn u8(&mut self) -> Result<usize, String> { let start = self.position; self.skip(1)?; Ok(self.bytes[start] as usize) }
    fn u16(&mut self) -> Result<usize, String> {
        let start = self.position; self.skip(2)?;
        Ok(u16::from_le_bytes(self.bytes[start..start + 2].try_into().unwrap()) as usize)
    }
    fn u32(&mut self) -> Result<usize, String> {
        let start = self.position; self.skip(4)?;
        Ok(u32::from_le_bytes(self.bytes[start..start + 4].try_into().unwrap()) as usize)
    }
    fn require(&self, count: usize, stride: usize, maximum: usize) -> Result<(), String> {
        if count > maximum || count.checked_mul(stride).is_none_or(|size| size > self.remaining()) {
            return Err("模型区段数量超过上限或可用文件长度".to_owned());
        }
        Ok(())
    }
    fn array(&mut self, count: usize, stride: usize, maximum: usize) -> Result<(), String> {
        self.require(count, stride, maximum)?; self.skip(count * stride)
    }
    fn text(&mut self) -> Result<(), String> {
        let length = self.u32()?;
        if length > 16 * 1024 * 1024 { return Err("模型文本长度超过 16 MiB 上限".to_owned()); }
        self.skip(length)
    }
    fn count(&mut self, stride: usize, maximum: usize) -> Result<usize, String> {
        let count = self.u32()?; self.require(count, stride, maximum)?; Ok(count)
    }
}

pub(crate) fn validate_pmx(bytes: &[u8]) -> Result<(), String> {
    let (header, position) = pmx::read_header(bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES || header.extra_uv_count > 4 {
        return Err("PMX 文件或追加 UV 数量超过支持范围".to_owned());
    }
    for size in [header.vertex_index_size, header.texture_index_size, header.material_index_size,
        header.bone_index_size, header.morph_index_size, header.rigidbody_index_size] {
        if ![1, 2, 4].contains(&size) { return Err("PMX 索引宽度必须是 1、2 或 4".to_owned()); }
    }
    let mut r = Layout { bytes, position };
    for _ in 0..4 { r.text()?; }
    let vertex_section = r.position;
    r.count(38 + header.extra_uv_count as usize * 16, 1_000_000)?;
    r.position = pmx::skip_vertices(bytes, &header, vertex_section).map_err(|error| error.to_string())?;
    let indices = r.count(header.vertex_index_size as usize, 12_000_000)?;
    if indices % 3 != 0 { return Err("PMX 索引数量不是完整三角形".to_owned()); }
    r.skip(indices * header.vertex_index_size as usize)?;
    let textures = r.count(4, 65_536)?;
    for _ in 0..textures { r.text()?; }
    let materials = r.count(80, 8_192)?;
    for _ in 0..materials {
        r.text()?; r.text()?; r.skip(65 + header.texture_index_size as usize * 2)?;
        r.skip(1)?;
        let shared = r.u8()?;
        r.skip(if shared == 0 { header.texture_index_size as usize } else { 1 })?;
        r.text()?;
        let count = r.u32()?;
        if count > indices || count % 3 != 0 { return Err("PMX 材质三角形数量无效".to_owned()); }
    }
    r.count(8 + 12 + header.bone_index_size as usize + 4 + 2, 16_384)?;
    // The PMX codec already validates minimum record bytes for later sections.
    Ok(())
}

fn physics_tail(bytes: &[u8], start: usize) -> bool {
    let read = |position: usize| bytes.get(position..position.checked_add(4)?)
        .map(|value| u32::from_le_bytes(value.try_into().unwrap()) as usize);
    let Some(joints) = read(start).and_then(|count| count.checked_mul(83))
        .and_then(|size| start.checked_add(4)?.checked_add(size)) else { return false; };
    joints == bytes.len() || read(joints).and_then(|count| count.checked_mul(124))
        .and_then(|size| joints.checked_add(4)?.checked_add(size)) == Some(bytes.len())
}

fn validate_pmd(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > MAX_SOURCE_BYTES || bytes.get(..3) != Some(b"Pmd") {
        return Err("PMD 文件头或大小无效".to_owned());
    }
    let mut r = Layout { bytes, position: 3 };
    r.skip(4 + 20 + 256)?;
    let vertices = r.count(38, 1_000_000)?; r.skip(vertices * 38)?;
    let indices = r.count(2, 12_000_000)?;
    if indices % 3 != 0 { return Err("PMD 索引数量不是完整三角形".to_owned()); }
    r.skip(indices * 2)?;
    let materials = r.count(70, 8_192)?;
    for _ in 0..materials {
        r.skip(46)?;
        let count = r.u32()?;
        if count > indices || count % 3 != 0 { return Err("PMD 材质三角形数量无效".to_owned()); }
        r.skip(20)?;
    }
    let bones = r.u16()?; r.array(bones, 39, 16_384)?;
    let ik = r.u16()?; r.require(ik, 11, 16_384)?;
    for _ in 0..ik { r.skip(4)?; let links = r.u8()?; r.skip(6)?; r.array(links, 2, 255)?; }
    let morphs = r.u16()?; r.require(morphs, 25, 65_535)?;
    for _ in 0..morphs {
        r.skip(20)?; let offsets = r.count(16, 12_000_000)?; r.skip(1)?; r.array(offsets, 16, 12_000_000)?;
    }
    if r.remaining() > 0 { let count = r.u8()?; r.array(count, 2, 255)?; }
    let display_names = if r.remaining() > 0 {
        let names = r.u8()?; r.array(names, 50, 255)?;
        if r.remaining() >= 4 { let count = r.count(3, 1_000_000)?; r.skip(count * 3)?; }
        names
    } else { 0 };
    if r.remaining() > 0 && r.u8()? != 0 {
        r.skip(276)?; r.array(bones, 20, 16_384)?;
        r.array(morphs.saturating_sub(1), 20, 65_535)?; r.array(display_names, 50, 255)?;
    }
    if r.remaining() >= 1000 && !physics_tail(bytes, r.position) { r.skip(1000)?; }
    if r.remaining() >= 4 { let count = r.count(83, 65_536)?; r.skip(count * 83)?; }
    if r.remaining() >= 4 { let count = r.count(124, 65_536)?; r.skip(count * 124)?; }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/fixtures/mod.rs"]
mod compatibility_fixtures;

#[cfg(test)]
mod compatibility_tests {
    use super::*;

    #[test]
    fn residual_failure_diagnostics_reject_wrong_containers_and_prove_missing_vertex_bytes() {
        let pmm = b"Polygon Movie maker 0002\0";
        assert_eq!(pmx_source_problem(pmm).unwrap().code, "ModelSourceFormatMismatch");
        assert!(parse_pmx_model(pmm).unwrap_err().contains("PMM 工程"));
        let mut bytes = compatibility_fixtures::pmx(false, 1, 0, false);
        assert!(pmx_source_problem(&bytes).is_none());
        assert!(parse_pmx_model(&bytes).is_ok());
        let (_, mut offset) = pmx::read_header(&bytes).unwrap();
        let mut layout = Layout { bytes:&bytes,position:offset };
        for _ in 0..4 { layout.text().unwrap(); }
        offset = layout.position;
        bytes[offset..offset+4].copy_from_slice(&94121u32.to_le_bytes());
        let issue = pmx_source_problem(&bytes).unwrap();
        assert_eq!(issue.code,"ModelSourceTruncated");
        assert!(issue.message.contains("94121"));
        assert!(parse_pmx_model(&bytes).unwrap_err().contains("顶点区段不完整"));
    }

    #[test]
    fn compatibility_pmx_normalizes_only_known_container_defects() {
        let mut bytes = compatibility_fixtures::pmx(false, 1, 0, false);
        bytes[3] = 0xa0;
        let model = parse_pmx_model(&bytes).unwrap();
        assert_eq!(bytes[3], 0xa0);
        assert!(model.diagnostics.iter().any(|item| item.code == "PMX_LEGACY_SIGNATURE"));
        let mut model = model;
        model.metadata.version = 2.0;
        model.joints.push(serde_json::from_value(serde_json::json!({
            "name":"joint","englishName":"","type":"generic6dofSpring","rigidBodyIndexA":-1,"rigidBodyIndexB":-1,
            "position":[0.0,0.0,0.0],"rotation":[0.0,0.0,0.0],"translationLowerLimit":[0.0,0.0,0.0],"translationUpperLimit":[0.0,0.0,0.0],
            "rotationLowerLimit":[0.0,0.0,0.0],"rotationUpperLimit":[0.0,0.0,0.0],"springTranslationFactor":[0.0,0.0,0.0],"springRotationFactor":[0.0,0.0,0.0]
        })).unwrap());
        let full = mmd_anim_format::export_pmx_model(&model);
        for missing in 1..=3 {
            let partial = &full[..full.len()-missing];
            let recovered = parse_pmx_model(partial).unwrap();
            assert_eq!(recovered.joints.len(), 1);
            assert!(recovered.diagnostics.iter().any(|item| item.code == "PMX_LEGACY_JOINT_TAIL"));
        }
        let mut partial = full[..full.len()-1].to_vec();
        let last = partial.len(); partial[last-3..].fill(0x7f);
        assert_eq!(parse_pmx_model(&partial).unwrap().joints[0].spring_rotation_factor[2], 0.0);
        assert!(parse_pmx_model(&full[..full.len()-10]).is_err());
        bytes[..4].copy_from_slice(b"Poly");
        assert!(parse_pmx_model(&bytes).is_err());
    }
}

//! Presentation only: reverse a lossless CP932-as-GBK archive-name decoding.
//! Never return these labels to filesystem APIs, identity, sorting or cursors.
use encoding_rs::{GBK, SHIFT_JIS};
use serde_json::Value;

fn kana(c: char) -> bool { ('\u{3041}'..='\u{3096}').contains(&c) || ('\u{30a1}'..='\u{30fa}').contains(&c) }

fn candidate(text: &str) -> Option<(String, bool)> {
    if text.chars().any(kana) { return None; }
    let (bytes, _, errors) = GBK.encode(text);
    if errors { return None; }
    let decoded = SHIFT_JIS.decode_without_bom_handling_and_without_replacement(&bytes)?;
    if decoded == text || decoded.chars().any(|c| c.is_control() || ('\u{ff61}'..='\u{ff9f}').contains(&c)) { return None; }
    let (roundtrip, _, errors) = SHIFT_JIS.encode(&decoded);
    if errors || roundtrip != bytes { return None; }
    let original = GBK.decode_without_bom_handling_and_without_replacement(&roundtrip)?;
    if original != text { return None; }
    // CP932 kana bytes became uncommon GBK extension characters. Ordinary
    // Chinese characters decoded as CP932 generally produce halfwidth junk.
    let mut pairs = 0;
    let mut extension_pairs = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] < 128 { i += 1; continue; }
        if matches!(bytes[i], 0x82 | 0x83) { pairs += 1; }
        if (0x81..=0x9f).contains(&bytes[i]) { extension_pairs += 1; }
        i += 2;
    }
    if extension_pairs == 0 { return None; }
    let strong = pairs >= 3 && decoded.chars().filter(|c| kana(*c)).count() >= 3;
    Some((decoded.into_owned(), strong))
}

fn has_context(path: &str) -> bool {
    path.split(['\\', '/']).any(|part| candidate(part).is_some_and(|(_, strong)| strong))
}

fn label(text: &str, context: bool) -> String {
    candidate(text).filter(|(_, strong)| *strong || context).map_or_else(|| text.to_owned(), |(value, _)| value)
}

pub(crate) fn path_labels(path: &str) -> String {
    let context = has_context(path);
    // Preserve component boundaries; this string is strictly a display value.
    path.split_inclusive(['\\', '/']).map(|part| {
        let core = part.trim_end_matches(['\\', '/']);
        format!("{}{}", label(core, context), &part[core.len()..])
    }).collect()
}

pub(crate) fn asset_labels(metadata: &mut Value, name: &str, path: &str) {
    let leaf = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = leaf.rsplit_once('.').map_or(leaf, |(stem, _)| stem);
    let context = has_context(path);
    if let Some(object) = metadata.as_object_mut() {
        object.insert("display_name".into(), Value::String(label(name, name == stem && context)));
        object.insert("source_display_name".into(), Value::String(label(leaf, context)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_only_reversible_archive_labels_and_preserves_identity() {
        let path = r"E:\动作\僋儕僗儅僗\塊寧.vpd";
        let mut metadata = serde_json::json!({});
        asset_labels(&mut metadata, "塊寧", path);
        assert_eq!(metadata["display_name"], "卯月");
        assert_eq!(metadata["source_display_name"], "卯月.vpd");
        assert_eq!(path_labels(path), r"E:\动作\クリスマス\卯月.vpd");
        assert_eq!(label("帪塉僋儕僗儅僗暈", false), "時雨クリスマス服");
        assert_eq!(label("塊寧", false), "塊寧"); // ambiguous without context
        for normal in ["中文动作测试", "模型与场景", "普通の撮影ポーズ4", "初音ミク", "Pose#2 (Blue)", "动作.vmd"] {
            assert_eq!(label(normal, true), normal);
        }
        assert_eq!(path, r"E:\动作\僋儕僗儅僗\塊寧.vpd");
    }
}

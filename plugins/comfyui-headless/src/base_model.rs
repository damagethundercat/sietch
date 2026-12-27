//! Canonical LoRA base-model names, shared by every listing and filter.

fn is_generic(raw: &str) -> bool {
    ["", "unknown", "other", "custom", "unspecified"]
        .iter()
        .any(|s| raw.trim().eq_ignore_ascii_case(s))
}
/// Maps a known family alias to its display name, ignoring case, spaces, hyphens and
/// underscores. Only the first path segment counts, so `Anima/style` is `Anima`.
fn family(raw: &str) -> Option<&'static str> {
    let key: String = raw
        .split(['/', '\\'])
        .next()?
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect();
    Some(match key.as_str() {
        "moss" | "mossimage" | "mossimagebase" => "MOSS",
        k if k.starts_with("mossimagesft") || k.starts_with("mosssft") => "MOSS",
        "h3" | "minimaxh3" | "h3ref2va" | "h3fl2va" | "minimaxh3ref2va" | "minimaxh3fl2va" => {
            "MiniMax H3"
        }
        "krea2" | "kroma" => "Krea 2",
        "qwen2.1" | "qwenimage" | "qwenimage2" | "qwenimage2.1" | "qwenimage21edit" => "Qwen 2.1",
        "anima" | "animabase" | "anima29b" | "animapreview" => "Anima",
        "ltx2.5" => "LTX 2.5",
        "ideogram4" | "ideogram4.6" => "Ideogram 4.6",
        _ => return None,
    })
}
fn canonical(raw: &str) -> Option<String> {
    let raw = raw.trim();
    (!is_generic(raw)).then(|| family(raw).unwrap_or(raw).to_owned())
}
/// Canonical base model of a LoRA. Missing or generic metadata falls back to the top-level
/// folder. Without a usable folder, an explicit generic value stays `Unknown`.
pub fn normalize_base_model(raw: Option<&str>, folder: &str) -> Option<String> {
    let raw = raw.map(str::trim).filter(|s| !s.is_empty());
    raw.and_then(canonical)
        .or_else(|| canonical(folder.split(['/', '\\']).find(|s| !s.is_empty())?))
        .or_else(|| raw.map(|_| "Unknown".to_owned()))
}
/// Normalizes the first specific value among metadata sources in priority order.
pub fn resolve_base_model(sources: &[Option<&str>], folder: &str) -> Option<String> {
    let mut present = sources.iter().flatten().copied();
    let raw = present
        .clone()
        .find(|s| !is_generic(s))
        .or_else(|| present.next());
    normalize_base_model(raw, folder)
}
/// Whether an item's normalized base model passes a requested filter, legacy names included.
pub fn matches_base_model(requested: Option<&str>, actual: Option<&str>) -> bool {
    normalize_base_model(requested, "").is_none_or(|want| {
        normalize_base_model(actual, "")
            .is_some_and(|have| have.to_lowercase() == want.to_lowercase())
    })
}

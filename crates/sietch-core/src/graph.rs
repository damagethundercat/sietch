//! Read-only views of a single board revision. Edges and membership are derived locally.
use crate::model::*;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Scope {
    #[default]
    Summary,
    Selection,
    Section,
    Lineage,
    All,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CursorInput {
    Num(usize),
    Text(String),
}
fn parse_cursor<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<usize>, D::Error> {
    match Option::<CursorInput>::deserialize(d)? {
        None => Ok(None),
        Some(CursorInput::Num(n)) => Ok(Some(n)),
        Some(CursorInput::Text(s)) => s
            .trim()
            .parse::<usize>()
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GraphQuery {
    #[serde(default)]
    scope: Scope,
    section_id: Option<String>,
    root_id: Option<String>,
    depth: Option<usize>,
    media_kind: Option<MediaKind>,
    stage: Option<ArtifactStage>,
    #[serde(default, deserialize_with = "parse_cursor")]
    cursor: Option<usize>,
    limit: Option<usize>,
}

#[derive(Default)]
struct Links<'a> {
    parents: Vec<&'a str>,
    children: Vec<&'a str>,
    masks: Vec<&'a str>,
    missing: usize,
}
type Index<'a> = HashMap<&'a str, Links<'a>>;

fn index(board: &SpaceBoard) -> Index<'_> {
    let mut map: Index = board
        .artifacts
        .iter()
        .map(|a| (a.id.as_str(), Links::default()))
        .collect();
    for a in &board.artifacts {
        let mut parents = Vec::new();
        for id in &a.parent_ids {
            if let Some(parent) = map.get_mut(id.as_str()) {
                parent.children.push(&a.id);
                parents.push(id.as_str());
            }
        }
        let entry = map.get_mut(a.id.as_str()).unwrap();
        entry.missing = a.parent_ids.len() - parents.len();
        entry.parents = parents;
        if let Some(target) = a.mask_for_id.as_deref().and_then(|id| map.get_mut(id)) {
            target.masks.push(&a.id);
        }
    }
    map
}

// Walk separately so a common ancestor does not pull in siblings. Each direction
// has its own visited set for cycles and for roots that are related to each other.
fn lineage<'a>(map: &Index<'a>, roots: HashSet<&'a str>, depth: usize) -> HashSet<&'a str> {
    let mut result = roots.clone();
    for up in [true, false] {
        let mut seen = roots.clone();
        let mut frontier: Vec<_> = roots.iter().copied().collect();
        for _ in 0..depth {
            let mut next = Vec::new();
            for id in frontier {
                let Some(edges) = map.get(id) else { continue };
                for &other in if up { &edges.parents } else { &edges.children } {
                    if seen.insert(other) {
                        next.push(other);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        result.extend(seen);
    }
    result
}

#[derive(Default)]
struct Membership<'a> {
    inside: Vec<&'a str>,
    ambiguous: bool,
}

fn membership(sections: &[CanvasSection], x: f64, y: f64, w: f64, h: f64) -> Membership<'_> {
    let mut m = Membership::default();
    for s in sections {
        if x >= s.x && y >= s.y && x + w <= s.x + s.w && y + h <= s.y + s.h {
            m.ambiguous |= !m.inside.is_empty();
            m.inside.push(&s.id);
        } else if x < s.x + s.w && y < s.y + s.h && x + w > s.x && y + h > s.y {
            m.ambiguous = true;
        }
    }
    m
}

fn aspect(width: u32, height: u32) -> String {
    let (mut a, mut b) = (width, height);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    format!("{}:{}", width / a, height / a)
}

fn artifact(a: &CanvasArtifact, links: &Links, m: &Membership, blind: bool, full: bool) -> Value {
    if blind {
        return json!({"id":a.id, "redacted":true});
    }
    let mut v = if full {
        json!(a)
    } else {
        json!({"id":a.id, "label":a.label})
    };
    v["kind"] = json!(a.media_kind);
    v["section"] = json!(m.inside.first());
    v["sectionAmbiguous"] = json!(m.ambiguous);
    v["parents"] = json!(links.parents);
    v["children"] = json!(links.children);
    v["masks"] = json!(links.masks);
    if links.missing > 0 {
        v["missingParentsCount"] = json!(links.missing);
    }
    if a.width > 0 && a.height > 0 {
        v["size"] = json!([a.width, a.height]);
        v["aspect"] = json!(aspect(a.width, a.height));
    }
    if let Some(r) = &a.recipe {
        if let Some(stage) = r.stage {
            v["stage"] = json!(stage);
        }
        if let Some(model) = &r.model {
            v["model"] = json!(model);
        }
        if let Some(method) = &r.method {
            v["method"] = json!(method);
        }
        if let Some(plugin) = &r.plugin_id {
            v["pluginId"] = json!(plugin);
        }
    }
    if let Some(duration) = a.duration_secs {
        v["durationSecs"] = json!(duration);
    }
    v
}

fn note(n: &CanvasNote, m: &Membership, full: bool) -> Value {
    let mut v = if full {
        json!(n)
    } else {
        json!({"id":n.id,"preview":n.text.chars().take(120).collect::<String>()})
    };
    v["kind"] = json!("note");
    v["section"] = json!(m.inside.first());
    v["title"] = json!(n
        .text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect::<String>());
    v
}

pub(crate) fn inspect(board: &SpaceBoard, blind: bool, ids: &str) -> Result<Value> {
    let ids: Vec<_> = ids.split(',').map(str::trim).collect();
    ensure!(
        ids.len() <= 10 && ids.iter().all(|id| !id.is_empty()),
        "Expected 1 to 10 item IDs"
    );
    let map = index(board);
    let mut items = Vec::new();
    let mut missing = Vec::new();
    for id in ids {
        if let Some(a) = board.artifacts.iter().find(|a| a.id == id) {
            let m = membership(&board.sections, a.x, a.y, a.w, a.h);
            items.push(artifact(a, &map[id], &m, blind, true));
        } else if let Some(n) = board.notes.iter().find(|n| n.id == id) {
            items.push(note(
                n,
                &membership(&board.sections, n.x, n.y, n.w, n.h),
                true,
            ));
        } else if let Some(s) = board.sections.iter().find(|s| s.id == id) {
            let mut v = json!(s);
            v["kind"] = json!("section");
            items.push(v);
        } else {
            missing.push(id);
        }
    }
    Ok(json!({"seq":board.seq,"items":items,"missing":missing}))
}

pub(crate) fn graph(
    board: &SpaceBoard,
    selection: &SelectionSnapshot,
    blind: bool,
    q: GraphQuery,
) -> Result<Value> {
    let section = q.section_id.as_deref().filter(|id| !id.trim().is_empty());
    let root = q.root_id.as_deref().filter(|id| !id.trim().is_empty());
    ensure!(
        q.scope != Scope::Section || section.is_some(),
        "sectionId required"
    );
    ensure!(
        q.scope != Scope::Lineage || root.is_some(),
        "rootId required"
    );
    let map = index(board);
    let depth = q.depth.unwrap_or(1).min(6);
    let selected = match q.scope {
        Scope::Lineage => lineage(&map, root.into_iter().collect(), depth),
        Scope::Selection | Scope::Summary => {
            let ids = selection.artifact_ids.iter().map(String::as_str).collect();
            if q.scope == Scope::Summary {
                ids
            } else {
                lineage(&map, ids, depth)
            }
        }
        _ => HashSet::new(),
    };
    let matches = |m: &Membership, chosen: bool| {
        let in_section = section.is_none_or(|id| m.inside.contains(&id));
        match q.scope {
            Scope::Summary | Scope::Lineage => chosen,
            Scope::Selection => {
                in_section
                    && (chosen
                        || selection
                            .section_ids
                            .iter()
                            .any(|id| m.inside.contains(&id.as_str())))
            }
            Scope::Section | Scope::All => in_section,
        }
    };
    let offset = q.cursor.unwrap_or(0);
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let mut items = Vec::new();
    let mut total = 0usize;
    let mut counts = HashMap::new();
    let mut kinds = HashMap::from([("image", 0usize), ("video", 0), ("audio", 0), ("mask", 0)]);
    let mut stages = HashMap::from([("draft", 0usize), ("final", 0), ("none", 0)]);
    let mut record = |m: &Membership<'_>, chosen: bool, eligible: bool| {
        if !eligible || !matches(m, chosen) {
            return false;
        }
        total += 1;
        total > offset && total - offset <= limit
    };
    for a in &board.artifacts {
        let stage = a.recipe.as_ref().and_then(|r| r.stage);
        let kind = match a.media_kind {
            MediaKind::Image => "image",
            MediaKind::Video => "video",
            MediaKind::Audio => "audio",
            MediaKind::Mask => "mask",
        };
        let stage_name = match stage {
            Some(ArtifactStage::Draft) => "draft",
            Some(ArtifactStage::Final) => "final",
            None => "none",
        };
        *kinds.entry(kind).or_default() += 1;
        *stages.entry(stage_name).or_default() += 1;
        let m = membership(&board.sections, a.x, a.y, a.w, a.h);
        for &id in &m.inside {
            counts.entry(id).or_insert((0usize, 0usize)).0 += 1;
        }
        let chosen = selected.contains(a.id.as_str());
        let eligible = q.media_kind.is_none_or(|k| k == a.media_kind)
            && q.stage.is_none_or(|s| Some(s) == stage);
        if record(&m, chosen, eligible) {
            items.push(artifact(a, &map[a.id.as_str()], &m, blind, false));
        }
    }
    for n in &board.notes {
        let m = membership(&board.sections, n.x, n.y, n.w, n.h);
        for &id in &m.inside {
            counts.entry(id).or_default().1 += 1;
        }
        if record(
            &m,
            selection.note_ids.contains(&n.id),
            q.scope != Scope::Lineage && q.media_kind.is_none() && q.stage.is_none(),
        ) {
            items.push(note(n, &m, false));
        }
    }
    let sections: Vec<_> = board
        .sections
        .iter()
        .map(|s| {
            let (artifacts, notes) = counts.get(s.id.as_str()).copied().unwrap_or_default();
            json!({
                "id": s.id, "title": s.title, "x": s.x, "y": s.y, "w": s.w, "h": s.h,
                "artifactCount": artifacts, "noteCount": notes
            })
        })
        .collect();
    let next = offset.saturating_add(items.len());
    let mut result = json!({
        "seq": board.seq, "scope": q.scope,
        "counts": {
            "artifacts": board.artifacts.len(), "notes": board.notes.len(),
            "sections": sections.len(), "byKind": kinds, "byStage": stages
        },
        "sections": sections, "total": total, "items": items,
        "nextCursor": (next < total).then(|| next.to_string())
    });
    if blind {
        result["blindMode"] = json!(true);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> SpaceBoard {
        let card = |id: &str, parents: &[&str], x: f64| CanvasArtifact {
            id: id.into(),
            parent_ids: parents.iter().map(|s| s.to_string()).collect(),
            x,
            y: 10.,
            w: 20.,
            h: 20.,
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        let section = |id: &str, x| CanvasSection {
            id: id.into(),
            title: id.into(),
            x,
            w: 100.,
            h: 100.,
            ..Default::default()
        };
        SpaceBoard {
            seq: 42,
            sections: vec![section("s", 0.), section("t", 50.)],
            artifacts: vec![
                card("top", &[], 0.),
                card("a", &["top"], 60.),
                CanvasArtifact {
                    media_kind: MediaKind::Video,
                    duration_secs: Some(3.5),
                    label: Some("private label".into()),
                    file_path: "private path".into(),
                    annotation: Some("private annotation".into()),
                    recipe: Some(ArtifactRecipe {
                        stage: Some(ArtifactStage::Draft),
                        prompt: Some("private prompt".into()),
                        params: Some(json!({"seed":7})),
                        metadata: Some(json!({"x":true})),
                        ..Default::default()
                    }),
                    ..card("b", &["a", "deleted"], 140.)
                },
                card("c", &["b"], 160.),
                card("d", &["c"], 200.),
                card("sibling", &["a"], 210.),
                CanvasArtifact {
                    media_kind: MediaKind::Mask,
                    mask_for_id: Some("b".into()),
                    ..card("mask", &[], 220.)
                },
            ],
            notes: vec![CanvasNote {
                id: "n".into(),
                text: "\u{d55c}".repeat(150),
                x: 5.,
                y: 5.,
                w: 20.,
                h: 20.,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn query(q: Value, s: &SelectionSnapshot) -> Value {
        graph(&board(), s, false, serde_json::from_value(q).unwrap()).unwrap()
    }

    #[test]
    fn summary_selection_and_sections() {
        let empty = SelectionSnapshot::default();
        let summary = query(json!({}), &empty);
        assert_eq!(summary["seq"], 42);
        assert_eq!(summary["scope"], "summary");
        assert_eq!(summary["items"], json!([]));
        assert_eq!(
            summary["counts"]["byKind"],
            json!({"image":5,"mask":1,"video":1,"audio":0})
        );
        assert_eq!(
            summary["counts"]["byStage"],
            json!({"draft":1,"final":0,"none":6})
        );
        assert_eq!(summary["sections"][0]["artifactCount"], 2);
        assert_eq!(summary["sections"][0]["noteCount"], 1);
        let s = SelectionSnapshot {
            artifact_ids: vec!["b".into()],
            note_ids: vec!["n".into()],
            ..Default::default()
        };
        let page = query(json!({}), &s);
        assert_eq!(page["total"], 2);
        assert_eq!(page["items"][0]["id"], "b");
        assert_eq!(
            page["items"][1]["preview"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            120
        );
        assert!(page["items"][1].get("text").is_none());
        assert_eq!(query(json!({"scope":"selection"}), &s)["total"], 4);
        assert_eq!(
            query(json!({"scope":"selection","depth":0}), &s)["total"],
            2
        );
        assert_eq!(
            query(json!({"scope":"selection","sectionId":"s"}), &s)["total"],
            2
        );
        let section = query(json!({"scope":"section","sectionId":"s"}), &empty);
        assert_eq!(section["total"], 3);
        assert_eq!(section["items"][0]["sectionAmbiguous"], false);
        assert_eq!(section["items"][1]["section"], "s");
        assert_eq!(section["items"][1]["sectionAmbiguous"], true);
        assert_eq!(section["items"][2]["kind"], "note");
        let selected_section = SelectionSnapshot {
            section_ids: vec!["t".into()],
            ..Default::default()
        };
        assert_eq!(
            query(json!({"scope":"selection"}), &selected_section)["total"],
            1
        );
        assert_eq!(
            query(json!({"scope":"all","sectionId":"t"}), &empty)["total"],
            1
        );
    }

    #[test]
    fn lineage_filters_and_paging() {
        let run = |q| query(q, &Default::default());
        let page = run(json!({"scope":"lineage","rootId":"b"}));
        assert_eq!(page["total"], 3);
        let b = &page["items"][1];
        assert_eq!(b["parents"], json!(["a"]));
        assert_eq!(b["children"], json!(["c"]));
        assert_eq!(b["masks"], json!(["mask"]));
        assert_eq!(b["missingParentsCount"], 1);
        assert_eq!(b["aspect"], "16:9");
        assert_eq!(b["size"], json!([1920, 1080]));
        assert_eq!(b["durationSecs"], 3.5);
        assert_eq!(b["sectionAmbiguous"], true);
        assert!(b["section"].is_null());
        assert!(b.get("recipe").is_none());
        let deep = run(json!({"scope":"lineage","rootId":"b","depth":2}));
        assert_eq!(deep["total"], 5);
        assert_eq!(deep["items"][0]["id"], "top");
        assert_eq!(deep["items"][4]["id"], "d");
        let page = run(json!({"scope":"all","mediaKind":"image","limit":3}));
        assert_eq!(page["total"], 5);
        assert_eq!(page["nextCursor"], "3");
        let next = run(json!({"scope":"all","mediaKind":"image","limit":3,"cursor":3}));
        assert_eq!(next["items"][0]["id"], "d");
        assert_eq!(next["nextCursor"], Value::Null);
        assert_eq!(run(json!({"scope":"all","stage":"draft"}))["total"], 1);
        assert_eq!(run(json!({"scope":"all","stage":"final"}))["total"], 0);
        assert_eq!(aspect(900, 1600), "9:16");
        assert_eq!(aspect(64, 64), "1:1");
        assert_eq!(aspect(800, 600), "4:3");
    }

    #[test]
    fn bounded_depth_cycles_and_page_limits() {
        let mut b = SpaceBoard::default();
        for i in 0..105 {
            b.artifacts.push(CanvasArtifact {
                id: i.to_string(),
                parent_ids: if i == 0 {
                    vec![]
                } else {
                    vec![(i - 1).to_string()]
                },
                ..Default::default()
            });
        }
        let q = GraphQuery {
            scope: Scope::Lineage,
            root_id: Some("0".into()),
            depth: Some(99),
            ..Default::default()
        };
        assert_eq!(
            graph(&b, &Default::default(), false, q).unwrap()["total"],
            7
        );
        b.artifacts[0].parent_ids.push("1".into());
        let run = |q| {
            graph(
                &b,
                &Default::default(),
                false,
                serde_json::from_value(q).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            run(json!({"scope":"lineage","rootId":"0","depth":4}))["total"],
            5
        );
        for (limit, expected) in [(0, 1), (200, 100)] {
            let page = run(json!({"scope":"all","limit":limit}));
            assert_eq!(page["items"].as_array().unwrap().len(), expected);
            assert_eq!(page["nextCursor"], expected.to_string());
        }
        assert_eq!(run(json!({"scope":"all"}))["nextCursor"], "20");
    }

    #[test]
    fn details_and_blind_views() {
        let b = board();
        let full = inspect(&b, false, "b,n,s,absent").unwrap();
        assert_eq!(full["seq"], 42);
        assert_eq!(full["missing"], json!(["absent"]));
        let a = &full["items"][0];
        assert_eq!(a["recipe"]["params"]["seed"], 7);
        assert_eq!(a["recipe"]["metadata"]["x"], true);
        assert_eq!(a["recipe"]["prompt"], "private prompt");
        assert_eq!(a["filePath"], "private path");
        assert_eq!(a["annotation"], "private annotation");
        assert_eq!(a["masks"], json!(["mask"]));
        let hidden = inspect(&b, true, "b,n,s").unwrap();
        assert_eq!(hidden["items"][0], json!({"id":"b","redacted":true}));
        assert_eq!(hidden["items"][1]["text"], b.notes[0].text);
        assert_eq!(hidden["items"][2]["kind"], "section");
        let page = graph(
            &b,
            &Default::default(),
            true,
            GraphQuery {
                scope: Scope::All,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page["blindMode"], true);
        assert_eq!(page["items"][2], hidden["items"][0]);
        assert!(!page.to_string().contains("private"));
    }

    #[test]
    fn cursor_accepts_string_and_number() {
        let s: GraphQuery = serde_json::from_value(json!({"cursor": "20"})).unwrap();
        let n: GraphQuery = serde_json::from_value(json!({"cursor": 20})).unwrap();
        let none: GraphQuery = serde_json::from_value(json!({})).unwrap();
        assert_eq!(s.cursor, Some(20));
        assert_eq!(n.cursor, Some(20));
        assert_eq!(none.cursor, None);
        assert!(serde_json::from_value::<GraphQuery>(json!({"cursor": "bad"})).is_err());
    }
}

use super::*;
use std::collections::HashSet;

pub(super) struct Edge {
    node: String,
    input: String,
    original: V,
    chain: Vec<String>,
    save: bool,
}

pub(super) fn edges(r: &Recipe, g: &V) -> Result<Vec<Edge>> {
    let mut edges = vec![];
    for (id, n) in g.as_object().context("Expected graph")? {
        let hook = r.output_hook.as_ref();
        let class = field(n, "class_type");
        if let Some(h) = hook {
            if h.node != *id {
                continue;
            }
        } else if !matches!(
            class,
            Some("SaveImage" | "PreviewImage" | "VHS_VideoCombine")
        ) {
            continue;
        }
        let input = hook.map_or("images", |h| h.input.as_str());
        let mut link = &n["inputs"][input];
        if source(link).is_none() && hook.is_none() {
            continue;
        }
        ensure!(
            source(link).is_some_and(|id| g.get(id).is_some()),
            "Invalid output link"
        );
        let explicit_node = hook.and_then(|h| h.upscale_node.as_deref());
        if let Some(expected) = explicit_node {
            ensure!(
                source(link) == Some(expected),
                "outputHook.upscaleNode does not feed output"
            );
        }
        let pre = hook.and_then(|h| h.pre_upscale.as_ref()).map(|p| json!(p));
        if let Some(pre) = &pre {
            ensure!(
                source(pre).is_some_and(|from| from != id && g.get(from).is_some()),
                "Invalid outputHook.preUpscale"
            );
        }
        let mut chain = vec![];
        let mut seen = HashSet::new();
        while let Some(up) = source(link) {
            if pre.as_ref() == Some(link) {
                break;
            }
            ensure!(seen.insert(up), "Loop in upscale chain");
            let node = &g[up];
            let kind = field(node, "class_type")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let explicit = chain.is_empty() && (explicit_node.is_some() || pre.is_some());
            if !explicit && !kind.contains("upscale") && !kind.contains("imagescale") {
                break;
            }
            chain.push(up.to_owned());
            let next = ["image", "images"]
                .iter()
                .map(|k| &node["inputs"][k])
                .find(|v| source(v).is_some());
            if next.is_none() && pre.is_some() {
                break;
            }
            link = next.context("Cannot bypass upscaler; set outputHook.preUpscale")?;
        }
        edges.push(Edge {
            node: id.clone(),
            input: input.into(),
            original: pre.unwrap_or_else(|| link.clone()),
            chain,
            save: hook.is_some() || class == Some("SaveImage"),
        });
    }
    ensure!(
        r.output_hook.is_none() || !edges.is_empty(),
        "Missing outputHook node"
    );
    Ok(edges)
}

pub(super) fn capabilities(r: &Recipe) -> (bool, bool) {
    let edges = edges(r, &r.workflow).unwrap_or_default();
    (
        edges.iter().any(|e| !e.chain.is_empty()),
        edges
            .iter()
            .any(|e| e.save && source(&e.original).is_some_and(|id| r.workflow.get(id).is_some())),
    )
}

fn ratio(p: &V, model: &str) -> Result<Option<f64>> {
    let Some(scale) = p
        .get("upscaleTargetScale")
        .filter(|v| !v.is_null())
        .or_else(|| p.get("upscaleScale").filter(|v| !v.is_null()))
    else {
        return Ok(None);
    };
    let target = scale
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.1 && *v <= 8.0)
        .context("Invalid upscale target scale")?;
    let label = model
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let factor = [2, 3, 4, 8]
        .into_iter()
        .find(|n| label.contains(&format!("{n}x")) || label.contains(&format!("x{n}")))
        .unwrap_or(4);
    let ratio = target / factor as f64;
    Ok(((ratio - 1.).abs() > 1e-6).then_some(ratio))
}

pub(super) fn apply(r: &Recipe, g: &mut V, p: &V) -> Result<()> {
    let mode = match p.get("upscaleMode").filter(|v| !v.is_null()) {
        None if p["upscaleEnabled"] == false => "off",
        None => "workflow",
        Some(v) => v.as_str().context("Invalid upscaleMode")?,
    };
    if mode == "workflow" {
        return Ok(());
    }
    ensure!(matches!(mode, "off" | "model"), "Invalid upscaleMode");
    let edges = edges(r, g)?;
    let mut ids = (1u64..)
        .map(|n| n.to_string())
        .filter(|id| r.workflow.get(id).is_none());
    let mut remove = vec![];
    let loader = if mode == "model" {
        let name = field(p, "upscaleModel").context("Missing upscaleModel")?;
        ensure!(
            edges.iter().any(|e| e.save),
            "No SaveImage edge; set outputHook"
        );
        let id = ids.next().unwrap();
        g[&id] = json!({"class_type":"UpscaleModelLoader","inputs":{"model_name":name}});
        Some((id, ratio(p, name)?))
    } else {
        None
    };
    for e in edges {
        let mut link = e.original;
        if let Some((loader, scale)) = loader.as_ref().filter(|_| e.save) {
            ensure!(
                source(&link).is_some_and(|id| r.workflow.get(id).is_some()),
                "Invalid pre-upscale source"
            );
            let id = ids.next().unwrap();
            g[&id] = json!({"class_type":"ImageUpscaleWithModel","inputs":{"upscale_model":[loader,0],"image":link}});
            link = json!([id, 0]);
            if let Some(scale) = scale {
                let id = ids.next().unwrap();
                g[&id] = json!({"class_type":"ImageScaleBy","inputs":{"upscale_method":"lanczos","scale_by":scale,"image":link}});
                link = json!([id, 0]);
            }
        } else if mode == "model" {
            continue;
        }
        g[&e.node]["inputs"][&e.input] = link;
        for id in e.chain {
            if let Some(loader) = source(&g[&id]["inputs"]["upscale_model"]) {
                if g[loader]["class_type"] == "UpscaleModelLoader" {
                    remove.push(loader.to_owned());
                }
            }
            remove.push(id);
        }
    }
    // Prune only previously connected nodes, keeping consumers on other branches.
    let nodes = g.as_object_mut().unwrap();
    loop {
        let before = nodes.len();
        let referenced: HashSet<_> = nodes
            .values()
            .flat_map(|n| n["inputs"].as_object().into_iter().flat_map(|m| m.values()))
            .filter_map(source)
            .map(str::to_owned)
            .collect();
        for id in &remove {
            if !referenced.contains(id) {
                nodes.remove(id);
            }
        }
        if nodes.len() == before {
            break;
        }
    }
    Ok(())
}

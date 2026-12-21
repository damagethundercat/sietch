use super::*;

fn import(p: &V) -> Result<V> {
    let graph: V = serde_json::from_slice(&fs::read(field(p, "path").context("Missing path")?)?)?;
    if let Some(nodes) = graph["nodes"].as_array() {
        let active:Vec<_>=nodes.iter().filter(|n|n["mode"].as_i64().unwrap_or(0)==0).map(|n|json!({"id":n["id"],"type":n["type"],"widgets_values":n["widgets_values"],"inputs":n["inputs"]})).collect();
        return Ok(json!({"format":"ui","nodes":active,"links":graph["links"]}));
    }
    let graph = graph.get("prompt").unwrap_or(&graph);
    recipes::validate_graph(graph)?;
    Ok(json!({"format":"api","workflow":graph}))
}

fn inspect(c: &V, p: &V) -> Result<V> {
    server::ready(c, &AtomicBool::new(false))?;
    let data: V = serde_json::from_reader(
        server::request("GET", server::base(c), "object_info", 30000)
            .call()?
            .into_reader(),
    )?;
    let q = field(p, "query").unwrap_or("").to_lowercase();
    let limit = p["limit"].as_i64().unwrap_or(20).clamp(1, 100) as usize;
    let mut items = vec![];
    let mut total = 0;
    for (name, n) in data.as_object().context("Invalid object_info")? {
        if ![
            name,
            field(n, "category").unwrap_or(""),
            field(n, "display_name").unwrap_or(""),
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(&q))
        {
            continue;
        }
        total += 1;
        if items.len() < limit {
            let keys = |k: &str| {
                n["input"][k]
                    .as_object()
                    .map(|m| m.keys().collect::<Vec<_>>())
                    .unwrap_or_default()
            };
            items.push(json!({"name":name,"category":n["category"],"required":keys("required"),"optional":keys("optional")}))
        }
    }
    Ok(json!({"items":items,"total":total,"returned":items.len(),"truncated":total>items.len()}))
}
pub fn query(c: &V, action: &str, p: &V) -> Result<V> {
    let path = recipes::store_path(c);
    match action {
        "list_loras" => {
            let query = field(p, "query").unwrap_or_default().trim().to_lowercase();
            let limit = p["limit"].as_i64().unwrap_or(50).clamp(1, 200) as usize;
            let mut items = discovery::dir(c)
                .as_deref()
                .map(discovery::loras)
                .unwrap_or_default();
            items.retain(|item| {
                item["name"]
                    .as_str()
                    .unwrap()
                    .to_lowercase()
                    .contains(&query)
            });
            let total = items.len();
            items.truncate(limit);
            return Ok(
                json!({"items":items,"total":total,"returned":items.len(),"truncated":total>items.len()}),
            );
        }
        "import_workflow" => return import(p),
        "inspect_nodes" => return inspect(c, p),
        "describe" | "doctor" => {}
        _ => return recipes::action(&path, action, p),
    }
    let dir = discovery::dir(c);
    let python = discovery::python(c, dir.as_deref());
    let count = dir.as_deref().and_then(|d| discovery::count(d).ok());
    let url = server::base(c);
    let online = server::reachable(url);
    let available = online || (dir.is_some() && python.is_some());
    let store = recipes::load(&path);
    let healthy = available && store.is_ok();
    let check = |name: &str, ok: bool, detail: String| json!({"name":name,"ok":ok,"detail":detail});
    let location = |p: &Option<PathBuf>| {
        p.as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Not found".into())
    };
    let doctor = [
        check("ComfyUI", dir.is_some(), location(&dir)),
        check("Python", python.is_some(), location(&python)),
        check("Server", online, url.into()),
        check(
            "Custom nodes",
            count.is_some(),
            count.map_or_else(|| "Unknown".into(), |n| n.to_string()),
        ),
        check(
            "Saved recipes",
            store.is_ok(),
            store
                .as_ref()
                .map(|s| s.recipes.len().to_string())
                .unwrap_or_else(|e| e.to_string()),
        ),
    ];
    if action == "doctor" {
        return Ok(json!({"doctor":doctor,"healthy":healthy}));
    }
    let manifest: V = serde_json::from_str(include_str!("../sietch-plugin.json"))?;
    let mut settings = manifest["settingsSchema"].clone();
    for f in settings.as_array_mut().unwrap() {
        let detected = match field(f, "key") {
            Some("comfyDir") => &dir,
            Some("pythonPath") => &python,
            _ => continue,
        };
        if let Some(path) = detected {
            f["defaultValue"] = json!(path)
        }
    }
    let store = store.unwrap_or_default();
    let options = store
        .recipes
        .keys()
        .map(|n| json!({"label":n,"value":n}))
        .collect::<Vec<_>>();
    let loras = dir
        .as_deref()
        .map(discovery::loras)
        .unwrap_or_default()
        .iter()
        .map(|l| json!({"value":l["name"],"label":l["label"],"hint":l["folder"]}))
        .collect::<Vec<_>>();
    let actions = json!([
    {"id":"list_loras","label":"LoRA 검색","description":"Search LoRA relative paths","paramsSchema":[{"key":"query","kind":"text","label":"검색"},{"key":"limit","kind":"number","label":"개수","min":1,"max":200,"defaultValue":50}]},
    {"id":"doctor","label":"진단","description":"Probe installation and server without launching"},
    {"id":"list_recipes","label":"레시피 목록","description":"Read saved recipes and default"},
    {"id":"save_recipe","label":"레시피 저장","description":"Save API workflow with name, mediaKind, bindings and optional defaults","paramsSchema":[{"key":"recipe","kind":"text","label":"Recipe JSON","required":true},{"key":"setDefault","kind":"boolean","label":"기본값"}]},
    {"id":"delete_recipe","label":"레시피 삭제","description":"Remove a recipe by name","paramsSchema":[{"key":"name","kind":"text","label":"이름","required":true}]},
    {"id":"inspect_nodes","label":"노드 검색","resourceGroup":"gpu-vram","description":"Search node names, categories and display names","paramsSchema":[{"key":"query","kind":"text","label":"검색"},{"key":"limit","kind":"number","label":"개수","min":1,"max":100,"defaultValue":20}]},
    {"id":"import_workflow","label":"워크플로 가져오기","description":"Read API graph or summarize active UI nodes","paramsSchema":[{"key":"path","kind":"path","required":true,"label":"JSON"}]}
    ]);
    let schema = json!([
    {"key":"recipe","kind":"select","required":true,"label":"레시피","options":options,"defaultValue":store.default},
    {"key":"loras","kind":"loras","label":"LoRA","options":loras},
    {"key":"negativePrompt","kind":"text","label":"네거티브 프롬프트"},
    {"key":"seed","kind":"number","label":"시드","defaultValue":-1,"min":-1,"step":1},
    {"key":"batchCount","kind":"number","label":"배치","min":1,"max":8,"step":1,"defaultValue":1},
    {"key":"width","kind":"number","label":"너비","min":1},
    {"key":"height","kind":"number","label":"높이","min":1},
    {"key":"overrides","kind":"text","label":"추가 바인딩 JSON"}
    ]);
    Ok(
        json!({"panels":manifest["panels"],"healthy":healthy,"doctor":doctor,"settingsSchema":settings,"actions":actions,"resourceGroup":"gpu-vram","idleTimeoutSecs":300,
"generators":[{"modelId":"comfyui-headless:workflow","pluginId":"comfyui-headless","generatorId":"workflow","label":"ComfyUI 워크플로","mediaKind":"image","available":available,"resourceGroup":"gpu-vram","supportsReferences":true,"supportsMask":true,"acceptedReferenceKinds":["image","mask","video"],"paramsSchema":schema}]}),
    )
}

use super::*;

fn schema(name: &str, n: &V) -> V {
    let mut inputs = json!({"required":{},"optional":{}});
    for group in ["required", "optional"] {
        for (key, spec) in n["input"][group].as_object().into_iter().flatten() {
            let mut item = json!({"type":spec[0]});
            if let Some(list) = spec[0].as_array().or_else(|| spec[1]["options"].as_array()) {
                item["type"] = json!("COMBO");
                item["options"] = json!(&list[..list.len().min(60)]);
                if list.len() > 60 {
                    item["optionsTotal"] = json!(list.len());
                }
            }
            for attr in ["default", "min", "max", "step", "tooltip"] {
                if let Some(v) = spec[1].get(attr) {
                    item[attr] = v.clone();
                }
            }
            inputs[group][key] = item;
        }
    }
    let outputs: Vec<_> = n["output"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, t)| json!({"index":i,"type":t,"name":n["output_name"].get(i).unwrap_or(t)}))
        .collect();
    json!({"name":name,"displayName":field(n,"display_name").unwrap_or(name),"category":n["category"],"inputs":inputs,"outputs":outputs})
}
fn inspect(c: &V, p: &V) -> Result<V> {
    let exact = field(p, "exact");
    let names = json_param(&p["names"])?;
    let detailed = exact.is_some() || names.is_array();
    let data = if detailed {
        client::object_info(c).context("ComfyUI server offline")?
    } else {
        server::ready(c, &AtomicBool::new(false), None)?;
        serde_json::from_reader(
            server::request("GET", server::base(c), "object_info", 30000)
                .call()?
                .into_reader(),
        )?
    };
    let q = field(p, "query").unwrap_or("").trim().to_lowercase();
    let limit = p["limit"].as_i64().unwrap_or(20).clamp(1, 100) as usize;
    let mut items = vec![];
    let mut total = 0;
    for (name, n) in data.as_object().context("Invalid object_info")? {
        if detailed {
            if exact == Some(name.as_str())
                || names
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == name))
            {
                total += 1;
                if items.len() < limit {
                    items.push(schema(name, n));
                }
            }
            continue;
        }
        let texts = ["display_name", "category", "description"].map(|key| field(n, key));
        if !std::iter::once(name.as_str())
            .chain(texts.into_iter().flatten())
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
            items.push(json!({"name":name,"displayName":field(n,"display_name").unwrap_or(name),"category":n["category"],"required":keys("required"),"optional":keys("optional")}))
        }
    }
    Ok(json!({"items":items,"total":total,"returned":items.len(),"truncated":total>items.len()}))
}
pub fn query(c: &V, action: &str, p: &V) -> Result<V> {
    let path = recipes::store_path(c);
    match action {
        "lora_manager_info"
        | "list_lora_library"
        | "update_lora_metadata"
        | "set_lora_preview"
        | "manage_lora"
        | "civitai_lookup"
        | "civitai_download"
        | "list_lora_recipes"
        | "save_lora_recipe"
        | "delete_lora_recipe"
        | "lora_recipe_preview" => return lora_manager::query(c, action, p),
        "list_sampling_options" => return Ok(client::sampling_options(server::base(c))),
        "lora_detail" | "list_loras" | "lora_preview" | "list_models" | "list_workflows" => {
            return discovery::local(c, action, p)
        }
        "warm_server" => return Ok(server::warm(c)),
        "start_server" | "stop_server" | "free_vram" => return server::lifecycle(c, action),
        "search_tags" => return tags::search(c, p),
        "rewrite_prompt" => return prompt_llm::rewrite(c, p),
        "prompt_llm_status" => return Ok(prompt_llm::status(c, p)),
        "import_workflow" => return recipes::import(c, p),
        "import_last_run" => return recipes::last_run(c),
        "create_starter_recipe" => return recipes::starter(c, p),
        "validate_recipe" => return recipes::validate(c, p),
        "list_node_options" | "list_upscalers" => {
            return discovery::node_options(c, p, action == "list_upscalers")
        }
        "model_preview" => return discovery::model_preview(c, p),
        "comfyui_url" => return Ok(server::status(c, p)),
        "inspect_nodes" => return inspect(c, p),
        "describe" | "doctor" => {}
        _ => return recipes::action(&path, action, p),
    }
    let dir = discovery::dir(c);
    let python = discovery::python(c, dir.as_deref());
    let models = dir.as_deref().and_then(discovery::models_dir);
    let count = dir.as_deref().and_then(|d| discovery::count(d).ok());
    let url = server::base(c);
    let stats = server::stats(url);
    let online = stats.is_some();
    // Building the command validates the managed URL, arguments and installation without spawning.
    let available = online || (c["autoStart"] != false && server::command(c).is_ok());
    let server_status = if online {
        "실행 중"
    } else if available {
        "대기 중 (생성 시 자동 시작)"
    } else {
        "연결 불가"
    };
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
        check("modelsDir", models.is_some(), location(&models)),
        check("Python", python.is_some(), location(&python)),
        check("Server", available, format!("{url} · {server_status}")),
        check(
            "Live preview",
            true,
            stats.as_ref().map_or_else(
                || "Checked once the server is running".into(),
                |stats| server::preview_note(url, stats),
            ),
        ),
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
        return Ok(json!({"doctor":doctor,"healthy":healthy,"modelsDir":models}));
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
    let mut guides = serde_json::Map::new();
    let options = store
        .recipes
        .iter()
        .map(|(n, r)| {
            let mut option = json!({"label":n,"value":n});
            if let Some(g) = &r.prompt_guide {
                let id = g.id.as_ref().unwrap_or(n);
                let rev = g.revision.clone().unwrap_or_else(|| {
                    format!(
                        "{:016x}",
                        g.content
                            .bytes()
                            .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64)
                                .wrapping_mul(0x100000001b3))
                    )
                });
                guides.insert(
                    id.clone(),
                    json!({"id":id,"summary":g.summary,"content":g.content,"revision":rev}),
                );
                option["guideId"] = json!(id);
            }
            option
        })
        .collect::<Vec<_>>();
    let loras = dir
        .as_deref()
        .map(discovery::loras)
        .unwrap_or_default()
        .iter()
        .map(|l| json!({"value":l["name"],"label":l["label"],"hint":l["folder"]}))
        .collect::<Vec<_>>();
    let filters = json!([{"key":"query","kind":"text","label":"검색"},{"key":"limit","kind":"number","min":1,"max":200,"label":"개수"}]);
    let name_field = json!({"key":"name","kind":"text","label":"Name","required":true});
    let mut manager_actions = json!([
    {"id":"lora_manager_info","label":"로라 매니저 정보","description":"List folders and Civitai credential status"},
    {"id":"list_lora_library","label":"로라 라이브러리","description":"Search local metadata by query, folder and baseModel with limit and offset","paramsSchema":[{"key":"query","kind":"text","label":"query"},{"key":"folder","kind":"text","label":"folder"},{"key":"baseModel","kind":"text","label":"baseModel"},{"key":"limit","kind":"number","label":"limit"},{"key":"offset","kind":"number","label":"offset"}]},
    {"id":"update_lora_metadata","label":"로라 정보 수정","description":"Edit title, notes, trainedWords or baseModel by relative name","paramsSchema":[{"key":"name","kind":"text","label":"name","required":true},{"key":"title","kind":"text","label":"title"},{"key":"notes","kind":"text","label":"notes"},{"key":"trainedWords","kind":"text","label":"trainedWords"},{"key":"baseModel","kind":"text","label":"baseModel"}]},
    {"id":"set_lora_preview","label":"로라 썸네일 설정","description":"Set or clear a LoRA thumbnail sidecar using previewBase64 or clearPreview","paramsSchema":[{"key":"name","kind":"text","label":"name","required":true},{"key":"previewBase64","kind":"text","label":"previewBase64"},{"key":"clearPreview","kind":"boolean","label":"clearPreview"}]},
    {"id":"manage_lora","label":"로라 파일 관리","description":"Move to targetFolder, rename to newName or delete with sidecars","paramsSchema":[{"key":"op","kind":"text","label":"op","required":true},{"key":"name","kind":"text","label":"name","required":true},{"key":"targetFolder","kind":"text","label":"targetFolder"},{"key":"newName","kind":"text","label":"newName"}]},
    {"id":"civitai_lookup","label":"Civitai 조회","description":"Find versions and local installations","paramsSchema":[{"key":"urlOrId","kind":"text","label":"URL / ID","required":true}]},
    {"id":"civitai_download","label":"Civitai 다운로드","description":"Download version to folder with optional fileName and jobId","paramsSchema":[{"key":"versionId","kind":"number","label":"versionId","required":true},{"key":"folder","kind":"text","label":"folder"},{"key":"fileName","kind":"text","label":"fileName"},{"key":"overwrite","kind":"boolean","label":"overwrite"},{"key":"jobId","kind":"text","label":"jobId"}]},
    {"id":"list_lora_recipes","label":"로라 레시피","description":"Search recipes by query and baseModel","paramsSchema":[{"key":"query","kind":"text","label":"query"},{"key":"baseModel","kind":"text","label":"baseModel"}]},
    {"id":"lora_recipe_preview","label":"로라 레시피 미리보기","description":"Read recipe preview by id","paramsSchema":[{"key":"id","kind":"text","label":"id","required":true}]},
    {"id":"save_lora_recipe","label":"로라 레시피 저장","description":"Save title, loras, prompts, tags and optional previewBase64 by id","paramsSchema":[{"key":"id","kind":"text","label":"id"},{"key":"title","kind":"text","label":"title","required":true},{"key":"baseModel","kind":"text","label":"baseModel"},{"key":"tags","kind":"text","label":"tags"},{"key":"prompt","kind":"text","label":"prompt"},{"key":"negativePrompt","kind":"text","label":"negativePrompt"},{"key":"loras","kind":"text","label":"LoRAs JSON","required":true},{"key":"previewBase64","kind":"text","label":"previewBase64"},{"key":"clearPreview","kind":"boolean","label":"clearPreview"}]},
    {"id":"delete_lora_recipe","label":"로라 레시피 삭제","description":"Delete recipe and preview by id","paramsSchema":[{"key":"id","kind":"text","label":"id","required":true}]},
    ]);
    let mut actions = json!([
    {"id":"get_recipe","label":"Get recipe","description":"Read the full saved recipe","paramsSchema":[name_field]},
    {"id":"set_active_recipe","label":"Select Space recipe","description":"Persist the recipe used for this Space","paramsSchema":[{"key":"spaceDir","kind":"path","label":"Space directory","required":true},{"key":"recipe","kind":"text","label":"Recipe name","required":true}]},
    {"id":"update_recipe_defaults","label":"Update defaults","description":"Merge a JSON object into saved defaults","paramsSchema":[name_field,{"key":"defaults","kind":"text","label":"Defaults JSON","required":true}]},
    {"id":"validate_recipe","label":"Validate recipe","description":"Check links, bindings, required inputs, INT/FLOAT ranges and installed models","paramsSchema":[{"key":"recipe","kind":"text","label":"Recipe JSON","required":true},{"key":"checkServer","kind":"boolean","label":"Check server","defaultValue":true}]},
    {"id":"list_node_options","label":"Node options","description":"List models, samplers and schedulers for the bound nodes","paramsSchema":[{"key":"recipe","kind":"text","label":"Recipe name"}]},
    {"id":"list_upscalers","label":"Upscale models","description":"List live or locally installed upscale models","paramsSchema":[]},
    {"id":"model_preview","label":"Model thumbnail","description":"Read a local model preview","paramsSchema":[name_field,{"key":"kind","kind":"select","label":"Model kind","options":[{"label":"Checkpoint","value":"checkpoint"},{"label":"UNet","value":"unet"}]}]},
    {"id":"import_last_run","label":"Import last run","description":"Read the latest non-Sietch workflow from ComfyUI history","paramsSchema":[]},
    {"id":"create_starter_recipe","label":"Create starter recipe","description":"Save a core txt2img graph without overwriting existing recipes","paramsSchema":[{"key":"checkpoint","kind":"text","label":"Checkpoint"},{"key":"name","kind":"text","label":"Recipe name"}]},
    {"id":"comfyui_url","label":"ComfyUI URL","description":"Get server URL, status and live preview source, optionally start in background","paramsSchema":[{"key":"ensureRunning","kind":"boolean","label":"Start if offline"}]},
    {"id":"warm_server","label":"서버 예열","description":"Start local ComfyUI in the background"},
    {"id":"start_server","resourceGroup":"gpu-vram","label":"서버 시작","description":"Start local ComfyUI"},
    {"id":"stop_server","label":"서버 중지","description":"Stop managed server or unload external models"},
    {"id":"free_vram","label":"VRAM 해제","description":"Unload models without stopping"},
    {"id":"rewrite_prompt","resourceGroup":"gpu-vram","label":"프롬프트 변환","description":"Rewrite or translate a draft with a local Ollama model, following the recipe's promptStyle and promptGuide. Explicit promptStyle and promptGuide win over the recipe","paramsSchema":[{"key":"prompt","kind":"text","label":"프롬프트","required":true},{"key":"recipe","kind":"text","label":"Recipe name"},{"key":"promptStyle","kind":"select","label":"Prompt style","options":[{"label":"Natural","value":"natural"},{"label":"Tags","value":"tags"}]},{"key":"promptGuide","kind":"text","label":"Prompt guide"},{"key":"mode","kind":"select","label":"VRAM mode","options":[{"label":"GPU, unload afterwards","value":"gpu-unload"},{"label":"CPU only","value":"cpu-only"}]},{"key":"model","kind":"text","label":"Ollama model"},{"key":"images","kind":"text","label":"Base64 images JSON array (up to 4)"}]},
    {"id":"prompt_llm_status","label":"프롬프트 변환 상태","description":"Probe Ollama, the configured model and its vision support without loading it"},
    {"id":"lora_preview","label":"LoRA 미리보기","description":"Read sibling thumbnail","paramsSchema":[{"key":"name","kind":"text","label":"LoRA","required":true}]},
    {"id":"search_tags","label":"태그 검색","description":"Search offline tag CSV","paramsSchema":[{"key":"query","kind":"text","label":"검색"},{"key":"limit","kind":"number","label":"개수","max":50,"min":1,"defaultValue":20}]},
    {"id":"list_models","label":"모델 목록","description":"Search local models","paramsSchema":filters},
    {"id":"list_workflows","label":"워크플로 목록","description":"Search local workflows","paramsSchema":filters},
    {"id":"list_sampling_options","label":"Sampling options","description":"List sampler and scheduler names without starting the engine"},
    {"id":"lora_detail","label":"LoRA details","description":"Read local metadata and optionally look up the file hash on Civitai","paramsSchema":[{"key":"name","kind":"text","label":"LoRA","required":true},{"key":"fetchCivitai","kind":"boolean","label":"Civitai","defaultValue":false}]},
    {"id":"list_loras","label":"LoRA 검색","description":"Search LoRA relative paths. baseModels lists the families inside the selected folder","paramsSchema":[{"key":"folder","kind":"text","label":"폴더"},{"key":"baseModel","kind":"text","label":"기반 모델"},{"key":"query","kind":"text","label":"검색"},{"key":"limit","kind":"number","label":"개수","min":1,"max":200,"defaultValue":50}]},
    {"id":"doctor","label":"진단","description":"Probe installation and server without launching. Store reusable checkpoints, diffusion models, text encoders, VAEs and LoRAs under modelsDir (checkpoints/, diffusion_models/, text_encoders/, vae/, loras/) outside Space scratch/ so ComfyUI can load them via POST /generate."},
    {"id":"list_recipes","label":"레시피 목록","description":"Read saved recipes and default"},
    {"id":"save_recipe","label":"레시피 저장","description":"Save API workflow with name, mediaKind, bindings and optional defaults. Optional promptGuide tells agents how to write prompts for the recipe. Pass plain text or {summary, content} with optional id and revision. Optional promptStyle is tags (Danbooru autocomplete in the Studio) or natural (plain sentences). Omit it to infer the style from promptGuide","paramsSchema":[{"key":"recipe","kind":"text","label":"Recipe JSON","required":true},{"key":"setDefault","kind":"boolean","label":"기본값"}]},
    {"id":"delete_recipe","label":"레시피 삭제","description":"Remove a recipe by name","paramsSchema":[{"key":"name","kind":"text","label":"이름","required":true}]},
    {"id":"inspect_nodes","label":"노드 검색","resourceGroup":"gpu-vram","description":"Search class names, display names, categories and descriptions by query, or request schemas by exact class name or names array","paramsSchema":[{"key":"exact","kind":"text","label":"Class name"},{"key":"names","kind":"text","label":"Class names JSON array"},{"key":"query","kind":"text","label":"검색"},{"key":"limit","kind":"number","label":"개수","min":1,"max":100,"defaultValue":20}]},
    {"id":"import_workflow","label":"워크플로 가져오기","description":"Read API graph or summarize active UI nodes","paramsSchema":[{"key":"path","kind":"path","label":"JSON or PNG"},{"key":"content","kind":"text","label":"JSON content"},{"key":"base64Png","kind":"text","label":"Base64 PNG"},{"key":"filename","kind":"text","label":"Source filename"}]}
    ]);
    actions
        .as_array_mut()
        .unwrap()
        .append(manager_actions.as_array_mut().unwrap());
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
        json!({"panels":manifest["panels"],"healthy":healthy,"doctor":doctor,"settingsSchema":settings,"actions":actions,"resourceGroup":"gpu-vram","idleTimeoutSecs":manifest["idleTimeoutSecs"],
"generators":[{"modelId":"comfyui-headless:workflow","pluginId":"comfyui-headless","generatorId":"workflow","label":"ComfyUI 워크플로","mediaKind":"image","available":available,"resourceGroup":"gpu-vram","supportsReferences":true,"supportsMask":true,"acceptedReferenceKinds":["image","mask","video"],"paramsSchema":schema,"promptGuides":guides}]}),
    )
}

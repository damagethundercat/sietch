use super::*;
use tokio::time::Instant as Deadline;

pub(super) type Selections = Arc<Mutex<HashMap<String, (Deadline, SelectionSnapshot)>>>;

impl PluginManager {
    // Entries are ordered by plugin ID and manifests by local hook ID.
    fn matching_hooks(
        &self,
        event: PluginHookEvent,
        kind: Option<MediaKind>,
    ) -> Vec<PluginHookSpec> {
        self.entries
            .lock()
            .unwrap()
            .values()
            .filter(|e| {
                e.info.enabled
                    && e.info.supported
                    && matches!(e.info.status, PluginStatus::Running | PluginStatus::Idle)
            })
            .flat_map(|e| &e.info.hooks)
            .filter(|h| {
                h.event == event
                    && kind.is_none_or(|k| h.media_kinds.is_empty() || h.media_kinds.contains(&k))
            })
            .cloned()
            .collect()
    }

    async fn invoke_hook(&self, h: &PluginHookSpec, d: &str, payload: &Value) -> Option<Value> {
        let call = async {
            let (job, info) = self.ensure_running(&h.plugin_id).await?;
            ensure!(
                info.enabled && info.supported && info.hooks.contains(h),
                "Hook changed during activation"
            );
            let group = info
                .actions
                .iter()
                .find(|a| a.id == h.action)
                .and_then(|a| a.resource_group.as_deref());
            let _guard = match group {
                Some(g) => Some(self.acquire_group(&h.plugin_id, g, &job, None).await?),
                None => None,
            };
            job.0
                .call(
                    "plugin.action",
                    json!({"action":h.action,"spaceDir":d,"params":payload,"config":info.config}),
                    None,
                )
                .await
        };
        match timeout(
            Duration::from_millis(h.timeout_ms.unwrap_or(1500) as u64),
            call,
        )
        .await
        {
            Ok(Ok(v)) => return Some(v),
            Ok(Err(e)) => eprintln!("Plugin hook {} failed: {e}", h.id),
            Err(_) => eprintln!("Plugin hook {} timed out", h.id),
        }
        None
    }

    pub(crate) async fn before_commit(
        &self,
        d: &str,
        source: &Path,
        opt: &mut Import,
        explicit: &mut Option<String>,
    ) -> Result<(), String> {
        let hooks = self.matching_hooks(PluginHookEvent::BeforeCommit, None);
        if hooks.is_empty() {
            return Ok(());
        }
        let Ok(kind) =
            store::media_from_file(source).and_then(|m| store::media_kind(m.0, opt.media_kind))
        else {
            return Ok(());
        };
        let recipe = opt.recipe.as_mut().expect("agent commit has a recipe");
        for h in hooks {
            if !h.media_kinds.is_empty() && !h.media_kinds.contains(&kind) {
                continue;
            }
            let payload = json!({
            "hook": h.event, "spaceDir": d, "sourcePath": source, "mediaKind": kind,
            "label": opt.label, "annotation": opt.annotation, "sectionId": opt.section_id,
            "stage": recipe.stage, "recipe": recipe
            });
            let Some(v) = self.invoke_hook(&h, d, &payload).await else {
                continue;
            };
            if !v.is_object() {
                eprintln!("Invalid hook response from {}", h.id);
                continue;
            }
            if v["cancel"] == true {
                return Err(v["reason"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Commit cancelled by plugin")
                    .to_owned());
            }
            if let Some(s) = v["label"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 200)
            {
                opt.label = Some(s.into());
                *explicit = opt.label.clone()
            }
            if let Some(s) = v["annotation"]
                .as_str()
                .filter(|s| s.chars().count() <= 500)
            {
                opt.annotation = Some(s.into())
            }
            if let Ok(stage) = serde_json::from_value::<ArtifactStage>(v["stage"].clone()) {
                recipe.stage = Some(stage)
            }
            if let Some(m) = v["metadata"].as_object() {
                if let Some(dest) = recipe
                    .metadata
                    .get_or_insert_with(|| json!({}))
                    .as_object_mut()
                {
                    dest.extend(m.clone())
                }
            }
        }
        Ok(())
    }

    async fn dispatch(&self, hooks: Vec<PluginHookSpec>, d: &str, payload: Value) {
        for h in hooks {
            self.invoke_hook(&h, d, &payload).await;
        }
    }

    pub(crate) fn after_generate(&self, d: &str, a: &CanvasArtifact, model: &str) {
        let hooks = self.matching_hooks(PluginHookEvent::AfterGenerate, Some(a.media_kind));
        if hooks.is_empty() {
            return;
        }
        let recipe = a.recipe.as_ref();
        let payload = json!({
        "hook":"afterGenerate", "spaceDir":d,
        "artifact":{
        "id":a.id,"label":a.label,"mediaKind":a.media_kind,"width":a.width,"height":a.height,
        "filePath":a.file_path,"stage":recipe.and_then(|r|r.stage),"recipe":recipe
        },
        "modelId":model,"prompt":recipe.and_then(|r|r.prompt.as_ref())
        });
        let manager = self.clone();
        let d = d.to_owned();
        tokio::spawn(async move { manager.dispatch(hooks, &d, payload).await });
    }

    pub(crate) fn selection_changed(&self, d: &str, s: &SelectionSnapshot) {
        if !self.selection_hooks.load(Ordering::Acquire) {
            return;
        }
        let s = s.clone();
        let d = d.to_owned();
        let mut deadline = Deadline::now() + Duration::from_millis(150);
        if self
            .selections
            .lock()
            .unwrap()
            .insert(d.clone(), (deadline, s))
            .is_some()
        {
            return;
        }
        let manager = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep_until(deadline).await;
                let snapshot = {
                    let mut pending = manager.selections.lock().unwrap();
                    let Some((latest, _)) = pending.get(&d) else {
                        return;
                    };
                    if *latest > Deadline::now() {
                        deadline = *latest;
                        continue;
                    }
                    pending.remove(&d).unwrap().1
                };
                let hooks = manager.matching_hooks(PluginHookEvent::OnSelectionChange, None);
                let payload = json!({
                "hook":"onSelectionChange","spaceDir":d,"artifactIds":snapshot.artifact_ids,
                "noteIds":snapshot.note_ids,"sectionIds":snapshot.section_ids
                });
                manager.dispatch(hooks, &d, payload).await;
                return;
            }
        });
    }
}

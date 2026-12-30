use super::*;
use axum::extract::Path;

pub(super) fn routes(app: App) -> Router<App> {
    Router::new()
        .route("/creator/runtime", get(runtime))
        .route("/creator/plugins/{plugin_id}/logs", get(logs))
        .route("/creator/plugins/install", post(install))
        .route("/creator/plugins/{plugin_id}/reload", post(reload))
        .route("/creator/plugins/{plugin_id}/enable", post(enable))
        .route_layer(middleware::from_fn_with_state(app, authorize))
}

async fn authorize(State(app): State<App>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    // A stale resident process must not fall back to a caller-supplied run ID.
    let run = if headers.contains_key(SLOT_HEADER) {
        app.resolve_slot(headers).map(|b| b.run_id)
    } else if let Some(id) = headers.get("x-sietch-run-id") {
        id.to_str().ok().map(str::to_owned)
    } else {
        Query::<Target>::try_from_uri(req.uri())
            .ok()
            .and_then(|q| q.0.run_id)
    };
    if !run.is_some_and(|id| {
        app.creator_active(&id)
            && (req.method() == axum::http::Method::GET
                || app
                    .runs
                    .lock()
                    .unwrap()
                    .get(&id)
                    .is_some_and(|r| r.log.access_mode != Some(AgentAccessMode::Plan)))
    }) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"Creator mode is not active for this run"})),
        )
            .into_response();
    }
    next.run(req).await
}

fn custom_dir(app: &Backend) -> anyhow::Result<PathBuf> {
    let dir = app.settings.dir().join("plugins").join("custom");
    std::fs::create_dir_all(&dir)?;
    plugins::normalize_plugin_dir(&dir)
}

async fn runtime(State(app): State<App>) -> Reply<Value> {
    let plugins: Vec<_> = app.plugins.list().into_iter().map(|p| json!({
        "id":p.id, "name":p.name, "version":p.version, "path":p.path,
        "enabled":p.enabled, "supported":p.supported, "status":p.status, "error":p.error,
        "reloadSeq":p.reload_seq, "panels":p.panels, "widgets":p.widgets, "capabilities":p.capabilities
    })).collect();
    Ok(Json(json!({
        "customPluginsDir":custom_dir(&app).map_err(bad)?,
        "protocol":{
            "transport":"stdio-jsonrpc: one JSON-RPC 2.0 object per line. Read stdin, echo the request id, flush stdout after each reply. Log to stderr.",
            "describe":{
                "request":{"jsonrpc":"2.0","id":1,"method":"plugin.describe","params":{}},
                "response":{"jsonrpc":"2.0","id":1,"result":{"healthy":true,
                    "actions":[{"id":"stats","label":"Stats","description":"Read item count"}],
                    "doctor":[{"name":"Storage","ok":true,"detail":"Ready"}]}}
            },
            "action":{
                "request":{"jsonrpc":"2.0","id":2,"method":"plugin.action","params":{"action":"stats","params":{}}},
                "response":{"jsonrpc":"2.0","id":2,"result":{"count":42}}
            },
            "hostParams":"Both methods receive config. plugin.describe also receives hostPlatform. sietch.action calls plugin.action (action.run is unsupported) with spaceDir."
        },
        "manifestSchema":{
            "file":"plugin.json",
            "protocolVersion":2,
            "required":["id","name","version","protocolVersion","backend"],
            "backend":[{"type":"ui-only"},{"type":"stdio-jsonrpc","command":"string or platform map (windows, macos, linux, default)","args":"string[]"}],
            "panels":[{"id":"string","title":"string","entry":"relative HTML path","minWidth":"optional px","minHeight":"optional px"}],
            "widgets":[{"id":"string","title":"string","entry":"relative HTML path","slot":"topbar-left|topbar-right","width":"28-360 px",
                "popover":{"entry":"relative HTML path","width":"180-520 px","height":"120-560 px"}}]
        },
        "manifestExample":{
            "id":"stats","name":"Stats","version":"1.0.0","protocolVersion":2,
            "backend":{"type":"stdio-jsonrpc","command":{"windows":"stats.exe","macos":"stats","default":"stats"},"args":[]},
            "panels":[{"id":"main","title":"Stats","entry":"panel.html"}],
            "widgets":[{"id":"count","title":"Count","entry":"widget.html","slot":"topbar-right","width":96,
                "popover":{"entry":"details.html","width":320,"height":240}}]
        },
        "widgetTips":[
            "Load /plugin-sdk/v2/sietch-panel.css and /plugin-sdk/v2/sietch-panel.js. Set body { background: transparent }.",
            "Use sietch.onContext(ctx => { ... }) and await sietch.action(id, params).",
            "Call sietch.resizeWidget(px) to adjust width and sietch.togglePopover() to toggle the configured popover."
        ],
        "sdk":{"version":2,"jsUrl":"/plugin-sdk/v2/sietch-panel.js","cssUrl":"/plugin-sdk/v2/sietch-panel.css",
        "widgetHelpers":["sietch.resizeWidget(width)","sietch.togglePopover(open?)"],
        "messages":["sietch:ready","sietch:context","sietch:action","sietch:widgetResize","sietch:widgetTogglePopover"]},
        "slots":["panel","topbar-left","topbar-right"], "plugins":plugins
    })))
}

async fn logs(State(app): State<App>, Path(id): Path<String>) -> Reply<Value> {
    let lines = app.plugins.logs(&id).map_err(bad)?;
    Ok(Json(
        json!({"pluginId":id,"logs":&lines[lines.len().saturating_sub(200)..]}),
    ))
}

fn public_info(result: anyhow::Result<PluginInfo>) -> Reply<Value> {
    let mut info = json!(result.map_err(bad)?);
    if let Some(obj) = info.as_object_mut() {
        obj.remove("config");
        obj.remove("doctor");
    }
    Ok(Json(info))
}

#[derive(Deserialize)]
struct Install {
    path: String,
}

async fn install(State(app): State<App>, Json(body): Json<Install>) -> Reply<Value> {
    custom_dir(&app).map_err(bad)?;
    public_info(app.plugins.install(std::path::Path::new(&body.path)).await)
}

async fn reload(State(app): State<App>, Path(id): Path<String>) -> Reply<Value> {
    public_info(app.plugins.reload(&id).await)
}

#[derive(Deserialize)]
struct Enable {
    enabled: bool,
}

async fn enable(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<Enable>,
) -> Reply<Value> {
    public_info(app.plugins.set_enabled(&id, body.enabled).await)
}

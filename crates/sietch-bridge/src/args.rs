//! Maps the command line onto a bridge request.
use serde_json::{json, Map, Value};
use std::time::Duration;

pub const USAGE: &str = "\
Usage: sietch-bridge <command>
  context [--all] [--full]  (--all summarizes the board, --full includes raw recipes)
  creator runtime | logs <plugin-id> | install <path> | reload <plugin-id> | enable <plugin-id> [--disable]
  panel-open <plugin:panel>
  tools [id]
  guide <id> [--key K]
  options <id> <field> [--q Q] [--limit N]
  generate --prompt P [--model M] [--aspect A] [--size S] [--stage draft|final] [--summary S]
           [--guide-rev R] [--parent ID]... [--ref-file PATH]... [--section ID] [--params-json JSON]
  action <plugin> <action> [--params-json JSON]
  open-panel <pluginId> [panelId]
  pending --label L [--method M] [--parent ID]... [--stage draft|final]
  progress <pendingId> [--percent N] [--stage S] [--message M] [--preview P]
  commit <path> [--pending P] [--label L] [--method M] [--summary S] [--prompt P]
         [--parent ID]... [--section ID] [--stage draft|final] [--params-json OBJECT]
  note <text>
  section --title T [--artifact ID]... [--id ID] [--x N] [--y N] [--w N] [--h N]
          [--padding N] [--color C] [--arrange] [--cols N] [--gap N]
  delete [--artifact ID]... [--note ID]... [--section ID]...
  layout (--moves-json JSON | --moves-file PATH)
  skill list
  skill read <slug>
  swarm profiles
  swarm spawn --prompt P [--profile P] [--title T] [--artifact ID]... [--note ID]...
  swarm status [--id ID]...
  swarm wait [--id ID]... [--timeout N]
  swarm stop <workerId>";

#[derive(Debug, PartialEq)]
pub struct Call {
    pub route: String,
    /// `None` sends a GET, `Some` a JSON POST.
    pub body: Option<Value>,
    pub timeout: Duration,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Switch,
    Text,
    /// `draft` or `final`
    Stage,
    Int,
    Number,
    Json,
    List,
}
use Kind::*;

/// Flag name, JSON key, value kind.
type Flag = (&'static str, &'static str, Kind);

struct Spec {
    /// Required positionals, then optional ones.
    names: &'static [&'static str],
    optional: usize,
    flags: &'static [Flag],
    /// Keys that must be supplied and not empty.
    required: &'static [&'static str],
}
const fn spec(
    names: &'static [&'static str],
    optional: usize,
    flags: &'static [Flag],
    required: &'static [&'static str],
) -> Spec {
    Spec {
        names,
        optional,
        flags,
        required,
    }
}

fn lookup(command: &str) -> Option<Spec> {
    Some(match command {
        "context" => spec(
            &[],
            0,
            &[("all", "all", Switch), ("full", "full", Switch)],
            &[],
        ),
        "creator runtime" => spec(&[], 0, &[], &[]),
        "creator install" => spec(&["path"], 0, &[], &["path"]),
        "creator logs" | "creator reload" => spec(&["id"], 0, &[], &["id"]),
        "creator enable" => spec(&["id"], 0, &[("disable", "disable", Switch)], &["id"]),
        "panel-open" => spec(&["panel"], 0, &[], &["panel"]),
        "tools" => spec(&["id"], 1, &[], &[]),
        "guide" => spec(&["id"], 0, &[("key", "key", Text)], &["id"]),
        "options" => spec(
            &["id", "field"],
            0,
            &[("q", "q", Text), ("limit", "limit", Int)],
            &["id", "field"],
        ),
        "generate" => spec(
            &[],
            0,
            &[
                ("prompt", "prompt", Text),
                ("model", "modelId", Text),
                ("aspect", "aspectRatio", Text),
                ("size", "imageSize", Text),
                ("stage", "stage", Stage),
                ("summary", "summary", Text),
                ("guide-rev", "guideRev", Text),
                ("parent", "parentIds", List),
                ("ref-file", "refFiles", List),
                ("section", "sectionId", Text),
                ("params-json", "params", Json),
            ],
            &["prompt"],
        ),
        "action" => spec(
            &["plugin", "action"],
            0,
            &[("params-json", "params", Json)],
            &["plugin", "action"],
        ),
        "open-panel" => spec(&["pluginId", "panelId"], 1, &[], &["pluginId"]),
        "pending" => spec(
            &[],
            0,
            &[
                ("label", "label", Text),
                ("method", "method", Text),
                ("parent", "parentIds", List),
                ("stage", "stage", Stage),
            ],
            &["label"],
        ),
        "progress" => spec(
            &["id"],
            0,
            &[
                ("percent", "percent", Number),
                ("stage", "stage", Text),
                ("message", "message", Text),
                ("preview", "previewPath", Text),
            ],
            &["id"],
        ),
        "commit" => spec(
            &["path"],
            0,
            &[
                ("params-json", "params", Json),
                ("pending", "pendingId", Text),
                ("label", "label", Text),
                ("method", "method", Text),
                ("summary", "summary", Text),
                ("prompt", "prompt", Text),
                ("parent", "parentIds", List),
                ("section", "sectionId", Text),
                ("stage", "stage", Stage),
            ],
            &["path"],
        ),
        "note" => spec(&["text"], 0, &[], &[]),
        "section" => spec(
            &[],
            0,
            &[
                ("title", "title", Text),
                ("artifact", "artifactIds", List),
                ("id", "id", Text),
                ("x", "x", Number),
                ("y", "y", Number),
                ("w", "w", Number),
                ("h", "h", Number),
                ("padding", "padding", Number),
                ("arrange", "arrange", Switch),
                ("cols", "cols", Int),
                ("gap", "gap", Number),
                ("color", "color", Text),
            ],
            &["title"],
        ),
        "delete" => spec(
            &[],
            0,
            &[
                ("artifact", "artifactIds", List),
                ("note", "noteIds", List),
                ("section", "sectionIds", List),
            ],
            &[],
        ),
        "layout" => spec(
            &[],
            0,
            &[("moves-json", "moves", Json), ("moves-file", "moves", Json)],
            &["moves"],
        ),
        "skill list" => spec(&[], 0, &[], &[]),
        "skill read" => spec(&["slug"], 0, &[], &["slug"]),
        "swarm profiles" => spec(&[], 0, &[], &[]),
        "swarm spawn" => spec(
            &[],
            0,
            &[
                ("prompt", "prompt", Text),
                ("profile", "profile", Text),
                ("title", "title", Text),
                ("artifact", "artifactIds", List),
                ("note", "noteIds", List),
            ],
            &["prompt"],
        ),
        "swarm status" => spec(&[], 0, &[("id", "workerIds", List)], &[]),
        "swarm wait" => spec(
            &[],
            0,
            &[("id", "workerIds", List), ("timeout", "timeoutSecs", Int)],
            &[],
        ),
        "swarm stop" => spec(&["workerId"], 0, &[], &["workerId"]),
        _ => return None,
    })
}

fn insert(data: &mut Map<String, Value>, flag: &Flag, raw: String) -> Result<(), String> {
    let &(name, key, kind) = flag;
    let value = match kind {
        Text => json!(raw),
        Stage if matches!(raw.as_str(), "draft" | "final") => json!(raw),
        Stage => return Err("Invalid stage: expected draft or final".into()),
        Int => json!(raw
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("Expected an integer for --{name}"))?),
        Number => json!(raw
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("Expected a number for --{name}"))?),
        Json => {
            if key == "moves" && data.contains_key(key) {
                return Err("Specify only one moves source".into());
            }
            let raw = if name == "moves-file" {
                std::fs::read_to_string(raw)
                    .map_err(|e| format!("Cannot read --moves-file: {e}"))?
            } else {
                raw
            };
            let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("Invalid JSON for --{name}: {e}"))?;
            if key == "params" && !value.is_object() {
                return Err(format!("Expected a JSON object for --{name}"));
            }
            value
        }
        List => {
            if let Value::Array(items) = data.entry(key).or_insert_with(|| json!([])) {
                items.push(json!(raw));
            }
            return Ok(());
        }
        Switch => unreachable!("switches take no value"),
    };
    data.insert(key.into(), value);
    Ok(())
}

fn encode(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn parse(args: &[String], run_id: Option<&str>) -> Result<Call, String> {
    let mut args = args.iter().cloned();
    let mut command = args.next().ok_or("Missing command")?;
    if matches!(command.as_str(), "swarm" | "skill" | "creator") {
        command = format!(
            "{command} {}",
            args.next()
                .ok_or_else(|| format!("Missing {command} command"))?
        );
    }
    let spec = lookup(&command).ok_or_else(|| format!("Unknown command: {command}"))?;

    let mut data = Map::new();
    let mut names = spec.names.iter();
    let mut literal = false;
    while let Some(arg) = args.next() {
        // Commands without flags take dashed text such as `note "--- todo"` verbatim.
        let flag = (!literal && !spec.flags.is_empty())
            .then(|| arg.strip_prefix("--"))
            .flatten();
        let Some(flag) = flag else {
            let name = names.next().ok_or("Unexpected argument")?;
            data.insert((*name).into(), json!(arg));
            continue;
        };
        if flag.is_empty() {
            literal = true;
            continue;
        }
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (flag, None),
        };
        let known = spec
            .flags
            .iter()
            .find(|f| f.0 == name)
            .ok_or_else(|| format!("Unknown option: --{name}"))?;
        if known.2 == Switch {
            if inline.is_some() {
                return Err(format!("--{name} takes no value"));
            }
            data.insert(known.1.into(), json!(true));
            continue;
        }
        let value = inline
            .or_else(|| args.next())
            .ok_or_else(|| format!("Missing value for --{name}"))?;
        insert(&mut data, known, value)?;
    }
    if names.len() > spec.optional {
        return Err(format!("Missing argument: {}", names.next().unwrap()));
    }
    // An empty optional positional means "not given".
    for name in &spec.names[spec.names.len() - spec.optional..] {
        if data.get(*name).is_some_and(|v| v == "") {
            data.remove(*name);
        }
    }
    for key in spec.required {
        if data.get(*key).is_none_or(|v| v == "") {
            return Err(format!("Missing argument: {key}"));
        }
    }
    build(&command, data, run_id)
}

fn build(
    command: &str,
    mut data: Map<String, Value>,
    run_id: Option<&str>,
) -> Result<Call, String> {
    let mut take = |key: &str| match data.remove(key) {
        Some(Value::String(s)) => encode(&s),
        _ => String::new(),
    };
    let mut get = false;
    let mut route = match command {
        "creator runtime" => {
            get = true;
            "/creator/runtime".into()
        }
        "creator install" => "/creator/plugins/install".into(),
        "creator logs" | "creator reload" | "creator enable" => {
            let op = &command["creator ".len()..];
            get = op == "logs";
            let id = take("id");
            if op == "enable" {
                let enabled = data.remove("disable").is_none();
                data.insert("enabled".into(), json!(enabled));
            }
            format!("/creator/plugins/{id}/{op}")
        }
        "panel-open" => {
            let panel = data.remove("panel").unwrap();
            let (plugin, id) = panel
                .as_str()
                .and_then(|s| s.split_once(':'))
                .ok_or("Expected plugin:panel")?;
            data.insert("pluginId".into(), json!(plugin));
            data.insert("panelId".into(), json!(id));
            "/panels/open".into()
        }
        "skill list" => {
            get = true;
            "/skills".into()
        }
        "skill read" => {
            get = true;
            format!("/skills/{}", take("slug"))
        }
        "context" | "swarm status" | "swarm profiles" => {
            get = true;
            format!("/{}", command.replace(' ', "/"))
        }
        "tools" => {
            get = true;
            let id = take("id");
            if id.is_empty() {
                "/tools".into()
            } else {
                format!("/tools/{id}")
            }
        }
        "guide" => {
            get = true;
            format!("/tools/{}/guide", take("id"))
        }
        "options" => {
            get = true;
            format!("/tools/{}/options/{}", take("id"), take("field"))
        }
        "action" => format!("/plugins/{}/{}", take("plugin"), take("action")),
        "open-panel" => "/panels/open".into(),
        "progress" => format!("/pending/{}/progress", take("id")),
        "delete" => {
            if data.is_empty() {
                return Err("Missing --artifact, --note, or --section".into());
            }
            "/canvas/delete".into()
        }
        "section" => {
            if data
                .get("cols")
                .and_then(Value::as_i64)
                .is_some_and(|v| v <= 0)
            {
                return Err("Expected positive --cols".into());
            }
            "/sections".into()
        }
        "layout" => "/canvas/move".into(),
        other => format!("/{}", other.replace(' ', "/")),
    };
    if command == "layout" {
        let Some(Value::Object(mut moves)) = data.remove("moves") else {
            return Err("Expected moves object".into());
        };
        moves.retain(|k, _| matches!(k.as_str(), "artifacts" | "notes" | "sections"));
        if moves.is_empty() || moves.values().any(|v| !v.is_array()) {
            return Err("Expected artifacts, notes, or sections arrays".into());
        }
        data = moves;
    }
    let run_id = run_id.filter(|s| !s.is_empty());
    let run_id = if command.starts_with("creator ") {
        if let Some(run) = run_id {
            route.push_str(&format!("?runId={}", encode(run)));
        }
        None
    } else {
        run_id
    };
    let body = if get {
        let mut query = vec![];
        if command == "context" && data.contains_key("all") {
            query.push("all=1".to_owned());
        }
        if command == "context" && data.contains_key("full") {
            query.push("full=1".to_owned());
        }
        if let (Some(run), "context" | "swarm status") = (run_id, command) {
            query.push(format!("runId={}", encode(run)));
        }
        if let Some(Value::Array(ids)) = data.get("workerIds") {
            let ids: Vec<_> = ids.iter().filter_map(Value::as_str).collect();
            query.push(format!("ids={}", encode(&ids.join(","))));
        }
        for key in ["key", "q", "limit"] {
            match data.get(key) {
                Some(Value::String(s)) => query.push(format!("{key}={}", encode(s))),
                Some(n) => query.push(format!("{key}={n}")),
                None => {}
            }
        }
        if !query.is_empty() {
            route = format!("{route}?{}", query.join("&"));
        }
        None
    } else {
        if let Some(run) = run_id {
            data.insert("runId".into(), json!(run));
        }
        Some(Value::Object(data))
    };
    let timeout = Duration::from_secs(match command {
        "swarm wait" => 660,
        "generate" | "action" => 600,
        _ => 60,
    });
    Ok(Call {
        route,
        body,
        timeout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: &[&str]) -> Result<Call, String> {
        let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        parse(&args, Some("run"))
    }

    #[test]
    fn canvas_commands() {
        let delete = call(&[
            "delete",
            "--artifact",
            "a",
            "--artifact",
            "b",
            "--note",
            "n",
            "--section",
            "s",
        ])
        .unwrap();
        assert_eq!(delete.route, "/canvas/delete");
        assert_eq!(
            delete.body.unwrap(),
            json!({"runId":"run","artifactIds":["a","b"],"noteIds":["n"],"sectionIds":["s"]})
        );
        assert!(call(&["delete"]).is_err());
        let section = call(&[
            "section",
            "--title",
            "정리·영상",
            "--artifact",
            "a",
            "--arrange",
            "--cols",
            "2",
            "--gap",
            "12.5",
        ])
        .unwrap();
        assert_eq!(
            section.body.unwrap(),
            json!({"runId":"run","title":"정리·영상","artifactIds":["a"],"arrange":true,"cols":2,"gap":12.5})
        );
        assert!(call(&["section", "--title", "x", "--cols", "0"]).is_err());
        let path = std::env::temp_dir().join(format!("이동·{}.json", std::process::id()));
        let moves = json!({"sections":[{"id":"한글·영상","x":1,"y":2}]});
        std::fs::write(&path, format!("\u{feff}{moves}")).unwrap();
        let file = path.to_str().unwrap();
        let layout = call(&["layout", "--moves-file", file]).unwrap();
        assert!(call(&["layout", "--moves-file", file, "--moves-json", "{}"]).is_err());
        std::fs::remove_file(path).unwrap();
        assert_eq!(layout.body.unwrap()["sections"], moves["sections"]);
        assert!(call(&["layout", "--moves-json", "{}"]).is_err());
    }

    #[test]
    fn creator_routes() {
        for (args, path, body) in [
            (&["creator", "runtime"][..], "runtime", None),
            (&["creator", "logs", "abc"], "plugins/abc/logs", None),
            (
                &["creator", "install", "a b"],
                "plugins/install",
                Some(json!({"path":"a b"})),
            ),
            (
                &["creator", "reload", "abc"],
                "plugins/abc/reload",
                Some(json!({})),
            ),
            (
                &["creator", "enable", "abc"],
                "plugins/abc/enable",
                Some(json!({"enabled":true})),
            ),
            (
                &["creator", "enable", "abc", "--disable"],
                "plugins/abc/enable",
                Some(json!({"enabled":false})),
            ),
        ] {
            let req = call(args).unwrap();
            assert_eq!(req.route, format!("/creator/{path}?runId=run"));
            assert_eq!(req.body, body);
        }
        assert_eq!(
            call(&["panel-open", "abc:view"]).unwrap().body,
            call(&["open-panel", "abc", "view"]).unwrap().body
        );
    }

    #[test]
    fn get_routes() {
        for (args, route) in [
            (&["context"][..], "/context?runId=run"),
            (&["context", "--all"], "/context?all=1&runId=run"),
            (
                &["context", "--all", "--full"],
                "/context?all=1&full=1&runId=run",
            ),
            (&["tools"], "/tools"),
            (&["tools", ""], "/tools"),
            (&["tools", "panel:a/b"], "/tools/panel%3Aa%2Fb"),
            (
                &["guide", "foo", "--key", "한 k"],
                "/tools/foo/guide?key=%ED%95%9C%20k",
            ),
            (&["guide", "--key=a=b", "foo"], "/tools/foo/guide?key=a%3Db"),
            (
                &["options", "foo", "field", "--limit", "3", "--q", "a&b"],
                "/tools/foo/options/field?q=a%26b&limit=3",
            ),
            (&["skill", "list"], "/skills"),
            (&["skill", "read", "a b"], "/skills/a%20b"),
            (&["swarm", "profiles"], "/swarm/profiles"),
            (&["swarm", "status"], "/swarm/status?runId=run"),
            (
                &["swarm", "status", "--id", "a", "--id", "b"],
                "/swarm/status?runId=run&ids=a%2Cb",
            ),
        ] {
            let call = call(args).unwrap();
            assert_eq!(call.route, route);
            assert_eq!(call.body, None);
            assert_eq!(call.timeout.as_secs(), 60);
        }
    }

    #[test]
    fn post_routes() {
        for (args, route, body, timeout) in [
            (
                &[
                    "generate",
                    "--prompt",
                    "p",
                    "--model",
                    "m",
                    "--aspect",
                    "1:1",
                    "--size",
                    "1K",
                    "--stage",
                    "draft",
                    "--summary",
                    "s",
                    "--guide-rev",
                    "r",
                    "--ref-file",
                    "scratch/a b.png",
                    "--ref-file",
                    "c.jpg",
                    "--parent",
                    "a",
                    "--parent",
                    "b",
                    "--section",
                    "x",
                    "--params-json",
                    r#"{"seed":1}"#,
                ][..],
                "/generate",
                json!({"prompt":"p","modelId":"m","aspectRatio":"1:1","imageSize":"1K","stage":"draft",
                    "summary":"s","guideRev":"r","parentIds":["a","b"],"refFiles":["scratch/a b.png","c.jpg"],"sectionId":"x","params":{"seed":1}}),
                600,
            ),
            (
                &["action", "foo", "do it", "--params-json", "{}"],
                "/plugins/foo/do%20it",
                json!({"params":{}}),
                600,
            ),
            (
                &["open-panel", "glsl"],
                "/panels/open",
                json!({"pluginId":"glsl"}),
                60,
            ),
            (
                &["open-panel", "glsl", "lab"],
                "/panels/open",
                json!({"pluginId":"glsl","panelId":"lab"}),
                60,
            ),
            (
                &[
                    "pending", "--label", "시안", "--method", "m", "--parent", "a", "--stage",
                    "final",
                ],
                "/pending",
                json!({"label":"시안","method":"m","parentIds":["a"],"stage":"final"}),
                60,
            ),
            (
                &[
                    "progress",
                    "p/1",
                    "--percent",
                    "25",
                    "--stage",
                    "decode",
                    "--message",
                    "m",
                    "--preview",
                    "x.png",
                ],
                "/pending/p%2F1/progress",
                json!({"percent":25.0,"stage":"decode","message":"m","previewPath":"x.png"}),
                60,
            ),
            (
                &[
                    "commit",
                    "a b.png",
                    "--pending",
                    "p",
                    "--label",
                    "l",
                    "--method",
                    "m",
                    "--summary",
                    "s",
                    "--prompt",
                    "q",
                    "--parent",
                    "a",
                    "--section",
                    "x",
                    "--stage",
                    "final",
                ],
                "/commit",
                json!({"path":"a b.png","pendingId":"p","label":"l","method":"m","summary":"s","prompt":"q",
                    "parentIds":["a"],"sectionId":"x","stage":"final"}),
                60,
            ),
            (
                &[
                    "commit",
                    "path",
                    "--params-json",
                    r#"{"grain":0.35,"blurSigma":0.8}"#,
                ],
                "/commit",
                json!({"path":"path","params":{"grain":0.35,"blurSigma":0.8}}),
                60,
            ),
            (
                &["note", "--- todo"],
                "/note",
                json!({"text":"--- todo"}),
                60,
            ),
            (
                &[
                    "section",
                    "--title",
                    "T",
                    "--artifact",
                    "a",
                    "--id",
                    "i",
                    "--x",
                    "-5",
                    "--y",
                    "1.5",
                    "--w",
                    "2",
                    "--h",
                    "3",
                    "--padding",
                    "4",
                    "--color",
                    "red",
                ],
                "/sections",
                json!({"title":"T","artifactIds":["a"],"id":"i","x":-5.0,"y":1.5,"w":2.0,"h":3.0,
                    "padding":4.0,"color":"red"}),
                60,
            ),
            (
                &[
                    "layout",
                    "--moves-json",
                    r#"{"notes":[{"id":"n"}],"spaceDir":"x"}"#,
                ],
                "/canvas/move",
                json!({"notes":[{"id":"n"}]}),
                60,
            ),
            (
                &[
                    "swarm",
                    "spawn",
                    "--prompt",
                    "p",
                    "--profile",
                    "x",
                    "--title",
                    "t",
                    "--artifact",
                    "a",
                    "--note",
                    "n",
                ],
                "/swarm/spawn",
                json!({"prompt":"p","profile":"x","title":"t","artifactIds":["a"],"noteIds":["n"]}),
                60,
            ),
            (
                &["swarm", "wait", "--id", "a", "--timeout", "5"],
                "/swarm/wait",
                json!({"workerIds":["a"],"timeoutSecs":5}),
                660,
            ),
            (
                &["swarm", "stop", "a"],
                "/swarm/stop",
                json!({"workerId":"a"}),
                60,
            ),
        ] {
            let call = call(args).unwrap();
            let mut body = body;
            body["runId"] = json!("run");
            assert_eq!(call.route, route);
            assert_eq!(call.body, Some(body));
            assert_eq!(call.timeout.as_secs(), timeout, "{route}");
        }
    }

    #[test]
    fn run_id_is_optional() {
        for run in [None, Some("")] {
            let parse = |args: &[&str]| {
                parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), run).unwrap()
            };
            assert_eq!(parse(&["context"]).route, "/context");
            assert_eq!(parse(&["swarm", "status"]).route, "/swarm/status");
            assert_eq!(parse(&["note", "x"]).body, Some(json!({"text":"x"})));
        }
    }

    #[test]
    fn rejects_bad_usage() {
        for args in [
            &[][..],
            &["nope"],
            &["swarm"],
            &["swarm", "nope"],
            &["context", "--nope"],
            &["context", "--all=1"],
            &["context", "extra"],
            &["tools", "a", "b"],
            &["guide"],
            &["guide", "foo", "--key"],
            &["options", "foo"],
            &["options", "foo", "f", "--limit", "x"],
            &["generate"],
            &["generate", "--prompt", ""],
            &["generate", "--prompt", "p", "--stage", "later"],
            &["generate", "--prompt", "p", "--params-json", "{"],
            &["action", "foo"],
            &["open-panel"],
            &["pending"],
            &["pending", "--label", ""],
            &["progress"],
            &["progress", "p", "--percent", "NaN"],
            &["commit"],
            &["commit", "path", "--params-json", "{"],
            &["commit", "path", "--params-json", "[]"],
            &["commit", "path", "--params-json", "null"],
            &["action", "foo", "bar", "--params-json", "false"],
            &["generate", "--prompt", "p", "--params-json", "42"],
            &["commit", "a", "--stage", "x"],
            &["note"],
            &["section"],
            &["section", "--title", "t", "--x", "left"],
            &["layout"],
            &["layout", "--moves-json", "[]"],
            &["swarm", "spawn"],
            &["swarm", "wait", "--timeout", "1.5"],
            &["swarm", "stop"],
        ] {
            assert!(call(args).is_err(), "{args:?}");
        }
    }
}

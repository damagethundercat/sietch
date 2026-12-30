//! Maps the command line onto a bridge request.
use serde_json::{json, Map, Value};
use std::{io::Read, time::Duration};

/// Commands start at a two-space indent; continuation lines are indented deeper.
const COMMANDS: &str = "\
  context [--all] [--full]  (--all summarizes the board, --full includes raw recipes)
  graph [--scope summary|selection|section|lineage|all] [--section ID] [--root ID]
        [--depth N] [--kind image|video|audio|mask] [--stage draft|final] [--limit N] [--cursor C]
  inspect <id> [id2 ...]  (up to 10 IDs)
  creator runtime | logs <plugin-id> | install <path> | reload <plugin-id> | enable <plugin-id> [--disable]
  panel-open <plugin:panel>
  tools [id]
  guide <id> [--key K]
  options <id> <field> [--q Q] [--limit N]
  generate (--prompt P | --prompt-file PATH) [--model M] [--aspect A] [--size S] [--stage draft|final] [--summary S]
           [--guide-rev R] [--parent ID]... [--ref-file PATH]... [--section ID]
           [--params-json OBJECT | --params-file PATH]
  action <plugin> <action> [--params-json OBJECT | --params-file PATH]
  open-panel <pluginId> [panelId]
  pending --label L [--method M] [--parent ID]... [--stage draft|final]
  progress <pendingId> [--percent N] [--stage S] [--message M] [--preview P]
  commit <path> [--pending P] [--label L] [--method M] [--summary S]
         [--prompt P | --prompt-file PATH] [--parent ID]... [--section ID] [--stage draft|final]
         [--params-json OBJECT | --params-file PATH]
  note (<text> | --text T | --text-file PATH)
  section --title T [--artifact ID]... [--id ID] [--x N] [--y N] [--w N] [--h N]
          [--padding N] [--color C] [--arrange] [--cols N] [--gap N]
  delete [--artifact ID]... [--note ID]... [--section ID]...
  layout (--moves-json JSON | --moves-file PATH)
  skill list
  skill read <slug>
  swarm profiles
  swarm spawn (--prompt P | --prompt-file PATH) [--profile P] [--title T] [--artifact ID]... [--note ID]...
  swarm status [--id ID]...
  swarm wait [--id ID]... [--timeout N]
  swarm stop <workerId>
  exec (--code JS | --code-file PATH) [--timeout-ms N] [--max-generations N]
       (runs a JavaScript batch; exec --help lists the sietch.* API)
";

/// In-VM API, shown only by `exec --help`.
const EXEC_API: &str = "
Limits:
  code up to 65536 bytes; --timeout-ms 1000..=300000 (default 30000); --max-generations 1..=32 (default 8)
JavaScript API (synchronous, do not use await; ? marks optional keys):
  sietch.canvas
    graph({scope?, sectionId?, rootId?, depth?, mediaKind?, stage?, limit?, cursor?})
      scope: summary (default, selected items only) | selection | section (needs sectionId) | lineage (needs rootId) | all
      limit: default 20, max 100; pass nextCursor as cursor for the next page
      -> {seq, counts, sections:[{id,title,x,y,w,h,artifactCount,noteCount}], total, items, nextCursor}
      items:[{id,kind,label,size:[w,h],aspect,section,sectionAmbiguous,parents,children,masks,stage,model,method}]
      notes: {id,kind:'note',title,preview,section}; unknown fields are omitted; use inspect for x,y,w,h
    inspect([id, ...])  1..=10 IDs -> {seq, items:[{...graph fields, x,y,w,h, recipe:{prompt,...} | text}], missing}
    arrange([{id, x, y, w?, h?}]) -> {ok, seq}
    section(title, {x?, y?, w?, h?, color?}) -> {id, title, x, y, w, h}
    note(text, {title?, x?, y?, sectionId?}) -> {id, text, x, y, w, h}
    commit(path, {label?, stage?, sectionId?, parentIds?, method?}) -> {id, filePath, width, height, x, y, w, h, ...}
    delete([id, ...]) -> {ok, deletedArtifacts, deletedNotes, deletedSections, seq}
  sietch.tools: list()  describe(id)    sietch.plugin: action(pluginId, action, params?)
  sietch.generate(opts)    sietch.swarm: profiles()  spawn(opts)  status(runId?)  wait(runIds, timeoutMs?)
  print(...) or console.log(...) writes output; top-level `return value;` returns the result.
  Plan, Blind, Budget and Cancel are enforced per call. Output over 9.6 KB is offloaded to a file.
";

const MAX_CODE_BYTES: usize = 64 * 1024;
const MAX_EXEC_MS: u64 = 300_000;
/// Lets the bridge report its own timeout before the client gives up.
const EXEC_GRACE_MS: u64 = 15_000;

const NOTES: &str = "
Input files:
  --params-file, --prompt-file, --text-file, --moves-file and --code-file read UTF-8
  (a BOM is stripped).
  Use - as PATH to read stdin; only one option per call can. Prefer files over long inline text.
Output:
  Responses over 12 KiB are saved to scratch/bridge-outputs/ and a JSON stub with the path is
  printed. Add --raw after the command to print the full response instead.
Errors:
  stderr gets {\"error\":{\"code\",\"message\",\"hint\"}}. Exit codes: 1 request failed, 2 invalid arguments,
  3 unauthorized or forbidden, 4 conflict or guide required, 5 not found, 6 transport or timeout.
  -h, --help works after any command.";

/// Usage for the longest known prefix of `words`, or for every command.
fn usage(words: &[&str]) -> String {
    for n in (1..=words.len()).rev() {
        let head = format!("  {}", words[..n].join(" "));
        let mut text = String::new();
        let mut keep = false;
        for line in COMMANDS.lines() {
            if !line.starts_with("   ") {
                keep = line
                    .strip_prefix(&head)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
            }
            if keep {
                text += line;
                text.push('\n');
            }
        }
        if !text.is_empty() {
            let api = if words[0] == "exec" { EXEC_API } else { "" };
            return format!("Usage: sietch-bridge <command> [--raw]\n{text}{api}{NOTES}");
        }
    }
    format!("Usage: sietch-bridge <command> [--raw]\n{COMMANDS}{NOTES}")
}

fn is_group(command: &str) -> bool {
    matches!(command, "swarm" | "skill" | "creator")
}

/// Returns help when `-h` or `--help` appears where an option could, at any depth.
/// Runs before parsing so that help never fails validation or waits on stdin.
pub fn help(args: &[String]) -> Option<String> {
    let mut words: Vec<&str> = vec![];
    let mut spec = None;
    let mut args = args.iter().map(String::as_str).peekable();
    if args.next_if_eq(&"help").is_some() {
        return Some(usage(&args.collect::<Vec<_>>()));
    }
    while let Some(arg) = args.next() {
        match arg {
            "-h" | "--help" => return Some(usage(&words)),
            "--raw" => continue,
            "--" => return None,
            _ => {}
        }
        if words.is_empty() || (words.len() == 1 && is_group(words[0])) {
            words.push(arg);
            spec = lookup(&words.join(" "));
        } else if let (Some(spec), Some(name)) = (&spec, arg.strip_prefix("--")) {
            // The next argument is this option's value, even if it looks like a flag.
            if spec.flags.iter().any(|f| f.0 == name && f.2 != Switch) {
                args.next();
            }
        }
    }
    None
}

#[derive(Debug, PartialEq)]
pub struct Call {
    pub route: String,
    /// `None` sends a GET, `Some` a JSON POST.
    pub body: Option<Value>,
    pub timeout: Duration,
    /// Print the full response instead of offloading a large one.
    pub raw: bool,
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
    /// Path of a UTF-8 file, or `-` for stdin, holding the text or JSON.
    TextFile,
    JsonFile,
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
impl Spec {
    /// Commands taking free text keep unknown dashed arguments such as `note "--- todo"` verbatim.
    fn verbatim(&self) -> bool {
        self.flags.is_empty() || self.names == ["text"]
    }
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
        "graph" => spec(
            &[],
            0,
            &[
                ("scope", "scope", Text),
                ("section", "sectionId", Text),
                ("root", "rootId", Text),
                ("depth", "depth", Int),
                ("kind", "mediaKind", Text),
                ("stage", "stage", Stage),
                ("limit", "limit", Int),
                ("cursor", "cursor", Text),
            ],
            &[],
        ),
        "inspect" => spec(&[], 0, &[], &["ids"]),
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
                ("prompt-file", "prompt", TextFile),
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
                ("params-file", "params", JsonFile),
            ],
            &["prompt"],
        ),
        "action" => spec(
            &["plugin", "action"],
            0,
            &[
                ("params-json", "params", Json),
                ("params-file", "params", JsonFile),
            ],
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
                ("params-file", "params", JsonFile),
                ("pending", "pendingId", Text),
                ("label", "label", Text),
                ("method", "method", Text),
                ("summary", "summary", Text),
                ("prompt", "prompt", Text),
                ("prompt-file", "prompt", TextFile),
                ("parent", "parentIds", List),
                ("section", "sectionId", Text),
                ("stage", "stage", Stage),
            ],
            &["path"],
        ),
        "note" => spec(
            &["text"],
            1,
            &[("text", "text", Text), ("text-file", "text", TextFile)],
            &["text"],
        ),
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
            &[
                ("moves-json", "moves", Json),
                ("moves-file", "moves", JsonFile),
            ],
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
                ("prompt-file", "prompt", TextFile),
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
        "exec" => spec(
            &[],
            0,
            &[
                ("code", "code", Text),
                ("code-file", "code", TextFile),
                ("timeout-ms", "timeoutMs", Int),
                ("max-generations", "maxGenerations", Int),
            ],
            &["code"],
        ),
        _ => return None,
    })
}

/// Describes an I/O error in English; OS messages follow the system locale.
pub fn describe(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => format!("{} (os error {code})", e.kind()),
        None => e.to_string(),
    }
}

/// Reads an input file as UTF-8 without its BOM, treating `-` as stdin.
fn read_input(name: &str, path: &str, stdin: &mut dyn Read) -> Result<String, String> {
    let mut text = String::new();
    let read = if path == "-" {
        stdin.read_to_string(&mut text)
    } else {
        std::fs::File::open(path).and_then(|mut f| f.read_to_string(&mut text))
    };
    read.map_err(|e| {
        let source = if path == "-" { "stdin" } else { path };
        let reason = if e.kind() == std::io::ErrorKind::InvalidData {
            "it is not valid UTF-8; save it as UTF-8".into()
        } else {
            describe(&e)
        };
        format!("Cannot read --{name} from {source}: {reason}")
    })?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn insert(
    data: &mut Map<String, Value>,
    flag: &Flag,
    raw: String,
    stdin: &mut dyn Read,
) -> Result<(), String> {
    let &(name, key, kind) = flag;
    let value = match kind {
        Text => json!(raw),
        TextFile => json!(read_input(name, &raw, stdin)?),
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
        Json | JsonFile => {
            let raw = if kind == JsonFile {
                read_input(name, &raw, stdin)?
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

/// Next argument that is not `--raw`.
fn word(args: &mut impl Iterator<Item = String>, raw: &mut bool) -> Option<String> {
    args.find(|a| {
        let is_raw = a == "--raw";
        *raw |= is_raw;
        !is_raw
    })
}

pub fn parse(args: &[String], run_id: Option<&str>, stdin: &mut dyn Read) -> Result<Call, String> {
    let mut args = args.iter().cloned().peekable();
    let mut print_raw = false;
    let mut command = word(&mut args, &mut print_raw).ok_or("Missing command")?;
    if is_group(&command) {
        command = format!(
            "{command} {}",
            word(&mut args, &mut print_raw).ok_or_else(|| format!("Missing {command} command"))?
        );
    }
    let spec = lookup(&command).ok_or_else(|| format!("Unknown command: {command}"))?;

    let mut data = Map::new();
    let mut names = spec.names.iter();
    let mut literal = false;
    let mut stdin_used = false;
    // How each single-value key was supplied, to reject `--prompt` with `--prompt-file`.
    let mut sources: Vec<(&str, String)> = vec![];
    let mut claim = |key: &'static str, source: String| {
        if let Some((_, first)) = sources.iter().find(|(k, s)| *k == key && *s != source) {
            return Err(format!("Use either {first} or {source}, not both"));
        }
        sources.push((key, source));
        Ok(())
    };
    while let Some(arg) = args.next() {
        if !literal && arg == "--raw" {
            print_raw = true;
            continue;
        }
        let flag = arg.strip_prefix("--").filter(|flag| {
            let name = flag.split('=').next().unwrap_or("");
            let known = if flag.is_empty() {
                args.peek().is_some()
            } else {
                spec.flags.iter().any(|f| f.0 == name)
            };
            !literal && (known || !spec.verbatim())
        });
        let Some(flag) = flag else {
            if command == "inspect" {
                if arg.trim().is_empty() || arg.contains(',') || (!literal && arg.starts_with("--"))
                {
                    return Err("Expected one item ID per argument".into());
                }
                if let Value::Array(ids) = data.entry("ids").or_insert_with(|| json!([])) {
                    if ids.len() == 10 {
                        return Err("Expected at most 10 IDs".into());
                    }
                    ids.push(json!(arg));
                }
                continue;
            }
            let name = names.next().ok_or("Unexpected argument")?;
            claim(name, format!("<{name}>"))?;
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
        claim(known.1, format!("--{name}"))?;
        if matches!(known.2, TextFile | JsonFile) && value == "-" {
            if stdin_used {
                return Err(format!(
                    "Only one option can read stdin; give --{name} a file path"
                ));
            }
            stdin_used = true;
        }
        insert(&mut data, known, value, stdin)?;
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
    let mut call = build(&command, data, run_id)?;
    call.raw = print_raw;
    Ok(call)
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
        "context" | "graph" | "inspect" | "swarm status" | "swarm profiles" => {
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
        "exec" => {
            let code = data.get("code").and_then(Value::as_str).unwrap_or("");
            if code.trim().is_empty() {
                return Err("Expected non-empty code".into());
            }
            if code.len() > MAX_CODE_BYTES {
                return Err(format!(
                    "Code is {} bytes; the limit is {MAX_CODE_BYTES}",
                    code.len()
                ));
            }
            for (key, flag, min, max) in [
                ("timeoutMs", "--timeout-ms", 1000, MAX_EXEC_MS),
                ("maxGenerations", "--max-generations", 1, 32),
            ] {
                if data
                    .get(key)
                    .is_some_and(|v| v.as_u64().is_none_or(|n| !(min..=max).contains(&n)))
                {
                    return Err(format!("Expected {flag} between {min} and {max}"));
                }
            }
            "/ptc/exec".into()
        }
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
    // Without --timeout-ms the bridge picks the limit, so allow for the longest one.
    let exec_ms = data
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(MAX_EXEC_MS);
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
        if command == "graph" {
            let scope = data
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("summary");
            let required = match scope {
                "section" => Some(("sectionId", "--section")),
                "lineage" => Some(("rootId", "--root")),
                "summary" | "all" | "selection" => None,
                _ => return Err("Invalid graph scope".into()),
            };
            if let Some((key, flag)) = required {
                if data
                    .get(key)
                    .and_then(Value::as_str)
                    .is_none_or(|v| v.trim().is_empty())
                {
                    return Err(format!("Missing {flag} for scope {scope}"));
                }
            }
            if let Some(kind) = data.get("mediaKind").and_then(Value::as_str) {
                if !matches!(kind, "image" | "video" | "audio" | "mask") {
                    return Err("Invalid media kind".into());
                }
            }
            for key in [
                "scope",
                "sectionId",
                "rootId",
                "depth",
                "mediaKind",
                "stage",
                "cursor",
            ] {
                if let Some(value) = data.get(key) {
                    let val = match value {
                        Value::String(s) => encode(s),
                        n => n.to_string(),
                    };
                    query.push(format!("{key}={val}"));
                }
            }
        }
        if let (Some(run), "context" | "graph" | "inspect" | "swarm status") = (run_id, command) {
            query.push(format!("runId={}", encode(run)));
        }
        if let Some(Value::Array(ids)) = data.get("workerIds").or_else(|| data.get("ids")) {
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
    let timeout = match command {
        "exec" => Duration::from_millis(exec_ms + EXEC_GRACE_MS),
        "swarm wait" => Duration::from_secs(660),
        "generate" | "action" => Duration::from_secs(600),
        _ => Duration::from_secs(60),
    };
    Ok(Call {
        route,
        body,
        timeout,
        raw: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }
    fn call(args: &[&str]) -> Result<Call, String> {
        piped(args, "")
    }
    fn piped(args: &[&str], stdin: &str) -> Result<Call, String> {
        parse(&strings(args), Some("run"), &mut stdin.as_bytes())
    }
    fn temp(name: &str, content: impl AsRef<[u8]>) -> String {
        let path =
            std::env::temp_dir().join(format!("sietch-bridge-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path.to_str().unwrap().to_owned()
    }

    /// Commands accepting each file option, with their other required arguments.
    const FILE_FLAGS: &[(&[&str], &str, &str, &str)] = &[
        (&["generate"], "--prompt-file", "--prompt", "prompt"),
        (&["swarm", "spawn"], "--prompt-file", "--prompt", "prompt"),
        (&["commit", "p"], "--prompt-file", "--prompt", "prompt"),
        (&["note"], "--text-file", "--text", "text"),
        (&["exec"], "--code-file", "--code", "code"),
        (
            &["generate", "--prompt", "p"],
            "--params-file",
            "--params-json",
            "params",
        ),
        (
            &["action", "a", "b"],
            "--params-file",
            "--params-json",
            "params",
        ),
        (&["commit", "p"], "--params-file", "--params-json", "params"),
    ];

    #[test]
    fn input_files() {
        for (i, (base, file_flag, inline_flag, key)) in FILE_FLAGS.iter().enumerate() {
            let content = "{\"말\": \"한글·영상 'q' $x\"}\n";
            let expected = if *key == "params" {
                serde_json::from_str(content).unwrap()
            } else {
                json!(content)
            };
            let with = |extra: &[&str], stdin: &str| piped(&[*base, extra].concat(), stdin);
            let bom = format!("\u{feff}{content}");
            let plain_path = temp(&format!("plain·{i}.txt"), content);
            let bom_path = temp(&format!("bom·{i}.txt"), &bom);
            for (path, stdin) in [
                (&*plain_path, ""),
                (&bom_path, ""),
                ("-", content),
                ("-", &bom),
            ] {
                let call = with(&[file_flag, path], stdin).unwrap();
                assert_eq!(call.body.unwrap()[key], expected, "{base:?} {path}");
            }
            for conflict in [
                [file_flag, &*plain_path, inline_flag, "{}"],
                [inline_flag, "{}", file_flag, &plain_path],
            ] {
                let error = with(&conflict, "").unwrap_err();
                assert!(
                    error.contains(file_flag) && error.contains(inline_flag),
                    "{error}"
                );
            }
            std::fs::remove_file(plain_path).unwrap();
            std::fs::remove_file(bom_path).unwrap();
        }
    }

    #[test]
    fn bad_input_files() {
        let error = call(&["note", "--text-file", "no/such/file"]).unwrap_err();
        assert!(error.contains("--text-file from no/such/file"), "{error}");
        let path = temp("utf16.txt", [0xff, 0xfe, b'a', 0]);
        let error = call(&["generate", "--prompt-file", &path]).unwrap_err();
        std::fs::remove_file(path).unwrap();
        assert!(error.contains("UTF-8"), "{error}");
        let error = piped(&["generate", "--prompt-file", "-", "--params-file=-"], "{}");
        assert!(error.unwrap_err().contains("Only one option"));
        for (args, stdin) in [
            (&["generate", "--prompt-file", "-"][..], ""),
            (&["note", "--text-file", "-"], "\u{feff}"),
            (&["action", "a", "b", "--params-file", "-"], "[]"),
            (&["action", "a", "b", "--params-file", "-"], "{"),
        ] {
            assert!(piped(args, stdin).is_err(), "{args:?}");
        }
        let moves = piped(&["layout", "--moves-file", "-"], r#"{"notes":[]}"#).unwrap();
        assert_eq!(moves.body.unwrap()["notes"], json!([]));
    }

    #[test]
    fn note_text() {
        for (args, text) in [
            (&["note", "--text", "a"][..], "a"),
            (&["note", "--text=--b"], "--b"),
            (&["note", "--nope"], "--nope"),
            (&["note", "--text is odd"], "--text is odd"),
            (&["note", "--"], "--"),
            (&["note", "--", "--raw"], "--raw"),
            (&["note", "--", "--text"], "--text"),
        ] {
            let call = call(args).unwrap();
            assert_eq!(call.body.unwrap()["text"], text);
            assert!(!call.raw);
        }
        for args in [
            &["note", "a", "--text", "b"][..],
            &["note", "--text-file", "-", "a"],
            &["note", "a", "b"],
        ] {
            assert!(call(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn raw_flag() {
        for args in [
            &["--raw", "tools", "x"][..],
            &["tools", "--raw", "x"],
            &["tools", "x", "--raw"],
        ] {
            let call = call(args).unwrap();
            assert_eq!((&*call.route, call.raw), ("/tools/x", true));
        }
        assert!(call(&["swarm", "--raw", "status"]).unwrap().raw);
        assert!(call(&["context", "--raw", "--all"]).unwrap().raw);
        let value = call(&["generate", "--prompt", "--raw"]).unwrap();
        assert!(!value.raw);
        assert_eq!(value.body.unwrap()["prompt"], "--raw");
    }

    #[test]
    fn nested_help() {
        for (args, has, lacks) in [
            (&["--help"][..], "swarm stop", "\0"),
            (&["nope", "-h"], "swarm stop", "\0"),
            (&["help"], "swarm stop", "\0"),
            (&["help", "swarm", "spawn"], "swarm spawn", "swarm stop"),
            (&["swarm", "--help"], "swarm stop", "generate"),
            (&["swarm", "nope", "-h"], "swarm stop", "generate"),
            (
                &["swarm", "spawn", "--help"],
                "swarm spawn (--prompt P | --prompt-file PATH)",
                "swarm stop",
            ),
            (
                &["swarm", "spawn", "--prompt", "p", "-h"],
                "[--note",
                "tools",
            ),
            (&["generate", "--help"], "--guide-rev R", "swarm"),
            (
                &["generate", "--prompt-file", "-", "--help"],
                "--model",
                "swarm",
            ),
            (&["creator", "logs", "-h"], "creator runtime", "swarm"),
            (&["--raw", "tools", "x", "--help"], "tools [id]", "swarm"),
            (&["note", "-h"], "--text-file PATH", "swarm"),
        ] {
            let text = help(&strings(args)).unwrap_or_else(|| panic!("{args:?}"));
            assert!(text.contains(has) && !text.contains(lacks), "{text}");
            for flag in [
                "--params-file",
                "--prompt-file",
                "--text-file",
                "--raw",
                "stdin",
            ] {
                assert!(text.contains(flag), "{args:?} {flag}");
            }
        }
        for args in [
            &["tools"][..],
            &["generate", "--prompt", "--help"],
            &["note", "--", "-h"],
        ] {
            assert_eq!(help(&strings(args)), None);
        }
    }

    #[test]
    fn help_lists_every_flag() {
        for command in [
            "context",
            "graph",
            "guide",
            "options",
            "generate",
            "action",
            "pending",
            "progress",
            "commit",
            "note",
            "section",
            "delete",
            "layout",
            "swarm spawn",
            "swarm status",
            "swarm wait",
            "exec",
        ] {
            let text = usage(&command.split(' ').collect::<Vec<_>>());
            let text = text.strip_suffix(NOTES).unwrap();
            for flag in lookup(command).unwrap().flags {
                assert!(
                    text.contains(&format!("--{}", flag.0)),
                    "{command} {}",
                    flag.0
                );
            }
        }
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
    fn canvas_queries() {
        let args = [
            "graph",
            "--scope",
            "selection",
            "--section",
            "a b",
            "--root",
            "a&b",
            "--depth",
            "2",
            "--kind",
            "video",
            "--stage",
            "draft",
            "--cursor",
            "3",
            "--limit",
            "4",
        ];
        assert_eq!(call(&args).unwrap().route, "/graph?scope=selection&sectionId=a%20b&rootId=a%26b&depth=2&mediaKind=video&stage=draft&cursor=3&runId=run&limit=4");
        assert!(help(&strings(&["inspect", "--help"]))
            .unwrap()
            .contains("10 IDs"));
        assert!(help(&strings(&["--help"]))
            .unwrap()
            .contains("graph [--scope"));
        for args in [
            &["inspect"][..],
            &["inspect", "a,b"],
            &[
                "inspect", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11",
            ],
            &["graph", "--scope", "section"],
            &["graph", "--scope", "lineage"],
            &["graph", "--kind", "other"],
            &["graph", "--depth", "x"],
        ] {
            assert!(call(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn get_routes() {
        for (args, route) in [
            (&["context"][..], "/context?runId=run"),
            (&["graph"], "/graph?runId=run"),
            (&["inspect", "a", "b c"], "/inspect?runId=run&ids=a%2Cb%20c"),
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
    fn exec_requests() {
        let code = "const g = await sietch.canvas.graph();\nreturn '한글' + g;";
        let default = call(&["exec", "--code", code]).unwrap();
        assert_eq!(default.route, "/ptc/exec");
        assert_eq!(default.body, Some(json!({"code":code,"runId":"run"})));
        assert_eq!(default.timeout.as_millis(), 315_000);
        assert!(!default.raw);

        let path = temp("exec.js", format!("\u{feff}{code}"));
        for (source, stdin) in [(&*path, ""), ("-", code)] {
            let args = [
                "exec",
                "--code-file",
                source,
                "--timeout-ms",
                "120000",
                "--max-generations=8",
                "--raw",
            ];
            let call = piped(&args, stdin).unwrap();
            assert_eq!(
                call.body,
                Some(json!({"code":code,"timeoutMs":120_000,"maxGenerations":8,"runId":"run"}))
            );
            assert_eq!(call.timeout.as_millis(), 135_000);
            assert!(call.raw);
        }
        std::fs::remove_file(path).unwrap();

        for (flag, key, values) in [
            ("--timeout-ms", "timeoutMs", [1000, 300_000]),
            ("--max-generations", "maxGenerations", [1, 32]),
        ] {
            for value in values {
                let call = call(&["exec", "--code", "1", flag, &value.to_string()]).unwrap();
                assert_eq!(call.body.unwrap()[key], value);
            }
        }
        // The limit counts bytes, not characters.
        let max = "가".repeat(MAX_CODE_BYTES / 3) + "a";
        assert_eq!(max.len(), MAX_CODE_BYTES);
        assert!(call(&["exec", "--code", &max]).is_ok());
        let error = call(&["exec", "--code", &(max + "a")]).unwrap_err();
        assert!(error.contains("65537 bytes"), "{error}");
    }

    #[test]
    fn exec_help() {
        for args in [
            &["help", "exec"][..],
            &["exec", "--help"],
            &["exec", "--code-file", "-", "-h"],
        ] {
            let text = help(&strings(args)).unwrap();
            for part in [
                "--code JS | --code-file PATH",
                "--timeout-ms",
                "--max-generations",
                "sietch.canvas",
                "(default 30000)",
                "(default 8)",
                "graph({scope?, sectionId?, rootId?, depth?, mediaKind?, stage?, limit?, cursor?})",
                "default 20, max 100",
                "pass nextCursor as cursor",
                "sections:[{id,title,x,y,w,h,artifactCount,noteCount}], total, items, nextCursor}",
                "items:[{id,kind,label,size:[w,h],aspect,section,sectionAmbiguous,parents,children,masks,stage,model,method}]",
                "inspect([id, ...])  1..=10 IDs -> {seq, items:",
                "missing}",
                "arrange([{id, x, y, w?, h?}]) -> {ok, seq}",
                "section(title, {x?, y?, w?, h?, color?}) -> {id, title, x, y, w, h}",
                "note(text, {title?, x?, y?, sectionId?}) -> {id, text, x, y, w, h}",
                "commit(path, {label?, stage?, sectionId?, parentIds?, method?}) -> {id, filePath,",
                "delete([id, ...])",
                "sietch.tools",
                "list()",
                "describe(id)",
                "sietch.plugin",
                "action(pluginId, action, params?)",
                "sietch.generate(opts)",
                "sietch.swarm",
                "profiles()",
                "spawn(opts)",
                "status(runId?)",
                "wait(runIds, timeoutMs?)",
                "print(...)",
                "console.log(...)",
                "return value;",
                "Plan, Blind, Budget and Cancel",
                "9.6 KB",
            ] {
                assert!(text.contains(part), "{args:?} {part}");
            }
        }
        let top = help(&strings(&["--help"])).unwrap();
        assert!(top.contains("\n  exec (--code") && !top.contains("sietch.canvas"));
    }

    #[test]
    fn run_id_is_optional() {
        for run in [None, Some("")] {
            let parse = |args: &[&str]| parse(&strings(args), run, &mut std::io::empty()).unwrap();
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

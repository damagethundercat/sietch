mod catalog;
mod h3;
mod profiles;
mod runner;
mod sdcpp;
mod sdserver;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

#[derive(Deserialize, Serialize, Debug)]
struct Lora {
    name: String,
    #[serde(default = "one")]
    strength: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
}
fn one() -> f64 {
    1.0
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reference {
    path: String,
    media_kind: String,
    id: Option<String>,
    mask_for_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    job_id: String,
    generator_id: String,
    prompt: String,
    output_dir: PathBuf,
    #[serde(default)]
    references: Vec<Reference>,
    #[serde(default)]
    params: V,
    #[serde(default)]
    config: V,
    aspect_ratio: Option<String>,
    image_size: Option<String>,
}
fn field<'a>(v: &'a V, key: &str) -> Option<&'a str> {
    v[key].as_str().filter(|s| !s.trim().is_empty())
}
fn integer(v: &V, key: &str, default: i64, min: i64, max: i64) -> Result<i64> {
    if v[key].is_null() {
        return Ok(default);
    }
    let n = v[key]
        .as_i64()
        .with_context(|| format!("Expected integer {key}"))?;
    ensure!((min..=max).contains(&n), "{key} outside {min}..{max}");
    Ok(n)
}
struct Plan {
    exe: PathBuf,
    args: Vec<String>,
    output: PathBuf,
    preview: Option<PathBuf>,
    dry: bool,
    recipe: V,
}
fn arg(args: &mut Vec<String>, flag: &str, value: impl ToString) {
    args.extend([flag.to_owned(), value.to_string()])
}
fn generate(mut r: Request, cancel: &AtomicBool, epoch: usize) -> Result<V> {
    let paths = catalog::Paths::new(&r.config);
    let profile_path = profiles::store_path(&r.config);
    let (merged, used_profile) =
        profiles::resolve_params(&profile_path, &r.generator_id, &r.params)?;
    r.params = merged;
    if let Some(name) = used_profile {
        if let Some(obj) = r.params.as_object_mut() {
            obj.insert("profile".into(), json!(name));
        }
    }
    let loras: Vec<Lora> =
        serde_json::from_value(r.params.get("loras").cloned().unwrap_or(json!([])))?;
    let mut plan = match r.generator_id.as_str() {
        "h3-ref2va" => h3::build(&r, &paths, &loras)?,
        "sd-cpp" => sdcpp::build(&r, &paths, &loras)?,
        _ => bail!("Unknown generatorId"),
    };
    fs::create_dir_all(&r.output_dir)?;
    ensure!(
        plan.dry || !plan.output.exists(),
        "Output already exists, use a fresh outputDir"
    );
    if let Some(dir) = &plan.preview {
        fs::create_dir_all(dir)?;
    }
    let batch = if r.generator_id == "sd-cpp" {
        integer(&r.params, "batchCount", 1, 1, 8)?
    } else {
        1
    };
    if batch > 1 || (r.generator_id == "sd-cpp" && paths.server.is_some()) {
        ensure!(
            sdcpp::batch_files(&r.output_dir)?.is_empty(),
            "Use a fresh batch outputDir"
        );
    }
    plan.recipe["params"] = r.params.clone();
    plan.recipe["loras"] = json!(loras);
    if r.generator_id == "sd-cpp" && paths.server.is_some() {
        return sdserver::generate(&r, &paths, &loras, plan.recipe, cancel, epoch);
    }
    let _gpu = sdserver::MANAGER.one_shot(cancel, epoch)?;
    let render_h3 = !plan.dry && r.generator_id == "h3-ref2va";
    if render_h3 {
        if let Err(err) = h3::probe_plan(&mut plan) {
            eprintln!("H3 plan probe failed, using request recipe: {err:#}");
        }
    }
    let mut command = runner::command(&plan.exe);
    command.args(&plan.args);
    let cmd = format!("{command:?}");
    let output = runner::run(command, &r.job_id, cancel, &plan)?;
    if plan.dry {
        let report: V = serde_json::from_str(&output)?;
        ensure!(
            report["ok"] == true,
            "H3 validation failed: {}",
            report["report"]
        );
        // A successful v1 generation must point to importable media.
        progress(
            &r.job_id,
            "validated",
            Some(100.),
            "H3 dry run passed",
            None,
        );
        bail!(
            "Dry run passed. Disable dryRun to render an MP4. Checkpoint {} · {}",
            report["resolved"]["checkpoint"],
            report["report"]
        );
    }
    if batch > 1 {
        let files = sdcpp::batch_files(&r.output_dir)?;
        ensure!(
            files.len() == batch as usize
                && files
                    .iter()
                    .all(|p| p.metadata().is_ok_and(|m| m.len() > 0)),
            "Expected {batch} nonempty images, found {} files",
            files.len()
        );
        plan.output = files[0].clone();
        plan.recipe["extraPaths"] = json!(&files[1..]);
    }
    ensure!(
        plan.output
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0),
        "Backend produced no media at {}",
        plan.output.display()
    );
    if render_h3 {
        h3::apply_rendered_output(&mut plan.recipe, &output);
    }
    let result = &mut plan.recipe;
    result["path"] = json!(plan.output);
    result["command"] = json!(cmd);
    result["model"] = json!(r.generator_id);
    progress(&r.job_id, "done", Some(100.), "Complete", None);
    Ok(plan.recipe)
}

fn send(v: V) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        eprintln!("stdout unavailable")
    }
}
fn notification(
    job: &str,
    stage: &str,
    percent: Option<f64>,
    message: &str,
    preview: Option<&Path>,
) -> V {
    let mut params = json!({"jobId":job,"stage":stage,"message":message});
    if let Some(n) = percent {
        params["percent"] = json!(n)
    }
    if let Some(path) = preview {
        params["previewPath"] = json!(path)
    }
    json!({"jsonrpc":"2.0","method":"plugin.progress","params":params})
}
fn progress(job: &str, stage: &str, percent: Option<f64>, message: &str, preview: Option<&Path>) {
    send(notification(job, stage, percent, message, preview))
}
fn response(id: V, result: Result<V>, code: i32) -> V {
    match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":format!("{e:#}")}}),
    }
}
fn parse(line: &str) -> std::result::Result<V, V> {
    let v: V = serde_json::from_str(line)
        .map_err(|_| response(V::Null, Err(anyhow::anyhow!("Parse error")), -32700))?;
    if v["jsonrpc"] != "2.0"
        || !v["method"].is_string()
        || !(v["id"].is_null() || v["id"].is_string() || v["id"].is_number())
    {
        return Err(response(
            V::Null,
            Err(anyhow::anyhow!("Invalid Request")),
            -32600,
        ));
    }
    Ok(v)
}
fn unload(active_jobs: usize) -> V {
    let stopped = sdserver::MANAGER.unload();
    json!({"unloaded":stopped || active_jobs == 0,"activeJobs":active_jobs})
}

fn main() {
    let jobs = Arc::new(Mutex::new(HashMap::<String, Arc<AtomicBool>>::new()));
    let mut handles: Vec<thread::JoinHandle<()>> = vec![];
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        handles.retain(|h| !h.is_finished());
        let v = match parse(&line) {
            Ok(v) => v,
            Err(e) => {
                send(e);
                continue;
            }
        };
        let p = &v["params"];
        let request_id = v.get("id").cloned();
        let reply = move |res, code| {
            if let Some(id) = request_id {
                send(response(id, res, code))
            }
        };
        let epoch = sdserver::MANAGER.epoch();
        match v["method"].as_str().unwrap() {
            "plugin.unload" => {
                let active_jobs = jobs.lock().unwrap().len();
                reply(Ok(unload(active_jobs)), 0)
            }
            "plugin.cancel" => {
                let cancelled = field(p, "jobId").is_some_and(|id| {
                    jobs.lock()
                        .unwrap()
                        .get(id)
                        .is_some_and(|c| !c.swap(true, Ordering::SeqCst))
                });
                reply(Ok(json!({"cancelled":cancelled})), 0)
            }
            "plugin.generate" => {
                let r: Request = match serde_json::from_value::<Request>(p.clone()) {
                    Ok(r) if !r.job_id.trim().is_empty() => r,
                    _ => {
                        reply(
                            Err(anyhow::anyhow!(
                                "Invalid generation parameters or missing jobId"
                            )),
                            -32602,
                        );
                        continue;
                    }
                };
                let cancel = Arc::new(AtomicBool::new(false));
                let id = r.job_id.clone();
                let jobs = jobs.clone();
                {
                    let mut map = jobs.lock().unwrap();
                    if map.contains_key(&id) {
                        reply(Err(anyhow::anyhow!("Duplicate jobId")), -32602);
                        continue;
                    }
                    map.insert(id.clone(), cancel.clone());
                }
                handles.push(thread::spawn(move || {
                    let result = generate(r, &cancel, epoch);
                    jobs.lock().unwrap().remove(&id);
                    if cancel.load(Ordering::SeqCst) {
                        reply(Err(anyhow::anyhow!("Cancelled")), -32800)
                    } else {
                        reply(result, -32000)
                    }
                }));
            }
            "plugin.describe" | "plugin.action" => {
                let action = if v["method"] == "plugin.describe" {
                    "describe"
                } else {
                    field(p, "action").unwrap_or("")
                }
                .to_owned();
                let config = p["config"].clone();
                let action_params = p["params"].clone();
                handles.push(thread::spawn(move || {
                    let path = profiles::store_path(&config);
                    let res = match action.as_str() {
                        "warm_server" => sdserver::warm(&config, &action_params, epoch),
                        "list_samplers" => Ok(sdserver::samplers()),
                        "list_profiles" => profiles::list(&path),
                        "save_profile" => profiles::save(&path, &action_params),
                        "delete_profile" => profiles::delete(&path, &action_params),
                        _ => catalog::query(&config, &action, &action_params),
                    };
                    reply(res, -32602)
                }));
            }
            _ => reply(Err(anyhow::anyhow!("Method not found")), -32601),
        }
    }
    sdserver::MANAGER.unload();
    for handle in handles {
        let _ = handle.join();
    }
}

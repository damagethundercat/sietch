use anyhow::{Context, Result, bail};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::Instant,
};
fn library() -> Result<PathBuf> {
    let path = if let Some(p) = env::var_os("SIETCH_MESHKIT_PATH") {
        PathBuf::from(p)
    } else if Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("Cargo.toml")
        .is_file()
    {
        env!("CARGO_MANIFEST_DIR").into()
    } else {
        env::current_exe()?
            .parent()
            .unwrap()
            .join("../../tools/meshkit")
    };
    if !path.join("Cargo.toml").is_file() {
        bail!("missing meshkit at {}", path.display())
    }
    Ok(path.canonicalize()?)
}
fn update(path: &Path, data: &[u8]) -> Result<()> {
    if fs::read(path).as_deref().ok() != Some(data) {
        fs::write(path, data)?
    }
    Ok(())
}
fn main() -> Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    let command = args.next().unwrap_or_default();
    let root = library()?;
    let cache = std::path::absolute(if let Some(p) = env::var_os("SIETCH_MESHKIT_CACHE") {
        PathBuf::from(p)
    } else {
        env::home_dir()
            .context("missing home")?
            .join(".sietch/cache/meshkit")
    })?;
    let runner = cache.join("runner");
    let target = cache.join("target");
    let exe = target
        .join("debug")
        .join(format!("meshkit-script{}", env::consts::EXE_SUFFIX));
    let manifest = format!(
        r#"[package]
name = "meshkit-script"
version = "0.0.0"
edition = "2024"

[workspace]

[dependencies]
meshkit = {{ path = {} }}

[profile.dev]
opt-level = 0
debug = 0
incremental = true

[profile.dev.package."*"]
opt-level = 3
"#,
        serde_json::to_string(root.to_str().context("path must be UTF-8")?)?
    );
    let toml = runner.join("Cargo.toml");
    if command == "info" {
        println!(
            "meshkit: {}\ncache: {}\nwarmed: {}",
            root.display(),
            cache.display(),
            exe.is_file() && fs::read_to_string(toml).ok() == Some(manifest)
        );
        return Ok(ExitCode::SUCCESS);
    }
    let warm = command == "warm";
    let source = if warm {
        b"fn main() {}\n".to_vec()
    } else if command == "run" {
        let script = args.next().context("missing script")?;
        if let Some(arg) = args.next()
            && arg != "--"
        {
            bail!("use -- before script arguments")
        }
        fs::read(&script).with_context(|| format!("reading {script:?}"))?
    } else {
        bail!("usage: meshkit warm | info | run <script.rs> [-- args...]")
    };
    let start = Instant::now();
    fs::create_dir_all(runner.join("src"))?;
    let lock = fs::File::create(cache.join("runner.lock"))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    update(&toml, manifest.as_bytes())?;
    // Seed the resolver with the library lock, including csgrs' yanked core2 dependency.
    let seed = root.join("Cargo.lock");
    if !runner.join("Cargo.lock").exists() && seed.exists() {
        fs::copy(seed, runner.join("Cargo.lock"))?;
    }
    update(&runner.join("src/main.rs"), &source)?;
    if !Command::new("cargo")
        .args(["build", "--quiet"])
        .current_dir(runner)
        .env("CARGO_TARGET_DIR", target)
        .status()?
        .success()
    {
        bail!("script build failed")
    }
    let build = start.elapsed().as_millis();
    if warm {
        eprintln!("[meshkit] warm: {build}ms");
        return Ok(ExitCode::SUCCESS);
    }
    let now = Instant::now();
    let status = Command::new(exe).args(args).status()?;
    eprintln!(
        "[meshkit] build: {build}ms | run: {}ms",
        now.elapsed().as_millis()
    );
    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}

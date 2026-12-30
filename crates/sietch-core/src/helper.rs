use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub(crate) const NATIVE: &str = if cfg!(windows) {
    "sietch-bridge.exe"
} else {
    "sietch-bridge"
};

pub fn prepend_bin_to_path(settings_dir: &Path) -> OsString {
    let bin = settings_dir.join("bin");
    let path = env::var_os("PATH").unwrap_or_default();
    if let Err(err) = materialize(&bin, native().as_deref()) {
        eprintln!("Cannot install sietch-bridge: {err}");
        return path;
    }
    env::join_paths(std::iter::once(bin).chain(env::split_paths(&path))).unwrap_or(path)
}

/// Native helper shipped next to the running executable.
fn native() -> Option<PathBuf> {
    native_from(&env::current_exe().ok()?)
}

/// Cargo puts examples and tests one level below the helper. Never look above any
/// other directory, where an unrelated executable could be picked up.
fn native_from(exe: &Path) -> Option<PathBuf> {
    let sibling = exe.with_file_name(NATIVE);
    if sibling.is_file() {
        return Some(sibling);
    }
    let dir = exe.parent()?;
    if !matches!(dir.file_name()?.to_str()?, "examples" | "deps") {
        return None;
    }
    let path = dir.parent()?.join(NATIVE);
    path.is_file().then_some(path)
}

/// Installs the native helper when there is one, otherwise the slower scripts.
pub(crate) fn materialize(bin: &Path, native: Option<&Path>) -> anyhow::Result<()> {
    fs::create_dir_all(bin)?;
    if let Some(native) = native {
        match install_native(bin, native) {
            Ok(()) => return Ok(()),
            Err(e) => eprintln!("Cannot install native sietch-bridge: {e}"),
        }
    }
    install_scripts(bin)
}

/// Writes only when the size or content differs.
fn install(path: &Path, body: &[u8]) -> anyhow::Result<()> {
    let same = fs::metadata(path).is_ok_and(|m| m.len() == body.len() as u64)
        && fs::read(path).is_ok_and(|b| b == body);
    if !same {
        #[cfg(windows)]
        if path.extension().is_some_and(|e| e == "exe") {
            set_aside(path);
        }
        crate::store::atomic(path, body)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(path)?.permissions().mode() & 0o777 != 0o755 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

/// Windows cannot overwrite a running executable, such as a pending `swarm wait`, but can rename it.
#[cfg(windows)]
fn set_aside(path: &Path) {
    const SUFFIX: &str = ".sietch-bridge.old";
    let dir = path.parent().unwrap();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().ends_with(SUFFIX) {
            let _ = fs::remove_file(entry.path());
        }
    }
    // Replace atomically unless the file is locked.
    if path.exists() && fs::OpenOptions::new().write(true).open(path).is_err() {
        let _ = fs::rename(path, dir.join(format!("{}{SUFFIX}", crate::store::id())));
    }
}

fn install_native(bin: &Path, native: &Path) -> anyhow::Result<()> {
    install(&bin.join(NATIVE), &fs::read(native)?)?;
    #[cfg(windows)]
    {
        // Git Bash may resolve the extensionless name first.
        install(&bin.join("sietch-bridge"), SHIM.as_bytes())?;
        for stale in ["sietch-bridge.cmd", "sietch-bridge.ps1"] {
            // Harmless leftovers: PATHEXT ranks .exe above .cmd.
            let _ = fs::remove_file(bin.join(stale));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) const SHIM: &str = "#!/bin/sh\nexec \"$(dirname \"$0\")/sietch-bridge.exe\" \"$@\"\n";

fn install_scripts(bin: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        fs::create_dir_all(bin.parent().unwrap().join("lib"))?;
        if let Err(e) = fs::remove_file(bin.join("sietch-bridge.ps1")) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e.into());
            }
        }
        // Left by another build, it would shadow the .cmd below.
        let exe = bin.join(NATIVE);
        if exe.exists() && fs::remove_file(&exe).is_err() {
            set_aside(&exe);
        }
    }
    for &(name, body) in SCRIPTS {
        let path = if name.ends_with(".ps1") {
            bin.parent().unwrap().join("lib").join(name)
        } else {
            bin.join(name)
        };
        install(&path, body.as_bytes())?;
    }
    Ok(())
}

#[cfg(windows)]
const SCRIPTS: &[(&str, &str)] = &[
    (
        "sietch-bridge.cmd",
        r#"@echo off
rem sietch-bridge v1
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0..\lib\sietch-bridge.ps1" %*
"#,
    ),
    (
        "sietch-bridge",
        r#"#!/bin/sh
# sietch-bridge v1
exec powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$(cygpath -w "$(dirname "$0")/../lib/sietch-bridge.ps1" 2>/dev/null || echo "$(dirname "$0")/../lib/sietch-bridge.ps1")" "$@"
"#,
    ),
    (
        "sietch-bridge.ps1",
        r#"# sietch-bridge v1
$ErrorActionPreference = 'Stop'
$utf8NoBom = [Text.UTF8Encoding]::new($false)
[Console]::InputEncoding = $utf8NoBom
[Console]::OutputEncoding = $utf8NoBom
$OutputEncoding = $utf8NoBom
$token = $env:SIETCH_API_TOKEN
if (!$token -or !$env:SIETCH_API_URL) { [Console]::Error.WriteLine('Missing bridge environment'); exit 1 }
try {
    $cmd = $args[0]
    $data = @{}
    if ($env:SIETCH_RUN_ID) { $data.runId = $env:SIETCH_RUN_ID }
    $route = "/$cmd"
    $method = 'POST'
    $i = 1
    $allowed = @()
    $query = @()
    switch ($cmd) {
        'creator' {
            if ($data.runId) { $query += 'runId=' + [uri]::EscapeDataString($data.runId) }
            $data = @{}
            $op = $args[$i++]
            if ($op -eq 'runtime') {
                $route = '/creator/runtime'
                $method = 'GET'
            } elseif ($op -eq 'install') {
                if (!$args[$i]) { throw 'Missing path' }
                $route = '/creator/plugins/install'
                $data.path = $args[$i++]
            } elseif ($op -in 'logs','reload','enable') {
                if (!$args[$i]) { throw 'Missing plugin ID' }
                $route = '/creator/plugins/' + [uri]::EscapeDataString($args[$i++]) + '/' + $op
                if ($op -eq 'logs') { $method = 'GET' }
                if ($op -eq 'enable') {
                    $data.enabled = $args[$i] -ne '--disable'
                    if (!$data.enabled) { $i++ }
                }
            } else { throw 'Unknown creator command' }
        }
        'panel-open' {
            $route = '/panels/open'
            $parts = $args[$i++] -split ':', 2
            if (!$parts[0] -or !$parts[1]) { throw 'Expected plugin:panel' }
            $data.pluginId = $parts[0]
            $data.panelId = $parts[1]
        }
        'skill' {
            $method = 'GET'
            $route = '/skills'
            switch ($args[$i++]) {
                'list' {}
                'read' {
                    if (!$args[$i]) { throw 'Missing skill slug' }
                    $route += '/' + [uri]::EscapeDataString($args[$i++])
                }
                default { throw 'Unknown skill command' }
            }
        }
        'swarm' {
            $op = $args[$i++]
            $route = "/swarm/$op"
            switch ($op) {
                'profiles' { $method = 'GET' }
                'spawn' { $allowed = 'prompt','profile','title','artifact','note' }
                'status' {
                    $method = 'GET'
                    $allowed = @('id')
                    if ($data.runId) { $query += 'runId=' + [uri]::EscapeDataString($data.runId) }
                }
                'wait' { $allowed = 'id','timeout' }
                'stop' { $data.workerId = $args[$i++] }
                default { throw 'Unknown swarm command' }
            }
        }
        'context' {
            $method = 'GET'
            if ($args[$i] -eq '--all') { $query += 'all=1'; $i++ }
            if ($data.runId) { $query += 'runId=' + [uri]::EscapeDataString($data.runId) }
        }
        'guide' {
            $method = 'GET'
            $route = '/tools/' + [uri]::EscapeDataString($args[$i++]) + '/guide'
            $allowed = @('key')
        }
        'options' {
            $method = 'GET'
            $route = '/tools/' + [uri]::EscapeDataString($args[$i++]) + '/options/' + [uri]::EscapeDataString($args[$i++])
            $allowed = 'q','limit'
        }
        'generate' { $allowed = 'prompt','model','aspect','size','stage','summary','guide-rev','parent','ref-file','section','params-json' }
        'action' {
            $route = '/plugins/' + [uri]::EscapeDataString($args[$i++]) + '/' + [uri]::EscapeDataString($args[$i++])
            $allowed = @('params-json')
        }
        'tools' {
            $method = 'GET'
            if ($args[1]) { $route += '/' + [uri]::EscapeDataString($args[1]); $i++ }
        }
        'open-panel' {
            $route = '/panels/open'
            $data.pluginId = $args[$i++]
            if ($args[$i]) { $data.panelId = $args[$i++] }
        }
        'section' {
            $route = '/sections'
            $allowed = 'title','artifact','id','x','y','w','h','padding','color','cols','gap'
        }
        'delete' { $route = '/canvas/delete'; $allowed = 'artifact','note','section' }
        'layout' { $route = '/canvas/move'; $allowed = 'moves-json','moves-file' }
        'note' { $data.text = $args[$i++] }
        'progress' {
            $route = '/pending/' + [uri]::EscapeDataString($args[$i++]) + '/progress'
            $allowed = 'percent','stage','message','preview'
        }
        'pending' { $allowed = 'label','method','parent','stage' }
        'commit' {
            $data.path = $args[$i++]
            $allowed = 'pending','label','method','summary','prompt','parent','section','stage','params-json'
        }
        default { throw 'Unknown command' }
    }
    while ($i -lt $args.Count) {
        $flag = $args[$i++]
        if ($cmd -eq 'section' -and $flag -eq '--arrange') { $data.arrange = $true; continue }
        if (!$flag.StartsWith('--') -or $i -ge $args.Count) { throw 'Expected --option value' }
        $key = $flag.Substring(2)
        if ($key -notin $allowed) { throw 'Unknown option' }
        $value = $args[$i++]
        if ($cmd -eq 'swarm' -and $key -eq 'id') { $data.workerIds = @($data.workerIds + @($value)); continue }
        if ($method -eq 'GET') { $query += $key + '=' + [uri]::EscapeDataString($value); continue }
        switch ($key) {
            'note' { $data.noteIds = @($data.noteIds + @($value)) }
            'timeout' { $data.timeoutSecs = [int]$value }
            'artifact' { $data.artifactIds = @($data.artifactIds + @($value)) }
            { $_ -in 'x','y','w','h','padding','gap' } { $data[$key] = [double]$value }
            'cols' {
                if ($value -notmatch '^[0-9]+$' -or [int]$value -lt 1) { throw 'Expected positive --cols' }
                $data.cols = [int]$value
            }
            { $_ -in 'moves-json','moves-file' } {
                if ($moves) { throw 'Specify only one moves source' }
                if ($key -eq 'moves-file') {
                    $path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($value)
                    $value = [IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)
                }
                if (!$value.TrimStart().StartsWith('{')) { throw 'Expected moves object' }
                $moves = ConvertFrom-Json -InputObject $value
                foreach ($name in 'artifacts','notes','sections') {
                    if ($moves.PSObject.Properties[$name]) {
                        if ($moves.$name -isnot [array]) { throw 'Expected moves array' }
                        $data[$name] = $moves.$name
                    }
                }
            }
            'model' { $data.modelId = $value }
            'aspect' { $data.aspectRatio = $value }
            'size' { $data.imageSize = $value }
            'guide-rev' { $data.guideRev = $value }
            'params-json' {
                if (!$value.TrimStart().StartsWith('{')) { throw 'Expected a JSON object for --params-json' }
                $data.params = ConvertFrom-Json -InputObject $value -ErrorAction Stop
            }
            'section' {
                if ($cmd -eq 'delete') { $data.sectionIds = @($data.sectionIds + @($value)) }
                else { $data.sectionId = $value }
            }
            'ref-file' { $data.refFiles = @($data.refFiles + @($value)) }
            'parent' { $data.parentIds = @($data.parentIds + @($value)) }
            'percent' { $data.percent = [double]$value }
            'pending' { $data.pendingId = $value }
            'preview' { $data.previewPath = $value }
            default { $data[$key] = $value }
        }
    }
    if ($i -gt $args.Count -or ($cmd -eq 'pending' -and !$data.label)) { throw 'Missing argument' }
    if ($cmd -eq 'delete' -and !$data.artifactIds -and !$data.noteIds -and !$data.sectionIds) { throw 'Missing IDs' }
    if ($cmd -eq 'layout' -and !$data.ContainsKey('artifacts') -and !$data.ContainsKey('notes') -and !$data.ContainsKey('sections')) { throw 'Missing moves object' }
    if ($method -eq 'GET' -and $data.workerIds) { $query += 'ids=' + [uri]::EscapeDataString(($data.workerIds -join ',')) }
    if ($query.Count) { $route += '?' + ($query -join '&') }
    if ($cmd -eq 'generate' -and !$data.prompt) { throw 'Missing prompt' }
    if ($cmd -in 'pending','commit','generate' -and $data.stage -and $data.stage -notin 'draft','final') { throw 'Invalid stage' }
    $request = @{
        Uri = $env:SIETCH_API_URL.TrimEnd('/') + $route
        Headers = @{Authorization="Bearer $token"}
        Method = $method
        MaximumRedirection = 0
        TimeoutSec = $(if ($route -eq "/swarm/wait") { 660 } elseif ($cmd -in 'action','generate') { 600 } else { 60 })
    }
    if ($env:SIETCH_SESSION_SLOT) { $request.Headers['X-Sietch-Slot'] = $env:SIETCH_SESSION_SLOT }
    if ($method -eq 'POST') {
        $request.ContentType = 'application/json; charset=utf-8'
        $request.Body = [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -InputObject $data -Compress -Depth 100))
    }
    $result = Invoke-RestMethod @request
    $json = ConvertTo-Json -InputObject $result -Compress -Depth 100
    [Console]::WriteLine($json.Replace($token,'[redacted]'))
} catch {
    $message = $_.Exception.Message
    $body = $_.ErrorDetails.Message
    $response = $_.Exception.Response
    if ($response) {
        $message = 'HTTP ' + [int]$response.StatusCode + ' ' + $message
        if (!$body) {
            try {
                $reader = [IO.StreamReader]::new($response.GetResponseStream(), [Text.Encoding]::UTF8)
                try { $body = $reader.ReadToEnd() } finally { $reader.Dispose() }
            } catch {}
        }
    }
    [Console]::Error.WriteLine(($message + [Environment]::NewLine + $body).Replace($token,'[redacted]'))
    exit 1
}
"#,
    ),
];

#[cfg(unix)]
const SCRIPTS: &[(&str, &str)] = &[("sietch-bridge", PYTHON)];

#[cfg(any(unix, test))]
pub(crate) const PYTHON: &str = r#"#!/usr/bin/env python3
# sietch-bridge v1
import urllib.error
import argparse, json, os, sys, urllib.parse as url, urllib.request as http

def main(token):
    class SafeParser(argparse.ArgumentParser):
        def error(self, message):
            super().error(message.replace(token, '[redacted]'))

    parser = SafeParser()
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('context').add_argument('--all', action='store_const', const='1')
    commands.add_parser('panel-open').add_argument('panel')
    creator = commands.add_parser('creator').add_subparsers(dest='op', required=True)
    creator.add_parser('runtime')
    creator.add_parser('install').add_argument('path')
    for op in ('logs','reload','enable'):
        sub = creator.add_parser(op)
        sub.add_argument('id')
        if op == 'enable':
            sub.add_argument('--disable', action='store_false', dest='enabled')
    skill = commands.add_parser('skill').add_subparsers(dest='op', required=True)
    skill.add_parser('list')
    skill.add_parser('read').add_argument('slug')
    swarm = commands.add_parser('swarm').add_subparsers(dest='op', required=True)
    swarm.add_parser('profiles')
    spawn = swarm.add_parser('spawn')
    spawn.add_argument('--prompt', required=True)
    spawn.add_argument('--profile')
    spawn.add_argument('--title')
    spawn.add_argument('--artifact', dest='artifactIds', action='append')
    spawn.add_argument('--note', dest='noteIds', action='append')
    status = swarm.add_parser('status')
    wait = swarm.add_parser('wait')
    for sub in (status, wait):
        sub.add_argument('--id', dest='workerIds', action='append')
    wait.add_argument('--timeout', dest='timeoutSecs', type=int)
    swarm.add_parser('stop').add_argument('workerId')
    guide = commands.add_parser('guide')
    guide.add_argument('id')
    guide.add_argument('--key')
    options = commands.add_parser('options')
    options.add_argument('id')
    options.add_argument('field')
    options.add_argument('--q')
    options.add_argument('--limit', type=int)
    action = commands.add_parser('action')
    action.add_argument('plugin')
    action.add_argument('action')
    generate = commands.add_parser('generate')
    generate.add_argument('--prompt', required=True)
    generate.add_argument('--model', dest='modelId')
    generate.add_argument('--aspect', dest='aspectRatio')
    generate.add_argument('--size', dest='imageSize')
    generate.add_argument('--stage', choices=('draft','final'))
    generate.add_argument('--summary')
    generate.add_argument('--guide-rev', dest='guideRev')
    generate.add_argument('--section', dest='sectionId')
    generate.add_argument('--ref-file', dest='refFiles', action='append')
    generate.add_argument('--parent', dest='parentIds', action='append')
    commands.add_parser('tools').add_argument('id', nargs='?')
    panel = commands.add_parser('open-panel')
    panel.add_argument('pluginId')
    panel.add_argument('panelId', nargs='?')
    commands.add_parser('note').add_argument('text')
    section = commands.add_parser('section')
    section.add_argument('--title', required=True)
    section.add_argument('--artifact', dest='artifactIds', action='append')
    section.add_argument('--id')
    section.add_argument('--color')
    section.add_argument('--arrange', action='store_true', default=None)
    section.add_argument('--cols', type=int)
    for key in ('x','y','w','h','padding','gap'):
        section.add_argument('--' + key, type=float)
    delete = commands.add_parser('delete')
    for key in ('artifact','note','section'):
        delete.add_argument('--' + key, dest=key + 'Ids', action='append')
    layout = commands.add_parser('layout').add_mutually_exclusive_group(required=True)
    layout.add_argument('--moves-json', type=json.loads)
    layout.add_argument('--moves-file')
    progress = commands.add_parser('progress')
    progress.add_argument('id')
    progress.add_argument('--percent', type=float)
    progress.add_argument('--stage')
    progress.add_argument('--message')
    progress.add_argument('--preview', dest='previewPath')
    commit = commands.add_parser('commit')
    def params_object(raw):
        value = json.loads(raw)
        if not isinstance(value, dict):
            raise argparse.ArgumentTypeError('expected a JSON object')
        return value
    for p in (action, generate, commit):
        p.add_argument('--params-json', dest='params', type=params_object)
    commit.add_argument('path')
    commit.add_argument('--section', dest='sectionId')
    commit.add_argument('--pending', dest='pendingId')
    commit.add_argument('--summary')
    commit.add_argument('--prompt')
    for p in (commit, commands.add_parser('pending')):
        p.add_argument('--label', required=p is not commit)
        p.add_argument('--method')
        p.add_argument('--parent', dest='parentIds', action='append')
        p.add_argument('--stage', choices=('draft','final'))
    data = {k:v for k,v in vars(parser.parse_args()).items() if v is not None}
    command = data.pop('command')
    if command not in ('guide','options','tools') and os.getenv('SIETCH_RUN_ID'):
        data['runId'] = os.environ['SIETCH_RUN_ID']
    route = '/' + command
    creator_get = False
    if command == 'creator':
        op = data.pop('op')
        creator_get = op in ('runtime','logs')
        if op == 'runtime':
            route = '/creator/runtime'
        elif op == 'install':
            route = '/creator/plugins/install'
        else:
            route = '/creator/plugins/' + url.quote(data.pop('id'), safe='') + '/' + op
        if 'runId' in data:
            route += '?' + url.urlencode({'runId':data.pop('runId')})
    elif command == 'panel-open':
        route = '/panels/open'
        data['pluginId'], data['panelId'] = data.pop('panel').split(':', 1)
    elif command == 'skill':
        route = '/skills'
        if data.pop('op') == 'read':
            route += '/' + url.quote(data.pop('slug'), safe='')
    elif command == 'swarm':
        op = data.pop('op')
        route += '/' + op
        if op == 'status':
            if 'workerIds' in data:
                data['ids'] = ','.join(data.pop('workerIds'))
            route += '?' + url.urlencode(data)
    elif command == 'delete':
        route = '/canvas/delete'
        if not any(data.get(k) for k in ('artifactIds','noteIds','sectionIds')):
            parser.error('Missing IDs')
    elif command == 'section':
        if data.get('cols', 1) < 1:
            parser.error('Expected positive --cols')
        route = '/sections'
    elif command == 'layout':
        route = '/canvas/move'
        if 'moves_file' in data:
            with open(data.pop('moves_file'), encoding='utf-8-sig') as source:
                moves = json.load(source)
        else:
            moves = data.pop('moves_json')
        if not isinstance(moves, dict):
            parser.error('Expected moves object')
        arrays = {k:moves[k] for k in ('artifacts','notes','sections') if k in moves}
        if not arrays or not all(isinstance(v, list) for v in arrays.values()):
            parser.error('Expected artifacts, notes, or sections arrays')
        data.update(arrays)
    elif command == 'context':
        if data:
            route += '?' + url.urlencode(data)
    elif command in ('guide','options'):
        route = '/tools/' + url.quote(data.pop('id'), safe='') + '/' + command
        if command == 'options':
            route += '/' + url.quote(data.pop('field'), safe='')
        if data:
            route += '?' + url.urlencode(data)
    elif command == 'action':
        route = '/plugins/' + url.quote(data.pop('plugin'), safe='') + '/' + url.quote(data.pop('action'), safe='')
    elif command == 'tools' and 'id' in data:
        route += '/' + url.quote(data['id'], safe='')
    elif command == 'open-panel':
        route = '/panels/open'
    elif command == 'progress':
        route = '/pending/' + url.quote(data.pop('id'), safe='') + '/progress'
    body = None if creator_get or route.startswith(('/swarm/status?', '/swarm/profiles')) or command in ('skill','tools','context','guide','options') else json.dumps(data, ensure_ascii=False).encode()
    req = http.Request(os.environ['SIETCH_API_URL'].rstrip('/') + route, body,
                       {'Content-Type':'application/json'})
    req.add_unredirected_header('Authorization','Bearer ' + token)
    if os.getenv('SIETCH_SESSION_SLOT'):
        req.add_unredirected_header('X-Sietch-Slot', os.environ['SIETCH_SESSION_SLOT'])
    with http.build_opener(http.ProxyHandler({})).open(req, timeout=660 if route == "/swarm/wait" else 600 if command in ('generate','action') else 60) as response:
        sys.stdout.buffer.write(response.read().replace(token.encode(), b'[redacted]') + b'\n')

token = os.getenv('SIETCH_API_TOKEN')
if not token:
    sys.exit('Missing bridge environment')
try:
    main(token)
except urllib.error.HTTPError as e:
    body = e.read().decode('utf-8', 'replace')
    print(f'HTTP {e.code} {e.reason}\n{body}'.replace(token, '[redacted]'), file=sys.stderr)
    sys.exit(1)
except Exception as exc:
    sys.exit(str(exc).replace(token, '[redacted]'))
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_helper_lookup() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for dir in ["examples", "deps", "other", "deps/nested"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let find = |dir: &str| native_from(&root.join(dir).join("app"));
        assert_eq!(find("deps"), None);

        let parent = root.join(NATIVE);
        fs::write(&parent, "parent").unwrap();
        assert_eq!(native_from(&root.join("app")), Some(parent.clone()));
        for dir in ["examples", "deps"] {
            assert_eq!(find(dir), Some(parent.clone()), "{dir}");
        }
        for dir in ["other", "deps/nested"] {
            assert_eq!(find(dir), None, "{dir}");
        }

        for dir in ["examples", "deps", "other"] {
            let sibling = root.join(dir).join(NATIVE);
            fs::write(&sibling, "sibling").unwrap();
            assert_eq!(find(dir), Some(sibling), "{dir}");
        }
    }
}

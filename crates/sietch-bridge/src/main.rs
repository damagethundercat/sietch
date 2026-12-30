//! Agent CLI for the Sietch loopback bridge. Runs once per agent command, so it must start fast.
mod args;
mod http;
mod output;

use output::Failure;
use std::{
    env,
    io::{self, Read, Write},
    process::ExitCode,
};

struct Env {
    url: String,
    token: String,
    run_id: Option<String>,
    slot: Option<String>,
    space_dir: Option<String>,
}
impl Env {
    fn load() -> Option<Self> {
        let var = |key| env::var(key).ok().filter(|v| !v.is_empty());
        Some(Self {
            url: var("SIETCH_API_URL")?,
            token: var("SIETCH_API_TOKEN")?,
            run_id: var("SIETCH_RUN_ID"),
            slot: var("SIETCH_SESSION_SLOT"),
            space_dir: var("SIETCH_SPACE_DIR"),
        })
    }
}

fn redact(text: &str, token: &str) -> String {
    text.replace(token, "[redacted]")
}

fn execute(args: &[String], env: &Env, stdin: &mut dyn Read) -> Result<String, Failure> {
    let call = args::parse(args, env.run_id.as_deref(), stdin).map_err(Failure::args)?;
    let res = http::send(&http::Request {
        base: &env.url,
        route: &call.route,
        token: &env.token,
        slot: env.slot.as_deref(),
        body: call.body.map(|b| b.to_string().into_bytes()),
        timeout: call.timeout,
    })
    .map_err(|e| Failure::io(&e))?;
    // Redact before the body can reach a file, a preview or an error message.
    let text = redact(&String::from_utf8_lossy(&res.body), &env.token);
    let space = env.space_dir.as_deref();
    if !(200..300).contains(&res.code) {
        return Err(Failure::http(&res, &text, call.raw, space));
    }
    let stub = (!call.raw).then(|| output::offload(&text, space)).flatten();
    Ok(stub.map_or(text, |stub| stub.to_string()))
}

/// Runs one command and returns its exit code.
fn run(
    args: &[String],
    env: Option<&Env>,
    stdin: &mut dyn Read,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    if let Some(help) = args::help(args) {
        writeln!(out, "{help}")?;
        return Ok(0);
    }
    let result = match env {
        Some(env) => execute(args, env, stdin),
        None => Err(Failure::new(
            2,
            "invalid_args",
            "Missing bridge environment: SIETCH_API_URL and SIETCH_API_TOKEN are required".into(),
            Some("Run this command inside an active Sietch session.".into()),
        )),
    };
    match result {
        Ok(text) => {
            writeln!(out, "{text}")?;
            out.flush()?;
            Ok(0)
        }
        Err(failure) => {
            // Argument errors echo user input, and JSON parsing may have unescaped the token.
            let mut text = failure.body.to_string();
            if let Some(env) = env {
                text = redact(&text, &env.token);
            }
            writeln!(err, "{text}")?;
            Ok(failure.exit)
        }
    }
}

fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os().skip(1).map(|a| a.into_string()).collect();
    let Ok(args) = args else {
        let failure = Failure::args("Arguments must be valid Unicode".into());
        let _ = writeln!(io::stderr(), "{}", failure.body);
        return ExitCode::from(failure.exit);
    };
    run(
        &args,
        Env::load().as_ref(),
        &mut io::stdin(),
        &mut io::stdout(),
        &mut io::stderr(),
    )
    .map_or(ExitCode::FAILURE, ExitCode::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::{
        fs,
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };

    const TOKEN: &str = "hidden-token";

    /// Serves one canned response and returns the raw request with the CLI result.
    fn exchange(args: &[&str], slot: Option<&str>, response: &str) -> (String, u8, String, String) {
        exchange_in(args, slot, None, response)
    }
    fn exchange_in(
        args: &[&str],
        slot: Option<&str>,
        space_dir: Option<&str>,
        response: &str,
    ) -> (String, u8, String, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let response = response.to_owned();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    len = n.trim().parse().unwrap();
                }
                head += &line;
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            head + &String::from_utf8(body).unwrap()
        });
        let (exit, out, err) = cli(args, &url, slot, space_dir);
        (server.join().unwrap(), exit, out, err)
    }
    fn cli(
        args: &[&str],
        url: &str,
        slot: Option<&str>,
        space_dir: Option<&str>,
    ) -> (u8, String, String) {
        let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        let env = Env {
            url: url.into(),
            token: TOKEN.into(),
            run_id: Some("run".into()),
            slot: slot.map(Into::into),
            space_dir: space_dir.map(Into::into),
        };
        let (mut out, mut err) = (vec![], vec![]);
        let exit = run(&args, Some(&env), &mut io::empty(), &mut out, &mut err).unwrap();
        (
            exit,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn get_with_slot() {
        let (req, exit, out, err) = exchange(
            &["context", "--all"],
            Some("slot-1"),
            "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}",
        );
        assert_eq!(exit, 0, "{err}");
        assert_eq!((&*out, &*err), ("{\"ok\":true}\n", ""));
        assert!(req.starts_with("GET /context?all=1&runId=run HTTP/1.1\r\nHost: 127.0.0.1:"));
        for header in [
            "Authorization: Bearer hidden-token",
            "Connection: close",
            "X-Sietch-Slot: slot-1",
        ] {
            assert!(req.contains(&format!("\r\n{header}\r\n")), "{req}");
        }
    }

    #[test]
    fn post_chunked_and_redacted() {
        // The token straddles two chunks.
        let (req, exit, out, _) = exchange(
            &["note", "한글·영상"],
            None,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n\"hidden-\r\n6\r\ntoken\"\r\n0\r\n\r\n",
        );
        assert_eq!(exit, 0);
        assert_eq!(out, "\"[redacted]\"\n");
        assert!(req.starts_with("POST /note HTTP/1.1\r\n"));
        assert!(!req.contains("X-Sietch-Slot"));
        let body = req.split_once("\r\n\r\n").unwrap().1;
        assert_eq!(body, r#"{"runId":"run","text":"한글·영상"}"#);
    }

    fn response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }
    /// Parses stderr as exactly one line of JSON.
    fn error(err: &str) -> Value {
        assert_eq!(err.lines().count(), 1, "{err}");
        assert!(!err.contains(TOKEN), "{err}");
        let value: Value = serde_json::from_str(err).unwrap();
        assert!(value["error"]["message"].is_string(), "{err}");
        value
    }

    #[test]
    fn http_errors() {
        for (status, exit, code) in [
            ("400 Bad Request", 1, "request_failed"),
            ("401 Unauthorized", 3, "unauthorized"),
            ("403 Forbidden", 3, "forbidden"),
            ("404 Not Found", 5, "not_found"),
            ("409 Conflict", 4, "conflict"),
            ("302 Found", 1, "request_failed"),
            ("500 Internal Server Error", 1, "request_failed"),
        ] {
            for (body, detail) in [
                ("", ""),
                ("no hidden-token", ": no [redacted]"),
                (r#"{"error":"no hidden-token"}"#, ": no [redacted]"),
                (r#"{"error":"\u0068idden-token"}"#, ": [redacted]"),
                (r#"{"error":{"message":"why"}}"#, ": why"),
            ] {
                let (_, got, out, err) = exchange(&["tools"], None, &response(status, body));
                assert_eq!((got, &*out), (exit, ""));
                let value = error(&err);
                assert_eq!(value["error"]["code"], code);
                assert_eq!(value["error"]["message"], format!("HTTP {status}{detail}"));
            }
        }
    }

    #[test]
    fn guide_required() {
        let mut body = json!({"error":"prompt_guide_required","guideRev":"r2",
            "guide":{"revision":"r2","text":"use hidden-token"}});
        let args = &["generate", "--prompt", "p"];
        let (_, exit, _, err) = exchange(args, None, &response("409 Conflict", &body.to_string()));
        let value = error(&err);
        assert_eq!(
            (exit, &value["error"]["code"]),
            (4, &json!("guide_required"))
        );
        let hint = value["error"]["hint"].as_str().unwrap();
        assert!(hint.contains("--guide-rev r2"), "{hint}");
        assert_eq!(value["guideRev"], "r2");
        assert_eq!(value["guide"]["text"], "use [redacted]");

        // A large guide stays inline so that the agent cannot miss it.
        body["guide"]["text"] = json!("g".repeat(20_000));
        let space = Space::new("guide");
        let large = response("409 Conflict", &body.to_string());
        let (_, exit, _, err) = exchange_in(args, None, Some(space.path()), &large);
        assert_eq!(exit, 4);
        assert_eq!(error(&err)["guide"], body["guide"]);
        assert_eq!(fs::read_dir(&space.0).unwrap().count(), 0);
    }

    #[test]
    fn large_errors() {
        let space = Space::new("error");
        let body = format!("hidden-token{}", "e".repeat(20_000));
        let large = response("500 Internal Server Error", &body);
        let (_, exit, _, err) = exchange_in(&["tools"], None, Some(space.path()), &large);
        let value = error(&err);
        assert_eq!(
            (exit, &value["error"]["code"]),
            (1, &json!("request_failed"))
        );
        assert!(err.len() < 4096);
        let saved = fs::read_to_string(value["details"]["path"].as_str().unwrap()).unwrap();
        assert_eq!(saved, body.replace(TOKEN, "[redacted]"));

        let (_, exit, _, err) = exchange(&["tools", "--raw"], None, &large);
        assert_eq!(exit, 1);
        assert!(error(&err)["error"]["message"].as_str().unwrap().len() > 20_000);
    }

    /// Temporary Space directory, removed on drop.
    struct Space(std::path::PathBuf);
    impl Space {
        fn new(name: &str) -> Self {
            let name = format!("sietch-bridge-space-{}-{name}", std::process::id());
            let dir = env::temp_dir().join(name);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }
    impl Drop for Space {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn large_responses() {
        let space = Space::new("large");
        let body = json!({"token": TOKEN, "text": "한글".repeat(4000)}).to_string();
        let redacted = body.replace(TOKEN, "[redacted]");
        let large = response("200 OK", &body);
        let (_, exit, out, err) = exchange_in(&["tools"], None, Some(space.path()), &large);
        assert_eq!((exit, &*err), (0, ""));
        assert_eq!(out.lines().count(), 1);
        let stub: Value = serde_json::from_str(&out).unwrap();
        let mut keys: Vec<_> = stub.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["bytes", "digest", "hint", "offloaded", "path", "preview"]
        );
        assert_eq!(stub["offloaded"], true);
        assert_eq!(stub["bytes"], redacted.len());
        let preview = stub["preview"].as_str().unwrap();
        assert!(redacted.starts_with(preview) && preview.chars().count() == 600);
        let path = std::path::Path::new(stub["path"].as_str().unwrap());
        assert_eq!(
            path.parent().unwrap(),
            space.0.join("scratch").join("bridge-outputs")
        );
        assert_eq!(path.extension().unwrap(), "json");
        assert_eq!(fs::read_to_string(path).unwrap(), redacted);

        let raw = exchange_in(&["tools", "--raw"], None, Some(space.path()), &large);
        assert_eq!(raw.2, format!("{redacted}\n"));
        // Exactly at the limit stays inline.
        let edge = "a".repeat(12_288);
        let (_, _, out, _) = exchange_in(
            &["tools"],
            None,
            Some(space.path()),
            &response("200 OK", &edge),
        );
        assert_eq!(out, format!("{edge}\n"));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn local_errors() {
        // Freed right away, so nothing listens on it.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("http://127.0.0.1:{port}");
        for (args, url, slot, exit, code) in [
            (&["tools"][..], &*url, None, 6, "transport_error"),
            (&["hidden-token"], &url, None, 2, "invalid_args"),
            (
                &["note", "--text-file", "no/hidden-token"],
                &url,
                None,
                2,
                "invalid_args",
            ),
            (&["tools"], "https://hidden-token", None, 2, "invalid_args"),
            (
                &["tools"],
                &url,
                Some("a\r\nX-Evil: hidden-token"),
                2,
                "invalid_args",
            ),
        ] {
            let (got, out, err) = cli(args, url, slot, None);
            assert_eq!((got, &*out), (exit, ""));
            let value = error(&err);
            assert_eq!(value["error"]["code"], code);
            assert!(err.is_ascii(), "{err}");
        }
    }

    #[test]
    fn exec_round_trip() {
        let (req, exit, out, err) = exchange(
            &["exec", "--code", "return 1;", "--timeout-ms", "1000"],
            Some("slot-1"),
            &response("200 OK", r#"{"result":1}"#),
        );
        assert_eq!((exit, &*out, &*err), (0, "{\"result\":1}\n", ""));
        assert!(req.starts_with("POST /ptc/exec HTTP/1.1\r\n"), "{req}");
        assert!(req.contains("\r\nX-Sietch-Slot: slot-1\r\n"), "{req}");
        let body: Value = serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(
            body,
            json!({"code":"return 1;","timeoutMs":1000,"runId":"run"})
        );
    }

    #[test]
    fn exec_rejects_before_sending() {
        // Exit 2 rather than 6 shows that nothing tried to reach the unusable port.
        let large = "a".repeat(65_537);
        for args in [
            &["exec"][..],
            &["exec", "--code"],
            &["exec", "return 1;"],
            &["exec", "--code", ""],
            &["exec", "--code", " \n\t"],
            &["exec", "--code-file", "-"], // stdin is empty
            &["exec", "--code", "1", "--code-file", "-"],
            &["exec", "--code", &large],
            &["exec", "--code", "1", "--timeout-ms", "999"],
            &["exec", "--code", "1", "--timeout-ms", "300001"],
            &["exec", "--code", "1", "--timeout-ms", "-1000"],
            &["exec", "--code", "1", "--timeout-ms", "1.5e3"],
            &["exec", "--code", "1", "--max-generations", "0"],
            &["exec", "--code", "1", "--max-generations", "33"],
            &["exec", "--code", "1", "--max-generations", "-1"],
            &["exec", "--code", "1", "--max-generations", "many"],
        ] {
            let (exit, out, err) = cli(args, "http://127.0.0.1:1", None, None);
            assert_eq!((exit, &*out), (2, ""), "{err}");
            assert_eq!(error(&err)["error"]["code"], "invalid_args");
            assert!(err.len() < 300, "{err}");
        }
    }

    #[test]
    fn environment_and_help() {
        let run = |args: &[&str]| {
            let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
            let (mut out, mut err) = (vec![], vec![]);
            let exit = run(&args, None, &mut io::empty(), &mut out, &mut err).unwrap();
            (
                exit,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        };
        let (exit, _, err) = run(&["tools"]);
        assert_eq!(
            (exit, &error(&err)["error"]["code"]),
            (2, &json!("invalid_args"))
        );
        for args in [
            &["--help"][..],
            &["swarm", "spawn", "--help"],
            &["generate", "-h"],
        ] {
            let (exit, out, err) = run(args);
            assert_eq!((exit, &*err), (0, ""));
            assert!(out.contains("--prompt-file"), "{out}");
        }
    }

    #[test]
    fn total_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        // Drips header bytes so no single read ever times out.
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            while stream.write_all(b"H").is_ok() {
                thread::sleep(std::time::Duration::from_millis(20));
            }
        });
        let error = http::send(&http::Request {
            base: &url,
            route: "/tools",
            token: TOKEN,
            slot: None,
            body: None,
            timeout: std::time::Duration::from_millis(200),
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}

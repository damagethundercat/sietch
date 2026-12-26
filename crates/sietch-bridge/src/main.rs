//! Agent CLI for the Sietch loopback bridge. Runs once per agent command, so it must start fast.
mod args;
mod http;

use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

struct Env {
    url: String,
    token: String,
    run_id: Option<String>,
    slot: Option<String>,
}
impl Env {
    fn load() -> Option<Self> {
        let var = |key| env::var(key).ok().filter(|v| !v.is_empty());
        Some(Self {
            url: var("SIETCH_API_URL")?,
            token: var("SIETCH_API_TOKEN")?,
            run_id: var("SIETCH_RUN_ID"),
            slot: var("SIETCH_SESSION_SLOT"),
        })
    }
}

fn execute(args: &[String], env: &Env) -> Result<String, String> {
    let call = args::parse(args, env.run_id.as_deref())?;
    let res = http::send(&http::Request {
        base: &env.url,
        route: &call.route,
        token: &env.token,
        slot: env.slot.as_deref(),
        body: call.body.map(|b| b.to_string().into_bytes()),
        timeout: call.timeout,
    })
    .map_err(|e| e.to_string())?;
    let body = String::from_utf8_lossy(&res.body);
    if (200..300).contains(&res.code) {
        Ok(body.into_owned())
    } else {
        Err(format!("HTTP {} {}\n{body}", res.code, res.reason))
    }
}

fn run(
    args: &[String],
    env: Option<&Env>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<bool> {
    let is_help = |a: Option<&String>| a.is_some_and(|a| a == "--help" || a == "-h");
    if is_help(args.first()) || (args.len() == 2 && is_help(args.last())) {
        writeln!(out, "{}", args::USAGE)?;
        return Ok(true);
    }
    let Some(env) = env else {
        writeln!(err, "Missing bridge environment")?;
        return Ok(false);
    };
    let result = execute(args, env);
    let ok = result.is_ok();
    let (Ok(text) | Err(text)) = result;
    let text = text.replace(&env.token, "[redacted]");
    if ok {
        writeln!(out, "{text}")?;
        out.flush()?;
    } else {
        writeln!(err, "{text}")?;
    }
    Ok(ok)
}

fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os().skip(1).map(|a| a.into_string()).collect();
    let Ok(args) = args else {
        let _ = writeln!(io::stderr(), "Arguments must be valid Unicode");
        return ExitCode::FAILURE;
    };
    match run(
        &args,
        Env::load().as_ref(),
        &mut io::stdout(),
        &mut io::stderr(),
    ) {
        Ok(true) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpListener,
        thread,
    };

    const TOKEN: &str = "hidden-token";

    /// Serves one canned response and returns the raw request with the CLI result.
    fn exchange(
        args: &[&str],
        slot: Option<&str>,
        response: &str,
    ) -> (String, bool, String, String) {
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
        let (ok, out, err) = cli(args, &url, slot);
        (server.join().unwrap(), ok, out, err)
    }
    fn cli(args: &[&str], url: &str, slot: Option<&str>) -> (bool, String, String) {
        let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        let env = Env {
            url: url.into(),
            token: TOKEN.into(),
            run_id: Some("run".into()),
            slot: slot.map(Into::into),
        };
        let (mut out, mut err) = (vec![], vec![]);
        let ok = run(&args, Some(&env), &mut out, &mut err).unwrap();
        (
            ok,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn get_with_slot() {
        let (req, ok, out, err) = exchange(
            &["context", "--all"],
            Some("slot-1"),
            "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}",
        );
        assert!(ok, "{err}");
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
        let (req, ok, out, _) = exchange(
            &["note", "한글·영상"],
            None,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n\"hidden-\r\n6\r\ntoken\"\r\n0\r\n\r\n",
        );
        assert!(ok);
        assert_eq!(out, "\"[redacted]\"\n");
        assert!(req.starts_with("POST /note HTTP/1.1\r\n"));
        assert!(!req.contains("X-Sietch-Slot"));
        let body = req.split_once("\r\n\r\n").unwrap().1;
        assert_eq!(body, r#"{"runId":"run","text":"한글·영상"}"#);
    }

    #[test]
    fn http_errors() {
        for (status, extra) in [
            ("409 Conflict", ""),
            ("302 Found", "Location: http://127.0.0.1:1/\r\n"),
            ("500 Internal Server Error", ""),
        ] {
            let (_, ok, out, err) = exchange(
                &["tools"],
                None,
                &format!("HTTP/1.1 {status}\r\n{extra}Content-Length: 12\r\n\r\nhidden-token"),
            );
            assert!(!ok);
            assert_eq!(out, "");
            assert_eq!(err, format!("HTTP {status}\n[redacted]\n"));
        }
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
        for (args, url, slot) in [
            (&["tools"][..], &*url, None),
            (&["hidden-token"], &url, None),
            (&["tools"], "https://hidden-token", None),
            (&["tools"], &url, Some("a\r\nX-Evil: hidden-token")),
        ] {
            let (ok, out, err) = cli(args, url, slot);
            assert!(!ok && out.is_empty() && !err.trim().is_empty());
            assert!(!err.contains(TOKEN), "{err}");
        }
    }

    #[test]
    fn environment_and_help() {
        let (mut out, mut err) = (vec![], vec![]);
        assert!(!run(&["tools".into()], None, &mut out, &mut err).unwrap());
        assert_eq!(err, b"Missing bridge environment\n");
        assert!(run(&["--help".into()], None, &mut out, &mut err).unwrap());
        assert!(String::from_utf8(out).unwrap().contains("swarm stop"));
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

//! Offline HTML or a read-only loopback projection. There is no file server,
//! browser command execution, project mutation API or external asset request.
use crate::model::Report;
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

const TEMPLATE: &str = include_str!("workbench.html");

pub fn render(reports: &[(&str, &Report)]) -> Result<String> {
    with_challenges(reports, &[], None, ())
}

pub fn with_challenges(
    reports: &[(&str, &Report)],
    challenges: &[crate::model::Challenge],
    replay_experiment: Option<&str>,
    design: impl serde::Serialize,
) -> Result<String> {
    let reports = reports
        .iter()
        .map(|(label, report)| json!({"label":label,"report":report}))
        .collect::<Vec<_>>();
    let data = json!({
        "reports": reports,
        "challenges": challenges,
        "replay_experiment": replay_experiment,
        "design": design,
    });
    embed(&data)
}

pub(crate) fn project_map(map: &impl serde::Serialize) -> Result<String> {
    embed(&json!({"project_map":map}))
}

fn embed(data: &serde_json::Value) -> Result<String> {
    // HTML parses raw script data before the JSON decoder runs.
    let payload = serde_json::to_string(&data)?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    ensure!(
        TEMPLATE.matches("__WEAVE_DATA__").count() == 1,
        "invalid Workbench template"
    );
    Ok(TEMPLATE.replacen("__WEAVE_DATA__", &payload, 1))
}

fn authorized(stream: &TcpStream, host: &str, path: &str) -> io::Result<bool> {
    let mut r = BufReader::new(stream.take(8192));
    let mut line = String::new();
    r.read_line(&mut line)?;
    // Drain the bounded headers even on rejection. Closing with unread input
    // can reset the connection on Windows before the browser sees a 404.
    let mut valid = line == format!("GET {path} HTTP/1.1\r\n");
    let mut seen_host = false;
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Ok(false);
        }
        if line == "\r\n" {
            return Ok(valid && seen_host);
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("Host")
        {
            valid &= !seen_host && value.trim() == host;
            seen_host = true;
        }
    }
}

fn send(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: frame-ancestors 'none'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body.as_bytes())
}

pub fn serve(port: u16, once: bool, mut html: impl FnMut() -> Result<String>) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .or_else(|e| {
            if e.kind() == io::ErrorKind::AddrInUse {
                TcpListener::bind(("127.0.0.1", 0))
            } else {
                Err(e)
            }
        })
        .context("cannot bind the local Workbench")?;
    let mut entropy = [0u8; 16];
    getrandom::fill(&mut entropy)
        .map_err(|_| anyhow::anyhow!("could not generate private view URL"))?;
    let path = format!("/w/{:032x}", u128::from_ne_bytes(entropy));
    let host = listener.local_addr()?.to_string();
    println!("http://{host}{path}");
    io::stdout().flush()?;
    for stream in listener.incoming() {
        let mut stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(4)))?;
        if !authorized(&stream, &host, &path).unwrap_or(false) {
            let _ = send(&mut stream, "404 Not Found", "");
            continue;
        }
        match html() {
            Ok(page) => {
                if send(&mut stream, "200 OK", &page).is_ok() && once {
                    return Ok(());
                }
            }
            Err(_) => {
                let _ = send(
                    &mut stream,
                    "503 Service Unavailable",
                    "Current evidence unavailable. Retry the query.",
                );
            }
        }
    }
    Ok(())
}

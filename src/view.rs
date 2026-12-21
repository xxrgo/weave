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

const TEMPLATE: &str = include_str!(concat!(env!("OUT_DIR"), "/workbench.html"));
const PROJECT: &str = include_str!(concat!(env!("OUT_DIR"), "/project.html"));

pub fn render(reports: &[(&str, &Report)]) -> Result<String> {
    with_challenges(reports, &[], None, ())
}

/// Optional display context, kept out of the versioned evidence report.
#[derive(serde::Serialize)]
pub(crate) struct Excerpt {
    pub path: String,
    pub digest: String,
    pub snapshot: String,
    pub language: &'static str,
    pub start: u32,
    pub lines: Vec<String>,
}

pub(crate) fn current(report: &Report, excerpts: &[Excerpt]) -> Result<String> {
    let reports = [("Current checkout", report)];
    if excerpts.is_empty() {
        return render(&reports);
    }
    bundle(&reports, &[], None, (), excerpts)
}

pub fn with_challenges(
    reports: &[(&str, &Report)],
    challenges: &[crate::model::Challenge],
    replay_experiment: Option<&str>,
    design: impl serde::Serialize,
) -> Result<String> {
    bundle(reports, challenges, replay_experiment, design, &[])
}

fn bundle(
    reports: &[(&str, &Report)],
    challenges: &[crate::model::Challenge],
    replay_experiment: Option<&str>,
    design: impl serde::Serialize,
    excerpts: &[Excerpt],
) -> Result<String> {
    let reports = reports
        .iter()
        .map(|(label, report)| json!({"label":label,"report":report}))
        .collect::<Vec<_>>();
    let mut data = json!({
        "reports": reports,
        "challenges": challenges,
        "replay_experiment": replay_experiment,
        "design": design,
    });
    if !excerpts.is_empty() {
        data["excerpts"] = serde_json::to_value(excerpts)?;
    }
    embed(TEMPLATE, &data)
}

pub(crate) fn project_map(map: &impl serde::Serialize) -> Result<String> {
    #[derive(serde::Serialize)]
    struct Data<'a, T> {
        project_map: &'a T,
    }
    embed(PROJECT, &Data { project_map: map })
}

// The HTML parser sees raw script data before JSON decoding. Escape each
// string as it is serialized, including keys. A large map never needs an
// intermediate tree of JSON values or successive copies of its payload.
struct ScriptData;
impl serde_json::ser::Formatter for ScriptData {
    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        out: &mut W,
        text: &str,
    ) -> io::Result<()> {
        let mut start = 0;
        for (at, ch) in text.match_indices(['&', '<', '>', '\u{2028}', '\u{2029}']) {
            out.write_all(&text.as_bytes()[start..at])?;
            let escaped = match ch {
                "&" => b"\\u0026",
                "<" => b"\\u003c",
                ">" => b"\\u003e",
                "\u{2028}" => b"\\u2028",
                _ => b"\\u2029",
            };
            out.write_all(escaped)?;
            start = at + ch.len();
        }
        out.write_all(&text.as_bytes()[start..])
    }
}

fn embed(template: &str, data: &impl serde::Serialize) -> Result<String> {
    let (head, tail) = template
        .split_once("__WEAVE_DATA__")
        .context("invalid Workbench template")?;
    ensure!(
        !tail.contains("__WEAVE_DATA__"),
        "ambiguous Workbench template"
    );
    let mut page = Vec::with_capacity(template.len());
    page.extend_from_slice(head.as_bytes());
    data.serialize(&mut serde_json::Serializer::with_formatter(
        &mut page, ScriptData,
    ))?;
    page.extend_from_slice(tail.as_bytes());
    Ok(String::from_utf8(page)?)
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

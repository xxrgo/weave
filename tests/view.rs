//! Exercise the same serialized evidence through files and real loopback HTTP.
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Command, Stdio},
    time::Duration,
};
use tempfile::tempdir;

#[test]
fn offline_html_embeds_the_cli_answer_without_executable_data() {
    let temp = tempdir().unwrap();
    fs::write(temp.path().join("x.py"),"def stamp(x):return x\ndef publish(x):\n    if x != '</script><script>alert(9)</script>':\n        return stamp(x)\ndef render(x): return stamp(x)\n").unwrap();
    let run = |format| {
        Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(temp.path())
            .args(["ask", "improve publish", "--stateless", format])
            .output()
            .unwrap()
    };
    let json: Value = serde_json::from_slice(&run("--json").stdout).unwrap();
    let output = run("--html");
    assert!(output.status.success());
    let html = String::from_utf8(output.stdout).unwrap();
    let (_, raw) = html
        .split_once(r#"<script id="weave-data" type="application/json">"#)
        .unwrap();
    let (data, _) = raw.split_once("</script>").unwrap();
    assert!(!data.contains('<'));
    assert!(!html.contains("<script>alert(9)"));
    let payload: Value = serde_json::from_str(data).unwrap();
    assert_eq!(payload["reports"][0]["report"], json);
    assert!(!temp.path().join(".weave").exists());
}

struct TestServer(std::process::Child);

#[test]
fn even_explicit_report_prose_cannot_close_the_embedded_data_element() {
    let temp = tempdir().unwrap();
    fs::write(temp.path().join("map.wisp"), "use stored key").unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(temp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    run(&["setup"]);
    let attack = "</script><script>window.unsafeData=true</script>";
    run(&[
        "remember",
        "save state",
        "--at",
        "map.wisp",
        "--blocker",
        attack,
        "--check",
        "compare old data",
    ]);
    let page = String::from_utf8(run(&["ask", "save state", "--html"])).unwrap();
    assert!(!page.contains(attack));
    let raw = page
        .split_once(r#"<script id="weave-data" type="application/json">"#)
        .unwrap()
        .1;
    let data: Value = serde_json::from_str(raw.split_once("</script>").unwrap().0).unwrap();
    assert!(
        data["reports"][0]["report"]["findings"][0]["objection"]
            .as_str()
            .unwrap()
            .contains(attack)
    );
}
impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn live_view_reads_at_request_time_even_on_first_open() {
    let d = tempdir().unwrap();
    let file = d.path().join("entry.py");
    fs::write(&file, "def deliver(): return 1").unwrap();
    let mut server = TestServer(
        Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(d.path())
            .args(["ask", "Where is deliver?", "--serve", "--stateless"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut url = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    let (address, key) = url
        .trim()
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let path = format!("/{key}");
    fs::write(&file, "def replaced(): return 2").unwrap();
    assert!(request(address, &path, address).contains("\"status\":\"no_match\""));
    fs::write(&file, "def deliver(): return 3").unwrap();
    assert!(request(address, &path, address).contains("\"status\":\"found\""));
    assert!(!d.path().join(".weave").exists());
}

fn request(address: &str, path: &str, host: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(6)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut data = String::new();
    stream.read_to_string(&mut data).unwrap();
    data
}

#[test]
fn loopback_view_preserves_busy_port_and_requires_the_printed_url() {
    let d = tempdir().unwrap();
    fs::write(d.path().join("path.weft"), "example SAVE_CONFLICT\n").unwrap();
    let busy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = busy.local_addr().unwrap().port();
    let server = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(d.path())
        .args([
            "ask",
            "Find SAVE_CONFLICT",
            "--serve",
            "--once",
            "--port",
            &port.to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = TestServer(server);
    let process = &mut server.0;
    let mut url = String::new();
    BufReader::new(process.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    let (address, key) = url
        .trim()
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    assert!(address.starts_with("127.0.0.1:"));
    assert_ne!(address, busy.local_addr().unwrap().to_string());
    let path = format!("/{key}");
    assert!(request(address, "/", address).starts_with("HTTP/1.1 404"));
    assert!(request(address, &path, "example.org").starts_with("HTTP/1.1 404"));
    let response = request(address, &path, address);
    assert!(process.wait().unwrap().success());
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains("Cache-Control: no-store"));
    assert!(response.contains("path.weft"));
    assert!(busy.local_addr().is_ok());
}

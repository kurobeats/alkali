use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use alkali_audiofile::{write_wav, LoopChunk, Wav};
use alkali_core::{LoopMeta, TrackType};
use serde_json::{json, Value};

struct McpSession {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl McpSession {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_alkali"))
            .arg("mcp")
            .env("HOME", temp_path("home"))
            .env("CLAP_PATH", temp_path("clap"))
            .env("ALKALI_CLAP_IGNORE_SYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn alkali mcp");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        Self { child, stdin: Some(stdin), stdout }
    }

    fn send_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin still open");
        writeln!(stdin, "{line}").expect("write request");
        stdin.flush().expect("flush request");
    }

    fn send(&mut self, request: &Value) {
        self.send_line(&request.to_string());
    }

    fn recv(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read response");
        assert!(n > 0, "mcp server closed stdout before responding");
        serde_json::from_str(line.trim()).expect("response is a JSON line")
    }

    fn close(mut self) {
        self.stdin.take();
        let mut rest = String::new();
        self.stdout.read_to_string(&mut rest).expect("read remaining stdout");
        assert!(rest.trim().is_empty(), "unexpected extra output: {rest}");
        let status = self.child.wait().expect("wait for mcp server");
        assert!(status.success(), "mcp server exited with {status}");
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        self.stdin.take();
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn temp_path(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "alkali-mcp-test-{}-{}-{name}",
        std::process::id(),
        n
    ))
}

fn call_tool(session: &mut McpSession, id: u64, name: &str, arguments: Value) -> String {
    session.send(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": arguments}
    }));
    let resp = session.recv();
    assert_eq!(resp["id"], id);
    assert_eq!(resp["result"]["content"][0]["type"], "text");
    resp["result"]["content"][0]["text"]
        .as_str()
        .expect("tool result text")
        .to_string()
}

#[test]
fn initialize_reports_protocol_capabilities_and_server_info() {
    let mut session = McpSession::spawn();
    session.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    let resp = session.recv();

    assert_eq!(resp["jsonrpc"], "2.0");
    assert_eq!(resp["id"], 1);
    assert_eq!(resp["result"]["protocolVersion"], "2024-11-05");
    assert!(resp["result"]["capabilities"]["tools"].is_object());
    assert_eq!(resp["result"]["serverInfo"]["name"], "alkali");
    assert_eq!(resp["result"]["serverInfo"]["version"], "0.1.0");
    session.close();
}

#[test]
fn tools_list_exposes_tools_and_schemas() {
    let mut session = McpSession::spawn();
    session.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let resp = session.recv();

    let tools = resp["result"]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["info", "beatmap", "scan_plugins", "import_legacy"]);
    for tool in tools {
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
        assert_eq!(tool["inputSchema"]["type"], "object");
    }
    for tool in tools.iter().filter(|t| t["name"] != "scan_plugins") {
        assert_eq!(tool["inputSchema"]["required"], json!(["path"]));
        assert_eq!(tool["inputSchema"]["properties"]["path"]["type"], "string");
    }
    let scan = tools.iter().find(|t| t["name"] == "scan_plugins").unwrap();
    assert!(scan["inputSchema"]["properties"].is_object());
    session.close();
}

#[test]
fn ping_returns_empty_object() {
    let mut session = McpSession::spawn();
    session.send(&json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}));
    let resp = session.recv();

    assert_eq!(resp["id"], 3);
    assert_eq!(resp["result"], json!({}));
    session.close();
}

#[test]
fn info_reports_wav_metadata_and_read_errors() {
    let tagged_path = temp_path("tagged.wav");
    let wav = Wav {
        sample_rate: 44_100,
        channels: 2,
        samples: vec![0.0; 44_100 * 2],
        loop_meta: Some(LoopChunk::new(LoopMeta {
            track_type: TrackType::Loop,
            root_note: Some(45),
            beats: 8.0,
            meter_num: 4,
            meter_den: 4,
            tempo: 120.0,
        })),
    };
    std::fs::write(&tagged_path, write_wav(&wav)).unwrap();

    let invalid_path = temp_path("invalid.wav");
    std::fs::write(&invalid_path, b"not a wav file").unwrap();
    let missing_path = temp_path("missing.wav");
    let _ = std::fs::remove_file(&missing_path);

    let mut session = McpSession::spawn();
    let text = call_tool(
        &mut session,
        10,
        "info",
        json!({"path": tagged_path.to_str().unwrap()}),
    );
    assert!(text.contains("44100 Hz"), "{text}");
    assert!(text.contains("2 ch"), "{text}");
    assert!(text.contains("1.00s"), "{text}");
    assert!(text.contains("loop metadata: Some("), "{text}");
    assert!(text.contains("Loop 8 beats 120.0 BPM"), "{text}");

    let missing_text = call_tool(
        &mut session,
        11,
        "info",
        json!({"path": missing_path.to_str().unwrap()}),
    );
    assert_eq!(
        missing_text,
        format!("could not read WAV: {}", missing_path.display())
    );

    let invalid_text = call_tool(
        &mut session,
        12,
        "info",
        json!({"path": invalid_path.to_str().unwrap()}),
    );
    assert_eq!(
        invalid_text,
        format!("could not read WAV: {}", invalid_path.display())
    );
    session.close();
    let _ = std::fs::remove_file(&tagged_path);
    let _ = std::fs::remove_file(&invalid_path);
}

fn write_click_wav(path: &PathBuf, seconds: usize) {
    let sample_rate = 44_100u32;
    let step = sample_rate as usize / 2;
    let mut samples = Vec::with_capacity(sample_rate as usize * seconds * 2);
    for i in 0..sample_rate as usize * seconds {
        let since = (i % step) as f32 / sample_rate as f32;
        let v = if since < 0.05 {
            (since * 600.0).sin() * (1.0 - since / 0.05)
        } else {
            0.0
        };
        samples.push(v);
        samples.push(v);
    }
    let wav = Wav { sample_rate, channels: 2, samples, loop_meta: None };
    std::fs::write(path, write_wav(&wav)).unwrap();
}

#[test]
fn beatmap_detects_click_track_and_reports_silence() {
    let click_path = temp_path("click.wav");
    write_click_wav(&click_path, 12);
    let silence_path = temp_path("silence.wav");
    let silence = Wav {
        sample_rate: 44_100,
        channels: 2,
        samples: vec![0.0; 44_100 * 2 * 2],
        loop_meta: None,
    };
    std::fs::write(&silence_path, write_wav(&silence)).unwrap();

    let mut session = McpSession::spawn();
    let text = call_tool(
        &mut session,
        20,
        "beatmap",
        json!({"path": click_path.to_str().unwrap()}),
    );
    let first = text.split_whitespace().next().expect("bpm value");
    let bpm: f64 = first.parse().expect("numeric BPM");
    assert!((bpm - 120.0).abs() < 2.0, "{text}");
    assert!(text.contains("BPM"), "{text}");

    let silence_text = call_tool(
        &mut session,
        21,
        "beatmap",
        json!({"path": silence_path.to_str().unwrap()}),
    );
    assert_eq!(silence_text, "no tempo found");
    session.close();
    let _ = std::fs::remove_file(&click_path);
    let _ = std::fs::remove_file(&silence_path);
}

#[test]
fn scan_plugins_returns_no_plugins_in_isolated_environment() {
    let mut session = McpSession::spawn();
    let text = call_tool(&mut session, 30, "scan_plugins", json!({}));
    assert_eq!(text, "no CLAP plug-ins found");
    session.close();
}

#[test]
fn import_legacy_returns_fixture_media_and_missing_file_error() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/hybrid/Hybrid.acd");
    let missing_path = temp_path("missing.acd");
    let _ = std::fs::remove_file(&missing_path);

    let mut session = McpSession::spawn();
    let text = call_tool(
        &mut session,
        40,
        "import_legacy",
        json!({"path": fixture.to_str().unwrap()}),
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with("DESIGNER DANCE TOOLS hPROMO 01.WAV")),
        "{text}"
    );
    assert!(
        lines.iter().any(|l| l.ends_with("Hybrid Drums.mid")),
        "{text}"
    );
    assert!(lines.iter().any(|l| l.to_lowercase().ends_with(".wav")), "{text}");
    assert!(lines.iter().any(|l| l.to_lowercase().ends_with(".mid")), "{text}");

    let missing_text = call_tool(
        &mut session,
        41,
        "import_legacy",
        json!({"path": missing_path.to_str().unwrap()}),
    );
    assert!(
        missing_text.starts_with(&format!("could not read {}:", missing_path.display())),
        "{missing_text}"
    );
    session.close();
}

#[test]
fn unknown_tool_invalid_json_and_notifications_are_handled() {
    let mut session = McpSession::spawn();
    let text = call_tool(&mut session, 50, "bogus", json!({}));
    assert_eq!(text, "unknown tool: bogus");

    session.send_line("{ this is not json");
    session.send_line("");
    session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    session.send(&json!({"jsonrpc": "2.0", "method": "ping"}));
    session.send(&json!({"jsonrpc": "2.0", "id": 51, "method": "ping"}));
    let resp = session.recv();
    assert_eq!(resp["id"], 51);
    assert_eq!(resp["result"], json!({}));
    session.close();
}

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use alkali_audiofile::{read_wav, write_wav, LoopChunk, Wav};
use alkali_core::{LoopMeta, TrackType};
use serde_json::{json, Value};

struct McpSession {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl McpSession {
    fn spawn() -> Self {
        Self::spawn_with_clap(None)
    }

    fn spawn_with_clap(clap_dir: Option<&std::path::Path>) -> Self {
        let home = temp_path("home");
        let clap = clap_dir
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| temp_path("clap"));
        let mut child = Command::new(env!("CARGO_BIN_EXE_alkali"))
            .arg("mcp")
            .env("HOME", home)
            .env("CLAP_PATH", clap)
            .env("ALKALI_CLAP_IGNORE_SYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn alkali mcp");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        Self {
            child,
            stdin: Some(stdin),
            stdout,
        }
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
        self.stdout
            .read_to_string(&mut rest)
            .expect("read remaining stdout");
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

fn call_tool_full(session: &mut McpSession, id: u64, name: &str, arguments: Value) -> Value {
    session.send(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": arguments}
    }));
    let resp = session.recv();
    assert_eq!(resp["id"], id);
    assert!(
        resp.get("error").is_none(),
        "unexpected protocol error: {resp}"
    );
    resp["result"].clone()
}

fn call_tool(session: &mut McpSession, id: u64, name: &str, arguments: Value) -> String {
    let result = call_tool_full(session, id, name, arguments);
    assert_eq!(result["content"][0]["type"], "text");
    result["content"][0]["text"]
        .as_str()
        .expect("tool result text")
        .to_string()
}

fn assert_single_jsonrpc_response(resp: &Value, ctx: &str) {
    let obj = resp
        .as_object()
        .unwrap_or_else(|| panic!("{ctx}: response is not an object: {resp}"));
    assert_eq!(
        obj.get("jsonrpc").and_then(Value::as_str),
        Some("2.0"),
        "{ctx}: {resp}"
    );
    assert!(obj.contains_key("id"), "{ctx}: missing id: {resp}");
    let has_result = obj.contains_key("result");
    let has_error = obj.contains_key("error");
    assert!(
        has_result ^ has_error,
        "{ctx}: response must have exactly one of result/error: {resp}"
    );
    if let Some(err) = obj.get("error") {
        let err = err
            .as_object()
            .unwrap_or_else(|| panic!("{ctx}: error is not an object: {resp}"));
        assert!(
            err.get("code").and_then(Value::as_i64).is_some(),
            "{ctx}: error code not integer: {resp}"
        );
        assert!(
            err.get("message").and_then(Value::as_str).is_some(),
            "{ctx}: error message not string: {resp}"
        );
    }
}

fn assert_jsonrpc_response_shape(resp: &Value, ctx: &str) {
    if let Some(items) = resp.as_array() {
        assert!(!items.is_empty(), "{ctx}: empty batch response");
        for item in items {
            assert_single_jsonrpc_response(item, ctx);
        }
    } else {
        assert_single_jsonrpc_response(resp, ctx);
    }
}

fn recv_until_id(session: &mut McpSession, sentinel: u64) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let resp = session.recv();
        assert_jsonrpc_response_shape(&resp, "synchronized response");
        let is_sentinel = resp
            .as_object()
            .is_some_and(|obj| obj.get("id").and_then(Value::as_u64) == Some(sentinel));
        if is_sentinel {
            assert_eq!(
                resp["result"],
                json!({}),
                "sentinel ping must return empty result"
            );
            return seen;
        }
        seen.push(resp);
        assert!(
            seen.len() <= 8,
            "server emitted too many responses before sentinel: {seen:?}"
        );
    }
}

fn probe_line(session: &mut McpSession, sentinel: &mut u64, line: &str) -> Vec<Value> {
    session.send_line(line);
    *sentinel += 1;
    session.send(&json!({"jsonrpc": "2.0", "id": *sentinel, "method": "ping"}));
    let responses = recv_until_id(session, *sentinel);
    assert!(
        responses.len() <= 1,
        "single input line produced multiple responses: {responses:?}"
    );
    responses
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
    assert_eq!(
        resp["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(resp["result"]["instructions"]
        .as_str()
        .is_some_and(|s| s.contains("Alkali")));

    // Protocol version negotiation echoes a supported requested version.
    session.send(&json!({
        "jsonrpc": "2.0", "id": 101, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18"}
    }));
    let resp = session.recv();
    assert_eq!(resp["result"]["protocolVersion"], "2025-06-18");
    session.close();
}

#[test]
fn tools_list_exposes_complete_tool_schemas() {
    let mut session = McpSession::spawn();
    session.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let resp = session.recv();

    let tools = resp["result"]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        vec![
            "info",
            "beatmap",
            "convert",
            "demo",
            "render_legacy",
            "scan_plugins",
            "scan_plugin",
            "import_legacy",
            "list_midi_ports"
        ]
    );
    for tool in tools {
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    }
    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
    for name in [
        "info",
        "beatmap",
        "scan_plugin",
        "import_legacy",
        "render_legacy",
    ] {
        assert_eq!(
            tool(name)["inputSchema"]["required"],
            json!(["path"]),
            "{name}"
        );
        assert_eq!(
            tool(name)["inputSchema"]["properties"]["path"]["type"],
            "string"
        );
    }
    assert_eq!(
        tool("convert")["inputSchema"]["required"],
        json!(["input", "output"])
    );
    assert_eq!(
        tool("convert")["inputSchema"]["properties"]["bitrate_kbps"]["maximum"],
        320
    );
    assert!(tool("demo")["inputSchema"].get("required").is_none());
    assert_eq!(
        tool("demo")["inputSchema"]["properties"]["bpm"]["default"],
        120
    );
    assert_eq!(tool("scan_plugins")["inputSchema"]["properties"], json!({}));
    assert_eq!(
        tool("list_midi_ports")["inputSchema"]["properties"],
        json!({})
    );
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

    let missing = call_tool_full(
        &mut session,
        11,
        "info",
        json!({"path": missing_path.to_str().unwrap()}),
    );
    assert_eq!(missing["isError"], true);
    assert_eq!(
        missing["content"][0]["text"].as_str().unwrap(),
        format!("could not read WAV: {}", missing_path.display())
    );
    let tagged_result = call_tool_full(
        &mut session,
        13,
        "info",
        json!({"path": tagged_path.to_str().unwrap()}),
    );
    assert_eq!(tagged_result["structuredContent"]["sample_rate"], 44_100);
    assert_eq!(tagged_result["structuredContent"]["channels"], 2);
    assert_eq!(
        tagged_result["structuredContent"]["loop_metadata"]["root_note"],
        45
    );
    assert_eq!(
        tagged_result["structuredContent"]["loop_metadata"]["tempo"],
        120.0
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
    let wav = Wav {
        sample_rate,
        channels: 2,
        samples,
        loop_meta: None,
    };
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
    let click_result = call_tool_full(
        &mut session,
        22,
        "beatmap",
        json!({"path": click_path.to_str().unwrap()}),
    );
    assert!((click_result["structuredContent"]["bpm"].as_f64().unwrap() - 120.0).abs() < 2.0);
    assert!(
        click_result["structuredContent"]["beats"]
            .as_array()
            .unwrap()
            .len()
            > 4
    );

    let silence_result = call_tool_full(
        &mut session,
        21,
        "beatmap",
        json!({"path": silence_path.to_str().unwrap()}),
    );
    assert_eq!(silence_result["isError"], true);
    assert_eq!(silence_result["content"][0]["text"], "no tempo found");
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
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hybrid/Hybrid.acd");
    let missing_path = temp_path("missing.acd");
    let _ = std::fs::remove_file(&missing_path);

    let mut session = McpSession::spawn();
    let result = call_tool_full(
        &mut session,
        40,
        "import_legacy",
        json!({"path": fixture.to_str().unwrap()}),
    );
    let text = result["content"][0]["text"].as_str().unwrap();
    let structured = &result["structuredContent"];
    assert_eq!(structured["tempo_bpm"], 122.0);
    assert_eq!(structured["time_sig_num"], 4);
    assert_eq!(structured["time_sig_den"], 4);
    assert_eq!(structured["tracks"].as_array().unwrap().len(), 8);
    assert_eq!(
        structured["tracks"][0]["media_path"],
        "DESIGNER DANCE TOOLS hPROMO 01.WAV"
    );
    assert_eq!(
        structured["tracks"][0]["events"].as_array().unwrap().len(),
        29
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
    assert!(
        lines.iter().any(|l| l.to_lowercase().ends_with(".wav")),
        "{text}"
    );
    assert!(
        lines.iter().any(|l| l.to_lowercase().ends_with(".mid")),
        "{text}"
    );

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
fn protocol_errors_and_notifications_are_handled() {
    let mut session = McpSession::spawn();

    // Unknown tool -> JSON-RPC invalid params error (-32602).
    session.send(&json!({
        "jsonrpc": "2.0", "id": 50, "method": "tools/call",
        "params": {"name": "bogus", "arguments": {}}
    }));
    let resp = session.recv();
    assert_eq!(resp["id"], 50);
    assert_eq!(resp["error"]["code"], -32602);
    assert!(resp["error"]["message"]
        .as_str()
        .unwrap()
        .contains("unknown tool: bogus"));

    // Parse error -> id null error (-32700).
    session.send_line("{ this is not json");
    let resp = session.recv();
    assert!(resp["id"].is_null());
    assert_eq!(resp["error"]["code"], -32700);

    // Empty line ignored; notifications produce no response.
    session.send_line("");
    session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    session.send(&json!({"jsonrpc": "2.0", "method": "ping"}));
    session.send(&json!({"jsonrpc": "2.0", "method": "unknown/notification"}));

    // Valid request after notifications gets its own response directly.
    session.send(&json!({"jsonrpc": "2.0", "id": 51, "method": "ping"}));
    let resp = session.recv();
    assert_eq!(resp["id"], 51);
    assert_eq!(resp["result"], json!({}));

    // Unknown method with id -> -32601.
    session.send(&json!({"jsonrpc": "2.0", "id": 52, "method": "nope/method"}));
    let resp = session.recv();
    assert_eq!(resp["id"], 52);
    assert_eq!(resp["error"]["code"], -32601);

    // Invalid JSON-RPC version -> -32600.
    session.send(&json!({"jsonrpc": "1.0", "id": 53, "method": "ping"}));
    let resp = session.recv();
    assert_eq!(resp["id"], 53);
    assert_eq!(resp["error"]["code"], -32600);

    // Missing tool name / missing required arg -> -32602.
    session.send(&json!({"jsonrpc": "2.0", "id": 54, "method": "tools/call", "params": {}}));
    let resp = session.recv();
    assert_eq!(resp["error"]["code"], -32602);
    session.send(&json!({
        "jsonrpc": "2.0", "id": 55, "method": "tools/call",
        "params": {"name": "info", "arguments": {}}
    }));
    let resp = session.recv();
    assert_eq!(resp["error"]["code"], -32602);

    // Batch requests produce an array response with notifications omitted.
    session.send(&json!([
        {"jsonrpc": "2.0", "id": 56, "method": "ping"},
        {"jsonrpc": "2.0", "method": "ping"},
        {"jsonrpc": "2.0", "id": 57, "method": "tools/list"}
    ]));
    let resp = session.recv();
    let batch = resp.as_array().expect("batch response");
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0]["id"], 56);
    assert_eq!(batch[1]["id"], 57);
    assert!(batch[1]["result"]["tools"].is_array());
    session.close();
}

fn write_sine_wav(path: &PathBuf, frames: usize) {
    let samples: Vec<f32> = (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.4;
            [v, v]
        })
        .collect();
    let wav = Wav {
        sample_rate: 44_100,
        channels: 2,
        samples,
        loop_meta: None,
    };
    std::fs::write(path, write_wav(&wav)).unwrap();
}

#[test]
fn convert_produces_supported_formats_and_reports_errors() {
    let input = temp_path("convert-in.wav");
    write_sine_wav(&input, 4_410);
    let mut session = McpSession::spawn();

    let formats = [
        ("out.flac", "flac", b"fLaC".as_slice()),
        ("out.mp3", "mp3", &[0xFF][..]),
        ("out.opus", "opus", b"OggS".as_slice()),
        ("out.aiff", "aiff", b"FORM".as_slice()),
        ("out.bwf", "bwf", b"RIFF".as_slice()),
        ("out.rf64", "rf64", b"RF64".as_slice()),
        ("out.wav", "wav", b"RIFF".as_slice()),
    ];
    for (i, (name, format, magic)) in formats.into_iter().enumerate() {
        let output = temp_path(name);
        let result = call_tool_full(
            &mut session,
            60 + i as u64,
            "convert",
            json!({"input": input.to_str().unwrap(), "output": output.to_str().unwrap()}),
        );
        assert!(result.get("isError").is_none(), "{name}: {result}");
        assert_eq!(result["structuredContent"]["format"], format);
        assert!(result["structuredContent"]["bytes"].as_u64().unwrap() > 0);
        let bytes = std::fs::read(&output).unwrap();
        assert!(
            bytes.starts_with(magic),
            "{name}: bad magic {:02x?}",
            &bytes[..bytes.len().min(4)]
        );
        if name == "out.bwf" {
            assert!(bytes.windows(4).any(|w| w == b"bext"));
        }
        if name == "out.wav" {
            let decoded = read_wav(&bytes).expect("valid converted wav");
            assert_eq!(decoded.sample_rate, 44_100);
            assert_eq!(decoded.channels, 2);
            assert!(decoded.samples.iter().all(|s| s.is_finite()));
        }
        let _ = std::fs::remove_file(output);
    }

    let missing = call_tool_full(
        &mut session,
        70,
        "convert",
        json!({"input": temp_path("missing.wav").to_str().unwrap(), "output": temp_path("x.flac").to_str().unwrap()}),
    );
    assert_eq!(missing["isError"], true);
    assert!(missing["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("could not read"));

    let unsupported = call_tool_full(
        &mut session,
        71,
        "convert",
        json!({"input": input.to_str().unwrap(), "output": temp_path("out.unknown").to_str().unwrap()}),
    );
    assert_eq!(unsupported["isError"], true);
    assert!(unsupported["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("unsupported output format"));

    session.send(&json!({
        "jsonrpc": "2.0", "id": 72, "method": "tools/call",
        "params": {"name": "convert", "arguments": {"input": input.to_str().unwrap()}}
    }));
    let missing_arg = session.recv();
    assert_eq!(missing_arg["error"]["code"], -32602);

    let _ = std::fs::remove_file(input);
    session.close();
}

#[test]
fn demo_renders_wav_and_validates_arguments() {
    let output = temp_path("demo-mcp.wav");
    let mut session = McpSession::spawn();
    let result = call_tool_full(
        &mut session,
        80,
        "demo",
        json!({"out": output.to_str().unwrap(), "bpm": 800, "key_shift": 0}),
    );
    assert!(result.get("isError").is_none(), "{result}");
    assert_eq!(result["structuredContent"]["bpm"], 800.0);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("wrote "), "{text}");
    let wav = read_wav(&std::fs::read(&output).unwrap()).expect("valid demo wav");
    assert_eq!((wav.sample_rate, wav.channels), (44_100, 2));
    let expected = 32.0 * 60.0 / 800.0;
    assert!(
        (wav.duration_seconds() - expected).abs() < 0.05,
        "{}",
        wav.duration_seconds()
    );
    assert!(wav.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    assert!(wav.samples.iter().any(|s| s.abs() > 0.01));
    let _ = std::fs::remove_file(&output);

    session.send(&json!({
        "jsonrpc": "2.0", "id": 81, "method": "tools/call",
        "params": {"name": "demo", "arguments": {"out": output.to_str().unwrap(), "bpm": 0}}
    }));
    let invalid = session.recv();
    assert_eq!(invalid["error"]["code"], -32602);
    assert!(!output.exists(), "invalid demo must not write output");
    session.close();
}

fn legacy_guid(s: &str) -> [u8; 16] {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    let raw: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&raw[0..4].iter().rev().cloned().collect::<Vec<_>>());
    out[4..6].copy_from_slice(&raw[4..6].iter().rev().cloned().collect::<Vec<_>>());
    out[6..8].copy_from_slice(&raw[6..8].iter().rev().cloned().collect::<Vec<_>>());
    out[8..16].copy_from_slice(&raw[8..16]);
    out
}

fn legacy_node(guid: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + payload.len() + 7);
    out.extend_from_slice(&legacy_guid(guid));
    out.extend_from_slice(&((24 + payload.len()) as u64).to_le_bytes());
    out.extend_from_slice(payload);
    while out.len() % 8 != 0 {
        out.push(0);
    }
    out
}

fn legacy_list_node(form: &str, children: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = legacy_guid(form).to_vec();
    for child in children {
        payload.extend_from_slice(child);
    }
    legacy_node("7473696c-912f-11cf-a5d6-28db04c10000", &payload)
}

fn synthetic_legacy_project(bpm: f64, media: &str, length_beats: i64) -> Vec<u8> {
    const PPQ: i64 = 480;
    let mut meta = vec![0u8; 48];
    meta[12..16].copy_from_slice(&44_100u32.to_le_bytes());
    meta[24..32].copy_from_slice(&bpm.to_le_bytes());
    meta[40..42].copy_from_slice(&4u16.to_le_bytes());
    meta[42..44].copy_from_slice(&4u16.to_le_bytes());
    meta[44..48].copy_from_slice(&(PPQ as u32).to_le_bytes());
    let project = legacy_node("b28f2d5a-230f-11d2-86af-00c04f8edb8a", &meta);

    let mut media_payload = Vec::new();
    for unit in media.encode_utf16() {
        media_payload.extend_from_slice(&unit.to_le_bytes());
    }
    media_payload.extend_from_slice(&[0, 0]);
    let record = legacy_node("4d6c0749-2316-11d2-86b0-00c04f8edb8a", &media_payload);

    let mut event_payload = vec![0u8; 32];
    event_payload[16..24].copy_from_slice(&0i64.to_le_bytes());
    event_payload[24..32].copy_from_slice(&(length_beats * PPQ).to_le_bytes());
    let event = legacy_node("168d206a-2321-11d2-86b0-00c04f8edb8a", &event_payload);
    let events = legacy_list_node("4d6c0749-2316-11d2-86b0-00c04f8edb8a", &[event]);
    let track = legacy_list_node("4d6c0748-2316-11d2-86b0-00c04f8edb8a", &[record, events]);
    let track_list = legacy_list_node("4d6c0747-2316-11d2-86b0-00c04f8edb8a", &[track]);

    let mut children = project;
    children.extend_from_slice(&track_list);
    let mut root = Vec::with_capacity(40 + children.len());
    root.extend_from_slice(&legacy_guid("66666972-912e-11cf-a5d6-28db04c10000"));
    root.extend_from_slice(&((40 + children.len()) as u64).to_le_bytes());
    root.extend_from_slice(&legacy_guid("7473696c-912f-11cf-a5d6-28db04c10000"));
    root.extend_from_slice(&children);
    root
}

#[test]
fn render_legacy_renders_project_and_reports_errors() {
    let dir = temp_path("render-legacy-dir");
    std::fs::create_dir_all(&dir).unwrap();
    let media = dir.join("loop.wav");
    write_sine_wav(&media, 22_050);
    let project = dir.join("project.acd");
    std::fs::write(&project, synthetic_legacy_project(120.0, "loop.wav", 1)).unwrap();
    let output = dir.join("render.wav");

    let mut session = McpSession::spawn();
    let result = call_tool_full(
        &mut session,
        90,
        "render_legacy",
        json!({"path": project.to_str().unwrap(), "output": output.to_str().unwrap()}),
    );
    assert!(result.get("isError").is_none(), "{result}");
    assert_eq!(
        result["structuredContent"]["project"],
        project.to_str().unwrap()
    );
    assert_eq!(
        result["structuredContent"]["output"],
        output.to_str().unwrap()
    );
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Rendered"), "{text}");
    let wav = read_wav(&std::fs::read(&output).unwrap()).expect("valid rendered wav");
    assert_eq!((wav.sample_rate, wav.channels), (44_100, 2));
    assert!(
        (wav.duration_seconds() - 0.5).abs() < 0.05,
        "{}",
        wav.duration_seconds()
    );
    assert!(wav.samples.iter().any(|s| s.abs() > 0.01));

    let missing = call_tool_full(
        &mut session,
        91,
        "render_legacy",
        json!({"path": dir.join("missing.acd").to_str().unwrap()}),
    );
    assert_eq!(missing["isError"], true);
    assert!(missing["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("could not read"));

    let invalid = dir.join("invalid.acd");
    std::fs::write(&invalid, b"not a project").unwrap();
    let bad = call_tool_full(
        &mut session,
        92,
        "render_legacy",
        json!({"path": invalid.to_str().unwrap()}),
    );
    assert_eq!(bad["isError"], true);
    assert!(bad["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("could not parse"));

    session.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scan_plugin_and_scan_plugins_report_errors_and_skips() {
    let dir = temp_path("bad-clap-dir");
    std::fs::create_dir_all(&dir).unwrap();
    let bogus = dir.join("bogus.clap");
    std::fs::write(&bogus, b"not a real clap plugin").unwrap();

    let mut session = McpSession::spawn_with_clap(Some(&dir));
    let scan = call_tool_full(&mut session, 100, "scan_plugins", json!({}));
    assert_eq!(scan["structuredContent"]["discovered"], 1);
    assert_eq!(
        scan["structuredContent"]["plugins"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        scan["structuredContent"]["skipped"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(scan["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("skipped (crashed or failed)"));

    let missing = call_tool_full(
        &mut session,
        101,
        "scan_plugin",
        json!({"path": dir.join("missing.clap").to_str().unwrap()}),
    );
    assert_eq!(missing["isError"], true);
    assert!(!missing["content"][0]["text"].as_str().unwrap().is_empty());

    let bad = call_tool_full(
        &mut session,
        102,
        "scan_plugin",
        json!({"path": bogus.to_str().unwrap()}),
    );
    assert_eq!(bad["isError"], true);
    assert!(!bad["content"][0]["text"].as_str().unwrap().is_empty());
    session.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn list_midi_ports_returns_structured_lists() {
    let mut session = McpSession::spawn();
    let result = call_tool_full(&mut session, 110, "list_midi_ports", json!({}));
    assert!(result.get("isError").is_none(), "{result}");
    assert!(result["structuredContent"]["inputs"].is_array());
    assert!(result["structuredContent"]["outputs"].is_array());
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("MIDI inputs:"), "{text}");
    assert!(text.contains("MIDI outputs:"), "{text}");
    session.close();
}

#[test]
fn malformed_and_hostile_inputs_keep_mcp_server_responsive() {
    let mut session = McpSession::spawn();
    let mut sentinel = 10_000u64;

    // Blank lines are ignored.
    for line in ["", "   ", "\t"] {
        let responses = probe_line(&mut session, &mut sentinel, line);
        assert!(responses.is_empty(), "blank line responded: {responses:?}");
    }

    // Random ASCII garbage: every response (if any) must be valid JSON-RPC.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for i in 0..20usize {
        let len = (i * 7) % 48 + 1;
        let line: String = (0..len)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let c = 0x20 + ((seed >> 33) % 0x5f) as u8;
                c as char
            })
            .collect();
        let responses = probe_line(&mut session, &mut sentinel, &line);
        assert!(
            responses.len() <= 1,
            "random line produced extra responses: {responses:?}"
        );
    }

    // Malformed and mutated JSON lines.
    let base = r#"{"jsonrpc":"2.0","id":42,"method":"ping","params":{},"extra":"value"}"#;
    let mutations = vec![
        base[..base.len() / 2].to_string(),
        base.replace("\"jsonrpc\"", "\"jsonrpc :"),
        base.replace("ping", "pi\"ng"),
        base.replace("\"2.0\"", "2.0"),
        base.replace("\"method\":\"ping\"", "\"method\":123"),
        base.replace("\"id\":42", "\"id\":null"),
        r#"{"jsonrpc":"2.0","id":42,"method":"ping""#.to_string(),
        r#"{"jsonrpc":"2.0","id":42,"method":"ping",}"#.to_string(),
        r#"[{"jsonrpc":"2.0","id":42,"method":"ping""#.to_string(),
        "null".to_string(),
        "true".to_string(),
        "123".to_string(),
        "\"just a string\"".to_string(),
        "{}".to_string(),
        "[]".to_string(),
    ];
    for line in mutations {
        let responses = probe_line(&mut session, &mut sentinel, &line);
        assert!(responses.len() <= 1, "mutation produced extra responses");
    }

    // Huge but bounded lines (~64 KiB): valid request and malformed garbage.
    let huge_valid = json!({
        "jsonrpc": "2.0",
        "id": 1001,
        "method": "ping",
        "pad": "a".repeat(64 * 1024),
        "extra": {"nested": [1, 2, 3]}
    })
    .to_string();
    let responses = probe_line(&mut session, &mut sentinel, &huge_valid);
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert_eq!(responses[0]["id"], 1001);
    assert_eq!(responses[0]["result"], json!({}));

    let huge_bad = format!("{{{}{}", "a".repeat(64 * 1024), "");
    let responses = probe_line(&mut session, &mut sentinel, &huge_bad);
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert!(responses[0]["id"].is_null());

    // Deeply nested JSON: valid under serde's limit, parse error above it.
    let nested_pad = format!("{}{}", "[".repeat(100), "]".repeat(100));
    let nested_valid =
        format!("{{\"jsonrpc\":\"2.0\",\"id\":1002,\"method\":\"ping\",\"pad\":{nested_pad}}}");
    let responses = probe_line(&mut session, &mut sentinel, &nested_valid);
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert_eq!(responses[0]["id"], 1002);
    assert_eq!(responses[0]["result"], json!({}));

    let nested_bad = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let responses = probe_line(&mut session, &mut sentinel, &nested_bad);
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert!(responses[0]["id"].is_null());

    // Wrong types for id: server must still answer with valid shape.
    for bad_id in [json!({"bad": 1}), json!([1, 2]), json!(true), json!("id")] {
        let line = json!({"jsonrpc": "2.0", "id": bad_id, "method": "ping"}).to_string();
        let responses = probe_line(&mut session, &mut sentinel, &line);
        assert_eq!(responses.len(), 1, "bad id {bad_id}: {responses:?}");
        let resp = &responses[0];
        assert!(
            resp["result"] == json!({}) || resp["error"]["code"] == -32600,
            "bad id {bad_id}: {resp}"
        );
    }

    // Wrong types for params on ping: server stays responsive.
    for params in [
        json!("wrong"),
        json!(42),
        json!([]),
        json!({"unexpected": true}),
    ] {
        let line =
            json!({"jsonrpc": "2.0", "id": 1100, "method": "ping", "params": params}).to_string();
        let responses = probe_line(&mut session, &mut sentinel, &line);
        assert_eq!(responses.len(), 1, "bad params {params}: {responses:?}");
        assert!(
            responses[0]["result"] == json!({}) || responses[0]["error"]["code"] == -32602,
            "{responses:?}"
        );
    }

    // Wrong types for tools/call params and arguments -> -32602.
    for params in [json!("not-object"), json!([]), json!(null)] {
        let line = json!({"jsonrpc": "2.0", "id": 1200, "method": "tools/call", "params": params})
            .to_string();
        let responses = probe_line(&mut session, &mut sentinel, &line);
        assert_eq!(responses.len(), 1, "{responses:?}");
        assert_eq!(responses[0]["error"]["code"], -32602, "{responses:?}");
    }
    for arguments in [json!("path"), json!(42), json!([]), json!(true)] {
        let line = json!({
            "jsonrpc": "2.0",
            "id": 1201,
            "method": "tools/call",
            "params": {"name": "info", "arguments": arguments}
        })
        .to_string();
        let responses = probe_line(&mut session, &mut sentinel, &line);
        assert_eq!(responses.len(), 1, "{responses:?}");
        assert_eq!(responses[0]["error"]["code"], -32602, "{responses:?}");
    }

    // Missing / invalid jsonrpc or method -> -32600.
    for line in [
        json!({"id": 2001, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 2002}),
        json!({"jsonrpc": "2.0"}),
        json!({"jsonrpc": 2, "id": 2003, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 2004, "method": 42}),
    ] {
        let responses = probe_line(&mut session, &mut sentinel, &line.to_string());
        assert_eq!(responses.len(), 1, "{line}: {responses:?}");
        assert_eq!(
            responses[0]["error"]["code"], -32600,
            "{line}: {responses:?}"
        );
    }

    // Extra unknown fields are tolerated for a valid request.
    let responses = probe_line(
        &mut session,
        &mut sentinel,
        &json!({
            "jsonrpc": "2.0",
            "id": 2100,
            "method": "ping",
            "unknown": {"a": [1, 2, 3]},
            "another": null
        })
        .to_string(),
    );
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert_eq!(responses[0]["result"], json!({}));

    // Batch with invalid, valid and notification entries.
    let batch = json!([
        {"jsonrpc": "2.0", "id": 3001, "method": "ping"},
        {"jsonrpc": "2.0", "method": "ping"},
        {"jsonrpc": "1.0", "id": 3002, "method": "ping"},
        {"jsonrpc": "2.0", "id": 3003, "method": "nope"},
        "not-an-object",
        {"jsonrpc": "2.0", "method": "notifications/initialized"}
    ]);
    let responses = probe_line(&mut session, &mut sentinel, &batch.to_string());
    assert_eq!(responses.len(), 1, "{responses:?}");
    let batch_resp = responses[0].as_array().expect("batch response array");
    assert_eq!(batch_resp.len(), 4, "{batch_resp:?}");
    assert_eq!(batch_resp[0]["id"], 3001);
    assert_eq!(batch_resp[0]["result"], json!({}));
    assert_eq!(batch_resp[1]["id"], 3002);
    assert_eq!(batch_resp[1]["error"]["code"], -32600);
    assert_eq!(batch_resp[2]["id"], 3003);
    assert_eq!(batch_resp[2]["error"]["code"], -32601);
    assert!(batch_resp[3]["id"].is_null());
    assert_eq!(batch_resp[3]["error"]["code"], -32600);

    // Notification-only batch produces no response at all.
    let notifications = json!([
        {"jsonrpc": "2.0", "method": "ping"},
        {"jsonrpc": "2.0", "method": "notifications/initialized"}
    ]);
    let responses = probe_line(&mut session, &mut sentinel, &notifications.to_string());
    assert!(responses.is_empty(), "{responses:?}");

    // Server still handles normal requests after all hostile input.
    session.send(&json!({"jsonrpc": "2.0", "id": 9001, "method": "ping"}));
    let resp = session.recv();
    assert_eq!(resp["id"], 9001);
    assert_eq!(resp["result"], json!({}));

    session.send(&json!({"jsonrpc": "2.0", "id": 9002, "method": "tools/list"}));
    let resp = session.recv();
    assert_eq!(resp["id"], 9002);
    let tools = resp["result"]["tools"].as_array().expect("tools array");
    assert!(tools.iter().any(|t| t["name"] == "info"), "{tools:?}");
    assert_eq!(tools.len(), 9, "{tools:?}");
    session.close();
}

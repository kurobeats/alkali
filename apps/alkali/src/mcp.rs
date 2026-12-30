//! Feature-complete MCP server over stdio (JSON-RPC 2.0): exposes Alkali's
//! analysis, rendering, conversion and plug-in tools to agents.

use serde_json::{json, Value};
use std::io::{BufRead, Write};

const DEFAULT_PROTOCOL: &str = "2024-11-05";
const SUPPORTED_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

fn tool_list() -> Value {
    json!([
        {
            "name": "info",
            "description": "Read WAV format, duration and loop metadata",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Path to a WAV file"}},
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "beatmap",
            "description": "Detect tempo, confidence and beat times in a WAV file",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Path to a WAV file"}},
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "convert",
            "description": "Convert a WAV file to WAV, FLAC, MP3, Opus, AIFF, BWF or RF64 (format chosen by output extension)",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": {"type": "string", "description": "Input WAV path"},
                    "output": {"type": "string", "description": "Output path (.wav/.flac/.mp3/.opus/.aiff/.bwf/.rf64)"},
                    "bitrate_kbps": {"type": "integer", "minimum": 8, "maximum": 320, "default": 320}
                },
                "required": ["input", "output"],
                "additionalProperties": false
            }
        },
        {
            "name": "demo",
            "description": "Render the generated demo arrangement (drums/bass/chords) to a WAV file",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out": {"type": "string", "default": "alkali-demo.wav"},
                    "bpm": {"type": "number", "minimum": 20, "maximum": 1000, "default": 120},
                    "key_shift": {"type": "number", "minimum": -48, "maximum": 48, "default": 0}
                },
                "additionalProperties": false
            }
        },
        {
            "name": "render_legacy",
            "description": "Render a legacy .acd project and its referenced media to a stereo WAV",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Path to a legacy project file"},
                    "output": {"type": "string", "default": "alkali-legacy-render.wav"}
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "scan_plugins",
            "description": "Scan installed CLAP plug-in bundles crash-isolated in subprocesses",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "scan_plugin",
            "description": "Describe the plug-ins inside one CLAP bundle crash-isolated",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Path to a .clap bundle or library"}},
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "import_legacy",
            "description": "Inspect a legacy project: tempo, meter, tracks, events and referenced media",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Path to a legacy project file"}},
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "list_midi_ports",
            "description": "List available external MIDI input and output port names",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }
    ])
}

fn tool_names() -> Vec<String> {
    tool_list()
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|t| t["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

enum ToolError {
    Protocol(String),
    Runtime(String),
}

type ToolOut = (String, Option<Value>);

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::Protocol(format!("missing or invalid string argument '{key}'")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() => Ok(Some(s)),
        _ => Err(ToolError::Protocol(format!(
            "invalid string argument '{key}'"
        ))),
    }
}

fn opt_f64(args: &Value, key: &str) -> Result<Option<f64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| ToolError::Protocol(format!("invalid number argument '{key}'"))),
    }
}

fn opt_u32(args: &Value, key: &str) -> Result<Option<u32>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| ToolError::Protocol(format!("invalid integer argument '{key}'"))),
    }
}

fn parse_plugin_lines(lines: &[String]) -> Vec<Value> {
    lines
        .iter()
        .map(|line| {
            let mut parts = line.splitn(3, '\t');
            let id = parts.next().unwrap_or("");
            let name = parts.next().unwrap_or("");
            let path = parts.next().unwrap_or("");
            json!({"id": id, "name": name, "path": path})
        })
        .collect()
}

fn tool_info(args: &Value) -> Result<ToolOut, ToolError> {
    let path = arg_str(args, "path")?;
    let w = crate::read_wav_file(path).map_err(ToolError::Runtime)?;
    let meta_text = w.loop_meta.map(|c| {
        format!(
            "{:?} {} beats {:.1} BPM",
            c.meta.track_type, c.meta.beats, c.meta.tempo
        )
    });
    let text = format!(
        "{} Hz, {} ch, {:.2}s, loop metadata: {:?}",
        w.sample_rate,
        w.channels,
        w.duration_seconds(),
        meta_text
    );
    let loop_metadata = w.loop_meta.map(|c| {
        json!({
            "track_type": format!("{:?}", c.meta.track_type),
            "root_note": c.meta.root_note,
            "beats": c.meta.beats,
            "meter_num": c.meta.meter_num,
            "meter_den": c.meta.meter_den,
            "tempo": c.meta.tempo
        })
    });
    let structured = json!({
        "sample_rate": w.sample_rate,
        "channels": w.channels,
        "frames": w.frames(),
        "duration_seconds": w.duration_seconds(),
        "loop_metadata": loop_metadata
    });
    Ok((text, Some(structured)))
}

fn tool_beatmap(args: &Value) -> Result<ToolOut, ToolError> {
    let path = arg_str(args, "path")?;
    let w = crate::read_wav_file(path).map_err(ToolError::Runtime)?;
    let mono: Vec<f32> = w
        .samples
        .chunks(w.channels.max(1) as usize)
        .map(|f| f.iter().sum::<f32>() / f.len().max(1) as f32)
        .collect();
    let mut ear = taktus::Ear::new(w.sample_rate);
    let onsets: Vec<f32> = mono.iter().filter_map(|&s| ear.hear(s)).collect();
    match taktus::tempo_of(&onsets) {
        Some(beat) => {
            let bpm = 60.0 / beat.period;
            let beats: Vec<f32> = taktus::beats_of(&onsets, beat.period)
                .into_iter()
                .map(|b| b as f32)
                .collect();
            let text = format!(
                "{:.1} BPM (confidence {:.2}), {} beats",
                bpm,
                beat.sure,
                beats.len()
            );
            let structured = json!({
                "bpm": bpm,
                "confidence": beat.sure,
                "beats": beats
            });
            Ok((text, Some(structured)))
        }
        None => Err(ToolError::Runtime("no tempo found".into())),
    }
}

fn tool_demo(args: &Value) -> Result<ToolOut, ToolError> {
    let out = opt_str(args, "out")?.unwrap_or("alkali-demo.wav");
    let bpm = opt_f64(args, "bpm")?.unwrap_or(120.0);
    let key_shift = opt_f64(args, "key_shift")?.unwrap_or(0.0);
    if !bpm.is_finite() || !(20.0..=1000.0).contains(&bpm) {
        return Err(ToolError::Protocol(format!("invalid bpm: {bpm}")));
    }
    if !key_shift.is_finite() || key_shift.abs() > 48.0 {
        return Err(ToolError::Protocol(format!(
            "invalid key_shift: {key_shift}"
        )));
    }
    let text = crate::demo(out, bpm, key_shift).map_err(ToolError::Runtime)?;
    let structured = json!({"output": out, "bpm": bpm, "key_shift": key_shift});
    Ok((text, Some(structured)))
}

fn tool_convert(args: &Value) -> Result<ToolOut, ToolError> {
    let input = arg_str(args, "input")?;
    let output = arg_str(args, "output")?;
    let bitrate = opt_u32(args, "bitrate_kbps")?.unwrap_or(320);
    if !(8..=320).contains(&bitrate) {
        return Err(ToolError::Protocol(format!(
            "invalid bitrate_kbps: {bitrate}"
        )));
    }
    let text = crate::convert_wav(input, output, bitrate).map_err(ToolError::Runtime)?;
    let bytes = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    let structured = json!({
        "input": input,
        "output": output,
        "format": crate::convert_format_name(output),
        "bytes": bytes
    });
    Ok((text, Some(structured)))
}

fn tool_render_legacy(args: &Value) -> Result<ToolOut, ToolError> {
    let path = arg_str(args, "path")?;
    let output = opt_str(args, "output")?.unwrap_or("alkali-legacy-render.wav");
    let text = crate::render_legacy(path, output).map_err(ToolError::Runtime)?;
    let structured = json!({"project": path, "output": output});
    Ok((text, Some(structured)))
}

fn tool_scan_plugins(args: &Value) -> Result<ToolOut, ToolError> {
    if !args.as_object().is_some_and(|o| o.is_empty()) {
        return Err(ToolError::Protocol(
            "scan_plugins takes no arguments".into(),
        ));
    }
    let scan = crate::scan_plugins_isolated();
    let plugins = parse_plugin_lines(&scan.plugins);
    let mut text = if scan.plugins.is_empty() {
        "no CLAP plug-ins found".to_string()
    } else {
        scan.plugins
            .iter()
            .map(|line| {
                let mut parts = line.splitn(3, '\t');
                let id = parts.next().unwrap_or("");
                let name = parts.next().unwrap_or("");
                format!("{} [{}]", name, id)
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    for skipped in &scan.skipped {
        text += &format!("\nskipped (crashed or failed): {skipped}");
    }
    let structured = json!({
        "discovered": scan.discovered,
        "plugins": plugins,
        "skipped": scan.skipped,
        "search_paths": scan.searched
    });
    Ok((text, Some(structured)))
}

fn tool_scan_plugin(args: &Value) -> Result<ToolOut, ToolError> {
    let path = arg_str(args, "path")?;
    let lines = crate::scan_single_plugin(path).map_err(ToolError::Runtime)?;
    let plugins = parse_plugin_lines(&lines);
    let text = if plugins.is_empty() {
        "no plug-ins in bundle".to_string()
    } else {
        plugins
            .iter()
            .map(|p| {
                format!(
                    "{} [{}] ({})",
                    p["name"].as_str().unwrap_or(""),
                    p["id"].as_str().unwrap_or(""),
                    p["path"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let structured = json!({"bundle": path, "plugins": plugins});
    Ok((text, Some(structured)))
}

fn tool_import_legacy(args: &Value) -> Result<ToolOut, ToolError> {
    let path = arg_str(args, "path")?;
    let bytes = std::fs::read(path)
        .map_err(|e| ToolError::Runtime(format!("could not read {path}: {e}")))?;
    let (mut text, refs) = crate::import_legacy_report_bytes(path, &bytes);
    if !refs.is_empty() {
        text += "media references:\n";
        for r in &refs {
            text += &format!("{r}\n");
        }
    }
    let parsed = alkali_project::parse_legacy_project(&bytes);
    let structured = match parsed {
        Some(proj) => {
            let tracks: Vec<Value> = proj
                .tracks
                .iter()
                .map(|t| {
                    json!({
                        "media_path": t.media_path,
                        "one_shot": t.one_shot,
                        "root_note": t.root_note,
                        "source_tempo_bpm": t.source_tempo_bpm,
                        "source_beats": t.source_beats,
                        "events": t.events.iter().map(|e| json!({
                            "position_beats": e.position_beats,
                            "length_beats": e.length_beats
                        })).collect::<Vec<_>>()
                    })
                })
                .collect();
            json!({
                "tempo_bpm": proj.tempo_bpm,
                "time_sig_num": proj.time_sig_num,
                "time_sig_den": proj.time_sig_den,
                "sample_rate": proj.sample_rate,
                "tracks": tracks,
                "referenced_media": refs
            })
        }
        None => json!({"bytes": bytes.len(), "referenced_media": refs}),
    };
    Ok((text, Some(structured)))
}

fn tool_list_midi_ports(args: &Value) -> Result<ToolOut, ToolError> {
    if !args.as_object().is_some_and(|o| o.is_empty()) {
        return Err(ToolError::Protocol(
            "list_midi_ports takes no arguments".into(),
        ));
    }
    let (inputs, outputs) = alkali_midi::list_ports();
    let text = format!("MIDI inputs: {:?}\nMIDI outputs: {:?}", inputs, outputs);
    let structured = json!({"inputs": inputs, "outputs": outputs});
    Ok((text, Some(structured)))
}

fn call_tool(name: &str, args: &Value) -> Result<ToolOut, ToolError> {
    let Some(obj) = args.as_object() else {
        return Err(ToolError::Protocol(
            "tool arguments must be an object".into(),
        ));
    };
    // Schemas declare additionalProperties: false; enforce it so a
    // misspelled argument is an error, not silently ignored.
    let allowed: &[&str] = match name {
        "info" | "beatmap" | "scan_plugin" | "import_legacy" => &["path"],
        "convert" => &["input", "output", "bitrate_kbps"],
        "demo" => &["out", "bpm", "key_shift"],
        "render_legacy" => &["path", "output"],
        "scan_plugins" | "list_midi_ports" => &[],
        _ => &[],
    };
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ToolError::Protocol(format!(
                "unknown argument '{key}' for tool {name}"
            )));
        }
    }
    match name {
        "info" => tool_info(args),
        "beatmap" => tool_beatmap(args),
        "convert" => tool_convert(args),
        "demo" => tool_demo(args),
        "render_legacy" => tool_render_legacy(args),
        "scan_plugins" => tool_scan_plugins(args),
        "scan_plugin" => tool_scan_plugin(args),
        "import_legacy" => tool_import_legacy(args),
        "list_midi_ports" => tool_list_midi_ports(args),
        _ => Err(ToolError::Protocol(format!("unknown tool: {name}"))),
    }
}

struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn parse(msg: impl Into<String>) -> Self {
        Self {
            code: -32700,
            message: msg.into(),
        }
    }
    fn invalid_request(msg: impl Into<String>) -> Self {
        Self {
            code: -32600,
            message: msg.into(),
        }
    }
    fn method_not_found(msg: impl Into<String>) -> Self {
        Self {
            code: -32601,
            message: msg.into(),
        }
    }
    fn invalid_params(msg: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: msg.into(),
        }
    }
    fn to_json(&self) -> Value {
        json!({"code": self.code, "message": self.message})
    }
}

fn result_response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_response(id: Value, err: RpcError) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": err.to_json()})
}

fn call_tool_result(params: &Value) -> Result<Value, RpcError> {
    let obj = params
        .as_object()
        .ok_or_else(|| RpcError::invalid_params("tools/call params must be an object"))?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RpcError::invalid_params("tools/call requires a tool name"))?;
    let known = tool_names();
    if !known.iter().any(|n| n == name) {
        return Err(RpcError::invalid_params(format!("unknown tool: {name}")));
    }
    let args = match obj.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(_)) => obj.get("arguments").cloned().unwrap_or(json!({})),
        Some(_) => return Err(RpcError::invalid_params("arguments must be an object")),
    };
    match call_tool(name, &args) {
        Ok((text, structured)) => {
            let mut result = json!({"content": [{"type": "text", "text": text}]});
            if let Some(s) = structured {
                result["structuredContent"] = s;
            }
            Ok(result)
        }
        Err(ToolError::Protocol(msg)) => Err(RpcError::invalid_params(msg)),
        Err(ToolError::Runtime(msg)) => Ok(json!({
            "content": [{"type": "text", "text": msg}],
            "isError": true
        })),
    }
}

fn handle_method(method: &str, params: &Value) -> Result<Value, RpcError> {
    match method {
        "initialize" => {
            if !params.is_object() && !params.is_null() {
                return Err(RpcError::invalid_params(
                    "initialize params must be an object",
                ));
            }
            if let Some(v) = params.get("protocolVersion") {
                if !v.is_string() {
                    return Err(RpcError::invalid_params("protocolVersion must be a string"));
                }
            }
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL);
            let version = SUPPORTED_PROTOCOLS
                .iter()
                .find(|v| **v == requested)
                .copied()
                .unwrap_or(DEFAULT_PROTOCOL);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "alkali", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Alkali DAW tools: inspect/beatmap WAVs, convert audio, render demos and legacy projects, scan CLAP plug-ins, list MIDI ports."
            }))
        }
        "notifications/initialized" | "initialized" => Ok(json!({})),
        "ping" => Ok(json!({})),
        "shutdown" => Ok(json!({})),
        "tools/list" => {
            if !params.is_object() && !params.is_null() {
                return Err(RpcError::invalid_params(
                    "tools/list params must be an object",
                ));
            }
            Ok(json!({"tools": tool_list()}))
        }
        "tools/call" => call_tool_result(params),
        _ => Err(RpcError::method_not_found(format!(
            "method not found: {method}"
        ))),
    }
}

fn process_request(req: &Value) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(error_response(
            Value::Null,
            RpcError::invalid_request("request must be an object"),
        ));
    };
    let id = req.get("id").cloned();
    if let Some(id) = &id {
        if !(id.is_string() || id.is_number() || id.is_null()) {
            return Some(error_response(
                Value::Null,
                RpcError::invalid_request("id must be a string or number"),
            ));
        }
    }
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error_response(
            id.unwrap_or(Value::Null),
            RpcError::invalid_request("jsonrpc must be \"2.0\""),
        ));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(error_response(
            id.unwrap_or(Value::Null),
            RpcError::invalid_request("method must be a string"),
        ));
    };
    // Only notifications may omit the id. A tools/call (or any
    // other request method) without one used to execute its side
    // effects with no response ever sent; drop it instead.
    let is_notification = method.starts_with("notifications/") || method == "initialized";
    if id.is_none() && !is_notification {
        return None;
    }
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    match handle_method(method, &params) {
        Ok(result) => id.map(|id| result_response(id, result)),
        Err(err) => id.map(|id| error_response(id, err)),
    }
}

/// One request line, capped: an unbounded line (or a batch with
/// unbounded entries) is a memory/CPU denial of service against
/// a server that also executes file-writing tools.
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_BATCH: usize = 1024;

pub fn serve() {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = std::io::stdout();
    // Byte-wise lines: BufRead::lines() errors on invalid UTF-8
    // and the old loop broke, killing the server on one bad line.
    let mut raw: Vec<u8> = Vec::new();
    loop {
        raw.clear();
        let mut oversized = false;
        loop {
            let chunk = match reader.fill_buf() {
                Ok(c) if !c.is_empty() => c,
                _ => break,
            };
            let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
                Some(i) => (i + 1, true),
                None => (chunk.len(), false),
            };
            if raw.len() + take <= MAX_LINE_BYTES {
                raw.extend_from_slice(&chunk[..take]);
            } else {
                oversized = true;
            }
            reader.consume(take);
            if done {
                break;
            }
        }
        if raw.is_empty() && !oversized {
            break; // EOF
        }
        let response: Option<Value> = if oversized {
            Some(error_response(
                Value::Null,
                RpcError::parse(format!(
                    "parse error: request exceeds {MAX_LINE_BYTES} bytes"
                )),
            ))
        } else {
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim();
            if line.is_empty() {
                None
            } else {
                match serde_json::from_str::<Value>(line) {
                    Ok(req) if req.is_array() => {
                        let items = req.as_array().cloned().unwrap_or_default();
                        if items.is_empty() {
                            // JSON-RPC: empty batch is an invalid
                            // request, answered with a single error.
                            Some(error_response(
                                Value::Null,
                                RpcError::invalid_request("empty batch"),
                            ))
                        } else if items.len() > MAX_BATCH {
                            Some(error_response(
                                Value::Null,
                                RpcError::invalid_request(format!(
                                    "batch exceeds {MAX_BATCH} requests"
                                )),
                            ))
                        } else {
                            let responses: Vec<Value> =
                                items.iter().filter_map(process_request).collect();
                            if responses.is_empty() {
                                None
                            } else {
                                Some(Value::Array(responses))
                            }
                        }
                    }
                    Ok(req) => process_request(&req),
                    Err(e) => Some(error_response(
                        Value::Null,
                        RpcError::parse(format!("parse error: {e}")),
                    )),
                }
            }
        };
        if let Some(resp) = response {
            // Broken pipe: stop serving (and stop executing tools)
            // instead of silently discarding every response.
            if writeln!(stdout, "{resp}").is_err() || stdout.flush().is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(v: Value) -> Option<Value> {
        process_request(&v)
    }

    #[test]
    fn notification_tools_call_does_not_execute() {
        // No id + tools/call: dropped, no side effects, no reply.
        let out = req(json!({"jsonrpc": "2.0", "method": "tools/call",
            "params": {"name": "demo", "arguments": {"out": "/tmp/should-not-exist-alkali.wav"}}}));
        assert!(out.is_none());
        assert!(!std::path::Path::new("/tmp/should-not-exist-alkali.wav").exists());
        // Real notifications still accepted silently.
        assert!(req(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
    }

    #[test]
    fn weird_ids_and_params_are_invalid_request() {
        let out = req(json!({"jsonrpc": "2.0", "id": {"a": 1}, "method": "ping"})).unwrap();
        assert_eq!(out["error"]["code"], -32600);
        assert!(out["id"].is_null());
        let out = req(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": "hello"}))
        .unwrap();
        assert_eq!(out["error"]["code"], -32602);
        let out = req(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": 42}}))
        .unwrap();
        assert_eq!(out["error"]["code"], -32602);
    }

    #[test]
    fn unknown_tool_arguments_are_rejected() {
        let out = req(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "info", "arguments": {"path": "x.wav", "evil": 1}}}))
        .unwrap();
        assert_eq!(out["error"]["code"], -32602);
        assert!(out["error"]["message"].as_str().unwrap().contains("evil"));
        // Out-of-range bitrate / bpm are protocol errors, not runtime.
        let out = req(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "convert", "arguments":
                {"input": "a.wav", "output": "b.mp3", "bitrate_kbps": 9999}}}))
        .unwrap();
        assert_eq!(out["error"]["code"], -32602);
        let out = req(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "demo", "arguments": {"bpm": 1}}}))
        .unwrap();
        assert_eq!(out["error"]["code"], -32602);
    }
}

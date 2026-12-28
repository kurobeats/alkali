//! Minimal MCP server over stdio (JSON-RPC 2.0): exposes Alkali's
//! analysis/conversion commands as tools for agents.

use std::io::{BufRead, Write};

fn tool_list() -> serde_json::Value {
    serde_json::json!([
        {"name": "info", "description": "WAV format and loop metadata",
         "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}},
        {"name": "beatmap", "description": "Detect tempo and beats in a WAV file",
         "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}},
        {"name": "scan_plugins", "description": "List installed CLAP plug-ins",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "import_legacy", "description": "Recover media references from a legacy project file",
         "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}
    ])
}

fn call_tool(name: &str, args: &serde_json::Value) -> String {
    let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    match name {
        "info" => match std::fs::read(path).ok().and_then(|b| alkali_audiofile::read_wav(&b).ok()) {
            Some(w) => format!("{} Hz, {} ch, {:.2}s, loop metadata: {:?}",
                w.sample_rate, w.channels, w.duration_seconds(),
                w.loop_meta.map(|c| format!("{:?} {} beats {:.1} BPM", c.meta.track_type, c.meta.beats, c.meta.tempo))),
            None => format!("could not read WAV: {path}"),
        },
        "beatmap" => match std::fs::read(path).ok().and_then(|b| alkali_audiofile::read_wav(&b).ok()) {
            Some(w) => {
                let mut ear = taktus::Ear::new(w.sample_rate);
                let ch = w.channels.max(1) as usize;
                let onsets: Vec<f32> = w.samples.chunks(ch)
                    .filter_map(|f| ear.hear(f.iter().sum::<f32>() / ch as f32)).collect();
                match taktus::tempo_of(&onsets) {
                    Some(b) => format!("{:.1} BPM (confidence {:.2})", 60.0 / b.period, b.sure),
                    None => "no tempo found".into(),
                }
            }
            None => format!("could not read WAV: {path}"),
        },
        "scan_plugins" => {
            let mut lines = Vec::new();
            for bundle in alkali_plugins::find_bundles() {
                if let Ok(infos) = alkali_plugins::describe_bundle(&bundle) {
                    lines.extend(infos.iter().map(|i| format!("{} [{}]", i.name, i.id)));
                }
            }
            if lines.is_empty() { "no CLAP plug-ins found".into() } else { lines.join("\n") }
        }
        "import_legacy" => match std::fs::read(path) {
            Ok(bytes) => alkali_project::referenced_media(&bytes).join("\n"),
            Err(e) => format!("could not read {path}: {e}"),
        },
        _ => format!("unknown tool: {name}"),
    }
}

pub fn serve() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() { continue; }
        let Ok(req) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let result = match method {
            "initialize" => serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "alkali", "version": "0.1.0"}
            }),
            "tools/list" => serde_json::json!({"tools": tool_list()}),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or_default();
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_default();
                serde_json::json!({"content": [{"type": "text", "text": call_tool(name, &args)}]})
            }
            "ping" => serde_json::json!({}),
            _ => continue, // notifications etc.
        };
        let Some(id) = id else { continue }; // JSON-RPC notifications get no response
        let resp = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
        let _ = writeln!(stdout, "{resp}");
        let _ = stdout.flush();
    }
}

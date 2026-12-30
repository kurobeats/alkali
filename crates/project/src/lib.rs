//! Legacy project import (best-effort, clean-room): the original
//! binary project format is undocumented and no public parser exists,
//! so v1 recovers what is recoverable without a reference file —
//! referenced media paths embedded as strings — and rebuilds tracks
//! from them. Full structural parsing needs sample files to diff.

/// True for legacy project files: `.acd` and its `.acd.bak`
/// backup sibling (same container format), case-insensitive.
/// A bare `.bak` (or `.acd.bak.txt`) is not a legacy project.
pub fn is_legacy_project_path(path: impl AsRef<std::path::Path>) -> bool {
    let Some(name) = path.as_ref().file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    (lower.len() > 4 && lower.ends_with(".acd")) || (lower.len() > 8 && lower.ends_with(".acd.bak"))
}

/// Default Save-As file name for a project opened from a legacy
/// file: the `.acd` name with any `.bak` stripped, plus `.json`
/// (Alkali's own format), so saving never overwrites the legacy
/// project or its backup. `Hybrid.acd.bak` -> `Hybrid.acd.json`.
pub fn legacy_project_save_as_name(path: impl AsRef<std::path::Path>) -> Option<String> {
    if !is_legacy_project_path(&path) {
        return None;
    }
    let name = path.as_ref().file_name()?.to_string_lossy().into_owned();
    let stripped = if name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".bak") {
        &name[..name.len() - 4]
    } else {
        &name
    };
    Some(format!("{stripped}.json"))
}

/// Extract printable ASCII and UTF-16LE strings from binary data.
/// `min_len` is clamped to at least 1: a zero minimum would emit an
/// empty string per separator byte.
pub fn extract_strings(bytes: &[u8], min_len: usize) -> Vec<String> {
    let min_len = min_len.max(1);
    let mut out = Vec::new();
    let mut cur = String::new();
    for &b in bytes {
        if (0x20..0x7f).contains(&b) {
            cur.push(b as char);
        } else {
            if cur.len() >= min_len {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= min_len {
        out.push(cur);
    }
    // UTF-16LE
    let mut cur = String::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let (lo, hi) = (bytes[i], bytes[i + 1]);
        if hi == 0 && (0x20..0x7f).contains(&lo) {
            cur.push(lo as char);
            i += 2;
        } else {
            if cur.len() >= min_len {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
            i += 1;
        }
    }
    if cur.len() >= min_len {
        out.push(cur);
    }
    out
}

/// Media file references found in a legacy project file.
/// Case-insensitive dedup via a hash set: the previous linear scan
/// (re-lowercasing every kept entry per candidate) was quadratic —
/// a corrupt or crafted project with ~16k embedded paths took
/// seconds-to-minutes to import.
pub fn referenced_media(bytes: &[u8]) -> Vec<String> {
    const EXTS: [&str; 6] = [".wav", ".mid", ".midi", ".aif", ".aiff", ".mp3"];
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for s in extract_strings(bytes, 5) {
        // Extension check on the suffix only, so a giant embedded
        // string is not lowercased whole unless it actually matches.
        let tail_start = s.len().saturating_sub(5);
        let tail = s[tail_start..].to_ascii_lowercase();
        if EXTS.iter().any(|ext| tail.ends_with(ext)) && seen.insert(s.to_lowercase()) {
            out.push(s);
        }
    }
    out
}

// ---------------------------------------------------------------------
// Structural legacy timeline parser.
//
// Format facts (GUIDs, offsets, plausibility gates) ported from
// ACID2REAPER by gorfednet (MIT licence):
// https://github.com/gorfednet/ACID2REAPER
// Their decoding was validated against 245 real projects. This is a
// Rust reimplementation of the same documented layout, with thanks.
// ---------------------------------------------------------------------

type Guid = [u8; 16];

fn guid(s: &str) -> Guid {
    // Parse "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" into bytes_le order
    // (first three fields little-endian, as stored in the file).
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

fn riff_guid() -> Guid {
    guid("66666972-912e-11cf-a5d6-28db04c10000")
}
fn list_guid() -> Guid {
    guid("7473696c-912f-11cf-a5d6-28db04c10000")
}
fn project_guid() -> Guid {
    guid("b28f2d5a-230f-11d2-86af-00c04f8edb8a")
}
fn track_list_form() -> Guid {
    guid("4d6c0747-2316-11d2-86b0-00c04f8edb8a")
}
fn track_form() -> Guid {
    guid("4d6c0748-2316-11d2-86b0-00c04f8edb8a")
}
fn event_list_form() -> Guid {
    guid("4d6c0749-2316-11d2-86b0-00c04f8edb8a")
}
fn event_guid() -> Guid {
    guid("168d206a-2321-11d2-86b0-00c04f8edb8a")
}
fn source_loop_guid() -> Guid {
    guid("5c538752-e345-4f78-83b8-551935b4c6f7")
}
#[allow(dead_code)]
fn track_media_guid() -> Guid {
    guid("bf0a0344-f8a7-47f4-88cb-a63c7756ba9e")
}
fn timebase_form() -> Guid {
    guid("946739be-391a-4384-8785-38bda35f409a")
}

#[derive(Clone, Debug)]
struct Node {
    guid: Guid,
    offset: usize,
    size: usize,
    payload_offset: usize,
    payload_size: usize,
    form: Option<Guid>,
    children: Vec<Node>,
}

fn guid_at(data: &[u8], offset: usize) -> Option<Guid> {
    data.get(offset..offset + 16)?.try_into().ok()
}
fn u64_at(data: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        data.get(offset..offset + 8)?.try_into().ok()?,
    ))
}
fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
fn i64_at(data: &[u8], offset: usize) -> Option<i64> {
    Some(i64::from_le_bytes(
        data.get(offset..offset + 8)?.try_into().ok()?,
    ))
}
fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}
fn f64_at(data: &[u8], offset: usize) -> Option<f64> {
    Some(f64::from_le_bytes(
        data.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn parse_tree(data: &[u8]) -> Option<Node> {
    if data.len() < 40 {
        return None;
    }
    if guid_at(data, 0)? != riff_guid() {
        return None;
    }
    let mut root_size = u64_at(data, 16)? as usize;
    let root_form = guid_at(data, 24)?;
    if root_size < 40 || root_size > data.len() {
        if root_size >= 40 {
            return None;
        }
        root_size = data.len();
    }
    fn children(
        data: &[u8],
        start: usize,
        end: usize,
        depth: usize,
        budget: &mut usize,
    ) -> Option<Vec<Node>> {
        if depth > 64 {
            return None;
        }
        let mut nodes = Vec::new();
        let mut offset = start;
        while offset < end {
            if end - offset < 24 {
                if data[offset..end].iter().any(|b| *b != 0) {
                    return None;
                }
                break;
            }
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            let g = guid_at(data, offset)?;
            let size = u64_at(data, offset + 16)? as usize;
            let node_end = offset.checked_add(size)?;
            if size < 24 || node_end > end {
                return None;
            }
            let mut form = None;
            let mut kids = Vec::new();
            if g == list_guid() {
                if size < 40 {
                    return None;
                }
                form = Some(guid_at(data, offset + 24)?);
                kids = children(data, offset + 40, node_end, depth + 1, budget)?;
            }
            nodes.push(Node {
                guid: g,
                offset,
                size,
                payload_offset: offset + 24,
                payload_size: size - 24,
                form,
                children: kids,
            });
            offset = offset.checked_add((size + 7) & !7)?;
            if offset > end {
                return None;
            }
        }
        Some(nodes)
    }
    let mut budget = (root_size / 24).max(1);
    let kids = children(data, 40, root_size, 0, &mut budget)?;
    Some(Node {
        guid: riff_guid(),
        offset: 0,
        size: root_size,
        payload_offset: 24,
        payload_size: root_size - 24,
        form: Some(root_form),
        children: kids,
    })
}

fn walk<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    for c in &node.children {
        walk(c, out);
    }
}

fn resolve_meter(first: u16, second: u16) -> Option<(u16, u16)> {
    // Denominator-first is the documented convention; the legal-
    // denominator test disambiguates most non-4/4 meters by itself.
    if !(1..=32).contains(&first) || !(1..=32).contains(&second) {
        return None;
    }
    let legal = |v: u16| matches!(v, 1 | 2 | 4 | 8 | 16 | 32);
    match (legal(first), legal(second)) {
        (true, false) => Some((second, first)),
        (false, true) => Some((first, second)),
        (true, true) => Some((second, first)),
        _ => None,
    }
}

fn tempo_from_usec(usec: u32) -> f64 {
    let exact = 60_000_000.0 / usec as f64;
    for places in [0, 1, 2, 3] {
        let f = 10f64.powi(places);
        let candidate = (exact * f).round() / f;
        if candidate > 0.0 && (60_000_000.0 / candidate).round() as u32 == usec {
            return candidate;
        }
    }
    exact
}

fn first_utf16_audio_path(data: &[u8]) -> Option<String> {
    let exts = [
        ".wav", ".wave", ".aif", ".aiff", ".mp3", ".flac", ".ogg", ".wma", ".mid", ".midi",
    ];
    let mut best: Option<String> = None;
    for parity in 0..2 {
        let mut start = parity;
        while start + 2 <= data.len() {
            let mut end = start;
            let mut chars = String::new();
            while end + 2 <= data.len() {
                let code = u16_at(data, end)?;
                if code == 0 || !(0x20..=0x7e).contains(&code) {
                    break;
                }
                chars.push(code as u8 as char);
                end += 2;
            }
            if chars.len() >= 4
                && exts.iter().any(|e| chars.to_lowercase().ends_with(e))
                && best.as_ref().is_none_or(|b| chars.len() < b.len())
            {
                best = Some(chars);
            }
            start = if end > start { end + 2 } else { start + 2 };
        }
    }
    best
}

#[derive(Clone, Debug)]
pub struct LegacyEvent {
    pub position_beats: f64,
    pub length_beats: f64,
}

#[derive(Clone, Debug)]
pub struct LegacyTrack {
    pub media_path: Option<String>,
    pub events: Vec<LegacyEvent>,
    pub source_tempo_bpm: Option<f64>,
    pub source_beats: Option<f64>,
    pub one_shot: bool,
    pub root_note: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct LegacyProject {
    pub tempo_bpm: f64,
    pub time_sig_num: u16,
    pub time_sig_den: u16,
    pub sample_rate: Option<u32>,
    pub tracks: Vec<LegacyTrack>,
}

/// Parse the GUID-chunked legacy project layout into tempo, meter,
/// tracks and events. Returns None for unrecognised containers.
pub fn parse_legacy_project(data: &[u8]) -> Option<LegacyProject> {
    let root = parse_tree(data)?;
    let project = root.children.iter().find(|n| n.guid == project_guid())?;
    if project.payload_size < 48 {
        return None;
    }
    let p = project.payload_offset;
    let mut sample_rate = u32_at(data, p + 12)?;
    let mut tempo = f64_at(data, p + 24)?;
    let meter = resolve_meter(u16_at(data, p + 40)?, u16_at(data, p + 42)?);
    let (mut time_num, mut time_den) = meter.unwrap_or((4, 4));
    let mut ppq = u32_at(data, p + 44)? as i64;

    let mut all = Vec::new();
    walk(&root, &mut all);

    // Timebase record is authoritative for tempo (project record float
    // is a 120.0 template default in real files).
    if let Some(container) = all.iter().find(|n| n.form == Some(timebase_form())) {
        for leaf in &container.children {
            if leaf.form.is_some() || leaf.payload_size < 24 {
                continue;
            }
            let lp = leaf.payload_offset;
            let (Some(record), Some(t_ppq), Some(usec), Some(ma), Some(mb)) = (
                u32_at(data, lp),
                u32_at(data, lp + 4),
                u32_at(data, lp + 8),
                u16_at(data, lp + 16),
                u16_at(data, lp + 18),
            ) else {
                continue;
            };
            if record != 20 || !(1..=10_000_000).contains(&t_ppq) || usec == 0 {
                continue;
            }
            let t = tempo_from_usec(usec);
            if !(20.0..=400.0).contains(&t) {
                continue;
            }
            tempo = t;
            ppq = t_ppq as i64;
            if let Some((n, d)) = resolve_meter(ma, mb) {
                time_num = n;
                time_den = d;
            }
            break;
        }
    }

    if !(20.0..=400.0).contains(&tempo) || !(1..=10_000_000).contains(&ppq) {
        return None;
    }
    if ![
        8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000,
    ]
    .contains(&sample_rate)
    {
        sample_rate = 0;
    }

    let track_list = all.iter().find(|n| n.form == Some(track_list_form()))?;
    const MAX_TICKS: i64 = 24 * 60 * 400 * 24576;
    let mut tracks = Vec::new();
    for track in track_list
        .children
        .iter()
        .filter(|n| n.form == Some(track_form()))
    {
        let record = track
            .children
            .iter()
            .find(|n| n.guid == event_list_form() && n.form.is_none());
        let mut media_path =
            record.and_then(|r| first_utf16_audio_path(&data[r.payload_offset..r.offset + r.size]));
        let mut track_nodes = Vec::new();
        walk(track, &mut track_nodes);
        if media_path.is_none() {
            for node in &track_nodes {
                if node.form.is_none() {
                    media_path =
                        first_utf16_audio_path(&data[node.payload_offset..node.offset + node.size]);
                    if media_path.is_some() {
                        break;
                    }
                }
            }
        }
        // Cached source-loop metadata leaf: 8-byte header + 24-byte chunk.
        let (mut src_tempo, mut src_beats, mut one_shot, mut root_note) = (None, None, false, None);
        for node in &track_nodes {
            if node.guid != source_loop_guid() || node.form.is_some() || node.payload_size < 32 {
                continue;
            }
            let Some(record_bytes) = u32_at(data, node.payload_offset) else {
                continue;
            };
            if !(32..=node.payload_size as u32).contains(&record_bytes) {
                continue;
            }
            let c = node.payload_offset + 8;
            let (Some(flags), Some(root), Some(beats), Some(t)) = (
                u32_at(data, c),
                u16_at(data, c + 4),
                u32_at(data, c + 12),
                data.get(c + 20..c + 24)
                    .and_then(|b| b.try_into().ok())
                    .map(f32::from_le_bytes),
            ) else {
                continue;
            };
            if !(20.0..=400.0).contains(&(t as f64)) {
                continue;
            }
            src_tempo = Some(t as f64);
            if (1..=1_000_000).contains(&beats) {
                src_beats = Some(beats as f64);
            }
            one_shot = flags & 0x01 != 0;
            if flags & 0x02 != 0 && root <= 127 {
                root_note = Some(root as u8);
            }
            break;
        }
        let mut events = Vec::new();
        if let Some(event_list) = track
            .children
            .iter()
            .find(|n| n.form == Some(event_list_form()))
        {
            let mut ev_nodes = Vec::new();
            walk(event_list, &mut ev_nodes);
            for node in ev_nodes {
                if node.guid != event_guid() || node.form.is_some() || node.payload_size < 32 {
                    continue;
                }
                let (Some(position), Some(length)) = (
                    i64_at(data, node.payload_offset + 0x10),
                    i64_at(data, node.payload_offset + 0x18),
                ) else {
                    continue;
                };
                if length <= 0 || length > MAX_TICKS || position.abs() > MAX_TICKS {
                    continue;
                }
                events.push(LegacyEvent {
                    position_beats: position as f64 / ppq as f64,
                    length_beats: length as f64 / ppq as f64,
                });
            }
        }
        tracks.push(LegacyTrack {
            media_path,
            events,
            source_tempo_bpm: src_tempo,
            source_beats: src_beats,
            one_shot,
            root_note,
        });
    }
    if tracks.is_empty() {
        return None;
    }
    Some(LegacyProject {
        tempo_bpm: tempo,
        time_sig_num: time_num,
        time_sig_den: time_den,
        sample_rate: if sample_rate == 0 {
            None
        } else {
            Some(sample_rate)
        },
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_media_paths() {
        let mut data = vec![0u8; 64];
        data.extend(b"C:\\Loops\\drums.wav\0");
        data.extend([0xff; 8]);
        let utf16: Vec<u8> = "bass.mid"
            .encode_utf16()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        data.extend(utf16);
        let found = referenced_media(&data);
        assert!(found.iter().any(|s| s.ends_with("drums.wav")), "{found:?}");
        assert!(found.iter().any(|s| s.ends_with("bass.mid")), "{found:?}");
    }
}

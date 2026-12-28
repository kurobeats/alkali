# Roadmap — target: the original.0 build 237 feature parity

Feature freeze is the 4.0 feature set, not modern the original. Each milestone must
end with something playable.

## M0 — Skeleton (now)
- [x] Workspace, layering, clean-room rules
- [x] `core`: tempo map, key, loop types, paint model + tests
- [ ] CI quality gates: tests run in CI; fmt/clippy steps are advisory (`|| true`)

## M1 — It makes sound
- [x] WAV decode (16/24-bit, float), loop-metadata chunk parser/writer
- [x] WSOLA time-stretch + resample pitch-shift, loop-point crossfade
- [x] Offline render: painted loops -> stereo WAV via CLI (`alkali demo`)
- [x] Generated demo loops (drums/bass/chords) so it works with zero content

## M2 — It feels like the original
- [x] egui timeline: track headers, paint/erase/select tools, snap to beat
- [x] Explorer with in-tempo/in-key preview, loop-metadata info line, add-as-track
- [x] Real-time playback (cpal), loop region, mute/solo buttons + Z/X hotkeys, Space/Q/I/O transport
- [x] Project tempo/key controls; loops conform on render and live playback re-renders on tempo/key change
- [x] Save/load native project format (JSON, human-readable)

## M3 — The 4.0 feature list, part 1
- [x] Beat mapping v1: taktus tempo/beat detection, stretch to project tempo (adjustable beat map UI pending)
- [x] Envelopes: volume + pan (V/P, click points, equal-power pan); tempo (T) + key (K) envelopes, smooth fade shape helper, beat-map BPM nudge/half/double (tempo/key point values edited via project JSON)
- [x] Track FX: resonant lowpass, tempo-synced delay, Schroeder reverb
- [x] Shared reverb bus with per-track sends; chorus/flange/distortion/3-band EQ done
- [x] Ripple editing (Ctrl+L), track cloning, split (S) / join (J); alternate meters (2-7/4 grid)
- [x] One-shot / loop / beat-mapped track types (kind selector, one-shot ignores tempo/key)

## M4 — MIDI + plug-ins
- [x] MIDI import + piano roll view + built-in synth; event list + click step-recording
- [x] Built-in synth so MIDI tracks sound without plug-ins
- [x] CLAP hosting via clack-host + VST3 via vst3-host (scan/process); generic + native plug-in editors
- [x] Plug-in parameter automation (ParamValueEvent per envelope point in render)

## M5 — The 4.0 feature list, part 2
- [x] 5.1 render: per-track stems placed by surround X/Y, constant-power L/R/Ls/Rs + centre + LFE
- [x] Video render mux via ffmpeg (score against picture, render MP4)
- [x] Disc image render (.cue/.bin Red Book); burning is OS territory
- [x] Render formats: WAV + FLAC (flacenc) + MP3 320k (rusty_mp3), pure Rust + Ogg Opus (rusty-opus), ffprobe-verified
- [x] Legacy project import: structural Wave64 GUID parser ported from ACID2REAPER (MIT, attributed), verified against the real Hybrid.acd fixture; GUI + CLI import

## M6 — Agent-native + everywhere
- [x] CLI + feature-complete MCP server (stdio JSON-RPC 2.0: info, beatmap, convert, demo, render_legacy, scan_plugins, scan_plugin, import_legacy, list_midi_ports; errors, notifications, batches, version negotiation)
- WASM: dropped by request 2026-12-28; desktop app only
- [x] Releases: GitHub Actions matrix Linux/Windows/macOS + FreeBSD VM job on tag

## Explicitly out of scope
- DirectX plug-ins, ReWire, WMA/RM/PCA codecs, Yamaha OPT (dead formats;
  note them in docs, don't build them)
- Bundled commercial loop libraries

## Gaps mined from LoopCraft (storytold/loopcraft, MIT/Apache)
- [x] Undo/redo (Ctrl+Z/Y snapshots), autosave every 60s, markers (M), metronome click, reverse track
- [ ] Stems export and MIDI export UI/CLI wiring (`render_mix_stems` and `export_midi` helpers exist; no export trigger yet)
- [x] Generic + native plug-in editors, crash-isolated plug-in scanning (CLI subprocess), light/dark theme, clip gain, BWF render, convolution reverb
- [x] Sidechain ducking in the render mix
- [ ] Not yet in code: normalise / LUFS-normalise render (only peak + LUFS-approx report), freeze/consolidate, project zip packing, accessibility pass (text-size buttons only)

## Gaps mined from SoundCraft (storytold/soundcraft, MIT/Apache)
- [x] Phaser/ring-mod/auto-pan/phase-invert/DC-removal, AIFF render, peak + LUFS-approx report, TPDF dither helper, nudge (,/.), duplicate (Ctrl+D)
- [x] Equal-power crossfades at event edges, quantize/transpose step notes, playlists, VCA groups, delay compensation, BWF/RF64, punch region
- [x] Timecode ruler display, DLS soundfont rendering (used by `render-legacy`), per-track loop beats, automation/surround envelope editors, grid snap honoured
- [x] MusicXML export (`notes_to_musicxml`) and audio-to-MIDI (`audio_to_notes`) library implementations with tests
- [ ] Not yet wired to UI or CLI: MusicXML export, audio-to-MIDI, stems export, MIDI export

## Manual/video/UI audit (2026-12-28)
- [x] Menu bar (File/Edit/View/Insert/Tools/Options/Help), Mixer panel, track rename/colour/delete/reorder, Go To, chopper (1-beat clones), grid snap setting, surround keyframe data
- [ ] Audio recording UI (`alkali_engine::record` exists, no GUI hookup)
- [x] Live tempo/key re-render during playback, Explorer folder navigation, paste repeat, external MIDI port listing (midir), CI workflow
- [ ] Transport wiring for MIDI clock/MTC out (`send_clock`/`send_mtc` helpers exist in `alkali-midi`)
- [x] Drag-from-Explorer payload, trim keys [/], preferences window, video thumbnail extraction
- [x] Sidechain ducking, timecode ruler display, eframe 0.34 + egui_dock dock window
- [ ] Time selection, freeze, normalise peak/LUFS, project zip packing, MTC out UI
- [x] Accessibility text scaling (Larger/Normal text in Preferences)
- [ ] Publish HTML, CD burn tool detection
- [x] DLS soundfont rendering for MIDI tracks (fluidsynth-rs, wired into `render-legacy`)

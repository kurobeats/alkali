# Roadmap — target: the original.0 build 237 feature parity

Feature freeze is the 4.0 feature set, not modern the original. Each milestone must
end with something playable.

## M0 — Skeleton (now)
- [x] Workspace, layering, clean-room rules
- [x] `core`: tempo map, key, loop types, paint model + tests
- [x] CI quality gates: fmt, clippy (-D warnings) and tests all blocking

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
- [x] Disc image render (.cue/.bin Red Book); burning is OS territory
- [x] Render formats: WAV + FLAC (flacenc) + MP3 320k (rusty_mp3), pure Rust + Ogg Opus (rusty-opus), ffprobe-verified
- [x] Legacy project import: structural Wave64 GUID parser ported from ACID2REAPER (MIT, attributed), verified against the real Hybrid.acd fixture; GUI + CLI import

## M6 — Agent-native + everywhere
- [x] CLI + feature-complete MCP server (stdio JSON-RPC 2.0: info, beatmap, convert, demo, render_legacy, scan_plugins, scan_plugin, import_legacy, list_midi_ports; errors, notifications, batches, version negotiation)
- WASM: dropped by request 2026-12-28; desktop app only
- [x] Releases: GitHub Actions matrix Linux/Windows on tag (macOS/FreeBSD dropped 2026-12-28; macOS editor code still cross-compile-checked)

## M7 — ACID 4 parity hardening (in progress, 2026-12-28)
- [x] Event model v2: source offset/slip, fade in/out + smooth/sharp/hold curves, split preserves source offset, join; legacy tuple JSON still loads
- [x] Full project state persistence: variable `end_beat`, key root + major/minor, time-signature numerator/denominator, markers, tempo/key envelopes, grid snap, loop/punch, VCA gains, theme/timecode, editable project path; old JSON defaults still load
- [x] Bus tracks: Insert > Bus track, post-fader send routing via `bus_target`, per-bus FX chain/automation, create/mute/solo
- [x] 5.1 render applies per-track surround X envelope per frame
- [x] MIDI: per-track DLS/SF2 soundfont path; SMF parser preserves CC, pitch bend, program change, aftertouch, SysEx and full tempo map; event list shown in piano-roll panel
- [x] 24-bit WAV export (`write_wav24` + Render WAV 24-bit button)
- [x] Live tempo/key playback resumes at current beat (`play_buffer_from`) instead of restarting from zero
- [x] Keyboard/workflow: Ctrl+N/C/X/V event clipboard, F cycles fade curve, dynamic project-length snapping, 1..16 numerators + 1/2/4/8/16/32 denominators
- [x] Real-time streaming engine: rtrb ring to cpal callback, producer-thread block mixer, stateful fx/fx2/fx3 chains (block==whole verified); rendered-mix fallback when tempo-warp/sidechain/bus/conv/plugin processing active
- [x] VST3 instrument hosting (sample-offset note scheduling) + real-time MIDI input listener with per-track channel routing and recording into step notes
- [x] Piano-roll drag/velocity/resize editing, quantize/transpose/velocity ops
- [x] Real BPM tempo markers (piecewise beat<->seconds, render warp)
- [x] CD markers, cue-sheet export, cd-paranoia ripping
- [x] All original keyboard shortcuts (~97 actions) via rebindable bindings table, Preferences editor, conflict detection
- [x] Analysis/restoration (Audacity-style): spectrogram, spectrum, spectral attenuate, noise profile/reduction, click removal, clipping/silence/onset detection, generators, gated LUFS + true peak

## Explicitly out of scope
- DirectX plug-ins, ReWire, WMA/RM/PCA codecs, Yamaha OPT (dead formats;
  note them in docs, don't build them)
- Bundled commercial loop libraries
- CD burning (cue/disc image + ripping stay; burning is OS territory)
- Video functionality: video scoring track, frame-accurate preview, video
  mux/thumbnails (deferred — Alkali is an audio DAW; legacy ffmpeg helper
  paths remain optional and untested)

## Gaps mined from LoopCraft (storytold/loopcraft, MIT/Apache)
- [x] Undo/redo (Ctrl+Z/Y snapshots), autosave every 60s, markers (M), metronome click, reverse track
- [x] Stems export and MIDI export UI wiring (Stems / MIDI out buttons)
- [x] Generic + native plug-in editors, crash-isolated plug-in scanning (CLI subprocess), light/dark theme, clip gain, BWF render, convolution reverb
- [x] Sidechain ducking in the render mix
- [x] Normalise / LUFS-normalise render, freeze/consolidate, project zip packing (GUI buttons); accessibility text scaling

## Gaps mined from SoundCraft (storytold/soundcraft, MIT/Apache)
- [x] Phaser/ring-mod/auto-pan/phase-invert/DC-removal, AIFF render, peak + LUFS-approx report, TPDF dither helper, nudge (,/.), duplicate (Ctrl+D)
- [x] Equal-power crossfades at event edges, quantize/transpose step notes, playlists, VCA groups, delay compensation, BWF/RF64, punch region
- [x] Timecode ruler display, DLS soundfont rendering (used by `render-legacy`), per-track loop beats, automation/surround envelope editors, grid snap honoured
- [x] MusicXML export (`notes_to_musicxml`) and audio-to-MIDI (`audio_to_notes`) library implementations with tests
- [x] MusicXML export, audio-to-MIDI, stems export, MIDI export wired to GUI buttons

## Manual/video/UI audit (2026-12-28)
- [x] Menu bar (File/Edit/View/Insert/Tools/Options/Help), Mixer panel, track rename/colour/delete/reorder, Go To, chopper (1-beat clones), grid snap setting, surround keyframe data
- [x] Audio recording UI (Record 8 beats button)
- [x] Live tempo/key re-render during playback, Explorer folder navigation, paste repeat, external MIDI port listing (midir), CI workflow
- [x] Transport wiring for MIDI clock/MTC out (GUI buttons)
- [x] Drag-from-Explorer payload, trim keys [/], preferences window, video thumbnail extraction
- [x] Sidechain ducking, timecode ruler display, eframe 0.34 + egui_dock dock window
- [x] Time selection, freeze, normalise peak/LUFS, project zip packing, MTC out UI
- [x] Accessibility text scaling (Larger/Normal text in Preferences)
- [x] Publish HTML, CD burn tool detection
- [x] DLS soundfont rendering for MIDI tracks (fluidsynth-rs, wired into `render-legacy`)

## Depth batch (2026-12-28 evening)
- [x] Streaming graph complete: stateful buses/sidechain/convolution/metronome/punch/tempo markers/key-env/plugin inserts; offline fallback eliminated (dry track only if a plugin fails to open)
- [x] Live instrument audition (built-in synth + VST3/CLAP instrument), MIDI CC/bend capture, MTC/clock chase (cursor)
- [x] Recording: input device, arm/monitor, punch/overdub, takes, latency offset (UI still blocks during take)
- [x] Device settings: input/output/sample-rate/buffer selection, persisted
- [x] Non-WAV import: FLAC/MP3/AIFF/Ogg/Opus/AAC/ALAC via symphonia/claxon/rusty-opus
- [x] Native file dialogs (rfd), zip unpack + path rewrite, recent projects, templates, autosave recovery
- [x] Time signatures 1..99 / 1..32, beatmapper editor, plugin state/presets, surround XY keyframes + LFE env
- [x] release.yml aligned with CI (Linux+Windows)
- [ ] Hardware acceptance: real audio/MIDI devices, real CLAP/VST3 plugins, Windows GUI
- [ ] VST2
- [x] Native plug-in editor on Windows/macOS (CLAP + VST3; compile-verified, behaviour acceptance on real machines pending — see docs/testing.md)
- [x] Session-snapshot live edits during playback (block-boundary swap, crossfade, FX/insert state carried over)
- [x] Streaming plug-in latency compensation (per-track delay lines, metronome delayed)
- [x] Sync-chase transport: MIDI Start/Continue/Stop/SPP, clock + MTC chase

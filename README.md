<p align="center"><img src="assets/branding/wordmark.svg" alt="Alkali — loop-based music studio" width="640"></p>

# Alkali

Alkali is a loop-based digital audio workstation for the desktop, written
in pure Rust. Paint loops onto a timeline, change the project tempo and
key, and everything conforms in real time. It runs on Linux, Windows and
macOS.

Alkali is heavily inspired by Sony ACID Pro 4.0 (specifically version 4.0a),
and aims to recreate its loop-based workflow and interface as a native
cross-platform application. It is an independent project, not affiliated
with or endorsed by the original developers or rights holders.

## Arranging

- Paint, erase and select tools with beat snapping, drag-painting and
  right-click erase; event slip/offset, source-preserving split/join and
  smooth/sharp/hold fade curves
- Loop, one-shot, beat-mapped, MIDI and bus tracks, unlimited count
- Real-time tempo and key: rooted loops pitch-shift to the project key,
  drums stretch only; tempo and key envelopes warp and transpose the render
- Beat mapping for unlooped audio, with half/double and fine BPM adjustment
- Ripple editing, split/join, duplicate, paste-repeat, nudge, trim keys,
  chopper loop cloning, markers, loop region, punch region, time selection
- Track rename, colour, reorder, clone, playlists of alternate event sets,
  VCA groups, freeze/consolidate, ACID-style bus tracks with routed sends
- Variable project length, key root + major/minor, 1/1–99/32 time signatures,
  markers and full project-state save/load
- Undo/redo (100 deep), autosave, project save/load, project zip packing
  with referenced media

## Sound

- High-quality time-stretch and pitch-shift (timestretch-rs) with a WSOLA
  fallback; loop crossfading
- Built-in effects: filter, feedback delay, Schroeder and convolution
  reverb, chorus, flange, drive, 3-band EQ, phaser, ring modulator,
  auto-pan, phase invert, DC removal, clip gain, reverse
- Volume and pan envelopes with linear and smooth curves, equal-power
  pan law, surround placement with 5.1 render
- Sidechain ducking from any track, shared reverb bus with per-track sends
- Mixer window with channel strips, faders, mute/solo and bus sends
- Metronome, recording, live tempo/key changes during playback

## MIDI and instruments

- Standard MIDI File import, piano roll with step recording, event list,
  quantize and transpose
- Built-in synth so MIDI tracks sound immediately, plus per-track DLS/SF2
  soundfont rendering for sampled instruments; SMF import preserves CC,
  pitch bend, program changes, aftertouch, SysEx and full tempo map
- External MIDI ports, live MIDI input/recording with per-track routing,
  MIDI clock and MTC output
- Audio-to-MIDI pitch tracking, MusicXML score export, MIDI export

## Plug-ins

- CLAP hosting with parameter automation, generic parameter editor and
  native plug-in GUI embedding, delay compensation
- VST3 hosting including VST3 instrument rendering with sample-offset note
  scheduling
- Crash-isolated plug-in scanning, so a bad plug-in cannot take the
  session down

## Files and rendering

- Explorer with folder navigation, loop-metadata readout, and preview in
  project tempo and key before you commit; drag files to the timeline;
  native file dialogs and FLAC/MP3/Opus/AIFF/CAF decode via symphonia
- Legacy project import: tempo, meter, tracks, events and media recovered
  from old project files, including MIDI tracks and their soundfonts
- Render to 16/24-bit WAV, FLAC, MP3, Ogg Opus, AIFF, BWF, RF64, 5.1 WAV, stems,
  MIDI, MusicXML, disc image, and a publishable HTML page
- Peak and loudness reporting, peak and LUFS normalise renders, TPDF dither
- Loop metadata is read and written in WAV files, so loops carry their
  root note, beats, meter and tempo with them
- Analysis/restoration: spectrogram/spectrum, spectral attenuation, noise
  profile/reduction, click removal, clipping/silence/onset detection,
  generators, gated LUFS + true peak
- CD markers/cue sheets and cd-paranoia ripping

## Interface

- Menu bar, transport with time and measures.beats.ticks readouts,
  timecode ruler, alternate meters, dockable panels, light and dark themes
- Preferences, text scaling, full keyboard control: Space play, D tools,
  S split, J join, M marker, [ ] trim, Ctrl+Z undo, and more

## Command line

Alkali is also scriptable, with an MCP server for agent control:

```
alkali                                  # GUI
alkali demo [out.wav] [bpm] [key]       # generated demo arrangement
alkali info <file.wav>                  # format and loop metadata
alkali beatmap <file.wav>               # detect tempo and beats
alkali convert <in.wav> <out.flac|out.mp3|out.wav>
alkali scan-plugins                     # crash-isolated CLAP scan
alkali import-legacy <project-file>     # inspect a legacy project
alkali render-legacy <project-file> [out.wav]
alkali mcp                              # MCP stdio server
```

MCP tools: `info`, `beatmap`, `convert`, `demo`, `render_legacy`,
`scan_plugins`, `scan_plugin`, `import_legacy`, `list_midi_ports`.
Errors are JSON-RPC errors for protocol problems and `isError` results
for tool failures; notifications and batches are supported.

## Building

```
cargo run -p alkali
```

On Fedora, install `alsa-lib-devel` first for audio output. The workspace
is organised as small crates — `core`, `audiofile`, `stretch`, `engine`,
`midi`, `plugins`, `project` — under `crates/`, with the desktop app in
`apps/alkali`.

## Testing

Run the local quality gates (format check, clippy with warnings denied, and
workspace tests):

```
./scripts/verify.sh
```

Or run them individually:

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See [docs/testing.md](docs/testing.md) for the test layout, coverage commands,
fixtures, parser tests, CI matrix, and the manual acceptance checklist.

## Licence

GPL-3.0. See [LICENSE](LICENSE).

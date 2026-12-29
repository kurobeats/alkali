# Testing guide

This document covers the automated test suite, local quality gates, coverage,
fixtures, CI jobs, and the manual acceptance checks that still need real
hardware or third-party tools.

## Test layout and current counts

The workspace has **571 `#[test]` functions** in the current tree (counted
2026-12-29; 552 run by default and 19 slow tests are `#[ignore]`d)
split between unit tests beside the source and integration tests under each
crate's `tests/` directory. Recount with
`grep -rn '#\[test\]' crates apps --include='*.rs' | wc -l` or
`cargo test --workspace -- --list`.

| Package | Unit (`src/`) | Integration tests | Total |
| --- | ---: | --- | ---: |
| `alkali-core` | 5 | `crates/core/tests/core_contracts.rs` (19) | 24 |
| `alkali-audiofile` | `lib.rs` (4), `decode.rs` (7) | `analysis.rs` (10), `dsp.rs` (3), `encoders.rs` (9), `fuzz.rs` (3), `wav.rs` (16), `wav24.rs` (5) | 57 |
| `alkali-stretch` | 7 | `crates/stretch/tests/stretch_integration.rs` (26) | 33 |
| `alkali-engine` | 19 | `engine_integration.rs` (26), `new_features.rs` (13), `streaming.rs` (11) | 69 |
| `alkali-midi` | 5 | `audio.rs` (5), `fuzz.rs` (3), `input.rs` (4), `musicxml.rs` (8), `ports.rs` (1), `render.rs` (10), `smf.rs` (18), `soundfont.rs` (2) | 56 |
| `alkali-plugins` | `lib.rs` (1), `editor.rs` (6) | `discovery.rs` (5), `errors.rs` (6), `instrument.rs` (5), `instance.rs` (12) | 35 |
| `alkali-project` | 1 | `fuzz.rs` (3), `legacy_contracts.rs` (37) | 41 |
| `alkali-ui` | 0 | none | 0 |
| `alkali` (app) | `main.rs` (7), `gui.rs` (66), `gui_dialogs.rs` (12), `gui_explorer_full.rs` (5), `gui_ext.rs` (11), `gui_full_c.rs` (21), `gui_layout.rs` (8), `gui_parity.rs` (16), `gui_piano_step.rs` (12), `gui_prefs_wire.rs` (7), `gui_theme.rs` (4), `gui_brand.rs` (1), `click_audit_tests.rs` (47) | `cli.rs` (23), `mcp.rs` (14), `golden.rs` (2) | 256 |
| `xtask` | 0 | none | 0 |
| **Total** | **272** | **299** | **571** |

What the suites cover:

- `alkali-core`: tempo map, key/pitch shift rules, paint/snap helpers.
- `alkali-audiofile`: WAV PCM16/24/float decode, WAVE_FORMAT_EXTENSIBLE,
  loop-metadata (`acid`) chunk round-trip and clamping, seeded deterministic
  WAV fuzz/property tests, FLAC/MP3/Opus/AIFF/BWF/RF64 encoders, peak/LUFS
  helpers, TPDF dither.
- `alkali-stretch`: WSOLA time-stretch, resample/pitch-shift, HQ conform,
  loop crossfades.
- `alkali-engine`: effects (delay, lowpass, reverb, drive, EQ, chorus, flange,
  phaser, ring mod, auto-pan, invert, DC removal, convolution), sidechain,
  playback/record error paths.
- `alkali-midi`: MIDI, SMF parse edge cases, seeded deterministic SMF
  fuzz/property tests, built-in synth render, DLS soundfont rendering, MusicXML
  export, audio-to-MIDI, port listing, clock/MTC helpers.
- `alkali-plugins`: CLAP search-path rules, bundle discovery, missing/broken
  plug-in error paths.
- `alkali-project`: legacy Wave64/GUID project parser boundaries, media
  reference extraction, Hybrid fixture characterization.
- `alkali` app: CLI subcommands (`demo`, `info`, `beatmap`, `convert`,
  `import-legacy`, `render-legacy`, `scan-plugins`), MCP JSON-RPC protocol and
  tools, golden audio metrics/determinism (synthetic default; slow Hybrid
  opt-in), GUI render/normalise/freeze/export/zip/publish/keyboard/undo
  helpers.

## Local quality gates

Prerequisites: Rust stable. On Debian/Ubuntu install ALSA headers before
building or testing (`sudo apt-get install -y libasound2-dev`); on Fedora use
`sudo dnf install alsa-lib-devel`. Windows and macOS need no extra system
packages for the test suite.

Run every local gate with the helper script (format check, clippy with
warnings denied, workspace tests):

```sh
./scripts/verify.sh
```

The script runs these commands from the repository root and exits non-zero on
the first failure:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Useful targeted runs while developing:

```sh
cargo test -p alkali-core --test core_contracts
cargo test -p alkali-audiofile
cargo test -p alkali-stretch --test stretch_integration
cargo test -p alkali-engine --test engine_integration
cargo test -p alkali-midi
cargo test -p alkali-plugins
cargo test -p alkali-project --test legacy_contracts
cargo test -p alkali --test cli
cargo test -p alkali --test mcp
cargo test --workspace -- --nocapture
cargo test --workspace --release
```

`cargo test --workspace` is the blocking gate. It does not run `#[ignore]`d
tests; there is currently one `#[ignore]`d slow golden test
(`apps/alkali/tests/golden.rs`: `hybrid_fixture_golden_metrics`, two Hybrid
fixture renders, ~55 s debug). Run it explicitly with:

```sh
cargo test -p alkali --test golden -- --ignored --nocapture
```

## Coverage

CI runs a report-only, non-blocking coverage job on Ubuntu. Locally:

```sh
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov          # or use taiki-e/install-action in CI
cargo llvm-cov --workspace --all-targets --summary-only
cargo llvm-cov report --lcov --output-path lcov.info
cargo llvm-cov --workspace --all-targets --html
cargo llvm-cov clean --workspace
```

`--summary-only` prints per-file and total line coverage; `report --lcov`
reuses the last instrumented run to write `lcov.info`; `--html` writes
`target/llvm-cov/html/index.html`. The CI coverage job runs the summary and
LCOV commands and uploads `lcov.info` plus `coverage-summary.txt` as the
`coverage-report` artifact.

There is no coverage threshold yet: the job is informational so a coverage
tool regression cannot block merges. Measured baseline (2026-12-28, pre-M7 snapshot:
290 passed + 1 ignored): **67.53% lines (4337/6422), 65.30% functions
(414/634), 66.10% regions (6063/9173)**. Strongest crates: `core`/`stretch`
100% lines, `audiofile` 97.6%, `project` 96.3%, `main.rs` 92.3%, `mcp.rs`
88.1%, `engine` 88.9%, `midi` 82.0%. Lowest: `alkali-plugins` 23.0% (real
CLAP/VST3 host paths), `gui.rs` 42.3% (headless `App::ui` closures), `engine`
callback/`record` and `midi` port/clock/MTC hardware paths. Add
`--fail-under-lines <n>` once agreed (consider ~65% floor).

## Parser fuzz and property-style tests

There is **no cargo-fuzz target or `proptest`/`quickcheck` dependency** in the
workspace today, but deterministic, seeded fuzz/property suites are checked in
alongside the hand-written edge-case tests:

- `crates/audiofile/tests/fuzz.rs`: `read_wav` never panics on every prefix of
  five valid WAV variants, deterministic byte-flip mutations (250 per fixture),
  exhaustive single-byte corruption of the PCM16 and float32 fixtures, and 400
  random buffers with/without a RIFF/WAVE shell; `write_wav` -> `read_wav`
  round-trip property over 200 generated cases (channels, rates, fractional/
  negative beats, flags, reserved bytes, tempo tolerance); random garbage error
  path stays sensible.
- `crates/midi/tests/fuzz.rs`: `parse_smf` never panics on every prefix of a
  multi-track fixture, exhaustive single-byte corruption, 300 random buffers and
  seeded `MThd`/track bodies; 150 generated format 0/1 SMF round-trip cases
  asserting note order, timing, velocity/channel and tempo.
- `crates/project/tests/fuzz.rs`: `parse_legacy_project`, `extract_strings`
  and `referenced_media` never panic on every prefix of a synthetic two-track
  project, 300 deterministic mutations, exhaustive single-byte corruption, and
  300 random buffers; invariants cover tempo/meter/sample-rate whitelists,
  track/event finiteness, ASCII extraction and case-insensitive media dedupe.
- `crates/project/tests/legacy_contracts.rs`: wrong magic, empty/short files,
  truncated containers, malformed list headers, 64/65 nesting-depth boundary,
  invalid event lengths/positions, source-loop bad tempo/beats/root, UTF-16
  string extraction, case-insensitive media dedupe, deterministic fixture
  parse, idempotent `referenced_media`.
- `crates/audiofile/tests/wav.rs`: short/garbage/non-RIFF input, missing or
  truncated chunks, unsupported format/bits, zero channels, odd-size chunk
  padding, malformed `acid` chunks, loop-chunk flag/reserved/meter/root
  round-trips and clamping.
- `crates/midi/tests/smf.rs`: bad magic and short headers, invalid division,
  truncated tracks/events/VLQ, running status, velocity-zero note-off,
  overlapping notes, out-of-order notes.
- `crates/plugins/tests/discovery.rs`: `HOME`/`CLAP_PATH` isolation and
  nonexistent search paths.
- `crates/midi/tests/soundfont.rs`: empty and garbage soundfont bytes rejected.

Run the parser, fuzz and property suites directly:

```sh
cargo test -p alkali-audiofile --test fuzz
cargo test -p alkali-audiofile --test wav
cargo test -p alkali-midi --test fuzz
cargo test -p alkali-midi --test smf
cargo test -p alkali-project --test fuzz
cargo test -p alkali-project --test legacy_contracts
cargo test -p alkali-plugins
```

If cargo-fuzz is added later, the natural in-process targets are
`alkali_project::parse_legacy_project`, `alkali_audiofile::read_wav`,
`alkali_midi::parse_smf`, and `alkali_midi::render_soundfont`; keep the
checked-in deterministic fuzz tests and do not commit fuzz corpus/output.

## Golden audio tests and the Hybrid fixture

Audio tests are deterministic/invariant-based rather than checked-in binary
snapshots:

- `apps/alkali/tests/cli.rs`: `demo_renders_expected_durations_and_is_deterministic`
  checks duration, sample rate, stereo shape and bit-identical repeat renders.
- `apps/alkali/tests/cli.rs`: `beatmap_detects_click_tempos_and_beats_count`,
  `convert_writes_valid_wav_flac_and_mp3`.
- `crates/audiofile/tests/encoders.rs`: encoder magic/headers, Opus resampling,
  AIFF/BWF/RF64 structure, 5.1 WAV channel count.
- `crates/midi/tests/soundfont.rs`: `render_soundfont_renders_dls_fixture`
  loads the real DLS fixture and asserts exact frame count, finite samples and
  non-silence.
- `crates/engine/tests/engine_integration.rs` and
  `crates/stretch/tests/stretch_integration.rs`: deterministic tails, pitch
  preservation, bounded/finite output.

The fixture directory `tests/fixtures/hybrid/` contains:

| File | Role |
| --- | --- |
| `Hybrid.acd` | Real legacy project: 122 BPM, 4/4, 8 tracks, 246 events, 8 referenced media files |
| `DESIGNER DANCE TOOLS hPROMO 01.WAV`, `...02.WAV` | Audio loops (tracks 0/1) |
| `ELECTRONIC POINT-BLANK hPROMO 01.WAV` | Audio loop (track 4) |
| `PROTO TECHNO hPROMO 01.WAV` | Audio loop (track 5) |
| `METAROCK VISIONS hPROMO 01.WAV` | Audio loop (track 7) |
| `Hybrid Drums.mid`, `Hybrid Bass.mid`, `Hybrid Piano.mid` | MIDI tracks (2/3/6) |
| `LoFi Drum Kit.dls`, `Synth Bass 10.dls` | Soundfonts used by `render-legacy` for drum/bass MIDI tracks |

Fast fixture-backed tests:

```sh
cargo test -p alkali-project --test legacy_contracts hybrid_fixture
cargo test -p alkali-midi --test soundfont render_soundfont_renders_dls_fixture
cargo test -p alkali --test cli import_legacy_prints_fixture_metadata_and_track_list
cargo test -p alkali --test mcp import_legacy
```

Expected `import-legacy` output includes `122.00 BPM, 4/4, 8 tracks` and the
eight media names/event counts (29, 24, 34, 23, 3, 88, 4, 41).

The slow full-project render is intentionally **not** a default test (it
renders all eight tracks, including soundfont MIDI, to a multi-minute WAV).
It is checked by the ignored golden test above (synthetic golden metrics run
by default). Run it manually with:

```sh
cargo run --release -p alkali -- \
  render-legacy tests/fixtures/hybrid/Hybrid.acd /tmp/alkali-hybrid.wav
```

Expected: a printed `Rendered ...: 122 BPM, ... beats, ...s` line, no
`missing media` warnings, and a stereo 44.1 kHz WAV around 119.754 s long.
This is the opt-in "slow Hybrid" check referred to above; keep it out of the
default `cargo test` run.

## CI jobs

`.github/workflows/ci.yml` runs on push and pull requests:

| Job | Runner | What it runs | Blocking |
| --- | --- | --- | --- |
| `test` | `ubuntu-latest` | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`; installs `libasound2-dev`; rust-cache | Yes |
| `test-matrix` | `ubuntu-latest`, `windows-latest` | `cargo test --workspace`; Linux installs `libasound2-dev libxcb1-dev`; rust-cache; `fail-fast: false` | Yes |
| `coverage` | `ubuntu-latest` | installs `libasound2-dev` and `cargo-llvm-cov`; `cargo llvm-cov --workspace --all-targets --summary-only`, LCOV report, uploads `coverage-report` artifact | No (`continue-on-error`) |

The release workflow `.github/workflows/release.yml` is separate and triggers
on `v*` tags (or manual dispatch); it builds release binaries for Linux and
Windows only. macOS is compile-checked for the native plug-in editor (see
below) but has no release binary; FreeBSD is not built.

Local equivalents:

```sh
# Ubuntu quality gates
./scripts/verify.sh

# Cross-platform matrix substitute (run on each OS)
cargo test --workspace
```

## Manual acceptance checklist

Automation cannot cover real audio devices, GUIs, third-party plug-ins or
external tools. Run this checklist before tagging a release; note OS, build
commit and device/tool versions.

### Hardware and OS

- [ ] Linux (Ubuntu and Fedora): `cargo run -p alkali` opens the GUI and
      Space plays audible output; if silent, record the status-line message.
- [ ] Windows: release binary runs, GUI opens, Space plays the demo project.
- [ ] Audio output device selected by cpal works at 44.1 kHz (and at a
      non-44.1 kHz device rate if available); no crashes on headless/no-device
      boxes (playback reports an error instead).

### Audio, MIDI and recording

- [ ] `cargo run -p alkali -- demo /tmp/demo.wav` produces audible
      drums/bass/chords; `alkali info /tmp/demo.wav` prints format/duration.
- [ ] `alkali render-legacy tests/fixtures/hybrid/Hybrid.acd /tmp/hybrid.wav`
      completes and plays all eight tracks (DLS drum/bass soundfonts audible).
- [ ] Record: with an input device attached, click **Record 8 beats** in the
      GUI; `alkali-recorded.wav` is written, non-silent and correct length.
      Without an input device the status bar reports the error without
      crashing.
- [ ] External MIDI ports: **Preferences > List MIDI ports** (or MCP
      `list_midi_ports`) lists connected inputs/outputs.
- [ ] **MIDI clock** and **MTC out** toolbar buttons report the port used (or
      a clean error when no port exists).

### Live playback, recording and sync (added 2026-12-29)

These paths are unit-tested headlessly but have never run against real
hardware; they are the current acceptance frontier on Fedora.

- [ ] Live edits: while playing, paint/erase events, move FX sliders, change
      tempo/key and loop points; audio continues without restart, clicks or
      stuck tails (snapshot swap crossfades at a block boundary).
- [ ] Latency compensation: put a high-latency plug-in insert on one track
      and a click/loop on another; the two stay audibly aligned, metronome
      included.
- [ ] Recording: input selection, arm, monitor pass-through, punch in/out,
      overdub and take lanes; check the latency-offset setting against a
      clap/click recorded to the metronome. Note: recording still blocks the
      UI for the take duration.
- [ ] Live MIDI: controller notes audition the armed track's synth / CLAP /
      VST3 instrument while stopped, respect per-track channel/arm routing,
      and record with velocity and length while playing; unplug the
      controller mid-note and confirm no stuck notes.
- [ ] Sync chase: external MIDI clock Start/Continue/Stop and Song Position
      Pointer move the transport; MTC chase (25 fps assumed) lands within
      half a beat. Chase jumps rather than varispeed-nudging — note any
      audible lurch.
- [ ] Wayland session: main window runs native Wayland, file dialogs come
      from the XDG desktop portal, and a plug-in's native editor opens via
      XWayland (generic parameter editor is the fallback). Force X11 with
      `WINIT_UNIX_BACKEND=x11` to compare.

### Plug-ins

- [ ] `CLAP_PATH=/path/to/clap alkali scan-plugins` discovers valid bundles and
      does not crash on a broken/empty `.clap`; bad plug-ins appear as
      `skipped (crashed or failed)`.
- [ ] `alkali mcp` `scan_plugin` on a known-good CLAP bundle lists its plugin
      IDs/names.
- [ ] GUI: add/load a track with a real CLAP effect, open generic parameter
      editor and native GUI, hear/see parameter automation applied on render.
- [ ] VST3: host a real VST3 effect on the track and verify offline render
      differs from dry and remains finite.
- [ ] Crash isolation: a deliberately crashing plug-in does not take down the
      scan process.
- [ ] Native editors (added 2026-12-29, compile-verified only so far): on
      Windows and macOS, open a real CLAP and a real VST3 editor from the
      GUI; check embedding/floating fallback, resize, close, reopen and DPI
      scaling. A plug-in with no GUI reports a clean error, not a hang.
      Known limit: the Linux VST3 editor has no close detection in
      vst3-host and lives until exit.

### Video

Out of scope for the DAW focus. Do not spend manual acceptance time on video
mux/thumbnails; legacy ffmpeg helper paths remain untested and optional.

### CD / disc image

- [ ] **Disc image** writes `alkali-disc.bin` (44.1 kHz 16-bit stereo) and
      `alkali-disc.cue` with a valid Red Book track entry.
- [ ] **Burn CD** reports a found tool (`wodim`, `cdrecord`, `cdrdao`,
      `xorriso`) or a clear "no CD burning tool found" message; do not perform
      an actual burn in automated acceptance.

### Exports and project files

- [ ] GUI render buttons: WAV, FLAC, MP3, Opus, AIFF, BWF, RF64, 5.1 WAV,
      stems, MIDI, MusicXML, normalised WAV, publish HTML all write files and
      show status.
- [ ] Project save/load (Ctrl+S / Ctrl+O) round-trips tracks, tempo, events and
      envelopes; autosave writes `alkali-autosave.json`; Pack project zip
      creates `alkali-project.zip`.
- [ ] Legacy import in GUI and `cargo run -p alkali -- import-legacy
      tests/fixtures/hybrid/Hybrid.acd` show 122 BPM, 4/4, 8 tracks.

### GUI keyboard map

Reference: `docs/keyboard-map.md`. Verify the currently implemented bindings:

- [ ] Space play/stop; Esc stop; Q toggles loop; I/O set loop region.
- [ ] D cycles Paint/Erase/Select; F8 reports snap status; Ctrl+L toggles
      ripple editing.
- [ ] S splits selected event at playhead; J joins adjacent selected event;
      `[`/`]` trim; `,`/`.` nudge.
- [ ] V/P/A/U toggle volume/pan/automation/surround envelopes; T/K add
      tempo/key points; M adds/removes marker; Z/X mute/solo current track.
- [ ] Ctrl+Z undo, Ctrl+Y redo, Ctrl+Shift+V paste-repeat, Ctrl+D duplicate,
      Delete removes selected event.
- [ ] Menus File/Edit/View/Insert/Tools/Options/Help open; Preferences
      light/dark theme and text scaling apply; mixer/dock/timecode toggles work.

### Multi-platform release smoke

After a `v*` tag creates the release artifacts:

- [ ] **Linux**: download `alkali-ubuntu-latest`, run `./alkali demo
      /tmp/smoke.wav`, `./alkali info /tmp/smoke.wav`, and launch GUI.
- [ ] **Windows**: download `alkali-windows-latest`, run `alkali.exe demo
      %TEMP%\smoke.wav`, `alkali.exe info %TEMP%\smoke.wav`, launch GUI.
- [ ] All artifacts include only the expected binary (no fixtures or
      `reference/` content).

## Sign-off checklist

Record this in the release note or PR:

- [ ] `./scripts/verify.sh` passes on a clean Linux checkout.
- [ ] CI `test`, `test-matrix` (Linux + Windows) and `coverage` are green;
      the `coverage` job uploaded `coverage-report`.
- [ ] Hybrid fixture tests pass (`legacy_contracts`, `soundfont`, CLI/MCP
      import) and the manual Hybrid render completes without missing media.
- [ ] Manual acceptance items above checked or explicitly waived with reason.
- [ ] Release workflow YAML unchanged and release artifacts smoke-tested on
      every supported OS.
- [ ] Tester: name / date / commit:
      ________________________________________________

## Known automation gaps

- Interactive GUI behaviour (mouse painting, menus, dock layout, native
  plug-in windows, visual rendering) is only covered by unit helpers; it needs
  a human or desktop automation pass.
- Real audio output/input devices, sample-rate mismatch playback, recording
  and hardware loopback are not available in CI; engine tests only cover error
  paths and offline DSP.
- External MIDI hardware, MIDI clock/MTC delivery and port enumeration depend
  on host devices.
- Third-party CLAP/VST3 plug-ins and crash-isolation against a hostile plugin
  are not bundled; tests use missing/invalid paths and synthetic bundles.
- `ffmpeg`/`ffprobe` and CD burning tools (`wodim`, `cdrecord`, `cdrdao`,
  `xorriso`) are external and not installed in CI; disc-image burning and the
  tool-detection button are manual checks. Video functionality is out of scope.
- macOS native-editor code is cross-compile-checked only; no macOS runner or
  release binary exists, so editor behaviour there is manual acceptance.
- Deterministic parser fuzz suites exist; no coverage threshold is enforced yet.

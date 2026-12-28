# Spec notes — the original.0 (build 237)

Behavioural spec gathered from public sources (reviewer's guide, new-features
overview, reviews). This is the parity target. Verify details against the
original as a black box; do not copy code or assets.

## Core model
- Unlimited audio + MIDI tracks. One loop per track; paint events on a
  beat grid. Pick, paint, play.
- Project has tempo (BPM), key (root + major/minor), time signature
  (alternate signatures 1/1–99/32 in 4.0).
- Track types: **Loop** (follows tempo+key), **One-shot** (plays as-is),
  **BeatMapped** (long file with beat map, follows tempo+key),
  **MIDI**, **Bus**, **Video**.
- loop-tagged WAV loop-metadata chunk fields: type flags, root note, beat count,
  meter numerator/denominator, original tempo. Root note only — major/minor
  is not stored.

## 4.0 headline features
- Plug-in FX automation envelopes (track/bus/assignable FX)
- VST Instrument support (not VST effects — that's later versions)
- ASIO + Classic Wave/WDM drivers; low-latency monitoring
- 5.1 surround mixing with surround panner
- Bus tracks: master, auxiliary, effects buses
- Loop cloning; alternate time signatures
- MIDI: piano roll, event list, step recording, quantize, external routing,
  DLS soft synth
- Envelope fade types: smooth, sharp, hold
- Improved beat-mapped time-stretch; Explorer multi-preview in sync
- Hotkeys for track mute/solo; customizable track defaults
- Video scoring track; WMA/WMV import; MPEG-1/2 render
- CD ripping and burning; 16/24-bit audio
- Render: WAV, MP3, WMA, RM, AIF, PCA, AVI

## Editing behaviours to match
- Painting a loop repeats it on beat boundaries; events snap to grid.
- Overlap = crossfade. Slip/trim event edges; split at cursor (S).
- Tempo/key changes are timeline markers; loops re-stretch live.
- Previewing a loop in Explorer plays it at project tempo/key, in sync.
- Ripple editing moves later events when inserting/deleting.

## Open questions (black-box checks)
- Exact stretch algorithm character (slicing vs WSOLA vs phase vocoder) and
  its artifacts at extreme ratios — match *feel*, not code.
- `.acd` project format structure (own saved files only).
- Default keyboard map of build 237 (document from help file / manual).
- Surround panner law and LFE handling.

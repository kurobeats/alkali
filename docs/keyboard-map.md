# Keyboard map — from the owner's the original manual

Source: the original 4.0 user manual (4.0c, 2003), supplied by
the project owner, kept in gitignored `reference/`. Facts transcribed for
clean-room reimplementation; no manual text or artwork copied into code.

Key bindings to match (muscle memory is the product):
- Ctrl+N / Ctrl+Shift+N new (bypass properties), Ctrl+O open, Ctrl+S save,
  Alt+Enter project properties, Ctrl+F4 close
- Alt+0 track view, Alt+1 Explorer, Alt+2 Clip editor, Alt+3 Mixer,
  Alt+4 Video, Alt+5 Audio Plug-In, Alt+6 Track Properties,
  Alt+7 Surround Panner, Alt+8 Soft Synth Properties
- Space start/stop, Esc stop, Q looped playback, Shift+Space play from
  start, Ctrl+Space play from cursor, Enter pause, Ctrl+R record,
  W / Ctrl+Home go to start, Ctrl+End go to end, PgUp/PgDn skip
- Home/End loop region ends, Ctrl+G go to (measures/beats/ticks),
  Shift+G go to (absolute time), Ctrl+Left/Right markers,
  Ctrl+Alt+Left/Right event edit points
- Loop region: I/O in/out during playback, ' double, ; halve,
  ,/. shift, Backspace restore past regions, Shift+Q select region
- Events: Ctrl+Z undo, Ctrl+Shift+Z redo, Ctrl+X/C/V cut/copy/paste,
  Ctrl+B paste repeat, Ctrl+Shift+V paste insert, Delete delete,
  S split, J join, F fades, Ctrl+M render to new track, Ctrl+T trim
- Numpad +/- pitch semitone, Ctrl+numpad +/- octave, Shift+numpad +/-
  4 semitones, numpad 4/6 nudge event 1px, numpad /* gain
- Track view: Ctrl+L ripple, F8 snapping, Ctrl+F8 snap mode,
  Ctrl+D Draw tool, D/Shift+D cycle tools, M marker, H time marker,
  C command marker, T tempo marker, K key marker, Shift+T tempo+key,
  Shift+K time signature, R region, P/V pan/volume envelopes,
  Shift+P/Shift+V insert/remove envelopes, E FX automation, U bus tracks
- Track list: Z mute, X solo, Delete delete track, arrows move selection
- View: Up/Down zoom time, Ctrl+Up/Down zoom large, Shift+Up/Down
  track height; wheel zoom, Shift+wheel h-scroll, Ctrl+wheel v-scroll
- MIDI: F7 generate MTC, Ctrl+F7 trigger, Shift+F7 MIDI Clock,
  Alt+F7 real-time MIDI, Ctrl+Alt+F7 panic

Implemented so far in M2 GUI: Ctrl+S save, Ctrl+O load, D cycle tool,
Delete delete selection, F8 recognised (snap always on for now).

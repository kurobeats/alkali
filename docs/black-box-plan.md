# Black-box reference plan — owner's the original.0 build 237 installer

The project owner has their own copy of the original installer
(build 237 installer, 2004). That makes this a proper clean-room
build: run the original, observe behaviour, reimplement from observation.

## Rules
- Run it, screenshot it, save projects with it, render audio with it.
- Do NOT decompile, disassemble, or extract/copy its code, icons, sounds
  or loop content into BeatPaint.
- Files it *creates* (`.acd` projects we save, WAV renders, loop-tagged loops
  we tag ourselves) are fair game for interop research.
- Keep the installer out of the public repo. Reference material lives in
  `reference/` locally, gitignored.

## Setup options
1. **Owner's machine (simplest):** install on Windows / Wine on Fedora,
   send screenshots + saved test projects.
2. **This VM:** Ubuntu 24.04, no Wine yet. `sudo apt install wine` then run
   the installer in a prefix. the original is a 2002–2004 Win32 app; Wine usually
   handles that era well. Audio out is the risky part; rendering to WAV
   does not need working audio.
3. **VM with period Windows:** most faithful, heaviest. Only if Wine fails.

## Reference captures to make first
- [ ] Main window at default layout, empty project (screenshots, 1x and 2x)
- [ ] Every menu opened (File/Edit/View/Insert/Options/Tools/Help)
- [ ] Track header anatomy; track properties dialog (loop/one-shot/beat-mapped)
- [ ] Explorer window; loop preview behaviour
- [ ] Beat mapping wizard, step by step, on a known song file
- [ ] Keyboard shortcuts list from Help (transcribe, don't copy the file)
- [ ] Render dialog: formats, options, loop-tagged export settings
- [ ] Surround panner window; mixer/bus view; piano roll; event list

## Behaviour tests (save the projects + renders as fixtures)
- [ ] Paint an 8-beat loop at 120 BPM, render at 90/120/150 BPM:
      measure stretch artifacts and loop-point behaviour
- [ ] Key change markers: render a bass loop through A -> C -> G
- [ ] Crossfade shape when events overlap (render, inspect waveform)
- [ ] Envelope fade curves: smooth/sharp/hold (render DC/constant tone)
- [ ] Tempo marker mid-project: how painted events re-flow
- [ ] One-shot vs loop vs beat-mapped on the same file
- [ ] Save minimal projects (1 track, 1 event) and diff `.acd` files as
      features are added — interop from our own files

## What we need from the owner
- The installer file (upload to workspace, stays out of git)
- Any loop libraries / `.acd` projects of theirs they want supported
- Whether it still activates/runs on their current machine

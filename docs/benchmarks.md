# Benchmarks

Measured with `scripts/bench.py` (release build). Each figure is CPU time (user + system) per second of audio, as
a percentage of one core, with the test sources' own cost (`audiotestsrc`, measured alone) subtracted. Neither
side includes the Opus encoders or WebRTC, which cost the same either way.

- **acousticmultimixer:** one element, a `queue` and `fakesink` per output.
- **matrix:** SpatialAudioServer's `matrix` engine's mixing: `audiointerleave` → `tee` → per listener
  `queue` → `audiomixmatrix` (2 × N gains, 1e-9 for "off") → `fakesink`.
- Participants on a 5 m grid with different facings (gains and pans all differ), outdoor distance model.
- **Quiet:** a sine at −80 dB, as decoded comfort noise: real audio to mix. **Silent (GAP):** buffers flagged GAP,
  which aggregators skip.

## 2026-12-20: inputs with a cone, their own range and no gate (#12)

Same machine, live (real time, 20 s), 32 participants, `room=small-room`, acousticmultimixer only
(`scripts/bench.py --live --seconds 20 --ours-only --props room=small-room [--sources 8 [--cones]]`). The 8 sources
are extra inputs among the participants, always playing a tone, nobody listening from them; with `--cones`, each
has `cone-inner=90 cone-outer=220 cone-outer-gain=0.3 cone-outer-cutoff=3000 max-range=150 silence-threshold=-150`.

| case | no sources | 8 sources | 8 sources with cones, 150 m, no gate |
|---|---|---|---|
| 32 talking | 69.9 % | 83.2 % | 82.4 % |
| 3 talking, 29 quiet | 22.9 % | 43.5 % | 40.6 % |
| 3 talking, 29 silent (GAP) | 20.5 % | 44.9 % | 36.6 % |

8 sources that never stop cost about 13–24 % of a core, about what 8 more talkers do (they are heard by all 32).
The cone, the longer range and the gate being off cost nothing measurable: the differences between the last two
columns are within a run's noise (the cone adds a gain and a cut-off per path, computed when something moves).

## 2026-11-28: the silence gate (#2)

Same machine, live (real time, 20 s), 32 participants, `room=small-room`, acousticmultimixer only. "Quiet" voices
(−80 dB) are below the gate's −50 dBFS threshold:

| case | gate on (default) | gate off (`silence-threshold=-150`) |
|---|---|---|
| 32 talking | 59.4 % | 58.4 % |
| 3 talking, 29 quiet | 23.3 % | 61.2 % |
| 3 talking, 29 silent (GAP) | 23.2 % | 21.3 % |

Quiet voices now cost what silent (GAP) ones do; the gate's own check (one sum of squares per input buffer) does
not show.

## 2026-11-19: step 5 (late reverb)

Same machine and settings, as fast as possible, 32 participants, 30 s, acousticmultimixer only:

| case | `small-room`, `reverb-level=-60` (step 4) | `small-room` | `cave` |
|---|---|---|---|
| 32 talking | 54.1 % | 63.6 % | 63.4 % |
| 3 talking, 29 quiet | 55.4 % | 64.5 % | 59.2 % |
| 3 talking, 29 silent (GAP) | 22.2 % | 23.1 % | 23.5 % |

A delay network per voice costs about +9 % of a core at 32 voices, whatever the room's size (the cave's quiet
figure had noisy sources: 12 % alone against 5–6 % in the other runs).

## 2026-11-18: step 4 (early reflections)

Same machine and settings (defaults: `head`, air 0.1), as fast as possible, 32 participants, 30 s, acousticmultimixer
only:

| case | `outdoor` | `small-room` (per column) | `small-room` (final) | `cave` (per column) |
|---|---|---|---|---|
| 32 talking | 47.3 % | 71.9 % | 58.4 % | 71.4 % |
| 3 talking, 29 quiet | 47.5 % | 74.9 % | 55.5 % | 74.3 % |
| 3 talking, 29 silent (GAP) | 22.3 % | 25.4 % | 25.7 % | 24.9 % |

The preset makes no difference (the taps are read once per speaker); mixing the reflections a listener at a time
(left and right columns together) instead of a column at a time cut the extra cost from +25 % to +10 %.

## 2026-11-18: step 3 (head model and air absorption)

Same machine. As fast as possible, 32 participants, 30 s, acousticmultimixer only (`--ours-only --props …`):

| case | `pan`, no air | `pan` (air on) | `head` (first version) | `head` (final) |
|---|---|---|---|---|
| 32 talking | 24.3 % | 101.2 % | 102.7 % | 44.4 % |
| 3 talking, 29 quiet | 23.6 % | 103.1 % | 101.5 % | 47.1 % |
| 3 talking, 29 silent (GAP) | 18.0 % | 26.3 % | 26.0 % | 21.6 % |

Any delay or filter on a path takes it off the plain-gain loop, so `pan` with air absorption costs as much as
`head`. The final version loops across each frame's ears with the delays' offsets worked out once per buffer.

Live, 32 participants, 20 s, defaults (`head`, air 0.1):

| case | sources alone | acousticmultimixer | matrix |
|---|---|---|---|
| 32 talking | 13.4 % | 51.5 % | 28.3 % |
| 3 talking, 29 quiet | 12.8 % | 47.1 % | 30.7 % |
| 3 talking, 29 silent (GAP) | 9.6 % | 22.3 % | 27.0 % |

## 2026-11-18: step 2 (stereo, distance and pan)

Machine: Intel Pentium Silver N6005 (4 cores, 2.0 GHz), Ubuntu 26.04, GStreamer 1.28.2, Rust 1.100.

32 participants, live (real time, 20 s):

| case | sources alone | acousticmultimixer | matrix |
|---|---|---|---|
| 32 talking | 13.3 % | 21.0 % | 28.5 % |
| 3 talking, 29 quiet | 14.1 % | 20.8 % | 30.5 % |
| 3 talking, 29 silent (GAP) | 10.1 % | 22.0 % | 25.7 % |

32 participants, as fast as possible (60 s of audio):

| case | sources alone | acousticmultimixer | matrix |
|---|---|---|---|
| 32 talking | 6.8 % | 23.5 % | 30.2 % |
| 3 talking, 29 quiet | 5.8 % | 24.7 % | 31.0 % |
| 3 talking, 29 silent (GAP) | 1.6 % | 18.3 % | 29.1 % |

Where the time goes (as fast as possible, 3 talking, 29 GAP, sources subtracted):

| pipeline | CPU |
|---|---|
| plain `audiomixer`, 32 inputs, one output | 7.1 % |
| acousticmultimixer, one output linked | 9.3 % |
| acousticmultimixer, 32 outputs, no queues (`fakesink async=false`) | 11.3 % |
| acousticmultimixer, 32 outputs, a queue each | 18.3 % |

The mixing itself is now a small part: the cost barely changes between 3 and 32 talking. Most of it is GStreamer's
work per buffer: the aggregator taking 32 inputs (as much as a plain `audiomixer`), and pushing 32 outputs through
their queues (which every per-listener design has; SpatialAudioServer has one per encoder anyway).

## 2026-11-18: step 1 (the template)

10 minutes of audio, 3 participants, as fast as possible, sources included: renegotiating (option a) 7.6 s of
user CPU; fixed width (option b) at width 3: 7.7 s, 32: 9.6 s, 256: 25.4 s. The template's inner loop visited
every output channel for every sample; step 2's loop visits only the listeners who hear each input.

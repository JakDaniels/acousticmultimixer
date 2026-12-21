# Changelog

What changed in each release.

## Unreleased

## 0.5.0 (2026-12-21)

- For inputs that are not voices (loudspeakers, music: SpatialAudioServer's audio sources), three new `sink_%u` pad
  properties: a direction cone (`cone-inner`, `cone-outer`, `cone-outer-gain`, `cone-outer-cutoff`), using the pad's
  facing; with the room's reflections and reverb fed the cone's average level, so one facing away is still heard
  through the room. Its own distance curve (`reference-distance`, `rolloff`, `max-range`; -1 = the element's). Its
  own `silence-threshold` (-150 = never gated; -200 = the element's). Unset, everything sounds as before.

## 0.4.0 (2026-11-29)

- `air-absorption` defaults to the room's own value (-1): 0.6 dB/m outdoors, 0.15 in a room (was 0.1 everywhere), so
  walking away from voices outdoors dulls them as distance does; `room-parameters` shows the value in effect. It now
  affects only the direct sound: a room's reverb from its dimensions loses treble to real air (0.1) whatever it is.

## 0.3.0 (2026-11-28)

- A silence gate skips voices that are not talking, so the cost follows the talkers (3 talking and 29 idle: 23 % of
  a core instead of 61 %): `silence-threshold` (dBFS RMS, default −50; −150 turns it off) and `silence-hold`
  (default 0.8 s; a voice's room tail is always waited for, so its echoes and reverb die away). The comfort noise of
  idle microphones is no longer heard.

## 0.2.0 (2026-11-27)

- Every value of a room preset can be overridden while people talk (`reflection-delays`, `reflection-levels`,
  `wall-cutoff`, `reverb-decay`, `reverb-treble-decay`, `reverb-size`, `room-falloff`, `reflection-spread`,
  `reflection-diffusion`, `near-floor`), and `room-parameters` shows the values in effect; changing the room no
  longer cuts the reflections and reverb already sounding.
- A room can be described instead of tuned: its size (`room-width`, `room-depth`, `room-height`), what its walls,
  floor and ceiling are made of (`wall-material` …, or numbers in `wall-absorption` …) and what is in it
  (`room-contents`) give its reflections, cutoff and reverb (overrides still win); outdoors with a size is a room.

## 0.1.0 (2026-11-19)

- First version: a mix-minus mixer (every output hears all the other inputs), based on gst-plugins-rs's
  `minus1mixer`, with a fixed number of participants (`max-participants`) so that joining and leaving never
  renegotiates.
- Stereo outputs, with each voice's level from its distance to the listener and its pan from the direction
  (SpatialAudioServer's distance models and pan), set through pad properties (position, orientation, a separate
  listening pose, gain, mute, per-listener trims); changes ramp over one buffer, so moving does not click.
- Direction by a head model (`direction-model=head`, the default): the far ear hears a voice up to 0.66 ms later,
  quieter and duller; `direction-model=pan` keeps the stereo pan. Distant voices lose high frequencies
  (`air-absorption`), and voices behind the listener are duller in both ears (`rear-shadow`), so front and back
  sound different.
- Rooms (`room`: `outdoor`, the default, `tiny-room`, `small-room`, `big-room`, `hall`, `long-hall`, `cave`,
  `cathedral`): each voice gets the early reflections of that kind of space, the later ones heard more from all
  around and relatively louder the further away it is.
- Late reverb in every room but `outdoor`: each voice gets a decaying tail (its own delay network, so nobody hears
  their own), falling with distance like the reflections; `reverb-level` turns it up, down or off. Reflections
  now fall with distance faster than before (three quarters of the direct sound's rate in dB, not half), and
  closer than `near-distance` (2 m) the room sound is turned down, so a voice right next to you stands out.
- Voices fade out smoothly over the last quarter of the range (`taper`, 0.75) instead of cutting off at
  `max-range`.
- Fixed: mixing slowed down many times over (stuttering) once voices fell to exact silence after speaking, as the
  filters decayed into denormal numbers; they are now flushed to zero while mixing.

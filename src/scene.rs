// Copyright 2026 Simon Annetts/Jak Daniels
// SPDX-License-Identifier: MPL-2.0

//! The participants and their settings, shared between the pads (whose properties write it, from any thread) and
//! the mixer (which turns it into gains once per output buffer, when something changed). The lock around it is
//! only held to read or write settings, never while mixing.

use std::collections::BTreeMap;

use crate::dimensions::{Derived, RoomDimensions};
use crate::rooms::{RoomOverrides, RoomParams};
use crate::spatial::{
    Acoustics, Cone, DistanceParams, Orientation, ears, render, silence_mean_square,
};

/// An input's own distance curve: each value, when set (`Some`), takes the place of the element's. The model and
/// the taper stay the element's, so an input given a longer range keeps the room's curve, stretched.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Range {
    pub reference: Option<f64>,
    pub rolloff: Option<f64>,
    pub max_range: Option<f64>,
}

impl Range {
    pub fn apply(&self, params: &DistanceParams) -> DistanceParams {
        DistanceParams {
            reference: self.reference.unwrap_or(params.reference),
            rolloff: self.rolloff.unwrap_or(params.rolloff),
            max_range: self.max_range.unwrap_or(params.max_range),
            ..*params
        }
    }
}

/// The room's share of a voice closer than `near` (1 at and beyond it; `near` 0 = always 1), turned down 6 dB per
/// halving of the distance until `floor` (`rooms::NEAR_FLOOR` unless overridden).
fn nearness(distance: f64, near: f64, floor: f64) -> f64 {
    if distance < near {
        distance.max(floor).min(near) / near
    } else {
        1.0
    }
}

/// Largest gain (and per-listener trim) accepted: +20 dB.
pub const MAX_GAIN: f64 = 10.0;

#[derive(Debug, Clone)]
pub struct Participant {
    /// Has a sink pad.
    pub active: bool,
    /// Its output is linked, so it is worth mixing.
    pub listening: bool,
    /// Joined, or started listening, since the gains were last computed: its paths start at their values
    /// instead of ramping from silence.
    pub fresh: bool,

    /// Has a position; without one, the voice is heard centred at full volume.
    pub positioned: bool,
    pub position: [f64; 3],
    pub orientation: Orientation,

    /// Hears from its own pose (below) instead of the speaking one.
    pub listener_separate: bool,
    pub listener_position: [f64; 3],
    pub listener_orientation: Orientation,

    /// Applies to everyone hearing this voice.
    pub gain: f64,
    pub mute: bool,
    /// As a listener: a gain per speaker (pad number), on top of everything else.
    pub trims: BTreeMap<u32, f64>,

    /// How the voice's level depends on the direction it is heard from (the default: the same in every direction).
    pub cone: Cone,
    /// Its own distance curve, where set.
    pub range: Range,
    /// Its own silence gate threshold (dBFS RMS; `SILENCE_OFF` or below: never gated); `None`: the element's.
    pub silence_threshold: Option<f64>,
}

impl Default for Participant {
    fn default() -> Self {
        Participant {
            active: false,
            listening: false,
            fresh: false,
            positioned: false,
            position: [0.0; 3],
            orientation: Orientation::default(),
            listener_separate: false,
            listener_position: [0.0; 3],
            listener_orientation: Orientation::default(),
            gain: 1.0,
            mute: false,
            trims: BTreeMap::new(),
            cone: Cone::default(),
            range: Range::default(),
            silence_threshold: None,
        }
    }
}

impl Participant {
    fn speaker(&self) -> Option<[f64; 3]> {
        self.positioned.then_some(self.position)
    }

    fn listener(&self) -> Option<([f64; 3], Orientation)> {
        if self.listener_separate {
            Some((self.listener_position, self.listener_orientation))
        } else {
            self.positioned.then_some((self.position, self.orientation))
        }
    }
}

#[derive(Debug)]
pub struct Scene {
    pub participants: Vec<Participant>,
    pub params: DistanceParams,
    pub acoustics: Acoustics,
    /// What the room properties change from `acoustics.room`'s preset.
    pub room_overrides: RoomOverrides,
    /// The room's size and surfaces, which (when given) take the place of the preset's values.
    pub room_dimensions: RoomDimensions,
    /// Something changed since the gains were last computed.
    pub dirty: bool,
}

impl Scene {
    pub fn new(max_participants: usize) -> Self {
        Scene {
            participants: vec![Participant::default(); max_participants],
            params: DistanceParams::default(),
            acoustics: Acoustics::default(),
            room_overrides: RoomOverrides::default(),
            room_dimensions: RoomDimensions::default(),
            dirty: true,
        }
    }

    /// What the room's dimensions give, if it has them. Their reverb loses treble to real air
    /// (`PHYSICAL_AIR_ABSORPTION`), whatever `air-absorption` does to the direct sound.
    pub fn derived(&self) -> Option<Derived> {
        self.room_dimensions.derive(
            self.params.reference,
            crate::spatial::PHYSICAL_AIR_ABSORPTION,
        )
    }

    /// The direct sound's air absorption in effect: `air-absorption` when set, else the room's own: outdoors
    /// (no room: outdoor without dimensions) `OUTDOOR_AIR_ABSORPTION`, otherwise `INDOOR_AIR_ABSORPTION`.
    pub fn air_absorption(&self) -> f64 {
        if self.acoustics.air_absorption >= 0.0 {
            self.acoustics.air_absorption
        } else if self.acoustics.room == crate::rooms::Room::Outdoor
            && !self.room_dimensions.given()
        {
            crate::spatial::OUTDOOR_AIR_ABSORPTION
        } else {
            crate::spatial::INDOOR_AIR_ABSORPTION
        }
    }

    /// The room's values in effect: the overrides, else what its dimensions give, else its preset's.
    pub fn room(&self) -> RoomParams {
        self.acoustics
            .room
            .params(&self.room_overrides, self.derived().as_ref())
    }

    /// Number of output channels: two per participant.
    pub fn width(&self) -> usize {
        2 * self.participants.len()
    }

    pub fn join(&mut self, n: usize) {
        self.participants[n] = Participant {
            active: true,
            fresh: true,
            ..Participant::default()
        };
        self.dirty = true;
    }

    pub fn leave(&mut self, n: usize) {
        self.participants[n] = Participant::default();
        // A later participant given the same number must not inherit what others set for this one.
        for p in &mut self.participants {
            p.trims.remove(&(n as u32));
        }
        self.dirty = true;
    }

    pub fn set_listening(&mut self, n: usize, listening: bool) {
        let p = &mut self.participants[n];
        if p.active && p.listening != listening {
            p.listening = listening;
            p.fresh |= listening;
            self.dirty = true;
        }
    }

    /// Writes every path into `paths` (one row per speaker of `width()` values, listener l's ears at 2l and 2l + 1)
    /// and returns the participants that are fresh (clearing the flag).
    pub fn compute(&mut self, paths: &mut PathTable) -> Vec<usize> {
        let width = self.width();
        assert_eq!(paths.gain.len(), self.participants.len() * width);
        paths.clear();
        let room = self.room();
        let reflecting = room.reflects();
        paths.reverb = self.acoustics.reverb_factor() as f32;
        let acoustics = crate::spatial::Acoustics {
            air_absorption: self.air_absorption(),
            ..self.acoustics
        };
        let silence = self.acoustics.silence_mean_square();
        paths.silence.resize(self.participants.len(), 0.0);
        paths.silence_hold = self.acoustics.silence_hold;

        for (s, speaker) in self.participants.iter().enumerate() {
            paths.silence[s] = speaker
                .silence_threshold
                .map_or(silence, silence_mean_square);
            if !speaker.active || speaker.mute || speaker.gain <= 0.0 {
                continue;
            }
            let params = speaker.range.apply(&self.params);
            let directional = !speaker.cone.everywhere();
            let average = speaker.cone.average();
            for (l, listener) in self.participants.iter().enumerate() {
                if l == s || !listener.active || !listener.listening {
                    continue;
                }
                let trim = listener.trims.get(&(s as u32)).copied().unwrap_or(1.0);
                if trim <= 0.0 {
                    continue;
                }
                let positioned = speaker.speaker().is_some() && listener.listener().is_some();
                let mut r = render(speaker.speaker(), listener.listener(), &params);
                // The direct sound by the direction the listener is in from the voice; the room by the average.
                let (cone, cone_cutoff) =
                    match (directional, speaker.speaker(), listener.listener()) {
                        (true, Some(from), Some((to, _))) => {
                            let angle = Cone::angle(speaker.orientation, from, to);
                            (speaker.cone.gain(angle), speaker.cone.cutoff(angle))
                        }
                        _ => (1.0, f64::INFINITY),
                    };
                // Reflections and reverb fall off with distance at three quarters of the direct sound's rate (in
                // dB), so the further away a voice is, the more of it is the room, yet it still fades; close up,
                // the room gives way to the voice.
                let near = if positioned {
                    nearness(r.distance, self.acoustics.near_distance, room.near_floor)
                } else {
                    1.0
                };
                let reflected = r.gain.powf(room.falloff) * near * speaker.gain * trim * average;
                r.gain *= speaker.gain * trim;
                for (ear, e) in ears(&r, &acoustics).into_iter().enumerate() {
                    let i = s * width + 2 * l + ear;
                    paths.gain[i] = (e.gain * cone) as f32;
                    paths.delay[i] = e.delay as f32;
                    paths.cutoff[i] = e.cutoff.min(cone_cutoff) as f32;
                    if reflecting && r.gain > 0.0 {
                        // The directional part follows this ear's share of the direct sound; the diffuse part is
                        // the same in both ears.
                        paths.reflect[i] = (reflected * e.gain / r.gain) as f32;
                        paths.diffuse[i] = reflected as f32;
                    }
                }
            }
        }

        paths.room = room;
        self.dirty = false;
        let mut fresh = vec![];
        for (n, p) in self.participants.iter_mut().enumerate() {
            if p.fresh {
                p.fresh = false;
                fresh.push(n);
            }
        }
        fresh
    }
}

/// Every path's ears, one row per speaker of `Scene::width()` values: the direct sound's gain, delay (seconds) and
/// low-pass cut-off (Hz; infinite = none), and the levels of the room's reflections (`reflect` for the part heard
/// from the voice's direction, `diffuse` for the part heard from all around, with the late reverb), with the room
/// they are for and its reverb's level (1 = the preset's, 0 = none).
#[derive(Debug, Clone)]
pub struct PathTable {
    pub gain: Vec<f32>,
    pub delay: Vec<f32>,
    pub cutoff: Vec<f32>,
    pub reflect: Vec<f32>,
    pub diffuse: Vec<f32>,
    pub room: RoomParams,
    pub reverb: f32,
    /// The silence gate: each speaker's threshold as a mean square (0 = none), and the hold (s).
    pub silence: Vec<f32>,
    pub silence_hold: f64,
}

impl PathTable {
    pub fn new(len: usize) -> Self {
        PathTable {
            gain: vec![0.0; len],
            delay: vec![0.0; len],
            cutoff: vec![f32::INFINITY; len],
            reflect: vec![0.0; len],
            diffuse: vec![0.0; len],
            room: RoomParams::default(),
            reverb: 1.0,
            silence: vec![],
            silence_hold: 0.0,
        }
    }

    fn clear(&mut self) {
        self.gain.fill(0.0);
        self.delay.fill(0.0);
        self.cutoff.fill(f32::INFINITY);
        self.reflect.fill(0.0);
        self.diffuse.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rooms::Room;

    fn pair(paths: &PathTable, width: usize, s: usize, l: usize) -> (f32, f32) {
        (
            paths.gain[s * width + 2 * l],
            paths.gain[s * width + 2 * l + 1],
        )
    }

    #[test]
    fn mix_minus_trims_mute_and_listening() {
        let mut scene = Scene::new(4);
        for n in 0..3 {
            scene.join(n);
            scene.set_listening(n, true);
        }
        let width = scene.width();
        let mut gains = PathTable::new(4 * width);
        assert_eq!(scene.compute(&mut gains), [0, 1, 2]);

        // Nobody hears themselves; unpositioned is centred, full volume.
        assert_eq!(pair(&gains, width, 0, 0), (0.0, 0.0));
        assert_eq!(pair(&gains, width, 0, 1), (1.0, 1.0));
        assert_eq!(pair(&gains, width, 1, 2), (1.0, 1.0));
        // Participant 3 has not joined.
        assert_eq!(pair(&gains, width, 0, 3), (0.0, 0.0));

        scene.participants[1].trims.insert(0, 0.5);
        scene.participants[2].mute = true;
        scene.participants[0].gain = 2.0;
        scene.set_listening(1, false);
        assert!(scene.compute(&mut gains).is_empty());
        assert_eq!(pair(&gains, width, 0, 1), (0.0, 0.0)); // not listening
        assert_eq!(pair(&gains, width, 0, 2), (2.0, 2.0)); // gain
        assert_eq!(pair(&gains, width, 2, 0), (0.0, 0.0)); // muted

        scene.set_listening(1, true);
        assert_eq!(scene.compute(&mut gains), [1]);
        assert_eq!(pair(&gains, width, 0, 1), (1.0, 1.0)); // 2 × 0.5

        // Leaving clears what others set for that number.
        scene.leave(0);
        assert!(!scene.participants[1].trims.contains_key(&0));
    }

    #[test]
    fn air_absorption_is_the_room_s_unless_set() {
        use crate::spatial::{INDOOR_AIR_ABSORPTION, OUTDOOR_AIR_ABSORPTION};
        let mut scene = Scene::new(2);
        assert_eq!(scene.air_absorption(), OUTDOOR_AIR_ABSORPTION); // outdoor, the default
        scene.acoustics.room = Room::Hall;
        assert_eq!(scene.air_absorption(), INDOOR_AIR_ABSORPTION);
        scene.acoustics.room = Room::Outdoor;
        scene.room_dimensions.size = [12.0, 10.0, 4.0]; // outdoor with a size is a room
        assert_eq!(scene.air_absorption(), INDOOR_AIR_ABSORPTION);
        scene.acoustics.air_absorption = 0.0;
        assert_eq!(scene.air_absorption(), 0.0); // set: whatever the room
    }

    #[test]
    fn a_room_s_reverb_from_its_dimensions_does_not_follow_air_absorption() {
        let mut scene = Scene::new(2);
        scene.room_dimensions.size = [30.0, 20.0, 12.0];
        let before = scene.room().reverb.unwrap();
        scene.acoustics.air_absorption = 0.7;
        let after = scene.room().reverb.unwrap();
        assert_eq!(before.treble_decay_s, after.treble_decay_s);
    }

    #[test]
    fn positions() {
        let mut scene = Scene::new(2);
        scene.acoustics.direction = crate::spatial::DirectionModel::Pan;
        scene.acoustics.air_absorption = 0.0;
        for n in 0..2 {
            scene.join(n);
            scene.set_listening(n, true);
            scene.participants[n].positioned = true;
        }
        // 1 is 4 m to the left of 0 (who faces +x).
        scene.participants[1].position = [0.0, 4.0, 0.0];
        let width = scene.width();
        let mut gains = PathTable::new(2 * width);
        scene.compute(&mut gains);
        assert_eq!(pair(&gains, width, 1, 0), (0.5, 0.0));

        // 0 listens from elsewhere: right next to 1, facing −x, so 1 is on their right.
        let p = &mut scene.participants[0];
        p.listener_separate = true;
        p.listener_position = [0.0, 3.0, 0.0];
        p.listener_orientation.yaw = 180.0;
        scene.compute(&mut gains);
        let (l, r) = pair(&gains, width, 1, 0);
        assert!(l.abs() < 1e-6 && (r - 1.0).abs() < 1e-6, "{l} {r}");
    }

    #[test]
    fn reflections_fall_off_at_three_quarters_of_the_rate() {
        let mut scene = Scene::new(2);
        scene.acoustics.direction = crate::spatial::DirectionModel::Pan;
        scene.acoustics.air_absorption = 0.0;
        for n in 0..2 {
            scene.join(n);
            scene.set_listening(n, true);
            scene.participants[n].positioned = true;
        }
        let width = scene.width();
        let mut paths = PathTable::new(2 * width);
        // Outdoors: none.
        scene.participants[1].position = [8.0, 0.0, 0.0];
        scene.compute(&mut paths);
        assert!(
            paths
                .reflect
                .iter()
                .chain(&paths.diffuse)
                .all(|&v| v == 0.0)
        );
        // 8 m away in a hall: the direct sound is 12 dB down (outdoor curve), the reflections 9 dB.
        scene.acoustics.room = Room::Hall;
        scene.compute(&mut paths);
        assert_eq!(
            paths.room,
            Room::Hall.params(&RoomOverrides::default(), None)
        );
        let i = width; // speaker 1, listener 0's left ear
        assert!((paths.gain[i] - 0.25).abs() < 1e-6);
        let room = 0.25f32.powf(0.75);
        assert!((paths.diffuse[i] - room).abs() < 1e-6 && (paths.reflect[i] - room).abs() < 1e-6);
        // To the left: the directional part follows the ears (silent on the right with a pan), the diffuse not.
        scene.participants[1].position = [0.0, 8.0, 0.0];
        scene.compute(&mut paths);
        assert!((paths.reflect[i] - room).abs() < 1e-6 && paths.reflect[i + 1].abs() < 1e-6);
        assert!((paths.diffuse[i + 1] - room).abs() < 1e-6);

        // Inside the near distance (2 m) the voice stays at full volume and the room is turned down: half at 1 m, a
        // quarter at 0.5 m and closer.
        for (x, share) in [(2.0, 1.0), (1.0, 0.5), (0.5, 0.25), (0.0, 0.25)] {
            scene.participants[1].position = [x, 0.0, 0.0];
            scene.compute(&mut paths);
            assert!((paths.gain[i] - 1.0).abs() < 1e-6, "{x}");
            assert!((paths.diffuse[i] - share).abs() < 1e-6, "{x}");
        }
        // From 4 m: half at 2 m; 0: never.
        scene.participants[1].position = [2.0, 0.0, 0.0];
        scene.acoustics.near_distance = 4.0;
        scene.compute(&mut paths);
        assert!((paths.diffuse[i] - 0.5).abs() < 1e-6);
        scene.participants[1].position = [0.5, 0.0, 0.0];
        scene.acoustics.near_distance = 0.0;
        scene.compute(&mut paths);
        assert!((paths.diffuse[i] - 1.0).abs() < 1e-6);

        // Overridden: the room falling as fast as the voice, and the near turn-down going on to 0.25 m.
        scene.room_overrides.falloff = Some(1.0);
        scene.participants[1].position = [8.0, 0.0, 0.0];
        scene.compute(&mut paths);
        assert!((paths.diffuse[i] - 0.25).abs() < 1e-6);
        scene.room_overrides.near_floor = Some(0.25);
        scene.acoustics.near_distance = 2.0;
        scene.participants[1].position = [0.25, 0.0, 0.0];
        scene.compute(&mut paths);
        assert!((paths.diffuse[i] - 0.125).abs() < 1e-6);
    }

    /// Speaker 0 at the origin facing +x, listeners 1 (in front, 4 m) and 2 (behind, 4 m), each facing the speaker,
    /// so that the listener's side of each path is the same and only the cone differs.
    fn facing_scene() -> Scene {
        let mut scene = Scene::new(3);
        scene.acoustics.direction = crate::spatial::DirectionModel::Pan;
        scene.acoustics.air_absorption = 0.0;
        for n in 0..3 {
            scene.join(n);
            scene.set_listening(n, true);
            scene.participants[n].positioned = true;
        }
        scene.participants[1].position = [4.0, 0.0, 0.0];
        scene.participants[1].orientation.yaw = 180.0;
        scene.participants[2].position = [-4.0, 0.0, 0.0];
        scene
    }

    #[test]
    fn a_cone_shapes_the_direct_sound_by_where_the_listener_is() {
        let mut scene = facing_scene();
        let width = scene.width();
        let mut paths = PathTable::new(3 * width);
        scene.compute(&mut paths);
        let front = pair(&paths, width, 0, 1);
        assert_eq!(
            front,
            pair(&paths, width, 0, 2),
            "no cone: the same all round"
        );

        scene.participants[0].cone = Cone {
            inner: 90.0,
            outer: 180.0,
            outer_gain: 0.25,
            outer_cutoff: 1000.0,
        };
        scene.dirty = true;
        scene.compute(&mut paths);
        assert_eq!(pair(&paths, width, 0, 1), front);
        let behind = pair(&paths, width, 0, 2);
        assert!(
            (behind.0 - front.0 * 0.25).abs() < 1e-6,
            "{behind:?} {front:?}"
        );
        assert!(paths.cutoff[2 * 2] > 999.0 && paths.cutoff[2 * 2] < 1001.0); // listener 2's left ear: the outer cut-off
        assert!(paths.cutoff[2].is_infinite()); // listener 1, in front: none

        // Turned round, it is the other way about.
        scene.participants[0].orientation.yaw = 180.0;
        scene.dirty = true;
        scene.compute(&mut paths);
        assert_eq!(pair(&paths, width, 0, 2), front);
    }

    #[test]
    fn a_voice_facing_away_is_still_heard_through_the_room_by_its_average_level() {
        let mut scene = facing_scene();
        scene.acoustics.room = Room::Hall;
        let width = scene.width();
        let mut paths = PathTable::new(3 * width);
        scene.compute(&mut paths);
        let everywhere = paths.diffuse[2 * 2];
        assert!(everywhere > 0.0);

        // Heard only in front: nothing direct behind, but the room has half its energy (a hemisphere).
        scene.participants[0].cone = Cone {
            inner: 180.0,
            outer: 180.0,
            outer_gain: 0.0,
            outer_cutoff: crate::spatial::NO_CUTOFF,
        };
        scene.dirty = true;
        scene.compute(&mut paths);
        assert_eq!(pair(&paths, width, 0, 2), (0.0, 0.0));
        let ratio = paths.diffuse[2 * 2] / everywhere;
        assert!((ratio - 0.5f32.sqrt()).abs() < 0.01, "{ratio}");
        assert!(paths.reflect[2 * 2] > 0.0);
    }

    #[test]
    fn an_input_s_own_range_takes_the_place_of_the_element_s() {
        let mut scene = facing_scene();
        scene.participants[2].position = [-100.0, 0.0, 0.0]; // beyond the element's 60 m
        let width = scene.width();
        let mut paths = PathTable::new(3 * width);
        scene.compute(&mut paths);
        assert_eq!(pair(&paths, width, 0, 2), (0.0, 0.0));
        let near = pair(&paths, width, 0, 1);

        // A range of 200 m, the curve stretched with it: heard at 100 m, as loud at 4 m × 200/60 as before at 4 m.
        let k = 200.0 / 60.0;
        scene.participants[0].range = Range {
            reference: Some(2.0 * k),
            rolloff: None,
            max_range: Some(200.0),
        };
        scene.participants[1].position = [4.0 * k, 0.0, 0.0];
        scene.dirty = true;
        scene.compute(&mut paths);
        assert!(pair(&paths, width, 0, 2).0 > 0.0);
        let stretched = pair(&paths, width, 0, 1);
        assert!(
            (stretched.0 - near.0).abs() < 1e-6,
            "{stretched:?} {near:?}"
        );

        // And a shorter one: silent at 4 × k m, while another voice there is still heard.
        scene.participants[0].range.max_range = Some(10.0);
        scene.participants[0].range.reference = None;
        scene.dirty = true;
        scene.compute(&mut paths);
        assert_eq!(pair(&paths, width, 0, 1), (0.0, 0.0));
    }

    #[test]
    fn an_input_may_have_its_own_silence_gate() {
        let mut scene = facing_scene();
        scene.participants[1].silence_threshold = Some(crate::spatial::SILENCE_OFF);
        scene.participants[2].silence_threshold = Some(-40.0);
        let width = scene.width();
        let mut paths = PathTable::new(3 * width);
        scene.compute(&mut paths);
        assert_eq!(paths.silence[0], scene.acoustics.silence_mean_square()); // the element's
        assert_eq!(paths.silence[1], 0.0); // never gated
        assert!((paths.silence[2] - 1e-4).abs() < 1e-9);
    }
}

//! Gaze from the pupil position (gaze_source "pupil"; a test). The eye server publishes, next to its gaze, each eye's
//! pupil centre in the eye camera's picture (estimate_extra 0/1 for the left eye, 2/3 for the right). Its
//! self-calibration (SteamOS 0.5.8 on) keeps re-solving a rotation and gain that it applies to the gaze, which moves
//! the gaze several degrees at a time; it does not move the pupil pair. The panel's eye fit maps each eye's pair to
//! that eye's direction (an affine map, config.rs pupil_*), and each re-center sets that eye's centre for the wear.
//!
//! The gaze sent is the combined one: the mean of both eyes' mapped directions. Each eye's direction is used while its
//! pair is fresh (FRESH_S), the eye is not shut (the core's own decision, which goes by the eye camera too where the
//! eye server's openness is stuck at 0), and it is inside the fit's range (RANGE_MARGIN_DEG); two eyes further apart
//! than EYES_APART_DEG are both left out (one of them is wrong). One eye missing: the other plus the last known
//! difference between them. Both missing: the last gaze held for HOLD_S, then the eye
//! server's gaze shifted by the last known difference between it and the pupil gaze (with the eyeball source and both
//! eyes frozen, after FROZEN_HOLD_S, it goes on from the gaze as last sent and follows the eye server's movement from
//! there, that offset fading over VALVE_ANCHOR_S; with gaze_source "pupil" by the eye cameras, step_pupils, first the eye
//! server's own pupils, and its gaze corrected for how that difference changes over the view). Every change of where it comes from eases over BLEND_S from the gaze
//! as it was, so nothing jumps.

use crate::config::{GazeSource, Settings};

/// A pupil pair counts as fresh while it last changed at most this long ago (s). The eye server repeats its last
/// estimate while it has no new one (an eye it lost, a blink), and a repeated pair is not where the eye looks now.
pub const FRESH_S: f64 = 0.1;
/// The eye fit's dots are this far to the sides and up and down (degrees, gaze_fit.h kSideDeg / kUpDownDeg)...
const FIT_YAW_DEG: f32 = 20.0;
const FIT_PITCH_DEG: f32 = 15.0;
/// ...and a mapped eye more than this beyond them is not used (degrees): the map is a straight line fitted there.
pub const RANGE_MARGIN_DEG: f32 = 15.0;
/// Both eyes' directions further apart than this (degrees) are not used: the eyes look about the same way (4° apart
/// for a dot 0.9 m away, up to about 17° with each eye's straight-line map at the side dots), so one of the two is
/// wrong (the pairs while the headset is being put on read 40° and more apart). Intentional cross-eye gets the eye
/// server's gaze then.
pub const EYES_APART_DEG: f32 = 20.0;
/// Both eyes missing: the last combined gaze is held this long (s), then the eye server's gaze takes over.
pub const HOLD_S: f64 = 0.3;
/// A change of where the gaze comes from eases over this long (s) from the gaze as it was.
pub const BLEND_S: f64 = 0.25;
/// The differences that bridge a missing eye (left - right) and both (eye server - pupil) are smoothed over this (s).
pub const DIFF_TAU_S: f64 = 1.0;
/// The log line for a change of source is at most one per this long (s); the changes in between are counted in it.
pub const LOG_CHANGE_S: f64 = 5.0;
/// ...and the shares of the time come once per this long (s).
pub const LOG_SHARES_S: f64 = 60.0;
/// The eyeball source: two eyes too far apart leave the hold for the eye server's gaze only once they have been apart
/// for this many samples in a row (a one-sample blip of one eye stays in the hold).
pub const APART_SAMPLES: u32 = 3;
/// ...and its (eye server - gaze) difference is not learnt while an eye moves fast (a saccade: the eye server leads the
/// eyeball gaze by a fraction of a second there, and learning that would pull the shifted eye server back towards
/// where the eye was), nor while the two differ by more than this beyond the difference learnt (degrees), for up to
/// VALVE_MINUS_FREEZE_S (s; longer, it is a real change of the eye server's and is learnt).
pub const VALVE_MINUS_FREEZE_DEG: f32 = 3.0;
pub const VALVE_MINUS_FREEZE_S: f64 = 0.5;
/// When the eye server's gaze takes over because both eyes are frozen (the eyeball source, after FROZEN_HOLD_S), it goes
/// on from the gaze as last sent and follows the eye server's movement from there: the offset between the two at that
/// moment is added and fades linearly to nothing over this long (s), leaving the eye server's gaze shifted as before.
/// The shifted eye server's gaze is a difference learnt over seconds and can sit several degrees from where the eye just
/// looked, so the change jumps less (replayed figures in the changelog and the commit). Longer (3 s, or kept while it
/// lasts) carried the last gaze's own error and made the worst stretches worse. Two eyes too far apart and both eyes
/// missing are not anchored (see combine).
pub const VALVE_ANCHOR_S: f64 = 1.0;
/// The eyeball source with both eyes frozen: the last gaze from an eye is held this long (s, since it was last given)
/// before the eye server's takes over (short stretches, a squint of a moment, keep where the eye was). Longer holds (0.6,
/// 1 s) carried a gaze that had already drifted and made the longer stretches worse on the same replays.
pub const FROZEN_HOLD_S: f64 = 0.3;
/// gaze_source "pupil" (step_pupils): with both pupils missing the eye server's gaze takes over shifted by the difference
/// learnt last, as always, and moved on by how that difference changes over the view. (The eye server's self-calibration
/// can leave its gaze turned about straight ahead, so the difference learnt at one place is wrong at another.) How much
/// it changes per degree is learnt from the shift's own error: with a pupil seen, how far the shift is off, against how
/// far the eye server's gaze has gone from where the shift was learnt. The shift is about a second old (DIFF_TAU_S), so a
/// sudden change between the two gazes (the headset moving, the slip correction stepping) is in the shift a second
/// later, as before, and gets into the slopes only with that second's samples; a straight line with a mean of its own
/// kept most of such a change for tens of seconds. (Replayed with made-up steps of 5 and 10 degrees: from 5 s after one
/// the typical error was within half a degree of that without a step, and learning nothing for a second or two after a
/// step came out no better.) Least squares, fading over this long (s) of samples with the pupils seen (a time without
/// them doesn't fade it, only how much of it is used: TURN_OLD_S)...
pub const TURN_TAU_S: f64 = 30.0;
/// ...with the slopes pulled towards none (the shift alone) by this much (degrees^2 s: as much as two seconds of looking
/// 10 degrees from where the shift was learnt), so a gaze that hardly moved while learning gives no slopes. (Replayed
/// with the pupils taken away at dots, 15-60 s and a pull of 100-300 come out about the same.)
pub const TURN_PULL: f64 = 200.0;
/// ...and at most this many degrees are added for each degree from where the shift was learnt: what a gaze turned by 40
/// degrees needs (2 sin 20)...
pub const TURN_SLOPE_MAX: f64 = 0.7;
/// ...and at most this many in all, however far away that is. (Replayed with the pupils taken away, up to 34 were added,
/// and where it was over 25 it always brought the gaze closer; with at most 30 that place was 2 degrees further off, and
/// with at most 20 two of the recordings got worse as a whole. So this only stops what no recording has shown to be
/// right.)
pub const TURN_MOST_DEG: f64 = 35.0;
/// It is used in full until it is this old (s: the mean age of the samples it was learnt from, so a glimpse of the pupils
/// doesn't make an old one new). In the recordings (at most 12 minutes in one go) slopes learnt minutes before fitted
/// about as well as new ones, and weakening them sooner made the gaze worse on the whole...
pub const TURN_OLD_S: f64 = 600.0;
/// ...and then less and less, until at this age (s) only the shift is left, which is all there was before the turn was
/// learnt. A stopgap towards that safe side, not a measured time: no recording is long enough to tell how good a turn
/// this old still is, and one from an hour before should not be used in full. The journal says how far off the two were
/// whenever the pupils come back (Back), to set both times by. (The shift itself has no age, as before: easing it back
/// to none would give back all of the eye server's own error, which can be large.)
pub const TURN_GONE_S: f64 = 1800.0;
/// The journal's comparison when the pupils come back (Back): only after at least this long (s) without them (shorter
/// times come many in an hour, and the recordings have those)...
pub const BACK_LEAST_S: f64 = 10.0;
/// ...and as the medians of this long (s) from the first sample with a pupil and both eyes open: in the few such moments
/// of the recordings the first sample alone was up to 8 degrees off what the next second said (an eyelid still opening),
/// the median of half a second within about 1.5...
pub const BACK_S: f64 = 0.5;
/// ...waiting at most this long (s) for them both to be open...
pub const BACK_WAIT_S: f64 = 3.0;
/// ...and with at least this many samples to go by.
const BACK_SAMPLES: usize = 20;
/// A sample counts at most this long (s) for it. With more than this between two samples, the wait for the eye server's
/// own pupils (step_pupils) starts over too.
const TURN_DT_MAX_S: f64 = 0.1;
/// Samples missing for longer than this (s: the headset taken off, or the eye server restarting)...
const TURN_GAP_S: f64 = 1.0;
/// ...leave this share of what was learnt before (the headset put back on often gives about the same turn again, not
/// always: a few seconds of looking around outweigh it; the shift is learnt anew before any of it is used)...
const TURN_GAP_KEEP: f64 = 1.0 / 3.0;
/// ...and it is forgotten after this long without samples (s).
const TURN_KEEP_S: f64 = 300.0;

/// One eye's map from its pupil pair to its direction (degrees), and its centre for this wear.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EyeMap {
    /// yaw = yaw[0] + yaw[1] * u + yaw[2] * v (+ quad[0] terms) (+ center[0]); pitch likewise.
    pub yaw: [f32; 3],
    pub pitch: [f32; 3],
    pub center: [f32; 2],
    /// The quadratic terms of yaw (quad[0]) and pitch (quad[1]): the u * u, u * v and v * v coefficients; zero for an
    /// affine map (the pupil map, and the eyeball's five-dot map; eyeball_map.rs Q9 for the nine-dot one).
    pub quad: [[f32; 3]; 2],
    /// Where a quadratic map was fitted: [[u_min, u_max], [v_min, v_max]] (its dots' range and a margin,
    /// eyeball_map.rs BOX_MARGIN_DEG). Outside it the map goes on by its tangent at the nearest point of the box, so a
    /// look further out than the dots never bends back. None: the map as it is everywhere (an affine map, or a Q9 map
    /// from a file before the box).
    pub bounds: Option<[[f32; 2]; 2]>,
    /// Taken off the input before the map, in the map's own units (for the eyeball's pupil map: its pupil place, in
    /// degrees): set by a re-center of that map so that the input looking at the centre dot now maps there
    /// (eyeball_map.rs input_center_of). Zero for every other map, and for a pupil map until its first re-center after
    /// a whole fit.
    pub input_center: [f32; 2],
}

/// No quadratic terms: an affine map.
pub const NO_QUAD: [[f32; 3]; 2] = [[0.0; 3]; 2];

impl EyeMap {
    /// The eye's direction (yaw, pitch in degrees) for its pupil pair.
    pub fn apply(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let [u, v] = [u - self.input_center[0], v - self.input_center[1]];
        let [y, p] = match self.bounds.filter(|_| self.quad != NO_QUAD) {
            // Outside the box: the map at the nearest point of the box, and on from there by its slopes there
            Some([[u0, u1], [v0, v1]]) if u0 <= u1 && v0 <= v1 => {
                let (pu, pv) = (u.clamp(u0, u1), v.clamp(v0, v1));
                let [y, p] = self.raw(pu, pv);
                let [[yu, yv], [pu_, pv_]] = self.slopes(pu, pv);
                [y + yu * (u - pu) + yv * (v - pv), p + pu_ * (u - pu) + pv_ * (v - pv)]
            }
            _ => self.raw(u, v),
        };
        [y + self.center[0], p + self.center[1]]
    }

    /// The map's own polynomial at (u, v), without the centre and the box.
    fn raw(&self, u: f32, v: f32) -> [f32; 2] {
        let quad = |q: [f32; 3]| q[0] * u * u + q[1] * u * v + q[2] * v * v;
        [
            self.yaw[0] + self.yaw[1] * u + self.yaw[2] * v + quad(self.quad[0]),
            self.pitch[0] + self.pitch[1] * u + self.pitch[2] * v + quad(self.quad[1]),
        ]
    }

    /// The map's slopes at (u, v): [[d yaw / d u, d yaw / d v], [d pitch / d u, d pitch / d v]].
    pub fn slopes(&self, u: f32, v: f32) -> [[f32; 2]; 2] {
        let row = |lin: [f32; 3], q: [f32; 3]| [lin[1] + 2.0 * q[0] * u + q[1] * v, lin[2] + q[1] * u + 2.0 * q[2] * v];
        [row(self.yaw, self.quad[0]), row(self.pitch, self.quad[1])]
    }
}

/// Both eyes' maps, when gaze_source is "pupil" and both eyes have one; None otherwise (the eye server's gaze, as
/// always).
pub fn maps(settings: &Settings) -> Option<[EyeMap; 2]> {
    if settings.gaze_source != GazeSource::Pupil {
        return None;
    }
    mapped(settings)
}

/// Both eyes' maps whatever gaze_source says (None unless both are complete).
pub fn mapped(settings: &Settings) -> Option<[EyeMap; 2]> {
    let values = settings.pupil_map_values();
    let centers = settings.pupil_centers();
    let eye = |index: usize| -> Option<EyeMap> {
        let [a, b, c, d, e, f] = values[index];
        Some(EyeMap {
            input_center: [0.0; 2],
            yaw: [a?, b?, c?],
            pitch: [d?, e?, f?],
            center: centers[index].map(|center| center.unwrap_or(0.0)),
            quad: NO_QUAD,
            bounds: None,
        })
    };
    Some([eye(0)?, eye(1)?])
}

/// Whether a mapped direction is inside the fit's range plus the margin.
pub(crate) fn in_range([yaw, pitch]: [f32; 2]) -> bool {
    yaw.abs() <= FIT_YAW_DEG + RANGE_MARGIN_DEG && pitch.abs() <= FIT_PITCH_DEG + RANGE_MARGIN_DEG
}

/// Each eye's pupil pair from the eye server's estimate_extra, and whether it is fresh (see FRESH_S): a pair counts
/// once it has been seen to change, so a still pair at the start (or after a gap) is not taken for a new one.
#[derive(Clone, Debug)]
pub struct Fresh {
    last: [Option<[f32; 2]>; 2],
    // When each eye's pair last changed (-infinity: not seen changing yet).
    changed: [f64; 2],
    last_time: Option<f64>,
}

impl Default for Fresh {
    fn default() -> Self {
        Self {
            last: [None; 2],
            changed: [f64::NEG_INFINITY; 2],
            last_time: None,
        }
    }
}

impl Fresh {
    /// Take a sample's estimate_extra at `time`; each eye's pair while fresh, None otherwise (or not finite). Time
    /// going back starts it over.
    pub fn update(&mut self, time: f64, extra: &[f32; 8]) -> [Option<[f32; 2]>; 2] {
        if self.last_time.is_some_and(|last| time < last) {
            *self = Self::default();
        }
        self.last_time = Some(time);
        [0, 1].map(|eye| {
            let pair = [extra[2 * eye], extra[2 * eye + 1]];
            if !pair.iter().all(|value| value.is_finite()) {
                self.last[eye] = None;
                self.changed[eye] = f64::NEG_INFINITY;
                return None;
            }
            match self.last[eye] {
                Some(last) if last != pair => self.changed[eye] = time,
                Some(_) => {}
                // The first pair seen: not known to be new until it changes
                None => self.changed[eye] = f64::NEG_INFINITY,
            }
            self.last[eye] = Some(pair);
            (time - self.changed[eye] <= FRESH_S).then_some(pair)
        })
    }
}

/// Where the sent gaze came from for a sample (with gaze_source "pupil" and a map).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InUse {
    /// both eyes' pupils
    Pupil,
    /// the left eye's pupil alone (the right one missing), and the right's
    Left,
    Right,
    /// neither: the last gaze held (HOLD_S)
    Hold,
    /// neither for longer: the eye server's gaze, shifted to where the pupils last were
    Valve,
}

impl InUse {
    pub fn name(self) -> &'static str {
        match self {
            InUse::Pupil => "pupil",
            InUse::Left => "left",
            InUse::Right => "right",
            InUse::Hold => "hold",
            InUse::Valve => "valve",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn scaled(a: [f32; 2], by: f32) -> [f32; 2] {
    [a[0] * by, a[1] * by]
}

/// Move a smoothed value `by` of the way to `to` (the first one taken as it is).
fn ease(value: &mut Option<[f32; 2]>, to: [f32; 2], by: f32) {
    *value = Some(match *value {
        Some(old) => add(old, scaled(sub(to, old), by)),
        None => to,
    });
}

/// Two eyes' directions too far apart to be of one gaze (EYES_APART_DEG).
fn too_far_apart(left: [f32; 2], right: [f32; 2]) -> bool {
    let apart = sub(left, right);
    (apart[0] * apart[0] + apart[1] * apart[1]).sqrt() > EYES_APART_DEG
}

/// How the difference between the eye server's gaze and the pupils' changes over the view (TURN_TAU_S): the sums of a
/// least-squares fit of the shift's error on the way from where the shift was learnt (degrees), each sample weighted by
/// its time. Kept over PupilGaze::reset (a gap in the samples), see TURN_GAP_S.
#[derive(Clone, Copy, Debug, Default)]
struct ValveTurn {
    // A guest test holds the owner's maps (guest.rs): nothing is learnt or used
    held: bool,
    // The last sample's time, and the maps the pupils' gaze was made with (it starts over with others: a fit, a
    // re-center)
    last: Option<f64>,
    maps: Option<[EyeMap; 2]>,
    // The samples' weight (s), and their mean time: when it was learnt (nothing yet with no weight)
    weight: f64,
    when: f64,
    way_way: [[f64; 2]; 2],
    error_way: [[f64; 2]; 2],
}

impl ValveTurn {
    /// The next sample, before `learn` and `further`.
    fn go_on(&mut self, time: f64, maps: &[EyeMap; 2]) {
        let gap = self.last.map_or(0.0, |last| time - last);
        if self.maps != Some(*maps) || !(0.0..=TURN_KEEP_S).contains(&gap) {
            *self = Self { held: self.held, ..Self::default() };
        } else if gap > TURN_GAP_S {
            self.way_way.iter_mut().chain(&mut self.error_way).flatten().for_each(|v| *v *= TURN_GAP_KEEP);
            self.weight *= TURN_GAP_KEEP;
        }
        self.last = Some(time);
        self.maps = Some(*maps);
    }

    /// A sample with the pupils' gaze seen, `dt` s after the one before: the eye server's gaze `way` from where the
    /// shift was learnt, and what the shifted gaze lacked to the pupils' (`error`).
    fn learn(&mut self, time: f64, dt: f64, way: [f32; 2], error: [f32; 2]) {
        let dt = dt.clamp(0.0, TURN_DT_MAX_S);
        if self.held || dt <= 0.0 || !way.iter().chain(&error).all(|v| v.is_finite()) {
            return;
        }
        let keep = (-dt / TURN_TAU_S).exp();
        let (way, error) = (way.map(f64::from), error.map(f64::from));
        for i in 0..2 {
            for j in 0..2 {
                self.way_way[i][j] = self.way_way[i][j] * keep + dt * way[i] * way[j];
                self.error_way[i][j] = self.error_way[i][j] * keep + dt * error[i] * way[j];
            }
        }
        self.weight = self.weight * keep + dt;
        self.when += (time - self.when) * dt / self.weight;
    }

    /// How old what was learnt is at `time` (s): the mean age of its samples. None before any, and in a guest test.
    fn age(&self, time: f64) -> Option<f64> {
        (self.weight > 0.0 && !self.held).then_some(time - self.when)
    }

    /// How much of it is used at that age, 1 to 0 (TURN_OLD_S, TURN_GONE_S).
    fn share(age: f64) -> f64 {
        ((TURN_GONE_S - age) / (TURN_GONE_S - TURN_OLD_S)).clamp(0.0, 1.0)
    }

    /// What to add, in full, to the shifted eye server's gaze this `way` from where the shift was learnt (None before any
    /// sample was learnt).
    fn further(&self, way: [f32; 2]) -> Option<[f32; 2]> {
        if self.held || self.weight <= 0.0 {
            return None;
        }
        let way = way.map(f64::from);
        let (xx, xy, yy) = (self.way_way[0][0] + TURN_PULL, self.way_way[0][1], self.way_way[1][1] + TURN_PULL);
        let det = xx * yy - xy * xy;
        let out = self.error_way.map(|[x, y]| ((x * yy - y * xy) * way[0] + (y * xx - x * xy) * way[1]) / det);
        let (length, most) = (out[0].hypot(out[1]), (TURN_SLOPE_MAX * way[0].hypot(way[1])).min(TURN_MOST_DEG));
        let by = if length > most { most / length } else { 1.0 };
        let out = out.map(|v| (v * by) as f32);
        out.iter().all(|v| v.is_finite()).then_some(out)
    }
}

/// The pupils back after a time without them (BACK_LEAST_S): how far from their gaze the eye server's would have been
/// (degrees, medians over BACK_S), by what was learnt before they went. For the journal only; nothing goes by it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Back {
    /// How long no pupil of eyecam-rec's gave the gaze (s).
    pub without: f64,
    /// How old the turn was (s: ValveTurn::age), and how much of it was in use (0 to 1).
    pub age: f64,
    pub share: f64,
    /// Off with the whole turn, however old, only shifted, and as it is.
    pub turned: f32,
    pub shifted: f32,
    pub plain: f32,
    pub samples: usize,
}

/// ...while its samples come in: when the pupils came back and the first sample was taken, what was learnt before (as it
/// was then), and each sample's three distances.
#[derive(Clone, Debug)]
struct Comparing {
    back_at: f64,
    since: Option<f64>,
    without: f64,
    age: f64,
    turn: ValveTurn,
    minus: [f32; 2],
    at: [f32; 2],
    turned: Vec<f32>,
    shifted: Vec<f32>,
    plain: Vec<f32>,
}

/// What step_pupils tells `combine` beyond the other sources.
#[derive(Clone, Copy, Debug)]
struct Pupils {
    /// Which eyes go by the eye server's own pupil.
    stood_in: [bool; 2],
    /// Both eyes open (not shut for the gaze).
    both_open: bool,
    /// The eye server's gaze is its own (main.rs process: usable for both eyes, and not held).
    valve_ok: bool,
}

/// One sample's pupil gaze.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The combined gaze (yaw, pitch in degrees).
    pub gaze: [f32; 2],
    pub in_use: InUse,
    /// Still easing from the gaze before (BLEND_S after a change of source, map or centre): not yet `in_use`'s own.
    pub blending: bool,
}

/// The pupil gaze between samples.
#[derive(Clone, Debug, Default)]
pub struct PupilGaze {
    fresh: Fresh,
    last_time: Option<f64>,
    // Left - right of the mapped eyes (degrees), smoothed over DIFF_TAU_S while both are used.
    diff: Option<[f32; 2]>,
    // The eye server's gaze - the pupil gaze (degrees), smoothed while a pupil is used, and the eye server's gaze it was
    // learnt at, smoothed alike.
    valve_minus: Option<[f32; 2]>,
    valve_minus_at: Option<[f32; 2]>,
    // When a pupil was last used, and the gaze it gave.
    last_good: Option<(f64, [f32; 2])>,
    // The gaze as last given, and where it came from.
    out: Option<[f32; 2]>,
    in_use: Option<InUse>,
    // Since when a change of source eases, and the difference it eases away.
    blend: Option<(f64, [f32; 2])>,
    // Since when the eye server's gaze is in use, and the offset it went on with (VALVE_ANCHOR_S).
    valve_anchor: Option<(f64, [f32; 2])>,
    // The maps of the last sample: a new map or centre (a re-center, "Clear center correction") eases in like a change
    // of source.
    maps: Option<[EyeMap; 2]>,
    // Easing back to the eye server's gaze after the pupil source was left (fade).
    fading: bool,
    // The eyeball source only: samples in a row with the two eyes too far apart, and since when the eye server's gaze has
    // differed from the eyeball gaze by more than VALVE_MINUS_FREEZE_DEG beyond the difference learnt
    apart_run: u32,
    valve_doubt_since: Option<f64>,
    // gaze_source "pupil" only (step_pupils): how the eye server's difference changes over the view, how old that was in
    // the last sample if the sample went by it, since when the eye server's own pupils could stand in without a break,
    // and which eyes went by them in the last sample
    turn: ValveTurn,
    turned: Option<f64>,
    stand_since: Option<f64>,
    stood_in: [bool; 2],
    // ...and for the journal (Back): when a pupil of eyecam-rec's last gave the gaze, the comparison going on, and the one
    // done with the last sample
    own_at: Option<f64>,
    comparing: Option<Comparing>,
    back: Option<Back>,
}

impl PupilGaze {
    /// Start over (a gap in the samples). (What step_pupils learnt of the eye server's gaze goes on: ValveTurn.)
    pub fn reset(&mut self) {
        *self = Self { turn: self.turn, ..Self::default() };
    }

    /// Whether a guest test holds the owner's maps (guest.rs), told before each sample: what step_pupils learnt of the
    /// eye server's gaze (ValveTurn) is forgotten when a hold begins and when it ends, and neither learnt nor used
    /// while it lasts, so nothing of the owner's eyes goes to the guest nor of the guest's to the owner. (The maps
    /// don't change for a guest, so they don't tell.)
    pub fn hold_turn(&mut self, held: bool) {
        if self.turn.held != held {
            self.turn = ValveTurn { held, ..ValveTurn::default() };
            self.comparing = None;
        }
    }

    /// One sample: its time, both eyes' maps, the eye server's estimate_extra, which eyes are open (not shut for the
    /// gaze), and the eye server's combined gaze as it would go out (degrees).
    pub fn step(&mut self, time: f64, maps: &[EyeMap; 2], extra: &[f32; 8], open: [bool; 2], valve: [f32; 2]) -> Step {
        self.step_with(time, maps, extra, extra, open, valve)
    }

    /// The same, with each eye's pair mapped from `mapped` (pupil_slip.rs's pairs with the headset's slip taken out)
    /// while whether it is fresh still goes by the eye server's own `extra`: a pair the eye server repeats stays stale
    /// however the slip moves.
    pub fn step_with(
        &mut self,
        time: f64,
        maps: &[EyeMap; 2],
        extra: &[f32; 8],
        mapped: &[f32; 8],
        open: [bool; 2],
        valve: [f32; 2],
    ) -> Step {
        // Time going back (the eye server restarted its clock): start over, as after a gap. So does coming back to the
        // pupil source while still easing away from it
        if self.fading || self.last_time.is_some_and(|last| time < last) {
            self.reset();
        }
        let dt = self.last_time.map_or(0.0, |last| (time - last).max(0.0));
        self.last_time = Some(time);
        let by = (1.0 - (-dt / DIFF_TAU_S).exp()) as f32;
        let fresh = self.fresh.update(time, extra);
        let pairs: [Option<[f32; 2]>; 2] = [0, 1].map(|eye| {
            let pair = [mapped[2 * eye], mapped[2 * eye + 1]];
            fresh[eye].and(Some(pair)).filter(|pair| pair.iter().all(|value| value.is_finite()))
        });
        let eyes: [Option<[f32; 2]>; 2] = [0, 1].map(|eye| {
            let pair = pairs[eye].filter(|_| open[eye])?;
            Some(maps[eye].apply(pair)).filter(|mapped| in_range(*mapped))
        });
        self.combine(time, dt, by, maps, eyes, valve, None, [true; 2], [false; 2], None)
    }

    /// The same for gaze_source "eyeball" (eyeball.rs): each eye's own direction from its filter (degrees, before its
    /// map; None while the filter has none fresh), mapped, used while the eye is open and inside the fit's range, then
    /// combined with the same fallbacks and easing, but for one: two eyes too far apart go to the eye server's gaze at
    /// once, not through the hold. Both filters are there then (they disagree; at a hop one may lag the other, at a
    /// corner one may be wrong), so the hold would only keep the gaze where it was before the hop: what was seen as the
    /// eyeball gaze "catching up a beat late" (2026-11-15); after APART_SAMPLES of them, so one eye's blip stays held.
    /// `moving`: an eye moves fast (eyeball.rs saccade): the eye server's difference is not learnt then. `trusted`:
    /// each eye goes by its ellipse (EyeballGaze::trusted); the left - right difference is learnt only while both do,
    /// the eye server's only while every eye in use does. `frozen`: an eye gone by its pupil alone for a while
    /// (EyeballGaze::frozen) is not used: the other with the last learnt difference (of any age), or with both frozen
    /// the eye server's, at once.
    pub fn step_eyes(
        &mut self,
        time: f64,
        maps: &[EyeMap; 2],
        own: [Option<[f32; 2]>; 2],
        open: [bool; 2],
        valve: [f32; 2],
        moving: bool,
        trusted: [bool; 2],
        frozen: [bool; 2],
    ) -> Step {
        if self.fading || self.last_time.is_some_and(|last| time < last) {
            self.reset();
        }
        let dt = self.last_time.map_or(0.0, |last| (time - last).max(0.0));
        self.last_time = Some(time);
        let by = (1.0 - (-dt / DIFF_TAU_S).exp()) as f32;
        let eyes: [Option<[f32; 2]>; 2] = [0, 1].map(|eye| {
            let own = own[eye].filter(|_| open[eye])?;
            Some(maps[eye].apply(own)).filter(|mapped| in_range(*mapped))
        });
        self.combine(time, dt, by, maps, eyes, valve, Some(moving), trusted, frozen, None)
    }

    /// The same for gaze_source "pupil" (the eyeball source with eyeball_input "pupil"): `own` each eye's pupil place from
    /// eyecam-rec (degrees, before its map; None while it has seen none lately), `stand_in` the same from the eye
    /// server's own pupil for an eye without it (EyeballGaze::stand_in). It stands in only where the eye server's gaze
    /// would have taken over: neither eye with a pupil of its own to go by, both open, and that (with the stand-in there
    /// all the while) for longer than HOLD_S; until then the last gaze is held as always, so the edges of a blink and
    /// half-shut eyes, which eyecam-rec turns down on purpose, don't go by it, nor does a pair that comes and goes. (A
    /// change between the two is eased like a change of source; the differences are not learnt from it.) For one missing
    /// eye it doesn't: where eyecam-rec turns a pupil down, the eye server's is off more than usual too, and the eye left
    /// with the difference learnt between the two did better in replays. With no stand-in either, the eye server's gaze
    /// takes over, shifted and moved on by what was learnt of its turn (TURN_TAU_S); with an eye shut, only shifted.
    /// (Going on with the open eye alone was replayed too: at winks and the edges of blinks the stand-in was as often
    /// worse as better, and the turn worse at some winks. A long log hardly had an eye read shut
    /// while the eye server's gaze was in use.)
    /// `valve_ok`: the eye server's gaze is its own (usable for both eyes, not held): its turn is learnt only then.
    pub fn step_pupils(
        &mut self,
        time: f64,
        maps: &[EyeMap; 2],
        own: [Option<[f32; 2]>; 2],
        stand_in: [Option<[f32; 2]>; 2],
        open: [bool; 2],
        valve: [f32; 2],
        valve_ok: bool,
        moving: bool,
    ) -> Step {
        if self.fading || self.last_time.is_some_and(|last| time < last) {
            self.reset();
        }
        let dt = self.last_time.map_or(0.0, |last| (time - last).max(0.0));
        self.last_time = Some(time);
        let by = (1.0 - (-dt / DIFF_TAU_S).exp()) as f32;
        let both_open = open == [true; 2];
        let mapped = |places: [Option<[f32; 2]>; 2]| {
            [0, 1].map(|eye| {
                let place = places[eye].filter(|_| open[eye])?;
                Some(maps[eye].apply(place)).filter(|mapped| in_range(*mapped))
            })
        };
        let mut eyes: [Option<[f32; 2]>; 2] = mapped(own);
        let mut stood_in = [false; 2];
        let standing = Some(stand_in)
            .filter(|_| both_open && eyes == [None, None])
            .map(|places| mapped([0, 1].map(|eye| places[eye].filter(|_| own[eye].is_none()))))
            .filter(|eyes| *eyes != [None, None] && !matches!(eyes, [Some(left), Some(right)] if too_far_apart(*left, *right)));
        // Samples missing: whether they were there all the while isn't known, so the wait starts over at this sample (not
        // for ones already in use)
        let missing = dt > TURN_DT_MAX_S;
        if missing && self.stood_in == [false; 2] {
            self.stand_since = None;
        }
        // (otherwise since the sample before, the last that could have had a pupil: over at the sample the hold is)
        let since = if missing { time } else { time - dt };
        match standing {
            Some(standing) if time - *self.stand_since.get_or_insert(since) > HOLD_S => {
                eyes = standing;
                stood_in = eyes.map(|eye| eye.is_some());
            }
            Some(_) => {}
            None => self.stand_since = None,
        }
        self.turn.go_on(time, maps);
        let pupils = Pupils { stood_in, both_open, valve_ok };
        let trusted = stood_in.map(|stood_in| !stood_in);
        self.combine(time, dt, by, maps, eyes, valve, Some(moving), trusted, [false; 2], Some(pupils))
    }

    /// Which eyes went by the eye server's own pupil in the last sample (step_pupils).
    pub fn stood_in(&self) -> [bool; 2] {
        self.stood_in
    }

    /// Whether the last sample went by the eye server's gaze with what was learnt of its turn (step_pupils): how old (s)
    /// that was.
    pub fn turned(&self) -> Option<f64> {
        self.turned
    }

    /// What the pupils' coming back told, once, with the sample that completes it (step_pupils).
    pub fn back(&self) -> Option<Back> {
        self.back
    }

    /// Compare for the journal (Back): `target` the gaze from eyecam-rec's own pupils (None: none in this sample), before
    /// anything is learnt from the sample. `usable`: a sample the turn could be learnt from.
    fn compare_back(&mut self, time: f64, maps: &[EyeMap; 2], target: Option<[f32; 2]>, valve: [f32; 2], usable: bool) {
        if let Some(target) = target {
            let without = self.own_at.replace(time).map_or(0.0, |last| time - last);
            if without >= BACK_LEAST_S {
                let learnt = self.turn.age(time).zip(self.valve_minus.zip(self.valve_minus_at));
                self.comparing = learnt.map(|(age, (minus, at))| Comparing {
                    back_at: time,
                    since: None,
                    without,
                    age,
                    turn: self.turn,
                    minus,
                    at,
                    turned: Vec::new(),
                    shifted: Vec::new(),
                    plain: Vec::new(),
                });
            }
            if let Some(comparing) = self.comparing.as_mut().filter(|_| usable) {
                let plain = sub(valve, target);
                let shifted = sub(plain, comparing.minus);
                let further = comparing.turn.further(sub(valve, comparing.at)).unwrap_or([0.0; 2]);
                let turned = add(shifted, further);
                comparing.since.get_or_insert(time);
                comparing.shifted.push(shifted[0].hypot(shifted[1]));
                comparing.turned.push(turned[0].hypot(turned[1]));
                comparing.plain.push(plain[0].hypot(plain[1]));
            }
        }
        // Done after BACK_S (with other maps than what was learnt, or too few samples, nothing to tell)
        let over = |comparing: &Comparing| match comparing.since {
            Some(since) => time - since >= BACK_S,
            None => time - comparing.back_at >= BACK_WAIT_S,
        };
        if self.comparing.as_ref().is_some_and(over)
            && let Some(mut done) = self.comparing.take()
            && done.turn.maps == Some(*maps)
            && done.turned.len() >= BACK_SAMPLES
        {
            let middle = |values: &mut Vec<f32>| {
                values.sort_by(f32::total_cmp);
                values[values.len() / 2]
            };
            self.back = Some(Back {
                without: done.without,
                age: done.age,
                share: ValveTurn::share(done.age),
                turned: middle(&mut done.turned),
                shifted: middle(&mut done.shifted),
                plain: middle(&mut done.plain),
                samples: done.turned.len(),
            });
        }
    }

    /// Each eye's mapped direction (None: not used) to the combined gaze: their mean, one eye plus the last difference,
    /// held, or the eye server's shifted, each change eased. `eyeball`: None for the pupil source (two eyes too far apart
    /// are held like two missing ones, the eye server's difference learnt whenever a pupil gives the gaze); Some(moving)
    /// for the eyeball source (see step_eyes). `pupils`: for step_pupils (the eye server's gaze is then moved on by its
    /// turn, not only shifted); None for the others. `dt`: since the last sample (s).
    fn combine(
        &mut self,
        time: f64,
        dt: f64,
        by: f32,
        maps: &[EyeMap; 2],
        mut eyes: [Option<[f32; 2]>; 2],
        valve: [f32; 2],
        eyeball: Option<bool>,
        trusted: [bool; 2],
        frozen: [bool; 2],
        pupils: Option<Pupils>,
    ) -> Step {
        // The journal's comparison is told with one sample only, whichever source takes the next. With another than
        // step_pupils there is nothing to compare, and the time spent with it is not one without the pupils
        self.back = None;
        if pupils.is_none() {
            (self.own_at, self.comparing) = (None, None);
        }
        let mut apart_now = false;
        // A frozen eye (the eyeball source: by its pupil alone for a while, eyeball.rs FROZEN_S) is not used: one left,
        // it with the last learnt difference (of any age; learnt only while both eyes went by their ellipse); none
        // left, the last gaze from an eye held for FROZEN_HOLD_S, then the eye server's (not the frozen gaze; from the
        // last gaze sent, VALVE_ANCHOR_S). (Before, the other eye was used only with a
        // difference learnt within 0.5 s, else the eye server's. In the developer's 25-minute run of 2026-11-29 a frozen
        // eye sent the eye server's gaze 20% of the time; where the other eye was usable, the shifted eye server's gaze
        // was a median 9.7 degrees off it, the other eye with an old difference 3.5. On the gaze check of the 14:51 eye
        // log of 2026-11-15, replayed, the upper-left dot went from 8.5 degrees off to 3.8.)
        let mut to_valve = false;
        if frozen.iter().any(|f| *f) {
            for eye in 0..2 {
                if frozen[eye] {
                    eyes[eye] = None;
                }
            }
            to_valve = eyes == [None, None];
            if to_valve {
                eyes = [None, None];
            }
        }
        // Two eyes far apart: one of them is wrong (a pupil lost at the lens edge, the headset being put on), and which
        // can't be told, so neither is used
        if let [Some(left), Some(right)] = eyes {
            if too_far_apart(left, right) {
                eyes = [None, None];
                apart_now = true;
            }
        }
        self.apart_run = if apart_now { self.apart_run.saturating_add(1) } else { 0 };
        let hold_apart = eyeball.is_none() || self.apart_run < APART_SAMPLES;
        let half_diff = scaled(self.diff.unwrap_or([0.0; 2]), 0.5);
        let mut turned = None;
        let (target, in_use) = match eyes {
            [Some(left), Some(right)] => {
                // (learnt only while both eyes are trusted: with the eyeball source, both going by their ellipse; an
                // eye by its pupil alone sits near where it was, and a difference learnt then would shift the other
                // eye when it is left alone, as at a corner on the headset 2026-11-15: 15.7 degrees off)
                if trusted == [true; 2] {
                    ease(&mut self.diff, sub(left, right), by);
                }
                (scaled(add(left, right), 0.5), InUse::Pupil)
            }
            [Some(left), None] => (sub(left, half_diff), InUse::Left),
            [None, Some(right)] => (add(right, half_diff), InUse::Right),
            [None, None] => match self.last_good {
                Some((at, gaze)) if time - at <= HOLD_S && (hold_apart || !apart_now) && !to_valve => (gaze, InUse::Hold),
                Some((at, gaze)) if to_valve && time - at <= FROZEN_HOLD_S => (gaze, InUse::Hold),
                _ => {
                    let shifted = sub(valve, self.valve_minus.unwrap_or([0.0; 2]));
                    let at = self.valve_minus_at.filter(|_| pupils.is_some_and(|pupils| pupils.both_open));
                    let age = self.turn.age(time).filter(|age| ValveTurn::share(*age) > 0.0);
                    match at.zip(age).and_then(|(at, age)| Some((self.turn.further(sub(valve, at))?, age))) {
                        Some((further, age)) => {
                            turned = Some(age);
                            (add(shifted, scaled(further, ValveTurn::share(age) as f32)), InUse::Valve)
                        }
                        None => (shifted, InUse::Valve),
                    }
                }
            },
        };
        // Both eyes frozen (the eyeball source): the eye server's gaze goes on from the gaze as last sent (the offset at
        // the change, fading over VALVE_ANCHOR_S). Only that change: two eyes too far apart, or both missing, go to the
        // eye server's as before (the apart case at once, as it was made on 2026-11-15: a gaze catching up a beat late)
        let target = if in_use == InUse::Valve {
            if self.in_use != Some(InUse::Valve) {
                self.valve_anchor = to_valve.then(|| (time, sub(self.out.unwrap_or(target), target)));
            }
            match self.valve_anchor {
                Some((since, offset)) => add(target, scaled(offset, (1.0 - (time - since) / VALVE_ANCHOR_S).max(0.0) as f32)),
                None => target,
            }
        } else {
            self.valve_anchor = None;
            target
        };
        if let Some(pupils) = pupils {
            let own = matches!(in_use, InUse::Pupil | InUse::Left | InUse::Right) && pupils.stood_in == [false; 2];
            let usable = pupils.both_open && pupils.valve_ok && eyeball != Some(true);
            self.compare_back(time, maps, own.then_some(target), valve, usable);
        }
        if matches!(in_use, InUse::Pupil | InUse::Left | InUse::Right) {
            self.last_good = Some((time, target));
            // (the eyeball source: not while an eye moves fast, nor for a while when the two differ much, nor while an
            // eye in use is not trusted: one by its pupil alone sits near where it was until it counts as frozen
            // (FROZEN_S counts its pupil-only frames only, and refused frames are common at the corners), and the eye
            // server's difference from that stuck gaze is off by the whole hop, which the eye server's fallback would
            // then carry)
            let trusted_in_use = match in_use {
                InUse::Pupil => trusted == [true; 2],
                InUse::Left => trusted[0],
                InUse::Right => trusted[1],
                _ => false,
            };
            let learn = trusted_in_use
                && match (eyeball, self.valve_minus) {
                    (Some(moving), Some(learnt)) => {
                        let off = sub(sub(valve, target), learnt);
                        if (off[0] * off[0] + off[1] * off[1]).sqrt() > VALVE_MINUS_FREEZE_DEG {
                            let since = *self.valve_doubt_since.get_or_insert(time);
                            !moving && time - since > VALVE_MINUS_FREEZE_S
                        } else {
                            self.valve_doubt_since = None;
                            !moving
                        }
                    }
                    _ => true,
                };
            // (its turn, against the shift as learnt until now; the pause over a big difference above is for the shift:
            // looking elsewhere is what the turn is learnt from)
            if pupils.is_some_and(|pupils| pupils.both_open && pupils.valve_ok)
                && trusted_in_use
                && eyeball != Some(true)
                && let Some((minus, at)) = self.valve_minus.zip(self.valve_minus_at)
            {
                self.turn.learn(time, dt, sub(valve, at), sub(minus, sub(valve, target)));
            }
            if learn {
                ease(&mut self.valve_minus, sub(valve, target), by);
                ease(&mut self.valve_minus_at, valve, by);
            }
        }
        // A change of source eases from the gaze as it was; the first sample (gaze_source just set to "pupil", or after
        // a gap) from the eye server's gaze, which went out until now
        let (before, out) = match (self.in_use, self.out) {
            (Some(before), Some(out)) => (before, out),
            _ => (InUse::Valve, valve),
        };
        let new_maps = self.maps.is_some_and(|old| old != *maps);
        self.maps = Some(*maps);
        // (an eye going over to the eye server's own pupil, or back, too, and the eye server's gaze with its turn or only
        // shifted)
        let stood_in = pupils.map_or([false; 2], |pupils| pupils.stood_in);
        let swapped = self.stood_in != stood_in || self.turned.is_some() != turned.is_some();
        self.stood_in = stood_in;
        self.turned = turned;
        if before != in_use || new_maps || swapped {
            self.blend = Some((time, sub(out, target)));
        }
        let (gaze, blending) = match self.blend {
            Some((since, offset)) => {
                let left = 1.0 - ((time - since) / BLEND_S) as f32;
                if left > 0.0 {
                    (add(target, scaled(offset, left)), true)
                } else {
                    self.blend = None;
                    (target, false)
                }
            }
            None => (target, false),
        };
        self.out = Some(gaze);
        self.in_use = Some(in_use);
        Step { gaze, in_use, blending }
    }

    /// The pupil source left (gaze_source "valve", or the map gone): the gaze as last given eases to the eye server's
    /// gaze (`valve`, degrees) over BLEND_S, then None (and everything starts over). None at once if nothing went out.
    pub fn fade(&mut self, time: f64, valve: [f32; 2]) -> Option<[f32; 2]> {
        self.back = None;
        let out = self.out?;
        if self.last_time.is_some_and(|last| time < last) {
            self.reset();
            return None;
        }
        if !self.fading {
            self.fading = true;
            self.blend = Some((time, sub(out, valve)));
        }
        self.last_time = Some(time);
        let (since, offset) = self.blend?;
        let left = 1.0 - ((time - since) / BLEND_S) as f32;
        if left <= 0.0 {
            self.reset();
            return None;
        }
        let gaze = add(valve, scaled(offset, left));
        self.out = Some(gaze);
        Some(gaze)
    }
}

/// The journal's lines about where the gaze comes from: a line when it changes (at most one per LOG_CHANGE_S, counting
/// the changes in between), and the share of each source once per LOG_SHARES_S.
#[derive(Clone, Debug, Default)]
pub struct SourceLog {
    last: Option<InUse>,
    seen: bool,
    last_line: Option<f64>,
    pending: u32,
    counts: [u32; 5],
    // Of those samples, how many had the left / right eye go by the eye server's own pupil (PupilGaze::stood_in)
    stood_in: [u32; 2],
    // ...and how many went by the eye server's gaze with its turn, at most this old (PupilGaze::turned)
    turned: u32,
    turned_age: f64,
    // How often the pupils came back after a time without them, and the longest of those times' comparison
    // (PupilGaze::back)
    backs: u32,
    back: Option<Back>,
    since: Option<f64>,
}

impl SourceLog {
    /// What step_pupils fell back on in the sample the next `note` is about: PupilGaze::stood_in and turned.
    pub fn note_fallback(&mut self, stood_in: [bool; 2], turned: Option<f64>) {
        for (count, stood_in) in self.stood_in.iter_mut().zip(stood_in) {
            *count += u32::from(stood_in);
        }
        if let Some(age) = turned {
            self.turned += 1;
            self.turned_age = self.turned_age.max(age);
        }
    }

    /// The pupils back after a time without them (PupilGaze::back), told with the next minute's line: one a minute at
    /// most, the longest time's.
    pub fn note_back(&mut self, back: Option<Back>) {
        let Some(back) = back else { return };
        self.backs += 1;
        if self.back.is_none_or(|longest| back.without > longest.without) {
            self.back = Some(back);
        }
    }

    /// The next minute's counts.
    fn start_over(&mut self) {
        self.counts = [0; 5];
        self.stood_in = [0; 2];
        (self.turned, self.turned_age) = (0, 0.0);
        (self.backs, self.back) = (0, None);
    }

    /// Take a sample's source (None: the eye server's gaze as always, gaze_source "valve" or no map); the lines to log.
    pub fn note(&mut self, time: f64, in_use: Option<InUse>) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.seen || in_use != self.last {
            let due = self.last_line.is_none_or(|last| time - last >= LOG_CHANGE_S || time < last);
            // Not the start with the eye server's gaze: that is how it always is
            if self.seen || in_use.is_some() {
                if due {
                    let now = in_use.map_or("valve (no pupil map, or gaze_source valve)", InUse::name);
                    let more = match self.pending {
                        0 => String::new(),
                        1 => " (1 more change since the last line)".into(),
                        n => format!(" ({n} more changes since the last line)"),
                    };
                    lines.push(format!("Gaze source: {now}{more}"));
                    self.last_line = Some(time);
                    self.pending = 0;
                } else {
                    self.pending += 1;
                }
            }
            self.seen = true;
            self.last = in_use;
        }
        if let Some(in_use) = in_use {
            self.counts[in_use.index()] += 1;
            let since = *self.since.get_or_insert(time);
            if time - since >= LOG_SHARES_S || time < since {
                lines.push(self.shares_line());
                lines.extend(self.back_line());
                self.start_over();
                self.since = Some(time);
            }
        } else {
            self.start_over();
            self.since = None;
        }
        lines
    }

    fn back_line(&self) -> Option<String> {
        let back = self.back?;
        let longest = match self.backs {
            1 => String::new(),
            n => format!(", the longest of {n} such times"),
        };
        Some(format!(
            "Pupils back after {:.0} s: the eye server's gaze {:.1} deg off theirs with its whole turn (learnt {:.0} s \
             before, {:.0}% of it in use), {:.1} only shifted, {:.1} as it is (medians of {} samples{longest})",
            back.without,
            back.turned,
            back.age,
            100.0 * back.share,
            back.shifted,
            back.plain,
            back.samples
        ))
    }

    fn shares_line(&self) -> String {
        let total = self.counts.iter().sum::<u32>().max(1) as f32;
        let share = |source: InUse| 100.0 * self.counts[source.index()] as f32 / total;
        let stood_in = match self.stood_in {
            [0, 0] => String::new(),
            eyes => {
                let [left, right] = eyes.map(|n| 100.0 * n as f32 / total);
                format!(" (by the eye server's own pupil: L {left:.1}%, R {right:.1}%)")
            }
        };
        let turned = match self.turned {
            0 => String::new(),
            n => format!(
                " (eye server turned: {:.1}%, by what was learnt up to {:.0} s before)",
                100.0 * n as f32 / total,
                self.turned_age
            ),
        };
        format!(
            "Gaze source over the last {LOG_SHARES_S:.0} s: pupil {:.1}%, one eye {:.1}% (L {:.1}%, R {:.1}%), \
             held {:.1}%, eye server {:.1}% of {} samples{stood_in}{turned}",
            share(InUse::Pupil),
            share(InUse::Left) + share(InUse::Right),
            share(InUse::Left),
            share(InUse::Right),
            share(InUse::Hold),
            share(InUse::Valve),
            total
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 90.0;

    // A made-up map: 200 degrees per unit, the pair (0.2, 0.1) straight ahead for both eyes, v up as pitch down.
    fn map() -> EyeMap {
        EyeMap {
            input_center: [0.0; 2],
            yaw: [-40.0, 200.0, 0.0],
            pitch: [20.0, 0.0, -200.0],
            center: [0.0, 0.0],
            quad: NO_QUAD,
            bounds: None,
        }
    }

    // The pair that maps to (yaw, pitch).
    fn pair(yaw: f32, pitch: f32) -> [f32; 2] {
        [(yaw + 40.0) / 200.0, (20.0 - pitch) / 200.0]
    }

    fn extra(left: [f32; 2], right: [f32; 2]) -> [f32; 8] {
        [left[0], left[1], right[0], right[1], 0.0, 0.0, 0.0, 0.0]
    }

    fn settings_with_map() -> Settings {
        Settings {
            gaze_source: GazeSource::Pupil,
            pupil_yaw_left: Some(-40.0),
            pupil_yaw_u_left: Some(200.0),
            pupil_yaw_v_left: Some(0.0),
            pupil_pitch_left: Some(20.0),
            pupil_pitch_u_left: Some(0.0),
            pupil_pitch_v_left: Some(-200.0),
            pupil_yaw_right: Some(-40.0),
            pupil_yaw_u_right: Some(200.0),
            pupil_yaw_v_right: Some(0.0),
            pupil_pitch_right: Some(20.0),
            pupil_pitch_u_right: Some(0.0),
            pupil_pitch_v_right: Some(-200.0),
            ..Settings::default()
        }
    }

    #[test]
    fn a_map_is_used_only_with_gaze_source_pupil_and_both_eyes_mapped() {
        let settings = settings_with_map();
        assert_eq!(maps(&settings), Some([map(), map()]));
        assert_eq!(maps(&Settings { gaze_source: GazeSource::Valve, ..settings.clone() }), None);
        assert_eq!(maps(&Settings { pupil_pitch_v_right: None, ..settings.clone() }), None);
        assert_eq!(maps(&Settings::default()), None);
        // The centre is added after the map, null as 0
        let centred = Settings { pupil_center_yaw_left: Some(1.5), pupil_center_pitch_right: Some(-2.0), ..settings };
        let [left, right] = maps(&centred).unwrap();
        assert_eq!(left.apply(pair(3.0, 4.0)).map(|v| (v * 1000.0).round() / 1000.0), [4.5, 4.0]);
        assert_eq!(right.apply(pair(3.0, 4.0)).map(|v| (v * 1000.0).round() / 1000.0), [3.0, 2.0]);
    }

    #[test]
    fn a_pair_is_fresh_while_it_keeps_changing_and_for_fresh_s_after() {
        let mut fresh = Fresh::default();
        let mut time = 0.0;
        for i in 0..10 {
            let value = 0.2 + i as f32 * 0.001;
            // The first pair is not known to be new until it changes
            let pairs = fresh.update(time, &extra([value, 0.1], [value, 0.1]));
            assert!(pairs.iter().all(|pair| pair.is_some() == (i > 0)), "{i}");
            time += DT;
        }
        // Repeated: fresh for FRESH_S after it last changed, then not
        let last = time - DT;
        let mut seen = Vec::new();
        for _ in 0..20 {
            seen.push((time - last, fresh.update(time, &extra([0.209, 0.1], [0.209, 0.1]))[0].is_some()));
            time += DT;
        }
        assert!(seen.iter().all(|(age, ok)| *ok == (*age <= FRESH_S)));
        // Not finite: not fresh
        assert_eq!(fresh.update(time, &extra([f32::NAN, 0.1], [0.3, 0.1]))[0], None);
        // Time going back starts over: a still pair is not fresh, however recently it changed before
        let mut fresh = Fresh::default();
        fresh.update(10.0, &extra([0.2, 0.1], [0.2, 0.1]));
        assert!(fresh.update(10.0 + DT, &extra([0.3, 0.1], [0.3, 0.1]))[0].is_some());
        assert!(fresh.update(5.0, &extra([0.3, 0.1], [0.3, 0.1])).iter().all(Option::is_none));
        assert!(fresh.update(5.0 + DT, &extra([0.31, 0.1], [0.31, 0.1])).iter().all(Option::is_some));
    }

    #[test]
    fn freshness_goes_by_the_eye_servers_own_pairs_however_the_mapped_ones_move() {
        // The eye server's pairs change for a while, then freeze (it lost both eyes); the pairs mapped (the headset's
        // slip taken out) keep moving: the eyes are left out once the raw pairs are stale, as without the correction
        let maps = [map(), map()];
        let mut gaze = PupilGaze::default();
        let mut steps = Vec::new();
        for i in 0..60 {
            let raw = if i < 30 { pair(i as f32 * 0.01, 0.0) } else { pair(0.29, 0.0) };
            let mapped = pair(i as f32 * 0.01 + 1.0, i as f32 * 0.02);
            steps.push(gaze.step_with(i as f64 * DT, &maps, &extra(raw, raw), &extra(mapped, mapped), [true; 2], [5.0, 5.0]));
        }
        // While the raw pairs change: the mapped ones are what is mapped
        assert_eq!(steps[20].in_use, InUse::Pupil);
        assert!((steps[29].gaze[0] - 1.29).abs() < 1e-3 && (steps[29].gaze[1] - 0.58).abs() < 1e-3, "{:?}", steps[29]);
        // Frozen raw pairs: stale after FRESH_S, then held and handed back, never the moving mapped pairs
        let stale = 29 + (FRESH_S / DT).ceil() as usize + 1;
        assert!(steps[stale..].iter().all(|s| s.in_use != InUse::Pupil), "{:?}", steps[stale]);
        // step is step_with with the same pairs
        let (mut a, mut b) = (PupilGaze::default(), PupilGaze::default());
        for i in 0..20 {
            let e = extra(pair(i as f32 * 0.1, 0.0), pair(i as f32 * 0.1, 1.0));
            assert_eq!(a.step(i as f64 * DT, &maps, &e, [true; 2], [0.0; 2]), b.step_with(i as f64 * DT, &maps, &e, &e, [true; 2], [0.0; 2]));
        }
    }

    // Two samples of the same eyes (the first a hair off, so the second is seen changing), the second's step.
    fn second(gaze: &mut PupilGaze, maps: &[EyeMap; 2], left: [f32; 2], right: [f32; 2], open: [bool; 2]) -> Step {
        let off = |p: [f32; 2]| [p[0] + 1e-4, p[1]];
        gaze.step(0.0, maps, &extra(off(left), off(right)), open, [0.0; 2]);
        gaze.step(DT, maps, &extra(left, right), open, [0.0; 2])
    }

    // Runs a stream of (left, right) eye directions (None: the pair stops changing, as when the eye server loses the
    // eye) with both eyes open, and returns the steps.
    fn run(eyes: &[(Option<[f32; 2]>, Option<[f32; 2]>)], valve: [f32; 2]) -> Vec<Step> {
        let mut gaze = PupilGaze::default();
        let maps = [map(), map()];
        let mut held = [pair(0.0, 0.0); 2];
        let mut out = Vec::new();
        for (i, (left, right)) in eyes.iter().enumerate() {
            // A missing eye repeats its last pair; a present one changes by a hair each sample, as real pairs do
            let jitter = (i % 2) as f32 * 1e-6;
            if let Some(left) = left {
                held[0] = add(pair(left[0], left[1]), [jitter, 0.0]);
            }
            if let Some(right) = right {
                held[1] = add(pair(right[0], right[1]), [jitter, 0.0]);
            }
            out.push(gaze.step(i as f64 * DT, &maps, &extra(held[0], held[1]), [true; 2], valve));
        }
        out
    }

    fn largest_step(steps: &[Step]) -> f32 {
        steps
            .windows(2)
            .map(|pair| {
                let d = sub(pair[1].gaze, pair[0].gaze);
                (d[0] * d[0] + d[1] * d[1]).sqrt()
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn both_eyes_give_their_mean() {
        let steps = run(&[(Some([4.0, 2.0]), Some([2.0, 1.0])); 30], [9.0, 9.0]);
        assert!(steps.iter().skip(1).all(|step| step.in_use == InUse::Pupil));
        let last = steps.last().unwrap().gaze;
        assert!((last[0] - 3.0).abs() < 1e-3 && (last[1] - 1.5).abs() < 1e-3, "{last:?}");
    }

    #[test]
    fn one_eye_missing_takes_the_other_plus_their_last_difference_without_a_jump() {
        // Left reads 2 deg further right than the right eye; then the right eye's pair freezes
        let mut eyes = vec![(Some([4.0, 0.0]), Some([2.0, 0.0])); 300];
        eyes.extend(vec![(Some([4.0, 0.0]), None); 120]);
        let steps = run(&eyes, [0.0, 0.0]);
        let after: Vec<&Step> = steps[300..].iter().collect();
        // Fresh for FRESH_S more, then the left eye alone
        assert!(after.iter().skip(12).all(|step| step.in_use == InUse::Left));
        let last = steps.last().unwrap().gaze;
        assert!((last[0] - 3.0).abs() < 0.05, "{last:?}");
        // From the eye server's gaze at the start to the pupils, and on, without a jump
        let (start, then) = (largest_step(&steps[..60]), largest_step(&steps[60..]));
        assert!(start < 3.0 / 20.0 && then < 0.05, "{start} {then}");
    }

    #[test]
    fn both_missing_hold_then_the_eye_server_shifted_and_back_without_a_jump() {
        // The eye server reads 5 deg right and 3 down of the pupils; both pairs freeze for a second, then come back
        let valve = [8.0, -2.0];
        let mut eyes = vec![(Some([3.0, 1.0]), Some([3.0, 1.0])); 300];
        eyes.extend(vec![(None, None); 90]);
        eyes.extend(vec![(Some([3.0, 1.0]), Some([3.0, 1.0])); 90]);
        let steps = run(&eyes, valve);
        let names: Vec<InUse> = steps.iter().map(|step| step.in_use).collect();
        // Fresh for FRESH_S, held for HOLD_S, then the eye server
        assert_eq!(names[300 + 5], InUse::Pupil);
        assert!(names[300 + 15..300 + 35].iter().all(|n| *n == InUse::Hold));
        assert!(names[300 + 45..390].iter().all(|n| *n == InUse::Valve));
        assert!(names[395..].iter().all(|n| *n == InUse::Pupil));
        // The eye server shifted by its learned difference lands where the pupils were
        let valve_gaze = steps[385].gaze;
        assert!((valve_gaze[0] - 3.0).abs() < 0.05 && (valve_gaze[1] - 1.0).abs() < 0.05, "{valve_gaze:?}");
        let (start, then) = (largest_step(&steps[..60]), largest_step(&steps[60..]));
        assert!(start < 6.0 / 20.0 && then < 0.05, "{start} {then}");
    }

    #[test]
    fn a_change_of_source_eases_from_where_the_gaze_was() {
        // No pupils at first (the eye server gives none): its gaze as it is; then the pupils, 6 deg away, ease in
        let mut eyes = vec![(None, None); 50];
        eyes.extend(vec![(Some([6.0, 0.0]), Some([6.0, 0.0])); 60]);
        let mut gaze = PupilGaze::default();
        let maps = [map(), map()];
        let mut steps = Vec::new();
        for (i, (left, _)) in eyes.iter().enumerate() {
            let p = left.map_or([f32::NAN; 2], |l| add(pair(l[0], l[1]), [(i % 2) as f32 * 1e-6, 0.0]));
            steps.push(gaze.step(i as f64 * DT + 1.0, &maps, &extra(p, p), [true; 2], [0.0, 0.0]));
        }
        assert_eq!(steps[30].in_use, InUse::Valve);
        assert!(steps[30].gaze[0].abs() < 1e-6);
        let first = steps.iter().position(|step| step.in_use == InUse::Pupil).unwrap();
        assert!(steps[first].gaze[0] < 1.0, "{:?}", steps[first]);
        let eased = first + (BLEND_S / DT).ceil() as usize + 1;
        assert!((steps[eased].gaze[0] - 6.0).abs() < 1e-3, "{:?}", steps[eased]);
        // At most a twentieth of the 6 deg a sample (BLEND_S is 22.5 samples)
        assert!(largest_step(&steps) < 6.0 / 20.0, "{}", largest_step(&steps));
    }

    #[test]
    fn a_shut_eye_or_one_out_of_range_is_not_used() {
        let maps = [map(), map()];
        let mut gaze = PupilGaze::default();
        let open = second(&mut gaze, &maps, pair(2.0, 0.0), pair(2.0, 0.0), [true, false]);
        assert_eq!(open.in_use, InUse::Left);
        let mut gaze = PupilGaze::default();
        let far = pair(FIT_YAW_DEG + RANGE_MARGIN_DEG + 1.0, 0.0);
        assert_eq!(second(&mut gaze, &maps, far, pair(2.0, 0.0), [true; 2]).in_use, InUse::Right);
        let mut gaze = PupilGaze::default();
        let edge = pair(FIT_YAW_DEG + RANGE_MARGIN_DEG - 1.0, FIT_PITCH_DEG + RANGE_MARGIN_DEG - 1.0);
        assert_eq!(second(&mut gaze, &maps, edge, edge, [true; 2]).in_use, InUse::Pupil);
        // Both in range but far apart: neither (one of them is wrong)
        let mut gaze = PupilGaze::default();
        let (a, b) = (pair(-EYES_APART_DEG / 2.0 - 0.5, 0.0), pair(EYES_APART_DEG / 2.0 + 0.5, 0.0));
        assert_eq!(second(&mut gaze, &maps, a, b, [true; 2]).in_use, InUse::Valve);
        let mut gaze = PupilGaze::default();
        let (a, b) = (pair(-EYES_APART_DEG / 2.0 + 0.5, 0.0), pair(EYES_APART_DEG / 2.0 - 0.5, 0.0));
        assert_eq!(second(&mut gaze, &maps, a, b, [true; 2]).in_use, InUse::Pupil);
        // A still pair at the start is not used: it is not known to be a new one
        let mut gaze = PupilGaze::default();
        let still = extra(pair(2.0, 0.0), pair(2.0, 0.0));
        assert_eq!(gaze.step(0.0, &maps, &still, [true; 2], [0.0; 2]).in_use, InUse::Valve);
        assert_eq!(gaze.step(DT, &maps, &still, [true; 2], [0.0; 2]).in_use, InUse::Valve);
    }

    #[test]
    fn a_step_says_while_it_is_still_easing() {
        // Both pupils from the start (Valve before them): easing for BLEND_S, then the pupils' own; one eye shut for a
        // moment: easing again, both ways
        let maps = [map(), map()];
        let mut gaze = PupilGaze::default();
        let mut steps = Vec::new();
        for i in 0..90 {
            let p = add(pair(4.0, 0.0), [(i % 2) as f32 * 1e-5, 0.0]);
            let open = if (40..60).contains(&i) { [true, false] } else { [true; 2] };
            steps.push(gaze.step(f64::from(i) * DT, &maps, &extra(p, p), open, [0.0; 2]));
        }
        let easing = |range: std::ops::Range<usize>| steps[range].iter().map(|step| step.blending).collect::<Vec<_>>();
        let blend = (BLEND_S / DT).round() as usize;
        assert!(steps[1].in_use == InUse::Pupil && steps[1].blending);
        assert!(easing(1..blend - 1).iter().all(|b| *b) && easing(blend + 2..40).iter().all(|b| !*b));
        assert!(steps[40].in_use == InUse::Left && steps[40].blending && steps[58].blending);
        assert!(steps[60].in_use == InUse::Pupil && steps[60].blending && !steps[60 + blend + 2].blending);
    }

    #[test]
    fn time_going_back_starts_over_without_a_blend_out_of_bounds() {
        // Pupils at 6 deg, then the clock goes back while easing away from a switch: the gaze stays between the two
        // and the pupils come back as soon as they are seen moving
        let maps = [map(), map()];
        let mut gaze = PupilGaze::default();
        let mut outs = Vec::new();
        for i in 0..40 {
            let p = add(pair(6.0, 0.0), [(i % 2) as f32 * 1e-5, 0.0]);
            outs.push(gaze.step(100.0 + i as f64 * DT, &maps, &extra(p, p), [true; 2], [0.0; 2]));
        }
        assert!(outs.iter().all(|step| step.gaze[0] >= -0.01 && step.gaze[0] <= 6.01));
        let back = gaze.step(50.0, &maps, &extra(pair(6.0, 0.0), pair(6.0, 0.0)), [true; 2], [0.0; 2]);
        // Started over: no pupil yet (the pair not seen changing), the eye server's gaze, nothing held from before
        assert_eq!(back.in_use, InUse::Valve);
        assert!(back.gaze[0].abs() < 1e-6, "{back:?}");
        let p = add(pair(6.0, 0.0), [1e-5, 0.0]);
        let again = gaze.step(50.0 + DT, &maps, &extra(p, p), [true; 2], [0.0; 2]);
        assert_eq!(again.in_use, InUse::Pupil);
        assert!(again.gaze[0] >= 0.0 && again.gaze[0] <= 6.0, "{again:?}");
    }

    #[test]
    fn a_new_map_or_centre_and_leaving_the_pupil_source_ease_in() {
        let maps = [map(), map()];
        let mut gaze = PupilGaze::default();
        let mut time = 0.0;
        let mut last = None;
        let mut steps = Vec::new();
        for i in 0..80 {
            // A re-center moves both centres by 4 deg at sample 40
            let mut now = maps;
            if i >= 40 {
                now[0].center = [4.0, 0.0];
                now[1].center = [4.0, 0.0];
            }
            let p = add(pair(2.0, 0.0), [(i % 2) as f32 * 1e-6, 0.0]);
            let step = gaze.step(time, &now, &extra(p, p), [true; 2], [2.0, 0.0]);
            steps.push(step);
            last = Some(step.gaze);
            time += DT;
        }
        assert!((steps[39].gaze[0] - 2.0).abs() < 1e-3 && (steps[79].gaze[0] - 6.0).abs() < 1e-3);
        assert!(largest_step(&steps[30..]) < 4.0 / 20.0, "{}", largest_step(&steps[30..]));
        // Leaving the pupil source (gaze_source "valve"): from the gaze as it was to the eye server's (-3 deg) over
        // BLEND_S, then nothing (the eye server's as it is)
        let mut faded = Vec::new();
        for _ in 0..40 {
            faded.push(gaze.fade(time, [-3.0, 0.0]));
            time += DT;
        }
        let first = faded[0].unwrap();
        assert!((first[0] - last.unwrap()[0]).abs() < 1e-3, "{first:?}");
        let n = faded.iter().take_while(|gaze| gaze.is_some()).count();
        assert!((20..=24).contains(&n), "{n}");
        let values: Vec<f32> = faded[..n].iter().map(|gaze| gaze.unwrap()[0]).collect();
        assert!(values.windows(2).all(|pair| pair[0] - pair[1] < 9.0 / 20.0 && pair[1] <= pair[0]));
        assert!(faded[n..].iter().all(Option::is_none));
        // Nothing went out (the eye server's from the start): None at once, every time
        let mut idle = PupilGaze::default();
        assert!((0..5).all(|i| idle.fade(i as f64 * DT, [1.0, 1.0]).is_none()));
    }

    // A made-up self-calibration of the eye server's: its gaze turned by 25 degrees about straight ahead and shifted.
    fn turned_valve([x, y]: [f32; 2]) -> [f32; 2] {
        let (s, c) = 25f32.to_radians().sin_cos();
        [c * x - s * y + 12.0, s * x + c * y - 9.0]
    }

    // Looking about at sample i: up to 15 degrees to the sides, 10 up and down.
    fn about(i: usize) -> [f32; 2] {
        let a = i as f32 / 90.0;
        [15.0 * (0.7 * a).sin(), 10.0 * (1.1 * a).cos()]
    }

    const IDENTITY: EyeMap =
        EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0; 2], quad: NO_QUAD, bounds: None };

    #[test]
    fn with_both_pupils_missing_the_pupil_source_turns_the_eye_servers_gaze_onto_the_pupils() {
        let maps = [IDENTITY; 2];
        let off = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let (mut turned, mut shifted) = (PupilGaze::default(), PupilGaze::default());
        for i in 0..2700 {
            let (time, g) = (i as f64 * DT, about(i));
            turned.step_pupils(time, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
            shifted.step_eyes(time, &maps, [Some(g); 2], [true; 2], turned_valve(g), false, [true; 2], [false; 2]);
        }
        // Both pupils gone, looking elsewhere in turn, for minutes (nothing learnt meanwhile, nothing forgotten)
        for i in 2700..2700 + 90 * 180 {
            let (time, g) = (i as f64 * DT, about(i));
            let step = turned.step_pupils(time, &maps, [None; 2], [None; 2], [true; 2], turned_valve(g), true, false);
            if i > 2700 + 60 {
                assert_eq!(step.in_use, InUse::Valve);
                // (the slopes' pull towards none leaves a few degrees at the far places)
                assert!(off(step.gaze, g) < 3.0, "{i}: {:?} for {g:?}", step.gaze);
                // (half a minute of looking about, the newest counting most: 12.5 s old on average at its end)
                assert!((turned.turned().unwrap() - 12.5 - (i - 2699) as f64 * DT).abs() < 0.1, "{:?}", turned.turned());
            }
        }
        // (shifted only, as the eyeball source does it: up to several degrees off at the other places)
        let mut worst = 0f32;
        for i in 2700..2700 + 90 * 20 {
            let (time, g) = (i as f64 * DT, about(i));
            let step = shifted.step_eyes(time, &maps, [None; 2], [true; 2], turned_valve(g), false, [true; 2], [false; 2]);
            if i > 2700 + 60 {
                worst = worst.max(off(step.gaze, g));
            }
        }
        assert!(worst > 7.0, "{worst}");
    }

    #[test]
    fn an_old_turn_eases_back_to_the_shift_alone_and_a_glimpse_of_the_pupils_does_not_bring_it_back() {
        let maps = [IDENTITY; 2];
        let mut gaze = PupilGaze::default();
        for i in 0..2700 {
            let g = about(i);
            gaze.step_pupils(i as f64 * DT, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        // Both pupils gone, one place looked at, 20 samples a second: what is added to the shifted gaze as it gets old
        let valve = turned_valve([-14.0, 8.0]);
        let added = |gaze: &PupilGaze, step: Step| {
            let more = sub(step.gaze, sub(valve, gaze.valve_minus.unwrap()));
            more[0].hypot(more[1])
        };
        let (mut time, mut full, mut last) = (30.0, None, None);
        while time < 30.0 + 2400.0 {
            time += 0.05;
            let step = gaze.step_pupils(time, &maps, [None; 2], [None; 2], [true; 2], valve, true, false);
            if time < 31.0 {
                continue;
            }
            let (age, more) = (gaze.turn.age(time).unwrap(), added(&gaze, step));
            let full = *full.get_or_insert(more);
            assert!(full > 3.0, "{full}");
            let share = if age <= 600.0 { 1.0 } else { ((1800.0 - age) / 1200.0).max(0.0) as f32 };
            assert!((more - share * full).abs() < 0.01, "{age}: {more} of {full}");
            assert_eq!(gaze.turned(), (age < 1800.0).then_some(age));
            assert!(last.is_none_or(|last: f32| (more - last).abs() < 0.01), "{age}");
            last = Some(more);
        }
        // A tenth of a second with the pupils: still what was learnt 40 minutes ago
        for _ in 0..9 {
            time += DT;
            gaze.step_pupils(time, &maps, [Some([-14.0, 8.0]); 2], [None; 2], [true; 2], valve, true, false);
        }
        assert!(gaze.turn.age(time).unwrap() > 2300.0, "{:?}", gaze.turn.age(time));
        for _ in 0..90 {
            time += DT;
            gaze.step_pupils(time, &maps, [None; 2], [None; 2], [true; 2], valve, true, false);
        }
        assert_eq!((gaze.in_use, gaze.turned()), (Some(InUse::Valve), None));
        // A minute of them, looking about: learnt anew, in full
        for i in 0..5400 {
            time += DT;
            let g = about(i);
            gaze.step_pupils(time, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        assert!(gaze.turn.age(time).unwrap() < 500.0, "{:?}", gaze.turn.age(time));
    }

    #[test]
    fn the_pupils_back_after_a_while_tell_how_far_off_the_turn_and_the_shift_were() {
        let maps = [IDENTITY; 2];
        // (gone for this long; samples with a pupil after it; the first few of them off, as from under an opening lid; the
        // right eye shut for the first few)
        let told = |gone: f64, back: usize, wrong: usize, shut: usize, held: bool| {
            let mut gaze = PupilGaze::default();
            let mut told = Vec::new();
            let mut time = 0.0;
            for i in 0..2700 {
                time = i as f64 * DT;
                let g = about(i);
                gaze.step_pupils(time, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
                told.extend(gaze.back());
            }
            let g = [-14.0, 8.0];
            let valve = turned_valve(g);
            for _ in 0..(gone / DT) as usize {
                time += DT;
                gaze.step_pupils(time, &maps, [None; 2], [None; 2], [true; 2], valve, true, false);
                told.extend(gaze.back());
            }
            gaze.hold_turn(held);
            for i in 0..450 {
                time += DT;
                let seen = if i < wrong { [6.0, -4.0] } else { g };
                let own = [(i < back).then_some(seen); 2];
                let step = gaze.step_pupils(time, &maps, own, [None; 2], [true, i >= shut], valve, true, false);
                // Once, half a second after they came back with both eyes open
                assert!(gaze.back().is_none() || ((i - shut) as f64 * DT - BACK_S).abs() < 0.02, "{i} {step:?}");
                told.extend(gaze.back());
            }
            told
        };
        for (gone, wrong, shut) in [(60.0, 0, 0), (60.0, 10, 0), (900.0, 0, 0), (60.0, 0, 200)] {
            let told = told(gone, 450, wrong, shut, false);
            assert_eq!(told.len(), 1, "{told:?}");
            let Back { without, age, share, turned, shifted, plain, samples } = told[0];
            assert!((without - gone).abs() < 0.05 && (age - gone - 12.5).abs() < 0.2 && (44..=48).contains(&samples), "{told:?}");
            assert!((share - ((1800.0 - age) / 1200.0).min(1.0)).abs() < 1e-6, "{told:?}");
            // (the whole turn, however little of it was in use)
            assert!(turned < 3.0 && shifted > 4.0, "{told:?}");
            let [x, y] = sub(turned_valve([-14.0, 8.0]), [-14.0, 8.0]);
            assert!((plain - x.hypot(y)).abs() < 1e-3 && (plain - shifted).abs() > 1.0, "{told:?}");
        }
        // Nothing after a short time without them, when they are gone again at once, when an eye stays shut, or when a guest
        // test begins
        for (gone, back, shut, held) in [(5.0, 450, 0, false), (60.0, 10, 0, false), (60.0, 450, 300, false), (60.0, 450, 0, true)] {
            assert!(told(gone, back, 0, shut, held).is_empty(), "{gone} {back} {shut} {held}");
        }
    }

    #[test]
    fn the_comparison_is_told_once_whichever_source_takes_the_next_sample() {
        let maps = [IDENTITY; 2];
        let g = [-14.0, 8.0];
        let valve = turned_valve(g);
        // Learnt, a minute without the pupils, and back until the comparison is told
        let mut gaze = PupilGaze::default();
        let mut time = 0.0;
        for i in 0..2700 {
            time = i as f64 * DT;
            let g = about(i);
            gaze.step_pupils(time, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        let learnt = (gaze.clone(), time);
        for _ in 0..5400 {
            time += DT;
            gaze.step_pupils(time, &maps, [None; 2], [None; 2], [true; 2], valve, true, false);
        }
        for _ in 0..90 {
            time += DT;
            gaze.step_pupils(time, &maps, [Some(g); 2], [None; 2], [true; 2], valve, true, false);
            if gaze.back().is_some() {
                break;
            }
        }
        assert!(gaze.back().is_some());
        time += DT;
        // The next sample by the pupils again, the eyeball filter's angles, the eye server's pairs, or the eye server
        let next: [(&str, fn(&mut PupilGaze, f64, [f32; 2], [f32; 2])); 4] = [
            ("pupils", |gaze, time, g, valve| {
                gaze.step_pupils(time, &[IDENTITY; 2], [Some(g); 2], [None; 2], [true; 2], valve, true, false);
            }),
            ("eyes", |gaze, time, g, valve| {
                gaze.step_eyes(time, &[IDENTITY; 2], [Some(g); 2], [true; 2], valve, false, [true; 2], [false; 2]);
            }),
            ("pairs", |gaze, time, g, valve| {
                gaze.step(time, &[IDENTITY; 2], &extra(g, g), [true; 2], valve);
            }),
            ("valve", |gaze, time, _, valve| {
                assert!(gaze.fade(time, valve).is_some());
            }),
        ];
        for (name, next) in next {
            let mut gaze = gaze.clone();
            next(&mut gaze, time, g, valve);
            assert_eq!(gaze.back(), None, "{name}");
        }
        // A minute by the filter's angles is not one without the pupils
        let (mut gaze, mut time) = learnt;
        for _ in 0..5400 {
            time += DT;
            gaze.step_eyes(time, &maps, [Some(g); 2], [true; 2], valve, false, [true; 2], [false; 2]);
        }
        for _ in 0..450 {
            time += DT;
            gaze.step_pupils(time, &maps, [Some(g); 2], [None; 2], [true; 2], valve, true, false);
            assert_eq!(gaze.back(), None);
        }
    }

    #[test]
    fn an_eye_servers_gaze_learnt_at_one_place_is_only_shifted() {
        // The eyes on one dot (0.2 degrees of jitter) while learning: no slopes to learn, so the difference is the
        // shift alone, as before
        let maps = [IDENTITY; 2];
        let mut gaze = PupilGaze::default();
        for i in 0..900 {
            let g = [5.0 + 0.2 * (i as f32).sin(), 2.0 + 0.2 * (1.7 * i as f32).cos()];
            gaze.step_pupils(i as f64 * DT, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        let shift = sub([5.0, 2.0], turned_valve([5.0, 2.0]));
        let mut last = None;
        for i in 900..990 {
            let valve = turned_valve([-10.0, 8.0]);
            last = Some((gaze.step_pupils(i as f64 * DT, &maps, [None; 2], [None; 2], [true; 2], valve, true, false), add(valve, shift)));
        }
        let (step, want) = last.unwrap();
        assert!((step.gaze[0] - want[0]).abs() < 0.5 && (step.gaze[1] - want[1]).abs() < 0.5, "{step:?} {want:?}");
        // Nothing learnt at all: the eye server's as it is
        let mut fresh = PupilGaze::default();
        assert_eq!(fresh.step_pupils(0.0, &maps, [None; 2], [None; 2], [true; 2], [3.0, 4.0], true, false).gaze, [3.0, 4.0]);
    }

    #[test]
    fn a_sudden_change_between_the_two_gazes_is_in_the_shift_a_second_later_not_in_the_slopes_for_long() {
        // The eye server's gaze (or the pupils', as when the slip correction steps) stepping by 10 degrees 5 s before
        // both pupils go: no further off than the shift alone, wherever the eyes look then
        let maps = [IDENTITY; 2];
        let off = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        for step in [[10.0, 0.0], [0.0, -10.0]] {
            let (mut turned, mut shifted) = (PupilGaze::default(), PupilGaze::default());
            let valve = |i: usize| add(turned_valve(about(i)), if i >= 2700 - 450 { step } else { [0.0; 2] });
            for i in 0..2700 {
                let (time, own) = (i as f64 * DT, [Some(about(i)); 2]);
                turned.step_pupils(time, &maps, own, [None; 2], [true; 2], valve(i), true, false);
                shifted.step_eyes(time, &maps, own, [true; 2], valve(i), false, [true; 2], [false; 2]);
            }
            let (mut with, mut without) = (0f32, 0f32);
            for i in 2700..2700 + 90 * 20 {
                let time = i as f64 * DT;
                let a = turned.step_pupils(time, &maps, [None; 2], [None; 2], [true; 2], valve(i), true, false);
                let b = shifted.step_eyes(time, &maps, [None; 2], [true; 2], valve(i), false, [true; 2], [false; 2]);
                if i > 2700 + 60 {
                    (with, without) = (with.max(off(a.gaze, about(i))), without.max(off(b.gaze, about(i))));
                }
            }
            assert!(with < 4.0 && with < 0.6 * without, "{step:?}: {with} {without}");
        }
    }

    #[test]
    fn the_turn_adds_at_most_its_share_of_the_way_from_where_the_shift_was_learnt() {
        let mut turn = ValveTurn::default();
        turn.go_on(0.0, &[IDENTITY; 2]);
        assert_eq!(turn.further([10.0, 0.0]), None);
        for i in 0..2700 {
            let way = about(i);
            turn.learn(i as f64 * DT, DT, way, scaled(way, -3.0));
        }
        let far = turn.further([30.0, 0.0]).unwrap();
        assert!((far[0].hypot(far[1]) - 21.0).abs() < 1e-3 && far[0] < -20.0, "{far:?}");
        // ...and never more than TURN_MOST_DEG, the same way
        for way in [51.0, 60.0, 90.0] {
            let most = turn.further([way, 0.0]).unwrap();
            assert!((most[0].hypot(most[1]) - 35.0).abs() < 1e-3 && most[0] < -33.0, "{way}: {most:?}");
        }
        assert_eq!(turn.further([0.0; 2]), Some([0.0; 2]));
    }

    #[test]
    fn the_turn_is_learnt_only_from_an_eye_servers_gaze_of_its_own_with_both_eyes_open() {
        let maps = [IDENTITY; 2];
        for (open, valve_ok, moving, learns) in [
            ([true; 2], true, false, true),
            ([true; 2], false, false, false),
            ([true, false], true, false, false),
            ([true; 2], true, true, false),
        ] {
            let mut gaze = PupilGaze::default();
            for i in 0..900 {
                let g = about(i);
                gaze.step_pupils(i as f64 * DT, &maps, [Some(g); 2], [None; 2], open, turned_valve(g), valve_ok, moving);
            }
            assert_eq!(gaze.turn.age(10.0).is_some(), learns, "{open:?} {valve_ok} {moving}");
        }
    }

    #[test]
    fn the_turn_is_eased_in_and_out_as_an_eye_opens_and_shuts() {
        let maps = [IDENTITY; 2];
        let mut gaze = PupilGaze::default();
        for i in 0..2700 {
            let g = about(i);
            gaze.step_pupils(i as f64 * DT, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        let valve = turned_valve([-14.0, 8.0]);
        let steps: Vec<Step> = (2700..3000)
            .map(|i| {
                let open = [true, !(2800..2900).contains(&i)];
                let step = gaze.step_pupils(i as f64 * DT, &maps, [None; 2], [None; 2], open, valve, true, false);
                // (the hold ends at 2726 or 2727)
                assert!((2725..2729).contains(&i) || gaze.turned().is_some() == (i > 2727 && open[1]), "{i}");
                step
            })
            .collect();
        // (shut: only shifted, several degrees elsewhere)
        assert!((steps[190].gaze[0] - steps[90].gaze[0]).hypot(steps[190].gaze[1] - steps[90].gaze[1]) > 3.0);
        assert!(largest_step(&steps[50..]) < 0.6, "{}", largest_step(&steps[50..]));
    }

    #[test]
    fn the_eye_servers_own_pupils_stand_in_after_the_hold_eased_and_without_teaching() {
        let maps = [IDENTITY; 2];
        let mut gaze = PupilGaze::default();
        let mut steps = Vec::new();
        for i in 0..300 {
            // The left pupil gone from 100 on, both from 200 on; the eye server's own 2 degrees off each
            let own = [(i < 100).then_some([5.0, 1.0]), (i < 200).then_some([3.0, 1.0])];
            let stand_in = [(i >= 100).then_some([7.0, 1.0]), (i >= 200).then_some([5.0, 1.0])];
            steps.push(gaze.step_pupils(i as f64 * DT, &maps, own, stand_in, [true; 2], [-6.0, 0.0], true, false));
            assert_eq!(gaze.stood_in(), [i >= 227; 2], "{i}");
        }
        // The last gaze held first, as without it; the eye server's gaze never in between
        let names: Vec<InUse> = steps.iter().map(|step| step.in_use).collect();
        assert!(names[..100].iter().chain(&names[227..]).all(|n| *n == InUse::Pupil));
        assert!(names[100..200].iter().all(|n| *n == InUse::Right) && names[200..227].iter().all(|n| *n == InUse::Hold), "{names:?}");
        assert!((steps[99].gaze[0] - 4.0).abs() < 1e-3 && (steps[226].gaze[0] - 4.0).abs() < 1e-3, "{:?}", steps[226]);
        assert!((steps[299].gaze[0] - 6.0).abs() < 1e-3, "{:?}", steps[299]);
        assert!(largest_step(&steps[50..]) < 0.1, "{}", largest_step(&steps[50..]));
        // The differences are eyecam-rec's: left - right still 2, the eye server's still 10 off
        assert!((gaze.diff.unwrap()[0] - 2.0).abs() < 1e-3 && (gaze.valve_minus.unwrap()[0] + 10.0).abs() < 1e-3, "{gaze:?}");
        // One eye's alone: with the difference learnt, as one eye's own
        let one = gaze.step_pupils(300.0 * DT, &maps, [None; 2], [None, Some([5.0, 1.0])], [true; 2], [-6.0, 0.0], true, false);
        assert_eq!((one.in_use, gaze.stood_in()), (InUse::Right, [false, true]));
        // An eye shut: nothing stands in, the last gaze held; and not at once when it opens again
        let shut = gaze.step_pupils(301.0 * DT, &maps, [None; 2], [Some([9.0, 1.0]); 2], [true, false], [-6.0, 0.0], true, false);
        assert_eq!((shut.in_use, gaze.stood_in()), (InUse::Hold, [false; 2]));
        gaze.step_pupils(302.0 * DT, &maps, [None; 2], [Some([9.0, 1.0]); 2], [true; 2], [-6.0, 0.0], true, false);
        assert_eq!(gaze.stood_in(), [false; 2]);
        // eyecam-rec's own pupil goes first
        gaze.step_pupils(303.0 * DT, &maps, [Some([5.0, 1.0]); 2], [Some([9.0, 1.0]); 2], [true; 2], [-6.0, 0.0], true, false);
        assert_eq!(gaze.stood_in(), [false; 2]);
    }

    #[test]
    fn missing_samples_never_count_as_the_wait_for_the_eye_servers_own_pupils() {
        let maps = [IDENTITY; 2];
        // Both pupils gone from sample 100 on, the eye server's own there; samples missing before that sample, or during
        // the wait: (the first sample after the gap, its length in seconds)
        for (at, gap) in [(100, 0.15), (100, 0.24), (100, 0.35), (100, 2.0), (110, 0.24), (110, 0.35)] {
            let mut gaze = PupilGaze::default();
            for i in 0..200 {
                let time = i as f64 * DT + if i >= at { gap } else { 0.0 };
                let (own, stand_in) = ([(i < 100).then_some([3.0, 1.0]); 2], [(i >= 100).then_some([5.0, 1.0]); 2]);
                let step = gaze.step_pupils(time, &maps, own, stand_in, [true; 2], [-6.0, 0.0], true, false);
                let waited = (i as f64 - at as f64) * DT;
                assert!((waited - HOLD_S).abs() < 0.02 || gaze.stood_in() == [waited > HOLD_S; 2], "{at} {gap} {i}: {step:?}");
            }
            // In use already: they go on over it
            let step = gaze.step_pupils(199.0 * DT + gap + 0.2, &maps, [None; 2], [Some([5.0, 1.0]); 2], [true; 2], [-6.0, 0.0], true, false);
            assert_eq!((step.in_use, gaze.stood_in()), (InUse::Pupil, [true; 2]), "{at} {gap}");
        }
    }

    #[test]
    fn a_blink_a_pair_that_comes_and_goes_or_two_far_apart_never_stand_in() {
        let maps = [IDENTITY; 2];
        // Both pupils gone from sample 90 on: for 0.25 s only, with a pair missing every tenth sample, and with the two
        // eyes' places too far apart
        let there = |_: usize| [Some([9.0, 1.0]); 2];
        let cases: [(&str, usize, &dyn Fn(usize) -> [Option<[f32; 2]>; 2]); 3] = [
            ("blink", 112, &there),
            ("comes and goes", 400, &|i| if i % 10 == 0 { [None; 2] } else { there(i) }),
            ("apart", 400, &|_| [Some([15.0, 1.0]), Some([-15.0, 1.0])]),
        ];
        for (name, back, stand_in) in cases {
            let mut gaze = PupilGaze::default();
            for i in 0..450 {
                let gone = (90..back).contains(&i);
                let own = [(!gone).then_some([3.0, 1.0]); 2];
                let stands = if gone { stand_in(i) } else { [None; 2] };
                let step = gaze.step_pupils(i as f64 * DT, &maps, own, stands, [true; 2], [3.0, 1.0], true, false);
                assert_eq!(gaze.stood_in(), [false; 2], "{name} {i}");
                assert!((step.gaze[0] - 3.0).abs() < 1e-3, "{name} {i}: {step:?}");
            }
        }
    }

    #[test]
    fn the_turn_goes_on_over_a_gap_but_not_with_other_maps_after_long_or_over_a_guest() {
        let maps = [IDENTITY; 2];
        let mut learnt = PupilGaze::default();
        for i in 0..2700 {
            let g = about(i);
            learnt.step_pupils(i as f64 * DT, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        let end = 2700.0 * DT;
        let first = |gap: f64, maps: &[EyeMap; 2], guest: bool| {
            // (as main.rs does after a gap)
            let mut gaze = learnt.clone();
            gaze.reset();
            if guest {
                gaze.hold_turn(true);
                gaze.hold_turn(false);
            }
            // The pupils seen for half a second at one place, then gone while looking at another
            for i in 0..45 {
                let g = [5.0, 2.0];
                gaze.step_pupils(end + gap + i as f64 * DT, maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
            }
            let mut step = None;
            for i in 45..120 {
                let valve = turned_valve([-10.0, 8.0]);
                step = Some(gaze.step_pupils(end + gap + i as f64 * DT, maps, [None; 2], [None; 2], [true; 2], valve, true, false));
            }
            (step.unwrap().gaze, gaze.turn.way_way[0][0])
        };
        let near = |gaze: [f32; 2]| (gaze[0] + 10.0).hypot(gaze[1] - 8.0);
        let (gaze, before) = first(0.5, &maps, false);
        assert!(near(gaze) < 1.5, "{gaze:?}");
        // (a third of it kept: the pull weighs more)
        let (gaze, after) = first(90.0, &maps, false);
        assert!(near(gaze) < 3.0 && (after / before - 1.0 / 3.0).abs() < 0.01, "{gaze:?} {after} {before}");
        // Forgotten: the eye server's gaze as shifted at the first place
        let centred = [EyeMap { center: [1.0, 0.0], ..IDENTITY }; 2];
        for (gaze, sum) in [first(TURN_KEEP_S + 1.0, &maps, false), first(0.5, &centred, false), first(0.5, &maps, true)] {
            assert!(near(gaze) > 5.0 && sum < 1e-6, "{gaze:?} {sum}");
        }
    }

    #[test]
    fn a_guest_hold_neither_learns_nor_uses_the_turn() {
        let maps = [IDENTITY; 2];
        let mut gaze = PupilGaze::default();
        gaze.hold_turn(true);
        for i in 0..2700 {
            let g = about(i);
            gaze.step_pupils(i as f64 * DT, &maps, [Some(g); 2], [None; 2], [true; 2], turned_valve(g), true, false);
        }
        assert_eq!((gaze.turn.weight, gaze.turn.way_way), (0.0, [[0.0; 2]; 2]));
        for i in 2700..2800 {
            gaze.step_pupils(i as f64 * DT, &maps, [None; 2], [None; 2], [true; 2], turned_valve(about(i)), true, false);
            assert_eq!(gaze.turned(), None);
        }
        // (kept over a gap: it is told anew before every sample, and a gap doesn't end a test)
        gaze.reset();
        assert!(gaze.turn.held);
    }

    #[test]
    fn the_eyeball_source_combines_its_eyes_as_the_pupils_are_combined() {
        // Each eye's own direction through its map (here 1 degree each, the right eye's centre 2 degrees right): both
        // eyes their mean, one eye plus their last difference, neither held and then the eye server's, every change
        // eased from where the gaze was
        let identity = EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0, 0.0], quad: [[0.0; 3]; 2], bounds: None };
        let maps = [identity, EyeMap { center: [2.0, 0.0], ..identity }];
        let mut gaze = PupilGaze::default();
        let mut steps = Vec::new();
        for i in 0..400 {
            let left = (!(200..300).contains(&i)).then_some([5.0, 1.0]);
            let right = (!(100..300).contains(&i)).then_some([1.0, 1.0]);
            steps.push(gaze.step_eyes(i as f64 * DT, &maps, [left, right], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]));
        }
        let names: Vec<InUse> = steps.iter().map(|s| s.in_use).collect();
        assert!(names[..100].iter().all(|n| *n == InUse::Pupil));
        assert!((steps[99].gaze[0] - 4.0).abs() < 1e-3 && (steps[99].gaze[1] - 1.0).abs() < 1e-3, "{:?}", steps[99]);
        // The right eye gone at once (its filter says when): the left eye less half their difference
        assert!(names[100..200].iter().all(|n| *n == InUse::Left));
        assert!((steps[199].gaze[0] - 4.0).abs() < 0.05, "{:?}", steps[199]);
        assert!(names[200 + 1..200 + 26].iter().all(|n| *n == InUse::Hold));
        assert!(names[200 + 30..300].iter().all(|n| *n == InUse::Valve));
        assert!((steps[299].gaze[0] - 4.0).abs() < 0.05, "{:?}", steps[299]);
        assert!(names[300..].iter().all(|n| *n == InUse::Pupil));
        assert!(largest_step(&steps[50..]) < 0.05, "{}", largest_step(&steps[50..]));
        // Two eyes too far apart go to the eye server's gaze once they have been for APART_SAMPLES (no hold at where the
        // gaze was before; a one-sample blip of one eye stays held), while two missing ones are still held; the pupil
        // source holds both
        let mut gaze = PupilGaze::default();
        for i in 0..50 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        }
        let apart: Vec<InUse> = (0..4)
            .map(|k| {
                let time = (50 + k) as f64 * DT;
                gaze.step_eyes(time, &maps, [Some([25.0, 1.0]), Some([-5.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]).in_use
            })
            .collect();
        assert_eq!(apart, [InUse::Hold, InUse::Hold, InUse::Valve, InUse::Valve]);
        // ...and one sample apart, then together again: held, then both, the eye server's never used
        let blip = gaze.step_eyes(54.0 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        assert_eq!(blip.in_use, InUse::Pupil);
        let held = gaze.step_eyes(55.0 * DT, &maps, [Some([25.0, 1.0]), Some([-5.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        assert_eq!(held.in_use, InUse::Hold);
        let mut gaze = PupilGaze::default();
        for i in 0..50 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        }
        assert_eq!(gaze.step_eyes(50.0 * DT, &maps, [None, None], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]).in_use, InUse::Hold);
        let mut pupils = PupilGaze::default();
        let pmaps = [map(), map()];
        for i in 0..50 {
            let p = add(pair(2.0, 0.0), [(i % 2) as f32 * 1e-5, 0.0]);
            pupils.step(i as f64 * DT, &pmaps, &extra(p, p), [true; 2], [0.0; 2]);
        }
        let (a, b) = (pair(-EYES_APART_DEG / 2.0 - 0.5, 0.0), pair(EYES_APART_DEG / 2.0 + 0.5, 0.0));
        assert_eq!(pupils.step(50.0 * DT, &pmaps, &extra(a, b), [true; 2], [0.0; 2]).in_use, InUse::Hold);
        // The eye server's difference is not learnt while an eye moves fast, nor for VALVE_MINUS_FREEZE_S while it
        // differs by more than VALVE_MINUS_FREEZE_DEG from the one learnt (the eye server leading a hop); after that it is
        let mut gaze = PupilGaze::default();
        let shifted = |gaze: &mut PupilGaze, time: f64, valve: [f32; 2]| {
            let mut out = InUse::Pupil;
            let mut last = [0.0; 2];
            // (through the easing: APART_SAMPLES, then BLEND_S)
            for k in 0..30 {
                let s = gaze.step_eyes(time + k as f64 * DT, &maps, [Some([25.0, 1.0]), Some([-5.0, 1.0])], [true; 2], valve, false, [true; 2], [false; 2]);
                (out, last) = (s.in_use, s.gaze);
            }
            assert_eq!(out, InUse::Valve);
            last
        };
        for i in 0..100 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        }
        // The eye server jumps 10 degrees ahead of the eyes for 0.3 s while they move fast: nothing learnt
        for i in 100..127 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [4.0, 0.0], true, [true; 2], [false; 2]);
        }
        let mut probe = gaze.clone();
        let out = shifted(&mut probe, 127.0 * DT, [4.0, 0.0]);
        assert!((out[0] - 14.0).abs() < 1e-3, "{out:?}");
        // The same without the saccade: not learnt for the first VALVE_MINUS_FREEZE_S either...
        let mut quiet = PupilGaze::default();
        for i in 0..100 {
            quiet.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        }
        for i in 100..127 {
            quiet.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [4.0, 0.0], false, [true; 2], [false; 2]);
        }
        let out = shifted(&mut quiet.clone(), 127.0 * DT, [4.0, 0.0]);
        assert!((out[0] - 14.0).abs() < 1e-3, "{out:?}");
        // ...then learnt (a lasting change of the eye server's): the shifted eye server moves back toward the eyes
        for i in 127..400 {
            quiet.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [4.0, 0.0], false, [true; 2], [false; 2]);
        }
        let out = shifted(&mut quiet, 400.0 * DT, [4.0, 0.0]);
        assert!(out[0] < 8.0, "{out:?}");        // A shut eye, or one outside the fit's range, is not used
        let mut gaze = PupilGaze::default();
        assert_eq!(gaze.step_eyes(0.0, &maps, [Some([1.0, 0.0]), Some([2.0, 0.0])], [false, true], [0.0; 2], false, [true; 2], [false; 2]).in_use, InUse::Right);
        let mut gaze = PupilGaze::default();
        let far = [FIT_YAW_DEG + RANGE_MARGIN_DEG + 1.0, 0.0];
        assert_eq!(gaze.step_eyes(0.0, &maps, [Some(far), Some([2.0, 0.0])], [true; 2], [0.0; 2], false, [true; 2], [false; 2]).in_use, InUse::Right);
        // A frozen eye is not used. Both frozen together near where they were (the upper-left on the headset): the last
        // gaze from the eyes held for FROZEN_HOLD_S, then the eye server's, never the frozen gaze
        // (200 samples both eyes trusted at 5 and 3: the difference 2, the eye server's difference -10; then `n`
        // samples with the eyes frozen at 25 / 23 and the eye server at -6)
        let frozen_run = |frozen: [bool; 2], n: usize| {
            let mut gaze = PupilGaze::default();
            for i in 0..200 {
                gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
            }
            let mut last = None;
            for i in 200..200 + n {
                let eyes = [Some([25.0, 1.0]), Some([21.0, 1.0])];
                last = Some(gaze.step_eyes(i as f64 * DT, &maps, eyes, [true; 2], [-6.0, 0.0], false, [true; 2], frozen));
            }
            last.unwrap()
        };
        let both = frozen_run([true; 2], 60);
        assert_eq!(both.in_use, InUse::Valve);
        assert!(!both.blending && (both.gaze[0] - 4.0).abs() < 0.05, "{both:?}");
        // One frozen: the other eye with the difference learnt before, however old (not the eye server's)
        let one = frozen_run([false, true], 20);
        assert_eq!(one.in_use, InUse::Left);
        assert!((one.gaze[0] - 24.0).abs() < 0.05 || one.blending, "{one:?}");
        let later = frozen_run([false, true], 900);
        assert_eq!(later.in_use, InUse::Left);
        assert!(!later.blending && (later.gaze[0] - 24.0).abs() < 0.05, "{later:?}");
        // Released at once: the eyes again on the next sample (eased)
        let mut gaze = PupilGaze::default();
        for i in 0..100 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [true; 2]);
        }
        let back = gaze.step_eyes(100.0 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        assert_eq!(back.in_use, InUse::Pupil);
        // The two eyes' difference is learnt only while both are trusted (going by their ellipse): the right eye by its
        // pupil alone, 15 degrees off for 2 s, then gone: the left eye alone keeps the difference learnt before (5 - 3)
        for (trusted, expected) in [([true, false], 4.0f32), ([true; 2], -3.0)] {
            let mut gaze = PupilGaze::default();
            let mut i = 0;
            let mut step = |left, right, trusted| {
                i += 1;
                gaze.step_eyes(i as f64 * DT, &maps, [left, right], [true; 2], [0.0; 2], false, trusted, [false; 2])
            };
            for _ in 0..200 {
                step(Some([5.0, 1.0]), Some([1.0, 1.0]), [true; 2]);
            }
            for _ in 0..200 {
                step(Some([5.0, 1.0]), Some([-14.0, 1.0]), trusted);
            }
            let mut last = None;
            for _ in 0..60 {
                last = Some(step(Some([5.0, 1.0]), None, [true, false]));
            }
            let last = last.unwrap();
            assert_eq!(last.in_use, InUse::Left);
            assert!((last.gaze[0] - expected).abs() < 0.5, "trusted {trusted:?}: {:?}", last.gaze);
        }
    }

    #[test]
    fn both_frozen_hold_the_last_gaze_at_most_frozen_hold_s_then_the_eye_server_from_it_fading_over_valve_anchor_s() {
        // Both eyes trusted at 5 and 3 (the gaze 4; the eye server at -6, its difference -10), then both frozen at 25 /
        // 23 while the eye server reads 0 (shifted: 10), and 2 (shifted: 12) from half a second after the change
        let identity = EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0, 0.0], quad: [[0.0; 3]; 2], bounds: None };
        let maps = [identity, EyeMap { center: [2.0, 0.0], ..identity }];
        let mut gaze = PupilGaze::default();
        for i in 0..200 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
        }
        let last_good = 199.0 * DT;
        let mut since = None;
        for i in 200..400 {
            let time = i as f64 * DT;
            let after = time - last_good;
            let valve = [if after >= FROZEN_HOLD_S + 0.5 { 2.0 } else { 0.0 }, 0.0];
            let step = gaze.step_eyes(time, &maps, [Some([25.0, 1.0]), Some([21.0, 1.0])], [true; 2], valve, false, [true; 2], [true; 2]);
            if after <= FROZEN_HOLD_S {
                // The last gaze from the eyes, held (not the frozen gaze)
                assert_eq!(step.in_use, InUse::Hold, "{after}");
                assert!((step.gaze[0] - 4.0).abs() < 1e-4 && (step.gaze[1] - 1.0).abs() < 1e-4, "{after}: {step:?}");
                continue;
            }
            // Then the eye server's: from the gaze as last sent, its own moves followed, the offset (4 - 10) gone after
            // VALVE_ANCHOR_S, and no jump at the change
            assert_eq!(step.in_use, InUse::Valve, "{after}");
            let since = *since.get_or_insert(time);
            let left = (1.0 - (time - since) / VALVE_ANCHOR_S).max(0.0) as f32;
            let expected = valve[0] + 10.0 - 6.0 * left;
            assert!((step.gaze[0] - expected).abs() < 1e-3 && (step.gaze[1] - 1.0).abs() < 1e-3, "{after}: {step:?} {expected}");
            if time - since >= VALVE_ANCHOR_S {
                assert!(!step.blending && (step.gaze[0] - 12.0).abs() < 1e-4, "{after}: {step:?}");
            }
        }
        assert!(since.is_some_and(|s| s - last_good <= FROZEN_HOLD_S + DT), "{since:?}");
    }

    #[test]
    fn two_eyes_too_far_apart_or_both_missing_go_to_the_eye_server_without_the_anchor() {
        // Both eyes trusted at 5 and 3 (the gaze 4; the eye server at -6, its difference -10); then the eye server reads
        // 0 (shifted: 10) and the eyes either jump 30 degrees apart or are both gone: the eye server's shifted gaze once
        // the hold (apart: APART_SAMPLES; missing: HOLD_S) and the easing are over, with no anchor
        let identity = EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0, 0.0], quad: [[0.0; 3]; 2], bounds: None };
        let maps = [identity, EyeMap { center: [2.0, 0.0], ..identity }];
        for (eyes, settled_after) in [([Some([25.0, 1.0]), Some([-5.0, 1.0])], BLEND_S + 0.05), ([None, None], HOLD_S + BLEND_S + 0.05)] {
            let mut gaze = PupilGaze::default();
            for i in 0..200 {
                gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
            }
            for i in 200..300 {
                let time = i as f64 * DT;
                let step = gaze.step_eyes(time, &maps, eyes, [true; 2], [0.0, 0.0], false, [true; 2], [false; 2]);
                assert!(gaze.valve_anchor.is_none(), "{eyes:?} {i}");
                if time - 199.0 * DT >= settled_after {
                    assert_eq!(step.in_use, InUse::Valve, "{eyes:?} {i}");
                    assert!(!step.blending && (step.gaze[0] - 10.0).abs() < 1e-4, "{eyes:?} {i}: {step:?}");
                }
            }
        }
    }

    #[test]
    fn while_an_eye_has_its_ellipse_neither_the_frozen_hold_nor_the_anchored_eye_server_comes_in() {
        // The eye server swinging 20 degrees either way: both eyes in use, or one frozen and the other with the difference
        // learnt before; neither held nor the eye server's, and no anchor kept
        let identity = EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0, 0.0], quad: [[0.0; 3]; 2], bounds: None };
        let maps = [identity, EyeMap { center: [2.0, 0.0], ..identity }];
        let swing = |i: usize| [if (i / 30) % 2 == 0 { 20.0 } else { -20.0 }, 0.0];
        let mut gaze = PupilGaze::default();
        for i in 0..200 {
            let step = gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], swing(i), false, [true; 2], [false; 2]);
            assert!(i == 0 || step.in_use == InUse::Pupil, "{i}: {step:?}");
            assert!(i < 30 || (step.gaze[0] - 4.0).abs() < 1e-4, "{i}: {step:?}");
            assert!(gaze.valve_anchor.is_none());
        }
        for i in 200..400 {
            let step = gaze.step_eyes(i as f64 * DT, &maps, [Some([25.0, 1.0]), Some([21.0, 1.0])], [true; 2], swing(i), false, [true; 2], [false, true]);
            assert_eq!(step.in_use, InUse::Left, "{i}");
            assert!(i < 230 || (step.gaze[0] - 24.0).abs() < 1e-4, "{i}: {step:?}");
            assert!(gaze.valve_anchor.is_none());
        }
    }

    #[test]
    fn the_eyeball_source_learns_the_eye_servers_difference_only_from_trusted_eyes_and_never_an_old_eye_difference() {
        // (as above: the left eye 5, the right 1 + its centre 2; both trusted for 200 samples: the difference 2, the
        // eye server's difference -6 - 4 = -10)
        let identity = EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0, 0.0], quad: [[0.0; 3]; 2], bounds: None };
        let maps = [identity, EyeMap { center: [2.0, 0.0], ..identity }];
        let settled = || {
            let mut gaze = PupilGaze::default();
            for i in 0..200 {
                gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false; 2]);
            }
            gaze
        };
        // The eyes hop 20 degrees right; the right eye's filter goes by its pupil alone and stays where it was, the
        // left one too (both still in use, not yet frozen: refused frames do not count towards FROZEN_S) for 1 s while
        // the eye server follows the hop (14); then both count as frozen: the eye server's gaze less the difference
        // learnt before (14 + 10 = 24), not one learnt from the stuck eyes (14 - 4 = 10); read once the hold
        // (FROZEN_HOLD_S) and the anchor's fade (VALVE_ANCHOR_S) are over
        for trusted in [[true, false], [false, true], [false; 2]] {
            let mut gaze = settled();
            for i in 200..290 {
                gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [14.0, 0.0], false, trusted, [false; 2]);
            }
            let mut last = None;
            for i in 290..350 + ((FROZEN_HOLD_S + VALVE_ANCHOR_S) / DT).ceil() as usize {
                last = Some(gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [14.0, 0.0], false, trusted, [true; 2]));
            }
            let last = last.unwrap();
            assert_eq!(last.in_use, InUse::Valve);
            assert!(!last.blending && (last.gaze[0] - 24.0).abs() < 0.05, "trusted {trusted:?}: {last:?}");
        }
        // One eye in use and trusted: learnt as before (the eye server's lasting change taken in)
        let mut gaze = settled();
        for i in 200..600 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), None], [true; 2], [14.0, 0.0], false, [true, false], [false; 2]);
        }
        let mut last = None;
        for i in 600..660 {
            last = Some(gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), None], [true; 2], [14.0, 0.0], false, [true, false], [true, false]));
        }
        let last = last.unwrap();
        assert_eq!(last.in_use, InUse::Valve);
        assert!(last.gaze[0] < 10.0, "{last:?}");
        // A frozen eye that is missing anyway (outside the fit's range, not fresh): the other one with the difference
        // as well. The right eye gone for 1 s (the left alone with the difference, as ever), then back frozen but
        // outside the range: still the left with the 1 s old difference
        let mut gaze = settled();
        for i in 200..290 {
            gaze.step_eyes(i as f64 * DT, &maps, [Some([5.0, 1.0]), None], [true; 2], [-6.0, 0.0], false, [true, false], [false; 2]);
        }
        assert_eq!(gaze.step_eyes(290.0 * DT, &maps, [Some([5.0, 1.0]), None], [true; 2], [-6.0, 0.0], false, [true, false], [false; 2]).in_use, InUse::Left);
        let far = [FIT_YAW_DEG + RANGE_MARGIN_DEG + 1.0, 0.0];
        let missing = gaze.step_eyes(291.0 * DT, &maps, [Some([5.0, 1.0]), Some(far)], [true; 2], [-6.0, 0.0], false, [true, false], [false, true]);
        assert_eq!(missing.in_use, InUse::Left);
        // ...as with a fresh one
        let mut gaze = settled();
        let fresh = gaze.step_eyes(200.0 * DT, &maps, [Some([5.0, 1.0]), Some(far)], [true; 2], [-6.0, 0.0], false, [true, false], [false, true]);
        assert_eq!(fresh.in_use, InUse::Left);
        // A reset forgets the difference with the rest: one eye frozen right after it, the other alone as it reads
        let mut gaze = settled();
        gaze.reset();
        let after = gaze.step_eyes(200.0 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [false, true]);
        assert_eq!(after.in_use, InUse::Left);
        // Both frozen: the last gaze held (FROZEN_HOLD_S), then the eye server's
        let mut gaze = settled();
        let both = gaze.step_eyes(200.0 * DT, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [true; 2]);
        assert_eq!(both.in_use, InUse::Hold);
        let later = 199.0 * DT + FROZEN_HOLD_S + DT;
        let both = gaze.step_eyes(later, &maps, [Some([5.0, 1.0]), Some([1.0, 1.0])], [true; 2], [-6.0, 0.0], false, [true; 2], [true; 2]);
        assert_eq!(both.in_use, InUse::Valve);
    }

    #[test]
    fn the_log_says_each_change_at_most_every_few_seconds_and_the_shares_each_minute() {
        let mut log = SourceLog::default();
        // The eye server's gaze from the start says nothing
        assert!(log.note(0.0, None).is_empty());
        assert_eq!(log.note(0.1, Some(InUse::Pupil)), vec!["Gaze source: pupil".to_owned()]);
        // Changes within LOG_CHANGE_S are counted, and told with the next line
        assert!(log.note(1.0, Some(InUse::Hold)).is_empty());
        assert!(log.note(1.2, Some(InUse::Pupil)).is_empty());
        let lines = log.note(6.0, Some(InUse::Left));
        assert_eq!(lines, vec!["Gaze source: left (2 more changes since the last line)".to_owned()]);
        // A minute of samples: the shares
        let mut lines = Vec::new();
        let mut time = 6.0;
        while lines.is_empty() || !lines.last().unwrap_or(&String::new()).contains("over the last") {
            time += DT;
            lines = log.note(time, Some(InUse::Pupil));
        }
        let shares = lines.last().unwrap();
        assert!(shares.starts_with("Gaze source over the last 60 s: pupil "), "{shares}");
        assert!(shares.contains("eye server 0.0%"), "{shares}");
        assert!(shares.ends_with(" samples"), "{shares}");
        // The next minute, with the left eye by the eye server's own pupil in every other sample: said, and only there
        let mut minute = |log: &mut SourceLog, left: bool| {
            let mut n = 0;
            loop {
                time += DT;
                n += 1;
                log.note_fallback([left && n % 2 == 0, false], (left && n % 4 == 0).then_some(n as f64 / 100.0));
                if let Some(line) = log.note(time, Some(InUse::Pupil)).into_iter().find(|line| line.contains("over the last")) {
                    return line;
                }
            }
        };
        let shares = minute(&mut log, true);
        let end = " samples (by the eye server's own pupil: L 50.0%, R 0.0%) (eye server turned: 25.0%, by what was learnt up to 54 s before)";
        assert!(shares.ends_with(end), "{shares}");
        let shares = minute(&mut log, false);
        assert!(shares.ends_with(" samples"), "{shares}");
        // The pupils back twice within a minute: one line with the minute's, the longer time's; then no more
        let back = |without: f64| Back { without, age: without + 12.0, share: 0.5, turned: 2.04, shifted: 7.46, plain: 9.31, samples: 44 };
        log.note_back(Some(back(15.0)));
        log.note_back(Some(back(1212.0)));
        log.note_back(Some(back(30.0)));
        for (time, more) in [(time + 61.0, 1), (time + 122.0, 0)] {
            log.note_back(None);
            let lines = log.note(time, Some(InUse::Pupil));
            assert_eq!(lines.len(), 1 + more, "{lines:?}");
            assert_eq!(
                lines.get(1).map(String::as_str),
                (more == 1).then_some(
                    "Pupils back after 1212 s: the eye server's gaze 2.0 deg off theirs with its whole turn (learnt 1224 s before, \
                     50% of it in use), 7.5 only shifted, 9.3 as it is (medians of 44 samples, the longest of 3 such times)"
                )
            );
        }
    }
}

//! The live processing thread of `eyecam-rec --serve`: takes eye frames from the main (polling) thread, runs the
//! per-eye engines, publishes the shared memory, collects calibration samples and fits/stores calibrations.

use crate::driftlog;
use crate::glint;
use crate::glintlog;
use crate::live::{self, CalibFile, EyeEngine, Label, Params, Sample, UserParams};
use crate::liveshm::{self, LiveWriter};
use crate::preview::{self, Preview};
use crate::vision::{H, W};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// A new wear (HMD taken off and put back on) when an eye's frames stop for this long. An eye that looked worn over
/// its last frames before they stopped (as new_wear_hint sees it) keeps its open-eye levels in use while the new wear
/// learns its own, as with `relearn` (Worker::frames_stopped_for; the new wear starts once both eyes are seen again,
/// EYES_SEEN_S): otherwise the eye camera was left out for the 30 s
/// warm-up after every time the HMD was put back on (2026-11-02: off for 13 s, "same wear" from the hint, and the
/// re-center that followed failed three times on an eye the eye server read shut).
const NEW_WEAR_GAP: f64 = 10.0;
/// eyecam-rec also says when a new wear may have begun (`Msg::NewWear`): the eye frames came back after they stopped,
/// however short the gap, or the proximity sensor says worn after NEW_WEAR_OFF_S of not worn while the frames didn't
/// keep coming all through it (ProxOff). It is taken as one
/// (as after NEW_WEAR_GAP) unless an eye looks worn: the pupil in at least NEW_WEAR_KEEP_SHARE of its frames over the
/// last NEW_WEAR_LOOK_S, and the engine's iris radius within NEW_WEAR_R of the wear history's median (when there is a
/// history). Then the HMD was worn all along (the sensor reads 0 to 15 for a second or two while worn, looking up,
/// down or widening: the developer's calibrations of 2026-10-24), or the frames only paused. A calibration running
/// keeps its wear. The radius is there because an empty HMD can give pupils of its own (the engines learn the radius
/// only from pupils): after the empty HMD below, the first calibration ran at 34.5 px on the right eye against a
/// history median of 56.0 (62.8 on the left, median 60.5; how many pupils either eye had on the empty HMD is not
/// known). The developer's 13 recordings on the Frame (1370 s, free use and guided steps): the radius stays within
/// 0.82 to 1.18 of the median but for one eye's 2 s spike to 2.05, and no eye passed both checks in 1 s at a share of
/// 0.2 (43 s at 0.5, as free use loses the pupil looking far aside). 2026-10-24: after a restart the frames locked
/// with the HMD off (proximity 15.2) and the engines learnt the lens edge, levels and iris radius from 5 minutes of an empty HMD
/// (search window from x 117 instead of 180, contrast 33 instead of 85, the closed-lid check refusing the pupil);
/// the frames stopped for 5 s when it was put on, under NEW_WEAR_GAP, and three wear calibrations found the pupil
/// in 88 / 5, 130 / 13 and 162 / 85 of 486 normal frames (486 / 486 from a fresh engine).
pub const NEW_WEAR_OFF_S: f64 = 10.0;
const NEW_WEAR_LOOK_S: f64 = 10.0;
const NEW_WEAR_KEEP_SHARE: f64 = 0.2;
const NEW_WEAR_R: (f64, f64) = (0.75, 1.33);
/// A taking-off ends (a new wear, counted in headset_off_count) only once the eyes are seen again (EyesSeen): both eyes'
/// pupil in at least EYES_SEEN_SHARE of their frames over the last EYES_SEEN_S, or, the slow way in for eyes whose pupil
/// is found less often, in at least EYES_SEEN_SLOW_SHARE over the last EYES_SEEN_SLOW_S; each eye's frames running
/// without a break of EYES_SEEN_BREAK through it (EyeSeen). Until then the headset stays off: frames coming in without
/// the eyes are an HMD lying somewhere with its eye cameras on. On the developer's Frame (2026-11-29) a headset put on the desk read
/// 11.5 on the proximity sensor, just above SteamVR's cut (11.2), SteamVR started its eye cameras again, and 4 minutes
/// of desk frames came in: taken as worn again, counted, and this wear's calibration dropped, while the real pick-up
/// after it (a 4 s stop) went uncounted. Those desk frames had the pupil in 49% of the left eye's frames (iris radius
/// 84 px) and in none of the right eye's; worn, both eyes had it in 70 to 78% (48 to 52 px). Both eyes, not one: a
/// single eye's share doesn't tell a desk from a face, and neither does the iris radius over a second (one frame's
/// radius fit spreads to 0.65..2.2 of the wear's median in the developer's 11 recordings with a glint log,
/// 2026-11-14..19, and their 1 s medians left the 0.6..1.6 band often enough to fail half the worn seconds of one
/// recording), so there is no radius check here. In those recordings (guided steps, 37 to 447 s each) the rule held
/// at the first full second of every one, and its longest miss while worn was 1 to 17 s (eyes shut, looking far
/// aside, one eye losing the pupil): a re-wear is counted about a second after the eyes are first seen, later if they
/// are shut or squinted just then. The slow way in: eyes found in only a quarter to a half of their frames (a fit the
/// pupil search struggles with) can go seconds without the fast rule holding. Pupils dropped at random from the second
/// tester's two recordings and three of the developer's, down to about 37% of frames found: the fast rule alone took
/// 1 to 6 s and then missed for 8 to 45 s; at about 25% it never held. The slow one holds after 9 s (its window full),
/// and on all 31 of the developer's recordings and the tester's two, read with the fast one, the longest miss after
/// the first "seen" went from 17 s to 13 s (most under 3 s). The desk's right eye (no pupil at all) fails both. The
/// slow window starts over at the same break as the fast one: a stop of the frames is a stop whatever the window, and a
/// blink or a squint doesn't stop them. Limits: an eye whose pupil is found in under about a quarter of its frames, or
/// never (a camera that doesn't see that eye), keeps the headset off after the first taking-off for as long as that
/// lasts (no count, and the new wear waits; a calibration or `relearn` still ends it); a desk or case that gives both
/// eyes pupils in a quarter of their frames would still count. Squint, half-shut or shut eyes while worn never start an
/// off: this only holds back the end of one the frames or the sensor began.
const EYES_SEEN_S: f64 = 1.0;
const EYES_SEEN_SHARE: f64 = 0.5;
const EYES_SEEN_SLOW_S: f64 = 10.0;
const EYES_SEEN_SLOW_SHARE: f64 = 0.25;
const EYES_SEEN_BREAK: f64 = 0.25;
/// An eye's published values are marked invalid when its frames stop for this long.
const STALE_AFTER: f64 = 0.25;
/// status.json's pupil_l / pupil_r: the share of frames with the pupil over this many seconds; cam_fps: the frames
/// a second over this many seconds.
const PUPIL_SHARE_S: f64 = 2.0;
/// status.json's cam_fps is null once an eye's last frame is older than this (s).
const CAM_FPS_FRESH: f64 = 0.5;
/// `relearn`'s refusals: live processing off (camera_lids off, or no buffers), no eye video coming in, a calibration
/// running.
pub const RELEARN_NOT_LIVE: &str = "目の値を出していないので、普段の目を覚え直せない";
pub const RELEARN_NO_VIDEO: &str = "目の映像が来ていないので、普段の目を覚え直せない";
pub const RELEARN_CALIBRATING: &str = "校正中なので、普段の目を覚え直せない";
/// Pupils react together: both eyes' diameters differ by less than this (recordings: median 0.3-0.6 mm, 99th
/// percentile 1.3-1.8 mm, part of it a fixed per-eye scale difference).
const PUPIL_LR_MAX_MM: f64 = 1.5;

/// The usual left - right difference (mm) over the last minute: the two eyes' scales are not identical (each is
/// normalised by its own iris radius), so the check compares the difference to this offset.
#[derive(Default)]
struct PupilOffset {
    recent: std::collections::VecDeque<(f64, f64)>,
}

impl PupilOffset {
    fn push(&mut self, t: f64, d: f64) {
        self.recent.push_back((t, d));
        while self.recent.front().is_some_and(|x| t - x.0 > 60.0) {
            self.recent.pop_front();
        }
    }

    /// The median once a second's worth of pairs is in (`fps`: the cameras' frame rate; 90 pairs at 90 fps), else 0.
    fn value(&self, fps: f64) -> f64 {
        if self.recent.len() < (fps.round() as usize).max(12) {
            return 0.0;
        }
        let mut v: Vec<f64> = self.recent.iter().map(|x| x.1).collect();
        crate::vision::median(&mut v)
    }
}

/// One eye's pupil history for the left/right consistency check.
#[derive(Default)]
struct PupilTrack {
    /// (time, mm) of accepted values over the last 10 s.
    recent: std::collections::VecDeque<(f64, f64)>,
    /// The latest raw value (time, mm), accepted or not.
    latest: Option<(f64, f64)>,
    /// The last accepted (ratio, mm, dilation).
    held: Option<(f64, f64, f64)>,
}

impl PupilTrack {
    fn median(&self) -> f64 {
        let mut v: Vec<f64> = self.recent.iter().map(|x| x.1).collect();
        crate::vision::median(&mut v)
    }

    fn accept(&mut self, t: f64, o: &live::Out) {
        self.recent.push_back((t, o.pupil_mm));
        while self.recent.front().is_some_and(|x| t - x.0 > 10.0) {
            self.recent.pop_front();
        }
        self.held = Some((o.pupil_ratio, o.pupil_mm, o.pupil_dilation));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectKind {
    Wear,
    User,
    Pupil,
}

/// How many times the headset looked taken off and was then worn again since eyecam-rec started (status.json
/// `headset_off_count`; the panel's "Help train the AI" tells recordings made in one wear from ones with the headset
/// taken off between). Off for NEW_WEAR_OFF_S or more, as the new-wear hints see it: the eye frames stopped (idle with
/// live processing on, which keeps looking at them), or the proximity sensor read not worn after it had read worn (a
/// face it never reaches the threshold on never counts by it) while the eye frames didn't keep coming all through it
/// (the same rule as the proximity hint, ProxOff: a dip under the threshold while SteamVR's eye tracker kept running is
/// no taking-off). Measured on a clock that runs through suspend (taking the headset off lets the Frame sleep). One
/// taking-off counts once, when the headset is worn again: the frames back, or the sensor reading worn, whichever
/// comes first, and then (with live processing on) only once the worker has seen both eyes in the frames that came
/// after (Shared::eyes_seen, EYES_SEEN_S): frames without the eyes keep the taking-off open, so a headset lying on a
/// desk with its eye cameras running counts nothing, and the real pick-up after it counts this one taking-off.
///
/// The worker's new wears count too (worker_wear): a new-wear hint it took as one (no eye looked worn over the last
/// NEW_WEAR_LOOK_S, Worker::new_wear_hint), once both eyes are seen after it. Those see a taking-off the stretches here
/// miss: on the developer's Frame (2026-11-29 22:43) the headset held in hand for 18 s read 11.3 to 12.1 on the sensor
/// (SteamVR's cut 11.2) but for short dips, and SteamVR started its eye cameras again twice, stopping the frames for
/// 5 s and 4 s, so neither a stretch of NEW_WEAR_OFF_S nor a stop of it; the worker took the second "the eye frames
/// came back" as a new wear (no pupil in the last 10 s) and saw both eyes a second later. One taking-off counts once
/// whichever sees it, or both: a worker's while a taking-off here waits for the eyes is the eyes that end the wait; one
/// at the moment that ended a wait already counted here (its Shared::eyes_seen in that wait's span) is the same; and a
/// stretch here that ends after a count made since it began is the taking-off already counted. Limit: the worker also
/// takes "the eye frames came back" as a new wear when the eyes were shut for the 10 s before a pause of the frames
/// while worn (it did so before too, relearning), and that is counted once the eyes open.
#[derive(Debug, Default)]
pub struct OffCount {
    count: u64,
    frames_lost: Option<f64>,
    prox_off: ProxOff,
    prox_worn_seen: bool,
    /// A taking-off that ended, waiting for the eyes: Shared::eyes_seen when it ended.
    waiting: Option<u64>,
    /// The last count: when (boot clock s), and the span of Shared::eyes_seen it covered (from, to).
    last: Option<(f64, u64, u64)>,
    /// The latest time given (boot clock s).
    now: f64,
}

impl OffCount {
    /// The eye frames stopped at `now` (seconds on the boot clock; a later call before frames_back keeps the first).
    pub fn frames_lost(&mut self, now: f64) {
        self.frames_lost.get_or_insert(now);
    }

    /// The eye frames came back. `seen`: Shared::eyes_seen now, None with live processing off (no eyes to wait for:
    /// counted at once, as before).
    pub fn frames_back(&mut self, now: f64, seen: Option<u64>) {
        self.now = now;
        if let Some(began) = self.frames_lost.take().filter(|t| now - t >= NEW_WEAR_OFF_S) {
            self.worn_again(seen, began);
        }
    }

    /// A proximity reading: worn (above --prox-min), not worn, or None when it can't be read (ignored), with whether
    /// the eye frames kept coming since the last one (as ProxOff::reading); `seen` as for frames_back.
    pub fn prox(&mut self, worn: Option<bool>, frames: bool, now: f64, seen: Option<u64>) {
        self.now = now;
        self.prox_worn_seen |= worn == Some(true);
        let began = self.prox_off.since.map_or(now, |s| s.0);
        if worn.is_none() {
            // (the frames since the last reading still count for the stretch)
            self.prox_off.frames(frames);
        } else if self.prox_worn_seen && self.prox_off.reading(worn, frames, now) == Some(WornAgain::Hint) {
            self.worn_again(seen, began);
        }
    }

    /// The worker took a new-wear hint as a new wear and then saw both eyes (Shared::take_worker_wears: Shared::eyes_seen
    /// then), given at `now` (boot clock s): counted once, unless it is a taking-off counted here already.
    pub fn worker_wear(&mut self, seen_at: u64, now: f64) {
        self.now = now;
        if let Some(at) = self.waiting.take() {
            // (a taking-off here waits for the eyes: these are they)
            self.counted(at, seen_at.max(at));
        } else if self.last.is_some_and(|(t, from, to)| (from..=to).contains(&seen_at) || now - t < NEW_WEAR_OFF_S) {
            // (the eyes that ended a wait here already counted; or a new wear within NEW_WEAR_OFF_S of the last count,
            // the same taking-off: the frames came back with the eyes and it was counted, then the sensor's hint a few
            // seconds later finds both eyes seen but no eye looking worn over the last NEW_WEAR_LOOK_S, as the engines
            // were just started fresh and have no iris radius yet. No taking-off of its own is that short: none here
            // counts under NEW_WEAR_OFF_S, and the worker's needs NEW_WEAR_LOOK_S without a pupil.)
        } else {
            self.counted(seen_at, seen_at);
        }
    }

    /// The worker's new wears waiting in `shared` (Shared::take_worker_wears), taken at `now` (boot clock s): counted
    /// (worker_wear) when `counting`, else dropped. Idle counts them at each of its checks and just before a recording
    /// or calibration starts, and drops those pushed while one ran: nothing is counted during them (as the stretches
    /// here aren't watched then), and one counted afterwards would read as the headset taken off between two takes
    /// when it was in the middle of one (the panel's "Help train the AI" compares the counts at a take's start and end).
    /// What that can lose: a hint taken as a new wear just before the start whose eyes are seen only once it runs (the
    /// start then read waiting_for_eyes, so that take's start count was unknown anyway), or a calibration started while
    /// the worker waited (its start counts as the eyes seen).
    pub fn worker_wears(&mut self, shared: &Shared, now: f64, counting: bool) {
        for seen_at in shared.take_worker_wears() {
            if counting {
                self.worker_wear(seen_at, now);
            }
        }
    }

    /// Shared::eyes_seen now (None: live processing off): a taking-off waiting for the eyes counts once it has risen.
    pub fn eyes(&mut self, seen: Option<u64>) {
        match (self.waiting, seen) {
            (Some(at), Some(n)) if n <= at => {}
            // (seen, or live processing turned off meanwhile: nothing to wait for any more)
            (Some(at), n) => {
                self.waiting = None;
                self.counted(at, n.unwrap_or(at));
            }
            (None, _) => {}
        }
    }

    /// The times it was taken off and worn again.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Whether a taking-off is waiting for the eyes (for the log).
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// One taking-off ended: counted (now, or once the eyes are seen), and the other sign of it forgotten so it doesn't
    /// count again. One that ends while another waits for the eyes is the same one: the headset never looked worn in
    /// between.
    /// `began`: when its stretch began (boot clock s); one with a count since (the worker's) was that count.
    fn worn_again(&mut self, seen: Option<u64>, began: f64) {
        self.frames_lost = None;
        self.prox_off.forget();
        if self.last.is_some_and(|(t, _, _)| t >= began) && self.waiting.is_none() {
            return;
        }
        match seen {
            Some(n) => {
                self.waiting.get_or_insert(n);
            }
            None => {
                self.waiting = None;
                self.counted(0, 0);
            }
        }
    }

    /// One count, covering Shared::eyes_seen `from` to `to`.
    fn counted(&mut self, from: u64, to: u64) {
        self.count += 1;
        self.last = Some((self.now, from, to));
    }
}

/// The proximity sensor's new-wear hint ("the proximity sensor says worn again", `Msg::NewWear`): worn after
/// NEW_WEAR_OFF_S or more of not worn, unless the eye frames kept coming all through the not-worn stretch (idle: a
/// ring locked, and no slot without a change for its FRAMES_PAUSE, 1 s). Taking the headset off normally stops them:
/// SteamVR stops its eye tracker, and idle loses the ring LOST_AFTER later (on the developer's Frame, 2026-11-26..28,
/// 11 of SteamVR's "HMD off" with a ring locked, each followed by "eye frames stopped" 2 s later); a stop of a second
/// or more counts even when the ring isn't lost (the empty-headset put-on below NEW_WEAR_OFF_S stopped them for 5 s).
/// A reading that only dips while the frames run is a face the sensor reads low on: with --prox-min at SteamVR's own
/// cut (eyecam-rec's default) such dips are short, but at the old fixed 20 one person's Frame worn overnight (SteamVR
/// said worn for 9.9 h without a break) read a median of 17.5, at or below 20 in 68% of the samples, and the hint
/// came 909 times in 10 h, 863 of them taken as a new wear (the eyes shut: the engines and the wear's open-eye levels
/// reset, learnt again only from 30 s of open eyes). On the developer's Frame 221 of 236 hints over a week
/// (2026-11-21..28, at 20) came with the frames running for at least 10 s before them, 216 taken as a new wear. A
/// taking-off the frames show is a new wear by its own hints: "the eye frames came back" (after LOST_AFTER), and the
/// worker's NEW_WEAR_GAP. What isn't seen: a headset set aside with SteamVR's eye tracker still running (the sensor
/// above SteamVR's cut with nobody in it) and put back on without the frames stopping for a second.
#[derive(Debug, Default)]
pub struct ProxOff {
    /// Since when the sensor says not worn, and whether the eye frames have kept coming since.
    since: Option<(f64, bool)>,
}

/// What ProxOff::reading says when the sensor reads worn again after NEW_WEAR_OFF_S or more of not worn.
#[derive(Debug, PartialEq)]
pub enum WornAgain {
    /// Send the hint: the frames stopped meanwhile, or weren't coming at the start (no ring locked yet, live off).
    Hint,
    /// No hint: the frames kept coming all through these seconds of not worn.
    FramesKept(f64),
}

impl ProxOff {
    /// A proximity reading at `now` (worn above --prox-min, not worn, None when it can't be read), with whether the
    /// eye frames are coming in (a ring locked whose frames haven't stopped). Some at the end of a not-worn stretch of
    /// NEW_WEAR_OFF_S or more.
    pub fn reading(&mut self, worn: Option<bool>, frames: bool, now: f64) -> Option<WornAgain> {
        match worn {
            Some(true) => {
                let (since, kept) = self.since.take()?;
                let off = now - since;
                let kept = kept && frames;
                (off >= NEW_WEAR_OFF_S).then_some(if kept { WornAgain::FramesKept(off) } else { WornAgain::Hint })
            }
            Some(false) => {
                let s = self.since.get_or_insert((now, frames));
                s.1 &= frames;
                None
            }
            None => {
                self.since = None;
                None
            }
        }
    }

    /// Whether the eye frames kept coming since the last reading, for a reading that couldn't be made (None) but
    /// shouldn't end the stretch (OffCount).
    pub fn frames(&mut self, frames: bool) {
        if let Some(s) = self.since.as_mut() {
            s.1 &= frames;
        }
    }

    /// The sensor wasn't watched meanwhile (a recording or calibration): start over.
    pub fn forget(&mut self) {
        self.since = None;
    }
}

/// The eyes a user calibration went through with the standard look-down correction on (`default`) or with the
/// previous one kept (`previous`), and with the standard squint (`squint_default`) or the previous one
/// (`squint_previous`): UserOutcome's, for calib_result.json.
#[derive(Clone, Copy, Debug, Default)]
struct Fallbacks {
    default: [bool; 2],
    previous: [bool; 2],
    squint_default: [bool; 2],
    squint_previous: [bool; 2],
}

pub enum Msg {
    /// A raw frame of an anatomical eye (0 = L, 1 = R), 400x400 as stored; `upside_down`: its camera stores it upside
    /// down (the left eye's, see vision::UPSIDE_DOWN_EYE; decided by the camera, so --swap renaming the eyes does not
    /// move it, ring::Ring::upside_down). `pitch` and `open`: Valve's gaze pitch (degrees) and openness for that eye
    /// (NaN without them; the openness is a hint for the extended pupil search and goes into the drift log).
    Frame { eye: usize, upside_down: bool, t_cam_ns: u64, pitch: f32, open: f32, data: Vec<u8> },
    /// Start collecting labelled samples for a calibration.
    Collect(CollectKind),
    /// A protocol step began at `t0` (CLOCK_MONOTONIC_RAW seconds, the camera clock).
    Step { label: String, t0: f64, seconds: f64 },
    /// Fit what was collected and reply with a message to show (Ok) or the reason to redo (Err). With a directory,
    /// write calib_result.json (the values behind the result) and calib_samples.csv there.
    Finish(mpsc::Sender<Result<String, String>>, Option<PathBuf>),
    /// Drop what was collected (after writing the report into the directory, if given).
    Abort(Option<PathBuf>),
    /// Frames stopped (lost lock or no buffers): mark the outputs invalid now.
    Stale,
    /// A new wear may have begun (NEW_WEAR_OFF_S); why, for the log.
    NewWear(&'static str),
    SetLive(bool),
    /// Whether eyecam-rec holds the camera buffers (the shared memory's `live` needs both this and live on).
    Buffers(bool),
    /// `relearn`: start the auto baseline's warm-up again for both eyes (Worker::relearn); the reply is the reason
    /// when it can't.
    Relearn(mpsc::Sender<Result<(), String>>),
    Shutdown,
}

/// Whether the glint tracking runs (and a recording writes its glint log): settings.json `glints`, a `glint template`
/// asked for since eyecam-rec started (frameeyeosc's panel sends one after an eye fit only with its pupil_slip_correction
/// or gaze_guard trials on), or a `glints on <seconds>` that has not run out (frameeyeosc sends it again every few
/// seconds while its gaze_source "pupil" or its gaze error check wants the glints near each pupil). Off by default:
/// only those use the glints, and it costs every frame with a pupil (about 45-76 us a frame on the headset).
pub fn glints_on(shared: &Shared) -> bool {
    shared.glints.load(Ordering::Relaxed)
        || shared.glint_template.load(Ordering::Relaxed) > 0
        || shared.glints_leased(liveshm::clock_ns(libc::CLOCK_MONOTONIC))
}

/// What the main thread shows in status.json.
pub struct Shared {
    /// The widen sensitivity (f64 bits), set from ctl.sock and read by the worker on every frame.
    pub widen_sensitivity: AtomicU64,
    pub calib_state: AtomicU32,
    pub recalib_suggested: AtomicBool,
    /// Both eyes' auto baselines are known (calib_state bit 4), else the warm-up still needed, in ms.
    pub baseline_ready: AtomicBool,
    pub warmup_ms: AtomicU32,
    /// calib.json holds at least one successful wear calibration (the widen step history).
    pub calib_saved: AtomicBool,
    /// The first-time setup (a successful `calib wear`, measured widen or not) is done; until then calib_state never
    /// says the auto baseline is ready.
    pub setup_done: AtomicBool,
    /// The last `calib wear` of this run: 0 none (or it failed), 1 widen measured, 2 widen not caught (history step).
    pub last_calib_widen: AtomicU32,
    /// The eyes whose part of the last `calib wear` failed: bit 1 left, bit 2 right (both: the calibration failed;
    /// one: it went through, that eye kept its earlier levels).
    pub calib_failed_eye: AtomicU32,
    /// The eyes the last `calib user` of this run went through with the standard look-down correction on: bit 1
    /// left, bit 2 right (0: none this run, it failed, or both eyes' look down was measured).
    pub user_look_down_default: AtomicU32,
    /// ...and the eyes it went through with the previous user calibration's look-down correction kept on (the same
    /// bits; an eye is in one of the two at most).
    pub user_look_down_previous: AtomicU32,
    /// The eyes the last `calib user` of this run went through with the standard squint on (its squint was measured
    /// deeper than the closed eye, and there was no measured one before): the same bits.
    pub user_squint_default: AtomicU32,
    /// ...and those it went through with the previous user calibration's squint kept on.
    pub user_squint_previous: AtomicU32,
    /// Average processing time per frame over the last second, in microseconds.
    pub us_per_frame: AtomicU32,
    pub frames: AtomicU64,
    /// The frames so far at which both eyes were seen (EYES_SEEN_S; a calibration or `relearn` ending a taking-off
    /// adds one too): OffCount counts a taking-off once this has risen after it ended.
    pub eyes_seen: AtomicU64,
    /// The worker's new wears from a hint, each once both eyes were seen after it (Shared::eyes_seen then), for idle's
    /// OffCount::worker_wear.
    pub worker_wears: Mutex<Vec<u64>>,
    /// The worker waits to see both eyes before it starts a new wear (Worker::away; status.json waiting_for_eyes), with
    /// live processing on.
    pub away: AtomicBool,
    pub live_on: AtomicBool,
    /// Per eye, the share of the last PUPIL_SHARE_S of frames with the pupil (f32 bits; NaN: no frames, or live
    /// processing off). Counted as the calibration counts them.
    pub pupil_share: [AtomicU32; 2],
    /// Per eye, the frames a second its camera delivered over the last PUPIL_SHARE_S (f32 bits; camera timestamps,
    /// measured as the frames are taken from the buffers), and when the last one came (f64 bits, now_raw seconds).
    pub cam_fps: [AtomicU32; 2],
    pub cam_at: [AtomicU64; 2],
    /// The last `calib wear` (status.json `last_calib`): this run's, else the newest one saved under the data folder.
    pub last_calib: Mutex<Option<crate::status::LastCalib>>,
    /// The panel's eye preview is asked for until then (CLOCK_MONOTONIC ns; 0: off), set from ctl.sock (`preview on`
    /// renews it for preview::HOLD), and whether its file is there now (status.json `preview`).
    pub preview_until: AtomicU64,
    pub preview_on: AtomicBool,
    /// The drift log (`driftlog on` / `off` from ctl.sock), written by the worker as frames come.
    pub driftlog: Mutex<driftlog::Control>,
    /// The glint log (glintlog.rs): on while a recording runs (eyecam-rec's `record`), a row per frame from the worker.
    pub glintlog: Mutex<glintlog::Control>,
    /// The eyelid veto is on (settings.json `lid_veto`, followed while running), and what it did: CNN runs a second
    /// (both eyes) over the last second (f32 bits), vetoes fired, and the CNN's time per run (mean and max,
    /// microseconds), since the worker started.
    pub lid_veto: AtomicBool,
    /// `glint template` asks so many times so far: each new one has the worker take new glint templates (and any turns
    /// the glint tracking on until eyecam-rec stops, whatever `glints` says).
    pub glint_template: AtomicU32,
    /// The glint tracking and a recording's glint log are on (settings.json `glints`, followed while running; off by
    /// default: see glints_on).
    pub glints: AtomicBool,
    /// `glints on <seconds>`: the glint tracking stays on until then (CLOCK_MONOTONIC ns; 0: not asked).
    pub glints_until: AtomicU64,
    /// A pupil shrunk in bright light kept from reading closed (settings.json `small_pupil`, followed while running).
    pub small_pupil: AtomicBool,
    pub veto_runs_per_s: AtomicU32,
    pub veto_fired: AtomicU64,
    pub veto_us_mean: AtomicU32,
    pub veto_us_max: AtomicU32,
    /// The lower-lid trial is on (settings.json `lower_lid`, followed while running).
    pub lower_lid: AtomicBool,
    /// The widened-lid trial is on (settings.json `wide_line`, followed while running).
    pub wide_line: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            widen_sensitivity: AtomicU64::new(live::DEFAULT_WIDEN_SENSITIVITY.to_bits()),
            calib_state: AtomicU32::new(0),
            recalib_suggested: AtomicBool::new(false),
            baseline_ready: AtomicBool::new(false),
            warmup_ms: AtomicU32::new(0),
            calib_saved: AtomicBool::new(false),
            setup_done: AtomicBool::new(false),
            last_calib_widen: AtomicU32::new(0),
            calib_failed_eye: AtomicU32::new(0),
            user_look_down_default: AtomicU32::new(0),
            user_look_down_previous: AtomicU32::new(0),
            user_squint_default: AtomicU32::new(0),
            user_squint_previous: AtomicU32::new(0),
            us_per_frame: AtomicU32::new(0),
            frames: AtomicU64::new(0),
            eyes_seen: AtomicU64::new(0),
            worker_wears: Mutex::new(Vec::new()),
            away: AtomicBool::new(false),
            live_on: AtomicBool::new(false),
            pupil_share: [AtomicU32::new(f32::NAN.to_bits()), AtomicU32::new(f32::NAN.to_bits())],
            cam_fps: [AtomicU32::new(f32::NAN.to_bits()), AtomicU32::new(f32::NAN.to_bits())],
            cam_at: [AtomicU64::new(f64::NEG_INFINITY.to_bits()), AtomicU64::new(f64::NEG_INFINITY.to_bits())],
            last_calib: Mutex::new(None),
            preview_until: AtomicU64::new(0),
            preview_on: AtomicBool::new(false),
            driftlog: Mutex::new(driftlog::Control::default()),
            glintlog: Mutex::new(glintlog::Control::default()),
            lid_veto: AtomicBool::new(false),
            glint_template: AtomicU32::new(0),
            glints: AtomicBool::new(false),
            glints_until: AtomicU64::new(0),
            small_pupil: AtomicBool::new(true),
            veto_runs_per_s: AtomicU32::new(0f32.to_bits()),
            veto_fired: AtomicU64::new(0),
            veto_us_mean: AtomicU32::new(0),
            veto_us_max: AtomicU32::new(0),
            lower_lid: AtomicBool::new(false),
            wide_line: AtomicBool::new(false),
        }
    }
}

impl Shared {
    /// The worker's new wears since the last call (OffCount::worker_wear).
    pub fn take_worker_wears(&self) -> Vec<u64> {
        std::mem::take(&mut *self.worker_wears.lock().unwrap())
    }

    /// One of the worker's new wears, with Shared::eyes_seen now.
    fn worker_wear(&self) {
        let n = self.eyes_seen.load(Ordering::SeqCst);
        self.worker_wears.lock().unwrap().push(n);
    }

    pub fn widen_sensitivity(&self) -> f64 {
        f64::from_bits(self.widen_sensitivity.load(Ordering::Relaxed))
    }

    pub fn set_widen_sensitivity(&self, v: f64) {
        self.widen_sensitivity.store(v.to_bits(), Ordering::Relaxed);
    }

    /// `preview on` (for preview::HOLD from `now_ns`, CLOCK_MONOTONIC) or `preview off`.
    pub fn set_preview(&self, on: bool, now_ns: u64) {
        let until = if on { now_ns + preview::HOLD.as_nanos() as u64 } else { 0 };
        self.preview_until.store(until, Ordering::Relaxed);
    }

    /// `glints on <seconds>` at `now_ns` (CLOCK_MONOTONIC): the glint tracking on until then (replacing the last one).
    pub fn lease_glints(&self, seconds: u32, now_ns: u64) {
        self.glints_until.store(now_ns + u64::from(seconds) * 1_000_000_000, Ordering::Relaxed);
    }

    /// Whether a `glints on` keeps the glint tracking on at `now_ns` (CLOCK_MONOTONIC).
    pub fn glints_leased(&self, now_ns: u64) -> bool {
        now_ns < self.glints_until.load(Ordering::Relaxed)
    }

    /// Whether the panel's eye preview is asked for at `now_ns` (CLOCK_MONOTONIC).
    pub fn preview_wanted(&self, now_ns: u64) -> bool {
        now_ns < self.preview_until.load(Ordering::Relaxed)
    }

    /// The eye's recent pupil share (0..1), NaN when not known.
    pub fn pupil_share(&self, eye: usize) -> f64 {
        f32::from_bits(self.pupil_share[eye].load(Ordering::Relaxed)) as f64
    }

    /// Note a frame of camera `eye` taken at `t_cam` (s), handed over at `now` (now_raw s).
    pub fn note_camera_frame(&self, eye: usize, rate: &mut CamRate, t_cam: f64, now: f64) {
        let fps = rate.push(t_cam);
        self.cam_fps[eye].store((fps as f32).to_bits(), Ordering::Relaxed);
        self.cam_at[eye].store(now.to_bits(), Ordering::Relaxed);
    }

    /// The eye's camera frame rate at `now` (now_raw s): NaN without a frame in the last CAM_FPS_FRESH s.
    pub fn cam_fps(&self, eye: usize, now: f64) -> f64 {
        let at = f64::from_bits(self.cam_at[eye].load(Ordering::Relaxed));
        if now - at > CAM_FPS_FRESH { f64::NAN } else { f32::from_bits(self.cam_fps[eye].load(Ordering::Relaxed)) as f64 }
    }
}

/// One camera's frame rate: its frames (camera timestamps) over the last PUPIL_SHARE_S, in frames a second (NaN
/// with fewer than two). Starts over when the time goes back or the frames stop for a second.
#[derive(Default)]
pub struct CamRate {
    recent: std::collections::VecDeque<f64>,
}

impl CamRate {
    pub fn push(&mut self, t: f64) -> f64 {
        match self.recent.back() {
            // A frame of this eye arriving out of order: skip it rather than start over.
            Some(&b) if t <= b => return self.rate(b),
            // The video stopped for over a second: count from here.
            Some(&b) if t - b > 1.0 => self.recent.clear(),
            _ => {}
        }
        self.recent.push_back(t);
        while self.recent.front().is_some_and(|&f| t - f > PUPIL_SHARE_S) {
            self.recent.pop_front();
        }
        self.rate(t)
    }

    /// Frames per second over the kept frames, up to `t` (NaN with fewer than 2).
    fn rate(&self, t: f64) -> f64 {
        match (self.recent.len(), self.recent.front()) {
            (n, Some(&f)) if n >= 2 && t > f => (n - 1) as f64 / (t - f),
            _ => f64::NAN,
        }
    }
}

/// The recent frames of one eye: (time, pupil seen), for status.json's pupil share.
#[derive(Default)]
struct PupilSeen {
    recent: std::collections::VecDeque<(f64, bool)>,
    seen: usize,
}

impl PupilSeen {
    /// Add a frame and return the share with the pupil over the last `span` s.
    fn push(&mut self, t: f64, ok: bool, span: f64) -> f64 {
        self.recent.push_back((t, ok));
        self.seen += ok as usize;
        while self.recent.front().is_some_and(|x| t - x.0 > span) {
            let (_, old) = self.recent.pop_front().unwrap();
            self.seen -= old as usize;
        }
        self.share()
    }

    /// The share with the pupil over the frames kept (0 without any).
    fn share(&self) -> f64 {
        if self.recent.is_empty() { 0.0 } else { self.seen as f64 / self.recent.len() as f64 }
    }
}

/// One eye's frames over the last `span` s, for "the eyes seen again" after a taking-off (EyesSeen): started over at a
/// break of EYES_SEEN_BREAK in its frames.
struct EyeSeen {
    span: f64,
    share: f64,
    recent: std::collections::VecDeque<(f64, bool)>,
    seen: usize,
}

impl EyeSeen {
    fn new(span: f64, share: f64) -> Self {
        Self { span, share, recent: std::collections::VecDeque::new(), seen: 0 }
    }

    /// A frame at `t` (camera clock, s), with the pupil or not.
    fn push(&mut self, t: f64, ok: bool) {
        if self.recent.back().is_some_and(|x| !(t - x.0 < EYES_SEEN_BREAK)) {
            self.recent.clear();
            self.seen = 0;
        }
        self.recent.push_back((t, ok));
        self.seen += ok as usize;
        while self.recent.front().is_some_and(|x| t - x.0 > self.span) {
            let (_, old) = self.recent.pop_front().unwrap();
            self.seen -= old as usize;
        }
    }

    /// The share of the frames kept with the pupil (0 without any).
    fn share_now(&self) -> f64 {
        if self.recent.is_empty() { 0.0 } else { self.seen as f64 / self.recent.len() as f64 }
    }

    /// Seen at `t`: frames up to it (the last within EYES_SEEN_BREAK) running for nearly all of the span, the pupil
    /// in at least its share of them.
    fn seen(&self, t: f64) -> bool {
        match (self.recent.front(), self.recent.back()) {
            (Some(first), Some(last)) => {
                (t - last.0).abs() < EYES_SEEN_BREAK
                    && last.0 - first.0 >= 0.9 * self.span
                    && self.seen as f64 >= self.share * self.recent.len() as f64
            }
            _ => false,
        }
    }
}

/// Both eyes seen (EYES_SEEN_S): over the last second at EYES_SEEN_SHARE, or over the last EYES_SEEN_SLOW_S at
/// EYES_SEEN_SLOW_SHARE.
struct EyesSeen {
    fast: [EyeSeen; 2],
    slow: [EyeSeen; 2],
}

impl Default for EyesSeen {
    fn default() -> Self {
        let fast = || EyeSeen::new(EYES_SEEN_S, EYES_SEEN_SHARE);
        let slow = || EyeSeen::new(EYES_SEEN_SLOW_S, EYES_SEEN_SLOW_SHARE);
        Self { fast: [fast(), fast()], slow: [slow(), slow()] }
    }
}

impl EyesSeen {
    fn push(&mut self, eye: usize, t: f64, ok: bool) {
        self.fast[eye].push(t, ok);
        self.slow[eye].push(t, ok);
    }

    fn seen(&self, t: f64) -> bool {
        self.way(t).is_some()
    }

    /// Which way in holds at `t` ("fast" first), with each eye's share of frames with the pupil over its span, and the
    /// span: for the journal.
    fn way(&self, t: f64) -> Option<(&'static str, [f64; 2], f64)> {
        let shares = |w: &[EyeSeen; 2]| [w[0].share_now(), w[1].share_now()];
        if self.fast.iter().all(|e| e.seen(t)) {
            Some(("fast", shares(&self.fast), EYES_SEEN_S))
        } else if self.slow.iter().all(|e| e.seen(t)) {
            Some(("slow", shares(&self.slow), EYES_SEEN_SLOW_S))
        } else {
            None
        }
    }
}

/// A taking-off the worker waits to see the eyes after before it starts the new wear (EYES_SEEN_S): why, and the
/// open-eye levels kept for each eye that looked worn before the frames stopped (Worker::frames_stopped_for).
///
/// Only the count and the log wait: the engines' new wear doesn't, it goes as before the eye-seen check (at the stop,
/// and at each new-wear hint unless an eye looked worn over the last NEW_WEAR_LOOK_S, Worker::new_wear_hint). "Both
/// eyes seen" is read from the engines' own pupils, and an engine left running on frames without a face learns from
/// them (the lens edge and search window, the levels, the closed-lid check) and then misses the pupils of the face
/// that comes after: the eyes are never seen. The developer's Frame, 2026-11-29 22:00, with the new wear waiting for
/// the eyes (4189387..b71a7e1): eyecam started with the headset not on the face (pupils in 1% / 0% of a minute's
/// frames), the frames stopped and came back, the hint that used to start the engines fresh was folded into the
/// wait, and no pupil pair was found through 7 minutes of guided wears, until one slowly came back at 22:08:42
/// (a_taking_off_starts_the_engines_fresh draws it: a search window learnt from a dark band at x 282 never finds a
/// pupil at x 300; the 2026-10-24 empty HMD shows what 5 minutes of one do). Limits, as before 4189387: the frames
/// running on from a desk to a face without a stop start nothing over (no hint); and a hint keeps "same wear" when one
/// eye shows a pupil-like spot in NEW_WEAR_KEEP_SHARE of the last NEW_WEAR_LOOK_S and there is no iris-radius history to
/// refuse it (the 2026-11-29 19:11 desk gave the left eye 49%), so a wearer who never calibrated, picking the headset up
/// after such a desk stretch, goes on with engines taught by the desk (and is counted once the eyes are seen, if they
/// are).
struct Away {
    why: String,
    levels: [Option<(f64, f64)>; 2],
    /// A new-wear hint took it (or a part of it) as a new wear: counted through OffCount::worker_wear when it ends.
    hinted: bool,
}

/// What a new wear keeps of the eyes' open-eye levels, for the log.
fn kept_text(levels: [Option<(f64, f64)>; 2]) -> &'static str {
    match levels.map(|l| l.is_some()) {
        [true, true] => "both eyes keep their open-eye levels while learning them again",
        [true, false] => "L keeps its open-eye levels while learning them again",
        [false, true] => "R keeps its open-eye levels while learning them again",
        [false, false] => "learning it again",
    }
}

/// Cores worth pinning to: those with at least 3/4 of the largest cpu_capacity (the A720 / X4 cores here).
fn big_cores() -> Vec<usize> {
    let caps: Vec<(usize, u32)> = (0..64)
        .filter_map(|c| {
            let s = std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{c}/cpu_capacity")).ok()?;
            Some((c, s.trim().parse().ok()?))
        })
        .collect();
    let max = caps.iter().map(|c| c.1).max().unwrap_or(0);
    caps.into_iter().filter(|c| c.1 * 4 >= max * 3).map(|c| c.0).collect()
}

fn pin_to(cores: &[usize]) {
    if cores.is_empty() {
        return;
    }
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for &c in cores {
            libc::CPU_SET(c, &mut set);
        }
        libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set);
    }
}

/// The default calibration file, ~/.config/eyecam/calib.json.
pub fn calib_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".config/eyecam/calib.json")
}

/// Read the calibration file (a missing or unreadable one is empty). A file from before the eyes were anatomical
/// (no `"eyes": "anatomical"`: its L was the right eye) is read for the other eye and saved again with the marker,
/// so it is converted once. The file as it was is kept first as `calib.json.pre-anatomical` (pre_anatomical_path;
/// one already there is never overwritten): an older eyecam saves calib.json again without the marker, and a newer
/// one would then exchange its eyes a second time; that copy is the way back.
fn load_calib(path: &Path) -> CalibFile {
    let Ok(text) = std::fs::read_to_string(path) else { return CalibFile::default() };
    match CalibFile::parse_converting(&text) {
        Ok((file, false)) => file,
        Ok((file, true)) => {
            let backup = pre_anatomical_path(path);
            let kept = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)
                .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
            match kept {
                Ok(()) => eprintln!("eyecam-rec: kept {} as {}", path.display(), backup.display()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    eprintln!("eyecam-rec: {} is there already: left as it is", backup.display())
                }
                Err(e) => eprintln!("eyecam-rec: {}: {e}", backup.display()),
            }
            match save_calib(path, &file) {
                Ok(()) => eprintln!("eyecam-rec: {}: converted to anatomical eyes (its L and R were the other eye)", path.display()),
                Err(e) => eprintln!("eyecam-rec: {e}"),
            }
            file
        }
        Err(e) => {
            eprintln!("eyecam-rec: ignoring {}: {e}", path.display());
            CalibFile::default()
        }
    }
}

/// Where load_calib keeps a calibration file from before the eyes were anatomical: next to it, `.pre-anatomical`
/// added to its name (calib.json.pre-anatomical).
fn pre_anatomical_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".pre-anatomical");
    path.with_file_name(name)
}

fn save_calib(path: &Path, file: &CalibFile) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, file.to_json()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Wall-clock seconds (the drift log's `wall_unix`).
pub fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn stamp() -> String {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

struct Worker {
    writer: LiveWriter,
    shared: Arc<Shared>,
    calib_path: PathBuf,
    calib: CalibFile,
    engines: [EyeEngine; 2],
    params: [Params; 2],
    /// The widen sensitivity the params' curve was made from.
    sensitivity: f64,
    live: bool,
    buffers: bool,
    last_t: [f64; 2],
    last_seen: [Option<Instant>; 2],
    frames: [u64; 2],
    collect: Option<CollectKind>,
    steps: Vec<(Label, f64, f64)>,
    samples: [Vec<Sample>; 2],
    flipped: Vec<u8>,
    pupils: [PupilTrack; 2],
    pupil_seen: [PupilSeen; 2],
    /// The same over NEW_WEAR_LOOK_S, and each engine's last iris radius (px), for `new_wear_hint`.
    wear_seen: [PupilSeen; 2],
    wear_r: [f64; 2],
    /// Each engine's count of lens edges learnt again (live::LENS_RELEARN_S) last seen, for the journal.
    lens_relearns: [u32; 2],
    /// Each eye's last frames (EYES_SEEN_S), and a taking-off waiting for the eyes before its new wear.
    eyes: EyesSeen,
    away: Option<Away>,
    pupil_offset: PupilOffset,
    pub pupil_conflicts: u64,
    pub pupil_pairs: u64,
    mono_minus_raw: i64,
    offset_at: Instant,
    busy: Duration,
    busy_n: u32,
    busy_since: Instant,
    log_n: u64,
    log_us: u64,
    log_since: Instant,
    /// The panel's eye preview: each eye's picture while it is asked for.
    preview: Preview,
    /// The eyelid veto's CNN runs since busy_since, and since the start: runs, vetoes fired, total and longest time (us).
    veto_runs: u32,
    veto_n: u64,
    veto_fired: u64,
    veto_us: f64,
    veto_us_max: f64,
    /// The glints near each eye's pupil and the headset's slip from them (glint.rs), the `glint template` requests
    /// already taken, and the time spent on them since the last log line (us, frames, frames tracked).
    glint_find: glint::FindGlints,
    glint_track: [glint::Tracker; 2],
    glints: Vec<glint::Glint>,
    glint_asked: u32,
    glint_us: u64,
    glint_n: u64,
    glint_tracked: [u64; 2],
    /// The longest frame's glint time since the last log line (us).
    glint_max_us: u64,
    /// Each eye's template's time (CLOCK_MONOTONIC ns), worked out once when it is taken: mono_minus_raw is measured
    /// again every second and drifts (about 22 us a second on the Frame), and a time worked out again every frame
    /// changed every second, which a reader takes for a new template (2026-11-14 slip test 3).
    glint_template_mono: [u64; 2],
}

impl Worker {
    /// A worker that hasn't seen a frame yet (live on, no buffers).
    fn new(writer: LiveWriter, shared: Arc<Shared>, calib_path: PathBuf, calib: CalibFile, preview_path: PathBuf) -> Self {
        Self {
            writer,
            shared,
            calib_path,
            calib,
            engines: [EyeEngine::default(), EyeEngine::default()],
            params: [Params::default(); 2],
            sensitivity: f64::NAN,
            live: true,
            buffers: false,
            last_t: [f64::NEG_INFINITY; 2],
            last_seen: [None; 2],
            frames: [0; 2],
            collect: None,
            steps: Vec::new(),
            samples: [Vec::new(), Vec::new()],
            flipped: vec![0; W * H],
            pupils: [PupilTrack::default(), PupilTrack::default()],
            pupil_seen: [PupilSeen::default(), PupilSeen::default()],
            wear_seen: [PupilSeen::default(), PupilSeen::default()],
            wear_r: [f64::NAN; 2],
            lens_relearns: [0; 2],
            eyes: EyesSeen::default(),
            away: None,
            pupil_offset: PupilOffset::default(),
            pupil_conflicts: 0,
            pupil_pairs: 0,
            mono_minus_raw: 0,
            offset_at: Instant::now() - Duration::from_secs(5),
            busy: Duration::ZERO,
            busy_n: 0,
            busy_since: Instant::now(),
            log_n: 0,
            log_us: 0,
            log_since: Instant::now(),
            preview: Preview::new(preview_path),
            veto_runs: 0,
            veto_n: 0,
            veto_fired: 0,
            veto_us: 0.0,
            veto_us_max: 0.0,
            glint_find: glint::FindGlints::default(),
            glint_track: [glint::Tracker::default(), glint::Tracker::default()],
            glints: Vec::new(),
            glint_asked: 0,
            glint_us: 0,
            glint_n: 0,
            glint_tracked: [0; 2],
            glint_max_us: 0,
            glint_template_mono: [0; 2],
        }
    }

    fn calib_state(&self) -> u32 {
        let ready = self.calib.setup_done && self.engines.iter().all(EyeEngine::baseline_ready);
        self.params[0].wear.is_some() as u32 | (self.params[0].user.is_some() as u32) << 1 | (ready as u32) << 2
    }

    fn apply_calib(&mut self) {
        let hist = self.calib.history_params();
        for (e, p) in self.params.iter_mut().enumerate() {
            p.user = self.calib.user.map(|u| u[e]);
            p.hist = hist.map(|h| h[e]);
            p.pupil_measured = self.calib.pupil_measured;
        }
    }

    /// The auto baseline's progress and whether a step history exists, for status.json. While a relearn's warm-up
    /// runs, status.json says `warming` and counts it down, though the old levels stay in use (calib_state keeps 4).
    fn publish_baseline(&self) {
        let ready = self.engines.iter().all(|e| e.baseline_ready() && !e.relearning());
        let left = self.engines.iter().map(EyeEngine::warmup_remaining_s).fold(0.0, f64::max);
        self.shared.baseline_ready.store(ready, Ordering::Relaxed);
        self.shared.warmup_ms.store((left * 1000.0) as u32, Ordering::Relaxed);
        self.shared.calib_saved.store(!self.calib.history.is_empty(), Ordering::Relaxed);
        self.shared.setup_done.store(self.calib.setup_done, Ordering::Relaxed);
    }

    fn publish_state(&mut self) {
        self.publish_baseline();
        let state = self.calib_state();
        let recalib = self.engines.iter().any(|e| e.recalib_suggested);
        self.shared.calib_state.store(state, Ordering::Relaxed);
        self.shared.recalib_suggested.store(recalib, Ordering::Relaxed);
        let live = self.live && self.buffers;
        self.shared.live_on.store(live, Ordering::Relaxed);
        self.writer.update(|s| {
            s.calib_state = state;
            s.recalib_suggested = recalib as u32;
            s.live = live as u32;
        });
    }

    /// `relearn`: learn the relaxed eyes again, a new warm-up of the auto baseline for both eyes, while the eye video
    /// comes in. Unlike a new wear, this wear stays as it is: its calibration (params.wear, so calib_state bit 0 and
    /// the step and gap it measured), calib.json and its history (nothing is written), the geometry each engine learnt
    /// (lens edge, search window, iris radius, the closed-eye checks), the wearer's typical pitch, and the pupil
    /// checks. An eye with open-eye levels keeps using them (calib_state keeps bit 2; the eyelid, EyeWide and squint
    /// work as before) until its new ones are learnt, then moves over to those (EyeEngine::relearn); status.json says
    /// `baseline: warming` and counts the warm-up down meanwhile. Pressed again, the new warm-up starts over. An eye
    /// without levels yet warms up from the start as on a new wear (EyeWide and squint held at 0, blinks still show).
    fn relearn(&mut self) -> Result<(), String> {
        if !(self.live && self.buffers) {
            return Err(RELEARN_NOT_LIVE.into());
        }
        if self.collect.is_some() {
            return Err(RELEARN_CALIBRATING.into());
        }
        if self.last_seen.iter().all(Option::is_none) {
            return Err(RELEARN_NO_VIDEO.into());
        }
        // (asked for from the panel: the headset is worn)
        self.worn_now("relearn asked for");
        for e in &mut self.engines {
            e.relearn();
        }
        self.publish_state();
        eprintln!(
            "eyecam-rec: relearning the relaxed eyes ({:.0} s warm-up; this wear's calibration kept: {})",
            live::WARMUP_S,
            if self.params[0].wear.is_some() { "yes" } else { "none" }
        );
        Ok(())
    }

    fn invalidate(&mut self, eye: Option<usize>) {
        for e in 0..2 {
            if eye.is_none_or(|x| x == e) {
                self.pupil_seen[e] = PupilSeen::default();
                self.shared.pupil_share[e].store(f32::NAN.to_bits(), Ordering::Relaxed);
            }
        }
        self.writer.update(|s| {
            for (e, v) in s.eyes.iter_mut().enumerate() {
                if eye.is_none_or(|x| x == e) {
                    v.valid = 0;
                }
            }
        });
    }

    /// The HMD was off: a new wear. Its geometry and levels have to be learnt again.
    fn new_wear(&mut self) {
        for e in &mut self.engines {
            e.reset();
        }
        // (the headset sits differently now)
        for t in &mut self.glint_track {
            t.want_template();
        }
        for p in &mut self.params {
            p.wear = None;
        }
        self.pupils = [PupilTrack::default(), PupilTrack::default()];
        self.pupil_seen = [PupilSeen::default(), PupilSeen::default()];
        self.wear_seen = [PupilSeen::default(), PupilSeen::default()];
        self.wear_r = [f64::NAN; 2];
        self.pupil_offset = PupilOffset::default();
        self.last_t = [f64::NEG_INFINITY; 2];
    }

    /// Per eye, whether it looks worn over its last NEW_WEAR_LOOK_S of frames (its pupil share and iris radius), and
    /// what was seen, for the log.
    fn worn_eyes(&self) -> ([bool; 2], String) {
        let looks = |e: usize| {
            let share = self.wear_seen[e].share();
            let r = self.wear_r[e];
            let r_ok = self.params[e].hist.is_none_or(|h| r >= NEW_WEAR_R.0 * h.r_px && r <= NEW_WEAR_R.1 * h.r_px);
            (share >= NEW_WEAR_KEEP_SHARE && r_ok, format!("{}: pupil {:.0}%, iris radius {:.1} px", ["L", "R"][e], 100.0 * share, r))
        };
        let [(l, l_seen), (r, r_seen)] = [looks(0), looks(1)];
        ([l, r], format!("{l_seen}, {r_seen}"))
    }

    /// The frames stopped for `gap` s, longer than NEW_WEAR_GAP: a new wear, the engines starting fresh now (as before
    /// the eye-seen check; Away says why they can't wait), counted once both eyes are seen (EYES_SEEN_S, end_away;
    /// frames without them are an HMD lying somewhere with its eye cameras on). An eye that looked worn over its last
    /// frames before the stop keeps its open-eye levels in use while they are learnt again (as `relearn`), so the eye
    /// camera's eyelid goes on at once; they are kept for a fresh start while waiting too. This wear's calibration is
    /// gone.
    fn frames_stopped_for(&mut self, gap: f64) {
        if let Some(levels) = self.away.as_ref().map(|a| a.levels) {
            // (already waiting: the other eye's frames stopped with it, or an HMD lying somewhere stopped and came
            // back: a new wear again, as before the eye-seen check, with the levels taken before it was off)
            self.fresh_wear(levels);
            return;
        }
        let (worn, seen) = self.worn_eyes();
        let levels = [0, 1].map(|e| if worn[e] { self.engines[e].baseline_px() } else { None });
        self.fresh_wear(levels);
        // (after the hint's "same wear" when the frames come back: this one wins)
        eprintln!(
            "live: the eye frames had stopped for {gap:.0} s (over {NEW_WEAR_GAP} s): a new wear after all, this wear's calibration gone ({seen} over the last {NEW_WEAR_LOOK_S} s before): {}; counted once both eyes are seen",
            kept_text(levels)
        );
        self.away = Some(Away { why: format!("the eye frames had stopped for {gap:.0} s"), levels, hinted: false });
    }

    /// The engines start fresh, as at a new wear (this wear's calibration gone), an eye with `levels` keeping its
    /// open-eye levels in use while it learns them again.
    fn fresh_wear(&mut self, levels: [Option<(f64, f64)>; 2]) {
        self.new_wear();
        for (engine, levels) in self.engines.iter_mut().zip(levels) {
            if let Some((b, ap_n)) = levels {
                engine.seed_px(b, ap_n);
                engine.relearn();
            }
        }
    }

    /// A taking-off waited on ends (`how`: both eyes seen, a calibration or `relearn`): counted (OffCount, through
    /// Shared::eyes_seen), the engines as they are (their new wear began with it: Away).
    fn end_away(&mut self, how: &str) {
        let Some(away) = self.away.take() else {
            return;
        };
        if away.hinted {
            // (a taking-off the stretches of idle's OffCount may not have seen: OffCount::worker_wear)
            self.shared.worker_wear();
        }
        eprintln!("live: {how} ({}): the new wear goes on", away.why);
    }

    /// Both eyes seen at their latest frames (EYES_SEEN_S).
    fn eyes_seen_now(&self) -> bool {
        let t = self.last_t[0].max(self.last_t[1]);
        self.eyes.seen(t)
    }

    /// This eye's frame for EYES_SEEN_S: both eyes seen adds to Shared::eyes_seen (OffCount), and ends a taking-off
    /// waited on.
    fn eyes_frame(&mut self, eye: usize, t: f64, ok: bool) {
        self.eyes.push(eye, t, ok);
        if let Some((way, share, span)) = self.eyes.way(t) {
            self.shared.eyes_seen.fetch_add(1, Ordering::SeqCst);
            if self.away.is_some() {
                // (which way in, and each eye's share over it: the journal says how the wait ended)
                let how = format!(
                    "both eyes seen again ({way}: the pupil in L {:.0}% / R {:.0}% of the frames over the last {span:.0} s)",
                    100.0 * share[0],
                    100.0 * share[1]
                );
                self.end_away(&how);
            }
        }
    }

    /// The headset is worn (a calibration starts, `relearn`): a taking-off waited on ends, and OffCount takes it as
    /// the eyes seen.
    fn worn_now(&mut self, how: &str) {
        self.end_away(how);
        self.shared.eyes_seen.fetch_add(1, Ordering::SeqCst);
    }

    /// A `calib wear` went through: it saw this wear's eyes, so a taking-off begun in its middle (the frames stopped
    /// for over NEW_WEAR_GAP) is over and counted. (Its new wear began at the stop, before the calibration's fit; the
    /// calibration just made stays.)
    fn wear_calibrated(&mut self) {
        if let Some(a) = self.away.take() {
            // (the engines' new wear began at the stop: this only lets the count go in)
            eprintln!("live: a wear calibration went through; counted as worn again ({})", a.why);
            self.shared.eyes_seen.fetch_add(1, Ordering::SeqCst);
            if a.hinted {
                self.shared.worker_wear();
            }
        }
    }

    /// Shared::away (status.json waiting_for_eyes), after each message: only while live processing is on (off, nothing
    /// looks at the frames, so it doesn't say it waits for the eyes; the wait itself stays, for when it is on again).
    fn publish_away(&self) {
        self.shared.away.store(self.away.is_some() && self.live, Ordering::Relaxed);
    }

    /// The frames stopped (or aren't taken): the eyes are seen again only from frames after it.
    fn eyes_unseen(&mut self) {
        self.eyes = EyesSeen::default();
    }

    /// eyecam-rec's hint that a new wear may have begun (NEW_WEAR_OFF_S): a new wear unless a calibration is running
    /// or an eye looks worn (its pupil share and iris radius). The engines start fresh at once, as before the eye-seen
    /// check (Away says why they can't wait); it is counted once both eyes are seen (EYES_SEEN_S: until then the hint
    /// may be an HMD lying somewhere with its eye cameras on), at once when they are seen already, which only the
    /// proximity sensor's hint can find (frames that kept coming with the eyes in them): "the eye frames came back"
    /// comes after Msg::Stale, which started the eyes' seconds over, so it always waits for the frames after it. A hint
    /// while a taking-off is already waited on is part of it: the engines start fresh again by the same rule (no eye
    /// looked worn), and it is counted once. Returns whether it was taken as a new wear.
    fn new_wear_hint(&mut self, why: &str) -> bool {
        let (eyes, seen) = self.worn_eyes();
        if self.collect.is_some() {
            eprintln!("live: {why}; same wear (a calibration is running)");
            false
        } else if let Some(a) = self.away.as_ref() {
            let (why_away, levels) = (a.why.clone(), a.levels);
            if eyes.contains(&true) {
                eprintln!("live: {why}; same wear ({seen} over the last {NEW_WEAR_LOOK_S} s); still waiting to see both eyes ({why_away}) to count it");
                false
            } else {
                eprintln!(
                    "live: {why}; a new wear ({seen} over the last {NEW_WEAR_LOOK_S} s): learning it again; still waiting to see both eyes ({why_away}) to count it"
                );
                self.fresh_wear(levels);
                if let Some(a) = self.away.as_mut() {
                    a.hinted = true;
                }
                true
            }
        } else if eyes.contains(&true) {
            eprintln!("live: {why}; same wear ({seen} over the last {NEW_WEAR_LOOK_S} s)");
            false
        } else if self.eyes_seen_now() {
            eprintln!("live: {why}; a new wear ({seen} over the last {NEW_WEAR_LOOK_S} s): learning it again");
            self.new_wear();
            // (both eyes seen already: counted now, OffCount::worker_wear)
            self.shared.worker_wear();
            true
        } else {
            eprintln!(
                "live: {why}; a new wear ({seen} over the last {NEW_WEAR_LOOK_S} s): learning it again; counted once both eyes are seen"
            );
            self.new_wear();
            self.away = Some(Away { why: why.to_string(), levels: [None; 2], hinted: true });
            true
        }
    }

    fn frame(&mut self, eye: usize, upside_down: bool, t_cam_ns: u64, pitch: f32, open: f32, data: &[u8]) {
        if !self.live || data.len() != W * H {
            return;
        }
        let t = t_cam_ns as f64 * 1e-9;
        if t - self.last_t[eye] > NEW_WEAR_GAP && self.last_t[eye].is_finite() {
            self.frames_stopped_for(t - self.last_t[eye]);
        }
        self.last_t[eye] = t;
        self.last_seen[eye] = Some(Instant::now());
        let img: &[u8] = if upside_down {
            for y in 0..H {
                self.flipped[y * W..(y + 1) * W].copy_from_slice(&data[(H - 1 - y) * W..(H - y) * W]);
            }
            &self.flipped
        } else {
            data
        };
        let sens = self.shared.widen_sensitivity();
        if sens != self.sensitivity {
            self.sensitivity = sens;
            let (start, width) = live::wide_curve(sens);
            for p in &mut self.params {
                (p.tune.wide_start, p.tune.wide_width) = (start, width);
            }
        }
        let veto_on = self.shared.lid_veto.load(Ordering::Relaxed);
        let small_pupil = self.shared.small_pupil.load(Ordering::Relaxed);
        let lower_on = self.shared.lower_lid.load(Ordering::Relaxed);
        // (the widened-lid trial off while a calibration collects its frames: while it is a trial, a calibration made
        // with it on stores what one made with it off would)
        let wide_on = self.shared.wide_line.load(Ordering::Relaxed) && self.collect.is_none();
        for p in &mut self.params {
            p.tune.lid_veto = veto_on;
            p.tune.small_pupil = small_pupil;
            p.tune.lower_lid = lower_on;
            p.tune.wide_line = wide_on;
        }
        let started = Instant::now();
        let mut o = self.engines[eye].process_open(img, pitch as f64, open as f64, t, &self.params[eye]);
        let processed = started.elapsed();
        let (relearns, x_min) = self.engines[eye].lens_relearns();
        if relearns > self.lens_relearns[eye] {
            eprintln!(
                "live: {}: no pupil for {:.0} s: the lens edge learnt again from the frames from now on (search window from x {x_min:.0})",
                ["L", "R"][eye],
                live::LENS_RELEARN_S
            );
        }
        self.lens_relearns[eye] = relearns;
        if o.veto.ran {
            self.veto_runs += 1;
            self.veto_n += 1;
            self.veto_us += o.veto.us;
            self.veto_us_max = self.veto_us_max.max(o.veto.us);
        }
        self.veto_fired += o.veto.fired as u64;
        let started = Instant::now();
        self.check_pupils(eye, t, &mut o);
        // (a partial pupil of the fallback levels counts as seen here: the eye is open, in a squint or half-open, so
        // neither the panel's pupil share nor the new-wear check should read it as shut)
        let share = self.pupil_seen[eye].push(t, o.f.ok_pupil, PUPIL_SHARE_S);
        self.wear_seen[eye].push(t, o.f.ok_pupil, NEW_WEAR_LOOK_S);
        if o.r.is_finite() {
            self.wear_r[eye] = o.r;
        }
        self.shared.pupil_share[eye].store((share as f32).to_bits(), Ordering::Relaxed);
        {
            // The drift log, while on: what the engine just worked out, read only. Only handed to its thread here (no
            // disk under this lock; see driftlog::LiveLog)
            let mut drift = self.shared.driftlog.lock().unwrap();
            if drift.is_on() {
                let p = driftlog::Probe::of(&self.engines[eye], &o, &self.params[eye], t, open as f64);
                drift.push(eye, &p, unix_now());
            }
        }
        self.busy += processed + started.elapsed();
        // The panel's eye preview: this frame halved, with where the pupil was found and looked for, when one is due
        // (only while it is asked for; after the left / right pupil check, as the frame's values go out; its own time,
        // not live_ms)
        let img: &[u8] = if upside_down { &self.flipped } else { data };
        let wanted = self.shared.preview_wanted(liveshm::clock_ns(libc::CLOCK_MONOTONIC));
        let t_mono_now = (t_cam_ns as i64 + self.mono_minus_raw).max(0) as u64;
        self.preview.frame(wanted, eye, img, &o, t, t_mono_now);
        self.shared.preview_on.store(self.preview.is_on(), Ordering::Relaxed);
        self.busy_n += 1;
        self.frames[eye] += 1;
        if self.collect.is_some() {
            let label = self.steps.iter().rev().find(|(_, t0, sec)| t >= t0 + live::STEP_DELAY && t < t0 + sec).map(|s| s.0);
            if let Some(l) = label {
                let smp = self.engines[eye].calib_sample(l, &o, t);
                self.samples[eye].push(smp);
            }
        }
        if self.offset_at.elapsed() > Duration::from_secs(1) {
            let r0 = liveshm::clock_ns(libc::CLOCK_MONOTONIC_RAW);
            let m = liveshm::clock_ns(libc::CLOCK_MONOTONIC);
            let r1 = liveshm::clock_ns(libc::CLOCK_MONOTONIC_RAW);
            self.mono_minus_raw = m as i64 - ((r0 + r1) / 2) as i64;
            self.offset_at = Instant::now();
        }
        let t_mono = (t_cam_ns as i64 + self.mono_minus_raw).max(0) as u64;
        // The glints near the pupil and the headset's slip from them (only with a pupil: the opening is this frame's
        // then), while the glint tracking is on (glints_on; off, no slip: each eye's pupil centre still goes to the
        // glint part); a `glint template` asked for meanwhile has both eyes take a new template
        let asked = self.shared.glint_template.load(Ordering::Relaxed);
        if asked != self.glint_asked {
            self.glint_asked = asked;
            eprintln!("live: new glint templates asked for");
            for t in &mut self.glint_track {
                t.want_template();
            }
        }
        // (not a partial pupil of the fallback levels: feat::Features::gaze_pupil)
        let pupil = (o.f.gaze_pupil() && o.f.pupil_cx.is_finite()).then_some([o.f.pupil_cx as f32, o.f.pupil_cy as f32]);
        let tracking = glints_on(&self.shared);
        let slip = if tracking {
            let started = Instant::now();
            let img: &[u8] = if upside_down { &self.flipped } else { data };
            match pupil {
                Some(p) => {
                    let (open, open_x0) = self.engines[eye].opening();
                    self.glint_find.find(img, open, open_x0, W, H, p, o.f.iris_r as f32, &mut self.glints);
                }
                None => self.glints.clear(),
            }
            let before = self.glint_track[eye].template_id_now();
            let slip = self.glint_track[eye].frame(t, pupil, &self.glints);
            if slip.template_id != before {
                eprintln!(
                    "live: {} eye glint template {} ({} places)",
                    ["left", "right"][eye],
                    slip.template_id,
                    self.glint_track[eye].template().len()
                );
            }
            let glint_time = started.elapsed();
            self.busy += glint_time;
            self.glint_us += glint_time.as_micros() as u64;
            self.glint_max_us = self.glint_max_us.max(glint_time.as_micros() as u64);
            self.glint_n += 1;
            self.glint_tracked[eye] += slip.tracked as u64;
            if slip.template_id != before {
                self.glint_template_mono[eye] = ((slip.template_t * 1e9) as i64 + self.mono_minus_raw).max(0) as u64;
            }
            slip
        } else {
            self.glints.clear();
            glint::Slip::default()
        };
        let template_mono = self.glint_template_mono[eye];
        let frames = self.frames[eye];
        if tracking {
            // The glint log, while a recording runs: this frame's row handed to its thread (formatted and written
            // there; nothing at all while it is off)
            let mut log = self.shared.glintlog.lock().unwrap();
            if log.is_on() {
                let wear_t0 = self.engines[eye].wear_state().t_first;
                log.push(glintlog::Row::of(
                    eye,
                    frames,
                    t,
                    Some(t_mono),
                    unix_now(),
                    &o,
                    open as f64,
                    wear_t0,
                    &slip,
                    Some(template_mono),
                    &self.glints,
                ));
            }
        }
        // The glints near the pupil themselves, for frameeyeosc's gaze_source "pupil" (the glint points part; none while
        // the glint tracking is off or without a pupil)
        let pupil_vis = if pupil.is_some() { o.f.pupil_vis } else { f64::NAN };
        let points = liveshm::points_of(tracking && pupil.is_some(), &self.glints, o.r, pupil_vis);
        let state = self.calib_state();
        let recalib = self.engines.iter().any(|e| e.recalib_suggested);
        self.writer.update(|s| {
            s.t_mono_ns = s.t_mono_ns.max(t_mono);
            s.t_cam_raw_ns = s.t_cam_raw_ns.max(t_cam_ns);
            s.calib_state = state;
            s.recalib_suggested = recalib as u32;
            let v = &mut s.eyes[eye];
            v.t_mono_ns = t_mono;
            v.t_cam_raw_ns = t_cam_ns;
            v.frame_count = frames;
            v.valid = o.valid as u32;
            v.closed = o.closed as u32;
            v.eye_lid = o.eye_lid as f32;
            v.eye_wide = o.eye_wide as f32;
            v.eye_squint = o.eye_squint as f32;
            v.pupil_ratio = o.pupil_ratio as f32;
            v.pupil_mm = o.pupil_mm as f32;
            v.pupil_dilation = o.pupil_dilation as f32;
            v.confidence = o.confidence as f32;
            v.skin_up = o.skin_up as f32;
            v.aperture = o.aperture as f32;
            s.glint_version = liveshm::GLINT_VERSION;
            let g = &mut s.glint[eye];
            g.flags = pupil.is_some() as u32 | (slip.tracked as u32) << 1 | ((slip.template_id > 0) as u32) << 2;
            g.template_id = slip.template_id;
            g.template_mono_ns = if slip.template_id > 0 { template_mono } else { 0 };
            (g.pupil_x, g.pupil_y) = pupil.map_or((f32::NAN, f32::NAN), |p| (p[0], p[1]));
            (g.slip_x, g.slip_y) = (slip.offset[0], slip.offset[1]);
            g.matches = slip.matches;
            g.since_good = slip.since_good;
            g.glints = slip.glints;
            // The pupil's outline of the same frame (feat::Pupil::outline; NaN without a pupil or an outline)
            s.shape_version = liveshm::SHAPE_VERSION;
            s.flipped = (s.flipped & !(1 << eye)) | (u32::from(upside_down) << eye);
            let nan = f32::NAN;
            s.shape[eye] = match pupil {
                Some(_) => liveshm::LiveShape {
                    a: o.f.outline_a as f32,
                    b: o.f.outline_b as f32,
                    angle_deg: o.f.outline_angle_deg.rem_euclid(180.0) as f32,
                    vis: o.f.outline_vis as f32,
                },
                None => liveshm::LiveShape { a: nan, b: nan, angle_deg: nan, vis: nan },
            };
            // The lower-lid trial: NaN with the switch off (Out::lower_lid is NaN then)
            s.lower_version = liveshm::LOWER_VERSION;
            s.lower_lid[eye] = o.lower_lid as f32;
            // The iris radius this frame measured (NaN when it did not)
            s.iris_version = liveshm::IRIS_VERSION;
            s.iris_r[eye] = live::measured_limbus_r(&o.f) as f32;
            s.points_version = liveshm::POINTS_VERSION;
            s.points[eye] = points;
            // The running limbus radius the iris fit chose against (NaN before it has one)
            s.limbus_version = liveshm::LIMBUS_VERSION;
            s.limbus_ref[eye] = o.limbus_ref as f32;
        });
        self.shared.frames.fetch_add(1, Ordering::Relaxed);
        // (last: a new wear it starts takes effect from the next frame)
        self.eyes_frame(eye, t, o.f.ok_pupil);
        self.shared.calib_state.store(state, Ordering::Relaxed);
        self.publish_baseline();
        self.shared.recalib_suggested.store(recalib, Ordering::Relaxed);
    }

    /// Write calib_result.json and calib_samples.csv for a calibration attempt, and log the per-eye values. A wear
    /// calibration's becomes status.json's `last_calib` too. `failed_eye`: "L" / "R" / "LR" / "" (calib_failed_eye).
    fn report(
        &self,
        dir: Option<&Path>,
        kind: CollectKind,
        samples: &[Vec<Sample>; 2],
        result: &Result<String, String>,
        params: Option<String>,
        failed_eye: &str,
        fallbacks: Fallbacks,
    ) {
        let (values, lines) = match kind {
            CollectKind::Wear => live::wear_report(samples),
            CollectKind::User => match (self.params[0].wear, self.params[1].wear) {
                (Some(l), Some(r)) => live::user_report(samples, &[l, r]),
                _ => ("null".into(), vec!["calib user: no wear calibration this wear".into()]),
            },
            CollectKind::Pupil => ("null".into(), Vec::new()),
        };
        for l in &lines {
            eprintln!("{l}");
        }
        let (ok, message) = match result {
            Ok(m) => (true, m.as_str()),
            Err(m) => (false, m.as_str()),
        };
        let kind_name = match kind {
            CollectKind::Wear => "wear",
            CollectKind::User => "user",
            CollectKind::Pupil => "pupil",
        };
        let json = format!(
            "{{\n  \"kind\": \"{kind_name}\",\n  {},\n  \"time\": {},\n  \"ok\": {ok},\n  \"failed_eye\": {},{}{}\n  \"message\": {},\n  \"values\": {values},\n  \"params\": {}\n}}\n",
            live::JSON_EYES_ANATOMICAL,
            crate::json::string(&stamp()),
            crate::json::string(failed_eye),
            live::look_down_json(kind == CollectKind::User, fallbacks.default, fallbacks.previous),
            live::squint_json(kind == CollectKind::User, fallbacks.squint_default, fallbacks.squint_previous),
            crate::json::string(message),
            params.unwrap_or_else(|| "null".into())
        );
        if kind == CollectKind::Wear {
            *self.shared.last_calib.lock().unwrap() = crate::status::LastCalib::from_result(&json);
        }
        let Some(dir) = dir else { return };
        if let Err(e) = std::fs::write(dir.join("calib_result.json"), json) {
            eprintln!("eyecam-rec: calib_result.json: {e}");
        }
        if let Err(e) = std::fs::write(dir.join("calib_samples.csv"), live::samples_csv(samples)) {
            eprintln!("eyecam-rec: calib_samples.csv: {e}");
        }
    }

    /// Both eyes' pupils should agree within PUPIL_LR_MAX_MM (after the usual per-eye offset). When they do not, the
    /// eye whose value is further from its own last 10 s holds its last accepted value (with lower confidence) until
    /// they agree again. Only fresh values count (the engine holds the pupil while it is not seen whole).
    fn check_pupils(&mut self, eye: usize, t: f64, o: &mut live::Out) {
        if !(o.f.ok_pupil && o.pupil_mm.is_finite() && !o.closed) {
            return;
        }
        if self.pupils[eye].latest.is_some_and(|(_, m)| m == o.pupil_mm) {
            // Held by the engine (pupil not seen whole): nothing new to compare.
            return;
        }
        self.pupils[eye].latest = Some((t, o.pupil_mm));
        let other = 1 - eye;
        let offset = self.pupil_offset.value(self.engines[eye].fps());
        // Left minus right, whichever eye this is.
        let lr = |mine: f64, theirs: f64| if eye == 0 { mine - theirs } else { theirs - mine };
        let conflict = match self.pupils[other].latest {
            Some((to, mo)) if (t - to).abs() < 0.05 => {
                self.pupil_pairs += 1;
                let d = lr(o.pupil_mm, mo);
                if (d - offset).abs() <= PUPIL_LR_MAX_MM {
                    self.pupil_offset.push(t, d);
                    false
                } else {
                    let (me, mo_med) = (self.pupils[eye].median(), self.pupils[other].median());
                    // No history yet on one side: trust neither more than the other, keep this eye's value.
                    me.is_finite() && mo_med.is_finite() && (o.pupil_mm - me).abs() > (mo - mo_med).abs()
                }
            }
            _ => false,
        };
        if conflict {
            self.pupil_conflicts += 1;
            if let Some((ratio, mm, dil)) = self.pupils[eye].held {
                (o.pupil_ratio, o.pupil_mm, o.pupil_dilation) = (ratio, mm, dil);
            }
            o.confidence *= 0.5;
        } else {
            self.pupils[eye].accept(t, o);
        }
    }

    fn finish(&mut self, dir: Option<PathBuf>) -> Result<String, String> {
        let kind = self.collect.take().ok_or("校正中じゃない")?;
        let samples = std::mem::take(&mut self.samples);
        self.steps.clear();
        let mut params = None;
        let mut fallbacks = Fallbacks::default();
        let result = self.fit(kind, &samples, &mut params, &mut fallbacks);
        if kind == CollectKind::Wear && result.is_err() {
            self.shared.last_calib_widen.store(0, Ordering::Relaxed);
        }
        if kind == CollectKind::Wear && result.is_ok() {
            self.wear_calibrated();
        }
        let failed_eye = match kind {
            CollectKind::Wear => ["", "L", "R", "LR"][(self.shared.calib_failed_eye.load(Ordering::Relaxed) & 3) as usize],
            _ => "",
        };
        self.report(dir.as_deref(), kind, &samples, &result, params, failed_eye, fallbacks);
        self.publish_state();
        result
    }

    /// Fit and save a calibration. `fallbacks`: the eyes of a user calibration that went through with the standard
    /// look-down correction or squint, or the previous one.
    fn fit(
        &mut self,
        kind: CollectKind,
        samples: &[Vec<Sample>; 2],
        params_out: &mut Option<String>,
        fallbacks: &mut Fallbacks,
    ) -> Result<String, String> {
        let samples = samples.clone();
        match kind {
            CollectKind::Wear => {
                // A widen that was not caught does not fail the calibration: that eye uses the history's step.
                let hist = self.calib.history_params();
                let fallback = [0, 1].map(|e| hist.map_or(live::DEFAULT_WIDEN_STEP, |h| h[e].step));
                // One eye failing does not fail the calibration either: the other eye's levels are new, the failed
                // one keeps its earlier ones if they were measured on it (else gets provisional ones from the other
                // eye and the history).
                let out = live::fit_wear_settled(&samples, fallback, self.calib.measured_wear(), hist);
                let failed = out.as_ref().map_or([true, true], |o| o.failed);
                self.shared.calib_failed_eye.store(failed[0] as u32 | (failed[1] as u32) << 1, Ordering::Relaxed);
                let out = out?;
                let w = out.wear;
                *params_out = Some(live::wear_params_json(&w));
                // The calibration only sets where the baselines start (they keep following the wearer) and adds its
                // sizes to the history.
                for ((p, wp), eng) in self.params.iter_mut().zip(w).zip(&mut self.engines) {
                    p.wear = Some(wp);
                    eng.seed(&wp);
                }
                self.calib.wear = Some(w);
                self.calib.wear_time = stamp();
                // Only a widen step measured on both eyes goes into the history (a fallback would just repeat the
                // median, an eye that failed would repeat its earlier values).
                if out.for_history() {
                    self.calib.push_history(&self.calib.wear_time.clone(), &w);
                }
                self.calib.wear_widen_measured = Some(out.widen_measured);
                self.calib.wear_failed_eye = out.failed_eye().to_string();
                self.calib.setup_done = true;
                self.apply_calib();
                self.shared.last_calib_widen.store(if out.widen_measured { 1 } else { 2 }, Ordering::Relaxed);
                save_calib(&self.calib_path, &self.calib)?;
                Ok(out.message)
            }
            CollectKind::User => {
                let wear = match (self.params[0].wear, self.params[1].wear) {
                    (Some(l), Some(r)) => [l, r],
                    _ => return Err("先に calib wear をしてね".into()),
                };
                for a in [
                    &self.shared.user_look_down_default,
                    &self.shared.user_look_down_previous,
                    &self.shared.user_squint_default,
                    &self.shared.user_squint_previous,
                ] {
                    a.store(0, Ordering::Relaxed);
                }
                // An eye whose look-down part failed (long lashes read as the lid) still gets its squint, with the
                // previous user calibration's look-down correction if it was measured, else the standard one; an eye
                // whose squint was squeezed shut gets the previous squint, else the standard one.
                let out = live::fit_user_settled(&samples, &wear, self.calib.user)?;
                *params_out = Some(live::user_params_json(&out.user));
                *fallbacks = Fallbacks {
                    default: out.look_down_default,
                    previous: out.look_down_previous,
                    squint_default: out.squint_default,
                    squint_previous: out.squint_previous,
                };
                let bits = |eyes: [bool; 2]| eyes[0] as u32 | (eyes[1] as u32) << 1;
                self.shared.user_look_down_default.store(bits(out.look_down_default), Ordering::Relaxed);
                self.shared.user_look_down_previous.store(bits(out.look_down_previous), Ordering::Relaxed);
                self.shared.user_squint_default.store(bits(out.squint_default), Ordering::Relaxed);
                self.shared.user_squint_previous.store(bits(out.squint_previous), Ordering::Relaxed);
                self.calib.user = Some(out.user);
                self.calib.user_time = stamp();
                self.calib.user_warnings = out.warnings.clone();
                save_calib(&self.calib_path, &self.calib)?;
                self.apply_calib();
                Ok(out.message())
            }
            CollectKind::Pupil => {
                let r = match (self.params[0].wear, self.params[1].wear) {
                    (Some(l), Some(r)) => Some([l.r_px, r.r_px]),
                    _ => None,
                };
                let pr = live::fit_pupil(&samples, r).ok_or("瞳孔の範囲は測れなかった")?;
                let mut u = self.calib.user.unwrap_or([UserParams::default(); 2]);
                for e in 0..2 {
                    (u[e].pd_min, u[e].pd_max) = pr[e];
                }
                self.calib.user = Some(u);
                self.calib.pupil_measured = true;
                if self.calib.user_time.is_empty() {
                    self.calib.user_time = stamp();
                }
                save_calib(&self.calib_path, &self.calib)?;
                self.apply_calib();
                Ok("瞳孔の範囲を保存した".to_string())
            }
        }
    }

    fn housekeeping(&mut self) {
        // The preview off once it is no longer asked for, frames or not (a panel that stopped renewing it)
        if !self.shared.preview_wanted(liveshm::clock_ns(libc::CLOCK_MONOTONIC)) {
            self.preview.keep(false);
            self.shared.preview_on.store(false, Ordering::Relaxed);
        }
        for e in 0..2 {
            if self.last_seen[e].is_some_and(|t| t.elapsed() > Duration::from_secs_f64(STALE_AFTER)) {
                self.last_seen[e] = None;
                self.invalidate(Some(e));
            }
        }
        if self.busy_since.elapsed() >= Duration::from_secs(1) {
            let us = (self.busy.as_micros() as u32).checked_div(self.busy_n).unwrap_or(0);
            self.shared.us_per_frame.store(us, Ordering::Relaxed);
            let runs_per_s = self.veto_runs as f64 / self.busy_since.elapsed().as_secs_f64();
            self.shared.veto_runs_per_s.store((runs_per_s as f32).to_bits(), Ordering::Relaxed);
            self.shared.veto_fired.store(self.veto_fired, Ordering::Relaxed);
            let mean = if self.veto_n > 0 { self.veto_us / self.veto_n as f64 } else { 0.0 };
            self.shared.veto_us_mean.store(mean.round() as u32, Ordering::Relaxed);
            self.shared.veto_us_max.store(self.veto_us_max.round() as u32, Ordering::Relaxed);
            self.veto_runs = 0;
            self.log_n += self.busy_n as u64;
            self.log_us += self.busy.as_micros() as u64;
            if self.log_since.elapsed() >= Duration::from_secs(30) {
                if self.log_n > 0 {
                    eprintln!(
                        "live: {} frames in the last {:.0} s, {:.2} ms per frame; pupils: {} of {} left/right pairs in conflict so far, usual L-R {:+.2} mm",
                        self.log_n,
                        self.log_since.elapsed().as_secs_f64(),
                        self.log_us as f64 / self.log_n as f64 / 1000.0,
                        self.pupil_conflicts,
                        self.pupil_pairs,
                        self.pupil_offset.value(self.engines[0].fps())
                    );
                    eprintln!(
                        "live: eyelid veto {}, {} CNN runs so far ({:.2} ms each, at most {:.2}), {} vetoes",
                        if self.params[0].tune.lid_veto { "on" } else { "off" },
                        self.veto_n,
                        if self.veto_n > 0 { self.veto_us / self.veto_n as f64 / 1000.0 } else { 0.0 },
                        self.veto_us_max / 1000.0,
                        self.veto_fired
                    );
                    if self.glint_n > 0 {
                        eprintln!(
                            "live: glints {:.0} us a frame (at most {} us); slip tracked in {:.0}% / {:.0}% of the frames \
                             (left / right), templates {} / {}",
                            self.glint_us as f64 / self.glint_n as f64,
                            self.glint_max_us,
                            self.glint_tracked[0] as f64 * 200.0 / self.glint_n as f64,
                            self.glint_tracked[1] as f64 * 200.0 / self.glint_n as f64,
                            self.glint_track[0].template_id_now(),
                            self.glint_track[1].template_id_now()
                        );
                    }
                    if self.preview.is_on() {
                        eprintln!(
                            "live: preview on, {} pictures so far, {:.0} us each",
                            self.preview.pictures,
                            self.preview.us_per_picture()
                        );
                    }
                }
                self.log_n = 0;
                self.log_us = 0;
                self.glint_us = 0;
                self.glint_n = 0;
                self.glint_tracked = [0; 2];
                self.glint_max_us = 0;
                self.log_since = Instant::now();
            }
            self.busy = Duration::ZERO;
            self.busy_n = 0;
            self.busy_since = Instant::now();
        }
    }
}

/// Start the worker. It owns `<run_dir>/live`, reads/writes `calib`, and reports through `shared`. A calib.json
/// without a history of wear calibrations gets one from the calibration attempts saved under `data_dir`.
pub fn spawn(
    run_dir: &Path,
    calib: PathBuf,
    data_dir: Option<&Path>,
    shared: Arc<Shared>,
) -> Result<(mpsc::SyncSender<Msg>, std::thread::JoinHandle<()>), String> {
    let writer = LiveWriter::create(&run_dir.join("live"))?;
    // A preview file left by a run that was killed: its pictures go now
    let preview_path = run_dir.join(preview::FILE_NAME);
    if std::fs::remove_file(&preview_path).is_ok() {
        eprintln!("eyecam-rec: removed the eye preview left by an earlier run");
    }
    let (tx, rx) = mpsc::sync_channel::<Msg>(16);
    let mut calib_file = load_calib(&calib);
    if calib_file.history.is_empty()
        && let Some(dir) = data_dir
    {
        let found = CalibFile::history_from_results(dir);
        if !found.is_empty() {
            eprintln!("eyecam-rec: widen step history from {} saved wear calibrations in {}", found.len(), dir.display());
            calib_file.history = found;
            let extra = calib_file.history.len().saturating_sub(live::HISTORY_MAX);
            calib_file.history.drain(..extra);
            if let Err(e) = save_calib(&calib, &calib_file) {
                eprintln!("eyecam-rec: {e}");
            }
        }
    }
    // The last wear calibration, as saved under the data folder (status.json's last_calib after a restart)
    if let Some(dir) = data_dir {
        *shared.last_calib.lock().unwrap() = crate::status::LastCalib::newest_in(dir);
    }
    // The last wear calibration's widen, as it was saved (so a restart keeps last_calib_widen)
    shared.last_calib_widen.store(
        match calib_file.wear_widen_measured {
            Some(true) => 1,
            Some(false) => 2,
            None => 0,
        },
        Ordering::Relaxed,
    );
    shared.calib_failed_eye.store(
        match calib_file.wear_failed_eye.as_str() {
            "L" => 1,
            "R" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
    match calib_file.history_params() {
        Some(h) => eprintln!(
            "eyecam-rec: widen step L {:.3} / R {:.3}, open gap L {:.3} / R {:.3}, R L {:.1} / R {:.1} px (medians of {} wear calibrations)",
            h[0].step,
            h[1].step,
            h[0].gap,
            h[1].gap,
            h[0].r_px,
            h[1].r_px,
            calib_file.history.len()
        ),
        None => eprintln!("eyecam-rec: no wear calibration saved yet: default widen step until calib wear is done once"),
    }
    let sh = shared.clone();
    let handle = std::thread::Builder::new()
        .name("eyecam-live".into())
        .spawn(move || {
            let cores = big_cores();
            pin_to(&cores);
            let mut w = Worker::new(writer, sh, calib, calib_file, preview_path);
            w.apply_calib();
            w.publish_state();
            loop {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(Msg::Frame { eye, upside_down, t_cam_ns, pitch, open, data }) => {
                        w.frame(eye, upside_down, t_cam_ns, pitch, open, &data)
                    }
                    Ok(Msg::Collect(kind)) => {
                        // (a calibration is made worn: a taking-off waited on ends before it, not in the middle)
                        w.worn_now("a calibration started");
                        w.collect = Some(kind);
                        w.steps.clear();
                        w.samples = [Vec::new(), Vec::new()];
                        // A calibration starts from a clean pupil search: a prior left on something else (caught
                        // before the calibration) could keep the pupil out of reach for seconds.
                        for e in &mut w.engines {
                            e.reset_tracking();
                        }
                    }
                    Ok(Msg::Step { label, t0, seconds }) => w.steps.push((Label::parse(&label), t0, seconds)),
                    Ok(Msg::Finish(reply, dir)) => {
                        let _ = reply.send(w.finish(dir));
                    }
                    Ok(Msg::Abort(dir)) => {
                        if let Some(kind) = w.collect.take() {
                            let samples = std::mem::take(&mut w.samples);
                            w.report(dir.as_deref(), kind, &samples, &Err("途中で止めた".into()), None, "", Fallbacks::default());
                        }
                        w.steps.clear();
                        w.samples = [Vec::new(), Vec::new()];
                    }
                    Ok(Msg::Stale) => {
                        w.last_seen = [None; 2];
                        w.eyes_unseen();
                        w.invalidate(None);
                    }
                    Ok(Msg::NewWear(why)) => {
                        w.new_wear_hint(why);
                    }
                    Ok(Msg::SetLive(on)) => {
                        w.live = on;
                        if !on {
                            w.eyes_unseen();
                            w.invalidate(None);
                        }
                        w.publish_state();
                    }
                    Ok(Msg::Buffers(held)) => {
                        w.buffers = held;
                        if !held {
                            w.last_seen = [None; 2];
                            w.eyes_unseen();
                            w.invalidate(None);
                        }
                        w.publish_state();
                    }
                    Ok(Msg::Relearn(reply)) => {
                        let _ = reply.send(w.relearn());
                    }
                    Ok(Msg::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                w.housekeeping();
                w.publish_away();
            }
            // The drift log's last part written and its file closed (waited for once the lock is let go)
            let closing = w.shared.driftlog.lock().unwrap().off(unix_now());
            closing.wait();
            // ...and the glint log's, if a recording was still on
            let closing = w.shared.glintlog.lock().unwrap().off();
            closing.wait();
        })
        .map_err(|e| e.to_string())?;
    Ok((tx, handle))
}

/// The worker end to end on a recorded session (no root needed):
/// `EYECAM_SESSION=dir cargo test --release -- --ignored worker_on_a_session --nocapture`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::Session;

    #[test]
    fn off_count_counts_each_taking_off_once() {
        // (seen None: live processing off, nothing to wait for; with the eyes: off_count_waits_for_the_eyes)
        let mut o = OffCount::default();
        // The frames stop for 30 s (the sensor reading off meanwhile too): one, when either says worn again
        o.prox(Some(true), false, 0.0, None);
        o.frames_lost(1.0);
        o.prox(Some(false), false, 2.0, None);
        o.prox(Some(false), false, 20.0, None);
        o.frames_back(31.0, None);
        assert_eq!(o.count(), 1);
        o.prox(Some(true), false, 32.0, None);
        assert_eq!(o.count(), 1);
        // A short gap (the tracker pausing, a glance under the headset) is no taking-off
        o.frames_lost(40.0);
        o.frames_back(45.0, None);
        o.prox(Some(false), false, 50.0, None);
        o.prox(Some(true), false, 55.0, None);
        assert_eq!(o.count(), 1);
        // The sensor alone (live processing off: no frames to go by)
        o.prox(Some(false), false, 60.0, None);
        o.prox(Some(false), false, 75.0, None);
        o.prox(Some(true), false, 76.0, None);
        assert_eq!(o.count(), 2);
        // Asleep in between: the boot clock jumped, the frames come back after it
        o.frames_lost(100.0);
        o.frames_back(400.0, None);
        assert_eq!(o.count(), 3);
        // A sensor that can't be read, or one that never read worn, doesn't count
        let mut low = OffCount::default();
        low.prox(Some(false), false, 0.0, None);
        low.prox(Some(false), false, 60.0, None);
        low.prox(None, false, 61.0, None);
        low.prox(Some(true), false, 62.0, None);
        assert_eq!(low.count(), 0);
    }

    #[test]
    fn off_count_leaves_out_dips_with_the_frames_coming() {
        // One reading a second; `frames`: the eye frames kept coming since the last one (idle's FRAMES_PAUSE)
        let mut o = OffCount::default();
        o.prox(Some(true), true, 0.0, None);
        // Asleep in it: 12 s under the threshold while SteamVR's eye tracker kept running, twice
        for start in [1, 30] {
            for k in start..start + 12 {
                o.prox(Some(false), true, k as f64, None);
            }
            o.prox(Some(true), true, (start + 12) as f64, None);
        }
        assert_eq!(o.count(), 0);
        // The same dip with the frames pausing once (SteamVR's eye tracker off and on again, the ring not lost):
        // taken off
        for k in 60..72 {
            o.prox(Some(false), k != 65, k as f64, None);
        }
        o.prox(Some(true), true, 72.0, None);
        assert_eq!(o.count(), 1);
        // A pause at a reading that couldn't be made still counts for the stretch
        for k in 80..92 {
            o.prox(if k == 85 { None } else { Some(false) }, k != 85, k as f64, None);
        }
        o.prox(Some(true), true, 92.0, None);
        assert_eq!(o.count(), 2);
        // and a reading that couldn't be made doesn't end it (frames coming all along: still not counted)
        for k in 100..112 {
            o.prox(if k == 105 { None } else { Some(false) }, true, k as f64, None);
        }
        o.prox(Some(true), true, 112.0, None);
        assert_eq!(o.count(), 2);
    }

    #[test]
    fn off_count_waits_for_the_eyes() {
        // One check a second, as idle's; `n`: Shared::eyes_seen, rising while both eyes are seen
        let mut o = OffCount::default();
        let mut n = 0u64;
        // Worn, the eyes seen
        for k in 0..10 {
            n += 90;
            o.prox(Some(true), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        // 2026-11-29: put on the desk (the frames stop, the sensor under SteamVR's cut)...
        o.frames_lost(10.0);
        for k in 11..78 {
            o.prox(Some(false), false, k as f64, Some(n));
            o.eyes(Some(n));
        }
        // ...and 68 s later SteamVR starts the eye cameras again on the desk, the sensor just above its cut: frames
        // for 4 minutes, no eyes in them. Not counted, the frames back and the sensor saying worn being one taking-off.
        o.frames_back(78.0, Some(n));
        for k in 78..318 {
            o.prox(Some(true), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        assert_eq!(o.count(), 0);
        assert!(o.waiting());
        // The real pick-up: the frames stop for 4 s (too short for a taking-off of its own) and come back with the
        // eyes: counted, once
        o.frames_lost(318.0);
        o.frames_back(322.0, Some(n));
        o.eyes(Some(n));
        assert_eq!(o.count(), 0);
        for k in 323..330 {
            n += 90;
            o.prox(Some(true), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        assert_eq!(o.count(), 1);
        assert!(!o.waiting());
        // Off for 19 s, then worn: one more, as soon as the eyes are seen
        o.frames_lost(331.0);
        for k in 331..350 {
            o.prox(Some(false), false, k as f64, Some(n));
            o.eyes(Some(n));
        }
        o.frames_back(350.0, Some(n));
        o.prox(Some(true), true, 350.0, Some(n));
        o.eyes(Some(n));
        assert_eq!(o.count(), 1);
        n += 90;
        o.eyes(Some(n));
        assert_eq!(o.count(), 2);
        // Worn with the eyes shut, squinted or half-shut (the frames coming, the eyes not seen) for a minute, the
        // sensor dipping meanwhile: never a taking-off
        for k in 351..411 {
            o.prox(Some(k % 20 >= 13), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        assert_eq!((o.count(), o.waiting()), (2, false));
        // Waiting, and live processing turned off: counted then (nothing to wait for any more)
        o.frames_lost(420.0);
        o.frames_back(440.0, Some(n));
        assert!(o.waiting());
        o.eyes(None);
        assert_eq!((o.count(), o.waiting()), (3, false));
    }

    #[test]
    fn off_count_takes_the_workers_new_wears_once() {
        // One check a second, as idle's; `n`: Shared::eyes_seen; worker_wear: the worker's new wear from a hint, with
        // Shared::eyes_seen when it saw both eyes after it
        let mut o = OffCount::default();
        let mut n = 0u64;
        for k in 0..10 {
            n += 90;
            o.prox(Some(true), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        // 2026-11-29 22:43, held in hand for 18 s: the sensor just above SteamVR's cut but for short dips, the frames
        // stopping for 5 s and 4 s (SteamVR starting its eye cameras again), no eyes in between; the worker takes the
        // second "the eye frames came back" as a new wear and sees both eyes a second later: counted, once
        for k in 10..32 {
            o.prox(Some(k % 7 != 0), !(13..20).contains(&k) && !(28..32).contains(&k), k as f64, Some(n));
            o.eyes(Some(n));
        }
        o.frames_lost(13.0);
        o.frames_back(18.0, Some(n));
        o.frames_lost(28.0);
        o.frames_back(32.0, Some(n));
        assert_eq!((o.count(), o.waiting()), (0, false), "no stretch of its own");
        n += 1;
        o.worker_wear(n, 33.0);
        o.eyes(Some(n));
        assert_eq!(o.count(), 1);
        for k in 33..60 {
            n += 90;
            o.prox(Some(true), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        assert_eq!(o.count(), 1);
        // Seen by both (the frames stopped for 30 s, and the worker took the hint as a new wear): once, whichever
        // comes first. The worker's first, while the wait here is open:
        o.frames_lost(60.0);
        o.frames_back(90.0, Some(n));
        assert!(o.waiting());
        n += 1;
        o.worker_wear(n, 91.0);
        o.eyes(Some(n));
        assert_eq!((o.count(), o.waiting()), (2, false));
        n += 900;
        o.eyes(Some(n));
        assert_eq!(o.count(), 2);
        // ...or the eyes here first (the worker's comes at the next check, from the same moment)
        o.frames_lost(100.0);
        o.frames_back(130.0, Some(n));
        let at = n;
        n += 3;
        o.prox(Some(true), true, 131.0, Some(n));
        o.eyes(Some(n));
        assert_eq!(o.count(), 3);
        o.worker_wear(at + 1, 132.0);
        assert_eq!(o.count(), 3);
        // The worker's first, then a stretch here that began before it ends (the sensor low from 140 to 152 with the
        // frames pausing once at 141; the worker's new wear at 145): the same taking-off, once
        o.prox(Some(true), true, 139.0, Some(n));
        for k in 140..152 {
            o.prox(Some(false), k != 141, k as f64, Some(n));
            o.eyes(Some(n));
            if k == 145 {
                n += 1;
                o.worker_wear(n, 145.0);
            }
        }
        assert_eq!(o.count(), 4);
        o.prox(Some(true), true, 152.0, Some(n));
        n += 1;
        o.eyes(Some(n));
        assert_eq!((o.count(), o.waiting()), (4, false));
        // A later taking-off of its own counts as before
        o.frames_lost(200.0);
        o.frames_back(230.0, Some(n));
        n += 1;
        o.prox(Some(true), true, 231.0, Some(n));
        o.eyes(Some(n));
        assert_eq!(o.count(), 5);
        // And a later worker's new wear on its own too (a moment no count here covered)
        n += 500;
        o.worker_wear(n, 400.0);
        assert_eq!(o.count(), 6);
    }

    #[test]
    fn off_count_takes_one_worker_wear_per_taking_off() {
        let mut o = OffCount::default();
        let mut n = 0u64;
        for k in 0..10 {
            n += 90;
            o.prox(Some(true), true, k as f64, Some(n));
            o.eyes(Some(n));
        }
        // A plain taking-off of 15 to 20 s: the frames stop for over 10 s and come back, both eyes are seen and it is
        // counted; then the sensor's hint 1 to 5 s later, taken by the worker as a new wear with both eyes seen now
        // (the engines just fresh, no iris radius: no eye "looks worn"), pushed past the counted span: still one
        for late in [1.0, 3.0, 5.0] {
            let t0 = 100.0 * (late + 1.0);
            o.frames_lost(t0);
            o.frames_back(t0 + 17.0, Some(n));
            n += 90;
            o.prox(Some(true), true, t0 + 18.0, Some(n));
            o.eyes(Some(n));
            let before = o.count();
            n += 90 * late as u64;
            o.worker_wear(n, t0 + 18.0 + late);
            o.eyes(Some(n));
            assert_eq!(o.count(), before, "the sensor's hint {late} s later");
        }
        assert_eq!(o.count(), 3);
        // The worker's alone, 10 s or more after the last count: its own
        n += 900;
        o.worker_wear(n, 1000.0);
        assert_eq!(o.count(), 4);
        // Pushed while a recording or calibration ran: dropped (worker_wears with counting off), the ones after count
        let shared = Shared::default();
        shared.worker_wear();
        shared.worker_wear();
        o.worker_wears(&shared, 2000.0, false);
        assert_eq!(o.count(), 4);
        assert!(shared.take_worker_wears().is_empty(), "dropped, not kept for later");
        shared.eyes_seen.store(n + 5000, Ordering::SeqCst);
        shared.worker_wear();
        o.worker_wears(&shared, 3000.0, true);
        assert_eq!(o.count(), 5);
    }

    #[test]
    fn prox_hint_only_when_the_frames_did_not_keep_coming() {
        // One reading a second, as idle's; `frames`: a ring locked, no slot without a change for FRAMES_PAUSE since
        // the last reading
        let run = |readings: &[(Option<bool>, bool)]| {
            let mut p = ProxOff::default();
            readings.iter().enumerate().filter_map(|(k, &(worn, frames))| p.reading(worn, frames, k as f64)).collect::<Vec<_>>()
        };
        let worn = (Some(true), true);
        let low = |frames| (Some(false), frames);
        let stretch = |frames: &[bool]| -> Vec<(Option<bool>, bool)> {
            [worn].into_iter().chain(frames.iter().map(|&f| low(f))).chain([worn]).collect()
        };
        // A dip of 12 s with the frames coming all along (a face the sensor reads low on): no hint
        assert_eq!(run(&stretch(&[true; 12])), [WornAgain::FramesKept(12.0)]);
        // The same dip with the frames stopped from its 4th second (the headset taken off): the hint
        let mut off = [true; 12];
        off[3..].fill(false);
        assert_eq!(run(&stretch(&off)), [WornAgain::Hint]);
        // Stopped for a while and back before the end (taken off, put back on with the sensor still low): the hint
        off[3..].fill(true);
        off[4..7].fill(false);
        assert_eq!(run(&stretch(&off)), [WornAgain::Hint]);
        // The empty-headset put-on (2026-10-24: the frames stopped for about 5 s): seen at every check from the first
        // second without a slot change (FRAMES_PAUSE) to the last, so 4 of them; one is enough: the hint
        for gap in [4..8, 6..7] {
            let mut put_on = [true; 12];
            put_on[gap].fill(false);
            assert_eq!(run(&stretch(&put_on)), [WornAgain::Hint]);
        }
        // Stopped only at the very reading that says worn again (the pump lost just then): the hint
        let mut last = stretch(&[true; 12]);
        last.last_mut().unwrap().1 = false;
        assert_eq!(run(&last), [WornAgain::Hint]);
        // No frames yet when the stretch began (starting up, no ring locked; live processing off): the hint, as before
        let mut start = vec![low(false), low(false)];
        start.extend([low(true); 10]);
        start.push(worn);
        assert_eq!(run(&start), [WornAgain::Hint]);
        // Under NEW_WEAR_OFF_S: nothing either way
        assert!(run(&stretch(&[true; 9])).is_empty());
        assert!(run(&stretch(&[false; 9])).is_empty());
        // Exactly NEW_WEAR_OFF_S counts
        assert_eq!(run(&stretch(&[false; 10])), [WornAgain::Hint]);
        // A sensor that can't be read forgets the stretch
        let mut lost = stretch(&[false; 12]);
        lost[6] = (None, false);
        assert!(run(&lost).is_empty());
        // Worn all along: nothing
        assert!(run(&[worn; 30]).is_empty());
        // Two dips in a row: each judged on its own frames
        let mut two = stretch(&[true; 11]);
        two.extend(stretch(&[false; 11]));
        assert_eq!(run(&two), [WornAgain::FramesKept(11.0), WornAgain::Hint]);
        // forget (a recording or calibration ran): the stretch starts over from the next reading
        let mut p = ProxOff::default();
        p.reading(Some(false), false, 0.0);
        p.forget();
        for k in 1..=10 {
            assert_eq!(p.reading(Some(false), true, 100.0 + k as f64), None);
        }
        assert_eq!(p.reading(Some(true), true, 111.0), Some(WornAgain::FramesKept(10.0)));
    }

    #[test]
    fn pupil_share_covers_the_last_two_seconds() {
        let mut p = PupilSeen::default();
        assert_eq!(p.push(0.0, true, PUPIL_SHARE_S), 1.0);
        for k in 1..=90 {
            p.push(k as f64 / 90.0, k % 2 == 0, PUPIL_SHARE_S);
        }
        // 91 frames over 1 s: 46 with the pupil.
        assert!((p.push(1.0 + 1.0 / 90.0, false, PUPIL_SHARE_S) - 46.0 / 92.0).abs() < 1e-9);
        // 3 s later only the last 2 s count.
        let mut last = 0.0;
        for k in 0..=180 {
            last = p.push(2.0 + k as f64 / 90.0, k >= 90, PUPIL_SHARE_S);
        }
        assert!((last - 91.0 / 181.0).abs() < 0.01, "{last}");
    }

    #[test]
    fn camera_rate_is_frames_a_second_over_the_last_two_seconds() {
        let mut r = CamRate::default();
        assert!(r.push(100.0).is_nan());
        let mut last = f64::NAN;
        for k in 1..300 {
            last = r.push(100.0 + k as f64 / 90.0);
        }
        assert!((last - 90.0).abs() < 1e-6, "{last}");
        for k in 1..60 {
            last = r.push(110.0 + k as f64 / 15.0);
        }
        assert!((last - 15.0).abs() < 1e-6, "after a gap it starts over: {last}");
        // A frame arriving out of order is skipped, not a reason to start over.
        let before = last;
        let back = r.push(110.0 + 30.0 / 15.0);
        assert!((back - before).abs() < 1e-9 && !back.is_nan(), "{back} vs {before}");
        let shared = Shared::default();
        let mut rate = CamRate::default();
        for k in 0..30 {
            shared.note_camera_frame(1, &mut rate, 5.0 + k as f64 / 15.0, 50.0 + k as f64 / 15.0);
        }
        assert!((shared.cam_fps(1, 52.0) - 15.0).abs() < 1e-3, "{}", shared.cam_fps(1, 52.0));
        assert!(shared.cam_fps(1, 53.0).is_nan(), "frames stopped");
        assert!(shared.cam_fps(0, 52.0).is_nan(), "no frames from that camera");
    }

    #[test]
    fn the_preview_is_on_only_while_renewed() {
        let shared = Shared::default();
        let s = 1_000_000_000u64;
        assert!(!shared.preview_wanted(5 * s), "off at start");
        shared.set_preview(true, 5 * s);
        assert!(shared.preview_wanted(5 * s) && shared.preview_wanted(8 * s - 1));
        assert!(!shared.preview_wanted(8 * s), "off by itself preview::HOLD after the last `on`");
        shared.set_preview(true, 7 * s);
        assert!(shared.preview_wanted(9 * s), "renewed");
        shared.set_preview(false, 7 * s);
        assert!(!shared.preview_wanted(7 * s), "`preview off` at once");
    }

    #[test]
    fn glints_on_keeps_the_tracking_on_only_while_renewed() {
        let shared = Shared::default();
        let s = 1_000_000_000u64;
        assert!(!shared.glints_leased(5 * s) && !glints_on(&shared), "off at start");
        shared.lease_glints(15, 5 * s);
        assert!(shared.glints_leased(5 * s) && shared.glints_leased(20 * s - 1));
        assert!(!shared.glints_leased(20 * s), "off by itself when it runs out");
        shared.lease_glints(15, 10 * s);
        assert!(shared.glints_leased(24 * s), "renewed");
        // (the live clock is far past these made-up times: a lease from now is on, one in the past is not)
        let now = liveshm::clock_ns(libc::CLOCK_MONOTONIC);
        shared.lease_glints(30, now);
        assert!(glints_on(&shared));
        shared.lease_glints(1, now.saturating_sub(2 * s));
        assert!(!glints_on(&shared));
    }

    /// The worker end to end on made-up frames (no eye in them): the preview's file appears while it is asked for,
    /// holds both eyes' pictures, and goes once it is not renewed, frames or not.
    #[test]
    fn the_worker_writes_the_preview_while_asked() {
        let dir = std::env::temp_dir().join(format!("eyecam-worker-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // One left by a run that was killed goes at start
        let path = dir.join(preview::FILE_NAME);
        std::fs::write(&path, b"old").unwrap();
        let shared = Arc::new(Shared::default());
        let (tx, handle) = spawn(&dir, dir.join("calib.json"), None, shared.clone()).unwrap();
        tx.send(Msg::Buffers(true)).unwrap();
        let wait = |gone: bool| {
            for _ in 0..100 {
                if path.exists() != gone {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(wait(true), "the old file removed");
        let frame: Vec<u8> = (0..W * H).map(|i| (40 + (i % W) / 4 + (i / W) / 8) as u8).collect();
        let send = |k: u64| {
            for eye in 0..2 {
                let data = frame.clone();
                tx.send(Msg::Frame { eye, upside_down: eye == 0, t_cam_ns: 50_000_000_000 + k * 11_111_111, pitch: f32::NAN, open: f32::NAN, data }).unwrap();
            }
        };
        // Not asked: frames, but no file
        for k in 0..30 {
            send(k);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!path.exists());
        // The live file's shape part comes with every frame: the left eye's picture marked as turned upright, and no
        // ellipse without a pupil (there is no eye in these frames)
        let live = std::fs::read(dir.join("live")).unwrap();
        let word = |at: usize| u32::from_le_bytes(live[at..at + 4].try_into().unwrap());
        assert_eq!((word(8), word(304), word(308)), (672, liveshm::SHAPE_VERSION, 1));
        assert!((0..8).all(|i| f32::from_bits(word(312 + 4 * i)).is_nan()));
        // ...and the lower-lid part, NaN with its switch off (the default)
        assert_eq!(word(344), liveshm::LOWER_VERSION);
        assert!((0..2).all(|i| f32::from_bits(word(352 + 4 * i)).is_nan()));
        // ...and the iris part, NaN without a pupil
        assert_eq!(word(360), liveshm::IRIS_VERSION);
        assert!((0..2).all(|i| f32::from_bits(word(368 + 4 * i)).is_nan()));
        // Asked (as `preview on` does): both eyes' pictures, the left one turned upright like the engine's frame
        shared.set_preview(true, liveshm::clock_ns(libc::CLOCK_MONOTONIC));
        for k in 30..120 {
            send(k);
        }
        assert!(wait(false), "the file made");
        std::thread::sleep(Duration::from_millis(200));
        assert!(shared.preview_on.load(Ordering::Relaxed));
        let seen = preview::parse(&std::fs::read(&path).unwrap()).unwrap();
        assert!(seen.on && seen.count.iter().all(|&n| (10..=20).contains(&n)), "{:?}", seen.count);
        let mut upright = vec![0u8; W * H];
        for y in 0..H {
            upright[y * W..(y + 1) * W].copy_from_slice(&frame[(H - 1 - y) * W..(H - y) * W]);
        }
        let mut half = vec![0u8; preview::SIDE * preview::SIDE];
        preview::halve(&upright, &mut half);
        assert_eq!(seen.pictures[0], half, "the left camera's frame upright");
        preview::halve(&frame, &mut half);
        assert_eq!(seen.pictures[1], half);
        // Not renewed: off by itself (here 0.1 s from now), without any more frames
        shared.set_preview(true, liveshm::clock_ns(libc::CLOCK_MONOTONIC) + 100_000_000 - preview::HOLD.as_nanos() as u64);
        assert!(wait(true), "removed once it ran out");
        assert!(!shared.preview_on.load(Ordering::Relaxed));
        tx.send(Msg::Shutdown).unwrap();
        handle.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The drift log through the worker: rows for both eyes while it is on, the last part written and the file closed
    /// when the worker stops (eyecam-rec exiting).
    #[test]
    fn the_worker_writes_the_drift_log_and_closes_it_at_exit() {
        let dir = std::env::temp_dir().join(format!("eyecam-worker-drift-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shared = Arc::new(Shared::default());
        let (tx, handle) = spawn(&dir, dir.join("calib.json"), None, shared.clone()).unwrap();
        tx.send(Msg::Buffers(true)).unwrap();
        let path = {
            let mut c = shared.driftlog.lock().unwrap();
            c.dir = dir.join(driftlog::DIR_NAME);
            let log = driftlog::DriftLog::create(&c.dir, "test").unwrap().start().unwrap();
            let (path, closing) = c.on(log, 1.0);
            closing.wait();
            path
        };
        // 2.5 s of made-up frames (no eye in them), Valve's openness 0.8 on the left and 0.6 on the right
        let frame: Vec<u8> = (0..W * H).map(|i| (40 + (i % W) / 4) as u8).collect();
        for k in 0..225u64 {
            for eye in 0..2 {
                let data = frame.clone();
                let open = [0.8, 0.6][eye];
                tx.send(Msg::Frame { eye, upside_down: false, t_cam_ns: 50_000_000_000 + k * 1_000_000_000 / 90, pitch: -10.0, open, data }).unwrap();
            }
        }
        tx.send(Msg::Shutdown).unwrap();
        handle.join().unwrap();
        let st = shared.driftlog.lock().unwrap().status();
        assert!(!st.on && st.path == path.display().to_string(), "{st:?}");
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], driftlog::HEADER);
        // Two whole seconds and the half second left, per eye
        assert_eq!(lines.len(), 1 + 6, "{text}");
        let head: Vec<&str> = driftlog::HEADER.split(',').collect();
        let col = |row: &str, name: &str| row.split(',').nth(head.iter().position(|h| *h == name).unwrap()).unwrap().to_string();
        let frames: Vec<String> = lines[1..].iter().map(|r| col(r, "frames")).collect();
        assert_eq!(frames.iter().filter(|f| *f == "90").count(), 4, "{frames:?}");
        for r in &lines[1..] {
            let open = if col(r, "eye") == "L" { "0.800" } else { "0.600" };
            assert_eq!((col(r, "valve_open").as_str(), col(r, "valve_pitch").as_str()), (open, "-10.0"), "{r}");
            assert_eq!(col(r, "pupil_share"), "0.000", "{r}");
            assert!(col(r, "wall_unix").parse::<f64>().unwrap() > 1.7e9, "{r}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The glint log through the worker: nothing while it is off, a row per frame of each eye while it is on (both
    /// clocks, Valve's openness), the file closed when the worker stops.
    #[test]
    fn the_worker_writes_a_glint_row_per_frame_while_on() {
        let dir = std::env::temp_dir().join(format!("eyecam-worker-glints-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shared = Arc::new(Shared::default());
        let (tx, handle) = spawn(&dir, dir.join("calib.json"), None, shared.clone()).unwrap();
        tx.send(Msg::Buffers(true)).unwrap();
        let frame: Vec<u8> = (0..W * H).map(|i| (40 + (i % W) / 4) as u8).collect();
        let send = |k: u64| {
            for eye in 0..2 {
                let open = [0.8, 0.6][eye];
                let t_cam_ns = 70_000_000_000 + k * 1_000_000_000 / 90;
                tx.send(Msg::Frame { eye, upside_down: false, t_cam_ns, pitch: -10.0, open, data: frame.clone() }).unwrap();
            }
        };
        // Off: frames, no file
        for k in 0..20 {
            send(k);
        }
        let path = dir.join(glintlog::FILE_NAME);
        let sync = || {
            // (the worker has taken every frame sent once a relearn is answered)
            let (rtx, rrx) = mpsc::channel();
            tx.send(Msg::Relearn(rtx)).unwrap();
            let _ = rrx.recv();
        };
        sync();
        assert!(!path.exists());
        shared.glintlog.lock().unwrap().on(glintlog::GlintLog::create(&dir).unwrap().start().unwrap()).wait();
        // The log on but the glint tracking off (the default, glints_on): no rows
        assert!(!glints_on(&shared));
        for k in 20..30 {
            send(k);
        }
        sync();
        assert_eq!(shared.glintlog.lock().unwrap().status().rows, 0);
        // settings.json `glints` on: a row per eye per frame
        shared.glints.store(true, Ordering::Relaxed);
        assert!(glints_on(&shared));
        for k in 30..120 {
            send(k);
        }
        sync();
        tx.send(Msg::Shutdown).unwrap();
        handle.join().unwrap();
        let st = shared.glintlog.lock().unwrap().status();
        assert!(!st.on && st.rows == 180, "{st:?}");
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let head = glintlog::header();
        assert_eq!(lines[0], head);
        assert_eq!(lines.len(), 1 + 180);
        let head: Vec<&str> = head.split(',').collect();
        let col = |row: &str, name: &str| row.split(',').nth(head.iter().position(|h| *h == name).unwrap()).unwrap().to_string();
        let first = lines[1];
        assert_eq!((col(first, "t_cam").as_str(), col(first, "eye").as_str(), col(first, "frame").as_str()), ("70.333333333", "L", "31"));
        let mono: u64 = col(first, "t_mono_ns").parse().unwrap();
        assert!(mono > 0, "{first}");
        for r in &lines[1..] {
            let open = if col(r, "eye") == "L" { "0.800" } else { "0.600" };
            assert_eq!(col(r, "valve_open"), open, "{r}");
            assert_eq!((col(r, "ok_pupil").as_str(), col(r, "glints").as_str()), ("0", "0"), "{r}");
        }
        // A `glint template` (frameeyeosc's panel with its slip trials) turns it on too, whatever settings.json says
        let asked = Shared::default();
        asked.glint_template.fetch_add(1, Ordering::Relaxed);
        assert!(glints_on(&asked));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Not a check by itself (ignored): a recording (EYECAM_GLINT_REC, an eyecam-rec recording folder) through the live
    /// worker with the glint tracking off (the default) and on, twice each: every value of the live shared memory but
    /// the glint part's slip (the eyes' part, the glint part's pupil centre, the shape and lower-lid parts) must be the
    /// same frame for frame, and the time the worker took per eye frame is printed.
    /// `EYECAM_GLINT_REC=~/eyecam/rec_… cargo test --release glints_off_ -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn glints_off_leaves_every_other_live_value_as_it_was() {
        let Some(rec) = std::env::var_os("EYECAM_GLINT_REC") else { return };
        let session = crate::replay::Session::open(std::path::Path::new(&rec), false).unwrap();
        let n = (0..2).map(|e| session.frames(e)).max().unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("eyecam-glints-ab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut img = vec![0u8; W * H];
        fn bytes_of<T: Copy>(value: &T) -> Vec<u8> {
            unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>()) }.to_vec()
        }
        let run = |glints: bool, img: &mut Vec<u8>| -> (Vec<Vec<u8>>, f64, usize) {
            let shared = Arc::new(Shared::default());
            shared.glints.store(glints, Ordering::Relaxed);
            let path = dir.join("calib.json");
            let writer = LiveWriter::create(&dir.join(if glints { "live_on" } else { "live_off" })).unwrap();
            let mut w = Worker::new(writer, shared, path.clone(), load_calib(&path), dir.join("preview"));
            w.apply_calib();
            w.live = true;
            let mut rows = Vec::new();
            let mut busy = Duration::ZERO;
            let mut frames = 0usize;
            for k in 0..n {
                for e in 0..2 {
                    if k >= session.frames(e) {
                        continue;
                    }
                    session.read(e, k, img).unwrap();
                    let t = session.t_cam[e].get(k).copied().unwrap_or(f64::NAN);
                    if !t.is_finite() {
                        continue;
                    }
                    let j = session.valve.nearest(t);
                    let pitch = j.map_or(f32::NAN, |j| session.valve.pitch[e][j] as f32);
                    let open = j.map_or(f32::NAN, |j| session.valve.open[e][j] as f32);
                    let started = Instant::now();
                    w.frame(e, false, (t * 1e9) as u64, pitch, open, img);
                    busy += started.elapsed();
                    frames += 1;
                    let mut v = w.writer.read();
                    // (the monotonic time is the camera's plus an offset measured as the run goes: it differs from
                    // run to run whatever the glints)
                    for eye in &mut v.eyes {
                        eye.t_mono_ns = 0;
                    }
                    let mut row = bytes_of(&v.eyes);
                    for g in &v.glint {
                        row.extend((g.flags & 1).to_le_bytes());
                        row.extend(g.pupil_x.to_bits().to_le_bytes());
                        row.extend(g.pupil_y.to_bits().to_le_bytes());
                    }
                    row.extend(bytes_of(&v.shape));
                    row.extend(v.flipped.to_le_bytes());
                    row.extend(bytes_of(&v.lower_lid));
                    rows.push(row);
                }
            }
            (rows, busy.as_secs_f64() * 1e3 / frames.max(1) as f64, frames)
        };
        let mut ms = [Vec::new(), Vec::new()];
        let mut first: Option<Vec<Vec<u8>>> = None;
        for round in 0..4 {
            let glints = round % 2 == 1;
            let (rows, per, frames) = run(glints, &mut img);
            ms[glints as usize].push(per);
            match &first {
                None => first = Some(rows),
                Some(off) => {
                    assert_eq!(off.len(), rows.len());
                    let differ = off.iter().zip(&rows).filter(|(a, b)| a != b).count();
                    assert_eq!(differ, 0, "{differ} of {frames} frames differ (glints {glints})");
                }
            }
            eprintln!("glints {}: {frames} eye frames, {per:.4} ms per eye frame", if glints { "on " } else { "off" });
        }
        let mean = |v: &Vec<f64>| v.iter().sum::<f64>() / v.len() as f64;
        eprintln!(
            "same values in all 4 runs; per eye frame: off {:.4} ms, on {:.4} ms, saved {:.1} us",
            mean(&ms[0]),
            mean(&ms[1]),
            (mean(&ms[1]) - mean(&ms[0])) * 1e3
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn relearn_keeps_this_wears_calibration() {
        let dir = std::env::temp_dir().join(format!("eyecam-relearn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calib.json");
        let wl = live::WearParams { r_px: 50.0, b_n: 0.8, b_w: 1.0, ap_n: 1.6, ap_cl: 0.5, pitch_n: -12.0, lower_px: 240.0 };
        let wr = live::WearParams { r_px: 52.0, b_n: 0.7, b_w: 0.9, ap_n: 1.5, ap_cl: 0.4, pitch_n: -13.0, lower_px: 236.0 };
        let mut file = CalibFile { wear: Some([wl, wr]), setup_done: true, ..CalibFile::default() };
        file.push_history("2026-10-17 10:00:00", &[wl, wr]);
        save_calib(&path, &file).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        let shared = Arc::new(Shared::default());
        let writer = LiveWriter::create(&dir.join("live")).unwrap();
        let mut w = Worker::new(writer, shared.clone(), path.clone(), load_calib(&path), dir.join("preview"));
        w.apply_calib();
        // Calibrated this wear: as Worker::fit leaves it
        for ((p, wp), eng) in w.params.iter_mut().zip([wl, wr]).zip(&mut w.engines) {
            p.wear = Some(wp);
            eng.seed(&wp);
        }
        w.publish_state();
        assert_eq!(shared.calib_state.load(Ordering::Relaxed), 1 | 4);
        assert!(shared.baseline_ready.load(Ordering::Relaxed));
        let wear = w.params.map(|p| p.wear);
        // Refused: no buffers, no video, a calibration running
        assert_eq!(w.relearn(), Err(RELEARN_NOT_LIVE.to_string()));
        w.buffers = true;
        assert_eq!(w.relearn(), Err(RELEARN_NO_VIDEO.to_string()));
        w.last_seen[1] = Some(Instant::now());
        w.collect = Some(CollectKind::Wear);
        assert_eq!(w.relearn(), Err(RELEARN_CALIBRATING.to_string()));
        w.collect = None;
        w.live = false;
        assert_eq!(w.relearn(), Err(RELEARN_NOT_LIVE.to_string()));
        w.live = true;
        assert!(shared.baseline_ready.load(Ordering::Relaxed), "nothing changed by a refusal");
        // Relearnt: both eyes warm up again, status.json counting it down, the old levels still in use...
        assert_eq!(w.relearn(), Ok(()));
        assert!(w.engines.iter().all(|e| e.relearning() && e.baseline_ready() && e.warmup_remaining_s() == live::WARMUP_S));
        assert_eq!(w.engines[0].baseline_px(), Some((40.0, 80.0)));
        assert!(!shared.baseline_ready.load(Ordering::Relaxed));
        assert_eq!(shared.warmup_ms.load(Ordering::Relaxed), (live::WARMUP_S * 1000.0) as u32);
        // ...this wear's calibration, the history and calib.json kept (calib_state: calibrated, levels in use)
        assert_eq!(w.params.map(|p| p.wear), wear);
        assert_eq!(shared.calib_state.load(Ordering::Relaxed), 1 | 4);
        assert!(shared.calib_saved.load(Ordering::Relaxed) && shared.setup_done.load(Ordering::Relaxed));
        assert_eq!(w.calib.history.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        // A wear calibration afterwards seeds the levels at once, as before
        w.engines[0].seed(&wl);
        assert!(w.engines[0].baseline_ready() && !w.engines[0].relearning());
        // An eye without levels yet (just put on) warms up from the start, as on a new wear
        w.engines[1].reset();
        assert_eq!(w.relearn(), Ok(()));
        assert!(!w.engines[1].baseline_ready() && !w.engines[1].relearning());
        assert_eq!(shared.calib_state.load(Ordering::Relaxed), 1);
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_wear_hint_starts_a_new_wear_unless_the_eyes_were_there() {
        let dir = std::env::temp_dir().join(format!("eyecam-new-wear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calib.json");
        let shared = Arc::new(Shared::default());
        let writer = LiveWriter::create(&dir.join("live")).unwrap();
        let mut w = Worker::new(writer, shared, path.clone(), load_calib(&path), dir.join("preview"));
        let wear = live::WearParams { r_px: 50.0, b_n: 0.8, b_w: 1.0, ap_n: 1.6, ap_cl: 0.5, pitch_n: -12.0, lower_px: 240.0 };
        let calibrated = |w: &mut Worker| {
            for (p, e) in w.params.iter_mut().zip(&mut w.engines) {
                p.wear = Some(wear);
                e.seed(&wear);
            }
        };
        // `n` s of frames at 90 a second on both eyes, the pupil on eye 1 in `share` of them (eye 0 never), eye 1's
        // iris radius `r`.
        let frames = |w: &mut Worker, t0: f64, n: f64, share: f64, r: f64| {
            for k in 0..(n * 90.0) as usize {
                let t = t0 + k as f64 / 90.0;
                w.wear_seen[0].push(t, false, NEW_WEAR_LOOK_S);
                w.wear_seen[1].push(t, (k % 100) < (share * 100.0) as usize, NEW_WEAR_LOOK_S);
            }
            w.wear_r[1] = r;
        };
        // No history: the share alone.
        // 5 minutes of an empty HMD (no pupil), then the hint: a new wear, the engines and the levels of the wear gone.
        calibrated(&mut w);
        frames(&mut w, 100.0, 300.0, 0.0, 55.0);
        assert!(w.new_wear_hint("test"));
        // (taken: the engines start fresh now, counted once both eyes are seen: a_taking_off_waits_for_both_eyes)
        assert!(w.away.is_some());
        w.end_away("test");
        assert!(w.params.iter().all(|p| p.wear.is_none()) && w.engines.iter().all(|e| !e.baseline_ready()));
        assert!(w.wear_seen.iter().all(|s| s.recent.is_empty()) && w.wear_r.iter().all(|r| r.is_nan()));
        // Worn all along (one eye has the pupil in 30% of the last 10 s, after minutes without): the same wear.
        calibrated(&mut w);
        frames(&mut w, 400.0, 300.0, 0.0, 55.0);
        frames(&mut w, 700.0, 10.0, 0.3, 55.0);
        assert!(!w.new_wear_hint("test"));
        assert!(w.params.iter().all(|p| p.wear == Some(wear)) && w.engines.iter().all(|e| e.baseline_ready()));
        // The pupil in only a little of the last 10 s (being put on): a new wear.
        frames(&mut w, 710.0, 10.0, 0.1, 55.0);
        assert!(w.new_wear_hint("test"));
        w.end_away("test");
        // With a history (R 56 px): pupils with an iris radius far from it are not this wearer's (an empty HMD's own,
        // 34.5 px on 2026-10-24), and one within it is.
        let hist = live::History { step: 0.3, gap: 0.9, r_px: 56.0 };
        for p in &mut w.params {
            p.hist = Some(hist);
        }
        calibrated(&mut w);
        frames(&mut w, 800.0, 10.0, 0.9, 34.5);
        assert!(w.new_wear_hint("test"));
        w.end_away("test");
        calibrated(&mut w);
        frames(&mut w, 900.0, 10.0, 0.9, 80.0);
        assert!(w.new_wear_hint("test"));
        w.end_away("test");
        calibrated(&mut w);
        frames(&mut w, 1000.0, 10.0, 0.9, 50.0);
        assert!(!w.new_wear_hint("test"));
        // A calibration running keeps its wear, pupil or not.
        calibrated(&mut w);
        frames(&mut w, 1100.0, 30.0, 0.0, 34.5);
        w.collect = Some(CollectKind::Wear);
        assert!(!w.new_wear_hint("test"));
        assert!(w.params.iter().all(|p| p.wear == Some(wear)));
        w.collect = None;
        // Frames stopped for longer than NEW_WEAR_GAP: a new wear (this wear's calibration gone), but an eye that was
        // worn up to then keeps its open-eye levels in use while it learns them again; one that wasn't starts over.
        calibrated(&mut w);
        let levels = w.engines[1].baseline_px();
        frames(&mut w, 1200.0, 10.0, 0.9, 50.0);
        w.frames_stopped_for(60.0);
        w.end_away("test");
        assert!(w.params.iter().all(|p| p.wear.is_none()));
        assert!(!w.engines[0].baseline_ready());
        assert!(w.engines[1].baseline_ready() && w.engines[1].relearning() && w.engines[1].baseline_px() == levels);
        assert_eq!(w.engines[1].warmup_remaining_s(), live::WARMUP_S);
        // Neither worn (an empty HMD): both start over, as before
        calibrated(&mut w);
        frames(&mut w, 1300.0, 10.0, 0.0, 50.0);
        w.frames_stopped_for(60.0);
        w.end_away("test");
        assert!(w.engines.iter().all(|e| !e.baseline_ready() && !e.relearning()));
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn eyes_seen_fast_and_slow_ways_in() {
        // When both eyes first count as seen, with each eye's pupil in its `share` of the frames (spread evenly), `secs`
        // s of frames at `fps` a second; None: never
        let first = |share: [f64; 2], secs: f64, fps: f64| {
            let mut e = EyesSeen::default();
            for k in 0..(secs * fps) as usize {
                let t = k as f64 / fps;
                for (eye, share) in share.iter().enumerate() {
                    e.push(eye, t, ((k + 1) as f64 * share).floor() > (k as f64 * share).floor());
                }
                if e.seen(t) {
                    return Some(t);
                }
            }
            None
        };
        for fps in [90.0, 15.0] {
            // A wearer whose pupils are found as usual (70 to 78% on 2026-11-29): about a second
            let t = first([0.75, 0.72], 30.0, fps).unwrap();
            assert!((0.85..1.0).contains(&t), "{fps}: {t}");
            // One whose pupils are found in about 30% of the frames: the slow way in, about 10 s
            let t = first([0.3, 0.32], 30.0, fps).unwrap();
            assert!((8.9..9.2).contains(&t), "{fps}: {t}");
            // The desk of 2026-11-29 (the left eye's "pupil" in 49% of its frames, the right eye's in none), and one
            // with a pupil-like spot in every left frame: never, by either rule, in 4 minutes
            assert_eq!(first([0.49, 0.0], 240.0, fps), None);
            assert_eq!(first([1.0, 0.0], 240.0, fps), None);
            // Under a quarter on one eye: never either (the limit of the slow way in)
            assert_eq!(first([0.75, 0.2], 60.0, fps), None);
        }
        // A stop of the frames starts both windows over: 8.5 s of a 30% wearer, a 0.3 s stop, then 10.5 s more
        let mut e = EyesSeen::default();
        let mut seen_at = None;
        for k in 0..(19.0 * 90.0) as usize {
            let t = k as f64 / 90.0 + if k as f64 / 90.0 >= 8.5 { 0.3 } else { 0.0 };
            for eye in 0..2 {
                e.push(eye, t, k % 10 < 3);
            }
            if seen_at.is_none() && e.seen(t) {
                seen_at = Some(t);
            }
        }
        let t = seen_at.unwrap();
        assert!(t > 8.5 + 0.3 + 8.9, "only from the frames after the stop: {t}");
    }

    #[test]
    fn a_taking_off_waits_for_both_eyes() {
        let dir = std::env::temp_dir().join(format!("eyecam-eyes-seen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calib.json");
        let shared = Arc::new(Shared::default());
        let writer = LiveWriter::create(&dir.join("live")).unwrap();
        let mut w = Worker::new(writer, shared.clone(), path.clone(), load_calib(&path), dir.join("preview"));
        let wear = live::WearParams { r_px: 50.0, b_n: 0.8, b_w: 1.0, ap_n: 1.6, ap_cl: 0.5, pitch_n: -12.0, lower_px: 240.0 };
        for (p, e) in w.params.iter_mut().zip(&mut w.engines) {
            p.wear = Some(wear);
            e.seed(&wear);
        }
        let levels = w.engines.each_ref().map(|e| e.baseline_px());
        // `secs` s of frames from `t0` at `fps` a second on both eyes, each eye's pupil in its `share` of them (spread
        // evenly), as Worker::frame takes them (no pictures here: the engines aren't run)
        let frames = |w: &mut Worker, t0: f64, secs: f64, fps: f64, share: [f64; 2]| {
            for k in 0..(secs * fps) as usize {
                let t = t0 + k as f64 / fps;
                for e in 0..2 {
                    let ok = ((k + 1) as f64 * share[e]).floor() > (k as f64 * share[e]).floor();
                    w.wear_seen[e].push(t, ok, NEW_WEAR_LOOK_S);
                    w.last_t[e] = t;
                    w.eyes_frame(e, t, ok);
                }
            }
        };
        let seen = |shared: &Shared| shared.eyes_seen.load(Ordering::Relaxed);
        // Worn: the eyes seen from the first full second on (both eyes in 70 to 78% of the frames on 2026-11-29)
        frames(&mut w, 0.0, 0.8, 90.0, [0.75, 0.72]);
        assert_eq!(seen(&shared), 0);
        frames(&mut w, 0.8, 9.2, 90.0, [0.75, 0.72]);
        let n = seen(&shared);
        assert!(n > 700, "{n}");
        // Put on the desk: the frames stop for 70 s (Msg::Stale from idle), then come back with no eyes in them for 4
        // minutes (the left eye's pupil in 49% of its frames, the right eye's in none, 2026-11-29). The gap: a new wear
        // at once (this wear's calibration gone, the engines fresh, both eyes keeping their levels), counted only once
        // both eyes are seen; the hints meanwhile are part of it.
        w.eyes_unseen();
        // (the hints judge the engines' new wear as before: when the frames come back the hint comes before their
        // first frame, with the frames from before the stop, which looked worn; on the desk its left eye has its
        // "pupil" in 49% of its frames)
        assert!(!w.new_wear_hint("the eye frames came back"));
        w.frames_stopped_for(70.0);
        assert!(w.away.is_some());
        frames(&mut w, 80.0, 240.0, 90.0, [0.49, 0.0]);
        assert!(!w.new_wear_hint("the proximity sensor says worn again"));
        // (another stop on the desk leaves the levels from before it)
        w.frames_stopped_for(30.0);
        assert_eq!(seen(&shared), n);
        assert!(w.away.is_some() && w.params.iter().all(|p| p.wear.is_none()));
        assert!(w.engines.iter().zip(levels).all(|(e, l)| e.relearning() && e.baseline_px() == l));
        // (calib_state says not calibrated meanwhile, the calibration gone: `calib user` asks for `calib wear` first)
        assert_eq!(w.calib_state() & 1, 0);
        // The pick-up: the frames stop for 4 s and come back with both eyes. Counted about a second after them, both eyes
        // still keeping their open-eye levels while learning them again (they looked worn before the desk).
        w.eyes_unseen();
        frames(&mut w, 324.0, 0.8, 90.0, [0.75, 0.72]);
        assert!(w.away.is_some());
        frames(&mut w, 324.8, 0.3, 90.0, [0.75, 0.72]);
        assert!(w.away.is_none() && w.params.iter().all(|p| p.wear.is_none()));
        assert!(w.engines.iter().zip(levels).all(|(e, l)| e.relearning() && e.baseline_px() == l));
        assert!(seen(&shared) > n);
        // Worn with the eyes shut, then squinted (the pupil in a few frames), then one eye half-shut: no off of their
        // own, the wear as it is
        for (p, e) in w.params.iter_mut().zip(&mut w.engines) {
            p.wear = Some(wear);
            e.seed(&wear);
        }
        frames(&mut w, 330.0, 20.0, 90.0, [0.0, 0.0]);
        frames(&mut w, 350.0, 20.0, 90.0, [0.15, 0.2]);
        frames(&mut w, 370.0, 20.0, 90.0, [0.8, 0.3]);
        assert!(w.away.is_none() && w.params.iter().all(|p| p.wear == Some(wear)));
        // A hint with the eyes not worn over the last 10 s and not seen now (being put on, eyes shut): taken, the new wear
        // at once, counted once they are seen; at 15 frames a second (SteamOS's default eye camera rate) the same second
        frames(&mut w, 390.0, 10.0, 15.0, [0.0, 0.0]);
        assert!(w.new_wear_hint("test"));
        assert!(w.away.is_some() && w.params.iter().all(|p| p.wear.is_none()));
        frames(&mut w, 400.0, 1.2, 15.0, [0.8, 0.8]);
        assert!(w.away.is_none() && w.params.iter().all(|p| p.wear.is_none()));
        assert!(w.engines.iter().all(|e| !e.baseline_ready()), "no levels kept: the eyes weren't there before the hint");
        // A hint with both eyes seen now but not over most of the last 10 s (just put on): the new wear at once
        for (p, e) in w.params.iter_mut().zip(&mut w.engines) {
            p.wear = Some(wear);
            e.seed(&wear);
        }
        frames(&mut w, 410.0, 9.0, 90.0, [0.0, 0.0]);
        frames(&mut w, 419.0, 1.0, 90.0, [1.0, 1.0]);
        assert!(w.new_wear_hint("test"));
        assert!(w.away.is_none() && w.params.iter().all(|p| p.wear.is_none()));
        // A break in one eye's frames starts its second over: no eyes seen from frames on both sides of it
        w.frames_stopped_for(20.0);
        frames(&mut w, 440.0, 0.6, 90.0, [1.0, 1.0]);
        frames(&mut w, 440.9, 0.6, 90.0, [1.0, 1.0]);
        assert!(w.away.is_some());
        // A calibration started while off ends it first, and counts as the eyes seen
        let n = seen(&shared);
        w.worn_now("a calibration started");
        assert!(w.away.is_none() && seen(&shared) == n + 1);
        // A `calib wear` that went through with the frames stopping for over NEW_WEAR_GAP in its middle: the wait is over,
        // its calibration kept when the eyes are seen
        for (p, e) in w.params.iter_mut().zip(&mut w.engines) {
            p.wear = Some(wear);
            e.seed(&wear);
        }
        w.collect = Some(CollectKind::Wear);
        w.frames_stopped_for(15.0);
        assert!(w.away.is_some());
        w.collect = None;
        // (Worker::fit puts the calibration it made in, then calls wear_calibrated)
        for p in &mut w.params {
            p.wear = Some(wear);
        }
        w.wear_calibrated();
        assert!(w.away.is_none() && seen(&shared) == n + 2);
        frames(&mut w, 500.0, 2.0, 90.0, [0.8, 0.8]);
        assert!(w.params.iter().all(|p| p.wear == Some(wear)));
        // (the worker's state reaches status.json waiting_for_eyes through Shared::away, stored after each message,
        // and only while live processing is on)
        w.frames_stopped_for(15.0);
        assert!(w.away.is_some());
        w.publish_away();
        assert!(shared.away.load(Ordering::Relaxed));
        w.live = false;
        w.publish_away();
        assert!(!shared.away.load(Ordering::Relaxed) && w.away.is_some());
        w.live = true;
        w.publish_away();
        assert!(shared.away.load(Ordering::Relaxed));
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A synthetic eye (as feat.rs's tests draw one): skin, an iris disc, a black pupil at (`px`, 200), the lens edge
    /// band from x 350.
    fn drawn_eye(px: f64) -> Vec<u8> {
        let (py, pr, ir) = (200.0, 22.0, 55.0);
        let mut img = vec![0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - px).hypot(y as f64 - py);
                let mut v = if (y as f64) < py - 45.0 { 150.0 } else { 120.0 };
                if d < ir && (y as f64) >= py - 45.0 {
                    v = 70.0;
                }
                if d < pr {
                    v = 12.0;
                }
                if x >= 350 {
                    v = 4.0;
                }
                img[y * W + x] = v as u8;
            }
        }
        img
    }

    #[test]
    fn a_taking_off_starts_the_engines_fresh() {
        // Through Worker::frame, the engines run: an engine that ran on frames without a face learns from them (here
        // the search window: a dark band from x 282 gives it an edge at x 279) and then misses a pupil at x 300. Waiting
        // for the eyes with the engines kept as they were (4189387..b71a7e1), the eyes were never seen: the developer's
        // Frame, 2026-11-29 22:00, no pupil pair through 7 minutes of wears after a start with the headset not on the
        // face.
        let dir = std::env::temp_dir().join(format!("eyecam-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shared = Arc::new(Shared::default());
        let writer = LiveWriter::create(&dir.join("live")).unwrap();
        let mut w = Worker::new(writer, shared.clone(), dir.join("calib.json"), CalibFile::default(), dir.join("preview"));
        w.buffers = true;
        let no_face = {
            let mut img = vec![120u8; W * H];
            for y in 0..H {
                img[y * W + 282..(y + 1) * W].fill(4);
            }
            img
        };
        let face = drawn_eye(300.0);
        let fps = 90.0;
        let mut t = 100.0;
        // `secs` s of `img` on both eyes; the time from the start to the first frame with both eyes seen, if any
        let run = |w: &mut Worker, t: &mut f64, img: &[u8], secs: f64| {
            let n0 = shared.eyes_seen.load(Ordering::Relaxed);
            let t0 = *t;
            let mut first = None;
            for _ in 0..(secs * fps) as usize {
                for e in 0..2 {
                    w.frame(e, false, (*t * 1e9) as u64, -10.0, 0.9, img);
                }
                if first.is_none() && shared.eyes_seen.load(Ordering::Relaxed) > n0 {
                    first = Some(*t - t0);
                }
                *t += 1.0 / fps;
            }
            first
        };
        // A fresh engine finds that pupil at once (seen once a second of frames is in)
        assert!(run(&mut w, &mut t, &face, 2.0).is_some_and(|s| s < 1.1));
        // Started with the headset not on the face: 30 s of frames without one, then they stop and come back (the
        // hint, with no pupil in the last 10 s): a new wear, the engines fresh, and the face's pupils found again
        w.new_wear();
        w.eyes_unseen();
        assert_eq!(run(&mut w, &mut t, &no_face, 30.0), None);
        assert!(w.engines[0].wear_state().xmax < 290.0, "learnt from the frames without a face");
        w.eyes_unseen();
        t += 16.0;
        assert!(w.new_wear_hint("the eye frames came back"));
        assert!(w.away.is_some() && w.engines.iter().all(|e| e.wear_state().t_first.is_nan()));
        let seen = run(&mut w, &mut t, &face, 5.0);
        assert!(seen.is_some_and(|s| s < 1.1), "{seen:?}");
        assert!(w.away.is_none());
        // Taken off for 16 s, then the frames run on without a face for a minute (a headset set down with its cameras
        // on): waiting, the engines learning that; the pick-up stops the frames for 4 s (SteamVR starting its eye
        // tracker again), and the hint then, with no pupil in the last 10 s, starts them fresh: the face seen at once
        w.eyes_unseen();
        t += 16.0;
        assert_eq!(run(&mut w, &mut t, &no_face, 60.0), None);
        assert!(w.away.is_some() && w.engines[0].wear_state().xmax < 290.0);
        w.eyes_unseen();
        t += 4.0;
        assert!(w.new_wear_hint("the eye frames came back"));
        assert!(w.away.is_some());
        let seen = run(&mut w, &mut t, &face, 5.0);
        assert!(seen.is_some_and(|s| s < 1.1), "{seen:?}");
        assert!(w.away.is_none());
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_workers_new_wears_from_hints_go_to_off_count() {
        let dir = std::env::temp_dir().join(format!("eyecam-worker-wears-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shared = Arc::new(Shared::default());
        let writer = LiveWriter::create(&dir.join("live")).unwrap();
        let mut w = Worker::new(writer, shared.clone(), dir.join("calib.json"), CalibFile::default(), dir.join("preview"));
        // `secs` s of frames from `t0` at 90 a second on both eyes, each eye's pupil in its `share` of them
        let frames = |w: &mut Worker, t0: f64, secs: f64, share: [f64; 2]| {
            for k in 0..(secs * 90.0) as usize {
                let t = t0 + k as f64 / 90.0;
                for e in 0..2 {
                    let ok = ((k + 1) as f64 * share[e]).floor() > (k as f64 * share[e]).floor();
                    w.wear_seen[e].push(t, ok, NEW_WEAR_LOOK_S);
                    w.last_t[e] = t;
                    w.eyes_frame(e, t, ok);
                }
            }
        };
        let wears = |shared: &Shared| shared.take_worker_wears().len();
        // Worn; the frames pausing with the eyes there: "same wear", nothing for OffCount
        frames(&mut w, 0.0, 10.0, [0.75, 0.72]);
        w.eyes_unseen();
        assert!(!w.new_wear_hint("the eye frames came back"));
        frames(&mut w, 15.0, 5.0, [0.75, 0.72]);
        assert_eq!(wears(&shared), 0);
        // Eyes shut for 20 s while worn, squinted, half-shut: no hint, nothing
        frames(&mut w, 20.0, 20.0, [0.0, 0.0]);
        frames(&mut w, 40.0, 20.0, [0.15, 0.2]);
        frames(&mut w, 60.0, 20.0, [0.8, 0.3]);
        assert!(w.away.is_none() && wears(&shared) == 0);
        // 22:43, held in hand: 18 s without eyes (frames pausing), then "the eye frames came back" taken as a new
        // wear; both eyes a second later: one for OffCount
        frames(&mut w, 80.0, 0.5, [0.75, 0.72]);
        w.eyes_unseen();
        frames(&mut w, 85.0, 13.0, [0.0, 0.0]);
        w.eyes_unseen();
        assert!(w.new_wear_hint("the eye frames came back"));
        assert_eq!(wears(&shared), 0);
        frames(&mut w, 102.0, 1.2, [0.64, 0.65]);
        let got = shared.take_worker_wears();
        assert_eq!(got.len(), 1);
        assert!(got[0] > 0 && got[0] <= shared.eyes_seen.load(Ordering::SeqCst), "{got:?}");
        assert!(w.away.is_none());
        // A stop of over NEW_WEAR_GAP alone: OffCount's own stretch counts it, nothing from the worker
        frames(&mut w, 110.0, 5.0, [0.75, 0.72]);
        w.eyes_unseen();
        w.frames_stopped_for(30.0);
        frames(&mut w, 145.0, 1.2, [0.75, 0.72]);
        assert!(w.away.is_none() && wears(&shared) == 0);
        // ...but a hint taken as a new wear while it waits (no pupil in the last 10 s): one (OffCount takes it as the
        // eyes ending its own wait, once)
        w.eyes_unseen();
        w.frames_stopped_for(30.0);
        frames(&mut w, 180.0, 12.0, [0.0, 0.0]);
        w.eyes_unseen();
        assert!(w.new_wear_hint("the eye frames came back"));
        frames(&mut w, 196.0, 1.2, [0.75, 0.72]);
        assert_eq!(wears(&shared), 1);
        // A hint with both eyes seen already (just put on): one, at once
        frames(&mut w, 200.0, 9.0, [0.0, 0.0]);
        frames(&mut w, 209.0, 1.0, [1.0, 1.0]);
        assert!(w.new_wear_hint("the proximity sensor says worn again"));
        assert_eq!(wears(&shared), 1);
        // The desk with its cameras starting again and again: taken as a new wear, then "same wear" hints (the desk's
        // left eye has a "pupil" in 49% of its frames, and there is no radius history to refuse it), never both eyes:
        // nothing until the real wear, then one
        frames(&mut w, 220.0, 10.0, [0.0, 0.0]);
        w.eyes_unseen();
        assert!(w.new_wear_hint("the eye frames came back"));
        for k in 0..8 {
            frames(&mut w, 240.0 + 30.0 * k as f64, 25.0, [0.49, 0.0]);
            w.eyes_unseen();
            assert!(!w.new_wear_hint("the eye frames came back"));
        }
        assert!(w.away.is_some() && wears(&shared) == 0);
        frames(&mut w, 500.0, 1.2, [0.75, 0.72]);
        assert!(w.away.is_none() && wears(&shared) == 1);
        frames(&mut w, 502.0, 30.0, [0.75, 0.72]);
        assert_eq!(wears(&shared), 0);
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_old_calib_file_is_converted_once() {
        let dir = std::env::temp_dir().join(format!("eyecam-calib-convert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calib.json");
        // As builds before 2026-10-07 saved it: no "eyes", L = the right eye.
        let old = r#"{
  "version": 1,
  "setup_done": true,
  "wear": {"time": "w", "widen": "measured", "failed_eye": "R", "L": {"r_px": 61, "b_n": 0.7, "b_w": 0.9, "ap_n": 1.4, "ap_cl": 0.5, "pitch_n": -12, "lower_px": 230}, "R": {"r_px": 51, "b_n": 0.8, "b_w": 1, "ap_n": 1.5, "ap_cl": 0.6, "pitch_n": -14, "lower_px": 240}},
  "history": [
    {"time": "a", "L": {"step": 0.18, "gap": 0.8, "r_px": 60}, "R": {"step": 0.2, "gap": 0.9, "r_px": 50}}
  ]
}
"#;
        std::fs::write(&path, old).unwrap();
        let file = load_calib(&path);
        let w = file.wear.unwrap();
        assert_eq!((w[0].r_px, w[1].r_px, file.wear_failed_eye.as_str()), (51.0, 61.0, "L"));
        assert_eq!((file.history[0].1[0].r_px, file.history[0].1[1].r_px), (50.0, 60.0));
        // Saved with the marker: the same values from then on, never swapped again.
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(live::JSON_EYES_ANATOMICAL), "{saved}");
        // The file as it was, kept next to it first
        let backup = dir.join("calib.json.pre-anatomical");
        assert_eq!(pre_anatomical_path(&path), backup);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), old);
        let again = load_calib(&path);
        assert_eq!((again.wear, again.history.clone(), again.wear_failed_eye.as_str()), (file.wear, file.history.clone(), "L"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        // A file written now is left as it is.
        let now = file.to_json();
        std::fs::write(&path, &now).unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        let read = load_calib(&path);
        assert_eq!((read.wear, read.wear_failed_eye.as_str()), (file.wear, "L"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), now);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before);
        // An older eyecam saved it again without the marker (its own L = the right eye): converted again, and the
        // first copy kept, not overwritten by this one.
        let older = old.replace("\"r_px\": 61", "\"r_px\": 62");
        std::fs::write(&path, &older).unwrap();
        let reread = load_calib(&path);
        assert_eq!(reread.wear.unwrap()[1].r_px, 62.0);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), old);
        // None at all: empty, nothing written.
        std::fs::remove_file(&path).unwrap();
        assert!(load_calib(&path).wear.is_none() && !path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore]
    fn worker_on_a_session() {
        let s = Session::open(Path::new(&std::env::var("EYECAM_SESSION").unwrap()), false).unwrap();
        let dir = std::env::temp_dir().join(format!("eyecam-worker-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let calib = dir.join("calib.json");
        let shared = Arc::new(Shared::default());
        let (tx, handle) = spawn(&dir, calib.clone(), None, shared.clone()).unwrap();
        tx.send(Msg::Buffers(true)).unwrap();
        // The protocol's first four steps (lead_in, close, normal, widen) as a wear calibration.
        tx.send(Msg::Collect(CollectKind::Wear)).unwrap();
        for (label, t0, sec) in s.cues.iter().take(4) {
            tx.send(Msg::Step { label: label.clone(), t0: *t0, seconds: *sec }).unwrap();
        }
        let end = s.cues[3].1 + s.cues[3].2;
        let mut img = vec![0u8; W * H];
        for k in 0..s.frames(0).min(s.frames(1)) {
            for e in 0..2 {
                let t = s.t_cam[e][k];
                if t > end {
                    continue;
                }
                s.read(e, k, &mut img).unwrap();
                if s.upside_down(e) {
                    // Back to the stored (upside-down) orientation, as the polling loop sends it.
                    let mut raw = vec![0u8; W * H];
                    for y in 0..H {
                        raw[y * W..(y + 1) * W].copy_from_slice(&img[(H - 1 - y) * W..(H - y) * W]);
                    }
                    img = raw;
                }
                let pitch = s.valve.nearest(t).map_or(f32::NAN, |j| s.valve.pitch[e][j] as f32);
                let open = s.valve.nearest(t).map_or(f32::NAN, |j| s.valve.open[e][j] as f32);
                let upside_down = s.upside_down(e);
                tx.send(Msg::Frame { eye: e, upside_down, t_cam_ns: (t * 1e9) as u64, pitch, open, data: img.clone() }).unwrap();
            }
        }
        let (rtx, rrx) = mpsc::channel();
        tx.send(Msg::Finish(rtx, Some(dir.clone()))).unwrap();
        let result = rrx.recv().unwrap();
        eprintln!("wear calibration: {result:?}; {} us/frame", shared.us_per_frame.load(Ordering::Relaxed));
        assert!(result.is_ok());
        assert_eq!(shared.calib_state.load(Ordering::Relaxed) & 5, 5, "calibrated and the baseline seeded");
        assert!(shared.calib_saved.load(Ordering::Relaxed));
        let result = std::fs::read_to_string(dir.join("calib_result.json")).unwrap();
        assert!(crate::json::parse(&result).is_ok() && result.contains("\"ok\": true"), "{result}");
        assert!(std::fs::read_to_string(dir.join("calib_samples.csv")).unwrap().lines().count() > 1000);
        // ...and status.json's last_calib, read back from it
        assert!(result.contains("\"failed_eye\": "), "{result}");
        let last = shared.last_calib.lock().unwrap().clone().expect("last_calib");
        assert!(last.ok && last.pupil_frames[0] > 0.0 && last.normal_frames[0] > 0.0, "{last:?}");
        let text = std::fs::read_to_string(&calib).unwrap();
        let saved = crate::live::CalibFile::parse(&text).unwrap();
        assert!(saved.wear.is_some() && saved.history.len() == 1);
        let bytes = std::fs::read(dir.join("live")).unwrap();
        assert_eq!(&bytes[0..4], b"EYCM");
        let frames_l = u64::from_le_bytes(bytes[56 + 16..56 + 24].try_into().unwrap());
        assert!(frames_l > 1000, "{frames_l}");
        tx.send(Msg::Shutdown).unwrap();
        handle.join().unwrap();
        let bytes = std::fs::read(dir.join("live")).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[52..56].try_into().unwrap()), 0, "live cleared at exit");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

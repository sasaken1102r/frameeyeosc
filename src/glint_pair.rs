//! gaze_source "pupil"'s correction for the headset's slip, from the two glints on the cornea in front of each pupil.
//! The pupil source maps where each pupil centre is in its eye camera's picture (eyeball.rs pupil_ray, a map per eye
//! from the whole eye fit), so a headset that slips or is re-seated moves the gaze as if the eyes had turned (about 1°
//! per px). Two of the eye-tracking LEDs' reflections (glints) lie over the pupil, one above the other, and move with
//! the camera against the eye, but only part of the way with the eye turning. eyecam-rec publishes every glint it finds
//! near each pupil (the live file's glint points part, eyecam_live.rs CamPoints, while frameeyeosc asks for them with
//! `glints on`), and here, per eye:
//!   - the pair: of the glints within NEAR x the iris radius of the pupil centre, the two (the upper and the lower) whose
//!     spacing is within PAIR_TOL_PX of the wearer's own (`s0`), the brightest such two by their area. `s0` is the median
//!     spacing over the whole eye fit's frames of the pairs that look like one (BOOT_*), of those near the spacing most
//!     of them have when that is over BOOT_DY_PX (spacing_of);
//!   - the pair's midpoint m follows the pupil p partly (K, fitted per eye by least squares over the fit's frames, when
//!     the headset has not moved; typically about 0.5 each way) and the camera's slip s against the eye fully, but the
//!     pupil moves by the slip too: m = r0 + K (p - pm) + (I - K) s. So each frame's raw slip is
//!     s = (I - K)^-1 (m - r0 - K (p - pm)), with pm the fit's mean pupil centre and r0 the midpoint at pm then.
//!     K has to pass a check (K_DIAG, K_OFF). The pair can be seen at a few of the fit's dots only (3 or 4 on the
//!     developer's eyes, on the nose side and below), and at one of them be another two LEDs' glints: that alone moves
//!     the least squares' K far off (the left eye's 0.12 / 1.30 of 2026-12-13 21:10, refused then, with no slip
//!     correction at all since both eyes have to agree). So a K that fails is made again from the fit's pupil cells
//!     with the one that misses the others most left out (CAL_CELLS, CELL_MISS_PX), and failing that too, the eye
//!     takes the usual K (K_USUAL): on the recorded runs, an eye on it keeps most of the correction (re-seats 3.0 /
//!     3.5° median instead of 2.9 / 2.9° with its own, 8-11° without any). The journal lists the pupil cells then.
//!     Where the midpoint sits off that straight line at each of the fit's pupil cells is kept too (CellOffsets), and
//!     taken off each frame's raw slip by the cell nearest its pupil;
//!   - that is noisy, and wrong in its own way at each pupil position (the cornea isn't a sphere), so it is only trusted
//!     as a vote: every TICK_S, the frames of the last WINDOW_S with a pair, the eye open with its lids clear (eyecam-rec's
//!     eyelid at least LID_MIN and squint below SQUINT_MAX, both measured with this wear's baseline (Live::lids_usable):
//!     a squint pushes the lid onto the lower glint and reads as a 6 px slip) and its pupil rim seen (VIS_MIN) are put
//!     in CELL_PX cells by pupil position; each cell with MIN_CELL frames gives its median, and at least two cells
//!     within AGREE_PX of the cells' median give the eye's estimate R. An eye with no frame for longer than WINDOW_S
//!     has no estimate until its window fills again;
//!   - the correction c only steps: when each eye's last STEPS estimates agree within AGREE_PX of their median and are
//!     all further than STEP_PX from its c, both eyes ready at the same tick, each eye's c becomes the median of those,
//!     and is held until the next step. Both eyes, as a slip moves both cameras: one eye's estimate alone moving is the
//!     cornea or a lid, not the headset. With an eye on the usual K, whose estimate also moves a little with where the
//!     eye looks, one of the two eyes' last STEPS estimates also have to be all further than CLEAR_PX (CLEAR_PX_BOTH
//!     with both eyes on it). That needs both eyes' estimates on the same few ticks, which the eyes looking about
//!     (the dots of a check) seldom give: so each eye's estimates of the last LONG_S are kept as well, and when both eyes
//!     have LONG_MIN of them, the newest at most LONG_FRESH_S old (the two medians of about the same time), at least
//!     half within AGREE_PX of their median, each eye's median further than STEP_PX
//!     from its c (1 / 2 px more with one / both eyes on the usual K) steps c to those medians, each eye to its own (a
//!     re-seat can turn the headset: the eyes' slips differ, 10 px across on 2026-12-15 21:52);
//!   - the pupil centre the map takes is p - base - c, with c eased over EASE_S after a step; `base` is the shift the
//!     map was fitted with (see below).
//! The calibration (s0, pm, r0, K and the cells' offsets per eye) is made at the end of each whole eye fit (end_set) from the frames of its
//! captures (start_set / collecting), and kept with the pupil map (its file, eyeball_map.rs): until then there is no
//! step (c = 0). A centre capture (a re-center by hand or when the headset is put on, or a whole fit's first dot)
//! re-zeroes c to the eye's current estimate where it has one (the map's centre is set again from that dot, so the
//! slip so far is taken up there), and no step is taken while the captures of a fit or re-center go on (SET_IDLE_S).
//! That estimate can be missing (the window not full yet after putting the headset on) or partly of the frames from
//! before a re-seat, so after the centre capture, the first estimate whose whole window lies after it is taken up as
//! well, without moving the gaze sent: c becomes that estimate and base takes the difference (base + c stays), so the
//! slip the map's new centre took up is not taken out a second time by a step later.
//! At the end of a whole fit, an eye whose map was fitted again takes base + c as its new base and c = 0 with its new
//! calibration: its map is of the pupil less base + c as it was during the fit.
//! Replayed on the recorded runs (2026-12-13, held-out dots, combined gaze median / p90 / worst): the re-seat runs of
//! 2026-11-14 from 8.1 / 13.2 / 15.1° and 10.6 / 13.7 / 15.9° without it to 2.9 / 7.1 / 10.2° and 2.9 / 10.4 / 12.8°,
//! the slip guide's video checks from 12.4 / 16.0 / 17.3° to 1.9 / 9.5 / 14.2°; no step at all on the two wearers' own
//! fits and checks of 2026-12-10, and 1 in 25.5 minutes of normal wear (after a dark screen).

use crate::eyecam_live::{CamPoints, Live, POINT_MAX};
use std::collections::VecDeque;

/// Of the glints, only those within this many iris radii of the pupil centre (on the cornea in front of the pupil).
pub const NEAR: f64 = 0.9;
/// A pair's spacing (lower minus upper glint, px) within this of the wearer's own.
pub const PAIR_TOL_PX: f64 = 5.0;
/// What looks like the pair before the wearer's own spacing is known: about one above the other (12 to 17 px on the
/// recorded runs of 2026-11)...
pub const BOOT_DX_PX: f64 = 4.0;
pub const BOOT_DY_PX: (f64, f64) = (9.0, 18.0);
/// ...or up to this far apart (px) when the fit's pairs sit over BOOT_DY_PX (spacing_of): the spacing goes with how near
/// the eye sits to its camera, so a wearer whose eye looks larger in its camera has the pair further apart (18 to 23 px
/// on recorded runs of 2026-12). With BOOT_DY_PX alone, such an eye's fit found the pair too seldom for a calibration,
/// or took two other LEDs' glints about 10 px apart for it (and the usual K).
pub const BOOT_WIDE_PX: f64 = 30.0;
/// The spacing most of the fit's pairs have: the one (of at most SPACING_SEEDS tried) with the most within this (px),
/// then the median of those within this of their own median.
pub const SPACING_PX: f64 = 2.5;
pub const SPACING_SEEDS: usize = 200;
/// The pairs over BOOT_DY_PX are taken only when that spacing has at least this many times the fit's frames with a pair
/// within BOOT_DY_PX (when those are MIN_CAL_FRAMES or more): each frame's largest pair up to BOOT_WIDE_PX can be two
/// glints of three (the outer two of three 11 px apart), so a few more of them must not move an eye that calibrated
/// within BOOT_DY_PX. On the recorded runs, every eye whose most common spacing was over BOOT_DY_PX had 1.9 to 65 times
/// as many.
pub const WIDE_MARGIN: f64 = 1.5;
/// The estimate is made this often (s)...
pub const TICK_S: f64 = 0.5;
/// ...from the frames of this long before (s)...
pub const WINDOW_S: f64 = 8.0;
/// ...put in cells of this size by pupil position (px)...
pub const CELL_PX: f64 = 12.0;
/// ...each needing this many frames (and the window twice that)...
pub const MIN_CELL: usize = 10;
/// ...and at least two cells within this of the cells' median (px).
pub const AGREE_PX: f64 = 3.0;
/// A frame counts with the pupil's rim seen at least this much (eyecam-rec's pupil_vis)...
pub const VIS_MIN: f64 = 0.95;
/// ...and its lids clear: eyecam-rec's eyelid at least this, and its squint below this.
pub const LID_MIN: f64 = 0.6;
pub const SQUINT_MAX: f64 = 0.2;
/// A step: both eyes' last STEPS estimates further than this from their correction (px)...
pub const STEP_PX: f64 = 6.0;
pub const STEPS: usize = 3;
/// With an eye on the usual K, one of the two eyes' last STEPS estimates all further than this from its correction
/// too (px), or this with both eyes on it: the usual K's estimate is off by (K - K_USUAL)(p - pm) where the eye looks
/// away from the fit's mean pupil, so the two eyes can both sit just over STEP_PX with no slip. Replayed with eyes
/// forced to the usual K (2026-12-14): one eye forced gave a step in 6 minutes of normal wear with both eyes 6.0 and
/// 6.1 px off, none with this; the re-seats' and slip guide's steps kept (medians within 0.15°)
pub const CLEAR_PX: f64 = 7.0;
pub const CLEAR_PX_BOTH: f64 = 8.0;
/// A step from the eyes' estimates of the last this long (s), each eye with at least LONG_MIN of them: both eyes'
/// medians further than STEP_PX from their correction (with an eye on the usual K, that plus 1 px, or 2 with both), at
/// least half of each eye's estimates within AGREE_PX of its median. Replayed 2026-12-15 (the Python model of the core on the labelled runs): the same shifts as without it on every
/// labelled run; the 21:45 re-seat run's dots alone (none taken by STEPS in a row) the third re-seat's 20.8 / 17.5 px
/// to 5.3 / 5.5 px in its dot set. A deadband of 3-5 px, or either eye alone, or this instead of the STEPS rule all
/// moved it in normal wear (2 to 15 times) and made the labelled runs worse (the estimate is off by a few px with
/// where the eyes look, and the re-seats of 2026-11-14 need the quick step).
pub const LONG_S: f64 = 30.0;
pub const LONG_MIN: usize = 15;
/// ...with each eye's newest estimate at most this old (s): LONG_MIN fit in 7.5 s, so without it an eye whose
/// estimates stopped could step to where the headset sat 20 s before while the other eye steps to where it sits now
/// (two moves within LONG_S). The 21:45 run's third re-seat stepped with the right eye's newest 13.5 s old (the eyes
/// looking about the dots: an estimate needs two pupil cells of MIN_CELL frames within WINDOW_S). The newest has to
/// sit within AGREE_PX of its eye's median as well: LONG_MIN from before a move and one fresh one after it would pass
/// the rest. Two moves within LONG_FRESH_S can still mix the eyes' places.
pub const LONG_FRESH_S: f64 = 15.0;
/// A step is eased in over this long (s).
pub const EASE_S: f64 = 0.5;
/// No step while a fit's or re-center's captures go on, nor for this long after the last frame one collected (s).
pub const SET_IDLE_S: f64 = 15.0;
/// A calibration needs this many of the fit's frames with a pair per eye...
pub const MIN_CAL_FRAMES: usize = 60;
/// ...with the pupil spread at least this much each way among them (px, standard deviation), for K.
pub const MIN_CAL_SPREAD_PX: f64 = 3.0;
/// How far the pair follows the pupil (K) passes the check with its diagonal within K_DIAG and the rest within K_OFF
/// (every good calibration in the recorded runs had 0.35 to 0.56 and at most 0.12)...
pub const K_DIAG: (f64, f64) = (0.3, 0.7);
pub const K_OFF: f64 = 0.15;
/// ...else K from the fit's pupil cells (CELL_PX, each with MIN_CELL frames), at least CAL_CELLS of them, the worst left
/// out while it misses the others' fit by more than CELL_MISS_PX (one place where the pair is another two LEDs')...
pub const CAL_CELLS: usize = 3;
pub const CELL_MISS_PX: f64 = 3.0;
/// ...or that fails the check but no cell was left out, its diagonal is within K_WIDE (the check before 2026-12-14)
/// and each of it within K_NEAR_FIT of the fit's own (a K of this eye's, a little off the usual, not a wrong pair)...
pub const K_WIDE: (f64, f64) = (0.2, 0.8);
pub const K_NEAR_FIT: f64 = 0.1;
/// ...and failing all that, the usual K (the median of the good calibrations in the replays, 2026-12-13).
pub const K_USUAL: M2 = [[0.48, -0.05], [-0.03, 0.44]];
/// The journal lists at most this many of the pupil cells when the fit's K is not used.
pub const CELL_LINES: usize = 16;
/// A frame's raw slip takes the offset of the fit's pupil cell nearest its pupil (CellOffsets) within this (px), and
/// none further away...
pub const CELL_NEAR_PX: f64 = 18.0;
/// ...of at most this many cells (those with the most frames; a whole fit had 4 to 19)...
pub const MAX_OFFSET_CELLS: usize = 48;
/// ...each with an offset of at most this (px; more is not the cornea's shape but another two LEDs' glints there, as
/// is a cell left out of the cells' K: either is kept with offset 0, so the frames there take none, not a
/// neighbouring cell's). Replayed 2026-12-15: the same shifts sent on every recorded run, and the no-slip estimates'
/// worst 20.5 px -> 13.6 px.
pub const MAX_OFFSET_PX: f64 = 8.0;
/// The most frames a set collects per eye (about 4 minutes at 90 a second).
pub const MAX_SET_FRAMES: usize = 20_000;
/// The journal says how the estimates went (how far each eye's sat from its correction, how often both were past
/// STEP_PX) once per this many seconds of ticks: without it a slip that took no step leaves nothing to tell whether the
/// glint pair saw it (2026-12-15 21:14, a re-seat the pupil map read 5° off with no step).
pub const SUMMARY_S: f64 = 60.0;

type V2 = [f64; 2];
type M2 = [[f64; 2]; 2];

/// One eye's frame with its glints near the pupil.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The frame's time (s; the camera's capture time).
    pub t: f64,
    /// The pupil centre (px, the glints' picture).
    pub pupil: V2,
    /// The iris radius in use (px).
    pub r_used: f64,
    /// The share of the pupil's rim seen (0..1; NaN: not known).
    pub pupil_vis: f64,
    /// eyecam-rec's closed, eyelid and squint for the frame.
    pub closed: bool,
    pub lid: f64,
    pub squint: f64,
    /// Up to POINT_MAX glints (x, y, area), brightest first, `count` of them.
    pub glints: [[f32; 3]; POINT_MAX],
    pub count: usize,
}

impl Frame {
    /// The eye's frame from eyecam-rec's live values, when it has a pupil and its glints were looked for.
    pub fn of(live: &Live, eye: usize) -> Option<Self> {
        let points: &CamPoints = live.points[eye].as_ref()?;
        let slip = live.slip[eye].as_ref().filter(|slip| slip.time_ns == points.time_ns)?;
        let pupil = slip.pupil?;
        let values = &live.eyes[eye];
        // (the eyelid and squint only where they are measured with this wear's baseline: NaN, not clear, before it)
        let usable = live.lids_usable()[eye];
        let lids = |v: f32| if usable { f64::from(v) } else { f64::NAN };
        Some(Self {
            t: points.time_ns as f64 / 1e9,
            pupil: pupil.map(f64::from),
            r_used: f64::from(points.r_used),
            pupil_vis: f64::from(points.pupil_vis),
            closed: values.closed,
            lid: lids(values.lid),
            squint: lids(values.squint),
            glints: points.points,
            count: points.count.min(POINT_MAX),
        })
    }

    /// Whether the frame's lids are clear and its pupil's rim seen, for the estimate (a NaN eyelid, squint or rim: not
    /// measured, so not clear).
    fn clear(&self) -> bool {
        // (NaN compares false)
        !self.closed && self.pupil_vis >= VIS_MIN && self.lid >= LID_MIN && self.squint < SQUINT_MAX
    }

    /// The pair's midpoint and spacing (lower minus upper glint): of the glints within NEAR iris radii of the pupil,
    /// the two whose spacing is within PAIR_TOL_PX of `s0` (without one: looks like the pair, BOOT_DX_PX and
    /// BOOT_DY_PX), the largest together.
    pub fn pair(&self, s0: Option<V2>) -> Option<(V2, V2)> {
        match s0 {
            None => self.looking(BOOT_DY_PX.1),
            Some(s0) => self.best(|sep| (sep[0] - s0[0]).hypot(sep[1] - s0[1]) <= PAIR_TOL_PX),
        }
    }

    /// The largest two glints within NEAR iris radii of the pupil that look like the pair, at most `top` px apart.
    fn looking(&self, top: f64) -> Option<(V2, V2)> {
        self.best(|sep| sep[0].abs() < BOOT_DX_PX && sep[1] > BOOT_DY_PX.0 && sep[1] < top)
    }

    /// The largest two glints within NEAR iris radii of the pupil whose spacing `fits`: their midpoint and spacing.
    fn best(&self, fits: impl Fn(V2) -> bool) -> Option<(V2, V2)> {
        let mut best: Option<(f64, V2, V2)> = None;
        for (area, mid, sep) in self.twos() {
            if fits(sep) && best.is_none_or(|(most, ..)| area > most) {
                best = Some((area, mid, sep));
            }
        }
        best.map(|(_, mid, sep)| (mid, sep))
    }

    /// Every two glints within NEAR iris radii of the pupil: their area together, midpoint and spacing (lower minus
    /// upper glint).
    fn twos(&self) -> Vec<(f64, V2, V2)> {
        let p = self.pupil;
        let reach = NEAR * self.r_used;
        if !(p.iter().all(|v| v.is_finite()) && reach.is_finite()) {
            return Vec::new();
        }
        let inside = |g: &[f32; 3]| {
            let (x, y) = (f64::from(g[0]), f64::from(g[1]));
            x.is_finite() && y.is_finite() && (x - p[0]).hypot(y - p[1]) <= reach
        };
        let glints = &self.glints[..self.count.min(POINT_MAX)];
        let mut out = Vec::new();
        for a in 0..glints.len() {
            if !inside(&glints[a]) {
                continue;
            }
            for b in a + 1..glints.len() {
                if !inside(&glints[b]) {
                    continue;
                }
                let (ga, gb) = (glints[a].map(f64::from), glints[b].map(f64::from));
                let (upper, lower) = if ga[1] <= gb[1] { (ga, gb) } else { (gb, ga) };
                let sep = [lower[0] - upper[0], lower[1] - upper[1]];
                let area = [ga[2], gb[2]].iter().map(|v| if v.is_finite() { *v } else { 0.0 }).sum::<f64>();
                out.push((area, [(upper[0] + lower[0]) / 2.0, (upper[1] + lower[1]) / 2.0], sep));
            }
        }
        out
    }
}

/// How a fit's pair spacing was taken (spacing_of), for the journal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub s0: V2,
    /// From the pairs over BOOT_DY_PX (else the median of those within it, as before 2026-12-16).
    pub wide: bool,
    /// The most common spacing up to BOOT_WIDE_PX, and the fit's frames with their largest pair within SPACING_PX of it.
    pub most: V2,
    pub most_frames: usize,
    /// The fit's frames with a pair within BOOT_DY_PX.
    pub narrow_frames: usize,
}

impl Spacing {
    /// For the journal: which pairs it is from, and both counts.
    fn text(&self) -> String {
        let (lo, hi) = BOOT_DY_PX;
        if self.wide {
            format!(
                "from the {} frames with a pair near the most common spacing, over {hi} px apart; {} frames had a pair \
                 {lo} to {hi} px apart",
                self.most_frames, self.narrow_frames
            )
        } else {
            format!(
                "the median of the {} frames with a pair {lo} to {hi} px apart; the most common spacing up to \
                 {BOOT_WIDE_PX} px was {:.1} px, in {} frames",
                self.narrow_frames, self.most[1], self.most_frames
            )
        }
    }
}

/// The wearer's pair spacing from a fit's frames. Of each frame's largest two glints that look like the pair up to
/// BOOT_WIDE_PX apart, the spacing (of at most SPACING_SEEDS tried) the most of them are within SPACING_PX of. When that
/// is over BOOT_DY_PX's top, with WIDE_MARGIN times the frames with a pair within BOOT_DY_PX (or those fewer than
/// MIN_CAL_FRAMES): the median of those within SPACING_PX of their own median (one step, so a second group of pairs a
/// few px away, as with the headset worn lower, does not pull it). Else the median of each frame's largest two within
/// BOOT_DY_PX, as before 2026-12-16 (the replays' calibrations of 12 to 17 px otherwise moved by 0.1 to 0.3 px, and with
/// them which frames at the edge of PAIR_TOL_PX counted: a slip step 15 s later on one run). None without any pair.
fn spacing_of(frames: &[Frame]) -> Option<Spacing> {
    let wide: Vec<V2> = frames.iter().filter_map(|f| f.looking(BOOT_WIDE_PX)).map(|(_, sep)| sep).collect();
    let near = |at: V2| wide.iter().copied().filter(move |s| (s[0] - at[0]).hypot(s[1] - at[1]) <= SPACING_PX);
    let stride = wide.len().div_ceil(SPACING_SEEDS).max(1);
    // (the first of the most, so the same frames give the same spacing)
    let mut best: Option<(V2, usize)> = None;
    for seed in wide.iter().step_by(stride) {
        let n = near(*seed).count();
        if best.is_none_or(|(_, most)| n > most) {
            best = Some((*seed, n));
        }
    }
    let (most, most_frames) = best?;
    let narrow: Vec<V2> = frames.iter().filter_map(|f| f.pair(None)).map(|(_, sep)| sep).collect();
    let narrow_frames = narrow.len();
    let wide_wins = most[1] >= BOOT_DY_PX.1
        && (narrow_frames < MIN_CAL_FRAMES || most_frames as f64 >= WIDE_MARGIN * narrow_frames as f64);
    let s0 = if wide_wins {
        let centre = median2(&near(most).collect::<Vec<_>>());
        median2(&near(centre).collect::<Vec<_>>())
    } else if narrow.is_empty() {
        return None;
    } else {
        median2(&narrow)
    };
    Some(Spacing { s0, wide: wide_wins, most, most_frames, narrow_frames })
}

/// The median of some numbers (the mean of the middle two of an even count); NaN of none.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    match n {
        0 => f64::NAN,
        _ if n % 2 == 1 => values[n / 2],
        _ => (values[n / 2 - 1] + values[n / 2]) / 2.0,
    }
}

/// Each coordinate's median.
fn median2(points: &[V2]) -> V2 {
    [0, 1].map(|k| median(points.iter().map(|p| p[k]).collect()))
}

fn inverse(m: M2) -> Option<M2> {
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    (det.abs() > 1e-9).then(|| [[m[1][1] / det, -m[0][1] / det], [-m[1][0] / det, m[0][0] / det]])
}

fn times(m: M2, v: V2) -> V2 {
    [m[0][0] * v[0] + m[0][1] * v[1], m[1][0] * v[0] + m[1][1] * v[1]]
}

/// Whether the cells' K `k`, failing the check, is still this eye's own: more than CAL_CELLS cells (with only those,
/// none could be left out, and a cell of another two LEDs' moves the cells' K the way it moved the fit's), none left
/// out, its diagonal within K_WIDE and all of it within K_NEAR_FIT of the fit's own K.
fn cells_k_is_own(k: M2, fit_k: M2, cells: &[Cell]) -> bool {
    cells.len() > CAL_CELLS
        && cells.iter().all(|c| !c.left_out)
        && [k[0][0], k[1][1]].iter().all(|d| (K_WIDE.0..=K_WIDE.1).contains(d))
        && (0..2).all(|i| (0..2).all(|j| (k[i][j] - fit_k[i][j]).abs() <= K_NEAR_FIT))
}

/// The weighted least squares of the pair's midpoints on the pupil centres (`points`: pupil, midpoint, weight).
struct Follow {
    /// The weighted mean pupil and midpoint (px).
    pm: V2,
    mm: V2,
    /// The pupils' weighted (co)variance sums about pm, and the weights' sum.
    cov: M2,
    total: f64,
    /// How the midpoint follows the pupil: None when the pupils lie along one line.
    k: Option<M2>,
}

impl Follow {
    fn of(points: &[(V2, V2, f64)]) -> Self {
        let total: f64 = points.iter().map(|(_, _, w)| w).sum();
        let mean = |at: fn(&(V2, V2, f64)) -> V2| {
            [0, 1].map(|k| points.iter().map(|q| at(q)[k] * q.2).sum::<f64>() / total)
        };
        let (pm, mm) = (mean(|q| q.0), mean(|q| q.1));
        // Least squares of the midpoint on 1 and p - pm, each coordinate (p - pm has mean 0, so the slopes come from
        // its covariance alone)
        let mut cov = [[0.0; 2]; 2];
        let mut cross = [[0.0; 2]; 2];
        for (p, m, w) in points {
            let d = [p[0] - pm[0], p[1] - pm[1]];
            for i in 0..2 {
                for j in 0..2 {
                    cov[i][j] += w * d[i] * d[j];
                    cross[i][j] += w * (m[i] - mm[i]) * d[j];
                }
            }
        }
        // k[i][j] = d midpoint_i / d pupil_j: cross times cov^-1
        let k = inverse(cov)
            .map(|inv| [0, 1].map(|i| [0, 1].map(|j| cross[i][0] * inv[0][j] + cross[i][1] * inv[1][j])));
        Self { pm, mm, cov, total, k }
    }

    /// How far a point's midpoint is from where this fit puts it (px).
    fn miss(&self, k: M2, p: V2, m: V2) -> f64 {
        let follow = times(k, [p[0] - self.pm[0], p[1] - self.pm[1]]);
        (m[0] - self.mm[0] - follow[0]).hypot(m[1] - self.mm[1] - follow[1])
    }
}

/// Whether a K looks like an eye's pair following its pupil: about half way each way, little across (K_DIAG, K_OFF).
pub fn k_passes(k: M2) -> bool {
    let all = k.iter().flatten().all(|v| v.is_finite());
    all && [k[0][0], k[1][1]].iter().all(|d| (K_DIAG.0..=K_DIAG.1).contains(d))
        && k[0][1].abs() <= K_OFF
        && k[1][0].abs() <= K_OFF
}

/// One of the fit's pupil cells (CELL_PX) with MIN_CELL frames with the pair: their median pupil and midpoint (px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub pupil: V2,
    pub mid: V2,
    pub frames: usize,
    /// Left out of the cells' K: it missed the others' fit by more than CELL_MISS_PX.
    pub left_out: bool,
}

/// The fit's pairs (pupil, midpoint) in CELL_PX cells by the pupil's place, those with MIN_CELL of them, in the order
/// of their places (x, then y).
fn cells_of(pairs: &[(V2, V2)]) -> Vec<Cell> {
    let mut by_place: std::collections::BTreeMap<(i64, i64), Vec<(V2, V2)>> = Default::default();
    for (p, m) in pairs {
        let key = ((p[0] / CELL_PX).floor() as i64, (p[1] / CELL_PX).floor() as i64);
        by_place.entry(key).or_default().push((*p, *m));
    }
    by_place
        .into_values()
        .filter(|v| v.len() >= MIN_CELL)
        .map(|v| Cell {
            pupil: median2(&v.iter().map(|(p, _)| *p).collect::<Vec<_>>()),
            mid: median2(&v.iter().map(|(_, m)| *m).collect::<Vec<_>>()),
            frames: v.len(),
            left_out: false,
        })
        .collect()
}

/// Where the pair's midpoint sits off the calibration's straight line at each of the fit's pupil cells: the cornea
/// isn't a sphere, so m - r0 - K (p - pm) is a little different at each place the eye looks (the fit's cells' medians
/// 0.3 to 3.4 px off it on the recorded runs, 2026-12-15). A frame's raw slip takes the offset of the cell nearest its
/// pupil, within CELL_NEAR_PX (none further away), so the estimate moves less with which cells its window has.
/// Replayed on the recorded runs (2026-12-15, held-out dots, median / p90): re-seats 3.19 / 7.1° -> 2.39 / 7.3° and
/// 3.02 / 10.4° -> 2.72 / 9.2°, the slip guide 1.90 / 9.5° -> 1.66 / 6.3°; the wearers' own fits the same, and no
/// step more in normal wear (none in 25.5 minutes; the slip guide's one after a dark screen stays).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellOffsets {
    /// Per cell: its median pupil (px) and its median offset (px, midpoint units), `n` of them.
    cells: [[f64; 4]; MAX_OFFSET_CELLS],
    n: usize,
}

impl Default for CellOffsets {
    fn default() -> Self {
        Self { cells: [[0.0; 4]; MAX_OFFSET_CELLS], n: 0 }
    }
}

impl CellOffsets {
    /// From the fit's pairs (pupil, midpoint): per CELL_PX cell with MIN_CELL of them, the median pupil and the median
    /// of m - r0 - K (p - pm); the MAX_OFFSET_CELLS with the most frames, those over MAX_OFFSET_PX or left out of the
    /// cells' K (`cells`: the calibration's pupil cells, when the cells' K was tried) with offset 0.
    fn of(pairs: &[(V2, V2)], pm: V2, r0: V2, k: M2, cells: &[Cell]) -> Self {
        let place = |p: V2| ((p[0] / CELL_PX).floor() as i64, (p[1] / CELL_PX).floor() as i64);
        let left_out: Vec<(i64, i64)> = cells.iter().filter(|c| c.left_out).map(|c| place(c.pupil)).collect();
        let mut by_place: std::collections::BTreeMap<(i64, i64), Vec<(V2, V2)>> = Default::default();
        for (p, m) in pairs {
            let follow = times(k, [p[0] - pm[0], p[1] - pm[1]]);
            let off = [m[0] - r0[0] - follow[0], m[1] - r0[1] - follow[1]];
            by_place.entry(place(*p)).or_default().push((*p, off));
        }
        // (a cell over MAX_OFFSET_PX or left out is kept with offset 0, so the frames there take none, not a
        // neighbouring cell's)
        let mut kept: Vec<(usize, [f64; 4])> = by_place
            .into_iter()
            .filter(|(_, v)| v.len() >= MIN_CELL)
            .map(|(key, v)| {
                let p = median2(&v.iter().map(|(p, _)| *p).collect::<Vec<_>>());
                let o = median2(&v.iter().map(|(_, o)| *o).collect::<Vec<_>>());
                let o = if left_out.contains(&key) || o[0].hypot(o[1]) > MAX_OFFSET_PX { [0.0; 2] } else { o };
                (v.len(), [p[0], p[1], o[0], o[1]])
            })
            .collect();
        // (the most frames first, the first of equal ones kept: a stable sort)
        kept.sort_by(|a, b| b.0.cmp(&a.0));
        let mut out = Self::default();
        for (_, c) in kept.into_iter().take(MAX_OFFSET_CELLS) {
            out.cells[out.n] = c;
            out.n += 1;
        }
        out
    }

    /// How many cells there are (those kept at 0 included).
    pub fn len(&self) -> usize {
        self.n
    }

    /// How many of them are kept at 0 (over MAX_OFFSET_PX or left out of the cells' K).
    pub fn zeroed(&self) -> usize {
        self.cells[..self.n].iter().filter(|c| c[2] == 0.0 && c[3] == 0.0).count()
    }

    /// Whether there are none (a calibration from before them: every offset 0).
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// The largest offset (px), 0 without any.
    pub fn largest(&self) -> f64 {
        self.cells[..self.n].iter().map(|c| c[2].hypot(c[3])).fold(0.0, f64::max)
    }

    /// The offset for a pupil at `p`: the nearest cell's within CELL_NEAR_PX, else none (0).
    fn at(&self, p: V2) -> V2 {
        let mut best: Option<(f64, V2)> = None;
        for c in &self.cells[..self.n] {
            let d = (p[0] - c[0]).hypot(p[1] - c[1]);
            if d <= CELL_NEAR_PX && best.is_none_or(|(nearest, _)| d < nearest) {
                best = Some((d, [c[2], c[3]]));
            }
        }
        best.map_or([0.0; 2], |(_, off)| off)
    }

    /// Its numbers for the file: n, then per cell pupil x y and offset x y.
    fn text(&self) -> String {
        let mut text = self.n.to_string();
        for c in &self.cells[..self.n] {
            text += &format!(" {} {} {} {}", c[0], c[1], c[2], c[3]);
        }
        text
    }

    fn parse(text: &str) -> Option<Self> {
        let v: Vec<f64> = text.split_whitespace().map(|v| v.parse::<f64>().ok()).collect::<Option<_>>()?;
        let n = *v.first()? as usize;
        if v[0] != n as f64 || n > MAX_OFFSET_CELLS || v.len() != 1 + 4 * n || !v.iter().all(|v| v.is_finite()) {
            return None;
        }
        let mut out = Self { n, ..Self::default() };
        for (i, c) in v[1..].chunks(4).enumerate() {
            out.cells[i] = [c[0], c[1], c[2], c[3]];
        }
        Some(out)
    }
}

/// K from the cells' medians, each weighted by its frames: while CAL_CELLS would still be left, the cell the fit misses
/// most is left out when the fit of the others misses it by more than CELL_MISS_PX. None with fewer than CAL_CELLS.
fn cells_k(cells: &mut [Cell]) -> Option<M2> {
    let fit = |cells: &[Cell], skip: Option<usize>| {
        let points: Vec<(V2, V2, f64)> = cells
            .iter()
            .enumerate()
            .filter(|(i, c)| !c.left_out && Some(*i) != skip)
            .map(|(_, c)| (c.pupil, c.mid, c.frames as f64))
            .collect();
        Follow::of(&points)
    };
    let kept = |cells: &[Cell]| cells.iter().filter(|c| !c.left_out).count();
    while kept(cells) > CAL_CELLS {
        let all = fit(cells, None);
        let Some(k) = all.k else { break };
        // (the first of the worst, as the replays' study took it)
        let mut worst: Option<(usize, f64)> = None;
        for (i, c) in cells.iter().enumerate().filter(|(_, c)| !c.left_out) {
            let miss = all.miss(k, c.pupil, c.mid);
            if worst.is_none_or(|(_, most)| miss > most) {
                worst = Some((i, miss));
            }
        }
        let Some((j, _)) = worst else { break };
        let others = fit(cells, Some(j));
        let Some(k2) = others.k else { break };
        if others.miss(k2, cells[j].pupil, cells[j].mid) > CELL_MISS_PX {
            cells[j].left_out = true;
        } else {
            break;
        }
    }
    if kept(cells) < CAL_CELLS {
        return None;
    }
    fit(cells, None).k
}

/// A K for the journal ("K a b / c d"; "no K" without one).
fn k_text(k: Option<M2>) -> String {
    k.map_or("no K".to_owned(), |k| format!("K {:.2} {:.2} / {:.2} {:.2}", k[0][0], k[0][1], k[1][0], k[1][1]))
}

/// The journal's lines of an eye's pupil cells (at most CELL_LINES, then how many more), when the fit's K was not used
/// or there was no calibration: what the next look at a bad fit needs, the fit's frames are not kept.
fn cell_lines(side: &str, cells: &[Cell]) -> Vec<String> {
    if cells.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "Pupil slip: the {side} eye's pupil cells of the fit ({CELL_PX} px, {MIN_CELL} frames with the pair or more): \
         pupil -> pair midpoint (px), frames"
    )];
    for c in cells.iter().take(CELL_LINES) {
        lines.push(format!(
            "Pupil slip:   {side} {:.1} {:.1} -> {:.1} {:.1}, {}{}",
            c.pupil[0],
            c.pupil[1],
            c.mid[0],
            c.mid[1],
            c.frames,
            if c.left_out { " (left out: off the others' fit)" } else { "" }
        ));
    }
    if cells.len() > CELL_LINES {
        lines.push(format!("Pupil slip:   {side} and {} cells more", cells.len() - CELL_LINES));
    }
    lines
}

/// Where an eye's K came from: the fit's frames, the fit's pupil cells, or the usual K (both failed the check).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KFrom {
    Fit,
    Cells,
    Usual,
}

impl KFrom {
    /// Its name in status.json's pupil_slip.k_from and in the map's file.
    pub fn name(self) -> &'static str {
        match self {
            KFrom::Fit => "fit",
            KFrom::Cells => "cells",
            KFrom::Usual => "default",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [KFrom::Fit, KFrom::Cells, KFrom::Usual].into_iter().find(|from| from.name() == text.trim())
    }
}

/// One eye's calibration from a whole eye fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeCal {
    /// The pair's spacing (px).
    pub s0: V2,
    /// The mean pupil centre (px), the pair's midpoint there (px), and how the midpoint follows the pupil.
    pub pm: V2,
    pub r0: V2,
    pub k: M2,
    /// (I - K)^-1.
    inv: M2,
    /// The fit's frames it is from.
    pub frames: usize,
    /// Where K came from.
    pub from: KFrom,
    /// Where the midpoint sits off the straight line at the fit's pupil cells (none: a calibration from before them).
    pub offsets: CellOffsets,
}

/// What a calibration from a fit's frames made, for the journal: the calibration (or why none), the fit's own K and
/// the cells' (when they were tried), and the pupil cells (when the fit's K was not used, or there was none).
#[derive(Clone, Debug)]
pub struct CalOutcome {
    pub cal: Result<EyeCal, String>,
    pub fit_k: Option<M2>,
    /// None: not tried (the fit's K passed, or there was no K); Some(None): too few cells.
    pub cells_k: Option<Option<M2>>,
    pub cells: Vec<Cell>,
    /// No calibration because the glint pair was seen too little over the fit: in too few frames, or with the pupil
    /// moving too little or along one line where it was (not for K = I).
    pub short: bool,
    /// How the pair's spacing was taken (None: no pair in the fit's frames).
    pub spacing: Option<Spacing>,
}

impl EyeCal {
    pub fn new(s0: V2, pm: V2, r0: V2, k: M2, frames: usize, from: KFrom) -> Option<Self> {
        let inv = inverse([[1.0 - k[0][0], -k[0][1]], [-k[1][0], 1.0 - k[1][1]]])?;
        let all = s0.iter().chain(&pm).chain(&r0).chain(k.iter().flatten()).all(|v| v.is_finite());
        all.then_some(Self { s0, pm, r0, k, inv, frames, from, offsets: CellOffsets::default() })
    }

    /// From the fit's frames (those with a pupil), K by the first of these that passes the check (k_passes): the
    /// least squares over the frames, over the pupil cells (cells_k), else the usual K (K_USUAL). No calibration, and
    /// why, without enough frames with a pair, or with the pupil moving too little or along one line.
    pub fn calibrate_noting(frames: &[Frame]) -> CalOutcome {
        let spacing = spacing_of(frames);
        let none = |why: String, cells: Vec<Cell>| CalOutcome {
            cal: Err(why),
            fit_k: None,
            cells_k: None,
            cells,
            short: true,
            spacing,
        };
        let Some(Spacing { s0, .. }) = spacing else {
            return none("no glint pair in the fit's frames".to_owned(), Vec::new());
        };
        let pairs: Vec<(V2, V2)> = frames.iter().filter_map(|f| f.pair(Some(s0)).map(|(mid, _)| (f.pupil, mid))).collect();
        let n = pairs.len();
        if n < MIN_CAL_FRAMES {
            return none(format!("{n} of the fit's frames with the glint pair (needs {MIN_CAL_FRAMES})"), cells_of(&pairs));
        }
        let fit = Follow::of(&pairs.iter().map(|(p, m)| (*p, *m, 1.0)).collect::<Vec<_>>());
        let spread = [0, 1].map(|k| (fit.cov[k][k] / fit.total).sqrt());
        if spread.iter().any(|sd| *sd < MIN_CAL_SPREAD_PX) {
            let why = format!(
                "the pupil moved too little over the fit ({:.1} / {:.1} px; needs {MIN_CAL_SPREAD_PX})",
                spread[0], spread[1]
            );
            return none(why, cells_of(&pairs));
        }
        let Some(fit_k) = fit.k else {
            return none("the pupil moved along one line only".to_owned(), cells_of(&pairs));
        };
        // (an eye's pair follows its pupil about half way; far from that, the pair was another two LEDs' at some of
        // the fit's places: on the developer's eyes the pair is seen at 3 or 4 of its dots only, so one such place
        // moves the fit's K a lot)
        let (k, from, cells_k, cells) = if k_passes(fit_k) {
            (fit_k, KFrom::Fit, None, Vec::new())
        } else {
            let mut cells = cells_of(&pairs);
            let by_cells = cells_k(&mut cells);
            match by_cells {
                Some(k) if k_passes(k) || cells_k_is_own(k, fit_k, &cells) => (k, KFrom::Cells, Some(by_cells), cells),
                _ => (K_USUAL, KFrom::Usual, Some(by_cells), cells),
            }
        };
        let r0 = median2(&pairs.iter().map(|(p, m)| {
            let follow = times(k, [p[0] - fit.pm[0], p[1] - fit.pm[1]]);
            [m[0] - follow[0], m[1] - follow[1]]
        }).collect::<Vec<_>>());
        let cal = Self::new(s0, fit.pm, r0, k, n, from)
            .map(|cal| Self { offsets: CellOffsets::of(&pairs, fit.pm, r0, k, &cells), ..cal })
            .ok_or_else(|| "the midpoint follows the pupil all the way (K = I)".to_owned());
        CalOutcome { cal, fit_k: Some(fit_k), cells_k, cells, short: false, spacing }
    }

    /// A frame's raw slip (px), when it has the pair and its eye isn't closed: less the offset of the fit's pupil cell
    /// nearest it (CellOffsets).
    pub fn raw(&self, frame: &Frame) -> Option<V2> {
        if frame.closed {
            return None;
        }
        let (mid, _) = frame.pair(Some(self.s0))?;
        let follow = times(self.k, [frame.pupil[0] - self.pm[0], frame.pupil[1] - self.pm[1]]);
        // (the cell at the pupil as seen, slip included, not at p - c: where the glints sit on the cornea goes by the
        // eye against the camera and its LEDs; p - c replayed worse, 2026-12-15: re-seats 2.39 / 2.72° -> 3.01 / 5.41°)
        let off = self.offsets.at(frame.pupil);
        Some(times(self.inv, [mid[0] - self.r0[0] - follow[0] - off[0], mid[1] - self.r0[1] - follow[1] - off[1]]))
    }

    /// Its numbers for the file: s0, pm, r0, then K row by row.
    fn text(&self) -> String {
        let k = self.k;
        format!(
            "{} {} {} {} {} {} {} {} {} {} {}",
            self.s0[0], self.s0[1], self.pm[0], self.pm[1], self.r0[0], self.r0[1], k[0][0], k[0][1], k[1][0], k[1][1],
            self.frames
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let v: Vec<f64> = text.split_whitespace().map(|v| v.parse::<f64>().ok()).collect::<Option<_>>()?;
        if v.len() != 11 {
            return None;
        }
        // (where K came from is a line of its own in the file, `slip_cal_k_<eye>`; a file without it: the fit)
        Self::new([v[0], v[1]], [v[2], v[3]], [v[4], v[5]], [[v[6], v[7]], [v[8], v[9]]], v[10] as usize, KFrom::Fit)
    }
}

/// A frame kept for the estimate: its time, pupil, raw slip (with the calibration at the time) and whether it counts.
#[derive(Clone, Copy, Debug)]
struct Kept {
    frame: Frame,
    raw: Option<V2>,
}

/// The cell vote over `frames` (those that count): the eye's estimate, or None.
fn estimate(frames: &[(V2, V2)]) -> Option<V2> {
    if frames.len() < 2 * MIN_CELL {
        return None;
    }
    let mut cells: Vec<((i64, i64), Vec<V2>)> = Vec::new();
    for (p, raw) in frames {
        let key = ((p[0] / CELL_PX).floor() as i64, (p[1] / CELL_PX).floor() as i64);
        match cells.iter_mut().find(|(k, _)| *k == key) {
            Some((_, values)) => values.push(*raw),
            None => cells.push((key, vec![*raw])),
        }
    }
    let medians: Vec<V2> = cells.iter().filter(|(_, v)| v.len() >= MIN_CELL).map(|(_, v)| median2(v)).collect();
    if medians.len() < 2 {
        return None;
    }
    let centre = median2(&medians);
    let agree: Vec<V2> =
        medians.into_iter().filter(|m| (m[0] - centre[0]).hypot(m[1] - centre[1]) <= AGREE_PX).collect();
    (agree.len() >= 2).then(|| median2(&agree))
}

/// What the glint-pair correction did at a step, for the journal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The frame time it was taken at (s).
    pub t: f64,
    /// Each eye's correction before and after (px).
    pub from: [V2; 2],
    pub to: [V2; 2],
    /// Taken from the medians of the last LONG_S (not STEPS estimates in a row): per eye, how many estimates and how
    /// old its newest was (s).
    pub long: Option<[(usize, f64); 2]>,
}

/// A fit's or re-center's captures in progress: the frames collected, and when the last one was.
#[derive(Clone, Debug, Default)]
struct Set {
    frames: [Vec<Frame>; 2],
    // When it started (the first frame after start_set) and the last frame it collected (s)
    started: Option<f64>,
    last: Option<f64>,
    // Each eye's correction before the re-zero at its start (put back for an eye whose centre was not taken)
    before: [V2; 2],
}

/// How the estimates went since the last summary line (SUMMARY_S).
#[derive(Clone, Debug, Default)]
struct Summary {
    // The first tick's time and the last's (s), the ticks since
    from: Option<f64>,
    last: f64,
    ticks: u32,
    // Per eye: its estimate less its correction at each tick with one (px)
    off: [Vec<V2>; 2],
    // Ticks with both eyes' estimates past STEP_PX from their correction, the run of them now and the longest
    both: u32,
    run: u32,
    longest: u32,
}

impl Summary {
    /// One tick at `t` with each eye's estimate less its correction (None: no estimate). The summary line when
    /// SUMMARY_S has gone by since its first tick (and the next one starts).
    fn tick(&mut self, t: f64, off: [Option<V2>; 2]) -> Option<String> {
        let from = *self.from.get_or_insert(t);
        self.last = t;
        self.ticks += 1;
        let past = off.map(|d| d.is_some_and(|d| d[0].hypot(d[1]) > STEP_PX));
        for (eye, d) in off.iter().enumerate() {
            self.off[eye].extend(*d);
        }
        self.run = if past == [true; 2] { self.run + 1 } else { 0 };
        self.both += u32::from(past == [true; 2]);
        self.longest = self.longest.max(self.run);
        (t - from >= SUMMARY_S).then(|| std::mem::take(self).line(t - from))
    }

    /// The ticks stop for a while (a gap in the frames, a set of captures): the line for the ticks so far, if any, and
    /// the next one starts at the next tick (so no line spans the gap).
    fn flush(&mut self) -> Option<String> {
        let span = self.last - self.from?;
        Some(std::mem::take(self).line(span))
    }

    /// The journal's line for `span` s of ticks.
    fn line(&self, span: f64) -> String {
        let eye = |e: usize| {
            let off = &self.off[e];
            let side = ["L", "R"][e];
            if off.is_empty() {
                return format!("{side} no estimate");
            }
            let mut dist: Vec<f64> = off.iter().map(|d| d[0].hypot(d[1])).collect();
            dist.sort_by(f64::total_cmp);
            let mid = median2(off);
            let p90 = dist[((dist.len() - 1) as f64 * 0.9).round() as usize];
            format!(
                "{side} estimate at {} ticks, off its correction by median {:.1} px ({:+.1} {:+.1}), p90 {:.1}, \
                 max {:.1}, past {STEP_PX} px at {}",
                off.len(),
                median(dist.clone()),
                mid[0],
                mid[1],
                p90,
                dist[dist.len() - 1],
                dist.iter().filter(|d| **d > STEP_PX).count()
            )
        };
        // (a line said at a gap can be of a tick or two)
        let over = if span < 1.0 { "less than 1 s".to_owned() } else { format!("the last {span:.0} s") };
        format!(
            "Pupil slip over {over} ({} ticks): {}; {}; both eyes past {STEP_PX} px at {} ticks, \
             at most {} in a row (a quick step needs {STEPS}; a long one both eyes' medians of the last {LONG_S:.0} s \
             past it)",
            self.ticks,
            eye(0),
            eye(1),
            self.both,
            self.longest
        )
    }
}

/// Both eyes' glint-pair correction.
#[derive(Clone, Debug, Default)]
pub struct GlintPair {
    cal: [Option<EyeCal>; 2],
    /// The shift each eye's map was fitted with (px), and the correction since (px).
    base: [V2; 2],
    c: [V2; 2],
    // The correction a step eases from, and when the step was (frame time, s)
    eased_from: [V2; 2],
    stepped_at: Option<f64>,
    // The last WINDOW_S of each eye's frames, the last frame's time (ns) per eye, the latest frame time of either (s)
    recent: [VecDeque<Kept>; 2],
    last_ns: [u64; 2],
    now: Option<f64>,
    next_tick: Option<f64>,
    // Each eye's last estimates (at most STEPS; cleared by a tick without one), and its last estimate
    history: [VecDeque<V2>; 2],
    estimate: [Option<V2>; 2],
    // Each eye's estimates of the last LONG_S with their tick's time (not cleared by a tick without one)
    long: [VecDeque<(f64, V2)>; 2],
    set: Option<Set>,
    collecting: bool,
    // Per eye, after a centre capture that set the map's centre: the frame time (s) the next estimate's window has to
    // start at or after to be taken up into c (base taking the difference)
    take_up: [Option<f64>; 2],
    // Journal lines of what happened while taking frames (take_lines)
    lines: Vec<String>,
    // How the estimates went, and its lines for the journal (take_summaries)
    summary: Summary,
    summaries: Vec<String>,
    /// Steps taken since frameeyeosc started.
    pub steps: u32,
    /// Frames seen per eye and those with the pair (for the journal and status).
    pub frames: [u64; 2],
    pub paired: [u64; 2],
    // Per eye: its last whole fit made no calibration because the glint pair was seen too little (CalOutcome::short;
    // kept in the file until a whole fit calibrates it, for the panel's note to re-seat the headset)
    short: [bool; 2],
}

impl GlintPair {
    /// Each eye whose last whole fit made no calibration because the glint pair was seen too little (no correction
    /// until a whole fit calibrates it; re-seating the headset may help).
    pub fn short(&self) -> [bool; 2] {
        self.short
    }

    /// Whether both eyes have a calibration (only then are there steps).
    pub fn calibrated(&self) -> bool {
        self.cal.iter().all(Option::is_some)
    }

    /// Each eye's calibration.
    pub fn calibration(&self) -> [Option<EyeCal>; 2] {
        self.cal
    }

    /// Each eye's shift for the pupil centre the map takes (px): base + the correction, eased after a step.
    pub fn shift(&self, eye: usize) -> V2 {
        let share = match (self.stepped_at, self.now) {
            (Some(at), Some(now)) => ((now - at) / EASE_S).clamp(0.0, 1.0),
            _ => 1.0,
        };
        let (from, to) = (self.eased_from[eye], self.c[eye]);
        [0, 1].map(|k| self.base[eye][k] + from[k] + (to[k] - from[k]) * share)
    }

    /// Each eye's correction (px), without base.
    pub fn correction(&self) -> [V2; 2] {
        self.c
    }

    /// Each eye's last estimate (px), if it has one.
    pub fn estimates(&self) -> [Option<V2>; 2] {
        self.estimate
    }

    /// Take eyecam-rec's values of a sample: each eye's new frame with its glints, then the estimates and a step when
    /// due. Returns the step taken, if any.
    pub fn feed(&mut self, live: Option<&Live>) -> Option<Step> {
        let live = live?;
        let mut step = None;
        for eye in 0..2 {
            let Some(points) = live.points[eye].as_ref() else { continue };
            if points.time_ns == self.last_ns[eye] {
                continue;
            }
            self.last_ns[eye] = points.time_ns;
            if let Some(frame) = Frame::of(live, eye) {
                step = self.frame(eye, frame).or(step);
            }
        }
        step
    }

    /// One eye's new frame (in time order per eye). Returns a step taken, if any.
    pub fn frame(&mut self, eye: usize, frame: Frame) -> Option<Step> {
        self.frames[eye] += 1;
        let raw = self.cal[eye].as_ref().and_then(|cal| cal.raw(&frame));

        if self.cal[eye].map_or(frame.pair(None), |cal| frame.pair(Some(cal.s0))).is_some() {
            self.paired[eye] += 1;
        }
        if let Some(set) = self.set.as_mut() {
            set.started.get_or_insert(frame.t);
            if self.collecting && set.frames[eye].len() < MAX_SET_FRAMES {
                set.frames[eye].push(frame);
                set.last = Some(frame.t);
            }
        }
        let recent = &mut self.recent[eye];
        // (no frame of this eye for longer than the window, as with the headset off: its estimate is of a wear before)
        if recent.back().is_some_and(|last| frame.t - last.frame.t > WINDOW_S) {
            self.estimate[eye] = None;
            self.history[eye].clear();
            self.long[eye].clear();
        }
        recent.push_back(Kept { frame, raw });
        while recent.front().is_some_and(|kept| kept.frame.t < frame.t - WINDOW_S - TICK_S) {
            recent.pop_front();
        }
        let now = self.now.map_or(frame.t, |now| now.max(frame.t));
        self.now = Some(now);
        self.ticks(now)
    }

    /// The ticks due by `now`: each eye's estimate, and a step when both are ready.
    fn ticks(&mut self, now: f64) -> Option<Step> {
        // No step while a set's captures go on (or soon after), nor without both calibrations
        if let Some(set) = &self.set {
            let idle = set.last.or(set.started).is_some_and(|last| now - last > SET_IDLE_S);
            if !idle || self.collecting {
                return None;
            }
            // (the ticks start again from here, not caught up over the hold)
            self.set = None;
            self.next_tick = None;
            self.start_over();
        }
        if !self.calibrated() {
            self.next_tick = None;
            return None;
        }
        let next = *self.next_tick.get_or_insert(now + TICK_S);
        if now < next {
            return None;
        }
        // (after a gap, the ticks whose window would be empty are skipped)
        let mut tick = next;
        if now - tick > WINDOW_S {
            tick += ((now - tick - WINDOW_S) / TICK_S).ceil() * TICK_S;
            self.start_over();
        }
        let mut step = None;
        while tick <= now {
            step = self.tick(tick).or(step);
            tick += TICK_S;
        }
        self.next_tick = Some(tick);
        step
    }

    /// The ticks start over (a gap in the frames, a set of captures starting or ending): the estimates in a row and the
    /// long window go, and the summary of the ticks so far is said now (no line spans the gap).
    fn start_over(&mut self) {
        self.history = Default::default();
        self.long = Default::default();
        self.summaries.extend(self.summary.flush());
    }

    /// Whether an eye's last estimates are all further than `px` from its correction.
    fn all_past(&self, eye: usize, px: f64) -> bool {
        let c = self.c[eye];
        self.history[eye].iter().all(|r| (r[0] - c[0]).hypot(r[1] - c[1]) > px)
    }

    /// What a step needs besides both eyes ready, with an eye on the usual K: one eye's last estimates (either eye's)
    /// all further than CLEAR_PX, or CLEAR_PX_BOTH with both eyes on it. (Asking it of the eye on its own K only was
    /// replayed on 2026-12-14: the slip guide with the right eye forced to the usual K went 2.2° to 7.1° median.)
    fn clear(&self) -> bool {
        let usual = self.cal.iter().filter(|cal| cal.is_some_and(|cal| cal.from == KFrom::Usual)).count();
        let px = match usual {
            0 => return true,
            1 => CLEAR_PX,
            _ => CLEAR_PX_BOTH,
        };
        self.all_past(0, px) || self.all_past(1, px)
    }

    /// One tick at time `t`.
    fn tick(&mut self, t: f64) -> Option<Step> {
        for eye in 0..2 {
            let counted: Vec<(V2, V2)> = self.recent[eye]
                .iter()
                .filter(|kept| kept.frame.t >= t - WINDOW_S && kept.frame.t <= t && kept.frame.clear())
                .filter_map(|kept| kept.raw.map(|raw| (kept.frame.pupil, raw)))
                .collect();
            self.estimate[eye] = estimate(&counted);
            // After a centre capture: the first estimate all from after it is taken up (see the module's notes)
            if let (Some(r), Some(after)) = (self.estimate[eye], self.take_up[eye]) {
                if t - WINDOW_S >= after {
                    self.take_up_estimate(eye, r);
                }
            }
            match self.estimate[eye] {
                Some(r) => {
                    if self.history[eye].len() == STEPS {
                        self.history[eye].pop_front();
                    }
                    self.history[eye].push_back(r);
                    self.long[eye].push_back((t, r));
                }
                None => self.history[eye].clear(),
            }
            while self.long[eye].front().is_some_and(|(at, _)| *at <= t - LONG_S) {
                self.long[eye].pop_front();
            }
        }
        let off = [0, 1].map(|eye| self.estimate[eye].map(|r| [r[0] - self.c[eye][0], r[1] - self.c[eye][1]]));
        self.summaries.extend(self.summary.tick(t, off));
        let ready = [0, 1].map(|eye| {
            let h: Vec<V2> = self.history[eye].iter().copied().collect();
            let middle = median2(&h);
            h.len() == STEPS
                && self.all_past(eye, STEP_PX)
                && h.iter().all(|r| (r[0] - middle[0]).hypot(r[1] - middle[1]) <= AGREE_PX)
        });
        if ready == [true; 2] && self.clear() {
            let to = [0, 1].map(|eye| median2(&self.history[eye].iter().copied().collect::<Vec<_>>()));
            // (the long window's estimates are of before the slip: they start over too)
            self.long = Default::default();
            return Some(self.step_to(t, to, None));
        }
        let (to, seen) = self.long_medians(t)?;
        Some(self.step_to(t, to, Some(seen)))
    }

    /// Both eyes' medians of the last LONG_S at tick `t`, with each eye's count of estimates and its newest's age (s),
    /// when each eye has LONG_MIN estimates there, its newest at most LONG_FRESH_S old and within AGREE_PX of the
    /// median, at least half of them within
    /// AGREE_PX of its median (not a window half from before a slip, whose median would be half way), and both medians
    /// are further than STEP_PX from their correction (1 / 2 px more with one / both eyes on the usual K), else None.
    fn long_medians(&self, t: f64) -> Option<([V2; 2], [(usize, f64); 2])> {
        let usual = self.cal.iter().filter(|cal| cal.is_some_and(|cal| cal.from == KFrom::Usual)).count();
        let px = STEP_PX + usual as f64;
        let mut medians = [[0.0; 2]; 2];
        let mut seen = [(0, 0.0); 2];
        for eye in 0..2 {
            let long = &self.long[eye];
            let newest = long.back().map_or(f64::INFINITY, |(at, _)| t - at);
            if long.len() < LONG_MIN || newest > LONG_FRESH_S {
                return None;
            }
            let r: Vec<V2> = long.iter().map(|(_, r)| *r).collect();
            let m = median2(&r);
            let spread = median(r.iter().map(|r| (r[0] - m[0]).hypot(r[1] - m[1])).collect());
            // (the newest estimate where the median is: not a median of where the headset sat before a move whose
            // first estimate is the newest)
            let last = r[r.len() - 1];
            let c = self.c[eye];
            if spread > AGREE_PX
                || (last[0] - m[0]).hypot(last[1] - m[1]) > AGREE_PX
                || (m[0] - c[0]).hypot(m[1] - c[1]) <= px
            {
                return None;
            }
            medians[eye] = m;
            seen[eye] = (long.len(), newest);
        }
        Some((medians, seen))
    }

    /// A step at tick `t` to `to` (each eye's new correction), eased from where the correction stands now; `long`: the
    /// long window's counts and ages when it is the one stepping.
    fn step_to(&mut self, t: f64, to: [V2; 2], long: Option<[(usize, f64); 2]>) -> Step {
        let from = [0, 1].map(|eye| self.shift(eye));
        let before = self.c;
        // (eased from where the correction stands now, a step still easing included)
        self.eased_from = [0, 1].map(|eye| [from[eye][0] - self.base[eye][0], from[eye][1] - self.base[eye][1]]);
        self.c = to;
        self.stepped_at = Some(t);
        self.history = Default::default();
        // (after a long step the long window stays: its estimates are of the place it stepped to, their medians the
        // correction now, so it steps again only when they move on; replayed so, 2026-12-15)
        self.steps += 1;
        Step { t, from: before, to, long }
    }

    /// An eye's estimate `r`, the first all from after a centre capture, taken up: c = r with base taking the
    /// difference, so its shift (base + c, a step's easing included) stays as it is.
    fn take_up_estimate(&mut self, eye: usize, r: V2) {
        let c = self.c[eye];
        let d = [r[0] - c[0], r[1] - c[1]];
        self.base[eye] = [self.base[eye][0] - d[0], self.base[eye][1] - d[1]];
        self.eased_from[eye] = [self.eased_from[eye][0] + d[0], self.eased_from[eye][1] + d[1]];
        self.c[eye] = r;
        self.take_up[eye] = None;
        self.lines.push(format!(
            "Pupil slip: the {} eye's first estimate after the centre capture taken up without moving the gaze: \
             correction {:+.1} {:+.1} -> {:+.1} {:+.1} px, shift kept {:+.1} {:+.1} px",
            ["left", "right"][eye],
            c[0],
            c[1],
            r[0],
            r[1],
            self.base[eye][0] + r[0],
            self.base[eye][1] + r[1]
        ));
    }

    /// The journal lines of what taking frames did besides a step (an estimate taken up after a centre capture), once;
    /// with one, base and c changed (the file is to be saved).
    pub fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    /// The journal lines of how the estimates went (one per SUMMARY_S of ticks), once; nothing to save with them.
    pub fn take_summaries(&mut self) -> Vec<String> {
        std::mem::take(&mut self.summaries)
    }

    /// The set of captures ends without a whole fit's end (no capture for SET_IDLE_S, when no frames come to end it
    /// by their own time, as with the headset taken off): its frames are let go and the ticks start over.
    pub fn end_idle_set(&mut self) -> bool {
        if self.set.is_none() || self.collecting {
            return false;
        }
        self.set = None;
        self.next_tick = None;
        self.start_over();
        true
    }

    /// The correction stands where it is now (no easing).
    fn settle(&mut self) {
        self.eased_from = self.c;
        self.stepped_at = None;
    }

    /// A centre capture starts (a re-center, or a whole fit's first dot): each eye's correction re-zeroed to its
    /// current estimate where it has one, the estimates start over, and the frames of this and the next captures are
    /// collected for the calibration at the end of a whole fit (no step meanwhile). Returns the journal's line.
    pub fn start_set(&mut self) -> String {
        let before = self.c;
        let mut said = Vec::new();
        for eye in 0..2 {
            match self.estimate[eye] {
                Some(r) if self.cal[eye].is_some() => {
                    self.c[eye] = r;
                    said.push(format!(
                        "{} {:+.1} {:+.1} px (was {:+.1} {:+.1})",
                        ["L", "R"][eye],
                        r[0],
                        r[1],
                        before[eye][0],
                        before[eye][1]
                    ));
                }
                _ => said.push(format!("{} kept {:+.1} {:+.1} px", ["L", "R"][eye], before[eye][0], before[eye][1])),
            }
        }
        self.settle();
        self.start_over();
        self.set = Some(Set { before, ..Set::default() });
        format!("Pupil slip: centre capture, correction re-zeroed to the glint pair's estimate: {}", said.join(", "))
    }

    /// Whether a set of captures goes on (from start_set until the end of a whole fit, or SET_IDLE_S after its last
    /// frame collected).
    pub fn in_set(&self) -> bool {
        self.set.is_some()
    }

    /// Whether a capture of the set counts its samples now (its frames are collected only then).
    pub fn collecting(&mut self, on: bool) {
        self.collecting = on && self.set.is_some();
    }

    /// The centre capture is done: an eye whose map's centre was not set from it (`taken` false) has its correction
    /// put back as it was before start_set (its map's centre is still for that); an eye whose centre was set waits for
    /// its first estimate all from after now, to take it up (see the module's notes).
    pub fn centre_done(&mut self, taken: [bool; 2]) {
        self.collecting = false;
        if let Some(set) = &self.set {
            for eye in 0..2 {
                if taken[eye] {
                    // (no frame yet: any estimate is of frames after it)
                    self.take_up[eye] = Some(self.now.unwrap_or(f64::NEG_INFINITY));
                } else {
                    self.c[eye] = set.before[eye];
                    self.take_up[eye] = None;
                }
            }
            self.settle();
        }
    }

    /// The end of a whole fit: each eye whose map was fitted again (`fitted`) takes base + c as its base, c = 0, and its
    /// calibration from the frames collected (none when they don't make one: then no step until the next fit). The
    /// estimates start over with it. Returns the journal's lines.
    pub fn end_set(&mut self, fitted: [bool; 2]) -> Vec<String> {
        self.collecting = false;
        let Some(set) = self.set.take() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for eye in 0..2 {
            if !fitted[eye] {
                continue;
            }
            let side = ["left", "right"][eye];
            self.base[eye] = [self.base[eye][0] + self.c[eye][0], self.base[eye][1] + self.c[eye][1]];
            self.c[eye] = [0.0; 2];
            // (its new calibration is of the wear the map was fitted on: nothing left to take up)
            self.take_up[eye] = None;
            let with_pupil = &set.frames[eye];
            let outcome = EyeCal::calibrate_noting(with_pupil);
            self.short[eye] = outcome.short && outcome.cal.is_err();
            match outcome.cal {
                Ok(cal) => {
                    let k = cal.k;
                    // (with exactly CAL_CELLS cells, none could be left out)
                    let few = if outcome.cells.len() == CAL_CELLS {
                        format!(", only {CAL_CELLS} cells: no outlier test")
                    } else {
                        String::new()
                    };
                    let from = match cal.from {
                        KFrom::Fit => "from the fit".to_owned(),
                        KFrom::Cells if k_passes(k) => format!(
                            "from the fit's pupil cells{few}: the fit's own {} failed the check",
                            k_text(outcome.fit_k)
                        ),
                        KFrom::Cells => format!(
                            "from the fit's pupil cells{few}: the fit's own {} failed the check, the cells' is within \
                             {} to {} and {K_NEAR_FIT} of it with no cell off the others",
                            k_text(outcome.fit_k),
                            K_WIDE.0,
                            K_WIDE.1
                        ),
                        KFrom::Usual => format!(
                            "the usual one: the fit's own {} and its pupil cells' {} failed the check; a slip step \
                             also needs one eye's last estimates over {CLEAR_PX} px ({CLEAR_PX_BOTH} with both eyes on \
                             the usual one)",
                            k_text(outcome.fit_k),
                            match outcome.cells_k {
                                Some(Some(k)) => format!("{}{few}", k_text(Some(k))),
                                _ => format!("(too few cells: needs {CAL_CELLS})"),
                            }
                        ),
                    };
                    lines.push(format!(
                        "Pupil slip: the {side} eye's glint pair calibrated on {} of {} frames of the fit: spacing {:.1} \
                         {:.1} px ({}), follows the pupil by {:.2} {:.2} / {:.2} {:.2} ({from}); offsets at {} pupil \
                         cells (largest {:.1} px, {} kept at 0); shift kept {:+.1} {:+.1} px",
                        cal.frames,
                        with_pupil.len(),
                        cal.s0[0],
                        cal.s0[1],
                        outcome.spacing.map_or_else(String::new, |s| s.text()),
                        k[0][0],
                        k[0][1],
                        k[1][0],
                        k[1][1],
                        cal.offsets.len(),
                        cal.offsets.largest(),
                        cal.offsets.zeroed(),
                        self.base[eye][0],
                        self.base[eye][1]
                    ));
                    self.cal[eye] = Some(cal);
                }
                Err(why) => {
                    // (too few glint pairs: the panel says to re-seat the headset and fit again)
                    let few = if outcome.short { "; too few glint pairs seen" } else { "" };
                    let spacing = outcome
                        .spacing
                        .map_or_else(String::new, |s| format!("; spacing {:.1} {:.1} px, {}", s.s0[0], s.s0[1], s.text()));
                    lines.push(format!(
                        "Pupil slip: no glint-pair calibration for the {side} eye from this fit ({why}{few}{spacing}); \
                         no slip correction until the next whole fit"
                    ));
                    self.cal[eye] = None;
                }
            }
            lines.extend(cell_lines(side, &outcome.cells));
            // (its recent frames' raw slip again with the new calibration)
            let cal = self.cal[eye];
            for kept in &mut self.recent[eye] {
                kept.raw = cal.as_ref().and_then(|cal| cal.raw(&kept.frame));
            }
        }
        self.settle();
        self.start_over();
        self.estimate = [None; 2];
        self.next_tick = None;
        lines
    }

    /// The lines kept with the pupil map in its file: each eye's calibration (if any; else whether its last whole fit
    /// saw too few glint pairs, `short`) and its base and correction.
    pub fn file_text(&self) -> String {
        let mut text = String::new();
        for eye in 0..2 {
            let name = ["left", "right"][eye];
            if let Some(cal) = &self.cal[eye] {
                text += &format!("slip_cal_{name}={}\n", cal.text());
                text += &format!("slip_cal_k_{name}={}\n", cal.from.name());
                if !cal.offsets.is_empty() {
                    text += &format!("slip_cells_{name}={}\n", cal.offsets.text());
                }
            }
            if self.short[eye] {
                text += &format!("slip_short_{name}=1\n");
            }
            let (b, c) = (self.base[eye], self.c[eye]);
            text += &format!("slip_shift_{name}={} {} {} {}\n", b[0], b[1], c[0], c[1]);
        }
        text
    }

    /// The calibration, base and correction from the pupil map's file (`text`: its lines; those not there are none /
    /// 0, as in a file from before).
    pub fn from_file(text: &str) -> Self {
        let value = |key: &str| text.lines().find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='));
        let mut out = Self::default();
        for (eye, name) in ["left", "right"].iter().enumerate() {
            out.cal[eye] = value(&format!("slip_cal_{name}")).and_then(EyeCal::parse).map(|cal| EyeCal {
                from: value(&format!("slip_cal_k_{name}")).and_then(KFrom::parse).unwrap_or(KFrom::Fit),
                // (a file from before them, or one whose line can't be read: none, every offset 0, as before)
                offsets: value(&format!("slip_cells_{name}")).and_then(CellOffsets::parse).unwrap_or_default(),
                ..cal
            });
            out.short[eye] = out.cal[eye].is_none() && value(&format!("slip_short_{name}")) == Some("1");
            let shift: Option<Vec<f64>> =
                value(&format!("slip_shift_{name}")).and_then(|v| v.split_whitespace().map(|v| v.parse().ok()).collect());
            if let Some(v) = shift.filter(|v| v.len() == 4 && v.iter().all(|v: &f64| v.is_finite())) {
                out.base[eye] = [v[0], v[1]];
                out.c[eye] = [v[2], v[3]];
            }
        }
        out.settle();
        out
    }

    /// The journal's line for a step.
    pub fn step_line(step: &Step) -> String {
        let eye = |e: usize| {
            format!(
                "{} {:+.1} {:+.1} -> {:+.1} {:+.1}",
                ["L", "R"][e],
                step.from[e][0],
                step.from[e][1],
                step.to[e][0],
                step.to[e][1]
            )
        };
        let how = match step.long {
            Some([(nl, al), (nr, ar)]) => format!(
                "both eyes' glint pairs over the last {LONG_S:.0} s agree: L {nl} estimates, the newest {al:.1} s old, \
                 R {nr}, {ar:.1} s"
            ),
            None => "both eyes' glint pairs agree".to_owned(),
        };
        format!("Pupil slip: the headset moved ({how}): correction {}, {} px", eye(0), eye(1))
    }
}

/// The replay (`--replay` of a CSV with this header's first columns): each eye's frames with their glints, and which
/// were the whole fit's (`set` 1: collected for the calibration, made at the first frame after the last of them, as
/// at the eyes-shut step). `start`: a pupil map file's text to start from (its calibration, base and correction, as
/// frameeyeosc reads them), for a recording with no fit in it. Writes eye, t, shift_x, shift_y, est_x, est_y (the
/// eye's estimate then, empty without one) per frame to `out` and returns the report (the steps, and how the estimates
/// went once a minute).
pub fn replay(text: &str, out: Option<&std::path::Path>, start: Option<&str>) -> Result<String, String> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().ok_or("the file is empty")?.split(',').collect();
    let column = |name: &str| header.iter().position(|c| *c == name).ok_or_else(|| format!("column {name} is missing"));
    let cols: Vec<usize> = REPLAY_COLUMNS.iter().map(|c| column(c)).collect::<Result<_, _>>()?;
    let glint_cols: Vec<[usize; 3]> = (0..POINT_MAX)
        .map(|k| Ok([column(&format!("g{k}_x"))?, column(&format!("g{k}_y"))?, column(&format!("g{k}_area"))?]))
        .collect::<Result<_, String>>()?;
    let mut rows: Vec<(usize, Frame, bool)> = Vec::new();
    for (n, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').collect();
        let num = |i: usize| cells.get(i).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(f64::NAN);
        let eye = match cells.get(cols[0]).map(|v| v.trim()) {
            Some("L") => 0,
            Some("R") => 1,
            _ => return Err(format!("line {}: eye must be L or R", n + 2)),
        };
        let mut glints = [[f32::NAN; 3]; POINT_MAX];
        let mut count = 0;
        for (k, g) in glint_cols.iter().enumerate() {
            let v = g.map(|i| num(i) as f32);
            if v[0].is_finite() && v[1].is_finite() {
                glints[k] = v;
                count = k + 1;
            } else {
                break;
            }
        }
        let frame = Frame {
            t: num(cols[1]),
            pupil: [num(cols[3]), num(cols[4])],
            r_used: num(cols[5]),
            pupil_vis: num(cols[6]),
            closed: num(cols[7]) == 1.0,
            lid: num(cols[8]),
            squint: num(cols[9]),
            glints,
            count,
        };
        if num(cols[2]) == 1.0 && frame.t.is_finite() {
            rows.push((eye, frame, num(cols[10]) == 1.0));
        } else if frame.t.is_finite() {
            // (a frame without a pupil: only its time, so the replay's clock goes on)
            rows.push((eye, Frame { pupil: [f64::NAN; 2], count: 0, ..frame }, num(cols[10]) == 1.0));
        }
    }
    rows.sort_by(|a, b| a.1.t.total_cmp(&b.1.t));
    let set_end = rows.iter().filter(|(_, _, set)| *set).map(|(_, f, _)| f.t).fold(f64::NEG_INFINITY, f64::max);
    let mut pair = start.map_or_else(GlintPair::default, GlintPair::from_file);
    let mut report = String::new();
    if start.is_some() {
        let cal = pair.calibration();
        let said = |e: usize| match cal[e] {
            Some(cal) => format!("calibrated ({}, {} frames)", cal.from.name(), cal.frames),
            None => "no calibration".to_owned(),
        };
        report += &format!(
            "Pupil slip: started from the pupil map's file: L {}, R {}; correction L {:+.1} {:+.1}, R {:+.1} {:+.1} px\n",
            said(0),
            said(1),
            pair.c[0][0],
            pair.c[0][1],
            pair.c[1][0],
            pair.c[1][1]
        );
    }
    let mut written = String::from("eye,t,shift_x,shift_y,est_x,est_y\n");
    let mut started = false;
    let mut ended = false;
    for (eye, frame, set) in rows {
        if set && !started {
            started = true;
            report += &pair.start_set();
            report += "\n";
        }
        if started && !ended && frame.t > set_end {
            ended = true;
            for line in pair.end_set([true; 2]) {
                report += &line;
                report += "\n";
            }
        }
        pair.collecting(set);
        if frame.pupil.iter().all(|v| v.is_finite()) {
            if let Some(step) = pair.frame(eye, frame) {
                report += &format!("t {:.3}: {}\n", step.t, GlintPair::step_line(&step));
            }
            for line in pair.take_summaries() {
                report += &format!("t {:.3}: {line}\n", frame.t);
            }
            let s = pair.shift(eye);
            let est = pair.estimate[eye].map_or_else(|| ",".to_owned(), |r| format!("{:.4},{:.4}", r[0], r[1]));
            written += &format!("{},{:.9},{:.4},{:.4},{est}\n", ["L", "R"][eye], frame.t, s[0], s[1]);
        }
    }
    report += &format!(
        "steps: {}; frames with the pair: L {:.0}%, R {:.0}%\n",
        pair.steps,
        100.0 * pair.paired[0] as f64 / pair.frames[0].max(1) as f64,
        100.0 * pair.paired[1] as f64 / pair.frames[1].max(1) as f64
    );
    if let Some(out) = out {
        std::fs::write(out, written).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok(report)
}

/// The replay's columns before the glints' (g0_x, g0_y, g0_area .. g9_*): eye (L / R), t (s), ok (1: a pupil), px, py,
/// r_used, pupil_vis, closed, lid, squint, set.
pub const REPLAY_COLUMNS: [&str; 11] = ["eye", "t", "ok", "px", "py", "r_used", "pupil_vis", "closed", "lid", "squint", "set"];

/// Whether a CSV header is the replay's.
pub fn is_replay(header: &str) -> bool {
    header.split(',').take(REPLAY_COLUMNS.len()).eq(REPLAY_COLUMNS.iter().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: M2 = [[0.5, -0.05], [-0.04, 0.44]];
    const S0: V2 = [0.5, 13.0];
    const PM: V2 = [200.0, 180.0];
    const R0: V2 = [205.0, 175.0];

    /// A frame at `t` with the pupil at `p` and the headset slipped by `s` (px), its pair where the model puts it (and
    /// a stray glint outside the cornea), lids clear.
    fn frame(t: f64, p: V2, s: V2) -> Frame {
        // The pair follows the eye's turning by K and the slip fully; the pupil in the picture moves by the slip too
        let follow = times(K, [p[0] - PM[0], p[1] - PM[1]]);
        let mid = [R0[0] + follow[0] + s[0], R0[1] + follow[1] + s[1]];
        let p = [p[0] + s[0], p[1] + s[1]];
        let mut glints = [[f32::NAN; 3]; POINT_MAX];
        glints[0] = [(mid[0] - S0[0] / 2.0) as f32, (mid[1] - S0[1] / 2.0) as f32, 8.0];
        glints[1] = [(mid[0] + S0[0] / 2.0) as f32, (mid[1] + S0[1] / 2.0) as f32, 6.0];
        glints[2] = [(p[0] + 80.0) as f32, p[1] as f32, 20.0];
        Frame { t, pupil: p, r_used: 50.0, pupil_vis: 1.0, closed: false, lid: 0.75, squint: 0.0, glints, count: 3 }
    }

    /// Where the eyes look at frame k: around a ring of places 15-25 px apart, a place for 0.3 s each.
    fn look(k: usize) -> V2 {
        let places = [[0.0, 0.0], [20.0, 0.0], [0.0, 15.0], [-20.0, 0.0], [0.0, -15.0], [15.0, 12.0], [-15.0, -12.0]];
        let pl = places[(k / 27) % places.len()];
        [PM[0] + pl[0], PM[1] + pl[1]]
    }

    /// A calibrated pair (a fit of 20 s at 90 frames a second with no slip), at t = 20.
    fn calibrated() -> GlintPair {
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for k in 0..1800 {
            let t = k as f64 / 90.0;
            for eye in 0..2 {
                assert_eq!(pair.frame(eye, frame(t, look(k), [0.0; 2])), None);
            }
        }
        let lines = pair.end_set([true; 2]);
        assert!(lines.iter().all(|l| l.contains("calibrated")), "{lines:?}");
        pair
    }

    /// Frames from `t0` for `seconds`, each eye slipped by `slip(eye, t)`; the steps taken.
    fn run(pair: &mut GlintPair, t0: f64, seconds: f64, slip: impl Fn(usize, f64) -> V2) -> Vec<Step> {
        let mut steps = Vec::new();
        let n = (seconds * 90.0) as usize;
        for k in 0..n {
            let t = t0 + k as f64 / 90.0;
            for eye in 0..2 {
                steps.extend(pair.frame(eye, frame(t, look(k), slip(eye, t))));
            }
        }
        steps
    }

    #[test]
    fn the_calibration_finds_the_spacing_the_mean_pupil_and_how_the_pair_follows_it() {
        let pair = calibrated();
        let cal = pair.calibration()[0].unwrap();
        assert!((cal.s0[0] - S0[0]).abs() < 1e-3 && (cal.s0[1] - S0[1]).abs() < 1e-3, "{:?}", cal.s0);
        for i in 0..2 {
            for j in 0..2 {
                assert!((cal.k[i][j] - K[i][j]).abs() < 1e-3, "{:?}", cal.k);
            }
        }
        // (the raw slip of a frame without one is 0, wherever the pupil)
        let raw = cal.raw(&frame(30.0, [215.0, 170.0], [0.0; 2])).unwrap();
        assert!(raw[0].abs() < 1e-3 && raw[1].abs() < 1e-3, "{raw:?}");
        let raw = cal.raw(&frame(30.0, [190.0, 190.0], [4.0, -3.0])).unwrap();
        assert!((raw[0] - 4.0).abs() < 1e-3 && (raw[1] + 3.0).abs() < 1e-3, "{raw:?}");
    }

    /// A fit's frames (90 a second, look()'s places for 0.3 s each, 20 s) with the pair moved by `jump(place)` (another
    /// two LEDs' glints there) and seen only at the places `seen` keeps.
    fn fit_frames(jump: impl Fn(usize) -> V2, seen: impl Fn(usize) -> bool) -> Vec<Frame> {
        (0..1800)
            .map(|k| {
                let place = (k / 27) % 7;
                let mut f = frame(k as f64 / 90.0, look(k), [0.0; 2]);
                let d = jump(place);
                for g in &mut f.glints[..2] {
                    g[0] += d[0] as f32;
                    g[1] += d[1] as f32;
                }
                if !seen(place) {
                    f.count = 0;
                }
                f
            })
            .collect()
    }

    fn near(a: M2, b: M2, tol: f64) -> bool {
        (0..2).all(|i| (0..2).all(|j| (a[i][j] - b[i][j]).abs() < tol))
    }

    #[test]
    fn k_comes_from_the_fit_when_it_passes_the_check() {
        let outcome = EyeCal::calibrate_noting(&fit_frames(|_| [0.0; 2], |_| true));
        let cal = outcome.cal.clone().unwrap();
        assert_eq!(cal.from, KFrom::Fit);
        assert!(near(cal.k, K, 1e-3) && outcome.cells_k.is_none() && outcome.cells.is_empty(), "{outcome:?}");
        // The check: about half way each way, little across
        assert!(k_passes(K) && k_passes(K_USUAL));
        assert!(!k_passes([[0.12, 0.0], [0.0, 1.3]]) && !k_passes([[0.5, 0.2], [0.0, 0.45]]));
        assert!(!k_passes([[0.25, 0.0], [0.0, 0.45]]) && !k_passes([[0.5, 0.0], [-0.16, 0.45]]));
        assert!(!k_passes([[f64::NAN, 0.0], [0.0, 0.45]]));
    }

    #[test]
    fn k_comes_from_the_pupil_cells_without_the_place_where_the_pair_is_another() {
        // At look()'s place 5 (15, 12) the pair is two other LEDs' glints, 20 px right and 25 px lower: the fit's own K
        // fails the check, the cells' with that one left out is the eye's
        let frames = fit_frames(|place| if place == 5 { [20.0, 25.0] } else { [0.0; 2] }, |_| true);
        let outcome = EyeCal::calibrate_noting(&frames);
        assert!(!k_passes(outcome.fit_k.unwrap()), "{:?}", outcome.fit_k);
        let cal = outcome.cal.unwrap();
        assert_eq!(cal.from, KFrom::Cells);
        assert!(near(cal.k, K, 0.02), "{:?}", cal.k);
        let out: Vec<&Cell> = outcome.cells.iter().filter(|c| c.left_out).collect();
        assert_eq!(out.len(), 1, "{:?}", outcome.cells);
        assert!((out[0].pupil[0] - (PM[0] + 15.0)).abs() < 1.0 && (out[0].pupil[1] - (PM[1] + 12.0)).abs() < 1.0);
        assert_eq!(outcome.cells.len(), 7);
        // ...so a frame elsewhere without a slip reads none
        let raw = cal.raw(&frame(30.0, look(0), [0.0; 2])).unwrap();
        assert!(raw[0].abs() < 0.5 && raw[1].abs() < 0.5, "{raw:?}");
    }

    #[test]
    fn k_is_the_usual_one_when_the_cells_fail_too() {
        // The pair seen at three places only, one of them another two LEDs': three cells, none can be left out
        let seen = |place: usize| [1, 2, 5].contains(&place);
        let frames = fit_frames(|place| if place == 5 { [20.0, 25.0] } else { [0.0; 2] }, seen);
        let outcome = EyeCal::calibrate_noting(&frames);
        let cal = outcome.cal.unwrap();
        assert_eq!(cal.from, KFrom::Usual);
        assert_eq!(cal.k, K_USUAL);
        assert!(matches!(outcome.cells_k, Some(Some(k)) if !k_passes(k)), "{:?}", outcome.cells_k);
        assert_eq!(outcome.cells.len(), 3);
        // Fewer than CAL_CELLS cells make no K
        let cell = |p: V2, frames: usize| Cell { pupil: p, mid: [p[0] / 2.0, p[1] / 2.0], frames, left_out: false };
        assert_eq!(cells_k(&mut [cell([200.0, 180.0], 50), cell([220.0, 180.0], 50)]), None);
        let mut three = [cell([200.0, 180.0], 50), cell([220.0, 180.0], 50), cell([200.0, 195.0], 50)];
        assert!(near(cells_k(&mut three).unwrap(), [[0.5, 0.0], [0.0, 0.5]], 1e-9));
    }

    #[test]
    fn a_cells_k_a_little_off_the_check_is_kept_when_it_is_the_eyes_own() {
        // The pair following the pupil by 0.25 across (the check wants 0.3) at every place: the fit's own K fails the
        // check, the cells' (none left out) is within the wide range and about the fit's: kept
        let wide: M2 = [[0.25, -0.05], [-0.04, 0.44]];
        let stretch = |place: usize| {
            let p = look(place * 27);
            let d = [p[0] - PM[0], p[1] - PM[1]];
            let (a, b) = (times(wide, d), times(K, d));
            [a[0] - b[0], a[1] - b[1]]
        };
        let outcome = EyeCal::calibrate_noting(&fit_frames(stretch, |_| true));
        assert!(!k_passes(outcome.fit_k.unwrap()), "{:?}", outcome.fit_k);
        let cal = outcome.cal.clone().unwrap();
        assert_eq!(cal.from, KFrom::Cells);
        assert!(near(cal.k, wide, 0.02) && outcome.cells.iter().all(|c| !c.left_out), "{outcome:?}");
        // ...not with only CAL_CELLS cells (none could be left out), a cell left out, outside the wide range, or further
        // than K_NEAR_FIT from the fit's
        let cell = |left_out: bool| Cell { pupil: PM, mid: R0, frames: 50, left_out };
        assert!(cells_k_is_own(wide, wide, &[cell(false); 4]));
        assert!(!cells_k_is_own(wide, wide, &[cell(false); 3]));
        assert!(!cells_k_is_own(wide, wide, &[cell(false), cell(true), cell(false), cell(false), cell(false)]));
        assert!(!cells_k_is_own([[0.15, 0.0], [0.0, 0.44]], [[0.15, 0.0], [0.0, 0.44]], &[cell(false); 4]));
        assert!(!cells_k_is_own([[0.5, 0.0], [0.0, 0.85]], [[0.5, 0.0], [0.0, 0.85]], &[cell(false); 4]));
        assert!(!cells_k_is_own(wide, [[0.36, -0.05], [-0.04, 0.44]], &[cell(false); 4]));
        assert!(cells_k_is_own(wide, [[0.34, -0.05], [-0.04, 0.44]], &[cell(false); 4]));
    }

    #[test]
    fn three_cells_say_there_was_no_outlier_test() {
        // The pair seen at three places only, one of them another two LEDs' (the usual K, as in the test above)
        let jump = |place: usize| if place == 5 { [20.0, 25.0] } else { [0.0; 2] };
        let seen = |place: usize| [1, 2, 5].contains(&place);
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for (l, r) in fit_frames(jump, seen).into_iter().zip(fit_frames(|_| [0.0; 2], |_| true)) {
            pair.frame(0, l);
            pair.frame(1, r);
        }
        let lines = pair.end_set([true; 2]);
        assert!(lines[0].contains("the usual one") && lines[0].contains("only 3 cells: no outlier test"), "{lines:?}");
        assert!(lines[0].contains(&format!("one eye's last estimates over {CLEAR_PX} px")), "{lines:?}");
        assert!(lines.iter().filter(|l| l.contains("no outlier test")).count() == 1, "{lines:?}");
    }

    #[test]
    fn with_an_eye_on_the_usual_k_one_eye_has_to_be_clearly_off() {
        // Each eye slipped by its own amount from t = 52 (px across): the steps with `usual` eyes on the usual K
        let steps = |usual: &[usize], left: f64, right: f64| {
            let mut pair = calibrated();
            for &eye in usual {
                pair.cal[eye].as_mut().unwrap().from = KFrom::Usual;
            }
            run(&mut pair, 50.0, 30.0, |eye, t| if t >= 52.0 { [[left, right][eye], 0.0] } else { [0.0; 2] })
        };
        // Both eyes just over STEP_PX: a step with their own K, none with one on the usual K
        assert_eq!(steps(&[], 6.5, 6.5).len(), 1);
        assert!(steps(&[0], 6.5, 6.5).is_empty());
        assert!(steps(&[1], 6.5, 6.5).is_empty());
        // One eye over CLEAR_PX, the other just over STEP_PX: a step, either eye on the usual K, at the same tick
        let own = steps(&[], 7.5, 6.5);
        for usual in [[0], [1]] {
            let with = steps(&usual, 7.5, 6.5);
            assert!(with.len() == 1 && (with[0].t - own[0].t).abs() < 1e-9, "{own:?} {with:?}");
            assert!((with[0].to[0][0] - 7.5).abs() < 0.5 && (with[0].to[1][0] - 6.5).abs() < 0.5, "{with:?}");
        }
        assert_eq!(steps(&[1], 6.5, 7.5).len(), 1);
        // Both eyes on it: one eye over CLEAR_PX_BOTH
        assert!(steps(&[0, 1], 7.5, 7.5).is_empty());
        assert_eq!(steps(&[0, 1], 6.5, 8.5).len(), 1);
        // (one eye alone moving is no step, as ever)
        assert!(steps(&[0], 12.0, 0.0).is_empty());
    }

    #[test]
    fn the_fit_says_where_k_came_from_lists_the_cells_and_keeps_it_in_the_file_and_status() {
        let jump = |place: usize| if place == 5 { [20.0, 25.0] } else { [0.0; 2] };
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        let (left, right) = (fit_frames(jump, |_| true), fit_frames(|_| [0.0; 2], |_| true));
        for (l, r) in left.into_iter().zip(right) {
            pair.frame(0, l);
            pair.frame(1, r);
        }
        let lines = pair.end_set([true; 2]);
        // The left eye: its K from the cells and why, then its cells (one left out); the right eye's line as before
        assert!(lines[0].contains("the left eye's glint pair calibrated") && lines[0].contains("from the fit's pupil cells"));
        assert!(lines[0].contains("the fit's own K") && lines[0].contains("failed the check"), "{lines:?}");
        assert!(lines[1].contains("the left eye's pupil cells of the fit"), "{lines:?}");
        assert_eq!(lines.iter().filter(|l| l.starts_with("Pupil slip:   left ")).count(), 7, "{lines:?}");
        assert_eq!(lines.iter().filter(|l| l.contains("(left out")).count(), 1, "{lines:?}");
        let right: Vec<&String> = lines.iter().filter(|l| l.contains("right")).collect();
        assert!(right.len() == 1 && right[0].contains("(from the fit)"), "{lines:?}");
        let status = crate::status::PupilSlipStatus::of(&pair);
        assert_eq!(status.k_from, ["cells", "fit"]);
        // Kept with the map
        let text = pair.file_text();
        assert!(text.contains("slip_cal_k_left=cells\n") && text.contains("slip_cal_k_right=fit\n"), "{text}");
        let back = GlintPair::from_file(&text);
        assert_eq!(back.calibration(), pair.calibration());
        // A file from before has no such line: the fit's
        let before: String = text.lines().filter(|l| !l.starts_with("slip_cal_k_")).map(|l| format!("{l}\n")).collect();
        assert_eq!(GlintPair::from_file(&before).calibration()[0].map(|cal| cal.from), Some(KFrom::Fit));
        assert_eq!(crate::status::PupilSlipStatus::of(&GlintPair::default()).k_from, ["none", "none"]);
    }

    #[test]
    fn a_refused_calibration_lists_the_cells_it_had() {
        // The pupil hardly moving over the fit (one place): refused as before, with its one cell listed
        let frames: Vec<Frame> = (0..900).map(|k| frame(k as f64 / 90.0, PM, [0.0; 2])).collect();
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for f in frames {
            pair.frame(0, f);
            pair.frame(1, f);
        }
        let lines = pair.end_set([true; 2]);
        assert!(lines[0].contains("no glint-pair calibration for the left eye") && lines[0].contains("moved too little"));
        assert!(lines[1].contains("the left eye's pupil cells") && lines[2].contains("900"), "{lines:?}");
        assert!(!pair.calibrated());
    }

    #[test]
    fn a_slip_of_both_eyes_steps_the_correction_once_and_none_without_one() {
        let mut pair = calibrated();
        assert!(run(&mut pair, 20.0, 30.0, |_, _| [0.0; 2]).is_empty(), "no slip, no step");
        assert_eq!(pair.shift(0), [0.0; 2]);
        let steps = run(&mut pair, 50.0, 30.0, |_, _| [8.0, -3.0]);
        assert_eq!(steps.len(), 1, "{steps:?}");
        let step = steps[0];
        assert!(step.t > 51.0 && step.t < 60.0, "{step:?}");
        for eye in 0..2 {
            assert!((step.to[eye][0] - 8.0).abs() < 0.5 && (step.to[eye][1] + 3.0).abs() < 0.5, "{step:?}");
        }
        // Eased in, then the correction itself
        let s = pair.shift(0);
        assert!((s[0] - 8.0).abs() < 0.5 && (s[1] + 3.0).abs() < 0.5, "{s:?}");
        assert!(GlintPair::step_line(&step).contains("the headset moved"));
    }

    #[test]
    fn a_line_once_a_minute_says_how_far_the_estimates_sat_from_the_correction() {
        // A slip of 4 px on both eyes: under STEP_PX, no step, and nothing said before a minute of ticks
        let mut pair = calibrated();
        assert!(run(&mut pair, 20.0, 59.0, |_, _| [0.0, 4.0]).is_empty());
        assert!(pair.take_summaries().is_empty());
        assert!(run(&mut pair, 79.0, 3.0, |_, _| [0.0, 4.0]).is_empty());
        let lines = pair.take_summaries();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert!(line.starts_with("Pupil slip over the last 60 s (121 ticks): L estimate at "), "{line}");
        assert!(line.contains("off its correction by median 4.0 px"), "{line}");
        assert!(line.contains("past 6 px at 0; R estimate at "), "{line}");
        assert!(
            line.ends_with(
                "both eyes past 6 px at 0 ticks, at most 0 in a row (a quick step needs 3; a long one both eyes' \
                 medians of the last 30 s past it)"
            ),
            "{line}"
        );
        assert!(pair.take_summaries().is_empty());
        // A slip of 10 px: the ticks with both eyes past it before the step are counted
        let mut pair = calibrated();
        assert_eq!(run(&mut pair, 20.0, 62.0, |_, _| [10.0, 0.0]).len(), 1);
        let lines = pair.take_summaries();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert!(!line.contains("both eyes past 6 px at 0 ticks") && !line.contains("at most 0 in a row"), "{line}");
        assert!(pair.estimates().iter().all(Option::is_some));
    }

    #[test]
    fn one_eye_alone_or_a_small_slip_takes_no_step() {
        let mut pair = calibrated();
        assert!(run(&mut pair, 20.0, 30.0, |eye, _| if eye == 0 { [10.0, 0.0] } else { [0.0; 2] }).is_empty());
        assert!(run(&mut pair, 50.0, 30.0, |_, _| [4.0, 3.0]).is_empty(), "5 px is under STEP_PX");
    }

    /// Frames from `t0` for `seconds` as `run`, but each eye's lids clear for 4 s of every 24 s only, the left eye's at
    /// 0-4 s and the right's at 12-16 s: the two eyes' estimates never on the same tick.
    fn run_apart(pair: &mut GlintPair, t0: f64, seconds: f64, slip: impl Fn(usize, f64) -> V2) -> Vec<Step> {
        let mut steps = Vec::new();
        for k in 0..(seconds * 90.0) as usize {
            let t = t0 + k as f64 / 90.0;
            for eye in 0..2 {
                let phase = (t - t0 - 12.0 * eye as f64).rem_euclid(24.0);
                let f = Frame { closed: phase >= 4.0, ..frame(t, look(k), slip(eye, t)) };
                steps.extend(pair.frame(eye, f));
            }
        }
        steps
    }

    #[test]
    fn a_slip_seen_by_the_eyes_at_different_times_steps_each_eye_to_its_own_median() {
        // A re-seat that turned the headset: each eye's own slip, both over STEP_PX
        let slip = |eye: usize, _| if eye == 0 { [8.0, -10.0] } else { [-2.0, -12.0] };
        let mut pair = calibrated();
        let steps = run_apart(&mut pair, 20.0, 90.0, slip);
        assert!(pair.estimates() != [None, None]);
        assert_eq!(steps.len(), 1, "{steps:?}");
        let step = steps[0];
        let seen = step.long.expect("a long step");
        assert!(step.t < 20.0 + 60.0, "{step:?}");
        // (each eye's count and newest age as the journal says them)
        assert!(seen.iter().all(|(n, age)| *n >= LONG_MIN && *age <= LONG_FRESH_S), "{seen:?}");
        for (eye, want) in [[8.0, -10.0], [-2.0, -12.0]].iter().enumerate() {
            assert!((step.to[eye][0] - want[0]).abs() < 0.5 && (step.to[eye][1] - want[1]).abs() < 0.5, "{step:?}");
        }
        let line = GlintPair::step_line(&step);
        assert!(line.contains(&format!("over the last 30 s agree: L {} estimates, the newest", seen[0].0)), "{line}");
        // The same with the eyes' estimates on the same ticks: the quick step, before the long one could be
        let mut pair = calibrated();
        let steps = run(&mut pair, 20.0, 30.0, slip);
        assert!(steps.len() == 1 && steps[0].long.is_none() && steps[0].t < 30.0, "{steps:?}");
    }

    #[test]
    fn a_long_step_needs_both_eyes_medians_past_step_px() {
        // The right eye's median 3.6 px from its correction: no step, however long
        let mut pair = calibrated();
        let steps = run_apart(&mut pair, 20.0, 120.0, |eye, _| if eye == 0 { [8.0, -10.0] } else { [2.0, 3.0] });
        assert!(steps.is_empty(), "{steps:?}");
        // Neither eye slipped
        let mut pair = calibrated();
        assert!(run_apart(&mut pair, 20.0, 120.0, |_, _| [0.0; 2]).is_empty());
    }

    /// A calibrated pair at t = 100 with each eye's long window holding `n` estimates, one per tick up to `t_end`
    /// (`at(eye, k)`: the k-th's value).
    fn with_long(n: usize, t_end: [f64; 2], at: impl Fn(usize, usize) -> V2) -> GlintPair {
        let mut pair = calibrated();
        for eye in 0..2 {
            pair.long[eye] = (0..n).map(|k| (t_end[eye] - (n - 1 - k) as f64 * TICK_S, at(eye, k))).collect();
        }
        pair
    }

    #[test]
    fn a_long_window_half_from_before_a_slip_takes_no_step_till_most_is_after() {
        // 15 estimates of no slip, 15 of 12 px: no step (the median would be half way)...
        let half = with_long(30, [100.0; 2], |_, k| if k < 15 { [0.0; 2] } else { [0.0, 12.0] });
        assert_eq!(half.long_medians(100.0), None);
        // ...one more after it: the step, to the slip itself
        let most = with_long(31, [100.0; 2], |_, k| if k < 15 { [0.0; 2] } else { [0.0, 12.0] });
        let (to, seen) = most.long_medians(100.0).expect("a step");
        assert!(to.iter().all(|m| m[0].abs() < 1e-9 && (m[1] - 12.0).abs() < 1e-9), "{to:?}");
        assert_eq!(seen, [(31, 0.0); 2]);
    }

    #[test]
    fn a_long_step_needs_each_eyes_newest_estimate_recent_and_enough_of_them() {
        let slipped = |_: usize, _: usize| [0.0, 10.0];
        assert!(with_long(LONG_MIN, [100.0; 2], slipped).long_medians(100.0).is_some());
        assert!(with_long(LONG_MIN - 1, [100.0; 2], slipped).long_medians(100.0).is_none());
        // The left eye's estimates all from before LONG_FRESH_S: its median may be of another place of the headset
        assert!(with_long(LONG_MIN, [100.0 - LONG_FRESH_S - 0.5, 100.0], slipped).long_medians(100.0).is_none());
        assert!(with_long(LONG_MIN, [100.0 - LONG_FRESH_S + 0.5, 100.0], slipped).long_medians(100.0).is_some());
    }

    #[test]
    fn a_long_step_needs_each_eyes_newest_estimate_at_its_median() {
        // LONG_MIN estimates of 20-27 s ago where the headset sat then (10 px), and one now from where it sits now
        // (-10 px): count, freshness and spread all pass, but the median is of the place before
        let mut pair = calibrated();
        for eye in 0..2 {
            pair.long[eye] = (0..LONG_MIN).map(|k| (73.0 + k as f64 * TICK_S, [0.0, 10.0])).collect();
            pair.long[eye].push_back((100.0, [0.0, -10.0]));
        }
        assert_eq!(pair.long_medians(100.0), None);
        // The newest where the others are: the step
        for eye in 0..2 {
            pair.long[eye].back_mut().unwrap().1 = [0.0, 10.0];
        }
        assert!(pair.long_medians(100.0).is_some());
    }

    #[test]
    fn the_minute_line_of_a_tick_or_two_says_less_than_1_s() {
        let mut summary = Summary::default();
        assert_eq!(summary.tick(10.0, [None; 2]), None);
        let line = summary.flush().unwrap();
        assert!(line.starts_with("Pupil slip over less than 1 s (1 ticks): L no estimate"), "{line}");
        assert_eq!(summary.flush(), None);
    }

    #[test]
    fn with_eyes_on_the_usual_k_a_long_step_needs_1_or_2_px_more() {
        let off = |px: f64| move |_: usize, _: usize| [0.0, px];
        let usual = |pair: &mut GlintPair, eyes: usize| {
            for eye in 0..eyes {
                pair.cal[eye] = pair.cal[eye].map(|cal| EyeCal { from: KFrom::Usual, ..cal });
            }
        };
        for (eyes, need) in [(0, STEP_PX), (1, STEP_PX + 1.0), (2, STEP_PX + 2.0)] {
            let mut under = with_long(LONG_MIN, [100.0; 2], off(need - 0.2));
            usual(&mut under, eyes);
            assert!(under.long_medians(100.0).is_none(), "{eyes} eyes on the usual K, {need} px");
            let mut over = with_long(LONG_MIN, [100.0; 2], off(need + 0.2));
            usual(&mut over, eyes);
            assert!(over.long_medians(100.0).is_some(), "{eyes} eyes on the usual K, {need} px");
        }
    }

    #[test]
    fn the_long_window_starts_over_at_gaps_sets_and_quick_steps() {
        // (the estimates put in by hand are all at 20 s or before; any later are the ticks' own)
        let full = || with_long(LONG_MIN, [20.0; 2], |_, _| [0.0; 2]);
        let old = |long: &VecDeque<(f64, V2)>| long.iter().any(|(t, _)| *t <= 20.0);
        // One eye's frames gone for longer than WINDOW_S (the other's coming on): that eye's window goes
        let mut pair = full();
        pair.frame(0, frame(20.0, look(0), [0.0; 2]));
        for k in 0..(10 * 90) {
            pair.frame(1, frame(20.0 + k as f64 / 90.0, look(k), [0.0; 2]));
        }
        pair.frame(0, frame(20.0 + WINDOW_S + 1.5, look(0), [0.0; 2]));
        assert!(!old(&pair.long[0]) && old(&pair.long[1]), "{:?}", pair.long);
        // The ticks jumping over a gap of both eyes
        let mut pair = full();
        pair.next_tick = Some(20.5);
        pair.ticks(20.5 + WINDOW_S + 5.0);
        assert!(!pair.long.iter().any(old), "{:?}", pair.long);
        // A set starting, ending, or ending idle
        let mut pair = full();
        pair.start_set();
        assert!(pair.long.iter().all(VecDeque::is_empty));
        let mut pair = full();
        pair.set = Some(Set::default());
        pair.end_set([false; 2]);
        assert!(pair.long.iter().all(VecDeque::is_empty));
        let mut pair = full();
        pair.set = Some(Set::default());
        assert!(pair.end_idle_set());
        assert!(pair.long.iter().all(VecDeque::is_empty));
        // A quick step: its estimates were of before the slip
        let mut pair = calibrated();
        let mut stepped = false;
        for k in 0..(30 * 90) {
            let t = 20.0 + k as f64 / 90.0;
            for eye in 0..2 {
                if pair.frame(eye, frame(t, look(k), [8.0, -3.0])).is_some() {
                    assert!(pair.long.iter().all(VecDeque::is_empty));
                    stepped = true;
                }
            }
            if stepped {
                break;
            }
        }
        assert!(stepped);
    }

    #[test]
    fn the_minute_line_says_what_came_before_a_gap_and_spans_no_gap() {
        let mut pair = calibrated();
        assert!(run(&mut pair, 20.0, 30.0, |_, _| [0.0; 2]).is_empty());
        assert!(pair.take_summaries().is_empty());
        // The headset off for 100 s: the 30 s before it said when the ticks start over, then a line of its own
        assert!(run(&mut pair, 150.0, 62.0, |_, _| [0.0; 2]).is_empty());
        let lines = pair.take_summaries();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("Pupil slip over the last 29 s (59 ticks)"), "{}", lines[0]);
        assert!(lines[1].starts_with("Pupil slip over the last 60 s (121 ticks)"), "{}", lines[1]);
    }

    #[test]
    fn squinted_frames_do_not_count() {
        let mut pair = calibrated();
        // Both eyes squinting with the "slip" a squint reads as: no frame counts, no step
        let mut steps = Vec::new();
        for k in 0..2700 {
            let t = 20.0 + k as f64 / 90.0;
            for eye in 0..2 {
                let f = Frame { squint: 0.5, ..frame(t, look(k), [0.0, 7.0]) };
                steps.extend(pair.frame(eye, f));
            }
        }
        assert!(steps.is_empty() && pair.estimates() == [None, None], "{steps:?}");
    }

    #[test]
    fn a_centre_capture_re_zeroes_to_the_estimate_and_holds_steps_while_its_set_goes_on() {
        let mut pair = calibrated();
        // A slip of 4 px (no step), then a re-center: the correction is the estimate now
        run(&mut pair, 20.0, 12.0, |_, _| [4.0, 0.0]);
        assert_eq!(pair.correction(), [[0.0; 2]; 2]);
        let line = pair.start_set();
        assert!(line.contains("re-zeroed"), "{line}");
        let c = pair.correction();
        assert!((c[0][0] - 4.0).abs() < 0.5 && (c[1][0] - 4.0).abs() < 0.5, "{c:?}");
        // An eye whose centre was not taken has it put back
        pair.centre_done([true, false]);
        assert!((pair.correction()[0][0] - 4.0).abs() < 0.5 && pair.correction()[1] == [0.0; 2]);
        // No step while the set's captures go on, even with a slip
        pair.collecting(true);
        assert!(run(&mut pair, 32.0, 20.0, |_, _| [14.0, 0.0]).is_empty());
        pair.collecting(false);
        // ...and none for SET_IDLE_S after: then the left eye, whose centre was taken, takes its first estimate up
        // without a step (the right eye's alone moving is no step)
        assert!(run(&mut pair, 52.0, 30.0, |_, _| [14.0, 0.0]).is_empty());
        let lines = pair.take_lines();
        assert!(lines.len() == 1 && lines[0].contains("the left eye's first estimate"), "{lines:?}");
        assert!((pair.correction()[0][0] - 14.0).abs() < 0.5 && pair.correction()[1] == [0.0; 2]);
        // ...and then it steps again
        let steps = run(&mut pair, 82.0, 30.0, |_, _| [22.0, 0.0]);
        assert_eq!(steps.len(), 1, "{steps:?}");
        assert!(steps[0].t > 82.0, "{steps:?}");
    }

    #[test]
    fn a_re_center_soon_after_a_re_seat_takes_its_slip_up_once_without_a_step_later() {
        // Re-seated with a 9 px slip (over STEP_PX), then re-centred: (off) after 20 s off, 0.3 s after putting the
        // headset on, so the eye has no estimate at the centre capture ("kept"); (quick) at once, re-centred 2 s after,
        // so its estimate is still mostly of the wear before
        for off in [true, false] {
            let mut pair = calibrated();
            assert!(run(&mut pair, 20.0, 20.0, |_, _| [0.0; 2]).is_empty());
            let (on, before) = if off { (60.0, 0.3) } else { (40.0, 2.0) };
            let slip = |_: usize, _: f64| [9.0, 0.0];
            assert!(run(&mut pair, on, before, slip).is_empty());
            let line = pair.start_set();
            assert_eq!(line.contains("kept"), off, "{line}");
            pair.collecting(true);
            assert!(run(&mut pair, on + before, 3.0 - before, slip).is_empty());
            pair.centre_done([true; 2]);
            // The map's centre took the slip up: the shift the map takes stays as the centre capture left it
            let at_centre = [pair.shift(0), pair.shift(1)];
            let mut steps = Vec::new();
            let mut lines = Vec::new();
            for k in 0..(40 * 90) {
                let t = on + 3.0 + k as f64 / 90.0;
                for eye in 0..2 {
                    steps.extend(pair.frame(eye, frame(t, look(k), slip(eye, t))));
                    let s = pair.shift(eye);
                    let d = (s[0] - at_centre[eye][0]).hypot(s[1] - at_centre[eye][1]);
                    assert!(d < 1e-9, "off {off}: the gaze moved at t {t:.2}: {s:?} from {:?}", at_centre[eye]);
                }
                lines.extend(pair.take_lines());
            }
            assert!(steps.is_empty(), "off {off}: {steps:?}");
            assert_eq!(lines.len(), 2, "off {off}: {lines:?}");
            assert!(lines.iter().all(|l| l.contains("taken up without moving the gaze")), "{lines:?}");
            // The correction is the slip now, base taking the difference
            for eye in 0..2 {
                assert!((pair.correction()[eye][0] - 9.0).abs() < 0.5, "off {off}: {:?}", pair.correction());
            }
            // A slip after that still steps once, by its own size
            let steps = run(&mut pair, on + 43.0, 30.0, |_, _| [17.0, 0.0]);
            assert_eq!(steps.len(), 1, "off {off}: {steps:?}");
            let s = pair.shift(0);
            assert!((s[0] - at_centre[0][0] - 8.0).abs() < 0.5, "off {off}: {s:?}");
            assert!(pair.take_lines().is_empty());
        }
    }

    #[test]
    fn a_re_center_after_a_re_seat_leaves_the_pupil_maps_outer_dots_right_and_takes_no_step() {
        use crate::config::EyeballInput;
        use crate::eyeball_map::{self, DOTS, END_TARGET, MapStore, eye_direction};
        // The pupil map's input for a look (degrees, bent so that the whole fit makes quadratic maps) with no slip; the
        // pupil in the picture 2 px a degree of it from PM, and the slip moving it on in the picture
        let input = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = eye_direction(yaw, pitch, eye);
            [0.8 * y + 0.004 * y * p + 3.0, 0.8 * p - 0.012 * y * y - 2.0]
        };
        let seen = |eye: usize, yaw: f64, pitch: f64, slip: V2, shift: V2| {
            let i = input(eye, yaw, pitch);
            [(i[0] + (slip[0] - shift[0]) / 2.0) as f32, (i[1] + (slip[1] - shift[1]) / 2.0) as f32]
        };
        let miss = |got: [f32; 2], eye: usize, yaw: f64, pitch: f64| {
            let want = eye_direction(yaw, pitch, eye);
            (f64::from(got[0]) - want[0]).hypot(f64::from(got[1]) - want[1])
        };
        // (off) re-centred 0.3 s after putting the headset back on, no estimate yet; (quick) 2 s after a re-seat
        for off in [true, false] {
            let mut pair = calibrated();
            // The whole fit, with no slip (its shift 0): Q9 maps on the pupil
            let (mut store, _) = MapStore::load_input(None, EyeballInput::Pupil);
            for (name, yaw, pitch) in DOTS {
                let m = [0, 1].map(|eye| Some((seen(eye, yaw, pitch, [0.0; 2], [0.0; 2]), 120)));
                store.capture_done(name, m);
            }
            store.capture_done(END_TARGET, [None; 2]);
            let fitted = store.maps.expect("fitted");
            assert!(fitted.iter().all(|m| m.quad != crate::pupil::NO_QUAD && m.input_center == [0.0; 2]));
            assert!(run(&mut pair, 20.0, 20.0, |_, _| [0.0; 2]).is_empty());
            // Re-seated 9 px sideways, 3 px down, and re-centred
            let (on, before) = if off { (60.0, 0.3) } else { (40.0, 2.0) };
            let slip = |_: usize, _: f64| [9.0, 3.0];
            assert!(run(&mut pair, on, before, slip).is_empty());
            pair.start_set();
            pair.collecting(true);
            assert!(run(&mut pair, on + before, 3.0 - before, slip).is_empty());
            let shift = [pair.shift(0), pair.shift(1)];
            let centre = [0, 1].map(|eye| Some((seen(eye, 0.0, 0.0, slip(eye, 0.0), shift[eye]), 120)));
            let lines = store.capture_done("center", centre);
            assert!(lines[0].starts_with("Eyeball map (pupil): centre on its input"), "{lines:?}");
            pair.centre_done([true; 2]);
            let maps = store.maps.unwrap();
            // The output centre is as the fit left it; the old way (a centre on the output) for comparison
            assert_eq!(maps.map(|m| m.center), fitted.map(|m| m.center));
            let medians = [0, 1].map(|eye| centre[eye].unwrap().0);
            let outer = eyeball_map::centers(&fitted, medians).map(|c| {
                [0, 1].map(|eye| crate::pupil::EyeMap { center: c[eye], ..fitted[eye] })
            });
            let outer = outer.expect("an output centre");
            // Looking around for 40 s: no step, the shift as the centre capture left it
            let mut steps = Vec::new();
            for k in 0..(40 * 90) {
                let t = on + 3.0 + k as f64 / 90.0;
                for eye in 0..2 {
                    steps.extend(pair.frame(eye, frame(t, look(k), slip(eye, t))));
                    let s = pair.shift(eye);
                    assert!((s[0] - shift[eye][0]).hypot(s[1] - shift[eye][1]) < 1e-9, "off {off}: {s:?}");
                }
            }
            assert!(steps.is_empty(), "off {off}: {steps:?}");
            // Every dot, the corners included, as right as the fit itself; the output centre misses the far ones
            let mut worst_output: f64 = 0.0;
            for eye in 0..2 {
                for (name, yaw, pitch) in DOTS {
                    let now = seen(eye, yaw, pitch, slip(eye, 0.0), pair.shift(eye));
                    let fit = miss(fitted[eye].apply(seen(eye, yaw, pitch, [0.0; 2], [0.0; 2])), eye, yaw, pitch);
                    let got = miss(maps[eye].apply(now), eye, yaw, pitch);
                    assert!((got - fit).abs() < 0.05, "off {off}, eye {eye} {name}: {got:.3} deg (the fit's {fit:.3})");
                    worst_output = worst_output.max(miss(outer[eye].apply(now), eye, yaw, pitch));
                }
            }
            assert!(worst_output > 1.0, "off {off}: the output centre's worst {worst_output:.2} deg");
        }
    }

    #[test]
    fn the_end_of_a_fit_moves_the_correction_into_the_base_for_the_eyes_fitted_again() {
        let mut pair = calibrated();
        run(&mut pair, 20.0, 30.0, |_, _| [8.0, 0.0]);
        let shift = [pair.shift(0), pair.shift(1)];
        assert!((shift[0][0] - 8.0).abs() < 0.5);
        // A whole fit with the headset where it is now: the left eye's map fitted again, the right eye's kept
        pair.start_set();
        pair.collecting(true);
        run(&mut pair, 50.0, 20.0, |_, _| [8.0, 0.0]);
        let lines = pair.end_set([true, false]);
        assert_eq!(lines.len(), 1, "{lines:?}");
        // The left eye's shift is the same, now all base; the right's stays as it was (its correction too)
        let (l, r) = (pair.shift(0), pair.shift(1));
        assert!((l[0] - shift[0][0]).abs() < 1e-9 && pair.correction()[0] == [0.0; 2], "{l:?}");
        assert!((r[0] - shift[1][0]).abs() < 1e-9 && pair.correction()[1] != [0.0; 2], "{r:?}");
        // With the new calibration the left eye reads no slip where the headset is
        let raw = pair.calibration()[0].unwrap().raw(&frame(80.0, look(0), [8.0, 0.0])).unwrap();
        assert!(raw[0].abs() < 0.5 && raw[1].abs() < 0.5, "{raw:?}");
    }

    #[test]
    fn a_fit_without_the_pair_leaves_no_calibration() {
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for k in 0..900 {
            let t = k as f64 / 90.0;
            for eye in 0..2 {
                pair.frame(eye, Frame { count: 0, ..frame(t, look(k), [0.0; 2]) });
            }
        }
        let lines = pair.end_set([true; 2]);
        assert!(lines.iter().all(|l| l.contains("no glint-pair calibration")), "{lines:?}");
        assert!(!pair.calibrated());
        assert!(run(&mut pair, 10.0, 30.0, |_, _| [10.0, 0.0]).is_empty(), "no step without a calibration");
    }

    #[test]
    fn an_eye_with_too_few_pairs_is_short_until_a_fit_calibrates_it() {
        // A whole fit where the left eye's pair shows in its first 40 frames only (as at one place of a fit)
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for k in 0..1800 {
            let t = k as f64 / 90.0;
            let f = frame(t, look(k), [0.0; 2]);
            pair.frame(0, if k < 40 { f } else { Frame { count: 0, ..f } });
            pair.frame(1, f);
        }
        let lines = pair.end_set([true; 2]);
        assert!(lines[0].contains("40 of the fit's frames") && lines[0].contains("too few glint pairs seen"), "{lines:?}");
        assert_eq!(pair.short(), [true, false]);
        assert_eq!(crate::status::PupilSlipStatus::of(&pair).short, [true, false]);
        // Kept in the file (for the next start), and only for an eye without a calibration
        let text = pair.file_text();
        assert!(text.contains("slip_short_left=1") && !text.contains("slip_short_right"), "{text}");
        assert_eq!(GlintPair::from_file(&text).short(), [true, false]);
        assert_eq!(GlintPair::from_file(&format!("{text}slip_short_right=1\n")).short(), [true, false]);
        assert_eq!(GlintPair::from_file("yaw_left=1 2 3\n").short(), [false; 2]);
        // A fit that refits the right eye's map only leaves the left eye short...
        let mut again = GlintPair::from_file(&text);
        again.start_set();
        again.collecting(true);
        run(&mut again, 100.0, 20.0, |_, _| [0.0; 2]);
        again.end_set([false, true]);
        assert_eq!(again.short(), [true, false]);
        // ...one that calibrates it ends it, in the file too
        again.start_set();
        again.collecting(true);
        run(&mut again, 200.0, 20.0, |_, _| [0.0; 2]);
        let lines = again.end_set([true; 2]);
        assert!(lines.iter().filter(|l| l.contains("calibrated on")).count() == 2, "{lines:?}");
        assert_eq!(again.short(), [false; 2]);
        assert!(!again.file_text().contains("slip_short"));
    }

    #[test]
    fn the_file_keeps_the_calibration_base_and_correction() {
        let mut pair = calibrated();
        run(&mut pair, 20.0, 30.0, |_, _| [8.0, -3.0]);
        let text = pair.file_text();
        assert!(text.contains("slip_cal_left=") && text.contains("slip_shift_right="), "{text}");
        let back = GlintPair::from_file(&format!("yaw_left=1 2 3\n{text}"));
        assert_eq!(back.calibration(), pair.calibration());
        assert_eq!(back.correction(), pair.correction());
        for eye in 0..2 {
            let (a, b) = (back.shift(eye), pair.shift(eye));
            assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
        }
        // A file from before has none
        let none = GlintPair::from_file("yaw_left=1 2 3\n");
        assert!(!none.calibrated() && none.shift(0) == [0.0; 2]);
    }

    /// look()'s place 3 (-20, 0), where the cornea puts the pair off the straight line by BUMP, in fit_frames' way.
    const BUMP: V2 = [1.5, -1.0];
    fn bumped(place: usize) -> V2 {
        if place == 3 { BUMP } else { [0.0; 2] }
    }

    /// A frame at look()'s place `place` with the pair moved by bumped(place), slipped by `s`.
    fn at_place(t: f64, place: usize, s: V2) -> Frame {
        let mut f = frame(t, look(place * 27), s);
        let d = bumped(place);
        for g in &mut f.glints[..2] {
            g[0] += d[0] as f32;
            g[1] += d[1] as f32;
        }
        f
    }

    #[test]
    fn each_pupil_cell_keeps_its_offset_and_a_frame_there_reads_no_slip_without_one() {
        let outcome = EyeCal::calibrate_noting(&fit_frames(bumped, |_| true));
        let cal = outcome.cal.unwrap();
        assert_eq!(cal.from, KFrom::Fit);
        // A cell per place, with MIN_CELL frames each
        assert_eq!(cal.offsets.len(), 7);
        // (the fit's K takes up part of the bump: the bumped cell keeps the most of the rest)
        assert!(cal.offsets.largest() > 0.5, "{:?}", cal.offsets);
        let plain = EyeCal { offsets: CellOffsets::default(), ..cal };
        for place in 0..7 {
            let raw = cal.raw(&at_place(30.0, place, [0.0; 2])).unwrap();
            assert!(raw[0].hypot(raw[1]) < 0.05, "place {place}: {raw:?}");
            // ...and a slip there reads as the slip
            let raw = cal.raw(&at_place(30.0, place, [4.0, -3.0])).unwrap();
            assert!((raw[0] - 4.0).abs() < 0.05 && (raw[1] + 3.0).abs() < 0.05, "place {place}: {raw:?}");
        }
        // Without the offsets, the bumped place reads what K left of the bump as a slip
        let raw = plain.raw(&at_place(30.0, 3, [0.0; 2])).unwrap();
        assert!(raw[0].hypot(raw[1]) > 1.0, "{raw:?}");
        // A pupil further than CELL_NEAR_PX from every cell takes no offset
        let far = frame(30.0, [PM[0] + 45.0, PM[1] + 40.0], [0.0; 2]);
        assert_eq!(cal.raw(&far), plain.raw(&far));
        // Nearer than that to the bumped cell: its offset
        let near = frame(30.0, [PM[0] - 20.0 - CELL_NEAR_PX + 1.0, PM[1]], [0.0; 2]);
        let (a, b) = (cal.raw(&near).unwrap(), plain.raw(&near).unwrap());
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 1.0, "{a:?} {b:?}");
    }

    #[test]
    fn a_cell_over_the_most_or_left_out_of_the_cells_k_is_kept_at_0_not_its_neighbours() {
        // Four places, 12 frames each, two pairs of cells side by side (12 px apart, within CELL_NEAR_PX of each
        // other): the midpoint off the straight line by 2, 8.5 (over MAX_OFFSET_PX), 7.9 and 3 px
        let places = [[200.0, 180.0], [212.0, 180.0], [200.0, 210.0], [212.0, 210.0]];
        let offs = [[2.0, 0.0], [6.0, -6.0], [0.0, 7.9], [0.0, -3.0]];
        let pairs: Vec<(V2, V2)> = (0..4)
            .flat_map(|i| {
                let p = places[i];
                let follow = times(K, [p[0] - PM[0], p[1] - PM[1]]);
                std::iter::repeat((p, [R0[0] + follow[0] + offs[i][0], R0[1] + follow[1] + offs[i][1]])).take(12)
            })
            .collect();
        let close = |a: V2, b: V2| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        // The 8.5 px cell is kept at 0, so a frame there takes no offset (not its neighbour's 2 px); the 7.9 px kept
        let all = CellOffsets::of(&pairs, PM, R0, K, &[]);
        assert_eq!((all.len(), all.zeroed()), (4, 1));
        assert!(close(all.at([212.0, 180.0]), [0.0; 2]), "{:?}", all.at([212.0, 180.0]));
        assert!(close(all.at([201.0, 180.0]), offs[0]));
        assert!(close(all.at([200.0, 210.0]), offs[2]));
        // A cell left out of the cells' K (another two LEDs' glints there) is kept at 0 too: its frames take none,
        // not the 3 px of the cell beside it
        let left = Cell { pupil: [201.0, 211.0], mid: [0.0; 2], frames: 12, left_out: true };
        let other = Cell { pupil: [213.0, 211.0], mid: [0.0; 2], frames: 12, left_out: false };
        let without = CellOffsets::of(&pairs, PM, R0, K, &[left, other]);
        assert_eq!((without.len(), without.zeroed()), (4, 2));
        assert!(close(without.at([200.0, 210.0]), [0.0; 2]));
        assert!(close(without.at([212.0, 210.0]), offs[3]));
        // ...and the file keeps them so
        assert_eq!(CellOffsets::parse(&without.text()), Some(without));
    }

    #[test]
    fn with_the_cells_offsets_a_bumped_cornea_without_a_slip_gives_estimates_near_zero() {
        // A calibration on fit_frames' bumped cornea, then no slip: with the offsets, every estimate is near 0 (the
        // bumped cell's frames read no slip either), so no step
        let frames = fit_frames(bumped, |_| true);
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for f in &frames {
            for eye in 0..2 {
                assert_eq!(pair.frame(eye, *f), None);
            }
        }
        let lines = pair.end_set([true; 2]);
        assert!(lines.iter().filter(|l| l.contains("offsets at 7 pupil cells")).count() == 2, "{lines:?}");
        let mut worst: f64 = 0.0;
        for k in 0..2700 {
            let t = 20.0 + k as f64 / 90.0;
            for eye in 0..2 {
                assert_eq!(pair.frame(eye, at_place(t, (k / 27) % 7, [0.0; 2])), None);
            }
            if let [Some(r), _] = pair.estimates() {
                worst = worst.max(r[0].hypot(r[1]));
            }
        }
        assert!(worst < 0.1, "{worst}");
    }

    #[test]
    fn the_file_keeps_the_cells_offsets_and_a_file_without_them_reads_as_before() {
        let mut pair = GlintPair::default();
        pair.start_set();
        pair.collecting(true);
        for f in &fit_frames(bumped, |_| true) {
            for eye in 0..2 {
                pair.frame(eye, *f);
            }
        }
        pair.end_set([true; 2]);
        let text = pair.file_text();
        assert!(text.contains("slip_cells_left=7 ") && text.contains("slip_cells_right=7 "), "{text}");
        let back = GlintPair::from_file(&text);
        assert_eq!(back.calibration(), pair.calibration());
        // Without the lines (a file from before them): the same calibration with no offsets, raw as before them
        let before: String = text.lines().filter(|l| !l.starts_with("slip_cells_")).map(|l| format!("{l}\n")).collect();
        let old = GlintPair::from_file(&before).calibration()[0].unwrap();
        let cal = pair.calibration()[0].unwrap();
        assert!(old.offsets.is_empty());
        assert_eq!(EyeCal { offsets: CellOffsets::default(), ..cal }, old);
        // A line that can't be read: no offsets either
        for bad in ["2 1 2 3", "x", "-1", "1 1 2 3 NaN", "49"] {
            let broken = before.clone() + &format!("slip_cells_left={bad}\n");
            assert!(GlintPair::from_file(&broken).calibration()[0].unwrap().offsets.is_empty(), "{bad}");
        }
        // (the other lines' keys are not taken for it, nor it for theirs)
        assert_eq!(GlintPair::from_file(&text).calibration()[0].map(|c| c.from), Some(KFrom::Fit));
    }

    #[test]
    fn the_pair_is_the_two_near_the_pupil_with_the_spacing_and_the_most_area() {
        let f = frame(0.0, PM, [0.0; 2]);
        let (mid, sep) = f.pair(None).unwrap();
        assert!((sep[1] - S0[1]).abs() < 1e-3 && (mid[0] - R0[0]).abs() < 1e-3, "{mid:?} {sep:?}");
        // Another pair of the right spacing but smaller: not taken
        let mut more = f;
        more.glints[3] = [195.0, 170.0, 1.0];
        more.glints[4] = [195.5, 183.0, 1.0];
        more.count = 5;
        assert_eq!(more.pair(Some(S0)).unwrap().0, mid);
        // Too far from the pupil: none
        let far = Frame { r_used: 5.0, ..f };
        assert_eq!(far.pair(None), None);
        // A spacing off the wearer's by more than PAIR_TOL_PX: none
        assert_eq!(f.pair(Some([0.5, 20.0])), None);
    }

    #[test]
    fn a_wide_pair_is_the_wearers_spacing_and_other_leds_ones_do_not_move_it() {
        // The pair 22 px apart (an eye near its camera: over BOOT_DY_PX), seen at the first `wide` of the 7 places; at
        // the others, two other LEDs' glints 10 px apart, also one above the other
        let fit = |wide: usize| {
            let mut frames = fit_frames(|_| [0.0; 2], |place| place < wide);
            for (k, f) in frames.iter_mut().enumerate() {
                let lower = [f.glints[0][0] + 0.5, f.glints[0][1] + 22.0, f.glints[1][2]];
                f.glints[1] = lower;
                if (k / 27) % 7 >= wide {
                    f.glints[0] = [(f.pupil[0] - 10.0) as f32, (f.pupil[1] - 5.0) as f32, 9.0];
                    f.glints[1] = [(f.pupil[0] - 10.0) as f32, (f.pupil[1] + 5.0) as f32, 9.0];
                    f.count = 2;
                }
            }
            frames
        };
        // At 5 places of 7: the wide pairs, more than WIDE_MARGIN times the 10 px ones
        let frames = fit(5);
        let sp = spacing_of(&frames).unwrap();
        assert!(sp.wide && (sp.s0[0] - 0.5).abs() < 0.01 && (sp.s0[1] - 22.0).abs() < 0.01, "{sp:?}");
        assert!(sp.most_frames as f64 >= WIDE_MARGIN * sp.narrow_frames as f64, "{sp:?}");
        let outcome = EyeCal::calibrate_noting(&frames);
        assert_eq!(outcome.spacing, Some(sp));
        let cal = outcome.cal.unwrap();
        assert_eq!(cal.frames, frames.iter().filter(|f| (f.t * 90.0).round() as usize / 27 % 7 < 5).count());
        assert!((cal.s0[1] - 22.0).abs() < 0.01, "{:?}", cal.s0);
        assert!(sp.text().contains(&format!("from the {} frames", sp.most_frames)), "{}", sp.text());
        // At 4 of 7, the wide ones more but not WIDE_MARGIN times: as before, the median within BOOT_DY_PX
        let sp = spacing_of(&fit(4)).unwrap();
        assert!(!sp.wide && (sp.s0[1] - 10.0).abs() < 0.01 && (sp.most[1] - 22.0).abs() < 0.01, "{sp:?}");
        assert!(sp.most_frames > sp.narrow_frames, "{sp:?}");
        // The wearer's pair (S0) at every place, and at 4 of the 7 a larger third glint S0 below its lower one: the
        // outer two (2 S0 apart) are each of those frames' largest pair up to BOOT_WIDE_PX, the most common, but under
        // WIDE_MARGIN times the frames with a pair within BOOT_DY_PX: the spacing as before
        let mut frames = fit_frames(|_| [0.0; 2], |_| true);
        for (k, f) in frames.iter_mut().enumerate() {
            if (k / 27) % 7 < 4 {
                f.glints[3] = [f.glints[1][0] + S0[0] as f32, f.glints[1][1] + S0[1] as f32, 30.0];
                f.count = 4;
            }
        }
        let sp = spacing_of(&frames).unwrap();
        assert!((sp.most[1] - 2.0 * S0[1]).abs() < 0.01 && !sp.wide, "{sp:?}");
        assert!((sp.s0[0] - S0[0]).abs() < 1e-4 && (sp.s0[1] - S0[1]).abs() < 1e-4, "{sp:?}");
        // No two glints that look like the pair: no spacing
        assert_eq!(spacing_of(&fit_frames(|_| [0.0; 2], |_| false)), None);
    }
    /// A replay CSV of 30 s from t = 100, a 9 px slip from t = 120, its first 15 s the fit's frames when `fit`.
    fn replay_csv(fit: bool) -> String {
        let mut text = REPLAY_COLUMNS.join(",");
        for k in 0..POINT_MAX {
            text += &format!(",g{k}_x,g{k}_y,g{k}_area");
        }
        text += "\n";
        assert!(is_replay(&text));
        for k in 0..2700 {
            let t = 100.0 + k as f64 / 90.0;
            for eye in ["L", "R"] {
                let f = frame(t, look(k), if t > 120.0 { [9.0, 0.0] } else { [0.0; 2] });
                text += &format!(
                    "{eye},{t},1,{},{},{},{},0,0.75,0,{}",
                    f.pupil[0],
                    f.pupil[1],
                    f.r_used,
                    f.pupil_vis,
                    u8::from(fit && t < 115.0)
                );
                for g in &f.glints {
                    if g[0].is_finite() {
                        text += &format!(",{},{},{}", g[0], g[1], g[2]);
                    } else {
                        text += ",,,";
                    }
                }
                text += "\n";
            }
        }
        text
    }

    #[test]
    fn the_replay_reads_its_csv_and_calibrates_after_the_fit() {
        let report = replay(&replay_csv(true), None, None).unwrap();
        assert!(report.contains("calibrated") && report.contains("steps: 1;"), "{report}");
    }

    #[test]
    fn a_replay_without_a_fit_starts_from_a_pupil_map_files_calibration_and_writes_the_estimates() {
        // Without a fit in it and without a file: no calibration, no step
        let report = replay(&replay_csv(false), None, None).unwrap();
        assert!(report.contains("steps: 0;") && !report.contains("calibrated"), "{report}");
        // From a calibrated pair's file: the slip steps once, and every frame's line has the eye's estimate
        let file = calibrated().file_text();
        let out = std::env::temp_dir().join(format!("glint_replay_{}.csv", std::process::id()));
        let report = replay(&replay_csv(false), Some(&out), Some(&file)).unwrap();
        assert!(report.starts_with("Pupil slip: started from the pupil map's file: L calibrated (fit, "), "{report}");
        assert!(report.contains("steps: 1;"), "{report}");
        let written = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_file(&out).unwrap();
        let mut lines = written.lines();
        assert_eq!(lines.next(), Some("eye,t,shift_x,shift_y,est_x,est_y"));
        let last: Vec<&str> = lines.last().unwrap().split(',').collect();
        assert_eq!(last.len(), 6, "{last:?}");
        // (the last estimate is of the 9 px slip, the correction stepped to it)
        assert!((last[4].parse::<f64>().unwrap() - 9.0).abs() < 0.5, "{last:?}");
        assert!((last[2].parse::<f64>().unwrap() - 9.0).abs() < 0.5, "{last:?}");
    }
}

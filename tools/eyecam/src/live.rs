//! The live per-eye engine: features (`feat`) -> causal estimates -> VRCFT-style outputs, plus calibration.
//!
//! Follows the choices of the cross-wear evaluation (analysis/xwear.py and analysis/mapping.py): features normalised by the iris radius R (a long-term median of the
//! limbus, no calibration), "gated" closed detection (box brightness > 1.3 x its long-term open median AND no
//! pupil for 3 frames), EyeWide from the skin line (by default 0 below 32.5% of the widen step above the baseline,
//! 0.5 at 60%, 1 at 87.5%, adjustable with the widen sensitivity; above 0.3 only after 100 ms above 0.5), EyeSquint from the pitch-corrected aperture, EyeLid on the VRCFT
//! scale (0 closed, 0.75 normal, 1 full widen), pupil
//! diameter in iris units and mm. Everything is causal; values are 5-frame causal medians of the per-frame
//! features with no further smoothing (frameeyeosc smooths). Wide and squint are 0 while closed and for 80 ms after.
//!
//! The cameras do not always run at 90 frames a second (Valve's eye tracker sets the rate: 72, 80, 90, 120, and as
//! low as 15 on some headsets), so every duration here is in seconds, turned into frames at the rate measured from
//! the frame times (`FrameRate`). The frame counts in the comments are those at 90 fps, where the results are the
//! same as when they were fixed counts.
//!
//! No per-wear calibration is needed: after the HMD goes on, the open-eye levels (skin line and aperture, in pixels)
//! are the mode of the first 30 s of usable frames (pupil seen, eye open, gaze within 15 degrees of the wearer's
//! typical pitch), and from then on they follow slowly (skin line: 30 s time constant, every usable frame, see
//! TRACK_TAU_S; aperture: 20 s, frames with EyeWide and EyeSquint < 0.6, see TRACK_AP_TAU_S). The widen
//! step and the closed aperture come from the median of the user's past wear calibrations (in iris radii) times the
//! current iris radius, or population defaults when there is none. A wear calibration only sets the starting levels
//! (and adds its step to the history). EyeWide is 0 while warming up and for 0.3 s after the gaze drops by 8 degrees
//! (the upper lid lags behind a downward glance).

use crate::feat::{self, Extractor, Features, Pupil};
use crate::json::{self, Json};
use crate::vision::{self, Quad};
use std::collections::VecDeque;

/// The frame rate assumed until the frame times say otherwise (the rate the durations below were tuned at).
pub const FPS: f64 = 90.0;
/// Assumed iris radius in mm (HVID 11.8 mm); only scales pupil_mm.
pub const R_MM: f64 = 5.9;
/// Wide/squint stay 0 for this long after the last closed frame (6 frames at 90 fps; with the closed frame,
/// int(0.08 s * 90) = 7).
const HOLD_S: f64 = 6.0 / FPS;
/// A pupil counts as seen whole when at least this share of the 64 rays reached its edge ...
const PUPIL_MIN_VIS: f64 = 0.75;
/// ... and its roundness (b/a) is within this of the usual one.
const PUPIL_MAX_BA_DEV: f64 = 0.08;
/// Time after a blink before the pupil size is trusted again (27 frames at 90 fps).
const PUPIL_SETTLE_S: f64 = 0.3;
/// After this long without a pupil (10 frames at 90 fps; at least 2 frames), the search forgets where the pupil
/// was (its prior): a wrong blob caught once (during a blink, say) would otherwise keep the real pupil out of reach
/// for seconds.
pub const PRIOR_RESET_S: f64 = 10.0 / FPS;
/// A pupil the open-eye check drops only for its size (larger than PUPIL_MAX_GROW x the open pupil learnt, but no
/// more than PUPIL_GROW_MAX x, as dark and as whole as the open one, no flatter, the iris box not as bright as lid
/// skin) for this long is a pupil that really looks larger (dilated as the world got darker, or turned toward the
/// camera): it is taken, and the open pupil's size starts over from it. The open pupil's size is a 20 s median of the
/// pupils taken, so without this a pupil grown past PUPIL_MAX_GROW x before the median caught up was never taken again
/// once a blink had dropped the search prior (one recording: 7.4 s without a pupil, the eye turned 40° toward the ear,
/// the pupil 1.4 x as large and rounder, b/a 0.93 against the usual 0.80).
const PUPIL_GROW_S: f64 = 0.3;
const PUPIL_MAX_GROW: f64 = 1.3;
const PUPIL_GROW_MAX: f64 = 2.5;
/// With `Tune::small_pupil`, a pupil the open-eye check would drop for being under 0.45 x the open pupil learnt is
/// taken down to PUPIL_SMALL_MIN x it when it is as dark as the open one, seen whole (PUPIL_MIN_VIS of its rays reach its
/// edge, its b/a within PUPIL_MAX_BA_DEV of the usual) and carries on from the pupil last taken: that one at most
/// PUPIL_SMALL_TRACK_S ago, this one at least PUPIL_SMALL_STEP x its size and within its semi-major axis of where it
/// was. The pupil last taken may itself be one taken this way, so a pupil that stays small stays taken (and one
/// shrinking frame by frame is followed down): the step and the distance only keep out something that shows up much
/// smaller or elsewhere at once, and the guard against a closing lid is that the pupil must be seen whole (a lid cutting
/// into a pupil leaves less of it seen and flattens its fit; a 0.45 x pupil on the frame before would let a crease of
/// 0.36 x through on the step alone). Bright light shrinks the pupil over 0.3-1 s, both eyes together, to 0.41-0.63 x
/// (the developer's recordings with a white screen, 2026-10-07 and 10-17); creases and lash lines on a closing lid are
/// 0.23-0.42 x, under half visible.
const PUPIL_SMALL_MIN: f64 = 0.3;
const PUPIL_SMALL_TRACK_S: f64 = 0.5;
const PUPIL_SMALL_STEP: f64 = 0.8;
/// With `Tune::small_pupil`, while the pupils of the last SMALL_BOX_S seen whole were under SMALL_BOX_SIZE x the open
/// pupil learnt, the closed-eye rule also wants the iris box SMALL_BOX_MARGIN x the long-run open level above the open
/// eye's box on those frames (its median, at most SMALL_BOX_MAX x the long-run level), not only 1.3 x that level. The
/// box takes in the dark pupil, and in IR the iris around it is nearly as bright as lid skin: a pupil shrunk in bright
/// light leaves the open eye's box as bright as the rule's line (the developer's 2026-10-07 23:37 recording, white
/// screen: median 1.39 x the long-run level at 0.56 x the pupil's usual size, 95% under 1.47 x), so any 3 frames
/// without the pupil read closed there. A blink in that light lifts the box 0.2-0.8 x the long-run level above it.
/// This only covers a pupil missed within SMALL_BOX_S of the last frame it was seen WHOLE: pupils partly covered (vis
/// under PUPIL_MIN_VIS, a lid cutting in), the PUPIL_SETTLE_S after a close and pupils from the dim-side search do not
/// feed it, so it is no general fix for bright light. A blink in such light that lifts the box less than
/// SMALL_BOX_MARGIN x the long-run level above the open eye's would now be missed (none on those recordings; the thing
/// to look for in reports from bright scenes).
const SMALL_BOX_S: f64 = 1.0;
const SMALL_BOX_SIZE: f64 = 0.85;
const SMALL_BOX_MARGIN: f64 = 0.15;
const SMALL_BOX_MAX: f64 = 1.5;
/// Closed needs no pupil for this long (3 frames at 90 fps; at least 2 frames).
const CLOSED_NO_PUPIL_S: f64 = 3.0 / FPS;
/// A pupil lost while the last one seen had its small-x edge within this many px of the search window's left edge ran
/// out of the lit part of the picture, not under a lid. The small-x side of both upright pictures is the temporal one
/// (toward the ear; the 2026-10-09 recordings: an eye turning outward moves its pupil there, one turning inward toward
/// the lens-edge band at large x), and it is dark: an eye turned 25 degrees or more outward takes its pupil into that
/// shading, where it merges with it (a blob too big to be one), and the iris box, cut by the window's edge, takes in
/// sclera and skin and reads 1.31-1.50 x its open level. Such an eye is not closed; its eyelid, widen and squint keep
/// their last values (but widen 0 and the eyelid at most 0.75) until the pupil is seen again, as long as the lids
/// measured there are still apart (`EDGE_OPEN_AP`): an eye that really closes after an outward glance (the last pupil
/// stays at the edge) still closes.
/// 12 px missed a right look of 35 degrees on 2026-10-09 15:23 (the right eye's last pupil 15 px from the edge, 9 s
/// falsely closed). On the features of the 2026-10-03/04 and 10-08 eye videos: 53 of the 55 frames falsely closed
/// looking outward (Valve's openness 0.9 or more) no longer closed, none of the 6118 closed frames (Valve's below 0.5);
/// replays of the 10-07 to 10-09 videos: 3 of 10515 closed frames lost (blinks' last frames; the blinks still closed).
const EDGE_LOST_PX: f64 = 16.0;
/// The aperture (iris radii, 5-frame median) down to which an eye lost at the window's edge is held open. Closed eyes
/// measure 0.3-0.8 (99% below 1.03 on 2026-10-03/08, below 1.2 on 10-09), the eyes falsely closed looking outward
/// 1.06-1.59 (95% above 1.27).
const EDGE_OPEN_AP: f64 = 1.2;
/// The extended pupil search (`feat::Search::find_x_min`, `search_x_min` in the drift log): how far (px) its left edge
/// may go past `x_min` toward the ear. `x_min` is where the temporal shading ends minus 10 px, fixed in the first 20 s of
/// a wear; lying down darkens the frame, so it moves in while the pupil moves out (2026-10-12 guided recordings, the
/// right eye's pupil found in 0.66 of the open steps sitting, 0.39 on the back and 0.09 on the right side; on the side
/// its temporal edge sat a few px past x_min for the whole minute). Moving x_min itself 10 px further out (shading
/// end - 20) found it lying down (0.78 / 0.65) but lost blinks sitting (1042 -> 1002 short closes over the free
/// recordings, one eye 69 -> 48, and a new 7 s false close): x_min also bounds the iris box, the lids and the edge
/// hold, and a box with shading in it no longer brightens enough over a closed lid. So x_min stays, and only the
/// pupil search reaches further, and only when the search inside x_min finds nothing. Replays (2026-10-12): the right
/// eye's pupil in 0.73 / 0.70 / 0.65 of the open steps sitting / on the back / on the side, the side's close steps
/// all read closed (none before) and its 6 s false close gone; the 7 free recordings (3 min sitting each) caught 320 of
/// Valve's 341 closes (321 before) with 504 short closes where Valve closed too (506), false closes 21.3 s (23.7, none
/// new); the 10 wear calibrations found the pupil in as many normal-step frames or more (one eye 276 -> 465 of 486)
/// with the same fitted levels (within 0.008). The pupils it found had their temporal edge up to 16 px past x_min
/// (medians 13 on the side, 8 on the back); where the shading reaches the pupil itself (the iris around it in the
/// dark), no edge finds it, and the edge hold keeps the eye open.
pub const EXT_MAX_PX: f64 = 24.0;
/// The extended search's edge keeps this many px (`feat::EXT_EDGE_PX`) left of a pupil found near it, and opens to
/// EXT_MAX_PX when the pupil is lost with its last small-x edge within this of it (or when the search inside x_min
/// refused a blob cut by its edge that refined into an ellipse: the first pupil of a wear may never be seen inside).
const EXT_NEAR_PX: f64 = feat::EXT_EDGE_PX;
/// It comes back toward x_min this fast (px/s) while the pupil is seen with its small-x edge EXT_NEAR_PX or more
/// inside x_min (24 px in 6 s): a glance back in does not close it at once.
const EXT_BACK_PX_S: f64 = 4.0;
/// A pupil from the extended search is taken only when it looks like the open eye's pupil: at least this share of
/// its rays reached its edge, this round (b/a), 0.6-1.3 x the open pupil's size (the crease check takes 0.45, for a
/// pupil in bright light at 0.55-0.65 x; stricter here, where the shading's blobs are as dark), at most EXT_DARKER
/// levels lighter inside
/// (before the open pupil is known, the first 30 samples of a wear: a semi-axis within EXT_A_PX); and while Valve's
/// openness for the eye is known, it is at least EXT_VALVE_OPEN. Without Valve's openness, it must be within
/// EXT_TRACK_PX of the last pupil when that was seen within EXT_TRACK_S. Both guard against what a blink leaves near
/// where the pupil was: the pupil half under the closing lid, lashes. The extended search runs on every frame without
/// a pupil while it is open, and such a "pupil" moves the place the iris box is measured at to the shaded edge, where a
/// closed lid no longer reads bright enough: before the Valve check, 2026-10-09 16:37 lost a 0.4 s close (Valve's
/// openness 0) to a pupil found at 0.26, and the 10-09 user calibration a blink's start to one found at 0.
/// The track alone was too strict and too weak at once: a glance back from looking down (10-12 10:02, 70 px in a
/// frame) was refused for 1.4 s and read closed, and it does not tell a lid-cut pupil from the pupil.
const EXT_MIN_VIS: f64 = 0.5;
const EXT_MIN_BA: f64 = 0.5;
const EXT_SIZE: (f64, f64) = (0.6, 1.3);
const EXT_DARKER: f64 = 10.0;
const EXT_TRACK_S: f64 = 1.0;
const EXT_TRACK_PX: f64 = 40.0;
const EXT_A_PX: (f64, f64) = (8.0, 45.0);
const EXT_VALVE_OPEN: f64 = 0.6;
/// A pupil from the dim-side search (`feat::DimSearch`) is checked as one from the extended search, but may be down to
/// DIM_SIZE_MIN x the open pupil's size, as the closed-lid crease check allows (a pupil in bright light, 0.55-0.65 x):
/// issue 52's pupils in its bright steps were 0.66 / 0.68 x (left / right, medians) the normal steps' and refused at
/// EXT_SIZE's 0.6 in 15% / 41% of those frames.
const DIM_SIZE_MIN: f64 = 0.45;
/// The fallback search (feat::Search::fallback) runs on every frame only while the eye does not read closed and a
/// pupil was found within FALLBACK_IDLE_S; otherwise (a closed eye, a held squint, a long look toward the temple where
/// nothing gives a pupil) only every FALLBACK_PROBE_S, until a pupil is found again. Its blob levels and fits cost about
/// as much as the usual search's on a frame where none of them finds one: on the developer's recordings frames without
/// a pupil took 30-40% longer with it run on every frame (2026-11-28). Not at all after a closed frame was tried
/// first: a squint read closed then stayed closed until the usual levels found the pupil again (the 2026-10-17 squint
/// step's left eye closed on 25% of its frames, against 16% before the fallback and 13% with it run on every frame).
const FALLBACK_IDLE_S: f64 = 0.3;
const FALLBACK_PROBE_S: f64 = 0.1;
/// A partial pupil of the fallback levels (feat::Diag::fallback_partial) is only taken within this many px of the last
/// pupil that was not one (none before the first: feat::Search::partial_near). In a squint, a half-open eye or a lid
/// over part of the pupil it lies where the pupil was (the developer's 2026-11-18 and 11-19 recordings: 99% of 3233
/// such fits within 37 px, one beyond 40), while in the 2026-10-17 widen recording 12-13% of them lay 40-118 px away,
/// on a dark lash line above the eye after a close, and the lids and the iris box measured around them read the open
/// eye after them as closed (look_down, left eye: closed on 21% -> 30% of the frames).
const FALLBACK_PARTIAL_NEAR_PX: f64 = 40.0;
/// The largest iris radius, in semi-axes of the open pupil, the iris fit is trusted with (`EyeEngine::iris_first`).
/// The developer's 10 recorded calibrations: at most 3.3 (median 2.2); issue 38's wear calibration, the left eye 3.0 and
/// the right eye 5.4 (R 88 px with a pupil 1.2 x the left one's).
const IRIS_PUPIL_MAX: f64 = 4.0;
/// The running limbus radius (`EyeEngine::limbus_est`): over this many seconds of the frames where both of the iris
/// fit's limbus rules agree (feat::Features::limbus_clear, on measured_limbus_r's frames), and given to the fit
/// (feat::Extractor::limbus_ref) once it has LIMBUS_REF_MIN of them. Not the running iris radius (`r_est`): that one
/// can run on an edge beyond the limbus (the lids' scale is all it is for), and the limbus chosen against it stayed
/// there (the Frame 2026-12-21, the right eye at about 1.45 x its limbus).
const LIMBUS_REF_S: f64 = 30.0;
const LIMBUS_REF_MIN: usize = 10;
/// The lower lid hardly moves in a blink: a lower line found without the pupil more than this many iris radii below
/// the last one seen with it is something else (`EyeEngine::last_lower`). Issue 38's wear calibration (a prescription
/// insert): the left eye's lower line went 0.98 r (median) further down on the closed eye, so the closed eye read 0.95 r
/// open and the open gap came out at 0.30 (its right eye, whose lines meet when closed, 1.3 at a comparable radius).
/// The developer's 26 recordings: 0.5% of the lower lines found without the pupil, 90% of them on a closed eye.
const LOWER_DROP_MAX: f64 = 0.9;
/// The lid features are causal medians over this long (5 frames at 90 fps; an odd number, at least 3).
const MEDIAN_S: f64 = 5.0 / FPS;
/// The long-run medians (iris radius, the open eye's box level, pupil size and darkness, typical pitch) take a
/// value about this often a second: every 2nd frame at 90 fps, every frame at 45 fps or less.
const LONG_HZ: f64 = 45.0;
/// The default widen sensitivity (see `wide_curve`): 0.5 at 60% of the widen step. Calibration-free on the 5
/// protocol sessions and the 3-minute free-use session this was the balance: 0.5 at 70% (sensitivity 0) missed too
/// much of true widen (0.63 of widen frames), 0.5 at 50% (sensitivity 1) widened falsely twice a minute in free use.
pub const DEFAULT_WIDEN_SENSITIVITY: f64 = 0.5;

/// The EyeWide curve for a widen sensitivity in 0..1, as (start, width): EyeWide = (rise above the baseline - start x
/// step) / (width x step). 0 = dead zone 40% of the step and 0.5 at 70% (1 at 100%); 1 = dead zone 25% and 0.5 at
/// 50% (1 at 75%); the dead zone and the 0.5 point move linearly in between.
pub fn wide_curve(sensitivity: f64) -> (f64, f64) {
    let s = if sensitivity.is_finite() { sensitivity.clamp(0.0, 1.0) } else { DEFAULT_WIDEN_SENSITIVITY };
    let start = 0.4 - 0.15 * s;
    let half = 0.7 - 0.2 * s;
    (start, 2.0 * (half - start))
}
/// EyeWide shows above `WIDE_OFF` only once it has stayed above 0.5 for this long (9 frames at 90 fps, 100 ms; at
/// least 2 frames), and then until it falls below `WIDE_OFF` (hysteresis): short spikes of the skin line stay at
/// most `WIDE_OFF`.
const WIDE_ON_S: f64 = 9.0 / FPS;
const WIDE_OFF: f64 = 0.3;
/// Auto baseline: seconds of usable frames before EyeWide is enabled (about 35 s of wearing).
pub const WARMUP_S: f64 = 30.0;
/// After a manual relearn's warm-up (`relearn` with open-eye levels already known), the levels in use go from the old
/// ones to the new ones over this many seconds (a straight line), so the eyelid, EyeWide and squint don't jump.
pub const RELEARN_RAMP_S: f64 = 2.0;
/// Usable frames for the baseline: Valve pitch within this many degrees of the wearer's typical pitch.
const PITCH_GATE: f64 = 15.0;
/// The widened-lid trial (`Tune::wide_line`, `WideLine`): the margin (`feat::Features::wide_skin_y`) is found on a part
/// of a widen's frames only (30 to 60 % on the proposer's recordings), so the share of the level-gaze frames that have
/// it is averaged over WIDE_LINE_TAU_S, a hold starts from WIDE_LINE_ON and lets go under WIDE_LINE_OFF, and the margin
/// is not taken after WIDE_LINE_QUIET_S of level-gaze frames without one.
const WIDE_LINE_TAU_S: f64 = 0.3;
const WIDE_LINE_ON: f64 = 0.2;
const WIDE_LINE_OFF: f64 = 0.08;
const WIDE_LINE_QUIET_S: f64 = 0.25;
/// Not while the usual line lies this far (iris radii) below the normal level in use: a squint, whose creases above the
/// lid the strip takes for a margin.
const WIDE_LINE_BELOW: f64 = 0.1;
/// The novelty rule: with no hold on, a margin starts nothing when one within WIDE_LINE_SAME R of its height (above the
/// pupil's centre) was taken WIDE_LINE_RECENT_S to WIDE_LINE_NOVEL_S ago. A fold above a relaxed lid stays at one
/// height through a whole normal step and is found again and again; a raised lid's margin comes with the widen. (The
/// developer's one eye with such a fold: its margins sat at one height, within 0.04 R, all through each normal step and
/// at the same height in the widen steps, and the usual line under them only flicked up for single frames. A model of
/// this rule over both wearers' replays removed those and changed no other eye's widen steps.)
const WIDE_LINE_SAME: f64 = 0.05;
const WIDE_LINE_RECENT_S: f64 = 0.5;
const WIDE_LINE_NOVEL_S: f64 = 3.0;
/// After warm-up the skin line's baseline follows the skin line with this time constant (s), at most half a widen step
/// per time constant, through every usable frame. It used to take only frames with EyeWide below 0.2 (60 s): a
/// baseline learnt low (2026-10-09 19:42, after an eyecam restart during the gaze fit: the right eye's 17 px under its
/// skin line) read EyeWide 1 from then on and never moved, the right eye widened over 70% of the normal part (59%
/// live) while the frames show it as open as the left one. Through every frame at 30 s: 25% (left 52 -> 10%), the
/// other sessions' normal parts the same or less widened, and the widen steps of the protocol sessions (5 s each)
/// kept: medians 0.75-1.00 (0.79-1.00 before). A widen of one full step held reads 0.5 or more for about 22 s (a
/// bigger one longer: 1.4 steps about 50 s), then fades into the baseline. 20 s took the 19:42 eye down to 15%
/// but faded some widen steps to 0.3 by their end; 0.6 as the limit (as for the aperture) left it at 66%.
const TRACK_TAU_S: f64 = 30.0;
/// The aperture's baseline follows faster (`TRACK_AP_TAU_S`), through frames with EyeSquint and EyeWide below
/// `TRACK_AP_MAX`. It used to follow only frames below 0.2: an upper lid that settled lower after the warm-up
/// (2026-10-09 16:37, both eyes 13-14 px lower from 40 s on, at the same pupil position and gaze; the frames show
/// the lids relaxed) read as squint 0.4-0.5 from then on, and as squinting it never taught the baseline (113 -> 112 px
/// over 2 minutes): eyelid 0.55 / 0.53 for good, while the skin line's baseline followed. Through frames up to 0.6 at
/// 20 s: 0.72 / 0.73 (squint 0.07 / 0.03) over that part, the other sessions' normal parts the same or nearer 0.75,
/// and the squint steps of the protocol sessions unchanged (2026-10-07 squint 1.00 / 1.00, 10-08 0.50 / 0.79). A
/// squint held longer than that, at under 0.6, fades into the baseline.
const TRACK_AP_TAU_S: f64 = 20.0;
const TRACK_AP_MAX: f64 = 0.6;
/// For this long after a wear starts the iris radius is taken from the history (the running estimate is settling).
const R_PRIOR_S: f64 = 10.0;
/// The lens edge (and the search window and grey levels from the same mean image) is learnt again, from the frames from
/// then on, once the pupil has not been found for this long (s). It is otherwise learnt once a wear, from its first 20 s:
/// on the headset 2026-12-15 an HMD lying "worn" by the proximity sensor from 23:00:44 (Valve's own eye tracker never
/// started until a 1.5 s off and on at 23:07:59) gave a window from x 112 / 126 instead of 186; the put-on stopped
/// no frames, so it stayed, and neither eye found its pupil for the four minutes worn after it. Four worn recordings
/// replayed after 30 or 300 s of that HMD's frames (replay's EYECAM_PREFIX) lost the pupil the same way (an eye down to
/// 0 to 31% of its frames, window from 112 / 126); with this they found it as when replayed alone (the same to the
/// point after the first 10 s), window back at 183 to 186. Once the pupil is found again the edge is learnt over once more
/// from there (`lens_pending`), so the frames without it never count. Frames that read closed don't count toward
/// LENS_RELEARN_S (`lens_nopupil`): a shut eye's lid skin would make the brightest column and so the levels (the
/// closed-eye rule's, the pupil's thresholds), and someone asleep in the headset would have the edge learnt again
/// every 20 s all night. A mean image started over takes every frame, and its edge is in use from its first (one
/// frame's edge for 0.5 s, as at a wear's start): a guest recording after 30 s of that HMD lost the right eye's pupil
/// for 75 s (0 to 14% of the frames, 96 to 100% this way) when the new edge waited for 4 frames, or skipped the frames
/// that read closed: on the empty HMD's edge a little longer, false pupils made the open eye read closed, so the edge
/// was never learnt again. Eyes shut right after it starts over are learnt from until the pupil is found again, which
/// starts it over once more. An eye that reads closed for want of the right open references is held only until
/// LENS_SHUT_S. Of the 48 worn recordings replayed alone, 43 give the same bytes; 5 (2026-10-09, an eye without its
/// pupil for over 10 s while not reading closed) move the pupil share by -1.0 to +0.8 points, and EyeLid by 0.3 or more
/// on 0.1 to 0.9% of their frames (up to 0.75, open against shut, at most 52 frames in a row), all but 2 (between
/// steps) in the "normal" steps (eyes open): read shut where they were open before in 73 stretches, open where they
/// were shut in 77, all but 6 shorter than 9 frames. At 0.7 and 0.5 times the brightness (replay's --gain, 31
/// recordings) the same 5 differ and no other.
/// Limits: only the lens edge, the search window, the grey levels and the open eye's references (LENS_REFS_RUN_S) are
/// learnt again. The iris radius (r_est) learnt from an empty HMD's false pupils stays until the wear's next start
/// (frames stopped for NEW_WEAR_GAP, the proximity hint): on 2026-12-15 the left eye had such pupils (80% of its
/// frames, 23:02 to 23:08, iris radius 89.5 px); a wrong radius alone (89.5 / 66.8 px seeded) changed nothing.
pub const LENS_RELEARN_S: f64 = 10.0;
/// The cap on LENS_RELEARN_S's closed-frame hold (s): without the pupil for this long, frames that read closed counted
/// too, the lens edge is learnt again all the same (each time the count starts over; one stretch for the journal). An
/// eye that took an empty HMD's dark spots for pupils has its open box level (`box_open`) from them: worn after it, its
/// box is brighter than that whether shut or not, so it reads closed with no pupil, and the hold alone would keep the
/// empty HMD's edge until the wear's next start. Four worn recordings after 300 s of that HMD's frames with a dark disc
/// in them (replay's EYECAM_PREFIX; the right eye took it for a pupil in 98% of them) read the right eye closed with no
/// pupil throughout without this (0% where alone 98 to 99%); with it, from 61 to 65 s on as alone (90% of a second's
/// frames; the three that last that long; 30 s: 31 to 34 s, 120 s: 121 to 132 s). Someone asleep in the headset has
/// the edge learnt again once a minute: a close step's frames looped for 300 s (replay's --hold, 6 protocol recordings,
/// also at --gain 0.5) read closed in the span exactly as without it, at 30, 60 or 120 s alike; after the eyes open
/// EyeLid differs on 1 or 2 frames (0.75) or, in one eye, 16 to 21 frames by up to 0.48 (12.6 s after the last
/// relearn, while the edge is being learnt), and the pupil comes back up to 0.10 s later.
pub const LENS_SHUT_S: f64 = 60.0;
/// After the lens edge was learnt again (either way), a this-long run of frames with a pupil found starts the open eye's
/// references over (its box level, pupil size, darkness, roundness: box_open, a_open, inner_open, ba_open) if they
/// refused at least LENS_REFS_GATED of the run's pupils as references wrong for it; runs of pupils mostly taken, or
/// refused for what the lids do, leave them as they are. So until half the box level's span (BOX_OPEN_S) of the eye's
/// pupils has gone into it since (into box_open: see `lens_refs_fresh`): from then on its median is theirs.
/// Learnt from an empty HMD's spots, they refuse the eye's own pupil (`Diag::gated`, its box far brighter and its pupil
/// paler than theirs), at once or only some seconds on (when the pupil is found away from the last one): with the edge
/// alone learnt again the disc recording above found its pupil in 10 to 53% of the frames for the 90 s after it (86 to
/// 46% refused), with this 94 to 97%. Not at the relearn itself: the shut eye of someone asleep reads closed by those
/// references, and a shut eye shows pupil-like spots the references refuse (up to 8% of a looped close step's frames)
/// but never a run of them: at most 25 frames in a row there, 339 on the disc recording's open eye.
/// Limit: a sleeper's shut eye with a whole second of refused spots in a row would have its references started over
/// from them: lid creases or lashes then taken as pupils, the box level learnt from skin, the eye would not read closed,
/// and as those "pupils" also end LENS_SHUT_S's count, it would be shown open until a real pupil. The longest such run
/// measured is the 25 frames above, on close steps looped for minutes (replay's --hold); there is no long recording of
/// someone really asleep.
pub const LENS_REFS_RUN_S: f64 = 1.0;
/// The share of a LENS_REFS_RUN_S run that must have been refused (`Diag::gated`) as references wrong for the eye
/// (`RefusedFor::refs_wrong`: not a pupil the lids cut into, as in a half-shut eye) to start the open eye's references
/// over. In replays the disc recording above started them over in 6 of its 9 runs with a relearn (4 recordings,
/// LENS_SHUT_S at 30, 60 and 120 s; the other 3 refused at most 44% of any 90 found pupils in the 30 s after it, and
/// found the pupil in 62 to 100% of the frames after it). With the eye's own pupil (5 recordings of 2026-10-09, 3
/// protocol recordings held shut for 60 or 300 s) that most refused share was 0 to 34%, but for one eye of 2026-10-09
/// (18:34, right) that its references refused for seconds after the relearn: 96%, started over there (its pupil share
/// +0.8 points against the old engine's, started over at each relearn +1.7). Started over at each relearn, they left
/// the closed check off for 30 samples while they filled, and open eyes read shut less often than before in the 2 s
/// after (8 stretches in 18 eye-seconds, 4 a minute elsewhere); this way none there.
pub const LENS_REFS_GATED: f64 = 0.5;
/// How much of the open eye's box level the medians keep (s): box_open, box_open_dim.
const BOX_OPEN_S: f64 = 60.0;
/// How much of the open eye's pupil the medians keep (s): its size, darkness and roundness (a_open, inner_open, ba_open).
const PUPIL_OPEN_S: f64 = 20.0;

/// What the open eye's references refused a pupil for (their check after `small_kept`; several can hold at once). That
/// check has no roundness test: the open pupil's roundness (`ba_open`) only guards the pupils it lets through anyway
/// (grown, small_kept).
#[derive(Clone, Copy, Debug)]
struct RefusedFor {
    /// Under 0.45 x the open pupil's size (`a_open`).
    small: bool,
    /// Over PUPIL_MAX_GROW x it.
    large: bool,
    /// More than 15 levels paler inside than the open pupil (`inner_open`).
    pale: bool,
    /// Under half of its rays reached its edge (`vis`).
    part: bool,
    vis: f64,
}

impl RefusedFor {
    fn any(&self) -> bool {
        self.small || self.large || self.pale || self.part
    }

    /// Refused as references wrong for this eye, not for what its lids do: seen for the most part, and either paler
    /// than they expect or seen whole (PUPIL_MIN_VIS). A lid cutting into the pupil (a half-shut eye, sleepy or
    /// smiling; a squint; a crease on a shut lid) leaves a part of it: small, under half or just over half seen, and
    /// not paler. A pupil they refuse as an empty HMD's spot taught them is a whole one.
    /// Replays (2026-12-17, refused pupils while the references could start over, LENS_REFS_GATED): the 2026-11-18
    /// half-open recording with a 70 s shut stretch held before three of its half-open steps (the edge learnt again just
    /// before them): 751 refused, 0.30 to 0.49 x the open pupil's size, 0.28 to 0.57 of it seen (5th to 95th
    /// percentile), 3 seen whole, 1 pale; 6 protocol recordings with the close step held 60 or 300 s (their squint step
    /// after it): 2970, 0.25 to 0.41 x, 0.23 to 0.45 seen, 22 seen whole. Refusing the eye's own pupil after an empty
    /// HMD's disc (the right eyes of the 4 disc recordings): 569, 34 to 97% of them seen whole; the 2026-10-09 18:34
    /// right eye: 150, 0.63 to 0.84 seen, 142 pale, 0.86 to 1.18 x the size. Of a 1 s run these
    /// votes made at most 1% on the half-open and protocol replays, and every run that started over did so as before.
    /// Limit: a lid down past the pupil's middle that leaves the pupil and iris as one blob, large, pale and seen whole,
    /// votes like wrong references (drawn frames: `lid_frame` with the lid at row 215); no half-open replay refused one.
    fn refs_wrong(&self) -> bool {
        !self.part && (self.pale || self.vis >= PUPIL_MIN_VIS)
    }
}
/// When Valve's pitch falls by `GAZE_DROP_DEG` within `GAZE_DROP_WINDOW` s, EyeWide is 0 for `GAZE_DROP_HOLD` s: the
/// upper lid follows a downward glance late, and the skin line briefly sits high above the pupil.
const GAZE_DROP_DEG: f64 = 8.0;
const GAZE_DROP_WINDOW: f64 = 0.3;
const GAZE_DROP_HOLD: f64 = 0.3;
/// Wear calibrations kept in calib.json's history.
pub const HISTORY_MAX: usize = 100;
/// Reaction time trimmed from the start of every calibration step.
pub const STEP_DELAY: f64 = 0.8;

/// Population defaults (medians over the 5 recorded sessions, both eyes).
pub const DEFAULT_WIDEN_STEP: f64 = 0.19;
pub const DEFAULT_OPEN_GAP: f64 = 0.88; // normal aperture - closed aperture, in R
pub const DEFAULT_PITCH_N: f64 = -14.4; // Valve gaze pitch while looking "normal", degrees

/// Looking down narrows an open eye: the upper lid follows the eye down faster than the pupil moves in the picture
/// (1.3 x, the lower lid 0.7 x), so the aperture shrinks with the gaze, and a pitch correction that is too shallow
/// reads an open eye looking down as half shut. The user calibration's curve (`calib user`) often is: in 6 of the 11
/// left-eye looks down on record the lower lid was found as far below the pupil as straight ahead (within 0.1 iris
/// radii; 0.16-0.47 nearer in every right-eye one), so the aperture seemed to narrow too little (2026-10-14: 0.18 iris
/// radii at -37 degrees, where an open eye's narrows by 0.39 in the median over the recordings, 27 degrees below its
/// typical pitch). So below the wearer's typical pitch the curve counts for at least LID_PITCH_PER_DEG iris radii a
/// degree beyond LID_PITCH_FROM_DEG (up to LID_PITCH_MAX_DEG beyond) and at most LID_PITCH_CAP times that, and for
/// nothing nearer; looking up it may only say narrower. On the recordings of 2026-10-07 to 10-14 (one wearer) the
/// aperture stays within 0.05 down to 10-15 degrees below the typical pitch and then narrows by 0.028 a degree (the
/// median of 16 guided looks down; 0.016-0.057 in the six user calibrations). The hinge sits at 8, not 10, so that
/// glances 3-13 degrees down read about as with the calibration's own curve (free recordings, eyelid below 0.6 in
/// 10.4% of those frames, 9.9% with the curve, 11.2% with the hinge at 10). Replayed with the 2026-10-14 calibration
/// (before in brackets): the look-down steps of 5 guided recordings, both eyes, read 0.75 in the median (0.72), below
/// 0.6 in 12% of the frames (30%), the worst eye 0.51 (0.27); the squint steps 0.32 (0.32), below 0.6 in 97% (98%);
/// EyeSquint looking down 0.00 (0.06); free recordings looking more than 25 degrees down below 0.6 in 6.2% (9.4%),
/// looking up in 12.7% (14.6%); the calibrations themselves come out the same. Looking up, the curve could take the
/// eyelid down where the aperture is as wide or wider (one of six calibrations, fitted through its three steps, to
/// 0.59 in the look-up steps).
const LID_PITCH_FROM_DEG: f64 = 8.0;
const LID_PITCH_PER_DEG: f64 = 0.028;
const LID_PITCH_MAX_DEG: f64 = 30.0;
const LID_PITCH_CAP: f64 = 1.5;

/// Per-wear levels for one eye (feature units: iris radii; lower_px in image pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WearParams {
    pub r_px: f64,
    pub b_n: f64,
    pub b_w: f64,
    pub ap_n: f64,
    pub ap_cl: f64,
    pub pitch_n: f64,
    pub lower_px: f64,
}

/// Per-user shape parameters for one eye.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UserParams {
    /// Aperture vs Valve pitch (degrees): a0 + a1 p + a2 p^2; only differences are used, and only within the
    /// downgaze bounds (`pitch_drop`).
    pub pitch_c: [f64; 3],
    pub pitch_lo: f64,
    pub pitch_hi: f64,
    /// Squint aperture as a fraction of the way from closed to normal.
    pub f_sq: f64,
    pub pd_min: f64,
    pub pd_max: f64,
    /// The squint aperture's depth below the open one (iris radii), as calibrated: live puts the squint this far below
    /// the open level in use. A wear's own open-to-closed gap (that f_sq is a fraction of) is 0.6..1.5 of the
    /// history's median gap live uses, so f_sq alone put the calibrated squint at 0.65..1.5 of full squint
    /// (the developer's 5 user calibrations, 2026-10-08..14). None (calibrations before it): f_sq of the history's gap.
    pub sq_depth: Option<f64>,
}

impl Default for UserParams {
    fn default() -> Self {
        Self {
            pitch_c: [0.0; 3],
            pitch_lo: -90.0,
            pitch_hi: 90.0,
            f_sq: 0.31,
            pd_min: 0.6,
            pd_max: 1.05,
            sq_depth: None,
        }
    }
}

impl UserParams {
    fn pitch_curve(&self, p: f64) -> f64 {
        let p = p.clamp(self.pitch_lo, self.pitch_hi);
        self.pitch_c[0] + self.pitch_c[1] * p + self.pitch_c[2] * p * p
    }

    /// It has a measured look-down curve (`pitch_c`, `pitch_lo`, `pitch_hi`), not UserParams' default one (the
    /// standard look-down correction).
    pub fn curve_measured(&self) -> bool {
        let d = UserParams::default();
        (self.pitch_c, self.pitch_lo, self.pitch_hi) != (d.pitch_c, d.pitch_lo, d.pitch_hi)
    }

    /// It has a measured squint depth (`sq_depth`), not UserParams' default squint (an eye whose squint was squeezed
    /// shut, `fit_user_settled`) nor one from a calibration before the depth was kept.
    pub fn squint_measured(&self) -> bool {
        self.sq_depth.is_some()
    }

    /// How much narrower (iris radii) an open eye's aperture is at `pitch` than at the wearer's typical pitch `p0`,
    /// from the curve. Below `p0` it is held between LID_PITCH_PER_DEG a degree beyond LID_PITCH_FROM_DEG and
    /// LID_PITCH_CAP times that (so nothing nearer `p0`); above it, looking up, the curve may say narrower (up to
    /// LID_PITCH_CAP x LID_PITCH_PER_DEG a degree) but never wider.
    fn pitch_drop(&self, pitch: f64, p0: f64) -> f64 {
        let drop = self.pitch_curve(p0) - self.pitch_curve(pitch);
        if pitch > p0 {
            return drop.clamp(0.0, LID_PITCH_CAP * LID_PITCH_PER_DEG * (pitch - p0).min(LID_PITCH_MAX_DEG));
        }
        let floor = LID_PITCH_PER_DEG * (p0 - pitch - LID_PITCH_FROM_DEG).clamp(0.0, LID_PITCH_MAX_DEG);
        drop.clamp(floor, LID_PITCH_CAP * floor)
    }
}

/// The user's typical per-wear sizes for one eye: medians over the stored wear calibrations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct History {
    /// Widen step (skin line, widen - normal) and open gap (aperture, normal - closed), in iris radii.
    pub step: f64,
    pub gap: f64,
    /// Iris radius, px.
    pub r_px: f64,
}

/// Knobs for offline evaluation (`--replay`); the defaults are what live uses.
#[derive(Clone, Copy, Debug)]
pub struct Tune {
    /// EyeWide = (rise above baseline - start * step) / (width * step).
    pub wide_start: f64,
    pub wide_width: f64,
    /// Follow the baselines after warm-up.
    pub track: bool,
    /// Hold EyeWide at 0 after a downward glance.
    pub gaze_drop: bool,
    /// Not closed while the pupil is lost at the window's (temporal) edge (see EDGE_LOST_PX).
    pub edge_hold: bool,
    /// Look for a pupil the window's left edge cuts past it (see EXT_MAX_PX).
    pub ext_search: bool,
    /// The fallback search at lower blob levels (feat::Search::fallback) ...
    pub fallback: bool,
    /// ... left out while the eye reads closed and on most frames of a long stretch without a pupil (FALLBACK_IDLE_S).
    pub fallback_gate: bool,
    /// The eyelid veto (`veto`): the CNN may cancel a low EyeLid it is sure is an open eye (settings.json `lid_veto`,
    /// off by default: trained on one wearer's recordings only).
    pub lid_veto: bool,
    /// A pupil shrunk in bright light kept from reading closed: the closed-eye rule holds the iris box against the open
    /// eye's recent box while the pupil is small (SMALL_BOX_S), and the open-eye check takes a pupil shrinking below
    /// 0.45 x its usual size (PUPIL_SMALL_MIN).
    pub small_pupil: bool,
    /// The lower-lid raise (`Out::lower_lid`, `LowerLid`): a trial, off by default (replay's `--lower-lid`, live's
    /// settings.json `lower_lid`). Live publishes it in the live shared memory (liveshm::LiveShm::lower_lid); nothing
    /// else uses it.
    pub lower_lid: bool,
    /// The widened-lid trial (`WideLine`, feat::Search::wide_line): a raised upper lid's margin above the usual line
    /// taken for the skin line (replay's `--wide-line`, live's settings.json `wide_line`). Off by default, and off while
    /// a calibration collects its frames (livesvc, replay::replay_calib).
    pub wide_line: bool,
    /// The lens edge learnt again after LENS_RELEARN_S without the pupil (on; replay's `--no-lens-relearn` turns it
    /// off to compare with the engine before it).
    pub lens_relearn: bool,
    /// LENS_SHUT_S (replay's `--lens-shut-s`, to compare; infinite: never).
    pub lens_shut_s: f64,
}

impl Default for Tune {
    fn default() -> Self {
        let (wide_start, wide_width) = wide_curve(DEFAULT_WIDEN_SENSITIVITY);
        Self {
            wide_start,
            wide_width,
            track: true,
            gaze_drop: true,
            edge_hold: true,
            ext_search: true,
            fallback: true,
            fallback_gate: true,
            lid_veto: false,
            small_pupil: true,
            lower_lid: false,
            wide_line: false,
            lens_relearn: true,
            lens_shut_s: LENS_SHUT_S,
        }
    }
}

/// What the engine knows about the calibration, for one eye.
#[derive(Clone, Copy, Debug, Default)]
pub struct Params {
    /// Calibrated this wear (the engine was seeded with it; also needed for `calib user`).
    pub wear: Option<WearParams>,
    /// The user's history of wear calibrations (widen step, open gap, iris radius).
    pub hist: Option<History>,
    pub user: Option<UserParams>,
    /// The pupil range was measured (else UserParams' defaults).
    pub pupil_measured: bool,
    pub tune: Tune,
}

/// One frame's result for one eye.
#[derive(Clone, Copy, Debug, Default)]
pub struct Out {
    pub f: Features,
    pub valid: bool,
    pub closed: bool,
    pub eye_lid: f64,
    pub eye_wide: f64,
    pub eye_squint: f64,
    pub pupil_ratio: f64,
    pub pupil_mm: f64,
    pub pupil_dilation: f64,
    pub confidence: f64,
    /// Normalised features (5-frame causal medians) and the R and pitch used.
    pub skin_up: f64,
    /// How far (px) above the usual upper lid line (`f.upper_skin_y`) this frame's skin line lay, before the median: a
    /// raised lid's margin taken for it (`Tune::wide_line`, WideLine); 0 on the other frames and with the trial off.
    pub skin_lift: f64,
    /// The usual line's skin height (iris radii, the same median as `skin_up`): `skin_up` itself with the widened-lid
    /// trial off. Calibrations take their samples from it (`Sample::from_out`), so one made with the trial on stores
    /// the same levels and widen step as with it off.
    pub skin_usual: f64,
    pub aperture: f64,
    pub lower: f64,
    pub box_f: f64,
    pub r: f64,
    /// The running limbus radius given to this frame's iris fit (px, LIMBUS_REF_S; NaN before it has one).
    pub limbus_ref: f64,
    pub pitch: f64,
    pub xmax: f64,
    /// The pupil search's left edge (`feat::search_x_min`): also the lid and iris-box regions' and the edge hold's.
    pub x_min: f64,
    /// The extended pupil search's left edge for this frame (`x_min` when it is not extended; see EXT_MAX_PX).
    pub search_x_min: f64,
    /// px from the last pupil seen's small-x (temporal) edge to `x_min` (NaN before the first pupil).
    pub edge_gap: f64,
    /// No pupil, the last one at the window's (temporal) edge: not closed, the eyelid values held (see EDGE_LOST_PX).
    pub edge_held: bool,
    /// The levels in use for this frame (calibrated, or the automatic baseline + stored step).
    pub b_n: f64,
    pub b_w: f64,
    /// `box_f` against the open eye's long-run box level, and that scaled so that the closed-eye rule's line is 1.3
    /// here too (SMALL_BOX_S; the same as the first without `Tune::small_pupil`), on the levels as at full brightness.
    pub box_ratio: f64,
    pub box_rule_ratio: f64,
    /// The pupil was taken below the size the open-eye check would have dropped it at (PUPIL_SMALL_MIN; only frames
    /// that check looked at), or dropped by `drop_next_pupil`.
    pub small_kept: bool,
    pub dropped: bool,
    /// What the eyelid veto did (`closed`, `eye_lid` and `eye_squint` above are after it).
    pub veto: crate::veto::Step,
    /// The pupil centre's height (px) the lids were searched from: this frame's pupil, else the last one seen (NaN
    /// before the first).
    pub ref_cy: f64,
    /// The lower-lid trial (`Tune::lower_lid`; NaN with the switch off): the lower lid's raise above the wear's
    /// relaxed level (iris radii, `LowerLid`; NaN until that level is known), and the value made from it, 0 relaxed ..
    /// 1 raised.
    pub lower_raise: f64,
    pub lower_lid: f64,
    /// The lower-lid trial's lines (px; NaN with the switch off): the lid's margin as a dark line
    /// (`feat::Extractor::lower_ridge`, NaN when none), and the line `LowerLid` measured.
    pub lower_ridge: f64,
    pub lower_line: f64,
}

/// The widen step and open gap (iris radii) the engine uses, and the confidence factor that goes with them: the
/// history's, or the population defaults.
pub fn levels(params: &Params) -> (f64, f64, f64) {
    params.hist.map_or((DEFAULT_WIDEN_STEP, DEFAULT_OPEN_GAP, 0.7), |h| (h.step, h.gap, 1.0))
}

/// What the engine holds for the current wear, read only (the drift log, `driftlog`): the references fixed early in
/// a wear and the ones that follow.
#[derive(Clone, Copy, Debug)]
pub struct WearState {
    /// The time (s) of this wear's first frame (NaN before one).
    pub t_first: f64,
    /// The pupil search window: x from `x_min` to `xmax`, rows feat::SEARCH_Y0..SEARCH_Y1.
    pub x_min: f64,
    pub xmax: f64,
    /// The extended pupil search's left edge after the last frame (EXT_MAX_PX).
    pub search_x_min: f64,
    pub x_min_from: feat::XMinFrom,
    /// The frame time (s) x_min and xmax were last worked out on, and from how many frames' column means (they stop
    /// after 40, about 20 s into a wear).
    pub x_min_at: f64,
    pub x_min_frames: u32,
    /// The open eye's long-run box brightness (the closed rule's reference) and how many samples it has (it is used
    /// from 30 on).
    pub box_open: f64,
    pub box_open_n: usize,
    /// The auto baseline (px): skin line above the pupil and aperture, and whether it is ready (warm-up over or
    /// seeded). Before it is ready these are the warm-up's running modes (NaN at first).
    pub base_skin_px: f64,
    pub base_ap_px: f64,
    pub ready: bool,
}

/// `seconds` in frames at `fps`: rounded, and at least `min`.
fn frames_in(seconds: f64, fps: f64, min: u32) -> u32 {
    ((seconds * fps).round() as u32).max(min)
}

/// The camera's frame rate from the frame times: the median of the last RATE_WINDOW frame intervals, rounded to
/// whole frames a second (the cameras run at whole rates). FPS until RATE_MIN intervals are known; gaps of half a
/// second or more (frames stopped) are not intervals.
#[derive(Clone, Debug)]
pub struct FrameRate {
    last_t: f64,
    dt: VecDeque<f64>,
    fps: f64,
}

const RATE_WINDOW: usize = 31;
const RATE_MIN: usize = 5;

impl Default for FrameRate {
    fn default() -> Self {
        Self { last_t: f64::NAN, dt: VecDeque::with_capacity(RATE_WINDOW), fps: FPS }
    }
}

impl FrameRate {
    /// Note a frame taken at `t` (s).
    pub fn push(&mut self, t: f64) {
        let d = t - self.last_t;
        if t.is_finite() {
            self.last_t = t;
        }
        if !(d > 0.0 && d < 0.5) {
            return;
        }
        if self.dt.len() == RATE_WINDOW {
            self.dt.pop_front();
        }
        self.dt.push_back(d);
        if self.dt.len() >= RATE_MIN {
            let mut v: Vec<f64> = self.dt.iter().copied().collect();
            self.fps = (1.0 / vision::median(&mut v)).round().max(1.0);
        }
    }

    /// Frames a second.
    pub fn fps(&self) -> f64 {
        self.fps
    }
}

/// The widened-lid trial's skin line (`Tune::wide_line`): the usual upper lid line (`feat::Features::upper_skin_y`), or
/// the margin of a raised lid above it (`wide_skin_y`) while the wearer keeps showing one. The margin is found on a part
/// of the widen frames only, so what it measured is held for the frames between: its height above the pupil's centre,
/// a higher one taken at once and a lower one followed exponentially (WIDE_LINE_TAU_S), cleared when the hold ends.
/// - A hold starts only from a firm margin (`wide_skin_y`) whose height is new against the last few seconds (the
///   novelty rule, WIDE_LINE_NOVEL_S): a fold that stays put above a relaxed lid starts none. Only margins seen while no
///   hold was on feed that history, and the start of a hold clears it (the margins before it were the widen's), so a
///   second widen soon after the first is new again; frames without a pupil or with a partial pupil of the fallback
///   levels feed none, and a new wear and a relearn clear it. A look away ends the hold but keeps the history (a fold
///   seen before it is still seen before after it).
/// - Once on, a fainter line (`wide_weak_y`) keeps it, and so does a usual line above `feat::WIDE_LINE_FIRST`.1 (the
///   raised lid itself, the line flickering between it and the iris's top); neither starts one.
/// - Only with a level gaze (Valve pitch within PITCH_GATE of the wearer's typical one: looking down and up gave
///   margins too), and not while the usual line is more than WIDE_LINE_BELOW under the normal level (a squint) unless a
///   firm margin is found with the hold on and the line is less than twice that under it.
/// - Frames without a pupil, and with a partial pupil of the fallback levels (whose lids read high), count as frames
///   without a margin: a blink keeps the hold, a close does not.
///
/// What the novelty rule does not do:
/// - It guards the start of a hold only, and only while the fold keeps being seen: each time the history empties
///   (WIDE_LINE_NOVEL_S without a sighting, a hold starting, a new wear, a relearn) a fold has a fresh
///   WIDE_LINE_RECENT_S to start one, and once a hold is on the history is not consulted.
/// - A real widen whose margin is found on fewer than about a quarter of its frames may not reach WIDE_LINE_ON within
///   its first WIDE_LINE_RECENT_S, and after that its own sightings count as seen before: it is not taken.
///
/// The open-eye levels are learnt from the usual line, not this one (EyeEngine::process).
#[derive(Clone, Debug)]
struct WideLine {
    /// Share of the recent level-gaze frames with a margin (exponential, WIDE_LINE_TAU_S).
    share: f64,
    /// How far above the pupil's centre the margin was on the frames that had it (px); NaN without a hold.
    height: f64,
    /// The margin is taken on the frames without it too (WIDE_LINE_ON, WIDE_LINE_OFF), until WIDE_LINE_QUIET_S.
    held: bool,
    /// Time (s) of the level-gaze frames since the last margin.
    quiet: f64,
    /// This engine's clock (s, the frames' `dt` summed), for `seen`.
    t: f64,
    /// The novelty rule's history: when, and how high above the pupil's centre (iris radii), margins were seen while no
    /// hold was on (the last WIDE_LINE_NOVEL_S).
    seen: VecDeque<(f64, f64)>,
}

impl WideLine {
    fn new() -> Self {
        Self { share: 0.0, height: f64::NAN, held: false, quiet: 0.0, t: 0.0, seen: VecDeque::new() }
    }

    /// Forget the hold and the novelty history (a new wear, a relearn, the trial switched off).
    fn clear(&mut self) {
        *self = Self { t: self.t, ..Self::new() };
    }

    /// Forget the hold but keep the novelty history (a look away).
    fn let_go(&mut self) {
        let seen = std::mem::take(&mut self.seen);
        self.clear();
        self.seen = seen;
    }

    /// This frame's skin line (px) for iris radius `r`, Valve pitch `pitch` against the wearer's typical `p_typ` (NaN:
    /// not known yet), the normal level `b_px` in use (NaN: not known), `dt` seconds after the frame before.
    fn line(&mut self, f: &feat::Features, r: f64, pitch: f64, p_typ: f64, b_px: f64, dt: f64) -> f64 {
        self.t += dt;
        let first = f.upper_skin_y;
        if f.ok_pupil && pitch.is_finite() && p_typ.is_finite() && (pitch - p_typ).abs() >= PITCH_GATE {
            self.let_go();
            return first;
        }
        let level = f.ok_pupil && !f.diag.fallback_partial && first.is_finite() && (!pitch.is_finite() || p_typ.is_finite());
        let a = 1.0 - (-dt / WIDE_LINE_TAU_S).exp();
        if !level {
            self.share -= self.share * a;
            self.let_go_under(WIDE_LINE_OFF);
            return first;
        }
        let below = b_px.is_finite() && f.pupil_cy - first < b_px - WIDE_LINE_BELOW * r;
        let lid_up = f.pupil_cy - first > feat::WIDE_LINE_FIRST.1 * r;
        // A usual line on the raised lid, and a weak line, keep a hold that is on; they start none.
        let y = if lid_up {
            if self.held { first } else { f64::NAN }
        } else if f.wide_skin_y.is_finite() || !self.held {
            f.wide_skin_y
        } else {
            f.wide_weak_y
        };
        let deep = f.pupil_cy - first < b_px - 2.0 * WIDE_LINE_BELOW * r;
        let squint = below && (deep || !(self.held && f.wide_skin_y.is_finite() && y.is_finite()));
        let mut hit = y.is_finite() && !squint;
        while self.seen.front().is_some_and(|&(ts, _)| ts < self.t - WIDE_LINE_NOVEL_S) {
            self.seen.pop_front();
        }
        if hit && !lid_up && !self.held {
            // The novelty rule: a margin at a height seen lately, with no hold on, starts nothing (and the history only
            // takes margins seen with no hold on).
            let (now, h) = (self.t, (f.pupil_cy - y) / r);
            let seen_before =
                self.seen.iter().any(|&(ts, hs)| ts < now - WIDE_LINE_RECENT_S && (h - hs).abs() < WIDE_LINE_SAME);
            self.seen.push_back((now, h));
            hit &= !seen_before;
        }
        self.share += (f64::from(hit) - self.share) * a;
        self.quiet = if hit { 0.0 } else { self.quiet + dt };
        if hit {
            let h = f.pupil_cy - y;
            self.height = if self.height.is_finite() && h < self.height { self.height + (h - self.height) * a } else { h };
        }
        if self.held {
            self.let_go_under(WIDE_LINE_OFF);
        } else if self.share >= WIDE_LINE_ON {
            // A hold starts: the margins that led up to it were the widen's, not a fold's
            self.held = true;
            self.seen.clear();
        }
        if hit && !self.held {
            y
        } else if hit || self.held && self.quiet < WIDE_LINE_QUIET_S && !squint && !lid_up {
            f.pupil_cy - self.height
        } else {
            first
        }
    }

    /// End the hold once the share is under `off`, and forget its height then.
    fn let_go_under(&mut self, off: f64) {
        if self.held && self.share < off {
            self.held = false;
            self.height = f64::NAN;
        }
    }
}

/// A NaN-aware causal running median over the last `n` frames (`n` may change from frame to frame).
struct Win {
    v: VecDeque<f64>,
}

impl Win {
    fn new() -> Self {
        Self { v: VecDeque::with_capacity(8) }
    }

    fn push(&mut self, x: f64, n: usize) -> f64 {
        while self.v.len() >= n.max(1) {
            self.v.pop_front();
        }
        self.v.push_back(x);
        let mut f: Vec<f64> = self.v.iter().copied().filter(|x| x.is_finite()).collect();
        vision::median(&mut f)
    }
}

/// A long-run median over the last `span_s` seconds of samples, recomputed about once a second.
struct LongMedian {
    v: VecDeque<f64>,
    span_s: f64,
    since: usize,
    pub value: f64,
}

impl LongMedian {
    fn new(span_s: f64) -> Self {
        Self { v: VecDeque::new(), span_s, since: 0, value: f64::NAN }
    }

    /// Add a sample, samples coming `hz` times a second: it keeps the last `span_s * hz` (at 45 a second: 45 x
    /// span_s) and recomputes every `hz` samples.
    fn push(&mut self, x: f64, hz: f64) {
        if !x.is_finite() {
            return;
        }
        let cap = ((self.span_s * hz).round() as usize).max(1);
        let every = (hz.round() as usize).max(1);
        while self.v.len() >= cap {
            self.v.pop_front();
        }
        self.v.push_back(x);
        self.since += 1;
        // Recompute often while warming up, then once per `every` samples.
        if self.since >= every || self.v.len() < 64 {
            self.since = 0;
            let mut s: Vec<f64> = self.v.iter().copied().collect();
            self.value = vision::median(&mut s);
        }
    }

    fn len(&self) -> usize {
        self.v.len()
    }

}

/// The lower-lid trial (`Tune::lower_lid`): how far the lower lid sits above the wear's relaxed level, as when the
/// cheek pushes it up in a smile or the eye squints, apart from the gaze. Replay's CSV shows it, and live (with
/// settings.json `lower_lid`) publishes the value in the live shared memory; nothing else uses it.
/// The line: while the pupil is seen, the lid's margin as a thin dark line (`feat::Extractor::lower_ridge`) when it
/// lies from LOWER_RIDGE_ABOVE r above the engine's lower lid line (`feat::Features::lower_y`, after LOWER_DROP_MAX)
/// to LOWER_RIDGE_BELOW r below it; otherwise that lower lid line, moved up by how far it sits below the margin line
/// on the wear's open frames (a LongMedian over LOWER_REST_S s of the frames where the two are within
/// LOWER_OFFSET_NEAR r, 0 before LOWER_REST_MIN of them). The engine's line is the strongest dark -> bright step, and
/// below the iris the lid's skin can brighten in two steps, the margin's and a broader one about 0.4 r lower where
/// the cheek takes the light: on such a wear it flickers frame to frame between the two (the developer's 2026-11-02
/// recording, left eye: 0.88 / 1.27 r below the pupil's centre, runs of 1-2 frames), and the lower step read as a
/// raise of 0.3-0.7 on a wide-open eye. The dark line is not taken without the pupil: a squint's lower lid is a step
/// under a slit as dark (the dark line there is the slit's middle), and an eye nearly shut has its dark line where
/// the lids meet.
/// Looking up moves the lower lid's margin with the eye, about LOWER_GAZE_UP x the pupil centre's move in the picture
/// from the wear's usual height (a LongMedian of the centre over LOWER_REST_S s of open frames with the pupil seen),
/// and looking down about LOWER_GAZE_DOWN x; so the level compared is line - that move - the usual height (the last
/// pupil seen while it is hidden, as it mostly is in a squint), in px, a LOWER_MEDIAN_N-frame median, and the raise is
/// the relaxed level - that level over the frame's iris radius. In px, not iris radii, because the engine's radius
/// drifts within a wear (the 2026-11-16 smile recording's left eye: 51 px, then 39-41 px after looking up), and a level
/// some 0.8 r below the pupil kept in radii moves with it: the relaxed frames there read 0.2 r lowered and a smile
/// about none (in a simulation on the 10 recordings below: the squint's AUROC 0.927 -> 0.951, over 0.3 58% -> 68%). One
/// factor for both ways (0.7 up to the first trial) read a look up as a raise (over 0.3 on 8.4% of the look-up frames
/// with the step line, 27% with the margin line) or, at 0.85-1.0, a look down (32-49%). 0.6 down instead read one
/// eye's far look down (the pupil 0.9 r lower, the lid 0.45 x that) as a raise on 64% of its frames.
/// The relaxed level is a low quantile (LOWER_REST_Q) of that level over the last LOWER_REST_S s of open frames with
/// the pupil seen: a lid raised far enough to matter mostly hides the pupil (the developer's squint steps, 2026-10-07
/// to 11-02: the pupil seen on 0-21% of the frames on 10 of 12 eyes, 89-90% on the other two), so those frames hardly
/// reach it. (The median, in a simulation: open frames over 0.3 on 3.6% instead of 2.8%.) But a smile keeps the pupil
/// in view (96-98% of the 2026-11-16 smile recording's smile frames), and once raised frames are more than about 30%
/// of the window the quantile is among them: the relaxed level drifts up to the smile and the smile fades. So a frame
/// reading over LOWER_LEARN_MAX r above the relaxed level does not teach it, unless such frames have been turned away
/// for LOWER_STALL_S s of samples in a row: then they teach it again until one is not raised (a relaxed level learnt
/// wrong, say from a wear that slipped, can't stay stuck). In the replays below: the smile recording's right eye's
/// smile frames over 0.3 49% -> 71%, for 0.1-0.2 pt more open frames over 0.3 on 4 of the 22 eyes; nothing else lower
/// (in a simulation, narrower gates, 0.05-0.20 r, read everything higher and separated worse). The guard never fired
/// there.
/// Replays of 10 of the developer's recordings (20 eyes), the frames not closed, against the first trial (the step
/// line, one gaze factor 0.7, levels in radii): the squint steps against the open frames (the raise's AUROC) 0.856 ->
/// 0.947; open frames over 0.3 4.7% -> 2.2% (the 2026-11-02 left eye 20.4% -> 1.4%; looking up 8.4% -> 0%, down 3.3%
/// -> 0.2%); the squint steps over 0.3 56% -> 65%, the raise 0.19 -> 0.20 r in the median; the squint read as a raise
/// on all 14 eyes with a squint step (the one recorded lying down, 2026-10-12 10:02 right, -0.61 -> 0.37 r). The
/// 2026-11-16 smile recording (normal, smile, normal, squint, look down, look up, 5 s each, 3 rounds; the first second of
/// each step left out): smiles 0.11 / 0.21 r in the median (left / right), over 0.3 on 35% / 71% of the frames, the
/// AUROC against the normal frames 0.96 / 0.98 (the left eye's third-round smile moved the lid about 0.1 r: 3% over
/// 0.3); squints 0.21 / 0.44 r, 92% / 100%; the normal frames none over 0.3, looking up or down 0.05% / 0.8%.
/// The raise maps to 0..1 from LOWER_RAISE_START to LOWER_RAISE_FULL iris radii. While the eye is closed and for the
/// engine's hold after it, the last value is kept: the lower lid hardly moves in a blink, and its line then is where
/// the closed lids meet.
struct LowerLid {
    win: Win,
    rest: VecDeque<f64>,
    since: usize,
    rest_value: f64,
    last: f64,
    /// The pupil centre's usual height (px) and the step line's offset below the margin line (iris radii).
    cy_rest: LongMedian,
    offset: LongMedian,
    /// Relaxed-level samples turned away in a row for being raised (LOWER_LEARN_MAX, LOWER_STALL_S).
    turned_away: usize,
}

/// See `LowerLid`.
const LOWER_GAZE_UP: f64 = 1.0;
const LOWER_GAZE_DOWN: f64 = 0.5;
const LOWER_MEDIAN_N: usize = 9;
const LOWER_REST_S: f64 = 60.0;
const LOWER_REST_Q: f64 = 30.0;
/// Samples the relaxed level (and the offset) needs before it is used.
const LOWER_REST_MIN: usize = 30;
const LOWER_RAISE_START: f64 = 0.08;
const LOWER_RAISE_FULL: f64 = 0.35;
const LOWER_RIDGE_ABOVE: f64 = 0.6;
const LOWER_RIDGE_BELOW: f64 = 0.05;
const LOWER_OFFSET_NEAR: f64 = 0.10;
const LOWER_LEARN_MAX: f64 = 0.30;
const LOWER_STALL_S: f64 = 20.0;

/// One frame of the lower-lid trial's lines (px): the engine's lower lid line, the margin line, the pupil centre the
/// lids were searched from, and whether this frame's pupil was seen.
#[derive(Clone, Copy, Debug)]
struct LowerLines {
    step: f64,
    ridge: f64,
    cy: f64,
    seen: bool,
}

impl LowerLid {
    fn new() -> Self {
        Self {
            win: Win::new(),
            rest: VecDeque::new(),
            since: 0,
            rest_value: f64::NAN,
            last: 0.0,
            cy_rest: LongMedian::new(LOWER_REST_S),
            offset: LongMedian::new(LOWER_REST_S),
            turned_away: 0,
        }
    }

    /// One frame: the lines `l`, the iris radius `r`, whether the frame may teach the relaxed level (`rest_ok`: open,
    /// pupil seen, a long-run sample, `long_hz` a second), whether it is closed, and whether to hold (closed, or just
    /// reopened). Returns (the raise in iris radii, NaN before the relaxed level is known; the value 0..1; the line
    /// used, px).
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        l: LowerLines,
        r: f64,
        rest_ok: bool,
        closed: bool,
        hold: bool,
        med_n: usize,
        long_hz: f64,
    ) -> (f64, f64, f64) {
        let r_ok = r.is_finite() && r > 0.0;
        let margin = l.seen
            && r_ok
            && l.ridge.is_finite()
            && l.ridge >= l.step - LOWER_RIDGE_ABOVE * r
            && l.ridge <= l.step + LOWER_RIDGE_BELOW * r;
        if margin && rest_ok && !closed {
            let d = (l.step - l.ridge) / r;
            if d.abs() < LOWER_OFFSET_NEAR {
                self.offset.push(d, long_hz);
            }
        }
        let offset = if self.offset.len() >= LOWER_REST_MIN { self.offset.value } else { 0.0 };
        let y = if margin { l.ridge } else { l.step - offset * r };
        if rest_ok {
            self.cy_rest.push(l.cy, long_hz);
        }
        let c0 = self.cy_rest.value;
        let dv = l.cy - c0;
        let gaze = c0 + dv * if dv < 0.0 { LOWER_GAZE_UP } else { LOWER_GAZE_DOWN };
        let x = if r_ok { y - gaze } else { f64::NAN };
        // A held frame's line stays out of the median (a blink's lids meet lower down).
        let xm = self.win.push(if hold { f64::NAN } else { x }, med_n.max(LOWER_MEDIAN_N));
        // A raised frame does not teach the relaxed level, unless raised frames have been turned away for too long.
        let mut learn = rest_ok && xm.is_finite();
        if learn && self.rest.len() >= LOWER_REST_MIN {
            let raised = (self.rest_value - xm) / r > LOWER_LEARN_MAX;
            if raised && self.turned_away < ((LOWER_STALL_S * long_hz).round() as usize).max(1) {
                self.turned_away += 1;
                learn = false;
            } else if !raised {
                self.turned_away = 0;
            }
        }
        if learn {
            // As LongMedian, at the quantile: the last LOWER_REST_S s, recomputed once a second (each sample at first).
            let cap = ((LOWER_REST_S * long_hz).round() as usize).max(1);
            while self.rest.len() >= cap {
                self.rest.pop_front();
            }
            self.rest.push_back(xm);
            self.since += 1;
            if self.since >= (long_hz.round() as usize).max(1) || self.rest.len() < 64 {
                self.since = 0;
                let mut v: Vec<f64> = self.rest.iter().copied().collect();
                self.rest_value = vision::percentile(&mut v, LOWER_REST_Q);
            }
        }
        let raise = if self.rest.len() >= LOWER_REST_MIN { (self.rest_value - xm) / r } else { f64::NAN };
        if !hold {
            self.last = if raise.is_finite() {
                clamp01((raise - LOWER_RAISE_START) / (LOWER_RAISE_FULL - LOWER_RAISE_START))
            } else if self.rest.len() < LOWER_REST_MIN {
                0.0
            } else {
                self.last
            };
        }
        (raise, self.last, y)
    }
}

/// The engine for one eye. Feed it upright frames in order; `reset` when a new wear starts.
pub struct EyeEngine {
    ex: Extractor,
    prev: Option<(f64, f64)>,
    prev_p: Option<Pupil>,
    /// The centre of the last pupil taken that was not a partial one of the fallback levels (FALLBACK_PARTIAL_NEAR_PX).
    trusted_c: Option<(f64, f64)>,
    frame_no: u64,
    rate: FrameRate,
    /// The lens edge's mean image: summed column means, how many frames, and the last one's number.
    cm_sum: Vec<f64>,
    cm_n: u32,
    cm_last: u64,
    /// How many stretches without the pupil had the lens edge learnt again (LENS_RELEARN_S; once a stretch, however
    /// often it is learnt again in it), for the journal.
    lens_relearns: u32,
    /// Every time it was learnt again (`lens_restarts`).
    lens_restarts: u32,
    /// Learnt again for want of the pupil, and no pupil found since: the first one starts the edge over once more.
    lens_pending: bool,
    /// Frames without the pupil while the eye did not read closed, since the last pupil (LENS_RELEARN_S counts these:
    /// a shut eye is not an edge to learn again).
    lens_nopupil: u32,
    /// Frames without the pupil, read closed or not, since the last pupil or the last time the edge was learnt again
    /// (LENS_SHUT_S counts these).
    lens_any: u32,
    /// Learnt again, and the open eye's references neither started over since (LENS_REFS_RUN_S) nor holding mostly the
    /// eye's pupils since (`lens_refs_fresh`).
    lens_refs_pending: bool,
    /// How many times they were started over, for replays.
    lens_refs_reset: u32,
    /// Pupils put into box_open since the edge was learnt again (half its span ends `lens_refs_pending`; not those put
    /// into box_open_dim, see where it counts).
    lens_refs_fresh: u32,
    /// The current run of frames with a pupil found, its last LENS_REFS_RUN_S: whether each was refused by the open
    /// eye's references as references wrong for this eye (`RefusedFor::refs_wrong`), or not (taken, or refused for
    /// what the lids do).
    found: VecDeque<bool>,
    /// Of `found`, those refused as references wrong for the eye (LENS_REFS_GATED).
    found_votes: u32,
    /// Pupils refused by the open eye's references, by what for (`RefusedFor`: small, large, pale, part; one pupil can
    /// count in several), for replays.
    refused: [u32; 4],
    xmax: f64,
    x_min: f64,
    /// The grey levels' scale for this wear, from the same mean image (`feat::Levels::for_profile`).
    levels: feat::Levels,
    /// The levels of the dim side of the picture, when the pupil search needs them (`feat::Levels::dim_side`).
    dim_levels: Option<feat::Levels>,
    /// Where x_min came from, and the time (s) of the frame it was last worked out on (the drift log).
    x_min_from: feat::XMinFrom,
    x_min_at: f64,
    /// The extended pupil search's left edge (EXT_MAX_PX), and the time (s) the last pupil was seen.
    find_x_min: f64,
    prev_p_t: f64,
    r_est: LongMedian,
    /// The running limbus radius (LIMBUS_REF_S).
    limbus_est: LongMedian,
    skin: Win,
    /// The usual line's skin median, which the open-eye levels learn from while the widened-lid trial lifts `skin`.
    skin_usual: Win,
    wide_line: WideLine,
    ap: Win,
    lo: Win,
    bx: Win,
    /// The iris box (`bx`'s median) and the pupil's semi-major axis on the frames of the last SMALL_BOX_S with the
    /// pupil seen whole, and their times (`Tune::small_pupil`).
    small_box: VecDeque<(f64, f64, f64)>,
    /// Drop the pupil the next frame finds (`drop_next_pupil`; replays only).
    drop_next: bool,
    pd: Win,
    nopupil: u32,
    /// This wear's iris radius was found implausibly large for its pupil (IRIS_PUPIL_MAX): the iris fit takes the first
    /// rise out of the iris from then on (`feat::Extractor::iris_first`).
    iris_first: bool,
    /// The lower lid line (px) of the last frame with the pupil and a lower line, used on frames whose lower line was
    /// pushed against its band's far edge or, without the pupil, lies too far below it (LOWER_DROP_MAX): the lower lid
    /// hardly moves in a blink.
    last_lower: f64,
    /// Frames in a row the open-eye check dropped the pupil only for being large (PUPIL_GROW_S).
    grown: u32,
    box_open: LongMedian,
    /// The open eye's iris-box level around pupils from the dim-side search, and whether the last pupil came from that
    /// search. Such a pupil sits where the picture is dim, and so does the iris box measured around it (and around it as
    /// the last pupil while no pupil is seen): its level is learnt apart from the box around the other pupils (60 s, as
    /// `box_open`), and a lost pupil whose last sighting came from that search reads closed against it (once 30 samples
    /// are in). With one level for both, a wear whose pupil moved between the lit and the dim part (the developer's
    /// 2026-10-12 10:02 recording, lying down: the right eye's pupil found by the dim-side search on 1353 frames) read
    /// closed on 0.929 of the frames Valve had closed (under 0.15) instead of 0.996: the closed lid in the shade is
    /// darker than 1.3 x a level learnt mostly in the light. Learnt apart: 0.985.
    box_open_dim: LongMedian,
    prev_dim: bool,
    /// The open eye's pupil semi-axis (px) and dark level, for telling a real pupil from a crease on a closed lid.
    a_open: LongMedian,
    inner_open: LongMedian,
    /// The open eye's pupil roundness (b/a), for telling a fully visible pupil from one a lid cuts into.
    ba_open: LongMedian,
    /// Frames since the eye was last closed.
    since_closed: u32,
    last_wide: f64,
    wide_gate: WideGate,
    last_sq: f64,
    last_open: f64,
    last_pd: f64,
    /// The last eyelid, widen and squint reported for an open eye, kept while the pupil is lost at the window's
    /// (temporal) edge.
    last_out: (f64, f64, f64),
    base: AutoBase,
    /// Time of this wear's first frame.
    t_first: f64,
    /// Recent Valve pitch (time, degrees) for the downward-glance hold, and the hold's end.
    pitch_recent: VecDeque<(f64, f64)>,
    gaze_hold_until: f64,
    /// Kept for the shared memory / status.json; the baselines follow the wearer now, so it stays false.
    pub recalib_suggested: bool,
    veto: crate::veto::Veto,
    /// The lower-lid raise trial (`Tune::lower_lid`): None while its switch is off, so nothing of it is kept then.
    lower_lid: Option<LowerLid>,
}

/// The per-wear open-eye levels (pixels): learnt from the first `WARMUP_S` of usable frames, then followed slowly.
struct AutoBase {
    /// Warm-up values of the skin line height above the pupil and of the aperture, px.
    skin: Vec<f64>,
    ap: Vec<f64>,
    /// Seconds of usable frames so far, and since the levels were last worked out.
    seconds: f64,
    since_s: f64,
    b: f64,
    ap_n: f64,
    ready: bool,
    /// The wearer's typical Valve pitch: median over the last minute of frames with the pupil seen.
    pitch_typ: LongMedian,
    /// A manual relearn's new warm-up (`relearn` while the levels above were known): the levels above stay in use
    /// (and keep being followed) until it is ready, then its levels replace them through `ramp`.
    next: Option<Box<AutoBase>>,
    /// The switch to a relearn's new levels: the old skin line and aperture levels (px) and the seconds since the
    /// switch; the levels in use go from those to `b` / `ap_n` over RELEARN_RAMP_S.
    ramp: Option<(f64, f64, f64)>,
}

impl Default for AutoBase {
    fn default() -> Self {
        Self {
            skin: Vec::new(),
            ap: Vec::new(),
            seconds: 0.0,
            since_s: 0.0,
            b: f64::NAN,
            ap_n: f64::NAN,
            ready: false,
            pitch_typ: LongMedian::new(60.0),
            next: None,
            ramp: None,
        }
    }
}

/// The densest value of `v`: a histogram with bins of `bw` between its 1st and 99th percentiles, smoothed over 5
/// bins. The open eye's level is the mode; glances, expressions and blinks only add tails.
fn mode_est(v: &[f64], bw: f64) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if s.len() < 20 || bw.is_nan() || bw <= 0.0 {
        return f64::NAN;
    }
    let lo = vision::percentile(&mut s, 1.0);
    let hi = vision::percentile(&mut s, 99.0);
    if hi - lo < 3.0 * bw {
        return vision::median(&mut s);
    }
    let n = ((hi - lo) / bw).floor() as usize + 1;
    let mut h = vec![0.0; n];
    for &x in &s {
        if x >= lo && x <= hi {
            h[(((x - lo) / bw) as usize).min(n - 1)] += 1.0;
        }
    }
    let mut best = (0usize, f64::NEG_INFINITY);
    for k in 0..n {
        let v: f64 = h[k.saturating_sub(2)..=(k + 2).min(n - 1)].iter().sum::<f64>() / 5.0;
        if v > best.1 {
            best = (k, v);
        }
    }
    lo + (best.0 as f64 + 0.5) * bw
}

impl AutoBase {
    /// Seconds of the warm-up still to go: this wear's first one, or a relearn's while the old levels stay in use.
    fn warmup_remaining_s(&self) -> f64 {
        if let Some(next) = &self.next {
            return next.warmup_remaining_s();
        }
        if self.ready { 0.0 } else { (WARMUP_S - self.seconds).clamp(0.0, WARMUP_S) }
    }

    /// The open-eye levels in use (skin line height, aperture; px): `b` / `ap_n`, or on the way to them from the old
    /// ones for RELEARN_RAMP_S after a relearn (an old level that was never known is not ramped from).
    fn levels(&self) -> (f64, f64) {
        match self.ramp {
            Some((b0, ap0, s)) => {
                let k = (s / RELEARN_RAMP_S).clamp(0.0, 1.0);
                let lerp = |from: f64, to: f64| if from.is_finite() && to.is_finite() { from + (to - from) * k } else { to };
                (lerp(b0, self.b), lerp(ap0, self.ap_n))
            }
            None => (self.b, self.ap_n),
        }
    }

    /// One frame (`dt` s) further into the ramp after a relearn, if one runs.
    fn tick(&mut self, dt: f64) {
        if let Some((_, _, s)) = &mut self.ramp {
            *s += dt;
            if *s >= RELEARN_RAMP_S {
                self.ramp = None;
            }
        }
    }

    /// One usable frame for a relearn's warm-up (as `warm`), if one runs; once it is ready its levels replace the old
    /// ones (through the ramp; an aperture level it could not work out keeps the old one).
    fn warm_next(&mut self, skin: f64, ap: f64, bw: f64, dt: f64) {
        let Some(next) = &mut self.next else { return };
        next.warm(skin, ap, bw, dt);
        if next.ready {
            let (b, ap_n) = (next.b, next.ap_n);
            self.next = None;
            let (b0, ap0) = self.levels();
            self.ramp = Some((b0, ap0, 0.0));
            self.b = b;
            if ap_n.is_finite() {
                self.ap_n = ap_n;
            }
        }
    }

    /// Add one usable frame's levels during warm-up (`bw`: histogram bin, px; `dt`: the frame interval, s). The
    /// levels are worked out every half second of usable frames (45 frames at 90 fps) and once WARMUP_S is reached
    /// (2700 frames at 90 fps; both within half a frame).
    fn warm(&mut self, skin: f64, ap: f64, bw: f64, dt: f64) {
        if self.ready {
            return;
        }
        self.skin.push(skin);
        self.ap.push(ap);
        self.seconds += dt;
        self.since_s += dt;
        let done = self.seconds >= WARMUP_S - 0.5 * dt;
        if (self.since_s >= 0.5 - 0.5 * dt && self.skin.len() >= 20) || done {
            self.since_s = 0.0;
            self.b = mode_est(&self.skin, bw);
            let a = mode_est(&self.ap, bw);
            if a.is_finite() {
                self.ap_n = a;
            }
        }
        if done && self.b.is_finite() {
            self.ready = true;
            self.skin = Vec::new();
            self.ap = Vec::new();
        }
    }

    /// Learn the open-eye levels again from a fresh warm-up. With levels already known, they stay in use (and keep
    /// being followed) while the new warm-up runs in `next`, and are replaced once it is ready; a relearn during a
    /// relearn starts the new warm-up over and keeps the levels in use (a ramp still running ends where it is).
    /// Without levels yet, the warm-up just starts over, as at the start of a wear. The wearer's typical pitch stays
    /// either way: it is about where they look, not how open their eyes are, and it decides which frames the warm-up
    /// may use (cleared, the first frames with a pitch would wait for it to fill again).
    fn relearn(&mut self) {
        if self.ready {
            (self.b, self.ap_n) = self.levels();
            self.ramp = None;
            self.next = Some(Box::new(Self { pitch_typ: LongMedian::new(0.0), ..Self::default() }));
            return;
        }
        let pitch_typ = std::mem::replace(&mut self.pitch_typ, LongMedian::new(0.0));
        *self = Self { pitch_typ, ..Self::default() };
    }

    fn seed(&mut self, b: f64, ap_n: f64) {
        if b.is_finite() && ap_n.is_finite() {
            (self.b, self.ap_n, self.ready) = (b, ap_n, true);
            self.skin = Vec::new();
            self.ap = Vec::new();
            // A calibration's levels win over a relearn still warming up, at once
            self.next = None;
            self.ramp = None;
        }
    }
}

impl Default for EyeEngine {
    fn default() -> Self {
        Self {
            ex: Extractor::default(),
            prev: None,
            prev_p: None,
            trusted_c: None,
            frame_no: 0,
            rate: FrameRate::default(),
            cm_sum: vec![0.0; vision::W],
            cm_n: 0,
            cm_last: 0,
            lens_relearns: 0,
            lens_restarts: 0,
            lens_pending: false,
            lens_nopupil: 0,
            lens_any: 0,
            lens_refs_pending: false,
            lens_refs_reset: 0,
            lens_refs_fresh: 0,
            found: VecDeque::new(),
            found_votes: 0,
            refused: [0; 4],
            xmax: 346.0,
            x_min: feat::X_MIN,
            levels: feat::Levels::AS_BUILT,
            dim_levels: None,
            x_min_from: feat::XMinFrom::Fixed,
            x_min_at: f64::NAN,
            find_x_min: feat::X_MIN,
            prev_p_t: f64::NAN,
            // 30 s for R, 60 s for the open box level, 20 s for the open pupil.
            r_est: LongMedian::new(30.0),
            limbus_est: LongMedian::new(LIMBUS_REF_S),
            skin: Win::new(),
            skin_usual: Win::new(),
            wide_line: WideLine::new(),
            ap: Win::new(),
            lo: Win::new(),
            bx: Win::new(),
            small_box: VecDeque::new(),
            drop_next: false,
            pd: Win::new(),
            nopupil: 0,
            iris_first: false,
            last_lower: f64::NAN,
            grown: 0,
            box_open: LongMedian::new(BOX_OPEN_S),
            box_open_dim: LongMedian::new(BOX_OPEN_S),
            prev_dim: false,
            a_open: LongMedian::new(PUPIL_OPEN_S),
            inner_open: LongMedian::new(PUPIL_OPEN_S),
            ba_open: LongMedian::new(PUPIL_OPEN_S),
            since_closed: u32::MAX / 2,
            last_wide: 0.0,
            wide_gate: WideGate::default(),
            last_sq: 0.0,
            last_open: 1.0,
            last_pd: f64::NAN,
            last_out: (0.75, 0.0, 0.0),
            base: AutoBase::default(),
            t_first: f64::NAN,
            pitch_recent: VecDeque::new(),
            gaze_hold_until: f64::NEG_INFINITY,
            recalib_suggested: false,
            veto: crate::veto::Veto::default(),
            lower_lid: None,
        }
    }
}

fn clamp01(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

/// The iris radius this frame measured (px), as the running estimate takes it: a whole pupil of the usual search (not
/// the extended or dim-side one, nor a partial pupil of the fallback levels) with at least 4 of the iris's edge rays;
/// NaN otherwise.
pub fn measured_iris_r(f: &Features) -> f64 {
    if whole_usual(f) && f.iris_r.is_finite() && f.iris_n >= 4 { f.iris_r } else { f64::NAN }
}

/// The limbus radius this frame measured (px; Features::limbus_r, the iris rays' largest group), with at least 4 of
/// the iris's edge rays in that group: what the live file's iris part gives (liveshm::LiveShm::iris_r, the panel's IPD
/// measurement). On the frames of measured_iris_r and also on a pupil of the extended search (not the dim-side one, nor
/// a partial pupil of the fallback levels): with the IPD dial set narrower than the eyes the cameras move toward the
/// nose, and the eye sits in the picture's temporal shading past x_min (fixed in the first 20 s of a wear), where only
/// the extended search finds the pupil. On the 2026-12-13 dial recording (one wearer, the dial held 15 s at each
/// setting, x_min learnt with the dial at the eyes' width) the usual search's pupils gave a radius on 57% / 2% of the
/// frames with a pupil (left / right) with the dial about 2 mm narrower than the eyes and on under 1% at about 4 and 6
/// mm narrower, and every replayed IPD measurement there failed with too few frames (as on the Frame 2026-12-18); with
/// the extended search's pupils 66-100%, and the measurements at about 2 / 4 mm narrower came within 0.4 / 0.5 mm of
/// the ruler (13 of 13 / 12 of 13 started there), at about 6 mm narrower within 0.6 mm (the rest further than
/// ipd_screen::kFarOffMm from the setting: asked to set the middle first). Nothing in the engine takes it: the running
/// radius stays on measured_iris_r's frames.
pub fn measured_limbus_r(f: &Features) -> f64 {
    let pupil = f.ok_pupil && !f.diag.dim && !f.diag.fallback_partial;
    if pupil && f.limbus_r.is_finite() && f.limbus_n >= 4 { f.limbus_r } else { f64::NAN }
}

/// A whole pupil of the usual search (measured_iris_r).
fn whole_usual(f: &Features) -> bool {
    f.ok_pupil && !f.diag.extended && !f.diag.dim && !f.diag.fallback_partial
}

/// Hysteresis on EyeWide (see `WIDE_ON_S`).
#[derive(Clone, Copy, Debug, Default)]
struct WideGate {
    on: bool,
    run: u32,
}

impl WideGate {
    /// The value to report for this frame's ungated EyeWide `w`; `on_frames` is WIDE_ON_S in frames.
    fn step(&mut self, w: f64, on_frames: u32) -> f64 {
        self.run = if w > 0.5 { self.run + 1 } else { 0 };
        if w < WIDE_OFF {
            self.on = false;
        } else if self.run >= on_frames {
            self.on = true;
        }
        if self.on { w } else { w.min(WIDE_OFF) }
    }
}

impl EyeEngine {
    /// The running limbus radius once it has LIMBUS_REF_MIN frames (LIMBUS_REF_S).
    fn limbus_ref(&self) -> Option<f64> {
        (self.limbus_est.len() >= LIMBUS_REF_MIN).then_some(self.limbus_est.value).filter(|r| r.is_finite())
    }

    /// Forget everything learnt about the current wear (lens edge, R, open levels).
    pub fn reset(&mut self) {
        *self = Self { ex: std::mem::take(&mut self.ex), ..Self::default() };
    }

    /// Learn this wear's open-eye levels again (`relearn` on ctl.sock): a new warm-up of the auto baseline. With
    /// levels already known (warmed up or seeded), the eyelid, EyeWide and squint keep working from them meanwhile,
    /// and the new levels take over once the warm-up is done (over RELEARN_RAMP_S); without them yet, the warm-up
    /// starts over as at the start of a wear and EyeWide waits for it. Unlike `reset`, everything else learnt about
    /// the wear stays (lens edge, search window, iris radius, the open eye's pupil size, darkness and iris-box
    /// brightness that tell a closed eye, the wearer's typical pitch): only the levels the wearer's eyes rest at are
    /// relearnt, and blinks keep working meanwhile.
    pub fn relearn(&mut self) {
        self.base.relearn();
        self.wide_line.clear();
    }

    /// A relearn's warm-up runs while the old open-eye levels stay in use (`warmup_remaining_s` counts it down).
    pub fn relearning(&self) -> bool {
        self.base.next.is_some()
    }

    /// Forget where the pupil was (the search prior, the last pupil the lids are measured around, the run of frames
    /// without one), so that a calibration starts from a clean search. What belongs to the wear stays: lens edge,
    /// search window, iris radius, open-eye levels, and the open eye's pupil size, darkness and iris-box brightness
    /// (the closed-lid crease check). Replays of the 14 recorded calibrations after 30 s of another session gave the
    /// same pupil counts with those kept or cleared, and fewer "pupils" on closed eyes with them kept.
    pub fn reset_tracking(&mut self) {
        self.prev = None;
        self.prev_p = None;
        self.trusted_c = None;
        self.prev_dim = false;
        self.nopupil = 0;
        // (lens_nopupil and lens_any go on: they belong to the lens edge, which this keeps; a calibration started
        // after seconds without the pupil is no sign that the edge is right)
        self.last_lower = f64::NAN;
        self.grown = 0;
        self.find_x_min = self.x_min;
        self.small_box.clear();
    }

    /// What a pupil from the extended search (`feat::Search::find_x_min`) must be like on a frame at `t` (see
    /// EXT_MIN_VIS). `valve_open`: Valve's openness for this eye (NaN without it). Once the open pupil is known these
    /// are stricter than the closed-lid crease check, which then never drops such a pupil (and its box: the lids and
    /// the box of a pupil the check refuses are measured where the last pupil was).
    fn ext_check(&self, t: f64, valve_open: f64) -> feat::ExtCheck {
        let known = self.a_open.len() >= 30;
        feat::ExtCheck {
            min_vis: EXT_MIN_VIS,
            min_ba: EXT_MIN_BA,
            a: if known { (EXT_SIZE.0 * self.a_open.value, EXT_SIZE.1 * self.a_open.value) } else { EXT_A_PX },
            inner_max: if known { self.inner_open.value + self.levels.step(EXT_DARKER) } else { f64::INFINITY },
            near: self
                .prev_p
                .filter(|_| !valve_open.is_finite() && t - self.prev_p_t < EXT_TRACK_S)
                .map(|q| (q.cx, q.cy, EXT_TRACK_PX)),
            closing: valve_open < EXT_VALVE_OPEN,
        }
    }

    /// What the engine holds for this wear (read only; the drift log).
    pub fn wear_state(&self) -> WearState {
        WearState {
            t_first: self.t_first,
            x_min: self.x_min,
            xmax: self.xmax,
            search_x_min: self.find_x_min,
            x_min_from: self.x_min_from,
            x_min_at: self.x_min_at,
            x_min_frames: self.cm_n,
            box_open: self.box_open.value,
            box_open_n: self.box_open.len(),
            base_skin_px: self.base.b,
            base_ap_px: self.base.ap_n,
            ready: self.base.ready,
        }
    }

    /// The lens edge and iris radius the engine currently uses.
    pub fn geometry(&self) -> (f64, f64) {
        (self.xmax, self.r_est.value)
    }

    /// The camera's frame rate as measured from the frame times (FPS until a few frames are in).
    pub fn fps(&self) -> f64 {
        self.rate.fps()
    }

    /// The open-eye levels are known (warm-up over, or seeded by a calibration; also while a relearn's warm-up runs
    /// with the old ones in use).
    pub fn opening(&self) -> (&[u8], usize) {
        self.ex.opening()
    }

    pub fn baseline_ready(&self) -> bool {
        self.base.ready
    }

    /// Seconds of usable frames still needed before EyeWide is enabled (0 when ready), or, during a relearn, before
    /// its new levels take over.
    pub fn warmup_remaining_s(&self) -> f64 {
        self.base.warmup_remaining_s()
    }

    /// The open-eye levels in use (skin line height, aperture; px) once ready.
    pub fn baseline_px(&self) -> Option<(f64, f64)> {
        self.base.ready.then(|| self.base.levels())
    }

    /// Start from these open-eye levels (px) instead of warming up; they are followed from there.
    pub fn seed_px(&mut self, b: f64, ap_n: f64) {
        self.base.seed(b, ap_n);
    }

    /// In how many stretches without the pupil this wear's lens edge was learnt again (LENS_RELEARN_S, LENS_SHUT_S),
    /// and where the search window starts now (x px).
    pub fn lens_relearns(&self) -> (u32, f64) {
        (self.lens_relearns, self.x_min)
    }

    /// How many times in all this wear's lens edge was learnt again for want of the pupil (a stretch can hold several:
    /// LENS_SHUT_S over and over), and how many times the open eye's references started over after it
    /// (LENS_REFS_RUN_S), for replays.
    pub fn lens_restarts(&self) -> (u32, u32) {
        (self.lens_restarts, self.lens_refs_reset)
    }

    /// How many pupils the open eye's references refused this wear, by what for: too small, too large, too pale, too
    /// little seen (`RefusedFor`; one pupil can count in several), for replays.
    pub fn refused_for(&self) -> [u32; 4] {
        self.refused
    }

    /// After the edge was learnt again, until the open box level holds mostly the eye's pupils since: a run of `run_n`
    /// frames (LENS_REFS_RUN_S) with a pupil `found` (taken, or refused by the open eye's references) that they
    /// refused for the most part (LENS_REFS_GATED) as references wrong for this eye (`RefusedFor::refs_wrong`: not a
    /// pupil the lids cut into, as in a half-shut eye) starts them over from the pupils from here on; pupils taken, and
    /// the lids' refusals, leave them as they are (the closed and wrinkle checks need them full). `refused`: what this
    /// frame's pupil was refused for, if it was.
    fn refs_vote(&mut self, found: bool, refused: Option<RefusedFor>, run_n: usize) {
        if found {
            let vote = refused.is_some_and(|why| why.refs_wrong());
            if self.found.len() >= run_n && self.found.pop_front() == Some(true) {
                self.found_votes -= 1;
            }
            self.found.push_back(vote);
            self.found_votes += u32::from(vote);
        } else {
            self.found.clear();
            self.found_votes = 0;
        }
        if self.lens_refs_pending
            && self.found.len() >= run_n
            && f64::from(self.found_votes) >= LENS_REFS_GATED * self.found.len() as f64
        {
            self.lens_refs_pending = false;
            self.lens_refs_reset += 1;
            (self.box_open, self.box_open_dim) = (LongMedian::new(BOX_OPEN_S), LongMedian::new(BOX_OPEN_S));
            self.a_open = LongMedian::new(PUPIL_OPEN_S);
            self.inner_open = LongMedian::new(PUPIL_OPEN_S);
            self.ba_open = LongMedian::new(PUPIL_OPEN_S);
            self.small_box.clear();
            // (the running limbus radius came from the same false pupils; only the panel's IPD goes by it)
            self.limbus_est = LongMedian::new(LIMBUS_REF_S);
        }
    }

    /// The lens edge's mean image starts over from the next frame (whose edge is then the one in use, as at a wear's
    /// first frame; see LENS_RELEARN_S).
    fn restart_lens(&mut self) {
        self.cm_sum.iter_mut().for_each(|v| *v = 0.0);
        (self.cm_n, self.cm_last) = (0, 0);
    }

    /// Start from a wear calibration's levels.
    pub fn seed(&mut self, w: &WearParams) {
        self.base.seed(w.b_n * w.r_px, w.ap_n * w.r_px);
    }

    /// Process one upright frame. `pitch`: Valve gaze pitch of this eye (degrees) or NaN; `t`: frame time (s).
    pub fn process(&mut self, img: &[u8], pitch: f64, t: f64, params: &Params) -> Out {
        self.process_open(img, pitch, f64::NAN, t, params)
    }

    /// `process` with Valve's openness for this eye (0..1, NaN without it): only a hint for the extended pupil search
    /// (EXT_VALVE_OPEN), nothing else uses it.
    pub fn process_open(&mut self, img: &[u8], pitch: f64, valve_open: f64, t: f64, params: &Params) -> Out {
        self.frame_no += 1;
        self.rate.push(t);
        let fps = self.rate.fps();
        // The long-run medians take every `stride`-th frame, `long_hz` a second.
        let stride = ((fps / LONG_HZ).round() as u64).max(1);
        let long_hz = fps / stride as f64;
        let sampled = self.frame_no.is_multiple_of(stride);
        // Lens edge: the first frame, then the mean of one frame every 0.5 s for the first 20 s; again so, from this
        // frame on, once learnt and the pupil not found for LENS_RELEARN_S of frames not reading closed (an edge learnt
        // from an empty HMD's frames)
        // or for LENS_SHUT_S of frames reading closed or not (the cap: a closed reading the edge itself made)
        let shut_due = params.tune.lens_shut_s.is_finite() && self.lens_any >= frames_in(params.tune.lens_shut_s, fps, 2);
        if params.tune.lens_relearn
            && self.cm_n >= 40
            && (self.lens_nopupil >= frames_in(LENS_RELEARN_S, fps, 2) || shut_due)
        {
            self.restart_lens();
            self.lens_restarts += 1;
            if !self.lens_pending {
                self.lens_relearns += 1;
            }
            self.lens_pending = true;
            self.lens_refs_pending = true;
            (self.lens_nopupil, self.lens_any) = (0, 0);
            // LENS_REFS_RUN_S's runs and the pupils that end the wait count from here: refused spots under the old edge
            // are not the new one's.
            self.found.clear();
            (self.found_votes, self.lens_refs_fresh) = (0, 0);
        }
        let cm_due = self.cm_n < 40 && self.frame_no - self.cm_last >= frames_in(0.5, fps, 1) as u64;
        if cm_due {
            self.cm_last = self.frame_no;
        }
        if self.frame_no == 1 || cm_due {
            for (a, b) in self.cm_sum.iter_mut().zip(feat::column_means(img)) {
                *a += b;
            }
            self.cm_n += 1;
            let m: Vec<f64> = self.cm_sum.iter().map(|v| v / self.cm_n as f64).collect();
            // A glare band on the nasal side (IR off a lens insert's rim) hides the lens's black band: the lens edge
            // is then found past it, the iris box reaches into the glare, stays as bright as lid skin and misses
            // closes, and the glare reads as full brightness. Past the iris (feat::GLARE_MIN_X) the picture ends at the
            // glare, and the levels (also the window's and the lens edge's) are measured without it.
            let lens = feat::occluder_x(&m);
            self.xmax = feat::glare_end(&m).map_or(lens, |g| lens.min(g));
            (self.x_min, self.x_min_from) = feat::search_x_min_from(&m);
            self.levels = feat::Levels::for_profile(&m);
            let dim_x0 = (self.x_min - EXT_MAX_PX).max(feat::X_MIN_LO);
            self.dim_levels = self.levels.dim_side(&m, dim_x0, self.x_min + feat::DIM_SIDE_PX);
            self.x_min_at = t;
        }
        // The extended search's edge: within EXT_MAX_PX past x_min (and not past X_MIN_LO), x_min itself when off.
        let ext_lo = if params.tune.ext_search { (self.x_min - EXT_MAX_PX).max(feat::X_MIN_LO) } else { self.x_min };
        self.find_x_min = self.find_x_min.clamp(ext_lo.min(self.x_min), self.x_min);
        let search_x_min = self.find_x_min;
        let ext = self.ext_check(t, valve_open);
        self.ex.search = feat::Search::live_ext(self.x_min, search_x_min, ext);
        // The dim-side search reaches as far as the extended one may (x_min itself with that off).
        self.ex.search.dim = self.dim_levels.map(|levels| feat::DimSearch {
            x0: ext_lo,
            levels,
            check: feat::ExtCheck {
                a: if self.a_open.len() >= 30 { (DIM_SIZE_MIN * self.a_open.value, ext.a.1) } else { ext.a },
                ..ext
            },
        });
        // The fallback search: on every frame while the eye does not read closed and a pupil was found within
        // FALLBACK_IDLE_S, otherwise every FALLBACK_PROBE_S
        let every = self.since_closed > 0 && self.nopupil < frames_in(FALLBACK_IDLE_S, fps, 2);
        let probe = self.nopupil.is_multiple_of(frames_in(FALLBACK_PROBE_S, fps, 1));
        self.ex.search.fallback = params.tune.fallback && (!params.tune.fallback_gate || every || probe);
        self.ex.search.wide_line = params.tune.wide_line;
        let (cx, cy) = self.trusted_c.unwrap_or((f64::NAN, f64::NAN));
        self.ex.search.partial_near = Some((cx, cy, FALLBACK_PARTIAL_NEAR_PX));
        self.ex.levels = self.levels;
        // An iris radius over IRIS_PUPIL_MAX x the open pupil's semi-axis is no limbus: for the rest of the wear the iris
        // fit takes the first rise out of the iris, and the radius is learnt again from its fits. So is the open eye's iris
        // box level: the box is sized by the radius, and one learnt at the old radius (60 s) would hold the closed eye's
        // 1.3 x out of reach of the smaller, darker box.
        if !self.iris_first
            && self.r_est.len() >= 10
            && self.a_open.len() >= 30
            && self.r_est.value > IRIS_PUPIL_MAX * self.a_open.value
        {
            self.iris_first = true;
            self.r_est = LongMedian::new(30.0);
            self.box_open = LongMedian::new(BOX_OPEN_S);
            self.box_open_dim = LongMedian::new(BOX_OPEN_S);
        }
        self.ex.iris_first = self.iris_first;
        self.ex.limbus_ref = self.limbus_ref();
        let small_pupil = params.tune.small_pupil;
        let r_ready = self.r_est.len() >= 10;
        let r_ref = r_ready.then_some(self.r_est.value);
        let no_prior = self.prev.is_none();
        let (mut f, mut p) = self.ex.extract(img, self.xmax, self.prev, r_ref, self.prev_p.as_ref());
        let dropped = std::mem::take(&mut self.drop_next) && p.is_some();
        if dropped {
            p = None;
            f.ok_pupil = false;
            (f.pupil_cx, f.pupil_cy, f.pupil_a, f.pupil_b, f.pupil_vis) = (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
            (f.iris_r, f.iris_n, f.limbus_r, f.limbus_n) = (f64::NAN, 0, f64::NAN, 0);
        }
        // A "pupil" found while the iris box is as bright as lid skin must look like the open eye's pupil (as dark, mostly
        // visible, 0.45-1.3 x its size); otherwise it is a dark crease or lash line on the closed lid. Bright light also
        // lights the box this much, and the pupil then shrinks to 0.55-0.65 x its usual size but stays as dark and whole
        // (creases on the closed lid: interior 24-28 levels brighter, under half visible, 0.23-0.42 x the size).
        // A pupil found without the prior (after it was dropped, or in the retry away from it) is checked the same way
        // whatever the box: the box is then measured around the blob itself, and a lash or lid line caught while the
        // eye is closing has dark lashes in its box (replays: the eye counted as open through a whole close step).
        // On the box levels as at full brightness (`feat::Levels`): a lifted black would squeeze the ratio.
        let open_box = self.levels.unlevel(self.box_open.value);
        let box_bright = self.box_open.len() >= 30 && self.levels.unlevel(f.box_mean) > 1.3 * open_box;
        let unanchored = no_prior || f.diag.retried;
        // No flatter than the open pupil: a dark lash line on a closing eye is long and flat, while a pupil turned toward
        // the camera grows rounder as it grows larger (so not the two-sided check of `roundness_ok`).
        // (not a partial pupil of the fallback levels: what the open eye is like is not learnt from them, as below)
        let grown = p.filter(|pp| {
            unanchored
                && !f.diag.fallback_partial
                && !box_bright
                && self.a_open.len() >= 30
                && pp.a / self.a_open.value > PUPIL_MAX_GROW
                && pp.a / self.a_open.value <= PUPIL_GROW_MAX
                && pp.inner <= self.inner_open.value + self.levels.step(15.0)
                && pp.vis >= 0.5
                && (self.ba_open.len() < 30 || pp.b / pp.a >= self.ba_open.value - PUPIL_MAX_BA_DEV)
        });
        self.grown = if grown.is_some() { self.grown + 1 } else { 0 };
        if let Some(pp) = grown
            && self.grown >= frames_in(PUPIL_GROW_S, fps, 2)
        {
            // Started over at this pupil's size, already full: the size check goes on at once from the new size (an
            // empty median would leave every pupil unchecked, a crease on a closed lid too, until 30 were taken).
            self.a_open = LongMedian::new(PUPIL_OPEN_S);
            for _ in 0..30 {
                self.a_open.push(pp.a, long_hz);
            }
            self.grown = 0;
        }
        // Shrunk in bright light (PUPIL_SMALL_MIN): small, but as dark as the open pupil, seen whole (most rays reach
        // its edge, its roundness the usual one: a lid cutting into a pupil shrinks and flattens its fit), and carrying
        // on from the last pupil taken.
        let small_kept = p.is_some_and(|pp| {
            small_pupil
                && self.a_open.len() >= 30
                && (PUPIL_SMALL_MIN..0.45).contains(&(pp.a / self.a_open.value))
                && pp.inner <= self.inner_open.value + self.levels.step(15.0)
                && pp.vis >= PUPIL_MIN_VIS
                && (self.ba_open.len() < 30 || (pp.b / pp.a - self.ba_open.value).abs() <= PUPIL_MAX_BA_DEV)
                && self.prev_p.is_some_and(|q| {
                    t - self.prev_p_t <= PUPIL_SMALL_TRACK_S
                        && pp.a >= PUPIL_SMALL_STEP * q.a
                        && (pp.cx - q.cx).hypot(pp.cy - q.cy) <= q.a
                })
        });
        let small_kept_out = small_kept && (box_bright || unanchored);
        // The check described above, and what a pupil it refuses was refused for (RefusedFor).
        let refused = p
            .filter(|_| (box_bright || unanchored) && self.a_open.len() >= 30 && !small_kept)
            .map(|pp| RefusedFor {
                small: pp.a / self.a_open.value < 0.45,
                large: pp.a / self.a_open.value > PUPIL_MAX_GROW,
                pale: pp.inner > self.inner_open.value + self.levels.step(15.0),
                part: pp.vis < 0.5,
                vis: pp.vis,
            })
            .filter(RefusedFor::any);
        if let Some(why) = refused {
            for (n, hit) in self.refused.iter_mut().zip([why.small, why.large, why.pale, why.part]) {
                *n += u32::from(hit);
            }
            p = None;
            f.ok_pupil = false;
            f.diag.gated = true;
            (f.pupil_cx, f.pupil_cy, f.pupil_a, f.pupil_b, f.pupil_vis) = (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
            (f.iris_r, f.iris_n, f.limbus_r, f.limbus_n) = (f64::NAN, 0, f64::NAN, 0);
        }
        // The extended search's edge follows the pupil: EXT_NEAR_PX left of one found near it, all the way out when it
        // is lost near it (or a blob cut by x_min looked like an ellipse), slowly back while it is well inside x_min.
        let lost_near = self.prev_p.is_some_and(|q| q.cx - q.a - self.find_x_min < EXT_NEAR_PX);
        match p {
            Some(pp) if pp.cx - pp.a - self.find_x_min < EXT_NEAR_PX => {
                self.find_x_min = (pp.cx - pp.a - EXT_NEAR_PX).max(ext_lo).min(self.find_x_min);
            }
            Some(pp) if pp.cx - pp.a >= self.x_min + EXT_NEAR_PX => {
                self.find_x_min = (self.find_x_min + EXT_BACK_PX_S / fps).min(self.x_min);
            }
            Some(_) => {}
            None if lost_near || f.diag.left_refused => self.find_x_min = ext_lo.min(self.x_min),
            None => {}
        }
        if let Some(pp) = p {
            // The open level the box is held against switches with the side (`box_open_dim`): the recent box goes too.
            if self.prev_dim != f.diag.dim {
                self.small_box.clear();
            }
            self.prev_dim = f.diag.dim;
            self.prev = Some((pp.cx, pp.cy));
            self.prev_p = Some(pp);
            if !f.diag.fallback_partial {
                self.trusted_c = Some((pp.cx, pp.cy));
            }
            self.prev_p_t = t;
            // Not from a partial pupil of the fallback levels (feat::Diag::fallback_partial, under WHOLE_PUPIL_VIS of
            // its rays): those are taken where the usual levels see nothing, in a squint or a half-open eye, and come
            // out smaller (the part the lids leave). On the developer's 2026-11-19 wear test a 60 s held squint taught
            // the left eye's open pupil 13.7 px against 20.3 and its iris radius 37.9 against 45.6 when every fallback
            // pupil counted, and the size checks of the extended, dim-side and fallback searches (0.6-1.3 x the open
            // pupil) then expect that smaller pupil. Nor the iris radius and the open box levels below. A whole one
            // counts as the usual levels' do: where their pupil is partial on most frames, as the 2026-10-17 right eye
            // in its normal steps, the open eye's levels would otherwise be learnt from too few frames (a close step
            // missed for want of 30 box samples).
            if !box_bright && sampled && !f.diag.fallback_partial {
                self.a_open.push(pp.a, long_hz);
                self.inner_open.push(pp.inner, long_hz);
                if pp.vis >= PUPIL_MIN_VIS {
                    self.ba_open.push(pp.b / pp.a, long_hz);
                }
            }
        }
        // Not from the extended search: early in a wear the iris radius's median still jumps between modes (56 and 83 px
        // on the 2026-10-09 18:16 user calibration's left eye), the box is sized by it, and two edge pupils found at
        // 0.9 s flipped it half a second early, so the open eye's box level was learnt 12% brighter and the blink at
        // 3.6 s (Valve's openness 0 for 0.2 s) never read 1.3 x. Their own box and lids still use the radius in use.
        // Nor from the dim-side search: on a frame where the usual passes found nothing, its pupil can come out smaller
        // than the pupil (a dark core of it at the dim side's lower thresholds), and the iris fit from it with it (the
        // developer's 2026-10-09 18:16 user calibration: a box learnt 10 levels darker, and a 0.2 s close missed).
        // Nor from a partial pupil of the fallback levels (above).
        let iris_r = measured_iris_r(&f);
        if iris_r.is_finite() && sampled {
            self.r_est.push(iris_r, long_hz);
        }
        let limbus_r = measured_limbus_r(&f);
        if limbus_r.is_finite() && f.limbus_clear && sampled {
            self.limbus_est.push(limbus_r, long_hz);
        }
        if !self.t_first.is_finite() {
            self.t_first = t;
        }
        // Iris radius: the running estimate, but the history's for the first seconds of a wear.
        let r = match params.hist {
            Some(h) if h.r_px.is_finite() && (t - self.t_first < R_PRIOR_S || !r_ready) => h.r_px,
            _ if r_ready => self.r_est.value,
            _ if f.iris_r.is_finite() => f.iris_r,
            _ => 2.0 * f.pupil_a,
        };
        // A lower line pushed against its band's far edge, or found without the pupil more than LOWER_DROP_MAX below the
        // last one seen with the pupil, is no lower lid: that last one instead (none yet: no lower line on this frame).
        if !f.ok_pupil && f.lower_y > self.last_lower + LOWER_DROP_MAX * r {
            f.lower_edge = true;
        }
        if f.lower_edge {
            f.lower_y = self.last_lower;
        } else if f.ok_pupil && f.lower_y.is_finite() {
            self.last_lower = f.lower_y;
        }
        // Lid geometry in pixels (causal medians over MEDIAN_S, 5 frames at 90 fps); the outputs below are in iris
        // radii.
        let med_n = (frames_in(MEDIAN_S, fps, 3) | 1) as usize;
        // The widened-lid trial's skin line (WideLine; the usual line without it); the open-eye levels below learn
        // from the usual line's median either way
        let skin_y = if params.tune.wide_line {
            self.wide_line.line(&f, r, pitch, self.base.pitch_typ.value, self.base.levels().0, 1.0 / fps)
        } else {
            self.wide_line.clear();
            f.upper_skin_y
        };
        let skin_px = self.skin.push(f.pupil_cy - skin_y, med_n);
        let usual_px = if params.tune.wide_line { self.skin_usual.push(f.pupil_cy - f.upper_skin_y, med_n) } else { skin_px };
        let ap_px = self.ap.push(f.lower_y - f.upper_y, med_n);
        let lo_px = self.lo.push(f.lower_y - f.pupil_cy, med_n);
        let (skin, ap, lo) = (skin_px / r, ap_px / r, lo_px / r);
        let box_f = self.bx.push(f.box_mean, med_n);
        // The pupil's size is only taken from a pupil seen whole: most rays reach its edge, its roundness is the
        // usual one for this camera angle (a lid cutting into it flattens the fit), and not while the lids are
        // still opening after a blink (300 ms). Otherwise the last good value is kept.
        let roundness_ok = self.ba_open.len() < 30 || (f.pupil_b / f.pupil_a - self.ba_open.value).abs() <= PUPIL_MAX_BA_DEV;
        let settled = self.since_closed > frames_in(PUPIL_SETTLE_S, fps, 1);
        // Not a partial pupil of the fallback levels (feat::WHOLE_PUPIL_VIS): kept for the lids and the box only.
        let pupil_whole =
            f.ok_pupil && !f.diag.fallback_partial && f.pupil_vis >= PUPIL_MIN_VIS && roundness_ok && settled;
        let pd = self.pd.push(if pupil_whole { 2.0 * f.pupil_a / r } else { f64::NAN }, med_n);
        self.nopupil = if f.ok_pupil { 0 } else { self.nopupil + 1 };
        if f.ok_pupil && std::mem::take(&mut self.lens_pending) {
            // The first pupil after the lens edge was learnt again for want of it: the edge once more, from here on,
            // so it comes from the eye's frames only (not from those of the empty HMD before)
            self.restart_lens();
        }
        self.refs_vote(f.ok_pupil || f.diag.gated, refused, frames_in(LENS_REFS_RUN_S, fps, 2) as usize);
        if self.nopupil >= frames_in(PRIOR_RESET_S, fps, 2) && self.prev.is_some() {
            // prev_p stays: the lids and the box are still measured where the pupil last was.
            self.prev = None;
            f.diag.prior_reset = true;
        }
        if f.ok_pupil && sampled && !f.diag.fallback_partial {
            if self.prev_dim {
                self.box_open_dim.push(box_f, long_hz);
            } else {
                self.box_open.push(box_f, long_hz);
                // Half box_open's span of the eye's pupils since the edge was learnt again: its median is theirs, and
                // what it refuses from here on is refused by the eye's own references. Only its own samples count, not
                // box_open_dim's: the refusing gate measures the box against box_open alone (`box_bright`), and the
                // closed rule uses it whenever the last pupil was not the dim side's, so samples of the dim side would
                // end the wait with box_open still holding what was learnt before (as from an empty HMD's spot).
                // An eye whose pupils all come from the dim side keeps waiting; only refusals that say the references
                // are wrong (`RefusedFor::refs_wrong`) can then start them over.
                self.lens_refs_fresh += 1;
                if self.lens_refs_pending && f64::from(self.lens_refs_fresh) >= BOX_OPEN_S / 2.0 * long_hz {
                    self.lens_refs_pending = false;
                }
            }
        }
        // The open level the box is held against: the dim side's while the last pupil came from there (`box_open_dim`).
        let open_ref = if self.prev_dim && self.box_open_dim.len() >= 30 { &self.box_open_dim } else { &self.box_open };
        let open_level = self.levels.unlevel(open_ref.value);
        // With `small_pupil`, the open eye's recent box while its pupil is small (SMALL_BOX_S; only frames without the
        // pupil can read closed, the others show what the line is).
        if small_pupil {
            while self.small_box.front().is_some_and(|x| t - x.0 > SMALL_BOX_S) {
                self.small_box.pop_front();
            }
            // Not from the dim-side search: its pupil can come out smaller (a dark core of it), in any light.
            if pupil_whole && !f.diag.dim && box_f.is_finite() {
                self.small_box.push_back((t, box_f, f.pupil_a));
            }
        }
        let mut rule_line = 1.3 * open_level;
        if small_pupil && !self.small_box.is_empty() && self.a_open.len() >= 30 {
            let a = vision::median(&mut self.small_box.iter().map(|x| x.2).collect::<Vec<_>>());
            if a < SMALL_BOX_SIZE * self.a_open.value {
                let recent = vision::median(&mut self.small_box.iter().map(|x| x.1).collect::<Vec<_>>());
                let recent = self.levels.unlevel(recent);
                rule_line = rule_line.max(recent.min(SMALL_BOX_MAX * open_level) + SMALL_BOX_MARGIN * open_level);
            }
        }

        // Closed: lid skin covers the box (brighter than the open-eye level) and no pupil for CLOSED_NO_PUPIL_S (3
        // frames at 90 fps).
        // Not while the pupil is lost at the window's (temporal) edge with the lids still apart (EDGE_LOST_PX).
        let no_pupil_long = self.nopupil >= frames_in(CLOSED_NO_PUPIL_S, fps, 2);
        let edge_gap = self.prev_p.map_or(f64::NAN, |q| q.cx - q.a - self.x_min);
        let edge_held = params.tune.edge_hold && !f.ok_pupil && edge_gap < EDGE_LOST_PX && ap >= EDGE_OPEN_AP;
        let closed = open_ref.len() >= 30
            && self.levels.unlevel(box_f) > rule_line
            && no_pupil_long
            && !edge_held;
        self.since_closed = if closed { 0 } else { self.since_closed.saturating_add(1) };
        // (held, not counted, while the eye reads closed: eyes shut for minutes never learn the edge again)
        self.lens_nopupil = match (f.ok_pupil, closed) {
            (true, _) => 0,
            (false, true) => self.lens_nopupil,
            (false, false) => self.lens_nopupil.saturating_add(1),
        };
        self.lens_any = if f.ok_pupil { 0 } else { self.lens_any.saturating_add(1) };
        // Wide and squint are 0 on a closed frame and for HOLD_S after it.
        let hold = self.since_closed <= frames_in(HOLD_S, fps, 1);

        // Downward glance: the pitch fell by GAZE_DROP_DEG within the last GAZE_DROP_WINDOW.
        if pitch.is_finite() {
            self.pitch_recent.push_back((t, pitch));
            while self.pitch_recent.front().is_some_and(|x| t - x.0 > GAZE_DROP_WINDOW) {
                self.pitch_recent.pop_front();
            }
            let top = self.pitch_recent.iter().map(|x| x.1).fold(f64::NEG_INFINITY, f64::max);
            if params.tune.gaze_drop && top - pitch > GAZE_DROP_DEG {
                self.gaze_hold_until = t + GAZE_DROP_HOLD;
            }
        }
        let gaze_hold = t < self.gaze_hold_until;

        // Levels: the auto baseline (px) and the history's step and gap (iris radii) at the current radius.
        let user = params.user.unwrap_or_default();
        let (step_r, gap_r, cal_q) = levels(params);
        let (step_px, gap_px) = (step_r * r, gap_r * r);
        // (the open-eye levels are learnt from neither a partial pupil of the fallback levels: the lids measured around
        // part of a pupil read the skin line high; its own lids, squint and openness below are measured as usual)
        let open_seen = f.ok_pupil && !f.diag.fallback_partial && !closed && usual_px.is_finite();
        if open_seen && pitch.is_finite() && sampled {
            self.base.pitch_typ.push(pitch, long_hz);
        }
        let p_typ = self.base.pitch_typ.value;
        let usable = open_seen && (!pitch.is_finite() || (p_typ.is_finite() && (pitch - p_typ).abs() < PITCH_GATE));
        if usable && !self.base.ready {
            self.base.warm(usual_px, ap_px, 0.01 * r, 1.0 / fps);
        } else if usable {
            // A relearn's warm-up, if one runs (the levels below stay in use until it is ready)
            self.base.warm_next(usual_px, ap_px, 0.01 * r, 1.0 / fps);
            if params.tune.track && step_px > 0.0 {
                // One frame's share of the time constant.
                let k = 1.0 / (TRACK_TAU_S * fps);
                self.base.b += (usual_px - self.base.b).clamp(-0.5 * step_px, 0.5 * step_px) * k;
                let k_ap = 1.0 / (TRACK_AP_TAU_S * fps);
                if self.last_wide < TRACK_AP_MAX
                    && self.last_sq < TRACK_AP_MAX
                    && ap_px.is_finite()
                    && self.base.ap_n.is_finite()
                {
                    self.base.ap_n += (ap_px - self.base.ap_n).clamp(-0.25 * gap_px, 0.25 * gap_px) * k_ap;
                }
            }
        }
        self.base.tick(1.0 / fps);
        let ready = self.base.ready;
        let (b_px, ap_n_px) = self.base.levels();

        let tune = params.tune;
        // Not widened on a partial pupil of the fallback levels (feat::Diag::fallback_partial): the lids measured around
        // part of a pupil, where no pass found a whole one, read the skin line high (seen as false widening on a
        // second tester's look-right steps; a widened eye shows its pupil whole)
        let wide = if hold || !ready || gaze_hold || f.diag.fallback_partial {
            0.0
        } else if skin_px.is_finite() && step_px > 0.0 {
            clamp01((skin_px - (b_px + tune.wide_start * step_px)) / (tune.wide_width * step_px))
        } else {
            self.last_wide
        };
        let wide = if wide.is_finite() { wide } else { 0.0 };
        self.last_wide = wide;
        let wide = self.wide_gate.step(wide, frames_in(WIDE_ON_S, fps, 2));

        // Squint and openness from the pitch-corrected aperture (the user's curve is in iris radii).
        let p0 = if p_typ.is_finite() { p_typ } else { DEFAULT_PITCH_N };
        let apc = if pitch.is_finite() { ap_px + user.pitch_drop(pitch, p0) * r } else { ap_px };
        let ap_cl_px = ap_n_px - gap_px;
        // The calibrated depth within the limits the calibration puts on f_sq (F_SQ_MAX, F_SQ_MIN), here against the
        // gap in use: a wear's gap 0.6..1.5 x the history's would otherwise put the squint's full depth anywhere from
        // 0.09 to 2.25 gaps below open. max/min, not clamp: before the iris radius is known (no history, no pupil yet)
        // r, and with it the gap, is NaN, and clamp would panic; max/min keep it NaN (they only drop a NaN limit when the
        // other side is a number), and the squint keeps its last value as before.
        let ap_sq = match user.sq_depth {
            Some(d) => ap_n_px - (d * r).max((1.0 - F_SQ_MAX) * gap_px).min((1.0 - F_SQ_MIN) * gap_px),
            None => ap_cl_px + user.f_sq * (ap_n_px - ap_cl_px),
        };
        // Without a user calibration (squint depth, pitch curve) the aperture alone is not trusted: no squint, and the
        // lid only closes when the eye is closed. Nothing either before the open level is known.
        let user_cal = params.user.is_some() && ready;
        let squint = if hold || !user_cal {
            0.0
        } else if apc.is_finite() && ap_n_px > ap_sq {
            clamp01((ap_n_px - apc) / (ap_n_px - ap_sq))
        } else if !f.ok_pupil {
            // Lids not measured and no pupil, but not closed: lashes over the pupil, as in a squint.
            1.0
        } else {
            self.last_sq
        };
        let squint = if squint.is_finite() { squint } else { 0.0 };
        self.last_sq = squint;

        let open = if !user_cal {
            1.0
        } else if apc.is_finite() && ap_n_px > ap_cl_px {
            clamp01((apc - ap_cl_px) / (ap_n_px - ap_cl_px))
        } else {
            self.last_open
        };
        let open = if open.is_finite() { open } else { 1.0 };
        self.last_open = open;
        let eye_lid = if closed { 0.0 } else { 0.75 * open + 0.25 * wide };
        // Held at the last open values, but never widened: the pupil is often lost just as the eye widens to look aside
        // (2026-10-09 18:17: the right eye held at 0.93 / widen 0.71 for 10 s of a right look).
        let (eye_lid, wide, squint) =
            if edge_held { (self.last_out.0.min(0.75), 0.0, self.last_out.2) } else { (eye_lid, wide, squint) };
        if !closed {
            self.last_out = (eye_lid, wide, squint);
        }

        // The pupil keeps its last whole-pupil value while closed, just after reopening, and while partly hidden.
        if pupil_whole && pd.is_finite() && !hold && !closed {
            self.last_pd = pd;
        }
        let pupil_ratio = self.last_pd;
        let pupil_dilation = clamp01((pupil_ratio - user.pd_min) / (user.pd_max - user.pd_min));
        let cal_q = if ready { cal_q } else { 0.3 };
        let (b_n, b_w) = if ready { (b_px / r, (b_px + step_px) / r) } else { (f64::NAN, f64::NAN) };

        // frameeyeosc's CAMERA_PUPIL_SEEN_WARMUP / CAMERA_WARMUP_CAP (src/main.rs) count an eye as open by its pupil
        // from these values (0.3 above, the eyelid quarters, the halving): change them together.
        let lids = f.upper_skin_y.is_finite() as u8 as f64 * 0.25 + f.lower_y.is_finite() as u8 as f64 * 0.25;
        // (a partial pupil of the fallback levels does not count: it is no pupil for the gaze, `Out::gaze_pupil`)
        let seen = if f.ok_pupil && !f.diag.fallback_partial {
            0.5 * f.pupil_vis
        } else if closed {
            0.5
        } else {
            0.0
        };
        let confidence = clamp01((seen + lids) * cal_q * if r_ready { 1.0 } else { 0.5 });
        // The lower-lid trial (`LowerLid`): only with its switch on, and without the switch nothing of it is kept.
        let (lower_raise, lower_lid, lower_ridge, lower_line) = if params.tune.lower_lid {
            let (cx, cy) = self.prev_p.map_or((f64::NAN, f64::NAN), |q| (q.cx, q.cy));
            let seen = self.prev_p.as_ref().filter(|_| f.ok_pupil);
            let ridge = self.ex.lower_ridge(cx, cy, r, seen, self.x_min, self.xmax);
            let rest_ok = f.ok_pupil && !closed && sampled;
            let lines = LowerLines { step: f.lower_y, ridge, cy, seen: f.ok_pupil };
            let lower = self.lower_lid.get_or_insert_with(LowerLid::new);
            let (raise, v, line) = lower.step(lines, r, rest_ok, closed, closed || hold, med_n, long_hz);
            (raise, v, ridge, line)
        } else {
            self.lower_lid = None;
            (f64::NAN, f64::NAN, f64::NAN, f64::NAN)
        };
        let valid = r.is_finite() && (f.ok_pupil || closed || f.upper_skin_y.is_finite());
        // The eyelid veto: it only changes what goes out, never the engine's state above (nor validity and confidence).
        let veto = if params.tune.lid_veto {
            self.veto.step(img, eye_lid, closed)
        } else {
            self.veto.reset();
            crate::veto::Step::default()
        };
        let (closed, eye_lid, squint) =
            if veto.on { (false, eye_lid.max(crate::veto::FLOOR), 0.0) } else { (closed, eye_lid, squint) };
        Out {
            f,
            valid,
            closed,
            eye_lid,
            eye_wide: wide,
            eye_squint: squint,
            pupil_ratio,
            pupil_mm: pupil_ratio * R_MM,
            pupil_dilation,
            confidence,
            skin_up: skin,
            skin_lift: if (f.upper_skin_y - skin_y).is_finite() { f.upper_skin_y - skin_y } else { 0.0 },
            skin_usual: usual_px / r,
            aperture: ap,
            lower: lo,
            box_f,
            r,
            limbus_ref: self.ex.limbus_ref.unwrap_or(f64::NAN),
            pitch,
            xmax: self.xmax,
            x_min: self.x_min,
            search_x_min,
            edge_gap,
            edge_held,
            b_n,
            b_w,
            box_ratio: self.levels.unlevel(box_f) / open_level,
            box_rule_ratio: 1.3 * self.levels.unlevel(box_f) / rule_line,
            small_kept: small_kept_out,
            dropped,
            veto,
            ref_cy: self.prev_p.map_or(f64::NAN, |q| q.cy),
            lower_raise,
            lower_lid,
            lower_ridge,
            lower_line,
        }
    }

    /// Development only, for `--replay`'s `--drop-pupil`: drop the pupil the next frame finds, as if none was seen.
    /// Not for live use (nothing on ctl.sock or in the settings may call it).
    #[doc(hidden)]
    pub fn drop_next_pupil(&mut self) {
        self.drop_next = true;
    }
}

impl EyeEngine {
    /// A calibration's sample of the frame `process_open` just returned `o` for: `Sample::from_out`, and on normal
    /// and widen frames with the pupil the second, higher search for a widened upper lid (`widen_fit`), on the same
    /// frame (only during a calibration: live never runs it).
    pub fn calib_sample(&mut self, label: Label, o: &Out, t: f64) -> Sample {
        let mut s = Sample::from_out(label, o, t);
        if !o.f.ok_pupil && self.prev_p.is_some() {
            s.anchor_t = self.prev_p_t;
        }
        if matches!(label, Label::Normal | Label::Widen)
            && o.f.ok_pupil
            && let Some(p) = self.prev_p
            && let Some((y, frac)) = self.ex.upper_high(&p, self.xmax)
        {
            (s.skin2, s.frac2) = ((p.cy - y) / o.r, frac);
        }
        s
    }
}

// ------------------------------------------------------------------------------------------------- calibration

/// One labelled frame collected during a calibration (or a recording with bright/dark steps).
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub label: Label,
    pub ok: bool,
    /// Normalised by `r` (the radius in use for that frame).
    pub skin: f64,
    pub ap: f64,
    pub pd: f64,
    pub pitch: f64,
    pub lower_px: f64,
    pub r: f64,
    /// This frame's own iris radius fit (NaN unless the pupil and 4+ limbus points were found).
    pub iris_r: f64,
    /// Frame time (camera clock, s).
    pub t: f64,
    /// What the pupil search saw.
    pub seen: Seen,
    /// This frame's own upper lid line: its inlier share (NaN without one), and whether it was pushed against its
    /// band's edge (feat::LID_EDGE_SHARE: then `skin` and `ap` are NaN, the frame has no line).
    pub frac: f64,
    pub edge: bool,
    /// The second, higher search for a widened lid (feat::HIGH_BAND; normal and widen frames with the pupil, see
    /// `widen_fit`): its skin line (normalised by `r`, as `skin`, this frame alone) and inlier share; NaN when it
    /// did not run or found nothing.
    pub skin2: f64,
    pub frac2: f64,
    /// When the pupil the lids were measured at was seen (camera clock, s): this frame's time when it has the pupil,
    /// else the last frame's with it (NaN: none yet). A look down after a look up whose pupil was not caught on the way
    /// down has its lids measured where the eye looked up (`look_down_fresh`).
    pub anchor_t: f64,
}

/// Why a frame has no pupil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// It has one.
    None,
    /// No dark blob passed the size and shape tests (`Seen::rejected` says what the dropped ones failed).
    NoBlob,
    /// Blobs were found, but none gave a pupil's edge all round.
    Refine,
    /// A pupil was found while the iris box was as bright as lid skin and it did not look like the open pupil.
    Gated,
}

impl Miss {
    pub fn name(self) -> &'static str {
        match self {
            Miss::None => "",
            Miss::NoBlob => "no_blob",
            Miss::Refine => "refine",
            Miss::Gated => "gated",
        }
    }
}

/// What the pupil search saw in a calibration frame (calib_result.json's diag and calib_samples.csv).
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// Pupil centre, px (upright image; NaN without one).
    pub cx: f64,
    pub cy: f64,
    /// The search window's left edge and the lens edge.
    pub x_min: f64,
    pub xmax: f64,
    /// The search window's median minus its dark level.
    pub contrast: f64,
    pub miss: Miss,
    /// feat::REJ_* bits of the blobs that were dropped.
    pub rejected: u8,
    /// The pupil came from a blob cut by the window's left edge.
    pub left_edge: bool,
    /// The search ran a second time without its prior.
    pub retried: bool,
    /// The engine forgot its prior on this frame.
    pub prior_reset: bool,
}

impl Default for Seen {
    fn default() -> Self {
        let n = f64::NAN;
        Self { cx: n, cy: n, x_min: n, xmax: n, contrast: n, miss: Miss::None, rejected: 0, left_edge: false, retried: false, prior_reset: false }
    }
}

impl Seen {
    pub fn of(o: &Out) -> Self {
        let d = &o.f.diag;
        let miss = if o.f.ok_pupil {
            Miss::None
        } else if d.gated {
            Miss::Gated
        } else if d.candidates == 0 {
            Miss::NoBlob
        } else {
            Miss::Refine
        };
        Self {
            cx: o.f.pupil_cx,
            cy: o.f.pupil_cy,
            x_min: o.x_min,
            xmax: o.xmax,
            contrast: d.p50 - d.lo,
            miss,
            rejected: d.rejected,
            left_edge: d.left_edge,
            retried: d.retried,
            prior_reset: d.prior_reset,
        }
    }
}

impl Sample {
    /// The same sample in units of radius `r`.
    fn rescaled(&self, r: f64) -> Sample {
        let k = self.r / r;
        Sample { skin: self.skin * k, ap: self.ap * k, pd: self.pd * k, skin2: self.skin2 * k, r, ..*self }
    }
}

/// The radius a calibration uses: the median per-frame iris fit over the given labels, else the radius in use.
fn calib_radius(s: &[Sample], labels: &[Label]) -> f64 {
    let (r, n) = med_of(s, |x| (labels.contains(&x.label) && x.ok).then_some(x.iris_r));
    if n >= 20 { r } else { med_of(s, |x| Some(x.r)).0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    LeadIn,
    Normal,
    Widen,
    Close,
    Squint,
    LookUp,
    LookDown,
    Bright,
    Dark,
    Other,
}

impl Label {
    pub fn parse(s: &str) -> Label {
        match s {
            "lead_in" => Label::LeadIn,
            "normal" => Label::Normal,
            "widen" => Label::Widen,
            "close" => Label::Close,
            "squint" => Label::Squint,
            "look_up" => Label::LookUp,
            "look_down" => Label::LookDown,
            "bright" => Label::Bright,
            "dark" => Label::Dark,
            _ => Label::Other,
        }
    }
}

impl Sample {
    pub fn from_out(label: Label, o: &Out, t: f64) -> Self {
        // A frame whose upper lid line was pushed against its band's edge is left out (its 5-frame medians may still
        // have a value from the frames around it). The skin line is the usual one (`Out::skin_usual`): while the
        // widened-lid trial is a trial, a calibration made with it on stores what one made with it off would.
        let edge = o.f.upper_edge;
        // A partial pupil of the fallback levels (feat::Diag::fallback_partial) counts for the lids, as live, but gives
        // no pupil size or iris radius
        let whole = o.f.ok_pupil && !o.f.diag.fallback_partial;
        Sample {
            label,
            ok: o.f.ok_pupil,
            skin: if edge { f64::NAN } else { o.skin_usual },
            ap: if edge { f64::NAN } else { o.aperture },
            pd: if whole { 2.0 * o.f.pupil_a / o.r } else { f64::NAN },
            pitch: o.pitch,
            lower_px: o.f.lower_y,
            r: o.r,
            iris_r: if whole && o.f.iris_n >= 4 { o.f.iris_r } else { f64::NAN },
            t,
            seen: Seen::of(o),
            frac: o.f.upper_frac,
            edge,
            skin2: f64::NAN,
            frac2: f64::NAN,
            anchor_t: if o.f.ok_pupil { t } else { f64::NAN },
        }
    }
}

fn med_of(s: &[Sample], pick: impl Fn(&Sample) -> Option<f64>) -> (f64, usize) {
    let mut v: Vec<f64> = s.iter().filter_map(pick).filter(|x| x.is_finite()).collect();
    let n = v.len();
    (vision::median(&mut v), n)
}

/// Calibration problems of one eye: the text that follows "左目" / "右目" / "両目".
pub const MSG_PUPIL: &str = "の瞳がうまく見えなかった（HMD のかぶり方を直して、もう一度）";
pub const MSG_LID_LINE: &str = "の上まぶたの線が見つからなかった（HMD のかぶり方を直して、もう一度）";
pub const MSG_LIDS: &str = "のまぶたの線が見つからなかった（HMD のかぶり方を直して、もう一度）";
pub const MSG_CLOSE: &str = "を閉じたのが検出できなかった（もう一度、しっかり閉じてね）";
pub const MSG_SQUINT_MISSING: &str = "の細めが測れなかった（もう一度）";
pub const MSG_SQUINT_SHALLOW: &str = "の細めが浅かった（もう一度、しっかり細めてね）";
pub const MSG_SQUINT_DEEP: &str = "の細めが閉じたときより狭かった（もう一度、目を閉じずに細めてね）";
pub const MSG_LOOK_DOWN: &str = ": 下を見ても目の開きが変わっていない（もう一度、しっかり下を見てね）";
pub const MSG_LOWER_UP: &str = ": 下を見たら下まぶたが上に動いた（検出の失敗かも。もう一度）";
/// Too few look-down frames measured at a pupil seen looking down (`look_down_fresh`).
pub const MSG_LOOK_DOWN_UNSEEN: &str = ": 下を見ているあいだ瞳が見えなかった（もう一度、下を見てね）";
/// Valve's gaze was missing (not one eye's problem).
pub const MSG_NO_GAZE: &str = "視線の向き（Valve）が取れなかった。frameeyeosc が動いているか確かめて、もう一度";
/// A wear calibration that went through without the widen on an eye.
pub const NOTE_WIDEN: &str = "見開きは取れなかったので、いつもの幅を使うよ";
/// A user calibration that went through with the standard look-down correction on an eye (after "左目は" / "右目は" /
/// "両目とも").
pub const NOTE_LOOK_DOWN_DEFAULT: &str = "下を見たときの補正を標準の値にしたよ";
/// ...with the previous user calibration's look-down correction kept on an eye (it had a measured one).
pub const NOTE_LOOK_DOWN_PREVIOUS: &str = "下を見たときの補正を前の値のままにしたよ";
/// A user calibration that went through with the previous user calibration's squint on an eye whose squint was
/// measured deeper than the closed eye (`UserEye::squint_deep`; after "左目は" / "右目は" / "両目とも").
pub const NOTE_SQUINT_PREVIOUS: &str = "細めが強すぎて閉じた目と区別できなかったので、細めは前の値を使うよ";
/// ...with the standard squint on it (no measured squint before).
pub const NOTE_SQUINT_DEFAULT: &str = "細めが強すぎて閉じた目と区別できなかったので、細めは標準の値にしたよ";

/// One eye's calibration problem: its text (MSG_*) and details, the eye's own value and what is needed (either may
/// be empty).
#[derive(Clone, Debug, PartialEq)]
pub struct EyeIssue {
    pub text: &'static str,
    pub value: String,
    pub need: String,
}

impl EyeIssue {
    fn new(text: &'static str, value: String, need: &str) -> Self {
        Self { text, value, need: need.to_string() }
    }

    /// "[value、need]", "[value]" or "".
    fn details(&self) -> String {
        bracket(&self.value, &self.need)
    }

    /// The message for one eye (0 = left).
    pub fn message(&self, eye: usize) -> String {
        format!("{}{}{}", ["左目", "右目"][eye], self.text, self.details())
    }
}

fn bracket(value: &str, need: &str) -> String {
    match (value.is_empty(), need.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("[{value}]"),
        (true, false) => format!("[{need}]"),
        (false, false) => format!("[{value}、{need}]"),
    }
}

/// The message for the eyes' problems (at most one each): "両目…[左 a・右 b、need]" when both have the same one, else
/// one message per eye joined with "。" (left first).
pub fn eyes_message(issues: &[Option<EyeIssue>; 2]) -> String {
    match issues {
        [Some(l), Some(r)] if l.text == r.text && l.need == r.need => {
            let value = if l.value.is_empty() { String::new() } else { format!("左 {}・右 {}", l.value, r.value) };
            format!("両目{}{}", l.text, bracket(&value, &l.need))
        }
        _ => issues.iter().enumerate().filter_map(|(e, i)| Some(i.as_ref()?.message(e))).collect::<Vec<_>>().join("。"),
    }
}

/// Why one eye's wear calibration did not go through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WearFail {
    /// Too few normal frames with the pupil: (frames with it, normal frames, frames needed).
    Pupil { seen: usize, frames: usize, need: usize },
    /// The pupil was seen, but too few of those frames had the upper lid's skin line: (frames with both, normal
    /// frames, frames needed).
    LidLine { seen: usize, frames: usize, need: usize },
    /// The closed eye was not caught.
    Close,
}

impl WearFail {
    pub fn issue(&self) -> EyeIssue {
        match *self {
            WearFail::Pupil { seen, frames, need } => EyeIssue::new(MSG_PUPIL, format!("{seen}/{frames}"), &format!("{need} 必要")),
            WearFail::LidLine { seen, frames, need } => {
                EyeIssue::new(MSG_LID_LINE, format!("{seen}/{frames}"), &format!("{need} 必要"))
            }
            WearFail::Close => EyeIssue::new(MSG_CLOSE, String::new(), ""),
        }
    }

    /// What went wrong, for the note in a calibration that went through with the other eye.
    fn reason(&self) -> &'static str {
        match self {
            WearFail::Pupil { .. } => "瞳がうまく見えなかった",
            WearFail::LidLine { .. } => "上まぶたの線が見つからなかった",
            WearFail::Close => "閉じたのが検出できなかった",
        }
    }
}

/// One eye's wear calibration: its levels and whether its widen was measured (else it has `fallback_step`), or why
/// it failed.
pub type EyeWear = Result<(WearParams, bool), WearFail>;

/// Levels from normal / widen / close frames, each eye on its own. An eye needs the pupil (and the upper lid's skin
/// line) in NEED_NORMAL of its normal frames and its closed level; an eye whose widen was not caught gets
/// `fallback_step` (iris radii) as its widen step instead of failing.
pub fn fit_wear_eyes(samples: &[Vec<Sample>; 2], fallback_step: [f64; 2]) -> [EyeWear; 2] {
    [0, 1].map(|e| {
        let s = &samples[e];
        let need = WearNeeds::of(s);
        // One radius for the whole calibration (as the prototype's block calibration does): the running estimate
        // may still be settling while the steps are recorded.
        let r_px = calib_radius(s, &[Label::Normal, Label::Widen]);
        let s: Vec<Sample> = s.iter().map(|x| x.rescaled(r_px)).collect();
        let s = &s;
        let is = |l: Label| move |x: &Sample| x.label == l;
        let normal: Vec<Sample> = s.iter().copied().filter(is(Label::Normal)).collect();
        let close: Vec<Sample> = s.iter().copied().filter(is(Label::Close)).collect();
        let n_pupil = normal.iter().filter(|x| x.ok).count();
        let (b_n, nn) = med_of(&normal, |x| x.ok.then_some(x.skin));
        let wf = widen_fit(s, b_n, need.widen);
        let (b_w, nw) = (wf.b_w, wf.n);
        let (ap_n, _) = med_of(&normal, |x| x.ok.then_some(x.ap));
        let (ap_cl, nc) = med_of(&close, |x| Some(x.ap));
        if n_pupil < need.normal {
            return Err(WearFail::Pupil { seen: n_pupil, frames: normal.len(), need: need.normal });
        }
        if nn < need.normal {
            return Err(WearFail::LidLine { seen: nn, frames: normal.len(), need: need.normal });
        }
        let widen_ok = nw >= need.widen && b_w - b_n >= MIN_WIDEN_STEP && b_w - b_n <= MAX_WIDEN_STEP;
        let b_w = if widen_ok { b_w } else { b_n + fallback_step[e] };
        if nc < need.close || ap_n - ap_cl < MIN_OPEN_GAP || (ap_n - ap_cl).is_nan() {
            return Err(WearFail::Close);
        }
        let (pitch_n, _) = med_of(&normal, |x| Some(x.pitch));
        let (lower_px, _) = med_of(&normal, |x| x.ok.then_some(x.lower_px));
        Ok((WearParams { r_px, b_n, b_w, ap_n, ap_cl, pitch_n, lower_px }, widen_ok))
    })
}

/// The message for a wear calibration whose eyes did not both go through (both eyes' problems).
pub fn wear_fail_message(eyes: &[EyeWear; 2]) -> String {
    eyes_message(&[0, 1].map(|e| eyes[e].as_ref().err().map(WearFail::issue)))
}

/// Both eyes' levels, or the reason (both eyes' problems) to redo it. Also returns whether the widen step was
/// measured on both eyes (only then does it belong in the history).
pub fn fit_wear(samples: &[Vec<Sample>; 2], fallback_step: [f64; 2]) -> Result<([WearParams; 2], bool), String> {
    match fit_wear_eyes(samples, fallback_step) {
        [Ok((l, ml)), Ok((r, mr))] => Ok(([l, r], ml && mr)),
        eyes => Err(with_rate_note(wear_fail_message(&eyes), samples)),
    }
}

/// Levels for an eye whose wear calibration failed and that has no earlier ones: the other eye's (in iris radii),
/// with the history's widen step and open gap (else the defaults) and its own iris radius (the history's, else the
/// one in use during the calibration, else the other eye's). EyeWide and the lids start from these and follow the
/// wearer from there.
pub fn provisional_wear(own: &[Sample], other: &WearParams, hist: Option<History>) -> WearParams {
    let own_r = calib_radius(own, &[Label::Normal, Label::Widen]);
    let r_px = [hist.map_or(f64::NAN, |h| h.r_px), own_r].into_iter().find(|r| r.is_finite() && *r > 0.0).unwrap_or(other.r_px);
    let step = hist.map(|h| h.step).filter(|v| v.is_finite()).unwrap_or(DEFAULT_WIDEN_STEP);
    let gap = hist.map(|h| h.gap).filter(|v| v.is_finite()).unwrap_or(DEFAULT_OPEN_GAP);
    WearParams { r_px, b_w: other.b_n + step, ap_cl: other.ap_n - gap, lower_px: f64::NAN, ..*other }
}

/// A wear calibration that went through, maybe with one eye failed.
#[derive(Clone, Debug, PartialEq)]
pub struct WearOutcome {
    pub wear: [WearParams; 2],
    /// The eyes that failed (at most one): they have their `previous` levels, or provisional ones.
    pub failed: [bool; 2],
    /// The widen step was measured on the eyes that went through.
    pub widen_measured: bool,
    pub message: String,
}

impl WearOutcome {
    /// Its sizes belong in the history: both eyes went through and measured the widen.
    pub fn for_history(&self) -> bool {
        self.widen_measured && self.failed == [false, false]
    }

    /// "L", "R" or "".
    pub fn failed_eye(&self) -> &'static str {
        match self.failed {
            [true, _] => "L",
            [_, true] => "R",
            _ => "",
        }
    }
}

/// A wear calibration with one eye allowed to fail (like a widen that was not caught): the eye that went through
/// gets its new levels, the failed one its `previous` ones (the last wear calibration's, if they were measured on
/// that eye: `CalibFile::measured_wear`), or without those provisional ones (`provisional_wear`). Both eyes
/// failing is the reason to redo it.
pub fn fit_wear_settled(
    samples: &[Vec<Sample>; 2],
    fallback_step: [f64; 2],
    previous: [Option<WearParams>; 2],
    hist: Option<[History; 2]>,
) -> Result<WearOutcome, String> {
    let eyes = fit_wear_eyes(samples, fallback_step);
    let ok = [0, 1].map(|e| eyes[e].as_ref().ok().copied());
    if ok == [None, None] {
        return Err(with_rate_note(wear_fail_message(&eyes), samples));
    }
    let wear = [0, 1].map(|e| match (ok[e], ok[1 - e]) {
        (Some((w, _)), _) => w,
        (None, Some((other, _))) => previous[e].unwrap_or_else(|| provisional_wear(&samples[e], &other, hist.map(|h| h[e]))),
        (None, None) => unreachable!("both eyes failing returned above"),
    });
    Ok(WearOutcome {
        wear,
        failed: ok.map(|x| x.is_none()),
        widen_measured: ok.iter().flatten().all(|x| x.1),
        message: wear_ok_message(&eyes, previous.map(|p| p.is_some())),
    })
}

/// The message of a wear calibration that went through: notes for an eye that failed (it uses its `previous`
/// values, or provisional ones) and for a widen not caught on an eye that passed; that eye's details at the end.
pub fn wear_ok_message(eyes: &[EyeWear; 2], previous: [bool; 2]) -> String {
    let mut notes = Vec::new();
    let mut details = String::new();
    for (e, x) in eyes.iter().enumerate() {
        if let Err(f) = x {
            let src = if previous[e] { "前の値" } else { "仮の値" };
            notes.push(format!("{}目は{}ので、{src}を使うよ", ["左", "右"][e], f.reason()));
            details = f.issue().details();
        }
    }
    if eyes.iter().any(|x| matches!(x, Ok((_, false)))) {
        notes.push(NOTE_WIDEN.to_string());
    }
    if notes.is_empty() { "校正できた（かぶり）".to_string() } else { format!("校正できた（{}）{details}", notes.join("。")) }
}

/// Pitch curve and squint depth (needs this wear's levels), with the sanity checks; pupil range kept from `old`.
/// With `strict` false the checks only produce warnings (for offline evaluation). Both eyes are checked before it
/// fails, and the message names both when both have a problem.
pub fn fit_user(
    samples: &[Vec<Sample>; 2],
    wear: &[WearParams; 2],
    old: Option<[UserParams; 2]>,
    strict: bool,
) -> Result<([UserParams; 2], Vec<String>), String> {
    fit_user_checked(samples, wear, old, strict).map_err(|m| with_rate_note(m, samples))
}

/// One eye's part of a user calibration.
#[derive(Clone, Debug)]
struct UserEye {
    /// Its values: the pitch curve measured, or UserParams' defaults when the curve could not be fitted (`f_sq` is
    /// this calibration's whenever the squint step was measured).
    params: UserParams,
    /// How much the aperture changed looking down and squinting (iris radii), for the left/right check.
    delta: (f64, f64),
    /// Its first problem (the one fit_user names), if any.
    issue: Option<EyeIssue>,
    /// Its look-down part (the pitch curve) failed: too few neutral frames with the lids, too few look-down frames
    /// measured at a pupil seen looking down, a look down that did not narrow the eye, a lower lid that moved up.
    look_down_failed: bool,
    /// Its squint was measured deeper than the closed eye by more than half the gap (`F_SQ_MIN`): squeezed shut, the
    /// lids' lines come out closer together than on the relaxed closed eye (issue 54: -0.63 replayed, -2.66 and
    /// -3.12 live, the eye read closed through the step). `fit_user_settled` gives it the previous or the standard
    /// squint.
    squint_deep: bool,
    /// Every problem it has is one `fit_user_settled` lets through (the look-down part's, the deep squint).
    settles: bool,
}

/// A squint depth (`UserParams::f_sq`) at or above this is too shallow to tell from the open eye.
pub const F_SQ_MAX: f64 = 0.85;
/// A squint depth below this is deeper than the closed level by more than half the open gap: live, the squint
/// would only reach 1 / (1 - f_sq) < 0.67 by the time the eye reads closed (with `UserParams::sq_depth`, gap /
/// sq_depth against the gap in use, which live keeps within these same limits). The user calibrations that passed
/// (2026-10-04..14) went down to -0.25 (the closed level of the wear calibration a little high); the ones below this
/// were -0.78 and, replayed from recordings, -0.88 and -1.47.
pub const F_SQ_MIN: f64 = -0.5;

/// What is wrong with a measured squint depth: too shallow (or not measured), or deeper than the closed eye.
fn squint_depth_issue(f_sq: f64) -> Option<EyeIssue> {
    if f_sq >= F_SQ_MAX || f_sq.is_nan() {
        Some(EyeIssue::new(MSG_SQUINT_SHALLOW, format!("f_sq {f_sq:.2}"), ""))
    } else if f_sq < F_SQ_MIN {
        Some(EyeIssue::new(MSG_SQUINT_DEEP, format!("f_sq {f_sq:.2}"), ""))
    } else {
        None
    }
}

/// The squint step's problem for one eye: too few frames, or its depth (`squint_depth_issue`).
fn squint_issue(nsq: usize, need: usize, f_sq: f64) -> Option<EyeIssue> {
    if nsq < need { Some(EyeIssue::new(MSG_SQUINT_MISSING, String::new(), "")) } else { squint_depth_issue(f_sq) }
}

/// One eye's user calibration (eye `e`, for the warnings' names). Err for what is not one eye's problem (Valve's gaze
/// missing, a curve that cannot be fitted). With `strict` false the checks after the curve and the squint frames are
/// only warnings (added to `warnings`).
fn fit_user_eye(
    e: usize,
    s: &[Sample],
    w: &WearParams,
    keep: UserParams,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<UserEye, String> {
    let need = UserNeeds::of(s);
    let s: Vec<Sample> = s.iter().map(|x| x.rescaled(w.r_px)).collect();
    let s = &s[..];
    let (ap_sq, nsq) = med_of(s, |x| (x.label == Label::Squint).then_some(x.ap));
    let f_sq = (ap_sq - w.ap_cl) / (w.ap_n - w.ap_cl);
    let sq_depth = Some(w.ap_n - ap_sq).filter(|d| d.is_finite());
    let squint_deep = nsq >= need.squint && f_sq < F_SQ_MIN;
    // Without the curve: the standard look-down correction (as with no user calibration), this squint.
    let standard = UserParams { f_sq, sq_depth, pd_min: keep.pd_min, pd_max: keep.pd_max, ..UserParams::default() };
    let pts: Vec<(f64, f64)> =
        s.iter().filter(|x| neutral(x.label) && x.ok && x.pitch.is_finite() && x.ap.is_finite()).map(|x| (x.pitch, x.ap)).collect();
    if pts.len() < need.points {
        let count = |f: &dyn Fn(&Sample) -> bool| s.iter().filter(|x| neutral(x.label) && f(x)).count();
        let (frames, gaze, pupil) = (count(&|_| true), count(&|x| x.pitch.is_finite()), count(&|x| x.ok));
        if gaze < need.points {
            return Err(MSG_NO_GAZE.into());
        }
        let need_text = format!("{} 必要", need.points);
        // The pupil not seen is not the look-down part's problem: the eye itself was not seen well.
        let (issue, lids) = if pupil < need.points {
            (EyeIssue::new(MSG_PUPIL, format!("{pupil}/{frames}"), &need_text), false)
        } else {
            (EyeIssue::new(MSG_LIDS, format!("{}/{frames}", pts.len()), &need_text), true)
        };
        let settles = lids && (squint_issue(nsq, need.squint, f_sq).is_none() || squint_deep);
        return Ok(UserEye {
            params: standard,
            delta: (f64::NAN, ap_sq - w.ap_n),
            issue: Some(issue),
            look_down_failed: lids,
            squint_deep,
            settles,
        });
    }
    let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
    let q = Quad::fit(&xs, &ys, &vec![true; xs.len()]).ok_or("視線と目の開きの関係が求められなかった（もう一度）")?;
    let (c2, c1, c0, m) = (q.c[0], q.c[1], q.c[2], q.xm);
    let pitch_c = [c0 - c1 * m + c2 * m * m, c1 - 2.0 * c2 * m, c2];
    let mut sorted = xs.clone();
    let (lo, hi) = (vision::percentile(&mut sorted, 1.0), vision::percentile(&mut sorted, 99.0));
    if nsq < need.squint {
        let issue = squint_issue(nsq, need.squint, f_sq);
        let settles = issue.is_none();
        return Ok(UserEye { params: standard, delta: (0.0, 0.0), issue, look_down_failed: false, squint_deep, settles });
    }
    // The look down from the frames whose lids were measured at a pupil seen looking down (`look_down_fresh`).
    let fresh = look_down_fresh(s);
    let (ap_down, nd) = med_of_picked(s, &fresh, |x| x.ap);
    let n_down = s.iter().filter(|x| x.label == Label::LookDown).count();
    let (lower_down, _) = med_of_picked(s, &fresh, |x| x.lower_px);
    // (the squint first: a problem after it is the look-down part's alone)
    let depth = squint_depth_issue(f_sq);
    let checks = [
        (depth.is_some(), depth.unwrap_or_else(|| EyeIssue::new(MSG_SQUINT_SHALLOW, String::new(), ""))),
        (
            nd < need.look_down,
            EyeIssue::new(MSG_LOOK_DOWN_UNSEEN, format!("{nd}/{n_down}"), &format!("{} 必要", need.look_down)),
        ),
        (
            nd >= need.look_down && ap_down > 0.95 * w.ap_n,
            EyeIssue::new(MSG_LOOK_DOWN, format!("{ap_down:.2} / 普段 {:.2}", w.ap_n), ""),
        ),
        (lower_down < w.lower_px, EyeIssue::new(MSG_LOWER_UP, format!("{lower_down:.1} px / 普段 {:.1} px", w.lower_px), "")),
    ];
    let mut issue = None;
    let (mut look_down_failed, mut settles) = (false, true);
    for (k, (bad, found)) in checks.into_iter().enumerate() {
        if !bad {
            continue;
        }
        look_down_failed |= k > 0;
        settles &= k > 0 || squint_deep;
        if !strict {
            warnings.push(found.message(e));
        } else if issue.is_none() {
            issue = Some(found);
        }
    }
    let params =
        UserParams { pitch_c, pitch_lo: lo, pitch_hi: hi, f_sq, pd_min: keep.pd_min, pd_max: keep.pd_max, sq_depth };
    Ok(UserEye { params, delta: (ap_down - w.ap_n, ap_sq - w.ap_n), issue, look_down_failed, squint_deep, settles })
}

/// Which samples are look-down frames whose lids were measured at a pupil seen in that look-down step (from its first
/// labelled frame on, STEP_DELAY into the step: in the step's first moments the eye may still be up). A frame without the pupil has its lids measured where the pupil
/// was last seen: after a look up whose pupil was found and none caught on the way down, that is where the eye
/// looked up, and the lines found there are no look down's (issue 54, the reporter's left eye with the look up's
/// pupil from the dim-side search: the lower lid at 241.6 px against 249.9 px straight ahead, and the eye read
/// closed in 67% of the step).
fn look_down_fresh(s: &[Sample]) -> Vec<bool> {
    let mut start = f64::NAN;
    let mut prev = Label::Other;
    s.iter()
        .map(|x| {
            if x.label != prev {
                start = x.t;
                prev = x.label;
            }
            x.label == Label::LookDown && x.anchor_t >= start
        })
        .collect()
}

/// `med_of` over the samples `picked` marks.
fn med_of_picked(s: &[Sample], picked: &[bool], value: impl Fn(&Sample) -> f64) -> (f64, usize) {
    let mut v: Vec<f64> = s.iter().zip(picked).filter(|(_, p)| **p).map(|(x, _)| value(x)).filter(|x| x.is_finite()).collect();
    let n = v.len();
    (vision::median(&mut v), n)
}

/// Both eyes' parts (left first; the left eye's Err returns before the right one is looked at).
fn fit_user_eyes(
    samples: &[Vec<Sample>; 2],
    wear: &[WearParams; 2],
    old: Option<[UserParams; 2]>,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<[UserEye; 2], String> {
    let keep = |e: usize| old.map(|o| o[e]).unwrap_or_default();
    let l = fit_user_eye(0, &samples[0], &wear[0], keep(0), strict, warnings)?;
    let r = fit_user_eye(1, &samples[1], &wear[1], keep(1), strict, warnings)?;
    Ok([l, r])
}

fn fit_user_checked(
    samples: &[Vec<Sample>; 2],
    wear: &[WearParams; 2],
    old: Option<[UserParams; 2]>,
    strict: bool,
) -> Result<([UserParams; 2], Vec<String>), String> {
    let mut warnings = Vec::new();
    let eyes = fit_user_eyes(samples, wear, old, strict, &mut warnings)?;
    if eyes.iter().any(|x| x.issue.is_some()) {
        return Err(eyes_message(&eyes.map(|x| x.issue)));
    }
    // The left/right difference is only a warning: clean recordings trip it too (0.39 and 0.33 in two of them).
    let (dd, ds) = ((eyes[0].delta.0 - eyes[1].delta.0).abs(), (eyes[0].delta.1 - eyes[1].delta.1).abs());
    if dd >= 0.2 || ds >= 0.2 {
        warnings.push(format!("左右の差が大きい [下を見たとき {dd:.2}、細め {ds:.2}]"));
    }
    Ok((eyes.map(|x| x.params), warnings))
}

/// A user calibration that went through, maybe with the standard look-down correction or squint on an eye.
#[derive(Clone, Debug, PartialEq)]
pub struct UserOutcome {
    pub user: [UserParams; 2],
    pub warnings: Vec<String>,
    /// The eyes whose look-down part failed and that had no measured curve before: they have UserParams' default
    /// pitch curve (the standard look-down correction, as with no user calibration).
    pub look_down_default: [bool; 2],
    /// The eyes whose look-down part failed and that kept the previous user calibration's measured curve (never true
    /// together with `look_down_default` for an eye).
    pub look_down_previous: [bool; 2],
    /// The eyes whose squint was measured deeper than the closed eye (`UserEye::squint_deep`) and that had no measured
    /// squint before (`UserParams::squint_measured`): they have UserParams' default squint (f_sq 0.31 of the gap in
    /// use).
    pub squint_default: [bool; 2],
    /// ...and those that kept the previous user calibration's squint (never true together with `squint_default`).
    pub squint_previous: [bool; 2],
}

/// The notes for the eyes that got a fallback (`failed`): "両目とも<note>" when both got the same one, else one per eye
/// ("左目は<note>", "右目は<note>"); `note` gives an eye's.
fn eye_notes(failed: [bool; 2], note: impl Fn(usize) -> &'static str) -> Vec<String> {
    match failed {
        [false, false] => Vec::new(),
        [true, true] if note(0) == note(1) => vec![format!("両目とも{}", note(0))],
        _ => (0..2).filter(|&e| failed[e]).map(|e| format!("{}は{}", ["左目", "右目"][e], note(e))).collect(),
    }
}

impl UserOutcome {
    /// "校正できた（ユーザー）", or which eyes got the previous or the standard squint, then which got the standard
    /// look-down correction or kept the previous one (one note per eye when they differ); then the warnings.
    pub fn message(&self) -> String {
        let squint = |e: usize| if self.squint_previous[e] { NOTE_SQUINT_PREVIOUS } else { NOTE_SQUINT_DEFAULT };
        let look_down = |e: usize| if self.look_down_previous[e] { NOTE_LOOK_DOWN_PREVIOUS } else { NOTE_LOOK_DOWN_DEFAULT };
        let mut notes = eye_notes([0, 1].map(|e| self.squint_default[e] || self.squint_previous[e]), squint);
        notes.extend(eye_notes([0, 1].map(|e| self.look_down_default[e] || self.look_down_previous[e]), look_down));
        let head = if notes.is_empty() { "校正できた（ユーザー）".to_string() } else { format!("校正できた（{}）", notes.join("。")) };
        if self.warnings.is_empty() { head } else { format!("{head}。注意: {}", self.warnings.join("、")) }
    }
}

/// A user calibration with the look-down part allowed to fail (like a wear calibration's widen that was not caught):
/// an eye whose squint step went through but whose look-down part did not (too few neutral frames with the lids, too
/// few look-down frames measured at a pupil seen looking down, a look down that did not narrow the eye, a lower lid
/// that moved up: long lashes read as the lid) keeps this squint depth with the previous user calibration's
/// look-down curve when that one was measured on the eye (`old`, as a wear calibration keeps an eye's previous
/// levels), else with the standard look-down correction. An eye whose squint was measured deeper than the closed eye
/// (`UserEye::squint_deep`: squeezed shut, it cannot be told from the closed eye) gets the previous user
/// calibration's squint when that one was measured on the eye, else the standard one, and the rest of its
/// calibration as measured. Anything else fails it as `fit_user` does, with the same message. A calibration that
/// passes `fit_user` gives the same values and warnings here.
pub fn fit_user_settled(
    samples: &[Vec<Sample>; 2],
    wear: &[WearParams; 2],
    old: Option<[UserParams; 2]>,
) -> Result<UserOutcome, String> {
    let mut warnings = Vec::new();
    let eyes = fit_user_eyes(samples, wear, old, true, &mut warnings).map_err(|m| with_rate_note(m, samples))?;
    if eyes.iter().any(|x| x.issue.is_some() && !x.settles) {
        return Err(with_rate_note(eyes_message(&eyes.map(|x| x.issue)), samples));
    }
    let failed = [0, 1].map(|e| eyes[e].issue.is_some() && eyes[e].look_down_failed);
    let deep = [0, 1].map(|e| eyes[e].issue.is_some() && eyes[e].squint_deep);
    // The curve each failed eye goes on: the previous one if it was measured, else the default (standard) one.
    let previous = [0, 1].map(|e| old.map(|o| o[e]).filter(|o| failed[e] && o.curve_measured()));
    let look_down_previous = previous.map(|p| p.is_some());
    let look_down_default = [0, 1].map(|e| failed[e] && previous[e].is_none());
    // The squint each deep eye goes on: the previous one if it was measured, else the default (standard) one.
    let old_squint = [0, 1].map(|e| old.map(|o| o[e]).filter(|o| deep[e] && o.squint_measured()));
    let squint_previous = old_squint.map(|p| p.is_some());
    let squint_default = [0, 1].map(|e| deep[e] && old_squint[e].is_none());
    let dd = (eyes[0].delta.0 - eyes[1].delta.0).abs();
    let ds = (eyes[0].delta.1 - eyes[1].delta.1).abs();
    // Only what was measured on both eyes is compared.
    let diff = match (failed == [false, false], deep == [false, false]) {
        (true, true) => (dd >= 0.2 || ds >= 0.2).then(|| format!("下を見たとき {dd:.2}、細め {ds:.2}")),
        (false, true) => (ds >= 0.2).then(|| format!("細め {ds:.2}")),
        (true, false) => (dd >= 0.2).then(|| format!("下を見たとき {dd:.2}")),
        (false, false) => None,
    };
    if let Some(d) = diff {
        warnings.push(format!("左右の差が大きい [{d}]"));
    }
    let user = [0, 1].map(|e| {
        let mut p = eyes[e].params;
        if failed[e] {
            let curve = previous[e].unwrap_or_default();
            (p.pitch_c, p.pitch_lo, p.pitch_hi) = (curve.pitch_c, curve.pitch_lo, curve.pitch_hi);
        }
        if deep[e] {
            let sq = old_squint[e].unwrap_or_default();
            (p.f_sq, p.sq_depth) = (sq.f_sq, sq.sq_depth);
        }
        p
    });
    Ok(UserOutcome { user, warnings, look_down_default, look_down_previous, squint_default, squint_previous })
}

/// Pupil range (P5 of bright, P95 of dark, in iris units) from a recording with bright and dark steps, in units
/// of this wear's calibrated radius when there is one.
pub fn fit_pupil(samples: &[Vec<Sample>; 2], r: Option<[f64; 2]>) -> Option<[(f64, f64); 2]> {
    let mut out = [(0.0, 0.0); 2];
    for (e, s) in samples.iter().enumerate() {
        let rr = r.map_or_else(|| calib_radius(s, &[Label::Normal, Label::Bright, Label::Dark]), |r| r[e]);
        let s: Vec<Sample> = s.iter().map(|x| x.rescaled(rr)).collect();
        let mut br: Vec<f64> = s.iter().filter(|x| x.label == Label::Bright && x.pd.is_finite()).map(|x| x.pd).collect();
        let mut dk: Vec<f64> = s.iter().filter(|x| x.label == Label::Dark && x.pd.is_finite()).map(|x| x.pd).collect();
        let fps = samples_fps(&s);
        let step = |l: Label| s.iter().filter(|x| x.label == l).count();
        if br.len() < NEED_PUPIL.frames(step(Label::Bright), fps) || dk.len() < NEED_PUPIL.frames(step(Label::Dark), fps) {
            return None;
        }
        let (lo, hi) = (vision::percentile(&mut br, 5.0), vision::percentile(&mut dk, 95.0));
        if hi - lo < 0.1 || (hi - lo).is_nan() {
            return None;
        }
        out[e] = (lo, hi);
    }
    Some(out)
}

// ------------------------------------------------------------------------------------------------- calib.json

/// One past wear calibration's sizes for one eye (iris radii, except `r_px`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WearRecord {
    pub step: f64,
    pub gap: f64,
    pub r_px: f64,
}

impl WearRecord {
    pub fn of(w: &WearParams) -> Self {
        Self { step: w.b_w - w.b_n, gap: w.ap_n - w.ap_cl, r_px: w.r_px }
    }
}

/// What ~/.config/eyecam/calib.json holds: the user calibration, the last wear calibration and the history of wear
/// calibrations (their sizes only).
#[derive(Clone, Debug, Default)]
pub struct CalibFile {
    pub user: Option<[UserParams; 2]>,
    pub user_time: String,
    /// What the user calibration's checks warned about (not enforced).
    pub user_warnings: Vec<String>,
    pub pupil_measured: bool,
    pub wear: Option<[WearParams; 2]>,
    pub wear_time: String,
    /// Whether that wear calibration measured the widen (false: it used the history's or the default width; None:
    /// not known, a file from before this field). status.json's last_calib_widen after a restart.
    pub wear_widen_measured: Option<bool>,
    /// The eye whose part of that wear calibration failed ("L" / "R"; "" none): it kept its earlier levels (or got
    /// provisional ones). status.json's calib_failed_eye after a restart.
    pub wear_failed_eye: String,
    /// (time, L, R), oldest first.
    pub history: Vec<(String, [WearRecord; 2])>,
    /// A wear calibration has succeeded at least once (also one whose widen was not caught): the first-time setup
    /// is done. Files from before this field count as done when they have a history.
    pub setup_done: bool,
}

/// What calib.json and calib_result.json say about their eyes: L is the left eye. Files without it were written
/// before 2026-10-07, when eyecam called the right eye's camera L (see `ring`): their L and R are the other eye's.
pub const JSON_EYES_ANATOMICAL: &str = "\"eyes\": \"anatomical\"";

/// Whether a calib.json / calib_result.json says its L and R are the anatomical eyes (JSON_EYES_ANATOMICAL).
pub fn json_eyes_anatomical(j: &Json) -> bool {
    j.get("eyes").and_then(Json::str) == Some("anatomical")
}

/// The key ("L" / "R") holding an eye's values (0 = left) in a file whose eyes are `anatomical` or not (an old file
/// keeps the left eye's under "R").
pub fn json_eye_key(eye: usize, anatomical: bool) -> &'static str {
    ["L", "R"][eye ^ !anatomical as usize]
}

/// The other eye's name: "L" <-> "R" (anything else as it is).
pub fn other_eye_name(name: &str) -> String {
    match name {
        "L" => "R".into(),
        "R" => "L".into(),
        n => n.into(),
    }
}

/// A message of an old file (from before the eyes were anatomical) about the eyes it really meant: 左 and 右
/// exchanged ("左目" <-> "右目", "[左 a・右 b]" -> "[右 a・左 b]"), "左右" kept.
pub fn swap_eye_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '左' if chars.peek() == Some(&'右') => {
                chars.next();
                out.push_str("左右");
            }
            '左' => out.push('右'),
            '右' => out.push('左'),
            c => out.push(c),
        }
    }
    out
}

fn median_of(v: impl Iterator<Item = f64>) -> f64 {
    let mut v: Vec<f64> = v.filter(|x| x.is_finite()).collect();
    vision::median(&mut v)
}

fn wear_json(w: &WearParams) -> String {
    format!(
        "{{\"r_px\": {}, \"b_n\": {}, \"b_w\": {}, \"ap_n\": {}, \"ap_cl\": {}, \"pitch_n\": {}, \"lower_px\": {}}}",
        json::num(w.r_px),
        json::num(w.b_n),
        json::num(w.b_w),
        json::num(w.ap_n),
        json::num(w.ap_cl),
        json::num(w.pitch_n),
        json::num(w.lower_px)
    )
}

fn user_json(u: &UserParams) -> String {
    format!(
        "{{\"pitch_c\": [{}, {}, {}], \"pitch_lo\": {}, \"pitch_hi\": {}, \"f_sq\": {}, \"pd_min\": {}, \"pd_max\": {}{}}}",
        json::num(u.pitch_c[0]),
        json::num(u.pitch_c[1]),
        json::num(u.pitch_c[2]),
        json::num(u.pitch_lo),
        json::num(u.pitch_hi),
        json::num(u.f_sq),
        json::num(u.pd_min),
        json::num(u.pd_max),
        u.sq_depth.map_or(String::new(), |d| format!(", \"sq_depth\": {}", json::num(d)))
    )
}

fn get_num(j: &Json, k: &str) -> Result<f64, String> {
    Ok(j.get(k).and_then(Json::num).unwrap_or(f64::NAN)).and_then(|v| if v.is_nan() { Err(format!("missing {k}")) } else { Ok(v) })
}

fn parse_wear(j: &Json) -> Result<WearParams, String> {
    Ok(WearParams {
        r_px: get_num(j, "r_px")?,
        b_n: get_num(j, "b_n")?,
        b_w: get_num(j, "b_w")?,
        ap_n: get_num(j, "ap_n")?,
        ap_cl: get_num(j, "ap_cl")?,
        pitch_n: j.get("pitch_n").and_then(Json::num).unwrap_or(DEFAULT_PITCH_N),
        lower_px: j.get("lower_px").and_then(Json::num).unwrap_or(f64::NAN),
    })
}

fn parse_user(j: &Json) -> Result<UserParams, String> {
    let c = j.get("pitch_c").and_then(Json::arr).ok_or("missing pitch_c")?;
    let c: Vec<f64> = c.iter().map(|v| v.num().unwrap_or(0.0)).collect();
    if c.len() != 3 {
        return Err("pitch_c needs 3 numbers".into());
    }
    Ok(UserParams {
        pitch_c: [c[0], c[1], c[2]],
        pitch_lo: get_num(j, "pitch_lo")?,
        pitch_hi: get_num(j, "pitch_hi")?,
        f_sq: get_num(j, "f_sq")?,
        pd_min: get_num(j, "pd_min")?,
        pd_max: get_num(j, "pd_max")?,
        sq_depth: j.get("sq_depth").and_then(Json::num).filter(|d| d.is_finite()),
    })
}

impl CalibFile {
    /// The last wear calibration's levels of each eye that were measured on that eye: not those of the eye that
    /// failed then (they were themselves carried over or provisional, and a calibration that fails on that eye
    /// again says so and starts it from provisional ones).
    pub fn measured_wear(&self) -> [Option<WearParams>; 2] {
        [0, 1].map(|e| self.wear.map(|w| w[e]).filter(|_| self.wear_failed_eye != ["L", "R"][e]))
    }

    /// The medians of the history (None when it is empty). Widen steps above HISTORY_MAX_WIDEN_STEP are left out of
    /// the step's median; with none other left it is DEFAULT_WIDEN_STEP.
    pub fn history_params(&self) -> Option<[History; 2]> {
        if self.history.is_empty() {
            return None;
        }
        let step = |e: usize| {
            let m = median_of(self.history.iter().map(|x| x.1[e].step).filter(|s| *s <= HISTORY_MAX_WIDEN_STEP));
            if m.is_finite() { m } else { DEFAULT_WIDEN_STEP }
        };
        let h = |e: usize| History {
            step: step(e),
            gap: median_of(self.history.iter().map(|x| x.1[e].gap)),
            r_px: median_of(self.history.iter().map(|x| x.1[e].r_px)),
        };
        Some([h(0), h(1)])
    }

    /// Add a successful wear calibration to the history (keeping the last HISTORY_MAX).
    pub fn push_history(&mut self, time: &str, w: &[WearParams; 2]) {
        self.history.push((time.to_string(), [WearRecord::of(&w[0]), WearRecord::of(&w[1])]));
        let extra = self.history.len().saturating_sub(HISTORY_MAX);
        self.history.drain(..extra);
    }

    pub fn to_json(&self) -> String {
        let mut s = format!("{{\n  \"version\": 2,\n  {JSON_EYES_ANATOMICAL},\n  \"setup_done\": {}", self.setup_done);
        if let Some(u) = &self.user {
            s += &format!(
                ",\n  \"user\": {{\"time\": {}, \"pupil_measured\": {}, \"warnings\": [{}], \"L\": {}, \"R\": {}}}",
                json::string(&self.user_time),
                self.pupil_measured,
                self.user_warnings.iter().map(|w| json::string(w)).collect::<Vec<_>>().join(", "),
                user_json(&u[0]),
                user_json(&u[1])
            );
        }
        if let Some(w) = &self.wear {
            let widen = match self.wear_widen_measured {
                Some(true) => ", \"widen\": \"measured\"",
                Some(false) => ", \"widen\": \"default\"",
                None => "",
            };
            let failed = if self.wear_failed_eye.is_empty() {
                String::new()
            } else {
                format!(", \"failed_eye\": {}", json::string(&self.wear_failed_eye))
            };
            s += &format!(
                ",\n  \"wear\": {{\"time\": {}{widen}{failed}, \"L\": {}, \"R\": {}}}",
                json::string(&self.wear_time),
                wear_json(&w[0]),
                wear_json(&w[1])
            );
        }
        if !self.history.is_empty() {
            let rec = |r: &WearRecord| {
                format!("{{\"step\": {}, \"gap\": {}, \"r_px\": {}}}", json::num(r.step), json::num(r.gap), json::num(r.r_px))
            };
            let items: Vec<String> = self
                .history
                .iter()
                .map(|(t, r)| format!("\n    {{\"time\": {}, \"L\": {}, \"R\": {}}}", json::string(t), rec(&r[0]), rec(&r[1])))
                .collect();
            s += &format!(",\n  \"history\": [{}\n  ]", items.join(","));
        }
        s + "\n}\n"
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_converting(text).map(|(c, _)| c)
    }

    /// Parse, and say whether the file was written before the eyes were anatomical (JSON_EYES_ANATOMICAL): its
    /// per-eye values, failed eye and warnings were then read for the other eye, and the caller should save it
    /// again (with the marker) so it is converted once.
    pub fn parse_converting(text: &str) -> Result<(Self, bool), String> {
        let j = json::parse(text)?;
        let anatomical = json_eyes_anatomical(&j);
        let (l, r) = (json_eye_key(0, anatomical), json_eye_key(1, anatomical));
        let mut c = CalibFile::default();
        if let Some(u) = j.get("user") {
            c.user = Some([
                parse_user(u.get(l).ok_or_else(|| format!("user.{l}"))?)?,
                parse_user(u.get(r).ok_or_else(|| format!("user.{r}"))?)?,
            ]);
            c.user_time = u.get("time").and_then(Json::str).unwrap_or("").to_string();
            c.pupil_measured = matches!(u.get("pupil_measured"), Some(Json::Bool(true)));
            c.user_warnings = u
                .get("warnings")
                .and_then(Json::arr)
                .map(|a| {
                    a.iter()
                        .filter_map(|w| w.str().map(|w| if anatomical { w.to_string() } else { swap_eye_words(w) }))
                        .collect()
                })
                .unwrap_or_default();
        }
        if let Some(w) = j.get("wear") {
            c.wear = Some([
                parse_wear(w.get(l).ok_or_else(|| format!("wear.{l}"))?)?,
                parse_wear(w.get(r).ok_or_else(|| format!("wear.{r}"))?)?,
            ]);
            c.wear_time = w.get("time").and_then(Json::str).unwrap_or("").to_string();
            c.wear_widen_measured = match w.get("widen").and_then(Json::str) {
                Some("measured") => Some(true),
                Some("default") => Some(false),
                _ => None,
            };
            c.wear_failed_eye = match w.get("failed_eye").and_then(Json::str) {
                Some(e @ ("L" | "R")) if anatomical => e.to_string(),
                Some(e @ ("L" | "R")) => other_eye_name(e),
                _ => String::new(),
            };
        }
        if let Some(items) = j.get("history").and_then(Json::arr) {
            let rec = |e: Option<&Json>| -> Option<WearRecord> {
                let e = e?;
                Some(WearRecord { step: e.get("step")?.num()?, gap: e.get("gap")?.num()?, r_px: e.get("r_px")?.num()? })
            };
            for it in items {
                if let (Some(rl), Some(rr)) = (rec(it.get(l)), rec(it.get(r))) {
                    c.history.push((it.get("time").and_then(Json::str).unwrap_or("").to_string(), [rl, rr]));
                }
            }
        } else if let Some(w) = &c.wear {
            // Files from before the history: the last wear calibration is the history.
            c.history.push((c.wear_time.clone(), [WearRecord::of(&w[0]), WearRecord::of(&w[1])]));
        }
        c.setup_done = matches!(j.get("setup_done"), Some(Json::Bool(true))) || !c.history.is_empty();
        Ok((c, !anatomical))
    }

    /// History entries from saved calibration attempts (`<dir>/calib_*/calib_result.json`, successful wear ones),
    /// for a calib.json that has none yet. Old results (before the eyes were anatomical) are read the other way round.
    pub fn history_from_results(dir: &std::path::Path) -> Vec<(String, [WearRecord; 2])> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut names: Vec<String> =
            rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("calib_")).collect();
        names.sort();
        let mut out = Vec::new();
        for n in names {
            let Ok(text) = std::fs::read_to_string(dir.join(&n).join("calib_result.json")) else { continue };
            let Ok(j) = json::parse(&text) else { continue };
            if j.get("kind").and_then(Json::str) != Some("wear") || !matches!(j.get("ok"), Some(Json::Bool(true))) {
                continue;
            }
            let rec = |e: &str| -> Option<WearRecord> {
                let v = j.get("values")?.get(e)?;
                Some(WearRecord { step: v.get("widen_step")?.num()?, gap: v.get("open_gap")?.num()?, r_px: v.get("r_px")?.num()? })
            };
            // A result from before the eyes were anatomical has the left eye's values under "R".
            let anatomical = json_eyes_anatomical(&j);
            if let (Some(l), Some(r)) = (rec(json_eye_key(0, anatomical)), rec(json_eye_key(1, anatomical))) {
                let time = j.get("time").and_then(Json::str).unwrap_or(&n).to_string();
                out.push((time, [l, r]));
            }
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------- reports

/// Thresholds of the calibration checks (fit_wear / fit_user use the same numbers).
pub const MIN_WIDEN_STEP: f64 = 0.05;
/// A widen step above this (iris radii) is taken as two different lines for the normal and the widen level, not a
/// widen: the eye gets the usual step (as with a widen not caught), and the step stays out of the history. The
/// developer's 47 wear calibrations: 0.15 to 0.43. A tester with lens inserts: 1.165 / 1.054 in a 0.8.2-beta.1 wear
/// calibration, and 1.30 / 1.15 replaying a recording of 2026-10-23, where the pictures show the usual band's
/// normal level on the lid's edge and the higher band's widen level on the tips of the upper lashes (see
/// WIDEN_HIGH_REF_FRAC). Left above the steps of 0.83 to 0.87 that the same tester's wear calibration of 2026-10-17
/// measured in the usual band (no pictures of it to tell which line that was).
pub const MAX_WIDEN_STEP: f64 = 1.1;
/// Widen steps above this are left out of the history's median (the usual step of a widen not caught): the
/// developer's go up to 0.43, and a step this large in a history saved before MAX_WIDEN_STEP is more likely the two
/// lines above than a widen.
pub const HISTORY_MAX_WIDEN_STEP: f64 = 0.9;
pub const MIN_OPEN_GAP: f64 = 0.2;
/// A widen frame whose upper lid line lies more than this (iris radii) below the normal level is left out of the
/// widen level: a widened lid is never lower than the normal one, so such a line is not the lid. Some wearers' lid
/// line is faint enough that the search sometimes takes another line in its band instead: the band's floor (about
/// 15 to 23 px under the pupil centre, -0.26 to -0.40 R) or the pupil's own upper rim (+0.45 R), both 0.5 R or more
/// under a normal level of about 1.0. A user's wear calibration of 2026-10-14 took the floor in more than half of its
/// widen frames and measured a widen level of -0.398 on both eyes ("見開きは取れなかった"); the same user's guided capture of
/// 2026-10-17 has the pupil rim in about a fifth of the right eye's widen frames (its third widen: 0.47, the real
/// lid 1.95). A real widen raises the line (the developer's by +0.25, that user's by +0.75 to 0.9), and 0.2 leaves room
/// for a widen held weakly around the normal level; frames lowered further than that are not a widen (a blink, a
/// look down), so leaving them out is right either way.
pub const WIDEN_MIN_BELOW_N: f64 = 0.2;

/// A widen step (one cue) counts toward the widen level on its own only with at least this many widen frames that have
/// the lid line (`widen_level`); fewer, and it only counts in the median over all of them. A calibration's widen steps
/// have 198 frames at 90 fps after STEP_DELAY (33 at 15 fps).
pub const WIDEN_STEP_MIN_FRAMES: usize = 30;
/// Widen frames further apart than this (s) belong to different widen steps, even with no other frame between them.
const WIDEN_STEP_GAP_S: f64 = 0.5;

/// The widen frames' lid lines that count toward the widen level: those with the pupil and a line no more than
/// WIDEN_MIN_BELOW_N below the normal level `b_n`.
fn widen_line(x: &Sample, b_n: f64) -> Option<f64> {
    (x.label == Label::Widen && x.ok && x.skin >= b_n - WIDEN_MIN_BELOW_N).then_some(x.skin)
}

/// The median lid line (`widen_line`) of each widen step among `s` with at least WIDEN_STEP_MIN_FRAMES of them, in
/// order. A step ends at any frame that is not a widen frame, or at a gap of more than WIDEN_STEP_GAP_S.
pub fn widen_step_levels(s: &[Sample], b_n: f64) -> Vec<f64> {
    let mut steps: Vec<Vec<f64>> = Vec::new();
    let mut last_t = f64::NAN;
    let mut in_step = false;
    for x in s {
        if x.label != Label::Widen {
            in_step = false;
            continue;
        }
        if !in_step || x.t - last_t > WIDEN_STEP_GAP_S {
            steps.push(Vec::new());
            in_step = true;
        }
        last_t = x.t;
        if let Some(v) = widen_line(x, b_n).filter(|v| v.is_finite()) {
            steps.last_mut().expect("a step was started").push(v);
        }
    }
    steps.iter_mut().filter(|v| v.len() >= WIDEN_STEP_MIN_FRAMES).map(|v| vision::median(v)).collect()
}

/// The widen level of the widen frames among `s` (`widen_line`), and how many frames have one (they are what NEED_WIDEN
/// counts, so too few of them falls back to the usual widen step as before). The level is the lowest of the widen
/// steps' own medians (`widen_step_levels`), or the median over all of them when no step has WIDEN_STEP_MIN_FRAMES.
/// Live, the step of one wear's calibration has to be reached every time, while one widen step can read higher than
/// the others: a tester with prescription inserts (a recording of 2026-10-23, three 5 s widen steps) had the left eye's
/// line at 1.81 R in the first step and at 1.11 / 1.08 R in the other two, against 0.83 R normal; the median over all
/// of them gave a step of 0.52 that the other two steps rose only 0.4 / 0.3 of. Replayed live and through frameeyeosc
/// with that wearer's settings, widening went out at 0.5 or more in 36 % / 39 % of the widen frames (both eyes, widen
/// sensitivity 0.5 / 1). With the lowest step's median the step is 0.25 (the right eye's 0.51 -> 0.43) and 91 % at
/// either; nothing widened (0.3 or more) in the normal and squint steps, looking up 7 / 12 % at sensitivity 0.5 (0 /
/// 1 % before) and 8 / 15 % at 1 (5 / 9 %), looking down none at 0.5 but 20 % at 1 (none before). On the developer's
/// 27 wear calibrations the step stays the same or gets smaller, by 0.011 in the median and 0.055 at most, and nothing
/// else in them changes.
fn widen_level(s: &[Sample], b_n: f64) -> (f64, usize) {
    let (all, n) = med_of(s, |x| widen_line(x, b_n));
    let lowest = widen_step_levels(s, b_n).into_iter().fold(f64::INFINITY, f64::min);
    (if lowest.is_finite() { lowest } else { all }, n)
}

/// When at least this share of an eye's widen frames with the pupil have no upper lid line within WIDEN_MIN_BELOW_N of
/// the normal level (one lower, or none: feat::LID_EDGE_SHARE), the widened lid has left the search band, and the
/// widen level comes from the higher band (feat::HIGH_BAND) instead. One wearer's 0.7.9 wear calibration
/// (2026-10-17): 789 of 792 widen frames (both eyes); the lid was seen at 1.87 R in the 3 others and at 2.00 to 2.04
/// (the band's top) in a guided capture. The developer's 84 calibrations: at most 15 of 396 (3.8%, half blinks).
pub const WIDEN_LOW_SHARE: f64 = 0.5;
/// A line from the higher band counts toward the widen level only with at least this inlier share (a lid line ~0.85,
/// another line the search settled on ~0.46: the same wearer's guided capture, 2026-10-17), ...
pub const WIDEN_HIGH_MIN_FRAC: f64 = 0.75;
/// ... at most this far (iris radii) above the normal level (a brow or a crease further up is not the lid), ...
pub const WIDEN_HIGH_MAX_STEP: f64 = 1.5;
/// ... within this of the line on the frame before or after it (a lid held wide does not jump), ...
pub const WIDEN_HIGH_NEIGHBOUR: f64 = 0.1;
/// ... and not within WIDEN_HIGH_FIXED of a line that the higher band also finds in at least WIDEN_HIGH_FIXED_SHARE
/// of the normal frames with the pupil (a crease or the brow, there whether the eye widens or not).
pub const WIDEN_HIGH_FIXED: f64 = 0.15;
pub const WIDEN_HIGH_FIXED_SHARE: f64 = 0.25;
/// When the higher band finds a line in at least WIDEN_HIGH_FIXED_SHARE of the normal frames with the pupil (inlier
/// share at least this), and the widen lines lie above that line's median, the widen lines are taken as the same line
/// moved up with the widening lid: the widen step is how far it rose, added to the normal level (the usual band's).
/// A tester with lens inserts (a recording of 2026-10-23, both eyes): the pictures show the usual band's normal level
/// (0.73 / 0.68 R) on the lid's edge and the higher band's line on the tips of the long upper lashes in both steps
/// (normal 1.69 / 1.67, widen 2.01 / 1.88), the widened lid's edge below them at about 1.4 to 1.5 R. From the normal
/// level the step came out 1.30 / 1.15 and the widen was never reached; the lashes' rise gives 0.33 / 0.23. The
/// normal lines were weaker than the widen ones (median share 0.64 on the right eye), hence a lower bar than
/// WIDEN_HIGH_MIN_FRAC. If a line in the normal frames were a crease below a widened lid's edge, the step would come
/// out too small; no recording here shows that.
pub const WIDEN_HIGH_REF_FRAC: f64 = 0.5;

/// Where a wear calibration's widen level came from (calib_result.json's `widen_source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidenSource {
    /// The usual band (`widen_level`): the widen frames mostly have their lid line in it.
    Main,
    /// The higher band: most widen frames had no lid line near the normal level in the usual one (WIDEN_LOW_SHARE).
    Upper,
    /// As for `Upper`, but the higher band had too few good lines: the usual band's level as before (`widen_level`;
    /// with too few frames there too, the usual step).
    Fallback,
}

impl WidenSource {
    pub fn name(self) -> &'static str {
        match self {
            WidenSource::Main => "main",
            WidenSource::Upper => "upper",
            WidenSource::Fallback => "fallback",
        }
    }
}

/// One eye's widen level (`widen_fit`): the level and how many frames it is from (NEED_WIDEN counts them), where it
/// came from, the widen frames with the pupil and those of them without a lid line near the normal level (the
/// trigger), the higher band's good lines and those taken, the line it also finds in the normal frames (NaN: none),
/// and the level its lines have in the normal frames that the widen ones rose from (WIDEN_HIGH_REF_FRAC; NaN: not
/// used).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidenFit {
    pub b_w: f64,
    pub n: usize,
    pub source: WidenSource,
    pub with_pupil: usize,
    pub low: usize,
    pub high_good: usize,
    pub high_used: usize,
    pub fixed: f64,
    pub rose_from: f64,
}

/// The widen level from one eye's samples `s` (all steps, in one radius) for normal level `b_n`, `need` frames
/// needed. Usually `widen_level`. When most widen frames with the pupil have no lid line near the normal level
/// (WIDEN_LOW_SHARE), the median of the higher band's lines (`Sample::skin2`) that pass the WIDEN_HIGH_* checks; with
/// fewer than `need` of those, `widen_level` as before. When those lines lie above the line the higher band finds in
/// the normal frames, the level is the normal level plus how far that line rose (WIDEN_HIGH_REF_FRAC). For a wearer
/// whose lid stays in the usual band this is `widen_level` exactly.
pub fn widen_fit(s: &[Sample], b_n: f64, need: usize) -> WidenFit {
    let widen: Vec<&Sample> = s.iter().filter(|x| x.label == Label::Widen).collect();
    let with_pupil = widen.iter().filter(|x| x.ok).count();
    let low = widen.iter().filter(|x| x.ok && (x.skin.is_nan() || x.skin < b_n - WIDEN_MIN_BELOW_N)).count();
    let main = |source| {
        let (b_w, n) = widen_level(s, b_n);
        WidenFit { b_w, n, source, with_pupil, low, high_good: 0, high_used: 0, fixed: f64::NAN, rose_from: f64::NAN }
    };
    if with_pupil == 0 || (low as f64) < WIDEN_LOW_SHARE * with_pupil as f64 {
        return main(WidenSource::Main);
    }
    let good =
        |x: &Sample| x.ok && x.skin2.is_finite() && x.frac2 >= WIDEN_HIGH_MIN_FRAC && x.skin2 - b_n <= WIDEN_HIGH_MAX_STEP;
    // A line the higher band finds in the normal frames too is not the widened lid.
    let normal_ok = s.iter().filter(|x| x.label == Label::Normal && x.ok).count();
    let (fixed, n_fixed) = med_of(s, |x| (x.label == Label::Normal && good(x)).then_some(x.skin2));
    let fixed = if n_fixed > 0 && n_fixed as f64 >= WIDEN_HIGH_FIXED_SHARE * normal_ok as f64 { fixed } else { f64::NAN };
    let cand: Vec<bool> = widen.iter().map(|x| good(x) && (fixed.is_nan() || (x.skin2 - fixed).abs() >= WIDEN_HIGH_FIXED)).collect();
    let high_good = widen.iter().filter(|x| good(x)).count();
    // Neighbours: the widen frames just before and after (the same step: under 0.1 s apart).
    let near = |i: usize, j: usize| {
        cand[j] && (widen[i].t - widen[j].t).abs() < 0.1 && (widen[i].skin2 - widen[j].skin2).abs() <= WIDEN_HIGH_NEIGHBOUR
    };
    let mut used: Vec<f64> = (0..widen.len())
        .filter(|&i| cand[i] && ((i > 0 && near(i, i - 1)) || (i + 1 < widen.len() && near(i, i + 1))))
        .map(|i| widen[i].skin2)
        .collect();
    let high_used = used.len();
    if high_used < need.max(1) {
        return WidenFit { high_good, high_used, fixed, ..main(WidenSource::Fallback) };
    }
    let high = vision::median(&mut used);
    // The higher band's level in the normal frames: the widen lines above it are that line moved up.
    let (ref_n, n_ref) =
        med_of(s, |x| (x.label == Label::Normal && x.ok && x.frac2 >= WIDEN_HIGH_REF_FRAC).then_some(x.skin2));
    let rose_from = if n_ref > 0 && n_ref as f64 >= WIDEN_HIGH_FIXED_SHARE * normal_ok as f64 && high > ref_n {
        ref_n
    } else {
        f64::NAN
    };
    let b_w = if rose_from.is_nan() { high } else { b_n + (high - rose_from) };
    WidenFit { b_w, n: high_used, source: WidenSource::Upper, with_pupil, low, high_good, high_used, fixed, rose_from }
}

/// How many frames a calibration check needs, relative to what the cameras delivered: at least `share` of the
/// step's frames, `seconds` worth at the cameras' frame rate, and `floor`. The cameras run at 90 frames a second on
/// most headsets but as slowly as 15 on some, where the old fixed counts could never be met (a 5.4 s normal step
/// has 486 frames at 90 fps and 81 at 15). At 90 fps the seconds decide and give the old counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Need {
    pub share: f64,
    pub seconds: f64,
    pub floor: usize,
}

impl Need {
    /// The frames needed out of a step's `step_frames` at `fps` (NaN: not known, the share and floor only).
    pub fn frames(&self, step_frames: usize, fps: f64) -> usize {
        let by_time = if fps.is_finite() { (self.seconds * fps).round() as usize } else { 0 };
        let by_share = (self.share * step_frames as f64).ceil() as usize;
        self.floor.max(by_time).max(by_share)
    }

    fn json(&self) -> String {
        format!("{{\"share\": {}, \"seconds\": {}, \"floor\": {}}}", json::num(self.share), json::num(self.seconds), self.floor)
    }
}

/// The pupil and the upper lid's line in the normal steps: about a second's worth (90 at 90 fps, 15 at 15).
pub const NEED_NORMAL: Need = Need { share: 0.18, seconds: 1.0, floor: 12 };
/// The pupil in the widen steps for the widen to count (60 at 90 fps).
pub const NEED_WIDEN: Need = Need { share: 0.14, seconds: 60.0 / FPS, floor: 8 };
/// Lids measured in the close step (20 at 90 fps).
pub const NEED_CLOSE: Need = Need { share: 0.15, seconds: 20.0 / FPS, floor: 3 };
/// User calibration: pupil, lids and Valve's gaze in the neutral steps (150 at 90 fps) ...
pub const NEED_USER_POINTS: Need = Need { share: 0.15, seconds: 150.0 / FPS, floor: 25 };
/// ... and the lids in the squint and look_down steps (30 at 90 fps).
pub const NEED_USER_STEP: Need = Need { share: 0.07, seconds: 30.0 / FPS, floor: 5 };
/// Pupil range: whole pupils in the bright and the dark steps (60 at 90 fps).
pub const NEED_PUPIL: Need = Need { share: 0.08, seconds: 60.0 / FPS, floor: 8 };
/// Below this many frames a second a failed calibration says how few frames came.
pub const LOW_FPS: f64 = 60.0;

/// The cameras' frame rate in a calibration's samples of one eye: the median interval between frames of the same
/// step, rounded to whole frames a second (as `FrameRate`); NaN without two frames in a row.
pub fn samples_fps(s: &[Sample]) -> f64 {
    let mut dt: Vec<f64> =
        s.windows(2).filter(|w| w[0].label == w[1].label).map(|w| w[1].t - w[0].t).filter(|d| *d > 0.0 && *d < 0.5).collect();
    if dt.is_empty() { f64::NAN } else { (1.0 / vision::median(&mut dt)).round().max(1.0) }
}

/// One eye's wear calibration needs (frames), and the frame rate they are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WearNeeds {
    pub fps: f64,
    pub normal: usize,
    pub widen: usize,
    pub close: usize,
}

impl WearNeeds {
    pub fn of(s: &[Sample]) -> Self {
        let fps = samples_fps(s);
        let n = |l: Label| s.iter().filter(|x| x.label == l).count();
        Self {
            fps,
            normal: NEED_NORMAL.frames(n(Label::Normal), fps),
            widen: NEED_WIDEN.frames(n(Label::Widen), fps),
            close: NEED_CLOSE.frames(n(Label::Close), fps),
        }
    }
}

/// The steps a user calibration fits the pitch curve on.
fn neutral(l: Label) -> bool {
    matches!(l, Label::LeadIn | Label::Normal | Label::LookUp | Label::LookDown | Label::Bright | Label::Dark)
}

/// One eye's user calibration needs (frames), and the frame rate they are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UserNeeds {
    pub fps: f64,
    pub points: usize,
    pub squint: usize,
    pub look_down: usize,
}

impl UserNeeds {
    pub fn of(s: &[Sample]) -> Self {
        let fps = samples_fps(s);
        let n = |f: &dyn Fn(Label) -> bool| s.iter().filter(|x| f(x.label)).count();
        Self {
            fps,
            points: NEED_USER_POINTS.frames(n(&neutral), fps),
            squint: NEED_USER_STEP.frames(n(&|l| l == Label::Squint), fps),
            look_down: NEED_USER_STEP.frames(n(&|l| l == Label::LookDown), fps),
        }
    }
}

/// "カメラの映像が毎秒 N 枚しか届いていない": added to a failed calibration's message when the cameras delivered
/// fewer than LOW_FPS frames a second, so that a screenshot says why.
pub fn rate_note(fps: f64) -> Option<String> {
    (fps.is_finite() && fps < LOW_FPS).then(|| format!("カメラの映像が毎秒 {} 枚しか届いていない", fps.round()))
}

/// `message`, with the rate note for the slower eye's frame rate if it is low.
fn with_rate_note(message: String, samples: &[Vec<Sample>; 2]) -> String {
    let fps = samples.iter().map(|s| samples_fps(s)).filter(|f| f.is_finite()).fold(f64::NAN, f64::min);
    match rate_note(fps) {
        Some(note) => format!("{message}。{note}"),
        None => message,
    }
}

impl Label {
    pub fn name(self) -> &'static str {
        match self {
            Label::LeadIn => "lead_in",
            Label::Normal => "normal",
            Label::Widen => "widen",
            Label::Close => "close",
            Label::Squint => "squint",
            Label::LookUp => "look_up",
            Label::LookDown => "look_down",
            Label::Bright => "bright",
            Label::Dark => "dark",
            Label::Other => "other",
        }
    }
}

/// The per-eye values behind a wear calibration, whether it passed or not: (JSON object, one log line per eye).
pub fn wear_report(samples: &[Vec<Sample>; 2]) -> (String, Vec<String>) {
    let mut eyes = Vec::new();
    let mut lines = Vec::new();
    let needs = [0, 1].map(|e| WearNeeds::of(&samples[e]));
    for (e, s) in samples.iter().enumerate() {
        let need = needs[e];
        let r_px = calib_radius(s, &[Label::Normal, Label::Widen]);
        let s: Vec<Sample> = s.iter().map(|x| x.rescaled(r_px)).collect();
        let n_pupil = s.iter().filter(|x| x.label == Label::Normal && x.ok).count();
        let (b_n, nn) = med_of(&s, |x| (x.label == Label::Normal && x.ok).then_some(x.skin));
        let wf = widen_fit(&s, b_n, need.widen);
        let (b_w, nw) = (wf.b_w, wf.n);
        let below = s.iter().filter(|x| x.label == Label::Widen && x.ok && x.skin < b_n - WIDEN_MIN_BELOW_N).count();
        // Each widen step's own level in the usual band (the lowest is the widen level when the source is "main")
        let step_levels = widen_step_levels(&s, b_n);
        let levels_json = step_levels.iter().map(|v| json::num(*v)).collect::<Vec<_>>().join(", ");
        let levels_text = if step_levels.is_empty() {
            "none".to_string()
        } else {
            step_levels.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(" / ")
        };
        let (ap_n, _) = med_of(&s, |x| (x.label == Label::Normal && x.ok).then_some(x.ap));
        let (ap_cl, nc) = med_of(&s, |x| (x.label == Label::Close).then_some(x.ap));
        let all = |l: Label| s.iter().filter(|x| x.label == l).count();
        let ok_share = |l: Label| {
            let n = all(l);
            if n == 0 { f64::NAN } else { s.iter().filter(|x| x.label == l && x.ok).count() as f64 / n as f64 }
        };
        let d = diag_report(&s);
        eyes.push(format!(
            "\"{}\": {{\"r_px\": {}, \"b_n\": {}, \"b_w\": {}, \"widen_step\": {}, \"ap_n\": {}, \"ap_cl\": {}, \"open_gap\": {}, \
\"normal_frames_with_pupil\": {n_pupil}, \"normal_frames_with_lid_line\": {nn}, \"widen_frames_with_pupil\": {nw}, \"widen_frames_below_normal\": {below}, \"close_frames_with_lids\": {nc}, \
\"pupil_seen_share\": {{\"normal\": {}, \"widen\": {}, \"close\": {}}}, \"diag\": {}, \
\"widen_source\": \"{}\", \"widen_frames_no_line_near_normal\": {}, \"widen_frames_upper_good\": {}, \"widen_frames_upper_used\": {}, \
\"widen_upper_fixed_line\": {}, \"widen_upper_rose_from\": {}, \"widen_step_levels\": [{levels_json}]}}",
            ["L", "R"][e],
            json::num(r_px),
            json::num(b_n),
            json::num(b_w),
            json::num(b_w - b_n),
            json::num(ap_n),
            json::num(ap_cl),
            json::num(ap_n - ap_cl),
            json::num(ok_share(Label::Normal)),
            json::num(ok_share(Label::Widen)),
            json::num(ok_share(Label::Close)),
            d.json,
            wf.source.name(),
            wf.low,
            wf.high_good,
            wf.high_used,
            json::num(wf.fixed),
            json::num(wf.rose_from),
        ));
        lines.push(format!(
            "calib wear {}: widen step {:.3} (needs >= {MIN_WIDEN_STEP}, <= {MAX_WIDEN_STEP}; normal {:.3}, widen {:.3}), open gap {:.3} (needs >= {MIN_OPEN_GAP}), \
frames with pupil normal {n_pupil} of {}, with the upper lid line {nn} / widen {nw} (need {} / {}), close {nc} (need {}; at {:.0} fps), widen below normal left out {below}, widen by step {levels_text}, widen from {} (no line near normal {} of {}, upper good {} / used {}{}), R {:.1} px; {}",
            ["L", "R"][e],
            b_w - b_n,
            b_n,
            b_w,
            ap_n - ap_cl,
            all(Label::Normal),
            need.normal,
            need.widen,
            need.close,
            need.fps,
            wf.source.name(),
            wf.low,
            wf.with_pupil,
            wf.high_good,
            wf.high_used,
            if wf.rose_from.is_nan() { String::new() } else { format!(", rose from {:.3}", wf.rose_from) },
            r_px,
            d.line
        ));
    }
    // The frame counts needed per eye ([L, R]), for the frame rate each eye's camera delivered, and the rule.
    let pair = |f: &dyn Fn(&WearNeeds) -> String| format!("[{}, {}]", f(&needs[0]), f(&needs[1]));
    let json = format!(
        "{{{}, \"thresholds\": {{\"widen_step_min\": {MIN_WIDEN_STEP}, \"widen_step_max\": {MAX_WIDEN_STEP}, \"open_gap_min\": {MIN_OPEN_GAP}, \"fps\": {}, \"normal_frames_min\": {}, \
\"widen_frames_min\": {}, \"close_frames_min\": {}, \"rule\": {{\"normal\": {}, \"widen\": {}, \"close\": {}}}}}}}",
        eyes.join(", "),
        pair(&|n| json::num(n.fps)),
        pair(&|n| n.normal.to_string()),
        pair(&|n| n.widen.to_string()),
        pair(&|n| n.close.to_string()),
        NEED_NORMAL.json(),
        NEED_WIDEN.json(),
        NEED_CLOSE.json(),
    );
    (json, lines)
}

/// One eye's search diagnostics over a calibration.
struct DiagReport {
    json: String,
    line: String,
}

/// How the pupil search went in one eye's calibration frames: frame rate, per step the frames, those with the pupil
/// and with the upper lid line, why the others had none, the prior resets; the window used, the median pupil
/// position and the window's contrast in the normal frames.
fn diag_report(s: &[Sample]) -> DiagReport {
    let mut labels: Vec<Label> = Vec::new();
    for x in s {
        if !labels.contains(&x.label) {
            labels.push(x.label);
        }
    }
    // Frame interval: the median gap between consecutive frames of a step.
    let mut dt: Vec<f64> = s.windows(2).filter(|w| w[0].label == w[1].label).map(|w| w[1].t - w[0].t).filter(|d| *d > 0.0 && *d < 0.5).collect();
    let fps = 1.0 / vision::median(&mut dt);
    let count = |l: Label, f: &dyn Fn(&Sample) -> bool| s.iter().filter(|x| x.label == l && f(x)).count();
    let no_blob = |x: &Sample, bits: u8| x.seen.miss == Miss::NoBlob && x.seen.rejected & bits != 0;
    let steps: Vec<String> = labels
        .iter()
        .map(|&l| {
            format!(
                "\"{}\": {{\"frames\": {}, \"pupil\": {}, \"lid_line\": {}, \"no_blob\": {}, \"no_blob_edge\": {}, \"no_blob_too_big\": {}, \
\"no_blob_shape\": {}, \"refine_failed\": {}, \"gated\": {}, \"left_edge_pupils\": {}, \"retried\": {}, \"prior_resets\": {}}}",
                l.name(),
                count(l, &|_| true),
                count(l, &|x| x.ok),
                count(l, &|x| x.ok && x.skin.is_finite()),
                count(l, &|x| x.seen.miss == Miss::NoBlob),
                count(l, &|x| no_blob(x, feat::REJ_LEFT | feat::REJ_TOP | feat::REJ_BOTTOM)),
                count(l, &|x| no_blob(x, feat::REJ_BIG)),
                count(l, &|x| no_blob(x, feat::REJ_SHAPE)),
                count(l, &|x| x.seen.miss == Miss::Refine),
                count(l, &|x| x.seen.miss == Miss::Gated),
                count(l, &|x| x.ok && x.seen.left_edge),
                count(l, &|x| x.seen.retried),
                count(l, &|x| x.seen.prior_reset),
            )
        })
        .collect();
    let normal = |x: &Sample| x.label == Label::Normal;
    let (px, _) = med_of(s, |x| (normal(x) && x.ok).then_some(x.seen.cx));
    let (py, _) = med_of(s, |x| (normal(x) && x.ok).then_some(x.seen.cy));
    let (x_min, _) = med_of(s, |x| Some(x.seen.x_min));
    let (xmax, _) = med_of(s, |x| Some(x.seen.xmax));
    let (contrast, _) = med_of(s, |x| normal(x).then_some(x.seen.contrast));
    let json = format!(
        "{{\"fps\": {}, \"search_x_min\": {}, \"search_xmax\": {}, \"normal_pupil_x\": {}, \"normal_pupil_y\": {}, \"normal_contrast\": {}, \
\"steps\": {{{}}}}}",
        json::num(fps),
        json::num(x_min),
        json::num(xmax),
        json::num(px),
        json::num(py),
        json::num(contrast),
        steps.join(", ")
    );
    let n = |f: &dyn Fn(&Sample) -> bool| s.iter().filter(|x| normal(x) && f(x)).count();
    let line = format!(
        "normal without pupil: no blob {} (edge {}, too big {}, shape {}), refine {}, gated {}; prior resets {}; window x {:.0}..{:.0}, \
pupil at ({:.0}, {:.0}), contrast {:.0}, {:.0} fps",
        n(&|x| x.seen.miss == Miss::NoBlob),
        n(&|x| no_blob(x, feat::REJ_LEFT | feat::REJ_TOP | feat::REJ_BOTTOM)),
        n(&|x| no_blob(x, feat::REJ_BIG)),
        n(&|x| no_blob(x, feat::REJ_SHAPE)),
        n(&|x| x.seen.miss == Miss::Refine),
        n(&|x| x.seen.miss == Miss::Gated),
        s.iter().filter(|x| x.seen.prior_reset).count(),
        x_min,
        xmax,
        px,
        py,
        contrast,
        fps
    );
    DiagReport { json, line }
}

/// The per-eye values behind a user calibration (needs this wear's levels): (JSON object, log lines).
pub fn user_report(samples: &[Vec<Sample>; 2], wear: &[WearParams; 2]) -> (String, Vec<String>) {
    let mut eyes = Vec::new();
    let mut lines = Vec::new();
    let mut deltas = [(f64::NAN, f64::NAN); 2];
    let needs = [0, 1].map(|e| UserNeeds::of(&samples[e]));
    for (e, s) in samples.iter().enumerate() {
        let w = &wear[e];
        let need = needs[e];
        let s: Vec<Sample> = s.iter().map(|x| x.rescaled(w.r_px)).collect();
        let (ap_sq, nsq) = med_of(&s, |x| (x.label == Label::Squint).then_some(x.ap));
        // (the look down as the checks take it: `look_down_fresh`)
        let fresh = look_down_fresh(&s);
        let (ap_down, nd) = med_of_picked(&s, &fresh, |x| x.ap);
        let (lower_down, _) = med_of_picked(&s, &fresh, |x| x.lower_px);
        let stale = s.iter().zip(&fresh).filter(|(x, f)| x.label == Label::LookDown && !**f).count();
        let pitch_pts = s.iter().filter(|x| x.ok && x.pitch.is_finite() && x.ap.is_finite() && x.label != Label::Squint).count();
        let f_sq = (ap_sq - w.ap_cl) / (w.ap_n - w.ap_cl);
        deltas[e] = (ap_down - w.ap_n, ap_sq - w.ap_n);
        eyes.push(format!(
            "\"{}\": {{\"f_sq\": {}, \"ap_squint\": {}, \"ap_look_down\": {}, \"ap_normal\": {}, \"look_down_ratio\": {}, \
\"lower_look_down_px\": {}, \"lower_normal_px\": {}, \"squint_frames\": {nsq}, \"look_down_frames\": {nd}, \"look_down_frames_stale\": {stale}, \"pitch_points\": {pitch_pts}}}",
            ["L", "R"][e],
            json::num(f_sq),
            json::num(ap_sq),
            json::num(ap_down),
            json::num(w.ap_n),
            json::num(ap_down / w.ap_n),
            json::num(lower_down),
            json::num(w.lower_px),
        ));
        lines.push(format!(
            "calib user {}: squint depth {:.2} (needs < 0.85), look_down aperture {:.2} of normal (needs <= 0.95), lower lid {:.1} px vs normal {:.1} px (must not move up), pitch points {pitch_pts} (need {}), squint / look_down frames {nsq} / {nd} (need {} / {}; at {:.0} fps; look_down measured where the pupil was before the step, left out: {stale})",
            ["L", "R"][e],
            f_sq,
            ap_down / w.ap_n,
            lower_down,
            w.lower_px,
            need.points,
            need.squint,
            need.look_down,
            need.fps
        ));
    }
    let (dd, ds) = ((deltas[0].0 - deltas[1].0).abs(), (deltas[0].1 - deltas[1].1).abs());
    lines.push(format!("calib user L/R difference: look_down {dd:.2}, squint {ds:.2} (warning at >= 0.2)"));
    let pair = |f: &dyn Fn(&UserNeeds) -> String| format!("[{}, {}]", f(&needs[0]), f(&needs[1]));
    let json = format!(
        "{{{}, \"left_right_difference\": {{\"look_down\": {}, \"squint\": {}}}, \"thresholds\": {{\"f_sq_max\": 0.85, \"look_down_ratio_max\": 0.95, \"left_right_warn\": 0.2, \
\"fps\": {}, \"pitch_points_min\": {}, \"squint_frames_min\": {}, \"look_down_frames_min\": {}, \"rule\": {{\"pitch_points\": {}, \"squint_look_down\": {}}}}}}}",
        eyes.join(", "),
        json::num(dd),
        json::num(ds),
        pair(&|n| json::num(n.fps)),
        pair(&|n| n.points.to_string()),
        pair(&|n| n.squint.to_string()),
        pair(&|n| n.look_down.to_string()),
        NEED_USER_POINTS.json(),
        NEED_USER_STEP.json(),
    );
    (json, lines)
}

/// The collected samples as CSV (one row per eye and frame).
pub fn samples_csv(samples: &[Vec<Sample>; 2]) -> String {
    let mut out = String::from("eye,t,label,ok,skin_up,aperture,pupil_ratio,pitch,lower_px,r,iris_r,pupil_x,pupil_y,miss,rejected,contrast,x_min,prior_reset,upper_frac,lid_edge,skin_up2,upper_frac2\n");
    let f = |v: f64| if v.is_finite() { format!("{v:.5}") } else { String::new() };
    for (e, s) in samples.iter().enumerate() {
        for x in s {
            out += &format!(
                "{},{:.6},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                ["L", "R"][e],
                x.t,
                x.label.name(),
                x.ok as u8,
                f(x.skin),
                f(x.ap),
                f(x.pd),
                f(x.pitch),
                f(x.lower_px),
                f(x.r),
                f(x.iris_r),
                f(x.seen.cx),
                f(x.seen.cy),
                x.seen.miss.name(),
                x.seen.rejected,
                f(x.seen.contrast),
                f(x.seen.x_min),
                x.seen.prior_reset as u8,
                f(x.frac),
                x.edge as u8,
                f(x.skin2),
                f(x.frac2)
            );
        }
    }
    out
}

/// A wear calibration as JSON (for calib_result.json).
pub fn wear_params_json(w: &[WearParams; 2]) -> String {
    format!("{{\"L\": {}, \"R\": {}}}", wear_json(&w[0]), wear_json(&w[1]))
}

/// calib_result.json's `look_down_default` and `look_down_previous` lines (a user calibration's only, else ""): the
/// eyes that went through with the standard look-down correction (`UserOutcome::look_down_default`), and those that
/// kept the previous user calibration's (`UserOutcome::look_down_previous`); all false when it failed.
pub fn look_down_json(user: bool, default: [bool; 2], previous: [bool; 2]) -> String {
    if !user {
        return String::new();
    }
    format!(
        "\n  \"look_down_default\": [{}, {}],\n  \"look_down_previous\": [{}, {}],",
        default[0], default[1], previous[0], previous[1]
    )
}

/// calib_result.json's `squint_default` and `squint_previous` lines (a user calibration's only, else ""): the eyes
/// that went through with the standard squint (`UserOutcome::squint_default`), and those that kept the previous
/// user calibration's (`UserOutcome::squint_previous`); all false when it failed.
pub fn squint_json(user: bool, default: [bool; 2], previous: [bool; 2]) -> String {
    if !user {
        return String::new();
    }
    format!(
        "
  \"squint_default\": [{}, {}],
  \"squint_previous\": [{}, {}],",
        default[0], default[1], previous[0], previous[1]
    )
}

/// A user calibration as JSON (for calib_result.json).
pub fn user_params_json(u: &[UserParams; 2]) -> String {
    format!("{{\"L\": {}, \"R\": {}}}", user_json(&u[0]), user_json(&u[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_measured_iris_comes_only_with_a_whole_pupil_and_enough_rim() {
        let mut f = Features { ok_pupil: true, iris_r: 56.5, iris_n: 4, ..Features::default() };
        assert_eq!(measured_iris_r(&f), 56.5);
        // Too little of the rim seen, no pupil, or a pupil from a search that may not give a whole one: none
        f.iris_n = 3;
        assert!(measured_iris_r(&f).is_nan());
        f.iris_n = 4;
        for change in [0, 1, 2, 3] {
            let mut g = f;
            match change {
                0 => g.ok_pupil = false,
                1 => g.diag.extended = true,
                2 => g.diag.dim = true,
                _ => g.diag.fallback_partial = true,
            }
            assert!(measured_iris_r(&g).is_nan(), "{change}");
        }
        f.iris_r = f64::NAN;
        assert!(measured_iris_r(&f).is_nan());
    }

    #[test]
    fn the_measured_limbus_comes_from_its_own_rays_also_on_the_extended_search() {
        let mut f = Features { ok_pupil: true, iris_r: 70.0, iris_n: 9, limbus_r: 49.5, limbus_n: 5, ..Features::default() };
        assert_eq!((measured_limbus_r(&f), measured_iris_r(&f)), (49.5, 70.0));
        f.limbus_n = 3;
        assert!(measured_limbus_r(&f).is_nan() && measured_iris_r(&f) == 70.0);
        f.limbus_n = 5;
        // A pupil of the extended search (the eye in the temporal shading, the IPD dial narrower than the eyes): the
        // live file's radius, not the running one's
        let mut g = f;
        g.diag.extended = true;
        assert!(measured_limbus_r(&g) == 49.5 && measured_iris_r(&g).is_nan());
        for change in [0, 1, 2] {
            let mut g = f;
            match change {
                0 => g.ok_pupil = false,
                1 => g.diag.dim = true,
                _ => g.diag.fallback_partial = true,
            }
            assert!(measured_limbus_r(&g).is_nan(), "{change}");
        }
    }

    #[test]
    fn wide_gate_needs_100_ms_above_half_and_stays_on_down_to_the_off_level() {
        let mut g = WideGate::default();
        let n = frames_in(WIDE_ON_S, FPS, 2);
        assert_eq!(n, 9, "9 frames at 90 fps");
        // A spike shorter than 100 ms is capped at the off level.
        let spike: Vec<f64> = (0..8).map(|_| g.step(0.9, n)).collect();
        assert!(spike.iter().all(|&v| v == WIDE_OFF), "{spike:?}");
        assert_eq!(g.step(0.2, n), 0.2);
        // A held widen comes through on its 9th frame and stays while above the off level.
        let held: Vec<f64> = (0..9).map(|_| g.step(0.8, n)).collect();
        assert_eq!(held[7], WIDE_OFF);
        assert_eq!(held[8], 0.8);
        assert_eq!(g.step(0.4, n), 0.4);
        assert_eq!(g.step(0.29, n), 0.29);
        // Below the off level it has to wait again.
        assert_eq!(g.step(0.9, n), WIDE_OFF);
        // At 15 fps the 100 ms are 2 frames (a single frame is still capped).
        let n = frames_in(WIDE_ON_S, 15.0, 2);
        let mut g = WideGate::default();
        assert_eq!([g.step(0.8, n), g.step(0.8, n)], [WIDE_OFF, 0.8]);
    }

    /// A frame for WideLine: the usual line `first` and a firm margin `margin` above the pupil's centre (200), in iris
    /// radii of 50 px (NaN: none).
    fn wide_frame(first: f64, margin: f64) -> Features {
        Features {
            ok_pupil: true,
            pupil_cy: 200.0,
            upper_skin_y: 200.0 - first * 50.0,
            wide_skin_y: 200.0 - margin * 50.0,
            ..Features::default()
        }
    }

    /// One WideLine frame at 90 fps, the gaze level, the normal level 0.9 R.
    fn wide_step(w: &mut WideLine, f: &Features) -> f64 {
        w.line(f, 50.0, -5.0, -5.0, 0.9 * 50.0, 1.0 / FPS)
    }

    /// A widen: the margin at `margin` R on every third frame for `n` frames, the usual line at 0.9 R.
    fn wide_widen(w: &mut WideLine, margin: f64, n: usize) -> Vec<f64> {
        (0..n).map(|i| wide_step(w, &if i % 3 == 0 { wide_frame(0.9, margin) } else { wide_frame(0.9, f64::NAN) })).collect()
    }

    #[test]
    fn the_wide_line_holds_the_margin_between_the_frames_that_have_it_and_only_with_a_level_gaze() {
        let (usual, margin) = (200.0 - 0.9 * 50.0, 200.0 - 1.3 * 50.0);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let none = wide_frame(0.9, f64::NAN);
        let mut w = WideLine::new();
        let out = wide_widen(&mut w, 1.3, 90);
        // The margin's own height on the frames that have it; on the others the usual line until the share has risen to
        // WIDE_LINE_ON (25 frames), the margin's height after it.
        assert!(near(out[0], margin) && near(out[1], usual) && near(out[3], margin), "{out:?}");
        assert!(w.held && out[60..].iter().all(|&y| near(y, margin)), "{out:?}");
        // Without margins it is not taken after WIDE_LINE_QUIET_S of them (22 frames since the last one), though the
        // share is still above WIDE_LINE_OFF, and the next margin takes it up again at once.
        let after: Vec<f64> = (0..30).map(|_| wide_step(&mut w, &none)).collect();
        let (held, let_go) = after.split_at(20);
        assert!(held.iter().all(|&y| near(y, margin)) && let_go.iter().all(|&y| near(y, usual)), "{after:?}");
        assert!(w.held && w.share >= WIDE_LINE_OFF, "{w:?}");
        assert!(near(wide_step(&mut w, &wide_frame(0.9, 1.3)), margin) && near(wide_step(&mut w, &none), margin));
        // Frames without a pupil bring the share down too: a blink (0.2 s) keeps the hold, a close (3 s) ends it, and
        // its height is forgotten then.
        let shut = Features { ok_pupil: false, ..Features::default() };
        wide_widen(&mut w, 1.3, 90);
        (0..18).for_each(|_| _ = wide_step(&mut w, &shut));
        assert!(near(wide_step(&mut w, &none), margin), "{w:?}");
        (0..270).for_each(|_| _ = wide_step(&mut w, &shut));
        assert!(!w.held && w.height.is_nan() && near(wide_step(&mut w, &none), usual), "{w:?}");
        // A look down (Valve pitch 40 degrees under the typical one) is the usual line, and forgets the margin.
        let mut w = WideLine::new();
        wide_widen(&mut w, 1.3, 90);
        assert!(near(w.line(&wide_frame(0.9, 1.3), 50.0, -45.0, -5.0, 45.0, 1.0 / FPS), usual));
        assert!(!w.held && near(wide_step(&mut w, &none), usual));
        // A squint (the usual line 0.25 R under the normal level) too, even with a margin on the frame.
        let mut w = WideLine::new();
        wide_widen(&mut w, 1.3, 90);
        assert!(near(wide_step(&mut w, &wide_frame(0.65, 1.3)), 200.0 - 0.65 * 50.0));
        // Before the wearer's typical pitch is known the usual line is all there is.
        let mut w = WideLine::new();
        assert!((0..90).all(|_| near(w.line(&wide_frame(0.9, 1.3), 50.0, -5.0, f64::NAN, 45.0, 1.0 / FPS), usual)));
    }

    #[test]
    fn a_weak_line_and_a_usual_line_on_the_raised_lid_keep_a_hold_and_start_none() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let weak = Features { wide_skin_y: f64::NAN, wide_weak_y: 200.0 - 1.3 * 50.0, ..wide_frame(0.9, f64::NAN) };
        let none = wide_frame(0.9, f64::NAN);
        // Weak lines alone, on every third frame for two seconds: no hold, the usual line all along.
        let mut w = WideLine::new();
        let out: Vec<f64> = (0..180).map(|i| wide_step(&mut w, if i % 3 == 0 { &weak } else { &none })).collect();
        assert!(out.iter().all(|&y| near(y, 200.0 - 0.9 * 50.0)) && !w.held && w.share == 0.0, "{w:?}");
        // The usual line on a raised lid (1.7 R, over feat::WIDE_LINE_FIRST) alone: no hold either.
        let lid = wide_frame(1.7, f64::NAN);
        let out: Vec<f64> = (0..180).map(|_| wide_step(&mut w, &lid)).collect();
        assert!(out.iter().all(|&y| near(y, 200.0 - 1.7 * 50.0)) && !w.held && w.share == 0.0, "{w:?}");
        // A firm margin starts the hold; weak lines then keep it, with the margin's height on their frames and between.
        let mut w = WideLine::new();
        wide_widen(&mut w, 1.3, 90);
        let out: Vec<f64> = (0..180).map(|i| wide_step(&mut w, if i % 3 == 0 { &weak } else { &none })).collect();
        assert!(out.iter().all(|&y| near(y, 200.0 - 1.3 * 50.0)) && w.held, "{w:?}");
        // So does the raised lid's usual line, flickering with the iris's top (1.0 R) and a margin found from there
        // (1.36 R): the lid's height once held, the line between never.
        let out: Vec<f64> =
            (0..180).map(|i| wide_step(&mut w, &if i % 2 == 0 { lid } else { wide_frame(1.0, 1.36) })).collect();
        assert!(w.held && out[150..].iter().all(|&y| (y - (200.0 - 1.7 * 50.0)).abs() < 1.0), "{out:?}");
    }

    #[test]
    fn a_margin_at_a_height_seen_lately_with_no_hold_on_starts_nothing() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let usual = 200.0 - 0.9 * 50.0;
        // A fold above a relaxed lid: found on every tenth frame at one height (1.2 R), too seldom for a hold. Its
        // first sightings are taken on their frames; from WIDE_LINE_RECENT_S on, the same height is old and not taken.
        let mut w = WideLine::new();
        let out: Vec<f64> =
            (0..270).map(|i| wide_step(&mut w, &wide_frame(0.9, if i % 10 == 0 { 1.2 } else { f64::NAN }))).collect();
        assert!(near(out[0], 200.0 - 1.2 * 50.0) && near(out[40], 200.0 - 1.2 * 50.0), "{out:?}");
        assert!(out[60..].iter().all(|&y| near(y, usual)) && !w.held, "{out:?}");
        // A margin at a new height (1.3 R, 0.1 R above the fold) is taken, and a widen there starts a hold.
        assert!(near(wide_step(&mut w, &wide_frame(0.9, 1.3)), 200.0 - 1.3 * 50.0));
        let out = wide_widen(&mut w, 1.3, 90);
        assert!(w.held && near(out[89], 200.0 - 1.3 * 50.0), "{w:?}");
        // The fold's height again within WIDE_LINE_NOVEL_S, with no hold on: still nothing
        let mut w = WideLine::new();
        (0..90).for_each(|i| _ = wide_step(&mut w, &wide_frame(0.9, if i % 10 == 0 { 1.2 } else { f64::NAN })));
        (0..90).for_each(|_| _ = wide_step(&mut w, &wide_frame(0.9, f64::NAN)));
        assert!(near(wide_step(&mut w, &wide_frame(0.9, 1.2)), usual), "{w:?}");
        // ... and after it, new again
        (0..270).for_each(|_| _ = wide_step(&mut w, &wide_frame(0.9, f64::NAN)));
        assert!(near(wide_step(&mut w, &wide_frame(0.9, 1.2)), 200.0 - 1.2 * 50.0), "{w:?}");
    }

    #[test]
    fn a_second_widen_at_the_same_height_soon_after_the_first_starts_its_own_hold() {
        // Two widens 1.5 s apart, both with the margin at 1.3 R: the first one's margins went into the history only
        // until its hold started, and the start of a hold clears them, so the second one is new.
        let mut w = WideLine::new();
        wide_widen(&mut w, 1.3, 90);
        assert!(w.held);
        (0..135).for_each(|_| _ = wide_step(&mut w, &wide_frame(0.9, f64::NAN)));
        assert!(!w.held, "{w:?}");
        let out = wide_widen(&mut w, 1.3, 90);
        assert!(w.held && (out[89] - (200.0 - 1.3 * 50.0)).abs() < 1e-9, "{w:?}");
    }

    #[test]
    fn the_novelty_history_takes_no_frame_without_a_pupil_or_with_a_partial_one_and_a_relearn_or_new_wear_clears_it() {
        let mut partial = wide_frame(0.9, 1.2);
        partial.diag.fallback_partial = true;
        let mut w = WideLine::new();
        // A partial pupil of the fallback levels is a frame without a pupil here: the usual line, nothing kept
        assert_eq!(wide_step(&mut w, &partial), partial.upper_skin_y);
        assert!(w.seen.is_empty() && w.share == 0.0, "{w:?}");
        // A margin seen with no hold on goes into the history; a look away ends a hold but keeps it, so the fold seen
        // before it is still seen before after it
        let mut w = WideLine::new();
        (0..90).for_each(|i| _ = wide_step(&mut w, &wide_frame(0.9, if i % 10 == 0 { 1.2 } else { f64::NAN })));
        let kept = w.seen.len();
        assert!(kept > 0);
        w.line(&wide_frame(0.9, 1.2), 50.0, -45.0, -5.0, 45.0, 1.0 / FPS);
        assert!(w.seen.len() == kept && !w.held, "{w:?}");
        assert_eq!(wide_step(&mut w, &wide_frame(0.9, 1.2)), 200.0 - 0.9 * 50.0);
        // A relearn of the engine's levels clears it, and a new wear (reset) does too
        let mut e = EyeEngine::default();
        wide_step(&mut e.wide_line, &wide_frame(0.9, 1.2));
        assert_eq!(e.wide_line.seen.len(), 1);
        e.relearn();
        assert!(e.wide_line.seen.is_empty());
        wide_step(&mut e.wide_line, &wide_frame(0.9, 1.2));
        e.reset();
        assert!(e.wide_line.seen.is_empty());
    }

    /// An eye with a raised lid: the pupil (12, radius 25) at (250, 200) in a lit iris (170, radius 55) on sclera (200),
    /// the iris's top 1.0 R above the pupil's centre (the usual line's step, 30 grey levels), and the lid's margin, a
    /// step half as strong, at row 120 (skin 215 above it).
    fn raised_lid_frame() -> Vec<u8> {
        let mut img = vec![0u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 0..vision::W {
                let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                img[y * vision::W + x] = if x >= 350 {
                    4
                } else if d < 25.0 {
                    12
                } else if d < 55.0 {
                    170
                } else if y < 120 {
                    215
                } else {
                    200
                };
            }
        }
        img
    }

    #[test]
    fn the_wide_line_lifts_the_skin_line_with_the_trial_on_and_the_open_eye_levels_learn_from_the_usual_line() {
        let wp = WearParams { r_px: 55.0, b_n: 0.9, b_w: 1.3, ap_n: 1.441, ap_cl: 0.561, pitch_n: -14.0, lower_px: 250.0 };
        let on = Params { wear: Some(wp), tune: Tune { wide_line: true, ..Tune::default() }, ..Params::default() };
        let off = Params { wear: Some(wp), ..Params::default() };
        let (mut a, mut b) = (EyeEngine::default(), EyeEngine::default());
        a.seed(&wp);
        b.seed(&wp);
        let img = raised_lid_frame();
        let (mut oa, mut ob) = (None, None);
        for k in 0..180 {
            let t = k as f64 / FPS;
            oa = Some(a.process(&img, f64::NAN, t, &on));
            ob = Some(b.process(&img, f64::NAN, t, &off));
        }
        let (oa, ob) = (oa.unwrap(), ob.unwrap());
        assert!((oa.f.wide_skin_y - 120.0).abs() < 3.0 && ob.f.wide_skin_y.is_nan(), "{oa:?}");
        assert!(oa.skin_lift > 20.0 && ob.skin_lift == 0.0 && oa.skin_up > ob.skin_up + 0.3, "{oa:?} {ob:?}");
        assert!(oa.eye_wide > ob.eye_wide, "{} {}", oa.eye_wide, ob.eye_wide);
        // The levels learnt the same either way: from the usual line, not the lifted one; and a calibration's sample
        // takes the usual line too
        assert_eq!(a.base.b, b.base.b);
        assert!(oa.skin_usual == ob.skin_up && ob.skin_usual == ob.skin_up, "{} {}", oa.skin_usual, ob.skin_up);
        let t = 179.0 / FPS;
        assert_eq!(Sample::from_out(Label::Widen, &oa, t).skin, Sample::from_out(Label::Widen, &ob, t).skin);
    }

    #[test]
    fn durations_turn_into_the_old_frame_counts_at_90_fps() {
        let at = |s: f64, min: u32| [90.0, 72.0, 45.0, 18.0, 15.0].map(|fps| frames_in(s, fps, min));
        assert_eq!(at(HOLD_S, 1), [6, 5, 3, 1, 1]);
        assert_eq!(at(PUPIL_SETTLE_S, 1), [27, 22, 14, 5, 5]);
        assert_eq!(at(PRIOR_RESET_S, 2), [10, 8, 5, 2, 2]);
        assert_eq!(at(CLOSED_NO_PUPIL_S, 2), [3, 2, 2, 2, 2]);
        assert_eq!(at(WIDE_ON_S, 2), [9, 7, 5, 2, 2]);
        assert_eq!(at(MEDIAN_S, 3).map(|n| n | 1), [5, 5, 3, 3, 3]);
        assert_eq!(at(0.5, 1), [45, 36, 23, 9, 8]);
    }

    #[test]
    fn frame_rate_comes_from_the_frame_times() {
        let rate = |fps: f64, n: usize, lost: &[usize]| {
            let mut r = FrameRate::default();
            for k in (0..n).filter(|k| !lost.contains(k)) {
                r.push(1000.0 + k as f64 / fps + (k % 3) as f64 * 3e-5);
            }
            r.fps()
        };
        assert_eq!(rate(15.0, 4, &[]), FPS, "too few frames yet: the default");
        assert_eq!(rate(15.0, 40, &[]), 15.0);
        assert_eq!(rate(72.0, 40, &[]), 72.0);
        assert_eq!(rate(90.0, 100, &[50, 51, 70]), 90.0, "lost frames do not change it");
        assert_eq!(rate(120.0, 100, &[]), 120.0);
        // A long gap (frames stopped) is not an interval.
        let mut r = FrameRate::default();
        for k in 0..40 {
            r.push(if k < 20 { k as f64 / 15.0 } else { 100.0 + k as f64 / 15.0 });
        }
        assert_eq!(r.fps(), 15.0);
    }

    fn samples(label: Label, n: usize, skin: f64, ap: f64, pitch: f64, lower: f64, ok: bool) -> Vec<Sample> {
        (0..n)
            .map(|i| Sample {
                label,
                ok,
                skin,
                ap: ap + (i % 3) as f64 * 0.001,
                pd: 0.9,
                pitch: pitch + (i % 5) as f64,
                lower_px: lower,
                r: 55.0,
                iris_r: if ok { 55.0 } else { f64::NAN },
                t: i as f64 / 90.0,
                seen: Seen::default(),
                frac: 1.0,
                edge: false,
                skin2: f64::NAN,
                frac2: f64::NAN,
                anchor_t: if ok { i as f64 / 90.0 } else { f64::NAN },
            })
            .collect()
    }

    /// One eye's wear steps with a user's levels: normal 1.0 R, closed aperture 0.56, and the given widen frames.
    fn wear_eye_with_widen(widen: &[(usize, f64)]) -> Vec<Sample> {
        let mut eye = samples(Label::Normal, 300, 1.0, 1.7, -14.0, 250.0, true);
        for &(n, skin) in widen {
            eye.extend(samples(Label::Widen, n, skin, 2.4, -14.0, 252.0, true));
        }
        eye.extend(samples(Label::Close, 80, f64::NAN, 0.56, -14.0, 240.0, false));
        eye
    }

    #[test]
    fn widen_frames_with_the_lid_line_below_normal_are_left_out() {
        // A user's guided capture of 2026-10-17: in some widen frames the line found is the search band's floor
        // (-0.35 R) or the pupil's upper rim (+0.45 R), not the widened lid (1.85 R). Taken together their median
        // was the rim (0.45), below normal: no widen. Without them it is the lid.
        let faint = wear_eye_with_widen(&[(90, 1.85), (60, -0.35), (50, 0.45)]);
        let both = [faint.clone(), faint];
        let (w, measured) = fit_wear(&both, [0.19; 2]).unwrap();
        assert!(measured);
        assert!((w[0].b_w - 1.85).abs() < 1e-9 && (w[0].b_n - 1.0).abs() < 1e-9, "{:?}", w[0]);
        // The report has the same widen level, and how many frames were left out.
        let (report, lines) = wear_report(&both);
        assert!(report.contains("\"widen_step\": 0.85") && report.contains("\"widen_frames_below_normal\": 110"), "{report}");
        assert!(lines[0].contains("widen 90 (need ") && lines[0].contains("widen below normal left out 110,"), "{}", lines[0]);
        // The same user's wear calibration of 2026-10-14 (-0.398 on both eyes): mostly the floor, too few frames left for a
        // widen. It falls back to the usual step as it did before, and does not fail.
        let floor = wear_eye_with_widen(&[(50, 1.85), (150, -0.398)]);
        let (w, measured) = fit_wear(&[floor.clone(), floor], [0.19; 2]).unwrap();
        assert!(!measured && (w[0].b_w - w[0].b_n - 0.19).abs() < 1e-9, "{:?}", w[0]);
        // A wearer whose lid line is found: a few frames a little under normal (a weak start, a half blink) stay in,
        // and the widen level is the plain median as before.
        let usual = wear_eye_with_widen(&[(150, 1.25), (30, 1.2), (20, 0.85)]);
        let (w, measured) = fit_wear(&[usual.clone(), usual.clone()], [0.19; 2]).unwrap();
        let (plain, n) = med_of(&usual, |x| (x.label == Label::Widen && x.ok).then_some(x.skin));
        assert!(measured && n == 200 && w[0].b_w == plain && (plain - 1.25).abs() < 1e-9, "{:?}", w[0]);
        assert!(wear_report(&[usual.clone(), usual]).0.contains("\"widen_frames_below_normal\": 0"));
    }

    /// One eye's wear steps: normal 1.0 R, then widen steps at the given (frames, line) with 100 normal frames before
    /// each, then closed 0.56; times run on at 90 fps.
    fn wear_eye_with_widen_steps(steps: &[(usize, f64)]) -> Vec<Sample> {
        let mut eye = samples(Label::Normal, 300, 1.0, 1.7, -14.0, 250.0, true);
        for &(n, skin) in steps {
            eye.extend(samples(Label::Normal, 100, 1.0, 1.7, -14.0, 250.0, true));
            eye.extend(samples(Label::Widen, n, skin, 2.4, -14.0, 252.0, true));
        }
        eye.extend(samples(Label::Close, 80, f64::NAN, 0.56, -14.0, 240.0, false));
        for (i, x) in eye.iter_mut().enumerate() {
            x.t = i as f64 / 90.0;
        }
        eye
    }

    #[test]
    fn the_widen_level_is_the_lowest_widen_steps_own() {
        // A tester with prescription inserts (2026-10-23): the left eye's line at 1.81 R in the first widen step and at
        // 1.11 / 1.08 R in the other two. Here the median over all of them would be 1.11, a step of 0.11 that the third
        // step rises only 0.08 of; the lowest step's median is 1.08.
        let eye = wear_eye_with_widen_steps(&[(198, 1.81), (198, 1.11), (198, 1.08)]);
        assert_eq!(widen_step_levels(&eye, 1.0), vec![1.81, 1.11, 1.08]);
        assert_eq!(widen_level(&eye, 1.0), (1.08, 594), "every frame with a line still counts toward NEED_WIDEN");
        let both = [eye.clone(), eye];
        let (w, measured) = fit_wear(&both, [0.19; 2]).unwrap();
        assert!(measured && (w[0].b_w - 1.08).abs() < 1e-9, "{:?}", w[0]);
        let (report, lines) = wear_report(&both);
        assert!(report.contains("\"widen_step\": 0.08") && report.contains("\"widen_step_levels\": [1.81, 1.11, 1.08]"), "{report}");
        assert!(lines[0].contains("widen below normal left out 0, widen by step 1.810 / 1.110 / 1.080, widen from main"), "{}", lines[0]);
        // A step with fewer than WIDEN_STEP_MIN_FRAMES lines (a widen held for a moment, or mostly lines below normal)
        // does not decide it; its frames still count in the median over all.
        let short = wear_eye_with_widen_steps(&[(29, 1.05), (198, 1.3), (198, 1.4)]);
        assert_eq!((widen_step_levels(&short, 1.0), widen_level(&short, 1.0)), (vec![1.3, 1.4], (1.3, 425)));
        let mut low = wear_eye_with_widen_steps(&[(198, 1.3), (198, 1.4)]);
        for x in low.iter_mut().filter(|x| x.label == Label::Widen && x.skin == 1.3).skip(WIDEN_STEP_MIN_FRAMES - 1) {
            x.skin = 0.5;
        }
        assert_eq!(widen_step_levels(&low, 1.0), vec![1.4]);
        // No step with enough lines: the median over all of them, as before.
        let few = wear_eye_with_widen_steps(&[(25, 1.2), (25, 1.3), (25, 1.4)]);
        assert!(widen_step_levels(&few, 1.0).is_empty());
        assert_eq!(widen_level(&few, 1.0), (1.3, 75));
        assert!(wear_report(&[few.clone(), few]).1[0].contains("widen by step none,"));
        // Widen frames more than WIDEN_STEP_GAP_S apart are two steps even with nothing between them.
        let mut gap = samples(Label::Widen, 60, 1.2, 2.4, -14.0, 252.0, true);
        gap.extend(samples(Label::Widen, 60, 1.5, 2.4, -14.0, 252.0, true));
        for (i, x) in gap.iter_mut().enumerate() {
            x.t = i as f64 / 90.0 + if i >= 60 { 0.6 } else { 0.0 };
        }
        assert_eq!(widen_step_levels(&gap, 1.0), vec![1.2, 1.5]);
        // One widen step: its median, as before.
        let one = wear_eye_with_widen_steps(&[(198, 1.25)]);
        assert_eq!(widen_level(&one, 1.0), (1.25, 198));
    }

    /// `n` widen frames whose usual band has no line near normal (skin NaN, as when the line was pushed against the
    /// band's edge) and whose higher band has the line at `skin2` (+ a little jitter), inlier share `frac2`.
    fn widen_high(n: usize, skin2: f64, frac2: f64) -> Vec<Sample> {
        let mut v = samples(Label::Widen, n, f64::NAN, 2.4, -14.0, 252.0, true);
        for (i, x) in v.iter_mut().enumerate() {
            (x.edge, x.skin2, x.frac2) = (true, skin2 + (i % 3) as f64 * 0.01, frac2);
        }
        v
    }

    /// One eye's wear steps: normal 1.0 R, closed 0.56, and the given widen frames.
    fn wear_widen(widen: Vec<Sample>) -> Vec<Sample> {
        let mut eye = samples(Label::Normal, 300, 1.0, 1.7, -14.0, 250.0, true);
        eye.extend(widen);
        eye.extend(samples(Label::Close, 80, f64::NAN, 0.56, -14.0, 240.0, false));
        eye
    }

    #[test]
    fn a_widened_lid_above_the_band_is_measured_in_the_higher_band() {
        // A user's 0.7.9 wear calibration (2026-10-17): during the widen the lid line never entered the band; the
        // search found its bottom edge (now no line) or the floor (-0.3). The higher band has the lid at 1.9.
        let mut widen = widen_high(250, 1.9, 0.85);
        widen.extend(samples(Label::Widen, 100, -0.3, 2.4, -14.0, 252.0, true));
        let eye = wear_widen(widen);
        let wf = widen_fit(&eye, 1.0, 60);
        assert_eq!((wf.source, wf.with_pupil, wf.low, wf.high_good, wf.high_used), (WidenSource::Upper, 350, 350, 250, 250));
        assert!((wf.b_w - 1.91).abs() < 1e-9, "{wf:?}");
        let both = [eye.clone(), eye];
        let (w, measured) = fit_wear(&both, [0.19; 2]).unwrap();
        assert!(measured && (w[0].b_w - 1.91).abs() < 1e-9, "{:?}", w[0]);
        let (report, lines) = wear_report(&both);
        assert!(report.contains("\"widen_source\": \"upper\"") && report.contains("\"widen_frames_upper_used\": 250"), "{report}");
        assert!(report.contains("\"widen_frames_below_normal\": 100"), "the existing key counts as before: {report}");
        assert!(lines[0].contains("widen from upper (no line near normal 350 of 350, upper good 250 / used 250)"), "{}", lines[0]);
        // The CSV has the new columns: this frame's line share, the edge flag, the higher band's line.
        let csv = samples_csv(&both);
        assert!(csv.lines().next().unwrap().ends_with(",prior_reset,upper_frac,lid_edge,skin_up2,upper_frac2"));
        assert!(csv.lines().any(|l| l.starts_with("L,") && l.contains(",widen,") && l.ends_with(",1.00000,1,1.90000,0.85000")), "{csv}");
    }

    #[test]
    fn the_higher_band_is_not_used_when_most_widen_frames_have_the_lid() {
        // The developer's calibrations: the lid in the band, a few frames of a half blink below normal (at most 15 of
        // 396). Whatever the higher band sees (here a brow at 2.4 in every frame), the widen level is 0.7.9's.
        let mut widen = samples(Label::Widen, 381, 1.25, 2.4, -14.0, 252.0, true);
        widen.extend(samples(Label::Widen, 15, 0.6, 1.2, -14.0, 252.0, true));
        for x in &mut widen {
            (x.skin2, x.frac2) = (2.4, 0.95);
        }
        let eye = wear_widen(widen);
        let wf = widen_fit(&eye, 1.0, 60);
        let (plain, n) = widen_level(&eye, 1.0);
        assert_eq!((wf.source, wf.low, wf.b_w, wf.n), (WidenSource::Main, 15, plain, n));
        assert!((plain - 1.25).abs() < 1e-9 && n == 381);
        let both = [eye.clone(), eye];
        assert!(wear_report(&both).0.contains("\"widen_source\": \"main\""));
        // Half of them low is enough to look higher (WIDEN_LOW_SHARE), less is not.
        let mut half = samples(Label::Widen, 100, 1.25, 2.4, -14.0, 252.0, true);
        half.extend(widen_high(99, 1.9, 0.85));
        assert_eq!(widen_fit(&wear_widen(half.clone()), 1.0, 60).source, WidenSource::Main);
        half.extend(widen_high(1, 1.9, 0.85));
        assert_eq!(widen_fit(&wear_widen(half), 1.0, 60).source, WidenSource::Upper);
    }

    #[test]
    fn without_a_good_line_in_the_higher_band_the_widen_falls_back_as_before() {
        // Nothing found up there: as 0.7.9 (too few frames near normal: the usual step).
        let mut widen = widen_high(250, f64::NAN, f64::NAN);
        widen.extend(samples(Label::Widen, 50, 1.85, 2.4, -14.0, 252.0, true));
        let eye = wear_widen(widen);
        let wf = widen_fit(&eye, 1.0, 60);
        assert_eq!((wf.source, wf.high_good, wf.n), (WidenSource::Fallback, 0, 50));
        let (w, measured) = fit_wear(&[eye.clone(), eye.clone()], [0.19; 2]).unwrap();
        assert!(!measured && (w[0].b_w - w[0].b_n - 0.19).abs() < 1e-9, "{:?}", w[0]);
        assert!(wear_report(&[eye.clone(), eye]).0.contains("\"widen_source\": \"fallback\""));
        let fit = |widen: Vec<Sample>| widen_fit(&wear_widen(widen), 1.0, 60);
        // Weak lines (another line the search settled on) do not count.
        assert_eq!(fit(widen_high(250, 1.9, 0.5)).source, WidenSource::Fallback);
        // Nor one more than 1.5 R above normal (a brow).
        assert_eq!(fit(widen_high(250, 2.6, 0.9)).source, WidenSource::Fallback);
        // Nor a line that jumps from frame to frame.
        let mut jumpy = widen_high(250, 1.9, 0.9);
        for (i, x) in jumpy.iter_mut().enumerate() {
            x.skin2 = 1.7 + 0.3 * (i % 3) as f64;
        }
        assert_eq!(fit(jumpy).source, WidenSource::Fallback);
        // Nor a line the higher band also finds in the normal frames (a crease): there whether widened or not.
        let mut eye = wear_widen(widen_high(250, 1.9, 0.9));
        for x in eye.iter_mut().filter(|x| x.label == Label::Normal).take(100) {
            (x.skin2, x.frac2) = (1.95, 0.9);
        }
        let wf = widen_fit(&eye, 1.0, 60);
        assert_eq!((wf.source, wf.high_good, wf.high_used), (WidenSource::Fallback, 250, 0), "{wf:?}");
        assert!((wf.fixed - 1.95).abs() < 1e-9);
        // In a few normal frames only, it is not a fixed line.
        let mut eye = wear_widen(widen_high(250, 1.9, 0.9));
        for x in eye.iter_mut().filter(|x| x.label == Label::Normal).take(50) {
            (x.skin2, x.frac2) = (1.95, 0.9);
        }
        assert_eq!(widen_fit(&eye, 1.0, 60).source, WidenSource::Upper);
    }

    #[test]
    fn widen_lines_above_the_higher_bands_normal_line_give_its_rise() {
        // A tester with lens inserts (a recording of 2026-10-23): normal level 0.73 (the lid's edge), and the higher
        // band finds the tips of the upper lashes in both steps, 1.69 in the normal frames (weaker lines, share 0.64)
        // and 2.0 in the widen ones. The step is their rise (0.31), not 2.0 - 0.73.
        let mut eye = samples(Label::Normal, 300, 0.73, 1.7, -14.0, 250.0, true);
        for x in eye.iter_mut() {
            (x.skin2, x.frac2) = (1.69, 0.64);
        }
        eye.extend(widen_high(250, 2.0, 0.85));
        eye.extend(samples(Label::Close, 80, f64::NAN, 0.56, -14.0, 240.0, false));
        let wf = widen_fit(&eye, 0.73, 60);
        assert_eq!(wf.source, WidenSource::Upper);
        assert!(wf.fixed.is_nan() && (wf.rose_from - 1.69).abs() < 1e-9, "{wf:?}");
        assert!((wf.b_w - (0.73 + 2.01 - 1.69)).abs() < 1e-9, "{wf:?}");
        let both = [eye.clone(), eye.clone()];
        let (w, measured) = fit_wear(&both, [0.19; 2]).unwrap();
        assert!(measured && (w[0].b_w - w[0].b_n - 0.32).abs() < 1e-9, "{:?}", w[0]);
        let (report, lines) = wear_report(&both);
        assert!(report.contains("\"widen_upper_rose_from\": 1.69") && report.contains("\"widen_step_max\": 1.1"), "{report}");
        assert!(lines[0].contains("upper good 250 / used 250, rose from 1.690)"), "{}", lines[0]);
        // In too few normal frames (under WIDEN_HIGH_FIXED_SHARE), or as weak as another line the search settled on,
        // it is not a level to rise from: the widen level is the higher band's own, as before.
        let mut few = eye.clone();
        for x in few.iter_mut().filter(|x| x.label == Label::Normal).skip(50) {
            (x.skin2, x.frac2) = (f64::NAN, f64::NAN);
        }
        assert!((widen_fit(&few, 0.73, 60).b_w - 2.01).abs() < 1e-9);
        let mut weak = eye.clone();
        for x in weak.iter_mut().filter(|x| x.label == Label::Normal) {
            x.frac2 = 0.45;
        }
        assert!(widen_fit(&weak, 0.73, 60).rose_from.is_nan());
        // A widen line below the normal frames' line (a crease or brow up there) is the lid itself: as before.
        let mut crease = eye.clone();
        for x in crease.iter_mut().filter(|x| x.label == Label::Normal) {
            x.skin2 = 2.3;
        }
        let wf = widen_fit(&crease, 0.73, 60);
        assert!(wf.rose_from.is_nan() && (wf.b_w - 2.01).abs() < 1e-9, "{wf:?}");
    }

    #[test]
    fn a_widen_step_above_the_largest_is_not_a_widen() {
        // Two different lines for the normal and the widen level (the same tester's recording of 2026-10-23
        // replayed before WIDEN_HIGH_REF_FRAC: 1.30 / 1.15). The eye goes through with the usual step, as for a
        // widen not caught, and the step stays out of the history.
        let eye = wear_eye_with_widen(&[(250, 2.2)]);
        let (w, measured) = fit_wear(&[eye.clone(), eye.clone()], [0.25; 2]).unwrap();
        assert!(!measured && (w[0].b_w - w[0].b_n - 0.25).abs() < 1e-9, "{:?}", w[0]);
        let out = fit_wear_settled(&[eye.clone(), eye], [0.25; 2], [None; 2], None).unwrap();
        assert_eq!(out.message, "校正できた（見開きは取れなかったので、いつもの幅を使うよ）");
        assert!(!out.for_history());
        // Up to MAX_WIDEN_STEP it is measured.
        let eye = wear_eye_with_widen(&[(250, 1.0 + MAX_WIDEN_STEP)]);
        assert!(fit_wear(&[eye.clone(), eye], [0.25; 2]).unwrap().1);
        // Steps above HISTORY_MAX_WIDEN_STEP in a history (0.8.2-beta.1 saved 1.165 / 1.054) are left out of its
        // median; with none other, the default.
        let rec = |step| WearRecord { step, gap: 1.0, r_px: 55.0 };
        let mut file = CalibFile::default();
        for (i, s) in [0.3, 1.165, 1.2, 0.25, 1.1].into_iter().enumerate() {
            file.history.push((format!("t{i}"), [rec(s), rec(s)]));
        }
        assert!((file.history_params().unwrap()[0].step - 0.275).abs() < 1e-9);
        file.history.retain(|h| h.1[0].step > 1.0);
        assert_eq!(file.history_params().unwrap()[0].step, DEFAULT_WIDEN_STEP);
    }

    #[test]
    fn fits_wear_and_user_and_round_trips_json() {
        let mut eye = Vec::new();
        eye.extend(samples(Label::Normal, 300, 0.73, 1.44, -14.0, 250.0, true));
        eye.extend(samples(Label::Widen, 200, 0.93, 1.6, -14.0, 252.0, true));
        eye.extend(samples(Label::Close, 80, f64::NAN, 0.56, -14.0, 240.0, false));
        let both = [eye.clone(), eye];
        let (w, measured) = fit_wear(&both, [0.19; 2]).unwrap();
        assert!(measured);
        assert!((w[0].b_w - w[0].b_n - 0.2).abs() < 1e-9 && (w[0].ap_n - 1.441).abs() < 0.002);
        // No widen caught on the right eye: still a calibration, with the fallback step there and nothing measured.
        let mut flat = both[1].clone();
        for x in flat.iter_mut().filter(|x| x.label == Label::Widen) {
            x.skin = 0.74;
        }
        let (wp, measured) = fit_wear(&[both[0].clone(), flat.clone()], [0.19, 0.21]).unwrap();
        assert!(!measured && (wp[1].b_w - wp[1].b_n - 0.21).abs() < 1e-9 && (wp[0].b_w - wp[0].b_n - 0.2).abs() < 1e-9);
        // Without the closed level it still fails.
        flat.retain(|x| x.label != Label::Close);
        assert!(fit_wear(&[both[0].clone(), flat], [0.19; 2]).unwrap_err().contains("閉じた"));
        let mut u = Vec::new();
        u.extend(samples(Label::LeadIn, 200, 0.73, 1.44, -14.0, 250.0, true));
        u.extend(samples(Label::LookUp, 200, 0.73, 1.6, 5.0, 248.0, true));
        u.extend(samples(Label::LookDown, 200, 0.6, 1.1, -35.0, 256.0, true));
        u.extend(samples(Label::Squint, 200, 0.6, 0.83, -14.0, 249.0, true));
        let both_u = [u.clone(), u.clone()];
        let (user, warn) = fit_user(&both_u, &w, None, true).unwrap();
        assert!(warn.is_empty());
        // The reports carry the same numbers the checks use.
        let (report, lines) = wear_report(&both);
        assert!(crate::json::parse(&report).is_ok(), "{report}");
        assert!(lines[0].contains("widen step 0.200"), "{}", lines[0]);
        let (ureport, ulines) = user_report(&both_u, &w);
        assert!(crate::json::parse(&ureport).is_ok(), "{ureport}");
        assert_eq!(ulines.len(), 3);
        assert_eq!(samples_csv(&both).lines().count(), 1 + 2 * 580);
        assert!((user[0].f_sq - (0.831 - 0.561) / (1.441 - 0.561)).abs() < 0.01, "{:?}", user[0]);
        // The squint's depth below the open aperture, in this wear's iris radii, kept with it (and through the file).
        assert!((user[0].sq_depth.unwrap() - (1.441 - 0.831)).abs() < 0.01, "{:?}", user[0]);
        assert_eq!(parse_user(&crate::json::parse(&user_json(&user[0])).unwrap()).unwrap(), user[0]);
        let old = UserParams { sq_depth: None, ..user[0] };
        assert!(!user_json(&old).contains("sq_depth"), "files without it stay as they were");
        // A look_down that did not lower the lid is refused.
        let mut bad = u.clone();
        bad.retain(|s| s.label != Label::LookDown);
        bad.extend(samples(Label::LookDown, 200, 0.73, 1.43, -35.0, 256.0, true));
        assert!(fit_user(&[bad.clone(), bad.clone()], &w, None, true).unwrap_err().contains("下を見ても"));
        assert_eq!(fit_user(&[bad.clone(), bad], &w, None, false).unwrap().1.len(), 2);
        let file = CalibFile {
            user: Some(user),
            user_time: "t".into(),
            user_warnings: vec!["左右の差が大きい \"x\"".into()],
            pupil_measured: false,
            wear: Some(w),
            wear_time: "w".into(),
            wear_widen_measured: Some(false),
            wear_failed_eye: String::new(),
            history: Vec::new(),
            setup_done: false,
        };
        let back = CalibFile::parse(&file.to_json()).unwrap();
        assert_eq!(back.user, file.user);
        assert_eq!(back.wear_widen_measured, Some(false));
        let measured = CalibFile { wear: Some(w), wear_widen_measured: Some(true), ..CalibFile::default() };
        assert_eq!(CalibFile::parse(&measured.to_json()).unwrap().wear_widen_measured, Some(true));
        let older = CalibFile { wear_widen_measured: None, ..measured };
        assert_eq!(CalibFile::parse(&older.to_json()).unwrap().wear_widen_measured, None, "a file from before it");
        // A file without a history takes its last wear calibration as the history.
        assert_eq!(back.history.len(), 1);
        assert!(back.setup_done, "a history means the setup was done");
        assert!((back.history_params().unwrap()[0].step - 0.2).abs() < 1e-9);
        assert_eq!(back.user_warnings, file.user_warnings);
        // A left/right difference is a warning, not a failure; a lower lid moving up still fails.
        let mut lr = u.clone();
        lr.retain(|s| s.label != Label::LookDown);
        lr.extend(samples(Label::LookDown, 200, 0.6, 0.8, -35.0, 256.0, true));
        let (_, warn) = fit_user(&[u.clone(), lr], &w, None, true).unwrap();
        assert!(warn.iter().any(|m| m.contains("左右の差")), "{warn:?}");
        let mut up = u.clone();
        up.retain(|s| s.label != Label::LookDown);
        up.extend(samples(Label::LookDown, 200, 0.6, 1.1, -35.0, 240.0, true));
        assert!(fit_user(&[up.clone(), up], &w, None, true).unwrap_err().contains("下まぶたが上に"));
        assert_eq!(back.wear, file.wear);
    }

    /// A wear calibration's samples for one eye: `pupil` of the 300 normal frames with the pupil, `line` of those
    /// also with the upper lid's skin line.
    fn wear_eye(pupil: usize, line: usize) -> Vec<Sample> {
        let mut eye = Vec::new();
        eye.extend(samples(Label::Normal, 300, 0.73, 1.44, -14.0, 250.0, true));
        eye.extend(samples(Label::Widen, 200, 0.93, 1.6, -14.0, 252.0, true));
        eye.extend(samples(Label::Close, 80, f64::NAN, 0.56, -14.0, 240.0, false));
        for (i, x) in eye.iter_mut().filter(|x| x.label == Label::Normal).enumerate() {
            x.ok = i < pupil;
            if i >= line {
                x.skin = f64::NAN;
            }
        }
        eye
    }

    #[test]
    fn wear_calibration_checks_both_eyes_and_names_them() {
        let good = wear_eye(300, 300);
        // Both eyes without the pupil: "both", with each eye's count.
        let err = fit_wear(&[wear_eye(12, 12), wear_eye(30, 30)], [0.19; 2]).unwrap_err();
        assert_eq!(err, format!("両目{MSG_PUPIL}[左 12/300・右 30/300、90 必要]"));
        assert!(fit_wear_settled(&[wear_eye(12, 12), wear_eye(30, 30)], [0.19; 2], [None; 2], None).is_err());
        // One eye: named, and the right eye is not hidden behind the left one any more.
        assert_eq!(fit_wear(&[good.clone(), wear_eye(40, 40)], [0.19; 2]).unwrap_err(), format!("右目{MSG_PUPIL}[40/300、90 必要]"));
        assert_eq!(fit_wear(&[wear_eye(89, 89), good.clone()], [0.19; 2]).unwrap_err(), format!("左目{MSG_PUPIL}[89/300、90 必要]"));
        // The pupil was seen but the upper lid's line was not: its own message.
        let eyes = fit_wear_eyes(&[wear_eye(300, 50), good.clone()], [0.19; 2]);
        assert_eq!(eyes[0], Err(WearFail::LidLine { seen: 50, frames: 300, need: 90 }));
        assert_eq!(wear_fail_message(&eyes), format!("左目{MSG_LID_LINE}[50/300、90 必要]"));
        // Different problems on the two eyes: both messages.
        let mut no_close = good.clone();
        no_close.retain(|x| x.label != Label::Close);
        let err = fit_wear(&[wear_eye(0, 0), no_close], [0.19; 2]).unwrap_err();
        assert_eq!(err, format!("左目{MSG_PUPIL}[0/300、90 必要]。右目{MSG_CLOSE}"));
        // Enough frames on both: the levels.
        let (w, measured) = fit_wear(&[good.clone(), wear_eye(90, 90)], [0.19; 2]).unwrap();
        assert!(measured && (w[1].b_n - 0.73).abs() < 1e-9);
    }

    /// A wear calibration's samples for one eye at `fps`: the protocol's steps (5.4 s normal, 4.4 s widen, 1.2 s
    /// close) with the pupil in `pupil` of the normal frames.
    fn wear_eye_at(fps: f64, pupil: usize) -> Vec<Sample> {
        let n = |s: f64| (s * fps).round() as usize;
        let mut eye = Vec::new();
        eye.extend(samples(Label::Normal, n(5.4), 0.73, 1.44, -14.0, 250.0, true));
        eye.extend(samples(Label::Widen, n(4.4), 0.93, 1.6, -14.0, 252.0, true));
        eye.extend(samples(Label::Close, n(1.2), f64::NAN, 0.56, -14.0, 240.0, false));
        for (i, x) in eye.iter_mut().enumerate() {
            x.t = i as f64 / fps;
        }
        for (i, x) in eye.iter_mut().filter(|x| x.label == Label::Normal).enumerate() {
            x.ok = i < pupil;
        }
        eye
    }

    #[test]
    fn calibration_needs_follow_the_frames_the_cameras_delivered() {
        // At 90 fps the old counts: 90 of 486 normal frames, 60 widen, 20 close.
        let at90 = wear_eye_at(90.0, 486);
        assert_eq!(WearNeeds::of(&at90), WearNeeds { fps: 90.0, normal: 90, widen: 60, close: 20 });
        // At 15 fps (issue #23: "[L 81/81, R 81/81, 90 needed]"): about a second's worth.
        let at15 = wear_eye_at(15.0, 81);
        assert_eq!(WearNeeds::of(&at15), WearNeeds { fps: 15.0, normal: 15, widen: 10, close: 3 });
        let (w, measured) = fit_wear(&[at15.clone(), at15.clone()], [0.19; 2]).unwrap();
        assert!(measured && (w[0].b_w - w[0].b_n - 0.2).abs() < 1e-9 && (w[1].ap_n - w[1].ap_cl - 0.88).abs() < 0.01);
        // Too few: the real need, and the frame rate when it is low.
        let err = fit_wear(&[wear_eye_at(15.0, 5), wear_eye_at(15.0, 3)], [0.19; 2]).unwrap_err();
        assert_eq!(err, format!("両目{MSG_PUPIL}[左 5/81・右 3/81、15 必要]。カメラの映像が毎秒 15 枚しか届いていない"));
        let err = fit_wear(&[wear_eye_at(72.0, 30), wear_eye_at(72.0, 20)], [0.19; 2]).unwrap_err();
        assert_eq!(err, format!("両目{MSG_PUPIL}[左 30/389・右 20/389、72 必要]"), "72 fps is not low");
        // Eyes needing different counts (their cameras' rates differ): one message each.
        let err = fit_wear(&[wear_eye_at(15.0, 5), wear_eye_at(18.0, 3)], [0.19; 2]).unwrap_err();
        assert_eq!(err, format!("左目{MSG_PUPIL}[5/81、15 必要]。右目{MSG_PUPIL}[3/97、18 必要]。カメラの映像が毎秒 15 枚しか届いていない"));
        // The share keeps a check from passing on a few frames when the rate is not known.
        assert_eq!(NEED_NORMAL.frames(486, f64::NAN), 88);
        assert_eq!(NEED_NORMAL.frames(30, f64::NAN), 12);
        // The report has the needs per eye and the rate.
        let (report, lines) = wear_report(&[at15.clone(), at90.clone()]);
        let j = crate::json::parse(&report).unwrap();
        let th = j.get("thresholds").unwrap();
        let arr = |k: &str| th.get(k).and_then(Json::arr).unwrap().iter().map(|v| v.num().unwrap()).collect::<Vec<_>>();
        assert_eq!(arr("fps"), [15.0, 90.0]);
        assert_eq!(arr("normal_frames_min"), [15.0, 90.0]);
        assert_eq!((arr("widen_frames_min"), arr("close_frames_min")), (vec![10.0, 60.0], vec![3.0, 20.0]));
        assert!(lines[0].contains("(need 15 / 10), close 18 (need 3; at 15 fps)"), "{}", lines[0]);
        // User calibration: 150 points at 90 fps, 25 at 15.
        let user_eye = |fps: f64| {
            let n = |s: f64| (s * fps).round() as usize;
            let mut u = Vec::new();
            u.extend(samples(Label::LeadIn, n(2.2), 0.73, 1.44, -14.0, 250.0, true));
            u.extend(samples(Label::Squint, n(4.2), 0.6, 0.83, -14.0, 249.0, true));
            u.extend(samples(Label::LookUp, n(4.2), 0.73, 1.6, 5.0, 248.0, true));
            u.extend(samples(Label::LookDown, n(4.2), 0.6, 1.1, -35.0, 256.0, true));
            for (i, x) in u.iter_mut().enumerate() {
                x.t = i as f64 / fps;
                x.anchor_t = x.t;
            }
            u
        };
        assert_eq!(UserNeeds::of(&user_eye(90.0)), UserNeeds { fps: 90.0, points: 150, squint: 30, look_down: 30 });
        assert_eq!(UserNeeds::of(&user_eye(15.0)), UserNeeds { fps: 15.0, points: 25, squint: 5, look_down: 5 });
        assert!(fit_user(&[user_eye(15.0), user_eye(15.0)], &w, None, true).is_ok());
        let mut blind = user_eye(15.0);
        blind.iter_mut().for_each(|x| x.ok = false);
        assert_eq!(
            fit_user(&[blind, user_eye(15.0)], &w, None, true).unwrap_err(),
            format!("左目{MSG_PUPIL}[0/159、25 必要]。カメラの映像が毎秒 15 枚しか届いていない")
        );
    }

    #[test]
    fn one_eye_failing_keeps_its_earlier_levels() {
        let good = wear_eye(300, 300);
        let old = WearParams { r_px: 60.0, b_n: 0.7, b_w: 0.9, ap_n: 1.5, ap_cl: 0.6, pitch_n: -12.0, lower_px: 245.0 };
        // The right eye failed: the left one's new levels, the right one's previous ones.
        let out = fit_wear_settled(&[good.clone(), wear_eye(12, 12)], [0.19; 2], [Some(old); 2], None).unwrap();
        assert_eq!(out.failed, [false, true]);
        assert_eq!(out.failed_eye(), "R");
        assert_eq!(out.wear[1], old);
        assert!((out.wear[0].b_n - 0.73).abs() < 1e-9 && out.widen_measured && !out.for_history());
        assert_eq!(out.message, "校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ）[12/300、90 必要]");
        // No earlier levels: provisional ones, the other eye's with the history's step, gap and radius.
        let hist = History { step: 0.25, gap: 0.8, r_px: 66.0 };
        let out = fit_wear_settled(&[wear_eye(300, 20), good.clone()], [0.19; 2], [None; 2], Some([hist, hist])).unwrap();
        assert_eq!(out.failed_eye(), "L");
        let (l, r) = (out.wear[0], out.wear[1]);
        assert_eq!((l.r_px, l.b_n, l.ap_n), (66.0, r.b_n, r.ap_n));
        assert!((l.b_w - l.b_n - 0.25).abs() < 1e-9 && (l.ap_n - l.ap_cl - 0.8).abs() < 1e-9 && l.lower_px.is_nan());
        assert_eq!(out.message, "校正できた（左目は上まぶたの線が見つからなかったので、仮の値を使うよ）[20/300、90 必要]");
        // Without a history either: the defaults, and the radius in use during the calibration.
        let w = provisional_wear(&wear_eye(0, 0), &r, None);
        assert_eq!(w.r_px, 55.0);
        assert!((w.b_w - w.b_n - DEFAULT_WIDEN_STEP).abs() < 1e-9 && (w.ap_n - w.ap_cl - DEFAULT_OPEN_GAP).abs() < 1e-9);
        // With the widen not caught on the eye that went through, both notes.
        let mut flat = good.clone();
        for x in flat.iter_mut().filter(|x| x.label == Label::Widen) {
            x.skin = 0.74;
        }
        let out = fit_wear_settled(&[flat, wear_eye(0, 0)], [0.19; 2], [Some(old); 2], None).unwrap();
        assert!(!out.widen_measured);
        assert_eq!(
            out.message,
            "校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ。見開きは取れなかったので、いつもの幅を使うよ）[0/300、90 必要]"
        );
        // Both eyes fine: as before.
        let out = fit_wear_settled(&[good.clone(), good.clone()], [0.19; 2], [Some(old); 2], None).unwrap();
        assert!(out.for_history() && out.failed_eye().is_empty() && out.message == "校正できた（かぶり）");
        // The same eye failing again: what it has was not measured on it, so provisional ones from this wear.
        let file = CalibFile { wear: Some([old, old]), wear_failed_eye: "R".into(), ..CalibFile::default() };
        assert_eq!(file.measured_wear(), [Some(old), None]);
        let out = fit_wear_settled(&[good.clone(), wear_eye(12, 12)], [0.19; 2], file.measured_wear(), None).unwrap();
        assert_eq!((out.wear[1].b_n, out.wear[1].ap_n), (out.wear[0].b_n, out.wear[0].ap_n));
        assert_eq!(out.message, "校正できた（右目は瞳がうまく見えなかったので、仮の値を使うよ）[12/300、90 必要]");
        // The other eye failing now: its levels from then were measured.
        let out = fit_wear_settled(&[wear_eye(12, 12), good.clone()], [0.19; 2], file.measured_wear(), None).unwrap();
        assert_eq!(out.wear[0], old);
        assert!(out.message.contains("左目は瞳がうまく見えなかったので、前の値を使うよ"), "{}", out.message);
        // calib.json keeps which eye failed; older files have none.
        let file = CalibFile { wear: Some(out.wear), wear_failed_eye: "R".into(), ..CalibFile::default() };
        assert!(file.to_json().contains("\"failed_eye\": \"R\""));
        assert_eq!(CalibFile::parse(&file.to_json()).unwrap().wear_failed_eye, "R");
        let older = CalibFile { wear_failed_eye: String::new(), ..file };
        assert!(!older.to_json().contains("failed_eye"));
        assert_eq!(CalibFile::parse(&older.to_json()).unwrap().wear_failed_eye, "");
    }

    #[test]
    fn wear_report_says_why_frames_had_no_pupil() {
        let mut eye = wear_eye(300, 250);
        for (i, x) in eye.iter_mut().enumerate() {
            x.seen = Seen { cx: 240.0, cy: 190.0, x_min: 186.0, xmax: 346.0, contrast: 90.0, ..Seen::default() };
            if x.label == Label::Normal && i % 10 == 0 {
                (x.ok, x.seen.miss, x.seen.rejected) = (false, Miss::NoBlob, feat::REJ_TOP | feat::REJ_SHAPE);
            }
            if x.label == Label::Normal && i % 10 == 5 {
                (x.ok, x.seen.miss) = (false, Miss::Refine);
            }
            x.seen.prior_reset = i == 7;
        }
        let (report, lines) = wear_report(&[eye.clone(), eye]);
        let j = crate::json::parse(&report).unwrap();
        let l = j.get("L").unwrap();
        let num = |v: &Json, k: &str| v.get(k).and_then(Json::num).unwrap();
        assert_eq!(num(l, "normal_frames_with_pupil"), 240.0);
        assert_eq!(num(l, "normal_frames_with_lid_line"), 200.0);
        let d = l.get("diag").unwrap();
        assert!((num(d, "fps") - 90.0).abs() < 1e-6);
        assert_eq!((num(d, "search_x_min"), num(d, "search_xmax"), num(d, "normal_pupil_x")), (186.0, 346.0, 240.0));
        assert_eq!(num(d, "normal_contrast"), 90.0);
        let normal = d.get("steps").unwrap().get("normal").unwrap();
        assert_eq!(
            ["frames", "pupil", "lid_line", "no_blob", "no_blob_edge", "no_blob_shape", "no_blob_too_big", "refine_failed", "prior_resets"]
                .map(|k| num(normal, k)),
            [300.0, 240.0, 200.0, 30.0, 30.0, 30.0, 0.0, 30.0, 1.0]
        );
        assert_eq!(num(d.get("steps").unwrap().get("close").unwrap(), "frames"), 80.0);
        assert!(lines[0].contains("frames with pupil normal 240 of 300, with the upper lid line 200"), "{}", lines[0]);
        assert!(lines[0].contains("no blob 30 (edge 30, too big 0, shape 30), refine 30"), "{}", lines[0]);
    }

    #[test]
    fn user_calibration_checks_both_eyes() {
        let w = WearParams { r_px: 55.0, b_n: 0.73, b_w: 0.93, ap_n: 1.441, ap_cl: 0.561, pitch_n: -14.0, lower_px: 250.0 };
        let user = |squint_ap: f64, ok: bool| {
            let mut u = Vec::new();
            u.extend(samples(Label::LeadIn, 200, 0.73, 1.44, -14.0, 250.0, ok));
            u.extend(samples(Label::LookUp, 200, 0.73, 1.6, 5.0, 248.0, ok));
            u.extend(samples(Label::LookDown, 200, 0.6, 1.1, -35.0, 256.0, ok));
            u.extend(samples(Label::Squint, 200, 0.6, squint_ap, -14.0, 249.0, true));
            u
        };
        // A shallow squint on both eyes: one message for both, with both values.
        let err = fit_user(&[user(1.4, true), user(1.38, true)], &[w, w], None, true).unwrap_err();
        assert_eq!(err, format!("両目{MSG_SQUINT_SHALLOW}[左 f_sq 0.95・右 f_sq 0.93]"));
        // Only the right eye: the right eye (it used to be found only after the left one passed).
        assert_eq!(
            fit_user(&[user(0.83, true), user(1.4, true)], &[w, w], None, true).unwrap_err(),
            format!("右目{MSG_SQUINT_SHALLOW}[f_sq 0.95]")
        );
        // The pupil not seen in the neutral steps: the pupil, not Valve's gaze.
        assert_eq!(
            fit_user(&[user(0.83, false), user(0.83, true)], &[w, w], None, true).unwrap_err(),
            format!("左目{MSG_PUPIL}[0/600、150 必要]")
        );
        // Valve's gaze missing: that message, as before.
        let mut no_gaze = user(0.83, true);
        no_gaze.iter_mut().for_each(|x| x.pitch = f64::NAN);
        assert_eq!(fit_user(&[no_gaze.clone(), no_gaze], &[w, w], None, true).unwrap_err(), MSG_NO_GAZE);
        assert!(fit_user(&[user(0.83, true), user(0.83, true)], &[w, w], None, true).is_ok());
    }

    #[test]
    fn a_look_down_that_fails_keeps_the_squint_with_the_standard_correction() {
        let w = WearParams { r_px: 55.0, b_n: 0.73, b_w: 0.93, ap_n: 1.441, ap_cl: 0.561, pitch_n: -14.0, lower_px: 250.0 };
        // (look-down aperture and lower lid, squint aperture)
        let user = |down_ap: f64, down_lower: f64, squint_ap: f64| {
            let mut u = Vec::new();
            u.extend(samples(Label::LeadIn, 200, 0.73, 1.44, -14.0, 250.0, true));
            u.extend(samples(Label::LookUp, 200, 0.73, 1.6, 5.0, 248.0, true));
            u.extend(samples(Label::LookDown, 200, 0.6, down_ap, -35.0, down_lower, true));
            u.extend(samples(Label::Squint, 200, 0.6, squint_ap, -14.0, 249.0, true));
            u
        };
        let good = user(1.1, 256.0, 0.83);
        // Long lashes read as the lid: looking down does not narrow the eye.
        let lashes = user(1.43, 256.0, 0.83);
        let old = Some([UserParams { pd_min: 0.5, pd_max: 1.2, ..UserParams::default() }; 2]);
        let standard_pitch = |u: &UserParams| {
            let d = UserParams::default();
            (u.pitch_c, u.pitch_lo, u.pitch_hi) == (d.pitch_c, d.pitch_lo, d.pitch_hi)
        };

        // Both pass: the same values and warnings as before, and the same message.
        let (full, warn) = fit_user(&[good.clone(), good.clone()], &[w, w], old, true).unwrap();
        let out = fit_user_settled(&[good.clone(), good.clone()], &[w, w], old).unwrap();
        assert_eq!((out.user, out.warnings.clone(), out.look_down_default), (full, warn, [false, false]));
        assert_eq!(out.message(), "校正できた（ユーザー）");
        assert!(!standard_pitch(&out.user[0]));
        // ...with the left/right warning too.
        let lr = user(0.8, 256.0, 0.83);
        let (full, warn) = fit_user(&[good.clone(), lr.clone()], &[w, w], None, true).unwrap();
        let out = fit_user_settled(&[good.clone(), lr], &[w, w], None).unwrap();
        assert_eq!((out.user, out.warnings.clone()), (full, warn.clone()));
        assert_eq!(out.message(), format!("校正できた（ユーザー）。注意: {}", warn.join("、")));

        // The right eye's look down fails: it went through, the right eye with its own squint depth and the standard
        // look-down correction, the left eye as if both had passed.
        let err = fit_user(&[good.clone(), lashes.clone()], &[w, w], old, true).unwrap_err();
        assert!(err.starts_with("右目: 下を見ても"), "{err}");
        let out = fit_user_settled(&[good.clone(), lashes.clone()], &[w, w], old).unwrap();
        let (both, _) = fit_user(&[good.clone(), good.clone()], &[w, w], old, true).unwrap();
        assert_eq!(out.look_down_default, [false, true]);
        assert_eq!(out.user[0], both[0]);
        assert!(standard_pitch(&out.user[1]), "{:?}", out.user[1]);
        assert_eq!((out.user[1].f_sq, out.user[1].pd_min, out.user[1].pd_max), (both[1].f_sq, 0.5, 1.2));
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert_eq!(out.message(), "校正できた（右目は下を見たときの補正を標準の値にしたよ）");
        // The standard correction is what an eye without a user calibration gets.
        assert_eq!(out.user[1].pitch_drop(-40.0, -14.0), UserParams::default().pitch_drop(-40.0, -14.0));

        // Both eyes' lower lids moved up: both on the standard correction.
        let up = user(1.1, 240.0, 0.83);
        let out = fit_user_settled(&[up.clone(), up], &[w, w], None).unwrap();
        assert_eq!(out.look_down_default, [true, true]);
        assert!(out.user.iter().all(standard_pitch));
        assert_eq!(out.message(), "校正できた（両目とも下を見たときの補正を標準の値にしたよ）");

        // The left eye's lids not found in the neutral steps (but in the squint): too few points for the curve.
        let mut no_lids = good.clone();
        no_lids.iter_mut().filter(|x| neutral(x.label)).enumerate().for_each(|(i, x)| {
            if i % 10 != 0 {
                x.ap = f64::NAN;
            }
        });
        assert!(fit_user(&[no_lids.clone(), good.clone()], &[w, w], None, true).unwrap_err().starts_with(&format!("左目{MSG_LIDS}")));
        let out = fit_user_settled(&[no_lids.clone(), good.clone()], &[w, w], None).unwrap();
        assert_eq!(out.look_down_default, [true, false]);
        assert_eq!(out.user[0].f_sq, both[0].f_sq);
        assert_eq!(out.message(), "校正できた（左目は下を見たときの補正を標準の値にしたよ）");

        // Only the squint is compared left/right when an eye has the standard correction.
        let out = fit_user_settled(&[good.clone(), user(1.43, 256.0, 1.1)], &[w, w], None).unwrap();
        assert_eq!(out.look_down_default, [false, true]);
        assert_eq!(out.warnings, vec!["左右の差が大きい [細め 0.27]".to_string()]);

        // A squint that failed fails it as before, whatever the other eye's look down did: the same message.
        let shallow = user(1.1, 256.0, 1.4);
        let lashes_shallow = user(1.43, 256.0, 1.4);
        let no_squint: Vec<Sample> = good.iter().copied().filter(|x| x.label != Label::Squint).collect();
        let mut no_lids_shallow = no_lids.clone();
        no_lids_shallow.iter_mut().filter(|x| x.label == Label::Squint).for_each(|x| x.ap = 1.4);
        let mut no_pupil = good.clone();
        no_pupil.iter_mut().filter(|x| neutral(x.label)).for_each(|x| x.ok = false);
        for pair in [
            [good.clone(), shallow.clone()],
            [lashes.clone(), shallow.clone()],
            [lashes_shallow.clone(), good.clone()],
            [no_squint.clone(), lashes.clone()],
            [no_lids_shallow, good.clone()],
            [no_pupil, lashes.clone()],
        ] {
            let before = fit_user(&pair, &[w, w], None, true).unwrap_err();
            assert_eq!(fit_user_settled(&pair, &[w, w], None).unwrap_err(), before);
        }
        // A squint deeper than the closed eye by more than half the gap fails fit_user's step (f_sq -0.6: an aperture
        // of 0.033); fit_user_settled gives that eye the standard squint (a_squint_squeezed_shut_...); one the
        // calibrations that passed had (-0.25) is kept.
        let deep = user(1.1, 256.0, 0.033);
        assert_eq!(
            fit_user(&[good.clone(), deep.clone()], &[w, w], None, true).unwrap_err(),
            format!("右目{MSG_SQUINT_DEEP}[f_sq -0.60]")
        );
        let out = fit_user_settled(&[lashes.clone(), deep], &[w, w], None).unwrap();
        assert_eq!((out.look_down_default, out.squint_default), ([true, false], [false, true]));
        assert!(fit_user_settled(&[lashes.clone(), user(1.43, 256.0, 0.341)], &[w, w], None).is_ok());
        let (u, _) = fit_user(&[good.clone(), user(1.1, 256.0, 0.341)], &[w, w], None, true).unwrap();
        assert!((u[1].f_sq + 0.25).abs() < 0.01, "{:?}", u[1]);
        // (Valve's gaze missing too)
        let mut no_gaze = lashes.clone();
        no_gaze.iter_mut().for_each(|x| x.pitch = f64::NAN);
        assert_eq!(fit_user_settled(&[good.clone(), no_gaze], &[w, w], None).unwrap_err(), MSG_NO_GAZE);
        // calib_result.json's lines
        assert_eq!(
            look_down_json(true, [false, true], [true, false]),
            "\n  \"look_down_default\": [false, true],\n  \"look_down_previous\": [true, false],"
        );
        assert_eq!(look_down_json(false, [false, true], [true, false]), "");
    }

    #[test]
    fn a_look_down_that_fails_keeps_the_previous_curve_if_it_was_measured() {
        let w = WearParams { r_px: 55.0, b_n: 0.73, b_w: 0.93, ap_n: 1.441, ap_cl: 0.561, pitch_n: -14.0, lower_px: 250.0 };
        let user = |down_ap: f64, down_lower: f64, squint_ap: f64| {
            let mut u = Vec::new();
            u.extend(samples(Label::LeadIn, 200, 0.73, 1.44, -14.0, 250.0, true));
            u.extend(samples(Label::LookUp, 200, 0.73, 1.6, 5.0, 248.0, true));
            u.extend(samples(Label::LookDown, 200, 0.6, down_ap, -35.0, down_lower, true));
            u.extend(samples(Label::Squint, 200, 0.6, squint_ap, -14.0, 249.0, true));
            u
        };
        let good = user(1.1, 256.0, 0.83);
        let lashes = user(1.43, 256.0, 0.83);
        // The previous user calibration: a measured curve on both eyes (another one on the right), its own squint.
        let measured = |slope: f64| UserParams {
            pitch_c: [1.5, slope, 0.0],
            pitch_lo: -40.0,
            pitch_hi: 20.0,
            f_sq: 0.5,
            pd_min: 0.5,
            pd_max: 1.2,
            sq_depth: None,
        };
        let old = Some([measured(0.01), measured(0.02)]);
        assert!(old.unwrap().iter().all(UserParams::curve_measured));
        assert!(!UserParams { f_sq: 0.5, pd_min: 0.5, ..UserParams::default() }.curve_measured());
        let curve = |u: &UserParams| (u.pitch_c, u.pitch_lo, u.pitch_hi);
        let (both, _) = fit_user(&[good.clone(), good.clone()], &[w, w], old, true).unwrap();

        // Both pass: the previous calibration changes nothing (the new curves, as fit_user).
        let out = fit_user_settled(&[good.clone(), good.clone()], &[w, w], old).unwrap();
        assert_eq!((out.user, out.look_down_default, out.look_down_previous), (both, [false, false], [false, false]));
        assert_eq!(out.message(), "校正できた（ユーザー）");

        // The right eye's look down fails: it keeps its previous curve, with this calibration's squint.
        let out = fit_user_settled(&[good.clone(), lashes.clone()], &[w, w], old).unwrap();
        assert_eq!((out.look_down_default, out.look_down_previous), ([false, false], [false, true]));
        assert_eq!(out.user[0], both[0]);
        assert_eq!(curve(&out.user[1]), curve(&measured(0.02)));
        assert_eq!((out.user[1].f_sq, out.user[1].pd_min, out.user[1].pd_max), (both[1].f_sq, 0.5, 1.2));
        assert_eq!(out.message(), "校正できた（右目は下を見たときの補正を前の値のままにしたよ）");

        // Both eyes': both keep theirs.
        let out = fit_user_settled(&[lashes.clone(), lashes.clone()], &[w, w], old).unwrap();
        assert_eq!((out.look_down_default, out.look_down_previous), ([false, false], [true, true]));
        assert_eq!([curve(&out.user[0]), curve(&out.user[1])], [curve(&measured(0.01)), curve(&measured(0.02))]);
        assert_eq!(out.message(), "校正できた（両目とも下を見たときの補正を前の値のままにしたよ）");

        // No previous calibration, or one without a measured curve on that eye: the standard correction.
        let standard = Some([measured(0.01), UserParams { pd_min: 0.5, pd_max: 1.2, ..UserParams::default() }]);
        for old in [None, standard] {
            let out = fit_user_settled(&[good.clone(), lashes.clone()], &[w, w], old).unwrap();
            assert_eq!((out.look_down_default, out.look_down_previous), ([false, true], [false, false]));
            assert_eq!(curve(&out.user[1]), curve(&UserParams::default()));
            assert_eq!(out.message(), "校正できた（右目は下を見たときの補正を標準の値にしたよ）");
        }

        // One eye on its previous curve, the other on the standard one: a note for each.
        let out = fit_user_settled(&[lashes.clone(), lashes.clone()], &[w, w], standard).unwrap();
        assert_eq!((out.look_down_default, out.look_down_previous), ([false, true], [true, false]));
        assert_eq!([curve(&out.user[0]), curve(&out.user[1])], [curve(&measured(0.01)), curve(&UserParams::default())]);
        assert_eq!(
            out.message(),
            "校正できた（左目は下を見たときの補正を前の値のままにしたよ。右目は下を見たときの補正を標準の値にしたよ）"
        );
    }

    #[test]
    fn a_squint_squeezed_shut_gets_the_previous_or_the_standard_squint() {
        let w = WearParams { r_px: 55.0, b_n: 0.73, b_w: 0.93, ap_n: 1.441, ap_cl: 0.561, pitch_n: -14.0, lower_px: 250.0 };
        let user = |down_ap: f64, squint_ap: f64| {
            let mut u = Vec::new();
            u.extend(samples(Label::LeadIn, 200, 0.73, 1.44, -14.0, 250.0, true));
            u.extend(samples(Label::LookUp, 200, 0.73, 1.6, 5.0, 248.0, true));
            u.extend(samples(Label::LookDown, 200, 0.6, down_ap, -35.0, 256.0, true));
            u.extend(samples(Label::Squint, 200, 0.6, squint_ap, -14.0, 249.0, true));
            u
        };
        let good = user(1.1, 0.83);
        // Issue 54's right eye: squeezed shut, its lines closer than on the relaxed closed eye (f_sq -0.63).
        let squeezed = user(1.1, 0.007);
        let (both, _) = fit_user(&[good.clone(), good.clone()], &[w, w], None, true).unwrap();
        assert!(fit_user(&[good.clone(), squeezed.clone()], &[w, w], None, true).unwrap_err().contains(MSG_SQUINT_DEEP));

        // No user calibration before: the standard squint on that eye, its look-down curve as measured, the other eye
        // as if both had passed. The squint is not compared left/right.
        let out = fit_user_settled(&[good.clone(), squeezed.clone()], &[w, w], None).unwrap();
        assert_eq!((out.squint_default, out.squint_previous), ([false, true], [false, false]));
        assert_eq!((out.look_down_default, out.look_down_previous), ([false, false], [false, false]));
        assert_eq!(out.user[0], both[0]);
        let d = UserParams::default();
        assert_eq!((out.user[1].f_sq, out.user[1].sq_depth), (d.f_sq, d.sq_depth));
        let curve = |u: &UserParams| (u.pitch_c, u.pitch_lo, u.pitch_hi);
        assert_eq!(curve(&out.user[1]), curve(&both[1]));
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert_eq!(out.message(), format!("校正できた（右目は{NOTE_SQUINT_DEFAULT}）"));

        // A previous user calibration: its squint on that eye (and its pupil range on both, as always).
        let old = [UserParams { f_sq: 0.4, sq_depth: Some(0.5), pd_min: 0.5, pd_max: 1.2, ..d }; 2];
        let out = fit_user_settled(&[squeezed.clone(), good.clone()], &[w, w], Some(old)).unwrap();
        assert_eq!((out.squint_default, out.squint_previous), ([false, false], [true, false]));
        assert_eq!((out.user[0].f_sq, out.user[0].sq_depth, out.user[0].pd_min), (0.4, Some(0.5), 0.5));
        assert_eq!(out.message(), format!("校正できた（左目は{NOTE_SQUINT_PREVIOUS}）"));
        // A previous calibration whose squint on that eye was the standard one (it had been squeezed shut then too),
        // or from before the depth was kept: the standard squint, said as such.
        for f_sq in [d.f_sq, 0.4] {
            let standard_before = [UserParams { f_sq, sq_depth: None, pd_min: 0.5, pd_max: 1.2, ..d }; 2];
            let out = fit_user_settled(&[squeezed.clone(), good.clone()], &[w, w], Some(standard_before)).unwrap();
            assert_eq!((out.squint_default, out.squint_previous), ([true, false], [false, false]));
            assert_eq!((out.user[0].f_sq, out.user[0].sq_depth, out.user[0].pd_min), (d.f_sq, None, 0.5));
            assert_eq!(out.message(), format!("校正できた（左目は{NOTE_SQUINT_DEFAULT}）"));
        }

        // Both eyes: one note. With a look down that failed too: the squint's note, then the look down's.
        let out = fit_user_settled(&[squeezed.clone(), squeezed.clone()], &[w, w], None).unwrap();
        assert_eq!(out.squint_default, [true, true]);
        assert_eq!(out.message(), format!("校正できた（両目とも{NOTE_SQUINT_DEFAULT}）"));
        let both_bad = user(1.43, 0.007);
        let out = fit_user_settled(&[good.clone(), both_bad], &[w, w], None).unwrap();
        assert_eq!((out.squint_default, out.look_down_default), ([false, true], [false, true]));
        assert_eq!(out.message(), format!("校正できた（右目は{NOTE_SQUINT_DEFAULT}。右目は{NOTE_LOOK_DOWN_DEFAULT}）"));
        // ...the look down still compared left/right when only the squint fell back.
        let out = fit_user_settled(&[user(0.8, 0.83), squeezed.clone()], &[w, w], None).unwrap();
        assert_eq!(out.warnings, vec!["左右の差が大きい [下を見たとき 0.30]".to_string()]);

        // A squint that was too shallow or not measured still fails, as before.
        let shallow = user(1.1, 1.4);
        assert_eq!(
            fit_user_settled(&[squeezed.clone(), shallow.clone()], &[w, w], None).unwrap_err(),
            fit_user(&[squeezed, shallow], &[w, w], None, true).unwrap_err()
        );
        // calib_result.json's lines
        assert_eq!(
            squint_json(true, [false, true], [true, false]),
            "\n  \"squint_default\": [false, true],\n  \"squint_previous\": [true, false],"
        );
        assert_eq!(squint_json(false, [false, true], [true, false]), "");
    }

    #[test]
    fn look_down_frames_measured_where_the_eye_looked_up_are_left_out() {
        let w = WearParams { r_px: 55.0, b_n: 0.73, b_w: 0.93, ap_n: 1.441, ap_cl: 0.561, pitch_n: -14.0, lower_px: 250.0 };
        // The look down's frames without the pupil: the first `stale` measured where the pupil was seen looking up
        // (2 s before the step; their lower line 240 px, above the normal 250), the rest at a pupil seen in the step.
        let user = |stale: usize| {
            let mut u = Vec::new();
            u.extend(samples(Label::LeadIn, 200, 0.73, 1.44, -14.0, 250.0, true));
            u.extend(samples(Label::LookUp, 200, 0.73, 1.6, 5.0, 248.0, true));
            let mut down = samples(Label::LookDown, 200, 0.6, 1.1, -35.0, 256.0, false);
            for (i, x) in down.iter_mut().enumerate() {
                if i < stale {
                    (x.anchor_t, x.lower_px, x.ap) = (-2.0, 240.0, 1.43);
                } else {
                    x.anchor_t = x.t - 0.5;
                }
            }
            u.extend(down);
            u.extend(samples(Label::Squint, 200, 0.6, 0.83, -14.0, 249.0, true));
            u
        };
        // Most of the step stale: what is left decides, and passes.
        let (with, _) = fit_user(&[user(150), user(150)], &[w, w], None, true).unwrap();
        let (none, _) = fit_user(&[user(0), user(0)], &[w, w], None, true).unwrap();
        assert_eq!(with, none);
        let (report, lines) = user_report(&[user(150), user(0)], &[w, w]);
        assert!(report.contains("\"lower_look_down_px\": 256"), "{report}");
        assert!(report.contains("\"look_down_frames\": 50, \"look_down_frames_stale\": 150"), "{report}");
        assert!(lines[0].contains("left out: 150"), "{}", lines[0]);
        // All of it stale: the look down was not measured on that eye, the standard correction.
        let err = fit_user(&[user(200), user(0)], &[w, w], None, true).unwrap_err();
        let need = UserNeeds::of(&user(200)).look_down;
        assert_eq!(err, format!("左目{MSG_LOOK_DOWN_UNSEEN}[0/200、{need} 必要]"));
        let out = fit_user_settled(&[user(200), user(0)], &[w, w], None).unwrap();
        assert_eq!(out.look_down_default, [true, false]);
        // A pupil seen from the first labelled frame on counts as the step's; one seen before it (the step's first
        // moments, the eye maybe still up) does not.
        let at = |anchor: f64| {
            let mut u = user(0);
            u.iter_mut().filter(|x| x.label == Label::LookDown).for_each(|x| x.anchor_t = anchor);
            u
        };
        assert!(fit_user(&[at(0.0), user(0)], &[w, w], None, true).is_ok());
        assert!(fit_user(&[at(-0.3), user(0)], &[w, w], None, true).unwrap_err().contains(MSG_LOOK_DOWN_UNSEEN));
    }

    /// A grey frame with the lens-edge band, and a dark disc (the pupil) if `pupil`.
    fn disc_frame(pupil: Option<(f64, f64, f64)>) -> Vec<u8> {
        let mut img = vec![120u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 0..vision::W {
                let v = &mut img[y * vision::W + x];
                if x >= 350 {
                    *v = 4;
                } else if let Some((px, py, r)) = pupil {
                    let d = (x as f64 - px).hypot(y as f64 - py);
                    if d < r {
                        *v = 12;
                    } else if d < 2.2 * r {
                        *v = 70;
                    }
                }
            }
        }
        img
    }

    /// A pupil (24, radius `pr`, a darker core of radius 11 at 16) at (`px`, 200), its iris (to 2.25 `pr`) of grey
    /// `iris(phi, d)` (`phi` degrees from the x axis toward small x, `d` the distance in pupil radii), skin (150)
    /// around and the lens-edge band (feat's test `eye`).
    fn cored_frame(px: f64, pr: f64, iris: impl Fn(f64, f64) -> u8) -> Vec<u8> {
        let mut img = vec![150u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 0..vision::W {
                let v = &mut img[y * vision::W + x];
                let (dx, dy) = (x as f64 - px, y as f64 - 200.0);
                let d = dx.hypot(dy);
                if d < 2.25 * pr {
                    *v = iris(dy.abs().atan2(-dx).to_degrees(), d / pr);
                }
                if d < pr {
                    *v = if d < 11.0 { 16 } else { 24 };
                }
                if x >= 350 {
                    *v = 4;
                }
            }
        }
        img
    }

    /// feat's `temple_eye` (a pupil at (250, 200), radius 20, the iris on its temporal side 10 over it and joined to the
    /// shading by a dark channel: only the fallback finds it), with `lidded` a lid (26) over it above y 192 (feat's
    /// `lidded_temple_eye`: only part of the pupil).
    fn temple_frame(lidded: bool) -> Vec<u8> {
        let (px, py) = (250.0, 200.0);
        let mut img = vec![0u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 0..vision::W {
                let d = (x as f64 - px).hypot(y as f64 - py);
                let mut v = if x < 215 { 8 } else { 150 };
                if d < 45.0 {
                    v = if (x as f64) < px { 34 } else { 90 };
                    if (y as f64 - py).abs() < 5.0 && (x as f64) < px {
                        v = 28;
                    }
                }
                if d < 20.0 {
                    v = 24;
                }
                if lidded && d < 45.0 && (y as f64) < py - 8.0 {
                    v = 26;
                }
                if x >= 350 {
                    v = 4;
                }
                img[y * vision::W + x] = v;
            }
        }
        img
    }

    #[test]
    fn partial_pupils_of_the_fallback_levels_do_not_teach_the_open_eye() {
        let p = Params::default();
        let mut t = 0.0;
        let mut run = |e: &mut EyeEngine, img: &[u8], n: usize| -> Vec<Out> {
            (0..n)
                .map(|_| {
                    t += 1.0 / FPS;
                    e.process(img, f64::NAN, t, &p)
                })
                .collect()
        };
        let learnt = |e: &EyeEngine| (e.a_open.len(), e.inner_open.len(), e.ba_open.len(), e.r_est.len(), e.box_open.len());
        // A whole pupil of the fallback levels (the temporal iris 11 over the pupil: feat's core_eye) teaches the open
        // eye as the usual levels' do
        let mut e = EyeEngine::default();
        let usual = cored_frame(250.0, 30.0, |phi, _| if phi < 90.0 { 60 } else { 90 });
        let shaded = cored_frame(250.0, 30.0, |phi, _| if phi < 90.0 { 35 } else { 90 });
        assert!(run(&mut e, &usual, 180).iter().all(|o| o.f.ok_pupil && !o.f.diag.fallback));
        let before = learnt(&e);
        assert!(before.0 >= 30 && before.3 >= 10 && before.4 >= 30, "{before:?}");
        let outs = run(&mut e, &shaded, 90);
        let whole = |o: &Out| o.f.ok_pupil && o.f.diag.fallback && !o.f.diag.fallback_partial && o.f.gaze_pupil();
        assert!(outs.iter().all(whole), "{:?}", outs[0].f.diag);
        let after = learnt(&e);
        assert!(after.0 > before.0 && after.3 > before.3 && after.4 > before.4, "{before:?} {after:?}");
        // A partial one where no pass finds anything (feat's lidded temple picture: the lower part of the pupil) is
        // kept for the lids and the box, but the open eye's pupil, iris and box levels are not learnt from it, and it
        // is no pupil for the gaze or the pupil's size
        let mut e = EyeEngine::default();
        let (open, lidded) = (temple_frame(false), temple_frame(true));
        assert!(run(&mut e, &open, 180).iter().all(|o| o.f.ok_pupil && o.f.diag.fallback && o.f.gaze_pupil()));
        let bits = |e: &EyeEngine| [e.a_open.value, e.r_est.value, e.box_open.value, e.last_pd].map(f64::to_bits);
        assert!(e.last_pd.is_finite() && e.r_est.value.is_finite());
        let mut partial = 0;
        // (the lid baselines too: the warm-up's frames and levels, the typical pitch)
        let base = |e: &EyeEngine| (e.base.skin.len(), e.base.seconds.to_bits(), e.base.b.to_bits(), e.base.ap_n.to_bits(), e.base.pitch_typ.len());
        for _ in 0..90 {
            let (before, values, lids) = (learnt(&e), bits(&e), base(&e));
            let o = run(&mut e, &lidded, 1).remove(0);
            assert!(o.f.ok_pupil && o.f.diag.fallback && !o.closed, "{:?}", o.f.diag);
            if o.f.diag.fallback_partial {
                partial += 1;
                // (nor widened: the lids around part of a pupil read the skin line high)
                assert!(!o.f.gaze_pupil() && o.eye_wide == 0.0 && o.eye_lid <= 0.75, "{} {}", o.eye_wide, o.eye_lid);
                assert_eq!((learnt(&e), bits(&e), base(&e)), (before, values, lids));
            }
        }
        assert!(partial >= 30, "{partial}");
    }

    #[test]
    fn the_fallback_probes_a_closed_eye_and_a_long_stretch_without_a_pupil() {
        let p = Params::default();
        let mut e = EyeEngine::default();
        let (open, closed, lost) = (lid_frame(Some((250.0, 200.0)), true), lid_frame(None, false), lid_frame(None, true));
        let mut t = 0.0;
        for _ in 0..180 {
            t += 1.0 / FPS;
            assert!(e.process(&open, f64::NAN, t, &p).f.ok_pupil);
        }
        let (idle, probe) = (frames_in(FALLBACK_IDLE_S, FPS, 2), frames_in(FALLBACK_PROBE_S, FPS, 1));
        assert_eq!((idle, probe), (27, 9));
        // Closing: every frame until the eye reads closed, then only every FALLBACK_PROBE_S
        let (mut last_closed, mut closed_frames, mut tried_after_closed, mut after_closed) = (false, 0, 0, 0);
        for k in 0..90 {
            t += 1.0 / FPS;
            let o = e.process(&closed, f64::NAN, t, &p);
            assert!(!o.f.ok_pupil);
            if k == 0 {
                assert!(o.f.diag.fallback_tried && !o.closed, "{:?}", o.f.diag);
            }
            if last_closed {
                after_closed += 1;
                tried_after_closed += o.f.diag.fallback_tried as u32;
            }
            closed_frames += o.closed as u32;
            last_closed = o.closed;
        }
        assert!(closed_frames > 80, "{closed_frames}");
        let probes = after_closed / probe - 1..=after_closed / probe + 1;
        assert!(probes.contains(&tried_after_closed), "{tried_after_closed} of {after_closed}");
        // Without a pupil and not read closed (the state set by hand): every frame for FALLBACK_IDLE_S, then every
        // FALLBACK_PROBE_S only
        let mut tried = |e: &mut EyeEngine, nopupil: u32, since_closed: u32, tune: Tune| {
            e.nopupil = nopupil;
            e.since_closed = since_closed;
            t += 1.0 / FPS;
            e.process(&lost, f64::NAN, t, &Params { tune, ..p }).f.diag.fallback_tried
        };
        let tune = Tune::default();
        assert!(tried(&mut e, 1, 100, tune));
        assert!(tried(&mut e, idle - 1, 100, tune));
        assert!(!tried(&mut e, idle + 1, 100, tune));
        assert!(tried(&mut e, 4 * probe, 100, tune));
        assert!(!tried(&mut e, 1, 0, tune), "after a closed frame");
        assert!(tried(&mut e, probe, 0, tune), "a probe of a closed eye");
        // Without the gate (--fallback-always) on every such frame, and never with the fallback off (--no-fallback)
        assert!(tried(&mut e, idle + 1, 0, Tune { fallback_gate: false, ..tune }));
        assert!(!tried(&mut e, probe, 100, Tune { fallback: false, ..tune }));
    }

    #[test]
    fn the_search_prior_is_forgotten_after_ten_frames_without_a_pupil() {
        let mut e = EyeEngine::default();
        let p = Params::default();
        let eye = disc_frame(Some((250.0, 200.0, 25.0)));
        let blank = disc_frame(None);
        let o = e.process(&eye, f64::NAN, 0.0, &p);
        assert!(o.f.ok_pupil && e.prev.is_some());
        assert_eq!(o.x_min, feat::X_MIN_LO, "no dark shading: the window opens all the way");
        let misses = frames_in(PRIOR_RESET_S, FPS, 2);
        assert_eq!(misses, 10);
        for k in 1..=misses {
            let o = e.process(&blank, f64::NAN, k as f64 / FPS, &p);
            assert!(!o.f.ok_pupil);
            assert_eq!(o.f.diag.prior_reset, k == misses, "frame {k}");
            assert_eq!(e.prev.is_some(), k < misses);
        }
        assert!(e.prev_p.is_some(), "the lids are still measured where the pupil was");
        let o = e.process(&blank, f64::NAN, 1.0, &p);
        assert!(!o.f.diag.prior_reset, "once");
        assert!(e.process(&eye, f64::NAN, 1.1, &p).f.ok_pupil && e.prev.is_some());
        e.reset_tracking();
        assert!(e.prev.is_none() && e.prev_p.is_none() && e.nopupil == 0);
        assert!(e.r_est.len() > 0 || e.cm_n > 0, "what belongs to the wear stays");
    }

    #[test]
    fn a_calibrated_squint_depth_without_a_history_or_a_pupil_does_not_panic() {
        // A user calibration after a wear calibration that missed the widening (so nothing went into the history):
        // on the next start, the frames before the first pupil have no iris radius at all.
        let mut e = EyeEngine::default();
        let p = Params { user: Some(UserParams { sq_depth: Some(0.6), ..UserParams::default() }), ..Params::default() };
        let (blank, small) = (disc_frame(None), disc_frame(Some((250.0, 200.0, 20.0))));
        let mut t = 0.0;
        for img in [&blank, &small] {
            for _ in 0..60 {
                t += 1.0 / FPS;
                let out = e.process(img, f64::NAN, t, &p);
                assert!((0.0..=1.0).contains(&out.eye_squint), "{}", out.eye_squint);
            }
        }
    }

    #[test]
    fn a_pupil_that_dilated_past_the_size_check_is_taken_again() {
        // The open pupil learnt at radius 20; after a blink (the search prior dropped) it comes back 1.5 x larger (the
        // world got darker): the open-eye check drops it for its size only, so it is taken after PUPIL_GROW_S and
        // stays (before, the 20 s median of the pupils taken never caught up: no pupil until it shrank again).
        let mut e = EyeEngine::default();
        let p = Params::default();
        let (small, large, blank) =
            (disc_frame(Some((250.0, 200.0, 20.0))), disc_frame(Some((250.0, 200.0, 30.0))), disc_frame(None));
        let mut t = 0.0;
        let mut run = |e: &mut EyeEngine, img: &[u8], n: usize| -> Vec<bool> {
            (0..n)
                .map(|_| {
                    t += 1.0 / FPS;
                    e.process(img, f64::NAN, t, &p).f.ok_pupil
                })
                .collect()
        };
        assert!(run(&mut e, &small, 450).iter().all(|&ok| ok));
        assert!(e.a_open.len() >= 30);
        run(&mut e, &blank, 20);
        assert!(e.prev.is_none(), "the blink dropped the prior");
        let back = run(&mut e, &large, 180);
        let first = back.iter().position(|&ok| ok).expect("taken again");
        assert!(first <= frames_in(PUPIL_GROW_S, FPS, 2) as usize, "{first}");
        assert!(back[first..].iter().all(|&ok| ok), "and kept");
        assert!(e.a_open.value > 25.0, "the open pupil's size starts over: {}", e.a_open.value);
    }

    #[test]
    fn at_15_fps_the_prior_goes_after_the_same_time() {
        let mut e = EyeEngine::default();
        let p = Params::default();
        let eye = disc_frame(Some((250.0, 200.0, 25.0)));
        let blank = disc_frame(None);
        for k in 0..10 {
            assert!(e.process(&eye, f64::NAN, k as f64 / 15.0, &p).f.ok_pupil);
        }
        assert_eq!(e.fps(), 15.0);
        // 2 frames at 15 fps (133 ms; 10 frames at 90 fps are 111 ms).
        assert!(!e.process(&blank, f64::NAN, 10.0 / 15.0, &p).f.diag.prior_reset);
        assert!(e.process(&blank, f64::NAN, 11.0 / 15.0, &p).f.diag.prior_reset);
        assert!(e.prev.is_none());
    }

    /// A closing eye: a dark band of lashes over the box, and a small dark blob on it.
    fn lash_frame(blob: (f64, f64, f64)) -> Vec<u8> {
        let mut img = disc_frame(None);
        for y in 120..280 {
            for x in 150..350 {
                let d = (x as f64 - blob.0).hypot(y as f64 - blob.1);
                img[y * vision::W + x] = if d < blob.2 { 10 } else { 55 };
            }
        }
        img
    }

    #[test]
    fn a_small_blob_found_without_the_prior_must_look_like_the_open_pupil() {
        let p = Params::default();
        let eye = disc_frame(Some((250.0, 200.0, 25.0)));
        let lash = lash_frame((282.0, 254.0, 10.5));
        let trained = || {
            let mut e = EyeEngine::default();
            for k in 0..80 {
                assert!(e.process(&eye, f64::NAN, k as f64 / FPS, &p).f.ok_pupil);
            }
            e
        };
        // Next to the prior, the lash blob's box is not bright: the prototype's rule takes it.
        let mut anchored = trained();
        anchored.prev = Some((280.0, 250.0));
        let o = anchored.process(&lash, f64::NAN, 1.0, &p);
        assert!(o.f.ok_pupil && !o.f.diag.gated, "{:?}", o.f.diag);
        // Without the prior it is refused: under half the open pupil's size.
        let mut e = trained();
        e.prev = None;
        let o = e.process(&lash, f64::NAN, 1.0, &p);
        assert!(!o.f.ok_pupil && o.f.diag.gated, "{:?}", o.f.diag);
        assert!(e.prev.is_none());
        // The real pupil is still taken without the prior.
        let o = e.process(&eye, f64::NAN, 1.1, &p);
        assert!(o.f.ok_pupil && !o.f.diag.gated);
    }

    /// Lid skin (150) with the eye open between rows 130 and 270 (sclera 110), the iris (70) and pupil (12) at `pupil`
    /// (radius 25) if any, and the lens-edge band; `open` false: lid skin all over (a closed eye).
    fn lid_frame(pupil: Option<(f64, f64)>, open: bool) -> Vec<u8> {
        lid_frame_between(pupil, if open { 130..270 } else { 0..0 })
    }

    #[test]
    fn an_edge_learnt_without_the_pupil_is_learnt_again_from_the_frames_after() {
        let p = Params::default();
        // An empty HMD's frames: dark, with one brighter band (no eye, no lens edge where a worn one has it)
        let mut empty = vec![6u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 120..200 {
                empty[y * vision::W + x] = 40;
            }
        }
        let eye = lid_frame(Some((250.0, 200.0)), true);
        let feed = |e: &mut EyeEngine, img: &[u8], t0: f64, secs: f64| -> Vec<Out> {
            (0..(secs * FPS) as usize).map(|k| e.process_open(img, f64::NAN, f64::NAN, t0 + k as f64 / FPS, &p)).collect()
        };
        // The worn eye's own edge, from a fresh engine
        let mut fresh = EyeEngine::default();
        let worn = feed(&mut fresh, &eye, 0.0, 30.0);
        let worn_x_min = worn.last().unwrap().x_min;
        assert!(worn.last().unwrap().f.ok_pupil && fresh.lens_relearns().0 == 0);
        // 30 s of the empty HMD first (learnt from it: another edge), then the eye with no stop of the frames between
        let mut e = EyeEngine::default();
        let before = feed(&mut e, &empty, 0.0, 30.0);
        assert_ne!(before.last().unwrap().x_min, worn_x_min);
        assert_eq!(e.lens_relearns().0, 1, "no pupil for LENS_RELEARN_S on the empty HMD already: learnt again there");
        let after = feed(&mut e, &eye, 30.0, 40.0);
        // ... the empty HMD's edge stays until LENS_RELEARN_S without the pupil (if the pupil isn't found in it), then
        // the eye's own is learnt
        assert_eq!(after.last().unwrap().x_min, worn_x_min, "{:?}", after.iter().map(|o| o.x_min).collect::<Vec<_>>());
        assert!(after.last().unwrap().f.ok_pupil);
        // ... and the empty HMD's minutes count as one stretch, however often it was learnt again in them
        let mut long = EyeEngine::default();
        feed(&mut long, &empty, 0.0, 300.0);
        assert_eq!(long.lens_relearns().0, 1);
        // Worn with the pupil found: never learnt again
        let n = fresh.lens_relearns().0;
        feed(&mut fresh, &eye, 30.0, 60.0);
        assert_eq!(fresh.lens_relearns().0, n);
        // Eyes shut for minutes (asleep in the headset): they read closed, so not learnt again at LENS_RELEARN_S, the
        // edge kept until LENS_SHUT_S ...
        let shut = feed(&mut fresh, &lid_frame(None, false), 90.0, LENS_SHUT_S - 1.0);
        assert!(shut[shut.len() / 2..].iter().all(|o| o.closed), "the shut eye reads closed");
        assert_eq!(fresh.lens_relearns().0, n);
        assert!(shut.iter().all(|o| o.x_min == worn_x_min));
        // ... then once each LENS_SHUT_S (one stretch), still reading closed; the eye's own edge again once it opens
        let restarts = fresh.lens_restarts().0;
        let shut = feed(&mut fresh, &lid_frame(None, false), 89.0 + LENS_SHUT_S, 301.0 - LENS_SHUT_S);
        assert!(shut.iter().all(|o| o.closed), "the shut eye reads closed");
        assert_eq!(fresh.lens_relearns().0, n + 1);
        assert_eq!(fresh.lens_restarts().0 - restarts, (300.0 / LENS_SHUT_S) as u32 - 1);
        // ... and once it opens, its own pupils taken (none refused): the open eye's references stay, so shut again
        // past LENS_REFS_RUN_S it reads closed at once (references started over would hold the closed check off)
        let woke = feed(&mut fresh, &eye, 390.0, LENS_REFS_RUN_S + 0.5);
        assert!(woke[woke.len() - 30..].iter().all(|o| o.f.ok_pupil && !o.closed));
        let blink = feed(&mut fresh, &lid_frame(None, false), 390.0 + LENS_REFS_RUN_S + 0.5, 1.0);
        assert!(blink[10..].iter().all(|o| o.closed), "{:?}", blink.iter().map(|o| o.closed).collect::<Vec<_>>());
        assert_eq!(fresh.lens_restarts().1, 0, "the references kept");
        let back = feed(&mut fresh, &eye, 391.5 + LENS_REFS_RUN_S, 23.5 - LENS_REFS_RUN_S);
        assert!(back.last().unwrap().f.ok_pupil && back.last().unwrap().x_min == worn_x_min);
        // Without the pupil past LENS_RELEARN_S, not reading closed (the empty HMD again, its frames still coming):
        // learnt again, then from the pupil's frames
        let open = feed(&mut fresh, &empty, 415.0, LENS_RELEARN_S + 1.0);
        assert!(open.iter().all(|o| !o.closed));
        assert_eq!(fresh.lens_relearns().0, n + 2);
        let back = feed(&mut fresh, &eye, 426.0, 30.0);
        assert_eq!(back.last().unwrap().x_min, worn_x_min);
        assert!(back.last().unwrap().f.ok_pupil && !back.last().unwrap().closed);
        assert_eq!(fresh.lens_restarts().1, 0, "the references kept: the empty HMD's frames had no refused pupils");
    }

    #[test]
    fn an_eye_that_took_an_empty_hmds_spots_for_pupils_and_reads_closed_once_worn_has_its_edge_learnt_again_at_the_cap() {
        let run = |shut_s: f64| {
            let p = Params { tune: Tune { lens_shut_s: shut_s, ..Tune::default() }, ..Params::default() };
            let feed = |e: &mut EyeEngine, img: &[u8], t0: f64, secs: f64| -> Vec<Out> {
                (0..(secs * FPS) as usize).map(|k| e.process_open(img, f64::NAN, f64::NAN, t0 + k as f64 / FPS, &p)).collect()
            };
            // An empty HMD, dim, with a dark spot taken for a pupil: the open box level is learnt from it
            let hmd: Vec<u8> = lid_frame(Some((250.0, 200.0)), true).iter().map(|v| v / 4).collect();
            let mut e = EyeEngine::default();
            let empty = feed(&mut e, &hmd, 0.0, 60.0);
            assert!(empty.iter().filter(|o| o.f.ok_pupil).count() * 10 > empty.len() * 8, "the spot is taken for a pupil");
            // Worn, its pupil not found: the face's box is brighter than the dark one, so it reads closed
            let face = lid_frame(None, true);
            let mut restarts = Vec::new();
            let worn: Vec<Out> = (0..(2.5 * LENS_SHUT_S * FPS) as usize)
                .map(|k| {
                    let t = 60.0 + k as f64 / FPS;
                    let full = e.cm_n >= 40;
                    let o = e.process_open(&face, f64::NAN, f64::NAN, t, &p);
                    if full && e.cm_n < 40 {
                        restarts.push(t);
                    }
                    o
                })
                .collect();
            let open = worn[90..].iter().filter(|o| !o.closed).count();
            assert_eq!(open, 0, "reads closed: {:?}", worn.iter().take(400).map(|o| (o.closed, o.f.ok_pupil)).collect::<Vec<_>>());
            // Then the eye's own pupil in view
            let back = feed(&mut e, &lid_frame(Some((250.0, 200.0)), true), 60.0 + 2.5 * LENS_SHUT_S, 20.0);
            let taken = back[back.len() - 90..].iter().filter(|o| o.f.ok_pupil && !o.closed).count();
            (e, restarts, taken)
        };
        // The closed-frame hold alone: never learnt again, and the eye's own pupil refused by what the spot taught
        let (off, restarts, taken) = run(f64::INFINITY);
        assert!(off.lens_relearns().0 == 0 && restarts.is_empty());
        assert_eq!(off.lens_restarts().1, 0);
        assert_eq!(taken, 0, "the pupil refused");
        // With the cap: learnt again once LENS_SHUT_S is over (not at LENS_RELEARN_S), and again each cap later (one
        // stretch for the journal)
        let (on, restarts, taken) = run(LENS_SHUT_S);
        assert_eq!(on.lens_relearns().0, 1, "one stretch");
        // ... and the eye's own pupil taken at once with the edge learnt again (none refused): the open eye's references
        // stay (LENS_REFS_GATED)
        assert_eq!(on.lens_restarts().1, 0);
        assert_eq!(taken, 90);
        assert_eq!(restarts.len(), 2, "{restarts:?}");
        for (k, t) in restarts.iter().enumerate() {
            assert!((t - 60.0 - (k + 1) as f64 * LENS_SHUT_S).abs() < 1.0, "{restarts:?}");
        }
    }

    #[test]
    fn references_that_refuse_the_eyes_own_pupil_after_the_edge_is_learnt_again_start_over() {
        let p = Params::default();
        let feed = |e: &mut EyeEngine, img: &[u8], t0: f64, secs: f64| -> Vec<Out> {
            (0..(secs * FPS) as usize).map(|k| e.process_open(img, f64::NAN, f64::NAN, t0 + k as f64 / FPS, &p)).collect()
        };
        // An empty HMD, dim, with a small dark spot taken for a pupil: the open box level and pupil size are learnt
        // from it
        let hmd: Vec<u8> = disc_frame(Some((250.0, 200.0, 12.0))).iter().map(|v| v / 8).collect();
        let mut e = EyeEngine::default();
        let empty = feed(&mut e, &hmd, 0.0, 60.0);
        assert!(empty.iter().filter(|o| o.f.ok_pupil).count() * 10 > empty.len() * 8, "the spot is taken for a pupil");
        // Worn: the eye's pupil, twice the spot's size in a brighter box, refused (it reads closed, so only LENS_SHUT_S
        // learns the edge again) ...
        let eye = lid_frame(Some((250.0, 200.0)), true);
        let worn = feed(&mut e, &eye, 60.0, LENS_SHUT_S + 10.0);
        let head = &worn[..(LENS_SHUT_S * FPS) as usize - 30];
        assert!(head.iter().all(|o| !o.f.ok_pupil), "refused");
        assert!(head[90..].iter().all(|o| o.f.diag.gated && o.closed));
        // ... then, the run after it refused, the references start over and the pupil is taken
        assert_eq!(e.lens_relearns().0, 1);
        assert_eq!(e.lens_restarts().1, 1);
        let tail = &worn[worn.len() - 90..];
        assert!(tail.iter().all(|o| o.f.ok_pupil && !o.closed), "{:?}", tail.iter().map(|o| (o.f.ok_pupil, o.closed)).collect::<Vec<_>>());
    }

    #[test]
    fn a_half_shut_eye_after_the_edge_is_learnt_again_keeps_the_open_eyes_references() {
        let p = Params::default();
        let feed = |e: &mut EyeEngine, img: &[u8], t0: f64, secs: f64| -> Vec<Out> {
            (0..(secs * FPS) as usize).map(|k| e.process_open(img, f64::NAN, f64::NAN, t0 + k as f64 / FPS, &p)).collect()
        };
        let eye = lid_frame(Some((250.0, 200.0)), true);
        // Asleep in the headset: the eye's own references, then shut past LENS_SHUT_S, so the edge is learnt again and
        // the references could start over
        let asleep = || {
            let mut e = EyeEngine::default();
            feed(&mut e, &eye, 0.0, 40.0);
            let shut = feed(&mut e, &lid_frame(None, false), 40.0, LENS_SHUT_S + 5.0);
            assert!(shut[90..].iter().all(|o| o.closed));
            assert_eq!(e.lens_restarts(), (1, 0));
            e
        };
        let t = 45.0 + LENS_SHUT_S;
        let run_n = frames_in(LENS_REFS_RUN_S, FPS, 2) as usize;
        // Then sleepy, half-shut: the lid leaves a part of the pupil, refused on every frame for 3 s, as the half-open
        // replays refused it (RefusedFor::refs_wrong: 0.30 to 0.49 x the open pupil's size, 0.28 to 0.57 of it seen, as
        // dark as it; one just short of whole). Drawn frames do not give this: a lid drawn across `lid_frame`'s pupil
        // leaves a cut the references take (0.8 x its size, 0.9 of it seen), so the refusals are fed to the vote.
        let cut = |ratio: f64, vis: f64| RefusedFor { small: ratio < 0.45, large: false, pale: false, part: vis < 0.5, vis };
        let lids = [cut(0.30, 0.28), cut(0.39, 0.44), cut(0.49, 0.45), cut(0.44, 0.57), cut(0.42, 0.74)];
        assert!(lids.iter().all(|r| r.any() && !r.refs_wrong()));
        let mut e = asleep();
        for k in 0..3 * run_n {
            e.refs_vote(true, Some(lids[k % lids.len()]), run_n);
        }
        // ... for what the lids do: the references stay, so shut again the eye reads closed at once (started over,
        // they would hold the closed check off for 30 samples), and open, its pupil is taken
        assert_eq!(e.lens_restarts().1, 0, "the references kept");
        let blink = feed(&mut e, &lid_frame(None, false), t, 1.0);
        assert!(blink[10..].iter().all(|o| o.closed), "{:?}", blink.iter().map(|o| o.closed).collect::<Vec<_>>());
        let open = feed(&mut e, &eye, t + 1.0, 5.0);
        assert!(open[open.len() - 90..].iter().all(|o| o.f.ok_pupil && !o.closed));
        assert_eq!(e.lens_restarts().1, 0);
        // Refused as references wrong for the eye on half the frames of a run: started over. Paler than they expect
        // and 0.75 seen (the 2026-10-09 18:34 right eye), or seen whole and small (an empty HMD's larger spot taught
        // them: the 2026-12-08 disc replay), or a spot smaller than the pupil (large, seen whole)
        let pale = RefusedFor { small: false, large: false, pale: true, part: false, vis: 0.75 };
        let small_whole = RefusedFor { small: true, large: false, pale: false, part: false, vis: 1.0 };
        let large_whole = RefusedFor { small: false, large: true, pale: false, part: false, vis: 0.9 };
        // (the vote alone, in an engine waiting as after a relearn)
        // (with a running limbus radius from before, which goes with them)
        let waiting = || {
            let mut e = EyeEngine { lens_refs_pending: true, ..EyeEngine::default() };
            (0..LIMBUS_REF_MIN).for_each(|_| e.limbus_est.push(70.0, 30.0));
            assert_eq!(e.limbus_ref(), Some(70.0));
            e
        };
        for wrong in [pale, small_whole, large_whole] {
            assert!(wrong.refs_wrong());
            let mut e = waiting();
            for k in 0..run_n - 1 {
                e.refs_vote(true, (k % 2 == 0).then_some(wrong), run_n);
            }
            assert_eq!((e.lens_restarts().1, e.limbus_ref()), (0, Some(70.0)), "not before a whole run");
            e.refs_vote(true, None, run_n);
            assert_eq!((e.lens_restarts().1, e.limbus_ref()), (1, None), "{wrong:?}");
        }
        // ... but not when as many refusals were the lids' (a lid cut and a wrong reference in turn: a quarter each)
        let mut e = waiting();
        for k in 0..3 * run_n {
            e.refs_vote(true, [Some(pale), None, Some(lids[1]), None][k % 4], run_n);
        }
        assert_eq!(e.lens_restarts().1, 0);
    }

    /// `lid_frame` with the eye open between the rows of `opening`.
    fn lid_frame_between(pupil: Option<(f64, f64)>, opening: std::ops::Range<usize>) -> Vec<u8> {
        let mut img = vec![150u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 0..vision::W {
                let v = &mut img[y * vision::W + x];
                if x >= 350 {
                    *v = 4;
                } else if opening.contains(&y) {
                    *v = 110;
                    if let Some((px, py)) = pupil {
                        let d = (x as f64 - px).hypot(y as f64 - py);
                        if d < 25.0 {
                            *v = 12;
                        } else if d < 55.0 {
                            *v = 70;
                        }
                    }
                }
            }
        }
        img
    }

    /// An engine that has seen the open eye looking ahead for a second, then `at` (the pupil's centre) for 10 frames.
    fn seen_at(at: (f64, f64), tune: Tune) -> (EyeEngine, Params, f64) {
        let p = Params { tune, ..Params::default() };
        let mut e = EyeEngine::default();
        let mut t = 0.0;
        for k in 0..100 {
            let pupil = if k < 90 { (250.0, 200.0) } else { at };
            t = k as f64 / FPS;
            let o = e.process(&lid_frame(Some(pupil), true), f64::NAN, t, &p);
            assert!(o.f.ok_pupil && !o.closed, "frame {k}: {:?}", o.f.diag);
        }
        (e, p, t)
    }

    /// Whether the engine reports closed within 10 frames of `frame`, and the outputs of the last one.
    fn closes(e: &mut EyeEngine, p: &Params, t0: f64, frame: &[u8]) -> (bool, Out) {
        let mut any = false;
        let mut last = None;
        for k in 1..=10 {
            let o = e.process(frame, f64::NAN, t0 + k as f64 / FPS, p);
            assert!(!o.f.ok_pupil);
            any |= o.closed;
            last = Some(o);
        }
        (any, last.unwrap())
    }

    #[test]
    fn an_iris_radius_far_too_large_for_the_pupil_switches_the_wear_to_the_first_rise() {
        // A pupil of radius 12 in an iris of radius 40 (60 on sclera 120), and a band of 200 from x 330: the band's edge
        // is the strongest rise toward large x, 80 px out.
        let mut img = vec![120u8; vision::W * vision::H];
        for y in 0..vision::H {
            for x in 0..vision::W {
                let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                img[y * vision::W + x] = if x >= 350 {
                    4
                } else if x >= 330 {
                    200
                } else if d < 12.0 {
                    12
                } else if d < 40.0 {
                    60
                } else {
                    120
                };
            }
        }
        let p = Params::default();
        let mut e = EyeEngine::default();
        let (mut switched_at, mut before) = (None, f64::NAN);
        for k in 0..200 {
            let o = e.process(&img, f64::NAN, k as f64 / FPS, &p);
            assert!(o.f.ok_pupil);
            if !e.iris_first {
                before = o.f.iris_r;
            } else if switched_at.is_none() {
                switched_at = Some(k);
                assert!((before - 80.0).abs() < 4.0, "the fits before: {before}");
                assert!(e.box_open.len() <= 1, "the open box level is learnt again: {}", e.box_open.len());
            }
        }
        assert!(switched_at.is_some_and(|k| k < 100), "{switched_at:?}");
        assert!((e.r_est.value - 40.0).abs() < 3.0, "learnt again from the first rise: {}", e.r_est.value);
        // A plausible radius leaves the wear as built.
        let (e, _, _) = seen_at((250.0, 200.0), Tune::default());
        assert!(!e.iris_first && !e.ex.iris_first);
    }

    #[test]
    fn the_running_limbus_radius_learns_only_where_both_limbus_rules_agree() {
        // A pupil of radius 12 in an iris of radius 40 (60). Clear: on sclera 120, one rise out of the iris. Faint: on
        // sclera 70 (its rise under the rays' threshold) with a band of 110 from x 330, 80 px out: the first rule
        // takes the band, the weaker rise the limbus.
        let eye = |sclera: u8, band: u8| {
            let mut img = vec![sclera; vision::W * vision::H];
            for y in 0..vision::H {
                for x in 0..vision::W {
                    let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                    img[y * vision::W + x] = if x >= 350 {
                        4
                    } else if x >= 330 {
                        band
                    } else if d < 12.0 {
                        12
                    } else if d < 40.0 {
                        60
                    } else {
                        sclera
                    };
                }
            }
            img
        };
        let (clear, faint) = (eye(120, 120), eye(70, 110));
        let p = Params::default();
        // Only faint frames: nothing to learn from, the first rule's band as before
        let mut e = EyeEngine::default();
        let mut last = None;
        for k in 0..200 {
            last = Some(e.process(&faint, f64::NAN, k as f64 / FPS, &p));
        }
        let o = last.unwrap();
        assert!(o.f.ok_pupil && !o.f.limbus_clear && (o.f.limbus_r - 80.0).abs() < 4.0, "{:?}", o.f);
        assert!(o.limbus_ref.is_nan() && e.limbus_est.len() == 0);
        // Clear frames first: the running limbus radius learns the limbus, and the faint frames after them keep it,
        // while the running iris radius sits on the band
        let mut e = EyeEngine::default();
        for k in 0..100 {
            let o = e.process(&clear, f64::NAN, k as f64 / FPS, &p);
            assert!(o.f.ok_pupil && o.f.limbus_clear && (o.f.limbus_r - 40.0).abs() < 2.5, "{:?}", o.f);
        }
        let mut last = None;
        for k in 100..400 {
            last = Some(e.process(&faint, f64::NAN, k as f64 / FPS, &p));
        }
        let o = last.unwrap();
        assert!(!o.f.limbus_clear && (o.f.limbus_r - 40.0).abs() < 2.5, "{:?}", o.f);
        assert!((o.limbus_ref - 40.0).abs() < 2.5, "{}", o.limbus_ref);
        assert!((e.r_est.value - 80.0).abs() < 4.0, "the running iris radius on the band: {}", e.r_est.value);
        // Frames with edges on the small-x side only, 70 px out: measured, but the rules had no ray to go by, so the
        // running limbus radius doesn't follow them
        let mut one_side = eye(120, 120);
        for y in 0..vision::H {
            for x in 0..350 {
                let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                if (40.0..70.0).contains(&d) || (x >= 250 && d >= 40.0) {
                    one_side[y * vision::W + x] = 60;
                }
            }
        }
        let learnt = e.limbus_est.len();
        let mut last = None;
        for k in 400..700 {
            last = Some(e.process(&one_side, f64::NAN, k as f64 / FPS, &p));
        }
        let o = last.unwrap();
        assert!((measured_limbus_r(&o.f) - 70.0).abs() < 3.0 && !o.f.limbus_clear, "{:?}", o.f);
        assert!(e.limbus_est.len() <= learnt && (o.limbus_ref - 40.0).abs() < 2.5, "{}", o.limbus_ref);
    }
    #[test]
    fn a_lower_line_at_the_far_edge_of_its_band_keeps_the_last_lower_lid() {
        // Open: the lower lid is the sclera -> skin step at row 270.
        let (mut e, p, t) = seen_at((250.0, 200.0), Tune::default());
        let o = e.process(&lid_frame(Some((250.0, 200.0)), true), f64::NAN, t + 1.0 / FPS, &p);
        assert!(o.f.ok_pupil && !o.f.lower_edge && (o.f.lower_y - 270.0).abs() < 3.0, "{:?}", o.f);
        let held = o.f.lower_y;
        // Closed (lid skin all over), with a darker stretch whose lower end is the lower band's last row: that line is
        // no lower lid, the last one is used.
        let bottom = (200.0 + 1.9 * e.r_est.value) as usize;
        let mut shut = lid_frame(None, false);
        for y in bottom - 40..bottom {
            for x in 0..350 {
                shut[y * vision::W + x] = 110;
            }
        }
        let (_, o) = closes(&mut e, &p, t + 2.0 / FPS, &shut);
        assert!(o.f.lower_edge && o.f.lower_y == held, "{:?}", o.f);
        // A lower line inside the band without the pupil is used as it is, and not kept.
        let mut shut = lid_frame(None, false);
        for y in 200..250 {
            for x in 0..350 {
                shut[y * vision::W + x] = 110;
            }
        }
        let (_, o) = closes(&mut e, &p, t + 20.0 / FPS, &shut);
        assert!(!o.f.lower_edge && (o.f.lower_y - 250.0).abs() < 3.0, "{:?}", o.f);
        assert_eq!(e.last_lower, held);
        // A new calibration's clean search forgets it.
        e.reset_tracking();
        assert!(e.last_lower.is_nan());
    }

    #[test]
    fn a_lower_line_found_without_the_pupil_far_below_the_last_one_keeps_the_last_one() {
        // Open with the lower lid at row 233 (0.6 r below the pupil's centre).
        let p = Params::default();
        let mut e = EyeEngine::default();
        let open = lid_frame_between(Some((250.0, 200.0)), 130..233);
        let mut t = 0.0;
        for k in 0..100 {
            t = k as f64 / FPS;
            let o = e.process(&open, f64::NAN, t, &p);
            assert!(o.f.ok_pupil && !o.f.lower_edge, "frame {k}: {:?}", o.f);
        }
        let held = e.last_lower;
        let r = e.r_est.value;
        assert!((held - 233.0).abs() < 3.0 && r.is_finite(), "{held} {r}");
        // Closed, with the only dark -> bright step 1.0 r below it (inside the band, off its far edge): the last line.
        let step = |row: usize| {
            let mut shut = lid_frame(None, false);
            for y in row - 35..row {
                for x in 0..350 {
                    shut[y * vision::W + x] = 110;
                }
            }
            shut
        };
        let (_, o) = closes(&mut e, &p, t, &step((held + r) as usize));
        assert!(o.f.lower_edge && o.f.lower_y == held, "{:?}", o.f);
        // 0.7 r below it: a lower line.
        let (_, o) = closes(&mut e, &p, t + 0.2, &step((held + 0.7 * r) as usize));
        assert!(!o.f.lower_edge && (o.f.lower_y - (held + 0.7 * r)).abs() < 3.0, "{:?}", o.f);
    }

    #[test]
    fn a_pupil_lost_at_the_temporal_edge_with_the_lids_apart_is_not_closed() {
        // The pupil gone, the iris box all sclera (brighter than the open eye's), the lids where they were.
        let lost = lid_frame(None, true);
        let shut = lid_frame(None, false);
        let edge = (128.0, 200.0);
        // Lost looking ahead: closed, as before.
        let (mut e, p, t) = seen_at((250.0, 200.0), Tune::default());
        let (closed, o) = closes(&mut e, &p, t, &lost);
        assert!(closed && !o.edge_held, "{o:?}");
        assert_eq!(o.x_min, feat::X_MIN_LO);
        // Lost with its small-x edge 3 px from the window's: not closed, the open eye's values held.
        let (mut e, p, t) = seen_at(edge, Tune::default());
        let before = e.process(&lid_frame(Some(edge), true), f64::NAN, t + 0.5 / FPS, &p);
        let (closed, o) = closes(&mut e, &p, t + 0.5 / FPS, &lost);
        assert!(!closed && o.edge_held && o.valid, "{o:?}");
        assert!((o.edge_gap - 3.0).abs() < 1.0 && o.aperture >= EDGE_OPEN_AP, "{o:?}");
        assert_eq!((o.eye_lid, o.eye_wide, o.eye_squint), (before.eye_lid, before.eye_wide, before.eye_squint));
        assert!(o.eye_lid > 0.5);
        // The pupil back: no longer held.
        let o = e.process(&lid_frame(Some(edge), true), f64::NAN, t + 1.0, &p);
        assert!(o.f.ok_pupil && !o.edge_held && !o.closed);
        // The eye closing after the glance (the last pupil still at the edge, the lids together): closed.
        let (closed, o) = closes(&mut e, &p, t + 1.0, &shut);
        assert!(closed && !o.edge_held, "{o:?}");
        assert_eq!(o.eye_lid, 0.0);
        // The pupil back after that close, then lost at the edge again: held at the open eye's values, not at closed.
        e.process(&lid_frame(Some(edge), true), f64::NAN, t + 1.5, &p);
        let (closed, o) = closes(&mut e, &p, t + 1.5, &lost);
        assert!(!closed && o.edge_held && o.eye_lid > 0.5, "{o:?}");
        // Held after a widened open eye: not widened (relaxed open at most).
        let (mut e, p, t) = seen_at(edge, Tune::default());
        e.last_out = (0.93, 0.71, 0.0);
        let (closed, o) = closes(&mut e, &p, t, &lost);
        assert!(!closed && o.edge_held && o.eye_lid == 0.75 && o.eye_wide == 0.0, "{o:?}");
        // 14 px from the edge (the right eye on 2026-10-09 15:23 was lost at 15): held too.
        let (mut e, p, t) = seen_at((139.0, 200.0), Tune::default());
        let (closed, o) = closes(&mut e, &p, t, &lost);
        assert!(!closed && o.edge_held && (o.edge_gap - 14.0).abs() < 1.0, "{o:?}");
        // The old rule (--no-edge-hold): closed.
        let (mut e, p, t) = seen_at(edge, Tune { edge_hold: false, ..Tune::default() });
        let (closed, o) = closes(&mut e, &p, t, &lost);
        assert!(closed && !o.edge_held, "{o:?}");
    }

    /// `lid_frame` with a pupil of radius `r` (its iris still 55) at (250, 200); None: the closed eye.
    fn pupil_frame(r: Option<f64>) -> Vec<u8> {
        let mut img = lid_frame(r.map(|_| (250.0, 200.0)), r.is_some());
        if let Some(r) = r {
            for y in 130..270 {
                for x in 150..350 {
                    let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                    if d < 55.0 {
                        img[y * vision::W + x] = if d < r { 12 } else { 70 };
                    }
                }
            }
        }
        img
    }

    /// An engine that has seen the open eye with a pupil of radius 25 for 4 s, then the pupil shrink to `r_small` over
    /// 1 s and stay so for 1.5 s (bright light); the time of the last frame.
    fn constricted(r_small: f64, p: &Params) -> (EyeEngine, f64) {
        let mut e = EyeEngine::default();
        let mut t = 0.0;
        for k in 0..585 {
            let r = match k {
                0..360 => 25.0,
                360..450 => 25.0 + (r_small - 25.0) * (k - 360) as f64 / 90.0,
                _ => r_small,
            };
            t = k as f64 / FPS;
            let o = e.process(&pupil_frame(Some(r)), f64::NAN, t, p);
            assert!(o.f.ok_pupil && !o.closed, "frame {k}, radius {r}: {:?}", o.f.diag);
        }
        (e, t)
    }

    #[test]
    fn a_pupil_shrunk_in_bright_light_and_missed_for_a_few_frames_is_not_closed() {
        // A pupil of radius 13 (0.52 x) leaves the iris box 1.36 x as bright as the open eye's: over the closed-eye
        // rule's line, so 5 frames without it read closed. With `small_pupil` the line follows that box, and they do
        // not.
        for small_pupil in [false, true] {
            let p = Params { tune: Tune { small_pupil, ..Tune::default() }, ..Params::default() };
            let (mut e, t) = constricted(13.0, &p);
            let img = pupil_frame(Some(13.0));
            let mut any = false;
            for k in 1..=5 {
                e.drop_next_pupil();
                let o = e.process(&img, f64::NAN, t + k as f64 / FPS, &p);
                assert!(!o.f.ok_pupil && o.dropped);
                assert!(o.box_ratio > 1.3, "{}", o.box_ratio);
                any |= o.closed;
            }
            assert_eq!(any, !small_pupil, "small_pupil {small_pupil}");
            // Back the next frame, open.
            let o = e.process(&img, f64::NAN, t + 6.0 / FPS, &p);
            assert!(o.f.ok_pupil && !o.closed && !o.dropped);
        }
    }

    #[test]
    fn a_blink_with_a_pupil_shrunk_in_bright_light_still_closes() {
        let shut = pupil_frame(None);
        for small_pupil in [false, true] {
            let p = Params { tune: Tune { small_pupil, ..Tune::default() }, ..Params::default() };
            // Shrunk to 0.52 x: the lid skin over the box is far brighter than the line, even as it follows the box.
            let (mut e, t) = constricted(13.0, &p);
            let (closed, o) = closes(&mut e, &p, t, &shut);
            assert!(closed && o.eye_lid == 0.0, "small_pupil {small_pupil}: {o:?}");
            // At the usual size the line is the long-run one.
            let (mut e, t) = constricted(25.0, &p);
            let (closed, o) = closes(&mut e, &p, t, &shut);
            assert!(closed && (o.box_rule_ratio - o.box_ratio).abs() < 1e-9, "small_pupil {small_pupil}: {o:?}");
        }
    }

    #[test]
    fn a_pupil_shrinking_below_the_size_check_stays_taken_but_a_small_blob_on_a_closed_lid_does_not() {
        // Shrunk to radius 10 (0.4 x the open pupil learnt; the box then as bright as lid skin to the open-eye check):
        // the check drops it below 0.45 x unless `small_pupil`, where it carries on from the pupils just before.
        let (shut, crease) = (pupil_frame(None), {
            let mut img = pupil_frame(None);
            for y in 190..210 {
                for x in 240..260 {
                    if (x as f64 - 250.0).hypot(y as f64 - 200.0) < 9.0 {
                        img[y * vision::W + x] = 12;
                    }
                }
            }
            img
        });
        for small_pupil in [false, true] {
            let p = Params { tune: Tune { small_pupil, ..Tune::default() }, ..Params::default() };
            let mut e = EyeEngine::default();
            let mut seen = Vec::new();
            for k in 0..450 {
                let r = if k < 180 { 25.0 } else if k < 270 { 25.0 - 15.0 * (k - 180) as f64 / 90.0 } else { 10.0 };
                let o = e.process(&pupil_frame(Some(r)), f64::NAN, k as f64 / FPS, &p);
                if k >= 300 {
                    seen.push((o.f.ok_pupil, o.f.diag.gated, o.small_kept, o.closed));
                }
            }
            if small_pupil {
                // Taken throughout; counted as kept while the check looks at it (until the long-run box level has
                // learnt the brighter box and the check no longer applies to an anchored pupil).
                assert!(seen.iter().all(|&(ok, gated, _, closed)| ok && !gated && !closed), "{seen:?}");
                assert!(seen[0].2, "{seen:?}");
            } else {
                assert!(seen.iter().any(|&(ok, gated, _, _)| !ok && gated), "{seen:?}");
            }
            // The eye closes for half a second, then a small dark blob on the lid: not taken for the pupil either way
            // (the last pupil taken is too long ago).
            let t = 450.0 / FPS;
            for k in 0..45 {
                e.process(&shut, f64::NAN, t + k as f64 / FPS, &p);
            }
            let o = e.process(&crease, f64::NAN, t + 0.51, &p);
            assert!(!o.f.ok_pupil && !o.small_kept, "small_pupil {small_pupil}: {:?}", o.f.diag);
        }
    }

    #[test]
    fn a_blob_on_a_closing_lid_right_after_a_small_pupil_is_not_taken_unless_seen_whole() {
        // The pupil shrunk to radius 10 (0.4 x) and taken that way; the next frame the lid is down over it but for a
        // dark blob of the same size and place (within the step and the distance), its top cut flat by the lid line: not
        // seen whole, so not taken (the size check drops it), and the eye reads closed.
        let p = Params { tune: Tune { small_pupil: true, ..Tune::default() }, ..Params::default() };
        let mut e = EyeEngine::default();
        for k in 0..450 {
            let r = if k < 180 { 25.0 } else if k < 270 { 25.0 - 15.0 * (k - 180) as f64 / 90.0 } else { 10.0 };
            let o = e.process(&pupil_frame(Some(r)), f64::NAN, k as f64 / FPS, &p);
            assert!(k < 300 || (o.f.ok_pupil && !o.f.diag.gated), "frame {k}: {:?}", o.f.diag);
        }
        let mut cut = pupil_frame(None);
        for y in 200..212 {
            for x in 238..262 {
                if (x as f64 - 250.0).hypot(y as f64 - 202.0) < 10.0 {
                    cut[y * vision::W + x] = 12;
                }
            }
        }
        let t = 450.0 / FPS;
        let (mut closed, mut gated) = (false, false);
        for k in 0..10 {
            let o = e.process(&cut, f64::NAN, t + k as f64 / FPS, &p);
            assert!(!o.small_kept && !o.f.ok_pupil, "frame {k}: {:?}", o.f);
            closed |= o.closed;
            gated |= o.f.diag.gated;
        }
        assert!(gated, "the blob was found, and dropped by the check");
        assert!(closed);
    }

    #[test]
    fn the_extended_search_follows_a_pupil_past_the_window_edge() {
        // The window's edge fixed at 186 (as if the shading ended at 196); the lid frames have no shading of their own.
        let run = |tune: Tune| {
            let p = Params { tune, ..Params::default() };
            let mut e = EyeEngine::default();
            let mut t = 0.0;
            let mut out = Vec::new();
            let mut feed = |e: &mut EyeEngine, at: Option<(f64, f64)>, open: f64, n: usize, out: &mut Vec<Out>| {
                for _ in 0..n {
                    out.push(e.process_open(&lid_frame(at, true), f64::NAN, open, t, &p));
                    if e.frame_no == 1 {
                        (e.cm_n, e.x_min, e.find_x_min) = (40, 186.0, 186.0);
                    }
                    t += 1.0 / FPS;
                }
            };
            // Ahead for a second: the extended edge stays at x_min
            feed(&mut e, Some((250.0, 200.0)), 1.0, 90, &mut out);
            let ahead = *out.last().unwrap();
            // Out toward the ear: the window still finds it cut by its edge (175..225), and the extended edge moves out
            feed(&mut e, Some((200.0, 200.0)), 1.0, 10, &mut out);
            let near = *out.last().unwrap();
            // Further out (135..185, left of the window): only the extended search can find it (and its iris fit
            // does not go into the iris radius; the live file still gets its limbus)
            let r_n = e.r_est.len();
            feed(&mut e, Some((160.0, 200.0)), 1.0, 10, &mut out);
            let past = *out.last().unwrap();
            assert_eq!(e.r_est.len(), r_n);
            // ... not while Valve says the eye is closing
            feed(&mut e, Some((160.0, 200.0)), 0.2, 1, &mut out);
            let closing = *out.last().unwrap();
            // Lost out there: held at the edge, not closed
            feed(&mut e, None, 1.0, 10, &mut out);
            let lost = out[out.len() - 10..].to_vec();
            // Back ahead for 2 s, then 6 s more
            feed(&mut e, Some((250.0, 200.0)), 1.0, 180, &mut out);
            let back2 = *out.last().unwrap();
            feed(&mut e, Some((250.0, 200.0)), 1.0, 540, &mut out);
            (ahead, near, past, closing, lost, back2, *out.last().unwrap(), e.wear_state())
        };
        let (ahead, near, past, closing, lost, back2, back8, state) = run(Tune::default());
        assert!(ahead.f.ok_pupil && (ahead.x_min, ahead.search_x_min) == (186.0, 186.0), "{ahead:?}");
        assert!(near.f.ok_pupil && !near.f.diag.extended && near.f.diag.left_edge, "{:?}", near.f.diag);
        assert_eq!(near.search_x_min, 186.0 - EXT_MAX_PX, "its small-x edge (175) less EXT_NEAR_PX, capped");
        assert!(past.f.ok_pupil && past.f.diag.extended && !past.closed, "{:?}", past.f.diag);
        assert!((past.f.pupil_cx - 160.0).abs() < 1.5 && past.x_min == 186.0, "{past:?}");
        assert!(measured_limbus_r(&past.f) > 0.0 && measured_iris_r(&past.f).is_nan(), "{:?}", past.f);
        assert!(!closing.f.ok_pupil && !closing.f.diag.ext_tried, "{:?}", closing.f.diag);
        assert!(lost.iter().all(|o| !o.closed && !o.f.ok_pupil) && lost[9].edge_held && lost[9].edge_gap < 0.0, "{:?}", lost[9]);
        // Back: EXT_BACK_PX_S toward x_min, then there
        assert!((back2.search_x_min - (162.0 + 2.0 * EXT_BACK_PX_S)).abs() < 0.5, "{}", back2.search_x_min);
        assert_eq!((back8.search_x_min, state.search_x_min, state.x_min), (186.0, 186.0, 186.0));
        // Without it (--no-ext-search): the pupil out there is not found, the edge never moves
        let (_, near, past, _, _, _, _, _) = run(Tune { ext_search: false, ..Tune::default() });
        assert!(near.f.ok_pupil && near.search_x_min == 186.0);
        assert!(!past.f.ok_pupil && past.search_x_min == 186.0 && !past.f.diag.ext_tried, "{:?}", past.f.diag);
    }

    #[test]
    fn the_aperture_baseline_follows_lids_that_settle_lower_but_not_a_squint() {
        // A user calibration (squint and the eyelid from the aperture), 15 frames a second. The classical values alone:
        // the eyelid veto's CNN, never trained on drawn frames, calls the drawn squint below open.
        let p = Params { user: Some(UserParams::default()), tune: Tune { lid_veto: false, ..Tune::default() }, ..Params::default() };
        let mut e = EyeEngine::default();
        let mut t = 0.0;
        let mut run = |e: &mut EyeEngine, opening: std::ops::Range<usize>, seconds: f64| {
            let mut last = None;
            for _ in 0..(seconds * 15.0) as usize {
                t += 1.0 / 15.0;
                last = Some(e.process(&lid_frame_between(Some((250.0, 200.0)), opening.clone()), f64::NAN, t, &p));
            }
            last.unwrap()
        };
        let o = run(&mut e, 130..270, 7.0);
        e.seed_px(o.skin_up * o.r, o.aperture * o.r);
        let (_, ap_open) = e.baseline_px().unwrap();
        let o = run(&mut e, 130..270, 2.0);
        assert!(o.eye_lid > 0.74 && o.eye_squint < 0.01, "{o:?}");
        // The upper lid settles 14 px lower: a mild squint at first, then the baseline follows (20 s time constant)
        let o = run(&mut e, 144..270, 1.0);
        assert!((0.2..0.6).contains(&o.eye_squint), "{o:?}");
        let o = run(&mut e, 144..270, 45.0);
        let (_, ap_low) = e.baseline_px().unwrap();
        assert!(ap_open - ap_low > 0.8 * 14.0, "{ap_open} -> {ap_low}");
        assert!(o.eye_lid > 0.7 && o.eye_squint < 0.1, "{o:?}");
        // A real squint (lids 50 px nearer) shows and does not move the baseline
        let o = run(&mut e, 160..250, 3.0);
        assert!(o.eye_squint > 0.9 && o.eye_lid < 0.3, "{o:?}");
        assert!((e.baseline_px().unwrap().1 - ap_low).abs() < 0.5);
    }

    #[test]
    fn the_pitch_correction_is_held_between_the_downgaze_floor_and_its_cap() {
        let flat = UserParams::default();
        let floor = |below: f64| LID_PITCH_PER_DEG * (below - LID_PITCH_FROM_DEG);
        // A curve flatter than the floor (or none) gets the floor, nothing within LID_PITCH_FROM_DEG of the typical pitch
        assert!((flat.pitch_drop(-37.0, -10.0) - floor(27.0)).abs() < 1e-12);
        assert_eq!((flat.pitch_drop(-10.0 - LID_PITCH_FROM_DEG, -10.0), flat.pitch_drop(-10.0, -10.0)), (0.0, 0.0));
        let steep = |slope: f64| UserParams { pitch_c: [1.5, slope, 0.0], ..UserParams::default() };
        assert!((steep(0.005).pitch_drop(-37.0, -10.0) - floor(27.0)).abs() < 1e-12);
        // A steeper one counts, up to LID_PITCH_CAP times the floor
        assert!((steep(0.025).pitch_drop(-37.0, -10.0) - 0.025 * 27.0).abs() < 1e-12);
        assert!((steep(0.06).pitch_drop(-37.0, -10.0) - LID_PITCH_CAP * floor(27.0)).abs() < 1e-12);
        // Far down it stops growing
        assert!((flat.pitch_drop(-90.0, -10.0) - LID_PITCH_PER_DEG * LID_PITCH_MAX_DEG).abs() < 1e-12);
        // Looking up: a curve that says narrower counts, one that says wider does not
        assert!((steep(-0.01).pitch_drop(20.0, -10.0) - 0.3).abs() < 1e-12);
        assert_eq!((steep(0.01).pitch_drop(20.0, -10.0), flat.pitch_drop(20.0, -10.0)), (0.0, 0.0));
    }

    #[test]
    fn an_open_eye_looking_down_reads_open_with_a_shallow_curve_and_a_squint_still_shows() {
        // A user calibration whose curve narrows the eye by only 0.01 iris radii a degree going down (and widens it
        // going up), 15 frames a second
        let p = Params {
            user: Some(UserParams { pitch_c: [1.5, 0.01, 0.0], ..UserParams::default() }),
            ..Params::default()
        };
        let mut e = EyeEngine::default();
        let mut t = 0.0;
        let mut run = |e: &mut EyeEngine, opening: std::ops::Range<usize>, pitch: f64, seconds: f64| {
            let mut last = None;
            for _ in 0..(seconds * 15.0) as usize {
                t += 1.0 / 15.0;
                last = Some(e.process(&lid_frame_between(Some((250.0, 200.0)), opening.clone()), pitch, t, &p));
            }
            last.unwrap()
        };
        let o = run(&mut e, 130..270, -10.0, 7.0);
        e.seed_px(o.skin_up * o.r, o.aperture * o.r);
        let o = run(&mut e, 130..270, -10.0, 2.0);
        assert!(o.eye_lid > 0.74 && o.eye_squint < 0.01, "{o:?}");
        // 27 degrees down the upper lid comes 25 px lower (0.45 iris radii; the floor there is 0.53): still open
        let o = run(&mut e, 155..270, -37.0, 3.0);
        assert!(25.0 / o.r < LID_PITCH_PER_DEG * (27.0 - LID_PITCH_FROM_DEG), "{}", o.r);
        assert!(o.eye_lid > 0.74 && o.eye_squint < 0.01, "{o:?}");
        // A squint down there still shows
        let o = run(&mut e, 165..240, -37.0, 3.0);
        assert!(o.eye_squint > 0.6 && o.eye_lid < 0.45, "{o:?}");
        // Looking up with the lids where they were: the curve's "wider up there" no longer takes the eyelid down
        let o = run(&mut e, 130..270, 20.0, 3.0);
        assert!(o.eye_lid > 0.74 && o.eye_squint < 0.01, "{o:?}");
    }

    #[test]
    fn the_skin_line_baseline_follows_a_higher_lid_and_a_held_widen_fades_slowly() {
        let p = Params::default();
        let mut e = EyeEngine::default();
        let mut t = 0.0;
        // At 15 frames a second; the outputs of every frame
        let mut run = |e: &mut EyeEngine, opening: std::ops::Range<usize>, seconds: f64| {
            (0..(seconds * 15.0) as usize)
                .map(|_| {
                    t += 1.0 / 15.0;
                    e.process(&lid_frame_between(Some((250.0, 200.0)), opening.clone()), f64::NAN, t, &p)
                })
                .collect::<Vec<_>>()
        };
        let o = run(&mut e, 130..270, 7.0).pop().unwrap();
        e.seed_px(o.skin_up * o.r, o.aperture * o.r);
        let (b_open, _) = e.baseline_px().unwrap();
        assert!(run(&mut e, 130..270, 2.0).iter().all(|o| o.eye_wide < 0.01));
        // The upper lid 10 px higher (about one widen step, 0.19 x the iris radius): widened at once, 0.5 or more for
        // about 22 s (0.7 x TRACK_TAU_S), and followed (EyeWide below 0.2) within a minute and a half
        let out = run(&mut e, 120..270, 90.0);
        let wide_for = out.iter().skip(5).position(|o| o.eye_wide < 0.5).map_or(f64::INFINITY, |k| (k + 5) as f64 / 15.0);
        assert!(out[5].eye_wide > 0.9 && (15.0..35.0).contains(&wide_for), "{} {wide_for}", out[5].eye_wide);
        assert!(out.last().unwrap().eye_wide < 0.2, "{:?}", out.last());
        assert!(e.baseline_px().unwrap().0 - b_open > 7.0);
    }

    #[test]
    fn widen_sensitivity_spans_the_two_tested_curves() {
        let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12;
        assert!(close(wide_curve(0.0), (0.4, 0.6)));
        assert!(close(wide_curve(1.0), (0.25, 0.5)));
        let (s, w) = wide_curve(DEFAULT_WIDEN_SENSITIVITY);
        assert!((s + 0.5 * w - 0.6).abs() < 1e-12, "0.5 at 60% of the step");
        assert!(close(wide_curve(7.0), wide_curve(1.0)) && close(wide_curve(f64::NAN), wide_curve(DEFAULT_WIDEN_SENSITIVITY)));
    }

    #[test]
    fn history_round_trips_and_gives_medians() {
        let mut file = CalibFile::default();
        assert!(file.history_params().is_none());
        let rec = |step, gap, r| WearRecord { step, gap, r_px: r };
        file.history = vec![
            ("a".into(), [rec(0.20, 0.9, 50.0), rec(0.18, 0.8, 60.0)]),
            ("b".into(), [rec(0.30, 1.0, 52.0), rec(0.22, 0.9, 62.0)]),
            ("c".into(), [rec(0.22, 1.1, 54.0), rec(0.20, 1.0, 64.0)]),
        ];
        let back = CalibFile::parse(&file.to_json()).unwrap();
        assert_eq!(back.history, file.history);
        let partial = CalibFile { setup_done: true, ..CalibFile::default() };
        assert!(CalibFile::parse(&partial.to_json()).unwrap().setup_done);
        assert!(!CalibFile::parse(&CalibFile::default().to_json()).unwrap().setup_done);
        let h = back.history_params().unwrap();
        assert_eq!((h[0].step, h[0].gap, h[0].r_px), (0.22, 1.0, 52.0));
        assert_eq!((h[1].step, h[1].gap, h[1].r_px), (0.20, 0.9, 62.0));
        let w = WearParams { r_px: 51.0, b_n: 0.8, b_w: 1.0, ap_n: 1.5, ap_cl: 0.6, pitch_n: -14.0, lower_px: 240.0 };
        for _ in 0..HISTORY_MAX + 5 {
            file.push_history("x", &[w, w]);
        }
        assert_eq!(file.history.len(), HISTORY_MAX);
        assert!((file.history.last().unwrap().1[0].step - 0.2).abs() < 1e-9);
    }

    #[test]
    fn calib_files_from_before_anatomical_eyes_are_read_for_the_other_eye() {
        let rec = |step, gap, r| WearRecord { step, gap, r_px: r };
        let wl = WearParams { r_px: 51.0, b_n: 0.8, b_w: 1.0, ap_n: 1.5, ap_cl: 0.6, pitch_n: -14.0, lower_px: 240.0 };
        let wr = WearParams { r_px: 61.0, b_n: 0.7, b_w: 0.9, ap_n: 1.4, ap_cl: 0.5, pitch_n: -12.0, lower_px: 230.0 };
        let ul = UserParams { f_sq: 0.31, pd_min: 2.0, pd_max: 6.0, ..UserParams::default() };
        let ur = UserParams { f_sq: 0.42, pd_min: 2.5, pd_max: 6.5, ..UserParams::default() };
        let file = CalibFile {
            user: Some([ul, ur]),
            user_time: "u".into(),
            user_warnings: vec![format!("左目{MSG_SQUINT_SHALLOW}[f_sq 0.95]"), "左右の差が大きい [下を見たとき 0.39、細め 0.08]".into()],
            pupil_measured: true,
            wear: Some([wl, wr]),
            wear_time: "w".into(),
            wear_widen_measured: Some(true),
            wear_failed_eye: "L".into(),
            history: vec![("a".into(), [rec(0.20, 0.9, 50.0), rec(0.18, 0.8, 60.0)])],
            setup_done: true,
        };
        // Written now: marked, read back as it is.
        let text = file.to_json();
        assert!(text.contains(&format!("\n  {JSON_EYES_ANATOMICAL},\n")), "{text}");
        let (back, converted) = CalibFile::parse_converting(&text).unwrap();
        assert!(!converted);
        assert_eq!((back.user, back.wear, &back.history), (file.user, file.wear, &file.history));
        assert_eq!((back.wear_failed_eye.as_str(), &back.user_warnings), ("L", &file.user_warnings));
        // The same file as builds before 2026-10-07 wrote it (no marker): its L was the right eye.
        let old = text.replace(&format!("  {JSON_EYES_ANATOMICAL},\n"), "").replace("\"version\": 2", "\"version\": 1");
        assert!(!old.contains("\"eyes\""), "{old}");
        let (conv, converted) = CalibFile::parse_converting(&old).unwrap();
        assert!(converted);
        assert_eq!(conv.user, Some([ur, ul]));
        assert_eq!(conv.wear, Some([wr, wl]));
        assert_eq!(conv.history, vec![("a".to_string(), [rec(0.18, 0.8, 60.0), rec(0.20, 0.9, 50.0)])]);
        assert_eq!(conv.wear_failed_eye, "R");
        assert_eq!(conv.user_warnings, [format!("右目{MSG_SQUINT_SHALLOW}[f_sq 0.95]"), "左右の差が大きい [下を見たとき 0.39、細め 0.08]".into()]);
        assert_eq!((conv.pupil_measured, conv.setup_done, conv.wear_widen_measured), (true, true, Some(true)));
        // Saved again it is marked, and read as it is from then on.
        let (again, converted) = CalibFile::parse_converting(&conv.to_json()).unwrap();
        assert!(!converted);
        assert_eq!((again.user, again.wear, again.wear_failed_eye.as_str()), (Some([ur, ul]), Some([wr, wl]), "R"));
        // An old file from before the history: its last wear calibration becomes the history, swapped too.
        let older = CalibFile { history: Vec::new(), ..file.clone() }.to_json().replace(&format!("  {JSON_EYES_ANATOMICAL},\n"), "");
        let (conv, _) = CalibFile::parse_converting(&older).unwrap();
        assert_eq!(conv.history[0].1, [WearRecord::of(&wr), WearRecord::of(&wl)]);
    }

    #[test]
    fn eye_words_of_old_messages_trade_places() {
        assert_eq!(
            swap_eye_words("校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ）[0/486、90 必要]"),
            "校正できた（左目は瞳がうまく見えなかったので、前の値を使うよ）[0/486、90 必要]"
        );
        assert_eq!(
            swap_eye_words(&format!("両目{MSG_PUPIL}[左 12/486・右 30/486、90 必要]。左右の差が大きい")),
            format!("両目{MSG_PUPIL}[右 12/486・左 30/486、90 必要]。左右の差が大きい")
        );
        assert_eq!(other_eye_name("L"), "R");
        assert_eq!(other_eye_name("LR"), "LR");
    }

    #[test]
    fn history_from_old_results_is_read_for_the_other_eye() {
        let dir = std::env::temp_dir().join(format!("eyecam-history-results-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let values = r#""values": {"L": {"widen_step": 0.2, "open_gap": 0.9, "r_px": 50}, "R": {"widen_step": 0.3, "open_gap": 1.1, "r_px": 60}}"#;
        for (name, marker) in [("calib_2026-10-05_19-51-03", String::new()), ("calib_2026-10-08_09-00-00", format!("{JSON_EYES_ANATOMICAL}, "))] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            let text = format!("{{\"kind\": \"wear\", {marker}\"time\": \"{name}\", \"ok\": true, {values}}}");
            std::fs::write(dir.join(name).join("calib_result.json"), text).unwrap();
        }
        let h = CalibFile::history_from_results(&dir);
        let (a, b) = (rec_of(0.2, 0.9, 50.0), rec_of(0.3, 1.1, 60.0));
        assert_eq!(h, vec![("calib_2026-10-05_19-51-03".to_string(), [b, a]), ("calib_2026-10-08_09-00-00".to_string(), [a, b])]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn rec_of(step: f64, gap: f64, r_px: f64) -> WearRecord {
        WearRecord { step, gap, r_px }
    }

    #[test]
    fn auto_baseline_is_the_mode_of_the_warm_up() {
        // A wearer who mostly looks straight (0.80 px-units) but glances and widens a lot (tails): the mode, not the
        // mean, is the open level.
        // 30 s of usable frames: 2700 at 90 fps, 450 at 15.
        for (fps, frames) in [(FPS, 2700), (15.0, 450)] {
            let mut b = AutoBase::default();
            assert_eq!(b.warmup_remaining_s(), WARMUP_S);
            for i in 0..frames {
                let skin = match i % 10 {
                    0..=5 => 40.0 + (i % 3) as f64 * 0.1,
                    6 | 7 => 46.0,
                    _ => 30.0 + (i % 7) as f64,
                };
                assert!(!b.ready, "{fps} fps, frame {i}");
                b.warm(skin, 80.0, 0.5, 1.0 / fps);
                if i == frames / 2 - 1 {
                    assert!((b.warmup_remaining_s() - 15.0).abs() < 1e-6, "{}", b.warmup_remaining_s());
                }
            }
            assert!(b.ready, "{fps} fps");
            // Within the 5-bin smoothing window (2 bins of 0.5) of the true level.
            assert!((b.b - 40.1).abs() <= 1.25, "{}", b.b);
            assert!((b.ap_n - 80.0).abs() <= 1.25, "{}", b.ap_n);
            assert_eq!(b.warmup_remaining_s(), 0.0);
        }
        let mut c = AutoBase::default();
        c.seed(41.0, 79.0);
        assert!(c.ready && c.b == 41.0);
    }

    #[test]
    fn relearn_restarts_only_the_warm_up() {
        let mut e = EyeEngine::default();
        // A wear calibration's levels, and what the engine learnt about the wear meanwhile
        let w = WearParams { r_px: 50.0, b_n: 0.8, b_w: 1.0, ap_n: 1.6, ap_cl: 0.5, pitch_n: -12.0, lower_px: 240.0 };
        e.seed(&w);
        assert!(e.baseline_ready() && e.warmup_remaining_s() == 0.0);
        assert_eq!(e.baseline_px(), Some((40.0, 80.0)));
        e.xmax = 300.0;
        e.x_min = 120.0;
        e.find_x_min = 110.0;
        for k in 0..100 {
            e.base.pitch_typ.push(-10.0 + (k % 3) as f64, 45.0);
            e.r_est.push(50.0, 45.0);
            e.box_open.push(90.0, 45.0);
            e.a_open.push(12.0, 45.0);
        }
        e.t_first = 3.0;
        let pitch = e.base.pitch_typ.value;
        assert!(pitch.is_finite());
        e.relearn();
        // A new warm-up, counted down, while the old levels stay in use
        assert!(e.baseline_ready() && e.relearning());
        assert_eq!(e.warmup_remaining_s(), WARMUP_S);
        assert_eq!(e.baseline_px(), Some((40.0, 80.0)));
        let next = e.base.next.as_ref().unwrap();
        assert!(next.b.is_nan() && next.ap_n.is_nan() && next.skin.is_empty() && next.seconds == 0.0 && !next.ready);
        // ...the rest of the wear kept
        assert_eq!((e.xmax, e.x_min, e.find_x_min, e.t_first), (300.0, 120.0, 110.0, 3.0));
        assert_eq!((e.r_est.value, e.box_open.value, e.a_open.value), (50.0, 90.0, 12.0));
        assert_eq!((e.base.pitch_typ.len(), e.base.pitch_typ.value), (100, pitch));
        // A wear calibration seeds it again at once, as before (and ends the relearn)
        e.seed(&w);
        assert!(e.baseline_ready() && !e.relearning() && e.warmup_remaining_s() == 0.0);
        // reset (a new wear) forgets the wear too
        e.reset();
        assert!(e.base.pitch_typ.value.is_nan() && e.r_est.value.is_nan() && e.xmax == 346.0);
    }

    /// `n` seconds of usable frames at 90 fps with these levels (px) for a relearn's warm-up.
    fn warm_next_for(base: &mut AutoBase, seconds: f64, skin: f64, ap: f64) {
        for _ in 0..(seconds * FPS).round() as usize {
            base.warm_next(skin, ap, 0.5, 1.0 / FPS);
        }
    }

    #[test]
    fn relearn_keeps_the_old_levels_until_the_new_ones_are_learnt() {
        let mut e = EyeEngine::default();
        let w = WearParams { r_px: 50.0, b_n: 0.8, b_w: 1.0, ap_n: 1.6, ap_cl: 0.5, pitch_n: -12.0, lower_px: 240.0 };
        e.seed(&w);
        e.relearn();
        // Half the warm-up: the old levels in use, the new warm-up counting down
        warm_next_for(&mut e.base, 15.0, 46.0, 86.0);
        assert!(e.relearning() && e.baseline_ready());
        assert!((e.warmup_remaining_s() - 15.0).abs() < 0.02, "{}", e.warmup_remaining_s());
        assert_eq!(e.baseline_px(), Some((40.0, 80.0)));
        // process() uses them: it reports what an engine with the old levels and no relearn reports, and an engine with
        // the new ones something else (the same frames for all three, so the same iris radius; the levels are not
        // followed here, to compare them exactly)
        let mut p = Params::default();
        p.tune.track = false;
        let eye = disc_frame(Some((250.0, 200.0, 25.0)));
        let (mut old, mut new) = (EyeEngine::default(), EyeEngine::default());
        old.seed(&w);
        new.seed(&w);
        new.seed_px(46.0, 86.0);
        let o = e.process(&eye, f64::NAN, 0.0, &p);
        let (o_old, o_new) = (old.process(&eye, f64::NAN, 0.0, &p), new.process(&eye, f64::NAN, 0.0, &p));
        assert!(o.b_n.is_finite() && o.b_n == o_old.b_n && o.b_n < o_new.b_n, "{} {} {}", o.b_n, o_old.b_n, o_new.b_n);
        assert_eq!((o.b_w, o.eye_lid, o.eye_wide, o.eye_squint), (o_old.b_w, o_old.eye_lid, o_old.eye_wide, o_old.eye_squint));
        // Pressed again: the new warm-up starts over, the old levels still in use
        e.relearn();
        assert_eq!(e.warmup_remaining_s(), WARMUP_S);
        assert_eq!(e.baseline_px(), Some((40.0, 80.0)));
        warm_next_for(&mut e.base, 29.5, 46.0, 86.0);
        assert!(e.relearning() && e.baseline_px() == Some((40.0, 80.0)));
        // Ready: the new levels take over, from the old ones over RELEARN_RAMP_S
        warm_next_for(&mut e.base, 0.5, 46.0, 86.0);
        assert!(!e.relearning() && e.baseline_ready() && e.warmup_remaining_s() == 0.0);
        assert_eq!((e.base.b, e.base.ap_n), (46.0, 86.0));
        assert_eq!(e.baseline_px(), Some((40.0, 80.0)), "no jump at the switch");
        for _ in 0..(0.5 * RELEARN_RAMP_S * FPS).round() as usize {
            e.base.tick(1.0 / FPS);
        }
        let (b, ap) = e.baseline_px().unwrap();
        assert!((b - 43.0).abs() < 1e-6 && (ap - 83.0).abs() < 1e-6, "halfway: {b} {ap}");
        // ...also through process(): its level moves on with the frames from the old engine's to the new one's, and
        // stays at the new one's after the ramp
        let mut last = 0.5;
        for k in 1..=(RELEARN_RAMP_S * FPS) as usize {
            let t = k as f64 / FPS;
            let o = e.process(&eye, f64::NAN, t, &p);
            let (o_old, o_new) = (old.process(&eye, f64::NAN, t, &p), new.process(&eye, f64::NAN, t, &p));
            let f = (o.b_n - o_old.b_n) / (o_new.b_n - o_old.b_n);
            assert!(f >= last - 1e-9 && f <= 1.0 + 1e-9, "{k}: {f}");
            last = f;
        }
        assert!((last - 1.0).abs() < 1e-9, "{last}");
        assert!(e.base.ramp.is_none() && e.baseline_px() == Some((46.0, 86.0)));
        let (o, o_new) = (e.process(&eye, f64::NAN, 3.0, &p), new.process(&eye, f64::NAN, 3.0, &p));
        assert_eq!((o.b_n, o.b_w, o.eye_lid, o.eye_wide), (o_new.b_n, o_new.b_w, o_new.eye_lid, o_new.eye_wide));
        // A relearn during a ramp starts from where the ramp is
        e.base.ramp = Some((40.0, 80.0, 0.5 * RELEARN_RAMP_S));
        e.relearn();
        assert_eq!(e.baseline_px(), Some((43.0, 83.0)));
        assert!(e.base.ramp.is_none() && e.relearning());
    }

    #[test]
    fn relearn_without_levels_and_a_new_wear_start_the_warm_up_over() {
        // No levels yet (just put on): the warm-up starts over, nothing in use meanwhile, as before
        let mut e = EyeEngine::default();
        for _ in 0..(10.0 * FPS) as usize {
            e.base.warm(46.0, 86.0, 0.5, 1.0 / FPS);
        }
        assert!(!e.baseline_ready() && (e.warmup_remaining_s() - 20.0).abs() < 0.02);
        e.relearn();
        assert!(!e.baseline_ready() && !e.relearning() && e.baseline_px().is_none());
        assert_eq!(e.warmup_remaining_s(), WARMUP_S);
        assert!(e.base.b.is_nan() && e.base.skin.is_empty() && e.base.seconds == 0.0);
        let p = Params::default();
        let o = e.process(&disc_frame(Some((250.0, 200.0, 25.0))), f64::NAN, 0.0, &p);
        assert!(o.b_n.is_nan() && o.eye_wide == 0.0 && o.eye_squint == 0.0);
        // A new wear (reset) during a relearn: everything goes, the warm-up from nothing, as before
        let w = WearParams { r_px: 50.0, b_n: 0.8, b_w: 1.0, ap_n: 1.6, ap_cl: 0.5, pitch_n: -12.0, lower_px: 240.0 };
        e.seed(&w);
        e.relearn();
        warm_next_for(&mut e.base, 10.0, 46.0, 86.0);
        e.reset();
        assert!(!e.baseline_ready() && !e.relearning() && e.baseline_px().is_none());
        assert_eq!(e.warmup_remaining_s(), WARMUP_S);
        assert!(e.base.ramp.is_none() && e.base.b.is_nan() && e.base.seconds == 0.0);
    }

    /// `n` frames of the lower-lid trial at a lower line `y` and pupil centre `cy` (px, R 55, 90 fps: every second
    /// frame teaches the relaxed level when `rest_ok`, the pupil seen then; no margin line); the last (raise, value).
    fn lower_steps(l: &mut LowerLid, n: usize, y: f64, cy: f64, rest_ok: bool, hold: bool) -> (f64, f64) {
        let mut out = (f64::NAN, f64::NAN);
        for k in 0..n {
            let lines = LowerLines { step: y, ridge: f64::NAN, cy, seen: rest_ok };
            let (raise, v, _) = l.step(lines, 55.0, rest_ok && k % 2 == 0, false, hold, 5, 45.0);
            out = (raise, v);
        }
        out
    }

    #[test]
    fn the_lower_lid_trial_reads_a_raise_above_the_relaxed_level_apart_from_the_gaze() {
        let mut l = LowerLid::new();
        // Before the relaxed level is known: no raise, 0
        let (raise, v) = lower_steps(&mut l, 20, 255.0, 200.0, true, false);
        assert!(raise.is_nan() && v == 0.0, "{raise} {v}");
        // Relaxed for 2 s: no raise
        let (raise, v) = lower_steps(&mut l, 180, 255.0, 200.0, true, false);
        assert!(raise.abs() < 1e-9 && v == 0.0, "{raise} {v}");
        // Looking down: the pupil 20 px lower, the lower lid 0.5 x that: still relaxed
        let (raise, v) = lower_steps(&mut l, 20, 265.0, 220.0, true, false);
        assert!(raise.abs() < 1e-9 && v == 0.0, "{raise} {v}");
        // Looking up: the pupil 20 px higher, the lower lid as much: still relaxed (0.5 x would read a raise)
        let (raise, v) = lower_steps(&mut l, 20, 235.0, 180.0, true, false);
        assert!(raise.abs() < 1e-9 && v == 0.0, "{raise} {v}");
        // The lid raised 0.35 R (19.25 px) with the pupil hidden (the last pupil's centre): fully raised once the
        // median has moved; half way at 0.215 R
        let (raise, v) = lower_steps(&mut l, 20, 255.0 - 0.35 * 55.0, 200.0, false, false);
        assert!((raise - 0.35).abs() < 1e-9 && (v - 1.0).abs() < 1e-9, "{raise} {v}");
        let (raise, v) = lower_steps(&mut l, 20, 255.0 - 0.215 * 55.0, 200.0, false, false);
        assert!((raise - 0.215).abs() < 1e-9 && (v - 0.5).abs() < 1e-9, "{raise} {v}");
        // A blink (held): the closed lids' line far below is not read, the value stays
        let (_, v) = lower_steps(&mut l, 30, 300.0, 200.0, false, true);
        assert!((v - 0.5).abs() < 1e-9, "{v}");
        // A lower line below the relaxed level is no raise either
        let (raise, v) = lower_steps(&mut l, 20, 255.0 + 10.0, 200.0, false, false);
        assert!(raise < 0.0 && v == 0.0, "{raise} {v}");
    }

    #[test]
    fn the_lower_lid_raise_does_not_move_when_the_iris_radius_estimate_drifts() {
        // Relaxed at R 50 (the line 40 px below the pupil), then the same picture with the radius read as 40 px: no
        // raise; 10 px higher, 0.25 R at the new radius
        let mut l = LowerLid::new();
        let lines = |step: f64| LowerLines { step, ridge: f64::NAN, cy: 200.0, seen: true };
        for k in 0..300 {
            l.step(lines(240.0), 50.0, k % 2 == 0, false, false, 5, 45.0);
        }
        let mut last = (f64::NAN, f64::NAN, f64::NAN);
        for _ in 0..20 {
            last = l.step(lines(240.0), 40.0, false, false, false, 5, 45.0);
        }
        assert!(last.0.abs() < 1e-9 && last.1 == 0.0, "{last:?}");
        for _ in 0..20 {
            last = l.step(lines(230.0), 40.0, false, false, false, 5, 45.0);
        }
        assert!((last.0 - 0.25).abs() < 1e-9, "{last:?}");
    }

    #[test]
    fn a_long_raise_does_not_teach_the_relaxed_level_until_the_stall_guard_lets_it() {
        // Relaxed at 255 for 20 s, then a raise of 0.4 R (pupil seen, as in a smile) for 30 s: it stays a raise through
        // the first 20 s of samples (not learnt), then the guard lets the raised frames teach the level, and the
        // raise shrinks as the window fills with them
        let r = 55.0;
        let mut l = LowerLid::new();
        let lines = |step: f64| LowerLines { step, ridge: f64::NAN, cy: 200.0, seen: true };
        for k in 0..1800 {
            l.step(lines(255.0), r, k % 2 == 0, false, false, 5, 45.0);
        }
        let raised = 255.0 - 0.4 * r;
        let mut at = Vec::new();
        for k in 0..2700 {
            at.push(l.step(lines(raised), r, k % 2 == 0, false, false, 5, 45.0).0);
        }
        // 900 samples (20 s at 45 a second) turned away: 1800 frames
        assert!(at[100..1790].iter().all(|v| (v - 0.4).abs() < 1e-9), "{:?}", &at[1780..1790]);
        // Once the level has come up to within LOWER_LEARN_MAX the raised frames are not turned away any more
        assert!(at[2699] < 0.2 && l.turned_away == 0, "{} {}", at[2699], l.turned_away);
        // Under LOWER_LEARN_MAX the frames teach it as before: 0.2 R for 60 s becomes the relaxed level's quantile
        let mut m = LowerLid::new();
        for k in 0..1800 {
            m.step(lines(255.0), r, k % 2 == 0, false, false, 5, 45.0);
        }
        let mut last = f64::NAN;
        for k in 0..5400 {
            last = m.step(lines(255.0 - 0.2 * r), r, k % 2 == 0, false, false, 5, 45.0).0;
        }
        assert!(last.abs() < 1e-9 && m.turned_away == 0, "{last}");
    }

    #[test]
    fn the_relaxed_lower_lid_level_is_a_low_quantile_so_a_line_flickering_below_the_margin_is_no_raise() {
        // The line on the lid margin (255) on 60% of the frames and 0.4 R lower on the rest, in runs of 2 frames
        let mut l = LowerLid::new();
        let mut vals = Vec::new();
        for k in 0..900 {
            let y = if (k / 2) % 5 < 3 { 255.0 } else { 255.0 + 0.4 * 55.0 };
            let lines = LowerLines { step: y, ridge: f64::NAN, cy: 200.0, seen: true };
            vals.push(l.step(lines, 55.0, k % 2 == 0, false, false, 5, 45.0).1);
        }
        assert!(vals[300..].iter().all(|&v| v == 0.0), "{:?}", &vals[300..320]);
    }

    #[test]
    fn the_lower_lid_trial_measures_the_margin_line_while_the_pupil_is_seen_and_the_step_line_by_its_offset_without() {
        let r = 55.0;
        let mut l = LowerLid::new();
        let lines = |step: f64, ridge: f64, seen: bool| LowerLines { step, ridge, cy: 200.0, seen };
        // The pupil seen, the margin line at 252, the step line 3 px below it and 0.4 R lower in turn (runs of 2): the
        // margin line is measured, no raise
        for k in 0..900 {
            let step = if (k / 2) % 2 == 0 { 255.0 } else { 255.0 + 0.4 * r };
            let (raise, v, line) = l.step(lines(step, 252.0, true), r, k % 2 == 0, false, false, 5, 45.0);
            if k >= 300 {
                assert!(line == 252.0 && raise.abs() < 1e-9 && v == 0.0, "{k}: {raise} {v} {line}");
            }
        }
        // Only the frames with the two lines near taught the offset (3 px): the pupil hidden, the step line at 255 is
        // read as the margin at 252, no raise; 0.35 R higher, fully raised
        let mut last = (f64::NAN, f64::NAN, f64::NAN);
        for _ in 0..20 {
            last = l.step(lines(255.0, f64::NAN, false), r, false, false, false, 5, 45.0);
        }
        assert!((last.2 - 252.0).abs() < 1e-9 && last.0.abs() < 1e-9 && last.1 == 0.0, "{last:?}");
        for _ in 0..20 {
            last = l.step(lines(255.0 - 0.35 * r, f64::NAN, false), r, false, false, false, 5, 45.0);
        }
        assert!((last.0 - 0.35).abs() < 1e-9 && (last.1 - 1.0).abs() < 1e-9, "{last:?}");
        // Without the pupil a dark line is not taken (a squint's slit), nor one far above or below the step line
        for (ridge, seen) in [(240.0, false), (255.0 - 0.7 * r, true), (255.0 + 0.1 * r, true)] {
            let (_, _, line) = l.step(lines(255.0, ridge, seen), r, false, false, false, 5, 45.0);
            assert!((line - 252.0).abs() < 1e-9, "{ridge} {seen}: {line}");
        }
    }

    #[test]
    fn the_lower_lid_trial_is_off_by_default_and_follows_the_lower_lid_with_the_switch() {
        let open = |lower: usize| lid_frame_between(Some((250.0, 200.0)), 130..lower);
        // Off (the default): nothing, and nothing kept
        let p = Params::default();
        let mut e = EyeEngine::default();
        for k in 0..10 {
            let o = e.process(&open(270), f64::NAN, k as f64 / FPS, &p);
            assert!(o.lower_lid.is_nan() && o.lower_raise.is_nan());
        }
        assert!(e.lower_lid.is_none());
        // On: relaxed for 3 s, then the lower lid 20 px higher (the iris radius about 55 px: 0.36 R)
        let p = Params { tune: Tune { lower_lid: true, ..Tune::default() }, ..Params::default() };
        let mut e = EyeEngine::default();
        let mut t = 0.0;
        let mut last = None;
        for k in 0..270 {
            t = k as f64 / FPS;
            last = Some(e.process(&open(270), f64::NAN, t, &p));
        }
        let o = last.unwrap();
        assert!(o.f.ok_pupil && (o.f.lower_y - 270.0).abs() < 3.0, "{o:?}");
        assert!(o.lower_raise.abs() < 0.05 && o.lower_lid == 0.0, "{o:?}");
        for k in 1..=30 {
            last = Some(e.process(&open(250), f64::NAN, t + k as f64 / FPS, &p));
        }
        let o = last.unwrap();
        assert!((o.f.lower_y - 250.0).abs() < 3.0 && o.lower_raise > 0.3 && o.lower_lid > 0.8, "{o:?}");
        // The other outputs are the same with the switch on or off
        let off = Params::default();
        let (mut a, mut b) = (EyeEngine::default(), EyeEngine::default());
        for k in 0..120 {
            let img = open(if k < 90 { 270 } else { 250 });
            let t = k as f64 / FPS;
            let (x, y) = (a.process(&img, f64::NAN, t, &p), b.process(&img, f64::NAN, t, &off));
            let outs = |o: &Out| (o.eye_lid, o.eye_wide, o.eye_squint, o.closed, o.aperture, o.f.lower_y);
            assert_eq!(outs(&x), outs(&y));
        }
    }
}

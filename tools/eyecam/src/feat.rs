//! Per-eye, per-frame classical features: a port of tools/eyecam/analysis/feat2.py (the "base" variant the
//! cross-wear evaluation chose). Works on upright 400x400 frames (the left eye flipped vertically, see
//! `vision::UPSIDE_DOWN_EYE`).
//!
//! Pipeline: grey opening 9x9 (removes glints) -> darkest compact blob = pupil -> 64 rays from the blob centre,
//! sub-pixel pupil->iris crossing, robust ellipse (diameter = 2a) -> iris radius from the limbus -> upper lid
//! "skin line" (bright skin -> dark band, DP path along the vertical gradient, pupil masked) and its margin below,
//! lower lid (dark -> bright skin) -> box brightness where the iris should be (closed lids are bright skin).
//!
//! Numerical details follow the prototype (numpy's int() truncation, banker's rounding, percentile interpolation,
//! first-index argmin/argmax) so features agree with it; see the agreement report in the README.

use crate::vision::{self, CcBufs, Component, Ellipse, GaussBufs, H, MorphBufs, Quad, Rect, W};

const NRAY: usize = 64;
/// Median margin - skin line offset (px) when the margin itself is not found (feat2.MARGIN_OFF).
pub const MARGIN_OFF: f64 = 7.0;
/// Left edge of every search region in the prototype. The small-x side of both upright images is the TEMPORAL side
/// (toward the ear: a pupil moves toward it as the eye turns outward, and toward large x as it turns inward; the
/// 2026-10-09 recordings against Valve's gaze); it is dark shading there, as dark as the pupil.
pub const X_MIN: f64 = 186.0;
/// The live search's left edge adapts per wear (`search_x_min`) within these bounds.
pub const X_MIN_LO: f64 = 100.0;
/// The rows the pupil is looked for in (from, to; the window's x runs from the left edge to the lens edge). The panel's
/// eye preview draws the window too (preview.rs).
pub const SEARCH_Y0: usize = 70;
pub const SEARCH_Y1: usize = 320;
/// The prototype's opening is computed from this column on (exact from 8 columns further), the blurred image from
/// OPF_X0. The leftmost samples ever taken are the iris rays on the temporal side, 95 px left of a pupil that is right
/// of X_MIN. The live search starts them `OPEN_BEFORE` columns left of its own left edge instead (room for a pupil
/// centred up to 20 px left of it, cut by the window; each 10 columns cost about 1% of the frame time).
const OPEN_X0: usize = 72;
const OPF_X0: usize = 80;
const OPEN_BEFORE: usize = 124;
/// Blobs refined per frame in the live search (in score order; the first that refines is the pupil).
const MAX_CANDIDATES: usize = 3;
/// A blob that touches the search window's left edge only counts as a pupil when at least this share of the rays
/// pointing left (outside the window) find the pupil's edge: dark shading cut by the window has no edge there.
const EDGE_LEFT_SHARE: f64 = 0.4;
/// The second search without the prior only looks at blobs at least this far (px) from it.
const RETRY_MIN_JUMP: f64 = 40.0;
/// The grey steps above the search window's dark level (its 0.5th percentile) the blobs are thresholded at, in turn, up
/// to the first level whose best blob has a radius over 9 px.
const BLOB_LEVELS: [f64; 3] = [14.0, 22.0, 32.0];
/// The fallback search (`Extractor::extract`): when the usual levels give only a partial pupil (`PARTIAL_PUPIL_VIS`),
/// or no pass at all gives one (it runs last then, after the prior-less, extended and dim-side passes), the blobs are
/// looked for once more at each of these levels in turn, with the finer ray step
/// FALLBACK_RAY_STEP, the level that gave the last frame's pupil first (`fallback_levels`). With the eye turned toward
/// the temple the iris beside the pupil can be shaded as dark as the pupil, and the window's dark level then falls
/// below the pupil's inside: the usual levels give the pupil's darkest core alone (the rays' outer band, 1.25-1.7 of
/// the blob's radius, then lies inside the pupil) or a blob merged with the shading (touching the window's top and
/// bottom, or too big). 10-18 fall between them and take the pupil whole.
/// The levels, the ray step and the `vis` limits below were chosen on the proposer's own recordings (one wearer, with
/// and without lens inserts, 2026-11-23 .. 27): toward the temple at 10-30 degrees of Valve's yaw the pupil was found on
/// 20-62% of the frames before and 96-98% after, and the frames where its circle pulses (its semi-axis up, down, up by
/// over 8% on three frames: a "2-cycle") fell from 5278 to 1258 over 22 eyes. 18, 16 then 10, with the last level
/// first, pulsed least there: 10 and 18 alone flipped between a whole fit and a partial one on large pupils, and a fourth
/// level (12 or 13) took thin arcs of the pupil looking far toward the temple.
const FALLBACK_BLOB_LEVELS: [f64; 3] = [18.0, 16.0, 10.0];
/// A ray finds the pupil's edge only where its outer band is this many grey steps brighter than the pupil's inside
/// (`refine_pupil`).
const RAY_STEP: f64 = 14.0;
/// The fallback's ray step. Toward the temple the iris is only 9-12 steps brighter than the pupil (one frame of the
/// proposer's right eye, 8 sectors: 27 inside, 37-40 temporal, up and down, 60-70 nasal), so at RAY_STEP only the
/// nasal rays pass and the fit is an arc. The fallback's outline for the eye-camera gaze (`Pupil::outline`) is its own
/// fit, without the re-measured rays of OUTLINE_FLOOR, OUTLINE_DIP_TOP and OUTLINE_BAND_RHO: with the temporal iris
/// only a little brighter than the pupil, a ray toward it finds the pupil's edge at this step but its band is darker
/// than the rays' usual level, so the floor rule took it out to the iris's own rim (a synthetic pupil of radius 20 came
/// out as an outline of 42 x 31 px, centred 13 px toward the temple). Those rules were tuned for glints on the rim of a
/// pupil the usual step sees.
const FALLBACK_RAY_STEP: f64 = 9.0;
/// A pupil of the usual levels is partial when under this share of its rays reached its edge (`Pupil::vis`): its
/// ellipse is extended from an arc, small and unsteady, and the fallback runs on its frame too; a whole pupil of the
/// fallback's (WHOLE_PUPIL_VIS) replaces it. At 0.85 the fallback won on most frames of a bright scene whose usual
/// pupil is steady but just partial (0.7-0.88), at another size, and the circle alternated between the two fits.
const PARTIAL_PUPIL_VIS: f64 = 0.7;
/// After a frame whose pupil came from the fallback (`Extractor::fb_level`) the fallback also runs on a usual pupil
/// under this `vis`, so a run of fallback pupils is not broken by single usual ones at another size.
const STICKY_PUPIL_VIS: f64 = 0.97;
/// A fallback pupil replaces a partial one of the usual levels only when this share of its rays reached its edge: a
/// partial pupil is only ever replaced by a whole one. A fallback pupil under it, taken where no pass found anything
/// (the fallback then runs last), is a partial one (`Diag::fallback_partial`): the live engine keeps it for the lids
/// and the box, but not for the gaze or the pupil's size, and only near the last pupil that was not one
/// (`Search::partial_near`).
pub const WHOLE_PUPIL_VIS: f64 = 0.9;
/// A pupil of the usual levels is sparse when under this share of its rays reached its edge (the arc of an ellipse
/// that is not the pupil's): when no fallback level has a whole pupil, the best of theirs that reached this share too
/// replaces it (`Spare`).
const SPARSE_PUPIL_VIS: f64 = 0.5;
/// The rays look for the pupil's edge up to this many blob radii out, and a fit (live rules) whose semi-axis is
/// longer is refused: with the rays passing on one side only (`vis` 0.15-0.35, the iris shaded or the lid dark on the
/// other) the ellipse is extrapolated from a short arc and comes out several times the pupil (the proposer's
/// recordings: single frames at 31-54 px against a usual 18, 2.2-4.4 r0). The developer's 2026-11-13 wear calibration
/// had one such fit (33 px, `vis` 0.30) just before its close step, and its box then missed the close. The outline's
/// own reach is unchanged: its floored rays run to the ray's end and its re-measured ones to 1.9 of the fit's radius.
const RAY_REACH: f64 = 1.9;
/// The iris radius's rays toward large x take the strongest dark -> bright rise. Where something brighter than the
/// sclera lies beyond it (a prescription insert's glare band that is not saturated, so `glare_columns` does not see
/// it), that edge can be the stronger one and the radius comes out far too large: issue 38's right eye was calibrated
/// at R 88 px (left 40.8, its pupil 1.2 x the left one's), which doubles the iris box and the lid bands. With
/// `Extractor::iris_first` an earlier rise at least IRIS_FIRST_SHARE as strong, the gradient falling below IRIS_VALLEY
/// of it in between, is taken as the limbus instead.
/// Replays with the first-rise fit on from the start (26 recordings, a picture shifted up 25 px with a nasal band of
/// 235 from x 300 that pulls the fit out to a median of 79 / 75 px, against 61 / 54 without): at 0.35 the radius came
/// back to 62 / 58 px, closes missed in free use 1.27 -> 0.84 a minute, squint 0.81 -> 0.87, widen 0.72 -> 0.80, but
/// false half-shut 5.3% -> 7.9%; at 0.5, 73 / 68 px and 1.06 a minute. On the original recordings it changed little
/// (closes missed 0.39 -> 0.40 a minute), and the switch itself never happens there.
const IRIS_FIRST_SHARE: f64 = 0.35;
const IRIS_VALLEY: f64 = 0.5;
/// The limbus radius (`Features::limbus_r`, the panel's IPD measurement's) is the largest group of the iris rays' radii
/// that agree within this share of one of them (on a tie the smaller radius), not the median of all of them as
/// `iris_r`: with the IPD dial set narrower than the eyes the lids cut into the ray fan (their edges read beyond the
/// limbus), and the median of all landed in the lids' radii. 2026-12-13 dial recording (one wearer, the dial held from
/// about 6 mm narrower than the eyes to about 6 mm wider): with the dial about 2 / 4 / 6 mm narrower the right eye's
/// iris_r read 1.4-1.5 times the radius from its limbus rays (in 39 / 33 / 1% of its frames), and the panel's IPD
/// estimate came out about 5 / 6.6 mm narrower than the ruler / none; from the group within 0.5 mm of the ruler, and
/// within 0.7 mm from the eyes' width to about 6 mm wider (within 0.6 mm before). iris_r itself (the lids' scale) is
/// unchanged: on a second wearer's 2026-12-10 recordings the group moved their lids too (closed read differently in
/// 0.1-1% of frames).
/// Since 2026-12-18 the limbus's rays toward large x take the first rise out of the iris (as `Extractor::iris_first`
/// does for iris_r, IRIS_FIRST_SHARE / IRIS_VALLEY, from the profile's first gradient on), whatever iris_first says:
/// with the dial narrower the eye is seen more from the side, the limbus's own rise is weak and the lid's edge and the
/// glints beyond it are the strongest, and on the Frame the live limbus read 1.4-1.5 x the running radius in most of a
/// window's frames, so the panel never got a steady estimate. 2026-12-18 short dial recording (the same wearer, dial
/// about 6 mm narrower): the right eye's limbus over 1.2 x the running radius in 18% of the frames -> 1%, its median
/// unchanged, the panel's estimates within 0.3 mm of before at every hold; 2026-12-13 dial recording within 0.35 mm
/// of before at every hold, the same runs finishing; the second wearer's 2026-12-10 recordings: one moved 0.04 mm at
/// most, the two taken while the headset was still settling by a median of 0.16 / 0.17 mm and up to 1.0 / 1.3
/// mm on single runs (their runs already spread over 1.2 / 0.7 mm), every run finishing as before. iris_r and
/// everything from it are unchanged (replay CSVs byte-identical).
const IRIS_GROUP_SHARE: f64 = 0.08;
/// Since 2026-12-20 the limbus's rays toward large x also take a weaker rise before the rule above's: at least this
/// share of the ray's threshold (`Levels::step`) and of its strongest rise, where that rule needs the whole threshold
/// and IRIS_FIRST_SHARE, with the same IRIS_VALLEY after it, the first such on each ray. Where the two rules' groups
/// differ (by IRIS_GROUP_SHARE) the one nearer the engine's running limbus radius is the limbus
/// (`Extractor::limbus_ref`, learnt only from the frames where they agree, `Features::limbus_clear`; the rule above
/// alone without it). With the IPD dial about 4 mm narrower than the eyes (2026-12-20 dial recording, the same wearer)
/// the left eye's limbus rises were 0.6-0.85 of the threshold and 0.2-0.35 of the strongest rise (the lower lid, and a
/// bright reflection beyond the sclera), so most rays took the edges beyond: the left limbus read about 1.43 x its own
/// radius at the middle in 52% of the frames there (38% with the dial 2 mm narrower). The first version of this
/// (2026-12-20) chose against the running iris radius, which is no limbus: on a wear whose iris radius ran on an edge
/// beyond the limbus (the right eye at about 1.45 x its limbus, the Frame 2026-12-21) it chose those edges and kept the
/// running radius there, and the panel's IPD measurement never got steady.
const LIMBUS_RISE_FLOOR: f64 = 0.6;
const LIMBUS_RISE_SHARE: f64 = 0.2;
/// Since 2026-12-26 a group of the rays toward large x (IRIS_GROUP_SHARE) is the limbus only with at least this many of
/// its rays within LIMBUS_MIDDLE_DEG of the horizontal: with the sclera hardly brighter than the iris, or a wide pupil
/// next to a gradual limbus, the middle rays find no edge there, and a few rays into the upper lid and a few into the
/// lower one can agree by chance. Both rules (LIMBUS_RISE_FLOOR) then give that same group, so the running limbus
/// radius learnt it as well (`Features::limbus_clear`), and the panel's check against that radius let it through: in a
/// replay with the eyes held on the middle dot one eye's limbus and its running radius both read about 1.4 x, and the
/// IPD would have come out about a tenth too narrow. Such a frame has no limbus radius now. Replays of 13 recordings
/// (two wearers): radii over 1.15 x the recording's median 1-42% of an eye's frames -> 0.4-23%, with the dial held still
/// the panel's estimates within 0.2 mm of before at every setting.
const LIMBUS_MIDDLE_DEG: i32 = 20;
const LIMBUS_MIDDLE_RAYS: usize = 2;

/// Whether the group around a limbus radius `r` (limbus_group's, of these rays' (radius, degrees from the horizontal))
/// has LIMBUS_MIDDLE_RAYS of its rays near the horizontal.
fn limbus_in_the_middle(rays: &[(f64, i32)], r: f64) -> bool {
    let middle = |&&(x, deg): &&(f64, i32)| deg.abs() <= LIMBUS_MIDDLE_DEG && (x - r).abs() < IRIS_GROUP_SHARE * r;
    rays.iter().filter(middle).count() >= LIMBUS_MIDDLE_RAYS
}

/// The largest group of radii (IRIS_GROUP_SHARE): its median, then the median of the radii within the share of that,
/// and how many those are; NaN with fewer than 3.
fn limbus_group(rho: &[f64]) -> (f64, u32) {
    let near = |c: f64| rho.iter().copied().filter(move |&r| (r - c).abs() < IRIS_GROUP_SHARE * c);
    let mut best = (0, f64::NAN);
    for &c in rho {
        let n = near(c).count();
        if n > best.0 || (n == best.0 && c < best.1) {
            best = (n, c);
        }
    }
    if best.0 == 0 {
        return (f64::NAN, 0);
    }
    let med = vision::median(&mut near(best.1).collect::<Vec<f64>>());
    let mut keep: Vec<f64> = near(med).collect();
    let n = keep.len() as u32;
    (if n >= 3 { vision::median(&mut keep) } else { f64::NAN }, n)
}
/// A pupil from the extended search (`Search::find_x_min`) must have its small-x (temporal) edge left of `x_min` +
/// this many px: one further in is for the search inside `x_min` to find, and is not taken from the extended one (the
/// same distance as `live::EDGE_LOST_PX`).
pub const EXT_EDGE_PX: f64 = 16.0;
/// The largest pupil semi-axis (px) the extended search looks for (`refine_pupil` takes up to 60).
const EXT_MAX_A: f64 = 60.0;
/// An upper lid line whose path runs along its search band's first or last LID_EDGE_ROWS + 1 rows for at least
/// LID_EDGE_SHARE of its inlier columns is not a line at all: with nothing to follow in the band, the path is pushed
/// against one of its edges. With the pupil seen, such a frame has no upper lid line (`Features::upper_edge`; live
/// holds the last values, a calibration leaves the frame out). One wearer's widened lid (2026-10-17, a 0.7.9 wear
/// calibration) left the band above for whole widen steps: the left eye's line sat on the band's bottom row
/// (-0.43 to -0.47 R, under the pupil centre) in 302 of 396 widen frames and read as an eye almost shut. The
/// developer's 84 calibrations have no frame at either edge (lines within -0.40 .. 1.5 R, the band -0.43 .. 2.1).
/// Not without the pupil: a closing lid really does come down to the band's bottom.
pub const LID_EDGE_SHARE: f64 = 0.5;
const LID_EDGE_ROWS: usize = 1;
/// The lower lid line has the same rule at the far (bottom) edge of its band only, with or without the pupil: a line
/// pushed against cy + 1.9 r is no lower lid, while a closing eye's lines do meet at the band's top. The developer's
/// recordings: lower lines with the pupil within 0.40 .. 1.44 r of its centre, without it 0.19% of frames past 1.8 r.
/// The engine uses the last lower line seen with the pupil instead (and for one found without the pupil far below it,
/// live::LOWER_DROP_MAX).
/// And the upper line cannot be below the pupil's centre while the pupil is seen whole (UPPER_WHOLE_VIS of its rays
/// reach its edge: a lid that low hides its upper half): the same wearer's left eye had its upper line at -0.25 r, under
/// the centre, on more than half of its widen frames; the developer's recordings, 0.001% of such frames.
const UPPER_WHOLE_VIS: f64 = 0.75;
/// The pupil also counts as seen whole there when UPPER_WHOLE_VIS of its rays within UPPER_RAYS_DEG of straight up (11 of
/// the 64) reach its edge: a lowered upper lid hides the pupil's top first, while a pupil whose iris is shaded on the
/// temporal side loses its sideways rays (the step to the iris under the ray step) and keeps its top ones. Without it,
/// such a pupil's upper line was kept under its centre and not searched for again above it, and the open eye read
/// squinted (the idea and its first numbers from the proposer's own recordings: a dark-scene contrib recording's
/// right eye read squinted on most normal frames). 20 and 45 degrees gave the same there. A top ray can still end on
/// the lid's own edge, though (a crossing between 0.5 and 1.9 of the blob's radius, the skin over a lowered lid), so a
/// partial pupil of the fallback levels (`Diag::fallback_partial`: a squint or a half-open eye) does not use it, and
/// it counts only with at least UPPER_RAYS_MIN of those rays measured (a pupil cut by the window's left edge has some
/// skipped).
const UPPER_RAYS_DEG: f64 = 30.0;
const UPPER_RAYS_MIN: usize = 6;
/// The pupil's outline for the eye-camera gaze (the live file's shape part, `Pupil::outline`): a ray whose own outer
/// band is darker than the rays' usual level less OUTLINE_FLOOR of their step from the pupil, though light enough to
/// give an edge against it (a part of the pupil lighter than its core, as next to glints on its rim, where the 9x9
/// opening leaves a grey plateau), is measured against that floor instead, out to the end of the ray. Not a ray whose
/// band is as dark as the pupil (lashes or a lid over the rim): its next step out is where they end, not the rim.
/// On the developer's re-seat recordings (2026-11-14) glints on the rim had cut the fitted pupil to b/a 0.62-0.68 where
/// it was round a round before, and the eyeball filter turned 30-46 degrees the wrong way at those corners; with the
/// floor the corners came within a few degrees (0.2 and 0.5 flickered more from frame to frame). The pupil itself (its
/// size, centre and the lids found from it) keeps the plain fit.
const OUTLINE_FLOOR: f64 = 0.3;
/// An outline point is also taken past such a plateau when the ray's own level finds it first: the crossing after the
/// ray's last dip back below its level within the pupil's own reach (1.9 r0), if
/// all the ray had above that level before the dip stayed below OUTLINE_DIP_TOP of the step from the pupil to the rays'
/// usual level (lighter than the pupil, darker than the iris: not past the iris to a lid's or the lashes' shadow). The
/// blob the rays start from leaves the plateau out, so it is small and off to the other side, its rays' outer band then
/// straddles the rim on the plateau's side and the level found there is low enough for the plateau to pass it. On the
/// re-seat recordings the right eye's outline at the lower left flipped from frame to frame between the round pupil
/// (1-b/a 0.02-0.06) and the part left of two glints (0.31-0.36, the centre 4-5 px off), 22% of its frames there, and
/// turned the eyeball filter the mirror way; after this 1.2% (2026-11-15). Without the iris check (0.5: 9%) the
/// re-seat runs came out worse (2.81 against 2.64 degrees). A ray with no crossing after its dip, or one past its
/// reach, keeps the first one (without that, whole rims read as cut: the right eye's rim 0.98 or more at the lower
/// right of the second re-seat run in 60% of the frames, against 89% before and after). A dip looked for out to the
/// floor's end of the ray instead (2 r0 + 6) came out a little worse (second re-seat run 3.00 against 2.95 degrees).
const OUTLINE_DIP_TOP: f64 = 0.75;
/// A ray that found no edge at all, where the pupil's fit reaches past OUTLINE_BAND_RHO of the blob's radius along it,
/// is tried again for the outline with its outer band measured from the fit's rim (1.25-1.7 of the fit's radius along
/// the ray) and the crossing looked for out to 1.9 of it. An elongated pupil (an eye turned well up or down, b/a
/// 0.6) reaches 1.5 r0 at the ends of its long axis, where the band then lies on the rim's own transition and is too
/// dark against the pupil: those rays found no edge, and the left eye at the re-seat runs' upper left read rim
/// 0.86-0.88 with its ellipse right on the pupil, so the eyeball filter went by the pupil alone there (frames with rim
/// 0.98 or more: 0% -> 46% / 22%; the right eye at the upper right 10% -> 87%, 8% -> 77%). Rays darker beyond the rim
/// (lashes or a lid as dark as the pupil) still find no edge. Re-seat runs 2.95 -> 2.69 and 2.64 -> 2.66 degrees, a
/// map fitted on one round scored on the next 4.55 -> 4.21 (2026-11-15). Only past 1.15 r0: every missed ray retried
/// also took the round pupils at the lower left, where rays miss for other reasons (the right eye's next round 5.04
/// against 4.52). Only a ray whose own band was lit above the pupil by OUTLINE_BAND_LIT of the step to the rays'
/// usual level, as one straddling the rim is: lashes as dark as the pupil over its top pull its fit up over them, and
/// measured from that fit's rim their band is the skin beyond, whose edge would then read as the rim. The crossing is
/// taken only within OUTLINE_BAND_NEAR of the fit's radius, and such a point counts in the share only on the fitted
/// outline, as a floor point does: lashes or a lid's shadow a little lighter than the pupil, or the plateau left by
/// glints, give an edge off the rim (at the second re-seat run's lower left half the re-measured rays crossed at
/// 0.4-0.9 of the fit's radius, on the glints' side). The ray itself ends at 2 r0 + 6: past about 1.4 r0 its band is
/// cut short, and past about 1.6 r0 + 5 it is empty and the ray is not tried.
const OUTLINE_BAND_RHO: f64 = 1.15;
const OUTLINE_BAND_LIT: f64 = 0.15;
const OUTLINE_BAND_NEAR: f64 = 0.2;
/// The outline's share (its `vis`) counts the rays that found the edge as the pupil's does, but a ray measured
/// against the floor only where its point lies on the fitted outline: within OUTLINE_ON_RIM_SD robust standard
/// deviations of the points' radial distances from it, and at least OUTLINE_ON_RIM_PX px. A floor point the robust fit
/// leaves out is not rim, and counting it would let a cut pupil read as seen whole. (Checking every ray this way left
/// out the rim's own scatter: a whole rim then read below 0.98 in 30-50% of the re-seat frames, against 11-14% for
/// the pupil's own share.)
const OUTLINE_ON_RIM_SD: f64 = 3.0;
const OUTLINE_ON_RIM_PX: f64 = 1.5;
/// With the pupil seen whole, a line found lower than ABOVE_PUPIL_B of its minor semi-axis above its centre is searched
/// for again above the pupil (rows from the band's top to ABOVE_PUPIL_PX px above the pupil), and the line found there
/// replaces it if it is not pushed against that band's edge and its inlier share is at least the first one's: a
/// stronger bright -> dark step lower down took the search there. It was 0.5 b up to 0.8.2-beta.3: on a wide-open eye
/// the first line can sit on the pupil's own blurred top edge, 1.05 to 1.21 b above its centre (two recordings from
/// someone wearing prescription inserts, 2026-10-25: the failing widen frames' lines, the median at 1.13 b), which 0.5
/// b never searched again, and the widened eye read half-shut (EyeLid under 0.5 in 37.1% / 15.8% of the widen frames,
/// left / right; 5.0% / 3.6% at 1.2 b, widen recall 0.592 -> 0.917). On the developer's 26 recordings and 10
/// calibrations 1.2 b changes none of the outputs' measures (half-shut, squint, blinks); higher, the search runs on
/// more and more shallow squints, where a lid that grazes the pupil's top (vis still over UPPER_WHOLE_VIS) has its edge
/// outside the second band, which then takes a crease or the lashes above: at 1.3 b on 61% of the developer's squint
/// frames, and 1.4 b loses 0.47 pt of squint and a blink.
/// A tester with lens inserts (a recording of 2026-10-23, a brightly lit sclera and glints from the inserts, long upper
/// lashes) had the line under the pupil's centre in 76% / 77% of the normal frames and 86% / 96% of the widen frames,
/// and most of the rest just above the centre: live read the widened eye as nearly shut (skin line 0.05 R), and its
/// wear calibration had a line in 368 / 350 of 1512 normal frames. Searched above the pupil, the line is on the lid's
/// edge in the normal frames (0.83 / 0.76, in 1419 / 1501 of them) and on the lid's edge or the iris's top when widened
/// (1.35 / 1.26): a widen step of 0.52 / 0.51.
/// With the widened-lid trial on (`Search::wide_line`) the height is the pupil's own (`Pupil::half_height`, the minor
/// semi-axis for a pupil lying flat, the major one for a pupil fitted standing up), and a line whose inliers cover no
/// more than ABOVE_PUPIL_NARROW of the pupil's long axis (2 a) is searched for again at any height: that is the pupil's
/// blurred top edge over its own columns, not a lid. (The proposer's recordings: a pupil fitted standing up had its top
/// edge 1.27 to 1.33 minor semi-axes above its centre, where the first line then sat and the skin line dropped for a few
/// frames at a time; a wide-open eye had its first line on the pupil's top over 1.06 of the long axis at the median,
/// against about 2 for the iris's top or a raised lid.) With the trial off the rule is the one above.
const ABOVE_PUPIL_PX: f64 = 2.0;
const ABOVE_PUPIL_B: f64 = 1.2;
const ABOVE_PUPIL_NARROW: f64 = 1.25;
/// The calibration's second, higher search band for a widened upper lid (`Extractor::upper_high`): rows from
/// cy - HIGH_BAND.0 r to cy - HIGH_BAND.1 r (the usual band is cy - 2.1 r .. cy + 0.45 r). See live::widen_fit.
pub const HIGH_BAND: (f64, f64) = (3.2, 1.6);
/// The lower lid's margin line (`Extractor::lower_ridge`): its rows (cy + .0 r .. cy + .1 r), columns (cx -/+ r x this)
/// and the row offsets (px) a dark line's pixel is compared with above and below.
const RIDGE_BAND: (f64, f64) = (0.3, 1.9);
const RIDGE_COLS: f64 = 0.8;
const RIDGE_SCALES: [usize; 3] = [3, 5, 7];

/// The widened-lid trial (`Search::wide_line`, settings.json `wide_line`, off by default): with the upper lid raised, the
/// usual band's edge map holds two roughly parallel bright -> dark arcs, the lid's margin (skin above, the dark lash
/// line below: weak) and 0.2 to 0.4 R under it the top of the iris against the sclera the lid has uncovered (strong).
/// The path search takes the strong one, which lies about where a normal lid's margin does, and the widen goes unseen.
/// `Extractor::wide_line` looks for the margin above the usual line in a strip with a flat top (the margin is flatter
/// than the iris's top): from WIDE_LINE_FAR R above the usual line at the pupil's column down to WIDE_LINE_NEAR px above
/// it, its edges measured against the usual line's (`Lid::nrm`). The line found counts with at least WIDE_LINE_FRAC of
/// the columns on its parabola (a path through noise has 0.3 to 0.5), a median edge of WIDE_LINE_REL of the usual
/// band's 99th-percentile edge, and at least WIDE_LINE_GAP R above the usual line. It is only looked for while the
/// usual line lies WIDE_LINE_FIRST R above the pupil's centre (below, the lid is not raised; above, the usual line is
/// the margin already), while that line's contrast (`Lid::contrast`) is at most WIDE_LINE_USUAL_CONTRAST (the iris's top
/// against shaded sclera has little; a lid's margin against lit skin has more, and above it shading or a fold is taken
/// for a margin), and only where the iris's top under the usual line is lit against the skin above the line found
/// (`Extractor::iris_skin` at least WIDE_LINE_IRIS_SKIN). A fainter line (WIDE_LINE_WEAK_REL of the edge, the ratio at
/// least WIDE_LINE_IRIS_SKIN_WEAK) is `Features::wide_weak_y`: it keeps a hold going and starts none (live::WideLine).
/// The constants are the proposer's, from one wearer's recordings; on other faces the contrast gate can keep the strip
/// shut (then the usual line is all there is, as without the trial), and a fold that stays put above a relaxed lid is
/// left to live::WideLine's novelty rule. Not on a partial pupil of the fallback levels (`Diag::fallback_partial`).
const WIDE_LINE_FAR: f64 = 0.55;
const WIDE_LINE_NEAR: f64 = 8.0;
const WIDE_LINE_FRAC: f64 = 0.7;
const WIDE_LINE_REL: f64 = 0.4;
const WIDE_LINE_GAP: f64 = 0.12;
const WIDE_LINE_USUAL_CONTRAST: f64 = 0.09;
pub const WIDE_LINE_FIRST: (f64, f64) = (0.75, 1.06);
const WIDE_LINE_WEAK_REL: f64 = 0.3;
const WIDE_LINE_IRIS_SKIN: f64 = 0.5;
const WIDE_LINE_IRIS_SKIN_WEAK: f64 = 0.6;
/// The rows (px) under the usual line, and above the margin, whose grey levels `Extractor::iris_skin` takes.
const WIDE_LINE_UNDER_ROWS: (f64, f64) = (4.0, 12.0);
const WIDE_LINE_ABOVE_ROWS: (f64, f64) = (5.0, 14.0);

/// What a pupil from the extended search must be like to be taken (the live engine fills it in from what it knows of
/// the open eye; see live::EXT_MAX_PX). A pupil it refuses is not found: the lids and the box are measured where the
/// last pupil was, as on any frame without one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtCheck {
    /// The smallest share of its rays that reach its edge, and the smallest b/a.
    pub min_vis: f64,
    pub min_ba: f64,
    /// Its semi-axis, px, and the darkest its inside may be (`Pupil::inner`).
    pub a: (f64, f64),
    pub inner_max: f64,
    /// Within this many px (third) of this point (the last pupil while its track is fresh), if given.
    pub near: Option<(f64, f64, f64)>,
    /// Valve's openness says the eye is closing: the extended search does not run.
    pub closing: bool,
}

impl ExtCheck {
    /// Any pupil the search finds.
    pub const ANY: ExtCheck = ExtCheck {
        min_vis: 0.0,
        min_ba: 0.0,
        a: (0.0, f64::INFINITY),
        inner_max: f64::INFINITY,
        near: None,
        closing: false,
    };

    pub fn accepts(&self, p: &Pupil) -> bool {
        p.vis >= self.min_vis
            && p.b / p.a >= self.min_ba
            && (self.a.0..=self.a.1).contains(&p.a)
            && p.inner <= self.inner_max
            && self.near.is_none_or(|(x, y, d)| (p.cx - x).hypot(p.cy - y) <= d)
    }
}

/// How the pupil is searched for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Search {
    /// Left edge of the search window, and of the lid and box regions (they never reach left of it).
    pub x_min: f64,
    /// Left edge of the extended search (at most `x_min`): when the search inside `x_min` finds no pupil, the blobs
    /// are looked for once more from here, and only a pupil reaching into the edge zone is taken (EXT_EDGE_PX). The
    /// lids, the iris box and everything else stay at `x_min`. Equal to `x_min`: no extended search.
    pub find_x_min: f64,
    /// What a pupil from the extended search must be like.
    pub ext: ExtCheck,
    /// The prototype's rules (`--compat`): left edge fixed at X_MIN, blobs touching it dropped, only the best blob
    /// refined, no second try without the prior.
    pub legacy: bool,
    /// The dim-side search, for a wear whose pupil sits in the dim part of the picture (`DimSearch`); None: none.
    pub dim: Option<DimSearch>,
    /// Whether the fallback search (FALLBACK_BLOB_LEVELS) may run on this frame (live rules only; the live engine
    /// leaves it out while the eye reads closed and on most frames of a long stretch without a pupil).
    pub fallback: bool,
    /// A partial pupil of the fallback search (`Diag::fallback_partial`) is only taken within this many px (third) of
    /// this point (live: the last pupil that was not one, FALLBACK_PARTIAL_NEAR_PX; a NaN point: none is taken); None:
    /// anywhere.
    pub partial_near: Option<(f64, f64, f64)>,
    /// The widened-lid trial (WIDE_LINE_FAR; live::Tune::wide_line): the margin above the usual upper line, and the
    /// above-pupil search's height and narrow-line rules (ABOVE_PUPIL_NARROW). Off: neither, as before.
    pub wide_line: bool,
}

/// The last search when nothing else found a pupil, for a wear where the part of the picture around the temporal edge
/// is much dimmer than the eye as a whole (`Levels::dim_side`): the blobs are looked for once more from `x0`, with the
/// grey steps (the blob thresholds and the step the pupil's rays need) scaled to how bright that part is; a pupil it
/// finds must have its small-x edge left of `x_min` and pass `check`. Issue 52's pupils from it had that edge at x
/// 156 / 175 (left / right, medians; 99% left of 181 / 194, with x_min 180 / 186). Allowed up to x_min + 20, it also
/// took pupils with that edge at 195..198 on the developer's 2026-10-09 18:16 user calibration, 0.6 x the size the
/// usual passes found for the same pupil on the frames around them.
/// Issue 52 (prescription inserts at a low IPD, 2026-11-07): the eye sat at the small-x edge of the lit picture, the
/// pupil at x 160..215 where the column means are 25..50 against 165..195 over the sclera. The iris on the pupil's
/// temporal side read 18..22 against the pupil's 9..12, under the first blob threshold (the window's dark level + 14):
/// the pupil merged with the shaded iris and the shading into one blob that touched the window's top and bottom, or, cut
/// by the window, none of its rays pointing left found an edge (EDGE_LEFT_SHARE). The pupil was found in 8% / 6% (left /
/// right) of the open steps' frames, the warm-up never finished in 84 s, and a closed eye did not read closed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimSearch {
    /// The left edge of its window (the right edge is the lens edge).
    pub x0: f64,
    /// The levels of the dim part of the picture.
    pub levels: Levels,
    /// What a pupil it finds must be like.
    pub check: ExtCheck,
}

impl Search {
    pub const LEGACY: Search =
        Search {
            x_min: X_MIN,
            find_x_min: X_MIN,
            ext: ExtCheck::ANY,
            legacy: true,
            dim: None,
            fallback: false,
            partial_near: None,
            wide_line: false,
        };

    /// The live rules with this left edge.
    pub fn live(x_min: f64) -> Search {
        Search::live_ext(x_min, x_min, ExtCheck::ANY)
    }

    /// The live rules with this left edge and the extended search from `find_x_min` (within [X_MIN_LO, x_min]).
    pub fn live_ext(x_min: f64, find_x_min: f64, ext: ExtCheck) -> Search {
        let x_min = x_min.clamp(X_MIN_LO, X_MIN);
        let find_x_min = if find_x_min.is_finite() { find_x_min.clamp(X_MIN_LO, x_min) } else { x_min };
        Search { x_min, find_x_min, ext, legacy: false, dim: None, fallback: true, partial_near: None, wide_line: false }
    }
}

/// Why blobs were dropped, as bits of `Diag::rejected`.
pub const REJ_LEFT: u8 = 1;
pub const REJ_TOP: u8 = 2;
pub const REJ_BOTTOM: u8 = 4;
pub const REJ_BIG: u8 = 8;
pub const REJ_SHAPE: u8 = 16;

/// What the pupil search saw in one frame (for the calibration report).
#[derive(Clone, Copy, Debug)]
pub struct Diag {
    /// The search window's dark level (0.5th percentile) and median, in the opened, blurred image.
    pub lo: f64,
    pub p50: f64,
    /// The left edge used.
    pub x_min: f64,
    /// Blobs that passed the size and shape tests (the most of the two searches when it searched again).
    pub candidates: u8,
    /// REJ_* bits for blobs of at least 120 px that were dropped.
    pub rejected: u8,
    /// No candidate near the prior refined, and the search ran again without it.
    pub retried: bool,
    /// The pupil came from a blob that touches the window's left edge.
    pub left_edge: bool,
    /// The engine dropped the pupil: found while the iris box was as bright as lid skin and unlike the open pupil.
    pub gated: bool,
    /// The engine forgot its search prior on this frame (too many frames without a pupil).
    pub prior_reset: bool,
    /// A blob cut by the window's left edge refined into an ellipse but was refused for its missing left edge
    /// (shading, or a pupil the window cuts).
    pub left_refused: bool,
    /// The search inside `x_min` found nothing and the extended one ran (`Search::find_x_min`) ...
    pub ext_tried: bool,
    /// ... and the pupil came from it ...
    pub extended: bool,
    /// ... or it found one `Search::ext` refused (not like the open pupil, or off its track).
    pub ext_refused: bool,
    /// The pupil came from the dim-side search (`Search::dim`) ...
    pub dim: bool,
    /// ... or it found one its check refused.
    pub dim_refused: bool,
    /// The fallback search (FALLBACK_BLOB_LEVELS) ran on this frame ...
    pub fallback_tried: bool,
    /// ... and the pupil came from it: no pass found one, or the usual levels found only a partial one
    /// (PARTIAL_PUPIL_VIS), or a sparse one and the fallback's best was better (SPARSE_PUPIL_VIS) ...
    pub fallback: bool,
    /// ... where no pass found one, and it is not whole (under WHOLE_PUPIL_VIS of its rays reached its edge).
    pub fallback_partial: bool,
}

impl Default for Diag {
    fn default() -> Self {
        Self {
            lo: f64::NAN,
            p50: f64::NAN,
            x_min: f64::NAN,
            candidates: 0,
            rejected: 0,
            retried: false,
            left_edge: false,
            gated: false,
            prior_reset: false,
            left_refused: false,
            ext_tried: false,
            extended: false,
            ext_refused: false,
            dim: false,
            dim_refused: false,
            fallback_tried: false,
            fallback: false,
            fallback_partial: false,
        }
    }
}

/// A pupil that the fallback levels' check refused for a `vis` under its `min_vis` but that reached `floor` and passed
/// the rest: the best of these (the larger `vis`, the first of equals) with its blob's `left` flag and the fallback
/// level it came from (`level`, the one being searched), for when no level has a pupil that the check accepts
/// (SPARSE_PUPIL_VIS).
struct Spare {
    floor: f64,
    level: f64,
    best: Option<(Pupil, bool, f64)>,
}

/// A dark blob that may be the pupil: score, centre, radius estimate, touches the window's left edge.
#[derive(Clone, Copy, Debug)]
struct Cand {
    score: f64,
    c: (f64, f64),
    r: f64,
    left: bool,
}

/// A found pupil: ellipse centre, semi-axes (a >= b), the fitted ellipse, the dark level, visible ray share.
#[derive(Clone, Copy, Debug)]
pub struct Pupil {
    pub cx: f64,
    pub cy: f64,
    pub a: f64,
    pub b: f64,
    pub ell: Ellipse,
    pub inner: f64,
    pub vis: f64,
    /// The share of the rays within UPPER_RAYS_DEG of straight up that found the edge (NaN under UPPER_RAYS_MIN of them).
    pub top_vis: f64,
    /// The outline for the eye-camera gaze (OUTLINE_FLOOR): the ellipse and the share of rays that found its edge;
    /// None when it could not be fitted.
    pub outline: Option<(Ellipse, f64)>,
}

/// How far from `c` along the direction `th` (radians, y down) the ellipse's rim is (px; NaN when `c` is not inside).
impl Pupil {
    /// How far the ellipse reaches above (and below) its centre: `b` for a pupil lying flat, `a` for one standing up.
    fn half_height(&self) -> f64 {
        let t = self.ell.angle_deg.to_radians();
        0.5 * (self.ell.a * t.sin()).hypot(self.ell.b * t.cos())
    }
}

fn ray_to_ellipse(c: (f64, f64), th: f64, e: &Ellipse) -> f64 {
    let (ha, hb, phi) = (e.a / 2.0, e.b / 2.0, e.angle_deg.to_radians());
    let (px, py) = (c.0 - e.cx, c.1 - e.cy);
    let (dx, dy) = (th.cos(), th.sin());
    let rot = |x: f64, y: f64| (x * phi.cos() + y * phi.sin(), -x * phi.sin() + y * phi.cos());
    let ((px, py), (dx, dy)) = (rot(px, py), rot(dx, dy));
    let al = (dx / ha).powi(2) + (dy / hb).powi(2);
    let be = 2.0 * (px * dx / (ha * ha) + py * dy / (hb * hb));
    let ga = (px / ha).powi(2) + (py / hb).powi(2) - 1.0;
    let disc = be * be - 4.0 * al * ga;
    if ga >= 0.0 || disc < 0.0 {
        return f64::NAN;
    }
    (-be + disc.sqrt()) / (2.0 * al)
}

/// One lid line: quadratic over the iris columns, its height at the pupil column, inlier share, edge strength, and
/// the share of its inliers on the search band's first or last rows (LID_EDGE_SHARE), and on its last rows only.
#[derive(Clone, Copy, Debug)]
struct Lid {
    coef: Quad,
    /// The first and last of the columns it was fitted over.
    cols: (f64, f64),
    y_at: f64,
    frac: f64,
    grad: f64,
    edge: f64,
    edge_far: f64,
    /// The edge strength its edges were measured against (the band's 99th percentile, or the usual line's for a line
    /// searched in a `Strip` above it).
    nrm: f64,
    /// Its edge's contrast: `grad` over twice the mean grey level on its inliers (blurred as the edges are), which is
    /// 0.8 of the Michelson contrast (a - b) / (a + b) of a step between two grey levels, whatever the exposure. NaN
    /// with the widened-lid trial off (`Search::wide_line`), which nothing else reads it for.
    contrast: f64,
}

impl Lid {
    /// Pushed against its band's edge: no line (LID_EDGE_SHARE).
    fn on_edge(&self) -> bool {
        self.edge >= LID_EDGE_SHARE
    }

    /// Pushed against its band's far (last) rows: no lower line.
    fn on_far_edge(&self) -> bool {
        self.edge_far >= LID_EDGE_SHARE
    }

    /// Its shape, for the eye preview.
    fn curve(&self) -> LidCurve {
        LidCurve { coef: self.coef, x0: self.cols.0, x1: self.cols.1 }
    }
}

/// What `Extractor::lids` finds: the upper and lower lid lines, the margin's offset, and the widened lid's margin with
/// its firm flag.
type LidLines = (Option<Lid>, Option<Lid>, Option<f64>, Option<(Lid, bool)>);

/// Where `Extractor::lid_line_in` looks for a line above another one (`wide_line`): rows `top` and below, down to
/// `near` px above `curve`, the edges taken against `nrm`.
struct Strip {
    curve: Quad,
    top: f64,
    near: f64,
    nrm: f64,
}

/// A lid line's shape over the columns it was fitted on (px), only for the panel's eye preview (preview.rs): nothing
/// measured is taken from it.
#[derive(Clone, Copy, Debug)]
pub struct LidCurve {
    pub coef: Quad,
    pub x0: f64,
    pub x1: f64,
}

/// The per-frame features (NaN = not measured), named as in the prototype's CSV.
#[derive(Clone, Copy, Debug)]
pub struct Features {
    pub ok_pupil: bool,
    pub pupil_cx: f64,
    pub pupil_cy: f64,
    pub pupil_a: f64,
    pub pupil_b: f64,
    /// The direction of the pupil ellipse's long axis (`pupil_a`), degrees from +x towards +y (the upright picture: x
    /// right, y down). Only recorded (the glint log, glintlog.rs); nothing is worked out from it.
    pub pupil_angle_deg: f64,
    pub pupil_vis: f64,
    /// The pupil's outline for the eye-camera gaze (`Pupil::outline`, OUTLINE_FLOOR): semi-axes (a >= b), the long
    /// axis (degrees as `pupil_angle_deg`) and the share of rays that found its edge; NaN without one.
    pub outline_a: f64,
    pub outline_b: f64,
    pub outline_angle_deg: f64,
    pub outline_vis: f64,
    pub iris_r: f64,
    pub iris_n: u32,
    /// The same rays' largest group (IRIS_GROUP_SHARE): the limbus radius (px) and its inliers, for the panel's IPD
    /// measurement (live::measured_limbus_r); NaN, 0 without one.
    pub limbus_r: f64,
    pub limbus_n: u32,
    /// The two rules for the limbus's rays (LIMBUS_RISE_FLOOR) gave the same group: a frame the running limbus radius
    /// may learn from (`Extractor::limbus_ref`).
    pub limbus_clear: bool,
    pub upper_skin_y: f64,
    pub upper_y: f64,
    pub lower_y: f64,
    pub upper_frac: f64,
    /// The widened-lid trial (`Search::wide_line`): the margin of a raised upper lid above `upper_skin_y`
    /// (WIDE_LINE_FAR), its height at the pupil's column (px); NaN on a frame without one and with the trial off.
    /// live::WideLine takes it for the skin line.
    pub wide_skin_y: f64,
    /// A fainter line than `wide_skin_y`'s where that one is not found (WIDE_LINE_WEAK_REL), the same way: live::WideLine
    /// takes it only while it holds a margin already.
    pub wide_weak_y: f64,
    pub lower_frac: f64,
    pub box_mean: f64,
    /// The pupil was seen, and the upper lid line found was pushed against its band's edge (LID_EDGE_SHARE) or lay below
    /// the centre of a pupil seen whole (UPPER_WHOLE_VIS, UPPER_RAYS_DEG): left out, the upper lid has no line on this
    /// frame.
    pub upper_edge: bool,
    /// The lower lid line found was pushed against its band's far edge: left out, no lower line on this frame (live also
    /// sets it when it replaces a line found far below the last one, live::LOWER_DROP_MAX).
    pub lower_edge: bool,
    /// The shapes of the upper lid's skin line and the lower lid's line, set with `upper_skin_y` / `lower_y` (for the
    /// eye preview only).
    pub upper_curve: Option<LidCurve>,
    pub lower_curve: Option<LidCurve>,
    /// How the search went (not part of the prototype's features).
    pub diag: Diag,
}

impl Default for Features {
    fn default() -> Self {
        let n = f64::NAN;
        Self {
            diag: Diag::default(),
            ok_pupil: false,
            pupil_cx: n,
            pupil_cy: n,
            pupil_a: n,
            pupil_b: n,
            pupil_angle_deg: n,
            pupil_vis: n,
            outline_a: n,
            outline_b: n,
            outline_angle_deg: n,
            outline_vis: n,
            iris_r: n,
            iris_n: 0,
            limbus_r: f64::NAN,
            limbus_n: 0,
            limbus_clear: false,
            upper_skin_y: n,
            upper_y: n,
            lower_y: n,
            upper_frac: n,
            wide_skin_y: n,
            wide_weak_y: n,
            lower_frac: n,
            box_mean: n,
            upper_edge: false,
            lower_edge: false,
            upper_curve: None,
            lower_curve: None,
        }
    }
}

impl Features {
    /// Whether this frame's pupil may be used for the gaze (the live file's glint and shape parts, the eye-camera
    /// gaze): found, and not a partial one of the fallback levels (`Diag::fallback_partial`; a squint or a half-open
    /// eye whose pupil the lids cut: its fit's centre and size move with the lids from frame to frame).
    pub fn gaze_pupil(&self) -> bool {
        self.ok_pupil && !self.diag.fallback_partial
    }
}

/// The darkest column mean (the lens's black vignette and band) of the pictures the fixed grey levels and steps of this
/// file were set on, and their span up to the brightest column mean over x 200..330 (sclera and skin around the iris):
/// the developer's recordings, 3.9..4.4 and 148..179 over a wear's first 20 s, median 166.
const LEVELS_DARK: f64 = 4.0;
const LEVELS_SPAN_TYPICAL: f64 = 166.0;
/// A span of LEVELS_SPAN_FULL or more is full contrast: the levels stay as built (the live profile from its first frame
/// on gave 139.7..176 in 25 of the 26 recordings; the 26th starts with 5 s of darker frames). At LEVELS_SPAN_DIM or
/// less the picture has that much less contrast than the typical one; in between the factor goes over to 1.
const LEVELS_SPAN_FULL: f64 = 136.0;
const LEVELS_SPAN_DIM: f64 = 116.0;
/// A darkest column mean above this is a lifted black (haze, a lens insert's own glare): the levels move up with it.
const LEVELS_DARK_LIFT: f64 = 12.0;
/// The smallest contrast factor (a picture with almost nothing in it does not drive the steps to zero).
const LEVELS_K_MIN: f64 = 0.2;
/// The dim-side search (`DimSearch`) runs for a wear whose column means from the extended search's furthest edge to
/// DIM_SIDE_PX right of `x_min` give under DIM_SIDE_SHARE of the picture's contrast factor (`Levels::dim_side`): issue
/// 52's recording 0.27 / 0.20 (left / right, the picture's factor 1). The developer's recordings give 0.26..0.28 too
/// (the temporal shading ends at about the same column; there the pupil sits further in, where the picture is lit), so
/// the search runs for them as well, but only on frames where nothing else found a pupil, and only takes a pupil that
/// reaches left of `x_min` (`DimSearch`). A picture lit evenly up to its temporal edge has no dim side.
pub const DIM_SIDE_PX: f64 = 20.0;
const DIM_SIDE_SHARE: f64 = 0.6;

/// How the camera sees this wear against the pictures the fixed levels were set on, from the same column means as
/// `occluder_x`: the darkest column and the brightest around the iris. A dimmer picture (a prescription lens insert
/// that blocks some of the IR, a camera that sees less light) scales every grey step with it, and one with a lifted
/// black (haze) moves every grey level up as well; at full brightness and contrast nothing moves. In replays of the
/// 26 recordings made darker, the steps that did not move with the picture were what failed: first the pupil's
/// threshold steps above the window's dark level (14 / 22 / 32), then the step the pupil's rays need (14). At 0.7 x
/// the brightness the pupil was found on 79% of the open frames instead of 89% and the squint read 0.70 instead of
/// 0.88; at 0.5 x 55% and 0.43. With every level moved by the factor the picture was made darker by, the replays
/// came back to full brightness's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// Contrast factor (1 = as built).
    pub k: f64,
    /// The darkest column mean, where the grey levels start from when they move.
    pub dark: f64,
    /// The levels move (the factor is below 1, or the black is lifted).
    pub moved: bool,
}

impl Levels {
    pub const AS_BUILT: Levels = Levels { k: 1.0, dark: LEVELS_DARK, moved: false };

    /// From column means over rows 60..340 (`column_means`, one frame's or a mean).
    pub fn from_profile(col_mean: &[f64]) -> Levels {
        Self::from_profile_without(col_mean, &[])
    }

    /// The levels for a wear's column means as the live engine, the lens edge and the search window use them: with a
    /// glare band that ends the picture (`glare_end`), its columns are left out of the bright end.
    pub fn for_profile(col_mean: &[f64]) -> Levels {
        if glare_end(col_mean).is_some() {
            Self::from_profile_without(col_mean, &glare_columns(col_mean))
        } else {
            Self::from_profile(col_mean)
        }
    }

    /// `from_profile` with the bright end taken outside the columns `skip` marks (a glare band beyond the iris is no
    /// measure of how bright the eye is; `glare_columns`).
    pub fn from_profile_without(col_mean: &[f64], skip: &[bool]) -> Levels {
        let dark = col_mean.iter().copied().fold(f64::INFINITY, f64::min);
        let eye = (200..330).filter(|&x| !skip.get(x).copied().unwrap_or(false)).map(|x| col_mean[x]);
        let eye = eye.fold(f64::NEG_INFINITY, f64::max);
        let all = || col_mean[200..330].iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let bright = if eye.is_finite() { eye } else { all() };
        let span = bright - dark;
        let k = if span >= LEVELS_SPAN_FULL {
            1.0
        } else {
            let dim = span / LEVELS_SPAN_TYPICAL;
            let t = ((span - LEVELS_SPAN_DIM) / (LEVELS_SPAN_FULL - LEVELS_SPAN_DIM)).max(0.0);
            (dim + t * (1.0 - dim)).clamp(LEVELS_K_MIN, 1.0)
        };
        if k < 1.0 || dark > LEVELS_DARK_LIFT { Levels { k, dark, moved: true } } else { Levels::AS_BUILT }
    }

    /// The levels of the part of the picture from column `x0` to `x1` (`col_mean` as for `from_profile`): the darkest
    /// column mean of the whole picture, and the brightest in that part as its bright end. Some only where that part's
    /// contrast factor is under DIM_SIDE_SHARE of this one's (`DimSearch`).
    pub fn dim_side(&self, col_mean: &[f64], x0: f64, x1: f64) -> Option<Levels> {
        let n = col_mean.len();
        let (x0, x1) = ((x0.max(0.0) as usize).min(n), (x1.max(0.0) as usize).min(n));
        if x1 <= x0 {
            return None;
        }
        let dark = col_mean.iter().copied().fold(f64::INFINITY, f64::min);
        let bright = col_mean[x0..x1].iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let k = ((bright - dark) / LEVELS_SPAN_TYPICAL).clamp(LEVELS_K_MIN, 1.0);
        (k < DIM_SIDE_SHARE * self.k).then_some(Levels { k, dark, moved: true })
    }

    /// A grey level set on the developer's pictures, in this picture.
    pub fn level(&self, v: f64) -> f64 {
        if self.moved { self.dark + self.k * (v - LEVELS_DARK) } else { v }
    }

    /// A grey step (a difference of levels) set on the developer's pictures, in this picture.
    pub fn step(&self, d: f64) -> f64 {
        if self.moved { self.k * d } else { d }
    }

    /// A grey level of this picture as it would be at full brightness and contrast (the inverse of `level`; ratios of
    /// levels, such as the iris box against the open eye's, are taken on these).
    pub fn unlevel(&self, v: f64) -> f64 {
        if self.moved { (v - self.dark) / self.k + LEVELS_DARK } else { v }
    }
}

impl Default for Levels {
    fn default() -> Self {
        Levels::AS_BUILT
    }
}

/// A column mean at or above GLARE_LEVEL is a saturated glare band (IR reflected off a prescription lens insert's rim
/// covers one side of the picture; the developer's recordings have no column mean above 180), and the GLARE_WIDEN
/// columns next to it are its soft edge.
const GLARE_LEVEL: f64 = 240.0;
const GLARE_WIDEN: usize = 8;

/// The columns a glare band covers (`GLARE_LEVEL`), widened by GLARE_WIDEN; all false without one.
pub fn glare_columns(col_mean: &[f64]) -> Vec<bool> {
    let n = col_mean.len();
    let mut g = vec![false; n];
    for x in (0..n).filter(|&x| col_mean[x] >= GLARE_LEVEL) {
        g[x.saturating_sub(GLARE_WIDEN)..(x + GLARE_WIDEN + 1).min(n)].fill(true);
    }
    g
}

/// The lens-edge column: where the black band on the nasal (large-x) side starts (feat2.occluder_x), from column
/// means over rows 60..340 of a frame or of a mean image. The band is darker than 25 at full brightness (`Levels`).
/// A glare band on the nasal side hides the lens's black band, and the edge is then found past the glare
/// (`glare_edge` is where the picture really ends).
pub fn occluder_x(col_mean: &[f64]) -> f64 {
    let lv = Levels::for_profile(col_mean).level(25.0);
    let first = col_mean[280..].iter().position(|&m| m < lv).unwrap_or(120);
    (280 + first) as f64 - 3.0
}

/// Where a glare band on the nasal side starts, as a lens edge (its first column from x 200 on, widened, less 3), or
/// None without one.
pub fn glare_edge(col_mean: &[f64]) -> Option<f64> {
    glare_columns(col_mean)[200..].iter().position(|&g| g).map(|g| (200 + g) as f64 - 3.0)
}

/// A glare band ends the picture only when its edge is at or past this column: beyond where the iris's nasal edge
/// usually is (open pupils at x 200..258 in the developer's recordings, iris radius about 57 px). A band further in
/// lies over the iris, and the pupil search needs the room up to the lens edge.
pub const GLARE_MIN_X: f64 = 280.0;

/// The glare band's edge where it ends the picture (`glare_edge` at GLARE_MIN_X or further out), else None.
pub fn glare_end(col_mean: &[f64]) -> Option<f64> {
    glare_edge(col_mean).filter(|&g| g >= GLARE_MIN_X)
}

/// Column mean that counts as out of the dark temporal shading (`search_x_min`), at full brightness (`Levels`).
const SHADE_END_LEVEL: f64 = 40.0;
/// How far into the shading the live search may start, px.
const SHADE_MARGIN: f64 = 10.0;

/// The live search's left edge for this wear, from the same column means as `occluder_x`: where the dark shading
/// on the temporal side ends, minus `SHADE_MARGIN`, within [X_MIN_LO, X_MIN]. The end is that of the bright region the
/// iris is in: from X_MIN + SHADE_MARGIN (it and the next 3 columns at `SHADE_END_LEVEL` or brighter, else the
/// shading reaches past it and the edge stays at X_MIN) leftwards to the last column at that level, x = 60 at the
/// most. Something bright further out (lit skin beyond the shading) with shading between it and the iris does not
/// pull the window over the shading. The shading follows the face: when the eyes sit further toward small x in the
/// image, so does it, and the window follows. The prototype's X_MIN is the upper bound (the developer's recordings
/// all give it).
pub fn search_x_min(col_mean: &[f64]) -> f64 {
    search_x_min_from(col_mean).0
}

/// Where `search_x_min`'s value came from (the drift log's `x_min_src`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XMinFrom {
    /// The shading reaches X_MIN + SHADE_MARGIN: the prototype's X_MIN.
    Fixed,
    /// The end of the shading, minus SHADE_MARGIN.
    Shade,
    /// The end of the shading was further out than X_MIN_LO allows: X_MIN_LO.
    Floor,
}

impl XMinFrom {
    pub fn name(self) -> &'static str {
        match self {
            XMinFrom::Fixed => "fixed",
            XMinFrom::Shade => "shade",
            XMinFrom::Floor => "floor",
        }
    }
}

/// `search_x_min` and where its value came from.
pub fn search_x_min_from(col_mean: &[f64]) -> (f64, XMinFrom) {
    let lv = Levels::for_profile(col_mean).level(SHADE_END_LEVEL);
    // A glare band on the temporal side is not the bright region the iris is in.
    let glare = glare_columns(col_mean);
    let bright = |x: usize| col_mean[x] >= lv && !glare[x];
    let top = (X_MIN + SHADE_MARGIN) as usize;
    if !(top..top + 4).all(bright) {
        return (X_MIN, XMinFrom::Fixed);
    }
    let mut end = top;
    while end > 60 && bright(end - 1) {
        end -= 1;
    }
    let x = end as f64 - SHADE_MARGIN;
    if x < X_MIN_LO { (X_MIN_LO, XMinFrom::Floor) } else { (x.min(X_MIN), XMinFrom::Shade) }
}

/// Column means over rows 60..340 of one 400x400 image.
pub fn column_means(img: &[u8]) -> Vec<f64> {
    let mut m = vec![0.0; W];
    for y in 60..340 {
        for (x, v) in m.iter_mut().enumerate() {
            *v += img[y * W + x] as f64;
        }
    }
    m.iter_mut().for_each(|v| *v /= 280.0);
    m
}

/// Python's int() on a float: truncation toward zero.
fn pint(v: f64) -> isize {
    v.trunc() as isize
}

/// FALLBACK_BLOB_LEVELS with `last` (the level that gave the last frame's pupil) first, the others in their order; as
/// they are for a `last` that is none of them (NaN).
fn fallback_levels(last: f64) -> [f64; FALLBACK_BLOB_LEVELS.len()] {
    let mut levels = FALLBACK_BLOB_LEVELS;
    if let Some(i) = levels.iter().position(|&l| l == last) {
        levels[..=i].rotate_right(1);
    }
    levels
}

/// Reusable buffers and kernels; one per eye (or per thread).
pub struct Extractor {
    op: Vec<u8>,
    opf: Vec<u8>,
    smf: Vec<u8>,
    gy: Vec<i16>,
    morph: MorphBufs,
    gauss: GaussBufs,
    k1: Vec<u32>,
    k15: Vec<u32>,
    cc: CcBufs,
    comps: Vec<Component>,
    mask: Vec<bool>,
    cands: Vec<Cand>,
    /// The search rules (default: the prototype's).
    pub search: Search,
    /// First column of `opf` computed for the current frame (left of it: zeros, or an earlier frame's pixels).
    opf_x0: usize,
    /// First column of `op` (the 9x9 opening) that is the full frame's opening for the current frame.
    op_x0: usize,
    /// The iris radius the current frame's lids were searched with (`upper_high` uses the same).
    lid_r: f64,
    /// The grey steps' scale for this wear (live sets it from the column means; as built by default).
    pub levels: Levels,
    /// The iris radius takes the first rise out of the iris toward large x, not the strongest (IRIS_FIRST_SHARE; live
    /// sets it for a wear whose radius is implausible for its pupil).
    pub iris_first: bool,
    /// The engine's running limbus radius (px; live::EyeEngine's, from the frames with `Features::limbus_clear`): where
    /// the limbus's two rules differ, the group nearer it is the limbus (LIMBUS_RISE_FLOOR); None: the first rule's.
    pub limbus_ref: Option<f64>,
    /// The level of FALLBACK_BLOB_LEVELS that gave the last frame's pupil, tried first on the next frame (NaN: that
    /// pupil was not the fallback's, or there was none).
    fb_level: f64,
}

impl Default for Extractor {
    fn default() -> Self {
        Self {
            cands: Vec::new(),
            search: Search::LEGACY,
            opf_x0: OPF_X0,
            op_x0: W,
            lid_r: f64::NAN,
            iris_first: false,
            limbus_ref: None,
            fb_level: f64::NAN,
            levels: Levels::AS_BUILT,
            op: Vec::new(),
            opf: Vec::new(),
            smf: Vec::new(),
            gy: vec![0; W * H],
            morph: MorphBufs::default(),
            gauss: GaussBufs::default(),
            k1: vision::gauss_kernel_fixed(1.0),
            k15: vision::gauss_kernel_fixed(1.5),
            cc: CcBufs::default(),
            comps: Vec::new(),
            mask: Vec::new(),
        }
    }
}

impl Extractor {
    /// The last frame's 9x9 opening (bright details such as glints removed), and the first column from which it is the
    /// whole frame's (left of it: an earlier frame's, or nothing).
    pub fn opening(&self) -> (&[u8], usize) {
        (&self.op, self.op_x0)
    }

    /// feat2.extract. `img`: upright 400x400. `prev`: last pupil centre (search prior). `r_ref`: iris radius for the
    /// search windows (else this frame's own). `prev_p`: last good pupil, used to still measure lids and the box when
    /// no pupil is found (closed, or lashes over it). Returns the features and the pupil if found.
    pub fn extract(
        &mut self,
        img: &[u8],
        xmax: f64,
        prev: Option<(f64, f64)>,
        r_ref: Option<f64>,
        prev_p: Option<&Pupil>,
    ) -> (Features, Option<Pupil>) {
        let mut f = Features::default();
        let search = self.search;
        let ext = !search.legacy && search.find_x_min < search.x_min;
        // The first pass's rays stop at the columns it always had (`refine_pupil`), also when the opening is worked
        // out further left for the extended search: the columns from x_min - OPEN_BEFORE + 8 on are the same either
        // way, so the search inside x_min, the lids and the box come out as without the extended search.
        let dim = search.dim.filter(|_| !search.legacy);
        let (open_x0, opf_x0, first_opf_x0) = if search.legacy {
            (OPEN_X0, OPF_X0, OPF_X0)
        } else {
            let x0 = (search.x_min as usize).saturating_sub(OPEN_BEFORE);
            let x0_ext = (search.find_x_min as usize).saturating_sub(OPEN_BEFORE);
            (x0_ext, x0_ext + 8, x0 + 8)
        };
        // The dim-side search's window may start left of the extended one's: the opening reaches it too (the columns
        // the other passes use come out the same).
        let dim_open_x0 = dim.map_or(open_x0, |d| open_x0.min((d.x0.max(0.0) as usize).saturating_sub(OPEN_BEFORE)));
        vision::open9_cols(img, W, H, dim_open_x0, W, &mut self.morph, &mut self.op);
        self.op_x0 = (dim_open_x0 + 8).min(W);
        let gauss_x0 = opf_x0.min(dim_open_x0 + 8);
        vision::gauss_u8(&self.op, W, H, &self.k1, Rect { x0: gauss_x0, y0: 0, x1: W, y1: H }, &mut self.gauss, &mut self.opf);
        self.opf_x0 = first_opf_x0;
        f.diag.x_min = search.x_min;
        let p = if search.legacy {
            self.find_pupil_blob(search.x_min, xmax, prev, &mut f.diag);
            let blob = self.cands.first().copied();
            blob.and_then(|b| self.refine_pupil(b.c, b.r, xmax)).map(|x| x.0)
        } else {
            self.find_pupil_blob(search.x_min, xmax, prev, &mut f.diag);
            let mut p = self.refine_candidates(xmax, None, None, &mut f.diag);
            // The fallback level that gave the last frame's pupil is tried first (`Extractor::fb_level`), and the
            // fallback's window is the usual levels' (their dark level is its)
            let last_level = std::mem::replace(&mut self.fb_level, f64::NAN);
            let lo = f.diag.lo;
            if search.fallback
                && p.is_some_and(|u| u.vis < PARTIAL_PUPIL_VIS || (!last_level.is_nan() && u.vis < STICKY_PUPIL_VIS))
            {
                // Only a partial pupil at the usual levels, or one under STICKY_PUPIL_VIS after a frame whose pupil
                // came from the fallback: the fallback's whole one replaces it (WHOLE_PUPIL_VIS), and a sparse one
                // (SPARSE_PUPIL_VIS) also the best of its own that reached SPARSE_PUPIL_VIS. The later passes never run
                // on such a frame, so nothing they would have found is lost. A pupil taken here is not a partial one,
                // the spare in place of a sparse pupil too: that one fed the gaze and the open eye's levels before, and
                // so does what replaces it (intended).
                f.diag.fallback_tried = true;
                if let Some((q, left, level)) = self.fallback_pass(&search, xmax, prev, lo, last_level, p) {
                    p = Some(q);
                    (f.diag.fallback, f.diag.left_edge) = (true, left);
                    self.fb_level = level;
                }
            }
            if p.is_none()
                && let Some(pv) = prev
            {
                // The prior may be on something that is not the pupil: once more without it, for a pupil somewhere
                // else (near the prior this would only find the same blob at another threshold: lids half over the
                // pupil, as in a squint, which the prototype does not count as a pupil either).
                f.diag.retried = true;
                self.find_pupil_blob(search.x_min, xmax, None, &mut f.diag);
                p = self.refine_candidates(xmax, Some(pv), None, &mut f.diag);
            }
            if p.is_none() && ext && !search.ext.closing {
                // Nothing inside x_min: once more from the extended edge, for a pupil the window's edge cuts (its
                // blob merged with the shading at the edge, or too little of it inside). What this pass saw stays
                // out of the diagnosis (the calibration report describes the search inside x_min).
                self.opf_x0 = opf_x0;
                f.diag.ext_tried = true;
                // Only as far right as such a pupil reaches (its small-x edge left of x_min + EXT_EDGE_PX, its
                // semi-axis at most the check's): the blobs further in were the first pass's to take or leave.
                let x_hi = (search.x_min + EXT_EDGE_PX + 2.0 * search.ext.a.1.min(EXT_MAX_A) + 4.0).min(xmax);
                let mut d = Diag::default();
                self.find_pupil_blob(search.find_x_min, x_hi, prev, &mut d);
                p = self.refine_candidates(xmax, None, Some((search.x_min + EXT_EDGE_PX, search.ext)), &mut d);
                f.diag.extended = p.is_some();
                f.diag.ext_refused = d.ext_refused;
            }
            if p.is_none()
                && !search.ext.closing
                && let Some(d) = dim
            {
                // Nothing anywhere: once more on the dim side, with the grey steps of that part of the picture (what
                // this pass saw stays out of the diagnosis too).
                // Only a pupil whose small-x edge is left of x_min is taken, and the blobs are looked for only as far
                // right as such a pupil reaches: further in, the usual passes' levels are the ones that hold.
                self.opf_x0 = dim_open_x0 + 8;
                let levels = std::mem::replace(&mut self.levels, d.levels);
                let edge = search.x_min;
                let x_hi = (edge + 2.0 * d.check.a.1.min(EXT_MAX_A) + 4.0).min(xmax);
                let mut dd = Diag::default();
                self.find_pupil_blob(d.x0, x_hi, prev, &mut dd);
                p = self.refine_candidates(xmax, None, Some((edge, d.check)), &mut dd);
                self.levels = levels;
                f.diag.dim = p.is_some();
                f.diag.dim_refused = dd.ext_refused;
            }
            if p.is_none() && search.fallback {
                // Nothing anywhere, the extended and dim-side passes included: the fallback last, on the first pass's
                // columns. A pupil of its own that is not whole is a partial one (`Diag::fallback_partial`), taken
                // only near the last pupil that was not one (Search::partial_near). Last, so that every pupil the
                // other passes find comes out as without the fallback (the dim side's with its own box level and no
                // iris radius learnt from it), and a partial pupil never stands in for one of theirs. It runs also while
                // Valve's openness says the eye is closing (ExtCheck::closing, which keeps the extended and dim-side
                // passes out): that is where a half-open eye or a squint reads, and an eye stuck at 0 on Valve's values
                // (issue 43) too, while the lids still show part of the pupil; on a closed eye its size and darkness
                // checks and the near rule keep lash lines out (no pupil in any cued close step of the replays of two wearers: the
                // developer's and a second tester's with prescription inserts).
                f.diag.fallback_tried = true;
                let cols = std::mem::replace(&mut self.opf_x0, first_opf_x0);
                if let Some((q, left, level)) = self.fallback_pass(&search, xmax, prev, lo, last_level, None) {
                    let partial = q.vis < WHOLE_PUPIL_VIS;
                    let near = search.partial_near.is_none_or(|(x, y, d)| (q.cx - x).hypot(q.cy - y) <= d);
                    if !partial || near {
                        p = Some(q);
                        (f.diag.fallback, f.diag.fallback_partial, f.diag.left_edge) = (true, partial, left);
                        self.fb_level = level;
                    }
                }
                self.opf_x0 = cols;
            }
            p
        };
        f.ok_pupil = p.is_some();
        let r_ref = r_ref.filter(|&r| r != 0.0);
        let Some(p) = p else {
            let Some(q) = prev_p else { return (f, None) };
            let rn = r_ref.unwrap_or(2.0 * q.a);
            f.box_mean = self.box_mean(q.cx, q.cy, rn, xmax);
            let (upper, lower, margin, _) = self.lids(q, rn, xmax, false, false);
            if let Some(u) = upper {
                f.upper_skin_y = u.y_at;
                f.upper_y = u.y_at + margin.unwrap_or(MARGIN_OFF);
                f.upper_frac = u.frac;
                f.upper_curve = Some(u.curve());
            }
            f.lower_edge = lower.is_some_and(|l| l.on_far_edge());
            if let Some(l) = lower.filter(|l| !l.on_far_edge()) {
                f.lower_y = l.y_at;
                f.lower_frac = l.frac;
                f.lower_curve = Some(l.curve());
            }
            return (f, None);
        };
        f.pupil_cx = p.cx;
        f.pupil_cy = p.cy;
        f.pupil_a = p.a;
        f.pupil_b = p.b;
        // (the fitted ellipse's `a` is its long axis along angle_deg; turned a quarter when it is the shorter one)
        f.pupil_angle_deg = if p.ell.a >= p.ell.b { p.ell.angle_deg } else { p.ell.angle_deg + 90.0 };
        f.pupil_vis = p.vis;
        if let Some((o, share)) = p.outline {
            f.outline_a = o.a.max(o.b) / 2.0;
            f.outline_b = o.a.min(o.b) / 2.0;
            f.outline_angle_deg = if o.a >= o.b { o.angle_deg } else { o.angle_deg + 90.0 };
            f.outline_vis = share;
        }
        let ((r, n), (lr, ln), clear) = self.iris_fit(&p, xmax);
        f.iris_r = r;
        f.iris_n = n;
        f.limbus_r = lr;
        f.limbus_n = ln;
        f.limbus_clear = clear;
        let rn = r_ref.unwrap_or(if r.is_finite() { r } else { 2.0 * p.a });
        let whole = p.vis >= UPPER_WHOLE_VIS || (!f.diag.fallback_partial && p.top_vis >= UPPER_WHOLE_VIS);
        // (the widened-lid margin not on a partial pupil of the fallback levels: the lids measured around part of a
        // pupil read high already)
        let wide_ok = self.search.wide_line && !f.diag.fallback_partial;
        let (upper, lower, margin, wide) = self.lids(&p, rn, xmax, whole, wide_ok);
        let no_line = |u: &Lid| u.on_edge() || (whole && u.y_at > p.cy);
        f.upper_edge = upper.is_some_and(|u| no_line(&u));
        if let Some(u) = upper.filter(|u| !no_line(u)) {
            f.upper_skin_y = u.y_at;
            f.upper_y = u.y_at + margin.unwrap_or(MARGIN_OFF);
            f.upper_frac = u.frac;
            f.upper_curve = Some(u.curve());
            if let Some((w, firm)) = wide {
                if firm {
                    f.wide_skin_y = w.y_at;
                } else {
                    f.wide_weak_y = w.y_at;
                }
            }
        }
        f.lower_edge = lower.is_some_and(|l| l.on_far_edge());
        if let Some(l) = lower.filter(|l| !l.on_far_edge()) {
            f.lower_y = l.y_at;
            f.lower_frac = l.frac;
            f.lower_curve = Some(l.curve());
        }
        f.box_mean = self.box_mean(p.cx, p.cy, rn, xmax);
        (f, Some(p))
    }

    /// The fallback search (FALLBACK_BLOB_LEVELS, FALLBACK_RAY_STEP) over the usual window (dark level `lo`), the
    /// level `last_level` first: the first level's pupil that passes the extended search's check without its
    /// roundness and its share of rays (the guard against a lash shadow on a closing eye is its size and darkness),
    /// with its share at least WHOLE_PUPIL_VIS when `usual` (the usual levels' pupil) is given, or, when that one is
    /// sparse and no level has a whole one, the best of theirs that reached SPARSE_PUPIL_VIS (`Spare`). The pupil, its
    /// blob's `left` flag and its level. What this pass saw stays out of the diagnosis, as the extended search's does.
    fn fallback_pass(
        &mut self,
        search: &Search,
        xmax: f64,
        prev: Option<(f64, f64)>,
        lo: f64,
        last_level: f64,
        usual: Option<Pupil>,
    ) -> Option<(Pupil, bool, f64)> {
        let (min_vis, floor) = match usual {
            None => (0.0, 0.0),
            Some(u) if u.vis < SPARSE_PUPIL_VIS => (WHOLE_PUPIL_VIS, SPARSE_PUPIL_VIS),
            Some(_) => (WHOLE_PUPIL_VIS, WHOLE_PUPIL_VIS),
        };
        let check = ExtCheck { min_vis, min_ba: 0.0, ..search.ext };
        let mut spare = Spare { floor, level: f64::NAN, best: None };
        let mut d = Diag::default();
        for level in fallback_levels(last_level) {
            self.find_pupil_blob_at(search.x_min, xmax, prev, &mut d, &[level], Some(lo));
            // No edge zone (an infinite one): a pupil anywhere in the window
            let zone = Some((f64::INFINITY, check));
            spare.level = level;
            if let Some(q) = self.refine_candidates_with(xmax, None, zone, FALLBACK_RAY_STEP, &mut d, Some(&mut spare)) {
                return Some((q, d.left_edge, level));
            }
        }
        spare.best
    }

    /// Dark compact blobs in the opened, blurred image from column `xs` to `xmax`, best first, into `self.cands`. The
    /// prototype's rules keep only the best one and drop blobs that touch the window's left edge; the live ones keep up
    /// to MAX_CANDIDATES and keep blobs cut by the left edge (`refine_candidates` decides).
    fn find_pupil_blob(&mut self, xs: f64, xmax: f64, prev: Option<(f64, f64)>, diag: &mut Diag) {
        self.find_pupil_blob_at(xs, xmax, prev, diag, &BLOB_LEVELS, None);
    }

    /// `find_pupil_blob` with the blob thresholds at these grey steps above the window's dark level instead, and that
    /// dark level given (`lo`, a search over the same window had it) or worked out.
    fn find_pupil_blob_at(
        &mut self,
        xs: f64,
        xmax: f64,
        prev: Option<(f64, f64)>,
        diag: &mut Diag,
        levels: &[f64],
        lo: Option<f64>,
    ) {
        let legacy = self.search.legacy;
        let (x0, y0, x1, y1) = (xs as usize, SEARCH_Y0, (pint(xmax).clamp(xs as isize + 1, W as isize)) as usize, SEARCH_Y1);
        let (sw, sh) = (x1 - x0, y1 - y0);
        let opf = &self.opf;
        let at = |x: usize, y: usize| opf[(y0 + y) * W + x0 + x];
        let lo = match lo.filter(|v| v.is_finite()) {
            Some(lo) => lo,
            None => {
                let mut hist = [0u32; 256];
                let window = |xa: usize, ya: usize, xb: usize, yb: usize, hist: &mut [u32; 256]| {
                    for y in ya..yb {
                        for x in xa..xb {
                            hist[at(x, y) as usize] += 1;
                        }
                    }
                };
                match prev {
                    Some((px, py)) => {
                        let wx0 = pint(px - 70.0 - x0 as f64).max(0) as usize;
                        let wy0 = pint(py - 70.0 - y0 as f64).max(0) as usize;
                        let (wx1, wy1) = ((wx0 + 140).min(sw), (wy0 + 140).min(sh));
                        if wx0 < wx1 && wy0 < wy1 {
                            window(wx0, wy0, wx1, wy1, &mut hist);
                        } else {
                            window(0, 0, sw, sh, &mut hist);
                        }
                    }
                    None => window(0, 0, sw, sh, &mut hist),
                }
                diag.p50 = vision::percentile_hist(&hist, 50.0);
                vision::percentile_hist(&hist, 0.5)
            }
        };
        diag.lo = lo;
        self.cands.clear();
        let mut best: Option<Cand> = None;
        for &dth in levels {
            let th = lo + self.levels.step(dth);
            self.mask.clear();
            self.mask.extend((0..sh).flat_map(|y| (0..sw).map(move |x| (y, x))).map(|(y, x)| (at(x, y) as f64) < th));
            vision::components(&self.mask, sw, sh, &mut self.cc, &mut self.comps);
            for c in &self.comps {
                let (w, h, a) = (c.w as f64, c.h as f64, c.area as f64);
                if c.area < 120 {
                    continue;
                }
                let rej = if c.area > 5500 { REJ_BIG } else { 0 }
                    | if c.x == 0 && legacy { REJ_LEFT } else { 0 }
                    | if c.y == 0 { REJ_TOP } else { 0 }
                    | if c.y + c.h >= sh { REJ_BOTTOM } else { 0 };
                let fill = a / (w * h);
                let rej = rej | if w > 2.6 * h || h > 2.6 * w || fill < 0.5 { REJ_SHAPE } else { 0 };
                if rej != 0 {
                    diag.rejected |= rej;
                    continue;
                }
                let left = c.x == 0;
                let (centre, r) = if left {
                    // Cut by the window: the height is still the pupil's diameter, and its centre is that radius
                    // left of the blob's right end.
                    let r = 0.5 * h;
                    ((x0 as f64 + c.x as f64 + w - r, y0 as f64 + c.y as f64 + r), r.max((a / std::f64::consts::PI).sqrt()))
                } else {
                    ((c.cx + x0 as f64, c.cy + y0 as f64), (a / std::f64::consts::PI).sqrt())
                };
                let d = prev.map_or(0.0, |(px, py)| (centre.0 - px).hypot(centre.1 - py));
                let sc = a * fill / (1.0 + (d - 20.0).max(0.0).powi(2) / 400.0);
                let cand = Cand { score: sc, c: centre, r, left };
                if best.is_none_or(|b| sc > b.score) {
                    best = Some(cand);
                }
                if !legacy {
                    self.cands.push(cand);
                }
            }
            if best.is_some_and(|b| b.r > 9.0) {
                break;
            }
        }
        if legacy {
            self.cands.extend(best);
        } else {
            // Best first; the same blob at a higher threshold level only once.
            self.cands.sort_by(|a, b| b.score.total_cmp(&a.score));
            let mut kept: Vec<Cand> = Vec::with_capacity(MAX_CANDIDATES);
            for c in &self.cands {
                if kept.len() < MAX_CANDIDATES && kept.iter().all(|k| (k.c.0 - c.c.0).hypot(k.c.1 - c.c.1) > 6.0) {
                    kept.push(*c);
                }
            }
            self.cands = kept;
        }
        diag.candidates = diag.candidates.max(self.cands.len() as u8);
    }

    /// Refine the candidates in order; the first that gives a pupil wins. A blob cut by the window's left edge also
    /// needs the pupil's edge on the rays pointing left (outside the window), and no pupil may be centred past the
    /// lens edge (an arc of dark lens band fitted as an ellipse). Blobs within RETRY_MIN_JUMP of `away_from` are
    /// skipped. With `edge_zone` (the extended search), only a pupil whose small-x edge is left of its x counts, and
    /// only if its check accepts it.
    fn refine_candidates(
        &mut self,
        xmax: f64,
        away_from: Option<(f64, f64)>,
        edge_zone: Option<(f64, ExtCheck)>,
        diag: &mut Diag,
    ) -> Option<Pupil> {
        self.refine_candidates_with(xmax, away_from, edge_zone, RAY_STEP, diag, None)
    }

    /// `refine_candidates` with the rays' step (`refine_pupil_at`), and `spare` collecting what the check refused for
    /// its `vis` alone (`Spare`).
    fn refine_candidates_with(
        &mut self,
        xmax: f64,
        away_from: Option<(f64, f64)>,
        edge_zone: Option<(f64, ExtCheck)>,
        ray_step: f64,
        diag: &mut Diag,
        mut spare: Option<&mut Spare>,
    ) -> Option<Pupil> {
        for i in 0..self.cands.len() {
            let c = self.cands[i];
            if away_from.is_some_and(|(x, y)| (c.c.0 - x).hypot(c.c.1 - y) < RETRY_MIN_JUMP) {
                continue;
            }
            let Some((p, left_share)) = self.refine_pupil_at(c.c, c.r, xmax, ray_step) else { continue };
            let left_ok = !c.left || left_share >= EDGE_LEFT_SHARE;
            if !left_ok {
                diag.left_refused = true;
                continue;
            }
            let before_lens = p.cx < xmax;
            if !before_lens {
                continue;
            }
            match edge_zone {
                Some((z, _)) if p.cx - p.a >= z => continue,
                Some((_, check)) if !check.accepts(&p) => {
                    diag.ext_refused = true;
                    if let Some(s) = spare.as_deref_mut()
                        && (ExtCheck { min_vis: s.floor, ..check }).accepts(&p)
                        && s.best.is_none_or(|(b, _, _)| p.vis > b.vis)
                    {
                        s.best = Some((p, c.left, s.level));
                    }
                    continue;
                }
                _ => {}
            }
            diag.left_edge = c.left;
            return Some(p);
        }
        None
    }

    /// Rays from the blob centre; the sub-pixel crossing of the middle level between the pupil and the iris on
    /// each, rejecting rays that end past the lens edge or stay dark outside (lashes, lid, vignette); ellipse fit.
    /// Also returns the share of the rays pointing left (more than 60 degrees from vertical) that found the edge.
    /// Rays that reach left of the columns computed for this frame (a tall blob cut by the window's left edge) are
    /// skipped and not counted among the left ones: those columns hold nothing of this frame.
    fn refine_pupil(&self, c: (f64, f64), r0: f64, xmax: f64) -> Option<(Pupil, f64)> {
        self.refine_pupil_at(c, r0, xmax, RAY_STEP)
    }

    /// `refine_pupil` with a ray's edge needing its outer band `ray_step` grey steps over the inside (RAY_STEP for the
    /// usual passes, FALLBACK_RAY_STEP for the fallback's, whose outline is then its own fit: FALLBACK_RAY_STEP). With
    /// the live rules a fit whose semi-axis is over RAY_REACH r0 is refused.
    fn refine_pupil_at(&self, c: (f64, f64), r0: f64, xmax: f64, ray_step: f64) -> Option<(Pupil, f64)> {
        let (cx, cy) = c;
        let (start, stop) = (0.4 * r0, 2.0 * r0 + 6.0);
        let nr = ((stop - start) / 0.5).ceil().max(0.0) as usize;
        let rs: Vec<f64> = (0..nr).map(|i| start + i as f64 * 0.5).collect();
        if rs.len() < 4 {
            return None;
        }
        let mut prof = vec![0f32; NRAY * nr];
        let mut last_x = [0f64; NRAY];
        for k in 0..NRAY {
            let th = k as f64 * (std::f64::consts::TAU / NRAY as f64);
            let (co, si) = (th.cos(), th.sin());
            for (j, &r) in rs.iter().enumerate() {
                let (x, y) = (cx + co * r, cy + si * r);
                prof[k * nr + j] = vision::sample(&self.opf, W, H, x as f32, y as f32);
            }
            last_x[k] = cx + co * rs[nr - 1];
        }
        let mut inner_v: Vec<f64> = Vec::new();
        for k in 0..NRAY {
            for (j, &r) in rs.iter().enumerate() {
                if r < 0.6 * r0 {
                    inner_v.push(prof[k * nr + j] as f64);
                }
            }
        }
        let inner = vision::median(&mut inner_v);
        let mut ov = Vec::with_capacity(nr);
        let x_lo = self.opf_x0 as f64;
        // Each ray's outer band level (pupil to iris), and the rays' usual one (for the outline)
        let mut outers = [f64::NAN; NRAY];
        for k in 0..NRAY {
            if last_x[k] < x_lo {
                continue;
            }
            ov.clear();
            ov.extend(rs.iter().zip(&prof[k * nr..(k + 1) * nr]).filter(|(r, _)| **r > 1.25 * r0 && **r < 1.7 * r0).map(|(_, &v)| v as f64));
            outers[k] = vision::median(&mut ov);
        }
        let mut levels: Vec<f64> = outers.iter().copied().filter(|v| v.is_finite()).collect();
        let usual = if levels.is_empty() { f64::NAN } else { vision::median(&mut levels) };
        let floor = usual - OUTLINE_FLOOR * (usual - inner);
        // The crossing of the middle level between the pupil and `outer` on ray k, at most `r_max` from the centre
        let crossing = |k: usize, outer: f64, r_max: f64| -> Option<(f64, f64)> {
            if outer - inner < self.levels.step(ray_step) || outer.is_nan() || last_x[k] >= xmax {
                return None;
            }
            let row = &prof[k * nr..(k + 1) * nr];
            let th = inner + 0.5 * (outer - inner);
            let j = row.iter().position(|&v| v as f64 > th)?;
            if j == 0 {
                return None;
            }
            let (p0, p1) = (row[j - 1] as f64, row[j] as f64);
            let fr = (th - p0) / (p1 - p0).max(1e-3);
            let r = rs[j - 1] + fr * (rs[j] - rs[j - 1]);
            if r < 0.5 * r0 || r > r_max {
                return None;
            }
            let ang = k as f64 * (std::f64::consts::TAU / NRAY as f64);
            Some((cx + ang.cos() * r, cy + ang.sin() * r))
        };
        // The crossing on ray k past its last dip back below the middle level to `outer` within `r_max` (OUTLINE_FLOOR)
        // (the dip looked for within RAY_REACH r0, as for the pupil's own rays, also on a floored ray, whose crossing
        // may lie out to the end of the ray; the first crossing kept wherever no later one is found)
        let past_dip = |k: usize, outer: f64, r_max: f64| -> Option<(f64, f64)> {
            let first = crossing(k, outer, r_max)?;
            let row = &prof[k * nr..(k + 1) * nr];
            let th = inner + 0.5 * (outer - inner);
            let reach = rs.iter().position(|&r| r > RAY_REACH * r0).unwrap_or(nr);
            let Some(dip) = (0..reach).rev().find(|&j| row[j] as f64 <= th) else { return Some(first) };
            // (only past a patch lighter than the pupil but darker than the iris: not past the iris to a shadow)
            let top = inner + OUTLINE_DIP_TOP * (usual - inner);
            let start = row.iter().position(|&v| v as f64 > th)?;
            if dip < start || row[start..dip].iter().any(|&v| v as f64 >= top) {
                return Some(first);
            }
            let Some(j) = (dip + 1..nr).find(|&j| row[j] as f64 > th) else { return Some(first) };
            let (p0, p1) = (row[j - 1] as f64, row[j] as f64);
            let fr = (th - p0) / (p1 - p0).max(1e-3);
            let r = rs[j - 1] + fr * (rs[j] - rs[j - 1]);
            if r < 0.5 * r0 || r > r_max {
                return Some(first);
            }
            let ang = k as f64 * (std::f64::consts::TAU / NRAY as f64);
            Some((cx + ang.cos() * r, cy + ang.sin() * r))
        };
        let mut pts: Vec<(f64, f64)> = Vec::with_capacity(NRAY);
        let mut outline_pts: Vec<(f64, f64)> = Vec::with_capacity(NRAY);
        let mut floor_pts: Vec<(f64, f64)> = Vec::new();
        let mut raised = false;
        let mut missed: Vec<usize> = Vec::new();
        let (mut left_n, mut left_ok) = (0usize, 0usize);
        let (mut top_n, mut top_ok) = (0usize, 0usize);
        // (y grows downward: a ray within UPPER_RAYS_DEG of straight up has its sine below this)
        let top_sin = -UPPER_RAYS_DEG.to_radians().cos();
        for k in 0..NRAY {
            if last_x[k] < x_lo {
                continue;
            }
            let ang = k as f64 * (std::f64::consts::TAU / NRAY as f64);
            let left = ang.cos() < -0.5;
            let top = ang.sin() < top_sin;
            left_n += left as usize;
            top_n += top as usize;
            let point = crossing(k, outers[k], RAY_REACH * r0);
            if let Some(p) = point {
                left_ok += left as usize;
                top_ok += top as usize;
                pts.push(p);
            }
            // (only a ray that found an edge against its own band: one whose band is as dark as the pupil, lashes or
            // a lid over the rim, has no rim to find further out)
            let low = point.is_some() && floor.is_finite() && outers[k] < floor;
            let outline_point =
                if low { past_dip(k, floor, stop) } else { point.and_then(|_| past_dip(k, outers[k], RAY_REACH * r0)) };
            raised |= outline_point != point;
            if point.is_none() {
                missed.push(k);
            }
            if let Some(p) = outline_point {
                outline_pts.push(p);
                if low {
                    floor_pts.push(p);
                }
            }
        }
        if pts.len() < 10 {
            return None;
        }
        // (at the fallback's step the outline is the pupil's own fit: FALLBACK_RAY_STEP)
        if ray_step != RAY_STEP {
            raised = false;
            missed.clear();
        }
        let vis = pts.len() as f64 / NRAY as f64;
        let e = fit_ellipse_robust(pts)?;
        let (a, b) = (e.a.max(e.b) / 2.0, e.a.min(e.b) / 2.0);
        if !(5.0 < b && a < 60.0 && b / a > 0.35) || (!self.search.legacy && a > RAY_REACH * r0) {
            return None;
        }
        // A ray that found no edge where the pupil's fit reaches well past the blob's radius: its band measured out
        // from the fit's rim instead, its crossing taken only near that rim, and counted only where it lies on the
        // outline (OUTLINE_BAND_RHO)
        let mut band_pts: Vec<(f64, f64)> = Vec::new();
        for &k in &missed {
            let th = k as f64 * (std::f64::consts::TAU / NRAY as f64);
            let rho = ray_to_ellipse(c, th, &e);
            if !rho.is_finite() || rho < OUTLINE_BAND_RHO * r0 || !(outers[k] - inner >= OUTLINE_BAND_LIT * (usual - inner)) {
                continue;
            }
            let mut band: Vec<f64> = rs
                .iter()
                .zip(&prof[k * nr..(k + 1) * nr])
                .filter(|(r, _)| **r > 1.25 * rho && **r < 1.7 * rho)
                .map(|(_, &v)| v as f64)
                .collect();
            if band.len() < 3 {
                continue;
            }
            let outer = vision::median(&mut band);
            if let Some(p) = crossing(k, outer, (1.9 * rho).min(stop)) {
                if ((p.0 - cx).hypot(p.1 - cy) - rho).abs() <= OUTLINE_BAND_NEAR * rho {
                    outline_pts.push(p);
                    band_pts.push(p);
                    raised = true;
                }
            }
        }
        // (with no ray changed by the floor or a dip the outline is the pupil's own fit)
        let outline = if !raised {
            Some((e, vis))
        } else if outline_pts.len() < 10 {
            None
        } else {
            let plain = outline_pts.len() - floor_pts.len() - band_pts.len();
            let mut dist: Vec<f64> = Vec::new();
            fit_ellipse_robust(outline_pts.clone())
                .filter(|o| {
                    let (a, b) = (o.a.max(o.b) / 2.0, o.a.min(o.b) / 2.0);
                    5.0 < b && a < 60.0 && b / a > 0.35
                })
                .map(|o| {
                    dist.extend(outline_pts.iter().map(|&(x, y)| o.resid(x, y).abs()));
                    let within = (OUTLINE_ON_RIM_SD * 1.4826 * vision::median(&mut dist)).max(OUTLINE_ON_RIM_PX);
                    let on_rim = floor_pts.iter().chain(&band_pts).filter(|&&(x, y)| o.resid(x, y).abs() <= within).count();
                    (o, (plain + on_rim) as f64 / NRAY as f64)
                })
        };
        // (NaN, never whole, with too few of them measured: UPPER_RAYS_MIN)
        let top_vis = if top_n < UPPER_RAYS_MIN { f64::NAN } else { top_ok as f64 / top_n as f64 };
        let pupil = Pupil { cx: e.cx, cy: e.cy, a, b, ell: e, inner, vis, top_vis, outline };
        Some((pupil, left_ok as f64 / left_n as f64))
    }

    /// Iris radius from limbus crossings on rays to the left and right (top and bottom excluded), mapped into the
    /// pupil ellipse's frame; crossings on the right (large x: the nasal side of both upright images, dark iris ->
    /// bright sclera) are preferred (feat2 calls them "nasal", its comments "temporal"). (R, inliers) as the median of
    /// them all, then (R, inliers) of the limbus's rays' largest group (limbus_group, LIMBUS_RISE_FLOOR), and whether
    /// both of the limbus's rules, with at least 4 rays to go by, gave that group (`Features::limbus_clear`).
    fn iris_fit(&self, p: &Pupil, xmax: f64) -> ((f64, u32), (f64, u32), bool) {
        let (cx, cy) = (p.cx, p.cy);
        let t = p.ell.angle_deg.to_radians();
        let ratio = p.ell.b.min(p.ell.a) / p.ell.a.max(p.ell.b);
        // Our ellipse's `a` is the major axis along `angle_deg`.
        let ua = (t.cos(), t.sin());
        let ub = (-ua.1, ua.0);
        let start = p.a * 1.25 + 3.0;
        let nr = ((95.0 - start) / 0.75).ceil().max(0.0) as usize;
        let rs: Vec<f64> = (0..nr).map(|i| start + i as f64 * 0.75).collect();
        let mut res: Vec<(f64, bool)> = Vec::new();
        // The limbus's rays toward large x by its two rules: (radius, degrees from the horizontal)
        let mut lim: Vec<(f64, i32)> = Vec::new();
        let mut lim_weak: Vec<(f64, i32)> = Vec::new();
        let mut prof: Vec<f64> = Vec::with_capacity(nr);
        let mut rok: Vec<f64> = Vec::with_capacity(nr);
        let degs = (0..17).map(|i| -40 + 5 * i).chain((0..17).map(|i| 140 + 5 * i));
        for deg in degs {
            let th = (deg as f64).to_radians();
            let d = (th.cos(), th.sin());
            prof.clear();
            rok.clear();
            for &r in &rs {
                let (x, y) = (cx + d.0 * r, cy + d.1 * r);
                if x < xmax - 3.0 && x > 2.0 {
                    prof.push(vision::sample(&self.opf, W, H, x as f32, y as f32) as f64);
                    rok.push(r);
                }
            }
            let n = prof.len();
            if n < 12 {
                continue;
            }
            // np.convolve(prof, ones(3)/3, 'same'): zero outside.
            let sm: Vec<f64> = (0..n)
                .map(|i| {
                    let a = if i > 0 { prof[i - 1] } else { 0.0 };
                    let c = if i + 1 < n { prof[i + 1] } else { 0.0 };
                    (a + prof[i] + c) / 3.0
                })
                .collect();
            let large_x = d.0 > 0.0;
            let gg: Vec<f64> = (0..n - 3)
                .map(|i| {
                    let g = sm[i + 3] - sm[i];
                    if large_x || g > 0.0 { g } else { -0.8 * g }
                })
                .collect();
            let mut k = 2;
            for i in 2..gg.len() - 2 {
                if gg[i] > gg[k] {
                    k = i;
                }
            }
            let th = self.levels.step(if large_x { 12.0 } else { 9.0 });
            if gg[k] < th {
                continue;
            }
            let strongest = k;
            let first_rise = |from: usize| {
                (from..strongest).find(|&i| {
                    gg[i] >= th
                        && gg[i] >= IRIS_FIRST_SHARE * gg[strongest]
                        && gg[i] >= gg[i - 1]
                        && gg[i] >= gg[i + 1]
                        && gg[i + 1..strongest].iter().any(|&g| g < IRIS_VALLEY * gg[i])
                })
            };
            // The limbus's weaker rise (LIMBUS_RISE_FLOOR)
            let weak_rise = |i: usize| {
                gg[i] >= LIMBUS_RISE_FLOOR * th
                    && gg[i] >= LIMBUS_RISE_SHARE * gg[strongest]
                    && gg[i] >= gg[i - 1]
                    && gg[i] >= gg[i + 1]
                    && gg[i + 1..strongest].iter().any(|&g| g < IRIS_VALLEY * gg[i])
            };
            // (in the pupil ellipse's frame)
            let radius = |k: usize| {
                let r = rok[k + 1] + 0.375;
                let v = (d.0 * r, d.1 * r);
                let (ra, rb) = (v.0 * ua.0 + v.1 * ua.1, v.0 * ub.0 + v.1 * ub.1);
                ra.hypot(rb / ratio)
            };
            // The limbus (limbus_r) takes the first rise toward large x always (IRIS_GROUP_SHARE), and by the second rule
            // the first weaker one before it (LIMBUS_RISE_FLOOR)
            if large_x {
                let first = first_rise(2).unwrap_or(strongest);
                lim.push((radius(first), deg));
                lim_weak.push((radius((2..first).find(|&i| weak_rise(i)).unwrap_or(first)), deg));
            }
            // Toward large x the limbus is the first rise out of the iris: an earlier rise of its own (the gradient
            // falls back below IRIS_VALLEY of it before the strongest) at least IRIS_FIRST_SHARE as strong is the
            // limbus, and the strongest one an edge beyond the sclera (IRIS_FIRST_SHARE).
            if self.iris_first
                && large_x
                && let Some(i) = first_rise(3)
            {
                k = i;
            }
            res.push((radius(k), large_x));
        }
        if res.len() < 4 {
            return ((f64::NAN, 0), (f64::NAN, 0), false);
        }
        let large_x_n = res.iter().filter(|r| r.1).count();
        let mut rho: Vec<f64> = res.iter().filter(|r| large_x_n < 4 || r.1).map(|r| r.0).collect();
        // (with fewer than 4 rays toward large x, the limbus from them all as before; a group of the rays toward large x
        // needs some near the horizontal, LIMBUS_MIDDLE_RAYS)
        let group = |l: &[(f64, i32)]| {
            if l.len() < 4 {
                return limbus_group(&rho);
            }
            let (r, n) = limbus_group(&l.iter().map(|x| x.0).collect::<Vec<f64>>());
            if limbus_in_the_middle(l, r) { (r, n) } else { (f64::NAN, 0) }
        };
        let (first, weak) = (group(&lim), group(&lim_weak));
        // The two rules agree, or the weaker rise's group is nearer the running limbus radius (LIMBUS_RISE_FLOOR). With
        // fewer than 4 rays toward large x neither rule was used (both groups are the same one, of all the rays'
        // edges, a lid's or a reflection's as well as the limbus's): nothing to learn the running radius from. On ten
        // recordings (two wearers) that was 0-14% of the frames with a pupil and up to 3.7% of an eye's frames learnt
        // from, their radii mostly larger (medians 0.96-1.18 x the running one, single ones up to 3.2 x)
        let clear = lim.len() >= 4
            && first.0.is_finite()
            && weak.0.is_finite()
            && (weak.0 - first.0).abs() < IRIS_GROUP_SHARE * first.0;
        let limbus = match self.limbus_ref.filter(|r| r.is_finite()) {
            Some(r) if !clear && weak.0.is_finite() && !((first.0 - r).abs() <= (weak.0 - r).abs()) => weak,
            _ => first,
        };
        let med = vision::median(&mut rho.clone());
        rho.retain(|&r| (r - med).abs() < 6.0);
        let n = rho.len() as u32;
        let r = if n >= 3 { vision::median(&mut rho) } else { f64::NAN };
        ((r, n), limbus, clear)
    }

    /// Vertical gradient of the opened image blurred with sigma 1.5, gy[y] = smf[y+2] - smf[y-2] (0 in the two rows
    /// at each image edge), computed inside `rect` only.
    fn grad_image(&mut self, rect: Rect) {
        let sm = Rect { x0: rect.x0, y0: rect.y0.saturating_sub(2), x1: rect.x1, y1: (rect.y1 + 2).min(H) };
        vision::gauss_u8(&self.op, W, H, &self.k15, sm, &mut self.gauss, &mut self.smf);
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                self.gy[y * W + x] =
                    if (2..H - 2).contains(&y) { self.smf[(y + 2) * W + x] as i16 - self.smf[(y - 2) * W + x] as i16 } else { 0 };
            }
        }
    }

    /// Upper lid skin line (bright skin -> dark going down), its margin offset, the lower lid (dark -> bright), and the
    /// widened lid's margin above the skin line (`wide_line`, with its firm flag), over the iris columns with the pupil
    /// masked (feat2.lids, base variant). `whole`: the pupil `p` is this frame's and seen whole (ABOVE_PUPIL_PX);
    /// `wide`: look for the margin (`Search::wide_line`, the pupil whole and not a partial one of the fallback levels).
    fn lids(
        &mut self,
        p: &Pupil,
        r: f64,
        xmax: f64,
        whole: bool,
        wide: bool,
    ) -> LidLines {
        self.lid_r = r;
        let cy = p.cy;
        let (xa, xb) = self.lid_cols(p, r, xmax);
        if xb < xa + 20 {
            return (None, None, None, None);
        }
        // Everything below reads gy over these columns, from the top of the upper search band to the bottom of the
        // lower one (the margin search stays within those rows: it starts at the skin line, inside the upper band,
        // and looks at most 17 rows further).
        let top = pint((cy - 2.1 * r).max(4.0)).clamp(0, H as isize) as usize;
        let bottom = (pint((cy + 1.9 * r).min(396.0)).max(pint((cy + 0.45 * r).min(396.0)) + 17)).clamp(0, H as isize) as usize;
        if bottom > top {
            self.grad_image(Rect { x0: xa, y0: top, x1: xb, y1: bottom });
        }
        let gy_ok = (top, bottom);
        let mut out = [None, None];
        for (which, slot) in out.iter_mut().enumerate() {
            let (ya, yb) = if which == 0 {
                (pint((cy - 2.1 * r).max(4.0)), pint((cy + 0.45 * r).min(396.0)))
            } else {
                (pint(cy + 0.25 * r), pint((cy + 1.9 * r).min(396.0)))
            };
            *slot = self.lid_line(p, (xa, xb), (ya, yb), gy_ok, which == 0);
        }
        let [mut upper, lower] = out;
        // (with the widened-lid trial the pupil's height and the narrow line, ABOVE_PUPIL_NARROW)
        let trial = self.search.wide_line;
        let h = if trial { p.half_height() } else { p.b };
        let narrow = |u: &Lid| trial && u.frac * (u.cols.1 - u.cols.0 + 1.0) <= ABOVE_PUPIL_NARROW * 2.0 * p.a;
        if whole && let Some(low) = upper.filter(|u| !u.on_edge() && (u.y_at > cy - ABOVE_PUPIL_B * h || narrow(u))) {
            let band = (pint((cy - 2.1 * r).max(4.0)), pint(cy - h - ABOVE_PUPIL_PX));
            if let Some(u) = self.lid_line(p, (xa, xb), band, gy_ok, true).filter(|u| !u.on_edge() && u.frac >= low.frac) {
                upper = Some(u);
            }
        }
        let margin = upper.and_then(|u| self.margin(p, &u, xa, xb, gy_ok));
        let wide = upper.filter(|_| whole && wide).and_then(|u| self.wide_line(p, r, &u, (xa, xb), gy_ok));
        (upper, lower, margin, wide)
    }

    /// The iris columns the lids are searched over.
    fn lid_cols(&self, p: &Pupil, r: f64, xmax: f64) -> (usize, usize) {
        let xa = pint((p.cx - 1.1 * r).max(self.search.x_min)).max(0) as usize;
        let xb = pint((xmax - 3.0).min(p.cx + 1.45 * r)).clamp(0, W as isize) as usize;
        (xa, xb)
    }

    /// One lid line in rows `ya..yb` over columns `xa..xb` (gy computed over rows `gy_ok`): the upper lid's (bright ->
    /// dark going down) or the lower lid's (dark -> bright).
    fn lid_line(&self, p: &Pupil, cols: (usize, usize), rows: (isize, isize), gy_ok: (usize, usize), upper: bool) -> Option<Lid> {
        self.lid_line_in(p, cols, rows, gy_ok, upper, None)
    }

    /// `lid_line` with the edge map cut to a `strip` above another line, and its edges taken against that line's (None:
    /// the whole band, against its own 99th percentile).
    fn lid_line_in(
        &self,
        p: &Pupil,
        (xa, xb): (usize, usize),
        (ya, yb): (isize, isize),
        gy_ok: (usize, usize),
        upper: bool,
        strip: Option<&Strip>,
    ) -> Option<Lid> {
        let (ya, yb) = (ya.clamp(0, H as isize) as usize, yb.clamp(0, H as isize) as usize);
        if yb < ya + 6 {
            return None;
        }
        let ny = yb - ya;
        if ya < gy_ok.0 || yb > gy_ok.1 {
            return None;
        }
        let xs: Vec<f64> = (xa..xb).map(|x| x as f64).collect();
        let nx = xb - xa;
        let inside = p.ell.inside_test(8.0);
        let mut e = vec![0u8; ny * nx];
        let mut hist = [0u32; 256];
        for y in ya..yb {
            for x in xa..xb {
                let g = self.gy[y * W + x] as i32;
                let v = if upper { -g } else { g }.clamp(0, 255) as u8;
                let v = if inside(x as f64, y as f64) { 0 } else { v };
                let v = match strip {
                    Some(s) if (y as f64) < s.top || (y as f64) > s.curve.at(x as f64) - s.near => 0,
                    _ => v,
                };
                e[(y - ya) * nx + (x - xa)] = v;
                hist[v as usize] += 1;
            }
        }
        let nrm = strip.map_or_else(|| vision::percentile_hist(&hist, 99.0) + 1e-3, |s| s.nrm);
        let path = dp_path(&e, ny, nx, nrm);
        let ys: Vec<f64> = path.iter().map(|&y| (y + ya) as f64).collect();
        let strength: Vec<f64> = path.iter().enumerate().map(|(j, &y)| e[y * nx + j] as f64).collect();
        let good: Vec<bool> = strength.iter().map(|&s| s > 0.2 * nrm).collect();
        let (coef, w) = robust_parabola(&xs, &ys, good)?;
        let mut sw: Vec<f64> = strength.iter().zip(&w).filter(|(_, k)| **k).map(|(s, _)| *s).collect();
        let n_in = w.iter().filter(|&&k| k).count();
        let frac = n_in as f64 / w.len() as f64;
        let grad = if sw.is_empty() { 0.0 } else { vision::median(&mut sw) };
        let at_edge = path.iter().zip(&w).filter(|(y, k)| **k && (**y <= LID_EDGE_ROWS || **y + 1 + LID_EDGE_ROWS >= ny)).count();
        let edge = at_edge as f64 / n_in.max(1) as f64;
        let at_far = path.iter().zip(&w).filter(|(y, k)| **k && **y + 1 + LID_EDGE_ROWS >= ny).count();
        let edge_far = at_far as f64 / n_in.max(1) as f64;
        // The mean grey level on the inliers' path points, from the blur the edges come from (only for the widened-lid
        // trial, which is all that reads it)
        let contrast = if self.search.wide_line {
            let lum = path
                .iter()
                .zip(&w)
                .enumerate()
                .filter(|(_, (_, k))| **k)
                .map(|(j, (&y, _))| f64::from(self.smf[(y + ya) * W + xa + j]))
                .sum::<f64>()
                / n_in.max(1) as f64;
            grad / (2.0 * lum.max(1.0))
        } else {
            f64::NAN
        };
        Some(Lid { coef, cols: (xa as f64, (xb - 1) as f64), y_at: coef.at(p.cx), frac, grad, edge, edge_far, nrm, contrast })
    }

    /// The widened lid's margin above the usual upper line `u` (WIDE_LINE_FAR): searched in a strip with a flat top,
    /// and kept only when it is a line in the sense of the constants' docs and the iris's top under `u` is lit against
    /// the skin above it (`iris_skin`). The flag says whether it is a firm line (edge at least WIDE_LINE_REL of the
    /// usual band's, ratio at least WIDE_LINE_IRIS_SKIN) or a faint one (edge at least WIDE_LINE_WEAK_REL, ratio at
    /// least WIDE_LINE_IRIS_SKIN_WEAK). None for a usual line that is no candidate for the iris's top: not within
    /// WIDE_LINE_FIRST, or one with more contrast than WIDE_LINE_USUAL_CONTRAST.
    fn wide_line(&self, p: &Pupil, r: f64, u: &Lid, cols: (usize, usize), gy_ok: (usize, usize)) -> Option<(Lid, bool)> {
        let height = (p.cy - u.y_at) / r;
        if u.on_edge() || !(WIDE_LINE_FIRST.0..=WIDE_LINE_FIRST.1).contains(&height) || u.contrast > WIDE_LINE_USUAL_CONTRAST {
            return None;
        }
        let strip = Strip { curve: u.coef, top: u.y_at - WIDE_LINE_FAR * r, near: WIDE_LINE_NEAR, nrm: u.nrm };
        let band = (pint((p.cy - 2.1 * r).max(4.0)), pint((p.cy + 0.45 * r).min(396.0)));
        let w = self.lid_line_in(p, cols, band, gy_ok, true, Some(&strip))?;
        if w.frac < WIDE_LINE_FRAC || w.grad < WIDE_LINE_WEAK_REL * u.nrm || u.y_at - w.y_at < WIDE_LINE_GAP * r {
            return None;
        }
        let firm = w.grad >= WIDE_LINE_REL * u.nrm;
        let lit = if firm { WIDE_LINE_IRIS_SKIN } else { WIDE_LINE_IRIS_SKIN_WEAK };
        (self.iris_skin(p, r, u, &w, gy_ok) >= lit).then_some((w, firm))
    }

    /// How lit the iris's top is against the skin: the grey level under the usual line `u` (the blurred image's mean
    /// over rows WIDE_LINE_UNDER_ROWS under it) over the grey level above the candidate margin `w` (rows
    /// WIDE_LINE_ABOVE_ROWS above it), each the median over the columns within 0.7 R of the pupil's that `u` was fitted
    /// over. The blur is read inside `rows` only (where `grad_image` computed it). NaN with fewer than 8 columns.
    fn iris_skin(&self, p: &Pupil, r: f64, u: &Lid, w: &Lid, rows: (usize, usize)) -> f64 {
        let xa = pint(p.cx - 0.7 * r).max(pint(u.cols.0)).max(0);
        let xb = pint(p.cx + 0.7 * r).min(pint(u.cols.1)).min(W as isize - 1);
        let band = |x: isize, y0: f64, y1: f64| {
            let (a, b) = (y0.round_ties_even() as isize, y1.round_ties_even() as isize);
            (a >= rows.0 as isize && b <= rows.1 as isize && b > a).then(|| {
                let sum: u32 = (a..b).map(|y| u32::from(self.smf[y as usize * W + x as usize])).sum();
                f64::from(sum) / (b - a) as f64
            })
        };
        let (mut under, mut above) = (Vec::new(), Vec::new());
        for x in xa..=xb {
            let (yu, yw) = (u.coef.at(x as f64), w.coef.at(x as f64));
            under.extend(band(x, yu + WIDE_LINE_UNDER_ROWS.0, yu + WIDE_LINE_UNDER_ROWS.1));
            above.extend(band(x, yw - WIDE_LINE_ABOVE_ROWS.1, yw - WIDE_LINE_ABOVE_ROWS.0));
        }
        if under.len() < 8 || above.len() < 8 {
            return f64::NAN;
        }
        vision::median(&mut under) / vision::median(&mut above)
    }

    /// The calibration's second search for a widened upper lid, on the frame `extract` just ran on (its pupil `p`):
    /// the upper lid line in the higher band HIGH_BAND, searched as the usual one is, at the radius the frame's lids
    /// used. Returns its height at the pupil column (px) and its inlier share, or None (no line, or one pushed against
    /// the band's edge). See live::widen_fit.
    pub fn upper_high(&mut self, p: &Pupil, xmax: f64) -> Option<(f64, f64)> {
        let r = self.lid_r;
        if !r.is_finite() || r <= 0.0 {
            return None;
        }
        let (xa, xb) = self.lid_cols(p, r, xmax);
        if xb < xa + 20 {
            return None;
        }
        let ya = pint((p.cy - HIGH_BAND.0 * r).max(4.0));
        let yb = pint(p.cy - HIGH_BAND.1 * r);
        let rows = (ya.clamp(0, H as isize) as usize, yb.clamp(0, H as isize) as usize);
        if rows.1 < rows.0 + 6 {
            return None;
        }
        self.grad_image(Rect { x0: xa, y0: rows.0, x1: xb, y1: rows.1 });
        let u = self.lid_line(p, (xa, xb), (ya, yb), rows, true)?;
        (!u.on_edge()).then_some((u.y_at, u.frac))
    }

    /// The lower-lid trial's margin line (live::LowerLid, only with its switch on), on the frame `extract` just ran on:
    /// the lower lid's margin as the thin dark line it is (lashes and the lid's edge), not the strongest dark ->
    /// bright step the lower lid line takes (`Features::lower_y`). Below the iris the lid's skin can brighten in two
    /// steps, the margin's and a broader one about 0.4 r lower where the cheek takes the light, and that line then
    /// flickers frame to frame between the two (the developer's 2026-11-02 recording, left eye). Over the columns cx -/+ RIDGE_COLS r
    /// (not left of `x_lo`, as far as `xmax` - 3) and the rows cy + RIDGE_BAND.0 r .. RIDGE_BAND.1 r, each pixel's
    /// darkness below both the pixels RIDGE_SCALES rows above and below (the largest of the scales; a plain step is
    /// none, it is darker on one side only) in the opened image smoothed as the lid lines' is, the pupil (`pupil`, when
    /// seen) and 8 px around it left out; the same path search and robust parabola as the lid lines; its height (px) at
    /// `cx`, or NaN. A squint's lower lid is a step, not a dark line (the slit above it is as dark): live::LowerLid
    /// takes this line only while the pupil is seen.
    /// It overwrites `smf` (and `gauss`), the scratch buffers `extract` smoothed the lid band into: call it only after
    /// everything that reads them for this frame (the lid lines are already in `gy`).
    pub fn lower_ridge(&mut self, cx: f64, cy: f64, r: f64, pupil: Option<&Pupil>, x_lo: f64, xmax: f64) -> f64 {
        if !(cx.is_finite() && cy.is_finite() && r.is_finite() && r > 0.0) {
            return f64::NAN;
        }
        let s_max = RIDGE_SCALES[RIDGE_SCALES.len() - 1];
        let ya = (cy + RIDGE_BAND.0 * r).max((s_max + 4) as f64).round();
        let yb = (cy + RIDGE_BAND.1 * r).min((396 - s_max - 4) as f64).round();
        let xa = (cx - RIDGE_COLS * r).max(x_lo).max(3.0).round();
        let xb = (cx + RIDGE_COLS * r).min(xmax - 3.0).round();
        if !(yb - ya >= 8.0 && xb - xa >= 12.0) {
            return f64::NAN;
        }
        let (ya, yb, xa, xb) = (ya as usize, yb as usize, xa as usize, xb.min(W as f64) as usize);
        let rows = Rect { x0: xa, y0: ya - s_max, x1: xb, y1: yb + s_max };
        vision::gauss_u8(&self.op, W, H, &self.k15, rows, &mut self.gauss, &mut self.smf);
        let (ny, nx) = (yb - ya, xb - xa);
        let around = pupil.map(|p| (p.cx, p.cy, (p.a + 8.0) * (p.a + 8.0)));
        let mut e = vec![0u8; ny * nx];
        let mut hist = [0u32; 256];
        for y in ya..yb {
            for x in xa..xb {
                let c = self.smf[y * W + x] as i32;
                let mut v = RIDGE_SCALES
                    .iter()
                    .map(|&s| self.smf[(y - s) * W + x].min(self.smf[(y + s) * W + x]) as i32 - c)
                    .max()
                    .unwrap_or(0)
                    .clamp(0, 255);
                if let Some((px, py, rr)) = around
                    && (x as f64 - px).powi(2) + (y as f64 - py).powi(2) < rr
                {
                    v = 0;
                }
                e[(y - ya) * nx + (x - xa)] = v as u8;
                hist[v as usize] += 1;
            }
        }
        let nrm = vision::percentile_hist(&hist, 99.0) + 1e-3;
        let path = dp_path(&e, ny, nx, nrm);
        let xs: Vec<f64> = (xa..xb).map(|x| x as f64).collect();
        let ys: Vec<f64> = path.iter().map(|&y| (y + ya) as f64).collect();
        let good: Vec<bool> = path.iter().enumerate().map(|(j, &y)| e[y * nx + j] as f64 > 0.2 * nrm).collect();
        robust_parabola(&xs, &ys, good).map_or(f64::NAN, |(coef, _)| coef.at(cx))
    }

    /// The thin dark band below the skin line has a nearly constant width: measure where the eyeball step below it
    /// is clear (not over the pupil) and return the median offset (margin - skin line), if consistent.
    fn margin(&self, p: &Pupil, u: &Lid, xa: usize, xb: usize, gy_rows: (usize, usize)) -> Option<f64> {
        // OpenCV's RotatedRect from fitEllipse has width <= height: A = minor, B = major (full axes).
        let (ex, ey, big_a, big_b) = (p.ell.cx, p.ell.cy, 2.0 * p.b, 2.0 * p.a);
        let mut offs: Vec<f64> = Vec::new();
        for x in xa..xb {
            let ysk = u.coef.at(x as f64);
            let y0 = ysk.round_ties_even() as isize + 3;
            let y1 = (y0 + 14).min(395);
            if y1 <= y0 + 2 || y0 < gy_rows.0 as isize || y1 > gy_rows.1 as isize {
                continue;
            }
            if (x as f64 - ex).abs() < big_a / 2.0 + 4.0 && (y1 as f64) > ey - big_b / 2.0 - 3.0 {
                continue;
            }
            let (y0, y1) = (y0 as usize, y1 as usize);
            let mut k = y0;
            for y in y0..y1 {
                if self.gy[y * W + x] > self.gy[k * W + x] {
                    k = y;
                }
            }
            if self.gy[k * W + x] as f64 > (0.15 * u.grad).max(self.levels.step(5.0)) {
                offs.push(k as f64 - ysk);
            }
        }
        if offs.len() < 6 {
            return None;
        }
        let o = vision::median(&mut offs.clone());
        let mut inl: Vec<f64> = offs.into_iter().filter(|v| (v - o).abs() < 3.0).collect();
        if inl.len() < 6 {
            return None;
        }
        Some(vision::median(&mut inl))
    }

    /// Mean of the opened image in the box where the iris should be.
    fn box_mean(&self, cx: f64, cy: f64, r: f64, xmax: f64) -> f64 {
        let xa = pint((cx - 0.9 * r).max(self.search.x_min));
        let xb = pint((xmax - 3.0).min(cx + 0.9 * r));
        let ya = pint((cy - 0.45 * r).max(0.0));
        let yb = pint((cy + 0.45 * r).min(400.0));
        if xb - xa < 5 || yb - ya < 5 {
            return f64::NAN;
        }
        let (xa, xb) = (xa.max(0) as usize, xb.min(W as isize) as usize);
        let (ya, yb) = (ya.max(0) as usize, yb.min(H as isize) as usize);
        let mut sum = 0u64;
        for y in ya..yb {
            sum += self.op[y * W + xa..y * W + xb].iter().map(|&v| v as u64).sum::<u64>();
        }
        sum as f64 / ((xb - xa) * (yb - ya)) as f64
    }
}

/// fitEllipse with residual rejection (feat2.fit_ellipse_robust).
fn fit_ellipse_robust(mut pts: Vec<(f64, f64)>) -> Option<Ellipse> {
    if pts.len() < 6 {
        return None;
    }
    let mut e = vision::fit_ellipse(&pts)?;
    for _ in 0..2 {
        let r: Vec<f64> = pts.iter().map(|&(x, y)| e.resid(x, y)).collect();
        let mut ab: Vec<f64> = r.iter().map(|v| v.abs()).collect();
        let s = (1.4826 * vision::median(&mut ab)).max(0.7);
        let keep: Vec<bool> = r.iter().map(|v| v.abs() < 2.5 * s).collect();
        let nk = keep.iter().filter(|&&k| k).count();
        if nk < 6 || nk == keep.len() {
            break;
        }
        pts = pts.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| p).collect();
        e = vision::fit_ellipse(&pts)?;
    }
    Some(e)
}

/// Minimum-cost left-to-right path through cost = -min(e / nrm, 1), moving at most one row per column (each move
/// costs 0.15); ties go to staying, then up, then down, like the prototype's argmin.
fn dp_path(e: &[u8], ny: usize, nx: usize, nrm: f64) -> Vec<usize> {
    let cost = |y: usize, x: usize| -(e[y * nx + x] as f64 / nrm).min(1.0);
    let mut acc: Vec<f64> = (0..ny).map(|y| cost(y, 0)).collect();
    let mut next = vec![0.0; ny];
    let mut back = vec![0i8; ny * nx];
    for x in 1..nx {
        for y in 0..ny {
            let stay = acc[y];
            let up = if y >= 1 { acc[y - 1] + 0.15 } else { 1e9 };
            let dn = if y + 1 < ny { acc[y + 1] + 0.15 } else { 1e9 };
            let (mut v, mut off) = (stay, 0i8);
            if up < v {
                v = up;
                off = -1;
            }
            if dn < v {
                v = dn;
                off = 1;
            }
            next[y] = v + cost(y, x);
            back[y * nx + x] = off;
        }
        std::mem::swap(&mut acc, &mut next);
    }
    let mut ys = vec![0usize; nx];
    let mut y = 0;
    for (i, &v) in acc.iter().enumerate() {
        if v < acc[y] {
            y = i;
        }
    }
    ys[nx - 1] = y;
    for x in (1..nx).rev() {
        ys[x - 1] = (ys[x] as isize + back[ys[x] * nx + x] as isize) as usize;
    }
    ys
}

/// Quadratic fit with MAD rejection (feat2.robust_parabola): (coefficients, inliers).
fn robust_parabola(xs: &[f64], ys: &[f64], mut w: Vec<bool>) -> Option<(Quad, Vec<bool>)> {
    let count = |w: &[bool]| w.iter().filter(|&&k| k).count();
    for _ in 0..4 {
        if count(&w) < 8 {
            return None;
        }
        let c = Quad::fit(xs, ys, &w)?;
        let r: Vec<f64> = xs.iter().zip(ys).map(|(&x, &y)| y - c.at(x)).collect();
        let mut ab: Vec<f64> = r.iter().zip(&w).filter(|(_, k)| **k).map(|(v, _)| v.abs()).collect();
        let s = (1.4826 * vision::median(&mut ab)).max(1.0);
        let w2: Vec<bool> = w.iter().zip(&r).map(|(&k, v)| k && v.abs() < 2.5 * s).collect();
        if w2 == w {
            break;
        }
        w = w2;
    }
    if count(&w) < 8 {
        return None;
    }
    Some((Quad::fit(xs, ys, &w)?, w))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic eye: mid-grey skin, a darker iris disc, a black pupil, an upper lid edge, a lens edge band.
    fn synthetic_eye(px: f64, py: f64, pr: f64) -> Vec<u8> {
        let mut img = vec![0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let (dx, dy) = (x as f64 - px, y as f64 - py);
                let d = dx.hypot(dy);
                let mut v = if (y as f64) < py - 45.0 { 150.0 } else { 120.0 };
                if d < 55.0 && (y as f64) >= py - 45.0 {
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
    fn the_limbus_is_the_largest_group_of_rays_not_the_median_of_all() {
        // The 2026-12-13 narrow-dial case: 4 limbus rays near 49, 6 into the lids at 66-90 (their median 70)
        let rho = [48.5, 49.0, 50.0, 51.0, 66.0, 70.0, 72.0, 80.0, 85.0, 90.0];
        let (r, n) = limbus_group(&rho);
        assert_eq!(n, 4);
        assert!((r - 49.5).abs() < 1e-9, "{r}");
        // A tie: the smaller radius
        let (r, n) = limbus_group(&[40.0, 41.0, 42.0, 70.0, 71.0, 72.0]);
        assert_eq!((r, n), (41.0, 3));
        // Fewer than 3 agree: none
        assert!(limbus_group(&[40.0, 41.0, 60.0, 80.0]).0.is_nan());
        assert!(limbus_group(&[]).0.is_nan());
    }

    #[test]
    fn a_group_of_rays_into_the_lids_alone_is_not_the_limbus() {
        // Two rays into the upper lid and three into the lower one agree near 60 by chance
        let lids = [(61.0, -40), (59.0, -35), (59.5, 30), (60.0, 35), (62.0, 40)];
        assert!(limbus_group(&lids.map(|x| x.0)).0 > 0.0 && !limbus_in_the_middle(&lids, 60.0));
        // One ray near the horizontal that agrees is not enough, two are; rays there that do not agree do not count
        let with = |more: &[(f64, i32)]| limbus_in_the_middle(&[&lids[..], more].concat(), 60.0);
        assert!(!with(&[(60.0, 0)]) && with(&[(60.0, -20), (60.0, 20)]) && !with(&[(45.0, 0), (45.0, 5), (60.0, 10)]));
        assert!(!limbus_in_the_middle(&lids, f64::NAN));
    }

    #[test]
    fn an_eye_whose_limbus_shows_no_edge_has_no_limbus_radius_from_the_lids() {
        // The sclera at the iris's own level: the only edges are the lids' (bright skin above and below), at the same
        // distance on the rays into them
        let mut img = eye_on_sclera(70, 70, 400, 0);
        for y in 0..H {
            for x in 230..350 {
                let (dx, dy) = (x as f64 - 230.0, y as f64 - 200.0);
                if dy.abs() > 25.0 && dx.hypot(dy) > 60.0 {
                    img[y * W + x] = 160;
                }
            }
        }
        let mut ex = Extractor::default();
        let (f, _) = ex.extract(&img, 347.0, None, None, None);
        assert!(f.ok_pupil && f.iris_r.is_finite() && f.limbus_r.is_nan() && f.limbus_n == 0 && !f.limbus_clear, "{f:?}");
        // Nor with a running limbus radius at the lids' distance
        ex.limbus_ref = Some(f.iris_r);
        let (f, _) = ex.extract(&img, 347.0, None, None, None);
        assert!(f.limbus_r.is_nan() && !f.limbus_clear, "{f:?}");
        // With the limbus's edge back on the middle rays, it is the limbus
        for y in 175..=225 {
            for x in 230..350 {
                if (x as f64 - 230.0).hypot(y as f64 - 200.0) >= 45.0 {
                    img[y * W + x] = 120;
                }
            }
        }
        let (f, _) = Extractor::default().extract(&img, 347.0, None, None, None);
        assert!((f.limbus_r - 45.0).abs() < 2.5 && f.limbus_n >= 4 && f.limbus_clear, "{f:?}");
    }

    #[test]
    fn finds_pupil_and_lids_on_a_synthetic_eye() {
        let img = synthetic_eye(250.0, 200.0, 25.0);
        let mut ex = Extractor::default();
        let xmax = occluder_x(&column_means(&img));
        assert_eq!(xmax, 347.0);
        let (f, p) = ex.extract(&img, xmax, None, None, None);
        let p = p.expect("pupil");
        assert!((p.cx - 250.0).abs() < 1.0 && (p.cy - 200.0).abs() < 1.0, "{p:?}");
        assert!((p.a - 25.0).abs() < 1.5 && (p.b - 25.0).abs() < 1.5, "{p:?}");
        assert!(f.ok_pupil);
        // The skin line is the bright -> darker step 45 px above the pupil centre.
        assert!((f.upper_skin_y - 155.0).abs() < 3.0, "{f:?}");
        assert!(!f.upper_edge);
        // Without a pupil, lids are still measured at the last pupil's geometry.
        let blank = vec![120u8; W * H];
        let (f2, p2) = ex.extract(&blank, xmax, Some((250.0, 200.0)), Some(55.0), Some(&p));
        assert!(p2.is_none() && !f2.ok_pupil);
        assert!((f2.box_mean - 120.0).abs() < 1e-9);
    }

    /// A pupil at (250, 200), radius 25, on skin that is 150 above row `step` and 120 from it down (no iris).
    fn eye_with_step(step: usize) -> Vec<u8> {
        eye_with_step_r(step, 25.0)
    }

    /// `eye_with_step` with a pupil of radius `pr`.
    fn eye_with_step_r(step: usize, pr: f64) -> Vec<u8> {
        let mut img = vec![0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                img[y * W + x] = if x >= 350 {
                    4
                } else if d < pr {
                    12
                } else if y < step {
                    150
                } else {
                    120
                };
            }
        }
        img
    }

    #[test]
    fn an_upper_lid_line_pushed_against_the_band_edge_is_no_line() {
        let mut ex = Extractor::default();
        // Lids at R = 55: the upper band is rows 84..224. A step through the middle of it is the line.
        let (f, p) = ex.extract(&eye_with_step(200), 347.0, None, Some(55.0), None);
        assert!(p.is_some() && !f.upper_edge && (f.upper_skin_y - 200.0).abs() < 3.0, "{f:?}");
        // The only step on the band's last rows: the path is pushed against its edge, no upper lid line.
        let (f, p) = ex.extract(&eye_with_step(223), 347.0, None, Some(55.0), None);
        assert!(p.is_some() && f.ok_pupil && f.upper_edge, "{f:?}");
        assert!(f.upper_skin_y.is_nan() && f.upper_y.is_nan() && f.upper_frac.is_nan(), "{f:?}");
        assert!(f.upper_curve.is_none(), "{f:?}");
        // The rows of a band as the path sees them: a line on its first two or last two rows is on the edge, one row
        // further in it is a line.
        let pupil = p.unwrap();
        let mut at = |row: usize| {
            ex.gy.iter_mut().for_each(|g| *g = 0);
            for x in 150..300 {
                ex.gy[row * W + x] = -100;
            }
            ex.lid_line(&pupil, (150, 300), (100, 160), (100, 160), true).map(|u| (u.y_at.round(), u.on_edge()))
        };
        assert_eq!(at(130), Some((130.0, false)));
        assert_eq!(at(102), Some((102.0, false)));
        assert_eq!(at(157), Some((157.0, false)));
        assert_eq!(at(101), Some((101.0, true)));
        assert_eq!(at(100), Some((100.0, true)));
        assert_eq!(at(158), Some((158.0, true)));
        assert_eq!(at(159), Some((159.0, true)));
        // Nothing in the band: no line either way.
        ex.gy.iter_mut().for_each(|g| *g = 0);
        assert!(ex.lid_line(&pupil, (150, 300), (100, 160), (100, 160), true).is_none());
    }

    /// A pupil at (250, 200), radius 25, on grey 120 that turns 160 from row `step` down (a dark -> bright step: the
    /// lower lid's kind) and 150 above row 150 (the upper lid's skin line).
    fn eye_with_lower_step(step: usize) -> Vec<u8> {
        let mut img = eye_with_step(150);
        for y in step..H {
            for x in 0..350 {
                if (x as f64 - 250.0).hypot(y as f64 - 200.0) >= 25.0 {
                    img[y * W + x] = 160;
                }
            }
        }
        img
    }

    #[test]
    fn a_lower_lid_line_pushed_against_the_far_edge_of_its_band_is_no_line() {
        let mut ex = Extractor::default();
        // Lids at R = 55: the lower band is rows 213..304. A step through the middle of it is the line.
        let (f, p) = ex.extract(&eye_with_lower_step(260), 347.0, None, Some(55.0), None);
        assert!(p.is_some() && !f.lower_edge && (f.lower_y - 260.0).abs() < 3.0, "{f:?}");
        // The lines' shapes for the eye preview: the same lines, over the iris columns
        let (up, low) = (f.upper_curve.expect("upper"), f.lower_curve.expect("lower"));
        assert_eq!((up.coef.at(f.pupil_cx), low.coef.at(f.pupil_cx)), (f.upper_skin_y, f.lower_y));
        assert!(up.x0 < f.pupil_cx && f.pupil_cx < up.x1 && (low.x0, low.x1) == (up.x0, up.x1), "{up:?}");
        // The only step on the band's last rows: no lower line, with the pupil ...
        let (f, p) = ex.extract(&eye_with_lower_step(304), 347.0, None, Some(55.0), None);
        let pupil = p.expect("pupil");
        assert!(f.ok_pupil && f.lower_edge && f.lower_y.is_nan() && f.lower_frac.is_nan(), "{f:?}");
        assert!(f.lower_curve.is_none() && f.upper_curve.is_some(), "{f:?}");
        assert!(!f.upper_edge && (f.upper_skin_y - 150.0).abs() < 3.0, "the upper line stays: {f:?}");
        // ... and without it (measured where the last pupil was).
        let blank = eye_with_lower_step(304).iter().map(|&v| if v == 12 { 120 } else { v }).collect::<Vec<u8>>();
        let (f, p) = ex.extract(&blank, 347.0, Some((250.0, 200.0)), Some(55.0), Some(&pupil));
        assert!(p.is_none() && f.lower_edge && f.lower_y.is_nan(), "{f:?}");
        // Only the far edge counts for the lower line: on the band's first rows it is a line (a closing eye's lines
        // meet there).
        let mut at = |row: usize| {
            ex.gy.iter_mut().for_each(|g| *g = 0);
            for x in 150..300 {
                ex.gy[row * W + x] = 100;
            }
            ex.lid_line(&pupil, (150, 300), (100, 160), (100, 160), false).map(|l| (l.y_at.round(), l.on_far_edge()))
        };
        assert_eq!(at(100), Some((100.0, false)));
        assert_eq!(at(101), Some((101.0, false)));
        assert_eq!(at(157), Some((157.0, false)));
        assert_eq!(at(158), Some((158.0, true)));
        assert_eq!(at(159), Some((159.0, true)));
    }

    #[test]
    fn an_upper_lid_line_below_the_centre_of_a_whole_pupil_is_no_line() {
        let mut ex = Extractor::default();
        // A bright -> dark step 20 px below the centre of a pupil (radius 12) drawn whole: no upper lid line.
        let (f, p) = ex.extract(&eye_with_step_r(220, 12.0), 347.0, None, Some(55.0), None);
        let p = p.expect("pupil");
        assert!(p.vis >= UPPER_WHOLE_VIS, "{p:?}");
        assert!(f.upper_edge && f.upper_skin_y.is_nan() && f.upper_y.is_nan(), "{f:?}");
        // Above the centre it is the line.
        let (f, _) = ex.extract(&eye_with_step_r(180, 12.0), 347.0, None, Some(55.0), None);
        assert!(!f.upper_edge && (f.upper_skin_y - 180.0).abs() < 3.0, "{f:?}");
    }

    #[test]
    fn a_line_below_a_whole_pupils_top_is_searched_for_again_above_it() {
        let mut ex = Extractor::default();
        // A strong bright -> dark step 20 px below the centre (a brightly lit white of the eye over the lower lid) and a
        // weaker one 50 px above it (the lid): the line is the one above the pupil.
        let mut img = eye_with_step_r(220, 12.0);
        for y in 0..150 {
            for x in 0..350 {
                if img[y * W + x] == 150 {
                    img[y * W + x] = 170;
                }
            }
        }
        let (f, p) = ex.extract(&img, 347.0, None, Some(55.0), None);
        assert!(p.expect("pupil").vis >= UPPER_WHOLE_VIS);
        assert!(!f.upper_edge && (f.upper_skin_y - 150.0).abs() < 3.0, "{f:?}");
        // Without a pupil this frame (measured where the last one was) there is no second search.
        let pupil = p.unwrap();
        let blank = img.iter().map(|&v| if v == 12 { 150 } else { v }).collect::<Vec<u8>>();
        let (f, p) = ex.extract(&blank, 347.0, Some((250.0, 200.0)), Some(55.0), Some(&pupil));
        assert!(p.is_none() && (f.upper_skin_y - 220.0).abs() < 3.0, "{f:?}");
        // A line 2 px under ABOVE_PUPIL_B of the pupil's radius above its centre is searched for again too.
        let low = (200.0 - ABOVE_PUPIL_B * 12.0 + 2.0).round() as usize;
        let mut img = eye_with_step_r(low, 12.0);
        for y in 0..150 {
            for x in 0..350 {
                if img[y * W + x] == 150 {
                    img[y * W + x] = 170;
                }
            }
        }
        let (f, p) = ex.extract(&img, 347.0, None, Some(55.0), None);
        let p = p.expect("pupil");
        assert!(p.vis >= UPPER_WHOLE_VIS && (low as f64) > p.cy - ABOVE_PUPIL_B * p.b, "{p:?}");
        assert!(!f.upper_edge && (f.upper_skin_y - 150.0).abs() < 3.0, "{f:?}");
    }

    #[test]
    fn a_lid_above_the_search_again_line_stays_the_line() {
        let mut ex = Extractor::default();
        // The lid's step 3 px above ABOVE_PUPIL_B of a whole pupil's radius (12) above its centre (at 0.5 a lid that
        // touches the pupil in a shallow squint), and a weaker crease 50 px above: the lid stays the line.
        let step = (200.0 - ABOVE_PUPIL_B * 12.0 - 3.0).round() as usize;
        let mut img = eye_with_step_r(step, 12.0);
        for y in 0..150 {
            for x in 0..350 {
                if img[y * W + x] == 150 {
                    img[y * W + x] = 165;
                }
            }
        }
        let (f, p) = ex.extract(&img, 347.0, None, Some(55.0), None);
        let p = p.expect("pupil");
        assert!(p.vis >= UPPER_WHOLE_VIS && (step as f64) < p.cy - ABOVE_PUPIL_B * p.b, "{p:?}");
        assert!(!f.upper_edge && (f.upper_skin_y - step as f64).abs() < 3.0, "{f:?}");
    }

    /// `eye_with_step(first)` with a second bright -> dark step of `contrast` grey levels at row `margin` (above
    /// `first`), over the columns left of `x_end` only.
    fn eye_with_margin(first: usize, margin: usize, contrast: u8, x_end: usize) -> Vec<u8> {
        let mut img = eye_with_step(first);
        for y in 0..margin {
            for x in 0..x_end {
                if img[y * W + x] == 150 {
                    img[y * W + x] += contrast;
                }
            }
        }
        img
    }

    /// `img` with the skin's grey levels (all but the pupil's and the lens edge's) moved by `by`: the same steps over a
    /// lighter or darker skin, which is a lower or higher contrast (`Lid::contrast`). `eye_with_step`'s 150 -> 120 step
    /// reads 0.09 as it is, on WIDE_LINE_USUAL_CONTRAST; moved by 50 / -50 it reads 0.066 / 0.144.
    fn skin_shifted(mut img: Vec<u8>, by: i16) -> Vec<u8> {
        for v in img.iter_mut().filter(|v| **v >= 100) {
            *v = (i16::from(*v) + by) as u8;
        }
        img
    }

    /// The prototype extractor with the widened-lid trial on.
    fn wide_extractor() -> Extractor {
        Extractor { search: Search { wide_line: true, ..Search::LEGACY }, ..Extractor::default() }
    }

    #[test]
    fn a_weaker_margin_above_the_strong_line_of_a_raised_lid_is_the_wide_line_with_the_trial_on() {
        // Lids at R = 55, the pupil at (250, 200), the skin 50 grey levels lighter than the plain helper's (the usual
        // line's contrast 0.066, under WIDE_LINE_USUAL_CONTRAST). The strong step (30 grey levels) at row 150 is 0.91 R
        // above the pupil's centre, where the top of the iris lies against a raised lid; a step half as strong, 0.45 R
        // above it, is the lid's margin. The usual search takes the strong one, the strip the other.
        let img = skin_shifted(eye_with_margin(150, 125, 15, 350), 50);
        let mut ex = wide_extractor();
        let (f, p) = ex.extract(&img, 347.0, None, Some(55.0), None);
        assert!(p.is_some_and(|p| p.vis >= UPPER_WHOLE_VIS), "{f:?}");
        assert!((f.upper_skin_y - 150.0).abs() < 3.0, "{f:?}");
        assert!((f.wide_skin_y - 125.0).abs() < 3.0, "{f:?}");
        // With the trial off: no wide line, and the rest as it was
        let mut off = Extractor::default();
        let (g, _) = off.extract(&img, 347.0, None, Some(55.0), None);
        assert!(g.wide_skin_y.is_nan() && g.wide_weak_y.is_nan(), "{g:?}");
        assert_eq!((g.upper_skin_y, g.upper_y, g.lower_y), (f.upper_skin_y, f.upper_y, f.lower_y));
        // Without the margin, or with one that is too faint (under WIDE_LINE_WEAK_REL of the usual band's edge),
        // or one over under half of the iris columns (under WIDE_LINE_FRAC): no wide line, the usual one as before.
        for img in [eye_with_step(150), eye_with_margin(150, 125, 8, 350), eye_with_margin(150, 125, 15, 255)] {
            let (f, _) = ex.extract(&skin_shifted(img, 50), 347.0, None, Some(55.0), None);
            assert!(f.wide_skin_y.is_nan() && f.wide_weak_y.is_nan() && (f.upper_skin_y - 150.0).abs() < 3.0, "{f:?}");
        }
    }

    #[test]
    fn a_margin_of_a_third_of_the_usual_edge_is_a_weak_line_and_none_without_the_irises_top_lit() {
        let mut ex = wide_extractor();
        // A margin of 10 grey levels, a third of the usual line's 30 (over WIDE_LINE_WEAK_REL, under WIDE_LINE_REL):
        // the weak line, not the wide one.
        let (f, _) = ex.extract(&skin_shifted(eye_with_margin(150, 125, 10, 350), 50), 347.0, None, Some(55.0), None);
        assert!(f.wide_skin_y.is_nan() && (f.wide_weak_y - 125.0).abs() < 3.0, "{f:?}");
        // How lit the iris's top is against the skin above the margin: the blurred image's grey levels under the usual
        // line are moved, the lines stay (the edges come from the gradient image). The weak line's ratio is
        // 170 / 210 = 0.81, 120 / 210 = 0.57 (under WIDE_LINE_IRIS_SKIN_WEAK, over WIDE_LINE_IRIS_SKIN) and
        // 100 / 210 = 0.48 (under both); the 15 grey levels' margin (a firm line, on skin of 215) 0.79, 0.56 and 0.47.
        let cases =
            [(15, 170, Some(true)), (15, 120, Some(true)), (15, 100, None), (10, 170, Some(false)), (10, 120, None)];
        for (margin, under, line) in cases {
            let img = skin_shifted(eye_with_margin(150, 125, margin, 350), 50);
            let (_, p) = ex.extract(&img, 347.0, None, Some(55.0), None);
            let p = p.expect("pupil");
            let cols = ex.lid_cols(&p, 55.0, 347.0);
            let u = ex.lid_line(&p, cols, (84, 224), (84, 304), true).expect("usual line");
            for y in 150..224 {
                for v in ex.smf[y * W..y * W + 350].iter_mut().filter(|v| **v > 100) {
                    *v = under;
                }
            }
            let found = ex.wide_line(&p, 55.0, &u, cols, (84, 304)).map(|(w, firm)| {
                assert!((w.y_at - 125.0).abs() < 3.0, "{w:?}");
                firm
            });
            assert_eq!(found, line, "margin {margin}, iris top {under}");
        }
    }

    #[test]
    fn the_irises_top_is_lit_against_the_skin_as_the_grey_under_the_usual_line_over_the_grey_above_the_margin() {
        let mut ex = Extractor::default();
        let ell = Ellipse { cx: 250.0, cy: 200.0, a: 12.0, b: 12.0, angle_deg: 0.0 };
        let p = Pupil { cx: 250.0, cy: 200.0, a: 12.0, b: 12.0, ell, inner: 12.0, vis: 1.0, top_vis: 1.0, outline: None };
        let flat = |y: f64| Lid {
            coef: Quad { c: [0.0, 0.0, y], xm: 250.0 },
            cols: (200.0, 300.0),
            y_at: y,
            frac: 1.0,
            grad: 10.0,
            edge: 0.0,
            edge_far: 0.0,
            nrm: 20.0,
            contrast: 0.05,
        };
        let (u, w) = (flat(150.0), flat(125.0));
        // Skin of 200 down to the usual line (row 150), the iris's top under it: rows 154 to 161 against rows 111 to
        // 119.
        let image = |under: u8| -> Vec<u8> {
            (0..H).flat_map(|y| (0..W).map(move |_| if y < 150 { 200 } else { under })).collect()
        };
        ex.smf = image(160);
        assert!((ex.iris_skin(&p, 55.0, &u, &w, (0, H)) - 0.8).abs() < 1e-9);
        ex.smf = image(80);
        assert!((ex.iris_skin(&p, 55.0, &u, &w, (0, H)) - 0.4).abs() < 1e-9);
        // Bands outside the rows the blur was computed over are not read: no ratio, which no level passes.
        assert!(ex.iris_skin(&p, 55.0, &u, &w, (115, H)).is_nan());
        // Nor are columns outside the usual line's: under 8 of them, no ratio.
        assert!(ex.iris_skin(&p, 55.0, &Lid { cols: (250.0, 254.0), ..u }, &w, (0, H)).is_nan());
    }

    #[test]
    fn no_wide_line_is_searched_above_a_line_that_is_no_candidate_for_the_irises_top() {
        let mut ex = wide_extractor();
        // The usual line 0.58 R above the pupil's centre (under WIDE_LINE_FIRST: the lid is not raised): the same faint
        // step above it is a crease, not the margin of a widened lid.
        let (f, _) = ex.extract(&skin_shifted(eye_with_margin(168, 140, 15, 350), 50), 347.0, None, Some(55.0), None);
        assert!(f.wide_skin_y.is_nan() && (f.upper_skin_y - 168.0).abs() < 3.0, "{f:?}");
        // The usual line 1.09 R above it (over WIDE_LINE_FIRST): it is the margin already, nothing above it is.
        let (f, _) = ex.extract(&skin_shifted(eye_with_margin(140, 115, 15, 350), 50), 347.0, None, Some(55.0), None);
        assert!(f.wide_skin_y.is_nan() && (f.upper_skin_y - 140.0).abs() < 3.0, "{f:?}");
    }

    #[test]
    fn no_wide_line_is_searched_above_a_usual_line_of_high_contrast() {
        let mut ex = wide_extractor();
        // The same steps on skin 50 grey levels lighter (the usual line's contrast 0.066: the margin above it is found)
        // and 50 darker (0.144, over WIDE_LINE_USUAL_CONTRAST: a lid's margin against lit skin, what lies above it
        // shading or a fold). The usual line is the same one in both.
        for (shift, contrast) in [(50, 0.066), (-50, 0.144)] {
            let (f, p) = ex.extract(&skin_shifted(eye_with_margin(150, 125, 15, 350), shift), 347.0, None, Some(55.0), None);
            let p = p.expect("pupil");
            assert!((f.upper_skin_y - 150.0).abs() < 3.0, "{f:?}");
            let u = ex.lid_line(&p, ex.lid_cols(&p, 55.0, 347.0), (84, 224), (84, 304), true).expect("usual line");
            assert!((u.contrast - contrast).abs() < 0.01, "{u:?}");
            assert_eq!(f.wide_skin_y.is_finite(), shift > 0, "{f:?}");
        }
    }

    #[test]
    fn the_pupils_height_is_its_minor_semi_axis_lying_flat_and_its_major_one_standing_up() {
        let pupil = |angle_deg: f64| {
            let ell = Ellipse { cx: 250.0, cy: 200.0, a: 24.0, b: 16.0, angle_deg };
            Pupil { cx: 250.0, cy: 200.0, a: 12.0, b: 8.0, ell, inner: 8.0, vis: 1.0, top_vis: 1.0, outline: None }
        };
        assert!((pupil(0.0).half_height() - 8.0).abs() < 1e-9);
        assert!((pupil(90.0).half_height() - 12.0).abs() < 1e-9);
        assert!((pupil(45.0).half_height() - 104f64.sqrt()).abs() < 1e-9);
    }

    /// Pupil (12, radius 18) at (230, 200) in an iris (70, radius 45) on sclera (120), a ring of brighter iris (85) at
    /// radius 28..34, the lens edge band from x 350, and from x `band` on a band of `level` (not saturated).
    fn eye_with_band(band: usize, level: u8) -> Vec<u8> {
        eye_on_sclera(120, 85, band, level)
    }

    /// eye_with_band with the sclera `sclera` and the ring `ring` (70: no ring, the iris's own level).
    fn eye_on_sclera(sclera: u8, ring: u8, band: usize, level: u8) -> Vec<u8> {
        let mut img = vec![sclera; W * H];
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - 230.0).hypot(y as f64 - 200.0);
                img[y * W + x] = if x >= 350 {
                    4
                } else if x >= band {
                    level
                } else if d < 18.0 {
                    12
                } else if (28.0..34.0).contains(&d) {
                    ring
                } else if d < 45.0 {
                    70
                } else {
                    sclera
                };
            }
        }
        img
    }

    #[test]
    fn the_iris_radius_is_the_first_rise_out_of_the_iris_not_a_brighter_band_beyond() {
        // As built the strongest rise is taken: the band's edge.
        let mut ex = Extractor::default();
        let (f, _) = ex.extract(&eye_with_band(305, 200), 347.0, None, None, None);
        assert!(f.ok_pupil && (f.iris_r - 75.0).abs() < 3.0, "{f:?}");
        // The limbus radius (the panel's IPD) takes the first rise always: the limbus, with the iris radius at the band
        assert!((f.limbus_r - 45.0).abs() < 2.5 && f.limbus_n >= 4, "{f:?}");
        let (f, _) = ex.extract(&eye_with_band(400, 0), 347.0, None, None, None);
        assert!((f.limbus_r - 45.0).abs() < 2.5 && (f.iris_r - 45.0).abs() < 2.5, "{f:?}");
        let mut ex = Extractor { iris_first: true, ..Extractor::default() };
        // No band: the limbus, not the fainter ring inside the iris.
        let (f, _) = ex.extract(&eye_with_band(400, 0), 347.0, None, None, None);
        assert!(f.ok_pupil && (f.iris_r - 45.0).abs() < 2.5, "{f:?}");
        // A band 75 px out, brighter than the sclera: its edge is the strongest rise on the rays toward it, but the
        // limbus comes first.
        let (f, _) = ex.extract(&eye_with_band(305, 200), 347.0, None, None, None);
        assert!(f.ok_pupil && (f.iris_r - 45.0).abs() < 2.5 && (f.limbus_r - 45.0).abs() < 2.5, "{f:?}");
        // With the band right at the limbus there is one rise, the limbus's.
        let (f, _) = ex.extract(&eye_with_band(275, 200), 347.0, None, None, None);
        assert!(f.ok_pupil && (f.iris_r - 45.0).abs() < 2.5, "{f:?}");
    }
    #[test]
    fn a_faint_limbus_nearer_the_running_limbus_radius_is_the_limbus_not_the_brighter_band_beyond() {
        // The sclera only a little brighter than the iris: its rise under the rays' threshold, the band's edge 75 px
        // out the strongest
        let img = eye_on_sclera(85, 85, 305, 125);
        let mut ex = Extractor::default();
        let (f, _) = ex.extract(&img, 347.0, None, None, None);
        assert!(f.ok_pupil && (f.limbus_r - 75.0).abs() < 3.0 && !f.limbus_clear, "without a running limbus radius the first rule: {f:?}");
        // The running iris radius plays no part (on such an eye it is the band's)
        let (g, _) = ex.extract(&img, 347.0, None, Some(45.0), None);
        assert_eq!(g.limbus_r.to_bits(), f.limbus_r.to_bits());
        ex.limbus_ref = Some(50.0);
        let (f, _) = ex.extract(&img, 347.0, None, Some(75.0), None);
        assert!((f.limbus_r - 45.0).abs() < 2.5 && f.limbus_n >= 4 && !f.limbus_clear, "{f:?}");
        // A running limbus radius nearer the band keeps the band
        ex.limbus_ref = Some(72.0);
        let (f, _) = ex.extract(&img, 347.0, None, Some(45.0), None);
        assert!((f.limbus_r - 75.0).abs() < 3.0, "{f:?}");
        // One rise out of the iris (no ring inside it): both rules agree, a frame to learn from
        let (f, _) = ex.extract(&eye_on_sclera(120, 70, 305, 200), 347.0, None, None, None);
        assert!((f.limbus_r - 45.0).abs() < 2.5 && f.limbus_clear, "{f:?}");
        // No edge toward large x (the picture stays at the iris's level there): the radius from the other side's rays,
        // which the rules had no part in, so not a frame to learn from
        let mut one_side = eye_on_sclera(120, 70, 400, 0);
        for y in 0..H {
            for x in 230..350 {
                if (x as f64 - 230.0).hypot(y as f64 - 200.0) >= 45.0 {
                    one_side[y * W + x] = 70;
                }
            }
        }
        let (f, _) = ex.extract(&one_side, 347.0, None, None, None);
        assert!(f.ok_pupil && (f.limbus_r - 45.0).abs() < 2.5 && f.limbus_n >= 4 && !f.limbus_clear, "{f:?}");
        // The fainter ring inside the iris is not the limbus, with or without a running limbus radius
        let mut ex = Extractor::default();
        let (f, _) = ex.extract(&eye_with_band(400, 0), 347.0, None, None, None);
        assert!((f.limbus_r - 45.0).abs() < 2.5, "{f:?}");
        ex.limbus_ref = Some(46.0);
        let (f, _) = ex.extract(&eye_with_band(400, 0), 347.0, None, None, None);
        assert!((f.limbus_r - 45.0).abs() < 2.5, "{f:?}");
    }
    #[test]
    fn the_higher_band_finds_a_widened_lid_above_the_usual_one() {
        let mut ex = Extractor::default();
        // A lid 2.6 R (143 px) above the pupil centre: above the usual band (from row 84), inside the higher one
        // (rows 24..112).
        let (f, p) = ex.extract(&eye_with_step(57), 347.0, None, Some(55.0), None);
        let p = p.expect("pupil");
        assert!(f.upper_skin_y.is_nan() || f.upper_skin_y > 84.0, "the usual band does not reach it: {f:?}");
        let (y, frac) = ex.upper_high(&p, 347.0).expect("a line in the higher band");
        assert!((y - 57.0).abs() < 3.0 && frac > 0.9, "{y} {frac}");
        // A lid in the usual band (1.0 R): the higher band has nothing.
        let (_, p) = ex.extract(&eye_with_step(145), 347.0, None, Some(55.0), None);
        assert_eq!(ex.upper_high(&p.unwrap(), 347.0), None);
    }

    /// Temporal shading: everything left of x = 186 as dark as a pupil, with a 40 x 70 bulge into the search window.
    fn shade(img: &mut [u8]) {
        for y in 0..H {
            for x in 0..W {
                if x < 186 || (x < 226 && (160..230).contains(&y)) {
                    img[y * W + x] = 14;
                }
            }
        }
    }

    #[test]
    fn a_pupil_cut_by_the_left_edge_is_found_live_but_not_by_the_prototype() {
        // The pupil spans x 175..225: the window's left edge (186) cuts it.
        let img = synthetic_eye(200.0, 200.0, 25.0);
        let mut ex = Extractor::default();
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.ok_pupil, "the prototype drops blobs touching the left edge");
        assert!(f.diag.rejected & REJ_LEFT != 0, "{:?}", f.diag);
        ex.search = Search::live(X_MIN);
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!((p.cx - 200.0).abs() < 1.5 && (p.cy - 200.0).abs() < 1.5 && (p.a - 25.0).abs() < 1.5, "{p:?}");
        assert!(f.diag.left_edge && f.diag.candidates >= 1, "{:?}", f.diag);
        // With the prior somewhere else, it is still found.
        let (_, p) = ex.extract(&img, 347.0, Some((300.0, 120.0)), None, None);
        assert!(p.is_some_and(|p| (p.cx - 200.0).abs() < 1.5));
    }

    #[test]
    fn dark_shading_at_the_left_edge_is_not_a_pupil() {
        let mut img = vec![120u8; W * H];
        for v in img.iter_mut().skip(350).step_by(W) {
            *v = 4;
        }
        shade(&mut img);
        let mut ex = Extractor { search: Search::live(X_MIN), ..Extractor::default() };
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.ok_pupil, "{p:?}");
        assert!(f.diag.candidates >= 1, "the bulge is a candidate, refused for its missing left edge: {:?}", f.diag);
        // With a real pupil beside it, the pupil is found even though the bulge scores higher.
        let mut img = synthetic_eye(275.0, 195.0, 22.0);
        shade(&mut img);
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!((p.cx - 275.0).abs() < 1.5 && (p.cy - 195.0).abs() < 1.5, "{p:?}");
        assert!(!f.diag.left_edge && f.diag.candidates >= 2, "{:?}", f.diag);
    }

    #[test]
    fn a_lighter_part_of_the_pupil_cuts_its_fit_but_not_its_outline() {
        // The pupil a disc of radius 22 at (206, 200) whose right part is a grey plateau (33; next to glints on the
        // rim, the 9x9 opening leaves such a band), its dark core (12) a disc of 16 at (200, 200), the iris 90. The
        // rays to the right see the plateau in their outer band and stop at the core's edge: the pupil's fit is cut on
        // that side. The outline measures them against the other rays' level and finds the whole disc.
        let mut ex = Extractor { opf: vec![90; W * H], ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let (fx, fy) = (x as f64, y as f64);
                if (fx - 206.0).hypot(fy - 200.0) < 22.0 {
                    ex.opf[y * W + x] = if (fx - 200.0).hypot(fy - 200.0) < 16.0 { 12 } else { 33 };
                }
            }
        }
        let (p, _) = ex.refine_pupil((200.0, 200.0), 16.0, 347.0).expect("pupil");
        let (o, share) = p.outline.expect("outline");
        let (oa, ob) = (o.a.max(o.b) / 2.0, o.a.min(o.b) / 2.0);
        assert!(p.cx < 203.5 && p.a - p.b > 1.5, "the plain fit is cut on the right: {p:?}");
        assert!((o.cx - 206.0).abs() < 1.0 && (o.cy - 200.0).abs() < 1.0, "{o:?}");
        assert!((oa - 22.0).abs() < 1.5 && ob / oa > 0.93, "{o:?}");
        assert!(share >= p.vis, "{share} {}", p.vis);
        // A darker band just outside the rim straight to the right (a shadow): there the floor's crossing lands past
        // it, off the rim; the fit leaves those few points out and they do not count in the share
        for y in 0..H {
            for x in 0..W {
                let (fx, fy) = (x as f64, y as f64);
                if (fy - 200.0).abs() < 4.0 && (22.0..28.0).contains(&(fx - 206.0).hypot(fy - 200.0)) && fx > 214.0 {
                    ex.opf[y * W + x] = 30;
                }
            }
        }
        let (p, _) = ex.refine_pupil((200.0, 200.0), 16.0, 347.0).expect("pupil");
        let (o2, share2) = p.outline.expect("outline");
        assert!((o2.cx - o.cx).abs() < 1.0 && (o2.a - o.a).abs() < 1.5, "{o2:?} {o:?}");
        assert!(share2 <= share - 2.0 / NRAY as f64, "{share2} {share}");
        // A pupil without such rays: the outline is its own fit
        let mut ex = Extractor { opf: vec![90; W * H], ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                if (x as f64 - 205.0).hypot(y as f64 - 200.0) < 20.0 {
                    ex.opf[y * W + x] = 12;
                }
            }
        }
        let (p, _) = ex.refine_pupil((205.0, 200.0), 20.0, 347.0).expect("pupil");
        let (o, share) = p.outline.expect("outline");
        assert_eq!((o.cx, o.cy, o.a, o.b), (p.ell.cx, p.ell.cy, p.ell.a, p.ell.b));
        assert!((share - p.vis).abs() < 0.02, "{share} {}", p.vis);
        // Dark lashes over the pupil's top (as dark as the pupil, up to 35 px above its centre, skin above them): the
        // rays up find no edge against their own outer band, and the floor is not tried on them (the next step out is
        // where the lashes end, not the rim): the outline is the pupil's fit, and its share counts only the rays on it,
        // so the pupil does not read as seen whole.
        for y in 165..190 {
            for x in 185..226 {
                ex.opf[y * W + x] = 12;
            }
        }
        let (p, _) = ex.refine_pupil((205.0, 200.0), 20.0, 347.0).expect("pupil");
        let (o, share) = p.outline.expect("outline");
        assert!(p.vis < 0.9, "{}", p.vis);
        assert_eq!((o.cx, o.cy, o.a, o.b), (p.ell.cx, p.ell.cy, p.ell.a, p.ell.b));
        assert!(share < 0.9 && share <= p.vis, "{share} {}", p.vis);
    }

    #[test]
    fn a_lighter_patch_inside_the_pupil_is_passed_over_by_its_outline() {
        // The pupil a disc of radius 20 at (206, 200) (12), the iris 100; inside it near the right rim a lighter patch
        // (55, where the 9x9 opening leaves two glints), dark pupil again between it and the rim. The blob left the
        // patch out: the rays start from (202, 200) with r0 15, so the outer bands on the right straddle the rim and
        // their level (and the floor's) is low enough for the patch to pass it. The outline goes past the patch to the
        // rim.
        let mut ex = Extractor { opf: vec![100; W * H], ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let (fx, fy) = (x as f64 - 206.0, y as f64 - 200.0);
                if fx.hypot(fy) < 20.0 {
                    ex.opf[y * W + x] = if (5.0..14.0).contains(&fx) && fy.abs() < 14.0 { 55 } else { 12 };
                }
            }
        }
        let (p, _) = ex.refine_pupil((202.0, 200.0), 15.0, 347.0).expect("pupil");
        let (o, _) = p.outline.expect("outline");
        let (oa, ob) = (o.a.max(o.b) / 2.0, o.a.min(o.b) / 2.0);
        assert!(p.cx < 204.5 && p.a - p.b > 1.5, "the plain fit is cut on the right: {p:?}");
        assert!((o.cx - 206.0).abs() < 1.0 && (o.cy - 200.0).abs() < 1.0, "{o:?}");
        assert!((oa - 20.0).abs() < 1.5 && ob / oa > 0.93, "{o:?}");
    }

    #[test]
    fn a_floored_ray_that_ends_dark_keeps_its_point() {
        // The pupil a disc of radius 20 at (206, 200) (12), the iris 100; to the right only a narrow lighter strip
        // (60, out to 30 px) and then dark to the ray's end (a lid's shadow or the lens' vignette): those rays' outer
        // band is below the floor, their floor crossing is the rim, and with no crossing after their last dip they
        // keep it: the outline is the whole rim, its share as good as whole (0.89 when they lost their point).
        let mut ex = Extractor { opf: vec![100; W * H], ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let (fx, fy) = (x as f64 - 206.0, y as f64 - 200.0);
                let d = fx.hypot(fy);
                if d < 20.0 {
                    ex.opf[y * W + x] = 12;
                } else if fx > 14.0 && fy.abs() < 12.0 {
                    ex.opf[y * W + x] = if d < 30.0 { 60 } else { 12 };
                }
            }
        }
        let (p, _) = ex.refine_pupil((206.0, 200.0), 20.0, 347.0).expect("pupil");
        let (o, share) = p.outline.expect("outline");
        let (oa, ob) = (o.a.max(o.b) / 2.0, o.a.min(o.b) / 2.0);
        assert!((o.cx - 206.0).abs() < 1.0 && (oa - 20.0).abs() < 1.5 && ob / oa > 0.93, "{o:?}");
        assert!(share >= 0.95, "{share} {}", p.vis);
    }

    #[test]
    fn an_elongated_pupil_s_far_ends_count_for_its_outline() {
        // An upright ellipse 19 x 11 px (semi-axes) at (206, 200) (12) in a dim iris (40). The blob's radius is 12.5,
        // so the band 1.25-1.7 r0 straddles the rim at the top and bottom, too dark there to give an edge: the pupil's
        // own rays miss those ends. The outline measures them from the fit's rim and sees the whole rim.
        let mut ex = Extractor { opf: vec![40; W * H], ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let (fx, fy) = (x as f64 - 206.0, y as f64 - 200.0);
                if (fx / 11.0).powi(2) + (fy / 19.0).powi(2) < 1.0 {
                    ex.opf[y * W + x] = 12;
                }
            }
        }
        let (p, _) = ex.refine_pupil((206.0, 200.0), 12.5, 347.0).expect("pupil");
        let (o, share) = p.outline.expect("outline");
        assert!(p.vis < 0.95, "the pupil's rays miss the ends: {}", p.vis);
        assert!(share >= 0.98 && share > p.vis, "{share} {}", p.vis);
        assert!((o.cx - 206.0).abs() < 1.0 && (o.cy - 200.0).abs() < 1.0, "{o:?}");
        // Lashes as dark as the pupil above it: the rays up still find no edge
        for y in 150..181 {
            for x in 190..222 {
                ex.opf[y * W + x] = 12;
            }
        }
        let (p, _) = ex.refine_pupil((206.0, 200.0), 12.5, 347.0).expect("pupil");
        assert!(p.outline.expect("outline").1 < 0.95, "{:?}", p.outline);
        // A shorter one (17 x 10) with lashes a little lighter than the pupil (22) in a strip just above it, the iris
        // beyond: the rays up find no edge against the lashes, are re-measured from the fit's rim, and cross at the
        // lashes' far edge, off the rim: neither taken nor counted
        let mut ex = Extractor { opf: vec![40; W * H], ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let (fx, fy) = (x as f64 - 206.0, y as f64 - 200.0);
                let inside = (fx / 10.0).powi(2) + (fy / 17.0).powi(2) < 1.0;
                ex.opf[y * W + x] = if inside { 12 } else if fx.abs() < 14.0 && (-23.0..-12.0).contains(&fy) { 22 } else { 40 };
            }
        }
        let (p, _) = ex.refine_pupil((206.0, 200.0), 12.5, 347.0).expect("pupil");
        let (o, share) = p.outline.expect("outline");
        assert!(share < 0.95, "the lashes' edge counted as rim: {share} {o:?}");
        assert!(o.cy - o.a.max(o.b) / 2.0 > 180.0, "the outline grew over the lashes: {o:?}");
    }

    #[test]
    fn rays_left_of_the_computed_columns_do_not_count() {
        // Only x >= 200 belongs to this frame; left of it are an earlier frame's bright pixels, which would look
        // like the pupil's edge on the rays pointing left.
        let mut ex = Extractor { opf: vec![120; W * H], opf_x0: 200, ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                if (x as f64 - 205.0).hypot(y as f64 - 200.0) < 20.0 {
                    ex.opf[y * W + x] = 12;
                }
            }
        }
        let (p, left_share) = ex.refine_pupil((205.0, 200.0), 20.0, 347.0).expect("the other rays still fit it");
        assert!((p.cy - 200.0).abs() < 1.5 && (p.a - 20.0).abs() < 2.0, "{p:?}");
        assert!(left_share.is_nan() || left_share < EDGE_LEFT_SHARE, "no left ray reached only this frame's columns: {left_share}");
        ex.opf_x0 = 0;
        assert!(ex.refine_pupil((205.0, 200.0), 20.0, 347.0).is_some_and(|x| x.1 >= EDGE_LEFT_SHARE));
    }

    #[test]
    fn the_extended_search_finds_a_pupil_past_the_window_edge_and_measures_the_rest_at_x_min() {
        // The pupil spans x 138..182, all of it left of the window's edge at 186.
        let img = synthetic_eye(160.0, 200.0, 22.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let (f, p) = ex.extract(&img, 347.0, Some((165.0, 200.0)), Some(55.0), None);
        assert!(p.is_none() && !f.diag.ext_tried, "no extended search with find_x_min = x_min: {:?}", f.diag);
        // From 162: found (the blob cut by 162, its left edge on the rays pointing left)
        ex.search = Search::live_ext(186.0, 162.0, ExtCheck::ANY);
        let (f, p) = ex.extract(&img, 347.0, Some((165.0, 200.0)), Some(55.0), None);
        let p = p.expect("pupil");
        assert!((p.cx - 160.0).abs() < 1.5 && (p.a - 22.0).abs() < 1.5, "{p:?}");
        assert!(f.ok_pupil && f.diag.ext_tried && f.diag.extended && f.diag.x_min == 186.0, "{:?}", f.diag);
        // The lids and the box are measured as for the same pupil lost there: from x_min, not from 162
        let mut lost = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let (g, _) = lost.extract(&img, 347.0, None, Some(55.0), Some(&p));
        assert!(!g.ok_pupil && g.box_mean.is_finite());
        assert_eq!((f.box_mean, f.upper_skin_y, f.lower_y), (g.box_mean, g.upper_skin_y, g.lower_y));
        // Refused by the check (too big for the open pupil): not found, and measured where the last pupil was
        let check = ExtCheck { a: (30.0, 40.0), ..ExtCheck::ANY };
        ex.search = Search::live_ext(186.0, 162.0, check);
        let (f, p2) = ex.extract(&img, 347.0, Some((165.0, 200.0)), Some(55.0), Some(&p));
        assert!(p2.is_none() && !f.diag.extended && f.diag.ext_refused, "{:?}", f.diag);
        assert_eq!(f.box_mean, g.box_mean);
        // Off its track, or Valve says the eye is closing: not found either (no extended search at all for the latter)
        ex.search = Search::live_ext(186.0, 162.0, ExtCheck { near: Some((250.0, 200.0, 40.0)), ..ExtCheck::ANY });
        assert!(ex.extract(&img, 347.0, None, Some(55.0), None).1.is_none());
        ex.search = Search::live_ext(186.0, 162.0, ExtCheck { closing: true, ..ExtCheck::ANY });
        let (f, p2) = ex.extract(&img, 347.0, None, Some(55.0), None);
        assert!(p2.is_none() && !f.diag.ext_tried);
        // A pupil the window finds itself is the first pass's, as before
        let inside = synthetic_eye(250.0, 200.0, 22.0);
        ex.search = Search::live_ext(186.0, 162.0, ExtCheck::ANY);
        let (f, p) = ex.extract(&inside, 347.0, None, None, None);
        assert!(p.is_some() && !f.diag.ext_tried && !f.diag.extended);
        // The extended edge is never right of x_min, nor left of X_MIN_LO
        assert_eq!(Search::live_ext(186.0, 200.0, ExtCheck::ANY).find_x_min, 186.0);
        assert_eq!(Search::live_ext(110.0, 80.0, ExtCheck::ANY).find_x_min, X_MIN_LO);
    }

    /// Issue 52's picture: the eye at the small-x edge of the lit part, the pupil (9) in the dim part with its iris
    /// there only 10 levels brighter (`iris` 19), dark shading (8) further out, and the sclera and skin bright from
    /// x 230 on.
    fn dim_side_eye(px: f64, py: f64, pr: f64, iris: u8) -> Vec<u8> {
        let mut img = vec![0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - px).hypot(y as f64 - py);
                let lit = x >= 230;
                let mut v = if x < 150 { 8.0 } else if lit { 130.0 } else { 28.0 };
                if d < 50.0 {
                    v = if lit { 60.0 } else { f64::from(iris) };
                }
                if d < pr {
                    v = 9.0;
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
    fn the_dim_side_search_finds_a_pupil_in_the_dim_part_of_the_picture() {
        // The iris 4 levels brighter than the pupil, not issue 52's 10 (below): neither the fallback levels' blob nor
        // their ray step (9) separate the pupil from it, so only the dim side's levels find it
        let img = dim_side_eye(198.0, 200.0, 17.0, 13);
        let cm = column_means(&img);
        let levels = Levels::for_profile(&cm);
        let dim = levels.dim_side(&cm, 162.0, 206.0).expect("the dim side is much dimmer than the picture");
        assert!(dim.k < 0.2 + 1e-9 && dim.moved, "{dim:?} {levels:?}");
        // The usual passes: the pupil merges with the shaded iris and the shading
        let mut ex = Extractor { search: Search::live_ext(186.0, 162.0, ExtCheck::ANY), ..Extractor::default() };
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && f.diag.ext_tried && !f.diag.dim && f.diag.fallback_tried, "{:?}", f.diag);
        // Issue 52's own picture (the iris 10 levels brighter): without a dim-side search the fallback levels, run
        // after the extended search found nothing, take the pupil off the iris; with one, the dim side's pass finds it
        // first, as without the fallback (its pupil keeps its own box level and teaches no iris radius)
        let issue52 = dim_side_eye(198.0, 200.0, 17.0, 19);
        let mut ex19 = Extractor { search: Search::live_ext(186.0, 162.0, ExtCheck::ANY), ..Extractor::default() };
        let (f, p) = ex19.extract(&issue52, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!((p.cx - 198.0).abs() < 1.5 && (p.cy - 200.0).abs() < 1.5 && (p.a - 17.0).abs() < 1.5, "{p:?}");
        assert!(f.diag.fallback && !f.diag.dim && f.diag.ext_tried, "{:?}", f.diag);
        let cm19 = column_means(&issue52);
        let dim19 = Levels::for_profile(&cm19).dim_side(&cm19, 162.0, 206.0).expect("dim");
        ex19.search.dim = Some(DimSearch { x0: 162.0, levels: dim19, check: ExtCheck::ANY });
        let (f, p) = ex19.extract(&issue52, 347.0, None, None, None);
        assert!(p.is_some() && f.diag.dim && !f.diag.fallback && !f.diag.fallback_tried, "{:?}", f.diag);
        // With the dim side's levels: found, and only by that pass; the lids and the box still from x_min
        ex.search.dim = Some(DimSearch { x0: 162.0, levels: dim, check: ExtCheck::ANY });
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!((p.cx - 198.0).abs() < 1.5 && (p.cy - 200.0).abs() < 1.5 && (p.a - 17.0).abs() < 1.5, "{p:?}");
        assert!(f.ok_pupil && f.diag.dim && !f.diag.extended && f.diag.x_min == 186.0, "{:?}", f.diag);
        assert_eq!(ex.levels, Levels::AS_BUILT, "the levels go back after the pass");
        // Refused by its check, or Valve says the eye is closing: not found
        ex.search.dim = Some(DimSearch { x0: 162.0, levels: dim, check: ExtCheck { a: (30.0, 40.0), ..ExtCheck::ANY } });
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.diag.dim && f.diag.dim_refused, "{:?}", f.diag);
        ex.search.dim = Some(DimSearch { x0: 162.0, levels: dim, check: ExtCheck::ANY });
        ex.search.ext.closing = true;
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.diag.dim);
        // A pupil the usual passes find comes out exactly as without the dim-side search
        let inside = synthetic_eye(250.0, 200.0, 22.0);
        let mut a = Extractor { search: Search::live_ext(186.0, 162.0, ExtCheck::ANY), ..Extractor::default() };
        let mut b = Extractor { search: Search::live_ext(186.0, 162.0, ExtCheck::ANY), ..Extractor::default() };
        b.search.dim = Some(DimSearch { x0: 162.0, levels: dim, check: ExtCheck::ANY });
        let (fa, pa) = a.extract(&inside, 347.0, None, None, None);
        let (fb, pb) = b.extract(&inside, 347.0, None, None, None);
        assert!(pb.is_some() && !fb.diag.dim);
        assert_eq!(format!("{fa:?} {pa:?}"), format!("{fb:?} {pb:?}"));
        // The picture's own levels where the part around the edge is as bright as the rest: no dim-side search
        let even = synthetic_eye(250.0, 200.0, 22.0);
        let cm = column_means(&even);
        assert_eq!(Levels::for_profile(&cm).dim_side(&cm, 162.0, 206.0), None);
    }

    /// The pupil (24) turned toward the temple: shading (8) from the window's edge to x 215, the iris (radius 45) 10
    /// levels brighter than the pupil (34) on its small-x half and bright (90) on the other half, skin (150) beyond; a
    /// dark channel (28) 9 px wide across the temporal half of the iris joins the pupil to the shading.
    fn temple_eye(px: f64, py: f64, pr: f64) -> Vec<u8> {
        let mut img = vec![0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - px).hypot(y as f64 - py);
                let mut v = if x < 215 { 8.0 } else { 150.0 };
                if d < 45.0 {
                    v = if (x as f64) < px { 34.0 } else { 90.0 };
                    if (y as f64 - py).abs() < 5.0 && (x as f64) < px {
                        v = 28.0;
                    }
                }
                if d < pr {
                    v = 24.0;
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
    fn the_fallback_levels_find_a_pupil_the_usual_ones_merge_with_the_shading() {
        let img = temple_eye(250.0, 200.0, 20.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        // The usual levels (22, 30, 40 on this picture): the shading alone, then the shading joined by the channel and
        // the pupil (a blob from the window's top to its bottom), then by the temporal iris as well; the fallback's 26
        // is under the channel, and the temporal iris is 10 brighter than the pupil, enough for its ray step (9) but
        // not for the usual one (14)
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!((p.cx - 250.0).abs() < 1.5 && (p.cy - 200.0).abs() < 1.5 && (p.a - 20.0).abs() < 2.0, "{p:?}");
        assert!(p.vis > 0.8, "the temporal rays count: {p:?}");
        assert!(f.ok_pupil && f.diag.fallback && !f.diag.extended && !f.diag.dim, "{:?}", f.diag);
        assert!(f.diag.rejected & (REJ_TOP | REJ_BOTTOM) != 0 && f.diag.candidates == 0, "{:?}", f.diag);
        // Whole (WHOLE_PUPIL_VIS): for the gaze as well, with its outline
        assert!(!f.diag.fallback_partial && f.gaze_pupil() && f.outline_vis.is_finite(), "{:?}", f.diag);
        // Refused by the extended search's check (too small for the open pupil: a lash shadow, a crease): not found
        ex.search = Search::live_ext(186.0, 186.0, ExtCheck { a: (30.0, 40.0), ..ExtCheck::ANY });
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.ok_pupil && !f.diag.fallback && f.diag.fallback_tried, "{:?}", f.diag);
        // Not on the prototype's rules either: they keep the usual levels
        ex.search = Search::LEGACY;
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.diag.fallback && !f.diag.fallback_tried, "{:?}", f.diag);
        // Nor with the fallback left out for this frame (the live engine's call: Search::fallback)
        ex.search = Search { fallback: false, ..Search::live(186.0) };
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && !f.diag.fallback && !f.diag.fallback_tried, "{:?}", f.diag);
        // A pupil the usual levels find is theirs, as before
        ex.search = Search::live(186.0);
        let (f, p) = ex.extract(&synthetic_eye(250.0, 200.0, 22.0), 347.0, None, None, None);
        assert!(p.is_some() && !f.diag.fallback && !f.diag.fallback_tried, "{:?}", f.diag);
        // Nothing there (skin): no pupil from the fallback either
        let (f, p) = ex.extract(&vec![120u8; W * H], 347.0, None, None, None);
        assert!(p.is_none() && !f.diag.fallback && f.diag.fallback_tried, "{:?}", f.diag);
    }

    #[test]
    fn the_fallback_ray_step_takes_the_rays_toward_an_iris_only_11_levels_brighter() {
        // A pupil (24, radius 20) at (250, 200), its iris (radius 45) 35 on the small-x half and 90 on the other.
        let mut ex = Extractor { opf: vec![150; W * H], opf_x0: 0, ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                ex.opf[y * W + x] = if d < 20.0 { 24 } else if d < 45.0 { if x < 250 { 35 } else { 90 } } else { 150 };
            }
        }
        let (usual, _) = ex.refine_pupil_at((250.0, 200.0), 20.0, 347.0, RAY_STEP).expect("the nasal rays");
        let (fallback, _) = ex.refine_pupil_at((250.0, 200.0), 20.0, 347.0, FALLBACK_RAY_STEP).expect("all rays");
        assert!(usual.vis < 0.6 && fallback.vis > 0.95, "{usual:?} {fallback:?}");
        assert!((fallback.cx - 250.0).abs() < 1.0 && (fallback.cy - 200.0).abs() < 1.0, "{fallback:?}");
        assert!((fallback.a - 20.0).abs() < 1.0 && (fallback.b - 20.0).abs() < 1.0, "{fallback:?}");
        // The outline is measured at the same step: the whole round rim, as the pupil's own fit
        let (o, share) = fallback.outline.expect("outline");
        assert!(share > 0.95 && (o.a / 2.0 - 20.0).abs() < 1.0 && (o.b / 2.0 - 20.0).abs() < 1.0, "{o:?} {share}");
    }

    /// A pupil (grey `pupil`, radius `pr`) at (px, py) with a darker core (16, radius `core`) and an iris (radius
    /// 2.25 `pr`) of grey `iris(phi, d)`: `phi` the angle in degrees from the x axis toward small x (the temporal
    /// side), `d` the distance from the centre in pupil radii. Skin (150) outside the iris, the lens edge at x 350.
    fn eye(px: f64, py: f64, pr: f64, (pupil, core): (u8, f64), iris: impl Fn(f64, f64) -> u8) -> Vec<u8> {
        let mut img = vec![150u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let (dx, dy) = (x as f64 - px, y as f64 - py);
                let d = dx.hypot(dy);
                let mut v = 150;
                if d < 2.25 * pr {
                    v = iris(dy.abs().atan2(-dx).to_degrees(), d / pr);
                }
                if d < pr {
                    v = if d < core { 16 } else { pupil };
                }
                if x >= 350 {
                    v = 4;
                }
                img[y * W + x] = v;
            }
        }
        img
    }

    /// `eye` with the pupil 24 (a core of radius 11, 16, keeps the window's dark level there when the pupil is 30 or
    /// more: the rays' inside starts beyond it), the iris `iris` within `half` degrees of the x axis and 90 beyond.
    fn core_eye(px: f64, py: f64, pr: f64, iris: u8, half: f64) -> Vec<u8> {
        eye(px, py, pr, (24, 11.0), |phi, _| if phi < half { iris } else { 90 })
    }

    /// The pupil of the usual levels on a picture (`extract` fills the opened and smoothed one first).
    fn usual(ex: &mut Extractor, img: &[u8]) -> Option<Pupil> {
        ex.extract(img, 347.0, None, None, None);
        let mut d = Diag::default();
        ex.find_pupil_blob(186.0, 347.0, None, &mut d);
        ex.refine_candidates(347.0, None, None, &mut d)
    }

    #[test]
    fn a_partial_pupil_of_the_usual_levels_is_replaced_by_the_fallbacks_whole_one() {
        // The window's dark level is the core's, so the usual levels' first threshold (core + 14) takes the pupil
        // alone, but its temporal iris, 35, is only 11 brighter than it: the rays toward it stop at the usual step
        // (14) and the fit is the nasal half's arc. The fallback's step (9) sees the whole circle, at each of its
        // levels (core + 18, + 16, + 10: none of them reaches the iris).
        let img = core_eye(250.0, 200.0, 30.0, 35, 90.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!(f.ok_pupil && f.diag.fallback && !f.diag.fallback_partial, "{:?}", f.diag);
        assert!(p.vis >= WHOLE_PUPIL_VIS, "{p:?}");
        assert!((p.cx - 250.0).abs() < 1.0 && (p.cy - 200.0).abs() < 1.0 && (p.a - 30.0).abs() < 1.0, "{p:?}");
        let u = usual(&mut ex, &img).expect("the nasal half");
        assert!(u.vis < PARTIAL_PUPIL_VIS, "{u:?}");
        // A whole one of the fallback levels that the extended search's check refuses (too small for the open pupil)
        // leaves the partial one of the usual levels where it was, and so do the prototype's rules
        ex.search = Search::live_ext(186.0, 186.0, ExtCheck { a: (40.0, 50.0), ..ExtCheck::ANY });
        let (f, q) = ex.extract(&img, 347.0, None, None, None);
        assert!(!f.diag.fallback && q.is_some_and(|q| q.vis < PARTIAL_PUPIL_VIS), "{:?}", f.diag);
        assert!(f.gaze_pupil(), "a pupil of the usual levels is the gaze's, partial or not");
        ex.search = Search::LEGACY;
        let (f, q) = ex.extract(&img, 347.0, None, None, None);
        assert!(!f.diag.fallback && q.is_some_and(|q| q.vis < PARTIAL_PUPIL_VIS), "{:?}", f.diag);
        // The shading only within 20 deg of the x axis: 7 of the 64 rays miss the edge, 0.89, not partial though not
        // whole either. The fallback would find the whole circle (its step takes those rays), but does not run, unless
        // the last frame's pupil was the fallback's (STICKY_PUPIL_VIS).
        ex.search = Search::live(186.0);
        let band = core_eye(250.0, 200.0, 30.0, 35, 20.0);
        let u = usual(&mut ex, &band).expect("57 rays");
        assert!((PARTIAL_PUPIL_VIS..WHOLE_PUPIL_VIS).contains(&u.vis), "{u:?}");
        let (f, q) = ex.extract(&band, 347.0, None, None, None);
        assert!(!f.diag.fallback && q.is_some_and(|q| q.vis == u.vis && q.a == u.a), "{:?} {q:?}", f.diag);
        ex.fb_level = FALLBACK_BLOB_LEVELS[0];
        let (f, q) = ex.extract(&band, 347.0, None, None, None);
        assert!(f.diag.fallback && q.is_some_and(|q| q.vis >= WHOLE_PUPIL_VIS), "{:?} {q:?}", f.diag);
        let (w, _) = ex.refine_pupil_at((250.0, 200.0), 30.0, 347.0, FALLBACK_RAY_STEP).expect("all rays");
        assert!(w.vis >= WHOLE_PUPIL_VIS, "{w:?}");
        // The same pupil with its iris 36 brighter on the temporal side is whole at the usual step: theirs, as before
        let (f, p) = ex.extract(&core_eye(250.0, 200.0, 30.0, 60, 90.0), 347.0, None, None, None);
        assert!(!f.diag.fallback && p.is_some_and(|p| p.vis >= WHOLE_PUPIL_VIS), "{:?}", f.diag);
    }

    #[test]
    fn a_sparse_pupil_of_the_usual_levels_is_replaced_by_the_best_the_fallback_has() {
        // A big pupil (24, radius 36; its core of radius 11 keeps the window's dark level at 16 and the usual levels'
        // first threshold at 30) whose temporal iris is in three parts. Within 40 deg of the x axis a bright band 13 px
        // wide (as thin as the 9 px opening lets through) and 31 beyond it, only 7 brighter than the pupil: the ring
        // the rays compare with the pupil is mostly that dark, so no ray sees the edge at either step. From there to
        // 110 deg 35, 11 brighter: the fallback's step (9) sees the edge, the usual (14) does not. Nasal of that 90.
        // So the usual levels get the nasal arc (25 of the 64 rays, a fit 49 px long), the fallback levels that and the
        // second part's (49 rays): a pupil that is not whole.
        let wedge = |flat: f64, rim: f64| {
            eye(270.0, 200.0, 36.0, (24, 11.0), move |phi, d| {
                if phi < flat { if d < 1.36 { 60 } else { 31 } } else if phi < rim { 35 } else { 90 }
            })
        };
        let img = wedge(40.0, 110.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let u = usual(&mut ex, &img).expect("the nasal arc");
        assert!(u.vis < SPARSE_PUPIL_VIS, "{u:?}");
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("pupil");
        assert!(f.diag.fallback && (SPARSE_PUPIL_VIS..WHOLE_PUPIL_VIS).contains(&p.vis), "{:?} {p:?}", f.diag);
        assert!((p.cx - 270.0).abs() < 2.0 && (p.cy - 200.0).abs() < 2.0 && (p.a - 36.0).abs() < 2.0, "{p:?}");
        assert!(p.vis > u.vis && (p.a - 36.0).abs() < (u.a - 36.0).abs(), "{p:?} {u:?}");
        // It stands in for a pupil the usual levels found (sparse, but the gaze's then): not a partial one, for the
        // gaze too, wherever the last pupil was (Search::partial_near is for pupils where no pass found one)
        assert!(f.ok_pupil && !f.diag.fallback_partial && f.gaze_pupil(), "{:?}", f.diag);
        let far = Search { partial_near: Some((f64::NAN, f64::NAN, 40.0)), ..Search::live(186.0) };
        let (f, q) = Extractor { search: far, ..Extractor::default() }.extract(&img, 347.0, None, None, None);
        assert!(f.diag.fallback && q.is_some_and(|q| q.vis == p.vis && q.a == p.a), "{:?}", f.diag);
        // The spare keeps the fallback's best from its floor on only: 0.8 is above the 49 rays of 64 it has (at the
        // level that gave it: the others merge with the bands, or reach fewer rays)
        let mut d = Diag::default();
        assert!(FALLBACK_BLOB_LEVELS.contains(&ex.fb_level), "{}", ex.fb_level);
        let level = ex.fb_level;
        ex.find_pupil_blob_at(186.0, 347.0, None, &mut d, &[level], None);
        let check = ExtCheck { min_vis: WHOLE_PUPIL_VIS, min_ba: 0.0, ..ExtCheck::ANY };
        let zone = Some((f64::INFINITY, check));
        let mut spare = Spare { floor: 0.8, level, best: None };
        let q = ex.refine_candidates_with(347.0, None, zone, FALLBACK_RAY_STEP, &mut d, Some(&mut spare));
        assert!(q.is_none() && spare.best.is_none(), "{q:?} {:?}", spare.best);
        spare.floor = SPARSE_PUPIL_VIS;
        let q = ex.refine_candidates_with(347.0, None, zone, FALLBACK_RAY_STEP, &mut d, Some(&mut spare));
        let kept = spare.best.is_some_and(|(s, _, l)| s.vis == p.vis && s.a == p.a && l == level);
        assert!(q.is_none() && kept, "{q:?} {:?}", spare.best);
        // A usual pupil that reached SPARSE_PUPIL_VIS (a partial one: with the nasal part from 80 deg it has 0.58) is
        // only replaced by a whole one, and the fallback's best is only a sparse one
        let band = wedge(40.0, 80.0);
        let u = usual(&mut ex, &band).expect("most of the nasal rays");
        assert!((SPARSE_PUPIL_VIS..PARTIAL_PUPIL_VIS).contains(&u.vis), "{u:?}");
        let (f, q) = ex.extract(&band, 347.0, None, None, None);
        assert!(!f.diag.fallback && q.is_some_and(|q| q.vis == u.vis && q.a == u.a), "{:?} {q:?}", f.diag);
        // A fallback pupil that the extended search's check refuses (too big for the open pupil) leaves the usual
        // one, as do the prototype's rules
        ex.search = Search::live_ext(186.0, 186.0, ExtCheck { a: (10.0, 20.0), ..ExtCheck::ANY });
        let (f, q) = ex.extract(&img, 347.0, None, None, None);
        assert!(!f.diag.fallback && q.is_some_and(|q| q.vis < SPARSE_PUPIL_VIS), "{:?}", f.diag);
        ex.search = Search::LEGACY;
        let (f, q) = ex.extract(&img, 347.0, None, None, None);
        assert!(!f.diag.fallback && q.is_some_and(|q| q.vis < SPARSE_PUPIL_VIS), "{:?}", f.diag);
    }

    #[test]
    fn the_fallback_level_that_gave_the_last_pupil_is_tried_first() {
        // The last level first, the others as they are; none of the set's (a last pupil that was not the fallback's:
        // NaN) leaves them as they are
        assert_eq!(fallback_levels(f64::NAN), FALLBACK_BLOB_LEVELS);
        assert_eq!(fallback_levels(1.0), FALLBACK_BLOB_LEVELS);
        for (i, &last) in FALLBACK_BLOB_LEVELS.iter().enumerate() {
            let rest = FALLBACK_BLOB_LEVELS.iter().enumerate().filter(|&(j, _)| j != i).map(|(_, &l)| l);
            let order = fallback_levels(last);
            assert!(order[0] == last && order[1..].iter().copied().eq(rest), "{last}: {order:?}");
        }
        // On a frame: a partial pupil of the usual levels is replaced by a whole one of the first fallback level, which
        // the extractor keeps; started from each level in turn (they all have the whole pupil here) it keeps that one
        let img = core_eye(250.0, 200.0, 30.0, 35, 90.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_some() && f.diag.fallback, "{:?}", f.diag);
        assert_eq!(ex.fb_level, FALLBACK_BLOB_LEVELS[0]);
        let mut kept = 0;
        for last in FALLBACK_BLOB_LEVELS {
            ex.fb_level = last;
            let (f, p) = ex.extract(&img, 347.0, None, None, None);
            assert!(p.is_some() && f.diag.fallback, "{:?}", f.diag);
            kept += (ex.fb_level == last) as usize;
        }
        assert_eq!(kept, FALLBACK_BLOB_LEVELS.len());
        // It forgets the level on a frame whose pupil is the usual levels', on one without a pupil, and on one the
        // fallback was left out of
        let (f, p) = ex.extract(&core_eye(250.0, 200.0, 30.0, 60, 90.0), 347.0, None, None, None);
        assert!(p.is_some() && !f.diag.fallback && ex.fb_level.is_nan(), "{:?} {}", f.diag, ex.fb_level);
        ex.extract(&img, 347.0, None, None, None);
        assert!(!ex.fb_level.is_nan());
        let (_, p) = ex.extract(&vec![120u8; W * H], 347.0, None, None, None);
        assert!(p.is_none() && ex.fb_level.is_nan(), "{}", ex.fb_level);
        ex.extract(&img, 347.0, None, None, None);
        ex.search.fallback = false;
        let (f, _) = ex.extract(&img, 347.0, None, None, None);
        assert!(!f.diag.fallback_tried && ex.fb_level.is_nan(), "{:?} {}", f.diag, ex.fb_level);
    }

    /// `temple_eye` with a lid (26, 2 over the pupil) over everything above 8 px over the pupil's centre within the
    /// iris: only the fallback's first level (+18) gives a blob, the lower part of the pupil, and its rays upward find no
    /// edge at any step.
    fn lidded_temple_eye(px: f64, py: f64, pr: f64) -> Vec<u8> {
        let mut img = temple_eye(px, py, pr);
        for y in 0..H {
            for x in 0..W {
                if (x as f64 - px).hypot(y as f64 - py) < 45.0 && (y as f64) < py - 8.0 {
                    img[y * W + x] = 26;
                }
            }
        }
        img
    }

    #[test]
    fn a_pupil_only_the_fallback_sees_part_of_is_for_the_lids_and_only_near_the_last_pupil() {
        let img = lidded_temple_eye(250.0, 200.0, 20.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        let p = p.expect("the lower part of the pupil");
        assert!((p.cx - 250.0).abs() < 6.0 && (p.cy - 200.0).abs() < 6.0, "{p:?}");
        assert!(p.vis < WHOLE_PUPIL_VIS && f.ok_pupil && f.diag.fallback && f.diag.fallback_partial, "{p:?} {:?}", f.diag);
        assert!(!f.gaze_pupil(), "no pupil for the gaze");
        // Taken only near the last pupil that was not one; further off, or with none known, no pupil
        for (near, taken) in [((252.0, 203.0), true), ((320.0, 200.0), false), ((f64::NAN, f64::NAN), false)] {
            let search = Search { partial_near: Some((near.0, near.1, 40.0)), ..Search::live(186.0) };
            let mut e2 = Extractor { search, ..Extractor::default() };
            let (f, q) = e2.extract(&img, 347.0, None, None, None);
            assert_eq!((q.is_some(), f.ok_pupil, f.diag.fallback_partial), (taken, taken, taken), "{near:?} {:?}", f.diag);
            assert!(f.diag.fallback_tried && (taken || e2.fb_level.is_nan()), "{near:?}");
        }
    }

    #[test]
    fn a_pupil_shaded_on_the_temporal_side_keeps_its_top_rays() {
        // A pupil (24, radius 20) at (250, 200) in an iris (90, radius 45) that is only 35, 11 levels above the pupil,
        // further than 18 px toward small x: the rays toward the temporal side miss the edge (a step under RAY_STEP),
        // the top ones reach it.
        let eye = |shade: &dyn Fn(f64, f64) -> bool| {
            let mut ex = Extractor { opf: vec![150; W * H], opf_x0: 0, ..Extractor::default() };
            for y in 0..H {
                for x in 0..W {
                    let (dx, dy) = (x as f64 - 250.0, y as f64 - 200.0);
                    let d = dx.hypot(dy);
                    let iris = if shade(dx, dy) { 35 } else { 90 };
                    ex.opf[y * W + x] = if d < 20.0 { 24 } else if d < 45.0 { iris } else { 150 };
                }
            }
            ex.refine_pupil((250.0, 200.0), 20.0, 347.0).expect("the other rays").0
        };
        let p = eye(&|dx, _| dx < -18.0);
        assert!(p.vis < UPPER_WHOLE_VIS && p.top_vis >= UPPER_WHOLE_VIS, "{p:?}");
        // The same shading above the pupil (small y) takes the top rays.
        let p = eye(&|_, dy| dy < -18.0);
        assert!(p.top_vis < UPPER_WHOLE_VIS, "{p:?}");
        // Only a few of the top rays measured (the columns left of x 252 are not this frame's, as for a blob the
        // window's left edge cuts): no share at all, and so never whole by it
        let mut ex = Extractor { opf: vec![150; W * H], opf_x0: 0, ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                let (dx, dy) = ((x as f64 - 250.0), (y as f64 - 200.0));
                let d = dx.hypot(dy);
                ex.opf[y * W + x] = if d < 20.0 { 24 } else if d < 45.0 { if dx < -18.0 { 35 } else { 90 } } else { 150 };
            }
        }
        ex.opf_x0 = 252;
        let (p, _) = ex.refine_pupil((250.0, 200.0), 20.0, 347.0).expect("the right half's rays");
        assert!(p.top_vis.is_nan(), "{p:?}");
    }

    #[test]
    fn the_fallback_takes_the_usual_search_s_dark_level() {
        // The same window, so the same dark level: given, or worked out again, the blobs come out the same
        let img = core_eye(250.0, 200.0, 30.0, 35, 90.0);
        let mut ex = Extractor { search: Search::live(186.0), ..Extractor::default() };
        ex.extract(&img, 347.0, None, None, None);
        let prev = Some((250.0, 200.0));
        let mut d = Diag::default();
        ex.find_pupil_blob(186.0, 347.0, prev, &mut d);
        let lo = d.lo;
        let mut a = Diag::default();
        ex.find_pupil_blob_at(186.0, 347.0, prev, &mut a, &[FALLBACK_BLOB_LEVELS[0]], None);
        let worked_out = ex.cands.iter().map(|c| (c.c, c.r)).collect::<Vec<_>>();
        let mut b = Diag::default();
        ex.find_pupil_blob_at(186.0, 347.0, prev, &mut b, &[FALLBACK_BLOB_LEVELS[0]], Some(lo));
        let given = ex.cands.iter().map(|c| (c.c, c.r)).collect::<Vec<_>>();
        assert!(!given.is_empty() && format!("{worked_out:?}") == format!("{given:?}"), "{worked_out:?} {given:?}");
        assert_eq!((a.lo, b.lo), (lo, lo));
    }

    #[test]
    fn a_fit_beyond_the_rays_reach_is_refused_by_the_live_rules() {
        // A dark ellipse (12) of semi-axes 26 and 12, the long one along x, at (250, 200) on skin, and a blob of radius
        // 10 in its middle: the rays toward the top and bottom reach its edge within 1.9 r0 = 19 px, those along the
        // long axis do not.
        let mut ex = Extractor { opf: vec![120; W * H], opf_x0: 0, search: Search::LEGACY, ..Extractor::default() };
        for y in 0..H {
            for x in 0..W {
                if ((x as f64 - 250.0) / 26.0).powi(2) + ((y as f64 - 200.0) / 12.0).powi(2) < 1.0 {
                    ex.opf[y * W + x] = 12;
                }
            }
        }
        // The prototype's rules take the ellipse the two arcs give (2.7 r0), the live ones refuse a semi-axis beyond
        // 1.9 r0
        let (p, _) = ex.refine_pupil((250.0, 200.0), 10.0, 347.0).expect("the prototype fits the arcs");
        assert!(p.a > RAY_REACH * 10.0 && (p.a - 26.0).abs() < 2.0 && (p.b - 12.0).abs() < 1.5, "{p:?}");
        ex.search = Search::live(186.0);
        assert!(ex.refine_pupil((250.0, 200.0), 10.0, 347.0).is_none());
        // A blob of the ellipse's own size (r0 = sqrt(26 * 12), 17.7): found, as before
        let (p, _) = ex.refine_pupil((250.0, 200.0), 17.7, 347.0).expect("the whole ellipse");
        assert!((p.a - 26.0).abs() < 1.5 && (p.b - 12.0).abs() < 1.5, "{p:?}");
    }

    #[test]
    fn the_extended_search_leaves_the_first_pass_as_it_was() {
        // Shading left of 186 with a bulge into the window, and a pupil the first pass finds: the same pupil and the same
        // features whether the extended search is on or not (it only runs when the first pass finds nothing).
        let mut img = synthetic_eye(275.0, 195.0, 22.0);
        shade(&mut img);
        let mut a = Extractor { search: Search::live(186.0), ..Extractor::default() };
        let mut b = Extractor { search: Search::live_ext(186.0, 162.0, ExtCheck::ANY), ..Extractor::default() };
        let (fa, pa) = a.extract(&img, 347.0, None, None, None);
        let (fb, pb) = b.extract(&img, 347.0, None, None, None);
        assert_eq!(format!("{fa:?} {pa:?}"), format!("{fb:?} {pb:?}"));
        // The shading alone is not a pupil for the extended search either
        let mut img = vec![120u8; W * H];
        for v in img.iter_mut().skip(350).step_by(W) {
            *v = 4;
        }
        shade(&mut img);
        let (f, p) = b.extract(&img, 347.0, None, None, None);
        assert!(p.is_none() && f.diag.ext_tried && !f.diag.extended, "{:?}", f.diag);
    }

    #[test]
    fn the_search_window_follows_the_temporal_shading() {
        let profile = |end: usize| (0..W).map(|x| if x < end { 8.0 } else { 80.0 }).collect::<Vec<f64>>();
        assert_eq!(search_x_min(&profile(198)), X_MIN, "the developer's recordings: the prototype's edge");
        assert_eq!(search_x_min(&profile(150)), 140.0);
        assert_eq!(search_x_min(&profile(40)), X_MIN_LO);
        assert_eq!(search_x_min(&vec![10.0; W]), X_MIN, "no bright columns: the prototype's edge");
        assert_eq!(search_x_min(&profile(230)), X_MIN, "shading past the prototype's edge: it stays");
        // Lit skin at x 60..100 with shading between it and the iris: the shading's end counts.
        let mut beyond = profile(150);
        beyond[60..100].fill(90.0);
        assert_eq!(search_x_min(&beyond), 140.0);
        assert_eq!(Search::live(20.0).x_min, X_MIN_LO);
        // Where each came from (the drift log)
        assert_eq!(search_x_min_from(&profile(198)), (X_MIN, XMinFrom::Fixed));
        assert_eq!(search_x_min_from(&profile(196)), (X_MIN, XMinFrom::Shade));
        assert_eq!(search_x_min_from(&profile(150)), (140.0, XMinFrom::Shade));
        assert_eq!(search_x_min_from(&profile(40)), (X_MIN_LO, XMinFrom::Floor));
        assert_eq!(search_x_min_from(&profile(230)), (X_MIN, XMinFrom::Fixed));
        // A pupil left of the prototype's window is found with the window moved left.
        let mut img = synthetic_eye(170.0, 200.0, 24.0);
        for y in 0..H {
            for x in 0..100 {
                img[y * W + x] = 8;
            }
        }
        let mut ex = Extractor { search: Search::live(search_x_min(&column_means(&img))), ..Extractor::default() };
        assert!(ex.search.x_min < 120.0, "{:?}", ex.search);
        let (f, p) = ex.extract(&img, 347.0, None, None, None);
        assert!(p.is_some_and(|p| (p.cx - 170.0).abs() < 1.5), "{p:?}");
        assert!(f.upper_skin_y.is_finite() && f.box_mean.is_finite(), "{f:?}");
    }

    /// `img` with every grey level times `g` (a dimmer camera picture), rounded.
    fn dimmed(img: &[u8], g: f64) -> Vec<u8> {
        img.iter().map(|&v| (v as f64 * g).round() as u8).collect()
    }

    #[test]
    fn the_levels_stay_as_built_at_full_brightness() {
        // The developer's recordings: black vignette and lens band ~4.3, sclera and skin 150..180 around the iris.
        let mut cm = vec![4.3; W];
        cm[150..200].iter_mut().enumerate().for_each(|(i, v)| *v = 4.3 + 3.0 * i as f64);
        cm[200..330].fill(165.0);
        cm[330..347].fill(100.0);
        assert_eq!(Levels::from_profile(&cm), Levels::AS_BUILT);
        assert_eq!((Levels::AS_BUILT.level(40.0), Levels::AS_BUILT.step(14.0)), (40.0, 14.0));
        // Half as bright: every step about halves (this profile spans a little less than the typical one), every level
        // moves toward the black with it.
        let half: Vec<f64> = cm.iter().map(|v| v * 0.5).collect();
        let lv = Levels::from_profile(&half);
        assert!(lv.moved && (lv.k - 0.484).abs() < 0.001, "{lv:?}");
        assert!((lv.level(40.0) - (2.15 + lv.k * 36.0)).abs() < 1e-9 && (lv.step(14.0) - 14.0 * lv.k).abs() < 1e-9);
        // Between dim and full brightness the factor goes over to 1 without a jump.
        let at = |b: f64| Levels::from_profile(&cm.iter().map(|&v| if v > 100.0 { b } else { v }).collect::<Vec<_>>());
        assert_eq!(at(141.0), Levels::AS_BUILT);
        assert!(at(140.2).k > 0.995 && (at(120.3).k - 116.0 / 166.0).abs() < 1e-9 && at(130.0).k > at(120.3).k);
        // Ratios of levels (the iris box against the open eye's) are taken back at full brightness.
        assert!((lv.unlevel(lv.level(57.0)) - 57.0).abs() < 1e-9 && Levels::AS_BUILT.unlevel(57.0) == 57.0);
        // A lifted black (haze) moves the levels up even at full contrast, and a squeezed span scales the steps.
        let hazy: Vec<f64> = cm.iter().map(|v| v + 30.0).collect();
        let lv = Levels::from_profile(&hazy);
        assert!(lv.moved && lv.k == 1.0 && (lv.level(25.0) - 55.3).abs() < 1e-9, "{lv:?}");
        let hazy: Vec<f64> = cm.iter().map(|v| 0.5 * v + 40.0).collect();
        let lv = Levels::from_profile(&hazy);
        assert!(lv.moved && (lv.k - 0.484).abs() < 0.001 && (lv.dark - 42.15).abs() < 1e-9, "{lv:?}");
    }

    #[test]
    fn a_glare_band_ends_the_picture_and_is_no_measure_of_brightness() {
        // A saturated band over the nasal quarter (x 300..388; the lens's dark rim beyond stays), with a soft edge.
        let band = |img: &mut Vec<u8>| {
            for y in 0..H {
                for x in 296..388 {
                    let w = ((x as f64 - 296.0) / 8.0).min(1.0);
                    let v = &mut img[y * W + x];
                    *v = (*v as f64 * (1.0 - w) + 255.0 * w).round() as u8;
                }
            }
        };
        let img = synthetic_eye(250.0, 200.0, 25.0);
        assert!(glare_columns(&column_means(&img)).iter().all(|&g| !g), "no band: nothing changes");
        let mut glared = img.clone();
        band(&mut glared);
        assert_eq!(glare_edge(&column_means(&img)), None);
        let xmax = glare_edge(&column_means(&glared)).expect("glare");
        assert!((280.0..296.0).contains(&xmax), "the picture ends before the glare, not past it at the rim: {xmax}");
        assert!(occluder_x(&column_means(&glared)) > 380.0, "the lens rim past the glare");
        // Dim and glared: the factor is the dim picture's, not the glare's.
        let mut dim = dimmed(&img, 0.5);
        let k = Levels::from_profile(&column_means(&dim)).k;
        band(&mut dim);
        let cm = column_means(&dim);
        assert!(!Levels::from_profile(&cm).moved, "the glare reads as full brightness");
        let lv = Levels::from_profile_without(&cm, &glare_columns(&cm));
        assert!(lv.moved && (lv.k - k).abs() < 0.05, "{lv:?} vs {k}");
        // A dim profile with a glare band past the iris: the window follows the shading as without the band (the
        // glare is no measure of the brightness here either).
        let dim_profile = |band: bool| {
            (0..W).map(|x| if band && x >= 300 { 255.0 } else if x < 150 { 3.2 } else { 32.0 }).collect::<Vec<f64>>()
        };
        assert_eq!(search_x_min_from(&dim_profile(false)), (140.0, XMinFrom::Shade));
        assert_eq!(glare_end(&dim_profile(true)), Some(289.0));
        assert_eq!(search_x_min_from(&dim_profile(true)), (140.0, XMinFrom::Shade));
        // A temporal band next to the bright region is not part of it: the search window stops at its soft edge.
        let profile = (0..W).map(|x| if x < 12 { 5.0 } else if x < 150 { 255.0 } else { 80.0 });
        assert_eq!(search_x_min_from(&profile.collect::<Vec<f64>>()), (148.0, XMinFrom::Shade));
    }

    #[test]
    fn a_dimmer_picture_keeps_the_lens_edge_and_the_search_window() {
        let img = synthetic_eye(250.0, 200.0, 25.0);
        assert_eq!(occluder_x(&column_means(&dimmed(&img, 0.4))), occluder_x(&column_means(&img)));
        // The shading's end at x = 150 (x_min 140) still counts at 0.4 x the brightness (columns 3 and 32: the fixed
        // level 40 would put the whole picture in the shading).
        let profile = |end: usize, g: f64| (0..W).map(|x| g * if x < end { 8.0 } else { 80.0 }).collect::<Vec<f64>>();
        assert_eq!(search_x_min(&profile(150, 1.0)), 140.0);
        assert_eq!(search_x_min(&profile(150, 0.4)), 140.0);
        assert_eq!(search_x_min_from(&profile(198, 0.4)), (X_MIN, XMinFrom::Fixed));
        // A lens band lifted by haze is still the lens band.
        let hazy: Vec<u8> = img.iter().map(|&v| (v as f64 * 0.6 + 40.0) as u8).collect();
        assert_eq!(occluder_x(&column_means(&hazy)), occluder_x(&column_means(&img)));
    }

    #[test]
    fn a_dimmer_picture_keeps_the_pupil_apart_from_the_dark_ring_around_it() {
        // A pupil (radius 20, level 12) in a darker ring (to radius 34, level 32: lashes' shade, a dark iris rim)
        // inside the iris (70). The threshold steps above the window's dark level keep the ring out at full
        // brightness; at half the brightness the ring is 16, under the darkest level + 14, and the "pupil" grows to
        // the ring.
        let mut img = synthetic_eye(250.0, 200.0, 20.0);
        for y in 0..H {
            for x in 0..W {
                let d = (x as f64 - 250.0).hypot(y as f64 - 200.0);
                if (20.0..34.0).contains(&d) {
                    img[y * W + x] = 32;
                }
            }
        }
        let find = |img: &[u8], levels: Levels| {
            let mut ex = Extractor { levels, ..Extractor::default() };
            ex.extract(img, 347.0, None, None, None).1.expect("pupil")
        };
        let p = find(&img, Levels::AS_BUILT);
        assert!((p.a - 20.0).abs() < 1.5, "{p:?}");
        let dim = dimmed(&img, 0.5);
        assert!(find(&dim, Levels::AS_BUILT).a > 28.0, "the fixed steps take the ring in");
        let p = find(&dim, Levels::from_profile(&column_means(&dim)));
        assert!((p.a - 20.0).abs() < 1.5 && (p.cx - 250.0).abs() < 1.0 && (p.cy - 200.0).abs() < 1.0, "{p:?}");
    }
}

/// Stage timings on real frames: `EYECAM_SESSION=dir cargo test --release -- --ignored bench_stages --nocapture`.
#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore]
    fn bench_stages() {
        let s = crate::replay::Session::open(std::path::Path::new(&std::env::var("EYECAM_SESSION").unwrap()), false).unwrap();
        let mut img = vec![0u8; W * H];
        let mut ex = Extractor::default();
        let n = 300;
        let mut t = [0f64; 5];
        let mut prev = None;
        let mut prev_p: Option<Pupil> = None;
        for k in 0..n {
            s.read(0, 1000 + k, &mut img).unwrap();
            let a = Instant::now();
            vision::open9_cols(&img, W, H, OPEN_X0, W, &mut ex.morph, &mut ex.op);
            let b = Instant::now();
            vision::gauss_u8(&ex.op, W, H, &ex.k1, Rect { x0: OPF_X0, y0: 0, x1: W, y1: H }, &mut ex.gauss, &mut ex.opf);
            let c = Instant::now();
            ex.find_pupil_blob(ex.search.x_min, 346.0, prev, &mut Diag::default());
            let d = Instant::now();
            let p = ex.cands.first().copied().and_then(|b| ex.refine_pupil(b.c, b.r, 346.0));
            let e = Instant::now();
            let (_, p2) = ex.extract(&img, 346.0, prev, Some(54.0), prev_p.as_ref());
            let f = Instant::now();
            if let Some(p) = p2 {
                prev = Some((p.cx, p.cy));
                prev_p = Some(p);
            }
            let _ = p;
            for (i, (x, y)) in [(a, b), (b, c), (c, d), (d, e), (e, f)].iter().enumerate() {
                t[i] += (*y - *x).as_secs_f64() * 1e3 / n as f64;
            }
        }
        eprintln!("ms/frame: open {:.2} blur {:.2} blob {:.2} rays {:.2} | whole extract {:.2}", t[0], t[1], t[2], t[3], t[4]);
    }
}

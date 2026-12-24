//! The eyeball source's maps (gaze_source "eyeball", eyeball.rs): each eye's affine map from its filter's angles to
//! the direction it looks, and its centre for this wear, the same kind of map as the pupil source's (pupil.rs EyeMap).
//! frameeyeosc fits them itself from the panel's eye fit, so the panel needs nothing new: while gaze_source is
//! "eyeball", each gaze capture also keeps the median of each eye's filter angles over the samples it averaged
//! (capture.rs), and
//!   - a "center" capture (the first dot of a whole fit, or a re-center by hand or when the headset is put on) sets
//!     each eye's centre with the map it has, and starts a new set of dots (the pupil map's centre, eyeball_input
//!     "pupil", on its input: input_center_of);
//!   - the whole fit's dots follow (center, up, down, left, right, and with this source also the four corners; the
//!     latest try of each), and at its eyes-shut step ("closed") each eye's map is fitted to where it looked at each dot
//!     (as the panel's eye fit places them: TARGET_DISTANCE_M away, the eyes IPD_M apart), and the centre is set from the
//!     centre dot with it. With the corners, each eye's map is quadratic (Q9: yaw and pitch each from 1, a, b, a², ab,
//!     b² of the filter's angles a, b) on 8 or 9 dots, fitted robustly (of nine, one dot far off the others' fit is
//!     left out, never the centre), and goes on by its tangent outside its dots' box (EyeMap::bounds); with fewer
//!     dots, or a quadratic that turns back within its box, affine on the five dots, as before.
//! Each eye's median needs MIN_SAMPLES samples; a map that misses the dots it was fitted on by more than MAX_RMS_DEG
//! (Q9_MAX_RMS_DEG for a Q9 map),
//! or a centre further than MAX_CENTER_DEG, is not taken (the old one stays). An eye whose filter started over or
//! re-took its angles (eyeball.rs EyeballGaze::epochs) among a capture's counted samples (capture.rs
//! Capture::eyeball_epochs) or between the set's centre dot and a later dot has its later dots left out and no map nor
//! centre from the set (the old ones stay, and the panel says to fit again): the filter can give the same eye's angles
//! another way after that, and a map from dots of two runs fits neither (on the headset on 2026-11-17 the left eye
//! started over at a corner mid-fit, and the fit's map and centre, from before, were 3 degrees off at the centre dot
//! until the next re-center). Of the 12 whole fits on the headset 2026-11-14 23:55 .. 11-17 (the journal's centre
//! lines) 2 had one, an eye each: that one and the right eye of 21:33 on 11-15, whose map missed its dots by 6.1
//! degrees; none between the last dot and the eyes-shut step, where one is only said. The maps are kept in a file of
//! their own (`eyeball_map` next to the eyelid calibration; for eyeball_input "pupil" `eyeball_map_pupil`, path_for),
//! never in config.json, which is the panel's: they last across restarts; the replay reads the files and never writes
//! them.

use crate::config::EyeballInput;
use crate::pupil::EyeMap;
use std::path::{Path, PathBuf};

/// The eye fit's dots (degrees: yaw + right, pitch + up), as the panel's eye fit shows them (gaze_fit.cpp kTargets):
/// the five of every whole fit, then the four corners the panel adds with this source (the gaze error check's corners).
pub const DOTS: [(&str, f64, f64); 9] = [
    ("center", 0.0, 0.0),
    ("up", 0.0, 15.0),
    ("down", 0.0, -15.0),
    ("left", -20.0, 0.0),
    ("right", 20.0, 0.0),
    ("up_left", -20.0, 15.0),
    ("up_right", 20.0, 15.0),
    ("down_right", 20.0, -15.0),
    ("down_left", -20.0, -15.0),
];
/// The five dots every whole fit has (DOTS' first): the affine map's.
pub const FIVE: usize = 5;
/// The capture that ends a whole fit (the eyes-shut step, capture.rs CLOSED_TARGET): the maps are fitted then.
pub const END_TARGET: &str = crate::capture::CLOSED_TARGET;
/// A Q9 map needs at least this many dots (6 numbers per axis, and two more to say how well it fits), in its final fit
/// and in each fit with one dot left out...
pub const Q9_MIN_DOTS: usize = 8;
/// ...so it leaves out at most one, and only of all nine, never the centre dot (the centre comes from it): the dot
/// without which the others fit best, when their fit misses it by more than Q9_DROP_DEG and by Q9_DROP_RATIO times their
/// own misses (rms; measured with it left out, so it can't pull the fit towards itself), is taken for a bad one (an eye
/// frozen at a corner) and the fit is made again without it.
/// (25 deg, 2026-11-15, on the recorded runs' medians: a good dot left out is missed by 5-21 deg, as its fit then
/// reaches past the others; the eye frozen at a corner of the 14:51 run by 49 (its Q9 misses 12.8 -> 1.3 deg without it)
/// and nothing else of the re-seat rounds scored was left out, so their next-round errors stay those of plain Q9.)
pub const Q9_MAX_DROPPED: usize = 1;
pub const Q9_DROP_DEG: f64 = 25.0;
pub const Q9_DROP_RATIO: f64 = 3.0;
/// The filter's angles are scaled by this (degrees) in the Q9 fit, so its six columns are of a size.
const Q9_SCALE: f64 = 20.0;
/// A Q9 map's box (EyeMap::bounds): its dots' range of the filter's angles and this much more each way (degrees).
/// Outside it the map goes on by its tangent, as a quadratic fitted only within about +-20 / +-15 deg would turn back
/// further out.
pub const BOX_MARGIN_DEG: f64 = 2.0;
/// How far away the dots are (m), as the panel draws them (gaze_fit.h kTargetDistanceM)...
pub const TARGET_DISTANCE_M: f64 = 0.9;
/// ...and the eyes' distance taken for them (m; a typical adult's, as frameeyeosc doesn't know the wearer's: 5 mm off
/// moves each eye's direction at the dots by about 0.16 degrees, which the centre takes up).
pub const IPD_M: f64 = 0.063;
/// Each eye's median at a dot needs at least this many samples (as the panel's pupil map, gaze_fit.h kMinPupilFresh).
pub const MIN_SAMPLES: u32 = 30;
/// A map is taken only while it fits its dots within this (degrees, root mean square)... (3 since 2026-11-15: on the
/// headset a fit while the right eye's filter was still settling missed its dots by 3.4 degrees and the gaze check's
/// corners by 10-22; the fits before missed by 2.0-2.3 for that eye and 1.0-1.5 for the other. A rule on the centre's
/// own movement between the dots was tried and would have refused nearly every fit: that eye's centre moves 1-5 mm
/// between the dots, in depth too, in every fit.)
pub const MAX_RMS_DEG: f64 = 3.0;
/// The same for a Q9 map, on its (up to nine) dots: the corners are harder to fit than the five, and its misses don't
/// tell whether the map is worse than the one it would replace (2026-11-15, the recorded fits' medians, the code's Q9:
/// of the fits whose next round could be scored against the previous round's map, those that made it worse missed
/// their dots by 1.4-3.7 deg, among the better ones. 3 deg refused 8 better fits to catch 1 worse; 5 refuses none of
/// the recorded fits (the most was 4.5) and still catches the garbage case, the eye frozen at a corner, 12.8 deg
/// before that dot is left out).
pub const Q9_MAX_RMS_DEG: f64 = 5.0;
/// ...and the eye's angles spread at least this much between the dots (degrees, the smaller spread of the two axes).
pub const MIN_SPREAD_DEG: f64 = 2.0;
/// A centre further than this (degrees, yaw or pitch) is not taken.
pub const MAX_CENTER_DEG: f64 = 20.0;
/// The file's name next to the eyelid calibration.
pub const FILE_NAME: &str = "eyeball_map";

/// Where an eye looks to see a dot (yaw, pitch degrees from straight ahead) TARGET_DISTANCE_M away: its direction from
/// that eye (the left one IPD_M / 2 to the left), as the panel's eye fit works it out (gaze_fit.cpp eyeDirection).
pub fn eye_direction(yaw_deg: f64, pitch_deg: f64, eye: usize) -> [f64; 2] {
    let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
    let half = if eye == 0 { IPD_M / 2.0 } else { -IPD_M / 2.0 };
    let side = TARGET_DISTANCE_M * yaw.sin() * pitch.cos() + half;
    let up = TARGET_DISTANCE_M * pitch.sin();
    let ahead = TARGET_DISTANCE_M * yaw.cos() * pitch.cos();
    [side.atan2(ahead).to_degrees(), up.atan2(ahead).to_degrees()]
}

/// Solve a 3x3 system (partial pivoting); None when it is (nearly) singular.
pub(crate) fn solve3(mut a: [[f64; 3]; 3], mut b: [f64; 3]) -> Option<[f64; 3]> {
    for col in 0..3 {
        let pivot = (col..3).max_by(|&p, &q| a[p][col].abs().total_cmp(&a[q][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..3 {
            let f = a[row][col] / a[col][col];
            for k in col..3 {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    for row in (0..3).rev() {
        for k in row + 1..3 {
            b[row] -= a[row][k] * b[k];
        }
        b[row] /= a[row][row];
    }
    Some(b)
}

/// One eye's map from its five dots' medians (DOTS order; the filter's yaw / pitch, degrees) to where it looked, and
/// how far it misses them (rms, degrees); Err says why there is none.
#[cfg(test)]
pub fn fit_eye(medians: &[[f32; 2]; 5], eye: usize) -> Result<(EyeMap, f64), String> {
    fit_eye_misses(medians, eye).map_err(|(why, _)| why)
}

/// The smaller spread of a set of angles between its dots (degrees: the root of the covariance's smaller eigenvalue).
fn smaller_spread(angles: &[[f64; 2]]) -> f64 {
    let n = angles.len() as f64;
    let (mu, mv) = (angles.iter().map(|a| a[0]).sum::<f64>() / n, angles.iter().map(|a| a[1]).sum::<f64>() / n);
    let suu = angles.iter().map(|a| (a[0] - mu).powi(2)).sum::<f64>() / n;
    let svv = angles.iter().map(|a| (a[1] - mv).powi(2)).sum::<f64>() / n;
    let suv = angles.iter().map(|a| (a[0] - mu) * (a[1] - mv)).sum::<f64>() / n;
    let half = (suu + svv) / 2.0;
    (half - (half * half - (suu * svv - suv * suv)).max(0.0).sqrt()).max(0.0).sqrt()
}

/// The root mean square of how far a map puts each dot's angles from where the eye looked (degrees).
fn rms_of(map: &EyeMap, dots: &[([f32; 2], [f64; 2])]) -> f64 {
    let sum: f64 = dots
        .iter()
        .map(|(angles, wanted)| {
            let [y, p] = map.apply(*angles);
            (f64::from(y) - wanted[0]).powi(2) + (f64::from(p) - wanted[1]).powi(2)
        })
        .sum();
    (sum / dots.len() as f64).sqrt()
}

/// fit_eye, with how far the map misses its dots on a refusal too (None when there was no map to measure).
fn fit_eye_misses(medians: &[[f32; 2]; 5], eye: usize) -> Result<(EyeMap, f64), (String, Option<f64>)> {
    let name = ["left", "right"][eye];
    let u: Vec<f64> = medians.iter().map(|m| f64::from(m[0])).collect();
    let v: Vec<f64> = medians.iter().map(|m| f64::from(m[1])).collect();
    if !u.iter().chain(&v).all(|x| x.is_finite()) {
        return Err((format!("the {name} eye's angles are not all numbers"), None));
    }
    let wanted: Vec<[f64; 2]> = (0..5).map(|i| eye_direction(DOTS[i].1, DOTS[i].2, eye)).collect();
    let (mu, mv) = (u.iter().sum::<f64>() / 5.0, v.iter().sum::<f64>() / 5.0);
    let smaller = smaller_spread(&(0..5).map(|i| [u[i], v[i]]).collect::<Vec<_>>());
    if smaller < MIN_SPREAD_DEG {
        return Err((
            format!("the {name} eye's angles hardly moved between the dots ({smaller:.1} deg, needs {MIN_SPREAD_DEG:.0})"),
            None,
        ));
    }
    // Least squares about the mean, for a well-conditioned system: angle = c0 + c1 (u - mu) + c2 (v - mv)
    let mut coefficients = [[0.0; 3]; 2];
    for (axis, out) in coefficients.iter_mut().enumerate() {
        let mut a = [[0.0; 3]; 3];
        let mut b = [0.0; 3];
        for i in 0..5 {
            let row = [1.0, u[i] - mu, v[i] - mv];
            for j in 0..3 {
                for k in 0..3 {
                    a[j][k] += row[j] * row[k];
                }
                b[j] += row[j] * wanted[i][axis];
            }
        }
        let c = solve3(a, b).ok_or_else(|| (format!("the {name} eye's angles don't give a map"), None))?;
        *out = [c[0] - c[1] * mu - c[2] * mv, c[1], c[2]];
    }
    let map = EyeMap {
        input_center: [0.0; 2],
        yaw: coefficients[0].map(|c| c as f32),
        pitch: coefficients[1].map(|c| c as f32),
        center: [0.0; 2],
        quad: crate::pupil::NO_QUAD,
        bounds: None,
    };
    let dots: Vec<([f32; 2], [f64; 2])> = (0..5).map(|i| (medians[i], wanted[i])).collect();
    let rms = rms_of(&map, &dots);
    if !rms.is_finite() || rms > MAX_RMS_DEG {
        return Err((format!("the {name} eye's map misses its dots by {rms:.1} deg (at most {MAX_RMS_DEG:.0})"), Some(rms)));
    }
    Ok((map, rms))
}

/// Solve an n x n system (partial pivoting); None when it is (nearly) singular.
fn solve_n(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let pivot = (col..n).max_by(|&p, &q| a[p][col].abs().total_cmp(&a[q][col].abs()))?;
        if a[pivot][col].abs() < 1e-10 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..n {
            let f = a[row][col] / a[col][col];
            for k in col..n {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    for row in (0..n).rev() {
        for k in row + 1..n {
            b[row] -= a[row][k] * b[k];
        }
        b[row] /= a[row][row];
    }
    Some(b)
}

/// The Q9 columns of a dot's angles (scaled by Q9_SCALE).
fn q9_row(angles: [f32; 2]) -> [f64; 6] {
    let (u, v) = (f64::from(angles[0]) / Q9_SCALE, f64::from(angles[1]) / Q9_SCALE);
    [1.0, u, v, u * u, u * v, v * v]
}

/// Whether a dot's median counts for a map: there, and numbers.
fn counts(median: &Option<[f32; 2]>) -> bool {
    median.is_some_and(|m| m.iter().all(|x| x.is_finite()))
}

/// The least-squares Q9 map through these dots (angles, where the eye looked); None when they don't give one.
fn q9_solve(dots: &[([f32; 2], [f64; 2])]) -> Option<EyeMap> {
    let mut c = [[0.0; 6]; 2];
    for (axis, out) in c.iter_mut().enumerate() {
        let mut a = vec![vec![0.0; 6]; 6];
        let mut b = vec![0.0; 6];
        for (angles, wanted) in dots {
            let row = q9_row(*angles);
            for j in 0..6 {
                for k in 0..6 {
                    a[j][k] += row[j] * row[k];
                }
                b[j] += row[j] * wanted[axis];
            }
        }
        let solved = solve_n(a, b)?;
        out.copy_from_slice(&solved);
    }
    // Back to the filter's own degrees: linear terms / scale, quadratic ones / scale²
    let (s, s2) = (Q9_SCALE, Q9_SCALE * Q9_SCALE);
    let map = EyeMap {
        input_center: [0.0; 2],
        yaw: [c[0][0] as f32, (c[0][1] / s) as f32, (c[0][2] / s) as f32],
        pitch: [c[1][0] as f32, (c[1][1] / s) as f32, (c[1][2] / s) as f32],
        center: [0.0; 2],
        quad: [
            [(c[0][3] / s2) as f32, (c[0][4] / s2) as f32, (c[0][5] / s2) as f32],
            [(c[1][3] / s2) as f32, (c[1][4] / s2) as f32, (c[1][5] / s2) as f32],
        ],
        bounds: None,
    };
    map.yaw.iter().chain(&map.pitch).chain(map.quad.iter().flatten()).all(|c| c.is_finite()).then_some(map)
}

/// A Q9 map: the map, how far it misses the dots it was fitted on (rms, degrees), and the dots left out (DOTS indices).
#[derive(Clone, Debug, PartialEq)]
pub struct Q9Fit {
    pub map: EyeMap,
    pub rms: f64,
    pub dropped: Vec<usize>,
    /// Yaw keeps rising with the filter's first angle and pitch with its second everywhere in the box (q9_one_way)...
    pub one_way: bool,
    /// ...and nowhere in it less steeply than Q9_MIN_SLOPE_SHARE of the box's middle (q9_steep): fit_eye_any takes the
    /// affine map instead otherwise.
    pub steep: bool,
}

/// A Q9 map's yaw slope (d yaw / d u) and pitch slope (d pitch / d v) at each corner of its box must be at least this
/// share of theirs at the box's middle. Past its box the map goes on by its tangent at the edge, so a quadratic that
/// flattens out towards an edge would hold the gaze nearly still for looks further out. (2026-11-25, the developer's
/// last fitted maps on the headset: the corners' share was 0.36-1.64, for the pupil input's maps 0.39-1.61; 0.25
/// takes all of them.)
pub const Q9_MIN_SLOPE_SHARE: f32 = 0.25;

/// Whether a map's yaw keeps rising with u and its pitch with v (or both keep falling) everywhere in its box: the slopes
/// are linear in (u, v), so their signs at the box's corners say it. A map without a box: true.
pub fn q9_one_way(map: &EyeMap) -> bool {
    let Some([[u0, u1], [v0, v1]]) = map.bounds else { return true };
    let corners = [[u0, v0], [u0, v1], [u1, v0], [u1, v1]].map(|[u, v]| map.slopes(u, v));
    let one_sign = |values: [f32; 4]| values.iter().all(|x| *x > 0.0) || values.iter().all(|x| *x < 0.0);
    one_sign(corners.map(|s| s[0][0])) && one_sign(corners.map(|s| s[1][1]))
}

/// Whether a map's yaw slope along u and pitch slope along v are, at each corner of its box, at least
/// Q9_MIN_SLOPE_SHARE of theirs at its middle (and the same way): the slopes are linear in (u, v), so between the
/// corners they are too. A map without a box: true.
pub fn q9_steep(map: &EyeMap) -> bool {
    let Some([[u0, u1], [v0, v1]]) = map.bounds else { return true };
    let [[mid_yu, _], [_, mid_pv]] = map.slopes((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    let corners = [[u0, v0], [u0, v1], [u1, v0], [u1, v1]].map(|[u, v]| map.slopes(u, v));
    let steep = |mid: f32, values: [f32; 4]| mid != 0.0 && values.iter().all(|x| x / mid >= Q9_MIN_SLOPE_SHARE);
    steep(mid_yu, corners.map(|s| s[0][0])) && steep(mid_pv, corners.map(|s| s[1][1]))
}

/// One eye's Q9 map from the dots it has (DOTS order; None for a dot without a settled median), robustly: while more than
/// Q9_MIN_DOTS are left, the dot without which the others fit best is left out when the others' fit misses it by more
/// than Q9_DROP_DEG and by Q9_DROP_RATIO times their own misses (at most Q9_MAX_DROPPED). Err (with the misses when
/// there was a map) when fewer than Q9_MIN_DOTS are there, the angles hardly moved, or the map misses its dots by more
/// than Q9_MAX_RMS_DEG;
/// the first means: use the affine map instead.
pub fn fit_eye_q9(medians: &[Option<[f32; 2]>; 9], eye: usize) -> Result<Q9Fit, (String, Option<f64>)> {
    q9_fit(medians, eye, true)
}

/// fit_eye_q9; with `checked` false, the map however far it misses (or hardly the eyes moved), for comparing the forms
/// offline (the harness test below).
fn q9_fit(medians: &[Option<[f32; 2]>; 9], eye: usize, checked: bool) -> Result<Q9Fit, (String, Option<f64>)> {
    let name = ["left", "right"][eye];
    let mut kept: Vec<usize> = (0..DOTS.len()).filter(|&i| counts(&medians[i])).collect();
    if kept.len() < Q9_MIN_DOTS {
        return Err((format!("the {name} eye has {} of the 9 dots (a quadratic map needs {Q9_MIN_DOTS})", kept.len()), None));
    }
    let dot = |i: usize| (medians[i].unwrap_or_default(), eye_direction(DOTS[i].1, DOTS[i].2, eye));
    let miss = |map: &EyeMap, i: usize| {
        let (angles, wanted) = dot(i);
        let [y, p] = map.apply(angles);
        (f64::from(y) - wanted[0]).hypot(f64::from(p) - wanted[1])
    };
    let mut dropped = Vec::new();
    while dropped.len() < Q9_MAX_DROPPED && kept.len() > Q9_MIN_DOTS {
        // The dot whose leaving out lets the others fit best (never the centre dot), how far the others' fit then misses
        // it, and how well they fit themselves
        let mut best: Option<(usize, f64, f64)> = None;
        for (at, &i) in kept.iter().enumerate().filter(|(_, i)| **i != 0) {
            let others: Vec<_> = kept.iter().filter(|&&k| k != i).map(|&k| dot(k)).collect();
            let Some(map) = q9_solve(&others) else { continue };
            let rms = rms_of(&map, &others);
            if best.is_none_or(|(_, _, b)| rms < b) {
                best = Some((at, miss(&map, i), rms));
            }
        }
        let Some((at, far, rms)) = best else { break };
        if !(far > Q9_DROP_DEG && far > Q9_DROP_RATIO * rms) {
            break;
        }
        dropped.push(kept.remove(at));
    }
    let dots: Vec<_> = kept.iter().map(|&i| dot(i)).collect();
    let smaller = smaller_spread(&dots.iter().map(|(a, _)| [f64::from(a[0]), f64::from(a[1])]).collect::<Vec<_>>());
    if checked && smaller < MIN_SPREAD_DEG {
        return Err((
            format!("the {name} eye's angles hardly moved between the dots ({smaller:.1} deg, needs {MIN_SPREAD_DEG:.0})"),
            None,
        ));
    }
    let mut map = q9_solve(&dots).ok_or_else(|| (format!("the {name} eye's angles don't give a quadratic map"), None))?;
    let rms = rms_of(&map, &dots);
    if checked && (!rms.is_finite() || rms > Q9_MAX_RMS_DEG) {
        return Err((format!("the {name} eye's map misses its dots by {rms:.1} deg (at most {Q9_MAX_RMS_DEG:.0})"), Some(rms)));
    }
    // Its box: the dots' range of each angle, and a margin
    let range = |axis: usize| {
        let values = dots.iter().map(|(a, _)| f64::from(a[axis]));
        let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
        [(low - BOX_MARGIN_DEG) as f32, (high + BOX_MARGIN_DEG) as f32]
    };
    map.bounds = Some([range(0), range(1)]);
    let (one_way, steep) = (q9_one_way(&map), q9_steep(&map));
    Ok(Q9Fit { map, rms, dropped, one_way, steep })
}

/// One eye's map for a whole fit: Q9 with enough dots, else affine on the five (None when one of those is missing).
/// Ok: the map, its misses and how it was made ("q9", with the dots left out, or "affine"); Err: why, with the misses.
pub fn fit_eye_any(medians: &[Option<[f32; 2]>; 9], eye: usize) -> Result<(EyeMap, f64, String), (String, Option<f64>)> {
    // The five dots' affine map, said how it came to be used
    let affine = |because: &str| {
        let five: Option<Vec<[f32; 2]>> = medians[..FIVE].iter().copied().collect();
        let Some(five) = five else {
            return Err((format!("the {} eye has not all of the five dots", ["left", "right"][eye]), None));
        };
        let five: [[f32; 2]; 5] = [five[0], five[1], five[2], five[3], five[4]];
        fit_eye_misses(&five, eye).map(|(map, rms)| (map, rms, format!("affine{because}")))
    };
    // Not enough dots for Q9 (no corners: the Valve source's fit, or a panel from before them; the same count q9_fit
    // makes): the five dots' affine map
    if medians.iter().filter(|m| counts(m)).count() < Q9_MIN_DOTS {
        return affine("");
    }
    let fit = fit_eye_q9(medians, eye)?;
    // A quadratic that turns back inside its own box (its yaw or pitch slope changes sign there): the affine map
    if !fit.one_way {
        return affine(" (the quadratic map turned back within its dots)");
    }
    // ...or flattens out towards an edge of it (its tangent past the box would then hardly move)
    if !fit.steep {
        return affine(" (the quadratic map flattened out within its dots)");
    }
    let form = if fit.dropped.is_empty() {
        "q9".to_owned()
    } else {
        format!("q9 without {}", fit.dropped.iter().map(|&i| DOTS[i].0).collect::<Vec<_>>().join(", "))
    };
    Ok((fit.map, fit.rms, form))
}

/// Each eye's centre: where it should look at the centre dot less where its map (without a centre) puts its median
/// there; Err when either is further than MAX_CENTER_DEG.
pub fn centers(maps: &[EyeMap; 2], medians: [[f32; 2]; 2]) -> Result<[[f32; 2]; 2], String> {
    Ok([center_of(&maps[0], medians[0], 0)?, center_of(&maps[1], medians[1], 1)?])
}

/// One eye's centre (centers).
pub fn center_of(map: &EyeMap, median: [f32; 2], eye: usize) -> Result<[f32; 2], String> {
    let map = EyeMap { center: [0.0; 2], ..*map };
    let [y, p] = map.apply(median);
    let wanted = eye_direction(0.0, 0.0, eye);
    let center = [(wanted[0] - f64::from(y)) as f32, (wanted[1] - f64::from(p)) as f32];
    if !center.iter().all(|c| c.is_finite() && f64::from(c.abs()) <= MAX_CENTER_DEG) {
        return Err(format!(
            "the {} eye's centre {:+.1} {:+.1} deg is further than {MAX_CENTER_DEG:.0} deg",
            ["left", "right"][eye],
            center[0],
            center[1]
        ));
    }
    Ok(center)
}

/// Both eyes' input centres for a re-center of the pupil map (input_center_of): both or neither.
pub fn input_centers(maps: &[EyeMap; 2], medians: [[f32; 2]; 2]) -> Result<[[f32; 2]; 2], String> {
    Ok([input_center_of(&maps[0], medians[0], 0)?, input_center_of(&maps[1], medians[1], 1)?])
}

/// A re-center of the eyeball's pupil map (eyeball_input "pupil", as gaze_source "pupil" runs): where the input
/// (the pupil place, degrees) is to be taken from, so the map puts this re-center's median where the eye should look at
/// the centre dot. The headset sitting otherwise moves the pupil's place in the picture, which is the map's input: put
/// back there, it is right across the map, where a centre added to its output (center_of) is right only at the centre
/// dot (the quadratic map's slopes differ further out). On the 11-14 re-seat recordings with a re-center at the first
/// look at the dot and the glint-pair shift, held-out dots 1.93 / 3.3 / 4.4 and 1.36 / 2.3 / 3.0 deg (median / p90 /
/// worst) against 2.88 / 5.5 / 6.9 and 1.96 / 5.0 / 6.7 with the centre on the output. Err when it is further than MAX_CENTER_DEG from the
/// median, or the map can't reach the centre dot there.
pub fn input_center_of(map: &EyeMap, median: [f32; 2], eye: usize) -> Result<[f32; 2], String> {
    let base = EyeMap { input_center: [0.0; 2], ..*map };
    let wanted = eye_direction(0.0, 0.0, eye);
    // Newton from where the input is taken now: the map's slopes at the point (at the nearest point of its box when
    // outside it, where it goes on by those slopes)
    let mut x = [f64::from(median[0] - map.input_center[0]), f64::from(median[1] - map.input_center[1])];
    let mut miss = f64::INFINITY;
    for _ in 0..30 {
        let got = base.apply([x[0] as f32, x[1] as f32]);
        let r = [f64::from(got[0]) - wanted[0], f64::from(got[1]) - wanted[1]];
        miss = r[0].hypot(r[1]);
        if miss < 1e-4 {
            break;
        }
        let at = match base.bounds.filter(|_| base.quad != crate::pupil::NO_QUAD) {
            Some([[u0, u1], [v0, v1]]) if u0 <= u1 && v0 <= v1 => {
                [(x[0] as f32).clamp(u0, u1), (x[1] as f32).clamp(v0, v1)]
            }
            _ => [x[0] as f32, x[1] as f32],
        };
        let [[a, b], [c, d]] = base.slopes(at[0], at[1]).map(|row| row.map(f64::from));
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() < 1e-9 {
            break;
        }
        x = [x[0] - (d * r[0] - b * r[1]) / det, x[1] - (a * r[1] - c * r[0]) / det];
    }
    let centre = [(f64::from(median[0]) - x[0]) as f32, (f64::from(median[1]) - x[1]) as f32];
    let side = ["left", "right"][eye];
    if miss > 0.01 || !centre.iter().all(|c| c.is_finite()) {
        return Err(format!("the {side} eye's map doesn't reach the centre dot from its pupil's place there"));
    }
    if centre.iter().any(|c| f64::from(c.abs()) > MAX_CENTER_DEG) {
        return Err(format!(
            "the {side} eye's pupil centre {:+.1} {:+.1} deg is further than {MAX_CENTER_DEG:.0} deg",
            centre[0], centre[1]
        ));
    }
    Ok(centre)
}

/// The file's text for both maps, fitted on `input` (an "input" line for "pupil"; none for "filter", as in a file
/// from before).
fn format_maps(maps: &[EyeMap; 2], input: EyeballInput) -> String {
    let mut text = String::from("# frameeyeosc's maps for gaze_source \"eyeball\" (fitted from the eye fit; degrees)\n");
    if input != EyeballInput::Filter {
        text += &format!("input={}\n", input.name());
    }
    for (eye, name) in ["left", "right"].iter().enumerate() {
        let m = &maps[eye];
        text += &format!("yaw_{name}={} {} {}\n", m.yaw[0], m.yaw[1], m.yaw[2]);
        text += &format!("pitch_{name}={} {} {}\n", m.pitch[0], m.pitch[1], m.pitch[2]);
        text += &format!("center_{name}={} {}\n", m.center[0], m.center[1]);
        // (only after a re-center of the pupil map: a build from before reads the map without it, as fitted)
        if m.input_center != [0.0; 2] {
            text += &format!("input_center_{name}={} {}\n", m.input_center[0], m.input_center[1]);
        }
        // The form: "q9" with its quadratic terms, "affine" without (a file from before has neither line: affine)
        if m.quad == crate::pupil::NO_QUAD {
            text += &format!("form_{name}=affine\n");
        } else {
            text += &format!("form_{name}=q9\n");
            text += &format!("quad_yaw_{name}={} {} {}\n", m.quad[0][0], m.quad[0][1], m.quad[0][2]);
            text += &format!("quad_pitch_{name}={} {} {}\n", m.quad[1][0], m.quad[1][1], m.quad[1][2]);
            if let Some([[u0, u1], [v0, v1]]) = m.bounds {
                text += &format!("box_{name}={u0} {u1} {v0} {v1}\n");
            }
        }
    }
    text
}

/// What the file's maps were fitted on: its "input" line ("filter" without one, as in a file from before it); None
/// for an input this version doesn't know.
pub fn parse_input(text: &str) -> Option<EyeballInput> {
    match text.lines().find_map(|line| line.trim().strip_prefix("input=")).map(str::trim) {
        None | Some("filter") => Some(EyeballInput::Filter),
        Some("pupil") => Some(EyeballInput::Pupil),
        Some(_) => None,
    }
}

/// Both maps from the file's text; None unless both eyes' yaw and pitch lines are there and are numbers (a missing
/// centre is 0), and a "q9" eye has its quadratic lines (an eye without a form line is affine, as in a file from
/// before the corners).
pub fn parse_maps(text: &str) -> Option<[EyeMap; 2]> {
    let value = |key: &str| -> Option<Vec<f32>> {
        let line = text.lines().find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))?;
        line.split_whitespace().map(|v| v.parse::<f32>().ok().filter(|v| v.is_finite())).collect()
    };
    let eye = |name: &str| -> Option<EyeMap> {
        let yaw = value(&format!("yaw_{name}")).filter(|v| v.len() == 3)?;
        let pitch = value(&format!("pitch_{name}")).filter(|v| v.len() == 3)?;
        let center = value(&format!("center_{name}")).filter(|v| v.len() == 2).unwrap_or(vec![0.0, 0.0]);
        let input_center = value(&format!("input_center_{name}")).filter(|v| v.len() == 2).unwrap_or(vec![0.0, 0.0]);
        let form = text.lines().find_map(|line| line.trim().strip_prefix(&format!("form_{name}="))).map(str::trim);
        let quad = match form {
            None | Some("affine") => crate::pupil::NO_QUAD,
            Some("q9") => {
                let y = value(&format!("quad_yaw_{name}")).filter(|v| v.len() == 3)?;
                let p = value(&format!("quad_pitch_{name}")).filter(|v| v.len() == 3)?;
                [[y[0], y[1], y[2]], [p[0], p[1], p[2]]]
            }
            Some(_) => return None,
        };
        // A Q9 map's box (none from a file before it: the map as it is everywhere, as then)
        let bounds = value(&format!("box_{name}"))
            .filter(|b| b.len() == 4 && b[0] <= b[1] && b[2] <= b[3] && quad != crate::pupil::NO_QUAD)
            .map(|b| [[b[0], b[1]], [b[2], b[3]]]);
        Some(EyeMap {
            yaw: [yaw[0], yaw[1], yaw[2]],
            pitch: [pitch[0], pitch[1], pitch[2]],
            center: [center[0], center[1]],
            quad,
            bounds,
            input_center: [input_center[0], input_center[1]],
        })
    };
    Some([eye("left")?, eye("right")?])
}

/// What a whole fit did to the maps (MapStore::outcome; status.json "eyeball_map"), so the panel can say when a fit kept
/// the old map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitOutcome {
    /// A new map was taken (for both eyes, or with `kept` for one: the other eye kept its old map).
    pub fitted: bool,
    /// Not taken (or for one eye, with `fitted`): whether an older map stays (false: there is none).
    pub kept: bool,
    /// Why not: "misses" (an eye's map missed its dots by more than MAX_RMS_DEG, Q9_MAX_RMS_DEG for Q9), "no_pupil" (the
    /// eye camera saw too little of an eye's pupil at the dots it didn't count at), "not_settled" (an eye's filter had
    /// not settled at some dot) or "other" (the eyes hardly moved, no map, a centre too far); None when fitted.
    pub reason: Option<&'static str>,
    /// The eye that reason is about: [left, right] (both true: both eyes; neither: not one eye's).
    pub eyes: [bool; 2],
    /// How far each eye's map missed its dots (degrees, rms), where there was one to measure.
    pub misses_deg: [Option<f64>; 2],
}

/// Where the maps fitted on `input` are kept, next to `base` (the filter's file, FILE_NAME or --eyeball-map): the
/// filter's in `base` itself (as ever), the pupil's in `base` with "_pupil" after its name. In a file of its own, so a
/// fit on one input never overwrites the other's map, and a build from before eyeball_input never reads a pupil map
/// as a filter one (it reads only `base`).
pub fn path_for(base: &Path, input: EyeballInput) -> PathBuf {
    match input {
        EyeballInput::Filter => base.to_path_buf(),
        EyeballInput::Pupil => {
            let name = base.file_name().and_then(|n| n.to_str()).unwrap_or(FILE_NAME);
            base.with_file_name(format!("{name}_pupil"))
        }
    }
}

/// The lines a map file keeps after its maps (`slip_*`: the pupil map's glint-pair calibration, glint_pair.rs
/// GlintPair::file_text), as read.
fn extra_of(text: &str) -> String {
    text.lines().filter(|line| line.trim().starts_with("slip_")).map(|line| format!("{}\n", line.trim())).collect()
}

/// The maps, the files they are kept in, and the dots of the fit in progress.
#[derive(Clone, Debug, Default)]
pub struct MapStore {
    /// Where each input's maps are read from and saved (EyeballInput order: filter, pupil; path_for), and whether they
    /// are saved (not in a replay).
    paths: [Option<PathBuf>; 2],
    write: bool,
    /// Whether each input's maps (EyeballInput order) came from or were saved to its file: only those are taken out of
    /// use when the file is removed (forget_removed).
    on_disk: [bool; 2],
    /// The maps for the input asked for now (eyeball_input), used and re-centred...
    pub maps: Option<[EyeMap; 2]>,
    /// ...and the other input's, kept for when it is asked for again (its file untouched meanwhile).
    other: Option<[EyeMap; 2]>,
    now: EyeballInput,
    /// The dots of the set in progress (DOTS order): each eye's median (None: the eye didn't count there).
    dots: [[Option<[f32; 2]>; 2]; 9],
    /// A set is in progress (a centre dot started it; the eyes-shut step ends it).
    started: bool,
    /// Each eye's filter's epoch (eyeball.rs EyeballGaze::epochs) at the set's centre dot (None: it changed during
    /// that capture), and whether it has changed since: a filter that started over or re-took its angles can give
    /// the same eye's angles another way, so its dots after that are not mixed with those before (they are left out,
    /// and the eye's map is not made from the set).
    centre_epochs: [Option<u32>; 2],
    restarted: [bool; 2],
    /// Whether the last centre capture set each eye's centre (centre_taken).
    centre_set: [bool; 2],
    /// Each eye's samples with its pupil seen by the eye camera at the next capture (pupils_seen; the pupil map's own
    /// medians are those), and per dot of the set whether an eye had fewer than MIN_SAMPLES of them: an eye not counted
    /// there for want of its pupil, not for a filter still settling (the eye camera saw no pupil; said so, and the
    /// outcome's reason is "no_pupil").
    seen_next: Option<[u32; 2]>,
    no_pupil: [[bool; 2]; 9],
    /// What the last whole fit did (set at its eyes-shut step; taken by the caller).
    pub outcome: Option<FitOutcome>,
    /// Lines kept in the file after the maps of the input asked for now (the pupil map's glint-pair calibration,
    /// glint_pair.rs): read with them, written with them (set_extra).
    extra: String,
}

impl MapStore {
    /// One input's maps from its file, the line to log (said as before for the filter's), and the lines after the
    /// maps (extra_of).
    fn read(path: Option<&Path>, input: EyeballInput) -> (Option<[EyeMap; 2]>, String, String) {
        let kind = if input == EyeballInput::Filter { String::new() } else { format!(" ({})", input.name()) };
        let Some(path) = path else {
            return (None, format!("Eyeball map{kind}: no file"), String::new());
        };
        match std::fs::read_to_string(path) {
            // (a file must be for its input: a pupil map in the filter's file, as 4bb0d84 wrote one, is not read as a
            // filter map)
            Ok(text) => match (parse_maps(&text), parse_input(&text)) {
                (Some(maps), Some(read)) if read == input => {
                    (Some(maps), format!("Eyeball map{kind} read from {}", path.display()), extra_of(&text))
                }
                (Some(_), Some(read)) => (
                    None,
                    format!(
                        "Eyeball map{kind}: {} holds a map for \"{}\", not read; the next whole eye fit makes one",
                        path.display(),
                        read.name()
                    ),
                    String::new(),
                ),
                _ => (
                    None,
                    format!("Eyeball map{kind}: {} has none; the next whole eye fit makes one", path.display()),
                    String::new(),
                ),
            },
            Err(_) => (
                None,
                format!("Eyeball map{kind}: none yet ({}); the next whole eye fit makes one", path.display()),
                String::new(),
            ),
        }
    }

    /// The filter's maps from `path` (the filter's file; the pupil's next to it, path_for) if it has them, as for
    /// eyeball_input "filter" until set_input says otherwise; the line to log. (frameeyeosc keeps a store per input
    /// now, load_input; this one, switching between them, is left for the tests of the files' rules.)
    #[cfg(test)]
    pub fn load(path: Option<PathBuf>) -> (Self, String) {
        let paths = [EyeballInput::Filter, EyeballInput::Pupil].map(|input| path.as_deref().map(|p| path_for(p, input)));
        let (maps, line, extra) = Self::read(paths[0].as_deref(), EyeballInput::Filter);
        (Self { paths, write: true, on_disk: [maps.is_some(), false], maps, extra, ..Self::default() }, line)
    }

    /// The same for `input` alone: its maps from its file (next to `path`, the filter's, as path_for has it), for a
    /// store that keeps to that input (the whole fit makes both inputs' maps, each in a store of its own).
    pub fn load_input(path: Option<PathBuf>, input: EyeballInput) -> (Self, String) {
        let paths = [EyeballInput::Filter, EyeballInput::Pupil].map(|input| path.as_deref().map(|p| path_for(p, input)));
        let index = if input == EyeballInput::Filter { 0 } else { 1 };
        let (maps, line, extra) = Self::read(paths[index].as_deref(), input);
        let mut on_disk = [false; 2];
        on_disk[index] = maps.is_some();
        (Self { paths, write: true, on_disk, maps, now: input, extra, ..Self::default() }, line)
    }

    /// The lines kept after the maps (the pupil map's glint-pair calibration), as read or last set.
    pub fn extra(&self) -> &str {
        &self.extra
    }

    /// New lines to keep after the maps: the file written again with them, when there are maps (the line to log).
    pub fn set_extra(&mut self, text: String) -> Option<String> {
        if text == self.extra {
            return None;
        }
        self.extra = text;
        let maps = self.maps?;
        self.save(&maps)
    }

    /// eyeball_input is (now) `input`: its own maps (read from its file the first time) are used, the other's kept for
    /// later. The line to log when it changed: which file is used, or that there is no map for it yet (the eye
    /// tracker's gaze until the next whole eye fit).
    #[cfg(test)]
    pub fn set_input(&mut self, input: EyeballInput) -> Option<String> {
        if input == self.now {
            return None;
        }
        // (a fit in progress was on the other input: it makes nothing)
        self.started = false;
        let index = |input: EyeballInput| if input == EyeballInput::Filter { 0 } else { 1 };
        let path = self.paths[index(input)].clone();
        let kept = std::mem::replace(&mut self.maps, self.other.take());
        self.other = kept;
        self.now = input;
        // The other input's file is read once, the first time it is asked for
        let line = if self.maps.is_some() {
            format!("Eyeball map ({}) used again", input.name())
        } else {
            let (maps, line, extra) = Self::read(path.as_deref(), input);
            self.on_disk[index(input)] = maps.is_some();
            self.maps = maps;
            self.extra = extra;
            line
        };
        Some(format!("eyeball_input \"{}\": {line}", input.name()))
    }

    /// Whether the last centre capture (capture_done_in) set each eye's centre: a re-center that took (both eyes or
    /// neither), or the start of a whole fit with no map yet (its eyes-shut step sets the centre); not one refused
    /// (too far, or an eye that didn't count), which keeps the centre as it was.
    pub fn centre_taken(&self) -> [bool; 2] {
        self.centre_set
    }

    /// Never write the files (a replay).
    pub fn read_only(mut self) -> Self {
        self.write = false;
        self
    }

    /// New maps (fitted on the input asked for now) are saved to its own file; the other input's file is left alone.
    fn save(&mut self, maps: &[EyeMap; 2]) -> Option<String> {
        let index = if self.now == EyeballInput::Filter { 0 } else { 1 };
        let path = self.paths[index].as_deref().filter(|_| self.write)?;
        Some(match write_atomically(path, &(format_maps(maps, self.now) + &self.extra)) {
            Ok(()) => {
                self.on_disk[index] = true;
                format!("Eyeball map saved to {}", path.display())
            }
            Err(error) => format!("Could not save {}: {error}", path.display()),
        })
    }

    /// The panel's "Reset" (Eye fit tab) and "Reset all" remove both inputs' files (then write config.json, which is
    /// read again): maps that came from or were saved to a file that is gone now are taken out of use at once (the
    /// eye tracker's gaze until the next whole eye fit), not only at the next start, and a set of dots in progress is
    /// dropped. Never in a replay. Returns the lines to log (none when nothing was removed).
    pub fn forget_removed(&mut self) -> Vec<String> {
        if !self.write {
            return Vec::new();
        }
        let now = if self.now == EyeballInput::Filter { 0 } else { 1 };
        let mut lines = Vec::new();
        for index in 0..2 {
            let Some(path) = self.paths[index].as_deref() else {
                continue;
            };
            if !self.on_disk[index] || path.exists() {
                continue;
            }
            self.on_disk[index] = false;
            let maps = if index == now { &mut self.maps } else { &mut self.other };
            if maps.take().is_some() {
                let kind = if index == 0 { "" } else { " (pupil)" };
                lines.push(format!(
                    "Eyeball map{kind}: {} was removed; the eye tracker's gaze until the next whole eye fit",
                    path.display()
                ));
            }
            if index == now {
                self.started = false;
            }
        }
        lines
    }

    /// A whole fit that took no map: the old one kept, or none made.
    fn not_taken(&self, reason: &'static str, eyes: [bool; 2], misses_deg: [Option<f64>; 2]) -> FitOutcome {
        FitOutcome { fitted: false, kept: self.maps.is_some(), reason: Some(reason), eyes, misses_deg }
    }

    /// The same with both filters' epochs the same throughout (the tests).
    #[cfg(test)]
    pub fn capture_done(&mut self, target: &str, medians: [Option<([f32; 2], u32)>; 2]) -> Vec<String> {
        self.capture_done_in(target, medians, [Some(0); 2])
    }

    /// How many samples of the capture about to be handed to capture_done_in had each eye's pupil seen by the eye
    /// camera (the pupil map's medians' counts): an eye with fewer than MIN_SAMPLES that isn't counted is said to be
    /// without its pupil, not unsettled. Only for the next capture_done_in; the pupil map's store counts its own.
    pub fn pupils_seen(&mut self, counts: [u32; 2]) {
        self.seen_next = Some(counts);
    }

    /// A gaze capture is done: its target, each eye's median filter angles with how many samples they are of (None
    /// without any), and each eye's filter's epoch through it (EyeballGaze::epochs; None: it changed during the
    /// capture). Returns the lines to log (none for a capture that changes nothing).
    pub fn capture_done_in(
        &mut self,
        target: &str,
        medians: [Option<([f32; 2], u32)>; 2],
        epochs: [Option<u32>; 2],
    ) -> Vec<String> {
        // (the pupil map's samples are its pupils seen; the filter's store is told them by pupils_seen)
        let seen = match self.now {
            EyeballInput::Pupil => Some(medians.map(|m| m.map_or(0, |(_, n)| n))),
            EyeballInput::Filter => self.seen_next.take(),
        };
        if target == END_TARGET {
            return self.end_of_fit(epochs);
        }
        let Some(dot) = DOTS.iter().position(|(name, ..)| *name == target) else {
            return Vec::new();
        };
        let no_pupil = seen.map_or([false; 2], |seen| seen.map(|n| n < MIN_SAMPLES));
        let mut lines = Vec::new();
        // A centre dot starts a new set
        if dot == 0 {
            self.centre_set = [false; 2];
            self.dots = [[None; 2]; 9];
            self.no_pupil = [[false; 2]; 9];
            self.started = true;
            self.centre_epochs = epochs;
            self.restarted = [false; 2];
        }
        let mut usable = medians.map(|m| m.filter(|(_, n)| *n >= MIN_SAMPLES).map(|(angles, _)| angles));
        // An eye whose filter started over or re-took its angles during this capture or (a later dot of a set) since
        // the set's centre dot: its median is from another run of the filter, and left out (said once a set)
        let moved = [0, 1].map(|eye| {
            epochs[eye].is_none() || (dot > 0 && self.started && epochs[eye] != self.centre_epochs[eye])
        });
        for eye in 0..2 {
            if !moved[eye] {
                continue;
            }
            usable[eye] = None;
            if !self.restarted[eye] && dot > 0 {
                lines.push(format!(
                    "Eyeball map: the {} eye's filter started over or re-took its angles since the centre dot (its \
                     angles can come out another way after that): its {target} dot and the rest of this fit left out \
                     for it. Fit again",
                    ["left", "right"][eye]
                ));
            }
            self.restarted[eye] = self.started;
        }
        // (a corner the panel passed over, its gaze unsteady three times, still counts here with each try's settled
        // eyeball medians: passed over is not left out; only an eye without enough settled samples is)
        self.dots[dot] = usable;
        // (an eye not counted that had too few samples with its pupil seen: for want of the pupil)
        let pupil_gone = [0, 1].map(|eye| usable[eye].is_none() && !moved[eye] && no_pupil[eye]);
        self.no_pupil[dot] = pupil_gone;
        let [Some(left), Some(right)] = usable else {
            // (an eye left out at a later dot for a restart is said above, once a set)
            if dot > 0 && (0..2).all(|eye| usable[eye].is_some() || moved[eye]) {
                return lines;
            }
            // Said plainly: which eye did not count and why (too few samples of a settled filter, or its filter started
            // over or re-took its angles during the capture), and what that means for the centre or the whole fit
            let counts = medians.map(|m| m.map_or(0, |(_, n)| n));
            let eyes = match usable {
                [None, None] => "neither eye counted",
                [None, Some(_)] => "the left eye not counted",
                _ => "the right eye not counted",
            };
            // (the pupil map's samples are those with the pupil seen: nothing of a filter to settle)
            let kind = match self.now {
                EyeballInput::Pupil => "samples with the pupil seen",
                EyeballInput::Filter => "samples of a settled filter",
            };
            let why = if self.now == EyeballInput::Pupil {
                format!("{} and {} {kind} (L, R; needs {MIN_SAMPLES})", counts[0], counts[1])
            } else if moved.contains(&true) {
                let each = |eye: usize| {
                    if moved[eye] {
                        "its filter started over or re-took its angles during it".to_owned()
                    } else {
                        format!("{} samples of a settled filter", counts[eye])
                    }
                };
                format!("L {}, R {} (needs {MIN_SAMPLES} samples of one run of a settled filter)", each(0), each(1))
            } else {
                format!("{} and {} samples of a settled filter (L, R; needs {MIN_SAMPLES})", counts[0], counts[1])
            };
            let outcome = if dot == 0 && self.maps.is_some() && moved.contains(&true) {
                "the centre is kept as it was, for both eyes (a re-center moves both or neither)".to_owned()
            } else if dot == 0 && self.maps.is_some() {
                "the centre is kept as it was".to_owned()
            } else if dot == 0 {
                "a whole fit started here makes no eyeball map".to_owned()
            } else if dot >= FIVE {
                "a corner left out (a quadratic map needs 8 of the 9 dots, else the five dots' affine map)".to_owned()
            } else {
                format!("this fit makes no eyeball map ({})", if self.maps.is_some() { "the old one stays" } else { "there is none yet" })
            };
            // (an eye without its pupil: the eye camera's doing, not a filter still settling, nor the wearer's eyes)
            let pupil_note = match (self.now, seen) {
                (EyeballInput::Filter, Some(seen)) if pupil_gone.contains(&true) => {
                    format!(" (the eye camera saw the pupil in {} and {} samples)", seen[0], seen[1])
                }
                _ => String::new(),
            };
            let again = if moved.contains(&true) && dot == 0 && self.maps.is_some() {
                "Re-center again (or fit again)"
            } else if pupil_gone.contains(&true) {
                "The eye camera saw no pupil: fit again once the journal's \"Eyeball source\" lines show the pupils \
                 (not \"no pupil\" nearly all the time); re-seating the headset may help"
            } else {
                "Fit again once the journal's centre line says both eyes have settled"
            };
            lines.push(format!("Eyeball map: {eyes} at the {target} dot: {why}{pupil_note}; {outcome}. {again}"));
            return lines;
        };
        if dot == 0 {
            // A re-center: the centre with the map there is
            // (the pupil map's on its input: input_center_of)
            if let Some(maps) = self.maps.filter(|_| self.now == EyeballInput::Pupil) {
                match input_centers(&maps, [left, right]) {
                    Ok(c) => {
                        let mut new = maps;
                        new[0].input_center = c[0];
                        new[1].input_center = c[1];
                        lines.push(format!(
                            "Eyeball map (pupil): centre on its input L {:+.2} {:+.2}, R {:+.2} {:+.2} deg",
                            c[0][0], c[0][1], c[1][0], c[1][1]
                        ));
                        self.maps = Some(new);
                        lines.extend(self.save(&new));
                        self.centre_set = [true; 2];
                    }
                    Err(why) => lines.push(format!("Eyeball map (pupil): centre kept: {why}")),
                }
            } else if let Some(maps) = self.maps {
                match centers(&maps, [left, right]) {
                    Ok(c) => {
                        let mut new = maps;
                        new[0].center = c[0];
                        new[1].center = c[1];
                        lines.push(format!(
                            "Eyeball map: centre L {:+.2} {:+.2}, R {:+.2} {:+.2} deg",
                            c[0][0], c[0][1], c[1][0], c[1][1]
                        ));
                        self.maps = Some(new);
                        lines.extend(self.save(&new));
                        self.centre_set = [true; 2];
                    }
                    Err(why) => lines.push(format!("Eyeball map: centre kept: {why}")),
                }
            } else {
                // (no map yet: a whole fit starts here, and its eyes-shut step sets the centre with the map)
                self.centre_set = [true; 2];
            }
        }
        lines
    }

    /// The whole fit's eyes-shut step: the maps from its dots (Q9 with the corners, else affine on the five), the centre
    /// from its centre dot, and what came of it (`outcome`).
    fn end_of_fit(&mut self, epochs: [Option<u32>; 2]) -> Vec<String> {
        if !std::mem::take(&mut self.started) {
            return Vec::new();
        }
        // A filter that started over or re-took its angles after the last dot mixes none of the dots: its map is made
        // as ever, and only said (its centre is then for its angles before, as after any later re-take, until the next
        // re-center; on the headset 2026-11-14..17 none of 12 whole fits had one there)
        let mut notes = Vec::new();
        for eye in 0..2 {
            if !self.restarted[eye] && epochs[eye] != self.centre_epochs[eye] {
                notes.push(format!(
                    "Eyeball map: the {} eye's filter started over or re-took its angles after the last dot of this \
                     fit: its map is from its dots before; re-center if its gaze is off",
                    ["left", "right"][eye]
                ));
            }
        }
        let mut lines = self.fit_the_set();
        notes.append(&mut lines);
        notes
    }

    /// end_of_fit's maps and outcome from the set's dots.
    fn fit_the_set(&mut self) -> Vec<String> {
        let restarted = std::mem::take(&mut self.restarted);
        let dots = std::mem::replace(&mut self.dots, [[None; 2]; 9]);
        let no_pupil = std::mem::take(&mut self.no_pupil);
        let state = if self.maps.is_some() { "kept as it was" } else { "not made" };
        // Each eye on its own: its map (Q9 or affine), or why not ("not_settled": one of the five without a settled
        // median; "misses"; "other"), with its misses
        let missing = |eye: usize| -> Vec<&str> { (0..FIVE).filter(|&i| dots[i][eye].is_none()).map(|i| DOTS[i].0).collect() };
        let tries: [Result<(EyeMap, f64, String), (&'static str, String, Option<f64>)>; 2] = [0, 1].map(|eye| {
            if restarted[eye] {
                return Err((
                    "not_settled",
                    format!(
                        "the {} eye's filter started over or re-took its angles during this fit",
                        ["left", "right"][eye]
                    ),
                    None,
                ));
            }
            let gone = missing(eye);
            // (each of them for want of its pupil: "no_pupil", the eye camera's doing; else "not_settled")
            if !gone.is_empty() && (0..FIVE).all(|i| dots[i][eye].is_some() || no_pupil[i][eye]) {
                return Err(("no_pupil", String::new(), None));
            }
            if !gone.is_empty() {
                return Err(("not_settled", String::new(), None));
            }
            fit_eye_any(&dots.map(|dot| dot[eye]), eye)
                .map_err(|(why, rms)| (if rms.is_some() { "misses" } else { "other" }, why, rms))
        });
        let misses = tries.each_ref().map(|t| match t {
            Ok((_, rms, _)) => Some(*rms),
            Err((_, _, rms)) => *rms,
        });
        let failed = tries.each_ref().map(Result::is_err);
        // The reason the outcome gives, and its eyes: an eye without a settled filter at one of the five first, then a
        // map that missed its dots, then anything else
        let reason = ["no_pupil", "not_settled", "misses", "other"]
            .into_iter()
            .find(|r| tries.iter().any(|t| matches!(t, Err((why, ..)) if why == r)))
            .unwrap_or("other");
        let eyes = tries.each_ref().map(|t| matches!(t, Err((why, ..)) if *why == reason));
        // Every failing eye's words for the journal
        let whys: Vec<String> = (0..2)
            .filter_map(|eye| match &tries[eye] {
                Err(("not_settled", why, _)) if !why.is_empty() => Some(why.clone()),
                Err(("no_pupil", ..)) => {
                    let gone = missing(eye);
                    Some(format!(
                        "the eye camera saw no {} pupil at the {} dot{} of this fit",
                        ["left", "right"][eye],
                        gone.join(", "),
                        if gone.len() == 1 { "" } else { "s" }
                    ))
                }
                Err(("not_settled", ..)) => {
                    let gone = missing(eye);
                    Some(format!(
                        "no settled {} eye at the {} dot{} of this fit",
                        ["left", "right"][eye],
                        gone.join(", "),
                        if gone.len() == 1 { "" } else { "s" }
                    ))
                }
                Err((_, why, _)) => Some(why.clone()),
                Ok(_) => None,
            })
            .collect();
        // Neither eye, or one without an old map for the other: nothing taken
        let old = self.maps;
        let one = failed.iter().filter(|f| **f).count() == 1 && old.is_some();
        if failed.iter().all(|f| *f) || (failed.contains(&true) && !one) {
            self.outcome = Some(self.not_taken(reason, eyes, misses));
            return vec![format!("Eyeball map {state}: {}", whys.join("; "))];
        }
        // Each eye's centre from this fit's centre dot: with its new map, or (an eye that kept its map) with its old
        // one, as a re-center would; an eye without a settled centre dot keeps its old centre
        let mut new = old.unwrap_or([EyeMap::default(); 2]);
        let mut forms = [String::new(), String::new()];
        for eye in 0..2 {
            if let Ok((map, _, form)) = &tries[eye] {
                new[eye] = *map;
                forms[eye] = form.clone();
            } else {
                forms[eye] = "kept".to_owned();
            }
        }
        let mut lines = Vec::new();
        let mut centre = [new[0].center, new[1].center];
        for eye in 0..2 {
            // (an eye whose filter started over keeps its old centre too: this fit's centre dot is in the other run)
            let Some(median) = dots[0][eye].filter(|_| !restarted[eye]) else { continue };
            // (a kept pupil map is re-centred on its input, as its re-center is; a new map from this fit's dots, its
            // centre dot among them, keeps the small centre on its output)
            if failed[eye] && self.now == EyeballInput::Pupil {
                if let Ok(c) = input_center_of(&new[eye], median, eye) {
                    new[eye].input_center = c;
                }
                continue;
            }
            match center_of(&new[eye], median, eye) {
                Ok(c) => centre[eye] = c,
                Err(why) if !failed[eye] => {
                    lines.push(format!("Eyeball map {state}: {why}"));
                    self.outcome = Some(self.not_taken("other", [false; 2], misses));
                    return lines;
                }
                // (the kept map's own centre, as it was)
                Err(_) => {}
            }
        }
        new[0].center = centre[0];
        new[1].center = centre[1];
        let fmt = |eye: usize| misses[eye].map_or("-".to_owned(), |m| format!("{m:.2}"));
        if one {
            let kept = failed.iter().position(|f| *f).unwrap_or(0);
            lines.push(format!(
                "Eyeball map fitted for the {} eye only ({}, misses its dots by {} deg); the {} eye's map kept as it was: \
                 {}; centre L {:+.2} {:+.2}, R {:+.2} {:+.2}",
                ["left", "right"][1 - kept],
                forms[1 - kept],
                fmt(1 - kept),
                ["left", "right"][kept],
                whys.join("; "),
                centre[0][0],
                centre[0][1],
                centre[1][0],
                centre[1][1]
            ));
            self.outcome = Some(FitOutcome { fitted: true, kept: true, reason: Some(reason), eyes, misses_deg: misses });
        } else {
            lines.push(format!(
                "Eyeball map fitted (L {}, R {}): misses its dots by L {}, R {} deg; centre L {:+.2} {:+.2}, R {:+.2} {:+.2}",
                forms[0],
                forms[1],
                fmt(0),
                fmt(1),
                centre[0][0],
                centre[0][1],
                centre[1][0],
                centre[1][1]
            ));
            self.outcome = Some(FitOutcome { fitted: true, kept: false, reason: None, eyes: [false; 2], misses_deg: misses });
        }
        self.maps = Some(new);
        lines.extend(self.save(&new));
        lines
    }
}

/// Write a file through a temporary one next to it, renamed over it.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("eyeball_map");
    let tmp = path.with_file_name(format!(".{name}.new"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up eye: its filter reads 0.8 of each angle plus an offset, slightly cross-coupled.
    fn reading(eye: usize, yaw: f64, pitch: f64) -> [f32; 2] {
        let [y, p] = eye_direction(yaw, pitch, eye);
        [(0.8 * y + 0.05 * p + 3.0) as f32, (0.8 * p - 0.03 * y - 2.0) as f32]
    }

    fn medians(eye_reading: impl Fn(usize, f64, f64) -> [f32; 2], dot: usize, n: u32) -> [Option<([f32; 2], u32)>; 2] {
        let (_, yaw, pitch) = DOTS[dot];
        [0, 1].map(|eye| Some((eye_reading(eye, yaw, pitch), n)))
    }

    #[test]
    fn the_dots_are_where_the_panel_puts_them() {
        // The left eye sees the centre dot a little to its right, the right eye to its left (2.0 deg at 0.9 m)
        let [l, r] = [eye_direction(0.0, 0.0, 0), eye_direction(0.0, 0.0, 1)];
        assert!((l[0] - 2.004).abs() < 0.01 && (r[0] + 2.004).abs() < 0.01 && l[1] == 0.0, "{l:?} {r:?}");
        let up = eye_direction(0.0, 15.0, 0);
        assert!((up[1] - 15.0).abs() < 1e-9, "{up:?}");
    }

    /// A whole fit's dots (DOTS 0..n) with this reading, then the eyes-shut step; the lines.
    fn whole_fit(store: &mut MapStore, eye_reading: impl Fn(usize, f64, f64) -> [f32; 2], n: usize) -> Vec<String> {
        let mut lines = Vec::new();
        for dot in 0..n {
            lines.extend(store.capture_done(DOTS[dot].0, medians(&eye_reading, dot, 120)));
        }
        lines.extend(store.capture_done(END_TARGET, [None; 2]));
        lines
    }

    #[test]
    fn a_filter_that_starts_over_mid_fit_gives_no_map_from_its_dots_before_and_after() {
        // A first fit on all nine dots (epochs 0 throughout): both maps
        let mut store = MapStore::default();
        let fit = |store: &mut MapStore, epochs: &dyn Fn(usize) -> [Option<u32>; 2], closed: [Option<u32>; 2]| {
            let mut lines = Vec::new();
            for dot in 0..9 {
                lines.extend(store.capture_done_in(DOTS[dot].0, medians(reading, dot, 120), epochs(dot)));
            }
            lines.extend(store.capture_done_in(END_TARGET, [None; 2], closed));
            lines
        };
        fit(&mut store, &|_| [Some(0); 2], [Some(0); 2]);
        let first = store.maps.expect("fitted");
        assert_eq!(store.outcome.take().map(|o| (o.fitted, o.kept)), Some((true, false)));
        // The next fit: the left eye's filter re-takes its angles during the up_right corner (on the headset on
        // 2026-11-17 at that corner) and reads 3 deg further right from then on: its later dots are left out, said
        // once, and its map is not made from the dots of either run (the old one kept, the panel told to fit again);
        // the right eye's map is made
        let after = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = reading(eye, yaw, pitch);
            [y + 3.0, p]
        };
        let mut lines = Vec::new();
        for dot in 0..9 {
            let (epochs, left) = match dot {
                0..=5 => ([Some(4), Some(7)], reading(0, DOTS[dot].1, DOTS[dot].2)),
                6 => ([None, Some(7)], after(0, DOTS[dot].1, DOTS[dot].2)),
                _ => ([Some(5), Some(7)], after(0, DOTS[dot].1, DOTS[dot].2)),
            };
            let mut m = medians(reading, dot, 120);
            m[0] = Some((left, 120));
            lines.extend(store.capture_done_in(DOTS[dot].0, m, epochs));
        }
        let said: Vec<&String> = lines.iter().filter(|l| l.contains("started over")).collect();
        assert_eq!(said.len(), 1, "{lines:?}");
        let why = "the left eye's filter started over or re-took its angles since the centre dot";
        assert!(said[0].contains(why), "{said:?}");
        assert!(said[0].contains("its up_right dot and the rest of this fit left out for it"), "{said:?}");
        // (no "not counted" lines for the dots it was left out of: said once above)
        assert!(!lines.iter().any(|l| l.contains("not counted")), "{lines:?}");
        let lines = store.capture_done_in(END_TARGET, [None; 2], [Some(5), Some(7)]);
        let maps = store.maps.expect("maps");
        assert_eq!(maps[0].yaw, first[0].yaw, "{lines:?}");
        assert!(lines[0].contains("fitted for the right eye only"), "{lines:?}");
        let why = "the left eye's filter started over or re-took its angles during this fit";
        assert!(lines[0].contains(why), "{lines:?}");
        let outcome = store.outcome.take().expect("an outcome");
        assert!(outcome.fitted && outcome.kept, "{outcome:?}");
        assert!(outcome.reason == Some("not_settled") && outcome.eyes == [true, false], "{outcome:?}");
        // A filter that started over after the last dot (between it and the eyes-shut step) mixes no dot: both maps
        // made, and it is said
        let lines = fit(&mut store, &|_| [Some(5), Some(7)], [Some(5), Some(8)]);
        let outcome = store.outcome.take().expect("an outcome");
        assert!(outcome.fitted && !outcome.kept && outcome.reason.is_none(), "{outcome:?}");
        let why = "the right eye's filter started over or re-took its angles after the last dot of this fit";
        assert!(lines.iter().any(|l| l.contains(why)), "{lines:?}");
        // ...and one that started over among the centre dot's counted samples: that eye's centre left out, said in the
        // dot's own line, so neither its map nor its centre are made from this fit
        let during = |dot: usize| if dot == 0 { [Some(5), None] } else { [Some(5), Some(9)] };
        let lines = fit(&mut store, &during, [Some(5), Some(9)]);
        let said: Vec<&String> = lines.iter().filter(|l| l.contains("not counted")).collect();
        assert_eq!(said.len(), 1, "{lines:?}");
        let why = "Eyeball map: the right eye not counted at the center dot: L 120 samples of a settled filter, R its \
                   filter started over or re-took its angles during it";
        assert!(said[0].starts_with(why), "{said:?}");
        assert!(said[0].contains("the centre is kept as it was, for both eyes"), "{said:?}");
        let outcome = store.outcome.take().expect("an outcome");
        assert!(outcome.reason == Some("not_settled") && outcome.eyes == [false, true], "{outcome:?}");
    }

    #[test]
    fn a_re_center_with_an_eye_that_started_over_moves_neither_centre() {
        let mut store = MapStore::default();
        for dot in 0..5 {
            store.capture_done(DOTS[dot].0, medians(reading, dot, 120));
        }
        store.capture_done(END_TARGET, [None; 2]);
        let before = store.maps.expect("fitted");
        // The left eye's filter re-took its angles among the re-center's samples, the right one is short of samples
        let mut m = medians(reading, 0, 120);
        m[1] = Some((reading(1, 0.0, 0.0), 10));
        let lines = store.capture_done_in("center", m, [None, Some(0)]);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let why = "Eyeball map: neither eye counted at the center dot: L its filter started over or re-took its angles \
                   during it, R 10 samples of a settled filter";
        assert!(lines[0].starts_with(why), "{lines:?}");
        let kept = "the centre is kept as it was, for both eyes (a re-center moves both or neither). Re-center again";
        assert!(lines[0].contains(kept), "{lines:?}");
        assert_eq!(store.maps, Some(before));
    }

    #[test]
    fn each_input_has_its_map_in_a_file_of_its_own() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-eyeball-input-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let pupil = dir.join("eyeball_map_pupil");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(path_for(&path, EyeballInput::Pupil), pupil);
        assert_eq!(path_for(&path, EyeballInput::Filter), path);
        // A filter map (as every file from before: no input line)
        let (mut store, _) = MapStore::load(Some(path.clone()));
        whole_fit(&mut store, reading, 5);
        let filter = store.maps.expect("fitted");
        let filter_text = std::fs::read_to_string(&path).unwrap();
        assert!(!filter_text.contains("input="));
        // Asked for "pupil": no map yet, said with its file; a re-center does nothing
        let line = store.set_input(EyeballInput::Pupil).expect("said");
        assert!(line.starts_with("eyeball_input \"pupil\": Eyeball map (pupil): none yet") && line.contains("eyeball_map_pupil"), "{line}");
        assert!(store.maps.is_none());
        assert!(store.capture_done("center", medians(reading, 0, 120)).is_empty());
        // A whole fit with "pupil": its own file, the filter's untouched
        let shifted = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = reading(eye, yaw, pitch);
            [y + 1.0, p]
        };
        whole_fit(&mut store, shifted, 5);
        let ray = store.maps.expect("fitted");
        assert_ne!(ray, filter);
        assert!(std::fs::read_to_string(&pupil).unwrap().contains("input=pupil"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), filter_text);
        // Back to "filter": its map again, no fit needed; and to "pupil" again
        assert!(store.set_input(EyeballInput::Filter).is_some_and(|l| l.contains("used again")));
        assert_eq!(store.maps, Some(filter));
        store.set_input(EyeballInput::Pupil);
        assert_eq!(store.maps, Some(ray));
        // Started afresh with "pupil" asked for: the filter's file is read (and said), then the pupil's
        let (mut again, line) = MapStore::load(Some(path.clone()));
        assert!(line.starts_with("Eyeball map read from"), "{line}");
        let line = again.set_input(EyeballInput::Pupil).expect("said");
        assert!(line.contains("Eyeball map (pupil) read from") && line.contains("eyeball_map_pupil"), "{line}");
        assert_eq!(again.maps, Some(ray));
        // A pupil map in the filter's file (as 4bb0d84 wrote it) is not read as a filter map
        std::fs::copy(&pupil, &path).unwrap();
        let (old, line) = MapStore::load(Some(path.clone()));
        assert!(old.maps.is_none() && line.contains("holds a map for \"pupil\", not read"), "{line}");
        // A replay never writes either file
        let (mut replay, _) = MapStore::load(Some(path.clone()));
        replay = replay.read_only();
        replay.set_input(EyeballInput::Pupil);
        whole_fit(&mut replay, reading, 5);
        assert_eq!(std::fs::read_to_string(&pupil).unwrap(), std::fs::read_to_string(&path).unwrap());
        // An input this version doesn't know: no map
        assert_eq!(parse_input("input=glint\n"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn maps_whose_file_was_removed_are_taken_out_of_use() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-eyeball-forget-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let pupil = dir.join("eyeball_map_pupil");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Both inputs fitted and saved, the filter's in use
        let (mut store, _) = MapStore::load(Some(path.clone()));
        whole_fit(&mut store, reading, 5);
        store.set_input(EyeballInput::Pupil);
        whole_fit(&mut store, reading, 5);
        store.set_input(EyeballInput::Filter);
        assert!(store.maps.is_some() && path.exists() && pupil.exists());
        // Nothing removed: nothing changes
        assert!(store.forget_removed().is_empty());
        assert!(store.maps.is_some());
        // The panel's Reset removes both files: both inputs' maps go, said once each
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&pupil).unwrap();
        let lines = store.forget_removed();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("Eyeball map: ") && lines[0].contains("was removed"), "{lines:?}");
        assert!(lines[1].starts_with("Eyeball map (pupil): "), "{lines:?}");
        assert!(store.maps.is_none());
        assert!(store.set_input(EyeballInput::Pupil).is_some_and(|line| line.contains("none yet")));
        assert!(store.maps.is_none());
        store.set_input(EyeballInput::Filter);
        assert!(store.forget_removed().is_empty());
        // A dot set in progress is dropped too: its eyes-shut step makes nothing
        whole_fit(&mut store, reading, 5);
        assert!(store.maps.is_some());
        store.capture_done("center", medians(reading, 0, 120));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(store.forget_removed().len(), 1);
        assert!(store.capture_done(END_TARGET, [None, None]).is_empty());
        assert!(store.maps.is_none());
        // The next whole fit makes and saves new ones
        whole_fit(&mut store, reading, 5);
        assert!(store.maps.is_some() && path.exists());
        // A replay never forgets (nor writes)
        let (mut replay, _) = MapStore::load(Some(path.clone()));
        replay = replay.read_only();
        std::fs::remove_file(&path).unwrap();
        assert!(replay.forget_removed().is_empty() && replay.maps.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_whole_fit_makes_the_maps_and_a_re_center_moves_only_the_centre() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-eyeball-map-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_dir_all(&dir);
        let (mut store, line) = MapStore::load(Some(path.clone()));
        assert!(store.maps.is_none() && line.contains("none yet"), "{line}");
        // The five dots in the panel's order (the Valve source's fit, no corners): nothing until the eyes-shut step,
        // then the affine map
        for dot in 0..5 {
            assert!(store.capture_done(DOTS[dot].0, medians(reading, dot, 120)).is_empty());
        }
        assert!(store.maps.is_none() && store.outcome.is_none());
        let lines = store.capture_done(END_TARGET, [None; 2]);
        let maps = store.maps.expect("fitted");
        assert!(lines[0].starts_with("Eyeball map fitted (L affine, R affine): misses its dots by L 0.00"), "{lines:?}");
        assert_eq!(maps.map(|m| m.quad), [crate::pupil::NO_QUAD; 2]);
        let outcome = store.outcome.take().expect("an outcome");
        assert!(outcome.fitted && outcome.reason.is_none() && outcome.misses_deg.iter().all(|m| m.is_some_and(|m| m < 0.01)));
        assert!(lines.last().unwrap().starts_with("Eyeball map saved to"));
        // A second eyes-shut try of the same fit: nothing more
        assert!(store.capture_done(END_TARGET, [None; 2]).is_empty() && store.outcome.is_none());
        // The map puts each eye's readings where it looked, the centre included
        for eye in 0..2 {
            for (_, yaw, pitch) in DOTS {
                let got = maps[eye].apply(reading(eye, yaw, pitch));
                let want = eye_direction(yaw, pitch, eye);
                assert!((f64::from(got[0]) - want[0]).abs() < 0.01 && (f64::from(got[1]) - want[1]).abs() < 0.01);
            }
        }
        // Read back from the file
        let (again, line) = MapStore::load(Some(path.clone()));
        assert_eq!(again.maps, Some(maps));
        assert!(line.starts_with("Eyeball map read from"));
        // A re-center after the headset sat differently (every reading 2 deg further right): only the centre moves
        let shifted = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = reading(eye, yaw, pitch);
            [y + 2.0, p]
        };
        let lines = store.capture_done("center", medians(shifted, 0, 60));
        assert!(lines[0].starts_with("Eyeball map: centre L"), "{lines:?}");
        let recentred = store.maps.unwrap();
        for eye in 0..2 {
            assert_eq!((recentred[eye].yaw, recentred[eye].pitch), (maps[eye].yaw, maps[eye].pitch));
            let got = recentred[eye].apply(shifted(eye, 0.0, 0.0));
            let want = eye_direction(0.0, 0.0, eye);
            assert!((f64::from(got[0]) - want[0]).abs() < 0.01, "{got:?} {want:?}");
        }
        // Too few samples of a settled filter at a dot: said plainly, nothing changed; a set without one of its five
        // dots fits nothing, and its eyes-shut step says so
        store.capture_done("center", medians(shifted, 0, 120));
        let recentred = store.maps.unwrap();
        let mut one = medians(reading, 1, 120);
        one[1] = Some((one[1].unwrap().0, 10));
        let lines = store.capture_done("up", one);
        assert_eq!(
            lines,
            vec![
                "Eyeball map: the right eye not counted at the up dot: 120 and 10 samples of a settled filter (L, R; needs \
                 30); this fit makes no eyeball map (the old one stays). Fit again once the journal's centre line says \
                 both eyes have settled"
                    .to_owned()
            ]
        );
        assert_eq!(store.maps, Some(recentred));
        for dot in [2, 3, 4] {
            assert!(store.capture_done(DOTS[dot].0, medians(reading, dot, 120)).is_empty());
        }
        // ...for that eye: the left eye's new map is taken, the right eye keeps its own (with this fit's centre dot)
        let lines = store.capture_done(END_TARGET, [None; 2]);
        assert!(lines[0].starts_with("Eyeball map fitted for the left eye only (affine,"), "{lines:?}");
        assert!(lines[0].contains("the right eye's map kept as it was: no settled right eye at the up dot of this fit"), "{lines:?}");
        let maps = store.maps.unwrap();
        assert_eq!(maps[1], recentred[1]);
        assert_ne!(maps[0], recentred[0]);
        // ...and the outcome says so: fitted for one eye, the right eye kept, not settled
        let outcome = store.outcome.take().unwrap();
        assert!(outcome.fitted && outcome.kept && outcome.reason == Some("not_settled") && outcome.eyes == [false, true]);
        assert!(outcome.misses_deg[0].is_some() && outcome.misses_deg[1].is_none());
        // Without an old map, one eye's map alone is not taken (both eyes need one)
        let mut first = MapStore::default();
        for dot in 0..5 {
            let mut m = medians(reading, dot, 120);
            if dot == 1 {
                m[1] = Some((m[1].unwrap().0, 10));
            }
            first.capture_done(DOTS[dot].0, m);
        }
        let lines = first.capture_done(END_TARGET, [None; 2]);
        assert_eq!(lines, vec!["Eyeball map not made: no settled right eye at the up dot of this fit".to_owned()]);
        let outcome = first.outcome.unwrap();
        assert!(first.maps.is_none() && !outcome.fitted && !outcome.kept && outcome.eyes == [false, true]);
        store.maps = Some(recentred);
        // A centre dot without settled eyes keeps the centre
        let lines = store.capture_done("center", [None; 2]);
        assert!(lines[0].starts_with("Eyeball map: neither eye counted at the center dot"), "{lines:?}");
        assert!(lines[0].contains("0 and 0 samples") && lines[0].contains("the centre is kept as it was"), "{lines:?}");
        assert_eq!(store.maps, Some(recentred));
        // An eyes-shut step without a fit before it (no centre dot since the last): nothing
        let mut fresh = MapStore::default();
        assert!(fresh.capture_done(END_TARGET, [None; 2]).is_empty() && fresh.outcome.is_none());
        // A read-only store (the replay) never writes
        std::fs::remove_file(&path).unwrap();
        let (store, _) = MapStore::load(Some(path.clone()));
        let mut store = store.read_only();
        whole_fit(&mut store, reading, 9);
        assert!(store.maps.is_some() && !path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_eye_the_camera_saw_no_pupil_of_is_said_so_not_unsettled() {
        // The filter's store, told how many samples had each pupil seen: the right eye's pupil in none at the up dot
        // (the headset 2026-12-15 23:09-23:12: eyecam-rec found no pupil, and the fit said the eyes hadn't settled)
        let mut store = MapStore::default();
        for dot in 0..5 {
            let mut m = medians(reading, dot, 120);
            let mut seen = [120, 120];
            if dot == 1 {
                m[1] = None;
                seen[1] = 0;
            }
            store.pupils_seen(seen);
            let lines = store.capture_done(DOTS[dot].0, m);
            if dot == 1 {
                assert_eq!(lines.len(), 1, "{lines:?}");
                assert!(lines[0].starts_with("Eyeball map: the right eye not counted at the up dot: 120 and 0 samples of a \
                                              settled filter (L, R; needs 30) (the eye camera saw the pupil in 120 and 0 \
                                              samples);"), "{lines:?}");
                assert!(lines[0].ends_with("The eye camera saw no pupil: fit again once the journal's \"Eyeball source\" \
                                            lines show the pupils (not \"no pupil\" nearly all the time); re-seating the \
                                            headset may help"), "{lines:?}");
            } else {
                assert!(lines.is_empty(), "{lines:?}");
            }
        }
        let lines = store.capture_done(END_TARGET, [None; 2]);
        assert_eq!(lines, vec!["Eyeball map not made: the eye camera saw no right pupil at the up dot of this fit".to_owned()]);
        let outcome = store.outcome.take().unwrap();
        assert!(outcome.reason == Some("no_pupil") && outcome.eyes == [false, true] && !outcome.kept, "{outcome:?}");
        // The pupil seen but the filter not settled: as before
        let mut store = MapStore::default();
        for dot in 0..5 {
            let mut m = medians(reading, dot, 120);
            if dot == 1 {
                m[1] = Some((m[1].unwrap().0, 10));
            }
            store.pupils_seen([120, 120]);
            store.capture_done(DOTS[dot].0, m);
        }
        let lines = store.capture_done(END_TARGET, [None; 2]);
        assert_eq!(lines, vec!["Eyeball map not made: no settled right eye at the up dot of this fit".to_owned()]);
        assert_eq!(store.outcome.unwrap().reason, Some("not_settled"));
        // One eye without its pupil, the other unsettled: the missing pupil is the reason given (the thing to fix)
        let mut store = MapStore::default();
        for dot in 0..5 {
            let mut m = medians(reading, dot, 120);
            let mut seen = [120, 120];
            if dot == 2 {
                m = [None, Some((m[1].unwrap().0, 10))];
                seen[0] = 3;
            }
            store.pupils_seen(seen);
            store.capture_done(DOTS[dot].0, m);
        }
        store.capture_done(END_TARGET, [None; 2]);
        let outcome = store.outcome.unwrap();
        assert!(outcome.reason == Some("no_pupil") && outcome.eyes == [true, false], "{outcome:?}");
        // The pupil map's store: its samples are the pupils seen, said so, and too few is "no_pupil"
        let mut pupil = MapStore { now: EyeballInput::Pupil, ..MapStore::default() };
        for dot in 0..5 {
            let mut m = medians(reading, dot, 120);
            if dot == 1 {
                m[1] = Some((m[1].unwrap().0, 10));
            }
            let lines = pupil.capture_done(DOTS[dot].0, m);
            if dot == 1 {
                assert!(lines[0].starts_with("Eyeball map: the right eye not counted at the up dot: 120 and 10 samples \
                                              with the pupil seen (L, R; needs 30);"), "{lines:?}");
                assert!(lines[0].contains("The eye camera saw no pupil"), "{lines:?}");
            }
        }
        let lines = pupil.capture_done(END_TARGET, [None; 2]);
        assert_eq!(lines, vec!["Eyeball map not made: the eye camera saw no right pupil at the up dot of this fit".to_owned()]);
        assert_eq!(pupil.outcome.unwrap().reason, Some("no_pupil"));
        // A whole fit with every pupil seen (the pupil map's store, or the filter's told so): fitted, no reason
        let mut pupil = MapStore { now: EyeballInput::Pupil, ..MapStore::default() };
        whole_fit(&mut pupil, reading, 9);
        assert!(pupil.outcome.is_some_and(|o| o.fitted && o.reason.is_none()), "{:?}", pupil.outcome);
    }

    /// A made-up eye whose angles bend: pitch with yaw² and yaw with yaw·pitch (as the right eye's on the headset), which
    /// an affine map can't follow.
    fn bent(eye: usize, yaw: f64, pitch: f64) -> [f32; 2] {
        let [y, p] = eye_direction(yaw, pitch, eye);
        [(0.8 * y + 0.004 * y * p + 3.0) as f32, (0.8 * p - 0.012 * y * y - 2.0) as f32]
    }

    #[test]
    fn nine_dots_make_a_quadratic_map_that_follows_bent_angles() {
        let mut store = MapStore::default();
        let lines = whole_fit(&mut store, bent, 9);
        assert!(lines[0].starts_with("Eyeball map fitted (L q9, R q9): misses its dots by L 0.3"), "{lines:?}");
        let maps = store.maps.unwrap();
        assert!(maps.iter().all(|m| m.quad != crate::pupil::NO_QUAD));
        // Between the dots too (the gaze check's inner ring), each eye within 0.6 deg (the made-up bend isn't exactly
        // quadratic the other way round)
        for eye in 0..2 {
            for (yaw, pitch) in [(10.0, 7.5), (-10.0, -7.5), (10.0, 0.0), (0.0, 0.0)] {
                let got = maps[eye].apply(bent(eye, yaw, pitch));
                let want = eye_direction(yaw, pitch, eye);
                assert!((f64::from(got[0]) - want[0]).hypot(f64::from(got[1]) - want[1]) < 0.6, "{eye} {yaw} {pitch}: {got:?}");
            }
        }
        // The same angles on five dots: the affine map misses (the bend is about 4.8 deg at the side dots)
        let mut five = MapStore::default();
        let lines = whole_fit(&mut five, bent, 5);
        let affine = five.maps.map(|m| m[0]).filter(|_| lines[0].contains("affine"));
        let worse = affine.map_or(true, |map| {
            let got = map.apply(bent(0, 20.0, 15.0));
            let want = eye_direction(20.0, 15.0, 0);
            (f64::from(got[0]) - want[0]).hypot(f64::from(got[1]) - want[1]) > 1.0
        });
        assert!(worse, "{lines:?}");
        // The file keeps the form and its terms, and reads back the same
        let text = format_maps(&maps, EyeballInput::Filter);
        assert!(text.contains("form_left=q9") && text.contains("quad_pitch_right="), "{text}");
        assert_eq!(parse_maps(&text), Some(maps));
    }

    #[test]
    fn the_pupil_maps_re_center_moves_its_input_and_the_file_keeps_it_readable_from_before() {
        // A pupil map from nine bent dots; re-centred with every reading 3 deg right and 2 down of the fit's
        let (mut store, _) = MapStore::load_input(None, EyeballInput::Pupil);
        whole_fit(&mut store, bent, 9);
        let fitted = store.maps.unwrap();
        let moved = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = bent(eye, yaw, pitch);
            [y + 3.0, p - 2.0]
        };
        let lines = store.capture_done("center", medians(moved, 0, 120));
        assert!(lines[0].starts_with("Eyeball map (pupil): centre on its input L +3.00 -2.00, R +3.00 -2.00"), "{lines:?}");
        let maps = store.maps.unwrap();
        for eye in 0..2 {
            // Only the input centre moved; every dot maps as the fit did
            assert_eq!(EyeMap { input_center: [0.0; 2], ..maps[eye] }, fitted[eye]);
            for (_, yaw, pitch) in DOTS {
                let (a, b) = (maps[eye].apply(moved(eye, yaw, pitch)), fitted[eye].apply(bent(eye, yaw, pitch)));
                assert!((a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3, "{eye}: {a:?} {b:?}");
            }
        }
        // A second re-center starts from the map, not from the last centre
        store.capture_done("center", medians(bent, 0, 120));
        let back = store.maps.unwrap();
        assert!(back.iter().all(|m| m.input_center.iter().all(|c| c.abs() < 1e-3)), "{back:?}");
        store.capture_done("center", medians(moved, 0, 120));
        // The file: the input centre on lines of its own, read back; without them (as a build from before reads it)
        // the map as fitted
        let text = format_maps(&maps, EyeballInput::Pupil);
        assert!(text.contains("\ninput_center_left=") && text.contains("\ninput_center_right="), "{text}");
        assert_eq!(parse_maps(&text), Some(maps));
        let before: String = text.lines().filter(|l| !l.starts_with("input_center_")).map(|l| format!("{l}\n")).collect();
        assert_eq!(parse_maps(&before), Some(fitted));
        // The filter's maps never write the line, and their re-center stays on the output
        let mut filter = MapStore::default();
        whole_fit(&mut filter, bent, 9);
        filter.capture_done("center", medians(moved, 0, 120));
        let f = filter.maps.unwrap();
        assert!(f.iter().all(|m| m.input_center == [0.0; 2] && m.center != [0.0; 2]));
        assert!(!format_maps(&f, EyeballInput::Filter).contains("input_center"));
        // Too far: the centre kept
        let far = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = bent(eye, yaw, pitch);
            [y + 30.0, p]
        };
        let last = store.maps;
        let kept = store.capture_done("center", medians(far, 0, 120));
        assert!(kept[0].starts_with("Eyeball map (pupil): centre kept: the left eye's"), "{kept:?}");
        assert_eq!(store.maps, last);
    }

    /// A recording's pupil map and re-centers through this file's own code (for a replay of the study's recordings):
    /// RECENTRE_CASE names a JSON file with "fit" ([yaw, pitch, u, v] per dot, per eye), "centres" ([t, [u, v] left,
    /// [u, v] right] in time order) and "samples" ([t, u, v] per eye); "out" gets each sample's mapped gaze (eye, t,
    /// yaw, pitch) with the re-centers before it taken. cargo test --release recentre_harness -- --ignored
    #[test]
    #[ignore]
    fn recentre_harness() {
        let Ok(path) = std::env::var("RECENTRE_CASE") else { return };
        let case: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let nums = |v: &serde_json::Value| -> Vec<f64> {
            v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()
        };
        let (mut store, _) = MapStore::load_input(None, EyeballInput::Pupil);
        let mut dots = [[None; 2]; 9];
        for eye in 0..2 {
            for d in case["fit"][eye].as_array().unwrap() {
                let d = nums(d);
                if let Some(i) = DOTS.iter().position(|(_, y, p)| *y == d[0] && *p == d[1]) {
                    dots[i][eye] = Some(([d[2] as f32, d[3] as f32], 120));
                }
            }
        }
        for (i, (name, ..)) in DOTS.iter().enumerate() {
            store.capture_done(name, dots[i]);
        }
        for line in store.capture_done(END_TARGET, [None; 2]) {
            eprintln!("{line}");
        }
        let centres: Vec<(f64, [Option<([f32; 2], u32)>; 2])> = case["centres"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let eye = |k: usize| {
                    let v = nums(&c[k]);
                    v.iter().all(|x| x.is_finite()).then(|| ([v[0] as f32, v[1] as f32], 120))
                };
                (c[0].as_f64().unwrap(), [eye(1), eye(2)])
            })
            .collect();
        let samples: [Vec<Vec<f64>>; 2] = [0, 1].map(|eye| case["samples"][eye].as_array().unwrap().iter().map(nums).collect());
        // Both eyes' samples in time order, the re-centers taken as their time comes
        let mut all: Vec<(f64, usize, [f64; 2])> =
            (0..2).flat_map(|eye| samples[eye].iter().map(move |s| (s[0], eye, [s[1], s[2]]))).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut next = 0;
        let mut out = String::from("eye,t,yaw,pitch\n");
        for (t, eye, [u, v]) in all {
            while next < centres.len() && centres[next].0 <= t {
                for line in store.capture_done("center", centres[next].1) {
                    eprintln!("t {:.3}: {line}", centres[next].0);
                }
                next += 1;
            }
            let Some(maps) = store.maps else { continue };
            if u.is_finite() && v.is_finite() {
                let [y, p] = maps[eye].apply([u as f32, v as f32]);
                out += &format!("{},{t:.6},{y},{p}\n", ["L", "R"][eye]);
            }
        }
        std::fs::write(case["out"].as_str().unwrap(), out).unwrap();
    }

    #[test]
    fn one_bad_corner_is_left_out_and_too_few_dots_fall_back_to_affine() {
        // The left eye frozen at the up-left corner (its angles still those of the centre dot)
        let frozen = |eye: usize, yaw: f64, pitch: f64| {
            if eye == 0 && yaw < -10.0 && pitch > 10.0 { bent(eye, 0.0, 0.0) } else { bent(eye, yaw, pitch) }
        };
        let medians9 = |eye: usize, f: &dyn Fn(usize, f64, f64) -> [f32; 2]| DOTS.map(|(_, y, p)| Some(f(eye, y, p)));
        let fit = fit_eye_q9(&medians9(0, &frozen), 0).unwrap();
        assert_eq!(fit.dropped, vec![5], "{fit:?}");
        assert!(fit.rms < 0.5, "{fit:?}");
        // The right eye has nothing to leave out
        assert!(fit_eye_q9(&medians9(1, &frozen), 1).unwrap().dropped.is_empty());
        // Without leaving it out the fit would be far off (what the drop is for)
        let all: Vec<_> = (0..9).map(|i| (frozen(0, DOTS[i].1, DOTS[i].2), eye_direction(DOTS[i].1, DOTS[i].2, 0))).collect();
        assert!(rms_of(&q9_solve(&all).unwrap(), &all) > 2.0);
        // A whole fit with it: the left eye's map made without that corner, said in the journal
        let mut store = MapStore::default();
        let lines = whole_fit(&mut store, frozen, 9);
        assert!(lines[0].starts_with("Eyeball map fitted (L q9 without up_left, R q9)"), "{lines:?}");
        // One corner missing for an eye (not settled there): 8 dots, still Q9 (none left out then); two: the five dots'
        // affine map; a corner that isn't a number counts as missing (the same count as q9_fit's)
        let mut eight = medians9(1, &bent);
        eight[6] = None;
        let fit = fit_eye_q9(&eight, 1).unwrap();
        assert!(fit.dropped.is_empty() && fit_eye_any(&eight, 1).unwrap().2 == "q9");
        eight[7] = None;
        let (_, _, form) = fit_eye_any(&eight, 1).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(form, "affine");
        eight[7] = Some([f32::NAN, 1.0]);
        assert_eq!(fit_eye_any(&eight, 1).unwrap().2, "affine");
        // A whole fit whose corners didn't count (one eye unsettled at three corners): affine for that eye
        let mut store = MapStore::default();
        for dot in 0..9 {
            let mut m = medians(bent, dot, 120);
            if dot >= 6 {
                m[1] = Some((m[1].unwrap().0, 5));
            }
            store.capture_done(DOTS[dot].0, m);
        }
        let lines = store.capture_done(END_TARGET, [None; 2]);
        assert!(lines[0].starts_with("Eyeball map fitted (L q9, R affine)") || lines[0].contains("R affine"), "{lines:?}");
    }

    #[test]
    fn a_map_that_misses_its_dots_or_eyes_that_did_not_move_are_refused() {
        let mut store = MapStore::default();
        // The eyes did not move between the dots
        let still = |_eye: usize, _yaw: f64, _pitch: f64| [1.0f32, 2.0];
        whole_fit(&mut store, still, 5);
        assert!(store.maps.is_none());
        whole_fit(&mut store, still, 9);
        assert!(store.maps.is_none());
        // One dot 6.8 off in the right eye's reading (as an eye still settling): the map misses by about 3.3 degrees,
        // which the old limit of 4 let through and MAX_RMS_DEG refuses
        let medians5 = |shift: f32| {
            [0, 1, 2, 3, 4].map(|d| {
                let r = reading(1, DOTS[d].1, DOTS[d].2);
                if d == 0 { [r[0] + shift, r[1]] } else { r }
            })
        };
        let err = fit_eye(&medians5(6.8), 1).unwrap_err();
        assert!(err.contains("misses its dots by 3.3 deg (at most 3)"), "{err}");
        assert!(fit_eye(&medians5(4.0), 1).is_ok());
        // A wild reading at one dot: misses by far more than MAX_RMS_DEG
        let wild = |eye: usize, yaw: f64, pitch: f64| {
            let r = reading(eye, yaw, pitch);
            if yaw > 10.0 { [r[0] - 25.0, r[1] + 20.0] } else { r }
        };
        let lines = whole_fit(&mut store, wild, 5);
        assert!(store.maps.is_none() && lines.last().unwrap().contains("misses its dots"), "{lines:?}");
        // Its outcome: not made (no old map), both eyes' maps missed their dots, by how much; the journal names both
        let outcome = store.outcome.take().expect("an outcome");
        assert!(!outcome.fitted && !outcome.kept && outcome.reason == Some("misses") && outcome.eyes == [true, true]);
        assert!(outcome.misses_deg.iter().all(|m| m.is_some_and(|m| m > MAX_RMS_DEG)), "{outcome:?}");
        assert!(lines[0].contains("the left eye's map misses") && lines[0].contains("the right eye's map misses"), "{lines:?}");
        // One eye only (the right one 6.8° off at the centre dot), with an old map: kept, the right eye, its misses; the
        // journal names only that eye (what the outcome says)
        store.maps = Some([fit_eye(&[0, 1, 2, 3, 4].map(|d| reading(0, DOTS[d].1, DOTS[d].2)), 0).unwrap().0; 2]);
        let off = |eye: usize, yaw: f64, pitch: f64| {
            let r = reading(eye, yaw, pitch);
            if eye == 1 && yaw == 0.0 && pitch == 0.0 { [r[0] + 6.8, r[1]] } else { r }
        };
        let before = store.maps.unwrap();
        let lines = whole_fit(&mut store, off, 5);
        let outcome = store.outcome.take().expect("an outcome");
        // (the left eye's new map taken, the right eye's old one kept: a fit for one eye)
        assert!(outcome.fitted && outcome.kept && outcome.reason == Some("misses") && outcome.eyes == [false, true]);
        assert!(outcome.misses_deg[0].is_some_and(|m| m < 0.01) && outcome.misses_deg[1].is_some_and(|m| m > 3.0));
        let fitted = lines.iter().find(|l| l.starts_with("Eyeball map fitted")).unwrap();
        assert!(fitted.starts_with("Eyeball map fitted for the left eye only") && fitted.contains("the right eye's map misses"), "{lines:?}");
        assert_eq!((store.maps.unwrap()[1].yaw, store.maps.unwrap()[1].pitch), (before[1].yaw, before[1].pitch));
        // A mixed failure: the left eye's angles didn't move, the right eye's map missed: both said, the outcome is the
        // misses of the right eye
        let mixed = |eye: usize, yaw: f64, pitch: f64| if eye == 0 { [1.0, 2.0] } else { off(eye, yaw, pitch) };
        let lines = whole_fit(&mut store, mixed, 5);
        let outcome = store.outcome.take().expect("an outcome");
        assert!(outcome.reason == Some("misses") && outcome.eyes == [false, true], "{outcome:?}");
        let last = lines.last().unwrap();
        assert!(last.contains("the left eye's angles hardly moved") && last.contains("the right eye's map misses"), "{lines:?}");
        // The last of the five without a settled eye: not settled, that eye
        for dot in 0..4 {
            store.capture_done(DOTS[dot].0, medians(reading, dot, 120));
        }
        let mut right = medians(reading, 4, 120);
        right[0] = Some((right[0].unwrap().0, 5));
        store.capture_done("right", right);
        store.capture_done(END_TARGET, [None; 2]);
        assert_eq!(store.outcome.map(|o| (o.reason, o.eyes, o.kept)), Some((Some("not_settled"), [true, false], true)));
        // A centre too far is not taken
        let maps = [fit_eye(&[0, 1, 2, 3, 4].map(|d| reading(0, DOTS[d].1, DOTS[d].2)), 0).unwrap().0; 2];
        assert!(centers(&maps, [[60.0, 0.0], [3.0, -2.0]]).unwrap_err().contains("left eye's centre"));
    }

    #[test]
    fn a_q9_map_has_its_own_misses_limit() {
        // Eight dots (a corner not counted: none can be left out then), each reading pushed by `scale` times a shape
        // no quadratic map can take up (u²v² sideways, u v² up and down on the dots' -1, 0, 1 grid): how far the Q9 map
        // then misses its dots, and whether it is taken
        let pushed = |scale: f64| {
            DOTS.iter().enumerate().map(|(i, (_, y, p))| {
                let r = bent(1, *y, *p);
                let (u, v) = (y / 20.0, p / 15.0);
                (i < 8).then_some([r[0] + (scale * u * u * v * v) as f32, r[1] + (scale * u * v * v) as f32])
            }).collect::<Vec<_>>()
        };
        let medians = |scale: f64| -> [Option<[f32; 2]>; 9] { pushed(scale).try_into().unwrap() };
        // The push that makes it miss by `rms` (the misses grow with the push)
        let at = |rms: f64| {
            let (mut lo, mut hi) = (0.0, 40.0);
            for _ in 0..60 {
                let mid = (lo + hi) / 2.0;
                if q9_fit(&medians(mid), 1, false).unwrap().rms < rms { lo = mid } else { hi = mid }
            }
            medians(lo)
        };
        // 4.5 deg: beyond the affine map's 3, taken for Q9 (none left out); 6: refused, with its misses
        let taken = fit_eye_q9(&at(4.5), 1).unwrap();
        assert!((taken.rms - 4.5).abs() < 0.01 && taken.dropped.is_empty(), "{taken:?}");
        assert!(taken.rms > MAX_RMS_DEG && Q9_MAX_RMS_DEG == 5.0);
        let (why, misses) = fit_eye_q9(&at(6.0), 1).unwrap_err();
        assert!(why.contains("misses its dots by 6.0 deg (at most 5)") && misses.is_some_and(|m| (m - 6.0).abs() < 0.01), "{why}");
    }

    #[test]
    fn a_q9_map_goes_on_by_its_tangent_past_its_dots() {
        let medians9 = DOTS.map(|(_, y, p)| Some(bent(1, y, p)));
        let fit = fit_eye_q9(&medians9, 1).unwrap();
        assert!(fit.one_way, "{fit:?}");
        let map = fit.map;
        let [[u0, u1], [v0, v1]] = map.bounds.expect("a box");
        // The box: the dots' range of the filter's angles, and the margin
        let reading = |yaw: f64, pitch: f64| bent(1, yaw, pitch);
        assert!((f64::from(u1) - f64::from(reading(20.0, 15.0)[0].max(reading(20.0, -15.0)[0])) - BOX_MARGIN_DEG).abs() < 1e-3);
        assert!(u0 < reading(-20.0, 0.0)[0] && v1 > reading(0.0, 15.0)[1]);
        // Inside it, the quadratic as fitted
        let inside = reading(10.0, 7.5);
        assert_eq!(map.apply(inside), EyeMap { bounds: None, ..map }.apply(inside));
        // Continuous at its edge, each way
        for edge in [[u1, 0.0], [u0, 0.0], [0.0, v1], [0.0, v0], [u1, v1]] {
            let a = map.apply([edge[0] - 0.001, edge[1] - 0.001]);
            let b = map.apply([edge[0] + 0.001, edge[1] + 0.001]);
            assert!((a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01, "{edge:?}: {a:?} {b:?}");
        }
        // Far looks (30-40 deg each way): the mapped gaze keeps going the same way, never back, and lands near the look
        // (the made-up eye bends a little, so within a few degrees)
        let mut last = [f32::NEG_INFINITY; 2];
        for yaw in [20.0, 25.0, 30.0, 35.0, 40.0] {
            let [y, _] = map.apply(reading(yaw, 0.0));
            assert!(y > last[0], "{yaw}: {y} after {}", last[0]);
            last[0] = y;
        }
        for pitch in [15.0, 20.0, 25.0, 30.0, 35.0] {
            let [_, p] = map.apply(reading(0.0, pitch));
            assert!(p > last[1], "{pitch}: {p} after {}", last[1]);
            last[1] = p;
        }
        for (yaw, pitch) in [(40.0, 0.0), (-40.0, 0.0), (0.0, 30.0), (0.0, -30.0), (35.0, 30.0), (-35.0, -30.0)] {
            let [y, p] = map.apply(reading(yaw, pitch));
            let want = eye_direction(yaw, pitch, 1);
            assert!((f64::from(y) - want[0]).abs() < 6.0 && (f64::from(p) - want[1]).abs() < 6.0, "{yaw} {pitch}: {y} {p}");
        }
        // Without the box the same quadratic would turn back far out (what the box is for), on a map whose yaw bends
        // over: its slope falls with u
        let over = EyeMap { quad: [[-0.02, 0.0, 0.0], [0.0; 3]], ..map };
        let unboxed = EyeMap { bounds: None, ..over };
        let far = |m: &EyeMap, u: f32| m.apply([u, 0.0])[0];
        assert!(far(&unboxed, 70.0) < far(&unboxed, 50.0));
        assert!(far(&over, 70.0) >= far(&over, 50.0) || !q9_one_way(&over));
    }

    #[test]
    fn a_quadratic_that_turns_back_within_its_dots_gives_the_affine_map() {
        // A made-up eye whose sideways reading peaks inside the dots (its yaw slope changes sign there)
        let folded = |eye: usize, yaw: f64, pitch: f64| {
            let [y, p] = eye_direction(yaw, pitch, eye);
            [(0.8 * y - 0.05 * y * y + 3.0) as f32, (0.8 * p - 2.0) as f32]
        };
        let medians9 = DOTS.map(|(_, y, p)| Some(folded(0, y, p)));
        let fit = fit_eye_q9(&medians9, 0).unwrap();
        assert!(!fit.one_way && !q9_one_way(&fit.map));
        let any = fit_eye_any(&medians9, 0);
        assert!(any.as_ref().map_or_else(|e| e.0.contains("left eye"), |(_, _, form)| form.starts_with("affine (the quadratic")), "{any:?}");
    }

    #[test]
    fn a_quadratic_that_flattens_out_within_its_dots_is_not_steep() {
        // The made-up bent eye of the tangent test: Q9, steep enough everywhere in its box
        let bent9 = DOTS.map(|(_, y, p)| Some(bent(1, y, p)));
        let fit = fit_eye_q9(&bent9, 1).unwrap();
        assert!(fit.one_way && fit.steep, "{fit:?}");
        assert!(fit_eye_any(&bent9, 1).is_ok_and(|(_, _, form)| form == "q9"));
        // Its yaw bent so that it levels off towards one side of the box (the slope there a tenth of the middle's, still
        // rising): one way, yet not steep, and its tangent past that edge would hardly move
        let map = fit.map;
        let [[u0, u1], [v0, v1]] = map.bounds.unwrap();
        let (mid_u, mid_v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        let [[yu, _], _] = EyeMap { quad: crate::pupil::NO_QUAD, ..map }.slopes(mid_u, mid_v);
        // d yaw / d u = yu + 2 q (u - mid_u) once the linear term is moved to keep the middle's slope: q so that at u1
        // it is 0.1 of yu
        let q = (0.1 * yu - yu) / (2.0 * (u1 - mid_u));
        let flat = EyeMap {
            yaw: [map.yaw[0], yu - 2.0 * q * mid_u, 0.0],
            quad: [[q, 0.0, 0.0], map.quad[1]],
            ..map
        };
        assert!(q9_one_way(&flat), "{flat:?}");
        assert!(!q9_steep(&flat), "{flat:?}");
        let [[at_edge, _], _] = flat.slopes(u1, mid_v);
        let [[at_mid, _], _] = flat.slopes(mid_u, mid_v);
        assert!((at_edge / at_mid - 0.1).abs() < 1e-3, "{at_edge} {at_mid}");
        // Half of the middle's at the edge is steep enough
        let q = (0.5 * yu - yu) / (2.0 * (u1 - mid_u));
        let half = EyeMap { yaw: [map.yaw[0], yu - 2.0 * q * mid_u, 0.0], quad: [[q, 0.0, 0.0], map.quad[1]], ..map };
        assert!(q9_one_way(&half) && q9_steep(&half));
        // Without a box: nothing to say
        assert!(q9_steep(&EyeMap { bounds: None, ..flat }));
    }

    #[test]
    fn the_centre_dot_is_never_left_out() {
        // The left eye frozen at the centre dot (its angles those of the up-left corner): a bad dot, but the centre;
        // nothing is left out, and the fit says how far it misses
        let frozen = |yaw: f64, pitch: f64| if yaw == 0.0 && pitch == 0.0 { bent(0, -20.0, 15.0) } else { bent(0, yaw, pitch) };
        let medians9 = DOTS.map(|(_, y, p)| Some(frozen(y, p)));
        let fit = q9_fit(&medians9, 0, false).unwrap();
        assert!(!fit.dropped.contains(&0), "{fit:?}");
        // A bad corner instead is left out, alone (at most one, from nine)
        let corner = |yaw: f64, pitch: f64| if yaw < -10.0 && pitch > 10.0 { bent(0, 0.0, 0.0) } else { bent(0, yaw, pitch) };
        let fit = fit_eye_q9(&DOTS.map(|(_, y, p)| Some(corner(y, p))), 0).unwrap();
        assert_eq!(fit.dropped, vec![5]);
        // With eight dots, none is left out
        let mut eight = DOTS.map(|(_, y, p)| Some(corner(y, p)));
        eight[8] = None;
        assert!(q9_fit(&eight, 0, false).unwrap().dropped.is_empty());
    }

    #[test]
    fn a_q9_maps_box_is_kept_in_the_file() {
        let maps = [0, 1].map(|eye| fit_eye_q9(&DOTS.map(|(_, y, p)| Some(bent(eye, y, p))), eye).unwrap().map);
        let text = format_maps(&maps, EyeballInput::Filter);
        assert!(text.contains("box_left=") && text.contains("box_right="), "{text}");
        assert_eq!(parse_maps(&text), Some(maps));
        // A Q9 file from before the box: read without one (the map as it is everywhere, as then)
        let old: String = text.lines().filter(|l| !l.starts_with("box_")).map(|l| format!("{l}\n")).collect();
        let read = parse_maps(&old).unwrap();
        assert!(read.iter().all(|m| m.bounds.is_none() && m.quad != crate::pupil::NO_QUAD));
    }

    #[test]
    fn an_affine_file_from_before_the_corners_still_reads() {
        let text = "yaw_left=1 2 3\npitch_left=4 5 6\ncenter_left=0.5 -0.5\nyaw_right=1 2 3\npitch_right=4 5 6\n";
        let maps = parse_maps(text).unwrap();
        assert_eq!(maps[0].quad, crate::pupil::NO_QUAD);
        assert_eq!(maps[0].center, [0.5, -0.5]);
        // A q9 eye without its quadratic lines, or a form this doesn't know: not read
        assert!(parse_maps(&format!("{text}form_left=q9\n")).is_none());
        assert!(parse_maps(&format!("{text}form_left=cubic\n")).is_none());
        // What this writes for an affine map says so, and reads back
        let written = format_maps(&maps, EyeballInput::Filter);
        assert!(written.contains("form_left=affine") && !written.contains("quad_"));
        assert_eq!(parse_maps(&written), Some(maps));
    }


    /// The map forms on recorded medians (the eyeball-drift harness's, exported by fitcases_*.py to $FIT_CASES): the
    /// affine map on the five dots, Q9 on the nine without leaving any out, and Q9 as the code fits it (robust), each
    /// scored as the harness does. Run by hand: FIT_CASES=cases.json cargo test --release form_harness -- --ignored
    /// --nocapture
    #[test]
    #[ignore]
    fn form_harness() {
        let Ok(path) = std::env::var("FIT_CASES") else { return };
        let cases: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        // A case's dots: [yaw, pitch, a, b] (the target and the filter's median angles), by target
        let index = |yaw: f64, pitch: f64| DOTS.iter().position(|(_, y, p)| *y == yaw && *p == pitch);
        let medians9 = |dots: &serde_json::Value| {
            let mut m = [None; 9];
            for d in dots.as_array().unwrap() {
                let d: Vec<f64> = d.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect();
                if let Some(i) = index(d[0], d[1]).filter(|_| d[2].is_finite() && d[3].is_finite()) {
                    m[i] = Some([d[2] as f32, d[3] as f32]);
                }
            }
            m
        };
        let error = |map: &EyeMap, d: &[f64], eye: usize| {
            let [y, p] = map.apply([d[2] as f32, d[3] as f32]);
            let w = eye_direction(d[0], d[1], eye);
            (f64::from(y) - w[0]).hypot(f64::from(p) - w[1])
        };
        type Form = fn(&[Option<[f32; 2]>; 9], usize) -> Option<(EyeMap, f64, usize)>;
        let affine: Form = |m, eye| {
            let five: Option<Vec<[f32; 2]>> = m[..FIVE].iter().copied().collect();
            let five = five?;
            let five = [five[0], five[1], five[2], five[3], five[4]];
            // (the misses whatever they are: the fit made without its checks, as fit_eye_misses does before them)
            match fit_eye_misses(&five, eye) {
                Ok((map, rms)) => Some((map, rms, 0)),
                Err((_, Some(rms))) => {
                    let dots: Vec<_> = (0..5).map(|i| (five[i], eye_direction(DOTS[i].1, DOTS[i].2, eye))).collect();
                    let map = q9_affine(&dots)?;
                    Some((map, rms, 0))
                }
                Err(_) => None,
            }
        };
        let plain: Form = |m, eye| {
            let dots: Vec<_> = (0..9).filter_map(|i| m[i].map(|a| (a, eye_direction(DOTS[i].1, DOTS[i].2, eye)))).collect();
            (dots.len() == 9).then_some(())?;
            let map = q9_solve(&dots)?;
            Some((map, rms_of(&map, &dots), 0))
        };
        let robust: Form = |m, eye| {
            (m.iter().all(Option::is_some)).then_some(())?;
            let fit = q9_fit(m, eye, false).ok()?;
            if !fit.one_way {
                // (fit_eye_any takes the affine map then; counted as 10 + dropped, to see it in the output)
                let five: Vec<[f32; 2]> = m[..FIVE].iter().map(|x| x.unwrap()).collect();
                let dots: Vec<_> = (0..5).map(|i| (five[i], eye_direction(DOTS[i].1, DOTS[i].2, eye))).collect();
                let map = q9_affine(&dots)?;
                return Some((map, rms_of(&map, &dots), 10 + fit.dropped.len()));
            }
            Some((fit.map, fit.rms, fit.dropped.len()))
        };
        let forms: [(&str, Form); 3] = [("A", affine), ("Q9", plain), ("Q9code", robust)];
        for run in cases["live"].as_array().unwrap() {
            for (name, form) in forms {
                let mut misses = [0.0; 2];
                let mut inner = [Vec::new(), Vec::new()];
                let mut both = Vec::new();
                let mut dropped = 0;
                let mut maps = Vec::new();
                for eye in 0..2 {
                    let dots = &run["eyes"][eye];
                    let (map, rms, d) = form(&medians9(dots), eye).unwrap();
                    misses[eye] = rms;
                    dropped += d;
                    maps.push(map);
                }
                let all0 = run["eyes"][0].as_array().unwrap();
                let all1 = run["eyes"][1].as_array().unwrap();
                for (d0, d1) in all0.iter().zip(all1) {
                    let d0: Vec<f64> = d0.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect();
                    let d1: Vec<f64> = d1.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect();
                    if index(d0[0], d0[1]).is_some() || !d0[2].is_finite() || !d1[2].is_finite() {
                        continue;
                    }
                    inner[0].push(error(&maps[0], &d0, 0));
                    inner[1].push(error(&maps[1], &d1, 1));
                    let a = maps[0].apply([d0[2] as f32, d0[3] as f32]);
                    let b = maps[1].apply([d1[2] as f32, d1[3] as f32]);
                    let mean = [f64::from(a[0] + b[0]) / 2.0, f64::from(a[1] + b[1]) / 2.0];
                    both.push((mean[0] - d0[0]).hypot(mean[1] - d0[1]));
                }
                let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
                println!(
                    "{} {name:6} misses L {:.2} R {:.2} | inner both {:.2} (L {:.2} R {:.2}) dropped {dropped}",
                    run["run"].as_str().unwrap(), misses[0], misses[1], avg(&both), avg(&inner[0]), avg(&inner[1])
                );
            }
        }
        for run in cases["reseat"].as_array().unwrap() {
            let rounds = run["rounds"].as_array().unwrap();
            for (name, form) in forms {
                let mut misses = [Vec::new(), Vec::new()];
                let mut next = [Vec::new(), Vec::new()];
                let mut dropped = 0;
                for r in 0..rounds.len().saturating_sub(1) {
                    for eye in 0..2 {
                        let now = medians9(&rounds[r][eye]);
                        let then = medians9(&rounds[r + 1][eye]);
                        if !then.iter().all(Option::is_some) {
                            continue;
                        }
                        let Some((map, rms, d)) = form(&now, eye) else { continue };
                        dropped += d;
                        misses[eye].push(rms);
                        let errs: Vec<f64> = (0..9)
                            .map(|i| {
                                let a = then[i].unwrap();
                                error(&map, &[DOTS[i].1, DOTS[i].2, f64::from(a[0]), f64::from(a[1])], eye)
                            })
                            .collect();
                        next[eye].push(errs.iter().sum::<f64>() / 9.0);
                    }
                }
                let median = |v: &mut Vec<f64>| {
                    v.sort_by(f64::total_cmp);
                    v[v.len() / 2]
                };
                let over = misses[1].iter().filter(|&&m| m > 3.0).count();
                let n = misses[1].len();
                let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
                let (nl, nr) = (avg(&next[0]), avg(&next[1]));
                println!(
                    "{} {name:6} misses p50 L {:.2} R {:.2} (R > 3: {over}/{n}) | next round 9 dots L {nl:.2} R {nr:.2} dropped {dropped}",
                    run["run"].as_str().unwrap(), median(&mut misses[0]), median(&mut misses[1])
                );
            }
        }
    }

    /// The affine map through five dots without its checks (for the harness test: its misses whatever they are).
    fn q9_affine(dots: &[([f32; 2], [f64; 2])]) -> Option<EyeMap> {
        let mut c = [[0.0; 3]; 2];
        for (axis, out) in c.iter_mut().enumerate() {
            let mut a = vec![vec![0.0; 3]; 3];
            let mut b = vec![0.0; 3];
            for (angles, wanted) in dots {
                let row = [1.0, f64::from(angles[0]), f64::from(angles[1])];
                for j in 0..3 {
                    for k in 0..3 {
                        a[j][k] += row[j] * row[k];
                    }
                    b[j] += row[j] * wanted[axis];
                }
            }
            out.copy_from_slice(&solve_n(a, b)?);
        }
        Some(EyeMap {
            input_center: [0.0; 2],
            yaw: c[0].map(|x| x as f32),
            pitch: c[1].map(|x| x as f32),
            center: [0.0; 2],
            quad: crate::pupil::NO_QUAD,
            bounds: None,
        })
    }

}

//! status.json, which the panel reads to show what is being sent and where.

use crate::capture::CaptureResult;
use crate::config::{ExtraFormat, OutputKind, Settings};
use crate::dest::Net;
use serde::Serialize;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Ten times a second, whether or not eye tracking is running.
pub const STATUS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Serialize)]
pub struct Status<'a> {
    pub version: u32,
    pub pid: u32,
    pub time: f64,
    pub started: f64,
    pub sending: bool,
    pub output: OutputKind,
    pub target_mode: &'static str,
    pub target: Option<String>,
    /// Where the eye camera's pupils go straight to VRChat in LiveLink mode (see pupils_to_vrchat); None otherwise.
    pub pupil_target: Option<String>,
    /// The lan_only setting: addresses outside the home network table are refused (see dest).
    pub lan_only: bool,
    /// What kind of address `target` is: "lan", "vpn" (100.64/10) or "public" (only with lan_only off, or the Steam
    /// Link PC, which is never refused); None without a target.
    pub net: Option<Net>,
    /// Why the main output's host is not sent to ("public address", "broadcast refused", ...); None while it is not
    /// refused.
    pub refused: Option<&'a str>,
    /// The same two for `pupil_target` (None while the pupils don't go straight to VRChat).
    pub pupil_net: Option<Net>,
    pub pupil_refused: Option<&'a str>,
    /// One per extra_outputs entry, in order (an entry that can't be used too).
    pub extras: Vec<ExtraStatus>,
    pub rate: f32,
    /// Samples from the eye tracker in the last second (sent or not): about 90-136 while streaming,
    /// and it has been seen at 15. None until tracking has run for a second (the count is still filling).
    pub tracker_rate: Option<f32>,
    /// Samples the eye server published in the last second that frameeyeosc did not read, because it was still busy
    /// with the one before. None like tracker_rate.
    pub missed_rate: Option<f32>,
    /// The longest frameeyeosc took over one sample in the last second, in ms: from reading it until ready to read the
    /// next (processing, sending, this file). Longer than a frame (11.1 ms at 90 a second), samples can be missed.
    /// None like tracker_rate.
    pub max_processing_ms: Option<f32>,
    /// Datagrams dropped in the last second because the network could not take them at once (sending never waits).
    pub dropped_rate: f32,
    pub tracking: bool,
    pub raw: Option<RawValues>,
    /// The gaze source in use's own gaze before smoothing and the user's gaze scale (see SourceRawValues); None like
    /// `raw`.
    pub source_raw: Option<SourceRawValues>,
    pub sent: Option<SentValues>,
    pub calibration: CalibrationStatus,
    pub config_path: Option<&'a Path>,
    pub calibration_path: Option<&'a Path>,
    pub config_error: Option<&'a str>,
    /// Why the eye tracker's shared memory can't be read (frameeyeosc keeps trying again); None while it can.
    pub source_error: Option<&'a str>,
    /// The eye ("left" / "right") the Frame tracks alone while "Track Dominant Eye Only" is on; None while it
    /// is off, or can't be told (no eye data, or shared-memory version 4).
    pub dominant_eye: Option<&'static str>,
    /// Whether a relaxed open eye reads 1.000 (SteamOS 0.4.3), so widening can't come through.
    pub openness_saturated: bool,
    /// eyecam-rec's eye-camera values; None while its file can't be opened at all (eyecam-rec not running).
    pub camera: Option<CameraStatus<'a>>,
    pub locked: &'a [&'static str],
    pub effective: &'a Settings,
    /// The latest gaze capture the panel asked for.
    pub gaze_capture: Option<&'a CaptureResult>,
    /// Where the sent gaze comes from with gaze_source "pupil" and a pupil map (pupil.rs InUse: "pupil", "left", "right",
    /// "hold" or "valve"); None otherwise (the eye server's gaze, as always).
    pub gaze_in_use: Option<&'static str>,
    /// With gaze_source "eyeball": whether the eyeball's gaze is sent ("in_use") or why the eye server's is sent
    /// instead ("no_calibration", "no_camera", "no_map"; eyeball.rs EyeballGaze::state); None with any other source.
    pub eyeball: Option<&'static str>,
    /// What the last whole eye fit (with gaze_source "eyeball" or "pupil") did to the maps of the source in use (the
    /// filter's for "eyeball", the pupil's for "pupil"); None before one in this run.
    pub eyeball_map: Option<EyeballMapStatus>,
    /// With gaze_source "pupil": its glint-pair slip correction (glint_pair.rs); None with any other source.
    pub pupil_slip: Option<PupilSlipStatus>,
    /// The last problem frameeyeosc logged (see `log_error`), kept after it clears; None if there was none yet.
    pub last_error: Option<LastError>,
    /// The panel's guest eye test holds the owner's learning (guest.rs): the eyelid calibration neither learns nor is
    /// saved, and gaze captures don't go into the eyeball maps (from the hand-over until the headset was taken off).
    pub guest_hold: bool,
    /// ...and the panel has let go: the hold lasts until the headset has been off for 5 s (guest.rs UntilOff).
    pub guest_hold_until_off: bool,
}

/// What a whole eye fit did to the eyeball's maps (eyeball_map.rs FitOutcome), so the panel can say when the old map
/// stayed.
#[derive(Debug, PartialEq, Serialize)]
pub struct EyeballMapStatus {
    /// When (Unix seconds).
    pub at: f64,
    /// "fitted" (a new map), "partial" (a new map for one eye, the other's old one stays: `reason` and `eye` say
    /// which and why), "kept" (the old one stays) or "not_made" (there is none).
    pub result: &'static str,
    /// Why not: "misses", "no_pupil" (the eye camera saw no pupil), "not_settled" or "other"; None when fitted.
    pub reason: Option<&'static str>,
    /// The eye the reason is about: "left", "right" or "both"; None when fitted or not one eye's.
    pub eye: Option<&'static str>,
    /// How far each eye's map missed its dots (degrees, rms; left, right), where there was one to measure.
    pub misses_deg: [Option<f64>; 2],
}

impl EyeballMapStatus {
    pub fn of(at: f64, outcome: &crate::eyeball_map::FitOutcome) -> Self {
        Self {
            at: (at * 1000.0).round() / 1000.0,
            result: if outcome.fitted && outcome.kept {
                "partial"
            } else if outcome.fitted {
                "fitted"
            } else if outcome.kept {
                "kept"
            } else {
                "not_made"
            },
            reason: outcome.reason,
            eye: match outcome.eyes {
                [true, true] => Some("both"),
                [true, false] => Some("left"),
                [false, true] => Some("right"),
                [false, false] => None,
            },
            misses_deg: outcome.misses_deg.map(|m| m.map(|m| (m * 100.0).round() / 100.0)),
        }
    }
}

/// gaze_source "pupil"'s slip correction as it is now.
#[derive(Debug, PartialEq, Serialize)]
pub struct PupilSlipStatus {
    /// Whether each eye (left, right) has the glint pair's calibration from a whole eye fit (no correction without).
    pub calibrated: [bool; 2],
    /// Where each eye's K (how its glint pair follows its pupil) came from: "fit" (the fit's frames), "cells" (the
    /// fit's pupil cells: the fit's own failed the check), "default" (the usual K: both failed) or "none" (no
    /// calibration).
    pub k_from: [&'static str; 2],
    /// Each eye whose last whole fit made no calibration because its glint pair was seen too little (in too few
    /// frames, or with the pupil moving too little where it was): the panel suggests re-seating the headset and a whole
    /// fit again. False again after a whole fit that calibrates the eye.
    pub short: [bool; 2],
    /// Each eye's correction since its map was fitted (px in its eye camera's picture, x then y; rounded to 0.1).
    pub correction_px: [[f64; 2]; 2],
    /// Each eye's last estimate of the slip (px, same frame as correction_px; rounded to 0.1), null without one: a
    /// step needs both eyes' last 3 more than glint_pair::STEP_PX from their correction, or both eyes' medians of the
    /// last glint_pair::LONG_S (glint_pair.rs).
    pub estimate_px: [Option<[f64; 2]>; 2],
    /// The corrections taken since frameeyeosc started (the headset moved).
    pub steps: u32,
}

impl PupilSlipStatus {
    pub fn of(glint: &crate::glint_pair::GlintPair) -> Self {
        Self {
            calibrated: glint.calibration().map(|cal| cal.is_some()),
            k_from: glint.calibration().map(|cal| cal.map_or("none", |cal| cal.from.name())),
            short: glint.short(),
            correction_px: glint.correction().map(|c| c.map(|v| (v * 10.0).round() / 10.0)),
            estimate_px: glint.estimates().map(|r| r.map(|r| r.map(|v| (v * 10.0).round() / 10.0))),
            steps: glint.steps,
        }
    }
}

/// One extra output as it is now.
#[derive(Debug, PartialEq, Serialize)]
pub struct ExtraStatus {
    /// Its place in extra_outputs, from 1 (config_error's "entry N").
    pub index: usize,
    pub name: String,
    pub enabled: bool,
    /// "feo1" or "osc"; None for an entry that can't be used.
    pub format: Option<ExtraFormat>,
    /// As written: "main", "auto", an IP address or a host name.
    pub host: String,
    pub port: u16,
    /// Turned on, usable, not paused and not refused (`refused` null): what it gets goes out, once its address is
    /// found.
    pub sending: bool,
    /// The address it goes to while sending; None while it isn't, or there is none yet.
    pub target: Option<String>,
    /// What kind of address `target` is: "lan", "vpn" or "public".
    pub net: Option<Net>,
    /// Samples sent in the last second.
    pub rate: f32,
    /// Datagrams dropped in the last second because the network could not take them at once.
    pub dropped_rate: f32,
    /// Why it sends nothing although turned on, short: what is wrong with its entry (as in config_error), "same as
    /// main" (the main output's or the pupils' address and port), "duplicate" (an earlier extra's), "public address",
    /// "broadcast refused", ...
    pub refused: Option<String>,
    /// What keeps it from sending while it should ("no Steam Link", "could not resolve: ...", "sending failed: ...").
    pub last_error: Option<String>,
}

/// One problem frameeyeosc logged: the log line, and when (Unix seconds).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LastError {
    pub text: String,
    pub time: f64,
}

/// Keeps the last problem logged, for status.json's `last_error` (the panel's diagnostics: why nothing is sent).
pub struct ErrorLog(Mutex<Option<LastError>>);

impl ErrorLog {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn note(&self, text: &str, time: SystemTime) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(LastError { text: text.to_owned(), time: unix_time(time) });
    }

    pub fn last(&self) -> Option<LastError> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// frameeyeosc's problems: the eye data that can't be read, the target that can't be found or sent to, a file that
/// can't be written.
pub static ERRORS: ErrorLog = ErrorLog::new();

/// Log a problem (to stderr, as every other line) and keep it as status.json's `last_error`.
pub fn log_error(line: &str) {
    eprintln!("{line}");
    ERRORS.note(line, SystemTime::now());
}

/// Readings from the Frame: gaze in -1..1 before smoothing, openness before and after the per-eye scale.
#[derive(Serialize)]
pub struct RawValues {
    pub openness: [f32; 2],
    pub openness_scaled: [f32; 2],
    pub gaze: [f32; 2],
    pub gaze_left: [f32; 2],
    pub gaze_right: [f32; 2],
}

/// The gaze source in use's own gaze in -1..1 (combined, left, right), after every step that reads the eyes (the eye
/// fit's correction, the camera source, the hold while the eyes are shut, ...) and before any smoothing and the user's
/// gaze scale: the gaze sent with smoothing off, before the scale. The combined pair is what the gaze error check's
/// FEOM / FEOS carry for that source. `raw` above stays Valve's own gaze before anything of frameeyeosc's.
#[derive(Serialize)]
pub struct SourceRawValues {
    /// "valve", "eyeball" or "pupil": whose gaze it is (the camera source chosen while its gaze runs; "valve" while
    /// Valve's is sent instead).
    pub source: &'static str,
    pub gaze: [f32; 2],
    pub gaze_left: [f32; 2],
    pub gaze_right: [f32; 2],
}

/// What goes out (or would, while paused). `lids` is on the output's own scale, which is VRCFT's for every output
/// (`lids_vrcft`, the same values, stays for panels that read it).
#[derive(Serialize)]
pub struct SentValues {
    pub lids: [f32; 2],
    pub lids_vrcft: [f32; 2],
    pub gaze: [f32; 2],
    pub gaze_left: [f32; 2],
    pub gaze_right: [f32; 2],
    /// Each eye's squint (0 for an eye whose squint is not sent); None while no squint goes out (VRChat directly and
    /// the FrameEyeOSC module only).
    pub squint: Option<[f32; 2]>,
    /// The pupil dilation; None while it does not go out (to VRChat, directly or next to LiveLink, or to the
    /// FrameEyeOSC module).
    pub pupil_dilation: Option<f32>,
}

/// What eyecam-rec's live file says, and what of it is used.
#[derive(Serialize)]
pub struct CameraStatus<'a> {
    /// The file reads right, eyecam-rec is processing, and at least one eye's values are fresh.
    pub present: bool,
    /// Bit 0: calibrated for this wear (`calib wear`), bit 1: for this user (`calib user`).
    pub calib_state: u32,
    pub recalib_suggested: bool,
    /// Whether the camera drives each eye's eyelid (from relaxed open up) and squint now.
    pub used: [bool; 2],
    /// Whether each eye's pupil comes from the camera now.
    pub pupil_used: [bool; 2],
    /// Why the file can't be used (a header this does not know, ...); None while it can.
    pub error: Option<&'a str>,
}

#[derive(Serialize)]
pub struct CalibrationStatus {
    pub enabled: bool,
    pub relaxed: [f32; 2],
    pub scales: [f32; 2],
    /// Whether each eye uses the panel's eye fit instead (no learning, no scale).
    pub fitted: [bool; 2],
    pub learning: bool,
}

/// Four decimals are plenty for display and keep the file short.
pub fn round(values: [f32; 2]) -> [f32; 2] {
    values.map(round_one)
}

pub fn round_one(value: f32) -> f32 {
    (value * 10_000.0).round() / 10_000.0
}

pub fn unix_time(time: SystemTime) -> f64 {
    let seconds = time.duration_since(UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64());
    (seconds * 1000.0).round() / 1000.0
}

/// `$XDG_RUNTIME_DIR/frameeyeosc/status.json`, or under `/run/user/<uid>` without it.
pub fn status_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
        .join("frameeyeosc")
        .join("status.json")
}

/// Replaces the status file atomically so the panel never reads a half-written one.
pub struct StatusFile {
    path: PathBuf,
    temporary: PathBuf,
    json: Vec<u8>,
    last_write: Option<Instant>,
    failing: bool,
}

impl StatusFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            temporary: path.with_extension("json.tmp"),
            path,
            json: Vec::new(),
            last_write: None,
            failing: false,
        }
    }

    pub fn due(&self) -> bool {
        self.last_write
            .is_none_or(|written| written.elapsed() >= STATUS_INTERVAL)
    }

    pub fn write(&mut self, status: &Status) {
        self.last_write = Some(Instant::now());
        match self.replace(status) {
            Ok(()) => self.failing = false,
            // Report once, not ten times a second.
            Err(error) if !self.failing => {
                log_error(&format!("Could not write {}: {error}", self.path.display()));
                self.failing = true;
            }
            Err(_) => {}
        }
    }

    fn replace(&mut self, status: &Status) -> io::Result<()> {
        self.json.clear();
        serde_json::to_writer(&mut self.json, status)?;
        if let Err(error) = write_private(&self.temporary, &self.json) {
            let Some(dir) = self.path.parent().filter(|_| error.kind() == io::ErrorKind::NotFound)
            else {
                return Err(error);
            };
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            write_private(&self.temporary, &self.json)?;
        }
        fs::rename(&self.temporary, &self.path)
    }
}

/// Write `bytes` to `path`, readable by this user only (it is in a folder only this user can open anyway).
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    // (a file left by an earlier version keeps its mode when written again)
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eyeball_map::FitOutcome;

    #[test]
    fn a_kept_eyeball_map_is_said_with_its_reason_eye_and_misses() {
        let kept = FitOutcome { fitted: false, kept: true, reason: Some("misses"), eyes: [false, true], misses_deg: [Some(1.234), Some(3.456)] };
        let json = serde_json::to_value(EyeballMapStatus::of(1_794_706_680.1234, &kept)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"at": 1_794_706_680.123, "result": "kept", "reason": "misses", "eye": "right", "misses_deg": [1.23, 3.46]})
        );
        let fitted = FitOutcome { fitted: true, kept: false, reason: None, eyes: [false; 2], misses_deg: [Some(0.5), Some(0.7)] };
        let json = serde_json::to_value(EyeballMapStatus::of(1.0, &fitted)).unwrap();
        assert_eq!((json["result"].as_str(), json["reason"].is_null(), json["eye"].is_null()), (Some("fitted"), true, true));
        let partial = FitOutcome { fitted: true, kept: true, reason: Some("misses"), eyes: [false, true], misses_deg: [Some(1.1), Some(6.1)] };
        let json = serde_json::to_value(EyeballMapStatus::of(1.0, &partial)).unwrap();
        assert_eq!((json["result"].as_str(), json["eye"].as_str()), (Some("partial"), Some("right")));
        let none = FitOutcome { fitted: false, kept: false, reason: Some("not_settled"), eyes: [true, true], misses_deg: [None; 2] };
        let json = serde_json::to_value(EyeballMapStatus::of(1.0, &none)).unwrap();
        assert_eq!((json["result"].as_str(), json["eye"].as_str()), (Some("not_made"), Some("both")));
    }
}

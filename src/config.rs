//! Settings: built-in defaults, the JSON file the panel writes, and command-line options on top.

use crate::Args;
use clap::ArgMatches;
use clap::parser::ValueSource;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::net::IpAddr;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

// How often the config file's modification time is checked (one stat; the file is only read when it changed).
// Often, so a gaze capture the panel asks for starts within a tenth of a second.
const CHECK_INTERVAL: Duration = Duration::from_millis(100);
// Allowed gaze zero points and gains (the panel's steppers stay inside these too).
const GAZE_OFFSET_RANGE: std::ops::RangeInclusive<f32> = -0.5..=0.5;
const GAZE_GAIN_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.0;
// Allowed gaze scales (the user's own multipliers after the eye fit; the panel's steppers stay inside these too).
const GAZE_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.05..=2.0;
// Allowed headset tilt (degrees).
const GAZE_ROLL_RANGE: std::ops::RangeInclusive<f32> = -20.0..=20.0;
// The pupil map's values (pupil_yaw_left ...): its constant terms and the centre in degrees, its slopes in degrees per
// unit of the eye server's pupil pair (fitted maps have about 200-300). Wide, as only a broken file goes past them.
const PUPIL_MAP_BASE_RANGE: std::ops::RangeInclusive<f32> = -360.0..=360.0;
const PUPIL_MAP_SLOPE_RANGE: std::ops::RangeInclusive<f32> = -10000.0..=10000.0;
const PUPIL_CENTER_RANGE: std::ops::RangeInclusive<f32> = -45.0..=45.0;
// camera_lid_floor, in VRCFT units: up to relaxed open.
const CAMERA_LID_FLOOR_RANGE: std::ops::RangeInclusive<f32> = 0.0..=0.75;
// lid_open_snap, in VRCFT units: relaxed open (0.75) is off.
const LID_OPEN_SNAP_RANGE: std::ops::RangeInclusive<f32> = 0.0..=0.75;
// lid_open_snap used to be a share of the eye's open reading (0.70 to 1.00, 0.80 by default). A value above 0.75 in
// config.json is one of those, and goes over as where it started for a fit that reads this shut and 1.000 open (the
// author's eyes read 0.003 and 0.046): 0.80 -> 0.53, the new default; 1.00 -> 0.75, off as before. 0.70 and 0.75 read
// as the new kind; anything above 1.00 was never allowed and still isn't.
const OLD_SNAP_CLOSED: f32 = 0.025;
// A fitted eye's open readings must be at least this far above its closed one.
const LID_FIT_MIN_RANGE: f32 = 0.1;
// A gaze capture's target name is only echoed back, so it is kept short.
const MAX_TARGET_CHARS: usize = 16;
// The most bits pupil_bits sends the pupil dilation as (PupilDilation1 .. PupilDilation8).
pub const MAX_PUPIL_BITS: u8 = 4;
// A gaze capture lasts this long (sample time) unless the request says otherwise...
pub const CAPTURE_SECONDS: f64 = 2.0;
// ...within these limits...
const CAPTURE_SECONDS_RANGE: std::ops::RangeInclusive<f64> = 0.5..=5.0;
// ...and skips its first half second, while the eyes settle, unless the request says otherwise (at most all but
// the last 0.2 s).
pub const CAPTURE_SKIP: f64 = 0.5;
// What is logged, once, when config.json or the command line still asks for the ETVR output, which 0.10 removed.
pub const ETVR_REMOVED: &str = "The ETVR output was removed in 0.10; sending to VRChat (output \"vrchat\") instead. \
    For VRCFaceTracking, use its LiveLink or FrameEyeOSC module (output \"livelink\" or \"frameeyeosc\"). \
    config.json's port 8889 becomes VRChat's 9000; any other port, and one given on the command line, stays as given";
// The ETVR output's port: a port config.json sets to this for the ETVR output is taken as unset, VRChat's 9000.
const ETVR_PORT: u64 = 8889;
// What is logged, once, when config.json or the command line still asks for eye_behavior 1 (the eyes as up to 0.7.5),
// which 0.10 removed. The key is still read, and ignored, so the files and command lines from before keep working.
pub const V1_REMOVED: &str = "eye_behavior 1 (the eyes as up to 0.7.5) was removed in 0.10; the eyes move as with \
    eye_behavior 2, the only behaviour now";
/// The most extra outputs (extra_outputs entries, or --extra options) used; entries after these send nothing.
pub const MAX_EXTRAS: usize = 3;
// An extra output's name is only shown, so it is short printable ASCII.
const MAX_NAME_CHARS: usize = 16;
// The keys an extra_outputs entry may have. Any other key makes the entry unusable: it may be a later version's
// restriction on what goes out, which this one would otherwise drop and so send more than the user chose.
const EXTRA_KEYS: [&str; 7] = ["name", "enabled", "format", "host", "port", "bundle", "max_rate"];
/// The highest max_rate an extra output takes (samples a second); the eye tracker gives about 90.
pub const MAX_EXTRA_RATE: f64 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OutputKind {
    /// VRChat avatar parameters (eyelid 0.75 = relaxed, 1.0 = widened)
    // "etvr", the ETVR output removed in 0.10, is still read as this one, in config.json and on the command line, so
    // a setup that still asks for it starts (see parse and removed_options, which log ETVR_REMOVED)
    #[serde(alias = "etvr")]
    #[value(alias = "etvr")]
    Vrchat,
    /// VRCFaceTracking's LiveLink module (Live Link Face packets: eyelids, widening and gaze per eye)
    #[value(name = "livelink")]
    LiveLink,
    /// VRCFaceTracking's FrameEyeOSC module (FEO1 packets: gaze, eyelids, squint and pupils per eye)
    #[value(name = "frameeyeosc")]
    FrameEyeOsc,
}

impl OutputKind {
    pub fn default_port(self) -> u16 {
        match self {
            Self::Vrchat => 9000,
            Self::LiveLink => crate::livelink::DEFAULT_PORT,
            Self::FrameEyeOsc => crate::feo::DEFAULT_PORT,
        }
    }
}

/// How `EyeTrackingActive` goes out in VRChat mode and to osc extra outputs (VRCFaceTracking's templates use a
/// bool; some avatars declare it as a float and stop on a bool).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ActiveType {
    /// true / false
    Bool,
    /// 1.0 / 0.0
    Float,
    /// never sent
    Off,
}

/// How easily a fitted eye widens (see main.rs, WIDEN_*): never, or from a small, medium or large rise above its
/// expected open reading. Eyes without an eye fit use the lid marks instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Widen {
    /// never widens
    Off,
    /// only a large rise widens
    Low,
    /// the default
    Normal,
    /// a small rise widens
    High,
}

/// Where the sent gaze comes from (gaze_source): the eye server's gaze, or (a test) each eye's pupil position in the
/// eye camera's picture, mapped by the panel's eye fit (see pupil.rs), or (a test) each eye's direction from eyecam-rec's
/// pupil ellipse with the eye's centre followed (eyeball.rs). Not a command-line option.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GazeSource {
    /// the eye server's gaze, as always
    #[default]
    Valve,
    /// the pupil map (pupil_*_left/right) of the eye server's pupil pairs; without a whole map for both eyes, the same
    /// as valve. Not read from config.json any more: "pupil" there is the eye camera's pupil position, run as Eyeball
    /// with eyeball_input Pupil and the glint-pair correction (parse, Settings::pupil_source); this one is still there
    /// for gaze_guard's witness and the compare dot
    Pupil,
    /// the eyeball filter (eyeball.rs) and its own maps (eyeball_map.rs); without the factory eye-camera calibration,
    /// eyecam-rec's shape part or the maps, the same as valve
    Eyeball,
}

/// What gaze_source "eyeball" maps to each eye's direction (eyeball_input): the eyeball filter's angles, or (a trial)
/// the pupil centre's own place in the eye camera's picture, taken frame by frame (eyeball.rs pupil_ray).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EyeballInput {
    /// the filter's angles (eyeball.rs EyeFilter), as before
    #[default]
    Filter,
    /// the pupil's place (its ray from the camera, as head-frame angles), with no memory between frames
    Pupil,
}

impl EyeballInput {
    /// Its name in config.json (and in the eyeball map's file).
    pub fn name(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::Pupil => "pupil",
        }
    }
}

/// What an extra output sends (its `format`; both names are permanent: a variant gets a new name).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtraFormat {
    /// FrameEyeOSC packets (docs/protocol.md), byte for byte the ones the main output's FrameEyeOSC would send
    Feo1,
    /// Plain OSC: VRChat's /tracking/eye/CenterVec and EyesClosedAmount, and EyeTrackingActive and VRCFT's v2 avatar
    /// parameters under /FT (docs/protocol.md, "Other formats: osc")
    Osc,
}

impl ExtraFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Feo1 => "feo1",
            Self::Osc => "osc",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Feo1, Self::Osc].into_iter().find(|format| format.name() == text)
    }
}

/// One more destination for the eye data, next to the main output (an extra_outputs entry in config.json, or an
/// --extra option). Read entry by entry (parse_extras): an entry that can't be used is kept, with `error` saying why,
/// and sends nothing, while the rest of the file still loads.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExtraOutput {
    /// Only shown: printable ASCII, at most 16 characters; "App N" (N its place in the list) without one.
    pub name: String,
    pub enabled: bool,
    /// None only for an entry that can't be used.
    pub format: Option<ExtraFormat>,
    /// "main" (the main output's host, the Steam Link PC with its "auto"), "auto" (the Steam Link PC), an IP address
    /// or a host name.
    pub host: String,
    pub port: u16,
    /// osc only: each sample's messages as OSC bundles (as few datagrams as fit) instead of one datagram each.
    pub bundle: bool,
    /// osc only: at most this many samples a second (the rest are skipped); None sends every sample.
    pub max_rate: Option<f32>,
    /// Why this entry can't be used, if so.
    pub error: Option<String>,
}

impl ExtraOutput {
    /// Its format, while it is turned on and can be used.
    pub fn usable(&self) -> Option<ExtraFormat> {
        self.format.filter(|_| self.enabled && self.error.is_none())
    }

    /// An entry that can't be used, for `why`.
    fn unusable(name: String, why: String) -> Self {
        Self {
            name,
            enabled: false,
            format: None,
            host: String::new(),
            port: 0,
            bundle: false,
            max_rate: None,
            error: Some(why),
        }
    }
}

/// The name of the extra output in place `index` (from 0) without one of its own.
fn default_name(index: usize) -> String {
    format!("App {}", index + 1)
}

/// Whether `host` is an IP address, or could be a host name: not empty, no port (`:`) and no white space.
fn host_ok(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok() || !(host.is_empty() || host.contains(|c: char| c == ':' || c.is_whitespace()))
}

/// One extra_outputs entry, in place `index` (from 0); one that can't be used has `error` set.
fn parse_extra(index: usize, entry: &serde_json::Value) -> ExtraOutput {
    use serde_json::Value;
    let Some(entry) = entry.as_object() else {
        return ExtraOutput::unusable(default_name(index), "not an object".into());
    };
    let name = match entry.get("name") {
        None | Some(Value::Null) => Ok(default_name(index)),
        Some(Value::String(name)) if name.is_empty() => Ok(default_name(index)),
        Some(Value::String(name))
            if name.chars().count() <= MAX_NAME_CHARS && name.chars().all(|c| c.is_ascii_graphic() || c == ' ') =>
        {
            Ok(name.clone())
        }
        _ => Err(format!("name must be printable ASCII, at most {MAX_NAME_CHARS} characters")),
    };
    let checked = || -> Result<ExtraOutput, String> {
        // A key this version does not know first: the entry was most likely written by a later one
        if let Some(key) = entry.keys().find(|key| !EXTRA_KEYS.contains(&key.as_str())) {
            return Err(format!("unknown key \"{key}\" (written by a newer frameeyeosc?)"));
        }
        let format = match entry.get("format") {
            Some(Value::String(text)) => ExtraFormat::parse(text)
                .ok_or_else(|| format!("unknown format \"{text}\" (written by a newer frameeyeosc?)"))?,
            _ => return Err("format must be \"feo1\" or \"osc\"".into()),
        };
        let host = match entry.get("host") {
            Some(Value::String(host)) if host == "main" || host == "auto" || host_ok(host) => host.clone(),
            _ => return Err("host must be \"main\", \"auto\", an IP address or a host name without a port".into()),
        };
        let port = match entry.get("port").and_then(Value::as_u64) {
            Some(port @ 1..=65535) => port as u16,
            _ => return Err("port must be between 1 and 65535".into()),
        };
        let enabled = match entry.get("enabled") {
            None => true,
            Some(Value::Bool(value)) => *value,
            _ => return Err("enabled must be true or false".into()),
        };
        let bundle = match entry.get("bundle") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => return Err("bundle must be true or false".into()),
        };
        let max_rate = match entry.get("max_rate") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_f64() {
                Some(rate) if (1.0..=MAX_EXTRA_RATE).contains(&rate) => Some(rate as f32),
                _ => return Err(format!("max_rate must be between 1 and {MAX_EXTRA_RATE} (samples a second) or null")),
            },
        };
        // (feo1 is one datagram a sample already, and its receivers watch its sequence)
        if format != ExtraFormat::Osc && (bundle || max_rate.is_some()) {
            return Err("bundle and max_rate are only for the osc format".into());
        }
        Ok(ExtraOutput {
            name: name.clone()?,
            enabled,
            format: Some(format),
            host,
            port,
            bundle,
            max_rate,
            error: None,
        })
    };
    checked().unwrap_or_else(|why| ExtraOutput::unusable(name.clone().unwrap_or_else(|_| default_name(index)), why))
}

/// config.json's extra_outputs, entry by entry, and why the list as a whole could not be read, if so (not a list:
/// no extra outputs). Entries after the first MAX_EXTRAS are kept, unusable.
fn parse_extras(value: Option<&serde_json::Value>) -> (Vec<ExtraOutput>, Option<String>) {
    let entries = match value {
        None | Some(serde_json::Value::Null) => return (Vec::new(), None),
        Some(serde_json::Value::Array(entries)) => entries,
        Some(_) => return (Vec::new(), Some("extra_outputs must be a list; no extra outputs used".into())),
    };
    let mut extras: Vec<ExtraOutput> =
        entries.iter().enumerate().map(|(index, entry)| parse_extra(index, entry)).collect();
    for extra in extras.iter_mut().skip(MAX_EXTRAS) {
        if extra.error.is_none() {
            *extra = ExtraOutput::unusable(extra.name.clone(), format!("only {MAX_EXTRAS} extra outputs are used"));
        }
    }
    (extras, None)
}

/// One --extra option, FORMAT@HOST:PORT, in place `index` (from 0).
pub fn parse_extra_arg(index: usize, text: &str) -> Result<ExtraOutput, String> {
    let wrong = |why: &str| format!("--extra {text}: {why} (FORMAT@HOST:PORT, FORMAT feo1 or osc)");
    let (format, target) = text.split_once('@').ok_or_else(|| wrong("no @"))?;
    let format = ExtraFormat::parse(format).ok_or_else(|| wrong("unknown format"))?;
    let (host, port) = split_target(target).ok_or_else(|| wrong("not HOST:PORT"))?;
    if port == 0 || !(host == "main" || host == "auto" || host_ok(&host)) {
        return Err(wrong("not HOST:PORT"));
    }
    Ok(ExtraOutput {
        name: default_name(index),
        enabled: true,
        format: Some(format),
        host,
        port,
        bundle: false,
        max_rate: None,
        error: None,
    })
}

/// Check the --extra options (main() stops on an error, as for any other bad option).
pub fn check_extra_args(extras: &[String]) -> Result<(), String> {
    if extras.len() > MAX_EXTRAS {
        return Err(format!("--extra can be given at most {MAX_EXTRAS} times"));
    }
    extras.iter().enumerate().try_for_each(|(index, text)| parse_extra_arg(index, text).map(|_| ()))
}

/// Everything that can change while running. Field names are the config.json keys, and the
/// defaults match the command-line defaults in `Args`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub sending: bool,
    pub output: OutputKind,
    /// "auto" for the Steam Link PC, else an IP address or host name without a port.
    pub host: String,
    /// None uses the output's default port.
    pub port: Option<u16>,
    /// Without a trailing slash; empty for no prefix.
    pub prefix: String,
    /// Send only inside the home network: an address outside the table in dest (a public one) is refused, for every
    /// destination (the main output, the pupils straight to VRChat, each extra output). Off, it is allowed and shown as
    /// public. The Steam Link PC is only warned about, never refused, until its addresses are checked on hardware.
    pub lan_only: bool,
    /// Up to MAX_EXTRAS more destinations (see extras.rs). Not read by serde: see parse_extras.
    #[serde(skip_deserializing)]
    pub extra_outputs: Vec<ExtraOutput>,
    /// Why config.json's extra_outputs could not be read as a list, if so (see extras_problems).
    #[serde(skip)]
    pub extras_error: Option<String>,
    pub eye_tracking_active: ActiveType,
    /// With the VRChat output, also send the avatar parameters Steam Link's own OSC sends (LeftEyeX, RightEyeLid,
    /// ...), without the prefix. Ignored by the other outputs.
    pub steamlink_params: bool,
    /// In VRChat mode, also send VRChat's own eye tracking input (/tracking/eye/*), which moves the eyes of
    /// avatars without VRCFT parameters.
    pub native_eyes: bool,
    /// In VRChat mode, also send VRChat's Face Tracking input (/tracking/face/v1), for avatars set up for it: each
    /// eye's eyelid, widening and gaze, the eye camera's squint and pupils, the brows raised with brow_from_widen (see
    /// vrc_face). A switch on the panel's Output tab.
    pub vrc_face_tracking: bool,
    /// Use eyecam-rec's eye-camera values (see eyecam_live) while they are fresh: each eye's eyelid from relaxed open
    /// up (widening), where it sees the eye closed or open through a squint (see main.rs, Smoother::check_lids), and
    /// its squint, once the camera is calibrated for this wear; and its pupil. Blinks stay the eye server's.
    pub camera_lids: bool,
    /// Also send each eye's lower-lid raise from eyecam-rec (its settings.json `lower_lid`, a trial; see eyecam_live) as
    /// VRCFT's CheekSquintLeft / CheekSquintRight and the combined CheekSquint, to VRChat and to osc extra outputs (and
    /// in VRChat's Face Tracking input), while the values come; with camera_lids. Off: nothing about the cheeks goes
    /// out, exactly as before.
    pub camera_cheek: bool,
    /// In LiveLink mode, also send the eye camera's pupils (only those) straight to VRChat over OSC, on port 9000 of
    /// the LiveLink target's host: VRCFT's LiveLink module has no pupils. Ignored by the other outputs.
    pub pupils_to_vrchat: bool,
    /// The eye camera's "closed" in one eye only is used once it is a blink (the other eye's camera saw its eye closed
    /// too, or the eye tracker reads the other eye closing) or has lasted long enough to be a wink, and while looking
    /// down no "closed" of the cameras is used unless the eye tracker reads an eye shut; see main.rs, CloseGate.
    /// false: every "closed" at once.
    pub camera_close_gate: bool,
    /// The eye camera's "closed" for an eye the eye server has read open, and been sure of, for longer than a blink is
    /// taken as open (lying down, the camera loses the pupil at its window's edge); see main.rs, CAMERA_CLOSED_DOUBT_S.
    /// false: it is not, for a headset whose eye server reads a closed eye open and is sure of it. Looking to the side
    /// (CAMERA_SIDE_DEG) is checked either way.
    pub camera_closed_doubt: bool,
    /// How the pupil dilation goes to VRChat besides the float: 0 = only the float, 1..=4 = also as that many bool
    /// parameters (PupilDilation1, 2, 4, 8), for avatars that take it bit-packed the way VRCFT does. One value for
    /// every avatar: the headset can't see which parameters the avatar has.
    pub pupil_bits: u8,
    /// How easily a fitted eye widens.
    pub lid_widen: Widen,
    /// Whether any eye widens at all. false: no eyelid goes out above relaxed open (VRCFT 0.75), whatever the eye
    /// camera, lid_widen or the lid marks say; closing and the camera's squint stay as they are (see main.rs, process).
    pub widen: bool,
    /// Raise the avatar's brows as the eyes widen (the eye cameras don't see brows; see main.rs, BrowRaise). Taken from
    /// the eyelids before `widen` caps them, so the brows still go up with widening off. Off: nothing about brows goes
    /// out, exactly as before.
    pub brow_from_widen: bool,
    /// How far the brows go up at full widening with brow_from_widen, 0..1.
    pub brow_strength: f32,
    /// The settings file has no `lid_widen` (written by 0.5.x or earlier, whose lid_scale_* did nothing for fitted
    /// eyes): a fitted eye's scale is then ignored (see main.rs, lid_scales). Not a setting of its own.
    #[serde(skip)]
    pub scales_predate_fit: bool,
    pub raw: bool,
    pub gaze_min_cutoff: f32,
    pub gaze_beta: f32,
    pub gaze_d_cutoff: f32,
    pub gaze_deadzone: f32,
    pub gaze_hold_below: f32,
    pub independent_eyes: bool,
    /// With independent_eyes, how much of each eye's own sideways gaze is used, 0..1: 0 the combined
    /// gaze turned in by VERGENCE_DEG (and the cross-eye gate), 1 each eye's own as Valve reads it (see main.rs,
    /// own_eye_gaze).
    pub own_eye_gaze: f32,
    pub lid_min_cutoff: f32,
    pub lid_beta: f32,
    pub lid_closed: f32,
    pub lid_open: f32,
    pub lid_widen_start: f32,
    pub lid_wide: f32,
    pub lid_scale_left: Option<f32>,
    pub lid_scale_right: Option<f32>,
    pub lid_calibration: bool,
    pub lid_sync: f32,
    pub gaze_quality_limit: f32,
    pub blink_hold_ms: f32,
    pub despike: bool,
    pub blink_sync_below: f32,
    /// While the eye camera's values for an eye are used and it sees the eye open, the sent eyelid (VRCFT) goes no
    /// lower than this, so a hard squint shows narrowed and the squint parameter carries the rest; closing (a blink
    /// within the grace period, or the camera seeing the eye closed) still reaches 0. 0 = off.
    pub camera_lid_floor: f32,
    /// For eyes without the eye camera's eyelid: an eyelid (VRCFT, as the fit or the lid marks map it) at least this
    /// open eases smoothly up to relaxed open, so an open eye the eye tracker reads a little low goes out open (see
    /// main.rs, snapped_open). 0.75 = off.
    pub lid_open_snap: f32,
    /// The same for eyes with the eye camera's eyelid (main.rs, snapped_open_from): a small dip of the camera's
    /// eyelid below relaxed open goes out open. Widening, and squints and blinks below it, are unchanged. 0.75 = off.
    pub camera_lid_open_snap: f32,
    /// Gaze zero point and how far the gaze goes, on the -1..1 scale (see `correct_gaze`).
    pub gaze_offset_x: f32,
    pub gaze_offset_y: f32,
    pub gaze_gain_x: f32,
    pub gaze_gain_up: f32,
    pub gaze_gain_down: f32,
    /// How far the headset sits tilted, in degrees (positive: looking right reads higher). Undone around the zero
    /// point before the gains; see `correct_gaze`.
    pub gaze_roll_deg: f32,
    /// Degrees below straight ahead (the tracker's own, before the zero point and gains) from where the
    /// sideways gaze is held; 0 disables. See `Smoother::hold_down_x`.
    pub gaze_down_hold_x_deg: f32,
    /// Each eye's own sideways zero point and gain, used only for an eye's own gaze when it stands in for the other
    /// (that one's gaze unreliable). None uses gaze_offset_x / gaze_gain_x. The Frame shares the up/down gaze
    /// between the eyes, so there is no per-eye y. The panel's fits write the same zero point for both eyes.
    pub gaze_offset_x_left: Option<f32>,
    pub gaze_offset_x_right: Option<f32>,
    pub gaze_gain_x_left: Option<f32>,
    pub gaze_gain_x_right: Option<f32>,
    /// The user's own multipliers on how far the gaze goes left, right, up and down from the fitted zero point, applied
    /// after the eye fit's correction (see main.rs, `scale_gaze`). The eye fit never changes them. 1.0 leaves the gaze
    /// exactly as it is.
    pub gaze_scale_left: f32,
    pub gaze_scale_right: f32,
    pub gaze_scale_up: f32,
    pub gaze_scale_down: f32,
    /// Stream each sample's sent gaze to the panel, which shows it as dots (debug). Not a command-line option.
    pub gaze_debug_dots: bool,
    /// With the dots on and a pupil map: one more dot for the gaze of the source not in use (Valve's while
    /// gaze_source is "pupil", the pupils' while it is "valve"), for the panel only; nothing sent changes (dots.rs).
    pub gaze_debug_dots_compare: bool,
    /// Take the headset's slip, as eyecam-rec sees it in the glints, out of the pupil gaze (pupil_slip.rs; a test).
    /// Off: the pupil gaze exactly as before. Not a command-line option.
    pub pupil_slip_correction: bool,
    /// With gaze_source "valve" and a pupil map for both eyes: Valve's gaze with a guard from the pupils (gaze_guard.rs;
    /// a test): a step Valve's gaze makes by itself, while the pupils and the glints say neither the eyes nor the
    /// headset moved, is taken back out. Off: Valve's gaze exactly as before. Not a command-line option.
    pub gaze_guard: bool,
    /// Each eye's Frame openness measured by the panel's eye fit: eyes shut, and open while looking
    /// up, straight ahead and down. None until fitted; see `lid_fit`. Not command-line options.
    pub lid_fit_closed_left: Option<f32>,
    pub lid_fit_closed_right: Option<f32>,
    pub lid_fit_up_left: Option<f32>,
    pub lid_fit_up_right: Option<f32>,
    pub lid_fit_open_left: Option<f32>,
    pub lid_fit_open_right: Option<f32>,
    pub lid_fit_down_left: Option<f32>,
    pub lid_fit_down_right: Option<f32>,
    /// Where the sent gaze comes from: "valve" (the default) or "eyeball" (a test; see GazeSource and eyeball.rs).
    /// "pupil" in config.json (a test) is each pupil's position in its eye camera's picture, mapped by its own map from
    /// the whole eye fit, with the headset's slip taken out by the two glints over the pupil (glint_pair.rs): it runs as
    /// "eyeball" with eyeball_input "pupil" and `pupil_source` (parse); GazeSource::Pupil itself is still there for the
    /// code.
    pub gaze_source: GazeSource,
    /// config.json asks for gaze_source "pupil": run as Eyeball with eyeball_input Pupil and the glint-pair correction.
    /// Not a setting of its own.
    #[serde(skip)]
    pub pupil_source: bool,
    /// With gaze_source "eyeball": what each eye's map takes, "filter" (the default: the eyeball filter's angles) or
    /// "pupil" (a trial: the pupil centre's place in the eye camera's picture, frame by frame; see EyeballInput). Each has
    /// its own map in a file of its own (eyeball_map.rs path_for), fitted by a whole eye fit with it chosen.
    pub eyeball_input: EyeballInput,
    /// Each eye's pupil map, written by the panel's eye fit: from the eye's pupil pair (u, v) as the eye server gives
    /// it (estimate_extra 0 and 1 for the left eye, 2 and 3 for the right: the pupil centre in the eye camera's picture,
    /// in the eye server's own units, which its self-calibration does not move) to the direction that eye looks, in
    /// degrees (yaw: right +, pitch: up +, both from straight ahead like the gaze angles):
    /// yaw = pupil_yaw + pupil_yaw_u * u + pupil_yaw_v * v, and pitch the same with the pupil_pitch* values.
    /// pupil_yaw / pupil_pitch are degrees, the _u / _v slopes degrees per unit. An eye's six are all set or all null
    /// (null: not fitted). Not command-line options.
    pub pupil_yaw_left: Option<f32>,
    pub pupil_yaw_u_left: Option<f32>,
    pub pupil_yaw_v_left: Option<f32>,
    pub pupil_pitch_left: Option<f32>,
    pub pupil_pitch_u_left: Option<f32>,
    pub pupil_pitch_v_left: Option<f32>,
    pub pupil_yaw_right: Option<f32>,
    pub pupil_yaw_u_right: Option<f32>,
    pub pupil_yaw_v_right: Option<f32>,
    pub pupil_pitch_right: Option<f32>,
    pub pupil_pitch_u_right: Option<f32>,
    pub pupil_pitch_v_right: Option<f32>,
    /// Each eye's centre for this wear: degrees added to its mapped yaw and pitch. The eye fit writes it from its own
    /// centre dot, and each re-center from its dot (the headset sits a little differently each time it is put on).
    /// null = 0. Not command-line options.
    pub pupil_center_yaw_left: Option<f32>,
    pub pupil_center_pitch_left: Option<f32>,
    pub pupil_center_yaw_right: Option<f32>,
    pub pupil_center_pitch_right: Option<f32>,
}

/// One eye's fitted openness readings (Frame openness, before any scale).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LidFit {
    pub closed: f32,
    pub up: f32,
    pub open: f32,
    pub down: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sending: true,
            output: OutputKind::Vrchat,
            host: "auto".into(),
            port: None,
            prefix: "/FT".into(),
            lan_only: true,
            extra_outputs: Vec::new(),
            extras_error: None,
            eye_tracking_active: ActiveType::Bool,
            steamlink_params: false,
            native_eyes: false,
            vrc_face_tracking: false,
            camera_lids: true,
            camera_cheek: false,
            pupils_to_vrchat: true,
            camera_close_gate: true,
            camera_closed_doubt: true,
            pupil_bits: 0,
            lid_widen: Widen::Normal,
            widen: true,
            brow_from_widen: false,
            brow_strength: 0.8,
            scales_predate_fit: false,
            raw: false,
            gaze_min_cutoff: 0.3,
            gaze_beta: 1.5,
            gaze_d_cutoff: 0.5,
            gaze_deadzone: 0.005,
            gaze_hold_below: 0.5,
            independent_eyes: false,
            own_eye_gaze: 0.0,
            lid_min_cutoff: 6.0,
            lid_beta: 5.0,
            lid_closed: 0.30,
            lid_open: 0.80,
            lid_widen_start: 0.92,
            lid_wide: 1.00,
            lid_scale_left: None,
            lid_scale_right: None,
            lid_calibration: true,
            lid_sync: 0.4,
            gaze_quality_limit: 0.0,
            blink_hold_ms: 80.0,
            despike: true,
            blink_sync_below: 0.35,
            camera_lid_floor: 0.0,
            lid_open_snap: 0.53,
            camera_lid_open_snap: 0.63,
            gaze_offset_x: 0.0,
            gaze_offset_y: 0.0,
            gaze_gain_x: 1.0,
            gaze_gain_up: 1.0,
            gaze_gain_down: 1.0,
            gaze_roll_deg: 0.0,
            gaze_down_hold_x_deg: 24.0,
            gaze_offset_x_left: None,
            gaze_offset_x_right: None,
            gaze_gain_x_left: None,
            gaze_gain_x_right: None,
            gaze_scale_left: 1.0,
            gaze_scale_right: 1.0,
            gaze_scale_up: 1.0,
            gaze_scale_down: 1.0,
            gaze_debug_dots: false,
            gaze_debug_dots_compare: false,
            pupil_slip_correction: false,
            gaze_guard: false,
            lid_fit_closed_left: None,
            lid_fit_closed_right: None,
            lid_fit_up_left: None,
            lid_fit_up_right: None,
            lid_fit_open_left: None,
            lid_fit_open_right: None,
            lid_fit_down_left: None,
            lid_fit_down_right: None,
            gaze_source: GazeSource::Valve,
            pupil_source: false,
            eyeball_input: EyeballInput::Filter,
            pupil_yaw_left: None,
            pupil_yaw_u_left: None,
            pupil_yaw_v_left: None,
            pupil_pitch_left: None,
            pupil_pitch_u_left: None,
            pupil_pitch_v_left: None,
            pupil_yaw_right: None,
            pupil_yaw_u_right: None,
            pupil_yaw_v_right: None,
            pupil_pitch_right: None,
            pupil_pitch_u_right: None,
            pupil_pitch_v_right: None,
            pupil_center_yaw_left: None,
            pupil_center_pitch_left: None,
            pupil_center_yaw_right: None,
            pupil_center_pitch_right: None,
        }
    }
}

impl Settings {
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(self.output.default_port())
    }

    /// What keeps extra_outputs from being used as written, for config_error: the list itself, and each entry that
    /// can't be used ("extra_outputs entry 2: ..."). None when all is well.
    pub fn extras_problems(&self) -> Option<String> {
        let entries = self.extra_outputs.iter().enumerate().filter_map(|(index, extra)| {
            extra.error.as_ref().map(|error| format!("extra_outputs entry {}: {error}", index + 1))
        });
        let problems: Vec<String> = self.extras_error.iter().cloned().chain(entries).collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    /// Whether the user's gaze scale changes anything (not 1 on all four sides).
    pub fn gaze_scaled(&self) -> bool {
        [self.gaze_scale_left, self.gaze_scale_right, self.gaze_scale_up, self.gaze_scale_down] != [1.0; 4]
    }

    /// Each eye's fit, if all four of its readings are set.
    pub fn lid_fit(&self) -> [Option<LidFit>; 2] {
        let fit = |closed: Option<f32>, up: Option<f32>, open: Option<f32>, down: Option<f32>| {
            Some(LidFit {
                closed: closed?,
                up: up?,
                open: open?,
                down: down?,
            })
        };
        [
            fit(
                self.lid_fit_closed_left,
                self.lid_fit_up_left,
                self.lid_fit_open_left,
                self.lid_fit_down_left,
            ),
            fit(
                self.lid_fit_closed_right,
                self.lid_fit_up_right,
                self.lid_fit_open_right,
                self.lid_fit_down_right,
            ),
        ]
    }

    /// The eight lid fit readings: closed, up, open and down for the left eye, then the right.
    fn lid_fit_readings(&self) -> [[Option<f32>; 4]; 2] {
        [
            [self.lid_fit_closed_left, self.lid_fit_up_left, self.lid_fit_open_left, self.lid_fit_down_left],
            [
                self.lid_fit_closed_right,
                self.lid_fit_up_right,
                self.lid_fit_open_right,
                self.lid_fit_down_right,
            ],
        ]
    }

    /// Each eye's six pupil map values as written (left, then right): the yaw constant, yaw per u, yaw per v, then the
    /// same for pitch.
    pub fn pupil_map_values(&self) -> [[Option<f32>; 6]; 2] {
        [
            [
                self.pupil_yaw_left,
                self.pupil_yaw_u_left,
                self.pupil_yaw_v_left,
                self.pupil_pitch_left,
                self.pupil_pitch_u_left,
                self.pupil_pitch_v_left,
            ],
            [
                self.pupil_yaw_right,
                self.pupil_yaw_u_right,
                self.pupil_yaw_v_right,
                self.pupil_pitch_right,
                self.pupil_pitch_u_right,
                self.pupil_pitch_v_right,
            ],
        ]
    }

    /// Each eye's pupil centre as written (yaw, pitch; None counts as 0).
    pub fn pupil_centers(&self) -> [[Option<f32>; 2]; 2] {
        [
            [self.pupil_center_yaw_left, self.pupil_center_pitch_left],
            [self.pupil_center_yaw_right, self.pupil_center_pitch_right],
        ]
    }

    pub fn validate(&self) -> Result<(), String> {
        let numbers = [
            self.gaze_min_cutoff,
            self.gaze_beta,
            self.gaze_d_cutoff,
            self.gaze_deadzone,
            self.gaze_hold_below,
            self.own_eye_gaze,
            self.lid_min_cutoff,
            self.lid_beta,
            self.lid_closed,
            self.lid_open,
            self.lid_widen_start,
            self.lid_wide,
            self.lid_sync,
            self.gaze_quality_limit,
            self.blink_hold_ms,
            self.blink_sync_below,
            self.camera_lid_floor,
            self.lid_open_snap,
            self.camera_lid_open_snap,
            self.gaze_offset_x,
            self.gaze_offset_y,
            self.gaze_gain_x,
            self.gaze_gain_up,
            self.gaze_gain_down,
            self.gaze_roll_deg,
            self.gaze_down_hold_x_deg,
            self.gaze_scale_left,
            self.gaze_scale_right,
            self.gaze_scale_up,
            self.gaze_scale_down,
            self.brow_strength,
        ];
        let scales = [self.lid_scale_left, self.lid_scale_right];
        let eye_offsets = [self.gaze_offset_x_left, self.gaze_offset_x_right];
        let eye_gains = [self.gaze_gain_x_left, self.gaze_gain_x_right];
        let lid_fit = self.lid_fit_readings();
        let fitted = lid_fit.iter().flatten().flatten();
        let pupil_map = self.pupil_map_values();
        let pupil_centers = self.pupil_centers();
        if !numbers
            .iter()
            .chain(scales.iter().flatten())
            .chain(eye_offsets.iter().chain(&eye_gains).flatten())
            .chain(fitted.clone())
            .chain(pupil_map.iter().flatten().flatten())
            .chain(pupil_centers.iter().flatten().flatten())
            .all(|value| value.is_finite())
        {
            return Err("settings must be finite numbers".into());
        }
        if !host_ok(&self.host) {
            return Err("host must be \"auto\", an IP address or a host name without a port".into());
        }
        if self.port == Some(0) {
            return Err("port must be between 1 and 65535".into());
        }
        if !(self.prefix.is_empty() || self.prefix.starts_with('/')) {
            return Err("prefix must be empty or an OSC path starting with /".into());
        }
        // Every number is finite by now, so plain comparisons are safe.
        if self.lid_closed >= self.lid_open {
            return Err("lid_closed must be below lid_open".into());
        }
        if self.lid_open > self.lid_widen_start {
            return Err("lid_widen_start must not be below lid_open".into());
        }
        let cutoffs_ok = [self.gaze_min_cutoff, self.gaze_d_cutoff, self.lid_min_cutoff]
            .iter()
            .all(|cutoff| *cutoff > 0.0);
        let non_negative_ok = [self.gaze_beta, self.lid_beta, self.gaze_deadzone]
            .iter()
            .all(|value| *value >= 0.0);
        if !cutoffs_ok || !non_negative_ok {
            return Err("filter cutoffs must be positive; betas and the deadzone non-negative".into());
        }
        if !scales.iter().flatten().all(|scale| *scale > 0.0) {
            return Err("lid_scale_left/right must be positive".into());
        }
        if self.pupil_bits > MAX_PUPIL_BITS {
            return Err(format!("pupil_bits must be 0 (a float only) to {MAX_PUPIL_BITS}"));
        }
        if !(0.0..=1.0).contains(&self.brow_strength) {
            return Err("brow_strength must be between 0 and 1".into());
        }
        if !(0.0..=1.0).contains(&self.own_eye_gaze) {
            return Err("own_eye_gaze must be between 0 and 1".into());
        }
        if self.lid_sync < 0.0 {
            return Err("lid_sync must be non-negative".into());
        }
        if self.gaze_quality_limit < 0.0 || self.blink_hold_ms < 0.0 || self.blink_sync_below < 0.0 {
            return Err("gaze_quality_limit, blink_hold_ms and blink_sync_below must be non-negative".into());
        }
        if !CAMERA_LID_FLOOR_RANGE.contains(&self.camera_lid_floor) {
            return Err("camera_lid_floor must be between 0 and 0.75".into());
        }
        if !LID_OPEN_SNAP_RANGE.contains(&self.lid_open_snap) {
            return Err("lid_open_snap must be between 0 and 0.75 (0.75 = off)".into());
        }
        if !LID_OPEN_SNAP_RANGE.contains(&self.camera_lid_open_snap) {
            return Err("camera_lid_open_snap must be between 0 and 0.75 (0.75 = off)".into());
        }
        if !(GAZE_OFFSET_RANGE.contains(&self.gaze_offset_x) && GAZE_OFFSET_RANGE.contains(&self.gaze_offset_y)) {
            return Err("gaze_offset_x/y must be between -0.5 and 0.5".into());
        }
        if !eye_offsets.iter().flatten().all(|offset| GAZE_OFFSET_RANGE.contains(offset)) {
            return Err("gaze_offset_x_left/right must be between -0.5 and 0.5".into());
        }
        if !eye_gains.iter().flatten().all(|gain| GAZE_GAIN_RANGE.contains(gain)) {
            return Err("gaze_gain_x_left/right must be between 0.5 and 2".into());
        }
        let gains = [self.gaze_gain_x, self.gaze_gain_up, self.gaze_gain_down];
        if !gains.iter().all(|gain| GAZE_GAIN_RANGE.contains(gain)) {
            return Err("gaze_gain_x/up/down must be between 0.5 and 2".into());
        }
        if !GAZE_ROLL_RANGE.contains(&self.gaze_roll_deg) {
            return Err("gaze_roll_deg must be between -20 and 20".into());
        }
        if !(0.0..=45.0).contains(&self.gaze_down_hold_x_deg) {
            return Err("gaze_down_hold_x_deg must be between 0 and 45".into());
        }
        let gaze_scales = [self.gaze_scale_left, self.gaze_scale_right, self.gaze_scale_up, self.gaze_scale_down];
        if !gaze_scales.iter().all(|scale| GAZE_SCALE_RANGE.contains(scale)) {
            return Err("gaze_scale_left/right/up/down must be between 0.05 and 2".into());
        }
        if !lid_fit.iter().all(|eye| eye.iter().all(Option::is_some) || eye.iter().all(Option::is_none)) {
            return Err("an eye's lid_fit_* values must all be set, or all null".into());
        }
        if !fitted.clone().all(|value| (0.0..=1.5).contains(value)) {
            return Err("lid_fit_* values must be between 0 and 1.5".into());
        }
        let apart = |fit: &LidFit| [fit.up, fit.open, fit.down].iter().all(|open| *open >= fit.closed + LID_FIT_MIN_RANGE);
        if !self.lid_fit().iter().flatten().all(apart) {
            return Err("lid_fit_closed must be at least 0.1 below the open lid_fit_* values".into());
        }
        if !pupil_map.iter().all(|eye| eye.iter().all(Option::is_some) || eye.iter().all(Option::is_none)) {
            return Err("an eye's pupil_yaw* and pupil_pitch* values must all be set, or all null".into());
        }
        let in_range = |eye: &[Option<f32>; 6]| {
            eye.iter().enumerate().all(|(index, value)| {
                let range = if index % 3 == 0 { &PUPIL_MAP_BASE_RANGE } else { &PUPIL_MAP_SLOPE_RANGE };
                value.is_none_or(|value| range.contains(&value))
            })
        };
        if !pupil_map.iter().all(in_range) {
            return Err(
                "pupil_yaw and pupil_pitch must be between -360 and 360, their _u and _v between -10000 and 10000".into(),
            );
        }
        if !pupil_centers.iter().flatten().flatten().all(|center| PUPIL_CENTER_RANGE.contains(center)) {
            return Err("pupil_center_* must be between -45 and 45".into());
        }
        Ok(())
    }
}

/// A request from the panel to average the gaze for a moment while the user looks at a target.
#[derive(Clone, Debug, PartialEq)]
pub struct GazeCapture {
    /// A new id is a new request.
    pub id: i64,
    /// Which target the user looks at ("center", "up", ...); only passed back with the result.
    pub target: String,
    /// How long it lasts (sample time) and how much of its start is skipped, in seconds.
    pub seconds: f64,
    pub skip: f64,
}

/// Keys the panel uses to send one-off requests rather than settings.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Requests {
    /// Bumped to make the learned eyelid calibration start over.
    calibration_reset: i64,
    /// `{"id": 3, "target": "center", "seconds": 2.0, "skip": 0.3}` (the last two optional). Read loosely, so a bad
    /// value never rejects the settings.
    gaze_capture: serde_json::Value,
}

impl Requests {
    /// The gaze capture request's id (0 without one) and the request itself.
    fn gaze_capture(&self) -> (i64, Option<GazeCapture>) {
        let id = self.gaze_capture.get("id").and_then(serde_json::Value::as_i64);
        let target = self.gaze_capture.get("target").and_then(serde_json::Value::as_str);
        let number = |key: &str| self.gaze_capture.get(key).and_then(serde_json::Value::as_f64);
        let seconds = number("seconds")
            .unwrap_or(CAPTURE_SECONDS)
            .clamp(*CAPTURE_SECONDS_RANGE.start(), *CAPTURE_SECONDS_RANGE.end());
        let skip = number("skip").unwrap_or(CAPTURE_SKIP).clamp(0.0, seconds - 0.2);
        match (id, target) {
            (Some(id), Some(target)) => (
                id,
                Some(GazeCapture {
                    id,
                    target: target.chars().take(MAX_TARGET_CHARS).collect(),
                    seconds,
                    skip,
                }),
            ),
            _ => (0, None),
        }
    }
}

/// What config.json asks for besides settings.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    calibration_reset: i64,
    capture_id: i64,
    capture: Option<GazeCapture>,
    /// The lines to log for what it still asks for that was removed (ETVR_REMOVED, V1_REMOVED), each logged once per
    /// run.
    removed: Vec<&'static str>,
}

/// Parse config.json: missing keys keep their defaults and unknown keys are ignored.
fn parse(text: &str) -> Result<(Settings, Asked), String> {
    let mut settings: Settings = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let written: serde_json::Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let mut removed = Vec::new();
    // "etvr" was read as "vrchat" (OutputKind); the ETVR port set with it is the ETVR module's, where nothing listens
    // for VRChat's parameters. Another port was set by hand for something else (an OSC router, say), and is kept
    if written.get("output").and_then(serde_json::Value::as_str) == Some("etvr") {
        removed.push(ETVR_REMOVED);
        if written.get("port").and_then(serde_json::Value::as_u64) == Some(ETVR_PORT) {
            settings.port = None;
        }
    }
    // eye_behavior is no setting any more: whatever it says is ignored, and 1 (the eyes as up to 0.7.5) logged
    if written.get("eye_behavior").and_then(serde_json::Value::as_u64) == Some(1) {
        removed.push(V1_REMOVED);
    }
    // gaze_source "pupil" (each pupil's position in its eye camera's picture) runs as "eyeball" with eyeball_input
    // "pupil" and the glint-pair correction; the eye server's pupil map is read as before
    if settings.gaze_source == GazeSource::Pupil {
        settings.gaze_source = GazeSource::Eyeball;
        settings.eyeball_input = EyeballInput::Pupil;
        settings.pupil_source = true;
    }
    let scaled = ["lid_scale_left", "lid_scale_right"]
        .iter()
        .any(|name| written.get(name).is_some_and(|value| !value.is_null()));
    settings.scales_predate_fit = scaled && written.get("lid_widen").is_none();
    if let Some(share) = written.get("lid_open_snap").and_then(serde_json::Value::as_f64) {
        if share > f64::from(*LID_OPEN_SNAP_RANGE.end()) && share <= 1.0 {
            settings.lid_open_snap = snap_from_share(share as f32);
        }
    }
    (settings.extra_outputs, settings.extras_error) = parse_extras(written.get("extra_outputs"));
    let requests: Requests = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let (capture_id, capture) = requests.gaze_capture();
    let asked = Asked {
        calibration_reset: requests.calibration_reset,
        capture_id,
        capture,
        removed,
    };
    Ok((settings, asked))
}

/// The lines to log for what the command line still asks for that was removed: --output etvr (read as vrchat, see
/// OutputKind) and --eye-behavior 1 (taken and ignored). A port given there with --output etvr is kept: everything on
/// the command line is the user's own choice.
pub fn removed_options(args: &Args, matches: &ArgMatches) -> Vec<&'static str> {
    let given = |id: &str| matches.value_source(id) == Some(ValueSource::CommandLine);
    let mut removed = Vec::new();
    let etvr = matches.get_raw("output").is_some_and(|mut values| values.any(|value| value == "etvr"));
    if given("output") && etvr {
        removed.push(ETVR_REMOVED);
    }
    if args.eye_behavior == Some(1) {
        removed.push(V1_REMOVED);
    }
    removed
}

/// Where a lid_open_snap from when it was a share of the eye's open reading started, as an eyelid (VRCFT, to 0.01):
/// for a fit that reads OLD_SNAP_CLOSED shut and 1.000 open, through the fit's closed margin.
pub fn snap_from_share(share: f32) -> f32 {
    let fraction = (share - OLD_SNAP_CLOSED) / (1.0 - OLD_SNAP_CLOSED);
    let lid = crate::LID_RELAXED * (fraction - crate::LID_FIT_CLOSED_MARGIN) / (1.0 - crate::LID_FIT_CLOSED_MARGIN);
    ((lid * 100.0).round() / 100.0).clamp(*LID_OPEN_SNAP_RANGE.start(), *LID_OPEN_SNAP_RANGE.end())
}

/// Ids of the options that were typed on the command line rather than left at their defaults.
pub fn given_options(matches: &ArgMatches) -> HashSet<String> {
    matches
        .ids()
        .filter(|id| matches.value_source(id.as_str()) == Some(ValueSource::CommandLine))
        .map(|id| id.to_string())
        .collect()
}

/// Split `--target HOST:PORT` (HOST may be a bracketed IPv6 address).
pub fn split_target(target: &str) -> Option<(String, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    let port = port.parse().ok()?;
    (!host.is_empty()).then(|| (host.to_owned(), port))
}

/// Overwrite `settings` with the options given on the command line; returns the keys they pin.
pub fn apply_args(settings: &mut Settings, args: &Args, given: &HashSet<String>) -> Vec<&'static str> {
    let mut locked = Vec::new();
    macro_rules! pin {
        ($($field:ident),*) => {$(
            if given.contains(stringify!($field)) {
                settings.$field = args.$field;
                locked.push(stringify!($field));
            }
        )*};
    }
    pin!(output, eye_tracking_active, steamlink_params, native_eyes, vrc_face_tracking, lid_widen, pupil_bits);
    // Given on the command line: this is 0.6.0 or later, whatever the file says
    if given.contains("lid_widen") {
        settings.scales_predate_fit = false;
    }
    if given.contains("target") {
        locked.push("host");
        // main() has already rejected anything that is neither "auto" nor HOST:PORT.
        match split_target(&args.target) {
            Some((host, port)) => {
                settings.host = host;
                settings.port = Some(port);
                locked.push("port");
            }
            _ => settings.host = "auto".into(),
        }
    }
    if given.contains("port") && !locked.contains(&"port") {
        settings.port = args.port;
        locked.push("port");
    }
    if given.contains("prefix") {
        settings.prefix.clone_from(&args.prefix);
        locked.push("prefix");
    }
    if given.contains("no_lan_only") {
        settings.lan_only = !args.no_lan_only;
        locked.push("lan_only");
    }
    // The whole list, replacing the file's (and whatever was wrong with it); main() has already checked the options
    if given.contains("extra") || given.contains("no_extras") {
        settings.extra_outputs = args
            .extra
            .iter()
            .enumerate()
            .map(|(index, text)| {
                parse_extra_arg(index, text).unwrap_or_else(|why| ExtraOutput::unusable(default_name(index), why))
            })
            .collect();
        settings.extras_error = None;
        locked.push("extra_outputs");
    }
    pin!(
        raw,
        gaze_min_cutoff,
        gaze_beta,
        gaze_d_cutoff,
        gaze_deadzone,
        gaze_hold_below,
        independent_eyes,
        own_eye_gaze,
        lid_min_cutoff,
        lid_beta,
        lid_closed,
        lid_open,
        lid_widen_start,
        lid_wide,
        lid_scale_left,
        lid_scale_right
    );
    if given.contains("no_lid_calibration") {
        settings.lid_calibration = !args.no_lid_calibration;
        locked.push("lid_calibration");
    }
    pin!(lid_sync, gaze_quality_limit, blink_hold_ms);
    if given.contains("no_despike") {
        settings.despike = !args.no_despike;
        locked.push("despike");
    }
    if given.contains("no_widen") {
        settings.widen = !args.no_widen;
        locked.push("widen");
    }
    pin!(brow_from_widen, brow_strength, camera_cheek);
    if given.contains("no_camera_lids") {
        settings.camera_lids = !args.no_camera_lids;
        locked.push("camera_lids");
    }
    if given.contains("no_pupils_to_vrchat") {
        settings.pupils_to_vrchat = !args.no_pupils_to_vrchat;
        locked.push("pupils_to_vrchat");
    }
    if given.contains("no_camera_close_gate") {
        settings.camera_close_gate = !args.no_camera_close_gate;
        locked.push("camera_close_gate");
    }
    if given.contains("no_camera_closed_doubt") {
        settings.camera_closed_doubt = !args.no_camera_closed_doubt;
        locked.push("camera_closed_doubt");
    }
    pin!(
        blink_sync_below,
        camera_lid_floor,
        lid_open_snap,
        camera_lid_open_snap,
        gaze_offset_x,
        gaze_offset_y,
        gaze_gain_x,
        gaze_gain_up,
        gaze_gain_down,
        gaze_roll_deg,
        gaze_down_hold_x_deg,
        gaze_offset_x_left,
        gaze_offset_x_right,
        gaze_gain_x_left,
        gaze_gain_x_right,
        gaze_scale_left,
        gaze_scale_right,
        gaze_scale_up,
        gaze_scale_down
    );
    // "/" alone means no prefix, like "".
    let prefix = settings.prefix.trim_end_matches('/');
    settings.prefix = prefix.to_owned();
    locked
}

pub struct Reload {
    pub settings: Settings,
    pub reset_calibration: bool,
    pub gaze_capture: Option<GazeCapture>,
}

/// Watches the config file and merges it with the command line whenever it changes.
pub struct Config {
    pub path: Option<PathBuf>,
    args: Args,
    given: HashSet<String>,
    pub locked: Vec<&'static str>,
    pub error: Option<String>,
    // Modification time, size and inode; None while the file does not exist.
    stamp: Option<(i64, i64, u64, u64)>,
    last_check: Instant,
    // calibration_reset and the gaze capture id from the last good read (0 without a file);
    // None until there has been one.
    reset: Option<i64>,
    capture_id: Option<i64>,
    // The lines about removed settings logged so far (log_removed), so each goes out once however often the file is
    // read again.
    logged: Vec<&'static str>,
    // What was last logged about extra_outputs (note_extras), so it is logged again only when it changes.
    logged_extras: Option<String>,
}

impl Config {
    pub fn new(path: Option<PathBuf>, args: Args, given: HashSet<String>) -> Self {
        let locked = apply_args(&mut Settings::default(), &args, &given);
        Self {
            path,
            args,
            given,
            locked,
            error: None,
            stamp: None,
            last_check: Instant::now(),
            reset: None,
            capture_id: None,
            logged: Vec::new(),
            logged_extras: None,
        }
    }

    /// Log each of these lines about removed settings (from the file or the command line) that this run has not yet.
    pub fn log_removed(&mut self, lines: &[&'static str]) {
        for line in lines {
            if !self.logged.contains(line) {
                eprintln!("{line}");
                self.logged.push(line);
            }
        }
    }

    /// The settings to start with. A broken file falls back to the defaults (plus options) and is
    /// reported in `error`; only invalid command-line options are fatal.
    pub fn load(&mut self) -> Result<Settings, String> {
        let mut fallback = Settings::default();
        apply_args(&mut fallback, &self.args, &self.given);
        fallback.validate()?;
        self.stamp = self.stamp();
        match self.read() {
            Ok((settings, asked)) => {
                if let Some(asked) = &asked {
                    eprintln!("Loaded {}", self.display_path());
                    self.log_removed(&asked.removed);
                }
                self.note_extras(&settings);
                // Whatever the file asked for before this start is not repeated.
                self.reset = Some(asked.as_ref().map_or(0, |asked| asked.calibration_reset));
                self.capture_id = Some(asked.as_ref().map_or(0, |asked| asked.capture_id));
                Ok(settings)
            }
            Err(error) => {
                eprintln!("{}: {error}; using the defaults", self.display_path());
                self.error = Some(error);
                Ok(fallback)
            }
        }
    }

    /// Check the file once a second; returns new settings when it changed and is valid.
    pub fn poll(&mut self) -> Option<Reload> {
        if self.last_check.elapsed() < CHECK_INTERVAL {
            return None;
        }
        self.last_check = Instant::now();
        self.check()
    }

    fn check(&mut self) -> Option<Reload> {
        let stamp = self.stamp();
        if stamp == self.stamp {
            return None;
        }
        self.stamp = stamp;
        match self.read() {
            Ok((settings, asked)) => {
                match &asked {
                    Some(asked) => {
                        eprintln!("Loaded {}", self.display_path());
                        self.log_removed(&asked.removed);
                    }
                    None => eprintln!("{} is gone; using the defaults", self.display_path()),
                }
                self.note_extras(&settings);
                // Removing the file resets the counters to 0 but is not itself a request.
                let reset = asked.as_ref().map(|asked| asked.calibration_reset);
                let reset_calibration = reset.is_some_and(|new| self.reset.is_some_and(|old| old != new));
                self.reset = Some(reset.unwrap_or(0));
                let capture_id = asked.as_ref().map(|asked| asked.capture_id);
                let new_capture = capture_id.is_some_and(|new| self.capture_id.is_some_and(|old| old != new));
                self.capture_id = Some(capture_id.unwrap_or(0));
                let gaze_capture = asked.and_then(|asked| asked.capture).filter(|_| new_capture);
                Some(Reload {
                    settings,
                    reset_calibration,
                    gaze_capture,
                })
            }
            Err(error) => {
                eprintln!("{}: {error}; keeping the previous settings", self.display_path());
                self.error = Some(error);
                None
            }
        }
    }

    /// Keep what keeps extra_outputs from being used as written as `error` (the rest of the file is used), and log it
    /// when it is new.
    fn note_extras(&mut self, settings: &Settings) {
        let problems = settings.extras_problems();
        if let Some(problems) = problems.as_ref().filter(|problems| self.logged_extras.as_ref() != Some(*problems)) {
            eprintln!("{}: {problems}; the rest is used", self.display_path());
        }
        self.logged_extras.clone_from(&problems);
        self.error = problems;
    }

    /// The merged settings, and the requests if the file exists.
    fn read(&self) -> Result<(Settings, Option<Asked>), String> {
        let text = match self.path.as_deref().map(fs::read_to_string) {
            Some(Ok(text)) => Some(text),
            Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error.to_string());
            }
            _ => None,
        };
        let (mut settings, mut asked) = match text {
            Some(text) => parse(&text).map(|(settings, asked)| (settings, Some(asked)))?,
            None => (Settings::default(), None),
        };
        // An output given on the command line is sent instead of the file's, so the file's "etvr" is not what goes
        // out (--output etvr itself is logged by removed_options)
        if let Some(asked) = asked.as_mut().filter(|_| self.given.contains("output")) {
            asked.removed.retain(|line| *line != ETVR_REMOVED);
        }
        apply_args(&mut settings, &self.args, &self.given);
        settings.validate()?;
        Ok((settings, asked))
    }

    fn stamp(&self) -> Option<(i64, i64, u64, u64)> {
        let metadata = fs::metadata(self.path.as_deref()?).ok()?;
        Some((metadata.mtime(), metadata.mtime_nsec(), metadata.size(), metadata.ino()))
    }

    fn display_path(&self) -> String {
        self.path
            .as_deref()
            .map_or_else(|| "config".into(), |path| path.display().to_string())
    }
}

/// `$XDG_CONFIG_HOME/frameeyeosc` or `~/.config/frameeyeosc`.
pub fn config_dir() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("frameeyeosc"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, FromArgMatches};
    use std::path::Path;

    fn cli(argv: &[&str]) -> (Args, HashSet<String>) {
        let matches = Args::command()
            .try_get_matches_from(std::iter::once("frameeyeosc").chain(argv.iter().copied()))
            .unwrap();
        (Args::from_arg_matches(&matches).unwrap(), given_options(&matches))
    }

    fn merged(file: &str, argv: &[&str]) -> Result<(Settings, Vec<&'static str>), String> {
        let (args, given) = cli(argv);
        let (mut settings, _) = parse(file)?;
        let locked = apply_args(&mut settings, &args, &given);
        settings.validate()?;
        Ok((settings, locked))
    }

    #[test]
    fn the_compare_dot_switch_is_off_unless_written() {
        let (settings, _) = merged("{}", &[]).unwrap();
        assert!(!settings.gaze_debug_dots_compare);
        let (settings, _) = merged(r#"{"gaze_debug_dots": true, "gaze_debug_dots_compare": true}"#, &[]).unwrap();
        assert!(settings.gaze_debug_dots && settings.gaze_debug_dots_compare);
        assert!(merged(r#"{"gaze_debug_dots_compare": 1}"#, &[]).is_err());
        // The glint slip correction: off unless set, a bool
        assert!(!merged("{}", &[]).unwrap().0.pupil_slip_correction);
        assert!(merged(r#"{"pupil_slip_correction": true}"#, &[]).unwrap().0.pupil_slip_correction);
        assert!(merged(r#"{"pupil_slip_correction": "on"}"#, &[]).is_err());
        // The gaze guard: off unless set, a bool
        assert!(!merged("{}", &[]).unwrap().0.gaze_guard);
        assert!(merged(r#"{"gaze_guard": true}"#, &[]).unwrap().0.gaze_guard);
        assert!(merged(r#"{"gaze_guard": 1}"#, &[]).is_err());
    }

    #[test]
    fn the_valve_raw_dot_switch_is_the_panels_own() {
        // gaze_debug_dots_valve_raw (the panel's Valve raw dot) is only read by the panel, like gaze_debug_rings: the
        // core takes config.json with it, on or off, exactly as without it (the dot comes from the sample's own
        // datagram, dots.rs, so nothing more is sent for it)
        let (plain, _) = merged(r#"{"gaze_debug_dots": true}"#, &[]).unwrap();
        for file in [
            r#"{"gaze_debug_dots": true, "gaze_debug_dots_valve_raw": true}"#,
            r#"{"gaze_debug_dots": true, "gaze_debug_dots_valve_raw": false, "gaze_debug_rings": false}"#,
        ] {
            assert_eq!(merged(file, &[]).unwrap().0, plain, "{file}");
        }
    }

    #[test]
    fn the_panels_pupil_limits_are_the_cores() {
        // The panel writes the pupil map and centres only within these (panel/src/gaze_fit.h); one value outside and
        // validate refuses the whole config.json, so the two must not drift apart
        let header = include_str!("../panel/src/gaze_fit.h");
        let limit = |name: &str| -> f32 {
            let line = header
                .lines()
                .find(|line| line.starts_with(&format!("constexpr double {name} = ")))
                .unwrap_or_else(|| panic!("{name} not in gaze_fit.h"));
            line.split('=').nth(1).unwrap().trim().trim_end_matches(';').parse().unwrap()
        };
        let symmetric = |range: &std::ops::RangeInclusive<f32>| {
            assert_eq!(*range.start(), -*range.end());
            *range.end()
        };
        assert_eq!(limit("kPupilMapBaseLimit"), symmetric(&PUPIL_MAP_BASE_RANGE));
        assert_eq!(limit("kPupilMapSlopeLimit"), symmetric(&PUPIL_MAP_SLOPE_RANGE));
        assert_eq!(limit("kPupilCenterLimit"), symmetric(&PUPIL_CENTER_RANGE));
    }

    #[test]
    fn gaze_source_and_the_pupil_map_are_read_and_checked() {
        let (settings, _) = merged("{}", &[]).unwrap();
        assert_eq!(settings.gaze_source, GazeSource::Valve);
        assert_eq!((settings.pupil_map_values(), settings.pupil_centers()), ([[None; 6]; 2], [[None; 2]; 2]));
        let map = r#""pupil_yaw_left": -40, "pupil_yaw_u_left": 200, "pupil_yaw_v_left": 0, "pupil_pitch_left": 20,
            "pupil_pitch_u_left": 0, "pupil_pitch_v_left": -200"#;
        let file = format!(r#"{{"gaze_source": "pupil", {map}, "pupil_center_yaw_left": 1.5}}"#);
        let (settings, locked) = merged(&file, &[]).unwrap();
        // ("pupil" is the eye camera's pupil position: eyeball with the pupil as its input and the glint-pair correction,
        // whatever eyeball_input says; the eye server's pupil map is read all the same)
        assert!(settings.gaze_source == GazeSource::Eyeball && locked.is_empty());
        assert!(settings.pupil_source && settings.eyeball_input == EyeballInput::Pupil);
        assert!(parse(&file).unwrap().1.removed.is_empty());
        let filter = merged(r#"{"gaze_source": "pupil", "eyeball_input": "filter"}"#, &[]).unwrap().0;
        assert!(filter.pupil_source && filter.eyeball_input == EyeballInput::Pupil);
        assert!(parse(r#"{"gaze_source": "eyeball"}"#).unwrap().1.removed.is_empty());
        let eyeball = merged(r#"{"gaze_source": "eyeball"}"#, &[]).unwrap().0;
        assert!(!eyeball.pupil_source && eyeball.eyeball_input == EyeballInput::Filter);
        assert!(!merged("{}", &[]).unwrap().0.pupil_source);
        let left = [Some(-40.0), Some(200.0), Some(0.0), Some(20.0), Some(0.0), Some(-200.0)];
        assert_eq!(settings.pupil_map_values(), [left, [None; 6]]);
        assert_eq!(settings.pupil_centers(), [[Some(1.5), None], [None, None]]);
        assert!(merged(r#"{"gaze_source": "valve", "pupil_center_pitch_right": null}"#, &[]).is_ok());
        assert_eq!(merged(r#"{"gaze_source": "eyeball"}"#, &[]).unwrap().0.gaze_source, GazeSource::Eyeball);
        // An unknown source, an eye's map half written, values out of range
        assert!(merged(r#"{"gaze_source": "camera"}"#, &[]).is_err());
        assert!(merged(r#"{"pupil_yaw_left": 1}"#, &[]).is_err());
        assert!(merged(&format!("{{{}}}", map.replace("200", "20000")), &[]).is_err());
        assert!(merged(&format!("{{{}}}", map.replace("-40", "-400")), &[]).is_err());
        assert!(merged(r#"{"pupil_center_pitch_right": 50}"#, &[]).is_err());
    }

    #[test]
    fn command_line_defaults_match_the_config_defaults() {
        let (settings, locked) = merged("{}", &[]).unwrap();
        assert_eq!(settings, Settings::default());
        assert!(locked.is_empty());
        // The option's own default is the setting's
        let (args, _) = cli(&[]);
        assert_eq!(args.eye_tracking_active, Settings::default().eye_tracking_active);
    }

    #[test]
    fn scales_from_before_lid_widen_are_marked() {
        let old = r#"{"lid_scale_left": 1.15, "lid_fit_closed_left": 0.2, "lid_fit_up_left": 0.9,
            "lid_fit_open_left": 0.85, "lid_fit_down_left": 0.7}"#;
        assert!(merged(old, &[]).unwrap().0.scales_predate_fit);
        // Written by 0.6.0 (lid_widen in it), or no scale at all, or --lid-widen given: not
        let new = old.replacen('{', r#"{"lid_widen": "normal", "#, 1);
        assert!(!merged(&new, &[]).unwrap().0.scales_predate_fit);
        assert!(!merged(r#"{"lid_scale_left": null}"#, &[]).unwrap().0.scales_predate_fit);
        assert!(!merged(old, &["--lid-widen", "low"]).unwrap().0.scales_predate_fit);
    }

    #[test]
    fn lid_widen_is_one_of_four() {
        for (text, kind) in [("off", Widen::Off), ("low", Widen::Low), ("normal", Widen::Normal), ("high", Widen::High)] {
            let (settings, _) = merged(&format!(r#"{{"lid_widen": "{text}"}}"#), &[]).unwrap();
            assert_eq!(settings.lid_widen, kind);
        }
        assert_eq!(merged("{}", &[]).unwrap().0.lid_widen, Widen::Normal);
        assert!(merged(r#"{"lid_widen": "max"}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"lid_widen": "off"}"#, &["--lid-widen", "high"]).unwrap();
        assert_eq!((settings.lid_widen, locked), (Widen::High, vec!["lid_widen"]));
    }

    #[test]
    fn widening_is_on_until_turned_off() {
        assert!(merged("{}", &[]).unwrap().0.widen);
        assert!(!merged(r#"{"widen": false}"#, &[]).unwrap().0.widen);
        assert!(merged(r#"{"widen": 0}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"widen": true}"#, &["--no-widen"]).unwrap();
        assert!(!settings.widen);
        assert_eq!(locked, ["widen"]);
        // lid_widen is a setting of its own
        let (settings, _) = merged(r#"{"widen": false}"#, &[]).unwrap();
        assert_eq!(settings.lid_widen, Widen::Normal);
    }

    #[test]
    fn brows_from_widening_are_off_until_turned_on() {
        let (settings, locked) = merged("{}", &[]).unwrap();
        assert_eq!((settings.brow_from_widen, settings.brow_strength, locked.len()), (false, 0.8, 0));
        let (settings, _) = merged(r#"{"brow_from_widen": true, "brow_strength": 0.5}"#, &[]).unwrap();
        assert_eq!((settings.brow_from_widen, settings.brow_strength), (true, 0.5));
        for bad in [r#"{"brow_from_widen": 1}"#, r#"{"brow_strength": 1.5}"#, r#"{"brow_strength": -0.1}"#] {
            assert!(merged(bad, &[]).is_err(), "{bad}");
        }
        let (settings, locked) =
            merged(r#"{"brow_strength": 0.2}"#, &["--brow-from-widen", "--brow-strength", "0.6"]).unwrap();
        assert_eq!((settings.brow_from_widen, settings.brow_strength), (true, 0.6));
        assert_eq!(locked, ["brow_from_widen", "brow_strength"]);
        // Widening off leaves it alone
        let (settings, _) = merged(r#"{"widen": false, "brow_from_widen": true}"#, &[]).unwrap();
        assert!(!settings.widen && settings.brow_from_widen);
    }

    #[test]
    fn own_eye_gaze_is_0_until_set() {
        let (settings, locked) = merged("{}", &[]).unwrap();
        assert_eq!((settings.own_eye_gaze, locked.len()), (0.0, 0));
        assert_eq!(merged(r#"{"own_eye_gaze": 0.7}"#, &[]).unwrap().0.own_eye_gaze, 0.7);
        for bad in [r#"{"own_eye_gaze": 1.1}"#, r#"{"own_eye_gaze": -0.1}"#, r#"{"own_eye_gaze": true}"#] {
            assert!(merged(bad, &[]).is_err(), "{bad}");
        }
        let (settings, locked) = merged(r#"{"own_eye_gaze": 0.2}"#, &["--own-eye-gaze", "1"]).unwrap();
        assert_eq!((settings.own_eye_gaze, locked), (1.0, vec!["own_eye_gaze"]));
        // As the status file has it, and back
        let text = serde_json::to_string(&Settings { own_eye_gaze: 0.5, ..Settings::default() }).unwrap();
        assert!(text.contains(r#""own_eye_gaze":0.5"#));
        assert_eq!(merged(&text, &[]).unwrap().0.own_eye_gaze, 0.5);
    }

    #[test]
    fn eye_tracking_active_is_bool_float_or_off() {
        for (text, kind) in [("bool", ActiveType::Bool), ("float", ActiveType::Float), ("off", ActiveType::Off)] {
            let (settings, _) = merged(&format!(r#"{{"eye_tracking_active": "{text}"}}"#), &[]).unwrap();
            assert_eq!(settings.eye_tracking_active, kind);
        }
        assert!(merged(r#"{"eye_tracking_active": "int"}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"eye_tracking_active": "off"}"#, &["--eye-tracking-active", "float"]).unwrap();
        assert_eq!((settings.eye_tracking_active, locked), (ActiveType::Float, vec!["eye_tracking_active"]));
    }

    #[test]
    fn steamlink_params_come_from_the_file_or_the_command_line() {
        assert!(!merged("{}", &[]).unwrap().0.steamlink_params);
        assert!(merged(r#"{"steamlink_params": true}"#, &[]).unwrap().0.steamlink_params);
        assert!(merged(r#"{"steamlink_params": "yes"}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"steamlink_params": false}"#, &["--steamlink-params"]).unwrap();
        assert!(settings.steamlink_params);
        assert_eq!(locked, ["steamlink_params"]);
    }

    #[test]
    fn missing_keys_keep_defaults_and_unknown_keys_are_ignored() {
        let (settings, asked) =
            parse(r#"{"version": 1, "language": "en", "lid_open": 0.85, "port": 9001, "extra": [1]}"#)
                .unwrap();
        assert_eq!(settings.lid_open, 0.85);
        assert_eq!(settings.port, Some(9001));
        assert_eq!(settings.lid_closed, 0.30);
        assert_eq!(settings.host, "auto");
        assert_eq!((asked.calibration_reset, asked.capture_id, asked.capture), (0, 0, None));
        assert_eq!(parse(r#"{"calibration_reset": 3}"#).unwrap().1.calibration_reset, 3);
        // Integers are fine where a decimal is expected.
        assert_eq!(parse(r#"{"lid_min_cutoff": 10}"#).unwrap().0.lid_min_cutoff, 10.0);
    }

    #[test]
    fn bad_files_and_values_are_rejected() {
        assert!(merged("{\"lid_open\": 0.8,", &[]).is_err());
        assert!(merged(r#"{"output": "osc"}"#, &[]).is_err());
        assert!(merged(r#"{"port": 70000}"#, &[]).is_err());
        assert!(merged(r#"{"port": 0}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_beta": "fast"}"#, &[]).is_err());
        assert!(merged(r#"{"lid_closed": 0.9}"#, &[]).is_err());
        assert!(merged(r#"{"lid_widen_start": 0.5}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_min_cutoff": 0}"#, &[]).is_err());
        assert!(merged(r#"{"lid_scale_left": -1}"#, &[]).is_err());
        assert!(merged(r#"{"lid_sync": -0.1}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_quality_limit": -0.01}"#, &[]).is_err());
        assert!(merged(r#"{"blink_hold_ms": -1}"#, &[]).is_err());
        assert!(merged(r#"{"blink_sync_below": -0.1}"#, &[]).is_err());
        assert!(merged(r#"{"camera_lid_floor": -0.05}"#, &[]).is_err());
        assert!(merged(r#"{"camera_lid_floor": 0.8}"#, &[]).is_err());
        assert!(merged(r#"{"camera_lid_floor": "low"}"#, &[]).is_err());
        assert!(merged(r#"{"despike": 1}"#, &[]).is_err());
        assert!(merged(r#"{"lid_wide": 1e300}"#, &[]).is_err());
        assert!(merged(r#"{"host": "192.168.0.60:9000"}"#, &[]).is_err());
        assert!(merged(r#"{"prefix": "FT"}"#, &[]).is_err());
        assert!(merged(r#"{"host": "fe80::1"}"#, &[]).is_ok());
        assert!(merged(r#"{"gaze_offset_y": -0.6}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_gain_up": 2.5}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_gain_x": 0.4}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_offset_x": 0.5, "gaze_gain_down": 0.5}"#, &[]).is_ok());
        assert!(merged(r#"{"gaze_down_hold_x_deg": -1}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_roll_deg": 20.5}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_roll_deg": -20}"#, &[]).is_ok());
        assert!(merged(r#"{"gaze_down_hold_x_deg": 0}"#, &[]).is_ok());
        assert!(merged(r#"{"gaze_offset_x_left": 0.6}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_gain_x_right": 3}"#, &[]).is_err());
        assert!(merged(r#"{"gaze_offset_x_left": -0.02, "gaze_gain_x_right": 1.1}"#, &[]).is_ok());
        let fitted = r#""lid_fit_closed_left": 0.15, "lid_fit_up_left": 0.93, "lid_fit_open_left": 0.92,
            "lid_fit_down_left": 0.78"#;
        assert!(merged(&format!("{{{fitted}}}"), &[]).is_ok());
        assert!(merged(&format!(r#"{{{fitted}, "lid_fit_open_right": 0.8}}"#), &[]).is_err());
        assert!(merged(r#"{"lid_fit_closed_left": 0.5, "lid_fit_up_left": 0.9, "lid_fit_open_left": 0.9,
            "lid_fit_down_left": 0.55}"#, &[]).is_err());
        assert!(merged(r#"{"lid_fit_closed_left": -0.1, "lid_fit_up_left": 0.9, "lid_fit_open_left": 0.9,
            "lid_fit_down_left": 0.8}"#, &[]).is_err());
    }

    #[test]
    fn gaze_scales_default_to_one_and_keep_their_limits() {
        let (settings, _) = merged("{}", &[]).unwrap();
        let scales = |s: &Settings| [s.gaze_scale_left, s.gaze_scale_right, s.gaze_scale_up, s.gaze_scale_down];
        assert_eq!(scales(&settings), [1.0; 4]);
        for name in ["gaze_scale_left", "gaze_scale_right", "gaze_scale_up", "gaze_scale_down"] {
            for bad in ["0.04", "2.05", "-1", "0", "\"big\""] {
                assert!(merged(&format!(r#"{{"{name}": {bad}}}"#), &[]).is_err(), "{name} {bad}");
            }
            for good in ["0.05", "2", "0.25", "1.5", "1", "0.8"] {
                assert!(merged(&format!(r#"{{"{name}": {good}}}"#), &[]).is_ok(), "{name} {good}");
            }
        }
        let file = r#"{"gaze_scale_left": 1.2, "gaze_scale_right": 0.9, "gaze_scale_up": 0.5, "gaze_scale_down": 1.5}"#;
        assert_eq!(scales(&merged(file, &[]).unwrap().0), [1.2, 0.9, 0.5, 1.5]);
        // The command line wins over the file and locks the key
        let (settings, locked) = merged(file, &["--gaze-scale-up", "0.75", "--gaze-scale-left", "1"]).unwrap();
        assert_eq!(scales(&settings), [1.0, 0.9, 0.75, 1.5]);
        assert_eq!(locked, ["gaze_scale_left", "gaze_scale_up"]);
        assert!(merged("{}", &["--gaze-scale-down", "2.1"]).is_err());
        assert!(merged("{}", &["--gaze-scale-down", "0.01"]).is_err());
        let (settings, _) = merged("{}", &["--gaze-scale-down", "2", "--gaze-scale-left", "0.05"]).unwrap();
        assert_eq!(scales(&settings), [0.05, 1.0, 1.0, 2.0]);
    }

    #[test]
    fn livelink_is_an_output() {
        let (settings, _) = merged(r#"{"output": "livelink"}"#, &[]).unwrap();
        assert_eq!(settings.output, OutputKind::LiveLink);
        assert_eq!(settings.port(), 11111);
        let (settings, locked) = merged(r#"{"output": "etvr"}"#, &["--output", "livelink"]).unwrap();
        assert_eq!(settings.output, OutputKind::LiveLink);
        assert_eq!(locked, ["output"]);
        // The status file and the panel spell it the same way
        assert_eq!(serde_json::to_string(&OutputKind::LiveLink).unwrap(), r#""livelink""#);
        assert!(merged(r#"{"output": "live-link"}"#, &[]).is_err());
    }

    #[test]
    fn frameeyeosc_module_is_an_output() {
        let (settings, _) = merged(r#"{"output": "frameeyeosc"}"#, &[]).unwrap();
        assert_eq!(settings.output, OutputKind::FrameEyeOsc);
        assert_eq!(settings.port(), 11112);
        let (settings, locked) = merged(r#"{"output": "livelink"}"#, &["--output", "frameeyeosc"]).unwrap();
        assert_eq!(settings.output, OutputKind::FrameEyeOsc);
        assert_eq!(locked, ["output"]);
        // The status file and the panel spell it the same way
        assert_eq!(serde_json::to_string(&OutputKind::FrameEyeOsc).unwrap(), r#""frameeyeosc""#);
        assert!(merged(r#"{"output": "frame-eye-osc"}"#, &[]).is_err());
    }

    #[test]
    fn the_removed_etvr_output_is_read_as_vrchat() {
        // config.json: VRChat, with the ETVR port taken as unset, and one line to log
        for file in [r#"{"output": "etvr"}"#, r#"{"output": "etvr", "port": 8889}"#] {
            let (settings, asked) = parse(file).unwrap();
            assert_eq!((settings.output, settings.port, settings.port()), (OutputKind::Vrchat, None, 9000), "{file}");
            assert_eq!(asked.removed, [ETVR_REMOVED]);
        }
        // A port set by hand for something else stays, as does 8889 for any other output
        let (settings, _) = parse(r#"{"output": "etvr", "port": 9100, "host": "10.0.0.2"}"#).unwrap();
        let kept = (settings.output, settings.port, settings.host.as_str());
        assert_eq!(kept, (OutputKind::Vrchat, Some(9100), "10.0.0.2"));
        let (settings, asked) = parse(r#"{"output": "livelink", "port": 8889}"#).unwrap();
        assert_eq!((settings.port, asked.removed.len()), (Some(8889), 0));
        assert!(parse(r#"{"output": "vrchat"}"#).unwrap().1.removed.is_empty());
        // It goes out as "vrchat" (the status file, which the panel reads)
        let (settings, _) = merged(r#"{"output": "etvr"}"#, &[]).unwrap();
        assert_eq!(serde_json::to_value(settings).unwrap()["output"], "vrchat");
        // --output etvr: VRChat too, locked, with the same line; a port given with it stays
        let (settings, locked) = merged("{}", &["--output", "etvr", "--port", "8889"]).unwrap();
        assert_eq!((settings.output, settings.port, locked), (OutputKind::Vrchat, Some(8889), vec!["output", "port"]));
        assert_eq!(removed(&["--output", "etvr"]), [ETVR_REMOVED]);
        assert_eq!(removed(&["--output=etvr"]), [ETVR_REMOVED]);
        assert!(removed(&["--output", "vrchat"]).is_empty() && removed(&[]).is_empty());
        // Not in --help
        let help = Args::command().render_long_help().to_string();
        assert!(!help.contains("etvr") && !help.contains("ETVR"), "{help}");
    }

    #[test]
    fn removed_settings_are_logged_once_per_run() {
        let (args, given) = cli(&[]);
        let mut config = Config::new(None, args, given);
        config.log_removed(&[ETVR_REMOVED]);
        config.log_removed(&[ETVR_REMOVED, V1_REMOVED, ETVR_REMOVED]);
        config.log_removed(&[V1_REMOVED]);
        assert_eq!(config.logged, [ETVR_REMOVED, V1_REMOVED]);
    }

    #[test]
    fn the_files_etvr_is_not_logged_when_the_command_line_gives_the_output() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-config-etvr-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(&path, r#"{"output": "etvr", "port": 8889, "eye_behavior": 1}"#).unwrap();
        // --output livelink: LiveLink goes out, on its own port (8889 was the ETVR module's), and only V1 is logged
        let (args, given) = cli(&["--output", "livelink"]);
        let config = Config::new(Some(path.clone()), args, given);
        let (settings, asked) = config.read().unwrap();
        assert_eq!((settings.output, settings.port), (OutputKind::LiveLink, None));
        assert_eq!(asked.unwrap().removed, [V1_REMOVED]);
        // Without it, the file's "etvr" is what is read, and logged
        let (args, given) = cli(&[]);
        let (settings, asked) = Config::new(Some(path), args, given).read().unwrap();
        assert_eq!(settings.output, OutputKind::Vrchat);
        assert_eq!(asked.unwrap().removed, [ETVR_REMOVED, V1_REMOVED]);
        fs::remove_dir_all(dir).unwrap();
    }

    /// removed_options for this command line.
    fn removed(argv: &[&str]) -> Vec<&'static str> {
        let matches = Args::command().try_get_matches_from(std::iter::once("frameeyeosc").chain(argv.iter().copied()));
        let matches = matches.unwrap();
        removed_options(&Args::from_arg_matches(&matches).unwrap(), &matches)
    }

    #[test]
    fn command_line_options_win_and_are_locked() {
        let file = r#"{"output": "livelink", "host": "10.0.0.2", "port": 9100, "raw": false,
            "lid_open": 0.85, "lid_calibration": true, "gaze_beta": 2.0}"#;
        let (settings, locked) = merged(
            file,
            &["--target", "192.168.0.60:9000", "--raw", "--no-lid-calibration", "--gaze-beta", "1.5"],
        )
        .unwrap();
        assert_eq!((settings.host.as_str(), settings.port), ("192.168.0.60", Some(9000)));
        assert!(settings.raw && !settings.lid_calibration);
        assert_eq!(settings.gaze_beta, 1.5);
        // Not given on the command line, so the file's values stay.
        assert_eq!(settings.output, OutputKind::LiveLink);
        assert_eq!(settings.lid_open, 0.85);
        assert_eq!(locked, ["host", "port", "raw", "gaze_beta", "lid_calibration"]);

        let (settings, locked) =
            merged(file, &["--target", "auto", "--port", "9001", "--output", "vrchat"]).unwrap();
        assert_eq!((settings.host.as_str(), settings.port), ("auto", Some(9001)));
        assert_eq!(settings.output, OutputKind::Vrchat);
        assert_eq!(locked, ["output", "host", "port"]);

        let (settings, locked) = merged(file, &["--port", "9002"]).unwrap();
        assert_eq!((settings.host.as_str(), settings.port), ("10.0.0.2", Some(9002)));
        assert_eq!(locked, ["port"]);

        let file = r#"{"despike": true, "blink_hold_ms": 120, "gaze_quality_limit": 0.05}"#;
        let (settings, locked) = merged(file, &["--no-despike", "--blink-sync-below", "0"]).unwrap();
        assert!(!settings.despike);
        assert_eq!((settings.blink_hold_ms, settings.gaze_quality_limit), (120.0, 0.05));
        assert_eq!(settings.blink_sync_below, 0.0);
        assert_eq!(locked, ["despike", "blink_sync_below"]);

        // lid_open_snap: 0.53 by default, 0 to 0.75 (0.75 = off) allowed, and the command line wins over the file
        assert_eq!(merged("{}", &[]).unwrap().0.lid_open_snap, 0.53);
        for snap in ["0", "0.5", "0.7", "0.75"] {
            let file = format!(r#"{{"lid_open_snap": {snap}}}"#);
            assert_eq!(merged(&file, &[]).unwrap().0.lid_open_snap, snap.parse::<f32>().unwrap());
        }
        for snap in ["-0.01", "1.05", "\"on\""] {
            assert!(merged(&format!(r#"{{"lid_open_snap": {snap}}}"#), &[]).is_err(), "{snap}");
        }
        // A share of the open reading from before (above 0.75): where it started, as an eyelid
        for (share, lid) in [("0.8", 0.53), ("0.85", 0.59), ("0.9", 0.64), ("1.0", 0.75), ("1", 0.75)] {
            assert_eq!(merged(&format!(r#"{{"lid_open_snap": {share}}}"#), &[]).unwrap().0.lid_open_snap, lid, "{share}");
        }
        let (settings, locked) = merged(r#"{"lid_open_snap": 0.9}"#, &["--lid-open-snap", "0.6"]).unwrap();
        assert_eq!((settings.lid_open_snap, locked), (0.6, vec!["lid_open_snap"]));
        assert!(merged("{}", &["--lid-open-snap", "0.8"]).is_err());
        // camera_lid_open_snap: 0.63 by default, the same range, no conversion from a share
        assert_eq!(merged("{}", &[]).unwrap().0.camera_lid_open_snap, 0.63);
        assert_eq!(merged(r#"{"camera_lid_open_snap": 0.75}"#, &[]).unwrap().0.camera_lid_open_snap, 0.75);
        assert!(merged(r#"{"camera_lid_open_snap": 0.9}"#, &[]).is_err());
        let (settings, locked) = merged("{}", &["--camera-lid-open-snap", "0.7"]).unwrap();
        assert_eq!((settings.camera_lid_open_snap, locked), (0.7, vec!["camera_lid_open_snap"]));

        // camera_lid_floor: off (0) by default, 0 and 0.75 allowed, and the command line wins over the file
        assert_eq!(merged("{}", &[]).unwrap().0.camera_lid_floor, 0.0);
        for floor in ["0", "0.75"] {
            let file = format!(r#"{{"camera_lid_floor": {floor}}}"#);
            assert_eq!(merged(&file, &[]).unwrap().0.camera_lid_floor, floor.parse::<f32>().unwrap());
        }
        let (settings, locked) = merged(r#"{"camera_lid_floor": 0.4}"#, &["--camera-lid-floor", "0.1"]).unwrap();
        assert_eq!((settings.camera_lid_floor, locked), (0.1, vec!["camera_lid_floor"]));
        assert!(merged("{}", &["--camera-lid-floor", "0.9"]).is_err());

        // Negative numbers work as option values.
        let (settings, locked) = merged("{}", &["--gaze-offset-y", "-0.1", "--gaze-gain-down", "1.2"]).unwrap();
        assert_eq!((settings.gaze_offset_y, settings.gaze_gain_down), (-0.1, 1.2));
        assert_eq!(locked, ["gaze_offset_y", "gaze_gain_down"]);
        let (settings, locked) = merged(r#"{"gaze_roll_deg": 3.5}"#, &["--gaze-roll-deg", "-6.5"]).unwrap();
        assert_eq!(settings.gaze_roll_deg, -6.5);
        assert_eq!(locked, ["gaze_roll_deg"]);
        assert_eq!(merged(r#"{"gaze_roll_deg": 3.5}"#, &[]).unwrap().0.gaze_roll_deg, 3.5);
    }

    #[test]
    fn gaze_capture_requests_are_read_loosely() {
        let (_, asked) = parse(r#"{"gaze_capture": {"id": 4, "target": "up"}}"#).unwrap();
        let expected = GazeCapture {
            id: 4,
            target: "up".into(),
            seconds: CAPTURE_SECONDS,
            skip: CAPTURE_SKIP,
        };
        assert_eq!((asked.capture_id, asked.capture), (4, Some(expected)));
        // The length and the skipped start, kept within limits.
        let length = |text: &str| {
            let capture = parse(text).unwrap().1.capture.unwrap();
            (capture.seconds, capture.skip)
        };
        assert_eq!(length(r#"{"gaze_capture": {"id": 1, "target": "up", "seconds": 3, "skip": 0.3}}"#), (3.0, 0.3));
        assert_eq!(length(r#"{"gaze_capture": {"id": 1, "target": "up", "seconds": 60, "skip": -1}}"#), (5.0, 0.0));
        assert_eq!(length(r#"{"gaze_capture": {"id": 1, "target": "up", "seconds": 0.1, "skip": 9}}"#), (0.5, 0.3));
        assert_eq!(length(r#"{"gaze_capture": {"id": 1, "target": "up", "seconds": "x"}}"#), (2.0, 0.5));
        // Anything odd is no request, and never breaks the settings.
        for odd in [r#"{"gaze_capture": 3}"#, r#"{"gaze_capture": {"id": "x", "target": "up"}}"#] {
            let (settings, asked) = parse(odd).unwrap();
            assert_eq!((asked.capture_id, asked.capture), (0, None));
            assert_eq!(settings, Settings::default());
        }
        let (_, asked) = parse(r#"{"gaze_capture": {"id": 1, "target": "a-very-long-target-name"}}"#).unwrap();
        assert_eq!(asked.capture.unwrap().target.chars().count(), MAX_TARGET_CHARS);
    }

    #[test]
    fn native_eyes_are_off_until_asked_for() {
        assert!(!merged("{}", &[]).unwrap().0.native_eyes);
        assert!(merged(r#"{"native_eyes": true}"#, &[]).unwrap().0.native_eyes);
        let (settings, locked) = merged(r#"{"native_eyes": false}"#, &["--native-eyes"]).unwrap();
        assert!(settings.native_eyes);
        assert_eq!(locked, ["native_eyes"]);
    }

    #[test]
    fn eyeball_input_is_the_filter_until_asked_for() {
        assert_eq!(merged("{}", &[]).unwrap().0.eyeball_input, EyeballInput::Filter);
        assert_eq!(merged(r#"{"eyeball_input": "pupil"}"#, &[]).unwrap().0.eyeball_input, EyeballInput::Pupil);
        assert!(merged(r#"{"eyeball_input": "glint"}"#, &[]).is_err());
        assert_eq!([EyeballInput::Filter.name(), EyeballInput::Pupil.name()], ["filter", "pupil"]);
    }

    #[test]
    fn camera_cheek_is_off_until_asked_for() {
        assert!(!merged("{}", &[]).unwrap().0.camera_cheek);
        assert!(merged(r#"{"camera_cheek": true}"#, &[]).unwrap().0.camera_cheek);
        let (settings, locked) = merged(r#"{"camera_cheek": false}"#, &["--camera-cheek"]).unwrap();
        assert!(settings.camera_cheek);
        assert_eq!(locked, ["camera_cheek"]);
    }

    #[test]
    fn vrc_face_tracking_is_off_until_asked_for() {
        assert!(!merged("{}", &[]).unwrap().0.vrc_face_tracking);
        assert!(merged(r#"{"vrc_face_tracking": true}"#, &[]).unwrap().0.vrc_face_tracking);
        let (settings, locked) = merged(r#"{"vrc_face_tracking": false}"#, &["--vrc-face-tracking"]).unwrap();
        assert!(settings.vrc_face_tracking);
        assert_eq!(locked, ["vrc_face_tracking"]);
    }

    #[test]
    fn camera_lids_are_on_until_turned_off() {
        assert!(merged("{}", &[]).unwrap().0.camera_lids);
        assert!(!merged(r#"{"camera_lids": false}"#, &[]).unwrap().0.camera_lids);
        assert!(merged(r#"{"camera_lids": 1}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"camera_lids": true}"#, &["--no-camera-lids"]).unwrap();
        assert!(!settings.camera_lids);
        assert_eq!(locked, ["camera_lids"]);
    }

    #[test]
    fn the_removed_eye_behavior_is_taken_and_ignored() {
        // 1 (the eyes as up to 0.7.5) is logged once, 2 and anything else is not; the settings are the defaults
        let (settings, asked) = parse(r#"{"eye_behavior": 1}"#).unwrap();
        assert_eq!((settings, asked.removed), (Settings::default(), vec![V1_REMOVED]));
        for other in ["2", "0", "3", "\"v1\"", "1.5", "null"] {
            let (settings, asked) = parse(&format!(r#"{{"eye_behavior": {other}}}"#)).unwrap();
            assert_eq!((settings, asked.removed.len()), (Settings::default(), 0), "{other}");
        }
        // With what goes with it: each eye's own gaze and the camera's rules stay as they are
        let file = r#"{"eye_behavior": 1, "independent_eyes": true, "own_eye_gaze": 0.4, "camera_close_gate": false}"#;
        let (settings, _) = merged(file, &[]).unwrap();
        assert!(settings.independent_eyes && !settings.camera_close_gate && settings.own_eye_gaze == 0.4);
        // Nor written back: the status file has no eye_behavior
        assert!(serde_json::to_value(Settings::default()).unwrap().get("eye_behavior").is_none());
        // --eye-behavior 1 or 2: taken, nothing locked; 1 logged; anything else still an error; not in --help
        for value in ["1", "2"] {
            let (settings, locked) = merged("{}", &["--eye-behavior", value]).unwrap();
            assert_eq!((settings, locked.len()), (Settings::default(), 0), "{value}");
        }
        assert_eq!(removed(&["--eye-behavior", "1"]), [V1_REMOVED]);
        assert_eq!(removed(&["--eye-behavior", "1", "--output", "etvr"]), [ETVR_REMOVED, V1_REMOVED]);
        assert!(removed(&["--eye-behavior", "2"]).is_empty());
        assert!(Args::command().try_get_matches_from(["frameeyeosc", "--eye-behavior", "3"]).is_err());
        assert!(!Args::command().render_long_help().to_string().contains("eye-behavior"));
    }

    #[test]
    fn pupil_bits_are_0_to_4() {
        assert_eq!(merged("{}", &[]).unwrap().0.pupil_bits, 0);
        for bits in 0..=4 {
            assert_eq!(merged(&format!(r#"{{"pupil_bits": {bits}}}"#), &[]).unwrap().0.pupil_bits, bits);
        }
        for bad in ["5", "-1", "2.5", "\"3\"", "true"] {
            assert!(merged(&format!(r#"{{"pupil_bits": {bad}}}"#), &[]).is_err(), "{bad}");
        }
        let (settings, locked) = merged(r#"{"pupil_bits": 1}"#, &["--pupil-bits", "3"]).unwrap();
        assert_eq!((settings.pupil_bits, locked), (3, vec!["pupil_bits"]));
        assert!(Args::command().try_get_matches_from(["frameeyeosc", "--pupil-bits", "5"]).is_err());
    }

    #[test]
    fn pupils_go_to_vrchat_until_turned_off() {
        assert!(merged("{}", &[]).unwrap().0.pupils_to_vrchat);
        assert!(!merged(r#"{"pupils_to_vrchat": false}"#, &[]).unwrap().0.pupils_to_vrchat);
        assert!(merged(r#"{"pupils_to_vrchat": "no"}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"pupils_to_vrchat": true}"#, &["--no-pupils-to-vrchat"]).unwrap();
        assert!(!settings.pupils_to_vrchat);
        assert_eq!(locked, ["pupils_to_vrchat"]);
    }

    #[test]
    fn the_camera_close_gate_is_on_until_turned_off() {
        assert!(merged("{}", &[]).unwrap().0.camera_close_gate);
        assert!(!merged(r#"{"camera_close_gate": false}"#, &[]).unwrap().0.camera_close_gate);
        assert!(merged(r#"{"camera_close_gate": 0}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"camera_close_gate": true}"#, &["--no-camera-close-gate"]).unwrap();
        assert!(!settings.camera_close_gate);
        assert_eq!(locked, ["camera_close_gate"]);
    }

    #[test]
    fn the_camera_closed_doubt_is_on_until_turned_off() {
        assert!(merged("{}", &[]).unwrap().0.camera_closed_doubt);
        assert!(!merged(r#"{"camera_closed_doubt": false}"#, &[]).unwrap().0.camera_closed_doubt);
        let (settings, locked) = merged(r#"{"camera_closed_doubt": true}"#, &["--no-camera-closed-doubt"]).unwrap();
        assert!(!settings.camera_closed_doubt);
        assert_eq!(locked, ["camera_closed_doubt"]);
    }

    #[test]
    fn prefix_can_be_empty() {
        for prefix in ["", "/"] {
            let (settings, locked) = merged("{}", &["--prefix", prefix]).unwrap();
            assert_eq!(settings.prefix, "");
            assert_eq!(locked, ["prefix"]);
        }
        assert_eq!(merged(r#"{"prefix": "/"}"#, &[]).unwrap().0.prefix, "");
        assert_eq!(merged(r#"{"prefix": "/FT/"}"#, &[]).unwrap().0.prefix, "/FT");
    }

    #[test]
    fn targets_split_into_host_and_port() {
        assert_eq!(split_target("192.168.0.60:9000"), Some(("192.168.0.60".into(), 9000)));
        assert_eq!(split_target("[::1]:8889"), Some(("::1".into(), 8889)));
        assert_eq!(split_target("pc.local:9000"), Some(("pc.local".into(), 9000)));
        assert_eq!(split_target("192.168.0.60"), None);
        assert_eq!(split_target(":9000"), None);
    }

    fn write_atomically(path: &Path, text: &str) {
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, text).unwrap();
        fs::rename(temporary, path).unwrap();
    }

    #[test]
    fn broken_file_keeps_the_previous_settings_until_fixed() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-config-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let (args, given) = cli(&["--lid-sync", "0.2"]);
        let mut config = Config::new(Some(path.clone()), args, given);

        // No file yet: defaults plus options, and no error.
        let settings = config.load().unwrap();
        assert_eq!(settings.lid_sync, 0.2);
        assert!(config.error.is_none() && config.check().is_none());

        write_atomically(&path, r#"{"lid_open": 0.85, "lid_sync": 0.9, "calibration_reset": 0}"#);
        let reload = config.check().unwrap();
        assert_eq!((reload.settings.lid_open, reload.settings.lid_sync), (0.85, 0.2));
        assert!(!reload.reset_calibration);

        write_atomically(&path, r#"{"lid_open": 0.9"#);
        assert!(config.check().is_none());
        assert!(config.error.is_some());
        write_atomically(&path, r#"{"lid_open": 0.1}"#);
        assert!(config.check().is_none());
        assert_eq!(config.error.as_deref(), Some("lid_closed must be below lid_open"));

        write_atomically(&path, r#"{"lid_open": 0.9, "calibration_reset": 1}"#);
        let reload = config.check().unwrap();
        assert_eq!(reload.settings.lid_open, 0.9);
        assert!(reload.reset_calibration && config.error.is_none());
        // Unchanged file: nothing to do.
        assert!(config.check().is_none());

        // Removing the file brings back the defaults without resetting the calibration, and the
        // panel's next write starts counting from 0 again.
        fs::remove_file(&path).unwrap();
        let reload = config.check().unwrap();
        assert_eq!(reload.settings.lid_open, 0.80);
        assert!(!reload.reset_calibration);
        write_atomically(&path, r#"{"calibration_reset": 0}"#);
        assert!(!config.check().unwrap().reset_calibration);
        write_atomically(&path, r#"{"calibration_reset": 1}"#);
        assert!(config.check().unwrap().reset_calibration);

        // A gaze capture is asked for once per new id.
        write_atomically(&path, r#"{"calibration_reset": 1, "gaze_capture": {"id": 1, "target": "up"}}"#);
        let reload = config.check().unwrap();
        assert_eq!(reload.gaze_capture.map(|capture| capture.target), Some("up".into()));
        assert!(!reload.reset_calibration);
        write_atomically(&path, r#"{"lid_open": 0.85, "calibration_reset": 1, "gaze_capture": {"id": 1, "target": "up"}}"#);
        assert!(config.check().unwrap().gaze_capture.is_none());
        write_atomically(&path, r#"{"calibration_reset": 1, "gaze_capture": {"id": 2, "target": "down"}}"#);
        assert_eq!(config.check().unwrap().gaze_capture.map(|capture| capture.id), Some(2));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn broken_file_at_startup_falls_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-config-start-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(&path, "not json").unwrap();
        let (args, given) = cli(&[]);
        let mut config = Config::new(Some(path), args, given);
        assert_eq!(config.load().unwrap(), Settings::default());
        assert!(config.error.is_some());
        // Invalid options on the command line are still fatal.
        let (args, given) = cli(&["--lid-closed", "0.9"]);
        assert!(Config::new(None, args, given).load().is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    /// The extra outputs a file gives, and its config_error.
    fn extras_of(file: &str) -> (Vec<ExtraOutput>, Option<String>) {
        let (settings, _) = merged(file, &[]).unwrap();
        let problems = settings.extras_problems();
        (settings.extra_outputs, problems)
    }

    #[test]
    fn lan_only_is_on_until_turned_off() {
        assert!(merged("{}", &[]).unwrap().0.lan_only);
        assert!(!merged(r#"{"lan_only": false}"#, &[]).unwrap().0.lan_only);
        // A top-level key keeps the usual rule: a bad value rejects the file
        assert!(merged(r#"{"lan_only": "no"}"#, &[]).is_err());
        let (settings, locked) = merged(r#"{"lan_only": true}"#, &["--no-lan-only"]).unwrap();
        assert!(!settings.lan_only);
        assert_eq!(locked, ["lan_only"]);
    }

    #[test]
    fn extra_outputs_are_read_entry_by_entry() {
        let (extras, problems) = extras_of(
            r#"{"extra_outputs": [
                {"name": "Bridge", "enabled": true, "format": "feo1", "host": "192.168.0.10", "port": 11113},
                {"format": "osc", "host": "main", "port": 9015},
                {"name": "", "enabled": false, "format": "osc", "host": "auto", "port": 9015}
            ]}"#,
        );
        assert_eq!(problems, None);
        assert_eq!(
            extras[0],
            ExtraOutput {
                name: "Bridge".into(),
                enabled: true,
                format: Some(ExtraFormat::Feo1),
                host: "192.168.0.10".into(),
                port: 11113,
                bundle: false,
                max_rate: None,
                error: None,
            }
        );
        // Without a name: "App N"; enabled unless turned off
        assert_eq!((extras[1].name.as_str(), extras[1].enabled), ("App 2", true));
        assert_eq!(extras[1].usable(), Some(ExtraFormat::Osc));
        assert_eq!((extras[2].name.as_str(), extras[2].usable()), ("App 3", None));
        // None at all, or null: none, and nothing wrong
        assert_eq!(extras_of("{}"), (Vec::new(), None));
        assert_eq!(extras_of(r#"{"extra_outputs": null}"#), (Vec::new(), None));
        assert_eq!(extras_of(r#"{"extra_outputs": []}"#), (Vec::new(), None));
    }

    #[test]
    fn a_bad_extra_entry_disables_only_itself() {
        let good = r#"{"format": "osc", "host": "10.0.0.2", "port": 9015}"#;
        for (entry, why) in [
            (r#"{"format": "feo1", "host": "10.0.0.2", "port": 11113, "pupils": true}"#, "unknown key \"pupils\""),
            (r#"{"format": "feo2", "host": "10.0.0.2", "port": 11113}"#, "unknown format \"feo2\""),
            // (0.10's betas' tracking_eye, never released: no alias)
            (r#"{"format": "tracking_eye", "host": "10.0.0.2", "port": 9015}"#, "unknown format \"tracking_eye\""),
            (r#"{"format": "osc", "host": "10.0.0.2", "port": 9015, "lids": true}"#, "unknown key \"lids\""),
            (r#"{"host": "10.0.0.2", "port": 11113}"#, "format must be"),
            (r#"{"format": 1, "host": "10.0.0.2", "port": 11113}"#, "format must be"),
            (r#"{"format": "feo1", "host": "10.0.0.2", "port": 0}"#, "port must be"),
            (r#"{"format": "feo1", "host": "10.0.0.2", "port": 70000}"#, "port must be"),
            (r#"{"format": "feo1", "host": "10.0.0.2"}"#, "port must be"),
            (r#"{"format": "feo1", "host": "10.0.0.2:11113", "port": 11113}"#, "host must be"),
            (r#"{"format": "feo1", "host": "", "port": 11113}"#, "host must be"),
            (r#"{"format": "feo1", "port": 11113}"#, "host must be"),
            (r#"{"format": "feo1", "host": "10.0.0.2", "port": 11113, "enabled": "yes"}"#, "enabled must be"),
            (r#"{"name": "あいう", "format": "feo1", "host": "10.0.0.2", "port": 11113}"#, "name must be"),
            (r#"{"name": "seventeen chars..", "format": "feo1", "host": "10.0.0.2", "port": 11113}"#, "name must be"),
            (r#"{"name": 5, "format": "feo1", "host": "10.0.0.2", "port": 11113}"#, "name must be"),
            (r#"["feo1", "10.0.0.2", 11113]"#, "not an object"),
            (r#"{"format": "osc", "host": "10.0.0.2", "port": 9015, "bundle": 1}"#, "bundle must be"),
            (r#"{"format": "osc", "host": "10.0.0.2", "port": 9015, "max_rate": 0}"#, "max_rate must be"),
            (r#"{"format": "osc", "host": "10.0.0.2", "port": 9015, "max_rate": 1001}"#, "max_rate must be"),
            (r#"{"format": "osc", "host": "10.0.0.2", "port": 9015, "max_rate": "45"}"#, "max_rate must be"),
            (r#"{"format": "feo1", "host": "10.0.0.2", "port": 11113, "bundle": true}"#, "bundle and max_rate"),
            (r#"{"format": "feo1", "host": "10.0.0.2", "port": 11113, "max_rate": 45}"#, "bundle and max_rate"),
        ] {
            let (extras, problems) = extras_of(&format!(r#"{{"lid_sync": 0.3, "extra_outputs": [{entry}, {good}]}}"#));
            let error = extras[0].error.as_deref().unwrap_or_default();
            assert!(error.starts_with(why), "{entry}: {error}");
            assert_eq!(extras[0].usable(), None, "{entry}");
            // config_error names the entry; the next entry and the rest of the file are used
            assert_eq!(problems, Some(format!("extra_outputs entry 1: {error}")));
            assert_eq!(extras[1].usable(), Some(ExtraFormat::Osc), "{entry}");
            let alone = format!(r#"{{"lid_sync": 0.3, "extra_outputs": [{entry}]}}"#);
            assert_eq!(merged(&alone, &[]).unwrap().0.lid_sync, 0.3);
        }
        // An entry from a later version keeps its name when it has a good one
        let (extras, _) =
            extras_of(r#"{"extra_outputs": [{"name": "Bridge", "format": "feo2", "host": "x", "port": 1}]}"#);
        assert_eq!(extras[0].name, "Bridge");
        // A 16-character name is fine
        let sixteen = r#"{"name": "sixteen chars...", "format": "feo1", "host": "x", "port": 1}"#;
        let (extras, _) = extras_of(&format!(r#"{{"extra_outputs": [{sixteen}]}}"#));
        assert_eq!(extras[0].error, None);
    }

    #[test]
    fn an_osc_extra_can_bundle_and_cap_its_rate() {
        let (extras, problems) = extras_of(
            r#"{"extra_outputs": [
                {"format": "osc", "host": "127.0.0.1", "port": 9000, "bundle": true, "max_rate": 45},
                {"format": "osc", "host": "127.0.0.1", "port": 9001, "bundle": false, "max_rate": null},
                {"format": "osc", "host": "127.0.0.1", "port": 9002, "max_rate": 22.5}
            ]}"#,
        );
        assert_eq!(problems, None);
        assert_eq!((extras[0].bundle, extras[0].max_rate), (true, Some(45.0)));
        assert_eq!((extras[1].bundle, extras[1].max_rate), (false, None));
        assert_eq!((extras[2].bundle, extras[2].max_rate), (false, Some(22.5)));
        assert!(extras.iter().all(|extra| extra.usable() == Some(ExtraFormat::Osc)));
        // feo1 with them off is fine
        let feo1 = r#"{"format": "feo1", "host": "127.0.0.1", "port": 11113, "bundle": false, "max_rate": null}"#;
        let (extras, problems) = extras_of(&format!(r#"{{"extra_outputs": [{feo1}]}}"#));
        assert_eq!((problems, extras[0].usable()), (None, Some(ExtraFormat::Feo1)));
    }

    #[test]
    fn at_most_three_extras_and_a_list_or_none() {
        let entry = r#"{"format": "feo1", "host": "10.0.0.2", "port": 11113}"#;
        let five = [entry; 5].join(", ");
        let (extras, problems) = extras_of(&format!(r#"{{"extra_outputs": [{five}]}}"#));
        assert_eq!(extras.len(), 5);
        assert!(extras[..3].iter().all(|extra| extra.usable().is_some()));
        assert!(extras[3..].iter().all(|extra| extra.usable().is_none()));
        assert_eq!(
            problems.as_deref(),
            Some(
                "extra_outputs entry 4: only 3 extra outputs are used; \
                 extra_outputs entry 5: only 3 extra outputs are used"
            )
        );
        for file in [r#"{"extra_outputs": {}}"#, r#"{"extra_outputs": "feo1@x:1"}"#, r#"{"extra_outputs": 3}"#] {
            let (settings, _) = merged(file, &[]).unwrap();
            assert!(settings.extra_outputs.is_empty(), "{file}");
            let problems = settings.extras_problems();
            assert_eq!(problems.as_deref(), Some("extra_outputs must be a list; no extra outputs used"));
        }
    }

    #[test]
    fn extras_on_the_command_line_replace_the_files_and_are_locked() {
        let file = r#"{"extra_outputs": [{"format": "feo1", "host": "10.0.0.2", "port": 11113, "pupils": true}]}"#;
        let (settings, locked) =
            merged(file, &["--extra", "feo1@192.168.0.10:11113", "--extra", "osc@main:9015"]).unwrap();
        assert_eq!(locked, ["extra_outputs"]);
        assert_eq!(settings.extras_problems(), None);
        let extras = &settings.extra_outputs;
        assert_eq!(extras.len(), 2);
        assert_eq!(
            (extras[0].name.as_str(), extras[0].usable(), extras[0].host.as_str(), extras[0].port),
            ("App 1", Some(ExtraFormat::Feo1), "192.168.0.10", 11113)
        );
        assert_eq!(
            (extras[1].name.as_str(), extras[1].usable(), extras[1].host.as_str(), extras[1].port),
            ("App 2", Some(ExtraFormat::Osc), "main", 9015)
        );
        // A bracketed IPv6 address, and the Steam Link PC
        let argv = ["--extra", "feo1@[fd00::2]:11113", "--extra", "osc@auto:9015"];
        let (settings, _) = merged("{}", &argv).unwrap();
        assert_eq!(settings.extra_outputs[0].host, "fd00::2");
        assert_eq!(settings.extra_outputs[1].host, "auto");
        // --no-extras: none, whatever the file says, and locked
        let (settings, locked) = merged(file, &["--no-extras"]).unwrap();
        assert_eq!((settings.extra_outputs.len(), locked), (0, vec!["extra_outputs"]));
        assert_eq!(settings.extras_problems(), None);
        assert!(cli_error(&["--no-extras", "--extra", "feo1@x:1"]));
    }

    fn cli_error(argv: &[&str]) -> bool {
        Args::command().try_get_matches_from(std::iter::once("frameeyeosc").chain(argv.iter().copied())).is_err()
    }

    #[test]
    fn bad_extra_options_are_refused() {
        assert_eq!(check_extra_args(&["feo1@10.0.0.2:11113".into(), "osc@main:9015".into()]), Ok(()));
        for bad in [
            "feo1",
            "feo1@10.0.0.2",
            "feo1@10.0.0.2:0",
            "feo1@:11113",
            "feo2@10.0.0.2:11113",
            "feo1@10.0.0.2:11113+lids",
            "osc@10.0.0.2:9015+lids",
            "tracking_eye@10.0.0.2:9015",
            "osc@bad host:9015",
        ] {
            let error = check_extra_args(&[bad.into()]).unwrap_err();
            assert!(error.starts_with(&format!("--extra {bad}: ")), "{error}");
        }
        let four = vec!["feo1@10.0.0.2:11113".to_owned(); 4];
        assert_eq!(check_extra_args(&four), Err("--extra can be given at most 3 times".into()));
    }

    #[test]
    fn a_bad_extra_entry_is_reported_but_the_file_is_used() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-config-extras-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let entry = r#"{"format": "feo1", "host": "10.0.0.2", "port": 11113}"#;
        write_atomically(&path, &format!(r#"{{"lid_open": 0.85, "extra_outputs": [{{"format": "feo9"}}, {entry}]}}"#));
        let (args, given) = cli(&[]);
        let mut config = Config::new(Some(path.clone()), args, given);
        let settings = config.load().unwrap();
        assert_eq!(settings.lid_open, 0.85);
        assert_eq!(settings.extra_outputs[1].usable(), Some(ExtraFormat::Feo1));
        let error = config.error.clone().unwrap();
        assert!(error.starts_with("extra_outputs entry 1: unknown format \"feo9\""), "{error}");
        // Fixed: the error goes; broken again: back
        write_atomically(&path, &format!(r#"{{"lid_open": 0.9, "extra_outputs": [{entry}]}}"#));
        assert_eq!(config.check().unwrap().settings.lid_open, 0.9);
        assert_eq!(config.error, None);
        write_atomically(&path, r#"{"lid_open": 0.8, "extra_outputs": 1}"#);
        assert_eq!(config.check().unwrap().settings.lid_open, 0.8);
        assert_eq!(config.error.as_deref(), Some("extra_outputs must be a list; no extra outputs used"));
        fs::remove_dir_all(dir).unwrap();
    }
}

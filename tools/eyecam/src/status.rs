//! What `eyecam-rec --serve` publishes for the VR panel (status.json) and the control commands it accepts on
//! ctl.sock. The README documents both for the panel; keep them in sync.

pub const DEFAULT_DIR: &str = "/run/user/1000/eyecam";
pub const STATUS_FILE: &str = "status.json";
pub const CTL_FILE: &str = "ctl.sock";
pub const DEFAULT_PROTOCOL: &str = "widen";

/// Why the eye cameras are not locked while they are searched for (status.json `search`).
pub const SEARCH_NOT_WORN: &str = "not_worn";
pub const SEARCH_NO_VIDEO: &str = "no_video";
pub const SEARCH_ONE_EYE: &str = "one_eye";

/// The message that goes with a `search` reason ("" for none: the headset to put on, as before a search).
pub fn search_message(search: &str) -> &'static str {
    match search {
        SEARCH_NO_VIDEO => "目の映像がまだ流れていない（SteamVR の視線トラッキングはオン？）",
        SEARCH_ONE_EYE => "片目しか映っていない（ちゃんとかぶれてる？）",
        _ => "HMD をかぶってね（目の映像を待ってるよ）",
    }
}

/// The last look for the eye video (status.json `search_detail`), kept after a lock: what `ring::discover` saw, and
/// how much of the buffers had changed before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchDetail {
    pub look: crate::ring::Look,
    /// 64 KiB blocks of the camera buffers that changed since the look before (0: nothing is being written).
    pub changed_blocks: usize,
    /// When it looked (Unix seconds).
    pub unix: f64,
}

impl SearchDetail {
    fn to_json(&self) -> String {
        format!(
            "{{\"candidates\":{},\"refresh_hz\":{},\"slots\":{},\"both_eyes\":{},\"stopped_at\":{},\"changed_blocks\":{},\"unix\":{}}}",
            self.look.candidates,
            num(self.look.refresh_hz),
            self.look.slots,
            self.look.both_eyes,
            json_str(self.look.stopped_at),
            self.changed_blocks,
            num(self.unix),
        )
    }
}

/// The last `calib wear` (status.json `last_calib`), read back from its calib_result.json: when, how it ended, and per
/// eye (left, right) how the pupil search went in the normal steps. Numbers it doesn't have are NaN (null).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LastCalib {
    /// Local time, as calib_result.json has it ("2026-10-05 19:51:03").
    pub time: String,
    pub ok: bool,
    /// "L" / "R": it went through without that eye (it kept its earlier values); "LR": it failed; "".
    pub failed_eye: String,
    /// What eyecam-rec said (Japanese; message_en in the JSON).
    pub message: String,
    /// Normal-step frames with the pupil found, and normal-step frames.
    pub pupil_frames: [f64; 2],
    pub normal_frames: [f64; 2],
    /// The median pupil position in the normal frames (px in the 400x400 frame).
    pub pupil_x: [f64; 2],
    pub pupil_y: [f64; 2],
    /// The pupil search window's left and right edge (the medians over the calibration).
    pub window: [[f64; 2]; 2],
    /// The frame rate each camera delivered during it.
    pub fps: [f64; 2],
}

impl LastCalib {
    /// Read a calib_result.json's text: None if it isn't a wear calibration's. One from before the eyes were
    /// anatomical (no `"eyes": "anatomical"`: its L was the right eye) is read for the other eye, its message too.
    pub fn from_result(text: &str) -> Option<Self> {
        use crate::json::Json;
        use crate::live::{json_eye_key, json_eyes_anatomical, other_eye_name, swap_eye_words};
        let j = crate::json::parse(text).ok()?;
        if j.get("kind").and_then(Json::str) != Some("wear") {
            return None;
        }
        let anatomical = json_eyes_anatomical(&j);
        let ok = matches!(j.get("ok"), Some(Json::Bool(true)));
        // (files before failed_eye: only whether it failed is known)
        let failed_eye = j.get("failed_eye").and_then(Json::str).unwrap_or(if ok { "" } else { "LR" });
        let message = j.get("message").and_then(Json::str).unwrap_or("");
        let mut c = LastCalib {
            time: j.get("time").and_then(Json::str).unwrap_or("").to_string(),
            ok,
            failed_eye: if anatomical { failed_eye.to_string() } else { other_eye_name(failed_eye) },
            message: if anatomical { message.to_string() } else { swap_eye_words(message) },
            pupil_frames: [f64::NAN; 2],
            normal_frames: [f64::NAN; 2],
            pupil_x: [f64::NAN; 2],
            pupil_y: [f64::NAN; 2],
            window: [[f64::NAN; 2]; 2],
            fps: [f64::NAN; 2],
        };
        for e in 0..2 {
            let Some(v) = j.get("values").and_then(|v| v.get(json_eye_key(e, anatomical))) else { continue };
            let n = |x: Option<&Json>| x.and_then(Json::num).unwrap_or(f64::NAN);
            let diag = v.get("diag");
            c.pupil_frames[e] = n(v.get("normal_frames_with_pupil"));
            c.normal_frames[e] = n(diag.and_then(|d| d.get("steps")).and_then(|s| s.get("normal")).and_then(|s| s.get("frames")));
            c.pupil_x[e] = n(diag.and_then(|d| d.get("normal_pupil_x")));
            c.pupil_y[e] = n(diag.and_then(|d| d.get("normal_pupil_y")));
            c.window[e] = [n(diag.and_then(|d| d.get("search_x_min"))), n(diag.and_then(|d| d.get("search_xmax")))];
            c.fps[e] = n(diag.and_then(|d| d.get("fps")));
        }
        Some(c)
    }

    /// The newest wear calibration's under `dir` (`calib_*/calib_result.json`, by name: they are dated).
    pub fn newest_in(dir: &std::path::Path) -> Option<Self> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with("calib_"))
            .collect();
        names.sort();
        names
            .iter()
            .rev()
            .find_map(|n| Self::from_result(&std::fs::read_to_string(dir.join(n).join("calib_result.json")).ok()?))
    }

    fn to_json(&self) -> String {
        let pair = |v: [f64; 2]| format!("[{},{}]", num_or_null(v[0]), num_or_null(v[1]));
        format!(
            "{{\"time\":{},\"ok\":{},\"failed_eye\":{},\"message\":{},\"message_en\":{},\"pupil_frames\":{},\"normal_frames\":{},\"pupil_x\":{},\"pupil_y\":{},\"window\":[{},{}],\"fps\":{}}}",
            json_str(&self.time),
            self.ok,
            json_str(&self.failed_eye),
            json_str(&self.message),
            json_str(&crate::message_en::message_en(&self.message)),
            pair(self.pupil_frames),
            pair(self.normal_frames),
            pair(self.pupil_x),
            pair(self.pupil_y),
            pair(self.window[0]),
            pair(self.window[1]),
            pair(self.fps),
        )
    }
}

/// One snapshot of the daemon's state. Numbers that do not apply are -1 (indices, prox) or 0 (times, counts).
#[derive(Clone, Debug)]
pub struct Status {
    /// waiting_fds | idle | searching | recording | calibrating | error | stopped (written once on a clean exit)
    pub state: &'static str,
    pub message: String,
    /// eyecam-rec holds the camera buffers (eyecam-grab succeeded), whether or not frames are flowing.
    pub has_buffers: bool,
    /// The automatic eyecam-grab: "" (not tried), missing, no_cap, unsafe: ..., waiting_tracker, trying, ok,
    /// failed: ...; "dsp" while the buffer comes from dsp_service instead (`source` dsp, or auto without a ready
    /// eyecam-grab), which needs no eyecam-grab, so the panel doesn't ask for one; "dsp_unreachable" when, with auto,
    /// dsp_service has not answered for a while (dspsrc::AUTO_DSP_TRIES), so the panel offers eyecam-grab's setup.
    pub auto_grab: String,
    /// The installed eyecam-grab differs from the one shipped beside eyecam-rec (an update brought a new one):
    /// install_grab.sh has to be run again. False when either is missing.
    pub grab_outdated: bool,
    /// The installed eyecam-grab as autograb::find() sees it now (autograb::State::label: ready, missing, no_cap,
    /// too_old, unsafe: ...), whichever source is in use, so the panel can tell whether the tool is in while dsp_service
    /// is used. "" before it was first looked at.
    pub grab_state: String,
    /// Where the buffers come from now: "grab" (eyecam-grab) or "dsp" (dsp_service); see dspsrc::Source.
    pub source: &'static str,
    /// The `source` setting (settings.json or --source): grab, dsp or auto.
    pub source_setting: &'static str,
    pub locked: bool,
    pub fps: [f64; 2],
    pub step_index: i64,
    pub step_count: usize,
    pub step_label: String,
    pub step_remaining_s: f64,
    pub elapsed_s: f64,
    pub total_s: f64,
    pub session_dir: String,
    pub protocol: String,
    pub prox: f64,
    /// While searching and not locked, why not: SEARCH_NOT_WORN (the proximity sensor says the headset is off,
    /// Valve's eye tracker delivers no samples, and nothing was found), SEARCH_NO_VIDEO (worn by the sensor, or the
    /// sensor unknown, or Valve's eye tracker delivering samples, but no eye video in the buffers), SEARCH_ONE_EYE
    /// (only one camera's video). "" when locked, not searching, or before the first look.
    pub search: &'static str,
    /// Whether the last recording ended early (stop, Ctrl-C, frames gone, ...); its meta.txt says aborted=1.
    pub last_session_aborted: bool,
    /// Bits (as in the live shared memory): 1 wear calibrated this wear, 2 user calibrated, 4 auto baseline ready
    /// (EyeWide works without a calibration).
    pub calib_state: u32,
    /// The headset looked taken off and worn again, but both eyes haven't been seen in the frames since: not counted in
    /// headset_off_count yet (`off_waiting`, idle's OffCount), or the new wear not started yet (`away`, the worker's).
    /// status.json `waiting_for_eyes` is either.
    pub off_waiting: bool,
    pub away: bool,
    pub recalib_suggested: bool,
    /// The auto baseline: "warming" (EyeWide still 0) or "ready".
    pub baseline: &'static str,
    /// Seconds of usable frames (eye open, looking about straight) still needed; 0 when ready.
    pub warmup_remaining_s: f64,
    /// calib.json holds at least one successful wear calibration (the widen step history).
    pub calib_saved: bool,
    /// 0 (strictest) .. 1 (most sensitive), `set widen_sensitivity`.
    pub widen_sensitivity: f64,
    /// Developer mode (`"dev": true` in settings.json, edited by hand): calibrations also keep their eye images.
    pub dev: bool,
    /// A `calib wear` has succeeded at least once (kept in calib.json): the panel's first-time setup is done.
    pub setup_done: bool,
    /// The last `calib wear` of this run: "measured" (widen caught), "default" (not caught: the usual step), or "".
    pub last_calib_widen: &'static str,
    /// The eye whose part of the last `calib wear` failed: "L" / "R" (it went through with the other eye; the failed
    /// one kept its earlier levels), "LR" (both: the calibration failed), or "".
    pub calib_failed_eye: &'static str,
    /// The eyes (left, right) the last `calib user` of this run went through with the standard look-down correction
    /// on (its look down could not be measured; its squint was). Both false: none this run, it failed, or measured.
    pub user_look_down_default: [bool; 2],
    /// ...and those it went through with the previous user calibration's look-down correction kept on (its look down
    /// could not be measured, and that one had a measured one). An eye is in one of the two at most.
    pub user_look_down_previous: [bool; 2],
    /// The eyes (left, right) the last `calib user` of this run went through with the standard squint on (its squint
    /// was measured deeper than the closed eye; no measured one before). Both false: none this run, it failed.
    pub user_squint_default: [bool; 2],
    /// ...and those it went through with the previous user calibration's squint kept on.
    pub user_squint_previous: [bool; 2],
    /// Live processing is on (`live on`, the default).
    pub live: bool,
    /// Live processing time per frame (one eye), ms, averaged over the last second.
    pub live_ms: f64,
    /// The panel's eye preview is on (`preview on` within the last few seconds, and its file is there).
    pub preview: bool,
    /// Per eye, the share of the last 2 s of frames in which the pupil was found (as the calibration counts them);
    /// NaN (null in the JSON) when live processing is off or the eye's frames stopped.
    pub pupil: [f64; 2],
    /// Per eye, the frames a second its camera delivered over the last 2 s (camera timestamps), while locked with
    /// live processing on; NaN (null) otherwise. 90 on most headsets; Valve's eye tracker also sets 72, 80, 120 or
    /// as few as 15.
    pub cam_fps: [f64; 2],
    /// --prox-min: the proximity reading above which the headset counts as worn.
    pub prox_min: f64,
    /// The last look for the eye video (None before the first).
    pub search_detail: Option<SearchDetail>,
    /// The last `calib wear` (this run's, else the newest saved one; None if there is none).
    pub last_calib: Option<LastCalib>,
    /// The last `error` message (kept after the state moves on; "" for none) and when it came (Unix seconds).
    pub last_error: String,
    pub last_error_unix: f64,
    /// The drift log (`driftlog on` / `off`): whether it is on, its file, how much is in it.
    pub driftlog: crate::driftlog::DriftStatus,
    /// The eyelid veto (settings.json `lid_veto`) and what it has done.
    pub lid_veto: LidVeto,
    /// The lower-lid trial is on (settings.json `lower_lid`; live::LowerLid, published in the live shared memory).
    pub lower_lid: bool,
    /// The widened-lid trial is on (settings.json `wide_line`; live::WideLine).
    pub wide_line: bool,
    /// The glint tracking runs (settings.json `glints`, or a `glint template` since the start; livesvc::glints_on).
    pub glints: bool,
    /// When this eyecam-rec started (Unix seconds): a `headset_off_count` only compares within one run.
    pub started_unix: f64,
    /// The times the headset looked taken off and was worn again since it started (livesvc::OffCount).
    pub headset_off_count: u64,
    /// What the data folder keeps that the panel can delete, and the delete under way (stored::Keeper).
    pub stored: crate::stored::Stored,
}

/// status.json `lid_veto`: whether the eyelid veto is on, its CNN runs a second (both eyes, over the last second),
/// the vetoes fired, and the CNN's time per run (mean and max, ms), since live processing started.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LidVeto {
    pub on: bool,
    pub runs_per_s: f64,
    pub fired: u64,
    pub ms_mean: f64,
    pub ms_max: f64,
}

impl LidVeto {
    fn to_json(&self) -> String {
        format!(
            "{{\"on\":{},\"runs_per_s\":{},\"fired\":{},\"ms_mean\":{},\"ms_max\":{}}}",
            self.on,
            num(self.runs_per_s),
            self.fired,
            num(self.ms_mean),
            num(self.ms_max)
        )
    }
}

impl Default for Status {
    fn default() -> Self {
        Self {
            state: "waiting_fds",
            message: String::new(),
            has_buffers: false,
            auto_grab: String::new(),
            grab_outdated: false,
            grab_state: String::new(),
            source: "grab",
            source_setting: "grab",
            locked: false,
            fps: [0.0; 2],
            step_index: -1,
            step_count: 0,
            step_label: String::new(),
            step_remaining_s: 0.0,
            elapsed_s: 0.0,
            total_s: 0.0,
            session_dir: String::new(),
            protocol: String::new(),
            prox: -1.0,
            search: "",
            last_session_aborted: false,
            calib_state: 0,
            off_waiting: false,
            away: false,
            recalib_suggested: false,
            baseline: "warming",
            warmup_remaining_s: crate::live::WARMUP_S,
            calib_saved: false,
            widen_sensitivity: crate::live::DEFAULT_WIDEN_SENSITIVITY,
            dev: false,
            setup_done: false,
            last_calib_widen: "",
            calib_failed_eye: "",
            user_look_down_default: [false; 2],
            user_look_down_previous: [false; 2],
            user_squint_default: [false; 2],
            user_squint_previous: [false; 2],
            live: false,
            live_ms: 0.0,
            preview: false,
            pupil: [f64::NAN; 2],
            cam_fps: [f64::NAN; 2],
            prox_min: 20.0,
            search_detail: None,
            last_calib: None,
            last_error: String::new(),
            last_error_unix: 0.0,
            driftlog: Default::default(),
            lid_veto: LidVeto::default(),
            lower_lid: false,
            wide_line: false,
            glints: false,
            started_unix: 0.0,
            headset_off_count: 0,
            stored: Default::default(),
        }
    }
}

impl Status {
    /// Clear the per-recording fields (protocol step, times, fps).
    pub fn clear_recording(&mut self) {
        let fresh = Status::default();
        self.fps = fresh.fps;
        self.step_index = fresh.step_index;
        self.step_count = fresh.step_count;
        self.step_label = fresh.step_label;
        self.step_remaining_s = fresh.step_remaining_s;
        self.elapsed_s = fresh.elapsed_s;
        self.total_s = fresh.total_s;
    }

    /// Keep the message of an `error` as `last_error` when it starts or changes. `before` is the message if the state
    /// was already `error` before this update, else None.
    pub fn note_error(&mut self, before: Option<&str>, now_unix: f64) {
        if self.state == "error" && before != Some(self.message.as_str()) {
            self.last_error = self.message.clone();
            self.last_error_unix = now_unix;
        }
    }

    /// One line of JSON. `updated_unix` (wall clock seconds) lets a reader tell a live daemon from a stale file.
    pub fn to_json(&self, updated_unix: f64, pid: u32) -> String {
        format!(
            "{{\"version\":1,\"state\":{},\"message\":{},\"message_en\":{},\"has_buffers\":{},\"auto_grab\":{},\"grab_outdated\":{},\"grab_state\":{},\"source\":{},\"source_setting\":{},\"locked\":{},\"fps_l\":{},\"fps_r\":{},\
\"step_index\":{},\"step_count\":{},\"step_label\":{},\"step_remaining_s\":{},\"elapsed_s\":{},\"total_s\":{},\"waiting_for_eyes\":{},\
\"session_dir\":{},\"protocol\":{},\"prox\":{},\"search\":{},\"last_session_aborted\":{},\"calib_state\":{},\
\"recalib_suggested\":{},\"baseline\":{},\"warmup_remaining_s\":{},\"calib_saved\":{},\"widen_sensitivity\":{},\"dev\":{},\"setup_done\":{},\"last_calib_widen\":{},\"calib_failed_eye\":{},\"user_look_down_default\":[{},{}],\"user_look_down_previous\":[{},{}],\"user_squint_default\":[{},{}],\"user_squint_previous\":[{},{}],\"live\":{},\"live_ms\":{},\"preview\":{},\"pupil_l\":{},\"pupil_r\":{},\"cam_fps\":[{},{}],\"prox_min\":{},\"search_detail\":{},\"last_calib\":{},\"last_error\":{},\"last_error_en\":{},\"last_error_unix\":{},\"lid_veto\":{},\"lower_lid\":{},\"glints\":{},\"driftlog\":{},\"wide_line\":{},\"started_unix\":{},\"headset_off_count\":{},\"stored\":{},\"pid\":{pid},\"updated_unix\":{}}}",
            json_str(self.state),
            json_str(&self.message),
            json_str(&crate::message_en::message_en(&self.message)),
            self.has_buffers,
            json_str(&self.auto_grab),
            self.grab_outdated,
            json_str(&self.grab_state),
            json_str(self.source),
            json_str(self.source_setting),
            self.locked,
            num(self.fps[0]),
            num(self.fps[1]),
            self.step_index,
            self.step_count,
            json_str(&self.step_label),
            num(self.step_remaining_s),
            num(self.elapsed_s),
            num(self.total_s),
            self.off_waiting || self.away,
            json_str(&self.session_dir),
            json_str(&self.protocol),
            num(self.prox),
            json_str(self.search),
            self.last_session_aborted,
            self.calib_state,
            self.recalib_suggested,
            json_str(self.baseline),
            num(self.warmup_remaining_s),
            self.calib_saved,
            num(self.widen_sensitivity),
            self.dev,
            self.setup_done,
            json_str(self.last_calib_widen),
            json_str(self.calib_failed_eye),
            self.user_look_down_default[0],
            self.user_look_down_default[1],
            self.user_look_down_previous[0],
            self.user_look_down_previous[1],
            self.user_squint_default[0],
            self.user_squint_default[1],
            self.user_squint_previous[0],
            self.user_squint_previous[1],
            self.live,
            num(self.live_ms),
            self.preview,
            num_or_null(self.pupil[0]),
            num_or_null(self.pupil[1]),
            num_or_null(self.cam_fps[0]),
            num_or_null(self.cam_fps[1]),
            num(self.prox_min),
            self.search_detail.as_ref().map_or("null".into(), SearchDetail::to_json),
            self.last_calib.as_ref().map_or("null".into(), LastCalib::to_json),
            json_str(&self.last_error),
            json_str(&crate::message_en::message_en(&self.last_error)),
            num(self.last_error_unix),
            self.lid_veto.to_json(),
            self.lower_lid,
            self.glints,
            self.driftlog.to_json(),
            self.wide_line,
            num(self.started_unix),
            self.headset_off_count,
            self.stored.to_json(),
            num(updated_unix),
        )
    }
}

fn num(v: f64) -> String {
    if v.is_finite() { format!("{:.3}", v) } else { "-1".into() }
}

fn num_or_null(v: f64) -> String {
    if v.is_finite() { format!("{:.3}", v) } else { "null".into() }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalibKind {
    /// Every wear: close, normal, widen.
    Wear,
    /// Once per user: squint, look up, look down.
    User,
}

#[derive(Debug, PartialEq)]
pub enum Command {
    /// Start a recording with this protocol name (protocol_<name>.txt).
    Start(String),
    Stop,
    Status,
    Calib(CalibKind),
    Live(bool),
    /// `set widen_sensitivity <0..1>`: answered by the control thread itself, in every state.
    SetWidenSensitivity(f64),
    /// `set lid_veto on|off`: the eyelid veto, answered by the control thread itself, in every state.
    SetLidVeto(bool),
    /// `set source auto|dsp|grab`: where the camera buffers come from (settings.json `source`). Taken by the main
    /// thread, which saves it and takes the buffers again by the new route when that changes it; refused while
    /// recording or calibrating.
    SetSource(crate::dspsrc::Source),
    /// `preview on` / `preview off`: the panel's eye preview, answered by the control thread itself, in every state.
    Preview(bool),
    /// `driftlog on [<stem>]`: start the drift log (`driftlog`), answered by the control thread itself, in every state;
    /// with the panel's eye log name (`eyes_YYYY-MM-DD_HH-MM-SS`) its file is `<stem>.eyecam.csv`, else
    /// `drift_<time>.csv`.
    DriftLogOn(Option<String>),
    /// `driftlog off`: stop it (the same).
    DriftLogOff,
    /// `glint template`: take new glint templates for the headset's slip (glint.rs) at the next still moment, answered
    /// by the control thread itself in every state (the panel asks after an eye fit's centre or a re-center).
    GlintTemplate,
    /// `glints on <seconds>`: keep the glint tracking on for that long from now (GLINTS_LEASE_MAX_S at most; each one
    /// replaces the last), whatever settings.json `glints` says, answered by the control thread itself in every state.
    /// frameeyeosc sends it again every few seconds while its gaze_source "pupil" (or its gaze error check) wants the
    /// glints near each pupil (the live file's glint points part); once it stops sending, the tracking stops by itself.
    GlintsOn(u32),
    /// `relearn`: learn the relaxed eyes again (a new warm-up of the auto baseline; levels already known stay in use
    /// until it is over), keeping this wear's calibration. Only while idle with the eye video coming in.
    Relearn,
    /// `delete rec|calib_images`: delete what the data folder keeps of that kind (stored::Keeper), answered by the
    /// control thread itself; refused while a recording or a calibration runs.
    Delete(crate::stored::Kind),
}

/// The reply to `driftlog on <stem>` with a stem that isn't an eye log's name.
pub const DRIFTLOG_BAD_NAME: &str = "ドリフトの記録の名前は eyes_YYYY-MM-DD_HH-MM-SS の形で";

/// The longest `glints on` (s).
pub const GLINTS_LEASE_MAX_S: u32 = 60;

/// The reply to `glints on` without a whole number of seconds from 1 to GLINTS_LEASE_MAX_S.
pub const GLINTS_ON_BAD_VALUE: &str = "glints on の秒数は 1 から 60 で";

/// The reply to `set lid_veto` with anything but on or off.
pub const LID_VETO_BAD_VALUE: &str = "lid_veto は on か off で";

/// The reply to `set source` with anything but auto, dsp or grab.
pub const SOURCE_BAD_VALUE: &str = "source は auto か dsp か grab で";

/// Parse one control line. Protocol names are 1-32 of [A-Za-z0-9_-], so they can never name a path.
pub fn parse_command(line: &str) -> Result<Command, String> {
    let mut words = line.split_whitespace();
    let command = match (words.next(), words.next()) {
        (Some("start"), None) => Command::Start(DEFAULT_PROTOCOL.into()),
        (Some("start"), Some(name)) => {
            let ok = (1..=32).contains(&name.len())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !ok {
                return Err("プロトコル名に使えない文字がある".into());
            }
            Command::Start(name.into())
        }
        (Some("stop"), None) => Command::Stop,
        (Some("status"), None) => Command::Status,
        (Some("relearn"), None) => Command::Relearn,
        (Some("glint"), Some("template")) => Command::GlintTemplate,
        (Some("glints"), Some("on")) => {
            let v = words.next().and_then(|w| w.parse::<u32>().ok()).filter(|v| (1..=GLINTS_LEASE_MAX_S).contains(v));
            Command::GlintsOn(v.ok_or(GLINTS_ON_BAD_VALUE)?)
        }
        (Some("calib"), Some("wear")) => Command::Calib(CalibKind::Wear),
        (Some("calib"), Some("user")) => Command::Calib(CalibKind::User),
        (Some("live"), Some("on")) => Command::Live(true),
        (Some("live"), Some("off")) => Command::Live(false),
        (Some("preview"), Some("on")) => Command::Preview(true),
        (Some("preview"), Some("off")) => Command::Preview(false),
        (Some("driftlog"), Some("on")) => match words.next() {
            None => Command::DriftLogOn(None),
            Some(stem) if crate::driftlog::is_eye_log_stem(stem) => Command::DriftLogOn(Some(stem.into())),
            Some(_) => return Err(DRIFTLOG_BAD_NAME.into()),
        },
        (Some("driftlog"), Some("off")) => Command::DriftLogOff,
        (Some("delete"), kind) => {
            Command::Delete(kind.and_then(crate::stored::Kind::parse).ok_or(crate::stored::DELETE_BAD_KIND)?)
        }
        (Some("set"), Some("widen_sensitivity")) => {
            let v = words.next().and_then(|w| w.parse::<f64>().ok()).filter(|v| (0.0..=1.0).contains(v));
            Command::SetWidenSensitivity(v.ok_or("widen_sensitivity は 0 から 1 の数で")?)
        }
        (Some("set"), Some("lid_veto")) => match words.next() {
            Some("on") => Command::SetLidVeto(true),
            Some("off") => Command::SetLidVeto(false),
            _ => return Err(LID_VETO_BAD_VALUE.into()),
        },
        (Some("set"), Some("source")) => {
            Command::SetSource(words.next().and_then(crate::dspsrc::Source::parse).ok_or(SOURCE_BAD_VALUE)?)
        }
        _ => return Err("知らないコマンド".into()),
    };
    if words.next().is_some() {
        return Err("知らないコマンド".into());
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands_and_refuses_paths() {
        assert_eq!(parse_command("start"), Ok(Command::Start("widen".into())));
        assert_eq!(parse_command(" start pupil \n"), Ok(Command::Start("pupil".into())));
        assert_eq!(parse_command("stop"), Ok(Command::Stop));
        assert_eq!(parse_command("status"), Ok(Command::Status));
        assert_eq!(parse_command("calib wear"), Ok(Command::Calib(CalibKind::Wear)));
        assert_eq!(parse_command("calib user"), Ok(Command::Calib(CalibKind::User)));
        assert_eq!(parse_command("relearn\n"), Ok(Command::Relearn));
        assert_eq!(parse_command("glint template\n"), Ok(Command::GlintTemplate));
        assert!(parse_command("glint").is_err());
        assert_eq!(parse_command("glints on 15\n"), Ok(Command::GlintsOn(15)));
        assert_eq!(parse_command("glints on 60"), Ok(Command::GlintsOn(GLINTS_LEASE_MAX_S)));
        for bad in ["glints on", "glints on 0", "glints on 61", "glints on 1.5", "glints on x"] {
            assert_eq!(parse_command(bad), Err(GLINTS_ON_BAD_VALUE.into()), "{bad}");
        }
        assert!(parse_command("glints on 5 now").is_err() && parse_command("glints off").is_err());
        assert!(parse_command("relearn now").is_err() && parse_command("relearn_").is_err());
        assert_eq!(parse_command("live off"), Ok(Command::Live(false)));
        assert!(parse_command("calib").is_err() && parse_command("live maybe").is_err());
        assert_eq!(parse_command("preview on\n"), Ok(Command::Preview(true)));
        assert_eq!(parse_command("preview off"), Ok(Command::Preview(false)));
        for bad in ["preview", "preview maybe", "preview on now"] {
            assert!(parse_command(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_command("driftlog on\n"), Ok(Command::DriftLogOn(None)));
        assert_eq!(parse_command(" driftlog off"), Ok(Command::DriftLogOff));
        assert_eq!(
            parse_command("driftlog on eyes_2026-10-12_14-03-09\n"),
            Ok(Command::DriftLogOn(Some("eyes_2026-10-12_14-03-09".into())))
        );
        for bad in ["driftlog", "driftlog yes", "drift on", "driftlog off eyes_2026-10-12_14-03-09"] {
            assert_eq!(parse_command(bad), Err("知らないコマンド".into()), "{bad}");
        }
        // A name that isn't an eye log's (a path, another pattern, a suffix) is refused with why
        for bad in [
            "driftlog on /tmp/x",
            "driftlog on ../eyes_2026-10-12_14-03-09",
            "driftlog on eyes_2026-10-12_14-03-09.csv",
            "driftlog on eyes_2026-10-12_14-03-09_2",
            "driftlog on drift_2026-10-12_14-03-09",
            "driftlog on eyes_2026-10-12",
        ] {
            assert_eq!(parse_command(bad), Err(DRIFTLOG_BAD_NAME.into()), "{bad}");
        }
        assert!(parse_command("driftlog on eyes_2026-10-12_14-03-09 x").is_err());
        assert_eq!(parse_command("set widen_sensitivity 0.25"), Ok(Command::SetWidenSensitivity(0.25)));
        for bad in ["set widen_sensitivity", "set widen_sensitivity 1.5", "set widen_sensitivity x", "set widen_sensitivity 0.5 1", "set foo 1"] {
            assert!(parse_command(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_command("set lid_veto on\n"), Ok(Command::SetLidVeto(true)));
        assert_eq!(parse_command(" set lid_veto off"), Ok(Command::SetLidVeto(false)));
        for bad in ["set lid_veto", "set lid_veto true", "set lid_veto 1", "set lid_veto ON"] {
            assert_eq!(parse_command(bad), Err(LID_VETO_BAD_VALUE.into()), "{bad}");
        }
        assert_eq!(parse_command("set lid_veto on now"), Err("知らないコマンド".into()));
        assert_eq!(parse_command("delete rec\n"), Ok(Command::Delete(crate::stored::Kind::Rec)));
        assert_eq!(parse_command(" delete calib_images"), Ok(Command::Delete(crate::stored::Kind::CalibImages)));
        for bad in ["delete", "delete calib", "delete ../rec", "delete all", "delete rec_2026-10-12_09-59-05"] {
            assert_eq!(parse_command(bad), Err(crate::stored::DELETE_BAD_KIND.into()), "{bad}");
        }
        assert_eq!(parse_command("delete rec now"), Err("知らないコマンド".into()));
        use crate::dspsrc::Source;
        assert_eq!(parse_command("set source auto\n"), Ok(Command::SetSource(Source::Auto)));
        assert_eq!(parse_command(" set source dsp"), Ok(Command::SetSource(Source::Dsp)));
        assert_eq!(parse_command("set source grab"), Ok(Command::SetSource(Source::Grab)));
        for bad in ["set source", "set source udmabuf", "set source GRAB", "set source on"] {
            assert_eq!(parse_command(bad), Err(SOURCE_BAD_VALUE.into()), "{bad}");
        }
        assert_eq!(parse_command("set source dsp now"), Err("知らないコマンド".into()));
        for bad in ["start ../x", "start a/b", "start .", "start a b", "stop now", "", "rm"] {
            assert!(parse_command(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_search_reason_has_a_message_in_both_languages() {
        for reason in ["", SEARCH_NOT_WORN, SEARCH_NO_VIDEO, SEARCH_ONE_EYE] {
            let ja = search_message(reason);
            assert_ne!(crate::message_en::message_en(ja), ja, "{reason}");
        }
        assert_eq!(search_message(SEARCH_NOT_WORN), search_message(""));
    }

    #[test]
    fn json_is_one_escaped_line() {
        let status = Status { message: "録画中 \"x\"\n".into(), prox: f64::NAN, ..Status::default() };
        let json = status.to_json(1.5, 7);
        assert!(!json.contains('\n'));
        assert!(json.starts_with("{\"version\":1,\"state\":\"waiting_fds\",\"message\":\"録画中 \\\"x\\\"\\n\",\"message_en\":\"録画中 \\\"x\\\"\\n\",\"has_buffers\":false,\"auto_grab\":\"\","));
        assert!(json.contains("\"prox\":-1,\"search\":\"\",") && json.contains("\"step_index\":-1,"));
        assert!(json.contains(",\"grab_outdated\":false,\"grab_state\":\"\",\"source\":\"grab\",\"source_setting\":\"grab\",\"locked\":"), "{json}");
        let dsp = Status { source: "dsp", source_setting: "auto", auto_grab: "dsp".into(), grab_state: "ready".into(), ..Status::default() }
            .to_json(1.5, 7);
        assert!(
            dsp.contains("\"auto_grab\":\"dsp\",\"grab_outdated\":false,\"grab_state\":\"ready\",\"source\":\"dsp\",\"source_setting\":\"auto\","),
            "{dsp}"
        );
        let unsafe_grab = Status { grab_state: "unsafe: /home/.eyecam is \"odd\"".into(), ..Status::default() }.to_json(1.5, 7);
        assert!(crate::json::parse(&unsafe_grab).is_ok(), "{unsafe_grab}");
        let searching = Status { search: SEARCH_NO_VIDEO, prox: 12.5, ..Status::default() }.to_json(1.5, 7);
        assert!(searching.contains("\"prox\":12.500,\"search\":\"no_video\",") && crate::json::parse(&searching).is_ok());
        let status = Status { message: "録画中".into(), ..Status::default() };
        assert!(status.to_json(1.5, 7).contains("\"message\":\"録画中\",\"message_en\":\"Recording\","));
        assert!(json.ends_with("\"updated_unix\":1.500}"));
        let off = Status { started_unix: 1_790_000_000.25, headset_off_count: 3, ..Status::default() }.to_json(1.5, 7);
        assert!(off.contains(",\"started_unix\":1790000000.250,\"headset_off_count\":3,\"stored\":{"), "{off}");
        assert!(json.contains(",\"started_unix\":0.000,\"headset_off_count\":0,\"stored\":{\"scanned_unix\":0.000,"), "{json}");
        // waiting_for_eyes: idle's OffCount waiting, or the worker's new wear (either)
        assert!(json.contains(",\"waiting_for_eyes\":false,\"session_dir\":"), "{json}");
        for (off_waiting, away) in [(true, false), (false, true), (true, true)] {
            let w = Status { off_waiting, away, ..Status::default() }.to_json(1.5, 7);
            assert!(w.contains(",\"waiting_for_eyes\":true,") && crate::json::parse(&w).is_ok(), "{w}");
        }
        assert!(json.contains("\"widen_sensitivity\":0.500,\"dev\":false,\"setup_done\":false,"));
        assert!(Status { dev: true, ..Status::default() }.to_json(1.5, 7).contains(",\"dev\":true,"));
        assert!(json.contains("\"last_calib_widen\":\"\",\"calib_failed_eye\":\"\","));
        assert!(json.contains(",\"live_ms\":0.000,\"preview\":false,\"pupil_l\":"), "{json}");
        assert!(Status { preview: true, ..Status::default() }.to_json(1.5, 7).contains(",\"preview\":true,"));
        assert!(json.contains(",\"pupil_l\":null,\"pupil_r\":null,\"cam_fps\":[null,null],"), "{json}");
        let slow = Status { cam_fps: [15.0, 14.9], ..Status::default() }.to_json(1.5, 7);
        assert!(slow.contains(",\"cam_fps\":[15.000,14.900],") && crate::json::parse(&slow).is_ok(), "{slow}");
        let seen = Status { pupil: [0.95, f64::NAN], ..Status::default() }.to_json(1.5, 7);
        assert!(seen.contains(",\"pupil_l\":0.950,\"pupil_r\":null,") && crate::json::parse(&seen).is_ok(), "{seen}");
        assert!(Status { calib_failed_eye: "R", ..Status::default() }.to_json(1.5, 7).contains(",\"calib_failed_eye\":\"R\","));
        assert!(
            json.contains(",\"user_look_down_default\":[false,false],\"user_look_down_previous\":[false,false],\"user_squint_default\":[false,false],\"user_squint_previous\":[false,false],\"live\":"),
            "{json}"
        );
        let squint =
            Status { user_squint_default: [false, true], user_squint_previous: [true, false], ..Status::default() }.to_json(1.5, 7);
        assert!(
            squint.contains(",\"user_squint_default\":[false,true],\"user_squint_previous\":[true,false],") && crate::json::parse(&squint).is_ok(),
            "{squint}"
        );
        let partial = Status { user_look_down_default: [false, true], ..Status::default() }.to_json(1.5, 7);
        assert!(partial.contains(",\"user_look_down_default\":[false,true],"), "{partial}");
        let previous = Status { user_look_down_previous: [true, false], ..Status::default() }.to_json(1.5, 7);
        assert!(previous.contains(",\"user_look_down_previous\":[true,false],") && crate::json::parse(&previous).is_ok(), "{previous}");
        assert!(
            json.contains(",\"prox_min\":20.000,\"search_detail\":null,\"last_calib\":null,\"last_error\":\"\",\"last_error_en\":\"\",\"last_error_unix\":0.000,"),
            "{json}"
        );
        assert!(
            json.contains(",\"driftlog\":{\"on\":false,\"path\":\"\",\"rows\":0,\"bytes\":0,\"full\":false,\"error\":\"\"},\"wide_line\":false,\"started_unix\":"),
            "{json}"
        );
        assert!(json.contains(",\"lid_veto\":{\"on\":false,\"runs_per_s\":0.000,\"fired\":0,\"ms_mean\":0.000,\"ms_max\":0.000},\"lower_lid\":false,\"glints\":false,\"driftlog\":"), "{json}");
        let lower = Status { lower_lid: true, ..Status::default() }.to_json(1.5, 7);
        assert!(lower.contains("},\"lower_lid\":true,\"glints\":false,\"driftlog\":") && crate::json::parse(&lower).is_ok(), "{lower}");
        let glints = Status { glints: true, ..Status::default() }.to_json(1.5, 7);
        assert!(glints.contains(",\"glints\":true,\"driftlog\":") && crate::json::parse(&glints).is_ok(), "{glints}");
        let veto = LidVeto { on: true, runs_per_s: 12.5, fired: 3, ms_mean: 0.31, ms_max: 1.2 };
        let on = Status { lid_veto: veto, ..Status::default() }.to_json(1.5, 7);
        assert!(on.contains("\"lid_veto\":{\"on\":true,\"runs_per_s\":12.500,\"fired\":3,\"ms_mean\":0.310,\"ms_max\":1.200}") && crate::json::parse(&on).is_ok(), "{on}");
        let drift = crate::driftlog::DriftStatus { on: true, path: "/home/steamos/eyecam/drift/drift_x.csv".into(), rows: 12, bytes: 3400, full: false, error: String::new() };
        let on = Status { driftlog: drift, ..Status::default() }.to_json(1.5, 7);
        assert!(on.contains("\"driftlog\":{\"on\":true,\"path\":\"/home/steamos/eyecam/drift/drift_x.csv\",\"rows\":12,") && crate::json::parse(&on).is_ok(), "{on}");
    }

    #[test]
    fn search_detail_says_what_the_last_look_saw() {
        let look = crate::ring::Look { candidates: 8, refresh_hz: 65.0, slots: 8, both_eyes: true, stopped_at: "" };
        let status = Status { search_detail: Some(SearchDetail { look, changed_blocks: 412, unix: 2.0 }), ..Status::default() };
        let json = status.to_json(1.5, 7);
        assert!(
            json.contains(",\"search_detail\":{\"candidates\":8,\"refresh_hz\":65.000,\"slots\":8,\"both_eyes\":true,\"stopped_at\":\"\",\"changed_blocks\":412,\"unix\":2.000},"),
            "{json}"
        );
        let parsed = crate::json::parse(&json).unwrap();
        assert_eq!(parsed.get("search_detail").and_then(|d| d.get("candidates")).and_then(crate::json::Json::num), Some(8.0));
        let stopped = crate::ring::Look { stopped_at: crate::ring::STOP_NO_CANDIDATES, ..crate::ring::Look::default() };
        let json = Status { search_detail: Some(SearchDetail { look: stopped, changed_blocks: 0, unix: 2.0 }), ..Status::default() }.to_json(1.5, 7);
        assert!(json.contains("\"stopped_at\":\"no_candidates\",\"changed_blocks\":0,"), "{json}");
    }

    /// A calib_result.json as livesvc writes it (a wear calibration that went through without the right eye).
    const RESULT: &str = r#"{
  "kind": "wear",
  "eyes": "anatomical",
  "time": "2026-10-05 19:51:03",
  "ok": true,
  "failed_eye": "R",
  "message": "校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ）[0/486、90 必要]",
  "values": {"L": {"r_px": 40, "normal_frames_with_pupil": 486, "diag": {"fps": 90, "search_x_min": 186, "search_xmax": 346, "normal_pupil_x": 240.5, "normal_pupil_y": 201, "normal_contrast": 30, "steps": {"normal": {"frames": 486, "pupil": 486}}}},
             "R": {"r_px": null, "normal_frames_with_pupil": 0, "diag": {"fps": 15, "search_x_min": 180, "search_xmax": 340, "normal_pupil_x": null, "normal_pupil_y": null, "normal_contrast": 12, "steps": {"normal": {"frames": 486, "pupil": 0}}}},
             "thresholds": {}},
  "params": null
}
"#;

    #[test]
    fn last_calib_is_read_back_from_calib_result() {
        let c = LastCalib::from_result(RESULT).unwrap();
        assert_eq!((c.time.as_str(), c.ok, c.failed_eye.as_str()), ("2026-10-05 19:51:03", true, "R"));
        assert_eq!(c.pupil_frames, [486.0, 0.0]);
        assert_eq!(c.normal_frames, [486.0, 486.0]);
        assert_eq!((c.pupil_x[0], c.pupil_y[0]), (240.5, 201.0));
        assert!(c.pupil_x[1].is_nan() && c.pupil_y[1].is_nan());
        assert_eq!(c.window, [[186.0, 346.0], [180.0, 340.0]]);
        assert_eq!(c.fps, [90.0, 15.0]);
        let json = Status { last_calib: Some(c), ..Status::default() }.to_json(1.5, 7);
        assert!(json.contains(",\"last_calib\":{\"time\":\"2026-10-05 19:51:03\",\"ok\":true,\"failed_eye\":\"R\",\"message\":\"校正できた（"), "{json}");
        assert!(json.contains("\"message_en\":\"Calibrated (Right eye: couldn't see the pupil well, using its previous values) [0/486, 90 needed]\""), "{json}");
        assert!(json.contains("\"pupil_frames\":[486.000,0.000],\"normal_frames\":[486.000,486.000],\"pupil_x\":[240.500,null],\"pupil_y\":[201.000,null],\"window\":[[186.000,346.000],[180.000,340.000]],\"fps\":[90.000,15.000]}"), "{json}");
        assert!(crate::json::parse(&json).is_ok());
        // Only a wear calibration's; an older file without failed_eye says only whether it failed
        assert!(LastCalib::from_result(&RESULT.replace("\"wear\"", "\"user\"")).is_none());
        let old = LastCalib::from_result(&RESULT.replace("\"failed_eye\": \"R\",", "").replace("\"ok\": true", "\"ok\": false")).unwrap();
        assert_eq!((old.ok, old.failed_eye.as_str()), (false, "LR"));
        assert!(LastCalib::from_result("not json").is_none());
    }

    #[test]
    fn an_old_calib_result_is_read_for_the_other_eye() {
        // Written before 2026-10-07: its "R" (the eye that failed) was the left eye.
        let old = RESULT.replace("  \"eyes\": \"anatomical\",\r\n", "").replace("  \"eyes\": \"anatomical\",\n", "");
        assert!(!old.contains("\"eyes\""));
        let c = LastCalib::from_result(&old).unwrap();
        assert_eq!(c.failed_eye, "L");
        assert_eq!(c.message, "校正できた（左目は瞳がうまく見えなかったので、前の値を使うよ）[0/486、90 必要]");
        assert_eq!(c.pupil_frames, [0.0, 486.0]);
        assert!(c.pupil_x[0].is_nan() && c.pupil_x[1] == 240.5);
        assert_eq!(c.window, [[180.0, 340.0], [186.0, 346.0]]);
        assert_eq!(c.fps, [15.0, 90.0]);
        let failed = LastCalib::from_result(&old.replace("\"failed_eye\": \"R\",", "").replace("\"ok\": true", "\"ok\": false")).unwrap();
        assert_eq!(failed.failed_eye, "LR");
    }

    #[test]
    fn the_newest_saved_wear_calibration_is_found() {
        let dir = std::env::temp_dir().join(format!("eyecam-lastcalib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, text) in [
            ("calib_2026-10-05_19-51-03", RESULT.to_string()),
            ("calib_2026-10-05_20-10-00", RESULT.replace("\"wear\"", "\"user\"")),
            ("calib_2026-10-04_08-00-00", RESULT.replace("19:51:03", "08:00:00")),
            ("rec_2026-10-06_00-00-00", RESULT.replace("19:51:03", "00:00:00")),
        ] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("calib_result.json"), text).unwrap();
        }
        assert_eq!(LastCalib::newest_in(&dir).map(|c| c.time), Some("2026-10-05 19:51:03".to_string()));
        assert!(LastCalib::newest_in(&dir.join("missing")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn last_error_keeps_the_error_after_the_state_moves_on() {
        let why = "右目を閉じたのが検出できなかった（もう一度、しっかり閉じてね）";
        let mut s = Status::default();
        s.note_error(None, 1.0);
        assert_eq!((s.last_error.as_str(), s.last_error_unix), ("", 0.0));
        s.state = "error";
        s.message = why.into();
        s.note_error(None, 2.0);
        assert_eq!(s.last_error_unix, 2.0);
        // Still the same error: its time stays
        s.note_error(Some(why), 3.0);
        assert_eq!(s.last_error_unix, 2.0);
        // Back to idle: kept, in both languages
        s.state = "idle";
        s.message = "待機中".into();
        s.note_error(Some(why), 4.0);
        assert_eq!(s.last_error, why);
        let json = s.to_json(5.0, 7);
        assert!(
            json.contains("\"last_error_en\":\"Right eye: couldn't detect the eye closing (try again and close it firmly)\",\"last_error_unix\":2.000,"),
            "{json}"
        );
        // The same error again later: a new time
        s.state = "error";
        s.message = why.into();
        s.note_error(None, 6.0);
        assert_eq!(s.last_error_unix, 6.0);
    }
}

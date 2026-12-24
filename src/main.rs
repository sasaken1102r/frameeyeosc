//! Steam Frame eye bridge using the eye server's private shared-memory ABI (versions 4 and 5).

mod capture;
mod config;
mod dest;
mod dots;
mod eyecam_ctl;
mod eyecam_live;
mod extras;
mod eyeball;
mod eyeball_map;
mod feo;
mod gaze_guard;
mod glint_pair;
mod guest;
mod livelink;
mod osc;
mod pupil;
mod pupil_slip;
mod replay;
mod status;
mod vrc_face;

use capture::{Capture, CaptureResult, CaptureState};
use clap::{CommandFactory, FromArgMatches, Parser};
use config::{ActiveType, Config, LidFit, OutputKind, Reload, Settings, Widen};
use eyecam_live::{Live, LiveReader};
use memmap2::{MmapMut, MmapOptions};
use osc::Value as OscType;
use status::{CalibrationStatus, CameraStatus, RawValues, SentValues, SourceRawValues, Status, StatusFile};
use std::collections::{HashSet, VecDeque};
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::MetadataExt;
use std::io;
use std::mem::{align_of, offset_of, size_of};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

const SOURCE: &str = "/dev/shm/eye-server.mmap";
const TIMEOUT: Duration = Duration::from_secs(1);
// While the eye server's shared memory can't be read (not there yet, an unsupported version, ...), it is tried again
// this often.
const REOPEN_INTERVAL: Duration = Duration::from_secs(1);
// The eye server is waited on in slices this long, so the status file keeps updating while it is idle.
const POLL: Duration = Duration::from_millis(100);
// The status file's send rate counts the samples sent within this window.
const RATE_WINDOW: Duration = Duration::from_secs(1);
// While sending to VRCFT's LiveLink module without eye data, a neutral packet this often: the module logs "connection
// lost" after a second without packets, and only starts if one arrives within 180 s of VRCFT loading it.
const LIVELINK_IDLE_INTERVAL: Duration = Duration::from_millis(500);
// At most this many Live Link packets a second. VRCFT's LiveLink module (LiveLinkExtTrackingInterface.cs, Update)
// does `Thread.Sleep(10)` and then reads a single datagram per loop, and a 10 ms sleep takes 10-15.6 ms on Windows,
// so it takes in only about 64-100 packets a second. Sending every eye sample (90 Hz, up to ~136 Hz while streaming)
// filled its socket queue until the eyes lagged by seconds. Samples in between are dropped, never queued: each packet
// is the newest sample.
const LIVELINK_MAX_HZ: u32 = 50;
// While sending to VRCFT's FrameEyeOSC module without eye data, a packet without TRACKING (relaxed open eyes looking
// ahead) this often, so the module tells "no eye data" from "frameeyeosc gone" (it relaxes the eyes after a second
// without packets). Every eye sample goes to it: the module takes in all queued packets and keeps the newest.
const FEO_IDLE_INTERVAL: Duration = Duration::from_millis(500);
// The eye server produces samples at ~90 Hz.
const NOMINAL_DT: f32 = 1.0 / 90.0;
// Gaps longer than this restart the filters instead of smearing across them.
const MAX_GAP: f64 = 0.25;
// Blinks are fast, so eyelids track their speed with a quicker derivative filter than gaze.
const LID_D_CUTOFF: f32 = 1.0;
// The sideways gaze hold (--gaze-down-hold-x-deg) fades in over this many degrees further down.
const DOWN_HOLD_FADE_DEG: f32 = 10.0;
// One eye read below --gaze-hold-below while the other is not (a wink, or one eye crossing the line a little before
// the other as a blink starts) holds the gaze for up to this long (s, see OneEyeLow); longer, and that eye's reading
// is taken as wrong: it no longer holds the gaze, and its gaze is left out, so the other eye moves both. SteamOS can
// read one open eye at about 0.06 for minutes to hours on end (the other 1.1, the eye camera reading it open), and the
// gaze stood still all that time.
const ONE_EYE_HOLD_MAX_S: f64 = 1.0;
// With --independent-eyes, how far the eyes turn in from each other (degrees, both together): the eyes on something
// about 2 m away. Fixed, because the Frame's own per-eye sideways gaze can't show it: on 2026-10-08, with the eyes on
// a fit dot 0.9 m away (4.4° at a 69.5 mm IPD), its left - right read 0.1-1.1° looking up, 0.6-17.3° straight ahead
// and 3.9-9.5° looking down, and while recording it swung between "far" (under 1°) and "near" (over 4°) 20-32 times
// a minute, with medians of 5-7° and a p95 of 12-18°. Sent as it was, the avatar went cross-eyed (p95 of 13-19°)
// and every eye fit baked a different +4° to -13° into it. The eye cameras' pupils agree better with the fused gaze
// than with that eye's own reading (R² 0.84-0.89 against 0.78-0.80 on the left, 0.69-0.80 against 0.54-0.73 on the
// right).
const VERGENCE_DEG: f32 = 2.0;
// Intentional cross-eye (a finger to the bridge of the nose) still shows with --independent-eyes. On 2026-10-08 the
// author's eleven tries read 21-35° left - right on the Frame (its fixation 0.10-0.14 m away), with the eyes fully open
// and no more than 12° down. In 37 minutes of everyday recordings, with both eyes at least CROSS_EYE_ENGAGE_OPEN open,
// Valve's left - right stayed at or above 20° for at most 0.40 s and at or above 25° for at most 0.16 s (with only
// half-open eyes: 1.54 s and 0.29 s, at the end of one recording, looking 15-27° down). So it is let through once,
// with both eyes reliable and at least that open, it has stayed at or above CROSS_EYE_ENGAGE_DEG for
// CROSS_EYE_ENGAGE_S, or at or above CROSS_EYE_FAST_DEG for CROSS_EYE_FAST_S (both raised in a wear that reads
// higher, and only from an ordinary reading, see CROSS_EYE_LEVEL_S): ten of the eleven tries, 0.43-1.01 s after they
// reached 15°, and never in the everyday recordings. The one missed stayed at or above 20° for 0.39 s (peak 22°),
// which the everyday noise matches...
const CROSS_EYE_ENGAGE_DEG: f32 = 20.0;
const CROSS_EYE_ENGAGE_S: f64 = 0.5;
const CROSS_EYE_FAST_DEG: f32 = 25.0;
const CROSS_EYE_FAST_S: f64 = 0.25;
const CROSS_EYE_ENGAGE_OPEN: f32 = 0.7;
// ...until it has stayed below CROSS_EYE_EXIT_DEG (raised with them) for CROSS_EYE_EXIT_S (looking down at a phone
// read 6-12°, which is not told apart from the noise and stays at VERGENCE_DEG; 12° kept the tries no more than 0.2 s
// longer, but let the way back down show as cross-eye for up to 0.6 s instead of 0.2 s)...
const CROSS_EYE_EXIT_DEG: f32 = 15.0;
const CROSS_EYE_EXIT_S: f64 = 0.15;
// ...smoothed over this long (s), and blending in and out over this long (s), from and back to VERGENCE_DEG.
const CROSS_EYE_SMOOTH_S: f32 = 0.1;
const CROSS_EYE_RAMP_S: f32 = 0.2;
// Eyes shut or unreliable while it shows hold the vergence for up to this long (s); longer, and it stops.
const CROSS_EYE_HOLD_S: f64 = 0.3;
// Both eyes count as open for holding and smoothing it from this Frame openness, or from --gaze-hold-below when that is
// set (CROSS_EYE_ENGAGE_OPEN to start it).
const CROSS_EYE_OPEN: f32 = 0.5;
// Some wears read far more turned in all along. In three on 2026-10-10 (10, 8 and 51 minutes, the eyes often half
// shut), Valve's left - right with the eyes open had a median of about 16° in the first two (p90 24-26°, 28-37% of the
// time at 20° or more) and 11-15° in the first minutes of the third, against 2-6° in other wears; the lines above let
// it through 55 times (146 s) though the eyes were crossed on purpose once at most, and neither Valve's eyelids nor the
// eye cameras' told those stretches apart. So the lines are raised to what the wear reads: CROSS_EYE_ENGAGE_DEG,
// CROSS_EYE_FAST_DEG and CROSS_EYE_EXIT_DEG go up together until CROSS_EYE_ENGAGE_DEG is CROSS_EYE_ABOVE_LEVEL_DEG
// above the median of Valve's left - right over the last CROSS_EYE_LEVEL_S of samples with both eyes usable (not while
// let through). It is worked out every CROSS_EYE_LEVEL_EVERY_S once there are CROSS_EYE_LEVEL_MIN of them (10 s at
// ~90 Hz; until then the lines stay as they are), and with fewer later the last one holds (in those wears the eyes
// were half shut for minutes), also over gaps in the samples. With what follows, 2 of the stretches not meant came
// through; with 8° above it, a median over 120 s or the 40th percentile, 5-8; with 12° above or 30 s, the same 2.
const CROSS_EYE_LEVEL_S: f64 = 60.0;
const CROSS_EYE_LEVEL_MIN: usize = 900;
const CROSS_EYE_LEVEL_EVERY_S: f64 = 1.0;
const CROSS_EYE_ABOVE_LEVEL_DEG: f32 = 10.0;
// Only a stretch with the eyes no more than this far down counts (degrees, Valve's own up / down, before the eye fit):
// the tries read a median of 3-11° down around being let through, those wears most of theirs 10-25° down, much like
// shut eyes (23-27° left - right, 17-21° down). Without it, 8 of the stretches not meant came through; at -13° or
// -17°, the same 2...
const CROSS_EYE_LOWEST_PITCH_DEG: f32 = -15.0;
// ...if it got there within this long (s) of Valve's left - right being below CROSS_EYE_EXIT_DEG (not raised) or the
// eyes being shut or unreliable: the tries took 0.43-1.01 s, while in those wears it often crept up over 2.6-3.0 s
// (5 of the stretches not meant came through without this, 3 with 3 s)...
const CROSS_EYE_RISE_S: f64 = 2.5;
// ...and started no sooner than this long (s) after both eyes were open again (CROSS_EYE_ENGAGE_OPEN): right after a
// blink Valve can still read the shut eyes' turn-in, 30-37° for 0.3 s from 0.26 s after the eyes opened. With all of
// this, those three wears let it through 3 times (8.4 s), one of them 40-50° for 2.4 s right after a blink, much like
// crossing on purpose; the tries show as before, as do three from 2026-10-10 crossed right after shutting the eyes for
// 2 s (34-44°, 0.49-0.92 s after reaching 15°), and the everyday recordings never let it through.
const CROSS_EYE_SETTLE_S: f64 = 0.3;
// The eye fit measures openness with the eyes on targets this far up and down (15° of 45°).
const LID_FIT_PITCH: f32 = 15.0 / 45.0;
// A fitted eye counts as closed from this share of the way from its closed reading to its open one,
// so readings a little above the eyes-shut average still close the eyelid. On the 2026-09-27 worn
// recording, 0.3 closed more blinks than no fit (53 vs 50 of 60), and 0.1 or 0.2 fewer.
const LID_FIT_CLOSED_MARGIN: f32 = 0.3;
// How far (raw openness) above a fitted eye's expected open reading widening starts, and where it is full, per
// --lid-widen. The Frame's openness rises only about 0.05 when the eyes are opened wide (two eye fits on 2026-09-30:
// +0.019 / -0.009 and +0.048 / +0.047), so widening can't be measured and is a chosen sensitivity. A relaxed open
// eye also wanders above its usual reading: over the 2026-09-27..30 recordings (eyes with room, looking within about
// 7° of straight ahead, relative to each recording's median) it was above +0.04 25.5% of the time, above +0.07
// 12.7% and above +0.10 6.0%. Visibly widened (40% of the way to full or more, VRCFT 0.85 or more) by accident
// that makes: high 14.9%, normal 6.3%, low 2.4%; a +0.10 widen shows fully (high), 43% (normal) or not (low).
const WIDEN_LOW: (f32, f32) = (0.10, 0.18);
const WIDEN_NORMAL: (f32, f32) = (0.07, 0.14);
const WIDEN_HIGH: (f32, f32) = (0.04, 0.10);
// The Frame's openness stops at 1.000. A fitted eye whose straight-ahead open reading puts the widening start above
// this has no room to widen (one user's left eye read 0.945-0.975 straight ahead, and 21-40% of its open samples sat
// at 1.000); it widens with the other eye. With "normal" that is an open reading above 0.90: the eyes with room in
// the recordings read 0.80-0.88, the saturated ones 0.92-0.97.
const WIDEN_ROOM_LIMIT: f32 = 0.97;
// Full widening needs at most this reading (where the openness stops).
const OPENNESS_CAP: f32 = 1.0;
// A relaxed open eyelid in VRCFT units; above it the eye is widened.
const LID_RELAXED: f32 = 0.75;
// Widening shows only once an eyelid has been above relaxed open for this long (see Smoother::sustain_widen). Right
// before a blink the Frame's openness often jumps up, to 1.000 at times (72% of the samples pinned at 1.000 in a
// 60-minute recording were within 0.3 s of a blink), which "high" sends as wide eyes for a moment. Over the
// 2026-09-30..10-01 recordings an eye was visibly widened (VRCFT 0.85 or more) right before 16% of blinks; 448 of
// those 606 stretches lasted under 250 ms (median 178 ms), 3 lasted 250-300 ms and the rest over 300 ms (an eye held
// wide). Replayed with "high", blinks led in by a visible widen fell from 281 to 8 of 1113 (2026-10-01 01:09) and
// from 29 to 3 of 236 (00:21), while widens held for a second or more showed a median 0.16-0.23 s later.
const WIDEN_SUSTAIN: f64 = 0.25;
// The time above relaxed open counts on through dips back to relaxed of up to this long, so a widen that wobbles
// does not start over, and starts over once the eyelid falls below WIDEN_RESET_BELOW (a third closed, as in a
// blink), so a blink's lead-in and its reopening count separately.
const WIDEN_RELEASE: f64 = 0.1;
const WIDEN_RESET_BELOW: f32 = 0.5;
// After that, the widening that goes out (the eyelid above relaxed open) follows the eyelid with this time constant (a
// one-pole filter, see Smoother::smooth_widen), up and down alike; at or below relaxed open nothing changes, so closing
// and blinks are as fast as before. Once the sustain had passed (on the small widening of an eye that wanders above
// relaxed open, too), a widening came through as it was, and the eye camera's can jump by 0.1-0.25 for 100-150 ms at a
// time: in a reporter's dark step (2026-11-19, no user calibration, the eyes really a little wider) the eyelids went
// above VRCFT 0.85 and back 4-5 times in 8 s. Replayed, that step's crossings of 0.85 (up and down) went from 8 / 10 to
// 4 / 6 (left / right; what is left is two widens held for 0.6-1.2 s), the bright step before it from 6 / 10 to 2 / 6,
// the reporter's cued widens shown 2.78 / 3.54 / 3.32 s -> 2.61 / 3.47 / 3.28 s of 5 s. Over the developer's 13
// recordings (with and without the user calibration) the cued widens were shown 83.7 / 84.6 s -> 80.7 / 81.3 s, from a
// median 0.09 s later (p90 0.18 s) and until 0.01 s later (p90 0.11 s), with 72 / 76 -> 60 / 58 crossings; elsewhere in
// the "normal" steps 27.3 / 29.8 -> 21.8 / 23.0 s and 131 / 153 -> 87 / 97 crossings. At or below relaxed open the
// widening starts over from none, so one eased out that lands there and wobbles across it doesn't pop back up. The
// brows (brow_from_widen) go by the eyelids before this, with their own sustain, fall delay and BROW_SMOOTH_S: in the
// reporter's dark step they still rise past 0.1 four times each, as before.
const WIDEN_SMOOTH_S: f32 = 0.15;
// brow_from_widen: the brows start to rise at this much widening (0 relaxed open, 1 fully widened; LiveLink's EyeWide),
// so the small widening of an open eye wandering above relaxed leaves them still, and are fully up (times
// brow_strength) at full widening.
const BROW_FROM_WIDE: f32 = 0.15;
// ...and follow it with this time constant (s), a one-pole filter, so they don't jitter with the eyelid.
const BROW_SMOOTH_S: f32 = 0.1;
// A brow comes down only once its eyelid has been at or below relaxed open (and not closing) for this long (s), so the
// eyelid passing through on its way to a blink and back does not lower it (see BrowRaise).
const BROW_FALL_DELAY: f64 = 0.1;
// SteamOS 0.4.3's eye tracker reads a relaxed open eye as 1.000, where the openness stops, so a widened eye can't read
// any higher and widening can't come through (one user's left eye, both eyes open: a median 0.754 and 2.0% of samples
// at 1.000 before, 1.000 and 75-93% after). An eye without a fit whose relaxed reading lands past mark 3 would even be
// sent widened all the time, so while it is saturated no eyelid goes out above relaxed open (see process). Told from
// the readings, not from a version, for that, the status file and the panel: over the last SATURATION_WINDOW seconds
// of samples with both eyes at SATURATION_OPEN or more, more than SATURATION_ON of them with either eye at
// SATURATED_READING or more turn it on; with fewer than SATURATION_MIN_SAMPLES such samples it waits. On two
// 60-minute recordings before 0.4.3 that share was 0-30.5% (a median 3.1% and 4.5%), on three after it 50.4-99.5% (on
// from 6.7 s in). Once on it stays on while frameeyeosc runs, through the eye server starting over: it is how this eye
// tracker reads (a SteamOS update that changes it comes with a reboot), while the share drifts with where you look.
// One 37-minute 0.4.3 recording dipped to 13%, and each dip below the 40% that used to turn it off again let a relaxed
// eye, reading 1.000 while looking up, through as widened.
const SATURATION_WINDOW: i64 = 60;
const SATURATION_OPEN: f32 = 0.6;
const SATURATED_READING: f32 = 0.999;
const SATURATION_ON: f64 = 0.5;
const SATURATION_MIN_SAMPLES: u32 = 600;
// The eye camera's squint and pupil (see eyecam_live) are smoothed per eye sample (~90 Hz) by these shares of each
// new value: the squint settles within a few samples (a time constant of about 25 ms), the pupil, which wobbles from
// frame to frame and changes slowly, over about 10 (105 ms). The camera's eyelid is not: the eyelid filter takes it.
const CAMERA_SQUINT_ALPHA: f32 = 0.35;
const CAMERA_PUPIL_ALPHA: f32 = 0.1;
// Where the eye camera's eyelid takes over from the eye server's below relaxed open (see Smoother::check_lids). The eye
// server often reads an eye that is only narrowed as closed: on 2026-10-07 a squinted eye read 0.08-0.18 (sent closed)
// while the camera saw it narrowed, and an eye that squinted along while the other was held shut read 0.00-0.41 and
// went out closed too, pulled shut by the blink sync besides. Blinks are short and squints are not: the eye server's
// shut stretches last about 70-200 ms, and over the 2026-10-04 recording (90 s) its eyelid was below this line while
// the camera saw the eye open for a median 22-44 ms per stretch (p90 78-144 ms), held squints for 0.8-1.3 s. So once
// the eye server has read an eye below CAMERA_DOUBT_BELOW (or below --blink-sync-below, if that is higher: an eye the
// blink sync could pull shut) while the camera saw it open for CAMERA_DOUBT_GRACE in all, the eyelid is the camera's.
// At least CAMERA_DOUBT_FRAMES of the camera's frame intervals, though: at 15 frames a second its closed flag comes
// about 3 frames (200 ms) late and its eyelid is a 5-frame median, so a blink would otherwise go out open.
// And only while the camera sees the eye more open than the eye server reads it (the camera's eyelid as it would go
// out, from --camera-lid-floor up): in a hard squint the camera's own eyelid reads 0 (its squint at 1), and handing the
// eye to it sent a narrowed eye closed. In a reporter's squint (2026-11-19, a provisional user calibration) the eye
// server read the right eye at VRCFT 0.26-0.29 (just below the doubt line) and the camera both eyes at 0, squint 1.0,
// not closed: after the grace the right eye went out 0.00 until the eye server read it above the line again, 0.7 s in
// all, and the left eye 0.2 s longer than the eye server's own misread of both eyes at 0.00. A closing eye the camera
// reads no more open neither adds to the doubt nor clears it. Replayed, that squint step's time sent below VRCFT 0.1
// went from 10.2 / 15.1% to 6.2 / 6.4% (left / right; what is left is that misread), its time on the camera's eyelid
// from 0.6 / 5.2 s to 0 / 4.5 s (a look down, the camera at relaxed open). Over the developer's 13 recordings (with the
// user calibration) the time sent below 0.1 moved by -1.9 to +0.3 points, the squint steps pooled 33.8 / 23.4% -> 32.8
// / 23.4% (a squint the eye server reads above the camera now goes out as the eye server reads it: up from about 0.1
// to 0.2 in a smile, but down to 0 where the eye server dips there for less than the grace), blinks, closes and
// half-open holds as before; issue 43's recordings, where the eye server read open eyes shut, by 0.2 points at most.
// An eye already on the camera's eyelid whose camera eyelid then falls to the eye server's or below while the eye
// server reads it closing (a squint that narrows further once taken over) goes out as the eye server reads it, the more
// open of the two, and stays on the camera's eyelid. Over the developer's recordings that was 1175 samples (both eyes,
// about 13 s in all; 29 in issue 43's, none in the reporter's) that went out at the camera's lower eyelid; the 11-19
// half-open hold's left eye moves a little more for it (0.0092 -> 0.0118 a sample), since the eye server's reading
// there jumps between 0 and about 0.3.
const CAMERA_DOUBT_BELOW: f32 = 0.25;
const CAMERA_DOUBT_GRACE: f64 = 0.3;
const CAMERA_DOUBT_FRAMES: f64 = 8.0;
// The eyelid goes back to the eye server's once the two have agreed for CAMERA_AGREE_HOLD: both closed, or the eye
// server's at or above the doubt line and at most CAMERA_AGREE_GAP below the camera's (up to relaxed open). Not at
// the first sample they agree: during a squint the eye server's openness jumps up for 100-150 ms at a time (to 1.000
// on 2026-10-07), and going back to it for such a jump would send the eye closed for another grace period after it.
// Time spent agreeing for less than that, or disagreeing the other way (the eye server reading the eye open but well
// below the camera), neither adds to the doubt nor clears it.
const CAMERA_AGREE_GAP: f32 = 0.15;
const CAMERA_AGREE_HOLD: f64 = 0.2;
// Once the eye server has read the eye open (at or above the doubt line) for this long, the doubt starts over and the
// eyelid goes back to the eye server's, agreeing or not. Without it an eye server that reads an open eye well below the
// camera (0.6-0.95 of its open reading on 0.4.x, VRCFT 0.59 through a fit, while the camera reads relaxed open: below
// CAMERA_AGREE_GAP of it) never agrees, so each blink's camera lag (median 44-67 ms over the 2026-10-08 and 10-16
// recordings) adds up over minutes until the eyelid is the camera's, and blinks the camera misses go out open. A
// squint's jumps up last 100-150 ms, and its eyelid is raised to the camera's meanwhile anyway (raised_to_camera).
const CAMERA_DOUBT_CLEAR_OPEN: f64 = 1.0;
// SteamOS 0.4.x's eye tracker often reads an open eye well below its open reading (1.000 on 0.4.3): 0.6-0.95, mostly
// while looking down, at times for seconds straight ahead (mostly the right eye; 2026-10-07 23:23 and 10-08 20:47,
// the camera seeing the eye open throughout). Through a fit that open at 1.000 and LID_FIT_CLOSED_MARGIN, a reading
// of 0.85 went out as VRCFT 0.59, and the avatar looked drowsy. So:
// - With the eye camera's eyelid for that eye (see raised_to_camera): an eyelid the eye server reads open but below
//   relaxed open (from the doubt line up) goes out no lower than the camera's, up to relaxed open. Only ever raised,
//   so a squint the camera sees, a blink (below the doubt line) and a wink stay the eye server's.
// - Without it (see snapped_open): an eyelid at or above --lid-open-snap (lid_open_snap, VRCFT) eases smoothly up to
//   relaxed open, which it reaches LID_OPEN_SNAP_RAMP of the way from there. A fitted eye's eyelid is a straight line
//   in its reading, so with the ramp ending halfway this is exactly the zone this started as, from 0.80 to 0.90 of the
//   eye's open reading, wherever it starts. The default, 0.53, is where 0.80 lands through a fit that reads 1.000 open
//   and 0.00-0.05 shut (0.536-0.525; the author's two eyes); an eye without a fit at the default lid marks lands at
//   0.51. A squint mostly reads lower than 0.8 there; the cost is a squint the eye tracker reads at 0.80-0.90, which
//   goes out more open. A fitted eye's scale (a fine-tune after the fit) applies after it, so an eye scaled to 0.9
//   still goes out 10% less open (see snapped_lids); for an eye without a fit the scale is the mapping itself (the
//   calibration), so it comes first.
// - Without it, too (see fits_at): further than LID_DOWN_FROM_DEG down, a fitted eye's expected open reading carries
//   on falling by LID_DOWN_PER_DEG a degree (no lower than half its straight-ahead reading, as expected_open), where
//   it used to hold at the reading measured 15° down. Looking 24° down an open eye read about 0.82 there and went
//   out half closed. Both numbers come from the author's two recordings (2026-10-07 23:23 and 10-08 20:47).
const LID_OPEN_SNAP_RAMP: f32 = 0.5;
const LID_DOWN_FROM_DEG: f32 = 17.0;
const LID_DOWN_PER_DEG: f32 = 0.02;
// An eye the eye server reads at SATURATED_READING or more says no more than "open": on SteamOS 0.4.3 a relaxed open
// eye already reads 1.000 (99.3% of the samples on 2026-10-07 23:23, 16 minutes in VRChat). An eye held half closed
// (the camera at 0.3-0.5, sent about 0.45) went out 0.72-0.75 for the 2-3 samples its reading jumped to 1.000, and
// back, many times there; the 3-sample median lets such jumps through. So while the camera's values for that eye are
// used and the camera sees it clearly narrowed, a fresh jump there is lowered to the camera's eyelid (see
// Smoother::check_lids and lowered_at_ceiling); everything after (the floor, the widen sustain, the filter, the blinks)
// goes on from there as usual. Only lowered, and only so far:
// - Along a ramp of readings from CEILING_FROM, not at 1.000 alone: an open eye's reading dips to 0.90-0.99 now and
//   then (8.6% of the samples there, 70.7% at 1.000), and switching at 1.000 jumped the eyelid back up at each dip.
// - Only while the camera's eyelid is below CEILING_NARROWED.1, all the way from CEILING_NARROWED.0 down: the camera
//   reads a relaxed eye between about 0.6 and 0.8 (p10 0.66, median 0.75 there), and following it for every reading
//   at 1.000 sent an open eye below VRCFT 0.7 in 31% / 32% of the samples (left / right) instead of 17% / 22%.
// - Only for the first CEILING_JUMP.0 of a stretch near the ceiling, none after CEILING_JUMP.1: the jumps last 2-3
//   samples, while an eye that reads 1.000 for long is open (looking down, the camera sees its eyelid lower: limited
//   by the camera alone, VRCFT 0.7 or less went to 24% / 29% and "closing while looking down" from 291 to 346).
// Replayed with all three: eyelids that jumped up by 0.12 or more and came back within 0.1 s, 84 / 96 -> 68 / 42; VRCFT
// 0.7 or less 18.9% / 23.8% (most of what is added is within 0.3 s of a blink, where the reading jumps to 1.000 as the
// eye starts closing and the camera already sees it closing); closing while looking down 303.
const CEILING_FROM: f32 = 0.9;
const CEILING_NARROWED: (f32, f32) = (0.6, 0.7);
const CEILING_JUMP: (f64, f64) = (0.1, 0.2);
// The camera's widening fades in over its first CAMERA_WIDEN_FADE above relaxed open, and where the eye server reads
// the eye lower, over VALVE_WIDEN_FADE above WIDEN_RESET_BELOW (see camera_widen_share). The camera's eyelid wobbles
// around relaxed open (0.750 <-> 0.773 at a frame), and with an on/off switch an eye the eye server read at VRCFT 0.6
// went out 0.60 <-> 0.74 with it (2026-10-07 23:23, 438 s). Replayed, that second's eyelid movement went from 0.99 to
// 0.61 and another's (461 s) from 0.50 to 0.22, with no more of the eyelids at VRCFT 0.7 or less (17.2% / 22.6%) and
// the flicker while open 0.0049 (0.0050 before).
const CAMERA_WIDEN_FADE: f32 = 0.05;
// An eye's camera eyelid that stops coming (stale for a few frames, the pupil lost for a moment) keeps the eye on the
// rules for eyes with it for up to CAMERA_GAP_HOLD, with the eye server's eyelid still raised to the camera's last one
// (raised_to_camera; never lowered, closed or widened by it, since the camera often drops out just as the eye
// narrows; but an eye already on the camera's eyelid keeps that last one, closed or widened too, see
// Smoother::check_lids), before the eye goes over to the rules for eyes without it (the nearly open easing, the far-down slope);
// and one that comes back after that is taken once it has kept coming for as long. Switching at once stepped an eye
// the eye server reads low between the camera's raise and the eased eyelid at every such gap. The same length as
// CAMERA_AGREE_HOLD, for the same reason: the camera's values come and go for 100-150 ms at a time.
const CAMERA_GAP_HOLD: f64 = 0.2;
// An eye whose camera clearly sees its pupil is open, whatever the eye server reads, and for a gaze capture that is
// enough (see PupilSeen): it needs no baseline for the wear, which the camera's eyelid waits for (Live::lids_usable).
// eyecam-rec learns that baseline about 35 s after the headset goes on, once both eyes have one; in issue 43's second
// recording it took 74 s (the other eye's pupil was hard to find early), and all that time the eye server read the
// open left eye 0.000 and no re-center could go through. Clearly seen is not closed and a confidence above
// CAMERA_PUPIL_SEEN (or above CAMERA_PUPIL_SEEN_WARMUP up to CAMERA_WARMUP_CAP while the wear has no baseline).
// eyecam-rec's confidence is half for the pupil (as much of it as was seen; all of it for a closed eye) and a quarter
// for each eyelid line it found, times factors of at most 1 for how settled that eye's own levels are (0.7-1 once
// learnt; 0.3 during its own warm-up, the first 30 s of usable frames, so never above this then): an open eye whose
// pupil it did not find reads 0.5 at most. In the reporter's recording the frame before each "closed" read exactly
// 0.5, the open eye otherwise 0.84-1.0. Not with eyecam-rec's eyelid veto on (off by default), though: a frame whose
// "closed" the veto overturned keeps the confidence of a closed eye, high without a pupil, so above this may not mean
// the pupil was found then.
const CAMERA_PUPIL_SEEN: f32 = 0.5;
// CAMERA_PUPIL_SEEN while the wear has no baseline (Live::baseline), as while an eye is still in its own warm-up
// (eyecam-rec's baseline needs both eyes' levels): eyecam-rec then takes 0.3 for that eye's factor for its levels, so
// its confidence is at most 0.3 x (half the share of the pupil seen + a quarter per eyelid line found), never above
// CAMERA_PUPIL_SEEN, and an eye stuck shut on the eye server never counted by its pupil just when it needed to (issue
// 43: a user's recordings on 0.10.3-beta.1). During the eye's own warm-up, above this takes both eyelid lines and more
// than about two thirds of the pupil seen (0.25-0.30); after it, weaker mixes with the pupil found get there too (no
// eyelid line and half the pupil seen at a factor of 1, for one). Both lines without the pupil read 0.15 during the
// warm-up, and an eye whose pupil size has not settled yet
// (eyecam-rec halves its confidence for its first 10 sizes) 0.15 at most. But an eye whose own warm-up is over reads
// uncapped while the wear still has no baseline (the other eye's warm-up goes on, or no setup was done yet, for the
// whole wear then), so only up to CAMERA_WARMUP_CAP counts by this, and above that CAMERA_PUPIL_SEEN as with a
// baseline. In that window every value takes the pupil found: the factor for the levels is 0.3 during the eye's own
// warm-up and 0.7 (no calibration history) or 1 after it, the eyelid lines give 0, 0.25 or 0.5, halved until the
// pupil size settles, so without the pupil an open eye reads 0.3 x (0-0.5) = 0.15 at most, 0.7 x (0-0.5) =
// 0.0875-0.175 or 0.35, or 1 x (0-0.5) = 0.125-0.25 or 0.5: never above 0.25 and at most 0.3, nor above 0.5. This goes
// by that formula in eyecam's live.rs (EyeEngine::process_open and levels), so the two have to change together.
const CAMERA_PUPIL_SEEN_WARMUP: f32 = 0.25;
// The highest confidence eyecam-rec gives an eye during its own warm-up: 0.3 for the factor for its levels (cal_q in
// EyeEngine::process_open) times at most 1 (see CAMERA_PUPIL_SEEN_WARMUP). Worked out in f64 and sent as f32, it never
// comes out above this.
const CAMERA_WARMUP_CAP: f32 = 0.3;
const VALVE_WIDEN_FADE: f32 = 0.1;
// An eye turned far outward (toward the ear: the left eye looking left, the right eye looking right) takes its pupil
// into the dark temporal side of the eye camera's picture, and eyecam-rec read such an open eye as closed: over eleven
// recordings of 2026-10-08/09 (81 minutes) the left eye went out closed for 231 s in 1114 stretches while the eye
// server read both eyes open, 22 of them 2 s or longer (31 s at most). eyecam-rec no longer does (its EDGE_LOST_PX), but
// as a safety net (an older eyecam-rec, a face that shades differently): while the eye server reads an eye looking more
// than CAMERA_SIDE_DEG to the side, the camera's "closed" for that eye is taken as its last open eyelid, unless the eye
// server read that same eye below CAMERA_SIDE_SHUT within CAMERA_SIDE_SHUT_RECENT (a blink, a wink). Only that eye: on
// 2026-10-09 15:23 the left eye's winks while looking right let the right eye's false close through for 3.3 s when
// either eye counted. Replayed: the left eye 40 s in 538 stretches (0.2 s at most), the right eye 60 s (not looking
// outward, as before), the 15:23 right look's right eye 9.0 -> 0.8 s; blinks sent below 0.3 1814 -> 1817 (left) and
// 1454 -> 1453 (right) of 2094 / 1687, winks the same.
// Inward too: on 2026-10-09 18:34 (the headset worn deeper) the right eye turned 30 degrees inward lost its pupil well
// before the lens-edge band (its last one 27-54 px from it, the lids 0.95-1.26 iris radii apart, as narrow as a closing
// eye's there), and eyecam-rec read it closed for 0.88, 0.33 and 0.52 s while the eye server read both eyes open.
// A blink the eye server reads in the other eye only (it read the eye in question 0.64-0.86 through three blinks on
// 2026-10-09 18:17 while the camera saw it shut for 0.09-0.13 s) still closes: the camera's "closed" goes through while
// it began within CAMERA_SIDE_BLINK_SYNC of the other eye's closing, for at most CAMERA_SIDE_BLINK_MAX from its start,
// and only while the other eye's closing has lasted no longer than that (a wink is longer). See SideCheck.
// Replayed (fourteen recordings, seventeen eye videos): looking inward, false closes 31.0 -> 0.1 s (right) and 2.0 -> 0.1 s
// (left), the videos' 7.3 / 3.3 s -> 0; 18:34's right eye 1.06 / 0.41 / 0.62 -> 0 s; 18:17's three blinks back
// (0.11-0.13 s each). A long false close that starts with the other eye's closing still goes out for its first
// CAMERA_SIDE_BLINK_MAX (15:23: three of 1.1-2.6 s went out for 0.31-0.39 s).
const CAMERA_SIDE_DEG: f32 = 15.0;
const CAMERA_SIDE_SHUT: f32 = 0.5;
const CAMERA_SIDE_SHUT_RECENT: f64 = 0.15;
const CAMERA_SIDE_BLINK_SYNC: f64 = 0.15;
const CAMERA_SIDE_BLINK_MAX: f64 = 0.3;
// Lying down, the eye camera loses an eye's pupil at its search window's temporal edge without the eye looking to the
// side, and eyecam-rec then judges "closed" from a box that sits on skin: it read the right eye of a lying wear
// (2026-10-12 01:01, an hour) as closed for seconds at a time while it was open (84-127 s into it, on and off), and
// the eye went out half-shut or shut all along. The eye server read the eye at 0.65-1.0 through those stretches, and
// its own per-eye (pre-fusion) gaze variance, the larger of x and y as gaze_quality and the replay's covariance line
// read it, was as low as for an open eye: over that hour above 0.01 in 0.6-1.2% of the samples where both read an eye
// open, against 66-72% where the eye server read it closed. The eye server never read an eye that was really closed as
// open for longer than 0.5 s in our recordings (the guided "close" steps read 0.00). So the camera's "closed" for an
// eye is also taken as its last open eyelid (at most relaxed open, as with the side check) once the camera has read it
// closed for longer than CAMERA_CLOSED_DOUBT_S in a row (blinks last 70-400 ms and close as before) while the eye
// server has read it at CAMERA_CLOSED_DOUBT_OPEN or more and its variance for that eye is below
// CAMERA_CLOSED_DOUBT_VARIANCE; not within CAMERA_SIDE_SHUT_RECENT of the eye server reading the eye shut, nor with the
// other eye's blink (blink_with_other), as for the side. See SideCheck.
// - A gap in the camera's values up to CAMERA_GAP_HOLD after its last "closed" doesn't end the stretch: its doubt goes
//   on through the gap and after it (started over, each hiccup of a few frames closed a doubted eye again for
//   CAMERA_CLOSED_DOUBT_S). A longer gap starts a new one.
// - The eye server may read the eye below CAMERA_CLOSED_DOUBT_OPEN in the first CAMERA_CLOSED_DOUBT_BLINK_S of the
//   stretch (the blink it began with: lying down, the camera often loses the pupil as the eye closes and does not find
//   it again once it opens), and CAMERA_CLOSED_DOUBT_S counts from its last such reading there. Any such reading after
//   that keeps the eye closed to the end of the stretch: a drowsy eye whose reading goes up and down around 0.5 is
//   one the camera is likely right about (10-12 01:01: 110 / 176 s of the camera's "closed" with the eye server at 0.5
//   or more were in such stretches, left / right). Counting from the last such reading anywhere instead would have
//   taken 54 / 71 s of that hour as open, much of it in 12-25 s stretches with 8-13 dips.
// - Once the eye is taken as open, the eye server's variance going above the line closes it again only after it has
//   stayed there for CAMERA_CLOSED_DOUBT_UNSURE_S, and the eye opens again once it is back below (for as long as the
//   camera's "closed" goes on): taken as it came, each spike of a sample or two closed the eye for a blink's length
//   (--blink-hold-ms), and at 10-11 00:52 the right eye went below VRCFT 0.3 87 times in those stretches instead of 49.
// Replayed on nine recordings of 2026-10-08 to 10-12 (four lying, five sitting): the camera's "closed" taken as open
// this way (where looking to the side did not already) for 8.4 / 48.0 s (left / right) of 10-12 01:01, 7.2 / 49.3 s of
// 10-11 00:52 and 10.7 / 15.8 s of 10-10 02:31 (an hour each, lying), 0-4.6 s in the others. Where the camera read an
// eye closed for longer than 0.5 s while the eye server read it at 0.5 or more but in its first 0.4 s, the right eye
// went out below VRCFT 0.3 for 49.1 -> 13.6 s, 79.6 -> 48.3 s and 26.6 -> 17.0 s of those three (left 8.8 -> 5.4,
// 12.0 -> 6.8 and 16.1 -> 9.1 s); what is left is mostly each stretch's first 0.5 s. In the stretches without such a
// blink it went below 0.3 45 -> 28, 49 -> 50 and 35 -> 24 times (left 11 -> 10, 14 -> 12, 16 -> 9), and anywhere with
// the eye server at 0.65 or more for 176.2 -> 131.5 s, 237.2 -> 195.3 s and 136.9 -> 122.9 s. Closing while looking
// down 141 / 130 -> 134 / 123, 419 / 411 -> 413 / 403 and 138 / 135 -> 128 / 125 stretches. Both-eye blinks fully
// closed (935 / 954 of 1283 at 10-12 01:01, the same or one more elsewhere) and cross-eye are as before.
const CAMERA_CLOSED_DOUBT_S: f64 = 0.5;
const CAMERA_CLOSED_DOUBT_OPEN: f32 = 0.5;
const CAMERA_CLOSED_DOUBT_VARIANCE: f32 = 0.01;
const CAMERA_CLOSED_DOUBT_BLINK_S: f64 = 0.4;
const CAMERA_CLOSED_DOUBT_UNSURE_S: f64 = 0.25;
// The camera's eyelid wobbles by 0.1-0.4 at 2-3 times a second while the eye is open (the right eye on 2026-10-09 15:23:
// median 0.68, p10-p90 0.32-0.75), and an eyelid raised to it (raised_to_camera) followed every wobble: that eye went out
// between 0.55 and 0.70 for 40 s of 105, trembling. So the eye server's eyelid is raised to the camera's highest over
// the last CAMERA_RAISE_PEAK_S instead (RaisePeak), and to the camera's own one again from the moment the camera sees
// the eye closed or the eye server reads it below CAMERA_RAISE_SHUT, so a blink or wink goes as before. Only the
// raising and the ceiling rule (lowered_at_ceiling goes by the same peak, so one low camera reading no longer makes a
// dip: the left eye on 2026-10-09 16:36, its camera eyelid low, changed by 0.0036 -> 0.0032 a sample while open, and
// 0.0022 -> 0.0019 once eyecam's aperture baseline followed; single-sample dips of the eye server's reading that went
// out at 0.00-0.21 stay at 0.31-0.36): where the camera's eyelid stands for the eye's (CameraOpen, widening) it is the
// camera's own.
// Replayed over eleven recordings and fourteen eye videos: that right eye partly closed (0.25-0.72 while the eye server
// read 0.8 or more) 19.9 -> 12.6 s of 105, its change from sample to sample while open 0.0041 -> 0.0024 (all
// recordings 0.0022 -> 0.0017 for the right eye, 0.0025 -> 0.0020 for the left); blinks and winks the same (1817 ->
// 1815 and 1453 -> 1452 sent below 0.3, from the same sample, p90 22 ms either way). Averaging instead (0.1-0.3 s)
// kept the wobble's low points: 15-50% more time partly closed.
const CAMERA_RAISE_PEAK_S: f64 = 0.3;
const CAMERA_RAISE_SHUT: f32 = 0.5;
// The eye camera's "closed" for one eye (see CloseGate, camera_close_gate): used at once while the other eye's camera
// sees its eye closed too or did within CLOSE_PAIR_S (a blink: in one wearer's recordings the two cameras' flags came
// 10-40 ms apart), or the eye tracker reads the other eye closing (openness below CLOSE_WINK_OPEN: it catches one eye
// of some blinks); in one eye only, once it has lasted CLOSE_WINK_S (a wink). Before that, the camera goes on as seeing
// the eye as it last saw it open. Where the camera found an eye's pupil in only part of the frames (one wearer's right
// eye: 1-2% of the frames), its "closed" fired while the eye was open, Valve reading it open with the pupil tracked: 61
// times in 99 s, median 56 ms; too short for CAMERA_CLOSED_DOUBT_S, and not looking to the side. Winks need no word
// from the eye tracker: on SteamOS 0.4.3 it read winked eyes 0.85-1.00 (6 cued winks of 2 s; the eye cameras saw every
// one, 100% of each, in the winking eye only). Looking down further than CLOSE_DOWN_DEG (the eye tracker's own pitch,
// before the eye fit) the upper lid follows the gaze over the pupil, and both cameras read the eyes closed (in cued
// glances down: 57% of the time below -25 degrees, 6% from -25 to -18, under 0.3% above); there no "closed" of the
// cameras is used unless the eye tracker reads an eye shut (a blink while looking down: openness below
// CLOSE_DOWN_OPEN in either eye). That is lower than CLOSE_WINK_OPEN: looking down, the eye tracker's own eyelid follows
// the gaze too, and on one wearer (2026-10-16 00:47, 61 s) it read the open left eye 0.40-0.55, crossing 0.5 sample by
// sample, so a false "closed" of the right eye's camera went through and back 1.7 times a second (sent 0 <-> 0.73);
// that eye tracker's blinks while looking down reach 0.00-0.04 in at least one eye (the other at times stays 0.6-1.0).
// Both "looking down" and "a blink there" last CLOSE_DOWN_HOLD_S past their last sample, so neither chatters at its
// edge. The gate takes the camera's eyelids as SideCheck leaves them (it goes first, from the camera's own).
const CLOSE_PAIR_S: f64 = 0.15;
const CLOSE_WINK_S: f64 = 0.2;
const CLOSE_WINK_OPEN: f32 = 0.5;
const CLOSE_DOWN_DEG: f32 = 18.0;
const CLOSE_DOWN_OPEN: f32 = 0.25;
const CLOSE_DOWN_HOLD_S: f64 = 0.15;
// Without the user calibration the camera's eyelid is not measured (see CameraSmoother::take) and never takes over a
// closing eye, so a half-closed eye goes out as the eye server reads it. Only an eye the eye server reads shut
// (openness, its own reading, below this) for longer than a blink while the camera sees it not closed still goes out
// on the camera's eyelid (relaxed open plus its widening), as issue 46's left eye (the eye server read it 0.00-0.03
// all along while it was open): its "reads an eye shut" line for the close gate (CLOSE_DOWN_OPEN: its blinks reach
// 0.00-0.04). It is below the default closed mark (--lid-closed 0.30), so such an eye would otherwise go out fully
// closed, and well below the doubt line (VRCFT 0.35, about 0.53 read through the default marks): a half-closed eye
// (0.3-0.6) is never lifted. The cost: a hard squint the eye server reads below it goes out open after the grace.
// It lets go once the eye server's eyelid is above its closed mark (VRCFT above 0); in between (0.25 to the mark) the
// doubt neither grows nor goes, so an eye read shut that wobbles around 0.25 stays open.
const CAMERA_UNMEASURED_SHUT: f32 = CLOSE_DOWN_OPEN;
// The grace for that, longer than CAMERA_DOUBT_GRACE with the user calibration: an eye closing slowly reads below
// 0.25 a while before the camera calls it closed, and opening it then sends it 0 -> 0.75 -> 0. Replayed without the
// user calibration (the developer's six recordings, 19 minutes; and three of issue 43's reporter), at a grace of 0.3 /
// 0.6 / 1 / 1.5 s:
// - Stretches under 1 s with the eye server below 0.25 and the camera (in use) seeing the eye not closed, 346 in the
//   developer's: an eye not out open just before went out at 0.7 or more (a flick) in 19 / 11 / 8 / 5 of them, for
//   4.8 / 2.2 / 0.8 / 0.5 s in all. (Another 20 / 18 / 17 / 16 were an eye already out open going on through a short
//   stretch; starting the doubt over at each "closed" of the camera before the hand-over took 1 s to 7 flicks and
//   0.6 s, so it is not done.)
// - Stuck eyes, the share of such stretches' time out at 0.7 or more, from their start: those of 2 s or more 67.6 /
//   67.2 / 66.5 / 65.5%, issue 43's reporter's left eye 87.6 / 87.3 / 87.0 / 86.5%. Counted only once the eye server
//   has read below 0.25 for 0.3 s (replay_stats' way, the camera's "closed" not splitting a stretch), that eye's is
//   89.1 / 85.6 / 80.4% (0.3 / 0.6 / 1 s): the longer grace costs the start of each stretch.
const CAMERA_UNMEASURED_GRACE: f64 = 1.0;
// The camera's own eyelid goes nearly to 0 in a hard squint (0.00-0.06 with its squint at 1.0 on 2026-10-07), which
// looks closed on an avatar, so an eye the camera sees open is held at --camera-lid-floor (camera_lid_floor) and the
// squint parameter carries the rest; see Smoother::check_lids for when.
// The pupil diameter goes out in cm (VRCFT's PupilDiameter, 0..1).
const PUPIL_MM_PER_UNIT: f32 = 10.0;
// The pupil dilation's bits (pupil_bits) go out only when they change, and all of them again this often, since a
// datagram can be lost.
const PUPIL_BITS_RESEND: Duration = Duration::from_secs(1);
// How often the Steam Link PC is looked up again, to follow reconnects over another network.
const RESOLVE_INTERVAL: Duration = Duration::from_secs(5);
/// The shortest time between two checks of the route to a target that a send failing or working again asks for.
const ROUTE_CHECK_MIN: Duration = Duration::from_secs(1);
// Eyelid auto calibration keeps a decaying histogram of each eye's open readings (0.005 wide bins).
const CAL_BINS: usize = 300;
const CAL_BIN_WIDTH: f32 = 0.005;
// Readings fade with a 10 minute half-life at ~90 Hz, so a short squint barely moves the estimate.
const CAL_HALF_LIFE_SAMPLES: f32 = 90.0 * 600.0;
// Only readings above this fraction of the current estimate count as "open". Higher gates resist
// squints better but ratchet the estimate upward on eyes whose readings spread widely.
const CAL_GATE: f32 = 0.75;
// Skip this long after tracking starts, while the headset is still being put on and adjusted.
const CAL_SETTLE: Duration = Duration::from_secs(20);
// Weight (~10 s of open eyes) before the histogram overrides the saved or default estimate.
const CAL_WARMUP_WEIGHT: f32 = 900.0;
const CAL_SCALE_RANGE: (f32, f32) = (0.75, 1.33);
const CAL_SAVE_INTERVAL: Duration = Duration::from_secs(60);
// A jump in the eye server's sequence larger than this (10 s at 90 a second) is it starting over, not samples missed.
const MAX_MISSED_JUMP: u32 = 900;
// The panel shows the eye data rate in red below this. Held below it for LOW_RATE_LOG_AFTER, it is logged with the
// numbers that tell whether frameeyeosc or the eye tracker was the slow one.
const LOW_TRACKER_RATE: f32 = 60.0;
const LOW_RATE_LOG_AFTER: Duration = Duration::from_secs(10);
// At most one line this often about datagrams dropped because the network could not take them at once.
const DROP_LOG_INTERVAL: Duration = Duration::from_secs(60);

// The start of the shared memory, the same in every version read here. frameeyeosc only touches these fields and the
// sample record: it locks metadata_mutex, waits on and reads sequence, and sets metadata_requested to 1 (the eye
// server publishes a sample only while it is set, and clears it with each one).
#[repr(C)]
struct ShmControl {
    version: u32,
    initialized: u32,
    // The target glibc mutex slot is 48 bytes; host libc may define a smaller type.
    metadata_mutex: [u8; 0x30],
    sequence: u32,
    metadata_requested: u32,
}

// Version 4 (Frame 0.5.0).
#[repr(C)]
struct EyeServerMmap {
    control: ShmControl,
    other_control_fields: [u8; 0x112],
    eye_data: EyeDataMmap,
}

// Version 5 (SteamOS 0.4.3, build 20260930.6234839; the eye server binary of 2026-10-01). Read off the eye server's
// own client and server code (CEyeTrackingMmapClient / CEyeTrackingMmapServer) and checked against the file. The only
// change from version 4 is 5 bytes inserted at 0x152, in front of the sample record, which moves the record (and the
// camera images after it) 5 bytes on; the file grows from 0x4f21a to 0x4f21f bytes. The fields after the control
// block, none of which frameeyeosc touches:
//   0x040  u32       camera images requested (set by a client together with metadata_requested)
//   0x044  mutex     client-to-server mutex (0x30 bytes)
//   0x074  u32       client-to-server sequence (futex)
//   0x078  u32       client-to-server message pending
//   0x07c  8 x 25 B  client-to-server queue, read index at 0x144, write index at 0x148, full flag (u8) at 0x14c
//   0x14d  u8 + f32  a flag and value a client sets (90.0)
//   0x152  u8 + i32  new in version 5: "Track Dominant Eye Only" (VR Settings > General, advanced), on (1) or
//                    off (0), then which eye: 0 left, 1 right, -1 while off. Only read (see dominant_eye)
//   0x157  the sample record (0xebc bytes, laid out as in version 4)
//   0x1013 camera images: three u32 (size), then two 400 x 400 8-bit images at 0x101f and 0x2811f
#[repr(C)]
struct EyeServerMmapV5 {
    control: ShmControl,
    images_requested: u32,
    client_to_server: [u8; 0x10e],
    dominant_eye: [u8; 5],
    eye_data: EyeDataMmap,
}

// The record is packed, so its timestamp and vectors are not naturally aligned.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct EyeDataMmap {
    producer_state: u32,
    sample_flag: u8,
    sample_time: f64,
    // Left, right; after stereo fusion.
    gaze_direction: [[f32; 3]; 2],
    gaze_covariance_diag: [[f32; 3]; 2],
    // Head-relative, -Z forward, in metres.
    fixation_point: [f32; 3],
    pre_fusion_gaze: [[f32; 3]; 2],
    pre_fusion_cov_diag: [[f32; 3]; 2],
    openness: [f32; 2],
    estimate_extra: [f32; 8],
    reserved: [u8; 0xe1b],
}

/// What differs between the shared-memory versions: the file size, where the sample record starts, and where the
/// "Track Dominant Eye Only" setting is (version 5 on).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShmLayout {
    version: u32,
    size: usize,
    eye_data: usize,
    dominant_eye: Option<usize>,
}

const SHM_LAYOUTS: [ShmLayout; 2] = [
    ShmLayout {
        version: 4,
        size: 0x4f21a,
        eye_data: offset_of!(EyeServerMmap, eye_data),
        dominant_eye: None,
    },
    ShmLayout {
        version: 5,
        size: 0x4f21f,
        eye_data: offset_of!(EyeServerMmapV5, eye_data),
        dominant_eye: Some(offset_of!(EyeServerMmapV5, dominant_eye)),
    },
];

const _: () = {
    assert!(offset_of!(ShmControl, metadata_mutex) == 0x08);
    assert!(offset_of!(ShmControl, sequence) == 0x38);
    assert!(offset_of!(ShmControl, metadata_requested) == 0x3c);
    assert!(size_of::<ShmControl>() == 0x40);
    assert!(offset_of!(EyeServerMmap, control) == 0);
    assert!(offset_of!(EyeServerMmap, eye_data) == 0x152);
    assert!(offset_of!(EyeServerMmapV5, control) == 0);
    assert!(offset_of!(EyeServerMmapV5, images_requested) == 0x40);
    assert!(offset_of!(EyeServerMmapV5, client_to_server) == 0x44);
    assert!(offset_of!(EyeServerMmapV5, dominant_eye) == 0x152);
    assert!(offset_of!(EyeServerMmapV5, eye_data) == 0x157);
    assert!(offset_of!(EyeDataMmap, sample_time) == 0x05);
    assert!(offset_of!(EyeDataMmap, gaze_direction) == 0x0d);
    assert!(offset_of!(EyeDataMmap, gaze_covariance_diag) == 0x25);
    assert!(offset_of!(EyeDataMmap, fixation_point) == 0x3d);
    assert!(offset_of!(EyeDataMmap, pre_fusion_gaze) == 0x49);
    assert!(offset_of!(EyeDataMmap, pre_fusion_cov_diag) == 0x61);
    assert!(offset_of!(EyeDataMmap, openness) == 0x79);
    assert!(offset_of!(EyeDataMmap, estimate_extra) == 0x81);
    assert!(size_of::<EyeDataMmap>() == 0xebc);
    assert!(SHM_LAYOUTS[0].version == 4 && SHM_LAYOUTS[0].eye_data == 0x152);
    assert!(SHM_LAYOUTS[1].version == 5 && SHM_LAYOUTS[1].eye_data == 0x157);
    // The record ends where the camera images start (0x100e in version 4, 0x1013 in version 5).
    assert!(size_of::<EyeServerMmap>() <= SHM_LAYOUTS[0].size);
    assert!(size_of::<EyeServerMmapV5>() <= SHM_LAYOUTS[1].size);
    assert!(SHM_LAYOUTS[1].size - SHM_LAYOUTS[0].size == SHM_LAYOUTS[1].eye_data - SHM_LAYOUTS[0].eye_data);
    assert!(size_of::<libc::pthread_mutex_t>() <= 0x30);
    assert!(8 % align_of::<libc::pthread_mutex_t>() == 0);
};

/// The layout of a shared-memory version, or why it can't be read.
fn shm_layout(version: u32) -> Result<ShmLayout, String> {
    SHM_LAYOUTS.iter().copied().find(|layout| layout.version == version).ok_or_else(|| {
        let supported: Vec<String> = SHM_LAYOUTS
            .iter()
            .map(|layout| layout.version.to_string())
            .collect();
        format!(
            "unsupported eye shared-memory version {version}; supported: {}",
            supported.join(", ")
        )
    })
}

#[derive(Parser)]
#[command(about = "Send Steam Frame eye tracking from shared memory over OSC")]
struct Args {
    /// What to send: VRChat avatar parameters, Live Link Face packets for VRCFaceTracking's LiveLink module, or FEO1
    /// packets for VRCFaceTracking's FrameEyeOSC module
    #[arg(long, value_enum, default_value_t = OutputKind::Vrchat)]
    output: OutputKind,
    /// How EyeTrackingActive is sent in VRChat mode and to osc extra outputs: a bool, a float
    /// (1.0 / 0.0; some avatars need it), or not at all
    #[arg(long, value_enum, default_value_t = ActiveType::Bool)]
    eye_tracking_active: ActiveType,
    /// In VRChat mode, also send the avatar parameters SteamVR's Steam Link OSC sends (LeftEyeX, RightEyeLid, ...;
    /// no prefix), for avatars made for it
    #[arg(long)]
    steamlink_params: bool,
    /// In VRChat mode, also send VRChat's own eye tracking input (/tracking/eye/*), which moves the eyes of
    /// avatars without VRCFT parameters
    #[arg(long)]
    native_eyes: bool,
    /// In VRChat mode, also send VRChat's Face Tracking input (/tracking/face/v1): each eye's eyelid, widening and
    /// gaze, the eye camera's squint and pupils and the brows, for avatars set up for VRChat Face Tracking
    #[arg(long)]
    vrc_face_tracking: bool,
    /// Also send the pupil dilation to VRChat as this many bool parameters (PupilDilation1, 2, 4, 8), for avatars
    /// that take it bit-packed; 0 sends only the float
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=4))]
    pupil_bits: u8,
    /// How easily an eye with an eye fit widens: off, low, normal or high (eyes without one use --lid-widen-start
    /// and --lid-wide)
    #[arg(long, value_enum, default_value_t = Widen::Normal)]
    lid_widen: Widen,
    /// Never widen: no eyelid goes out above relaxed open (VRCFT 0.75), whatever the eye camera, --lid-widen or the
    /// lid marks say. Closing and the eye camera's squint are unchanged
    #[arg(long)]
    no_widen: bool,
    /// Raise the avatar's brows as the eyes widen (the eye cameras don't see brows): BrowInnerUp and BrowOuterUp
    /// through VRCFT, VRCFT's v2 brow parameters to VRChat. Also with --no-widen. Brows are never lowered
    #[arg(long)]
    brow_from_widen: bool,
    /// How far --brow-from-widen raises the brows at full widening, 0..1
    #[arg(long, default_value_t = 0.8)]
    brow_strength: f32,
    /// OSC destination as HOST:PORT, or "auto" for the PC that Steam Link is streaming from
    #[arg(long, default_value = "auto")]
    target: String,
    /// OSC port used with --target auto [default: 9000 for vrchat, 11111 for livelink, 11112 for frameeyeosc]
    #[arg(long)]
    port: Option<u16>,
    /// Parameter name prefix; "" or "/" for none
    #[arg(long, default_value = "/FT")]
    prefix: String,
    /// Also send to addresses outside the home network (public ones), for every destination; by default they are
    /// refused
    #[arg(long)]
    no_lan_only: bool,
    /// Also send to another app: FORMAT feo1 (FrameEyeOSC packets) or osc (VRChat's /tracking/eye/CenterVec and
    /// EyesClosedAmount, and VRCFT's v2 avatar parameters under /FT), HOST an IP address, a host name, "main" (the main
    /// output's host) or "auto" (the Steam Link PC). Up to 3 times; replaces config.json's extra_outputs
    #[arg(long, value_name = "FORMAT@HOST:PORT", conflicts_with = "no_extras")]
    extra: Vec<String>,
    /// Send to no other app, whatever config.json's extra_outputs says
    #[arg(long)]
    no_extras: bool,
    /// Send unsmoothed values (everything else, the eyelid remapping and the eye camera's stand-in included, still
    /// applies)
    #[arg(long)]
    raw: bool,
    /// One Euro minimum cutoff in Hz for gaze; lower is steadier at rest
    #[arg(long, default_value_t = 0.3)]
    gaze_min_cutoff: f32,
    /// One Euro beta for gaze; higher follows fast eye movements with less lag
    #[arg(long, default_value_t = 1.5)]
    gaze_beta: f32,
    /// One Euro derivative cutoff in Hz for gaze; lower keeps tracker noise from loosening the filter
    #[arg(long, default_value_t = 0.5)]
    gaze_d_cutoff: f32,
    /// Gaze changes smaller than this (1.0 = 45°) are ignored so the eyes stay put while fixating
    #[arg(long, default_value_t = 0.005)]
    gaze_deadzone: f32,
    /// Hold the gaze while either eye's Frame openness is below this (one eye alone for up to a second; longer, and
    /// the other eye moves the gaze); 0 disables
    #[arg(long, default_value_t = 0.5)]
    gaze_hold_below: f32,
    /// Turn the eyes in a little toward each other (about 2 m away) instead of sending the combined gaze for both eyes;
    /// each keeps its own up / down (the Frame's own per-eye sideways gaze is too unsteady to send)
    #[arg(long)]
    independent_eyes: bool,
    /// With --independent-eyes, how much of each eye's own sideways gaze goes out, 0..1: 0 the eyes turned in as above,
    /// 1 each eye's sideways gaze as the Frame reads it (unsteady); between, that far from one to the other. Eyelids,
    /// smoothing and holding stay as they are
    #[arg(long, default_value_t = 0.0)]
    own_eye_gaze: f32,
    /// Removed in 0.10 (1 was the eyes as up to 0.7.5; they always move as with 2 now). Still taken, and not shown, so
    /// a command line from before starts; 1 is logged (config::V1_REMOVED)
    #[arg(long, hide = true, value_parser = clap::value_parser!(u8).range(1..=2))]
    eye_behavior: Option<u8>,
    /// One Euro minimum cutoff in Hz for eyelids
    #[arg(long, default_value_t = 6.0)]
    lid_min_cutoff: f32,
    /// One Euro beta for eyelids
    #[arg(long, default_value_t = 5.0)]
    lid_beta: f32,
    /// Frame openness at or below this counts as fully closed
    #[arg(long, default_value_t = 0.30)]
    lid_closed: f32,
    /// Frame openness of a relaxed open eye (VRCFT 0.75)
    #[arg(long, default_value_t = 0.80)]
    lid_open: f32,
    /// Frame openness where widening begins; between --lid-open and this the eye stays at VRCFT 0.75
    #[arg(long, default_value_t = 0.92)]
    lid_widen_start: f32,
    /// Frame openness of a fully widened eye (VRCFT 1.0)
    #[arg(long, default_value_t = 1.00)]
    lid_wide: f32,
    /// Fixed multiplier on the left eye's Frame openness; overrides auto calibration for that eye. With an eye
    /// fit, a fine-tune on the fitted openness instead (0.9 = 10% less open)
    #[arg(long)]
    lid_scale_left: Option<f32>,
    /// Fixed multiplier on the right eye's Frame openness; overrides auto calibration for that eye. With an eye
    /// fit, a fine-tune on the fitted openness instead (0.9 = 10% less open)
    #[arg(long)]
    lid_scale_right: Option<f32>,
    /// Turn off learning each eye's relaxed openness (eyes without a fixed scale use 1.0)
    #[arg(long)]
    no_lid_calibration: bool,
    /// Where learned eyelid calibration is kept between runs [default: ~/.config/frameeyeosc/calibration]
    #[arg(long)]
    calibration_file: Option<PathBuf>,
    /// Pull both eyelids toward their average when they differ by less than this (VRCFT units);
    /// larger differences such as winks pass through untouched. 0 disables
    #[arg(long, default_value_t = 0.4)]
    lid_sync: f32,
    /// Ignore an eye's gaze while its covariance is above this; the other eye moves both,
    /// or the gaze is held if both are above. An optional safety net; 0 disables
    #[arg(long, default_value_t = 0.0)]
    gaze_quality_limit: f32,
    /// Keep a closed eyelid fully closed for at least this long, so short blinks reach other players. 0 disables
    #[arg(long, default_value_t = 80.0)]
    blink_hold_ms: f32,
    /// Turn off the 3-sample median that drops one-sample dropouts in gaze and openness
    #[arg(long)]
    no_despike: bool,
    /// Don't use eyecam-rec's eye-camera values (widening and squint from relaxed open up, pupils)
    #[arg(long)]
    no_camera_lids: bool,
    /// Also send eyecam-rec's lower-lid raise (its settings.json lower_lid, a trial) as VRCFT's CheekSquintLeft/Right
    /// and CheekSquint, to VRChat and to osc extra outputs
    #[arg(long)]
    camera_cheek: bool,
    /// In LiveLink mode, don't send the eye camera's pupils straight to VRChat (port 9000 of the target's host)
    #[arg(long)]
    no_pupils_to_vrchat: bool,
    /// Act on every "closed" of the eye camera at once (by default one in one eye only waits until it is a blink or a
    /// wink, and while looking down none is used unless the eye tracker reads an eye shut)
    #[arg(long)]
    no_camera_close_gate: bool,
    /// Don't take the eye camera's "closed" as open where the eye server has read the eye open, and been sure of it,
    /// for longer than a blink (for a headset whose eye server reads winks and shut eyes as open)
    #[arg(long)]
    no_camera_closed_doubt: bool,
    /// Where eyecam-rec's eye-camera values are read from [default: $XDG_RUNTIME_DIR/eyecam/live]
    #[arg(long, value_name = "PATH")]
    eyecam_live: Option<PathBuf>,
    /// The headset's factory eye-camera calibration, for gaze_source "eyeball"; only read [default:
    /// /persist/eyetracking.json]
    #[arg(long, value_name = "FILE")]
    eye_camera_calibration: Option<PathBuf>,
    /// Where gaze_source "eyeball" keeps the maps frameeyeosc fits from the eye fit (a replay only reads it) [default:
    /// ~/.config/frameeyeosc/eyeball_map]
    #[arg(long, value_name = "FILE")]
    eyeball_map: Option<PathBuf>,
    /// Close both eyes when one is closed and the other is below this (VRCFT units); winks pass. 0 disables
    #[arg(long, default_value_t = 0.35)]
    blink_sync_below: f32,
    /// While the eye camera sees an eye open, send its eyelid no lower than this (VRCFT units, 0..0.75), so a hard
    /// squint shows narrowed; blinks and an eye the camera sees closed still close. 0 disables
    #[arg(long, default_value_t = 0.0)]
    camera_lid_floor: f32,
    /// For eyes without the eye camera's eyelid: an eyelid at least this open (VRCFT, 0..0.75) eases smoothly up to
    /// relaxed open (0.75), reached halfway there. 0.75 disables
    #[arg(long, default_value_t = 0.53)]
    lid_open_snap: f32,
    /// The same for eyes with the eye camera's eyelid: a small dip below relaxed open goes out open (VRCFT, 0..0.75).
    /// 0.75 disables
    #[arg(long, default_value_t = 0.63)]
    camera_lid_open_snap: f32,
    /// Gaze that counts as straight ahead, left/right (-0.5..0.5 on the -1..1 scale; 1.0 = 45°)
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    gaze_offset_x: f32,
    /// Gaze that counts as straight ahead, up/down (-0.5..0.5)
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    gaze_offset_y: f32,
    /// How far the gaze goes left and right, from --gaze-offset-x (0.5..2)
    #[arg(long, default_value_t = 1.0)]
    gaze_gain_x: f32,
    /// How far the gaze goes up, from --gaze-offset-y (0.5..2)
    #[arg(long, default_value_t = 1.0)]
    gaze_gain_up: f32,
    /// How far the gaze goes down, from --gaze-offset-y (0.5..2)
    #[arg(long, default_value_t = 1.0)]
    gaze_gain_down: f32,
    /// How far the headset sits tilted, in degrees (-20..20; positive: looking right reads higher). Undone
    /// around the zero point, before the gains
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    gaze_roll_deg: f32,
    /// Hold the sideways gaze when looking more than this many degrees down (fully 10° further down),
    /// where the Frame's x jumps; 0 disables
    #[arg(long, default_value_t = 24.0)]
    gaze_down_hold_x_deg: f32,
    /// The left eye's own sideways zero point for per-eye gaze [default: --gaze-offset-x]
    #[arg(long, allow_negative_numbers = true)]
    gaze_offset_x_left: Option<f32>,
    /// The right eye's own sideways zero point for per-eye gaze [default: --gaze-offset-x]
    #[arg(long, allow_negative_numbers = true)]
    gaze_offset_x_right: Option<f32>,
    /// The left eye's own sideways gain for per-eye gaze [default: --gaze-gain-x]
    #[arg(long)]
    gaze_gain_x_left: Option<f32>,
    /// The right eye's own sideways gain for per-eye gaze [default: --gaze-gain-x]
    #[arg(long)]
    gaze_gain_x_right: Option<f32>,
    /// Your own multiplier on how far the gaze goes left, after the eye fit (0.05..2); the fit never changes it
    #[arg(long, default_value_t = 1.0)]
    gaze_scale_left: f32,
    /// Your own multiplier on how far the gaze goes right, after the eye fit (0.05..2)
    #[arg(long, default_value_t = 1.0)]
    gaze_scale_right: f32,
    /// Your own multiplier on how far the gaze goes up, after the eye fit (0.05..2)
    #[arg(long, default_value_t = 1.0)]
    gaze_scale_up: f32,
    /// Your own multiplier on how far the gaze goes down, after the eye fit (0.05..2)
    #[arg(long, default_value_t = 1.0)]
    gaze_scale_down: f32,
    /// Settings file, re-read while running; options given here win over it
    /// [default: ~/.config/frameeyeosc/config.json]
    #[arg(long)]
    config: Option<PathBuf>,
    /// Write the eye server's raw samples to this CSV file until stopped, instead of sending anything
    #[arg(long, value_name = "FILE", conflicts_with = "replay")]
    record: Option<PathBuf>,
    /// Run a recorded CSV file through the processing and print how the output behaves, instead of sending
    #[arg(long, value_name = "FILE")]
    replay: Option<PathBuf>,
    /// With --replay, also write every processed sample to this CSV file
    #[arg(long, value_name = "FILE", requires = "replay")]
    replay_out: Option<PathBuf>,
    /// With --replay of frames with their glints, start the slip correction from this pupil map file's calibration
    /// (eyeball_map_pupil), for a recording with no eye fit in it
    #[arg(long, value_name = "FILE", requires = "replay")]
    replay_slip_from: Option<PathBuf>,
}

/// One Euro filter: smooths hard while the signal is still and loosens up as it moves fast.
#[derive(Clone, Copy)]
struct OneEuro {
    min_cutoff: f32,
    beta: f32,
    d_cutoff: f32,
    value: Option<f32>,
    velocity: f32,
}

impl OneEuro {
    fn new(min_cutoff: f32, beta: f32, d_cutoff: f32) -> Self {
        Self {
            min_cutoff,
            beta,
            d_cutoff,
            value: None,
            velocity: 0.0,
        }
    }

    fn alpha(cutoff: f32, dt: f32) -> f32 {
        let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
        1.0 / (1.0 + tau / dt)
    }

    fn filter(&mut self, x: f32, dt: f32) -> f32 {
        let Some(prev) = self.value else {
            self.value = Some(x);
            return x;
        };
        self.velocity += Self::alpha(self.d_cutoff, dt) * ((x - prev) / dt - self.velocity);
        let cutoff = self.min_cutoff + self.beta * self.velocity.abs();
        let y = prev + Self::alpha(cutoff, dt) * (x - prev);
        self.value = Some(y);
        y
    }

    fn reset(&mut self) {
        self.value = None;
        self.velocity = 0.0;
    }
}

/// Backlash deadzone: the output only moves once the input drifts more than `width` away,
/// which pins the eyes during fixation without adding delay to large movements.
#[derive(Clone, Copy)]
struct Deadzone {
    width: f32,
    value: Option<f32>,
}

impl Deadzone {
    fn new(width: f32) -> Self {
        Self { width, value: None }
    }

    fn apply(&mut self, x: f32) -> f32 {
        let y = self
            .value
            .map_or(x, |held| held.clamp(x - self.width, x + self.width));
        self.value = Some(y);
        y
    }

    fn reset(&mut self) {
        self.value = None;
    }
}

/// Per eye: since when its eyelid has been above relaxed open, and when it last was (see Smoother::sustain_widen).
#[derive(Clone, Copy)]
struct WidenSustain {
    since: [Option<f64>; 2],
    last: [f64; 2],
}

impl Default for WidenSustain {
    fn default() -> Self {
        Self { since: [None; 2], last: [f64::NEG_INFINITY; 2] }
    }
}

impl WidenSustain {
    /// The eyelids at `time` with widening held back until it lasts (see Smoother::sustain_widen).
    fn step(&mut self, time: f64, lids: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|eye| {
            let lid = lids[eye];
            if lid > LID_RELAXED {
                self.since[eye].get_or_insert(time);
                self.last[eye] = time;
            } else if lid < WIDEN_RESET_BELOW || time - self.last[eye] > WIDEN_RELEASE {
                self.since[eye] = None;
            }
            match self.since[eye] {
                Some(since) if time - since >= WIDEN_SUSTAIN => lid,
                _ => lid.min(LID_RELAXED),
            }
        })
    }
}

/// How far a brow goes up (0..strength) for a VRCFT eyelid: not at all up to BROW_FROM_WIDE of widening
/// (livelink::wide: 0 at relaxed open, 1 fully widened), then evenly up to `strength` at full widening. NaN for a NaN
/// eyelid (BrowRaise keeps the last value then).
fn brow_raise(lid: f32, strength: f32) -> f32 {
    ((livelink::wide(lid) - BROW_FROM_WIDE) / (1.0 - BROW_FROM_WIDE)).clamp(0.0, 1.0) * strength
}

/// The brows raised with widening (brow_from_widen): the eye cameras can't see brows, so when an eye widens its brow
/// goes up (brow_raise), and never below where it rests. Fed the eyelids before `widen` caps them, so with widening off the brows still
/// rise. The eyelids go through lid_sync like the sent ones, and a widen sustain of their own: a brow rises only for a
/// widening that has lasted WIDEN_SUSTAIN, and meanwhile stays where it is (so a brief jump in openness around a blink
/// moves no brow, and a widened eye reopening after a blink keeps its brow up). It comes down only once its eyelid has
/// been at or below relaxed open, and not closing, for BROW_FALL_DELAY (so neither closing nor reopening for a blink
/// lowers it). The brows follow with a one-pole filter (BROW_SMOOTH_S). An eye that is closing or closed keeps its
/// brow where it was; while only one eye is (a wink), its brow follows the open eye's.
struct BrowRaise {
    sustain: WidenSustain,
    // Per eye: since when its eyelid has been at or below relaxed open without closing.
    below_since: [Option<f64>; 2],
    // Each brow as last sent (0 at first, so the brows rise from where they rest).
    value: [f32; 2],
}

impl Default for BrowRaise {
    fn default() -> Self {
        Self { sustain: WidenSustain::default(), below_since: [None; 2], value: [0.0; 2] }
    }
}

impl BrowRaise {
    /// The brows for one sample at `time`, from the eyelids before the `widen` cap (`lids`), with the eyes that are
    /// closing or closed (`closed`). `dt` is the time since the last sample; with `smooth` false (--raw) each brow goes
    /// to where it is heading at once, without the one-pole filter (the widen sustain and the fall delay, which read the
    /// eyes, stay). Always finite and within 0..1.
    fn step(&mut self, time: f64, dt: f32, smooth: bool, lids: [f32; 2], closed: [bool; 2], settings: &Settings) -> [f32; 2] {
        let lids = sync_lids(lids, settings.lid_sync);
        let sustained = self.sustain.step(time, lids);
        let mut value = self.value;
        for eye in 0..2 {
            let lid = lids[eye];
            // Closing or closed, or an eyelid that is not a number: the brow stays
            if closed[eye] || !lid.is_finite() {
                self.below_since[eye] = None;
                continue;
            }
            if lid > LID_RELAXED {
                self.below_since[eye] = None;
                // A widening that hasn't lasted yet
                if sustained[eye] <= LID_RELAXED {
                    continue;
                }
            } else {
                let since = *self.below_since[eye].get_or_insert(time);
                if time - since < BROW_FALL_DELAY {
                    continue;
                }
            }
            let last = value[eye];
            let target = brow_raise(sustained[eye], settings.brow_strength);
            let target = if target.is_finite() { target } else { last };
            value[eye] = if smooth {
                last + (target - last) * (1.0 - (-dt.max(0.0) / BROW_SMOOTH_S).exp())
            } else {
                target
            };
        }
        // A wink: the closed eye's brow is the open eye's
        for eye in 0..2 {
            if closed[eye] && !closed[1 - eye] {
                value[eye] = value[1 - eye];
            }
        }
        let value = value.map(|brow| if brow.is_finite() { brow.clamp(0.0, 1.0) } else { 0.0 });
        self.value = value;
        value
    }
}

/// The brows for a sample (see BrowRaise), or None with brow_from_widen off, which also starts them over at rest.
/// `before_cap`: the eyelids before the `widen` cap; `sent`: the eyelids as sent; `mapped`: the eye server's corrected
/// ones, by which an eye is closing (below doubt_line, as for Smoother::check_lids).
fn brows_for(
    settings: &Settings,
    smoother: &mut Smoother,
    time: f64,
    dt: f32,
    smooth: bool,
    before_cap: [f32; 2],
    sent: [f32; 2],
    mapped: [f32; 2],
) -> Option<[f32; 2]> {
    if !settings.brow_from_widen {
        smoother.brows = BrowRaise::default();
        return None;
    }
    let line = doubt_line(settings);
    let closed = [0, 1].map(|eye| sent[eye] <= 0.0 || mapped[eye] < line);
    Some(smoother.brows.step(time, dt, smooth, before_cap, closed, settings))
}

/// Filters for the six gaze values and two eyelids, clocked by the eye server's sample time.
struct Smoother {
    gaze: [OneEuro; 6],
    deadzones: [Deadzone; 6],
    lids: [OneEuro; 2],
    // The previous two samples' gaze angles and openness, for the 3-sample median.
    recent: [Option<[f32; 8]>; 2],
    // Sample time until which each eyelid is kept fully closed, and whether it went out closed last time.
    shut_until: [f64; 2],
    was_shut: [bool; 2],
    last_time: Option<f64>,
    // Left, right and combined gaze as last sent, to hold while the gaze is unreliable.
    last_gaze: [Option<[f32; 2]>; 3],
    // The last combined gaze before smoothing that was not held (Sample::measure_gaze), the same with smoothing on or
    // off.
    measure_held: Option<[f32; 2]>,
    // The same for all six (Sample::source_gaze), before the cross-eye share is added.
    source_held: Option<[f32; 6]>,
    // The up/down gaze the eyelid fit last used, kept while the gaze is held.
    lid_vertical: Option<f32>,
    // How long each eye has been read alone below --gaze-hold-below (see ONE_EYE_HOLD_MAX_S).
    one_eye_low: OneEyeLow,
    // Per eye: whether its eyelid was the camera's last sample because the camera saw it open while the eye server
    // read it closing (LidFrom::CameraOpen), and had been since longer than ONE_EYE_HOLD_MAX_S. Such an eye doesn't
    // hold the gaze (shut_for_gaze).
    seen_open: [bool; 2],
    // Left, right and combined raw x from the last sample above --gaze-down-hold-x-deg.
    down_hold_x: Option<[f32; 3]>,
    // Per eye: since when its eyelid has been above relaxed open (see sustain_widen), and when it last was.
    widen_sustain: WidenSustain,
    // Per eye: the widening (how far above relaxed open) as it goes out after WIDEN_SMOOTH_S (see smooth_widen).
    widen_smooth: [f32; 2],
    // Whether the openness is saturated, so nothing above relaxed open is widening. Not reset with the filters: it
    // belongs to the eye tracker, not to one stretch of tracking.
    saturation: Saturation,
    // The eye camera's squint and pupils, smoothed.
    camera: CameraSmoother,
    // Whether intentional cross-eye is let through, and how far.
    cross_eye: CrossEye,
    // Per eye: how the eye server's eyelid and the camera's have agreed lately (see check_lids).
    lid_doubt: [LidDoubt; 2],
    // Per eye: since when the eye server's reading has been near the ceiling (see check_lids).
    ceiling_since: [Option<f64>; 2],
    // Per eye: the camera's eyelid held through short gaps (see CAMERA_GAP_HOLD).
    camera_gap: [CameraGap; 2],
    // The camera's "closed" doubted while looking to the side (see CAMERA_SIDE_DEG), or while the eye server reads the
    // eye open and is sure of it (see CAMERA_CLOSED_DOUBT_S).
    side: SideCheck,
    // The camera's eyelid the eye server's is raised to (see CAMERA_RAISE_PEAK_S).
    raise_peak: RaisePeak,
    // The camera's "closed" in one eye held back until it is a blink or a wink (see CLOSE_PAIR_S).
    close_gate: CloseGate,
    // The brows raised with widening (brow_from_widen).
    brows: BrowRaise,
    // Per eye: seen open by its pupil alone, for a gaze capture (see PupilSeen).
    pupil_seen: [PupilSeen; 2],
    // The gaze from the pupils (gaze_source "pupil" with a map; see pupil.rs).
    pupil: pupil::PupilGaze,
    // The headset's slip taken out of the pupil pairs first (pupil_slip_correction; and for the gaze guard's witness)
    slip: pupil_slip::SlipCorrection,
    // Valve's gaze guarded by the pupils (gaze_guard; see gaze_guard.rs). Not reset with the filters over a short gap:
    // what it absorbed belongs to Valve's self-calibration of this wear; zeroed when the eye tracking stops (on_lost).
    guard: gaze_guard::GazeGuard,
    // Valve's combined gaze without the guard's offset, held like measure_held (the panel's checks score it as Valve's)
    guard_measure_held: Option<[f32; 2]>,
    // The eyeball filters and their maps (gaze_source "eyeball"; see eyeball.rs). Not reset with the filters over a
    // gap: the eyes' centres are what they follow, through a gap in the eye server's samples too (each frame's time
    // step is capped); started over when the source is left or the clock goes back.
    eyeball: eyeball::EyeballGaze,
}

impl Smoother {
    fn new(settings: &Settings) -> Self {
        Self {
            gaze: [OneEuro::new(settings.gaze_min_cutoff, settings.gaze_beta, settings.gaze_d_cutoff); 6],
            deadzones: [Deadzone::new(settings.gaze_deadzone); 6],
            lids: [OneEuro::new(settings.lid_min_cutoff, settings.lid_beta, LID_D_CUTOFF); 2],
            recent: [None; 2],
            shut_until: [f64::NEG_INFINITY; 2],
            was_shut: [false; 2],
            last_time: None,
            last_gaze: [None; 3],
            measure_held: None,
            source_held: None,
            lid_vertical: None,
            one_eye_low: OneEyeLow::default(),
            seen_open: [false; 2],
            down_hold_x: None,
            widen_sustain: WidenSustain::default(),
            widen_smooth: [0.0; 2],
            saturation: Saturation::default(),
            camera: CameraSmoother::default(),
            cross_eye: CrossEye::default(),
            lid_doubt: [LidDoubt::default(); 2],
            ceiling_since: [None; 2],
            camera_gap: [CameraGap::default(); 2],
            side: SideCheck::default(),
            raise_peak: RaisePeak::default(),
            close_gate: CloseGate::default(),
            brows: BrowRaise::default(),
            pupil_seen: [PupilSeen::default(); 2],
            pupil: pupil::PupilGaze::default(),
            slip: pupil_slip::SlipCorrection::default(),
            guard: gaze_guard::GazeGuard::default(),
            guard_measure_held: None,
            eyeball: eyeball::EyeballGaze::default(),
        }
    }

    /// Take new filter parameters without dropping the filters' state, so the output does not jump.
    fn configure(&mut self, settings: &Settings) {
        for filter in &mut self.gaze {
            filter.min_cutoff = settings.gaze_min_cutoff;
            filter.beta = settings.gaze_beta;
            filter.d_cutoff = settings.gaze_d_cutoff;
        }
        for filter in &mut self.lids {
            filter.min_cutoff = settings.lid_min_cutoff;
            filter.beta = settings.lid_beta;
        }
        for deadzone in &mut self.deadzones {
            deadzone.width = settings.gaze_deadzone;
        }
    }

    /// Smoothing turned back on (--raw off): the gaze and eyelid filters, the deadzones and despike start over from the
    /// next sample, instead of from where they were left when it went off (the eyelid filter's last value can be one
    /// the blink hold wrote meanwhile). Everything that reads the eyes ran all along and goes on as it is.
    fn restart_smoothing(&mut self) {
        self.gaze.iter_mut().chain(&mut self.lids).for_each(OneEuro::reset);
        self.deadzones.iter_mut().for_each(Deadzone::reset);
        self.recent = [None; 2];
    }

    /// Move the clock to `time` and return the time since the previous sample; a gap starts the filters over.
    fn advance(&mut self, time: f64) -> f32 {
        let dt = match self.last_time {
            Some(last) if time > last && time - last < MAX_GAP => (time - last) as f32,
            Some(last) if time <= last => NOMINAL_DT,
            _ => {
                // The brows start over from where they were sent, not from rest: they ease down (or stay up)
                // through BrowRaise as usual instead of dropping in one sample. (Lost eye data resets them fully: the
                // brows went out at 0 then.)
                let brows = self.brows.value;
                self.reset();
                self.brows.value = brows;
                NOMINAL_DT
            }
        };
        // Set after the match: reset() clears last_time, and every later sample would reset again.
        self.last_time = Some(time);
        dt
    }

    /// Median of this sample and the previous two: a one-sample dropout disappears, and everything
    /// else comes out one sample (~11 ms) later.
    fn despike(&mut self, values: [f32; 8]) -> [f32; 8] {
        let median = match self.recent {
            [Some(older), Some(old)] => std::array::from_fn(|i| median3(older[i], old[i], values[i])),
            _ => values,
        };
        self.recent = [self.recent[1], Some(values)];
        median
    }

    /// `hold` keeps the left, right and combined gaze as last sent while it is unreliable: when the eyes
    /// are mostly shut, where the Frame's gaze jumps around, or when its covariance says so.
    /// --raw's part of filter: the gaze held where `hold` says (the last gaze sent), and nothing else.
    fn hold_gaze(&mut self, gaze: &mut [f32; 6], hold: [bool; 3]) {
        for (pair, held) in hold.into_iter().enumerate() {
            let values = &mut gaze[2 * pair..2 * pair + 2];
            match self.last_gaze[pair] {
                Some(last) if held => values.copy_from_slice(&last),
                _ => self.last_gaze[pair] = Some([values[0], values[1]]),
            }
        }
    }

    fn filter(&mut self, dt: f32, gaze: &mut [f32; 6], lids: &mut [f32; 2], hold: [bool; 3]) {
        for (pair, held) in hold.into_iter().enumerate() {
            let values = &mut gaze[2 * pair..2 * pair + 2];
            match self.last_gaze[pair] {
                Some(last) if held => values.copy_from_slice(&last),
                _ => {
                    for (index, value) in (2 * pair..).zip(values.iter_mut()) {
                        *value = self.deadzones[index].apply(self.gaze[index].filter(*value, dt));
                    }
                    self.last_gaze[pair] = Some([values[0], values[1]]);
                }
            }
        }
        for (value, filter) in lids.iter_mut().zip(&mut self.lids) {
            *value = filter.filter(*value, dt);
        }
    }

    /// Which eyelids go out fully closed: `closed` ones (at or past --lid-closed), and both when one is
    /// closed and the other nearly so. Once an eye goes out closed it stays so for at least
    /// --blink-hold-ms, so a 30 ms blink is sent as 80 ms and a 200 ms one as 200 ms. Their filters
    /// restart from closed, so the eye opens smoothly afterwards.
    fn hold_shut(&mut self, time: f64, closed: [bool; 2], lids: [f32; 2], settings: &Settings) -> [bool; 2] {
        let hold = f64::from(settings.blink_hold_ms) / 1000.0;
        let held = [0, 1].map(|eye| closed[eye] || time < self.shut_until[eye]);
        let shut = sync_blinks(held, lids, settings.blink_sync_below);
        for (eye, shut) in shut.into_iter().enumerate() {
            if shut && !self.was_shut[eye] {
                self.shut_until[eye] = time + hold;
            }
            if shut {
                self.lids[eye].value = Some(0.0);
            }
        }
        self.was_shut = shut;
        shut
    }

    fn reset(&mut self) {
        self.gaze.iter_mut().chain(&mut self.lids).for_each(OneEuro::reset);
        self.deadzones.iter_mut().for_each(Deadzone::reset);
        self.recent = [None; 2];
        self.shut_until = [f64::NEG_INFINITY; 2];
        self.was_shut = [false; 2];
        self.last_time = None;
        self.last_gaze = [None; 3];
        self.measure_held = None;
        self.source_held = None;
        self.guard_measure_held = None;
        self.lid_vertical = None;
        self.one_eye_low = OneEyeLow::default();
        self.seen_open = [false; 2];
        self.down_hold_x = None;
        self.widen_sustain = WidenSustain::default();
        self.widen_smooth = [0.0; 2];
        self.camera = CameraSmoother::default();
        self.cross_eye.restart();
        self.lid_doubt = [LidDoubt::default(); 2];
        self.ceiling_since = [None; 2];
        self.camera_gap = [CameraGap::default(); 2];
        self.side = SideCheck::default();
        self.raise_peak = RaisePeak::default();
        self.close_gate = CloseGate::default();
        self.brows = BrowRaise::default();
        self.pupil_seen = [PupilSeen::default(); 2];
        self.pupil.reset();
    }

    /// The camera's eyelids with a "closed" in one eye that is not yet a blink or a wink held back (see CloseGate), and
    /// which eyes that held back; as they are with camera_close_gate off.
    fn gate_closed(
        &mut self,
        settings: &Settings,
        data: &EyeData,
        lids: [Option<CameraLid>; 2],
    ) -> ([Option<CameraLid>; 2], [bool; 2]) {
        if settings.camera_close_gate {
            let pitch = gaze_angles(data.fixation_point)[1] * 45.0;
            self.close_gate.check(data.sample_time, lids, data.openness, pitch)
        } else {
            (lids, [false; 2])
        }
    }

    /// Each eye's camera eyelid at `time` with its short gaps bridged, and the one held through a gap (see
    /// CAMERA_GAP_HOLD, CameraGap::steady).
    fn steady_camera(
        &mut self,
        time: f64,
        read: [Option<CameraLid>; 2],
    ) -> ([Option<CameraLid>; 2], [Option<CameraLid>; 2]) {
        let steady: [(Option<CameraLid>, Option<CameraLid>); 2] =
            std::array::from_fn(|eye| self.camera_gap[eye].steady(time, read[eye]));
        (steady.map(|(lid, _)| lid), steady.map(|(_, held)| held))
    }

    /// Which eyes count as open for a gaze capture because the eye camera clearly sees their pupils while the eye server
    /// reads them below the capture's open floor (see PupilSeen), from the camera's values as read for `data` (`camera`,
    /// while `camera_lids` is on; none without them).
    fn pupil_open(&mut self, settings: &Settings, data: &EyeData, camera: Option<&Live>) -> [bool; 2] {
        let camera = camera.filter(|_| settings.camera_lids);
        std::array::from_fn(|eye| {
            let fresh = camera.filter(|live| live.fresh[eye]);
            let seen = fresh.map(|live| {
                let confidence = live.eyes[eye].confidence;
                let warm_up =
                    !live.baseline() && CAMERA_PUPIL_SEEN_WARMUP < confidence && confidence <= CAMERA_WARMUP_CAP;
                !live.eyes[eye].closed && (confidence > CAMERA_PUPIL_SEEN || warm_up)
            });
            let frame = fresh.map_or(0.0, |live| live.frame_ns[eye] as f64 / 1e9);
            let low = data.openness[eye] < capture::OPEN_FLOOR;
            let grace = CAMERA_DOUBT_GRACE.max(CAMERA_DOUBT_FRAMES * frame);
            self.pupil_seen[eye].step(data.sample_time, seen, low, grace)
        })
    }

    /// The eye server's VRCFT eyelids (`mapped`) corrected by the eye camera's (`camera`, per eye while it may be used),
    /// and where each came from. An eye the camera sees closed is closed (the eye server misses one eye of many
    /// blinks). An eye the eye server has read closing (below CAMERA_DOUBT_BELOW or --blink-sync-below) while the camera
    /// saw it open, and more open than that, for longer than a blink (CAMERA_DOUBT_GRACE, at least CAMERA_DOUBT_FRAMES
    /// of the camera's frames, added up) takes the camera's eyelid, until the two have agreed for CAMERA_AGREE_HOLD or
    /// the eye server has read it open for CAMERA_DOUBT_CLEAR_OPEN. Before that the eye
    /// server's stands, so a blink the camera catches late (or not at all) still closes the eye, and the blink sync
    /// still closes an eye the eye server caught in one eye only. An eye without the camera's values is the eye
    /// server's, as before, and starts over; but through a short gap in them (`held`, the camera's last eyelid, see
    /// CameraGap::steady) the doubt goes on where it was, and an eye on the camera's eyelid keeps that last one: issue
    /// 46's left eye, which the eye server read shut all along, went out closed while single stale samples started the
    /// doubt over before it got to CAMERA_DOUBT_GRACE. Whichever it is, an eye the camera sees open goes no lower than
    /// --camera-lid-floor, except while the eye server reads it closing within the grace period (a blink); the third
    /// value says which eyes the floor holds. An eye the eye server has just read jumping to the ceiling (`ceiling`, its
    /// ceiling_share; for CEILING_JUMP) is lowered toward the camera's eyelid where that is clearly narrowed (see
    /// lowered_at_ceiling); the agreeing above goes by the eye server's reading all the same, so a jump to 1.000 during
    /// a squint counts as before. Otherwise an eye the eye server reads open but below relaxed open goes no lower than
    /// the camera's eyelid (see raised_to_camera). Both go by `raise_to` where given (RaisePeak).
    fn check_lids(
        &mut self,
        time: f64,
        dt: f32,
        mapped: [f32; 2],
        openness: [f32; 2],
        ceiling: [f32; 2],
        camera: [Option<CameraLid>; 2],
        held: [Option<CameraLid>; 2],
        raise_to: [Option<f32>; 2],
        settings: &Settings,
    ) -> ([f32; 2], [LidFrom; 2], [bool; 2]) {
        let line = doubt_line(settings);
        let floor = settings.camera_lid_floor;
        let mut from = [LidFrom::EyeServer; 2];
        let mut floored = [false; 2];
        let lids = std::array::from_fn(|eye| {
            let valve = mapped[eye];
            // How fresh a jump to the ceiling is: all of it for CEILING_JUMP.0, none from CEILING_JUMP.1
            let since = if ceiling[eye] > 0.0 {
                *self.ceiling_since[eye].get_or_insert(time)
            } else {
                self.ceiling_since[eye] = None;
                time
            };
            let (fresh, stale) = CEILING_JUMP;
            let jump = 1.0 - ((time - since - fresh) / (stale - fresh)).clamp(0.0, 1.0) as f32;
            let state = &mut self.lid_doubt[eye];
            let Some(camera) = camera[eye] else {
                match held[eye] {
                    // Closed as the camera last saw it, the way it is closed while the camera's values come
                    Some(lid) if state.camera && lid.closed => {
                        from[eye] = if valve > 0.0 { LidFrom::CameraClosed } else { LidFrom::EyeServer };
                        return 0.0;
                    }
                    Some(lid) if state.camera => {
                        from[eye] = LidFrom::CameraOpen;
                        floored[eye] = floor > 0.0;
                        let lid = if floored[eye] { lid.lid.max(floor) } else { lid.lid };
                        // (a closing eye the camera last read no more open: the eye server's, as below)
                        return if valve < line && lid <= valve { valve } else { lid };
                    }
                    Some(_) => {}
                    None => *state = LidDoubt::default(),
                }
                return valve;
            };
            let closing = valve < line;
            // Not measured (see CameraSmoother::take): closed where the camera sees it closed, the eye server's
            // otherwise, but for an eye the eye server reads shut (below CAMERA_UNMEASURED_SHUT) for longer than a
            // blink while the camera sees it not closed: that one takes the camera's eyelid, through the camera's own
            // blinks, until the two agree on closed for CAMERA_AGREE_HOLD or the eye server's eyelid is above its
            // closed mark. Then nothing of the doubt is kept, so a half-closed eye is never lifted
            if !camera.measured {
                let shut = openness[eye] < CAMERA_UNMEASURED_SHUT;
                state.diag = (valve, closing, false);
                state.open_since = None;
                if valve > 0.0 {
                    *state = LidDoubt { diag: state.diag, ..LidDoubt::default() };
                } else if camera.closed {
                    let since = *state.agree_since.get_or_insert(time);
                    if time - since >= CAMERA_AGREE_HOLD {
                        state.doubted = 0.0;
                        state.camera = false;
                    }
                } else if shut {
                    state.doubted += f64::from(dt);
                    state.agree_since = None;
                } else {
                    state.agree_since = None;
                }
                if state.doubted >= CAMERA_UNMEASURED_GRACE.max(CAMERA_DOUBT_FRAMES * camera.frame) {
                    state.camera = true;
                }
                if state.camera {
                    state.camera_since.get_or_insert(time);
                } else {
                    state.camera_since = None;
                }
                if camera.closed {
                    from[eye] = if valve > 0.0 { LidFrom::CameraClosed } else { LidFrom::EyeServer };
                    return 0.0;
                }
                if state.camera {
                    from[eye] = LidFrom::CameraOpen;
                    return camera.lid;
                }
                return valve;
            }
            let agree = if camera.closed {
                closing
            } else {
                !closing && valve >= camera.lid.min(LID_RELAXED) - CAMERA_AGREE_GAP
            };
            // A closing eye the camera sees open but no more open than the eye server reads it (its eyelid as it would
            // go out, from --camera-lid-floor up; a hard squint) neither adds to the doubt nor clears it: see
            // CAMERA_DOUBT_BELOW
            let more_open = camera.lid.max(floor) > valve;
            state.diag = (valve, closing, agree);
            if closing {
                state.open_since = None;
            } else if time - *state.open_since.get_or_insert(time) >= CAMERA_DOUBT_CLEAR_OPEN {
                state.doubted = 0.0;
                state.camera = false;
            }
            if closing && !camera.closed && more_open {
                state.doubted += f64::from(dt);
                state.agree_since = None;
            } else if agree {
                let since = *state.agree_since.get_or_insert(time);
                if time - since >= CAMERA_AGREE_HOLD {
                    state.doubted = 0.0;
                    state.camera = false;
                }
            } else {
                state.agree_since = None;
            }
            if state.doubted >= CAMERA_DOUBT_GRACE.max(CAMERA_DOUBT_FRAMES * camera.frame) {
                state.camera = true;
            }
            if state.camera {
                state.camera_since.get_or_insert(time);
            } else {
                state.camera_since = None;
            }
            if camera.closed {
                from[eye] = if valve > 0.0 { LidFrom::CameraClosed } else { LidFrom::EyeServer };
                return 0.0;
            }
            floored[eye] = floor > 0.0 && (state.camera || !closing);
            // On the camera's eyelid, a closing eye the camera reads no more open than the eye server (a squint that
            // narrows further once taken over: the camera's eyelid falls to 0) goes out as the eye server reads it, the
            // more open of the two; it stays on the camera's eyelid for when the camera sees it more open again
            let lid = if state.camera {
                from[eye] = LidFrom::CameraOpen;
                if closing && !more_open { valve } else { camera.lid }
            } else {
                let (lid, share) = lowered_at_ceiling(valve, ceiling[eye] * jump, raise_to[eye].unwrap_or(camera.lid));
                if share >= 0.5 {
                    from[eye] = LidFrom::CameraAtCeiling;
                    lid
                } else {
                    let (lid, raised) = raised_to_camera(lid, raise_to[eye].unwrap_or(camera.lid), line);
                    if raised {
                        from[eye] = LidFrom::CameraRaised;
                    }
                    lid
                }
            };
            if floored[eye] { lid.max(floor) } else { lid }
        });
        (lids, from, floored)
    }

    /// Keep the `capped` filtered eyelids, and their eyelid filters themselves, at or below relaxed open.
    fn cap_lids(&mut self, lids: &mut [f32; 2], capped: [bool; 2]) {
        for ((lid, filter), capped) in lids.iter_mut().zip(&mut self.lids).zip(capped) {
            if capped {
                *lid = lid.min(LID_RELAXED);
                filter.value = filter.value.map(|value| value.min(LID_RELAXED));
            }
        }
    }

    /// VRCFT eyelids with widening held back until it lasts: an eyelid above relaxed open is sent as relaxed open
    /// until it has been above it for WIDEN_SUSTAIN, counting through short dips (WIDEN_RELEASE) and starting over
    /// once it closes a third (WIDEN_RESET_BELOW). The Frame's brief jumps in openness around blinks then never show
    /// as wide eyes, and a widen that is held shows WIDEN_SUSTAIN late. Below relaxed open nothing changes.
    fn sustain_widen(&mut self, time: f64, lids: [f32; 2]) -> [f32; 2] {
        self.widen_sustain.step(time, lids)
    }

    /// VRCFT eyelids with their widening (the part above relaxed open) eased in and out over WIDEN_SMOOTH_S, `dt`
    /// seconds after the last sample. At or below relaxed open an eyelid goes out as it is, so closing and blinks are
    /// not slowed, and its widening starts over from none: a widening eased out that lands on relaxed open and
    /// wobbles across it (1.0, 0.74, 0.76) would otherwise go back up to where the easing had got (0.74, then 0.90).
    fn smooth_widen(&mut self, dt: f32, lids: [f32; 2]) -> [f32; 2] {
        let share = 1.0 - (-dt.max(0.0) / WIDEN_SMOOTH_S).exp();
        std::array::from_fn(|eye| {
            let lid = lids[eye];
            let widened = &mut self.widen_smooth[eye];
            if !(lid > LID_RELAXED) {
                *widened = 0.0;
                return lid;
            }
            *widened += share * (lid - LID_RELAXED - *widened);
            LID_RELAXED + *widened
        })
    }

    /// Below --gaze-down-hold-x-deg the Frame's sideways gaze jumps (by ~19° to the right when looking
    /// ~40° down, 2026-09-28), so the left, right and combined x fade into their values from just before
    /// the gaze went that low: not at all at the threshold, fully 10° further down. Judged on the raw
    /// combined vertical gaze, before the zero point and gains, so the threshold is the tracker's own
    /// degrees whatever the fit. Starting out that low, the held x is straight ahead as fitted. Only
    /// `trusted` eyes' x (open and reliable; the combined x if either is) are remembered, so a blink or an
    /// unreliable sample just before looking down is not what gets held.
    fn hold_down_x(&mut self, raw_gaze: [f32; 6], trusted: [bool; 2], settings: &Settings) -> [f32; 6] {
        let threshold = settings.gaze_down_hold_x_deg;
        let x = [raw_gaze[0], raw_gaze[2], raw_gaze[4]];
        let down_deg = -raw_gaze[5] * 45.0;
        let ahead = [
            settings.gaze_offset_x_left.unwrap_or(settings.gaze_offset_x),
            settings.gaze_offset_x_right.unwrap_or(settings.gaze_offset_x),
            settings.gaze_offset_x,
        ];
        if threshold <= 0.0 || down_deg <= threshold {
            let keep = [trusted[0], trusted[1], trusted[0] || trusted[1]];
            let mut remembered = self.down_hold_x.unwrap_or(ahead);
            for ((slot, value), keep) in remembered.iter_mut().zip(x).zip(keep) {
                if keep {
                    *slot = value;
                }
            }
            self.down_hold_x = Some(remembered);
            return raw_gaze;
        }
        let held = self.down_hold_x.unwrap_or(ahead);
        let live = (1.0 - (down_deg - threshold) / DOWN_HOLD_FADE_DEG).clamp(0.0, 1.0);
        let mut out = raw_gaze;
        for (pair, (held, x)) in held.into_iter().zip(x).enumerate() {
            out[pair * 2] = live * x + (1.0 - live) * held;
        }
        out
    }

    /// Per eye, whether its Frame openness below --gaze-hold-below (`line`) is taken as wrong: it is the only one below
    /// it, and has been for longer than ONE_EYE_HOLD_MAX_S since it last read at or above it. Such an eye neither holds
    /// the gaze (shut_for_gaze) nor gives it.
    fn doubt_one_low_eye(&mut self, time: f64, openness: [f32; 2], line: f32) -> [bool; 2] {
        self.one_eye_low.step(time, openness.map(|openness| openness < line))
    }
}

/// How long each eye has been read alone below --gaze-hold-below (see ONE_EYE_HOLD_MAX_S). Both eyes below it (a
/// blink) neither adds to that nor starts it over: an eye SteamOS keeps reading shut is not held for another
/// ONE_EYE_HOLD_MAX_S after every blink, and an eye that crosses the line a little before the other at both ends of a
/// long closure counts only those moments. It starts over once the eye reads at or above the line for two samples in a
/// row: one sample up is a spike the despike stage drops (the hold still sees the eye shut), so it keeps the count.
#[derive(Default)]
struct OneEyeLow {
    alone: [f64; 2],
    up: [u8; 2],
    last_time: Option<f64>,
}

impl OneEyeLow {
    /// Per eye, whether it is doubted, given which eyes read below the line (`low`) at `time`.
    fn step(&mut self, time: f64, low: [bool; 2]) -> [bool; 2] {
        let dt = self.last_time.map_or(0.0, |last| (time - last).clamp(0.0, MAX_GAP));
        self.last_time = Some(time);
        [0, 1].map(|eye| {
            if low[eye] {
                self.up[eye] = 0;
                if !low[1 - eye] {
                    self.alone[eye] += dt;
                }
            } else {
                self.up[eye] = self.up[eye].saturating_add(1);
                if self.up[eye] >= 2 {
                    self.alone[eye] = 0.0;
                }
            }
            !low[1 - eye] && self.alone[eye] > ONE_EYE_HOLD_MAX_S
        })
    }
}

/// Whether the eyes are shut enough to hold the gaze: either one's Frame openness below --gaze-hold-below, but for an
/// eye whose reading is `doubted` (Smoother::doubt_one_low_eye) or that the camera sees open (`seen_open`, see
/// Smoother::seen_open). SteamOS can get stuck reading both eyes at 0.000 while they are open (issue 43: after a night
/// in VR, the camera's eyelids about 0.8-0.9, the gaze of both eyes still moving together), and the gaze stood still.
fn shut_for_gaze(openness: [f32; 2], doubted: [bool; 2], seen_open: [bool; 2], settings: &Settings) -> bool {
    (0..2).any(|eye| openness[eye] < settings.gaze_hold_below && !doubted[eye] && !seen_open[eye])
}

/// Intentional cross-eye for --independent-eyes: Valve's own left - right is let through only while it stays far beyond
/// what its noise reaches, in this wear too (see CROSS_EYE_ENGAGE_DEG and CROSS_EYE_LEVEL_S); otherwise the eyes keep
/// VERGENCE_DEG.
#[derive(Default)]
struct CrossEye {
    // Valve's left - right (degrees), smoothed over CROSS_EYE_SMOOTH_S while both eyes are open and reliable.
    smoothed: Option<f32>,
    // Since when it has been past the lines that switch it: CROSS_EYE_ENGAGE_DEG and CROSS_EYE_FAST_DEG up, or
    // CROSS_EYE_EXIT_DEG down (the first).
    since: [Option<f64>; 2],
    // While it shows: since when the eyes have been shut or unreliable.
    held_since: Option<f64>,
    engaged: bool,
    // How much of it shows, 0 (VERGENCE_DEG) to 1, moving at 1 / CROSS_EYE_RAMP_S.
    share: f32,
    // Since when both eyes have been usable and at least CROSS_EYE_ENGAGE_OPEN open (for CROSS_EYE_SETTLE_S).
    open_since: Option<f64>,
    // When Valve's left - right was last below CROSS_EYE_EXIT_DEG, or the eyes shut or unreliable (for
    // CROSS_EYE_RISE_S); None if it has not been since the start.
    low_at: Option<f64>,
    // What this wear reads; kept when the rest starts over (see restart).
    level: CrossEyeLevel,
}

impl CrossEye {
    /// Start over (after a gap in the samples), keeping what this wear reads.
    fn restart(&mut self) {
        *self = CrossEye {
            level: std::mem::take(&mut self.level),
            ..CrossEye::default()
        };
    }

    /// The left - right to send (degrees) after a sample at `time`, `dt` after the one before, with Valve's left - right
    /// `raw` and up / down `pitch` (degrees, before the eye fit), whether both eyes are open and reliable (`usable`), and
    /// whether they are open enough to start it (`wide`: CROSS_EYE_ENGAGE_OPEN).
    fn step(&mut self, time: f64, dt: f32, raw: f32, pitch: f32, usable: bool, wide: bool) -> f32 {
        // The lines, raised together until CROSS_EYE_ENGAGE_DEG is CROSS_EYE_ABOVE_LEVEL_DEG above what this wear reads
        let level = self.level.add(time, raw, usable && !self.engaged);
        let raise = level.map_or(0.0, |level| (level + CROSS_EYE_ABOVE_LEVEL_DEG - CROSS_EYE_ENGAGE_DEG).max(0.0));
        if !(usable && wide) {
            self.open_since = None;
        } else if self.open_since.is_none() {
            self.open_since = Some(time);
        }
        if !usable || raw < CROSS_EYE_EXIT_DEG {
            self.low_at = Some(time);
        }
        if usable {
            self.held_since = None;
            let alpha = 1.0 - (-dt / CROSS_EYE_SMOOTH_S).exp();
            self.smoothed = Some(self.smoothed.map_or(raw, |smoothed| smoothed + alpha * (raw - smoothed)));
            let lines = if self.engaged {
                [(raw < CROSS_EYE_EXIT_DEG + raise, CROSS_EYE_EXIT_S), (false, 0.0)]
            } else {
                // Not far down, not long after an ordinary reading, and not right after a blink
                let start = wide
                    && pitch >= CROSS_EYE_LOWEST_PITCH_DEG
                    && self.low_at.is_some_and(|low| time - low <= CROSS_EYE_RISE_S + 1e-9)
                    && self.open_since.is_some_and(|open| time - open >= CROSS_EYE_SETTLE_S - 1e-9);
                [
                    (start && raw >= CROSS_EYE_ENGAGE_DEG + raise, CROSS_EYE_ENGAGE_S),
                    (start && raw >= CROSS_EYE_FAST_DEG + raise, CROSS_EYE_FAST_S),
                ]
            };
            let mut switch = false;
            for ((past, wait), since) in lines.into_iter().zip(&mut self.since) {
                if !past {
                    *since = None;
                } else if time - *since.get_or_insert(time) >= wait - 1e-9 {
                    switch = true;
                }
            }
            if switch {
                self.engaged = !self.engaged;
                self.since = [None; 2];
            }
        } else {
            // A blink breaks the stretch toward engaging; while engaged, the vergence holds for a while
            self.since = [None; 2];
            if self.engaged && time - *self.held_since.get_or_insert(time) > CROSS_EYE_HOLD_S {
                self.engaged = false;
                self.held_since = None;
            }
        }
        let step = dt / CROSS_EYE_RAMP_S;
        self.share = if self.engaged { (self.share + step).min(1.0) } else { (self.share - step).max(0.0) };
        let through = self.smoothed.unwrap_or(VERGENCE_DEG);
        VERGENCE_DEG + self.share * (through - VERGENCE_DEG)
    }
}

/// What Valve's left - right reads in this wear (see CROSS_EYE_LEVEL_S).
#[derive(Default)]
struct CrossEyeLevel {
    // The samples it is taken from, (time, degrees), oldest first.
    recent: VecDeque<(f64, f32)>,
    // Their median, once there were CROSS_EYE_LEVEL_MIN of them.
    level: Option<f32>,
    // When it is worked out next.
    next: Option<f64>,
}

impl CrossEyeLevel {
    /// Take in Valve's left - right `raw` (degrees) at `time` if `learn` (both eyes usable and it not let through), and
    /// return the level.
    fn add(&mut self, time: f64, raw: f32, learn: bool) -> Option<f32> {
        if learn {
            self.recent.push_back((time, raw));
        }
        // Also those from after `time`, and a next time too far ahead: the clock went back (the eye server restarted)
        while self.recent.front().is_some_and(|(at, _)| time - at > CROSS_EYE_LEVEL_S || *at > time) {
            self.recent.pop_front();
        }
        if self.next.is_none_or(|next| time >= next || next - time > CROSS_EYE_LEVEL_EVERY_S) {
            self.next = Some(time + CROSS_EYE_LEVEL_EVERY_S);
            // With fewer, the last level holds
            if self.recent.len() >= CROSS_EYE_LEVEL_MIN {
                let mut values: Vec<f32> = self.recent.iter().map(|(_, value)| *value).collect();
                let middle = values.len() / 2;
                self.level = Some(*values.select_nth_unstable_by(middle, f32::total_cmp).1);
            }
        }
        self.level
    }
}

fn median3(a: f32, b: f32, c: f32) -> f32 {
    a.max(b).min(a.min(b).max(c))
}

/// What the eye camera adds to one sample (see eyecam_live): each eye's squint while the camera drives its eyelid,
/// and its pupil while that is used; None for an eye whose values are not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct CameraValues {
    squint: [Option<f32>; 2],
    // Each eye's lower-lid raise as the cheek squint (camera_cheek), 0..1.
    cheek: [Option<f32>; 2],
    pupil_dilation: [Option<f32>; 2],
    // In mm.
    pupil_diameter: [Option<f32>; 2],
}

/// One eye's eyelid from the eye camera, while it may be used.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CameraLid {
    // VRCFT scale: 0 closed, 0.75 relaxed open, 1 fully widened.
    lid: f32,
    closed: bool,
    // The camera's frame interval in seconds, 0 while it is not known.
    frame: f64,
    // Whether `lid` measures how far open the eye is (Live::lids_measured: a user calibration and the wear's levels).
    // Without, it is only closed (0) or relaxed open plus the widening (see CameraSmoother::take).
    measured: bool,
}

/// One eye's camera eyelid across short gaps (see CAMERA_GAP_HOLD).
#[derive(Clone, Copy, Debug, Default)]
struct CameraGap {
    // Whether the eye is on the camera's eyelid (None before the first sample: whatever that says).
    on: Option<bool>,
    // The eyelid last taken, and when.
    last: Option<(CameraLid, f64)>,
    // While off: since when the camera's eyelid has been coming again.
    back_since: Option<f64>,
}

impl CameraGap {
    /// At `time`, from the camera's eyelid as read (`read`): the one to use (None in a gap, and while one that came
    /// back is not taken yet), and through a gap the last one, to raise the eye server's to and to go on with
    /// (Smoother::check_lids).
    fn steady(&mut self, time: f64, read: Option<CameraLid>) -> (Option<CameraLid>, Option<CameraLid>) {
        match (self.on, read) {
            (None, _) | (Some(true), Some(_)) => {
                self.on = Some(read.is_some());
                self.last = read.map(|lid| (lid, time));
                self.back_since = None;
                (read, None)
            }
            (Some(true), None) => match self.last {
                Some((lid, at)) if time - at <= CAMERA_GAP_HOLD => (None, Some(lid)),
                _ => {
                    self.on = Some(false);
                    (None, None)
                }
            },
            (Some(false), Some(lid)) => {
                if time - *self.back_since.get_or_insert(time) < CAMERA_GAP_HOLD {
                    return (None, None);
                }
                self.on = Some(true);
                self.last = Some((lid, time));
                self.back_since = None;
                (read, None)
            }
            (Some(false), None) => {
                self.back_since = None;
                (None, None)
            }
        }
    }
}

/// One eye seen open by its pupil alone (CAMERA_PUPIL_SEEN; or above CAMERA_PUPIL_SEEN_WARMUP up to CAMERA_WARMUP_CAP
/// while the wear has no baseline), for a gaze capture only (Sample::pupil_open): the camera
/// has clearly seen the pupil while the eye server read the eye below the capture's open floor for longer than a blink,
/// the same CAMERA_DOUBT_GRACE (at least CAMERA_DOUBT_FRAMES of the camera's frames) the camera's eyelid waits for in
/// Smoother::check_lids, so the start of a blink the camera is late to see closed doesn't count, in any eye. A reading
/// at or above the floor for up to CAMERA_GAP_HOLD (since the last one below it) while the pupil stays clearly seen
/// doesn't count (the eye counts anyway there) but doesn't start it over either, so a reading that hovers around the
/// floor doesn't cost the grace each time; a longer one does. Through a short gap in
/// the camera's values (CAMERA_GAP_HOLD) it goes on where it was, as the camera's eyelid does: single stale samples
/// every fifth of a second (issue 46) would otherwise start it over before it got there. Once it counts, a blink the
/// camera sees (closed, or the pupil lost) doesn't count but doesn't start it over either, up to CAMERA_AGREE_HOLD, the
/// blink the camera's eyelid stays on through: the eye server can't tell it reopened, the camera can. Without that, each
/// blink cost the grace again, and with a blink every 1-4 s a capture could use 85.5% of the reporter's recording
/// instead of 93.9%. Nothing that is sent goes by it.
#[derive(Clone, Copy, Debug, Default)]
struct PupilSeen {
    // Since when it has been seen so, and the last sample it was with the eye server below the floor (sample time).
    since: Option<f64>,
    last: f64,
    // The grace the last fresh values asked for.
    grace: f64,
}

impl PupilSeen {
    /// At `time`: whether the eye counts as open for a gaze capture. `seen` is whether the camera clearly sees the pupil
    /// (None without fresh values), `low` whether the eye server reads the eye below the capture's open floor, and
    /// `grace` how long that has to last.
    fn step(&mut self, time: f64, seen: Option<bool>, low: bool, grace: f64) -> bool {
        let counted = |since: f64, time: f64, grace: f64| time - since >= grace;
        let within = |hold: f64| self.since.is_some() && (self.last..=self.last + hold).contains(&time);
        let open = self.since.is_some_and(|since| counted(since, self.last, self.grace));
        match seen {
            Some(true) if low => {
                if !within(CAMERA_GAP_HOLD.max(CAMERA_AGREE_HOLD)) {
                    self.since = Some(time);
                }
                self.last = time;
                self.grace = grace;
                self.since.is_some_and(|since| counted(since, time, grace))
            }
            Some(true) if within(CAMERA_GAP_HOLD) => false,
            None if within(CAMERA_GAP_HOLD) => low && self.since.is_some_and(|since| counted(since, time, self.grace)),
            Some(false) if low && open && within(CAMERA_AGREE_HOLD) => false,
            _ => {
                self.since = None;
                false
            }
        }
    }
}

/// The eye camera's "closed" doubted for an eye that looks far to the side (see CAMERA_SIDE_DEG), or that the eye server
/// has read open, and been sure of, for longer than a blink (see CAMERA_CLOSED_DOUBT_S).
#[derive(Clone, Copy, Debug, Default)]
struct SideCheck {
    // Per eye: when the eye server last read it below CAMERA_SIDE_SHUT, since when it has (or last had) in a row, and
    // whether it did at the last sample.
    shut_at: [Option<f64>; 2],
    shut_since: [Option<f64>; 2],
    shut: [bool; 2],
    // Per eye: since when the camera has read it closed; from when CAMERA_CLOSED_DOUBT_S counts in that stretch (its
    // start, or the eye server's last reading below CAMERA_CLOSED_DOUBT_OPEN in its first CAMERA_CLOSED_DOUBT_BLINK_S);
    // whether the eye server has read it below that after those; whether the camera's "closed" is taken as open for it
    // (CAMERA_CLOSED_DOUBT_S); since when the eye server's variance has been at or above the line in a row; and when
    // the camera last read it closed (a gap in its values up to CAMERA_GAP_HOLD after that doesn't end the stretch).
    closed_since: [Option<f64>; 2],
    doubt_from: [f64; 2],
    dipped: [bool; 2],
    doubting: [bool; 2],
    unsure_since: [Option<f64>; 2],
    closed_at: [Option<f64>; 2],
    // Each eye's last camera eyelid that was not closed.
    open_lid: [Option<f32>; 2],
    // Per eye: whether its camera "closed" was taken as open at the last sample because the eye server read the eye
    // open and was sure of it (CAMERA_CLOSED_DOUBT_S), where looking to the side did not already; for the replay.
    overruled: [bool; 2],
    // camera_closed_doubt off: a "closed" is taken as open only where the eye looks to the side.
    doubt_off: bool,
}

impl SideCheck {
    /// At `time`, with the eye server's `openness`, the larger of each eye's pre-fusion gaze variances (`variance`, see
    /// gaze_variance) and how far each eye looks outward (`outward_deg`, see outward_degrees; inward is negative): the
    /// camera's eyelids as read (`camera`), with a "closed" turned into that eye's last open one (relaxed open if there
    /// was none, and at most) where the eye looks to the side, or where the camera has read it closed for longer than
    /// CAMERA_CLOSED_DOUBT_S while the eye server read it open (but for the blink it began with) and was sure of it
    /// (see doubt_closed; not with `doubt_off`, camera_closed_doubt); either unless the eye server read that eye shut
    /// lately or the other eye closing with it in a blink (see CAMERA_SIDE_BLINK_SYNC).
    fn step(
        &mut self,
        time: f64,
        openness: [f32; 2],
        variance: [f32; 2],
        outward_deg: [f32; 2],
        camera: [Option<CameraLid>; 2],
    ) -> [Option<CameraLid>; 2] {
        for eye in 0..2 {
            let shut = openness[eye] < CAMERA_SIDE_SHUT;
            if shut {
                if !self.shut[eye] {
                    self.shut_since[eye] = Some(time);
                }
                self.shut_at[eye] = Some(time);
            }
            self.shut[eye] = shut;
            match camera[eye] {
                Some(lid) if lid.closed => {
                    self.doubt_closed(eye, time, openness[eye], variance[eye]);
                    self.closed_at[eye] = Some(time);
                }
                // A gap in the camera's values (stale for a few frames) no longer than CAMERA_GAP_HOLD: the stretch, its
                // doubt and what the eye server reads in it go on (started over, a hiccup closed a doubted eye again
                // for CAMERA_CLOSED_DOUBT_S)
                None if self.closed_at[eye].is_some_and(|at| time - at <= CAMERA_GAP_HOLD) => {
                    self.doubt_closed(eye, time, openness[eye], variance[eye]);
                }
                _ => {
                    self.closed_since[eye] = None;
                    self.closed_at[eye] = None;
                    self.doubting[eye] = false;
                }
            }
        }
        self.overruled = [false; 2];
        std::array::from_fn(|eye| {
            let lid = camera[eye]?;
            if !lid.closed {
                self.open_lid[eye] = Some(lid.lid);
                return Some(lid);
            }
            let shut = self.shut_at[eye].is_some_and(|at| time - at <= CAMERA_SIDE_SHUT_RECENT);
            let side = outward_deg[eye].abs() > CAMERA_SIDE_DEG;
            if (side || (self.doubting[eye] && !self.doubt_off)) && !shut && !self.blink_with_other(eye, time) {
                self.overruled[eye] = !side;
                // No wider than relaxed open, like eyecam-rec's own hold at the lens edge
                let held = self.open_lid[eye].unwrap_or(LID_RELAXED).min(LID_RELAXED);
                Some(CameraLid { lid: held, closed: false, ..lid })
            } else {
                Some(lid)
            }
        })
    }

    /// Follow `eye`'s camera "closed" stretch at `time` with the eye server's `openness` and `variance` of that eye (see
    /// CAMERA_CLOSED_DOUBT_S), and whether it is taken as open now (`doubting`). An openness or variance that is not a
    /// number is not open or sure.
    fn doubt_closed(&mut self, eye: usize, time: f64, openness: f32, variance: f32) {
        let since = match self.closed_since[eye] {
            Some(since) => since,
            None => {
                self.closed_since[eye] = Some(time);
                self.doubt_from[eye] = time;
                self.dipped[eye] = false;
                self.doubting[eye] = false;
                time
            }
        };
        if !(openness >= CAMERA_CLOSED_DOUBT_OPEN) {
            if time - since <= CAMERA_CLOSED_DOUBT_BLINK_S {
                self.doubt_from[eye] = time;
            } else {
                self.dipped[eye] = true;
            }
        }
        let unsure = !(variance < CAMERA_CLOSED_DOUBT_VARIANCE);
        if unsure {
            self.unsure_since[eye].get_or_insert(time);
        } else {
            self.unsure_since[eye] = None;
        }
        let ready = time - self.doubt_from[eye] > CAMERA_CLOSED_DOUBT_S && !self.dipped[eye];
        // Once open, it stays so through the variance's spikes shorter than CAMERA_CLOSED_DOUBT_UNSURE_S
        let sure = if self.doubting[eye] {
            self.unsure_since[eye].is_none_or(|from| time - from < CAMERA_CLOSED_DOUBT_UNSURE_S)
        } else {
            !unsure
        };
        self.doubting[eye] = ready && sure;
    }

    /// Whether `eye`'s camera "closed" at `time` goes with a blink the eye server reads in the other eye: it began within
    /// CAMERA_SIDE_BLINK_SYNC of the other eye's closing, CAMERA_SIDE_BLINK_MAX ago at most, and the other eye's closing
    /// has lasted no longer than that.
    fn blink_with_other(&self, eye: usize, time: f64) -> bool {
        let other = 1 - eye;
        let (Some(closed), Some(start), Some(last)) = (self.closed_since[eye], self.shut_since[other], self.shut_at[other])
        else {
            return false;
        };
        let end = if self.shut[other] { time } else { last };
        time - closed <= CAMERA_SIDE_BLINK_MAX
            && (start - closed).abs() <= CAMERA_SIDE_BLINK_SYNC
            && end - start <= CAMERA_SIDE_BLINK_MAX
    }
}

/// The camera's eyelid to raise the eye server's to, per eye (see CAMERA_RAISE_PEAK_S): the highest of the last
/// CAMERA_RAISE_PEAK_S of open eyelids, forgotten whenever the camera sees the eye closed or the eye server reads it
/// below CAMERA_RAISE_SHUT; through a gap in the camera's values, what is left of them.
#[derive(Clone, Debug, Default)]
struct RaisePeak {
    recent: [VecDeque<(f64, f32)>; 2],
}

impl RaisePeak {
    /// At `time`, with the eye server's `openness` and the camera's eyelids (`camera`): the eyelid each eye is raised
    /// to, None where there is none (the camera's own then).
    fn step(&mut self, time: f64, openness: [f32; 2], camera: [Option<CameraLid>; 2]) -> [Option<f32>; 2] {
        std::array::from_fn(|eye| {
            let recent = &mut self.recent[eye];
            match camera[eye] {
                // (an eyelid not measured raises nothing; see CameraSmoother::take)
                Some(lid) if lid.closed || !lid.measured || openness[eye] < CAMERA_RAISE_SHUT => recent.clear(),
                Some(lid) => recent.push_back((time, lid.lid)),
                None => {}
            }
            while recent.front().is_some_and(|(at, _)| time - at > CAMERA_RAISE_PEAK_S || *at > time) {
                recent.pop_front();
            }
            recent.iter().map(|(_, lid)| *lid).reduce(f32::max)
        })
    }
}

/// How far each eye looks outward (toward its ear) by the eye server's own gaze, in degrees (negative: inward; NaN
/// without a gaze): the left eye looking left, the right eye looking right (gaze_angles' x is positive to the right).
fn outward_degrees(data: &EyeData) -> [f32; 2] {
    let [left, right] = data.gaze.map(gaze_angles);
    [-left[0] * 45.0, right[0] * 45.0]
}

/// The larger of each eye's two variances of its own (pre-fusion) gaze, the ones gaze_quality checks: how unsure the eye
/// server is of that eye. Infinite where either is not a number, which gaze_quality counts as unreliable too.
fn gaze_variance(data: &EyeData) -> [f32; 2] {
    data.pre_fusion_covariance.map(|[x, y, _]| if x.is_finite() && y.is_finite() { x.max(y) } else { f32::INFINITY })
}

/// The eye camera's "closed" in one eye only, held back unless it is a blink or a held wink (see CLOSE_PAIR_S).
#[derive(Clone, Copy, Debug)]
struct CloseGate {
    // Per eye: since when the camera has said closed, when it last did, whether this closing is a blink, and the
    // camera's eyelid when it last saw the eye not closed.
    since: [Option<f64>; 2],
    last: [f64; 2],
    paired: [bool; 2],
    open_lid: [f32; 2],
    // When the eye tracker last looked further down than CLOSE_DOWN_DEG, and last read an eye shut (CLOSE_DOWN_OPEN).
    down_at: f64,
    shut_at: f64,
}

impl Default for CloseGate {
    fn default() -> Self {
        Self {
            since: [None; 2],
            last: [f64::NEG_INFINITY; 2],
            paired: [false; 2],
            open_lid: [LID_RELAXED; 2],
            down_at: f64::NEG_INFINITY,
            shut_at: f64::NEG_INFINITY,
        }
    }
}

/// Whether the eye tracker reads an eye closing, for CloseGate: openness below CLOSE_WINK_OPEN. Not its own gaze
/// variance (its pupil hidden at 0.02 or more): on one headset the left eye's runs 0.0125 at the median and 0.023 at
/// p90 while open (over 150 s), so it said "closing" a tenth of the time and paired false right-eye "closed" with it as
/// blinks.
fn tracker_reads_closing(openness: f32) -> bool {
    openness < CLOSE_WINK_OPEN
}

impl CloseGate {
    /// The camera's eyelids at `time` (`lids`, as CameraSmoother::take gives them) with a "closed" that is not a blink
    /// or a wink replaced by the eye's last eyelid before it (so the camera carries on as seeing the eye open, not as a
    /// gap, and a wink that is let through closes at once), and which eyes that held back. `openness` is the eye
    /// tracker's per eye and `pitch` its gaze up/down (degrees, + up) for the same sample. A blink, let through to the
    /// end of the closing: the other eye's camera saw its eye closed now or within CLOSE_PAIR_S, or the eye tracker
    /// reads the other eye closing. A wink: CLOSE_WINK_S on. Neither while looking down (CLOSE_DOWN_DEG) unless the eye
    /// tracker reads an eye shut (CLOSE_DOWN_OPEN); both last CLOSE_DOWN_HOLD_S.
    fn check(
        &mut self,
        time: f64,
        lids: [Option<CameraLid>; 2],
        openness: [f32; 2],
        pitch: f32,
    ) -> ([Option<CameraLid>; 2], [bool; 2]) {
        for (eye, lid) in lids.iter().enumerate() {
            match lid {
                Some(lid) if lid.closed => {
                    if self.since[eye].is_none() {
                        self.since[eye] = Some(time);
                        self.paired[eye] = false;
                    }
                    self.last[eye] = time;
                }
                Some(lid) => {
                    self.since[eye] = None;
                    self.open_lid[eye] = lid.lid;
                }
                None => self.since[eye] = None,
            }
        }
        let tracker = openness.map(tracker_reads_closing);
        if pitch < -CLOSE_DOWN_DEG {
            self.down_at = time;
        }
        if openness.iter().any(|&o| o < CLOSE_DOWN_OPEN) {
            self.shut_at = time;
        }
        let held_for = |at: f64| time - at <= CLOSE_DOWN_HOLD_S + 1e-9;
        let down = held_for(self.down_at) && !held_for(self.shut_at);
        let mut held = [false; 2];
        let lids = std::array::from_fn(|eye| {
            let lid = lids[eye]?;
            let Some(since) = self.since[eye] else {
                return Some(lid);
            };
            // Without the other eye's camera values there is nothing to pair with: as without the gate
            let other = 1 - eye;
            self.paired[eye] |= lids[other].is_none() || time - self.last[other] <= CLOSE_PAIR_S || tracker[other];
            let wink = time - since >= CLOSE_WINK_S - 1e-9;
            held[eye] = down || !(self.paired[eye] || wink);
            Some(if held[eye] { CameraLid { lid: self.open_lid[eye], closed: false, ..lid } } else { lid })
        });
        (lids, held)
    }
}

/// Per eye, how the eye server's eyelid and the eye camera's have agreed lately (see Smoother::check_lids).
#[derive(Clone, Copy, Debug, Default)]
struct LidDoubt {
    // Seconds the eye server has read the eye closing while the camera saw it open, added up since they last agreed.
    doubted: f64,
    // Since when they have agreed.
    agree_since: Option<f64>,
    // Whether the eyelid is the camera's, and since when (through blinks the camera sees closed, too).
    camera: bool,
    camera_since: Option<f64>,
    // Since when the eye server has read the eye open (CAMERA_DOUBT_CLEAR_OPEN).
    open_since: Option<f64>,
    // For the replay's diagnostics (FEO_DOUBT_DIAG): the last sample's eye-server eyelid, whether it was closing (below
    // the doubt line), and whether the two agreed.
    diag: (f32, bool, bool),
}

/// Where a sent eyelid came from, beyond the usual mix (the eye server's below relaxed open, the camera's from there
/// up; see mix_lid). The panel's eye preview gets it as its place in this order (dot_sample).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum LidFrom {
    #[default]
    EyeServer,
    // The camera's: the eye server read the eye closing for longer than a blink while the camera saw it open.
    CameraOpen,
    // Closed: the camera saw it closed and the eye server did not.
    CameraClosed,
    // The camera's, narrowed: the eye server's reading had just jumped to (or most of the way to) the ceiling, 1.000,
    // which says only "open" (see lowered_at_ceiling).
    CameraAtCeiling,
    // The camera's widening, where the eye server read the eye below relaxed open.
    CameraWidened,
    // Raised to the camera's: the eye server read the eye open but lower than the camera did, below relaxed open
    // (see raised_to_camera).
    CameraRaised,
}

/// Per-eye smoothing of the eye camera's squint and pupils. An eye whose values are not used starts over, so one that
/// comes back after a gap starts from its new value instead of from before the gap.
#[derive(Clone, Copy, Default)]
struct CameraSmoother {
    squint: [Option<f32>; 2],
    cheek: [Option<f32>; 2],
    pupil_dilation: [Option<f32>; 2],
    pupil_diameter: [Option<f32>; 2],
}

impl CameraSmoother {
    /// Each eye's camera eyelid while it may be used (see Live::lids_usable; None otherwise, and always without
    /// `camera_lids`), and the squint and pupils to send, smoothed unless `smooth` is false (--raw).
    /// Without the user calibration (Live::lids_measured) eyecam-rec sends an eye that is not closed as relaxed open
    /// (plus its widening), whatever its eyelid does: a stand-in, not a reading. Taken as one, it raised the eye
    /// server's eyelid to relaxed open from the doubt line up (raised_to_camera) and replaced a closing one after the
    /// grace (LidDoubt), so a slowly closing eye went out 0.75, then 0, and never half closed. Such an eyelid
    /// (`measured` false) only closes the eye (and goes through the side check and the close gate as before) and
    /// widens it; between closed and relaxed open the eyelid is the eye server's, eased and sloped as without the
    /// camera (`zoned`), with no raise, no lowering at the ceiling, no taking over and no --camera-lid-floor
    /// (Smoother::check_lids), but for an eye the eye server reads shut for longer than a blink while the camera sees it
    /// not closed (issue 46; see CAMERA_UNMEASURED_SHUT).
    fn take(&mut self, settings: &Settings, camera: Option<&Live>, smooth: bool) -> ([Option<CameraLid>; 2], CameraValues) {
        let camera = camera.filter(|_| settings.camera_lids);
        let lids_usable = camera.map_or([false; 2], Live::lids_usable);
        let measured = camera.is_some_and(Live::lids_measured);
        let pupil_usable = camera.map_or([false; 2], Live::pupil_usable);
        // The lower-lid raise needs no calibration: fresh and written (eyecam-rec's switch on) is enough
        let cheek = camera.filter(|_| settings.camera_cheek).map_or([None; 2], |camera| camera.lower_lid);
        let mut values = CameraValues::default();
        let mut lids = [None; 2];
        for eye in 0..2 {
            let read = camera.map(|camera| camera.eyes[eye]).unwrap_or_default();
            let (lid_used, pupil_used) = (lids_usable[eye], pupil_usable[eye]);
            lids[eye] = lid_used.then(|| CameraLid {
                lid: read.lid,
                closed: read.closed,
                frame: camera.map_or(0.0, |camera| camera.frame_ns[eye] as f64 / 1e9),
                measured,
            });
            let squint = read.squint.clamp(0.0, 1.0);
            values.squint[eye] = smoothed(&mut self.squint[eye], lid_used, squint, CAMERA_SQUINT_ALPHA, smooth);
            let raise = cheek[eye].unwrap_or(0.0).clamp(0.0, 1.0);
            values.cheek[eye] = smoothed(&mut self.cheek[eye], cheek[eye].is_some(), raise, CAMERA_SQUINT_ALPHA, smooth);
            let dilation = read.pupil_dilation.clamp(0.0, 1.0);
            values.pupil_dilation[eye] =
                smoothed(&mut self.pupil_dilation[eye], pupil_used, dilation, CAMERA_PUPIL_ALPHA, smooth);
            let diameter = read.pupil_mm.max(0.0);
            values.pupil_diameter[eye] =
                smoothed(&mut self.pupil_diameter[eye], pupil_used, diameter, CAMERA_PUPIL_ALPHA, smooth);
        }
        (lids, values)
    }
}

/// An exponential moving average kept in `state`, taking `alpha` of each new `value`: None (and started over) while
/// not `used`, the value itself without `smooth`.
fn smoothed(state: &mut Option<f32>, used: bool, value: f32, alpha: f32, smooth: bool) -> Option<f32> {
    *state = match *state {
        _ if !used => None,
        Some(last) if smooth => Some(last + alpha * (value - last)),
        _ => Some(value),
    };
    *state
}

/// An eyelid from the eye server (VRCFT `valve`, as Smoother::check_lids left it), with the eye camera's (`camera`,
/// while it may be used): from relaxed open up, the camera's widening, which the eye server can't see (see
/// SATURATION_WINDOW), and below it the eye server's, which catches closing and blinks faster and more reliably, but
/// for the camera_widen_share of the way up to the camera's widening.
fn mix_lid(valve: f32, camera: Option<f32>) -> f32 {
    mix_lid_by(valve, valve, camera)
}

/// mix_lid with the eye server's side of camera_widen_share going by `read` instead of `valve`: for an eyelid
/// raised_to_camera raised, the eyelid before that, so the raising doesn't let all of the camera's widening through
/// where the eye server read the eye well below relaxed open (on 2026-10-08 22:20, 2 of the right eye's 16% of samples
/// sent widened).
fn mix_lid_by(valve: f32, read: f32, camera: Option<f32>) -> f32 {
    let Some(camera) = camera else {
        return valve;
    };
    let below = valve.min(LID_RELAXED);
    below + camera_widen_share(read, camera) * (camera.min(1.0) - below)
}

/// The eyelids camera_widen_share goes by (see mix_lid_by): the eye server's before raised_to_camera (`valve`) for the
/// eyes it raised, the corrected ones (`mapped`) otherwise.
fn widen_basis(mapped: [f32; 2], valve: [f32; 2], lid_from: [LidFrom; 2]) -> [f32; 2] {
    std::array::from_fn(|eye| if lid_from[eye] == LidFrom::CameraRaised { valve[eye] } else { mapped[eye] })
}

/// How much of the camera's widening (`camera`) an eyelid gets, from 0 to 1: as much as the camera sees the eye widened
/// (none at relaxed open, all from CAMERA_WIDEN_FADE above it) and the eye server does not read it closing (none at
/// WIDEN_RESET_BELOW, all from VALVE_WIDEN_FADE above it; an eye at relaxed open or above, all). One eye often reads
/// lower than the other through its fit: on 2026-10-07, with both eyes widened and the camera seeing both fully so, one
/// eye's eyelid stayed below relaxed open and went out at 0.58-0.74 while the other went out widened.
fn camera_widen_share(valve: f32, camera: f32) -> f32 {
    let seen = ((camera - LID_RELAXED) / CAMERA_WIDEN_FADE).clamp(0.0, 1.0);
    let open = ((valve.min(LID_RELAXED) - WIDEN_RESET_BELOW) / VALVE_WIDEN_FADE).clamp(0.0, 1.0);
    seen * open
}

/// The eye server's eyelid (VRCFT `valve`) lowered toward the camera's (`camera`) at a reading near the ceiling
/// (`reading`, its ceiling_share), and that share: all of it while the camera sees the eye clearly narrowed
/// (CEILING_NARROWED.0 or less), none from CEILING_NARROWED.1 up, in a straight line between; and only ever down.
fn lowered_at_ceiling(valve: f32, reading: f32, camera: f32) -> (f32, f32) {
    let (narrowed, open) = CEILING_NARROWED;
    let share = reading * ((open - camera) / (open - narrowed)).clamp(0.0, 1.0);
    (valve - share * (valve - camera).max(0.0), share)
}

/// The eye server's eyelid (VRCFT `lid`) raised to the camera's (`camera`, up to relaxed open) where the eye server
/// reads the eye open (at or above `line`, the doubt line) but below relaxed open, and whether it was raised (see
/// LID_OPEN_SNAP_RAMP). Only ever raised: where the camera sees the eye narrowed (a squint) the eye server's lower
/// eyelid stands, and below the doubt line (a blink, a wink) it is untouched.
fn raised_to_camera(lid: f32, camera: f32, line: f32) -> (f32, bool) {
    if lid < line || lid >= LID_RELAXED {
        return (lid, false);
    }
    let raised = lid.max(camera.min(LID_RELAXED));
    (raised, raised > lid)
}

/// Each eye's VRCFT eyelid (as the fit, or the lid marks, and the eye's scale map it) eased up to relaxed open from
/// --lid-open-snap, for the eyes in `zoned` (those without the eye camera's eyelid; see LID_OPEN_SNAP_RAMP):
/// unchanged up to it, relaxed open from LID_OPEN_SNAP_RAMP of the way from it to relaxed open (widening above it
/// unchanged), and in between a cubic that leaves --lid-open-snap at the same slope and meets relaxed open flat, so
/// it is smooth at both ends and never falls. With --lid-open-snap at relaxed open (0.75) nothing changes (off).
fn snapped_open(lids: [f32; 2], zoned: [bool; 2], settings: &Settings) -> [f32; 2] {
    snapped_open_from(lids, zoned, settings.lid_open_snap)
}

/// snapped_open from `from` (--lid-open-snap, or --camera-lid-open-snap for the eyes with the camera's eyelid).
fn snapped_open_from(lids: [f32; 2], zoned: [bool; 2], from: f32) -> [f32; 2] {
    let to = from + LID_OPEN_SNAP_RAMP * (LID_RELAXED - from);
    std::array::from_fn(|eye| {
        let lid = lids[eye];
        if !zoned[eye] || from >= LID_RELAXED || lid <= from {
            lid
        } else if lid >= to {
            lid.max(LID_RELAXED)
        } else {
            let t = (lid - from) / (to - from);
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * from + (t3 - 2.0 * t2 + t) * (to - from) + (3.0 * t2 - 2.0 * t3) * LID_RELAXED
        }
    })
}

/// Each eye's VRCFT eyelid from its openness (lid_inputs_with's, through `fits`), eased up by snapped_open for the eyes
/// in `zoned`: for a fitted eye before its scale (a fine-tune after the fit, which then still applies), for one without
/// a fit after it (its scale is the calibration that maps it). Where nothing is eased, exactly lid_inputs_with's.
fn snapped_lids(
    openness: [f32; 2],
    vertical: f32,
    scales: [f32; 2],
    settings: &Settings,
    fits: [Option<LidFit>; 2],
    zoned: [bool; 2],
) -> [f32; 2] {
    let fitted = fits.map(|fit| fit.is_some());
    let first = std::array::from_fn(|eye| if fitted[eye] { 1.0 } else { scales[eye] });
    let unscaled = lid_inputs_with(openness, vertical, first, settings, fits);
    let mapped = unscaled.map(|value| lid_to_vrcft(value, settings));
    let snapped = snapped_open(mapped, zoned, settings);
    std::array::from_fn(|eye| {
        if !fitted[eye] {
            return snapped[eye];
        }
        // Back onto the --lid-* scale (below relaxed open lid_to_vrcft is a straight line), never below where it was
        let value = if snapped[eye] > mapped[eye] {
            let marks = settings.lid_open - settings.lid_closed;
            (settings.lid_closed + snapped[eye] / LID_RELAXED * marks).max(unscaled[eye])
        } else {
            unscaled[eye]
        };
        lid_to_vrcft(value * scales[eye], settings)
    })
}

/// Which eyes' readings near 1.000 say no more than "open", for the ceiling rule (see CEILING_FROM): a fitted eye whose
/// open reading is at or above CEILING_FROM, and one without a fit while the openness is saturated (see Saturation).
/// An eye that reads 0.85 open has room above it, and 0.90 or more there is widening, which the rule held back for up
/// to CEILING_JUMP.1.
fn ceiling_eyes(settings: &Settings, saturated: bool) -> [bool; 2] {
    settings.lid_fit().map(|fit| fit.map_or(saturated, |fit| fit.open >= CEILING_FROM))
}

/// How far an eye server's reading is toward the ceiling, for Smoother::check_lids: none up to CEILING_FROM, all of the
/// way from SATURATED_READING, in a straight line between.
fn ceiling_share(reading: f32) -> f32 {
    ((reading - CEILING_FROM) / (SATURATED_READING - CEILING_FROM)).clamp(0.0, 1.0)
}

/// Eyelids (VRCFT, as mix_lid gave them) widened no further above relaxed open than the mean of both cameras'
/// widening (`camera`, each eye's eyelid while it may be used), while both eyes have one; unchanged otherwise. On
/// 2026-10-07 the camera's widening was right on a scripted check (in 0% of the normal, squint and look steps' samples,
/// 83% of the widen steps'), but over 16 minutes in VRChat 21 of 122 widen stretches of the left eye and 27 of 130 of
/// the right were that eye alone (a median 0.45 s), the other eye's camera seeing none, while widening is nearly always
/// both eyes. With the mean, a widen in one eye shows at half and one in both unchanged, and an uneven one meets in
/// the middle (the less widened eye keeps its own). Not the other eye's plus a margin: that would take a one-eye widen
/// away altogether however wide it is, where the mean only weakens it, and both are continuous in either value.
fn share_widening(lids: [f32; 2], camera: [Option<f32>; 2]) -> [f32; 2] {
    let [Some(left), Some(right)] = camera else {
        return lids;
    };
    let widening = |lid: f32| (lid.min(1.0) - LID_RELAXED).max(0.0);
    let limit = LID_RELAXED + (widening(left) + widening(right)) / 2.0;
    lids.map(|lid| lid.min(limit))
}

/// Learns each eye's relaxed openness while in use, so a face that opens one eye less than the
/// other still maps both eyes' normal state onto --lid-open.
#[derive(Clone)]
struct LidCalibration {
    histograms: [Vec<f32>; 2],
    relaxed: [f32; 2],
    decay: f32,
    path: Option<PathBuf>,
    saved: [f32; 2],
    last_save: Instant,
}

impl LidCalibration {
    /// Start from the saved calibration if there is one, else assume both eyes relax at `default`.
    fn load(path: Option<PathBuf>, default: f32) -> Self {
        let saved = path
            .as_deref()
            .and_then(|path| fs::read_to_string(path).ok())
            .map_or([default; 2], |text| parse_calibration(&text, default));
        Self {
            histograms: [vec![0.0; CAL_BINS], vec![0.0; CAL_BINS]],
            relaxed: saved,
            decay: 0.5_f32.powf(1.0 / CAL_HALF_LIFE_SAMPLES),
            path,
            saved,
            last_save: Instant::now(),
        }
    }

    fn observe(&mut self, openness: [f32; 2]) {
        let decay = self.decay;
        for ((histogram, relaxed), reading) in self
            .histograms
            .iter_mut()
            .zip(&mut self.relaxed)
            .zip(openness)
        {
            histogram.iter_mut().for_each(|weight| *weight *= decay);
            if reading > CAL_GATE * *relaxed && reading < 1.0 {
                histogram[((reading / CAL_BIN_WIDTH) as usize).min(CAL_BINS - 1)] += 1.0;
            }
            let total: f32 = histogram.iter().sum();
            if total < CAL_WARMUP_WEIGHT {
                continue;
            }
            let mut cumulative = 0.0;
            if let Some(bin) = histogram.iter().position(|weight| {
                cumulative += weight;
                cumulative >= total / 2.0
            }) {
                *relaxed = (bin as f32 + 0.5) * CAL_BIN_WIDTH;
            }
        }
    }

    /// Per-eye multipliers that bring each eye's relaxed openness to `lid_open`.
    fn scales(&self, lid_open: f32) -> [f32; 2] {
        self.relaxed
            .map(|relaxed| (lid_open / relaxed).clamp(CAL_SCALE_RANGE.0, CAL_SCALE_RANGE.1))
    }

    fn save_if_due(&mut self) {
        if self.path.is_none() || self.last_save.elapsed() < CAL_SAVE_INTERVAL {
            return;
        }
        self.last_save = Instant::now();
        if self
            .relaxed
            .iter()
            .zip(&self.saved)
            .all(|(now, saved)| (now - saved).abs() < 0.001)
        {
            return;
        }
        self.save();
    }

    fn save(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        match write_calibration(path, self.relaxed) {
            Ok(()) => {
                let [left, right] = self.relaxed;
                eprintln!("Saved eyelid calibration: left relaxes at {left:.3}, right at {right:.3}");
                self.saved = self.relaxed;
            }
            Err(error) => status::log_error(&format!("Could not save {}: {error}", path.display())),
        }
    }

    /// Forget what was learned and start over from `default`, saving that right away.
    fn reset(&mut self, default: f32) {
        self.histograms.iter_mut().for_each(|histogram| histogram.fill(0.0));
        self.relaxed = [default; 2];
        self.save();
    }
}

/// Saved as `left_relaxed=0.818` / `right_relaxed=0.777` lines; anything unreadable falls back to `default`.
fn parse_calibration(text: &str, default: f32) -> [f32; 2] {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('=')?.trim().parse::<f32>().ok())
            .filter(|value| (0.3..=1.2).contains(value))
            .unwrap_or(default)
    };
    [value("left_relaxed"), value("right_relaxed")]
}

fn write_calibration(path: &Path, [left, right]: [f32; 2]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(
        &temporary,
        format!("left_relaxed={left:.4}\nright_relaxed={right:.4}\n"),
    )?;
    fs::rename(temporary, path)
}

/// A fitted eye's expected open reading for an up/down gaze (-1..1): a line through its down, straight-ahead and up
/// readings, held at the down and up readings beyond them (15° down and up), never above the straight-ahead reading
/// and never below half of it.
///
/// Never above the straight-ahead reading: fits often read an eye more open looking up or down than straight ahead
/// (one user's left eye 0.833 down, 0.703 ahead and 0.860 up), but over a 60-minute recording that eye's openness was
/// flat (0.74-0.77 from 20° down to 15° up). Expecting more there sent a relaxed eye as half closed 562 times an
/// hour and below 0.6 30.8% of the time; capped and held, 0 times and 8.9%. Looking down may still expect less, which
/// is what the fit is for. Held beyond the fitted readings: the line carried on past them made those mistakes larger
/// the further the eyes went.
fn expected_open(fit: &LidFit, vertical: f32) -> f32 {
    let vertical = vertical.clamp(-LID_FIT_PITCH, LID_FIT_PITCH);
    let slope = if vertical >= 0.0 { fit.up - fit.open } else { fit.open - fit.down };
    (fit.open + slope * vertical / LID_FIT_PITCH).clamp(0.5 * fit.open, fit.open)
}

/// A fitted eye's openness on the --lid-closed / --lid-open scale: its closed reading (plus a margin)
/// maps to --lid-closed and its expected open reading for where the eyes look maps to --lid-open.
/// Higher readings go on past --lid-open toward widening as before. The range is at least half the
/// straight-ahead one, so far down, where the expected reading nears the closed one, a small wobble
/// does not flip the lid between open and shut.
fn fitted_openness(openness: f32, vertical: f32, fit: &LidFit, settings: &Settings) -> f32 {
    let range = open_reading(fit, vertical) - fit.closed;
    let fraction = (openness - fit.closed) / range;
    let fraction = (fraction - LID_FIT_CLOSED_MARGIN) / (1.0 - LID_FIT_CLOSED_MARGIN);
    settings.lid_closed + fraction * (settings.lid_open - settings.lid_closed)
}

/// The reading fitted_openness maps to --lid-open: the expected open reading, or further up far down, where the
/// range keeps its minimum (half the straight-ahead one). Relaxed open is this reading, and widening counts from it.
fn open_reading(fit: &LidFit, vertical: f32) -> f32 {
    fit.closed + (expected_open(fit, vertical) - fit.closed).max(0.5 * (fit.open - fit.closed))
}

/// Where widening starts and is full above a fitted eye's expected open reading, for --lid-widen (None: off).
fn widen_offsets(widen: Widen) -> Option<(f32, f32)> {
    match widen {
        Widen::Off => None,
        Widen::Low => Some(WIDEN_LOW),
        Widen::Normal => Some(WIDEN_NORMAL),
        Widen::High => Some(WIDEN_HIGH),
    }
}

/// Whether a fitted eye can widen by itself: widening on, and its straight-ahead open reading leaves room below
/// where the openness stops (see WIDEN_ROOM_LIMIT). Judged on the straight-ahead reading, not where the eyes look, so
/// an eye does not switch between widening itself and following the other one as the gaze moves.
fn widen_room(fit: &LidFit, widen: Widen) -> bool {
    widen_offsets(widen).is_some_and(|(start, _)| fit.open + start <= WIDEN_ROOM_LIMIT)
}

/// A fitted eye's openness on the --lid-* scale. Up to its open reading for where the eyes look (open_reading): as
/// fitted_openness (closed..open -> --lid-closed..--lid-open, VRCFT 0..0.75). Above it, with room to widen: up to
/// `start` above it onto --lid-open..--lid-widen-start (VRCFT stays 0.75), then up to `full` above it (or 1.000,
/// where the openness stops, if that comes first) onto --lid-widen-start..--lid-wide, so lid_to_vrcft gives 0.75
/// rising to 1 whatever marks 3 and 4 are, and carries on past it (clamped at 1). Without room, or with widening off,
/// it stays at --lid-open above the open reading (VRCFT 0.75; lid_inputs may lend it the other eye's widening).
/// Continuous and never falling: widening starts where the base mapping reaches --lid-open, which far down (where
/// fitted_openness keeps a minimum range) is above the expected reading. Starting there from the expected reading
/// instead made a step: 45° down with an expected 0.43, 0.430 sent VRCFT 0.31 and 0.431 sent 0.75.
fn fitted_lid(openness: f32, vertical: f32, fit: &LidFit, settings: &Settings) -> f32 {
    let expected = open_reading(fit, vertical);
    if openness <= expected {
        return fitted_openness(openness, vertical, fit, settings);
    }
    let Settings {
        lid_open,
        lid_widen_start,
        lid_wide,
        ..
    } = *settings;
    let Some((start, full)) = widen_offsets(settings.lid_widen).filter(|_| widen_room(fit, settings.lid_widen)) else {
        return lid_open;
    };
    let start_at = expected + start;
    // An eye that reads near 1.000 straight ahead has little room below where the openness stops: keep some range
    let full_at = (expected + full).min(OPENNESS_CAP).max(start_at + 0.01);
    if openness <= start_at {
        lid_open + (lid_widen_start - lid_open) * (openness - expected) / start
    } else {
        lid_widen_start + (lid_wide - lid_widen_start) * (openness - start_at) / (full_at - start_at)
    }
}

/// Each eye's openness on the --lid-* scale, times the eye's scale (see lid_scales).
///
/// A fitted eye goes through fitted_lid. The scale then multiplies that value: the fitted openness is on the same
/// scale that --lid-closed / --lid-open compare against (the fit maps its closed reading to --lid-closed and its
/// expected open reading to --lid-open), so a scale of 0.9 makes that eye read 10% less open. It closes sooner and
/// widens less (it reaches marks 3 and 4 only further open; with the default marks 0.97 takes a full widen to about
/// 60%). 1.0 changes nothing.
///
/// A fitted eye without room to widen (see widen_room), while the other fitted eye has room, takes the other eye's
/// value whenever it reads at or above its own open reading (open_reading, where its own lid reaches relaxed open) (widening is almost always both eyes), but
/// never less than relaxed open (the other eye blinking or winking does not close it); below its open reading it
/// follows its own lid. Its own scale then applies. Neither with room: no widening.
///
/// An eye without an eye fit keeps the lid marks: its raw openness times its scale, widening between
/// --lid-widen-start and --lid-wide (--lid-widen does not apply, having no measured open reading to start from).
#[cfg(test)]
fn lid_inputs(openness: [f32; 2], vertical: f32, scales: [f32; 2], settings: &Settings) -> [f32; 2] {
    lid_inputs_with(openness, vertical, scales, settings, settings.lid_fit())
}

/// lid_inputs with these eye fits (fits_at's, for where the eyes look).
fn lid_inputs_with(
    openness: [f32; 2],
    vertical: f32,
    scales: [f32; 2],
    settings: &Settings,
    fits: [Option<LidFit>; 2],
) -> [f32; 2] {
    let own = [0, 1].map(|eye| fits[eye].as_ref().map(|fit| fitted_lid(openness[eye], vertical, fit, settings)));
    [0, 1].map(|eye| {
        let (Some(fit), Some(value)) = (&fits[eye], own[eye]) else {
            return openness[eye] * scales[eye];
        };
        let other = 1 - eye;
        let borrowed = match (&fits[other], own[other]) {
            (Some(other_fit), Some(other_value))
                if !widen_room(fit, settings.lid_widen)
                    && widen_room(other_fit, settings.lid_widen)
                    && openness[eye] >= open_reading(fit, vertical) =>
            {
                Some(other_value.max(settings.lid_open))
            }
            _ => None,
        };
        borrowed.unwrap_or(value) * scales[eye]
    })
}

/// The eye fits for a sample with the eyes at `vertical` (-1..1): as fitted, but for the eyes in `extended` (those
/// without the eye camera's eyelid) further than LID_DOWN_FROM_DEG down, where the expected open reading carries on
/// falling by LID_DOWN_PER_DEG a degree (see LID_OPEN_SNAP_RAMP). expected_open holds the down reading from 15° down, so
/// that lower reading stands in for it there, and its own floor (half the straight-ahead reading) still applies. Only
/// for an eye that can't widen (widen_room: --lid-widen off, or an open reading near the openness ceiling, as on SteamOS
/// 0.4.3 where it reads 1.000): the expected open reading is also where widening starts (fitted_lid), and lowering it
/// made an eye with room to widen go out fully widened looking 24° down at a reading of 0.80.
fn fits_at(settings: &Settings, vertical: f32, extended: [bool; 2]) -> [Option<LidFit>; 2] {
    let beyond = -vertical * 45.0 - LID_DOWN_FROM_DEG;
    let fits = settings.lid_fit();
    std::array::from_fn(|eye| {
        fits[eye].map(|fit| {
            if !extended[eye] || beyond <= 0.0 || widen_room(&fit, settings.lid_widen) {
                return fit;
            }
            LidFit {
                down: expected_open(&fit, vertical) - LID_DOWN_PER_DEG * beyond,
                ..fit
            }
        })
    })
}

/// Blend the two eyelids together in proportion to how close they already are:
/// equal lids stay equal, small asymmetries fade out, and a wink (large difference) is left alone.
fn sync_lids([left, right]: [f32; 2], threshold: f32) -> [f32; 2] {
    if threshold <= 0.0 {
        return [left, right];
    }
    let weight = (1.0 - (left - right).abs() / threshold).clamp(0.0, 1.0);
    let average = (left + right) / 2.0;
    [left + weight * (average - left), right + weight * (average - right)]
}

/// Close both eyes when one is `shut` and the other's eyelid is below `below`: a blink the Frame caught
/// fully in one eye only. A wink, with the other eye open, passes through. 0 disables.
fn sync_blinks(shut: [bool; 2], lids: [f32; 2], below: f32) -> [bool; 2] {
    let [left, right] = shut;
    if below > 0.0 && ((left && lids[1] < below) || (right && lids[0] < below)) {
        [true; 2]
    } else {
        shut
    }
}

/// Whether each eye's gaze is reliable enough to use: both variances of its own (pre-fusion) estimate
/// must be at most `limit`. A missing or non-finite covariance counts as unreliable. 0 disables.
fn gaze_quality(data: &EyeData, limit: f32) -> [bool; 2] {
    if limit <= 0.0 {
        return [true; 2];
    }
    data.pre_fusion_covariance.map(|[x, y, _]| x <= limit && y <= limit)
}

/// The six gaze values to send (left x/y, right x/y, combined x/y) from the same layout of readings.
/// Each eye wobbles on its own (L/R changes correlate only ~0.35), so both share the combined gaze
/// unless --independent-eyes is given. An eye with unreliable gaze is left out of the combined gaze and the other eye
/// stands in for it. With --independent-eyes each eye looks the combined way, turned in by half of VERGENCE_DEG (the
/// Frame's own per-eye x is no good for that), and keeps its own up / down; an unreliable eye takes the other's.
fn choose_gaze(angles: [f32; 6], reliable: [bool; 2], independent: bool) -> [f32; 6] {
    let [left_x, left_y, right_x, right_y, x, y] = angles;
    let [x, y] = match reliable {
        [true, false] => [left_x, left_y],
        [false, true] => [right_x, right_y],
        _ => [x, y],
    };
    if independent {
        let [left_y, right_y] = match reliable {
            [true, false] => [left_y, left_y],
            [false, true] => [right_y, right_y],
            _ => [left_y, right_y],
        };
        let half = VERGENCE_DEG / 2.0 / 45.0;
        [(x + half).clamp(-1.0, 1.0), left_y, (x - half).clamp(-1.0, 1.0), right_y, x, y]
    } else {
        [x, y, x, y, x, y]
    }
}

/// With --independent-eyes (`gaze` from choose_gaze), each eye's sideways gaze moved `own` of the
/// way (--own-eye-gaze) to its own as Valve reads it in `angles`; an eye that isn't `usable` takes the other's, as in
/// choose_gaze. Up / down and the combined gaze are left as they are, and 0 leaves everything exactly as it is.
fn own_eye_gaze(gaze: [f32; 6], angles: [f32; 6], usable: [bool; 2], own: f32) -> [f32; 6] {
    if own <= 0.0 {
        return gaze;
    }
    let own_x = match usable {
        [true, false] => [angles[0]; 2],
        [false, true] => [angles[2]; 2],
        _ => [angles[0], angles[2]],
    };
    let mut gaze = gaze;
    for eye in 0..2 {
        gaze[2 * eye] = (1.0 - own) * gaze[2 * eye] + own * own_x[eye];
    }
    gaze
}

/// Map Frame eye openness onto VRCFT EyeLid, where 0 is closed, 0.75 relaxed open and 1 widened.
/// A held-closed eye reads ~0.2 on the Frame rather than 0, hence the closed threshold.
/// A relaxed eye wanders between ~0.75 and ~0.9, so widening only starts past a deadzone.
fn lid_to_vrcft(openness: f32, settings: &Settings) -> f32 {
    let Settings {
        lid_closed,
        lid_open,
        lid_widen_start,
        lid_wide,
        ..
    } = *settings;
    if openness <= lid_open {
        0.75 * ((openness - lid_closed) / (lid_open - lid_closed)).clamp(0.0, 1.0)
    } else if openness > lid_widen_start && lid_wide > lid_widen_start {
        let widen = (openness - lid_widen_start) / (lid_wide - lid_widen_start);
        0.75 + 0.25 * widen.clamp(0.0, 1.0)
    } else {
        0.75
    }
}

struct EyeSource {
    map: MmapMut,
    path: PathBuf,
    inode: u64,
    layout: ShmLayout,
    // The sequence of the last record read (before the first, the one there when first asked), so a sample published
    // while the one before was being processed is read at once; None until the first call.
    last_sequence: Option<u32>,
    // Samples the eye server published that were not read (the sequence moved on by more than one), since take_missed.
    missed: u32,
}

struct MutexGuard(*mut libc::pthread_mutex_t);

impl Drop for MutexGuard {
    fn drop(&mut self) {
        unsafe { libc::pthread_mutex_unlock(self.0) };
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct EyeData {
    sample_time: f64,
    gaze: [[f32; 3]; 2],
    // Diagonal of each eye's gaze covariance, after and before stereo fusion.
    gaze_covariance: [[f32; 3]; 2],
    fixation_point: [f32; 3],
    pre_fusion_gaze: [[f32; 3]; 2],
    pre_fusion_covariance: [[f32; 3]; 2],
    openness: [f32; 2],
    // Not yet understood; only recorded.
    extra: [f32; 8],
}

impl EyeData {
    fn is_finite(&self) -> bool {
        self.sample_time.is_finite()
            && self.gaze.iter().flatten().all(|value| value.is_finite())
            && self.fixation_point.iter().all(|value| value.is_finite())
            && self.openness.iter().all(|value| value.is_finite())
    }
}

enum Next {
    /// Nothing new within the timeout.
    Waiting,
    /// A new record, but the eye tracker is not producing.
    Stopped,
    Sample(EyeData),
}

impl EyeSource {
    fn open() -> Result<Self, Box<dyn Error>> {
        Self::open_at(Path::new(SOURCE))
    }

    /// Map the eye server's shared memory at `path`. The version is read (without writing anything) before the file
    /// is mapped, so a version this does not know is never written to.
    fn open_at(path: &Path) -> Result<Self, Box<dyn Error>> {
        let shown = path.display();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| format!("{shown}: {error}"))?;
        let metadata = file.metadata()?;
        let mut header = [0; 4];
        std::os::unix::fs::FileExt::read_exact_at(&file, &mut header, 0)
            .map_err(|_| format!("{shown}: shared memory is too small"))?;
        let layout = shm_layout(u32::from_le_bytes(header))?;
        if metadata.len() < layout.size as u64 {
            return Err(format!("{shown}: shared memory is too small").into());
        }
        let map = unsafe { MmapOptions::new().len(layout.size).map_mut(&file)? };
        let source = Self {
            map,
            path: path.to_owned(),
            inode: metadata.ino(),
            layout,
            last_sequence: None,
            missed: 0,
        };
        let control = source.control();
        let version = u32::from_le(unsafe { ptr::read_volatile(&raw const (*control).version) });
        if version != layout.version {
            // Rewritten by a restarting eye server between the read and the mapping.
            return Err(shm_layout(version).map_or_else(
                |error| error,
                |_| format!("{shown}: the shared-memory version changed while opening it"),
            )
            .into());
        }
        if u32::from_le(unsafe { ptr::read_volatile(&raw const (*control).initialized) }) != 1 {
            return Err("eye shared memory is not initialized".into());
        }
        Ok(source)
    }

    /// True when the path now points at a different file (or none) than the one we mapped, or the eye server rewrote
    /// the same file as another version.
    fn is_stale(&self) -> bool {
        self.version_changed() || fs::metadata(&self.path).map_or(true, |metadata| metadata.ino() != self.inode)
    }

    /// True when the file no longer says the version it was opened as.
    fn version_changed(&self) -> bool {
        u32::from_le(unsafe { ptr::read_volatile(&raw const (*self.control()).version) }) != self.layout.version
    }

    fn control(&self) -> *const ShmControl {
        self.map.as_ptr().cast()
    }

    /// The "Track Dominant Eye Only" setting (see parse_dominant_eye; Some(None) in a version without it). Only read,
    /// without the lock: a client sets it, not the eye server, so a read is only torn while the setting changes, and
    /// it is read twice and must say the same both times.
    fn dominant_eye(&self) -> Option<Option<DominantEye>> {
        let Some(offset) = self.layout.dominant_eye else {
            return Some(None);
        };
        let read = || -> [u8; 5] {
            // The layout's offset lies within the mapping (checked at compile time against its size).
            std::array::from_fn(|i| unsafe { ptr::read_volatile(self.map.as_ptr().add(offset + i)) })
        };
        let first = read();
        (read() == first).then(|| parse_dominant_eye(first)).flatten()
    }

    fn control_mut(&mut self) -> *mut ShmControl {
        self.map.as_mut_ptr().cast()
    }

    fn lock(&mut self) -> io::Result<MutexGuard> {
        let mutex = unsafe { (&raw mut (*self.control_mut()).metadata_mutex).cast() };
        let code = unsafe { libc::pthread_mutex_lock(mutex) };
        if code == libc::EOWNERDEAD {
            let result = unsafe { libc::pthread_mutex_consistent(mutex) };
            if result != 0 {
                unsafe { libc::pthread_mutex_unlock(mutex) };
                return Err(io::Error::from_raw_os_error(result));
            }
        } else if code != 0 {
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(MutexGuard(mutex))
    }

    /// Wait up to `timeout` for the eye server's next sample. The server writes the record and bumps the sequence
    /// while holding metadata_mutex, and the record is copied out under the same mutex, so it is never torn.
    ///
    /// The eye server publishes a frame only if a sample was requested by then, and clears the request with it (read
    /// off its publish routine). So the next sample is requested in the same lock that copies this one out, and one
    /// published while this one is processed and sent is read at once on the next call. Requesting it only when the
    /// next call started lost every other frame (90 -> 45 a second) whenever waking up, processing and sending took
    /// longer than a frame (11.1 ms). The first call after opening still waits for a new sample rather than return the
    /// one already there.
    fn next(&mut self, timeout: Duration) -> io::Result<Next> {
        // Rewritten as another version: nothing is written to it (not even the lock), and is_stale() has it reopened.
        if self.version_changed() {
            return Ok(Next::Stopped);
        }
        let sequence_ptr = unsafe { &raw const (*self.control()).sequence };
        let guard = self.lock()?;
        let sequence = unsafe { ptr::read_volatile(sequence_ptr) };
        let seen = *self.last_sequence.get_or_insert(sequence);
        if sequence != seen {
            // Published while the last sample was being processed
            let next = self.take(sequence);
            drop(guard);
            return Ok(next);
        }
        let request_ptr = unsafe { &raw mut (*self.control_mut()).metadata_requested };
        unsafe { ptr::write_volatile(request_ptr, 1) };
        drop(guard);

        let timespec = libc::timespec {
            tv_sec: timeout.as_secs() as libc::time_t,
            tv_nsec: timeout.subsec_nanos() as libc::c_long,
        };
        let result = unsafe {
            libc::syscall(
                libc::SYS_futex,
                sequence_ptr,
                libc::FUTEX_WAIT,
                seen,
                &timespec as *const libc::timespec,
            )
        };
        if result == -1 {
            let error = io::Error::last_os_error();
            if !matches!(
                error.raw_os_error(),
                Some(libc::EAGAIN | libc::EINTR | libc::ETIMEDOUT)
            ) {
                return Err(error);
            }
        }

        let guard = self.lock()?;
        let sequence = unsafe { ptr::read_volatile(sequence_ptr) };
        let next = if sequence != seen { self.take(sequence) } else { Next::Waiting };
        drop(guard);
        Ok(next)
    }

    /// Copy out the record the eye server published as `sequence`, and request the next sample. Called with
    /// metadata_mutex held.
    fn take(&mut self, sequence: u32) -> Next {
        // The layout's record offset lies within the mapping (checked at compile time against its size).
        let record_ptr = unsafe { self.map.as_ptr().add(self.layout.eye_data) }.cast::<EyeDataMmap>();
        let record = unsafe { ptr::read_unaligned(record_ptr) };
        let request_ptr = unsafe { &raw mut (*self.control_mut()).metadata_requested };
        unsafe { ptr::write_volatile(request_ptr, 1) };
        if let Some(last) = self.last_sequence {
            let jump = sequence.wrapping_sub(last);
            // A larger jump (or one back) is the sequence starting over, not samples gone by
            if (2..=MAX_MISSED_JUMP).contains(&jump) {
                self.missed = self.missed.saturating_add(jump - 1);
            }
        }
        self.last_sequence = Some(sequence);
        decode(record)
    }

    /// The samples the eye server published that were not read, since the last call.
    fn take_missed(&mut self) -> u32 {
        std::mem::take(&mut self.missed)
    }
}

/// Which eye alone the Frame tracks while "Track Dominant Eye Only" is on. Its fused gaze of both eyes is then
/// that eye's (the other eye's fused gaze is a copy, about 0.15° off), while each eye's gaze before fusion and its
/// openness are still its own.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DominantEye {
    Left,
    Right,
}

impl DominantEye {
    fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// The setting's 5 bytes (a flag, then the eye as a little-endian i32), as they are in the shared memory: Some(None)
/// while it is off, Some(Some(eye)) while it is on, None for anything else, such as a read torn by the setting changing
/// halfway or a meaning that has changed.
fn parse_dominant_eye(bytes: [u8; 5]) -> Option<Option<DominantEye>> {
    let eye = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    match (bytes[0], eye) {
        (0, -1..=1) => Some(None),
        (1, 0) => Some(Some(DominantEye::Left)),
        (1, 1) => Some(Some(DominantEye::Right)),
        _ => None,
    }
}

/// Whether the Frame's openness is saturated: a relaxed open eye reading 1.000 (see SATURATION_WINDOW).
#[derive(Default)]
struct Saturation {
    // Whole seconds of sample time, each with its samples with both eyes open and how many of those read saturated.
    seconds: VecDeque<(i64, u32, u32)>,
    open: u32,
    saturated: u32,
    last_time: Option<f64>,
    on: bool,
}

impl Saturation {
    fn add(&mut self, data: &EyeData) {
        let mut time = data.sample_time;
        if let Some(last) = self.last_time {
            if time < last - 1.0 {
                // The eye server's clock started over
                self.seconds.clear();
                self.open = 0;
                self.saturated = 0;
            } else if time < last {
                // A sample a few ms out of order (Smoother::advance allows for it too): count it as the newest
                // second, so the window keeps its history instead of starting the warm-up over
                time = last;
            }
        }
        self.last_time = Some(time);
        let second = time.floor() as i64;
        while let Some(&(start, open, saturated)) = self.seconds.front() {
            if start > second - SATURATION_WINDOW {
                break;
            }
            self.seconds.pop_front();
            self.open -= open;
            self.saturated -= saturated;
        }
        if data.openness.iter().all(|openness| *openness >= SATURATION_OPEN) {
            let saturated = u32::from(data.openness.iter().any(|openness| *openness >= SATURATED_READING));
            match self.seconds.back_mut() {
                Some((start, open, count)) if *start == second => {
                    *open += 1;
                    *count += saturated;
                }
                _ => self.seconds.push_back((second, 1, saturated)),
            }
            self.open += 1;
            self.saturated += saturated;
        }
        if self.open >= SATURATION_MIN_SAMPLES {
            let share = f64::from(self.saturated) / f64::from(self.open);
            if share > SATURATION_ON {
                self.on = true;
            }
        }
    }
}

/// The sample in a record the eye server published, the same for every version.
fn decode(record: EyeDataMmap) -> Next {
    if record.producer_state == 1 {
        Next::Sample(EyeData {
            sample_time: record.sample_time,
            gaze: record.gaze_direction,
            gaze_covariance: record.gaze_covariance_diag,
            fixation_point: record.fixation_point,
            pre_fusion_gaze: record.pre_fusion_gaze,
            pre_fusion_covariance: record.pre_fusion_cov_diag,
            openness: record.openness,
            extra: record.estimate_extra,
        })
    } else {
        Next::Stopped
    }
}

/// The eye server's shared memory, kept open while it can be read. While it can't (SteamVR not started yet, an
/// unsupported version, replaced by the eye server, ...), frameeyeosc keeps running: it is tried again every
/// REOPEN_INTERVAL, and `error` says why, for the status file and so the panel.
struct EyeReader {
    path: PathBuf,
    source: Option<EyeSource>,
    // Why the shared memory can't be read; None while it can.
    error: Option<String>,
    next_open: Instant,
    // The eye "Track Dominant Eye Only" has the Frame track alone, as last read; None while it is off, or the
    // shared memory can't be read or has no such setting (version 4).
    dominant_eye: Option<DominantEye>,
}

impl EyeReader {
    fn new(path: &Path, now: Instant) -> Self {
        Self {
            path: path.to_owned(),
            source: None,
            error: None,
            next_open: now,
            dominant_eye: None,
        }
    }

    /// Read the "Track Dominant Eye Only" setting again (a read that can't be trusted keeps the last one). Returns what
    /// to log when it changed while the shared memory is open.
    fn refresh_dominant_eye(&mut self) -> Option<String> {
        let now = match &self.source {
            Some(source) => source.dominant_eye().unwrap_or(self.dominant_eye),
            None => None,
        };
        if now == self.dominant_eye {
            return None;
        }
        self.dominant_eye = now;
        self.source.as_ref()?;
        Some(match now {
            Some(eye) => format!("Track Dominant Eye Only is on: the Frame tracks the {} eye alone", eye.name()),
            None => "Track Dominant Eye Only is off".to_owned(),
        })
    }

    /// Open the shared memory if it isn't open and a try is due. Returns what to log: the version once it is open, or
    /// why it can't be, only when that reason is new (not every second).
    fn open_if_due(&mut self, now: Instant) -> Option<String> {
        if self.source.is_some() || now < self.next_open {
            return None;
        }
        match EyeSource::open_at(&self.path) {
            Ok(source) => {
                let line = format!("Reading {} (version {})", self.path.display(), source.layout.version);
                self.source = Some(source);
                self.error = None;
                Some(line)
            }
            Err(error) => {
                let error = error.to_string();
                self.next_open = now + REOPEN_INTERVAL;
                if self.error.as_ref() == Some(&error) {
                    return None;
                }
                let line = format!(
                    "Can't read eye data ({error}); retrying every {} s",
                    REOPEN_INTERVAL.as_secs()
                );
                self.error = Some(error);
                Some(line)
            }
        }
    }

    /// Let go of a shared memory that was replaced; the next open_if_due opens the new one.
    fn close(&mut self, now: Instant) {
        self.source = None;
        self.next_open = now;
    }
}

/// Where OSC goes: a fixed host, or the PC that Steam Link is currently streaming from.
#[derive(Clone, PartialEq)]
enum Target {
    Fixed { host: String, port: u16 },
    SteamLink { port: u16 },
}

impl Target {
    fn of(settings: &Settings) -> Self {
        let port = settings.port();
        if settings.host == "auto" {
            Self::SteamLink { port }
        } else {
            Self::Fixed {
                host: settings.host.clone(),
                port,
            }
        }
    }
}

// At most one "failed" / "works again" pair of lines this often, so a flapping link can't log a line per packet.
const SEND_LOG_COOLDOWN: Duration = Duration::from_secs(5);

/// Whether sending works, so a failure (no network yet, say) is logged when it starts and when it
/// ends, and never stops the process.
#[derive(Default)]
struct SendHealth {
    failing: Option<String>,
    // The current failure was logged (so its end is too).
    logged: bool,
    // When the last "failed" line went out, and the changes not logged since.
    last_logged: Option<Instant>,
    quiet: u32,
}

impl SendHealth {
    /// Note how one send went; returns the line to log, if any. "Connection refused" (nothing
    /// listening on the PC, e.g. VRChat closed) is neither a failure nor a recovery: it comes back
    /// on every other packet.
    fn record(&mut self, now: Instant, addr: SocketAddr, result: &io::Result<usize>) -> Option<String> {
        match result {
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => None,
            Err(error) => {
                let reason = error.to_string();
                let changed = self.failing.as_ref() != Some(&reason);
                if changed {
                    self.failing = Some(reason.clone());
                    self.logged = false;
                }
                if self.logged {
                    return None;
                }
                if self.last_logged.is_some_and(|last| now.duration_since(last) < SEND_LOG_COOLDOWN) {
                    self.quiet += u32::from(changed);
                    return None;
                }
                self.logged = true;
                self.last_logged = Some(now);
                let quiet = std::mem::take(&mut self.quiet);
                let note = if quiet > 0 { format!(" ({quiet} more changes in the last few seconds not logged)") } else { String::new() };
                Some(format!("Sending OSC to {addr} failed ({reason}); retrying with every sample{note}"))
            }
            Ok(_) => {
                self.failing.take()?;
                // Only the end of a failure that was logged; the others are counted
                if std::mem::take(&mut self.logged) {
                    Some(format!("Sending OSC to {addr} works again"))
                } else {
                    self.quiet += 1;
                    None
                }
            }
        }
    }
}

/// Datagrams dropped because the network could not take them at once (the socket's send buffer was full, say while
/// Steam Link's video fills the Wi-Fi). Sending never waits, so a busy network can't hold up reading the eye tracker;
/// a dropped datagram is counted, and logged at most once every DROP_LOG_INTERVAL.
#[derive(Default)]
struct Drops {
    // When each drop of the last RATE_WINDOW happened.
    times: VecDeque<Instant>,
    // Drops not logged yet, and when the first of them happened.
    unlogged: u32,
    first_unlogged: Option<Instant>,
    last_logged: Option<Instant>,
}

impl Drops {
    /// Count a dropped datagram to `addr`; returns the line to log, if one is due.
    fn record(&mut self, now: Instant, addr: SocketAddr) -> Option<String> {
        self.times.push_back(now);
        self.prune(now);
        self.unlogged += 1;
        let first = *self.first_unlogged.get_or_insert(now);
        if self.last_logged.is_some_and(|last| now.duration_since(last) < DROP_LOG_INTERVAL) {
            return None;
        }
        self.last_logged = Some(now);
        self.first_unlogged = None;
        let count = std::mem::take(&mut self.unlogged);
        Some(format!(
            "Dropped {count} datagram{} to {addr} over {:.0} s: the network was too busy to take {} at once \
             (said at most once a minute)",
            if count == 1 { "" } else { "s" },
            now.duration_since(first).as_secs_f32(),
            if count == 1 { "it" } else { "them" },
        ))
    }

    /// Drops in the last RATE_WINDOW.
    fn per_second(&self, now: Instant) -> f32 {
        self.times.iter().filter(|time| now.duration_since(**time) < RATE_WINDOW).count() as f32
    }

    fn prune(&mut self, now: Instant) {
        while self.times.front().is_some_and(|time| now.duration_since(*time) >= RATE_WINDOW) {
            self.times.pop_front();
        }
    }
}

/// UDP sender that re-resolves its target periodically and reconnects when it changes, or when the route to it
/// now starts from another local address.
struct Output {
    target: Target,
    socket: Option<(UdpSocket, SocketAddr)>,
    last_resolve: Option<Instant>,
    // When the route to the target was last checked (see check_route), and whether a send failing or working again
    // asks for the next check at once.
    last_route_check: Option<Instant>,
    route_check_due: bool,
    health: SendHealth,
    drops: Drops,
    // Why the socket to the target could not be set up, or the host could not be looked up, so each
    // is logged once per reason.
    connect_error: Option<String>,
    resolve_error: Option<String>,
    // The OSC message being sent, its buffer kept from one message to the next.
    packet: Vec<u8>,
    // lan_only: a fixed host outside the home network table is refused (see dest). The Steam Link PC is only warned
    // about (its addresses over the wireless adapter are not checked yet).
    lan_only: bool,
    // Why the target is not sent to (dest::refusal, or "broadcast refused"), while it is refused; logged once each.
    refused: Option<&'static str>,
    // The Steam Link PC warned about being outside the table, so each address is logged once.
    warned: Option<IpAddr>,
    // Said after the address in the log lines of a sender other than the main output ("" for the main one, whose lines
    // stay as they were).
    label: String,
    // Tests: every datagram handed to the socket, in order, while Some (what was sent, whatever the loopback later
    // drops under load).
    #[cfg(test)]
    log: Option<Vec<Vec<u8>>>,
}

impl Output {
    fn new(target: Target) -> Self {
        Self {
            target,
            socket: None,
            last_resolve: None,
            last_route_check: None,
            route_check_due: false,
            health: SendHealth::default(),
            drops: Drops::default(),
            connect_error: None,
            resolve_error: None,
            packet: Vec::new(),
            lan_only: true,
            refused: None,
            warned: None,
            #[cfg(test)]
            log: None,
            label: String::new(),
        }
    }

    /// Switch to another target, looking it up on the next refresh instead of up to 5 s later.
    fn set_target(&mut self, target: Target) {
        if target != self.target {
            self.target = target;
            self.last_resolve = None;
        }
    }

    /// Take the lan_only setting; a change looks the target up again at the next refresh, so a public address is
    /// refused or allowed at once.
    fn set_lan_only(&mut self, lan_only: bool) {
        if lan_only != self.lan_only {
            self.lan_only = lan_only;
            self.last_resolve = None;
        }
    }

    /// The kind of address the target is (see dest), while there is one to send to.
    fn net(&self) -> Option<dest::Net> {
        self.addr().map(|addr| dest::classify(addr.ip()))
    }

    /// What keeps the target from being sent to, if anything, short (for status.json): it can't be looked up or
    /// connected to, there is no Steam Link PC, or sending fails. A refused address is in `refused` instead.
    fn problem(&self) -> Option<String> {
        if let Some(reason) = &self.resolve_error {
            return Some(format!("could not resolve: {reason}"));
        }
        if let Some(reason) = &self.connect_error {
            return Some(format!("can't send yet: {reason}"));
        }
        if self.socket.is_none() && self.refused.is_none() && matches!(self.target, Target::SteamLink { .. }) {
            return Some("no Steam Link".into());
        }
        self.health.failing.as_ref().map(|reason| format!("sending failed: {reason}"))
    }

    /// Look the target up again, and check the route to it, when due. Never fails: without a network the socket
    /// stays unset and the next look-up (RESOLVE_INTERVAL later) tries again.
    fn refresh(&mut self) {
        let now = Instant::now();
        // A fixed host is looked up once (like before the config file existed) unless that failed.
        let settled = matches!(self.target, Target::Fixed { .. }) && self.socket.is_some();
        if self.last_resolve.is_none_or(|resolved| !settled && now.duration_since(resolved) >= RESOLVE_INTERVAL) {
            self.look_up(now);
        }
        // Even when the target stays the same, the network under it can change. A send failing or working again asks
        // for a check sooner, but not more than once every ROUTE_CHECK_MIN (sends that keep flipping between the two
        // would otherwise make a socket at every sample)
        let since = |checked: Instant| now.duration_since(checked);
        if self.last_route_check.is_none_or(|checked| {
            since(checked) >= RESOLVE_INTERVAL || (self.route_check_due && since(checked) >= ROUTE_CHECK_MIN)
        }) {
            self.check_route(now);
        }
    }

    /// Look the target up and connect to it if it moved.
    fn look_up(&mut self, now: Instant) {
        self.last_resolve = Some(now);
        let label = &self.label;
        let wanted = match &self.target {
            Target::Fixed { host, port } => match (host.as_str(), *port).to_socket_addrs() {
                Ok(addrs) => {
                    if self.resolve_error.take().is_some() {
                        eprintln!("Resolved {host} again");
                    }
                    // The first address the home network table allows (in the order looked up), checked at every look-up
                    match dest::pick(addrs, self.lan_only) {
                        Ok((addr, _)) => {
                            self.refused = None;
                            Some(addr)
                        }
                        Err(None) => None,
                        Err(Some(reason)) => {
                            if self.refused != Some(reason) {
                                let hint = if reason == "public address" {
                                    " outside the home network, and lan_only is on"
                                } else {
                                    ""
                                };
                                status::log_error(&format!(
                                    "Not sending to {host}:{port}{label}: {reason}{hint}; checking again every {} s",
                                    RESOLVE_INTERVAL.as_secs()
                                ));
                                self.refused = Some(reason);
                            }
                            None
                        }
                    }
                }
                Err(error) => {
                    let reason = error.to_string();
                    if self.resolve_error.as_ref() != Some(&reason) {
                        status::log_error(&format!(
                            "Could not resolve {host}: {reason}; retrying every {} s",
                            RESOLVE_INTERVAL.as_secs()
                        ));
                        self.resolve_error = Some(reason);
                    }
                    None
                }
            },
            Target::SteamLink { port } => {
                let peer = steam_link_peer();
                // Only warned about, never refused, until the addresses Steam Link uses over its wireless adapter and
                // Wi-Fi have been checked on hardware
                let outside = |ip: &IpAddr| !matches!(dest::classify(*ip), dest::Net::Lan | dest::Net::Vpn);
                if let Some(ip) = peer.filter(outside)
                    && self.warned != Some(ip)
                {
                    eprintln!("The Steam Link PC {ip}{label} is outside the home network ranges; sending to it anyway");
                    self.warned = Some(ip);
                }
                self.refused = None;
                peer.map(|ip| SocketAddr::new(ip, *port))
            }
        };
        if wanted == self.socket.as_ref().map(|(_, addr)| *addr) {
            return;
        }
        self.socket = match wanted {
            Some(addr) => match connect(addr) {
                Ok(socket) => {
                    eprintln!("Sending OSC to {addr}{}", self.label);
                    self.connect_error = None;
                    self.refused = None;
                    self.health = SendHealth::default();
                    // A new socket starts from the current route
                    self.last_route_check = Some(now);
                    self.route_check_due = false;
                    Some((socket, addr))
                }
                // e.g. "Network is unreachable" while Wi-Fi comes up after boot
                // Sockets never set SO_BROADCAST, so the system refuses a subnet's broadcast address
                Err(error) if error.raw_os_error() == Some(libc::EACCES) => {
                    if self.refused != Some("broadcast refused") {
                        status::log_error(&format!(
                            "Not sending to {addr}{}: broadcast refused ({error}); checking again every {} s",
                            self.label,
                            RESOLVE_INTERVAL.as_secs()
                        ));
                        self.refused = Some("broadcast refused");
                    }
                    self.connect_error = None;
                    None
                }
                Err(error) => {
                    let reason = error.to_string();
                    if self.connect_error.as_ref() != Some(&reason) {
                        status::log_error(&format!(
                            "Can't send OSC to {addr}{} yet ({reason}); retrying every {} s",
                            self.label,
                            RESOLVE_INTERVAL.as_secs()
                        ));
                        self.connect_error = Some(reason);
                    }
                    None
                }
            },
            None if matches!(self.target, Target::SteamLink { .. }) => {
                status::log_error(&format!("No Steam Link connection found{}; waiting for one", self.label));
                None
            }
            None => None,
        };
    }

    /// Reconnect when the route to the target now starts from another local address than the socket's. A connected
    /// UDP socket keeps the source address chosen when it connected: after the Frame moves to another network (home
    /// Wi-Fi to the Steam Link adapter, say) it would go on sending "successfully" from an address the new network
    /// doesn't route back, and nothing arrives. Costs one unsent socket per check, never one per sample. Without a
    /// route (the network is switching) the socket is kept, quietly, and checked again later.
    fn check_route(&mut self, now: Instant) {
        self.last_route_check = Some(now);
        self.route_check_due = false;
        let Some((socket, addr)) = &self.socket else {
            return;
        };
        let addr = *addr;
        let Ok(current) = socket.local_addr().map(|local| local.ip()) else {
            return;
        };
        let Some(moved) = moved_source(current, &route_source(addr)) else {
            return;
        };
        // Should connecting fail after all, the old socket stays until the next check
        if let Ok(socket) = connect(addr) {
            eprintln!("Source address for {addr} changed from {current} to {moved}; reconnecting");
            self.socket = Some((socket, addr));
            self.connect_error = None;
            self.health = SendHealth::default();
        }
    }

    fn addr(&self) -> Option<SocketAddr> {
        self.socket.as_ref().map(|(_, addr)| *addr)
    }

    /// Send one message. A network error (unreachable, refused, no address yet...) is logged when it
    /// starts and ends, and never returned: the next sample simply tries again.
    fn send(&mut self, addr: &str, args: &[OscType]) -> Result<(), Box<dyn Error>> {
        if self.socket.is_none() {
            return Ok(());
        }
        osc::encode(addr, args, &mut self.packet);
        // Taken out while it is sent, as send_datagram borrows the whole sender
        let packet = std::mem::take(&mut self.packet);
        self.send_datagram(&packet);
        self.packet = packet;
        Ok(())
    }

    /// Send one OSC message with a single blob argument; errors as in `send`.
    fn send_blob(&mut self, addr: &str, blob: &[u8]) {
        if self.socket.is_none() {
            return;
        }
        osc::encode_blob(addr, blob, &mut self.packet);
        let packet = std::mem::take(&mut self.packet);
        self.send_datagram(&packet);
        self.packet = packet;
    }

    /// Send one datagram as it is (an encoded OSC message or a Live Link packet); errors as in `send`.
    fn send_datagram(&mut self, datagram: &[u8]) {
        let Some((socket, target)) = &self.socket else {
            return;
        };
        #[cfg(test)]
        if let Some(log) = &mut self.log {
            log.push(datagram.to_vec());
        }
        let (target, result) = (*target, socket.send(datagram));
        if let Some(line) = self.note(Instant::now(), target, &result) {
            // A failure to send is kept for the panel; its end, and dropped datagrams, are only logged
            if result.as_ref().is_err_and(|error| error.kind() != io::ErrorKind::WouldBlock) {
                status::log_error(&line);
            } else {
                eprintln!("{line}");
            }
        }
    }

    /// Note how sending one datagram to `target` went; returns the line to log, if any. A datagram the network could
    /// not take at once is dropped and counted, which is not a failure to send.
    fn note(&mut self, now: Instant, target: SocketAddr, result: &io::Result<usize>) -> Option<String> {
        match result {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => self.drops.record(now, target),
            _ => {
                let was_failing = self.health.failing.is_some();
                let line = self.health.record(now, target, result);
                // Sending starting to fail, or working again, can mean the network changed under the socket: check the
                // route at the next refresh rather than up to RESOLVE_INTERVAL later. Once per change, not per sample
                // ("refused" changes nothing).
                if self.health.failing.is_some() != was_failing {
                    self.route_check_due = true;
                }
                line
            }
        }
    }
}

/// The local address the system would send from to reach `addr` now: a socket connected to it (which sends nothing)
/// is given one. Fails without a route, e.g. "Network is unreachable" while the network switches.
fn route_source(addr: SocketAddr) -> io::Result<IpAddr> {
    let probe = UdpSocket::bind(if addr.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
    probe.connect(addr)?;
    Ok(probe.local_addr()?.ip())
}

/// The new source address, when a socket sending from `current` should be replaced given where the route goes now
/// (`route`, from route_source): only when there is a route and it starts from another address. Without one the
/// socket is kept.
fn moved_source(current: IpAddr, route: &io::Result<IpAddr>) -> Option<IpAddr> {
    match route {
        Ok(ip) if *ip != current && !ip.is_unspecified() => Some(*ip),
        _ => None,
    }
}

/// How many of these times fall in the last RATE_WINDOW (one second): a rate a second.
fn per_second(times: &VecDeque<Instant>) -> f32 {
    times.iter().filter(|time| time.elapsed() < RATE_WINDOW).count() as f32
}

/// A UDP socket connected to `addr` (connecting only sets where packets go; it fails without a route). It never
/// blocks: a datagram the network can't take at once is dropped (see Drops) rather than holding up the eye data.
/// It is never read, so its receive buffer is the smallest the system allows (asking for 0 gives that), and it never
/// sets SO_BROADCAST.
fn connect(addr: SocketAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(if addr.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
    let zero: libc::c_int = 0;
    // SAFETY: the option value is a c_int that outlives the call, and the descriptor is the socket's own. A failure
    // only leaves the default buffer.
    unsafe {
        libc::setsockopt(
            std::os::fd::AsRawFd::as_raw_fd(&socket),
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            (&raw const zero).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
    socket.connect(addr)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// The PC Steam Link is streaming from: the remote end of the `vrlink` client's connected UDP socket.
/// Over the bundled wireless adapter this is the PC's side of the direct link, not its home LAN address.
fn steam_link_peer() -> Option<IpAddr> {
    let inodes = vrlink_socket_inodes();
    if inodes.is_empty() {
        return None;
    }
    ["/proc/net/udp", "/proc/net/udp6"].iter().find_map(|path| {
        let table = fs::read_to_string(path).ok()?;
        connected_udp_peer(&table, &inodes)
    })
}

/// Socket inodes held by the Steam Link client process. Matched by executable name, because its
/// main thread renames itself (comm reads "vrlinkrunthread").
fn vrlink_socket_inodes() -> HashSet<u64> {
    let Ok(processes) = fs::read_dir("/proc") else {
        return HashSet::new();
    };
    processes
        .flatten()
        .filter(|process| {
            fs::read_link(process.path().join("exe"))
                .is_ok_and(|exe| exe.file_name().is_some_and(|name| name == "vrlink"))
        })
        .filter_map(|process| fs::read_dir(process.path().join("fd")).ok())
        .flatten()
        .flatten()
        .filter_map(|fd| {
            let link = fs::read_link(fd.path()).ok()?;
            link.to_str()?
                .strip_prefix("socket:[")?
                .strip_suffix(']')?
                .parse()
                .ok()
        })
        .collect()
}

/// Remote address of the first connected (state 01), non-loopback socket in a /proc/net/udp{,6}
/// table whose inode is in `inodes`.
fn connected_udp_peer(table: &str, inodes: &HashSet<u64>) -> Option<IpAddr> {
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (remote, state, inode) = (fields.get(2)?, fields.get(3)?, fields.get(9)?);
        if *state != "01" || !inodes.contains(&inode.parse().ok()?) {
            return None;
        }
        let ip = parse_proc_ip(remote.split(':').next()?)?;
        (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
    })
}

/// /proc/net writes addresses as 32-bit words in host (little-endian) byte order, in hex.
fn parse_proc_ip(hex: &str) -> Option<IpAddr> {
    if !hex.len().is_multiple_of(8) {
        return None;
    }
    let words = (0..hex.len() / 8)
        .map(|i| u32::from_str_radix(hex.get(i * 8..i * 8 + 8)?, 16).ok())
        .collect::<Option<Vec<u32>>>()?;
    match words[..] {
        [word] => Some(IpAddr::V4(Ipv4Addr::from(word.to_le_bytes()))),
        [_, _, _, _] => {
            let mut bytes = [0u8; 16];
            for (chunk, word) in bytes.chunks_mut(4).zip(&words) {
                chunk.copy_from_slice(&word.to_le_bytes());
            }
            let ip = Ipv6Addr::from(bytes);
            Some(ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4))
        }
        _ => None,
    }
}

// Like Steam Link's OSC sender, ±45° maps to ±1; +Y is up (VRCFT convention; checked on hardware 2026-11-03:
// looking up turns an avatar's eyes up through VRCFT, and through VRChat's own /tracking/eye/CenterVec too).
fn gaze_angles([x, y, z]: [f32; 3]) -> [f32; 2] {
    let scale = 4.0 / std::f32::consts::PI;
    [
        (x.atan2(-z) * scale).clamp(-1.0, 1.0),
        (y.atan2(-z) * scale).clamp(-1.0, 1.0),
    ]
}

/// Move each gaze pair's zero point to --gaze-offset-x/y, undo the headset's tilt (--gaze-roll-deg) around it,
/// and scale how far it goes from there; up and down have their own gains, and each eye's x may have its own zero
/// point and gain (the combined x always uses the shared ones). The defaults leave the gaze exactly as it is.
fn correct_gaze(angles: [f32; 6], settings: &Settings) -> [f32; 6] {
    let eye_offsets = [settings.gaze_offset_x_left, settings.gaze_offset_x_right];
    let eye_gains = [settings.gaze_gain_x_left, settings.gaze_gain_x_right];
    // Tilted by θ, looking along the headset's own level line reads as (d, d·tanθ); turning back by θ makes it level
    let (sin, cos) = settings.gaze_roll_deg.to_radians().sin_cos();
    let mut corrected = [0.0; 6];
    for pair in 0..3 {
        let offset = eye_offsets.get(pair).copied().flatten().unwrap_or(settings.gaze_offset_x);
        let gain_x = eye_gains.get(pair).copied().flatten().unwrap_or(settings.gaze_gain_x);
        let dx = angles[pair * 2] - offset;
        let dy = angles[pair * 2 + 1] - settings.gaze_offset_y;
        // No tilt: exactly the values from before there was one
        let (x, y) = if settings.gaze_roll_deg == 0.0 {
            (dx, dy)
        } else {
            (dx * cos + dy * sin, -dx * sin + dy * cos)
        };
        let gain_y = if y >= 0.0 {
            settings.gaze_gain_up
        } else {
            settings.gaze_gain_down
        };
        corrected[pair * 2] = (x * gain_x).clamp(-1.0, 1.0);
        corrected[pair * 2 + 1] = (y * gain_y).clamp(-1.0, 1.0);
    }
    corrected
}

/// The user's own gaze scale (--gaze-scale-left/right/up/down) on the gaze about to be sent (left x/y, right x/y,
/// combined x/y): looking left (x below 0) goes `gaze_scale_left` times as far from the fitted zero point, and so on.
///
/// Where: on the shared (combined) direction, once everything else is done (after the filters and, with
/// --independent-eyes, after the cross-eye gate). The combined x/y is scaled, and each eye moves by the same amount, so
/// whatever separates the eyes stays as it was: the fixed VERGENCE_DEG, an intentional cross-eye let through, each
/// eye's own share (--own-eye-gaze) and each eye's own up / down. After the filters, so they (the deadzone, how fast
/// the One Euro filter
/// loosens) and the eyelid fit's look up / down (`vertical`, taken before this) behave the same whatever the scale; a
/// gaze capture reads the raw gaze, so the eye fit never sees it either.
///
/// Like the fit's gains in `correct_gaze`, it multiplies the -1..1 scale (an angle: 1.0 = 45°), not its tangent.
/// All four at 1.0 return the gaze untouched, bit for bit.
fn scale_gaze(gaze: [f32; 6], settings: &Settings) -> [f32; 6] {
    let Settings {
        gaze_scale_left: left,
        gaze_scale_right: right,
        gaze_scale_up: up,
        gaze_scale_down: down,
        ..
    } = *settings;
    if !settings.gaze_scaled() {
        return gaze;
    }
    let scaled = |value: f32, below: f32, above: f32| {
        let scale = if value < 0.0 { below } else { above };
        if scale == 1.0 { value } else { (value * scale).clamp(-1.0, 1.0) }
    };
    let [x, y] = [gaze[4], gaze[5]];
    let shared = [scaled(x, left, right), scaled(y, down, up)];
    let mut out = gaze;
    for (index, value) in out.iter_mut().enumerate() {
        let axis = index % 2;
        let fused = [x, y][axis];
        // An eye looking the combined way (both eyes share it unless --independent-eyes) takes it exactly
        *value = if *value == fused { shared[axis] } else { (*value + (shared[axis] - fused)).clamp(-1.0, 1.0) };
    }
    out
}

/// One eye-server sample worked through the eyelid mapping and the filters.
struct Sample {
    openness: [f32; 2],
    // After each eye's scale: what the --lid-* thresholds are compared against.
    openness_scaled: [f32; 2],
    // Left x/y, right x/y and combined x/y in -1..1, before smoothing.
    raw_gaze: [f32; 6],
    // The same layout, as sent.
    gaze: [f32; 6],
    // The same, before the user's gaze scale (scale_gaze); equal to `gaze` while the scale is 1 on all sides. Only for
    // the panel's gaze dots.
    unscaled_gaze: [f32; 6],
    // VRCFT eyelids, as sent to VRChat.
    lids: [f32; 2],
    // Whether each eye's gaze passed the quality check.
    reliable: [bool; 2],
    // Whether the combined gaze was held (eyes mostly shut, or both eyes unreliable). Only the tests read
    // it now; a gaze capture judges its samples itself (capture::usable).
    #[cfg_attr(not(test), allow(dead_code))]
    gaze_held: bool,
    // The eye camera's squint and pupils, for the eyes they are used for.
    camera: CameraValues,
    // Where each eyelid came from, where the camera overrode the usual mix.
    lid_from: [LidFrom; 2],
    // Whether each eye's camera "closed" was taken as open because the eye server read the eye open and was sure of it
    // (see CAMERA_CLOSED_DOUBT_S); for the replay's summary.
    closed_overruled: [bool; 2],
    // Whether intentional cross-eye was let through (--independent-eyes; see CrossEye).
    cross_eye: bool,
    // Per eye: the camera's "closed" was held back, not a blink or a wink yet (see CloseGate). The replay reads it.
    #[cfg_attr(not(test), allow(dead_code))]
    close_held: [bool; 2],
    // Each brow raised with widening, 0..1 (brow_from_widen; None while it is off, and then nothing about brows goes
    // out).
    brows: Option<[f32; 2]>,
    // Per eye: open for a gaze capture by its pupil alone (Smoother::pupil_open, PupilSeen). Nothing sent goes by it.
    pupil_open: [bool; 2],
    // Where the gaze came from with gaze_source "pupil" and a map; None otherwise (the eye server's, as always).
    gaze_in_use: Option<pupil::InUse>,
    // ...still easing from the source before (pupil.rs's blend), not yet that source's own.
    gaze_blending: bool,
    // With gaze_source "eyeball" (and the cameras' calibration): each eye's own direction from its filter (degrees,
    // before its map; None while it has none fresh, or its filter has not settled yet: eyeball::SETTLED_ELLIPSE_FRAMES),
    // for the gaze captures that fit its map (eyeball_map.rs).
    eyeball_eyes: [Option<[f32; 2]>; 2],
    // For the panel's gaze error check: the combined gaze after every step that reads the eyes (the correction, the
    // pupils, the doubt about one low eye and the hold while the eyes are shut, ...) but before any smoothing (despike
    // and the filters) and before the user's gaze scale; the same with smoothing on or off. Nothing sent goes by it.
    measure_gaze: [f32; 2],
    // ...held there (the eyes shut, or both unreliable).
    measure_held: bool,
    // The gaze source in use's own gaze, all six (left x/y, right x/y, combined x/y; -1..1), as every step that reads
    // the eyes has it (the eye fit, the far-down hold, the gaze guard, the camera source, one unreliable eye standing
    // in, the hold while the eyes are shut, each eye's own share and intentional cross-eye with independent eyes) but
    // before any smoothing (despike and the filters) and the user's gaze scale: the gaze sent with smoothing off,
    // before the scale (its combined pair is measure_gaze). For the panel (status.json source_raw); nothing sent goes
    // by it.
    source_gaze: [f32; 6],
    // What the gaze guard did (gaze_guard on, gaze_source "valve", a pupil map for both eyes); None otherwise.
    guard: Option<GuardSample>,
}

/// What the gaze guard did for a sample (see gaze_guard.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
struct GuardSample {
    // The offset added to each eye's gaze (degrees; their mean to the combined gaze).
    offset: [[f32; 2]; 2],
    // The witness was trusted.
    trusted: bool,
    // The pupils' combined gaze it saw (degrees), when both were there.
    witness: Option<[f32; 2]>,
    // Valve's combined gaze without the offset, as measure_gaze has the gaze sent (-1..1, before smoothing, held while
    // the eyes are shut): what the panel's checks score as Valve's.
    valve_measure: [f32; 2],
}

impl Sample {
    /// Whether its gaze counts in a gaze capture (capture::usable). An eye whose eyelid is the camera's because the eye
    /// server reads it closing while the camera has seen it open for longer than a blink (LidFrom::CameraOpen, see
    /// Smoother::check_lids) counts as open: the eye server's openness may be stuck at 0 for the whole wear. So does one
    /// whose pupil the camera has clearly seen for as long while the eye server read it below the capture's open floor
    /// (`pupil_open`), before the wear has the baseline the camera's eyelid waits for.
    fn capture_usable(&self) -> bool {
        capture::usable(self.openness, self.camera_open(), self.reliable)
    }

    /// Which eyes the camera sees open while the eye server reads them closing: their eyelids are the camera's
    /// (LidFrom::CameraOpen), or the camera clearly sees their pupils (`pupil_open`).
    fn camera_open(&self) -> [bool; 2] {
        std::array::from_fn(|eye| self.lid_from[eye] == LidFrom::CameraOpen || self.pupil_open[eye])
    }
}

/// A sample's copy for the panel (its gaze dots and eye preview; dots.rs): the gaze as sent, before smoothing and before
/// the user's gaze scale (with whether that scale is in use: not 1 on all sides), and
/// each eye's eyelid as sent, Valve's openness, squint and pupil as sent, and the eye camera's own values as read for it
/// (`camera`; NaN for an eye without fresh ones), and the brows as sent (brow_from_widen). Only for display: nothing
/// here goes to VRChat or VRCFT.
fn dot_sample(settings: &Settings, data: &EyeData, sample: &Sample, camera: Option<&Live>) -> dots::DotSample {
    let nan = f32::NAN;
    dots::DotSample {
        time: data.sample_time,
        gaze: sample.gaze,
        raw_gaze: sample.raw_gaze,
        unscaled_gaze: sample.unscaled_gaze,
        independent: settings.independent_eyes,
        scaled: settings.gaze_scaled(),
        eyes: std::array::from_fn(|eye| {
            let seen = camera.filter(|live| live.fresh[eye]).map(|live| live.eyes[eye]);
            dots::DotEye {
                lid: sample.lids[eye],
                openness: sample.openness[eye],
                openness_scaled: sample.openness_scaled[eye],
                camera_lid: seen.map_or(nan, |seen| seen.lid),
                squint: sample.camera.squint[eye].unwrap_or(nan),
                pupil_mm: sample.camera.pupil_diameter[eye].unwrap_or(nan),
                camera_squint: seen.map_or(nan, |seen| seen.squint),
                camera_pupil_mm: seen.map_or(nan, |seen| seen.pupil_mm),
                // (LidFrom's order: 0 the eye server's usual mix, the camera's from 1 on)
                lid_from: sample.lid_from[eye] as u8,
                camera_closed: seen.is_some_and(|seen| seen.closed),
            }
        }),
        brows: sample.brows,
    }
}

/// The extra debug dot (gaze_debug_dots_compare) from the other source's run (Bridge::other_run): Valve's gaze while
/// gaze_source is "pupil"; the pupils' while it is "valve", only for a sample where both pupils give it (no other source
/// stands in); combined, as that source would send it.
fn compare_dot_of(settings: &Settings, data: &EyeData, other: &Sample) -> dots::OtherSample {
    // (with gaze_source "eyeball" the other run is Valve's, as with "pupil")
    let valve = settings.gaze_source != config::GazeSource::Valve;
    let given = valve || other.gaze_in_use == Some(pupil::InUse::Pupil);
    dots::OtherSample {
        time: data.sample_time,
        gaze: given.then_some([other.gaze[4], other.gaze[5]]),
        valve,
    }
}

/// The panel's gaze error check's sample: Valve's and the pupils' combined gaze, each as its own gaze_source works it
/// out but before any smoothing and the user's gaze scale (Sample::measure_gaze: the same with smoothing on or off),
/// one from the sample sent (`sample`) and the other from the other source's run
/// (`other`, None without pupil maps: then only Valve's, which the sample sent is), with whether the sample counts
/// (both eyes open enough, as the eye fit's captures count them). With the gaze guard on the Valve run (gaze_guard.rs),
/// Valve's is its own gaze without the guard's offset, and the guard's values come with it (the guarded gaze, each eye's
/// offset, the witness; dots.rs "FEOG").
fn measure_sample(
    settings: &Settings,
    data: &EyeData,
    sample: &Sample,
    other: Option<&Sample>,
) -> (dots::MeasureSample, Option<dots::GuardMeasure>) {
    // (gaze_source "eyeball" takes the pupils' place: its gaze is scored as theirs, against Valve's from the other run)
    let pupil_sent = other.is_some() && settings.gaze_source != config::GazeSource::Valve;
    let (valve, pupil) = match other {
        Some(other) if pupil_sent => (other, Some(sample)),
        Some(other) => (sample, Some(other)),
        None => (sample, None),
    };
    let to_scale = |degrees: [f32; 2]| degrees.map(|degrees| degrees / 45.0);
    let guard = valve.guard.map(|guard| dots::GuardMeasure {
        time: data.sample_time,
        trusted: guard.trusted,
        guarded: valve.measure_gaze,
        offset: guard.offset.map(to_scale),
        witness: guard.witness.map(to_scale),
    });
    let combined = |run: &Sample| run.guard.map_or(run.measure_gaze, |guard| guard.valve_measure);
    let state = pupil.map_or(0, |run| in_use_code(run.gaze_in_use));
    let measure = dots::MeasureSample {
        time: data.sample_time,
        mapped: pupil.is_some(),
        usable: sample.capture_usable(),
        valve_held: valve.measure_held,
        before_smoothing: true,
        pupil_blending: pupil.is_some_and(|run| run.gaze_blending),
        pupil_state: state,
        valve: combined(valve),
        pupil: pupil.map_or([0.0; 2], combined),
        openness: data.openness,
    };
    (measure, guard)
}

/// Where a run's gaze came from, for the check's datagrams: InUse's order, from 1; 0 without a map.
fn in_use_code(in_use: Option<pupil::InUse>) -> u8 {
    match in_use {
        Some(pupil::InUse::Pupil) => 1,
        Some(pupil::InUse::Left) => 2,
        Some(pupil::InUse::Right) => 3,
        Some(pupil::InUse::Hold) => 4,
        Some(pupil::InUse::Valve) => 5,
        None => 0,
    }
}

/// An eye-camera source's gaze in a run's sample, for the check (dots::SourceGaze).
fn source_gaze(run: &Sample) -> dots::SourceGaze {
    dots::SourceGaze { gaze: run.measure_gaze, blending: run.gaze_blending, state: in_use_code(run.gaze_in_use) }
}

/// One eye-camera source worked out again for the panel's gaze error check (Bridge::measure_runs): the filter's
/// (gaze_source "eyeball") or the pupil's ("pupil"), with settings and a smoother of its own.
struct MeasureRun {
    input: config::EyeballInput,
    settings: Settings,
    smoother: Box<Smoother>,
}

/// Per-eye multipliers as lid_inputs applies them. An unfitted eye: the fixed one, else the learned one, else 1.
/// A fitted eye: the fixed one as a fine-tune after the fit, else 1 (never the learned one, which fitted eyes
/// do not use).
fn lid_scales(settings: &Settings, calibration: &LidCalibration) -> [f32; 2] {
    let learned = if settings.lid_calibration {
        calibration.scales(settings.lid_open)
    } else {
        [1.0; 2]
    };
    let fits = settings.lid_fit();
    let fixed = [settings.lid_scale_left, settings.lid_scale_right];
    [0, 1].map(|eye| match (&fits[eye], fixed[eye]) {
        // A settings file from 0.5.x or earlier (no lid_widen in it): those versions ignored the scale of a fitted
        // eye, so an old value there (1.15, say) would suddenly make that eye 15% more open. The panel clears such
        // scales when it first reads the file and writes lid_widen, which ends this
        (Some(_), Some(_)) if settings.scales_predate_fit => 1.0,
        (Some(_), fixed) => fixed.unwrap_or(1.0),
        (None, fixed) => fixed.unwrap_or(learned[eye]),
    })
}

/// Let the eyelid calibration learn from a sample once `settled`, then work the sample through, with the eye camera's
/// values as read for it (None without them).
fn step(
    settings: &Settings,
    smoother: &mut Smoother,
    calibration: &mut LidCalibration,
    data: &EyeData,
    settled: bool,
    camera: Option<&Live>,
) -> Sample {
    // Openness read while the gaze is unreliable is suspect too, so it does not teach the calibration.
    // Fitted eyes do not use it.
    if settings.lid_calibration
        && settled
        && settings.lid_fit().iter().any(Option::is_none)
        && gaze_quality(data, settings.gaze_quality_limit) == [true; 2]
    {
        calibration.observe(data.openness);
    }
    process(settings, smoother, lid_scales(settings, calibration), data, camera)
}

/// Work one eye-server sample through, with the eye camera's values as read for it (`camera`; None without them).
fn process(
    settings: &Settings,
    smoother: &mut Smoother,
    scales: [f32; 2],
    data: &EyeData,
    camera: Option<&Live>,
) -> Sample {
    // Judged in --raw too, as everything but the smoothing
    smoother.saturation.add(data);
    let saturated = smoother.saturation.on;
    let [x, y] = gaze_angles(data.fixation_point);
    let [left, right] = data.gaze.map(gaze_angles);
    let raw_gaze = [left[0], left[1], right[0], right[1], x, y];
    let reliable = gaze_quality(data, settings.gaze_quality_limit);
    let blink_stages = settings.blink_hold_ms > 0.0 || settings.blink_sync_below > 0.0;
    // Only for a gaze capture; in --raw too, which has gaze captures all the same (after advance(), which starts it over
    // after a gap)
    let pupil_open;
    let mut cross_eye = false;
    // Where the gaze came from with gaze_source "pupil" and a map (None: the eye server's gaze as always)
    let mut gaze_in_use = None;
    let mut gaze_blending = false;
    let mut eyeball_eyes = [None; 2];
    let guard;
    let (gaze, unscaled_gaze, lids, gaze_held, openness_scaled, camera, lid_from, close_held, brows, measure_gaze, measure_held, source_gaze) = {
        // Smoothing off (--raw) leaves out only the smoothing: the One-Euro filters and the gaze deadzone (the gaze is
        // still held while the eyes are shut), despike, the camera's squint and pupil smoothing and the brows' time
        // steps. Everything that reads the eyes (the camera taking over an eye the eye server keeps reading closed, the
        // doubt about one low eye, the blink hold, the far-down hold, ...) runs as with it on
        let smooth = !settings.raw;
        let dt = smoother.advance(data.sample_time);
        pupil_open = smoother.pupil_open(settings, data, camera);
        // (eyecam-rec's values as read, for the pupil slip below: `camera` is its eyelid and pupil values from here on)
        let live = camera;
        // After advance(), which starts the smoothing over after a gap
        let (camera_lids, camera) = smoother.camera.take(settings, camera, smooth);
        let camera_lids = side_checked(smoother, data, camera_lids, settings.camera_closed_doubt);
        // A "closed" in one eye that is not a blink or a wink yet: the camera's last open eyelid (see CloseGate)
        let (camera_lids, close_held) = smoother.gate_closed(settings, data, camera_lids);
        let raise_to = smoother.raise_peak.step(data.sample_time, data.openness, camera_lids);
        // Short gaps in the camera's eyelid are bridged (see CAMERA_GAP_HOLD)
        let (camera_lids, held) = smoother.steady_camera(data.sample_time, camera_lids);
        // Before anything else, so the filters see the gaze the way it will be sent. An eye read alone below
        // --gaze-hold-below for longer than a wink counts as unreliable instead (ONE_EYE_HOLD_MAX_S)
        let doubted = smoother.doubt_one_low_eye(data.sample_time, data.openness, settings.gaze_hold_below);
        let usable_gaze = [0, 1].map(|eye| reliable[eye] && !doubted[eye]);
        // An eye on the camera's eyelid because the camera sees it open doesn't hold the gaze, but keeps giving it: its
        // gaze is the eye server's as usual (as of the last sample, since its eyelid is only worked out below)
        let seen_open = smoother.seen_open;
        let open = !shut_for_gaze(data.openness, doubted, seen_open, settings);
        let trusted = usable_gaze.map(|usable| usable && open);
        let corrected = correct_gaze(smoother.hold_down_x(raw_gaze, trusted, settings), settings);
        // gaze_guard (gaze_source "valve" with a pupil map for both eyes): Valve's gaze with the guard's offset added
        // (gaze_guard.rs), the pupils with the headset's slip taken out as its witness. Off, exactly as before. Valve's
        // gaze is of use to the witness only while it is not held: eyes open, both usable, not looking far down
        let unguarded = corrected;
        let valve_ok = open && usable_gaze == [true; 2] && !down_x_held(raw_gaze, settings);
        let (corrected, guard_step) = guard_gaze(settings, smoother, data, corrected, valve_ok, live);
        // gaze_source "pupil" with a map for both eyes: the combined gaze from the pupils (pupil.rs), each eye keeping its
        // own difference from the combined gaze as the eye server reads it; after this everything goes on as usual
        // (with smoothing off too, as every step that reads the eyes). Otherwise the gaze is exactly as before
        let valve = [corrected[4] * 45.0, corrected[5] * 45.0];
        let to_scale = |degrees: [f32; 2]| degrees.map(|degrees| (degrees / 45.0).clamp(-1.0, 1.0));
        // gaze_source "eyeball": each eye's direction from its filter (eyeball.rs), mapped by its own map and combined as
        // the pupils are (pupil.rs step_eyes); without the cameras' calibration or a map, as "valve". With any other
        // source the filters run too while they have the cameras' calibration (for the whole eye fit's camera maps and
        // the gaze error check's camera sources), but nothing sent goes by them; without it they don't run (and start
        // over the next time)
        let (mut eyeball_own, mut stand_in) = ([None; 2], [None; 2]);
        if settings.gaze_source == config::GazeSource::Eyeball || smoother.eyeball.has_calibration() {
            eyeball_own = smoother.eyeball.step(data.sample_time, live);
            // (with eyeball_input "pupil": the eye server's own pupil for an eye whose pupil eyecam-rec doesn't see;
            // the captures count eyecam-rec's only)
            stand_in = smoother.eyeball.stand_in(data.sample_time, &data.extra, live);
            // (the captures count an eye only once its filter has settled)
            eyeball_eyes = smoother.eyeball.settled_only(eyeball_own);
        } else {
            smoother.eyeball.idle();
        }
        let eyeball_maps = smoother.eyeball.maps.filter(|_| {
            settings.gaze_source == config::GazeSource::Eyeball && smoother.eyeball.has_calibration()
        });
        let (corrected, pupil_used) = match (eyeball_maps, pupil::maps(settings)) {
            (Some(maps), _) => {
                let open = eyes_open_for_pupil(data.openness, seen_open, settings);
                let moving = smoother.eyeball.moving(data.sample_time);
                let trusted = smoother.eyeball.trusted(data.sample_time);
                let frozen = smoother.eyeball.frozen();
                let step = match smoother.eyeball.input() {
                    config::EyeballInput::Filter => {
                        smoother.pupil.step_eyes(data.sample_time, &maps, eyeball_own, open, valve, moving, trusted, frozen)
                    }
                    config::EyeballInput::Pupil => {
                        smoother.pupil.step_pupils(data.sample_time, &maps, eyeball_own, stand_in, open, valve, valve_ok, moving)
                    }
                };
                gaze_in_use = Some(step.in_use);
                gaze_blending = step.blending;
                let used = matches!(step.in_use, pupil::InUse::Pupil | pupil::InUse::Left | pupil::InUse::Right);
                (with_combined(corrected, to_scale(step.gaze)), used)
            }
            (None, Some(maps)) => {
                let open = eyes_open_for_pupil(data.openness, seen_open, settings);
                // pupil_slip_correction: the headset's slip, as eyecam-rec sees it in the glints, taken out of the
                // pupil pairs first; off, the pairs exactly as the eye server gives them
                // (whether a pair is fresh still goes by the eye server's own pairs: pupil.rs step_with). Turned off,
                // the correction starts over when it is next turned on
                let step = if settings.pupil_slip_correction {
                    let mapped = smoother.slip.correct(data.sample_time, &maps, &data.extra, live);
                    smoother.pupil.step_with(data.sample_time, &maps, &data.extra, &mapped, open, valve)
                } else {
                    smoother.slip.reset_if_used();
                    smoother.pupil.step(data.sample_time, &maps, &data.extra, open, valve)
                };
                gaze_in_use = Some(step.in_use);
                gaze_blending = step.blending;
                let used = matches!(step.in_use, pupil::InUse::Pupil | pupil::InUse::Left | pupil::InUse::Right);
                (with_combined(corrected, to_scale(step.gaze)), used)
            }
            // Just switched back from the pupil source: eased back to the eye server's gaze; otherwise as it is
            (None, None) => match smoother.pupil.fade(data.sample_time, valve) {
                Some(gaze) => (with_combined(corrected, to_scale(gaze)), false),
                None => (corrected, false),
            },
        };
        // While a pupil gives the gaze, both eyes count as usable from here on: choose_gaze would otherwise put one
        // eye's own eye-server gaze in place of the pupils' combined one, and both unusable would hold it while the
        // pupils are seen. (Shut eyes still hold it through shut_for_gaze, below.)
        let usable_gaze = if pupil_used { [true; 2] } else { usable_gaze };
        // The gaze error check's value: as below, but before despike and the filters, so smoothing on or off gives the
        // same (the eyes' own openness, not despiked, for the hold)
        let measure_held = shut_for_gaze(data.openness, doubted, seen_open, settings) || usable_gaze == [false; 2];
        let chosen = choose_gaze(corrected, usable_gaze, settings.independent_eyes);
        let measure_gaze = match smoother.measure_held {
            Some(last) if measure_held => last,
            _ => {
                smoother.measure_held = Some([chosen[4], chosen[5]]);
                [chosen[4], chosen[5]]
            }
        };
        // ...and all six for the panel, each eye's own share in it as below (the cross-eye share comes after the hold)
        let own = if settings.independent_eyes {
            own_eye_gaze(chosen, corrected, usable_gaze, settings.own_eye_gaze)
        } else {
            chosen
        };
        let mut source_gaze = match smoother.source_held {
            Some(last) if measure_held => last,
            _ => {
                smoother.source_held = Some(own);
                own
            }
        };
        // ...and Valve's own the same way, without the guard's offset
        guard = guard_step.map(|step| {
            let chosen = choose_gaze(unguarded, usable_gaze, settings.independent_eyes);
            let valve_measure = match smoother.guard_measure_held {
                Some(last) if measure_held => last,
                _ => {
                    smoother.guard_measure_held = Some([chosen[4], chosen[5]]);
                    [chosen[4], chosen[5]]
                }
            };
            GuardSample { offset: step.offset, trusted: step.trusted, witness: step.witness, valve_measure }
        });
        let readings: [f32; 8] =
            std::array::from_fn(|i| if i < 6 { corrected[i] } else { data.openness[i - 6] });
        // Fed even while off, so turning it on does not start from an empty history.
        let despiked = smoother.despike(readings);
        let readings = if settings.despike && smooth { despiked } else { readings };
        let angles: [f32; 6] = std::array::from_fn(|i| readings[i]);
        let openness = [readings[6], readings[7]];
        let mut gaze = choose_gaze(angles, usable_gaze, settings.independent_eyes);
        // Here, so the filters see each eye's own share too (--own-eye-gaze)
        if settings.independent_eyes {
            gaze = own_eye_gaze(gaze, angles, usable_gaze, settings.own_eye_gaze);
        }
        // One unreliable eye takes the other's gaze (choose_gaze), so only both being unreliable holds it
        let hold = if shut_for_gaze(openness, doubted, seen_open, settings) || usable_gaze == [false; 2] {
            [true; 3]
        } else {
            [false; 3]
        };
        // Where the eyes look up or down, for the eyelid fit: kept while blinking, like the gaze.
        let vertical = match smoother.lid_vertical {
            Some(held) if hold[2] => held,
            _ => gaze[5],
        };
        smoother.lid_vertical = Some(vertical);
        // For eyes without the camera's eyelid (or with one not measured, see CameraSmoother::take), eyelids near
        // relaxed open count as open, and far down less is expected (see LID_OPEN_SNAP_RAMP)
        let measured = |lid: Option<CameraLid>| lid.is_some_and(|lid| lid.measured);
        let zoned = [0, 1].map(|eye| !measured(camera_lids[eye]) && !measured(held[eye]));
        let fits = fits_at(settings, vertical, zoned);
        let mapped = snapped_lids(openness, vertical, scales, settings, fits, zoned);
        let valve = mapped;
        // Corrected by the camera where it sees an eye closed, or open for longer than a blink while the eye server
        // reads it closing; everything after this (closing, the blink sync, lid_sync) goes by the corrected eyelids
        // (and where the eye server reads it at the ceiling, which says no more than open)
        // Only for eyes whose open reading is itself at the ceiling (see ceiling_eyes)
        let at_ceiling = ceiling_eyes(settings, saturated);
        let ceiling = [0, 1].map(|eye| if at_ceiling[eye] { ceiling_share(openness[eye]) } else { 0.0 });
        let (mapped, mut lid_from, floored) =
            smoother.check_lids(data.sample_time, dt, mapped, openness, ceiling, camera_lids, held, raise_to, settings);
        // Only once the camera has had the eyelid for longer than a wink: until then a blink the camera is a frame or
        // two late to see closed still holds the gaze from its start, as the eye server's reading says
        smoother.seen_open = [0, 1].map(|eye| {
            lid_from[eye] == LidFrom::CameraOpen
                && smoother.lid_doubt[eye]
                    .camera_since
                    .is_some_and(|since| data.sample_time - since > ONE_EYE_HOLD_MAX_S)
        });
        // Through a short gap in the camera's eyelid, the eye server's is still raised to the camera's last one (an eye
        // on the camera's eyelid has that already)
        let mapped = [0, 1].map(|eye| match held[eye] {
            Some(camera) if lid_from[eye] != LidFrom::CameraOpen && camera.measured => {
                let (lid, raised) = raised_to_camera(mapped[eye], raise_to[eye].unwrap_or(camera.lid), doubt_line(settings));
                if raised {
                    lid_from[eye] = LidFrom::CameraRaised;
                }
                lid
            }
            _ => mapped[eye],
        });
        // From relaxed open up (or widened on the camera while not closing), an eye the camera sees takes the camera's
        // eyelid; a closing one stays the eye server's. Widening in one eye only is halved (see share_widening)
        let camera_lid = camera_lids.map(|camera| camera.map(|camera| camera.lid));
        let mixed = mixed_lids(mapped, valve, camera_lid, &mut lid_from);
        // The eyes with the camera's eyelid (the others had --lid-open-snap above) ease up to relaxed open from
        // --camera-lid-open-snap: a small dip of an open eye goes out open, a squint or blink below it doesn't. On the
        // eyelid as mixed, wherever its part below relaxed open came from, before the filter
        let mixed = snapped_open_from(mixed, zoned.map(|zoned| !zoned), settings.camera_lid_open_snap);
        // While the openness is saturated, nothing above relaxed open is widening, except where the camera says so.
        // Capped before the widen sustain and the filter, so the filter rests at relaxed open (a closing eye starts
        // closing at once) and a widen starts over once it isn't saturated any more; and the filter itself right after
        // it, for the sample it turns on (or the camera stops) while a widen is still in the filter. The filter only
        // averages, so nothing goes above it meanwhile; lid_sync could lift a capped eye toward the other eye's camera
        // widening, so it is capped again after that. Closing, half-closed and blinks are below relaxed open and
        // untouched. The widen sustain applies to the camera's widening too. With widening off (`widen`) every eye is
        // capped the same way, the camera's included, so its closing and squint stay as they are.
        // (an eye on the camera's eyelid through a short gap in it, too: that is the camera's, see Smoother::check_lids)
        let saturation_capped = [0, 1]
            .map(|eye| saturated && camera_lids[eye].is_none() && lid_from[eye] != LidFrom::CameraOpen);
        let capped = saturation_capped.map(|capped| !settings.widen || capped);
        // The brows go by the eyelids before the `widen` cap, but after the saturation's (brow_from_widen)
        let before_cap = [0, 1].map(|eye| if saturation_capped[eye] { mixed[eye].min(LID_RELAXED) } else { mixed[eye] });
        let mut lids = [0, 1].map(|eye| if capped[eye] { mixed[eye].min(LID_RELAXED) } else { mixed[eye] });
        lids = smoother.sustain_widen(data.sample_time, lids);
        if smooth {
            lids = smoother.smooth_widen(dt, lids);
            smoother.filter(dt, &mut gaze, &mut lids, hold);
        } else {
            smoother.hold_gaze(&mut gaze, hold);
        }
        // Intentional cross-eye: Valve's own left - right, split evenly around the combined gaze, after the gaze filter
        // (which would only slow it down). Only on the share that isn't each eye's own (--own-eye-gaze), which has
        // Valve's left - right already: at 1 nothing is added
        let open_line = if settings.gaze_hold_below > 0.0 { settings.gaze_hold_below } else { CROSS_EYE_OPEN };
        let usable = reliable == [true; 2] && data.openness.iter().all(|openness| *openness >= open_line);
        let wide = data.openness.iter().all(|openness| *openness >= CROSS_EYE_ENGAGE_OPEN);
        let vergence = smoother.cross_eye.step(
            data.sample_time,
            dt,
            (raw_gaze[0] - raw_gaze[2]) * 45.0,
            raw_gaze[5] * 45.0,
            usable,
            wide,
        );
        if settings.independent_eyes {
            let extra = (vergence - VERGENCE_DEG) / 2.0 / 45.0 * (1.0 - settings.own_eye_gaze);
            gaze[0] = (gaze[0] + extra).clamp(-1.0, 1.0);
            gaze[2] = (gaze[2] - extra).clamp(-1.0, 1.0);
            source_gaze[0] = (source_gaze[0] + extra).clamp(-1.0, 1.0);
            source_gaze[2] = (source_gaze[2] - extra).clamp(-1.0, 1.0);
            cross_eye = smoother.cross_eye.engaged && settings.own_eye_gaze < 1.0;
        }
        // The user's own scale last, on the combined direction (see scale_gaze)
        let unscaled_gaze = gaze;
        let gaze = scale_gaze(gaze, settings);
        smoother.cap_lids(&mut lids, capped);
        let filtered = lids;
        let mut lids = sync_lids(lids, settings.lid_sync);
        for (lid, capped) in lids.iter_mut().zip(capped) {
            if capped {
                *lid = lid.min(LID_RELAXED);
            }
        }
        keep_floor(&mut lids, filtered, floored, settings.camera_lid_floor);
        if blink_stages {
            // An eye whose eyelid is the camera's because it sees the eye open (or the eye server reads it at the
            // ceiling) is neither closed at 0 (the camera's eyelid reaches 0 in a hard squint) nor pulled shut with
            // the other eye
            let seen_open = lid_from.map(|from| from == LidFrom::CameraOpen || from == LidFrom::CameraAtCeiling);
            let closed = [0, 1].map(|eye| mapped[eye] <= 0.0 && !seen_open[eye]);
            let sync = [0, 1].map(|eye| if seen_open[eye] { 1.0 } else { mapped[eye] });
            let shut = smoother.hold_shut(data.sample_time, closed, sync, settings);
            shut_lids(&mut lids, shut);
        }
        let openness_scaled = lid_inputs_with(data.openness, vertical, scales, settings, fits);
        let brows = brows_for(settings, smoother, data.sample_time, dt, smooth, before_cap, lids, mapped);
        (gaze, unscaled_gaze, lids, hold[2], openness_scaled, camera, lid_from, close_held, brows, measure_gaze, measure_held, source_gaze)
    };
    Sample {
        openness: data.openness,
        openness_scaled,
        raw_gaze,
        gaze,
        unscaled_gaze,
        lids,
        reliable,
        gaze_held,
        camera,
        lid_from,
        closed_overruled: smoother.side.overruled,
        cross_eye,
        close_held,
        brows,
        pupil_open,
        gaze_in_use,
        gaze_blending,
        eyeball_eyes,
        measure_gaze,
        measure_held,
        source_gaze,
        guard,
    }
}

/// The gaze source whose gaze is sent, as status.json's source_raw names it: the camera source chosen while its own
/// gaze runs (`camera_runs`: Sample::gaze_in_use is set, Valve's possibly standing in for a moment), "valve" otherwise
/// (Valve chosen, or a camera source without its maps or calibration, which sends Valve's).
fn source_name(settings: &Settings, camera_runs: bool) -> &'static str {
    match settings.gaze_source {
        _ if !camera_runs => "valve",
        config::GazeSource::Valve => "valve",
        config::GazeSource::Eyeball if settings.pupil_source => "pupil",
        config::GazeSource::Eyeball => "eyeball",
        config::GazeSource::Pupil => "pupil",
    }
}

/// Whether the sideways gaze is (partly) held because the eyes look far down (Smoother::hold_down_x).
fn down_x_held(raw_gaze: [f32; 6], settings: &Settings) -> bool {
    settings.gaze_down_hold_x_deg > 0.0 && -raw_gaze[5] * 45.0 > settings.gaze_down_hold_x_deg
}

/// What the eye fit and re-center set for Valve's gaze (correct_gaze's values), for the gaze guard: a change zeroes its
/// offset (gaze_guard.rs Fit).
fn valve_fit(settings: &Settings) -> [Option<f32>; 10] {
    [
        Some(settings.gaze_offset_x),
        Some(settings.gaze_offset_y),
        Some(settings.gaze_gain_x),
        Some(settings.gaze_gain_up),
        Some(settings.gaze_gain_down),
        Some(settings.gaze_roll_deg),
        settings.gaze_offset_x_left,
        settings.gaze_offset_x_right,
        settings.gaze_gain_x_left,
        settings.gaze_gain_x_right,
    ]
}

/// gaze_guard: Valve's gaze (`corrected`: left x/y, right x/y, combined x/y after the eye fit's correction) with the
/// guard's offset added (gaze_guard.rs), and the guard's step. `valve_ok`: Valve's gaze is not held. The witness is the
/// pupils' mapped directions, with the headset's slip taken out as pupil_slip.rs does (whatever pupil_slip_correction
/// says: the guard needs the glints anyway), and the glints say whether the headset moved. With the key off,
/// gaze_source "pupil" or without a pupil map for both eyes: the gaze exactly as it is and None, and the guard (with
/// the slip correction it used, for "valve") starts over.
fn guard_gaze(
    settings: &Settings,
    smoother: &mut Smoother,
    data: &EyeData,
    corrected: [f32; 6],
    valve_ok: bool,
    live: Option<&Live>,
) -> ([f32; 6], Option<gaze_guard::GuardStep>) {
    let valve_source = settings.gaze_source == config::GazeSource::Valve;
    let Some(maps) = pupil::mapped(settings).filter(|_| settings.gaze_guard && valve_source) else {
        if smoother.guard.reset_if_used() && valve_source {
            smoother.slip.reset_if_used();
        }
        return (corrected, None);
    };
    let time = data.sample_time;
    let open = eyes_open_for_pupil(data.openness, smoother.seen_open, settings);
    let mapped = smoother.slip.correct(time, &maps, &data.extra, live);
    let glints = smoother.slip.glints(time);
    let pupils = smoother.guard.witness(time, &maps, &data.extra, &mapped, open);
    let fit = gaze_guard::Fit { maps, valve: valve_fit(settings) };
    let valve = [corrected[4] * 45.0, corrected[5] * 45.0];
    let step = smoother.guard.step(time, valve, valve_ok, pupils, glints, &fit);
    (with_guard(corrected, step.offset), Some(step))
}

/// The gaze (left x/y, right x/y, combined x/y on the -1..1 scale) with each eye's guard offset (degrees) added to its
/// own and their mean to the combined; exactly as it is while both are zero.
fn with_guard(gaze: [f32; 6], offset: [[f32; 2]; 2]) -> [f32; 6] {
    if offset == [[0.0; 2]; 2] {
        return gaze;
    }
    let combined = [(offset[0][0] + offset[1][0]) / 2.0, (offset[0][1] + offset[1][1]) / 2.0];
    let by = [offset[0], offset[1], combined];
    std::array::from_fn(|i| (gaze[i] + by[i / 2][i % 2] / 45.0).clamp(-1.0, 1.0))
}

/// Per eye: open for the pupil source: its Frame openness at least --gaze-hold-below, or the eye camera seeing it open
/// (Smoother::seen_open: the eye server's openness can stay stuck at 0 for a whole wear). Unlike shut_for_gaze, an eye
/// read low alone for longer than a wink (doubted) does not count as open: it may be a long wink, and its pupil pair
/// then is not where it looks; the other eye carries on (pupil.rs).
fn eyes_open_for_pupil(openness: [f32; 2], seen_open: [bool; 2], settings: &Settings) -> [bool; 2] {
    [0, 1].map(|eye| openness[eye] >= settings.gaze_hold_below || seen_open[eye])
}

/// The gaze (left x/y, right x/y, combined x/y on the -1..1 scale) with the combined pair set to `combined` and each
/// eye moved with it, so each keeps its own difference from the combined gaze.
fn with_combined(gaze: [f32; 6], combined: [f32; 2]) -> [f32; 6] {
    let mut out = gaze;
    for pair in 0..2 {
        for axis in 0..2 {
            out[pair * 2 + axis] = (combined[axis] + gaze[pair * 2 + axis] - gaze[4 + axis]).clamp(-1.0, 1.0);
        }
    }
    out[4] = combined[0];
    out[5] = combined[1];
    out
}

/// The camera's eyelids with a "closed" while looking to the side, or while the eye server reads the eye open and is
/// sure of it, doubted (SideCheck).
fn side_checked(
    smoother: &mut Smoother,
    data: &EyeData,
    camera: [Option<CameraLid>; 2],
    doubt: bool,
) -> [Option<CameraLid>; 2] {
    smoother.side.doubt_off = !doubt;
    smoother.side.step(data.sample_time, data.openness, gaze_variance(data), outward_degrees(data), camera)
}

/// The eyelids with the eye camera's widening mixed in (`camera`, each eye's camera eyelid while it may be used), from
/// the corrected ones (`mapped`) and the eye server's before that (`valve`), marking where widening came from the
/// camera: camera_widen_share's fade and share_widening.
fn mixed_lids(mapped: [f32; 2], valve: [f32; 2], camera: [Option<f32>; 2], lid_from: &mut [LidFrom; 2]) -> [f32; 2] {
    let basis = widen_basis(mapped, valve, *lid_from);
    let mixed = share_widening([0, 1].map(|eye| mix_lid_by(mapped[eye], basis[eye], camera[eye])), camera);
    mark_widened(lid_from, basis, camera);
    mixed
}

/// Below this VRCFT eyelid the eye server reads an eye as closing, for Smoother::check_lids: CAMERA_DOUBT_BELOW, or
/// --blink-sync-below if that is higher (an eye the blink sync could pull shut).
fn doubt_line(settings: &Settings) -> f32 {
    CAMERA_DOUBT_BELOW.max(settings.blink_sync_below)
}

/// Keep the `floored` eyes at --camera-lid-floor after lid_sync, which may pull them toward a closed other eye: no
/// lower than the floor, or than they were before it (`before`) while their filters rise to it from closed.
fn keep_floor(lids: &mut [f32; 2], before: [f32; 2], floored: [bool; 2], floor: f32) {
    for eye in 0..2 {
        if floored[eye] {
            lids[eye] = lids[eye].max(floor.min(before[eye]));
        }
    }
}

/// Mark the eyes whose eyelid is the camera's widening although the eye server read them below relaxed open (also
/// where that was raised to the camera's first), by the eyelids widening goes by (`mapped`, widen_basis).
fn mark_widened(lid_from: &mut [LidFrom; 2], mapped: [f32; 2], camera: [Option<f32>; 2]) {
    for eye in 0..2 {
        let widened = camera[eye].is_some_and(|camera| camera_widen_share(mapped[eye], camera) >= 0.5);
        // An eyelid raised to the camera's was below relaxed open before (`mapped` is the one before, widen_basis)
        let below = matches!(lid_from[eye], LidFrom::EyeServer | LidFrom::CameraRaised) && mapped[eye] < LID_RELAXED;
        if below && widened {
            lid_from[eye] = LidFrom::CameraWidened;
        }
    }
}

fn shut_lids(lids: &mut [f32; 2], shut: [bool; 2]) {
    for (lid, shut) in lids.iter_mut().zip(shut) {
        if shut {
            *lid = 0.0;
        }
    }
}

/// The Live Link packet for one sample, stamped `time` seconds into the day. Each eye's gaze is its own with
/// "move eyes separately", else the combined one (as for the other outputs), and the brows raised with brow_from_widen.
/// The VRCFT eyelids go split into blink and widening (VRCFT puts the same eyelid back together). Nothing else goes to
/// LiveLink: no EyeTrackingActive and no parameter prefix, which only VRChat reads.
fn livelink_packet(sample: &Sample, time: f64) -> [u8; livelink::PACKET_LEN] {
    let [left_x, left_y, right_x, right_y, _, _] = sample.gaze;
    let shapes = livelink::shapes(sample.lids, [left_x, left_y, right_x, right_y]);
    let shapes = match sample.brows {
        Some(brows) => livelink::with_brows(shapes, brows),
        None => shapes,
    };
    livelink::packet(time, &shapes)
}

/// The FrameEyeOSC packet for one sample: the same gaze and eyelids as the Live Link packet (each eye's gaze its own
/// with "move eyes separately", else the combined one), with the eye camera's squint and pupils for the eyes they are
/// used for. VRCFT then sends the pupils to each avatar in the form it takes them, so none go straight to VRChat.
/// With brow_from_widen the 108-byte packet with the brows raised (never lowered or pinched), else the 76-byte one.
/// The eyelids are the VRCFT ones as they are.
fn feo_packet(sample: &Sample, session: u32, sequence: u32, time_us: u64) -> Vec<u8> {
    let [left_x, left_y, right_x, right_y, _, _] = sample.gaze;
    let camera = &sample.camera;
    let eye = |side: usize, gaze: [f32; 2]| feo::Eye {
        gaze,
        lid: sample.lids[side],
        squint: camera.squint[side],
        pupil: camera.pupil_diameter[side].zip(camera.pupil_dilation[side]),
    };
    let eyes = [eye(0, [left_x, left_y]), eye(1, [right_x, right_y])];
    match sample.brows {
        Some(brows) => feo::packet_with_brows(session, sequence, true, time_us, eyes, brows.map(feo::raised_brow)).to_vec(),
        None => feo::packet(session, sequence, true, time_us, eyes).to_vec(),
    }
}

/// The OSC messages to VRChat for one sample: the full VRCFT v2 eye set with the eye camera's squint and pupils (see
/// camera_params) and the brows (brow_params), and with `steamlink_params` Steam Link's names after it.
fn osc_messages(settings: &Settings, sample: &Sample) -> Vec<(String, OscType)> {
    let prefix = format!("/avatar/parameters{}", settings.prefix);
    let values = v2_params(sample.gaze, sample.lids, &sample.camera, sample.brows);
    let mut messages = Vec::with_capacity(21);
    messages.extend(active_message(settings, true));
    messages.extend(
        values
            .into_iter()
            .map(|(suffix, value)| (format!("{prefix}/v2/{suffix}"), OscType::Float(value))),
    );
    if settings.steamlink_params {
        messages.extend(steamlink_messages(sample.gaze, sample.lids));
    }
    messages
}

/// The VRCFT v2 float parameters (without the prefix) for a sample's gaze (left x/y, right x/y, combined x/y; each
/// eye's its own with "move eyes separately", else the combined one), VRCFT eyelids, eye-camera values (camera_params)
/// and brows (brow_params): what osc_messages sends, and the osc extra format too (extras.rs).
fn v2_params(
    gaze: [f32; 6],
    lids: [f32; 2],
    camera: &CameraValues,
    brows: Option<[f32; 2]>,
) -> Vec<(&'static str, f32)> {
    let [left_x, left_y, right_x, right_y, x, y] = gaze;
    let [lid_left, lid_right] = lids;
    let mut values = vec![
        ("EyeLeftX", left_x),
        ("EyeLeftY", left_y),
        ("EyeRightX", right_x),
        ("EyeRightY", right_y),
        ("EyeLidLeft", lid_left),
        ("EyeLidRight", lid_right),
        ("EyeX", x),
        ("EyeY", y),
    ];
    values.extend(camera_params(camera));
    values.extend(brows.map(brow_params).unwrap_or_default());
    values
}

/// The eye camera's values as VRCFT v2 parameters: each eye's squint while the camera drives its eyelid, and the
/// combined squint (the mean of those eyes); the pupil dilation and each eye's pupil diameter (in cm, 0..1) for the
/// eyes whose pupil is used, and the combined diameter (the mean of those); with camera_cheek, each eye's lower-lid
/// raise as CheekSquintLeft / CheekSquintRight while it comes, and CheekSquint, the mean of the two as VRCFT works it
/// out (VRCFaceTracking.Core/Params/Expressions/UnifiedExpressionsParameters.cs: `(CheekSquintLeft +
/// CheekSquintRight) / 2`; the one that comes when only one does). Nothing for an eye the camera's values are not
/// used for: see squint_release and cheek_release for what they leave behind.
fn camera_params(camera: &CameraValues) -> Vec<(&'static str, f32)> {
    let mut params = per_eye_params(["EyeSquintLeft", "EyeSquintRight", "EyeSquint"], camera.squint);
    params.extend(pupil_params(camera));
    params.extend(per_eye_params(CHEEK_PARAMS, camera.cheek));
    params
}

/// The VRCFT v2 cheek squint parameters: left, right, combined (camera_params).
const CHEEK_PARAMS: [&str; 3] = ["CheekSquintLeft", "CheekSquintRight", "CheekSquint"];

/// The VRCFT v2 brow parameters for brows raised with brow_from_widen (left, right; 0..1), as VRCFT works them out
/// for these shapes (VRCFaceTracking.Core/Params/Expressions/UnifiedExpressionsParameters.cs and
/// UnifiedSimpleExpressions.cs): with BrowInnerUp and BrowOuterUp both a brow's raise and nothing lowered, each eye's
/// BrowExpression (-1 lowered, +1 raised) and BrowUp are that raise, and the combined BrowExpression, BrowUp,
/// BrowInnerUp and BrowOuterUp the mean of both. Nothing lowered goes out (BrowDown...): brows are only ever raised.
const BROW_PARAMS: [&str; 8] = [
    "BrowExpressionLeft",
    "BrowExpressionRight",
    "BrowExpression",
    "BrowUpLeft",
    "BrowUpRight",
    "BrowUp",
    "BrowInnerUp",
    "BrowOuterUp",
];

/// BROW_PARAMS with their values for these brows.
fn brow_params(brows: [f32; 2]) -> Vec<(&'static str, f32)> {
    let [left, right] = brows.map(|brow| if brow.is_finite() { brow.clamp(0.0, 1.0) } else { 0.0 });
    let both = (left + right) / 2.0;
    BROW_PARAMS.into_iter().zip([left, right, both, left, right, both, both, both]).collect()
}

/// Every brow parameter 0 once the brows that went out (`out`) stop (`brows` None: brow_from_widen turned off, the eye
/// data lost, sending paused or VRChat moved): VRChat keeps a parameter's last value, so the avatar would otherwise
/// keep its brows up.
fn brow_release(settings: &Settings, out: bool, brows: Option<[f32; 2]>) -> Vec<(String, OscType)> {
    brow_release_at(&settings.prefix, out, brows)
}

/// brow_release under the parameter prefix `prefix` ("/FT", or "" for none).
fn brow_release_at(prefix: &str, out: bool, brows: Option<[f32; 2]>) -> Vec<(String, OscType)> {
    if !out || brows.is_some() {
        return Vec::new();
    }
    BROW_PARAMS
        .into_iter()
        .map(|name| (format!("/avatar/parameters{prefix}/v2/{name}"), OscType::Float(0.0)))
        .collect()
}

/// The pupil part of camera_params: the dilation and each eye's pupil diameter (in cm, 0..1) for the eyes whose pupil
/// is used, and the combined diameter.
fn pupil_params(camera: &CameraValues) -> Vec<(&'static str, f32)> {
    let diameter = camera.pupil_diameter.map(|mm| mm.map(|mm| (mm / PUPIL_MM_PER_UNIT).min(1.0)));
    let mut params: Vec<_> = pupil_dilation(camera).map(|dilation| ("PupilDilation", dilation)).into_iter().collect();
    params.extend(per_eye_params(["PupilDiameterLeft", "PupilDiameterRight", "PupilDiameter"], diameter));
    params
}

/// The pupil dilation that goes out (PupilDilation, and its bits): the mean of the eyes whose pupil is used.
fn pupil_dilation(camera: &CameraValues) -> Option<f32> {
    mean(camera.pupil_dilation)
}

/// A value 0..1 as `bits` bools the way VRCFT's BinaryBaseParameter makes them (VRCFaceTracking.Core, OSC/DataTypes/
/// BinaryBaseParameter.cs, ProcessBinary): above 0.99999 every bit is set, else bit k of (int)(value * 2^bits).
/// Negative values give no bits: pupils are never negative, so there is no Negative parameter.
fn binary_bits(value: f32, bits: u8) -> Vec<bool> {
    let all = value > 0.99999;
    // as i64 truncates toward zero like C#'s (int), and saturates instead of overflowing
    let big = if value > 0.0 { (value * f32::from(1u8 << bits)) as i64 } else { 0 };
    (0..bits).map(|k| all || (big >> k) & 1 == 1).collect()
}

/// The pupil dilation as bool parameters, for avatars that take it bit-packed (pupil_bits): PupilDilation1, 2, 4
/// and 8 under the same prefix as the float, next to it wherever pupils go to VRChat. Only the bits that changed go
/// out, and all of them again every PUPIL_BITS_RESEND. When the pupils stop, nothing is sent: the avatar holds them,
/// like the floats.
#[derive(Default)]
struct PupilBits {
    // The bits as they last went out, and when all of them last did.
    sent: Vec<bool>,
    sent_all: Option<Instant>,
}

impl PupilBits {
    /// The messages for this sample's dilation (None: no eye's pupil is used).
    fn messages(&mut self, settings: &Settings, dilation: Option<f32>, now: Instant) -> Vec<(String, OscType)> {
        let Some(dilation) = dilation.filter(|_| settings.pupil_bits > 0) else {
            return Vec::new();
        };
        let bits = binary_bits(dilation, settings.pupil_bits);
        let all = bits.len() != self.sent.len()
            || self.sent_all.is_none_or(|at| now.saturating_duration_since(at) >= PUPIL_BITS_RESEND);
        let prefix = format!("/avatar/parameters{}/v2/PupilDilation", settings.prefix);
        let messages = bits
            .iter()
            .enumerate()
            .filter(|&(k, bit)| all || self.sent[k] != *bit)
            .map(|(k, &bit)| (format!("{prefix}{}", 1u8 << k), OscType::Bool(bit)))
            .collect();
        if all {
            self.sent_all = Some(now);
        }
        self.sent = bits;
        messages
    }

    /// Send all of them with the next sample (the settings or the target changed).
    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The left, right and combined (`names`) of per-eye values, for the eyes that have one; the combined one is their
/// mean.
fn per_eye_params(names: [&'static str; 3], values: [Option<f32>; 2]) -> Vec<(&'static str, f32)> {
    let [left, right] = values;
    [left, right, mean(values)]
        .into_iter()
        .zip(names)
        .filter_map(|(value, name)| Some((name, value?)))
        .collect()
}

/// In LiveLink mode, the eye camera's pupils as VRChat avatar parameters (the ones `--output vrchat` sends, with the
/// prefix), to go straight to VRChat next to the Live Link packets: VRCFT's LiveLink module has no pupils of its own
/// (it gives a fixed 5 mm, which VRCFT sends once, as it only sends a parameter when it changes, so these don't
/// fight it). Only pupils: the eyelids and gaze go through VRCFT. Nothing when no eye's pupil is used.
fn pupil_messages(settings: &Settings, camera: &CameraValues) -> Vec<(String, OscType)> {
    let prefix = format!("/avatar/parameters{}/v2", settings.prefix);
    pupil_params(camera)
        .into_iter()
        .map(|(name, value)| (format!("{prefix}/{name}"), OscType::Float(value)))
        .collect()
}

/// Where the eye camera's pupils go straight to VRChat, if anywhere: in LiveLink mode with pupils_to_vrchat, VRChat's
/// OSC port (9000) on the LiveLink target's host. VRCFT runs next to VRChat, so that host is VRChat's PC: the Steam
/// Link PC with "auto", else the host typed. The LiveLink port setting is VRCFT's, not VRChat's.
fn pupil_stream(settings: &Settings) -> Option<(&str, u16)> {
    (settings.sending && settings.output == OutputKind::LiveLink && settings.pupils_to_vrchat)
        .then(|| (settings.host.as_str(), OutputKind::Vrchat.default_port()))
}

/// The target of pupil_stream (also while it is off, so it is ready when it comes on).
fn pupil_target(settings: &Settings) -> Target {
    let port = OutputKind::Vrchat.default_port();
    match Target::of(settings) {
        Target::Fixed { host, .. } => Target::Fixed { host, port },
        Target::SteamLink { .. } => Target::SteamLink { port },
    }
}

/// The mean of the values there are, if any.
fn mean(values: [Option<f32>; 2]) -> Option<f32> {
    match values {
        [Some(left), Some(right)] => Some((left + right) / 2.0),
        [one, None] | [None, one] => one,
    }
}

/// Squint 0 for each eye whose squint went out (`out`) but does not with this sample (`squint`), and for the combined
/// one once no eye's does: VRChat keeps a parameter's last value, so the avatar would otherwise stay squinting.
fn squint_release(settings: &Settings, out: [bool; 2], squint: [Option<f32>; 2]) -> Vec<(String, OscType)> {
    squint_release_at(&settings.prefix, out, squint)
}

/// squint_release under the parameter prefix `prefix` ("/FT", or "" for none).
fn squint_release_at(prefix: &str, out: [bool; 2], squint: [Option<f32>; 2]) -> Vec<(String, OscType)> {
    per_eye_release_at(prefix, ["EyeSquintLeft", "EyeSquintRight", "EyeSquint"], out, squint)
}

/// The cheek squint (camera_cheek) as squint_release does the squint: 0 for each eye's that went out (`out`) but does
/// not with this sample (`cheek`), and for the combined one once no eye's does.
fn cheek_release(settings: &Settings, out: [bool; 2], cheek: [Option<f32>; 2]) -> Vec<(String, OscType)> {
    cheek_release_at(&settings.prefix, out, cheek)
}

/// cheek_release under the parameter prefix `prefix` ("/FT", or "" for none).
fn cheek_release_at(prefix: &str, out: [bool; 2], cheek: [Option<f32>; 2]) -> Vec<(String, OscType)> {
    per_eye_release_at(prefix, CHEEK_PARAMS, out, cheek)
}

/// 0 under `names` (left, right, combined) for each eye's value that went out (`out`) but does not now (`values`), and
/// for the combined one once no eye's does.
fn per_eye_release_at(prefix: &str, names: [&str; 3], out: [bool; 2], values: [Option<f32>; 2]) -> Vec<(String, OscType)> {
    let stopped = [out[0] && values[0].is_none(), out[1] && values[1].is_none(), out.contains(&true) && values == [None; 2]];
    names
        .into_iter()
        .zip(stopped)
        .filter(|(_, stopped)| *stopped)
        .map(|(name, _)| (format!("/avatar/parameters{prefix}/v2/{name}"), OscType::Float(0.0)))
        .collect()
}

/// How closed an eye is the way Steam Link sends it (0 open, 1 shut), from a VRCFT eyelid: 0.75 (relaxed open) and
/// anything widened above it are 0, and 0.75..0 closes it evenly to 1.
fn steamlink_closed(lid: f32) -> f32 {
    (1.0 - lid / LID_RELAXED).clamp(0.0, 1.0)
}

/// The avatar parameters SteamVR's Steam Link sends from its own OSC (measured on SteamVR 2.18.2), in its order and
/// without a prefix, for avatars made for it. Its X is ours (±1 = ±45°, + right), but its Y is ours turned over
/// (+ is down). Its eyelid is how closed the eye is; the squeeze and widen values follow from that as Steam Link
/// works them out (it always sends WidenToggle 1). Each eye's gaze is its own with "move eyes separately", like
/// the VRCFT ones.
fn steamlink_messages(gaze: [f32; 6], lids: [f32; 2]) -> Vec<(String, OscType)> {
    let [left_x, left_y, right_x, right_y, _, _] = gaze;
    let [closed_left, closed_right] = lids.map(steamlink_closed);
    let param = |name: &str, value: OscType| (format!("/avatar/parameters/{name}"), value);
    let mut messages = vec![
        param("LeftEyeX", OscType::Float(left_x)),
        param("LeftEyeY", OscType::Float(-left_y)),
        param("RightEyeX", OscType::Float(right_x)),
        param("RightEyeY", OscType::Float(-right_y)),
    ];
    for (eye, closed) in [("Right", closed_right), ("Left", closed_left)] {
        let shut = closed > 0.5;
        messages.extend([
            param(&format!("{eye}EyeLid"), OscType::Float(closed)),
            param(&format!("{eye}EyeLidExpandedSqueeze"), OscType::Float(if shut { 0.0 } else { 0.8 })),
            param(&format!("{eye}EyeSqueezeToggle"), OscType::Int(i32::from(shut))),
            param(&format!("{eye}EyeWidenToggle"), OscType::Int(1)),
        ]);
    }
    messages
}

/// `EyeTrackingActive`'s value in the type `kind` (a bool, a float, or nothing): for the main VRChat output and the
/// osc extra format (extras.rs).
fn active_value(kind: ActiveType, active: bool) -> Option<OscType> {
    match kind {
        ActiveType::Bool => Some(OscType::Bool(active)),
        ActiveType::Float => Some(OscType::Float(if active { 1.0 } else { 0.0 })),
        ActiveType::Off => None,
    }
}

/// `EyeTrackingActive` as the settings want it sent (a bool, a float, or nothing).
fn active_message(settings: &Settings, active: bool) -> Option<(String, OscType)> {
    let value = active_value(settings.eye_tracking_active, active)?;
    Some((format!("/avatar/parameters{}/EyeTrackingActive", settings.prefix), value))
}

/// The one-time "not active" on pausing, switching away or losing tracking (nothing with "off").
fn send_inactive(output: &mut Output, settings: &Settings) -> Result<(), Box<dyn Error>> {
    match active_message(settings, false) {
        Some((addr, value)) => output.send(&addr, &[value]),
        None => Ok(()),
    }
}

/// Where VRChat is being told that eye tracking is active, if anywhere. When this changes,
/// the old destination gets a final "inactive" so the avatar's eyes do not freeze.
fn vrchat_stream(settings: &Settings) -> Option<(&str, u16, &str, ActiveType)> {
    (settings.sending && settings.output == OutputKind::Vrchat).then(|| {
        (settings.host.as_str(), settings.port(), settings.prefix.as_str(), settings.eye_tracking_active)
    })
}

/// Unit vector in VRChat's HMD space (Unity: +X right, +Y up, +Z forward) for a gaze pair in -1..1; the inverse
/// of `gaze_angles`, so 1 is 45°.
fn gaze_vector([x, y]: [f32; 2]) -> [f32; 3] {
    let quarter = std::f32::consts::FRAC_PI_4;
    let (right, up) = ((x * quarter).tan(), (y * quarter).tan());
    let length = (right * right + up * up + 1.0).sqrt();
    [right / length, up / length, 1.0 / length]
}

/// VRChat's own eye tracking input for the gaze and VRCFT eyelids as sent: it drives the avatar descriptor's Eye
/// Look on any avatar. What it does to an avatar built for VRCFT depends on that avatar's animator (Tracking Control
/// for Eyes & Eyelids): most hand their eyes to animation while EyeTrackingActive is true and keep following the
/// VRCFT parameters, but one that also has Eyelids set up in Eye Look can close its eyelids twice as far (turn
/// native_eyes off for it). SteamVR's own Steam Link OSC sends these same addresses, so it should stay off. Each eye's
/// gaze is its own with "move eyes separately", else the combined one.
fn native_messages(settings: &Settings, gaze: [f32; 6], lids: [f32; 2]) -> Vec<(String, Vec<OscType>)> {
    let floats = |values: &[f32]| -> Vec<OscType> { values.iter().copied().map(OscType::Float).collect() };
    let [left_x, left_y, right_x, right_y, x, y] = gaze;
    let look = if settings.independent_eyes {
        let [left, right] = [[left_x, left_y], [right_x, right_y]].map(gaze_vector);
        ("/tracking/eye/LeftRightVec", floats(&[left, right].concat()))
    } else {
        ("/tracking/eye/CenterVec", floats(&gaze_vector([x, y])))
    };
    vec![
        (look.0.into(), look.1),
        ("/tracking/eye/EyesClosedAmount".into(), floats(&[eyes_closed_amount(lids)])),
    ]
}

/// VRChat's EyesClosedAmount for VRCFT eyelids as sent: one value for both eyes, 0 open to 1 closed; VRChat has
/// nothing for widening or winks.
fn eyes_closed_amount(lids: [f32; 2]) -> f32 {
    let open = (lids[0] + lids[1]) / 2.0 / 0.75;
    (1.0 - open).clamp(0.0, 1.0)
}

/// Where Steam Link's avatar parameters are being sent to, if anywhere. When this changes while eye tracking runs,
/// the old destination gets relaxed open eyes looking ahead (see `send_steamlink_neutral`).
fn steamlink_stream(settings: &Settings) -> Option<(&str, u16)> {
    (settings.sending && settings.output == OutputKind::Vrchat && settings.steamlink_params)
        .then(|| (settings.host.as_str(), settings.port()))
}

/// Relaxed open eyes looking straight ahead, as Steam Link's avatar parameters. Avatars made for Steam Link's OSC
/// have no `EyeTrackingActive` to fall back on, and VRChat keeps the last values, so the eyes would otherwise stay
/// where they were (shut, if tracking was lost in a blink).
fn send_steamlink_neutral(output: &mut Output) -> Result<(), Box<dyn Error>> {
    for (addr, arg) in steamlink_messages([0.0; 6], [LID_RELAXED; 2]) {
        output.send(&addr, &[arg])?;
    }
    Ok(())
}

/// Where VRChat's own eye tracking input is being sent to, if anywhere. When this changes while eye tracking
/// runs, the old destination gets relaxed open eyes looking ahead (see `send_native_neutral`).
fn native_stream(settings: &Settings) -> Option<(&str, u16)> {
    (settings.sending && settings.output == OutputKind::Vrchat && settings.native_eyes)
        .then(|| (settings.host.as_str(), settings.port()))
}

/// Relaxed open eyes looking straight ahead, as VRChat's own eye tracking input. VRChat has no "not active" for
/// it and keeps the last values until its own timeout hands the eyes back to its automatic eye movement, so the
/// eyes would otherwise stay where they were (shut, if tracking was lost in a blink) until then.
fn send_native_neutral(output: &mut Output, settings: &Settings) -> Result<(), Box<dyn Error>> {
    for (addr, args) in native_messages(settings, [0.0; 6], [0.75; 2]) {
        output.send(&addr, &args)?;
    }
    Ok(())
}

/// VRChat's Face Tracking address (vrc_face_tracking).
const FACE_ADDRESS: &str = "/tracking/face/v1";

/// VRChat's Face Tracking blob for a sample (see vrc_face): each eye's eyelid and gaze as sent (its own with "move
/// eyes separately", else the combined one, as for the VRCFT parameters), the eye camera's squint and pupil for the
/// eyes they are used for, and the brows raised with brow_from_widen.
fn face_blob(sample: &Sample) -> [u8; vrc_face::LEN] {
    let [left_x, left_y, right_x, right_y, _, _] = sample.gaze;
    let camera = &sample.camera;
    let eye = |side: usize, gaze: [f32; 2]| vrc_face::Eye {
        lid: sample.lids[side],
        gaze,
        squint: camera.squint[side],
        pupil_dilation: camera.pupil_dilation[side],
        brow: sample.brows.map(|brows| brows[side]),
        cheek: camera.cheek[side],
    };
    vrc_face::blob([eye(0, [left_x, left_y]), eye(1, [right_x, right_y])])
}

/// Where VRChat's Face Tracking input is being sent to, if anywhere. When this changes while eye tracking runs, the
/// old destination gets a neutral blob (see `send_face_neutral`).
fn face_stream(settings: &Settings) -> Option<(&str, u16)> {
    (settings.sending && settings.output == OutputKind::Vrchat && settings.vrc_face_tracking)
        .then(|| (settings.host.as_str(), settings.port()))
}

/// Relaxed open eyes looking straight ahead, pupils and brows at rest, as VRChat's Face Tracking input. VRChat's docs
/// give no timeout for it, so without this the eyes could stay where they were (shut, if tracking was lost in a blink).
fn send_face_neutral(output: &mut Output) {
    output.send_blob(FACE_ADDRESS, &vrc_face::neutral());
}

/// Lets a packet through at most once per interval, on a steady beat that neither bursts nor drifts: the next one is
/// due an interval after the last one was due, or after now if the samples paused for longer than that.
#[derive(Default)]
struct Throttle {
    next: Option<Instant>,
}

impl Throttle {
    /// Whether a packet may go out at `now` (it is then counted as sent).
    fn ready(&mut self, now: Instant, interval: Duration) -> bool {
        if self.next.is_some_and(|next| now < next) {
            return false;
        }
        self.next = Some(match self.next {
            Some(next) if now.duration_since(next) < interval => next + interval,
            _ => now + interval,
        });
        true
    }
}

/// Where VRCFT's LiveLink module is being sent to, if anywhere. When this changes while eye tracking runs, the old
/// destination gets a neutral packet (relaxed open eyes, straight ahead), since the module keeps the last values.
fn livelink_stream(settings: &Settings) -> Option<(&str, u16)> {
    (settings.sending && settings.output == OutputKind::LiveLink).then(|| (settings.host.as_str(), settings.port()))
}

/// Where VRCFT's FrameEyeOSC module is being sent to, if anywhere. When this changes while eye tracking runs, the old
/// destination gets a packet without TRACKING (relaxed open eyes, straight ahead) at once, instead of after the
/// module's one-second timeout.
fn feo_stream(settings: &Settings) -> Option<(&str, u16)> {
    (settings.sending && settings.output == OutputKind::FrameEyeOsc).then(|| (settings.host.as_str(), settings.port()))
}

/// The sequence number in `counter`, which then moves on (wrapping).
fn next_sequence(counter: &mut u32) -> u32 {
    let sequence = *counter;
    *counter = sequence.wrapping_add(1);
    sequence
}

/// A FrameEyeOSC packet without TRACKING (relaxed open eyes looking straight ahead), stamped now.
fn feo_idle_packet(session: u32, sequence: u32) -> [u8; feo::PACKET_LEN] {
    feo::packet(session, sequence, false, feo::time_us(SystemTime::now()), [feo::Eye::NEUTRAL; 2])
}

/// Why the samples stopped, for the log line when tracking is lost.
fn lost_reason(next: &Next) -> String {
    match next {
        Next::Stopped => "eye server not producing".into(),
        Next::Sample(_) => "unreadable sample".into(),
        Next::Waiting => format!("no new samples for {} s", TIMEOUT.as_secs()),
    }
}

/// How well frameeyeosc keeps up with the eye tracker, to tell apart the two reasons the eye data rate can be low:
/// frameeyeosc too slow to take each sample (samples published but not read, or long over one), or the eye tracker
/// itself delivering few.
#[derive(Default)]
struct Pace {
    // Samples the eye server published and frameeyeosc did not read, as noticed over the last RATE_WINDOW.
    missed: VecDeque<(Instant, u32)>,
    // How long each sample of the last RATE_WINDOW took, from reading it until ready to read the next (processing,
    // sending, the status file).
    busy: VecDeque<(Instant, Duration)>,
    // Since when the eye data rate has been below LOW_TRACKER_RATE, and whether that was logged.
    low_since: Option<Instant>,
    low_logged: bool,
}

impl Pace {
    /// Note the samples missed before the one just read.
    fn add_missed(&mut self, now: Instant, missed: u32) {
        if missed > 0 {
            self.missed.push_back((now, missed));
        }
        self.prune(now);
    }

    /// Note how long one sample took.
    fn add_busy(&mut self, now: Instant, busy: Duration) {
        self.busy.push_back((now, busy));
        self.prune(now);
    }

    /// Samples missed in the last RATE_WINDOW. Summed as integers: an empty f32 sum is -0.0, which logs as "-0".
    fn missed_rate(&self, now: Instant) -> f32 {
        let recent = self.missed.iter().filter(|(time, _)| now.duration_since(*time) < RATE_WINDOW);
        recent.map(|(_, missed)| *missed).sum::<u32>() as f32
    }

    /// The longest one sample took in the last RATE_WINDOW, in ms (0 without samples), to 0.1 ms.
    fn max_busy_ms(&self, now: Instant) -> f32 {
        let recent = self.busy.iter().filter(|(time, _)| now.duration_since(*time) < RATE_WINDOW);
        let longest = recent.map(|(_, busy)| *busy).max().unwrap_or_default();
        (longest.as_secs_f32() * 10_000.0).round() / 10.0
    }

    fn prune(&mut self, now: Instant) {
        while self.missed.front().is_some_and(|(time, _)| now.duration_since(*time) >= RATE_WINDOW) {
            self.missed.pop_front();
        }
        while self.busy.front().is_some_and(|(time, _)| now.duration_since(*time) >= RATE_WINDOW) {
            self.busy.pop_front();
        }
    }
}

/// gaze_source "eyeball"'s (and "pupil"'s) files: the factory eye-camera calibration (read once, the first time the
/// source is chosen) and the stores of its maps (eyeball_map.rs: the filter's and the pupil's, each fitted by every
/// whole eye fit), handed to the smoother's eyeball filters; the pupil map's glint-pair slip correction
/// (glint_pair.rs); and the journal's line about how the filters do.
#[derive(Clone, Debug)]
struct EyeballSetup {
    calibration_path: PathBuf,
    map_path: Option<PathBuf>,
    // A replay: the maps' file is only read
    read_only: bool,
    // Taken up (None until the source is first chosen): the filter's maps and the pupil's (eyeball_input)
    store: Option<eyeball_map::MapStore>,
    pupil_store: Option<eyeball_map::MapStore>,
    // What the last whole fit did to the filter's maps and to the pupil's, and when (Unix seconds): status.json
    // "eyeball_map" (the input's in use)
    map_outcome: Option<(f64, eyeball_map::FitOutcome)>,
    pupil_outcome: Option<(f64, eyeball_map::FitOutcome)>,
    // The pupil map's slip correction from the glint pair (kept in the pupil map's file)
    glint: glint_pair::GlintPair,
    // The sample time (s) of the set's last counted sample (or its first sample), to end it by
    set_sample: Option<f64>,
    // ...and when that was by the clock, to end it while no samples come (end_idle_set_by_clock)
    set_seen: Option<Instant>,
    // Whether eyecam-rec is to look for the glints (eyecam_ctl.rs, on its thread), and whether the panel's gaze error
    // check runs (the calibration and maps are then taken up whatever gaze_source says, for its other runs)
    glints: Arc<AtomicBool>,
    measuring: bool,
    // The input the maps were last handed over for
    input: Option<config::EyeballInput>,
    // When the calibration was last tried (while it can't be read, again every CALIBRATION_RETRY), and whether the
    // failure was said
    calibration_tried: Option<Instant>,
    calibration_failure_said: bool,
    // The journal line: when it was last written, and the counts then
    last_log: Option<f64>,
    logged: ([u64; 2], [[u64; 6]; 2], u64),
}

impl EyeballSetup {
    /// The journal's line about the filters comes once per this long (s).
    const LOG_S: f64 = 60.0;
    /// A calibration that could not be read is tried again this often while the source is chosen.
    const CALIBRATION_RETRY: Duration = Duration::from_secs(60);

    fn new(calibration_path: PathBuf, map_path: Option<PathBuf>) -> Self {
        Self {
            calibration_path,
            map_path,
            read_only: false,
            store: None,
            pupil_store: None,
            map_outcome: None,
            pupil_outcome: None,
            glint: glint_pair::GlintPair::default(),
            set_sample: None,
            set_seen: None,
            glints: Arc::new(AtomicBool::new(false)),
            measuring: false,
            input: None,
            calibration_tried: None,
            calibration_failure_said: false,
            last_log: None,
            logged: Default::default(),
        }
    }

    /// For a replay: the maps' file is never written.
    fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Whatever gaze_source says (every whole eye fit makes the camera maps while the eye cameras run, and the gaze
    /// error check scores them): the calibration read and handed to `smoother` (the first time, and while it can't be
    /// read again every CALIBRATION_RETRY: /persist may come up late), and the maps the first time. The lines to log (a
    /// failure is said once, and the success when it comes).
    fn prepare(&mut self, settings: &Settings, smoother: &mut Smoother) -> Vec<String> {
        let mut lines = Vec::new();
        let due = self.calibration_tried.is_none_or(|at| at.elapsed() >= Self::CALIBRATION_RETRY);
        if !smoother.eyeball.has_calibration() && due {
            self.calibration_tried = Some(Instant::now());
            let path = self.calibration_path.display();
            match eyeball::load_calibration(&self.calibration_path) {
                Ok(calibration) => {
                    smoother.eyeball.set_calibration(Some(calibration));
                    lines.push(format!("Eyeball source: eye-camera calibration read from {path}"));
                }
                Err(error) if !self.calibration_failure_said => {
                    self.calibration_failure_said = true;
                    let what = if settings.gaze_source == config::GazeSource::Eyeball {
                        format!("gaze_source \"{}\" acts as \"valve\"", if settings.pupil_source { "pupil" } else { "eyeball" })
                    } else {
                        "the eye fits make no eye-camera maps".to_owned()
                    };
                    lines.push(format!(
                        "Eyeball source: no eye-camera calibration ({error}); {what} (tried again every {} s)",
                        Self::CALIBRATION_RETRY.as_secs()
                    ));
                }
                Err(_) => {}
            }
        }
        if self.store.is_none() {
            let read_only = self.read_only;
            let mut load = |input| {
                let (store, line) = eyeball_map::MapStore::load_input(self.map_path.clone(), input);
                lines.push(line);
                if read_only { store.read_only() } else { store }
            };
            let store = load(config::EyeballInput::Filter);
            let pupil = load(config::EyeballInput::Pupil);
            self.glint = glint_pair::GlintPair::from_file(pupil.extra());
            if self.glint.calibration().iter().any(Option::is_some) {
                let correction = self.glint.correction();
                // ("calibrated" with K from the fit as before; how else, when it came from its cells or is the usual one)
                let word = |cal: Option<glint_pair::EyeCal>| match cal.map(|cal| cal.from) {
                    None => "none",
                    Some(glint_pair::KFrom::Fit) => "calibrated",
                    Some(glint_pair::KFrom::Cells) => "calibrated, K from the fit's pupil cells",
                    Some(glint_pair::KFrom::Usual) => "calibrated, the usual K",
                };
                // (the pupil cells with an offset: 0 for a calibration from before them)
                let cells = self.glint.calibration().map(|cal| cal.map_or(0, |cal| cal.offsets.len()));
                lines.push(format!(
                    "Pupil slip: the glint pair's calibration read with the pupil map (L {}, R {}; correction L {:+.1} \
                     {:+.1}, R {:+.1} {:+.1} px; offsets at L {} / R {} pupil cells)",
                    word(self.glint.calibration()[0]),
                    word(self.glint.calibration()[1]),
                    correction[0][0],
                    correction[0][1],
                    correction[1][0],
                    correction[1][1],
                    cells[0],
                    cells[1]
                ));
            }
            let short = self.glint.short();
            if short.contains(&true) {
                let eyes = match short {
                    [true, true] => "both eyes",
                    [true, false] => "the left eye",
                    _ => "the right eye",
                };
                lines.push(format!(
                    "Pupil slip: too few glint pairs seen at the last whole fit for {eyes}: no slip correction until a \
                     whole fit calibrates it"
                ));
            }
            self.store = Some(store);
            self.pupil_store = Some(pupil);
        }
        // What each eye's map takes (eyeball_input; "pupil" with gaze_source "pupil"): the filter's angles or the
        // pupil's place, each with its own maps
        let input = settings.eyeball_input;
        smoother.eyeball.set_input(input);
        if self.input.replace(input).is_some_and(|before| before != input) {
            let kind = if input == config::EyeballInput::Filter { "" } else { " (pupil)" };
            let state = if self.maps_for(input).is_some() { "its own map used" } else { "no map for it yet" };
            lines.push(format!("eyeball_input \"{}\": Eyeball map{kind}: {state}", input.name()));
        }
        smoother.eyeball.maps = self.maps_for(input);
        smoother.eyeball.shift = [0, 1].map(|eye| self.glint.shift(eye));
        lines
    }

    /// The maps fitted on `input`, if any.
    fn maps_for(&self, input: config::EyeballInput) -> Option<[pupil::EyeMap; 2]> {
        let store = if input == config::EyeballInput::Filter { &self.store } else { &self.pupil_store };
        store.as_ref().and_then(|store| store.maps)
    }

    /// What the last whole fit did to the maps of the input in use (status.json "eyeball_map").
    fn outcome_for(&self, input: config::EyeballInput) -> Option<(f64, eyeball_map::FitOutcome)> {
        if input == config::EyeballInput::Filter { self.map_outcome } else { self.pupil_outcome }
    }

    /// A gaze capture starts (with gaze_source "eyeball" or "pupil", and not while a guest test holds the maps): a
    /// centre capture (a re-center, or a whole fit's first dot) re-zeroes the pupil map's slip correction and starts a
    /// set for the glint pair's calibration (glint_pair.rs GlintPair::start_set). The line to log.
    fn capture_started(&mut self, target: &str) -> Option<String> {
        (target == eyeball_map::DOTS[0].0).then(|| self.glint.start_set())
    }

    /// Each sample: whether the capture running counted it (the glint pair collects its frames then), and eyecam-rec's
    /// values with their glints. The lines to log (an estimate taken up after a centre capture, a step of the slip
    /// correction, and the file saved with them; and once per glint_pair::SUMMARY_S how the estimates went). While a
    /// guest test holds the owner's maps (`guest_held`, guest.rs) the glint pair takes no frame: the guest's eyes would step the owner's correction and write it to the owner's
    /// pupil map (when the owner wears it again, the gap of more than its window starts the estimates over).
    /// A set of captures also ends GlintPair's SET_IDLE_S after its last counted sample by the samples' own time
    /// (`now`, s): with the headset taken off after a re-center, no eye-camera frames come to end it by theirs, and
    /// glints_wanted would ask eyecam-rec for the glints on and on.
    fn glint_sample(&mut self, live: Option<&Live>, counted: bool, guest_held: bool, now: f64) -> Vec<String> {
        let counted = counted && !guest_held;
        self.glint.collecting(counted);
        let mut lines = Vec::new();
        if !self.glint.in_set() || !now.is_finite() {
            self.set_sample = None;
            self.set_seen = None;
        } else if counted || self.set_sample.is_none() {
            self.set_sample = Some(now);
            self.set_seen = Some(Instant::now());
        } else if self.set_sample.is_some_and(|last| now - last > glint_pair::SET_IDLE_S) && self.glint.end_idle_set() {
            self.set_sample = None;
            self.set_seen = None;
            lines.push(format!(
                "Pupil slip: no capture for {} s, the re-center's set ended",
                glint_pair::SET_IDLE_S
            ));
        }
        if guest_held {
            return lines;
        }
        let step = self.glint.feed(live);
        // (how the estimates went: for the journal only, nothing changed to save)
        let summaries = self.glint.take_summaries();
        lines.extend(self.glint.take_lines());
        lines.extend(step.as_ref().map(glint_pair::GlintPair::step_line));
        if lines.is_empty() {
            return summaries;
        }
        if let Some(store) = &mut self.pupil_store {
            lines.extend(store.set_extra(self.glint.file_text()));
        }
        lines.extend(summaries);
        lines
    }

    /// Looked at once a second, also while no eye samples come: should taking the headset off (or the eye tracker
    /// stopping) stop the eye tracker's samples as well as the eye-camera frames, neither would end a re-center's set
    /// by its own time (glint_sample), and glints_wanted would keep asking eyecam-rec for the glints. A set with no counted sample for SET_IDLE_S by the
    /// clock (`now`) ends here. The line to log, if it ended.
    fn end_idle_set_by_clock(&mut self, now: Instant) -> Option<String> {
        if !self.glint.in_set() {
            self.set_seen = None;
            return None;
        }
        let seen = *self.set_seen.get_or_insert(now);
        if now.saturating_duration_since(seen).as_secs_f64() <= glint_pair::SET_IDLE_S || !self.glint.end_idle_set() {
            return None;
        }
        self.set_sample = None;
        self.set_seen = None;
        Some(format!(
            "Pupil slip: no capture for {} s and no eye samples, the re-center's set ended",
            glint_pair::SET_IDLE_S
        ))
    }

    /// Whether eyecam-rec is to look for the glints now: with gaze_source "pupil"; with the cameras' calibration
    /// (`camera`), whatever the source, while a capture runs or a set of them goes on (a whole fit makes the pupil map
    /// and the glint pair's calibration too); while the panel's gaze error check runs.
    fn glints_wanted(&self, settings: &Settings, capturing: bool, camera: bool) -> bool {
        settings.pupil_source || (camera && (capturing || self.glint.in_set())) || self.measuring
    }

    /// A gaze capture finished (with gaze_source "eyeball" or "pupil"): its eyeball filter medians, and each eye's
    /// filter's epoch over the samples they are of (capture.rs Capture::eyeball_epochs; None: it started over or
    /// re-took its angles among them), to the filter's store; its pupil medians to the pupil's (and the glint pair:
    /// a centre taken or not, the end of a whole fit); the maps in use to `smoother`.
    fn capture_done(
        &mut self,
        target: &str,
        medians: [Option<([f32; 2], u32)>; 2],
        epochs: [Option<u32>; 2],
        pupil_medians: [Option<([f32; 2], u32)>; 2],
        smoother: &mut Smoother,
    ) -> Vec<String> {
        let (Some(store), Some(pupil)) = (&mut self.store, &mut self.pupil_store) else {
            return Vec::new();
        };
        let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64());
        // Where each eye's centre stood (and whether it counted), then what the capture did to the map
        let mut lines = vec![smoother.eyeball.centre_line()];
        // (an eye the filter's map can't count for want of its pupil is said to be so, not unsettled)
        store.pupils_seen(pupil_medians.map(|m| m.map_or(0, |(_, n)| n)));
        lines.extend(store.capture_done_in(target, medians, epochs));
        if let Some(outcome) = store.outcome.take() {
            self.map_outcome = Some((now, outcome));
        }
        // The pupil's map from the same capture (its places never start over: one epoch)
        let before = pupil.maps;
        let said = pupil.capture_done_in(target, pupil_medians, [Some(0); 2]);
        lines.extend(said.into_iter().map(|line| format!("(pupil) {line}")));
        if target == eyeball_map::DOTS[0].0 {
            // (a re-center moves both eyes' centres or neither; one refused, too far, keeps the map's centre, and the
            // glint pair then takes no estimate up for it: a slip after that still steps)
            let taken = pupil.centre_taken();
            self.glint.centre_done([taken == [true; 2]; 2]);
        } else if target == eyeball_map::END_TARGET {
            let fitted = [0, 1].map(|eye| pupil.maps.is_some_and(|maps| before.is_none_or(|old| old[eye] != maps[eye])));
            lines.extend(self.glint.end_set(fitted));
        }
        lines.extend(pupil.set_extra(self.glint.file_text()));
        if let Some(outcome) = pupil.outcome.take() {
            self.pupil_outcome = Some((now, outcome));
        }
        smoother.eyeball.maps = self.maps_for(smoother.eyeball.input());
        lines
    }

    /// config.json was read again: maps whose file the panel removed ("Reset", "Reset all") are no longer used, and
    /// the last fit's outcome goes from status.json with them (eyeball_map.rs MapStore::forget_removed). The lines to
    /// log.
    fn forget_removed(&mut self, smoother: &mut Smoother) -> Vec<String> {
        let (Some(store), Some(pupil)) = (&mut self.store, &mut self.pupil_store) else {
            return Vec::new();
        };
        let mut lines = store.forget_removed();
        if !lines.is_empty() {
            self.map_outcome = None;
        }
        let gone = pupil.forget_removed();
        if !gone.is_empty() {
            // (the glint pair's calibration was kept with that map)
            self.pupil_outcome = None;
            self.glint = glint_pair::GlintPair::default();
            lines.extend(gone);
        }
        if !lines.is_empty() {
            smoother.eyeball.maps = self.maps_for(smoother.eyeball.input());
        }
        lines
    }

    /// Once per LOG_S while the source runs: each eye's frames and how they went, the re-takes, the time per frame.
    fn log_line(&mut self, time: f64, settings: &Settings, smoother: &Smoother) -> Option<String> {
        let gaze = &smoother.eyeball;
        if settings.gaze_source != config::GazeSource::Eyeball || !gaze.has_calibration() {
            self.last_log = None;
            return None;
        }
        let since = *self.last_log.get_or_insert(time);
        if time - since < Self::LOG_S && time >= since {
            return None;
        }
        self.last_log = Some(time);
        let (frames, updates, busy) = self.logged;
        self.logged = (gaze.frames, gaze.updates, gaze.busy_ns);
        let eye = |e: usize| {
            let n = gaze.frames[e].saturating_sub(frames[e]);
            let share = |u: eyeball::Update| {
                100.0 * gaze.updates[e][u as usize].saturating_sub(updates[e][u as usize]) as f64 / n.max(1) as f64
            };
            format!(
                "{} {n} frames (ellipse {:.0}%, pupil only {:.0}%, no pupil {:.0}%, refused {:.0}%)",
                ["L", "R"][e],
                share(eyeball::Update::Ellipse),
                share(eyeball::Update::PupilOnly),
                share(eyeball::Update::NoPupil),
                share(eyeball::Update::Rejected) + share(eyeball::Update::Implausible)
            )
        };
        let n = gaze.frames.iter().sum::<u64>().saturating_sub(frames.iter().sum::<u64>());
        let us = gaze.busy_ns.saturating_sub(busy) as f64 / 1e3 / n.max(1) as f64;
        let retakes = gaze.retakes();
        Some(format!(
            "Eyeball source over the last {:.0} s: {}, {}; re-takes so far L {} R {}; {us:.1} us per sample and frame; map {}",
            Self::LOG_S,
            eye(0),
            eye(1),
            retakes[0],
            retakes[1],
            if gaze.maps.is_some() { "fitted" } else { "none yet (a whole eye fit makes one)" }
        ))
    }
}

/// Everything the main loop keeps between samples.
struct Bridge {
    config: Config,
    settings: Settings,
    output: Output,
    smoother: Smoother,
    calibration: LidCalibration,
    started: SystemTime,
    active_since: Option<Instant>,
    last_data: Option<Instant>,
    latest: Option<Sample>,
    // When the samples of the last RATE_WINDOW went out, and when they came in from the tracker.
    sent: VecDeque<Instant>,
    received: VecDeque<Instant>,
    // The gaze capture the panel asked for, while it runs, and the latest one's result.
    capture: Option<Capture>,
    capture_result: Option<CaptureResult>,
    // Each eye's pupil pair while fresh, for the captures (whatever gaze_source says, so the panel's eye fit has them).
    capture_pupils: pupil::Fresh,
    // The journal's lines about where the gaze comes from (gaze_source "pupil").
    source_log: pupil::SourceLog,
    // gaze_source "eyeball": the cameras' calibration and the maps, taken up the first time it is chosen.
    eyeball: EyeballSetup,
    // The panel's debug gaze dots and eye preview (only while gaze_debug_dots is on or the panel listens).
    dots: dots::DotStream,
    // gaze_debug_dots_compare and the panel's gaze error check: the settings with the other gaze_source, and a
    // smoother of its own, for the other source's gaze (other_run); None while neither wants it.
    compare: Option<(Settings, Box<Smoother>)>,
    // The panel's gaze error check (only while it binds its socket): both sources' gaze each sample.
    measure: dots::DotStream,
    // ...and the eye-camera sources not in use, each worked out again for it (measure_sources); none while it doesn't
    // run.
    measure_runs: Vec<MeasureRun>,
    // The panel's guest eye test (only while it binds its socket): the owner's learning held (guest.rs).
    guest: guest::GuestHold,
    // When the last neutral Live Link packet went out.
    livelink_neutral: Option<Instant>,
    // Keeps the Live Link samples at or below LIVELINK_MAX_HZ.
    livelink_throttle: Throttle,
    // This run's FrameEyeOSC session, the next packet's sequence number, and when the last one without TRACKING went
    // out.
    feo_session: u32,
    feo_sequence: u32,
    feo_idle: Option<Instant>,
    // Whether frameeyeosc keeps up with the eye tracker.
    pace: Pace,
    // eyecam-rec's live eye-camera values, and the newest read of them.
    camera: LiveReader,
    camera_live: Option<Live>,
    // Which eyes' squint went out to VRChat with the last sample, so it can be set back to 0 when it stops.
    squint_out: [bool; 2],
    // Which eyes' cheek squint (camera_cheek) went out to VRChat with the last sample, likewise.
    cheek_out: [bool; 2],
    // Whether brows (brow_from_widen) went out to VRChat with the last sample, likewise.
    brow_out: bool,
    // In LiveLink mode, the eye camera's pupils straight to VRChat (see pupil_stream): a sender of its own, so the
    // Live Link rate and drops stay the LiveLink module's.
    pupil_output: Output,
    // The pupil dilation's bits that went out (pupil_bits), wherever pupils go to VRChat.
    pupil_bits: PupilBits,
    // The extra outputs (extra_outputs): more destinations next to the main output.
    extras: extras::Extras,
}

impl Bridge {
    /// Take changed settings without restarting.
    fn apply(&mut self, reload: Reload) -> Result<(), Box<dyn Error>> {
        let Reload {
            settings,
            reset_calibration,
            gaze_capture,
        } = reload;
        if let Some(request) = gaze_capture {
            eprintln!("Gaze capture {} ({}) asked for", request.id, request.target);
            // (with the cameras' calibration, whatever gaze_source says: a centre capture re-zeroes the pupil map's slip
            // correction; not for a guest's, which go into no map)
            if self.smoother.eyeball.has_calibration()
                && !self.guest.held()
                && let Some(line) = self.eyeball.capture_started(&request.target)
            {
                eprintln!("{line}");
            }
            let capture = Capture::new(request);
            self.capture_result = Some(capture.result(CaptureState::Running));
            self.capture = Some(capture);
        }
        let stream = vrchat_stream(&self.settings);
        if self.active_since.is_some() && stream.is_some() && stream != vrchat_stream(&settings) {
            send_inactive(&mut self.output, &self.settings)?;
        }
        if self.squint_out.contains(&true) && stream != vrchat_stream(&settings) {
            self.release_squint()?;
        }
        if self.cheek_out.contains(&true) && vrchat_stream(&self.settings) != vrchat_stream(&settings) {
            self.release_cheek()?;
        }
        if self.brow_out && vrchat_stream(&self.settings) != vrchat_stream(&settings) {
            self.release_brows()?;
        }
        let stream = steamlink_stream(&self.settings);
        if self.active_since.is_some() && stream.is_some() && stream != steamlink_stream(&settings) {
            send_steamlink_neutral(&mut self.output)?;
        }
        let stream = native_stream(&self.settings);
        if self.active_since.is_some() && stream.is_some() && stream != native_stream(&settings) {
            send_native_neutral(&mut self.output, &self.settings)?;
        }
        let stream = face_stream(&self.settings);
        if self.active_since.is_some() && stream.is_some() && stream != face_stream(&settings) {
            send_face_neutral(&mut self.output);
        }
        let stream = livelink_stream(&self.settings);
        if self.active_since.is_some() && stream.is_some() && stream != livelink_stream(&settings) {
            self.send_livelink_neutral();
        }
        let stream = feo_stream(&self.settings);
        let mut idle = None;
        if self.active_since.is_some() && stream.is_some() && stream != feo_stream(&settings) {
            let packet = self.next_feo_idle();
            self.output.send_datagram(&packet);
            idle = Some(packet);
        }
        // Each extra whose stream stops or changes gets its final message; for feo1 the same packet without TRACKING
        // as the main output's when that stops too (pausing), so the sequence moves on by one for all of them
        let (session, sequence) = (self.feo_session, &mut self.feo_sequence);
        self.extras.apply(&settings, self.active_since.is_some(), &mut || {
            idle.get_or_insert_with(|| feo_idle_packet(session, next_sequence(sequence))).to_vec()
        });
        self.output.set_target(Target::of(&settings));
        self.output.set_lan_only(settings.lan_only);
        // Nothing to set back when the pupils stop going there: they just hold
        self.pupil_output.set_target(pupil_target(&settings));
        self.pupil_output.set_lan_only(settings.lan_only);
        // All the bits again with the next sample, wherever they go now and however many
        self.pupil_bits.reset();
        if self.settings.raw && !settings.raw {
            self.smoother.restart_smoothing();
        }
        self.smoother.configure(&settings);
        // The extra dot's pipeline starts over with the new settings (and the check's other camera sources)
        self.compare = None;
        self.measure_runs.clear();
        if reset_calibration {
            eprintln!("Starting eyelid calibration over");
            self.calibration.reset(settings.lid_open);
        }
        for line in self.eyeball.forget_removed(&mut self.smoother) {
            eprintln!("{line}");
        }
        self.settings = settings;
        Ok(())
    }

    fn on_sample(&mut self, data: EyeData) -> Result<(), Box<dyn Error>> {
        let now = Instant::now();
        let previous = self.last_data.replace(now);
        if self.active_since.is_none() {
            match previous {
                Some(last) => eprintln!(
                    "Eye tracking resumed after {:.1} s",
                    now.duration_since(last).as_secs_f32()
                ),
                None => eprintln!("Eye tracking started"),
            }
        }
        let since = *self.active_since.get_or_insert(now);
        // A guest test holds the eyelid calibration (guest.rs): nothing learned from the guest's eyes, nothing saved.
        // (A gap in the samples long enough to be the headset taken off ends the wait after the test, here at once.)
        self.guest.sample(now, previous);
        self.check_guest(now);
        let settled = since.elapsed() >= CAL_SETTLE && !self.guest.held();
        self.read_camera();
        for line in self.eyeball.prepare(&self.settings, &mut self.smoother) {
            eprintln!("{line}");
        }
        let camera = self.camera_live.as_ref();
        let sample = step(&self.settings, &mut self.smoother, &mut self.calibration, &data, settled, camera);
        if let Some(line) = self.eyeball.log_line(data.sample_time, &self.settings, &self.smoother) {
            eprintln!("{line}");
        }
        if self.settings.pupil_slip_correction
            && let Some(line) = self.smoother.slip.log_line(data.sample_time)
        {
            eprintln!("{line}");
        }
        if self.settings.gaze_guard
            && let Some(line) = self.smoother.guard.log_line(data.sample_time, sample.guard.is_some())
        {
            eprintln!("{line}");
        }
        if self.settings.lid_calibration && settled {
            self.calibration.save_if_due();
        }
        if self.settings.sending {
            // The FrameEyeOSC packet, built once for the main output and every feo1 extra (one sequence for all)
            let feo = (self.settings.output == OutputKind::FrameEyeOsc || self.extras.wants_feo()).then(|| {
                let sequence = self.next_feo_sequence();
                feo_packet(&sample, self.feo_session, sequence, feo::time_us(SystemTime::now()))
            });
            let sent = if self.settings.output == OutputKind::LiveLink {
                // The newest sample, at most LIVELINK_MAX_HZ times a second; the ones in between are dropped
                let interval = Duration::from_secs(1) / LIVELINK_MAX_HZ;
                let ready = self.livelink_throttle.ready(now, interval);
                if ready {
                    self.output.send_datagram(&livelink_packet(&sample, livelink::time_of_day(SystemTime::now())));
                    // At the same pace
                    if pupil_stream(&self.settings).is_some() {
                        let bits = self.pupil_bits.messages(&self.settings, pupil_dilation(&sample.camera), now);
                        for (addr, arg) in pupil_messages(&self.settings, &sample.camera).into_iter().chain(bits) {
                            self.pupil_output.send(&addr, &[arg])?;
                        }
                    }
                }
                ready
            } else if let Some(packet) = feo.as_ref().filter(|_| self.settings.output == OutputKind::FrameEyeOsc) {
                self.output.send_datagram(packet);
                true
            } else {
                for (addr, arg) in osc_messages(&self.settings, &sample) {
                    self.output.send(&addr, &[arg])?;
                }
                for (addr, arg) in self.pupil_bits.messages(&self.settings, pupil_dilation(&sample.camera), now) {
                    self.output.send(&addr, &[arg])?;
                }
                for (addr, arg) in squint_release(&self.settings, self.squint_out, sample.camera.squint) {
                    self.output.send(&addr, &[arg])?;
                }
                self.squint_out = sample.camera.squint.map(|squint| squint.is_some());
                for (addr, arg) in cheek_release(&self.settings, self.cheek_out, sample.camera.cheek) {
                    self.output.send(&addr, &[arg])?;
                }
                self.cheek_out = sample.camera.cheek.map(|cheek| cheek.is_some());
                for (addr, arg) in brow_release(&self.settings, self.brow_out, sample.brows) {
                    self.output.send(&addr, &[arg])?;
                }
                self.brow_out = sample.brows.is_some();
                if native_stream(&self.settings).is_some() {
                    for (addr, args) in native_messages(&self.settings, sample.gaze, sample.lids) {
                        self.output.send(&addr, &args)?;
                    }
                }
                if face_stream(&self.settings).is_some() {
                    self.output.send_blob(FACE_ADDRESS, &face_blob(&sample));
                }
                true
            };
            if sent && self.output.addr().is_some() {
                self.sent.push_back(now);
            }
            self.extras.send_sample(now, feo.as_deref(), &sample);
        }
        self.received.push_back(now);
        for times in [&mut self.sent, &mut self.received] {
            while times.front().is_some_and(|time| time.elapsed() >= RATE_WINDOW) {
                times.pop_front();
            }
        }
        // The other gaze source, worked out again (other_run) for the compare dot and for the panel's gaze error
        // check; never for what is sent. It starts cold when it is first wanted (a smoother of its own, from this
        // sample): for the check that is when the panel's socket is first seen, within LOOK_INTERVAL (1 s) of the
        // check's start, and the check counts nothing before 1 s after its first place, 4 s after its start (its
        // 3 s countdown), so the smoothing has had about 3 s to settle
        let dots = self.dots.wanted(self.settings.gaze_debug_dots, now);
        let measuring = self.measure.wanted(false, now);
        let compare_dot = dots && self.settings.gaze_debug_dots && self.settings.gaze_debug_dots_compare;
        let other = if compare_dot || measuring { self.other_run(&data) } else { None };
        if other.is_none() {
            self.compare = None;
        }
        if dots {
            // The other gaze source's dot first, so the panel has it when this sample's own datagram comes
            if compare_dot && let Some(other) = &other {
                self.dots.send_other(&compare_dot_of(&self.settings, &data, other));
            }
            self.dots.send(&dot_sample(&self.settings, &data, &sample, self.camera_live.as_ref()));
        }
        if measuring {
            // The raw values first (the pupil pair and the eye camera's, so a record can redo the pupil gaze), then the
            // gaze guard's (gaze_guard), so the panel has both when this sample's own datagram comes
            self.measure.send_raw(&dots::RawSample::of(data.sample_time, &data.extra, self.camera_live.as_ref()));
            let (measure, guard) = measure_sample(&self.settings, &data, &sample, other.as_ref());
            if let Some(guard) = &guard {
                self.measure.send_guard(guard);
            }
            let sources = self.measure_sources(&data, &sample);
            self.measure.send_sources(&sources);
            self.measure.send_measure(&measure);
        } else {
            self.measure_runs.clear();
        }
        let pupils = self.capture_pupils.update(data.sample_time, &data.extra);
        let mut counted = false;
        if let Some(capture) = &mut self.capture {
            let gaze = [sample.raw_gaze[4], sample.raw_gaze[5]];
            let eye_x = [sample.raw_gaze[0], sample.raw_gaze[2]];
            let usable = sample.capture_usable();
            let open = sample.camera_open();
            // Each eye's filter direction and its pupil's place (less the slip correction), whichever eyeball_input
            // is in use: a whole fit makes both maps, whatever gaze_source says (none without the eye cameras)
            let gaze_eyes = &self.smoother.eyeball;
            let (eyes, rays) = if !gaze_eyes.has_calibration() {
                ([None; 2], [None; 2])
            } else if gaze_eyes.input() == config::EyeballInput::Filter {
                (sample.eyeball_eyes, gaze_eyes.pupil_rays(data.sample_time))
            } else {
                (gaze_eyes.filter_settled(data.sample_time), sample.eyeball_eyes)
            };
            capture.note_epochs(gaze_eyes.filter_epochs());
            let done = capture.add_with_eyes(data.sample_time, gaze, eye_x, data.openness, open, usable, pupils, eyes, rays);
            counted = capture.counted() && !self.guest.held();
            if done {
                self.finish_capture();
            }
        }
        // The glint pair (gaze_source "pupil"'s slip correction) takes this sample's eye-camera frames, collecting them
        // for its calibration while a capture of a fit counts them; none while a guest test holds the owner's maps
        let guest_held = self.guest.held();
        for line in self.eyeball.glint_sample(self.camera_live.as_ref(), counted, guest_held, data.sample_time) {
            eprintln!("{line}");
        }
        self.eyeball.measuring = measuring;
        let camera = self.smoother.eyeball.has_calibration();
        let wanted = self.eyeball.glints_wanted(&self.settings, self.capture.is_some(), camera);
        self.eyeball.glints.store(wanted, Ordering::Relaxed);
        let eyeball = self.settings.gaze_source == config::GazeSource::Eyeball;
        self.source_log.note_fallback(self.smoother.pupil.stood_in(), self.smoother.pupil.turned());
        self.source_log.note_back(self.smoother.pupil.back());
        for line in self.source_log.note(data.sample_time, sample.gaze_in_use) {
            if eyeball {
                eprintln!("{}", line.replacen("Gaze source", "Gaze source (eyeball)", 1));
            } else {
                eprintln!("{line}");
            }
        }
        self.latest = Some(sample);
        Ok(())
    }

    /// The other gaze source (with both eyes' pupil maps; None without them): the sample worked through a second time
    /// with the other gaze_source and a smoother of its own, so it is what that source would have sent (correction,
    /// smoothing, hold and gaze scale included). For the compare dot and the panel's gaze error check only: the
    /// bridge's own smoother, sample and status are not touched.
    fn other_run(&mut self, data: &EyeData) -> Option<Sample> {
        // gaze_source "eyeball": the other is Valve's, while the eyeball source has its maps
        if self.settings.gaze_source == config::GazeSource::Eyeball {
            self.smoother.eyeball.maps.filter(|_| self.smoother.eyeball.has_calibration())?;
        } else {
            pupil::mapped(&self.settings)?;
        }
        let valve = self.settings.gaze_source != config::GazeSource::Valve;
        let (other, smoother) = self.compare.get_or_insert_with(|| {
            let source = if valve { config::GazeSource::Valve } else { config::GazeSource::Pupil };
            let other = Settings {
                gaze_source: source,
                ..self.settings.clone()
            };
            let smoother = Box::new(Smoother::new(&other));
            (other, smoother)
        });
        Some(process(other, smoother, lid_scales(other, &self.calibration), data, self.camera_live.as_ref()))
    }

    /// The panel's gaze error check: both eye-camera sources' gaze for this sample (dots::SourcesMeasure), so it can
    /// score all three on the same dots. The one in use is the sample's own; another with its maps (and the cameras'
    /// calibration) is worked out again with a smoother of its own, its eyeball filters started from the bridge's as
    /// they are when the check is first seen (they run with every source while the cameras' calibration is there, so
    /// they are warm with gaze_source "valve" too); never for what is sent. None for a source without its maps.
    fn measure_sources(&mut self, data: &EyeData, sample: &Sample) -> dots::SourcesMeasure {
        let calibrated = self.smoother.eyeball.has_calibration();
        let in_use = (self.settings.gaze_source == config::GazeSource::Eyeball).then(|| self.smoother.eyeball.input());
        let mut out = [None; 2];
        for (k, input) in [config::EyeballInput::Filter, config::EyeballInput::Pupil].into_iter().enumerate() {
            let Some(maps) = self.eyeball.maps_for(input).filter(|_| calibrated) else {
                self.measure_runs.retain(|run| run.input != input);
                continue;
            };
            if in_use == Some(input) {
                out[k] = Some(source_gaze(sample));
                continue;
            }
            let index = match self.measure_runs.iter().position(|run| run.input == input) {
                Some(index) => index,
                None => {
                    let settings = Settings {
                        gaze_source: config::GazeSource::Eyeball,
                        eyeball_input: input,
                        pupil_source: input == config::EyeballInput::Pupil,
                        ..self.settings.clone()
                    };
                    let mut smoother = Box::new(Smoother::new(&settings));
                    smoother.eyeball = self.smoother.eyeball.clone();
                    smoother.pupil.hold_turn(self.guest.held());
                    self.measure_runs.push(MeasureRun { input, settings, smoother });
                    self.measure_runs.len() - 1
                }
            };
            let run = &mut self.measure_runs[index];
            run.smoother.eyeball.set_input(input);
            run.smoother.eyeball.maps = Some(maps);
            run.smoother.eyeball.shift = self.smoother.eyeball.shift;
            let scales = lid_scales(&run.settings, &self.calibration);
            let other = process(&run.settings, &mut run.smoother, scales, data, self.camera_live.as_ref());
            out[k] = Some(source_gaze(&other));
        }
        dots::SourcesMeasure { time: data.sample_time, eyeball: out[0], pupil: out[1] }
    }

    /// End the running gaze capture, if it has waited too long for samples.
    /// Look at the guest eye test's hold (guest.rs) when due: the panel's socket, and once the panel let go, the
    /// headset taken off (no sample for guest::OFF_RELEASE).
    fn check_guest(&mut self, now: Instant) {
        if let Some(line) = self.guest.update(now, self.last_data) {
            eprintln!("{line}");
        }
        // (nothing of how the eye server's gaze is turned goes from the owner to the guest, or back)
        let held = self.guest.held();
        self.smoother.pupil.hold_turn(held);
        for run in &mut self.measure_runs {
            run.smoother.pupil.hold_turn(held);
        }
    }

    fn check_capture(&mut self) {
        if self.capture.as_ref().is_some_and(Capture::timed_out) {
            self.finish_capture();
        }
    }

    fn finish_capture(&mut self) {
        if let Some(capture) = self.capture.take() {
            let result = capture.result(CaptureState::Done);
            eprintln!("{}", result.log_line());
            // With the cameras' calibration (whatever gaze_source says): the eyes' filter medians and pupil places for
            // the camera maps (a re-center, or a whole fit's dots); not while a guest test holds the owner's maps
            // (guest.rs)
            let camera = self.smoother.eyeball.has_calibration();
            if camera && self.guest.held() {
                eprintln!("Guest test: gaze capture {} not used for the eyeball map", capture.target());
            } else if camera {
                let epochs = capture.eyeball_epochs(self.smoother.eyeball.filter_epochs());
                let medians = capture.eyeball_medians();
                let pupil_medians = capture.pupil_ray_medians();
                let smoother = &mut self.smoother;
                for line in self.eyeball.capture_done(capture.target(), medians, epochs, pupil_medians, smoother) {
                    eprintln!("{line}");
                }
            }
            self.capture_result = Some(result);
        }
    }

    fn on_lost(&mut self, reason: &str) -> Result<(), Box<dyn Error>> {
        eprintln!("Eye tracking stopped ({reason})");
        if vrchat_stream(&self.settings).is_some() {
            send_inactive(&mut self.output, &self.settings)?;
        }
        if self.squint_out.contains(&true) {
            self.release_squint()?;
        }
        if self.cheek_out.contains(&true) {
            self.release_cheek()?;
        }
        if self.brow_out {
            self.release_brows()?;
        }
        if steamlink_stream(&self.settings).is_some() {
            send_steamlink_neutral(&mut self.output)?;
        }
        if native_stream(&self.settings).is_some() {
            send_native_neutral(&mut self.output, &self.settings)?;
        }
        if face_stream(&self.settings).is_some() {
            send_face_neutral(&mut self.output);
        }
        if livelink_stream(&self.settings).is_some() {
            self.send_livelink_neutral();
        }
        // One packet without TRACKING for the main output and the feo1 extras; the other extras' final messages
        let main_feo = feo_stream(&self.settings).is_some();
        let idle = (main_feo || self.extras.wants_feo()).then(|| self.next_feo_idle());
        if let Some(packet) = idle.as_ref().filter(|_| main_feo) {
            self.output.send_datagram(packet);
        }
        self.extras.send_lost(idle.as_ref().map(|packet| &packet[..]));
        self.smoother.reset();
        self.compare = None;
        // The gaze guard's offset is Valve's self-calibration of this wear: the next one starts from zero
        self.smoother.guard.wear_ended();
        // The next wear may read differently; reset keeps what this one reads only over short gaps
        self.smoother.cross_eye.level = CrossEyeLevel::default();
        self.active_since = None;
        self.latest = None;
        Ok(())
    }

    /// Set the squint that went out back to 0 (see squint_release), where it went with the current settings.
    fn release_squint(&mut self) -> Result<(), Box<dyn Error>> {
        for (addr, arg) in squint_release(&self.settings, self.squint_out, [None; 2]) {
            self.output.send(&addr, &[arg])?;
        }
        self.squint_out = [false; 2];
        Ok(())
    }

    /// Set the cheek squint that went out back to 0 (see cheek_release), where it went with the current settings.
    fn release_cheek(&mut self) -> Result<(), Box<dyn Error>> {
        for (addr, arg) in cheek_release(&self.settings, self.cheek_out, [None; 2]) {
            self.output.send(&addr, &[arg])?;
        }
        self.cheek_out = [false; 2];
        Ok(())
    }

    /// Set the brows that went out back to 0 (see brow_release), where they went with the current settings.
    fn release_brows(&mut self) -> Result<(), Box<dyn Error>> {
        for (addr, arg) in brow_release(&self.settings, self.brow_out, None) {
            self.output.send(&addr, &[arg])?;
        }
        self.brow_out = false;
        Ok(())
    }

    /// With the status file's pace, also while no eye samples come (the headset taken off): a re-center's set left with
    /// no counted sample for glint_pair::SET_IDLE_S ends by the clock, and eyecam-rec is asked for the glints only as
    /// glints_wanted says then.
    fn check_glints(&mut self, now: Instant) {
        if let Some(line) = self.eyeball.end_idle_set_by_clock(now) {
            eprintln!("{line}");
        }
        let camera = self.smoother.eyeball.has_calibration();
        let wanted = self.eyeball.glints_wanted(&self.settings, self.capture.is_some(), camera);
        self.eyeball.glints.store(wanted, Ordering::Relaxed);
    }

    /// Check on eyecam-rec's live file when due (logging what changed), and read its newest values.
    fn read_camera(&mut self) {
        if let Some(line) = self.camera.check(Instant::now()) {
            eprintln!("{line}");
        }
        self.camera_live = self.camera.read(eyecam_live::monotonic_ns());
    }

    /// Samples from the eye tracker in the last second; None until tracking has run for a second.
    fn tracker_rate(&self) -> Option<f32> {
        self.active_since
            .is_some_and(|since| since.elapsed() >= RATE_WINDOW)
            .then(|| per_second(&self.received))
    }

    /// Returns the line to log once the eye data rate has stayed below LOW_TRACKER_RATE for LOW_RATE_LOG_AFTER (once
    /// each time it goes low), with the numbers that tell who was slow.
    fn check_low_rate(&mut self, now: Instant) -> Option<String> {
        let Some(rate) = self.tracker_rate().filter(|rate| *rate < LOW_TRACKER_RATE) else {
            self.pace.low_since = None;
            self.pace.low_logged = false;
            return None;
        };
        let since = *self.pace.low_since.get_or_insert(now);
        if self.pace.low_logged || now.duration_since(since) < LOW_RATE_LOG_AFTER {
            return None;
        }
        self.pace.low_logged = true;
        Some(format!(
            "Eye data has been low for {} s: {rate:.0} samples/s; in the last second {:.0} published samples were \
             missed, the slowest sample took {:.1} ms, and {:.0} datagrams were dropped",
            LOW_RATE_LOG_AFTER.as_secs(),
            self.pace.missed_rate(now),
            self.pace.max_busy_ms(now),
            self.output.drops.per_second(now),
        ))
    }

    /// Relaxed open eyes looking straight ahead, to VRCFT's LiveLink module.
    fn send_livelink_neutral(&mut self) {
        self.output.send_datagram(&livelink::packet(livelink::time_of_day(SystemTime::now()), &livelink::neutral()));
        self.livelink_neutral = Some(Instant::now());
    }

    /// While sending to VRCFT's LiveLink module without eye data (the headset off, the eye server stopped), keep
    /// sending it the neutral packet, so the module can start and does not log "connection lost" over and over.
    /// Paused, nothing goes out.
    fn keep_livelink_alive(&mut self) {
        let due = self.livelink_neutral.is_none_or(|sent| sent.elapsed() >= LIVELINK_IDLE_INTERVAL);
        if self.active_since.is_none() && livelink_stream(&self.settings).is_some() && due {
            self.send_livelink_neutral();
        }
    }

    /// The sequence number for the next FrameEyeOSC packet (the main output's and the feo1 extras' alike).
    fn next_feo_sequence(&mut self) -> u32 {
        next_sequence(&mut self.feo_sequence)
    }

    /// The next FrameEyeOSC packet without TRACKING, with this as the last one sent (see keep_feo_alive).
    fn next_feo_idle(&mut self) -> [u8; feo::PACKET_LEN] {
        let packet = feo_idle_packet(self.feo_session, self.next_feo_sequence());
        self.feo_idle = Some(Instant::now());
        packet
    }

    /// While sending to VRCFT's FrameEyeOSC module, or to a feo1 extra, without eye data, keep telling it so (see
    /// FEO_IDLE_INTERVAL): one packet for all of them. Paused, nothing goes out.
    fn keep_feo_alive(&mut self) {
        let due = self.feo_idle.is_none_or(|sent| sent.elapsed() >= FEO_IDLE_INTERVAL);
        let main = feo_stream(&self.settings).is_some();
        if self.active_since.is_none() && (main || self.extras.wants_feo()) && due {
            let packet = self.next_feo_idle();
            if main {
                self.output.send_datagram(&packet);
            }
            self.extras.send_feo_idle(&packet);
        }
    }

    /// Look the extra outputs up again when due, refusing one whose address and port are the main output's or the
    /// pupils' ("same as main", "same as the pupils") or an earlier extra's ("duplicate").
    fn refresh_extras(&mut self) {
        let main = self.output.addr().filter(|_| self.settings.sending);
        let pupils = self.pupil_output.addr().filter(|_| pupil_stream(&self.settings).is_some());
        let taken: Vec<(SocketAddr, &'static str)> = main
            .map(|addr| (addr, "same as main"))
            .into_iter()
            .chain(pupils.map(|addr| (addr, "same as the pupils")))
            .collect();
        self.extras.refresh(&taken);
    }

    /// `source_error`: why the eye tracker's shared memory can't be read, if it can't; `dominant_eye`: the eye the
    /// Frame tracks alone, if "Track Dominant Eye Only" is on.
    fn status<'a>(&'a self, source_error: Option<&'a str>, dominant_eye: Option<DominantEye>) -> Status<'a> {
        let now = Instant::now();
        let tracker_rate = self.tracker_rate();
        let missed_rate = tracker_rate.map(|_| self.pace.missed_rate(now));
        let max_processing_ms = tracker_rate.map(|_| self.pace.max_busy_ms(now));
        let dropped_rate = self.output.drops.per_second(now);
        let settings = &self.settings;
        let pair = |values: [f32; 6], first: usize| status::round([values[first], values[first + 1]]);
        let vrchat = settings.output == OutputKind::Vrchat;
        // The FrameEyeOSC module gets the squint and pupils like VRChat directly
        let camera_out = vrchat || settings.output == OutputKind::FrameEyeOsc;
        let pupils = pupil_stream(settings).is_some();
        let camera = self.latest.as_ref().map(|sample| sample.camera).unwrap_or_default();
        let live = self.camera_live.as_ref();
        Status {
            version: 1,
            pid: std::process::id(),
            time: status::unix_time(SystemTime::now()),
            started: status::unix_time(self.started),
            sending: settings.sending,
            output: settings.output,
            target_mode: if settings.host == "auto" { "auto" } else { "fixed" },
            target: self.output.addr().map(|addr| addr.to_string()),
            pupil_target: self.pupil_output.addr().filter(|_| pupils).map(|addr| addr.to_string()),
            lan_only: settings.lan_only,
            net: self.output.net(),
            refused: self.output.refused,
            pupil_net: self.pupil_output.net().filter(|_| pupils),
            pupil_refused: self.pupil_output.refused.filter(|_| pupils),
            extras: self.extras.status(now),
            rate: per_second(&self.sent),
            tracker_rate,
            missed_rate,
            max_processing_ms,
            dropped_rate,
            tracking: self.active_since.is_some(),
            raw: self.latest.as_ref().map(|sample| RawValues {
                openness: status::round(sample.openness),
                openness_scaled: status::round(sample.openness_scaled),
                gaze: pair(sample.raw_gaze, 4),
                gaze_left: pair(sample.raw_gaze, 0),
                gaze_right: pair(sample.raw_gaze, 2),
            }),
            source_raw: self.latest.as_ref().map(|sample| SourceRawValues {
                source: source_name(settings, sample.gaze_in_use.is_some()),
                gaze: pair(sample.source_gaze, 4),
                gaze_left: pair(sample.source_gaze, 0),
                gaze_right: pair(sample.source_gaze, 2),
            }),
            sent: self.latest.as_ref().map(|sample| SentValues {
                lids: status::round(sample.lids),
                lids_vrcft: status::round(sample.lids),
                gaze: pair(sample.gaze, 4),
                gaze_left: pair(sample.gaze, 0),
                gaze_right: pair(sample.gaze, 2),
                squint: (camera_out && camera.squint != [None; 2])
                    .then(|| status::round(camera.squint.map(|squint| squint.unwrap_or(0.0)))),
                pupil_dilation: mean(camera.pupil_dilation).filter(|_| camera_out || pupils).map(status::round_one),
            }),
            calibration: CalibrationStatus {
                enabled: settings.lid_calibration,
                relaxed: status::round(self.calibration.relaxed),
                scales: status::round(lid_scales(settings, &self.calibration)),
                fitted: settings.lid_fit().map(|fit| fit.is_some()),
                learning: settings.lid_calibration
                    && settings.lid_fit().iter().any(Option::is_none)
                    && !self.guest.held()
                    && self
                        .active_since
                        .is_some_and(|since| since.elapsed() >= CAL_SETTLE),
            },
            config_path: self.config.path.as_deref(),
            calibration_path: self.calibration.path.as_deref(),
            config_error: self.config.error.as_deref(),
            source_error,
            dominant_eye: dominant_eye.map(DominantEye::name),
            openness_saturated: self.smoother.saturation.on,
            camera: self.camera.opened().then(|| CameraStatus {
                present: live.is_some_and(Live::present),
                calib_state: live.map_or(0, |live| live.calib_state),
                recalib_suggested: live.is_some_and(|live| live.recalib_suggested),
                used: camera.squint.map(|squint| squint.is_some()),
                pupil_used: camera.pupil_dilation.map(|dilation| dilation.is_some()),
                error: self.camera.error(),
            }),
            locked: &self.config.locked,
            effective: settings,
            gaze_capture: self.capture_result.as_ref(),
            gaze_in_use: self.latest.as_ref().and_then(|sample| sample.gaze_in_use).map(pupil::InUse::name),
            eyeball: (settings.gaze_source == config::GazeSource::Eyeball).then(|| self.smoother.eyeball.state()),
            eyeball_map: (self.eyeball.outcome_for(settings.eyeball_input))
                .map(|(at, outcome)| status::EyeballMapStatus::of(at, &outcome)),
            pupil_slip: settings.pupil_source.then(|| status::PupilSlipStatus::of(&self.eyeball.glint)),
            last_error: status::ERRORS.last(),
            guest_hold: self.guest.held(),
            guest_hold_until_off: self.guest.until_off(),
        }
    }
}

/// Set by SIGINT / SIGTERM while recording, so the recording ends with every sample so far written out.
static STOP_RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn stop_recording(_: libc::c_int) {
    STOP_RECORDING.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Write every sample the eye server produces to `path` until stopped (Ctrl+C, SIGINT or SIGTERM: the file is then
/// complete up to the stop), with eyecam-rec's eye-camera values from `camera_path` as read with each sample (only
/// read, like the live loop does). Nothing is sent, and the status and calibration files are left alone, so this can
/// run next to the installed service (the panel's "Eye log" runs it).
fn record(path: &Path, camera_path: &Path) -> Result<(), Box<dyn Error>> {
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = stop_recording as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
    let mut recorder = replay::Recorder::create(path)?;
    let mut source = EyeSource::open()?;
    eprintln!(
        "Recording {SOURCE} (version {}) to {}; stop with Ctrl+C",
        source.layout.version,
        path.display()
    );
    // Says in the log whether there are eye-camera values, from which eyecam-rec, and when that changes
    let mut camera = LiveReader::new(camera_path.to_owned(), Instant::now());
    let mut last_flush = Instant::now();
    let mut reported = 0;
    loop {
        if STOP_RECORDING.load(std::sync::atomic::Ordering::Relaxed) {
            recorder.flush()?;
            eprintln!(
                "Stopped: {} samples in {} ({} with eye-camera values)",
                recorder.count,
                path.display(),
                recorder.camera_count
            );
            return Ok(());
        }
        if let Some(line) = camera.check(Instant::now()) {
            eprintln!("{line}");
        }
        match source.next(POLL)? {
            Next::Sample(data) => {
                let now_ns = eyecam_live::monotonic_ns();
                let live = camera.read(now_ns);
                recorder.write(&data, live.as_ref().map(|live| (live, now_ns)))?;
            }
            Next::Waiting | Next::Stopped if source.is_stale() => {
                eprintln!("{SOURCE} was replaced; reopening");
                source = EyeSource::open()?;
            }
            _ => {}
        }
        // Flushed every second, so being killed loses at most that much (a stop signal loses nothing).
        if last_flush.elapsed() >= Duration::from_secs(1) {
            recorder.flush()?;
            last_flush = Instant::now();
            if recorder.count / 900 != reported {
                reported = recorder.count / 900;
                eprintln!("{} samples", recorder.count);
            }
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let matches = Args::command().get_matches();
    let args = Args::from_arg_matches(&matches)?;
    if let Some(path) = &args.record {
        return record(path, &args.eyecam_live.clone().unwrap_or_else(eyecam_live::live_path));
    }
    if args.target != "auto" && config::split_target(&args.target).is_none() {
        return Err("--target must be HOST:PORT or auto".into());
    }
    config::check_extra_args(&args.extra)?;
    let in_config_dir = |name: &str| Some(config::config_dir()?.join(name));
    let calibration_path = args.calibration_file.clone().or_else(|| in_config_dir("calibration"));
    let config_path = args.config.clone().or_else(|| in_config_dir("config.json"));
    let replay = args.replay.clone().map(|input| (input, args.replay_out.clone(), args.replay_slip_from.clone()));
    let camera_path = args.eyecam_live.clone().unwrap_or_else(eyecam_live::live_path);
    let eyeball = EyeballSetup::new(
        args.eye_camera_calibration.clone().unwrap_or_else(|| PathBuf::from(eyeball::CALIBRATION_PATH)),
        args.eyeball_map.clone().or_else(|| in_config_dir(eyeball_map::FILE_NAME)),
    );
    let removed = config::removed_options(&args, &matches);
    let mut config = Config::new(config_path, args, config::given_options(&matches));
    // What the command line still asks for that was removed, before the file's, each line once
    config.log_removed(&removed);
    let settings = config.load()?;
    if let Some((input, output, slip_from)) = replay {
        // Starts from the saved calibration like a real run, but never writes it back (nor the eyeball maps).
        let mut calibration = LidCalibration::load(calibration_path, settings.lid_open);
        calibration.path = None;
        let (output, slip_from) = (output.as_deref(), slip_from.as_deref());
        return replay::run(&input, output, slip_from, &settings, &calibration, eyeball.read_only());
    }
    // camera_lids for eyecam-rec too ("live off" / "live on" on its control socket, next to its live file), and the
    // glints near each pupil while gaze_source "pupil" wants them ("glints on"), on a thread of its own
    let live_wanted = Arc::new(AtomicBool::new(settings.camera_lids));
    if let Some(dir) = camera_path.parent() {
        eyecam_ctl::LiveControl::new(dir.to_owned()).spawn(live_wanted.clone(), eyeball.glints.clone())?;
    }
    let mut pupil_output = Output::new(pupil_target(&settings));
    pupil_output.set_lan_only(settings.lan_only);
    let mut output = Output::new(Target::of(&settings));
    output.set_lan_only(settings.lan_only);
    let mut bridge = Bridge {
        output,
        extras: extras::Extras::new(&settings),
        smoother: Smoother::new(&settings),
        calibration: LidCalibration::load(calibration_path, settings.lid_open),
        config,
        settings,
        started: SystemTime::now(),
        active_since: None,
        last_data: None,
        latest: None,
        sent: VecDeque::new(),
        received: VecDeque::new(),
        capture: None,
        capture_result: None,
        capture_pupils: pupil::Fresh::default(),
        source_log: pupil::SourceLog::default(),
        eyeball,
        dots: dots::DotStream::new(status::status_path().parent().unwrap_or(Path::new("/tmp"))),
        compare: None,
        measure: dots::DotStream::named(
            status::status_path().parent().unwrap_or(Path::new("/tmp")),
            dots::MEASURE_SOCKET_NAME,
        ),
        measure_runs: Vec::new(),
        guest: guest::GuestHold::new(status::status_path().parent().unwrap_or(Path::new("/tmp"))),
        livelink_neutral: None,
        livelink_throttle: Throttle::default(),
        feo_session: feo::new_session(),
        feo_sequence: 0,
        feo_idle: None,
        pace: Pace::default(),
        camera: LiveReader::new(camera_path, Instant::now()),
        camera_live: None,
        squint_out: [false; 2],
        cheek_out: [false; 2],
        brow_out: false,
        pupil_output,
        pupil_bits: PupilBits::default(),
    };
    let mut status_file = StatusFile::new(status::status_path());
    // Until the shared memory can be read, frameeyeosc keeps running and trying again, and the status file says why,
    // so the panel shows the reason instead of "not running". Config reloads, the status file and the LiveLink
    // keepalive go on meanwhile.
    let mut eye = EyeReader::new(Path::new(SOURCE), Instant::now());
    // When the last sample was read, until ready to read the next one.
    let mut busy_since: Option<Instant> = None;
    loop {
        if let Some(reload) = bridge.config.poll() {
            bridge.apply(reload)?;
            live_wanted.store(bridge.settings.camera_lids, Ordering::Relaxed);
        }
        bridge.output.refresh();
        if pupil_stream(&bridge.settings).is_some() {
            bridge.pupil_output.refresh();
        }
        bridge.refresh_extras();
        if let Some(line) = eye.open_if_due(Instant::now()) {
            // ("Can't read eye data" is kept for the panel)
            if eye.error.is_some() {
                status::log_error(&line);
            } else {
                eprintln!("{line}");
            }
        }
        if let Some(since) = busy_since.take() {
            bridge.pace.add_busy(Instant::now(), since.elapsed());
        }
        match eye.source.as_mut() {
            Some(source) => match source.next(POLL)? {
                Next::Sample(data) if data.is_finite() => {
                    let now = Instant::now();
                    busy_since = Some(now);
                    bridge.pace.add_missed(now, source.take_missed());
                    bridge.on_sample(data)?;
                }
                // Short waits are normal; only a whole second without data means tracking stopped.
                Next::Waiting if bridge.last_data.is_some_and(|last| last.elapsed() < TIMEOUT) => {}
                next if bridge.active_since.is_some() => bridge.on_lost(&lost_reason(&next))?,
                // Idle: if the eye server recreated its shared memory (or rewrote it as another version), our mapping
                // would go silent forever. It is opened again above, retrying while the new one can't be read.
                _ if source.is_stale() => {
                    eprintln!("{SOURCE} was replaced; reopening");
                    eye.close(Instant::now());
                }
                _ => {}
            },
            // Nothing to wait on; the status file and the LiveLink keepalive keep their pace.
            None => std::thread::sleep(POLL),
        }
        bridge.check_guest(Instant::now());
        bridge.check_capture();
        bridge.keep_livelink_alive();
        bridge.keep_feo_alive();
        if status_file.due() {
            if let Some(line) = eye.refresh_dominant_eye() {
                eprintln!("{line}");
            }
            if let Some(line) = bridge.check_low_rate(Instant::now()) {
                eprintln!("{line}");
            }
            // Also while there are no eye samples to read it with
            bridge.read_camera();
            bridge.check_glints(Instant::now());
            status_file.write(&bridge.status(eye.error.as_deref(), eye.dominant_eye));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osc::tests::{from_rosc, rosc_encode};
    use rosc::OscPacket;

    /// A received datagram as rosc reads it: the address and the arguments (as ours).
    fn decode_osc(datagram: &[u8]) -> (String, Vec<OscType>) {
        let (_, packet) = rosc::decoder::decode_udp(datagram).unwrap();
        let OscPacket::Message(message) = packet else { panic!("not a message") };
        (message.addr, message.args.into_iter().map(from_rosc).collect())
    }

    fn settings() -> Settings {
        Settings::default()
    }

    fn apply(smoother: &mut Smoother, time: f64, gaze: &mut [f32; 6], lids: &mut [f32; 2], hold: bool) {
        let dt = smoother.advance(time);
        smoother.filter(dt, gaze, lids, [hold; 3]);
    }

    /// Both eyes looking along (x, y) at sample `index`, with the given Frame openness.
    fn reading(index: usize, [x, y]: [f32; 2], openness: [f32; 2]) -> EyeData {
        let direction = [x, y, -1.0];
        EyeData {
            sample_time: index as f64 * f64::from(NOMINAL_DT),
            gaze: [direction; 2],
            fixation_point: direction,
            pre_fusion_gaze: [direction; 2],
            openness,
            ..EyeData::default()
        }
    }

    fn run(settings: &Settings, readings: &[EyeData]) -> Vec<Sample> {
        let mut smoother = Smoother::new(settings);
        readings
            .iter()
            .map(|data| process(settings, &mut smoother, [1.0; 2], data, None))
            .collect()
    }

    /// Open eyes, except for the samples listed with their openness.
    fn openness_track(length: usize, changes: &[(usize, [f32; 2])]) -> Vec<EyeData> {
        (0..length)
            .map(|i| {
                let openness = changes.iter().find(|(at, _)| *at == i).map_or([0.8; 2], |(_, open)| *open);
                reading(i, [0.0, 0.0], openness)
            })
            .collect()
    }

    fn without_new_stages() -> Settings {
        Settings {
            gaze_quality_limit: 0.0,
            blink_hold_ms: 0.0,
            despike: false,
            blink_sync_below: 0.0,
            ..settings()
        }
    }

    #[test]
    fn gaze_quality_reads_each_eyes_own_covariance() {
        let mut data = reading(0, [0.0, 0.0], [0.8; 2]);
        data.pre_fusion_covariance = [[0.01, 0.02, 0.5], [0.01, 0.05, 0.0]];
        // The z variance does not count.
        assert_eq!(gaze_quality(&data, 0.03), [true, false]);
        assert_eq!(gaze_quality(&data, 0.0), [true, true]);
        data.pre_fusion_covariance[0][0] = f32::NAN;
        assert_eq!(gaze_quality(&data, 0.03), [false, false]);
    }

    #[test]
    fn unreliable_eye_gives_way_to_the_other() {
        let angles = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(choose_gaze(angles, [true; 2], false), [5.0, 6.0, 5.0, 6.0, 5.0, 6.0]);
        assert_eq!(choose_gaze(angles, [true, false], false), [1.0, 2.0, 1.0, 2.0, 1.0, 2.0]);
        assert_eq!(choose_gaze(angles, [false; 2], false), [5.0, 6.0, 5.0, 6.0, 5.0, 6.0]);
        // Each eye on its own: the unreliable left eye takes the right eye's up / down, and both turn in from the
        // right eye's sideways gaze
        let half = VERGENCE_DEG / 2.0 / 45.0;
        let angles = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        assert_eq!(choose_gaze(angles, [false, true], true), [0.3 + half, 0.4, 0.3 - half, 0.4, 0.3, 0.4]);
    }

    /// Both eyes open, the combined gaze straight ahead, and Valve's per-eye x `vergence` degrees apart at sample `index`.
    fn crossed(index: usize, vergence: f32, openness: [f32; 2]) -> EyeData {
        crossed_down(index, vergence, 0.0, openness)
    }

    /// The same, with the eyes `down` degrees down.
    fn crossed_down(index: usize, vergence: f32, down: f32, openness: [f32; 2]) -> EyeData {
        let half = (vergence / 2.0).to_radians().tan();
        let y = -down.to_radians().tan();
        let mut data = reading(index, [0.0, y], openness);
        data.gaze = [[half, y, -1.0], [-half, y, -1.0]];
        data
    }

    /// Whether any sample let cross-eye through.
    fn any_cross_eye(sent: &[Sample]) -> bool {
        sent.iter().any(|sample| sample.cross_eye)
    }

    /// The left - right sent, in degrees.
    fn sent_vergence(sample: &Sample) -> f32 {
        (sample.gaze[0] - sample.gaze[2]) * 45.0
    }

    fn independent() -> Settings {
        Settings {
            independent_eyes: true,
            gaze_deadzone: 0.0,
            ..settings()
        }
    }

    #[test]
    fn intentional_cross_eye_shows_once_it_lasts() {
        // 1 s straight ahead, 1 s turning in to 30°, 3 s held there, then straight ahead again (90 samples a second)
        let vergence = |i: usize| match i {
            0..90 => 0.0,
            90..180 => (i - 90) as f32 / 90.0 * 30.0,
            180..450 => 30.0,
            _ => 0.0,
        };
        let readings: Vec<EyeData> = (0..600).map(|i| crossed(i, vergence(i), [0.9; 2])).collect();
        let sent = run(&independent(), &readings);
        // 20° is reached at sample 150 and 25° at 165: it shows 0.25 s (23 samples) after 25°, before 0.5 s at 20°
        assert!(sent[..187].iter().all(|sample| !sample.cross_eye && (sent_vergence(sample) - VERGENCE_DEG).abs() < 1e-3));
        assert!(sent[189].cross_eye);
        // Blended in over 0.2 s, then Valve's 30°, split evenly around the combined gaze
        assert!((sent_vergence(&sent[240]) - 30.0).abs() < 0.2, "{}", sent_vergence(&sent[240]));
        assert!((sent[300].gaze[0] + sent[300].gaze[2]).abs() < 1e-4);
        // Back below 15° at sample 450: gone 0.15 s later, and back to the fixed vergence 0.2 s after that
        assert!(sent[455].cross_eye && !sent[466].cross_eye);
        assert!((sent_vergence(&sent[500]) - VERGENCE_DEG).abs() < 1e-3);
        // Without --independent-eyes nothing of it shows
        assert!(run(&settings(), &readings).iter().all(|sample| !sample.cross_eye && sample.gaze[0] == sample.gaze[2]));
    }

    #[test]
    fn a_shallow_cross_eye_shows_after_half_a_second() {
        // 0.5 s straight ahead, then 22° (the shallowest tries): 0.5 s (45 samples) at or above 20°
        let readings: Vec<EyeData> =
            (0..165).map(|i| crossed(i, if i < 45 { 0.0 } else { 22.0 }, [1.0; 2])).collect();
        let sent = run(&independent(), &readings);
        assert!(!sent[45 + 43].cross_eye && sent[45 + 46].cross_eye);
        assert!((sent_vergence(&sent[145]) - 22.0).abs() < 0.2);
    }

    #[test]
    fn noise_does_not_look_like_cross_eye() {
        // A 0.2 s spike to 30° (everyday stretches at or above 25° lasted up to 0.16 s), 19° held for 3 s, and 22° held
        // for 3 s with the eyes only 0.6 open (as at the end of one everyday recording)
        let spike: Vec<EyeData> = (0..180).map(|i| crossed(i, if (60..78).contains(&i) { 30.0 } else { 0.0 }, [0.9; 2])).collect();
        let steady: Vec<EyeData> = (0..360).map(|i| crossed(i, 19.0, [0.9; 2])).collect();
        let narrowed: Vec<EyeData> = (0..360).map(|i| crossed(i, 22.0, [0.6; 2])).collect();
        // 0.6 s at 22° (after 0.5 s straight ahead) with a blink in the middle starts over after it
        let broken: Vec<EyeData> = (0..105)
            .map(|i| {
                let vergence = if i < 45 { 0.0 } else { 22.0 };
                crossed(i, vergence, if (65..69).contains(&i) { [0.2; 2] } else { [0.9; 2] })
            })
            .collect();
        for readings in [spike, steady, narrowed, broken] {
            for sample in run(&independent(), &readings) {
                assert!(!sample.cross_eye && (sent_vergence(&sample) - VERGENCE_DEG).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn a_blink_while_cross_eyed_holds_it_and_a_long_one_ends_it() {
        // 0.5 s straight ahead, cross-eyed (it shows from sample 68), a 0.2 s blink (Valve's per-eye x wild
        // meanwhile), 1 s cross-eyed, then a 0.6 s blink and cross-eyed again
        let blinking = |i: usize| (150..168).contains(&i) || (258..312).contains(&i);
        let readings: Vec<EyeData> = (0..400)
            .map(|i| match i {
                _ if blinking(i) => crossed(i, 0.0, [0.1; 2]),
                0..45 => crossed(i, 0.0, [0.9; 2]),
                _ => crossed(i, 30.0, [0.9; 2]),
            })
            .collect();
        let sent = run(&independent(), &readings);
        assert!(sent[100].cross_eye && (sent_vergence(&sent[100]) - 30.0).abs() < 0.2);
        // The short blink holds it
        assert!(sent[150..200].iter().all(|sample| sample.cross_eye && (sent_vergence(sample) - 30.0).abs() < 0.2));
        // The long one ends it after 0.3 s and the vergence goes back to the fixed one; it shows again 0.25 s after
        // the eyes have been open for 0.3 s
        assert!(sent[280].cross_eye && !sent[290].cross_eye);
        assert!((sent_vergence(&sent[310]) - VERGENCE_DEG).abs() < 1e-3);
        assert!(!sent[360].cross_eye && sent[363].cross_eye);
    }

    #[test]
    fn a_wear_that_reads_turned_in_raises_the_lines() {
        // 15 s of Valve reading 8°, 17° and 19° in turn (0.5 s each, a median of 17°), so the lines are 7° higher;
        // then 26° for 2 s after an ordinary reading (shown with the lines as they were), 1 s more of the same, and 40°
        let wear = |i: usize| [8.0, 17.0, 19.0][i / 45 % 3];
        let vergence = |i: usize| match i {
            0..1350 => wear(i),
            1350..1395 => 8.0,
            1395..1575 => 26.0,
            1575..1665 => wear(i),
            1665..1710 => 8.0,
            1710..1800 => 40.0,
            _ => 8.0,
        };
        let readings: Vec<EyeData> = (0..1890).map(|i| crossed(i, vergence(i), [0.9; 2])).collect();
        let sent = run(&independent(), &readings);
        assert!(!any_cross_eye(&sent[..1710]));
        assert!(sent[1760].cross_eye && (sent_vergence(&sent[1790]) - 40.0).abs() < 0.2);
        // Below the raised exit line (22°) for 0.15 s, it is gone again
        assert!(!sent[1880].cross_eye);
        // The same 26° at the start of a wear (no level yet) shows
        let fresh: Vec<EyeData> = (1350..1575).map(|i| crossed(i - 1350, vergence(i), [0.9; 2])).collect();
        assert!(any_cross_eye(&run(&independent(), &fresh)));
        // What the wear reads is kept over a gap in the samples, which starts the rest over
        let gapped: Vec<EyeData> = readings
            .iter()
            .enumerate()
            .map(|(i, data)| {
                let mut data = *data;
                if i >= 1340 {
                    data.sample_time += 2.0;
                }
                data
            })
            .collect();
        assert!(!any_cross_eye(&run(&independent(), &gapped)[..1710]));
    }

    #[test]
    fn the_wear_level_goes_on_after_the_sample_clock_goes_back() {
        let mut level = CrossEyeLevel::default();
        let feed = |level: &mut CrossEyeLevel, start: f64, value: f32| {
            (0..CROSS_EYE_LEVEL_MIN + 90).map(|i| level.add(start + i as f64 / 90.0, value, true)).last().unwrap()
        };
        assert_eq!(feed(&mut level, 1000.0, 17.0), Some(17.0));
        // The eye server restarted and its clock with it: the samples from "after" it go, the last level holds until
        // there are enough new ones, and then it follows them (instead of waiting until the clock is past 1011 s)
        assert_eq!(level.add(5.0, 3.0, true), Some(17.0));
        assert!(level.recent.len() == 1 && level.next == Some(5.0 + CROSS_EYE_LEVEL_EVERY_S));
        assert_eq!(feed(&mut level, 5.0 + 1.0 / 90.0, 3.0), Some(3.0));
    }

    #[test]
    fn the_wear_level_is_kept_over_a_gap_but_not_after_tracking_stops() {
        let mut bridge = test_bridge(independent());
        let mark = |bridge: &mut Bridge| {
            bridge.smoother.cross_eye.level.recent.push_back((5.0, 17.0));
            bridge.smoother.cross_eye.level.level = Some(17.0);
        };
        mark(&mut bridge);
        bridge.smoother.reset();
        assert_eq!(bridge.smoother.cross_eye.level.level, Some(17.0));
        bridge.on_lost("test").unwrap();
        let level = &bridge.smoother.cross_eye.level;
        assert!(level.level.is_none() && level.recent.is_empty() && level.next.is_none());
    }

    #[test]
    fn far_down_or_slowly_crept_up_is_not_cross_eye() {
        // 0.5 s straight ahead, then 30° for 2 s: 20° down it does not show, 10° down it does
        let looking = |down: f32| -> Vec<EyeData> {
            (0..225).map(|i| crossed_down(i, if i < 45 { 0.0 } else { 30.0 }, down, [0.9; 2])).collect()
        };
        assert!(!any_cross_eye(&run(&independent(), &looking(20.0))));
        assert!(any_cross_eye(&run(&independent(), &looking(10.0))));
        // From 10° up to 26° over 10 s (20° 3.1 s after it was last below 15°), then 26° for 2 s
        let creeping: Vec<EyeData> =
            (0..1080).map(|i| crossed(i, 10.0 + (i.min(900) as f32 / 900.0) * 16.0, [0.9; 2])).collect();
        assert!(!any_cross_eye(&run(&independent(), &creeping)));
    }

    #[test]
    fn right_after_a_blink_is_not_cross_eye() {
        // Straight ahead, 0.3 s shut, then 34° for 0.3 s from the moment the eyes open (Valve still reading the shut
        // eyes' turn-in) and straight ahead again
        let readings: Vec<EyeData> = (0..180)
            .map(|i| match i {
                45..72 => crossed(i, 25.0, [0.1; 2]),
                72..99 => crossed(i, 34.0, [0.9; 2]),
                _ => crossed(i, 0.0, [0.9; 2]),
            })
            .collect();
        assert!(!any_cross_eye(&run(&independent(), &readings)));
    }

    #[test]
    fn far_down_slope_leaves_an_eye_that_can_widen_alone() {
        // Room to widen (0.85 + 0.07 <= 0.97): looking 24° down at a reading of 0.80, the eye is normally open, not
        // widened (the slope would have moved where widening starts down to 0.66)
        let room = Settings {
            lid_fit_closed_left: Some(0.2),
            lid_fit_up_left: Some(0.85),
            lid_fit_open_left: Some(0.85),
            lid_fit_down_left: Some(0.8),
            ..settings()
        };
        let down = -24.0 / 45.0;
        let lid = |settings: &Settings| {
            let fits = fits_at(settings, down, [true; 2]);
            lid_to_vrcft(lid_inputs_with([0.8; 2], down, [1.0; 2], settings, fits)[0], settings)
        };
        assert!(widen_room(&room.lid_fit()[0].unwrap(), room.lid_widen));
        assert!((lid(&room) - LID_RELAXED).abs() < 1e-3, "{}", lid(&room));
        assert_eq!(fits_at(&room, down, [true; 2])[0], room.lid_fit()[0]);
        // No room (--lid-widen off, or an open reading at the ceiling): the slope applies as before
        let off = Settings {
            lid_widen: Widen::Off,
            ..room.clone()
        };
        assert!(fits_at(&off, down, [true; 2])[0].unwrap().down < 0.8 - 0.1);
        let saturated = Settings {
            lid_fit_open_left: Some(1.0),
            lid_fit_up_left: Some(1.0),
            ..room
        };
        assert!(fits_at(&saturated, down, [true; 2])[0].unwrap().down < 0.8 - 0.1);
    }

    #[test]
    fn the_ceiling_rule_is_for_eyes_whose_open_reading_is_at_the_ceiling() {
        let fitted_at = |open: f32| Settings {
            lid_fit_closed_left: Some(0.0),
            lid_fit_up_left: Some(open),
            lid_fit_open_left: Some(open),
            lid_fit_down_left: Some(open),
            ..settings()
        };
        // A fitted eye that reads 0.85 open: 0.90 and up is widening there, never a jump to the ceiling
        assert_eq!(ceiling_eyes(&fitted_at(0.85), true), [false, true]);
        assert_eq!(ceiling_eyes(&fitted_at(1.0), false), [true, false]);
        assert_eq!(ceiling_eyes(&fitted_at(0.9), false)[0], true);
        // Without a fit it goes by the saturation
        assert_eq!(ceiling_eyes(&settings(), false), [false; 2]);
        assert_eq!(ceiling_eyes(&settings(), true), [true; 2]);
    }

    #[test]
    fn a_camera_eyelid_is_held_through_short_gaps() {
        let lid = |lid: f32| Some(CameraLid { lid, closed: false, frame: 0.011, measured: true });
        let mut gap = CameraGap::default();
        // The first sample says which it is
        assert_eq!(gap.steady(0.0, lid(0.6)), (lid(0.6), None));
        // A gap of up to 0.2 s keeps the last eyelid to raise to; longer, and the eye is off the camera
        assert_eq!(gap.steady(0.1, None), (None, lid(0.6)));
        assert_eq!(gap.steady(0.2, None), (None, lid(0.6)));
        assert_eq!(gap.steady(0.21, None), (None, None));
        // Back: taken once it has kept coming for 0.2 s
        assert_eq!(gap.steady(0.3, lid(0.5)), (None, None));
        assert_eq!(gap.steady(0.45, lid(0.5)), (None, None));
        assert_eq!(gap.steady(0.51, lid(0.55)), (lid(0.55), None));
        // A blip back while off starts that over
        let mut off = CameraGap::default();
        assert_eq!(off.steady(0.0, None), (None, None));
        assert_eq!(off.steady(0.1, lid(0.5)), (None, None));
        assert_eq!(off.steady(0.15, None), (None, None));
        assert_eq!(off.steady(0.2, lid(0.5)), (None, None));
        assert_eq!(off.steady(0.35, lid(0.5)), (None, None));
        assert_eq!(off.steady(0.41, lid(0.5)), (lid(0.5), None));
        // Through the pipeline: an eye the eye server reads low (0.85 through a fit that reads 1.000 open) and the
        // camera sees open keeps the camera's raise through a 0.1 s gap, instead of stepping down to the eye server's
        let fitted = Settings {
            lid_fit_closed_left: Some(0.0),
            lid_fit_up_left: Some(1.0),
            lid_fit_open_left: Some(1.0),
            lid_fit_down_left: Some(1.0),
            lid_fit_closed_right: Some(0.0),
            lid_fit_up_right: Some(1.0),
            lid_fit_open_right: Some(1.0),
            lid_fit_down_right: Some(1.0),
            lid_open_snap: LID_RELAXED,
            lid_calibration: false,
            ..settings()
        };
        let mut smoother = Smoother::new(&fitted);
        let seen = camera_samples(&fitted, &mut smoother, 10.0, 1.0, |_| [0.85; 2], |_| Some(camera(0.75, 0.0)));
        assert!(seen.last().unwrap().lids.iter().all(|lid| (lid - LID_RELAXED).abs() < 0.01));
        let gap = camera_samples(&fitted, &mut smoother, 11.0, 0.1, |_| [0.85; 2], |_| None);
        assert!(gap.iter().all(|sample| sample.lids.iter().all(|lid| (lid - LID_RELAXED).abs() < 0.01)), "{:?}", gap[8].lids);
    }

    #[test]
    fn independent_eyes_turn_in_by_the_fixed_vergence_from_the_combined_gaze() {
        let half = VERGENCE_DEG / 2.0 / 45.0;
        // The Frame's own per-eye x 17° apart (as at 22:44 on 2026-10-08): only the combined x counts
        let angles = [0.11, -0.1, -0.276, -0.1, -0.083, -0.1];
        assert_eq!(choose_gaze(angles, [true; 2], true), [-0.083 + half, -0.1, -0.083 - half, -0.1, -0.083, -0.1]);
        // Each eye keeps its own up / down
        let angles = [0.0, 0.2, 0.0, 0.25, 0.0, 0.22];
        assert_eq!(choose_gaze(angles, [true; 2], true)[1..4], [0.2, -half, 0.25]);
        // Never past the end of the range
        assert_eq!(choose_gaze([1.0, 0.0, 1.0, 0.0, 1.0, 0.0], [true; 2], true)[0], 1.0);
        // Through the filters: the left - right sent stays the vergence whatever the per-eye readings do
        let settings = Settings {
            independent_eyes: true,
            gaze_deadzone: 0.0,
            ..settings()
        };
        let readings: Vec<EyeData> = (0..60)
            .map(|i| {
                let mut data = reading(i, [0.1, -0.05], [0.8; 2]);
                let wobble = if i % 20 < 10 { 0.3 } else { 0.0 };
                data.gaze = [[0.1 + wobble, -0.05, -1.0], [0.1 - wobble, -0.05, -1.0]];
                data
            })
            .collect();
        for sample in run(&settings, &readings) {
            let vergence = (sample.gaze[0] - sample.gaze[2]) * 45.0;
            assert!((vergence - VERGENCE_DEG).abs() < 1e-3, "{vergence}");
        }
    }

    /// Each eye's own sideways gaze `[left, right]` and up / down `[left, right]`, the combined gaze along `combined`,
    /// with both eyes open.
    fn own_eyes(index: usize, x: [f32; 2], y: [f32; 2], combined: [f32; 2]) -> EyeData {
        let mut data = reading(index, combined, [0.9; 2]);
        data.gaze = [[x[0], y[0], -1.0], [x[1], y[1], -1.0]];
        data
    }

    fn own_share(own_eye_gaze: f32) -> Settings {
        Settings { own_eye_gaze, ..independent() }
    }

    #[test]
    fn own_eye_gaze_0_sends_what_independent_eyes_did() {
        let bits = |sent: &[Sample]| -> Vec<([u32; 6], [u32; 2], bool, bool)> {
            sent.iter()
                .map(|sample| {
                    let Sample { gaze, lids, cross_eye, gaze_held, .. } = *sample;
                    (gaze.map(f32::to_bits), lids.map(f32::to_bits), cross_eye, gaze_held)
                })
                .collect()
        };
        // A wobble in each eye's own x, a blink, and a cross-eye let through: bit for bit the same as without it
        let mut readings: Vec<EyeData> = (0..200)
            .map(|i| {
                let wobble = if i % 20 < 10 { 0.2 } else { -0.1 };
                let openness = if (80..90).contains(&i) { [0.1; 2] } else { [0.9; 2] };
                let mut data = own_eyes(i, [0.1 + wobble, 0.1 - wobble], [-0.05, 0.02], [0.1, -0.02]);
                data.openness = openness;
                data
            })
            .collect();
        readings.extend((200..650).map(|i| crossed(i, if i < 300 { 0.0 } else { 30.0 }, [0.9; 2])));
        for base in [independent(), Settings { raw: true, ..independent() }] {
            let before = run(&base, &readings);
            assert!(base.raw || before.iter().any(|sample| sample.cross_eye));
            assert_eq!(bits(&run(&Settings { own_eye_gaze: 0.0, ..base.clone() }, &readings)), bits(&before));
        }
        // The function itself: untouched at 0
        let gaze = [0.1, -0.2, 0.3, -0.4, 0.2, -0.3];
        assert_eq!(own_eye_gaze(gaze, [0.9; 6], [true; 2], 0.0).map(f32::to_bits), gaze.map(f32::to_bits));
    }

    #[test]
    fn own_eye_gaze_1_sends_each_eyes_own_sideways_gaze() {
        // The eyes 9° apart (below the cross-eye gate), each with its own up / down
        let x = [0.25f32, 0.09];
        let y = [-0.06f32, 0.04];
        let readings: Vec<EyeData> = (0..120).map(|i| own_eyes(i, x, y, [0.17, -0.01])).collect();
        let own = [gaze_angles([x[0], y[0], -1.0]), gaze_angles([x[1], y[1], -1.0])];
        let shared = run(&independent(), &readings);
        let full = run(&own_share(1.0), &readings);
        let half = run(&own_share(0.5), &readings);
        let last = |sent: &[Sample]| sent.last().unwrap().gaze;
        for (eye, [own_x, _]) in own.into_iter().enumerate() {
            assert!((last(&full)[2 * eye] - own_x).abs() < 1e-4, "{:?}", last(&full));
            // Halfway between the two
            let between = (last(&shared)[2 * eye] + last(&full)[2 * eye]) / 2.0;
            assert!((last(&half)[2 * eye] - between).abs() < 1e-4, "{:?}", last(&half));
        }
        assert!((sent_vergence(&full[119]) - (own[0][0] - own[1][0]) * 45.0).abs() < 1e-2);
        // Up / down (each eye's own already) and the combined gaze stay as they were, bit for bit
        for (shared, full) in shared.iter().zip(&full) {
            for i in [1, 3, 4, 5] {
                assert_eq!(shared.gaze[i].to_bits(), full.gaze[i].to_bits(), "{i}");
            }
        }
        // In --raw, as read
        let raw = run(&Settings { raw: true, ..own_share(1.0) }, &readings);
        assert!(raw.iter().all(|sample| sample.gaze[0] == own[0][0] && sample.gaze[2] == own[1][0]));
    }

    #[test]
    fn own_eye_gaze_1_does_not_add_the_cross_eye_gate_on_top() {
        // 1 s straight ahead, then 4 s crossed at 30°: Valve's 30° as it is, not the gate's on top of it
        let readings: Vec<EyeData> = (0..450).map(|i| crossed(i, if i < 90 { 0.0 } else { 30.0 }, [0.9; 2])).collect();
        let full = run(&own_share(1.0), &readings);
        assert!(!any_cross_eye(&full));
        assert!(full[150..].iter().all(|sample| (sent_vergence(sample) - 30.0).abs() < 0.05));
        // Halfway, the gate's half and Valve's half add up to the same 30° once it is let through
        let half = run(&own_share(0.5), &readings);
        assert!(any_cross_eye(&half));
        assert!(half[200..].iter().all(|sample| (sent_vergence(sample) - 30.0).abs() < 0.2));
    }

    #[test]
    fn own_eye_gaze_does_nothing_without_independent_eyes() {
        let readings: Vec<EyeData> = (0..150)
            .map(|i| {
                let wobble = if i % 20 < 10 { 0.2 } else { -0.1 };
                own_eyes(i, [0.1 + wobble, 0.1 - wobble], [-0.05, 0.02], [0.1, -0.02])
            })
            .chain((150..450).map(|i| crossed(i, 30.0, [0.9; 2])))
            .collect();
        let gaze = |sent: Vec<Sample>| -> Vec<[u32; 6]> { sent.iter().map(|it| it.gaze.map(f32::to_bits)).collect() };
        for raw in [false, true] {
            let base = Settings { raw, ..settings() };
            let own = Settings { own_eye_gaze: 1.0, ..base.clone() };
            assert_eq!(gaze(run(&own, &readings)), gaze(run(&base, &readings)));
        }
    }

    #[test]
    fn own_eye_gaze_1_still_moves_a_doubted_or_unreliable_eye_with_the_other() {
        // The left eye read shut for long (#32), its own gaze off to the left: the right eye's moves both
        let readings: Vec<EyeData> = (0..400)
            .map(|i| left_eye_off(i, sweep(i, 100), if i < 10 { [1.1; 2] } else { [0.06, 1.1] }))
            .collect();
        let expected = gaze_angles([0.4, 0.0, -1.0])[0];
        let gaze = run(&own_share(1.0), &readings).last().unwrap().gaze;
        assert!((gaze[0] - expected).abs() < 0.02 && (gaze[2] - expected).abs() < 0.02, "{gaze:?}");
        // Halfway: around it by half of VERGENCE_DEG's half
        let gaze = run(&own_share(0.5), &readings).last().unwrap().gaze;
        let quarter = VERGENCE_DEG / 4.0 / 45.0;
        assert!((gaze[0] - expected - quarter).abs() < 0.02 && (gaze[2] - expected + quarter).abs() < 0.02, "{gaze:?}");
        // An eye unreliable for its gaze alone (the quality limit) the same, in choose_gaze's place
        let angles = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        let shared = choose_gaze(angles, [false, true], true);
        assert_eq!(own_eye_gaze(shared, angles, [false, true], 1.0), [0.3, 0.4, 0.3, 0.4, 0.3, 0.4]);
        let shared = choose_gaze(angles, [true, false], true);
        assert_eq!(own_eye_gaze(shared, angles, [true, false], 1.0), [0.1, 0.2, 0.1, 0.2, 0.1, 0.2]);
    }

    fn scaled(left: f32, right: f32, up: f32, down: f32) -> Settings {
        Settings {
            gaze_scale_left: left,
            gaze_scale_right: right,
            gaze_scale_up: up,
            gaze_scale_down: down,
            ..settings()
        }
    }

    #[test]
    fn gaze_scale_at_one_changes_nothing() {
        // Bit for bit, whatever the values (a negative zero, past the range, NaN)
        let bits = |gaze: [f32; 6]| gaze.map(f32::to_bits);
        for gaze in [
            [0.1, -0.2, 0.3, -0.4, 0.2, -0.3],
            [-0.0, 0.0, -1.0, 1.0, -0.0, 0.0],
            [f32::NAN, 0.5, 2.0, -3.0, f32::NAN, -0.7],
        ] {
            assert_eq!(bits(scale_gaze(gaze, &settings())), bits(gaze));
            assert_eq!(bits(scale_gaze(gaze, &scaled(1.0, 1.0, 1.0, 1.0))), bits(gaze));
        }
    }

    #[test]
    fn each_gaze_scale_moves_only_its_own_half() {
        let close = |a: [f32; 6], b: [f32; 6]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6);
        let gaze = |x: f32, y: f32| [x, y, x, y, x, y];
        // Left: only x below 0
        let left = scaled(0.5, 1.0, 1.0, 1.0);
        assert!(close(scale_gaze(gaze(-0.4, 0.2), &left), gaze(-0.2, 0.2)));
        assert_eq!(scale_gaze(gaze(0.4, -0.2), &left), gaze(0.4, -0.2));
        // Right: only x above 0
        let right = scaled(1.0, 1.5, 1.0, 1.0);
        assert!(close(scale_gaze(gaze(0.4, 0.2), &right), gaze(0.6, 0.2)));
        assert_eq!(scale_gaze(gaze(-0.4, 0.2), &right), gaze(-0.4, 0.2));
        // Up: only y above 0
        let up = scaled(1.0, 1.0, 0.25, 1.0);
        assert!(close(scale_gaze(gaze(0.1, 0.4), &up), gaze(0.1, 0.1)));
        assert_eq!(scale_gaze(gaze(0.1, -0.4), &up), gaze(0.1, -0.4));
        // Down: only y below 0
        let down = scaled(1.0, 1.0, 1.0, 1.2);
        assert!(close(scale_gaze(gaze(0.1, -0.5), &down), gaze(0.1, -0.6)));
        assert_eq!(scale_gaze(gaze(0.1, 0.5), &down), gaze(0.1, 0.5));
        // Straight ahead stays; never past the end of the range
        assert_eq!(scale_gaze(gaze(0.0, 0.0), &scaled(0.25, 1.5, 0.25, 1.5)), gaze(0.0, 0.0));
        assert_eq!(scale_gaze(gaze(0.8, -0.9), &scaled(1.0, 1.5, 1.0, 1.5)), gaze(1.0, -1.0));
        // The ends of the range: 5 % and 200 %
        assert!(close(scale_gaze(gaze(-0.4, 0.4), &scaled(0.05, 1.0, 2.0, 1.0)), gaze(-0.02, 0.8)));
        assert!(close(scale_gaze(gaze(0.4, -0.3), &scaled(1.0, 0.05, 1.0, 2.0)), gaze(0.02, -0.6)));
        assert_eq!(scale_gaze(gaze(0.6, -0.7), &scaled(1.0, 2.0, 1.0, 2.0)), gaze(1.0, -1.0));
        // Through the processing: settled on (-0.2, 0.1) on the -1..1 scale, left goes 1.5 times as far and up half
        // as far, smoothed or raw
        let tan = |angle: f32| (angle * 45.0).to_radians().tan();
        let readings: Vec<EyeData> = (0..180).map(|i| reading(i, [tan(-0.2), tan(0.1)], [0.85; 2])).collect();
        for raw in [false, true] {
            let base = Settings { raw, ..settings() };
            let plain_sample = &run(&base, &readings)[179];
            let wider_sample = &run(&Settings { gaze_scale_left: 1.5, gaze_scale_up: 0.5, ..base }, &readings)[179];
            let [plain, wider] = [plain_sample.gaze, wider_sample.gaze];
            // The gaze before the scale (for the panel's dots) is what goes out without it
            assert_eq!(plain_sample.unscaled_gaze, plain);
            assert_eq!(wider_sample.unscaled_gaze, plain);
            assert!((wider[4] - plain[4] * 1.5).abs() < 1e-5, "{plain:?} {wider:?}");
            assert!((wider[5] - plain[5] * 0.5).abs() < 1e-6, "{plain:?} {wider:?}");
            assert!((plain[4] + 0.2).abs() < 1e-3 && (plain[5] - 0.1).abs() < 1e-3, "{plain:?}");
            assert_eq!(wider, gaze(wider[4], wider[5]));
        }
    }

    #[test]
    fn gaze_scale_keeps_the_eyes_apart_and_the_eyelids_as_they_were() {
        let scale = |base: Settings| Settings {
            gaze_scale_left: 0.5,
            gaze_scale_right: 1.5,
            gaze_scale_up: 0.5,
            gaze_scale_down: 1.5,
            ..base
        };
        // With --independent-eyes: the fixed vergence, looking left and up or right and down
        for [x, y] in [[-0.3f32, 0.2f32], [0.3, -0.2]] {
            let readings: Vec<EyeData> = (0..120).map(|i| reading(i, [x, y], [0.85; 2])).collect();
            let plain = run(&independent(), &readings);
            let sent = run(&scale(independent()), &readings);
            for (plain, sample) in plain.iter().zip(&sent) {
                assert!((sent_vergence(sample) - VERGENCE_DEG).abs() < 1e-3, "{}", sent_vergence(sample));
                assert_eq!(sample.lids, plain.lids);
            }
            assert!((sent[119].gaze[4] - plain[119].gaze[4]).abs() > 0.05);
        }
        // ...and an intentional cross-eye still shows as Valve's 30°, while looking a little left
        let vergence = |i: usize| if i < 90 { 0.0 } else { 30.0 };
        let readings: Vec<EyeData> = (0..300)
            .map(|i| {
                let mut data = crossed(i, vergence(i), [0.9; 2]);
                data.fixation_point[0] = -0.1;
                data
            })
            .collect();
        let sent = run(&scale(independent()), &readings);
        let last = &sent[299];
        assert!(last.cross_eye && (sent_vergence(last) - 30.0).abs() < 0.2, "{}", sent_vergence(last));
        // Looking far down with an eye fit: the eyelids go by where the eyes really look, not the scaled gaze
        let fit = |settings: &mut Settings| {
            (settings.lid_fit_closed_left, settings.lid_fit_up_left) = (Some(0.15), Some(0.93));
            (settings.lid_fit_open_left, settings.lid_fit_down_left) = (Some(0.92), Some(0.6));
            (settings.lid_fit_closed_right, settings.lid_fit_up_right) = (Some(0.15), Some(0.93));
            (settings.lid_fit_open_right, settings.lid_fit_down_right) = (Some(0.92), Some(0.6));
        };
        let mut unscaled = settings();
        fit(&mut unscaled);
        let fitted = scale(unscaled.clone());
        let down: Vec<EyeData> = (0..120).map(|i| reading(i, [0.0, -0.4], [0.62; 2])).collect();
        let (a, b) = (run(&fitted, &down), run(&unscaled, &down));
        for (a, b) in a.iter().zip(&b) {
            assert_eq!(a.lids, b.lids);
        }
        assert!(a[119].gaze[5] < b[119].gaze[5] - 0.05);
    }

    #[test]
    fn gaze_is_held_while_both_eyes_are_unreliable() {
        let settings = Settings {
            despike: false,
            gaze_quality_limit: 0.03,
            ..settings()
        };
        let mut readings: Vec<EyeData> = (0..10).map(|i| reading(i, [0.2, 0.0], [0.8; 2])).collect();
        let mut wild = reading(10, [-0.5, 0.3], [0.8; 2]);
        wild.pre_fusion_covariance = [[1.0; 3]; 2];
        readings.push(wild);
        let sent = run(&settings, &readings);
        assert_eq!(sent[10].gaze, sent[9].gaze);
        assert_eq!(sent[10].reliable, [false; 2]);

        // With each eye on its own, the reliable eye moves both: the unreliable one follows it, still turned in by
        // the vergence, rather than being held where it was.
        let independent = Settings {
            independent_eyes: true,
            gaze_deadzone: 0.0,
            ..settings
        };
        readings[10].pre_fusion_covariance = [[1.0; 3], [0.0; 3]];
        let sent = run(&independent, &readings);
        assert!(sent[10].gaze.iter().step_by(2).zip(sent[9].gaze.iter().step_by(2)).all(|(now, before)| now < before));
        assert!(((sent[10].gaze[0] - sent[10].gaze[2]) * 45.0 - VERGENCE_DEG).abs() < 1e-3);
    }

    #[test]
    fn blink_hold_keeps_a_short_blink_closed() {
        let settings = Settings {
            despike: false,
            ..settings()
        };
        let readings = openness_track(30, &[(10, [0.2; 2])]);
        let sent = run(&settings, &readings);
        // 80 ms is 7.2 samples: closed at sample 10 and the seven after it.
        assert!(sent[10..18].iter().all(|sample| sample.lids == [0.0; 2]));
        assert!(sent[18].lids[0] > 0.0 && sent[18].lids[0] < 0.75);
        // It is a minimum, not an extension: a blink longer than the hold opens as soon as it ends.
        let long: Vec<(usize, [f32; 2])> = (10..30).map(|i| (i, [0.2; 2])).collect();
        let sent = run(&settings, &openness_track(40, &long));
        assert!(sent[10..30].iter().all(|sample| sample.lids == [0.0; 2]));
        assert!(sent[30].lids[0] > 0.0);
        // Without the new stages the filters never quite get there.
        let sent = run(&without_new_stages(), &readings);
        assert!(sent.iter().all(|sample| sample.lids[0] > 0.2), "{:?}", sent[10].lids);
    }

    #[test]
    fn despike_drops_a_one_sample_dropout() {
        let dropout = openness_track(30, &[(10, [0.2, 0.8])]);
        let sent = run(&settings(), &dropout);
        assert!(sent.iter().all(|sample| sample.lids[0] > 0.7));
        let sent = run(&without_new_stages(), &dropout);
        assert!(sent.iter().any(|sample| sample.lids[0] < 0.5));
        // Two samples are a real (short) blink, and come through one sample late.
        let blink = openness_track(30, &[(10, [0.2; 2]), (11, [0.2; 2])]);
        let sent = run(&settings(), &blink);
        assert!(sent[10].lids[0] > 0.7 && sent[11].lids == [0.0; 2]);
    }

    #[test]
    fn blink_sync_closes_both_but_keeps_winks() {
        assert_eq!(sync_blinks([true, false], [0.0, 0.2], 0.35), [true; 2]);
        assert_eq!(sync_blinks([false, true], [0.3, 0.0], 0.35), [true; 2]);
        assert_eq!(sync_blinks([true, false], [0.0, 0.75], 0.35), [true, false]);
        assert_eq!(sync_blinks([true, false], [0.0, 0.2], 0.0), [true, false]);
        // A wink stays a wink through the whole pipeline.
        let wink: Vec<(usize, [f32; 2])> = (10..30).map(|i| (i, [0.2, 0.8])).collect();
        let sent = run(&settings(), &openness_track(40, &wink));
        assert!(sent[20].lids[0] == 0.0 && sent[20].lids[1] > 0.7);
    }

    #[test]
    fn raw_mode_leaves_out_only_the_smoothing() {
        let raw = Settings {
            raw: true,
            ..settings()
        };
        // A one-sample blink: closed at once (no despike), and held closed for blink_hold_ms as with smoothing on
        let held = (f64::from(raw.blink_hold_ms) / 1000.0 / f64::from(NOMINAL_DT)).floor() as usize;
        let sent = run(&raw, &openness_track(40, &[(10, [0.2; 2])]));
        assert_eq!(sent[10].lids, [0.0; 2]);
        assert!(sent[10..10 + held].iter().all(|sample| sample.lids == [0.0; 2]), "{held}");
        assert_eq!(sent[12 + held].lids, [0.75; 2]);
        // A step in the openness: there at once, where the filter only gets there over time
        let steps: Vec<(usize, [f32; 2])> = (10..40).map(|i| (i, [0.4; 2])).collect();
        let half = run(&raw, &openness_track(40, &steps));
        let smoothed = run(&settings(), &openness_track(40, &steps));
        let settled = half[39].lids;
        assert!(settled != [LID_RELAXED; 2] && half[10..].iter().all(|sample| sample.lids == settled), "{:?}", half[10].lids);
        assert!((smoothed[12].lids[0] - smoothed[39].lids[0]).abs() > 0.01, "{:?} {:?}", smoothed[12].lids, smoothed[39].lids);
        // The gaze: the eye server's as it is (no filter, no deadzone)
        let samples = openness_track(40, &[]);
        let gaze = run(&raw, &samples);
        assert!(gaze.iter().all(|sample| sample.gaze[4..] == sample.raw_gaze[4..]));
    }

    #[test]
    fn the_gaze_error_checks_value_is_the_same_with_smoothing_on_or_off() {
        // Moving gaze, blinks, one eye read low for a while, a sample dropping out: the value before smoothing is the
        // same bit for bit with smoothing on and off; the gaze sent is not (the filter lags), and it is held while
        // the eyes are shut
        let readings: Vec<EyeData> = (0..400)
            .map(|i| {
                let x = ((i as f32) / 25.0).sin() * 0.3;
                let openness = if (100..108).contains(&i) {
                    [0.05; 2]
                } else if (200..300).contains(&i) {
                    [0.8, 0.2]
                } else if i == 350 {
                    [0.8, 0.79]
                } else {
                    [0.8; 2]
                };
                reading(i, [x, 0.1], openness)
            })
            .collect();
        let runs: Vec<Vec<Sample>> = [false, true]
            .into_iter()
            .map(|raw| run(&Settings { raw, despike: true, ..settings() }, &readings))
            .collect();
        let bits = |sent: &[Sample]| sent.iter().map(|sample| sample.measure_gaze.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(&runs[0]), bits(&runs[1]));
        assert_eq!(runs[0].iter().map(|s| s.measure_held).collect::<Vec<_>>(), runs[1].iter().map(|s| s.measure_held).collect::<Vec<_>>());
        // Held through the blink, at the value before it
        assert!(runs[0][101..107].iter().all(|sample| sample.measure_held && sample.measure_gaze == runs[0][99].measure_gaze));
        // Smoothing on: the gaze sent lags the value before smoothing while the gaze moves
        let lag = runs[0][20..90].iter().map(|s| (s.unscaled_gaze[4] - s.measure_gaze[0]).abs()).fold(0.0f32, f32::max);
        assert!(lag > 0.005, "{lag}");
        // Smoothing off: they are the same where nothing is held (no despike, no filter)
        assert!(runs[1][20..90].iter().all(|s| s.unscaled_gaze[4] == s.measure_gaze[0]));
    }

    #[test]
    fn the_sources_own_gaze_is_the_gaze_sent_with_smoothing_off_before_the_scale() {
        // Each eye its own way, blinks, one eye read low for a while, one eye unreliable, a sample dropping out; with
        // and without independent eyes (each eye's own share and the cross-eye share in it), the gaze scale on
        let readings: Vec<EyeData> = (0..500)
            .map(|i| {
                let x = ((i as f32) / 25.0).sin() * 0.3;
                let y = ((i as f32) / 40.0).cos() * 0.2;
                let openness = if (100..108).contains(&i) {
                    [0.05; 2]
                } else if (200..300).contains(&i) {
                    [0.8, 0.2]
                } else if i == 350 {
                    [0.8, 0.79]
                } else {
                    [0.9; 2]
                };
                let mut data = reading(i, [x, y], openness);
                data.gaze = [[x + 0.06, y + 0.01, -1.0], [x - 0.05, y - 0.01, -1.0]];
                if (400..420).contains(&i) {
                    data.gaze_covariance[1] = [1.0; 3];
                }
                data
            })
            .collect();
        let bits = |gaze: [f32; 6]| gaze.map(f32::to_bits);
        for independent_eyes in [false, true] {
            let base = Settings {
                independent_eyes,
                own_eye_gaze: 0.5,
                despike: true,
                gaze_scale_left: 1.3,
                gaze_scale_up: 0.8,
                ..settings()
            };
            let off = run(&Settings { raw: true, ..base.clone() }, &readings);
            let on = run(&base, &readings);
            for (i, (off, on)) in off.iter().zip(&on).enumerate() {
                // Smoothing off: the gaze sent before the user's scale, bit for bit
                assert_eq!(bits(off.source_gaze), bits(off.unscaled_gaze), "{independent_eyes} {i}");
                // The same with smoothing on, and its combined pair the gaze error check's
                assert_eq!(bits(on.source_gaze), bits(off.source_gaze), "{independent_eyes} {i}");
                assert_eq!([on.source_gaze[4], on.source_gaze[5]].map(f32::to_bits), on.measure_gaze.map(f32::to_bits));
            }
            // Each eye its own (not the combined) with independent eyes; the combined one for both otherwise
            let eyes_apart = off[50].source_gaze[0] != off[50].source_gaze[2];
            assert_eq!(eyes_apart, independent_eyes);
            // The scale is not in it
            assert!(on[50].gaze != on[50].unscaled_gaze);
        }
    }

    #[test]
    fn source_raw_names_the_source_whose_gaze_runs() {
        let named = |gaze_source, pupil_source, runs| {
            source_name(&Settings { gaze_source, pupil_source, ..settings() }, runs)
        };
        assert_eq!(named(config::GazeSource::Valve, false, false), "valve");
        // A camera source without its maps or calibration sends Valve's
        assert_eq!(named(config::GazeSource::Eyeball, false, false), "valve");
        assert_eq!(named(config::GazeSource::Eyeball, true, false), "valve");
        assert_eq!(named(config::GazeSource::Eyeball, false, true), "eyeball");
        // gaze_source "pupil" in config.json: the eyeball engine on the pupil
        assert_eq!(named(config::GazeSource::Eyeball, true, true), "pupil");
        assert_eq!(named(config::GazeSource::Pupil, false, true), "pupil");
    }

    #[test]
    fn turning_smoothing_back_on_starts_from_the_eyes_as_they_are() {
        // Smoothing on looking left, off (a blink held shut meanwhile) looking right, on again: the first smoothed
        // sample is where the eyes look now and the eyelid relaxed open, not a glide from the left or from shut
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let on = Settings {
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let off = Settings { raw: true, ..on.clone() };
        let mut bridge = test_bridge(on.clone());
        let mut index = 0;
        let mut feed = |bridge: &mut Bridge, n: usize, x: f32, openness: [f32; 2]| {
            for _ in 0..n {
                bridge.on_sample(reading(index, [x, 0.0], openness)).unwrap();
                index += 1;
            }
        };
        feed(&mut bridge, 90, -0.4, [0.8; 2]);
        bridge.apply(reload(&off)).unwrap();
        feed(&mut bridge, 45, 0.4, [0.8; 2]);
        feed(&mut bridge, 3, 0.4, [0.05; 2]);
        feed(&mut bridge, 45, 0.4, [0.8; 2]);
        bridge.apply(reload(&on)).unwrap();
        feed(&mut bridge, 1, 0.4, [0.8; 2]);
        let first = bridge.latest.as_ref().unwrap();
        let x = (0.4f32).atan() / std::f32::consts::FRAC_PI_4;
        assert!((first.gaze[4] - x).abs() < 1e-4, "{} {x}", first.gaze[4]);
        assert!((first.lids[0] - LID_RELAXED).abs() < 1e-4 && (first.lids[1] - LID_RELAXED).abs() < 1e-4, "{:?}", first.lids);
    }

    #[test]
    fn with_smoothing_off_the_camera_still_takes_over_an_eye_the_eye_server_keeps_reading_closed() {
        // The eye server reads the right eye about 0.1 for seconds while the camera sees it open (a headset on which
        // Valve reads one eye low all the time): sent open as with smoothing on, from the same moment; a blink still
        // closes both
        let blink = |i: usize| (300..306).contains(&i);
        let openness = move |i: usize| if blink(i) { [0.05, 0.05] } else { [0.8, 0.1] };
        let cameras = move |i: usize| {
            Some(camera_eyes(if blink(i) { [(0.0, 0.0, true); 2] } else { [(0.75, 0.0, false), (0.75, 0.0, false)] }))
        };
        let mut sent = Vec::new();
        for raw in [false, true] {
            let settings = Settings { raw, ..camera_settings() };
            let mut smoother = Smoother::new(&settings);
            sent.push(camera_samples(&settings, &mut smoother, 100.0, 4.0, openness, cameras));
        }
        let [smooth, raw] = <[Vec<Sample>; 2]>::try_from(sent).ok().unwrap();
        // Taken over at the same sample, open from then on
        let taken = |sent: &[Sample]| sent.iter().position(|sample| sample.lid_from[1] == LidFrom::CameraOpen);
        assert!(taken(&raw).is_some() && taken(&raw) == taken(&smooth), "{:?} {:?}", taken(&raw), taken(&smooth));
        let from = taken(&raw).unwrap();
        assert!(from < 40, "{from}");
        assert!(raw[from + 20..300].iter().all(|sample| (sample.lids[1] - LID_RELAXED).abs() < 0.02), "{:?}", raw[from + 20].lids);
        assert!(raw[from + 20..300].iter().all(|sample| sample.lid_from[1] == LidFrom::CameraOpen));
        // The blink closes both, and the right eye is open again after it
        assert!(raw[301..305].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", raw[302].lids);
        assert!(raw[340..].iter().all(|sample| sample.lids[1] > 0.5), "{:?}", raw[340].lids);
        // The gaze isn't held all along for the low right eye (it is the camera's, seen open)
        assert!(!raw[100].gaze_held && !smooth[100].gaze_held);
    }

    #[test]
    fn gaze_correction_moves_the_zero_point_and_scales_each_direction() {
        let angles = [0.2, 0.3, -0.2, -0.3, 0.1, -0.1];
        assert_eq!(correct_gaze(angles, &settings()), angles);
        let fitted = Settings {
            gaze_offset_x: 0.1,
            gaze_offset_y: -0.1,
            gaze_gain_x: 2.0,
            gaze_gain_up: 1.5,
            gaze_gain_down: 0.5,
            ..settings()
        };
        let corrected = correct_gaze(angles, &fitted);
        let expected = [0.2, 0.6, -0.6, -0.1, 0.0, 0.0];
        for (value, expected) in corrected.iter().zip(expected) {
            assert!((value - expected).abs() < 1e-6, "{corrected:?}");
        }
        // Still within -1..1.
        assert_eq!(correct_gaze([1.0, 1.0, -1.0, -1.0, 0.0, 0.0], &fitted)[..4], [1.0, 1.0, -1.0, -0.45]);
    }

    #[test]
    fn gaze_correction_without_tilt_is_unchanged_to_the_bit() {
        // The correction as it was before gaze_roll_deg
        let before = |angles: [f32; 6], settings: &Settings| -> [f32; 6] {
            let eye_offsets = [settings.gaze_offset_x_left, settings.gaze_offset_x_right];
            let eye_gains = [settings.gaze_gain_x_left, settings.gaze_gain_x_right];
            std::array::from_fn(|i| {
                let value = angles[i];
                let corrected = if i % 2 == 0 {
                    let offset = eye_offsets.get(i / 2).copied().flatten().unwrap_or(settings.gaze_offset_x);
                    let gain = eye_gains.get(i / 2).copied().flatten().unwrap_or(settings.gaze_gain_x);
                    (value - offset) * gain
                } else {
                    let from_center = value - settings.gaze_offset_y;
                    let gain = if from_center >= 0.0 {
                        settings.gaze_gain_up
                    } else {
                        settings.gaze_gain_down
                    };
                    from_center * gain
                };
                corrected.clamp(-1.0, 1.0)
            })
        };
        let fitted = Settings {
            gaze_offset_x: 0.013,
            gaze_offset_y: -0.021,
            gaze_gain_x: 0.93,
            gaze_gain_up: 1.1,
            gaze_gain_down: 0.88,
            gaze_offset_x_left: Some(0.031),
            gaze_gain_x_right: Some(0.9),
            ..settings()
        };
        for settings in [settings(), fitted] {
            for step in -24i32..=24 {
                let a = step as f32 * 0.043;
                let angles = [a, -a * 0.7, a * 0.9, a * 0.3, -a, a, 0.0, -0.0, 0.013, -0.021];
                let angles: [f32; 6] = std::array::from_fn(|i| angles[(i + step.unsigned_abs() as usize) % 10]);
                let now = correct_gaze(angles, &settings).map(f32::to_bits);
                assert_eq!(now, before(angles, &settings).map(f32::to_bits), "{angles:?}");
            }
        }
    }

    #[test]
    fn gaze_correction_undoes_the_tilt_around_the_zero_point() {
        let tilted = Settings {
            gaze_offset_x: 0.02,
            gaze_offset_y: -0.03,
            gaze_roll_deg: 8.0,
            ..settings()
        };
        let tan = 8f32.to_radians().tan();
        let cos = 8f32.to_radians().cos();
        // Looking 20° right along the tilted headset's level line: it reads higher, and comes out level and as far
        let d = 20.0 / 45.0;
        let angles = [0.02 + d, -0.03 + d * tan, 0.02 - d, -0.03 - d * tan, 0.02 + d, -0.03 + d * tan];
        let corrected = correct_gaze(angles, &tilted);
        for (value, expected) in corrected.iter().zip([d / cos, 0.0, -d / cos, 0.0, d / cos, 0.0]) {
            assert!((value - expected).abs() < 1e-6, "{corrected:?}");
        }
        // Straight up along the tilted headset leans left (dx = -sinθ·dy); it comes out straight up
        let up = 15.0 / 45.0;
        let (sin, cos) = 8f32.to_radians().sin_cos();
        let corrected = correct_gaze([0.02 - sin * up, -0.03 + cos * up, 0.0, 0.0, 0.0, 0.0], &tilted);
        assert!(corrected[0].abs() < 1e-6 && (corrected[1] - up).abs() < 1e-6, "{corrected:?}");
        // The zero point stays put, and the gains apply after the turn (up / down by the turned y)
        let fitted = Settings {
            gaze_gain_x: 2.0,
            gaze_gain_up: 1.5,
            gaze_gain_down: 0.5,
            ..tilted.clone()
        };
        assert_eq!(correct_gaze([0.02, -0.03, 0.02, -0.03, 0.02, -0.03], &fitted), [0.0; 6]);
        let corrected = correct_gaze(angles, &fitted);
        assert!((corrected[0] - 2.0 * d / cos).abs() < 1e-6 && corrected[1].abs() < 1e-6, "{corrected:?}");
        let corrected = correct_gaze([0.02, 0.07, 0.02, -0.13, 0.0, 0.0], &fitted);
        assert!((corrected[1] - 1.5 * 0.1 * cos).abs() < 1e-6, "{corrected:?}");
        assert!((corrected[3] + 0.5 * 0.1 * cos).abs() < 1e-6, "{corrected:?}");
        // Each eye turns around its own sideways zero point; the combined gaze around the shared one
        let per_eye = Settings {
            gaze_offset_x_left: Some(0.05),
            gaze_offset_x_right: Some(-0.01),
            ..tilted
        };
        let corrected = correct_gaze([0.05 + d, -0.03 + d * tan, -0.01 + d, -0.03 + d * tan, 0.02, -0.03], &per_eye);
        for (value, expected) in corrected.iter().zip([d / cos, 0.0, d / cos, 0.0, 0.0, 0.0]) {
            assert!((value - expected).abs() < 1e-6, "{corrected:?}");
        }
    }

    #[test]
    fn corrected_gaze_is_sent_and_raw_gaze_reported() {
        let fitted = Settings {
            gaze_offset_y: -0.1,
            gaze_deadzone: 0.0,
            despike: false,
            ..settings()
        };
        let readings: Vec<EyeData> = (0..200).map(|i| reading(i, [0.0, 0.0], [0.8; 2])).collect();
        let sent = run(&fitted, &readings);
        let last = &sent[199];
        assert_eq!(last.raw_gaze[5], 0.0);
        assert!((last.gaze[5] - 0.1).abs() < 1e-3, "{:?}", last.gaze);
        let raw = run(&Settings { raw: true, ..fitted }, &readings);
        assert!((raw[0].gaze[5] - 0.1).abs() < 1e-6);
    }

    #[test]
    fn the_dots_raw_gaze_is_valves_own_whatever_frameeyeosc_does() {
        // What the panel's Valve raw dot (gaze_debug_dots_valve_raw) shows: the sample datagram's gaze "before
        // smoothing" (dots.rs, at 40; the combined pair at 56) is each eye's gaze_direction and the fixation point
        // through gaze_angles, bit for bit, with an eye fit, its per-eye x, the roll, the gaze scale, each eye's own
        // gaze, despike and smoothing all on; the gaze sent differs
        let fitted = Settings {
            gaze_offset_x: 0.04,
            gaze_offset_y: -0.1,
            gaze_gain_x: 1.3,
            gaze_gain_up: 1.2,
            gaze_gain_down: 0.8,
            gaze_roll_deg: 4.0,
            gaze_offset_x_left: Some(0.02),
            gaze_gain_x_right: Some(1.1),
            gaze_scale_left: 0.7,
            gaze_scale_up: 1.4,
            independent_eyes: true,
            despike: true,
            ..settings()
        };
        let readings: Vec<EyeData> = (0..300)
            .map(|i| {
                let t = i as f32 / 90.0;
                let (x, y) = (0.3 * (t * 2.0).sin(), 0.2 * (t * 3.0).cos());
                EyeData {
                    gaze: [[x - 0.03, y + 0.01, -1.0], [x + 0.05, y - 0.02, -1.0]],
                    fixation_point: [x * 0.6, y * 0.6 + 0.01, -0.6],
                    ..reading(i, [x, y], [0.8; 2])
                }
            })
            .collect();
        let sent = run(&fitted, &readings);
        let mut differ = 0;
        for (data, sample) in readings.iter().zip(&sent) {
            let [left, right] = data.gaze.map(gaze_angles);
            let [x, y] = gaze_angles(data.fixation_point);
            let valve = [left[0], left[1], right[0], right[1], x, y];
            let dots = dots::decode(&dots::encode(&dot_sample(&fitted, data, sample, None))).unwrap();
            assert_eq!(dots.raw_gaze.map(f32::to_bits), valve.map(f32::to_bits), "{:?}", dots.raw_gaze);
            differ += usize::from((dots.gaze[4] - x).abs() > 0.01);
        }
        assert!(differ > 250, "{differ}");
    }

    #[test]
    fn no_direction_from_the_eye_server_is_the_end_of_the_scale() {
        // The panel's Valve raw dot hides a sample at the end of the scale (gaze_dots::valveRawDotPose): a fixation
        // point of zero (as during a blink) or one not ahead comes out of gaze_angles there, so the dot isn't thrown
        // into the corner; a direction ahead never reaches it below 45°
        assert_eq!(gaze_angles([0.0, 0.0, 0.0]), [1.0, 1.0]);
        assert_eq!(gaze_angles([0.2, 0.0, 0.0]), [1.0, 1.0]);
        assert!(gaze_angles([0.0, -0.1, 0.5]).iter().any(|value| value.abs() == 1.0));
        let ahead = gaze_angles([0.9, -0.9, -1.0]);
        assert!(ahead.iter().all(|value| value.abs() < 1.0), "{ahead:?}");
    }

    fn fitted() -> Settings {
        Settings {
            lid_fit_closed_left: Some(0.15),
            lid_fit_up_left: Some(0.95),
            lid_fit_open_left: Some(0.9),
            lid_fit_down_left: Some(0.7),
            lid_fit_closed_right: Some(0.25),
            lid_fit_up_right: Some(0.85),
            lid_fit_open_right: Some(0.8),
            lid_fit_down_right: Some(0.6),
            ..settings()
        }
    }

    #[test]
    fn expected_openness_follows_the_gaze_down_but_never_tops_straight_ahead() {
        // Left: 0.95 up, 0.9 straight ahead, 0.7 down
        let fit = fitted().lid_fit()[0].unwrap();
        assert!((expected_open(&fit, 0.0) - 0.9).abs() < 1e-6);
        // Down: along the line to the down reading, and held there beyond it (15° down)
        assert!((expected_open(&fit, -0.5 * LID_FIT_PITCH) - 0.8).abs() < 1e-6);
        assert!((expected_open(&fit, -LID_FIT_PITCH) - 0.7).abs() < 1e-6);
        for vertical in [-1.5 * LID_FIT_PITCH, -0.75, -1.0] {
            assert!((expected_open(&fit, vertical) - 0.7).abs() < 1e-6, "{vertical}");
        }
        // Up reads more open in the fit, but no more than straight ahead is ever expected
        for vertical in [0.1, LID_FIT_PITCH, 0.5, 1.0] {
            assert_eq!(expected_open(&fit, vertical), 0.9, "{vertical}");
        }
        // A fit more open up and down than straight ahead (one user's left eye, 2026-10-01): flat everywhere
        let v_shape = LidFit {
            closed: 0.205,
            up: 0.86,
            open: 0.703,
            down: 0.833,
        };
        for vertical in [-1.0, -LID_FIT_PITCH, -0.1, 0.0, 0.1, LID_FIT_PITCH, 1.0] {
            assert_eq!(expected_open(&v_shape, vertical), 0.703, "{vertical}");
        }
        // An eye that reads less open looking up follows that, and holds it beyond 15° up
        let lower_up = LidFit { up: 0.8, ..fit };
        assert!((expected_open(&lower_up, 0.5 * LID_FIT_PITCH) - 0.85).abs() < 1e-6);
        for vertical in [LID_FIT_PITCH, 0.6, 1.0] {
            assert!((expected_open(&lower_up, vertical) - 0.8).abs() < 1e-6, "{vertical}");
        }
        // Never below half the straight-ahead reading, however low the down one
        let steep = LidFit {
            closed: 0.1,
            up: 0.9,
            open: 0.9,
            down: 0.3,
        };
        assert!((expected_open(&steep, -LID_FIT_PITCH) - 0.45).abs() < 1e-6);
        assert!((expected_open(&steep, -1.0) - 0.45).abs() < 1e-6);
        // From straight ahead outwards it only ever falls or stays, within the fitted readings
        for fit in [fit, v_shape, lower_up, steep] {
            for direction in [-1.0_f32, 1.0] {
                let mut last = expected_open(&fit, 0.0);
                for step in 1..=100 {
                    let value = expected_open(&fit, direction * step as f32 / 100.0);
                    assert!(value <= last + 1e-6 && value <= fit.open, "{fit:?} {direction} {step}");
                    assert!(value >= fit.up.min(fit.down).max(0.5 * fit.open).min(fit.open) - 1e-6, "{fit:?}");
                    last = value;
                }
            }
        }
    }

    #[test]
    fn fitted_eyelids_stay_open_when_looking_down() {
        let settings = fitted();
        let fit = settings.lid_fit()[0].unwrap();
        // Looking 15° down, the reading drops to the fitted down value: still relaxed open.
        let down = fitted_openness(0.7, -LID_FIT_PITCH, &fit, &settings);
        assert!((lid_to_vrcft(down, &settings) - 0.75).abs() < 1e-5, "{down}");
        // The same reading straight ahead is a squint.
        let ahead = lid_to_vrcft(fitted_openness(0.7, 0.0, &fit, &settings), &settings);
        assert!(ahead > 0.4 && ahead < 0.6, "{ahead}");
        // Near the closed reading the eye is shut, straight ahead or looking down.
        assert_eq!(lid_to_vrcft(fitted_openness(0.2, 0.0, &fit, &settings), &settings), 0.0);
        assert_eq!(lid_to_vrcft(fitted_openness(0.2, -LID_FIT_PITCH, &fit, &settings), &settings), 0.0);
        // Wide open still widens.
        assert!(lid_to_vrcft(fitted_openness(1.2, 0.0, &fit, &settings), &settings) > 0.9);
        // Without a fit, the scale applies as before.
        assert_eq!(lid_inputs([0.7, 0.7], -0.3, [1.0, 1.1], &Settings::default()), [0.7, 0.7 * 1.1]);
    }

    #[test]
    fn a_scale_fine_tunes_a_fitted_eye() {
        let settings = fitted();
        let fits = settings.lid_fit();
        let (left, right) = (fits[0].unwrap(), fits[1].unwrap());
        let reading = [0.9, 0.8];
        let plain = [
            fitted_openness(reading[0], 0.0, &left, &settings),
            fitted_openness(reading[1], 0.0, &right, &settings),
        ];
        // Scale 1: the fit alone. 0.69 on the right: that eye reads 31% less open after the fit
        let tuned = lid_inputs(reading, 0.0, [1.0, 0.69], &settings);
        assert_eq!(tuned[0], plain[0]);
        assert!((tuned[1] - plain[1] * 0.69).abs() < 1e-6);
        // So a relaxed right eye is sent less open, and a wide one widens less
        let vrcft = |value: f32| lid_to_vrcft(value, &settings);
        assert!((vrcft(plain[1]) - 0.75).abs() < 1e-5);
        assert!(vrcft(tuned[1]) < 0.5, "{}", vrcft(tuned[1]));
        let wide = lid_inputs([0.9, 0.9], 0.0, [1.0, 1.0], &settings);
        let less_wide = lid_inputs([0.9, 0.9], 0.0, [1.0, 0.95], &settings);
        assert!(vrcft(wide[1]) > 0.75 && vrcft(less_wide[1]) < vrcft(wide[1]), "{:?} {:?}", wide, less_wide);
    }

    /// One user's fit (2026-09-30 logs): the left eye reads 0.945 straight ahead, too close to the Frame's 1.000 to
    /// widen, the right 0.835 with room; their lid marks; widening as given.
    fn user_fit(widen: Widen) -> Settings {
        Settings {
            lid_closed: 0.23,
            lid_open: 0.85,
            lid_widen_start: 0.95,
            lid_wide: 1.03,
            lid_widen: widen,
            lid_fit_closed_left: Some(0.165),
            lid_fit_up_left: Some(0.96),
            lid_fit_open_left: Some(0.945),
            lid_fit_down_left: Some(0.8),
            lid_fit_closed_right: Some(0.26),
            lid_fit_up_right: Some(0.85),
            lid_fit_open_right: Some(0.835),
            lid_fit_down_right: Some(0.7),
            ..settings()
        }
    }

    /// VRCFT eyelids for these readings straight ahead, with these scales.
    fn sent_lids(settings: &Settings, openness: [f32; 2], scales: [f32; 2]) -> [f32; 2] {
        lid_inputs(openness, 0.0, scales, settings).map(|value| lid_to_vrcft(value, settings))
    }

    #[test]
    fn a_fitted_eye_widens_by_its_preset_above_its_open_reading() {
        for (widen, (start, full)) in [(Widen::Low, WIDEN_LOW), (Widen::Normal, WIDEN_NORMAL), (Widen::High, WIDEN_HIGH)] {
            // A right eye reading 0.80 straight ahead (0.82 up), so even "low" is full below 1.000
            let settings = Settings {
                lid_fit_open_right: Some(0.8),
                lid_fit_up_right: Some(0.82),
                ..user_fit(widen)
            };
            let right = |raw: f32| sent_lids(&settings, [0.945, raw], [1.0; 2])[1];
            // At or below the open reading: as fitted_openness, the same for every preset
            let fit = settings.lid_fit()[1].unwrap();
            for raw in [0.3, 0.5, 0.7, 0.8] {
                assert_eq!(right(raw), lid_to_vrcft(fitted_openness(raw, 0.0, &fit, &settings), &settings));
            }
            assert!((right(0.8) - 0.75).abs() < 1e-5);
            // Relaxed up to `start` above it, half widened halfway to `full`, full at `full` and past it
            assert!((right(0.8 + start - 0.001) - 0.75).abs() < 1e-5, "{widen:?}");
            let half = 0.8 + (start + full) / 2.0;
            assert!((right(half) - 0.875).abs() < 1e-3, "{widen:?}: {}", right(half));
            assert!((right(0.8 + full) - 1.0).abs() < 1e-5, "{widen:?}");
            assert_eq!(right(1.0), 1.0);
            // Relative to the expected reading for where the eyes look, which is never above the straight-ahead one:
            // looking up (fitted 0.82 there) widening starts and is full at the same readings as straight ahead...
            let up = |raw: f32| lid_to_vrcft(lid_inputs([0.96, raw], LID_FIT_PITCH, [1.0; 2], &settings)[1], &settings);
            assert!((up(0.8 + start - 0.001) - 0.75).abs() < 1e-5, "{widen:?}");
            assert!(up(0.8 + start + 0.01) > 0.75, "{widen:?}");
            assert!((up(0.8 + full) - 1.0).abs() < 1e-5, "{widen:?}");
            // ...and looking down (0.7 there) from the down reading
            let down =
                |raw: f32| lid_to_vrcft(lid_inputs([0.96, raw], -LID_FIT_PITCH, [1.0; 2], &settings)[1], &settings);
            assert!((down(0.7 + start - 0.001) - 0.75).abs() < 1e-5, "{widen:?}");
            assert!((down(0.7 + full) - 1.0).abs() < 1e-5, "{widen:?}");
        }
        // A +0.10 widen: fully with "high", partly with "normal", not with "low"
        let widened = |widen| sent_lids(&user_fit(widen), [0.945, 0.935], [1.0; 2])[1];
        assert_eq!(widened(Widen::High), 1.0);
        assert!(widened(Widen::Normal) > 0.8 && widened(Widen::Normal) < 0.9);
        assert!((widened(Widen::Low) - 0.75).abs() < 1e-5);
        // The user's right eye (0.835) with "low" would be full at 1.015: it is full where the openness stops
        assert_eq!(sent_lids(&user_fit(Widen::Low), [0.945, 1.0], [1.0; 2])[1], 1.0);
        // Off: never above relaxed open, however wide
        let off = user_fit(Widen::Off);
        assert_eq!(sent_lids(&off, [1.0, 1.0], [1.0; 2]), [0.75, 0.75]);
        assert!(sent_lids(&off, [0.3, 0.5], [1.0; 2])[1] < 0.75);
    }

    #[test]
    fn an_eye_without_room_to_widen_follows_the_other_eye() {
        let settings = user_fit(Widen::Normal);
        let fits = settings.lid_fit().map(Option::unwrap);
        assert!(!widen_room(&fits[0], Widen::Normal) && widen_room(&fits[1], Widen::Normal));
        // With "high" the left eye still has no room (0.945 + 0.04 > 0.97); an eye reading 0.90 has with "normal"
        assert!(!widen_room(&fits[0], Widen::High));
        assert!(widen_room(&LidFit { open: 0.9, ..fits[1] }, Widen::Normal));
        assert!(!widen_room(&LidFit { open: 0.91, ..fits[1] }, Widen::Normal));
        // The saturated left eye at 1.000 widens with the right...
        assert_eq!(sent_lids(&settings, [1.0, 0.835 + 0.14], [1.0; 2]), [1.0, 1.0]);
        let half = 0.835 + 0.105;
        let lids = sent_lids(&settings, [0.96, half], [1.0; 2]);
        assert!((lids[0] - lids[1]).abs() < 1e-5 && (lids[0] - 0.875).abs() < 1e-3, "{lids:?}");
        // ...stays relaxed while the right is relaxed or blinks...
        assert!((sent_lids(&settings, [1.0, 0.835], [1.0; 2])[0] - 0.75).abs() < 1e-5);
        assert!((sent_lids(&settings, [1.0, 0.3], [1.0; 2])[0] - 0.75).abs() < 1e-5);
        // ...and below its own open reading follows its own lid
        let closing = sent_lids(&settings, [0.4, 1.0], [1.0; 2]);
        assert_eq!(closing[0], lid_to_vrcft(fitted_openness(0.4, 0.0, &fits[0], &settings), &settings));
        assert!(closing[0] < 0.4);
        // Neither eye with room: no widening at all
        let both = Settings {
            lid_fit_open_right: Some(0.95),
            lid_fit_up_right: Some(0.96),
            ..user_fit(Widen::Normal)
        };
        assert_eq!(sent_lids(&both, [1.0, 1.0], [1.0; 2]), [0.75, 0.75]);
    }

    #[test]
    fn the_scale_still_fine_tunes_a_widening_eye() {
        let settings = user_fit(Widen::Normal);
        let full = 0.835 + 0.14;
        assert_eq!(sent_lids(&settings, [0.945, full], [1.0; 2])[1], 1.0);
        // 0.97 on the right: a full widen reaches (1.03 · 0.97 - 0.95) / 0.08 = 61% of the widening...
        let tuned = sent_lids(&settings, [0.945, full], [1.0, 0.97])[1];
        assert!((tuned - (0.75 + 0.25 * (1.03 * 0.97 - 0.95) / 0.08)).abs() < 1e-4, "{tuned}");
        // ...and it closes sooner: the value on the lid scale times 0.97 everywhere
        let plain = lid_inputs([0.5, 0.5], 0.0, [1.0; 2], &settings);
        assert!((lid_inputs([0.5, 0.5], 0.0, [1.0, 0.97], &settings)[1] - plain[1] * 0.97).abs() < 1e-6);
        // The left eye borrows the right's value and then takes its own scale
        let borrowed = lid_inputs([1.0, full], 0.0, [0.97, 1.0], &settings);
        assert!((borrowed[0] - borrowed[1] * 0.97).abs() < 1e-6);
    }

    #[test]
    fn unfitted_eyes_keep_the_lid_marks_whatever_the_preset() {
        let fitted_left = Settings {
            lid_fit_closed_right: None,
            lid_fit_up_right: None,
            lid_fit_open_right: None,
            lid_fit_down_right: None,
            ..user_fit(Widen::Off)
        };
        for widen in [Widen::Off, Widen::Low, Widen::Normal, Widen::High] {
            let settings = Settings {
                lid_widen: widen,
                ..fitted_left.clone()
            };
            // The right eye (no fit): raw openness times its scale against marks 3 and 4, as before
            assert_eq!(lid_inputs([0.9, 0.99], 0.0, [1.0, 1.1], &settings)[1], 0.99 * 1.1);
            assert_eq!(sent_lids(&settings, [0.9, 0.99], [1.0; 2])[1], lid_to_vrcft(0.99, &settings));
            // Nor does a fitted eye without room borrow from an unfitted one
            assert!((sent_lids(&settings, [1.0, 1.0], [1.0; 2])[0] - 0.75).abs() < 1e-5);
        }
    }

    #[test]
    fn scales_written_before_lid_widen_do_not_act_on_fitted_eyes() {
        let calibration = LidCalibration::load(None, 0.8);
        // A 0.5.x file: a scale next to a fitted left eye (ignored then) and an unfitted right eye's scale
        let old = Settings {
            lid_scale_left: Some(1.15),
            lid_scale_right: Some(0.9),
            lid_fit_closed_right: None,
            lid_fit_up_right: None,
            lid_fit_open_right: None,
            lid_fit_down_right: None,
            scales_predate_fit: true,
            ..user_fit(Widen::Normal)
        };
        assert_eq!(lid_scales(&old, &calibration), [1.0, 0.9]);
        // Once the file says lid_widen, the scale is the fine-tune after the fit
        assert_eq!(lid_scales(&Settings { scales_predate_fit: false, ..old }, &calibration), [1.15, 0.9]);
    }

    #[test]
    fn fitted_eyelids_are_continuous_and_never_fall() {
        let generic = Settings {
            lid_widen: Widen::Normal,
            lid_fit_open_right: Some(0.8),
            lid_fit_up_right: Some(0.82),
            ..fitted()
        };
        let settings_list = [user_fit(Widen::Normal), user_fit(Widen::High), user_fit(Widen::Off), generic];
        for settings in &settings_list {
            let fits = settings.lid_fit();
            for vertical in [-1.0, -0.8, -0.6, -0.45, -0.3, -0.15, 0.0, 0.2, 0.5] {
                for eye in 0..2 {
                    let fit = fits[eye].unwrap();
                    let mut last_value = f32::NAN;
                    let mut last_sent = f32::NAN;
                    // Up to 1.000, where the Frame's openness stops
                    for step in 0..=1000 {
                        let raw = step as f32 * 0.001;
                        let value = fitted_lid(raw, vertical, &fit, settings);
                        let sent = lid_to_vrcft(value, settings);
                        if step > 0 {
                            // Never falls, and no step: 0.001 of raw openness moves it at most 0.01
                            assert!(value >= last_value - 1e-6, "{vertical} eye {eye} at {raw}: {last_value} -> {value}");
                            assert!(value - last_value <= 0.01, "{vertical} eye {eye} at {raw}: {last_value} -> {value}");
                            assert!(sent - last_sent <= 0.02 && sent >= last_sent - 1e-6, "{vertical} {raw}: {last_sent} -> {sent}");
                        }
                        last_value = value;
                        last_sent = sent;
                    }
                }
                // Following the other eye: while the other one is relaxed, crossing its own open reading changes nothing
                let left = fits[0].unwrap();
                if settings.lid_widen != Widen::Off && !widen_room(&left, settings.lid_widen) {
                    let open_at = open_reading(&left, vertical);
                    let relaxed_right = open_reading(&fits[1].unwrap(), vertical);
                    let below = lid_inputs([open_at - 0.0005, relaxed_right], vertical, [1.0; 2], settings)[0];
                    let above = lid_inputs([open_at + 0.0005, relaxed_right], vertical, [1.0; 2], settings)[0];
                    assert!((lid_to_vrcft(below, settings) - lid_to_vrcft(above, settings)).abs() < 0.01, "{vertical}");
                }
            }
        }
        // The case that stepped before: far down, where the expected reading is below the floor of the range (a down
        // reading of 0.4 against 0.835 straight ahead)
        let settings = Settings {
            lid_fit_down_right: Some(0.4),
            ..user_fit(Widen::Normal)
        };
        let right = settings.lid_fit()[1].unwrap();
        let expected = expected_open(&right, -1.0);
        let at = lid_to_vrcft(fitted_lid(expected, -1.0, &right, &settings), &settings);
        let past = lid_to_vrcft(fitted_lid(expected + 0.001, -1.0, &right, &settings), &settings);
        assert!(at < 0.75 && past - at < 0.01, "{expected}: {at} -> {past}");
    }

    #[test]
    fn fitted_eyes_take_only_their_fixed_scale() {
        // Learned scales that are not 1 (relaxed 0.7 against lid_open 0.8)
        let calibration = LidCalibration::load(None, 0.7);
        let learned = calibration.scales(0.8);
        assert!(learned[0] > 1.0);
        // Unfitted: fixed, else learned (unchanged)
        let unfitted = Settings {
            lid_scale_left: Some(0.9),
            ..settings()
        };
        assert_eq!(lid_scales(&unfitted, &calibration), [0.9, learned[1]]);
        // Fitted: fixed as the fine-tune, else 1, never the learned one
        let fitted_unset = fitted();
        assert_eq!(lid_scales(&fitted_unset, &calibration), [1.0, 1.0]);
        let fitted_tuned = Settings {
            lid_scale_right: Some(0.69),
            ..fitted()
        };
        assert_eq!(lid_scales(&fitted_tuned, &calibration), [1.0, 0.69]);
        // One eye fitted: the other still learns its scale
        let half = Settings {
            lid_fit_closed_right: None,
            lid_fit_up_right: None,
            lid_fit_open_right: None,
            lid_fit_down_right: None,
            ..fitted()
        };
        assert_eq!(lid_scales(&half, &calibration), [1.0, learned[1]]);
    }

    #[test]
    fn fitted_eyelids_use_the_held_gaze_while_blinking() {
        let settings = Settings {
            despike: false,
            gaze_deadzone: 0.0,
            ..fitted()
        };
        // Looking 15° down (the fixation point at -tan 15°), then a blink where the gaze jumps up.
        let down = (15.0_f32).to_radians().tan();
        let mut readings: Vec<EyeData> = (0..20).map(|i| reading(i, [0.0, -down], [0.7, 0.6])).collect();
        readings.push(reading(20, [0.0, 0.5], [0.3, 0.3]));
        readings.push(reading(21, [0.0, 0.5], [0.3, 0.3]));
        let sent = run(&settings, &readings);
        assert!((sent[19].openness_scaled[0] - settings.lid_open).abs() < 0.01, "{:?}", sent[19].openness_scaled);
        // During the blink the fit keeps using "down": 0.3 is well below the down reading either way.
        assert!(sent[21].gaze_held && sent[21].openness_scaled[0] < settings.lid_closed + 0.1);
        let unfitted = run(&Settings { despike: false, ..Settings::default() }, &readings);
        assert!(unfitted[19].openness_scaled[0] < settings.lid_open);
    }

    #[test]
    fn fitted_eyes_are_not_learned() {
        let mut calibration = LidCalibration::load(None, 0.80);
        let mut smoother = Smoother::new(&fitted());
        for i in 0..900 {
            step(&fitted(), &mut smoother, &mut calibration, &reading(i, [0.0, 0.0], [0.6, 0.6]), true, None);
        }
        assert!(calibration.histograms.iter().flatten().all(|weight| *weight == 0.0));
    }

    #[test]
    fn samples_say_when_the_gaze_is_held() {
        let readings = openness_track(20, &[(10, [0.2; 2]), (11, [0.2; 2])]);
        let sent = run(&without_new_stages(), &readings);
        assert!(!sent[9].gaze_held && sent[10].gaze_held && !sent[12].gaze_held);
        let raw = run(&Settings { raw: true, ..settings() }, &readings);
        assert!(raw[10].gaze_held && !raw[12].gaze_held);
    }

    /// Both eyes looking along (x, 0) at sample `index`, but the left eye's own gaze off up and to the left (as an eye
    /// read shut may give), with the given Frame openness.
    fn left_eye_off(index: usize, x: f32, openness: [f32; 2]) -> EyeData {
        let mut data = reading(index, [x, 0.0], openness);
        data.gaze[0] = [-0.4, 0.3, -1.0];
        data
    }

    /// The x the eyes look along: straight ahead, then over to 0.4 from sample `from` to 60 samples later.
    fn sweep(index: usize, from: usize) -> f32 {
        0.4 * (index.saturating_sub(from) as f32 / 60.0).min(1.0)
    }

    #[test]
    fn one_eye_read_shut_for_long_lets_the_other_move_the_gaze() {
        // The left eye read at 0.06 from sample 10 while the right reads 1.1 (as SteamOS can for hours), the eyes
        // looking over to the right from sample 100.
        let readings: Vec<EyeData> = (0..400)
            .map(|i| left_eye_off(i, sweep(i, 100), if i < 10 { [1.1; 2] } else { [0.06, 1.1] }))
            .collect();
        let expected = gaze_angles([0.4, 0.0, -1.0])[0];
        for independent_eyes in [false, true] {
            let settings = Settings { independent_eyes, ..settings() };
            let sent = run(&settings, &readings);
            let case = format!("independent {independent_eyes}");
            // Held through the first ONE_EYE_HOLD_MAX_S, as a wink...
            assert!(sent[20..90].iter().all(|sample| sample.gaze_held), "{case}");
            // ...then the right eye moves both, the left eye's own gaze left out.
            assert!(sent[105..].iter().all(|sample| !sample.gaze_held), "{case}");
            let half = if independent_eyes { VERGENCE_DEG / 2.0 / 45.0 } else { 0.0 };
            let wanted = [expected + half, 0.0, expected - half, 0.0, expected, 0.0];
            let gaze = sent.last().unwrap().gaze;
            for (value, wanted) in gaze.into_iter().zip(wanted) {
                assert!((value - wanted).abs() < 0.02, "{case}: {gaze:?}");
            }
        }
        // The same in --raw (where the gaze is never held, only said to be).
        let raw = run(&Settings { raw: true, ..settings() }, &readings);
        assert!(raw[20..90].iter().all(|sample| sample.gaze_held) && raw[105..].iter().all(|sample| !sample.gaze_held));
        // --gaze-hold-below 0 still holds nothing.
        let off = run(&Settings { gaze_hold_below: 0.0, ..settings() }, &readings);
        assert!(off.iter().all(|sample| !sample.gaze_held));
    }

    #[test]
    fn one_eye_read_shut_for_a_moment_still_holds_the_gaze() {
        // A 0.5 s wink of the left eye while the eyes look over to the right: held as it was, then let go.
        let readings: Vec<EyeData> = (0..150)
            .map(|i| left_eye_off(i, sweep(i, 60), if (50..95).contains(&i) { [0.06, 1.1] } else { [1.1; 2] }))
            .collect();
        let sent = run(&settings(), &readings);
        assert!(sent[51..95].iter().all(|sample| sample.gaze_held && sample.gaze == sent[50].gaze));
        assert!(sent[97..].iter().all(|sample| !sample.gaze_held));
    }

    #[test]
    fn both_eyes_read_shut_hold_the_gaze_however_long() {
        // Both eyes shut for 3 s, the gaze jumping about meanwhile.
        let readings: Vec<EyeData> = (0..400)
            .map(|i| left_eye_off(i, sweep(i, 60), if (50..320).contains(&i) { [0.06, 0.2] } else { [1.1; 2] }))
            .collect();
        let sent = run(&settings(), &readings);
        assert!(sent[51..320].iter().all(|sample| sample.gaze_held && sample.gaze == sent[50].gaze));
        assert!(sent[322..].iter().all(|sample| !sample.gaze_held));
    }

    #[test]
    fn the_one_eye_hold_starts_over_once_that_eye_opens_but_not_with_a_blink() {
        // The left eye read shut for 0.8 s, open for 0.1 s, and shut for 0.9 s again: held all along, since each
        // stretch is shorter than ONE_EYE_HOLD_MAX_S.
        let openness = |i: usize| if (50..122).contains(&i) || (131..212).contains(&i) { [0.06, 1.1] } else { [1.1; 2] };
        let readings: Vec<EyeData> = (0..260).map(|i| left_eye_off(i, sweep(i, 60), openness(i))).collect();
        let sent = run(&settings(), &readings);
        assert!(sent[133..212].iter().all(|sample| sample.gaze_held));
        assert!(sent[214..].iter().all(|sample| !sample.gaze_held));
        // Read shut for good: a blink (both eyes) holds the gaze as ever, but afterwards it is not held for another
        // ONE_EYE_HOLD_MAX_S.
        let openness = |i: usize| if (200..215).contains(&i) { [0.06, 0.2] } else { [0.06, 1.1] };
        let readings: Vec<EyeData> = (0..300).map(|i| left_eye_off(i, sweep(i, 100), openness(i))).collect();
        let sent = run(&settings(), &readings);
        assert!(sent[150..200].iter().all(|sample| !sample.gaze_held));
        assert!(sent[201..215].iter().all(|sample| sample.gaze_held));
        assert!(sent[217..].iter().all(|sample| !sample.gaze_held));
        // One sample read open (dropped by the despike stage) does not start it over either.
        let openness = |i: usize| if i == 200 { [1.1; 2] } else { [0.06, 1.1] };
        let readings: Vec<EyeData> = (0..300).map(|i| left_eye_off(i, sweep(i, 100), openness(i))).collect();
        let sent = run(&settings(), &readings);
        assert!(sent[150..].iter().all(|sample| !sample.gaze_held));
    }

    #[test]
    fn each_eye_may_have_its_own_sideways_fit() {
        let angles = [0.2, 0.1, -0.2, 0.1, 0.0, 0.1];
        let per_eye = Settings {
            gaze_offset_x: 0.01,
            gaze_gain_x: 2.0,
            gaze_offset_x_left: Some(0.1),
            gaze_gain_x_right: Some(0.5),
            ..settings()
        };
        let corrected = correct_gaze(angles, &per_eye);
        // Left: its own offset, the shared gain; right: the shared offset, its own gain; combined: shared.
        let expected = [0.2, 0.1, -0.105, 0.1, -0.02, 0.1];
        for (value, expected) in corrected.iter().zip(expected) {
            assert!((value - expected).abs() < 1e-6, "{corrected:?}");
        }
        // Unset per-eye values change nothing.
        let shared = Settings {
            gaze_offset_x: 0.01,
            gaze_gain_x: 2.0,
            ..settings()
        };
        assert_eq!(correct_gaze(angles, &shared)[0], (0.2 - 0.01) * 2.0);
    }

    #[test]
    fn looking_far_down_holds_the_sideways_gaze() {
        let settings = Settings {
            gaze_down_hold_x_deg: 28.0,
            ..settings()
        };
        let mut smoother = Smoother::new(&settings);
        let at = |down_deg: f32, x: f32| {
            let y = -down_deg / 45.0;
            [x, y, x + 0.1, y, x + 0.05, y]
        };
        let open = [true; 2];
        // Above the threshold nothing changes, and the x values are remembered.
        assert_eq!(smoother.hold_down_x(at(20.0, 0.1), open, &settings), at(20.0, 0.1));
        assert_eq!(smoother.hold_down_x(at(27.5, 0.1), open, &settings), at(27.5, 0.1));
        // Halfway into the fade, halfway to the held values; fully held 10° below the threshold.
        let half = smoother.hold_down_x(at(33.0, 0.5), open, &settings);
        assert!((half[0] - 0.3).abs() < 1e-5 && (half[2] - 0.4).abs() < 1e-5 && (half[4] - 0.35).abs() < 1e-5);
        let held = smoother.hold_down_x(at(42.0, 0.5), open, &settings);
        assert!((held[0] - 0.1).abs() < 1e-6 && (held[2] - 0.2).abs() < 1e-6 && (held[4] - 0.15).abs() < 1e-6);
        // The vertical gaze is left alone.
        assert_eq!([held[1], held[3], held[5]], [at(42.0, 0.5)[1]; 3]);
        // Starting out that low, straight ahead (as fitted, each eye's own) is held; after a reset too.
        smoother.reset();
        let fitted = Settings {
            gaze_offset_x: 0.02,
            gaze_offset_x_left: Some(0.012),
            gaze_offset_x_right: Some(0.049),
            ..settings.clone()
        };
        let start = smoother.hold_down_x(at(42.0, 0.5), open, &fitted);
        assert!((start[0] - 0.012).abs() < 1e-6 && (start[2] - 0.049).abs() < 1e-6 && (start[4] - 0.02).abs() < 1e-6);
        // 0 turns it off.
        let off = Settings {
            gaze_down_hold_x_deg: 0.0,
            ..settings.clone()
        };
        assert_eq!(smoother.hold_down_x(at(42.0, 0.5), open, &off), at(42.0, 0.5));
    }

    #[test]
    fn a_blink_before_looking_down_is_not_what_gets_held() {
        let settings = Settings {
            gaze_down_hold_x_deg: 24.0,
            ..settings()
        };
        let mut smoother = Smoother::new(&settings);
        let at = |down_deg: f32, x: f32| {
            let y = -down_deg / 45.0;
            [x, y, x + 0.1, y, x + 0.05, y]
        };
        // Looking 20° down at x 0.1, then a blink (or an unreliable sample) where x jumps to 0.6.
        smoother.hold_down_x(at(20.0, 0.1), [true; 2], &settings);
        smoother.hold_down_x(at(20.0, 0.6), [false; 2], &settings);
        // Only the right eye is trusted: only its x (and the combined one) is taken.
        smoother.hold_down_x(at(20.0, 0.2), [false, true], &settings);
        let held = smoother.hold_down_x(at(40.0, 0.9), [true; 2], &settings);
        assert!((held[0] - 0.1).abs() < 1e-6 && (held[2] - 0.3).abs() < 1e-6 && (held[4] - 0.25).abs() < 1e-6, "{held:?}");
        // Through the whole pipeline: a blink (openness below gaze_hold_below) at 20° down is not held.
        let down = |deg: f32| (deg.to_radians()).tan();
        let mut readings: Vec<EyeData> = (0..30).map(|i| reading(i, [0.0, -down(20.0)], [0.8; 2])).collect();
        readings.extend((30..34).map(|i| reading(i, [down(25.0), -down(20.0)], [0.2; 2])));
        readings.extend((34..60).map(|i| reading(i, [down(30.0), -down(40.0)], [0.8; 2])));
        // Fully held at 40° down: the x from before the blink (straight ahead), not the blink's 25°.
        let sent = run(&settings, &readings);
        let last = sent.last().unwrap();
        assert!(last.gaze[4].abs() < 0.02, "{:?}", last.gaze);
    }

    #[test]
    fn far_down_the_fitted_lid_does_not_flicker() {
        // A valid fit whose down reading is near its closed one.
        let settings = Settings {
            lid_fit_closed_left: Some(0.4),
            lid_fit_up_left: Some(0.95),
            lid_fit_open_left: Some(0.9),
            lid_fit_down_left: Some(0.5),
            ..settings()
        };
        let fit = settings.lid_fit()[0].unwrap();
        // 22° down the expected open reading is held at the down reading, 0.5, only 0.1 above closed; the range is
        // floored at half the straight-ahead one (0.25), so 0.05 of wobble moves the lid a fifth of the way.
        let vertical = -22.0 / 45.0;
        let step_lid = fitted_openness(0.5, vertical, &fit, &settings) - fitted_openness(0.45, vertical, &fit, &settings);
        let expected = 0.05 / 0.25 / (1.0 - LID_FIT_CLOSED_MARGIN) * (settings.lid_open - settings.lid_closed);
        assert!((step_lid - expected).abs() < 1e-5, "{step_lid} vs {expected}");
        // Straight ahead nothing changes: the range there is the whole one.
        let ahead = fitted_openness(0.9, 0.0, &fit, &settings);
        assert!((ahead - settings.lid_open).abs() < 1e-5);
    }

    #[test]
    fn widening_stays_reachable_wherever_the_eyes_look() {
        let generic = Settings {
            lid_fit_open_right: Some(0.8),
            lid_fit_up_right: Some(0.82),
            ..fitted()
        };
        for widen in [Widen::Low, Widen::Normal, Widen::High] {
            for base in [user_fit(widen), generic.clone()] {
                let settings = Settings { lid_widen: widen, ..base };
                let fit = settings.lid_fit()[1].unwrap();
                assert!(widen_room(&fit, widen));
                let (start, _) = widen_offsets(widen).unwrap();
                for vertical in [-1.0, -0.5, -LID_FIT_PITCH, -0.1, 0.0, 0.1, LID_FIT_PITCH, 0.5, 1.0] {
                    let lid = |raw: f32| lid_to_vrcft(fitted_lid(raw, vertical, &fit, &settings), &settings);
                    // Widening starts at most `start` above the straight-ahead reading, and is full by 1.000
                    let begins = open_reading(&fit, vertical) + start;
                    assert!(begins <= fit.open + start + 1e-6, "{widen:?} {vertical}");
                    assert!(lid(begins + 0.01) > 0.75, "{widen:?} {vertical}");
                    assert_eq!(lid(OPENNESS_CAP), 1.0, "{widen:?} {vertical}");
                }
            }
        }
    }

    /// Sent eyelids of unfitted eyes against the default lid marks (0.8 relaxed, 1.0 fully wide), open except for
    /// the listed changes.
    fn sent_lid_track(raw: bool, length: usize, changes: &[(usize, [f32; 2])]) -> Vec<[f32; 2]> {
        let settings = Settings { raw, ..settings() };
        run(&settings, &openness_track(length, changes)).iter().map(|sample| sample.lids).collect()
    }

    #[test]
    fn a_widen_shows_only_once_it_lasts() {
        let sustain = (WIDEN_SUSTAIN / f64::from(NOMINAL_DT)).round() as usize;
        let wide = |from: usize, to: usize| (from..to).map(|i| (i, [1.0; 2])).collect::<Vec<_>>();
        let relaxed = |lids: &[f32; 2]| lids.iter().all(|lid| *lid <= LID_RELAXED + 1e-6);
        // A 200 ms jump to 1.000 right before a blink, and a 170 ms one right after it: never above relaxed open
        let mut blink = wide(40, 58);
        blink.extend((58..70).map(|i| (i, [0.1; 2])));
        blink.extend(wide(70, 85));
        let sent = sent_lid_track(false, 120, &blink);
        assert!(sent.iter().all(relaxed), "{sent:?}");
        // Held wide: relaxed open until it has lasted WIDEN_SUSTAIN (a sample later for the despike), then wide, eased
        // in over WIDEN_SMOOTH_S (visibly so, VRCFT 0.85, within 16 samples)...
        let mut held = wide(40, 140);
        // ...on through a 45 ms dip back to relaxed open...
        held.retain(|(i, _)| !(100..104).contains(i));
        let sent = sent_lid_track(false, 160, &held);
        assert!(sent[..40 + sustain].iter().all(relaxed), "{:?}", &sent[..40 + sustain]);
        assert!(sent[40 + sustain + 16].iter().all(|lid| *lid > 0.85), "{:?}", sent[40 + sustain + 16]);
        assert!(sent[40 + sustain + 34].iter().all(|lid| *lid > 0.95), "{:?}", sent[40 + sustain + 34]);
        // (the sustain goes on, so it is widened again at once; the easing starts over from relaxed open, as after any
        // dip to it, and is visibly widened again within 0.1 s)
        let widened = |lids: &[f32; 2], above: f32| lids.iter().all(|lid| *lid > above);
        assert!(sent[106..140].iter().all(|lids| widened(lids, LID_RELAXED + 0.01)), "{:?}", &sent[100..140]);
        assert!(sent[115..140].iter().all(|lids| widened(lids, 0.85)), "{:?}", &sent[100..140]);
        assert!(sent[122..140].iter().all(|lids| widened(lids, 0.9)), "{:?}", &sent[100..140]);
        // ...and starting over after a blink
        let mut again = wide(40, 100);
        again.extend((100..110).map(|i| (i, [0.1; 2])));
        again.extend(wide(110, 130));
        let sent = sent_lid_track(false, 150, &again);
        assert!(sent[90].iter().all(|lid| *lid > 0.95), "{:?}", sent[90]);
        assert!(sent[110..].iter().all(relaxed), "{:?}", &sent[110..]);
        // With smoothing off, the same: once it has lasted (no despike: a sample earlier), then wide at once (no filter)
        let raw = sent_lid_track(true, 60, &wide(5, 60));
        assert!(raw[..5 + sustain - 1].iter().all(relaxed), "{:?}", &raw[..5 + sustain]);
        assert_eq!(raw[5 + sustain + 1], [1.0; 2]);
    }

    #[test]
    fn a_send_error_is_logged_once_and_never_stops_the_process() {
        let addr: SocketAddr = "192.0.2.1:9000".parse().unwrap();
        let mut health = SendHealth::default();
        let unreachable = || Err(io::Error::from(io::ErrorKind::NetworkUnreachable));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(health.record(at(0), addr, &Ok(20)), None);
        // Wi-Fi not up yet: one line when it starts failing, then nothing while it keeps failing...
        let line = health.record(at(10), addr, &unreachable()).unwrap();
        assert!(line.starts_with("Sending OSC to 192.0.2.1:9000 failed (") && line.ends_with("retrying with every sample"), "{line}");
        assert_eq!(health.record(at(20), addr, &unreachable()), None);
        // ..."refused" (nothing listening) is neither a failure nor a recovery...
        assert_eq!(health.record(at(30), addr, &Err(io::Error::from(io::ErrorKind::ConnectionRefused))), None);
        // ...and one line when it works again.
        assert_eq!(health.record(at(40), addr, &Ok(20)).as_deref(), Some("Sending OSC to 192.0.2.1:9000 works again"));
        assert_eq!(health.record(at(50), addr, &Ok(20)), None);
        // A flapping link: within 5 s of that pair nothing more is logged, however often it flips...
        for i in 0..50 {
            assert_eq!(health.record(at(100 + i * 20), addr, &unreachable()), None);
            assert_eq!(health.record(at(110 + i * 20), addr, &Ok(20)), None);
        }
        // ...then a failure that lasts is logged, with how many changes were not...
        let line = health.record(at(5100), addr, &Err(io::Error::from(io::ErrorKind::HostUnreachable))).unwrap();
        assert!(line.ends_with("(100 more changes in the last few seconds not logged)"), "{line}");
        // ...and so is its end.
        assert!(health.record(at(5200), addr, &Ok(20)).is_some());
        // A failure that began quietly is logged once the 5 s are over, if it still lasts
        assert_eq!(health.record(at(5300), addr, &unreachable()), None);
        assert!(health.record(at(10200), addr, &unreachable()).is_some());

        // A real send to a port nothing listens on: never an error, however often.
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port });
        output.refresh();
        assert_eq!(output.addr().map(|addr| addr.port()), Some(port));
        for _ in 0..5 {
            assert!(output.send("/avatar/parameters/FT/v2/EyeLeftX", &[OscType::Float(0.1)]).is_ok());
        }
        // A target that can't be looked up just waits (no socket, no error).
        let mut nowhere = Output::new(Target::Fixed { host: "no-such-host.invalid".into(), port: 9000 });
        nowhere.refresh();
        assert!(nowhere.addr().is_none());
        assert!(nowhere.send("/x", &[OscType::Bool(true)]).is_ok());
    }

    #[test]
    fn a_new_source_address_reconnects_and_no_route_keeps_the_socket() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let unreachable = || Err(io::Error::from(io::ErrorKind::NetworkUnreachable));
        // Wi-Fi to the Steam Link adapter: reconnect from the new address
        assert_eq!(moved_source(ip("192.168.1.23"), &Ok(ip("10.35.78.1"))), Some(ip("10.35.78.1")));
        // Same route, or none (the network is switching): keep the socket
        assert_eq!(moved_source(ip("192.168.1.23"), &Ok(ip("192.168.1.23"))), None);
        assert_eq!(moved_source(ip("192.168.1.23"), &unreachable()), None);
        assert_eq!(moved_source(ip("192.168.1.23"), &Ok(ip("0.0.0.0"))), None);
        assert_eq!(moved_source(ip("fe80::1"), &Ok(ip("fd00::2"))), Some(ip("fd00::2")));

        // The real route to the loopback starts from the loopback
        assert_eq!(route_source("127.0.0.1:9".parse().unwrap()).unwrap(), ip("127.0.0.1"));

        // Sending starting to fail or working again asks for a check at once; failing on, "refused" and drops don't
        let addr: SocketAddr = "192.0.2.1:9000".parse().unwrap();
        let mut output = Output::new(Target::Fixed { host: "192.0.2.1".into(), port: 9000 });
        let t0 = Instant::now();
        let error = |kind| Err(io::Error::from(kind));
        output.note(t0, addr, &Ok(20));
        output.note(t0, addr, &error(io::ErrorKind::ConnectionRefused));
        output.note(t0, addr, &error(io::ErrorKind::WouldBlock));
        assert!(!output.route_check_due);
        output.note(t0, addr, &error(io::ErrorKind::NetworkUnreachable));
        assert!(output.route_check_due);
        output.route_check_due = false;
        output.note(t0, addr, &error(io::ErrorKind::NetworkUnreachable));
        output.note(t0, addr, &error(io::ErrorKind::HostUnreachable));
        assert!(!output.route_check_due);
        output.note(t0, addr, &Ok(20));
        assert!(output.route_check_due);
    }

    // Linux routes all of 127/8 to the loopback, so a socket sending from 127.0.0.2 stands in for one left on an old
    // network's address.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_settled_fixed_target_follows_a_new_source_address_without_another_look_up() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let addr = listener.local_addr().unwrap();
        let loopback = |last: u8| IpAddr::from([127, 0, 0, last]);
        let local = |output: &Output| output.socket.as_ref().unwrap().0.local_addr().unwrap().ip();
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port: addr.port() });
        output.refresh();
        let resolved = output.last_resolve;
        assert!(resolved.is_some() && output.addr() == Some(addr));
        // The route is unchanged: the same socket stays. Asked for within ROUTE_CHECK_MIN of the last check, the check
        // waits
        output.route_check_due = true;
        output.refresh();
        assert_eq!(local(&output), loopback(1));
        assert!(output.route_check_due);

        let stale = UdpSocket::bind("127.0.0.2:0").unwrap();
        stale.connect(addr).unwrap();
        output.socket = Some((stale, addr));
        output.health.failing = Some("stale".into());
        // Not due yet: nothing happens
        output.refresh();
        assert_eq!(local(&output), loopback(2));
        // Due (RESOLVE_INTERVAL later, or a send failed): a new socket from the route's address, health starts over,
        // and the fixed host is not looked up again
        output.last_route_check = Some(Instant::now() - RESOLVE_INTERVAL);
        output.refresh();
        assert_eq!(local(&output), loopback(1));
        assert_eq!(output.addr(), Some(addr));
        assert_eq!(output.health.failing, None);
        assert_eq!(output.last_resolve, resolved);
        assert!(output.send("/x", &[OscType::Bool(true)]).is_ok());
        let mut buf = [0u8; 64];
        let (_, from) = listener.recv_from(&mut buf).unwrap();
        assert_eq!(from.ip(), loopback(1));
    }

    #[test]
    fn sending_never_blocks_and_a_full_buffer_drops_quietly() {
        // The socket never blocks
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let socket = connect(listener.local_addr().unwrap()).unwrap();
        let flags = unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&socket), libc::F_GETFL) };
        assert_ne!(flags & libc::O_NONBLOCK, 0);

        // A datagram the network can't take at once is dropped and counted: one line, then at most one a minute with
        // how many since, and never "sending failed"
        let addr: SocketAddr = "192.0.2.1:9000".parse().unwrap();
        let mut output = Output::new(Target::Fixed { host: "192.0.2.1".into(), port: 9000 });
        let full = || Err(io::Error::from(io::ErrorKind::WouldBlock));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let line = output.note(at(0), addr, &full()).unwrap();
        assert_eq!(
            line,
            "Dropped 1 datagram to 192.0.2.1:9000 over 0 s: the network was too busy to take it at once \
             (said at most once a minute)"
        );
        for i in 1..=200 {
            assert_eq!(output.note(at(i * 100), addr, &full()), None);
        }
        assert_eq!(output.drops.per_second(at(20_000)), 10.0);
        assert_eq!(output.health.failing, None);
        // Sending works in between: nothing to say
        assert_eq!(output.note(at(20_050), addr, &Ok(20)), None);
        let line = output.note(at(60_000), addr, &full()).unwrap();
        assert!(line.starts_with("Dropped 201 datagrams to 192.0.2.1:9000 over 60 s: "), "{line}");
        assert_eq!(output.note(at(60_100), addr, &full()), None);
        assert_eq!(output.drops.per_second(at(70_000)), 0.0);
        // A real failure is still one
        assert!(output.note(at(70_000), addr, &Err(io::Error::from(io::ErrorKind::NetworkUnreachable))).is_some());
    }

    #[test]
    fn the_rate_counts_the_last_second() {
        let now = Instant::now();
        let times: VecDeque<Instant> = [now - Duration::from_millis(1500), now - Duration::from_millis(900), now]
            .into_iter()
            .collect();
        assert_eq!(per_second(&times), 2.0);
        assert_eq!(per_second(&VecDeque::new()), 0.0);
    }

    #[test]
    fn lost_tracking_says_why() {
        assert_eq!(lost_reason(&Next::Stopped), "eye server not producing");
        assert_eq!(lost_reason(&Next::Waiting), "no new samples for 1 s");
        let unreadable = EyeData {
            sample_time: f64::NAN,
            ..EyeData::default()
        };
        assert_eq!(lost_reason(&Next::Sample(unreadable)), "unreadable sample");
    }

    #[test]
    fn deadzone_ignores_small_moves_and_follows_large_ones() {
        let mut deadzone = Deadzone::new(0.03);
        assert_eq!(deadzone.apply(0.10), 0.10);
        assert_eq!(deadzone.apply(0.12), 0.10);
        assert_eq!(deadzone.apply(0.08), 0.10);
        assert!((deadzone.apply(0.30) - 0.27).abs() < 1e-6);
        assert!((deadzone.apply(0.29) - 0.27).abs() < 1e-6);
    }

    #[test]
    fn one_euro_damps_noise() {
        let mut filter = OneEuro::new(0.4, 0.8, 0.5);
        let mut last = 0.0;
        for i in 0..90 {
            let noise = if i % 2 == 0 { 0.02 } else { -0.02 };
            last = filter.filter(noise, NOMINAL_DT);
        }
        assert!(last.abs() < 0.005, "{last}");
    }

    #[test]
    fn smoother_keeps_filter_state_between_samples() {
        let mut smoother = Smoother::new(&Settings {
            gaze_deadzone: 0.0,
            ..settings()
        });
        let mut lids = [0.75; 2];
        let mut gaze = [0.0; 6];
        apply(&mut smoother, 0.0, &mut gaze, &mut lids, false);
        let mut jumped = [0.5; 6];
        apply(&mut smoother, NOMINAL_DT as f64, &mut jumped, &mut lids, false);
        assert!(jumped[0] < 0.5, "a filtered step must not pass through untouched: {}", jumped[0]);
    }

    #[test]
    fn gaze_is_held_while_eyes_are_shut() {
        let mut smoother = Smoother::new(&settings());
        let mut lids = [0.75; 2];
        let mut gaze = [0.2; 6];
        apply(&mut smoother, 0.0, &mut gaze, &mut lids, false);
        let before = gaze;
        let mut jumped = [-0.4; 6];
        apply(&mut smoother, NOMINAL_DT as f64, &mut jumped, &mut lids, true);
        assert_eq!(jumped, before);
    }

    #[test]
    fn proc_net_addresses_decode_in_host_byte_order() {
        assert_eq!(parse_proc_ip("1A4E230A"), Some(IpAddr::V4(Ipv4Addr::new(10, 35, 78, 26))));
        assert_eq!(
            parse_proc_ip("0000000000000000FFFF00001A4E230A"),
            Some(IpAddr::V4(Ipv4Addr::new(10, 35, 78, 26)))
        );
        assert_eq!(parse_proc_ip("xyz"), None);
    }

    #[test]
    fn steam_link_peer_is_the_connected_socket_of_vrlink() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops\n\
            \x20 10: 014E230A:28A0 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 111 2 0 0\n\
            \x20 11: 0100007F:28A0 0100007F:1F90 01 00000000:00000000 00:00000000 00000000  1000        0 222 2 0 0\n\
            \x20 12: 014E230A:28A0 1A4E230A:28A0 01 00000000:00000000 00:00000000 00000000  1000        0 333 2 0 0\n";
        let inodes: HashSet<u64> = [111, 222, 333].into();
        assert_eq!(
            connected_udp_peer(table, &inodes),
            Some(IpAddr::V4(Ipv4Addr::new(10, 35, 78, 26)))
        );
        assert_eq!(connected_udp_peer(table, &[111, 222].into()), None);
    }

    fn wobble(i: usize) -> f32 {
        [-0.02, 0.0, 0.02][i % 3]
    }

    #[test]
    fn lid_calibration_learns_each_eyes_relaxed_openness() {
        let mut calibration = LidCalibration::load(None, 0.80);
        for i in 0..90 * 30 {
            calibration.observe([0.82 + wobble(i), 0.78 + wobble(i)]);
        }
        let [left, right] = calibration.relaxed;
        assert!((left - 0.82).abs() < 0.01 && (right - 0.78).abs() < 0.01, "{left} {right}");
        let [scale_left, scale_right] = calibration.scales(0.80);
        assert!((0.82 * scale_left - 0.78 * scale_right).abs() < 0.01);
    }

    #[test]
    fn lid_calibration_shrugs_off_a_minute_of_squinting() {
        let mut calibration = LidCalibration::load(None, 0.80);
        for i in 0..90 * 600 {
            calibration.observe([0.82 + wobble(i); 2]);
        }
        for _ in 0..90 * 60 {
            calibration.observe([0.70, 0.55]);
        }
        let [left, right] = calibration.relaxed;
        // A light squint counts toward the estimate but barely moves it; a deep one is ignored.
        assert!((left - 0.82).abs() < 0.02, "{left}");
        assert!((right - 0.82).abs() < 0.01, "{right}");
    }

    #[test]
    fn lid_calibration_does_not_ratchet_up_on_widely_spread_readings() {
        let mut calibration = LidCalibration::load(None, 0.80);
        let spread = [0.63, 0.70, 0.76, 0.82, 0.87, 0.93, 0.97];
        for i in 0..90 * 120 {
            calibration.observe([spread[i % spread.len()]; 2]);
        }
        assert!((calibration.relaxed[0] - 0.82).abs() < 0.01, "{}", calibration.relaxed[0]);
    }

    #[test]
    fn without_the_pupil_source_the_glints_and_the_slip_shift_change_nothing_sent() {
        // The same samples, eye-camera frames and maps through "valve" and "eyeball": once as before (no glint points,
        // no shift), once with eyecam-rec's glint points in every frame and a slip shift on the pupil's place (as with
        // a glint-pair correction learnt): every FrameEyeOSC packet and OSC message the same, byte for byte
        let c = eyeball::tests::camera();
        let map = pupil::EyeMap { input_center: [0.0; 2], yaw: [0.0, 1.0, 0.0], pitch: [0.0, 0.0, 1.0], center: [0.0; 2], quad: [[0.0; 3]; 2], bounds: None };
        let run_with = |source: config::GazeSource, glints: bool, calibrated: bool| {
            let settings = Settings { gaze_source: source, ..settings() };
            let mut smoother = Smoother::new(&settings);
            if calibrated {
                smoother.eyeball.set_calibration(Some(eyeball::Calibration { eyes: [c.clone(), c.clone()] }));
            }
            smoother.eyeball.maps = Some([map, map]);
            if glints {
                smoother.eyeball.shift = [[5.0, -2.0], [-3.0, 7.0]];
            }
            let mut live = tests::camera(0.75, 0.0);
            let mut out = Vec::new();
            for k in 0..400usize {
                let yaw = 8.0 * ((k / 60) % 3) as f64 - 8.0;
                let (slip, shape) = eyeball::tests::live_frame(&c, 1_000_000_000 + k as u64 * 11_111_111, yaw);
                live.slip = [Some(slip); 2];
                live.shape = [Some(shape); 2];
                live.frame_ns = [slip.time_ns; 2];
                if glints {
                    let mut points = eyecam_live::CamPoints { time_ns: slip.time_ns, r_used: 30.0, pupil_vis: 1.0, count: 2, ..Default::default() };
                    points.points[0] = [200.0, 190.0, 12.0];
                    points.points[1] = [200.0, 204.0, 11.0];
                    live.points = [Some(points); 2];
                }
                let data = reading(k, [(yaw / 45.0) as f32, 0.0], [0.8; 2]);
                let sample = process(&settings, &mut smoother, [1.0; 2], &data, Some(&live));
                out.push((feo_packet(&sample, 1, k as u32, 0), format!("{:?}", osc_messages(&settings, &sample))));
            }
            (out, smoother.eyeball.frames)
        };
        let run = |source, glints| run_with(source, glints, true).0;
        for source in [config::GazeSource::Valve, config::GazeSource::Eyeball] {
            let before = run(source, false);
            assert_eq!(before, run(source, true), "{source:?}");
        }
        // "valve" with the cameras' calibration runs the eyeball filters (for the eye fit's camera maps and the check),
        // and sends exactly what it sends without them, where they don't run
        let (with, frames) = run_with(config::GazeSource::Valve, true, true);
        let (without, none) = run_with(config::GazeSource::Valve, true, false);
        assert!(frames == [400, 400] && none == [0, 0], "{frames:?} {none:?}");
        assert_eq!(with, without);
        // (and the eyeball source did use its map here: not the same as Valve's)
        assert_ne!(run(config::GazeSource::Eyeball, false), run(config::GazeSource::Valve, false));
    }

    #[test]
    fn the_eyeball_source_tries_its_calibration_again_while_it_cannot_be_read() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-eyeball-setup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("eyetracking.json");
        let eyeball = Settings { gaze_source: config::GazeSource::Eyeball, ..settings() };
        let mut setup = EyeballSetup::new(path.clone(), Some(dir.join("eyeball_map"))).read_only();
        let mut smoother = Smoother::new(&eyeball);
        // Tried whatever the source (the eye fits make the camera maps with "valve" too): the file not there (yet):
        // said once, with the maps' lines; not tried again within the minute, nor said again when the source changes
        let lines = setup.prepare(&settings(), &mut smoother);
        assert!(lines[0].contains("no eye-camera calibration") && lines[0].contains("tried again every 60 s"), "{lines:?}");
        assert!(lines[0].contains("the eye fits make no eye-camera maps"), "{lines:?}");
        assert!(lines[1].starts_with("Eyeball map: none yet"), "{lines:?}");
        assert!(lines[2].starts_with("Eyeball map (pupil): none yet"), "{lines:?}");
        assert!(setup.prepare(&eyeball, &mut smoother).is_empty());
        assert!(!smoother.eyeball.has_calibration());
        fs::write(&path, eyeball::tests::calibration_json()).unwrap();
        assert!(setup.prepare(&eyeball, &mut smoother).is_empty());
        assert!(!smoother.eyeball.has_calibration());
        // A minute later: read, and said
        setup.calibration_tried = Some(Instant::now() - EyeballSetup::CALIBRATION_RETRY);
        let lines = setup.prepare(&eyeball, &mut smoother);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("Eyeball source: eye-camera calibration read from"), "{lines:?}");
        assert!(smoother.eyeball.has_calibration());
        // Then never again
        setup.calibration_tried = Some(Instant::now() - EyeballSetup::CALIBRATION_RETRY);
        assert!(setup.prepare(&eyeball, &mut smoother).is_empty());
        // A capture says where each eye's centre stood
        let lines = setup.capture_done("center", [None; 2], [Some(0); 2], [None; 2], &mut smoother);
        assert_eq!(lines[0], "Eyeball centre: L not started; R not started");
        assert!(lines[1].starts_with("Eyeball map: neither eye counted at the center dot"), "{lines:?}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_whole_fit_makes_both_maps_and_the_pupil_source_takes_its_own_with_the_slip_lines() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-both-maps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(eyeball_map::FILE_NAME);
        let pupil_path = eyeball_map::path_for(&path, config::EyeballInput::Pupil);
        let eyeball = Settings { gaze_source: config::GazeSource::Eyeball, ..settings() };
        // (gaze_source "pupil" as config.rs reads it)
        let pupil = Settings { eyeball_input: config::EyeballInput::Pupil, pupil_source: true, ..eyeball.clone() };
        let mut setup = EyeballSetup::new(dir.join("eyetracking.json"), Some(path.clone()));
        let mut smoother = Smoother::new(&eyeball);
        setup.prepare(&eyeball, &mut smoother);
        // A whole fit: the filter's angles and the pupil's places (another made-up eye) at each dot
        let medians = |name: &str, scale: f64| {
            let (_, yaw, pitch) = eyeball_map::DOTS.iter().find(|(n, ..)| *n == name).unwrap();
            [0, 1].map(|eye| {
                let [y, p] = eyeball_map::eye_direction(*yaw, *pitch, eye);
                Some(([(scale * y) as f32, (scale * p) as f32], 120))
            })
        };
        let lines = setup.capture_started("center");
        assert!(lines.is_some_and(|line| line.contains("re-zeroed")));
        for (name, ..) in &eyeball_map::DOTS[..eyeball_map::FIVE] {
            setup.capture_done(name, medians(name, 0.8), [Some(0); 2], medians(name, 0.6), &mut smoother);
        }
        let lines = setup.capture_done(eyeball_map::END_TARGET, [None; 2], [Some(0); 2], [None; 2], &mut smoother);
        // Both maps, each in its own file; no glints here, so no glint-pair calibration (said), and the slip lines
        // (base and correction 0) kept with the pupil map
        assert!(path.exists() && pupil_path.exists(), "{lines:?}");
        assert!(lines.iter().any(|line| line.starts_with("(pupil) ")), "{lines:?}");
        assert!(lines.iter().any(|line| line.contains("no glint-pair calibration for the left eye")), "{lines:?}");
        let text = fs::read_to_string(&pupil_path).unwrap();
        assert!(text.contains("slip_shift_left=0 0 0 0") && text.contains("slip_shift_right=0 0 0 0"), "{text}");
        let filter_maps = setup.maps_for(config::EyeballInput::Filter).unwrap();
        let pupil_maps = setup.maps_for(config::EyeballInput::Pupil).unwrap();
        assert_ne!(filter_maps, pupil_maps);
        assert_eq!(smoother.eyeball.maps, Some(filter_maps));
        // gaze_source "pupil": its own maps in use, and glints wanted
        setup.prepare(&pupil, &mut smoother);
        assert_eq!(smoother.eyeball.maps, Some(pupil_maps));
        assert_eq!(smoother.eyeball.input(), config::EyeballInput::Pupil);
        assert!(setup.glints_wanted(&pupil, false, true) && !setup.glints_wanted(&eyeball, false, true));
        // While capturing with the eye cameras, whatever the source (the fit makes the pupil map and its glint
        // calibration); without them, not
        assert!(setup.glints_wanted(&settings(), true, true) && setup.glints_wanted(&eyeball, true, true));
        assert!(!setup.glints_wanted(&settings(), true, false));
        // A new start reads both back (the slip lines too)
        let mut again = EyeballSetup::new(dir.join("eyetracking.json"), Some(path.clone()));
        let mut fresh = Smoother::new(&pupil);
        again.prepare(&pupil, &mut fresh);
        assert_eq!(fresh.eyeball.maps, Some(pupil_maps));
        assert_eq!(again.pupil_store.as_ref().unwrap().extra(), setup.glint.file_text());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guest_test_leaves_the_owners_slip_correction_and_its_file_alone() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-guest-slip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(eyeball_map::FILE_NAME);
        let pupil_path = eyeball_map::path_for(&path, config::EyeballInput::Pupil);
        let eyeball = Settings { gaze_source: config::GazeSource::Eyeball, ..settings() };
        // The owner's whole fit (both maps and the pupil map's file), then a glint-pair calibration of their eyes
        let mut setup = EyeballSetup::new(dir.join("eyetracking.json"), Some(path.clone()));
        let mut smoother = Smoother::new(&eyeball);
        setup.prepare(&eyeball, &mut smoother);
        let medians = |name: &str| {
            let (_, yaw, pitch) = eyeball_map::DOTS.iter().find(|(n, ..)| *n == name).unwrap();
            [0, 1].map(|eye| {
                let [y, p] = eyeball_map::eye_direction(*yaw, *pitch, eye);
                Some(([(0.8 * y) as f32, (0.8 * p) as f32], 120))
            })
        };
        setup.capture_started("center");
        for (name, ..) in &eyeball_map::DOTS[..eyeball_map::FIVE] {
            setup.capture_done(name, medians(name), [Some(0); 2], medians(name), &mut smoother);
        }
        setup.capture_done(eyeball_map::END_TARGET, [None; 2], [Some(0); 2], [None; 2], &mut smoother);
        let cal = "0.5 13 200 180 205 175 0.5 0 0 0.5 1000";
        let calibrated = || glint_pair::GlintPair::from_file(&format!("slip_cal_left={cal}\nslip_cal_right={cal}\n"));
        // Eyes looking around a ring of places 15-25 px apart (0.3 s each) with the headset slipped 10 px sideways,
        // their glint pair where the calibration puts it
        let live = |k: usize| {
            let places = [[0.0, 0.0], [20.0, 0.0], [0.0, 15.0], [-20.0, 0.0], [0.0, -15.0], [15.0, 12.0], [-15.0, -12.0]];
            let pl = places[(k / 27) % places.len()];
            let (p, s) = ([200.0 + pl[0], 180.0 + pl[1]], [10.0, 0.0]);
            let mid = [205.0 + 0.5 * pl[0] + s[0], 175.0 + 0.5 * pl[1] + s[1]];
            let time_ns = 1_000_000_000 + k as u64 * 11_111_111;
            let slip = eyecam_live::CamSlip {
                time_ns,
                pupil: Some([(p[0] + s[0]) as f32, (p[1] + s[1]) as f32]),
                tracked: true,
                template: Some((1, 1)),
                offset: [0.0; 2],
                matches: 4,
                since_good: 0,
                glints: 2,
            };
            let mut points = eyecam_live::CamPoints { time_ns, r_used: 50.0, pupil_vis: 1.0, count: 2, ..Default::default() };
            points.points[0] = [(mid[0] - 0.25) as f32, (mid[1] - 6.5) as f32, 8.0];
            points.points[1] = [(mid[0] + 0.25) as f32, (mid[1] + 6.5) as f32, 6.0];
            Live { slip: [Some(slip); 2], points: [Some(points); 2], ..tests::camera(0.75, 0.0) }
        };
        let run = |setup: &mut EyeballSetup, held: bool| -> Vec<String> {
            (0..2700).flat_map(|k| setup.glint_sample(Some(&live(k)), false, held, k as f64 / 90.0)).collect()
        };
        // A guest wears it (their eyes read as a 10 px slip) for 30 s: no frame taken, no step, the file as it was
        setup.glint = calibrated();
        let before = fs::read_to_string(&pupil_path).unwrap();
        let lines = run(&mut setup, true);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(setup.glint.correction(), [[0.0; 2]; 2]);
        assert_eq!(setup.glint.frames, [0; 2]);
        assert_eq!(fs::read_to_string(&pupil_path).unwrap(), before);
        // The same frames without the hold step the correction and save it with the pupil map
        let lines = run(&mut setup, false);
        assert!(lines.iter().any(|line| line.contains("the headset moved")), "{lines:?}");
        assert!((setup.glint.correction()[0][0] - 10.0).abs() < 0.5, "{:?}", setup.glint.correction());
        assert_ne!(fs::read_to_string(&pupil_path).unwrap(), before);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_re_center_the_pupil_map_refuses_takes_nothing_up_and_a_slip_still_steps() {
        let eyeball = Settings { gaze_source: config::GazeSource::Eyeball, ..settings() };
        let medians = |name: &str, add: f32| {
            let (_, yaw, pitch) = eyeball_map::DOTS.iter().find(|(n, ..)| *n == name).unwrap();
            [0, 1].map(|eye| {
                let [y, p] = eyeball_map::eye_direction(*yaw, *pitch, eye);
                Some(([(0.8 * y) as f32 + add, (0.8 * p) as f32], 120))
            })
        };
        // The pupil at PM looking about, its glint pair where the calibration puts it, the headset slipped 10 px
        let live = |k: usize| {
            let places = [[0.0, 0.0], [20.0, 0.0], [0.0, 15.0], [-20.0, 0.0], [0.0, -15.0], [15.0, 12.0], [-15.0, -12.0]];
            let pl = places[(k / 27) % places.len()];
            let (p, s) = ([200.0 + pl[0], 180.0 + pl[1]], [10.0, 0.0]);
            let mid = [205.0 + 0.5 * pl[0] + s[0], 175.0 + 0.5 * pl[1] + s[1]];
            let time_ns = 1_000_000_000 + k as u64 * 11_111_111;
            let slip = eyecam_live::CamSlip {
                time_ns,
                pupil: Some([(p[0] + s[0]) as f32, (p[1] + s[1]) as f32]),
                tracked: true,
                template: Some((1, 1)),
                offset: [0.0; 2],
                matches: 4,
                since_good: 0,
                glints: 2,
            };
            let mut points = eyecam_live::CamPoints { time_ns, r_used: 50.0, pupil_vis: 1.0, count: 2, ..Default::default() };
            points.points[0] = [(mid[0] - 0.25) as f32, (mid[1] - 6.5) as f32, 8.0];
            points.points[1] = [(mid[0] + 0.25) as f32, (mid[1] + 6.5) as f32, 6.0];
            Live { slip: [Some(slip); 2], points: [Some(points); 2], ..tests::camera(0.75, 0.0) }
        };
        let cal = "0.5 13 200 180 205 175 0.5 0 0 0.5 1000";
        // (far) the pupils 30 deg off at the centre dot: refused, the centre kept; (near) 2 deg: taken
        for far in [true, false] {
            let dir = std::env::temp_dir().join(format!("frameeyeosc-refused-{far}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let mut setup = EyeballSetup::new(dir.join("eyetracking.json"), Some(dir.join(eyeball_map::FILE_NAME)));
            let mut smoother = Smoother::new(&eyeball);
            setup.prepare(&eyeball, &mut smoother);
            setup.capture_started("center");
            for (name, ..) in &eyeball_map::DOTS[..eyeball_map::FIVE] {
                setup.capture_done(name, medians(name, 0.0), [Some(0); 2], medians(name, 0.0), &mut smoother);
            }
            setup.capture_done(eyeball_map::END_TARGET, [None; 2], [Some(0); 2], [None; 2], &mut smoother);
            setup.glint = glint_pair::GlintPair::from_file(&format!("slip_cal_left={cal}\nslip_cal_right={cal}\n"));
            // The re-center, 1 s of counted samples, then 50 s of looking about
            assert!(setup.capture_started("center").is_some());
            for k in 0..90 {
                setup.glint_sample(Some(&live(k)), true, false, k as f64 / 90.0);
            }
            let center = eyeball_map::DOTS[0].0;
            let pupils = medians(center, if far { 30.0 } else { 2.0 });
            let said = setup.capture_done(center, medians(center, 0.0), [Some(0); 2], pupils, &mut smoother);
            let refused = said.iter().any(|line| line.contains("(pupil) Eyeball map (pupil): centre kept"));
            assert_eq!(refused, far, "{said:?}");
            assert_eq!(setup.pupil_store.as_ref().unwrap().centre_taken(), [!far; 2]);
            let lines: Vec<String> =
                (90..(51 * 90)).flat_map(|k| setup.glint_sample(Some(&live(k)), false, false, k as f64 / 90.0)).collect();
            let stepped = lines.iter().any(|line| line.contains("the headset moved"));
            let taken_up = lines.iter().any(|line| line.contains("taken up without moving the gaze"));
            assert_eq!((stepped, taken_up), (far, !far), "far {far}: {lines:?}");
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_re_centers_set_ends_by_the_samples_time_when_no_camera_frames_come() {
        // gaze_source "valve" with the cameras: a re-center starts a set (glints wanted), then the headset is taken
        // off; the eye server's samples go on (no eye-camera values), and the set ends SET_IDLE_S after the capture
        let valve = settings();
        let mut setup = EyeballSetup::new(PathBuf::from("/nonexistent"), None);
        setup.glint_sample(None, false, false, 100.0);
        assert!(setup.capture_started("center").is_some());
        for k in 0..90 {
            assert!(setup.glint_sample(None, true, false, 100.0 + k as f64 / 90.0).is_empty());
        }
        setup.glint.centre_done([true; 2]);
        let mut lines = Vec::new();
        let mut ended = None;
        for k in 0..(30 * 90) {
            let t = 101.0 + k as f64 / 90.0;
            lines.extend(setup.glint_sample(None, false, false, t));
            if ended.is_none() && !setup.glint.in_set() {
                ended = Some(t);
            }
        }
        let ended = ended.expect("the set ended");
        assert!(ended > 100.5 + glint_pair::SET_IDLE_S && ended < 101.5 + glint_pair::SET_IDLE_S, "{ended}");
        assert!(lines.len() == 1 && lines[0].contains("the re-center's set ended"), "{lines:?}");
        assert!(!setup.glints_wanted(&valve, false, true));
        // A guest's samples count for nothing, so they end it the same way
        setup.capture_started("center");
        for k in 0..(30 * 90) {
            setup.glint_sample(None, true, true, 200.0 + k as f64 / 90.0);
        }
        assert!(!setup.glint.in_set());
    }

    #[test]
    fn a_re_centers_set_ends_by_the_clock_when_no_samples_come_either() {
        // gaze_source "valve" with the cameras: a re-center, then the headset taken off, which stops the eye tracker's
        // samples with the eye-camera frames: only the clock (looked at with the status file's pace) ends the set
        let valve = settings();
        let mut setup = EyeballSetup::new(PathBuf::from("/nonexistent"), None);
        assert!(setup.capture_started("center").is_some());
        for k in 0..90 {
            setup.glint_sample(None, true, false, 100.0 + k as f64 / 90.0);
        }
        setup.glint.centre_done([true; 2]);
        let start = Instant::now();
        assert!(setup.glints_wanted(&valve, false, true));
        assert_eq!(setup.end_idle_set_by_clock(start + Duration::from_secs(10)), None);
        assert!(setup.glint.in_set());
        let line = setup.end_idle_set_by_clock(start + Duration::from_secs(16)).expect("the set ended");
        assert!(line.contains("no eye samples"), "{line}");
        assert!(!setup.glint.in_set() && !setup.glints_wanted(&valve, false, true));
        // A set that no sample saw at all: timed from the first look at it
        setup.capture_started("center");
        let later = start + Duration::from_secs(100);
        assert_eq!(setup.end_idle_set_by_clock(later), None);
        assert!(setup.end_idle_set_by_clock(later + Duration::from_secs(16)).is_some());
        assert!(!setup.glint.in_set());
    }

    #[test]
    fn a_whole_fit_again_and_the_panels_reset_reach_the_live_eyeball_maps() {
        // The eyeball source taken up with its maps' file in a folder of its own (no calibration needed for the maps)
        let dir = std::env::temp_dir().join(format!("frameeyeosc-eyeball-live-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(eyeball_map::FILE_NAME);
        let eyeball = Settings { gaze_source: config::GazeSource::Eyeball, ..settings() };
        let mut setup = EyeballSetup::new(dir.join("eyetracking.json"), Some(path.clone()));
        let mut smoother = Smoother::new(&eyeball);
        setup.prepare(&eyeball, &mut smoother);
        assert!(smoother.eyeball.maps.is_none());
        // A whole fit (its five dots, then the eyes-shut step), the filter's angles a made-up eye's (shifted by `shift`
        // degrees sideways, as after the headset moved): its maps are used at once and saved
        let fit = |setup: &mut EyeballSetup, smoother: &mut Smoother, shift: f64| {
            for (name, yaw, pitch) in &eyeball_map::DOTS[..eyeball_map::FIVE] {
                let medians = [0, 1].map(|eye| {
                    let [y, p] = eyeball_map::eye_direction(*yaw, *pitch, eye);
                    Some(([(0.8 * y + 1.0 + shift) as f32, (0.8 * p - 2.0) as f32], 120))
                });
                setup.capture_done(name, medians, [Some(0); 2], [None; 2], smoother);
            }
            setup.capture_done(eyeball_map::END_TARGET, [None; 2], [Some(0); 2], [None; 2], smoother);
        };
        fit(&mut setup, &mut smoother, 0.0);
        let first = smoother.eyeball.maps.expect("the first fit's maps in use");
        assert!(path.exists());
        assert!(setup.map_outcome.is_some_and(|(_, outcome)| outcome.fitted));
        // The fit taken again (no restart): its maps replace the first ones in use, and in the file
        fit(&mut setup, &mut smoother, 4.0);
        let second = smoother.eyeball.maps.expect("the second fit's maps in use");
        assert_ne!(second, first);
        let (saved, _) = eyeball_map::MapStore::load(Some(path.clone()));
        assert_eq!(saved.maps, Some(second));
        // config.json read again with the files there: nothing changes
        assert!(setup.forget_removed(&mut smoother).is_empty());
        assert_eq!(smoother.eyeball.maps, Some(second));
        // The panel's "Reset" removed the file, then wrote config.json: read again, the maps are no longer used (the
        // eye tracker's gaze) and status.json's outcome goes with them
        fs::remove_file(&path).unwrap();
        let lines = setup.forget_removed(&mut smoother);
        assert!(lines.len() == 1 && lines[0].contains("was removed"), "{lines:?}");
        assert!(smoother.eyeball.maps.is_none() && setup.map_outcome.is_none());
        // ...until the next whole fit
        fit(&mut setup, &mut smoother, 0.0);
        assert!(smoother.eyeball.maps.is_some() && path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lid_calibration_file_round_trips() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-test-{}", std::process::id()));
        let path = dir.join("calibration");
        write_calibration(&path, [0.818, 0.777]).unwrap();
        assert_eq!(LidCalibration::load(Some(path), 0.80).relaxed, [0.818, 0.777]);
        assert_eq!(parse_calibration("left_relaxed=abc\nright_relaxed=5\n", 0.80), [0.80, 0.80]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lid_sync_evens_small_differences_but_keeps_winks() {
        let [left, right] = sync_lids([0.70, 0.75], 0.4);
        assert!((left - right).abs() < 0.01, "{left} {right}");
        assert_eq!(sync_lids([0.0, 0.75], 0.4), [0.0, 0.75]);
        assert_eq!(sync_lids([0.70, 0.75], 0.0), [0.70, 0.75]);
    }

    #[test]
    fn eyelids_map_onto_vrcft_scale() {
        let args = settings();
        assert_eq!(lid_to_vrcft(0.22, &args), 0.0);
        assert_eq!(lid_to_vrcft(0.80, &args), 0.75);
        assert_eq!(lid_to_vrcft(0.88, &args), 0.75);
        assert_eq!(lid_to_vrcft(1.00, &args), 1.0);
        assert!(lid_to_vrcft(0.55, &args) > 0.0 && lid_to_vrcft(0.55, &args) < 0.75);
    }

    fn sample() -> Sample {
        Sample {
            openness: [0.8; 2],
            openness_scaled: [0.8; 2],
            raw_gaze: [0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
            gaze: [0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
            unscaled_gaze: [0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
            lids: [0.375, 0.75],
            reliable: [true; 2],
            gaze_held: false,
            camera: CameraValues::default(),
            lid_from: [LidFrom::EyeServer; 2],
            closed_overruled: [false; 2],
            cross_eye: false,
            close_held: [false; 2],
            brows: None,
            pupil_open: [false; 2],
            gaze_in_use: None,
            gaze_blending: false,
            eyeball_eyes: [None; 2],
            measure_gaze: [0.0; 2],
            measure_held: false,
            source_gaze: [0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
            guard: None,
        }
    }

    fn sent(settings: &Settings) -> Vec<(String, OscType)> {
        osc_messages(settings, &sample())
    }

    #[test]
    fn vrchat_gets_the_full_eye_set() {
        let messages = sent(&settings());
        let addrs: Vec<&str> = messages.iter().map(|(addr, _)| addr.as_str()).collect();
        assert_eq!(
            addrs,
            [
                "/avatar/parameters/FT/EyeTrackingActive",
                "/avatar/parameters/FT/v2/EyeLeftX",
                "/avatar/parameters/FT/v2/EyeLeftY",
                "/avatar/parameters/FT/v2/EyeRightX",
                "/avatar/parameters/FT/v2/EyeRightY",
                "/avatar/parameters/FT/v2/EyeLidLeft",
                "/avatar/parameters/FT/v2/EyeLidRight",
                "/avatar/parameters/FT/v2/EyeX",
                "/avatar/parameters/FT/v2/EyeY",
            ]
        );
        assert_eq!(messages[0].1, OscType::Bool(true));
        assert_eq!(messages[6].1, OscType::Float(0.75));
    }

    #[test]
    fn eye_tracking_active_goes_as_a_bool_a_float_or_not_at_all() {
        let with = |kind| Settings {
            eye_tracking_active: kind,
            ..settings()
        };
        let active = "/avatar/parameters/FT/EyeTrackingActive";
        // While sending
        let bool_messages = sent(&with(ActiveType::Bool));
        assert_eq!(bool_messages[0], (active.to_owned(), OscType::Bool(true)));
        let float_messages = sent(&with(ActiveType::Float));
        assert_eq!(float_messages[0], (active.to_owned(), OscType::Float(1.0)));
        assert_eq!(float_messages.len(), 9);
        let off_messages = sent(&with(ActiveType::Off));
        assert_eq!(off_messages.len(), 8);
        assert!(off_messages.iter().all(|(addr, _)| addr != active));
        // The eye values are the same in every mode
        assert_eq!(bool_messages[1..], float_messages[1..]);
        assert_eq!(bool_messages[1..], off_messages[..]);
        // The one-time "not active" on pausing or losing tracking
        assert_eq!(active_message(&with(ActiveType::Bool), false), Some((active.to_owned(), OscType::Bool(false))));
        assert_eq!(active_message(&with(ActiveType::Float), false), Some((active.to_owned(), OscType::Float(0.0))));
        assert_eq!(active_message(&with(ActiveType::Off), false), None);
        // Changing the type ends the old stream (it gets its own last "not active")
        assert_ne!(vrchat_stream(&with(ActiveType::Bool)), vrchat_stream(&with(ActiveType::Float)));
        // The other outputs never get it
        for output in [OutputKind::LiveLink, OutputKind::FrameEyeOsc] {
            assert!(vrchat_stream(&Settings { output, ..with(ActiveType::Float) }).is_none());
        }
    }

    #[test]
    fn a_pause_or_lost_tracking_sends_not_active_only_when_asked() {
        // A real socket: pausing with "float" sends 0.0, with "off" nothing
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port });
        output.refresh();
        let float = Settings {
            eye_tracking_active: ActiveType::Float,
            ..settings()
        };
        send_inactive(&mut output, &float).unwrap();
        let mut buffer = [0u8; 256];
        let size = listener.recv(&mut buffer).unwrap();
        let (addr, args) = decode_osc(&buffer[..size]);
        assert_eq!(addr, "/avatar/parameters/FT/EyeTrackingActive");
        assert_eq!(args, [OscType::Float(0.0)]);
        let off = Settings {
            eye_tracking_active: ActiveType::Off,
            ..settings()
        };
        send_inactive(&mut output, &off).unwrap();
        listener.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        assert!(listener.recv(&mut buffer).is_err());
    }

    #[test]
    fn livelink_gets_each_eyes_gaze_and_eyelid_in_one_packet() {
        let packet = livelink_packet(&sample(), 12.0);
        let [left, right] = livelink::tests::module_eyes(&packet).unwrap();
        // Eyelid 0.375: half closed; 0.75: relaxed open, not widened
        assert_eq!((left.0, left.1), (0.5, 0.0));
        assert_eq!((right.0, right.1), (1.0, 0.0));
        // The per-eye gaze, not the combined one (sample() has different values in each; choose_gaze puts the
        // combined gaze in both eyes unless "move eyes separately" is on)
        assert_eq!((left.2, left.3), (0.1, 0.2));
        assert_eq!((right.2, right.3), (0.3, 0.4));
        // Widened
        let wide = Sample {
            lids: [1.0, 0.875],
            ..sample()
        };
        let [left, right] = livelink::tests::module_eyes(&livelink_packet(&wide, 12.0)).unwrap();
        assert_eq!((left.0, left.1), (1.0, 1.0));
        assert_eq!((right.0, right.1), (1.0, 0.5));
    }

    /// A bridge sending to a local UDP listener, with no config file, calibration file or status folder.
    fn test_bridge(settings: Settings) -> Bridge {
        let mut bridge = Bridge {
            config: Config::new(None, Args::parse_from(["frameeyeosc"]), HashSet::new()),
            output: Output::new(Target::of(&settings)),
            smoother: Smoother::new(&settings),
            calibration: LidCalibration::load(None, settings.lid_open),
            settings,
            started: SystemTime::now(),
            active_since: None,
            last_data: None,
            latest: None,
            sent: VecDeque::new(),
            received: VecDeque::new(),
            capture: None,
            capture_result: None,
            capture_pupils: pupil::Fresh::default(),
            source_log: pupil::SourceLog::default(),
            eyeball: EyeballSetup::new(PathBuf::from("/nonexistent"), None),
            dots: dots::DotStream::new(Path::new("/nonexistent")),
            compare: None,
            measure: dots::DotStream::named(Path::new("/nonexistent"), dots::MEASURE_SOCKET_NAME),
            measure_runs: Vec::new(),
            guest: guest::GuestHold::new(Path::new("/nonexistent")),
            livelink_neutral: None,
            livelink_throttle: Throttle::default(),
            feo_session: 7,
            feo_sequence: 0,
            feo_idle: None,
            pace: Pace::default(),
            camera: LiveReader::new(PathBuf::from("/nonexistent"), Instant::now()),
            camera_live: None,
            squint_out: [false; 2],
            cheek_out: [false; 2],
            brow_out: false,
            // Never VRChat's port on this machine in a test: a test that wants the pupils points it at its own listener
            pupil_output: Output::new(Target::Fixed { host: "192.0.2.1".into(), port: 9 }),
            pupil_bits: PupilBits::default(),
            extras: extras::Extras::new(&Settings::default()),
        };
        bridge.output.refresh();
        bridge
    }

    fn reload(settings: &Settings) -> Reload {
        Reload {
            settings: settings.clone(),
            reset_calibration: false,
            gaze_capture: None,
        }
    }

    /// The next datagram within 300 ms.
    fn receive(listener: &UdpSocket) -> Option<Vec<u8>> {
        let mut buffer = [0u8; 1024];
        listener.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        listener.recv(&mut buffer).ok().map(|size| buffer[..size].to_vec())
    }

    #[test]
    fn a_guest_test_holds_the_eyelid_calibration_and_its_file() {
        use std::os::unix::net::UnixDatagram;
        let base = std::env::temp_dir().join(format!("frameeyeosc-guest-hold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        // The same eyes (open less than the default relaxed openness, above its learning gate) with the panel's guest
        // socket bound or not
        let run = |hold: bool| {
            let dir = base.join(if hold { "held" } else { "free" });
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("calibration");
            let settings = Settings {
                lid_calibration: true,
                sending: false,
                ..Settings::default()
            };
            let lid_open = settings.lid_open;
            let mut bridge = test_bridge(settings);
            bridge.calibration = LidCalibration::load(Some(path.clone()), lid_open);
            bridge.active_since = Some(Instant::now().checked_sub(CAL_SETTLE + Duration::from_secs(1)).unwrap());
            bridge.guest = guest::GuestHold::new(&dir);
            let panel = hold.then(|| UnixDatagram::bind(dir.join(guest::HOLD_SOCKET_NAME)).unwrap());
            let before = bridge.calibration.relaxed;
            for i in 0..3000 {
                // (a save due with the last sample: the interval is a minute)
                if i == 2999 {
                    bridge.calibration.last_save = Instant::now().checked_sub(CAL_SAVE_INTERVAL * 2).unwrap();
                }
                bridge.on_sample(reading(i, [0.0, 0.0], [0.7, 0.66])).unwrap();
            }
            let status = serde_json::to_value(bridge.status(None, None)).unwrap();
            drop(panel);
            (before, bridge.calibration.relaxed, path.exists(), status)
        };
        // Without the hold the calibration learns these eyes and saves them...
        let (before, after, saved, status) = run(false);
        assert!(after.iter().zip(before).all(|(now, was)| (now - was).abs() > 0.05), "{before:?} -> {after:?}");
        assert!(saved);
        assert_eq!(status["guest_hold"], false);
        assert_eq!(status["calibration"]["learning"], true);
        // ...with it, nothing is learned and no file is written, and the status says so
        let (before, after, saved, status) = run(true);
        assert_eq!(before, after);
        assert!(!saved);
        assert_eq!(status["guest_hold"], true);
        assert_eq!(status["calibration"]["learning"], false);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_guest_hold_lasts_until_the_headset_is_off_and_the_next_wear_settles_again() {
        use std::os::unix::net::UnixDatagram;
        let dir = std::env::temp_dir().join(format!("frameeyeosc-guest-off-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calibration");
        let settings = Settings {
            lid_calibration: true,
            sending: false,
            ..Settings::default()
        };
        let lid_open = settings.lid_open;
        let mut bridge = test_bridge(settings);
        bridge.calibration = LidCalibration::load(Some(path.clone()), lid_open);
        bridge.active_since = Some(Instant::now().checked_sub(CAL_SETTLE + Duration::from_secs(1)).unwrap());
        bridge.guest = guest::GuestHold::new(&dir);
        let before = bridge.calibration.relaxed;
        // The panel holds it, then lets go (the test ended): looked at on a made-up clock ahead of the samples' own
        let start = Instant::now();
        let panel = UnixDatagram::bind(dir.join(guest::HOLD_SOCKET_NAME)).unwrap();
        bridge.last_data = Some(start);
        bridge.check_guest(start);
        assert!(bridge.guest.held() && !bridge.guest.until_off());
        drop(panel);
        fs::remove_file(dir.join(guest::HOLD_SOCKET_NAME)).unwrap();
        let let_go = start + Duration::from_secs(600);
        bridge.last_data = Some(let_go);
        bridge.check_guest(let_go);
        assert!(bridge.guest.until_off());
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(status["guest_hold"], true);
        assert_eq!(status["guest_hold_until_off"], true);
        // The guest still wears it after the test (the result on the panel, a minute's samples, a save due): nothing
        // learned or saved
        for i in 0..3000 {
            if i == 2999 {
                bridge.calibration.last_save = Instant::now().checked_sub(CAL_SAVE_INTERVAL * 2).unwrap();
            }
            bridge.on_sample(reading(i, [0.0, 0.0], [0.7, 0.66])).unwrap();
        }
        assert_eq!(bridge.calibration.relaxed, before);
        assert!(!path.exists());
        // The headset off for 5 s: tracking lost a second after the last sample, the hold over
        let last = let_go + Duration::from_secs(1);
        bridge.on_lost("headset off").unwrap();
        bridge.last_data = Some(last);
        bridge.check_guest(last + guest::OFF_RELEASE - Duration::from_millis(100));
        assert!(bridge.guest.held());
        bridge.check_guest(last + guest::OFF_RELEASE + Duration::from_secs(1));
        assert!(!bridge.guest.held());
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(status["guest_hold"], false);
        assert_eq!(status["guest_hold_until_off"], false);
        assert!(!dir.join(guest::UNTIL_OFF_MARKER).exists());
        // The owner puts it on: a new wear, the eyelid calibration settles CAL_SETTLE again before it learns
        for i in 0..300 {
            bridge.on_sample(reading(3000 + i, [0.0, 0.0], [0.7, 0.66])).unwrap();
        }
        assert!(bridge.active_since.is_some_and(|since| since.elapsed() < CAL_SETTLE));
        assert_eq!(bridge.calibration.relaxed, before);
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(status["calibration"]["learning"], false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_guest_hold_ends_on_a_gap_between_two_looks_once_the_samples_come_back() {
        // As on the headset on 2026-12-10: the last look 4.9 s into a 5.7 s gap, the samples back before the next one
        use std::os::unix::net::UnixDatagram;
        let dir = std::env::temp_dir().join(format!("frameeyeosc-guest-gap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut bridge = test_bridge(Settings {
            sending: false,
            ..Settings::default()
        });
        bridge.guest = guest::GuestHold::new(&dir);
        let start = Instant::now().checked_sub(Duration::from_secs(30)).unwrap();
        let panel = UnixDatagram::bind(dir.join(guest::HOLD_SOCKET_NAME)).unwrap();
        bridge.last_data = Some(start);
        bridge.check_guest(start);
        drop(panel);
        fs::remove_file(dir.join(guest::HOLD_SOCKET_NAME)).unwrap();
        let let_go = start + Duration::from_secs(1);
        bridge.last_data = Some(let_go);
        bridge.check_guest(let_go);
        assert!(bridge.guest.until_off());
        bridge.on_lost("headset off").unwrap();
        let now = Instant::now();
        bridge.last_data = Some(now.checked_sub(Duration::from_millis(5700)).unwrap());
        bridge.check_guest(now.checked_sub(Duration::from_millis(800)).unwrap());
        assert!(bridge.guest.until_off());
        bridge.on_sample(reading(0, [0.0, 0.0], [1.0, 1.0])).unwrap();
        assert!(!bridge.guest.held());
        assert!(!dir.join(guest::UNTIL_OFF_MARKER).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A wear for `a_guest_test_leaves_nothing_of_the_eye_servers_turn_either_way`: eyes looking around, the pupils seen
    /// for `seen` samples from `*index` on, then gone for a second, with the eye server's gaze turned by `turn` degrees.
    /// The gaze (degrees) while they are gone.
    fn wear_with_turn(bridge: &mut Bridge, live: &Path, index: &mut usize, turn: f64, seen: usize) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        for i in 0..seen + 90 {
            let a = i as f64 / 90.0;
            let (du, dv) = (50.0 * (2.0 * a).sin(), 35.0 * (3.1 * a).cos());
            let pupil = (i < seen).then_some([(200.0 + du) as f32, (200.0 + dv) as f32]);
            eyecam_live::tests::write_pupils(live, eyecam_live::monotonic_ns(), pupil);
            let (s, c) = turn.to_radians().sin_cos();
            let look = [0.25 * (c * du - s * dv) + 4.0, 0.25 * (s * du + c * dv) - 3.0].map(|v| v.to_radians().tan() as f32);
            bridge.on_sample(reading(*index, look, [0.8; 2])).unwrap();
            *index += 1;
            // (past the hold and the easing)
            if i >= seen + 55 {
                out.push(bridge.latest.as_ref().unwrap().measure_gaze.map(|v| 45.0 * v));
            }
        }
        out
    }

    #[test]
    fn a_guest_test_leaves_nothing_of_the_eye_servers_turn_either_way() {
        use std::os::unix::net::UnixDatagram;
        let folder = eyecam_live::tests::TempDir::new("guest-turn");
        let made = std::cell::Cell::new(0);
        let worn = || {
            // gaze_source "pupil" with the owner's whole fit, its dots' pupil places around where the picture's middle is
            made.set(made.get() + 1);
            let dir = folder.0.join(made.get().to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("eyetracking.json"), eyeball::tests::calibration_json()).unwrap();
            let mut bridge = test_bridge(Settings {
                gaze_source: config::GazeSource::Eyeball,
                eyeball_input: config::EyeballInput::Pupil,
                pupil_source: true,
                sending: false,
                ..settings()
            });
            bridge.guest = guest::GuestHold::new(&dir);
            bridge.eyeball = EyeballSetup::new(dir.join("eyetracking.json"), Some(dir.join(eyeball_map::FILE_NAME)));
            let live = dir.join("live");
            eyecam_live::tests::write_pupils(&live, eyecam_live::monotonic_ns(), Some([200.0; 2]));
            bridge.camera = LiveReader::new(live.clone(), Instant::now());
            bridge.on_sample(reading(0, [0.0; 2], [0.8; 2])).unwrap();
            let middle = bridge.smoother.eyeball.pupil_rays(0.0).map(|ray| ray.expect("a pupil place"));
            let places = |name: &str| {
                let (_, yaw, pitch) = eyeball_map::DOTS.iter().find(|(n, ..)| *n == name).unwrap();
                [0, 1].map(|eye| {
                    let [y, p] = eyeball_map::eye_direction(*yaw, *pitch, eye);
                    Some(([middle[eye][0] + (0.8 * y) as f32, middle[eye][1] + (0.8 * p) as f32], 120))
                })
            };
            bridge.eyeball.capture_started("center");
            for (name, ..) in &eyeball_map::DOTS[..eyeball_map::FIVE] {
                bridge.eyeball.capture_done(name, places(name), [Some(0); 2], places(name), &mut bridge.smoother);
            }
            bridge.eyeball.capture_done(eyeball_map::END_TARGET, [None; 2], [Some(0); 2], [None; 2], &mut bridge.smoother);
            (bridge, dir, live)
        };
        // The panel's socket seen, as when it starts a guest test
        let hold = |bridge: &mut Bridge, dir: &Path| {
            let panel = UnixDatagram::bind(dir.join(guest::HOLD_SOCKET_NAME)).unwrap();
            let now = Instant::now() + Duration::from_secs(2);
            bridge.last_data = Some(now);
            bridge.check_guest(now);
            assert!(bridge.guest.held());
            bridge.last_data = Some(Instant::now());
            panel
        };
        // The panel lets go, the guest takes the headset off, and the owner has it on 5.7 s later
        let give_back = |bridge: &mut Bridge, dir: &Path, panel: UnixDatagram, index: &mut usize| {
            drop(panel);
            fs::remove_file(dir.join(guest::HOLD_SOCKET_NAME)).unwrap();
            let now = Instant::now() + Duration::from_secs(4);
            bridge.last_data = Some(now);
            bridge.check_guest(now);
            assert!(bridge.guest.until_off());
            bridge.on_lost("headset off").unwrap();
            bridge.last_data = Some(Instant::now().checked_sub(Duration::from_millis(5700)).unwrap());
            *index += 513;
        };
        let apart = |a: &[[f32; 2]], b: &[[f32; 2]]| {
            assert_eq!(a.len(), b.len());
            a.iter().zip(b).map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1])).fold(0f32, f32::max)
        };
        let (long, short) = (1800, 60);

        // The owner (their gaze turned by 25 degrees) after another who wore it for 20 s with the eye server's gaze turned
        // by `turn`, in a guest test or not
        let owner_after = |turn: f64, test: bool| {
            let (mut bridge, dir, live) = worn();
            let mut index = 1;
            let panel = test.then(|| hold(&mut bridge, &dir));
            wear_with_turn(&mut bridge, &live, &mut index, turn, long);
            assert_eq!((bridge.guest.held(), bridge.smoother.pupil.turned().is_some()), (test, !test));
            match panel {
                Some(panel) => give_back(&mut bridge, &dir, panel, &mut index),
                None => index += 513,
            }
            let gaze = wear_with_turn(&mut bridge, &live, &mut index, 25.0, short);
            assert!(!bridge.guest.held() && bridge.smoother.pupil.turned().is_some());
            gaze
        };
        // Whatever the guest's turn was, the same to the bit; without the guest test the other's turn shows
        assert_eq!(owner_after(-25.0, true), owner_after(0.0, true));
        let shown = apart(&owner_after(-25.0, false), &owner_after(0.0, false));
        assert!(shown > 1.0, "{shown}");
        // ...and as if nobody had worn it before (but for a few hundredths of a degree that don't come from the turn)
        let (mut alone, _, live) = worn();
        let want = wear_with_turn(&mut alone, &live, &mut 514, 25.0, short);
        assert!(apart(&owner_after(-25.0, true), &want) < 0.2);

        // The guest after the owner: nothing of the owner's turn, and none of their own
        let guest_after = |turn: f64| {
            let (mut bridge, dir, live) = worn();
            let mut index = 1;
            wear_with_turn(&mut bridge, &live, &mut index, turn, long);
            assert!(bridge.smoother.pupil.turned().is_some());
            let _panel = hold(&mut bridge, &dir);
            index += 513;
            let gaze = wear_with_turn(&mut bridge, &live, &mut index, -25.0, short);
            assert!(bridge.guest.held() && bridge.smoother.pupil.turned().is_none());
            gaze
        };
        assert_eq!(guest_after(25.0), guest_after(0.0));
    }

    #[test]
    fn the_gaze_error_check_changes_nothing_that_is_sent() {
        use config::GazeSource;
        use std::os::unix::net::UnixDatagram;
        let base = std::env::temp_dir().join(format!("frameeyeosc-measure-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (bound, empty) = (base.join("bound"), base.join("empty"));
        fs::create_dir_all(&bound).unwrap();
        fs::create_dir_all(&empty).unwrap();
        let panel = UnixDatagram::bind(bound.join(dots::MEASURE_SOCKET_NAME)).unwrap();
        panel.set_nonblocking(true).unwrap();
        // Made up, as in the compare dot's test: the eye server 2.9° right, the pupils 6° right; the right pupil still
        // for 0.55 s in the middle; the eyes shut for a moment near the end
        let readings: Vec<EyeData> = (0..300)
            .map(|i| {
                let shut = (250..262).contains(&i);
                let mut data = reading(i, [0.05, 0.0], if shut { [0.05, 0.05] } else { [0.9, 0.9] });
                let u = (6.0 + 40.0) / 200.0 + (i % 2) as f32 * 1e-5;
                let v = 20.0 / 200.0;
                let right = if (150..200).contains(&i) { 0.2 } else { u };
                data.extra[..4].copy_from_slice(&[u, v, right, v]);
                data
            })
            .collect();
        let map = |settings: Settings| Settings {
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
            ..settings
        };
        let state_of = |in_use: Option<pupil::InUse>| match in_use {
            Some(pupil::InUse::Pupil) => 1,
            Some(pupil::InUse::Left) => 2,
            Some(pupil::InUse::Right) => 3,
            Some(pupil::InUse::Hold) => 4,
            Some(pupil::InUse::Valve) => 5,
            None => 0,
        };
        // Per run: what went out, what the bridge and its status said, each sample's combined gaze before the scale
        // and where it came from, and the check's datagrams
        struct Run {
            sent: Vec<Vec<u8>>,
            seen: Vec<String>,
            unscaled: Vec<([u32; 2], u8, bool, bool)>,
            measured: Vec<dots::MeasureSample>,
        }
        let run = |settings: Settings, dir: &Path| {
            let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let mut bridge = test_bridge(Settings {
                host: "127.0.0.1".into(),
                port: Some(listener.local_addr().unwrap().port()),
                lid_calibration: false,
                ..settings
            });
            bridge.measure = dots::DotStream::named(dir, dots::MEASURE_SOCKET_NAME);
            // What the bridge sends, as it hands it to the socket (the loopback itself may drop some under load)
            bridge.output.log = Some(Vec::new());
            let mut out = Run { sent: Vec::new(), seen: Vec::new(), unscaled: Vec::new(), measured: Vec::new() };
            let mut buffer = [0u8; 2048];
            for data in &readings {
                bridge.on_sample(*data).unwrap();
                while let Ok(size) = panel.recv(&mut buffer) {
                    // Each sample's raw values just before it: the pupil pair as read (no eye camera here)
                    let raw = dots::decode_raw(&buffer[..size]).unwrap();
                    assert_eq!((raw.pair, raw.cam), ([data.extra[0], data.extra[1], data.extra[2], data.extra[3]], [None; 2]));
                    // ...then the camera sources' (none here: no eye-camera maps)
                    let size = panel.recv(&mut buffer).unwrap();
                    let sources = dots::decode_sources(&buffer[..size]).unwrap();
                    assert!(sources.time.to_bits() == raw.time.to_bits() && sources.eyeball.is_none() && sources.pupil.is_none());
                    let size = panel.recv(&mut buffer).unwrap();
                    let measured = dots::decode_measure(&buffer[..size]).unwrap();
                    assert_eq!(measured.time.to_bits(), raw.time.to_bits());
                    out.measured.push(measured);
                }
                let status = serde_json::to_value(bridge.status(None, None)).unwrap();
                let latest = bridge.latest.as_ref().unwrap();
                let bits: Vec<u32> = latest.gaze.iter().chain(&latest.raw_gaze).chain(&latest.unscaled_gaze).chain(&latest.lids).map(|v| v.to_bits()).collect();
                out.seen.push(format!("{bits:?} {:?} {} {} {} {}", latest.gaze_in_use, latest.gaze_held, status["sent"], status["raw"], status["gaze_in_use"]));
                out.unscaled.push((
                    latest.measure_gaze.map(f32::to_bits),
                    state_of(latest.gaze_in_use),
                    latest.measure_held,
                    latest.gaze_blending,
                ));
            }
            out.sent = bridge.output.log.take().unwrap();
            drop(listener);
            out
        };
        let bits = |gaze: [f32; 2]| gaze.map(f32::to_bits);
        for mapped in [true, false] {
            let mut alone = Vec::new();
            for source in [GazeSource::Valve, GazeSource::Pupil] {
                let settings = Settings { gaze_source: source, ..settings() };
                let settings = if mapped { map(settings) } else { settings };
                let off = run(settings.clone(), &empty);
                let on = run(settings, &bound);
                // Byte for byte the same OSC, the same samples and status values, with the check running or not
                assert!(off.sent.len() >= readings.len());
                assert!(off.sent == on.sent, "{source:?} {mapped}");
                assert_eq!(off.seen, on.seen, "{source:?} {mapped}");
                assert!(off.measured.is_empty());
                assert_eq!(on.measured.len(), readings.len());
                assert!(on.measured.iter().zip(&readings).all(|(m, data)| m.time == data.sample_time && m.mapped == mapped));
                alone.push((off, on));
            }
            let [(valve_off, valve_on), (pupil_off, pupil_on)] = <[_; 2]>::try_from(alone).ok().unwrap();
            for (i, ((v, p), (from_valve, from_pupil))) in
                valve_off.unscaled.iter().zip(&pupil_off.unscaled).zip(valve_on.measured.iter().zip(&pupil_on.measured)).enumerate()
            {
                // Whichever source is sent, the check gets the same two gazes: Valve's as "valve" works it out, the
                // pupils' as "pupil" does (with where they came from), both before smoothing and the scale
                for m in [from_valve, from_pupil] {
                    assert_eq!(bits(m.valve), v.0, "{i}");
                    assert_eq!(m.valve_held, v.2, "{i}");
                    if mapped {
                        assert_eq!((bits(m.pupil), m.pupil_state, m.pupil_blending), (p.0, p.1, p.3), "{i}");
                    } else {
                        assert_eq!((m.pupil, m.pupil_state, m.pupil_blending), ([0.0; 2], 0, false), "{i}");
                    }
                }
                assert_eq!(from_valve.usable, from_pupil.usable);
                assert!(from_valve.before_smoothing && from_pupil.before_smoothing);
            }
            // Counted while both eyes are open; not while they are shut; the pupils' state as it was
            assert!(valve_on.measured[100].usable && !valve_on.measured[255].usable);
            if mapped {
                assert_eq!(valve_on.measured[120].pupil_state, 1);
                assert!(valve_on.measured[170..195].iter().all(|m| m.pupil_state == 2));
                // Easing after each change of source (to the left eye alone, back to both): flagged, then not
                assert!(valve_on.measured[160].pupil_blending || valve_on.measured[161].pupil_blending);
                assert!(!valve_on.measured[190].pupil_blending && !valve_on.measured[240].pupil_blending);
                assert!(valve_on.measured[200..215].iter().any(|m| m.pupil_blending));
            }
        }
        drop(panel);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_compare_dot_changes_nothing_that_is_sent() {
        use config::GazeSource;
        use std::os::unix::net::UnixDatagram;
        let dir = std::env::temp_dir().join(format!("frameeyeosc-compare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let panel = UnixDatagram::bind(dir.join(dots::SOCKET_NAME)).unwrap();
        panel.set_nonblocking(true).unwrap();
        // Made up: the eye server says 2.9° right (tan 0.05), the pupils (map: yaw = -40 + 200 u, pitch = 20 - 200 v)
        // 6° right and a hair moving; the right pupil still for 0.55 s in the middle (not fresh: one eye only)
        let readings: Vec<EyeData> = (0..300)
            .map(|i| {
                let mut data = reading(i, [0.05, 0.0], [0.9, 0.9]);
                let u = (6.0 + 40.0) / 200.0 + (i % 2) as f32 * 1e-5;
                let v = 20.0 / 200.0;
                let right = if (150..200).contains(&i) { 0.2 } else { u };
                data.extra[..4].copy_from_slice(&[u, v, right, v]);
                data
            })
            .collect();
        let map = |settings: Settings| Settings {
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
            ..settings
        };
        let drain_panel = |others: &mut Vec<dots::OtherSample>, samples: &mut usize| {
            let mut buffer = [0u8; 512];
            while let Ok(size) = panel.recv(&mut buffer) {
                match dots::decode_other(&buffer[..size]) {
                    Some(other) => others.push(other),
                    None => *samples += usize::from(dots::decode(&buffer[..size]).is_some()),
                }
            }
        };
        // Per source, with the switch off: each sample's combined gaze as sent and where it came from
        let mut combined: Vec<Vec<([f32; 2], Option<pupil::InUse>)>> = Vec::new();
        let mut extras: Vec<Vec<dots::OtherSample>> = Vec::new();
        for source in [GazeSource::Valve, GazeSource::Pupil] {
            let mut runs = Vec::new();
            for compare in [false, true] {
                let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
                listener.set_nonblocking(true).unwrap();
                let settings = map(Settings {
                    host: "127.0.0.1".into(),
                    port: Some(listener.local_addr().unwrap().port()),
                    lid_calibration: false,
                    gaze_debug_dots: true,
                    gaze_debug_dots_compare: compare,
                    gaze_source: source,
                    ..settings()
                });
                let mut bridge = test_bridge(settings);
                bridge.dots = dots::DotStream::new(&dir);
                // What the bridge sends, as it hands it to the socket (the loopback itself may drop some under load)
                bridge.output.log = Some(Vec::new());
                let (mut seen, mut others, mut samples) = (Vec::new(), Vec::new(), 0);
                let mut gazes = Vec::new();
                for data in &readings {
                    bridge.on_sample(*data).unwrap();
                    drain_panel(&mut others, &mut samples);
                    // What the status file says the bridge sent and read (not its settings, which differ by the key)
                    let status = serde_json::to_value(bridge.status(None, None)).unwrap();
                    let latest = bridge.latest.as_ref().unwrap();
                    gazes.push(([latest.gaze[4], latest.gaze[5]], latest.gaze_in_use));
                    let bits: Vec<u32> = latest.gaze.iter().chain(&latest.raw_gaze).chain(&latest.unscaled_gaze).chain(&latest.lids).map(|v| v.to_bits()).collect();
                    seen.push(format!(
                        "{bits:?} {:?} {} {} {} {}",
                        latest.gaze_in_use, latest.gaze_held, status["sent"], status["raw"], status["gaze_in_use"]
                    ));
                }
                let sent = bridge.output.log.take().unwrap();
                drop(listener);
                assert_eq!(samples, readings.len());
                if !compare {
                    combined.push(gazes);
                }
                runs.push((sent, seen, others));
            }
            let [(sent_off, seen_off, others_off), (sent_on, seen_on, others_on)] = <[_; 2]>::try_from(runs).ok().unwrap();
            // Byte for byte the same OSC, the same samples and status values, with the switch off and on
            assert!(sent_off.len() >= readings.len(), "{}", sent_off.len());
            assert!(sent_off == sent_on, "{source:?}");
            assert_eq!(seen_off, seen_on, "{source:?}");
            // Off: no other datagram; on: one before each sample's
            assert!(others_off.is_empty());
            assert_eq!(others_on.len(), readings.len());
            assert!(others_on.iter().all(|other| other.valve == (source == GazeSource::Pupil)));
            extras.push(others_on);
            // Each the time of the sample it belongs to
            assert!(extras.last().unwrap().iter().zip(&readings).all(|(other, data)| other.time == data.sample_time));
        }
        // The extra dot is, sample for sample and to the bit, the combined gaze the other source sends: with "valve"
        // the pupils' ("pupil" mode's) while both pupils give it, none otherwise; with "pupil" Valve's ("valve" mode's)
        let (valve_mode, pupil_mode) = (&combined[0], &combined[1]);
        for (i, (other, (gaze, in_use))) in extras[0].iter().zip(pupil_mode).enumerate() {
            let want = (*in_use == Some(pupil::InUse::Pupil)).then_some(*gaze);
            assert_eq!(other.gaze.map(|g| g.map(f32::to_bits)), want.map(|g| g.map(f32::to_bits)), "{i}");
        }
        for (i, (other, (gaze, _))) in extras[1].iter().zip(valve_mode).enumerate() {
            assert_eq!(other.gaze.map(|g| g.map(f32::to_bits)), Some(gaze.map(f32::to_bits)), "{i}");
        }
        // ...which here means: the pupils' 6° once settled (5.8: coming from Valve's 2.9°, the backlash deadzone
        // stops it a little short, as it does for the gaze sent), none while only the left pupil is fresh; Valve's 2.9°
        // all along
        let x = |other: &dots::OtherSample| other.gaze.map(|gaze| gaze[0] * 45.0);
        assert!(extras[0][100..140].iter().all(|other| x(other).is_some_and(|x| (x - 6.0).abs() < 0.5)));
        assert!(extras[0][170..195].iter().all(|other| other.gaze.is_none()));
        let valve = 0.05f32.atan().to_degrees();
        assert!(extras[1][100..300].iter().all(|other| x(other).is_some_and(|x| (x - valve).abs() < 0.5)));
        // No pupil map: no other dot even with the switch on
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut bridge = test_bridge(Settings {
            port: Some(listener.local_addr().unwrap().port()),
            host: "127.0.0.1".into(),
            gaze_debug_dots: true,
            gaze_debug_dots_compare: true,
            ..settings()
        });
        bridge.dots = dots::DotStream::new(&dir);
        let (mut others, mut samples) = (Vec::new(), 0);
        for data in &readings[..20] {
            bridge.on_sample(*data).unwrap();
            drain_panel(&mut others, &mut samples);
        }
        assert!(others.is_empty() && samples == 20 && bridge.compare.is_none());
        drop(panel);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A made-up pupil map for both eyes (yaw = -40 + 200 u, pitch = 20 - 200 v) on `settings`.
    fn with_pupil_map(settings: Settings) -> Settings {
        Settings {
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
            ..settings
        }
    }

    /// 30 s of samples: the eyes 2° right, both pupils saying so (and moving a hair, so they are fresh); Valve's gaze
    /// there too until 15 s, then 16° further right (a self-calibration's step), the eyes open.
    fn ratchet_readings() -> Vec<EyeData> {
        (0..2700)
            .map(|i| {
                let yaw = if i < 1350 { 2.0f32 } else { 18.0 };
                let mut data = reading(i, [yaw.to_radians().tan(), 0.0], [0.9, 0.9]);
                let u = (2.0 + 40.0) / 200.0 + (i % 2) as f32 * 1e-5;
                data.extra[..4].copy_from_slice(&[u, 0.1, u, 0.1]);
                data
            })
            .collect()
    }

    /// eyecam-rec's values for sample `i` with both eyes' glints followed and still.
    fn still_glints(i: usize) -> Live {
        let slip = eyecam_live::CamSlip {
            time_ns: 1_000_000_000 + i as u64 * 11_111_111,
            pupil: Some([200.0, 150.0]),
            tracked: true,
            template: Some((1, 1)),
            offset: [0.5, -0.5],
            matches: 4,
            since_good: 0,
            glints: 6,
        };
        Live { slip: [Some(slip); 2], ..camera(0.75, 0.0) }
    }

    #[test]
    fn the_gaze_guard_takes_a_valve_step_out_and_changes_nothing_while_off() {
        let readings = ratchet_readings();
        let base = with_pupil_map(Settings { lid_calibration: false, ..settings() });
        let guarded = Settings { gaze_guard: true, ..base.clone() };
        let run_with = |settings: &Settings, glints: bool| -> Vec<Sample> {
            let mut smoother = Smoother::new(settings);
            readings
                .iter()
                .enumerate()
                .map(|(i, data)| {
                    let live = glints.then(|| still_glints(i));
                    process(settings, &mut smoother, [1.0; 2], data, live.as_ref())
                })
                .collect()
        };
        let bits = |samples: &[Sample]| -> Vec<Vec<u32>> {
            samples
                .iter()
                .map(|s| s.gaze.iter().chain(&s.raw_gaze).chain(&s.measure_gaze).chain(&s.lids).map(|v| v.to_bits()).collect())
                .collect()
        };
        let off = run_with(&base, true);
        assert!(off.iter().all(|s| s.guard.is_none()));
        // Key on, but no glints (no eyecam-rec): never trusted, nothing added, every value as with it off
        let blind = run_with(&guarded, false);
        assert_eq!(bits(&blind), bits(&off));
        assert!(blind.iter().all(|s| s.guard.is_some_and(|g| !g.trusted && g.offset == [[0.0; 2]; 2])));
        // gaze_source "pupil": the key does nothing
        let pupil = Settings { gaze_source: config::GazeSource::Pupil, ..base.clone() };
        let pupil_guarded = Settings { gaze_guard: true, ..pupil.clone() };
        assert_eq!(bits(&run_with(&pupil_guarded, true)), bits(&run_with(&pupil, true)));
        // With the glints: the same until the step, then the step taken out within about 3 s, eased in
        let on = run_with(&guarded, true);
        assert_eq!(bits(&on[..1350]), bits(&off[..1350]));
        let degrees = |value: [f32; 2]| value.map(|v| v * 45.0);
        let after = &on[1350 + 270..];
        assert!(after.iter().all(|s| (degrees(s.measure_gaze)[0] - 2.0).abs() < 1.0), "{:?}", degrees(after[0].measure_gaze));
        // ...where Valve's own (what the panel's checks score as Valve's) stays 18°, and the gaze sent follows the
        // guarded one
        assert!(after.iter().all(|s| (degrees(s.guard.unwrap().valve_measure)[0] - 18.0).abs() < 0.01));
        assert!(after[200..].iter().all(|s| (s.gaze[4] * 45.0 - 2.0).abs() < 1.0), "{}", after[200].gaze[4] * 45.0);
        let offsets: Vec<f32> = on.iter().map(|s| s.guard.unwrap().offset[0][0]).collect();
        assert!(offsets.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 1.0));
        assert!((offsets.last().unwrap() + 16.0).abs() < 0.5, "{:?}", offsets.last());
        assert!(on.last().unwrap().guard.unwrap().witness.is_some_and(|w| (w[0] - 2.0).abs() < 0.01));
    }

    #[test]
    fn the_gaze_guard_goes_to_the_panels_checks_in_a_datagram_of_its_own() {
        use std::os::unix::net::UnixDatagram;
        let dir = std::env::temp_dir().join(format!("frameeyeosc-guard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let panel = UnixDatagram::bind(dir.join(dots::MEASURE_SOCKET_NAME)).unwrap();
        panel.set_nonblocking(true).unwrap();
        let readings = &ratchet_readings()[..200];
        for source in [config::GazeSource::Valve, config::GazeSource::Pupil] {
            let mut sent = Vec::new();
            let mut received: Vec<Vec<Vec<u8>>> = Vec::new();
            for key in [false, true] {
                let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
                let mut bridge = test_bridge(with_pupil_map(Settings {
                    host: "127.0.0.1".into(),
                    port: Some(listener.local_addr().unwrap().port()),
                    lid_calibration: false,
                    gaze_source: source,
                    gaze_guard: key,
                    ..settings()
                }));
                bridge.measure = dots::DotStream::named(&dir, dots::MEASURE_SOCKET_NAME);
                bridge.output.log = Some(Vec::new());
                let mut datagrams = Vec::new();
                let mut buffer = [0u8; 256];
                for data in readings {
                    bridge.on_sample(*data).unwrap();
                    while let Ok(size) = panel.recv(&mut buffer) {
                        datagrams.push(buffer[..size].to_vec());
                    }
                }
                sent.push(bridge.output.log.take().unwrap());
                received.push(datagrams);
            }
            // What is sent doesn't change (no glints here, so nothing is added)
            assert!(sent[0] == sent[1], "{source:?}");
            // Off: each measure datagram preceded only by its raw values (FEOR) and the camera sources' (FEOS, none
            // here: no eye-camera maps); on: the raw values, then the guard's, the sources', then the sample's, all of
            // the same time
            assert_eq!(received[0].len(), 3 * readings.len());
            for (three, data) in received[0].chunks(3).zip(readings) {
                let raw = dots::decode_raw(&three[0]).expect("the raw values first");
                let sources = dots::decode_sources(&three[1]).expect("then the camera sources'");
                let measure = dots::decode_measure(&three[2]).expect("then the sample's");
                assert!(raw.time == data.sample_time && measure.time == data.sample_time);
                assert!(sources.time == data.sample_time && sources.eyeball.is_none() && sources.pupil.is_none());
            }
            assert_eq!(received[1].len(), 4 * readings.len());
            for (four, data) in received[1].chunks(4).zip(readings) {
                let raw = dots::decode_raw(&four[0]).expect("the raw values first");
                let guard = dots::decode_guard(&four[1]).expect("then the guard's");
                assert!(dots::decode_sources(&four[2]).is_some(), "then the camera sources'");
                let measure = dots::decode_measure(&four[3]).expect("then the sample's");
                assert!(raw.time == data.sample_time && guard.time == data.sample_time && measure.time == data.sample_time);
                // Valve's as it was; the guarded one the same, with nothing added
                assert_eq!(guard.guarded, measure.valve);
                assert_eq!(guard.offset, [[0.0; 2]; 2]);
                assert!(!guard.trusted);
            }
            // The raw values don't depend on the guard
            let raws = |datagrams: &[Vec<u8>], every: usize| -> Vec<Vec<u8>> {
                datagrams.chunks(every).map(|group| group[0].clone()).collect()
            };
            assert_eq!(raws(&received[0], 3), raws(&received[1], 4), "{source:?}");
            let unchanged: Vec<_> = received[0].chunks(3).map(|three| dots::decode_measure(&three[2]).unwrap()).collect();
            let with: Vec<_> = received[1].chunks(4).map(|four| dots::decode_measure(&four[3]).unwrap()).collect();
            assert_eq!(unchanged, with, "{source:?}");
        }
        drop(panel);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn livelink_sends_a_packet_per_sample_and_neutral_when_the_eyes_stop() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let live = Settings {
            output: OutputKind::LiveLink,
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let mut bridge = test_bridge(live.clone());
        let neutral = |packet: Vec<u8>| livelink::tests::module_eyes(&packet) == Some([(1.0, 0.0, 0.0, 0.0); 2]);
        // Before any eye data: the neutral packet, twice a second
        bridge.keep_livelink_alive();
        assert!(neutral(receive(&listener).unwrap()));
        bridge.keep_livelink_alive();
        assert!(receive(&listener).is_none());
        // Looking right and down (22.5°) with the left eye wide open: one packet per sample, as processed (the
        // widening shows once it has lasted WIDEN_SUSTAIN, eased in over WIDEN_SMOOTH_S: with lid_sync pulling it
        // toward the other eye it shows within a few samples of that)
        let look = [(std::f32::consts::PI / 8.0).tan(), -(std::f32::consts::PI / 8.0).tan()];
        let widened_from = (WIDEN_SUSTAIN / f64::from(NOMINAL_DT)).ceil() as usize;
        let mut last_wide = 0.0;
        for index in 0..widened_from + 6 {
            // (the rate limit is tested on its own below)
            bridge.livelink_throttle = Throttle::default();
            bridge.on_sample(reading(index, look, [1.0, 0.55])).unwrap();
            let packet = receive(&listener).unwrap();
            let [left, right] = livelink::tests::module_eyes(&packet).unwrap();
            let sample = bridge.latest.as_ref().unwrap();
            for ((openness, wide, x, y), (lid, gaze)) in [left, right].into_iter().zip([
                (sample.lids[0], [sample.gaze[0], sample.gaze[1]]),
                (sample.lids[1], [sample.gaze[2], sample.gaze[3]]),
            ]) {
                assert!((openness * 0.75 + wide * 0.25 - lid).abs() < 1e-6);
                assert_eq!([x, y], gaze);
            }
            assert!(right.0 < 1.0 && left.2 > 0.0 && left.3 < 0.0);
            // None before widened_from; from there it never falls, and shows by 5 samples on
            if index < widened_from {
                assert_eq!(left.1, 0.0, "{index}");
            } else {
                assert!(left.1 >= last_wide, "{index}: {} after {last_wide}", left.1);
            }
            if index >= widened_from + 5 {
                assert!(left.1 > 0.0, "{index}");
            }
            last_wide = left.1;
        }
        // Tracking runs, so no neutral packets in between
        bridge.keep_livelink_alive();
        assert!(receive(&listener).is_none());
        // Pausing sends one neutral packet, and nothing after it
        let paused = Settings {
            sending: false,
            ..live.clone()
        };
        bridge.apply(reload(&paused)).unwrap();
        assert!(neutral(receive(&listener).unwrap()));
        bridge.on_sample(reading(3, look, [1.0, 0.55])).unwrap();
        bridge.on_lost("test").unwrap();
        bridge.livelink_neutral = None;
        bridge.keep_livelink_alive();
        assert!(receive(&listener).is_none());
        // Losing the eye data sends one, then again only after LIVELINK_IDLE_INTERVAL
        bridge.apply(reload(&live)).unwrap();
        bridge.livelink_throttle = Throttle::default();
        bridge.on_sample(reading(4, look, [1.0, 0.55])).unwrap();
        assert!(!neutral(receive(&listener).unwrap()));
        bridge.on_lost("test").unwrap();
        assert!(neutral(receive(&listener).unwrap()));
        bridge.keep_livelink_alive();
        assert!(receive(&listener).is_none());
        bridge.livelink_neutral = Some(Instant::now() - LIVELINK_IDLE_INTERVAL);
        bridge.keep_livelink_alive();
        assert!(neutral(receive(&listener).unwrap()));
        // Switching to VRChat while tracking: a last neutral packet, then OSC
        bridge.livelink_throttle = Throttle::default();
        bridge.on_sample(reading(5, look, [1.0, 0.55])).unwrap();
        receive(&listener).unwrap();
        let vrchat = Settings {
            output: OutputKind::Vrchat,
            ..live.clone()
        };
        bridge.apply(reload(&vrchat)).unwrap();
        assert!(neutral(receive(&listener).unwrap()));
        bridge.on_sample(reading(6, look, [1.0, 0.55])).unwrap();
        let (addr, _) = decode_osc(&receive(&listener).unwrap());
        assert_eq!(addr, "/avatar/parameters/FT/EyeTrackingActive");
        while receive(&listener).is_some() {}
        // VRChat mode never gets the neutral packet while idle
        bridge.on_lost("test").unwrap();
        let (_, args) = decode_osc(&receive(&listener).unwrap());
        assert_eq!(args, [OscType::Bool(false)]);
        bridge.livelink_neutral = None;
        bridge.keep_livelink_alive();
        assert!(receive(&listener).is_none());
    }

    #[test]
    fn the_livelink_rate_stays_at_or_below_the_limit() {
        let interval = Duration::from_secs(1) / LIVELINK_MAX_HZ;
        let start = Instant::now();
        // 90 Hz and 136 Hz for ten seconds: never more than 50 in any second, and no bursts (a late packet may be
        // followed by one a sample later, but any 200 ms hold at most one more than 200 ms / interval)
        for hz in [90u32, 136] {
            let mut throttle = Throttle::default();
            let times: Vec<Instant> = (0..hz * 10)
                .map(|i| start + Duration::from_secs(1) * i / hz)
                .filter(|&time| throttle.ready(time, interval))
                .collect();
            assert!(times.len() as u32 <= LIVELINK_MAX_HZ * 10, "{hz} Hz: {}", times.len());
            assert!(times.len() as u32 >= LIVELINK_MAX_HZ * 10 * 8 / 10, "{hz} Hz: {}", times.len());
            for (i, &from) in times.iter().enumerate() {
                let window = Duration::from_millis(200);
                let count = times[i..].iter().take_while(|&&time| time < from + window).count();
                assert!(count as u32 <= window.as_millis() as u32 / interval.as_millis() as u32 + 1, "{hz} Hz: {count}");
            }
            for second in 0..10 {
                let from = start + Duration::from_secs(second);
                let count = times.iter().filter(|&&time| time >= from && time < from + Duration::from_secs(1)).count();
                assert!(count as u32 <= LIVELINK_MAX_HZ, "{hz} Hz, second {second}: {count}");
            }
        }
        // Slower samples all go out, and a pause does not let a burst through afterwards
        let mut throttle = Throttle::default();
        let slow: Vec<bool> = (0..10u32).map(|i| throttle.ready(start + Duration::from_millis(30) * i, interval)).collect();
        assert!(slow.iter().all(|&ready| ready));
        let later = start + Duration::from_secs(5);
        assert!(throttle.ready(later, interval));
        assert!(!throttle.ready(later + Duration::from_millis(5), interval));
    }

    #[test]
    fn livelink_sends_the_newest_sample_and_the_rate_counts_only_what_went_out() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let live = Settings {
            output: OutputKind::LiveLink,
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            raw: true,
            lid_calibration: false,
            ..settings()
        };
        let mut bridge = test_bridge(live);
        let gaze_of = |packet: Vec<u8>| livelink::tests::module_eyes(&packet).unwrap()[0].2;
        // Looking left, then (right away) ahead, then after the interval right
        let x = |deg: f32| deg.to_radians().tan();
        bridge.on_sample(reading(0, [x(-20.0), 0.0], [0.8; 2])).unwrap();
        bridge.on_sample(reading(1, [0.0, 0.0], [0.8; 2])).unwrap();
        assert!(gaze_of(receive(&listener).unwrap()) < 0.0);
        assert!(receive(&listener).is_none(), "the sample in between is dropped, not queued");
        std::thread::sleep(Duration::from_secs(1) / LIVELINK_MAX_HZ + Duration::from_millis(5));
        bridge.on_sample(reading(2, [x(20.0), 0.0], [0.8; 2])).unwrap();
        assert!(gaze_of(receive(&listener).unwrap()) > 0.0, "the newest sample goes out");
        // Three samples in, two packets out
        assert_eq!((bridge.received.len(), bridge.sent.len()), (3, 2));
        // The keepalive still goes out once the eye data stops
        bridge.on_lost("test").unwrap();
        assert!(livelink::tests::module_eyes(&receive(&listener).unwrap()) == Some([(1.0, 0.0, 0.0, 0.0); 2]));
        bridge.livelink_neutral = Some(Instant::now() - LIVELINK_IDLE_INTERVAL);
        bridge.keep_livelink_alive();
        assert!(receive(&listener).is_some());
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    fn native(settings: &Settings, sample: &Sample) -> Vec<(String, Vec<f32>)> {
        native_messages(settings, sample.gaze, sample.lids)
            .into_iter()
            .map(|(addr, args)| {
                let values = args.into_iter().map(|arg| match arg {
                    OscType::Float(value) => value,
                    other => panic!("not a float: {other:?}"),
                });
                (addr, values.collect())
            })
            .collect()
    }

    #[test]
    fn gaze_vector_undoes_gaze_angles() {
        // Frame space: -Z forward. Looking right and up.
        let frame = [0.3, 0.2, -0.9];
        let length = (0.3f32 * 0.3 + 0.2 * 0.2 + 0.9 * 0.9).sqrt();
        let unity = [0.3 / length, 0.2 / length, 0.9 / length];
        assert!(close(&gaze_vector(gaze_angles(frame)), &unity));
        assert!(close(&gaze_vector([0.0, 0.0]), &[0.0, 0.0, 1.0]));
        // 1.0 is 45° to the right.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        assert!(close(&gaze_vector([1.0, 0.0]), &[half, 0.0, half]));
    }

    #[test]
    fn native_eyes_send_the_combined_gaze_and_one_eyelid() {
        let messages = native(&settings(), &sample());
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].0, "/tracking/eye/CenterVec");
        assert!(close(&messages[0].1, &gaze_vector([0.5, 0.6])));
        assert_eq!(messages[1].0, "/tracking/eye/EyesClosedAmount");
        // Lids 0.375 and 0.75 (VRCFT) average to 0.5625, three quarters of relaxed open.
        assert!(close(&messages[1].1, &[0.25]));
    }

    #[test]
    fn native_eyes_send_each_eye_when_independent() {
        let independent = Settings {
            independent_eyes: true,
            ..settings()
        };
        let messages = native(&independent, &sample());
        assert_eq!(messages[0].0, "/tracking/eye/LeftRightVec");
        assert!(close(&messages[0].1, &[gaze_vector([0.1, 0.2]), gaze_vector([0.3, 0.4])].concat()));
    }

    #[test]
    fn native_eyelids_ignore_widening() {
        let with_lids = |lids| native(&settings(), &Sample { lids, ..sample() })[1].1.clone();
        assert!(close(&with_lids([1.0; 2]), &[0.0]));
        assert!(close(&with_lids([0.75; 2]), &[0.0]));
        assert!(close(&with_lids([0.0; 2]), &[1.0]));
    }

    #[test]
    fn native_eyes_go_out_only_in_vrchat_mode_when_turned_on() {
        let on = Settings {
            native_eyes: true,
            ..settings()
        };
        // Off by default: nothing changes for avatars that follow the VRCFT parameters
        assert!(native_stream(&settings()).is_none());
        assert_eq!(native_stream(&on), Some(("auto", 9000)));
        assert!(native_stream(&Settings { sending: false, ..on.clone() }).is_none());
        for output in [OutputKind::LiveLink, OutputKind::FrameEyeOsc] {
            assert!(native_stream(&Settings { output, ..on.clone() }).is_none());
        }
        // Moving the stream ends the old one (it gets its own last neutral eyes)
        assert_ne!(native_stream(&on), native_stream(&Settings { port: Some(9001), ..on.clone() }));
        assert_eq!(native_stream(&on), native_stream(&Settings { lid_open: 0.85, ..on.clone() }));
    }

    #[test]
    fn losing_tracking_leaves_the_native_eyes_open_and_ahead() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port });
        output.refresh();
        send_native_neutral(&mut output, &settings()).unwrap();
        let receive = || {
            let mut buffer = [0u8; 256];
            let size = listener.recv(&mut buffer).unwrap();
            decode_osc(&buffer[..size])
        };
        let (addr, args) = receive();
        assert_eq!(addr, "/tracking/eye/CenterVec");
        assert_eq!(args, [OscType::Float(0.0), OscType::Float(0.0), OscType::Float(1.0)]);
        let (addr, args) = receive();
        assert_eq!(addr, "/tracking/eye/EyesClosedAmount");
        assert_eq!(args, [OscType::Float(0.0)]);
    }

    #[test]
    fn face_tracking_goes_out_only_in_vrchat_mode_when_turned_on() {
        let on = Settings {
            vrc_face_tracking: true,
            ..settings()
        };
        assert!(face_stream(&settings()).is_none());
        assert_eq!(face_stream(&on), Some(("auto", 9000)));
        assert!(face_stream(&Settings { sending: false, ..on.clone() }).is_none());
        for output in [OutputKind::LiveLink, OutputKind::FrameEyeOsc] {
            assert!(face_stream(&Settings { output, ..on.clone() }).is_none());
        }
        // Independent of native_eyes: both can be on (the blob wins on avatars with the Face Tracking section)
        assert_eq!(face_stream(&Settings { native_eyes: true, ..on.clone() }), face_stream(&on));
        assert_ne!(face_stream(&on), face_stream(&Settings { port: Some(9001), ..on.clone() }));
        assert_eq!(face_stream(&on), face_stream(&Settings { lid_open: 0.85, ..on.clone() }));
    }

    #[test]
    fn face_blob_takes_each_eye_as_sent_with_the_camera_and_brows() {
        // sample(): lids 0.375 / 0.75, gaze left (0.1, 0.2), right (0.3, 0.4)
        let plain = face_blob(&sample());
        assert_eq!((plain[9], plain[8]), (128, 0), "EyeClosedLeft / Right");
        assert_eq!((plain[5], plain[6]), (26, 51), "EyeLookInLeft / UpLeft");
        assert_eq!((plain[0], plain[2]), (77, 102), "EyeLookOutRight / UpRight");
        assert!(plain[10..].iter().all(|&key| key == 0), "no camera, no brows: nothing else");
        let full = Sample {
            camera: CameraValues {
                squint: [Some(0.2), None],
                pupil_dilation: [Some(1.0), Some(0.0)],
                pupil_diameter: [Some(8.0), Some(2.0)],
                cheek: [Some(0.4), None],
            },
            brows: Some([0.5, 1.0]),
            ..sample()
        };
        let blob = face_blob(&full);
        assert_eq!((blob[15], blob[14]), (51, 0), "EyeSquintLeft / Right");
        assert_eq!((blob[11], blob[13]), (255, 0), "left pupil dilated");
        assert_eq!((blob[10], blob[12]), (0, 255), "right pupil constricted");
        assert_eq!((blob[23], blob[25]), (128, 128), "BrowInnerUpLeft / OuterUpLeft");
        assert_eq!((blob[22], blob[24]), (255, 255), "BrowInnerUpRight / OuterUpRight");
        assert_eq!((blob[31], blob[30]), (102, 0), "CheekSquintLeft / Right");
        assert_eq!(blob[..10], plain[..10], "eyelids and gaze unchanged");
    }

    /// Every `/tracking/face/v1` blob among the datagrams waiting at `listener`.
    fn face_blobs(listener: &UdpSocket) -> Vec<Vec<u8>> {
        let mut blobs = Vec::new();
        while let Some(datagram) = receive(listener) {
            let (_, packet) = rosc::decoder::decode_udp(&datagram).unwrap();
            let OscPacket::Message(message) = packet else { panic!("not a message") };
            if message.addr == FACE_ADDRESS {
                let [rosc::OscType::Blob(blob)] = &message.args[..] else { panic!("not one blob: {:?}", message.args) };
                blobs.push(blob.clone());
            }
        }
        blobs
    }

    #[test]
    fn face_tracking_sends_a_blob_per_sample_and_a_neutral_one_when_the_eyes_stop() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let vrchat = Settings {
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let on = Settings {
            vrc_face_tracking: true,
            ..vrchat.clone()
        };
        let look = [(std::f32::consts::PI / 8.0).tan(), -(std::f32::consts::PI / 8.0).tan()];
        // Off: none
        let mut bridge = test_bridge(vrchat.clone());
        bridge.on_sample(reading(0, look, [1.0, 0.55])).unwrap();
        assert!(face_blobs(&listener).is_empty());
        // On: one per sample, the sample as sent, next to the VRCFT parameters
        bridge.apply(reload(&on)).unwrap();
        for index in 1..4 {
            bridge.on_sample(reading(index, look, [1.0, 0.55])).unwrap();
            let blobs = face_blobs(&listener);
            assert_eq!(blobs, [face_blob(bridge.latest.as_ref().unwrap()).to_vec()]);
            assert_eq!(blobs[0].len(), 102);
        }
        // Pausing sends one neutral blob, and nothing while paused
        bridge.apply(reload(&Settings { sending: false, ..on.clone() })).unwrap();
        assert_eq!(face_blobs(&listener), [vec![0u8; 102]]);
        bridge.on_sample(reading(4, look, [1.0, 0.55])).unwrap();
        assert!(face_blobs(&listener).is_empty());
        // Losing the eye data sends one too
        bridge.apply(reload(&on)).unwrap();
        bridge.on_sample(reading(5, look, [1.0, 0.55])).unwrap();
        assert_eq!(face_blobs(&listener).len(), 1);
        bridge.on_lost("test").unwrap();
        assert_eq!(face_blobs(&listener), [vec![0u8; 102]]);
    }

    #[test]
    fn steamlink_names_go_out_only_in_vrchat_mode_when_turned_on() {
        let on = Settings {
            steamlink_params: true,
            ..settings()
        };
        assert!(steamlink_stream(&settings()).is_none());
        assert_eq!(steamlink_stream(&on), Some(("auto", 9000)));
        assert!(steamlink_stream(&Settings { sending: false, ..on.clone() }).is_none());
        for output in [OutputKind::LiveLink, OutputKind::FrameEyeOsc] {
            assert!(steamlink_stream(&Settings { output, ..on.clone() }).is_none());
        }
        assert_ne!(steamlink_stream(&on), steamlink_stream(&Settings { port: Some(9001), ..on.clone() }));
    }

    #[test]
    fn losing_tracking_leaves_the_steamlink_eyes_open_and_ahead() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port });
        output.refresh();
        send_steamlink_neutral(&mut output).unwrap();
        let mut received = Vec::new();
        for _ in 0..12 {
            let mut buffer = [0u8; 256];
            let size = listener.recv(&mut buffer).unwrap();
            received.push(decode_osc(&buffer[..size]));
        }
        let value = |name: &str| {
            received
                .iter()
                .find(|(addr, _)| addr == &format!("/avatar/parameters/{name}"))
                .map(|(_, args)| args.clone())
                .unwrap()
        };
        for name in ["LeftEyeX", "LeftEyeY", "RightEyeX", "RightEyeY", "LeftEyeLid", "RightEyeLid"] {
            assert_eq!(value(name), [OscType::Float(0.0)], "{name}");
        }
        assert_eq!(value("LeftEyeSqueezeToggle"), [OscType::Int(0)]);
        assert_eq!(value("RightEyeLidExpandedSqueeze"), [OscType::Float(0.8)]);
    }

    #[test]
    fn empty_prefix_sends_bare_names() {
        let messages = sent(&Settings {
            prefix: String::new(),
            ..settings()
        });
        assert_eq!(messages[0].0, "/avatar/parameters/EyeTrackingActive");
        assert_eq!(messages[1].0, "/avatar/parameters/v2/EyeLeftX");
    }

    fn steamlink() -> Settings {
        Settings {
            steamlink_params: true,
            ..settings()
        }
    }

    #[test]
    fn steamlink_names_are_off_by_default() {
        assert!(!Settings::default().steamlink_params);
        let messages = sent(&settings());
        assert_eq!(messages.len(), 9);
        assert!(messages.iter().all(|(addr, _)| addr.starts_with("/avatar/parameters/FT/")));
    }

    #[test]
    fn steamlink_names_come_after_the_vrcft_ones_as_steam_link_sends_them() {
        let messages = sent(&steamlink());
        // The VRCFT ones are unchanged
        assert_eq!(messages[..9], sent(&settings())[..]);
        // sample(): gaze left (0.1, 0.2), right (0.3, 0.4); eyelids 0.375 (half closed) and 0.75 (relaxed open)
        let f = OscType::Float;
        let i = OscType::Int;
        let expected = [
            ("LeftEyeX", f(0.1)),
            ("LeftEyeY", f(-0.2)),
            ("RightEyeX", f(0.3)),
            ("RightEyeY", f(-0.4)),
            ("RightEyeLid", f(0.0)),
            ("RightEyeLidExpandedSqueeze", f(0.8)),
            ("RightEyeSqueezeToggle", i(0)),
            ("RightEyeWidenToggle", i(1)),
            ("LeftEyeLid", f(0.5)),
            ("LeftEyeLidExpandedSqueeze", f(0.8)),
            ("LeftEyeSqueezeToggle", i(0)),
            ("LeftEyeWidenToggle", i(1)),
        ]
        .map(|(name, value)| (format!("/avatar/parameters/{name}"), value));
        assert_eq!(messages[9..], expected);
        // On the wire: the toggles are int32, the rest float32, one value each
        for (addr, value) in &messages[9..] {
            let bytes = rosc_encode(addr, &[*value]);
            let tag = if addr.ends_with("Toggle") { b",i\0\0" } else { b",f\0\0" };
            assert!(bytes.windows(4).any(|window| window == tag), "{addr}");
        }
    }

    #[test]
    fn steamlink_eyelids_are_how_closed_the_eye_is() {
        // Relaxed open and widened: open; shut: 1; in between, evenly
        assert_eq!(steamlink_closed(0.75), 0.0);
        assert_eq!(steamlink_closed(1.0), 0.0);
        assert_eq!(steamlink_closed(0.0), 1.0);
        assert_eq!(steamlink_closed(0.375), 0.5);
        assert!((steamlink_closed(0.15) - 0.8).abs() < 1e-6);
        // Over half closed: squeezed, as Steam Link sends it
        let shut = Sample {
            lids: [0.15, 0.0],
            ..sample()
        };
        let messages = steamlink_messages(shut.gaze, shut.lids);
        let value = |name: &str| {
            messages
                .iter()
                .find(|(addr, _)| addr == &format!("/avatar/parameters/{name}"))
                .map(|(_, value)| value.clone())
                .unwrap()
        };
        assert_eq!(value("RightEyeLid"), OscType::Float(1.0));
        assert_eq!(value("RightEyeLidExpandedSqueeze"), OscType::Float(0.0));
        assert_eq!(value("RightEyeSqueezeToggle"), OscType::Int(1));
        assert_eq!(value("LeftEyeSqueezeToggle"), OscType::Int(1));
        assert_eq!(value("LeftEyeLidExpandedSqueeze"), OscType::Float(0.0));
        assert_eq!(value("LeftEyeWidenToggle"), OscType::Int(1));
    }

    #[test]
    fn steamlink_names_ignore_the_prefix() {
        for prefix in ["", "/Custom"] {
            let messages = sent(&Settings {
                prefix: prefix.into(),
                ..steamlink()
            });
            assert_eq!(messages[9].0, "/avatar/parameters/LeftEyeX");
            assert_eq!(messages[20].0, "/avatar/parameters/LeftEyeWidenToggle");
        }
    }

    #[test]
    fn steamlink_names_go_out_with_each_sample() {
        // A real socket: one datagram per message, the Steam Link names among them
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port });
        output.refresh();
        for (addr, arg) in osc_messages(&steamlink(), &sample()) {
            output.send(&addr, &[arg]).unwrap();
        }
        let mut buffer = [0u8; 256];
        let mut received = Vec::new();
        while let Ok(size) = listener.recv(&mut buffer) {
            received.push(decode_osc(&buffer[..size]));
            if received.len() == 21 {
                break;
            }
        }
        assert_eq!(received.len(), 21);
        assert!(received.contains(&("/avatar/parameters/RightEyeY".into(), vec![OscType::Float(-0.4)])));
        assert!(received.contains(&("/avatar/parameters/LeftEyeSqueezeToggle".into(), vec![OscType::Int(0)])));
    }

    #[test]
    fn every_message_goes_out_byte_for_byte_as_rosc_encoded_it() {
        // Every builder, with the settings that change the addresses and arguments, without and with the camera
        let camera = CameraValues {
            squint: [Some(0.2), None],
            pupil_dilation: [Some(0.5), Some(1.0)],
            pupil_diameter: [Some(4.0), Some(12.0)],
            cheek: [Some(0.3), None],
        };
        let one = |list: Vec<(String, OscType)>| list.into_iter().map(|(addr, value)| (addr, vec![value]));
        let mut messages: Vec<(String, Vec<OscType>)> = Vec::new();
        for settings in [
            settings(),
            steamlink(),
            Settings { prefix: String::new(), ..steamlink() },
            Settings { prefix: "/x".into(), ..settings() },
            Settings { eye_tracking_active: ActiveType::Float, ..settings() },
            Settings { pupil_bits: 4, ..settings() },
            Settings { independent_eyes: true, ..settings() },
        ] {
            for sample in [sample(), Sample { camera, ..sample() }] {
                messages.extend(one(osc_messages(&settings, &sample)));
                messages.extend(one(pupil_messages(&settings, &sample.camera)));
                let dilation = pupil_dilation(&sample.camera);
                messages.extend(one(PupilBits::default().messages(&settings, dilation, Instant::now())));
                messages.extend(native_messages(&settings, sample.gaze, sample.lids));
            }
            messages.extend(one(squint_release(&settings, [true; 2], [None; 2])));
            messages.extend(one(cheek_release(&settings, [true; 2], [None; 2])));
            messages.extend(one(active_message(&settings, false).into_iter().collect()));
        }
        messages.extend(one(steamlink_messages([0.0; 6], [LID_RELAXED; 2])));
        assert!(messages.len() > 300, "{}", messages.len());
        let mut packet = Vec::new();
        for (addr, args) in &messages {
            osc::encode(addr, args, &mut packet);
            assert_eq!(packet, rosc_encode(addr, args), "{addr} {args:?}");
        }
        // And through a real socket, as the sender sends them: one datagram each, the same bytes
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port });
        output.refresh();
        let mut buffer = [0u8; 256];
        for (addr, args) in messages.iter().take(60) {
            output.send(addr, args).unwrap();
            let size = listener.recv(&mut buffer).unwrap();
            assert_eq!(buffer[..size], rosc_encode(addr, args), "{addr}");
        }
    }

    #[test]
    fn each_output_has_its_default_port() {
        assert_eq!(settings().port(), 9000);
        assert_eq!(Settings { port: Some(9100), ..settings() }.port(), 9100);
        assert!(Target::of(&settings()) == Target::SteamLink { port: 9000 });
        let livelink = Settings {
            output: OutputKind::LiveLink,
            ..settings()
        };
        assert_eq!(livelink.port(), 11111);
        assert_eq!(Settings { port: Some(11112), ..livelink.clone() }.port(), 11112);
        assert!(Target::of(&livelink) == Target::SteamLink { port: 11111 });
    }

    #[test]
    fn stopping_or_moving_the_vrchat_stream_is_noticed() {
        let base = settings();
        let paused = Settings {
            sending: false,
            ..settings()
        };
        let module = Settings {
            output: OutputKind::FrameEyeOsc,
            ..settings()
        };
        let moved = Settings {
            port: Some(9001),
            ..settings()
        };
        assert!(vrchat_stream(&base).is_some());
        assert!(vrchat_stream(&paused).is_none() && vrchat_stream(&module).is_none());
        assert_ne!(vrchat_stream(&base), vrchat_stream(&moved));
        let tweaked = Settings {
            lid_open: 0.85,
            ..settings()
        };
        assert_eq!(vrchat_stream(&base), vrchat_stream(&tweaked));
        // The same for LiveLink
        let livelink = Settings {
            output: OutputKind::LiveLink,
            ..settings()
        };
        assert_eq!(livelink_stream(&livelink), Some(("auto", 11111)));
        assert!(livelink_stream(&base).is_none() && livelink_stream(&module).is_none());
        assert!(livelink_stream(&Settings { sending: false, ..livelink.clone() }).is_none());
        assert_ne!(livelink_stream(&livelink), livelink_stream(&Settings { port: Some(11112), ..livelink.clone() }));
        assert_eq!(livelink_stream(&livelink), livelink_stream(&Settings { lid_open: 0.85, ..livelink.clone() }));
        // LiveLink is not VRChat: no EyeTrackingActive stream to end
        assert!(vrchat_stream(&livelink).is_none());
    }

    #[test]
    fn lid_calibration_reset_starts_over_from_lid_open() {
        let mut calibration = LidCalibration::load(None, 0.80);
        for i in 0..90 * 30 {
            calibration.observe([0.90 + wobble(i); 2]);
        }
        calibration.reset(0.80);
        assert_eq!(calibration.relaxed, [0.80; 2]);
        assert!(calibration.histograms.iter().flatten().all(|weight| *weight == 0.0));
    }

    #[test]
    fn filters_take_new_parameters_without_losing_state() {
        let mut smoother = Smoother::new(&settings());
        let mut lids = [0.75; 2];
        let mut gaze = [0.0; 6];
        apply(&mut smoother, 0.0, &mut gaze, &mut lids, false);
        smoother.configure(&Settings {
            lid_min_cutoff: 10.0,
            gaze_deadzone: 0.0,
            ..settings()
        });
        assert_eq!(smoother.lids[0].min_cutoff, 10.0);
        assert_eq!(smoother.deadzones[0].width, 0.0);
        assert_eq!(smoother.lids[0].value, Some(0.75));
    }

    /// A file shaped like the eye server's shared memory of one version: zeroed (a zeroed glibc mutex is an unlocked
    /// default one), initialized, with nothing published yet. Removed when dropped.
    struct FakeShm {
        path: PathBuf,
    }

    impl FakeShm {
        fn new(name: &str, version: u32, size: usize) -> Self {
            let mut bytes = vec![0u8; size];
            bytes[0..4].copy_from_slice(&version.to_le_bytes());
            bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
            Self::with(name, &bytes)
        }

        fn with(name: &str, bytes: &[u8]) -> Self {
            let path = std::env::temp_dir().join(format!("frameeyeosc-test-{}-{name}", std::process::id()));
            fs::write(&path, bytes).unwrap();
            Self { path }
        }

        fn bytes(&self) -> Vec<u8> {
            fs::read(&self.path).unwrap()
        }
    }

    impl Drop for FakeShm {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    // A sample record's floats, from the gaze (0x0d) to the last extra value (ending at 0xa1).
    const RECORD_FLOATS: usize = 37;

    /// Write a record at `base` the way the eye server lays it out (offsets written out, not taken from the struct):
    /// producer state, sample time, then the floats in order, each `seed` plus its index / 100.
    fn write_record(bytes: &mut [u8], base: usize, state: u32, seed: f32) {
        bytes[base..base + 4].copy_from_slice(&state.to_le_bytes());
        bytes[base + 5..base + 0x0d].copy_from_slice(&(100.0 + f64::from(seed)).to_le_bytes());
        for i in 0..RECORD_FLOATS {
            let offset = base + 0x0d + 4 * i;
            bytes[offset..offset + 4].copy_from_slice(&(seed + i as f32 / 100.0).to_le_bytes());
        }
    }

    /// The sample `write_record` writes.
    fn record_sample(seed: f32) -> EyeData {
        let value = |i: usize| seed + i as f32 / 100.0;
        let vector = |i: usize| [value(i), value(i + 1), value(i + 2)];
        EyeData {
            sample_time: 100.0 + f64::from(seed),
            gaze: [vector(0), vector(3)],
            gaze_covariance: [vector(6), vector(9)],
            fixation_point: vector(12),
            pre_fusion_gaze: [vector(15), vector(18)],
            pre_fusion_covariance: [vector(21), vector(24)],
            openness: [value(27), value(28)],
            extra: std::array::from_fn(|i| value(29 + i)),
        }
    }

    fn decode_at(bytes: &[u8], offset: usize) -> Next {
        assert!(offset + size_of::<EyeDataMmap>() <= bytes.len());
        decode(unsafe { ptr::read_unaligned(bytes.as_ptr().add(offset).cast::<EyeDataMmap>()) })
    }

    #[test]
    fn shm_versions_have_their_layouts() {
        assert_eq!(shm_layout(4).unwrap().eye_data, 0x152);
        assert_eq!(shm_layout(4).unwrap().size, 0x4f21a);
        assert_eq!(shm_layout(5).unwrap().eye_data, 0x157);
        assert_eq!(shm_layout(5).unwrap().size, 0x4f21f);
        assert_eq!(
            shm_layout(6).unwrap_err(),
            "unsupported eye shared-memory version 6; supported: 4, 5"
        );
    }

    #[test]
    fn records_decode_at_each_versions_offset() {
        for layout in SHM_LAYOUTS {
            let mut bytes = vec![0u8; layout.size];
            write_record(&mut bytes, layout.eye_data, 1, 0.25);
            match decode_at(&bytes, layout.eye_data) {
                Next::Sample(data) => assert_eq!(data, record_sample(0.25), "version {}", layout.version),
                _ => panic!("version {}: no sample", layout.version),
            }
            // Read at the other version's offset, it is not the sample: the offsets really differ.
            let other = SHM_LAYOUTS.iter().find(|other| other.version != layout.version).unwrap();
            assert!(!matches!(decode_at(&bytes, other.eye_data), Next::Sample(data) if data == record_sample(0.25)));
            write_record(&mut bytes, layout.eye_data, 0, 0.25);
            assert!(matches!(decode_at(&bytes, layout.eye_data), Next::Stopped));
        }
    }

    /// The start of /dev/shm/eye-server.mmap as the version-5 eye server left it (SteamOS 0.4.3, 2026-10-02, headset
    /// off); everything after it was zero.
    const V5_SNAPSHOT: [&str; 11] = [
        "050000000100000000000000010000000000000000000000900000000000000000000000000000000000000000000000",
        "000000000000000083030000010000000000000000000000010000000000000000000000900000000000000000000000",
        "00000000000000000000000000000000000000000d00000000000000009da24e3919ef4a40dc0ed63d8de469beaaa6a9",
        "bf2d01000000e141537972fe4a40feafc23dcc7b72be3981a9bf2e01000000bef697a0b0084b407900da3d9ede6fbe39",
        "9fa9bf2d01000000e594ca25df164b40e2e0a43da00d6ebe1439a9bf2e010000002ade1c3c006f4a4082fcc9bdbbfeaf",
        "be4417a6bf2d01000000c955b56f317e4a404969aebdba5babbe4188a6bf2e010000003ed8e33725a94a4056b62f3c4b",
        "9fcfbeaf3caabf2d0100000030430c0952b64a4013f2053cf79acdbe842faabf2e010000040000000400000000000000",
        "b44200ffffffff01000000001e362ef09dfe4c4072396fbda75602bde26e7fbf738279bda35102bd0e657fbf6078f93b",
        "a31bda3bc135d53b88bdc03ba31bda3b362fa93b84e9bebf85a34bbfd58ac7c18ce706bec046583c9c1d7abf0008b939",
        "4ae889bd69727cbf6078f93b51b56b3cc135d53b88bdc03b16f44a3c362fa93b9fc0fc3e0000803f34f2e53cbbf41d3d",
        "068bd43d7eb6a6bd53d9923bec77c73bb84cfe3b957fb13b",
    ];

    #[test]
    fn real_version_5_file_decodes() {
        let mut bytes = vec![0u8; 0x4f21f];
        let prefix: Vec<u8> = V5_SNAPSHOT
            .concat()
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        bytes[..prefix.len()].copy_from_slice(&prefix);
        let shm = FakeShm::with("real-v5", &bytes);
        let source = EyeSource::open_at(&shm.path).unwrap();
        assert_eq!(source.layout.version, 5);
        let Next::Sample(data) = decode_at(&bytes, source.layout.eye_data) else {
            panic!("no sample");
        };
        assert_eq!(data.sample_time, 57.989194891513975);
        let length = |gaze: &[f32; 3]| gaze.iter().map(|value| value * value).sum::<f32>().sqrt();
        for gaze in &data.gaze {
            assert!((length(gaze) - 1.0).abs() < 1e-3, "{gaze:?}");
            assert!(gaze[2] < -0.9, "looks ahead (-Z): {gaze:?}");
        }
        // Before fusion the gaze is only about unit length, in version 4 too (0.99-1.00 in a worn recording).
        for gaze in &data.pre_fusion_gaze {
            assert!((0.95..1.001).contains(&length(gaze)), "{gaze:?}");
            assert!(gaze[2] < -0.9, "looks ahead (-Z): {gaze:?}");
        }
        assert_eq!(data.openness, [0.49365708, 1.0]);
        assert!(data.gaze_covariance.iter().flatten().all(|value| (0.0..0.05).contains(value)));
        assert!(data.fixation_point[2] < 0.0);
        // Opening wrote nothing into the file.
        drop(source);
        assert_eq!(shm.bytes(), bytes);
    }

    #[test]
    fn unknown_or_short_shared_memory_is_refused_untouched() {
        let unknown = FakeShm::new("v6", 6, 0x4f21f);
        let before = unknown.bytes();
        let error = EyeSource::open_at(&unknown.path).err().unwrap().to_string();
        assert!(error.starts_with("unsupported eye shared-memory version 6; supported: 4"), "{error}");
        assert_eq!(unknown.bytes(), before);

        // A version-5 file of the version-4 size can't hold the version-5 record and images.
        let short = FakeShm::new("v5-short", 5, 0x4f21a);
        let error = EyeSource::open_at(&short.path).err().unwrap().to_string();
        assert!(error.ends_with("shared memory is too small"), "{error}");

        let uninitialized = FakeShm::new("v5-uninit", 5, 0x4f21f);
        let mut bytes = uninitialized.bytes();
        bytes[4] = 0;
        fs::write(&uninitialized.path, &bytes).unwrap();
        let error = EyeSource::open_at(&uninitialized.path).err().unwrap().to_string();
        assert_eq!(error, "eye shared memory is not initialized");
    }

    #[test]
    fn reader_follows_the_sequence_and_only_sets_the_request() {
        for layout in SHM_LAYOUTS {
            let version = layout.version;
            let shm = FakeShm::new(&format!("v{version}-protocol"), version, layout.size);
            let mut expected = shm.bytes();
            let mut source = EyeSource::open_at(&shm.path).unwrap();

            // Nothing published: the reader waits, and all it changed is metadata_requested (the mutex is unlocked
            // again).
            assert!(matches!(source.next(Duration::from_millis(10)).unwrap(), Next::Waiting));
            expected[0x3c] = 1;
            assert_eq!(shm.bytes(), expected, "version {version}");

            // A stand-in for the eye server, through its own mapping: once a sample is requested, it writes the
            // record, bumps the sequence, clears the request and wakes the reader.
            let file = OpenOptions::new().read(true).write(true).open(&shm.path).unwrap();
            let mut server = unsafe { MmapOptions::new().len(layout.size).map_mut(&file).unwrap() };
            server[0x3c] = 0;
            let eye_data = layout.eye_data;
            let publisher = std::thread::spawn(move || {
                while unsafe { ptr::read_volatile(server.as_ptr().add(0x3c).cast::<u32>()) } == 0 {
                    std::thread::yield_now();
                }
                write_record(&mut server, eye_data, 1, 0.5);
                let base = server.as_mut_ptr();
                let sequence = unsafe { base.add(0x38).cast::<u32>() };
                unsafe {
                    ptr::write_volatile(sequence, ptr::read_volatile(sequence) + 1);
                    ptr::write_volatile(base.add(0x3c).cast::<u32>(), 0);
                    libc::syscall(libc::SYS_futex, sequence, libc::FUTEX_WAKE, i32::MAX);
                }
                server
            });
            let next = source.next(Duration::from_secs(5)).unwrap();
            drop(publisher.join().unwrap());
            match next {
                Next::Sample(data) => assert_eq!(data, record_sample(0.5), "version {version}"),
                _ => panic!("version {version}: no sample"),
            }

            // The same sequence again: no new sample, though the record is still there.
            assert!(matches!(source.next(Duration::from_millis(10)).unwrap(), Next::Waiting));
            write_record(&mut expected, eye_data, 1, 0.5);
            expected[0x38] = 1;
            expected[0x3c] = 1;
            assert_eq!(shm.bytes(), expected, "version {version}");
        }
    }

    #[test]
    fn reader_keeps_trying_and_logs_each_reason_once() {
        let shm = FakeShm::new("reader", 6, 0x4f21f);
        let unsupported = shm.bytes();
        fs::remove_file(&shm.path).unwrap();
        let start = Instant::now();
        let at = |seconds: u32| start + REOPEN_INTERVAL * seconds;
        let mut reader = EyeReader::new(&shm.path, start);

        // Missing (SteamVR not started yet): said once, with the path, and tried again each interval.
        let line = reader.open_if_due(at(0)).unwrap();
        assert!(line.starts_with("Can't read eye data (") && line.ends_with("; retrying every 1 s"), "{line}");
        let error = reader.error.clone().unwrap();
        assert!(error.starts_with(&format!("{}: ", shm.path.display())), "{error}");
        assert_eq!(reader.open_if_due(at(0)), None);
        assert_eq!(reader.next_open, at(1));
        assert_eq!(reader.open_if_due(at(1)), None);
        assert_eq!(reader.next_open, at(2));
        assert_eq!(reader.error.as_deref(), Some(error.as_str()));

        // A version this doesn't know: a new reason, so said again, and the file is left untouched.
        fs::write(&shm.path, &unsupported).unwrap();
        let line = reader.open_if_due(at(2)).unwrap();
        assert!(line.contains("unsupported eye shared-memory version 6; supported: 4"), "{line}");
        assert_eq!(reader.open_if_due(at(3)), None);
        assert!(reader.source.is_none());
        assert!(reader.error.as_deref().unwrap().starts_with("unsupported eye shared-memory version 6"));
        assert_eq!(shm.bytes(), unsupported);

        // Readable: opened at the next try, and the reason is gone.
        let readable = FakeShm::new("reader", 5, 0x4f21f);
        assert_eq!(readable.path, shm.path);
        assert_eq!(reader.open_if_due(at(3) + POLL), None);
        let line = reader.open_if_due(at(4)).unwrap();
        assert_eq!(line, format!("Reading {} (version 5)", shm.path.display()));
        assert!(reader.source.is_some());
        assert_eq!(reader.error, None);
        assert_eq!(reader.open_if_due(at(5)), None);

        // Let go of (replaced): opened again right away, and said again.
        reader.close(at(5));
        assert!(reader.source.is_none());
        assert_eq!(reader.open_if_due(at(5)), Some(line));
    }

    /// Publish a sample through the eye server's `server` mapping the way the eye server does, without the lock: write
    /// the record, bump the sequence, clear the request. The caller wakes the readers.
    fn publish(server: &mut [u8], eye_data: usize, seed: f32) {
        write_record(server, eye_data, 1, seed);
        let base = server.as_mut_ptr();
        unsafe {
            let sequence = base.add(0x38).cast::<u32>();
            ptr::write_volatile(sequence, ptr::read_volatile(sequence).wrapping_add(1));
            ptr::write_volatile(base.add(0x3c).cast::<u32>(), 0);
        }
    }

    fn wake(server: &mut [u8]) {
        unsafe { libc::syscall(libc::SYS_futex, server.as_mut_ptr().add(0x38), libc::FUTEX_WAKE, i32::MAX) };
    }

    #[test]
    fn a_sample_published_while_busy_is_read_at_once_and_skips_are_counted() {
        let layout = SHM_LAYOUTS[1];
        // A record is already there when frameeyeosc starts (sequence 5, nothing requested)
        let mut bytes = vec![0u8; layout.size];
        bytes[0..4].copy_from_slice(&5u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
        bytes[0x38..0x3c].copy_from_slice(&5u32.to_le_bytes());
        write_record(&mut bytes, layout.eye_data, 1, 0.1);
        let shm = FakeShm::with("pipeline", &bytes);
        let mut source = EyeSource::open_at(&shm.path).unwrap();
        let file = OpenOptions::new().read(true).write(true).open(&shm.path).unwrap();
        let mut server = unsafe { MmapOptions::new().len(layout.size).map_mut(&file).unwrap() };

        // The first call doesn't return the stale record; it requests a sample and waits for a new one.
        assert!(matches!(source.next(Duration::from_millis(10)).unwrap(), Next::Waiting));
        assert_eq!(server[0x3c], 1);
        publish(&mut server, layout.eye_data, 0.2);
        wake(&mut server);
        assert!(matches!(source.next(Duration::from_secs(1)).unwrap(), Next::Sample(data) if data == record_sample(0.2)));
        // The next one is requested in the same lock the sample was read in, before the next call
        assert_eq!(server[0x3c], 1);
        assert_eq!(source.take_missed(), 0);

        // Published while that sample was processed (nobody woken, as when the wake came before the next wait): read at
        // once, without waiting for the one after
        publish(&mut server, layout.eye_data, 0.3);
        let start = Instant::now();
        assert!(matches!(source.next(Duration::from_secs(1)).unwrap(), Next::Sample(data) if data == record_sample(0.3)));
        assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
        assert_eq!(server[0x3c], 1);

        // Two published while busy (another client asked for them too): the newer is read, the older counted as missed
        publish(&mut server, layout.eye_data, 0.4);
        publish(&mut server, layout.eye_data, 0.5);
        assert!(matches!(source.next(Duration::from_secs(1)).unwrap(), Next::Sample(data) if data == record_sample(0.5)));
        assert_eq!(source.take_missed(), 1);
        assert_eq!(source.take_missed(), 0);
        // Nothing new: waits again
        assert!(matches!(source.next(Duration::from_millis(10)).unwrap(), Next::Waiting));

        // The sequence starting over (a jump back, or one too large) is not counted as missed
        unsafe { ptr::write_volatile(server.as_mut_ptr().add(0x38).cast::<u32>(), 2) };
        assert!(matches!(source.next(Duration::from_secs(1)).unwrap(), Next::Sample(_)));
        unsafe { ptr::write_volatile(server.as_mut_ptr().add(0x38).cast::<u32>(), 2 + MAX_MISSED_JUMP + 1) };
        assert!(matches!(source.next(Duration::from_secs(1)).unwrap(), Next::Sample(_)));
        assert_eq!(source.take_missed(), 0);

        // Only the lock, the request and nothing else was written: the file is what the test wrote, with the request set
        let mut expected = bytes.clone();
        write_record(&mut expected, layout.eye_data, 1, 0.5);
        expected[0x38..0x3c].copy_from_slice(&(2 + MAX_MISSED_JUMP + 1).to_le_bytes());
        expected[0x3c] = 1;
        drop(server);
        assert_eq!(shm.bytes(), expected);
    }

    /// Run the eye server as read off its disassembly for `frames` frames of 11.1 ms (90 a second), next to a reader
    /// that takes `processing` over each sample; returns (samples read, samples the server published). Each frame the
    /// server locks metadata_mutex and, only if a sample was requested by then, writes the record, bumps the sequence
    /// and clears the request; then it unlocks and wakes the readers, `wake_delay` late (the reader's thread woken late,
    /// as on a busy headset).
    fn run_paced(frames: u32, wake_delay: Duration, processing: Duration) -> (u32, u32) {
        let layout = SHM_LAYOUTS[1];
        let shm = FakeShm::new("paced", 5, layout.size);
        let mut source = EyeSource::open_at(&shm.path).unwrap();
        let file = OpenOptions::new().read(true).write(true).open(&shm.path).unwrap();
        let mut server = unsafe { MmapOptions::new().len(layout.size).map_mut(&file).unwrap() };
        // The mutex is a process-private one in this file, so the server locks it at the reader's own address
        let mutex = unsafe { source.map.as_mut_ptr().add(0x08) } as usize;
        let frame = Duration::from_secs(1) / 90;
        let publisher = std::thread::spawn(move || {
            let mutex = mutex as *mut libc::pthread_mutex_t;
            let start = Instant::now();
            let mut published = 0;
            for i in 1..=frames {
                if let Some(wait) = (start + frame * i).checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                assert_eq!(unsafe { libc::pthread_mutex_lock(mutex) }, 0);
                let requested = unsafe { ptr::read_volatile(server.as_ptr().add(0x3c).cast::<u32>()) } != 0;
                if requested {
                    publish(&mut server, layout.eye_data, i as f32);
                    published += 1;
                }
                unsafe { libc::pthread_mutex_unlock(mutex) };
                if requested {
                    std::thread::sleep(wake_delay);
                    wake(&mut server);
                }
            }
            published
        });
        let mut read = 0;
        loop {
            match source.next(Duration::from_millis(100)).unwrap() {
                Next::Sample(_) => {
                    read += 1;
                    std::thread::sleep(processing);
                }
                Next::Waiting if publisher.is_finished() => break,
                Next::Waiting => {}
                Next::Stopped => panic!("stopped"),
            }
        }
        let published = publisher.join().unwrap();
        assert_eq!(source.take_missed(), 0, "the only reader misses nothing the server published");
        (read, published)
    }

    #[test]
    fn a_reader_slower_than_a_frame_still_gets_every_sample() {
        // 8 ms to wake up and 7 ms over each sample: 15 ms from one sample being published to the reader asking for the
        // next, more than a frame. Asking only then, the server skipped every other frame (about 45 of 90 read); asked
        // for while the sample is copied out, every frame is published and read.
        let frames = 90;
        let (read, published) = run_paced(frames, Duration::from_millis(8), Duration::from_millis(7));
        eprintln!("read {read} of {frames} frames ({published} published)");
        assert_eq!(read, published);
        assert!(read >= frames * 85 / 100, "read {read} of {frames} frames");
    }

    #[test]
    fn a_replaced_or_rewritten_shared_memory_is_stale_and_left_alone() {
        let shm = FakeShm::new("stale", 5, 0x4f21f);
        let mut source = EyeSource::open_at(&shm.path).unwrap();
        assert!(!source.is_stale());

        // The same file rewritten as a version this doesn't know: stale, and nothing is written to it any more.
        let file = OpenOptions::new().write(true).open(&shm.path).unwrap();
        std::os::unix::fs::FileExt::write_all_at(&file, &6u32.to_le_bytes(), 0).unwrap();
        let before = shm.bytes();
        assert!(source.is_stale());
        assert!(matches!(source.next(Duration::from_millis(10)).unwrap(), Next::Stopped));
        assert_eq!(shm.bytes(), before);

        // Back to version 5, then replaced by a new file at the same path.
        std::os::unix::fs::FileExt::write_all_at(&file, &5u32.to_le_bytes(), 0).unwrap();
        assert!(!source.is_stale());
        fs::remove_file(&shm.path).unwrap();
        assert!(source.is_stale());
        let _replacement = FakeShm::new("stale", 5, 0x4f21f);
        assert!(source.is_stale());
    }

    #[test]
    fn status_keeps_the_last_error() {
        // The last problem logged, with its time, until another one replaces it
        let log = status::ErrorLog::new();
        assert_eq!(log.last(), None);
        let at = std::time::UNIX_EPOCH + Duration::from_millis(1_791_200_000_250);
        log.note("Can't send OSC to 192.168.0.60:9000 yet (Network is unreachable (os error 101))", at);
        log.note("No Steam Link connection found; waiting for one", at + Duration::from_secs(5));
        let last = log.last().unwrap();
        assert_eq!(last.text, "No Steam Link connection found; waiting for one");
        assert_eq!(last.time, 1_791_200_005.25);
        assert_eq!(
            serde_json::to_value(&last).unwrap(),
            serde_json::json!({"text": "No Steam Link connection found; waiting for one", "time": 1_791_200_005.25})
        );
        // status.json carries frameeyeosc's (null before the first)
        let bridge = test_bridge(settings());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json.as_object().unwrap().contains_key("last_error"));
        status::log_error("Could not save /nowhere/calibration: No such file or directory (os error 2)");
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json["last_error"]["text"].is_string() && json["last_error"]["time"].as_f64().unwrap() > 1.7e9, "{json}");
    }

    #[test]
    fn status_file_replaces_longer_records_and_recovers_after_its_directory_is_removed() {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-status-test-{}", std::process::id()));
        let path = dir.join("status.json");
        let mut file = StatusFile::new(path.clone());
        let bridge = test_bridge(settings());
        let error = "read error ".repeat(1000);
        let mut status = bridge.status(Some(&error), None);
        file.write(&status);
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&status).unwrap());
        status.source_error = None;
        status.raw = None;
        status.sent = None;
        file.write(&status);
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&status).unwrap());
        assert!(!path.with_extension("json.tmp").exists());
        // Removing the runtime directory is allowed: the next write recreates it with the same atomic replacement.
        fs::remove_dir_all(&dir).unwrap();
        file.write(&status);
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&status).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn status_says_why_eye_data_cant_be_read() {
        let bridge = test_bridge(settings());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json["source_error"].is_null());
        let error = "unsupported eye shared-memory version 6; supported: 4, 5";
        let json = serde_json::to_value(bridge.status(Some(error), None)).unwrap();
        assert_eq!(json["source_error"], error);
    }

    #[test]
    fn dominant_eye_is_read_only_from_states_it_knows() {
        let read = |flag: u8, eye: i32| {
            let [a, b, c, d] = eye.to_le_bytes();
            parse_dominant_eye([flag, a, b, c, d])
        };
        // As read off the headset: off, on with the left eye, on with the right eye
        assert_eq!(read(0, -1), Some(None));
        assert_eq!(read(1, 0), Some(Some(DominantEye::Left)));
        assert_eq!(read(1, 1), Some(Some(DominantEye::Right)));
        // Off, whichever eye was picked before
        assert_eq!(read(0, 0), Some(None));
        assert_eq!(read(0, 1), Some(None));
        // Anything else is not trusted: on without an eye, other flags or eyes, halves of two states
        assert_eq!(read(1, -1), None);
        assert_eq!(read(2, 1), None);
        assert_eq!(read(1, 2), None);
        assert_eq!(parse_dominant_eye([1, 0xff, 0xff, 0, 0]), None);
        assert_eq!(parse_dominant_eye([1, 1, 0xff, 0xff, 0xff]), None);
        assert_eq!(parse_dominant_eye([0xff; 5]), None);
    }

    #[test]
    fn dominant_eye_is_read_without_writing_and_only_in_version_5() {
        // The real version-5 file has the setting off
        let mut bytes = vec![0u8; 0x4f21f];
        let prefix: Vec<u8> = V5_SNAPSHOT
            .concat()
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        bytes[..prefix.len()].copy_from_slice(&prefix);
        assert_eq!(bytes[0x152..0x157], [0x00, 0xff, 0xff, 0xff, 0xff]);
        let shm = FakeShm::with("dominant-v5", &bytes);
        let start = Instant::now();
        let mut reader = EyeReader::new(&shm.path, start);
        assert!(reader.open_if_due(start).is_some());
        assert_eq!(reader.source.as_ref().unwrap().dominant_eye(), Some(None));
        assert_eq!(reader.refresh_dominant_eye(), None);
        assert_eq!(reader.dominant_eye, None);

        // Turned on in SteamVR with the right eye, then the left one: said once each
        let file = OpenOptions::new().write(true).open(&shm.path).unwrap();
        let set = |value: [u8; 5]| std::os::unix::fs::FileExt::write_all_at(&file, &value, 0x152).unwrap();
        set([1, 1, 0, 0, 0]);
        let line = reader.refresh_dominant_eye().unwrap();
        assert_eq!(line, "Track Dominant Eye Only is on: the Frame tracks the right eye alone");
        assert_eq!(reader.dominant_eye, Some(DominantEye::Right));
        assert_eq!(reader.refresh_dominant_eye(), None);
        set([1, 0, 0, 0, 0]);
        assert!(reader.refresh_dominant_eye().unwrap().contains("left eye"));
        assert_eq!(reader.dominant_eye, Some(DominantEye::Left));
        // Caught halfway through a change: the last state stays
        set([1, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(reader.refresh_dominant_eye(), None);
        assert_eq!(reader.dominant_eye, Some(DominantEye::Left));
        set([0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(reader.refresh_dominant_eye().unwrap(), "Track Dominant Eye Only is off");
        assert_eq!(reader.dominant_eye, None);
        // Nothing but the test's own writes changed the file
        let mut expected = bytes.clone();
        expected[0x152..0x157].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(shm.bytes(), expected);

        // Lost along with the shared memory, without a line of its own
        set([1, 1, 0, 0, 0]);
        reader.refresh_dominant_eye();
        reader.close(start);
        assert_eq!(reader.refresh_dominant_eye(), None);
        assert_eq!(reader.dominant_eye, None);

        // Version 4 has no such setting, whatever its bytes there (the start of its sample record)
        let mut v4 = vec![0u8; 0x4f21a];
        v4[0..4].copy_from_slice(&4u32.to_le_bytes());
        v4[4..8].copy_from_slice(&1u32.to_le_bytes());
        v4[0x152..0x157].copy_from_slice(&[1, 1, 0, 0, 0]);
        let shm4 = FakeShm::with("dominant-v4", &v4);
        let source = EyeSource::open_at(&shm4.path).unwrap();
        assert_eq!(source.dominant_eye(), Some(None));
        drop(source);
        assert_eq!(shm4.bytes(), v4);
    }

    #[test]
    fn status_says_whether_frameeyeosc_keeps_up() {
        let mut bridge = test_bridge(settings());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        // Not tracking: nothing to tell yet, and no drops
        assert!(json["missed_rate"].is_null() && json["max_processing_ms"].is_null());
        assert_eq!(json["dropped_rate"], 0.0);

        let now = Instant::now();
        bridge.active_since = Some(now - Duration::from_secs(5));
        bridge.received.extend((0..46).map(|i| now - Duration::from_millis(20 * i)));
        bridge.pace.add_missed(now - Duration::from_millis(1500), 30);
        bridge.pace.add_missed(now - Duration::from_millis(300), 1);
        bridge.pace.add_missed(now, 43);
        bridge.pace.add_missed(now, 0);
        bridge.pace.add_busy(now - Duration::from_millis(1200), Duration::from_millis(40));
        bridge.pace.add_busy(now - Duration::from_millis(500), Duration::from_micros(15_240));
        bridge.pace.add_busy(now, Duration::from_millis(2));
        let addr: SocketAddr = "192.0.2.1:9000".parse().unwrap();
        for ms in [1500, 400, 20] {
            bridge.output.drops.record(now - Duration::from_millis(ms), addr);
        }
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(json["tracker_rate"], 46.0);
        assert_eq!(json["missed_rate"], 44.0);
        assert_eq!(json["max_processing_ms"].as_f64().unwrap() as f32, 15.2);
        assert_eq!(json["dropped_rate"], 2.0);
    }

    #[test]
    fn a_rate_low_for_ten_seconds_is_logged_once_with_its_numbers() {
        let mut bridge = test_bridge(settings());
        let start = Instant::now();
        bridge.active_since = Some(start - Duration::from_secs(5));
        bridge.received.extend((0..46).map(|i| start - Duration::from_millis(20 * i)));
        assert_eq!(bridge.check_low_rate(start), None);
        assert_eq!(bridge.check_low_rate(start + Duration::from_secs(9)), None);
        let at = start + Duration::from_secs(10);
        bridge.pace.add_missed(at, 44);
        bridge.pace.add_busy(at, Duration::from_micros(15_240));
        let line = bridge.check_low_rate(at).unwrap();
        assert_eq!(
            line,
            "Eye data has been low for 10 s: 46 samples/s; in the last second 44 published samples were missed, \
             the slowest sample took 15.2 ms, and 0 datagrams were dropped"
        );
        assert_eq!(bridge.check_low_rate(start + Duration::from_secs(20)), None);
        // Fine again, then low again: logged again after another 10 s
        bridge.received.extend((0..44).map(|_| start));
        assert_eq!(bridge.check_low_rate(start + Duration::from_secs(21)), None);
        bridge.received.truncate(46);
        assert_eq!(bridge.check_low_rate(start + Duration::from_secs(22)), None);
        let line = bridge.check_low_rate(start + Duration::from_secs(32)).unwrap();
        // Nothing missed in the last second: "0", not "-0"
        assert!(line.contains("in the last second 0 published samples were missed"), "{line}");
        // Not tracking: no rate, nothing to say
        bridge.active_since = None;
        assert_eq!(bridge.check_low_rate(start + Duration::from_secs(50)), None);
        assert_eq!(bridge.pace.low_since, None);
    }

    #[test]
    fn status_says_which_eye_is_tracked_alone_and_whether_openness_is_saturated() {
        let mut bridge = test_bridge(settings());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json["dominant_eye"].is_null());
        assert_eq!(json["openness_saturated"], false);
        bridge.smoother.saturation.on = true;
        let json = serde_json::to_value(bridge.status(None, Some(DominantEye::Right))).unwrap();
        assert_eq!(json["dominant_eye"], "right");
        assert_eq!(json["openness_saturated"], true);
        let json = serde_json::to_value(bridge.status(None, Some(DominantEye::Left))).unwrap();
        assert_eq!(json["dominant_eye"], "left");
    }

    /// Feed `seconds` of 90 Hz samples from `start`, each eye's openness from `openness(sample index)`.
    fn feed(saturation: &mut Saturation, start: f64, seconds: f64, openness: impl Fn(usize) -> [f32; 2]) {
        for i in 0..(seconds * 90.0) as usize {
            let data = EyeData {
                sample_time: start + i as f64 / 90.0,
                openness: openness(i),
                ..EyeData::default()
            };
            saturation.add(&data);
        }
    }

    /// Eyelids sent for `seconds` of 90 Hz samples from `start` looking straight ahead, with each eye's openness from
    /// `openness(sample index)`; also whether the openness counted as saturated at each.
    fn lids_over(
        settings: &Settings,
        smoother: &mut Smoother,
        start: f64,
        seconds: f64,
        openness: impl Fn(usize) -> [f32; 2],
    ) -> Vec<([f32; 2], bool)> {
        (0..(seconds * 90.0) as usize)
            .map(|i| {
                let data = EyeData {
                    sample_time: start + i as f64 / 90.0,
                    gaze: [[0.0, 0.0, -1.0]; 2],
                    fixation_point: [0.0, 0.0, -1.0],
                    openness: openness(i),
                    ..EyeData::default()
                };
                (process(settings, smoother, [1.0; 2], &data, None).lids, smoother.saturation.on)
            })
            .collect()
    }

    #[test]
    fn saturated_openness_sends_no_widening() {
        // An eye without a fit and no calibration, as on SteamOS 0.4.3: relaxed open reads 1.000, past mark 4
        let settings = Settings {
            lid_calibration: false,
            ..settings()
        };
        let mut smoother = Smoother::new(&settings);
        let relaxed = lids_over(&settings, &mut smoother, 100.0, 10.0, |_| [1.0, 1.0]);
        // Until the openness is told to be saturated (600 samples) it widens as before, after WIDEN_SUSTAIN
        assert!(!relaxed[598].1 && relaxed[598].0.iter().all(|lid| *lid > 0.95), "{:?}", relaxed[598]);
        // From then on not above relaxed open, not even for the one sample the filter still holds a widen
        let on = relaxed.iter().position(|(_, saturated)| *saturated).unwrap();
        assert_eq!(on, 599);
        assert!(relaxed[on..].iter().all(|(lids, _)| lids.iter().all(|lid| *lid <= LID_RELAXED)));
        assert_eq!(relaxed.last().unwrap().0, [LID_RELAXED; 2]);
        // A blink still closes (and is held, and reopens) and a half-closed eye still reads half closed, at once
        let blink = lids_over(&settings, &mut smoother, 110.0, 1.0, |i| match i {
            0..=4 => [0.1, 0.1],
            30.. => [0.55, 0.55],
            _ => [1.0, 1.0],
        });
        // (one sample late, through the 3-sample median)
        assert_eq!(blink[1].0, [0.0; 2]);
        assert!(blink[5..30].iter().all(|(lids, _)| lids.iter().all(|lid| *lid <= LID_RELAXED)));
        let half = lid_to_vrcft(0.55, &settings);
        assert!(blink[31].0.iter().all(|lid| *lid < LID_RELAXED - 0.05), "{:?}", blink[31]);
        assert!((blink.last().unwrap().0[0] - half).abs() < 0.01, "{:?} {half}", blink.last());
        assert!(blink.iter().all(|(_, saturated)| *saturated));

        // With smoothing off too: a saturated reading is no widening there either
        let raw = Settings { raw: true, ..settings.clone() };
        let mut smoother = Smoother::new(&raw);
        let sent = lids_over(&raw, &mut smoother, 100.0, 8.0, |_| [1.0, 1.0]);
        assert!(sent.last().unwrap().1 && sent.last().unwrap().0 == [LID_RELAXED; 2], "{:?}", sent.last());
    }

    #[test]
    fn widening_is_capped_once_saturated() {
        let settings = Settings {
            lid_calibration: false,
            ..settings()
        };
        // Widened at 0.995 (below 0.999): never saturated, and sent widened as before
        let mut smoother = Smoother::new(&settings);
        let wide = lids_over(&settings, &mut smoother, 100.0, 8.0, |_| [0.995, 0.995]);
        assert!(wide.iter().all(|(_, saturated)| !*saturated));
        assert!(wide.last().unwrap().0.iter().all(|lid| *lid > 0.95), "{:?}", wide.last());
        // Then reading 1.000: once more than half the minute is, it turns on, and the widen still in the filter is cut
        // off at once
        let after = lids_over(&settings, &mut smoother, 108.0, 12.0, |_| [1.0, 1.0]);
        let on = after.iter().position(|(_, saturated)| *saturated).unwrap();
        assert!(on > 0 && after[on - 1].0.iter().all(|lid| *lid > 0.95), "{on} {:?}", after[on - 1]);
        assert!(after[on..].iter().all(|(lids, _)| lids.iter().all(|lid| *lid <= LID_RELAXED)));
        // And it stays capped once the minute reads below 1.000 again: the share drifts with where you look
        let back = lids_over(&settings, &mut smoother, 120.0, 70.0, |_| [0.995, 0.995]);
        assert!(back.iter().all(|(lids, saturated)| *saturated && lids.iter().all(|lid| *lid <= LID_RELAXED)));
    }

    #[test]
    fn openness_saturation_is_told_from_the_readings() {
        // Before SteamOS 0.4.3: relaxed open around 0.72, with the 1.000 jump of a blink's lead-in now and then
        let mut before = Saturation::default();
        feed(&mut before, 100.0, 300.0, |i| match i % 300 {
            0..=4 => [1.0, 1.0],
            5..=20 => [0.1, 0.1],
            _ => [0.72, 0.74],
        });
        assert!(!before.on);
        // After it: relaxed open reads 1.000; on once 600 open samples are in (6.7 s)
        let mut after = Saturation::default();
        feed(&mut after, 100.0, 6.0, |_| [1.0, 0.98]);
        assert!(!after.on, "too few samples yet");
        feed(&mut after, 106.0, 1.0, |_| [1.0, 0.98]);
        assert!(after.on);
        // Either eye at 1.000 counts; blinks (eyes not both open) don't count either way
        let mut one_eye = Saturation::default();
        feed(&mut one_eye, 0.0, 20.0, |i| if i % 10 < 3 { [0.2, 0.2] } else { [0.95, 1.0] });
        assert!(one_eye.on);
        // Once on it stays on, however low the share drifts as the old samples leave the minute (looking down a while)
        feed(&mut one_eye, 20.0, 120.0, |i| if i % 20 < 9 { [1.0, 1.0] } else { [0.8, 0.8] });
        assert!(one_eye.on, "45% saturated");
        feed(&mut one_eye, 140.0, 61.0, |i| if i % 10 < 1 { [1.0, 1.0] } else { [0.8, 0.8] });
        assert!(one_eye.on, "10% saturated");
        // A clock that starts over starts the count over, and it stays on through that too
        feed(&mut one_eye, 5.0, 5.0, |_| [0.8, 0.8]);
        assert!(one_eye.on && one_eye.open == 450, "{}", one_eye.open);
        // Off until more than half the minute reads 1.000
        let mut fresh = Saturation::default();
        feed(&mut fresh, 0.0, 61.0, |i| if i % 20 < 9 { [1.0, 1.0] } else { [0.8, 0.8] });
        assert!(!fresh.on, "45% saturated");
    }

    #[test]
    fn openness_saturation_keeps_its_history_through_samples_slightly_out_of_order() {
        // Every tenth sample 5 ms earlier than the one before: the warm-up still finishes after 600 open samples
        let mut saturation = Saturation::default();
        for i in 0..700 {
            let jitter = if i % 10 == 9 { -0.016 } else { 0.0 };
            saturation.add(&EyeData {
                sample_time: 100.0 + i as f64 / 90.0 + jitter,
                openness: [1.0, 1.0],
                ..EyeData::default()
            });
        }
        assert!(saturation.on, "{} open samples", saturation.open);
        assert_eq!(saturation.open, 700);
    }

    /// eyecam-rec's values as read: both eyes fresh, calibrated for this wear and this user and with the wear's levels
    /// learnt (so the eyelids are measured, Live::lids_measured), at eyelid `lid` with `squint`.
    pub(crate) fn camera(lid: f32, squint: f32) -> Live {
        let eye = eyecam_live::Eye {
            valid: true,
            lid,
            squint,
            pupil_mm: 4.0,
            pupil_dilation: 0.5,
            ..Default::default()
        };
        Live {
            calib_state: 1 | 2 | 4,
            recalib_suggested: false,
            live: true,
            eyes: [eye; 2],
            fresh: [true; 2],
            frame_ns: [0; 2],
            slip: [None; 2],
            shape: [None; 2],
            lower_lid: [None; 2],
            points: [None; 2],
        }
    }

    /// The samples for `seconds` of 90 Hz eye-server samples from `start` looking straight ahead, with each eye's
    /// openness from `openness(sample index)` and the eye camera's values from `camera(sample index)`.
    fn camera_samples(
        settings: &Settings,
        smoother: &mut Smoother,
        start: f64,
        seconds: f64,
        openness: impl Fn(usize) -> [f32; 2],
        camera: impl Fn(usize) -> Option<Live>,
    ) -> Vec<Sample> {
        (0..(seconds * 90.0) as usize)
            .map(|i| {
                let data = EyeData {
                    sample_time: start + i as f64 / 90.0,
                    gaze: [[0.0, 0.0, -1.0]; 2],
                    fixation_point: [0.0, 0.0, -1.0],
                    openness: openness(i),
                    ..EyeData::default()
                };
                process(settings, smoother, [1.0; 2], &data, camera(i).as_ref())
            })
            .collect()
    }

    /// A smoother whose openness already counts as saturated, as on SteamOS 0.4.3.
    fn saturated_smoother(settings: &Settings) -> Smoother {
        let mut smoother = Smoother::new(settings);
        smoother.saturation.on = true;
        smoother
    }

    fn all_relaxed_or_below(samples: &[Sample]) -> bool {
        samples.iter().all(|sample| sample.lids.iter().all(|lid| *lid <= LID_RELAXED))
    }

    #[test]
    fn the_cameras_widening_passes_the_saturation_cap() {
        let settings = Settings {
            lid_calibration: false,
            ..settings()
        };
        // The eye server reads relaxed open as 1.000; the camera sees the eyes widened
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], |_| Some(camera(0.95, 0.0)));
        // Once it has lasted WIDEN_SUSTAIN (22.5 samples), like any widening
        assert!(all_relaxed_or_below(&sent[..23]), "{:?}", sent[22].lids);
        assert!(sent[24].lids.iter().all(|lid| *lid > LID_RELAXED), "{:?}", sent[24].lids);
        let last = sent.last().unwrap().lids;
        assert!(last.iter().all(|lid| (lid - 0.95).abs() < 0.005), "{last:?}");
        // Without the camera, without its wear calibration, or with camera_lids off: capped as before
        let uncalibrated = Live {
            calib_state: 2,
            ..camera(0.95, 0.0)
        };
        let off = Settings {
            camera_lids: false,
            ..settings.clone()
        };
        for (settings, camera) in [(&settings, None), (&settings, Some(uncalibrated)), (&off, Some(camera(0.95, 0.0)))] {
            let mut smoother = saturated_smoother(settings);
            let sent = camera_samples(settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], |_| camera);
            assert!(all_relaxed_or_below(&sent), "{camera:?}");
            assert_eq!(sent.last().unwrap().lids, [LID_RELAXED; 2]);
        }
        // Not saturated (before 0.4.3), the camera's eyelid wins over the eye server's from relaxed open up too
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], |_| Some(camera(0.75, 0.0)));
        assert!(!smoother.saturation.on);
        assert_eq!(sent.last().unwrap().lids, [LID_RELAXED; 2]);
        // The camera's eyelid stays between relaxed open and fully widened
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], |_| Some(camera(1.4, 0.0)));
        assert!(sent.iter().all(|sample| sample.lids.iter().all(|lid| *lid <= 1.0)));
        // Held at 1.000 for long (no jump there), the camera's narrowed eyelid doesn't lower it either
        let sent = camera_samples(&settings, &mut smoother, 102.0, 1.0, |_| [1.0; 2], |_| Some(camera(0.3, 0.0)));
        assert!(sent.last().unwrap().lids.iter().all(|lid| (lid - LID_RELAXED).abs() < 1e-4));
        assert_eq!(sent.last().unwrap().lid_from, [LidFrom::EyeServer; 2]);
    }

    #[test]
    fn closing_stays_the_eye_servers() {
        let settings = Settings {
            lid_calibration: false,
            ..settings()
        };
        let mut smoother = saturated_smoother(&settings);
        // The camera says widened: a blink still comes from the eye server, and so does a half-closed eye the camera
        // sees narrowed further (its eyelid only ever raises the eye server's; see raised_to_camera)
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            3.0,
            |i| match i {
                90..=94 => [0.1, 0.1],
                180.. => [0.55, 0.55],
                _ => [1.0, 1.0],
            },
            |i| Some(camera(if i >= 180 { 0.3 } else { 1.0 }, 0.0)),
        );
        assert!(sent[89].lids.iter().all(|lid| *lid > 0.95), "{:?}", sent[89].lids);
        // (one sample late, through the 3-sample median)
        assert_eq!(sent[91].lids, [0.0; 2]);
        let half = lid_to_vrcft(0.55, &settings);
        assert!((sent.last().unwrap().lids[0] - half).abs() < 0.01, "{:?} {half}", sent.last().unwrap().lids);
        // With smoothing off: the same mix, unsmoothed (the widening once it has lasted, as with smoothing on)
        let raw = Settings { raw: true, ..settings.clone() };
        let mut smoother = Smoother::new(&raw);
        let openness = |i: usize| if i < 30 { [1.0; 2] } else { [0.55, 1.0] };
        let cameras = |i: usize| Some(if i < 30 { camera(0.9, 0.0) } else { camera_eyes([(0.3, 0.0, false), (0.9, 0.0, false)]) });
        let sent = camera_samples(&raw, &mut smoother, 100.0, 1.5, openness, cameras);
        assert_eq!(sent[0].lids, [LID_RELAXED; 2]);
        assert_eq!(sent[28].lids, [0.9; 2]);
        // A wink-sized difference, so lid_sync leaves both as they are (the right's widening halved, the left's camera
        // seeing none; see share_widening); once the raise to the camera's recent peak has run out, as with smoothing on
        let last = sent.last().unwrap().lids;
        assert!((last[0] - half).abs() < 1e-4 && (last[1] - 0.825).abs() < 1e-4, "{last:?}");
    }

    /// An eye fit on SteamOS 0.4.3, where an open eye reads 1.000 (a little less looking down).
    fn saturated_fit() -> Settings {
        Settings {
            lid_calibration: false,
            lid_fit_closed_left: Some(0.2),
            lid_fit_up_left: Some(1.0),
            lid_fit_open_left: Some(1.0),
            lid_fit_down_left: Some(0.9),
            lid_fit_closed_right: Some(0.2),
            lid_fit_up_right: Some(1.0),
            lid_fit_open_right: Some(1.0),
            lid_fit_down_right: Some(0.9),
            ..settings()
        }
    }

    /// Like camera_samples, with the eyes looking `down_deg` down.
    fn camera_samples_down(
        settings: &Settings,
        down_deg: f32,
        seconds: f64,
        openness: impl Fn(usize) -> [f32; 2],
        camera: impl Fn(usize) -> Option<Live>,
    ) -> Vec<Sample> {
        let mut smoother = Smoother::new(settings);
        let direction = [0.0, -down_deg.to_radians().tan(), -1.0];
        (0..(seconds * 90.0) as usize)
            .map(|i| {
                let data = EyeData {
                    sample_time: 100.0 + i as f64 / 90.0,
                    gaze: [direction; 2],
                    fixation_point: direction,
                    openness: openness(i),
                    ..EyeData::default()
                };
                process(settings, &mut smoother, [1.0; 2], &data, camera(i).as_ref())
            })
            .collect()
    }

    #[test]
    fn an_open_eye_the_eye_server_reads_low_goes_out_as_the_camera_sees_it() {
        // (without --camera-lid-open-snap, which would ease the camera's own 0.65 below up as well)
        let settings = Settings { camera_lid_open_snap: LID_RELAXED, ..saturated_fit() };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        // Straight ahead, read 0.85 (VRCFT 0.55 through the fit) while the camera sees it relaxed open: relaxed open
        let low = lid_to_vrcft(lid_inputs([0.85; 2], 0.0, [1.0; 2], &settings)[0], &settings);
        assert!(low < 0.6, "{low}");
        let sent = camera_samples_down(&settings, 0.0, 2.0, |_| [0.85; 2], |_| Some(camera(0.75, 0.0)));
        let last = sent.last().unwrap();
        assert!(last.lids.iter().all(|lid| near(*lid, 0.75)), "{:?}", last.lids);
        assert_eq!(last.lid_from, [LidFrom::CameraRaised; 2]);
        // 24° down, read 0.66 (in either eye or both): relaxed open too
        for openness in [[0.66, 0.66], [0.66, 1.0], [1.0, 0.66]] {
            let sent = camera_samples_down(&settings, 24.0, 2.0, |_| openness, |_| Some(camera(0.75, 0.0)));
            let last = sent.last().unwrap();
            assert!(last.lids.iter().all(|lid| near(*lid, 0.75)), "{openness:?}: {:?}", last.lids);
        }
        // The camera sees it less open than that: no higher than the camera
        let sent = camera_samples_down(&settings, 0.0, 2.0, |_| [0.85; 2], |_| Some(camera(0.65, 0.0)));
        assert!(sent.last().unwrap().lids.iter().all(|lid| near(*lid, 0.65)), "{:?}", sent.last().unwrap().lids);
        // Widened on the camera: relaxed open, and of the camera's widening as much as the eye server's own eyelid
        // (0.55, halfway through VALVE_WIDEN_FADE) lets through, as without the raising
        let sent = camera_samples_down(&settings, 0.0, 2.0, |_| [0.85; 2], |_| Some(camera(1.0, 0.0)));
        let half = mix_lid_by(0.75, low, Some(1.0));
        assert!((half - 0.75 - 0.25 * camera_widen_share(low, 1.0)).abs() < 1e-6 && half > 0.85 && half < 0.9);
        assert!(sent.last().unwrap().lids.iter().all(|lid| (lid - half).abs() < 1e-3), "{:?} {half}", sent.last().unwrap().lids);
        assert_eq!(sent.last().unwrap().lid_from, [LidFrom::CameraRaised; 2]);
        // --raw: the same, unsmoothed
        let raw = Settings { raw: true, ..settings.clone() };
        let sent = camera_samples_down(&raw, 0.0, 0.1, |_| [0.85; 2], |_| Some(camera(0.75, 0.0)));
        assert_eq!((sent[0].lids, sent[0].lid_from), ([0.75; 2], [LidFrom::CameraRaised; 2]));
    }

    #[test]
    fn the_camera_only_ever_raises_an_open_eyelid() {
        let line = doubt_line(&settings());
        // Only ever up, to the camera's eyelid and no further than relaxed open
        assert_eq!(raised_to_camera(0.6, 0.45, line), (0.6, false));
        assert_eq!(raised_to_camera(0.4, 0.45, line), (0.45, true));
        assert_eq!(raised_to_camera(0.6, 0.9, line), (LID_RELAXED, true));
        // Below the doubt line (closing, a blink) and from relaxed open up: untouched
        assert_eq!(raised_to_camera(line - 0.01, 0.75, line), (line - 0.01, false));
        assert_eq!(raised_to_camera(0.0, 0.75, line), (0.0, false));
        assert_eq!(raised_to_camera(0.8, 0.75, line), (0.8, false));
        // A squint the camera sees (0.45) where the eye server reads VRCFT 0.6 (0.7 with the default marks): 0.6
        let settings = Settings {
            lid_sync: 0.0,
            ..camera_settings()
        };
        assert!((lid_to_vrcft(0.7, &settings) - 0.6).abs() < 1e-6);
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.7, 0.8], |_| {
            Some(camera_eyes([(0.45, 0.6, false), (0.75, 0.0, false)]))
        });
        let last = sent.last().unwrap();
        assert!((last.lids[0] - 0.6).abs() < 1e-3 && (last.lids[1] - 0.75).abs() < 1e-3, "{:?}", last.lids);
        assert_eq!(last.lid_from, [LidFrom::EyeServer; 2]);
    }

    /// `live` as eyecam-rec sends it without the user calibration: calibrated for this wear, its levels learnt, but
    /// the eyelids not measured (Live::lids_measured).
    fn without_user_calibration(live: Live) -> Live {
        Live { calib_state: 1 | 4, ..live }
    }

    #[test]
    fn without_the_user_calibration_a_slowly_closing_eye_goes_out_as_the_eye_server_reads_it() {
        // The eye server reads both eyes closing slowly (0.7 to 0.3 in 3 s, then 0.3 for 1 s: VRCFT 0.6 to 0 through the
        // default marks, never below CAMERA_UNMEASURED_SHUT); the camera sees them open all along, which without the
        // user calibration it sends as relaxed open (0.75)
        let openness = |i: usize| [(0.7 - 0.4 * i as f32 / 270.0).max(0.3); 2];
        for raw in [false, true] {
            let settings = Settings { lid_sync: 0.0, raw, ..camera_settings() };
            let run = |camera: Option<Live>| {
                let mut smoother = Smoother::new(&settings);
                camera_samples(&settings, &mut smoother, 100.0, 4.0, openness, |_| camera)
            };
            let off = run(None);
            let unmeasured = run(Some(without_user_calibration(camera(0.75, 0.0))));
            // As with the camera off (below relaxed open, where the camera only widens): no raise to relaxed open, no
            // taking over, half closed on the way
            for (i, (off, on)) in off.iter().zip(&unmeasured).enumerate() {
                let (off, on) = (off.lids.map(|lid| lid.min(LID_RELAXED)), on.lids.map(|lid| lid.min(LID_RELAXED)));
                assert!((0..2).all(|eye| (off[eye] - on[eye]).abs() < 1e-5), "{raw} {i}: {off:?} {on:?}");
            }
            assert!(unmeasured.iter().all(|sample| sample.lid_from == [LidFrom::EyeServer; 2]), "{raw}");
            assert!(unmeasured.iter().any(|sample| (0.2..0.5).contains(&sample.lids[0])), "{raw}");
            assert!(unmeasured[330..].iter().all(|sample| sample.lids[0] < 0.05), "{raw}: {:?}", unmeasured[330].lids);
            // With it, as before: raised to the camera's relaxed open, and (with the timed stages) its eyelid once the
            // eye server has read the eye closing for longer than a blink
            let measured = run(Some(camera(0.75, 0.0)));
            assert!(measured.iter().any(|sample| sample.lid_from[0] == LidFrom::CameraRaised), "{raw}");
            if !raw {
                let last = measured.last().unwrap();
                assert_eq!(last.lid_from[0], LidFrom::CameraOpen);
                assert!((last.lids[0] - LID_RELAXED).abs() < 0.01, "{:?}", last.lids);
            }
        }
    }

    #[test]
    fn without_the_user_calibration_an_eye_the_eye_server_reads_shut_still_opens_on_the_camera() {
        // Issue 46: the eye server reads the open left eye shut (0.03) all along. Without the user calibration too, once
        // that has lasted CAMERA_UNMEASURED_GRACE (1 s; CAMERA_DOUBT_GRACE, 0.3 s, with it) while the camera sees the
        // eye not closed, the eyelid is the camera's (relaxed open)
        let settings = camera_settings();
        let run = |camera: &dyn Fn(usize) -> Live, openness: &dyn Fn(usize) -> [f32; 2]| {
            let mut smoother = Smoother::new(&settings);
            camera_samples(&settings, &mut smoother, 100.0, 4.0, |i| openness(i), |i| Some(camera(i)))
        };
        let stuck = |_: usize| [0.03, 0.8];
        let unmeasured = run(&|_| without_user_calibration(camera(0.75, 0.0)), &stuck);
        let measured = run(&|_| camera(0.75, 0.0), &stuck);
        for (sent, grace) in [(&unmeasured, 90), (&measured, 27)] {
            assert!(sent[..grace - 5].iter().all(|sample| sample.lids[0] == 0.0 && sample.lid_from[0] == LidFrom::EyeServer));
            assert!(sent[grace + 5..].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraOpen));
            assert!(sent[grace + 40..].iter().all(|sample| (sample.lids[0] - LID_RELAXED).abs() < 0.01));
        }
        // An eye really shut (the camera sees it closed too) stays shut
        let shut = run(&|_| without_user_calibration(camera_eyes([(0.0, 0.0, true), (0.75, 0.0, false)])), &stuck);
        assert!(shut.iter().all(|sample| sample.lids[0] == 0.0 && sample.lid_from[0] != LidFrom::CameraOpen));
        // Once the eye server's eyelid is above its closed mark (half closed, 0.4: VRCFT 0.15) it is the eye server's at
        // once, and nothing of the doubt is kept: shut again, the grace goes by first
        let back = |i: usize| if (120..200).contains(&i) { [0.4, 0.8] } else { [0.03, 0.8] };
        let sent = run(&|_| without_user_calibration(camera(0.75, 0.0)), &back);
        assert_eq!(sent[119].lid_from[0], LidFrom::CameraOpen);
        // (from the despike's second sample: it takes the median of three)
        assert!(sent[122..200].iter().all(|sample| sample.lid_from[0] == LidFrom::EyeServer));
        assert!((sent[199].lids[0] - 0.15).abs() < 0.02, "{:?}", sent[199].lids);
        assert!(sent[202..285].iter().all(|sample| sample.lid_from[0] == LidFrom::EyeServer));
        assert!(sent[300..].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraOpen));
        // Between 0.25 and the closed mark (0.30) the doubt neither grows nor goes: a stuck eye wobbling around 0.25
        // (0.20 / 0.28, five samples each) opens once and stays open, but an eye that only ever reads 0.27 never opens
        let wobble = run(&|_| without_user_calibration(camera(0.75, 0.0)), &|i| [if i / 5 % 2 == 0 { 0.2 } else { 0.28 }, 0.8]);
        assert!(wobble[..150].iter().all(|sample| sample.lid_from[0] == LidFrom::EyeServer));
        assert!(wobble[200..].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraOpen), "{:?}", wobble[200].lid_from);
        assert!(wobble[240..].iter().all(|sample| (sample.lids[0] - LID_RELAXED).abs() < 0.01));
        let between = run(&|_| without_user_calibration(camera(0.75, 0.0)), &|_| [0.27, 0.8]);
        assert!(between.iter().all(|sample| sample.lids[0] == 0.0 && sample.lid_from[0] == LidFrom::EyeServer));
        // The known cost: a hard squint the eye server reads below CAMERA_UNMEASURED_SHUT (0.1 in both eyes) while the
        // camera, without the user calibration, can't tell it from open: it goes out open after the grace, where with
        // the user calibration the camera's own (narrowed) eyelid would
        let squint = run(&|_| without_user_calibration(camera(0.75, 0.0)), &|_| [0.1; 2]);
        assert!(squint[..80].iter().all(|sample| sample.lids == [0.0; 2]));
        assert!(squint[135..].iter().all(|sample| sample.lids.iter().all(|lid| (lid - LID_RELAXED).abs() < 0.01)));
        let narrowed = run(&|_| camera(0.3, 0.8), &|_| [0.1; 2]);
        assert!(narrowed[90..].iter().all(|sample| sample.lids.iter().all(|lid| (lid - 0.3).abs() < 0.01)));
    }

    #[test]
    fn without_the_user_calibration_an_eye_closing_slowly_does_not_flick_open_before_the_camera_sees_it_shut() {
        // The eye server reads both eyes closing from 0.7 to 0 in 3 s (below 0.25 from 1.93 s); the camera calls them
        // closed only once it reads them below 0.1 (from 2.57 s), 0.64 s later. Inside CAMERA_UNMEASURED_GRACE: never
        // sent open on the way (with the 0.3 s of the user calibration's grace it went 0 -> 0.75 -> 0)
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        let openness = |i: usize| (0.7 - 0.7 * i as f32 / 270.0).max(0.0);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 4.0, |i| [openness(i); 2], |i| {
            let closed = openness(i) < 0.1;
            let lid = if closed { 0.0 } else { LID_RELAXED };
            Some(without_user_calibration(camera_eyes([(lid, 0.0, closed); 2])))
        });
        let open_s = sent[100..].iter().filter(|sample| sample.lids.iter().any(|lid| *lid >= 0.7)).count() as f64 / 90.0;
        assert_eq!(open_s, 0.0);
        assert!(sent[240..].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[240].lids);
    }

    #[test]
    fn without_the_user_calibration_the_cameras_closed_still_closes_and_its_widening_still_widens() {
        let settings = camera_settings();
        // A blink in both eyes that only the camera sees (200 ms)
        let mut smoother = Smoother::new(&settings);
        let blink = |i: usize| (90..108).contains(&i);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8; 2], |i| {
            let closed = blink(i);
            let lid = if closed { 0.0 } else { LID_RELAXED };
            Some(without_user_calibration(camera_eyes([(lid, 0.0, closed); 2])))
        });
        assert!(sent[80..90].iter().all(|sample| sample.lids.iter().all(|lid| *lid > 0.5)), "{:?}", sent[89].lids);
        assert!(sent[92..108].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[100].lids);
        assert_eq!(sent[95].lid_from, [LidFrom::CameraClosed; 2]);
        // Widened, past the saturation cap as with the user calibration
        let mut smoother = saturated_smoother(&settings);
        let camera = without_user_calibration(camera(0.95, 0.0));
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], |_| Some(camera));
        let last = sent.last().unwrap().lids;
        assert!(last.iter().all(|lid| (lid - 0.95).abs() < 0.005), "{last:?}");
    }

    #[test]
    fn without_the_user_calibration_an_eye_read_at_the_ceiling_goes_out_at_the_cameras_relaxed_open() {
        // SteamOS 0.4.3: the eye server reads the open eyes 1.000 (saturated), the camera sends them relaxed open
        // without the user calibration. From relaxed open up the eyelid is the camera's (mixed_lids): relaxed open, not
        // capped below it nor widened, and as with the user calibration
        let settings = camera_settings();
        let run = |camera: Live| {
            let mut smoother = saturated_smoother(&settings);
            camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], |_| Some(camera))
        };
        let unmeasured = run(without_user_calibration(camera(LID_RELAXED, 0.0)));
        assert!(unmeasured[45..].iter().all(|sample| sample.lids.iter().all(|lid| (lid - LID_RELAXED).abs() < 0.005)));
        assert!(unmeasured.iter().all(|sample| sample.lid_from == [LidFrom::EyeServer; 2]));
        let measured = run(camera(LID_RELAXED, 0.0));
        let (last, with) = (unmeasured.last().unwrap().lids, measured.last().unwrap().lids);
        assert!((0..2).all(|eye| (last[eye] - with[eye]).abs() < 1e-4), "{last:?} {with:?}");
    }

    #[test]
    fn the_user_calibration_coming_and_going_switches_the_cameras_eyelid_cleanly() {
        // The eye server reads the left eye half closed all along (0.4: VRCFT 0.15, below the doubt line but above
        // CAMERA_UNMEASURED_SHUT), the camera sees it open: with the user calibration (the first and last 2 s) the
        // eyelid is the camera's after the grace; without it (in between) the eye server's
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 6.0, |_| [0.4, 0.8], |i| {
            let live = camera(0.75, 0.0);
            Some(if (180..360).contains(&i) { without_user_calibration(live) } else { live })
        });
        assert_eq!(sent[179].lid_from[0], LidFrom::CameraOpen);
        assert!((sent[179].lids[0] - LID_RELAXED).abs() < 0.01, "{:?}", sent[179].lids);
        // Gone: the eye server's at once, half closed
        assert!(sent[180..360].iter().all(|sample| sample.lid_from[0] == LidFrom::EyeServer));
        assert!(sent[270..360].iter().all(|sample| (sample.lids[0] - 0.15).abs() < 0.02), "{:?}", sent[270].lids);
        // Back: the doubt starts over (nothing of it kept from before), so the grace goes by first
        let from = |range: std::ops::Range<usize>| sent[range].iter().map(|sample| sample.lid_from[0]).collect::<Vec<_>>();
        assert!(from(360..380).iter().all(|from| *from == LidFrom::EyeServer), "{:?}", from(360..380));
        assert!(sent[400..].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraOpen), "{:?}", sent[400].lid_from);
    }

    #[test]
    fn blinks_and_winks_still_close_with_the_camera_raising_open_eyelids() {
        let settings = saturated_fit();
        // Read 0.85 (raised to relaxed open), and a 200 ms blink in both eyes the camera does not see
        let sent = camera_samples_down(
            &settings,
            0.0,
            2.0,
            |i| if (90..108).contains(&i) { [0.2; 2] } else { [0.85; 2] },
            |_| Some(camera(0.75, 0.0)),
        );
        assert!((sent[89].lids[0] - 0.75).abs() < 1e-3, "{:?}", sent[89].lids);
        assert!(sent[91..109].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[100].lids);
        assert!((sent.last().unwrap().lids[0] - 0.75).abs() < 1e-3);
        // A second's wink of the left eye, the camera seeing it closed: the left closed, the right relaxed open
        let sent = camera_samples_down(
            &settings,
            0.0,
            3.0,
            |i| if (90..180).contains(&i) { [0.2, 0.85] } else { [0.85; 2] },
            |i| {
                let left = if (90..180).contains(&i) { (0.0, 0.0, true) } else { (0.75, 0.0, false) };
                Some(camera_eyes([left, (0.75, 0.0, false)]))
            },
        );
        assert!(sent[95..180].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[95].lids);
        assert!(sent[130..180].iter().all(|sample| (sample.lids[1] - 0.75).abs() < 1e-3), "{:?}", sent[130].lids);
    }

    #[test]
    fn without_the_camera_eyelids_near_relaxed_open_count_as_open() {
        let settings = saturated_fit();
        let all = [true; 2];
        let snapped = |lid: f32| snapped_open([lid; 2], all, &settings)[0];
        // 0.53 by default: below it unchanged, from halfway to 0.75 relaxed open, smooth and never falling between
        assert_eq!(settings.lid_open_snap, 0.53);
        for lid in [0.0, 0.25, 0.5, 0.53] {
            assert_eq!(snapped(lid), lid);
        }
        for lid in [0.645, 0.7, 0.75] {
            assert_eq!(snapped(lid), 0.75);
        }
        assert_eq!(snapped(0.9), 0.9);
        let mut last = snapped(0.52);
        for step in 0..=200 {
            let lid = 0.52 + step as f32 * 0.001;
            let value = snapped(lid);
            assert!(value >= last - 1e-6 && value >= lid - 1e-6 && value - last < 0.01, "{lid}: {last} -> {value}");
            last = value;
        }
        // The same slope as below at the start, flat at the end
        assert!(((snapped(0.531) - snapped(0.53)) / 0.001 - 1.0).abs() < 0.06);
        assert!((snapped(0.64) - snapped(0.639)) / 0.001 < 0.06);
        // For a fitted eye straight ahead it is the zone it started as, 0.80 to 0.90 of the open reading (a fit 1.000
        // open and 0.000 shut, so it starts at 0.536)
        let zero = Settings { lid_fit_closed_left: Some(0.0), lid_fit_closed_right: Some(0.0), ..settings.clone() };
        let vrcft = |reading: f32| lid_to_vrcft(lid_inputs([reading; 2], 0.0, [1.0; 2], &zero)[0], &zero);
        let exact = Settings { lid_open_snap: vrcft(0.8), ..zero.clone() };
        for step in 0..=100 {
            let reading = 0.75 + step as f32 * 0.0025;
            let from = 0.8;
            let zone = if reading <= from {
                reading
            } else if reading >= 0.9 {
                1.0
            } else {
                let t = (reading - from) / 0.1;
                let (t2, t3) = (t * t, t * t * t);
                (2.0 * t3 - 3.0 * t2 + 1.0) * from + (t3 - 2.0 * t2 + t) * 0.1 + (3.0 * t2 - 2.0 * t3) * 1.0
            };
            let now = snapped_open([vrcft(reading); 2], all, &exact)[0];
            assert!((now - vrcft(zone)).abs() < 1e-4, "{reading}: {now} vs {}", vrcft(zone));
        }
        // Read 0.85 (VRCFT 0.55): between that and relaxed open; 0.7 (0.39) as before
        assert!(vrcft(0.85) < 0.6 && snapped(vrcft(0.85)) > vrcft(0.85) + 0.05 && snapped(vrcft(0.85)) < 0.75);
        assert_eq!(snapped(vrcft(0.7)), vrcft(0.7));
        // Eyes with the camera's eyelid are left alone, each eye by itself
        assert_eq!(snapped_open([0.6; 2], [false, true], &settings), [0.6, snapped(0.6)]);
        // Where it starts follows --lid-open-snap; 0.75 turns it off
        for snap in [0.0, 0.3, 0.6, 0.7] {
            let moved = Settings { lid_open_snap: snap, ..settings.clone() };
            let at = |lid: f32| snapped_open([lid; 2], all, &moved)[0];
            let end = snap + (0.75 - snap) / 2.0;
            assert_eq!((at(snap), at(end), at(0.75)), (snap, 0.75, 0.75), "{snap}");
            let mid = (snap + end) / 2.0;
            assert!(at(mid) > mid && at(mid) < 0.75, "{snap}");
        }
        let off = Settings { lid_open_snap: 0.75, ..settings.clone() };
        for lid in [0.0, 0.5, 0.6, 0.7, 0.74, 0.75, 0.9] {
            assert_eq!(snapped_open([lid; 2], all, &off), [lid; 2]);
        }
        // Through process: no camera, read 0.85 straight ahead
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.85; 2], |_| None);
        let expected = snapped(lid_to_vrcft(lid_inputs([0.85; 2], 0.0, [1.0; 2], &settings)[0], &settings));
        assert!((sent.last().unwrap().lids[0] - expected).abs() < 1e-3, "{:?} {expected}", sent.last().unwrap().lids);
        // A fitted eye's scale applies after it: an eye scaled to 0.9 that reads relaxed open goes out as before
        // (less open), and one read low eases up and is then scaled
        let fits = settings.lid_fit();
        let scaled = |reading: f32, scale: f32, zone: bool| {
            snapped_lids([reading; 2], 0.0, [1.0, scale], &settings, fits, [zone; 2])[1]
        };
        let plain = |reading: f32, scale: f32| lid_to_vrcft(lid_inputs([reading; 2], 0.0, [1.0, scale], &settings)[1], &settings);
        for reading in [0.3, 0.5, 0.7, 1.0, 1.1] {
            for scale in [0.8, 0.9, 1.0, 1.1] {
                if lid_to_vrcft(lid_inputs([reading; 2], 0.0, [1.0; 2], &settings)[1], &settings) <= 0.53 || reading >= 1.0 {
                    assert_eq!(scaled(reading, scale, true), plain(reading, scale), "{reading} {scale}");
                }
                assert_eq!(scaled(reading, scale, false), plain(reading, scale), "{reading} {scale}");
            }
        }
        assert!((scaled(1.0, 0.9, true) - plain(1.0, 0.9)).abs() < 1e-6 && plain(1.0, 0.9) < 0.7);
        assert!(scaled(0.88, 0.9, true) > plain(0.88, 0.9) + 0.05 && scaled(0.88, 0.9, true) <= scaled(1.0, 0.9, true));
        assert!((scaled(0.88, 1.0, true) - snapped(plain(0.88, 1.0))).abs() < 1e-5);
        // Never falling as the reading rises, with any scale
        for scale in [0.8, 0.9, 1.1] {
            let mut last = 0.0;
            for step in 0..=300 {
                let value = scaled(0.5 + step as f32 * 0.002, scale, true);
                assert!(value >= last - 1e-6, "{scale} {step}: {last} -> {value}");
                last = value;
            }
        }
        // Without a fit too, on the lid marks
        let unfitted = camera_settings();
        let mut smoother = Smoother::new(&unfitted);
        let sent = camera_samples(&unfitted, &mut smoother, 100.0, 2.0, |_| [0.75; 2], |_| None);
        assert!((sent.last().unwrap().lids[0] - 0.75).abs() < 1e-3, "{:?}", sent.last().unwrap().lids);
    }

    #[test]
    fn far_down_without_the_camera_less_open_is_expected() {
        let settings = saturated_fit();
        let degrees = |deg: f32| -deg / 45.0;
        // Up to 17° down the fit as measured; from there, for eyes without the camera's eyelid, the expected open
        // reading falls 0.02 a degree from the reading 15° down (0.9 here), no lower than half the straight-ahead one
        let fits = settings.lid_fit();
        for deg in [-20.0, 0.0, 10.0, 15.0, 16.9] {
            assert_eq!(fits_at(&settings, degrees(deg), [true; 2]), fits, "{deg}");
        }
        let expected = |deg: f32, extended: bool| expected_open(&fits_at(&settings, degrees(deg), [extended; 2])[0].unwrap(), degrees(deg));
        assert!((expected(24.0, true) - 0.76).abs() < 1e-5, "{}", expected(24.0, true));
        assert!((expected(40.0, true) - 0.5).abs() < 1e-5, "{}", expected(40.0, true));
        assert_eq!(expected(24.0, false), 0.9);
        assert_eq!(fits_at(&settings, degrees(24.0), [false, true])[0], fits[0]);
        // 24° down, read 0.82 without the camera: relaxed open (was half closed)
        let sent = camera_samples_down(&settings, 24.0, 2.0, |_| [0.82; 2], |_| None);
        assert!(sent.last().unwrap().lids.iter().all(|lid| (lid - 0.75).abs() < 1e-3), "{:?}", sent.last().unwrap().lids);
        let before = lid_to_vrcft(lid_inputs([0.82; 2], degrees(24.0), [1.0; 2], &settings)[0], &settings);
        assert!(before < 0.65, "{before}");
        // The author's fit (1.000 open looking up, ahead and down): 0.86 is expected 24° down, so 0.82 is nearly open
        let author = Settings {
            lid_fit_closed_left: Some(0.003),
            lid_fit_down_left: Some(1.0),
            lid_fit_closed_right: Some(0.046),
            lid_fit_down_right: Some(1.0),
            ..settings.clone()
        };
        let sent = camera_samples_down(&author, 24.0, 2.0, |_| [0.82; 2], |_| None);
        let before = lid_to_vrcft(lid_inputs([0.82; 2], degrees(24.0), [1.0; 2], &author)[0], &author);
        assert!(sent.last().unwrap().lids.iter().all(|lid| *lid > 0.7) && before < 0.6, "{:?} {before}", sent.last().unwrap().lids);
        // Up to 15° down nothing changes: the same eyelids with the snap off as without this
        let off = Settings { lid_open_snap: LID_RELAXED, ..settings.clone() };
        for deg in [0.0, 10.0, 15.0] {
            let sent = camera_samples_down(&off, deg, 1.0, |_| [0.7; 2], |_| None);
            let plain = lid_inputs([0.7; 2], degrees(deg), [1.0; 2], &off).map(|value| lid_to_vrcft(value, &off));
            let last = sent.last().unwrap().lids;
            assert!((last[0] - plain[0]).abs() < 1e-4 && (last[1] - plain[1]).abs() < 1e-4, "{deg}: {last:?} {plain:?}");
        }
    }

    /// The camera's values with each eye's eyelid, squint and closed flag as given.
    fn camera_eyes(eyes: [(f32, f32, bool); 2]) -> Live {
        let mut live = camera(0.75, 0.0);
        for (eye, (lid, squint, closed)) in live.eyes.iter_mut().zip(eyes) {
            (eye.lid, eye.squint, eye.closed) = (lid, squint, closed);
        }
        live
    }

    fn camera_settings() -> Settings {
        Settings {
            lid_calibration: false,
            ..settings()
        }
    }

    /// Two seconds of samples with the camera's "closed" per eye from `closed(sample index)` (eyelid 0 then, else
    /// relaxed open) and the eye tracker's openness from `openness`.
    fn closed_run(
        settings: &Settings,
        closed: impl Fn(usize) -> [bool; 2],
        openness: impl Fn(usize) -> [f32; 2],
    ) -> Vec<Sample> {
        let mut smoother = Smoother::new(settings);
        camera_samples(settings, &mut smoother, 100.0, 2.0, openness, |i| {
            let [left, right] = closed(i).map(|closed| (if closed { 0.0 } else { 0.75 }, 0.0, closed));
            Some(camera_eyes([left, right]))
        })
    }

    #[test]
    fn the_cameras_closed_in_one_eye_waits_until_it_is_a_blink_or_a_wink() {
        let settings = camera_settings();
        let open = |_: usize| [1.0; 2];
        // The right eye's camera says closed for 5 samples while the left one sees its eye open and the eye tracker
        // reads both open: held back, the right eye stays open
        let flicker = |i: usize| [false, (40..45).contains(&i)];
        let sent = closed_run(&settings, flicker, open);
        assert!(sent.iter().all(|sample| sample.lids[1] > 0.7), "{:?}", sent[43].lids);
        assert!(sent[40..45].iter().all(|sample| sample.close_held == [false, true]));
        assert!(!sent[45].close_held[1] && !sent[39].close_held[1]);
        // As before without the gate: closed at once
        let ungated = Settings { camera_close_gate: false, ..settings.clone() };
        let sent = closed_run(&ungated, flicker, open);
        assert_eq!(sent[41].lids[1], 0.0);
        assert!(sent.iter().all(|sample| sample.close_held == [false; 2]));
        // Both cameras closed (a blink), also two samples apart: both eyes close
        let sent = closed_run(&settings, |i| [(40..55).contains(&i), (40..55).contains(&i)], open);
        assert_eq!(sent[41].lids, [0.0; 2]);
        let sent = closed_run(&settings, |i| [(40..55).contains(&i), (42..57).contains(&i)], open);
        assert_eq!(sent[40].close_held, [true, false]);
        assert_eq!(sent[43].lids, [0.0; 2]);
        // ...and once let through, a closing stays through to its end, also after the other eye has opened
        assert_eq!(sent[56].lids[1], 0.0);
        // The eye tracker reads the other eye closing (it caught that eye of the blink, the camera this one): a blink
        let sent = closed_run(&settings, flicker, |i| if (38..47).contains(&i) { [0.4, 1.0] } else { [1.0; 2] });
        let closed = |sample: &Sample| sample.lids[1] == 0.0 && !sample.close_held[1];
        assert!(sent[40..45].iter().all(closed), "{:?}", sent[41].lids);
        // A wink, which the eye tracker reads open all along (SteamOS 0.4.3): closed from CLOSE_WINK_S (18 samples) on,
        // the other eye open (shorter than CAMERA_CLOSED_DOUBT_S: these samples have the eye server sure of the eye,
        // and a longer one is SideCheck's to doubt)
        let wink = |i: usize| [false, (40..84).contains(&i)];
        let sent = closed_run(&settings, wink, open);
        assert!(sent[40..57].iter().all(|sample| sample.lids[1] > 0.1 && sample.close_held[1]), "{:?}", sent[50].lids);
        let winked = |sample: &Sample| sample.lids[1] == 0.0 && sample.lids[0] > 0.7;
        assert!(sent[59..84].iter().all(winked), "{:?}", sent[60].lids);
        // Looking 25 degrees down both cameras read closed: held back, the eyes stay open...
        let both = |i: usize| [(40..130).contains(&i); 2];
        let down = camera_samples_down(&settings, 25.0, 2.0, open, |i| {
            let [left, right] = both(i).map(|closed| (if closed { 0.0 } else { 0.75 }, 0.0, closed));
            Some(camera_eyes([left, right]))
        });
        // (from CAMERA_CLOSED_DOUBT_S on, with the eye server sure of open eyes, SideCheck takes them as open first)
        let held_open = |sample: &Sample| {
            (sample.close_held == [true; 2] || sample.closed_overruled == [true; 2])
                && sample.lids.iter().all(|lid| *lid > 0.5)
        };
        assert!(down[40..130].iter().all(held_open), "{:?}", down[60].lids);
        assert!(down[40..80].iter().all(|sample| sample.close_held == [true; 2]));
        // ...unless the eye tracker reads an eye shut: a blink while looking down closes (it may catch one eye only)
        let shut = |i: usize| if (40..55).contains(&i) { [0.0, 0.6] } else { [1.0; 2] };
        let blink_down = camera_samples_down(&settings, 25.0, 2.0, shut, |i| {
            let closed = (40..55).contains(&i);
            Some(camera_eyes([(if closed { 0.0 } else { 0.75 }, 0.0, closed); 2]))
        });
        assert!(blink_down[42..55].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", blink_down[45].lids);
        // Looking down, the eye tracker's own eyelid of the open left eye goes 0.45 / 0.52 sample by sample (one wearer,
        // 2026-10-16) while the right eye's camera says closed: not a blink, the right eye stays open all along
        let hover = |i: usize| [if i % 2 == 0 { 0.45 } else { 0.52 }, 0.7];
        let right = |i: usize| [false, (40..130).contains(&i)];
        let hovering = camera_samples_down(&settings, 25.0, 2.0, hover, |i| {
            let [left, right] = right(i).map(|closed| (if closed { 0.0 } else { 0.75 }, 0.0, closed));
            Some(camera_eyes([left, right]))
        });
        assert!(hovering[40..130].iter().all(|sample| sample.lids[1] > 0.5), "{:?}", hovering[61].lids);
        // 10 degrees down is not far enough for that: a blink of both cameras closes
        let blink_10 = camera_samples_down(&settings, 10.0, 2.0, open, |i| {
            let closed = (40..55).contains(&i);
            Some(camera_eyes([(if closed { 0.0 } else { 0.75 }, 0.0, closed); 2]))
        });
        assert!(blink_10[41..55].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", blink_10[45].lids);
        // Without the other eye's camera values there is nothing to pair with: closed at once, as before
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 1.0, open, |i| {
            let closed = (40..45).contains(&i);
            let mut live = camera_eyes([(0.75, 0.0, false), (if closed { 0.0 } else { 0.75 }, 0.0, closed)]);
            live.fresh[0] = false;
            Some(live)
        });
        assert_eq!(sent[41].lids[1], 0.0);
    }

    #[test]
    fn a_blink_the_camera_sees_open_still_closes() {
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        // 200 ms shut on the eye server, while the camera sees both eyes open and not closed all along
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            1.0,
            |i| if (45..63).contains(&i) { [0.2; 2] } else { [0.8; 2] },
            |_| Some(camera(0.75, 0.0)),
        );
        // (one sample late, through the 3-sample median)
        assert!(sent[46..64].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[60].lids);
        assert!(sent.iter().all(|sample| sample.lid_from == [LidFrom::EyeServer; 2]));
        // One eye caught by the eye server, the other only half closing: the blink sync still closes both
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            1.0,
            |i| if (45..63).contains(&i) { [0.2, 0.4] } else { [0.8; 2] },
            |_| Some(camera(0.75, 0.0)),
        );
        assert!(sent[46..64].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[60].lids);
    }

    #[test]
    fn an_eye_the_camera_sees_open_for_longer_than_a_blink_takes_its_eyelid() {
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        // The left eye squints for a second: the eye server reads it closed, the camera narrowed (0.3, not closed)
        let squinting = |i: usize| (90..180).contains(&i);
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            3.0,
            |i| if squinting(i) { [0.2, 0.8] } else { [0.8; 2] },
            |i| Some(camera_eyes([if squinting(i) { (0.3, 0.8, false) } else { (0.75, 0.0, false) }, (0.75, 0.0, false)])),
        );
        // Closed for CAMERA_DOUBT_GRACE (27 samples), as a blink would be
        assert!(sent[91..117].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[116].lids);
        assert_eq!(sent[116].lid_from[0], LidFrom::EyeServer);
        // Then the camera's eyelid, not closed
        assert_eq!(sent[119].lid_from, [LidFrom::CameraOpen, LidFrom::EyeServer]);
        assert!(sent[119].lids[0] > 0.0);
        assert!(sent[140..180].iter().all(|sample| (sample.lids[0] - 0.3).abs() < 0.01), "{:?}", sent[140].lids);
        // Back to the eye server's once the two have agreed for CAMERA_AGREE_HOLD (18 samples)
        assert_eq!(sent[195].lid_from[0], LidFrom::CameraOpen);
        assert_eq!(sent[201].lid_from[0], LidFrom::EyeServer);
        assert!((sent.last().unwrap().lids[0] - LID_RELAXED).abs() < 0.01);
        // Without the camera's values, as before: closed all along
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, |i| if squinting(i) { [0.2, 0.8] } else { [0.8; 2] }, |_| None);
        assert!(sent[91..180].iter().all(|sample| sample.lids[0] == 0.0));
    }

    #[test]
    fn a_squint_both_read_narrow_is_not_handed_to_a_camera_that_reads_it_lower() {
        // The reporter's squint (2026-11-19, a provisional user calibration): the camera reads both eyes narrowed right
        // down (eyelid 0, squint 1, not closed), the eye server the right eye just below the doubt line (VRCFT 0.27)
        // and the left just above it (0.40), and both at 0.00 for 0.2 s (a misread: the eyes stayed open). The right
        // eye's eyelid became the camera's after CAMERA_DOUBT_GRACE and went out closed, 0.00, while the squint lasted
        let settings = camera_settings();
        let squint = |i: usize| (90..270).contains(&i);
        let misread = |i: usize| (117..135).contains(&i);
        let openness = |i: usize| {
            if misread(i) {
                [0.0; 2]
            } else if squint(i) {
                [0.567, 0.48]
            } else {
                [0.9; 2]
            }
        };
        let narrowed = |i: usize| Some(if squint(i) { camera_eyes([(0.0, 1.0, false); 2]) } else { camera(0.75, 0.0) });
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 4.0, openness, narrowed);
        assert!(sent.iter().all(|sample| !sample.lid_from.contains(&LidFrom::CameraOpen)));
        // The misread goes out as the eye server reads it, as a blink would; before and after it, its eyelids
        assert!(sent[122..135].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[125].lids);
        assert!(sent[95..117].iter().chain(&sent[145..270]).all(|sample| sample.lids[0] > 0.3 && sample.lids[1] > 0.2));
        // Where the camera does see the eye more open than the eye server (the eye server reads it shut), the camera's
        // eyelid takes over after the grace, as before
        let shut = |i: usize| if squint(i) { [0.567, 0.0] } else { [0.9; 2] };
        let open_right = |i: usize| {
            Some(if squint(i) { camera_eyes([(0.0, 1.0, false), (0.6, 0.0, false)]) } else { camera(0.75, 0.0) })
        };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 4.0, shut, open_right);
        assert_eq!(sent[150].lid_from, [LidFrom::EyeServer, LidFrom::CameraOpen]);
        assert!(sent[150..270].iter().all(|sample| (sample.lids[1] - 0.6).abs() < 0.05), "{:?}", sent[150].lids);
        // With --camera-lid-floor the camera's eyelid goes out at the floor or more, so it is more open than the eye
        // server's 0.27 and takes over as before
        let floor = Settings { camera_lid_floor: 0.3, ..settings.clone() };
        let mut smoother = Smoother::new(&floor);
        let sent = camera_samples(&floor, &mut smoother, 100.0, 4.0, openness, narrowed);
        assert_eq!(sent[200].lid_from[1], LidFrom::CameraOpen);
        assert!(sent[150..270].iter().all(|sample| sample.lids[1] >= 0.3 - 1e-6), "{:?}", sent[150].lids);
    }

    #[test]
    fn an_eye_on_the_cameras_eyelid_that_squints_further_goes_out_as_the_eye_server_reads_it() {
        // A squint's onset the camera reads more open than the eye server (the right eye: VRCFT 0.15 on the eye server,
        // 0.5 on the camera) for longer than the grace hands the eye to the camera's eyelid; then the camera's eyelid
        // falls to 0 (squint 1, not closed) while the eye server reads the eye at 0.27, closing. That neither adds to
        // the doubt nor clears it, so the eye stays on the camera's eyelid, and it went out at 0 while that lasted
        let settings = Settings { lid_sync: 0.0, ..camera_settings() };
        let onset = |i: usize| (90..126).contains(&i);
        let narrower = |i: usize| (126..270).contains(&i);
        let reopened = |i: usize| (270..330).contains(&i);
        let openness = |i: usize| {
            if onset(i) {
                [0.9, 0.4]
            } else if narrower(i) || reopened(i) {
                [0.9, 0.48]
            } else {
                [0.9; 2]
            }
        };
        let right = |i: usize| {
            if onset(i) {
                (0.5, 0.3, false)
            } else if narrower(i) {
                (0.0, 1.0, false)
            } else if reopened(i) {
                (0.6, 0.0, false)
            } else {
                (0.75, 0.0, false)
            }
        };
        let camera_at = |i: usize| Some(camera_eyes([(0.75, 0.0, false), right(i)]));
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 4.0, openness, camera_at);
        assert_eq!(sent[124].lid_from[1], LidFrom::CameraOpen);
        assert!((sent[124].lids[1] - 0.5).abs() < 0.05, "{:?}", sent[124].lids);
        // Still on the camera's eyelid, but out as the eye server reads it (0.27), the more open of the two
        assert!(sent[140..270].iter().all(|sample| sample.lid_from[1] == LidFrom::CameraOpen));
        assert!(sent[140..270].iter().all(|sample| (sample.lids[1] - 0.27).abs() < 0.02), "{:?}", sent[140].lids);
        // Where the camera sees it more open again, its eyelid
        assert!(sent[290..330].iter().all(|sample| (sample.lids[1] - 0.6).abs() < 0.05), "{:?}", sent[290].lids);
    }

    #[test]
    fn a_widening_eased_out_that_lands_on_relaxed_open_does_not_pop_back_up() {
        // Held wide, then back to relaxed open and wobbling across it (1.0 for 0.67 s, 0.74, 0.76, 0.74, 0.76): the
        // easing's widening would have gone back out at once (0.74, then about 0.90)
        let mut smoother = Smoother::new(&settings());
        for _ in 0..60 {
            smoother.smooth_widen(NOMINAL_DT, [1.0; 2]);
        }
        assert!(smoother.smooth_widen(NOMINAL_DT, [1.0; 2]).iter().all(|lid| *lid > 0.98));
        for (lid, most) in [(0.74, 0.74), (0.76, 0.751), (0.74, 0.74), (0.76, 0.751)] {
            let out = smoother.smooth_widen(NOMINAL_DT, [lid; 2]);
            assert!(out.iter().all(|out| (lid <= LID_RELAXED && *out == lid) || *out <= most), "{lid} -> {out:?}");
        }
        // Closing goes out at once
        for _ in 0..60 {
            smoother.smooth_widen(NOMINAL_DT, [1.0; 2]);
        }
        assert_eq!(smoother.smooth_widen(NOMINAL_DT, [0.3; 2]), [0.3; 2]);
    }

    #[test]
    fn short_bursts_of_the_cameras_widening_do_not_flicker_the_eyes_wide() {
        // The reporter's dark step (2026-11-19, no user calibration): the camera read the eyes a little widened, with
        // bursts to 0.88-1.0 for 100-150 ms every 0.5-1 s. Once the widen sustain had passed on the small widening,
        // each burst went out, and the eyelids crossed VRCFT 0.85 4-5 times in 8 s
        let settings = Settings { lid_sync: 0.0, ..camera_settings() };
        let burst = |i: usize| i % 60 >= 48;
        let held = |i: usize| (300..500).contains(&i);
        let blink = |i: usize| (500..515).contains(&i);
        let lid = |i: usize| if held(i) { 1.0 } else if burst(i) { 0.9 } else { 0.77 };
        let camera_at = |i: usize| {
            Some(if blink(i) { camera_eyes([(0.0, 0.0, true); 2]) } else { camera(lid(i), 0.0) })
        };
        let openness = |i: usize| if blink(i) { [0.0; 2] } else { [0.9; 2] };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 6.0, openness, camera_at);
        // The bursts never go out visibly widened, while the small widening still goes out
        assert!(sent[..300].iter().all(|sample| sample.lids.iter().all(|lid| *lid < 0.85)), "{:?}", sent[59].lids);
        assert!(sent[40].lids.iter().all(|lid| *lid > LID_RELAXED), "{:?}", sent[40].lids);
        // A held widen shows promptly (its sustain has long passed): visibly within 0.1 s, nearly all of it in 0.5 s
        assert!(sent[309].lids.iter().all(|lid| *lid > 0.85), "{:?}", sent[309].lids);
        assert!(sent[345..500].iter().all(|sample| sample.lids.iter().all(|lid| *lid > 0.97)), "{:?}", sent[345].lids);
        // A blink from it closes as fast as without the easing: shut 3 samples in
        assert!(sent[503].lids.iter().all(|lid| *lid < 0.1), "{:?}", sent[503].lids);
    }

    #[test]
    fn an_eye_stuck_shut_on_the_eye_server_counts_in_a_gaze_capture_while_the_camera_sees_it_open() {
        // 2026-10-11: the eye server read the right eye 0.000 for a whole wear, the camera saw it open (about 0.75)
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, |_| [0.8, 0.0], |_| Some(camera(0.75, 0.0)));
        // Not before the camera's eyelid takes over (CAMERA_DOUBT_GRACE, as for a blink); from then on, all along
        assert!(sent[..20].iter().all(|sample| !sample.capture_usable() && sample.camera_open() == [false; 2]));
        assert!(sent[40..].iter().all(|sample| sample.camera_open() == [false, true] && sample.capture_usable()));
        // Without the camera's values, as before: none
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, |_| [0.8, 0.0], |_| None);
        assert!(sent.iter().all(|sample| !sample.capture_usable()));
    }

    #[test]
    fn an_eye_stuck_shut_counts_in_a_gaze_capture_by_its_pupil_before_the_wear_has_a_baseline() {
        // Issue 43's second recording: the eye server read the open left eye 0.000, the camera saw its pupil clearly
        // (confidence about 0.97) for the 74 s before the wear had a baseline (calib_state 2: calibrated for this user
        // only), so its eyelid was never the camera's
        let settings = camera_settings();
        let seen = |confidence: f32, closed: bool| {
            let mut live = camera_eyes([(0.75, 0.0, closed), (0.75, 0.0, false)]);
            live.calib_state = 2;
            for eye in &mut live.eyes {
                eye.confidence = confidence;
            }
            live
        };
        let stuck = |_: usize| [0.0, 0.8];
        let run = |settings: &Settings, openness: &dyn Fn(usize) -> [f32; 2], camera: &dyn Fn(usize) -> Option<Live>| {
            let mut smoother = Smoother::new(settings);
            camera_samples(settings, &mut smoother, 100.0, 3.0, openness, camera)
        };
        let sent = run(&settings, &stuck, &|_| Some(seen(0.97, false)));
        assert!(sent.iter().all(|sample| sample.lid_from == [LidFrom::EyeServer; 2]));
        // Not before it has lasted longer than a blink (CAMERA_DOUBT_GRACE, 27 samples); from then on, all along
        assert!(sent[..26].iter().all(|sample| !sample.capture_usable() && sample.camera_open() == [false; 2]));
        assert!(sent[28..].iter().all(|sample| sample.capture_usable() && sample.camera_open() == [true, false]));
        // Only for the capture: everything sent is as without the pupil
        let without = run(&settings, &stuck, &|_| Some(seen(0.0, false)));
        assert!(without.iter().all(|sample| !sample.capture_usable()));
        for (with, without) in sent.iter().zip(&without) {
            assert_eq!((with.lids, with.gaze, with.gaze_held), (without.lids, without.gaze, without.gaze_held));
        }
        // The camera's "closed", a confidence no higher than CAMERA_PUPIL_SEEN_WARMUP (no baseline yet), stale values,
        // or camera_lids off: never
        let stale = |_: usize| {
            let mut live = seen(0.97, false);
            live.fresh[0] = false;
            Some(live)
        };
        let off = Settings { camera_lids: false, ..settings.clone() };
        let never: [Vec<Sample>; 4] = [
            run(&settings, &stuck, &|_| Some(seen(0.97, true))),
            run(&settings, &stuck, &|_| Some(seen(CAMERA_PUPIL_SEEN_WARMUP, false))),
            run(&settings, &stuck, &stale),
            run(&off, &stuck, &|_| Some(seen(0.97, false))),
        ];
        for (case, sent) in never.iter().enumerate() {
            assert!(sent.iter().all(|sample| !sample.capture_usable() && sample.camera_open() == [false; 2]), "{case}");
        }
        // A blink the camera sees closed (10 samples, the pupil lost the sample before: both eyelid lines alone, 0.15
        // without a baseline) doesn't count, and it goes on right after it
        let blink = |i: usize| (100..110).contains(&i);
        let lost = |i: usize| Some(seen(if i == 99 { 0.15 } else { 0.97 }, blink(i)));
        let sent = run(&settings, &stuck, &lost);
        assert!(sent[90..99].iter().all(Sample::capture_usable));
        assert!(sent[99..110].iter().all(|sample| !sample.capture_usable()));
        assert!(sent[110..].iter().all(Sample::capture_usable));
        // Longer than CAMERA_AGREE_HOLD (30 samples): the blink time again after it
        let long = |i: usize| (100..130).contains(&i);
        let sent = run(&settings, &stuck, &|i| Some(seen(0.97, long(i))));
        assert!(sent[100..156].iter().all(|sample| !sample.capture_usable()));
        assert!(sent[158..].iter().all(Sample::capture_usable));
        // So is one before it counted (at 10 samples in): it starts over
        let early = |i: usize| (10..20).contains(&i);
        let sent = run(&settings, &stuck, &|i| Some(seen(0.97, early(i))));
        assert!(sent[..46].iter().all(|sample| !sample.capture_usable()));
        assert!(sent[48..].iter().all(Sample::capture_usable));
        // A single stale sample every 20 (issue 46) doesn't
        let gaps = |i: usize| {
            let mut live = seen(0.97, false);
            live.fresh[0] = i % 20 != 19;
            Some(live)
        };
        assert!(run(&settings, &stuck, &gaps)[28..].iter().all(Sample::capture_usable));
        // An eye the eye server reads open is not camera-open (the panel fits its eyelid as usual), and counts anyway
        let sent = run(&settings, &|_| [0.8; 2], &|_| Some(seen(0.97, false)));
        assert!(sent.iter().all(|sample| sample.capture_usable() && sample.camera_open() == [false; 2]));
        // Not through a stale sample either
        let sent = run(&settings, &|_| [0.8; 2], &gaps);
        assert!(sent.iter().all(|sample| sample.camera_open() == [false; 2]));
        // A reading that dips above the floor for a sample mid-stretch counts as open there, and no new grace after it
        let hover = |i: usize| if i == 60 { [0.35, 0.8] } else { [0.0, 0.8] };
        let sent = run(&settings, &hover, &|_| Some(seen(0.97, false)));
        assert_eq!(sent[60].camera_open(), [false; 2]);
        assert!(sent[28..].iter().all(Sample::capture_usable));
        assert!(sent[61..].iter().all(|sample| sample.camera_open() == [true, false]));
        // Above it for longer than CAMERA_GAP_HOLD (25 samples): the grace again after it
        let away = |i: usize| if (60..85).contains(&i) { [0.35, 0.8] } else { [0.0, 0.8] };
        let sent = run(&settings, &away, &|_| Some(seen(0.97, false)));
        assert!(sent[85..111].iter().all(|sample| !sample.capture_usable()));
        assert!(sent[113..].iter().all(Sample::capture_usable));
        // An eye the eye server reads open, then stuck: the grace from the drop, not from when the pupil was first seen
        let sent = run(&settings, &|i| if i < 60 { [0.8; 2] } else { [0.0, 0.8] }, &|_| Some(seen(0.97, false)));
        assert!(sent[..60].iter().all(Sample::capture_usable));
        assert!(sent[60..86].iter().all(|sample| !sample.capture_usable() && sample.camera_open() == [false; 2]));
        assert!(sent[88..].iter().all(Sample::capture_usable));
        // A blink of an eye the eye server reads well: below the floor at once, the camera still sure of the pupil for
        // 0.15 s (14 samples), then closed. It never counts
        let blink_eye = |i: usize| if (50..75).contains(&i) { [0.1, 0.8] } else { [0.8; 2] };
        let onset = |i: usize| Some(seen(0.97, (64..78).contains(&i)));
        let sent = run(&settings, &blink_eye, &onset);
        assert!(sent.iter().all(|sample| sample.camera_open() == [false; 2]));
        assert!(sent[50..75].iter().all(|sample| !sample.capture_usable()));
        // At 15 frames a second it waits CAMERA_DOUBT_FRAMES of them (0.53 s, 48 samples)
        let slow = |_: usize| {
            let mut live = seen(0.97, false);
            live.frame_ns = [66_666_667; 2];
            Some(live)
        };
        let sent = run(&settings, &stuck, &slow);
        assert!(!sent[46].capture_usable() && sent[49].capture_usable());
    }

    #[test]
    fn an_eye_stuck_shut_counts_in_a_gaze_capture_by_its_pupil_during_the_cameras_warm_up() {
        // Issue 43, a user's recordings on 0.10.3-beta.1: before the wear's baseline the camera's confidence for an eye
        // still in its warm-up is 0.3 at most (CAMERA_PUPIL_SEEN_WARMUP), with the pupil seen clearly 0.25-0.30
        let settings = camera_settings();
        let seen = |confidence: f32, calib_state: u32| {
            let mut live = camera(0.75, 0.0);
            live.calib_state = calib_state;
            for eye in &mut live.eyes {
                eye.confidence = confidence;
            }
            live
        };
        let run = |camera: Live| {
            let mut smoother = Smoother::new(&settings);
            camera_samples(&settings, &mut smoother, 100.0, 3.0, |_| [0.0, 0.8], |_| Some(camera))
        };
        // No baseline (calibrated for this user only), the pupil seen: after the grace (27 samples), all along
        let sent = run(seen(0.3, 2));
        assert!(sent.iter().all(|sample| sample.lid_from == [LidFrom::EyeServer; 2]));
        assert!(sent[..26].iter().all(|sample| !sample.capture_usable() && sample.camera_open() == [false; 2]));
        assert!(sent[28..].iter().all(|sample| sample.capture_usable() && sample.camera_open() == [true, false]));
        // Both eyelid lines without the pupil, or the pupil's size not settled yet (0.15 at most), or right at the
        // line; or an eye whose own warm-up is over while the wear has no baseline yet, both eyelid lines without the
        // pupil (0.35 with no calibration history, 0.5 with one), or anything above the cap up to CAMERA_PUPIL_SEEN:
        // never
        let above = |line: f32| f32::from_bits(line.to_bits() + 1);
        let lids_only = [((0.25 + 0.25) * 0.7f64) as f32, ((0.25 + 0.25) * 1.0f64) as f32];
        for confidence in [0.15, CAMERA_PUPIL_SEEN_WARMUP, above(CAMERA_WARMUP_CAP), 0.30001, 0.4]
            .into_iter()
            .chain(lids_only)
        {
            let sent = run(seen(confidence, 2));
            let never = sent.iter().all(|sample| !sample.capture_usable() && sample.camera_open() == [false; 2]);
            assert!(never, "{confidence}");
        }
        // The edges that count: just above CAMERA_PUPIL_SEEN_WARMUP, the cap itself (an eye in its warm-up with all
        // of its pupil and both eyelid lines: 0.3 x 1, worked out in f64 and sent as f32 as eyecam-rec does), and
        // just above CAMERA_PUPIL_SEEN
        let full = ((0.5 + 0.25 + 0.25) * 0.3f64) as f32;
        let edges = [above(CAMERA_PUPIL_SEEN_WARMUP), CAMERA_WARMUP_CAP, full, above(CAMERA_PUPIL_SEEN)];
        for confidence in edges {
            let sent = run(seen(confidence, 2));
            let counts = sent[28..].iter().all(|sample| sample.capture_usable() && sample.camera_open() == [true, false]);
            assert!(counts, "{confidence}");
        }
        // With a baseline (calibrated for this wear, or learnt: calib_state bit 0 or 2) CAMERA_PUPIL_SEEN as before:
        // 0.3 is no pupil then (the camera's eyelid takes over anyway, as for any eye it sees open)
        for calib_state in [1, 4, 6] {
            let pupil_open = |confidence: f32| -> Vec<[bool; 2]> {
                run(seen(confidence, calib_state)).iter().map(|sample| sample.pupil_open).collect()
            };
            assert!(pupil_open(0.3).iter().all(|open| *open == [false; 2]), "{calib_state}");
            assert!(pupil_open(0.97)[28..].iter().all(|open| *open == [true, false]), "{calib_state}");
        }
        // Everything sent is as without the pupil, in the warm-up too
        let (with, without) = (run(seen(0.3, 2)), run(seen(0.0, 2)));
        for (with, without) in with.iter().zip(&without) {
            assert_eq!((with.lids, with.gaze, with.gaze_held), (without.lids, without.gaze, without.gaze_held));
        }
    }

    #[test]
    fn both_eyes_stuck_shut_on_the_eye_server_do_not_hold_the_gaze_while_the_camera_sees_them_open() {
        // Issue 43: after a night in VR the eye server read both eyes 0.000, the camera saw them open (about 0.8-0.9)
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, |_| [0.0; 2], |_| Some(camera(0.8, 0.0)));
        // Held as for a blink until the camera's eyelids take over (CAMERA_DOUBT_GRACE, 27 samples) and then for
        // ONE_EYE_HOLD_MAX_S more; from then on not, and a gaze capture counts the samples from the takeover
        assert!(sent[..110].iter().all(|sample| sample.gaze_held));
        assert!(sent[40..].iter().all(|sample| sample.camera_open() == [true; 2] && sample.capture_usable()));
        assert!(sent[130..].iter().all(|sample| !sample.gaze_held));
        // A blink the camera sees closed in the middle still holds it, and the gaze goes on right after (one shorter
        // than CAMERA_AGREE_HOLD: a longer one hands the eyelid back to the eye server, see Smoother::check_lids)
        let mut smoother = Smoother::new(&settings);
        let blink = |i: usize| (200..212).contains(&i);
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            3.0,
            |_| [0.0; 2],
            |i| Some(if blink(i) { camera_eyes([(0.0, 0.0, true); 2]) } else { camera(0.8, 0.0) }),
        );
        assert!(!sent[199].gaze_held && !sent[214].gaze_held);
        assert!(sent[201..212].iter().all(|sample| sample.gaze_held));
        // A blink on an eye the eye server reads open still holds it (the camera never has the eyelid)
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            2.0,
            |i| if (100..120).contains(&i) { [0.0; 2] } else { [0.8; 2] },
            |_| Some(camera(0.75, 0.0)),
        );
        assert!(sent[101..120].iter().all(|sample| sample.gaze_held));
        assert!(!sent[90].gaze_held && !sent[170].gaze_held);
        // Without the camera's values, as before: held all along
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, |_| [0.0; 2], |_| None);
        assert!(sent.iter().all(|sample| sample.gaze_held && !sample.capture_usable()));
    }

    #[test]
    fn eyes_on_the_camera_ease_open_from_camera_lid_open_snap() {
        // Swept over the camera's eyelid, the eye server reading the eyes a little low (raised to the camera's, see
        // raised_to_camera): a small dip below relaxed open goes out open, one well below it (a squint) as before, and
        // nothing goes lower; without the camera's values nothing changes
        let on = camera_settings();
        let off = Settings { camera_lid_open_snap: LID_RELAXED, ..camera_settings() };
        let last = |settings: &Settings, lid: Option<f32>| {
            let mut smoother = Smoother::new(settings);
            let camera = |_| lid.map(|lid| camera(lid, 0.0));
            camera_samples(settings, &mut smoother, 100.0, 2.0, |_| [0.6; 2], camera).last().unwrap().lids[0]
        };
        let (mut eased, mut kept) = (0, 0);
        for step in 6..=15 {
            let lid = step as f32 * 0.05;
            let (before, after) = (last(&off, Some(lid)), last(&on, Some(lid)));
            assert!(after >= before - 1e-6, "{lid}: {before} -> {after}");
            if (0.69..0.745).contains(&before) {
                assert!(after > 0.749, "{lid}: {before} -> {after}");
                eased += 1;
            }
            if before < 0.6 {
                assert!((after - before).abs() < 1e-6, "{lid}: {before} -> {after}");
                kept += 1;
            }
        }
        assert!(eased > 0 && kept > 0, "{eased} {kept}");
        assert_eq!(last(&off, None), last(&on, None));
    }

    #[test]
    fn single_stale_camera_samples_do_not_start_the_doubt_over() {
        // Issue 46: the eye server read the left eye shut all along, the camera saw it open, but single stale samples
        // (one every 20, about 0.22 s) started the doubt over before CAMERA_DOUBT_GRACE: it went out closed all along
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        let stale = |i: usize| i % 20 == 10;
        let sent = camera_samples(&settings, &mut smoother, 100.0, 4.0, |_| [0.03, 0.8], |i| {
            let mut live = camera(0.75, 0.0);
            live.fresh[0] = !stale(i);
            Some(live)
        });
        // On the camera's eyelid as without the gaps (CAMERA_DOUBT_GRACE, counted on the fresh samples only), then
        // through them too
        assert!(sent[..20].iter().all(|sample| sample.lids[0] == 0.0));
        assert!(sent[60..].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraOpen), "{:?}", sent[80].lid_from);
        assert!(sent[90..].iter().all(|sample| (sample.lids[0] - LID_RELAXED).abs() < 0.01), "{:?}", sent[100].lids);
        // A gap longer than CAMERA_GAP_HOLD still hands the eye back to the eye server's, closed
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 4.0, |_| [0.03, 0.8], |i| {
            let mut live = camera(0.75, 0.0);
            live.fresh[0] = !(180..270).contains(&i);
            Some(live)
        });
        assert_eq!(sent[170].lid_from[0], LidFrom::CameraOpen);
        assert!(sent[220..270].iter().all(|sample| sample.lid_from[0] == LidFrom::EyeServer && sample.lids[0] < 0.05));
        // A stale sample just after the camera saw the eye close stays closed, not on the camera's last open eyelid at
        // the floor (and the blink hold goes on)
        let settings = Settings { camera_lid_floor: 0.25, ..camera_settings() };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 1.0, |_| [0.03, 0.8], |i| {
            let mut live = camera(0.75, 0.0);
            // (both eyes, a blink: one eye alone is held back by CloseGate first)
            if i >= 40 {
                for eye in &mut live.eyes {
                    (eye.lid, eye.closed) = (0.0, true);
                }
            }
            live.fresh[0] = i != 45;
            Some(live)
        });
        assert_eq!(sent[39].lid_from[0], LidFrom::CameraOpen);
        assert!(sent[40..60].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[45].lids);
        assert_ne!(sent[45].lid_from[0], LidFrom::CameraOpen);
    }

    #[test]
    fn short_jumps_up_do_not_hand_a_squinting_eye_back() {
        let settings = camera_settings();
        let mut smoother = Smoother::new(&settings);
        // Squinting for two seconds, the eye server's reading jumping to open for 120 ms (11 samples) twice
        let reading = |i: usize| match i {
            90..=269 if !(150..161).contains(&i) && !(200..211).contains(&i) => [0.2, 0.8],
            _ => [0.8; 2],
        };
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, reading, |i| {
            Some(camera_eyes([if (90..270).contains(&i) { (0.3, 0.8, false) } else { (0.75, 0.0, false) }, (0.75, 0.0, false)]))
        });
        assert!(sent[120..270].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraOpen));
        assert!(sent[140..270].iter().all(|sample| sample.lids[0] > 0.25), "never closed again");
    }

    #[test]
    fn an_eye_squinting_along_with_a_closed_one_is_not_pulled_shut_once_the_camera_takes_over() {
        let settings = camera_settings();
        // The right eye held shut for 1.5 s; the left squints along: the eye server reads it at VRCFT 0.15, below
        // --blink-sync-below (0.35), the camera at 0.35 and not closed
        let shut = |i: usize| (90..225).contains(&i);
        let openness = |i: usize| if shut(i) { [0.4, 0.2] } else { [0.8; 2] };
        let cameras = |i: usize| {
            Some(if shut(i) {
                camera_eyes([(0.35, 0.8, false), (0.0, 0.0, true)])
            } else {
                camera(0.75, 0.0)
            })
        };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, openness, cameras);
        // Pulled shut with the right eye for the grace period, as a blink caught in one eye would be
        assert!(sent[92..116].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[110].lids);
        // Then its own eyelid, from the camera, while the right eye stays shut
        assert!(sent[150..225].iter().all(|sample| sample.lids[0] > 0.3 && sample.lids[1] == 0.0), "{:?}", sent[150].lids);
        // Without the camera: shut all along (the behaviour this replaces)
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, openness, |_| None);
        assert!(sent[92..225].iter().all(|sample| sample.lids == [0.0; 2]));
    }

    #[test]
    fn a_slow_camera_waits_longer_before_taking_over() {
        let settings = camera_settings();
        // The eye server reads the left eye closed for 0.4 s while the camera sees it open
        let openness = |i: usize| if (90..126).contains(&i) { [0.2, 0.8] } else { [0.8; 2] };
        let narrowed = |frame_ns: u64| {
            move |_| {
                let mut live = camera_eyes([(0.3, 0.8, false), (0.75, 0.0, false)]);
                live.frame_ns = [frame_ns; 2];
                Some(live)
            }
        };
        // 90 frames a second: CAMERA_DOUBT_GRACE (0.3 s) it is
        let mut smoother = Smoother::new(&settings);
        let fast = camera_samples(&settings, &mut smoother, 100.0, 2.0, openness, narrowed(11_111_111));
        assert_eq!(fast[122].lid_from[0], LidFrom::CameraOpen);
        // 15 a second: CAMERA_DOUBT_FRAMES of them (0.53 s), longer than this
        let mut smoother = Smoother::new(&settings);
        let slow = camera_samples(&settings, &mut smoother, 100.0, 2.0, openness, narrowed(66_666_667));
        assert!(slow[91..127].iter().all(|sample| sample.lids[0] == 0.0 && sample.lid_from[0] == LidFrom::EyeServer));
    }

    /// 4 s of samples with both eyes looking `left_deg` to the left (the left eye outward), the eye server reading each
    /// eye shut over `shut[eye]` (else 0.9) and unsure of both all along (so only looking to the side doubts the camera,
    /// not CAMERA_CLOSED_DOUBT_S), and the camera seeing the left eye closed over `cam` (else at 0.6).
    fn side_samples(
        settings: &Settings,
        left_deg: f32,
        shut: [std::ops::Range<usize>; 2],
        cam: std::ops::Range<usize>,
    ) -> Vec<Sample> {
        let mut smoother = Smoother::new(settings);
        let direction = [-left_deg.to_radians().tan(), 0.0, -1.0];
        (0..360)
            .map(|i| {
                let data = EyeData {
                    sample_time: 100.0 + i as f64 / 90.0,
                    gaze: [direction; 2],
                    fixation_point: direction,
                    openness: [0, 1].map(|eye| if shut[eye].contains(&i) { 0.1 } else { 0.9 }),
                    pre_fusion_covariance: [[2.0 * CAMERA_CLOSED_DOUBT_VARIANCE; 3]; 2],
                    ..EyeData::default()
                };
                let closed = cam.contains(&i);
                let camera = camera_eyes([(if closed { 0.0 } else { 0.6 }, 0.0, closed), (0.75, 0.0, false)]);
                process(settings, &mut smoother, [1.0; 2], &data, Some(&camera))
            })
            .collect()
    }

    #[test]
    fn the_cameras_closed_is_doubted_while_looking_to_the_side() {
        // One eye's camera only: without the close gate, which holds such a "closed" back until it is a wink
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        let run = |deg: f32, shut: [std::ops::Range<usize>; 2]| side_samples(&settings, deg, shut, 90..270);
        // gaze_angles' x is positive to the right: looking left is the left eye outward, the right eye inward
        let left = EyeData { gaze: [[-(25f32.to_radians().tan()), 0.0, -1.0]; 2], ..EyeData::default() };
        assert!(gaze_angles(left.gaze[0])[0] < 0.0);
        assert_eq!(outward_degrees(&left).map(f32::round), [25.0, -25.0]);
        // 25° outward or inward: the camera's last open eyelid instead
        for deg in [25.0, -25.0] {
            let sent = run(deg, [0..0, 0..0]);
            assert!(sent[90..270].iter().all(|sample| sample.lids[0] > 0.5 && sample.lid_from[0] != LidFrom::CameraClosed), "{deg}: {:?}", sent[100].lids);
        }
        // Straight ahead or 10° to the side: closed, as before
        for deg in [0.0, 10.0, -10.0] {
            let sent = run(deg, [0..0, 0..0]);
            assert!(sent[90..270].iter().all(|sample| sample.lids[0] == 0.0), "{deg}: {:?}", sent[100].lids);
            assert_eq!(sent[90].lid_from[0], LidFrom::CameraClosed, "{deg}");
        }
        // A blink the eye server reads in that eye still closes, and for CAMERA_SIDE_SHUT_RECENT after it the camera's
        // closed stands
        let sent = run(25.0, [150..160, 150..160]);
        assert!(sent[151..161].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[155].lids);
        assert!(sent[161..173].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[170].lids);
        assert!(sent[200..270].iter().all(|sample| sample.lids[0] > 0.5), "{:?}", sent[200].lids);
        // The other eye closing does not let a closed that began long before through
        let sent = run(25.0, [0..0, 150..170]);
        assert!(sent[152..170].iter().all(|sample| sample.lids[1] == 0.0), "{:?}", sent[160].lids);
        assert!(sent[90..270].iter().all(|sample| sample.lids[0] > 0.5), "{:?}", sent[160].lids);
    }

    #[test]
    fn a_blink_the_eye_server_reads_in_the_other_eye_only_still_closes_a_side_looking_eye() {
        let settings = camera_settings();
        // 2026-10-09 18:17: the camera sees the left eye shut for 0.1 s with the right eye's blink; the eye server reads
        // the left eye open
        let sent = side_samples(&settings, 25.0, [0..0, 150..161], 150..159);
        assert!(sent[150..159].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[152].lids);
        // The camera's closed starting 0.1 s after the other eye's closing: still the blink
        let sent = side_samples(&settings, 25.0, [0..0, 150..161], 159..168);
        assert!(sent[159..168].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[160].lids);
        // ... 0.3 s after it: not
        let sent = side_samples(&settings, 25.0, [0..0, 150..161], 177..186);
        assert!(sent[177..186].iter().all(|sample| sample.lids[0] > 0.5), "{:?}", sent[180].lids);
        // The other eye winking (0.55 s): through for CAMERA_SIDE_BLINK_MAX at most, then the last open eyelid
        let sent = side_samples(&settings, 25.0, [0..0, 150..200], 150..200);
        assert!(sent[150..170].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[160].lids);
        assert!(sent[190..200].iter().all(|sample| sample.lids[0] > 0.45), "{:?}", sent[195].lids);
        // A closed of the camera's longer than CAMERA_SIDE_BLINK_MAX with a blink: the rest held open
        let sent = side_samples(&settings, 25.0, [0..0, 150..161], 150..230);
        assert!(sent[205..230].iter().all(|sample| sample.lids[0] > 0.5), "{:?}", sent[210].lids);
    }

    #[test]
    fn the_side_check_takes_the_last_open_camera_eyelid() {
        let lid = |lid: f32, closed: bool| Some(CameraLid { lid, closed, frame: 0.011, measured: true });
        let mut check = SideCheck::default();
        // (The eye server unsure of both eyes all along, so only looking to the side counts)
        // No open one yet: relaxed open
        assert_eq!(check.step(1.0, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(LID_RELAXED, false), None]);
        assert_eq!(check.step(1.01, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.62, false), lid(0.7, false)]), [lid(0.62, false), lid(0.7, false)]);
        // Outward and inward alike
        assert_eq!(check.step(1.02, [0.9; 2], [1.0; 2], [20.0, -20.0], [lid(0.0, true); 2]), [lid(0.62, false), lid(0.7, false)]);
        // Not at the line itself, nor without a gaze
        assert_eq!(check.step(1.03, [0.9; 2], [1.0; 2], [CAMERA_SIDE_DEG, f32::NAN], [lid(0.0, true); 2]), [lid(0.0, true); 2]);
        // Not within CAMERA_SIDE_SHUT_RECENT of that eye reading shut
        let mut check = SideCheck { open_lid: [Some(0.62), Some(0.7)], ..SideCheck::default() };
        check.step(2.0, [0.3, 0.9], [1.0; 2], [20.0; 2], [None; 2]);
        assert_eq!(check.step(2.1, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.0, true), None]);
        assert_eq!(check.step(2.2, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.62, false), None]);
        // The other eye's closing: a closed of the camera's that began with it goes through, one from long before not
        let mut check = SideCheck { open_lid: [Some(0.62), Some(0.7)], ..SideCheck::default() };
        assert_eq!(check.step(3.0, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.62, false), None]);
        assert_eq!(check.step(3.1, [0.9, 0.2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.0, true), None]);
        assert_eq!(check.step(3.31, [0.9, 0.2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.62, false), None], "0.31 s");
        let mut check = SideCheck { open_lid: [Some(0.62), Some(0.7)], ..SideCheck::default() };
        assert_eq!(check.step(4.0, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.62, false), None]);
        assert_eq!(check.step(4.2, [0.9, 0.2], [1.0; 2], [20.0; 2], [lid(0.0, true), None]), [lid(0.62, false), None], "0.2 s apart");
        // A last open eyelid that was widened is held at relaxed open
        let mut check = SideCheck::default();
        check.step(5.0, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.9, false), lid(0.7, false)]);
        let held = check.step(5.01, [0.9; 2], [1.0; 2], [20.0; 2], [lid(0.0, true); 2]);
        assert_eq!(held, [lid(LID_RELAXED, false), lid(0.7, false)]);
    }

    #[test]
    fn blinks_far_apart_do_not_add_up_to_the_camera_s_eyelid() {
        let settings = Settings::default();
        let mut smoother = Smoother::new(&settings);
        let dt = 1.0 / 90.0;
        let open = Some(CameraLid { lid: LID_RELAXED, closed: false, frame: 0.011, measured: true });
        let shut = Some(CameraLid { lid: 0.0, closed: true, frame: 0.011, measured: true });
        // A blink every 3 s: the eye server reads the eye shut for 14 samples, the camera from 4 samples later; between
        // them the eye server reads the open eye at 0.59, below the camera's relaxed open by more than CAMERA_AGREE_GAP,
        // so the two never agree. Each blink adds 4 samples of doubt, over CAMERA_DOUBT_GRACE in 7 blinks.
        let mut time = 100.0;
        for blink in 0..30 {
            for i in 0..270 {
                let valve = if i < 14 { 0.0 } else { 0.59 };
                let camera = if (4..18).contains(&i) { shut } else { open };
                let (_, from, _) =
                    smoother.check_lids(time, dt as f32, [valve, 0.59], [1.0; 2], [0.0; 2], [camera, open], [None; 2], [None; 2], &settings);
                assert_ne!(from[0], LidFrom::CameraOpen, "blink {blink}, sample {i}");
                time += dt;
            }
        }
        // One long closing the camera sees open still takes its eyelid
        let mut from = [LidFrom::EyeServer; 2];
        for _ in 0..40 {
            (_, from, _) = smoother.check_lids(time, dt as f32, [0.0, 0.59], [1.0; 2], [0.0; 2], [open; 2], [None; 2], [None; 2], &settings);
            time += dt;
        }
        assert_eq!(from[0], LidFrom::CameraOpen);
    }

    /// 5 s of samples looking straight ahead, the eye server reading the eyes at `openness(sample index)`, the larger of
    /// the left eye's pre-fusion gaze variances at `variance(sample index)` (the right eye's 0.001), and the camera
    /// seeing the left eye closed over `cam` (else at relaxed open).
    fn doubt_samples(
        settings: &Settings,
        openness: impl Fn(usize) -> [f32; 2],
        variance: impl Fn(usize) -> f32,
        cam: std::ops::Range<usize>,
    ) -> Vec<Sample> {
        doubt_samples_with_gaps(settings, openness, variance, cam, 0..0)
    }

    /// As doubt_samples, with the camera's values of the left eye stale (none to use) over `gap`.
    fn doubt_samples_with_gaps(
        settings: &Settings,
        openness: impl Fn(usize) -> [f32; 2],
        variance: impl Fn(usize) -> f32,
        cam: std::ops::Range<usize>,
        gap: std::ops::Range<usize>,
    ) -> Vec<Sample> {
        let mut smoother = Smoother::new(settings);
        (0..450)
            .map(|i| {
                let data = EyeData {
                    sample_time: 100.0 + i as f64 / 90.0,
                    gaze: [[0.0, 0.0, -1.0]; 2],
                    fixation_point: [0.0, 0.0, -1.0],
                    openness: openness(i),
                    pre_fusion_covariance: [[variance(i), variance(i) / 2.0, 0.0], [0.001, 0.0005, 0.0]],
                    ..EyeData::default()
                };
                let closed = cam.contains(&i);
                let mut camera = camera_eyes([(if closed { 0.0 } else { 0.75 }, 0.0, closed), (0.75, 0.0, false)]);
                camera.fresh[0] = !gap.contains(&i);
                process(settings, &mut smoother, [1.0; 2], &data, Some(&camera))
            })
            .collect()
    }

    #[test]
    fn a_short_gap_in_the_cameras_values_keeps_the_doubt_and_a_long_one_starts_it_over() {
        let settings = camera_settings();
        let sure = |_| 0.001;
        // The camera's left eye values stale for 33 ms (3 samples) 1.2 s into its 3.3 s closed, after it was taken as
        // open: open through the gap (the eye server's eyelid) and after it (still doubted), to the closed's end
        let sent = doubt_samples_with_gaps(&settings, |_| [0.9; 2], sure, 90..390, 198..201);
        assert!(sent[170..390].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[205].lids);
        assert!(sent[170..198].iter().chain(&sent[201..390]).all(|sample| sample.closed_overruled[0]), "{:?}", sent[201].closed_overruled);
        assert!(sent[198..201].iter().all(|sample| !sample.closed_overruled[0] && sample.lid_from[0] != LidFrom::CameraClosed));
        // ...also one of nearly CAMERA_GAP_HOLD (16 samples, 0.19 s since its last "closed")
        let sent = doubt_samples_with_gaps(&settings, |_| [0.9; 2], sure, 90..390, 198..214);
        assert!(sent[170..390].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[216].lids);
        // A gap of 0.3 s: its "closed" after the gap is a new stretch (from 225, where the values came back), closed once
        // the values are taken again (CAMERA_GAP_HOLD after they came back: 243) until CAMERA_CLOSED_DOUBT_S into it
        let sent = doubt_samples_with_gaps(&settings, |_| [0.9; 2], sure, 90..390, 198..225);
        assert!(sent[198..243].iter().all(|sample| sample.lids[0] > 0.7 && !sample.closed_overruled[0]), "{:?}", sent[230].lids);
        assert!(sent[243..271].iter().all(|sample| sample.lids[0] == 0.0 && !sample.closed_overruled[0]), "{:?}", sent[260].lids);
        assert_eq!(sent[243].lid_from[0], LidFrom::CameraClosed);
        assert!(sent[271..390].iter().all(|sample| sample.closed_overruled[0]), "{:?}", sent[271].closed_overruled);
        assert!(sent[274..390].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[274].lids);
    }

    #[test]
    fn the_other_eyes_blink_does_not_close_an_eye_whose_closed_is_doubted() {
        let settings = camera_settings();
        let sure = |_| 0.001;
        // The eye server reads a 0.1 s blink of the right eye only, 2 s into the camera's 3.3 s closed of the left eye
        // (taken as open by then): the right eye closes for it, the left one stays open (its "closed" began long
        // before the blink, see blink_with_other)
        let wink = |i: usize| if (270..279).contains(&i) { [0.9, 0.05] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, wink, sure, 90..390);
        assert!(sent[272..279].iter().all(|sample| sample.lids[1] == 0.0), "{:?}", sent[275].lids);
        assert!(sent[170..390].iter().all(|sample| sample.lids[0] > 0.7 && sample.closed_overruled[0]), "{:?}", sent[275].lids);
        // Both eyes' blink, read by the eye server: closes the left eye too, and its "closed" stands to its end (the eye
        // server read it closing in it)
        let blink = |i: usize| if (270..279).contains(&i) { [0.05; 2] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, blink, sure, 90..390);
        assert!(sent[272..279].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[275].lids);
        assert!(sent[272..390].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[300].lids);
    }

    #[test]
    fn a_long_closed_of_the_cameras_is_doubted_while_the_eye_server_reads_the_eye_open_and_is_sure() {
        // One eye's camera only: without the close gate, which holds such a "closed" back until it is a wink
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        let sure = |_| 0.001;
        // 2026-10-12 01:01, lying: the camera reads the open left eye closed for 3.3 s; the eye server reads it open
        let sent = doubt_samples(&settings, |_| [0.9; 2], sure, 90..390);
        // Closed for its first CAMERA_CLOSED_DOUBT_S (45 samples), then its last open eyelid
        assert!(sent[90..135].iter().all(|sample| sample.lids[0] == 0.0 && sample.closed_overruled == [false; 2]));
        assert_eq!(sent[90].lid_from[0], LidFrom::CameraClosed);
        assert!(sent[137..390].iter().all(|sample| sample.closed_overruled == [true, false]), "{:?}", sent[137].closed_overruled);
        assert!(sent[170..390].iter().all(|sample| sample.lids[0] > 0.7 && sample.lid_from[0] != LidFrom::CameraClosed), "{:?}", sent[170].lids);
        assert!(sent[390..].iter().all(|sample| sample.closed_overruled == [false; 2]));
    }

    #[test]
    fn a_blink_the_eye_server_misses_still_closes_however_sure_it_is() {
        // One eye's camera only: without the close gate, which holds such a "closed" back until it is a wink
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        // 0.1, 0.3 and 0.45 s (blinks are 70-400 ms): closed all along
        for samples in [9, 27, 40] {
            let sent = doubt_samples(&settings, |_| [0.9; 2], |_| 0.001, 90..90 + samples);
            assert!(sent[90..90 + samples].iter().all(|sample| sample.lids[0] == 0.0), "{samples}");
            assert!(sent.iter().all(|sample| sample.closed_overruled == [false; 2]), "{samples}");
        }
    }

    #[test]
    fn the_cameras_closed_stands_where_the_eye_server_read_the_eye_closing_in_it() {
        // One eye's camera only: without the close gate, which holds such a "closed" back until it is a wink
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        let sure = |_| 0.001;
        // The eye server reads the left eye closing for a moment 1.2 s into the camera's 3.3 s closed: closed to its end
        let dip = |i: usize| if (198..203).contains(&i) { [0.4, 0.9] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, dip, sure, 90..390);
        assert!(sent[170..198].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[190].lids);
        assert!(sent[199..390].iter().all(|sample| sample.lids[0] == 0.0 && !sample.closed_overruled[0]), "{:?}", sent[300].lids);
        // ... or just after its first CAMERA_CLOSED_DOUBT_BLINK_S (0.41 s in, just below CAMERA_CLOSED_DOUBT_OPEN): closed
        // all along
        let late = |i: usize| if i == 127 { [CAMERA_CLOSED_DOUBT_OPEN - 0.01, 0.9] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, late, sure, 90..390);
        assert!(sent[90..390].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[300].lids);
        // At CAMERA_CLOSED_DOUBT_OPEN itself it counts as open
        let line = |_| [CAMERA_CLOSED_DOUBT_OPEN, 0.9];
        let sent = doubt_samples(&settings, line, sure, 90..390);
        assert!(sent[137..390].iter().all(|sample| sample.closed_overruled[0]));
    }

    #[test]
    fn a_long_closed_of_the_cameras_that_began_with_a_blink_is_doubted_from_the_blinks_end() {
        // One eye's camera only: without the close gate, which holds such a "closed" back until it is a wink
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        let sure = |_| 0.001;
        // The eye server reads a blink over the first 0.1 s of the camera's closed (which goes on for 3.3 s): closed until
        // CAMERA_CLOSED_DOUBT_S after its last sample below CAMERA_CLOSED_DOUBT_OPEN (99), then its last open eyelid
        let blink = |i: usize| if (90..100).contains(&i) { [0.1; 2] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, blink, sure, 90..390);
        assert!(sent[90..144].iter().all(|sample| sample.lids[0] == 0.0 && !sample.closed_overruled[0]), "{:?}", sent[140].lids);
        assert!(sent[146..390].iter().all(|sample| sample.closed_overruled[0]), "{:?}", sent[146].closed_overruled);
        assert!(sent[180..390].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[180].lids);
        // A reading below it up to CAMERA_CLOSED_DOUBT_BLINK_S in (0.39 s) counts from there
        let edge = |i: usize| if i == 125 { [0.3, 0.9] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, edge, sure, 90..390);
        assert!(sent[90..170].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[165].lids);
        assert!(sent[172..390].iter().all(|sample| sample.closed_overruled[0]), "{:?}", sent[172].closed_overruled);
    }

    #[test]
    fn camera_closed_doubt_off_leaves_a_long_closed_of_the_cameras_closed() {
        // As in a_long_closed_of_the_cameras_is_doubted_..., without the doubt: closed all along (a wink or shut eyes
        // the eye server reads open and is sure of)
        let settings = Settings { camera_close_gate: false, camera_closed_doubt: false, ..camera_settings() };
        let sent = doubt_samples(&settings, |_| [0.9; 2], |_| 0.001, 90..390);
        assert!(sent[90..390].iter().all(|sample| sample.lids[0] == 0.0 && !sample.closed_overruled[0]));
        // Looking to the side is still checked
        let side = Settings { camera_closed_doubt: false, ..settings };
        let run = side_samples(&side, 25.0, [0..0, 0..0], 90..270);
        assert!(run[90..270].iter().all(|sample| sample.lids[0] > 0.5), "{:?}", run[150].lids);
    }

    #[test]
    fn the_cameras_closed_stands_while_the_eye_server_is_unsure_of_the_eye() {
        // One eye's camera only: without the close gate, which holds such a "closed" back until it is a wink
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        // Once taken as open, the variance's spikes shorter than CAMERA_CLOSED_DOUBT_UNSURE_S leave it open
        let spikes = |i: usize| if (200..202).contains(&i) || (250..270).contains(&i) { 0.05 } else { 0.001 };
        let sent = doubt_samples(&settings, |_| [0.9; 2], spikes, 90..390);
        assert!(sent[137..390].iter().all(|sample| sample.closed_overruled[0]), "{:?}", sent[260].closed_overruled);
        assert!(sent[170..390].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[260].lids);
        // Unsure from 2 s into the camera's 3.3 s closed for 0.5 s: closed once that has lasted
        // CAMERA_CLOSED_DOUBT_UNSURE_S, open again once it is sure again
        let unsure = |i: usize| if (270..315).contains(&i) { 0.05 } else { 0.001 };
        let sent = doubt_samples(&settings, |_| [0.9; 2], unsure, 90..390);
        assert!(sent[170..292].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[290].lids);
        assert!(sent[293..315].iter().all(|sample| sample.lids[0] == 0.0 && !sample.closed_overruled[0]), "{:?}", sent[300].lids);
        assert!(sent[315..390].iter().all(|sample| sample.closed_overruled[0]));
        assert!(sent[360..390].iter().all(|sample| sample.lids[0] > 0.7), "{:?}", sent[360].lids);
        // Unsure as CAMERA_CLOSED_DOUBT_S runs out: not taken as open before it is sure
        let first = |i: usize| if (120..150).contains(&i) { 0.05 } else { 0.001 };
        let sent = doubt_samples(&settings, |_| [0.9; 2], first, 90..390);
        assert!(sent[90..150].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[145].lids);
        assert!(sent[150..390].iter().all(|sample| sample.closed_overruled[0]));
        // The eye server reading the eye below CAMERA_CLOSED_DOUBT_OPEN closes it at once, also through a spike
        let dip = |i: usize| if i == 250 { [0.4, 0.9] } else { [0.9; 2] };
        let sent = doubt_samples(&settings, dip, spikes, 90..390);
        assert!(sent[250..390].iter().all(|sample| sample.lids[0] == 0.0 && !sample.closed_overruled[0]), "{:?}", sent[300].lids);
        // At the line itself unsure; unsure all along (or no variance read), closed all along
        for variance in [CAMERA_CLOSED_DOUBT_VARIANCE, 0.05, f32::NAN] {
            let sent = doubt_samples(&settings, |_| [0.9; 2], |_| variance, 90..390);
            assert!(sent[90..390].iter().all(|sample| sample.lids[0] == 0.0), "{variance}: {:?}", sent[300].lids);
        }
        // Either variance counts, and one that is not a number is unsure
        let data = EyeData { pre_fusion_covariance: [[0.001, 0.02, 0.5], [f32::NAN, 0.001, 0.0]], ..EyeData::default() };
        assert_eq!(gaze_variance(&data), [0.02, f32::INFINITY]);
    }

    #[test]
    fn the_raise_peak_keeps_the_cameras_highest_open_eyelid_of_the_last_0_3_s() {
        let lid = |lid: f32, closed: bool| Some(CameraLid { lid, closed, frame: 0.011, measured: true });
        let mut peak = RaisePeak::default();
        assert_eq!(peak.step(1.0, [0.9; 2], [lid(0.7, false), None]), [Some(0.7), None]);
        assert_eq!(peak.step(1.1, [0.9; 2], [lid(0.4, false), None]), [Some(0.7), None]);
        assert_eq!(peak.step(1.29, [0.9; 2], [lid(0.5, false), None]), [Some(0.7), None]);
        // 0.7 is 0.31 s old: gone
        assert_eq!(peak.step(1.31, [0.9; 2], [lid(0.45, false), None]), [Some(0.5), None]);
        // Through a gap, what is left
        assert_eq!(peak.step(1.35, [0.9; 2], [None; 2]), [Some(0.5), None]);
        assert_eq!(peak.step(1.65, [0.9; 2], [None; 2]), [None; 2]);
        // Forgotten when the camera sees the eye closed, or the eye server reads it shut (that eye only)
        peak.step(2.0, [0.9; 2], [lid(0.7, false); 2]);
        assert_eq!(peak.step(2.01, [0.9; 2], [lid(0.0, true), lid(0.3, false)]), [None, Some(0.7)]);
        assert_eq!(peak.step(2.02, [0.9, 0.4], [lid(0.3, false); 2]), [Some(0.3), None]);
    }

    #[test]
    fn an_eyelid_raised_to_a_wobbling_camera_does_not_tremble_and_still_blinks() {
        let settings = camera_settings();
        // The eye server reads the left eye open but low; the camera's eyelid wobbles between 0.72 and 0.42 three times
        // a second; a blink at samples 200-209
        let openness = |i: usize| if (200..209).contains(&i) { [0.05; 2] } else { [0.6, 0.9] };
        let cameras = |i: usize| {
            let wobble = if (i / 15) % 2 == 0 { 0.72 } else { 0.42 };
            Some(camera_eyes([(wobble, 0.0, false), (0.75, 0.0, false)]))
        };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, openness, cameras);
        let steady: Vec<f32> = sent[100..195].iter().map(|sample| sample.lids[0]).collect();
        let (lo, hi) = steady.iter().fold((1.0f32, 0.0f32), |(lo, hi), lid| (lo.min(*lid), hi.max(*lid)));
        assert!(hi - lo < 0.02 && lo > 0.68, "{lo} - {hi}");
        assert!(sent[100..195].iter().all(|sample| sample.lid_from[0] == LidFrom::CameraRaised));
        // The blink closes from its first sample through the 3-sample median, as without the camera
        assert!(sent[201..210].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[201].lids);
        let mut alone = Smoother::new(&settings);
        let without = camera_samples(&settings, &mut alone, 100.0, 3.0, openness, |_| None);
        assert!(without[201..210].iter().all(|sample| sample.lids == [0.0; 2]));
    }

    #[test]
    fn an_eye_the_camera_sees_closed_is_closed() {
        // Without the close gate: in one eye only, which the gate holds back unless it is a blink or a wink (see
        // the_cameras_closed_in_one_eye_waits_until_it_is_a_blink_or_a_wink)
        let settings = Settings { camera_close_gate: false, ..camera_settings() };
        // The eye server misses a 100 ms blink of the left eye (9 samples) that the camera sees
        let cameras = |i: usize| {
            Some(if (90..99).contains(&i) { camera_eyes([(0.0, 0.0, true), (0.75, 0.0, false)]) } else { camera(0.75, 0.0) })
        };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8; 2], cameras);
        assert!(sent[90..99].iter().all(|sample| sample.lids[0] == 0.0 && sample.lids[1] > 0.7), "{:?}", sent[90].lids);
        assert_eq!(sent[90].lid_from, [LidFrom::CameraClosed, LidFrom::EyeServer]);
        // Held for --blink-hold-ms like any closing (80 ms from its start, so through the 9 samples), then opening
        assert!(sent[100].lids[0] > 0.0 && sent[100].lid_from[0] == LidFrom::EyeServer);
        // The blink sync closes the other eye too when that one is half closing
        let mut smoother = Smoother::new(&settings);
        let half = |i: usize| if (85..105).contains(&i) { [0.8, 0.4] } else { [0.8; 2] };
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, half, cameras);
        assert!(sent[90..99].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[90].lids);
        // A one-frame closed flag is held as a short blink
        let one = |i: usize| Some(if i == 90 { camera_eyes([(0.0, 0.0, true), (0.75, 0.0, false)]) } else { camera(0.75, 0.0) });
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8; 2], one);
        assert!(sent[90..97].iter().all(|sample| sample.lids[0] == 0.0), "{:?}", sent[96].lids);
        // While the openness is saturated, too (the cap is for eyes without the camera)
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0; 2], cameras);
        assert!(sent[90..99].iter().all(|sample| sample.lids[0] == 0.0));
        // --raw: closed while the camera says so, nothing held
        let raw = Settings { raw: true, ..settings.clone() };
        let mut smoother = Smoother::new(&raw);
        let sent = camera_samples(&raw, &mut smoother, 100.0, 2.0, |_| [0.8; 2], cameras);
        assert_eq!((sent[90].lids, sent[90].lid_from[0]), ([0.0, LID_RELAXED], LidFrom::CameraClosed));
        assert_eq!(sent[99].lids, [LID_RELAXED; 2]);
    }

    #[test]
    fn the_cameras_widening_shows_unless_the_eye_server_reads_the_eye_closing() {
        // Without lid_sync, so each eye's own eyelid shows (and without --camera-lid-open-snap, which would ease the
        // camera's own 0.7 below up as well)
        let settings = Settings {
            lid_sync: 0.0,
            camera_lid_open_snap: LID_RELAXED,
            ..camera_settings()
        };
        // Both eyes widened on the camera; the eye server reads the right one lower (VRCFT 0.6, at least
        // WIDEN_RESET_BELOW + VALVE_WIDEN_FADE): both widened, once it has lasted WIDEN_SUSTAIN
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8, 0.7], |_| Some(camera(1.0, 0.0)));
        assert!(sent[..22].iter().all(|sample| sample.lids.iter().all(|lid| *lid <= LID_RELAXED)));
        assert!(sent.last().unwrap().lids.iter().all(|lid| *lid > 0.99), "{:?}", sent.last().unwrap().lids);
        assert_eq!(sent.last().unwrap().lid_from, [LidFrom::EyeServer, LidFrom::CameraWidened]);
        // Read below that (0.48): raised to relaxed open (see raised_to_camera), but the widening still goes by the
        // eye server's 0.48, so none of it comes through
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8, 0.62], |_| Some(camera(1.0, 0.0)));
        let last = sent.last().unwrap();
        assert!(last.lids[0] > 0.99 && (last.lids[1] - LID_RELAXED).abs() < 1e-3, "{:?}", last.lids);
        assert_eq!(last.lid_from, [LidFrom::EyeServer, LidFrom::CameraRaised]);
        assert_eq!(widen_basis([0.75, 0.75], [0.48, 0.6], [LidFrom::CameraRaised, LidFrom::EyeServer]), [0.48, 0.75]);
        assert_eq!(mix_lid_by(0.75, 0.48, Some(1.0)), 0.75);
        assert_eq!(mix_lid_by(0.75, 0.75, Some(1.0)), mix_lid(0.75, Some(1.0)));
        // Read closing (below the doubt line) for a blink's length, the eye server's stands: no widening
        assert!((mix_lid(0.2, Some(1.0)) - 0.2).abs() < 1e-6);
        // While saturated too, and still held back until it lasts
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [1.0, 0.7], |_| Some(camera(1.0, 0.0)));
        assert!(sent[..22].iter().all(|sample| sample.lids.iter().all(|lid| *lid <= LID_RELAXED)));
        assert!(sent.last().unwrap().lids.iter().all(|lid| *lid > 0.99));
        // The camera's eyelid at relaxed open or below: no widening, the eye server's raised to the camera's
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8, 0.65], |_| Some(camera(0.7, 0.0)));
        assert!((sent.last().unwrap().lids[1] - 0.7).abs() < 0.01, "{:?}", sent.last().unwrap().lids);
        // In between, part of the way: from WIDEN_RESET_BELOW over VALVE_WIDEN_FADE, and from relaxed open over
        // CAMERA_WIDEN_FADE
        assert!((mix_lid(0.525, Some(1.0)) - (0.525 + 0.25 * 0.475)).abs() < 1e-5);
        assert!((mix_lid(0.6, Some(0.775)) - (0.6 + 0.5 * 0.175)).abs() < 1e-5);
        assert_eq!((mix_lid(0.6, Some(0.75)), mix_lid(0.6, Some(0.8)), mix_lid(0.8, Some(0.775))), (0.6, 0.8, 0.7625));
        // Continuous: a small change in either value moves the eyelid a little (the camera's wobble around relaxed open
        // used to flip a VRCFT 0.6 eyelid to 0.75 and back)
        for valve in (0..=100).map(|i| i as f32 / 100.0) {
            for camera in (0..=100).map(|i| 0.6 + i as f32 * 0.004) {
                let lid = mix_lid(valve, Some(camera));
                assert!((mix_lid(valve + 0.002, Some(camera)) - lid).abs() < 0.02, "{valve} {camera}");
                assert!((mix_lid(valve, Some(camera + 0.002)) - lid).abs() < 0.02, "{valve} {camera}");
            }
        }
    }

    #[test]
    fn a_few_low_camera_readings_at_a_jump_to_the_ceiling_make_no_dip() {
        let settings = Settings {
            lid_sync: 0.0,
            ..camera_settings()
        };
        // The right eye's reading goes between 0.9 and 1.000 every 5 samples; the camera sees it relaxed open but for
        // three low readings (33 ms) at the jump at sample 95 (it went down to 0.37 when the rule took the camera's own),
        // and narrowed from sample 130 on
        let openness = |i: usize| if i % 10 < 5 { [1.0, 0.9] } else { [1.0; 2] };
        let cameras = |i: usize| {
            let right = if (95..98).contains(&i) || i >= 130 { 0.3 } else { LID_RELAXED };
            Some(camera_eyes([(LID_RELAXED, 0.0, false), (right, 0.0, false)]))
        };
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, openness, cameras);
        let low = sent[90..125].iter().map(|sample| sample.lids[1]).fold(1.0f32, f32::min);
        assert!(low > 0.65, "{low}");
        // Held narrowed past CAMERA_RAISE_PEAK_S, a jump is lowered to it as before
        assert!(sent[165..180].iter().any(|sample| sample.lid_from[1] == LidFrom::CameraAtCeiling && sample.lids[1] < 0.5), "{:?}", sent[170].lids);
    }

    #[test]
    fn a_jump_to_the_ceiling_keeps_the_cameras_half_closed_eyelid() {
        let settings = Settings {
            lid_sync: 0.0,
            ..camera_settings()
        };
        // SteamOS 0.4.3: a relaxed left eye reads 1.000; the right is held half closed (0.55, the camera agreeing)
        // and its reading jumps to 1.000 for 3 samples, as on 2026-10-07
        let half = lid_to_vrcft(0.55, &settings);
        let openness = |i: usize| if (90..93).contains(&i) { [1.0; 2] } else { [1.0, 0.55] };
        let cameras = |_| Some(camera_eyes([(LID_RELAXED, 0.0, false), (half, 0.3, false)]));
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, openness, cameras);
        assert!(sent[60..].iter().all(|sample| (sample.lids[1] - half).abs() < 1e-3), "{:?}", sent[92].lids);
        assert_eq!(sent[92].lid_from, [LidFrom::EyeServer, LidFrom::CameraAtCeiling]);
        assert!(sent.iter().all(|sample| (sample.lids[0] - LID_RELAXED).abs() < 1e-5));
        // Not in --raw, which has none of the timed stages
        let raw = Settings { raw: true, ..settings.clone() };
        let mut smoother = Smoother::new(&raw);
        let sent = camera_samples(&raw, &mut smoother, 100.0, 2.0, openness, cameras);
        assert!((sent[90].lids[1] - LID_RELAXED).abs() < 1e-6, "{:?}", sent[90].lids);
        // A reading on its way there takes the camera's part of the way: none at CEILING_FROM, half way between...
        assert_eq!((ceiling_share(CEILING_FROM), ceiling_share(1.0)), (0.0, 1.0));
        assert!((ceiling_share((CEILING_FROM + SATURATED_READING) / 2.0) - 0.5).abs() < 1e-4);
        let lowered = |valve: f32, share: f32, camera: f32| lowered_at_ceiling(valve, share, camera);
        assert_eq!(lowered(0.75, 0.5, 0.35), (0.55, 0.5));
        // ...all of it while the camera sees the eye clearly narrowed, none while it sees it about open, never up
        assert_eq!(lowered(0.75, 1.0, CEILING_NARROWED.0), (CEILING_NARROWED.0, 1.0));
        let (part, share) = lowered(0.75, 1.0, (CEILING_NARROWED.0 + CEILING_NARROWED.1) / 2.0);
        assert!((share - 0.5).abs() < 1e-4 && part > 0.65 && part < 0.75, "{part} {share}");
        assert_eq!(lowered(0.75, 1.0, CEILING_NARROWED.1), (0.75, 0.0));
        assert_eq!(lowered(0.75, 1.0, 0.9), (0.75, 0.0));
        assert_eq!(lowered(0.2, 1.0, 0.3), (0.2, 1.0));
        // Held at 1.000 past CEILING_JUMP, it is the eye server's again (a relaxed eye looking down reads so while the
        // camera sees its eyelid lower)
        let held = |i: usize| if i >= 90 { [1.0; 2] } else { [1.0, 0.55] };
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, held, cameras);
        assert!((sent[93].lids[1] - half).abs() < 1e-3, "{:?}", sent[93].lids);
        assert!((sent.last().unwrap().lids[1] - LID_RELAXED).abs() < 1e-3, "{:?}", sent.last().unwrap().lids);
        assert_eq!(sent.last().unwrap().lid_from[1], LidFrom::EyeServer);
        // Without the camera's values, the jump goes out as before
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, openness, |_| None);
        assert!(sent[93].lids[1] > half + 0.1, "{:?}", sent[93].lids);
        // An eye the camera sees nearly shut (a hard squint) while the eye server reads it at 1.000 is not a blink: the
        // other eye, half closing, is not pulled shut with it
        let squint = |_| Some(camera_eyes([(0.0, 0.9, false), (half, 0.3, false)]));
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 1.0, |_| [1.0, 0.4], squint);
        assert!(sent[..9].iter().all(|sample| sample.lids[0] < 0.03), "{:?}", sent[5].lids);
        assert!(sent.iter().all(|sample| sample.lids[1] > 0.1), "{:?}", sent[5].lids);
    }

    #[test]
    fn an_eye_reopening_at_the_ceiling_follows_the_camera() {
        let settings = camera_settings();
        // A 200 ms blink, read by both; the camera says closed 30 ms later and for 60 ms longer, then its eyelid
        // opens over 200 ms while the eye server reads 1.000 at once
        let openness = |i: usize| if (90..108).contains(&i) { [0.0; 2] } else { [1.0; 2] };
        let cameras = |i: usize| {
            Some(match i {
                93..=113 => camera_eyes([(0.0, 0.0, true); 2]),
                114..=131 => camera(LID_RELAXED * (i - 113) as f32 / 18.0, 0.0),
                _ => camera(LID_RELAXED, 0.0),
            })
        };
        let mut smoother = saturated_smoother(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 2.0, openness, cameras);
        assert!(sent[92..114].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[110].lids);
        // Opening with the camera, not jumping to relaxed open with the eye server, then going over to it
        let between = |lid: f32| lid > 0.0 && lid < LID_RELAXED - 0.05;
        assert!(sent[114..122].iter().all(|sample| between(sample.lids[0])), "{:?}", sent[121].lids);
        assert!(sent[114..150].windows(2).all(|pair| pair[1].lids[0] >= pair[0].lids[0]));
        assert!(sent[150..].iter().all(|sample| (sample.lids[0] - LID_RELAXED).abs() < 0.01), "{:?}", sent[150].lids);
    }

    #[test]
    fn widening_in_one_eye_is_halved() {
        let settings = Settings {
            lid_sync: 0.0,
            ..camera_settings()
        };
        let run = |cameras: Live| {
            let mut smoother = Smoother::new(&settings);
            camera_samples(&settings, &mut smoother, 100.0, 2.0, |_| [0.8; 2], |_| Some(cameras)).last().unwrap().lids
        };
        // The left eye's camera sees it fully widened, the right's not at all: half of it
        let one = run(camera_eyes([(1.0, 0.0, false), (LID_RELAXED, 0.0, false)]));
        assert!((one[0] - 0.875).abs() < 1e-3 && (one[1] - LID_RELAXED).abs() < 1e-5, "{one:?}");
        // Both widened: as they are
        let both = run(camera(1.0, 0.0));
        assert!(both.iter().all(|lid| (lid - 1.0).abs() < 1e-3), "{both:?}");
        // Unevenly: the wider one meets the other halfway, which keeps its own
        let uneven = run(camera_eyes([(1.0, 0.0, false), (0.9, 0.0, false)]));
        assert!((uneven[0] - 0.95).abs() < 1e-3 && (uneven[1] - 0.9).abs() < 1e-3, "{uneven:?}");
        // The other eye half closed on the camera counts as not widened
        let squinting = run(camera_eyes([(1.0, 0.0, false), (0.4, 0.5, false)]));
        assert!((squinting[0] - 0.875).abs() < 1e-3, "{squinting:?}");
        // Only the left eye's camera values used (the right's not fresh): unchanged
        let left_only = run(Live {
            fresh: [true, false],
            ..camera_eyes([(1.0, 0.0, false), (LID_RELAXED, 0.0, false)])
        });
        assert!((left_only[0] - 1.0).abs() < 1e-3 && (left_only[1] - LID_RELAXED).abs() < 1e-5, "{left_only:?}");
        assert_eq!(share_widening([1.0, 0.3], [Some(1.0), None]), [1.0, 0.3]);
        assert_eq!(share_widening([1.0, 0.3], [None; 2]), [1.0, 0.3]);
        // Below relaxed open nothing changes, and the limit moves with the values (no step)
        assert_eq!(share_widening([0.3, 0.5], [Some(1.0), Some(0.2)]), [0.3, 0.5]);
        let limited = |own: f32| share_widening([own, LID_RELAXED], [Some(own), Some(LID_RELAXED)])[0];
        assert!((limited(0.7501) - 0.7501).abs() < 1e-4 && (limited(0.8) - 0.775).abs() < 1e-6);
        // --raw too
        let raw = Settings { raw: true, ..settings.clone() };
        let mut smoother = Smoother::new(&raw);
        let cameras = |_| Some(camera_eyes([(1.0, 0.0, false), (LID_RELAXED, 0.0, false)]));
        let sent = camera_samples(&raw, &mut smoother, 100.0, 0.5, |_| [0.8; 2], cameras);
        assert_eq!(sent[30].lids, [0.875, LID_RELAXED]);
    }

    #[test]
    fn the_lid_floor_holds_a_squint_the_camera_sees_open() {
        // Off by default (it would surprise users who never set it); 0.25 here
        assert_eq!(camera_settings().camera_lid_floor, 0.0);
        let settings = Settings { camera_lid_floor: 0.25, ..camera_settings() };
        // A hard squint of the left eye for a second: the eye server reads it closed, the camera at 0.05, not closed
        let squinting = |i: usize| (90..180).contains(&i);
        let openness = |i: usize| if squinting(i) { [0.2, 0.8] } else { [0.8; 2] };
        let cameras = |i: usize| {
            Some(camera_eyes([if squinting(i) { (0.05, 1.0, false) } else { (0.75, 0.0, false) }, (0.75, 0.0, false)]))
        };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, openness, cameras);
        // Closed within the grace period, as a blink would be; then at the floor, not the camera's 0.05
        assert!(sent[91..117].iter().all(|sample| sample.lids[0] == 0.0));
        assert!(sent[140..180].iter().all(|sample| (sample.lids[0] - 0.25).abs() < 0.005), "{:?}", sent[140].lids);
        // 0 turns it off: the camera's eyelid as it is
        let off = Settings {
            camera_lid_floor: 0.0,
            ..settings.clone()
        };
        let mut smoother = Smoother::new(&off);
        let sent = camera_samples(&off, &mut smoother, 100.0, 3.0, openness, cameras);
        assert!(sent[140..180].iter().all(|sample| (sample.lids[0] - 0.05).abs() < 0.005), "{:?}", sent[140].lids);
        // A higher floor
        let high = Settings {
            camera_lid_floor: 0.4,
            lid_sync: 0.0,
            ..settings.clone()
        };
        let mut smoother = Smoother::new(&high);
        let sent = camera_samples(&high, &mut smoother, 100.0, 3.0, openness, cameras);
        assert!(sent[140..180].iter().all(|sample| (sample.lids[0] - 0.4).abs() < 0.005), "{:?}", sent[140].lids);
    }

    #[test]
    fn lid_sync_does_not_pull_a_floored_eye_below_the_floor() {
        // The right eye held shut (the camera sees it closed); the left squints along at the camera's 0.05. lid_sync
        // (0.4) would pull the floored 0.25 toward the shut eye's 0
        let settings = Settings { camera_lid_floor: 0.25, ..camera_settings() };
        let shut = |i: usize| (90..225).contains(&i);
        let openness = |i: usize| if shut(i) { [0.4, 0.2] } else { [0.8; 2] };
        let cameras = |i: usize| {
            Some(if shut(i) { camera_eyes([(0.05, 1.0, false), (0.0, 0.0, true)]) } else { camera(0.75, 0.0) })
        };
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(&settings, &mut smoother, 100.0, 3.0, openness, cameras);
        assert!(sent[92..116].iter().all(|sample| sample.lids == [0.0; 2]));
        assert!(sent[150..225].iter().all(|sample| sample.lids[0] > 0.249 && sample.lids[1] == 0.0), "{:?}", sent[150].lids);
    }

    #[test]
    fn the_lid_floor_never_holds_a_blink_or_a_closed_eye_open() {
        let settings = camera_settings();
        // A 200 ms blink on the eye server while the camera, lagging, sees the eyes open at 0.05
        let mut smoother = Smoother::new(&settings);
        let sent = camera_samples(
            &settings,
            &mut smoother,
            100.0,
            1.0,
            |i| if (45..63).contains(&i) { [0.2; 2] } else { [0.8; 2] },
            |i| Some(if (45..63).contains(&i) { camera(0.05, 0.0) } else { camera(0.75, 0.0) }),
        );
        assert!(sent[46..64].iter().all(|sample| sample.lids == [0.0; 2]), "{:?}", sent[60].lids);
        // The camera sees the left eye closed while the eye server reads it open (without the close gate, which would
        // hold a "closed" in one eye this short back)
        let ungated = Settings { camera_close_gate: false, ..settings.clone() };
        let mut smoother = Smoother::new(&ungated);
        let sent = camera_samples(&ungated, &mut smoother, 100.0, 1.0, |_| [0.8; 2], |i| {
            Some(if (45..54).contains(&i) { camera_eyes([(0.0, 0.0, true), (0.75, 0.0, false)]) } else { camera(0.75, 0.0) })
        });
        assert!(sent[45..54].iter().all(|sample| sample.lids[0] == 0.0));
        // --raw: the same
        let raw = Settings { raw: true, ..settings.clone() };
        let mut smoother = Smoother::new(&raw);
        let sent = camera_samples(&raw, &mut smoother, 100.0, 0.2, |_| [0.2; 2], |_| Some(camera(0.05, 0.0)));
        assert!(sent.iter().all(|sample| sample.lids == [0.0; 2]));
        // ...where it floors an eye the eye server does not read closing (here 0.48, under a floor of 0.6)
        let floor = Settings { camera_lid_floor: 0.6, lid_sync: 0.0, ..raw.clone() };
        let mut smoother = Smoother::new(&floor);
        let sent = camera_samples(&floor, &mut smoother, 100.0, 0.1, |_| [0.8, 0.62], |_| Some(camera(0.3, 0.0)));
        assert_eq!(sent[0].lids, [LID_RELAXED, 0.6]);
    }

    #[test]
    fn an_eye_the_camera_stops_seeing_while_widened_goes_back_to_relaxed() {
        let settings = Settings {
            lid_calibration: false,
            ..settings()
        };
        let mut smoother = saturated_smoother(&settings);
        let wide = camera_samples(&settings, &mut smoother, 100.0, 1.0, |_| [1.0; 2], |_| Some(camera(1.0, 0.0)));
        assert!(wide.last().unwrap().lids.iter().all(|lid| *lid > 0.99));
        // The left eye's values go stale: it is capped again at once (a gap bridges only the raise to the camera's
        // eyelid, never its widening), though the right eye stays widened (and lid_sync would pull the left one toward
        // it)
        let left_stale = Live {
            fresh: [false, true],
            ..camera(1.0, 0.0)
        };
        let one = camera_samples(&settings, &mut smoother, 101.0, 0.5, |_| [1.0; 2], |_| Some(left_stale));
        assert!(one.iter().all(|sample| sample.lids[0] <= LID_RELAXED && sample.lids[1] > 0.9), "{:?}", one[0].lids);
        assert_eq!(one[0].camera.squint, [None, Some(0.0)]);
        // Both: capped, filters and all
        let none = camera_samples(&settings, &mut smoother, 101.5, 0.5, |_| [1.0; 2], |_| None);
        assert!(all_relaxed_or_below(&none));
        assert!(smoother.lids.iter().all(|filter| filter.value.unwrap() <= LID_RELAXED));
        // Back: the widening shows only once it has lasted again, not stuck from before
        let back = camera_samples(&settings, &mut smoother, 102.0, 1.0, |_| [1.0; 2], |_| Some(camera(1.0, 0.0)));
        assert!(all_relaxed_or_below(&back[..23]), "{:?}", back[22].lids);
        assert!(back.last().unwrap().lids.iter().all(|lid| *lid > 0.99));
    }

    #[test]
    fn camera_squint_and_pupils_are_smoothed_per_eye_and_start_over_after_a_gap() {
        let settings = settings();
        let mut cameras = CameraSmoother::default();
        let with = |squint: f32, pupil_mm: f32, dilation: f32| {
            let mut live = camera(0.9, squint);
            for eye in &mut live.eyes {
                (eye.pupil_mm, eye.pupil_dilation) = (pupil_mm, dilation);
            }
            live
        };
        // The first value as it is, then a share of each new one
        let (lids, values) = cameras.take(&settings, Some(&with(1.0, 4.0, 0.5)), true);
        assert_eq!(lids.map(|lid| lid.map(|lid| lid.lid)), [Some(0.9); 2]);
        assert_eq!(values.squint, [Some(1.0); 2]);
        assert_eq!((values.pupil_diameter, values.pupil_dilation), ([Some(4.0); 2], [Some(0.5); 2]));
        let (_, values) = cameras.take(&settings, Some(&with(0.0, 6.0, 1.0)), true);
        assert_eq!(values.squint, [Some(1.0 - CAMERA_SQUINT_ALPHA); 2]);
        assert_eq!(values.pupil_diameter, [Some(4.0 + 2.0 * CAMERA_PUPIL_ALPHA); 2]);
        assert_eq!(values.pupil_dilation, [Some(0.5 + 0.5 * CAMERA_PUPIL_ALPHA); 2]);
        // Unsmoothed with --raw
        let mut copy = cameras;
        let (_, raw) = copy.take(&settings, Some(&with(0.0, 6.0, 1.0)), false);
        assert_eq!((raw.squint, raw.pupil_diameter), ([Some(0.0); 2], [Some(6.0); 2]));
        // A gap in one eye: that eye starts over from its new value, the other carries on
        let left_gone = Live {
            fresh: [false, true],
            ..with(0.0, 6.0, 1.0)
        };
        let (lids, values) = cameras.take(&settings, Some(&left_gone), true);
        assert_eq!(lids.map(|lid| lid.map(|lid| lid.lid)), [None, Some(0.9)]);
        assert_eq!((values.squint[0], values.pupil_dilation[0]), (None, None));
        let (_, values) = cameras.take(&settings, Some(&with(0.0, 6.0, 1.0)), true);
        assert_eq!(values.squint[0], Some(0.0));
        assert!(values.squint[1].unwrap() > 0.0);
        // Without a wear calibration: no eyelid or squint, but the pupils
        let uncalibrated = Live {
            calib_state: 2,
            ..with(0.4, 6.0, 1.0)
        };
        let (lids, values) = cameras.take(&settings, Some(&uncalibrated), true);
        assert_eq!((lids, values.squint), ([None; 2], [None; 2]));
        assert!(values.pupil_dilation.iter().all(Option::is_some));
        // camera_lids off: nothing
        let off = Settings {
            camera_lids: false,
            ..settings.clone()
        };
        assert_eq!(cameras.take(&off, Some(&with(0.4, 6.0, 1.0)), true), ([None; 2], CameraValues::default()));
        // Squint and dilation are kept within 0..1
        let (_, values) = CameraSmoother::default().take(&settings, Some(&with(1.5, -1.0, -0.5)), true);
        assert_eq!((values.squint[0], values.pupil_diameter[0], values.pupil_dilation[0]), (Some(1.0), Some(0.0), Some(0.0)));
        // A gap in the eye samples starts the smoothing over too
        let mut smoother = Smoother::new(&settings);
        camera_samples(&settings, &mut smoother, 100.0, 0.1, |_| [0.8; 2], |_| Some(with(1.0, 4.0, 0.5)));
        let after = camera_samples(&settings, &mut smoother, 101.0, 0.05, |_| [0.8; 2], |_| Some(with(0.0, 4.0, 0.5)));
        assert_eq!(after[0].camera.squint, [Some(0.0); 2]);
    }

    /// `name`'s value among `messages`, if it is there.
    fn param(messages: &[(String, OscType)], name: &str) -> Option<f32> {
        messages.iter().find(|(addr, _)| addr == name).map(|(_, value)| match value {
            OscType::Float(value) => *value,
            other => panic!("{name}: {other:?}"),
        })
    }

    #[test]
    fn vrchat_gets_the_cameras_squint_and_pupils() {
        let camera = CameraValues {
            squint: [Some(0.2), Some(0.4)],
            pupil_dilation: [Some(0.5), Some(0.7)],
            pupil_diameter: [Some(4.0), Some(12.0)],
            cheek: [None; 2],
        };
        let messages = osc_messages(&settings(), &Sample { camera, ..sample() });
        let addrs: Vec<&str> = messages.iter().map(|(addr, _)| addr.as_str()).collect();
        // After the eye set as before
        assert_eq!(messages[..9], sent(&settings())[..]);
        assert_eq!(
            addrs[9..],
            [
                "/avatar/parameters/FT/v2/EyeSquintLeft",
                "/avatar/parameters/FT/v2/EyeSquintRight",
                "/avatar/parameters/FT/v2/EyeSquint",
                "/avatar/parameters/FT/v2/PupilDilation",
                "/avatar/parameters/FT/v2/PupilDiameterLeft",
                "/avatar/parameters/FT/v2/PupilDiameterRight",
                "/avatar/parameters/FT/v2/PupilDiameter",
            ]
        );
        let value = |name: &str| param(&messages, &format!("/avatar/parameters/FT/v2/{name}")).unwrap();
        let expected = [
            ("EyeSquintLeft", 0.2),
            ("EyeSquintRight", 0.4),
            ("EyeSquint", 0.3),
            ("PupilDilation", 0.6),
            // In cm, and at most 1
            ("PupilDiameterLeft", 0.4),
            ("PupilDiameterRight", 1.0),
            ("PupilDiameter", 0.7),
        ];
        for (name, expected) in expected {
            assert!((value(name) - expected).abs() < 1e-6, "{name}: {}", value(name));
        }
        // Only the eyes they are used for, and the combined ones from those
        let one_eye = CameraValues {
            squint: [None, Some(0.4)],
            pupil_dilation: [Some(0.5), None],
            pupil_diameter: [Some(4.0), None],
            cheek: [None; 2],
        };
        let messages = osc_messages(&settings(), &Sample { camera: one_eye, ..sample() });
        let value = |name: &str| param(&messages, &format!("/avatar/parameters/FT/v2/{name}"));
        assert_eq!((value("EyeSquintLeft"), value("EyeSquintRight"), value("EyeSquint")), (None, Some(0.4), Some(0.4)));
        assert_eq!((value("PupilDiameterLeft"), value("PupilDiameterRight")), (Some(0.4), None));
        assert_eq!((value("PupilDilation"), value("PupilDiameter")), (Some(0.5), Some(0.4)));
        // The Steam Link names stay last; the prefix applies
        let messages = osc_messages(&steamlink(), &Sample { camera, ..sample() });
        assert_eq!(messages.len(), 28);
        assert_eq!(messages[16..], steamlink_messages(sample().gaze, sample().lids)[..]);
        let bare = Settings {
            prefix: String::new(),
            ..settings()
        };
        assert_eq!(osc_messages(&bare, &Sample { camera, ..sample() })[9].0, "/avatar/parameters/v2/EyeSquintLeft");
    }

    #[test]
    fn livelink_mode_sends_the_pupils_alone_to_vrchat() {
        let camera = CameraValues {
            squint: [Some(0.3); 2],
            pupil_dilation: [Some(0.5), Some(0.7)],
            pupil_diameter: [Some(4.0), Some(12.0)],
            cheek: [None; 2],
        };
        let livelink = Settings {
            output: OutputKind::LiveLink,
            ..settings()
        };
        let messages = pupil_messages(&livelink, &camera);
        let addrs: Vec<&str> = messages.iter().map(|(addr, _)| addr.as_str()).collect();
        assert_eq!(
            addrs,
            [
                "/avatar/parameters/FT/v2/PupilDilation",
                "/avatar/parameters/FT/v2/PupilDiameterLeft",
                "/avatar/parameters/FT/v2/PupilDiameterRight",
                "/avatar/parameters/FT/v2/PupilDiameter",
            ]
        );
        // The same values the VRChat-direct path sends, nothing else
        let direct = osc_messages(&settings(), &Sample { camera, ..sample() });
        assert!(messages.iter().all(|message| direct.contains(message)));
        assert!(messages.iter().all(|(addr, _)| !addr.contains("EyeLid") && !addr.contains("EyeSquint")));
        assert!(pupil_messages(&livelink, &CameraValues { pupil_dilation: [None; 2], pupil_diameter: [None; 2], ..camera }).is_empty());
        let bare = Settings {
            prefix: String::new(),
            ..livelink.clone()
        };
        assert_eq!(pupil_messages(&bare, &camera)[0].0, "/avatar/parameters/v2/PupilDilation");
        // Only in LiveLink mode, while sending, with the setting on; to port 9000 of the LiveLink target's host
        assert_eq!(pupil_stream(&livelink), Some(("auto", 9000)));
        assert!(pupil_stream(&settings()).is_none());
        assert!(pupil_stream(&Settings { output: OutputKind::FrameEyeOsc, ..livelink.clone() }).is_none());
        assert!(pupil_stream(&Settings { sending: false, ..livelink.clone() }).is_none());
        assert!(pupil_stream(&Settings { pupils_to_vrchat: false, ..livelink.clone() }).is_none());
        assert!(pupil_target(&livelink) == Target::SteamLink { port: 9000 });
        let fixed = Settings {
            host: "192.168.0.60".into(),
            port: Some(11112),
            ..livelink.clone()
        };
        assert!(pupil_target(&fixed) == Target::Fixed { host: "192.168.0.60".into(), port: 9000 });
        assert_eq!(pupil_stream(&fixed), Some(("192.168.0.60", 9000)));
    }

    #[test]
    fn livelink_mode_sends_the_pupils_next_to_each_packet() {
        use eyecam_live::tests::{TempDir, TestEye, live_bytes, write_live};
        let dir = TempDir::new("pupils");
        let path = dir.0.join("live");
        let write = || {
            let now = eyecam_live::monotonic_ns();
            let mut eyes = [TestEye::at(now, 0.9, 0.2); 2];
            eyes[1].pupil_mm = 5.0;
            write_live(&path, &live_bytes(7, 1, true, eyes));
        };
        let livelink_listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let vrchat_listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let live = Settings {
            output: OutputKind::LiveLink,
            host: "127.0.0.1".into(),
            port: Some(livelink_listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let mut bridge = test_bridge(live.clone());
        bridge.camera = LiveReader::new(path.clone(), Instant::now());
        // Standing in for VRChat's 9000
        let vrchat_port = vrchat_listener.local_addr().unwrap().port();
        bridge.pupil_output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port: vrchat_port });
        bridge.pupil_output.refresh();
        // No pupils yet: the Live Link packet alone
        bridge.on_sample(reading(0, [0.0, 0.0], [0.8; 2])).unwrap();
        assert!(receive(&livelink_listener).is_some());
        assert!(osc_received(&vrchat_listener).is_empty());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(json["pupil_target"], format!("127.0.0.1:{vrchat_port}"));
        assert!(json["sent"]["pupil_dilation"].is_null());
        // With them: the four pupil parameters, and nothing of the eyelids or gaze
        write();
        // (looked for again at once, rather than a second later)
        bridge.camera = LiveReader::new(path.clone(), Instant::now());
        bridge.livelink_throttle = Throttle::default();
        bridge.on_sample(reading(1, [0.0, 0.0], [0.8; 2])).unwrap();
        assert!(livelink::tests::module_eyes(&receive(&livelink_listener).unwrap()).is_some());
        let received = osc_received(&vrchat_listener);
        let addrs: Vec<&str> = received.iter().map(|(addr, _)| addr.as_str()).collect();
        assert_eq!(addrs.len(), 4, "{addrs:?}");
        assert!(addrs.iter().all(|addr| addr.starts_with("/avatar/parameters/FT/v2/Pupil")), "{addrs:?}");
        assert_eq!(param(&received, "/avatar/parameters/FT/v2/PupilDiameterRight"), Some(0.5));
        assert!((param(&received, "/avatar/parameters/FT/v2/PupilDiameter").unwrap() - 0.45).abs() < 1e-6);
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(json["sent"]["pupil_dilation"], 0.5);
        assert!(json["sent"]["squint"].is_null());
        // Held back with the Live Link packet by the throttle: two samples at once, one packet and one set of pupils
        write();
        bridge.on_sample(reading(2, [0.0, 0.0], [0.8; 2])).unwrap();
        bridge.on_sample(reading(3, [0.0, 0.0], [0.8; 2])).unwrap();
        assert!(receive(&livelink_listener).is_some() && receive(&livelink_listener).is_none());
        assert_eq!(osc_received(&vrchat_listener).len(), 4);
        // Turned off: nothing more, and nothing to set back
        let off = Settings {
            pupils_to_vrchat: false,
            ..live.clone()
        };
        bridge.apply(reload(&off)).unwrap();
        bridge.pupil_output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port: vrchat_port });
        bridge.pupil_output.refresh();
        receive(&livelink_listener);
        write();
        bridge.livelink_throttle = Throttle::default();
        bridge.on_sample(reading(4, [0.0, 0.0], [0.8; 2])).unwrap();
        assert!(receive(&livelink_listener).is_some());
        assert!(osc_received(&vrchat_listener).is_empty());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json["pupil_target"].is_null() && json["sent"]["pupil_dilation"].is_null());
        bridge.on_lost("test").unwrap();
        assert!(osc_received(&vrchat_listener).is_empty());
    }

    #[test]
    fn frameeyeosc_packets_carry_the_sample_with_its_camera_values() {
        let camera = CameraValues {
            squint: [Some(0.3), None],
            pupil_dilation: [Some(0.25), Some(0.75)],
            pupil_diameter: [Some(4.0), Some(3.0)],
            cheek: [None; 2],
        };
        let seen = Sample { camera, ..sample() };
        let packet = feo_packet(&seen, 5, 41, 1_700_000_000_000_000);
        assert_eq!(packet[8..12], 41u32.to_le_bytes());
        assert_eq!(packet[72..76], 5u32.to_le_bytes());
        assert_eq!(packet[16..24], 1_700_000_000_000_000u64.to_le_bytes());
        let ([left, right], pupils) = feo::tests::module_eyes(&packet).unwrap();
        // The gaze and eyelids the Live Link packet carries, as VRCFT reads them back
        let [livelink_left, livelink_right] = livelink::tests::module_eyes(&livelink_packet(&seen, 0.0)).unwrap();
        for (eye, (openness, wide, x, y)) in [(left, livelink_left), (right, livelink_right)] {
            assert_eq!(eye.gaze, [x, y]);
            assert!((eye.openness - openness).abs() < 1e-6 && (eye.wide - wide).abs() < 1e-6, "{eye:?}");
        }
        assert!((left.vrcft_lid() - seen.lids[0]).abs() < 1e-6);
        // The squint of the eye whose eyelid is the camera's; the pupils as --output vrchat sends them
        assert_eq!((left.squint, right.squint), (0.3, 0.0));
        let direct = osc_messages(&settings(), &seen);
        let [diameter_left, diameter_right, dilation] = pupils.unwrap();
        let names = ["PupilDiameterLeft", "PupilDiameterRight", "PupilDilation"];
        for (name, value) in names.into_iter().zip([diameter_left, diameter_right, dilation]) {
            let expected = param(&direct, &format!("/avatar/parameters/FT/v2/{name}")).unwrap();
            assert!((value - expected).abs() < 1e-6, "{name}: {value} vs {expected}");
        }
        // Without the eye cameras: no squint or pupils
        let (_, pupils) = feo::tests::module_eyes(&feo_packet(&sample(), 1, 0, 0)).unwrap();
        assert!(pupils.is_none());
        assert_eq!(packet[12..16], (1u32 | 2 | 8 | 16).to_le_bytes());
        assert_eq!(feo_packet(&sample(), 1, 0, 0)[12..16], 1u32.to_le_bytes());
    }

    #[test]
    fn frameeyeosc_mode_sends_every_sample_and_says_when_the_eyes_stop() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let vrchat_listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let module = Settings {
            output: OutputKind::FrameEyeOsc,
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let mut bridge = test_bridge(module.clone());
        // Nothing goes straight to VRChat in this mode
        assert!(pupil_stream(&module).is_none());
        let vrchat_port = vrchat_listener.local_addr().unwrap().port();
        bridge.pupil_output = Output::new(Target::Fixed { host: "127.0.0.1".into(), port: vrchat_port });
        bridge.pupil_output.refresh();
        let idle = |packet: &[u8]| packet[12..16] == [0; 4] && feo::tests::module_eyes(packet).is_some();
        let sequence = |packet: &[u8]| u32::from_le_bytes(packet[8..12].try_into().unwrap());
        // Before any eye data: a packet without TRACKING, twice a second
        bridge.keep_feo_alive();
        let first = receive(&listener).unwrap();
        assert!(idle(&first) && sequence(&first) == 0);
        bridge.keep_feo_alive();
        assert!(receive(&listener).is_none());
        // Every sample goes out at once (no rate limit), numbered on
        let look = [(std::f32::consts::PI / 8.0).tan(), -(std::f32::consts::PI / 8.0).tan()];
        for index in 0..5 {
            bridge.on_sample(reading(index, look, [1.0, 0.55])).unwrap();
        }
        for index in 0..5 {
            let packet = receive(&listener).unwrap();
            assert_eq!(packet.len(), feo::PACKET_LEN);
            assert_eq!(packet[72..76], 7u32.to_le_bytes());
            assert_eq!(sequence(&packet), index + 1);
            assert!(!idle(&packet));
            let ([left, right], _) = feo::tests::module_eyes(&packet).unwrap();
            assert!(left.gaze[0] > 0.0 && left.gaze[1] < 0.0 && right.openness < 1.0);
        }
        assert!(receive(&listener).is_none());
        assert_eq!((bridge.received.len(), bridge.sent.len()), (5, 5));
        // Tracking runs, so nothing in between
        bridge.keep_feo_alive();
        assert!(receive(&listener).is_none());
        // The packet is the sample's (time stamp aside)
        bridge.on_sample(reading(5, look, [1.0, 0.55])).unwrap();
        let packet = receive(&listener).unwrap();
        let sample = bridge.latest.as_ref().unwrap();
        assert_eq!(packet[..16], feo_packet(sample, 7, 6, 0)[..16]);
        assert_eq!(packet[24..], feo_packet(sample, 7, 6, 0)[24..]);
        // Losing the eye data: one idle packet at once, then again only after FEO_IDLE_INTERVAL
        bridge.on_lost("test").unwrap();
        assert!(idle(&receive(&listener).unwrap()));
        bridge.keep_feo_alive();
        assert!(receive(&listener).is_none());
        bridge.feo_idle = Some(Instant::now() - FEO_IDLE_INTERVAL);
        bridge.keep_feo_alive();
        assert!(idle(&receive(&listener).unwrap()));
        // Pausing while tracking: one idle packet, and nothing after it
        bridge.on_sample(reading(6, look, [1.0, 0.55])).unwrap();
        receive(&listener).unwrap();
        let paused = Settings {
            sending: false,
            ..module.clone()
        };
        bridge.apply(reload(&paused)).unwrap();
        assert!(idle(&receive(&listener).unwrap()));
        bridge.on_sample(reading(7, look, [1.0, 0.55])).unwrap();
        bridge.on_lost("test").unwrap();
        bridge.feo_idle = None;
        bridge.keep_feo_alive();
        assert!(receive(&listener).is_none());
        // Switching to LiveLink while tracking: a last idle packet, then Live Link packets
        bridge.apply(reload(&module)).unwrap();
        bridge.on_sample(reading(8, look, [1.0, 0.55])).unwrap();
        assert!(!idle(&receive(&listener).unwrap()));
        let livelink = Settings {
            output: OutputKind::LiveLink,
            pupils_to_vrchat: false,
            ..module.clone()
        };
        bridge.apply(reload(&livelink)).unwrap();
        assert!(idle(&receive(&listener).unwrap()));
        bridge.on_sample(reading(9, look, [1.0, 0.55])).unwrap();
        assert!(livelink::tests::module_eyes(&receive(&listener).unwrap()).is_some());
        bridge.feo_idle = None;
        bridge.keep_feo_alive();
        while receive(&listener).is_some_and(|packet| packet[..4] != *b"FEO1") {}
        assert!(receive(&listener).is_none());
        assert!(osc_received(&vrchat_listener).is_empty());
    }

    #[test]
    fn frameeyeosc_mode_sends_the_eye_cameras_pupils_in_the_packet() {
        use eyecam_live::tests::{TempDir, TestEye, live_bytes, write_live};
        let dir = TempDir::new("feo-pupils");
        let path = dir.0.join("live");
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let module = Settings {
            output: OutputKind::FrameEyeOsc,
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let mut bridge = test_bridge(module);
        bridge.camera = LiveReader::new(path.clone(), Instant::now());
        bridge.on_sample(reading(0, [0.0, 0.0], [0.8; 2])).unwrap();
        let (_, pupils) = feo::tests::module_eyes(&receive(&listener).unwrap()).unwrap();
        assert!(pupils.is_none());
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json["sent"]["pupil_dilation"].is_null() && json["pupil_target"].is_null());
        let now = eyecam_live::monotonic_ns();
        let mut eyes = [TestEye::at(now, 0.9, 0.2); 2];
        eyes[1].pupil_mm = 5.0;
        write_live(&path, &live_bytes(7, 1, true, eyes));
        bridge.camera = LiveReader::new(path.clone(), Instant::now());
        bridge.on_sample(reading(1, [0.0, 0.0], [0.8; 2])).unwrap();
        let packet = receive(&listener).unwrap();
        let (_, pupils) = feo::tests::module_eyes(&packet).unwrap();
        let [diameter_left, diameter_right, dilation] = pupils.unwrap();
        assert!((diameter_left - 0.4).abs() < 1e-6 && (diameter_right - 0.5).abs() < 1e-6);
        assert!((dilation - 0.5).abs() < 1e-6);
        // What the panel shows as sent: the pupils, and the squint the packet carries
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(json["sent"]["pupil_dilation"], 0.5);
        assert_eq!(json["output"], "frameeyeosc");
        let squint = bridge.latest.as_ref().unwrap().camera.squint;
        assert_eq!(json["sent"]["squint"].is_null(), squint == [None; 2]);
        assert_eq!(packet[12] & 0b110 != 0, squint != [None; 2]);
    }

    #[test]
    fn a_squint_that_stops_is_set_back_to_zero_once() {
        let settings = settings();
        let zero = |names: &[&str]| -> Vec<(String, OscType)> {
            names.iter().map(|name| (format!("/avatar/parameters/FT/v2/{name}"), OscType::Float(0.0))).collect()
        };
        assert!(squint_release(&settings, [false; 2], [None; 2]).is_empty());
        assert!(squint_release(&settings, [true; 2], [Some(0.3); 2]).is_empty());
        assert!(squint_release(&settings, [false; 2], [Some(0.3), None]).is_empty());
        // One eye stops: that eye; the combined one still goes out with the other
        assert_eq!(squint_release(&settings, [true; 2], [None, Some(0.3)]), zero(&["EyeSquintLeft"]));
        // The last one stops: the combined one too
        assert_eq!(squint_release(&settings, [false, true], [None; 2]), zero(&["EyeSquintRight", "EyeSquint"]));
        assert_eq!(squint_release(&settings, [true; 2], [None; 2]), zero(&["EyeSquintLeft", "EyeSquintRight", "EyeSquint"]));
    }

    #[test]
    fn vrchat_gets_the_cheek_squint_after_the_other_camera_values_and_it_is_set_back_to_zero_once() {
        let camera = CameraValues { cheek: [Some(0.2), Some(0.6)], ..CameraValues::default() };
        let messages = osc_messages(&settings(), &Sample { camera, ..sample() });
        let addrs: Vec<&str> = messages.iter().map(|(addr, _)| addr.as_str()).collect();
        assert_eq!(messages[..9], sent(&settings())[..]);
        assert_eq!(
            addrs[9..],
            [
                "/avatar/parameters/FT/v2/CheekSquintLeft",
                "/avatar/parameters/FT/v2/CheekSquintRight",
                "/avatar/parameters/FT/v2/CheekSquint",
            ]
        );
        let value = |messages: &[(String, OscType)], name: &str| param(messages, &format!("/avatar/parameters/FT/v2/{name}"));
        // The combined one as VRCFT works it out: (left + right) / 2
        assert_eq!(value(&messages, "CheekSquint"), Some(0.4));
        // One eye's only: that one, and the combined one is it
        let one = CameraValues { cheek: [None, Some(0.6)], ..CameraValues::default() };
        let messages = osc_messages(&settings(), &Sample { camera: one, ..sample() });
        assert_eq!((value(&messages, "CheekSquintLeft"), value(&messages, "CheekSquintRight")), (None, Some(0.6)));
        assert_eq!(value(&messages, "CheekSquint"), Some(0.6));
        // Without it nothing about the cheeks
        assert!(osc_messages(&settings(), &sample()).iter().all(|(addr, _)| !addr.contains("Cheek")));
        // Back to 0 once, as the squint
        let zero = |names: &[&str]| -> Vec<(String, OscType)> {
            names.iter().map(|name| (format!("/avatar/parameters/FT/v2/{name}"), OscType::Float(0.0))).collect()
        };
        let settings = settings();
        assert!(cheek_release(&settings, [true; 2], [Some(0.3); 2]).is_empty());
        assert_eq!(cheek_release(&settings, [true; 2], [None, Some(0.3)]), zero(&["CheekSquintLeft"]));
        assert_eq!(cheek_release(&settings, [true; 2], [None; 2]), zero(&["CheekSquintLeft", "CheekSquintRight", "CheekSquint"]));
        let none = Settings { prefix: String::new(), ..settings };
        assert_eq!(cheek_release(&none, [false, true], [None; 2])[0].0, "/avatar/parameters/v2/CheekSquintRight");
    }

    #[test]
    fn the_cheek_squint_comes_only_with_camera_cheek_needs_no_calibration_and_is_smoothed_as_the_squint() {
        // No calibration at all (calib_state 0): no eyelid, no squint, but the lower-lid raise
        let live = Live { calib_state: 0, lower_lid: [Some(0.5), None], ..camera(0.75, 0.0) };
        let take = |settings: &Settings, smoother: &mut CameraSmoother, live: &Live, smooth: bool| {
            smoother.take(settings, Some(live), smooth).1
        };
        let off = camera_settings();
        assert_eq!(take(&off, &mut CameraSmoother::default(), &live, true).cheek, [None; 2]);
        let on = Settings { camera_cheek: true, ..camera_settings() };
        let mut smoother = CameraSmoother::default();
        let values = take(&on, &mut smoother, &live, true);
        assert_eq!((values.cheek, values.squint), ([Some(0.5), None], [None; 2]));
        // Smoothed as the squint (CAMERA_SQUINT_ALPHA), but not with smoothing off (--raw)
        let up = Live { lower_lid: [Some(1.0), None], ..live };
        let next = take(&on, &mut smoother, &up, true).cheek[0].unwrap();
        assert!((next - (0.5 + CAMERA_SQUINT_ALPHA * 0.5)).abs() < 1e-6, "{next}");
        assert_eq!(take(&on, &mut CameraSmoother::default(), &up, false).cheek[0], Some(1.0));
        // Gone, it starts over; and nothing with the eye-camera values off
        assert_eq!(take(&on, &mut smoother, &Live { lower_lid: [None; 2], ..live }, true).cheek, [None; 2]);
        assert_eq!(take(&on, &mut smoother, &up, true).cheek[0], Some(1.0));
        let no_camera = Settings { camera_lids: false, ..on };
        assert_eq!(take(&no_camera, &mut CameraSmoother::default(), &up, true).cheek, [None; 2]);
    }

    /// The OSC messages that arrive until none has for 100 ms.
    #[test]
    fn pupil_bits_match_vrcfts_binary_parameters() {
        // (int)(value * 2^bits), bit k as PupilDilation{2^k}; above 0.99999 all of them
        assert_eq!(binary_bits(0.5, 3), [false, false, true]);
        assert_eq!(binary_bits(1.0, 3), [true; 3]);
        assert_eq!(binary_bits(0.0, 3), [false; 3]);
        assert_eq!(binary_bits(0.99999, 4), [true; 4]);
        assert_eq!(binary_bits(1.5, 2), [true; 2]);
        // Never negative: no bits (and no Negative parameter)
        assert_eq!(binary_bits(-0.5, 2), [false; 2]);
        for bits in 1..=4u8 {
            let steps = f32::from(1u8 << bits);
            assert_eq!(binary_bits(0.0, bits), vec![false; usize::from(bits)]);
            assert_eq!(binary_bits(1.0, bits), vec![true; usize::from(bits)]);
            // Each step's lower edge is that number, the value just below it the one before
            for big in 1..(1u32 << bits) {
                let at = big as f32 / steps;
                let number = |bools: Vec<bool>| bools.iter().rev().fold(0, |n, &bit| n * 2 + u32::from(bit));
                assert_eq!(number(binary_bits(at, bits)), big, "{bits} bits at {at}");
                assert_eq!(number(binary_bits(at - 1e-4, bits)), big - 1, "{bits} bits below {at}");
            }
        }
        assert_eq!(binary_bits(0.25, 2), [true, false]);
        assert_eq!(binary_bits(0.9374, 4), [false, true, true, true]);
    }

    #[test]
    fn pupil_bits_go_out_when_they_change_and_all_again_each_second() {
        let three = Settings {
            pupil_bits: 3,
            ..settings()
        };
        let names = |messages: &[(String, OscType)]| -> Vec<(String, bool)> {
            messages
                .iter()
                .map(|(addr, value)| match value {
                    OscType::Bool(bit) => (addr.trim_start_matches("/avatar/parameters/FT/v2/").to_owned(), *bit),
                    other => panic!("{addr}: {other:?}"),
                })
                .collect()
        };
        let bit = |name: &str, on: bool| (name.to_owned(), on);
        let mut bits = PupilBits::default();
        let start = Instant::now();
        // All of them first
        assert_eq!(
            names(&bits.messages(&three, Some(0.5), start)),
            [bit("PupilDilation1", false), bit("PupilDilation2", false), bit("PupilDilation4", true)]
        );
        // The same: nothing; a change: only the bits that changed (4 -> 3)
        assert!(bits.messages(&three, Some(0.55), start + Duration::from_millis(10)).is_empty());
        assert_eq!(
            names(&bits.messages(&three, Some(0.4), start + Duration::from_millis(20))),
            [bit("PupilDilation1", true), bit("PupilDilation2", true), bit("PupilDilation4", false)]
        );
        assert_eq!(
            names(&bits.messages(&three, Some(0.5), start + Duration::from_millis(30))),
            [bit("PupilDilation1", false), bit("PupilDilation2", false), bit("PupilDilation4", true)]
        );
        assert_eq!(
            names(&bits.messages(&three, Some(0.25), start + Duration::from_millis(40))),
            [bit("PupilDilation2", true), bit("PupilDilation4", false)]
        );
        // No pupil: nothing, and nothing set back (the avatar holds them)
        assert!(bits.messages(&three, None, start + Duration::from_millis(50)).is_empty());
        assert!(bits.messages(&three, Some(0.25), start + Duration::from_millis(60)).is_empty());
        // A second after the last full set: all of them again, unchanged or not
        assert!(bits.messages(&three, Some(0.25), start + Duration::from_millis(999)).is_empty());
        assert_eq!(bits.messages(&three, Some(0.25), start + Duration::from_secs(1)).len(), 3);
        assert!(bits.messages(&three, Some(0.25), start + Duration::from_millis(1500)).is_empty());
        assert_eq!(bits.messages(&three, Some(0.25), start + Duration::from_secs(2)).len(), 3);
        // Another count, or a reset (settings or target changed): all of them at once
        let one = Settings {
            pupil_bits: 1,
            ..settings()
        };
        assert_eq!(
            names(&bits.messages(&one, Some(0.25), start + Duration::from_millis(2100))),
            [bit("PupilDilation1", false)]
        );
        bits.reset();
        assert_eq!(bits.messages(&one, Some(0.25), start + Duration::from_millis(2200)).len(), 1);
        // 0: the float only; the prefix applies as to the float
        assert!(PupilBits::default().messages(&settings(), Some(0.5), start).is_empty());
        let bare = Settings {
            prefix: String::new(),
            ..one
        };
        assert_eq!(PupilBits::default().messages(&bare, Some(1.0), start)[0].0, "/avatar/parameters/v2/PupilDilation1");
    }

    #[test]
    fn pupil_bits_go_wherever_the_pupils_go_to_vrchat() {
        use eyecam_live::tests::{TempDir, TestEye, live_bytes, write_live};
        let dir = TempDir::new("pupil-bits");
        let path = dir.0.join("live");
        let write = || {
            let now = eyecam_live::monotonic_ns();
            write_live(&path, &live_bytes(7, 1, true, [TestEye::at(now, 0.9, 0.2); 2]));
        };
        for output in [OutputKind::Vrchat, OutputKind::LiveLink] {
            // VRChat directly: on the output; LiveLink: next to the packet, on the pupils' own sender
            let target_listener = UdpSocket::bind("127.0.0.1:0").unwrap();
            let vrchat_listener = UdpSocket::bind("127.0.0.1:0").unwrap();
            let direct = output == OutputKind::Vrchat;
            let settings = Settings {
                output,
                host: "127.0.0.1".into(),
                port: Some(if direct { &vrchat_listener } else { &target_listener }.local_addr().unwrap().port()),
                lid_calibration: false,
                pupil_bits: 2,
                ..settings()
            };
            let mut bridge = test_bridge(settings);
            bridge.pupil_output = Output::new(Target::Fixed {
                host: "127.0.0.1".into(),
                port: vrchat_listener.local_addr().unwrap().port(),
            });
            bridge.pupil_output.refresh();
            write();
            bridge.camera = LiveReader::new(path.clone(), Instant::now());
            bridge.on_sample(reading(0, [0.0, 0.0], [0.8; 2])).unwrap();
            let received = osc_received(&vrchat_listener);
            let is_bit = |addr: &str| addr.ends_with("PupilDilation1") || addr.ends_with("PupilDilation2");
            let bits: Vec<_> = received.iter().filter(|(addr, _)| is_bit(addr)).collect();
            // The dilation is 0.5: 2 of 4 steps, the float next to the bits
            assert_eq!(
                bits,
                [
                    &("/avatar/parameters/FT/v2/PupilDilation1".to_owned(), OscType::Bool(false)),
                    &("/avatar/parameters/FT/v2/PupilDilation2".to_owned(), OscType::Bool(true)),
                ],
                "{output:?}"
            );
            assert_eq!(param(&received, "/avatar/parameters/FT/v2/PupilDilation"), Some(0.5), "{output:?}");
            // Unchanged within the second: the float again, the bits not
            write();
            bridge.livelink_throttle = Throttle::default();
            bridge.on_sample(reading(1, [0.0, 0.0], [0.8; 2])).unwrap();
            let received = osc_received(&vrchat_listener);
            assert!(param(&received, "/avatar/parameters/FT/v2/PupilDilation").is_some(), "{output:?}");
            assert!(!received.iter().any(|(addr, _)| is_bit(addr)), "{output:?}");
        }
    }

    fn osc_received(listener: &UdpSocket) -> Vec<(String, OscType)> {
        listener.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let mut buffer = [0u8; 1024];
        let mut received = Vec::new();
        while let Ok(size) = listener.recv(&mut buffer) {
            let (addr, args) = decode_osc(&buffer[..size]);
            received.push((addr, args[0]));
        }
        received
    }

    #[test]
    fn the_cameras_values_go_out_and_their_squint_is_set_back_when_it_stops() {
        use eyecam_live::tests::{TempDir, TestEye, live_bytes, write_live};
        let dir = TempDir::new("bridge");
        let path = dir.0.join("live");
        let write = |calib_state: u32| {
            let now = eyecam_live::monotonic_ns();
            write_live(&path, &live_bytes(7, calib_state, true, [TestEye::at(now, 0.9, 0.6); 2]));
        };
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let vrchat = Settings {
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            ..settings()
        };
        let mut bridge = test_bridge(vrchat.clone());
        // No live file: nothing about the camera, in the messages or the status
        bridge.on_sample(reading(0, [0.0, 0.0], [0.8; 2])).unwrap();
        let received = osc_received(&listener);
        assert_eq!(received.len(), 9);
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert!(json["camera"].is_null());
        assert!(json["sent"]["squint"].is_null() && json["sent"]["pupil_dilation"].is_null());

        bridge.camera = LiveReader::new(path.clone(), Instant::now());
        let squint = |name: &str| format!("/avatar/parameters/FT/v2/EyeSquint{name}");
        write(1);
        bridge.on_sample(reading(1, [0.0, 0.0], [0.8; 2])).unwrap();
        let received = osc_received(&listener);
        assert_eq!(param(&received, &squint("Left")), Some(0.6));
        assert_eq!(param(&received, &squint("")), Some(0.6));
        assert_eq!(param(&received, "/avatar/parameters/FT/v2/PupilDiameterRight"), Some(0.4));
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        let camera = &json["camera"];
        assert_eq!((camera["present"].as_bool(), camera["calib_state"].as_u64()), (Some(true), Some(1)));
        assert_eq!(camera["used"], serde_json::json!([true, true]));
        assert_eq!(camera["pupil_used"], serde_json::json!([true, true]));
        assert!(camera["error"].is_null() && camera["recalib_suggested"] == false);
        assert_eq!(json["sent"]["squint"].as_array().unwrap().len(), 2);
        assert_eq!(json["sent"]["squint"][0].as_f64().unwrap() as f32, 0.6);
        assert_eq!(json["sent"]["pupil_dilation"], 0.5);

        // The wear calibration goes: the squint is set back to 0, once; the pupils go on
        write(0);
        bridge.on_sample(reading(2, [0.0, 0.0], [0.8; 2])).unwrap();
        let received = osc_received(&listener);
        for name in ["Left", "Right", ""] {
            assert_eq!(param(&received, &squint(name)), Some(0.0), "{name}");
        }
        assert!(param(&received, "/avatar/parameters/FT/v2/PupilDilation").is_some());
        bridge.on_sample(reading(3, [0.0, 0.0], [0.8; 2])).unwrap();
        let received = osc_received(&listener);
        assert!(received.iter().all(|(addr, _)| !addr.contains("EyeSquint")), "{received:?}");
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(json["camera"]["used"], serde_json::json!([false, false]));
        assert!(json["sent"]["squint"].is_null());

        // Losing the eye data sets it back too
        write(1);
        bridge.on_sample(reading(4, [0.0, 0.0], [0.8; 2])).unwrap();
        osc_received(&listener);
        bridge.on_lost("test").unwrap();
        let received = osc_received(&listener);
        assert_eq!(received[0], ("/avatar/parameters/FT/EyeTrackingActive".into(), OscType::Bool(false)));
        assert_eq!(received[1..], [squint("Left"), squint("Right"), squint("")].map(|addr| (addr, OscType::Float(0.0))));
        bridge.on_lost("test").unwrap();
        assert!(osc_received(&listener).iter().all(|(addr, _)| !addr.contains("EyeSquint")));

        // And so does pausing, or moving VRChat elsewhere: where it went
        for changed in [Settings { sending: false, ..vrchat.clone() }, Settings { prefix: "/Other".into(), ..vrchat.clone() }] {
            bridge.apply(reload(&vrchat)).unwrap();
            write(1);
            bridge.on_sample(reading(5, [0.0, 0.0], [0.8; 2])).unwrap();
            osc_received(&listener);
            bridge.apply(reload(&changed)).unwrap();
            let received = osc_received(&listener);
            assert_eq!(param(&received, &squint("")), Some(0.0), "{received:?}");
            assert!(bridge.squint_out == [false; 2]);
        }

        // A file that isn't right: there, with the reason
        write_live(&path, &[0u8; 200]);
        bridge.camera = LiveReader::new(path.clone(), Instant::now());
        bridge.read_camera();
        let json = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(json["camera"]["present"], false);
        assert!(json["camera"]["error"].as_str().unwrap().contains("magic"), "{}", json["camera"]);
    }

    /// Three seconds of samples as `settings` work them through, from a fresh smoother: the eye tracker's openness from
    /// `openness` and the eye camera's values from `camera` (by sample index).
    fn widen_run(
        settings: &Settings,
        openness: impl Fn(usize) -> [f32; 2],
        camera: impl Fn(usize) -> Option<Live>,
    ) -> Vec<Sample> {
        let mut smoother = Smoother::new(settings);
        camera_samples(settings, &mut smoother, 100.0, 3.0, openness, camera)
    }

    /// Every output's widening for a sample, as the receivers see it: VRChat's eyelid parameters above relaxed open
    /// and any widen parameter (Steam Link's WidenToggle is a switch it always sends as 1, not an amount), the LiveLink
    /// module's EyeWide, and the FrameEyeOSC module's EyeWide.
    fn widening_sent(sample: &Sample) -> f32 {
        let vrchat = Settings { steamlink_params: true, ..Settings::default() };
        let mut most: f32 = 0.0;
        for (addr, value) in osc_messages(&vrchat, sample) {
            let OscType::Float(value) = value else { continue };
            if addr.ends_with("/v2/EyeLidLeft") || addr.ends_with("/v2/EyeLidRight") {
                most = most.max(value - LID_RELAXED);
            }
            if addr.contains("Wide") && !addr.ends_with("WidenToggle") {
                most = most.max(value);
            }
        }
        let [left, right] = livelink::tests::module_eyes(&livelink_packet(sample, 12.0)).unwrap();
        most = most.max(left.1).max(right.1);
        let (eyes, _) = feo::tests::module_eyes(&feo_packet(sample, 1, 0, 0)).unwrap();
        for eye in eyes {
            most = most.max(eye.wide).max(eye.vrcft_lid() - LID_RELAXED);
        }
        most
    }

    #[test]
    fn widening_off_keeps_every_output_at_relaxed_open_or_below_and_closing_and_squint_as_they_are() {
        // The camera: widened, then squinting (eyelid 0.4, squint 0.6), widened, closed (a blink), widened
        let camera_widened = |i: usize| {
            Some(match i {
                60..90 => camera(0.4, 0.6),
                120..130 => camera_eyes([(0.0, 0.0, true); 2]),
                _ => camera(1.0, 0.0),
            })
        };
        let blink = |open: f32| move |i: usize| if (120..130).contains(&i) { [0.1; 2] } else { [open; 2] };
        // Valve's values alone, read fully widened (no eye fit: by the lid marks)
        let no_camera = |_| None;
        // Nothing widened anywhere: the camera at relaxed open, squinting for a while, and a blink
        let camera_relaxed = |i: usize| {
            Some(match i {
                60..90 => camera(0.4, 0.6),
                120..130 => camera_eyes([(0.0, 0.0, true); 2]),
                _ => camera(0.75, 0.0),
            })
        };
        for raw in [false, true] {
            let on = Settings { raw, ..camera_settings() };
            let off = Settings { widen: false, ..on.clone() };
            let label = format!("raw {raw}");
            let runs: [(&str, Vec<Sample>, Vec<Sample>); 2] = [
                ("camera", widen_run(&on, blink(0.8), camera_widened), widen_run(&off, blink(0.8), camera_widened)),
                ("valve", widen_run(&on, blink(1.0), no_camera), widen_run(&off, blink(1.0), no_camera)),
            ];
            for (name, with, without) in &runs {
                // It would widen...
                assert!(with.iter().any(|sample| widening_sent(sample) > 0.5), "{label}, {name}: never widened");
                // ...but nothing goes out widened, in any output
                assert!(all_relaxed_or_below(without), "{label}, {name}");
                assert!(without.iter().all(|sample| widening_sent(sample) == 0.0), "{label}, {name}");
                for (i, (with, without)) in with.iter().zip(without).enumerate() {
                    // The camera's squint and pupils, and where the eyelids came from, are untouched
                    assert_eq!(with.camera, without.camera, "{label}, {name}: sample {i}");
                    assert_eq!(with.lid_from, without.lid_from, "{label}, {name}: sample {i}");
                    // Closing: shut at the same samples
                    let shut = |sample: &Sample| sample.lids.map(|lid| lid == 0.0);
                    assert_eq!(shut(with), shut(without), "{label}, {name}: sample {i}");
                }
                // The squint goes out as before, and the eyelid with it once the widening has settled out of the
                // filter
                if *name == "camera" {
                    assert!(without[85].camera.squint.iter().all(|squint| squint.is_some_and(|squint| squint > 0.3)), "{label}: {:?}", without[85].camera);
                    let (a, b) = (with[85].lids, without[85].lids);
                    assert!((0..2).all(|eye| (a[eye] - b[eye]).abs() < 1e-3), "{label}: {a:?} {b:?}");
                }
            }
            // Without any widening to take away, everything goes out exactly the same
            let with = widen_run(&on, blink(0.8), camera_relaxed);
            let without = widen_run(&off, blink(0.8), camera_relaxed);
            for (i, (with, without)) in with.iter().zip(&without).enumerate() {
                assert_eq!(with.lids.map(f32::to_bits), without.lids.map(f32::to_bits), "{label}: sample {i}");
                assert_eq!(osc_messages(&on, with), osc_messages(&off, without), "{label}: sample {i}");
            }
        }
    }

    #[test]
    fn brows_rise_from_15_percent_widening_to_the_strength() {
        // Nothing up to relaxed open and the first 15 % of widening
        for lid in [0.0, 0.4, LID_RELAXED, LID_RELAXED + 0.25 * 0.149] {
            assert_eq!(brow_raise(lid, 0.8), 0.0, "{lid}");
        }
        assert!(brow_raise(LID_RELAXED + 0.25 * BROW_FROM_WIDE, 0.8) < 1e-6);
        assert!(brow_raise(LID_RELAXED + 0.25 * 0.16, 0.8) > 0.0);
        // Halfway between there and full widening: half the strength
        assert!((brow_raise(LID_RELAXED + 0.25 * 0.575, 1.0) - 0.5).abs() < 1e-5);
        assert!((brow_raise(LID_RELAXED + 0.25 * 0.575, 0.8) - 0.4).abs() < 1e-5);
        // Fully widened: the strength, and no further
        assert_eq!(brow_raise(1.0, 0.8), 0.8);
        assert_eq!(brow_raise(1.3, 0.8), 0.8);
        assert_eq!(brow_raise(1.0, 0.0), 0.0);
        assert_eq!(brow_raise(1.0, 1.0), 1.0);
        // It is LiveLink's EyeWide that counts
        for lid in [0.8, 0.9, 0.95] {
            let wide = livelink::wide(lid);
            assert!((brow_raise(lid, 1.0) - (wide - 0.15) / 0.85).abs() < 1e-6, "{lid}");
        }
    }

    fn brow_settings() -> Settings {
        Settings { brow_from_widen: true, lid_sync: 0.0, ..settings() }
    }

    /// `n` samples (90 Hz) of `lids` with `closed` through `brows`, on from `time`; every sample's brows.
    fn brow_steps(
        brows: &mut BrowRaise,
        settings: &Settings,
        time: &mut f64,
        n: usize,
        lids: [f32; 2],
        closed: [bool; 2],
    ) -> Vec<[f32; 2]> {
        (0..n)
            .map(|_| {
                *time += f64::from(NOMINAL_DT);
                brows.step(*time, NOMINAL_DT, true, lids, closed, settings)
            })
            .collect()
    }

    #[test]
    fn brows_wait_for_a_widening_to_last_then_follow_it_smoothly() {
        let settings = brow_settings();
        let mut brows = BrowRaise::default();
        let mut time = 100.0;
        let open = [false; 2];
        // At rest
        assert_eq!(brow_steps(&mut brows, &settings, &mut time, 20, [LID_RELAXED; 2], open).last(), Some(&[0.0; 2]));
        // Widened: nothing for WIDEN_SUSTAIN (22.5 samples), then up toward the strength with BROW_SMOOTH_S
        let up = brow_steps(&mut brows, &settings, &mut time, 90, [1.0, 0.875], open);
        assert!(up[..22].iter().all(|brow| *brow == [0.0; 2]), "{:?}", &up[..23]);
        assert!(up[23..].windows(2).all(|pair| pair[1][0] >= pair[0][0]));
        // One time constant (9 samples) after it starts: about 63 %
        let share = up[23 + 9][0] / 0.8;
        assert!((0.55..0.72).contains(&share), "{share}");
        let [left, right] = *up.last().unwrap();
        assert!((left - 0.8).abs() < 0.01 && (right - brow_raise(0.875, 0.8)).abs() < 0.01, "{left} {right}");
        // Back at relaxed open: down to rest after BROW_FALL_DELAY, smoothly
        let down = brow_steps(&mut brows, &settings, &mut time, 90, [LID_RELAXED; 2], open);
        assert!(down[..8].iter().all(|brow| *brow == [left, right]), "{:?}", &down[..10]);
        assert!(down[12][0] < left && down[12][0] > 0.4);
        assert!(down.last().unwrap().iter().all(|brow| *brow < 0.001));
        // Smoothing off: the same wait for the widening to last and the same delay before coming down, but each brow
        // goes where it is heading at once (no filter)
        let mut raw = BrowRaise::default();
        let mut time = 100.0;
        let mut steps = |raw: &mut BrowRaise, n: usize, lids: [f32; 2]| {
            (0..n)
                .map(|_| {
                    time += f64::from(NOMINAL_DT);
                    raw.step(time, NOMINAL_DT, false, lids, open, &settings)
                })
                .collect::<Vec<_>>()
        };
        let up = steps(&mut raw, 40, [1.0, LID_RELAXED]);
        assert!(up[..22].iter().all(|brow| *brow == [0.0; 2]), "{:?}", &up[..23]);
        assert!(up[24..].iter().all(|brow| *brow == [0.8, 0.0]), "{:?}", &up[23..26]);
        let down = steps(&mut raw, 40, [LID_RELAXED; 2]);
        assert!(down[..8].iter().all(|brow| *brow == [0.8, 0.0]), "{:?}", &down[..10]);
        assert!(down[30..].iter().all(|brow| *brow == [0.0; 2]), "{:?}", &down[28..32]);
    }

    #[test]
    fn brows_ease_down_after_a_gap_in_the_samples() {
        let settings = brow_settings();
        let mut smoother = Smoother::new(&settings);
        let mut time = 100.0;
        let open = [false; 2];
        smoother.advance(time);
        let up = *brow_steps(&mut smoother.brows, &settings, &mut time, 120, [1.0; 2], open).last().unwrap();
        assert!(up.iter().all(|brow| (brow - 0.8).abs() < 0.01), "{up:?}");
        // A gap starts the filters over, but the brows go on from where they were...
        time += MAX_GAP + 0.1;
        smoother.advance(time);
        assert_eq!(smoother.brows.value, up);
        // ...down through the usual delay and smoothing once the eyes are back at relaxed open (not to 0 at once)
        let down = brow_steps(&mut smoother.brows, &settings, &mut time, 90, [LID_RELAXED; 2], open);
        assert!(down[..8].iter().all(|brow| *brow == up), "{:?}", &down[..10]);
        assert!(down[12][0] < up[0] && down[12][0] > 0.4, "{:?}", down[12]);
        assert!(down.last().unwrap().iter().all(|brow| *brow < 0.001));
        // ...or still up while they stay widened
        let mut widened = Smoother::new(&settings);
        let mut time = 100.0;
        widened.advance(time);
        brow_steps(&mut widened.brows, &settings, &mut time, 120, [1.0; 2], open);
        time += MAX_GAP + 0.1;
        widened.advance(time);
        let after = brow_steps(&mut widened.brows, &settings, &mut time, 60, [1.0; 2], open);
        assert!(after.iter().flatten().all(|brow| (brow - 0.8).abs() < 0.01), "{after:?}");
    }

    #[test]
    fn brows_hold_through_a_blink_and_follow_the_open_eye_in_a_wink() {
        let settings = brow_settings();
        let mut brows = BrowRaise::default();
        let mut time = 100.0;
        let up = *brow_steps(&mut brows, &settings, &mut time, 120, [1.0, 0.9], [false; 2]).last().unwrap();
        assert!(up[0] > 0.79 && up[1] > 0.4 && up[1] < up[0], "{up:?}");
        // On the way to a blink (below relaxed open, not closing yet), shut, and back up through it: held
        let mut seen = brow_steps(&mut brows, &settings, &mut time, 2, [0.5; 2], [false; 2]);
        seen.extend(brow_steps(&mut brows, &settings, &mut time, 20, [0.0; 2], [true; 2]));
        seen.extend(brow_steps(&mut brows, &settings, &mut time, 3, [0.6; 2], [false; 2]));
        // ...and widened again at once: the widen sustain starts over, but the brows stay up meanwhile
        seen.extend(brow_steps(&mut brows, &settings, &mut time, 30, [1.0, 0.9], [false; 2]));
        for (i, brow) in seen.iter().enumerate() {
            assert!((brow[0] - up[0]).abs() < 1e-3 && (brow[1] - up[1]).abs() < 1e-3, "{i}: {brow:?} {up:?}");
        }
        // A wink: the closed eye's brow is the open eye's, wherever that goes
        let wink = brow_steps(&mut brows, &settings, &mut time, 60, [LID_RELAXED, 0.0], [false, true]);
        assert!(wink.iter().all(|[left, right]| left == right), "{wink:?}");
        assert!(wink.last().unwrap()[0] < 0.05);
        let wink = brow_steps(&mut brows, &settings, &mut time, 90, [0.0, 1.0], [true, false]);
        assert!(wink.iter().all(|[left, right]| left == right));
        assert!(wink.last().unwrap()[1] > 0.79);
        // Both shut: both held
        let shut = brow_steps(&mut brows, &settings, &mut time, 30, [0.0; 2], [true; 2]);
        assert!(shut.iter().all(|brow| *brow == wink[wink.len() - 1]));
    }

    #[test]
    fn a_nan_eyelid_keeps_the_brows_finite() {
        let settings = brow_settings();
        let mut brows = BrowRaise::default();
        let mut time = 100.0;
        let up = *brow_steps(&mut brows, &settings, &mut time, 90, [1.0; 2], [false; 2]).last().unwrap();
        for lids in [[f32::NAN, 1.0], [f32::NAN; 2], [f32::INFINITY, f32::NEG_INFINITY]] {
            for brow in brow_steps(&mut brows, &settings, &mut time, 10, lids, [false; 2]) {
                assert!(brow.iter().all(|value| value.is_finite() && (0.0..=1.0).contains(value)), "{lids:?}: {brow:?}");
            }
        }
        // A NaN eyelid keeps that brow where it was
        let after = brow_steps(&mut brows, &settings, &mut time, 5, [f32::NAN, 1.0], [false; 2]);
        assert!((after[4][0] - up[0]).abs() < 0.01, "{after:?}");
        // With smoothing off too, from the start: finite and within 0..1
        let mut raw = BrowRaise::default();
        let first = raw.step(1.0, NOMINAL_DT, false, [f32::NAN, 1.0], [false; 2], &settings);
        assert!(first.iter().all(|value| value.is_finite() && (0.0..=1.0).contains(value)), "{first:?}");
        // ...and so are the packets made from them
        let sample = Sample { brows: Some(raw.step(2.0, NOMINAL_DT, false, [f32::NAN; 2], [false; 2], &settings)), ..sample() };
        let packet = feo_packet(&sample, 1, 0, 0);
        assert!(feo::tests::module_eyes(&packet).is_some());
        assert!(feo::tests::module_brows(&packet).iter().all(Option::is_some));
    }

    /// A widened run's samples with brow_from_widen, with the eye camera (and Valve's eyelids at 0.8) or Valve's eyelids
    /// alone (at 1.0); with a blink at samples 120..130 either way.
    fn brow_runs(settings: &Settings) -> [(&'static str, Vec<Sample>); 2] {
        let camera_widened = |i: usize| Some(if (120..130).contains(&i) { camera_eyes([(0.0, 0.0, true); 2]) } else { camera(1.0, 0.0) });
        let blink = |open: f32| move |i: usize| if (120..130).contains(&i) { [0.1; 2] } else { [open; 2] };
        [
            ("camera", widen_run(settings, blink(0.8), camera_widened)),
            ("valve", widen_run(settings, blink(1.0), |_| None)),
        ]
    }

    #[test]
    fn brows_go_by_the_eyelids_before_the_widen_cap_and_hold_through_blinks() {
        for raw in [false, true] {
            let on = Settings { brow_from_widen: true, raw, ..camera_settings() };
            let no_widen = Settings { widen: false, ..on.clone() };
            let label = format!("raw {raw}");
            for ((name, with), (_, without)) in brow_runs(&on).into_iter().zip(brow_runs(&no_widen)) {
                // Widening off: no eyelid goes out widened...
                assert!(all_relaxed_or_below(&without), "{label}, {name}");
                // ...but the brows go up all the same, exactly as with widening on
                for (i, (a, b)) in with.iter().zip(&without).enumerate() {
                    assert_eq!(a.brows.map(|brows| brows.map(f32::to_bits)), b.brows.map(|brows| brows.map(f32::to_bits)), "{label}, {name}: {i}");
                }
                let brows: Vec<[f32; 2]> = without.iter().map(|sample| sample.brows.unwrap()).collect();
                let peak = brows[115];
                assert!(peak.iter().all(|brow| *brow > 0.3), "{label}, {name}: {peak:?}");
                // Through the blink (and its reopening, the widen sustain starting over) they stay up
                for (i, brow) in brows.iter().enumerate().take(170).skip(115) {
                    assert!((0..2).all(|eye| brow[eye] >= peak[eye] * 0.97), "{label}, {name}: {i}: {brow:?} {peak:?}");
                }
                // Never NaN, never out of range
                assert!(brows.iter().flatten().all(|value| (0.0..=1.0).contains(value)));
            }
        }
    }

    #[test]
    fn brows_off_change_nothing_and_on_change_only_the_brows() {
        for raw in [false, true] {
            let off = Settings { raw, ..camera_settings() };
            let on = Settings { brow_from_widen: true, ..off.clone() };
            for ((name, without), (_, with)) in brow_runs(&off).into_iter().zip(brow_runs(&on)) {
                for (i, (a, b)) in without.iter().zip(&with).enumerate() {
                    let label = format!("raw {raw}, {name}: sample {i}");
                    // Off: no brows anywhere
                    assert_eq!(a.brows, None, "{label}");
                    assert!(osc_messages(&off, a).iter().all(|(addr, _)| !addr.contains("Brow")), "{label}");
                    assert_eq!(feo_packet(a, 1, 2, 3).len(), feo::PACKET_LEN, "{label}");
                    let shapes = livelink_packet(a, 5.0);
                    assert!(shapes[shapes.len() - 20 * 4..shapes.len() - 15 * 4].iter().all(|byte| *byte == 0), "{label}");
                    // On: the eyelids, gaze and camera values are the very same
                    assert_eq!(a.lids.map(f32::to_bits), b.lids.map(f32::to_bits), "{label}");
                    assert_eq!(a.gaze.map(f32::to_bits), b.gaze.map(f32::to_bits), "{label}");
                    assert_eq!(a.camera, b.camera, "{label}");
                    // ...and so is every output but for the brows
                    let messages = osc_messages(&on, b);
                    let others: Vec<_> = messages.iter().filter(|(addr, _)| !addr.contains("Brow")).cloned().collect();
                    assert_eq!(others, osc_messages(&off, a), "{label}");
                    let (plain, raised) = (feo_packet(a, 1, 2, 3), feo_packet(b, 1, 2, 3));
                    assert_eq!(raised.len(), feo::BROW_PACKET_LEN, "{label}");
                    assert_eq!(raised[..6], plain[..6]);
                    assert_eq!(raised[16..76], plain[16..76], "{label}");
                    let flags = |packet: &[u8]| u32::from_le_bytes(packet[12..16].try_into().unwrap());
                    assert_eq!(flags(&raised), flags(&plain) | 32 | 64, "{label}");
                    let brows = b.brows.unwrap();
                    assert_eq!(feo::tests::module_brows(&raised), brows.map(|brow| Some([brow, brow, 0.0, 0.0])), "{label}");
                    let (plain, raised) = (livelink_packet(a, 5.0), livelink_packet(b, 5.0));
                    assert_eq!(livelink::tests::module_eyes(&plain), livelink::tests::module_eyes(&raised), "{label}");
                }
            }
        }
    }

    #[test]
    fn vrchat_gets_vrcft_s_brow_parameters_while_brows_are_on() {
        let settings = Settings { brow_from_widen: true, ..settings() };
        let off = sample();
        let on = Sample { brows: Some([0.6, 0.2]), ..sample() };
        let brows = |messages: Vec<(String, OscType)>| -> Vec<(String, OscType)> {
            messages.into_iter().filter(|(addr, _)| addr.contains("Brow")).collect()
        };
        assert!(brows(osc_messages(&settings, &off)).is_empty());
        let expected: Vec<(String, OscType)> = [
            ("BrowExpressionLeft", 0.6),
            ("BrowExpressionRight", 0.2),
            ("BrowExpression", 0.4),
            ("BrowUpLeft", 0.6),
            ("BrowUpRight", 0.2),
            ("BrowUp", 0.4),
            ("BrowInnerUp", 0.4),
            ("BrowOuterUp", 0.4),
        ]
        .into_iter()
        .map(|(name, value)| (format!("/avatar/parameters/FT/v2/{name}"), OscType::Float(value)))
        .collect();
        assert_eq!(brows(osc_messages(&settings, &on)), expected);
        // After the camera's values, before Steam Link's names
        let all = osc_messages(&Settings { steamlink_params: true, ..settings.clone() }, &on);
        let first = all.iter().position(|(addr, _)| addr.contains("Brow")).unwrap();
        assert!(all[first - 1].0.ends_with("v2/EyeY") && all[first + 8].0 == "/avatar/parameters/LeftEyeX");
        // Released: every one 0 once, with the prefix
        let zero = |prefix: &str| -> Vec<(String, OscType)> {
            BROW_PARAMS.iter().map(|name| (format!("/avatar/parameters{prefix}/v2/{name}"), OscType::Float(0.0))).collect()
        };
        assert_eq!(brow_release(&settings, true, None), zero("/FT"));
        assert_eq!(brow_release(&Settings { prefix: String::new(), ..settings.clone() }, true, None), zero(""));
        assert!(brow_release(&settings, true, Some([0.1; 2])).is_empty());
        assert!(brow_release(&settings, false, None).is_empty());
    }

    #[test]
    fn the_panel_gets_the_brows_as_sent() {
        let settings = Settings { brow_from_widen: true, ..settings() };
        let data = reading(0, [0.0, 0.0], [1.0, 1.0]);
        let on = Sample { brows: Some([0.6, 0.2]), ..sample() };
        // To every output, the panel's copy has them
        for output in [OutputKind::Vrchat, OutputKind::LiveLink, OutputKind::FrameEyeOsc] {
            let settings = Settings { output, ..settings.clone() };
            assert_eq!(dot_sample(&settings, &data, &on, None).brows, Some([0.6, 0.2]), "{output:?}");
        }
        // brow_from_widen off (no brows in the sample): none, and the datagram is as before
        let off = dot_sample(&settings, &data, &sample(), None);
        assert_eq!(off.brows, None);
        assert_eq!(dots::encode(&off)[5] & 4, 0);
    }

    #[test]
    fn brows_go_back_to_0_once_when_they_stop() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let vrchat = Settings {
            host: "127.0.0.1".into(),
            port: Some(listener.local_addr().unwrap().port()),
            lid_calibration: false,
            brow_from_widen: true,
            ..settings()
        };
        let brow = |name: &str| format!("/avatar/parameters/FT/v2/Brow{name}");
        let mut bridge = test_bridge(vrchat.clone());
        bridge.on_sample(reading(0, [0.0, 0.0], [0.8; 2])).unwrap();
        let received = osc_received(&listener);
        assert_eq!(param(&received, &brow("ExpressionLeft")), Some(0.0));
        assert!(bridge.brow_out);
        // Turned off: 0 once, then nothing
        let off = Settings { brow_from_widen: false, ..vrchat.clone() };
        bridge.apply(reload(&off)).unwrap();
        bridge.on_sample(reading(1, [0.0, 0.0], [0.8; 2])).unwrap();
        let received = osc_received(&listener);
        let zeros: Vec<_> = received.iter().filter(|(addr, _)| addr.contains("Brow")).cloned().collect();
        assert_eq!(zeros.len(), BROW_PARAMS.len(), "{received:?}");
        assert!(zeros.iter().all(|(_, value)| *value == OscType::Float(0.0)));
        bridge.on_sample(reading(2, [0.0, 0.0], [0.8; 2])).unwrap();
        assert!(osc_received(&listener).iter().all(|(addr, _)| !addr.contains("Brow")));
        // Losing the eye data: 0 once
        bridge.apply(reload(&vrchat)).unwrap();
        bridge.on_sample(reading(3, [0.0, 0.0], [0.8; 2])).unwrap();
        osc_received(&listener);
        bridge.on_lost("test").unwrap();
        let received = osc_received(&listener);
        assert_eq!(param(&received, &brow("Up")), Some(0.0), "{received:?}");
        assert_eq!(received.iter().filter(|(addr, _)| addr.contains("Brow")).count(), BROW_PARAMS.len());
        bridge.on_lost("test").unwrap();
        assert!(osc_received(&listener).iter().all(|(addr, _)| !addr.contains("Brow")));
        // Pausing, or moving VRChat elsewhere: 0 where they went
        for changed in [Settings { sending: false, ..vrchat.clone() }, Settings { prefix: "/Other".into(), ..vrchat.clone() }] {
            bridge.apply(reload(&vrchat)).unwrap();
            bridge.on_sample(reading(5, [0.0, 0.0], [0.8; 2])).unwrap();
            osc_received(&listener);
            bridge.apply(reload(&changed)).unwrap();
            let received = osc_received(&listener);
            assert_eq!(param(&received, &brow("InnerUp")), Some(0.0), "{received:?}");
            assert!(!bridge.brow_out);
        }
    }

    /// An extra output entry for the tests.
    fn extra(format: config::ExtraFormat, host: &str, port: u16) -> config::ExtraOutput {
        config::ExtraOutput {
            name: format.name().into(),
            enabled: true,
            format: Some(format),
            host: host.into(),
            port,
            bundle: false,
            max_rate: None,
            error: None,
        }
    }

    /// A listener on the loopback, and its port.
    fn listener() -> (UdpSocket, u16) {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    /// Everything waiting at `listener` (each next datagram within 50 ms).
    fn drain(listener: &UdpSocket) -> Vec<Vec<u8>> {
        let mut buffer = [0u8; 2048];
        listener.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        std::iter::from_fn(|| listener.recv(&mut buffer).ok().map(|size| buffer[..size].to_vec())).collect()
    }

    /// A FrameEyeOSC packet's sequence and whether it has TRACKING.
    fn feo_header(packet: &[u8]) -> (u32, bool) {
        let sequence = u32::from_le_bytes(packet[8..12].try_into().unwrap());
        (sequence, u32::from_le_bytes(packet[12..16].try_into().unwrap()) & 1 == 1)
    }

    /// The bridge with `settings` applied as a reload (so the extras are set up as at a config change) and looked up.
    fn bridge_with(settings: &Settings) -> Bridge {
        let mut bridge = test_bridge(Settings { extra_outputs: Vec::new(), ..settings.clone() });
        bridge.apply(reload(settings)).unwrap();
        bridge.output.refresh();
        bridge.refresh_extras();
        bridge
    }

    #[test]
    fn a_feo1_extra_gets_the_main_outputs_bytes() {
        let (main, main_port) = listener();
        let (relay, relay_port) = listener();
        let (second, second_port) = listener();
        for brows in [false, true] {
            let settings = Settings {
                output: OutputKind::FrameEyeOsc,
                host: "127.0.0.1".into(),
                port: Some(main_port),
                brow_from_widen: brows,
                lid_calibration: false,
                extra_outputs: vec![
                    extra(config::ExtraFormat::Feo1, "main", relay_port),
                    extra(config::ExtraFormat::Feo1, "127.0.0.1", second_port),
                ],
                ..settings()
            };
            let mut bridge = bridge_with(&settings);
            for index in 0..20 {
                bridge.on_sample(reading(index, [0.2, -0.1], [1.0, 0.6])).unwrap();
            }
            let sent = drain(&main);
            assert_eq!(sent.len(), 20);
            assert_eq!(sent[0].len(), if brows { 108 } else { 76 });
            // The same packet, built once: one session and sequence for all
            assert_eq!(drain(&relay), sent);
            assert_eq!(drain(&second), sent);
            let sequences: Vec<u32> = sent.iter().map(|packet| feo_header(packet).0).collect();
            assert_eq!(sequences, (0..20).collect::<Vec<u32>>());
            // Paused: one packet without TRACKING for all three, the same one
            bridge.apply(reload(&Settings { sending: false, ..settings.clone() })).unwrap();
            let idle = drain(&main);
            assert_eq!((idle.len(), feo_header(&idle[0])), (1, (20, false)));
            assert_eq!((drain(&relay), drain(&second)), (idle.clone(), idle));
            bridge.apply(reload(&settings)).unwrap();
            bridge.refresh_extras();
            bridge.on_sample(reading(20, [0.2, -0.1], [1.0, 0.6])).unwrap();
            let sent = drain(&main);
            assert_eq!(feo_header(&sent[0]), (21, true));
            assert_eq!((drain(&relay), drain(&second)), (sent.clone(), sent));
            // Lost: again one for all three
            bridge.on_lost("test").unwrap();
            let idle = drain(&main);
            assert_eq!((idle.len(), feo_header(&idle[0])), (1, (22, false)));
            assert_eq!((drain(&relay), drain(&second)), (idle.clone(), idle));
        }
    }

    #[test]
    fn a_feo1_extra_without_the_frameeyeosc_output_counts_on_by_itself() {
        let (vrchat, vrchat_port) = listener();
        let (relay, relay_port) = listener();
        let settings = Settings {
            host: "127.0.0.1".into(),
            port: Some(vrchat_port),
            lid_calibration: false,
            extra_outputs: vec![extra(config::ExtraFormat::Feo1, "main", relay_port)],
            ..settings()
        };
        let mut bridge = bridge_with(&settings);
        // Before any eye data: the packet without TRACKING, every FEO_IDLE_INTERVAL; VRChat gets nothing
        bridge.keep_feo_alive();
        bridge.keep_feo_alive();
        assert_eq!(drain(&relay).iter().map(|packet| feo_header(packet)).collect::<Vec<_>>(), [(0, false)]);
        bridge.feo_idle = Some(Instant::now() - FEO_IDLE_INTERVAL);
        bridge.keep_feo_alive();
        assert_eq!(feo_header(&drain(&relay)[0]), (1, false));
        assert!(drain(&vrchat).is_empty());
        // A packet per sample, as the FrameEyeOSC output would send it, next to VRChat's OSC
        for index in 0..5 {
            bridge.on_sample(reading(index, [0.2, -0.1], [1.0, 0.6])).unwrap();
            let packets = drain(&relay);
            let expected = feo_packet(bridge.latest.as_ref().unwrap(), 7, 2 + index as u32, 0);
            assert_eq!(packets.len(), 1);
            assert_eq!((&packets[0][..16], &packets[0][24..]), (&expected[..16], &expected[24..]));
        }
        assert!(!drain(&vrchat).is_empty());
        // Paused: its last packet, without TRACKING, and nothing after it (not even while idle)
        bridge.apply(reload(&Settings { sending: false, ..settings.clone() })).unwrap();
        assert_eq!(drain(&relay).iter().map(|packet| feo_header(packet)).collect::<Vec<_>>(), [(7, false)]);
        bridge.on_sample(reading(5, [0.2, -0.1], [1.0, 0.6])).unwrap();
        bridge.on_lost("test").unwrap();
        bridge.feo_idle = None;
        bridge.keep_feo_alive();
        assert!(drain(&relay).is_empty());
        // Back on: the sequence goes on from where it was, never back
        bridge.apply(reload(&settings)).unwrap();
        bridge.refresh_extras();
        bridge.keep_feo_alive();
        assert_eq!(feo_header(&drain(&relay)[0]), (8, false));
        // Moved to another port while tracking: the old one gets its last packet, the new one the samples
        let (moved, moved_port) = listener();
        bridge.on_sample(reading(6, [0.2, -0.1], [1.0, 0.6])).unwrap();
        assert_eq!(feo_header(&drain(&relay)[0]), (9, true));
        let elsewhere = Settings {
            extra_outputs: vec![extra(config::ExtraFormat::Feo1, "127.0.0.1", moved_port)],
            ..settings.clone()
        };
        bridge.apply(reload(&elsewhere)).unwrap();
        bridge.refresh_extras();
        assert_eq!(drain(&relay).iter().map(|packet| feo_header(packet)).collect::<Vec<_>>(), [(10, false)]);
        bridge.on_sample(reading(7, [0.2, -0.1], [1.0, 0.6])).unwrap();
        assert_eq!(feo_header(&drain(&moved)[0]), (11, true));
        assert!(drain(&relay).is_empty());
        // Turned off: its last packet
        let off = Settings {
            extra_outputs: vec![config::ExtraOutput { enabled: false, ..elsewhere.extra_outputs[0].clone() }],
            ..settings.clone()
        };
        bridge.apply(reload(&off)).unwrap();
        assert_eq!(feo_header(&drain(&moved)[0]), (12, false));
        bridge.on_sample(reading(8, [0.2, -0.1], [1.0, 0.6])).unwrap();
        assert!(drain(&moved).is_empty());
    }

    /// The main VRChat output's VRCFT v2 float messages among `messages` (its parameter prefix `prefix`), as the osc
    /// format names them: under /avatar/parameters/FT/v2/. Not its EyeTrackingActive, pupil bits, Steam Link names or
    /// VRChat's own eye tracking input.
    fn main_v2_floats(messages: &[(String, Vec<OscType>)], prefix: &str) -> Vec<(String, Vec<OscType>)> {
        let v2 = format!("/avatar/parameters{prefix}/v2/");
        messages
            .iter()
            .filter(|(_, args)| matches!(args[..], [OscType::Float(_)]))
            .filter_map(|(addr, args)| {
                Some((format!("/avatar/parameters/FT/v2/{}", addr.strip_prefix(&v2)?), args.clone()))
            })
            .collect()
    }

    /// EyeTrackingActive as the osc format sends it in the type `kind`: under the fixed /FT, nothing with "off".
    fn osc_active(kind: ActiveType, active: bool) -> Vec<(String, Vec<OscType>)> {
        let addr = "/avatar/parameters/FT/EyeTrackingActive";
        active_value(kind, active).map(|value| (addr.to_owned(), vec![value])).into_iter().collect()
    }

    /// VRChat's eye tracking input as the osc format sends it: CenterVec for the combined gaze, EyesClosedAmount.
    fn osc_eyes(gaze: [f32; 2], lids: [f32; 2]) -> Vec<(String, Vec<OscType>)> {
        vec![
            ("/tracking/eye/CenterVec".to_owned(), gaze_vector(gaze).map(OscType::Float).to_vec()),
            ("/tracking/eye/EyesClosedAmount".to_owned(), vec![OscType::Float(eyes_closed_amount(lids))]),
        ]
    }

    #[test]
    fn the_osc_set_is_the_main_vrchat_outputs_v2_floats_whatever_its_settings() {
        // Each eye its own gaze (as with "move eyes separately"), the camera's squint and pupils for both eyes, one
        // or none, the brows on and off: in turn, so the squint and brows also stop
        let both = CameraValues {
            squint: [Some(0.2), Some(0.4)],
            pupil_dilation: [Some(0.5), Some(0.7)],
            pupil_diameter: [Some(4.0), Some(12.0)],
            cheek: [None; 2],
        };
        let left = CameraValues {
            squint: [Some(0.3), None],
            pupil_dilation: [None, Some(0.6)],
            pupil_diameter: [None, Some(5.0)],
            cheek: [None; 2],
        };
        let none = CameraValues::default();
        let steps = [(both, Some([0.4, 0.1])), (left, Some([0.0, 0.3])), (none, None), (both, None), (none, None)];
        let variants = [
            settings(),
            Settings {
                prefix: String::new(),
                eye_tracking_active: ActiveType::Off,
                steamlink_params: true,
                pupil_bits: 3,
                ..settings()
            },
            Settings {
                prefix: "/Custom".into(),
                eye_tracking_active: ActiveType::Float,
                native_eyes: true,
                independent_eyes: true,
                pupil_bits: 4,
                ..settings()
            },
        ];
        for settings in variants {
            let active = osc_active(settings.eye_tracking_active, true);
            let n = active.len();
            let mut held = extras::Held::default();
            let (mut squint_out, mut brow_out, mut bits) = ([false; 2], false, PupilBits::default());
            for (index, (camera, brows)) in steps.into_iter().enumerate() {
                let gaze = [0.1, -0.2, 0.3 + index as f32 * 0.1, 0.4, 0.2, 0.1];
                let sample = Sample { gaze, camera, brows, ..sample() };
                // What the main VRChat output sends with this sample, in its order (see Bridge::on_sample)
                let mut main: Vec<(String, Vec<OscType>)> = osc_messages(&settings, &sample)
                    .into_iter()
                    .chain(bits.messages(&settings, pupil_dilation(&camera), Instant::now()))
                    .chain(squint_release(&settings, squint_out, camera.squint))
                    .chain(brow_release(&settings, brow_out, brows))
                    .map(|(addr, value)| (addr, vec![value]))
                    .collect();
                main.extend(native_messages(&settings, gaze, sample.lids));
                squint_out = camera.squint.map(|squint| squint.is_some());
                brow_out = brows.is_some();
                let osc = extras::osc_sample(&sample, settings.eye_tracking_active, &mut held);
                assert_eq!(osc[..2], osc_eyes([0.2, 0.1], sample.lids)[..], "{index}");
                assert_eq!(osc[2..2 + n], active[..], "{index}");
                assert_eq!(osc[2 + n..], main_v2_floats(&main, &settings.prefix)[..], "{index}");
                assert!(osc[2 + n..].iter().all(|(addr, _)| addr.starts_with("/avatar/parameters/FT/v2/")));
            }
        }
    }

    #[test]
    fn an_osc_extra_sends_the_main_vrchat_outputs_v2_floats_and_a_neutral_set_when_the_eyes_stop() {
        let (main, main_port) = listener();
        let (osc, osc_port) = listener();
        let decode = |listener: &UdpSocket| -> Vec<_> { drain(listener).iter().map(|d| decode_osc(d)).collect() };
        let variants = [
            ("/FT", false, false, ActiveType::Bool),
            ("", true, true, ActiveType::Float),
            ("/Custom", true, false, ActiveType::Off),
        ];
        for (prefix, independent, brows, active) in variants {
            // EyeTrackingActive in its type right after EyesClosedAmount (none with "off"), whatever the prefix
            let n = osc_active(active, true).len();
            let size = (if brows { 18 } else { 10 }) + n;
            let settings = Settings {
                host: "127.0.0.1".into(),
                port: Some(main_port),
                prefix: prefix.into(),
                eye_tracking_active: active,
                independent_eyes: independent,
                brow_from_widen: brows,
                steamlink_params: true,
                native_eyes: true,
                pupil_bits: 3,
                lid_calibration: false,
                extra_outputs: vec![extra(config::ExtraFormat::Osc, "127.0.0.1", osc_port)],
                ..settings()
            };
            let mut bridge = bridge_with(&settings);
            for index in 0..20 {
                // The eyes apart, widening and back
                let openness = if index < 10 { [1.0, 0.95] } else { [0.6, 0.5] };
                let data = EyeData {
                    gaze: [[0.35, 0.2, -1.0], [0.2, 0.25, -1.0]],
                    pre_fusion_gaze: [[0.35, 0.2, -1.0], [0.2, 0.25, -1.0]],
                    ..reading(index, [0.3, 0.2], openness)
                };
                bridge.on_sample(data).unwrap();
                let sample = bridge.latest.as_ref().unwrap();
                let (at_main, at_osc) = (decode(&main), decode(&osc));
                // Every sample: VRChat's eye input, "active", then the main output's v2 floats under /FT, whatever its
                // prefix
                assert_eq!(at_osc[..2], osc_eyes([sample.gaze[4], sample.gaze[5]], sample.lids)[..], "{index}");
                assert_eq!(at_osc[2..2 + n], osc_active(active, true)[..], "{index}");
                assert_eq!(at_osc[2 + n..], main_v2_floats(&at_main, prefix)[..], "{prefix} {index}");
                assert_eq!(at_osc.len(), size);
            }
            // Lost: relaxed open eyes looking ahead, "not active" and the brows back to 0 (as the main output's), once
            bridge.on_lost("test").unwrap();
            let (at_main, at_osc) = (decode(&main), decode(&osc));
            let mut neutral = osc_eyes([0.0; 2], [LID_RELAXED; 2]);
            neutral.extend(osc_active(active, false));
            let gaze = ["EyeLeftX", "EyeLeftY", "EyeRightX", "EyeRightY"].map(|name| (name, 0.0));
            let rest = [("EyeLidLeft", LID_RELAXED), ("EyeLidRight", LID_RELAXED), ("EyeX", 0.0), ("EyeY", 0.0)];
            for (name, value) in gaze.into_iter().chain(rest) {
                neutral.push((format!("/avatar/parameters/FT/v2/{name}"), vec![OscType::Float(value)]));
            }
            assert_eq!(at_osc[..10 + n], neutral[..]);
            assert_eq!(at_osc[10 + n..], main_v2_floats(&at_main, prefix)[..]);
            assert_eq!(at_osc.len(), size);
            // Then nothing, not even while the other outputs are kept alive
            bridge.feo_idle = None;
            bridge.keep_feo_alive();
            bridge.keep_livelink_alive();
            assert!(decode(&osc).is_empty());
            // Paused while tracking: the same neutral set, then nothing; back on: the samples again
            bridge.on_sample(reading(20, [0.3, 0.2], [0.6, 0.5])).unwrap();
            drain(&osc);
            bridge.apply(reload(&Settings { sending: false, ..settings.clone() })).unwrap();
            assert_eq!(decode(&osc)[..10 + n], neutral[..]);
            bridge.on_sample(reading(21, [0.3, 0.2], [0.6, 0.5])).unwrap();
            assert!(decode(&osc).is_empty());
            bridge.apply(reload(&settings)).unwrap();
            bridge.refresh_extras();
            bridge.on_sample(reading(22, [0.3, 0.2], [0.6, 0.5])).unwrap();
            assert_eq!(decode(&osc)[0].0, "/tracking/eye/CenterVec");
            // Moved to another port: the old one gets the neutral set, the new one the samples
            let (moved, moved_port) = listener();
            let elsewhere =
                Settings { extra_outputs: vec![extra(config::ExtraFormat::Osc, "127.0.0.1", moved_port)], ..settings };
            bridge.apply(reload(&elsewhere)).unwrap();
            bridge.refresh_extras();
            assert_eq!(decode(&osc)[..10 + n], neutral[..]);
            bridge.on_sample(reading(23, [0.3, 0.2], [0.6, 0.5])).unwrap();
            assert!(decode(&osc).is_empty());
            assert_eq!(decode(&moved).len(), size);
            bridge.on_lost("test").unwrap();
            drain(&moved);
            drain(&main);
        }
    }

    /// Each OSC message in `datagram`, a message or a bundle of messages.
    fn decode_osc_or_bundle(datagram: &[u8]) -> Vec<(String, Vec<OscType>)> {
        let (_, packet) = rosc::decoder::decode_udp(datagram).unwrap();
        match packet {
            OscPacket::Message(message) => vec![(message.addr, message.args.into_iter().map(from_rosc).collect())],
            OscPacket::Bundle(bundle) => {
                assert_eq!((bundle.timetag.seconds, bundle.timetag.fractional), (0, 1));
                let messages = bundle.content.into_iter().map(|content| match content {
                    OscPacket::Message(message) => (message.addr, message.args.into_iter().map(from_rosc).collect()),
                    OscPacket::Bundle(_) => panic!("nested bundle"),
                });
                messages.collect()
            }
        }
    }

    #[test]
    fn a_bundled_osc_extra_sends_the_same_messages_in_one_datagram_a_sample_and_max_rate_skips_samples() {
        let (_main, main_port) = listener();
        let (plain, plain_port) = listener();
        let (bundled, bundled_port) = listener();
        let (capped, capped_port) = listener();
        let settings = Settings {
            host: "127.0.0.1".into(),
            port: Some(main_port),
            brow_from_widen: true,
            lid_calibration: false,
            extra_outputs: vec![
                extra(config::ExtraFormat::Osc, "127.0.0.1", plain_port),
                config::ExtraOutput { bundle: true, ..extra(config::ExtraFormat::Osc, "127.0.0.1", bundled_port) },
                // (1 a second: of samples sent at once only the first goes)
                config::ExtraOutput {
                    bundle: true,
                    max_rate: Some(1.0),
                    ..extra(config::ExtraFormat::Osc, "127.0.0.1", capped_port)
                },
            ],
            ..settings()
        };
        let mut bridge = bridge_with(&settings);
        let mut capped_messages = Vec::new();
        for index in 0..10 {
            bridge.on_sample(reading(index, [0.3, 0.2], [0.8, 0.7])).unwrap();
            let at_plain: Vec<_> = drain(&plain).iter().map(|d| decode_osc(d)).collect();
            let at_bundled = drain(&bundled);
            // The same messages in the same order, in a single datagram
            assert_eq!(at_bundled.len(), 1, "{index}");
            assert!(at_bundled[0].starts_with(b"#bundle\0") && at_bundled[0].len() <= osc::MAX_BUNDLE);
            assert_eq!(decode_osc_or_bundle(&at_bundled[0]), at_plain, "{index}");
            assert_eq!(at_plain.len(), 19);
            capped_messages.extend(drain(&capped).iter().flat_map(|d| decode_osc_or_bundle(d)));
        }
        // (each round waits about 150 ms for the listeners, so about 1.5 s: one or two samples, never all 10)
        let capped_samples = capped_messages.len() / 19;
        assert_eq!(capped_messages.len() % 19, 0);
        assert!((1..=3).contains(&capped_samples), "{capped_samples}");
        assert!(bridge.extras.status(Instant::now())[2].rate <= 2.0);
        // Lost: the final set, bundled too, and to the capped one at once
        bridge.on_lost("test").unwrap();
        let at_plain: Vec<_> = drain(&plain).iter().map(|d| decode_osc(d)).collect();
        let at_bundled: Vec<_> = drain(&bundled).iter().flat_map(|d| decode_osc_or_bundle(d)).collect();
        let at_capped: Vec<_> = drain(&capped).iter().flat_map(|d| decode_osc_or_bundle(d)).collect();
        assert_eq!(at_plain[0].0, "/tracking/eye/CenterVec");
        assert_eq!((&at_bundled, &at_capped), (&at_plain, &at_plain));
    }

    #[test]
    fn an_extra_on_the_main_outputs_address_or_an_earlier_extras_is_refused() {
        let (main, main_port) = listener();
        let (gaze, gaze_port) = listener();
        let settings = Settings {
            output: OutputKind::FrameEyeOsc,
            host: "127.0.0.1".into(),
            port: Some(main_port),
            lid_calibration: false,
            extra_outputs: vec![
                extra(config::ExtraFormat::Osc, "main", main_port),
                extra(config::ExtraFormat::Osc, "127.0.0.1", gaze_port),
                // (not "localhost": it may look up as ::1 first, a different address)
                extra(config::ExtraFormat::Feo1, "127.0.0.1", gaze_port),
            ],
            ..settings()
        };
        let mut bridge = bridge_with(&settings);
        bridge.on_sample(reading(0, [0.3, 0.2], [1.0, 1.0])).unwrap();
        // Only the main output's packet at the main port, only the first extra's messages at the other
        let at_main = drain(&main);
        assert_eq!((at_main.len(), &at_main[0][..4]), (1, &b"FEO1"[..]));
        let at_gaze = drain(&gaze);
        // (EyeTrackingActive too, in FrameEyeOSC mode as well)
        assert_eq!(at_gaze.len(), 11);
        assert_eq!(decode_osc(&at_gaze[0]).0, "/tracking/eye/CenterVec");
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        let refused: Vec<_> = status["extras"].as_array().unwrap().iter().map(|extra| &extra["refused"]).collect();
        assert_eq!(refused, [&serde_json::json!("same as main"), &serde_json::Value::Null, &"duplicate".into()]);
        assert_eq!(status["extras"][1]["sending"], true);
        assert_eq!(status["extras"][1]["target"], format!("127.0.0.1:{gaze_port}"));
        assert_eq!(status["extras"][1]["net"], "lan");
        assert_eq!(status["extras"][0]["sending"], false);
        // The main output moves away (its last packet without TRACKING to the old port): the first one sends, and the
        // third one is still the second one's duplicate
        let (moved, moved_port) = listener();
        bridge.apply(reload(&Settings { port: Some(moved_port), ..settings.clone() })).unwrap();
        bridge.output.refresh();
        bridge.refresh_extras();
        assert_eq!(drain(&main).iter().map(|packet| feo_header(packet).1).collect::<Vec<_>>(), [false]);
        bridge.on_sample(reading(1, [0.3, 0.2], [1.0, 1.0])).unwrap();
        assert_eq!(drain(&moved).len(), 1);
        assert_eq!(decode_osc(&drain(&main)[0]).0, "/tracking/eye/CenterVec");
        assert_eq!(drain(&gaze).len(), 11);
    }

    #[test]
    fn lan_only_refuses_a_public_main_output_and_off_marks_it_public() {
        // 192.0.2.1 is a documentation address: public, and nothing is sent to it here
        let public = Settings {
            host: "192.0.2.1".into(),
            ..settings()
        };
        let mut bridge = bridge_with(&public);
        assert_eq!(bridge.output.addr(), None);
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!((&status["lan_only"], &status["refused"]), (&true.into(), &"public address".into()));
        assert_eq!(status["net"], serde_json::Value::Null);
        assert_eq!(status["target"], serde_json::Value::Null);
        // Off: sent to, and marked public
        bridge.apply(reload(&Settings { lan_only: false, ..public.clone() })).unwrap();
        bridge.output.refresh();
        assert_eq!(bridge.output.addr(), Some("192.0.2.1:9000".parse().unwrap()));
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!((&status["refused"], &status["net"]), (&serde_json::Value::Null, &"public".into()));
        // On again: refused at once
        bridge.apply(reload(&public)).unwrap();
        bridge.output.refresh();
        assert_eq!(bridge.output.addr(), None);
        // A home network address is unchanged either way
        for lan_only in [true, false] {
            let mut bridge = bridge_with(&Settings { host: "192.168.0.10".into(), lan_only, ..settings() });
            assert_eq!(bridge.output.addr(), Some("192.168.0.10:9000".parse().unwrap()));
            assert_eq!(bridge.output.net(), Some(dest::Net::Lan));
            bridge.output.refresh();
        }
        // The same check for an extra; a VPN address is marked so
        let vpn = Settings {
            host: "192.168.0.10".into(),
            extra_outputs: vec![
                extra(config::ExtraFormat::Osc, "192.0.2.1", 9015),
                extra(config::ExtraFormat::Osc, "100.64.0.7", 9015),
            ],
            ..settings()
        };
        let bridge = bridge_with(&vpn);
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(status["extras"][0]["refused"], "public address");
        assert_eq!(status["extras"][0]["sending"], false);
        assert_eq!(status["extras"][0]["target"], serde_json::Value::Null);
        assert_eq!(status["extras"][1]["net"], "vpn");
        assert_eq!(status["extras"][1]["refused"], serde_json::Value::Null);
    }

    #[test]
    fn status_lists_every_extra_entry_in_order() {
        let settings = Settings {
            host: "127.0.0.1".into(),
            extra_outputs: vec![
                config::ExtraOutput { enabled: false, ..extra(config::ExtraFormat::Feo1, "127.0.0.1", 11113) },
                config::ExtraOutput {
                    name: "App 2".into(),
                    enabled: false,
                    format: None,
                    host: String::new(),
                    port: 0,
                    bundle: false,
                    max_rate: None,
                    error: Some("unknown key \"pupils\" (written by a newer frameeyeosc?)".into()),
                },
                extra(config::ExtraFormat::Osc, "127.0.0.1", 9015),
            ],
            ..settings()
        };
        let bridge = bridge_with(&settings);
        let status = serde_json::to_value(bridge.status(None, None)).unwrap();
        assert_eq!(
            status["extras"][0],
            serde_json::json!({"index": 1, "name": "feo1", "enabled": false, "format": "feo1", "host": "127.0.0.1",
                "port": 11113, "sending": false, "target": null, "net": null, "rate": 0.0,
                "dropped_rate": 0.0, "refused": null, "last_error": null})
        );
        assert_eq!(status["extras"][1]["format"], serde_json::Value::Null);
        assert_eq!(status["extras"][1]["refused"], "unknown key \"pupils\" (written by a newer frameeyeosc?)");
        assert_eq!(status["extras"][2]["format"], "osc");
        assert_eq!(status["extras"][2].get("lids"), None);
        assert_eq!(status["extras"][2]["target"], "127.0.0.1:9015");
        // The settings in effect list them too
        assert_eq!(status["effective"]["extra_outputs"].as_array().unwrap().len(), 3);
        assert_eq!(status["effective"]["lan_only"], true);
        assert_eq!(status["pupil_net"], serde_json::Value::Null);
    }

    /// What the main loop looks up before each sample, for wire_dump.
    fn wire_refresh(bridge: &mut Bridge) {
        bridge.output.refresh();
        bridge.pupil_output.refresh();
        bridge.refresh_extras();
    }

    /// Not a check by itself (ignored): runs the recording FEO_WIRE_RECORDING through the bridge with several settings
    /// and writes every datagram that reaches a listener (the main output, the pupils straight to VRChat, and the
    /// extra outputs FEO_WIRE_ARGS gives on the command line, `{X1}` and `{X2}` standing for their ports) to
    /// FEO_WIRE_OUT, one per line, with the time stamps zeroed. Two builds' files can then be compared byte for byte:
    /// `FEO_WIRE_RECORDING=eyes.csv FEO_WIRE_OUT=wire.txt cargo test --release wire_dump -- --ignored`.
    #[test]
    #[ignore]
    fn wire_dump() {
        use std::io::Write as _;
        let Some(recording) = std::env::var_os("FEO_WIRE_RECORDING") else {
            return;
        };
        let rows = replay::load(Path::new(&recording)).unwrap();
        let mut out = io::BufWriter::new(fs::File::create(std::env::var_os("FEO_WIRE_OUT").unwrap()).unwrap());
        let bind = || UdpSocket::bind("127.0.0.1:0").unwrap();
        let listeners = [("main", bind()), ("pupils", bind()), ("x1", bind()), ("x2", bind())];
        let port = |index: usize| listeners[index].1.local_addr().unwrap().port();
        for (_, listener) in &listeners {
            listener.set_nonblocking(true).unwrap();
        }
        let argv: Vec<String> = std::env::var("FEO_WIRE_ARGS")
            .unwrap_or_default()
            .replace("{X1}", &port(2).to_string())
            .replace("{X2}", &port(3).to_string())
            .split_whitespace()
            .map(String::from)
            .collect();
        let configs = [
            ("vrchat", r#"{"output": "vrchat"}"#),
            (
                "vrchat_all",
                r#"{"output": "vrchat", "native_eyes": true, "steamlink_params": true, "vrc_face_tracking": true,
                    "pupil_bits": 3, "brow_from_widen": true, "eye_tracking_active": "float",
                    "independent_eyes": true}"#,
            ),
            ("livelink", r#"{"output": "livelink", "brow_from_widen": true}"#),
            ("frameeyeosc", r#"{"output": "frameeyeosc"}"#),
            (
                "frameeyeosc_brows",
                r#"{"output": "frameeyeosc", "brow_from_widen": true, "independent_eyes": true, "own_eye_gaze": 0.3,
                    "gaze_scale_left": 1.4, "raw": false, "lid_widen": "high"}"#,
            ),
            ("frameeyeosc_raw", r#"{"output": "frameeyeosc", "raw": true, "camera_lids": false}"#),
        ];
        let live_dir = eyecam_live::tests::TempDir::new("wire-dump");
        let live_path = live_dir.0.join("live");
        for (name, json) in configs {
            let mut settings: Settings = serde_json::from_str(json).unwrap();
            settings.host = "127.0.0.1".into();
            settings.port = Some(port(0));
            // Learning starts 20 s of wall time in, which would differ between runs
            settings.lid_calibration = false;
            let argv = std::iter::once("frameeyeosc".to_owned()).chain(argv.clone());
            let matches = Args::command().try_get_matches_from(argv).unwrap();
            let args = Args::from_arg_matches(&matches).unwrap();
            config::apply_args(&mut settings, &args, &config::given_options(&matches));
            // The pupils straight to VRChat go to their own listener, not VRChat's port, also after each reload
            let pupils = Target::Fixed { host: "127.0.0.1".into(), port: port(1) };
            let apply = |bridge: &mut Bridge, settings: &Settings| {
                bridge.apply(reload(settings)).unwrap();
                bridge.pupil_output.set_target(pupils.clone());
            };
            let mut bridge = test_bridge(settings.clone());
            apply(&mut bridge, &settings);
            bridge.camera = LiveReader::new(live_path.clone(), Instant::now());
            let mut dump = |bridge: &mut Bridge, index: usize| {
                // (what reaches a loopback listener is there once sent)
                wire_refresh(bridge);
                for (stream, listener) in &listeners {
                    let mut buffer = [0u8; 2048];
                    while let Ok(size) = listener.recv(&mut buffer) {
                        let mut datagram = buffer[..size].to_vec();
                        if datagram.starts_with(b"FEO1") {
                            datagram[16..24].fill(0);
                        } else if size == livelink::PACKET_LEN && datagram[0] != b'/' {
                            let at = livelink::PACKET_LEN - 244 - 1 - 16;
                            datagram[at..at + 8].fill(0);
                        }
                        let hex: String = datagram.iter().map(|byte| format!("{byte:02x}")).collect();
                        writeln!(out, "{name}\t{index}\t{stream}\t{hex}").unwrap();
                    }
                }
            };
            dump(&mut bridge, 0);
            let mut last_time: Option<f64> = None;
            for (index, (data, camera)) in rows.iter().enumerate() {
                if last_time.is_some_and(|last| data.sample_time - last > TIMEOUT.as_secs_f64()) {
                    bridge.on_lost("gap").unwrap();
                }
                last_time = Some(data.sample_time);
                let now_ns = eyecam_live::monotonic_ns();
                let eyes = std::array::from_fn(|eye| {
                    let read = camera.map(|camera| (camera.eyes[eye], camera.fresh[eye]));
                    let (values, fresh) = read.unwrap_or_default();
                    eyecam_live::tests::TestEye {
                        time_ns: now_ns,
                        valid: values.valid && fresh,
                        closed: values.closed,
                        lid: values.lid,
                        wide: values.wide,
                        squint: values.squint,
                        pupil_mm: values.pupil_mm,
                        pupil_dilation: values.pupil_dilation,
                        confidence: values.confidence,
                    }
                });
                let (calib_state, live) = camera.map_or((0, false), |camera| (camera.calib_state, camera.live));
                eyecam_live::tests::write_live(&live_path, &eyecam_live::tests::live_bytes(1, calib_state, live, eyes));
                bridge.livelink_throttle = Throttle::default();
                bridge.pupil_bits = PupilBits::default();
                // Paused for a moment halfway through, and back
                if index == rows.len() / 2 {
                    apply(&mut bridge, &Settings { sending: false, ..settings.clone() });
                    dump(&mut bridge, index);
                    apply(&mut bridge, &settings);
                }
                bridge.on_sample(*data).unwrap();
                dump(&mut bridge, index);
            }
            bridge.on_lost("end").unwrap();
            dump(&mut bridge, rows.len());
        }
        out.flush().unwrap();
    }
}

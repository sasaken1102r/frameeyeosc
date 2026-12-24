//! eyecam-rec's live eye-camera values: each eye's eyelid, squint and pupil, worked out from the Frame's eye-camera
//! images at 90 Hz and published in a small shared-memory file. SteamOS 0.4.3's eye server reads a relaxed open eye as
//! 1.000, so widening can't come through from it (see SATURATION_WINDOW in main.rs); the camera still sees it.
//!
//! Only ever read: the file is opened read-only and mapped without write access, and nothing is sent to eyecam-rec.
//! Its layout (little-endian, the first STRUCT_SIZE bytes of a 4096-byte file):
//!   0   u32  magic (MAGIC, "EYCM")       4   u32  version (VERSION)    8   u32  struct size (at least STRUCT_SIZE)
//!   12  u32  writer pid                  16  u64  writer start (CLOCK_MONOTONIC ns)
//!   24  u32  seq (odd while being written; see read_consistent)
//!   28  u32  calibration: bit 0 calibrated for this wear (`calib wear`), bit 1 for this user (`calib user`),
//!            bit 2 a baseline learned for this wear from the relaxed face
//!   32  u64  time (CLOCK_MONOTONIC ns)    40  u64  camera time         48  u32  recalibration suggested
//!   52  u32  live (1 while processing)    56  the left eye             128 the right eye
//! Each eye (72 bytes):
//!   0   u64  capture time (CLOCK_MONOTONIC ns)   8   u64  camera time   16  u64  frame count
//!   24  u32  valid    28  u32  closed    32  f32  eyelid (VRCFT scale: 0 closed, 0.75 relaxed open as calibrated,
//!   1 fully widened)  36  f32  widen    40  f32  squint (0..1)    44  f32  pupil ratio    48  f32  pupil (mm)
//!   52  f32  pupil dilation (0..1)    56  f32  confidence    60  f32, 64  f32  debug    68  u32  reserved
//! The values are per frame (a 5-frame median, no smoothing). On a clean exit eyecam-rec writes live 0 and valid 0; a
//! crash writes nothing, so only the capture time tells the values are old.
//! Since 2026-11 eyecam-rec writes a glint part after these 200 bytes (struct size EXT_SIZE, still version 1, so a
//! reader of only the 200 bytes goes on working): 200 u32 its version (GLINT_VERSION), 208 the left eye's, 256 the
//! right's (48 bytes each): 0 u32 flags (bit 0 a pupil, bit 1 the slip worked out from this frame, bit 2 a template)
//! 4 u32 template id   8 u64 template time (CLOCK_MONOTONIC ns)   16 f32 x 2 pupil centre (px)
//! 24 f32 x 2 slip (px: the glints' offset from the template)   32 u32 matched   36 u32 frames since worked out
//! 40 u32 glints found. Read only for pupil_slip_correction (pupil_slip.rs).
//! Since then also a pupil shape part after that (struct size SHAPE_SIZE, still version 1, so a reader of 304 bytes
//! goes on working): 304 u32 its version (SHAPE_VERSION), 308 u32 bit e set when eye e's picture was turned upright
//! (flipped top to bottom from the sensor's), 312 the left eye's, 328 the right's (16 bytes each): f32 a, f32 b (the
//! pupil ellipse's semi-axes, px), f32 its long axis (degrees from +x towards +y, in [0, 180)), f32 the share of its
//! rim seen; NaN without a pupil. Read only for gaze_source "eyeball" (eyeball.rs).
//! Since then also a lower-lid part after that (struct size LOWER_SIZE, still version 1, so a reader of 344 bytes goes
//! on working): 344 u32 its version (LOWER_VERSION), 348 reserved, 352 f32 the left eye's lower-lid raise, 356 the
//! right's (0 relaxed .. 1 raised, as when the cheek pushes the lower lid up in a smile; NaN while eyecam-rec's
//! settings.json `lower_lid` is off). Read only for camera_cheek (main.rs, CameraSmoother::take).
//! (An iris part follows at 360..376, which this does not read.) Since 2026-12 also a glint points part after that
//! (struct size POINTS_SIZE, still version 1, so a reader of 376 bytes goes on working): 376 u32 its version
//! (POINTS_VERSION), 380 reserved, 384 the left eye's, 520 the right's (136 bytes each): 0 u32 flags (bit 0 the glints
//! were looked for on this frame: the glint tracking on and a pupil), 4 u32 how many (at most POINT_MAX), 8 f32 the iris
//! radius in use (px), 12 f32 the share of the pupil's rays that found its edge, 16 POINT_MAX x (f32 x, f32 y, f32 area),
//! brightest first, NaN past the count, in the glint part's picture. Read only for gaze_source "pupil"'s glint-pair slip
//! (glint_pair.rs).

use memmap2::{Mmap, MmapOptions};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::time::{Duration, Instant};

const MAGIC: u32 = 0x4D43_5945;
const VERSION: u32 = 1;
// The writer's side of the contract: the file is created at its full size and never shrunk or truncated in place (a
// mapped page past the end would crash the reader with SIGBUS); to replace it, eyecam-rec writes a new file and renames
// it over this one, which the reader notices by its inode (LiveReader::check). It is a regular file of this user's.
const STRUCT_SIZE: usize = 200;
// With the glint part after it, and where that is.
const EXT_SIZE: usize = 304;
const GLINT_VERSION_AT: usize = 200;
const GLINT_VERSION: u32 = 1;
const GLINTS: [usize; 2] = [208, 256];
// With the pupil shape part after that too, and where that is.
const SHAPE_SIZE: usize = 344;
const SHAPE_VERSION_AT: usize = 304;
const SHAPE_VERSION: u32 = 1;
const SHAPE_FLIPPED_AT: usize = 308;
const SHAPES: [usize; 2] = [312, 328];
// With the lower-lid part after that too, and where that is.
const LOWER_SIZE: usize = 360;
const LOWER_VERSION_AT: usize = 344;
const LOWER_VERSION: u32 = 1;
const LOWERS: [usize; 2] = [352, 356];
// With the glint points part after the iris part too, and where that is. POINTS_SIZE is also the most this reads of the
// file.
const POINTS_SIZE: usize = 656;
const POINTS_VERSION_AT: usize = 376;
const POINTS_VERSION: u32 = 1;
const POINTS: [usize; 2] = [384, 520];
/// The most glints a frame's glint points part has per eye.
pub const POINT_MAX: usize = 10;
// Where each eye's lid aperture is (from the eye's start; a debug value of the version 1 struct).
const APERTURE_AT: usize = 64;
const SEQ: usize = 24;
const EYES: [usize; 2] = [56, 128];
// The calibration bits that give this wear a baseline: calibrated (`calib wear`), or learned by itself.
const CALIB_BASELINE: u32 = 1 | 4;
// The calibration bits with which eyecam-rec measures how far open an eye is: calibrated for this user (`calib user`)
// and this wear's open-eye levels learnt (see Live::lids_measured).
const CALIB_MEASURED: u32 = 2 | 4;
// An eye's values are used while captured at most this long before they are read (9 frames at 90 Hz), and not more
// than CLOCK_AHEAD_NS after (the two clocks are the same; this allows for rounding). When the eye cameras run slower
// (Valve's eye tracker sets their rate, as low as 15 frames a second on some headsets, 67 ms apart), the limit is
// two of their frame intervals instead (FrameGaps).
const FRESH_NS: u64 = 100_000_000;
const CLOCK_AHEAD_NS: u64 = 5_000_000;
// A copy is tried this many times while eyecam-rec writes; then that sample goes without the camera.
const MAX_TRIES: usize = 8;
// While the file can't be read it is tried again this often; while it can, it is checked this often for having been
// replaced (one stat).
const CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// `$XDG_RUNTIME_DIR/eyecam/live`, or under `/run/user/<uid>` without it.
pub fn live_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
        .join("eyecam")
        .join("live")
}

/// CLOCK_MONOTONIC in ns, the clock eyecam-rec stamps its values with.
pub fn monotonic_ns() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// One eye's values, as far as frameeyeosc uses or records them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Eye {
    pub time_ns: u64,
    pub valid: bool,
    pub closed: bool,
    pub lid: f32,
    pub wide: f32,
    pub squint: f32,
    pub pupil_mm: f32,
    pub pupil_dilation: f32,
    pub confidence: f32,
}

/// One eye's glint slip as eyecam-rec published it with that eye's frame (the live file's glint part).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CamSlip {
    /// The frame's capture time (CLOCK_MONOTONIC ns): a new value comes with a new time.
    pub time_ns: u64,
    /// The pupil centre in the picture (px; None without a pupil in this frame).
    pub pupil: Option<[f32; 2]>,
    /// The slip was worked out from this frame (else the last one, held).
    pub tracked: bool,
    /// The template (its id, counting up from 1, and when it was taken); None before the first.
    pub template: Option<(u32, u64)>,
    /// The glints' offset from the template (px).
    pub offset: [f32; 2],
    pub matches: u32,
    pub since_good: u32,
    pub glints: u32,
}

/// One eye's glints near its pupil as eyecam-rec published them with that eye's frame (the live file's glint points
/// part), on a frame where it looked for them (the glint tracking on and a pupil).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CamPoints {
    /// The frame's capture time (CLOCK_MONOTONIC ns), as its CamSlip's.
    pub time_ns: u64,
    /// The iris radius in use (px; NaN before eyecam-rec has one).
    pub r_used: f32,
    /// The share of the pupil's rays that found its edge on this frame (0..1).
    pub pupil_vis: f32,
    /// How many of `points` are glints (0..=POINT_MAX).
    pub count: usize,
    /// Each glint's x, y (px, the glint part's picture) and area (px), brightest first.
    pub points: [[f32; 3]; POINT_MAX],
}

impl CamPoints {
    /// The glints found.
    #[cfg(test)]
    pub fn glints(&self) -> &[[f32; 3]] {
        &self.points[..self.count.min(POINT_MAX)]
    }
}

/// One eye's pupil ellipse as eyecam-rec published it with that eye's frame (the live file's shape part), with the
/// eye's lid aperture of the same frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CamShape {
    /// The ellipse's semi-axes (px; NaN without a pupil in this frame).
    pub a: f32,
    pub b: f32,
    /// Its long axis, degrees from +x towards +y in the picture.
    pub angle_deg: f32,
    /// The share of its rim that was seen (0..1).
    pub vis: f32,
    /// Lower lid - upper lid at the pupil, in iris radii (eyecam-rec's debug value; NaN without lids).
    pub aperture: f32,
    /// The picture was turned upright (flipped top to bottom from the sensor's).
    pub flipped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    // pid and start time
    writer: (u32, u64),
    calib_state: u32,
    recalib_suggested: bool,
    live: bool,
    eyes: [Eye; 2],
    // The glint part, when the struct has one
    slip: [Option<CamSlip>; 2],
    // The pupil shape part, likewise
    shape: [Option<CamShape>; 2],
    // The lower-lid part, likewise
    lower_lid: [Option<f32>; 2],
    // The glint points part, likewise (on frames where the glints were looked for)
    points: [Option<CamPoints>; 2],
}

fn u32_at(bytes: &[u8; STRUCT_SIZE], offset: usize) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]))
}

fn u64_at(bytes: &[u8; STRUCT_SIZE], offset: usize) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]))
}

fn f32_at(bytes: &[u8; STRUCT_SIZE], offset: usize) -> f32 {
    f32::from_bits(u32_at(bytes, offset))
}

/// The values in a copy of the file's first STRUCT_SIZE bytes, or why they can't be used.
fn parse(bytes: &[u8; STRUCT_SIZE]) -> Result<Record, String> {
    let magic = u32_at(bytes, 0);
    if magic != MAGIC {
        return Err(format!("not eyecam-rec's live values (magic {magic:#010x})"));
    }
    let version = u32_at(bytes, 4);
    if version != VERSION {
        return Err(format!("unsupported version {version}; supported: {VERSION}"));
    }
    let size = u32_at(bytes, 8);
    if (size as usize) < STRUCT_SIZE {
        return Err(format!("too small a struct ({size} bytes)"));
    }
    Ok(Record {
        writer: (u32_at(bytes, 12), u64_at(bytes, 16)),
        calib_state: u32_at(bytes, 28),
        recalib_suggested: u32_at(bytes, 48) != 0,
        live: u32_at(bytes, 52) == 1,
        slip: [None; 2],
        shape: [None; 2],
        lower_lid: [None; 2],
        points: [None; 2],
        eyes: EYES.map(|eye| Eye {
            time_ns: u64_at(bytes, eye),
            valid: u32_at(bytes, eye + 24) == 1,
            closed: u32_at(bytes, eye + 28) == 1,
            lid: f32_at(bytes, eye + 32),
            wide: f32_at(bytes, eye + 36),
            squint: f32_at(bytes, eye + 40),
            pupil_mm: f32_at(bytes, eye + 48),
            pupil_dilation: f32_at(bytes, eye + 52),
            confidence: f32_at(bytes, eye + 56),
        }),
    })
}

/// The glint points part of a copy of the file's first POINTS_SIZE bytes, with each eye's capture time: None for an eye
/// when the struct is shorter, the part isn't written, or the glints were not looked for on its frame (a count past
/// POINT_MAX is taken as POINT_MAX; a glint whose numbers aren't all numbers ends the list).
fn parse_points(bytes: &[u8; POINTS_SIZE], eyes: &[Eye; 2]) -> [Option<CamPoints>; 2] {
    let u32_ext = |offset: usize| u32::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]));
    let f32_ext = |offset: usize| f32::from_bits(u32_ext(offset));
    if (u32_ext(8) as usize) < POINTS_SIZE || u32_ext(POINTS_VERSION_AT) < POINTS_VERSION {
        return [None; 2];
    }
    [0, 1].map(|eye| {
        let at = POINTS[eye];
        if u32_ext(at) & 1 == 0 {
            return None;
        }
        let points: [[f32; 3]; POINT_MAX] =
            std::array::from_fn(|k| std::array::from_fn(|j| f32_ext(at + 16 + 12 * k + 4 * j)));
        let listed = (u32_ext(at + 4) as usize).min(POINT_MAX);
        let count = points[..listed].iter().take_while(|p| p.iter().all(|v| v.is_finite())).count();
        Some(CamPoints { time_ns: eyes[eye].time_ns, r_used: f32_ext(at + 8), pupil_vis: f32_ext(at + 12), count, points })
    })
}

/// The lower-lid part of a copy of the file's first POINTS_SIZE bytes: each eye's lower-lid raise, None when the struct
/// is shorter, the part isn't written or the value is not a number (eyecam-rec's switch off).
fn parse_lower(bytes: &[u8; POINTS_SIZE]) -> [Option<f32>; 2] {
    let u32_ext = |offset: usize| u32::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]));
    if (u32_ext(8) as usize) < LOWER_SIZE || u32_ext(LOWER_VERSION_AT) < LOWER_VERSION {
        return [None; 2];
    }
    LOWERS.map(|at| Some(f32::from_bits(u32_ext(at))).filter(|v| v.is_finite()))
}

/// The pupil shape part of a copy of the file's first POINTS_SIZE bytes (nothing in it when the struct is shorter or
/// the part isn't written), with each eye's lid aperture.
fn parse_shape(bytes: &[u8; POINTS_SIZE]) -> [Option<CamShape>; 2] {
    let u32_ext = |offset: usize| u32::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]));
    let f32_ext = |offset: usize| f32::from_bits(u32_ext(offset));
    if (u32_ext(8) as usize) < SHAPE_SIZE || u32_ext(SHAPE_VERSION_AT) < SHAPE_VERSION {
        return [None; 2];
    }
    let flipped = u32_ext(SHAPE_FLIPPED_AT);
    [0, 1].map(|eye| {
        let at = SHAPES[eye];
        Some(CamShape {
            a: f32_ext(at),
            b: f32_ext(at + 4),
            angle_deg: f32_ext(at + 8),
            vis: f32_ext(at + 12),
            aperture: f32_ext(EYES[eye] + APERTURE_AT),
            flipped: flipped & (1 << eye) != 0,
        })
    })
}

/// The glint part of a copy of the file's first POINTS_SIZE bytes (nothing in it when the struct is shorter or the part
/// isn't written), with each eye's capture time.
fn parse_slip(bytes: &[u8; POINTS_SIZE], eyes: &[Eye; 2]) -> [Option<CamSlip>; 2] {
    let head: &[u8; STRUCT_SIZE] = bytes[..STRUCT_SIZE].try_into().unwrap();
    if (u32_at(head, 8) as usize) < EXT_SIZE {
        return [None; 2];
    }
    let u32_ext = |offset: usize| u32::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]));
    let u64_ext = |offset: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]));
    let f32_ext = |offset: usize| f32::from_bits(u32_ext(offset));
    if u32_ext(GLINT_VERSION_AT) < GLINT_VERSION {
        return [None; 2];
    }
    [0, 1].map(|eye| {
        let at = GLINTS[eye];
        let flags = u32_ext(at);
        let pupil = [f32_ext(at + 16), f32_ext(at + 20)];
        let offset = [f32_ext(at + 24), f32_ext(at + 28)];
        // (an offset that isn't a number is not one worked out)
        let finite = offset.iter().all(|v| v.is_finite());
        Some(CamSlip {
            time_ns: eyes[eye].time_ns,
            pupil: (flags & 1 != 0 && pupil.iter().all(|v| v.is_finite())).then_some(pupil),
            tracked: flags & 2 != 0 && finite,
            template: (flags & 4 != 0).then(|| (u32_ext(at + 4), u64_ext(at + 8))),
            offset: if finite { offset } else { [0.0; 2] },
            matches: u32_ext(at + 32),
            since_good: u32_ext(at + 36),
            glints: u32_ext(at + 40),
        })
    })
}

/// A copy eyecam-rec did not write to meanwhile (a seqlock): `seq` is even before and the same after, else it is
/// tried again, at most MAX_TRIES times. `seq` must load with acquire ordering.
fn read_consistent<T>(seq: impl Fn() -> u32, copy: impl Fn() -> T) -> Option<T> {
    for _ in 0..MAX_TRIES {
        let before = seq();
        if before % 2 == 1 {
            std::hint::spin_loop();
            continue;
        }
        let values = copy();
        // The copy's reads may not move after the second look at seq
        fence(Ordering::Acquire);
        if seq() == before {
            return Some(values);
        }
    }
    None
}

/// eyecam-rec's values, as read at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Live {
    pub calib_state: u32,
    pub recalib_suggested: bool,
    /// eyecam-rec is processing.
    pub live: bool,
    pub eyes: [Eye; 2],
    /// Whether each eye's values are new enough to use: eyecam-rec processing, the eye valid, and captured at most
    /// FRESH_NS before they were read.
    pub fresh: [bool; 2],
    /// Each eye camera's frame interval as measured (FrameGaps), in ns; 0 while it is not known yet.
    pub frame_ns: [u64; 2],
    /// Each eye's glint slip (pupil_slip.rs), while its values are fresh and eyecam-rec writes the glint part.
    pub slip: [Option<CamSlip>; 2],
    /// Each eye's pupil ellipse (eyeball.rs), while its values are fresh and eyecam-rec writes the shape part.
    pub shape: [Option<CamShape>; 2],
    /// Each eye's lower-lid raise, 0..1 (camera_cheek), while its values are fresh and eyecam-rec writes the lower-lid
    /// part with its switch on.
    pub lower_lid: [Option<f32>; 2],
    /// Each eye's glints near its pupil (glint_pair.rs), while its values are fresh and eyecam-rec looked for them on
    /// its frame (the glint points part).
    pub points: [Option<CamPoints>; 2],
}

impl Live {
    /// The values of `record` at `now_ns`, each eye fresh for `fresh_ns` after it was captured.
    fn new(record: &Record, now_ns: u64, fresh_ns: [u64; 2]) -> Self {
        let fresh = [0, 1].map(|e| {
            let eye = &record.eyes[e];
            record.live
                && eye.valid
                && eye.time_ns <= now_ns + CLOCK_AHEAD_NS
                && now_ns.saturating_sub(eye.time_ns) <= fresh_ns[e]
        });
        Self {
            calib_state: record.calib_state,
            recalib_suggested: record.recalib_suggested,
            live: record.live,
            eyes: record.eyes,
            fresh,
            frame_ns: [0; 2],
            slip: [0, 1].map(|e| record.slip[e].filter(|_| fresh[e])),
            shape: [0, 1].map(|e| record.shape[e].filter(|_| fresh[e])),
            lower_lid: [0, 1].map(|e| record.lower_lid[e].filter(|_| fresh[e])),
            points: [0, 1].map(|e| record.points[e].filter(|_| fresh[e])),
        }
    }

    /// eyecam-rec is processing, and at least one eye's values are fresh.
    pub fn present(&self) -> bool {
        self.fresh.contains(&true)
    }

    /// Whether each eye's eyelid and squint can be used: fresh, and with a baseline for this wear, either calibrated
    /// (calib_state bit 0) or learned by eyecam-rec from the relaxed face (bit 2, about 35 s after putting it on).
    /// Without either, up to 53% of the frames read widened when the eye is not.
    pub fn lids_usable(&self) -> [bool; 2] {
        [0, 1].map(|eye| {
            let Eye { lid, squint, .. } = self.eyes[eye];
            self.fresh[eye] && self.baseline() && lid.is_finite() && squint.is_finite()
        })
    }

    /// Whether this wear has a baseline: calibrated (calib_state bit 0) or learned by eyecam-rec (bit 2).
    pub fn baseline(&self) -> bool {
        self.calib_state & CALIB_BASELINE != 0
    }

    /// Whether the eyelids are measured between closed and open: with a user calibration (calib_state bit 1) and this
    /// wear's open-eye levels (bit 2). Without them eyecam-rec does not trust the aperture (its live.rs, `user_cal`):
    /// an eye's eyelid is 0 while closed and otherwise relaxed open (0.75) plus its widening, and its squint 0. Its
    /// "closed" and widening are measured all the same. Every eyecam-rec frameeyeosc has shipped writes both bits.
    pub fn lids_measured(&self) -> bool {
        self.calib_state & CALIB_MEASURED == CALIB_MEASURED
    }

    /// Whether each eye's pupil can be used: fresh (no calibration needed).
    pub fn pupil_usable(&self) -> [bool; 2] {
        [0, 1].map(|eye| {
            let Eye { pupil_mm, pupil_dilation, .. } = self.eyes[eye];
            self.fresh[eye] && pupil_mm.is_finite() && pupil_dilation.is_finite()
        })
    }
}

/// One eye's frame interval, from the capture times of the values read: the median of the last few gaps (under a
/// second) between new values. Values read less often than the camera delivers make the gaps longer, which only
/// makes the limit more lenient. The replay works it out the same way from the recorded ages.
#[derive(Default)]
pub(crate) struct FrameGaps {
    last_ns: u64,
    gaps: std::collections::VecDeque<u64>,
}

impl FrameGaps {
    const KEEP: usize = 9;

    pub(crate) fn note(&mut self, time_ns: u64) {
        if time_ns == self.last_ns {
            return;
        }
        if self.last_ns != 0 && time_ns > self.last_ns && time_ns - self.last_ns < 1_000_000_000 {
            if self.gaps.len() == Self::KEEP {
                self.gaps.pop_front();
            }
            self.gaps.push_back(time_ns - self.last_ns);
        }
        self.last_ns = time_ns;
    }

    /// The frame interval: the median gap, 0 before there is one.
    pub(crate) fn frame_ns(&self) -> u64 {
        let mut gaps: Vec<u64> = self.gaps.iter().copied().collect();
        gaps.sort_unstable();
        gaps.get(gaps.len() / 2).copied().unwrap_or(0)
    }

    /// How long a value stays fresh: FRESH_NS, or two frame intervals when that is longer.
    fn fresh_ns(&self) -> u64 {
        FRESH_NS.max(2 * self.frame_ns())
    }
}

struct Mapped {
    map: Mmap,
    // How much of the file is mapped: POINTS_SIZE (the glint, shape, lower-lid, iris and glint points parts too), or
    // LOWER_SIZE, SHAPE_SIZE, EXT_SIZE or STRUCT_SIZE of a shorter file
    len: usize,
    inode: u64,
    // The writer it was opened with (pid and start time)
    writer: (u32, u64),
}

impl Mapped {
    fn read(&self) -> Option<[u8; POINTS_SIZE]> {
        let base = self.map.as_ptr();
        // The mapping is page-aligned and at least STRUCT_SIZE long, so seq is aligned and inside it; it is only ever
        // loaded
        let seq = unsafe { &*base.add(SEQ).cast::<AtomicU32>() };
        let len = self.len;
        read_consistent(
            || seq.load(Ordering::Acquire),
            || {
                let mut bytes = [0u8; POINTS_SIZE];
                if len >= POINTS_SIZE {
                    bytes = unsafe { ptr::read_volatile(base.cast::<[u8; POINTS_SIZE]>()) };
                } else if len >= LOWER_SIZE {
                    let head = unsafe { ptr::read_volatile(base.cast::<[u8; LOWER_SIZE]>()) };
                    bytes[..LOWER_SIZE].copy_from_slice(&head);
                } else if len >= SHAPE_SIZE {
                    let head = unsafe { ptr::read_volatile(base.cast::<[u8; SHAPE_SIZE]>()) };
                    bytes[..SHAPE_SIZE].copy_from_slice(&head);
                } else if len >= EXT_SIZE {
                    let head = unsafe { ptr::read_volatile(base.cast::<[u8; EXT_SIZE]>()) };
                    bytes[..EXT_SIZE].copy_from_slice(&head);
                } else {
                    let head = unsafe { ptr::read_volatile(base.cast::<[u8; STRUCT_SIZE]>()) };
                    bytes[..STRUCT_SIZE].copy_from_slice(&head);
                }
                bytes
            },
        )
    }
}

/// Map the file read-only and check its header. Err says whether it could be opened at all, and why it can't be used.
/// Opened without blocking and without following a symlink, and only a regular file of this user's is used: a FIFO in
/// its place would otherwise hold up the eye-data loop on open, and someone else's file isn't eyecam-rec's. Anything
/// else is closed again (dropped) and tried again at the next check.
fn open(path: &Path) -> Result<(Mapped, Record), (bool, String)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| (false, error.to_string()))?;
    let metadata = file.metadata().map_err(|error| (true, error.to_string()))?;
    if !metadata.is_file() {
        return Err((true, "not a regular file".to_owned()));
    }
    let uid = unsafe { libc::getuid() };
    if metadata.uid() != uid {
        return Err((true, format!("owned by uid {}, not by this user ({uid})", metadata.uid())));
    }
    if metadata.len() < STRUCT_SIZE as u64 {
        return Err((true, format!("too small ({} bytes)", metadata.len())));
    }
    let len = if metadata.len() >= POINTS_SIZE as u64 {
        POINTS_SIZE
    } else if metadata.len() >= LOWER_SIZE as u64 {
        LOWER_SIZE
    } else if metadata.len() >= SHAPE_SIZE as u64 {
        SHAPE_SIZE
    } else if metadata.len() >= EXT_SIZE as u64 {
        EXT_SIZE
    } else {
        STRUCT_SIZE
    };
    let map = unsafe { MmapOptions::new().len(len).map(&file) }.map_err(|error| (true, error.to_string()))?;
    let mut mapped = Mapped {
        map,
        len,
        inode: metadata.ino(),
        writer: (0, 0),
    };
    let bytes = mapped.read().ok_or((true, "always being written".to_owned()))?;
    let record = parse(bytes[..STRUCT_SIZE].try_into().unwrap()).map_err(|error| (true, error))?;
    mapped.writer = record.writer;
    Ok((mapped, record))
}

/// eyecam-rec's live file, kept mapped while it can be read. While it can't (eyecam-rec not running, a version this
/// does not know, ...), it is tried again every CHECK_INTERVAL; while it can, it is opened again when the file is
/// replaced or another eyecam-rec writes it.
pub struct LiveReader {
    path: PathBuf,
    mapped: Option<Mapped>,
    // Whether the file could be opened at the last try (it may still be unusable: see error).
    opened: bool,
    // Why it can't be used; None while it can.
    error: Option<String>,
    next_check: Instant,
    // Another writer was seen: open it again at the next check.
    reopen: bool,
    // Each eye's frame interval, for how long its values stay fresh.
    gaps: [FrameGaps; 2],
}

impl LiveReader {
    pub fn new(path: PathBuf, now: Instant) -> Self {
        Self {
            path,
            mapped: None,
            opened: false,
            error: None,
            next_check: now,
            reopen: false,
            gaps: Default::default(),
        }
    }

    /// Whether the file could be opened at the last try.
    pub fn opened(&self) -> bool {
        self.opened
    }

    /// Why the file can't be used, if it can't.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Open the file if a try is due, or check that the mapped one is still the one at the path. Returns what to log:
    /// the file once it is opened, or why it can't be used, only when that reason is new (not every second).
    pub fn check(&mut self, now: Instant) -> Option<String> {
        if now < self.next_check {
            return None;
        }
        self.next_check = now + CHECK_INTERVAL;
        if let Some(mapped) = &self.mapped {
            // Shrunk below the values, reading them would crash (SIGBUS), so that lets go too
            let same = !self.reopen
                && fs::metadata(&self.path)
                    .is_ok_and(|metadata| metadata.ino() == mapped.inode && metadata.len() >= STRUCT_SIZE as u64);
            if same {
                return None;
            }
            self.mapped = None;
        }
        self.reopen = false;
        match open(&self.path) {
            Ok((mapped, _)) => {
                let line = format!(
                    "Reading eye-camera values from {} (eyecam-rec pid {})",
                    self.path.display(),
                    mapped.writer.0
                );
                self.mapped = Some(mapped);
                self.opened = true;
                self.error = None;
                Some(line)
            }
            Err((opened, error)) => {
                self.opened = opened;
                if self.error.as_ref() == Some(&error) {
                    return None;
                }
                let line = format!(
                    "No eye-camera values from {} ({error}); trying again every {} s",
                    self.path.display(),
                    CHECK_INTERVAL.as_secs()
                );
                self.error = Some(error);
                Some(line)
            }
        }
    }

    /// The newest values, judged fresh against `now_ns` (CLOCK_MONOTONIC); None while the file isn't mapped, or the
    /// values can't be used this time. No system calls: cheap enough for every eye sample.
    pub fn read(&mut self, now_ns: u64) -> Option<Live> {
        let mapped = self.mapped.as_ref()?;
        let bytes = mapped.read()?;
        match parse(bytes[..STRUCT_SIZE].try_into().unwrap()) {
            Ok(mut record) => {
                record.slip = parse_slip(&bytes, &record.eyes);
                record.shape = parse_shape(&bytes);
                record.lower_lid = parse_lower(&bytes);
                record.points = parse_points(&bytes, &record.eyes);
                if record.writer != mapped.writer {
                    // The same file, so the values still hold
                    self.reopen = true;
                }
                for (gaps, eye) in self.gaps.iter_mut().zip(&record.eyes) {
                    gaps.note(eye.time_ns);
                }
                let mut live = Live::new(&record, now_ns, self.gaps.each_ref().map(FrameGaps::fresh_ns));
                live.frame_ns = self.gaps.each_ref().map(FrameGaps::frame_ns);
                Some(live)
            }
            Err(_) => {
                // Rewritten as something else: let go, and say why at the next check
                self.mapped = None;
                None
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::Cell;
    use std::os::unix::fs::FileExt;

    /// One eye's values for `write_live`.
    #[derive(Clone, Copy)]
    pub struct TestEye {
        pub time_ns: u64,
        pub valid: bool,
        pub closed: bool,
        pub lid: f32,
        pub wide: f32,
        pub squint: f32,
        pub pupil_mm: f32,
        pub pupil_dilation: f32,
        pub confidence: f32,
    }

    impl TestEye {
        /// Valid, captured `now_ns`, at eyelid `lid` (widened by as much as it is above relaxed open), with the given
        /// squint.
        pub fn at(now_ns: u64, lid: f32, squint: f32) -> Self {
            Self {
                time_ns: now_ns,
                valid: true,
                closed: false,
                lid,
                wide: ((lid - 0.75) / 0.25).max(0.0),
                squint,
                pupil_mm: 4.0,
                pupil_dilation: 0.5,
                confidence: 0.9,
            }
        }
    }

    /// The file's first STRUCT_SIZE bytes as eyecam-rec writes them (seq even).
    pub fn live_bytes(pid: u32, calib_state: u32, live: bool, eyes: [TestEye; 2]) -> [u8; STRUCT_SIZE] {
        let mut bytes = [0u8; STRUCT_SIZE];
        let mut put = |offset: usize, value: &[u8]| bytes[offset..offset + value.len()].copy_from_slice(value);
        put(0, &MAGIC.to_le_bytes());
        put(4, &VERSION.to_le_bytes());
        put(8, &(STRUCT_SIZE as u32).to_le_bytes());
        put(12, &pid.to_le_bytes());
        put(16, &(u64::from(pid) * 1000).to_le_bytes());
        put(24, &2u32.to_le_bytes());
        put(28, &calib_state.to_le_bytes());
        put(52, &u32::from(live).to_le_bytes());
        for (eye, base) in eyes.iter().zip(EYES) {
            put(base, &eye.time_ns.to_le_bytes());
            put(base + 24, &u32::from(eye.valid).to_le_bytes());
            put(base + 28, &u32::from(eye.closed).to_le_bytes());
            put(base + 32, &eye.lid.to_le_bytes());
            put(base + 36, &eye.wide.to_le_bytes());
            put(base + 40, &eye.squint.to_le_bytes());
            put(base + 48, &eye.pupil_mm.to_le_bytes());
            put(base + 52, &eye.pupil_dilation.to_le_bytes());
            put(base + 56, &eye.confidence.to_le_bytes());
        }
        bytes
    }

    /// Write a 4096-byte live file at `path` (in place, as eyecam-rec does).
    pub fn write_live(path: &Path, bytes: &[u8; STRUCT_SIZE]) {
        let file = fs::OpenOptions::new().create(true).write(true).truncate(false).open(path).unwrap();
        file.set_len(4096).unwrap();
        file.write_all_at(bytes, 0).unwrap();
    }

    /// Write the live file at `path` with the glint and shape parts: both eyes open, captured `now_ns`, their pupil
    /// centres at `pupil` (sensor pixels; None: no pupil found).
    pub fn write_pupils(path: &Path, now_ns: u64, pupil: Option<[f32; 2]>) {
        let mut bytes = [0u8; SHAPE_SIZE];
        bytes[..STRUCT_SIZE].copy_from_slice(&live_bytes(7, 1, true, [TestEye::at(now_ns, 0.75, 0.0); 2]));
        let mut put = |offset: usize, value: &[u8]| bytes[offset..offset + value.len()].copy_from_slice(value);
        put(8, &(SHAPE_SIZE as u32).to_le_bytes());
        put(GLINT_VERSION_AT, &GLINT_VERSION.to_le_bytes());
        put(SHAPE_VERSION_AT, &SHAPE_VERSION.to_le_bytes());
        for eye in 0..2 {
            put(GLINTS[eye], &u32::from(pupil.is_some()).to_le_bytes());
            for (k, value) in pupil.unwrap_or([f32::NAN; 2]).iter().enumerate() {
                put(GLINTS[eye] + 16 + 4 * k, &value.to_le_bytes());
            }
            for (k, value) in [20f32, 19.0, 0.0, 1.0].iter().enumerate() {
                put(SHAPES[eye] + 4 * k, &value.to_le_bytes());
            }
            put(EYES[eye] + APERTURE_AT, &2f32.to_le_bytes());
        }
        let file = fs::OpenOptions::new().create(true).write(true).truncate(false).open(path).unwrap();
        file.set_len(4096).unwrap();
        file.write_all_at(&bytes, 0).unwrap();
    }

    /// A folder of its own under the temporary one, removed when dropped.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("frameeyeosc-eyecam-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const NOW: u64 = 1_000_000_000_000;

    fn eyes(lid: f32) -> [TestEye; 2] {
        [TestEye::at(NOW, lid, 0.2), TestEye::at(NOW - 20_000_000, lid, 0.4)]
    }

    #[test]
    fn the_glint_part_is_read_where_eyecam_rec_writes_it_and_only_from_a_struct_that_has_it() {
        let dir = TempDir::new("glint");
        let path = dir.0.join("live");
        // A version 1 struct of 200 bytes (an older eyecam-rec): its values, no slip
        write_live(&path, &live_bytes(7, 1, true, eyes(0.8)));
        let mut reader = LiveReader::new(path.clone(), Instant::now());
        assert!(reader.check(Instant::now()).is_some());
        let live = reader.read(NOW).unwrap();
        assert_eq!((live.eyes[0].lid, live.slip), (0.8, [None, None]));
        // The same with the glint part after it (struct size 304, still version 1)
        let mut ext = [0u8; EXT_SIZE];
        ext[..STRUCT_SIZE].copy_from_slice(&live_bytes(7, 1, true, eyes(0.8)));
        let mut put = |offset: usize, value: &[u8]| ext[offset..offset + value.len()].copy_from_slice(value);
        put(8, &(EXT_SIZE as u32).to_le_bytes());
        put(200, &GLINT_VERSION.to_le_bytes());
        // Left: a pupil, tracked, template 3 taken at 123 ns, slip (1.5, -2.25), 4 of 5 glints matched
        put(208, &7u32.to_le_bytes());
        put(212, &3u32.to_le_bytes());
        put(216, &123u64.to_le_bytes());
        put(224, &201.5f32.to_le_bytes());
        put(228, &150.25f32.to_le_bytes());
        put(232, &1.5f32.to_le_bytes());
        put(236, &(-2.25f32).to_le_bytes());
        put(240, &4u32.to_le_bytes());
        put(244, &0u32.to_le_bytes());
        put(248, &5u32.to_le_bytes());
        // Right: no pupil, not tracked, no template yet
        put(256, &0u32.to_le_bytes());
        put(256 + 16, &f32::NAN.to_le_bytes());
        put(256 + 36, &9u32.to_le_bytes());
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&ext, 0).unwrap();
        let live = reader.read(NOW).unwrap();
        assert_eq!(
            live.slip[0],
            Some(CamSlip {
                time_ns: NOW,
                pupil: Some([201.5, 150.25]),
                tracked: true,
                template: Some((3, 123)),
                offset: [1.5, -2.25],
                matches: 4,
                since_good: 0,
                glints: 5,
            })
        );
        let right = live.slip[1].unwrap();
        assert_eq!((right.pupil, right.tracked, right.template, right.since_good), (None, false, None, 9));
        // An offset that isn't a number: not worked out
        file.write_all_at(&f32::NAN.to_le_bytes(), 232).unwrap();
        let left = reader.read(NOW).unwrap().slip[0].unwrap();
        assert_eq!((left.tracked, left.offset), (false, [0.0, 0.0]));
        file.write_all_at(&1.5f32.to_le_bytes(), 232).unwrap();
        // A stale eye has no slip either
        let live = reader.read(NOW + 2 * FRESH_NS).unwrap();
        assert_eq!(live.slip, [None, None]);
        // Version 0 in the glint part (not written): none
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&0u32.to_le_bytes(), 200).unwrap();
        assert_eq!(reader.read(NOW).unwrap().slip, [None, None]);
    }

    #[test]
    fn the_shape_part_is_read_where_eyecam_rec_writes_it_and_only_from_a_struct_that_has_it() {
        let dir = TempDir::new("shape");
        let path = dir.0.join("live");
        // The glint part only (struct size 304): no shape
        let mut ext = [0u8; SHAPE_SIZE];
        ext[..STRUCT_SIZE].copy_from_slice(&live_bytes(7, 1, true, eyes(0.8)));
        let mut put = |offset: usize, value: &[u8]| ext[offset..offset + value.len()].copy_from_slice(value);
        put(8, &(EXT_SIZE as u32).to_le_bytes());
        put(200, &GLINT_VERSION.to_le_bytes());
        put(56 + 64, &1.6f32.to_le_bytes());
        put(128 + 64, &f32::NAN.to_le_bytes());
        // ...with a shape part after it that the size does not cover yet
        put(304, &SHAPE_VERSION.to_le_bytes());
        put(308, &1u32.to_le_bytes());
        for (i, value) in [21.5f32, 19.0, 33.25, 1.0, f32::NAN, f32::NAN, f32::NAN, f32::NAN].iter().enumerate() {
            put(312 + 4 * i, &value.to_le_bytes());
        }
        write_live(&path, ext[..STRUCT_SIZE].try_into().unwrap());
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&ext, 0).unwrap();
        let mut reader = LiveReader::new(path.clone(), Instant::now());
        assert!(reader.check(Instant::now()).is_some());
        let live = reader.read(NOW).unwrap();
        assert!(live.slip[0].is_some());
        assert_eq!(live.shape, [None, None]);
        // Struct size 344: both eyes' shapes, the left picture turned upright, with each eye's aperture
        file.write_all_at(&(SHAPE_SIZE as u32).to_le_bytes(), 8).unwrap();
        let live = reader.read(NOW).unwrap();
        let left = live.shape[0].unwrap();
        assert_eq!((left.a, left.b, left.angle_deg, left.vis, left.aperture, left.flipped), (21.5, 19.0, 33.25, 1.0, 1.6, true));
        let right = live.shape[1].unwrap();
        assert!(right.a.is_nan() && right.aperture.is_nan() && !right.flipped);
        // A stale eye has none
        assert_eq!(reader.read(NOW + 2 * FRESH_NS).unwrap().shape, [None, None]);
        // Version 0 in the shape part (not written): none, the glint part still read
        file.write_all_at(&0u32.to_le_bytes(), 304).unwrap();
        let live = reader.read(NOW).unwrap();
        assert_eq!((live.shape, live.slip[0].is_some()), ([None, None], true));
    }

    #[test]
    fn the_lower_lid_part_is_read_only_from_a_struct_that_has_it_with_its_switch_on() {
        let dir = TempDir::new("lower");
        let path = dir.0.join("live");
        // The shape part only (struct size 344), with a lower-lid part after it that the size does not cover yet
        let mut ext = [0u8; LOWER_SIZE];
        ext[..STRUCT_SIZE].copy_from_slice(&live_bytes(7, 1, true, eyes(0.8)));
        let mut put = |offset: usize, value: &[u8]| ext[offset..offset + value.len()].copy_from_slice(value);
        put(8, &(SHAPE_SIZE as u32).to_le_bytes());
        put(200, &GLINT_VERSION.to_le_bytes());
        put(304, &SHAPE_VERSION.to_le_bytes());
        put(344, &LOWER_VERSION.to_le_bytes());
        put(352, &0.4f32.to_le_bytes());
        put(356, &f32::NAN.to_le_bytes());
        write_live(&path, ext[..STRUCT_SIZE].try_into().unwrap());
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&ext, 0).unwrap();
        let mut reader = LiveReader::new(path.clone(), Instant::now());
        assert!(reader.check(Instant::now()).is_some());
        let live = reader.read(NOW).unwrap();
        assert!(live.slip[0].is_some() && live.shape[0].is_some());
        assert_eq!(live.lower_lid, [None, None]);
        // Struct size 360: the left eye's raise; the right's NaN (eyecam-rec's switch off) is none
        file.write_all_at(&(LOWER_SIZE as u32).to_le_bytes(), 8).unwrap();
        let live = reader.read(NOW).unwrap();
        assert_eq!(live.lower_lid, [Some(0.4), None]);
        assert!(live.slip[0].is_some() && live.shape[0].is_some());
        // A stale eye has none
        assert_eq!(reader.read(NOW + 2 * FRESH_NS).unwrap().lower_lid, [None, None]);
        // Version 0 in the lower-lid part (not written): none, the other parts still read
        file.write_all_at(&0u32.to_le_bytes(), 344).unwrap();
        let live = reader.read(NOW).unwrap();
        assert_eq!((live.lower_lid, live.shape[0].is_some()), ([None, None], true));
    }

    #[test]
    fn the_glint_points_part_is_read_only_from_a_struct_that_has_it_on_frames_that_looked() {
        let dir = TempDir::new("points");
        let path = dir.0.join("live");
        // Everything up to the iris part (struct size 376), with a glint points part after it that the size does not
        // cover yet
        let mut ext = [0u8; POINTS_SIZE];
        ext[..STRUCT_SIZE].copy_from_slice(&live_bytes(7, 1, true, eyes(0.8)));
        let mut put = |offset: usize, value: &[u8]| ext[offset..offset + value.len()].copy_from_slice(value);
        put(8, &376u32.to_le_bytes());
        put(200, &GLINT_VERSION.to_le_bytes());
        put(304, &SHAPE_VERSION.to_le_bytes());
        put(344, &LOWER_VERSION.to_le_bytes());
        put(376, &POINTS_VERSION.to_le_bytes());
        // The left eye looked: two glints (and a third slot that isn't a number, past the count anyway)
        put(384, &1u32.to_le_bytes());
        put(388, &2u32.to_le_bytes());
        put(392, &55.5f32.to_le_bytes());
        put(396, &0.97f32.to_le_bytes());
        for (k, v) in [190.5f32, 140.25, 6.0, 191.0, 155.5, 4.0, f32::NAN, f32::NAN, f32::NAN].iter().enumerate() {
            put(400 + 4 * k, &v.to_le_bytes());
        }
        // The right eye did not look (flags 0), whatever its count says
        put(520, &0u32.to_le_bytes());
        put(524, &3u32.to_le_bytes());
        write_live(&path, ext[..STRUCT_SIZE].try_into().unwrap());
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&ext, 0).unwrap();
        let mut reader = LiveReader::new(path.clone(), Instant::now());
        assert!(reader.check(Instant::now()).is_some());
        let live = reader.read(NOW).unwrap();
        assert!(live.slip[0].is_some() && live.shape[0].is_some());
        assert_eq!(live.points, [None, None]);
        // Struct size 656: the left eye's glints
        file.write_all_at(&(POINTS_SIZE as u32).to_le_bytes(), 8).unwrap();
        let live = reader.read(NOW).unwrap();
        let left = live.points[0].expect("the left eye's glints");
        assert_eq!((left.time_ns, left.r_used, left.pupil_vis, left.count), (NOW, 55.5, 0.97, 2));
        assert_eq!(left.glints(), &[[190.5, 140.25, 6.0], [191.0, 155.5, 4.0]]);
        assert_eq!(live.points[1], None);
        assert!(live.slip[0].is_some() && live.shape[0].is_some());
        // A count past the glints that are numbers stops at them; one past POINT_MAX at POINT_MAX
        file.write_all_at(&5u32.to_le_bytes(), 388).unwrap();
        assert_eq!(reader.read(NOW).unwrap().points[0].unwrap().count, 2);
        file.write_all_at(&99u32.to_le_bytes(), 388).unwrap();
        assert_eq!(reader.read(NOW).unwrap().points[0].unwrap().count, 2);
        // A stale eye has none
        assert_eq!(reader.read(NOW + 2 * FRESH_NS).unwrap().points, [None, None]);
        // Version 0 (not written): none, the other parts still read
        file.write_all_at(&0u32.to_le_bytes(), 376).unwrap();
        let live = reader.read(NOW).unwrap();
        assert_eq!((live.points, live.shape[0].is_some()), ([None, None], true));
    }

    #[test]
    fn values_are_read_where_eyecam_rec_writes_them() {
        let record = parse(&live_bytes(4242, 3, true, eyes(0.9))).unwrap();
        assert_eq!(record.writer, (4242, 4_242_000));
        assert_eq!((record.calib_state, record.recalib_suggested, record.live), (3, false, true));
        let expected = Eye {
            time_ns: NOW,
            valid: true,
            closed: false,
            lid: 0.9,
            wide: (0.9 - 0.75) / 0.25,
            squint: 0.2,
            pupil_mm: 4.0,
            pupil_dilation: 0.5,
            confidence: 0.9,
        };
        assert_eq!(record.eyes[0], expected);
        let mut shut = eyes(0.1);
        shut[1].closed = true;
        assert_eq!(parse(&live_bytes(1, 1, true, shut)).unwrap().eyes.map(|eye| eye.closed), [false, true]);
        assert_eq!((record.eyes[1].time_ns, record.eyes[1].squint), (NOW - 20_000_000, 0.4));
        let mut bytes = live_bytes(1, 1, true, eyes(0.9));
        bytes[48] = 1;
        assert!(parse(&bytes).unwrap().recalib_suggested);
        // A larger struct (a later version that only adds to it) is fine
        bytes[8..12].copy_from_slice(&256u32.to_le_bytes());
        assert!(parse(&bytes).is_ok());
    }

    #[test]
    fn a_header_it_does_not_know_is_refused() {
        let good = live_bytes(1, 1, true, eyes(0.9));
        let with = |offset: usize, value: u32| {
            let mut bytes = good;
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            parse(&bytes)
        };
        assert_eq!(with(0, 0), Err("not eyecam-rec's live values (magic 0x00000000)".into()));
        assert_eq!(with(4, 2), Err("unsupported version 2; supported: 1".into()));
        assert_eq!(with(8, 199), Err("too small a struct (199 bytes)".into()));
        // "EYCM" in the file
        assert_eq!(&good[..4], b"EYCM");
    }

    #[test]
    fn a_copy_made_while_being_written_is_tried_again() {
        // Odd: being written. Retried, and given up after MAX_TRIES
        let looks = Cell::new(0);
        let copies = Cell::new(0);
        let seq = || {
            looks.set(looks.get() + 1);
            3
        };
        assert_eq!(read_consistent(seq, || copies.set(copies.get() + 1)), None);
        assert_eq!((looks.get(), copies.get()), (MAX_TRIES, 0));
        // Written to during the copy (seq moved on): copied again
        let values = [2, 4, 4, 4];
        let at = Cell::new(0);
        let copies = Cell::new(0);
        let seq = || {
            at.set(at.get() + 1);
            values[at.get() - 1]
        };
        let copy = || {
            copies.set(copies.get() + 1);
            copies.get()
        };
        assert_eq!(read_consistent(seq, copy), Some(2));
        // Odd first, then done
        let values = [5, 6, 6];
        let at = Cell::new(0);
        let seq = || {
            at.set(at.get() + 1);
            values[at.get() - 1]
        };
        assert_eq!(read_consistent(seq, || "copy"), Some("copy"));
        assert_eq!(at.get(), 3);
    }

    #[test]
    fn only_fresh_values_of_a_running_eyecam_rec_count() {
        let live = |live: bool, eyes: [TestEye; 2], now: u64| {
            Live::new(&parse(&live_bytes(1, 1, live, eyes)).unwrap(), now, [FRESH_NS; 2])
        };
        // The right eye 20 ms old
        let values = live(true, eyes(0.9), NOW);
        assert_eq!(values.fresh, [true, true]);
        assert!(values.present());
        // 100 ms is still fresh, a little more is not
        assert_eq!(live(true, eyes(0.9), NOW + 80_000_000).fresh, [true, true]);
        assert_eq!(live(true, eyes(0.9), NOW + 90_000_000).fresh, [true, false]);
        let stale = live(true, eyes(0.9), NOW + 200_000_000);
        assert_eq!(stale.fresh, [false; 2]);
        assert!(!stale.present());
        // Stamped in the future beyond rounding: not trusted
        assert_eq!(live(true, eyes(0.9), NOW - 3_000_000).fresh, [true; 2]);
        assert_eq!(live(true, eyes(0.9), NOW - 10_000_000).fresh, [false, true]);
        // Stopped (live 0), or an eye not valid
        assert!(!live(false, eyes(0.9), NOW).present());
        let mut one = eyes(0.9);
        one[1].valid = false;
        assert_eq!(live(true, one, NOW).fresh, [true, false]);
        // Never written
        assert_eq!(live(true, [TestEye { time_ns: 0, ..one[0] }; 2], NOW).fresh, [false; 2]);
    }

    #[test]
    fn slow_eye_cameras_keep_their_values_fresh_for_two_frames() {
        let mut gaps = FrameGaps::default();
        assert_eq!(gaps.fresh_ns(), FRESH_NS);
        // 90 frames a second (11.1 ms apart), read several times per frame: 100 ms as before
        for k in 0..20u64 {
            for _ in 0..3 {
                gaps.note(NOW + k * 11_111_111);
            }
        }
        assert_eq!(gaps.fresh_ns(), FRESH_NS);
        // 15 frames a second (66.7 ms apart): two frames, 133 ms
        let mut slow = FrameGaps::default();
        for k in 0..20u64 {
            slow.note(NOW + k * 66_666_667);
        }
        assert_eq!(slow.fresh_ns(), 133_333_334);
        assert_eq!((gaps.frame_ns(), slow.frame_ns()), (11_111_111, 66_666_667));
        assert_eq!(FrameGaps::default().frame_ns(), 0);
        // A pause of a second or more is not a frame interval
        slow.note(NOW + 60_000_000_000);
        assert_eq!(slow.fresh_ns(), 133_333_334);
        // Through the reader: a value 120 ms old is still used at 15 frames a second
        let dir = TempDir::new("slow");
        let path = dir.0.join("live");
        let start = Instant::now();
        let mut reader = LiveReader::new(path.clone(), start);
        let mut values = None;
        for k in 0..10u64 {
            let at = NOW + k * 66_666_667;
            write_live(&path, &live_bytes(1, 1, true, [TestEye::at(at, 0.9, 0.0); 2]));
            if k == 0 {
                reader.check(start);
            }
            values = reader.read(at + 120_000_000);
        }
        assert_eq!(values.unwrap().fresh, [true; 2]);
        assert_eq!(values.unwrap().frame_ns, [66_666_667; 2]);
        assert_eq!(reader.read(NOW + 9 * 66_666_667 + 140_000_000).unwrap().fresh, [false; 2]);
    }

    #[test]
    fn eyelids_need_a_wear_calibration_and_pupils_only_fresh_values() {
        let live = |calib_state: u32, eyes: [TestEye; 2]| {
            Live::new(&parse(&live_bytes(1, calib_state, true, eyes)).unwrap(), NOW, [FRESH_NS; 2])
        };
        for (calib_state, lids) in [(0, false), (1, true), (2, false), (3, true), (4, true), (6, true)] {
            let values = live(calib_state, eyes(0.9));
            assert_eq!(values.lids_usable(), [lids; 2], "{calib_state}");
            assert_eq!(values.pupil_usable(), [true; 2], "{calib_state}");
        }
        // How far open: only with the user calibration and the wear's levels both
        for (calib_state, measured) in [(0, false), (1, false), (3, false), (5, false), (6, true), (7, true)] {
            assert_eq!(live(calib_state, eyes(0.9)).lids_measured(), measured, "{calib_state}");
        }
        // Each needs its own numbers
        let mut odd = eyes(f32::NAN);
        odd[1].pupil_mm = f32::INFINITY;
        let values = live(1, odd);
        assert_eq!(values.lids_usable(), [false, false]);
        assert_eq!(values.pupil_usable(), [true, false]);
        // Neither from a stale eye
        let values = Live::new(&parse(&live_bytes(1, 1, true, eyes(0.9))).unwrap(), NOW + 95_000_000, [FRESH_NS; 2]);
        assert_eq!((values.lids_usable(), values.pupil_usable()), ([true, false], [true, false]));
    }

    #[test]
    fn the_reader_opens_follows_and_reopens_the_file() {
        let dir = TempDir::new("reader");
        let path = dir.0.join("live");
        let start = Instant::now();
        let mut reader = LiveReader::new(path.clone(), start);
        // Not there: said once, tried again each second
        let line = reader.check(start).unwrap();
        assert!(line.starts_with("No eye-camera values from") && line.contains("No such file"), "{line}");
        assert!(!reader.opened() && reader.read(NOW).is_none());
        assert_eq!(reader.check(start + Duration::from_millis(500)), None);
        assert_eq!(reader.check(start + Duration::from_secs(1)), None);
        // There but not right: opened, with the reason
        write_live(&path, &[0u8; STRUCT_SIZE]);
        let line = reader.check(start + Duration::from_secs(2)).unwrap();
        assert!(line.contains("magic 0x00000000"), "{line}");
        assert!(reader.opened() && reader.error().unwrap().contains("magic"));
        // Right: read without opening it again, and every write shows at once
        write_live(&path, &live_bytes(10, 1, true, eyes(0.9)));
        let line = reader.check(start + Duration::from_secs(3)).unwrap();
        assert!(line.starts_with("Reading eye-camera values from") && line.ends_with("(eyecam-rec pid 10)"), "{line}");
        assert_eq!(reader.error(), None);
        assert_eq!(reader.read(NOW).unwrap().eyes[0].lid, 0.9);
        write_live(&path, &live_bytes(10, 1, true, eyes(0.95)));
        assert_eq!(reader.read(NOW).unwrap().eyes[0].lid, 0.95);
        assert_eq!(reader.check(start + Duration::from_secs(4)), None);
        // Another eyecam-rec in the same file: still read, and opened again at the next check
        write_live(&path, &live_bytes(11, 1, true, eyes(0.8)));
        assert_eq!(reader.read(NOW).unwrap().eyes[0].lid, 0.8);
        assert_eq!(reader.check(start + Duration::from_millis(4500)), None);
        assert!(reader.check(start + Duration::from_secs(5)).unwrap().ends_with("(eyecam-rec pid 11)"));
        // Replaced by a new file: opened again at the next check
        let next = dir.0.join("live.new");
        write_live(&next, &live_bytes(12, 1, true, eyes(0.85)));
        fs::rename(&next, &path).unwrap();
        assert_eq!(reader.read(NOW).unwrap().eyes[0].lid, 0.8);
        assert!(reader.check(start + Duration::from_secs(6)).unwrap().ends_with("(eyecam-rec pid 12)"));
        assert_eq!(reader.read(NOW).unwrap().eyes[0].lid, 0.85);
        // Rewritten as something else: let go at once, and why is said at the next check
        let mut bytes = live_bytes(12, 1, true, eyes(0.85));
        bytes[4] = 9;
        write_live(&path, &bytes);
        assert!(reader.read(NOW).is_none() && reader.read(NOW).is_none());
        assert!(reader.check(start + Duration::from_secs(7)).unwrap().contains("unsupported version 9"));
        // Gone: not opened
        fs::remove_file(&path).unwrap();
        assert!(reader.check(start + Duration::from_secs(8)).unwrap().contains("No such file"));
        assert!(!reader.opened());
    }

    #[test]
    fn only_a_regular_file_is_opened_and_never_waited_for() {
        let dir = TempDir::new("kinds");
        let start = Instant::now();
        // A FIFO in its place: refused at once (a blocking open would wait for a writer forever)
        let fifo = dir.0.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let mut reader = LiveReader::new(fifo, start);
        let line = reader.check(start).unwrap();
        assert!(line.contains("not a regular file"), "{line}");
        assert!(reader.read(NOW).is_none());
        // A symlink to a good file: not followed
        let real = dir.0.join("real");
        write_live(&real, &live_bytes(10, 1, true, eyes(0.9)));
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut reader = LiveReader::new(link, start);
        assert!(reader.check(start).unwrap().starts_with("No eye-camera values from"));
        assert!(!reader.opened() && reader.read(NOW).is_none());
        // A directory: not a regular file either
        let mut reader = LiveReader::new(dir.0.clone(), start);
        assert!(reader.check(start).unwrap().contains("not a regular file"));
        // The good file itself: read
        let mut reader = LiveReader::new(real, start);
        assert!(reader.check(start).unwrap().starts_with("Reading eye-camera values from"));
        assert_eq!(reader.read(NOW).unwrap().eyes[0].lid, 0.9);
    }

    #[test]
    fn the_file_is_never_written() {
        let dir = TempDir::new("readonly");
        let path = dir.0.join("live");
        let bytes = live_bytes(10, 1, true, eyes(0.9));
        write_live(&path, &bytes);
        // Read-only to its owner too, as far as opening goes
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o444);
        fs::set_permissions(&path, permissions).unwrap();
        let mut reader = LiveReader::new(path.clone(), Instant::now());
        assert!(reader.check(Instant::now()).unwrap().starts_with("Reading"));
        for _ in 0..10 {
            reader.read(NOW).unwrap();
        }
        let written = fs::read(&path).unwrap();
        assert_eq!(written[..STRUCT_SIZE], bytes);
        assert!(written[STRUCT_SIZE..].iter().all(|byte| *byte == 0));
    }
}

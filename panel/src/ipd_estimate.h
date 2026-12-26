// The wearer's IPD (the distance between the pupils) from the eye cameras, and what to tell them to set the headset's
// IPD dial to (ipd::Guide; "Measure IPD", ipd_screen.h).
//
// The geometry: the headset's factory eye-camera calibration (/persist/eyetracking.json, only read) gives each eye
// camera's lens (focal lengths, centre, distortion) and its place and turn in the head frame (+x right, +y up, +z back,
// millimetres; the lenses' axes at x = -IPD / 2 and +IPD / 2). The cameras ride on the lenses: the file's two extra
// calibrations (ipdData) put them exactly 10.0 mm further apart, taken here as 10 mm of the dial (kIpdDataLoMm,
// kIpdDataHiMm: the one guess every wearer shares), so each camera's place follows from the IPD SteamVR says is set.
//
// Each frame: the pupil centre (eyecam-rec's live file, ipd::parseLive) undistorted to a ray from that camera, and its
// distance along the ray from the iris's apparent radius in that frame (kIrisRadiusMm across a population: the
// distance is focal length x kIrisRadiusMm / radius px). The camera looks at its eye from below the nose side at about
// 45 degrees, so a pupil further back and one further out move it the same way in the picture: the distance is what
// tells them apart. The pupils are looked at on a dot straight ahead (the eyes turned in for it a little,
// nearCorrectionMm).
//
// On the guest eye test's recordings (2026-12-10; eyecam-rec's replay, the settle minute and the five centre dots;
// with kIpdDataLoMm 1.3 mm higher, before a ruler moved it): one wearer's 5 s windows within 0.9 mm of each other; a
// second wearer's two sessions minutes apart 0.7 mm apart (windows within 2.8 mm). Error: about 1 mm between sessions
// and windows, about 1.3 mm from iris sizes (4% across people), and the shared guess (pinned to one wearer's ruler so
// far). On the Frame the dial's narrow side read wrong at first (with the dial about 4 mm narrower than the eyes the
// estimate came out about 16 mm narrow; about 6 mm narrower, too few frames): eyecam's iris radius took the lids' edges
// there (feat.rs IRIS_GROUP_SHARE). Since that fix the 2026-12-13 dial recording replays within 0.7 mm of the ruler
// with the dial held from about 6 mm narrower than the eyes to about 6 mm wider (ipd_screen.h kFarOffMm). A
// fixed eye relief instead of the iris (the plain picture offset) put two wearers about 3 mm further apart than the
// iris did: most of the shift of the second wearer's pupils in the picture is that they sit further back.
//
// Nothing here talks to OpenVR or cairo (ipd-test).
#pragma once

#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <deque>
#include <string>

namespace ipd {

/** A point or direction (head frame, mm). */
struct Vec3 {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

/** The factory calibration's file. */
constexpr const char* kGeometryPath = "/persist/eyetracking.json";
/** The one guess every wearer's estimate shares: the dial setting the file's first extra calibration (ipdData[0]) was
 *  taken at (mm), the second (ipdData[1]) taken kIpdDataSpanMm wider (its cameras are 10.0 mm further apart). Nothing
 *  in the file says it. Should an estimate read e mm wider than the wearer's IPD measured with a ruler, this is e mm
 *  too low: raise it by e and every estimate reads e mm narrower (the cameras are placed as for a setting e mm
 *  narrower; ipd-test checks the 1:1). First taken as 60 (Valve's target range 60-70 mm); on the Frame (2026-12-11)
 *  one wearer, measured five times with the dial at their ruler's IPD and up to about 6 mm wider, read 0.8-2.0 mm
 *  narrower than the ruler with it, 1.3 mm on average, so it is 1.3 mm lower. */
constexpr double kIpdDataLoMm = 58.7;
/** ...and how much wider the second was taken (mm). */
constexpr double kIpdDataSpanMm = 10.0;
constexpr double kIpdDataHiMm = kIpdDataLoMm + kIpdDataSpanMm;
/** The iris's radius across a population (mm; 11.7 mm across, about 4% between people). */
constexpr double kIrisRadiusMm = 5.85;
/** From the eye's centre of rotation to its pupil (mm; the eyeball gaze's R_PUPIL). */
constexpr double kPupilRadiusMm = 10.5;
/** The dial's ends (mm; measured 57.6-69.6): a wider estimate is told as the nearest end. */
constexpr int kDialMinMm = 58;
constexpr int kDialMaxMm = 70;

/** One eye camera from the factory calibration. */
struct Camera {
    double fx = 0.0;
    double fy = 0.0;
    double cx = 0.0;
    double cy = 0.0;
    double dist[5] = {0, 0, 0, 0, 0};  ///< k1, k2, p1, p2, k3
    Vec3 axes[3];                      ///< the camera's x, y and z axes in the head frame
    Vec3 posLo;                        ///< its place at kIpdDataLoMm (mm, head frame)
    Vec3 posHi;                        ///< ...and at kIpdDataHiMm
    double rows = 400.0;               ///< the picture's height (px)
};

/** Both eye cameras (0 = left eye, 1 = right). */
struct Geometry {
    Camera eye[2];
};

/**
 * The geometry from the factory calibration's JSON: etCamCalib.left / .right (fx, fy, cx, cy, dist[5], ny,
 * headFromCamera.plus_x / plus_z) and ipdData[0] / [1] (headFromCamL / headFromCamR .headFromCamera.position). Nothing
 * else in the file is read or kept.
 * @param json the file's text
 * @param out the geometry
 * @param error why not
 * @return false if something needed is missing or makes no sense
 */
bool parseGeometry(const std::string& json, Geometry& out, std::string& error);

/**
 * The geometry from the file.
 * @param path kGeometryPath
 * @param out the geometry
 * @param error why not
 * @return false if unreadable or parseGeometry refused it
 */
bool loadGeometry(const std::string& path, Geometry& out, std::string& error);

/**
 * Where a camera is with the dial at a setting (along the line through its two ipdData places).
 * @param camera the camera
 * @param ipdMm the setting (mm)
 * @return its place (head frame, mm)
 */
Vec3 cameraPosition(const Camera& camera, double ipdMm);

/**
 * A pixel of the sensor's picture in undistorted normalised coordinates (eyeball.rs Camera::undistort).
 * @param camera the camera
 * @param u column (px)
 * @param v row (px)
 * @return x, y
 */
std::array<double, 2> undistort(const Camera& camera, double u, double v);

/**
 * Where a pupil is: its centre's ray from the camera, as far along it as the iris's radius says.
 * @param camera the eye's camera
 * @param px the pupil centre's column (px, as eyecam-rec gives it)
 * @param py its row
 * @param flipped the picture was turned upright (flipped top to bottom from the sensor's; the left eye's)
 * @param irisPx the iris's radius in that frame (px)
 * @param ipdMm the dial's setting then (mm)
 * @param out the pupil (head frame, mm)
 * @return false without a usable pupil or radius
 */
bool pupilPosition(const Camera& camera, double px, double py, bool flipped, double irisPx, double ipdMm, Vec3& out);

/**
 * How much nearer each other both pupils are looking at a dot straight ahead than looking far (mm, both together):
 * each eye turns in by atan(IPD / 2 / distance) about its centre of rotation.
 * @param ipdMm about the IPD (mm)
 * @param distanceM the dot's distance (m)
 * @return the correction to add (mm)
 */
double nearCorrectionMm(double ipdMm, double distanceM);

/** One eye's values from eyecam-rec's live file (its glint, shape and iris parts). */
struct LiveEye {
    uint64_t frameCount = 0;  ///< frames processed for this eye (a new frame: it changed)
    uint64_t tMonoNs = 0;     ///< that frame's capture time (CLOCK_MONOTONIC ns)
    bool valid = false;       ///< the values describe that frame
    bool pupil = false;       ///< a pupil in that frame (glint flags bit 0)
    bool flipped = false;     ///< the picture was turned upright
    double pupilX = NAN;      ///< the pupil centre (px)
    double pupilY = NAN;
    double irisPx = NAN;      ///< the iris's radius measured in that frame (px; NaN when not measured)
    double radiusPx = NAN;    ///< eyecam's running limbus radius then (px; the limbus part's limbus_ref, the median of
                              ///< its last 30 s of the frames where both of its limbus rules agreed; from an eyecam-rec
                              ///< without that part the glint points part's r_used, its running iris radius; NaN
                              ///< without either)
};

/** eyecam-rec's live file: what the IPD estimate reads. */
struct LiveSnapshot {
    bool live = false;  ///< live processing on
    LiveEye eye[2];
};

/** The live file's struct size with its iris part (eyecam's liveshm.rs). */
constexpr size_t kLiveSizeWithIris = 376;
/** ...and with its glint points part after that (LiveEye::radiusPx from an eyecam-rec without the limbus part). */
constexpr size_t kLiveSizeWithPoints = 656;
/** ...and with its limbus part after that (LiveEye::radiusPx). */
constexpr size_t kLiveSizeWithLimbus = 672;

/**
 * The values from a consistent copy of the live file's first bytes (eyecam's README, "live shared memory").
 * @param bytes the copy
 * @param size how many bytes it holds
 * @param out the values
 * @param error why not (an older eyecam-rec without the iris part, not the file, ...)
 * @return false if they can't be used
 */
bool parseLive(const uint8_t* bytes, size_t size, LiveSnapshot& out, std::string& error);

/** Reads eyecam-rec's live file (O_RDONLY + mmap; never writes; seqlock), for the panel's loop. */
class LiveReader {
public:
    LiveReader() = default;
    ~LiveReader();
    LiveReader(const LiveReader&) = delete;
    LiveReader& operator=(const LiveReader&) = delete;

    /**
     * A consistent copy of the file's values, opening (or reopening, after eyecam-rec started again) it as needed.
     * @param path the file (eyecam's run folder + "/live")
     * @param out the values
     * @param error why not
     * @return false if there is none to read now
     */
    bool read(const std::string& path, LiveSnapshot& out, std::string& error);

    /** Let go of the file. */
    void close();

private:
    int fd_ = -1;
    void* map_ = nullptr;
    unsigned long inode_ = 0;
};

/** Why there is no estimate yet. */
enum class Why {
    Ready,        ///< there is one
    TooFew,       ///< too few frames with a pupil and an iris in either eye
    Unsteady,     ///< the two halves of the window disagree, or an eye's pupils spread too far
    Implausible,  ///< the pupils came out where no eye sits (a wrong pupil, a wrong geometry)
    IrisOff,      ///< most of an eye's frames' iris radius far from eyecam's running one (kMinKeptShare)
};

/** The estimate. */
/** What a frame's pupil was placed from, for the log (NaN: not given). */
struct Detail {
    double px = NAN;          ///< the pupil centre in the picture (px, as eyecam-rec gives it)
    double py = NAN;
    double irisPx = NAN;      ///< the iris's radius (px)
    double distanceMm = NAN;  ///< the pupil's distance from the camera that gives (mm)
    double cameraX = NAN;     ///< the camera's place sideways (head frame, mm) at the dial's setting then
    double radiusPx = NAN;    ///< eyecam's running iris radius then (px; LiveEye::radiusPx)
};

/**
 * A frame's detail (pupilPosition's own numbers).
 * @param camera the eye's camera
 * @param px the pupil centre (px)
 * @param py ...
 * @param irisPx the iris's radius (px)
 * @param ipdMm the dial's setting (mm)
 * @param radiusPx eyecam's running iris radius then (px; NaN: not given, the frame counts whatever its radius)
 * @return it
 */
Detail detailOf(const Camera& camera, double px, double py, double irisPx, double ipdMm, double radiusPx = NAN);

struct Estimate {
    Why why = Why::TooFew;
    double mm = NAN;              ///< the IPD (mm, looking far)
    int frames[2] = {0, 0};       ///< frames used per eye (their iris radius near the running one, kRunningShare)
    int seen[2] = {0, 0};         ///< ...of these in the window
    double halvesMm = NAN;        ///< the two halves' IPDs apart (mm)
    double spreadMm[2] = {NAN, NAN};  ///< each eye's pupils' spread sideways (interquartile range, mm)
    Vec3 pupil[2];                ///< each eye's pupil (medians, head frame, mm)
    Detail detail[2];             ///< each eye's frames' details (medians; NaN where none were given; with IrisOff
                                  ///< over all the window's frames, for the log)
};

/**
 * An estimate's numbers per eye for the log: "L x -31.2 (camera -11.8, 33.1 mm at iris 49.6 px (running 50.2) in 412 of
 * 560 frames, pupil 182/201 px) R ...".
 * @param e the estimate
 * @return the text
 */
std::string detailText(const Estimate& e);

/** An eye's frame counts only with its iris radius within this share of eyecam's running radius then (LiveEye::radiusPx:
 *  its running limbus radius, the median of its last 30 s of the frames where both of its limbus rules agreed; the
 *  running iris radius from an eyecam-rec before 2026-12-21; without either every frame counts). eyecam's radius of a frame is the
 *  largest group of its iris rays (feat.rs IRIS_GROUP_SHARE); on a frame where few of the rays reach the limbus (a lid
 *  over it, a dim side) that group can be 4 or 5 rays on the lids' or the lens's edges instead, 1.5 to 2 times as wide
 *  (or narrower), for seconds at a time. Such frames put the pupil nearer the camera: on one wear, measured twice in a
 *  row, the frames used read the radius about 1.3 times the running one and the estimate came out about 4 mm narrower
 *  than a measurement later that day. On a recording of the dot looked at with the headset untouched, about half of the
 *  frames with 4 rays read far wider, while those with 7 or more and the running radius stayed within a few %; with
 *  only its frames of 4 or 5 rays the 8 s windows spread over about 6 mm, with this share about 1.3 mm. The share
 *  leaves room for a running radius catching up with a turned dial (about 7% off just after a 2 mm turn) and for a
 *  wearer whose radii spread widely (their median up to about 8% below the running one). Replayed, measurements
 *  started every second moved by at most 0.2 mm on the dial recording and on one wearer's session; on another wearer's
 *  two sessions one moved by 1.6 mm (its window had taken wide frames), the rest by at most 0.3 mm. */
constexpr double kRunningShare = 0.2;
/** Fewer of an eye's frames than this share of those in the window within kRunningShare: no estimate (Why::IrisOff),
 *  the running radius itself is off. It is a median of measured frames (4 rays or more) over 30 s, so wrong
 *  frames for more than half of that would move it onto them, and frames read right would be the ones left out. On the
 *  replays (2026-12-10, 2026-12-13, and eyecam's own logs of four 2026-12-15 recordings) it sat 20% or more from the
 *  median radius of the frames with 7 or more rays (their last 30 s) for 0 s on every recording of the dot or of the
 *  slip check, for 3 and 9 s at the start of two sessions that began from another wearer's radius, and for 15 s while
 *  one wearer looked up with the lids half shut and squinting (the 7-ray frames' radius itself smaller there). */
constexpr double kMinKeptShare = 0.5;
/** Fewest frames per eye in each half of the window. */
constexpr int kMinHalfFrames = 30;
/** The two halves' IPDs at most this far apart (mm). */
constexpr double kMaxHalvesMm = 1.0;
/** An eye's pupils' sideways spread at most this (mm, interquartile range). */
constexpr double kMaxSpreadMm = 2.0;
/** Where a pupil can be (head frame, mm): sideways from the middle, up / down, and back from the head's origin. */
constexpr double kPupilXMinMm = 22.0;
constexpr double kPupilXMaxMm = 42.0;
constexpr double kPupilYMaxMm = 12.0;
constexpr double kPupilZMinMm = -8.0;
constexpr double kPupilZMaxMm = 24.0;

/** The pupils over time, and the IPD from them. */
class Estimator {
public:
    /** Forget every frame. */
    void reset();

    /**
     * Add a frame's pupil.
     * @param eye 0 left, 1 right
     * @param t its time (s)
     * @param pupil where it was (head frame, mm)
     */
    void add(int eye, double t, const Vec3& pupil);

    /**
     * Add a frame's pupil with what it was placed from (its medians come with the estimate, for the log).
     * @param eye 0 left, 1 right
     * @param t its time (s)
     * @param pupil where it was (head frame, mm)
     * @param detail what it was placed from
     */
    void add(int eye, double t, const Vec3& pupil, const Detail& detail);

    /**
     * The estimate over the last windowSec seconds (all frames kept for an infinite window): each eye's median pupil,
     * its two halves (by time) for steadiness, and the eyes turned in for a dot distanceM away.
     * @param now the time (s)
     * @param windowSec how far back
     * @param distanceM the dot's distance (m)
     * @param minSpanSec the frames must span at least this long (s; else TooFew)
     * @return the estimate (why says if it is usable)
     */
    Estimate estimate(double now, double windowSec, double distanceM, double minSpanSec = 0.0) const;

    /**
     * Drop frames older than this.
     * @param before the time (s)
     */
    void dropBefore(double before);

    /** @return frames kept for an eye */
    size_t size(int eye) const { return eyes_[eye].size(); }

private:
    struct Point {
        double t;
        Vec3 p;
        Detail d;
    };
    std::deque<Point> eyes_[2];
};

/** What the guide says now. */
enum class Say {
    Nothing,
    Advise,  ///< "set the IPD to N mm" (cueName(target))
    Ok,      ///< "the IPD as it is is fine" (kCueOk)
    Matched, ///< the dial reached the target (kCueMatched)
};

/** The spoken clips (WAVs of these names in the guest test's voice folder). */
constexpr const char* kCueOk = "ipd_ok";
constexpr const char* kCueMatched = "ipd_match";

/**
 * The clip that says a target.
 * @param mm the target (kDialMinMm..kDialMaxMm)
 * @return "ipd_61"
 */
std::string cueName(int mm);

/** A setting this close to the target counts as on it (mm)... */
constexpr double kMatchMm = 0.5;
/** ...and, once another setting was asked for, one this close to the estimate is near enough (mm). */
constexpr double kOkMm = 1.0;
/** The setting this close to the estimate when a result comes (mm) is fine as it is: no other one is asked for. How the
 *  headset sits puts every result of a wear off by much the same, and measuring again without taking it off doesn't take
 *  that away. Over 12 wears of one person (recordings and logs, 2026-11-29 to 12-26, against a ruler) they were about
 *  1 mm off (root mean square), at most 1.6; ten results in one wear would still be about 0.9 off. Twice that 1 mm. */
constexpr double kFineMm = 2.0;
/** ...and it stops being that once it was turned this much further off (mm; the dial's wobble at the limit isn't). */
constexpr double kFineLeaveMm = 0.3;

/**
 * What to tell the wearer, from the estimate and the dial's setting: once the estimate is ready, the target (the
 * estimate rounded to whole mm, kept to the dial's ends) is said once ("set it to N mm", or "it is fine" when the
 * setting is within kFineMm of the estimate, or what update was told instead); once the setting comes within kMatchMm
 * of it, "matched" is said once (after "it is fine" only if it was turned away, kFineLeaveMm). The target is not
 * changed after it was said.
 */
class Guide {
public:
    /** Start over (nothing said yet). */
    void reset();

    /**
     * Move on.
     * @param estimate the estimate now
     * @param settingMm the dial's setting now (mm; NaN when SteamVR doesn't say)
     * @param fineMm a setting this close to the estimate is fine as it is (mm)
     * @return what to say now
     */
    Say update(const Estimate& estimate, double settingMm, double fineMm = kFineMm);

    /** @return a target was said */
    bool advised() const { return target_ > 0; }
    /** @return the target (mm; 0 before one was said) */
    int target() const { return target_; }
    /** @return the estimate the target came from (mm) */
    double estimateMm() const { return estimateMm_; }
    /** @return the setting is on the target now */
    bool matched() const { return matchedNow_; }
    /** @return the setting was already near enough when it was said, and hasn't been turned away since (kFineLeaveMm) */
    bool okAsIs() const { return okAsIs_; }
    /** @return the setting has been on the target since it was said (or was all along) */
    bool everMatched() const { return matchedSaid_; }
    /** @return the estimate the target came from */
    const Estimate& advisedFrom() const { return from_; }

private:
    Estimate from_;
    int target_ = 0;
    double estimateMm_ = NAN;
    double fineMm_ = kFineMm;
    bool okAsIs_ = false;
    bool matchedSaid_ = false;
    bool matchedNow_ = false;
};

/**
 * Why there is no estimate, in words for the logs.
 * @param why the reason
 * @return "too few frames", ...
 */
const char* whyName(Why why);

/**
 * The target for an estimate: rounded to whole mm, kept to the dial's ends.
 * @param mm the estimate
 * @return kDialMinMm..kDialMaxMm
 */
int targetMm(double mm);

}  // namespace ipd

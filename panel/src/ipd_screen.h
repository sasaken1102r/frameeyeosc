// "Measure IPD" (the Eye fit tab, beside "Fit again"; for every wearer): its own screen, apart from the eye fit. A dot
// straight ahead, fixed to the headset kDotDistanceM away, with a line under it; after kSkipSec (the eyes arriving on
// it) the eye cameras' frames are gathered (ipd_estimate.h) until a window of them is steady, then the IPD to set is
// said (a tone; the developer's voice clips on the developer's trials) and shown, with the headset's setting beside it
// as the dial is turned, "that's it" said once it is on the target. What is said is the average of the results since the
// headset was put on (kDialMiddleMm, kReferenceSlackMm): the distance between the pupils stays the same while one
// person wears it, and each measurement is off by a little of its own. On the dial's narrow side, where the iris reads
// wrong, nothing is measured: that average at once, or measure in the middle first. No steady window within kTimeoutSec,
// no frames from the eye cameras, the dial past an end, an estimate further from the setting than was ever measured
// right (kFarOffMm) or one the dial can't be set to: the average of the results before, or without any it says it could
// not measure and why, never a number (an estimate is never kept to the dial's ends to make advice of it). "Measure
// again" starts over, "Close" ends it. Nothing is written to config.json and nothing frameeyeosc sends changes. Nothing
// here talks to OpenVR or cairo (ipd-test); the panel's loop reads the cameras (eyecam-rec's live file) and SteamVR's
// setting and passes them in.
#pragma once

#include "i18n.h"
#include "ipd_estimate.h"

#include <string>
#include <vector>

namespace ipd_screen {

/** The first seconds of a measurement not used (the eyes arriving on the dot). */
constexpr double kSkipSec = 2.0;
/** The window the estimate is over (s)... */
constexpr double kWindowSec = 8.0;
/** ...which its frames span at least this long (s). On the 2026-12-10 recordings (the guest test's settle minute, a
 *  measurement started at 0, 10, 20, 30 and 40 s into it) this put one wearer's estimates within 0.8 mm of each other
 *  (two neighbouring whole mm) and a second wearer's within 1.3 mm in one session, 9.2-10.5 s after the start; in the
 *  other session (less steady) the same whole mm every time, 10.5-22.2 s after the start, and nothing within
 *  kTimeoutSec from 0 s. */
constexpr double kSpanSec = 7.2;
/** No steady window this long after the start: "couldn't measure" (s). Past the usual time (kSkipSec + kWindowSec)
 *  the screen says it is still measuring, the time left running down to this. */
constexpr double kTimeoutSec = 25.0;
/** Past the usual time, with the dial further than kMiddleSlackMm from the middle, every estimate this long (s) left
 *  without frames because most of an eye's iris radii read far from eyecam's running one (ipd::Why::IrisOff):
 *  "couldn't measure" at once, the dial to the middle first (Failure::DialAway). On the Frame (2026-12-18) with the
 *  dial about 2 and 6 mm narrower than the eyes, most of one eye's radii read 1.4-1.6 x the running one there, and the
 *  measurement waited the whole kTimeoutSec for nothing. */
constexpr double kAwaySec = 3.0;
/** No new frame from the eye cameras this long (s): "couldn't measure" at once. */
constexpr double kNoFramesSec = 3.0;
/** SteamVR not saying the headset's IPD setting for this long (s): "couldn't measure" at once (the cameras' places come
 *  from the setting, so no frame counts without it). */
constexpr double kNoSettingSec = 1.0;
/** A result's or a failure's line in the view goes this long (s) after what it says last changed (the phase, the IPD
 *  to set, the setting to 0.1 mm, on it or not): it stays on the panel's page, and comes back as the dial turns or a
 *  measurement starts. (On the Frame, 2026-12-21, a failure's line stayed in the middle of the view with the dashboard
 *  closed until the page was opened and closed again.) */
constexpr double kCaptionHoldSec = 8.0;
/** The dot's distance (m): the eye fit's (gaze_fit::kTargetDistanceM). */
constexpr double kDotDistanceM = 0.9;
/** The voice clip said when it couldn't measure (the others: ipd::cueName, ipd::kCueOk, ipd::kCueMatched). */
constexpr const char* kCueFail = "ipd_fail";
/** Below this setting (mm) it doesn't measure: the dial's narrow end (measured 57.6) is past what was replayed. The
 *  narrow side read wrong on the Frame (2026-12-11: with the dial about 4 mm narrower than the eyes an estimate about
 *  16 mm narrow, about 6 mm narrower too few frames) because eyecam's iris radius took the lids' edges there (feat.rs
 *  IRIS_GROUP_SHARE); after that fix the 2026-12-13 dial recording (the dial held 15 s at each of nine settings, from
 *  about 6 mm narrower than the eyes to about 6 mm wider) replayed within 0.7 mm of the ruler at every one. With the
 *  developer's checks shown it still gathers below it, for the log only (Screen::open). */
constexpr double kDialLowMm = 58.0;
/** ...nor above this one (the dial's wide end; read right there). */
constexpr double kDialHighMm = 70.0;
/** An estimate further than this from the setting (mm) is past what was measured right (the dial up to about 6 mm
 *  narrower and wider than the eyes on the 2026-12-13 recording, where the estimates were up to 6.3 mm from the
 *  setting): not advised, the dial set to the middle first and measured again (Failure::FarOff)... */
constexpr double kFarOffMm = 6.5;
/** ...unless the setting is already this near the middle (mm): from there the advice is the best there is. */
constexpr double kMiddleSlackMm = 2.0;
/** Where to ask the dial to be set instead (mm). */
constexpr int kDialMiddleMm = 64;
/** Narrower than the middle by more than this (mm) nothing is measured: on the dial's narrow side the iris reads wrong.
 *  On the Frame (2026-12-19) with the dial about 2 mm narrower than the eyes, the left eye's radius read 1.2-1.4 x its
 *  usual one and the estimate came out about 3 and 4 mm narrower than the same wear's at the middle, as "fine as set";
 *  on 2026-12-21 both eyes' radii read 1.3-1.5 x theirs, eyecam's running radius following them. The average of the
 *  results since the headset was put on is shown there at once instead (without one: Failure::MiddleFirst at once): an
 *  IPD doesn't change with the dial, nor with the headset moving on the face.
 *
 *  Why an average, and why the pupils' places from an earlier result say nothing more: the results of one wear at the
 *  middle or wider scatter by about 0.5 mm (their standard deviation; 5 wears' logs, 2026-12-18 to -22), while the
 *  pupils' places on the depths of an earlier result (tried here before) carry that result's own error and add the
 *  headset's move: in the minutes after putting it on it seems to settle toward the face, and 1 mm nearer reads as
 *  about 1.5 mm wider there. The mean and the median of a wear's results did equally well on those logs and on the
 *  dial recordings (2026-12-13, -18, -20). */
constexpr double kReferenceSlackMm = 0.5;
/** The results are kept until the headset is taken off (no time limit): forgotten once the eyes haven't been seen for
 *  this long (s; auto_recenter.h kOffSec), as somebody else may put it on next. The time the Frame slept counts
 *  (Screen::worn). */
constexpr double kForgetSec = 5.0;
/** An estimate is advised only between these (mm): the whole mm the dial can be set to (ipd::kDialMinMm,
 *  ipd::kDialMaxMm), never kept to them... */
constexpr double kAdviseMinMm = ipd::kDialMinMm - 0.5;
constexpr double kAdviseMaxMm = ipd::kDialMaxMm + 0.5;
/** ...and outside these no person's IPD is likely (mm): the estimate itself is wrong. */
constexpr double kHumanMinMm = 52.0;
constexpr double kHumanMaxMm = 76.0;

/** Where it is. */
enum class Phase {
    Closed,     ///< not shown
    Measuring,  ///< the dot: look at it
    Result,     ///< the IPD to set, the setting beside it
    Failed,     ///< couldn't measure
};

/** Why it couldn't measure (Result with View::fromBefore: why the average is from before). */
enum class Failure {
    None,
    NoGeometry,   ///< the headset's factory eye-camera calibration couldn't be read
    NoCameras,    ///< no frames from the eye cameras (eyecam-rec not running live, or an older one)
    NoSetting,    ///< SteamVR doesn't say the headset's IPD setting (kNoSettingSec)
    TooFew,       ///< too few frames with a pupil and an iris
    Unsteady,     ///< never steady
    Implausible,  ///< the pupils where no eye sits
    DialEnd,      ///< the dial below kDialLowMm or above kDialHighMm
    FarOff,       ///< a steady estimate more than kFarOffMm from a setting away from the middle
    DialAway,     ///< the iris radii read wrong with the dial away from the middle (kAwaySec)
    MiddleFirst,  ///< the dial narrower than the middle with no result at the middle or wider first (kReferenceSlackMm)
    OutOfRange,   ///< a steady estimate the dial can't be set to (kAdviseMinMm..kAdviseMaxMm)
    OddValue,     ///< a steady estimate no person's IPD is likely to be (kHumanMinMm..kHumanMaxMm)
};

/** What the panel shows (main.cpp copies it into the model). */
struct View {
    Phase phase = Phase::Closed;
    double progress = 0.0;     ///< (Measuring) how much of the usual time is left (1 → 0 over kSkipSec + kWindowSec);
                               ///< past it (overtime), of the time left until kTimeoutSec (1 → 0)
    int secondsLeft = 0;       ///< ...in whole seconds (0 once it is past kTimeoutSec)
    bool overtime = false;     ///< (Measuring) past the usual time, still measuring
    Failure failure = Failure::None;
    std::string detail;        ///< (Failed, fromBefore) the cause in English, for the log (NoGeometry, the estimate, ...)
    std::string numbers;       ///< (Result, Failed) each eye's numbers behind the last estimate, for the log
                               ///< (ipd::detailText; "" without a frame in its window)
    double estimateMm = NAN;   ///< (Result) the average of the results since the headset was put on
    std::vector<double> results;  ///< ...those results, oldest first (mm; this one's last unless fromBefore)
    bool fromBefore = false;   ///< ...nothing new in it: the dial on the narrow side (failure None: not measured), or
                               ///< it couldn't measure this time (failure: why)
    int target = 0;            ///< ...the IPD to set (whole mm, kept to the dial's ends)
    bool okAsIs = false;       ///< ...the setting was already within ipd::kOkMm of the estimate
    bool matched = false;      ///< ...the setting is on the target now
    double settingMm = NAN;    ///< the headset's setting now (NaN: SteamVR doesn't say)
    int frames[2] = {0, 0};    ///< (Result, measured) the frames this one's estimate was over
    double halvesMm = NAN;     ///< ...how far its halves were apart
    double spreadMm[2] = {NAN, NAN};  ///< ...its spread per eye
};

/** What the loop does this frame. */
struct Tick {
    bool showDot = false;      ///< the dot (Measuring)
    bool showCaption = false;  ///< the line under it (Measuring; Result and Failed for kCaptionHoldSec after it last
                               ///< changed)
    bool hide = false;         ///< it closed: take the dot and the line away
    std::string cue;           ///< a voice clip to say now ("" none)
    bool changed = false;      ///< the phase changed (logged)
};

/** One measurement after another, until closed. */
class Screen {
public:
    /**
     * Open it, or measure again: the dot, from nothing gathered.
     * @param now the panel's clock (s)
     * @param gatherAtEnds with the dial near an end, still gather (the developer's checks: the log gets the estimate
     *        and each eye's numbers to find out why the ends read wrong); the outcome is still "couldn't measure"
     *        (DialEnd) with no number of its own on the page. Otherwise it says so at once. (At the narrow end only
     *        without a result since the headset was put on: with one, that is shown at once)
     */
    void open(double now, bool gatherAtEnds = false);

    /** Close it (the next tick says to hide the dot and the line). */
    void close();

    /**
     * It can't measure at all (no factory calibration): Failed at the next tick.
     * @param failure why
     * @param detail the cause in English
     */
    void fail(Failure failure, const std::string& detail);

    /**
     * A new frame came from the eye cameras (any, with a pupil or not): they are there.
     * @param now the panel's clock
     */
    void framesSeen(double now);

    /**
     * Why the eye cameras' frames don't come, for when they don't for kNoFramesSec ("" once they come).
     * @param detail the cause in English
     */
    void framesError(const std::string& detail) { framesError_ = detail; }

    /**
     * A pupil already placed (the tests' made-up ones; the panel's frames come through addSeen): kept while measuring,
     * from kSkipSec on.
     * @param eye 0 left, 1 right
     * @param t the panel's clock when it came
     * @param pupil its place
     */
    void add(int eye, double t, const ipd::Vec3& pupil);

    /**
     * The same, with what it was placed from (for the log).
     * @param eye 0 left, 1 right
     * @param t the panel's clock when it came
     * @param pupil its place
     * @param detail what it was placed from (ipd::detailOf)
     */
    void add(int eye, double t, const ipd::Vec3& pupil, const ipd::Detail& detail);

    /**
     * A frame from the eye cameras with a pupil: placed from its iris (ipd::pupilPosition, add).
     * @param eye 0 left, 1 right
     * @param t the panel's clock when it came
     * @param camera the eye's camera
     * @param px the pupil centre (px, as eyecam-rec gives it)
     * @param py ...
     * @param flipped the picture was turned upright (the left eye's)
     * @param irisPx the iris's radius in that frame (px; NaN: not measured, the frame is left out)
     * @param settingMm the dial's setting then (mm)
     * @param radiusPx eyecam's running radius then (px; ipd::LiveEye::radiusPx)
     */
    void addSeen(int eye, double t, const ipd::Camera& camera, double px, double py, bool flipped, double irisPx,
                 double settingMm, double radiusPx);

    /**
     * Whether the headset is worn now (the eyes tracked), every frame of the loop. Not seen for kForgetSec, the results
     * are forgotten: also when the first look after a sleep already says "tracked" and the last one before it did too
     * (the Frame put to sleep while worn). Seen again after that long, somebody else may be wearing it: at the next tick
     * a measurement under way starts over (no frame from before in it), and with a value on the page (Result, its own or
     * from before) it closes. A failure without a value stays.
     * @param bootNow seconds on a clock that runs on while the Frame sleeps (CLOCK_BOOTTIME). Not the panel's clock that
     *        everything else here takes, which stops then; the two are never compared
     * @param worn the eyes are tracked
     */
    void worn(double bootNow, bool worn);

    /**
     * Move on.
     * @param now the panel's clock
     * @param settingMm the headset's setting now (mm; NaN when SteamVR doesn't say)
     * @return what to do
     */
    Tick tick(double now, double settingMm);

    /** @return it is shown */
    bool active() const { return view_.phase != Phase::Closed; }
    /** @return it is measuring (frames wanted) */
    bool measuring() const { return view_.phase == Phase::Measuring; }
    /** @return what it shows */
    const View& view() const { return view_; }
    /** @return the last estimate while measuring (for the log) */
    const ipd::Estimate& last() const { return last_; }
    /** @return the results at the middle or wider since the headset was put on (mm, oldest first) */
    const std::vector<double>& results() const { return results_; }

private:
    /**
     * Show the average of the results (Result), and what to say then.
     * @param settingMm the setting now
     * @return the voice clip
     */
    std::string showAverage(double settingMm);

    View view_;
    ipd::Estimator estimator_;
    ipd::Guide guide_;
    ipd::Estimate last_;
    double start_ = 0.0;
    double seenAt_ = 0.0;
    bool gatherAtEnds_ = false;
    bool endSeen_ = false;  ///< (gathering at the ends) the dial was near an end at some tick
    double irisOffSince_ = NAN;  ///< since when every estimate read wrong (ipd::Why::IrisOff; NaN: the last one didn't)
    std::vector<double> results_;  ///< the results since the headset was put on (mm; kept across measurements)
    double wornAt_ = NAN;    ///< when the eyes were last seen (worn's clock, which nothing else here is on; before
                             ///< they ever were, its first call; NaN: not called yet)
    bool backDue_ = false;   ///< they are seen again after kForgetSec or more (for the next tick)
    double settingAt_ = 0.0;  ///< (Measuring) when SteamVR last said the setting
    bool hideDue_ = false;
    std::string captionKey_;    ///< (Result, Failed) what the line says, as a key ("" while measuring)
    double captionSince_ = 0.0;  ///< ...since when
    Failure failNext_ = Failure::None;
    std::string failDetail_;
    std::string framesError_;
};

/**
 * The line under the dot: look at it; the IPD to set with the setting now; fine as set; on it; couldn't measure.
 * @param t the texts
 * @param v the screen
 * @return the line ("" when closed)
 */
std::string caption(const UiText& t, const View& v);

/**
 * The panel's big line in a result (as the caption, but without the setting: shown under it).
 * @param t the texts
 * @param v the screen
 * @return the line
 */
std::string resultTitle(const UiText& t, const View& v);

/**
 * What the shown value rests on: how many results it averages (from two on), or that it is from before (nothing measured
 * this time, or it couldn't measure, which is said), with the same.
 * @param t the texts
 * @param v the screen
 * @return the line ("" for the first result just measured, and outside a result)
 */
std::string basisLine(const UiText& t, const View& v);

/**
 * Why it couldn't measure, and what to do about it.
 * @param t the texts
 * @param v the screen (its failure)
 * @return the text
 */
std::string failureText(const UiText& t, const View& v);

/**
 * Couldn't measure with the dial near an end now (or because of it), or the dial too far from the estimate (FarOff): to
 * set it to the middle (kDialMiddleMm) and measure again.
 * @param t the texts
 * @param v the screen
 * @return the line ("" otherwise)
 */
std::string dialHint(const UiText& t, const View& v);

/**
 * The dial is near an end, where it doesn't measure (below kDialLowMm or above kDialHighMm).
 * @param settingMm the setting (NaN: not known, not at an end)
 * @return it is
 */
bool dialAtEnd(double settingMm);

/**
 * A setting in mm with one decimal ("63.9"), "?" when not known.
 * @param mm it
 * @return the text
 */
std::string settingText(double mm);

/**
 * The journal's line for a result or a failure.
 * @param v the screen
 * @return the line
 */
std::string logLine(const View& v);

}  // namespace ipd_screen

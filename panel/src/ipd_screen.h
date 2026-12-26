// "Measure IPD" (the Eye fit tab, beside "Fit again"; for every wearer): its own screen, apart from the eye fit, in
// four pages. Prepare: with the dial outside what is measured (narrower than the middle, where the iris reads wrong, or
// past the wide end) it asks to set the dial to 64 mm and waits, without a time limit, until it is in range and still,
// then measures by itself. Measuring: a dot straight ahead, fixed to the headset kDotDistanceM away, with a line under
// it; after the first seconds (the eyes arriving on it) the eye cameras' frames are gathered (ipd_estimate.h) until a
// window of them is steady; the dial leaving the range goes back to Prepare. Result: the IPD to set (a tone; the
// developer's voice clips on the developer's trials) with the headset's setting beside it as the dial is turned, "that's
// it" once it is on the target; nothing to set when the wearer's own setting is within what a wear's results are off by
// (ipd::kFineMm; one the dial was only turned to for measuring has to be closer, ipd::kOkMm). What is said is the
// average of the results since the headset was put on (kDialMiddleMm, kReferenceSlackMm): the distance between the
// pupils stays the same while one person wears it, and each measurement is off by a little of its own. Failed: it
// measured and couldn't (no steady window within kTimeoutSec, an estimate further from the setting than was ever
// measured right, kFarOffMm, or one the dial can't be set to), or what it needs can't be read (the eye cameras, the
// setting): why and what to do, never a number of its own (an estimate is never kept to the dial's ends to make advice
// of it). Two rules hold everywhere: "couldn't measure" is only said after measuring (a narrow dial isn't a failure, it
// is on its way), and "Measure again" always leads to a measurement, wherever the dial is. The results from before stay
// through both, one press away ("Back to the earlier result"), until "Start over" or the headset is taken off. Nothing
// is written to config.json and nothing frameeyeosc sends changes. Nothing here talks to OpenVR or cairo (ipd-test);
// the panel's loop reads the cameras (eyecam-rec's live file) and SteamVR's setting and passes them in.
#pragma once

#include "i18n.h"
#include "ipd_estimate.h"

#include <string>
#include <vector>

namespace ipd_screen {

/** The first seconds of a measurement not used (the eyes arriving on the dot)... */
constexpr double kSkipSec = 2.0;
/** ...and of one that started by itself out of Prepare (s): the hand is still on the dial then and the eyes on the page.
 *  Letting go moves the headset on the face, and only the dot appearing says that it began, so a second more. */
constexpr double kSkipAfterDialSec = 3.0;
/** Prepare: the dial in range (kStartInsideMm) and still, and the eyes seen, for this long (s) starts the measurement. Hands turning the dial paused for up
 *  to about 1 s on the way (the dial recordings, 2026-12-13 to -21); a start in a longer pause does no harm: each frame
 *  is placed with the setting it was seen at, and the dial leaving the range goes back to Prepare... */
constexpr double kStillSec = 1.0;
/** ...still: within this of where it stopped (mm). A dial left alone reads the same to 0.01 mm in SteamVR (the same
 *  recordings), at most drifting by 0.1-0.4 mm over several seconds as the hand leaves it. */
constexpr double kStillMm = 0.15;
/** Measuring: the dial out of range (kLeaveOutsideMm) for this long (s) goes back to Prepare (not at once: a hand
 *  brushing the dial at the range's edge). No result is taken while it is out. */
constexpr double kLeaveSec = 0.3;
/** Prepare: the dial there and still, but the eyes not seen, for this long (s): the page and the line say that it waits
 *  for the eyes (View::eyesWanted). A blink doesn't get this far (frameeyeosc's `tracking` goes false a second after the
 *  last eye sample, auto_recenter.h). */
constexpr double kEyesSec = 2.0;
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
/** A line in the view without the dot (waiting for the dial, a result, a failure) goes this long (s) after what it says
 *  last changed (the phase, the IPD to set, the setting to 0.1 mm, on it or not): it stays on the panel's page, and comes
 *  back as the dial turns or a measurement starts. (On the Frame, 2026-12-21, a failure's line stayed in the middle of
 *  the view with the dashboard closed until the page was opened and closed again.) */
constexpr double kCaptionHoldSec = 8.0;
/** The dot's distance (m): the eye fit's (gaze_fit::kTargetDistanceM). */
constexpr double kDotDistanceM = 0.9;
/** The voice clip said when it couldn't measure (the others: ipd::cueName, ipd::kCueOk, ipd::kCueMatched). */
constexpr const char* kCueFail = "ipd_fail";
/** Above this setting (mm) it doesn't measure: the dial's wide end, past what was replayed (the 2026-12-13 dial recording,
 *  the dial held 15 s at each of nine settings from about 6 mm narrower than the eyes to about 6 mm wider: within 0.7 mm
 *  of the ruler at every one, up to 69.7). The narrow side: kReferenceSlackMm. */
constexpr double kDialHighMm = 70.0;
/** An estimate further than this from the setting (mm) is past what was measured right (the dial up to about 6 mm
 *  narrower and wider than the eyes on the 2026-12-13 recording, where the estimates were up to 6.3 mm from the
 *  setting): not advised (Failure::FarOff), and the next measurement is made near the middle (Screen::rangeHighMm)... */
constexpr double kFarOffMm = 6.5;
/** ...unless the setting is already this near the middle (mm): from there the advice is the best there is. */
constexpr double kMiddleSlackMm = 2.0;
/** Where Prepare asks the dial to be set (mm). */
constexpr int kDialMiddleMm = 64;
/** Narrower than the middle by more than this (mm) nothing is measured: on the dial's narrow side the iris reads wrong.
 *  On the Frame (2026-12-19) with the dial about 2 mm narrower than the eyes, the left eye's radius read 1.2-1.4 x its
 *  usual one and the estimate came out about 3 and 4 mm narrower than the same wear's at the middle, as "fine as set";
 *  on 2026-12-21 both eyes' radii read 1.3-1.5 x theirs, eyecam's running radius following them. So Prepare asks for
 *  the middle first; the results since the headset was put on stay good there: an IPD doesn't change with the dial, nor
 *  with the headset moving on the face.
 *
 *  Why an average, and why the pupils' places from an earlier result say nothing more: the results of one wear at the
 *  middle or wider scatter by about 0.5 mm (their standard deviation; 5 wears' logs, 2026-12-18 to -22), while the
 *  pupils' places on the depths of an earlier result (tried here before) carry that result's own error and add the
 *  headset's move: in the minutes after putting it on it seems to settle toward the face, and 1 mm nearer reads as
 *  about 1.5 mm wider there. The mean and the median of a wear's results did equally well on those logs and on the
 *  dial recordings (2026-12-13, -18, -20). */
constexpr double kReferenceSlackMm = 0.5;
/** So it measures from here (mm)... up to kDialHighMm (near the middle only after it read wrong away from it): opened with
 *  the dial between them it measures at once. */
constexpr double kRangeLowMm = kDialMiddleMm - kReferenceSlackMm;
/** Out of Prepare it only starts with the dial this far inside that range (mm)... */
constexpr double kStartInsideMm = 0.3;
/** ...and while measuring only this far outside it is out (mm). A dial just let go of drifts back by 0.1-0.4 mm
 *  (kStillMm): stopped right at the edge it would start and then ask for the dial again. The two together (0.5) take
 *  that; 0.2 mm is little beside what read wrong on the narrow side (the dial about 2 mm narrower than the eyes). */
constexpr double kLeaveOutsideMm = 0.2;
/** Prepare's narrow end (mm): what the page's scale is tinted from (up to View::rangeHighMm). */
constexpr double kStartLowMm = kRangeLowMm + kStartInsideMm;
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
    Prepare,    ///< the dial out of range: set it to kDialMiddleMm, then it measures by itself
    Measuring,  ///< the dot: look at it
    Result,     ///< the IPD to set, the setting beside it
    Failed,     ///< it measured and couldn't, or the cameras or the setting can't be read
};

/** Why it couldn't measure. */
enum class Failure {
    None,
    NoGeometry,   ///< the headset's factory eye-camera calibration couldn't be read
    NoCameras,    ///< no frames from the eye cameras (eyecam-rec not running live, or an older one)
    NoSetting,    ///< SteamVR doesn't say the headset's IPD setting (kNoSettingSec)
    TooFew,       ///< too few frames with a pupil and an iris
    Unsteady,     ///< never steady
    Implausible,  ///< the pupils where no eye sits
    FarOff,       ///< a steady estimate more than kFarOffMm from a setting away from the middle
    DialAway,     ///< the iris radii read wrong with the dial away from the middle (kAwaySec)
    OutOfRange,   ///< a steady estimate the dial can't be set to (kAdviseMinMm..kAdviseMaxMm)
    OddValue,     ///< a steady estimate no person's IPD is likely to be (kHumanMinMm..kHumanMaxMm)
};

/** What the panel shows (main.cpp copies it into the model). */
struct View {
    Phase phase = Phase::Closed;
    double progress = 0.0;     ///< (Measuring) how much of the usual time is left (1 → 0 over the first seconds skipped
                               ///< and kWindowSec); past it (overtime), of the time left until kTimeoutSec (1 → 0)
    int secondsLeft = 0;       ///< ...in whole seconds (0 once it is past kTimeoutSec)
    bool overtime = false;     ///< (Measuring) past the usual time, still measuring
    Failure failure = Failure::None;
    std::string detail;        ///< (Failed, Prepare, Measuring) the cause in English, for the log (the estimate, why the
                               ///< phase changed, ...)
    std::string numbers;       ///< (Result, Failed, Prepare) each eye's numbers behind the last estimate, for the log
                               ///< (ipd::detailText; "" without a frame in its window)
    int kept = 0;              ///< (Prepare, Failed) the IPD to set by the results from before, still there (whole mm;
                               ///< 0: none)
    bool narrower = false;     ///< (Prepare) the dial is wider than the range: narrow it (else widen it)
    double rangeHighMm = kDialHighMm - kStartInsideMm;  ///< (Prepare) it starts from kStartLowMm up to here
    bool eyesWanted = false;   ///< (Prepare) the dial is there, but the eyes aren't seen (kEyesSec): it waits for them
    double estimateMm = NAN;   ///< (Result) the average of the results since the headset was put on
    std::vector<double> results;  ///< ...those results, oldest first (mm; this one's last unless fromBefore)
    bool fromBefore = false;   ///< ...nothing new in it: "Back to the earlier result"
    int target = 0;            ///< ...the IPD to set (whole mm, kept to the dial's ends)
    bool okAsIs = false;       ///< ...the setting was already close enough to the estimate: nothing to turn
    bool matched = false;      ///< ...the setting is fine now (with okAsIs within ipd::kFineMm, else on the target or
                               ///< within ipd::kOkMm of the estimate)
    double settingMm = NAN;    ///< the headset's setting now (NaN: SteamVR doesn't say)
    int frames[2] = {0, 0};    ///< (Result, measured) the frames this one's estimate was over
    double halvesMm = NAN;     ///< ...how far its halves were apart
    double spreadMm[2] = {NAN, NAN};  ///< ...its spread per eye
};

/** What the loop does this frame. */
struct Tick {
    bool showDot = false;      ///< the dot (Measuring, once the dial is known to be in range)
    bool showCaption = false;  ///< the line under it (Measuring; the other pages for kCaptionHoldSec after it last
                               ///< changed)
    bool hide = false;         ///< it closed: take the dot and the line away
    std::string cue;           ///< a voice clip to say now ("" none)
    bool changed = false;      ///< the phase changed (logged)
};

/** One measurement after another, until closed. */
class Screen {
public:
    /**
     * Open it, or measure again: the dot, from nothing gathered; with the dial out of range Prepare first (the next
     * tick, which knows the setting), without the dot. The results from before stay.
     * @param now the panel's clock (s)
     */
    void open(double now);

    /**
     * "Start over": the results from before forgotten, then as open.
     * @param now the panel's clock (s)
     */
    void startOver(double now);

    /**
     * "Back to the earlier result" (Prepare, Failed): the average of the results from before (Result), nothing measured.
     * @return it did (false: none left, or another page)
     */
    bool backToResult();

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
     * after the first seconds.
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
     * a measurement under way starts over (no frame from before in it), and a Result closes. Prepare and Failed stay,
     * without the value they kept (the headset may just have been taken off to turn its dial). Prepare
     * doesn't start measuring while the headset is off: the eyes tracked at some time on that page and not now (it says so
     * after kEyesSec).
     * @param bootNow seconds on a clock that runs on while the Frame sleeps (CLOCK_BOOTTIME). Not the panel's clock that
     *        everything else here takes, which stops then; the two are never compared
     * @param worn the eyes are tracked
     * @param known something says so (frameeyeosc runs); without it, or on a page that never saw them tracked, Prepare
     *        starts all the same (it would wait forever for somebody who is there)
     */
    void worn(double bootNow, bool worn, bool known = true);

    /**
     * Move on.
     * @param now the panel's clock
     * @param settingMm the headset's setting now (mm; NaN when SteamVR doesn't say)
     * @return what to do
     */
    Tick tick(double now, double settingMm);

    /** @return it is shown */
    bool active() const { return view_.phase != Phase::Closed; }
    /** @return it is measuring (frames wanted; also right after open, before the tick that may go to Prepare) */
    bool measuring() const { return view_.phase == Phase::Measuring; }
    /** @return what it shows */
    const View& view() const { return view_; }
    /** @return the last estimate while measuring (for the log) */
    const ipd::Estimate& last() const { return last_; }
    /** @return the results at the middle or wider since the headset was put on (mm, oldest first) */
    const std::vector<double>& results() const { return results_; }

private:
    /** @return the widest setting it measures at now (mm): the wide end, or near the middle after a measurement read
     *  wrong away from it (FarOff, DialAway), until one works out */
    double rangeHighMm() const { return nearMiddle_ ? kDialMiddleMm + kMiddleSlackMm : kDialHighMm; }

    /**
     * It measures at this setting.
     * @param settingMm it (mm; NaN: no)
     * @param insideMm ...at least this far inside the range (mm; negative: up to that far outside it)
     * @return it does
     */
    bool inRange(double settingMm, double insideMm) const {
        return settingMm >= kRangeLowMm + insideMm && settingMm <= rangeHighMm() - insideMm;
    }

    /**
     * The dot, from nothing gathered (Measuring).
     * @param now the panel's clock
     * @param skipSec the first seconds not used
     */
    void begin(double now, double skipSec);

    /**
     * Wait for the dial (Prepare).
     * @param now the panel's clock
     * @param settingMm the setting now
     * @param why why it left the measurement, for the log ("" it had not begun)
     */
    void prepare(double now, double settingMm, const std::string& why);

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
    double skipSec_ = kSkipSec;  ///< (Measuring) its first seconds not used
    double seenAt_ = 0.0;
    bool dialDue_ = false;     ///< (Measuring) just opened: where the dial is hasn't been looked at yet
    bool askedDial_ = false;   ///< the dial was asked for (Prepare) and not on a fine setting since: where it is says
                               ///< nothing about what the wearer had (also with the headset taken off in between)
    bool nearMiddle_ = false;  ///< the last measurement read wrong away from the middle: the next one near it
    double outSince_ = NAN;    ///< (Measuring) since when the dial is out of range (NaN: it isn't)
    double stillMm_ = NAN;     ///< (Prepare) where the dial stopped...
    double stillSince_ = 0.0;  ///< ...and since when it is there, in range
    double unseenAt_ = -INFINITY;  ///< (Prepare) when the eyes were last not seen, the headset worn on this page before...
    double unseenSince_ = NAN;  ///< ...and since when they weren't for kStillSec without a break (NaN: they are)
    double irisOffSince_ = NAN;  ///< since when every estimate read wrong (ipd::Why::IrisOff; NaN: the last one didn't)
    std::vector<double> results_;  ///< the results since the headset was put on (mm; kept across measurements)
    double wornAt_ = NAN;    ///< when the eyes were last seen (worn's clock, which nothing else here is on; before
                             ///< they ever were, its first call; NaN: not called yet)
    bool backDue_ = false;   ///< they are seen again after kForgetSec or more (for the next tick)
    bool wornNow_ = false;   ///< worn's last word...
    bool offNow_ = false;    ///< ...the eyes not tracked, and something says so
    bool wornHere_ = false;  ///< (Prepare) tracked at some time on this page
    double settingAt_ = 0.0;  ///< when SteamVR last said the setting
    bool hideDue_ = false;
    std::string captionKey_;    ///< (not measuring) what the line says, as a key ("" while measuring)
    double captionSince_ = 0.0;  ///< ...since when
    Failure failNext_ = Failure::None;
    std::string failDetail_;
    std::string framesError_;
};

/**
 * The line in the view: set the dial to 64 mm with the setting now; look at the dot; about where to set the IPD with the
 * setting now; fine as it is; that's it; couldn't measure.
 * @param t the texts
 * @param v the screen
 * @return the line ("" when closed)
 */
std::string caption(const UiText& t, const View& v);

/**
 * The page's big line.
 * @param t the texts
 * @param v the screen
 * @return the line ("" when closed)
 */
std::string pageTitle(const UiText& t, const View& v);

/**
 * The page's text under it: what happens next, what to do, why it couldn't measure.
 * @param t the texts
 * @param v the screen
 * @return the text (a result that asks for another setting: that it is a rough guide and how to check it; the first one
 *         also that the scale follows the dial, unless the setting isn't known)
 */
std::string pageText(const UiText& t, const View& v);

/** One of a result's measurements, or their average. */
struct Chip {
    std::string label;     ///< which ("1st", "This time", "Average")
    std::string value;     ///< it (mm, one decimal)
    bool average = false;  ///< the average
};

/**
 * From the second result on: each measurement (the newest three) and the average (from the fourth on with how many).
 * @param t the texts
 * @param v the screen
 * @return them, the average last (empty outside a result and for the first one)
 */
std::vector<Chip> resultChips(const UiText& t, const View& v);

/**
 * Why it couldn't measure, and what to do about it.
 * @param t the texts
 * @param v the screen (its failure)
 * @return the text
 */
std::string failureText(const UiText& t, const View& v);

/**
 * A setting in mm with one decimal ("63.9"), "?" when not known.
 * @param mm it
 * @return the text
 */
std::string settingText(double mm);

/**
 * The journal's line for a phase: waiting for the dial and why, measuring, a result, a failure.
 * @param v the screen
 * @return the line
 */
std::string logLine(const View& v);

}  // namespace ipd_screen

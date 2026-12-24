// "Guest eye test" (Advanced > Debug tools, "Guest eyes" beside the developer eye recording's "Start recording"; only
// with the developer's checks, dev_tools): someone other than the headset's owner (a family
// member, a friend) wears it for about five minutes while the panel records what is needed to judge, later and on a
// PC, how well the eye cameras and frameeyeosc's gaze sources read that person's eyes. The owner's own setup is never
// changed, and the recording never leaves the headset by itself.
//
// How it goes (the sheet's screens): the owner chooses whether to add a re-seat round (the session's label is the
// next "guest-N" by itself), then hands the headset over ("Hand it over"). From that
// moment until the test ends the owner's learning is held (below). The guest reads what is recorded and agrees (or
// not: then nothing is written), then the steps run on a head-locked dot with a line under it, as the headset re-seat
// test's do (reseat_check.h): about a minute worn and looking ahead (the eye cameras and Valve's tracker settle), three
// rounds of the nine dots with the eyes open (for fitting the guest's own maps offline), narrowing and half-closing the
// eyes on cue at the centre and the busy dots (down, right, down right, up left, up) and blinking, two more rounds of
// the nine dots (held out: never used to fit), and optionally taking the headset off and putting it back on and one
// more round. Each step has a sound (the eye fit's tones while fit_sounds is on); a WAV named after the step's cue
// (cueKey) in voiceDir() plays instead when it is there (spoken cues the developer can add on the headset; none ship).
//
// What is recorded, into its own folder ~/.local/state/frameeyeosc/guest/guest_YYYY-MM-DD_HH-MM-SS/:
//   info.txt      the label, the consent's time and version, the versions, the settings that matter, how it ended,
//                 frameeyeosc taking the hold, the owner's files checked after it (Info)
//   guest.json    the plan, every step (its kind, block, round, dot and when it was shown: the panel's clock, the wall
//                 clock and the eye server's time of its first sample, which the eye video's valve.csv and frames.csv
//                 share) and the quick scores (recordJson)
//   steps.csv     the same steps as a table: the dots' truth for fitting and scoring offline (stepsCsv)
//   samples.csv   every eye-server sample as frameeyeosc worked it out (the gaze error check's socket, gaze_measure.h):
//                 Valve's gaze, the camera source's as the owner's settings and maps send it, the gaze guard's, and
//                 the raw values the pupil and eyeball gazes are worked out from (samplesCsv)
//   core.csv      frameeyeosc's status ten times a second: the gaze as sent, where it came from, the eyelids, the
//                 cameras in use, the eyelid calibration's relaxed values (they must stay as they were) (coreCsvRow)
//   eyes_….csv    `frameeyeosc --record`: every eye-server sample with eyecam-rec's values read with it (glints,
//                 pupil shape: what gaze_source "eyeball" follows), which `frameeyeosc --replay` works through again
//                 with any settings and maps (a guest's own, fitted offline), with its .log and .config.json
//   at_start/     the owner's files as they were when the headset was handed over (config.json, eyecam's settings.json
//                 and calib.json): the settings the test ran with
//   video/rec_…   eyecam-rec's eye video (protocol_guest.txt: one long step, no light), moved here once it ended
// The eye video is biometric: it stays on the headset (and on the developer's PC, copied by hand). There is no pack or
// upload for these folders; the sheet lists them and deletes one at a time.
//
// The owner's setup: nothing here writes config.json, the eyelid calibration, the eyeball maps, eyecam's settings or
// calibration, or panel.json, and no gaze capture is asked for (the dots only show; the samples are put to the dot shown
// when they came, by the panel's clock). What frameeyeosc and the panel would learn by themselves from the guest's
// eyes is held from "Hand it over" until the headset has been taken off after the test: the panel binds kHoldSocketName
// from the hand-over until the test ends (or the guest declines, or the panel quits), and frameeyeosc (guest.rs) keeps
// the hold after that until no eye sample has come for 5 s (the headset off, also caught when the samples come back
// after a gap that long: whoever wears it next is the owner again; status.json's guest_hold, and guest_hold_until_off
// once the panel let go; its marker kUntilOffMarker in the status folder while it waits). A headset that keeps sending
// eye samples when set down never ends that wait, so the owner can end it by hand in the left column (two presses,
// "owner only"): the panel binds kReleaseSocketName until frameeyeosc
// says the hold is over, and frameeyeosc ends it itself when its probe goes through (the panel never removes the
// marker). Proximity and the eye cameras' re-wear end nothing: both fire on a mere adjustment. Meanwhile the eyelid calibration neither
// learns nor is saved, no capture goes into the eyeball maps, re-centering by itself when the headset is put on
// (auto_recenter) doesn't start, the panel refuses what would write the owner's setup (allowedWhileHeld: the eye fit,
// the eye cameras' calibration, any setting; `--action` too) and doesn't write panel.json, and the left column says the
// hold is on. The owner's files are read when the headset is handed over (OwnerFile) and compared byte for byte at the
// end (checkOwner) and again once the hold is over (Run::releaseCheck), and info.txt and the result say whether every
// one is the same.
//
// Nothing here talks to OpenVR or cairo (guest-test).
#pragma once

#include "gaze_measure.h"
#include "i18n.h"
#include "status.h"

#include <cmath>
#include <cstdio>
#include <ctime>
#include <string>
#include <vector>

enum class PanelAction;  // panel.h

namespace guest_test {

/** What a step asks for. */
enum class StepKind {
    Settle,  ///< worn, looking ahead at the centre dot, blinking as usual
    Rest,    ///< a short break between blocks (blinking welcome)
    Dot,     ///< look at the dot, eyes open
    Squint,  ///< narrow the eyes, still on the dot
    Half,    ///< half-close them
    Reopen,  ///< open them again, still on the dot
    Blink,   ///< blink three times
    Reseat,  ///< take the headset off and put it back on (waits for the eyes, as the re-seat test's)
};

/** Which part of the test a step is in. */
enum class Block { Settle, Fit, Lids, Test, Reseat };

/** One step. */
struct Step {
    StepKind kind = StepKind::Settle;
    Block block = Block::Settle;
    int round = 0;         ///< the round in its block (1..), 0 outside a round
    int place = -1;        ///< the dot (index into gaze_measure::kPositions), -1 for a rest or a re-seat
    double seconds = 0.0;  ///< how long it shows (a re-seat: kReseatMinSec at least, until the eyes are back)
    double yawDeg = 0.0;   ///< where the dot is (degrees right of straight ahead)
    double pitchDeg = 0.0; ///< ...and up
};

/** The dots: the gaze error check's first nine places (centre, sides, up / down, corners). */
constexpr int kPlaces = 9;
/** Their names, in kPositions' order. */
extern const char* const kPlaceNames[kPlaces];
/** Rounds of the nine dots for fitting... */
constexpr int kFitRounds = 3;
/** ...and held out for scoring. */
constexpr int kTestRounds = 2;
/** The dots the eyelid block narrows and half-closes the eyes at: the centre, then the busy ones (down, right, down
 *  right, up left, up), where the lids cover most of the pupil. */
constexpr int kLidPlaces[] = {0, 4, 2, 6, 5, 3};
constexpr int kLidPlaceCount = sizeof(kLidPlaces) / sizeof(kLidPlaces[0]);
/** The start: worn and looking ahead this long (eyecam-rec's warm-up and Valve's tracker settle). */
constexpr double kSettleSec = 60.0;
/** A dot of a round (the eye fit's 2.5 s a point). */
constexpr double kDotSec = 2.5;
/** A break between blocks. */
constexpr double kRestSec = 5.0;
/** The break before the eyelid block is longer: it tells narrowing (the lower lids up, as in bright light) and
 *  half-closing (the upper lids down, relaxed, as if sleepy) apart, which a guest reads as one thing otherwise. */
constexpr double kLidsHowSec = 14.0;
/** In the eyelid block: open on the dot first... */
constexpr double kLookSec = 1.5;
/** ...narrowed or half-closed this long (the spoken cue takes about 2 s of it)... */
constexpr double kHoldSec = 4.0;
/** ...and open again this long. */
constexpr double kReopenSec = 1.5;
/** Blinking three times. */
constexpr double kBlinkSec = 5.0;
/** A re-seat as the re-seat test's (reseat_check.h): the dots come no sooner than this after it is asked for... */
constexpr double kReseatMinSec = 8.0;
/** ...and only once the eyes have been back (both open enough, Valve's gaze not held) this long without a gap... */
constexpr double kSettledSec = 3.0;
/** ...a gap in the samples this long breaks that... */
constexpr double kGapSec = 0.5;
/** ...a stretch this long without a usable sample in it is the headset taken off... */
constexpr double kOffSec = 1.0;
/** ...without one, the dots still come once the eyes are settled this long after the re-seat was asked for... */
constexpr double kNoOffSec = 20.0;
/** ...and without the eyes back this long after it was asked for, the test ends there (failed). */
constexpr double kReseatMaxSec = 60.0;
/** Without a sample for this long the test stops (frameeyeosc stopped, or the eyes aren't tracked); the start and a
 *  re-seat wait longer (kNoDataSettleSec; a re-seat never counts it)... */
constexpr double kNoDataSec = 5.0;
/** ...the start (the guest settling the headset). */
constexpr double kNoDataSettleSec = 20.0;
/** A dot or a step counts for a source with at least this many samples. */
constexpr int kMinSamples = 20;
/** A round counts for a source with at least this many of its dots. */
constexpr int kMinDots = 5;
/** The guest's own maps (OwnScore): fitted on the fit rounds and scored on the held-out ones, the same way for Valve's
 *  gaze and for each eye camera's pupil, so neither is scored through the owner's calibration. A source's map needs its
 *  dots at this many of the nine places (six numbers per axis). */
constexpr int kOwnMinPlaces = 8;
/** At most this many samples are kept in memory (a test at its longest has about 50000 at 90 a second; at 136 a second
 *  about 75000). */
constexpr size_t kMaxRows = 100000;
/** guest.json's and info.txt's "version". */
constexpr int kRecordVersion = 1;
/** The consent's text version (info.txt says which one the guest agreed to). */
constexpr int kConsentVersion = 2;
/** eyecam-rec's protocol the eye video is recorded with (protocol_guest.txt). */
constexpr const char* kVideoProtocol = "guest";
/** The panel's socket that holds frameeyeosc's learning (frameeyeosc's guest.rs HOLD_SOCKET_NAME). */
constexpr const char* kHoldSocketName = "guest-hold.sock";
/** ...bound while the owner ends the wait for the headset to come off by hand (guest.rs RELEASE_SOCKET_NAME). */
constexpr const char* kReleaseSocketName = "guest-release.sock";
/** ...frameeyeosc's file in the status folder while the hold waits for the headset to come off (guest.rs
 *  UNTIL_OFF_MARKER): held then even while frameeyeosc's status is stale (it is down). Only frameeyeosc removes it. */
constexpr const char* kUntilOffMarker = "guest-hold.until-off";
/** How long the panel waits for frameeyeosc to take the owner's release by hand (while it runs). */
constexpr double kReleaseWaitSec = 10.0;
/** Where the sessions go, under the panel's state folder. */
constexpr const char* kFolderName = "guest";
/** A label is cut to this many bytes (whole UTF-8 characters). */
constexpr size_t kMaxLabelBytes = 40;
/** What the eye video takes a second (both eyes, 90 frames a second; contrib::kFrameBytes each). */
constexpr double kVideoBytesPerSec = 2 * 90.0 * 160300.0;
/** Space left free after the longest test's video (eyecam-rec stops a recording with less than 1 GiB left). */
constexpr long long kMarginBytes = 2LL << 30;
/** The eye video is moved into the session's folder once eyecam-rec is idle again, waited for this long at most. */
constexpr double kVideoWaitSec = 60.0;

/**
 * What may still be pressed while the guest eye test holds the owner's learning (the hold on in the panel or in
 * frameeyeosc): the guest test's own buttons, the tabs and sub-tabs, opening and closing pages, cancelling. Anything that
 * would write the owner's setup is refused: the eye fit and re-centering, the eye cameras' calibration and relearning,
 * every setting (config.json), the eye cameras' settings, starting the other checks and recordings, deleting data.
 * @param action the press
 * @return true if it goes ahead
 */
bool allowedWhileHeld(PanelAction action);

/**
 * The steps in order.
 * @param reseat with the re-seat round at the end
 * @return the steps
 */
const std::vector<Step>& steps(bool reseat);

/**
 * The longest the test can take (s): every step's time, a re-seat's kReseatMaxSec.
 * @param reseat with the re-seat round
 * @return seconds
 */
double maxRunSec(bool reseat);

/**
 * How long it takes without waiting for the eyes (s; a re-seat's kReseatMinSec).
 * @param reseat with the re-seat round
 * @return seconds
 */
double plannedSec(bool reseat);

/**
 * From when after its start a step's samples count (the eyes have arrived; the lids have moved). A rest's and a
 * re-seat's never.
 * @param step the step
 * @return seconds (INFINITY for never)
 */
double settleSec(const Step& step);

/**
 * @param kind a step's kind
 * @return its name ("settle", "rest", "dot", "squint", "half", "reopen", "blink", "reseat")
 */
const char* kindName(StepKind kind);

/**
 * @param block a block
 * @return its name ("settle", "fit", "lids", "test", "reseat")
 */
const char* blockName(Block block);

/**
 * A step's name in the record ("fit_2_up_left", "lids_down_squint", "rest_1", "settle", "reseat").
 * @param steps the plan
 * @param index the step
 * @return the name
 */
std::string stepName(const std::vector<Step>& steps, int index);

/**
 * What the line under the dot says.
 * @param t texts
 * @param step the step
 * @param waiting a re-seat past the wearer's time with the eyes not back yet
 * @return the text
 */
std::string instruction(const UiText& t, const Step& step, bool waiting = false);

/**
 * The cue said when a step starts: a WAV of that name (".wav" added) in voiceDir() plays instead of the tone when it is
 * there. "settle", "look" (the first dot of a round: a new round starts), "dot" (the next dot), "squint", "half",
 * "open", "blink", "rest", "reseat"; "done" and "stopped" at the end (endCue).
 * @param steps the plan
 * @param index the step
 * @return the key
 */
std::string cueKey(const std::vector<Step>& steps, int index);

/**
 * The cue at the end.
 * @param done the test ran to its end
 * @return "done" or "stopped"
 */
const char* endCue(bool done);

/**
 * A UI text with one "%s" filled in (a label or a reason; any length).
 * @param format the text
 * @param value what goes in
 * @return the text
 */
std::string formatOne(const char* format, const std::string& value);

/**
 * Where spoken cues may be put by hand: $XDG_DATA_HOME/frameeyeosc/guest-voice, or
 * ~/.local/share/frameeyeosc/guest-voice. Nothing ships there.
 * @return the folder
 */
std::string voiceDir();

/**
 * Where the sessions go: $XDG_STATE_HOME/frameeyeosc/guest, or ~/.local/state/frameeyeosc/guest.
 * @return the folder
 */
std::string defaultDir();

// --- the run ------------------------------------------------------------------------------------------------------

/** A sample as received: when (the panel's clock), the step then shown, whether it counts. */
struct Row {
    double at = 0.0;
    double wall = 0.0;   ///< wall clock (Unix seconds)
    int step = -1;
    bool counted = false;
    gaze_measure::Sample sample;
};

/** One source at one step: the medians of its counted samples (degrees; 1.0 in the sample = 45°). */
struct SourceStep {
    int n = 0;
    double x = NAN;
    double y = NAN;
    bool counts() const { return n >= kMinSamples; }
};

/** How often each eye camera found its pupil in a step's counted samples (from the samples' raw values). */
struct PupilSeen {
    int samples = 0;     ///< counted samples with raw values
    int seen[2] = {0, 0};  ///< ...of which with a pupil in the left / right eye's frame
    int usable = 0;      ///< counted samples with both eyes open enough for Valve (the eye fit's rule)
    int counted = 0;     ///< counted samples
    double share(int eye) const { return samples > 0 ? static_cast<double>(seen[eye]) / samples : NAN; }
    double usableShare() const { return counted > 0 ? static_cast<double>(usable) / counted : NAN; }
};

/** One step's numbers. */
struct StepScore {
    SourceStep valve;   ///< Valve's gaze: both eyes open enough, not held
    SourceStep camera;  ///< the camera source's (eyeball or pupils, the owner's maps): also from both eyes, not easing
    SourceStep pupilPx[2];  ///< each eye camera's pupil in its picture (px, not degrees): samples with a pupil there
    PupilSeen seen;
};

/** One source in one round. */
struct RoundSource {
    int dots = 0;        ///< dots that counted
    double error = NAN;  ///< the median of their angles to their dots (degrees)
    double dx = NAN;     ///< the mean of their offsets from their dots (degrees, + right)
    double dy = NAN;     ///< (+ up)
    bool counts() const { return dots >= kMinDots; }
};

/** A round of the nine dots. */
struct RoundScore {
    Block block = Block::Fit;
    int round = 0;
    RoundSource valve;
    RoundSource camera;
};

/** One source's own map (the guest's): a quadratic map (Q9, as frameeyeosc's eyeball_map) from the source's step medians
 *  to the dots, fitted on every fit-round dot step that counts, scored on the held-out rounds as the rounds are. */
struct OwnScore {
    int fitSteps = 0;     ///< fit-round dot steps it was fitted on
    int fitPlaces = 0;    ///< ...at this many of the nine places (no map below kOwnMinPlaces)
    double fitRms = NAN;  ///< its miss on those steps (degrees, root mean square)
    int testRounds = 0;   ///< held-out rounds that counted (kMinDots)
    double test = NAN;    ///< the mean of their errors (each the median of its dots' angles; degrees)
};

/** What the eyes did, for the pupil counts. */
enum class Look { Open, Squint, Half, Blink };
constexpr int kLookCount = 4;

/** The test's result. */
struct Result {
    bool mapped = false;   ///< the camera source had its maps (samples said so)
    bool eyeball = false;  ///< the camera gaze was the eyeball filter's, not the pupils'
    std::vector<StepScore> steps;
    std::vector<RoundScore> rounds;  ///< in the order they ran
    PupilSeen looks[kLookCount];     ///< over all steps of each look (Open: every dot and every reopen)
    double valveFit = NAN;           ///< the mean of the fit rounds' errors that count...
    double cameraFit = NAN;
    double valveTest = NAN;          ///< ...and of the held-out rounds' (the re-seat round's apart)
    double cameraTest = NAN;
    OwnScore ownValve;    ///< Valve's gaze through the guest's own map
    OwnScore ownEye[2];   ///< each eye camera's pupil through its own map
    OwnScore ownCamera;   ///< both eyes: the mean of the two eyes' mapped directions (both eyes' maps and pupils needed)
    gaze_measure::Missing missing;
};

/**
 * Score the samples.
 * @param plan the steps
 * @param rows the samples
 * @return the result
 */
Result score(const std::vector<Step>& plan, const std::vector<Row>& rows);

enum class Phase { Idle, Running, Done, Stopped, Failed };

/** The eye video alongside. */
enum class VideoState { Off, Asked, On, Refused };

/** What the panel shows. */
struct View {
    Phase phase = Phase::Idle;
    bool reseat = false;         ///< with the re-seat round
    int step = -1;               ///< the step shown (-1 before the first)
    double stepLeft = 0.0;       ///< seconds left of it
    bool waiting = false;        ///< a re-seat past the wearer's time, the eyes not back yet
    double startUnix = 0.0;
    double endUnix = 0.0;
    int stepsDone = 0;           ///< steps fully shown
    bool timedOut = false;       ///< (Failed) the eyes didn't come back after the re-seat
    bool noData = false;         ///< (Failed) the samples stopped
    bool mapped = false;
    bool beforeSmoothing = true;
    bool raw = false;            ///< samples came with their raw values
    int samples = 0;
    VideoState video = VideoState::Off;
    std::string videoReason;
    std::string videoDir;        ///< eyecam-rec's recording folder, as its status said while it recorded
    Result result;               ///< (once ended)
};

/** What to do this frame. */
struct Tick {
    bool showTarget = false;
    double yawDeg = 0.0;
    double pitchDeg = 0.0;
    int step = -1;
    double progress = 0.0;  ///< how much of the step's time is left (1 at its start)
    int seconds = 0;        ///< whole seconds left of it
    bool waiting = false;
    bool changed = false;   ///< a new step just started: a cue
    bool ended = false;     ///< the test just ended
};

/** One test's steps, timing and samples (as reseat_check::Session). */
class Session {
public:
    /**
     * Start (a test already going starts over).
     * @param now the panel's monotonic seconds
     * @param unixNow wall clock
     * @param reseat with the re-seat round
     * @param eyeball the camera source is the eyeball filter (gaze_source "eyeball")
     */
    void start(double now, double unixNow, bool reseat, bool eyeball);

    /** Stop before the end. */
    void stop(double unixNow);

    /** Every frame while active. */
    Tick tick(double now, double unixNow);

    /** A sample arrived. */
    void add(double now, double unixNow, const gaze_measure::Sample& sample);

    void setVideo(VideoState state, const std::string& reason = "");
    void setVideoDir(const std::string& dir);

    /** The result was closed: back to Idle. */
    void dismiss();

    bool active() const { return view_.phase == Phase::Running; }
    const View& view() const { return view_; }
    const std::vector<Row>& rows() const { return rows_; }
    const std::vector<Step>& plan() const { return steps(view_.reseat); }
    /** @return when each step was shown (monotonic; NaN if not) */
    const std::vector<double>& shownAt() const { return shownAt_; }
    const std::vector<double>& shownUnix() const { return shownUnix_; }
    double startedAt() const { return start_; }

private:
    View view_;
    std::vector<Row> rows_;
    std::vector<double> shownAt_;
    std::vector<double> shownUnix_;
    double start_ = 0.0;
    double lastSample_ = 0.0;
    double usableSince_ = NAN;
    double lastUsable_ = NAN;
    double reseatOff_ = NAN;  ///< the longest stretch without a usable sample in the re-seat step
    bool eyeball_ = false;
    bool ended_ = false;

    void end(Phase phase, double unixNow);
    void show(int step, double now, double unixNow);
};

/**
 * guest.json: the times, the plan, every step (name, kind, block, round, dot, when shown: from the start, the wall
 * clock in ms and the eye server's time of its first sample; each source's medians and the pupils seen), the rounds,
 * the looks, the summary and the eye video.
 */
std::string recordJson(const View& view, const std::vector<Row>& rows, const std::vector<double>& shownAt,
                       const std::vector<double>& shownUnix, double startedAt, const Result& result);

/**
 * steps.csv: a row per step (index, name, kind, block, round, place, place name, yaw, pitch, the time it was shown
 * from the start, its wall clock, its length as shown, the eye server's times of its first and last samples, the
 * samples, from when they count).
 */
std::string stepsCsv(const std::vector<Step>& plan, const std::vector<Row>& rows, const std::vector<double>& shownAt,
                     const std::vector<double>& shownUnix, double startedAt);

/**
 * samples.csv: a row per sample (the panel's time, the wall clock, the step, its name, kind, block, round, the time
 * into it, whether it counts, then the sample's fields, the gaze guard's and the raw values, as the re-seat test's).
 */
std::string samplesCsv(const std::vector<Step>& plan, const std::vector<Row>& rows, const std::vector<double>& shownAt);

/** core.csv's header (a line end included). */
const char* coreCsvHeader();

/**
 * A row of core.csv from frameeyeosc's status (a line end included).
 * @param s the status as read
 * @param unixNow when it was read
 * @param step the step shown then (-1 none)
 * @return the row
 */
std::string coreCsvRow(const EyeStatus& s, double unixNow, int step);

// --- the owner's files ----------------------------------------------------------------------------------------------

/** Where the owner's files are. */
struct OwnerDirs {
    std::string configDir;        ///< frameeyeosc's (~/.config/frameeyeosc: config.json, eyeball_map*)
    std::string calibrationPath;  ///< its eyelid calibration (status.json's calibration_path; "" = configDir/calibration)
    std::string eyecamConfigDir;  ///< eyecam's (~/.config/eyecam: settings.json, calib.json)
    std::string panelState;       ///< the panel's panel.json
    std::string eyecamHome;       ///< eyecam-rec's own folder (~/eyecam), where its recordings are made (not an owner
                                  ///< file: where the eye video is looked for)
};

/**
 * The files to keep as they are: config.json, the eyelid calibration, every eyeball_map* in the config folder (not a
 * temporary ".tmp"), eyecam's settings.json and calib.json, panel.json. Whether they exist or not.
 * @param dirs where
 * @return the paths
 */
std::vector<std::string> ownerPaths(const OwnerDirs& dirs);

/** One file as it was. */
struct OwnerFile {
    std::string path;
    bool existed = false;
    std::string bytes;
};

/** At most this much of a file is kept to compare (the owner's files are a few KB). */
constexpr size_t kMaxOwnerBytes = 4 * 1024 * 1024;

/**
 * Read them.
 * @param paths ownerPaths
 * @return each as it is now
 */
std::vector<OwnerFile> snapshotOwner(const std::vector<std::string>& paths);

/** The comparison at the end. */
struct OwnerCheck {
    int same = 0;                       ///< files the same (or missing before and after)
    std::vector<std::string> changed;   ///< paths changed, removed or new
    std::vector<std::string> lines;     ///< "SAME path", "CHANGED path", "REMOVED path", "NEW path" (info.txt)
    bool ok() const { return changed.empty(); }
};

/**
 * Compare them with how they were, byte for byte; files of ownerPaths that weren't there before count as new.
 * @param before snapshotOwner at the hand-over
 * @param pathsNow ownerPaths now
 * @return the comparison
 */
OwnerCheck checkOwner(const std::vector<OwnerFile>& before, const std::vector<std::string>& pathsNow);

// --- the session's folder -------------------------------------------------------------------------------------------

/** info.txt. */
struct Info {
    int version = kRecordVersion;
    std::string label;
    int consentVersion = 0;
    std::string consentTime;      ///< local "YYYY-MM-DD HH:MM:SS +zzzz"
    std::string start;            ///< ...when the test started
    std::string end;              ///< ...ended ("" = not yet: a test the panel didn't finish)
    double startUnix = 0.0;
    double endUnix = 0.0;
    std::string result;           ///< "done", "stopped", "failed", "running"
    std::string why;              ///< (failed / stopped) a short reason
    bool reseat = false;          ///< the re-seat round was in the plan
    int stepsDone = 0;
    int stepCount = 0;
    int samples = 0;
    std::string appVersion;
    std::string eyecamRec;        ///< the first 8 hex of eyecam-rec's SHA-256 ("" = unknown)
    std::string gazeSource;       ///< "valve" / "pupil" / "eyeball"
    std::string eyeballInput;     ///< eyeball_input
    std::string cameraLids;       ///< "on" / "off"
    std::string trackerRate;      ///< samples a second at the start ("" = unknown)
    std::string cameraFps;        ///< the eye cameras' rate at the start
    std::string ipdMm;            ///< SteamVR's IPD at the start
    std::string coreHold;         ///< frameeyeosc took the hold: "yes", "no" (an older one), "unknown"
    std::string ownerFiles;       ///< "same (7)", "CHANGED (1 of 7)", "" before the end
    std::vector<std::string> ownerLines;
    std::string ownerAtRelease;   ///< ...compared again once the hold was over (the headset taken off): "same (7)",
                                  ///< "CHANGED (1 of 7)", "waiting for the headset to come off", "not checked: why"
    std::vector<std::string> ownerReleaseLines;  ///< ...the files that changed by then ("CHANGED path"...)
    std::string ownerReleasedBy;  ///< how the hold ended when not by taking the headset off: "by hand (the owner
                                  ///< pressed it on the panel) at <time>", "" = by the headset off (or not yet)
    std::string video;            ///< "video/rec_…", "left at …", "none: reason", "" = not yet
    std::string videoLeft;        ///< eyecam-rec's recording of this test still in its folder (not moved in: the panel
                                  ///< quit, eyecam-rec was busy or the move failed), "" = none; deleted with the session
    std::string eyeLog;           ///< the eye log's CSV in the folder, or "none: reason"
    bool hasRelaxed = false;      ///< the eyelid calibration's relaxed values at the start and end (proof it held)
    std::string relaxedStart;
    std::string relaxedEnd;
};

/**
 * info.txt's text.
 * @param info the values
 * @return the text
 */
std::string infoText(const Info& info);

/**
 * Read info.txt back (what the list shows; unknown lines are left out).
 * @param text the text
 * @return the values
 */
Info parseInfo(const std::string& text);

/**
 * A label as kept: control characters, '/' and '\' left out, spaces at the ends trimmed, cut to kMaxLabelBytes whole
 * UTF-8 characters.
 * @param text the label given
 * @return the label
 */
std::string cleanLabel(const std::string& text);

/**
 * The label a session gets: "guest-N", one more than the highest such label in the sessions there.
 * @param root the sessions' folder
 * @return the label
 */
std::string nextLabel(const std::string& root);

/**
 * Whether a name is a session's folder: "guest_YYYY-MM-DD_HH-MM-SS", with "_2", "_3"... allowed after it.
 * @param name the name
 * @return true if it is
 */
bool isSessionName(const std::string& name);

/**
 * Make a new session's folder in root (made if missing): guest_<local time>, with _2, _3... when that is there.
 * @param root the sessions' folder
 * @param unixNow now
 * @param dir its path
 * @param error why not
 * @return true if made
 */
bool makeSession(const std::string& root, double unixNow, std::string& dir, std::string& error);

/**
 * Write a file into a session's folder: a temporary file, flushed, then renamed over.
 * @param dir the folder
 * @param name the file's name (a folder of the session in it is made: "at_start/config.json")
 * @param text its contents
 * @param error why not
 * @return true if written
 */
bool writeFile(const std::string& dir, const std::string& name, const std::string& text, std::string& error);

/** One session in the list. */
struct Entry {
    std::string name;       ///< its folder's name
    Info info;
    long long bytes = 0;    ///< everything in it
    bool video = false;     ///< it has its eye video
    std::string videoLeft;  ///< its eye video still in eyecam-rec's folder (info.txt's video_left, there and one of
                            ///< eyecam-rec's recordings), "" = none
    long long videoLeftBytes = 0;
};

/**
 * Whether a folder is one of eyecam-rec's recordings in its own folder: <eyecamHome>/rec_YYYY-MM-DD_HH-MM-SS, a real
 * folder (not a link). Only such a folder is moved into a session or deleted with it.
 * @param eyecamHome eyecam-rec's folder
 * @param path the folder
 * @return true if it is
 */
bool isEyecamRecording(const std::string& eyecamHome, const std::string& path);

/**
 * The sessions, newest first (by folder name: they are dated).
 * @param root the sessions' folder
 * @param eyecamHome eyecam-rec's folder, where an eye video not moved in is looked for ("" = not looked for)
 * @return the list
 */
std::vector<Entry> list(const std::string& root, const std::string& eyecamHome = "");

/**
 * Delete a session's folder with everything in it (links not followed; only a session's name, right in root), and its
 * eye video left in eyecam-rec's folder (info.txt's video_left, only one of eyecam-rec's recordings there).
 * @param root the sessions' folder
 * @param name its name
 * @param error why not
 * @param eyecamHome eyecam-rec's folder ("" = a video left there stays)
 * @return true if deleted
 */
bool removeSession(const std::string& root, const std::string& name, std::string& error,
                   const std::string& eyecamHome = "");

/**
 * Whether a test fits: the longest one's eye video and kMarginBytes are free (or the free space isn't known).
 * @param freeBytes the free space (-1 = unknown)
 * @param reseat with the re-seat round
 * @return true if it fits
 */
bool fits(long long freeBytes, bool reseat);

/**
 * The space the longest test's eye video takes.
 * @param reseat with the re-seat round
 * @return bytes
 */
long long videoBytes(bool reseat);

// --- the whole session, without OpenVR ------------------------------------------------------------------------------

/** What the session's start writes into info.txt besides the label and the consent. */
struct Snapshot {
    std::string appVersion;
    std::string eyecamRec;
    std::string gazeSource;
    std::string eyeballInput;
    bool cameraLids = false;
    double trackerRate = NAN;
    double cameraFps = NAN;
    double ipdMm = NAN;
};

/** Where the sheet is. */
enum class Stage {
    Closed,    ///< nothing
    Setup,     ///< the owner: the label, the re-seat round, "Hand it over"
    Consent,   ///< the guest: what is recorded, "Agree and start" (the hold is on from here)
    Running,   ///< the test runs
    Finished,  ///< its result (the panel let go of the hold; frameeyeosc keeps it until the headset is taken off)
    List,      ///< the sessions, delete one
};

/** What the panel's sheet shows (main.cpp fills it in each loop; the panel only draws it and reports presses). */
struct Sheet {
    Stage stage = Stage::Closed;
    std::string label;               ///< (Setup) the label to use: the next "guest-N"
    bool reseat = false;             ///< (Setup) with the re-seat round
    long long freeBytes = -1;        ///< free space where the eye video goes (-1 = unknown)
    bool eyeData = false;            ///< frameeyeosc runs and gets eye data (the test needs it)
    bool videoOk = false;            ///< eyecam-rec is there and idle (the eye video can be recorded)
    bool holdKnown = false;          ///< status.json has guest_hold (a frameeyeosc that can hold)...
    bool held = false;               ///< ...and it says the hold is on
    View test;                       ///< (Running, Finished) the test
    std::string dir;                 ///< (Finished) its folder
    Info info;                       ///< (Finished) its info.txt as written
    bool ownerOk = true;             ///< (Finished) the owner's files all the same...
    std::vector<std::string> ownerChanged;  ///< ...or these changed
    std::string error;               ///< (Finished) a file that couldn't be written, or the folder not made
    bool cameras = false;            ///< (Finished) the eye cameras are in use (the owner may relearn them)
    bool videoPending = false;       ///< (Finished) the eye video not moved in yet
    std::vector<Entry> sessions;     ///< (List; also the row's count) the sessions kept
    long long sessionsBytes = 0;     ///< ...their size
    int confirm = -1;                ///< (List) the session asked about before deleting (its index), -1 none
    std::string message;             ///< (List) the last delete's outcome
};

/**
 * One guest session from the hand-over to its folder's last line: the owner's files read at the hand-over, the folder
 * made at the start (after the consent: a guest who declines leaves nothing), core.csv appended while it runs, the
 * files written at the end and the eye video moved in once eyecam-rec has ended it. Everything here writes only into
 * the session's folder (guest-test checks that).
 */
class Run {
public:
    Run() = default;
    ~Run();
    Run(const Run&) = delete;
    Run& operator=(const Run&) = delete;

    /**
     * The headset is handed over: the owner's files read now (they must be the same at the end).
     * @param dirs where they are
     * @param label the label (cleanLabel'ed)
     * @param reseat with the re-seat round
     */
    void handOver(const OwnerDirs& dirs, const std::string& label, bool reseat);

    /** The guest declined, or the sheet was closed before the start: nothing written, the hold off. */
    void cancel();

    /**
     * The guest agreed and the test starts: the folder made, the settings at the start copied into at_start/, info.txt
     * and core.csv begun.
     * @param root the sessions' folder
     * @param unixNow now (the consent's time and the start)
     * @param snapshot the versions and settings
     * @param error why not
     * @return true if the folder is there
     */
    bool begin(const std::string& root, double unixNow, const Snapshot& snapshot, std::string& error);

    /**
     * frameeyeosc's status while it runs: a core.csv row when its time moved on, the hold seen or not, the relaxed
     * values at the start and end.
     * @param s the status
     * @param unixNow when read
     * @param step the step shown
     */
    void status(const EyeStatus& s, double unixNow, int step);

    /**
     * The test ended: its files written, the owner's files compared.
     * @param view the test
     * @param rows its samples
     * @param shownAt when each step was shown
     * @param shownUnix ...on the wall clock
     * @param startedAt when it started (monotonic)
     * @param eyeLog the eye log's CSV in the folder ("" = none) or why not ("none: ...")
     * @param error why a file couldn't be written
     * @return true if all were
     */
    bool finish(const View& view, const std::vector<Row>& rows, const std::vector<double>& shownAt,
                const std::vector<double>& shownUnix, double startedAt, const std::string& eyeLog, std::string& error);

    /**
     * The eye video's end: moved into video/ (eyecam-rec's own folder in its home only), or left where it is.
     * @param eyecamHome eyecam-rec's folder (~/eyecam)
     * @param sessionDir the recording's folder to move in ("" = none)
     * @param reason why there is none ("" when there is one)
     * @param leftAt (sessionDir "") the recording left where it is ("" = none or not known): kept in info.txt as
     *               video_left when it is one of eyecam-rec's recordings, so the list shows it and deletes it with the
     *               session
     * @return the line info.txt now has for it
     */
    std::string videoEnded(const std::string& eyecamHome, const std::string& sessionDir, const std::string& reason,
                           const std::string& leftAt);

    /**
     * The hold is over (frameeyeosc says the headset was taken off, or a new hand-over): the owner's files compared
     * again with how they were at the hand-over, into info.txt (owner_at_release). Once per test, only for one that made
     * its folder.
     * @param error why info.txt couldn't be written
     * @return the comparison (ok() when nothing was to check)
     */
    OwnerCheck releaseCheck(std::string& error);

    /**
     * ...or it can't be: info.txt says why (the panel quitting before the headset came off).
     * @param why the reason
     */
    void releaseNotChecked(const std::string& why);

    /**
     * The owner ended the hold by hand (the left column's "the owner wears it", confirmed): said in info.txt next to
     * owner_at_release, which releaseCheck writes once frameeyeosc says the hold is over. Only while awaitingRelease.
     * @param unixNow the wall clock
     */
    void releasedByHand(double unixNow);

    /** @return true once the test made its folder and ended, until releaseCheck (or releaseNotChecked) */
    bool awaitingRelease() const { return !dir_.empty() && stage_ == Stage::Finished && !released_; }

    /** A new hand-over: forget it. */
    void reset();

    /** @return true from the hand-over until the test ended (the panel holds the owner's learning) */
    bool holding() const { return stage_ == Stage::Consent || stage_ == Stage::Running; }

    Stage stage() const { return stage_; }
    void setStage(Stage stage) { stage_ = stage; }
    const std::string& dir() const { return dir_; }
    const std::string& label() const { return label_; }
    bool reseat() const { return reseat_; }
    const Info& info() const { return info_; }
    const OwnerCheck& owner() const { return owner_; }
    bool videoPending() const { return videoPending_; }
    void setVideoPending(bool pending) { videoPending_ = pending; }
    /** @return how many owner files were read at the hand-over */
    size_t ownerCount() const { return before_.size(); }

private:
    Stage stage_ = Stage::Closed;
    OwnerDirs dirs_;
    std::vector<OwnerFile> before_;
    OwnerCheck owner_;
    std::string label_;
    bool reseat_ = false;
    std::string dir_;
    Info info_;
    std::FILE* core_ = nullptr;
    double lastCoreTime_ = 0.0;
    double lastFlush_ = 0.0;
    bool videoPending_ = false;
    bool released_ = false;

    void closeCore();
    bool writeInfo(std::string& error);
};

}  // namespace guest_test

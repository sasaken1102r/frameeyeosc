// frameeyeosc's status file (status.json), written about 10 times a second while it runs. The panel only reads it,
// and only while the panel is open.
#pragma once

#include "json.h"

#include <cmath>
#include <string>
#include <vector>

/** The eye data rate (samples a second) the panel shows in red ("low") below. */
constexpr double kLowTrackerRate = 60;

/** A pair of numbers (left and right, or x and y). NaN when missing. */
struct Pair {
    double v[2];

    /** @return true if both numbers are there */
    bool valid() const;
};

/** What the last whole eye fit did to the eyeball's maps (status.json "eyeball_map"; frameeyeosc's eyeball_map.rs). */
struct EyeballMapStatus {
    bool known = false;       ///< the object was there (a whole fit with gaze_source "eyeball" since frameeyeosc started)
    double at = 0.0;          ///< when (Unix seconds)
    std::string result;       ///< "fitted", "partial" (one eye's new, the other's kept), "kept" (the old map
                              ///< stays) or "not_made" (there is none)
    std::string reason;       ///< why not: "misses", "no_pupil", "not_settled" or "other"; "" when fitted
    std::string eye;          ///< the eye that is about: "left", "right", "both"; "" when not one eye's
    double misses[2] = {NAN, NAN};  ///< how far each eye's map missed its dots (degrees), where measured
};

/** The latest gaze capture frameeyeosc reports (asked for by the panel's eye fit). */
struct GazeCaptureStatus {
    bool present = false;
    long long id = 0;
    std::string target;
    bool done = false;        ///< finished ("done"), else still capturing ("running")
    bool hasAverage = false;  ///< x, y and spread are there (done with samples)
    double x = 0.0;           ///< raw combined gaze, before the zero point and gains
    double y = 0.0;
    double spread = 0.0;
    bool hasEyeX = false;      ///< xEye is there (done with samples, not the eyes-shut step)
    double xEye[2] = {0.0, 0.0};  ///< each eye's own raw sideways gaze, left / right
    bool hasOpenness = false;  ///< openness is there (done with samples)
    double openness[2] = {0.0, 0.0};  ///< each eye's average Frame openness, before any scale
    /** Each eye that the eye camera saw open while Valve's eye server read it closing, in most of the samples
     *  ("camera_open"; Valve's openness can get stuck at 0 for a whole wear): its openness above is not the eye's.
     *  False from a frameeyeosc before 0.7.7. */
    bool cameraOpen[2] = {false, false};
    int samples = 0;
    int received = 0;          ///< samples that came in after the skipped start (0 from frameeyeosc before 0.5.3)
    double rate = NAN;         ///< the tracker's rate over the capture (samples a second)
    /** Each eye's pupil pair (the eye server's, for the pupil map): the median over the samples averaged whose pair
     *  was fresh ("pupil_left" / "pupil_right"), and how many those were ("pupil_fresh"). Not from an older
     *  frameeyeosc. */
    bool hasPupil[2] = {false, false};
    double pupil[2][2] = {{0.0, 0.0}, {0.0, 0.0}};
    int pupilFresh[2] = {0, 0};
};

/** The eye cameras as frameeyeosc uses them ("camera"; from eyecam-rec, only while it runs). */
struct CameraStatus {
    bool known = false;             ///< "camera" is an object (null or missing: no eyecam-rec, or an older frameeyeosc)
    bool present = false;           ///< eyecam-rec's live values reach frameeyeosc
    int calibState = 0;             ///< eyecam-rec's calib_state as frameeyeosc sees it (bit 0 this wear, bit 1 user)
    bool recalibSuggested = false;
    bool used[2] = {false, false};       ///< the cameras drive this eye's eyelid and squint now (left, right)
    bool pupilUsed[2] = {false, false};  ///< ...and its pupil
    std::string error;              ///< why not, in frameeyeosc's words ("" = none)
};

/** One extra output as frameeyeosc sends to it now (status.json's "extras", from 0.10). */
struct ExtraLive {
    int index = 0;            ///< its place in extra_outputs, from 1
    std::string name;
    bool enabled = false;
    std::string format;       ///< "feo1" / "osc"; "" for an entry that can't be used
    std::string host;         ///< as written
    int port = 0;
    bool sending = false;     ///< turned on, usable, not paused and not refused
    std::string target;       ///< "IP:PORT" while sending ("" = none yet)
    std::string net;          ///< what kind of address target is: "lan", "vpn" or "public" ("" = none)
    double rate = 0.0;        ///< samples sent in the last second
    std::string refused;      ///< why it sends nothing although turned on ("same as main", "public address", ...)
    std::string lastError;    ///< what keeps it from sending while it should ("no Steam Link", "could not resolve:
                              ///< ...")
};

/** What the panel knows about frameeyeosc from status.json. */
struct EyeStatus {
    bool present = false;   ///< the file was read and parsed
    bool running = false;   ///< present, written less than 3 s ago, and its pid is alive
    std::string readError;  ///< why the file could not be used (for the log)

    int pid = 0;
    double time = 0.0;      ///< when it was written (Unix seconds)
    double started = 0.0;   ///< when frameeyeosc started (Unix seconds)
    bool sending = false;
    std::string output;     ///< "vrchat" / "livelink" / "frameeyeosc" (an older frameeyeosc's "etvr" shows as VRChat)
    std::string targetMode; ///< "auto" / "fixed"
    std::string target;     ///< "IP:PORT"; empty while the Steam Link PC is not found
    double rate = 0.0;      ///< samples sent in the last second
    double trackerRate = NAN;  ///< samples from the eye tracker in the last second (NaN before 0.5.3)
    double missedRate = NAN;   ///< samples the eye tracker published in the last second that frameeyeosc did not read
    double maxProcessingMs = NAN;  ///< the longest frameeyeosc took over one sample in the last second (ms)
    double droppedRate = NAN;  ///< datagrams dropped in the last second because the network was too busy
    bool tracking = false;  ///< eye data is coming in

    bool hasRaw = false;
    Pair openness {};        ///< Frame openness, left / right
    Pair opennessScaled {};  ///< after the per-eye scale (compared with the four lid marks)
    Pair gaze {};            ///< combined gaze x / y (-1..1), before smoothing
    bool hasSent = false;
    Pair lids {};            ///< what was sent (0..1 in the output's scale)
    Pair lidsVrcft {};       ///< the same in VRCFT's scale (0.75 = relaxed)
    Pair sentGaze {};        ///< gaze sent, x / y
    Pair rawGazeEye[2] {};   ///< each eye's own gaze before smoothing (left, right), x / y
    /// status.json's source_raw (frameeyeosc 0.11 on): the gaze source in use's own gaze before smoothing and the gaze
    /// scale (after the eye fit, the camera source, the hold while the eyes are shut, ...), where `gaze` above is
    /// Valve's own before anything of frameeyeosc's
    bool hasSourceRaw = false;
    std::string sourceRawName;  ///< whose: "valve", "eyeball" or "pupil"
    Pair sourceGaze {};         ///< combined, x / y (-1..1)
    Pair sourceGazeEye[2] {};   ///< each eye's (left, right)
    Pair sentGazeEye[2] {};  ///< each eye's gaze as sent (the combined one unless independent_eyes)
    Pair squint {};          ///< squint sent from the eye cameras, left / right (NaN while not sent)
    double pupilDilation = NAN;  ///< pupil dilation sent from the eye cameras (NaN while not sent)
    CameraStatus camera;     ///< the eye cameras
    std::string pupilTarget; ///< where the pupils go straight to VRChat in LiveLink mode ("host:9000"; "" = nowhere)
    bool extrasKnown = false;  ///< status.json has "extras" (frameeyeosc 0.10 on: it sends to other apps, lan_only)
    std::vector<ExtraLive> extras;  ///< one per extra_outputs entry, in order
    bool lanOnly = true;     ///< lan_only in effect (only with extrasKnown)
    std::string net;         ///< what kind of address target is: "lan", "vpn", "public" ("" = none, or older)
    std::string refused;     ///< why the main output's host isn't sent to ("public address", ...; "" = it is)
    std::string pupilNet;    ///< the same two for pupilTarget
    std::string pupilRefused;

    bool calibrationEnabled = false;
    Pair relaxed {};         ///< learned relaxed openness per eye (NaN = not learned)
    Pair scales {};          ///< the scale in use per eye
    bool learning = false;
    bool lidFitted[2] = {false, false};  ///< each eye uses the eye fit (no learning, no scale)

    std::string configPath;
    std::string calibrationPath;
    std::string configError;          ///< one line from frameeyeosc; empty if none
    std::string sourceError;          ///< why frameeyeosc can't read the eye tracker (it keeps trying); empty if it can
    std::string dominantEye;  ///< "left" / "right" while "Track Dominant Eye Only" is on; empty otherwise
    EyeballMapStatus eyeballMap;  ///< what the last whole fit did to the eyeball's maps
    /// With gaze_source "pupil" (status.json pupil_slip.short; false from an older frameeyeosc): each eye (left, right)
    /// whose last whole fit saw its glint pair too little to calibrate the slip correction (none until a whole fit
    /// calibrates it)
    bool pupilSlipShort[2] = {false, false};
    std::string eyeball;      ///< with gaze_source "eyeball": "in_use", or why the eye server's gaze is sent instead
                              ///< ("no_calibration", "no_camera", "no_map"); empty otherwise (or from an older one)
    bool opennessSaturated = false;  ///< a relaxed open eye reads 1.0 (SteamOS 0.4.3), so widening can't come through
    std::vector<std::string> locked;  ///< config keys set on the command line
    JsonValue effective;              ///< the settings in effect (config keys)
    GazeCaptureStatus capture;        ///< the latest gaze capture
    std::string gazeInUse;    ///< with gaze_source "pupil" and a pupil map: where the sent gaze comes from ("pupil",
                              ///< "left", "right", "hold", "valve"); empty otherwise
    bool hasGuestHold = false;  ///< status.json has "guest_hold" (a frameeyeosc that holds its learning for the guest
                                ///< eye test: guest_test.h)
    bool guestHold = false;     ///< ...the panel's guest test holds it now (from the hand-over until the headset
                                ///< was taken off after the test)
    bool guestHoldUntilOff = false;  ///< ...the panel has let go: held until the headset has been off for 5 s
    std::string lastError;            ///< the last problem frameeyeosc logged ("last_error"; "" = none, or an older one)
    double lastErrorTime = 0.0;       ///< ...when (Unix seconds)

    /**
     * Whether a config key is set on frameeyeosc's command line (only trusted while it runs).
     * @param name the key
     * @return true if locked
     */
    bool isLocked(const std::string& name) const;
};

/** Who was slow while the eye data rate is low. */
enum class TrackerRateCause {
    None,     ///< the rate is not low, or can't be told (no tracking, or a frameeyeosc before these numbers)
    Here,     ///< frameeyeosc was too slow to take the samples the eye tracker published
    Tracker,  ///< the eye tracker itself delivered few
};

/**
 * Who was slow while the eye data rate is low. frameeyeosc was, if the samples it missed would have made the rate
 * high enough, or if it took longer over one sample than a rate high enough leaves for each.
 * @param s the status
 * @return the cause (None while the rate is not low)
 */
TrackerRateCause trackerRateCause(const EyeStatus& s);

/**
 * The default place of status.json ($XDG_RUNTIME_DIR/frameeyeosc, or /run/user/<uid>/frameeyeosc).
 * @return the path
 */
std::string defaultStatusPath();

/**
 * Read status.json.
 * @param path the file
 * @param now the current Unix time in seconds (to tell a stale file)
 * @return the status (present = false if missing or unreadable)
 */
EyeStatus readStatus(const std::string& path, double now);

/**
 * The gaze the sidebar's pads show as "before smoothing": the gaze source in use's own (source_raw), or with a
 * frameeyeosc from before it, Valve's own (raw.gaze).
 * @param status the status
 * @param eye -1 the combined gaze, 0 the left eye's, 1 the right eye's
 * @return the gaze (not valid() when there is none)
 */
const Pair& gazeBeforeSmoothing(const EyeStatus& status, int eye);

/**
 * Parse the text of a status file (split out for --status tests and fake states).
 * @param text the JSON text
 * @param now the current Unix time in seconds
 * @param checkPid whether to check that the pid is alive
 * @return the status
 */
EyeStatus parseStatus(const std::string& text, double now, bool checkPid);

/**
 * The current Unix time in seconds.
 * @return seconds since 1970
 */
double unixNow();

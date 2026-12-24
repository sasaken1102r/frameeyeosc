// What the panel shows, put together from config.json, status.json and the autostart state, and the rules that
// several screens share (gaze presets, recommended settings per output, the order of the four lid marks).
#pragma once

#include "autostart.h"
#include "changelog.h"
#include "config.h"
#include "contrib.h"
#include "diag.h"
#include "extras.h"
#include "eye_rate.h"
#include "eyecam.h"
#include "eye_preview.h"
#include "frame_apps.h"
#include "gaze_fit.h"
#include "gaze_measure.h"
#include "slip_check.h"
#include "reseat_check.h"
#include "guest_test.h"
#include "ipd_screen.h"
#include "i18n.h"
#include "recorder.h"
#include "report.h"
#include "status.h"
#include "stored.h"
#include "update_check.h"

#include <string>
#include <vector>

/** The records of calibrations and eye fits as the panel shows them (report.h). */
struct RecordsView {
    std::string dir;                      ///< the records' folder (report::defaultDir, or --reports-dir)
    std::vector<report::Summary> list;    ///< newest first, as last read
    report::Summary opened;               ///< the record shown (its view)
    bool openedFound = false;             ///< ...its summary.json was read
    std::vector<report::FileInfo> files;  ///< ...its files with their sizes
    std::string lastFit;                  ///< the last eye fit's record, once written ("" = none since the start)
    std::string lastCalib;                ///< the last calibration's
    double lastWholeFit = 0.0;            ///< when the newest whole eye fit that worked started (Unix seconds, from
                                          ///< the records: report::lastWholeFit; 0 = none known)
};

/** The other Frame apps as the panel shows them (frame_apps::AppsManager, vendor/frame-apps). */
struct AppsView {
    std::vector<frame_apps::Entry> entries;  ///< the list (frameeyeosc itself left out), as AppsManager has it
    bool menuBusy = false;                   ///< the Konsole opened for the installer's menu is still open
};

/** Everything one frame of the panel is drawn from. */
struct PanelModel {
    ConfigFile config;           ///< config.json as last read
    EyeStatus status;            ///< status.json as last read
    AutostartState autostart;    ///< the systemd unit state
    std::string configPath;      ///< the file the panel writes
    std::string statusPath;      ///< the file the panel reads
    std::string panelError;      ///< the panel's own last write failure (English detail); empty if none
    bool panelErrorBroken = false;  ///< that failure was because config.json is broken
    Language language = Language::Ja;
    frame_updater::UpdateStatus update;  ///< new-release check and install (see frame-updater)
    gaze_fit::View fit;          ///< the eye fit session (Eye fit tab)
    ipd_screen::View ipd;        ///< "Measure IPD" (its page in place of the Eye fit tab's while it is open)
    gaze_measure::View measure;  ///< the gaze error check (Advanced > Debug tools, and the Eye fit tab's "Gaze source")
    gaze_measure::SourceErrors gazeSources;  ///< the last finished check's numbers for the "Gaze source" cards (kept
                                             ///< in panel.json: ui_state::readGazeSources)
    slip_check::View slip;       ///< the headset slip test (under it)
    reseat_check::View reseat;   ///< the headset re-seat test (beside it)
    guest_test::Sheet guest;     ///< the guest eye test (under them, developer only; its sheet on the Advanced tab)
    bool guestHeldHere = false;  ///< ...the panel holds the owner's learning for it (frameeyeosc's status says so too,
                                 ///< and after the panel let go, until the headset was off): the left column says so
    bool guestRefusedShown = false;  ///< ...a press it refused, said there for a few seconds
    bool guestMarker = false;    ///< ...frameeyeosc's marker that the hold waits for the headset to come off (held even
                                 ///< while its status is stale: frameeyeosc down)
    bool guestReleaseAsk = false;   ///< ...the owner's "the owner wears it" pressed: asking to confirm
    bool guestReleasing = false;    ///< ...confirmed: waiting for frameeyeosc to end the hold
    bool fitRetry = false;       ///< ...stopped by the dashboard opening while re-centering by itself, which tries
                                 ///< again once the dashboard is closed (auto_recenter::Watcher::fitEnded)
    recorder::View recording;    ///< the eye log (Advanced tab, and a mark in the left column while it records)
    std::vector<std::string> changelogDirs;  ///< where to look for CHANGELOG.md (changelog::defaultDirs)
    changelog::History history;  ///< the version history, read when it is opened
    eyecam::View eyecam;         ///< eyecam-rec, for the developer tab "Eye capture" (only shown while it runs)
    std::string eyecamDir;       ///< its folder (status.json and ctl.sock; eyecam::defaultDir or --eyecam-dir)
    diag::System system;         ///< SteamOS's version and the camera tool's checksum (the diagnostics page)
    RecordsView records;         ///< the records (the Advanced tab's "Having trouble", and the failure screens' bar)
    AppsView apps;               ///< the other Frame apps (the row at the bottom of "Version" and the list it opens)
    eye_preview::View preview;   ///< the eye preview's values and pictures (only while its sheet is open)
    contrib::View contrib;       ///< "Help train the AI" (Debug tools; its sheet on the Advanced tab)
    stored::View savedData;      ///< "Saved data" (the Data page): the eye logs' count, and each kind's delete
    std::string moduleLinkError; ///< why the Output tab's module link didn't open the browser ("" = none; its own
                                 ///< line under the link, never the eye cameras' setup's eyecam.spawnError)
    eye_rate::View eyeRate;      ///< SteamVR's eye camera speed (the left column's "Set 90", "Having trouble"'s row)
    bool cameraMaps[2] = {false, false};  ///< the camera sources' map files are there (eyeballMapFiles: [0] the
                                          ///< eyeball's, [1] the pupil position's; readCameraMaps)
};

/**
 * The value shown for a setting: the command-line value from status.json while it is locked there,
 * otherwise the value in config.json (or its default).
 */
class SettingsView {
public:
    /**
     * @param model the model (must outlive the view)
     */
    explicit SettingsView(const PanelModel& model) : model_(model) {}

    /**
     * Whether a key is set on frameeyeosc's command line.
     * @param name the key
     * @return true if the panel must not change it
     */
    bool locked(const std::string& name) const;

    /**
     * The value shown for a key.
     * @param name the key
     * @return the value (null for a nullable key that is automatic)
     */
    JsonValue value(const std::string& name) const;

    /**
     * A number key.
     * @param name the key
     * @return the number, or NaN if null
     */
    double number(const std::string& name) const;

    /**
     * A boolean key.
     * @param name the key
     * @return the value
     */
    bool flag(const std::string& name) const;

    /**
     * A string key.
     * @param name the key
     * @return the value
     */
    std::string text(const std::string& name) const;

    /**
     * The port in use: the "port" key, or the default of the output type when it is null.
     * @return the port
     */
    int port() const;

    /**
     * Whether "port" is null (follows the output type).
     * @return true if automatic
     */
    bool portIsDefault() const;

private:
    const PanelModel& model_;
};

/** The eye fit as config.json holds it (shown on the Eye fit tab even when frameeyeosc is not running). */
struct FitInConfig {
    bool gazeFitted = false;              ///< the zero point, a gain or the tilt is not the default
    bool lidsFitted[2] = {false, false};  ///< all four readings of that eye are set
    gaze_fit::Values values;              ///< hasLids when both eyes are fitted
};

/** The lid fit keys, [eye][closed, up, open, down]. */
extern const char* const kLidFitKeys[2][4];
/** The pupil map keys, [eye][yaw, yaw per u, yaw per v, pitch, pitch per u, pitch per v]. */
extern const char* const kPupilMapKeys[2][6];
/** The pupil centre keys, [eye][yaw, pitch]. */
extern const char* const kPupilCenterKeys[2][2];

/**
 * The eye fit in the settings.
 * @param view the settings
 * @return what is fitted, and the values
 */
FitInConfig fitInConfig(const SettingsView& view);

/**
 * Whether config.json holds a pupil map for both eyes (the eye server's pupil pair's map, which the whole fit writes
 * whatever gaze_source says: with "valve" the compare dot and the checks' pupils use it).
 * @param view the settings
 * @return true if both eyes' six values are set
 */
bool pupilMapInConfig(const SettingsView& view);

/**
 * Whether the gaze comes from the eye cameras: gaze_source "eyeball", or "pupil" (frameeyeosc runs it on the eyeball
 * engine with the pupil as its input: status.json's "eyeball" says how either does, and a whole fit with either makes
 * both their maps, with the four corners).
 * @param view the settings
 * @return true for "eyeball" or "pupil"
 */
bool eyeballGazeInConfig(const SettingsView& view);

/**
 * Whether a whole fit shows the four corners: frameeyeosc fits its two camera maps (eyeball and pupil position) on
 * nine dots at every whole fit while the eye cameras run, whatever gaze_source is, so with a camera source chosen, or
 * with eyecam-rec's live values reaching frameeyeosc (status.json "camera"."present"). Nothing the panel writes uses
 * the corners.
 * @param view the settings
 * @param status frameeyeosc's status
 * @return true to show them
 */
bool fitCorners(const SettingsView& view, const EyeStatus& status);

/**
 * The Eye fit tab's "Gaze source" card chosen: gaze_source as written ("eyeball", "pupil"; "valve" or anything else
 * reads as Valve, frameeyeosc's default).
 * @param view the settings
 * @return the source
 */
gaze_measure::GazeSource chosenGazeSource(const SettingsView& view);

/**
 * gaze_source's value for a card, as kGazeSources' index (PanelAction::SetGazeSource's arg).
 * @param source the card's source
 * @return 0 for Valve, 2 for the eyeball, 1 for the pupil position
 */
int gazeSourceArg(gaze_measure::GazeSource source);

/** What the eyeball source does now, as frameeyeosc says (status.json "eyeball"). */
enum class EyeballNow {
    NotChosen,  ///< another source (or frameeyeosc not running, or one too old to say)
    InUse,      ///< the eyeball's gaze is sent
    NoMap,      ///< the eye server's gaze is sent until the next whole eye fit makes the eyeball's map
    NoCamera,   ///< the eye server's gaze is sent: no factory eye-camera calibration, or no pupil shape from eyecam-rec
};

/**
 * What the eyeball source does now: chosen (eyeballGazeInConfig) and frameeyeosc running and saying so. Only InUse
 * makes "Fine-tune"'s gaze page grey: otherwise the eye server's gaze is sent, and its values shape it.
 * @param view the settings
 * @param status frameeyeosc's status
 * @return what it does
 */
EyeballNow eyeballNow(const SettingsView& view, const EyeStatus& status);

/**
 * Whether a key the eye fit writes is set on frameeyeosc's command line (then the fit can't run).
 * @param view the settings
 * @return true if any is locked
 */
bool fitKeysLocked(const SettingsView& view);

/** Whether each eye can widen by itself (lid_widen, for eyes with an eye fit). */
struct WidenState {
    int mode = 2;                        ///< index into kLidWidenModes (0 = off)
    bool fitted[2] = {false, false};     ///< the eye has a lid fit (the setting applies to it)
    bool room[2] = {false, false};       ///< ...and its straight-ahead reading leaves room below 1.000 to widen
};

/**
 * How lid_widen works out for each eye, the way frameeyeosc decides it (widen_room): a fitted eye has room when its
 * straight-ahead open reading plus the mode's widening start is at most 0.97 (the openness stops at 1.000). An eye
 * without room widens with the other eye; neither with room: no widening.
 * @param view the settings
 * @return the state
 */
WidenState widenState(const SettingsView& view);

/**
 * Bring a settings file from 0.5.x or earlier (no lid_widen in it) up to date, once: those versions ignored
 * lid_scale_left/right for an eye with a lid fit, so a value left there (1.15, say) would suddenly move that eye now
 * that the scale fine-tunes the fit. Such scales go back to null, and lid_widen is written ("normal", the default),
 * which marks the file as done (a scale set afterwards is kept).
 * @param root the config's root object (changed in place)
 * @param log what was changed, for the log (empty if only lid_widen was added)
 * @return true if root changed (lid_widen was missing)
 */
bool migrateLidScales(JsonValue& root, std::string& log);

/**
 * Bring a settings file from before the version 2 presets (version 1 or none) up to date, once: gaze smoothing that
 * exactly matches one of the old light / medium / strong presets becomes the new preset of the same name, and if it
 * did, a deadzone at the old default (0.02) becomes the new one (0.005). Any other values are the user's own and stay.
 * version is then written as 2, which marks the file as done.
 * @param root the config's root object (changed in place)
 * @param log what was changed, for the log (empty if nothing but the version)
 * @return true if root changed (the version was older)
 */
bool migrateGazePresets(JsonValue& root, std::string& log);

/**
 * Bring lid_open_snap from when it was a share of the eye's open reading (0.70 to 1.00) over to the sent eyelid
 * (VRCFT, 0 to 0.75), once: a value above 0.75 (and at most 1.00) becomes where it started for a fit that reads 0.025
 * shut and 1.000 open, to 0.01 (0.80 -> 0.53, the new default; 1.00 -> 0.75, off). frameeyeosc reads such a value
 * the same way (config.rs, snap_from_share). 0.70 and 0.75 already read as the new kind.
 * @param root the config's root object (changed in place)
 * @param log what was changed, for the log
 * @return true if root changed
 */
bool migrateLidOpenSnap(JsonValue& root, std::string& log);

/**
 * Give both eyes one sideways zero point, once (a version below 3): fits used to set each eye's own from Valve's
 * per-eye gaze straight ahead, which put whatever it read as how far away you look into it (+4° to -13° of turning in
 * or out on 2026-10-08). Differing gaze_offset_x_left / _right become their mean (to 0.001); each eye's gain stays.
 * version is then written as 3, which marks the file as done (zero points set apart by hand afterwards stay). Run after
 * migrateGazePresets, which only looks at files below version 2.
 * @param root the config's root object (changed in place)
 * @param log what was changed, for the log (empty if nothing but the version)
 * @return true if root changed (the version was older)
 */
bool migrateEyeOffsets(JsonValue& root, std::string& log);

/**
 * Bring an eye fit from before version 4 over to what the fit keeps now, once: only the zero point (gaze_offset_x / _y)
 * and the up gain carry over from one wear to the next, so the tilt goes to 0, the sideways and down gains to 1, and
 * each eye's own sideways zero point and gain are taken out (null); auto_recenter "tilt" becomes "center". version is
 * then written as 4, which marks the file as done. Run after migrateEyeOffsets, which only looks at files below
 * version 3.
 * @param root the config's root object (changed in place)
 * @param log what was changed, for the log (empty if nothing but the version)
 * @return true if root changed (the version was older)
 */
bool migrateFitPolicy(JsonValue& root, std::string& log);

/**
 * Take out what 0.10 removed, once: "output": "etvr" becomes "vrchat" (and a port of 8889 set with it, the ETVR
 * module's, null: VRChat's default), and eye_behavior goes (0.10 has only the behaviour that was 2). Whatever the
 * version.
 * @param root the config's root object (changed in place)
 * @param log what was changed, for the log (empty if only an eye_behavior of 2 went)
 * @return true if root changed
 */
bool migrateRemovedSettings(JsonValue& root, std::string& log);

/**
 * Whether a settings file still needs migrateLidScales, migrateGazePresets, migrateEyeOffsets, migrateFitPolicy,
 * migrateLidOpenSnap or migrateRemovedSettings (no lid_widen, a version below 4, a lid_open_snap above 0.75, the ETVR
 * output or eye_behavior).
 * @param root the config's root object
 * @return true if one of them would change it
 */
bool configNeedsMigration(const JsonValue& root);

/** The fit run by itself when the headset is put on (auto_recenter): nothing, or re-centering (one dot). */
enum class AutoRecenter { Off, Center };

/**
 * auto_recenter as written: "off" or "center". A true / false from before it had a choice reads as the default /
 * "off", and anything else ("tilt" from before 0.7.7 too) as the default, "center".
 * @param config the config
 * @return the kind
 */
AutoRecenter autoRecenter(const ConfigFile& config);

/**
 * Write an eye fit's result into config.json: the gaze zero point; for the whole fit also the gains (sideways and
 * down 1), the tilt (0), each eye's own sideways values taken out (null), each eye's lid readings, and
 * lid_scale_left/right back to null when it measured the eyelids (an old tweak must not sit on a new fit); an eye in
 * lidsKept keeps both its lid readings and its scale. The pupil map (whole fit, hasPupilMap) and the pupil centres
 * (both modes, hasPupilCenter) too, whatever gaze_source says, so they are there when it is switched.
 * @param root the config's root object
 * @param values the result
 * @param mode the mode
 */
void applyFitValues(JsonValue& root, const gaze_fit::Values& values, gaze_fit::Mode mode);

/**
 * What "Reset" on the Eye fit tab puts back to the defaults: the gaze fit, each eye's sideways values, the lid
 * readings, the per-eye lid scales (fine-tunes of the lid fit), and the pupil map and centres (gaze_source stays: it
 * is a choice, not a fit; without a map it acts as "valve").
 * @return the keys
 */
std::vector<std::string> fitResetKeys();

/**
 * The "Gaze source" row's choice into config.json: gaze_source, and when it goes to "valve" while the developer's checks
 * are hidden (EyePanel::devTools), gaze_debug_dots_compare off too. "Other gaze too" only shows with the eyeball then,
 * and left on with Valve, frameeyeosc would go on working out the pupil position's gaze for a dot nobody can turn off.
 * @param root config.json's object
 * @param source the source chosen ("valve", "eyeball" or "pupil")
 * @param devTools the developer's checks are shown (then the switch stays as it is)
 */
void applyGazeSource(JsonValue& root, const std::string& source, bool devTools);

/**
 * gaze_source "eyeball"'s map files, which frameeyeosc keeps next to config.json (its eyeball_map.rs: the eyeball
 * filter's `eyeball_map`, and eyeball_input "pupil"'s `eyeball_map_pupil`). "Reset" on the Eye fit tab and "Reset all"
 * remove both before writing config.json; frameeyeosc stops using their maps when it reads config.json again.
 * @param configPath config.json's path
 * @return the two files' paths (empty when configPath has no folder)
 */
std::vector<std::string> eyeballMapFiles(const std::string& configPath);

/**
 * Looks whether the camera sources' map files are there (PanelModel::cameraMaps), next to configPath. Only looks:
 * frameeyeosc writes them at a whole fit.
 * @param model the model (its configPath; cameraMaps set)
 */
void readCameraMaps(PanelModel& model);

/**
 * Whether choosing a source on the Eye fit tab's "Gaze source" sends its gaze at once: Valve always; a camera source
 * once its map is there (cameraMaps) and, when it is the one chosen, frameeyeosc doesn't say it waits for one (status
 * "eyeball" "no_map"). Otherwise its button says the whole fit comes next.
 * @param model the model
 * @param view the settings shown
 * @param source the source
 * @return true when its map is ready
 */
bool gazeSourceMapReady(const PanelModel& model, const SettingsView& view, gaze_measure::GazeSource source);

/**
 * What a re-center ("Re-center only", and the automatic one when the headset is put on) writes, and so what "Clear
 * center correction" puts back to the defaults: the gaze's zero point, gaze_offset_x and gaze_offset_y, and each eye's
 * pupil centre (applyFitValues with gaze_fit::Mode::Center; null: the pupil map as the whole fit made it). Not the
 * gains, the tilt, each eye's own sideways values, the lid fit, the lid scales or the pupil map.
 * @return the keys
 */
std::vector<std::string> centerResetKeys();

/**
 * The centre correction "Clear center correction" can take out now: the centerResetKeys that are not locked (set on
 * frameeyeosc's command line) and not at their defaults already.
 * @param view the settings
 * @return those keys (empty: nothing to clear, the button is grey)
 */
std::vector<std::string> centerCorrection(const SettingsView& view);

/**
 * Put keys back to their defaults in config.json (the keys "Reset" or "Clear center correction" take out).
 * @param root the config's root object
 * @param names the keys (each in the settings table)
 */
void applyDefaults(JsonValue& root, const std::vector<std::string>& names);

/** A gaze smoothing preset (the three One Euro values). */
struct GazePreset {
    double minCutoff;
    double beta;
    double dCutoff;
};

/**
 * The three gaze presets: light, medium (= the defaults), strong.
 * @return the presets
 */
const GazePreset* gazePresets();

/**
 * Which preset the current values match.
 * @param view the settings
 * @return 0..2, or -1 for custom values
 */
int matchingGazePreset(const SettingsView& view);

/** An eyelid smoothing preset (the two One Euro values). */
struct LidPreset {
    double minCutoff;
    double beta;
};

/** How many eyelid smoothing presets there are. */
constexpr int kLidPresetCount = 4;

/**
 * The eyelid smoothing presets: light, medium (= the defaults), strong, max.
 * @return the presets
 */
const LidPreset* lidPresets();

/**
 * Which eyelid preset the current values match.
 * @param view the settings
 * @return 0..kLidPresetCount - 1, or -1 for custom values
 */
int matchingLidPreset(const SettingsView& view);

/** One key and the value to write. */
struct SettingChange {
    const char* key;
    JsonValue value;
};

/**
 * The output type a SetOutput / PromptYes button stands for.
 * @param arg 0 VRChat, 2 LiveLink, 3 FrameEyeOSC (anything else is VRChat; 1 was ETVR, removed in 0.10)
 * @return kOutputVrchat, kOutputLivelink or kOutputModule
 */
const char* outputOfArg(int arg);

/**
 * The button argument of an output type (the other way round from outputOfArg).
 * @param output the "output" value
 * @return 0 VRChat, 2 LiveLink, 3 FrameEyeOSC; -1 for anything else
 */
int argOfOutput(const std::string& output);

/**
 * The recommended settings of an output type (asked once after switching). Locked keys are left out: the default
 * gaze and eyelid smoothing (neither VRChat nor the LiveLink and FrameEyeOSC modules smooth anything).
 * @param output kOutputVrchat, kOutputLivelink or kOutputModule
 * @param view the settings (to skip locked keys)
 * @return the changes
 */
std::vector<SettingChange> recommendedSettings(const std::string& output, const SettingsView& view);

/**
 * The range a lid mark may move in without passing its neighbours (closed < open <= widen start <= widest), or
 * a lid fit reading in (closed at least 0.1 below the three open readings).
 * @param name one of the four lid keys, or a lid fit key
 * @param view the settings
 * @param low lower bound (written)
 * @param high upper bound (written)
 */
void lidMarkBounds(const std::string& name, const SettingsView& view, double& low, double& high);

/**
 * Format a number of a key with its decimals (e.g. "0.30").
 * @param name the key
 * @param value the number
 * @return the text ("—" for NaN)
 */
std::string formatSetting(const std::string& name, double value);

/**
 * A multiplier as a percentage, to the nearest whole one (1.0 -> "100%", 0.25 -> "25%").
 * @param value the multiplier
 * @return the text ("—" for NaN)
 */
std::string formatPercent(double value);

/** The gaze scale keys in their linked pairs: [0] left and right, [1] up and down (the first of each leads). */
extern const char* const kGazeScaleKeys[2][2];

/**
 * Which linked pair a gaze scale key is in.
 * @param name a key
 * @return 0 (left / right), 1 (up / down), or -1 for any other key
 */
int gazeScalePair(const std::string& name);

/**
 * Whether a pair's lock shows closed (linked) when the panel starts: as it was left, but open when the two values
 * differ (a closed lock means they are the same).
 * @param saved the lock as remembered (panel.json)
 * @param first the pair's first value (left / up)
 * @param second its second value (right / down)
 * @return true to show it linked
 */
bool gazeScaleLinkShown(bool saved, double first, double second);

/**
 * Whether a pair's lock can be used: neither of its values is locked by the command line. Otherwise it shows open and
 * can't be pressed, and − / ＋ move each value on its own (the one locked there doesn't move, so the two can differ).
 * @param view the settings
 * @param pair 0 (left / right) or 1 (up / down)
 * @return true if usable
 */
bool gazeScaleLinkUsable(const SettingsView& view, int pair);

/**
 * What − / ＋ on a gaze scale writes: the key one step on, and while its pair is linked (and the lock usable, see
 * gazeScaleLinkUsable) the other key to the same value.
 * @param view the settings
 * @param name the key pressed
 * @param direction -1 or +1
 * @param linked its pair's lock is closed
 * @return the changes (empty if nothing moves)
 */
std::vector<SettingChange> gazeScaleStep(const SettingsView& view, const std::string& name, int direction, bool linked);

/**
 * What closing a pair's lock writes: the second value set to the first (right := left, down := up), unless they are
 * the same already or the second is locked by the command line.
 * @param view the settings
 * @param pair 0 (left / right) or 1 (up / down)
 * @return the changes (empty if nothing changes)
 */
std::vector<SettingChange> gazeScaleRelink(const SettingsView& view, int pair);

/**
 * The IP part of an "IP:PORT" target ("[v6]:port" loses its brackets).
 * @param target the target
 * @return the host, or "" if there is none
 */
std::string hostOfTarget(const std::string& target);

/**
 * The port of an "IP:PORT" target.
 * @param target "IP:PORT" or "[IPv6]:PORT"
 * @return the port, or 0
 */
int portOfTarget(const std::string& target);

/**
 * extra_outputs as shown: config.json's, or frameeyeosc's while it is locked by its command line (--extra).
 * @param model the model
 * @return the list
 */
extras::List extrasList(const PanelModel& model);

/**
 * Whether the Output tab shows "EyeTrackingActive type" (eye_tracking_active): for VRChat directly, and in the other
 * modes while extra_outputs has an osc entry that frameeyeosc may use (one of the first three, switched on or off),
 * since osc extras send EyeTrackingActive in that type too.
 * @param output the "output" setting
 * @param list extra_outputs as shown (extrasList)
 * @return true to show it
 * @example
 * activeTypeRowShown(kOutputLivelink, list)  // true while list has an osc entry
 */
bool activeTypeRowShown(const std::string& output, const extras::List& list);

/**
 * The destinations an extra output must not repeat, as far as the panel can tell: the main output's (as frameeyeosc
 * sends to it now, or as set), the Steam Link PC's and the pupils' (LiveLink).
 * @param model the model
 * @return them
 */
extras::Taken extrasTaken(const PanelModel& model);

/** Where the eyelids come from, as frameeyeosc reports it (the eye capture tab's line under camera_lids). */
enum class CameraUse {
    Unknown,        ///< frameeyeosc isn't running, or doesn't report the cameras (no eyecam-rec, or older)
    Off,            ///< camera_lids is off: Valve's values
    Both,           ///< the cameras drive both eyes
    Left,           ///< only the left eye (the right one: Valve's)
    Right,          ///< only the right eye
    NotCalibrated,  ///< Valve's values: not calibrated for this wear
    Warming,        ///< Valve's values: eyecam-rec is still learning the relaxed eyes for this wear
    NoCamera,       ///< Valve's values: no live camera values reach frameeyeosc
    Error,          ///< Valve's values: frameeyeosc gives a reason (CameraStatus::error)
    Valve,          ///< Valve's values, for no reason given
};

/**
 * Where the eyelids come from now. The camera values in use win over everything (camera_lids off but still used
 * means frameeyeosc hasn't caught up yet); otherwise why not: the setting, no camera values, no baseline for this
 * wear (neither calibrated nor learned by itself: still learning it while eyecam-rec says so), frameeyeosc's own
 * reason.
 * @param status frameeyeosc's status
 * @param cameraLids the camera_lids setting
 * @param warming eyecam-rec is learning the relaxed eyes now (eyecam::baselineWarming)
 * @return the case
 */
CameraUse cameraUse(const EyeStatus& status, bool cameraLids, bool warming = false);

/**
 * Whether the eye cameras' page shows "learning your relaxed eyes (N s left)": while eyecam-rec learns them, but not
 * while frameeyeosc gets no camera values (the headset is off: the countdown doesn't move then).
 * @param warming eyecam-rec is learning the relaxed eyes (eyecam::baselineWarming)
 * @param use what drives the eyelids (cameraUse)
 * @return true to show it
 */
bool warmingShown(bool warming, CameraUse use);

/**
 * Whether the eye cameras' page shows "learned your relaxed eyes": once learned, and only while camera values arrive,
 * as for warmingShown (eyecam-rec reading the cameras live, and frameeyeosc getting their values). Otherwise the "Now"
 * row says the cameras aren't read, and a green "learned" next to it would contradict it.
 * @param learned eyecam-rec has a baseline for this wear (ready, or calib_state bit 0 or 2) and isn't learning now
 * @param live eyecam-rec reads the cameras live ("live")
 * @param use what drives the eyelids (cameraUse)
 * @return true to show it
 */
bool learnedShown(bool learned, bool live, CameraUse use);

/**
 * Whether the eye cameras are in use for "Relearn my eyes": they drive one or both eyelids, or eyecam-rec is learning
 * the relaxed eyes before they do (Warming).
 * @param use what drives the eyelids (cameraUse)
 * @return true if so
 */
bool relearnUse(CameraUse use);

/**
 * How many rows of the eye cameras' "When..." box fit between `top` and `bottom` (0: leave the box out). The box is
 * 40 px plus 30 per row; `bottom` is where it must end (the caller keeps its gap to what is under it).
 * @param top the box's top
 * @param bottom the lowest its bottom may be
 * @return 0..3
 */
int helpRows(double top, double bottom);

/** The "When..." box's height for this many rows (helpRows). */
double helpBoxHeight(int rows);

/** The short state after the Basic tab's eye camera switch. */
enum class CameraBrief {
    Both,     ///< both eyes on the cameras
    Left,     ///< only the left
    Right,    ///< only the right
    Off,      ///< camera_lids off
    Warming,  ///< learning the relaxed eyes for this wear
    Waiting,  ///< anything else: neither eye on the cameras yet (the headset off, frameeyeosc not running, ...)
};

/**
 * The short state after the Basic tab's eye camera switch, from the same things as the eye cameras page's "Now" row.
 * @param status frameeyeosc's status
 * @param cameraLids the camera_lids setting
 * @param warming eyecam-rec is learning the relaxed eyes (eyecam::baselineWarming)
 * @return the state
 */
CameraBrief cameraBrief(const EyeStatus& status, bool cameraLids, bool warming);

/**
 * Whether the Output tab shows "Send pupils straight to VRChat": only for LiveLink (whose module has no pupils), and
 * only while the eye cameras are in use (eyecam::inUse), which are where the pupils come from.
 * @param output the "output" setting
 * @param camera the eye cameras are in use
 * @return true to show it
 */
bool pupilsRowShown(const std::string& output, bool camera);

/**
 * Whether the Output tab shows the dashed line "with the eye cameras, pupil size goes out too" in place of its pupil
 * rows: where those would be (VRChat directly, LiveLink) while the eye cameras aren't in use, and for FrameEyeOSC, which
 * carries them too (through VRCFT, so it has no pupil rows).
 * @param output the "output" setting
 * @param camera the eye cameras are in use
 * @return true to show it
 */
bool pupilsLineShown(const std::string& output, bool camera);

/**
 * Note how starting a program outside the panel went (setup_tools::spawnDetached): the Output tab's module link writes
 * and clears only its own line (moduleLinkError), the eye cameras' setup (its Konsole, the video) only eyecam.spawnError,
 * so neither shows up on the other's screen.
 * @param model the model
 * @param modulePage the module link (PanelAction::OpenModulePage) started it, not the setup
 * @param error why it didn't start ("" = it started: that line is cleared)
 */
void noteSpawnResult(PanelModel& model, bool modulePage, const std::string& error);

/**
 * Whether the Output tab shows the red line under the module link: only for FrameEyeOSC (the link is there), and only
 * while the last press of the link failed.
 * @param output the "output" setting
 * @param error moduleLinkError
 * @return true to show it
 */
bool moduleLinkErrorShown(const std::string& output, const std::string& error);

/** How the Output tab shows "How the avatar takes pupils" (pupil_bits). */
enum class PupilBitsRow {
    Hidden,  ///< not there: the eye cameras not in use, or FrameEyeOSC (VRCFT sends them in whatever form the avatar
             ///< takes)
    Greyed,  ///< there, but the pupils don't go straight to VRChat now (LiveLink with pupils_to_vrchat off)
    Usable,  ///< there and in effect
};

/**
 * How the Output tab shows "How the avatar takes pupils" (pupil_bits): wherever the pupils go to VRChat straight from
 * frameeyeosc, so while the eye cameras are in use, for VRChat directly and for LiveLink (under "Send pupils straight
 * to VRChat"). Greyed while they don't go there: LiveLink with pupils_to_vrchat off.
 * @param output the "output" setting
 * @param camera the eye cameras are in use (eyecam::inUse)
 * @param pupilsToVrchat pupils_to_vrchat
 * @return how it shows
 */
PupilBitsRow pupilBitsRow(const std::string& output, bool camera, bool pupilsToVrchat);

/** The sentence at the bottom of the eye cameras' page (eyecam-rec idle, set up). */
enum class CameraLine {
    BothVrchat,  ///< the cameras drive both eyes, sent to VRChat
    Both,        ///< ...to another receiver (VRCFT)
    Left,        ///< only the left eye (the right one: Valve's values)
    Right,       ///< only the right eye
    Warming,     ///< learning the relaxed eyes (camera values arriving)
    PutOn,       ///< the headset is off: the cameras start once it is on
    Off,         ///< camera_lids off: Valve's values only
    Reason,      ///< anything else: the same reason as the "Now" row
};

/**
 * The sentence at the bottom of the eye cameras' page, from the same things as its "Now" row, so the two never
 * disagree: the cameras in use first (both eyes, or one), then the setting off, then (with the cameras read live)
 * learning the relaxed eyes, the headset off (the eyes not seen), and otherwise the row's own reason.
 * @param use what drives the eyelids (cameraUse)
 * @param warming eyecam-rec is learning the relaxed eyes (eyecam::baselineWarming)
 * @param live eyecam-rec reads the cameras live
 * @param locked eyecam-rec's cameras see the eyes
 * @param vrchat the output is VRChat itself (not VRCFT)
 * @return the sentence
 */
CameraLine cameraLine(CameraUse use, bool warming, bool live, bool locked, bool vrchat);

/**
 * Whether the eye cameras drive both eyelids now (frameeyeosc's camera.used): then widening is their sensitivity, and
 * the Eyelids tab shows that in Widen's place.
 * @param status frameeyeosc's status
 * @return true while it runs and both eyes are on the cameras
 */
bool lidsFromCameras(const EyeStatus& status);

/**
 * Whether the eye cameras measure how far open the eyes are (frameeyeosc's Live::lids_measured): with the user
 * calibration (calib_state bit 1) and this wear's levels (bit 2). Without it an eye on the cameras gets only their
 * closing and widening; between closed and relaxed open its eyelid is Valve's.
 * @param status frameeyeosc's status
 * @return true while both bits are set
 */
bool cameraHalfLids(const EyeStatus& status);

/** What the Eyelids tab's one widening slider ("見開きの出やすさ") drives. */
enum class WidenControl {
    Camera,     ///< the cameras drive both eyelids: eyecam-rec's widen_sensitivity
    Mixed,      ///< one eye on the cameras: their sensitivity, and lid_widen's nearest level for the other (Valve) eye
    Valve,      ///< Valve's values: lid_widen's four levels (stops at 0, 1/3, 2/3, 1)
    Saturated,  ///< Valve's values on a SteamOS that caps openness at 1.0, no camera: nothing to drive (greyed)
};

/** The widening slider as the Eyelids tab shows it. */
struct WidenSlider {
    WidenControl control = WidenControl::Valve;
    bool unfittedNote = false;  ///< an eye on Valve's values has no eye fit: it widens only near the top of Valve's values
};

/**
 * What the widening slider drives now, from where the eyelids come from (frameeyeosc's camera.used) and the eye fit:
 * the cameras for both eyes, for one (and lid_widen for the other), lid_widen alone, or, with no camera on a SteamOS
 * whose openness tops out at 1.0, nothing.
 * @param view the settings (the eye fit, for the note)
 * @param status frameeyeosc's status
 * @return the slider
 */
WidenSlider widenSlider(const SettingsView& view, const EyeStatus& status);

/**
 * The lid_widen level nearest a slider position (its four stops).
 * @param value 0..1
 * @return 0 (off) .. 3 (high)
 */
int widenLevelAt(double value);

/**
 * The slider position of a lid_widen level.
 * @param level 0..3
 * @return 0..1
 */
double widenStop(int level);

/**
 * The new release's summary shown under the update row: the Japanese one on a Japanese panel when the release text
 * has one, otherwise the English one.
 * @param update the update status
 * @param language the panel's language
 * @return the text, or "" when no newer release is available (going back to an older one has none) or it has no
 *         summary
 */
std::string updateNotes(const frame_updater::UpdateStatus& update, Language language);

/** What the Version page says about test versions (frame-updater's beta channel). */
struct TestVersionView {
    bool badge = false;      ///< "Test version available" beside "Get test versions": it is off and a newer one exists
    bool using_ = false;     ///< the running version is a test version ("Using test version X" when up to date)
    bool keepHint = false;   ///< the hint says the test version stays (it is off while a test version runs)
    bool offered = false;    ///< the offered new version is a test version ("Test version X is available")
    /// The regular version below the running test version is offered going back to (it is off): "You can go back to
    /// the regular version X" and "Go back", only on this page (no notice, no dot: it isn't news, and it stays offered
    /// for as long as the test version runs)
    bool back = false;
};

/**
 * @param update the update status
 * @return true if it calls for the notice under the main tab and the dot on "Version": a newer release, an install
 *         running or just done. Going back from a test version doesn't (the Version page offers it)
 */
bool updateNotice(const frame_updater::UpdateStatus& update);

/**
 * @param update the update status (testVersion is filled while "Get test versions" is off)
 * @param betaOn whether "Get test versions" is on
 * @return what to show
 */
TestVersionView testVersionView(const frame_updater::UpdateStatus& update, bool betaOn);

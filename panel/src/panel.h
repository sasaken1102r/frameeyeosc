// The dashboard panel (drawing and hit testing) and its thumbnail. Every color comes from theme.h, so that
// --contrast-report checks what is drawn.
#pragma once

#include "host_entry.h"
#include "intro.h"
#include "model.h"
#include "ui_state.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <functional>
#include <map>
#include <string>
#include <utility>
#include <vector>

class FontSet;
struct Pen;
struct Color;
typedef struct _cairo cairo_t;
typedef struct _cairo_surface cairo_surface_t;

/** What a button does. */
enum class PanelAction {
    None,
    Tab,               ///< switch tab (handled inside the panel; arg = tab)
    SetBool,           ///< key = arg != 0
    SetInteger,        ///< key = arg (an integer setting, within its spec)
    Step,              ///< key += arg * step
    HostAuto,          ///< host = "auto"
    FixHost,           ///< host = the IP frameeyeosc sends to now
    PortDefault,       ///< port = null
    SetOutput,         ///< output = outputOfArg(arg) (0 vrchat, 2 livelink, 3 frameeyeosc), port = null, then ask
                       ///< about the recommendation
    SetActiveType,     ///< eye_tracking_active = kActiveTypes[arg] (bool, float, off)
    Preset,            ///< gaze smoothing preset arg (0 light, 1 medium, 2 strong)
    NumberOn,          ///< key = its default, or its onNumber if that is off (for numbers where 0 means off)
    NumberOff,         ///< key = 0
    CalibrationReset,  ///< calibration_reset + 1
    ScaleAuto,         ///< lid_scale_left/right = null
    ScaleFixed,        ///< lid_scale_left/right = the scales in use
    PrefixFt,          ///< prefix = "/FT"
    PrefixNone,        ///< prefix = ""
    Language,          ///< language = arg (0 ja, 1 en)
    AutostartOn,
    AutostartOff,
    PromptYes,         ///< apply the recommendation for output arg (the prompt closes itself)
    PromptNo,
    ResetAll,          ///< only returned on the confirming second press
    Quit,              ///< only returned on the confirming second press
    UpdateCheck,       ///< look for a new release now (ignores the 24 h cache)
    UpdateInstall,     ///< ask whether to install the new release (the caller opens the update prompt)
    UpdateConfirm,     ///< install it (the prompt closes itself)
    UpdateCancel,
    UpdateDismiss,     ///< close the "installed" / "failed" message
    UpdateBeta,        ///< "Get test versions": arg 1 on, 0 off (the panel keeps it, updateBeta; the caller saves it)
    FitStart,          ///< eye fit: the whole fit (the caller starts the session)
    FitCenter,         ///< eye fit: the re-wear fit, as auto_recenter says (re-center only when it is off)
    FitStop,           ///< eye fit: stop the running fit
    SetAutoRecenter,   ///< auto_recenter = kAutoRecenterModes[arg]
    RecordToggle,      ///< start the eye log, or stop it (the caller runs the recorder)
    FitReset,          ///< the fit back to the defaults (fitResetKeys: the gaze fit, lid_fit_*, lid_scale_*)
    FitCenterClear,    ///< "Clear center correction": what a re-center writes back to the defaults (centerResetKeys,
                       ///< those in centerCorrection; the caller writes them and tells the panel, noteCenterCleared)
    FitDetails,        ///< open / close "Fine-tune" (handled inside the panel)
    FitDetailsPage,    ///< show arg (0 gaze, 1 eyelids) under "Fine-tune" (handled inside the panel)
    FitHelp,           ///< the Eye fit tab's help page: arg 1 open ("What each button does"), 0 back (inside the panel)
    FitMenu,           ///< the Eye fit tab's "..." menu: arg 1 open, 0 closed (handled inside the panel)
    GazeSourcePick,    ///< show "Gaze source"'s row arg (GazeSource) in the detail panel (handled inside the panel)
    IpdOpen,           ///< "Measure IPD" at the Eye fit tab's foot, and "Measure again" on its pages (the caller runs it)
    IpdClose,          ///< ...its pages' "Stop" / "Close"
    IpdBack,           ///< ...its pages' "Back to the earlier result"
    IpdStartOver,      ///< ...its result's "Start over" (the earlier results cleared, then measured)
    LidsPage,          ///< show the Eyelids tab's sub-tab arg (LidsPage; handled inside the panel, which opens the tab;
                       ///< the caller remembers it, see lidsPage)
    GazePage,          ///< show the Gaze tab's sub-tab arg (GazePage; handled inside the panel, which opens the tab;
                       ///< the caller remembers it, see gazePage)
    GazeScaleLink,     ///< the gaze scale's lock for pair arg (0 left / right, 1 up / down): the panel opens or closes
                       ///< it (gazeScaleLinked); the caller, once it is closed, sets the second value to the first
                       ///< (gazeScaleRelink) and remembers the locks
    SetLidWiden,       ///< lid_widen = kLidWidenModes[arg]
    LidPreset,         ///< eyelid smoothing preset arg (0 light, 1 medium, 2 strong, 3 max)
    NumberSlider,      ///< a setting's slider (key): pressed and dragged inside the panel; the caller takes the value
                       ///< with takeNumberSlider and writes it (SetNumber)
    SetNumber,         ///< key = arg / 1000 (onto its step grid)
    HostEnter,         ///< open the keypad for the target PC (the caller fills in the host now)
    PortEnter,         ///< the port row's value: open the keypad for the port, arg = the port now (handled inside)
    KeypadKey,         ///< a keypad key: arg = '0'-'9', '.' (the address's only) or host_entry::kBackspace (handled
                       ///< inside the panel)
    KeypadOk,          ///< the keypad's OK: for the target PC, the caller checks and writes the typed host; for a
                       ///< port, checked inside and handed on as SetInteger (key::kPort) or put in "Other apps"' draft
    KeypadCancel,      ///< close the keypad (handled inside the panel)
    HistoryOpen,       ///< open the version history on the Advanced tab (the panel opens it; the caller reads the
                       ///< changelog)
    HistoryClose,      ///< back to the Advanced tab (handled inside the panel)
    HistoryRow,        ///< open version row arg, or close it if it is open (handled inside the panel)
    HistoryScroll,     ///< scroll the version history a third of its height, arg -1 up / 1 down (handled inside)
    EyecamStart,       ///< eye capture tab: open the light warning before a start (handled inside the panel)
    EyecamChoose,      ///< a button in the light warning: arg = eyecam::StartChoice (the panel returns only the two
                       ///< starts; the caller sends eyecam::startCommand to eyecam-rec's socket)
    EyecamStop,        ///< eye capture tab: send "stop"
    EyecamCalib,       ///< a calibration: arg = eyecam::Calib (the panel shows the eye capture tab; the caller sends
                       ///< eyecam::calibCommand)
    EyecamRelearn,     ///< "Relearn my eyes": the caller sends eyecam::kRelearnCommand
    EyecamSensitivity, ///< the widening sensitivity slider: pressed and dragged inside the panel; the caller takes
                       ///< the value with takeSensitivity / sensitivityDragging
    EyecamLidVeto,     ///< the eyelid veto's switch: arg 1 on / 0 off (the caller sends eyecam::lidVetoCommand)
    EyecamSource,      ///< the eye cameras page's "How the video is taken": arg = eyecam::SourceChoice (the caller sends
                       ///< eyecam::sourceCommand)
    SetupKonsole,      ///< the eye cameras' setup: open a Konsole with the command typed in (arg 0 = the tool's install,
                       ///< 1 = passwd, 2 = the tool's removal: setup_tools::KonsoleCommand; the caller starts it, never
                       ///< from --dump-png)
    SetupVideo,        ///< ...open the setup video (only shown with a video URL)
    OpenModulePage,    ///< Output tab: open the FrameEyeOSC module's releases page in the Frame's Chromium
    SetupProceed,      ///< ...on to the usual page (its "start using", or "continue" with the standard widening)
    SetupBegin,        ///< "Get started" under what the eye cameras add: on to the setup checklist (handled inside)
    EyecamBack,        ///< "Back" on a failed calibration's or recording's error: dismiss it in the panel only
                       ///< (SetupFlow::dismissError; eyecam-rec stays in "error" until the next command)
    DiagOpen,          ///< open the diagnostics page on the Advanced tab (the panel opens it; the caller reads the
                       ///< camera tool's checksum)
    DiagClose,         ///< back to the Advanced tab (handled inside the panel)
    AdvancedScroll,    ///< scroll the Advanced tab's page (or all records) a third of its view, arg -1 up / 1 down
                       ///< (handled inside)
    AdvancedPage,      ///< show the Advanced tab's sub-tab arg (AdvPage; handled inside the panel, which opens the tab;
                       ///< the caller remembers it, see advPage)
    RecordOpen,        ///< open record arg (an index into the records as last drawn; the panel opens its view on the
                       ///< Advanced tab, the caller reads it: recordShown)
    RecordsAll,        ///< open the list of all records (the panel opens it; the caller reads them again)
    RecordBack,        ///< back from a record (to the list it came from) or from all records (handled inside)
    AppsOpen,          ///< the row at the bottom of "Version": open the list of the other Frame apps (the panel opens it;
                       ///< the caller fetches the list if it is due)
    AppsClose,         ///< the list's cross: back to "Version" (handled inside)
    AppsInstall,       ///< an app's "Install" in the list: arg = its index in the list as last drawn (the panel opens
                       ///< the confirmation)
    AppsMenu,          ///< the list's "Open the installer": the confirmation for the installer's menu (handled inside)
    AppsScroll,        ///< scroll the list a third of its view, arg -1 up / 1 down (handled inside)
    AppsCancel,        ///< the confirmation's "Cancel": back to the list (handled inside)
    AppsLaunch,        ///< the confirmation's "Open in Konsole": the caller opens the installer for appsConfirmKey()
                       ///< and gives the result to setAppsLaunchResult (never from --dump-png)
    PreviewOpen,       ///< the left column's "Eye preview": open the sheet, or close it if it is open (handled inside;
                       ///< the caller follows previewOpen)
    PreviewClose,      ///< the sheet's cross (handled inside)
    PreviewSource,     ///< which values drive the drawn eyes: arg = eye_preview::Source (handled inside)
    PreviewMirror,     ///< show the eyes as in a mirror, or as seen from the front (handled inside)
    PreviewCamera,     ///< the eye cameras' pictures on / off (handled inside; the caller follows previewPictures)
    PreviewMark,       ///< one of the marks over the pictures on / off: arg = eye_preview::Mark (handled inside)
    PreviewFreeze,     ///< stop the drawing where it is, or let it move again (handled inside)
    CameraViewOpen,    ///< the sheet's "Enlarge cameras": the eye cameras view over the whole panel (handled inside;
                       ///< the caller follows previewPictures)
    CameraViewClose,   ///< the view's "Close": back to the sheet (handled inside)
    ContribOpen,       ///< Debug tools' "Record for squint training": open its sheet, arg = contrib::Page (the panel
                       ///< opens it; the caller forgets the last recording's end and failure)
    ContribClose,      ///< its cross, "Cancel" or "Close" (handled inside)
    ContribAgree,      ///< arg 1: "Agree and continue" (on to the question about glasses), 0: back (handled inside)
    ContribEyewear,    ///< an answer about glasses: arg = contrib::Eyewear (the caller writes the consent)
    ContribStart,      ///< "Start recording" (the caller sends its start to eyecam-rec)
    ContribPack,       ///< "Make one file": the caller packs it on its worker
    ContribDelete,     ///< "Delete the recordings": its confirmation (handled inside)
    ContribDeleteCancel,   ///< ...closed without deleting (handled inside)
    ContribDeleteConfirm,  ///< ...confirmed: the caller deletes the folder
    DataDelete,        ///< a "Saved data" row's "Delete" (arg = stored::Kind): its confirmation (handled inside)
    DataDeleteCancel,  ///< ...closed without deleting (handled inside)
    DataDeleteConfirm, ///< ...confirmed (arg = stored::Kind): the caller deletes it, or asks eyecam-rec to
    OutputPage,        ///< show the Output tab's sub-tab arg (OutputPage; handled inside the panel, which opens the
                       ///< tab; the caller remembers it, see outputPage)
    ExtraSend,         ///< "Other apps": a row's Send / Stop, arg = index * 2 + 1 to send, index * 2 to stop (the
                       ///< caller writes extra_outputs[index].enabled)
    ExtraAdd,          ///< ..."Add a destination": the flow's first step (handled inside)
    ExtraEdit,         ///< ...a row's "Change", arg = its index: the flow with its values (handled inside)
    ExtraCancel,       ///< ...the flow's "Cancel": back to the list (handled inside)
    ExtraStep,         ///< ...the flow's "Next" / "Back": to step arg (ExtrasStep; handled inside)
    ExtraFormat,       ///< ...step 1's cards: arg 0 feo1, 1 osc (handled inside)
    ExtraHost,         ///< ...step 2's choices: arg = extras::HostChoice (handled inside)
    ExtraKey,          ///< ...step 2's keypad: arg = '0'-'9', '.' or host_entry::kBackspace (handled inside)
    ExtraPort,         ///< ...step 3's port, arg -1 / 1 (handled inside)
    ExtraPortEnter,    ///< ...step 3's port value: the keypad for it (handled inside; its OK sets the draft's port)
    ExtraSave,         ///< ...step 3's "Add and send" / "Save": the caller writes extrasDraft() (extras::applyDraft)
                       ///< and closes the flow (closeExtrasFlow), or says why it couldn't (setExtrasError)
    ExtraDelete,       ///< ...step 3's "Delete this destination" while changing: its confirmation (handled inside)
    ExtraDeleteCancel, ///< ...closed without deleting (handled inside)
    ExtraDeleteConfirm,  ///< ...confirmed: the caller takes the entry out (extras::removeEntry) and closes the flow
    ExtraRowDelete,    ///< "Other apps": a row's own "Delete", arg = its index: the row turns into its confirmation
                       ///< (handled inside; only one row at a time)
    ExtraRowDeleteCancel,   ///< ...its "Cancel" (handled inside)
    ExtraRowDeleteConfirm,  ///< ...its red "Delete", arg = its index: the caller takes it out (extras::removeEntry
                            ///< with extrasRowDeleteOriginal) and closes the confirmation (closeExtrasFlow)
    EyeRateSet,        ///< the left column's "Set 90" (eye_rate::Line::Offer): the caller writes SteamVR's
                       ///< eyeTrackingRateMin 90 and tells eye_rate::pressed
    EyeRateChoose,     ///< "Having trouble"'s eye camera speed: arg = eye_rate::Choice (the caller writes 90, or removes
                       ///< the key for SteamVR's default)
    SetGazeSource,     ///< gaze_source = kGazeSources[arg] (the button in the Eye fit tab's "Gaze source" detail
                       ///< panel: 0 Valve, 2 eyeball, 1 pupil position)
    MeasureStart,      ///< the gaze error check: start (or "Again" on its result)
    MeasureStop,       ///< ...stop it while it runs
    MeasureClose,      ///< ...close its result
    SlipStart,         ///< the headset slip test: start (or "Again" on its result)
    SlipStop,          ///< ...stop it while it runs
    SlipClose,         ///< ...close its result
    ReseatStart,       ///< the headset re-seat test: start (or "Again" on its result)
    ReseatStop,        ///< ...stop it while it runs
    ReseatClose,       ///< ...close its result
    GuestOpen,         ///< the guest eye test (guest_test.h): open its sheet, arg 0 the setup, 1 the sessions' list
    GuestClose,        ///< ...its cross, "Close" on its result or list (before the hand-over, or after the test)
    GuestReseat,       ///< ...(setup) the re-seat round: arg 1 on, 0 off
    GuestHandOver,     ///< ...(setup) "Hand it over": the owner's learning held, the consent shown
    GuestAgree,        ///< ...(consent) "Agree and start"
    GuestDecline,      ///< ...(consent) "No thanks": nothing written, the hold off
    GuestStop,         ///< ...stop it while it runs
    GuestDelete,       ///< ...(list) a session's "Delete": its confirmation, arg = its index
    GuestDeleteCancel, ///< ...closed without deleting
    GuestDeleteConfirm,  ///< ...confirmed
    GuestReleaseAsk,     ///< ...(left column, frameeyeosc waiting for the headset to come off) "the owner wears it"
    GuestReleaseCancel,  ///< ...not after all
    GuestReleaseConfirm, ///< ...confirmed (owner only): frameeyeosc ends the hold
    PromptNever,       ///< the recommendation prompt's "Don't ask again": it closes and outputPrompt goes off (handled
                       ///< inside; the caller saves it to panel.json)
    OutputPromptSet,   ///< the "Having trouble" page's "Ask when changing output": arg 1 on, 0 off (the panel keeps it,
                       ///< outputPrompt; the caller saves it)
    UserCalibNow,      ///< the prompt asking for the user calibration: "Do it now" opens the eye cameras tab (handled
                       ///< inside)
    UserCalibLater,    ///< ...its "Later" (handled inside)
    IntroClose,        ///< a "what's new" intro's "Got it": it closes, seen (handled inside; the caller saves introsSeen)
    IntroTry,          ///< ...its "Try it": it closes, seen, and the row it is about shows outlined (handled inside)
};

/** The steps of "Other apps"' add / change flow (List = no flow, the list shows). */
enum class ExtrasStep { List, Format, Host, Port };

/** What the keypad types: the target PC's address, the main output's port, or "Other apps"' draft's port. */
enum class KeypadFor { Host, Port, ExtraPort };

/** A button: its action, the config key it changes and an argument. */
struct PanelHit {
    PanelAction action = PanelAction::None;
    const char* key = nullptr;
    int arg = 0;

    /** @return true if it is the same button */
    bool operator==(const PanelHit& other) const;
    /** @return true if it is another button */
    bool operator!=(const PanelHit& other) const { return !(*this == other); }
};

/** The tabs. Eyecam (the eye cameras) only shows while eyecam-rec runs, before Advanced. */
enum class PanelTab : int { Basic, Output, Gaze, EyeFit, Lids, Advanced, Eyecam };

/** An icon before a button's label. */
enum class ButtonIcon { None, Terminal, Play, Pause, Expand, Cross };

/**
 * Draws the panel image and finds the button under the laser pointer.
 */
class EyePanel {
public:
    /** Seconds the quit / reset buttons wait for the confirming second press. */
    static constexpr double kConfirmSec = 3.0;
    /** Seconds the row an intro's "Try it" points to stays outlined. */
    static constexpr double kRowFlashSec = 3.0;
    /** Seconds the sensitivity slider keeps its let-go value at most, waiting for status.json to have it. */
    static constexpr double kSensitivityHoldSec = 3.0;

    /**
     * @param fonts the fonts (must outlive the panel)
     */
    explicit EyePanel(const FontSet& fonts);
    ~EyePanel();
    EyePanel(const EyePanel&) = delete;
    EyePanel& operator=(const EyePanel&) = delete;

    /**
     * Draw the panel from the model and the pointer state. Button positions are rebuilt here.
     * @param model what to show
     */
    void render(const PanelModel& model);

    /**
     * The pointer moved.
     * @param x px from the left
     * @param y px from the top
     * @return true if the button under it changed (redraw needed)
     */
    bool pointerMove(double x, double y);

    /**
     * A press. Tabs switch here. Quit and reset only return on a second press within kConfirmSec.
     * While the recommendation prompt is open, only its buttons work.
     * @param x px from the left
     * @param y px from the top
     * @param now monotonic seconds
     * @return the button for the caller to carry out (None if nothing to do)
     */
    PanelHit pointerDown(double x, double y, double now);

    /**
     * The button was released.
     * @return true if a redraw is needed
     */
    bool pointerUp();

    /**
     * The pointer left the panel.
     * @return true if a redraw is needed
     */
    bool pointerLeave();

    /**
     * Expire the quit / reset confirmation.
     * @param now monotonic seconds
     * @return true if a redraw is needed
     */
    bool tick(double now);

    /**
     * Ask once whether to apply the recommended settings of an output type.
     * @param output kOutputVrchat, kOutputLivelink or kOutputModule
     */
    void showPrompt(const std::string& output);

    /**
     * Ask once whether to install a new release, or to go back to the regular one.
     * @param version the release ("0.4.1")
     * @param back true to go back from a test version to it (an older regular version)
     */
    void showUpdatePrompt(const std::string& version, bool back = false);

    /**
     * "Clear center correction" was written: the Eye fit tab's card says so (until a fit starts, "Reset" is pressed
     * or the gaze has a zero point again).
     */
    void noteCenterCleared() { centerCleared_ = true; }

    /** @return true while the card would say the centre correction was cleared (if the zero point is still 0) */
    bool centerCleared() const { return centerCleared_; }

    /** @return true while the recommendation, update or user calibration prompt is open */
    bool promptOpen() const {
        return !promptOutput_.empty() || !updatePromptVersion_.empty() || userCalibPromptOpen_ || introOpen_ != nullptr;
    }

    /**
     * Start showing the "what's new" intros (intro.h): each one not in `seen` opens the first time its tab (and
     * sub-tab) shows with nothing else open over it. Until this is called (the tests, --dump-png) none ever opens.
     * @param seen the ids shown before (panel.json "intros_seen")
     */
    void setIntrosSeen(const std::vector<std::string>& seen) {
        introsSeen_ = seen;
        introsOn_ = true;
    }

    /** @return the ids shown so far (the caller saves them when they change) */
    const std::vector<std::string>& introsSeen() const { return introsSeen_; }

    /**
     * Open an intro now, whatever was seen (--intro, for screenshots); its tab is chosen too.
     * @param id its id
     * @return true if there is such an intro
     */
    bool showIntro(const std::string& id);

    /** @return the intro open now, or nullptr */
    const intro::Intro* introOpen() const { return introOpen_; }

    /** @return the row an intro's "Try it" outlined, while it is (intro::Row::None otherwise) */
    intro::Row rowFlash() const { return rowFlash_; }

    /**
     * Whether Advanced › Debug tools shows the developer's gaze checks to everyone (panel.json "dev_tools"; the tests
     * leave it on): the other gaze's dot and the gaze error check also with Valve's gaze (they compare it with the
     * pupil position's then), and the slip and re-seat tests (which record the eye video). Off, the other gaze's dot
     * and the gaze error check show only while the gaze source is the eyeball (Valve against it), and the two tests
     * not at all.
     * @param on shown
     */
    void setDevTools(bool on) { devTools_ = on; }

    /** @return whether the developer's gaze checks show (setDevTools) */
    bool devTools() const { return devTools_; }

    /**
     * Ask for the user calibration (the eye cameras were just turned on without one, eyecam::askUserCalib), with the
     * recommendation prompt's look: at most once while the panel runs, and not over another prompt.
     * @return true if it opened
     */
    bool askUserCalib();

    /** @return true while the prompt asking for the user calibration is open */
    bool userCalibPromptOpen() const { return userCalibPromptOpen_; }

    /**
     * Choose the tab.
     * @param tab the tab
     */
    void setTab(PanelTab tab) {
        if (tab != tab_) advScroll_ = 0.0;
        // (the Output tab's add / change flow starts over once the tab is left)
        if (tab != PanelTab::Output) closeExtrasFlow();
        tab_ = tab;
        dataConfirm_ = -1;
    }

    /** @return the Advanced tab's sub-tab (shown whenever the tab is; kept while other tabs show) */
    AdvPage advPage() const { return advPage_; }

    /**
     * Choose the Advanced tab's sub-tab (the one remembered from before, at start; or for --adv-page).
     * @param page the sub-tab
     */
    void setAdvPage(AdvPage page) {
        if (page != advPage_) advScroll_ = 0.0;
        advPage_ = page;
        dataConfirm_ = -1;
    }

    /** @return the Eyelids tab's sub-tab (shown whenever the tab is; kept while other tabs show) */
    LidsPage lidsPage() const { return lidsPage_; }

    /**
     * Choose the Eyelids tab's sub-tab (the one remembered from before, at start; or for --lids-page).
     * @param page the sub-tab
     */
    void setLidsPage(LidsPage page) { lidsPage_ = page; }

    /** @return the Gaze tab's sub-tab (shown whenever the tab is; kept while other tabs show) */
    GazePage gazePage() const { return gazePage_; }

    /**
     * Choose the Gaze tab's sub-tab (the one remembered from before, at start; or for --gaze-page).
     * @param page the sub-tab
     */
    void setGazePage(GazePage page) { gazePage_ = page; }

    /**
     * Whether a pair of the gaze scale is linked (its lock closed): changing one changes the other to the same value.
     * @param pair 0 (left / right) or 1 (up / down)
     * @return true if linked
     */
    bool gazeScaleLinked(int pair) const { return pair >= 0 && pair < 2 && gazeScaleLinked_[pair]; }

    /**
     * Link or unlink a pair of the gaze scale (at start: as remembered, but open while its values differ).
     * @param pair 0 (left / right) or 1 (up / down)
     * @param linked whether linked
     */
    void setGazeScaleLinked(int pair, bool linked) {
        if (pair >= 0 && pair < 2) gazeScaleLinked_[pair] = linked;
    }

    /** @return the Output tab's sub-tab (shown whenever the tab is; kept while other tabs show) */
    OutputPage outputPage() const { return outputPage_; }

    /**
     * Choose the Output tab's sub-tab (the one remembered from before, at start; or for --output-page). Its add /
     * change flow closes.
     * @param page the sub-tab
     */
    void setOutputPage(OutputPage page) {
        outputPage_ = page;
        closeExtrasFlow();
    }

    /** @return the add / change flow's step on "Other apps" (List: no flow) */
    ExtrasStep extrasStep() const { return extrasStep_; }

    /** @return the flow's choices so far */
    const extras::Draft& extrasDraft() const { return extrasDraft_; }

    /** @return true while the flow's delete confirmation shows */
    bool extrasDeleteOpen() const { return extrasStep_ == ExtrasStep::Port && extrasDeleteOpen_; }

    /**
     * Open the add / change flow at a step with these choices (for --extras-flow; the buttons do it otherwise).
     * @param step the step (List closes it)
     * @param draft the choices
     * @param confirmDelete with the delete's confirmation open (changing, step 3)
     */
    void openExtrasFlow(ExtrasStep step, const extras::Draft& draft, bool confirmDelete = false) {
        extrasRowDelete_ = -1;
        extrasStep_ = step;
        extrasDraft_ = draft;
        extrasDeleteOpen_ = confirmDelete && draft.edit >= 0;
        extrasError_.clear();
    }

    /** Close the flow (written, or the tab left): the list shows. */
    void closeExtrasFlow() {
        extrasStep_ = ExtrasStep::List;
        extrasDeleteOpen_ = false;
        extrasError_.clear();
        extrasRowDelete_ = -1;
    }

    /** @return the row of the list asking whether to delete it (its index; -1 = none) */
    int extrasRowDelete() const { return extrasStep_ == ExtrasStep::List ? extrasRowDelete_ : -1; }

    /** @return that row as config.json had it when its "Delete" was pressed (extras::rawEntry) */
    const std::string& extrasRowDeleteOriginal() const { return extrasRowDeleteOriginal_; }

    /**
     * Turn a row of the list into its delete confirmation, as its "Delete" does (for --extras-row-delete).
     * @param index the row (its index in the list as last drawn)
     */
    void openExtrasRowDelete(int index) {
        if (index < 0 || index >= static_cast<int>(extrasShown_.size())) return;
        extrasRowDelete_ = index;
        extrasRowDeleteOriginal_ = extrasRaw_[static_cast<size_t>(index)];
    }

    /**
     * Say in the flow why its last write didn't go through (cleared by its next press).
     * @param message the message
     */
    void setExtrasError(const std::string& message) { extrasError_ = message; }

    /** @return whether "Get test versions" is on (update checks use frame-updater's beta channel) */
    bool updateBeta() const { return updateBeta_; }

    /**
     * Set "Get test versions" (at start: as panel.json remembers it).
     * @param on whether it is on
     */
    void setUpdateBeta(bool on) { updateBeta_ = on; }

    /** @return whether changing the output asks about its recommended settings (panel.json's output_prompt) */
    bool outputPrompt() const { return outputPrompt_; }

    /**
     * Set whether changing the output asks about its recommended settings (at start: as panel.json remembers it).
     * @param on whether it asks
     */
    void setOutputPrompt(bool on) { outputPrompt_ = on; }

    /**
     * Show a record on the Advanced tab ("Having trouble"), as its "View" does (for --record).
     * @param folder its folder name
     */
    void openRecord(const std::string& folder);

    /** Show all records on the Advanced tab ("Having trouble"), as its button does (for --records-all). */
    void openRecordsAll();

    /** @return the record shown ("" = none; only while the Advanced tab shows) */
    std::string recordShown() const { return tab_ == PanelTab::Advanced ? recordOpen_ : std::string(); }

    /** @return true while all records are listed (and no record is open over them) */
    bool recordsAllOpen() const { return tab_ == PanelTab::Advanced && recordsAllOpen_ && recordOpen_.empty(); }

    /** @return the tab shown (Eyecam falls back to Basic at the next draw once its tab is gone) */
    PanelTab tab() const { return tab_; }

    /**
     * Open or close "Fine-tune" on the Eye fit tab.
     * @param open whether it is open
     */
    void setFitDetails(bool open) { fitDetails_ = open; }

    /**
     * Which values "Fine-tune" shows.
     * @param page 0 = gaze, 1 = eyelids
     */
    void setFitDetailsPage(int page) { fitDetailsPage_ = page; }

    /**
     * Show the Eye fit tab's help page ("What each button does") in place of its content, or go back.
     * @param open whether it is shown
     */
    void setFitHelp(bool open) { fitHelp_ = open; }

    /** @return true while the Eye fit tab shows its help page */
    bool fitHelp() const { return fitHelp_; }

    /** @return true while "Fine-tune" is open on the Eye fit tab */
    bool fitDetails() const { return fitDetails_; }

    /**
     * Open or close the Eye fit tab's "..." menu (Reset, Clear center correction, Fine-tune, sounds).
     * @param open whether it is open
     */
    void setFitMenu(bool open) { fitMenu_ = open; }

    /** @return true while the Eye fit tab's "..." menu is open */
    bool fitMenu() const { return fitMenu_; }

    /**
     * Show a "Gaze source" row in the Eye fit tab's detail panel (only that: it doesn't choose the source).
     * @param source gaze_measure::GazeSource as an int; -1 for the one in use
     */
    void setGazeRow(int source) { gazeRow_ = source; }

    /** @return the row the detail panel shows as last drawn (gaze_measure::GazeSource as an int) */
    int gazeRowShown() const { return gazeRowShown_; }

    /** @return the height left over under "Gaze source"'s rows (at their smallest) or its detail panel's texts, the
     *  smaller of the two, as last drawn; below 0 they ran into what is under them (for the tests) */
    double gazeRoomLeft() const { return gazeRoomLeft_; }

    /** @return where the help page's last box ended as last drawn, and which of its text sizes it took (0 = the
     *  largest; a test sees that it fits the card) */
    double fitHelpBottom() const { return fitHelpBottom_; }
    int fitHelpSizeStep() const { return fitHelpSizeStep_; }

    /**
     * Whether "Get started" under what the eye cameras add was pressed (then their tab shows the setup checklist).
     * @param begun pressed
     */
    void setSetupBegun(bool begun) { setupBegun_ = begun; }

    /** @return "Get started" was pressed since the panel started */
    bool setupBegun() const { return setupBegun_; }

    /**
     * Open the keypad for the target PC's IPv4 address (only its buttons work while it is open).
     * @param text what it starts with (the host set now, or "")
     */
    void openHostEntry(const std::string& text);

    /**
     * Open the keypad for a port (only its buttons work while it is open).
     * @param kind the main output's port or "Other apps"' draft's (not KeypadFor::Host)
     * @param port what it starts with
     */
    void openPortEntry(KeypadFor kind, int port);

    /** Close the keypad (the address's or a port's). */
    void closeKeypad();

    /** @return true while the keypad is open */
    bool keypadOpen() const { return keypadOpen_; }

    /** @return what the keypad is for (while it is open) */
    KeypadFor keypadFor() const { return keypadFor_; }

    /**
     * Open the light warning on the Advanced tab, as its recording's start button does (for --fake-eyecam confirm).
     * @param state the recorder's state (only idle and error open it)
     */
    void openEyecamConfirm(eyecam::State state);

    /**
     * Follow eyecam-rec: the light warning closes once its state leaves the one it was opened in, or the tab is
     * gone or not the one shown. Called every loop (render does it too).
     * @param view the recorder as read
     * @return true if the warning closed (redraw)
     */
    bool syncEyecam(const eyecam::View& view);

    /** Close the light warning (the dashboard closed). */
    void closeEyecamConfirm() { eyecamConfirm_.close(); }

    /** @return true while the light warning shows */
    bool eyecamConfirmOpen() const { return eyecamConfirm_.isOpen(); }

    /**
     * Open the eye preview over the tabs' content (the left column stays; any tab closes it), as its button does.
     * It opens moving, with the values and the view of its last opening (at first: the values as sent, as in a
     * mirror), and always without the eye cameras' pictures: they start off each time, so an eye never shows by
     * accident (in a screenshot or a stream); only its switch turns them on.
     */
    void openPreview();

    /** Close the eye preview, and the eye cameras view with it (the dashboard closed). */
    void closePreview() {
        previewOpen_ = false;
        cameraView_ = false;
    }

    /**
     * Open the eye cameras view (目のカメラ) over the whole panel, as the sheet's "Enlarge cameras" does: both pictures
     * large and nothing else but its title, the switches for the pupil's and the lids' marks (the sheet's) and "Close",
     * which goes back to the sheet. Opening it is asking for the pictures (it wants them while it shows, whatever the
     * sheet's switch says; the switch is left as it was for the sheet). The sheet opens first if it isn't open.
     */
    void openCameraView();

    /** @return true while the eye cameras view shows (over the sheet, which stays open under it) */
    bool cameraViewOpen() const { return previewOpen_ && cameraView_; }

    /** @return true while the eye preview is open */
    bool previewOpen() const { return previewOpen_; }

    /**
     * Open "Record for squint training" on the Advanced tab, in place of its page (the tabs and the sub-tabs' presses
     * close it), as its row's buttons do.
     * @param page "Record" or "Recordings"
     */
    void openContrib(contrib::Page page);

    /** Close it (and its confirmation). */
    void closeContrib() {
        contribOpen_ = false;
        contribConfirm_ = false;
        contribAgreed_ = false;
    }

    /** @return true while it shows */
    bool contribOpen() const { return tab_ == PanelTab::Advanced && contribOpen_; }

    /** @return how it was opened */
    contrib::Page contribPage() const { return contribPage_; }

    /** @return true once "Agree and continue" was pressed (the question about glasses shows) */
    bool contribAgreed() const { return contribAgreed_; }

    /**
     * As if "Agree and continue" was pressed (for --fake-contrib).
     * @param agreed pressed
     */
    void setContribAgreed(bool agreed) { contribAgreed_ = agreed; }

    /** Open the confirmation before deleting (for --fake-contrib). */
    void openContribDelete() { contribConfirm_ = true; }

    /**
     * Open "Saved data"'s confirmation before deleting a kind (for --fake-data).
     * @param kind the kind
     */
    void openDataDelete(stored::Kind kind) { dataConfirm_ = static_cast<int>(kind); }

    /** @return the kind whose delete is being confirmed (stored::Kind), -1 for none */
    int dataConfirm() const { return dataConfirm_; }

    /**
     * @return true while it wants the eye cameras' pictures (open, with its "Camera picture" on, or the eye cameras
     * view showing)
     */
    bool previewPictures() const { return previewOpen_ && (previewCamera_ || cameraView_); }

    /**
     * The eye cameras can't give pictures now: their switch goes off (pressed again once they can, not by itself). The
     * eye cameras view still wants them (it shows why there are none, and they come back by themselves there).
     * @return true if the switch was on (draw again)
     */
    bool stopPreviewPictures() {
        const bool was = previewCamera_;
        previewCamera_ = previewCameraKept_ = false;
        return was;
    }

    /**
     * For --preview-sheet: how the sheet is set.
     * @param source which values drive the drawn eyes
     * @param mirror as in a mirror
     * @param camera the eye cameras' pictures
     * @param frozen stopped (at the model drawn next)
     * @param marks which marks are drawn over the pictures
     */
    void setPreviewOptions(eye_preview::Source source, bool mirror, bool camera, bool frozen,
                           const eye_preview::Marks& marks);

    /** @return which marks are drawn over the pictures */
    const eye_preview::Marks& previewMarks() const { return previewMarks_; }

    /**
     * The widening sensitivity slider was let go of (once per release). It keeps showing that value until
     * status.json has it, its command fails (dropSensitivityHold), or kSensitivityHoldSec pass.
     * @param value where to write the value (0..1, two decimals)
     * @param now monotonic seconds
     * @return true if it was let go of since the last call
     */
    bool takeSensitivity(double& value, double now);

    /** @return true while the slider is dragged */
    bool sensitivityDragging() const { return sensDragging_; }

    /** @return the slider's value while dragged (or as last let go of) */
    double sensitivityValue() const { return sensValue_; }

    /** Show status.json's value again (the command failed). */
    void dropSensitivityHold() { sensHeld_ = false; }

    /**
     * A setting's slider was let go of (once per release).
     * @param name where to write its key
     * @param value where to write the value (on the setting's step grid)
     * @return true if one was let go of since the last call
     */
    bool takeNumberSlider(std::string& name, double& value);

    /**
     * For --sensitivity-drag: the slider as if dragged to a value.
     * @param value 0..1
     */
    void previewSensitivityDrag(double value);

    /**
     * Open the version history on the Advanced tab, with the installed version's row open (the newest one if the
     * changelog doesn't have it) and scrolled to the top. Choosing another tab closes it.
     */
    void openHistory();

    /** Close the version history (the Advanced tab shows its rows again). */
    void closeHistory() { historyOpen_ = false; }

    /** @return true while the version history is open */
    bool historyOpen() const { return historyOpen_; }

    /** Show the diagnostics page on the Advanced tab (in place of its rows; choosing another tab closes it). */
    void openDiag();

    /** Close the diagnostics page. */
    void closeDiag() { diagOpen_ = false; }

    /** @return true while the diagnostics page is shown */
    bool diagOpen() const { return diagOpen_ && tab_ == PanelTab::Advanced; }

    /** @return true while the Advanced tab shows its sub-tabs and a page of them (nothing open over them) */
    bool advPageShown() const {
        return tab_ == PanelTab::Advanced && !historyOpen_ && !diagOpen_ && recordOpen_.empty() && !recordsAllOpen_ &&
               !appsListOpen_ && !contribOpen_;
    }

    /**
     * Open the list of the other Frame apps on the Advanced tab (in place of its page; "Version" again when it is
     * closed), at its top, without a confirmation. Choosing another tab closes it.
     */
    void openAppsList();

    /** Close the list (and the confirmation over it). */
    void closeAppsList() {
        appsListOpen_ = false;
        appsConfirmOpen_ = false;
    }

    /**
     * Open the confirmation over the list, as an app's "Install" or "Open the installer" does (for --apps-sheet).
     * @param key the app's installer short name, or "" for the installer's menu
     */
    void openAppsConfirm(const std::string& key);

    /** Close the confirmation (the list shows again). */
    void closeAppsConfirm() { appsConfirmOpen_ = false; }

    /** @return true while the list of the other Frame apps shows (with or without the confirmation over it) */
    bool appsListOpen() const { return tab_ == PanelTab::Advanced && appsListOpen_; }

    /** @return true while the confirmation before Konsole shows */
    bool appsConfirmOpen() const { return appsListOpen() && appsConfirmOpen_; }

    /** @return true while the other apps' states are on screen ("Version" with its row, or the list): look again often */
    bool appsShown() const { return appsListOpen() || (advPageShown() && advPage_ == AdvPage::Version); }

    /** @return the confirmation's app (its installer short name; "" = the installer's menu) */
    const std::string& appsConfirmKey() const { return appsConfirmKey_; }

    /**
     * What came of "Open in Konsole": started closes the confirmation (back to the list); anything else stays on it
     * with its message.
     * @param result frame_apps::AppsManager::openInstaller's result
     */
    void setAppsLaunchResult(frame_apps::LaunchResult result);

    /**
     * The confirmation's app, looked up by its short name in the list now (it may be one only the site has).
     * @param model the model (its apps)
     * @return the entry, or nullptr for the menu or a short name no longer in the list
     */
    const frame_apps::Entry* appsConfirmEntry(const PanelModel& model) const;

    /**
     * The command the confirmation shows: the same frame_apps::installerCommand Konsole runs.
     * @param model the model (its apps)
     * @return the command line (the menu's for the menu, or for a short name no longer in the list)
     */
    std::string appsConfirmCommand(const PanelModel& model) const;

    /**
     * For --history-open: open this version's row instead (without scrolling to it).
     * @param version "0.5.0"
     */
    void setHistoryRow(const std::string& version);

    /**
     * For --history-scroll: how far the version history is scrolled (kept within the list when drawn).
     * @param px px from the top of the list
     */
    void setHistoryScroll(double px);

    /**
     * For --adv-scroll: how far the Advanced tab's page is scrolled (kept within the page when drawn).
     * @param px px from the top of the page
     */
    void setAdvancedScroll(double px) { advScroll_ = std::max(0.0, px); }

    /** @return how far the Advanced tab's page is scrolled (px, as last drawn or scrolled) */
    double advancedScroll() const { return advScroll_; }

    /** @return as far as the Advanced tab's page can scroll (px, from the last draw; 0 = it fits) */
    double advancedMaxScroll() const { return advMaxScroll_; }

    /** @return how far the list of all records is scrolled (px) */
    double recordsScroll() const { return listScroll_; }

    /** @return as far as it can scroll (px, from the last draw; 0 = it fits) */
    double recordsMaxScroll() const { return listMaxScroll_; }

    /**
     * @return true while the panel wants the controller's scroll events: the version history is shown, or the
     * Advanced tab's page (or the list of all records, or of the other Frame apps) is taller than its view
     */
    bool wantsScroll() const {
        if (tab_ != PanelTab::Advanced) return false;
        if (contribOpen_) return false;
        if (appsListOpen_) return !appsConfirmOpen_ && appsScrollable_;
        if (historyOpen_) return true;
        if (diagOpen_ || !recordOpen_.empty()) return false;
        return recordsAllOpen_ ? listScrollable_ : advScrollable_;
    }

    /**
     * Scroll the version history, the Advanced tab's page or the list of all records (the thumbstick or touchpad;
     * ignored while none is shown or a prompt is open).
     * @param dy px; positive moves the list up (shows what is further down)
     * @return true if it moved (redraw needed)
     */
    bool scroll(double dy);

    /** @return what is typed on the keypad */
    const std::string& keypadText() const { return keypadText_; }


    /**
     * Show why the typed host can't be used (cleared by the next key).
     * @param message the message ("" for none)
     */
    void setKeypadError(const std::string& message) { keypadError_ = message; }

    /**
     * The image as un-premultiplied RGBA for OpenVR.
     * @return width() * height() * 4 bytes
     */
    const std::vector<uint8_t>& toRgba();

    /**
     * Save the image as PNG.
     * @param path where to save it
     * @return true if saved
     */
    bool writePng(const std::string& path) const;

    /** For --dump-png: show "press again to quit". */
    void armQuitForPreview();
    /** For --dump-png: show "press again to reset". */
    void armResetForPreview();

    /** @return the image width (px) */
    int width() const;
    /** @return the image height (px) */
    int height() const;

    /** A usable button as last drawn: its hit and where it is. */
    struct HitArea {
        PanelHit hit;
        double x, y, w, h;
    };

    /**
     * The usable buttons as last drawn (panel-test checks what each screen offers).
     * @return them, in drawing order
     */
    std::vector<HitArea> hitAreas() const;

    /** Mark ③ (lid_open_snap) on the Eyelids tab's bars as last drawn. */
    struct SnapMark {
        bool shown = false;                 ///< drawn (the "Blinks & squint" page, and a snap not off)
        double x[2] = {NAN, NAN};           ///< the line of lid_open_snap, of camera_lid_open_snap (px; NaN = not drawn)
        bool faded[2] = {false, false};     ///< it applies to neither eye now
        double badgeX[2] = {NAN, NAN};      ///< each ③ badge's center (the second moved aside where they'd overlap)
    };

    /**
     * Mark ③ as last drawn (panel-test checks where it goes).
     * @return it
     */
    const SnapMark& snapMark() const { return snapMark_; }

private:
    /** Hit area of one button. */
    struct Button {
        PanelHit hit;
        double x, y, w, h;
        bool usable;
    };

    /** One choice of a segmented control. */
    struct Option {
        std::string label;
        PanelHit hit;
        bool usable = true;
    };

    const FontSet& fonts_;
    cairo_surface_t* surface_ = nullptr;
    cairo_t* cr_ = nullptr;
    std::vector<uint8_t> rgba_;
    std::vector<Button> buttons_;
    PanelHit hover_;
    PanelHit pressed_;
    PanelTab tab_ = PanelTab::Basic;
    bool fitDetails_ = false;  ///< "Fine-tune" is open on the Eye fit tab
    bool centerCleared_ = false;  ///< "Clear center correction" was the last thing done on the Eye fit tab
    bool setupBegun_ = false;  ///< "Get started" pressed: the eye cameras tab shows the setup checklist, not the intro
    int fitDetailsPage_ = 0;   ///< what "Fine-tune" shows: 0 = gaze, 1 = eyelids
    bool fitHelp_ = false;     ///< the Eye fit tab shows its help page instead of its content
    double fitHelpBottom_ = 0.0;  ///< (drawEyeFitHelp, for the tests)
    int fitHelpSizeStep_ = -1;
    bool fitMenu_ = false;     ///< the Eye fit tab's "..." menu is open
    int gazeRow_ = -1;         ///< the "Gaze source" row tapped for the detail panel (GazeSource; -1: the one in use)
    int gazeRowChosen_ = -1;   ///< the source in use when it was tapped (another one in use: back to that one)
    int gazeRowShown_ = -1;    ///< (drawEyeFit: the row the detail panel showed, for the tests)
    double gazeRoomLeft_ = 0.0;  ///< (drawGazeSources: the height left over, for the tests)
    bool quitArmed_ = false;
    double quitArmedUntil_ = 0.0;
    bool resetArmed_ = false;
    double resetArmedUntil_ = 0.0;
    std::string promptOutput_;  ///< the output type the prompt asks about; empty = no prompt
    std::string updatePromptVersion_;  ///< the release the update prompt asks about; empty = no prompt
    bool updatePromptBack_ = false;    ///< ...going back to it from a test version
    bool keypadOpen_ = false;                 ///< the keypad (the target PC's or a port's) is open
    KeypadFor keypadFor_ = KeypadFor::Host;   ///< ...for what
    std::string keypadText_;                  ///< what is typed in it
    std::string keypadError_;                 ///< why the typed host can't be used (the caller's), shown under it
    host_entry::PortError portError_ = host_entry::PortError::None;  ///< why the typed port can't be used
    bool historyOpen_ = false;          ///< the version history is shown on the Advanced tab
    bool historyRowPending_ = false;    ///< open the installed version's row at the next draw
    bool historyScrollSet_ = false;     ///< --history-scroll gave the scroll; don't move it to the open row
    bool historyReveal_ = false;        ///< scroll the open row into view at the next draw
    std::string historyRow_;            ///< the version whose row is open ("" = none)
    std::vector<std::string> historyVersions_;  ///< the rows as last drawn (HistoryRow's arg is an index)
    double historyScroll_ = 0.0;        ///< px the list is scrolled
    double historyMaxScroll_ = 0.0;     ///< as far as it can scroll (from the last draw)
    double historyViewH_ = 0.0;         ///< the height it is shown in (from the last draw)
    bool diagOpen_ = false;             ///< the diagnostics page is shown on the Advanced tab
    double advScroll_ = 0.0;            ///< px the Advanced tab's page is scrolled (0 again once the tab is left)
    double advMaxScroll_ = 0.0;         ///< as far as it can scroll (from the last draw)
    double advViewH_ = 0.0;             ///< the height it is shown in
    bool advScrollable_ = false;        ///< the last draw showed the page scrolled, with ▲ / ▼ (it didn't fit)
    AdvPage advPage_ = AdvPage::Version;  ///< the Advanced tab's sub-tab
    LidsPage lidsPage_ = LidsPage::Look;  ///< the Eyelids tab's sub-tab
    GazePage gazePage_ = GazePage::Motion;  ///< the Gaze tab's sub-tab
    OutputPage outputPage_ = OutputPage::Main;  ///< the Output tab's sub-tab
    ExtrasStep extrasStep_ = ExtrasStep::List;  ///< "Other apps"' add / change flow (List: none)
    extras::Draft extrasDraft_;         ///< ...its choices so far
    bool extrasDeleteOpen_ = false;     ///< ...with the delete's confirmation (changing, step 3)
    std::string extrasError_;           ///< ...why its last write didn't go through ("" = none)
    std::vector<extras::Entry> extrasShown_;  ///< the list's entries as last drawn (ExtraEdit's arg is an index)
    std::vector<std::string> extrasRaw_;      ///< ...each as config.json had it (extras::rawEntry)
    bool extrasLanOnly_ = true;         ///< lan_only as last drawn (the host step's "Next")
    int extrasRowDelete_ = -1;          ///< the list's row asking whether to delete it (-1 = none)
    std::string extrasRowDeleteOriginal_;  ///< ...as config.json had it then (the delete checks it is still so)
    bool gazeScaleLinked_[2] = {true, true};  ///< the gaze scale's locks: left / right, up / down
    bool updateBeta_ = false;             ///< "Get test versions" (panel.json's update_beta)
    bool outputPrompt_ = true;            ///< changing the output asks about its recommendation (panel.json's
                                          ///< output_prompt)
    bool userCalibPromptOpen_ = false;    ///< the prompt asking for the user calibration is open
    bool userCalibAsked_ = false;         ///< ...it has been, while the panel runs (it never comes back then)
    bool introsOn_ = false;                ///< "what's new" intros open by themselves (setIntrosSeen was called)
    bool devTools_ = true;                 ///< the developer's gaze checks show on Debug tools (setDevTools)
    std::vector<std::string> introsSeen_;  ///< ...the ids shown (panel.json "intros_seen")
    const intro::Intro* introOpen_ = nullptr;  ///< the intro open now
    intro::Row rowFlash_ = intro::Row::None;   ///< the row its "Try it" outlined...
    double rowFlashUntil_ = 0.0;               ///< ...until then (tick's clock); 0: from the next tick on
    SnapMark snapMark_;                   ///< mark ③ as last drawn
    std::string recordOpen_;            ///< the record shown on the Advanced tab ("" = none)
    bool recordsAllOpen_ = false;       ///< all records are listed on the Advanced tab (a record may be open over them)
    std::vector<std::string> recordNames_;  ///< the records as last drawn (RecordOpen's arg is an index)
    double listScroll_ = 0.0;           ///< px the list of all records is scrolled
    double listMaxScroll_ = 0.0;        ///< as far as it can scroll (from the last draw)
    double listViewH_ = 0.0;            ///< the height it is shown in
    bool listScrollable_ = false;       ///< the last draw showed it scrolled (it didn't fit)
    bool hitClip_ = false;              ///< addButton keeps only what is between hitClipTop_ and hitClipBottom_
    double hitClipTop_ = 0.0;
    double hitClipBottom_ = 0.0;
    bool eyecamTab_ = false;            ///< the eye capture tab is in the tab row (eyecam-rec runs)
    eyecam::State eyecamState_ = eyecam::State::Missing;  ///< the recorder's state as last seen (its start button)
    eyecam::StartConfirm eyecamConfirm_;  ///< the light warning before a start
    bool sensDragging_ = false;         ///< the widening sensitivity slider is held
    double sensValue_ = 0.0;            ///< its value while held, or as last let go of
    bool sensReleased_ = false;         ///< let go of, not taken yet (takeSensitivity)
    bool sensHeld_ = false;             ///< showing sensValue_ until status.json has it
    double sensHoldUntil_ = 0.0;        ///< ...at most until then (monotonic seconds)
    double sensTrackX_ = 0.0;           ///< the slider's track as last drawn
    double sensTrackW_ = 1.0;
    bool numDragging_ = false;          ///< a setting's slider is held (NumberSlider)
    std::string numKey_;                ///< ...which one
    double numValue_ = 0.0;             ///< ...its value while held, or as last let go of
    bool numReleased_ = false;          ///< ...let go of, not taken yet (takeNumberSlider)
    std::map<std::string, std::pair<double, double>> numTrack_;  ///< each one's track (x, width) as last drawn
    bool appsListOpen_ = false;         ///< the other Frame apps' list is shown on the Advanced tab
    bool appsConfirmOpen_ = false;      ///< ...with the confirmation before Konsole over it
    std::string appsConfirmKey_;        ///< ...for this app's short name ("" = the installer's menu)
    frame_apps::LaunchResult appsLaunchResult_ = frame_apps::LaunchResult::Started;  ///< the last "Open in Konsole"
    std::vector<std::string> appsKeys_; ///< the list's apps as last drawn (AppsInstall's arg is an index)
    double appsScroll_ = 0.0;           ///< px the list is scrolled
    double appsMaxScroll_ = 0.0;        ///< as far as it can scroll (from the last draw)
    double appsViewH_ = 0.0;            ///< the height it is shown in
    bool appsScrollable_ = false;       ///< the last draw showed it scrolled (it didn't fit)
    bool previewOpen_ = false;          ///< the eye preview is shown over the tabs' content
    eye_preview::Source previewSource_ = eye_preview::Source::Sent;  ///< ...which values drive its eyes
    bool previewMirror_ = true;         ///< ...as in a mirror (the right eye on the right; off: seen from the front)
    bool previewCamera_ = false;        ///< ...with the eye cameras' pictures (off whenever the cameras can't give them)
    bool previewCameraKept_ = false;    ///< ...the pictures' switch as last pressed, for the next time it opens (this
                                        ///< run of the panel only; the cameras going away turns it off too)
    eye_preview::Marks previewMarks_;   ///< ...which marks are drawn over them
    bool cameraView_ = false;           ///< ...with the eye cameras view over the whole panel (cameraViewOpen)
    bool contribOpen_ = false;         ///< "Record for squint training" is shown on the Advanced tab
    contrib::Page contribPage_ = contrib::Page::Record;  ///< ...opened as "Record" or "Recordings"
    bool contribAgreed_ = false;        ///< ..."Agree and continue" pressed (the question about glasses)
    bool contribConfirm_ = false;       ///< ...with the confirmation before deleting
    int dataConfirm_ = -1;              ///< "Saved data": the kind whose delete is being confirmed (stored::Kind; -1
                                        ///< none). In the Data page's place, closed by any other page or tab
    bool previewFrozen_ = false;        ///< ...stopped where it was
    bool previewFreezePending_ = false; ///< ...the values to keep are taken at the next draw
    eye_preview::View previewKept_;     ///< ...the values and pictures it stopped at
    eye_preview::CameraLids previewKeptLids_;  ///< ...and where the eyelids came from then

    /**
     * The slider's value at a pointer position (on its track, two decimals).
     * @param x px from the left
     * @return 0..1
     */
    double sensitivityAt(double x) const;

    /**
     * Find the usable button at a point.
     * @param x px from the left
     * @param y px from the top
     * @return the button, or action None
     */
    PanelHit hitTest(double x, double y) const;

    /**
     * Register a button's hit area. While hitClip_ is on (a scrolled view), only the part inside it, and nothing if
     * too little of it shows.
     * @param hit the button
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param usable whether it can be pressed
     */
    void addButton(PanelHit hit, double x, double y, double w, double h, bool usable = true);

    /**
     * The pointer state of a button.
     * @param hit the button
     * @return 0 = idle, 1 = hovered, 2 = pressed
     */
    int pointerState(const PanelHit& hit) const;

    /**
     * The left column's "Eye preview" button at its bottom: wide with its label, or a square with only the eye when a
     * notice shares the bottom row (it is then at the right of it).
     * @param pen drawing tools
     * @param t texts
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param label with its label (else the eye alone)
     */
    void drawPreviewButton(const Pen& pen, const UiText& t, double x, double y, double w, double h, bool label);

    /**
     * The eye preview over the tabs' content: the title and a cross, the controls (which values, mirror, the
     * pictures, freeze), both eyes drawn with their eyelid, pupil and source, each eye's camera picture with what was
     * found on it, and a footer with the gaze and a note.
     * @param pen drawing tools
     * @param t texts
     * @param m the model (its preview, eyecam-rec and camera_lids)
     */
    void drawPreview(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * The eye cameras view (目のカメラ) over the whole panel: the title with its state chip and "Close", both pictures
     * large (as the sheet orders and flips them), and the switches for the pupil's and the lids' marks; nothing else.
     * @param pen drawing tools
     * @param t texts
     * @param m the model (its preview, eyecam-rec and camera_lids)
     */
    void drawCameraView(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * A marks' switch of the eye cameras view: a pill with an on / off switch, the marks' colours as dots, and its
     * label.
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param h height
     * @param label its label
     * @param dots the marks' colours shown before the label (one or two)
     * @param hit what it does
     * @param on on
     * @param draw draw it (else only measured)
     * @return its width
     */
    double drawMarkSwitch(const Pen& pen, double x, double y, double h, const std::string& label,
                          const std::vector<Color>& dots, const PanelHit& hit, bool on, bool draw = true);

    /**
     * One drawn eye: the almond, the white, the iris and pupil where the eye looks, the upper lid down to its eyelid
     * (raised for widening), the lower lid up for a squint; faded with no value.
     * @param pen drawing tools
     * @param eye its values
     * @param x left of its box
     * @param y top
     * @param w width
     * @param h height
     * @param turned its gaze sideways turned round (seen from the front)
     */
    void drawPreviewEye(const Pen& pen, const eye_preview::EyeShown& eye, double x, double y, double w, double h,
                        bool turned);

    /**
     * One eye's camera picture, upright with its temporal side toward the sheet's outside, the search window
     * and the found pupil on it, the lids' dots and their EyeLid, and "Read as closed"; "waiting" while there is none.
     * @param pen drawing tools
     * @param t texts
     * @param picture the picture
     * @param fresh new enough to show
     * @param x left
     * @param y top
     * @param side its size (px)
     * @param flip mirrored left to right
     * @param smooth the lid lines and EyeLid smoothed over the pictures (else as read: Raw)
     * @param marks which marks to draw ("Read as closed" always is, with badges)
     * @param badges "Read as closed" and the EyeLid's value on it (off in the eye cameras view: only the marks)
     * @param markScale how much larger the marks and "waiting" are drawn (the eye cameras view's large pictures)
     */
    void drawPreviewPicture(const Pen& pen, const UiText& t, const eye_preview::Picture& picture, bool fresh,
                            double x, double y, double side, bool flip, bool smooth, const eye_preview::Marks& marks,
                            bool badges = true, double markScale = 1.0);

    /**
     * A switch as a pill: a check, bold and the accent while on.
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param label its label
     * @param hit what it does
     * @param on on
     * @param usable it can be pressed
     */
    void drawToggle(const Pen& pen, double x, double y, double w, double h, const std::string& label,
                    const PanelHit& hit, bool on, bool usable);

    /**
     * A sheet's cross at its top right (the other Frame apps' list, the eye preview).
     * @param pen drawing tools
     * @param hit what it does
     * @param x left
     * @param y top
     * @param s its size
     */
    void drawSheetClose(const Pen& pen, const PanelHit& hit, double x, double y, double s);

    /**
     * The always-visible status column (left).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     */
    void drawStatus(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * The left column's line under a low eye data rate while SteamVR runs the eye cameras slowly: what it does, right
     * aligned before a "Set 90" pill (the whole line, and the rate's row above it, can be pressed). If the words don't
     * fit beside the pill even small, the line is the words with a chevron instead.
     * @param pen drawing tools
     * @param t texts
     * @param x0 the column's text left
     * @param x1 ...right
     * @param baseline the line's baseline (where the reason goes)
     */
    void drawEyeRateOffer(const Pen& pen, const UiText& t, double x0, double x1, double baseline);

    /**
     * The tab row (the eye capture tab last, only while eyecamTab_).
     * @param pen drawing tools
     * @param t texts
     */
    void drawTabs(const Pen& pen, const UiText& t);

    /**
     * The Basic tab.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawBasic(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The Basic tab's destination: three cards (VRChat directly, VRCFT LiveLink, VRCFT FrameEyeOSC), each with what it
     * carries in two short lines (how others see the eyes, and what VRCFT needs).
     * @param pen drawing tools
     * @param t texts
     * @param view the settings shown
     * @param y top
     * @return the height used
     */
    double drawOutputCards(const Pen& pen, const UiText& t, const SettingsView& view, double y);

    /**
     * The Basic tab's eye cameras row: not set up, what they add, "not in use" and the way to their tab; set up, a
     * "Camera" badge, the camera_lids switch ("Use" / "Don't use") and the short state after it.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     * @param y top
     * @param h height
     */
    void drawEyeCamerasRow(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view, double y,
                           double h);

    /**
     * The small green "Camera" badge after the title of a row that only works with the eye cameras.
     * @param pen drawing tools
     * @param t texts
     * @param x left
     * @param cy middle (y)
     * @param draw draw it (else only measure)
     * @return its width
     */
    double cameraBadge(const Pen& pen, const UiText& t, double x, double cy, bool draw = true);

    /**
     * In place of the rows that only work with the eye cameras while they aren't in use: one dashed line saying what
     * they would add, which opens their tab when pressed (while it is in the tab row).
     * @param pen drawing tools
     * @param text what they would add
     * @param y top
     * @return the height used
     */
    double drawCameraLine(const Pen& pen, const std::string& text, double y);

    /**
     * The eye cameras tab before they are set up: what they add, the one-time setup, and "Get started" (into the setup
     * checklist).
     * @param pen drawing tools
     * @param t texts
     */
    void drawCameraIntro(const Pen& pen, const UiText& t);

    /**
     * The Output tab: the target PC and port, then the VRChat-only rows (parameter prefix, EyeTrackingActive type, Steam Link's names, VRChat's own eye tracking),
     * or what to set up in VRCFT for LiveLink and FrameEyeOSC (with the EyeTrackingActive type above it while an osc
     * extra output is there: activeTypeRowShown).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawOutput(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The Output tab: its two sub-tabs (the main destination, other apps) and under them the one chosen.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawOutputTab(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * "Other apps": the list (a row per entry with its switch, what and where, why it sends nothing, "Change"),
     * "Add" and lan_only; or the add / change flow in its place.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawExtras(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The add / change flow's step in place of the list.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawExtrasFlow(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * One row of the list: Send / Stop, the name, the format and address, a VPN / PUBLIC tag, why it sends nothing
     * (in red), and "Change".
     * @param pen drawing tools
     * @param t texts
     * @param model the model (its live state)
     * @param entry the entry
     * @param y top
     * @param h height
     * @param locked locked by the command line (greyed, nothing to press)
     */
    void drawExtraRow(const Pen& pen, const UiText& t, const PanelModel& model, const extras::Entry& entry, double y,
                      double h, bool locked);

    /**
     * The flow's title, the line under it and its 1 / 2 / 3 progress at the right.
     * @param pen drawing tools
     * @param t texts
     * @param sub the line under it
     * @param step 1..3
     * @return where what follows starts
     */
    double drawExtrasHeader(const Pen& pen, const UiText& t, const char* sub, int step);

    /**
     * The flow's bottom row: the left button (Cancel / Back) and the right one (Next / Add / Save), with the last
     * write's failure above them.
     * @param pen drawing tools
     * @param left its label
     * @param leftHit what it does
     * @param right its label
     * @param rightHit what it does
     * @param rightUsable whether it can be pressed
     */
    void drawExtrasFooter(const Pen& pen, const char* left, const PanelHit& leftHit, const char* right,
                          const PanelHit& rightHit, bool rightUsable);

    /**
     * The left column's destinations under the main one: the pupils straight to VRChat, then each extra output that
     * is turned on (red with why while it sends nothing).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param x0 left
     * @param x1 right
     * @param y the first line's baseline
     * @param step px between lines
     * @param draw draw them (else only count)
     * @return how many lines
     */
    int drawMoreDestinations(const Pen& pen, const UiText& t, const PanelModel& model, double x0, double x1, double y,
                             double step, bool draw = true);

    /**
     * The Gaze tab: its sub-tabs, and under them the one chosen.
     * @param pen drawing tools
     * @param t texts
     * @param model what is shown (the status, for the one-eye hint)
     * @param view the settings shown
     */
    void drawGaze(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The Gaze tab's "Motion": smoothing on / off, its presets, the three One Euro values and the deadzone.
     * @param pen drawing tools
     * @param t texts
     * @param view the settings shown
     * @param top where it starts
     */
    void drawGazeMotion(const Pen& pen, const UiText& t, const SettingsView& view, double top);

    /**
     * The Gaze tab's "Reach": the gaze scale (left / right and up / down, each pair with its lock) and moving the eyes
     * separately.
     * @param pen drawing tools
     * @param t texts
     * @param model what is shown (the status, for the one-eye hint)
     * @param view the settings shown
     * @param top where it starts
     */
    void drawGazeReach(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view, double top);

    /**
     * The Gaze tab's "Glitch guard": holding the gaze while blinking, skipping unreliable gaze, and the despike.
     * @param pen drawing tools
     * @param t texts
     * @param view the settings shown
     * @param top where it starts
     */
    void drawGazeGlitch(const Pen& pen, const UiText& t, const SettingsView& view, double top);

    /**
     * The Eye fit tab: the fit's box (the whole fit, re-centering, how it stands), "Gaze source" (or "Fine-tune"'s
     * values by hand while that is open) and the footer ("Measure IPD", re-centering when put on, the "..." menu).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawEyeFit(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The Eye fit tab while a fit runs: "look at the dot", how, and a big "Stop" (the dots show in front of it).
     * @param pen drawing tools
     * @param t texts
     * @param fit the fit
     */
    void drawEyeFitRunning(const Pen& pen, const UiText& t, const gaze_fit::View& fit);

    /**
     * The Eye fit tab's box at the top: its title and how the fit stands (fitted with the date, not fitted, or why it
     * failed or can't run, in short), the whole fit, "Center only" and "?" in one row; under the row, when there is more
     * to say (a failure's text and numbers, its record and "Reset", the eyeball map kept), the box grows.
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param v the settings shown
     * @param y top
     * @return its height
     */
    double drawFitBox(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double y);

    /**
     * The Eye fit tab's "Gaze source": its header (when the numbers were measured, and the gaze error check's button),
     * a row per source as a bar of the wearer's error from the last check (sorted by it; tapped to show the source in
     * the detail panel), and the detail panel: the source's good and weak points, whether it needs an eye fit, and the
     * button that switches to it (PanelAction::SetGazeSource).
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param v the settings shown
     * @param y top
     * @param bottom the lowest it may reach
     */
    void drawGazeSources(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double y,
                         double bottom);

    /**
     * The Eye fit tab's footer: "Measure IPD", the re-center-when-put-on switch (auto_recenter) and the "..." button.
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param y top of its buttons
     */
    void drawFitFooter(const Pen& pen, const UiText& t, const PanelModel& m, double y);

    /**
     * The Eye fit tab's "..." menu over the footer: Reset, Clear center correction, Fine-tune and the sounds; while it
     * is open nothing else on the tab can be pressed, and a press beside it closes it.
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param v the settings shown
     * @param footerY top of the footer's buttons
     * @param firstButton the first of the tab's buttons (they are made unusable)
     */
    void drawFitMenu(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double footerY,
                     size_t firstButton);

    /**
     * "Fine-tune" on the Eye fit tab, gaze page: the zero point, the gains and the far-down hold.
     * @param pen drawing tools
     * @param t texts
     * @param view the settings shown
     * @param eyeball the eyeball's gaze is sent (eyeballNow InUse): the page is grey, its values unused
     * @param busy a fit is running (nothing can be changed)
     * @param y top
     */
    void drawEyeFitGaze(const Pen& pen, const UiText& t, const SettingsView& view, bool eyeball, bool busy, double y);

    /**
     * The Eye fit tab's round "?" (the help page "What each button does").
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param size its width and height
     */
    void drawFitHelpButton(const Pen& pen, double x, double y, double size);

    /**
     * The Eye fit tab's help page ("What each button does"): "Back" at the top left, then a box per button.
     * @param pen where to draw
     * @param t texts
     */
    void drawEyeFitHelp(const Pen& pen, const UiText& t);

    /**
     * "Measure IPD"'s pages (ipd_screen.h) in place of the Eye fit tab's: the dial to set first (its scale: where it is,
     * where it goes, where it measures), the dot to look at with the time left, the IPD to set on the same scale with
     * the measurements it averages, or why it couldn't measure; the buttons at the bottom right.
     * @param pen where to draw
     * @param t texts
     * @param v the screen
     */
    void drawIpd(const Pen& pen, const UiText& t, const ipd_screen::View& v);

    /**
     * "Fine-tune" on the Eye fit tab, eyelid page: each eye's four lid readings.
     * @param pen drawing tools
     * @param t texts
     * @param view the settings shown
     * @param saved the fit in config.json
     * @param busy a fit is running (nothing can be changed)
     * @param y top
     */
    void drawEyeFitLids(const Pen& pen, const UiText& t, const SettingsView& view, const FitInConfig& saved, bool busy,
                        double y);

    /**
     * A plain button (or an accent one) with a centered label.
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param label the label
     * @param hit what it does
     * @param usable whether it can be pressed
     * @param accent accent fill
     * @param textSize the label's size (smaller if it doesn't fit)
     */
    void drawButton(const Pen& pen, double x, double y, double w, double h, const std::string& label,
                    const PanelHit& hit, bool usable, bool accent, double textSize = 19);

    /**
     * The Eyelids tab: its sub-tabs, and under them the one chosen.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawLids(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The Eyelids tab's "Look": where the eyelids come from now, how easily widening shows (one row saying it can't
     * on a SteamOS that caps openness, without the cameras), the smoothing presets and the lid sync slider.
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param v the settings shown
     * @param top where it starts
     */
    void drawLidsLook(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double top);

    /**
     * The Eyelids tab's "Blinks & squint": the blink hold, blinking both eyes together and the lowest eyelid when
     * narrowed, each with its note beside it.
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param v the settings shown
     * @param top where it starts
     */
    void drawLidsBlinks(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double top);
    /**
     * The sent eyelid part of "Blinks & squint": each eye's eyelid as sent with ③ and the camera floor on it, and ③'s
     * row.
     * @param pen the pen
     * @param t the texts
     * @param m the model
     * @param v the settings
     * @param y where it starts
     * @return where the next row starts
     */
    double drawSentLids(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double y);
    /**
     * The Eyelids tab's "Brows": raising the brows with widening (brow_from_widen) and, while it is on, how far
     * (brow_strength).
     * @param pen drawing tools
     * @param t the words
     * @param v the settings as shown
     * @param top where the page starts
     */
    void drawLidsBrows(const Pen& pen, const UiText& t, const SettingsView& v, double top);

    /**
     * The Advanced tab.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawAdvanced(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The Advanced tab's sub-tabs: a segmented control across the card (a dot after "Version" while a new release is
     * available).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param y its top
     * @param h its height
     */
    void drawSubTabs(const Pen& pen, const UiText& t, const PanelModel& model, double y, double h);

    /**
     * A tab's sub-tabs: a segmented control across the card, one text size for all (the largest at which each fits).
     * @param pen drawing tools
     * @param y its top
     * @param h its height
     * @param pages the sub-tabs: their labels and buttons
     * @param selected the one shown (its button can't be pressed)
     * @param dot the one with a dot after its label (-1 = none)
     */
    void drawPageSwitch(const Pen& pen, double y, double h, const std::vector<Option>& pages, int selected, int dot);

    /**
     * A page drawn into a view: as it is when it fits; else a little narrower beside ▲ / ▼, clipped to the view and
     * scrolled (only what shows can be pressed).
     * @param pen drawing tools
     * @param viewTop the view's top
     * @param viewBottom its bottom
     * @param scroll px scrolled (kept within the page)
     * @param maxScroll where to write how far it can scroll
     * @param viewH where to write the view's height
     * @param scrollable where to write whether it scrolls
     * @param page draws the page from its top to a right edge and returns its height
     */
    void drawScrolled(const Pen& pen, double viewTop, double viewBottom, double& scroll, double& maxScroll,
                      double& viewH, bool& scrollable, const std::function<double(double top, double right)>& page);

    /**
     * The Advanced tab's sub-tab shown, as a page.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     * @param top the page's top (moved up by the scroll)
     * @param right the rows' right edge
     * @return the page's height
     */
    double drawAdvancedPage(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view,
                            double top, double right);

    /**
     * "Version": the version (large), when it was last checked and what came of it, the update button and the new
     * release's summary, under them "Version history", the automatic check's chip and "Check now", and "Get test
     * versions".
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     * @param top the page's top
     * @param right its right edge
     * @return its height
     */
    double drawVersionPage(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view,
                           double top, double right);

    /**
     * The row at the bottom of "Version" that opens the other Frame apps' list: their icons overlapping, "Frame apps by
     * sasaken@" and how many of them aren't installed, and a chevron.
     * @param pen drawing tools
     * @param t texts
     * @param m the model (its apps)
     * @param x0 left
     * @param y top
     * @param x1 right
     */
    void drawAppsRow(const Pen& pen, const UiText& t, const PanelModel& m, double x0, double y, double x1);

    /**
     * An app's icon (fetched or built in), or its letters on a dark tile when it has none.
     * @param pen drawing tools
     * @param entry the app
     * @param x left
     * @param y top
     * @param size side (px)
     */
    void drawAppIcon(const Pen& pen, const frame_apps::Entry& entry, double x, double y, double size);

    /**
     * One app in the list: its icon, name and description, and "Install" (not installed) or a chip with its state.
     * @param pen drawing tools
     * @param t texts
     * @param language the panel's language (the description's)
     * @param entry the app
     * @param index its place in the list (AppsInstall's arg)
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     */
    void drawAppLine(const Pen& pen, const UiText& t, Language language, const frame_apps::Entry& entry, int index,
                     double x, double y, double w, double h);

    /**
     * The other Frame apps' list in place of the Advanced tab: the title, a cross, a row per app (scrolled with ▲ / ▼
     * when they don't fit), where the list comes from and "Open the installer".
     * @param pen drawing tools
     * @param t texts
     * @param m the model (its apps)
     */
    void drawAppsList(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * The confirmation over the list (only its buttons and the tabs stay usable): the app and "Install", the command
     * Konsole will run, what to expect, why it couldn't open, "Cancel" and "Open in Konsole".
     * @param pen drawing tools
     * @param t texts
     * @param m the model (its apps)
     */
    void drawAppsConfirm(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * "Having trouble": the diagnostics row (its code and "Open"), the newest three records, how to read them over
     * SSH and "All records".
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param top the page's top
     * @param right its right edge
     * @return its height
     */
    double drawTroublePage(const Pen& pen, const UiText& t, const PanelModel& model, double top, double right);

    /**
     * "Having trouble"'s eye camera speed (SteamVR's eyeTrackingRateMin): its title and hint, "Always 90 a second" /
     * "Let SteamVR decide", and the eye data's rate now under the hint. Only drawn when this SteamVR has the setting.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param y the row's top
     * @param right the page's right edge
     * @return the height used (0 when not drawn)
     */
    double drawEyeRateRow(const Pen& pen, const UiText& t, const PanelModel& model, double y, double right);

    /**
     * "Debug tools": the gaze dots and their distance, the eye log, and the eye capture while eyecam-rec runs.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     * @param top the page's top
     * @param right its right edge
     * @return its height
     */
    double drawToolsPage(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view,
                         double top, double right);

    /**
     * "Files": the files' places, frameeyeosc's PID and how long it has run, and what the command line locks.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param top the page's top
     * @param right its right edge
     * @return its height
     */
    double drawFilesPage(const Pen& pen, const UiText& t, const PanelModel& model, double top, double right);

    /**
     * "Data" ("Saved data"): what frameeyeosc and eyecam keep on the disk, each kind's count and size, and its "Delete"
     * (eyecam's while eyecam-rec runs and counts them, never while it records or calibrates).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param top the page's top
     * @param right its right edge
     * @return its height
     */
    double drawDataPage(const Pen& pen, const UiText& t, const PanelModel& model, double top, double right);

    /**
     * "Saved data"'s confirmation before a delete (dataConfirm_), in the Advanced tab's place: what goes, what stays,
     * and that it can't be undone.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     */
    void drawDataDelete(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * One record as a row: when, what, a short line, its result's badge and "View".
     * @param pen drawing tools
     * @param t texts
     * @param record the record
     * @param x0 left
     * @param x1 right
     * @param y top
     * @param h height
     */
    void drawRecordRow(const Pen& pen, const UiText& t, const report::Summary& record, double x0, double x1, double y,
                       double h);

    /**
     * A result's badge ("OK" green, "失敗" red, "片目だけ" accent), right-aligned.
     * @param pen drawing tools
     * @param t texts
     * @param result the result
     * @param right its right edge
     * @param cy its middle
     * @param size the text size
     * @return its width
     */
    double drawResultBadge(const Pen& pen, const UiText& t, report::Result result, double right, double cy, double size);

    /**
     * A record in place of the Advanced tab: "‹ Back", what ran and when, the conditions, the result's badge, the reason
     * in a box, the key log lines, and the files with their sizes, the diagnostic code and the folder.
     * @param pen drawing tools
     * @param t texts
     * @param model the model (records.opened)
     */
    void drawRecord(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * All records in place of the Advanced tab: "‹ Back", the title, and a row each (scrolled when they don't fit).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     */
    void drawRecordsAll(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * The bar on a failed calibration: its log was saved, where to find it, and "View record". Measured (draw false)
     * or drawn.
     * @param pen drawing tools
     * @param t texts
     * @param folder the record
     * @param x0 left
     * @param x1 right
     * @param y top
     * @param draw draw it (else only measure)
     * @return its height
     */
    double drawRecordBar(const Pen& pen, const UiText& t, const std::string& folder, double x0, double x1, double y,
                         bool draw = true);

    /**
     * ▲ / ▼ at the right edge of a scrolled view (a third of the view per press) and a thin bar between them with
     * where the view is.
     * @param pen drawing tools
     * @param action the buttons' action (arg -1 up, 1 down)
     * @param x the column's left
     * @param viewTop the view's top
     * @param viewBottom the view's bottom
     * @param scroll px scrolled
     * @param maxScroll as far as it can scroll
     * @param contentH the content's height
     */
    void drawScrollBar(const Pen& pen, PanelAction action, double x, double viewTop, double viewBottom, double scroll,
                       double maxScroll, double contentH);

    /**
     * The version history in place of the Advanced tab: a title row with "Close", one row per version (newest
     * first; the open one shows its summary and items), clipped to the card and scrolled, and ▲ / ▼ on the right.
     * @param pen drawing tools
     * @param t texts
     * @param model the model (the changelog, and the installed version)
     */
    void drawHistory(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * The diagnostics page in place of the Advanced tab: the title and what it is for, the diagnostic code and "Back",
     * then four cards of label / value rows (diag::cards). A value that doesn't fit beside its label goes under it
     * (two lines at most, one if the card would overflow, smaller type last).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     */
    void drawDiag(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * A small pill that opens the diagnostics page.
     * @param pen drawing tools
     * @param t texts
     * @param right its right edge
     * @param top its top
     * @param h its height
     * @param size its text size
     * @param draw draw it (else only measure)
     * @return its width
     */
    double drawDiagChip(const Pen& pen, const UiText& t, double right, double top, double h, double size,
                        bool draw = true);

    /**
     * The eye cameras tab: the setup checklist until it is done (drawSetup), then their page (drawCameraPage); a
     * calibration from that page and how it ended show as the setup's card (drawPageCalib), its failure as drawRun.
     * @param pen drawing tools
     * @param t texts
     * @param model the model (its eyecam view)
     * @param view the settings shown
     */
    void drawEyecam(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * What eyecam-rec runs, in large type to read in the headset: the light warning before a recording, searching,
     * recording and calibrating (the step's instruction, the seconds left, the step number, a progress bar, the fps
     * and "Stop"; "No light" or the calibration's name by the step number), and a failed calibration or recording
     * with "again". The recorder's message and a failed command's reply under it. (The recording's on the Advanced
     * tab, the calibrations' on the eye cameras tab.)
     * @param pen drawing tools
     * @param t texts
     * @param model the model (its eyecam view)
     * @param title the section's title instead of the recording's ("" = its own; "Record for squint training")
     */
    void drawRun(const Pen& pen, const UiText& t, const PanelModel& model, const std::string& title = "");

    /**
     * The gaze error check while it runs, in the Advanced tab's place: what to do, and a big "Stop" (the dot shows in
     * front of the panel).
     * @param pen the pen
     * @param t texts
     */
    void drawMeasureRun(const Pen& pen, const UiText& t);

    /**
     * The gaze error check's result (or why there is none), in the Advanced tab's place until it is closed: per
     * source its errors, its mean offset and its worst place, a picture of the places with each source's offsets.
     * @param pen the pen
     * @param t texts
     * @param m the model
     */
    void drawMeasureResult(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * The headset slip test while it runs, in the Advanced tab's place: the step's line large with its time left as a
     * bar, which step of how many, how to do it, and a big "Stop" (the dot and the same line show in front of the
     * panel).
     * @param pen the pen
     * @param t texts
     * @param m the model
     */
    void drawSlipRun(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * The headset slip test's result (or why there is none), in the Advanced tab's place until it is closed: the mean
     * moves, then per push direction how far Valve's and the pupils' gaze moved, and the eye video.
     * @param pen the pen
     * @param t texts
     * @param m the model
     */
    void drawSlipResult(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * The headset re-seat test while it runs, in the Advanced tab's place: the step's line large with its time left as
     * a bar (a re-seat: the wearer's time), which re-seat of how many, how it goes, and a big "Stop" (the dot and the
     * same line show in front of the panel).
     * @param pen the pen
     * @param t texts
     * @param m the model
     */
    void drawReseatRun(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * The headset re-seat test's result (or why there is none), in the Advanced tab's place until it is closed: the
     * mean error on the dots, a row per re-seat with Valve's and the pupils', how much a re-seat changed them, and the
     * eye video.
     * @param pen the pen
     * @param t texts
     * @param m the model
     */
    void drawReseatResult(const Pen& pen, const UiText& t, const PanelModel& m);

    /**
     * "Record for squint training" (contrib::screen): the consent, the question about glasses, the start with what to
     * do, the recording (drawRun, titled with it), a try that didn't finish, the end (how many, the folder, how to
     * send it, pack, delete), and the confirmation before deleting. The title and the cross at the top.
     * @param pen drawing tools
     * @param t texts
     * @param model the model (its contribution and eyecam view)
     */
    void drawContrib(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * The confirmation before deleting the contribution, over its sheet.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     */
    void drawContribDelete(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * Debug tools' "Record for squint training" row: "Record" and "Recordings" (only once the eye cameras are set up),
     * and how many so far.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param y the row's top
     * @param right the page's right edge
     * @return its height
     */
    double drawContribRow(const Pen& pen, const UiText& t, const PanelModel& model, double y, double right);

    /**
     * The guest eye test's sheet in the Advanced tab's place (guest_test.h): the setup, the consent, the run, the
     * result or the sessions' list, as model.guest says.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     */
    void drawGuest(const Pen& pen, const UiText& t, const PanelModel& model);

    /**
     * The setup checklist: (1) a password, (2) the tool, (3) the eye movements, (4) done. Steps done in a row each
     * (green), the current one in a card (setupCard), those to come muted under it.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param screen which one (not Camera)
     */
    void drawSetup(const Pen& pen, const UiText& t, const PanelModel& model, eyecam::SetupScreen screen);

    /**
     * A calibration from the usual page, and how it ended, in the setup's card: titled with the calibration instead of
     * (3), without the checklist around it.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param screen Learn (calibrating), Fail (the standard widening) or Calibrated
     */
    void drawPageCalib(const Pen& pen, const UiText& t, const PanelModel& model, eyecam::SetupScreen screen);

    /**
     * The current step's card in the checklist (or a calibration's from the usual page), measured (draw false) or
     * drawn.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param screen which step and how
     * @param x0 its text's left
     * @param x1 its text's right
     * @param top its top
     * @param draw draw it (else only measure)
     * @param page from the usual page: titled with the calibration (this wear's or the user's) instead of (3)
     * @return its height
     */
    double setupCard(const Pen& pen, const UiText& t, const PanelModel& model, eyecam::SetupScreen screen, double x0,
                     double x1, double top, bool draw, bool page = false);

    /**
     * The eye cameras' usual page: what drives the eyelids now, camera_lids, the widening sensitivity, a calibration
     * when something feels off, the user's own (optional), and what to do when.
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param view the settings shown
     */
    void drawCameraPage(const Pen& pen, const UiText& t, const PanelModel& model, const SettingsView& view);

    /**
     * The usual page's "How the video is taken" card, while eyecam-rec says where the buffers come from: its title and
     * what is in use; with an eyecam-rec that takes "set source", the choice (auto / dsp / the tool) and the tool's row
     * (installed or not, and "Install" or "Remove" in Konsole: the panel never runs sudo); a line about the choice,
     * then the trade-off between the two ways. What doesn't fit in `room` is left out, the trade-off first.
     * @param pen drawing tools
     * @param t texts
     * @param view eyecam-rec
     * @param top its top
     * @param room the height it may take
     * @return its height (0 when it isn't shown)
     */
    double drawSourceCard(const Pen& pen, const UiText& t, const eyecam::View& view, double top, double room);

    /**
     * The Eyelids tab's widening slider ("見開きの出やすさ"): dull at the left, sensitive and the value at the right.
     * For the cameras (both eyes, or one) it is eyecam-rec's sensitivity (held, its own value, and after it is let go
     * of until status.json has it); for Valve's values lid_widen's four stops (a press goes to the nearest one, its
     * level's name at the right); greyed when nothing can be driven.
     * @param pen drawing tools
     * @param t texts
     * @param m the model (eyecam-rec's status)
     * @param v the settings shown
     * @param widen what it drives (widenSlider)
     * @param x0 left
     * @param x1 right
     * @param y top
     * @param h height
     */
    void drawWidenSlider(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v,
                         const WidenSlider& widen, double x0, double x1, double y, double h);

    /**
     * A setting's slider over its whole range: the low end's word at the left, the high end's and the value at the
     * right. Held, it follows the pointer (numberShown); let go of, the caller writes it.
     * @param pen drawing tools
     * @param name the setting
     * @param value its value (numberShown)
     * @param low the left end's word
     * @param high the right end's word
     * @param x0 left
     * @param x1 right
     * @param y top
     * @param h height
     * @param usable it can be moved (not locked)
     */
    void drawNumberSlider(const Pen& pen, const char* name, double value, const char* low, const char* high, double x0,
                          double x1, double y, double h, bool usable);

    /**
     * A setting's value as its slider shows it: its own while held.
     * @param name the setting
     * @param value the setting's value
     * @return the value to show
     */
    double numberShown(const char* name, double value) const;

    /**
     * A setting's value at a pointer position on its slider's track (on its step grid).
     * @param name the setting
     * @param x px from the left
     * @return the value (NaN if its slider wasn't drawn)
     */
    double numberAt(const std::string& name, double x) const;

    /**
     * The Eyelids tab's "Valve eyelids": a line on what decides the eyelids, the auto calibration (eyes without a fit,
     * not from the cameras), the per-eye scales, the openness bars with the closed and open marks and their values,
     * and the smoothing values.
     * @param pen drawing tools
     * @param t texts
     * @param m the model
     * @param v the settings shown
     * @param top where it starts
     */
    void drawLidsDetails(const Pen& pen, const UiText& t, const PanelModel& m, const SettingsView& v, double top);

    /**
     * A button with an icon before its label (centered together).
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param label the label
     * @param hit what it does
     * @param usable whether it can be pressed
     * @param accent accent fill
     * @param textSize the label's size (smaller if it doesn't fit)
     * @param icon the icon
     */
    void drawIconButton(const Pen& pen, double x, double y, double w, double h, const std::string& label,
                        const PanelHit& hit, bool usable, bool accent, double textSize, ButtonIcon icon);

    /**
     * At the bottom of the status column while the eye cameras aren't set up: what to do next (a button to their
     * tab); right after the setup, that they are ready (green, for a short while).
     * @param pen drawing tools
     * @param t texts
     * @param model the model
     * @param screen the eye cameras' screen (eyecam::setupScreen)
     * @param x0 left
     * @param x1 right
     */
    void drawSetupNotice(const Pen& pen, const UiText& t, const PanelModel& model, eyecam::SetupScreen screen,
                         double x0, double x1);

    /**
     * The left column's card while frameeyeosc holds the owner's learning after a guest eye test until the headset has
     * been off: what is held, the owner's "the owner wears it" (two presses), or that it is being ended.
     * @param pen drawing tools
     * @param t the texts
     * @param model the model
     * @param x0 left
     * @param x1 right
     */
    void drawGuestReleaseCard(const Pen& pen, const UiText& t, const PanelModel& model, double x0, double x1);




    /**
     * The light warning before a start: a red "Light warning" title with a warning sign, the warning in a red box,
     * "Start with light" / "Start without light" and "Cancel".
     * @param pen drawing tools
     * @param t texts
     * @param view the recorder (a command on its way greys out the two starts)
     * @param y the top under the section title
     */
    void drawEyecamConfirm(const Pen& pen, const UiText& t, const eyecam::View& view, double y);

    /**
     * The recommendation prompt over everything (only its buttons stay usable).
     * @param pen drawing tools
     * @param t texts
     */
    void drawPrompt(const Pen& pen, const UiText& t);

    /**
     * Open the "what's new" intro due for the tab showing now, if any and nothing else is open or under way over it
     * (intro::due): the prompts, the keypad, the eye preview, a sheet, an eye fit or a check running.
     * @param model what is shown
     */
    void openIntroDue(const PanelModel& model);

    /**
     * The open "what's new" intro over everything, as the prompts (only its buttons stay usable): a "New" mark, its
     * title, its paragraphs, "Got it" and, when it points to a row, "Try it".
     * @param pen drawing tools
     * @param t texts
     * @param language the language its own text is shown in
     */
    void drawIntro(const Pen& pen, const UiText& t, Language language);

    /**
     * Close the open intro, seen (the caller saves introsSeen).
     */
    void closeIntro();

    /**
     * The keypad for the target PC over everything (only its buttons stay usable).
     * @param pen drawing tools
     * @param t texts
     */
    void drawKeypad(const Pen& pen, const UiText& t);

    /**
     * A notice at the bottom of the status column while a new release is available, installing or installed.
     * Pressing it opens the Advanced tab.
     * @param pen drawing tools
     * @param t texts
     * @param u the update status
     * @param x0 left
     * @param x1 right
     */
    void drawUpdateNotice(const Pen& pen, const UiText& t, const frame_updater::UpdateStatus& u, double x0, double x1);

    /**
     * A section title across the content (muted, with a line under it).
     * @param pen drawing tools
     * @param y top
     * @param title the title
     * @param lineRight where the line under it stops (0 = the content's right edge)
     * @return the height used
     */
    double drawSectionTitle(const Pen& pen, double y, const std::string& title, double lineRight = 0);

    /**
     * A row's title on the left, with a hint or the "locked" note under it.
     * @param pen drawing tools
     * @param t texts
     * @param y row top
     * @param h row height
     * @param title the title
     * @param hint the hint (may be empty)
     * @param locked show the lock note instead of the hint
     * @param indent how far right of the usual place (room for a numbered circle before it)
     * @param badge a "Camera" badge after the title (cameraBadge; the title gets smaller to leave it room)
     */
    void drawRowLabel(const Pen& pen, const UiText& t, double y, double h, const std::string& title,
                      const std::string& hint, bool locked, double indent = 0, bool badge = false);

    /**
     * A pill with 2 or more choices; the chosen one gets the accent fill, a check mark and bold text.
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param options the choices
     * @param selected the chosen index, -1 if none
     * @param size text size
     * @param locked locked by the command line (gray, shows the value, can't be pressed)
     */
    void drawSegmented(const Pen& pen, double x, double y, double w, double h, const std::vector<Option>& options,
                       int selected, double size, bool locked = false);

    /**
     * A − value ＋ control for one config key.
     * @param pen drawing tools
     * @param x left
     * @param y top
     * @param w width
     * @param h height
     * @param name the key (its step and range come from the key table)
     * @param value the value now
     * @param text the value as shown
     * @param usable whether it can be changed now
     * @param locked locked by the command line
     * @param low extra lower bound
     * @param high extra upper bound
     * @param outline its outline while usable (nullptr: the usual border)
     * @param tap the value's own button while usable (nullptr: none), as the port's keypad
     */
    void drawStepper(const Pen& pen, double x, double y, double w, double h, const char* name, double value,
                     const std::string& text, bool usable, bool locked, double low = -1e9, double high = 1e9,
                     const Color* outline = nullptr, const PanelHit* tap = nullptr);

    /**
     * The value between a stepper's − and ＋ as a button (the port's keypad): a light fill while pointed at, a line
     * under where the value goes. Drawn before the value.
     * @param pen drawing tools
     * @param hit what it does
     * @param x left (after −)
     * @param y the stepper's top
     * @param w width (up to ＋)
     * @param h the stepper's height
     * @param textW the value's width as drawn
     */
    void drawValueTap(const Pen& pen, const PanelHit& hit, double x, double y, double w, double h, double textW);

    /**
     * A caption above a stepper, optionally led by a numbered circle (the lid marks).
     * @param pen drawing tools
     * @param x left
     * @param baseline text baseline
     * @param text the caption
     * @param number 1..4 for a numbered circle, 0 for none
     * @param locked add a padlock (the value is locked by the command line)
     */
    void drawCaption(const Pen& pen, double x, double baseline, const std::string& text, int number, bool locked);
};

/**
 * The line under "Frame apps by sasaken@" on "Version": how many of the listed apps aren't installed, or that all are.
 * @param t texts
 * @param entries the other apps (frameeyeosc itself left out)
 * @return the line
 */
std::string appsCountText(const UiText& t, const std::vector<frame_apps::Entry>& entries);

/**
 * Why a destination sends nothing, in the panel's language: frameeyeosc's known reasons (status.json's refused and
 * last_error: "same as main", "public address", "could not resolve: ...") translated, any other one as it is.
 * @param t texts
 * @param reason frameeyeosc's words
 * @return the text
 */
std::string extraReasonText(const UiText& t, const std::string& reason);

/** Where the left column's rows under the destinations go (statusLayout). */
struct StatusLayout {
    double shift = 0;      ///< how far the rates and everything under them move down for the destination lines
    double dy = 0;         ///< ...the eyelids, which also make room for the slow-tracker line
    double eyeTop[2] = {0, 0};  ///< each eye's eyelid rows (their bars and the sent value end 36 px under it)
    double divider = 0;    ///< the line above the gaze
    double g = 0;          ///< how far the gaze part moves down
    double box = 0;        ///< the gaze box's size (each eye's, while they move separately)
    double legendFirst = 0;  ///< the shared box's legend: its first line's baseline...
    double legendK = 1;    ///< ...and how close its lines are (1 = as without the destination lines)
    double lowest = 0;     ///< the lowest baseline the gaze part draws (the legend's last line, or each eye's x / y)
    double limit = 0;      ///< where the bottom row starts (the eye cameras' setup, or the message and preview button)
};

/**
 * Where the left column's rows go under the destinations: down by the lines more destinations take, the eyelid rows
 * closer together when that is a lot (both with the slow-tracker line or without), the line above the gaze never
 * closer than 8 px under the second eye's row, and the gaze boxes smaller by what the gaze part moved down, so that
 * it still ends above the bottom row. With no more destinations, everything is where it always was.
 * @param more the destination lines under the main one (0 to 4)
 * @param slow the slow-tracker line is shown (trackerRateCause isn't None)
 * @param perEye a gaze box for each eye
 * @param setupCard the eye cameras' setup at the bottom
 * @return the places
 */
StatusLayout statusLayout(int more, bool slow, bool perEye, bool setupCard);

/**
 * Whether the left column shows the guest eye test's card for the owner: frameeyeosc holds the owner's learning after
 * the test until the headset has been off (its status, or its marker while frameeyeosc is down), the panel no longer
 * holding it itself.
 * @param m the model
 * @return true if it does
 */
bool guestReleaseCardShown(const PanelModel& m);

/**
 * The add / change flow's last button: "Add and send" while adding; while changing, "Save and send" for an entry that
 * is stopped now (saving turns it on), else "Save changes".
 * @param t texts
 * @param draft the flow's choices
 * @param list the list now
 * @return the label
 */
const char* extrasSaveLabel(const UiText& t, const extras::Draft& draft, const extras::List& list);

/**
 * Draw the dashboard thumbnail (an eye and "Eye"). The launcher icons in contrib/icons are the same picture.
 * @param fonts the fonts
 * @param size edge length in px
 * @param rgba where to write un-premultiplied RGBA
 * @param pngPath also save a PNG here if not empty
 */
void renderThumbnail(const FontSet& fonts, int size, std::vector<uint8_t>& rgba, const std::string& pngPath = "");

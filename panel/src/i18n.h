// On-screen text in Japanese and English. Drawing code never contains text itself; it takes it from here.
// Logs stay in English and are not in this table. Arrows and other symbols are icon markers (icons.h: ICON_ARROW_RIGHT
// and the like), drawn with paths; report.txt and --report turn them back into characters (icon::plain).
#pragma once

#include <string>

/** Display language. */
enum class Language { Ja, En };

/**
 * The Frame's system language, used while config.json has no language.
 * Japanese if Steam's language setting (the "language" value in ~/.steam/registry.vdf, read only) is Japanese;
 * if that can't be read, Japanese if LC_ALL / LC_MESSAGES / LANG is; English otherwise.
 * Looked up once and remembered.
 * @return the language
 */
Language systemLanguage();

/**
 * All text of the panel. Fields ending in "Format" are printf formats.
 */
struct UiText {
    // Status column
    const char* title;              ///< panel heading
    const char* badgeSending;       ///< sending
    const char* badgeWaiting;       ///< running, sending, but no eye data
    const char* badgePaused;        ///< sending is paused
    const char* badgeNotRunning;    ///< frameeyeosc is not running
    const char* notRunningHint1;    ///< what that means (line 1)
    const char* notRunningHint2;    ///< (line 2)
    const char* destination;        ///< "Destination" label
    const char* outputVrchatShort;  ///< "VRChat" in the destination line
    const char* outputLivelinkShort;  ///< "VRCFT (LiveLink)" in the destination line
    const char* outputModuleShort;  ///< "VRCFT (FrameEyeOSC)" in the destination line
    const char* searchingPc;        ///< auto target not found yet
    const char* modeAuto;           ///< target chosen automatically
    const char* modeFixed;          ///< target fixed
    const char* rateLabel;          ///< messages per second label
    const char* rateFormat;         ///< "%.0f /s"
    const char* trackerRateLabel;   ///< samples from the eye tracker per second (label; the value uses rateFormat)
    const char* trackerRateLowHint;  ///< shown when it is low
    const char* trackerRateSlowHere;     ///< the line below a low rate: frameeyeosc was too slow to take the samples
    const char* trackerRateSlowTracker;  ///< the line below a low rate: the eye tracker itself delivered few
    const char* eyeRateSlow;     ///< ...in its place while SteamVR's eyeTrackingRateMin is below 90 (eye_rate::Line::Offer)
    const char* eyeRateSet;      ///< ...the pill after it, which writes 90
    const char* eyeRateDone;     ///< ...in its place for a few seconds after it was pressed
    const char* eyeRateRefused;  ///< ...the eye data still low after that (the offer shows again)
    const char* lidsTitle;          ///< eyelids heading
    const char* legendRaw;          ///< raw value (legend)
    const char* legendBeforeSmoothing;  ///< the gaze pads' ring: the gaze source's own before smoothing (legend)
    const char* legendSent;         ///< sent value (legend)
    const char* left;               ///< "L"
    const char* right;              ///< "R"
    const char* gazeTitle;          ///< gaze heading
    const char* leftEye;            ///< "Left" over the left eye's gaze pad
    const char* rightEye;
    const char* noEyeData;          ///< no eye data
    const char* errorPrefix;        ///< before frameeyeosc's config_error
    const char* sourceErrorPrefix;  ///< before frameeyeosc's source_error (the eye tracker can't be read)
    const char* dominantEyeLeft;    ///< "Track Dominant Eye Only" is on with the left eye (gaze title line)
    const char* dominantEyeRight;   ///< ...with the right eye
    const char* errWrite;           ///< writing config.json failed
    const char* errConfigBroken;    ///< config.json can't be parsed
    const char* errAutostart;       ///< systemctl enable/disable failed
    // The eye preview: the left column's button and the sheet it opens (eye_preview.h)
    const char* previewButton;          ///< the button at the bottom of the left column (and the sheet's title)
    const char* previewSourceSent;      ///< which values drive the drawn eyes: as sent...
    const char* previewSourceRaw;       ///< ...as read (Valve's openness, the gaze before smoothing)...
    const char* previewSourceCamera;    ///< ...the eye camera's own
    const char* previewMirror;          ///< the switch that shows the eyes as in a mirror (off: seen from the front)
    const char* previewPicture;         ///< the switch for the eye cameras' pictures
    const char* previewMarkLids;        ///< the switches for the marks over them: the eyelids' (and their value)...
    const char* previewMarkPupil;       ///< ...the ring on the pupil...
    const char* previewMarkWindow;      ///< ...the frame the pupil is looked for in
    const char* previewFreeze;          ///< stop the drawing where it is
    const char* previewResume;          ///< ...and let it move again
    const char* previewLidFormat;       ///< an eye's chip: its eyelid (%.2f)
    const char* previewLidNone;         ///< ...without one
    const char* previewFromValve;       ///< the badge: the eyelid is Valve's (the eye camera's is cameraBadge)
    const char* previewPupilFormat;     ///< an eye's chip: its pupil (%.1f mm)
    const char* previewPupilNone;       ///< ...without one
    const char* previewClosed;          ///< on a camera picture: eyecam-rec reads the eye closed
    const char* previewPictureLidFormat;  ///< on a camera picture: the eyelid eyecam-rec sent for it (%.2f)
    const char* previewGazeFormat;      ///< the footer: the gaze (%+.0f sideways, %+.0f up / down, in degrees)
    const char* previewNotePicture;     ///< the footer while the pictures show: only shown, what the marks are
    const char* previewNoteShape;       ///< ...otherwise: avatars' eyes differ, it is for the movement
    const char* previewWaitingPicture;  ///< in a picture's place while none has come (or it stopped)
    const char* previewCamNotRunning;   ///< why there are no pictures (and no camera values): eyecam-rec isn't running
    const char* previewCamNotSetUp;     ///< ...the eye cameras aren't set up
    const char* previewCamNotInUse;     ///< ...camera_lids is off
    const char* previewCamOld;          ///< why there are no pictures: an eyecam-rec without the preview
    const char* previewCamRefused;      ///< ...eyecam-rec refused "preview on"
    // The eye cameras view (目のカメラ): both pictures large, opened from the sheet
    const char* cameraViewButton;       ///< the sheet's button that opens it
    const char* cameraViewTitle;        ///< its title
    const char* cameraViewLive;         ///< the chip beside the title while pictures come (else previewWaitingPicture
                                        ///< or why there are none, previewCam*)
    const char* cameraViewClose;        ///< the button at its top right (back to the sheet)
    const char* cameraViewPupil;        ///< the switch for the pupil's ring
    const char* cameraViewLids;         ///< the switch for the lids' dots

    // Tabs
    const char* tabBasic;
    const char* tabOutput;
    const char* tabGaze;
    const char* tabGazeFit;
    const char* tabLids;
    const char* tabAdvanced;
    const char* tabEyecam;          ///< the developer tab, only while eyecam-rec runs

    // Shared
    const char* on;
    const char* off;
    const char* locked;             ///< "Locked by command line"
    const char* lowerSmoother;      ///< lower = smoother
    const char* capStill;           ///< One Euro min cutoff caption
    const char* capFast;            ///< One Euro beta caption
    const char* capChange;          ///< One Euro derivative cutoff caption

    // Basic tab
    const char* rowSending;
    const char* hintSending;
    const char* send;
    const char* stop;
    const char* rowOutput;
    const char* hintOutput;         ///< what "sync" means on the cards
    const char* outputVrchat;       ///< the destination cards' titles
    const char* outputLivelink;
    const char* outputModule;
    const char* outputRecommended;  ///< the tag on the LiveLink card
    const char* outputAllInOne;     ///< the tag on the FrameEyeOSC card
    const char* vrchatDirectHint;   ///< under the cards while sending to VRChat directly: where to go if eyes don't move
    /** Each output's two lines (VRChat, LiveLink, FrameEyeOSC): sync, VRCFT. A leading ICON_CHECK and a
     *  space hang in front of the lines on a card (icons.h). */
    const char* outputMarks[3][2];
    // The Basic tab's eye cameras row: not set up (a way to their tab), or set up (the camera_lids switch)
    const char* rowEyeCameras;
    const char* hintEyeCamerasNew;   ///< ...not set up: what they add
    const char* eyeCamerasUnused;    ///< ...its state then (grey)
    const char* eyeCamerasStart;     ///< ...and the button to their tab
    const char* hintEyeCamerasOn;    ///< ...set up: what off means
    const char* eyeCamerasUse;       ///< ...the switch: on...
    const char* eyeCamerasDontUse;   ///< ...and off
    const char* camBriefBoth;        ///< ...the short state after it: both eyes on the cameras...
    const char* camBriefLeft;        ///< ...only the left...
    const char* camBriefRight;       ///< ...only the right...
    const char* camBriefOff;         ///< ...switched off...
    const char* camBriefWarming;     ///< ...learning the relaxed eyes...
    const char* camBriefWaiting;     ///< ...or not on the cameras for another reason (the headset off, ...)
    const char* cameraBadge;         ///< the small green badge after a row that only works with the eye cameras
    const char* fitCenterClear;      ///< the Eye fit tab's button under "Re-center only": its zero point taken out
    const char* fitCenterCleared;    ///< ...the card's line after it
    const char* fitCenterClearedRewear;  ///< ...and, with re-centering when put on, that it comes back then
    // Where a row only for the eye cameras would be while they aren't in use: one dashed line (to their tab)
    const char* cameraLineWiden;     ///< Eyelids, Look
    const char* cameraLineFloor;     ///< Eyelids, Blinks and narrowing
    const char* cameraLinePupils;    ///< Output
    const char* rowActiveType;      ///< how EyeTrackingActive is sent (VRChat directly, osc extras)
    const char* hintActiveType;
    const char* activeOff;
    const char* rowSteamlink;       ///< also send the avatar parameters Steam Link's own OSC sends
    const char* hintSteamlink;
    const char* steamlinkNoPrefix;  ///< after its example address: the prefix is never added
    const char* rowPupils;  ///< LiveLink output: send the pupils straight to VRChat (pupils_to_vrchat)
    const char* hintPupils;  ///< ...why, under it
    const char* pupilsTargetFormat;  ///< ...where they go now ("to %s")
    const char* rowPupilBits;  ///< how the avatar takes pupils: a float or that many bits (pupil_bits)
    const char* pupilBitsFloat;  ///< ...its first segment (0)
    const char* hintPupilBits;  ///< ...under it: how to tell the count
    const char* hintPupilBitsOff;  ///< ...under it while greyed (the pupils don't go straight to VRChat)
    const char* rowNativeEyes;      ///< also send VRChat's own eye tracking input (/tracking/eye/*)
    const char* hintNativeEyes;
    const char* rowVrcFaceTracking;  ///< also send VRChat's own face tracking input (/tracking/face/v1)
    const char* hintVrcFaceTracking;
    const char* rowTarget;
    const char* hintTarget;
    const char* targetAuto;
    const char* targetFixNow;       ///< "Fix to current PC"
    const char* targetEnter;        ///< "Enter IP"
    const char* targetManualFormat;  ///< "Manual %s": a host set by hand (typed or fixed)
    const char* hostEntryTitle;     ///< the keypad for the target PC (IPv4 only; names go in config.json)
    const char* hostEntryHint;
    const char* hostEntryOk;
    const char* hostEntryCancel;
    const char* hostErrEmpty;
    const char* hostErrIpv4;
    const char* portEntryTitle;     ///< the keypad for a port (the main output's, "Other apps"' step 3)
    const char* portEntryHint;
    const char* portErrRange;       ///< (nothing typed: hostErrEmpty)
    const char* rowPort;
    const char* portDefaultVrchat;  ///< the port row's hint: the default port of the output type
    const char* portDefaultLivelink;
    const char* portDefaultModule;
    const char* portReset;          ///< back to default port
    // Output tab, for LiveLink and FrameEyeOSC: what to set up in VRCFT on the PC
    const char* vrcftSetupTitle;
    // Up to four steps each; the ones not used stay nullptr
    const char* vrcftStepsLivelink[4];
    const char* vrcftStepsModule[4];
    const char* vrcftModuleLink;    ///< where the FrameEyeOSC module's zip is, under its first step
    const char* vrcftSetupNote;     ///< the parameter names and syncing are up to VRCFT
    const char* vrcftModulePupils;  ///< FrameEyeOSC with the eye cameras: the pupils go through VRCFT too
    const char* vrcftModuleLinkFailedFormat;  ///< the link couldn't open Chromium ("Couldn't open the browser: %s")
    const char* rowLanguage;
    const char* rowAutostart;
    const char* hintAutostart;
    const char* autostartMissing;
    const char* autostartUnknown;
    const char* resetAll;
    const char* resetConfirm;
    const char* quit;
    const char* quitConfirm;
    const char* footer;             ///< changes apply at once

    // Gaze tab
    const char* rowSmoothing;
    const char* hintSmoothing;
    const char* rowStrength;
    const char* strengthLight;
    const char* strengthMedium;
    const char* strengthStrong;
    const char* strengthMax;        ///< the eyelid smoothing's fourth preset, above strong
    const char* custom;             ///< values don't match a preset
    const char* rawOnNote;          ///< smoothing is off, so these don't apply
    const char* rowFine;
    const char* rowDeadzone;
    const char* hintDeadzone;
    const char* rowHold;
    const char* hintHold;
    const char* rowIndependent;
    const char* hintIndependent;
    const char* hintIndependentOneEye;  ///< instead, while the Frame tracks one eye alone (both eyes get its gaze)
    const char* rowOwnEyeGaze;        ///< under it: how much of each eye's own sideways gaze (own_eye_gaze)...
    const char* hintOwnEyeGaze;       ///< ...and what 0 % and 100 % do, beside the stepper
    const char* rowQuality;
    const char* hintQuality;
    const char* rowDespike;
    const char* hintDespike;

    // Eye fit tab
    const char* rowFit;              ///< the fit box's title
    const char* fitStop;
    const char* fitNeedsRunning;
    const char* fitLocked;
    const char* fitCamerasCalibrating;  ///< the fit buttons grey while the eye cameras calibrate
    const char* fitRunningTitle;     ///< while a fit runs: the one calm line ("Look at the dot")...
    const char* fitHowTo;            ///< ...and under it, what to do (full fit)
    const char* fitHowToCenter;      ///< (re-centering)
    const char* fitDone;             ///< right after a full fit
    const char* fitDoneCenter;       ///< right after re-centering
    const char* fitCardBoth;         ///< the card's one muted line under it: gaze and both eyelids fitted...
    // "Measure IPD" (ipd_screen.h): its button at the Eye fit tab's foot, its pages there, the line in the view
    const char* ipdMeasure;          ///< the button
    const char* ipdTitle;            ///< small, above every page's big line
    const char* ipdWidenFormat;      ///< the dial narrower than it measures: widen it (%s to where; big line, and in the view)
    const char* ipdNarrowFormat;     ///< ...wider: narrow it
    const char* ipdPrepareHowFormat;  ///< ...under it: it starts by itself there (%s)
    const char* ipdPrepareEyesTitle; ///< ...the page's title while the dial is there, but the eyes aren't seen
    const char* ipdPrepareEyes;      ///< ...instead, and in the view: the dial is there, but the eyes aren't seen
    const char* ipdAgainWidenFormat;  ///< ...the page's big line with an earlier result kept: widen it once more
    const char* ipdAgainNarrowFormat;  ///< ...narrow it once more
    const char* ipdAgainHowFormat;   ///< ...under it: the earlier result is kept (%s), it starts by itself there (%s)
    const char* ipdLookDot;          ///< measuring: the line under the dot, and the page's big line
    const char* ipdMeasuringHow;     ///< ...under it on the page
    const char* ipdStillLookDot;     ///< past the usual time, still measuring: the line under the dot
    const char* ipdStillMeasuring;   ///< ...the page's line under the big one
    const char* ipdSecondsFormat;    ///< ...beside the bar: the seconds left (%s)
    const char* ipdTargetFormat;     ///< the result: set it to (%s the target; big line, and in the view)
    const char* ipdRoughHow;         ///< ...under it: a rough guide, changing from wear to wear
    const char* ipdRoughTurnHow;     ///< ...the same for the first result, and that the dot below follows the dial
    const char* ipdFine;             ///< the result: the setting is fine as it is (big line, and in the view)
    const char* ipdFineHowFormat;    ///< ...under it: it is where it measured (%s)
    const char* ipdFineNearFormat;   ///< ...or no further from it than results vary (%s the width, %s the setting now)
    const char* ipdMatched;          ///< ...turned to where it was asked for (big line, and in the view)
    const char* ipdMatchedHowFormat;  ///< ...under it: it is at the width measured (%s)
    const char* ipdMatchedNearFormat;  ///< ...or near enough to it (%s the width, %s the setting now)
    const char* ipdCaptionNowFormat;  ///< after a line in the view: the setting now (%s)
    const char* ipdNowFormat;        ///< the scale's label over the setting now (%s)
    const char* ipdScaleNarrow;      ///< ...its left end
    const char* ipdScaleWide;        ///< ...its right end
    const char* ipdNthFormat;        ///< a result's measurements, from the second on: which one (%s its number)
    const char* ipdThisTime;         ///< ...the one just made
    const char* ipdAverage;          ///< ...their average
    const char* ipdAverageOfFormat;  ///< ...with how many (%s), when not all of them are shown
    const char* ipdFailed;           ///< couldn't measure: the page's big line
    const char* ipdFailedCaption;    ///< ...the line in the view
    const char* ipdKeptFormat;       ///< ...an earlier result is kept (%s it, with "mm")
    const char* ipdFailNoGeometry;   ///< ...why and what to do: no factory eye-camera calibration
    const char* ipdFailNoCameras;    ///< ...no frames from the eye cameras
    const char* ipdFailNoSetting;    ///< ...SteamVR doesn't say the headset's IPD setting
    const char* ipdFailTooFew;       ///< ...too few frames with a pupil
    const char* ipdFailUnsteady;     ///< ...never steady
    const char* ipdFailImplausible;  ///< ...the pupils where no eye sits
    const char* ipdFailFarOffFormat;  ///< ...the dial further from the eyes than it measures right (%s where it asks for it)
    const char* ipdFailOutOfRange;   ///< ...an estimate the dial can't be set to
    const char* ipdFailOddValue;     ///< ...an estimate no IPD is likely to be
    const char* ipdStop;             ///< "Stop" (waiting for the dial, measuring)
    const char* ipdBack;             ///< "Back to the earlier result"
    const char* ipdStartOver;        ///< "Start over": the earlier results cleared
    const char* ipdAgain;            ///< "Measure again"
    const char* ipdClose;            ///< "Close"
    const char* fitCardGazeOnly;     ///< ...the gaze only (the eyelids learned)...
    const char* fitCardGazeLeftLid;  ///< ...the gaze and one eye's eyelid...
    const char* fitCardGazeRightLid;
    const char* fitCardLidsOnly;     ///< ...the eyelids only (no gaze fit)...
    const char* fitCardLeftLidOnly;  ///< ...one eye's eyelid only
    const char* fitCardRightLidOnly;
    const char* fitEyeballKeptFormat;     ///< ...or, with a camera source, the last whole fit kept its old map (%s the
                                          ///< source, fitMapSource; %s why; a line break before "fit again": the card
                                          ///< starts a line there)
    const char* fitEyeballNotMadeFormat;  ///< ...or made none (%s the source, %s why)
    const char* fitMapSource[2];          ///< the source those say: the eyeball's, the pupil position's
    const char* fitEyeballMisses;         ///< why: an eye's map missed the dots (%s the eye)...
    const char* fitEyeballNotSettled;     ///< ...an eye's filter hadn't settled (%s the eye; said as our camera model's, not
                                          ///< the wearer's eyes)...
    const char* fitEyeballNoPupil;        ///< ...the eye camera saw no pupil in an eye at a dot (%s the eye)...
    const char* fitEyeballOther;          ///< ...anything else
    const char* fitEyeballEyes[3];        ///< the eye: left, right, both
    const char* fitSlipShort[3];          ///< ...or, with the pupil position, an eye's glint pair seen too little at the
                                          ///< last whole fit (left, right, both): the slip correction is off, re-seating
                                          ///< and a whole fit again may help (pupilSlipShortLine)
    const char* fitEyeballPartialFormat;  ///< ...or a new map for one eye, the other's kept (%s the eye, %s the source,
                                          ///< %s why)
    const char* fitEyeballWhyMisses;      ///< why, said of that eye: its map missed the dots...
    const char* fitEyeballWhyNotSettled;  ///< ...its filter hadn't settled...
    const char* fitEyeballWhyNoPupil;     ///< ...or the eye camera saw no pupil in it
    const char* fitGazeCenterFormat; ///< "Gaze center: L-R %s, U-D %s"
    const char* fitStandInLeft;      ///< after a full fit: Valve read the left eye stuck at 0 and the eye camera saw it
                                     ///< open, so its gaze counted and its lid fit was kept (gaze_fit::Notes::standIn)
    const char* fitStandInRight;
    const char* fitStandInCenterLeft;   ///< the same after re-centering (no lid fit there)
    const char* fitStandInCenterRight;
    const char* fitHelpTitle;        ///< the help page: its title...
    const char* fitHelpBack;         ///< ...its back button...
    const char* fitHelpNames[8];     ///< ...and per entry (fit, measure IPD, re-center, clear center, reset, when put
                                     ///< on, gaze source, fine-tune): its name...
    const char* fitHelpTexts[8];     ///< ...what it does...
    const char* fitHelpUses[8];      ///< ...and when to use it
    const char* fitFailed;
    const char* failCancelled;       ///< "Stop" pressed
    const char* fitUnchanged;        ///< under a stop (Cancelled, Left, DashboardOpened): "Nothing was changed"
    const char* failLeft;            ///< another tab or dashboard page
    const char* failDashboardOpened; ///< opened while the fit ran without it
    const char* fitRetryAfterDashboard;  ///< ...while re-centering by itself, which tries again once it is closed
    const char* failNotRunning;
    const char* failNoResult;
    const char* failUnsteadyFormat;  ///< %s = the point
    const char* failNotClosed;
    const char* failNoMovementFormat;
    const char* failLidRange;
    const char* failWrite;
    // The numbers behind a failure (one line under it)
    const char* failDetailSeparator;      ///< between the parts ("・")
    const char* failDetailPointFormat;    ///< "%s dot"
    const char* failDetailSamplesFormat;  ///< "%d of %d samples usable" (from frameeyeosc before 0.5.3)
    const char* failDetailSamplesRateFormat;  ///< "%d of %d samples usable%s (needs %d)", %s = failDetailRateFormat
    const char* failDetailRateFormat;     ///< " at %.0f Hz"
    const char* failDetailSpreadFormat;   ///< "spread %s (max %.1f°)"
    const char* failDetailTriesFormat;    ///< "%d tries"
    const char* failDetailEyeLeft;        ///< "L"
    const char* failDetailEyeRight;
    const char* failDetailClosedFormat;   ///< "%s %.2f (needs below %.2f)"
    const char* failDetailMovedFormat;    ///< "moved %.1f° (needs %.1f°)"
    const char* failDetailLidWhereFormat;  ///< "%s eyelid, %s dot"
    const char* failDetailLidFormat;      ///< "open %.2f vs shut %.2f, %.2f apart (needs %.2f)"
    const char* failDetailLidNone;        ///< no open reading
    const char* pointCenter;
    const char* pointUp;
    const char* pointDown;
    const char* pointLeft;
    const char* pointRight;
    const char* pointClosed;
    const char* pointCorners[4];     ///< the eyeball source's corners: up-left, up-right, down-right, down-left
    const char* targetClose;         ///< on the target: "Close your eyes\nfor 3 s" (two lines)
    const char* targetKeepClosed;
    const char* targetOpen;
    const char* fitReset;
    const char* fitDetails;          ///< the fold with the values by hand
    const char* rowOffset;
    const char* hintOffset;
    const char* rowGain;
    const char* hintGain;
    const char* capLeftRight;
    const char* capUpDown;
    const char* capUp;
    const char* capDown;
    const char* detailsGaze;         ///< "Fine-tune" pages
    const char* detailsLids;
    const char* rowDownHold;         ///< holding the sideways gaze when looking far down
    const char* hintDownHold;
    const char* rowGazeSource;       ///< where the gaze comes from (gaze_source; a test)...
    const char* gazeSourceStandard;  ///< ...Valve's gaze (the eye server's) in its rows and detail panel
    const char* gazeSourceWaitFitFormat;  ///< under the row: a camera source chosen (%s: its card name), Valve's gaze
                                          ///< sent until the next whole fit...
    const char* gazeSourceNoCamera;  ///< ...or for want of the eye cameras (calibration or eyecam-rec)
    const char* gazeCardEyeball;     ///< the "Gaze source" cards' names (Valve's is gazeSourceStandard): the eyeball...
    const char* gazeCardPupil;       ///< ...the pupil position
    const char* gazeBadgeUsual;      ///< the badge on Valve's card...
    const char* gazeBadgeTest;       ///< ...on the two camera sources' (a test)...
    const char* gazeBadgeRecommended;  ///< ...and on the one recommended (gaze_measure::recommendedSource)
    const char* gazeCardBeforeFit;   ///< beside a row's greyed number: measured before the last whole fit or Reset
    const char* gazeCardPros[3][2];  ///< the detail panel: each source's two good points (Valve, eyeball, pupil
                                     ///< position)...
    const char* gazeCardCons[3][2];  ///< ...and its two weak points
    const char* gazeCardNeedNone;    ///< ...its line above its button: no eye fit needed (Valve)...
    const char* gazeCardNeedFit;     ///< ...or a whole eye fit needed (the camera sources)
    const char* gazeNotMeasured;     ///< "Gaze source"'s header line before any check: what measuring tells...
    const char* gazeMeasureStale;    ///< ...or, the numbers measured before the last whole fit or Reset: measure again...
    const char* gazeMeasureStopped;  ///< before it, when the last check stopped partway (the rows keep the result
                                     ///< before, with its date)...
    const char* gazeMeasureFailed;   ///< ...or it couldn't measure
    // The Eye fit tab (one box for the fit at the top, then "Gaze source" as a bar per source with a detail panel)
    const char* fitStatusNotYet;     ///< the fit box's status: nothing fitted yet...
    const char* fitStatusFitted;     ///< ...fitted (when unknown)...
    const char* fitStatusFittedFormat;  ///< ...fitted, with when the last whole fit was (%s: "12/13 21:10")...
    const char* fitStatusUnusable;   ///< ...or the buttons can't be pressed (the reason under the row)
    const char* fitWholeFormat;      ///< its main button: the whole fit (%s: its seconds, 32 or 20)...
    const char* fitWholeAgainFormat; ///< ...once something is fitted
    const char* fitCenterShort;      ///< ...and the re-center (the middle dot)
    const char* gazeHeaderMeasuredFormat;  ///< after "Gaze source": when the numbers were measured (%s: "12/13 21:12")
    const char* gazeMeasureAgainLong;  ///< its button at the right, once measured (how long it takes)...
    const char* gazeMeasureFirstShort; ///< ...or before any check
    const char* gazeGuide;           ///< under the bars: what the degrees mean (once measured)...
    const char* gazeIntro;           ///< ...or, before any check, why one might try the camera sources (hedged)
    const char* gazeGainFormat;      ///< above the guide when a test source is recommended: switching to it (%s its
                                     ///< name) takes the error from Valve's to its own (%s "4.6° → 2.1°")...
    const char* gazeGainInUseFormat; ///< ...or, that source already in use, what it gives now
    const char* gazeSourceWhat[3];   ///< the detail panel, under its state: what each source is (Valve, eyeball,
                                     ///< pupil position)
    const char* gazeDevFormat;       ///< the developer's own error with a source (%s "1.6°"; gaze_measure::
                                     ///< kDeveloperErrors, the sources with one), hedged: in a row the wearer hasn't
                                     ///< measured, and always in the detail panel
    const char* gazeDetailInUse;     ///< the detail panel: the source shown is the one in use...
    const char* gazeDetailOtherFormat;  ///< ...or another is (%s: its name)
    const char* gazeUseFormat;       ///< its button: switch to it (%s: its name)...
    const char* gazeUseFitFormat;    ///< ...one whose map comes with the next whole fit...
    const char* gazeUsing;           ///< ...or it is in use already (greyed)
    const char* rewearSwitch;        ///< the footer's switch: re-center when the headset is put on (auto_recenter)
    const char* fitMenuSoundsOn;     ///< the "..." menu's sound switch, on...
    const char* fitMenuSoundsOff;    ///< ...and off
    const char* fitGazeEyeballUnused;  ///< "Fine-tune"'s gaze page with the eyeball source: its gaze center and range
                                       ///< are not used (the eyeball has its own map from the eye fit)
    const char* rowEyeLog;           ///< the eye log row (Advanced tab)
    const char* eyeLogRecord;        ///< its button: start...
    const char* eyeLogStopFormat;    ///< ...and stop, with the time so far ("Stop 1:23")
    const char* eyeLogWhereFormat;   ///< where the files go ("Saved to %s")...
    const char* eyeLogLimit;         ///< ...and that it stops by itself after 60 minutes
    const char* eyeLogDrift;         ///< ...with the eye cameras in use: eyecam's numbers kept beside it
    const char* eyeLogFailedFormat;  ///< it could not start or ended by itself ("Couldn't record: %s")
    const char* eyeLogAutoStopped;   ///< the last one was stopped by the 60-minute limit
    const char* recordingFormat;     ///< the mark in the left column while recording ("Recording 1:23")
    const char* downHoldFormat;      ///< "Below %s°"
    const char* rowLidFit;
    const char* hintLidFit;
    const char* capClosed;
    const char* capAhead;
    const char* lidFitInUse;         ///< Eyelids tab, instead of the learned values
    const char* rowWiden;            ///< how easily a fitted eye widens (lid_widen)...
    const char* hintWiden;
    const char* widenModes[4];       ///< ...off, less, normal, more
    const char* widenFollowsLeft;    ///< the left eye has no room and widens with the right
    const char* widenFollowsRight;
    const char* widenNoRoom;         ///< neither eye has room
    const char* opennessSaturated;   ///< a relaxed open eye reads 1.0 (SteamOS 0.4.3), so widening can't come through
    const char* lidMarksUnused;      ///< the same, the marks open: they are only for eyes without a fit

    // Lids tab
    const char* rowCalibration;
    const char* learnedFormat;      ///< "Learned L %s / R %s"
    const char* notLearned;
    const char* learning;
    const char* calibrationReset;
    const char* rowScale;
    const char* hintScaleAuto;
    const char* hintScaleFixed;
    const char* hintScaleFitted;    ///< the scales of fitted eyes fine-tune the fit
    const char* scaleAuto;
    const char* scaleFixed;
    const char* marksTitle;         ///< "Open and close your eyes and match the lines"
    const char* markClosed;
    const char* markOpen;
    const char* rowSync;
    const char* hintSync;
    const char* rowBlink;
    const char* hintBlink;
    const char* blinkHold;          ///< label before the blink_hold_ms stepper
    const char* blinkSync;          ///< label before the blink_sync_below stepper
    const char* rowLidSmooth;

    // Advanced tab
    const char* sectionTools;       ///< section titles: the gaze dots and the eye log...
    const char* sectionFiles;       ///< ...and the file locations and the process
    const char* sectionHelp;        ///< ...and the diagnostics row ("Having trouble")
    const char* diagRowHint;        ///< under the diagnostics row's title
    const char* diagOpen;           ///< the diagnostics row's button
    const char* updateCheckChip;    ///< the automatic update check, as a chip in the version row ("... On")
    const char* historyButton;      ///< the version row's button that opens the version history
    const char* historyTitle;       ///< the version history's title
    const char* historyClose;       ///< its button back to the Advanced tab
    const char* historyMissing;     ///< no CHANGELOG.md (or CHANGELOG.ja.md) was found
    // The Advanced tab's sub-tabs (a segmented control at its top)
    const char* advVersion;         ///< the version, updates and the version history
    const char* advTrouble;         ///< the diagnostics and the recent records
    const char* advTools;           ///< the gaze dots, the eye log and the eye capture
    const char* advFiles;           ///< the files and the process
    const char* advData;            ///< what is kept on the disk ("Saved data")
    const char* updateToFormat;     ///< the update button: "%s に更新する" (the new version)
    const char* updateNotesFormat;  ///< over the new release's summary: "%s の内容"
    // The other Frame apps (frame-apps' strings.md): the row at the bottom of "Version", the list it opens and the
    // confirmation before the installer opens in Konsole. Their names and descriptions come from frame_apps' catalog
    const char* appsAllTitle;           ///< the row's title and the list's title
    const char* appsAllCountFormat;     ///< under the row's title (%1$d the apps listed, %2$d of them not installed)
    const char* appsAllInstalledFormat; ///< ...when all are installed (%d the apps listed)
    const char* appsInstall;            ///< an app that isn't installed: its button
    const char* appsChipRunning;        ///< an app that runs (its unit is active): the chip
    const char* appsChipInstalled;      ///< an app that is installed, not running
    const char* appsChipBusy;           ///< an app whose Konsole is still open (and the menu button then)
    const char* appsListSub;            ///< under the list's title
    const char* appsListNote;           ///< at the bottom of the list: where the list comes from ("\n" breaks it)
    const char* appsOpenInstaller;      ///< the list's button that opens the installer's menu
    const char* appsClose;              ///< the list's close button (its name; it is drawn as a cross)
    const char* appsConfirmTitleFormat; ///< the confirmation for one app ("%s を入れる", the app's name)
    const char* appsConfirmMenuTitle;   ///< ...for the menu
    const char* appsConfirmLead;        ///< over the command
    const char* appsConfirmProgress;    ///< for one app: where the progress shows
    const char* appsConfirmMenu;        ///< for the menu: what it offers
    const char* appsConfirmNoSudo;      ///< always: no sudo, all in the home folder
    const char* appsConfirmClose;       ///< always: close Konsole when done
    const char* appsConfirmCancel;      ///< its buttons
    const char* appsConfirmLaunch;
    const char* appsErrorBusy;          ///< Konsole couldn't be opened (frame_apps::LaunchResult): Busy
    const char* appsErrorNoDisplay;     ///< ...NoDisplay
    const char* appsErrorNoKonsole;     ///< ...NoKonsole
    const char* appsErrorFailed;        ///< ...Failed and UnknownApp
    const char* rowEyeRate;          ///< "Having trouble"'s row for the eye cameras' speed (SteamVR's eyeTrackingRateMin)
    const char* hintEyeRate;         ///< ...under it
    const char* eyeRateFull;         ///< ...its choice: eyeTrackingRateMin 90
    const char* eyeRateSteamVr;      ///< ...its choice: the key removed (SteamVR's default)
    const char* eyeRateNowFormat;    ///< ...the line under it: the eye data's rate now (%.0f)
    // Records of calibrations and eye fits (report.h): the "Having trouble" page, a record, all records, report.txt
    const char* recordsTitle;       ///< "Recent records"
    const char* recordsHint;        ///< beside it
    const char* recordsNone;        ///< none yet
    const char* recordView;         ///< a row's button
    const char* recordsAllFormat;   ///< the button to all of them: "すべての記録（%s）" and a chevron (the count)
    const char* recordsAllTitleFormat;  ///< their page's title: "すべての記録（%s）"
    const char* recordsKept;        ///< beside it: how many are kept
    const char* recordsSsh;         ///< how to read them over SSH
    const char* recordBack;         ///< a chevron and " Back" on a record and on all records
    const char* recordReason;       ///< before a failure's reason
    const char* recordOutcome;      ///< before what came of a run that went well
    const char* recordFlow;         ///< over the key log lines
    const char* recordFlowNone;     ///< no key log lines
    const char* recordContents;     ///< over the files
    const char* recordFileReport;   ///< what each file is
    const char* recordFileLogs;
    const char* recordFileStatus;
    const char* recordFileCalib;
    const char* recordCode;         ///< before the diagnostic code
    const char* recordMissing;      ///< the record's folder is gone
    const char* recordSavedCalib;   ///< the bar on a failed calibration
    const char* recordShow;         ///< its button, and a failed fit's
    const char* recordStopped;      ///< the reason of a run stopped partway
    const char* recordPanelClosed;  ///< ...of one still running when the panel closed
    const char* recordCalibSilent;  ///< ...of a calibration eyecam-rec stopped answering during
    const char* recordNoStartFormat;  ///< a calibration eyecam-rec refused: "始められなかった: %s"
    const char* resultOk;           ///< the badges
    const char* resultFailed;
    const char* resultPartial;
    const char* resultStopped;      ///< stopped before the end, nothing wrong (grey, not red)
    const char* kindFit;            ///< what ran
    const char* kindRecenter;
    const char* kindRecenterTilt;
    const char* kindCalibWear;
    const char* kindCalibUser;
    const char* condDashOpen;       ///< the conditions
    const char* condDashClosed;
    const char* condAuto;           ///< the re-wear fit run by itself
    const char* condCameraFormat;   ///< "カメラ %.0f 枚/秒"
    const char* condPutOnFormat;    ///< "かぶってから %.0f 秒"
    const char* condSeparator;      ///< between them: "・"
    const char* reportTitle;        ///< report.txt's first line
    const char* reportKind;         ///< its labels
    const char* reportTime;
    const char* reportResult;
    const char* reportVersions;
    const char* reportCode;
    const char* reportEyeData;
    const char* reportBefore;
    const char* reportFlow;
    const char* reportFiles;
    const char* reportParenFormat;    ///< an aside after the kind: "（%s）"
    const char* reportSecondsFormat;  ///< after the times: "（%.1f 秒）"
    const char* reportTrackerFormat;  ///< "Valve %.0f 回/秒"
    const char* reportMissedFormat;   ///< "（取りこぼし %.0f）"
    const char* reportOffFormat;      ///< "（目のデータ %.0f 秒ぶりに再開）"
    const char* sourceCore;         ///< the logs' names
    const char* sourcePanel;
    const char* sourceEyecam;
    const char* sourceValve;
    const char* flowStartFormat;    ///< the key lines in the panel's words: "%s 開始（%s）"
    const char* flowDashOpen;
    const char* flowDashClosed;
    const char* flowFit;
    const char* flowRecenter;
    const char* flowTilt;
    const char* flowTryFormat;      ///< "%s %d 回目 %d/%d", an arrow, "%s"
    const char* flowAgain;
    const char* flowFailed;
    const char* flowOk;
    const char* flowDotHiddenFormat;  ///< "点を消した（%.1f 秒）"
    const char* flowResumedFormat;    ///< "目のデータ 再開（%.0f 秒ぶり）"
    const char* flowPutOnFormat;      ///< "かぶった（%.0f 秒ぶり）"
    // The diagnostics page (diag.h; the Advanced tab's "Diagnostics")
    const char* diagButton;              ///< opens the diagnostics page (Advanced tab; eye cameras' "no video")
    const char* diagTitle;               ///< the diagnostics page's title
    const char* diagSub;                 ///< ...the line under it
    const char* diagCodeLabel;           ///< over the diagnostic code
    const char* diagBack;                ///< back to the Advanced tab
    const char* diagCardVersions;        ///< the cards' titles
    const char* diagCardEyeData;
    const char* diagCardCameras;
    const char* diagCardCalib;
    const char* diagRowTool;             ///< the rows' labels
    const char* diagRowOutput;
    const char* diagRowGaze;
    const char* diagRowSend;
    const char* diagRowCap;
    const char* diagRowLids;
    const char* diagRowCoreError;
    const char* diagRowState;
    const char* diagRowSearch;
    const char* diagRowBlocks;
    const char* diagRowProx;
    const char* diagRowRewear;           ///< taken off and put back on: eyecam-rec's headset_off_count...
    const char* diagRewearFormat;        ///< ...the count ("%lld")
    const char* diagRewearWaiting;       ///< ...after it while waiting_for_eyes (both eyes not seen yet)
    const char* diagRowPupil;
    const char* diagRowLoad;
    const char* diagRowWhen;
    const char* diagRowResult;
    const char* diagRowPupilFrames;
    const char* diagRowPupilAt;
    const char* diagRowWindow;
    const char* diagRowLastError;
    const char* diagToolOutdated;        ///< the tool: an update brought a newer one
    const char* diagToolMissing;         ///< ...not found where install.sh puts it
    const char* diagToolBundledFormat;   ///< ...the installed copy's checksum, and install.sh's when it differs (%s %s)
    const char* diagModeAuto;            ///< the target PC: Steam Link's
    const char* diagModeFixed;           ///< ...fixed (the host follows)
    const char* diagRateFormat;          ///< a rate ("%.0f": a second)
    const char* diagMissedFormat;        ///< samples frameeyeosc missed in the last second
    const char* diagDroppedFormat;       ///< datagrams dropped in the last second
    const char* diagPaused;              ///< sending paused
    const char* diagCapOn;               ///< a relaxed open eye reads 1.0 (SteamOS 0.4.3)
    const char* diagCapOff;
    const char* diagLidsBoth;            ///< where the eyelids come from
    const char* diagLidsLeft;
    const char* diagLidsRight;
    const char* diagLidsValve;
    const char* diagNoWiden;             ///< ...after it, while widening is off (widen)
    const char* diagNone;                ///< no error
    const char* diagCoreNotRunning;      ///< frameeyeosc isn't running
    const char* diagCoreNoTarget;        ///< no target PC found (Steam Link's)
    const char* diagWithTimeFormat;      ///< when a message came, and the message ("%s · %s")
    const char* diagVideoSlotsFormat;    ///< the eye video flows (%d: the ring's slots)
    const char* diagVideo;               ///< ...without the slots
    const char* diagNotWorn;             ///< not found: the proximity sensor says the headset is off
    const char* diagNoVideo;             ///< not found though worn
    const char* diagOneEyeOnly;          ///< only one eye's video
    const char* diagSearching;           ///< searching, nothing said yet
    const char* diagLiveOff;             ///< live processing off
    const char* diagWaitingTool;         ///< waiting for the tool to hand over the buffers
    const char* diagNoRecorder;          ///< eyecam-rec isn't running
    const char* diagError;               ///< eyecam-rec is in "error"
    const char* diagCandidatesFormat;    ///< the last look: candidate frames
    const char* diagHzFormat;            ///< ...how often they were rewritten
    const char* diagSlotsFormat;         ///< ...the ring's slots
    const char* diagBothEyes;
    const char* diagOneEye;
    const char* diagStopNoCandidates;    ///< ...where it stopped
    const char* diagStopSplitBuffers;
    const char* diagStopNotRefreshing;
    const char* diagStopFewSlots;
    const char* diagChangedFormat;       ///< the 64 KiB blocks changed before the last look
    const char* diagNotLooked;           ///< no look yet
    const char* diagUnreadable;          ///< the proximity sensor can't be read
    const char* diagEyesFormat;          ///< a value per eye ("L %s · R %s")
    const char* diagMsFormat;            ///< live processing time per frame
    const char* diagRowCamera;           ///< the eye cameras' frame rate (status.json cam_fps)...
    const char* diagCameraFpsFormat;     ///< ...frames a second ("%d fps")
    const char* diagCameraLow;           ///< ...after it, under eyecam::kLowCameraFps (" (low)")
    const char* diagOk;                  ///< the last calibration went through
    const char* diagFailedFormat;        ///< ...failed (%s: why)
    const char* diagPreviousLeft;        ///< ...without the left eye (it kept its previous values)
    const char* diagPreviousRight;
    const char* diagSameAsResult;        ///< eyecam-rec's last error is the last calibration's result
    const char* diagNoCalib;             ///< no calibration yet

    // The eye cameras tab (eyecam-rec's state and controls; its recording is on the Advanced tab)
    const char* eyecamTitle;           ///< the title over the tab
    const char* eyecamStart;           ///< the big button that sends "start"
    const char* eyecamSearching;       ///< searching: looking for the eyes
    const char* eyecamStop;            ///< the button that sends "stop"
    const char* eyecamErrorTitle;      ///< error: the heading over the recorder's message
    const char* eyecamRetry;           ///< error: start again
    const char* eyecamUnknownFormat;   ///< a state this panel doesn't know ("State: %s")
    const char* eyecamFpsFormat;       ///< "fps  L %s / R %s"
    const char* eyecamNotLocked;       ///< while recording without camera frames (headset off): put it on
    // Why the eyes' video isn't found, as eyecam-rec says (status.json "search"; eyecam::searchText), in place of the
    // call to put the headset on and under the setup's (3)
    const char* searchNotWornFormat;   ///< the proximity sensor says the headset is off (%d: its reading)
    const char* searchNotWorn;         ///< ...without a reading
    const char* searchNoVideo;         ///< worn, but no eye video (eye tracking off in SteamVR?)
    const char* searchOneEye;          ///< only one eye's video
    const char* eyecamRemainingFormat; ///< seconds left of the step ("%d s left")
    const char* eyecamStepFormat;      ///< "Step %d of %d"
    const char* eyecamSending;         ///< a command waits for its reply
    const char* eyecamReplyFailedFormat;  ///< the last command failed ("Couldn't %s: %s")
    const char* eyecamStepNormal;      ///< the instruction of each step label
    const char* eyecamStepWiden;
    const char* eyecamStepClose;
    const char* eyecamStepSquint;
    const char* eyecamStepLookUp;
    const char* eyecamStepLookDown;
    const char* eyecamStepLookLeft;   ///< (as the wearer sees it)
    const char* eyecamStepLookRight;
    const char* eyecamStepBright;
    const char* eyecamStepDark;
    const char* eyecamStepEnd;
    const char* eyecamStepLeadIn;  ///< the countdown before the first step
    const char* eyecamLightTitle;      ///< the light warning before a start: its red title
    const char* eyecamStorageNote;     ///< ...under it: where the video goes, how big, and to delete it
    const char* eyecamStorageRow;      ///< the same, shorter, next to the recording's button
    const char* eyecamLightWarning;    ///< ...the warning ("\n" breaks a line, "\n\n" between paragraphs)
    const char* eyecamStartWithLight;  ///< ...sends "start"
    const char* eyecamStartNoLight;    ///< ...sends "start widen_nolight"
    const char* eyecamCancel;          ///< ...back without starting
    const char* eyecamNoLight;         ///< by the step number while recording without the light
    // ...the eye cameras for frameeyeosc (their usual page): what frameeyeosc uses now
    const char* cameraUseBoth;         ///< the cameras drive both eyes
    const char* cameraUseLeft;         ///< ...only the left one
    const char* cameraUseRight;        ///< ...only the right one
    const char* cameraUseValve;        ///< Valve's values (camera_lids off, or no reason given)
    const char* cameraUseValveFormat;  ///< Valve's values, and why ("... (%s)")
    const char* cameraWhyNotCalibrated;  ///< ...not calibrated for this wear
    const char* cameraWhyNoCamera;     ///< ...no live camera values reach frameeyeosc
    const char* cameraWhyWarming;      ///< ...eyecam-rec is still learning the relaxed eyes
    const char* cameraPupilSuffix;     ///< after "in use" when the pupils come from the cameras too
    const char* eyecamWarmingFormat;   ///< by the cameras' title while learning the relaxed eyes ("... %d s left")
    const char* eyecamLiveOff;         ///< eyecam-rec doesn't read the cameras live (nothing to calibrate for)
    // ...while calibrating, and after a failed calibration
    const char* eyecamCalibWearTitle;  ///< the title while calibrating for this wear
    const char* eyecamCalibUserTitle;  ///< ...for the user
    const char* eyecamCalibWaiting;    ///< calibrating, before the first step (waiting for the video)
    const char* eyecamCalibErrorTitle; ///< error after a calibration: the heading over the recorder's message
    const char* eyecamCalibRetry;      ///< ...the same calibration again
    const char* eyecamSensitivity;     ///< the widening sensitivity slider (eye cameras)...
    const char* eyecamSensitivityDull; ///< ...its left end
    const char* eyecamSensitivitySharp;  ///< ...its right end
    // The eye cameras' setup checklist, their usual page, the Eyelids tab's widening row, the developer recording
    const char* setupTitle;  ///< the eye cameras tab while not set up: the checklist title
    const char* setupOptional;  ///< ...at its right at (1) and (2)
    const char* setupOneLeft;  ///< ...at (3)
    const char* setupAllDone;  ///< ...when done (green)
    const char* setupStepPassword;  ///< step (1)
    const char* setupStepTool;  ///< step (2)
    const char* setupStepToolAgain;  ///< ...when an update brought a new tool (grab_outdated)
    const char* setupToolUpdated;  ///< ...the line under its title, and in the left column
    const char* toolNoticeOutdated;  ///< set up, the tool outdated: the usual page's card
    const char* eyecamBack;          ///< "Back" on a calibration's or recording's error
    const char* camCalibNeedsLids;   ///< the page's calibrations while camera_lids is off (greyed)
    const char* eyecamUserNeedsWear; ///< a failed user calibration that can't be retried (the headset put back on)
    const char* toolNoticeTooOld;    ///< set up, the tool below the safety floor: the usual page's card (stronger)
    const char* nextToolOutdated;    ///< ...the left column's card, under "install again"
    const char* nextToolTooOld;
    const char* toolNoticeDsp;        ///< set up, dsp_service not answering: the usual page's card (install the tool)
    const char* toolNoticeDspPassword;  ///< ...the same, SteamOS without a password (its button opens passwd)
    const char* nextToolDsp;          ///< ...the left column's card, under "install the tool"
    const char* setupStepLearn;  ///< step (3)
    const char* setupStepDone;  ///< step (4)
    const char* setupLaterTool;  ///< a step still to come, after its name
    const char* setupLaterLearn;
    const char* setupLaterDone;
    const char* setupPasswordLabel;  ///< a step done: its name...
    const char* setupPasswordSet;  ///< ...and what it is (green)
    const char* setupAutoChecked;  ///< ...and how it was found
    const char* setupToolLabel;
    const char* setupToolDone;
    const char* setupNotNeeded;  ///< the password and the tool with the buffer from dsp_service (green)
    const char* setupNoSudo;     ///< ...and why, after the tool's
    const char* setupLearnLabel;
    const char* setupLearnDone;
    const char* setupPassPill;  ///< (1): the pill at the right of its title
    const char* setupPassBody;  ///< (1): why
    const char* setupPassWhere;  ///< (1): rows: where...
    const char* setupPassPath1;  ///< ...the settings path
    const char* setupPassPath2;
    const char* setupPassPath3;
    const char* setupPassKonsole;  ///< ...with Konsole
    const char* setupPassKonsoleHow;
    const char* setupPassMemo;  ///< ...a note
    const char* setupPassMemoText;
    const char* setupPassButton;  ///< ...its button
    const char* setupVideo;  ///< the video button (only with a video URL)
    const char* setupVideoNote;  ///< ...the line under it, before the URL
    const char* setupCheckPill;  ///< (2): the pill
    const char* setupCheckFlow;  ///< (2): how, before the command
    const char* setupCheckTyped;  ///< ...after it
    const char* setupCheckWhat;  ///< (2): rows
    const char* setupCheckWhatText;
    const char* setupCheckPassword;
    const char* setupCheckPasswordText;
    const char* setupCheckSsh;
    const char* setupCheckSshText;
    const char* setupCheckButton;  ///< (2): its button
    const char* setupWaitPill;  ///< (3) before its button: the pill
    const char* setupWaitTitle;  ///< ...the big line
    const char* setupWaitVideo;  ///< ...rows: the camera video...
    const char* setupWaitVideoOk;
    const char* setupWaitVideoNo;
    const char* setupWaitVideoSlowFormat;  ///< ...there, but under eyecam::kLowCameraFps frames a second (%d)
    const char* setupWaitEyeOk;  ///< ...each eye
    const char* setupWaitEyeNo;
    const char* setupWaitEyeNoPupil;  ///< ...the video there, the pupil not found (eyecam::EyeSight::NoPupil)
    const char* setupWaitEyeWeak;  ///< ...the pupil found only some of the time (eyecam::EyeSight::Weak)
    const char* setupWaitButton;  ///< ...the button ("calib wear")
    const char* setupWaitHint1;  ///< ...beside it
    const char* setupWaitHint2;
    const char* setupWaitFoot;  ///< ...under it (also under a failed one's buttons while the video isn't there)
    const char* setupWaitNoPupil;  ///< ...instead, while an eye's pupil isn't found: put the headset on again
    const char* setupErrorEyes;  ///< (3) failed: before the eyes eyecam-rec's message names
    const char* setupLearnPill;  ///< (3) calibrating: the pill
    const char* setupLearnWidenHint;  ///< ...beside the instruction to widen
    const char* setupChipClose;  ///< ...the steps as chips
    const char* setupChipNormal;
    const char* setupChipWiden;
    const char* setupChipSquint;  ///< ...the user calibration's
    const char* setupChipLookUp;
    const char* setupChipLookDown;
    const char* setupChipLookLeft;
    const char* setupChipLookRight;
    const char* setupChipBright;  ///< ...a recording's (the developer recording on the Advanced tab) besides these
    const char* setupChipDark;
    const char* eyecamChipsMoreFormat;  ///< after a recording's chips, the steps left out at the end ("+%d")
    const char* setupLeftBefore;  ///< ...the seconds left: before the number...
    const char* setupLeftAfter;  ///< ...and after it
    const char* setupLearnStepFormat;  ///< ..."Step %d of %d · %d s in all"
    const char* setupLearnFoot;  ///< ...under it
    const char* setupStop;  ///< ...stop
    const char* setupErrorPill;  ///< (3) failed: the pill
    const char* setupAgain;  ///< (3) failed or standard widening: once more
    const char* setupFailPill;  ///< (3) standard widening: the pill
    const char* setupFailTitle;
    const char* setupFailBody;
    const char* setupFailClosed;
    const char* setupFailNormal;
    const char* setupFailWiden;
    const char* setupFailWidenValue;
    const char* setupFailProceed;  ///< ...on with them
    const char* setupFailLater;
    const char* setupDoneTitle;  ///< done: the card
    const char* setupDoneBody;
    const char* setupDoneHelp;  ///< ...what to do if something is off
    const char* setupDoneHelp1;
    const char* setupDoneHelp1Do;
    const char* setupDoneHelp2;
    const char* setupDoneHelp2Do;
    const char* setupDoneButton;
    const char* setupDoneNote;
    const char* calibDonePill;  ///< a calibration from the usual page ended well: the card's pill
    const char* calibDoneTitle;  ///< ...this wear's
    const char* calibDoneBody;
    const char* calibUserDoneTitle;  ///< ...the user's
    const char* calibUserDoneBody;
    const char* calibDoneButton;  ///< ...back to the page
    const char* partialPill;  ///< "calib wear" went through without one eye (calib_failed_eye L / R): the pill
    const char* partialEyeLeft;  ///< ...the eye in its title (a name that starts a sentence)
    const char* partialEyeRight;
    const char* partialTitlePrevFormat;  ///< ..."%s" (the eye) uses its earlier values
    const char* partialTitleProvFormat;  ///< ...or provisional ones (there were no earlier ones)
    const char* partialSetupBody;  ///< ...the setup's: set up, but calibrate again
    const char* partialPageBody;  ///< ...from the usual page
    const char* partialNew;  ///< ...rows: the eye that went through
    const char* partialPrev;  ///< ...the other one: its earlier values
    const char* partialProv;  ///< ...or provisional ones
    const char* userPartialPill;  ///< "calib user" went through with the standard look-down correction on an eye: the pill
    const char* userPartialEyeBoth;  ///< ...both eyes, in its body (partialEyeLeft / partialEyeRight for one)
    const char* userPartialBodyFormat;  ///< ...its body: "%s" (the eyes) look down with the standard correction
    const char* userPreviousPill;  ///< ...with the previous user calibration's look-down correction kept on an eye
    const char* userPreviousBodyFormat;  ///< ...its body: "%s" (the eyes) keep the previous correction
    const char* userMixedPill;  ///< ...one eye on the previous correction, the other on the standard one
    const char* userMixedBodyFormat;  ///< ...its body: the eye on the previous one ("%s"), then the other ("%s")
    /// "calib user" went through with the standard squint on an eye (squeezed shut, it read narrower than the closed
    /// eye; no measured squint before): the pill, when the look down was measured on both eyes
    const char* userSquintStandardPill;
    const char* userSquintPreviousPill;  ///< ...with the previous user calibration's squint kept on an eye
    /// A sentence of the card's body when a squint or a look down went on other values, "%s" the eyes
    /// (partialEyeLeft / partialEyeRight / userPartialEyeBoth): the standard squint, the previous one, the standard
    /// look-down correction, the previous one
    const char* userSquintStandardFormat;
    const char* userSquintPreviousFormat;
    const char* userLookDownStandardFormat;
    const char* userLookDownPreviousFormat;
    const char* userRestLearned;  ///< ...the last one when only squints went on other values: the rest was learned
    const char* userSentenceSep;  ///< ...between those sentences ("。" / ". ")
    const char* nextTitle;  ///< the left column while not set up: its card
    const char* nextPass;  ///< ...what (1) is about
    const char* nextWait;  ///< ...(3) before its button
    const char* nextLearnFormat;  ///< ...(3) calibrating ("%d s left")
    const char* nextFail;  ///< ...(3) standard widening
    const char* nextError;  ///< ...(3) failed
    const char* readyTitle;  ///< the left column right after the setup (green)
    const char* readyNote;
    const char* lidsFromValve;  ///< by the left column's eyelid title: where they come from
    const char* lidsFromCamera;
    const char* lidsFromCameraLeft;
    const char* lidsFromCameraRight;
    const char* lidsFromValveCamera;  ///< ...the cameras without the user calibration (closing, widening)
    const char* camRowState;  ///< the eye cameras page: rows (title, hint)
    const char* camRowStateHint;
    const char* camLearned;  ///< ...the baseline learned (green pill)
    const char* camRelearnButton;  ///< ...the button under it: learn the relaxed eyes again (eyecam "relearn")
    const char* camRelearnHint;    ///< ...what it does, left of it
    const char* camRowCalib;
    const char* camRowCalibHint;
    const char* camCalibButton;
    const char* camCalibSide1;
    const char* camCalibSide2;
    const char* camRowUser;
    const char* camRowUserHint;
    const char* camUserButton;
    const char* camUserSide1;
    const char* camUserSide2;
    const char* camUserWanted1;  ///< ...in place of camUserSide1/2 while it is not done yet (warning colour)
    const char* camUserWanted2;
    const char* camUserNeedsCalib;  ///< ...instead while it can't be pressed
    // The sentence at the bottom of the eye cameras' page (cameraLine)
    const char* camLineBothVrchat;
    const char* camLineBothNoWiden;  ///< ...the cameras drive both eyes, with widening off (widen)
    const char* camLineBoth;
    const char* camLineLeft;
    const char* camLineRight;
    const char* camLineWarmingFormat;
    const char* camLineWarming;
    const char* camLinePutOn;
    const char* camLineOff;
    const char* camHelpTitle;  ///< the "when..." box
    const char* camHelp1;
    const char* camHelp1Do;
    const char* camHelp2;
    const char* camHelp2Do;
    const char* camHelp3;
    const char* camHelp3Do;
    const char* lidsCamButton;
    const char* lidsLook;  ///< the Eyelids tab's sub-tabs: the look (widening, smoothing, sync)
    const char* lidsBlinks;  ///< ...blinks and squints
    const char* lidsFine;  ///< ...how Valve's values are read ("Valve eyelids")
    const char* lidsBrows;  ///< ...the brows (raised with widening)
    const char* gazeMotion;  ///< the Gaze tab's sub-tabs: how the gaze moves (smoothing, deadzone)
    const char* gazeReach;  ///< ...how far it goes (the gaze scale, each eye on its own)
    const char* gazeGlitch;  ///< ...guarding against glitches (blinks, unreliable gaze, dropouts)
    const char* rowGazeScale;  ///< the gaze scale row (gaze_scale_*)
    const char* hintGazeScale;  ///< ...its hint: after the eye fit, kept by fitting again
    const char* capScaleLeft;  ///< ...the captions over its four steppers
    const char* capScaleRight;
    const char* capScaleUp;
    const char* capScaleDown;
    const char* lidsNowLabel;  ///< the Eyelids tab (案E): the band at the top of "Look", "now"
    const char* lidsNowBoth;  ///< ...from both cameras
    const char* lidsNowLeft;  ///< ...the left camera, Valve for the right
    const char* lidsNowRight;  ///< ...the right camera, Valve for the left
    const char* lidsNowValveCamera;  ///< ...the cameras without the user calibration (closing, widening)
    const char* lidsNowValve;  ///< ...Valve's values
    const char* lidsNowWaiting;  ///< ...the eye cameras in use, but neither eye on them yet
    const char* lidsNowSwitch;  ///< ...at its right, set up: where they are switched on and off
    const char* lidsNowUserWanted;  ///< ...in its place without the user calibration (warning colour)
    // The eye cameras tab before they are set up: what they add, and the way into the setup
    const char* camIntroTitle;
    const char* camIntro[3];      ///< the three things they add
    const char* camIntroBox;      ///< the one-time setup, and the video staying in the Frame
    const char* camIntroButton;   ///< starts the setup checklist
    const char* camIntroNote;     ///< without them all works as before
    const char* rowWidenEase;  ///< the one widening slider
    const char* widenHintCamera;  ///< ...its hint: the cameras
    const char* widenHintMixed;  ///< ...one eye on the cameras
    const char* widenHintValve;  ///< ...Valve's values
    const char* widenHintSaturated;  ///< ...nothing to drive
    const char* widenNoteCamera;  ///< ...the line under it: the cameras
    const char* widenNoteValve;  ///< ...Valve's values (four stops)
    const char* widenNoteUnfitted;  ///< ...an eye without an eye fit
    const char* widenSaturated;  ///< ...on a SteamOS that caps openness: the line in the slider's place
    const char* rowWidenSwitch;  ///< whether any eye widens at all (widen): the row above the slider...
    const char* widenSwitchHint;  ///< ...its hint
    const char* widenSwitchOn;  ///< ...its two choices
    const char* widenSwitchOff;
    const char* widenNoteOff;  ///< the line under the slider while widening is off (the slider greyed)
    const char* rowBrowFromWiden;  ///< brows raised with widening (brow_from_widen; choices widenSwitchOn / Off)...
    const char* browFromWidenHint;  ///< ...its hint
    const char* browFromWidenNote;  ///< ...what it does, under its choices (up to three lines; a "\n" breaks one)
    const char* rowBrowStrength;  ///< how far they go up (brow_strength), while it is on...
    const char* browStrengthHint;  ///< ...its hint
    const char* browStrengthWeak;  ///< ...the slider's two ends
    const char* browStrengthStrong;
    const char* rowLidVeto;  ///< the eyelid veto (eyecam-rec's lid_veto; its choices are widenSwitchOn / Off)...
    const char* lidVetoNote;  ///< ...what it does, under its choices (up to three lines)
    const char* blinkHint;  ///< the blink row: its hint
    const char* blinkHoldCaption;  ///< ...beside the hold
    const char* rowBlinkBoth;  ///< blink_sync_below
    const char* blinkBothHint;  ///< ...its hint
    const char* blinkBothNote;  ///< ...beside it
    const char* rowLidFloor;  ///< camera_lid_floor (shown while an eye camera is used)
    const char* lidFloorHint;  ///< ...its hint
    const char* lidFloorNote;  ///< ...beside it
    const char* lidFloorNoteIdle;  ///< ...beside it while no eye is on the cameras
    const char* rowLidOpenSnap;  ///< lid_open_snap (Blinks & squint, under the sent eyelids; VRCFT)
    const char* lidOpenSnapHint;  ///< ...its hint
    const char* capSnapValve;     ///< ...the caption of lid_open_snap (the eyes without the cameras' eyelid)
    const char* capSnapCamera;    ///< ...and of camera_lid_open_snap (the eyes with it)
    const char* valveReadTitle;   ///< "Valve eyelids"' title: how Valve's openness is read
    const char* valveReadStandby; ///< ...beside it while the cameras supply both eyes
    const char* sentLidsTitle;    ///< Blinks & squint: the sent eyelid part's title
    const char* sentLidsHint;     ///< ...beside it
    const char* chipValve;        ///< ...on the right of an eye's bar whose eyelid is Valve's
    const char* lidSmoothHint;  ///< the eyelid smoothing presets: hint
    const char* syncOff;  ///< the lid sync slider: its left end
    const char* syncStrong;  ///< ...its right end
    const char* syncHint;  ///< ...the row hint
    const char* camPupilLine;  ///< the eye cameras page: under "Now" while the pupils go straight to VRChat
    const char* camWidenNotice;  ///< ...the pointer to the Eyelids tab
    const char* camWidenButton;  ///< ...its button
    const char* srcTitle;        ///< ...the "How the video is taken" card: its title
    const char* srcAuto;         ///< ...its choices: auto (the tool when it works, else dsp)
    const char* srcDsp;          ///< ...dsp_service
    const char* srcGrab;         ///< ...the tool
    const char* srcNowDsp;       ///< ...under the title: the buffers come from dsp_service
    const char* srcNowGrab;      ///< ...from the tool
    const char* srcWaitDsp;      ///< ...being taken from dsp_service (waiting for them)
    const char* srcWaitGrab;     ///< ...being taken with the tool
    const char* srcToolIn;       ///< ...the tool's row: installed and usable
    const char* srcToolOut;      ///< ...not installed
    const char* srcToolBroken;   ///< ...installed but not usable
    const char* srcInstall;      ///< ...its button while not installed (Konsole, sudo)
    const char* srcRemove;       ///< ...while installed
    const char* srcRemoveNeedsDsp;  ///< ...why "Remove" can't be pressed (the buffers come from the tool)
    const char* srcSwitchLater;  ///< ...auto keeps dsp until it next takes the buffers, the tool ready meanwhile
    const char* srcNeedsPassword;  ///< ...the tool missing and SteamOS without a password: set one first (the button
                                   ///< opens passwd, setupPassButton)
    const char* srcTradeoff;     ///< ...the bottom line: the tool or dsp, and keeping the other as a spare
    const char* calibCardTitle;  ///< a calibration from the page: the card title
    const char* calibResultTitle;  ///< ...how it ended: the card title
    const char* calibWearNote;  ///< ...at the right of the heading (this wear)
    const char* devTitle;  ///< Advanced tab: the developer section (eye recording)
    const char* devRecord;  ///< ...its row
    const char* devRecordHint;
    // "Record for squint training" (contrib.h): its row on Debug tools, and its sheet
    const char* contribRow;          ///< the row's title, and the sheet's
    const char* contribRowHint;      ///< ...under the title
    const char* contribAbout;        ///< the sheet's line under its title: what it is for
    const char* contribRecord;       ///< ...its "Record" button
    const char* contribRecordings;   ///< ...its "Recordings" button (the folder: pack, delete)
    const char* contribRowIntroFormat;  ///< ...beside them before the first (%s: one recording's size)
    const char* contribRowCountFormat;  ///< ...after it (%d recordings, %s their size)
    const char* contribRowNotSetUp;  ///< ...before the eye cameras are set up (the buttons greyed out)
    const char* contribLead;         ///< the consent: what it is for, and that it is optional
    const char* contribWhatTitle;    ///< ...what is recorded
    const char* contribWhatFormat;   ///< ...(%s: one recording's size)
    const char* contribUseTitle;     ///< ...how it is used
    const char* contribUse;
    const char* contribRemoveTitle;  ///< ...deleting it later
    const char* contribRemove;
    const char* contribSendTitle;    ///< ...how to send it
    const char* contribSendNote;     ///< ...a private share link (Google Drive or similar), never anywhere public
                                     ///< (also on the end's screen)
    const char* contribNote;         ///< ...no light, how long
    const char* contribAgree;        ///< ...its button
    const char* contribCancel;       ///< ...and closing without it
    const char* contribDeleted;      ///< the consent again, right after the recordings were deleted
    const char* contribEyewearTitle; ///< glasses or inserts?
    const char* contribEyewearWhy;   ///< ...what the answer is for
    const char* contribEyewear[4];   ///< ...the answers: neither, glasses, inserts, prefer not to say
    const char* contribBack;         ///< ...back to the consent
    const char* contribReadyTitle;   ///< the recording's start: its title
    const char* contribTips[5];      ///< ...what to do (the squint: as in bright light, not closing)
    const char* contribCountFormat;  ///< ...and on the end: how many so far (%d) and their size (%s)
    const char* contribSpaceFormat;  ///< ...the free space (%s free, %s one recording)
    const char* contribStart;        ///< ...its button
    const char* contribNoSpaceFormat;  ///< ...the recording doesn't fit (%s needed)
    const char* contribWaitEyecam;   ///< ...eyecam-rec busy with something else
    const char* contribNoEyeData;    ///< ...frameeyeosc not running or no eye data (Valve's values are recorded too)
    const char* contribFailedTitle;  ///< a try that didn't finish
    const char* contribWhyStopped;
    const char* contribWhyErrorFormat;    ///< (%s: eyecam-rec's message)
    const char* contribWhyRefusedFormat;  ///< (%s: its reply)
    const char* contribWhyGone;
    const char* contribWhyNoStart;
    const char* contribWhyMissing;
    const char* contribWhyMoveFormat;     ///< (%s: why)
    const char* contribWhyIncompleteFormat;  ///< (%s: the files missing)
    const char* contribWhyNoVideoFormat;     ///< (%s: the eye without frames: leftEye, rightEye or contribBothEyes)
    const char* contribBothEyes;             ///< ...both
    const char* contribWhyUnevenFormat;      ///< (%s, %s: the left eye's and the right eye's frames)
    const char* contribWhyTruncatedFormat;   ///< (%s: the raw files cut short)
    const char* contribWhyValveFormat;       ///< (%s: the share of frames with Valve's values, "42%")
    const char* contribKept;         ///< ...its part went to aborted/
    const char* contribRetry;
    const char* contribDoneTitle;    ///< recorded
    const char* contribManageTitle;  ///< the same screen from "Recordings"
    const char* contribWhereFormat;  ///< (%s: the folder)
    const char* contribAgain;        ///< ...another day or after re-wearing helps more
    const char* contribNext;         ///< ...what to do with it
    const char* contribPack;         ///< "Make one file"
    const char* contribPackHintFormat;   ///< ...beside it (%s: the size it needs free)
    const char* contribPackFormatNote;   ///< ...under it: what the file is, and what opens it
    const char* contribPackingFormat;    ///< ...while packing (%d %)
    const char* contribPackedFormat;     ///< ...done (%s recordings, %s its size; its name under it)
    const char* contribPackFailedFormat; ///< ...failed (%s why)
    const char* contribPackNoSpaceFormat;  ///< ...not enough space (%s needed)
    const char* contribIncompleteFormat;   ///< ...recordings it left out, not usable (%s: their names)
    const char* contribDelete;       ///< "Delete the recordings"
    const char* contribClose;        ///< the end's "Close"
    const char* contribDeleteTitle;  ///< ...the delete's confirmation
    const char* contribDeleteFormat; ///< ...(%s folder, %s size)
    const char* contribDeleteYes;
    const char* contribDeleting;
    const char* contribErrorFormat;  ///< something on the disk failed (%s why)
    const char* rowPrefix;
    const char* prefixNone;
    const char* prefixExample;      ///< "e.g." before an OSC address
    const char* prefixOther;        ///< "Now: %s"
    const char* rowConfigPath;
    const char* configPathMismatch; ///< frameeyeosc reads another config file
    const char* rowCalibrationPath;
    const char* rowStatusPath;
    const char* rowLockedList;
    const char* hintLockedList;
    const char* noneLocked;
    const char* rowCore;
    const char* coreFormat;         ///< "PID %d, up %s"
    const char* notRunning;
    const char* hoursMinutesFormat; ///< "%d h %d min"
    const char* minutesFormat;      ///< "%d min"
    // Saved data (Files page): what is kept on the disk, each kind's count and size and its delete (stored::Kind)
    const char* dataTitle;          ///< "Saved data"
    const char* dataHint;           ///< ...what it is, beside the title
    const char* dataRows[3];        ///< each kind's row
    const char* dataRowHints[3];    ///< ...under it
    const char* dataCountFormats[3];  ///< ...how many and their size (%d count, %s size)
    const char* dataCountOneFormats[3];  ///< ...when there is one
    const char* dataNone;           ///< nothing of that kind
    const char* dataCounting;       ///< not counted yet
    const char* dataNoEyecam;       ///< eyecam's rows while eyecam-rec doesn't run (or can't count them)
    const char* dataBusy;           ///< ...while it records or calibrates
    const char* dataRecordingNote;  ///< the eye log's row while one is recorded (left out, kept)
    const char* dataDelete;         ///< each row's "Delete"
    const char* dataDeleting;
    const char* dataDeletedFormat;  ///< ...done (%s count and size)
    const char* dataFailedFormat;   ///< ...not all of it (%s why)
    const char* dataDeleteTitles[3];   ///< the confirmation's title, per kind
    const char* dataDeleteFormats[3];  ///< ...what goes, what stays, and that it can't be undone (%s folder, %s count
                                       ///< and size)
    const char* dataDeleteRecording;   ///< ...added for the eye logs while one is recorded
    const char* dataDeleteYes;
    const char* dataCancel;

    // Recommendation prompt
    const char* promptVrchat;
    const char* promptVrchatDetail1;
    const char* promptVrchatDetail2;
    const char* promptLivelink;
    const char* promptLivelinkDetail1;
    const char* promptLivelinkDetail2;
    const char* promptModule;
    const char* promptModuleDetail1;
    const char* promptModuleDetail2;
    const char* promptYes;
    const char* promptNo;
    const char* promptNever;  ///< ...the recommendation's third button: not asked again (panel.json's output_prompt)
    const char* promptUserCalib;  ///< the prompt after turning the eye cameras on without the user calibration
    const char* promptUserCalibDetail1;
    const char* promptUserCalibDetail2;
    const char* promptUserCalibNow;  ///< ...its buttons: to the eye cameras tab, or closed
    const char* promptUserCalibLater;
    const char* introGotIt;  ///< a "what's new" intro's close (intro.h; its own text is in intro.cpp)
    const char* introTry;    ///< ...its "Try it": to the row it is about

    // Updates. The texts are vendor/frame-updater/strings.md word for word (same key names); rowVersion and
    // checkedFormat are this panel's own (the version section's title, and the version row's hint on the Advanced tab)
    const char* rowVersion;
    const char* checkedFormat;          ///< under the version (the row's label): "%s に確認" (time or date)
    const char* rowGazeDots;         ///< the debug gaze dots switch
    const char* hintGazeDots;
    const char* dotDistance;         ///< next to its stepper ("Dot distance")
    const char* rowGazeRings;        ///< the rings switch under the dots ("Ring: before the scale")
    const char* hintGazeRings;
    const char* gazeRingsNote;       ///< right of its switch: when the rings show
    const char* rowGazeExtra;        ///< "Extra dots" under the rings: Valve's raw gaze and the other gaze source's
    const char* hintGazeExtra;       ///< ...its hint after the sent dot's colour, while the other chip isn't grey
    const char* gazeExtraValveRaw;   ///< the Valve raw dot's chip (gaze_debug_dots_valve_raw): before the eye fit
    const char* gazeExtraValveFitted;  ///< the other source's chip with gaze_source "eyeball": Valve's, after the fit
    const char* gazeExtraPupil;      ///< ...and with "valve": the pupils' (gaze_debug_dots_compare)
    const char* gazeCompareNeedsMap; ///< the hint while that chip is grey: no pupil map yet (a whole eye fit makes it)
    const char* gazeCompareNeedsEyeball;   ///< ...with "eyeball": the eyeball isn't sent yet
    const char* rowMeasure;          ///< the gaze error check (gaze_measure.h), on Debug tools
    const char* hintMeasure;
    const char* measureStart;        ///< its button
    const char* measureOnlyValve;    ///< beside it without a pupil map
    const char* measureBoth;         ///< ...with one
    const char* measureRunTitle;     ///< while it runs
    const char* measureRunHow;
    const char* measureStop;
    const char* measureResultTitle;  ///< the result
    const char* measureValve;
    const char* measurePupil;
    const char* measureEyeball;      ///< (the camera gaze was the eyeball filter's: gaze_measure::cameraWords)
    const char* measureErrorFormat;  ///< median and mean error (two %s)
    const char* measureShiftFormat;  ///< the mean offset (%s: shiftText)
    const char* measureWorstFormat;  ///< the worst place (%s place, %s degrees)
    const char* measureShareFormat;  ///< the pupils' share (%s percent each: both, one eye, held, Valve)
    const char* measureShareEyeballFormat;  ///< ...the eyeball's
    const char* measureNoPupilMap;
    const char* measureNoEyeballMap;
    const char* measureTooFew;       ///< a source with no place counted
    const char* measureNote;         ///< under the result
    const char* measureStoppedTitle;
    const char* measureStoppedFormat;///< (%s places done)
    const char* measureFailedTitle;
    const char* measureNoData;
    const char* measureNoDataEver;   ///< ...none ever came (frameeyeosc not running, or one before the check)
    const char* measureValveAllFormat;  ///< Valve on every counted sample (median, mean, places)
    const char* measureValveAllUsed;    ///< ...used as its main number: too few samples shared with the pupils
    const char* measureValveAllUsedEyeball;  ///< ...with the eyeball
    const char* measureAgain;
    const char* measureClose;
    const char* measureLegendDot;    ///< the picture's legend: the dots
    const char* measureLeftFormat;   ///< shiftText's parts
    const char* measureRightFormat;
    const char* measureUpFormat;
    const char* measureDownFormat;
    const char* measureAnd;
    const char* measureNoShift;
    const char* measurePlaceLeft;    ///< positionText's parts
    const char* measurePlaceRight;
    const char* measurePlaceUp;
    const char* measurePlaceDown;
    const char* measurePlaceAnd;
    const char* measurePlaceCenter;
    const char* measureBriefValve;   ///< the record list's line
    const char* measureBriefPupil;
    const char* measureBriefEyeball;
    const char* measureBriefGuarded;  ///< the guarded gaze (frameeyeosc's gaze_guard), only while it was there
    const char* measureBriefAnd;
    const char* measureSourcesFormat;  ///< the result's line with the three sources on the same dots (each "2.1°" or
                                       ///< "—"): Valve, the eyeball, the pupil position (the "Gaze source" cards')
    const char* kindMeasure;
    const char* measureOrderForward;  ///< the check's result: which way it went through the places
    const char* measureOrderReverse;         ///< the record's kind
    const char* measureNeedsRunning; ///< the gaze error check's row without frameeyeosc running (its hint)
    const char* slipStart;           ///< the headset slip test's button (slip_check.h), beside the gaze error check's
    const char* slipRunVideo;        ///< its run screen: the eye video is recorded too
    const char* slipStill;           ///< the steps' lines (under the dot and on the panel)
    const char* slipPushFormat;      ///< (%s: slipDirUp...)
    const char* slipDirUp;
    const char* slipDirDown;
    const char* slipDirLeft;
    const char* slipDirRight;
    const char* slipRelease;         ///< ...let go and push it back
    const char* slipReseat;          ///< ...re-seat it where it usually sits
    const char* slipWiden;
    const char* slipNormal;
    const char* slipSquint;
    const char* slipLook;
    const char* slipStepFormat;      ///< the run screen: which step (%s of %s)
    const char* slipRunHow;          ///< ...under it
    const char* slipResultTitle;
    const char* slipPushedUp;        ///< the result's rows
    const char* slipPushedDown;
    const char* slipPushedLeft;
    const char* slipPushedRight;
    const char* slipSummary;         ///< over the mean moves
    const char* slipTooFew;          ///< a cell without enough samples
    const char* slipVideoOnFormat;   ///< the eye video: recorded (%s its folder)...
    const char* slipVideoOn;         ///< ...recorded, the folder not known
    const char* slipVideoOff;        ///< ...not (the eye cameras weren't idle)
    const char* slipVideoRefused;    ///< ...eyecam-rec didn't start it
    const char* slipNote;            ///< under the result
    const char* slipStoppedFormat;   ///< (%s steps done, %s steps)
    const char* kindSlip;            ///< the record's kind
    const char* reseatStart;         ///< the headset re-seat test's button (reseat_check.h), beside the slip test's
    const char* reseatOff;           ///< its re-seat step's line: take the headset off and put it back on
    const char* reseatBack;          ///< ...once the wearer's time is up and the eyes aren't back yet
    const char* reseatRoundFormat;   ///< its run screen: which re-seat (%s of %s)
    const char* reseatRunHow;        ///< ...how it goes
    const char* reseatResultTitle;   ///< its result
    const char* reseatSummary;       ///< ...what the large numbers are
    const char* reseatRoundLabel;    ///< ...the rounds' column
    const char* reseatRoundNumberFormat;  ///< ...a round (%s)
    const char* reseatSpread;        ///< ...how much the gaze moved from one re-seat to the next (its label)
    const char* reseatNote;          ///< under the result
    const char* reseatStoppedFormat; ///< (%s re-seats done, %s re-seats)
    const char* reseatTimedOutFormat;  ///< the eyes didn't come back after a re-seat (%s: seconds waited)
    const char* kindReseat;          ///< the record's kind
    const char* guestSettle;          ///< its first step's line: worn, looking ahead
    const char* guestRest;            ///< a break between blocks
    const char* guestLidsHow;         ///< the break before the eyelid block: narrowing vs half-closing
    const char* guestSquint;          ///< narrow the eyes on the dot (the lower lids up, as in bright light)
    const char* guestHalf;            ///< half-close them (the upper lids down, relaxed, as if sleepy)
    const char* guestReopen;          ///< open them again
    const char* guestBlink;           ///< blink three times
    const char* guestRow;             ///< the guest eye test's row on Debug tools and its sheet's title (guest_test.h)
    const char* guestStart;               ///< ...its button beside Eye recording's "Start recording"
    const char* guestRowCountFormat;  ///< ...with sessions kept (%d sessions, %s their size)
    const char* guestSessions;        ///< ...and the list
    const char* guestAbout;           ///< under the sheet's title
    const char* guestReseatToggle;    ///< ...the re-seat round
    const char* guestPlanFormat;      ///< ...what happens (%s minutes)
    const char* guestHoldNote;        ///< ...what the hand-over does
    const char* guestIpdHint;         ///< ...measuring the guest's IPD first ("Measure IPD" on the Eye fit tab)
    const char* guestSpaceFormat;     ///< ...the free space (%s free, %s the eye video at most)
    const char* guestNoSpaceFormat;   ///< ...not enough (%s needed)
    const char* guestNeedsData;       ///< ...frameeyeosc not running or no eye data
    const char* guestNoVideo;         ///< ...the eye cameras not idle
    const char* guestHandOver;        ///< ...its main button
    const char* guestConsentLead;     ///< the consent (the guest reads it)
    const char* guestWhatTitle;       ///< ...what
    const char* guestWhat;
    const char* guestWhereTitle;      ///< ...where
    const char* guestWhere;
    const char* guestUseTitle;        ///< ...how it is used
    const char* guestUse;
    const char* guestStopTitle;       ///< ...stopping it
    const char* guestStopText;
    const char* guestMinorTitle;      ///< ...minors
    const char* guestMinor;
    const char* guestAgree;           ///< ...agree
    const char* guestDecline;         ///< ...decline
    const char* guestWaitHold;        ///< ...while frameeyeosc hasn't said it holds the owner's learning
    const char* guestNoHold;          ///< ...frameeyeosc can't hold it (an older one)
    const char* guestStepFormat;      ///< the run: the step (%s of %s)
    const char* guestRunHow;          ///< ...how it goes
    const char* guestDoneTitle;       ///< the result: ran to its end
    const char* guestStoppedTitle;    ///< ...stopped
    const char* guestFailedTitle;     ///< ...failed
    const char* guestNoData;          ///< ...why: no samples
    const char* guestHandBack;        ///< ...hand the headset back
    const char* guestSeenTitle;       ///< ...how often the cameras found each pupil
    const char* guestLookOpen;        ///< ...the rows
    const char* guestLookSquint;
    const char* guestLookHalf;
    const char* guestLookBlink;
    const char* guestLeft;            ///< ...the columns
    const char* guestRight;
    const char* guestValveOpen;       ///< ...Valve read both eyes open enough
    const char* guestErrorTitle;      ///< ...off the dots in the held-out rounds
    const char* guestOwnerMaps;       ///< ...after the camera source's name
    const char* guestOwnerSameFormat; ///< ...the owner's files the same (%s files)
    const char* guestOwnerChangedFormat; ///< ...changed (%s their names)
    const char* guestHoldMissing;     ///< ...frameeyeosc never held the learning
    const char* guestFolderFormat;    ///< ...where (%s)
    const char* guestVideoMoved;      ///< ...the eye video
    const char* guestVideoPending;
    const char* guestVideoNoneFormat;
    const char* guestErrorFormat;     ///< ...a file couldn't be written
    const char* guestListTitle;       ///< the list
    const char* guestListEmpty;
    const char* guestListNote;        ///< ...under it
    const char* guestResultDone;      ///< ...a session's result
    const char* guestResultStopped;
    const char* guestResultFailed;
    const char* guestResultRunning;   ///< ...a session the panel didn't finish
    const char* guestNoVideoShort;    ///< ...without its video
    const char* guestDelete;          ///< ...its delete button
    const char* guestDeleteConfirmFormat; ///< ...asked first (%s the label)
    const char* guestDeleteYes;
    const char* guestDeleteNo;
    const char* guestDeletedFormat;   ///< ...done (%s the label)
    const char* guestDeleteFailedFormat; ///< ...failed (%s why)
    const char* guestVideoLeftShort;  ///< ...a session whose eye video is still in eyecam-rec's folder
    const char* guestRelearnHint;     ///< the result: the owner may relearn the eye cameras once wearing it again
    const char* guestHeldLine;        ///< the left column while the guest test holds the owner's learning
    const char* guestHeldRefusedRunning; ///< ...a press refused meanwhile (guest_test::allowedWhileHeld)
    const char* guestReleaseTitle;    ///< ...after it, until the headset has been off for 5 s: a card's title
    const char* guestReleaseWait;     ///< ...what is held until when
    const char* guestReleaseAsk;      ///< ...its press: the owner wears it
    const char* guestHeldRefused;     ///< ...a press refused then
    const char* guestReleaseConfirmTitle;  ///< ...confirming: owner only
    const char* guestReleaseCancel;   ///< ...not after all
    const char* guestReleaseConfirm;  ///< ...end the hold
    const char* guestReleasing;       ///< ...confirmed, frameeyeosc not there yet
    const char* guestChangedShort;    ///< the list: the owner's files changed (at the end or once the hold was over)
    const char* rowUpdateCheck;
    const char* hintUpdateCheck;
    const char* updateUpToDateFormat;   ///< "Up to date (%s)"
    const char* updateChecking;
    const char* updateAvailableFormat;  ///< "Version %s is available"
    const char* updateButton;
    const char* updateManual;           ///< the release can't be installed from the panel
    const char* updateConfirmFormat;    ///< "Update to %s?"
    const char* updateConfirmHint;
    const char* updateConfirmYes;
    const char* updateConfirmNo;
    const char* updateInstallingFormat; ///< "Updating: %s" (a step below)
    const char* updateInstalledFormat;  ///< "%s is installed. Reopen to use it"
    const char* updateInstallFailed;    ///< followed by the reason
    const char* updateCheckFailed;      ///< followed by the reason
    const char* updateCheckNow;
    const char* updateRetry;
    const char* updateDismiss;
    const char* updateLogHint;
    // Test versions (frame-updater's beta channel; strings.md's "テスト版" section)
    const char* rowUpdateBeta;              ///< "Get test versions" (panel.json's update_beta)
    const char* hintUpdateBeta;             ///< under it
    const char* rowOutputPrompt;            ///< "Ask when changing output" (panel.json's output_prompt)
    const char* hintOutputPrompt;           ///< under it
    const char* hintUpdateBetaKeep;         ///< under it instead, while it is off and a test version runs
    const char* updateTestAvailable;        ///< a small badge beside it: off, and a newer test version exists
    const char* updateAvailableTestFormat;  ///< Available, the new version a test version: "Test version %s is available"
    const char* updateUsingTestFormat;      ///< UpToDate on a test version, instead of "Up to date": "Using test version %s"
    // Going back from a test version to the older regular one (Available with backToStable, frame-update 0.5.0)
    const char* updateBackFormat;           ///< instead of "Version %s is available": "You can go back to the regular version %s"
    const char* updateBackButton;           ///< its button: "Go back"
    const char* updateBackManual;           ///< instead of the button when it can't be installed from the panel
    const char* updateBackConfirmFormat;    ///< the prompt's question: "Go back to the regular version %s?"
    const char* updateBackConfirmHint;      ///< under it
    const char* updateBackConfirmYes;       ///< its yes button
    // Install steps (UpdateStatus::step)
    const char* stepStart;
    const char* stepDownload;
    const char* stepVerify;
    const char* stepExtract;
    const char* stepInstall;
    // Why a check or an install failed (UpdateStatus::error)
    const char* reasonNetwork;
    const char* reasonRateLimited;
    const char* reasonNotFound;
    const char* reasonBadResponse;
    const char* reasonBadVersion;
    const char* reasonBadUrl;
    const char* reasonMissingTool;
    const char* reasonNoChecksums;
    const char* reasonNoAsset;
    const char* reasonChecksumMismatch;
    const char* reasonUnsafeArchive;
    const char* reasonNoInstaller;
    const char* reasonInstallFailed;
    const char* reasonBadArgs;
    const char* reasonBusy;
    const char* reasonNotNewer;
    const char* reasonDetachFailed;
    const char* reasonInterrupted;
    const char* reasonIo;
    const char* reasonUpdater;          ///< usage, script-failed, spawn-failed
    const char* reasonOther;            ///< any other code

    // The Output tab's sub-tabs, and "Other apps": up to three more destinations (extra_outputs) and lan_only
    const char* outputPageMain;      ///< the sub-tab with the main destination (the rows from before)
    const char* outputPageApps;      ///< the sub-tab with the other apps
    const char* extrasTitle;         ///< the list's title
    const char* extrasSub;           ///< ...and what it is, under it
    const char* extrasSend;          ///< a row's switch: send
    const char* extrasStop;          ///< ...stop
    const char* extrasEdit;          ///< a row's "Change"
    const char* extrasAddFormat;     ///< "+ Add a destination (%d left)"
    const char* extrasFull;          ///< three already: how to add another
    const char* extrasMoreFormat;    ///< more entries than are used ("%d more in config.json")
    const char* extrasOldCore;       ///< the running frameeyeosc is older: it can't send to other apps
    const char* extrasNotList;       ///< config.json's extra_outputs isn't a list
    const char* rowLanOnly;          ///< lan_only's row
    const char* hintLanOnly;         ///< ...under its title
    const char* lanOnlyOnHint;       ///< ...under the switch while on
    const char* lanOnlyOffHint;      ///< ...while off (a warning)
    const char* extrasAddTitle;      ///< the flow's title, adding
    const char* extrasEditTitle;     ///< ...changing
    const char* extrasStepFormat;    ///< step 1's line under the title
    const char* extrasStepHost;      ///< step 2's
    const char* extrasStepPort;      ///< step 3's
    const char* extrasStepOfFormat;  ///< "%d / 3"
    const char* formatFeo1Title;     ///< the feo1 card
    const char* formatFeo1Desc;
    const char* formatFeo1Lines[2];
    const char* formatOscTitle;      ///< the osc card
    const char* formatOscDesc;
    const char* formatOscLines[2];
    const char* formatHint;          ///< how to tell which one, under the cards
    const char* extrasCancel;
    const char* extrasNext;
    const char* extrasBack;
    const char* extrasAddSave;       ///< step 3's button, adding
    const char* extrasEditSave;      ///< ...changing
    const char* extrasSaveAndSend;   ///< ...changing one that is stopped (saving turns it on)
    const char* extrasDelete;        ///< "Delete this destination" (changing only)
    const char* extrasDeleteFormat;  ///< its confirmation ("Delete %s? ...")
    const char* extrasDeleteNo;
    const char* extrasDeleteYes;
    const char* extrasRowDelete;     ///< a row's own "Delete" in the list, next to "Change"
    const char* extrasRowDeleteFormat;  ///< ...the row turned into its confirmation ("Delete "%s"? ...")
    const char* extrasRowDeleteNo;   ///< ...its "Cancel" (its "Delete" is extrasDeleteYes)
    const char* hostMain;            ///< step 2's choices, and the line under them
    const char* hostMainSub;
    const char* hostAuto;
    const char* hostAutoSub;
    const char* hostMainShort;       ///< "main" in a row of the list ("main PC")
    const char* hostFrame;
    const char* hostFrameSub;
    const char* hostIp;
    const char* hostIpSub;
    const char* hostKeepFormat;      ///< a host the keypad can't type, kept as written ("As is: %s")
    const char* hostKeepSub;
    const char* hostUnknown;         ///< where "main" / "auto" goes while it isn't known yet
    const char* ipEmpty;             ///< the typed address: nothing yet
    const char* ipTyping;            ///< ...not an address yet
    const char* ipLan;
    const char* ipVpn;
    const char* ipPublic;            ///< outside the home network, allowed (lan_only off)
    const char* ipPublicBlocked;     ///< ...refused (lan_only on)
    const char* ipBroadcast;
    const char* ipMulticast;
    const char* ipUnspecified;
    const char* portNoteFeo1;        ///< step 3's port row
    const char* portNoteOsc;
    const char* rowSummary;
    const char* hintSummary;
    const char* clashMain;           ///< the same address and port as the main destination
    const char* clashPupils;         ///< ...as the pupils (LiveLink)
    const char* clashDuplicateFormat;  ///< ...as another entry ("Same as %s")
    const char* extrasChanged;       ///< config.json changed under the flow: nothing written
    const char* tagVpn;              ///< the tags after an address
    const char* tagPublic;
    const char* pupilsLine;          ///< the left column's line for the pupils straight to VRChat
    // Why a destination sends nothing (status.json's refused / last_error; other words are shown as they are)
    const char* reasonSameAsMain;
    const char* reasonSameAsPupils;
    const char* reasonDuplicate;
    const char* reasonPublicAddress;
    const char* reasonBroadcast;
    const char* reasonMulticast;
    const char* reasonNotAddress;
    const char* reasonNoSteamLink;
    const char* reasonResolveFormat;     ///< "could not resolve: %s"
    const char* reasonCantSendFormat;    ///< "can't send yet: %s"
    const char* reasonSendFailedFormat;  ///< "sending failed: %s"
    const char* reasonNewerEntry;        ///< an entry a newer frameeyeosc wrote
    const char* reasonBadEntry;          ///< an entry written wrong
    const char* reasonOverLimit;         ///< after the first three
};

/**
 * The text table of a language.
 * @param language the language
 * @return the table (valid for the whole program)
 */
const UiText& uiText(Language language);

/**
 * The text of an install step.
 * @param t the text table
 * @param step UpdateStatus::step ("download" and so on)
 * @return the text
 */
const char* updateStepText(const UiText& t, const std::string& step);

/**
 * The text of an update error code.
 * @param t the text table
 * @param code UpdateStatus::error ("network" and so on); unknown codes get a general text
 * @return the text
 */
const char* updateReasonText(const UiText& t, const std::string& code);

/**
 * The language name written in config.json.
 * @param language the language
 * @return "ja" / "en"
 */
const char* languageCode(Language language);

/**
 * Read a language name from config.json.
 * @param code "ja" / "en"
 * @param language where to write it
 * @return true if the name is known
 */
bool parseLanguage(const std::string& code, Language& language);

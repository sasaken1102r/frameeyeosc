// The eye capture tab's logic: reading eyecam-rec's status.json, when the tab and the full-view overlay show (and how
// it fades), the light warning before a start, the calibrations (and the note asking for one), the step texts, and
// its control socket.
#include "eyecam.h"

#include "file_io.h"
#include "json.h"

#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include <algorithm>
#include <cerrno>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <limits>
#include <sstream>

namespace eyecam {

namespace {

constexpr double kNaN = std::numeric_limits<double>::quiet_NaN();
/** A reply longer than this is not a reply. */
constexpr size_t kMaxReply = 1024;

/**
 * A number member, or a fallback.
 * @param object the object
 * @param name the key
 * @param fallback the value if missing or not a number
 * @return the number
 */
double readNumber(const JsonValue& object, const char* name, double fallback) {
    const JsonValue* value = object.get(name);
    return value != nullptr && value->isNumber() ? value->number : fallback;
}

/**
 * A whole number member, or a fallback.
 * @param object the object
 * @param name the key
 * @param fallback the value if missing, not a number or out of range
 * @return the number
 */
int readInt(const JsonValue& object, const char* name, int fallback) {
    const double value = readNumber(object, name, kNaN);
    if (!std::isfinite(value) || value < -1e6 || value > 1e6) return fallback;
    return static_cast<int>(std::lround(value));
}

/**
 * A string member, or "".
 * @param object the object
 * @param name the key
 * @return the text
 */
std::string readText(const JsonValue& object, const char* name) {
    const JsonValue* value = object.get(name);
    // (drawn as it is: never anything cairo can't take)
    return value != nullptr && value->isString() ? validUtf8(value->text) : std::string();
}

}  // namespace

std::string defaultDir() {
    const char* runtime = std::getenv("XDG_RUNTIME_DIR");
    const std::string base = runtime != nullptr && runtime[0] != '\0' ? std::string(runtime)
                                                                      : "/run/user/" + std::to_string(::getuid());
    return base + "/eyecam";
}

State parseState(const std::string& text) {
    if (text.empty()) return State::Missing;
    if (text == "waiting_fds") return State::WaitingFds;
    if (text == "idle") return State::Idle;
    if (text == "searching") return State::Searching;
    if (text == "recording") return State::Recording;
    if (text == "calibrating") return State::Calibrating;
    if (text == "error") return State::Error;
    if (text == "stopped") return State::Stopped;
    return State::Unknown;
}

Step parseStep(const std::string& label) {
    static const struct {
        const char* label;
        Step step;
    } kSteps[] = {
        {"lead_in", Step::LeadIn}, {"normal", Step::Normal}, {"widen", Step::Widen},       {"close", Step::Close},
        {"squint", Step::Squint}, {"look_up", Step::LookUp},   {"look_down", Step::LookDown},
        {"look_left", Step::LookLeft}, {"look_right", Step::LookRight},
        {"bright", Step::Bright}, {"dark", Step::Dark},         {"end", Step::End},
    };
    for (const auto& item : kSteps) {
        if (label == item.label) return item.step;
    }
    return Step::Unknown;
}

Status parseStatus(const std::string& text, double mtime) {
    Status status;
    status.mtime = mtime;
    status.fpsL = status.fpsR = kNaN;
    status.pupil[0] = status.pupil[1] = kNaN;
    status.camFps[0] = status.camFps[1] = kNaN;
    status.stepRemainingS = status.elapsedS = status.totalS = status.liveMs = status.warmupRemainingS = kNaN;
    status.widenSensitivity = kNaN;
    JsonValue root;
    if (!parseJson(text, root, status.readError)) return status;
    if (!root.isObject()) {
        status.readError = "status.json is not an object";
        return status;
    }
    status.present = true;
    status.stateText = readText(root, "state");
    status.state = parseState(status.stateText);
    // A file without a state is still the recorder's: shown as an unknown state, not as no recorder
    if (status.state == State::Missing) status.state = State::Unknown;
    status.message = readText(root, "message");
    status.messageEn = readText(root, "message_en");
    status.autoGrab = readText(root, "auto_grab");
    status.source = readText(root, "source");
    status.sourceSetting = readText(root, "source_setting");
    status.grabState = readText(root, "grab_state");
    const JsonValue* outdated = root.get("grab_outdated");
    status.grabOutdated = outdated != nullptr && outdated->isBool() && outdated->boolean;
    const JsonValue* locked = root.get("locked");
    status.locked = locked != nullptr && locked->isBool() && locked->boolean;
    status.fpsL = readNumber(root, "fps_l", kNaN);
    status.fpsR = readNumber(root, "fps_r", kNaN);
    status.stepIndex = readInt(root, "step_index", -1);
    status.stepCount = readInt(root, "step_count", -1);
    status.stepLabel = readText(root, "step_label");
    status.stepRemainingS = readNumber(root, "step_remaining_s", kNaN);
    status.elapsedS = readNumber(root, "elapsed_s", kNaN);
    status.totalS = readNumber(root, "total_s", kNaN);
    status.sessionDir = readText(root, "session_dir");
    status.protocol = readText(root, "protocol");
    const JsonValue* aborted = root.get("last_session_aborted");
    status.lastSessionAborted = aborted != nullptr && aborted->isBool() && aborted->boolean;
    const JsonValue* offCount = root.get("headset_off_count");
    const JsonValue* started = root.get("started_unix");
    status.hasHeadsetOff = offCount != nullptr && offCount->isNumber() && started != nullptr && started->isNumber() &&
                           offCount->number >= 0;
    status.headsetOffCount = status.hasHeadsetOff ? static_cast<long long>(offCount->number) : 0;
    status.startedUnix = status.hasHeadsetOff ? started->number : 0.0;
    const JsonValue* waiting = root.get("waiting_for_eyes");
    status.hasWaitingForEyes = waiting != nullptr && waiting->isBool();
    status.waitingForEyes = status.hasWaitingForEyes && waiting->boolean;
    // Bits beyond the two known ones are kept, but only the two are used
    status.calibState = std::max(0, readInt(root, "calib_state", 0));
    const JsonValue* recalib = root.get("recalib_suggested");
    status.recalibSuggested = recalib != nullptr && recalib->isBool() && recalib->boolean;
    const JsonValue* live = root.get("live");
    status.live = live != nullptr && live->isBool() && live->boolean;
    status.liveMs = readNumber(root, "live_ms", kNaN);
    // The eye preview's pictures (missing on an older eyecam-rec, which can't make them)
    const JsonValue* preview = root.get("preview");
    status.hasPreview = preview != nullptr && preview->isBool();
    status.preview = status.hasPreview && preview->boolean;
    // The relaxed eyes learned by itself (missing on an older eyecam-rec, which needs a calibration each wear)
    const JsonValue* baseline = root.get("baseline");
    status.hasBaseline = baseline != nullptr && baseline->isString();
    status.baseline = readText(root, "baseline");
    status.warmupRemainingS = readNumber(root, "warmup_remaining_s", kNaN);
    const JsonValue* saved = root.get("calib_saved");
    status.hasCalibSaved = saved != nullptr && saved->isBool();
    status.calibSaved = status.hasCalibSaved && saved->boolean;
    // The widening sensitivity (missing on an older eyecam-rec: no slider)
    status.widenSensitivity = readNumber(root, "widen_sensitivity", kNaN);
    status.hasWidenSensitivity = std::isfinite(status.widenSensitivity);
    // The eyelid veto (missing on an older eyecam-rec: no switch)
    const JsonValue* veto = root.get("lid_veto");
    const JsonValue* vetoOn = veto != nullptr && veto->isObject() ? veto->get("on") : nullptr;
    status.hasLidVeto = vetoOn != nullptr && vetoOn->isBool();
    status.lidVeto = status.hasLidVeto && vetoOn->boolean;
    // The setup (missing on an older eyecam-rec: see setupComplete and toolInstalled)
    const JsonValue* buffers = root.get("has_buffers");
    status.hasBuffers = buffers != nullptr && buffers->isBool() && buffers->boolean;
    const JsonValue* setup = root.get("setup_done");
    status.hasSetupDone = setup != nullptr && setup->isBool();
    status.setupDone = status.hasSetupDone && setup->boolean;
    status.lastCalibWiden = readText(root, "last_calib_widen");
    status.calibFailedEye = readText(root, "calib_failed_eye");
    // The eyes of the last user calibration on the standard look-down correction, [left, right] (missing on an older
    // eyecam-rec: its message says it)
    // ...and those on the previous user calibration's look-down correction ("user_look_down_previous", missing on an
    // eyecam-rec before it, which never kept it)
    const auto readEyes = [&](const char* key, bool& has, int& bits) {
        const JsonValue* eyes = root.get(key);
        if (eyes == nullptr || !eyes->isArray() || eyes->items.size() != 2) return;
        has = true;
        for (int eye = 0; eye < 2; ++eye) {
            const JsonValue& value = eyes->items[eye];
            if (value.isBool() && value.boolean) bits |= eye == 0 ? kLeftEyeBit : kRightEyeBit;
        }
    };
    readEyes("user_look_down_default", status.hasUserLookDownDefault, status.userLookDownDefault);
    readEyes("user_look_down_previous", status.hasUserLookDownPrevious, status.userLookDownPrevious);
    // ...and those on the standard or the previous squint (missing on an eyecam-rec before them, which failed instead)
    readEyes("user_squint_default", status.hasUserSquintDefault, status.userSquintDefault);
    readEyes("user_squint_previous", status.hasUserSquintPrevious, status.userSquintPrevious);
    // The pupils (missing on an older eyecam-rec: "locked" alone says whether the eyes are seen)
    status.hasPupil = root.get("pupil_l") != nullptr || root.get("pupil_r") != nullptr;
    const char* const pupilKeys[2] = {"pupil_l", "pupil_r"};
    for (int eye = 0; eye < 2; ++eye) {
        const double share = readNumber(root, pupilKeys[eye], kNaN);
        status.pupil[eye] = std::isfinite(share) ? std::clamp(share, 0.0, 1.0) : kNaN;
    }
    // The cameras' frame rate, [left, right] (missing on an older eyecam-rec; null while not locked)
    if (const JsonValue* rate = root.get("cam_fps"); rate != nullptr && rate->isArray() && rate->items.size() == 2) {
        status.hasCamFps = true;
        for (int eye = 0; eye < 2; ++eye) {
            const JsonValue& value = rate->items[eye];
            status.camFps[eye] = value.isNumber() && std::isfinite(value.number) && value.number > 0 ? value.number : kNaN;
        }
    }
    // Why the video isn't found (missing on an older eyecam-rec: no line for it)
    status.prox = readNumber(root, "prox", kNaN);
    const JsonValue* search = root.get("search");
    status.hasSearch = search != nullptr && search->isString();
    status.search = readText(root, "search");
    // For the diagnostics page (missing on an older eyecam-rec: shown as unknown)
    status.proxMin = readNumber(root, "prox_min", kNaN);
    status.searchDetail.known = root.get("search_detail") != nullptr;
    status.lastCalib.known = root.get("last_calib") != nullptr;
    if (const JsonValue* look = root.get("search_detail"); look != nullptr && look->isObject()) {
        SearchDetail& d = status.searchDetail;
        d.present = true;
        d.candidates = std::max(0, readInt(*look, "candidates", 0));
        d.refreshHz = readNumber(*look, "refresh_hz", kNaN);
        d.slots = std::max(0, readInt(*look, "slots", 0));
        const JsonValue* both = look->get("both_eyes");
        d.bothEyes = both != nullptr && both->isBool() && both->boolean;
        d.stoppedAt = readText(*look, "stopped_at");
        d.changedBlocks = readInt(*look, "changed_blocks", -1);
    }
    if (const JsonValue* calib = root.get("last_calib"); calib != nullptr && calib->isObject()) {
        LastCalib& c = status.lastCalib;
        c.present = true;
        c.time = readText(*calib, "time");
        const JsonValue* ok = calib->get("ok");
        c.ok = ok != nullptr && ok->isBool() && ok->boolean;
        c.failedEye = readText(*calib, "failed_eye");
        c.message = readText(*calib, "message");
        c.messageEn = readText(*calib, "message_en");
        // [left, right] pairs (null = NaN)
        const auto pair = [&](const char* name, double* out) {
            const JsonValue* value = calib->get(name);
            for (int eye = 0; eye < 2; ++eye) {
                const bool there = value != nullptr && value->isArray() && value->items.size() == 2 &&
                                   value->items[eye].isNumber();
                out[eye] = there ? value->items[eye].number : kNaN;
            }
        };
        pair("pupil_frames", c.pupilFrames);
        pair("normal_frames", c.normalFrames);
        pair("pupil_x", c.pupilX);
        pair("pupil_y", c.pupilY);
        const JsonValue* window = calib->get("window");
        for (int eye = 0; eye < 2; ++eye) {
            const JsonValue* edges = window != nullptr && window->isArray() && window->items.size() == 2
                                         ? &window->items[eye]
                                         : nullptr;
            for (int side = 0; side < 2; ++side) {
                const bool there = edges != nullptr && edges->isArray() && edges->items.size() == 2 &&
                                   edges->items[side].isNumber();
                c.window[eye][side] = there ? edges->items[side].number : kNaN;
            }
        }
    }
    status.lastError = readText(root, "last_error");
    status.lastErrorEn = readText(root, "last_error_en");
    status.lastErrorUnix = readNumber(root, "last_error_unix", 0.0);
    // The drift log (missing on an older eyecam-rec: the eye log doesn't ask for it)
    if (const JsonValue* drift = root.get("driftlog"); drift != nullptr && drift->isObject()) {
        status.hasDriftlog = true;
        const JsonValue* on = drift->get("on");
        status.driftlogOn = on != nullptr && on->isBool() && on->boolean;
        status.driftlogPath = readText(*drift, "path");
    }
    // What its data folder keeps (missing on an older eyecam-rec: "Saved data" shows no counts for it)
    if (const JsonValue* stored = root.get("stored"); stored != nullptr && stored->isObject()) {
        Stored& d = status.stored;
        d.present = true;
        d.scannedUnix = readNumber(*stored, "scanned_unix", 0.0);
        const auto usage = [&](const char* name, long long& count, long long& bytes) {
            const JsonValue* u = stored->get(name);
            count = u != nullptr && u->isObject() ? static_cast<long long>(readNumber(*u, "count", 0.0)) : 0;
            bytes = u != nullptr && u->isObject() ? static_cast<long long>(readNumber(*u, "bytes", 0.0)) : 0;
        };
        usage("rec", d.recCount, d.recBytes);
        usage("calib_images", d.calibCount, d.calibBytes);
        d.deleting = readText(*stored, "deleting");
        if (const JsonValue* deleted = stored->get("deleted"); deleted != nullptr && deleted->isObject()) {
            d.hasDeleted = true;
            d.deletedKind = readText(*deleted, "kind");
            d.deletedCount = static_cast<long long>(readNumber(*deleted, "count", 0.0));
            d.deletedBytes = static_cast<long long>(readNumber(*deleted, "bytes", 0.0));
            d.deletedError = readText(*deleted, "error");
            d.deletedUnix = readNumber(*deleted, "unix", 0.0);
        }
    }
    return status;
}

Status readStatus(const std::string& dir) {
    const std::string path = dir + "/status.json";
    // The file is replaced by a rename, so the open file and its time are one version of it: the time is taken from
    // the opened file (fstat), not the path, which may already be the next version
    std::FILE* file = std::fopen(path.c_str(), "rb");
    if (file == nullptr) {
        Status status = parseStatus("", 0.0);
        status.readError = "no status file";
        return status;
    }
    struct stat info {};
    double mtime = 0.0;
    if (::fstat(::fileno(file), &info) == 0) mtime = info.st_mtim.tv_sec + info.st_mtim.tv_nsec / 1e9;
    // At most kMaxStatusBytes (eyecam-rec writes one short line): a bigger file isn't eyecam-rec's
    std::string text;
    const bool read = file_io::read(file, text, kMaxStatusBytes);
    const bool tooLarge = !read && errno == EFBIG;
    std::fclose(file);
    if (!read) {
        Status status = parseStatus("", mtime);
        status.readError = tooLarge ? "status.json is too large" : "can't read status.json";
        return status;
    }
    return parseStatus(text, mtime);
}

double age(const Status& status, double now) {
    return std::fabs(now - status.mtime);
}

bool tabVisible(const Status& status, double now) {
    return status.present && status.state != State::Stopped && status.state != State::Missing &&
           age(status, now) <= kVisibleSec;
}

Fill fillFor(const Status& status, double now) {
    if (!tabVisible(status, now) || status.state != State::Recording || age(status, now) > kOverlayStaleSec) {
        return Fill::None;
    }
    switch (parseStep(status.stepLabel)) {
        case Step::Bright: return Fill::Bright;
        case Step::Dark: return Fill::Dark;
        default: return Fill::None;
    }
}

bool hideLightAtOnce(const View& view, double now) {
    const Status& s = view.status;
    return !tabVisible(s, now) || s.state != State::Recording || age(s, now) > kOverlayStaleSec ||
           (view.busy && view.busyCommand == "stop");
}

Light stepLight(const Light& light, Fill wanted, bool hideNow, double now) {
    Light next = light;
    next.at = now;
    if (hideNow) {
        next.fill = Fill::None;
        next.alpha = 0.0;
        return next;
    }
    // Nothing up: the wanted one (if any) starts from fully clear
    if (light.fill == Fill::None) {
        next.fill = wanted;
        next.alpha = 0.0;
        return next;
    }
    const double dt = std::max(0.0, now - light.at);
    if (light.fill == wanted) {
        // A stalled loop never makes it jump: at most kMaxFadeInStepSec's worth of brightness at a time
        next.alpha = std::min(1.0, light.alpha + std::min(dt, kMaxFadeInStepSec) / kFadeInSec);
        return next;
    }
    // Not wanted any more (its step ended, or the other color is next): out first
    next.alpha = std::max(0.0, light.alpha - dt / kFadeOutSec);
    if (next.alpha <= 0.0) {
        next.fill = wanted;
        next.alpha = 0.0;
    }
    return next;
}

bool lightFading(const Light& light, Fill wanted) {
    if (light.fill != wanted) return true;
    return wanted != Fill::None && light.alpha < 1.0;
}

bool withoutLight(const Status& status) {
    return status.protocol == kNoLightProtocol;
}

std::string startCommand(StartChoice choice) {
    switch (choice) {
        case StartChoice::WithLight: return kStartCommand;
        case StartChoice::WithoutLight: return std::string(kStartCommand) + " " + kNoLightProtocol;
        case StartChoice::Cancel: break;
    }
    return std::string();
}

std::string calibCommand(Calib calib) {
    return calib == Calib::User ? kCalibUserCommand : kCalibWearCommand;
}

bool userCalibAllowed(const Status& status) {
    return (status.calibState & kCalibWearBit) != 0;
}

bool relearnAllowed(bool fresh, const Status& status, bool cameraLids, bool inUse) {
    return fresh && status.state == State::Idle && status.live && status.locked && status.hasBaseline && cameraLids &&
           inUse;
}

Run runOfCommand(const std::string& command) {
    if (command == kCalibWearCommand) return Run::CalibWear;
    if (command == kCalibUserCommand) return Run::CalibUser;
    if (command == kStartCommand || command.rfind(std::string(kStartCommand) + " ", 0) == 0) return Run::Recording;
    return Run::None;
}

Run followRun(Run last, const Status& status) {
    switch (status.state) {
        case State::Searching:
        case State::Recording: return Run::Recording;
        case State::Calibrating:
            // eyecam-rec names the calibration as its protocol; the steps say it too (after the countdown)
            if (status.protocol == kCalibUserCommand) return Run::CalibUser;
            if (status.protocol == kCalibWearCommand) return Run::CalibWear;
            switch (parseStep(status.stepLabel)) {
                case Step::Squint:
                case Step::LookUp:
                case Step::LookDown: return Run::CalibUser;
                case Step::Close:
                case Step::Normal:
                case Step::Widen: return Run::CalibWear;
                default: return isCalib(last) ? last : Run::CalibWear;
            }
        default: return last;
    }
}

bool isCalib(Run run) {
    return run == Run::CalibWear || run == Run::CalibUser;
}

bool calibrationUnderWay(const View& view) {
    return (view.visible && view.status.state == State::Calibrating) ||
           (view.busy && isCalib(runOfCommand(view.busyCommand)));
}

bool baselineWarming(const Status& status) {
    return status.hasBaseline && status.baseline == "warming";
}

bool lidsAwaitWarmup(const Status& status) {
    return status.live && baselineWarming(status) && (status.calibState & (kCalibWearBit | kCalibAutoBit)) == 0 &&
           (!status.hasSetupDone || status.setupDone);
}

const std::string& shownMessage(const Status& status, Language language) {
    return language == Language::En && !status.messageEn.empty() ? status.messageEn : status.message;
}

Tool toolState(const Status& status) {
    const std::string& grab = status.autoGrab;
    // Below the safety floor: eyecam-rec won't start it, whatever it held before
    if (grab == "too_old") return Tool::TooOld;
    bool installed = status.hasBuffers;
    switch (status.state) {
        case State::Idle:
        case State::Searching:
        case State::Recording:
        case State::Calibrating: installed = true; break;
        default: break;
    }
    // auto_grab names what eyecam-rec found; without it (an older eyecam-rec) only the buffers say so. With source
    // auto, "dsp" needs no tool and "dsp_unreachable" (dsp_service hasn't answered for a while) offers it
    if (!grab.empty() && grab != "missing" && grab != "no_cap" && grab != "dsp_unreachable" &&
        grab.rfind("unsafe", 0) != 0) {
        installed = true;
    }
    if (!installed) return Tool::Missing;
    return status.grabOutdated ? Tool::Outdated : Tool::Current;
}

bool fromDsp(const Status& status) {
    return status.autoGrab == "dsp";
}

bool toolInstalled(const Status& status) {
    const Tool tool = toolState(status);
    return tool == Tool::Outdated || tool == Tool::Current;
}

ToolNotice toolNotice(const Status& status, PasswordState password) {
    if (setupStep(status, password) != SetupStep::Done) return ToolNotice::None;
    if (status.autoGrab == "dsp_unreachable") return ToolNotice::DspUnreachable;
    switch (toolState(status)) {
        case Tool::Outdated: return ToolNotice::Outdated;
        case Tool::TooOld: return ToolNotice::TooOld;
        default: return ToolNotice::None;
    }
}

bool setupComplete(const Status& status) {
    if (status.hasSetupDone) return status.setupDone;
    // An eyecam-rec before setup_done: any baseline, or a wear calibration saved once, means it is in use already
    return (status.calibState & (kCalibWearBit | kCalibAutoBit)) != 0 || status.calibSaved;
}

SetupStep setupStep(const Status& status, PasswordState password) {
    const Tool tool = toolState(status);
    // Set up needs the tool there (without it the cameras stop at the next SteamVR start); an outdated or too old one
    // is asked for on the usual page instead, and so is the tool while dsp_service doesn't answer (the setup was done
    // without it: it isn't undone). An eyecam-rec without auto_grab can't tell (eyecam-grab was always run by hand), so
    // there being set up is enough
    if (setupComplete(status) &&
        (tool != Tool::Missing || status.autoGrab.empty() || status.autoGrab == "dsp_unreachable")) {
        return SetupStep::Done;
    }
    // The checklist's (2) is met only by a current tool
    if (tool == Tool::Current) return SetupStep::Learn;
    return password == PasswordState::NotSet ? SetupStep::Password : SetupStep::Tool;
}

bool setUp(const View& view) {
    return view.visible && setupStep(view.status, view.password) == SetupStep::Done;
}

bool inUse(const View& view, bool cameraLids) {
    return cameraLids && setUp(view);
}

bool userCalibWanted(const View& view, bool cameraLids) {
    return inUse(view, cameraLids) && (view.status.calibState & kCalibUserBit) == 0;
}

bool askUserCalib(bool before, bool after, const View& view) {
    return !before && after && userCalibWanted(view, true);
}

bool recenterAwaitsWarmup(const View& view, bool cameraLids) {
    return inUse(view, cameraLids) && lidsAwaitWarmup(view.status);
}

bool introShown(const View& view, bool begun) {
    if (begun || !view.visible || setupComplete(view.status)) return false;
    const SetupScreen screen = setupScreen(view);
    return screen == SetupScreen::Pass || screen == SetupScreen::Check;
}

std::vector<std::string> calibChips(const Status& status, Calib calib) {
    const bool user = calib == Calib::User;
    const size_t count = user ? std::size(kCalibUserSteps) : std::size(kCalibWearSteps);
    // The count with the countdown before them; another protocol gets no chips
    if (status.stepCount != static_cast<int>(count) + 1) return {};
    const char* const* steps = user ? kCalibUserSteps : kCalibWearSteps;
    return std::vector<std::string>(steps, steps + count);
}

Calib calibOf(Run run) {
    return run == Run::CalibUser ? Calib::User : Calib::Wear;
}

std::string libDir() {
    const char* home = std::getenv("HOME");
    return std::string(home != nullptr ? home : "") + "/.local/lib/eyecam";
}

std::vector<std::string> parseProtocol(const std::string& text) {
    std::vector<std::string> labels;
    std::istringstream lines(text);
    std::string line;
    while (std::getline(lines, line)) {
        std::istringstream words(line.substr(0, line.find('#')));
        std::string seconds;
        if (!(words >> seconds)) continue;
        // A number above 0, the whole word
        char* end = nullptr;
        const double value = std::strtod(seconds.c_str(), &end);
        if (end == seconds.c_str() || *end != '\0' || !std::isfinite(value) || value <= 0) return {};
        std::string label;
        for (std::string word; words >> word;) label += (label.empty() ? "" : "_") + word;
        if (label.empty()) return {};
        // (drawn on a chip as it is when it isn't one of eyecam's)
        labels.push_back(validUtf8(label));
    }
    return labels;
}

void followProtocol(View& view, const std::string& dir) {
    const Status& s = view.status;
    if (s.state != State::Searching && s.state != State::Recording) {
        view.protocol = Protocol();
        return;
    }
    if (s.protocol.empty() || s.protocol == view.protocol.name) return;
    view.protocol = Protocol();
    view.protocol.name = s.protocol;
    // eyecam-rec takes only a plain word as a protocol's name; anything else names no file of its
    const bool plain = s.protocol.size() <= 64 && std::all_of(s.protocol.begin(), s.protocol.end(), [](char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_';
    });
    if (!plain) return;
    std::string text;
    if (!file_io::read(dir + "/protocol_" + s.protocol + ".txt", text, kMaxProtocolBytes)) return;
    view.protocol.steps = parseProtocol(text);
}

StepChips recordingChips(const View& view) {
    const Status& s = view.status;
    const std::vector<std::string>& steps = view.protocol.steps;
    if (s.state != State::Recording || view.protocol.name != s.protocol || steps.empty() ||
        static_cast<int>(steps.size()) != s.stepCount) {
        return {};
    }
    // The countdown first, as eyecam's protocols have it, is no chip
    const int skip = parseStep(steps.front()) == Step::LeadIn ? 1 : 0;
    StepChips chips;
    chips.labels.assign(steps.begin() + skip, steps.end());
    if (chips.labels.empty()) return {};
    chips.current = std::clamp(s.stepIndex - skip, -1, static_cast<int>(chips.labels.size()));
    return chips;
}

ChipWindow chipWindow(const std::vector<double>& widths, int current, double width, double gap, double markWidth) {
    const int count = static_cast<int>(widths.size());
    if (count == 0) return {};
    const int now = std::clamp(current, 0, count - 1);
    // The width of [first, end), with a mark for the hidden ones at either end
    const auto span = [&](int first, int end) {
        double w = 0;
        for (int i = first; i < end; ++i) w += widths[static_cast<size_t>(i)] + (i > first ? gap : 0);
        if (first > 0) w += markWidth + gap;
        if (end < count) w += gap + markWidth;
        return w;
    };
    ChipWindow window {std::max(0, now - 1), now + 1};
    if (span(window.first, window.end) > width) window.first = now;
    while (window.end < count && span(window.first, window.end + 1) <= width) ++window.end;
    if (window.end == count) {
        while (window.first > 0 && span(window.first - 1, window.end) <= width) --window.first;
    }
    return window;
}

std::string chipLabel(const UiText& t, const std::string& label) {
    switch (parseStep(label)) {
        case Step::Close: return t.setupChipClose;
        case Step::Normal: return t.setupChipNormal;
        case Step::Widen: return t.setupChipWiden;
        case Step::Squint: return t.setupChipSquint;
        case Step::LookUp: return t.setupChipLookUp;
        case Step::LookDown: return t.setupChipLookDown;
        case Step::LookLeft: return t.setupChipLookLeft;
        case Step::LookRight: return t.setupChipLookRight;
        case Step::Bright: return t.setupChipBright;
        case Step::Dark: return t.setupChipDark;
        case Step::LeadIn:
        case Step::End:
        case Step::Unknown: break;
    }
    return label;
}

PageScreen pageScreen(const View& view) {
    const Status& s = view.status;
    if (s.state == State::Calibrating) return PageScreen::Calibrating;
    if (errorShown(view, false)) return PageScreen::Error;
    if (view.flow.calibResult() != CalibResult::None) return PageScreen::Result;
    return PageScreen::Page;
}

SetupScreen setupScreen(const View& view) {
    const Status& s = view.status;
    if (view.flow.result() == SetupResult::Fail) return SetupScreen::Fail;
    if (view.flow.result() == SetupResult::Done) return SetupScreen::Done;
    switch (setupStep(s, view.password)) {
        case SetupStep::Password: return SetupScreen::Pass;
        case SetupStep::Tool: return SetupScreen::Check;
        case SetupStep::Learn:
            if (s.state == State::Calibrating) return SetupScreen::Learn;
            if (errorShown(view, false)) return SetupScreen::Error;
            return SetupScreen::Wait;
        case SetupStep::Done: break;
    }
    return SetupScreen::Camera;
}

void SetupFlow::follow(const Status& status, double now) {
    const bool complete = setupComplete(status);
    run_ = followRun(run_, status);
    if (status.state == State::Calibrating) {
        if (!calibrating_) {
            // A new calibration: the setup's if the setup wasn't complete before it (or, joined midway, now)
            calibrating_ = true;
            setupCalib_ = !(seen_ ? completeBefore_ : complete);
            result_ = SetupResult::None;
            calibResult_ = CalibResult::None;
            reachedEnd_ = false;
            stopSent_ = false;
        }
        if (status.stepCount > 0 && status.stepIndex >= status.stepCount - 1) reachedEnd_ = true;
    } else {
        if (calibrating_ && !setupCalib_ && status.state == State::Idle && reachedEnd_ && !stopSent_) {
            // One from the usual page ended well (stopped, it ends idle too, but not at its last step or not by
            // the panel's stop)
            calibResult_ = run_ == Run::CalibUser                ? CalibResult::User
                           : status.lastCalibWiden == "default" ? CalibResult::Default
                                                                 : CalibResult::Measured;
        }
        if (calibrating_ && setupCalib_ && status.state == State::Idle && complete) {
            // It ended well (eyecam-rec says setup_done after it): widening fell back to the standard values, or it
            // is done (measured, or an eyecam-rec that doesn't say)
            if (status.lastCalibWiden == "default") {
                result_ = SetupResult::Fail;
            } else {
                result_ = SetupResult::Done;
                doneAt_ = now;
            }
        }
        calibrating_ = false;
        setupCalib_ = false;
        completeBefore_ = complete;
    }
    // Not set up (any more: calib.json removed, or the tool): nothing of an earlier calibration is shown
    if (setupStep(status, PasswordState::Unknown) != SetupStep::Done) {
        result_ = SetupResult::None;
        calibResult_ = CalibResult::None;
        doneAt_ = -1e9;
    }
    // The page's result belongs to the idle right after its run (a recording, an error, a restart: gone)
    if (status.state != State::Idle) calibResult_ = CalibResult::None;
    // A dismissed error is that one error: once eyecam-rec has left it, the next one shows, the same words or not
    if (status.state != State::Error) dismissed_.clear();
    seen_ = true;
}

void SetupFlow::proceed() {
    result_ = SetupResult::None;
    calibResult_ = CalibResult::None;
}

void SetupFlow::closed() {
    if (result_ == SetupResult::Done) result_ = SetupResult::None;
    if (calibResult_ != CalibResult::Default) calibResult_ = CalibResult::None;
}

void SetupFlow::stopSent() {
    if (calibrating_) stopSent_ = true;
}

namespace {

/**
 * Which error this is: its run and its message (both languages).
 * @param run the run that failed
 * @param status the status
 * @return the key
 */
std::string errorKey(Run run, const Status& status) {
    return std::to_string(static_cast<int>(run)) + "\n" + status.message + "\n" + status.messageEn;
}

}  // namespace

void SetupFlow::dismissError(Run run, const Status& status) {
    if (status.state == State::Error) dismissed_ = errorKey(run, status);
}

bool SetupFlow::errorDismissed(Run run, const Status& status) const {
    return status.state == State::Error && !dismissed_.empty() && dismissed_ == errorKey(run, status);
}

bool errorShown(const View& view, bool recording) {
    const bool run = recording ? view.lastRun == Run::Recording : isCalib(view.lastRun);
    return view.status.state == State::Error && run && !view.flow.errorDismissed(view.lastRun, view.status);
}

bool SetupFlow::readyNotice(double now) const {
    return now >= doneAt_ && now < doneAt_ + kReadyNoticeSec;
}

std::string sensitivityCommand(double value) {
    if (!std::isfinite(value)) return std::string();
    char text[64];
    std::snprintf(text, sizeof(text), "set widen_sensitivity %.2f", std::clamp(value, 0.0, 1.0));
    return text;
}

void SensitivitySender::released(double value) {
    pending_ = true;
    value_ = value;
}

void SensitivitySender::dragged(double value, double now) {
    if (sent_ && (now < lastAt_ + kSensitivitySendSec || std::fabs(value - lastValue_) < 0.005)) return;
    pending_ = true;
    value_ = value;
}

bool SensitivitySender::next(bool busy, double now, std::string& command) {
    if (!pending_ || busy) return false;
    pending_ = false;
    command = sensitivityCommand(value_);
    if (command.empty()) return false;
    sent_ = true;
    lastValue_ = value_;
    lastAt_ = now;
    return true;
}

bool isSensitivityCommand(const std::string& command) {
    return command.rfind("set widen_sensitivity", 0) == 0;
}

std::string lidVetoCommand(bool on) {
    return on ? "set lid_veto on" : "set lid_veto off";
}

bool sourceCardShown(const Status& status) {
    return !status.source.empty();
}

bool sourceChoiceShown(const Status& status) {
    return sourceCardShown(status) && !status.grabState.empty();
}

SourceChoice sourceChoice(const Status& status) {
    if (status.sourceSetting == "dsp") return SourceChoice::Dsp;
    if (status.sourceSetting == "grab") return SourceChoice::Grab;
    return SourceChoice::Auto;
}

std::string sourceCommand(SourceChoice choice) {
    switch (choice) {
        case SourceChoice::Dsp: return "set source dsp";
        case SourceChoice::Grab: return "set source grab";
        case SourceChoice::Auto: break;
    }
    return "set source auto";
}

GrabTool grabTool(const Status& status) {
    if (status.grabState.empty()) return GrabTool::Unknown;
    if (status.grabState == "missing") return GrabTool::Missing;
    if (status.grabState == "ready") return GrabTool::Ready;
    return GrabTool::Unusable;
}

bool sourceChoiceAllowed(const View& view, SourceChoice choice) {
    const Status& s = view.status;
    if (!view.visible || view.busy || !sourceChoiceShown(s) || choice == sourceChoice(s)) return false;
    if (s.state != State::WaitingFds && s.state != State::Idle && s.state != State::Error) return false;
    return choice != SourceChoice::Grab || grabTool(s) == GrabTool::Ready;
}

bool grabRemoveAllowed(const Status& status) {
    const GrabTool tool = grabTool(status);
    return (tool == GrabTool::Ready || tool == GrabTool::Unusable) && status.source == "dsp";
}

bool grabAfterReacquire(const Status& status) {
    return status.sourceSetting == "auto" && status.source == "dsp" && grabTool(status) == GrabTool::Ready;
}

bool installNeedsPassword(const View& view) {
    return grabTool(view.status) == GrabTool::Missing && view.password == PasswordState::NotSet;
}

bool passwordWanted(const View& view, bool eyecamTab) {
    if (setupStep(view.status, PasswordState::Unknown) == SetupStep::Tool) return true;
    if (toolNotice(view.status, PasswordState::Unknown) == ToolNotice::DspUnreachable) return true;
    return eyecamTab && sourceChoiceShown(view.status) && grabTool(view.status) == GrabTool::Missing;
}

bool StartConfirm::open(State state) {
    if (state != State::Idle && state != State::Error) return false;
    open_ = true;
    openedIn_ = state;
    return true;
}

bool StartConfirm::sync(State state, bool tabShown) {
    if (!open_ || (tabShown && state == openedIn_)) return false;
    open_ = false;
    return true;
}

std::string StartConfirm::choose(StartChoice choice) {
    open_ = false;
    return startCommand(choice);
}

std::string instruction(const UiText& t, const std::string& label) {
    switch (parseStep(label)) {
        case Step::LeadIn: return t.eyecamStepLeadIn;
        case Step::Normal: return t.eyecamStepNormal;
        case Step::Widen: return t.eyecamStepWiden;
        case Step::Close: return t.eyecamStepClose;
        case Step::Squint: return t.eyecamStepSquint;
        case Step::LookUp: return t.eyecamStepLookUp;
        case Step::LookDown: return t.eyecamStepLookDown;
        case Step::LookLeft: return t.eyecamStepLookLeft;
        case Step::LookRight: return t.eyecamStepLookRight;
        case Step::Bright: return t.eyecamStepBright;
        case Step::Dark: return t.eyecamStepDark;
        case Step::End: return t.eyecamStepEnd;
        case Step::Unknown: break;
    }
    return label;
}

Reply parseReply(const std::string& line, const std::string& command) {
    // (its reason is drawn: valid UTF-8 only)
    std::string text = validUtf8(line);
    while (!text.empty() && (text.back() == '\n' || text.back() == '\r' || text.back() == ' ')) text.pop_back();
    Reply reply;
    reply.command = command;
    if (text == "ok" || text.rfind("ok ", 0) == 0) {
        reply.ok = true;
        reply.detail = text.size() > 3 ? text.substr(3) : std::string();
        return reply;
    }
    if (text == "err" || text.rfind("err ", 0) == 0) {
        reply.error = text.size() > 4 ? text.substr(4) : std::string("(no reason)");
        return reply;
    }
    reply.error = text.empty() ? "empty reply" : "unexpected reply: " + text;
    return reply;
}

double cameraFps(const Status& status, int eye) {
    const double fps = status.camFps[eye];
    return std::isfinite(fps) && fps > 0 ? fps : kNaN;
}

double cameraFps(const Status& status) {
    const double left = cameraFps(status, 0);
    const double right = cameraFps(status, 1);
    if (std::isfinite(left) && std::isfinite(right)) return std::min(left, right);
    return std::isfinite(left) ? left : right;
}

std::string signature(const View& view) {
    const Status& s = view.status;
    // As drawn: whole seconds left, the progress bar in steps of 0.2 %, fps to 0.1
    const auto rounded = [](double value, double step) {
        return std::isfinite(value) ? std::to_string(std::lround(value / step)) : std::string("-");
    };
    const double progress = std::isfinite(s.elapsedS) && std::isfinite(s.totalS) && s.totalS > 0
                                ? s.elapsedS / s.totalS
                                : kNaN;
    return std::to_string(view.visible) + "|" + std::to_string(view.busy) + "|" + view.busyCommand + "|" +
           std::to_string(view.hasReply) + std::to_string(view.reply.ok) + view.reply.command + "|" +
           view.reply.error + "|" + s.stateText + "|" + s.message + "|" + s.messageEn + "|" + std::to_string(s.locked) + "|" +
           rounded(s.fpsL, 0.1) + "|" + rounded(s.fpsR, 0.1) + "|" + std::to_string(s.stepIndex) + "|" +
           std::to_string(s.stepCount) + "|" + s.stepLabel + "|" +
           (std::isfinite(s.stepRemainingS) ? std::to_string(static_cast<long>(std::ceil(s.stepRemainingS - 1e-9)))
                                            : std::string("-")) +
           "|" + rounded(progress, 0.002) + "|" + rounded(s.elapsedS, 1.0) + "|" + rounded(s.totalS, 1.0) + "|" +
           s.protocol + "|" + std::to_string(s.calibState) + std::to_string(s.recalibSuggested) +
           std::to_string(s.live) + "|" + std::to_string(static_cast<int>(view.lastRun)) + "|" +
           std::to_string(s.hasBaseline) + s.baseline + "|" +
           (std::isfinite(s.warmupRemainingS)
                ? std::to_string(static_cast<long>(std::ceil(std::max(0.0, s.warmupRemainingS) - 1e-9)))
                : std::string("-")) +
           "|" + std::to_string(s.hasCalibSaved) + std::to_string(s.calibSaved) + "|" +
           rounded(s.widenSensitivity, 0.01) + std::to_string(s.hasLidVeto) + std::to_string(s.lidVeto) + "|" +
           std::to_string(s.hasBuffers) + std::to_string(s.hasSetupDone) +
           std::to_string(s.setupDone) + s.lastCalibWiden + "|" + s.calibFailedEye + "|" +
           std::to_string(s.hasUserLookDownDefault) + std::to_string(s.userLookDownDefault) +
           std::to_string(s.userLookDownPrevious) + std::to_string(s.userSquintDefault) +
           std::to_string(s.userSquintPrevious) + "|" +
           std::to_string(s.hasPupil) + std::to_string(static_cast<int>(eyeSight(s, 0))) +
           std::to_string(static_cast<int>(eyeSight(s, 1))) + "|" +
           // (the setup shows the cameras' rate only while it is low, as a whole number)
           (cameraFps(s) < kLowCameraFps ? rounded(cameraFps(s), 1.0) : std::string("-")) + "|" + s.autoGrab +
           std::to_string(s.grabOutdated) + "|" +
           std::to_string(static_cast<int>(searchReason(s))) +
           (searchReason(s) == Search::NotWorn ? rounded(s.prox, 1.0) : std::string()) + "|" +
           std::to_string(static_cast<int>(view.password)) + std::to_string(static_cast<int>(view.flow.result())) +
           std::to_string(static_cast<int>(view.flow.calibResult())) +
           std::to_string(view.readyNotice) + "|" + view.spawnError;
}

Control::~Control() {
    if (fd_ >= 0) ::close(fd_);
}

void Control::finish(const Reply& reply) {
    if (fd_ >= 0) ::close(fd_);
    fd_ = -1;
    received_.clear();
    reply_ = reply;
    hasReply_ = true;
}

bool Control::send(const std::string& socketPath, const std::string& command, double now, double timeoutSec) {
    if (busy()) return false;
    command_ = command;
    received_.clear();
    Reply failed;
    failed.command = command;
    sockaddr_un address {};
    address.sun_family = AF_UNIX;
    if (socketPath.size() >= sizeof(address.sun_path)) {
        failed.error = "socket path too long: " + socketPath;
        finish(failed);
        return false;
    }
    std::memcpy(address.sun_path, socketPath.c_str(), socketPath.size() + 1);
    const int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) {
        failed.error = std::string("socket: ") + std::strerror(errno);
        finish(failed);
        return false;
    }
    // A unix socket connects at once, or says no (no recorder: ENOENT / ECONNREFUSED; its queue full: EAGAIN)
    if (::connect(fd, reinterpret_cast<const sockaddr*>(&address), sizeof(address)) != 0) {
        failed.error = "connect " + socketPath + ": " + std::strerror(errno);
        ::close(fd);
        finish(failed);
        return false;
    }
    const std::string line = command + "\n";
    const ssize_t sent = ::send(fd, line.data(), line.size(), MSG_NOSIGNAL);
    if (sent != static_cast<ssize_t>(line.size())) {
        failed.error = sent < 0 ? std::string("send: ") + std::strerror(errno) : std::string("send: short write");
        ::close(fd);
        finish(failed);
        return false;
    }
    fd_ = fd;
    deadline_ = now + timeoutSec;
    return true;
}

bool Control::poll(double now) {
    if (fd_ < 0) return false;
    char buffer[256];
    while (true) {
        const ssize_t n = ::recv(fd_, buffer, sizeof(buffer), 0);
        if (n > 0) {
            received_.append(buffer, static_cast<size_t>(n));
            const size_t newline = received_.find('\n');
            if (newline != std::string::npos) {
                finish(parseReply(received_.substr(0, newline), command_));
                return true;
            }
            if (received_.size() > kMaxReply) {
                finish(parseReply(received_.substr(0, utf8Prefix(received_, 80)), command_));
                return true;
            }
            continue;
        }
        if (n == 0) {
            // Closed: a reply without its newline still counts
            Reply reply = parseReply(received_, command_);
            if (received_.empty()) reply.error = "closed without a reply";
            finish(reply);
            return true;
        }
        if (errno == EINTR) continue;
        if (errno == EAGAIN || errno == EWOULDBLOCK) break;
        Reply failed;
        failed.command = command_;
        failed.error = std::string("recv: ") + std::strerror(errno);
        finish(failed);
        return true;
    }
    if (now >= deadline_) {
        Reply failed;
        failed.command = command_;
        failed.error = "no reply in time";
        finish(failed);
        return true;
    }
    return false;
}

EyeSight eyeSight(const Status& status, int eye) {
    if (!status.locked) return EyeSight::NotSeen;
    // An eyecam-rec that doesn't say, or that isn't processing the video (null): the video is all it knows
    if (!status.hasPupil || eye < 0 || eye > 1) return EyeSight::Seen;
    const double share = status.pupil[eye];
    if (!std::isfinite(share)) return status.live ? EyeSight::NotSeen : EyeSight::Seen;
    if (share >= kPupilSeenShare) return EyeSight::Seen;
    return share < kPupilMissingShare ? EyeSight::NoPupil : EyeSight::Weak;
}

Search searchReason(const Status& status) {
    if (status.locked || !status.hasSearch) return Search::None;
    if (status.search == "not_worn") return Search::NotWorn;
    if (status.search == "no_video") return Search::NoVideo;
    if (status.search == "one_eye") return Search::OneEye;
    return Search::None;
}

bool videoFlowing(const Status& status) {
    return status.locked || (std::isfinite(status.fpsL) && status.fpsL > 0) ||
           (std::isfinite(status.fpsR) && status.fpsR > 0);
}

std::string searchText(const UiText& t, const Status& status) {
    switch (searchReason(status)) {
        case Search::NotWorn: {
            // (the reading as a whole number; without one, the sentence alone)
            if (!std::isfinite(status.prox) || status.prox < 0) return t.searchNotWorn;
            char line[256];
            std::snprintf(line, sizeof(line), t.searchNotWornFormat, static_cast<int>(std::lround(status.prox)));
            return line;
        }
        case Search::NoVideo: return t.searchNoVideo;
        case Search::OneEye: return t.searchOneEye;
        case Search::None: break;
    }
    return std::string();
}

bool pupilTrouble(const Status& status) {
    for (int eye = 0; eye < 2; ++eye) {
        const EyeSight sight = eyeSight(status, eye);
        if (sight == EyeSight::NoPupil || sight == EyeSight::Weak) return true;
    }
    return false;
}

int failedEyes(const Status& status) {
    if (status.state != State::Error) return 0;
    const std::string& message = status.message;
    if (message.find("両目") != std::string::npos) return kLeftEyeBit | kRightEyeBit;
    int eyes = 0;
    if (message.find("左目") != std::string::npos) eyes |= kLeftEyeBit;
    if (message.find("右目") != std::string::npos) eyes |= kRightEyeBit;
    return eyes;
}

int partialEye(const Status& status) {
    if (status.calibFailedEye == "L") return 0;
    if (status.calibFailedEye == "R") return 1;
    return -1;
}

int lookDownDefaultEyes(const Status& status) {
    if (status.state != State::Idle) return 0;
    if (status.hasUserLookDownDefault) return status.userLookDownDefault;
    const std::string& message = status.message;
    const std::string::size_type note = message.find("下を見たときの補正を標準の値にしたよ");
    if (message.rfind("校正できた（", 0) != 0 || note == std::string::npos) return 0;
    const std::string eyes = message.substr(0, note);
    if (eyes.find("両目") != std::string::npos) return kLeftEyeBit | kRightEyeBit;
    if (eyes.find("左目") != std::string::npos) return kLeftEyeBit;
    if (eyes.find("右目") != std::string::npos) return kRightEyeBit;
    return 0;
}

int lookDownPreviousEyes(const Status& status) {
    return status.state == State::Idle ? status.userLookDownPrevious : 0;
}

int squintDefaultEyes(const Status& status) {
    return status.state == State::Idle ? status.userSquintDefault : 0;
}

int squintPreviousEyes(const Status& status) {
    return status.state == State::Idle ? status.userSquintPrevious : 0;
}

UserCalibCard userCalibCard(const UiText& t, const Status& status) {
    const int standard = lookDownDefaultEyes(status);
    const int previous = lookDownPreviousEyes(status) & ~standard;
    const int lookDown = standard | previous;
    const int squintStandard = squintDefaultEyes(status);
    const int squintPrevious = squintPreviousEyes(status) & ~squintStandard;
    const int squint = squintStandard | squintPrevious;
    const auto eyes = [&](int bits) {
        return bits == (kLeftEyeBit | kRightEyeBit) ? t.userPartialEyeBoth
               : bits == kLeftEyeBit                ? t.partialEyeLeft
                                                    : t.partialEyeRight;
    };
    const auto format = [](const char* f, const char* value) {
        char text[512];
        std::snprintf(text, sizeof(text), f, value);
        return std::string(text);
    };
    UserCalibCard card;
    card.fallback = (squint | lookDown) != 0;
    if (squint == 0) {
        // (as before the squint could go on other values)
        card.pill = standard != 0 && previous != 0 ? t.userMixedPill
                    : previous != 0                ? t.userPreviousPill
                    : standard != 0                ? t.userPartialPill
                                                   : t.calibDonePill;
        if (standard != 0 && previous != 0) {
            // (one eye each: the one on the previous correction named first)
            const bool leftPrevious = previous == kLeftEyeBit;
            char body[512];
            std::snprintf(body, sizeof(body), t.userMixedBodyFormat, leftPrevious ? t.partialEyeLeft : t.partialEyeRight,
                          leftPrevious ? t.partialEyeRight : t.partialEyeLeft);
            card.body = body;
        } else if (lookDown != 0) {
            card.body = format(previous != 0 ? t.userPreviousBodyFormat : t.userPartialBodyFormat, eyes(lookDown));
        } else {
            card.body = t.calibUserDoneBody;
        }
        return card;
    }
    const bool anyStandard = (squintStandard | standard) != 0;
    const bool anyPrevious = (squintPrevious | previous) != 0;
    card.pill = lookDown == 0 ? (squintStandard != 0 && squintPrevious != 0 ? t.userMixedPill
                                 : squintPrevious != 0                      ? t.userSquintPreviousPill
                                                                            : t.userSquintStandardPill)
                : anyStandard && anyPrevious ? t.userMixedPill
                : anyPrevious                ? t.userPreviousPill
                                             : t.userPartialPill;
    std::vector<std::string> sentences;
    if (squintPrevious != 0) sentences.push_back(format(t.userSquintPreviousFormat, eyes(squintPrevious)));
    if (squintStandard != 0) sentences.push_back(format(t.userSquintStandardFormat, eyes(squintStandard)));
    if (previous != 0) sentences.push_back(format(t.userLookDownPreviousFormat, eyes(previous)));
    if (standard != 0) sentences.push_back(format(t.userLookDownStandardFormat, eyes(standard)));
    if (lookDown == 0) sentences.push_back(t.userRestLearned);
    for (size_t k = 0; k < sentences.size(); ++k) card.body += (k > 0 ? t.userSentenceSep : "") + sentences[k];
    return card;
}

bool partialProvisional(const Status& status) {
    return status.message.find("仮の値") != std::string::npos;
}

bool needsManualGrab(const Status& s) {
    return !toolInstalled(s);
}

}  // namespace eyecam

// Reading status.json.
#include "status.h"
#include "file_io.h"

#include <signal.h>
#include <unistd.h>

#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <limits>

namespace {

constexpr double kNaN = std::numeric_limits<double>::quiet_NaN();
/** A status older than this means frameeyeosc is not running (it writes about 10 times a second). */
constexpr double kStaleSec = 3.0;

/**
 * Read a [a, b] array of numbers; missing or null elements become NaN.
 * @param value the JSON value (may be nullptr)
 * @return the pair
 */
Pair readPair(const JsonValue* value) {
    Pair pair {{kNaN, kNaN}};
    if (value == nullptr || !value->isArray()) return pair;
    for (size_t i = 0; i < 2 && i < value->items.size(); ++i) {
        if (value->items[i].isNumber()) pair.v[i] = value->items[i].number;
    }
    return pair;
}

/**
 * A number member, or a fallback.
 * @param object the object
 * @param name the key
 * @param fallback the value if missing
 * @return the number
 */
double readNumber(const JsonValue& object, const char* name, double fallback) {
    const JsonValue* value = object.get(name);
    return value != nullptr && value->isNumber() ? value->number : fallback;
}

/**
 * A boolean member, or false.
 * @param object the object
 * @param name the key
 * @return the value
 */
bool readBool(const JsonValue& object, const char* name) {
    const JsonValue* value = object.get(name);
    return value != nullptr && value->isBool() && value->boolean;
}

/**
 * A string member, or "" (also for null).
 * @param object the object
 * @param name the key
 * @return the value
 */
std::string readText(const JsonValue& object, const char* name) {
    const JsonValue* value = object.get(name);
    // (drawn as it is: never anything cairo can't take)
    return value != nullptr && value->isString() ? validUtf8(value->text) : std::string();
}

}  // namespace

bool Pair::valid() const {
    return std::isfinite(v[0]) && std::isfinite(v[1]);
}

bool EyeStatus::isLocked(const std::string& name) const {
    if (!running) return false;
    for (const auto& item : locked) {
        if (item == name) return true;
    }
    return false;
}

std::string defaultStatusPath() {
    // The same rule as frameeyeosc: XDG_RUNTIME_DIR, or /run/user/<uid> when started without it (e.g. over SSH)
    const char* runtime = std::getenv("XDG_RUNTIME_DIR");
    const std::string base = runtime != nullptr && runtime[0] != '\0'
                                 ? std::string(runtime)
                                 : "/run/user/" + std::to_string(::getuid());
    return base + "/frameeyeosc/status.json";
}

double unixNow() {
    using namespace std::chrono;
    return duration<double>(system_clock::now().time_since_epoch()).count();
}

const Pair& gazeBeforeSmoothing(const EyeStatus& status, int eye) {
    if (status.hasSourceRaw) return eye < 0 ? status.sourceGaze : status.sourceGazeEye[eye];
    return eye < 0 ? status.gaze : status.rawGazeEye[eye];
}

EyeStatus parseStatus(const std::string& text, double now, bool checkPid) {
    EyeStatus status;
    for (Pair* pair : {&status.openness, &status.opennessScaled, &status.gaze, &status.lids, &status.lidsVrcft,
                       &status.sentGaze, &status.relaxed, &status.scales, &status.rawGazeEye[0],
                       &status.rawGazeEye[1], &status.sentGazeEye[0], &status.sentGazeEye[1], &status.squint,
                       &status.sourceGaze, &status.sourceGazeEye[0], &status.sourceGazeEye[1]}) {
        *pair = readPair(nullptr);
    }
    JsonValue root;
    if (!parseJson(text, root, status.readError)) return status;
    if (!root.isObject()) {
        status.readError = "status.json is not an object";
        return status;
    }
    status.present = true;
    status.pid = static_cast<int>(readNumber(root, "pid", 0));
    status.time = readNumber(root, "time", 0);
    status.started = readNumber(root, "started", 0);
    status.sending = readBool(root, "sending");
    status.output = readText(root, "output");
    status.targetMode = readText(root, "target_mode");
    status.target = readText(root, "target");
    status.rate = readNumber(root, "rate", 0);
    status.trackerRate = readNumber(root, "tracker_rate", NAN);
    status.missedRate = readNumber(root, "missed_rate", NAN);
    status.maxProcessingMs = readNumber(root, "max_processing_ms", NAN);
    status.droppedRate = readNumber(root, "dropped_rate", NAN);
    status.tracking = readBool(root, "tracking");

    if (const JsonValue* raw = root.get("raw"); raw != nullptr && raw->isObject()) {
        status.hasRaw = true;
        status.openness = readPair(raw->get("openness"));
        status.opennessScaled = readPair(raw->get("openness_scaled"));
        status.gaze = readPair(raw->get("gaze"));
        status.rawGazeEye[0] = readPair(raw->get("gaze_left"));
        status.rawGazeEye[1] = readPair(raw->get("gaze_right"));
    }
    if (const JsonValue* source = root.get("source_raw"); source != nullptr && source->isObject()) {
        status.hasSourceRaw = true;
        status.sourceRawName = readText(*source, "source");
        status.sourceGaze = readPair(source->get("gaze"));
        status.sourceGazeEye[0] = readPair(source->get("gaze_left"));
        status.sourceGazeEye[1] = readPair(source->get("gaze_right"));
    }
    if (const JsonValue* sent = root.get("sent"); sent != nullptr && sent->isObject()) {
        status.hasSent = true;
        status.lids = readPair(sent->get("lids"));
        status.lidsVrcft = readPair(sent->get("lids_vrcft"));
        status.sentGaze = readPair(sent->get("gaze"));
        status.sentGazeEye[0] = readPair(sent->get("gaze_left"));
        status.sentGazeEye[1] = readPair(sent->get("gaze_right"));
        status.squint = readPair(sent->get("squint"));
        status.pupilDilation = readNumber(*sent, "pupil_dilation", NAN);
    }
    if (const JsonValue* camera = root.get("camera"); camera != nullptr && camera->isObject()) {
        CameraStatus& c = status.camera;
        c.known = true;
        c.present = readBool(*camera, "present");
        const double calib = readNumber(*camera, "calib_state", 0);
        c.calibState = std::isfinite(calib) && calib >= 0 && calib <= 255 ? static_cast<int>(calib) : 0;
        c.recalibSuggested = readBool(*camera, "recalib_suggested");
        /**
         * A [left, right] pair of booleans (anything else in it is false).
         */
        const auto readEyes = [&camera](const char* name, bool* flags) {
            const JsonValue* list = camera->get(name);
            if (list == nullptr || !list->isArray()) return;
            for (size_t eye = 0; eye < 2 && eye < list->items.size(); ++eye) {
                flags[eye] = list->items[eye].isBool() && list->items[eye].boolean;
            }
        };
        readEyes("used", c.used);
        readEyes("pupil_used", c.pupilUsed);
        c.error = readText(*camera, "error");
    }
    if (const JsonValue* cal = root.get("calibration"); cal != nullptr && cal->isObject()) {
        status.calibrationEnabled = readBool(*cal, "enabled");
        status.relaxed = readPair(cal->get("relaxed"));
        status.scales = readPair(cal->get("scales"));
        status.learning = readBool(*cal, "learning");
        if (const JsonValue* fitted = cal->get("fitted"); fitted != nullptr && fitted->isArray()) {
            for (size_t eye = 0; eye < 2 && eye < fitted->items.size(); ++eye) {
                status.lidFitted[eye] = fitted->items[eye].isBool() && fitted->items[eye].boolean;
            }
        }
    }
    status.configPath = readText(root, "config_path");
    status.calibrationPath = readText(root, "calibration_path");
    status.configError = readText(root, "config_error");
    status.sourceError = readText(root, "source_error");
    if (const JsonValue* last = root.get("last_error"); last != nullptr && last->isObject()) {
        status.lastError = readText(*last, "text");
        status.lastErrorTime = readNumber(*last, "time", 0.0);
    }
    status.dominantEye = readText(root, "dominant_eye");
    status.eyeball = readText(root, "eyeball");
    status.gazeInUse = readText(root, "gaze_in_use");
    if (const JsonValue* hold = root.get("guest_hold"); hold != nullptr && hold->isBool()) {
        status.hasGuestHold = true;
        status.guestHold = hold->boolean;
    }
    if (const JsonValue* off = root.get("guest_hold_until_off"); off != nullptr && off->isBool()) {
        status.guestHoldUntilOff = off->boolean;
    }
    if (const JsonValue* map = root.get("eyeball_map"); map != nullptr && map->isObject()) {
        EyeballMapStatus& e = status.eyeballMap;
        e.result = readText(*map, "result");
        e.known = !e.result.empty();
        e.at = readNumber(*map, "at", 0.0);
        e.reason = readText(*map, "reason");
        e.eye = readText(*map, "eye");
        if (const JsonValue* misses = map->get("misses_deg"); misses != nullptr && misses->isArray()) {
            for (size_t i = 0; i < 2 && i < misses->items.size(); ++i) {
                if (misses->items[i].isNumber()) e.misses[i] = misses->items[i].number;
            }
        }
    }
    if (const JsonValue* slip = root.get("pupil_slip"); slip != nullptr && slip->isObject()) {
        if (const JsonValue* shortEyes = slip->get("short"); shortEyes != nullptr && shortEyes->isArray()) {
            for (size_t i = 0; i < 2 && i < shortEyes->items.size(); ++i) {
                status.pupilSlipShort[i] = shortEyes->items[i].isBool() && shortEyes->items[i].boolean;
            }
        }
    }
    status.pupilTarget = readText(root, "pupil_target");
    // Sending to other apps and lan_only (0.10 on; an older frameeyeosc has neither)
    if (const JsonValue* list = root.get("extras"); list != nullptr && list->isArray()) {
        status.extrasKnown = true;
        status.lanOnly = !root.get("lan_only") || !root.get("lan_only")->isBool() || root.get("lan_only")->boolean;
        status.net = readText(root, "net");
        status.refused = readText(root, "refused");
        status.pupilNet = readText(root, "pupil_net");
        status.pupilRefused = readText(root, "pupil_refused");
        for (const JsonValue& item : list->items) {
            if (!item.isObject()) continue;
            ExtraLive e;
            const double index = readNumber(item, "index", 0);
            e.index = std::isfinite(index) && index >= 0 && index < 1000 ? static_cast<int>(index) : 0;
            e.name = readText(item, "name");
            e.enabled = readBool(item, "enabled");
            e.format = readText(item, "format");
            e.host = readText(item, "host");
            const double port = readNumber(item, "port", 0);
            e.port = std::isfinite(port) && port >= 0 && port <= 65535 ? static_cast<int>(port) : 0;
            e.sending = readBool(item, "sending");
            e.target = readText(item, "target");
            e.net = readText(item, "net");
            e.rate = readNumber(item, "rate", 0);
            e.refused = readText(item, "refused");
            e.lastError = readText(item, "last_error");
            status.extras.push_back(std::move(e));
        }
    }
    if (status.dominantEye != "left" && status.dominantEye != "right") status.dominantEye.clear();
    status.opennessSaturated = readBool(root, "openness_saturated");
    if (const JsonValue* locked = root.get("locked"); locked != nullptr && locked->isArray()) {
        for (const JsonValue& item : locked->items) {
            if (item.isString()) status.locked.push_back(validUtf8(item.text));
        }
    }
    if (const JsonValue* effective = root.get("effective"); effective != nullptr && effective->isObject()) {
        status.effective = *effective;
    }
    if (const JsonValue* capture = root.get("gaze_capture"); capture != nullptr && capture->isObject()) {
        const JsonValue* id = capture->get("id");
        if (id != nullptr && id->isNumber()) {
            GazeCaptureStatus& c = status.capture;
            c.present = true;
            c.id = static_cast<long long>(id->number);
            c.target = readText(*capture, "target");
            c.done = readText(*capture, "state") == "done";
            c.samples = static_cast<int>(readNumber(*capture, "samples", 0));
            c.received = static_cast<int>(readNumber(*capture, "received", 0));
            c.rate = readNumber(*capture, "rate", NAN);
            const double x = readNumber(*capture, "x", NAN);
            const double y = readNumber(*capture, "y", NAN);
            const double spread = readNumber(*capture, "spread", NAN);
            c.hasAverage = std::isfinite(x) && std::isfinite(y) && std::isfinite(spread);
            if (c.hasAverage) {
                c.x = x;
                c.y = y;
                c.spread = spread;
            }
            const double xLeft = readNumber(*capture, "x_left", NAN);
            const double xRight = readNumber(*capture, "x_right", NAN);
            c.hasEyeX = std::isfinite(xLeft) && std::isfinite(xRight);
            if (c.hasEyeX) {
                c.xEye[0] = xLeft;
                c.xEye[1] = xRight;
            }
            const Pair openness = readPair(capture->get("openness"));
            c.hasOpenness = openness.valid();
            if (c.hasOpenness) {
                c.openness[0] = openness.v[0];
                c.openness[1] = openness.v[1];
            }
            if (const JsonValue* open = capture->get("camera_open"); open != nullptr && open->isArray()) {
                for (size_t eye = 0; eye < 2 && eye < open->items.size(); ++eye) {
                    c.cameraOpen[eye] = open->items[eye].isBool() && open->items[eye].boolean;
                }
            }
            const char* pupilNames[2] = {"pupil_left", "pupil_right"};
            for (int eye = 0; eye < 2; ++eye) {
                const Pair pupil = readPair(capture->get(pupilNames[eye]));
                c.hasPupil[eye] = pupil.valid();
                if (c.hasPupil[eye]) {
                    c.pupil[eye][0] = pupil.v[0];
                    c.pupil[eye][1] = pupil.v[1];
                }
            }
            if (const JsonValue* fresh = capture->get("pupil_fresh"); fresh != nullptr && fresh->isArray()) {
                for (size_t eye = 0; eye < 2 && eye < fresh->items.size(); ++eye) {
                    if (fresh->items[eye].isNumber()) c.pupilFresh[eye] = static_cast<int>(fresh->items[eye].number);
                }
            }
        }
    }

    const bool fresh = std::fabs(now - status.time) < kStaleSec;
    bool alive = true;
    if (checkPid) alive = status.pid > 0 && (::kill(status.pid, 0) == 0 || errno == EPERM);
    status.running = fresh && alive;
    return status;
}

TrackerRateCause trackerRateCause(const EyeStatus& s) {
    if (!s.running || !s.tracking || !std::isfinite(s.trackerRate) || s.trackerRate >= kLowTrackerRate) {
        return TrackerRateCause::None;
    }
    if (!std::isfinite(s.missedRate) || !std::isfinite(s.maxProcessingMs)) return TrackerRateCause::None;
    if (s.trackerRate + s.missedRate >= kLowTrackerRate || s.maxProcessingMs >= 1000 / kLowTrackerRate) {
        return TrackerRateCause::Here;
    }
    return TrackerRateCause::Tracker;
}

EyeStatus readStatus(const std::string& path, double now) {
    std::string text;
    if (!file_io::read(path, text)) {
        EyeStatus status = parseStatus("", now, false);  // an empty status with every value missing
        status.readError = "no status file";
        return status;
    }
    return parseStatus(text, now, true);
}

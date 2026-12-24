// The shared rules of the panel.
#include "model.h"

#include <algorithm>
#include <cmath>
#include <iterator>
#include <cstdio>
#include <limits>
#include <utility>

#include <sys/stat.h>

namespace {

constexpr double kNaN = std::numeric_limits<double>::quiet_NaN();

/**
 * Light / medium / strong (medium is frameeyeosc's default): one soft follow, from light to strong steadier at rest and
 * slower to settle after a saccade. Strong is the one a user picked in VRChat over both the old strong (it kept
 * sliding) and the quick re-tune of the 0.7.0 test builds (0.2 / 1.5 / 2.5, which snapped to each new place); medium
 * and light keep its low derivative cutoff and raise the rest step by step. Replayed on two 60-minute recordings
 * (deadzone 0.005), 90% of a saccade is reached after 167 / 256 / 422 ms and 156 / 289 / 433 ms, the gaze slides on a
 * median 0.61 / 1.59 / 3.33° and 0.68 / 1.84 / 3.86° between 0.1 and 0.5 s after the eyes landed, and jitter while
 * fixating is 0.30 / 0.30 / 0.31° and 0.28 / 0.28 / 0.28°: each between the old preset of its name and the quick one.
 */
const GazePreset kGazePresets[3] = {
    {0.5, 3.0, 0.8},
    {0.3, 1.5, 0.5},
    {0.2, 0.8, 0.3},
};

/**
 * The presets up to 0.6.x. Their beta was so low that the filter eased off long before it had caught up with a saccade,
 * so the gaze kept sliding after the eyes had stopped: with strong, 90% of the way after a median 589 ms.
 */
const GazePreset kOldGazePresets[3] = {
    {1.0, 1.5, 1.0},
    {0.4, 0.8, 0.5},
    {0.2, 0.4, 0.3},
};

/**
 * The deadzone default up to 0.6.x (0.9°) and now (0.225°). A deadzone holds the gaze until the eyes move further than
 * it, which with the soft presets also holds back the last part of each move: 0.01 would add about 90 ms to strong's
 * 90% time and 0.2° to where it is 250 ms after landing, for 0.03° less jitter.
 */
constexpr double kOldGazeDeadzone = 0.02;
constexpr double kNewGazeDeadzone = 0.005;

/** The presets' names in the log. */
const char* const kPresetNames[3] = {"light", "medium", "strong"};

/** The smallest gap between two neighbouring lid marks. */
constexpr double kLidGap = 0.01;

}  // namespace

bool SettingsView::locked(const std::string& name) const {
    return model_.status.isLocked(name);
}

JsonValue SettingsView::value(const std::string& name) const {
    JsonValue v = model_.config.value(name);
    if (locked(name)) {
        if (const JsonValue* effective = model_.status.effective.get(name)) v = *effective;
    }
    // The ETVR output, removed in 0.10, is VRChat now (as frameeyeosc reads it), in a file not yet brought up to date
    // (migrateRemovedSettings) or from an older frameeyeosc
    if (name == key::kOutput && v.isString() && v.text == kOutputRemovedEtvr) {
        return JsonValue::makeString(kOutputVrchat);
    }
    return v;
}

double SettingsView::number(const std::string& name) const {
    const JsonValue v = value(name);
    if (v.isNumber()) return v.number;
    if (v.isBool()) return v.boolean ? 1.0 : 0.0;
    return kNaN;
}

bool SettingsView::flag(const std::string& name) const {
    const JsonValue v = value(name);
    return v.isBool() && v.boolean;
}

std::string SettingsView::text(const std::string& name) const {
    const JsonValue v = value(name);
    return v.isString() ? v.text : std::string();
}

int SettingsView::port() const {
    const double value = number(key::kPort);
    if (std::isfinite(value)) return static_cast<int>(std::lround(value));
    const std::string output = text(key::kOutput);
    if (output == kOutputLivelink) return kPortLivelink;
    if (output == kOutputModule) return kPortModule;
    return kPortVrchat;
}

bool SettingsView::portIsDefault() const {
    return !std::isfinite(number(key::kPort));
}

const GazePreset* gazePresets() {
    return kGazePresets;
}

int matchingGazePreset(const SettingsView& view) {
    const double minCutoff = view.number(key::kGazeMinCutoff);
    const double beta = view.number(key::kGazeBeta);
    const double dCutoff = view.number(key::kGazeDCutoff);
    for (int i = 0; i < 3; ++i) {
        const GazePreset& preset = kGazePresets[i];
        if (std::fabs(preset.minCutoff - minCutoff) < 1e-6 && std::fabs(preset.beta - beta) < 1e-6 &&
            std::fabs(preset.dCutoff - dCutoff) < 1e-6) {
            return i;
        }
    }
    return -1;
}

/**
 * Light follows quickly, strong smooths more; medium is lid_min_cutoff / lid_beta's defaults. Max is for avatars that
 * smooth nothing themselves (VRChat's Face Tracking): on the developer's recordings it moves an open eye about a fifth
 * less than strong and still closes for 98.7 % of the blinks (strong 99.8 %). A blink still closes at once either way
 * (Smoother::hold_shut).
 */
const LidPreset kLidPresets[kLidPresetCount] = {
    {10.0, 8.0},
    {6.0, 5.0},
    {3.0, 2.5},
    {1.5, 1.0},
};

const LidPreset* lidPresets() {
    return kLidPresets;
}

int matchingLidPreset(const SettingsView& view) {
    const double minCutoff = view.number(key::kLidMinCutoff);
    const double beta = view.number(key::kLidBeta);
    for (int i = 0; i < kLidPresetCount; ++i) {
        if (std::fabs(kLidPresets[i].minCutoff - minCutoff) < 1e-6 && std::fabs(kLidPresets[i].beta - beta) < 1e-6) {
            return i;
        }
    }
    return -1;
}

const char* outputOfArg(int arg) {
    if (arg == 2) return kOutputLivelink;
    if (arg == 3) return kOutputModule;
    return kOutputVrchat;
}

int argOfOutput(const std::string& output) {
    if (output == kOutputVrchat) return 0;
    if (output == kOutputLivelink) return 2;
    if (output == kOutputModule) return 3;
    return -1;
}

std::vector<SettingChange> recommendedSettings(const std::string& output, const SettingsView& view) {
    (void)output;  // (the same for every output now)
    const GazePreset& medium = kGazePresets[1];
    const SettingSpec* lidMinCutoff = findSetting(key::kLidMinCutoff);
    const SettingSpec* lidBeta = findSetting(key::kLidBeta);
    const std::vector<SettingChange> all = {
        {key::kGazeMinCutoff, JsonValue::makeNumber(medium.minCutoff)},
        {key::kGazeBeta, JsonValue::makeNumber(medium.beta)},
        {key::kGazeDCutoff, JsonValue::makeNumber(medium.dCutoff)},
        {key::kLidMinCutoff, JsonValue::makeNumber(lidMinCutoff->defaultNumber)},
        {key::kLidBeta, JsonValue::makeNumber(lidBeta->defaultNumber)},
    };
    std::vector<SettingChange> changes;
    for (const SettingChange& change : all) {
        if (!view.locked(change.key)) changes.push_back(change);
    }
    return changes;
}

const char* const kLidFitKeys[2][4] = {
    {key::kLidFitClosedLeft, key::kLidFitUpLeft, key::kLidFitOpenLeft, key::kLidFitDownLeft},
    {key::kLidFitClosedRight, key::kLidFitUpRight, key::kLidFitOpenRight, key::kLidFitDownRight},
};

const char* const kPupilMapKeys[2][6] = {
    {key::kPupilYawLeft, key::kPupilYawULeft, key::kPupilYawVLeft, key::kPupilPitchLeft, key::kPupilPitchULeft,
     key::kPupilPitchVLeft},
    {key::kPupilYawRight, key::kPupilYawURight, key::kPupilYawVRight, key::kPupilPitchRight, key::kPupilPitchURight,
     key::kPupilPitchVRight},
};

const char* const kPupilCenterKeys[2][2] = {
    {key::kPupilCenterYawLeft, key::kPupilCenterPitchLeft},
    {key::kPupilCenterYawRight, key::kPupilCenterPitchRight},
};

bool eyeballGazeInConfig(const SettingsView& view) {
    const std::string source = view.text(key::kGazeSource);
    return source == kGazeSources[2] || source == kGazeSources[1];
}

bool fitCorners(const SettingsView& view, const EyeStatus& status) {
    return eyeballGazeInConfig(view) || (status.running && status.camera.known && status.camera.present);
}

gaze_measure::GazeSource chosenGazeSource(const SettingsView& view) {
    const std::string source = view.text(key::kGazeSource);
    if (source == kGazeSources[2]) return gaze_measure::GazeSource::Eyeball;
    if (source == kGazeSources[1]) return gaze_measure::GazeSource::Pupil;
    return gaze_measure::GazeSource::Valve;
}

int gazeSourceArg(gaze_measure::GazeSource source) {
    switch (source) {
        case gaze_measure::GazeSource::Eyeball: return 2;
        case gaze_measure::GazeSource::Pupil: return 1;
        case gaze_measure::GazeSource::Valve: break;
    }
    return 0;
}

EyeballNow eyeballNow(const SettingsView& view, const EyeStatus& status) {
    if (!eyeballGazeInConfig(view) || !status.running) return EyeballNow::NotChosen;
    if (status.eyeball == "in_use") return EyeballNow::InUse;
    if (status.eyeball == "no_map") return EyeballNow::NoMap;
    if (status.eyeball == "no_calibration" || status.eyeball == "no_camera") return EyeballNow::NoCamera;
    return EyeballNow::NotChosen;
}

bool pupilMapInConfig(const SettingsView& view) {
    for (const auto& eye : kPupilMapKeys) {
        for (const char* name : eye) {
            if (!std::isfinite(view.number(name))) return false;
        }
    }
    return true;
}

bool fitKeysLocked(const SettingsView& view) {
    for (const char* name : {key::kGazeOffsetX, key::kGazeOffsetY, key::kGazeGainX, key::kGazeGainUp, key::kGazeGainDown,
                             key::kGazeRollDeg, key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft,
                             key::kGazeGainXRight}) {
        if (view.locked(name)) return true;
    }
    for (const auto& eye : kLidFitKeys) {
        for (const char* name : eye) {
            if (view.locked(name)) return true;
        }
    }
    return false;
}

bool migrateLidScales(JsonValue& root, std::string& log) {
    log.clear();
    if (root.type != JsonValue::Type::Object || root.get(key::kLidWiden) != nullptr) return false;
    const char* scaleKeys[2] = {key::kLidScaleLeft, key::kLidScaleRight};
    for (int eye = 0; eye < 2; ++eye) {
        bool fitted = true;
        for (const char* name : kLidFitKeys[eye]) {
            const JsonValue* value = root.get(name);
            fitted &= value != nullptr && value->isNumber();
        }
        const JsonValue* scale = root.get(scaleKeys[eye]);
        if (!fitted || scale == nullptr || !scale->isNumber()) continue;
        char text[96];
        std::snprintf(text, sizeof(text), "%s%s %.2f -> null (it did nothing next to the eye fit before 0.6.0)",
                      log.empty() ? "" : ", ", scaleKeys[eye], scale->number);
        log += text;
        root.set(scaleKeys[eye], JsonValue::makeNull());
    }
    root.set(key::kLidWiden, JsonValue::makeString(kLidWidenModes[2]));
    return true;
}

bool migrateGazePresets(JsonValue& root, std::string& log) {
    log.clear();
    if (root.type != JsonValue::Type::Object) return false;
    const JsonValue* version = root.get(key::kVersion);
    if (version != nullptr && version->isNumber() && version->number >= kGazePresetsVersion) return false;
    const char* keys[3] = {key::kGazeMinCutoff, key::kGazeBeta, key::kGazeDCutoff};
    double values[3];
    bool written = true;
    for (int i = 0; i < 3; ++i) {
        const JsonValue* value = root.get(keys[i]);
        written &= value != nullptr && value->isNumber();
        values[i] = written ? value->number : kNaN;
    }
    for (int i = 0; written && i < 3; ++i) {
        const GazePreset& old = kOldGazePresets[i];
        if (std::fabs(old.minCutoff - values[0]) > 1e-6 || std::fabs(old.beta - values[1]) > 1e-6 ||
            std::fabs(old.dCutoff - values[2]) > 1e-6) {
            continue;
        }
        const GazePreset& now = kGazePresets[i];
        root.set(key::kGazeMinCutoff, JsonValue::makeNumber(now.minCutoff));
        root.set(key::kGazeBeta, JsonValue::makeNumber(now.beta));
        root.set(key::kGazeDCutoff, JsonValue::makeNumber(now.dCutoff));
        char text[160];
        std::snprintf(text, sizeof(text), "gaze %s %g / %g / %g -> %g / %g / %g", kPresetNames[i], old.minCutoff,
                      old.beta, old.dCutoff, now.minCutoff, now.beta, now.dCutoff);
        log = text;
        // A preset user's deadzone at the old default goes to the new one too; a deadzone of their own stays
        const JsonValue* deadzone = root.get(key::kGazeDeadzone);
        if (deadzone != nullptr && deadzone->isNumber() && std::fabs(deadzone->number - kOldGazeDeadzone) < 1e-9) {
            root.set(key::kGazeDeadzone, JsonValue::makeNumber(kNewGazeDeadzone));
            std::snprintf(text, sizeof(text), ", gaze_deadzone %g -> %g", kOldGazeDeadzone, kNewGazeDeadzone);
            log += text;
        }
        break;
    }
    root.set(key::kVersion, JsonValue::makeNumber(kGazePresetsVersion, true));
    return true;
}

bool migrateEyeOffsets(JsonValue& root, std::string& log) {
    log.clear();
    if (root.type != JsonValue::Type::Object) return false;
    const JsonValue* version = root.get(key::kVersion);
    if (version != nullptr && version->isNumber() && version->number >= kEyeOffsetsVersion) return false;
    const JsonValue* left = root.get(key::kGazeOffsetXLeft);
    const JsonValue* right = root.get(key::kGazeOffsetXRight);
    if (left != nullptr && right != nullptr && left->isNumber() && right->isNumber() &&
        std::fabs(left->number - right->number) > 1e-9) {
        const double mean = std::round((left->number + right->number) / 2.0 * 1000.0) / 1000.0;
        char text[160];
        std::snprintf(text, sizeof(text), "gaze_offset_x_left / _right %+.3f / %+.3f -> %+.3f (one zero point for both)",
                      left->number, right->number, mean);
        log = text;
        root.set(key::kGazeOffsetXLeft, JsonValue::makeNumber(mean));
        root.set(key::kGazeOffsetXRight, JsonValue::makeNumber(mean));
    }
    root.set(key::kVersion, JsonValue::makeNumber(kEyeOffsetsVersion, true));
    return true;
}

bool migrateFitPolicy(JsonValue& root, std::string& log) {
    log.clear();
    if (root.type != JsonValue::Type::Object) return false;
    const JsonValue* version = root.get(key::kVersion);
    if (version != nullptr && version->isNumber() && version->number >= kConfigVersion) return false;
    const auto note = [&log](const std::string& text) { log += (log.empty() ? "" : ", ") + text; };
    char text[160];
    // The tilt and the sideways and down gains back to their defaults; the zero point and the up gain stay
    const std::pair<const char*, double> defaults[3] = {
        {key::kGazeRollDeg, 0.0}, {key::kGazeGainX, 1.0}, {key::kGazeGainDown, 1.0}};
    for (const auto& [name, value] : defaults) {
        const JsonValue* now = root.get(name);
        if (now == nullptr || !now->isNumber() || std::fabs(now->number - value) < 1e-9) continue;
        std::snprintf(text, sizeof(text), "%s %g -> %g", name, now->number, value);
        note(text);
        root.set(name, JsonValue::makeNumber(value));
    }
    // Each eye's own sideways zero point and gain: out
    for (const char* name : {key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft, key::kGazeGainXRight}) {
        const JsonValue* now = root.get(name);
        if (now == nullptr || now->isNull()) continue;
        if (now->isNumber()) {
            std::snprintf(text, sizeof(text), "%s %g -> null", name, now->number);
            note(text);
        } else {
            note(std::string(name) + " -> null");
        }
        root.set(name, JsonValue::makeNull());
    }
    const JsonValue* recenter = root.get(key::kAutoRecenter);
    if (recenter != nullptr && recenter->isString() && recenter->text == "tilt") {
        note("auto_recenter \"tilt\" -> \"center\"");
        root.set(key::kAutoRecenter, JsonValue::makeString(kAutoRecenterModes[1]));
    }
    root.set(key::kVersion, JsonValue::makeNumber(kConfigVersion, true));
    return true;
}

namespace {

/** lid_open_snap values above this (and at most kOldSnapMax) are a share of the open reading (see migrateLidOpenSnap). */
constexpr double kSnapMax = 0.75;
constexpr double kOldSnapMax = 1.0;
/** The fit the old share is converted through: this shut, 1.000 open, and the fit's closed margin. */
constexpr double kOldSnapClosed = 0.025;
constexpr double kFitClosedMargin = 0.3;

/**
 * Whether a lid_open_snap is a share of the open reading from before it took the sent eyelid.
 * @param root the config's root object
 * @return true if it is
 */
bool snapIsShare(const JsonValue& root) {
    const JsonValue* snap = root.get(key::kLidOpenSnap);
    return snap != nullptr && snap->isNumber() && snap->number > kSnapMax + 1e-9 && snap->number <= kOldSnapMax + 1e-9;
}

/**
 * Whether the output is the ETVR output, removed in 0.10.
 * @param root the config's root object
 * @return true if it is
 */
bool outputIsEtvr(const JsonValue& root) {
    const JsonValue* output = root.get(key::kOutput);
    return output != nullptr && output->isString() && output->text == kOutputRemovedEtvr;
}

/**
 * Whether a settings file still has what 0.10 removed (see migrateRemovedSettings).
 * @param root the config's root object
 * @return true if it has
 */
bool hasRemovedSettings(const JsonValue& root) {
    return outputIsEtvr(root) || root.get(key::kRemovedEyeBehavior) != nullptr;
}

}  // namespace

bool migrateLidOpenSnap(JsonValue& root, std::string& log) {
    log.clear();
    if (root.type != JsonValue::Type::Object || !snapIsShare(root)) return false;
    const double share = root.get(key::kLidOpenSnap)->number;
    const double fraction = (share - kOldSnapClosed) / (1.0 - kOldSnapClosed);
    const double lid = kSnapMax * (fraction - kFitClosedMargin) / (1.0 - kFitClosedMargin);
    const double snap = std::clamp(std::round(lid * 100.0) / 100.0, 0.0, kSnapMax);
    root.set(key::kLidOpenSnap, JsonValue::makeNumber(snap));
    char text[96];
    std::snprintf(text, sizeof(text), "lid_open_snap %.2f -> %.2f (now the sent eyelid)", share, snap);
    log = text;
    return true;
}

bool migrateRemovedSettings(JsonValue& root, std::string& log) {
    log.clear();
    if (root.type != JsonValue::Type::Object || !hasRemovedSettings(root)) return false;
    if (outputIsEtvr(root)) {
        root.set(key::kOutput, JsonValue::makeString(kOutputVrchat));
        log = "output \"etvr\" -> \"vrchat\" (the ETVR output was removed in 0.10)";
        const JsonValue* port = root.get(key::kPort);
        if (port != nullptr && port->isNumber() && port->number == kPortRemovedEtvr) {
            root.set(key::kPort, JsonValue::makeNull());
            log += ", port 8889 -> null (VRChat's 9000)";
        }
    }
    const JsonValue* behavior = root.get(key::kRemovedEyeBehavior);
    if (behavior != nullptr && behavior->isNumber() && behavior->number == 1) {
        if (!log.empty()) log += "; ";
        log += "eye_behavior 1 taken out (v1, the eyes as up to 0.7.5, was removed in 0.10)";
    }
    std::vector<std::pair<std::string, JsonValue>>& members = root.members;
    members.erase(std::remove_if(members.begin(), members.end(),
                                 [](const auto& member) { return member.first == key::kRemovedEyeBehavior; }),
                  members.end());
    return true;
}

bool configNeedsMigration(const JsonValue& root) {
    if (root.type != JsonValue::Type::Object) return false;
    const JsonValue* version = root.get(key::kVersion);
    const bool current = version != nullptr && version->isNumber() && version->number >= kConfigVersion;
    return root.get(key::kLidWiden) == nullptr || !current || snapIsShare(root) || hasRemovedSettings(root);
}

WidenState widenState(const SettingsView& view) {
    // frameeyeosc's WIDEN_LOW / WIDEN_NORMAL / WIDEN_HIGH starts and WIDEN_ROOM_LIMIT
    constexpr double kWidenStart[4] = {NAN, 0.10, 0.07, 0.04};
    constexpr double kWidenRoomLimit = 0.97;
    WidenState state;
    const std::string mode = view.text(key::kLidWiden);
    for (int i = 0; i < 4; ++i) {
        if (mode == kLidWidenModes[i]) state.mode = i;
    }
    const FitInConfig fit = fitInConfig(view);
    for (int eye = 0; eye < 2; ++eye) {
        state.fitted[eye] = fit.lidsFitted[eye];
        const double open = view.number(kLidFitKeys[eye][2]);
        state.room[eye] =
            state.fitted[eye] && state.mode > 0 && open + kWidenStart[state.mode] <= kWidenRoomLimit + 1e-9;
    }
    return state;
}

AutoRecenter autoRecenter(const ConfigFile& config) {
    const JsonValue* written = config.root.get(key::kAutoRecenter);
    if (written != nullptr && written->isBool()) return written->boolean ? AutoRecenter::Center : AutoRecenter::Off;
    return config.text(key::kAutoRecenter) == kAutoRecenterModes[0] ? AutoRecenter::Off : AutoRecenter::Center;
}

void applyFitValues(JsonValue& root, const gaze_fit::Values& values, gaze_fit::Mode mode) {
    root.set(key::kGazeOffsetX, JsonValue::makeNumber(values.offsetX));
    root.set(key::kGazeOffsetY, JsonValue::makeNumber(values.offsetY));
    // Each eye's pupil centre (both modes), and the whole fit's pupil map (written whatever gaze_source says)
    if (values.hasPupilCenter) {
        for (int eye = 0; eye < 2; ++eye) {
            for (int axis = 0; axis < 2; ++axis) {
                root.set(kPupilCenterKeys[eye][axis], JsonValue::makeNumber(values.pupilCenter[eye][axis]));
            }
        }
    }
    if (mode != gaze_fit::Mode::Full) return;
    if (values.hasPupilMap) {
        for (int eye = 0; eye < 2; ++eye) {
            const gaze_fit::PupilMap& map = values.pupilMap[eye];
            const double numbers[6] = {map.yaw[0], map.yaw[1], map.yaw[2], map.pitch[0], map.pitch[1], map.pitch[2]};
            for (int i = 0; i < 6; ++i) root.set(kPupilMapKeys[eye][i], JsonValue::makeNumber(numbers[i]));
        }
    }
    root.set(key::kGazeRollDeg, JsonValue::makeNumber(values.rollDeg));
    // Each eye's own sideways values aren't fitted any more: the shared ones count for both
    for (const char* name : {key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft, key::kGazeGainXRight}) {
        root.set(name, JsonValue::makeNull());
    }
    root.set(key::kGazeGainX, JsonValue::makeNumber(values.gainX));
    root.set(key::kGazeGainUp, JsonValue::makeNumber(values.gainUp));
    root.set(key::kGazeGainDown, JsonValue::makeNumber(values.gainDown));
    if (!values.hasLids) return;
    // An eye the fit didn't measure (Valve's openness stuck shut, the eye camera stood in) keeps its lid fit, whatever
    // it was (none too), and its scale
    for (int eye = 0; eye < 2; ++eye) {
        if (values.lidsKept[eye]) continue;
        const double readings[4] = {values.lidClosed[eye], values.lidUp[eye], values.lidOpen[eye], values.lidDown[eye]};
        for (int i = 0; i < 4; ++i) root.set(kLidFitKeys[eye][i], JsonValue::makeNumber(readings[i]));
    }
    // A fitted eye's scale fine-tunes the fit, so a tweak of the old fit starts over at 1.0
    if (!values.lidsKept[0]) root.set(key::kLidScaleLeft, JsonValue::makeNull());
    if (!values.lidsKept[1]) root.set(key::kLidScaleRight, JsonValue::makeNull());
}

std::vector<std::string> fitResetKeys() {
    std::vector<std::string> names = {key::kGazeOffsetX,     key::kGazeOffsetY,      key::kGazeGainX,
                                      key::kGazeGainUp,      key::kGazeGainDown,     key::kGazeRollDeg,
                                      key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft,
                                      key::kGazeGainXRight,  key::kLidScaleLeft,     key::kLidScaleRight};
    for (const auto& eye : kLidFitKeys) names.insert(names.end(), std::begin(eye), std::end(eye));
    for (const auto& eye : kPupilMapKeys) names.insert(names.end(), std::begin(eye), std::end(eye));
    for (const auto& eye : kPupilCenterKeys) names.insert(names.end(), std::begin(eye), std::end(eye));
    return names;
}

void applyGazeSource(JsonValue& root, const std::string& source, bool devTools) {
    root.set(key::kGazeSource, JsonValue::makeString(source));
    const JsonValue* compare = root.get(key::kGazeDebugDotsCompare);
    if (source == kGazeSources[0] && !devTools && compare != nullptr && compare->isBool() && compare->boolean) {
        root.set(key::kGazeDebugDotsCompare, JsonValue::makeBool(false));
    }
}

std::vector<std::string> eyeballMapFiles(const std::string& configPath) {
    const size_t slash = configPath.find_last_of('/');
    if (slash == std::string::npos) return {};
    const std::string dir = configPath.substr(0, slash + 1);
    return {dir + "eyeball_map", dir + "eyeball_map_pupil"};
}

void readCameraMaps(PanelModel& model) {
    const std::vector<std::string> files = eyeballMapFiles(model.configPath);
    for (size_t i = 0; i < 2; ++i) {
        struct stat info {};
        model.cameraMaps[i] = i < files.size() && ::stat(files[i].c_str(), &info) == 0 && S_ISREG(info.st_mode);
    }
}

bool gazeSourceMapReady(const PanelModel& model, const SettingsView& view, gaze_measure::GazeSource source) {
    using gaze_measure::GazeSource;
    if (source == GazeSource::Valve) return true;
    if (source == chosenGazeSource(view) && eyeballNow(view, model.status) == EyeballNow::NoMap) return false;
    return model.cameraMaps[source == GazeSource::Pupil ? 1 : 0];
}

std::vector<std::string> centerResetKeys() {
    std::vector<std::string> names = {key::kGazeOffsetX, key::kGazeOffsetY};
    for (const auto& eye : kPupilCenterKeys) names.insert(names.end(), std::begin(eye), std::end(eye));
    return names;
}

std::vector<std::string> centerCorrection(const SettingsView& view) {
    std::vector<std::string> names;
    for (const std::string& name : centerResetKeys()) {
        const SettingSpec* spec = findSetting(name);
        if (spec == nullptr || view.locked(name)) continue;
        const double value = view.number(name);
        if (std::isfinite(value) && std::fabs(value - spec->defaultNumber) > 1e-9) names.push_back(name);
    }
    return names;
}

void applyDefaults(JsonValue& root, const std::vector<std::string>& names) {
    for (const std::string& name : names) {
        const SettingSpec* spec = findSetting(name);
        if (spec != nullptr) root.set(name, defaultValue(*spec));
    }
}

FitInConfig fitInConfig(const SettingsView& view) {
    FitInConfig fit;
    gaze_fit::Values& v = fit.values;
    v.offsetX = view.number(key::kGazeOffsetX);
    v.offsetY = view.number(key::kGazeOffsetY);
    v.gainX = view.number(key::kGazeGainX);
    v.gainUp = view.number(key::kGazeGainUp);
    v.gainDown = view.number(key::kGazeGainDown);
    v.rollDeg = view.number(key::kGazeRollDeg);
    fit.gazeFitted = std::fabs(v.offsetX) > 1e-9 || std::fabs(v.offsetY) > 1e-9 || std::fabs(v.gainX - 1) > 1e-9 ||
                     std::fabs(v.gainUp - 1) > 1e-9 || std::fabs(v.gainDown - 1) > 1e-9 || std::fabs(v.rollDeg) > 1e-9;
    // The pupil map and centres as written (a re-center needs the map; the whole fit keeps them when it can't make new)
    v.hasPupilMap = pupilMapInConfig(view);
    if (v.hasPupilMap) {
        for (int eye = 0; eye < 2; ++eye) {
            for (int i = 0; i < 3; ++i) {
                v.pupilMap[eye].yaw[i] = view.number(kPupilMapKeys[eye][i]);
                v.pupilMap[eye].pitch[i] = view.number(kPupilMapKeys[eye][i + 3]);
            }
        }
    }
    for (int eye = 0; eye < 2; ++eye) {
        for (int axis = 0; axis < 2; ++axis) {
            const double center = view.number(kPupilCenterKeys[eye][axis]);
            v.pupilCenter[eye][axis] = std::isfinite(center) ? center : 0.0;
            v.hasPupilCenter = v.hasPupilCenter || std::isfinite(center);
        }
    }
    for (int eye = 0; eye < 2; ++eye) {
        double readings[4];
        bool all = true;
        for (int i = 0; i < 4; ++i) {
            readings[i] = view.number(kLidFitKeys[eye][i]);
            all &= std::isfinite(readings[i]);
        }
        fit.lidsFitted[eye] = all;
        if (!all) continue;
        v.lidClosed[eye] = readings[0];
        v.lidUp[eye] = readings[1];
        v.lidOpen[eye] = readings[2];
        v.lidDown[eye] = readings[3];
    }
    v.hasLids = fit.lidsFitted[0] && fit.lidsFitted[1];
    return fit;
}

void lidMarkBounds(const std::string& name, const SettingsView& view, double& low, double& high) {
    const double closed = view.number(key::kLidClosed);
    const double open = view.number(key::kLidOpen);
    const double widenStart = view.number(key::kLidWidenStart);
    const double wide = view.number(key::kLidWide);
    low = -1e9;
    high = 1e9;
    if (name == key::kLidClosed) {
        high = open - kLidGap;
    } else if (name == key::kLidOpen) {
        low = closed + kLidGap;
        high = widenStart;
    } else if (name == key::kLidWidenStart) {
        low = open;
        high = wide;
    } else if (name == key::kLidWide) {
        low = widenStart;
    }
    for (int eye = 0; eye < 2; ++eye) {
        for (int i = 0; i < 4; ++i) {
            if (name != kLidFitKeys[eye][i]) continue;
            const double closedReading = view.number(kLidFitKeys[eye][0]);
            if (i == 0) {
                double lowestOpen = 1e9;
                for (int j = 1; j < 4; ++j) lowestOpen = std::fmin(lowestOpen, view.number(kLidFitKeys[eye][j]));
                high = lowestOpen - gaze_fit::kMinLidRange;
            } else {
                low = closedReading + gaze_fit::kMinLidRange;
            }
        }
    }
}

std::string formatSetting(const std::string& name, double value) {
    if (!std::isfinite(value)) return "—";
    const SettingSpec* spec = findSetting(name);
    char text[32];
    std::snprintf(text, sizeof(text), "%.*f", spec != nullptr ? spec->decimals : 2, value);
    return text;
}

std::string formatPercent(double value) {
    if (!std::isfinite(value)) return "—";
    char text[32];
    std::snprintf(text, sizeof(text), "%ld%%", std::lround(value * 100.0));
    return text;
}

const char* const kGazeScaleKeys[2][2] = {{key::kGazeScaleLeft, key::kGazeScaleRight},
                                          {key::kGazeScaleUp, key::kGazeScaleDown}};

int gazeScalePair(const std::string& name) {
    for (int pair = 0; pair < 2; ++pair) {
        if (name == kGazeScaleKeys[pair][0] || name == kGazeScaleKeys[pair][1]) return pair;
    }
    return -1;
}

bool gazeScaleLinkShown(bool saved, double first, double second) {
    return saved && std::isfinite(first) && std::isfinite(second) && std::fabs(first - second) < 1e-9;
}

bool gazeScaleLinkUsable(const SettingsView& view, int pair) {
    if (pair < 0 || pair > 1) return false;
    return !view.locked(kGazeScaleKeys[pair][0]) && !view.locked(kGazeScaleKeys[pair][1]);
}

std::vector<SettingChange> gazeScaleStep(const SettingsView& view, const std::string& name, int direction,
                                         bool linked) {
    const int pair = gazeScalePair(name);
    const SettingSpec* spec = findSetting(name);
    if (pair < 0 || spec == nullptr || view.locked(name)) return {};
    const double current = view.number(name);
    const double next = stepValue(*spec, current, direction, -1e9, 1e9);
    const char* own = kGazeScaleKeys[pair][name == kGazeScaleKeys[pair][0] ? 0 : 1];
    const char* other = kGazeScaleKeys[pair][own == kGazeScaleKeys[pair][0] ? 1 : 0];
    std::vector<SettingChange> changes;
    if (std::fabs(next - current) >= 1e-12) changes.push_back({own, JsonValue::makeNumber(next)});
    if (linked && gazeScaleLinkUsable(view, pair) && std::fabs(view.number(other) - next) >= 1e-12) {
        changes.push_back({other, JsonValue::makeNumber(next)});
    }
    return changes;
}

std::vector<SettingChange> gazeScaleRelink(const SettingsView& view, int pair) {
    if (pair < 0 || pair > 1) return {};
    const char* first = kGazeScaleKeys[pair][0];
    const char* second = kGazeScaleKeys[pair][1];
    const double value = view.number(first);
    if (view.locked(second) || !std::isfinite(value) || std::fabs(view.number(second) - value) < 1e-12) return {};
    return {{second, JsonValue::makeNumber(value)}};
}

std::string hostOfTarget(const std::string& target) {
    if (target.empty()) return "";
    if (target[0] == '[') {
        const size_t close = target.find(']');
        return close == std::string::npos ? "" : target.substr(1, close - 1);
    }
    const size_t colon = target.find_last_of(':');
    return colon == std::string::npos ? target : target.substr(0, colon);
}

int portOfTarget(const std::string& target) {
    const size_t colon = target.find_last_of(':');
    if (colon == std::string::npos || colon + 1 >= target.size()) return 0;
    const std::string port = target.substr(colon + 1);
    if (port.size() > 5 || port.find_first_not_of("0123456789") != std::string::npos) return 0;
    const int value = std::stoi(port);
    return value >= 1 && value <= 65535 ? value : 0;
}

extras::List extrasList(const PanelModel& model) {
    const SettingsView view(model);
    if (view.locked(key::kExtraOutputs)) return extras::readList(model.status.effective.get(key::kExtraOutputs), true);
    return extras::readList(model.config.root.get(key::kExtraOutputs));
}

bool activeTypeRowShown(const std::string& output, const extras::List& list) {
    // (VRChat directly: whatever isn't LiveLink or FrameEyeOSC, as the Output tab draws it)
    if (output != kOutputLivelink && output != kOutputModule) return true;
    for (const extras::Entry& entry : list.entries) {
        if (entry.index < extras::kMax && entry.format == extras::kOsc) return true;
    }
    return false;
}

extras::Taken extrasTaken(const PanelModel& model) {
    const SettingsView view(model);
    const EyeStatus& s = model.status;
    extras::Taken taken;
    const bool live = s.running && !s.target.empty();
    if (live && s.targetMode == "auto") taken.steamLink = hostOfTarget(s.target);
    if (live) {
        taken.mainHost = hostOfTarget(s.target);
    } else {
        const std::string host = view.text(key::kHost);
        taken.mainHost = extras::hostKey(host.empty() ? std::string(extras::kHostAuto) : host, taken);
    }
    taken.mainPort = live && portOfTarget(s.target) > 0 ? portOfTarget(s.target) : view.port();
    if (s.running && !s.pupilTarget.empty()) {
        taken.pupilHost = hostOfTarget(s.pupilTarget);
        taken.pupilPort = portOfTarget(s.pupilTarget);
    }
    return taken;
}

std::string updateNotes(const frame_updater::UpdateStatus& update, Language language) {
    if (update.state != frame_updater::UpdateState::Available || update.backToStable) return "";
    if (language == Language::Ja && !update.notesJa.empty()) return update.notesJa;
    return update.notes;
}

bool updateNotice(const frame_updater::UpdateStatus& update) {
    switch (update.state) {
        case frame_updater::UpdateState::Available: return !update.backToStable;
        case frame_updater::UpdateState::Installing:
        case frame_updater::UpdateState::Installed: return true;
        default: return false;
    }
}

TestVersionView testVersionView(const frame_updater::UpdateStatus& update, bool betaOn) {
    TestVersionView view;
    view.using_ = frame_updater::isPrerelease(update.current);
    view.keepHint = !betaOn && view.using_;
    view.offered = update.state == frame_updater::UpdateState::Available && update.prerelease;
    view.back = update.state == frame_updater::UpdateState::Available && update.backToStable;
    // Only off (on, the update row itself says so), and only for a version newer than the running one
    view.badge = !betaOn && !update.testVersion.empty() &&
                 frame_updater::compareVersions(update.testVersion, update.current) > 0;
    return view;
}

CameraUse cameraUse(const EyeStatus& status, bool cameraLids, bool warming) {
    const CameraStatus& c = status.camera;
    if (!status.running || !c.known) return CameraUse::Unknown;
    if (c.used[0] && c.used[1]) return CameraUse::Both;
    if (c.used[0]) return CameraUse::Left;
    if (c.used[1]) return CameraUse::Right;
    if (!cameraLids) return CameraUse::Off;
    if (!c.present) return CameraUse::NoCamera;
    // A baseline for this wear: calibrated (bit 0) or learned by eyecam-rec itself (bit 2)
    if ((c.calibState & (1 | 4)) == 0) return warming ? CameraUse::Warming : CameraUse::NotCalibrated;
    if (!c.error.empty()) return CameraUse::Error;
    return CameraUse::Valve;
}

bool lidsFromCameras(const EyeStatus& status) {
    return status.running && status.camera.used[0] && status.camera.used[1];
}

bool cameraHalfLids(const EyeStatus& status) {
    return (status.camera.calibState & (2 | 4)) == (2 | 4);
}

WidenSlider widenSlider(const SettingsView& view, const EyeStatus& status) {
    WidenSlider slider;
    const bool used[2] = {status.running && status.camera.used[0], status.running && status.camera.used[1]};
    if (used[0] && used[1]) {
        slider.control = WidenControl::Camera;
        return slider;
    }
    if (used[0] || used[1]) {
        slider.control = WidenControl::Mixed;
    } else if (status.running && status.opennessSaturated) {
        slider.control = WidenControl::Saturated;
        return slider;
    }
    // lid_widen reaches only fitted eyes: one on Valve's values without a fit widens by lid_widen_start / lid_wide
    const WidenState widen = widenState(view);
    for (int eye = 0; eye < 2; ++eye) {
        if (!used[eye] && !widen.fitted[eye]) slider.unfittedNote = true;
    }
    return slider;
}

int widenLevelAt(double value) {
    if (!std::isfinite(value)) return 2;
    return static_cast<int>(std::lround(std::clamp(value, 0.0, 1.0) * 3));
}

double widenStop(int level) {
    return std::clamp(level, 0, 3) / 3.0;
}

bool warmingShown(bool warming, CameraUse use) {
    return warming && use != CameraUse::NoCamera;
}

bool learnedShown(bool learned, bool live, CameraUse use) {
    return learned && live && use != CameraUse::NoCamera;
}

bool relearnUse(CameraUse use) {
    return use == CameraUse::Both || use == CameraUse::Left || use == CameraUse::Right || use == CameraUse::Warming;
}

double helpBoxHeight(int rows) {
    return 40 + rows * 30;
}

int helpRows(double top, double bottom) {
    int rows = 3;
    while (rows > 0 && top + helpBoxHeight(rows) > bottom) --rows;
    return rows;
}

CameraLine cameraLine(CameraUse use, bool warming, bool live, bool locked, bool vrchat) {
    switch (use) {
        case CameraUse::Both: return vrchat ? CameraLine::BothVrchat : CameraLine::Both;
        case CameraUse::Left: return CameraLine::Left;
        case CameraUse::Right: return CameraLine::Right;
        case CameraUse::Off: return CameraLine::Off;
        default: break;
    }
    if (!live) return CameraLine::Reason;
    if (warmingShown(warming, use)) return CameraLine::Warming;
    if (!locked) return CameraLine::PutOn;
    return CameraLine::Reason;
}

CameraBrief cameraBrief(const EyeStatus& status, bool cameraLids, bool warming) {
    switch (cameraUse(status, cameraLids, warming)) {
        case CameraUse::Both: return CameraBrief::Both;
        case CameraUse::Left: return CameraBrief::Left;
        case CameraUse::Right: return CameraBrief::Right;
        case CameraUse::Off: return CameraBrief::Off;
        case CameraUse::Warming: return CameraBrief::Warming;
        default: break;
    }
    // (frameeyeosc not running says nothing about the switch: off is still off)
    return cameraLids ? CameraBrief::Waiting : CameraBrief::Off;
}

bool pupilsRowShown(const std::string& output, bool camera) {
    return output == kOutputLivelink && camera;
}

bool pupilsLineShown(const std::string& output, bool camera) {
    return !camera && (output == kOutputVrchat || output == kOutputLivelink || output == kOutputModule);
}

void noteSpawnResult(PanelModel& model, bool modulePage, const std::string& error) {
    (modulePage ? model.moduleLinkError : model.eyecam.spawnError) = error;
}

bool moduleLinkErrorShown(const std::string& output, const std::string& error) {
    return output == kOutputModule && !error.empty();
}

PupilBitsRow pupilBitsRow(const std::string& output, bool camera, bool pupilsToVrchat) {
    const bool livelink = output == kOutputLivelink;
    if (!camera || (output != kOutputVrchat && !livelink)) return PupilBitsRow::Hidden;
    if (livelink && !pupilsToVrchat) return PupilBitsRow::Greyed;
    return PupilBitsRow::Usable;
}

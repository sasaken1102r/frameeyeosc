// Tests for the panel's shared rules (model.cpp): what an eye fit writes and what "Reset" clears, which re-wear fit
// auto_recenter asks for, the output types behind the destination cards, the gaze presets and their migration,
// status.json's source_error, dominant_eye and openness_saturated, and which summary of a new release is shown, and
// "Other apps" (extras.h: reading extra_outputs, the address kinds, the add / change flow's draft, writing the list
// back without touching what it doesn't change, a destination repeated, status.json's extras). Built with the panel
// as model-test; exits non-zero on failure.
#include "model.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <string>

namespace {

int gFailures = 0;

/**
 * Record a failed check.
 * @param ok the check
 * @param what what was checked
 * @param line where
 */
void check(bool ok, const char* what, int line) {
    if (ok) return;
    ++gFailures;
    std::fprintf(stderr, "FAILED line %d: %s\n", line, what);
}

#define CHECK(condition) check((condition), #condition, __LINE__)

/**
 * A config root with a fit and a per-eye scale tweak already in it.
 * @return the root object
 */
JsonValue tweakedRoot() {
    JsonValue root;
    root.type = JsonValue::Type::Object;
    root.set(key::kLidScaleLeft, JsonValue::makeNumber(1.1));
    root.set(key::kLidScaleRight, JsonValue::makeNumber(0.69));
    for (const auto& eye : kLidFitKeys) {
        for (const char* name : eye) root.set(name, JsonValue::makeNumber(0.5));
    }
    return root;
}

/**
 * A number in the root, or NaN when it is null or missing.
 * @param root the root object
 * @param name the key
 * @return the number
 */
double numberIn(const JsonValue& root, const char* name) {
    const JsonValue* value = root.get(name);
    return value != nullptr && value->isNumber() ? value->number : NAN;
}

/**
 * A measured eye fit.
 * @param lids whether it measured the eyelids
 * @return the values
 */
gaze_fit::Values measured(bool lids) {
    gaze_fit::Values values;
    values.offsetX = 0.01;
    values.offsetY = -0.02;
    values.gainUp = 0.88;
    values.hasLids = lids;
    for (int eye = 0; eye < 2; ++eye) {
        values.lidClosed[eye] = 0.2;
        values.lidUp[eye] = 0.9;
        values.lidOpen[eye] = 0.85;
        values.lidDown[eye] = 0.7;
    }
    return values;
}

/** The whole fit clears the scale tweaks with the new lid readings; the re-wear fits leave them. */
void testFitResetsScales() {
    JsonValue full = tweakedRoot();
    applyFitValues(full, measured(true), gaze_fit::Mode::Full);
    CHECK(full.get(key::kLidScaleLeft) != nullptr && full.get(key::kLidScaleLeft)->isNull());
    CHECK(full.get(key::kLidScaleRight) != nullptr && full.get(key::kLidScaleRight)->isNull());
    CHECK(std::fabs(numberIn(full, key::kLidFitOpenLeft) - 0.85) < 1e-9);

    // Without eyelid readings the old lid fit stays, and so do its tweaks
    JsonValue gazeOnly = tweakedRoot();
    applyFitValues(gazeOnly, measured(false), gaze_fit::Mode::Full);
    CHECK(std::fabs(numberIn(gazeOnly, key::kLidScaleRight) - 0.69) < 1e-9);
    CHECK(std::fabs(numberIn(gazeOnly, key::kLidFitOpenLeft) - 0.5) < 1e-9);

    JsonValue rewear = tweakedRoot();
    applyFitValues(rewear, measured(true), gaze_fit::Mode::Center);
    CHECK(std::fabs(numberIn(rewear, key::kLidScaleLeft) - 1.1) < 1e-9);
    CHECK(std::fabs(numberIn(rewear, key::kLidScaleRight) - 0.69) < 1e-9);
    CHECK(std::fabs(numberIn(rewear, key::kLidFitOpenLeft) - 0.5) < 1e-9);
    CHECK(std::fabs(numberIn(rewear, key::kGazeOffsetX) - 0.01) < 1e-9);
    // Re-centering writes the zero point only: no tilt, no gains
    CHECK(std::isnan(numberIn(rewear, key::kGazeRollDeg)) && std::isnan(numberIn(rewear, key::kGazeGainUp)));

    // An eye the fit didn't measure (Valve's openness stuck shut, the eye camera stood in) keeps its lid fit and
    // scale; the other eye is written as usual
    JsonValue kept = tweakedRoot();
    gaze_fit::Values rightKept = measured(true);
    rightKept.lidsKept[1] = true;
    rightKept.lidOpen[1] = 0.0;
    applyFitValues(kept, rightKept, gaze_fit::Mode::Full);
    CHECK(kept.get(key::kLidScaleLeft) != nullptr && kept.get(key::kLidScaleLeft)->isNull());
    CHECK(std::fabs(numberIn(kept, key::kLidScaleRight) - 0.69) < 1e-9);
    CHECK(std::fabs(numberIn(kept, key::kLidFitOpenLeft) - 0.85) < 1e-9);
    for (const char* name : kLidFitKeys[1]) CHECK(std::fabs(numberIn(kept, name) - 0.5) < 1e-9);
    // ...and an eye without a lid fit stays without one
    JsonValue none;
    none.type = JsonValue::Type::Object;
    applyFitValues(none, rightKept, gaze_fit::Mode::Full);
    for (const char* name : kLidFitKeys[1]) CHECK(none.get(name) == nullptr);
    CHECK(none.get(key::kLidScaleRight) == nullptr && std::fabs(numberIn(none, key::kLidFitClosedLeft) - 0.2) < 1e-9);
    // So the Eye fit tab has the left eye's lid fit only (its card says the gaze and the left eyelid; see fitCardLine), and
    // the left eye alone takes lid_widen
    PanelModel oneEye;
    oneEye.config.exists = true;
    oneEye.config.root = none;
    const FitInConfig fitted = fitInConfig(SettingsView(oneEye));
    CHECK(fitted.lidsFitted[0] && !fitted.lidsFitted[1] && !fitted.values.hasLids);
    CHECK(std::fabs(fitted.values.lidOpen[0] - 0.85) < 1e-9 && std::fabs(fitted.values.lidDown[0] - 0.7) < 1e-9);
    const WidenState widen = widenState(SettingsView(oneEye));
    CHECK(widen.fitted[0] && !widen.fitted[1] && !widen.room[1]);
}

/** The whole fit writes the zero point, the up gain, 1 sideways and down, no tilt, and takes each eye's own x out. */
void testFitWritesPolicy() {
    JsonValue root;
    root.type = JsonValue::Type::Object;
    root.set(key::kGazeRollDeg, JsonValue::makeNumber(6.7));
    root.set(key::kGazeGainX, JsonValue::makeNumber(0.93));
    root.set(key::kGazeGainDown, JsonValue::makeNumber(0.88));
    root.set(key::kGazeOffsetXLeft, JsonValue::makeNumber(0.031));
    root.set(key::kGazeOffsetXRight, JsonValue::makeNumber(-0.006));
    root.set(key::kGazeGainXLeft, JsonValue::makeNumber(0.95));
    root.set(key::kGazeGainXRight, JsonValue::makeNumber(0.9));
    JsonValue rewear = root;
    applyFitValues(root, measured(true), gaze_fit::Mode::Full);
    CHECK(numberIn(root, key::kGazeRollDeg) == 0.0 && numberIn(root, key::kGazeGainX) == 1.0);
    CHECK(numberIn(root, key::kGazeGainDown) == 1.0 && std::fabs(numberIn(root, key::kGazeGainUp) - 0.88) < 1e-9);
    CHECK(std::fabs(numberIn(root, key::kGazeOffsetY) + 0.02) < 1e-9);
    for (const char* name : {key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft, key::kGazeGainXRight}) {
        CHECK(root.get(name) != nullptr && root.get(name)->isNull());
    }
    // Re-centering leaves whatever else is there (set by hand) alone
    applyFitValues(rewear, measured(true), gaze_fit::Mode::Center);
    CHECK(numberIn(rewear, key::kGazeRollDeg) == 6.7 && numberIn(rewear, key::kGazeGainXLeft) == 0.95);
    // What the Eye fit tab shows of it
    PanelModel model;
    model.config.exists = true;
    model.config.root = root;
    const FitInConfig fit = fitInConfig(SettingsView(model));
    CHECK(fit.gazeFitted && fit.values.hasLids && std::fabs(fit.values.gainUp - 0.88) < 1e-9);
    CHECK(fit.values.gainX == 1.0 && fit.values.gainDown == 1.0 && fit.values.rollDeg == 0.0);
}

/** "Reset" clears the scales along with the fit. */
void testResetClearsScales() {
    const std::vector<std::string> keys = fitResetKeys();
    const auto has = [&](const char* name) { return std::find(keys.begin(), keys.end(), name) != keys.end(); };
    CHECK(has(key::kLidScaleLeft) && has(key::kLidScaleRight));
    CHECK(has(key::kGazeOffsetX) && has(key::kGazeRollDeg) && has(key::kGazeGainXRight));
    for (const auto& eye : kLidFitKeys) {
        for (const char* name : eye) CHECK(has(name));
    }
    // The pupil map and centres too; gaze_source stays (a choice, not a fit)
    for (const auto& eye : kPupilMapKeys) {
        for (const char* name : eye) CHECK(has(name));
    }
    for (const auto& eye : kPupilCenterKeys) {
        for (const char* name : eye) CHECK(has(name));
    }
    CHECK(!has(key::kGazeSource));
    // The eyeball's maps are files of frameeyeosc's next to config.json, both inputs' (removed by the caller)
    CHECK((eyeballMapFiles("/home/u/.config/frameeyeosc/config.json") ==
           std::vector<std::string> {"/home/u/.config/frameeyeosc/eyeball_map", "/home/u/.config/frameeyeosc/eyeball_map_pupil"}));
    CHECK(eyeballMapFiles("config.json").empty());
}

/** A made-up result with a pupil map and centres (synthetic numbers). */
gaze_fit::Values withPupilMap(gaze_fit::Values values) {
    values.hasPupilMap = true;
    values.hasPupilCenter = true;
    for (int eye = 0; eye < 2; ++eye) {
        for (int i = 0; i < 3; ++i) {
            values.pupilMap[eye].yaw[i] = 100.0 * eye + 10.0 * i + 1.0;
            values.pupilMap[eye].pitch[i] = -(100.0 * eye + 10.0 * i + 2.0);
        }
        values.pupilCenter[eye][0] = 0.5 + eye;
        values.pupilCenter[eye][1] = -0.25 - eye;
    }
    return values;
}

/**
 * Whatever pupil map or centres the fits can write passes frameeyeosc's config check: made-up captures with pupil pairs
 * anywhere (also far off and nearly still), each fit's values written to config.json text and read back, and every
 * pupil key within the core's ranges (src/config.rs: constants 360, slopes 10000, centres 45; written out here as the
 * core has them, not taken from gaze_fit.h).
 */
void testPupilWritesPassTheCore() {
    unsigned state = 12345;
    // A made-up number in [low, high)
    const auto next = [&state](double low, double high) {
        state = state * 1103515245u + 12345u;
        return low + (high - low) * ((state >> 8) & 0xffff) / 65536.0;
    };
    int maps = 0;
    int centers = 0;
    int refused = 0;
    for (int run = 0; run < 4000; ++run) {
        // Each eye's pupil pair where a made-up eye puts it for its direction to each dot: moving a random amount per
        // degree (some hardly, some hugely), about a random place (some far off), half a degree of noise, now and then
        // a wild pair; the re-center capture with the headset shifted up to 30 degrees
        const double size = std::pow(10.0, next(-4.5, -0.5));
        const double base[2] = {next(-3, 3), next(-3, 3)};
        const double shift[2] = {next(-30, 30), next(-30, 30)};
        gaze_fit::Measured points[gaze_fit::kPointCount];
        gaze_fit::Measured recenter;
        const auto pupils = [&](gaze_fit::Measured& m, gaze_fit::Point point, const double by[2]) {
            for (int eye = 0; eye < 2; ++eye) {
                double direction[2];
                gaze_fit::eyeDirection(gaze_fit::target(point), eye, 0.064, direction);
                m.hasPupil[eye] = true;
                m.pupilFresh[eye] = 140;
                for (int k = 0; k < 2; ++k) {
                    const double wild = next(0, 1) < 0.02 ? next(-50, 50) : 0.0;
                    m.pupil[eye][k] = base[k] + size * (direction[k] - by[k] + next(-0.5, 0.5)) + wild;
                }
            }
        };
        const double none[2] = {0.0, 0.0};
        for (gaze_fit::Point point : {gaze_fit::Point::Center, gaze_fit::Point::Up, gaze_fit::Point::Down,
                                      gaze_fit::Point::Left, gaze_fit::Point::Right}) {
            pupils(points[static_cast<int>(point)], point, none);
        }
        pupils(recenter, gaze_fit::Point::Center, shift);
        gaze_fit::Values values;
        double rms[2];
        std::string why;
        if (gaze_fit::fitPupilMaps(points, 0.064, values.pupilMap, rms, why)) {
            values.hasPupilMap = true;
            ++maps;
        } else {
            ++refused;
            // A map as an old one might be, for the centre alone
            for (int eye = 0; eye < 2; ++eye) {
                values.pupilMap[eye] = {{next(-360, 360), next(-1e4, 1e4), next(-1e4, 1e4)},
                                        {next(-360, 360), next(-1e4, 1e4), next(-1e4, 1e4)}};
            }
        }
        if (gaze_fit::pupilCenters(recenter, values.pupilMap, 0.064,
                                   values.pupilCenter, why)) {
            values.hasPupilCenter = true;
            ++centers;
        }
        JsonValue root;
        root.type = JsonValue::Type::Object;
        applyFitValues(root, values, gaze_fit::Mode::Full);
        JsonValue back;
        std::string error;
        CHECK(parseJson(writeJson(root), back, error));
        for (const auto& eye : kPupilMapKeys) {
            for (int i = 0; i < 6; ++i) {
                const JsonValue* value = back.get(eye[i]);
                if (value == nullptr) continue;
                CHECK(value->isNumber() && std::isfinite(value->number));
                CHECK(std::fabs(value->number) <= (i % 3 == 0 ? 360.0 : 10000.0));
            }
        }
        for (const auto& eye : kPupilCenterKeys) {
            for (const char* name : eye) {
                const JsonValue* value = back.get(name);
                if (value != nullptr) CHECK(value->isNumber() && std::fabs(value->number) <= 45.0);
            }
        }
    }
    // Both kinds of run happened, so the test means something (seen: 1161 maps, 2839 refused, 454 centres)
    CHECK(maps > 100 && refused > 100 && centers > 100 && centers < 4000);
}

/** What the pupil map and centres do in config.json: written by the fits, read back, taken out by Reset / Clear. */
void testPupilKeys() {
    // Every key is in the settings table (Reset all and the checks know it), the map's as nullable numbers
    CHECK(findSetting(key::kGazeSource) != nullptr && findSetting(key::kGazeSource)->type == SettingType::String);
    CHECK(std::string(findSetting(key::kGazeSource)->defaultText) == kGazeSources[0]);
    for (const auto& eye : kPupilMapKeys) {
        for (const char* name : eye) CHECK(findSetting(name) != nullptr && findSetting(name)->type == SettingType::NullableNumber);
    }
    for (const auto& eye : kPupilCenterKeys) {
        for (const char* name : eye) CHECK(findSetting(name) != nullptr && findSetting(name)->type == SettingType::NullableNumber);
    }
    // The extra debug dot's switch: off by default, as in frameeyeosc
    CHECK(findSetting(key::kGazeDebugDotsCompare) != nullptr &&
          findSetting(key::kGazeDebugDotsCompare)->type == SettingType::Bool &&
          findSetting(key::kGazeDebugDotsCompare)->defaultNumber == 0);
    // Valve's raw dot's switch: the panel's own, off by default
    CHECK(findSetting(key::kGazeDebugDotsValveRaw) != nullptr &&
          findSetting(key::kGazeDebugDotsValveRaw)->type == SettingType::Bool &&
          findSetting(key::kGazeDebugDotsValveRaw)->defaultNumber == 0);
    CHECK(std::string(key::kGazeDebugDotsValveRaw) == "gaze_debug_dots_valve_raw");
    // ...with the limits frameeyeosc's config check has (gaze_fit.h's, which a core test compares with config.rs)
    for (const auto& eye : kPupilMapKeys) {
        for (int i = 0; i < 6; ++i) {
            const double limit = i % 3 == 0 ? gaze_fit::kPupilMapBaseLimit : gaze_fit::kPupilMapSlopeLimit;
            CHECK(findSetting(eye[i])->min == -limit && findSetting(eye[i])->max == limit);
        }
    }
    for (const auto& eye : kPupilCenterKeys) {
        for (const char* name : eye) {
            CHECK(findSetting(name)->min == -gaze_fit::kPupilCenterLimit && findSetting(name)->max == gaze_fit::kPupilCenterLimit);
        }
    }
    // A whole fit writes the map and the centres; a re-center only the centres; a fit without them neither
    JsonValue root;
    root.type = JsonValue::Type::Object;
    applyFitValues(root, withPupilMap(measured(true)), gaze_fit::Mode::Full);
    CHECK(numberIn(root, key::kPupilYawLeft) == 1.0 && numberIn(root, key::kPupilPitchVRight) == -122.0);
    CHECK(numberIn(root, key::kPupilYawURight) == 111.0 && numberIn(root, key::kPupilCenterPitchRight) == -1.25);
    PanelModel model;
    model.config.exists = true;
    model.config.root = root;
    CHECK(pupilMapInConfig(SettingsView(model)));
    const FitInConfig fit = fitInConfig(SettingsView(model));
    CHECK(fit.values.hasPupilMap && fit.values.pupilMap[1].pitch[2] == -122.0 && fit.values.hasPupilCenter);
    CHECK(fit.values.pupilCenter[0][0] == 0.5 && fit.values.pupilCenter[1][1] == -1.25);
    gaze_fit::Values recentered = withPupilMap(measured(false));
    recentered.hasPupilMap = false;
    recentered.pupilCenter[0][0] = 3.0;
    JsonValue rewear = root;
    applyFitValues(rewear, recentered, gaze_fit::Mode::Center);
    CHECK(numberIn(rewear, key::kPupilCenterYawLeft) == 3.0 && numberIn(rewear, key::kPupilYawLeft) == 1.0);
    // Even with a map in its values, a re-center leaves the map alone
    JsonValue other = root;
    gaze_fit::Values changed = withPupilMap(measured(false));
    changed.pupilMap[0].yaw[0] = 77.0;
    applyFitValues(other, changed, gaze_fit::Mode::Center);
    CHECK(numberIn(other, key::kPupilYawLeft) == 1.0);
    JsonValue plain;
    plain.type = JsonValue::Type::Object;
    applyFitValues(plain, measured(true), gaze_fit::Mode::Full);
    CHECK(plain.get(key::kPupilYawLeft) == nullptr && plain.get(key::kPupilCenterYawLeft) == nullptr);
    // Half a map is no map
    model.config.root.set(key::kPupilPitchULeft, JsonValue::makeNull());
    CHECK(!pupilMapInConfig(SettingsView(model)) && !fitInConfig(SettingsView(model)).values.hasPupilMap);
    // "Clear center correction": the pupil centres back to null with the zero point, the map stays
    model.config.root = rewear;
    const std::vector<std::string> clear = centerCorrection(SettingsView(model));
    CHECK(std::find(clear.begin(), clear.end(), key::kPupilCenterYawLeft) != clear.end());
    JsonValue cleared = rewear;
    applyDefaults(cleared, clear);
    CHECK(cleared.get(key::kPupilCenterYawLeft)->isNull() && cleared.get(key::kPupilCenterPitchRight)->isNull());
    CHECK(numberIn(cleared, key::kPupilYawLeft) == 1.0);
    // "Reset": all of them back to null, gaze_source as it was
    cleared.set(key::kGazeSource, JsonValue::makeString("pupil"));
    applyDefaults(cleared, fitResetKeys());
    CHECK(cleared.get(key::kPupilYawLeft)->isNull() && cleared.get(key::kPupilPitchVRight)->isNull());
    CHECK(cleared.get(key::kPupilCenterYawLeft)->isNull() && cleared.get(key::kGazeSource)->text == "pupil");
}

/**
 * "Clear center correction": exactly the keys a re-center writes (the zero point), back to 0; ones at 0 and locked
 * ones left out; the gains, the tilt, each eye's own values, the lid fit and the lid scales untouched.
 */
void testCenterReset() {
    const std::vector<std::string> all = centerResetKeys();
    CHECK(all == std::vector<std::string>({key::kGazeOffsetX, key::kGazeOffsetY, key::kPupilCenterYawLeft,
                                           key::kPupilCenterPitchLeft, key::kPupilCenterYawRight,
                                           key::kPupilCenterPitchRight}));
    // The same keys a re-center with a pupil map writes, no more; without one, only the zero point
    const std::vector<std::string> keys = {key::kGazeOffsetX, key::kGazeOffsetY};
    JsonValue withPupil;
    withPupil.type = JsonValue::Type::Object;
    applyFitValues(withPupil, withPupilMap(measured(true)), gaze_fit::Mode::Center);
    std::vector<std::string> pupilNames;
    for (const auto& member : withPupil.members) pupilNames.push_back(member.first);
    std::sort(pupilNames.begin(), pupilNames.end());
    std::vector<std::string> allSorted = all;
    std::sort(allSorted.begin(), allSorted.end());
    CHECK(pupilNames == allSorted);
    JsonValue written;
    written.type = JsonValue::Type::Object;
    applyFitValues(written, measured(true), gaze_fit::Mode::Center);
    std::vector<std::string> names;
    for (const auto& member : written.members) names.push_back(member.first);
    std::sort(names.begin(), names.end());
    std::vector<std::string> sorted = keys;
    std::sort(sorted.begin(), sorted.end());
    CHECK(names == sorted);

    // A config after a whole fit, a re-center and some hand-set values
    JsonValue fitted = tweakedRoot();
    applyFitValues(fitted, measured(true), gaze_fit::Mode::Full);
    applyFitValues(fitted, measured(false), gaze_fit::Mode::Center);
    fitted.set(key::kGazeRollDeg, JsonValue::makeNumber(2.5));
    fitted.set(key::kGazeGainX, JsonValue::makeNumber(0.9));
    fitted.set(key::kGazeOffsetXLeft, JsonValue::makeNumber(0.03));
    fitted.set(key::kLidScaleLeft, JsonValue::makeNumber(1.2));
    PanelModel model;
    model.config.exists = true;
    model.config.root = fitted;
    CHECK(centerCorrection(SettingsView(model)) == keys);
    JsonValue cleared = fitted;
    applyDefaults(cleared, centerCorrection(SettingsView(model)));
    CHECK(numberIn(cleared, key::kGazeOffsetX) == 0.0 && numberIn(cleared, key::kGazeOffsetY) == 0.0);
    // ...everything else as it was, in the same order
    CHECK(cleared.members.size() == fitted.members.size());
    for (size_t i = 0; i < fitted.members.size() && i < cleared.members.size(); ++i) {
        const std::string& name = fitted.members[i].first;
        CHECK(cleared.members[i].first == name);
        if (name == key::kGazeOffsetX || name == key::kGazeOffsetY) continue;
        const JsonValue& before = fitted.members[i].second;
        const JsonValue& after = cleared.members[i].second;
        CHECK(before.type == after.type && (!before.isNumber() || before.number == after.number));
    }
    CHECK(numberIn(cleared, key::kGazeGainUp) == 0.88 && numberIn(cleared, key::kGazeRollDeg) == 2.5);
    CHECK(numberIn(cleared, key::kGazeGainX) == 0.9 && numberIn(cleared, key::kGazeOffsetXLeft) == 0.03);
    CHECK(numberIn(cleared, key::kLidScaleLeft) == 1.2 && numberIn(cleared, key::kLidFitOpenLeft) == 0.85);
    // The fit is still a gaze fit (so re-centering when put on goes on), only without its zero point
    model.config.root = cleared;
    const FitInConfig after = fitInConfig(SettingsView(model));
    CHECK(after.gazeFitted && after.values.offsetX == 0.0 && after.values.offsetY == 0.0 && after.values.hasLids);
    // Nothing more to clear
    CHECK(centerCorrection(SettingsView(model)).empty());

    // Only the one that isn't 0
    PanelModel oneAxis;
    oneAxis.config.exists = true;
    oneAxis.config.root.type = JsonValue::Type::Object;
    oneAxis.config.root.set(key::kGazeOffsetY, JsonValue::makeNumber(-0.04));
    CHECK(centerCorrection(SettingsView(oneAxis)) == std::vector<std::string>({key::kGazeOffsetY}));
    // Nothing set: nothing to clear
    PanelModel none;
    none.config.exists = true;
    none.config.root.type = JsonValue::Type::Object;
    CHECK(centerCorrection(SettingsView(none)).empty());
    // Locked on frameeyeosc's command line: left out (both locked: nothing to clear)
    PanelModel locked = model;
    locked.config.root = fitted;
    locked.status.running = true;  // (a lock counts only while frameeyeosc runs)
    locked.status.locked = {key::kGazeOffsetX};
    locked.status.effective.type = JsonValue::Type::Object;
    locked.status.effective.set(key::kGazeOffsetX, JsonValue::makeNumber(0.2));
    CHECK(centerCorrection(SettingsView(locked)) == std::vector<std::string>({key::kGazeOffsetY}));
    locked.status.locked = {key::kGazeOffsetX, key::kGazeOffsetY};
    locked.status.effective.set(key::kGazeOffsetY, JsonValue::makeNumber(0.1));
    CHECK(centerCorrection(SettingsView(locked)).empty());
    // A key outside the settings table is skipped
    JsonValue unknown;
    unknown.type = JsonValue::Type::Object;
    applyDefaults(unknown, {"no_such_key"});
    CHECK(unknown.members.empty());
}

/**
 * auto_recenter as written in a config.
 * @param value the value, or null for none
 * @return the kind
 */
AutoRecenter recenterOf(const JsonValue& value) {
    ConfigFile config;
    config.exists = true;
    config.root.type = JsonValue::Type::Object;
    if (!value.isNull()) config.root.set(key::kAutoRecenter, value);
    return autoRecenter(config);
}

/** Re-centering (the middle dot) is the default; "tilt" from before 0.7.7 reads as it. */
void testRecenterDefault() {
    CHECK(recenterOf(JsonValue::makeNull()) == AutoRecenter::Center);
    CHECK(recenterOf(JsonValue::makeString("center")) == AutoRecenter::Center);
    CHECK(recenterOf(JsonValue::makeString("tilt")) == AutoRecenter::Center);
    CHECK(recenterOf(JsonValue::makeString("off")) == AutoRecenter::Off);
    CHECK(recenterOf(JsonValue::makeString("sideways")) == AutoRecenter::Center);
    CHECK(recenterOf(JsonValue::makeBool(true)) == AutoRecenter::Center);
    CHECK(recenterOf(JsonValue::makeBool(false)) == AutoRecenter::Off);
    CHECK(std::string(kAutoRecenterModes[0]) == "off" && std::string(kAutoRecenterModes[1]) == "center");
    const SettingSpec* spec = findSetting(key::kAutoRecenter);
    CHECK(spec != nullptr && std::string(spec->defaultText) == "center");
}

/**
 * widenState for a made-up model: both eyes fitted with these straight-ahead readings.
 * @param left the left eye's open reading
 * @param right the right eye's
 * @param mode lid_widen
 * @return the state
 */
WidenState widenOf(double left, double right, const char* mode) {
    PanelModel model;
    model.config.exists = true;
    model.config.root.type = JsonValue::Type::Object;
    const double open[2] = {left, right};
    for (int eye = 0; eye < 2; ++eye) {
        const double readings[4] = {0.2, open[eye] + 0.01, open[eye], open[eye] - 0.1};
        for (int i = 0; i < 4; ++i) model.config.root.set(kLidFitKeys[eye][i], JsonValue::makeNumber(readings[i]));
    }
    if (mode != nullptr) model.config.root.set(key::kLidWiden, JsonValue::makeString(mode));
    return widenState(SettingsView(model));
}

/** Which eye can widen by itself, as frameeyeosc decides it. */
void testWidenState() {
    // One user's eyes: the left reads 0.945 straight ahead (no room), the right 0.835; "normal" by default
    WidenState s = widenOf(0.945, 0.835, nullptr);
    CHECK(s.mode == 2 && s.fitted[0] && s.fitted[1] && !s.room[0] && s.room[1]);
    // 0.90 + 0.07 is just within 0.97, 0.91 is not; "low" needs 0.87 or less, "high" 0.93
    s = widenOf(0.90, 0.91, "normal");
    CHECK(s.room[0] && !s.room[1]);
    s = widenOf(0.87, 0.88, "low");
    CHECK(s.mode == 1 && s.room[0] && !s.room[1]);
    s = widenOf(0.93, 0.94, "high");
    CHECK(s.mode == 3 && s.room[0] && !s.room[1]);
    // Off: nobody widens
    s = widenOf(0.8, 0.8, "off");
    CHECK(s.mode == 0 && !s.room[0] && !s.room[1]);
    // Not fitted: the setting doesn't apply
    PanelModel plain;
    plain.config.exists = true;
    plain.config.root.type = JsonValue::Type::Object;
    s = widenState(SettingsView(plain));
    CHECK(!s.fitted[0] && !s.fitted[1] && !s.room[0] && !s.room[1]);
    const SettingSpec* spec = findSetting(key::kLidWiden);
    CHECK(spec != nullptr && std::string(spec->defaultText) == "normal");
}

/**
 * widenSlider for a made-up model: frameeyeosc running with these eyes on the cameras.
 * @param left the left eye's lid from the cameras
 * @param right the right eye's
 * @param saturated a relaxed open eye reads 1.0 (SteamOS 0.4.3)
 * @param fitted which eyes have an eye fit (0 none, 1 left, 2 right, 3 both)
 * @param running frameeyeosc runs
 * @return the slider
 */
WidenSlider sliderOf(bool left, bool right, bool saturated, int fitted, bool running = true) {
    PanelModel model;
    model.config.exists = true;
    model.config.root.type = JsonValue::Type::Object;
    for (int eye = 0; eye < 2; ++eye) {
        if ((fitted & (1 << eye)) == 0) continue;
        const double readings[4] = {0.2, 0.86, 0.85, 0.75};
        for (int i = 0; i < 4; ++i) model.config.root.set(kLidFitKeys[eye][i], JsonValue::makeNumber(readings[i]));
    }
    model.status.running = running;
    model.status.camera.known = true;
    model.status.camera.used[0] = left;
    model.status.camera.used[1] = right;
    model.status.opennessSaturated = saturated;
    return widenSlider(SettingsView(model), model.status);
}

/** The Eyelids tab's one widening slider: the cameras, one camera and lid_widen, lid_widen, or nothing. */
void testWidenSlider() {
    // Both eyes on the cameras: their sensitivity, whatever the cap or the fit says
    for (const bool saturated : {false, true}) {
        for (int fitted = 0; fitted < 4; ++fitted) {
            const WidenSlider s = sliderOf(true, true, saturated, fitted);
            CHECK(s.control == WidenControl::Camera && !s.unfittedNote);
        }
    }
    // One eye: both (the cameras, and lid_widen for the other one), also on a capped SteamOS
    for (const bool saturated : {false, true}) {
        CHECK(sliderOf(true, false, saturated, 3).control == WidenControl::Mixed);
        CHECK(sliderOf(false, true, saturated, 3).control == WidenControl::Mixed);
    }
    // ...the note only when the Valve eye has no fit (the camera eye's fit doesn't matter)
    CHECK(!sliderOf(true, false, false, 2).unfittedNote);
    CHECK(sliderOf(true, false, false, 1).unfittedNote);
    CHECK(!sliderOf(false, true, false, 1).unfittedNote);
    CHECK(sliderOf(false, true, false, 2).unfittedNote);
    // Valve's values: lid_widen; the note while an eye has no fit
    CHECK(sliderOf(false, false, false, 3).control == WidenControl::Valve);
    CHECK(!sliderOf(false, false, false, 3).unfittedNote);
    for (const int fitted : {0, 1, 2}) {
        const WidenSlider s = sliderOf(false, false, false, fitted);
        CHECK(s.control == WidenControl::Valve && s.unfittedNote);
    }
    // A capped SteamOS without a camera: nothing (greyed), with or without a fit
    for (int fitted = 0; fitted < 4; ++fitted) {
        const WidenSlider s = sliderOf(false, false, true, fitted);
        CHECK(s.control == WidenControl::Saturated && !s.unfittedNote);
    }
    // frameeyeosc not running: nothing it reports counts (Valve's values, lid_widen)
    CHECK(sliderOf(true, true, true, 3, false).control == WidenControl::Valve);
    // The four stops and the level nearest a position
    for (int level = 0; level < 4; ++level) CHECK(widenLevelAt(widenStop(level)) == level);
    CHECK(widenStop(0) == 0.0 && widenStop(3) == 1.0);
    CHECK(widenLevelAt(0.0) == 0 && widenLevelAt(0.16) == 0 && widenLevelAt(0.17) == 1 && widenLevelAt(0.5) == 2);
    CHECK(widenLevelAt(0.83) == 2 && widenLevelAt(0.84) == 3 && widenLevelAt(1.0) == 3);
    CHECK(widenLevelAt(-1.0) == 0 && widenLevelAt(2.0) == 3 && widenLevelAt(NAN) == 2);
    // (the cameras' default 0.5 gives lid_widen's default, normal)
    CHECK(std::string(kLidWidenModes[widenLevelAt(0.5)]) == findSetting(key::kLidWiden)->defaultText);
}

/** Eyelid smoothing presets: medium is the defaults; values at none read as custom. */
void testLidPresets() {
    const LidPreset* presets = lidPresets();
    CHECK(findSetting(key::kLidMinCutoff)->defaultNumber == presets[1].minCutoff);
    CHECK(findSetting(key::kLidBeta)->defaultNumber == presets[1].beta);
    for (int i = 0; i + 1 < kLidPresetCount; ++i) {
        CHECK(presets[i].minCutoff > presets[i + 1].minCutoff && presets[i].beta > presets[i + 1].beta);
    }
    PanelModel model;
    model.config.exists = true;
    model.config.root.type = JsonValue::Type::Object;
    CHECK(matchingLidPreset(SettingsView(model)) == 1);
    for (int i = 0; i < kLidPresetCount; ++i) {
        model.config.root.set(key::kLidMinCutoff, JsonValue::makeNumber(presets[i].minCutoff));
        model.config.root.set(key::kLidBeta, JsonValue::makeNumber(presets[i].beta));
        CHECK(matchingLidPreset(SettingsView(model)) == i);
        // (each value one the steppers can reach)
        for (const char* name : {key::kLidMinCutoff, key::kLidBeta}) {
            const SettingSpec* spec = findSetting(name);
            const double value = numberIn(model.config.root, name);
            CHECK(value >= spec->min && value <= spec->max && snapValue(*spec, value) == value);
        }
    }
    model.config.root.set(key::kLidBeta, JsonValue::makeNumber(4.5));
    CHECK(matchingLidPreset(SettingsView(model)) == -1);
    // A slider's value onto the step grid, within the range
    const SettingSpec* sync = findSetting(key::kLidSync);
    CHECK(snapValue(*sync, 0.512) == 0.5 && snapValue(*sync, 0.53) == 0.55);
    CHECK(snapValue(*sync, -0.3) == 0.0 && snapValue(*sync, 1.7) == 1.0);
}

/** lid_open_snap as a share of the open reading (0.70-1.00) goes over to the sent eyelid, once. */
void testMigrateLidOpenSnap() {
    const auto withSnap = [](double snap) {
        JsonValue root;
        root.type = JsonValue::Type::Object;
        root.set(key::kLidWiden, JsonValue::makeString("normal"));
        root.set(key::kVersion, JsonValue::makeNumber(kConfigVersion, true));
        root.set(key::kLidOpenSnap, JsonValue::makeNumber(snap));
        return root;
    };
    const double cases[][2] = {{0.8, 0.53}, {0.85, 0.59}, {0.9, 0.64}, {0.95, 0.70}, {1.0, 0.75}};
    for (const auto& c : cases) {
        JsonValue root = withSnap(c[0]);
        std::string log;
        CHECK(configNeedsMigration(root));
        CHECK(migrateLidOpenSnap(root, log));
        CHECK(std::fabs(numberIn(root, key::kLidOpenSnap) - c[1]) < 1e-9);
        CHECK(log.find("lid_open_snap") != std::string::npos);
        // Once only
        CHECK(!configNeedsMigration(root) && !migrateLidOpenSnap(root, log));
    }
    // The new kind (0.70 and 0.75 included), none, and values never allowed: left alone
    for (const double snap : {0.0, 0.53, 0.7, 0.75, 1.2}) {
        JsonValue root = withSnap(snap);
        std::string log;
        CHECK(!configNeedsMigration(root) && !migrateLidOpenSnap(root, log));
        CHECK(numberIn(root, key::kLidOpenSnap) == snap);
    }
    // The default is the new kind's
    CHECK(std::fabs(findSetting(key::kLidOpenSnap)->defaultNumber - 0.53) < 1e-9);
    CHECK(findSetting(key::kLidOpenSnap)->max == 0.75 && findSetting(key::kLidOpenSnap)->step == 0.01);
}

/** A 0.5.x config: scales next to a lid fit go, once. */
void testMigrateLidScales() {
    JsonValue root;
    root.type = JsonValue::Type::Object;
    for (const char* name : kLidFitKeys[0]) root.set(name, JsonValue::makeNumber(0.5));
    root.set(key::kLidScaleLeft, JsonValue::makeNumber(1.15));
    root.set(key::kLidScaleRight, JsonValue::makeNumber(0.9));  // the right eye is not fitted: kept
    std::string log;
    CHECK(migrateLidScales(root, log));
    CHECK(root.get(key::kLidScaleLeft) != nullptr && root.get(key::kLidScaleLeft)->isNull());
    CHECK(std::fabs(numberIn(root, key::kLidScaleRight) - 0.9) < 1e-9);
    CHECK(root.get(key::kLidWiden) != nullptr && root.get(key::kLidWiden)->text == "normal");
    CHECK(log.find("lid_scale_left 1.15 -> null") != std::string::npos);
    // Once only: a scale set afterwards stays
    root.set(key::kLidScaleLeft, JsonValue::makeNumber(0.95));
    CHECK(!migrateLidScales(root, log) && std::fabs(numberIn(root, key::kLidScaleLeft) - 0.95) < 1e-9);
    // Nothing to clear: only lid_widen is added (so later scales are not touched either)
    JsonValue plain;
    plain.type = JsonValue::Type::Object;
    plain.set(key::kLidScaleLeft, JsonValue::makeNumber(1.1));
    CHECK(migrateLidScales(plain, log) && log.empty() && std::fabs(numberIn(plain, key::kLidScaleLeft) - 1.1) < 1e-9);
    CHECK(plain.get(key::kLidWiden) != nullptr);
}

/**
 * A config root with these gaze values (none written for a negative one) and this version (none for 0).
 * @param minCutoff gaze_min_cutoff
 * @param beta gaze_beta
 * @param dCutoff gaze_d_cutoff
 * @param deadzone gaze_deadzone
 * @param version version
 * @return the root object
 */
JsonValue gazeRoot(double minCutoff, double beta, double dCutoff, double deadzone, int version) {
    JsonValue root;
    root.type = JsonValue::Type::Object;
    root.set(key::kLidWiden, JsonValue::makeString("high"));
    if (version > 0) root.set(key::kVersion, JsonValue::makeNumber(version, true));
    const char* keys[4] = {key::kGazeMinCutoff, key::kGazeBeta, key::kGazeDCutoff, key::kGazeDeadzone};
    const double values[4] = {minCutoff, beta, dCutoff, deadzone};
    for (int i = 0; i < 4; ++i) {
        if (values[i] >= 0) root.set(keys[i], JsonValue::makeNumber(values[i]));
    }
    return root;
}

/**
 * Which preset a config root's gaze values match, as the panel shows it.
 * @param root the root object
 * @return 0..2, or -1
 */
int presetOf(const JsonValue& root) {
    PanelModel model;
    model.config.exists = true;
    model.config.root = root;
    return matchingGazePreset(SettingsView(model));
}

/** Medium is frameeyeosc's default, and from light to strong each preset smooths more at rest. */
void testGazePresets() {
    const GazePreset* presets = gazePresets();
    CHECK(findSetting(key::kGazeMinCutoff)->defaultNumber == presets[1].minCutoff);
    CHECK(findSetting(key::kGazeBeta)->defaultNumber == presets[1].beta);
    CHECK(findSetting(key::kGazeDCutoff)->defaultNumber == presets[1].dCutoff);
    CHECK(findSetting(key::kGazeDeadzone)->defaultNumber == 0.005);
    CHECK(findSetting(key::kVersion)->defaultNumber == kConfigVersion);
    for (int i = 0; i < 2; ++i) {
        CHECK(presets[i].minCutoff > presets[i + 1].minCutoff && presets[i].beta > presets[i + 1].beta);
        CHECK(presets[i].dCutoff >= presets[i + 1].dCutoff);
    }
}

/** Gaze values exactly at an old preset become the new preset of the same name, once; anything else stays. */
void testMigrateGazePresets() {
    const double old[3][3] = {{1.0, 1.5, 1.0}, {0.4, 0.8, 0.5}, {0.2, 0.4, 0.3}};
    std::string log;
    for (int i = 0; i < 3; ++i) {
        JsonValue root = gazeRoot(old[i][0], old[i][1], old[i][2], 0.02, 1);
        CHECK(presetOf(root) == -1 && configNeedsMigration(root));
        CHECK(migrateGazePresets(root, log));
        CHECK(presetOf(root) == i);
        CHECK(std::fabs(numberIn(root, key::kGazeDeadzone) - 0.005) < 1e-9);
        CHECK(numberIn(root, key::kVersion) == kGazePresetsVersion && root.get(key::kVersion)->integer);
        CHECK(log.find(" -> ") != std::string::npos && log.find("gaze_deadzone 0.02 -> 0.005") != std::string::npos);
        std::string eyeLog;
        CHECK(configNeedsMigration(root) && migrateEyeOffsets(root, eyeLog) && configNeedsMigration(root));
        CHECK(migrateFitPolicy(root, eyeLog) && !configNeedsMigration(root));
        // Once only: the old values written again afterwards (by hand) stay
        root = gazeRoot(old[i][0], old[i][1], old[i][2], 0.02, kConfigVersion);
        CHECK(!migrateGazePresets(root, log) && numberIn(root, key::kGazeBeta) == old[i][1]);
    }
    // No version at all counts as 1
    JsonValue unversioned = gazeRoot(0.4, 0.8, 0.5, 0.02, 0);
    CHECK(configNeedsMigration(unversioned) && migrateGazePresets(unversioned, log) && presetOf(unversioned) == 1);
    // Own values: kept, and so is their deadzone; only the version is written
    JsonValue own = gazeRoot(0.2, 0.4, 0.35, 0.02, 1);
    CHECK(migrateGazePresets(own, log) && log.empty());
    CHECK(numberIn(own, key::kGazeDCutoff) == 0.35 && numberIn(own, key::kGazeDeadzone) == 0.02);
    CHECK(numberIn(own, key::kVersion) == kGazePresetsVersion);
    // A preset with a deadzone of one's own: the preset moves, the deadzone stays
    JsonValue tuned = gazeRoot(0.2, 0.4, 0.3, 0.015, 1);
    CHECK(migrateGazePresets(tuned, log) && presetOf(tuned) == 2 && numberIn(tuned, key::kGazeDeadzone) == 0.015);
    CHECK(log.find("deadzone") == std::string::npos);
    // Values not written: frameeyeosc's defaults (the new medium) apply, nothing to match
    JsonValue empty = gazeRoot(-1, -1, -1, -1, 0);
    CHECK(migrateGazePresets(empty, log) && log.empty() && empty.get(key::kGazeMinCutoff) == nullptr);
    // Needed for a version 1 file, and for one without lid_widen (from before 0.6.0) whatever its version
    CHECK(configNeedsMigration(gazeRoot(0.3, 1.5, 0.5, 0.005, 1)));
    CHECK(!configNeedsMigration(gazeRoot(0.3, 1.5, 0.5, 0.005, kConfigVersion)));
    JsonValue noWiden;
    noWiden.type = JsonValue::Type::Object;
    noWiden.set(key::kVersion, JsonValue::makeNumber(kConfigVersion, true));
    CHECK(configNeedsMigration(noWiden));
}

/** Each eye's own sideways zero point from before becomes one for both, once; the gains stay. */
void testMigrateEyeOffsets() {
    const auto withEyes = [](double version, double left, double right) {
        JsonValue root;
        root.type = JsonValue::Type::Object;
        root.set(key::kLidWiden, JsonValue::makeString("normal"));
        if (version > 0) root.set(key::kVersion, JsonValue::makeNumber(version, true));
        root.set(key::kGazeOffsetX, JsonValue::makeNumber(0.077));
        root.set(key::kGazeOffsetXLeft, JsonValue::makeNumber(left));
        root.set(key::kGazeOffsetXRight, JsonValue::makeNumber(right));
        root.set(key::kGazeGainXLeft, JsonValue::makeNumber(1.03));
        root.set(key::kGazeGainXRight, JsonValue::makeNumber(0.93));
        return root;
    };
    std::string log;
    // The author's config at 22:47 on 2026-10-08, and the one a minute after the 17° capture
    JsonValue root = withEyes(2, 0.078, 0.082);
    CHECK(configNeedsMigration(root) && migrateEyeOffsets(root, log));
    CHECK(std::fabs(numberIn(root, key::kGazeOffsetXLeft) - 0.08) < 1e-9);
    CHECK(std::fabs(numberIn(root, key::kGazeOffsetXRight) - 0.08) < 1e-9);
    CHECK(numberIn(root, key::kGazeGainXLeft) == 1.03 && numberIn(root, key::kGazeGainXRight) == 0.93);
    CHECK(numberIn(root, key::kGazeOffsetX) == 0.077);
    CHECK(numberIn(root, key::kVersion) == kEyeOffsetsVersion && root.get(key::kVersion)->integer);
    CHECK(log.find("+0.078 / +0.082 -> +0.080") != std::string::npos);
    // ...and then the fit policy (version 4)
    CHECK(configNeedsMigration(root) && !migrateEyeOffsets(root, log));
    JsonValue apart = withEyes(2, 0.061, -0.223);
    CHECK(migrateEyeOffsets(apart, log) && std::fabs(numberIn(apart, key::kGazeOffsetXLeft) + 0.081) < 1e-9);
    // Once only: zero points set apart by hand afterwards stay
    JsonValue later = withEyes(kEyeOffsetsVersion, 0.01, 0.03);
    CHECK(!migrateEyeOffsets(later, log));
    CHECK(numberIn(later, key::kGazeOffsetXLeft) == 0.01 && numberIn(later, key::kGazeOffsetXRight) == 0.03);
    // Already the same, or never fitted per eye: only the version is written
    JsonValue same = withEyes(2, 0.05, 0.05);
    CHECK(migrateEyeOffsets(same, log) && log.empty() && numberIn(same, key::kGazeOffsetXLeft) == 0.05);
    JsonValue plain;
    plain.type = JsonValue::Type::Object;
    plain.set(key::kVersion, JsonValue::makeNumber(2, true));
    CHECK(migrateEyeOffsets(plain, log) && log.empty() && plain.get(key::kGazeOffsetXLeft) == nullptr);
    CHECK(numberIn(plain, key::kVersion) == kEyeOffsetsVersion);
    // A version 1 file goes through the gaze presets first, then this
    JsonValue old = withEyes(1, 0.0, 0.02);
    std::string gazeLog;
    CHECK(migrateGazePresets(old, gazeLog) && numberIn(old, key::kVersion) == kGazePresetsVersion);
    CHECK(migrateEyeOffsets(old, log) && std::fabs(numberIn(old, key::kGazeOffsetXRight) - 0.01) < 1e-9);
}

/** An eye fit from before version 4 keeps only the zero point and the up gain, once. */
void testMigrateFitPolicy() {
    const auto fitted = [](double version) {
        JsonValue root;
        root.type = JsonValue::Type::Object;
        root.set(key::kLidWiden, JsonValue::makeString("normal"));
        root.set(key::kVersion, JsonValue::makeNumber(version, true));
        root.set(key::kGazeOffsetX, JsonValue::makeNumber(0.012));
        root.set(key::kGazeOffsetY, JsonValue::makeNumber(-0.02));
        root.set(key::kGazeGainX, JsonValue::makeNumber(0.93));
        root.set(key::kGazeGainUp, JsonValue::makeNumber(0.9));
        root.set(key::kGazeGainDown, JsonValue::makeNumber(0.88));
        root.set(key::kGazeRollDeg, JsonValue::makeNumber(6.7));
        root.set(key::kGazeOffsetXLeft, JsonValue::makeNumber(0.012));
        root.set(key::kGazeOffsetXRight, JsonValue::makeNumber(0.012));
        root.set(key::kGazeGainXLeft, JsonValue::makeNumber(0.95));
        root.set(key::kGazeGainXRight, JsonValue::makeNumber(0.9));
        root.set(key::kAutoRecenter, JsonValue::makeString("tilt"));
        root.set(key::kGazeScaleUp, JsonValue::makeNumber(1.2));
        return root;
    };
    {
        JsonValue root = fitted(kEyeOffsetsVersion);
        std::string log;
        CHECK(configNeedsMigration(root) && migrateFitPolicy(root, log));
        CHECK(numberIn(root, key::kGazeRollDeg) == 0.0 && numberIn(root, key::kGazeGainX) == 1.0);
        CHECK(numberIn(root, key::kGazeGainDown) == 1.0);
        // Kept: the zero point, the up gain, and anything not the fit's (the gaze scale)
        CHECK(numberIn(root, key::kGazeOffsetX) == 0.012 && numberIn(root, key::kGazeOffsetY) == -0.02);
        CHECK(numberIn(root, key::kGazeGainUp) == 0.9 && numberIn(root, key::kGazeScaleUp) == 1.2);
        for (const char* name :
             {key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft, key::kGazeGainXRight}) {
            CHECK(root.get(name) != nullptr && root.get(name)->isNull());
        }
        CHECK(root.get(key::kAutoRecenter)->text == "center");
        CHECK(numberIn(root, key::kVersion) == kConfigVersion && root.get(key::kVersion)->integer);
        CHECK(log == "gaze_roll_deg 6.7 -> 0, gaze_gain_x 0.93 -> 1, gaze_gain_down 0.88 -> 1, "
                     "gaze_offset_x_left 0.012 -> null, gaze_offset_x_right 0.012 -> null, "
                     "gaze_gain_x_left 0.95 -> null, gaze_gain_x_right 0.9 -> null, "
                     "auto_recenter \"tilt\" -> \"center\"");
        // Once only: a tilt or gains set by hand afterwards stay
        CHECK(!configNeedsMigration(root));
        root.set(key::kGazeRollDeg, JsonValue::makeNumber(2.0));
        CHECK(!migrateFitPolicy(root, log) && numberIn(root, key::kGazeRollDeg) == 2.0);
    }
    // Nothing of the old fit set: only the version
    JsonValue plain;
    plain.type = JsonValue::Type::Object;
    plain.set(key::kVersion, JsonValue::makeNumber(kEyeOffsetsVersion, true));
    plain.set(key::kAutoRecenter, JsonValue::makeString("off"));
    std::string log;
    CHECK(migrateFitPolicy(plain, log) && log.empty() && numberIn(plain, key::kVersion) == kConfigVersion);
    CHECK(plain.get(key::kGazeRollDeg) == nullptr && plain.get(key::kAutoRecenter)->text == "off");
    // A file of the current version is left alone
    JsonValue current = fitted(kConfigVersion);
    CHECK(!migrateFitPolicy(current, log) && numberIn(current, key::kGazeRollDeg) == 6.7);
    // A version 2 file goes through each step in turn
    JsonValue old = fitted(2);
    old.set(key::kGazeOffsetXRight, JsonValue::makeNumber(0.02));
    CHECK(migrateEyeOffsets(old, log) && migrateFitPolicy(old, log) && !configNeedsMigration(old));
    CHECK(old.get(key::kGazeOffsetXRight)->isNull() && numberIn(old, key::kGazeGainUp) == 0.9);
}

/** The destination cards' button arguments stand for the output types both ways. */
void testOutputArgs() {
    for (const int arg : {0, 2, 3}) CHECK(argOfOutput(outputOfArg(arg)) == arg);
    CHECK(std::string(outputOfArg(2)) == kOutputLivelink);
    CHECK(std::string(outputOfArg(3)) == kOutputModule);
    // 1 was ETVR, removed in 0.10: VRChat, like anything else
    CHECK(std::string(outputOfArg(1)) == kOutputVrchat && std::string(outputOfArg(7)) == kOutputVrchat);
    CHECK(argOfOutput("osc") == -1 && argOfOutput(kOutputRemovedEtvr) == -1);
    // Its own default port
    PanelModel m;
    m.config.root.type = JsonValue::Type::Object;
    m.config.root.set(key::kOutput, JsonValue::makeString(kOutputModule));
    CHECK(SettingsView(m).port() == 11112 && SettingsView(m).portIsDefault());
    // The same recommended settings as LiveLink (neither module smooths)
    const std::vector<SettingChange> module = recommendedSettings(kOutputModule, SettingsView(m));
    const std::vector<SettingChange> livelink = recommendedSettings(kOutputLivelink, SettingsView(m));
    CHECK(module.size() == livelink.size());
    for (size_t i = 0; i < module.size() && i < livelink.size(); ++i) {
        CHECK(std::string(module[i].key) == livelink[i].key && module[i].value.number == livelink[i].value.number);
    }
}

/**
 * What 0.10 removed: config.json's "output": "etvr" (with the ETVR port 8889 set with it) and eye_behavior go, once,
 * whatever the version; until then, and from an older frameeyeosc's status.json, "etvr" reads as VRChat.
 */
void testMigrateRemovedSettings() {
    const auto file = [](const char* output, double port, double behavior) {
        JsonValue root;
        root.type = JsonValue::Type::Object;
        root.set(key::kLidWiden, JsonValue::makeString("normal"));
        root.set(key::kVersion, JsonValue::makeNumber(kConfigVersion, true));
        if (output != nullptr) root.set(key::kOutput, JsonValue::makeString(output));
        if (port > 0) root.set(key::kPort, JsonValue::makeNumber(port, true));
        if (behavior > 0) root.set(key::kRemovedEyeBehavior, JsonValue::makeNumber(behavior, true));
        return root;
    };
    const auto has = [](const std::string& log, const char* what) { return log.find(what) != std::string::npos; };
    // ETVR: VRChat, with VRChat's own port where it had the ETVR module's
    {
        JsonValue root = file(kOutputRemovedEtvr, kPortRemovedEtvr, 0);
        std::string log;
        CHECK(configNeedsMigration(root) && migrateRemovedSettings(root, log));
        CHECK(root.get(key::kOutput)->text == kOutputVrchat && root.get(key::kPort)->isNull());
        CHECK(has(log, "\"etvr\" -> \"vrchat\"") && has(log, "port 8889 -> null"));
        // Once only
        CHECK(!configNeedsMigration(root) && !migrateRemovedSettings(root, log) && log.empty());
    }
    // A port set by hand for something else stays; 8889 for another output is that output's own
    {
        JsonValue root = file(kOutputRemovedEtvr, 9100, 0);
        std::string log;
        CHECK(migrateRemovedSettings(root, log) && numberIn(root, key::kPort) == 9100 && !has(log, "port"));
        JsonValue other = file(kOutputLivelink, kPortRemovedEtvr, 0);
        CHECK(!configNeedsMigration(other) && !migrateRemovedSettings(other, log));
        CHECK(numberIn(other, key::kPort) == kPortRemovedEtvr);
    }
    // eye_behavior goes: 1 said in the log, 2 (what earlier panels wrote) quietly; nothing else changes
    for (const double behavior : {1.0, 2.0}) {
        JsonValue root = file(kOutputModule, 0, behavior);
        std::string log;
        CHECK(configNeedsMigration(root) && migrateRemovedSettings(root, log));
        CHECK(root.get(key::kRemovedEyeBehavior) == nullptr && root.get(key::kOutput)->text == kOutputModule);
        CHECK(has(log, "eye_behavior 1") == (behavior == 1.0) && (behavior == 1.0 || log.empty()));
        CHECK(!configNeedsMigration(root) && writeJson(root).find("eye_behavior") == std::string::npos);
    }
    // Both at once, on one log line
    {
        JsonValue root = file(kOutputRemovedEtvr, 0, 1);
        std::string log;
        CHECK(migrateRemovedSettings(root, log) && has(log, "etvr") && has(log, "; eye_behavior 1"));
        CHECK(root.get(key::kPort) == nullptr && !configNeedsMigration(root));
    }
    // Until it is written, "etvr" reads as VRChat, with VRChat's port; locked by an older frameeyeosc too
    PanelModel m;
    m.config.root = file(kOutputRemovedEtvr, 0, 0);
    CHECK(SettingsView(m).text(key::kOutput) == kOutputVrchat && SettingsView(m).port() == kPortVrchat);
    m.status = parseStatus(
        "{\"pid\": 1, \"output\": \"etvr\", \"locked\": [\"output\"], \"effective\": {\"output\": \"etvr\"}}", 0,
        false);
    CHECK(SettingsView(m).locked(key::kOutput) && SettingsView(m).text(key::kOutput) == kOutputVrchat);
    // eye_behavior is no setting any more: a new config.json doesn't have it
    CHECK(findSetting(key::kRemovedEyeBehavior) == nullptr);
}

/** status.json says why frameeyeosc can't read the eye tracker in source_error; null or missing means it can. */
void testSourceError() {
    const std::string reason = "unsupported eye shared-memory version 6; supported: 4, 5";
    EyeStatus status = parseStatus("{\"pid\": 1, \"tracking\": false, \"source_error\": \"" + reason + "\"}", 0, false);
    CHECK(status.present && !status.tracking && status.sourceError == reason && status.configError.empty());
    status = parseStatus("{\"pid\": 1, \"tracking\": true, \"source_error\": null}", 0, false);
    CHECK(status.present && status.tracking && status.sourceError.empty());
    // From a frameeyeosc older than the field
    CHECK(parseStatus("{\"pid\": 1}", 0, false).sourceError.empty());
}

/** status.json's dominant_eye ("left" / "right", else nothing) and openness_saturated (missing = false). */
void testDominantEyeAndSaturation() {
    EyeStatus status = parseStatus("{\"pid\": 1, \"dominant_eye\": \"right\", \"openness_saturated\": true}", 0, false);
    CHECK(status.dominantEye == "right" && status.opennessSaturated);
    status = parseStatus("{\"pid\": 1, \"dominant_eye\": \"left\", \"openness_saturated\": false}", 0, false);
    CHECK(status.dominantEye == "left" && !status.opennessSaturated);
    status = parseStatus("{\"pid\": 1, \"dominant_eye\": null}", 0, false);
    CHECK(status.dominantEye.empty() && !status.opennessSaturated);
    // From frameeyeosc before 0.7.0, or a value this doesn't know
    CHECK(parseStatus("{\"pid\": 1}", 0, false).dominantEye.empty());
    CHECK(parseStatus("{\"pid\": 1, \"dominant_eye\": \"both\"}", 0, false).dominantEye.empty());
    // "eyeball" (gaze_source "eyeball": in use or why not), as written; null or missing (another source, an older
    // frameeyeosc) = empty
    CHECK(parseStatus("{\"pid\": 1, \"eyeball\": \"no_map\"}", 0, false).eyeball == "no_map");
    CHECK(parseStatus("{\"pid\": 1, \"eyeball\": null}", 0, false).eyeball.empty());
    CHECK(parseStatus("{\"pid\": 1}", 0, false).eyeball.empty());
    // "eyeball_map": what the last whole fit did to the eyeball's maps
    const EyeballMapStatus map = parseStatus(
        "{\"pid\": 1, \"eyeball_map\": {\"at\": 1794706680.5, \"result\": \"kept\", \"reason\": \"misses\", "
        "\"eye\": \"right\", \"misses_deg\": [1.2, 3.4]}}", 0, false).eyeballMap;
    CHECK(map.known && map.result == "kept" && map.reason == "misses" && map.eye == "right" && map.at == 1794706680.5);
    CHECK(map.misses[0] == 1.2 && map.misses[1] == 3.4);
    const EyeballMapStatus fitted = parseStatus(
        "{\"pid\": 1, \"eyeball_map\": {\"at\": 1, \"result\": \"fitted\", \"reason\": null, \"eye\": null, "
        "\"misses_deg\": [0.5, null]}}", 0, false).eyeballMap;
    CHECK(fitted.known && fitted.reason.empty() && fitted.eye.empty() && std::isnan(fitted.misses[1]));
    CHECK(!parseStatus("{\"pid\": 1, \"eyeball_map\": null}", 0, false).eyeballMap.known);
    // "pupil_slip.short": each eye short of glint pairs at the last whole fit; null (another source), missing (an older
    // frameeyeosc) or not a pair of booleans = neither
    const EyeStatus slip = parseStatus(
        "{\"pid\": 1, \"pupil_slip\": {\"calibrated\": [false, true], \"k_from\": [\"none\", \"fit\"], "
        "\"short\": [true, false], \"correction_px\": [[0, 0], [0, 0]], \"steps\": 0}}", 0, false);
    CHECK(slip.pupilSlipShort[0] && !slip.pupilSlipShort[1]);
    for (const char* text : {"{\"pid\": 1, \"pupil_slip\": null}", "{\"pid\": 1, \"pupil_slip\": {\"steps\": 0}}",
                             "{\"pid\": 1, \"pupil_slip\": {\"short\": [1, \"yes\"]}}"}) {
        const EyeStatus none = parseStatus(text, 0, false);
        CHECK(!none.pupilSlipShort[0] && !none.pupilSlipShort[1]);
    }
}

/** status.json's missed_rate, max_processing_ms and dropped_rate, and who was slow while the eye data rate is low. */
void testTrackerRateCause() {
    const auto status = [](const std::string& fields) {
        EyeStatus s = parseStatus("{\"pid\": 1, \"time\": 0, \"tracking\": true, " + fields + "}", 0, false);
        return s;
    };
    EyeStatus s = status("\"tracker_rate\": 46, \"missed_rate\": 44, \"max_processing_ms\": 15.2, \"dropped_rate\": 3");
    CHECK(s.running && s.trackerRate == 46 && s.missedRate == 44 && s.maxProcessingMs == 15.2 && s.droppedRate == 3);
    // Missed samples that would have made the rate high enough: frameeyeosc was slow
    CHECK(trackerRateCause(s) == TrackerRateCause::Here);
    // So is one sample taking longer than a rate of 60 a second leaves for it
    s = status("\"tracker_rate\": 46, \"missed_rate\": 0, \"max_processing_ms\": 17, \"dropped_rate\": 0");
    CHECK(trackerRateCause(s) == TrackerRateCause::Here);
    // Nothing missed and quick: the eye tracker itself delivered few
    s = status("\"tracker_rate\": 15, \"missed_rate\": 0, \"max_processing_ms\": 1.4, \"dropped_rate\": 120");
    CHECK(trackerRateCause(s) == TrackerRateCause::Tracker);
    s = status("\"tracker_rate\": 46, \"missed_rate\": 3, \"max_processing_ms\": 12, \"dropped_rate\": 0");
    CHECK(trackerRateCause(s) == TrackerRateCause::Tracker);
    // Not low, not tracking, or not running: nothing to say
    s = status("\"tracker_rate\": 89, \"missed_rate\": 0, \"max_processing_ms\": 30, \"dropped_rate\": 0");
    CHECK(trackerRateCause(s) == TrackerRateCause::None);
    s.trackerRate = 15;
    s.tracking = false;
    CHECK(trackerRateCause(s) == TrackerRateCause::None);
    s.tracking = true;
    s.running = false;
    CHECK(trackerRateCause(s) == TrackerRateCause::None);
    // From a frameeyeosc before these numbers (or before a second of tracking): can't be told
    s = status("\"tracker_rate\": 15");
    CHECK(std::isnan(s.missedRate) && std::isnan(s.maxProcessingMs) && std::isnan(s.droppedRate));
    CHECK(trackerRateCause(s) == TrackerRateCause::None);
    s = status("\"tracker_rate\": 15, \"missed_rate\": null, \"max_processing_ms\": null, \"dropped_rate\": 0");
    CHECK(trackerRateCause(s) == TrackerRateCause::None && s.droppedRate == 0);
}

/** steamlink_params (the Output tab's "Steam Link names" toggle): off by default, read from config.json, and
 *  frameeyeosc's own value while --steamlink-params locks it. */
void testSteamlinkParams() {
    const SettingSpec* spec = findSetting(key::kSteamlinkParams);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 0);
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    CHECK(!SettingsView(m).flag(key::kSteamlinkParams));
    // A new config.json has it, off
    CHECK(spec != nullptr && defaultValue(*spec).isBool() && !defaultValue(*spec).boolean);
    m.config.root.set(key::kSteamlinkParams, JsonValue::makeBool(true));
    CHECK(SettingsView(m).flag(key::kSteamlinkParams) && !SettingsView(m).locked(key::kSteamlinkParams));
    // Not a bool: the default
    m.config.root.set(key::kSteamlinkParams, JsonValue::makeString("yes"));
    CHECK(!SettingsView(m).flag(key::kSteamlinkParams));
    // Locked by frameeyeosc's command line: its value, whatever the file says
    m.config.root.set(key::kSteamlinkParams, JsonValue::makeBool(false));
    m.status = parseStatus(
        "{\"pid\": 1, \"locked\": [\"steamlink_params\"], \"effective\": {\"steamlink_params\": true}}", 0, false);
    CHECK(SettingsView(m).locked(key::kSteamlinkParams) && SettingsView(m).flag(key::kSteamlinkParams));
}

/** native_eyes (the Output tab's "VRChat's own eye tracking" toggle): off by default, read from config.json, and
 *  frameeyeosc's own value while --native-eyes locks it. */
void testNativeEyes() {
    const SettingSpec* spec = findSetting(key::kNativeEyes);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 0);
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    CHECK(!SettingsView(m).flag(key::kNativeEyes));
    // A new config.json has it, off (so "Reset all" clears it too)
    CHECK(spec != nullptr && defaultValue(*spec).isBool() && !defaultValue(*spec).boolean);
    m.config.root.set(key::kNativeEyes, JsonValue::makeBool(true));
    CHECK(SettingsView(m).flag(key::kNativeEyes) && !SettingsView(m).locked(key::kNativeEyes));
    // Not a bool: the default
    m.config.root.set(key::kNativeEyes, JsonValue::makeString("yes"));
    CHECK(!SettingsView(m).flag(key::kNativeEyes));
    // Locked by frameeyeosc's command line: its value, whatever the file says
    m.config.root.set(key::kNativeEyes, JsonValue::makeBool(false));
    m.status = parseStatus(
        "{\"pid\": 1, \"locked\": [\"native_eyes\"], \"effective\": {\"native_eyes\": true}}", 0, false);
    CHECK(SettingsView(m).locked(key::kNativeEyes) && SettingsView(m).flag(key::kNativeEyes));
}

/** vrc_face_tracking (the Output tab's "VRChat face tracking" toggle, not read by the core yet): off by default, read
 *  from config.json, and frameeyeosc's own value should it ever lock it. */
void testVrcFaceTracking() {
    const SettingSpec* spec = findSetting(key::kVrcFaceTracking);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 0);
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    CHECK(!SettingsView(m).flag(key::kVrcFaceTracking));
    // A new config.json has it, off (so "Reset all" clears it too)
    CHECK(spec != nullptr && defaultValue(*spec).isBool() && !defaultValue(*spec).boolean);
    m.config.root.set(key::kVrcFaceTracking, JsonValue::makeBool(true));
    CHECK(SettingsView(m).flag(key::kVrcFaceTracking) && !SettingsView(m).locked(key::kVrcFaceTracking));
    // Not a bool: the default
    m.config.root.set(key::kVrcFaceTracking, JsonValue::makeString("yes"));
    CHECK(!SettingsView(m).flag(key::kVrcFaceTracking));
    // Locked: its value, whatever the file says
    m.config.root.set(key::kVrcFaceTracking, JsonValue::makeBool(false));
    m.status = parseStatus(
        "{\"pid\": 1, \"locked\": [\"vrc_face_tracking\"], \"effective\": {\"vrc_face_tracking\": true}}", 0, false);
    CHECK(SettingsView(m).locked(key::kVrcFaceTracking) && SettingsView(m).flag(key::kVrcFaceTracking));
}

/** camera_lids (the eye capture tab's "Eyelids from the eye cameras"): on by default, read from config.json, and
 *  frameeyeosc's own value while its command line locks it. */
void testCameraLids() {
    const SettingSpec* spec = findSetting(key::kCameraLids);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 1);
    PanelModel m;
    m.config.root = JsonValue();
    m.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(m).flag(key::kCameraLids));
    m.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
    CHECK(!SettingsView(m).flag(key::kCameraLids) && !SettingsView(m).locked(key::kCameraLids));
    // Not a boolean: the default
    m.config.root.set(key::kCameraLids, JsonValue::makeString("no"));
    CHECK(SettingsView(m).flag(key::kCameraLids));
    m.config.root.set(key::kCameraLids, JsonValue::makeBool(true));
    m.status = parseStatus(
        "{\"pid\": 1, \"locked\": [\"camera_lids\"], \"effective\": {\"camera_lids\": false}}", 0, false);
    CHECK(SettingsView(m).locked(key::kCameraLids) && !SettingsView(m).flag(key::kCameraLids));
}

/** widen (the Eyelids tab's "Widening"): on by default, read from config.json and written back as a bool, and
 *  frameeyeosc's own value while its command line (--no-widen) locks it. */
void testWiden() {
    const SettingSpec* spec = findSetting(key::kWiden);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 1);
    CHECK(spec != nullptr && defaultValue(*spec).isBool() && defaultValue(*spec).boolean);
    PanelModel m;
    m.config.root = JsonValue();
    m.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(m).flag(key::kWiden));
    m.config.root.set(key::kWiden, JsonValue::makeBool(false));
    CHECK(!SettingsView(m).flag(key::kWiden) && !SettingsView(m).locked(key::kWiden));
    // Through the file and back: "widen": false, as frameeyeosc reads it
    const std::string text = writeJson(m.config.root);
    CHECK(text.find("\"widen\": false") != std::string::npos);
    JsonValue back;
    std::string error;
    CHECK(parseJson(text, back, error) && back.get(key::kWiden) != nullptr && back.get(key::kWiden)->isBool() &&
          !back.get(key::kWiden)->boolean);
    // lid_widen is a setting of its own
    CHECK(SettingsView(m).text(key::kLidWiden) == "normal");
    // Not a boolean: the default
    m.config.root.set(key::kWiden, JsonValue::makeString("no"));
    CHECK(SettingsView(m).flag(key::kWiden));
    m.status = parseStatus("{\"pid\": 1, \"locked\": [\"widen\"], \"effective\": {\"widen\": false}}", 0, false);
    CHECK(SettingsView(m).locked(key::kWiden) && !SettingsView(m).flag(key::kWiden));
}

/** brow_from_widen and brow_strength (the Eyelids tab's "Widen raises brows" and "Brow raise strength"): off
 *  and 0.8 by default, read from config.json and written back as frameeyeosc reads them, on the slider's 0.05 grid, and
 *  frameeyeosc's own values while its command line (--brow-from-widen, --brow-strength) locks them. */
void testBrowSettings() {
    const SettingSpec* on = findSetting(key::kBrowFromWiden);
    CHECK(on != nullptr && on->type == SettingType::Bool && on->defaultNumber == 0);
    CHECK(on != nullptr && defaultValue(*on).isBool() && !defaultValue(*on).boolean);
    const SettingSpec* strength = findSetting(key::kBrowStrength);
    CHECK(strength != nullptr && strength->type == SettingType::Number && strength->defaultNumber == 0.8);
    CHECK(strength != nullptr && strength->min == 0.0 && strength->max == 1.0 && strength->step == 0.05);
    if (strength != nullptr) {
        CHECK(snapValue(*strength, 0.63) == 0.65 && snapValue(*strength, 1.4) == 1.0 && snapValue(*strength, -1) == 0.0);
    }
    CHECK(formatSetting(key::kBrowStrength, 0.8) == "0.80");
    PanelModel m;
    m.config.root = JsonValue();
    m.config.root.type = JsonValue::Type::Object;
    CHECK(!SettingsView(m).flag(key::kBrowFromWiden));
    CHECK(std::fabs(SettingsView(m).number(key::kBrowStrength) - 0.8) < 1e-12);
    m.config.root.set(key::kBrowFromWiden, JsonValue::makeBool(true));
    m.config.root.set(key::kBrowStrength, JsonValue::makeNumber(0.55));
    CHECK(SettingsView(m).flag(key::kBrowFromWiden) && !SettingsView(m).locked(key::kBrowFromWiden));
    // Through the file and back: "brow_from_widen": true, "brow_strength": 0.55, as frameeyeosc reads them
    const std::string text = writeJson(m.config.root);
    CHECK(text.find("\"brow_from_widen\": true") != std::string::npos);
    CHECK(text.find("\"brow_strength\": 0.55") != std::string::npos);
    JsonValue back;
    std::string error;
    CHECK(parseJson(text, back, error));
    const JsonValue* flag = back.get(key::kBrowFromWiden);
    const JsonValue* value = back.get(key::kBrowStrength);
    CHECK(flag != nullptr && flag->isBool() && flag->boolean);
    CHECK(value != nullptr && value->isNumber() && std::fabs(value->number - 0.55) < 1e-12);
    // widen is a setting of its own
    CHECK(SettingsView(m).flag(key::kWiden));
    // Not a boolean: the default
    m.config.root.set(key::kBrowFromWiden, JsonValue::makeString("yes"));
    CHECK(!SettingsView(m).flag(key::kBrowFromWiden));
    m.status = parseStatus(
        "{\"pid\": 1, \"locked\": [\"brow_from_widen\", \"brow_strength\"], "
        "\"effective\": {\"brow_from_widen\": true, \"brow_strength\": 0.3}}",
        0, false);
    CHECK(SettingsView(m).locked(key::kBrowFromWiden) && SettingsView(m).flag(key::kBrowFromWiden));
    CHECK(SettingsView(m).locked(key::kBrowStrength) && std::fabs(SettingsView(m).number(key::kBrowStrength) - 0.3) < 1e-12);
}

/** own_eye_gaze (Gaze > Reach, "Own gaze per eye"): 0 by default, 0..1 in steps of 0.1, shown as a percentage, read
 *  from config.json and written back as frameeyeosc reads it, and frameeyeosc's own value while its command line
 *  (--own-eye-gaze) locks it. */
void testOwnEyeGazeSetting() {
    const SettingSpec* spec = findSetting(key::kOwnEyeGaze);
    CHECK(spec != nullptr && spec->type == SettingType::Number && spec->defaultNumber == 0.0);
    CHECK(spec != nullptr && spec->min == 0.0 && spec->max == 1.0 && spec->step == 0.05);
    if (spec != nullptr) {
        CHECK(stepValue(*spec, 0.0, 1, -1e9, 1e9) == 0.05 && stepValue(*spec, 0.05, 1, -1e9, 1e9) == 0.1);
        CHECK(stepValue(*spec, 1.0, 1, -1e9, 1e9) == 1.0 && stepValue(*spec, 0.0, -1, -1e9, 1e9) == 0.0);
        CHECK(stepValue(*spec, 0.37, -1, -1e9, 1e9) == 0.3 && snapValue(*spec, 1.4) == 1.0);
    }
    CHECK(formatPercent(0.0) == "0%" && formatPercent(0.3) == "30%" && formatPercent(1.0) == "100%");
    PanelModel m;
    m.config.root = JsonValue();
    m.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(m).number(key::kOwnEyeGaze) == 0.0);
    m.config.root.set(key::kOwnEyeGaze, JsonValue::makeNumber(0.6));
    const std::string text = writeJson(m.config.root);
    CHECK(text.find("\"own_eye_gaze\": 0.6") != std::string::npos);
    JsonValue back;
    std::string error;
    CHECK(parseJson(text, back, error));
    const JsonValue* value = back.get(key::kOwnEyeGaze);
    CHECK(value != nullptr && value->isNumber() && std::fabs(value->number - 0.6) < 1e-12);
    m.status = parseStatus("{\"pid\": 1, \"locked\": [\"own_eye_gaze\"], \"effective\": {\"own_eye_gaze\": 1.0}}", 0,
                           false);
    CHECK(SettingsView(m).locked(key::kOwnEyeGaze) && SettingsView(m).number(key::kOwnEyeGaze) == 1.0);
}

/** gaze_debug_rings (the rings by the debug gaze dots, Advanced > Debug tools): the panel's own, like the dots'
 *  distance; on by default and read from config.json, off only when the file says false. */
void testGazeDebugRings() {
    const SettingSpec* spec = findSetting(key::kGazeDebugRings);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 1);
    CHECK(std::string(key::kGazeDebugRings) == "gaze_debug_rings");
    PanelModel m;
    m.config.root = JsonValue();
    m.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(m).flag(key::kGazeDebugRings) && m.config.flag(key::kGazeDebugRings));
    m.config.root.set(key::kGazeDebugRings, JsonValue::makeBool(false));
    CHECK(!SettingsView(m).flag(key::kGazeDebugRings) && !m.config.flag(key::kGazeDebugRings));
    CHECK(!SettingsView(m).locked(key::kGazeDebugRings));
    // Not a boolean: the default
    m.config.root.set(key::kGazeDebugRings, JsonValue::makeString("no"));
    CHECK(SettingsView(m).flag(key::kGazeDebugRings));
    // Independent of the dots' own switch
    m.config.root.set(key::kGazeDebugRings, JsonValue::makeBool(false));
    m.config.root.set(key::kGazeDebugDots, JsonValue::makeBool(true));
    CHECK(SettingsView(m).flag(key::kGazeDebugDots) && !SettingsView(m).flag(key::kGazeDebugRings));
}

/** frameeyeosc's "camera" and the camera values sent, and what the eye capture tab says about them. */
/** pupils_to_vrchat (the Output tab's "Send pupils straight to VRChat"): on by default, read from config.json and
 *  written back, frameeyeosc's own value while --no-pupils-to-vrchat locks it, and shown only for LiveLink with the eye
 *  cameras. */
void testPupilsToVrchat() {
    const SettingSpec* spec = findSetting(key::kPupilsToVrchat);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 1);
    CHECK(defaultValue(*spec).isBool() && defaultValue(*spec).boolean);
    PanelModel m;
    m.config.root = JsonValue();
    m.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(m).flag(key::kPupilsToVrchat));
    m.config.root.set(key::kPupilsToVrchat, JsonValue::makeBool(false));
    CHECK(!SettingsView(m).flag(key::kPupilsToVrchat) && !SettingsView(m).locked(key::kPupilsToVrchat));
    // Round trip through the JSON text, as the panel writes and reads config.json
    {
        JsonValue back;
        std::string error;
        CHECK(parseJson(writeJson(m.config.root), back, error));
        ConfigFile file;
        file.root = back;
        CHECK(!file.flag(key::kPupilsToVrchat));
        back.set(key::kPupilsToVrchat, JsonValue::makeBool(true));
        CHECK(parseJson(writeJson(back), file.root, error));
        CHECK(file.flag(key::kPupilsToVrchat));
    }
    // Not a boolean: the default
    m.config.root.set(key::kPupilsToVrchat, JsonValue::makeString("no"));
    CHECK(SettingsView(m).flag(key::kPupilsToVrchat));
    // Locked by --no-pupils-to-vrchat: frameeyeosc's value
    m.config.root.set(key::kPupilsToVrchat, JsonValue::makeBool(true));
    m.status = parseStatus(
        "{\"pid\": 1, \"locked\": [\"pupils_to_vrchat\"], \"effective\": {\"pupils_to_vrchat\": false}, "
        "\"pupil_target\": null}",
        0, false);
    CHECK(SettingsView(m).locked(key::kPupilsToVrchat) && !SettingsView(m).flag(key::kPupilsToVrchat));
    CHECK(m.status.pupilTarget.empty());
    // Where they go, from status.json
    CHECK(parseStatus("{\"pid\": 1, \"pupil_target\": \"192.168.0.60:9000\"}", 0, false).pupilTarget ==
          "192.168.0.60:9000");
    // Shown only for LiveLink while the eye cameras are in use
    CHECK(pupilsRowShown(kOutputLivelink, true));
    CHECK(!pupilsRowShown(kOutputLivelink, false));
    CHECK(!pupilsRowShown(kOutputVrchat, true));
    CHECK(!pupilsRowShown("", true));
    // ...and in their place, without them, the one dashed line (where pupils could go: VRChat directly and LiveLink)
    CHECK(pupilsLineShown(kOutputLivelink, false) && pupilsLineShown(kOutputVrchat, false));
    CHECK(!pupilsLineShown("", false));
    for (const char* output : {kOutputVrchat, kOutputLivelink, kOutputModule}) {
        CHECK(!pupilsLineShown(output, true));
    }
    // The FrameEyeOSC module carries the pupils itself (through VRCFT): the line without the cameras, never the row
    CHECK(pupilsLineShown(kOutputModule, false));
    CHECK(!pupilsRowShown(kOutputModule, true) && !pupilsRowShown(kOutputModule, false));
}

/** The short state after the Basic tab's eye camera switch follows the eye cameras page's "Now" row. */
void testCameraBrief() {
    EyeStatus s;
    s.present = s.running = true;
    s.camera.known = s.camera.present = true;
    s.camera.calibState = 5;
    s.camera.used[0] = s.camera.used[1] = true;
    CHECK(cameraBrief(s, true, false) == CameraBrief::Both);
    // (camera values still in use just after switching off: frameeyeosc hasn't caught up yet)
    CHECK(cameraBrief(s, false, false) == CameraBrief::Both);
    s.camera.used[1] = false;
    CHECK(cameraBrief(s, true, false) == CameraBrief::Left);
    s.camera.used[0] = false;
    s.camera.used[1] = true;
    CHECK(cameraBrief(s, true, false) == CameraBrief::Right);
    s.camera.used[1] = false;
    CHECK(cameraBrief(s, false, false) == CameraBrief::Off);
    // Learning the relaxed eyes, no baseline yet
    s.camera.calibState = 0;
    CHECK(cameraBrief(s, true, true) == CameraBrief::Warming);
    // Anything else: waiting (no camera values, not calibrated, frameeyeosc not running); off stays off
    CHECK(cameraBrief(s, true, false) == CameraBrief::Waiting);
    s.camera.present = false;
    CHECK(cameraBrief(s, true, false) == CameraBrief::Waiting);
    EyeStatus stopped;
    CHECK(cameraBrief(stopped, true, false) == CameraBrief::Waiting);
    CHECK(cameraBrief(stopped, false, false) == CameraBrief::Off);
}

/** pupil_bits (the Output tab's "How the avatar takes pupils"): an integer 0..4, 0 by default, and where its row
 *  shows (wherever the pupils go straight to VRChat) and greys (while they don't go there now). */
void testPupilBits() {
    const SettingSpec* spec = findSetting(key::kPupilBits);
    CHECK(spec != nullptr && spec->type == SettingType::Integer && spec->defaultNumber == 0);
    CHECK(spec != nullptr && spec->min == 0 && spec->max == 4);
    PanelModel m;
    m.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(m).number(key::kPupilBits) == 0);
    m.config.root.set(key::kPupilBits, JsonValue::makeNumber(3, true));
    CHECK(SettingsView(m).number(key::kPupilBits) == 3);
    CHECK(writeJson(m.config.root).find("\"pupil_bits\": 3") != std::string::npos);
    // Locked by --pupil-bits: frameeyeosc's value
    m.status = parseStatus("{\"pid\": 1, \"locked\": [\"pupil_bits\"], \"effective\": {\"pupil_bits\": 2}}", 0, false);
    CHECK(SettingsView(m).locked(key::kPupilBits) && SettingsView(m).number(key::kPupilBits) == 2);
    // The row: only while the eye cameras are in use (set up and switched on), for VRChat directly and LiveLink;
    // greyed while the pupils don't go there (LiveLink without pupils_to_vrchat)
    CHECK(pupilBitsRow(kOutputVrchat, true, true) == PupilBitsRow::Usable);
    CHECK(pupilBitsRow(kOutputVrchat, true, false) == PupilBitsRow::Usable);  // pupils_to_vrchat is LiveLink's
    CHECK(pupilBitsRow(kOutputLivelink, true, true) == PupilBitsRow::Usable);
    CHECK(pupilBitsRow(kOutputLivelink, true, false) == PupilBitsRow::Greyed);
    for (const char* output : {kOutputVrchat, kOutputLivelink, ""}) {
        CHECK(pupilBitsRow(output, false, true) == PupilBitsRow::Hidden);  // not in use (camera_lids off too)
    }
    // FrameEyeOSC: VRCFT sends the pupils in whatever form the avatar takes them
    CHECK(pupilBitsRow(kOutputModule, true, true) == PupilBitsRow::Hidden);
    CHECK(pupilBitsRow(kOutputModule, true, false) == PupilBitsRow::Hidden);
}

/** The bottom sentence of the eye cameras' page, for every case, in its order. */
void testCameraLine() {
    // The cameras in use come first, whatever else is going on
    for (const bool warming : {false, true}) {
        for (const bool live : {false, true}) {
            for (const bool locked : {false, true}) {
                CHECK(cameraLine(CameraUse::Both, warming, live, locked, true) == CameraLine::BothVrchat);
                CHECK(cameraLine(CameraUse::Both, warming, live, locked, false) == CameraLine::Both);
                CHECK(cameraLine(CameraUse::Left, warming, live, locked, true) == CameraLine::Left);
                CHECK(cameraLine(CameraUse::Right, warming, live, locked, false) == CameraLine::Right);
                // ...then camera_lids off
                CHECK(cameraLine(CameraUse::Off, warming, live, locked, true) == CameraLine::Off);
            }
        }
    }
    // Not read live: the "Now" row's reason
    for (const CameraUse use : {CameraUse::NoCamera, CameraUse::Warming, CameraUse::NotCalibrated, CameraUse::Error}) {
        CHECK(cameraLine(use, true, false, false, true) == CameraLine::Reason);
    }
    // Learning the relaxed eyes, with camera values arriving (headset on or off for a moment)
    CHECK(cameraLine(CameraUse::Warming, true, true, true, true) == CameraLine::Warming);
    CHECK(cameraLine(CameraUse::Warming, true, true, false, true) == CameraLine::Warming);
    // ...but without camera values the headset is off: put it on
    CHECK(cameraLine(CameraUse::NoCamera, true, true, false, true) == CameraLine::PutOn);
    CHECK(cameraLine(CameraUse::NoCamera, false, true, false, true) == CameraLine::PutOn);
    CHECK(cameraLine(CameraUse::Unknown, false, true, false, true) == CameraLine::PutOn);
    // The headset on, nothing learning, the cameras not used: the row's reason
    for (const CameraUse use : {CameraUse::NoCamera, CameraUse::NotCalibrated, CameraUse::Error, CameraUse::Valve,
                                CameraUse::Unknown}) {
        CHECK(cameraLine(use, false, true, true, true) == CameraLine::Reason);
    }
    // A camera error with the headset on: the reason (not "put it on")
    CHECK(cameraLine(CameraUse::Error, false, true, true, false) == CameraLine::Reason);
    // The sentence agrees with the row: learning only where the row shows its pill
    for (const CameraUse use : {CameraUse::NoCamera, CameraUse::Warming, CameraUse::Valve}) {
        CHECK((cameraLine(use, true, true, true, true) == CameraLine::Warming) == warmingShown(true, use));
    }
}

/** "Learned your relaxed eyes" only while camera values arrive; the "When..." box's rows always fit above the
 *  bottom sentence. */
void testLearnedAndHelpRows() {
    for (const CameraUse use : {CameraUse::Unknown, CameraUse::Off, CameraUse::Both, CameraUse::Left, CameraUse::Right,
                                CameraUse::NotCalibrated, CameraUse::Error, CameraUse::Valve}) {
        CHECK(learnedShown(true, true, use));
        CHECK(!learnedShown(true, false, use));  // eyecam-rec not reading the cameras (waiting for the tool)
        CHECK(!learnedShown(false, true, use));
    }
    CHECK(!learnedShown(true, true, CameraUse::NoCamera));  // the headset off: no values reach frameeyeosc
    // Rows: as many as fit, the box never past its bottom
    CHECK(helpBoxHeight(3) == 130 && helpBoxHeight(1) == 70);
    for (double space = 0; space < 200; space += 1) {
        const int rows = helpRows(100, 100 + space);
        CHECK(rows >= 0 && rows <= 3);
        if (rows > 0) CHECK(100 + helpBoxHeight(rows) <= 100 + space);
        if (rows < 3) CHECK(100 + helpBoxHeight(rows + 1) > 100 + space);
    }
    CHECK(helpRows(100, 169) == 0 && helpRows(100, 170) == 1 && helpRows(100, 230) == 3);
}

/** "Learning your relaxed eyes (N s left)" only while it can move: not without camera values (the headset off). */
void testWarmingShown() {
    for (const CameraUse use : {CameraUse::Unknown, CameraUse::Off, CameraUse::Both, CameraUse::Left, CameraUse::Right,
                                CameraUse::NotCalibrated, CameraUse::Warming, CameraUse::Error, CameraUse::Valve}) {
        CHECK(warmingShown(true, use));
        CHECK(!warmingShown(false, use));
    }
    CHECK(!warmingShown(true, CameraUse::NoCamera));
    CHECK(!warmingShown(false, CameraUse::NoCamera));
    // frameeyeosc without camera values while eyecam-rec warms up: the reason says so, the countdown doesn't show
    EyeStatus s = parseStatus("{\"pid\": 1, \"time\": 0, \"camera\": {\"present\": false, \"calib_state\": 0}}",
                              0, false);
    CHECK(cameraUse(s, true, true) == CameraUse::NoCamera);
    CHECK(!warmingShown(true, cameraUse(s, true, true)));
}

/** The Eyelids tab shows the cameras' widening in Widen's place only while both eyes are on the cameras. */
void testLidsFromCameras() {
    const auto status = [](const std::string& used, bool running = true) {
        EyeStatus s = parseStatus("{\"pid\": 1, \"time\": 0, \"camera\": {\"present\": true, \"calib_state\": 5, "
                                  "\"used\": " + used + "}}", 0, false);
        s.running = running;
        return s;
    };
    CHECK(lidsFromCameras(status("[true, true]")));
    CHECK(!lidsFromCameras(status("[true, false]")));
    CHECK(!lidsFromCameras(status("[false, true]")));
    CHECK(!lidsFromCameras(status("[false, false]")));
    CHECK(!lidsFromCameras(status("[true, true]", false)));  // frameeyeosc not running
    CHECK(!lidsFromCameras(parseStatus("{\"pid\": 1, \"time\": 0}", 0, false)));  // no camera (older)
}

/** The cameras measure how far open the eyes are only with the user calibration and this wear's levels. */
void testCameraHalfLids() {
    const auto calibrated = [](int calibState) {
        return cameraHalfLids(parseStatus("{\"pid\": 1, \"time\": 0, \"camera\": {\"present\": true, \"calib_state\": " +
                                          std::to_string(calibState) + ", \"used\": [true, true]}}", 0, false));
    };
    CHECK(calibrated(7));
    CHECK(calibrated(6));
    CHECK(!calibrated(5));  // no user calibration: Valve's eyelid, the cameras' closing and widening
    CHECK(!calibrated(3));  // the levels not learnt yet
    CHECK(!calibrated(0));
    CHECK(!cameraHalfLids(parseStatus("{\"pid\": 1, \"time\": 0}", 0, false)));  // no camera (older)
}

/** The sidebar's gaze before smoothing: the source in use's own (source_raw), or Valve's raw.gaze from an older core. */
void testSourceRaw() {
    const std::string raw = "\"raw\": {\"gaze\": [0.2, -0.1], \"gaze_left\": [0.25, -0.1], \"gaze_right\": [0.15, -0.1]}";
    const EyeStatus older = parseStatus("{\"pid\": 1, \"time\": 0, " + raw + "}", 0, false);
    CHECK(!older.hasSourceRaw && older.hasRaw);
    CHECK(gazeBeforeSmoothing(older, -1).v[0] == 0.2 && gazeBeforeSmoothing(older, 0).v[0] == 0.25 &&
          gazeBeforeSmoothing(older, 1).v[0] == 0.15);
    const EyeStatus newer = parseStatus(
        "{\"pid\": 1, \"time\": 0, " + raw +
            ", \"source_raw\": {\"source\": \"pupil\", \"gaze\": [0.05, 0.02], \"gaze_left\": [0.07, 0.02], "
            "\"gaze_right\": [0.03, 0.02]}}",
        0, false);
    CHECK(newer.hasSourceRaw && newer.sourceRawName == "pupil");
    CHECK(gazeBeforeSmoothing(newer, -1).v[0] == 0.05 && gazeBeforeSmoothing(newer, -1).v[1] == 0.02);
    CHECK(gazeBeforeSmoothing(newer, 0).v[0] == 0.07 && gazeBeforeSmoothing(newer, 1).v[0] == 0.03);
    // raw stays Valve's own
    CHECK(newer.gaze.v[0] == 0.2);
    // null (no sample yet): none
    const EyeStatus none = parseStatus("{\"pid\": 1, \"time\": 0, \"source_raw\": null}", 0, false);
    CHECK(!none.hasSourceRaw && !gazeBeforeSmoothing(none, -1).valid());
}

void testCameraStatus() {
    // An older frameeyeosc, or none of it: unknown, nothing sent from the cameras
    {
        const EyeStatus s = parseStatus("{\"pid\": 1, \"time\": 0, \"sent\": {\"lids\": [0.7, 0.7]}}", 0, false);
        CHECK(s.running && !s.camera.known);
        CHECK(std::isnan(s.squint.v[0]) && std::isnan(s.squint.v[1]) && std::isnan(s.pupilDilation));
        CHECK(cameraUse(s, true) == CameraUse::Unknown);
        const EyeStatus none = parseStatus("{\"pid\": 1, \"time\": 0, \"camera\": null}", 0, false);
        CHECK(!none.camera.known && cameraUse(none, true) == CameraUse::Unknown);
    }
    // Everything
    const EyeStatus s = parseStatus(
        "{\"pid\": 1, \"time\": 0, \"sent\": {\"squint\": [0.25, 0.5], \"pupil_dilation\": 0.4}, "
        "\"camera\": {\"present\": true, \"calib_state\": 3, \"recalib_suggested\": true, \"used\": [true, true], "
        "\"pupil_used\": [true, false], \"error\": null}}",
        0, false);
    CHECK(s.camera.known && s.camera.present && s.camera.calibState == 3 && s.camera.recalibSuggested);
    CHECK(s.camera.used[0] && s.camera.used[1] && s.camera.pupilUsed[0] && !s.camera.pupilUsed[1]);
    CHECK(s.camera.error.empty());
    CHECK(s.squint.v[0] == 0.25 && s.squint.v[1] == 0.5 && s.pupilDilation == 0.4);
    CHECK(cameraUse(s, true) == CameraUse::Both);
    // squint and pupil_dilation null while the cameras don't drive them
    {
        const EyeStatus off = parseStatus(
            "{\"pid\": 1, \"time\": 0, \"sent\": {\"squint\": null, \"pupil_dilation\": null}}", 0, false);
        CHECK(std::isnan(off.squint.v[0]) && std::isnan(off.pupilDilation));
    }
    // Odd values are missing
    {
        const EyeStatus odd = parseStatus(
            "{\"pid\": 1, \"time\": 0, \"camera\": {\"present\": 1, \"calib_state\": \"3\", \"used\": [1, true], "
            "\"pupil_used\": true, \"error\": 5}}",
            0, false);
        CHECK(odd.camera.known && !odd.camera.present && odd.camera.calibState == 0);
        CHECK(!odd.camera.used[0] && odd.camera.used[1] && !odd.camera.pupilUsed[0] && odd.camera.error.empty());
    }

    // What the line says
    const auto use = [](const std::string& camera, bool cameraLids, bool running = true) {
        EyeStatus s = parseStatus("{\"pid\": 1, \"time\": 0, \"camera\": " + camera + "}", 0, false);
        s.running = running;
        return cameraUse(s, cameraLids);
    };
    CHECK(use("{\"present\": true, \"calib_state\": 3, \"used\": [true, false]}", true) == CameraUse::Left);
    CHECK(use("{\"present\": true, \"calib_state\": 3, \"used\": [false, true]}", true) == CameraUse::Right);
    CHECK(use("{\"present\": true, \"calib_state\": 3, \"used\": [false, false]}", false) == CameraUse::Off);
    CHECK(use("{\"present\": false, \"calib_state\": 0}", true) == CameraUse::NoCamera);
    CHECK(use("{\"present\": true, \"calib_state\": 2}", true) == CameraUse::NotCalibrated);
    // A baseline eyecam-rec learned by itself (bit 2) is one too; while it learns, that is the reason
    CHECK(use("{\"present\": true, \"calib_state\": 4}", true) == CameraUse::Valve);
    CHECK(use("{\"present\": true, \"calib_state\": 6}", true) == CameraUse::Valve);
    {
        EyeStatus s = parseStatus("{\"pid\": 1, \"time\": 0, \"camera\": {\"present\": true, \"calib_state\": 2}}",
                                  0, false);
        CHECK(cameraUse(s, true, true) == CameraUse::Warming);
        CHECK(cameraUse(s, true, false) == CameraUse::NotCalibrated);
        // ...but the setting, no camera values or the cameras in use come first
        CHECK(cameraUse(s, false, true) == CameraUse::Off);
        s.camera.present = false;
        CHECK(cameraUse(s, true, true) == CameraUse::NoCamera);
        s.camera.present = true;
        s.camera.used[0] = s.camera.used[1] = true;
        CHECK(cameraUse(s, true, true) == CameraUse::Both);
        // ...and a baseline already there isn't "learning"
        s.camera.used[0] = s.camera.used[1] = false;
        s.camera.calibState = 4;
        CHECK(cameraUse(s, true, true) == CameraUse::Valve);
    }
    CHECK(use("{\"present\": true, \"calib_state\": 1, \"error\": \"frames are stale\"}", true) == CameraUse::Error);
    CHECK(use("{\"present\": true, \"calib_state\": 1}", true) == CameraUse::Valve);
    // Still in use just after the switch went off (frameeyeosc hasn't read it yet): says what it does
    CHECK(use("{\"present\": true, \"calib_state\": 3, \"used\": [true, true]}", false) == CameraUse::Both);
    // frameeyeosc not running: unknown
    CHECK(use("{\"present\": true, \"calib_state\": 3, \"used\": [true, true]}", true, false) == CameraUse::Unknown);
}

/** The new release's summary under the update row: Japanese on a Japanese panel when the release has it, else
 *  English, and nothing unless a newer release is available. */
void testUpdateNotes() {
    frame_updater::UpdateStatus u;
    u.state = frame_updater::UpdateState::Available;
    u.notes = "Faster eye data.";
    u.notesJa = "目のデータが速くなる。";
    CHECK(updateNotes(u, Language::Ja) == "目のデータが速くなる。");
    CHECK(updateNotes(u, Language::En) == "Faster eye data.");
    // No Japanese paragraph in the release text: English on both
    u.notesJa.clear();
    CHECK(updateNotes(u, Language::Ja) == "Faster eye data.");
    // No release text at all: nothing
    u.notes.clear();
    CHECK(updateNotes(u, Language::Ja).empty() && updateNotes(u, Language::En).empty());
    // Only while an update is available (not while it installs, or once installed)
    u.notes = "Faster eye data.";
    u.notesJa = "目のデータが速くなる。";
    for (const auto state : {frame_updater::UpdateState::Unknown, frame_updater::UpdateState::UpToDate,
                             frame_updater::UpdateState::Installing, frame_updater::UpdateState::Installed,
                             frame_updater::UpdateState::CheckFailed, frame_updater::UpdateState::InstallFailed}) {
        u.state = state;
        CHECK(updateNotes(u, Language::Ja).empty() && updateNotes(u, Language::En).empty());
    }
    // Going back to an older regular version: its summary isn't news
    u.state = frame_updater::UpdateState::Available;
    u.backToStable = true;
    CHECK(updateNotes(u, Language::Ja).empty() && updateNotes(u, Language::En).empty());
}

/** Test versions on the Version page: the "Test version available" badge only while "Get test versions" is off and a
 *  test version newer than the running one exists; "Using test version" and the keep-hint on a test version. */
void testTestVersionView() {
    frame_updater::UpdateStatus u;
    u.state = frame_updater::UpdateState::UpToDate;
    u.current = "0.7.10";
    u.latest = "0.7.10";
    // Nothing newer on the beta channel: no badge, either way
    TestVersionView v = testVersionView(u, false);
    CHECK(!v.badge && !v.using_ && !v.keepHint && !v.offered);
    CHECK(!testVersionView(u, true).badge);
    // A newer test version: the badge while off, none while on (the update row says it then)
    u.testVersion = "0.7.11-beta.1";
    CHECK(testVersionView(u, false).badge);
    CHECK(!testVersionView(u, true).badge);
    // Also beside an available regular version
    u.state = frame_updater::UpdateState::Available;
    u.current = "0.7.9";
    CHECK(testVersionView(u, false).badge && !testVersionView(u, false).offered);
    // Not newer than the running one (a stale answer after updating): no badge
    u.current = "0.7.11-beta.1";
    CHECK(!testVersionView(u, false).badge);
    u.current = "0.7.11";
    CHECK(!testVersionView(u, false).badge);
    // No version known yet
    u.state = frame_updater::UpdateState::Unknown;
    u.current = "0.7.10";
    u.testVersion.clear();
    CHECK(!testVersionView(u, false).badge);

    // Running a test version: "Using test version"; off, the hint says it stays until the next regular version
    u.state = frame_updater::UpdateState::UpToDate;
    u.current = "0.7.11-beta.2";
    u.latest = "0.7.10";
    v = testVersionView(u, false);
    CHECK(v.using_ && v.keepHint && !v.badge);
    v = testVersionView(u, true);
    CHECK(v.using_ && !v.keepHint);
    // A newer test version on top of the running one (off): the badge too
    u.testVersion = "0.7.11-beta.3";
    CHECK(testVersionView(u, false).badge);
    u.testVersion.clear();

    // The beta channel offers a test version: "Test version X is available"; a regular one: not
    u.state = frame_updater::UpdateState::Available;
    u.current = "0.7.10";
    u.latest = "0.7.11-beta.1";
    u.prerelease = true;
    CHECK(testVersionView(u, true).offered && !testVersionView(u, true).badge);
    u.latest = "0.7.11";
    u.prerelease = false;
    CHECK(!testVersionView(u, true).offered);
    // Only while it is available
    u.prerelease = true;
    u.state = frame_updater::UpdateState::Installing;
    CHECK(!testVersionView(u, true).offered);

    // Turned off on a test version, the older regular version is offered going back to: on the Version page only, no
    // notice or dot like an update's
    u.state = frame_updater::UpdateState::Available;
    u.current = "0.7.11-beta.2";
    u.latest = "0.7.10";
    u.prerelease = false;
    u.installable = true;
    u.backToStable = true;
    v = testVersionView(u, false);
    CHECK(v.back && v.using_ && v.keepHint && !v.offered && !v.badge);
    CHECK(!updateNotice(u));
    // A newer regular version is a plain update, with the notice
    u.latest = "0.7.11";
    u.backToStable = false;
    CHECK(!testVersionView(u, false).back && updateNotice(u));
    // Installing or installed (going back too) still shows the notice; nothing else does
    u.backToStable = true;
    for (const auto state : {frame_updater::UpdateState::Installing, frame_updater::UpdateState::Installed}) {
        u.state = state;
        CHECK(!testVersionView(u, false).back && updateNotice(u));
    }
    for (const auto state : {frame_updater::UpdateState::Unknown, frame_updater::UpdateState::UpToDate,
                             frame_updater::UpdateState::CheckFailed, frame_updater::UpdateState::InstallFailed}) {
        u.state = state;
        CHECK(!testVersionView(u, false).back && !updateNotice(u));
    }
}

}  // namespace

/**
 * Run the tests.
 * @return 0 if all passed
 */
/**
 * A model with the gaze scale at these values (and these keys locked by the command line).
 * @param values left, right, up, down
 * @param locked keys locked
 * @return the model
 */
PanelModel scaleModel(const double (&values)[4], const std::vector<std::string>& locked = {}) {
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    for (int i = 0; i < 4; ++i) m.config.root.set(kGazeScaleKeys[i / 2][i % 2], JsonValue::makeNumber(values[i]));
    m.status.present = m.status.running = true;  // (keys are locked only while frameeyeosc runs)
    m.status.locked = locked;
    return m;
}

/**
 * The value a change list writes for a key.
 * @param changes the changes
 * @param name the key
 * @return it, or NaN if the key isn't written
 */
double written(const std::vector<SettingChange>& changes, const char* name) {
    for (const SettingChange& change : changes) {
        if (std::string(change.key) == name && change.value.isNumber()) return change.value.number;
    }
    return NAN;
}

/** The gaze scale: shown as percent, its pairs, the locks at start, − / ＋ with the lock closed or open, re-linking. */
void testGazeScale() {
    CHECK(formatPercent(1.0) == "100%" && formatPercent(0.25) == "25%" && formatPercent(1.5) == "150%");
    CHECK(formatPercent(0.05) == "5%" && formatPercent(2.0) == "200%");
    CHECK(formatPercent(0.95) == "95%" && formatPercent(1.05) == "105%" && formatPercent(0.55) == "55%");
    CHECK(formatPercent(NAN) == "—");
    // Its range and step, and the default where the file has none
    for (const auto& pair : kGazeScaleKeys) {
        for (const char* name : pair) {
            const SettingSpec* spec = findSetting(name);
            CHECK(spec != nullptr && spec->min == 0.05 && spec->max == 2.0 && spec->step == 0.05);
            CHECK(spec != nullptr && spec->defaultNumber == 1.0);
        }
    }
    PanelModel plain;
    plain.config.exists = true;
    plain.config.root.type = JsonValue::Type::Object;
    CHECK(SettingsView(plain).number(key::kGazeScaleDown) == 1.0);
    // ...so a file from before it needs nothing done
    plain.config.root.set(key::kVersion, JsonValue::makeNumber(kConfigVersion, true));
    plain.config.root.set(key::kLidWiden, JsonValue::makeString("normal"));
    CHECK(!configNeedsMigration(plain.config.root));
    // The pairs
    CHECK(gazeScalePair(key::kGazeScaleLeft) == 0 && gazeScalePair(key::kGazeScaleRight) == 0);
    CHECK(gazeScalePair(key::kGazeScaleUp) == 1 && gazeScalePair(key::kGazeScaleDown) == 1);
    CHECK(gazeScalePair(key::kGazeGainUp) == -1);
    // At start: closed as left, but open while the two differ
    CHECK(gazeScaleLinkShown(true, 1.0, 1.0) && gazeScaleLinkShown(true, 0.8, 0.8));
    CHECK(!gazeScaleLinkShown(true, 1.2, 0.9) && !gazeScaleLinkShown(false, 1.0, 1.0));
    // ＋ on the left, linked: both go to 105%; open: the left alone
    const PanelModel ones = scaleModel({1.0, 1.0, 1.0, 1.0});
    const SettingsView view(ones);
    std::vector<SettingChange> changes = gazeScaleStep(view, key::kGazeScaleLeft, 1, true);
    CHECK(changes.size() == 2 && std::fabs(written(changes, key::kGazeScaleLeft) - 1.05) < 1e-9 &&
          std::fabs(written(changes, key::kGazeScaleRight) - 1.05) < 1e-9);
    changes = gazeScaleStep(view, key::kGazeScaleLeft, 1, false);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleLeft) - 1.05) < 1e-9);
    // − on the second of a pair, linked, moves the first too
    changes = gazeScaleStep(view, key::kGazeScaleDown, -1, true);
    CHECK(changes.size() == 2 && std::fabs(written(changes, key::kGazeScaleUp) - 0.95) < 1e-9 &&
          std::fabs(written(changes, key::kGazeScaleDown) - 0.95) < 1e-9 && std::isnan(written(changes, key::kGazeScaleLeft)));
    // At the ends (5 % and 200 %): nothing moves past them; one step in from them is 10 % and 195 %
    const PanelModel ends = scaleModel({0.05, 0.05, 2.0, 2.0});
    CHECK(gazeScaleStep(SettingsView(ends), key::kGazeScaleRight, -1, true).empty());
    CHECK(gazeScaleStep(SettingsView(ends), key::kGazeScaleUp, 1, true).empty());
    changes = gazeScaleStep(SettingsView(ends), key::kGazeScaleLeft, 1, false);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleLeft) - 0.1) < 1e-9);
    changes = gazeScaleStep(SettingsView(ends), key::kGazeScaleDown, -1, false);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleDown) - 1.95) < 1e-9);
    // ...and the old ends (25 % and 150 %) go on past them
    const PanelModel oldEnds = scaleModel({0.25, 0.25, 1.5, 1.5});
    changes = gazeScaleStep(SettingsView(oldEnds), key::kGazeScaleRight, -1, false);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleRight) - 0.2) < 1e-9);
    changes = gazeScaleStep(SettingsView(oldEnds), key::kGazeScaleUp, 1, false);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleUp) - 1.55) < 1e-9);
    // Linked, with the other one locked by the command line: only the one pressed; the one pressed locked: nothing
    const PanelModel locked = scaleModel({1.0, 1.0, 1.0, 1.0}, {key::kGazeScaleRight});
    changes = gazeScaleStep(SettingsView(locked), key::kGazeScaleLeft, 1, true);
    CHECK(changes.size() == 1 && std::string(changes[0].key) == key::kGazeScaleLeft);
    CHECK(gazeScaleStep(SettingsView(locked), key::kGazeScaleRight, 1, true).empty());
    // ...so that pair's lock is not usable (drawn open), the other pair's is
    CHECK(!gazeScaleLinkUsable(SettingsView(locked), 0) && gazeScaleLinkUsable(SettingsView(locked), 1));
    CHECK(gazeScaleLinkUsable(view, 0) && gazeScaleLinkUsable(view, 1) && !gazeScaleLinkUsable(view, 2));
    // The first of a pair locked: the second moves on its own
    const PanelModel firstLocked = scaleModel({1.0, 1.0, 1.0, 1.0}, {key::kGazeScaleUp});
    CHECK(!gazeScaleLinkUsable(SettingsView(firstLocked), 1));
    changes = gazeScaleStep(SettingsView(firstLocked), key::kGazeScaleDown, -1, true);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleDown) - 0.95) < 1e-9);
    CHECK(gazeScaleStep(view, key::kGazeGainUp, 1, true).empty());
    // Closing a lock again: the second takes the first (right := left, down := up); nothing when they are the same
    const PanelModel apart = scaleModel({1.2, 0.9, 0.75, 1.1});
    changes = gazeScaleRelink(SettingsView(apart), 0);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleRight) - 1.2) < 1e-9);
    changes = gazeScaleRelink(SettingsView(apart), 1);
    CHECK(changes.size() == 1 && std::fabs(written(changes, key::kGazeScaleDown) - 0.75) < 1e-9);
    CHECK(gazeScaleRelink(view, 0).empty() && gazeScaleRelink(view, 1).empty() && gazeScaleRelink(view, 2).empty());
    CHECK(gazeScaleRelink(SettingsView(scaleModel({1.2, 0.9, 1.0, 1.0}, {key::kGazeScaleRight})), 0).empty());
    // The eye fit leaves it alone: neither "Reset" nor a fit's values touch it
    const std::vector<std::string> keys = fitResetKeys();
    for (const auto& pair : kGazeScaleKeys) {
        for (const char* name : pair) CHECK(std::find(keys.begin(), keys.end(), name) == keys.end());
    }
    JsonValue root = scaleModel({1.2, 0.9, 0.75, 1.1}).config.root;
    applyFitValues(root, measured(true), gaze_fit::Mode::Full);
    CHECK(std::fabs(numberIn(root, key::kGazeScaleLeft) - 1.2) < 1e-9 && std::fabs(numberIn(root, key::kGazeScaleDown) - 1.1) < 1e-9);
}

/**
 * A config root parsed from text (the test fails if it doesn't parse).
 * @param text the JSON
 * @return the root
 */
JsonValue rootOf(const std::string& text) {
    JsonValue root;
    std::string error;
    CHECK(parseJson(text, root, error) && root.isObject());
    return root;
}

/**
 * The entry at a place of a root's extra_outputs, written out ("" = none).
 * @param root the root
 * @param index the place
 * @return its JSON
 */
std::string entryText(const JsonValue& root, int index) {
    return extras::rawEntry(root, index);
}

/** extra_outputs as the panel reads it: each entry and why it can't be used, as frameeyeosc reads it. */
void testExtrasRead() {
    using extras::Problem;
    // Missing or null: none, and "Add" can make the list; not a list: none, and nothing can be added
    CHECK(extras::readList(nullptr).isList && extras::readList(nullptr).entries.empty());
    JsonValue null;
    CHECK(extras::readList(&null).isList);
    JsonValue text = JsonValue::makeString("oops");
    CHECK(!extras::readList(&text).isList && extras::readList(&text).entries.empty());
    const JsonValue root = rootOf(R"j({"extra_outputs": [
        {"format": "feo1", "host": "main", "port": 11113},
        {"name": "Gaze", "enabled": false, "format": "osc", "host": "192.168.1.30", "port": 9015},
        {"format": "feo1", "host": "main", "port": 11114, "pupils": true},
        {"format": "feo2", "host": "main", "port": 11115},
        {"format": "feo1", "host": "main", "port": 11116, "enabled": "yes"},
        {"format": "osc", "host": "a b", "port": 9015},
        {"format": "tracking_eye", "host": "main", "port": 9015},
        {"format": "osc", "host": "main", "port": 9015, "lids": true},
        {"format": "feo1", "host": "main", "port": 0},
        {"name": "Way too long a name", "format": "feo1", "host": "main", "port": 11117},
        7
    ]})j");
    const extras::List list = extras::readList(root.get(key::kExtraOutputs));
    CHECK(list.isList && list.entries.size() == 11);
    if (list.entries.size() != 11) return;
    const auto& e = list.entries;
    CHECK(e[0].name == "App 1" && e[0].enabled && e[0].format == "feo1" && e[0].host == "main" && e[0].port == 11113);
    CHECK(e[0].problem == Problem::None);
    CHECK(e[1].name == "Gaze" && !e[1].enabled && e[1].format == "osc" && e[1].problem == Problem::None);
    CHECK(e[1].index == 1);
    // A key or a format of a newer version: that entry only (an earlier draft's tracking_eye and lids too: never released)
    CHECK(e[2].problem == Problem::Newer && e[3].problem == Problem::Newer);
    CHECK(e[6].problem == Problem::Newer && e[7].problem == Problem::Newer);
    // enabled not a bool, a host with a space, port 0, a long name, not an object: written wrong
    for (int i : {4, 5, 8, 9, 10}) CHECK(e[static_cast<size_t>(i)].problem == Problem::Invalid);
    CHECK(e[9].name == "App 10" && e[10].name == "App 11");
    // "EyeTrackingActive type" on the Output tab: VRChat directly always; LiveLink and FrameEyeOSC while an osc entry
    // is there (here the second one, switched off: it still counts)
    for (const char* output : {kOutputVrchat, kOutputLivelink, kOutputModule}) CHECK(activeTypeRowShown(output, list));
    // ...not with only feo1 entries, none, or an osc entry after the first three (never used)
    const JsonValue feo1Only = rootOf(R"j({"extra_outputs": [{"format": "feo1", "host": "main", "port": 11113},
        {"format": "feo1", "host": "main", "port": 11114}, {"format": "feo1", "host": "main", "port": 11115},
        {"format": "osc", "host": "main", "port": 9015}]})j");
    for (const extras::List& other : {extras::readList(feo1Only.get(key::kExtraOutputs)), extras::readList(nullptr)}) {
        CHECK(activeTypeRowShown(kOutputVrchat, other));
        CHECK(!activeTypeRowShown(kOutputLivelink, other) && !activeTypeRowShown(kOutputModule, other));
    }
    // After the first three: not used (when nothing else is wrong)
    const JsonValue four = rootOf(R"j({"extra_outputs": [
        {"format": "feo1", "host": "main", "port": 1}, {"format": "feo1", "host": "main", "port": 2},
        {"format": "feo1", "host": "main", "port": 3}, {"format": "feo1", "host": "::1", "port": 4}]})j");
    const extras::List more = extras::readList(four.get(key::kExtraOutputs));
    CHECK(more.entries.size() == 4 && more.entries[2].problem == Problem::None);
    CHECK(more.entries.size() == 4 && more.entries[3].problem == Problem::Limit);
    // The settings in effect (while locked): frameeyeosc's own reading, its error saying why
    const JsonValue effective = rootOf(R"j({"extra_outputs": [
        {"name": "App 1", "enabled": true, "format": "feo1", "host": "192.168.0.60", "port": 11113, "error": null},
        {"name": "App 2", "enabled": false, "format": null, "host": "", "port": 0,
         "error": "unknown key \"pupils\" (written by a newer frameeyeosc?)"}]})j");
    const extras::List locked = extras::readList(effective.get(key::kExtraOutputs), true);
    CHECK(locked.entries.size() == 2);
    if (locked.entries.size() == 2) {
        CHECK(locked.entries[0].problem == Problem::None && locked.entries[0].host == "192.168.0.60");
        CHECK(locked.entries[1].problem == Problem::Newer && !locked.entries[1].error.empty());
    }
    // ...and the model reads that one while extra_outputs is locked, config.json's otherwise
    PanelModel m;
    m.config.root = root;
    CHECK(extrasList(m).entries.size() == 11);
    m.status = parseStatus(R"j({"pid": 1, "locked": ["extra_outputs"], "effective": )j" + writeJson(effective) + "}", 0,
                           false);
    CHECK(extrasList(m).entries.size() == 2);
}

/**
 * Hand-written entries the way frameeyeosc's parse_extra reads them (config.rs): a port must be a whole number written
 * as one (as_u64: 9015.0 and 9015e0 are not), and a host with a colon must be a real IPv6 address (host_ok); white
 * space is Unicode's.
 */
void testExtrasCoreEdges() {
    const auto problem = [](const std::string& entry) {
        const JsonValue root = rootOf("{\"extra_outputs\": [" + entry + "]}");
        const extras::List list = extras::readList(root.get(key::kExtraOutputs));
        return list.entries.size() == 1 ? list.entries[0].problem : extras::Problem::Limit;
    };
    using extras::Problem;
    const auto feo = [](const std::string& host, const std::string& port) {
        return "{\"format\": \"feo1\", \"host\": \"" + host + "\", \"port\": " + port + "}";
    };
    CHECK(problem(feo("main", "9015")) == Problem::None);
    CHECK(problem(feo("main", "9015.0")) == Problem::Invalid);
    CHECK(problem(feo("main", "9015e0")) == Problem::Invalid);
    CHECK(problem(feo("main", "9015.5")) == Problem::Invalid);
    CHECK(problem(feo("main", "-9015")) == Problem::Invalid);
    CHECK(problem(feo("main", "65536")) == Problem::Invalid && problem(feo("main", "65535")) == Problem::None);
    CHECK(problem(feo("main", "\"9015\"")) == Problem::Invalid);
    // IPv6: only real addresses (no scope); anything else with a colon is a port written into the host
    for (const char* good : {"::1", "2001:db8::1", "fe80::1", "::ffff:192.168.0.1", "dead::beef"}) {
        CHECK(problem(feo(good, "11113")) == Problem::None);
    }
    for (const char* bad : {"dead:beef", "fe80::1%eth0", "host:9000", "192.168.0.10:11113", ":::", "1:2:3:4:5:6:7:8:9",
                            "::ffff:192.168.01.1", "[::1]"}) {
        CHECK(problem(feo(bad, "11113")) == Problem::Invalid);
    }
    // A host name: anything without a colon or white space (Unicode's too: an ideographic space, a no-break space)
    CHECK(problem(feo("bridge-pc.local", "11113")) == Problem::None);
    CHECK(problem(feo("bridge_pc", "11113")) == Problem::None);
    CHECK(problem(feo("a b", "11113")) == Problem::Invalid && problem(feo("a\\tb", "11113")) == Problem::Invalid);
    CHECK(problem(feo("a　b", "11113")) == Problem::Invalid);
    CHECK(problem(feo("a b", "11113")) == Problem::Invalid);
    CHECK(problem(feo("ブリッジ", "11113")) == Problem::None);
    CHECK(problem(feo("", "11113")) == Problem::Invalid);
    // bundle and max_rate: osc only (off they are fine on feo1 too), a bool and 1-1000 or null
    const auto osc = [](const std::string& more) {
        return "{\"format\": \"osc\", \"host\": \"127.0.0.1\", \"port\": 9000" + more + "}";
    };
    CHECK(problem(osc(", \"bundle\": true, \"max_rate\": 45")) == Problem::None);
    CHECK(problem(osc(", \"bundle\": false, \"max_rate\": null")) == Problem::None);
    CHECK(problem(osc(", \"max_rate\": 22.5")) == Problem::None && problem(osc(", \"max_rate\": 1000")) == Problem::None);
    CHECK(problem(osc(", \"bundle\": 1")) == Problem::Invalid);
    CHECK(problem(osc(", \"max_rate\": 0")) == Problem::Invalid);
    CHECK(problem(osc(", \"max_rate\": 1001")) == Problem::Invalid);
    CHECK(problem(osc(", \"max_rate\": \"45\"")) == Problem::Invalid);
    CHECK(problem("{\"format\": \"feo1\", \"host\": \"x\", \"port\": 1, \"bundle\": true}") == Problem::Invalid);
    CHECK(problem("{\"format\": \"feo1\", \"host\": \"x\", \"port\": 1, \"max_rate\": 45}") == Problem::Invalid);
    CHECK(problem("{\"format\": \"feo1\", \"host\": \"x\", \"port\": 1, \"bundle\": false, \"max_rate\": null}") ==
          Problem::None);
}

/** The address kinds, as frameeyeosc's dest.rs sorts them, and what the host step says. */
void testExtrasAddresses() {
    using extras::Net;
    CHECK(extras::classify("192.168.1.20") == Net::Lan && extras::classify("10.0.0.5") == Net::Lan);
    CHECK(extras::classify("172.16.0.1") == Net::Lan && extras::classify("172.31.255.1") == Net::Lan);
    CHECK(extras::classify("172.32.0.1") == Net::Public && extras::classify("127.0.0.1") == Net::Lan);
    CHECK(extras::classify("169.254.3.4") == Net::Lan && extras::classify("100.64.0.1") == Net::Vpn);
    CHECK(extras::classify("100.127.255.255") == Net::Vpn && extras::classify("100.128.0.1") == Net::Public);
    CHECK(extras::classify("203.0.113.5") == Net::Public && extras::classify("8.8.8.8") == Net::Public);
    CHECK(extras::classify("255.255.255.255") == Net::Broadcast && extras::classify("224.0.0.1") == Net::Multicast);
    CHECK(extras::classify("239.1.2.3") == Net::Multicast && extras::classify("0.0.0.0") == Net::Unspecified);
    CHECK(extras::classify("192.168.1") == Net::Invalid && extras::classify("192.168.01.2") == Net::Invalid);
    CHECK(extras::classify("main") == Net::Invalid && extras::classify("") == Net::Invalid);
    using extras::HostCheck;
    extras::Draft d = extras::newDraft(0);
    CHECK(extras::checkHost(d, true) == HostCheck::Ok);  // main
    d.host = extras::HostChoice::Ip;
    CHECK(extras::checkHost(d, true) == HostCheck::Empty && !extras::hostUsable(HostCheck::Empty));
    d.ip = "192.168.";
    CHECK(extras::checkHost(d, true) == HostCheck::Typing && !extras::hostUsable(HostCheck::Typing));
    d.ip = "192.168.1.30";
    CHECK(extras::checkHost(d, true) == HostCheck::Lan && extras::hostUsable(HostCheck::Lan));
    d.ip = "100.101.5.7";
    CHECK(extras::checkHost(d, true) == HostCheck::Vpn && extras::hostUsable(HostCheck::Vpn));
    // A public address: Next only with lan_only off
    d.ip = "203.0.113.5";
    CHECK(extras::checkHost(d, true) == HostCheck::PublicBlocked && !extras::hostUsable(HostCheck::PublicBlocked));
    CHECK(extras::checkHost(d, false) == HostCheck::Public && extras::hostUsable(HostCheck::Public));
    // Never, whatever lan_only says
    for (const bool lanOnly : {true, false}) {
        d.ip = "255.255.255.255";
        CHECK(extras::checkHost(d, lanOnly) == HostCheck::Broadcast);
        d.ip = "224.0.0.251";
        CHECK(extras::checkHost(d, lanOnly) == HostCheck::Multicast);
        d.ip = "0.0.0.0";
        CHECK(extras::checkHost(d, lanOnly) == HostCheck::Unspecified);
    }
    for (const HostCheck never : {HostCheck::Broadcast, HostCheck::Multicast, HostCheck::Unspecified}) {
        CHECK(!extras::hostUsable(never));
    }
    // A host the keypad can't type, kept as config.json has it
    d.host = extras::HostChoice::Keep;
    d.kept = "bridge-pc.local";
    CHECK(extras::checkHost(d, true) == HostCheck::Ok && extras::draftHost(d) == "bridge-pc.local");
}

/** The add / change flow's draft: from an entry, choosing a format (its own port), the host it writes. */
void testExtrasDraft() {
    extras::Draft d = extras::newDraft(1);
    CHECK(d.name == "App 2" && d.edit < 0 && d.format.empty() && d.host == extras::HostChoice::Main);
    extras::chooseFormat(d, extras::kOsc);
    CHECK(d.format == "osc" && d.port == 9015);
    d.port = 9100;
    extras::chooseFormat(d, extras::kOsc);
    CHECK(d.port == 9100);  // the same one keeps the port
    extras::chooseFormat(d, extras::kFeo1);
    CHECK(d.format == "feo1" && d.port == 11113);
    extras::chooseFormat(d, "feo2");
    CHECK(d.format == "feo1");
    const JsonValue root = rootOf(R"j({"extra_outputs": [
        {"format": "osc", "host": "100.101.5.7", "port": 9016},
        {"name": "Bridge", "format": "feo1", "host": "bridge-pc.local", "port": 11113},
        {"format": "feo1", "host": "auto", "port": 11113},
        {"format": "feo1", "host": "127.0.0.1", "port": 11113}]})j");
    const extras::List list = extras::readList(root.get(key::kExtraOutputs));
    extras::Draft e = extras::draftOf(list.entries[0], entryText(root, 0));
    CHECK(e.edit == 0 && e.format == "osc" && e.host == extras::HostChoice::Ip && e.ip == "100.101.5.7");
    CHECK(e.port == 9016 && e.original == entryText(root, 0) && e.name == "App 1");
    e = extras::draftOf(list.entries[1], entryText(root, 1));
    CHECK(e.host == extras::HostChoice::Keep && e.kept == "bridge-pc.local" && e.name == "Bridge");
    CHECK(extras::draftOf(list.entries[2], "").host == extras::HostChoice::Auto);
    CHECK(extras::draftOf(list.entries[3], "").host == extras::HostChoice::Frame);
    CHECK(extras::draftHost(extras::draftOf(list.entries[3], "")) == "127.0.0.1");
}

/**
 * Writing the list: added at the end, one changed in place and one taken out, each leaving every other entry exactly
 * as it was and keeping the keys a newer frameeyeosc wrote in the one it changes; nothing written over another change.
 */
void testExtrasWrite() {
    const std::string text = R"j({
  "output": "frameeyeosc",
  "extra_outputs": [
    {"name": "Bridge", "format": "feo1", "host": "192.168.0.10", "port": 11113, "pupils": true, "max_hz": 60,
     "later": {"list": [1, 2.5, "x"], "on": false}},
    {"format": "osc", "host": "main", "port": 9015, "extensions": ["timing"]},
    {"enabled": false, "format": "feo1", "host": "127.0.0.1", "port": 11114}
  ],
  "a_newer_key": [1, 2]
})j";
    JsonValue root = rootOf(text);
    const std::string first = entryText(root, 0);
    const std::string third = entryText(root, 2);
    const extras::List list = extras::readList(root.get(key::kExtraOutputs));
    // Change the second: format, host, port written in its place; its other keys, and the other entries, as they were
    extras::Draft d = extras::draftOf(list.entries[1], entryText(root, 1));
    extras::chooseFormat(d, extras::kFeo1);
    d.host = extras::HostChoice::Ip;
    d.ip = "192.168.0.20";
    std::string error;
    CHECK(extras::applyDraft(root, d, error));
    // ...through the text, as the file goes
    root = rootOf(writeJson(root));
    CHECK(entryText(root, 0) == first && entryText(root, 2) == third);
    const JsonValue* list2 = root.get(key::kExtraOutputs);
    CHECK(list2 != nullptr && list2->items.size() == 3);
    if (list2 == nullptr || list2->items.size() != 3) return;
    const JsonValue& changed = list2->items[1];
    CHECK(changed.get("format")->text == "feo1" && changed.get("host")->text == "192.168.0.20");
    CHECK(changed.get("port")->number == 11113 && changed.get("port")->integer);
    CHECK(changed.get("enabled") != nullptr && changed.get("enabled")->boolean);
    // (a newer version's key kept, as it was)
    const JsonValue* kept = changed.get("extensions");
    CHECK(kept != nullptr && kept->isArray() && kept->items.size() == 1 && kept->items[0].text == "timing");
    CHECK(root.get("a_newer_key") != nullptr && root.get("output")->text == "frameeyeosc");
    // The first one's value is still exactly what was read (numbers, nested lists and objects)
    const JsonValue* later = list2->items[0].get("later");
    CHECK(later != nullptr && later->get("list") != nullptr && later->get("list")->items.size() == 3);
    CHECK(later != nullptr && later->get("list")->items[1].number == 2.5);
    // Changed meanwhile (another write, or by hand): nothing written
    extras::Draft stale = extras::draftOf(extras::readList(root.get(key::kExtraOutputs)).entries[0], first);
    stale.original = R"j({"name": "Bridge"})j";
    const std::string before = writeJson(root);
    CHECK(!extras::applyDraft(root, stale, error) && !error.empty() && writeJson(root) == before);
    CHECK(!extras::removeEntry(root, 0, stale.original, error) && writeJson(root) == before);
    // Turned off and on: only "enabled"
    CHECK(extras::setEnabled(root, 0, false, error));
    CHECK(entryText(root, 0).find("\"enabled\": false") != std::string::npos);
    CHECK(extras::setEnabled(root, 0, true, error) && entryText(root, 2) == third);
    CHECK(!extras::setEnabled(root, 5, true, error));
    // Three already: no room
    extras::Draft add = extras::newDraft(3);
    extras::chooseFormat(add, extras::kOsc);
    const size_t count = root.get(key::kExtraOutputs)->items.size();
    CHECK(!extras::applyDraft(root, add, error) && root.get(key::kExtraOutputs)->items.size() == count);
    // Take the second out: the others exactly as they were, in their order
    const std::string firstNow = entryText(root, 0);
    CHECK(extras::removeEntry(root, 1, entryText(root, 1), error));
    CHECK(root.get(key::kExtraOutputs)->items.size() == 2 && entryText(root, 0) == firstNow);
    CHECK(entryText(root, 1) == third);
    CHECK(!extras::removeEntry(root, 7, "", error));
    // Added at the end: enabled, format, host and port; no name, so it is "App N"
    add.host = extras::HostChoice::Frame;
    CHECK(extras::applyDraft(root, add, error));
    const extras::List after = extras::readList(root.get(key::kExtraOutputs));
    CHECK(after.entries.size() == 3 && after.entries[2].name == "App 3" && after.entries[2].host == "127.0.0.1");
    CHECK(after.entries.size() == 3 && after.entries[2].format == "osc" && after.entries[2].port == 9015 &&
          after.entries[2].problem == extras::Problem::None && after.entries[2].enabled);
    // (exactly these keys: no lids any more)
    CHECK(entryText(root, 2) == writeJson(rootOf(R"j({"enabled": true, "format": "osc", "host": "127.0.0.1",
                                                      "port": 9015})j")));
    // No list yet: made; a list that isn't one: left alone
    JsonValue fresh = rootOf(R"j({"output": "vrchat"})j");
    extras::Draft feo = extras::newDraft(0);
    extras::chooseFormat(feo, extras::kFeo1);
    CHECK(extras::applyDraft(fresh, feo, error));
    CHECK(fresh.get(key::kExtraOutputs) != nullptr && fresh.get(key::kExtraOutputs)->items.size() == 1);
    CHECK(entryText(fresh, 0) ==
          writeJson(rootOf(R"j({"enabled": true, "format": "feo1", "host": "main", "port": 11113})j")));
    JsonValue odd = rootOf(R"j({"extra_outputs": {"format": "feo1"}})j");
    const std::string oddText = writeJson(odd);
    CHECK(!extras::applyDraft(odd, feo, error) && writeJson(odd) == oddText);
    // Not finished (no format): nothing
    CHECK(!extras::applyDraft(fresh, extras::newDraft(1), error));
    // bundle and max_rate stay through a change that keeps osc, and go with a change to feo1
    JsonValue bundled = rootOf(R"j({"extra_outputs": [{"format": "osc", "host": "127.0.0.1", "port": 9000,
                                                       "bundle": true, "max_rate": 45}]})j");
    const extras::List bundledList = extras::readList(bundled.get(key::kExtraOutputs));
    CHECK(bundledList.entries.size() == 1 && bundledList.entries[0].problem == extras::Problem::None);
    if (bundledList.entries.size() != 1) return;
    extras::Draft keep = extras::draftOf(bundledList.entries[0], entryText(bundled, 0));
    keep.port = 9001;
    CHECK(extras::applyDraft(bundled, keep, error));
    CHECK(entryText(bundled, 0) == writeJson(rootOf(R"j({"format": "osc", "host": "127.0.0.1", "port": 9001,
                                                         "bundle": true, "max_rate": 45, "enabled": true})j")));
    extras::Draft toFeo = extras::draftOf(extras::readList(bundled.get(key::kExtraOutputs)).entries[0],
                                          entryText(bundled, 0));
    extras::chooseFormat(toFeo, extras::kFeo1);
    CHECK(extras::applyDraft(bundled, toFeo, error));
    const extras::List feoList = extras::readList(bundled.get(key::kExtraOutputs));
    CHECK(feoList.entries.size() == 1 && feoList.entries[0].problem == extras::Problem::None);
    CHECK(entryText(bundled, 0).find("bundle") == std::string::npos);
    CHECK(entryText(bundled, 0).find("max_rate") == std::string::npos);
}

/** A destination the draft repeats: the main output's, the pupils', another turned-on entry's. */
void testExtrasClash() {
    PanelModel m;
    m.config.root = rootOf(R"j({"output": "frameeyeosc", "extra_outputs": [
        {"format": "feo1", "host": "192.168.0.60", "port": 11113},
        {"enabled": false, "format": "feo1", "host": "192.168.0.60", "port": 11114},
        {"format": "osc", "host": "main", "port": 9015}]})j");
    // Not running: the main output as set (auto, its default port)
    extras::Taken taken = extrasTaken(m);
    CHECK(taken.mainHost == "auto" && taken.mainPort == 11112 && taken.steamLink.empty() && taken.pupilHost.empty());
    const extras::List list = extrasList(m);
    extras::Draft d = extras::newDraft(3);
    extras::chooseFormat(d, extras::kFeo1);
    int other = -1;
    d.port = 11112;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::Main);  // main follows the main output
    d.host = extras::HostChoice::Auto;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::Main);  // ...the Steam Link PC, as is the main
    // Running: the address it sends to now
    m.status = parseStatus(R"j({"pid": 1, "target_mode": "auto", "target": "192.168.0.60:11112",
        "pupil_target": "192.168.0.60:9000", "extras": []})j", 0, false);
    taken = extrasTaken(m);
    CHECK(taken.mainHost == "192.168.0.60" && taken.mainPort == 11112 && taken.steamLink == "192.168.0.60");
    CHECK(taken.pupilHost == "192.168.0.60" && taken.pupilPort == 9000);
    d.host = extras::HostChoice::Ip;
    d.ip = "192.168.0.60";
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::Main);
    d.port = 9000;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::Pupils);
    // Another entry's (turned on): a duplicate; one turned off doesn't count
    d.port = 11113;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::Duplicate && other == 0);
    d.port = 11114;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::None);
    // "main" is the main output's address: the third entry's 9015
    d.port = 9015;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::Duplicate && other == 2);
    // ...but not itself while it is being changed
    extras::Draft self = extras::draftOf(list.entries[2], extras::rawEntry(m.config.root, 2));
    CHECK(extras::findClash(self, list, taken, other) == extras::Clash::None);
    d.port = 9016;
    CHECK(extras::findClash(d, list, taken, other) == extras::Clash::None);
    CHECK(portOfTarget("192.168.0.60:9000") == 9000 && portOfTarget("[::1]:11113") == 11113);
    CHECK(portOfTarget("192.168.0.60") == 0 && portOfTarget("") == 0);
}

/**
 * status.json's destinations from frameeyeosc 0.10 (extras, lan_only, the main output's and the pupils' kind and
 * refusal), and from an older one (none of them: the panel doesn't show their state).
 */
void testExtrasStatus() {
    const EyeStatus old = parseStatus(R"j({"pid": 1, "target": "192.168.0.60:9000"})j", 0, false);
    CHECK(old.present && !old.extrasKnown && old.extras.empty() && old.net.empty() && old.refused.empty());
    const EyeStatus s = parseStatus(R"j({"pid": 1, "target": null, "lan_only": false, "net": null,
        "refused": "public address", "pupil_net": "lan", "pupil_refused": null, "extras": [
        {"index": 1, "name": "App 1", "enabled": true, "format": "feo1", "host": "main", "port": 11113,
         "sending": true, "target": "192.168.0.60:11113", "net": "lan", "rate": 89.6, "dropped_rate": 0.0,
         "refused": null, "last_error": null},
        {"index": 2, "name": "App 2", "enabled": false, "format": null, "host": "", "port": 0,
         "sending": false, "target": null, "net": null, "rate": 0.0, "dropped_rate": 0.0,
         "refused": "unknown key \"pupils\" (written by a newer frameeyeosc?)", "last_error": null},
        {"index": 3, "name": "Gaze", "enabled": true, "format": "osc", "host": "auto", "port": 9015,
         "sending": true, "target": null, "net": null, "rate": 0.0, "dropped_rate": 0.0,
         "refused": null, "last_error": "no Steam Link"}]})j",
                                    0, false);
    CHECK(s.extrasKnown && !s.lanOnly && s.net.empty() && s.refused == "public address" && s.pupilNet == "lan");
    CHECK(s.extras.size() == 3);
    if (s.extras.size() != 3) return;
    CHECK(s.extras[0].index == 1 && s.extras[0].sending && s.extras[0].target == "192.168.0.60:11113");
    CHECK(s.extras[0].net == "lan" && s.extras[0].port == 11113 && s.extras[0].rate > 89);
    CHECK(s.extras[1].format.empty() && !s.extras[1].enabled && s.extras[1].refused.find("newer") != std::string::npos);
    CHECK(s.extras[2].format == "osc" && s.extras[2].lastError == "no Steam Link" && s.extras[2].target.empty());
    // lan_only missing (but extras there) reads as on, its default
    CHECK(parseStatus(R"j({"pid": 1, "extras": []})j", 0, false).lanOnly);
    // lan_only is a setting with the default on; "Reset all" puts it back
    const SettingSpec* spec = findSetting(key::kLanOnly);
    CHECK(spec != nullptr && spec->type == SettingType::Bool && spec->defaultNumber == 1);
    CHECK(findSetting(key::kExtraOutputs) == nullptr);
}

/** What the eyeball source does now: from the setting and frameeyeosc's status together. */
void testEyeballNow() {
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    m.status.running = true;
    m.status.eyeball = "in_use";
    // Valve chosen (the default): not chosen, whatever the status says
    CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::NotChosen);
    for (const char* source : {"eyeball", "pupil"}) {
        m.config.root.set(key::kGazeSource, JsonValue::makeString(source));
        m.status.eyeball = "in_use";
        CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::InUse);
        m.status.eyeball = "no_map";
        CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::NoMap);
        m.status.eyeball = "no_camera";
        CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::NoCamera);
        m.status.eyeball = "no_calibration";
        CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::NoCamera);
        // An older frameeyeosc, or one not running: not known, so treated as not chosen
        m.status.eyeball.clear();
        CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::NotChosen);
        m.status.eyeball = "in_use";
        m.status.running = false;
        CHECK(eyeballNow(SettingsView(m), m.status) == EyeballNow::NotChosen);
        m.status.running = true;
    }
    // The whole fit's four corners: with a camera source, or with the eye cameras' values reaching frameeyeosc whatever
    // the source (it makes both camera maps then too)
    CHECK(fitCorners(SettingsView(m), m.status));
    m.config.root.set(key::kGazeSource, JsonValue::makeString("valve"));
    CHECK(!fitCorners(SettingsView(m), m.status));
    m.status.camera.known = true;
    m.status.camera.present = true;
    CHECK(fitCorners(SettingsView(m), m.status));
    m.status.running = false;
    CHECK(!fitCorners(SettingsView(m), m.status));
}

/**
 * Whether switching to a source on the Eye fit tab sends its gaze at once (its detail panel's button says the whole
 * fit comes next otherwise): Valve always; a camera source once its map file is there, and not while frameeyeosc says
 * the chosen one waits for its map.
 */
void testGazeSourceMapReady() {
    using gaze_measure::GazeSource;
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    m.status.running = true;
    // No map files (none next to a config.json in a folder that isn't there, nor without a folder)
    m.cameraMaps[0] = m.cameraMaps[1] = true;
    m.configPath = "/nonexistent-frameeyeosc-test/config.json";
    readCameraMaps(m);
    CHECK(!m.cameraMaps[0] && !m.cameraMaps[1]);
    m.configPath = "config.json";
    readCameraMaps(m);
    CHECK(!m.cameraMaps[0] && !m.cameraMaps[1]);
    const SettingsView v(m);
    CHECK(gazeSourceMapReady(m, v, GazeSource::Valve));
    CHECK(!gazeSourceMapReady(m, v, GazeSource::Eyeball) && !gazeSourceMapReady(m, v, GazeSource::Pupil));
    // Each camera source by its own file ([0] the eyeball's, [1] the pupil position's)
    m.cameraMaps[1] = true;
    CHECK(!gazeSourceMapReady(m, v, GazeSource::Eyeball) && gazeSourceMapReady(m, v, GazeSource::Pupil));
    m.cameraMaps[0] = true;
    CHECK(gazeSourceMapReady(m, v, GazeSource::Eyeball));
    // The one chosen waiting for its map (its file not read yet, or not used): not ready; the other one still is
    m.config.root.set(key::kGazeSource, JsonValue::makeString("pupil"));
    m.status.eyeball = "no_map";
    CHECK(!gazeSourceMapReady(m, v, GazeSource::Pupil) && gazeSourceMapReady(m, v, GazeSource::Eyeball));
    m.status.eyeball = "in_use";
    CHECK(gazeSourceMapReady(m, v, GazeSource::Pupil));
}

int main() {
    testGazeSourceMapReady();
    testEyeballNow();
    testExtrasRead();
    testExtrasCoreEdges();
    testExtrasAddresses();
    testExtrasDraft();
    testExtrasWrite();
    testExtrasClash();
    testExtrasStatus();
    testGazeScale();
    testFitResetsScales();
    testFitWritesPolicy();
    testResetClearsScales();
    testCenterReset();
    testPupilKeys();
    testPupilWritesPassTheCore();
    testRecenterDefault();
    testOutputArgs();
    testWidenState();
    testWidenSlider();
    testLidPresets();
    testMigrateLidScales();
    testMigrateLidOpenSnap();
    testMigrateRemovedSettings();
    testSourceError();
    testDominantEyeAndSaturation();
    testTrackerRateCause();
    testGazePresets();
    testMigrateGazePresets();
    testMigrateFitPolicy();
    testMigrateEyeOffsets();
    testSteamlinkParams();
    testNativeEyes();
    testVrcFaceTracking();
    testCameraLids();
    testWiden();
    testBrowSettings();
    testOwnEyeGazeSetting();
    testGazeDebugRings();
    testCameraStatus();
    testSourceRaw();
    testLidsFromCameras();
    testCameraHalfLids();
    testWarmingShown();
    testCameraLine();
    testPupilsToVrchat();
    testCameraBrief();
    testPupilBits();
    testLearnedAndHelpRows();
    testUpdateNotes();
    testTestVersionView();
    if (gFailures == 0) std::printf("model-test: all passed\n");
    return gFailures == 0 ? 0 : 1;
}

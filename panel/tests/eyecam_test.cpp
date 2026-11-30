// Tests for the eye capture tab's logic (eyecam.cpp): reading eyecam-rec's status.json (every state, missing and odd
// fields), when the tab shows (stale, stopped, missing), the step texts in both languages, when the full-view light
// shows and how it fades (and when it goes at once), the light warning before a start and the commands it sends, the
// calibrations (their commands, what ran last), the setup checklist (its step for every combination, how the setup's
// calibration ends, the screens, the Konsole command lines it starts), the pupils per eye and the eyes a calibration
// failed on (or went through without), and the control socket against a stand-in recorder in a temporary folder
// (never the real one; nothing is started), and a recording's step chips (eyecam's protocol files, which of them fit).
// Built with the panel as eyecam-test; exits non-zero on failure.
#include "eyecam.h"
#include "json.h"
#include "setup_tools.h"

#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/un.h>
#include <unistd.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <sstream>
#include <string>
#include <thread>
#include <tuple>
#include <utility>
#include <vector>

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
 * Compare two texts, printing both when they differ.
 * @param got the text made
 * @param expected the text wanted
 * @param line where
 */
void same(const std::string& got, const std::string& expected, int line) {
    if (got == expected) return;
    ++gFailures;
    std::fprintf(stderr, "FAILED line %d:\n  got      \"%s\"\n  expected \"%s\"\n", line, got.c_str(), expected.c_str());
}

#define SAME(got, expected) same((got), (expected), __LINE__)

using eyecam::Fill;
using eyecam::State;
using eyecam::Status;

/** Unix time the tests pretend it is. */
constexpr double kNow = 1'790'000'000.0;

/**
 * A status.json the way eyecam-rec writes it while recording.
 * @param state the state
 * @param label the step label
 * @return the JSON text
 */
std::string fullStatus(const std::string& state, const std::string& label) {
    return "{\"state\": \"" + state + "\", \"message\": \"右目が暗いです\", \"locked\": true, \"fps_l\": 30.2, "
           "\"fps_r\": 29.5, \"step_index\": 6, \"step_count\": 9, \"step_label\": \"" + label + "\", "
           "\"step_remaining_s\": 3.25, \"elapsed_s\": 81.5, \"total_s\": 120, "
           "\"session_dir\": \"/home/steamos/eyecam/s1\", \"protocol\": \"default\"}";
}

void testParse() {
    // Every state the recorder writes
    const struct {
        const char* text;
        State state;
    } kStates[] = {{"waiting_fds", State::WaitingFds}, {"idle", State::Idle},   {"searching", State::Searching},
                   {"recording", State::Recording},    {"error", State::Error}, {"stopped", State::Stopped},
                   {"calibrating", State::Calibrating}, {"paused", State::Unknown}};
    for (const auto& item : kStates) {
        const Status s = eyecam::parseStatus(fullStatus(item.text, "normal"), kNow);
        CHECK(s.present);
        CHECK(s.state == item.state);
        SAME(s.stateText, item.text);
    }

    // All fields
    const Status s = eyecam::parseStatus(fullStatus("recording", "bright"), kNow - 0.2);
    CHECK(s.present);
    CHECK(s.readError.empty());
    CHECK(s.mtime == kNow - 0.2);
    SAME(s.message, "右目が暗いです");
    CHECK(s.locked);
    CHECK(std::fabs(s.fpsL - 30.2) < 1e-9 && std::fabs(s.fpsR - 29.5) < 1e-9);
    CHECK(s.stepIndex == 6 && s.stepCount == 9);
    SAME(s.stepLabel, "bright");
    CHECK(std::fabs(s.stepRemainingS - 3.25) < 1e-9);
    CHECK(std::fabs(s.elapsedS - 81.5) < 1e-9 && std::fabs(s.totalS - 120) < 1e-9);
    SAME(s.sessionDir, "/home/steamos/eyecam/s1");
    SAME(s.protocol, "default");
    // (no calibration fields: an eyecam-rec before them)
    CHECK(s.calibState == 0 && !s.recalibSuggested && !s.live && std::isnan(s.liveMs));

    // The calibration and live fields
    {
        const Status c = eyecam::parseStatus(
            "{\"state\": \"calibrating\", \"locked\": true, \"step_index\": 2, \"step_count\": 6, "
            "\"step_label\": \"normal\", \"step_remaining_s\": 4.5, \"calib_state\": 2, "
            "\"recalib_suggested\": true, \"live\": true, \"live_ms\": 3.75}",
            kNow);
        CHECK(c.present && c.state == State::Calibrating);
        CHECK(c.locked && c.stepIndex == 2 && c.stepCount == 6);
        SAME(c.stepLabel, "normal");
        CHECK(c.calibState == 2 && c.recalibSuggested && c.live);
        CHECK(std::fabs(c.liveMs - 3.75) < 1e-9);
        // Odd types are missing; a negative calib_state is none
        const Status odd = eyecam::parseStatus(
            "{\"state\": \"idle\", \"calib_state\": \"3\", \"recalib_suggested\": 1, \"live\": \"on\", "
            "\"live_ms\": null}",
            kNow);
        CHECK(odd.calibState == 0 && !odd.recalibSuggested && !odd.live && std::isnan(odd.liveMs));
        CHECK(eyecam::parseStatus("{\"state\": \"idle\", \"calib_state\": -1}", kNow).calibState == 0);
        CHECK(eyecam::parseStatus("{\"state\": \"idle\", \"calib_state\": 3}", kNow).calibState == 3);
        CHECK(eyecam::parseStatus("{\"state\": \"idle\", \"calib_state\": 7}", kNow).calibState == 7);
    }
    // The baseline learned by itself, and whether a wear calibration was ever saved (a newer eyecam-rec)
    {
        const Status warming = eyecam::parseStatus(
            "{\"state\": \"idle\", \"calib_state\": 0, \"baseline\": \"warming\", \"warmup_remaining_s\": 21.3, "
            "\"calib_saved\": false}",
            kNow);
        CHECK(warming.hasBaseline && warming.baseline == "warming" && eyecam::baselineWarming(warming));
        CHECK(std::fabs(warming.warmupRemainingS - 21.3) < 1e-9);
        CHECK(warming.hasCalibSaved && !warming.calibSaved);
        const Status ready = eyecam::parseStatus(
            "{\"state\": \"idle\", \"calib_state\": 4, \"baseline\": \"ready\", \"calib_saved\": true}", kNow);
        CHECK(ready.hasBaseline && ready.baseline == "ready" && !eyecam::baselineWarming(ready));
        CHECK(ready.calibState == eyecam::kCalibAutoBit);
        CHECK(std::isnan(ready.warmupRemainingS));
        CHECK(ready.hasCalibSaved && ready.calibSaved);
        // An older eyecam-rec: none of them
        const Status old = eyecam::parseStatus("{\"state\": \"idle\", \"calib_state\": 1}", kNow);
        CHECK(!old.hasBaseline && old.baseline.empty() && !eyecam::baselineWarming(old));
        CHECK(std::isnan(old.warmupRemainingS) && !old.hasCalibSaved && !old.calibSaved);
        CHECK(!old.hasWaitingForEyes && !old.waitingForEyes);
        // waiting_for_eyes: the headset looked worn again, both eyes not seen yet (an odd type is missing)
        const Status waiting = eyecam::parseStatus("{\"state\": \"idle\", \"waiting_for_eyes\": true}", kNow);
        CHECK(waiting.hasWaitingForEyes && waiting.waitingForEyes);
        const Status notWaiting = eyecam::parseStatus("{\"state\": \"idle\", \"waiting_for_eyes\": false}", kNow);
        CHECK(notWaiting.hasWaitingForEyes && !notWaiting.waitingForEyes);
        CHECK(!eyecam::parseStatus("{\"state\": \"idle\", \"waiting_for_eyes\": 1}", kNow).hasWaitingForEyes);
        // Odd types are missing
        const Status odd = eyecam::parseStatus(
            "{\"state\": \"idle\", \"baseline\": 1, \"warmup_remaining_s\": \"5\", \"calib_saved\": \"yes\"}",
            kNow);
        CHECK(!odd.hasBaseline && std::isnan(odd.warmupRemainingS) && !odd.hasCalibSaved && !odd.calibSaved);
        // The eyelids wait for the warm-up only while read live, with no baseline for this wear, after the setup
        const char* live = "{\"state\": \"idle\", \"live\": true, \"calib_state\": %d, \"baseline\": \"warming\", "
                           "\"setup_done\": %s}";
        const auto lids = [&](int calib, const char* setup) {
            char text[160];
            std::snprintf(text, sizeof(text), live, calib, setup);
            return eyecam::lidsAwaitWarmup(eyecam::parseStatus(text, kNow));
        };
        CHECK(lids(0, "true") && lids(eyecam::kCalibUserBit, "true"));
        CHECK(!lids(eyecam::kCalibWearBit, "true") && !lids(eyecam::kCalibAutoBit, "true") && !lids(0, "false"));
        CHECK(!eyecam::lidsAwaitWarmup(warming) && !eyecam::lidsAwaitWarmup(ready));  // not live; ready
        CHECK(eyecam::lidsAwaitWarmup(eyecam::parseStatus(
            "{\"state\": \"idle\", \"live\": true, \"calib_state\": 0, \"baseline\": \"warming\"}", kNow)));
    }

    // Only a state: the rest missing (NaN numbers, no step)
    {
        const Status bare = eyecam::parseStatus("{\"state\": \"idle\"}", kNow);
        CHECK(bare.present && bare.state == State::Idle);
        CHECK(bare.message.empty() && !bare.locked);
        CHECK(std::isnan(bare.fpsL) && std::isnan(bare.fpsR));
        CHECK(bare.stepIndex == -1 && bare.stepCount == -1 && bare.stepLabel.empty());
        CHECK(std::isnan(bare.stepRemainingS) && std::isnan(bare.elapsedS) && std::isnan(bare.totalS));
    }
    // Odd types are taken as missing; nulls too; extra fields are ignored
    {
        const Status odd = eyecam::parseStatus(
            "{\"state\": \"recording\", \"message\": 5, \"locked\": \"yes\", \"fps_l\": \"30\", \"fps_r\": null, "
            "\"step_index\": 2.6, \"step_count\": 1e300, \"step_label\": [\"widen\"], \"elapsed_s\": true, "
            "\"extra\": {\"a\": 1}}",
            kNow);
        CHECK(odd.present && odd.state == State::Recording);
        CHECK(odd.message.empty() && !odd.locked);
        CHECK(std::isnan(odd.fpsL) && std::isnan(odd.fpsR));
        CHECK(odd.stepIndex == 3);  // rounded
        CHECK(odd.stepCount == -1);  // out of range
        CHECK(odd.stepLabel.empty());
        CHECK(std::isnan(odd.elapsedS));
    }
    // No state, or a state that isn't text: still the recorder's file, in a state the panel doesn't know
    CHECK(eyecam::parseStatus("{}", kNow).state == State::Unknown);
    CHECK(eyecam::parseStatus("{\"state\": 3}", kNow).state == State::Unknown);
    // Not JSON, or not an object: not present
    for (const char* bad : {"", "{", "[1, 2]", "\"idle\"", "{\"state\": \"idle\""}) {
        const Status broken = eyecam::parseStatus(bad, kNow);
        CHECK(!broken.present);
        CHECK(broken.state == State::Missing);
        CHECK(!broken.readError.empty());
    }
}

void testVisible() {
    const Status idle = eyecam::parseStatus("{\"state\": \"idle\"}", kNow);
    CHECK(eyecam::tabVisible(idle, kNow));
    CHECK(eyecam::tabVisible(idle, kNow + 4.9));
    CHECK(!eyecam::tabVisible(idle, kNow + 5.1));
    // A clock that went back a lot counts as stale too, a little as fresh
    CHECK(eyecam::tabVisible(idle, kNow - 1.0));
    CHECK(!eyecam::tabVisible(idle, kNow - 60.0));
    // Every running state shows it; "stopped" and a missing or broken file don't
    for (const char* state : {"waiting_fds", "searching", "recording", "calibrating", "error", "something_new"}) {
        CHECK(eyecam::tabVisible(eyecam::parseStatus(std::string("{\"state\": \"") + state + "\"}", kNow), kNow));
    }
    CHECK(!eyecam::tabVisible(eyecam::parseStatus("{\"state\": \"stopped\"}", kNow), kNow));
    CHECK(!eyecam::tabVisible(eyecam::parseStatus("not json", kNow), kNow));
    CHECK(!eyecam::tabVisible(Status(), kNow));
}

void testText() {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    const struct {
        const char* label;
        const char* ja;
        const char* en;
    } kSteps[] = {
        {"normal", "普通に開けて", "Open normally"},       {"widen", "見開いて！", "Open wide!"},
        {"close", "目を閉じて", "Close your eyes"},         {"squint", "目を細めて", "Squint"},
        {"look_up", "上を見て", "Look up"},                 {"look_down", "下を見て", "Look down"},
        {"bright", "明るい画面を見て", "Look at the bright screen"},
        {"dark", "暗い画面を見て", "Look at the dark screen"}, {"end", "おわり", "Done"}, {"lead_in", "もうすぐ始まるよ", "Get ready"},
    };
    for (const auto& step : kSteps) {
        CHECK(eyecam::parseStep(step.label) != eyecam::Step::Unknown);
        SAME(eyecam::instruction(ja, step.label), step.ja);
        SAME(eyecam::instruction(en, step.label), step.en);
    }
    // An unknown label is shown as written
    CHECK(eyecam::parseStep("blink") == eyecam::Step::Unknown);
    SAME(eyecam::instruction(ja, "blink"), "blink");
    SAME(eyecam::instruction(en, ""), "");
}

void testFill() {
    const auto at = [](const std::string& state, const std::string& label, double age) {
        return eyecam::fillFor(eyecam::parseStatus(fullStatus(state, label), kNow - age), kNow);
    };
    CHECK(at("recording", "bright", 0.1) == Fill::Bright);
    CHECK(at("recording", "dark", 0.1) == Fill::Dark);
    CHECK(at("recording", "dark", 0.99) == Fill::Dark);
    // The other steps
    for (const char* label : {"normal", "widen", "close", "squint", "look_up", "look_down", "end", "", "white"}) {
        CHECK(at("recording", label, 0.1) == Fill::None);
    }
    // Not recording (a label left over from the last run); a calibration has no light at all
    for (const char* state : {"idle", "searching", "error", "stopped", "waiting_fds", "calibrating"}) {
        CHECK(at(state, "bright", 0.1) == Fill::None);
        CHECK(at(state, "dark", 0.1) == Fill::None);
    }
    // Stale for more than a second: off, long before the tab goes
    CHECK(at("recording", "bright", 1.1) == Fill::None);
    CHECK(at("recording", "dark", 3.0) == Fill::None);
    CHECK(at("recording", "bright", 60.0) == Fill::None);
    // A file that isn't there or can't be read
    CHECK(eyecam::fillFor(Status(), kNow) == Fill::None);
    CHECK(eyecam::fillFor(eyecam::parseStatus("{\"state\": \"recording\", \"step_label\": \"bright\"", kNow), kNow) ==
          Fill::None);
}

void testConfirm() {
    using eyecam::StartChoice;
    using eyecam::StartConfirm;
    // The commands each button sends
    SAME(eyecam::startCommand(StartChoice::WithLight), "start");
    SAME(eyecam::startCommand(StartChoice::WithoutLight), "start widen_nolight");
    SAME(eyecam::startCommand(StartChoice::Cancel), "");

    // idle -> the warning -> each button
    const struct {
        StartChoice choice;
        const char* command;
    } kChoices[] = {{StartChoice::WithLight, "start"},
                    {StartChoice::WithoutLight, "start widen_nolight"},
                    {StartChoice::Cancel, ""}};
    for (const auto& item : kChoices) {
        StartConfirm confirm;
        CHECK(!confirm.isOpen());
        CHECK(confirm.open(State::Idle));
        CHECK(confirm.isOpen());
        CHECK(!confirm.sync(State::Idle, true));  // stays while idle and shown
        CHECK(confirm.isOpen());
        SAME(confirm.choose(item.choice), item.command);
        CHECK(!confirm.isOpen());  // every button closes it: back to idle's view
    }
    // The retry in error goes through it too
    {
        StartConfirm confirm;
        CHECK(confirm.open(State::Error));
        CHECK(!confirm.sync(State::Error, true));
        SAME(confirm.choose(StartChoice::WithoutLight), "start widen_nolight");
    }
    // Only idle and error open it
    for (const State state : {State::Missing, State::WaitingFds, State::Searching, State::Recording, State::Stopped,
                              State::Unknown}) {
        StartConfirm confirm;
        CHECK(!confirm.open(state));
        CHECK(!confirm.isOpen());
    }
    // It closes by itself once the state leaves the one it was opened in (another start from elsewhere, the
    // recorder failing, ...), even if it comes back
    for (const State state : {State::Searching, State::Recording, State::Error, State::WaitingFds, State::Stopped,
                              State::Missing}) {
        StartConfirm confirm;
        confirm.open(State::Idle);
        CHECK(confirm.sync(state, true));
        CHECK(!confirm.isOpen());
        CHECK(!confirm.sync(State::Idle, true));  // closed already: nothing more
        CHECK(!confirm.isOpen());
    }
    {
        StartConfirm confirm;
        confirm.open(State::Error);
        CHECK(confirm.sync(State::Idle, true));  // error -> idle is a change too
        CHECK(!confirm.isOpen());
    }
    // ...and when the tab hides (eyecam-rec's tab gone, another tab chosen, the dashboard closed)
    {
        StartConfirm confirm;
        confirm.open(State::Idle);
        CHECK(confirm.sync(State::Idle, false));
        CHECK(!confirm.isOpen());
        confirm.open(State::Idle);
        confirm.close();
        CHECK(!confirm.isOpen());
    }
}

void testNoLight() {
    CHECK(!eyecam::withoutLight(eyecam::parseStatus(fullStatus("recording", "widen"), kNow)));  // "default"
    const std::string noLight = "{\"state\": \"recording\", \"step_label\": \"widen\", \"protocol\": \"widen_nolight\"}";
    CHECK(eyecam::withoutLight(eyecam::parseStatus(noLight, kNow)));
    CHECK(!eyecam::withoutLight(eyecam::parseStatus("{\"state\": \"recording\", \"protocol\": \"widen\"}", kNow)));
    CHECK(!eyecam::withoutLight(eyecam::parseStatus("{\"state\": \"recording\"}", kNow)));
    // The note redraws the panel when the protocol changes
    eyecam::View a;
    eyecam::View b;
    a.status = eyecam::parseStatus(fullStatus("recording", "widen"), kNow);
    b.status = a.status;
    b.status.protocol = eyecam::kNoLightProtocol;
    CHECK(eyecam::withoutLight(b.status));
    CHECK(eyecam::signature(a) != eyecam::signature(b));
}

/**
 * Step a light along at a fixed rate.
 * @param light the light (changed)
 * @param wanted what fillFor says
 * @param from monotonic seconds to start at (light.at should be there)
 * @param seconds how long
 * @param dt the loop's period
 * @return the time it got to
 */
double run(eyecam::Light& light, Fill wanted, double from, double seconds, double dt) {
    double t = from;
    const int steps = static_cast<int>(std::lround(seconds / dt));
    for (int i = 0; i < steps; ++i) {
        t += dt;
        light = eyecam::stepLight(light, wanted, false, t);
    }
    return t;
}

void testFade() {
    using eyecam::Light;
    const double dt = 1.0 / 90;
    CHECK(std::fabs(eyecam::kFadeInSec - 0.7) < 1e-9);
    CHECK(std::fabs(eyecam::kFadeOutSec - 0.5) < 1e-9);

    // Nothing wanted, nothing shown
    Light light;
    light = eyecam::stepLight(light, Fill::None, false, 100.0);
    CHECK(light.fill == Fill::None && light.alpha == 0.0 && light.at == 100.0);
    CHECK(!eyecam::lightFading(light, Fill::None));

    // Bright wanted: up at once, but clear; then 0 -> 1 over 0.7 s, never jumping
    light = eyecam::stepLight(light, Fill::Bright, false, 100.0);
    CHECK(light.fill == Fill::Bright && light.alpha == 0.0);
    CHECK(eyecam::lightFading(light, Fill::Bright));
    double t = 100.0;
    double last = 0.0;
    double biggestStep = 0.0;
    while (t < 100.0 + 0.35 - 1e-9) {
        t += dt;
        light = eyecam::stepLight(light, Fill::Bright, false, t);
        biggestStep = std::max(biggestStep, light.alpha - last);
        CHECK(light.alpha >= last);
        last = light.alpha;
    }
    CHECK(std::fabs(light.alpha - 0.5) < 0.02);  // halfway at 0.35 s
    CHECK(biggestStep < 0.02);
    t = run(light, Fill::Bright, t, 0.3, dt);
    CHECK(light.alpha > 0.9 && light.alpha < 1.0);  // not yet at 0.65 s
    t = run(light, Fill::Bright, t, 0.06, dt);
    CHECK(light.alpha == 1.0);  // full at 0.7 s, and it stays there
    CHECK(!eyecam::lightFading(light, Fill::Bright));
    t = run(light, Fill::Bright, t, 5.0, dt);
    CHECK(light.fill == Fill::Bright && light.alpha == 1.0);

    // The same however often it is called (up to kMaxFadeInStepSec apart)
    for (const double period : {0.035, 0.07}) {
        Light slow = eyecam::stepLight(Light(), Fill::Dark, false, 0.0);
        run(slow, Fill::Dark, 0.0, 0.35, period);
        CHECK(std::fabs(slow.alpha - 0.5) < 0.01);
    }
    // A stalled loop (2 s between two calls) never makes it jump to full
    {
        Light stalled = eyecam::stepLight(Light(), Fill::Bright, false, 0.0);
        stalled = eyecam::stepLight(stalled, Fill::Bright, false, 2.0);
        CHECK(stalled.alpha <= eyecam::kMaxFadeInStepSec / eyecam::kFadeInSec + 1e-9);
        // nor a clock going backwards
        const Light back = eyecam::stepLight(stalled, Fill::Bright, false, 1.0);
        CHECK(back.alpha == stalled.alpha);
    }

    // The step ends while recording goes on: 1 -> 0 over 0.5 s, then gone
    {
        Light out = light;
        double u = run(out, Fill::None, t, 0.25, dt);
        CHECK(out.fill == Fill::Bright && std::fabs(out.alpha - 0.5) < 0.03);
        CHECK(eyecam::lightFading(out, Fill::None));
        u = run(out, Fill::None, u, 0.2, dt);
        CHECK(out.fill == Fill::Bright && out.alpha > 0.0 && out.alpha < 0.15);
        run(out, Fill::None, u, 0.07, dt);
        CHECK(out.fill == Fill::None && out.alpha == 0.0);
        CHECK(!eyecam::lightFading(out, Fill::None));
    }
    // Bright straight to dark: never white to black at once; bright fades out, then dark fades in from clear
    {
        Light swap = light;
        double u = t;
        bool sawDark = false;
        double darkFrom = 0.0;
        double brightGone = 0.0;
        for (int i = 0; i < 200; ++i) {
            u += dt;
            const Light before = swap;
            swap = eyecam::stepLight(swap, Fill::Dark, false, u);
            if (swap.fill == Fill::Dark && !sawDark) {
                sawDark = true;
                darkFrom = swap.alpha;
                brightGone = u - t;
                CHECK(before.fill == Fill::Bright && before.alpha < 0.05);  // bright was nearly clear
            }
        }
        CHECK(sawDark);
        CHECK(darkFrom == 0.0);
        CHECK(brightGone > 0.45 && brightGone < 0.55);
        CHECK(swap.fill == Fill::Dark && swap.alpha == 1.0);  // and dark is full 0.7 s later
        // Dark back to bright mid fade-in: dark fades out from where it got to
        Light back = eyecam::stepLight(Light(), Fill::Dark, false, 0.0);
        double v = run(back, Fill::Dark, 0.0, 0.35, dt);
        const double reached = back.alpha;
        v = run(back, Fill::Bright, v, 0.1, dt);
        CHECK(back.fill == Fill::Dark && back.alpha < reached);
        // (0.31 left of 0.5 s: out in about 0.15 s, then bright from clear for the rest)
        run(back, Fill::Bright, v, 0.3, dt);
        CHECK(back.fill == Fill::Bright);
        CHECK(back.alpha > 0.0 && back.alpha < 0.25);
    }
    // Hidden at once, from full or mid-fade, whatever is wanted
    for (const Fill wanted : {Fill::None, Fill::Bright, Fill::Dark}) {
        const Light gone = eyecam::stepLight(light, wanted, true, t + dt);
        CHECK(gone.fill == Fill::None && gone.alpha == 0.0);
    }
}

void testHideAtOnce() {
    const auto view = [](const std::string& state, const std::string& label, double age) {
        eyecam::View v;
        v.status = eyecam::parseStatus(fullStatus(state, label), kNow - age);
        v.visible = eyecam::tabVisible(v.status, kNow);
        return v;
    };
    // Recording, fresh: a step change fades (bright, dark, and the steps after them)
    for (const char* label : {"bright", "dark", "normal", "end", "lead_in"}) {
        CHECK(!eyecam::hideLightAtOnce(view("recording", label, 0.1), kNow));
    }
    // The status file more than a second old, or long gone stale (the tab gone)
    CHECK(!eyecam::hideLightAtOnce(view("recording", "bright", 0.99), kNow));
    CHECK(eyecam::hideLightAtOnce(view("recording", "bright", 1.1), kNow));
    CHECK(eyecam::hideLightAtOnce(view("recording", "dark", 10.0), kNow));
    // Recording no longer running: stopped, failed, back to idle, calibrating, the recorder gone
    for (const char* state : {"idle", "error", "stopped", "searching", "waiting_fds", "calibrating", "something_new"}) {
        CHECK(eyecam::hideLightAtOnce(view(state, "bright", 0.1), kNow));
    }
    CHECK(eyecam::hideLightAtOnce(eyecam::View(), kNow));
    // "Stop" pressed: gone before the recorder even answers
    {
        eyecam::View v = view("recording", "bright", 0.1);
        v.busy = true;
        v.busyCommand = "stop";
        CHECK(eyecam::hideLightAtOnce(v, kNow));
        v.busyCommand = "start";
        CHECK(!eyecam::hideLightAtOnce(v, kNow));
    }
    // So, along a run: dark fading in, then the status goes stale -> off in one step
    eyecam::Light light = eyecam::stepLight(eyecam::Light(), Fill::Dark, false, 0.0);
    run(light, Fill::Dark, 0.0, 0.3, 0.01);
    CHECK(light.fill == Fill::Dark && light.alpha > 0.3);
    const eyecam::View stale = view("recording", "dark", 1.5);
    light = eyecam::stepLight(light, eyecam::fillFor(stale.status, kNow), eyecam::hideLightAtOnce(stale, kNow), 0.31);
    CHECK(light.fill == Fill::None && light.alpha == 0.0);
}

/**
 * A status as eyecam-rec writes it while ready (or in another state).
 * @param state the state
 * @param calibState calib_state
 * @param extra more members, each starting with ", "
 * @return the status
 */
Status calibStatus(const std::string& state, int calibState, const std::string& extra = "") {
    return eyecam::parseStatus("{\"state\": \"" + state + "\", \"locked\": true, \"live\": true, \"calib_state\": " +
                                   std::to_string(calibState) + extra + "}",
                               kNow);
}

void testCalib() {
    using eyecam::Calib;
    using eyecam::Run;
    // The commands
    SAME(eyecam::calibCommand(Calib::Wear), "calib wear");
    SAME(eyecam::calibCommand(Calib::User), "calib user");
    // The user's needs this wear's first (bit 0); the user's own bit alone isn't enough
    for (int bits = 0; bits <= 3; ++bits) {
        CHECK(eyecam::userCalibAllowed(calibStatus("idle", bits)) == ((bits & 1) != 0));
    }
    // "Relearn my eyes": eyecam-rec there, idle and live with the eye video, one that learns the relaxed eyes by
    // itself, camera_lids on and the cameras in use (or learning to); calibrated or not
    CHECK(std::string(eyecam::kRelearnCommand) == "relearn");
    const Status relearnable = calibStatus("idle", 5, ", \"baseline\": \"ready\"");
    CHECK(eyecam::relearnAllowed(true, relearnable, true, true));
    CHECK(eyecam::relearnAllowed(true, calibStatus("idle", 0, ", \"baseline\": \"warming\""), true, true));
    CHECK(!eyecam::relearnAllowed(false, relearnable, true, true));   // stale or stopped
    CHECK(!eyecam::relearnAllowed(true, relearnable, false, true));   // camera_lids off
    CHECK(!eyecam::relearnAllowed(true, relearnable, true, false));   // the cameras not in use
    CHECK(!eyecam::relearnAllowed(true, calibStatus("idle", 5), true, true));  // an eyecam-rec before "baseline"
    for (const char* busyState : {"calibrating", "recording", "searching", "error", "waiting_fds"}) {
        CHECK(!eyecam::relearnAllowed(true, calibStatus(busyState, 5, ", \"baseline\": \"ready\""), true, true));
    }
    CHECK(!eyecam::relearnAllowed(
        true, eyecam::parseStatus("{\"state\": \"idle\", \"locked\": false, \"live\": true, \"baseline\": \"ready\"}", kNow),
        true, true));  // no eye video
    CHECK(!eyecam::relearnAllowed(
        true, eyecam::parseStatus("{\"state\": \"idle\", \"locked\": true, \"live\": false, \"baseline\": \"ready\"}", kNow),
        true, true));  // not reading the cameras
    CHECK(eyecam::runOfCommand(eyecam::kRelearnCommand) == eyecam::Run::None);  // not a run of its own

    // The run a command starts
    CHECK(eyecam::runOfCommand("calib wear") == Run::CalibWear);
    CHECK(eyecam::runOfCommand("calib user") == Run::CalibUser);
    CHECK(eyecam::runOfCommand("start") == Run::Recording);
    CHECK(eyecam::runOfCommand("start widen_nolight") == Run::Recording);
    for (const char* other : {"stop", "live on", "live off", "calib", "calib other", "started", ""}) {
        CHECK(eyecam::runOfCommand(other) == Run::None);
    }
    CHECK(eyecam::isCalib(Run::CalibWear) && eyecam::isCalib(Run::CalibUser));
    CHECK(!eyecam::isCalib(Run::Recording) && !eyecam::isCalib(Run::None));

    // A calibration under way (the fit and the re-center wait for it): eyecam-rec says "calibrating" in a fresh status,
    // also while it waits for the eye video (step -1), or the panel sent one it hasn't answered yet
    {
        eyecam::View view;
        view.visible = true;
        view.status = calibStatus("calibrating", 1, ", \"step_index\": -1, \"protocol\": \"calib user\"");
        CHECK(eyecam::calibrationUnderWay(view));
        view.status = calibStatus("calibrating", 1, ", \"step_index\": 2, \"step_label\": \"look_up\"");
        CHECK(eyecam::calibrationUnderWay(view));
        view.status = calibStatus("calibrating", 0, ", \"protocol\": \"calib wear\"");
        CHECK(eyecam::calibrationUnderWay(view));
        // A stale status (eyecam-rec gone) says nothing
        view.visible = false;
        CHECK(!eyecam::calibrationUnderWay(view));
        view.visible = true;
        // Anything else: no (relearning's warm-up too: idle, the eyes as usual)
        for (const char* other : {"idle", "recording", "searching", "error", "waiting_fds", "stopped"}) {
            view.status = calibStatus(other, 3, ", \"baseline\": \"warming\"");
            CHECK(!eyecam::calibrationUnderWay(view));
        }
        // Sent and not answered yet: a calibration counts, other commands don't
        view.busy = true;
        for (const char* calib : {"calib wear", "calib user"}) {
            view.busyCommand = calib;
            CHECK(eyecam::calibrationUnderWay(view));
        }
        for (const char* other : {"relearn", "start", "stop", "set lid_veto on", ""}) {
            view.busyCommand = other;
            CHECK(!eyecam::calibrationUnderWay(view));
        }
        view.busyCommand = "calib user";
        view.visible = false;
        CHECK(eyecam::calibrationUnderWay(view));
        view.busy = false;
        CHECK(!eyecam::calibrationUnderWay(view));
    }

    // What ran last, following the status
    const auto step = [](const std::string& state, const std::string& label) {
        return eyecam::parseStatus("{\"state\": \"" + state + "\", \"step_label\": \"" + label + "\"}", kNow);
    };
    for (const char* label : {"squint", "look_up", "look_down"}) {
        CHECK(eyecam::followRun(Run::None, step("calibrating", label)) == Run::CalibUser);
        CHECK(eyecam::followRun(Run::CalibWear, step("calibrating", label)) == Run::CalibUser);
    }
    for (const char* label : {"close", "normal", "widen"}) {
        CHECK(eyecam::followRun(Run::CalibUser, step("calibrating", label)) == Run::CalibWear);
    }
    // The countdown and the wait for the video: the calibration known, else this wear's
    for (const char* label : {"lead_in", ""}) {
        CHECK(eyecam::followRun(Run::CalibUser, step("calibrating", label)) == Run::CalibUser);
        CHECK(eyecam::followRun(Run::CalibWear, step("calibrating", label)) == Run::CalibWear);
        CHECK(eyecam::followRun(Run::None, step("calibrating", label)) == Run::CalibWear);
        CHECK(eyecam::followRun(Run::Recording, step("calibrating", label)) == Run::CalibWear);
    }
    // ...unless eyecam-rec names it (its protocol is the command)
    for (const char* label : {"lead_in", ""}) {
        const auto named = [&](const char* protocol) {
            return eyecam::parseStatus("{\"state\": \"calibrating\", \"step_label\": \"" + std::string(label) +
                                           "\", \"protocol\": \"" + protocol + "\"}",
                                       kNow);
        };
        CHECK(eyecam::followRun(Run::CalibWear, named("calib user")) == Run::CalibUser);
        CHECK(eyecam::followRun(Run::None, named("calib user")) == Run::CalibUser);
        CHECK(eyecam::followRun(Run::CalibUser, named("calib wear")) == Run::CalibWear);
    }
    CHECK(eyecam::followRun(Run::CalibUser, step("recording", "normal")) == Run::Recording);
    CHECK(eyecam::followRun(Run::CalibWear, step("searching", "")) == Run::Recording);
    // Other states keep it: an error after a calibration is the calibration's
    for (const char* state : {"idle", "error", "waiting_fds", "stopped"}) {
        for (const Run run : {Run::None, Run::Recording, Run::CalibWear, Run::CalibUser}) {
            CHECK(eyecam::followRun(run, step(state, "")) == run);
        }
    }
    // Along a user calibration that fails: sent -> countdown -> its steps -> error
    {
        Run run = eyecam::runOfCommand("calib user");
        run = eyecam::followRun(run, step("calibrating", "lead_in"));
        CHECK(run == Run::CalibUser);
        run = eyecam::followRun(run, step("calibrating", "look_down"));
        run = eyecam::followRun(run, step("error", ""));
        CHECK(run == Run::CalibUser);
        // ...then a recording
        run = eyecam::followRun(run, step("searching", ""));
        run = eyecam::followRun(run, step("error", ""));
        CHECK(run == Run::Recording);
    }

    // The light warning closes when a calibration starts (from the eye cameras tab, or elsewhere)
    {
        eyecam::StartConfirm confirm;
        confirm.open(State::Idle);
        CHECK(confirm.sync(State::Calibrating, true));
        CHECK(!confirm.isOpen());
        CHECK(!confirm.open(State::Calibrating));
    }

    // The tab redraws when the calibration's state, the drift, live or the last run change
    {
        eyecam::View a;
        a.status = calibStatus("idle", 0);
        a.visible = true;
        const std::string base = eyecam::signature(a);
        eyecam::View b = a;
        b.status.calibState = 1;
        CHECK(eyecam::signature(b) != base);
        b = a;
        b.status.recalibSuggested = true;
        CHECK(eyecam::signature(b) != base);
        b = a;
        b.status.live = false;
        CHECK(eyecam::signature(b) != base);
        b = a;
        b.lastRun = Run::CalibUser;
        CHECK(eyecam::signature(b) != base);
        // ...the baseline, its seconds left (whole ones, as shown), calib_saved
        b = a;
        b.status.hasBaseline = true;
        b.status.baseline = "warming";
        CHECK(eyecam::signature(b) != base);
        eyecam::View c = b;
        b.status.warmupRemainingS = 20.4;
        c.status.warmupRemainingS = 20.1;
        SAME(eyecam::signature(b), eyecam::signature(c));
        c.status.warmupRemainingS = 19.9;
        CHECK(eyecam::signature(b) != eyecam::signature(c));
        b = a;
        b.status.hasCalibSaved = b.status.calibSaved = true;
        CHECK(eyecam::signature(b) != base);
        // (live_ms alone doesn't redraw: it isn't shown)
        b = a;
        b.status.liveMs = 9.0;
        SAME(eyecam::signature(b), base);
    }
}

void testCalibText() {
    // Every text the eye cameras add is there in both languages (the table has no check of its own)
    for (const Language language : {Language::Ja, Language::En}) {
        const UiText& t = uiText(language);
        for (const char* text :
             {t.cameraUseBoth, t.cameraUseLeft, t.cameraUseRight, t.cameraUseValve,
              t.cameraUseValveFormat, t.cameraWhyNotCalibrated, t.cameraWhyNoCamera, t.cameraPupilSuffix,
              t.cameraWhyWarming, t.eyecamWarmingFormat, t.eyecamLiveOff, t.eyecamCalibWearTitle,
              t.eyecamCalibUserTitle, t.eyecamCalibWaiting, t.eyecamCalibErrorTitle, t.eyecamCalibRetry,
              t.eyecamSensitivity, t.eyecamSensitivityDull, t.eyecamSensitivitySharp, t.setupTitle, t.setupOptional,
              t.setupOneLeft, t.setupAllDone, t.setupStepPassword, t.setupStepTool, t.setupStepLearn, t.setupStepDone,
              t.setupStepToolAgain, t.setupToolUpdated, t.eyecamStorageNote, t.eyecamStorageRow,
              t.toolNoticeOutdated, t.toolNoticeTooOld, t.nextToolOutdated, t.nextToolTooOld, t.eyecamBack,
              t.eyecamUserNeedsWear, t.camCalibNeedsLids,
              t.setupLaterTool, t.setupLaterLearn, t.setupLaterDone, t.setupPasswordLabel, t.setupPasswordSet,
              t.setupAutoChecked, t.setupToolLabel, t.setupToolDone, t.setupNotNeeded, t.setupNoSudo,
              t.setupLearnLabel, t.setupLearnDone,
              t.setupPassPill, t.setupPassBody, t.setupPassWhere, t.setupPassPath1, t.setupPassPath2,
              t.setupPassPath3, t.setupPassKonsole, t.setupPassKonsoleHow, t.setupPassMemo, t.setupPassMemoText,
              t.setupPassButton, t.setupVideo, t.setupVideoNote, t.setupCheckPill, t.setupCheckFlow,
              t.setupCheckTyped, t.setupCheckWhat, t.setupCheckWhatText, t.setupCheckPassword,
              t.setupCheckPasswordText, t.setupCheckSsh, t.setupCheckSshText, t.setupCheckButton, t.setupWaitPill,
              t.setupWaitTitle, t.setupWaitVideo, t.setupWaitVideoOk, t.setupWaitVideoNo, t.setupWaitVideoSlowFormat,
              t.setupWaitEyeOk,
              t.setupWaitEyeNo, t.setupWaitButton, t.setupWaitHint1, t.setupWaitHint2, t.setupWaitFoot,
              t.setupLearnPill, t.setupLearnWidenHint, t.setupChipClose, t.setupChipNormal, t.setupChipWiden,
              t.setupLeftAfter, t.setupLearnStepFormat, t.setupLearnFoot, t.setupStop, t.setupErrorPill,
              t.setupAgain, t.setupFailPill, t.setupFailTitle, t.setupFailBody, t.setupFailClosed, t.setupFailNormal,
              t.setupFailWiden, t.setupFailWidenValue, t.setupFailProceed, t.setupFailLater, t.setupDoneTitle,
              t.setupDoneBody, t.setupDoneHelp, t.setupDoneHelp1, t.setupDoneHelp1Do, t.setupDoneHelp2,
              t.setupDoneHelp2Do, t.setupDoneButton, t.setupDoneNote, t.nextTitle, t.nextPass, t.nextWait,
              t.nextLearnFormat, t.nextFail, t.nextError, t.readyTitle, t.readyNote, t.lidsFromValve,
              t.lidsFromCamera, t.lidsFromCameraLeft, t.lidsFromCameraRight, t.lidsFromValveCamera, t.camRowState,
              t.camRowStateHint,
              t.camLearned, t.camRowCalib, t.camRowCalibHint,
              t.camCalibButton, t.camCalibSide1, t.camCalibSide2, t.camRowUser, t.camRowUserHint, t.camUserButton,
              t.camUserSide1, t.camUserSide2, t.camUserWanted1, t.camUserWanted2, t.camUserNeedsCalib, t.camHelpTitle,
              t.camHelp1, t.camHelp1Do,
              t.camHelp2, t.camHelp2Do, t.camHelp3, t.camHelp3Do, t.lidsCamButton,
              t.camLineBothVrchat, t.camLineBoth, t.camLineLeft, t.camLineRight,
              t.camLineWarmingFormat, t.camLineWarming, t.camLinePutOn, t.camLineOff, t.devTitle,
              t.devRecord, t.devRecordHint, t.tabEyecam, t.setupChipSquint, t.setupChipLookUp,
              t.setupChipLookDown, t.calibDonePill, t.calibDoneTitle, t.calibDoneBody, t.calibUserDoneTitle,
              t.calibUserDoneBody, t.calibDoneButton, t.lidsNowLabel, t.lidsNowBoth, t.lidsNowLeft,
              t.lidsNowRight, t.lidsNowValveCamera, t.lidsNowValve, t.lidsNowSwitch, t.lidsNowUserWanted,
              t.lidsNowWaiting, t.rowWidenEase, t.widenHintCamera,
              t.widenHintMixed, t.widenHintValve, t.widenHintSaturated, t.widenNoteCamera, t.widenNoteValve,
              t.widenNoteUnfitted, t.widenSaturated, t.blinkHint, t.blinkHoldCaption,
              t.rowBlinkBoth, t.blinkBothHint, t.blinkBothNote, t.rowLidFloor, t.lidFloorHint, t.lidFloorNote, t.lidFloorNoteIdle,
              t.lidSmoothHint, t.strengthMax, t.syncOff, t.syncStrong, t.syncHint,
              t.lidsLook, t.lidsBlinks, t.lidsFine, t.camPupilLine,
              t.camWidenNotice, t.camWidenButton, t.calibCardTitle, t.calibResultTitle, t.calibWearNote,
              t.searchNotWornFormat, t.searchNotWorn, t.searchNoVideo, t.searchOneEye,
              t.rowEyeCameras, t.hintEyeCamerasNew, t.eyeCamerasUnused, t.eyeCamerasStart, t.hintEyeCamerasOn,
              t.eyeCamerasUse, t.eyeCamerasDontUse, t.camBriefBoth, t.camBriefLeft, t.camBriefRight, t.camBriefOff,
              t.camBriefWarming, t.camBriefWaiting, t.cameraBadge, t.cameraLineWiden, t.cameraLineFloor,
              t.cameraLinePupils, t.camIntroTitle, t.camIntro[0], t.camIntro[1], t.camIntro[2], t.camIntroBox,
              t.camIntroButton, t.camIntroNote}) {
            CHECK(text != nullptr && text[0] != '\0');
        }
        CHECK(t.setupLeftBefore != nullptr);  // (empty in English: "7 s left")
        // The formats: one %s, or the numbers they are given
        CHECK(std::string(t.cameraUseValveFormat).find("%s") != std::string::npos);
        CHECK(std::string(t.eyecamWarmingFormat).find("%d") != std::string::npos);
        CHECK(std::string(t.eyecamWarmingFormat).find("%s") == std::string::npos);
        CHECK(std::string(t.nextLearnFormat).find("%d") != std::string::npos);
        CHECK(std::string(t.searchNotWornFormat).find("%d") != std::string::npos);
        CHECK(std::string(t.searchNotWornFormat).find("%s") == std::string::npos);
        char line[200];
        std::snprintf(line, sizeof(line), t.setupLearnStepFormat, 3, 5, 18);
        CHECK(std::string(line).find('3') != std::string::npos && std::string(line).find("18") != std::string::npos);
    }
    // The mocks' wording (案D, as the user wrote it)
    const UiText& ja = uiText(Language::Ja);
    SAME(ja.tabEyecam, "目のカメラ");
    SAME(ja.setupTitle, "目のカメラの準備（最初の一度だけ）");
    SAME(ja.camCalibButton, "目のカメラの校正（18秒）");
    SAME(ja.camUserButton, "ユーザー校正（最初に 1 回）");
    SAME(ja.setupWaitButton, "覚えはじめる");
    SAME(ja.setupFailProceed, "このまま進む");
    SAME(ja.setupAgain, "もう一度（18秒）");
    SAME(ja.nextTitle, "次にやること・目のカメラ");
    SAME(ja.readyTitle, "目のカメラ：準備できたよ");
    // "かぶりの校正" is gone from every text
    CHECK(std::string(ja.eyecamCalibWearTitle).find("かぶり") == std::string::npos);
}

void testAutoGrab() {
    // The sudo command shows only while eyecam-rec can't take the buffers by itself
    Status s;
    for (const char* grab : {"", "missing", "no_cap", "unsafe: group-writable"}) {
        s.autoGrab = grab;
        CHECK(eyecam::needsManualGrab(s));
    }
    for (const char* grab : {"waiting_tracker", "trying", "ok", "failed: no eye tracker"}) {
        s.autoGrab = grab;
        CHECK(!eyecam::needsManualGrab(s));
    }
    // Read from the file; an older eyecam-rec writes none
    const std::string json = R"({"version":1,"state":"waiting_fds","auto_grab":"waiting_tracker","updated_unix":)" +
                             std::to_string(kNow) + "}";
    SAME(eyecam::parseStatus(json, kNow).autoGrab, "waiting_tracker");
    SAME(eyecam::parseStatus(fullStatus("idle", ""), kNow).autoGrab, "");
}

void testSensitivity() {
    // Read from status.json; missing (an older eyecam-rec: no slider) or not a number is none
    {
        const Status s = eyecam::parseStatus("{\"state\": \"idle\", \"widen_sensitivity\": 0.6}", kNow);
        CHECK(s.hasWidenSensitivity && std::fabs(s.widenSensitivity - 0.6) < 1e-9);
        for (const char* bad : {"{\"state\": \"idle\"}", "{\"state\": \"idle\", \"widen_sensitivity\": null}",
                                "{\"state\": \"idle\", \"widen_sensitivity\": \"0.6\"}"}) {
            const Status none = eyecam::parseStatus(bad, kNow);
            CHECK(!none.hasWidenSensitivity && std::isnan(none.widenSensitivity));
        }
        // In every state (it is shown wherever the camera section is)
        CHECK(eyecam::parseStatus("{\"state\": \"calibrating\", \"widen_sensitivity\": 0}", kNow).hasWidenSensitivity);
    }
    // The command: two decimals, kept within 0..1, nothing for a value that isn't a number
    SAME(eyecam::sensitivityCommand(0.6), "set widen_sensitivity 0.60");
    SAME(eyecam::sensitivityCommand(0.456), "set widen_sensitivity 0.46");
    SAME(eyecam::sensitivityCommand(0.0), "set widen_sensitivity 0.00");
    SAME(eyecam::sensitivityCommand(1.0), "set widen_sensitivity 1.00");
    SAME(eyecam::sensitivityCommand(1.7), "set widen_sensitivity 1.00");
    SAME(eyecam::sensitivityCommand(-0.3), "set widen_sensitivity 0.00");
    SAME(eyecam::sensitivityCommand(std::nan("")), "");
    CHECK(eyecam::isSensitivityCommand("set widen_sensitivity 0.60"));
    CHECK(!eyecam::isSensitivityCommand("calib wear") && !eyecam::isSensitivityCommand("stop"));
    // It starts no run
    CHECK(eyecam::runOfCommand("set widen_sensitivity 0.60") == eyecam::Run::None);
    // The redraw follows it (to 0.01)
    {
        eyecam::View a;
        a.status = eyecam::parseStatus("{\"state\": \"idle\", \"widen_sensitivity\": 0.6}", kNow);
        eyecam::View b = a;
        b.status.widenSensitivity = 0.61;
        CHECK(eyecam::signature(a) != eyecam::signature(b));
        b.status.widenSensitivity = 0.6004;
        SAME(eyecam::signature(a), eyecam::signature(b));
    }

    // The eyelid veto: lid_veto.on from status.json; missing (an older eyecam-rec: no switch) or not a bool is none
    {
        const char* full = "{\"state\": \"idle\", \"lid_veto\": {\"on\": true, \"runs_per_s\": 4.2, \"fired\": 12, "
                           "\"ms_mean\": 0.52, \"ms_max\": 1.31}}";
        const Status on = eyecam::parseStatus(full, kNow);
        CHECK(on.hasLidVeto && on.lidVeto);
        const Status off = eyecam::parseStatus("{\"state\": \"waiting_fds\", \"lid_veto\": {\"on\": false}}", kNow);
        CHECK(off.hasLidVeto && !off.lidVeto);
        for (const char* bad : {"{\"state\": \"idle\"}", "{\"state\": \"idle\", \"lid_veto\": true}",
                                "{\"state\": \"idle\", \"lid_veto\": {}}", "{\"state\": \"idle\", \"lid_veto\": null}",
                                "{\"state\": \"idle\", \"lid_veto\": {\"on\": 1}}",
                                "{\"state\": \"idle\", \"lid_veto\": {\"on\": \"true\"}}"}) {
            const Status none = eyecam::parseStatus(bad, kNow);
            CHECK(!none.hasLidVeto && !none.lidVeto);
        }
        // The command, which starts no run and isn't the sensitivity's
        SAME(eyecam::lidVetoCommand(true), "set lid_veto on");
        SAME(eyecam::lidVetoCommand(false), "set lid_veto off");
        CHECK(eyecam::runOfCommand(eyecam::lidVetoCommand(true)) == eyecam::Run::None);
        CHECK(!eyecam::isSensitivityCommand(eyecam::lidVetoCommand(false)));
        // The redraw follows it
        eyecam::View a;
        a.status = off;
        eyecam::View b = a;
        b.status.lidVeto = true;
        CHECK(eyecam::signature(a) != eyecam::signature(b));
        b.status = eyecam::parseStatus("{\"state\": \"waiting_fds\"}", kNow);
        CHECK(eyecam::signature(a) != eyecam::signature(b));
    }

    // Sending: on release always; while dragged at most every kSensitivitySendSec and only when it moved; never
    // while another command is out (the newest value waits)
    {
        eyecam::SensitivitySender sender;
        std::string command;
        CHECK(!sender.next(false, 0.0, command));
        sender.dragged(0.4, 10.0);
        CHECK(sender.next(false, 10.0, command));
        SAME(command, "set widen_sensitivity 0.40");
        CHECK(!sender.next(false, 10.01, command));  // once
        sender.dragged(0.5, 10.1);                  // too soon
        CHECK(!sender.next(false, 10.1, command));
        sender.dragged(0.41, 10.0 + eyecam::kSensitivitySendSec + 0.01);  // hardly moved... 0.01 is a move
        CHECK(sender.next(false, 10.4, command));
        SAME(command, "set widen_sensitivity 0.41");
        sender.dragged(0.412, 11.0);  // less than half a step: no
        CHECK(!sender.next(false, 11.0, command));
        // Many moves in a second: at most a few commands
        int sent = 0;
        for (int i = 0; i < 90; ++i) {
            const double now = 20.0 + i / 90.0;
            sender.dragged(0.1 + i * 0.008, now);
            if (sender.next(false, now, command)) ++sent;
        }
        CHECK(sent >= 2 && sent <= 4);
        // Busy: it waits, and the newest value goes
        sender.released(0.7);
        CHECK(!sender.next(true, 30.0, command));
        sender.released(0.75);
        CHECK(sender.next(false, 30.1, command));
        SAME(command, "set widen_sensitivity 0.75");
        // A release goes even right after a drag send of the same value
        sender.dragged(0.9, 40.0);
        CHECK(sender.next(false, 40.0, command));
        sender.released(0.9);
        CHECK(sender.next(false, 40.01, command));
        SAME(command, "set widen_sensitivity 0.90");
    }
}

/**
 * A status as a newer eyecam-rec writes it during the setup.
 * @param state the state
 * @param extra more members, each starting with ", "
 * @return the status
 */
Status setupStatus(const std::string& state, const std::string& extra = "") {
    return eyecam::parseStatus("{\"state\": \"" + state + "\", \"locked\": true, \"live\": true" + extra + "}", kNow);
}

void testMessageEn() {
    // In English the recorder's own English line, when it gives one; else (and in Japanese) its message
    const Status both = eyecam::parseStatus(
        "{\"state\": \"idle\", \"message\": \"校正できた（かぶり）\", \"message_en\": \"Calibrated (this wear)\"}", kNow);
    SAME(both.messageEn, "Calibrated (this wear)");
    SAME(eyecam::shownMessage(both, Language::En), "Calibrated (this wear)");
    SAME(eyecam::shownMessage(both, Language::Ja), "校正できた（かぶり）");
    const Status jaOnly = eyecam::parseStatus("{\"state\": \"error\", \"message\": \"左目: 下を見ても\"}", kNow);
    CHECK(jaOnly.messageEn.empty());
    SAME(eyecam::shownMessage(jaOnly, Language::En), "左目: 下を見ても");
    const Status emptyEn = eyecam::parseStatus(
        "{\"state\": \"error\", \"message\": \"失敗\", \"message_en\": \"\"}", kNow);
    SAME(eyecam::shownMessage(emptyEn, Language::En), "失敗");
    const Status odd = eyecam::parseStatus("{\"state\": \"error\", \"message\": \"失敗\", \"message_en\": 3}", kNow);
    SAME(eyecam::shownMessage(odd, Language::En), "失敗");
    SAME(eyecam::shownMessage(Status(), Language::En), "");
    // ...and it redraws
    eyecam::View a;
    a.status = both;
    eyecam::View b = a;
    b.status.messageEn = "Calibrated";
    CHECK(eyecam::signature(a) != eyecam::signature(b));
}

void testSetupParse() {
    const Status s = setupStatus("idle", ", \"has_buffers\": true, \"setup_done\": false, \"last_calib_widen\": \"default\"");
    CHECK(s.hasBuffers && s.hasSetupDone && !s.setupDone);
    SAME(s.lastCalibWiden, "default");
    const Status done = setupStatus("idle", ", \"setup_done\": true, \"last_calib_widen\": \"measured\"");
    CHECK(done.hasSetupDone && done.setupDone);
    SAME(done.lastCalibWiden, "measured");
    // An older eyecam-rec: none of them; odd types are missing
    const Status old = setupStatus("idle");
    CHECK(!old.hasBuffers && !old.hasSetupDone && !old.setupDone && old.lastCalibWiden.empty());
    const Status odd = setupStatus("idle", ", \"has_buffers\": 1, \"setup_done\": \"yes\", \"last_calib_widen\": 3");
    CHECK(!odd.hasBuffers && !odd.hasSetupDone && !odd.setupDone && odd.lastCalibWiden.empty());
    // ...and they redraw the tab
    eyecam::View a;
    a.status = setupStatus("idle", ", \"setup_done\": false");
    eyecam::View b = a;
    b.status.setupDone = true;
    CHECK(eyecam::signature(a) != eyecam::signature(b));
    b = a;
    b.password = eyecam::PasswordState::NotSet;
    CHECK(eyecam::signature(a) != eyecam::signature(b));
    b = a;
    b.readyNotice = true;
    CHECK(eyecam::signature(a) != eyecam::signature(b));
    b = a;
    b.status.grabOutdated = true;
    CHECK(eyecam::signature(a) != eyecam::signature(b));
}

void testSetupStep() {
    using eyecam::PasswordState;
    using eyecam::SetupStep;
    // The tool: auto_grab saying it is there, has_buffers, or a state past the buffers
    for (const char* grab : {"ok", "trying", "waiting_tracker", "failed: x", "failed: timeout"}) {
        const Status st = setupStatus("waiting_fds", std::string(", \"auto_grab\": \"") + grab + "\"");
        CHECK(eyecam::toolInstalled(st));
        CHECK(!eyecam::needsManualGrab(st));
        // ...also in an error (taking the buffers failed)
        CHECK(eyecam::toolInstalled(setupStatus("error", std::string(", \"auto_grab\": \"") + grab + "\"")));
    }
    CHECK(eyecam::toolInstalled(setupStatus("waiting_fds", ", \"has_buffers\": true")));
    for (const char* state : {"idle", "searching", "recording", "calibrating"}) {
        CHECK(eyecam::toolInstalled(setupStatus(state)));
    }
    for (const char* grab : {"missing", "no_cap", "unsafe: group-writable", ""}) {
        const Status st = setupStatus("waiting_fds", std::string(", \"auto_grab\": \"") + grab + "\"");
        CHECK(!eyecam::toolInstalled(st));
        CHECK(eyecam::needsManualGrab(st));
        CHECK(!eyecam::toolInstalled(setupStatus("error", std::string(", \"auto_grab\": \"") + grab + "\"")));
    }
    // A failed calibration's error: eyecam-rec still writes has_buffers and auto_grab
    CHECK(eyecam::toolInstalled(
        setupStatus("error", ", \"has_buffers\": true, \"auto_grab\": \"ok\", \"setup_done\": false")));
    CHECK(eyecam::toolInstalled(setupStatus("error", ", \"has_buffers\": true, \"auto_grab\": \"missing\"")));
    // An older eyecam-rec (no auto_grab): only the buffers say so
    CHECK(eyecam::toolInstalled(setupStatus("error", ", \"has_buffers\": true")));
    CHECK(!eyecam::toolInstalled(setupStatus("error")));
    CHECK(!eyecam::toolInstalled(setupStatus("waiting_fds")));

    // Complete: setup_done when it is there, whatever calib_state says
    CHECK(eyecam::setupComplete(setupStatus("idle", ", \"setup_done\": true")));
    CHECK(!eyecam::setupComplete(setupStatus("idle", ", \"setup_done\": false, \"calib_state\": 7, \"calib_saved\": true")));
    // ...an older eyecam-rec: any baseline (bit 0 or 2) or a saved wear calibration
    for (int bits = 0; bits <= 7; ++bits) {
        CHECK(eyecam::setupComplete(setupStatus("idle", ", \"calib_state\": " + std::to_string(bits))) ==
              ((bits & 5) != 0));
    }
    CHECK(eyecam::setupComplete(setupStatus("idle", ", \"calib_saved\": true")));
    CHECK(!eyecam::setupComplete(setupStatus("idle", ", \"calib_saved\": false")));

    // The step for every combination of password, tool and setup done: the first one not met (no tool is (1) or (2)
    // even when set up)
    const PasswordState passwords[3] = {PasswordState::Unknown, PasswordState::Set, PasswordState::NotSet};
    for (const PasswordState password : passwords) {
        for (int tool = 0; tool < 2; ++tool) {
            for (int done = 0; done < 2; ++done) {
                const Status st = setupStatus(tool ? "idle" : "waiting_fds",
                                              std::string(", \"auto_grab\": \"") + (tool ? "ok" : "missing") +
                                                  "\", \"setup_done\": " + (done ? "true" : "false"));
                const SetupStep step = eyecam::setupStep(st, password);
                const SetupStep want = !tool ? (password == PasswordState::NotSet ? SetupStep::Password
                                                                                  : SetupStep::Tool)
                                       : done ? SetupStep::Done
                                              : SetupStep::Learn;
                CHECK(step == want);
            }
        }
    }
    // A failed setup calibration (error, the buffers still held) stays at (3); an error that says nothing is (2)
    CHECK(eyecam::setupStep(setupStatus("error", ", \"has_buffers\": true, \"auto_grab\": \"ok\""),
                            PasswordState::Set) == SetupStep::Learn);
    CHECK(eyecam::setupStep(setupStatus("error"), PasswordState::Set) == SetupStep::Tool);
    // An older eyecam-rec in use (bits) is never sent back, whatever the password says
    CHECK(eyecam::setupStep(setupStatus("waiting_fds", ", \"calib_state\": 4"), PasswordState::NotSet) ==
          SetupStep::Done);
    CHECK(eyecam::setupStep(setupStatus("waiting_fds", ", \"calib_state\": 1"), PasswordState::NotSet) ==
          SetupStep::Done);
    CHECK(eyecam::setupStep(setupStatus("waiting_fds", ", \"calib_saved\": true"), PasswordState::NotSet) ==
          SetupStep::Done);
    // ...one that isn't yet goes through it like a new one, the tool told by its buffers
    CHECK(eyecam::setupStep(setupStatus("idle", ", \"calib_state\": 2"), PasswordState::Set) == SetupStep::Learn);
    CHECK(eyecam::setupStep(setupStatus("waiting_fds", ", \"has_buffers\": false"), PasswordState::Set) ==
          SetupStep::Tool);
    CHECK(eyecam::setupStep(setupStatus("waiting_fds", ", \"has_buffers\": false"), PasswordState::NotSet) ==
          SetupStep::Password);

    // The tool's state: current, outdated (an update brought a newer one, the old still works), too old (below the
    // safety floor, not started), missing
    using eyecam::Tool;
    using eyecam::ToolNotice;
    const std::string working = ", \"auto_grab\": \"ok\", \"has_buffers\": true";
    CHECK(eyecam::toolState(setupStatus("idle", working)) == Tool::Current);
    CHECK(eyecam::toolState(setupStatus("idle", working + ", \"grab_outdated\": true")) == Tool::Outdated);
    // ...the buffers alone (an eyecam-rec without auto_grab, as the fakes write it) are enough to be outdated, not
    // missing
    CHECK(eyecam::toolState(setupStatus("idle", ", \"has_buffers\": true, \"grab_outdated\": true")) == Tool::Outdated);
    CHECK(eyecam::toolState(setupStatus("waiting_fds", ", \"auto_grab\": \"missing\", \"grab_outdated\": true")) ==
          Tool::Missing);
    // ...too_old wins over everything else it says (eyecam-rec writes grab_outdated true with it)
    for (const char* state : {"waiting_fds", "idle", "error"}) {
        const Status st =
            setupStatus(state, ", \"auto_grab\": \"too_old\", \"has_buffers\": true, \"grab_outdated\": true");
        CHECK(eyecam::toolState(st) == Tool::TooOld);
        CHECK(!eyecam::toolInstalled(st));
        CHECK(eyecam::needsManualGrab(st));
    }
    // ...outdated still works: installed, no sudo command while waiting
    CHECK(eyecam::toolInstalled(
        setupStatus("waiting_fds", ", \"auto_grab\": \"waiting_tracker\", \"grab_outdated\": true")));
    CHECK(!eyecam::needsManualGrab(setupStatus("waiting_fds", ", \"auto_grab\": \"trying\", \"grab_outdated\": true")));

    // Set up: the usual page, with a notice (no going back to (2)); not set up: (2) "again" for both
    struct Case {
        const char* extra;
        Tool tool;
    };
    const Case cases[] = {
        {", \"auto_grab\": \"ok\", \"has_buffers\": true", Tool::Current},
        {", \"auto_grab\": \"ok\", \"has_buffers\": true, \"grab_outdated\": true", Tool::Outdated},
        {", \"auto_grab\": \"too_old\", \"grab_outdated\": true", Tool::TooOld},
    };
    for (const Case& c : cases) {
        const char* state = c.tool == Tool::TooOld ? "waiting_fds" : "idle";
        for (const PasswordState password : {PasswordState::Unknown, PasswordState::Set, PasswordState::NotSet}) {
            const Status setUp = setupStatus(state, std::string(c.extra) + ", \"setup_done\": true");
            CHECK(eyecam::toolState(setUp) == c.tool);
            CHECK(eyecam::setupStep(setUp, password) == SetupStep::Done);
            const ToolNotice notice = eyecam::toolNotice(setUp, password);
            CHECK(notice == (c.tool == Tool::Current    ? ToolNotice::None
                             : c.tool == Tool::Outdated ? ToolNotice::Outdated
                                                        : ToolNotice::TooOld));
            eyecam::View view;
            view.status = setUp;
            view.password = password;
            CHECK(eyecam::setupScreen(view) == eyecam::SetupScreen::Camera);

            const Status notSetUp = setupStatus(state, std::string(c.extra) + ", \"setup_done\": false");
            const SetupStep step = eyecam::setupStep(notSetUp, password);
            if (c.tool == Tool::Current) {
                CHECK(step == SetupStep::Learn);
            } else {
                CHECK(step == (password == PasswordState::NotSet ? SetupStep::Password : SetupStep::Tool));
            }
            // ...the checklist asks there, not a notice
            CHECK(eyecam::toolNotice(notSetUp, password) == ToolNotice::None);
        }
    }
    // A missing tool when set up: back to (2), no notice
    const Status gone = setupStatus("waiting_fds", ", \"auto_grab\": \"missing\", \"setup_done\": true");
    CHECK(eyecam::setupStep(gone, PasswordState::Set) == SetupStep::Tool);
    CHECK(eyecam::toolNotice(gone, PasswordState::Set) == ToolNotice::None);
    // The buffer from dsp_service (source auto, the default, without the tool): no sudo steps, even before it answers;
    // once it hasn't answered for a while (dsp_unreachable), the tool's steps as for a missing tool, unless the setup
    // was done: then it stays done, with the usual page asking for the tool (the setup isn't shown as undone)
    for (const PasswordState password : {PasswordState::Unknown, PasswordState::Set, PasswordState::NotSet}) {
        const Status dsp = setupStatus("waiting_fds", ", \"auto_grab\": \"dsp\", \"setup_done\": false");
        CHECK(eyecam::toolState(dsp) == Tool::Current && !eyecam::needsManualGrab(dsp));
        CHECK(eyecam::setupStep(dsp, password) == SetupStep::Learn);
        eyecam::View fresh;
        fresh.visible = true;
        fresh.status = dsp;
        fresh.password = password;
        CHECK(!eyecam::introShown(fresh, false));
        CHECK(eyecam::toolNotice(dsp, password) == ToolNotice::None);
        const Status dspSetUp = setupStatus("idle", ", \"auto_grab\": \"dsp\", \"setup_done\": true");
        CHECK(eyecam::setupStep(dspSetUp, password) == SetupStep::Done);
        // In use without the user calibration (bit 1): asked for, also while the wear learns its levels (bit 2); with
        // it, not even during that warm-up; nor with camera_lids off or before the setup is done
        for (const int bits : {0, 1, 2, 3, 4, 5, 6, 7}) {
            eyecam::View inUse;
            inUse.visible = true;
            inUse.status = setupStatus("idle", ", \"auto_grab\": \"dsp\", \"setup_done\": true, \"calib_state\": " +
                                                   std::to_string(bits));
            inUse.password = password;
            CHECK(eyecam::userCalibWanted(inUse, true) == ((bits & 2) == 0));
            CHECK(!eyecam::userCalibWanted(inUse, false));
            // Turning the cameras on asks for it the same way; staying on or off, or turning them off, never
            CHECK(eyecam::askUserCalib(false, true, inUse) == ((bits & 2) == 0));
            CHECK(!eyecam::askUserCalib(true, true, inUse) && !eyecam::askUserCalib(true, false, inUse) &&
                  !eyecam::askUserCalib(false, false, inUse));
        }
        eyecam::View notSetUp;
        notSetUp.visible = true;
        notSetUp.status = dsp;
        notSetUp.password = password;
        CHECK(!eyecam::userCalibWanted(notSetUp, true));
        CHECK(!eyecam::askUserCalib(false, true, notSetUp));
        const SetupStep tool = password == PasswordState::NotSet ? SetupStep::Password : SetupStep::Tool;
        for (const bool done : {false, true}) {
            const Status away = setupStatus("waiting_fds", std::string(", \"auto_grab\": \"dsp_unreachable\", \"setup_done\": ") +
                                                               (done ? "true" : "false"));
            CHECK(eyecam::toolState(away) == Tool::Missing && eyecam::needsManualGrab(away));
            CHECK(eyecam::setupStep(away, password) == (done ? SetupStep::Done : tool));
            CHECK(eyecam::toolNotice(away, password) == (done ? ToolNotice::DspUnreachable : ToolNotice::None));
            // (set up: the cameras count as set up and in use, as with a tool below the safety floor; the page says
            // they are stopped)
            eyecam::View view;
            view.visible = true;
            view.status = away;
            view.password = password;
            CHECK(eyecam::setUp(view) == done && eyecam::inUse(view, true) == done);
            CHECK(eyecam::userCalibWanted(view, true) == done);  // (calib_state 0: no user calibration)
            CHECK(eyecam::setupScreen(view) == (done ? eyecam::SetupScreen::Camera
                                                     : password == PasswordState::NotSet ? eyecam::SetupScreen::Pass
                                                                                         : eyecam::SetupScreen::Check));
            // ...and the password is checked for the tool's Konsole either way, whatever tab is open
            CHECK(eyecam::passwordWanted(view, false));
        }
    }
    // The notice goes by itself once eyecam-rec says the tool is current again (install_grab.sh ran)
    CHECK(eyecam::toolNotice(setupStatus("idle", working + ", \"setup_done\": true, \"grab_outdated\": false"),
                             PasswordState::Set) == ToolNotice::None);
    // ...false, missing (an eyecam-rec before it) or not a bool: as before
    const std::string inUse = working + ", \"setup_done\": true";
    for (const char* extra :
         {", \"grab_outdated\": false", "", ", \"grab_outdated\": 1", ", \"grab_outdated\": \"true\""}) {
        const Status st = setupStatus("idle", inUse + extra);
        CHECK(!st.grabOutdated);
        CHECK(eyecam::toolState(st) == Tool::Current);
        CHECK(eyecam::setupStep(st, PasswordState::Set) == SetupStep::Done);
        CHECK(eyecam::toolNotice(st, PasswordState::Set) == ToolNotice::None);
    }
}

void testRecenterWarmup() {
    // Set up, read live and still learning the relaxed eyes: re-centering waits only with the cameras switched on
    eyecam::View view;
    view.visible = true;
    view.password = eyecam::PasswordState::Set;
    view.status = setupStatus("idle", ", \"auto_grab\": \"ok\", \"has_buffers\": true, \"setup_done\": true, "
                                      "\"calib_state\": 0, \"baseline\": \"warming\"");
    CHECK(eyecam::lidsAwaitWarmup(view.status) && eyecam::setUp(view));
    CHECK(eyecam::recenterAwaitsWarmup(view, true));
    CHECK(!eyecam::recenterAwaitsWarmup(view, false));
    // Not running (tab gone), or the warm-up over: nothing to wait for
    eyecam::View gone = view;
    gone.visible = false;
    CHECK(!eyecam::recenterAwaitsWarmup(gone, true));
    eyecam::View ready = view;
    ready.status.calibState = eyecam::kCalibAutoBit;
    CHECK(!eyecam::recenterAwaitsWarmup(ready, true));
}

void testErrorBack() {
    using eyecam::PageScreen;
    using eyecam::SetupScreen;
    // A failed user calibration on the usual page: shown until "Back", then the page
    eyecam::View view;
    view.password = eyecam::PasswordState::Set;
    view.lastRun = eyecam::Run::CalibUser;
    const std::string setUp = ", \"auto_grab\": \"ok\", \"has_buffers\": true, \"setup_done\": true";
    const Status failed = setupStatus("error", setUp + ", \"calib_state\": 5, \"message\": \"右目: 下を見ても\"");
    view.status = failed;
    view.flow.follow(failed, 0.0);
    CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
    CHECK(eyecam::pageScreen(view) == PageScreen::Error);
    CHECK(eyecam::errorShown(view, false) && !eyecam::errorShown(view, true));
    view.flow.dismissError(view.lastRun, view.status);
    CHECK(eyecam::pageScreen(view) == PageScreen::Page);
    // ...it stays dismissed while eyecam-rec keeps writing that error (the headset taken off: calib_state 5 -> 4)
    const Status putBack = setupStatus("error", setUp + ", \"calib_state\": 4, \"message\": \"右目: 下を見ても\"");
    view.status = putBack;
    view.flow.follow(putBack, 1.0);
    CHECK(eyecam::pageScreen(view) == PageScreen::Page);
    // ...another message is another error: shown again
    const Status other = setupStatus("error", setUp + ", \"calib_state\": 4, \"message\": \"左目: 細めが浅い\"");
    view.status = other;
    view.flow.follow(other, 2.0);
    CHECK(eyecam::pageScreen(view) == PageScreen::Error);
    view.flow.dismissError(view.lastRun, view.status);
    CHECK(eyecam::pageScreen(view) == PageScreen::Page);
    // ...and so is another run with the same words
    view.lastRun = eyecam::Run::CalibWear;
    CHECK(eyecam::pageScreen(view) == PageScreen::Error);
    view.lastRun = eyecam::Run::CalibUser;
    CHECK(eyecam::pageScreen(view) == PageScreen::Page);
    // ...and the same error after eyecam-rec has left "error" (calibrated again and failed the same way)
    const Status calibrating = setupStatus("calibrating", setUp + ", \"calib_state\": 5");
    view.status = calibrating;
    view.flow.follow(calibrating, 3.0);
    view.status = other;
    view.flow.follow(other, 4.0);
    CHECK(eyecam::pageScreen(view) == PageScreen::Error);
    // Back on an error that isn't one does nothing
    eyecam::SetupFlow idleFlow;
    const Status idle = setupStatus("idle", setUp);
    idleFlow.dismissError(eyecam::Run::CalibWear, idle);
    CHECK(!idleFlow.errorDismissed(eyecam::Run::CalibWear, idle));

    // Not set up: the checklist's (3) error, then (3)'s button after "Back"
    eyecam::View setup;
    setup.password = eyecam::PasswordState::Set;
    setup.lastRun = eyecam::Run::CalibWear;
    setup.status = setupStatus("error", ", \"auto_grab\": \"ok\", \"has_buffers\": true, \"setup_done\": false, "
                                        "\"message\": \"右目: 目を閉じても\"");
    setup.flow.follow(setup.status, 0.0);
    CHECK(eyecam::setupScreen(setup) == SetupScreen::Error);
    setup.flow.dismissError(setup.lastRun, setup.status);
    CHECK(eyecam::setupScreen(setup) == SetupScreen::Wait);

    // A recording's error (the Advanced tab's row): the same
    eyecam::View recording;
    recording.lastRun = eyecam::Run::Recording;
    recording.status = setupStatus("error", setUp + ", \"message\": \"右のカメラの映像が 3 秒届きません\"");
    recording.flow.follow(recording.status, 0.0);
    CHECK(eyecam::errorShown(recording, true) && !eyecam::errorShown(recording, false));
    CHECK(eyecam::pageScreen(recording) == PageScreen::Page);  // not a calibration's: the page as before
    recording.flow.dismissError(recording.lastRun, recording.status);
    CHECK(!eyecam::errorShown(recording, true));
}

void testSetupFlow() {
    using eyecam::SetupResult;
    using eyecam::SetupScreen;
    const std::string notDone = ", \"auto_grab\": \"ok\", \"setup_done\": false";
    const std::string done = ", \"auto_grab\": \"ok\", \"setup_done\": true";
    /**
     * The view as the loop has it after following these statuses (at 100 s).
     */
    const auto follow = [](std::initializer_list<Status> statuses, eyecam::Run lastRun = eyecam::Run::CalibWear) {
        eyecam::View view;
        view.password = eyecam::PasswordState::Set;
        view.lastRun = lastRun;
        for (const Status& st : statuses) {
            view.status = st;
            view.flow.follow(st, 100.0);
        }
        return view;
    };
    // Measured: the checklist's done screen once, the ready notice a while, then the page
    {
        eyecam::View view = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                    setupStatus("idle", done + ", \"last_calib_widen\": \"measured\"")});
        CHECK(view.flow.result() == SetupResult::Done);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Done);
        CHECK(view.flow.readyNotice(100.0) && view.flow.readyNotice(111.0) && !view.flow.readyNotice(113.0));
        view.flow.proceed();
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        // ...also when the dashboard closes instead
        eyecam::View closed = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                      setupStatus("idle", done + ", \"last_calib_widen\": \"measured\"")});
        closed.flow.closed();
        CHECK(eyecam::setupScreen(closed) == SetupScreen::Camera);
    }
    // Standard widening (eyecam-rec says setup_done with it): the question, until "continue" (the page) or once more
    {
        eyecam::View view = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                    setupStatus("idle", done + ", \"last_calib_widen\": \"default\"")});
        CHECK(view.flow.result() == SetupResult::Fail);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Fail);
        CHECK(!view.flow.readyNotice(100.0));
        view.flow.closed();  // a closed dashboard doesn't answer it
        CHECK(eyecam::setupScreen(view) == SetupScreen::Fail);
        eyecam::View again = view;
        view.flow.proceed();
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        // once more: calibrating again clears it (now a calibration after the setup: no screen after it)
        again.status = setupStatus("calibrating", done);
        again.flow.follow(again.status, 200.0);
        CHECK(again.flow.result() == SetupResult::None);
        again.status = setupStatus("idle", done + ", \"last_calib_widen\": \"measured\"");
        again.flow.follow(again.status, 220.0);
        CHECK(eyecam::setupScreen(again) == SetupScreen::Camera);
        // An eyecam-rec that says the standard widening without setup_done: not set up, back to the button
        eyecam::View notSaved = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                        setupStatus("idle", notDone + ", \"last_calib_widen\": \"default\"")});
        CHECK(notSaved.flow.result() == SetupResult::None);
        CHECK(eyecam::setupScreen(notSaved) == SetupScreen::Wait);
    }
    // Failed: the checklist's error (and again), never a result. An older eyecam-rec that writes neither has_buffers
    // nor auto_grab says nothing of the tool in an error: (2), as nothing is remembered from before it
    {
        eyecam::View old = follow({setupStatus("idle"), setupStatus("calibrating"), setupStatus("error")});
        CHECK(eyecam::setupScreen(old) == SetupScreen::Check);
        old.status = setupStatus("error", ", \"has_buffers\": true");
        CHECK(eyecam::setupScreen(old) == SetupScreen::Error);
    }
    {
        const std::string held = notDone + ", \"has_buffers\": true";
        eyecam::View view = follow({setupStatus("idle", held), setupStatus("calibrating", held),
                                    setupStatus("error", held)});
        CHECK(view.flow.result() == SetupResult::None);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Error);
        // (an error after a recording isn't the calibration's: back to the button)
        view.lastRun = eyecam::Run::Recording;
        CHECK(eyecam::setupScreen(view) == SetupScreen::Wait);
    }
    // Stopped ("やめる"): back to the button, nothing to show
    {
        const eyecam::View view = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                          setupStatus("idle", notDone)});
        CHECK(view.flow.result() == SetupResult::None);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Wait);
    }
    // A calibration after the setup ("when something feels off") shows no checklist screen at all
    {
        const eyecam::View view = follow({setupStatus("idle", done), setupStatus("calibrating", done),
                                          setupStatus("idle", done + ", \"last_calib_widen\": \"default\"")});
        CHECK(view.flow.result() == SetupResult::None);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
    }
    // An older eyecam-rec (no setup_done, no last_calib_widen): done once a baseline is there after it
    {
        const eyecam::View view = follow({setupStatus("idle", ", \"calib_state\": 0"),
                                          setupStatus("calibrating", ", \"calib_state\": 0"),
                                          setupStatus("idle", ", \"calib_state\": 1")});
        CHECK(eyecam::setupScreen(view) == SetupScreen::Done);
    }
    // Joined midway (the panel started while it calibrated)
    {
        const eyecam::View view = follow({setupStatus("calibrating", notDone),
                                          setupStatus("idle", done + ", \"last_calib_widen\": \"measured\"")});
        CHECK(eyecam::setupScreen(view) == SetupScreen::Done);
    }
    // The screens before (3)
    {
        eyecam::View view;
        view.status = setupStatus("waiting_fds", ", \"auto_grab\": \"missing\", \"setup_done\": false");
        view.password = eyecam::PasswordState::NotSet;
        CHECK(eyecam::setupScreen(view) == SetupScreen::Pass);
        view.password = eyecam::PasswordState::Set;
        CHECK(eyecam::setupScreen(view) == SetupScreen::Check);
        view.password = eyecam::PasswordState::Unknown;
        CHECK(eyecam::setupScreen(view) == SetupScreen::Check);
        view.status = setupStatus("idle", notDone);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Wait);
        view.status = setupStatus("calibrating", notDone);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Learn);
        view.status = setupStatus("recording", done);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
    }
    // Nothing sticks: each status decides the step (the rehearsal: set up, then the tool removed and eyecam-rec
    // restarted without calib.json)
    {
        const std::string removed =
            ", \"has_buffers\": false, \"auto_grab\": \"missing\", \"setup_done\": false, \"calib_state\": 0";
        eyecam::View view = follow({setupStatus("idle", notDone + ", \"has_buffers\": true"),
                                    setupStatus("calibrating", notDone + ", \"has_buffers\": true"),
                                    setupStatus("idle", done + ", \"has_buffers\": true, \"last_calib_widen\": "
                                                               "\"measured\", \"calib_state\": 5")});
        CHECK(eyecam::setupScreen(view) == SetupScreen::Done);
        view.flow.proceed();
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        // eyecam-rec restarted without the tool: (2), not the page nor (3)
        view.status = setupStatus("waiting_fds", removed);
        view.flow.follow(view.status, 300.0);
        view.lastRun = eyecam::Run::None;
        CHECK(eyecam::setupScreen(view) == SetupScreen::Check);
        view.password = eyecam::PasswordState::NotSet;
        CHECK(eyecam::setupScreen(view) == SetupScreen::Pass);
        view.password = eyecam::PasswordState::Set;
        // ...the tool installed again: (3) while it waits for the tracker, tries, or after a failed try
        for (const char* grab : {"waiting_tracker", "trying", "failed: x", "ok"}) {
            view.status = setupStatus("waiting_fds", ", \"has_buffers\": false, \"setup_done\": false, "
                                                     "\"auto_grab\": \"" + std::string(grab) + "\"");
            view.flow.follow(view.status, 310.0);
            CHECK(eyecam::setupScreen(view) == SetupScreen::Wait);
        }
        // ...and gone again
        view.status = setupStatus("waiting_fds", removed);
        view.flow.follow(view.status, 320.0);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Check);
    }
    // setup_done back to false (calib.json removed) while the done screen or the page shows: the checklist again
    {
        eyecam::View view = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                    setupStatus("idle", done + ", \"last_calib_widen\": \"measured\"")});
        CHECK(eyecam::setupScreen(view) == SetupScreen::Done);
        CHECK(view.flow.readyNotice(100.0));
        view.status = setupStatus("idle", notDone);
        view.flow.follow(view.status, 101.0);
        CHECK(view.flow.result() == SetupResult::None);
        CHECK(!view.flow.readyNotice(101.0));
        CHECK(eyecam::setupScreen(view) == SetupScreen::Wait);
        // ...done again by eyecam-rec alone (no calibration seen): the page, without a done screen
        view.status = setupStatus("idle", done);
        view.flow.follow(view.status, 102.0);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        // ...the standard widening answered with "continue", then setup_done gone: the checklist, not the page
        eyecam::View fail = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                    setupStatus("idle", done + ", \"last_calib_widen\": \"default\"")});
        CHECK(eyecam::setupScreen(fail) == SetupScreen::Fail);
        fail.flow.proceed();
        CHECK(eyecam::setupScreen(fail) == SetupScreen::Camera);
        fail.status = setupStatus("idle", notDone + ", \"last_calib_widen\": \"default\"");
        fail.flow.follow(fail.status, 130.0);
        CHECK(eyecam::setupScreen(fail) == SetupScreen::Wait);
        // ...and a Fail still on screen goes too
        eyecam::View failShown = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                         setupStatus("idle", done + ", \"last_calib_widen\": \"default\"")});
        failShown.status = setupStatus("idle", notDone);
        failShown.flow.follow(failShown.status, 140.0);
        CHECK(eyecam::setupScreen(failShown) == SetupScreen::Wait);
    }
    // Set up, then the tool removed (setup_done still true): (2) again, never the page; back with the tool, straight
    // to the page (no calibration again). A set-up user with the tool is never asked for the password
    {
        const std::string set = ", \"setup_done\": true, \"calib_state\": 5, \"has_buffers\": ";
        eyecam::View view;
        view.password = eyecam::PasswordState::NotSet;
        view.status = setupStatus("idle", set + "true, \"auto_grab\": \"ok\"");
        view.flow.follow(view.status, 100.0);
        CHECK(eyecam::setupStep(view.status, view.password) == eyecam::SetupStep::Done);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        for (const char* grab : {"missing", "no_cap", "unsafe: group-writable"}) {
            view.status = setupStatus("waiting_fds", set + "false, \"auto_grab\": \"" + grab + "\"");
            view.flow.follow(view.status, 101.0);
            view.password = eyecam::PasswordState::Set;
            CHECK(eyecam::setupScreen(view) == SetupScreen::Check);
            view.password = eyecam::PasswordState::NotSet;
            CHECK(eyecam::setupScreen(view) == SetupScreen::Pass);
        }
        // ...waiting for the tracker, trying, a failed try: the tool is in, so the page
        for (const char* grab : {"waiting_tracker", "trying", "failed: x", "ok"}) {
            view.status = setupStatus("waiting_fds", set + "false, \"auto_grab\": \"" + grab + "\"");
            view.flow.follow(view.status, 102.0);
            CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        }
        // The done screen (and the ready notice) go when the tool does, and don't come back with it
        eyecam::View shown = follow({setupStatus("idle", notDone), setupStatus("calibrating", notDone),
                                     setupStatus("idle", done + ", \"last_calib_widen\": \"measured\"")});
        CHECK(eyecam::setupScreen(shown) == SetupScreen::Done);
        shown.status = setupStatus("waiting_fds", set + "false, \"auto_grab\": \"missing\"");
        shown.flow.follow(shown.status, 101.0);
        CHECK(shown.flow.result() == SetupResult::None && !shown.flow.readyNotice(101.0));
        CHECK(eyecam::setupScreen(shown) == SetupScreen::Check);
        shown.status = setupStatus("idle", done + ", \"has_buffers\": true");
        shown.flow.follow(shown.status, 102.0);
        CHECK(eyecam::setupScreen(shown) == SetupScreen::Camera);
        // An eyecam-rec without auto_grab can't say whether the tool is in: set up is the page, as before
        CHECK(eyecam::setupStep(setupStatus("waiting_fds", ", \"setup_done\": true"), eyecam::PasswordState::NotSet) ==
              eyecam::SetupStep::Done);
    }
    // An older eyecam-rec: its fallback decides each time too (the baseline lost: the checklist again)
    {
        eyecam::View view;
        view.password = eyecam::PasswordState::Set;
        view.status = setupStatus("idle", ", \"calib_state\": 4");
        view.flow.follow(view.status, 100.0);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        view.status = setupStatus("idle", ", \"calib_state\": 0");
        view.flow.follow(view.status, 101.0);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Wait);
        view.status = setupStatus("waiting_fds", ", \"calib_state\": 0");
        view.flow.follow(view.status, 102.0);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Check);
        view.status = setupStatus("waiting_fds", ", \"calib_saved\": true");
        view.flow.follow(view.status, 103.0);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
    }
    // The protocol the chips show: a countdown, then these five
    CHECK(std::size(eyecam::kCalibWearSteps) == 5);
    SAME(eyecam::kCalibWearSteps[2], "widen");
}

/**
 * A calibration's status at a step (status.json as eyecam-rec writes it while calibrating).
 * @param protocol "calib wear" / "calib user"
 * @param count step_count
 * @param index step_index
 * @param label step_label
 * @param extra more members, each starting with ", "
 * @return the status
 */
Status calibStep(const std::string& protocol, int count, int index, const std::string& label,
                 const std::string& extra = "") {
    return setupStatus("calibrating", ", \"protocol\": \"" + protocol + "\", \"step_count\": " +
                                          std::to_string(count) + ", \"step_index\": " + std::to_string(index) +
                                          ", \"step_label\": \"" + label + "\"" + extra);
}

void testCalibChips() {
    using eyecam::Calib;
    // This wear's: a countdown, then five steps
    const std::vector<std::string> wear = eyecam::calibChips(calibStep("calib wear", 6, 2, "normal"), Calib::Wear);
    CHECK((wear == std::vector<std::string> {"close", "normal", "widen", "normal", "widen"}));
    // The user's: a countdown, then three
    const std::vector<std::string> user = eyecam::calibChips(calibStep("calib user", 4, 1, "squint"), Calib::User);
    CHECK((user == std::vector<std::string> {"squint", "look_up", "look_down"}));
    // Another count (another protocol, or not said): no chips
    for (const int count : {-1, 0, 3, 5, 7}) {
        CHECK(eyecam::calibChips(calibStep("calib wear", count, 1, "close"), Calib::Wear).empty());
    }
    CHECK(eyecam::calibChips(calibStep("calib user", 6, 1, "close"), Calib::User).empty());
    CHECK(eyecam::calibChips(calibStep("calib wear", 4, 1, "squint"), Calib::Wear).empty());
    // Which one a run is
    CHECK(eyecam::calibOf(eyecam::Run::CalibUser) == Calib::User);
    for (const eyecam::Run run : {eyecam::Run::CalibWear, eyecam::Run::None, eyecam::Run::Recording}) {
        CHECK(eyecam::calibOf(run) == Calib::Wear);
    }
}

void testPageCalib() {
    using eyecam::CalibResult;
    using eyecam::PageScreen;
    using eyecam::SetupScreen;
    const std::string set = ", \"auto_grab\": \"ok\", \"has_buffers\": true, \"setup_done\": true";
    /**
     * The view after these statuses (set up, at 100 s), with what the panel sent as the last run.
     */
    const auto follow = [](std::initializer_list<Status> statuses, eyecam::Run lastRun) {
        eyecam::View view;
        view.password = eyecam::PasswordState::Set;
        view.lastRun = lastRun;
        for (const Status& st : statuses) {
            view.status = st;
            view.flow.follow(st, 100.0);
        }
        return view;
    };
    const Status idle = setupStatus("idle", set);
    const Status measured = setupStatus("idle", set + ", \"last_calib_widen\": \"measured\"");
    const Status standard = setupStatus("idle", set + ", \"last_calib_widen\": \"default\"");
    // A calibration from the page while it runs: the setup's card (never the checklist)
    {
        const eyecam::View view = follow({idle, calibStep("calib wear", 6, 3, "widen", set)}, eyecam::Run::CalibWear);
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        CHECK(eyecam::pageScreen(view) == PageScreen::Calibrating);
        const eyecam::View user = follow({idle, calibStep("calib user", 4, 2, "look_up", set)}, eyecam::Run::CalibUser);
        CHECK(eyecam::pageScreen(user) == PageScreen::Calibrating);
    }
    // This wear's, measured: "calibrated", until OK (or the dashboard closes)
    {
        eyecam::View view = follow({idle, calibStep("calib wear", 6, 1, "close", set),
                                    calibStep("calib wear", 6, 5, "widen", set), measured},
                                   eyecam::Run::CalibWear);
        CHECK(view.flow.calibResult() == CalibResult::Measured);
        CHECK(view.flow.result() == eyecam::SetupResult::None);  // not the setup's
        CHECK(eyecam::setupScreen(view) == SetupScreen::Camera);
        CHECK(eyecam::pageScreen(view) == PageScreen::Result);
        CHECK(!view.flow.readyNotice(100.0));
        view.flow.proceed();
        CHECK(eyecam::pageScreen(view) == PageScreen::Page);
        eyecam::View closed = follow({idle, calibStep("calib wear", 6, 5, "widen", set), measured},
                                     eyecam::Run::CalibWear);
        closed.flow.closed();
        CHECK(eyecam::pageScreen(closed) == PageScreen::Page);
        // ...an eyecam-rec that doesn't say: measured too
        const eyecam::View old = follow({idle, calibStep("calib wear", 6, 5, "widen", set), idle},
                                        eyecam::Run::CalibWear);
        CHECK(old.flow.calibResult() == CalibResult::Measured);
        // ...ended at "end" (after the last step)
        const eyecam::View atEnd = follow({idle, calibStep("calib wear", 6, 6, "end", set), measured},
                                          eyecam::Run::CalibWear);
        CHECK(atEnd.flow.calibResult() == CalibResult::Measured);
    }
    // ...widening on the standard values: the setup's question, kept through a closed dashboard, until answered
    {
        eyecam::View view = follow({idle, calibStep("calib wear", 6, 5, "widen", set), standard},
                                   eyecam::Run::CalibWear);
        CHECK(view.flow.calibResult() == CalibResult::Default);
        CHECK(eyecam::pageScreen(view) == PageScreen::Result);
        view.flow.closed();
        CHECK(view.flow.calibResult() == CalibResult::Default);
        eyecam::View again = view;
        view.flow.proceed();
        CHECK(eyecam::pageScreen(view) == PageScreen::Page);
        // "again": the next calibration clears it at once
        again.status = calibStep("calib wear", 6, 0, "lead_in", set);
        again.flow.follow(again.status, 200.0);
        CHECK(again.flow.calibResult() == CalibResult::None);
        CHECK(eyecam::pageScreen(again) == PageScreen::Calibrating);
    }
    // The user's: "user calibration done", whatever last_calib_widen still says from before
    {
        const eyecam::View view = follow({measured, calibStep("calib user", 4, 1, "squint", set),
                                          calibStep("calib user", 4, 3, "look_down", set), standard},
                                         eyecam::Run::CalibUser);
        CHECK(view.flow.calibResult() == CalibResult::User);
        CHECK(eyecam::pageScreen(view) == PageScreen::Result);
        // ...told by the protocol even when the panel didn't send it (lastRun says otherwise)
        const eyecam::View other = follow({idle, calibStep("calib user", 4, 3, "look_down", set), idle},
                                          eyecam::Run::CalibWear);
        CHECK(other.flow.calibResult() == CalibResult::User);
    }
    // Stopped: idle like a done one, but no result (the panel's stop, or one that never got to its last step)
    {
        eyecam::View view;
        view.password = eyecam::PasswordState::Set;
        for (const Status& st : {idle, calibStep("calib wear", 6, 5, "widen", set)}) view.flow.follow(st, 100.0);
        view.flow.stopSent();
        view.status = measured;
        view.flow.follow(measured, 101.0);
        CHECK(view.flow.calibResult() == CalibResult::None);
        CHECK(eyecam::pageScreen(view) == PageScreen::Page);
        const eyecam::View early = follow({idle, calibStep("calib wear", 6, 3, "widen", set), measured},
                                          eyecam::Run::CalibWear);
        CHECK(early.flow.calibResult() == CalibResult::None);
        // ...a stop sent while nothing ran doesn't spoil the next one
        eyecam::View before;
        before.flow.follow(idle, 100.0);
        before.flow.stopSent();
        for (const Status& st : {calibStep("calib wear", 6, 5, "widen", set), measured}) before.flow.follow(st, 101.0);
        CHECK(before.flow.calibResult() == CalibResult::Measured);
    }
    // Failed: the error as before, never a result
    {
        const eyecam::View view = follow({idle, calibStep("calib wear", 6, 5, "widen", set), setupStatus("error", set)},
                                         eyecam::Run::CalibWear);
        CHECK(view.flow.calibResult() == CalibResult::None);
        CHECK(eyecam::pageScreen(view) == PageScreen::Error);
        // (an error after a recording isn't the calibration's: the page)
        eyecam::View recorded = view;
        recorded.lastRun = eyecam::Run::Recording;
        CHECK(eyecam::pageScreen(recorded) == PageScreen::Page);
    }
    // Tied to its run: gone once eyecam-rec leaves idle, the tool goes, or the setup isn't done any more
    {
        const auto ended = [&]() {
            return follow({idle, calibStep("calib wear", 6, 5, "widen", set), measured}, eyecam::Run::CalibWear);
        };
        for (const Status& next : {setupStatus("searching", set), setupStatus("error", set),
                                   setupStatus("waiting_fds", ", \"auto_grab\": \"waiting_tracker\", \"setup_done\": true")}) {
            eyecam::View view = ended();
            view.status = next;
            view.flow.follow(next, 101.0);
            CHECK(view.flow.calibResult() == CalibResult::None);
            view.status = measured;
            view.flow.follow(measured, 102.0);
            CHECK(eyecam::pageScreen(view) == PageScreen::Page);
        }
        eyecam::View removed = ended();
        removed.status = setupStatus("waiting_fds", ", \"auto_grab\": \"missing\", \"setup_done\": true");
        removed.flow.follow(removed.status, 101.0);
        CHECK(removed.flow.calibResult() == CalibResult::None);
        eyecam::View undone = ended();
        undone.status = setupStatus("idle", ", \"auto_grab\": \"ok\", \"setup_done\": false");
        undone.flow.follow(undone.status, 101.0);
        CHECK(undone.flow.calibResult() == CalibResult::None);
        CHECK(eyecam::setupScreen(undone) == SetupScreen::Wait);
    }
    // ...and it redraws
    {
        eyecam::View a = follow({idle}, eyecam::Run::CalibWear);
        const eyecam::View b = follow({idle, calibStep("calib wear", 6, 5, "widen", set), idle}, eyecam::Run::CalibWear);
        a.status = b.status;
        CHECK(eyecam::signature(a) != eyecam::signature(b));
    }
}

void testSource() {
    using eyecam::GrabTool;
    using eyecam::SourceChoice;
    // Read from the file; an eyecam-rec before them writes none, and the card isn't shown (before "source"), or shows
    // only what is in use (before grab_state, which came with "set source")
    const auto with = [](const std::string& fields) {
        return eyecam::parseStatus(R"({"version":1,"state":"idle",)" + fields + R"("updated_unix":)" +
                                       std::to_string(kNow) + "}",
                                   kNow);
    };
    Status s = with(R"("source":"dsp","source_setting":"auto","grab_state":"ready",)");
    SAME(s.source, "dsp");
    SAME(s.sourceSetting, "auto");
    SAME(s.grabState, "ready");
    CHECK(eyecam::sourceCardShown(s) && eyecam::sourceChoiceShown(s));
    const Status old = eyecam::parseStatus(fullStatus("idle", ""), kNow);
    CHECK(old.source.empty() && old.sourceSetting.empty() && old.grabState.empty());
    CHECK(!eyecam::sourceCardShown(old) && !eyecam::sourceChoiceShown(old));
    const Status noGrabState = with(R"("source":"grab","source_setting":"grab",)");
    CHECK(eyecam::sourceCardShown(noGrabState) && !eyecam::sourceChoiceShown(noGrabState));
    CHECK(eyecam::grabTool(noGrabState) == GrabTool::Unknown);
    // The setting (auto when missing or unknown) and its command
    for (const auto& [text, choice] : {std::pair<const char*, SourceChoice>{"auto", SourceChoice::Auto},
                                       {"dsp", SourceChoice::Dsp},
                                       {"grab", SourceChoice::Grab},
                                       {"", SourceChoice::Auto},
                                       {"udmabuf", SourceChoice::Auto}}) {
        Status setting;
        setting.sourceSetting = text;
        CHECK(eyecam::sourceChoice(setting) == choice);
    }
    SAME(eyecam::sourceCommand(SourceChoice::Auto), "set source auto");
    SAME(eyecam::sourceCommand(SourceChoice::Dsp), "set source dsp");
    SAME(eyecam::sourceCommand(SourceChoice::Grab), "set source grab");
    CHECK(eyecam::runOfCommand(eyecam::sourceCommand(SourceChoice::Grab)) == eyecam::Run::None);
    // The installed tool
    for (const auto& [text, tool] : {std::pair<const char*, GrabTool>{"ready", GrabTool::Ready},
                                     {"missing", GrabTool::Missing},
                                     {"no_cap", GrabTool::Unusable},
                                     {"too_old", GrabTool::Unusable},
                                     {"unsafe: /home/.eyecam is writable by others", GrabTool::Unusable},
                                     {"", GrabTool::Unknown}}) {
        Status grab;
        grab.grabState = text;
        CHECK(eyecam::grabTool(grab) == tool);
    }
    // The choices: not the one set, never while recording or calibrating, nor with a command on its way or the tab
    // gone; the tool only while it is ready
    eyecam::View view;
    view.visible = true;
    view.status = s;
    view.status.state = State::Idle;
    CHECK(!eyecam::sourceChoiceAllowed(view, SourceChoice::Auto));
    CHECK(eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp) && eyecam::sourceChoiceAllowed(view, SourceChoice::Grab));
    for (const State state : {State::WaitingFds, State::Error}) {
        view.status.state = state;
        CHECK(eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp));
    }
    for (const State state : {State::Searching, State::Recording, State::Calibrating, State::Stopped, State::Unknown}) {
        view.status.state = state;
        CHECK(!eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp));
    }
    view.status.state = State::Idle;
    view.busy = true;
    CHECK(!eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp));
    view.busy = false;
    view.visible = false;
    CHECK(!eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp));
    view.visible = true;
    for (const char* grab : {"missing", "no_cap", "too_old", "unsafe: x"}) {
        view.status.grabState = grab;
        CHECK(!eyecam::sourceChoiceAllowed(view, SourceChoice::Grab) && eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp));
    }
    view.status.grabState.clear();  // (an older eyecam-rec: no choice at all)
    CHECK(!eyecam::sourceChoiceAllowed(view, SourceChoice::Dsp));
    // Removing the tool: installed (usable or not), and only while the buffers come from dsp_service
    for (const auto& [grab, source, allowed] : {std::tuple<const char*, const char*, bool>{"ready", "dsp", true},
                                                {"no_cap", "dsp", true},
                                                {"ready", "grab", false},
                                                {"missing", "dsp", false},
                                                {"", "dsp", false}}) {
        Status remove;
        remove.grabState = grab;
        remove.source = source;
        CHECK(eyecam::grabRemoveAllowed(remove) == allowed);
    }
    // Auto keeps dsp_service until it takes the buffers again, the tool ready meanwhile
    CHECK(eyecam::grabAfterReacquire(s));
    for (const char* change : {"setting", "source", "grab"}) {
        Status other = s;
        if (std::string(change) == "setting") other.sourceSetting = "dsp";
        if (std::string(change) == "source") other.source = "grab";
        if (std::string(change) == "grab") other.grabState = "missing";
        CHECK(!eyecam::grabAfterReacquire(other));
    }
    // "Install" asks for a SteamOS password first only when the check says there is none (unknown: install)
    eyecam::View install;
    install.visible = true;
    install.status = with(R"("source":"dsp","source_setting":"auto","grab_state":"missing","setup_done":true,)");
    install.status.autoGrab = "dsp";
    install.status.hasBuffers = true;
    for (const auto& [password, needs] : {std::pair<eyecam::PasswordState, bool>{eyecam::PasswordState::NotSet, true},
                                          {eyecam::PasswordState::Unknown, false},
                                          {eyecam::PasswordState::Set, false}}) {
        install.password = password;
        CHECK(eyecam::installNeedsPassword(install) == needs);
    }
    install.password = eyecam::PasswordState::NotSet;
    for (const char* grab : {"ready", "no_cap", ""}) {
        eyecam::View installed = install;
        installed.status.grabState = grab;
        CHECK(!eyecam::installNeedsPassword(installed));
    }
    // The password is checked for the card only with its tab open and "Install" offered; for the setup at (2) always
    CHECK(eyecam::setupStep(install.status, eyecam::PasswordState::Unknown) == eyecam::SetupStep::Done);
    CHECK(eyecam::passwordWanted(install, true) && !eyecam::passwordWanted(install, false));
    for (const char* grab : {"ready", "no_cap", ""}) {
        eyecam::View installed = install;
        installed.status.grabState = grab;
        CHECK(!eyecam::passwordWanted(installed, true));
    }
    eyecam::View before = install;
    before.status.source.clear();  // (an eyecam-rec before the card: never for it)
    CHECK(!eyecam::passwordWanted(before, true));
    eyecam::View atTool = install;
    atTool.status.setupDone = false;
    atTool.status.autoGrab = "missing";
    atTool.status.state = State::WaitingFds;
    atTool.status.hasBuffers = false;
    CHECK(eyecam::setupStep(atTool.status, eyecam::PasswordState::Unknown) == eyecam::SetupStep::Tool);
    CHECK(eyecam::passwordWanted(atTool, false) && eyecam::passwordWanted(atTool, true));
}

void testSetupTools() {
    // Konsole with the command typed in: the spec's line, exactly
    const std::vector<std::string> install = setup_tools::konsoleArgv(setup_tools::kInstallCommand, Language::Ja);
    CHECK(install.size() == 5);
    SAME(install[0], "konsole");
    SAME(install[1], "-e");
    SAME(install[2], "bash");
    SAME(install[3], "-c");
    SAME(install[4],
         "echo \"入れる道具の sha256（リリースノートの eyecam-grab の値と同じか見てね）:\"; /usr/bin/sha256sum "
         "\"$HOME/.local/lib/eyecam/eyecam-grab\"; echo; "
         "echo \"Enter を押すと実行するよ（パスワードを聞かれるよ）\"; read -e -p \"$ \" -i \"sudo "
         "$HOME/.local/lib/eyecam/install_grab.sh\" c && eval \"$c\"; echo; read -p \"Enter で閉じるよ\" _");
    // ...passwd the same way
    const std::vector<std::string> passwd = setup_tools::konsoleArgv(setup_tools::kPasswdCommand, Language::Ja);
    SAME(passwd[4], "echo \"Enter を押すと実行するよ（パスワードを聞かれるよ）\"; read -e -p \"$ \" -i \"passwd\" c && "
                    "eval \"$c\"; echo; read -p \"Enter で閉じるよ\" _");
    // ...in English too, with the same command
    const std::vector<std::string> english = setup_tools::konsoleArgv(setup_tools::kInstallCommand, Language::En);
    CHECK(english[4].find("-i \"sudo $HOME/.local/lib/eyecam/install_grab.sh\" c && eval \"$c\"") != std::string::npos);
    CHECK(english[4].find("Press Enter") != std::string::npos);
    // ...only installing the tool shows the sha256 first (absolute path: not whatever sha256sum is first in PATH)
    CHECK(english[4].rfind("echo \"sha256 of the tool to install", 0) == 0);
    CHECK(english[4].find("/usr/bin/sha256sum \"$HOME/.local/lib/eyecam/eyecam-grab\"") != std::string::npos);
    CHECK(passwd[4].find("sha256sum") == std::string::npos);
    // ...removing the tool the same way, without the sha256
    const std::vector<std::string> remove = setup_tools::konsoleArgv(setup_tools::kUninstallCommand, Language::Ja);
    SAME(remove[4], "echo \"Enter を押すと実行するよ（パスワードを聞かれるよ）\"; read -e -p \"$ \" -i \"sudo "
                    "$HOME/.local/lib/eyecam/install_grab.sh --uninstall\" c && eval \"$c\"; echo; "
                    "read -p \"Enter で閉じるよ\" _");
    for (const Language language : {Language::Ja, Language::En}) {
        CHECK(setup_tools::setupKonsoleArgv(setup_tools::kKonsoleUninstall, language) ==
              setup_tools::konsoleArgv(setup_tools::kUninstallCommand, language));
        CHECK(setup_tools::setupKonsoleArgv(setup_tools::kKonsoleInstall, language) ==
              setup_tools::konsoleArgv(setup_tools::kInstallCommand, language));
    }
    SAME(std::string(setup_tools::kShownUninstallCommand), std::string(setup_tools::kShownInstallCommand) + " --uninstall");
    // The buttons: each one's command, with the panel's language in what Konsole says
    for (const Language language : {Language::Ja, Language::En}) {
        const bool ja = language == Language::Ja;
        for (int button = 0; button < 2; ++button) {
            const std::vector<std::string> argv = setup_tools::setupKonsoleArgv(button, language);
            CHECK(argv == setup_tools::konsoleArgv(button == 1 ? "passwd" : setup_tools::kInstallCommand, language));
            const std::string& script = argv[4];
            CHECK(script.find(button == 1 ? "-i \"passwd\"" : "-i \"sudo $HOME/.local/lib/eyecam/install_grab.sh\"") !=
                  std::string::npos);
            CHECK((script.find("Enter を押すと実行するよ（パスワードを聞かれるよ）") != std::string::npos) == ja);
            CHECK((script.find("Enter で閉じるよ") != std::string::npos) == ja);
            CHECK((script.find("Press Enter to run it (it asks for your password)") != std::string::npos) == !ja);
            CHECK((script.find("Press Enter to close") != std::string::npos) == !ja);
        }
    }
    // Never sudo or passwd run by the panel itself: they are only typed in
    for (const auto& argv : {install, passwd, english}) CHECK(argv[0] == "konsole");
    SAME(setup_tools::kShownInstallCommand, "sudo ~/.local/lib/eyecam/install_grab.sh");
    // Started through systemd-run, outside the panel's service (it outlives a panel restart), with the display taken
    // along; without systemd-run, as it is
    const auto someSet = [](const char* name) { return std::string(name) == "DISPLAY" || std::string(name) == "LANG"; };
    const std::vector<std::string> wrapped = setup_tools::detachedArgv(install, true, someSet);
    const std::vector<std::string> head = {"systemd-run", "--user", "--collect", "--quiet", "-E", "DISPLAY",
                                           "-E",          "LANG",   "--"};
    CHECK(wrapped.size() == head.size() + install.size());
    CHECK(std::equal(head.begin(), head.end(), wrapped.begin()));
    CHECK(std::equal(install.begin(), install.end(), wrapped.begin() + head.size()));
    CHECK(setup_tools::detachedArgv(install, false, someSet) == install);
    const auto noneSet = [](const char*) { return false; };
    CHECK(setup_tools::detachedArgv(passwd, true, noneSet).size() == passwd.size() + 5);
    // The password is asked for less and less often while the answer stays the same: 4 s, 8, 16, 30, 30; at once 4
    // again when it changes
    double wait = setup_tools::kPasswordCheckSec;
    for (const double expected : {8.0, 16.0, 30.0, 30.0}) {
        wait = setup_tools::nextPasswordWait(wait, false);
        CHECK(wait == expected);
    }
    CHECK(setup_tools::nextPasswordWait(wait, true) == setup_tools::kPasswordCheckSec);
    // The video: Chromium through flatpak, never xdg-open; and none yet (its button stays hidden)
    const std::vector<std::string> video = setup_tools::videoArgv("https://example.com/v");
    CHECK(video.size() == 4);
    SAME(video[0], "flatpak");
    SAME(video[2], "org.chromium.Chromium");
    SAME(video[3], "https://example.com/v");
    SAME(setup_tools::kVideoUrl, "");
    // The Output tab's link: the page it opens is the one the panel shows (without https://)
    SAME(std::string("https://") + uiText(Language::Ja).vrcftModuleLink, setup_tools::kModulePageUrl);
    SAME(std::string("https://") + uiText(Language::En).vrcftModuleLink, setup_tools::kModulePageUrl);
}

void testReply() {
    eyecam::Reply r = eyecam::parseReply("ok\n", "start");
    CHECK(r.ok && r.error.empty());
    SAME(r.command, "start");
    CHECK(eyecam::parseReply("ok", "stop").ok);
    CHECK(eyecam::parseReply("ok\r\n", "stop").ok);
    r = eyecam::parseReply("err not idle\n", "start");
    CHECK(!r.ok);
    SAME(r.error, "not idle");
    r = eyecam::parseReply("err", "start");
    CHECK(!r.ok);
    SAME(r.error, "(no reason)");
    r = eyecam::parseReply("", "start");
    CHECK(!r.ok);
    SAME(r.error, "empty reply");
    r = eyecam::parseReply("okay", "start");
    CHECK(!r.ok);
    SAME(r.error, "unexpected reply: okay");
    CHECK(!eyecam::parseReply("error x", "start").ok);
    // "ok <what>": "driftlog on" says its file
    r = eyecam::parseReply("ok /home/steamos/eyecam/drift/eyes_2026-10-12_14-03-09.eyecam.csv\n", "driftlog on x");
    CHECK(r.ok && r.error.empty());
    SAME(r.detail, "/home/steamos/eyecam/drift/eyes_2026-10-12_14-03-09.eyecam.csv");
    CHECK(eyecam::parseReply("ok", "stop").detail.empty());
}

void testDriftlogParse() {
    // As eyecam-rec writes it
    {
        const Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"driftlog\": {\"on\": true, \"path\": "
            "\"/home/steamos/eyecam/drift/eyes_2026-10-12_14-03-09.eyecam.csv\", \"rows\": 12, \"bytes\": 3400, "
            "\"full\": false, \"error\": \"\"}}",
            kNow);
        CHECK(s.hasDriftlog && s.driftlogOn);
        SAME(s.driftlogPath, "/home/steamos/eyecam/drift/eyes_2026-10-12_14-03-09.eyecam.csv");
    }
    {
        const Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"driftlog\": {\"on\": false, \"path\": \"\", \"rows\": 0, \"bytes\": 0, "
            "\"full\": false, \"error\": \"\"}}",
            kNow);
        CHECK(s.hasDriftlog && !s.driftlogOn && s.driftlogPath.empty());
    }
    // An older eyecam-rec without it, or something odd in its place
    CHECK(!eyecam::parseStatus("{\"state\": \"idle\"}", kNow).hasDriftlog);
    CHECK(!eyecam::parseStatus("{\"state\": \"idle\", \"driftlog\": true}", kNow).hasDriftlog);
}

/**
 * Make a folder for the test's own files.
 * @return its path
 */
std::string tempDir() {
    char pattern[] = "/tmp/eyecam-test-XXXXXX";
    const char* dir = ::mkdtemp(pattern);
    return dir != nullptr ? dir : "/tmp";
}

/** A folder from tempDir, removed with what is in it when this goes (also when a check fails on the way). */
struct RemoveDir {
    std::string path;  ///< the folder

    ~RemoveDir() {
        std::error_code ignored;
        if (path != "/tmp") std::filesystem::remove_all(path, ignored);
    }
};

void testReadFile() {
    const std::string dir = tempDir();
    CHECK(!eyecam::readStatus(dir).present);
    SAME(eyecam::readStatus(dir).readError, "no status file");
    const std::string path = dir + "/status.json";
    {
        std::ofstream file(path);
        file << fullStatus("recording", "dark");
    }
    // Its time is the file's: written just now, and then made 2 s and 10 s old
    const double now = static_cast<double>(std::time(nullptr));
    Status s = eyecam::readStatus(dir);
    CHECK(s.present && s.state == State::Recording);
    CHECK(eyecam::tabVisible(s, now) && eyecam::fillFor(s, now) == Fill::Dark);
    for (const double old : {2.0, 10.0}) {
        timeval times[2] = {{static_cast<time_t>(now - old), 0}, {static_cast<time_t>(now - old), 0}};
        CHECK(::utimes(path.c_str(), times) == 0);
        s = eyecam::readStatus(dir);
        CHECK(std::fabs(eyecam::age(s, now) - old) < 0.01);
        CHECK(eyecam::fillFor(s, now) == Fill::None);
        CHECK(eyecam::tabVisible(s, now) == (old < eyecam::kVisibleSec));
    }
    ::unlink(path.c_str());
    ::rmdir(dir.c_str());
}

/**
 * Read a file whole.
 * @param path the file
 * @return its text ("" if it can't be read)
 */
std::string fileText(const std::string& path) {
    std::ifstream file(path, std::ios::binary);
    std::ostringstream text;
    text << file.rdbuf();
    return text.str();
}

/**
 * A recording's status as eyecam-rec writes it.
 * @param state "recording", ...
 * @param protocol its protocol's name
 * @param count step_count
 * @param index step_index
 * @return the status
 */
Status recordingStep(const std::string& state, const std::string& protocol, int count, int index) {
    return setupStatus(state, ", \"protocol\": \"" + protocol + "\", \"step_count\": " + std::to_string(count) +
                                  ", \"step_index\": " + std::to_string(index));
}

void testProtocolFile() {
    // eyecam's own files, as install.sh puts them beside eyecam-rec: a countdown, then the steps
    const std::vector<std::string> widen = eyecam::parseProtocol(fileText(EYECAM_SOURCE_DIR "/protocol_widen.txt"));
    CHECK((widen == std::vector<std::string> {"lead_in", "close",  "normal",    "widen",  "close",  "normal",
                                              "widen",   "close",  "normal",    "widen",  "squint", "look_up",
                                              "look_down", "normal", "bright", "dark",   "bright"}));
    const std::vector<std::string> noLight =
        eyecam::parseProtocol(fileText(EYECAM_SOURCE_DIR "/protocol_widen_nolight.txt"));
    CHECK(noLight.size() == 14 && std::equal(noLight.begin(), noLight.end(), widen.begin()));
    CHECK((eyecam::parseProtocol(fileText(EYECAM_SOURCE_DIR "/protocol_free.txt")) ==
           std::vector<std::string> {"normal"}));
    // Read the way eyecam-rec reads them: comments, blank lines, spaces, CRLF, words joined with "_"
    CHECK((eyecam::parseProtocol("# a comment\n\n  3   lead_in  # the countdown\r\n5 look up\n1.5 widen\n1e1 dark") ==
           std::vector<std::string> {"lead_in", "look_up", "widen", "dark"}));
    // Anything malformed (or nothing at all): no steps, as eyecam-rec refuses the file
    for (const char* bad : {"", "# only a comment\n", "5\n", "x normal\n", "0 normal\n", "-2 normal\n", "5s normal\n",
                            "nan normal\n", "inf normal\n", "3 lead_in\nwiden\n"}) {
        CHECK(eyecam::parseProtocol(bad).empty());
    }
}

void testFollowProtocol() {
    const std::string dir = tempDir();
    const std::string path = dir + "/protocol_widen.txt";
    {
        std::ofstream file(path);
        file << "3 lead_in\n2 close\n5 widen\n";
    }
    eyecam::View view;
    // Not recording: nothing read
    view.status = recordingStep("idle", "widen", 3, -1);
    eyecam::followProtocol(view, dir);
    CHECK(view.protocol.name.empty() && view.protocol.steps.empty());
    // Searching and recording: read once for its protocol
    view.status = recordingStep("searching", "widen", 3, -1);
    eyecam::followProtocol(view, dir);
    SAME(view.protocol.name, "widen");
    CHECK((view.protocol.steps == std::vector<std::string> {"lead_in", "close", "widen"}));
    {
        std::ofstream file(path);
        file << "3 lead_in\n2 squint\n";
    }
    view.status = recordingStep("recording", "widen", 3, 1);
    eyecam::followProtocol(view, dir);
    CHECK(view.protocol.steps.size() == 3);
    // Done: forgotten, so the next run reads the file again
    view.status = recordingStep("idle", "widen", 3, -1);
    eyecam::followProtocol(view, dir);
    CHECK(view.protocol.name.empty() && view.protocol.steps.empty());
    view.status = recordingStep("recording", "widen", 2, 0);
    eyecam::followProtocol(view, dir);
    CHECK((view.protocol.steps == std::vector<std::string> {"lead_in", "squint"}));
    // No such file, a name that is no plain word, too large a file: no steps (and not tried again this run)
    for (const char* name : {"other", "../widen", "wid en", ""}) {
        view.status = recordingStep("recording", name, 3, 1);
        eyecam::followProtocol(view, dir);
        CHECK(view.protocol.steps.empty());
    }
    {
        std::ofstream file(dir + "/protocol_big.txt");
        for (size_t i = 0; i < eyecam::kMaxProtocolBytes / 8 + 1; ++i) file << "5 normal\n";
    }
    view.status = recordingStep("recording", "big", 3, 1);
    eyecam::followProtocol(view, dir);
    CHECK(view.protocol.name == "big" && view.protocol.steps.empty());
    ::unlink((dir + "/protocol_big.txt").c_str());
    ::unlink(path.c_str());
    ::rmdir(dir.c_str());
}

void testRecordingChips() {
    eyecam::View view;
    view.protocol.name = "widen";
    view.protocol.steps = eyecam::parseProtocol(fileText(EYECAM_SOURCE_DIR "/protocol_widen.txt"));
    // At step 4 of 17 (the first widen): the 16 steps after the countdown, the third of them now
    view.status = recordingStep("recording", "widen", 17, 3);
    eyecam::StepChips chips = eyecam::recordingChips(view);
    CHECK(chips.labels.size() == 16 && chips.labels.front() == "close" && chips.labels.back() == "bright");
    CHECK(chips.current == 2);
    // The countdown: none of them yet; the end: all done
    view.status = recordingStep("recording", "widen", 17, 0);
    CHECK(eyecam::recordingChips(view).current == -1);
    view.status = recordingStep("recording", "widen", 17, 17);
    CHECK(eyecam::recordingChips(view).current == 16);
    // Another count, another protocol than was read, or not recording: no chips
    for (const Status& other : {recordingStep("recording", "widen", 18, 3), recordingStep("recording", "free", 17, 3),
                                recordingStep("searching", "widen", 17, -1),
                                recordingStep("calibrating", "widen", 17, 3)}) {
        view.status = other;
        CHECK(eyecam::recordingChips(view).labels.empty());
    }
    // Steps that couldn't be read: none
    view.protocol.steps.clear();
    view.status = recordingStep("recording", "widen", 0, 0);
    CHECK(eyecam::recordingChips(view).labels.empty());
    // A protocol without a countdown keeps its first step
    view.protocol = {"free", {"normal"}};
    view.status = recordingStep("recording", "free", 1, 0);
    chips = eyecam::recordingChips(view);
    CHECK(chips.labels == std::vector<std::string> {"normal"} && chips.current == 0);
    // The chips' texts: bright and dark besides the calibrations' ones; an unknown label as written
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    SAME(eyecam::chipLabel(ja, "bright"), "明るい所");
    SAME(eyecam::chipLabel(ja, "dark"), "暗い所");
    SAME(eyecam::chipLabel(en, "bright"), "Bright");
    SAME(eyecam::chipLabel(en, "dark"), "Dark");
    SAME(eyecam::chipLabel(ja, "look_down"), ja.setupChipLookDown);
    SAME(eyecam::chipLabel(en, "widen"), en.setupChipWiden);
    SAME(eyecam::chipLabel(en, "blink"), "blink");
}

void testChipWindow() {
    using eyecam::ChipWindow;
    // 16 chips 80 wide, 22 apart, marks 50 wide, in 715 (the recording view's width)
    const std::vector<double> even(16, 80.0);
    const auto window = [&](int current, double width) {
        const ChipWindow w = eyecam::chipWindow(even, current, width, 22, 50);
        return std::make_pair(w.first, w.end);
    };
    // Early: one before the one now, then as many after it as fit (with the marks: 5 chips)
    CHECK(window(2, 715) == std::make_pair(1, 6));
    // The first (and the countdown before it): nothing before, so one more after
    CHECK(window(0, 715) == std::make_pair(0, 6));
    CHECK(window(-1, 715) == std::make_pair(0, 6));
    // Late: up to the last, and more before it in the room left
    CHECK(window(13, 715) == std::make_pair(10, 16));
    CHECK(window(15, 715) == std::make_pair(10, 16));
    CHECK(window(16, 715) == std::make_pair(10, 16));
    // Too narrow for one before it: the one now alone, however narrow
    CHECK(window(2, 330) == std::make_pair(1, 3));
    CHECK(window(2, 300) == std::make_pair(2, 3));
    CHECK(window(2, 100) == std::make_pair(2, 3));
    // Room for all: all
    CHECK(window(7, 2000) == std::make_pair(0, 16));
    CHECK(window(3, 0) == std::make_pair(3, 4));
    // None
    const ChipWindow none = eyecam::chipWindow({}, 0, 715, 22, 50);
    CHECK(none.first == 0 && none.end == 0);
    // Uneven widths, every step: the one now always in, and the row (with its marks) within the width once it has
    // more than that one
    const std::vector<double> uneven {74, 58, 74, 74, 58, 74, 74, 58, 74, 74, 101, 92, 104, 58, 90, 74};
    for (int current = -1; current <= 16; ++current) {
        const ChipWindow w = eyecam::chipWindow(uneven, current, 715, 22, 60);
        const int now = std::clamp(current, 0, 15);
        CHECK(w.first <= now && now < w.end && w.end <= 16);
        double span = 0;
        for (int i = w.first; i < w.end; ++i) span += uneven[static_cast<size_t>(i)] + (i > w.first ? 22 : 0);
        if (w.first > 0) span += 60 + 22;
        if (w.end < 16) span += 22 + 60;
        CHECK(span <= 715);
        CHECK(current < 1 || w.first == current - 1 || w.end == 16);
    }
}

/** A stand-in recorder: listens on a socket and answers each connection once. */
class FakeRecorder {
public:
    /**
     * @param path the socket
     * @param reply what to answer ("" = never answer, keep the connection open until stopped)
     */
    FakeRecorder(const std::string& path, const std::string& reply) : path_(path), reply_(reply) {
        fd_ = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
        sockaddr_un address {};
        address.sun_family = AF_UNIX;
        std::strncpy(address.sun_path, path.c_str(), sizeof(address.sun_path) - 1);
        ::unlink(path.c_str());
        ok_ = ::bind(fd_, reinterpret_cast<const sockaddr*>(&address), sizeof(address)) == 0 && ::listen(fd_, 4) == 0;
        thread_ = std::thread([this]() { serve(); });
    }

    ~FakeRecorder() {
        stop_ = true;
        ::shutdown(fd_, SHUT_RDWR);
        thread_.join();
        ::close(fd_);
        ::unlink(path_.c_str());
    }

    /** @return true if it listens */
    bool ok() const { return ok_; }

    /** @return the last line it was sent (after it was answered) */
    std::string received() const {
        while (!done_ && !stop_) std::this_thread::sleep_for(std::chrono::milliseconds(1));
        return received_;
    }

private:
    std::string path_;
    std::string reply_;
    int fd_ = -1;
    bool ok_ = false;
    std::atomic<bool> stop_ {false};
    std::atomic<bool> done_ {false};
    std::string received_;
    std::thread thread_;

    /** Answer connections until stopped. */
    void serve() {
        while (!stop_) {
            const int client = ::accept(fd_, nullptr, nullptr);
            if (client < 0) return;
            std::string line;
            char c = 0;
            while (::read(client, &c, 1) == 1 && c != '\n') line += c;
            received_ = line;
            done_ = true;
            if (!reply_.empty()) {
                if (::write(client, reply_.data(), reply_.size()) < 0) std::perror("write");
            } else {
                // Never answer: hold the connection until the test is over
                while (!stop_) std::this_thread::sleep_for(std::chrono::milliseconds(5));
            }
            ::close(client);
        }
    }
};

/**
 * Seconds on a monotonic clock.
 * @return seconds
 */
double monotonic() {
    using namespace std::chrono;
    return duration<double>(steady_clock::now().time_since_epoch()).count();
}

/**
 * Poll a control until its command finishes (or 3 s pass).
 * @param control the control
 * @return how long it took (s)
 */
double waitReply(eyecam::Control& control) {
    const double start = monotonic();
    while (control.busy() && monotonic() - start < 3.0) {
        control.poll(monotonic());
        std::this_thread::sleep_for(std::chrono::milliseconds(2));
    }
    return monotonic() - start;
}

void testControl() {
    const std::string dir = tempDir();
    const std::string socket = dir + "/ctl.sock";

    // No recorder: fails at once, without waiting
    {
        eyecam::Control control;
        const double start = monotonic();
        CHECK(!control.send(socket, "start", monotonic()));
        CHECK(monotonic() - start < 0.1);
        CHECK(!control.busy() && control.hasReply());
        CHECK(!control.reply().ok);
        SAME(control.reply().command, "start");
        CHECK(control.reply().error.find("connect") == 0);
    }
    // "ok"
    {
        FakeRecorder recorder(socket, "ok\n");
        CHECK(recorder.ok());
        eyecam::Control control;
        const double start = monotonic();
        CHECK(control.send(socket, "start", monotonic()));
        CHECK(monotonic() - start < 0.1);  // sending never waits for the reply
        CHECK(control.busy());
        CHECK(!control.send(socket, "stop", monotonic()));  // one at a time
        waitReply(control);
        CHECK(!control.busy());
        CHECK(control.reply().ok);
        SAME(recorder.received(), "start");
    }
    // The light warning's "Start without light": the protocol goes with the command, on the same line
    {
        FakeRecorder recorder(socket, "ok\n");
        eyecam::Control control;
        CHECK(control.send(socket, eyecam::startCommand(eyecam::StartChoice::WithoutLight), monotonic()));
        waitReply(control);
        CHECK(control.reply().ok);
        SAME(control.reply().command, "start widen_nolight");
        SAME(recorder.received(), "start widen_nolight");
    }
    // A calibration: the command as one line
    {
        FakeRecorder recorder(socket, "ok\n");
        eyecam::Control control;
        CHECK(control.send(socket, eyecam::calibCommand(eyecam::Calib::Wear), monotonic()));
        waitReply(control);
        CHECK(control.reply().ok);
        SAME(recorder.received(), "calib wear");
        CHECK(eyecam::runOfCommand(control.reply().command) == eyecam::Run::CalibWear);
    }
    // ...and the recorder's Japanese reason when it says no
    {
        FakeRecorder recorder(socket, "err 先に calib wear をしてね\n");
        eyecam::Control control;
        CHECK(control.send(socket, eyecam::calibCommand(eyecam::Calib::User), monotonic()));
        waitReply(control);
        CHECK(!control.reply().ok);
        SAME(control.reply().command, "calib user");
        SAME(control.reply().error, "先に calib wear をしてね");
        SAME(recorder.received(), "calib user");
    }
    // "err <reason>"
    {
        FakeRecorder recorder(socket, "err not idle\n");
        eyecam::Control control;
        CHECK(control.send(socket, "stop", monotonic()));
        waitReply(control);
        CHECK(!control.reply().ok);
        SAME(control.reply().command, "stop");
        SAME(control.reply().error, "not idle");
        SAME(recorder.received(), "stop");
    }
    // No reply: gives up after the timeout, never blocking a poll
    {
        FakeRecorder recorder(socket, "");
        eyecam::Control control;
        CHECK(control.send(socket, "start", monotonic(), 0.3));
        double longestPoll = 0;
        const double start = monotonic();
        while (control.busy() && monotonic() - start < 3.0) {
            const double before = monotonic();
            control.poll(monotonic());
            longestPoll = std::max(longestPoll, monotonic() - before);
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
        const double took = monotonic() - start;
        CHECK(!control.busy());
        CHECK(took > 0.25 && took < 1.0);
        CHECK(longestPoll < 0.05);
        SAME(control.reply().error, "no reply in time");
    }
    // A reply without its newline before the recorder closes still counts
    {
        FakeRecorder recorder(socket, "ok");
        eyecam::Control control;
        CHECK(control.send(socket, "stop", monotonic()));
        waitReply(control);
        CHECK(control.reply().ok);
    }
    ::rmdir(dir.c_str());
}

}  // namespace

/**
 * Run the tests.
 * @return 0 if all passed
 */
void testUtf8() {
    // Valid text stays as it is
    SAME(validUtf8("校正できた ok"), "校正できた ok");
    SAME(validUtf8(""), "");
    const std::string bad = "\xEF\xBF\xBD";
    // A cut character, a stray continuation byte, an overlong form, a surrogate, past U+10FFFF, 0xFF: replaced
    SAME(validUtf8(std::string("ab\xE6\xA0")), "ab" + bad + bad);
    SAME(validUtf8(std::string("\x80x")), bad + "x");
    SAME(validUtf8(std::string("\xC0\xAF")), bad + bad);
    SAME(validUtf8(std::string("\xED\xA0\x80")), bad + bad + bad);
    SAME(validUtf8(std::string("\xF4\x90\x80\x80")), bad + bad + bad + bad);
    SAME(validUtf8(std::string("\xFF")), bad);
    SAME(validUtf8(std::string("\xF0\x9F\x98\x80")), "\xF0\x9F\x98\x80");  // a 4-byte one is fine
    // Cut on a boundary: "校" is 3 bytes
    const std::string ja = "校正";
    CHECK(utf8Prefix(ja, 4) == 3);
    CHECK(utf8Prefix(ja, 3) == 3);
    CHECK(utf8Prefix(ja, 2) == 0);
    CHECK(utf8Prefix(ja, 99) == ja.size());
    CHECK(utf8Prefix("abc", 2) == 2);
    // status.json's texts and a reply come out valid
    const Status s = eyecam::parseStatus("{\"state\": \"error\", \"message\": \"\xE6\xA0\", \"message_en\": \"x\xFF\", "
                                         "\"step_label\": \"\xC3\"}",
                                         kNow);
    CHECK(s.present);
    SAME(s.message, bad + bad);
    SAME(s.messageEn, "x" + bad);
    SAME(s.stepLabel, bad);
    SAME(eyecam::parseReply(std::string("err \xE6\xA0\xA1\xE6"), "start").error, "\xE6\xA0\xA1" + bad);
    // A status file too large isn't read
    const std::string dir = tempDir();
    const RemoveDir gone {dir};
    {
        std::ofstream big(dir + "/status.json", std::ios::binary);
        big << "{\"state\": \"idle\", \"message\": \"" << std::string(eyecam::kMaxStatusBytes, 'a') << "\"}";
    }
    const Status tooBig = eyecam::readStatus(dir);
    CHECK(!tooBig.present);
    SAME(tooBig.readError, "status.json is too large");
    {
        std::ofstream small(dir + "/status.json", std::ios::binary | std::ios::trunc);
        small << "{\"state\": \"idle\", \"message\": \"\xE6\xA0\"}";
    }
    const Status read = eyecam::readStatus(dir);
    CHECK(read.present);
    SAME(read.message, bad + bad);
}

void testCameraRate() {
    // cam_fps as eyecam-rec writes it: [left, right], null while not locked
    {
        const Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": true, \"live\": true, \"cam_fps\": [15.020, 14.980]}", kNow);
        CHECK(s.hasCamFps && s.camFps[0] == 15.02 && s.camFps[1] == 14.98);
        CHECK(eyecam::cameraFps(s) == 14.98 && eyecam::cameraFps(s, 0) == 15.02);
        CHECK(eyecam::cameraFps(s) < eyecam::kLowCameraFps);
    }
    {
        const Status s =
            eyecam::parseStatus("{\"state\": \"idle\", \"locked\": true, \"cam_fps\": [90.0, null]}", kNow);
        CHECK(s.hasCamFps && std::isnan(s.camFps[1]) && eyecam::cameraFps(s) == 90.0);
        const Status none = eyecam::parseStatus("{\"state\": \"idle\", \"cam_fps\": [null, null]}", kNow);
        CHECK(none.hasCamFps && std::isnan(eyecam::cameraFps(none)));
        // Odd values are null, an older eyecam-rec has none
        const Status odd = eyecam::parseStatus("{\"state\": \"idle\", \"cam_fps\": [-3, \"90\"]}", kNow);
        CHECK(std::isnan(odd.camFps[0]) && std::isnan(odd.camFps[1]));
        const Status old = eyecam::parseStatus("{\"state\": \"idle\", \"cam_fps\": 90}", kNow);
        CHECK(!old.hasCamFps && std::isnan(eyecam::cameraFps(old)));
        Status zero;
        CHECK(std::isnan(eyecam::cameraFps(zero)));
    }
    // The setup redraws when the rate becomes low or changes while low, not for every change of a fast one
    {
        eyecam::View a;
        a.status = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": true, \"live\": true, \"cam_fps\": [90.1, 89.9]}", kNow);
        eyecam::View b = a;
        b.status.camFps[0] = 89.4;
        CHECK(eyecam::signature(a) == eyecam::signature(b));
        b.status.camFps[0] = b.status.camFps[1] = 15.0;
        CHECK(eyecam::signature(a) != eyecam::signature(b));
        eyecam::View c = b;
        c.status.camFps[0] = c.status.camFps[1] = 18.0;
        CHECK(eyecam::signature(b) != eyecam::signature(c));
    }
}

void testPupils() {
    using eyecam::EyeSight;
    // pupil_l / pupil_r and calib_failed_eye as eyecam-rec writes them (null when it can't tell)
    {
        const Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": true, \"live\": true, \"calib_failed_eye\": \"R\", "
            "\"pupil_l\": 0.970, \"pupil_r\": null}",
            kNow);
        CHECK(s.hasPupil);
        CHECK(std::fabs(s.pupil[0] - 0.97) < 1e-9 && std::isnan(s.pupil[1]));
        SAME(s.calibFailedEye, "R");
        CHECK(eyecam::eyeSight(s, 0) == EyeSight::Seen);
        // Live processing on and no share: that eye's video stopped
        CHECK(eyecam::eyeSight(s, 1) == EyeSight::NotSeen);
        CHECK(!eyecam::pupilTrouble(s));
        CHECK(eyecam::partialEye(s) == 1);
    }
    // Out of range is clamped, odd types are null
    {
        const Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": true, \"pupil_l\": 1.5, \"pupil_r\": \"0.9\"}", kNow);
        CHECK(s.hasPupil && s.pupil[0] == 1.0 && std::isnan(s.pupil[1]));
    }
    // An older eyecam-rec without them: "locked" is all there is, as before
    {
        const Status s = eyecam::parseStatus("{\"state\": \"idle\", \"locked\": true, \"live\": true}", kNow);
        CHECK(!s.hasPupil && std::isnan(s.pupil[0]) && std::isnan(s.pupil[1]));
        CHECK(s.calibFailedEye.empty() && eyecam::partialEye(s) == -1);
        CHECK(eyecam::eyeSight(s, 0) == EyeSight::Seen && eyecam::eyeSight(s, 1) == EyeSight::Seen);
        CHECK(!eyecam::pupilTrouble(s));
        Status off = s;
        off.locked = false;
        CHECK(eyecam::eyeSight(off, 0) == EyeSight::NotSeen && eyecam::eyeSight(off, 1) == EyeSight::NotSeen);
    }
    // The thresholds: seen from 50 %, not found under 20 %, only sometimes between; nothing without the video
    {
        Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": true, \"live\": true, \"pupil_l\": 0.5, \"pupil_r\": 0.95}",
            kNow);
        const struct {
            double share;
            EyeSight sight;
        } kShares[] = {{0.97, EyeSight::Seen},  {0.5, EyeSight::Seen},     {0.49, EyeSight::Weak},
                       {0.2, EyeSight::Weak},   {0.19, EyeSight::NoPupil}, {0.0, EyeSight::NoPupil}};
        for (const auto& item : kShares) {
            s.pupil[0] = item.share;
            CHECK(eyecam::eyeSight(s, 0) == item.sight);
            CHECK(eyecam::pupilTrouble(s) == (item.sight != EyeSight::Seen));
            CHECK(eyecam::eyeSight(s, 1) == EyeSight::Seen);
        }
        s.pupil[0] = 0.0;
        s.locked = false;
        CHECK(eyecam::eyeSight(s, 0) == EyeSight::NotSeen && !eyecam::pupilTrouble(s));
        // Live processing off (both null): the video is all it knows
        s.locked = true;
        s.live = false;
        s.pupil[0] = s.pupil[1] = std::nan("");
        CHECK(eyecam::eyeSight(s, 0) == EyeSight::Seen && eyecam::eyeSight(s, 1) == EyeSight::Seen);
        CHECK(!eyecam::pupilTrouble(s));
    }
    // The signature follows how each eye looks, not every change of its share
    {
        eyecam::View a;
        a.status = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": true, \"live\": true, \"pupil_l\": 0.97, \"pupil_r\": 0.95}",
            kNow);
        eyecam::View b = a;
        b.status.pupil[0] = 0.91;
        CHECK(eyecam::signature(a) == eyecam::signature(b));
        b.status.pupil[0] = 0.05;
        CHECK(eyecam::signature(a) != eyecam::signature(b));
        b = a;
        b.status.calibFailedEye = "L";
        CHECK(eyecam::signature(a) != eyecam::signature(b));
    }
    // The eyes a failed calibration names: from its message (the new forms and an older eyecam-rec's)
    {
        const struct {
            const char* message;
            int eyes;
        } kMessages[] = {
            {"両目の瞳がうまく見えなかった（HMD のかぶり方を直して、もう一度）[左 12/486・右 30/486、90 必要]",
             eyecam::kLeftEyeBit | eyecam::kRightEyeBit},
            {"左目の瞳がうまく見えなかった（HMD のかぶり方を直して、もう一度）[12/486、90 必要]。"
             "右目を閉じたのが検出できなかった（もう一度、しっかり閉じてね）",
             eyecam::kLeftEyeBit | eyecam::kRightEyeBit},
            {"右目の上まぶたの線が見つからなかった（HMD のかぶり方を直して、もう一度）[40/486、90 必要]",
             eyecam::kRightEyeBit},
            {"左目: 下を見ても目の開きが変わっていない（もう一度、しっかり下を見てね）", eyecam::kLeftEyeBit},
            {"右のカメラの映像が 3 秒届きません", 0},
            {"", 0},
        };
        Status s;
        s.state = State::Error;
        for (const auto& item : kMessages) {
            s.message = item.message;
            CHECK(eyecam::failedEyes(s) == item.eyes);
        }
        // ...only an error's (a calibration that went through names the eye it went without, too)
        s.state = State::Idle;
        s.message = kMessages[0].message;
        CHECK(eyecam::failedEyes(s) == 0);
        // (a stale calib_failed_eye doesn't make a failure before the fit one of both eyes)
        s.state = State::Error;
        s.calibFailedEye = "LR";
        s.message = "右のカメラの映像が 3 秒届きません";
        CHECK(eyecam::failedEyes(s) == 0);
    }
    // One eye failed but it went through: which, and on what values
    {
        Status s;
        s.state = State::Idle;
        s.calibFailedEye = "L";
        s.message = "校正できた（左目は瞳がうまく見えなかったので、前の値を使うよ）[12/486、90 必要]";
        CHECK(eyecam::partialEye(s) == 0 && !eyecam::partialProvisional(s));
        s.message = "校正できた（左目は上まぶたの線が見つからなかったので、仮の値を使うよ）[20/300、90 必要]";
        CHECK(eyecam::partialProvisional(s));
        s.calibFailedEye = "LR";
        CHECK(eyecam::partialEye(s) == -1);
        s.calibFailedEye = "";
        CHECK(eyecam::partialEye(s) == -1);
    }
    // A user calibration that went through with the standard look-down correction on an eye (its squint learned)
    {
        Status s;
        s.state = State::Idle;
        s.message = "校正できた（右目は下を見たときの補正を標準の値にしたよ）";
        CHECK(eyecam::lookDownDefaultEyes(s) == eyecam::kRightEyeBit);
        s.message = "校正できた（左目は下を見たときの補正を標準の値にしたよ）。注意: 左右の差が大きい [細め 0.27]";
        CHECK(eyecam::lookDownDefaultEyes(s) == eyecam::kLeftEyeBit);
        s.message = "校正できた（両目とも下を見たときの補正を標準の値にしたよ）";
        CHECK(eyecam::lookDownDefaultEyes(s) == (eyecam::kLeftEyeBit | eyecam::kRightEyeBit));
        // (all of it measured, a failure, or the next run)
        s.message = "校正できた（ユーザー）。注意: 左右の差が大きい [下を見たとき 0.39、細め 0.08]";
        CHECK(eyecam::lookDownDefaultEyes(s) == 0);
        s.message = "右目: 下を見ても目の開きが変わっていない（もう一度、しっかり下を見てね）[1.43 / 普段 1.44]";
        CHECK(eyecam::lookDownDefaultEyes(s) == 0);
        s.message = "校正できた（右目は下を見たときの補正を標準の値にしたよ）";
        s.state = State::Calibrating;
        CHECK(eyecam::lookDownDefaultEyes(s) == 0);
    }
    // ...as a newer eyecam-rec says it in status.json (then the message isn't read)
    {
        Status s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": \"校正できた（ユーザー）\", "
                                       "\"user_look_down_default\": [true, false]}",
                                       kNow);
        CHECK(s.hasUserLookDownDefault && eyecam::lookDownDefaultEyes(s) == eyecam::kLeftEyeBit);
        s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": "
                                "\"校正できた（右目は下を見たときの補正を標準の値にしたよ）\", "
                                "\"user_look_down_default\": [false, false]}",
                                kNow);
        CHECK(s.hasUserLookDownDefault && eyecam::lookDownDefaultEyes(s) == 0);
        s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": "
                                "\"校正できた（右目は下を見たときの補正を標準の値にしたよ）\"}",
                                kNow);
        CHECK(!s.hasUserLookDownDefault && eyecam::lookDownDefaultEyes(s) == eyecam::kRightEyeBit);
    }
    // ...and the eyes on the previous user calibration's look-down correction (status.json only: an eyecam-rec
    // before it never kept it)
    {
        Status s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": "
                                       "\"校正できた（左目は下を見たときの補正を前の値のままにしたよ。"
                                       "右目は下を見たときの補正を標準の値にしたよ）\", "
                                       "\"user_look_down_default\": [false, true], "
                                       "\"user_look_down_previous\": [true, false]}",
                                       kNow);
        CHECK(s.hasUserLookDownPrevious && eyecam::lookDownPreviousEyes(s) == eyecam::kLeftEyeBit);
        CHECK(eyecam::lookDownDefaultEyes(s) == eyecam::kRightEyeBit);
        s.state = State::Calibrating;
        CHECK(eyecam::lookDownPreviousEyes(s) == 0);
        s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": "
                                "\"校正できた（両目とも下を見たときの補正を前の値のままにしたよ）\", "
                                "\"user_look_down_default\": [false, false], "
                                "\"user_look_down_previous\": [true, true]}",
                                kNow);
        CHECK(eyecam::lookDownPreviousEyes(s) == (eyecam::kLeftEyeBit | eyecam::kRightEyeBit));
        CHECK(eyecam::lookDownDefaultEyes(s) == 0);
        s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": \"校正できた（ユーザー）\", "
                                "\"user_look_down_default\": [false, false]}",
                                kNow);
        CHECK(!s.hasUserLookDownPrevious && eyecam::lookDownPreviousEyes(s) == 0);
    }
    // ...and the eyes on the standard or the previous squint (squeezed shut: issue 54; status.json only)
    {
        Status s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": \"校正できた（右目は細めが強すぎて閉じた目と"
                                       "区別できなかったので、細めは標準の値にしたよ）\", "
                                       "\"user_look_down_default\": [false, false], "
                                       "\"user_look_down_previous\": [false, false], "
                                       "\"user_squint_default\": [false, true], "
                                       "\"user_squint_previous\": [true, false]}",
                                       kNow);
        CHECK(s.hasUserSquintDefault && eyecam::squintDefaultEyes(s) == eyecam::kRightEyeBit);
        CHECK(s.hasUserSquintPrevious && eyecam::squintPreviousEyes(s) == eyecam::kLeftEyeBit);
        s.state = State::Calibrating;
        CHECK(eyecam::squintDefaultEyes(s) == 0 && eyecam::squintPreviousEyes(s) == 0);
        s = eyecam::parseStatus("{\"state\": \"idle\", \"message\": \"校正できた（ユーザー）\", "
                                "\"user_look_down_default\": [false, false]}",
                                kNow);
        CHECK(!s.hasUserSquintDefault && !s.hasUserSquintPrevious && eyecam::squintDefaultEyes(s) == 0);
    }
    // The card after it: the squint's eyes, the look down's, or both; as before when no squint went on other values
    {
        const UiText& ja = uiText(Language::Ja);
        const UiText& en = uiText(Language::En);
        const auto card = [](const UiText& t, const char* flags) {
            return eyecam::userCalibCard(
                t, eyecam::parseStatus(std::string("{\"state\": \"idle\", \"message\": \"校正できた（ユーザー）\", ") + flags +
                                           "}",
                                       kNow));
        };
        const char* none = "\"user_look_down_default\": [false, false], \"user_squint_default\": [false, false]";
        eyecam::UserCalibCard c = card(ja, none);
        CHECK(!c.fallback && c.pill == ja.calibDonePill);
        SAME(c.body, ja.calibUserDoneBody);
        // (the look down alone: the texts it had)
        c = card(ja, "\"user_look_down_default\": [false, true]");
        CHECK(c.fallback && c.pill == ja.userPartialPill);
        SAME(c.body, "細めは覚えたよ。右目は、下を見たときの目の開きがうまく測れなかったので（まつげなど）、下を見たときの補正は"
                     "標準の値を使うよ");
        c = card(ja, "\"user_look_down_default\": [false, true], \"user_look_down_previous\": [true, false]");
        CHECK(c.pill == ja.userMixedPill);
        SAME(c.body, "細めは覚えたよ。下を見たときの目の開きがうまく測れなかったので（まつげなど）、下を見たときの補正は、"
                     "左目は前の値のまま、右目は標準の値にしたよ");
        // The squint alone: no "squinting is learned"
        c = card(ja, "\"user_squint_default\": [false, true]");
        CHECK(c.fallback && c.pill == ja.userSquintStandardPill);
        SAME(c.body, "右目は、細めが強すぎて閉じた目と区別できなかったので、細めは標準の値を使うよ。ほかは覚えたよ");
        c = card(ja, "\"user_squint_previous\": [true, true]");
        CHECK(c.pill == ja.userSquintPreviousPill);
        SAME(c.body, "両目は、細めが強すぎて閉じた目と区別できなかったので、細めは前の値のままにしたよ。ほかは覚えたよ");
        c = card(ja, "\"user_squint_default\": [true, false], \"user_squint_previous\": [false, true]");
        CHECK(c.pill == ja.userMixedPill);
        SAME(c.body, "右目は、細めが強すぎて閉じた目と区別できなかったので、細めは前の値のままにしたよ。"
                     "左目は、細めが強すぎて閉じた目と区別できなかったので、細めは標準の値を使うよ。ほかは覚えたよ");
        // Both: the squint first, then the look down, and no "the rest is learned"
        c = card(ja, "\"user_squint_default\": [false, true], \"user_look_down_default\": [true, false]");
        CHECK(c.fallback && c.pill == ja.userPartialPill);
        SAME(c.body, "右目は、細めが強すぎて閉じた目と区別できなかったので、細めは標準の値を使うよ。"
                     "左目は、下を見たときの目の開きがうまく測れなかったので（まつげなど）、下を見たときの補正は標準の値を使うよ");
        c = card(ja, "\"user_squint_default\": [false, true], \"user_look_down_previous\": [false, true]");
        CHECK(c.pill == ja.userMixedPill);
        c = card(en, "\"user_squint_default\": [false, true], \"user_look_down_default\": [true, false]");
        SAME(c.body, "Right eye: the squint was too strong to tell from a closed eye, so the standard squint is used. "
                     "Left eye: looking down couldn't be measured well (lashes, perhaps), so the standard correction is "
                     "used");
        c = card(en, "\"user_squint_previous\": [true, false]");
        CHECK(c.pill == en.userSquintPreviousPill);
        SAME(c.body, "Left eye: the squint was too strong to tell from a closed eye, so the previous squint is kept. The "
                     "rest is learned");
        // (all of the new texts there in both languages, the formats with one %s)
        for (const UiText* t : {&ja, &en}) {
            for (const char* text : {t->userSquintStandardPill, t->userSquintPreviousPill, t->userRestLearned,
                                     t->userSentenceSep}) {
                CHECK(text != nullptr && text[0] != '\0');
            }
            for (const char* f : {t->userSquintStandardFormat, t->userSquintPreviousFormat,
                                  t->userLookDownStandardFormat, t->userLookDownPreviousFormat}) {
                const std::string format(f);
                CHECK(format.find("%s") != std::string::npos && format.find("%s", format.find("%s") + 2) == std::string::npos);
            }
        }
    }
}

void testSearch() {
    using eyecam::Search;
    // Why the video isn't found, as eyecam-rec writes it while searching (with the proximity reading)
    {
        const Status s = eyecam::parseStatus(
            "{\"state\": \"idle\", \"has_buffers\": true, \"locked\": false, \"prox\": 11.6, \"search\": \"not_worn\"}", kNow);
        CHECK(s.hasSearch && s.search == "not_worn" && std::fabs(s.prox - 11.6) < 1e-9);
        CHECK(eyecam::searchReason(s) == Search::NotWorn);
        // Holding the buffers isn't the video
        CHECK(!eyecam::videoFlowing(s));
        for (const Language language : {Language::Ja, Language::En}) {
            const std::string line = eyecam::searchText(uiText(language), s);
            CHECK(line.find("12") != std::string::npos && line.find('%') == std::string::npos);
        }
        // No reading: the sentence alone
        Status unread = s;
        unread.prox = -1;
        SAME(eyecam::searchText(uiText(Language::Ja), unread), uiText(Language::Ja).searchNotWorn);
    }
    {
        const struct {
            const char* json;
            Search reason;
        } kReasons[] = {
            {"{\"state\": \"calibrating\", \"locked\": false, \"search\": \"no_video\"}", Search::NoVideo},
            {"{\"state\": \"searching\", \"locked\": false, \"search\": \"one_eye\"}", Search::OneEye},
            // Locked, not looked yet, something new, or an older eyecam-rec without it: no line
            {"{\"state\": \"idle\", \"locked\": true, \"search\": \"no_video\"}", Search::None},
            {"{\"state\": \"idle\", \"locked\": false, \"search\": \"\"}", Search::None},
            {"{\"state\": \"idle\", \"locked\": false, \"search\": \"asleep\"}", Search::None},
            {"{\"state\": \"idle\", \"locked\": false}", Search::None},
        };
        for (const auto& item : kReasons) {
            const Status s = eyecam::parseStatus(item.json, kNow);
            CHECK(eyecam::searchReason(s) == item.reason);
            CHECK(eyecam::searchText(uiText(Language::En), s).empty() == (item.reason == Search::None));
        }
        const Status old = eyecam::parseStatus("{\"state\": \"idle\", \"locked\": false}", kNow);
        CHECK(!old.hasSearch && std::isnan(old.prox));
    }
    // The video: locked, or frames counted
    {
        Status s = eyecam::parseStatus("{\"state\": \"recording\", \"locked\": false, \"fps_l\": 0, \"fps_r\": 0}", kNow);
        CHECK(!eyecam::videoFlowing(s));
        s.fpsR = 29.9;
        CHECK(eyecam::videoFlowing(s));
        s.fpsR = 0;
        s.locked = true;
        CHECK(eyecam::videoFlowing(s));
    }
    // The signature follows the reason, and the reading only while it is shown (to the whole number)
    {
        eyecam::View a;
        a.status = eyecam::parseStatus(
            "{\"state\": \"idle\", \"locked\": false, \"prox\": 11.6, \"search\": \"not_worn\"}", kNow);
        eyecam::View b = a;
        b.status.prox = 11.8;
        SAME(eyecam::signature(a), eyecam::signature(b));
        b.status.prox = 14.2;
        CHECK(eyecam::signature(a) != eyecam::signature(b));
        b = a;
        b.status.search = "no_video";
        CHECK(eyecam::signature(a) != eyecam::signature(b));
        a.status.search = b.status.search;
        b.status.prox = 30.0;
        SAME(eyecam::signature(a), eyecam::signature(b));
    }
}

int main() {
    testParse();
    testPupils();
    testCameraRate();
    testSearch();
    testVisible();
    testText();
    testFill();
    testConfirm();
    testNoLight();
    testFade();
    testHideAtOnce();
    testCalib();
    testCalibText();
    testAutoGrab();
    testSensitivity();
    testMessageEn();
    testSetupParse();
    testSetupStep();
    testRecenterWarmup();
    testSetupFlow();
    testErrorBack();
    testCalibChips();
    testPageCalib();
    testSource();
    testSetupTools();
    testReply();
    testDriftlogParse();
    testUtf8();
    testReadFile();
    testProtocolFile();
    testFollowProtocol();
    testRecordingChips();
    testChipWindow();
    testControl();
    if (gFailures > 0) {
        std::fprintf(stderr, "%d check(s) failed\n", gFailures);
        return 1;
    }
    std::printf("eyecam-test: all passed\n");
    return 0;
}

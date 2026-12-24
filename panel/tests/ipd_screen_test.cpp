// Tests for "Measure IPD"'s screen (ipd_screen.cpp) on a made-up clock: the dot, the first seconds skipped, the IPD to
// set said once and the setting followed, "that's it" once, the average of the results since the headset was put on (at
// once on the dial's narrow side, and when it couldn't measure this time), forgotten when it is taken off (also across
// the Frame's sleep), couldn't measure (never steady, too few pupils, no frames, no calibration, no setting), measuring
// again and closing; its lines in both languages. Built with the panel as ipd-screen-test; exits non-zero on failure.
#include "ipd_screen.h"

#include <cmath>
#include <cstdio>
#include <random>
#include <string>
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

/** The loop's frame rate in these tests (a frame of each eye every tick). */
constexpr double kRate = 60.0;

/** The pupils 60.0 mm apart (an estimate of about 60.75 with the dot's near correction: "61"). */
constexpr ipd::Vec3 kEyes[2] = {{-30.0, -1.0, 7.0}, {30.0, -1.0, 7.0}};

/** What the loop saw over a run of ticks. */
struct Run {
    std::string cues;        ///< the cues said, in order, separated by spaces
    double resultAt = -1.0;  ///< when the phase became Result (-1: never)
    double failedAt = -1.0;  ///< ...Failed
    bool dotAfterResult = false;
    long dotTicks = 0;       ///< (steadyAt) the ticks the dot was up
};

/**
 * Tick the screen from t0 to t1 at kRate, with frames as asked.
 * @param s the screen
 * @param t0 from (s)
 * @param t1 to
 * @param setting the dial's setting
 * @param frames frames come from the cameras
 * @param pupils ...with a pupil placed
 * @param noise the pupils' noise (mm)
 * @param rng noise
 * @return what was seen
 */
Run ticks(ipd_screen::Screen& s, double t0, double t1, double setting, bool frames, bool pupils, double noise,
          std::mt19937& rng) {
    Run run;
    std::normal_distribution<double> n(0.0, noise);
    const long count = std::lround((t1 - t0) * kRate);
    for (long i = 0; i < count; ++i) {
        const double t = t0 + static_cast<double>(i) / kRate;
        if (frames) {
            s.framesSeen(t);
            if (pupils) {
                for (int eye = 0; eye < 2; ++eye) {
                    s.add(eye, t, {kEyes[eye].x + n(rng), kEyes[eye].y + n(rng), kEyes[eye].z + n(rng)});
                }
            }
        }
        const ipd_screen::Phase before = s.view().phase;
        const ipd_screen::Tick tick = s.tick(t, setting);
        if (!tick.cue.empty()) run.cues += (run.cues.empty() ? "" : " ") + tick.cue;
        if (tick.changed && s.view().phase == ipd_screen::Phase::Result) run.resultAt = t;
        if (tick.changed && s.view().phase == ipd_screen::Phase::Failed) run.failedAt = t;
        if (before == ipd_screen::Phase::Result && tick.showDot) run.dotAfterResult = true;
    }
    return run;
}

/**
 * One measurement: opened at t0, pupils this far apart placed the whole time.
 * @param s the screen
 * @param apartMm the pupils apart (mm; the estimate is about 0.7 mm more, the near correction)
 * @param setting the dial's setting
 * @param t1 ticked for this long (s)
 * @param rng noise
 * @param t0 from (s)
 * @param noise the pupils' noise (mm)
 * @return what was seen
 */
Run steadyAt(ipd_screen::Screen& s, double apartMm, double setting, double t1, std::mt19937& rng, double t0 = 0.0,
             double noise = 0.3) {
    Run run;
    std::normal_distribution<double> n(0.0, noise);
    s.open(t0);
    const long count = std::lround(t1 * kRate);
    for (long i = 0; i < count; ++i) {
        const double t = t0 + static_cast<double>(i) / kRate;
        s.framesSeen(t);
        s.add(0, t, {-apartMm / 2 + n(rng), -1.0 + n(rng), 7.0 + n(rng)});
        s.add(1, t, {apartMm / 2 + n(rng), -1.0 + n(rng), 7.0 + n(rng)});
        const ipd_screen::Tick tick = s.tick(t, setting);
        if (!tick.cue.empty()) run.cues += (run.cues.empty() ? "" : " ") + tick.cue;
        if (tick.showDot) run.dotTicks += 1;
        if (tick.changed && s.view().phase == ipd_screen::Phase::Failed) run.failedAt = t;
        if (tick.changed && s.view().phase == ipd_screen::Phase::Result) run.resultAt = t;
    }
    return run;
}

void aSteadyLookSaysTheTargetOnce() {
    std::mt19937 rng(7);
    ipd_screen::Screen s;
    CHECK(!s.active());
    CHECK(!s.tick(0.0, 63.9).showCaption);
    s.open(0.0);
    CHECK(s.active() && s.measuring());
    // The dot and its line, the usual time running down
    ipd_screen::Tick tick = s.tick(0.0, 63.9);
    CHECK(tick.showDot && tick.showCaption && !tick.hide && tick.cue.empty());
    CHECK(s.view().secondsLeft == 10 && s.view().progress == 1.0);
    // Frames before kSkipSec are not used: wildly off ones there change nothing
    for (int i = 0; i < 60; ++i) {
        s.framesSeen(i / kRate);
        s.add(0, i / kRate, {-40.0, 0.0, 7.0});
        s.add(1, i / kRate, {40.0, 0.0, 7.0});
    }
    // Steady: said once a window spans kSpanSec (about 9.2 s in), "61", the dot gone, the line with the setting
    const Run run = ticks(s, 1.0, 20.0, 63.9, true, true, 0.3, rng);
    CHECK(run.cues == "ipd_61");
    CHECK(run.resultAt >= ipd_screen::kSkipSec + ipd_screen::kSpanSec - 0.01 && run.resultAt < 10.0);
    CHECK(!run.dotAfterResult);
    const ipd_screen::View& v = s.view();
    CHECK(v.phase == ipd_screen::Phase::Result && v.target == 61 && !v.okAsIs && !v.matched);
    CHECK(std::fabs(v.estimateMm - 60.75) < 0.2);
    CHECK(v.frames[0] > 300 && v.frames[1] > 300 && v.secondsLeft == 0);
    const UiText& t = uiText(Language::En);
    CHECK(ipd_screen::caption(t, v) == "Set the IPD to 61 mm (now 63.9 mm)");
    CHECK(ipd_screen::resultTitle(t, v) == "Set the IPD to 61 mm");
    CHECK(ipd_screen::logLine(v).find("set it to 61 (advised; average 60.") == 0);
    // The first result: nothing about an average
    CHECK(v.results.size() == 1 && !v.fromBefore && ipd_screen::basisLine(t, v).empty());
    // The dial turned: the line follows it; on the target "that's it" once, the line says it is fine
    tick = s.tick(21.0, 62.4);
    CHECK(tick.cue.empty() && !tick.showDot && tick.showCaption);
    CHECK(ipd_screen::caption(t, s.view()) == "Set the IPD to 61 mm (now 62.4 mm)");
    tick = s.tick(22.0, 61.2);
    CHECK(tick.cue == ipd::kCueMatched && s.view().matched);
    CHECK(ipd_screen::caption(t, s.view()) == "The IPD is fine at 61.2 mm");
    // Away and back: said once only
    CHECK(s.tick(23.0, 62.5).cue.empty() && !s.view().matched);
    CHECK(s.tick(24.0, 61.0).cue.empty() && s.view().matched);
    // SteamVR not saying: "?"
    s.tick(25.0, NAN);
    CHECK(ipd_screen::caption(t, s.view()) == "Set the IPD to 61 mm (now ? mm)" && !s.view().matched);
}

void alreadyRightSaysSo() {
    std::mt19937 rng(8);
    ipd_screen::Screen s;
    // (about 0.9 mm from the estimate, on another whole mm)
    const Run run = steadyAt(s, 64.0, 63.9, 15.0, rng);
    CHECK(run.cues == "ipd_ok");
    CHECK(s.view().okAsIs && s.view().matched && s.view().target == 65);
    CHECK(ipd_screen::caption(uiText(Language::En), s.view()) == "The IPD is fine at 63.9 mm");
    CHECK(ipd_screen::logLine(s.view()).find("fine as set") != std::string::npos);
}

void unsteadyOrTooFewSaysItCouldNotMeasure() {
    std::mt19937 rng(9);
    // Never steady: pupils all over the place, kTimeoutSec, then "couldn't measure" (never a number)
    {
        ipd_screen::Screen s;
        s.open(0.0);
        const Run run = ticks(s, 0.0, 30.0, 63.9, true, true, 4.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail && run.resultAt < 0);
        CHECK(std::fabs(run.failedAt - ipd_screen::kTimeoutSec) < 0.05);
        CHECK(s.view().phase == ipd_screen::Phase::Failed && s.view().failure != ipd_screen::Failure::None);
        CHECK(s.view().failure == ipd_screen::Failure::Unsteady || s.view().failure == ipd_screen::Failure::Implausible);
        const ipd_screen::Tick tick = s.tick(31.0, 63.9);
        CHECK(!tick.showDot && tick.showCaption && tick.cue.empty());
        CHECK(std::string(ipd_screen::caption(uiText(Language::En), s.view())) == "Couldn't measure it. Try measuring again");
    }
    // Frames, but no pupil in them (eyes shut, looking away): too few
    {
        ipd_screen::Screen s;
        s.open(0.0);
        const Run run = ticks(s, 0.0, 30.0, 63.9, true, false, 0.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail);
        CHECK(s.view().failure == ipd_screen::Failure::TooFew);
        CHECK(ipd_screen::logLine(s.view()).find("couldn't measure: too few frames with a pupil and an iris: last estimate") ==
              0);
    }
}

void noFramesOrNoCalibrationFailAtOnce() {
    std::mt19937 rng(10);
    // No frames from the cameras: after kNoFramesSec, with why
    {
        ipd_screen::Screen s;
        s.open(0.0);
        s.framesError("an eyecam-rec without the iris part");
        const Run run = ticks(s, 0.0, 5.0, 63.9, false, false, 0.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail);
        CHECK(std::fabs(run.failedAt - ipd_screen::kNoFramesSec) < 0.05);
        CHECK(s.view().failure == ipd_screen::Failure::NoCameras);
        CHECK(s.view().detail == "an eyecam-rec without the iris part");
    }
    // Frames that stop coming: the same, kNoFramesSec after the last
    {
        ipd_screen::Screen s;
        s.open(0.0);
        ticks(s, 0.0, 4.0, 63.9, true, true, 0.3, rng);
        CHECK(s.measuring());
        const Run run = ticks(s, 4.0, 8.0, 63.9, false, false, 0.0, rng);
        CHECK(s.view().failure == ipd_screen::Failure::NoCameras && run.failedAt > 6.9 && run.failedAt < 7.1);
        CHECK(s.view().detail == "no new frames from the eye cameras");
    }
    // No factory calibration: at the next tick
    {
        ipd_screen::Screen s;
        s.open(0.0);
        s.fail(ipd_screen::Failure::NoGeometry, "/persist/eyetracking.json: No such file or directory");
        const ipd_screen::Tick tick = s.tick(0.0, 63.9);
        CHECK(tick.changed && tick.cue == ipd_screen::kCueFail && !tick.showDot);
        CHECK(s.view().failure == ipd_screen::Failure::NoGeometry);
        CHECK(ipd_screen::logLine(s.view()).find("no factory eye-camera calibration: /persist") != std::string::npos);
    }
}

void measuringAgainAndClosing() {
    std::mt19937 rng(11);
    ipd_screen::Screen s;
    s.open(0.0);
    ticks(s, 0.0, 12.0, 63.9, true, true, 0.3, rng);
    CHECK(s.view().phase == ipd_screen::Phase::Result);
    // Again: from nothing, the dot back, the old frames not used (a result no sooner than the usual time)
    s.open(12.0);
    CHECK(s.measuring() && s.view().target == 0 && std::isnan(s.view().estimateMm));
    const Run run = ticks(s, 12.0, 30.0, 63.9, true, true, 0.3, rng);
    CHECK(run.cues == "ipd_61" && run.resultAt >= 12.0 + ipd_screen::kSkipSec + ipd_screen::kSpanSec - 0.01);
    // Again after a failure works the same
    ipd_screen::Screen f;
    f.open(0.0);
    f.fail(ipd_screen::Failure::NoGeometry, "x");
    f.tick(0.0, 63.9);
    f.open(1.0);
    CHECK(f.measuring() && f.view().failure == ipd_screen::Failure::None);
    // Closing: the next tick says to hide, once; then nothing is shown
    s.close();
    CHECK(!s.active());
    ipd_screen::Tick tick = s.tick(31.0, 63.9);
    CHECK(tick.hide && !tick.showDot && !tick.showCaption && tick.cue.empty());
    tick = s.tick(32.0, 63.9);
    CHECK(!tick.hide && !tick.showCaption);
    CHECK(ipd_screen::caption(uiText(Language::En), s.view()).empty());
    // Frames while closed are not kept; closing twice is nothing
    s.add(0, 33.0, kEyes[0]);
    s.close();
    CHECK(!s.tick(34.0, 63.9).hide);
    // A failure reported while not measuring is ignored
    s.fail(ipd_screen::Failure::NoGeometry, "x");
    s.open(40.0);
    CHECK(s.tick(40.0, 63.9).cue.empty() && s.measuring());
}

void theLinesInBothLanguages() {
    for (Language language : {Language::Ja, Language::En}) {
        const UiText& t = uiText(language);
        ipd_screen::View v;
        v.phase = ipd_screen::Phase::Measuring;
        CHECK(ipd_screen::caption(t, v) == t.ipdLookDot);
        v.phase = ipd_screen::Phase::Result;
        v.target = 61;
        v.estimateMm = 60.8;
        v.settingMm = 63.9;
        const std::string advise = ipd_screen::caption(t, v);
        CHECK(advise.find("61") != std::string::npos && advise.find("63.9") != std::string::npos);
        CHECK(advise.find("%s") == std::string::npos);
        v.matched = true;
        const std::string fine = ipd_screen::caption(t, v);
        CHECK(fine != advise && fine.find("63.9") != std::string::npos && fine.find("%s") == std::string::npos);
        CHECK(ipd_screen::resultTitle(t, v).find("61") != std::string::npos);
        // What the value rests on: nothing for one just measured, how many from two on, from before with or without it
        v.results = {60.8};
        CHECK(ipd_screen::basisLine(t, v).empty());
        v.fromBefore = true;
        CHECK(ipd_screen::basisLine(t, v) == t.ipdBefore);
        v.results = {60.8, 60.6, 61.0};
        const std::string before = ipd_screen::basisLine(t, v);
        v.fromBefore = false;
        const std::string average = ipd_screen::basisLine(t, v);
        for (const std::string& line : {before, average}) {
            CHECK(line.find("3") != std::string::npos && line.find("%s") == std::string::npos);
        }
        CHECK(before != average);
        // ...and that it couldn't measure this time
        v.fromBefore = true;
        v.failure = ipd_screen::Failure::Unsteady;
        const std::string failedAverage = ipd_screen::basisLine(t, v);
        CHECK(failedAverage != before && failedAverage.find("3") != std::string::npos);
        CHECK(failedAverage.find("%s") == std::string::npos);
        v.results = {60.8};
        CHECK(ipd_screen::basisLine(t, v) == t.ipdFailedBefore);
        v.fromBefore = false;
        v.failure = ipd_screen::Failure::None;
        v.phase = ipd_screen::Phase::Failed;
        CHECK(ipd_screen::basisLine(t, v).empty());
        CHECK(ipd_screen::caption(t, v) == t.ipdFailedCaption);
        const ipd_screen::Failure all[] = {ipd_screen::Failure::NoGeometry, ipd_screen::Failure::NoCameras,
                                           ipd_screen::Failure::TooFew, ipd_screen::Failure::Unsteady,
                                           ipd_screen::Failure::Implausible};
        std::vector<std::string> texts;
        for (const ipd_screen::Failure f : all) {
            v.failure = f;
            texts.push_back(ipd_screen::failureText(t, v));
            CHECK(texts.back().size() > 10);
        }
        for (const ipd_screen::Failure f :
             {ipd_screen::Failure::DialEnd, ipd_screen::Failure::OutOfRange, ipd_screen::Failure::OddValue,
              ipd_screen::Failure::FarOff, ipd_screen::Failure::MiddleFirst, ipd_screen::Failure::NoSetting}) {
            v.failure = f;
            texts.push_back(ipd_screen::failureText(t, v));
        }
        for (size_t i = 0; i < texts.size(); ++i) {
            for (size_t j = i + 1; j < texts.size(); ++j) CHECK(texts[i] != texts[j] || (i == 3 && j == 4));
        }
        // The dial near an end: the middle first, also under the dot
        v.failure = ipd_screen::Failure::TooFew;
        v.settingMm = 63.9;
        CHECK(ipd_screen::dialHint(t, v).empty() && ipd_screen::caption(t, v) == t.ipdFailedCaption);
        v.settingMm = 60.0;
        CHECK(ipd_screen::dialHint(t, v).empty() && ipd_screen::caption(t, v) == t.ipdFailedCaption);
        v.settingMm = 57.8;
        CHECK(ipd_screen::dialHint(t, v).find("64") != std::string::npos);
        CHECK(ipd_screen::dialHint(t, v).find("%s") == std::string::npos);
        CHECK(ipd_screen::caption(t, v) == t.ipdFailedDialCaption);
        // Too far from the estimate: the middle first too
        v.failure = ipd_screen::Failure::FarOff;
        v.settingMm = 69.6;
        CHECK(ipd_screen::dialHint(t, v).find("64") != std::string::npos);
        CHECK(ipd_screen::caption(t, v) == t.ipdFailedDialCaption);
        v.phase = ipd_screen::Phase::Result;
        CHECK(ipd_screen::dialHint(t, v).empty());
        CHECK(std::string(t.guestIpdHint).find(t.ipdMeasure) != std::string::npos);
    }
    CHECK(ipd_screen::settingText(63.94) == "63.9" && ipd_screen::settingText(NAN) == "?");
}

void neverKeptToTheDialsEnds() {
    std::mt19937 rng(12);
    // The Frame's case: a steady 48 mm (pupils 47.3 apart + the near correction): never "58", no person's IPD
    {
        ipd_screen::Screen s;
        const Run run = steadyAt(s, 47.5, 64.0, 15.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail && run.resultAt < 0 && run.failedAt > 9.0 && run.failedAt < 10.0);
        CHECK(s.view().failure == ipd_screen::Failure::OddValue && s.view().target == 0);
        CHECK(ipd_screen::logLine(s.view()).find("couldn't measure: an estimate no IPD is likely to be: estimate 48.") == 0);
    }
    // A steady 55 or 72: a person's, but not on the dial: not advised either
    for (const double apart : {54.3, 71.3}) {
        ipd_screen::Screen s;
        const Run run = steadyAt(s, apart, 64.0, 15.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail && s.view().failure == ipd_screen::Failure::OutOfRange);
    }
    // The ends of what is advised: 57.6 says 58, 70.4 says 70 (rounded, not kept)
    for (const double apart : {56.85, 69.65}) {
        ipd_screen::Screen s;
        const Run run = steadyAt(s, apart, 64.0, 15.0, rng);
        CHECK(s.view().phase == ipd_screen::Phase::Result);
        CHECK(run.cues == (apart < 60 ? "ipd_58" : "ipd_70"));
    }
}

void theDialsNarrowEndIsLeftOut() {
    std::mt19937 rng(13);
    // Past 58.0 (the narrow end, 57.6, was never replayed): couldn't measure at once, set the dial to the middle
    {
        ipd_screen::Screen s;
        const Run run = steadyAt(s, 60.0, 57.8, 3.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail && run.failedAt == 0.0);
        CHECK(s.view().failure == ipd_screen::Failure::DialEnd && s.view().detail == "set 57.8 mm");
        CHECK(!ipd_screen::dialHint(uiText(Language::Ja), s.view()).empty());
        CHECK(ipd_screen::caption(uiText(Language::En), s.view()) == uiText(Language::En).ipdFailedDialCaption);
    }
    // Turned there while measuring: the same
    {
        ipd_screen::Screen s;
        s.open(0.0);
        CHECK(s.tick(0.0, 64.0).cue.empty());
        CHECK(s.tick(1.0, 57.9).cue == ipd_screen::kCueFail && s.view().failure == ipd_screen::Failure::DialEnd);
    }
    // 69.6 measures (the 2026-12-13 dial recording read right up to 69.7); above 70 doesn't
    {
        ipd_screen::Screen s;
        steadyAt(s, 63.3, 69.6, 15.0, rng);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().target == 64 && !s.view().fromBefore);
    }
    ipd_screen::Screen wide;
    steadyAt(wide, 63.3, 70.2, 1.0, rng);
    CHECK(wide.view().failure == ipd_screen::Failure::DialEnd);
    // A result stays one when the dial is turned to an end afterwards (it follows it: "set it to 61, now 57.8")
    ipd_screen::Screen s;
    steadyAt(s, 60.0, 64.0, 12.0, rng);
    CHECK(s.view().phase == ipd_screen::Phase::Result);
    s.tick(13.0, 57.8);
    CHECK(s.view().phase == ipd_screen::Phase::Result);
}

void withoutTheSettingItSaysSoAtOnce() {
    std::mt19937 rng(23);
    // SteamVR not saying the setting: couldn't measure after kNoSettingSec, why in both languages, the dial not blamed
    {
        ipd_screen::Screen s;
        const Run run = steadyAt(s, 63.0, NAN, 12.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail && run.resultAt < 0);
        CHECK(std::fabs(run.failedAt - ipd_screen::kNoSettingSec) < 0.05);
        CHECK(s.view().failure == ipd_screen::Failure::NoSetting && s.results().empty());
        for (const Language language : {Language::Ja, Language::En}) {
            const UiText& t = uiText(language);
            CHECK(ipd_screen::failureText(t, s.view()) == t.ipdFailNoSetting);
            CHECK(ipd_screen::caption(t, s.view()) == t.ipdFailedCaption && ipd_screen::dialHint(t, s.view()).empty());
        }
        CHECK(ipd_screen::logLine(s.view()) == "couldn't measure: SteamVR doesn't say the IPD setting");
        // Said again: measures as usual
        steadyAt(s, 63.0, 64.0, 12.0, rng, 20.0);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.results().size() == 1);
        // With a result from before: that, and that it couldn't measure this time
        const Run again = steadyAt(s, 63.0, NAN, 12.0, rng, 40.0);
        CHECK(std::fabs(again.resultAt - 40.0 - ipd_screen::kNoSettingSec) < 0.05 && again.failedAt < 0);
        CHECK(s.view().fromBefore && s.view().failure == ipd_screen::Failure::NoSetting && s.results().size() == 1);
        CHECK(ipd_screen::basisLine(uiText(Language::En), s.view()) == uiText(Language::En).ipdFailedBefore);
    }
    // Missing for less than that, over and over: measured
    {
        ipd_screen::Screen s;
        std::normal_distribution<double> n(0.0, 0.3);
        s.open(0.0);
        for (long i = 0; i < 12 * 60; ++i) {
            const double t = i / kRate;
            s.framesSeen(t);
            for (int eye = 0; eye < 2; ++eye) s.add(eye, t, {kEyes[eye].x + n(rng), kEyes[eye].y + n(rng), 7.0 + n(rng)});
            s.tick(t, std::fmod(t, 2.0) < 0.8 ? NAN : 63.9);
        }
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().target == 61);
    }
}

void tooFarFromTheEstimateAsksForTheMiddle() {
    std::mt19937 rng(16);
    // About 61 at 69.6 (8.6 mm apart, more than was measured right): couldn't measure, the middle first, no number
    {
        ipd_screen::Screen s;
        const Run run = steadyAt(s, 60.3, 69.6, 15.0, rng);
        CHECK(run.cues == ipd_screen::kCueFail && run.resultAt < 0 && run.failedAt > 9.0 && run.failedAt < 10.0);
        CHECK(s.view().failure == ipd_screen::Failure::FarOff && s.view().target == 0);
        CHECK(ipd_screen::logLine(s.view()).find("couldn't measure: the dial too far from the estimate: estimate 61.") == 0);
        CHECK(ipd_screen::dialHint(uiText(Language::Ja), s.view()).find("64") != std::string::npos);
    }
    // 5.5 mm apart (within what was measured right): advised
    {
        ipd_screen::Screen s;
        steadyAt(s, 59.8, 66.0, 15.0, rng);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().target == 61);
    }
    // 7 mm apart but the dial already near the middle: advised (the middle is where it would be asked to go)
    {
        ipd_screen::Screen s;
        steadyAt(s, 57.8, 65.5, 15.0, rng);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().target == 58);
    }
}

void theDevelopersChecksGatherAtTheEnds() {
    std::mt19937 rng(15);
    std::normal_distribution<double> n(0.0, 0.3);
    const auto run = [&](ipd_screen::Screen& s, double apart, double setting, double t1, bool withPupils) {
        Run r;
        s.open(0.0, true);
        for (long i = 0; i < std::lround(t1 * kRate); ++i) {
            const double t = static_cast<double>(i) / kRate;
            s.framesSeen(t);
            if (withPupils) {
                ipd::Detail d;
                d.irisPx = 60.0;
                d.distanceMm = 26.0;
                s.add(0, t, {-apart / 2 + n(rng), -1.0, 7.0}, d);
                s.add(1, t, {apart / 2 + n(rng), -1.0, 7.0}, d);
            }
            const ipd_screen::Tick tick = s.tick(t, setting);
            if (!tick.cue.empty()) r.cues += (r.cues.empty() ? "" : " ") + tick.cue;
            if (tick.changed && s.view().phase == ipd_screen::Phase::Failed) r.failedAt = t;
        }
        return r;
    };
    // Past the narrow end it measures for the log: still "couldn't measure" on the page, the estimate in the log
    {
        ipd_screen::Screen s;
        const Run r = run(s, 47.5, 57.8, 15.0, true);
        CHECK(r.cues == ipd_screen::kCueFail && r.failedAt > 9.0 && r.failedAt < 10.0);
        CHECK(s.view().failure == ipd_screen::Failure::DialEnd && s.view().target == 0 && std::isnan(s.view().estimateMm));
        const std::string line = ipd_screen::logLine(s.view());
        CHECK(line.find("couldn't measure: the dial near its end: gathered anyway (the developer's checks): estimate 48.") == 0);
        CHECK(line.find("set 57.8 mm") != std::string::npos && line.find("at iris 60.0 px") != std::string::npos);
        CHECK(!ipd_screen::dialHint(uiText(Language::Ja), s.view()).empty());
    }
    // A steady 63 at 57.8: not advised either (no number on the page)
    {
        ipd_screen::Screen s;
        run(s, 62.3, 57.8, 15.0, true);
        CHECK(s.view().failure == ipd_screen::Failure::DialEnd && s.view().phase == ipd_screen::Phase::Failed);
    }
    // Too few at 57.8: at the time-out, the dial's end, why in the log
    {
        ipd_screen::Screen s;
        const Run r = run(s, 62.0, 57.8, 30.0, false);
        CHECK(r.failedAt >= ipd_screen::kTimeoutSec - 0.1 && s.view().failure == ipd_screen::Failure::DialEnd);
        CHECK(ipd_screen::logLine(s.view()).find("the dial near its end: too few frames with a pupil and an iris (gathered "
                                                 "anyway): last estimate") != std::string::npos);
    }
    // With a result from before: at the narrow end that at once; at the wide end gathered for the log, then that
    {
        ipd_screen::Screen s;
        steadyAt(s, 63.0, 64.0, 12.0, rng, -100.0);
        run(s, 62.3, 57.8, 15.0, true);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().fromBefore && s.view().numbers.empty());
        run(s, 62.3, 70.2, 15.0, true);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().fromBefore && s.results().size() == 1);
        const std::string line = ipd_screen::logLine(s.view());
        CHECK(line.find("couldn't measure this time: the dial near its end: gathered anyway (the developer's checks): "
                        "estimate 63.") != std::string::npos);
        CHECK(line.find("at iris 60.0 px") != std::string::npos);
    }
    // In range it is the usual result
    {
        ipd_screen::Screen s;
        run(s, 62.3, 64.0, 15.0, true);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().target == 63);
    }
    // Without the developer's checks: at once, as before
    {
        ipd_screen::Screen s;
        s.open(0.0);
        s.framesSeen(0.0);
        CHECK(s.tick(0.0, 57.8).cue == ipd_screen::kCueFail && s.view().failure == ipd_screen::Failure::DialEnd);
    }
}

void theLogHasEachEyesNumbers() {
    std::mt19937 rng(14);
    ipd_screen::Screen s;
    s.open(0.0);
    std::normal_distribution<double> n(0.0, 0.3);
    for (long i = 0; i < 12 * 60; ++i) {
        const double t = i / kRate;
        s.framesSeen(t);
        ipd::Detail d;
        d.irisPx = 50.0;
        d.distanceMm = 31.6;
        d.cameraX = i % 2 ? -13.0 : 13.0;
        d.px = 180;
        d.py = 200;
        s.add(0, t, {-30.0 + n(rng), -1.0, 7.0}, d);
        s.add(1, t, {30.0 + n(rng), -1.0, 7.0}, d);
        s.tick(t, 63.9);
    }
    CHECK(s.view().phase == ipd_screen::Phase::Result);
    const std::string line = ipd_screen::logLine(s.view());
    CHECK(line.find("; L x -30.0 (camera ") != std::string::npos && line.find("31.6 mm at iris 50.0 px") != std::string::npos);
    CHECK(line.find(") R x 30.0") != std::string::npos);
}

/**
 * Frames whose iris radius reads far from eyecam's running one (ipd::Why::IrisOff), ticked from 0 to 27 s or until it
 * stops measuring.
 * @param s the screen (opened at 0)
 * @param setting the dial's setting
 * @return when it failed (-1: never)
 */
double irisOffFrames(ipd_screen::Screen& s, double setting) {
    std::mt19937 rng(15);
    std::normal_distribution<double> n(0.0, 0.3);
    for (long i = 0; i < 27 * 60; ++i) {
        const double t = i / kRate;
        s.framesSeen(t);
        ipd::Detail d;
        d.irisPx = 50.0;
        d.radiusPx = 70.0;
        s.add(0, t, {-30.0 + n(rng), -1.0, 7.0}, d);
        s.add(1, t, {30.0 + n(rng), -1.0, 7.0}, d);
        if (s.tick(t, setting).changed && s.view().phase == ipd_screen::Phase::Failed) return t;
    }
    return -1.0;
}

void aRunningRadiusFarFromEveryFrameIsLogged() {
    // eyecam's running radius far from every frame's iris radius (ipd::Why::IrisOff), the dial near the middle: no
    // estimate, "couldn't measure" at kTimeoutSec, and the log line still has each eye's iris radius against the running
    // one (no frame used)
    ipd_screen::Screen s;
    s.open(0.0);
    const double failedAt = irisOffFrames(s, 63.9);
    CHECK(std::fabs(failedAt - ipd_screen::kTimeoutSec) < 0.05);
    CHECK(s.view().phase == ipd_screen::Phase::Failed && s.view().failure == ipd_screen::Failure::Unsteady);
    CHECK(s.last().why == ipd::Why::IrisOff && s.last().frames[0] == 0 && s.last().seen[0] >= 470);
    const std::string line = ipd_screen::logLine(s.view());
    CHECK(line.find("frames 0/0") != std::string::npos && line.find("at iris 50.0 px (running 70.0) in 0 of 4") != std::string::npos);
}

void irisRadiiOffWithTheDialAwayStopEarly() {
    // The same with the dial away from the middle (the wide side, past kMiddleSlackMm): once the usual time is
    // past and the radii have read wrong for kAwaySec, it stops at once and asks for the middle first
    ipd_screen::Screen s;
    s.open(0.0);
    const double failedAt = irisOffFrames(s, 66.5);
    CHECK(failedAt >= ipd_screen::kSkipSec + ipd_screen::kWindowSec - 0.01 && failedAt < ipd_screen::kSkipSec + ipd_screen::kWindowSec + 0.05);
    CHECK(s.view().failure == ipd_screen::Failure::DialAway && s.last().why == ipd::Why::IrisOff);
    const UiText& en = uiText(Language::En);
    CHECK(ipd_screen::caption(en, s.view()) == "Couldn't measure it. Set the dial to the middle and measure again");
    CHECK(ipd_screen::failureText(en, s.view()) == en.ipdFailFarOff);
    CHECK(ipd_screen::dialHint(en, s.view()) == "Set the dial to the middle (about 64 mm), then measure again");
    CHECK(ipd_screen::logLine(s.view()).find("couldn't measure: the iris radii read wrong with the dial away from the middle") == 0);
    // Just inside kMiddleSlackMm on the wide side: no early stop
    ipd_screen::Screen near;
    near.open(0.0);
    CHECK(std::fabs(irisOffFrames(near, ipd_screen::kDialMiddleMm + ipd_screen::kMiddleSlackMm - 0.1) - ipd_screen::kTimeoutSec) < 0.05);
    CHECK(near.view().failure == ipd_screen::Failure::Unsteady);
}

void theAnswerIsTheWearsAverage() {
    std::mt19937 rng(18);
    const UiText& en = uiText(Language::En);
    ipd_screen::Screen s;
    // Three measurements in one wear, each off by a little of its own (about 65.2, 66.8 and 66.3)
    const double near = ipd::nearCorrectionMm(64.0, ipd_screen::kDotDistanceM);
    const double apart[3] = {64.5, 66.05, 65.55};
    double sum = 0.0;
    for (int i = 0; i < 3; ++i) {
        const Run run = steadyAt(s, apart[i], 64.0 + 2.0 * i, 12.0, rng, 100.0 * i);
        CHECK(run.resultAt >= 100.0 * i + ipd_screen::kSkipSec + ipd_screen::kSpanSec - 0.01);
        sum += apart[i] + near;
        const ipd_screen::View& v = s.view();
        CHECK(v.phase == ipd_screen::Phase::Result && !v.fromBefore && v.results.size() == static_cast<size_t>(i + 1));
        CHECK(std::fabs(v.results.back() - (apart[i] + near)) < 0.1);
        CHECK(std::fabs(v.estimateMm - sum / (i + 1)) < 0.1);
        CHECK(v.target == ipd::targetMm(v.estimateMm) && v.frames[0] > 300);
    }
    CHECK(s.results().size() == 3 && ipd_screen::basisLine(en, s.view()) == "Average of 3 measurements since you put the headset on");
    CHECK(ipd_screen::basisLine(uiText(Language::Ja), s.view()) == "かぶってから測った 3 回の平均");
    // The advice is the average's: 66 (66.1), said so though this one alone read 66.3 at 68.0
    const std::string line = ipd_screen::logLine(s.view());
    CHECK(line.find("set it to 66 (advised; average 66.1 mm of 3 [65.2 66.8 66.3], set 68.0 mm; this one 66.3 mm, frames ") == 0);
    // Closing and opening again keeps them
    s.close();
    s.tick(400.0, 64.0);
    CHECK(s.results().size() == 3);
}

void theNarrowSideShowsTheAverageAtOnce() {
    std::mt19937 rng(19);
    const UiText& en = uiText(Language::En);
    // No result since the headset was put on: couldn't measure at once, the middle first
    ipd_screen::Screen s;
    Run run = steadyAt(s, 61.3, 62.0, 3.0, rng);
    CHECK(run.cues == ipd_screen::kCueFail && run.failedAt == 0.0 && run.resultAt < 0 && run.dotTicks == 0);
    CHECK(s.view().failure == ipd_screen::Failure::MiddleFirst);
    CHECK(ipd_screen::failureText(en, s.view()) == en.ipdFailMiddleFirst);
    CHECK(ipd_screen::caption(en, s.view()) == en.ipdFailedDialCaption);
    CHECK(ipd_screen::dialHint(en, s.view()) == "Set the dial to the middle (about 64 mm), then measure again");
    CHECK(ipd_screen::logLine(s.view()).find("couldn't measure: the dial narrower than the middle, not measured at the "
                                             "middle or wider first: set 62.0 mm, no result at the middle or wider "
                                             "since the headset was put on") == 0);
    // One at the middle's edge (it measures there), then on the narrow side: that value at the first tick, no dot, the
    // frames (reading far narrower there) not used, nothing added
    steadyAt(s, 61.3, 63.5, 12.0, rng, 10.0);
    CHECK(s.view().phase == ipd_screen::Phase::Result && s.results().size() == 1);
    const double first = s.view().estimateMm;
    run = steadyAt(s, 57.0, 60.0, 12.0, rng, 30.0);
    CHECK(run.resultAt == 30.0 && run.dotTicks == 0 && run.cues == "ipd_62");
    CHECK(s.view().estimateMm == first && s.view().target == 62 && s.results().size() == 1);
    CHECK(s.view().fromBefore && s.view().failure == ipd_screen::Failure::None);
    CHECK(ipd_screen::basisLine(en, s.view()) == "Measured earlier");
    CHECK(ipd_screen::basisLine(uiText(Language::Ja), s.view()) == "さっき測った値だよ");
    CHECK(ipd_screen::logLine(s.view()).find("set it to 62 (advised; average 62.0 mm of 1 [62.0], set 60.0 mm; not measured: "
                                             "the dial narrower than the middle)") == 0);
    CHECK(ipd_screen::logLine(s.view()).find("; L x") == std::string::npos);
    // The dial turned to it: "that's it" once, as after any result
    CHECK(s.tick(50.0, 61.9).cue == ipd::kCueMatched && s.view().matched);
    // Two results: their average, and how many; already there it is fine as set; past the narrow end and further from
    // the value than kFarOffMm too
    steadyAt(s, 62.3, 64.0, 12.0, rng, 60.0);
    const double both = s.view().estimateMm;
    CHECK(s.results().size() == 2 && std::fabs(both - 0.5 * (s.results()[0] + s.results()[1])) < 1e-9);
    run = steadyAt(s, 62.3, 62.0, 1.0, rng, 80.0);
    CHECK(run.resultAt == 80.0 && run.cues == ipd::kCueOk && s.view().estimateMm == both);
    CHECK(ipd_screen::basisLine(en, s.view()) == "Measured earlier (average of 2)");
    CHECK(ipd_screen::basisLine(uiText(Language::Ja), s.view()) == "さっき測った値だよ（2 回の平均）");
    run = steadyAt(s, 62.3, 57.8, 1.0, rng, 90.0);
    CHECK(run.resultAt == 90.0 && s.view().fromBefore && s.view().target == ipd::targetMm(both));
    ipd_screen::Screen far;
    steadyAt(far, 66.5, 64.0, 12.0, rng);
    run = steadyAt(far, 66.5, 58.2, 1.0, rng, 20.0);
    CHECK(run.resultAt == 20.0 && run.cues == "ipd_67" && far.view().estimateMm - 58.2 > ipd_screen::kFarOffMm);
    // Turned to the narrow side while measuring: the same from there
    s.open(100.0);
    CHECK(s.tick(100.0, 64.0).showDot);
    const ipd_screen::Tick tick = s.tick(104.0, 63.0);
    CHECK(!tick.showDot && tick.changed && s.view().phase == ipd_screen::Phase::Result && s.view().fromBefore);
    CHECK(s.results().size() == 2);
}

void couldNotMeasureThisTimeShowsTheAverage() {
    // At the middle or wider, every way of not measuring: with results from before their average, unchanged, and that
    // it couldn't measure this time (why in the log only)
    const auto expectBefore = [](ipd_screen::Screen& s, const Run& run, ipd_screen::Failure why, const char* logged) {
        const ipd_screen::View& v = s.view();
        CHECK(run.failedAt < 0 && run.resultAt >= 0 && v.phase == ipd_screen::Phase::Result);
        CHECK(run.cues.find(ipd_screen::kCueFail) == std::string::npos && !run.cues.empty());
        CHECK(v.fromBefore && v.failure == why && v.target == 64 && s.results().size() == 2);
        CHECK(std::fabs(v.estimateMm - 0.5 * (s.results()[0] + s.results()[1])) < 1e-9);
        CHECK(ipd_screen::basisLine(uiText(Language::En), v) ==
              "Couldn't measure this time, so this is from earlier (average of 2)");
        CHECK(ipd_screen::dialHint(uiText(Language::En), v).empty());
        const std::string line = ipd_screen::logLine(v);
        CHECK(line.find("couldn't measure this time: ") != std::string::npos && line.find(logged) != std::string::npos);
    };
    const auto measured = [](std::mt19937& rng) {
        ipd_screen::Screen s;
        steadyAt(s, 63.0, 64.0, 12.0, rng, -200.0);
        steadyAt(s, 63.6, 64.0, 12.0, rng, -100.0);
        CHECK(s.results().size() == 2);
        return s;
    };
    std::mt19937 rng(20);
    {
        ipd_screen::Screen s = measured(rng);
        const Run run = steadyAt(s, 63.0, 64.0, 30.0, rng, 0.0, 2.5);  // all over the place
        CHECK(std::fabs(run.resultAt - ipd_screen::kTimeoutSec) < 0.05);
        expectBefore(s, run, ipd_screen::Failure::Unsteady, "never steady: last estimate ");
        // The next good one is added as usual
        steadyAt(s, 63.3, 64.0, 12.0, rng, 100.0);
        CHECK(s.results().size() == 3 && !s.view().fromBefore && s.view().failure == ipd_screen::Failure::None);
    }
    {
        ipd_screen::Screen s = measured(rng);
        s.open(0.0);
        expectBefore(s, ticks(s, 0.0, 30.0, 64.0, true, false, 0.0, rng), ipd_screen::Failure::TooFew, "too few frames");
    }
    {
        ipd_screen::Screen s = measured(rng);
        s.open(0.0);
        expectBefore(s, ticks(s, 0.0, 5.0, 64.0, false, false, 0.0, rng), ipd_screen::Failure::NoCameras,
                     "no frames from the eye cameras");
    }
    {
        ipd_screen::Screen s = measured(rng);
        expectBefore(s, steadyAt(s, 60.3, 69.6, 15.0, rng), ipd_screen::Failure::FarOff, "estimate 61.");
    }
    {
        ipd_screen::Screen s = measured(rng);
        expectBefore(s, steadyAt(s, 47.5, 64.0, 15.0, rng), ipd_screen::Failure::OddValue, "estimate 48.");
    }
    {
        ipd_screen::Screen s = measured(rng);
        expectBefore(s, steadyAt(s, 71.3, 66.0, 15.0, rng), ipd_screen::Failure::OutOfRange, "estimate 7");
    }
    {
        // (past the wide end: at once)
        ipd_screen::Screen s = measured(rng);
        const Run run = steadyAt(s, 63.0, 70.2, 1.0, rng);
        CHECK(run.resultAt == 0.0 && run.dotTicks == 0);
        expectBefore(s, run, ipd_screen::Failure::DialEnd, "set 70.2 mm");
    }
    {
        // (the iris radii read wrong with the dial away from the middle)
        ipd_screen::Screen s = measured(rng);
        s.open(0.0);
        CHECK(irisOffFrames(s, 66.5) < 0 && s.view().phase == ipd_screen::Phase::Result);
        CHECK(s.view().failure == ipd_screen::Failure::DialAway && s.view().fromBefore && s.results().size() == 2);
        CHECK(ipd_screen::logLine(s.view()).find("at iris 50.0 px (running 70.0)") != std::string::npos);
    }
}

void takenOffTheResultsAreForgotten() {
    std::mt19937 rng(21);
    ipd_screen::Screen s;
    steadyAt(s, 63.0, 64.0, 12.0, rng);
    steadyAt(s, 63.6, 64.0, 12.0, rng, 20.0);
    CHECK(s.results().size() == 2);
    // A loss shorter than kForgetSec (a blink, the tracker's hiccup) isn't; two short ones aren't either
    s.worn(110.0, false);
    s.worn(110.0 + ipd_screen::kForgetSec - 1.0, false);
    s.worn(110.0 + ipd_screen::kForgetSec - 0.5, true);
    s.worn(112.0 + ipd_screen::kForgetSec, false);
    CHECK(s.results().size() == 2);
    s.worn(113.0 + ipd_screen::kForgetSec, true);
    // Worn the whole time there is no time limit: an hour later on the narrow side
    for (int t = 118; t <= 3600; ++t) s.worn(t, true);
    steadyAt(s, 63.0, 62.0, 1.0, rng, 3601.0);
    CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().fromBefore && s.view().results.size() == 2);
    // Lost for kForgetSec: gone (the value stays on the page until the eyes are back: aResultClosesWhenPutOnAgain)
    s.worn(3700.0, false);
    s.worn(3700.0 + ipd_screen::kForgetSec, false);
    CHECK(s.results().empty() && s.view().phase == ipd_screen::Phase::Result);
    // Put on again: the narrow side asks for the middle first, a failure at the middle is one, and the average starts
    // from the next result
    s.worn(3709.0, true);
    steadyAt(s, 61.3, 62.0, 3.0, rng, 3710.0);
    CHECK(s.view().phase == ipd_screen::Phase::Failed && s.view().failure == ipd_screen::Failure::MiddleFirst);
    steadyAt(s, 47.5, 64.0, 12.0, rng, 3720.0);
    CHECK(s.view().phase == ipd_screen::Phase::Failed && s.view().failure == ipd_screen::Failure::OddValue);
    steadyAt(s, 60.0, 64.0, 12.0, rng, 3740.0);
    CHECK(s.view().results.size() == 1 && s.view().target == 61 && !s.view().fromBefore);
}

/**
 * One stretch of the panel's loop while the headset is worn: the pupils this far apart, the eyes tracked, each clock its
 * own (the panel's stops while the Frame sleeps, the boot clock doesn't).
 * @param s the screen
 * @param apartMm the pupils apart (mm)
 * @param setting the dial's setting
 * @param t0 the panel's clock at its start
 * @param seconds how long
 * @param asleep how far the boot clock is ahead of the panel's (s): the time since the boot asleep
 * @param rng noise
 * @return when the phase became Result (-1: never)
 */
double wornFor(ipd_screen::Screen& s, double apartMm, double setting, double t0, double seconds, double asleep,
               std::mt19937& rng) {
    std::normal_distribution<double> n(0.0, 0.3);
    double resultAt = -1.0;
    const long count = std::lround(seconds * kRate);
    for (long i = 0; i < count; ++i) {
        const double t = t0 + static_cast<double>(i) / kRate;
        s.worn(t + asleep, true);
        s.framesSeen(t);
        s.add(0, t, {-apartMm / 2 + n(rng), -1.0 + n(rng), 7.0 + n(rng)});
        s.add(1, t, {apartMm / 2 + n(rng), -1.0 + n(rng), 7.0 + n(rng)});
        if (s.tick(t, setting).changed && s.view().phase == ipd_screen::Phase::Result) resultAt = t;
    }
    return resultAt;
}

void aSleepCountsAsTakenOff() {
    std::mt19937 rng(24);
    const double usual = ipd_screen::kSkipSec + ipd_screen::kSpanSec;
    const UiText& en = uiText(Language::En);
    const double nap = 600.0;
    // Tracked right before the sleep and right after it (never seen lost), the page closed: forgotten, so the narrow side
    // asks for the middle first
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 63.0, 64.0, 10.0, 12.0, 0.0, rng);
        CHECK(s.results().size() == 1);
        s.close();
        s.worn(22.0, true);
        s.worn(22.1 + nap, true);
        CHECK(s.results().empty());
        s.open(22.2);
        s.tick(22.2, 62.0);
        CHECK(s.view().phase == ipd_screen::Phase::Failed && s.view().failure == ipd_screen::Failure::MiddleFirst);
    }
    // Put to sleep with the eyes already lost, and still lost at the first looks after it: forgotten too
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 63.0, 64.0, 10.0, 12.0, 0.0, rng);
        s.worn(23.0, false);
        CHECK(s.results().size() == 1);
        s.worn(23.1 + nap, false);
        CHECK(s.results().empty());
    }
    // A break of 4 s (short of kForgetSec), asleep or not: kept, and the result on the page stays this wear's
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 63.0, 64.0, 10.0, 12.0, 0.0, rng);
        wornFor(s, 63.0, 64.0, 22.0, 1.0, 4.0, rng);
        CHECK(s.results().size() == 1 && s.view().phase == ipd_screen::Phase::Result && !s.view().fromBefore);
    }
    // Asleep while measuring: one of the results before and this one's frames of before are gone, and it starts over; the
    // result is the one of who wears it now alone
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 66.0, 64.0, 10.0, 12.0, 0.0, rng);
        CHECK(s.results().size() == 1);
        s.open(30.0);
        CHECK(wornFor(s, 66.0, 64.0, 30.0, 9.0, 0.0, rng) < 0 && s.measuring());
        const double at = wornFor(s, 61.0, 64.0, 39.0, 12.0, nap, rng);
        CHECK(std::fabs(at - (39.0 + usual)) < 0.1);
        CHECK(s.results().size() == 1 && std::fabs(s.view().estimateMm - 61.75) < 0.2 && !s.view().fromBefore);
        // (a break of 4 s in it doesn't start it over)
        s.open(60.0);
        wornFor(s, 61.0, 64.0, 60.0, 5.0, nap, rng);
        CHECK(std::fabs(wornFor(s, 61.0, 64.0, 65.0, 7.0, nap + 4.0, rng) - (60.0 + usual)) < 0.1);
    }
    // Asleep with a result on the page: forgotten, and it closes; the next one is alone again
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 66.0, 64.0, 10.0, 12.0, 0.0, rng);
        CHECK(s.tick(22.0, 64.0).showCaption && ipd_screen::basisLine(en, s.view()).empty());
        s.worn(22.1 + nap, true);
        const ipd_screen::Tick tick = s.tick(22.1, 64.0);
        CHECK(tick.hide && !tick.showCaption && !tick.showDot && tick.cue.empty());
        CHECK(s.results().empty() && !s.active());
        s.open(30.0);
        wornFor(s, 61.0, 64.0, 30.0, 12.0, nap, rng);
        CHECK(s.results().size() == 1 && s.view().target == 62 && !s.view().fromBefore);
    }
    // The two clocks are never compared: with the boot clock far ahead of the panel's (or behind it) everything goes as
    // without it, the time left, the time-out and the line's end too
    for (const double ahead : {0.0, 1e6, -1e6}) {
        std::mt19937 same(25);
        ipd_screen::Screen s;
        s.open(1000.0);
        const double at = wornFor(s, 63.0, 64.0, 1000.0, 12.0, ahead, same);
        CHECK(std::fabs(at - (1000.0 + usual)) < 0.1 && s.results().size() == 1);
        CHECK(s.tick(at + ipd_screen::kCaptionHoldSec - 0.1, 64.0).showCaption);
        CHECK(!s.tick(at + ipd_screen::kCaptionHoldSec + 0.1, 64.0).showCaption);
        s.open(1100.0);
        s.worn(1100.0 + ahead, true);
        CHECK(s.results().empty());  // (88 s without a look)
        s.tick(1100.0, 64.0);
        s.worn(1104.0 + ahead, true);
        s.framesSeen(1104.0);
        s.tick(1104.0, 64.0);
        CHECK(s.measuring() && s.view().secondsLeft == 6);
        s.worn(1107.0 + ahead, true);
        s.tick(1107.0, 64.0);
        CHECK(s.view().failure == ipd_screen::Failure::NoCameras);
    }
}

void aResultClosesWhenPutOnAgain() {
    std::mt19937 rng(26);
    const double off = ipd_screen::kForgetSec + 1.0;
    // Its own result, from before at once on the narrow side, and from before as it couldn't measure this time: taken
    // off and put on again, it closes as with "Close"
    for (const int kind : {0, 1, 2}) {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 66.0, 64.0, 10.0, 12.0, 0.0, rng);
        double t = 22.0;
        if (kind == 1) {
            s.open(t);
            wornFor(s, 66.0, 62.0, t, 1.0, 0.0, rng);
            t += 1.0;
        } else if (kind == 2) {
            s.open(t);
            wornFor(s, 66.0, NAN, t, 2.0, 0.0, rng);
            t += 2.0;
        }
        const ipd_screen::View& v = s.view();
        CHECK(v.phase == ipd_screen::Phase::Result && v.target == 67 && v.fromBefore == (kind > 0));
        CHECK((v.failure == ipd_screen::Failure::None) == (kind < 2));
        // While it is off the page stays (nobody is there to read it)
        for (double a = 0.0; a < off; a += 0.25) {
            s.worn(t + a, false);
            CHECK(!s.tick(t + a, 64.0).hide && s.active());
        }
        CHECK(s.results().empty());
        s.worn(t + off, true);
        const ipd_screen::Tick tick = s.tick(t + off, 64.0);
        CHECK(tick.hide && !tick.showCaption && !tick.showDot && !tick.changed && tick.cue.empty());
        CHECK(!s.active() && v.target == 0 && std::isnan(v.estimateMm) && v.results.empty());
        CHECK(ipd_screen::caption(uiText(Language::En), v).empty());
        // The dial turned to what was said then: no line, no "that's it"
        const ipd_screen::Tick turned = s.tick(t + off + 1.0, 67.0);
        CHECK(!turned.hide && !turned.showCaption && turned.cue.empty() && !v.matched);
        // Opened again on the narrow side there is nothing from before
        s.open(t + off + 2.0);
        s.tick(t + off + 2.0, 62.0);
        CHECK(v.phase == ipd_screen::Phase::Failed && v.failure == ipd_screen::Failure::MiddleFirst);
    }
    // Back sooner than kForgetSec: the result as it was, the dial followed, "that's it" said
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 66.0, 64.0, 10.0, 12.0, 0.0, rng);
        s.worn(22.0, false);
        s.worn(22.0 + ipd_screen::kForgetSec - 1.0, true);
        CHECK(!s.tick(27.0, 64.0).hide && s.view().phase == ipd_screen::Phase::Result && s.results().size() == 1);
        CHECK(s.tick(28.0, 67.0).cue == ipd::kCueMatched);
    }
    // A failure without a value stays
    {
        ipd_screen::Screen s;
        s.worn(10.0, true);
        s.open(10.0);
        s.tick(10.0, 62.0);
        s.worn(11.0 + off, true);
        CHECK(!s.tick(11.0 + off, 62.0).hide && s.view().phase == ipd_screen::Phase::Failed);
        CHECK(s.view().failure == ipd_screen::Failure::MiddleFirst);
    }
}

/**
 * A made-up eye camera without distortion, looking straight back (+z) at its eye from below and in front of it.
 * @param eye 0 left, 1 right
 * @return it
 */
ipd::Camera madeUpCamera(int eye) {
    ipd::Camera c;
    c.fx = c.fy = 270.0;
    c.cx = c.cy = 200.0;
    c.axes[0] = {1.0, 0.0, 0.0};
    c.axes[1] = {0.0, 1.0, 0.0};
    c.axes[2] = {0.0, 0.0, 1.0};
    const double side = eye == 0 ? -1.0 : 1.0;
    c.posLo = {side * 12.0, -14.0, -15.0};
    c.posHi = {side * 17.0, -14.0, -15.0};
    return c;
}

void theCamerasFramesArePlacedFromTheirIrises() {
    // The pictures of two pupils with the dial at two settings: the same IPD; frames without an iris are left out
    std::mt19937 rng(22);
    std::normal_distribution<double> n(0.0, 0.3);
    const ipd::Vec3 eyes[2] = {{-31.0, -1.0, 7.0}, {32.0, -2.0, 9.0}};
    const double truth = 63.0 + ipd::nearCorrectionMm(63.0, ipd_screen::kDotDistanceM);
    for (const double setting : {64.0, 68.0}) {
        for (const bool iris : {true, false}) {
            ipd_screen::Screen s;
            s.open(0.0);
            for (long i = 0; i < 27 * 60 && s.measuring(); ++i) {
                const double t = i / kRate;
                s.framesSeen(t);
                for (int eye = 0; eye < 2; ++eye) {
                    const ipd::Camera c = madeUpCamera(eye);
                    const ipd::Vec3 o = ipd::cameraPosition(c, setting);
                    const ipd::Vec3 d {eyes[eye].x - o.x, eyes[eye].y - o.y, eyes[eye].z - o.z};
                    const double radius = c.fx * ipd::kIrisRadiusMm / std::sqrt(d.x * d.x + d.y * d.y + d.z * d.z);
                    s.addSeen(eye, t, c, c.fx * d.x / d.z + c.cx + n(rng), c.fy * d.y / d.z + c.cy + n(rng), false,
                              iris ? radius : NAN, setting, radius);
                }
                s.tick(t, setting);
            }
            CHECK(s.view().phase == (iris ? ipd_screen::Phase::Result : ipd_screen::Phase::Failed));
            if (iris) CHECK(std::fabs(s.view().estimateMm - truth) < 0.1);
            if (!iris) CHECK(s.view().failure == ipd_screen::Failure::TooFew);
        }
    }
}

void pastTheUsualTimeItSaysItIsStillMeasuring() {
    // Pupils all over the place: the usual time runs down, then "still measuring" with the time left until kTimeoutSec
    std::mt19937 rng(16);
    ipd_screen::Screen s;
    s.open(0.0);
    const UiText& en = uiText(Language::En);
    ticks(s, 0.0, 9.5, 63.9, true, true, 4.0, rng);
    CHECK(!s.view().overtime && s.view().secondsLeft == 1 && ipd_screen::caption(en, s.view()) == en.ipdLookDot);
    ticks(s, 9.5, 12.0, 63.9, true, true, 4.0, rng);
    const ipd_screen::View& v = s.view();
    CHECK(v.phase == ipd_screen::Phase::Measuring && v.overtime && v.secondsLeft == 14);
    CHECK(std::fabs(v.progress - (ipd_screen::kTimeoutSec - (12.0 - 1.0 / kRate)) / (ipd_screen::kTimeoutSec - 10.0)) < 0.01);
    CHECK(ipd_screen::caption(en, v) == "Keep looking at the dot a little longer");
    CHECK(ipd_screen::caption(uiText(Language::Ja), v) == "もう少し点を見ててね");
}

/**
 * A result's or a failure's line leaves the view kCaptionHoldSec after what it says last changed (the page stays
 * open): back as the dial turns, or with a new measurement's dot; closing takes it away at once.
 */
void aResultOrFailureLineLeavesTheView() {
    std::mt19937 rng(17);
    const double hold = ipd_screen::kCaptionHoldSec;
    // A failure: the line for kCaptionHoldSec, then gone (still Failed); measuring again brings the dot and its line
    {
        ipd_screen::Screen s;
        s.open(0.0);
        s.fail(ipd_screen::Failure::NoGeometry, "x");
        CHECK(s.tick(0.0, 63.9).showCaption && s.view().phase == ipd_screen::Phase::Failed);
        CHECK(s.tick(hold - 0.1, 63.9).showCaption);
        const ipd_screen::Tick gone = s.tick(hold + 0.1, 63.9);
        CHECK(!gone.showCaption && !gone.showDot && !gone.hide && s.active());
        CHECK(!s.tick(hold + 60.0, 63.9).showCaption && s.view().phase == ipd_screen::Phase::Failed);
        // (the panel's page still says why)
        CHECK(!ipd_screen::caption(uiText(Language::En), s.view()).empty());
        // ...the dial turned: the line back (its words may change with the setting), then gone again
        CHECK(s.tick(hold + 61.0, 62.0).showCaption);
        CHECK(!s.tick(2 * hold + 61.5, 62.0).showCaption);
        // (at the middle: on the narrow side with no result there it would fail at once, MiddleFirst)
        s.open(100.0);
        const ipd_screen::Tick again = s.tick(100.0, 63.9);
        CHECK(again.showDot && again.showCaption && s.measuring());
    }
    // A result: the same; the dial turned brings it back and it follows it (on the target: "fine"), then goes
    {
        ipd_screen::Screen s;
        s.open(0.0);
        const Run run = ticks(s, 0.0, 12.0, 63.9, true, true, 0.3, rng);
        CHECK(s.view().phase == ipd_screen::Phase::Result && run.resultAt > 0);
        CHECK(s.tick(run.resultAt + hold - 0.1, 63.9).showCaption);
        CHECK(!s.tick(run.resultAt + hold + 0.1, 63.9).showCaption);
        CHECK(s.tick(30.0, 62.4).showCaption);
        CHECK(s.tick(31.0, 61.2).showCaption && s.view().matched);
        CHECK(s.tick(31.0 + hold - 0.1, 61.2).showCaption);
        CHECK(!s.tick(31.0 + hold + 0.1, 61.2).showCaption);
        // (SteamVR's setting read the same again: still gone)
        CHECK(!s.tick(31.0 + hold + 5.0, 61.2).showCaption);
        // Closing: hidden at once
        s.close();
        const ipd_screen::Tick closed = s.tick(50.0, 61.2);
        CHECK(closed.hide && !closed.showCaption && !closed.showDot);
    }
    // While measuring the line never goes, however long (up to kTimeoutSec)
    {
        ipd_screen::Screen s;
        s.open(0.0);
        bool always = true;
        for (int i = 0; i < 20 * 60; ++i) {
            const double t = i / kRate;
            s.framesSeen(t);
            const ipd_screen::Tick tick = s.tick(t, 63.9);
            if (s.measuring() && !(tick.showCaption && tick.showDot)) always = false;
        }
        CHECK(always && s.measuring());
    }
}

}  // namespace

int main() {
    aSteadyLookSaysTheTargetOnce();
    alreadyRightSaysSo();
    unsteadyOrTooFewSaysItCouldNotMeasure();
    noFramesOrNoCalibrationFailAtOnce();
    measuringAgainAndClosing();
    theLinesInBothLanguages();
    neverKeptToTheDialsEnds();
    theDialsNarrowEndIsLeftOut();
    tooFarFromTheEstimateAsksForTheMiddle();
    theLogHasEachEyesNumbers();
    aRunningRadiusFarFromEveryFrameIsLogged();
    irisRadiiOffWithTheDialAwayStopEarly();
    theAnswerIsTheWearsAverage();
    theNarrowSideShowsTheAverageAtOnce();
    couldNotMeasureThisTimeShowsTheAverage();
    takenOffTheResultsAreForgotten();
    aSleepCountsAsTakenOff();
    aResultClosesWhenPutOnAgain();
    withoutTheSettingItSaysSoAtOnce();
    theCamerasFramesArePlacedFromTheirIrises();
    pastTheUsualTimeItSaysItIsStillMeasuring();
    theDevelopersChecksGatherAtTheEnds();
    aResultOrFailureLineLeavesTheView();
    if (gFailures > 0) {
        std::fprintf(stderr, "%d check(s) failed\n", gFailures);
        return 1;
    }
    std::printf("ipd-screen-test: all passed\n");
    return 0;
}

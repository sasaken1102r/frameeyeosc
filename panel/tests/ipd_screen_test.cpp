// Tests for "Measure IPD"'s screen (ipd_screen.cpp) on a made-up clock: waiting for the dial with it out of range (never
// a failure, without a time limit) and measuring by itself once it is there; the dot, the first seconds skipped, the IPD
// to set said once and the setting followed, "that's it" once; every way from one page to another ("Measure again",
// "Start over", "Back to the earlier result", the dial leaving the range); the average of the results since the headset
// was put on, forgotten when it is taken off (also across the Frame's sleep); couldn't measure (never steady, too few
// pupils, no frames, no calibration, no setting), the earlier result kept; its lines in both languages. Built with the
// panel as ipd-screen-test; exits non-zero on failure.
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

/** The panel's loop going on, page after page. */
struct Loop {
    ipd_screen::Screen s;
    double t = 100.0;            ///< the panel's clock
    double apartMm = 60.0;       ///< the pupils apart (an estimate about 0.75 mm more)
    double noise = 0.3;          ///< ...their noise (mm)
    bool pupils = true;          ///< the cameras see them
    bool frames = true;          ///< the cameras' frames come
    int worn = -1;               ///< the eyes tracked: 1 yes, 0 no, -1 nothing asked
    bool known = true;           ///< ...and something says so (frameeyeosc runs)
    std::string cues;            ///< what was said since the last look (take)
    std::string pages;           ///< the pages it went to since then, by themselves
    long dots = 0;               ///< the ticks with the dot since then
    double lastChange = -1.0;    ///< when the page last changed by itself
    std::mt19937 rng {31};

    /**
     * Go on for a while, the dial turned evenly.
     * @param seconds how long
     * @param from the setting at its start (mm)
     * @param to ...at its end
     */
    void go(double seconds, double from, double to) {
        std::normal_distribution<double> n(0.0, noise);
        const long count = std::lround(seconds * kRate);
        for (long i = 0; i < count; ++i, t += 1.0 / kRate) {
            const double setting = from + (to - from) * static_cast<double>(i) / static_cast<double>(count);
            if (worn >= 0) s.worn(t, worn == 1, known);
            if (frames) s.framesSeen(t);
            if (frames && pupils) {
                s.add(0, t, {-apartMm / 2 + n(rng), -1.0 + n(rng), 7.0 + n(rng)});
                s.add(1, t, {apartMm / 2 + n(rng), -1.0 + n(rng), 7.0 + n(rng)});
            }
            const ipd_screen::Tick tick = s.tick(t, setting);
            if (!tick.cue.empty()) cues += (cues.empty() ? "" : " ") + tick.cue;
            if (tick.showDot) ++dots;
            if (!tick.changed) continue;
            const char* names[] = {"closed", "prepare", "measuring", "result", "failed"};
            pages += (pages.empty() ? "" : " ") + std::string(names[static_cast<int>(s.view().phase)]);
            lastChange = t;
        }
    }

    /** Go on for a while, the dial left alone. */
    void hold(double seconds, double setting) { go(seconds, setting, setting); }

    /** "Measure IPD" / "Measure again" pressed. */
    void press() { s.open(t); }

    /** @return the pages since the last look, and none from here */
    std::string take() {
        std::string seen = pages;
        pages.clear();
        cues.clear();
        dots = 0;
        return seen;
    }

    /** @return the page now */
    ipd_screen::Phase page() const { return s.view().phase; }
};

void aNarrowDialIsPreparedNotFailed() {
    // From the button with the dial narrower than the middle: Prepare at once, no failure, no sound, no dot, however long
    const UiText& en = uiText(Language::En);
    const UiText& ja = uiText(Language::Ja);
    Loop l;
    l.press();
    l.hold(300.0, 60.0);
    CHECK(l.pages == "prepare" && l.lastChange == 100.0 && l.cues.empty() && l.dots == 0);
    const ipd_screen::View& v = l.s.view();
    CHECK(v.phase == ipd_screen::Phase::Prepare && v.failure == ipd_screen::Failure::None && !v.narrower && v.kept == 0);
    CHECK(ipd_screen::pageTitle(ja, v) == "ダイヤルを 64 mm まで広げてね");
    CHECK(ipd_screen::pageText(ja, v) == "64 mm になったら自動で始まるよ。合わせる幅の目安は、測ったあとに教えるね");
    CHECK(ipd_screen::caption(ja, v) == "ダイヤルを 64 mm まで広げてね（いま 60.0 mm）");
    CHECK(ipd_screen::caption(en, v) == "Widen the dial to 64 mm (now 60.0 mm)");
    CHECK(ipd_screen::logLine(v) == "waiting for the dial: set 60.0 mm, to 64 mm (starts at 63.8-69.7)");
    // Past the narrow end too; just under the range's edge too; at it, it measures at once
    for (const double setting : {57.6, 63.4}) {
        Loop e;
        e.press();
        e.hold(1.0, setting);
        CHECK(e.pages == "prepare");
    }
    for (const double setting : {63.5, 64.0, 69.9}) {
        Loop e;
        e.press();
        e.hold(1.0, setting);
        CHECK(e.pages.empty() && e.page() == ipd_screen::Phase::Measuring && e.dots == 60);
    }
    // Past the wide end: to narrow it
    Loop w;
    w.press();
    w.hold(1.0, 70.4);
    CHECK(w.pages == "prepare" && w.s.view().narrower);
    CHECK(ipd_screen::pageTitle(ja, w.s.view()) == "ダイヤルを 64 mm まで狭めてね");
    CHECK(ipd_screen::caption(en, w.s.view()) == "Narrow the dial to 64 mm (now 70.4 mm)");
    // ...and it starts by itself too; turned right past the range to the other side, the words turn too
    w.go(2.0, 70.4, 62.0);
    CHECK(w.page() == ipd_screen::Phase::Prepare && !w.s.view().narrower);
    w.go(1.0, 62.0, 64.0);
    w.hold(1.1, 64.0);
    CHECK(w.pages == "prepare measuring");
}

void theDialThereAndStillItStartsByItself() {
    Loop l;
    l.press();
    l.hold(5.0, 60.0);
    // Turned into the range and on: not while it turns; kStillSec after it stopped, the dot, its first
    // kSkipAfterDialSec not used, then the result
    l.go(4.0, 60.0, 64.1);
    CHECK(l.take() == "prepare" && l.page() == ipd_screen::Phase::Prepare);
    const double stopped = l.t;
    l.hold(15.0, 64.1);
    CHECK(l.pages == "measuring result" && l.cues == "ipd_61");
    const double usual = ipd_screen::kSkipAfterDialSec + ipd_screen::kSpanSec;
    CHECK(l.lastChange > stopped + ipd_screen::kStillSec + usual - 0.3 && l.lastChange < stopped + ipd_screen::kStillSec + usual + 0.1);
    CHECK(l.s.results().size() == 1 && l.s.view().target == 61);
    // Its line for the log, and the time it shows at its start
    Loop m;
    m.press();
    m.hold(1.0, 60.0);
    m.hold(1.1, 64.0);
    CHECK(m.page() == ipd_screen::Phase::Measuring && m.s.view().secondsLeft == 11);
    CHECK(ipd_screen::logLine(m.s.view()) == "measuring: set 64.0 mm; started by itself");
    // A setting shaking a little is still; one going back and forth across the edge isn't there
    Loop shake;
    shake.press();
    shake.hold(1.0, 60.0);
    for (int i = 0; i < 12; ++i) shake.hold(0.1, i % 2 ? 64.0 : 64.1);
    CHECK(shake.pages == "prepare measuring");
    Loop edge;
    edge.press();
    for (int i = 0; i < 100; ++i) edge.hold(0.1, i % 2 ? 63.55 : 63.45);
    CHECK(edge.pages == "prepare" && edge.cues.empty());
}

void onceRightItSaysSo() {
    // Result -> the dial set to it
    const UiText& ja = uiText(Language::Ja);
    Loop l;
    l.apartMm = 59.25;  // (an estimate of 60.0)
    l.press();
    l.hold(12.0, 64.0);
    const ipd_screen::View& v = l.s.view();
    CHECK(l.take() == "result" && v.target == 60 && !v.matched);
    CHECK(ipd_screen::pageTitle(ja, v) == "IPD を 60 mm くらいに合わせてみてね");
    CHECK(ipd_screen::pageText(ja, v) ==
          "だいたいの目安だよ。かぶるたびに 2〜3 mm 変わることもあるよ。\nダイヤルを回すと、「いま」の丸も動くよ");
    CHECK(ipd_screen::caption(ja, v) == "IPD を 60 mm くらいに合わせてみてね（いま 64.0 mm）");
    l.go(3.0, 64.0, 60.0);
    l.hold(1.0, 60.0);
    CHECK(l.pages.empty() && l.cues == ipd::kCueMatched && v.matched);
    CHECK(ipd_screen::pageTitle(ja, v) == "これで OK！");
    CHECK(ipd_screen::pageText(ja, v) == "測った幅の 60 mm くらいに合ったよ");
    CHECK(ipd_screen::caption(ja, v) == "これで OK！（いま 60.0 mm）");
    // Near enough to it but not on it, turned too little or too far: says what it is, not that it is there
    for (const auto& [setting, text] : {std::pair {60.8, "60.8"}, std::pair {59.2, "59.2"}}) {
        l.hold(0.1, setting);
        CHECK(v.matched && !v.okAsIs && ipd_screen::pageTitle(ja, v) == "これで OK！");
        CHECK(ipd_screen::pageText(ja, v) == std::string("測った幅は 60 mm くらい。いまの ") + text + " mm でも大丈夫だよ");
    }
    // Turned well past it: asked for again, though a setting nobody had turned would be left as it is there
    l.hold(0.1, 58.4);
    CHECK(!v.matched && ipd_screen::pageTitle(ja, v) == "IPD を 60 mm くらいに合わせてみてね");
    // Closed: nothing left on it
    l.s.close();
    CHECK(!l.s.active() && l.s.tick(l.t, 60.0).hide);
}

void measureAgainAlwaysGetsToAMeasurement() {
    const UiText& ja = uiText(Language::Ja);
    Loop l;
    l.apartMm = 59.25;
    l.press();
    l.hold(12.0, 64.0);
    l.go(3.0, 64.0, 60.0);
    l.hold(2.0, 60.0);
    CHECK(l.s.view().matched && l.take() == "result");
    // "Measure again" where the dial was just set (narrow), pressed over and over: Prepare each time, the result kept,
    // nothing said or added
    for (int i = 0; i < 12; ++i) {
        l.press();
        l.hold(0.5, 60.0);
        const ipd_screen::View& v = l.s.view();
        CHECK(l.take() == "prepare" && v.kept == 60 && v.failure == ipd_screen::Failure::None);
        CHECK(l.s.results().size() == 1);
        CHECK(ipd_screen::pageTitle(ja, v) == "もう一回 64 mm に広げてね");
        CHECK(ipd_screen::pageText(ja, v) == "さっきの結果 60 mm は残ってるよ。64 mm になったら自動で始まるよ");
        CHECK(ipd_screen::caption(ja, v) == "ダイヤルを 64 mm まで広げてね（いま 60.0 mm）");
    }
    // ...then widened: it measures, and that is the second result
    l.go(3.0, 60.0, 64.0);
    l.hold(14.0, 64.0);
    CHECK(l.take() == "measuring result" && l.s.results().size() == 2 && !l.s.view().fromBefore);
    // From the result, the dial still there: at once, no Prepare; and so on, any number of times
    for (size_t i = 3; i <= 5; ++i) {
        l.press();
        l.hold(12.0, 64.0);
        CHECK(l.take() == "result" && l.s.results().size() == i);
    }
    // After a failure, narrow or not: the same
    l.pupils = false;
    l.press();
    l.hold(26.0, 64.0);
    CHECK(l.take() == "failed");
    l.pupils = true;
    l.press();
    l.hold(12.0, 64.0);
    CHECK(l.take() == "result" && l.s.results().size() == 6);
    l.pupils = false;
    l.press();
    l.hold(26.0, 64.0);
    CHECK(l.take() == "failed");
    l.pupils = true;
    l.press();
    l.hold(2.0, 58.5);
    CHECK(l.take() == "prepare" && l.s.view().kept == 60);
    l.go(3.0, 58.5, 64.5);
    l.hold(14.0, 64.5);
    CHECK(l.take() == "measuring result" && l.s.results().size() == 7);
}

void startingOverForgetsTheEarlierResults() {
    const UiText& ja = uiText(Language::Ja);
    Loop l;
    l.apartMm = 63.0;
    l.press();
    l.hold(12.0, 64.0);
    l.press();
    l.hold(12.0, 64.0);
    CHECK(l.s.results().size() == 2);
    // With the dial in range: measured at once, alone
    l.apartMm = 60.0;
    l.take();
    l.s.startOver(l.t);
    CHECK(l.s.results().empty() && l.s.measuring());
    l.hold(12.0, 64.0);
    CHECK(l.take() == "result" && l.s.results().size() == 1 && l.s.view().target == 61);
    CHECK(ipd_screen::resultChips(ja, l.s.view()).empty());
    // With the dial narrow: Prepare as the first time, nothing kept to go back to, then measured alone
    l.press();
    l.hold(12.0, 64.0);
    l.take();
    l.s.startOver(l.t);
    l.hold(2.0, 61.0);
    CHECK(l.take() == "prepare" && l.s.view().kept == 0 && !l.s.backToResult());
    CHECK(ipd_screen::pageTitle(ja, l.s.view()) == "ダイヤルを 64 mm まで広げてね");
    l.go(2.0, 61.0, 64.0);
    l.hold(14.0, 64.0);
    CHECK(l.take() == "measuring result" && l.s.results().size() == 1);
}

void backToTheEarlierResult() {
    const UiText& ja = uiText(Language::Ja);
    Loop l;
    l.apartMm = 59.25;
    CHECK(!l.s.backToResult());
    l.press();
    l.hold(12.0, 64.0);
    CHECK(!l.s.backToResult());  // (it is there)
    // Out of Prepare
    l.press();
    l.hold(1.0, 61.6);
    l.take();
    CHECK(l.s.backToResult());
    const ipd_screen::View& v = l.s.view();
    CHECK(v.phase == ipd_screen::Phase::Result && v.target == 60 && v.fromBefore && !v.matched && v.results.size() == 1);
    CHECK(ipd_screen::logLine(v).find("set it to 60 (advised; average ") == 0);
    CHECK(ipd_screen::logLine(v).find(" mm of 1 [") != std::string::npos);
    CHECK(ipd_screen::logLine(v).find("], set 61.6 mm; back to it, nothing measured)") != std::string::npos);
    // (nothing said; its line in the view for a while; the dial followed, "that's it" once)
    ipd_screen::Tick tick = l.s.tick(l.t, 61.6);
    CHECK(tick.cue.empty() && tick.showCaption && !tick.showDot && !tick.changed);
    CHECK(!l.s.tick(l.t + ipd_screen::kCaptionHoldSec + 0.1, 61.6).showCaption);
    l.t += 20.0;
    CHECK(l.s.tick(l.t, 60.2).cue == ipd::kCueMatched && v.matched);
    // Out of a failure, with two results: the last of them isn't "this time"
    l.press();
    l.hold(12.0, 64.0);
    CHECK(ipd_screen::resultChips(ja, v)[1].label == "今回");
    l.pupils = false;
    l.press();
    l.hold(26.0, 64.0);
    CHECK(v.phase == ipd_screen::Phase::Failed && v.kept == 60);
    CHECK(l.s.backToResult() && v.phase == ipd_screen::Phase::Result && v.failure == ipd_screen::Failure::None);
    const std::vector<ipd_screen::Chip> chips = ipd_screen::resultChips(ja, v);
    CHECK(chips.size() == 3 && chips[0].label == "1 回目" && chips[1].label == "2 回目" && chips[2].average);
    CHECK(l.s.results().size() == 2);
}

void leavingTheRangeWhileMeasuringWaitsForTheDialAgain() {
    // Turned out of the range on either side: back to Prepare, no failure, no result; back in range it starts anew
    for (const double away : {62.0, 70.6}) {
        Loop l;
        l.press();
        l.hold(6.0, 64.0);
        CHECK(l.pages.empty() && l.s.measuring());
        l.hold(1.0, away);
        CHECK(l.pages == "prepare" && l.cues.empty() && l.s.view().narrower == (away > 64.0));
        CHECK(ipd_screen::logLine(l.s.view()).find("; the dial left the range while measuring") != std::string::npos);
        l.take();
        const double back = l.t;
        l.hold(15.0, 64.0);
        CHECK(l.take() == "measuring result" && l.s.results().size() == 1);
        CHECK(l.lastChange > back + ipd_screen::kStillSec + ipd_screen::kSkipAfterDialSec + ipd_screen::kSpanSec - 0.1);
    }
    // A brush of the dial past the edge, shorter than kLeaveSec: goes on
    {
        Loop l;
        l.press();
        l.hold(5.0, 63.6);
        l.hold(0.2, 63.2);
        l.hold(7.0, 63.6);
        CHECK(l.pages == "result" && l.s.results().size() == 1);
    }
    // ...and no result is taken while it is out: one due in that moment waits
    {
        Loop l;
        l.press();
        l.hold(ipd_screen::kSkipSec + ipd_screen::kSpanSec - 0.1, 63.6);
        l.hold(0.25, 63.2);
        CHECK(l.pages.empty() && l.s.measuring());
        l.hold(0.5, 63.6);
        CHECK(l.pages == "result");
    }
    // With a result from before it is kept meanwhile
    {
        Loop l;
        l.press();
        l.hold(12.0, 64.0);
        l.press();
        l.hold(3.0, 64.0);
        l.hold(1.0, 61.0);
        CHECK(l.page() == ipd_screen::Phase::Prepare && l.s.view().kept == 61);
    }
}

void aHandLeavingTheDialDoesNotSendItBack() {
    // Prepare starts a little inside the range and the measurement leaves it a little outside: the dial slipping back as
    // the hand leaves it (up to 0.4 mm) goes on measuring, on either side
    const UiText& ja = uiText(Language::Ja);
    struct Side {
        double from, start, slipped, left, edge, apart;
    };
    for (const Side& side : {Side {60.0, 63.8, 63.4, 63.2, 63.6, 60.0}, Side {70.4, 69.65, 70.1, 70.3, 69.9, 66.0}}) {
        Loop l;
        l.apartMm = side.apart;
        l.press();
        l.hold(1.0, side.from);
        l.go(2.0, side.from, side.start);
        l.hold(1.2, side.start);
        CHECK(l.take() == "prepare measuring");
        l.go(0.5, side.start, side.slipped);
        l.hold(14.0, side.slipped);
        CHECK(l.take() == "result" && l.s.results().size() == 1);
        // Further out: back to Prepare
        Loop o;
        o.press();
        o.hold(1.0, side.from);
        o.hold(2.0, side.start);
        o.hold(1.0, side.left);
        CHECK(o.take() == "prepare measuring prepare" && o.cues.empty());
        // Stopped between the edge and where it starts: still waiting, still asking for 64
        Loop e;
        e.press();
        e.hold(1.0, side.from);
        e.hold(30.0, side.edge);
        CHECK(e.pages == "prepare" && e.dots == 0 && e.s.view().narrower == (side.from > 64.0));
        CHECK(ipd_screen::pageTitle(ja, e.s.view()) ==
              (side.from > 64.0 ? "ダイヤルを 64 mm まで狭めてね" : "ダイヤルを 64 mm まで広げてね"));
        // ...opened there it measures at once
        Loop d;
        d.press();
        d.hold(1.0, side.edge);
        CHECK(d.pages.empty() && d.s.measuring());
    }
    // Near the middle after it read wrong away from it: the same at that end, and the hand's slip past kMiddleSlackMm
    // doesn't make it "too far" again
    Loop n;
    n.apartMm = 58.5;
    n.press();
    n.hold(12.0, 69.6);
    CHECK(n.take() == "failed" && n.s.view().failure == ipd_screen::Failure::FarOff);
    n.press();
    n.hold(5.0, 65.9 + 0.2);
    n.hold(5.0, 65.9);
    CHECK(n.take() == "prepare");
    n.hold(1.2, 65.65);
    n.hold(14.0, 66.1);
    CHECK(n.take() == "measuring result" && n.s.view().target == 59);
}

void waitingForTheEyesItSaysSo() {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    const std::string dialText = "64 mm になったら自動で始まるよ。合わせる幅の目安は、測ったあとに教えるね";
    // The dial there, the eyes lost: after kEyesSec the page and the line say what it waits for; seen again it starts
    // after kStillSec as usual, and gets to the result
    Loop l;
    l.worn = 1;
    l.press();
    l.hold(2.0, 60.0);
    l.go(2.0, 60.0, 64.0);
    l.worn = 0;
    l.hold(ipd_screen::kEyesSec - 0.1, 64.0);
    const ipd_screen::View& v = l.s.view();
    CHECK(!v.eyesWanted && ipd_screen::pageText(ja, v) == dialText);
    CHECK(ipd_screen::pageTitle(ja, v) == "ダイヤルを 64 mm まで広げてね");
    l.hold(0.2, 64.0);
    CHECK(v.eyesWanted && l.pages == "prepare" && l.cues.empty() && l.dots == 0);
    // (the title no longer asks for the dial: it is there)
    CHECK(ipd_screen::pageTitle(ja, v) == "ダイヤルは OK！" && ipd_screen::pageTitle(en, v) == "The dial is set");
    CHECK(ipd_screen::pageText(ja, v) == "目が見えたら始まるよ。まっすぐ前を見てね");
    CHECK(ipd_screen::caption(ja, v) == ipd_screen::pageText(ja, v));
    CHECK(ipd_screen::pageText(en, v) == "It starts once it sees your eyes. Look straight ahead");
    CHECK(ipd_screen::caption(en, v) == ipd_screen::pageText(en, v));
    l.hold(2.0, 64.0);
    CHECK(v.eyesWanted && l.pages == "prepare");
    l.worn = 1;
    l.hold(ipd_screen::kStillSec - 0.1, 64.0);
    CHECK(l.pages == "prepare");
    l.hold(0.2, 64.0);
    CHECK(l.pages == "prepare measuring" && !v.eyesWanted);
    l.hold(13.0, 64.0);
    CHECK(l.take() == "prepare measuring result");
    // Its line stays kCaptionHoldSec from when it says so; the dial turned meanwhile: the dial's words again
    {
        Loop c;
        c.worn = 1;
        c.press();
        c.hold(1.0, 60.0);
        c.worn = 0;
        c.hold(ipd_screen::kEyesSec + 0.1, 64.0);
        CHECK(c.s.view().eyesWanted);
        CHECK(c.s.tick(c.t + ipd_screen::kCaptionHoldSec - 0.3, 64.0).showCaption);
        CHECK(!c.s.tick(c.t + ipd_screen::kCaptionHoldSec + 0.1, 64.0).showCaption);
        CHECK(c.s.tick(c.t + ipd_screen::kCaptionHoldSec + 1.0, 62.0).showCaption && !c.s.view().eyesWanted);
        CHECK(ipd_screen::pageText(ja, c.s.view()) == dialText);
        CHECK(ipd_screen::pageTitle(ja, c.s.view()) == "ダイヤルを 64 mm まで広げてね");
    }
    // A blink, or two in a row: never says so, and starts kStillSec after the last
    for (const int blinks : {1, 2}) {
        Loop b;
        b.worn = 1;
        b.press();
        b.hold(1.0, 60.0);
        const auto quiet = [&b](double seconds) {
            for (int i = 0; i < std::lround(seconds * 10); ++i) {
                b.hold(0.1, 64.0);
                CHECK(!b.s.view().eyesWanted);
            }
        };
        quiet(0.6);
        for (int i = 0; i < blinks; ++i) {
            b.worn = 0;
            quiet(0.4);
            b.worn = 1;
            if (i + 1 < blinks) quiet(0.6);
        }
        quiet(0.9);
        CHECK(b.pages == "prepare");
        quiet(0.2);
        CHECK(b.pages == "prepare measuring");
    }
    // Eyes seen only now and then: it can't start, so it says so, and goes on saying so
    {
        Loop f;
        f.worn = 1;
        f.press();
        f.hold(1.0, 60.0);
        for (int i = 0; i < 10; ++i) {
            f.worn = 0;
            f.hold(0.8, 64.0);
            f.worn = 1;
            f.hold(0.3, 64.0);
            CHECK(f.s.view().eyesWanted == (i >= 2));
        }
        CHECK(f.pages == "prepare");
    }
    // The dial not there: it is the dial it waits for, however long the eyes are lost
    {
        Loop d;
        d.worn = 1;
        d.press();
        d.hold(1.0, 60.0);
        d.worn = 0;
        d.hold(4.0, 63.6);
        CHECK(!d.s.view().eyesWanted && ipd_screen::pageText(ja, d.s.view()) == dialText);
    }
    // With an earlier result kept: the same words, the way back still there
    {
        Loop k;
        k.worn = 1;
        k.press();
        k.hold(12.0, 64.0);
        k.press();
        k.hold(1.0, 60.0);
        k.worn = 0;
        k.hold(2.5, 64.0);
        CHECK(k.s.view().eyesWanted && k.s.view().kept == 61);
        CHECK(ipd_screen::pageTitle(ja, k.s.view()) == ja.ipdPrepareEyesTitle);
        CHECK(ipd_screen::pageText(ja, k.s.view()) == ja.ipdPrepareEyes && k.s.backToResult());
        CHECK(!k.s.view().eyesWanted);
    }
}

void withTheHeadsetOffItDoesNotStart() {
    // Taken off to turn its dial in the hand: it waits; put on again, it starts by itself
    Loop l;
    l.worn = 1;
    l.press();
    l.hold(3.0, 60.0);
    l.worn = 0;
    l.go(3.0, 60.0, 64.0);
    l.hold(30.0, 64.0);
    CHECK(l.pages == "prepare" && l.page() == ipd_screen::Phase::Prepare && l.cues.empty());
    l.worn = 1;
    l.hold(ipd_screen::kStillSec - 0.1, 64.0);
    CHECK(l.pages == "prepare");
    l.hold(14.0, 64.0);
    CHECK(l.pages == "prepare measuring result");
    // With a result kept: forgotten with the headset off, so the page doesn't say it to who puts it on next
    l.take();
    l.press();
    l.hold(1.0, 60.0);
    CHECK(l.s.view().kept == 61);
    l.worn = 0;
    l.hold(ipd_screen::kForgetSec - 0.5, 60.0);
    CHECK(l.s.view().kept == 61);
    l.hold(1.0, 60.0);
    CHECK(l.page() == ipd_screen::Phase::Prepare && l.s.view().kept == 0 && !l.s.backToResult());
    l.worn = 1;
    l.hold(1.0, 60.0);
    CHECK(l.take() == "prepare" && l.page() == ipd_screen::Phase::Prepare);
    CHECK(ipd_screen::pageTitle(uiText(Language::Ja), l.s.view()) == "ダイヤルを 64 mm まで広げてね");
    // No eye data from the start (somebody pressed the button all the same), or frameeyeosc stopped meanwhile: nothing
    // to go by, so it starts
    for (const bool stops : {false, true}) {
        Loop n;
        n.worn = 1;
        n.hold(1.0, 60.0);
        n.worn = stops ? 1 : 0;
        n.press();
        n.hold(1.0, 60.0);
        n.worn = 0;
        n.known = !stops;
        n.hold(1.2, 64.0);
        CHECK(n.pages == "prepare measuring");
    }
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
    CHECK(ipd_screen::caption(t, v) == "Try the IPD at about 61 mm (now 63.9 mm)");
    CHECK(ipd_screen::pageTitle(t, v) == "Try the IPD at about 61 mm");
    CHECK(ipd_screen::logLine(v).find("set it to 61 (advised; average 60.") == 0);
    // The first result: nothing about an average
    CHECK(v.results.size() == 1 && !v.fromBefore && ipd_screen::resultChips(t, v).empty());
    // The dial turned: the line follows it; on the target "that's it" once, the line says it is fine
    tick = s.tick(21.0, 62.4);
    CHECK(tick.cue.empty() && !tick.showDot && tick.showCaption);
    CHECK(ipd_screen::caption(t, s.view()) == "Try the IPD at about 61 mm (now 62.4 mm)");
    tick = s.tick(22.0, 61.2);
    CHECK(tick.cue == ipd::kCueMatched && s.view().matched);
    CHECK(ipd_screen::caption(t, s.view()) == "That's it! (now 61.2 mm)");
    // Away and back: said once only
    CHECK(s.tick(23.0, 62.5).cue.empty() && !s.view().matched);
    CHECK(s.tick(24.0, 61.0).cue.empty() && s.view().matched);
    // SteamVR not saying: "?"
    s.tick(25.0, NAN);
    CHECK(ipd_screen::caption(t, s.view()) == "Try the IPD at about 61 mm (now ? mm)" && !s.view().matched);
}

void alreadyRightSaysSo() {
    std::mt19937 rng(8);
    ipd_screen::Screen s;
    // (about 0.9 mm from the estimate, on another whole mm)
    const Run run = steadyAt(s, 64.0, 63.9, 15.0, rng);
    CHECK(run.cues == "ipd_ok");
    CHECK(s.view().okAsIs && s.view().matched && s.view().target == 65);
    CHECK(ipd_screen::caption(uiText(Language::En), s.view()) == "Looks fine as it is (now 63.9 mm)");
    CHECK(ipd_screen::pageText(uiText(Language::En), s.view()) ==
          "It measured about 65 mm.\nThe difference from 63.9 mm now is no more than from one wear to the next");
    CHECK(ipd_screen::logLine(s.view()).find("fine as set") != std::string::npos);
}

void withinWhatAWearIsOffByNothingIsAskedFor() {
    const UiText& ja = uiText(Language::Ja);
    // The wearer's own setting about 1.7 mm from the estimate, to either side: left as it is, no "that's it" after it
    for (const double setting : {64.0, 67.4}) {
        Loop l;
        l.apartMm = setting == 64.0 ? 61.55 : 64.95;  // (estimates of about 62.3 and 65.7)
        l.press();
        l.hold(12.0, setting);
        const ipd_screen::View& v = l.s.view();
        CHECK(v.phase == ipd_screen::Phase::Result && l.cues == ipd::kCueOk && v.okAsIs && v.matched);
        CHECK(ipd_screen::pageTitle(ja, v) == "いまのままで大丈夫そう");
        CHECK(ipd_screen::caption(ja, v) == "いまのままで大丈夫そう（いま " + ipd_screen::settingText(setting) + " mm）");
        CHECK(ipd_screen::pageText(ja, v) == "測った幅は " + std::to_string(v.target) + " mm くらい。\nいまの " +
                                                 ipd_screen::settingText(setting) +
                                                 " mm との差は、かぶるたびに変わるくらいの小さな差だよ");
        // Turned all the same: onto it, and clearly away from it
        l.take();
        l.hold(0.5, v.target);
        CHECK(l.cues.empty() && v.matched);
        CHECK(ipd_screen::pageText(ja, v) == "測った幅も " + std::to_string(v.target) + " mm くらいだったよ");
        l.hold(0.5, v.target + 3.0);
        CHECK(!v.matched && l.cues.empty());
        CHECK(ipd_screen::pageTitle(ja, v) == "IPD を " + std::to_string(v.target) + " mm くらいに合わせてみてね");
        // From there it is asked for like any other: "that's it", with its sound, once back on it
        l.hold(0.5, v.target);
        CHECK(v.matched && !v.okAsIs && l.cues == ipd::kCueMatched && ipd_screen::pageTitle(ja, v) == "これで OK！");
    }
    // Clearly further: asked for
    {
        Loop l;
        l.apartMm = 60.75;  // (about 61.5)
        l.press();
        l.hold(12.0, 64.0);
        CHECK(!l.s.view().okAsIs && !l.s.view().matched && l.cues == ipd::cueName(l.s.view().target));
    }
    // The dial only turned to the middle because it was asked to: that isn't a setting to leave as it is
    Loop l;
    l.apartMm = 61.55;
    l.press();
    l.hold(1.0, 62.0);
    l.go(2.0, 62.0, 64.0);
    l.hold(14.0, 64.0);
    const ipd_screen::View& v = l.s.view();
    CHECK(l.take() == "prepare measuring result" && v.target == 62 && !v.okAsIs && !v.matched);
    // ...nor measured once more there, nor after the headset was off
    l.press();
    l.hold(12.0, 64.0);
    CHECK(l.take() == "result" && v.results.size() == 2 && !v.okAsIs && !v.matched);
    l.worn = 0;
    l.hold(ipd_screen::kForgetSec + 1.0, 64.0);
    l.worn = 1;
    l.hold(1.0, 64.0);
    CHECK(l.page() == ipd_screen::Phase::Closed && l.s.results().empty());
    l.press();
    l.hold(12.0, 64.0);
    CHECK(v.phase == ipd_screen::Phase::Result && v.results.size() == 1 && !v.okAsIs && !v.matched);
    // Set to what was asked for, it is the wearer's; the middle it is asked back to for the next one again isn't
    l.go(2.0, 64.0, 62.0);
    l.hold(1.0, 62.0);
    CHECK(v.matched);
    l.press();
    l.hold(0.5, 62.0);
    l.go(2.0, 62.0, 64.0);
    l.hold(14.0, 64.0);
    CHECK(v.phase == ipd_screen::Phase::Result && v.results.size() == 2 && !v.okAsIs && !v.matched);
    // Within ipd::kOkMm the middle is fine too; from then on it is the setting to leave as it is
    Loop m;
    m.apartMm = 63.75;  // (about 64.5)
    m.press();
    m.hold(1.0, 60.0);
    m.go(2.0, 60.0, 64.0);
    m.hold(14.0, 64.0);
    CHECK(m.s.view().okAsIs && m.s.view().matched);
    m.apartMm = 66.35;  // (about 67.1: the average about 65.8)
    m.press();
    m.hold(12.0, 64.0);
    CHECK(m.s.results().size() == 2 && m.s.view().okAsIs && m.s.view().matched);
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
        const auto whole = [](const std::string& line) { return !line.empty() && line.find("%s") == std::string::npos; };
        const auto has = [](const std::string& line, const char* part) { return line.find(part) != std::string::npos; };
        ipd_screen::View v;
        CHECK(ipd_screen::caption(t, v).empty() && ipd_screen::pageTitle(t, v).empty() && ipd_screen::pageText(t, v).empty());
        // Waiting for the dial: to widen or to narrow it, the first time or once more
        v.phase = ipd_screen::Phase::Prepare;
        v.settingMm = 60.0;
        std::vector<std::string> titles;
        for (const int kept : {0, 61}) {
            for (const bool narrower : {false, true}) {
                v.kept = kept;
                v.narrower = narrower;
                const std::string title = ipd_screen::pageTitle(t, v);
                const std::string text = ipd_screen::pageText(t, v);
                const std::string line = ipd_screen::caption(t, v);
                CHECK(whole(title) && whole(text) && whole(line));
                CHECK(has(title, "64") && has(text, "64") && has(line, "64") && has(line, "60.0"));
                CHECK(has(text, "61") == (kept > 0));
                titles.push_back(title);
            }
        }
        for (size_t i = 0; i < titles.size(); ++i) {
            for (size_t j = i + 1; j < titles.size(); ++j) CHECK(titles[i] != titles[j]);
        }
        v = ipd_screen::View();
        v.phase = ipd_screen::Phase::Measuring;
        CHECK(ipd_screen::caption(t, v) == t.ipdLookDot && ipd_screen::pageTitle(t, v) == t.ipdLookDot);
        CHECK(ipd_screen::pageText(t, v) == t.ipdMeasuringHow);
        v.phase = ipd_screen::Phase::Result;
        v.target = 61;
        v.estimateMm = 60.8;
        v.settingMm = 63.9;
        v.results = {60.8};
        const std::string advise = ipd_screen::caption(t, v);
        CHECK(whole(advise) && has(advise, "61") && has(advise, "63.9") && has(ipd_screen::pageTitle(t, v), "61"));
        CHECK(ipd_screen::pageText(t, v) == t.ipdRoughTurnHow && ipd_screen::resultChips(t, v).empty());
        // (that it is a rough guide, changing from wear to wear, first in both)
        CHECK(std::string(t.ipdRoughTurnHow).find(t.ipdRoughHow) == 0);
        // (the setting not known: no "now" dot, so nothing about it)
        v.settingMm = NAN;
        CHECK(ipd_screen::pageText(t, v) == t.ipdRoughHow && has(ipd_screen::pageTitle(t, v), "61"));
        v.settingMm = 63.9;
        v.matched = true;
        v.settingMm = 61.2;
        const std::string fine = ipd_screen::caption(t, v);
        CHECK(fine != advise && whole(fine) && has(fine, "61.2") && ipd_screen::pageTitle(t, v) == t.ipdMatched);
        CHECK(whole(ipd_screen::pageText(t, v)) && has(ipd_screen::pageText(t, v), "61"));
        // Fine as it was: other words, on the width measured and beside it
        v.okAsIs = true;
        CHECK(ipd_screen::pageTitle(t, v) == t.ipdFine && has(ipd_screen::caption(t, v), t.ipdFine));
        const std::string on = ipd_screen::pageText(t, v);
        v.settingMm = 62.5;
        const std::string beside = ipd_screen::pageText(t, v);
        CHECK(whole(on) && has(on, "61") && whole(beside) && has(beside, "61") && has(beside, "62.5") && on != beside);
        v.okAsIs = false;
        v.settingMm = 61.2;
        v.matched = false;
        // From the second on: each measurement and the average; from the fourth on the newest three, and of how many
        v.results = {60.8, 61.4};
        v.estimateMm = 61.1;
        std::vector<ipd_screen::Chip> chips = ipd_screen::resultChips(t, v);
        CHECK(ipd_screen::pageText(t, v) == t.ipdRoughHow && chips.size() == 3);
        CHECK(has(chips[0].label, "1") && chips[0].value == "60.8" && chips[1].label == t.ipdThisTime && chips[1].value == "61.4");
        CHECK(chips[2].average && chips[2].label == t.ipdAverage && chips[2].value == "61.1" && !chips[1].average);
        v.results = {60.8, 61.4, 60.2, 61.0, 60.6};
        chips = ipd_screen::resultChips(t, v);
        CHECK(chips.size() == 4 && has(chips[0].label, "3") && chips[0].value == "60.2" && has(chips[1].label, "4"));
        CHECK(chips[2].label == t.ipdThisTime && chips[2].value == "60.6" && whole(chips[3].label) && has(chips[3].label, "5"));
        v.phase = ipd_screen::Phase::Failed;
        CHECK(ipd_screen::resultChips(t, v).empty());
        CHECK(ipd_screen::caption(t, v) == t.ipdFailedCaption && ipd_screen::pageTitle(t, v) == t.ipdFailed);
        // Why, and what to do: another text for each (the dial too far away: one for both signs of it)
        std::vector<std::string> texts;
        for (const ipd_screen::Failure f :
             {ipd_screen::Failure::NoGeometry, ipd_screen::Failure::NoCameras, ipd_screen::Failure::NoSetting,
              ipd_screen::Failure::TooFew, ipd_screen::Failure::Unsteady, ipd_screen::Failure::Implausible,
              ipd_screen::Failure::FarOff, ipd_screen::Failure::OutOfRange, ipd_screen::Failure::OddValue}) {
            v.failure = f;
            texts.push_back(ipd_screen::failureText(t, v));
            CHECK(whole(texts.back()) && ipd_screen::pageText(t, v) == texts.back());
            // (each says to measure again)
            CHECK(has(texts.back(), language == Language::Ja ? "もう一回測" : "easure again"));
        }
        for (size_t i = 0; i < texts.size(); ++i) {
            for (size_t j = i + 1; j < texts.size(); ++j) CHECK(texts[i] != texts[j]);
        }
        v.failure = ipd_screen::Failure::DialAway;
        CHECK(ipd_screen::failureText(t, v) == texts[6] && has(texts[6], "64"));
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

void theDialsWideSideMeasures() {
    std::mt19937 rng(13);
    // 69.6 measures (the 2026-12-13 dial recording read right up to 69.7); above 70 it waits for the dial
    {
        ipd_screen::Screen s;
        steadyAt(s, 63.3, 69.6, 15.0, rng);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.view().target == 64 && !s.view().fromBefore);
    }
    ipd_screen::Screen wide;
    const Run run = steadyAt(wide, 63.3, 70.2, 15.0, rng);
    CHECK(wide.view().phase == ipd_screen::Phase::Prepare && wide.view().narrower && run.cues.empty() && run.dotTicks == 0);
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
            CHECK(ipd_screen::caption(t, s.view()) == t.ipdFailedCaption);
        }
        CHECK(ipd_screen::logLine(s.view()) == "couldn't measure: SteamVR doesn't say the IPD setting");
        // Said again: measures as usual
        steadyAt(s, 63.0, 64.0, 12.0, rng, 20.0);
        CHECK(s.view().phase == ipd_screen::Phase::Result && s.results().size() == 1);
        // With a result from before: the same, that result kept
        const Run again = steadyAt(s, 63.0, NAN, 12.0, rng, 40.0);
        CHECK(std::fabs(again.failedAt - 40.0 - ipd_screen::kNoSettingSec) < 0.05 && again.resultAt < 0);
        CHECK(s.view().kept == 64 && s.view().failure == ipd_screen::Failure::NoSetting && s.results().size() == 1);
    }
    // While waiting for the dial: it can't see it turn, so the same
    {
        Loop l;
        l.press();
        l.hold(3.0, 60.0);
        l.hold(ipd_screen::kNoSettingSec - 0.1, NAN);
        CHECK(l.pages == "prepare");
        l.hold(0.2, NAN);
        CHECK(l.pages == "prepare failed" && l.s.view().failure == ipd_screen::Failure::NoSetting);
    }
    // Not known at first, then narrow: waits for the dial, no failure, no dot before it is known
    {
        Loop l;
        l.press();
        l.hold(0.5, NAN);
        l.hold(3.0, 60.0);
        CHECK(l.pages == "prepare" && l.cues.empty() && l.dots == 0);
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
        CHECK(ipd_screen::failureText(uiText(Language::Ja), s.view()).find("64") != std::string::npos);
    }
    // "Measure again" then: near the middle this time, 69.6 (and 66.5) isn't enough; there it measures
    {
        Loop l;
        l.apartMm = 60.3;
        l.press();
        l.hold(12.0, 69.6);
        CHECK(l.take() == "failed" && l.s.view().failure == ipd_screen::Failure::FarOff);
        l.press();
        l.hold(3.0, 69.6);
        CHECK(l.take() == "prepare" && l.s.view().narrower && std::fabs(l.s.view().rangeHighMm - 65.7) < 1e-9);
        CHECK(ipd_screen::pageTitle(uiText(Language::Ja), l.s.view()) == "ダイヤルを 64 mm まで狭めてね");
        l.go(2.0, 69.6, 66.5);
        l.hold(3.0, 66.5);
        CHECK(l.take().empty());
        l.go(1.0, 66.5, 65.0);
        l.hold(14.0, 65.0);
        CHECK(l.take() == "measuring result" && l.s.view().target == 61);
        // ...and after that anywhere in the range again
        l.press();
        l.hold(1.0, 67.0);
        CHECK(l.take().empty() && l.s.measuring());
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

void outOfTheRangeTheDotNeverShows() {
    // Opened at either end of the dial, the first time, with a result from before or starting over: the very first tick
    // is Prepare, and the dot doesn't show once until the dial is there
    for (const double end : {57.6, 70.4}) {
        for (const std::string how : {"first", "again", "over"}) {
            Loop l;
            if (how != "first") {
                l.press();
                l.hold(12.0, 64.0);
                CHECK(l.take() == "result");
            }
            if (how == "over") {
                l.s.startOver(l.t);
            } else {
                l.press();
            }
            const ipd_screen::Tick tick = l.s.tick(l.t, end);
            CHECK(tick.changed && !tick.showDot && tick.showCaption && tick.cue.empty());
            CHECK(l.page() == ipd_screen::Phase::Prepare && l.s.view().narrower == (end > 64.0));
            CHECK((l.s.view().kept > 0) == (how == "again") && l.s.view().numbers.empty());
            l.hold(40.0, end);
            CHECK(l.pages.empty() && l.dots == 0 && l.cues.empty());
            l.go(3.0, end, 64.0);
            CHECK(l.pages.empty() && l.dots == 0);
            l.hold(14.0, 64.0);
            CHECK(l.take() == "measuring result");
        }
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
    CHECK(ipd_screen::caption(en, s.view()) == "Couldn't measure it. Try measuring again");
    CHECK(ipd_screen::failureText(en, s.view()) ==
          "The dial is too far from your eyes' width to measure right. Measure again: it starts with setting the dial to 64 mm");
    CHECK(ipd_screen::logLine(s.view()).find("couldn't measure: the iris radii read wrong with the dial away from the middle") == 0);
    // Measured again it asks for the middle first; it stays so until a measurement works out, also closed and opened
    s.open(100.0);
    CHECK(s.tick(100.0, 66.5).changed && s.view().phase == ipd_screen::Phase::Prepare && s.view().narrower);
    s.close();
    s.open(110.0);
    CHECK(s.tick(110.0, 66.5).changed && s.view().phase == ipd_screen::Phase::Prepare);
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
        const Run run = steadyAt(s, apart[i], 64.0 + 2.5 * i, 12.0, rng, 100.0 * i);
        CHECK(run.resultAt >= 100.0 * i + ipd_screen::kSkipSec + ipd_screen::kSpanSec - 0.01);
        sum += apart[i] + near;
        const ipd_screen::View& v = s.view();
        CHECK(v.phase == ipd_screen::Phase::Result && !v.fromBefore && v.results.size() == static_cast<size_t>(i + 1));
        CHECK(std::fabs(v.results.back() - (apart[i] + near)) < 0.1);
        CHECK(std::fabs(v.estimateMm - sum / (i + 1)) < 0.1);
        CHECK(v.target == ipd::targetMm(v.estimateMm) && v.frames[0] > 300);
    }
    const std::vector<ipd_screen::Chip> chips = ipd_screen::resultChips(en, s.view());
    CHECK(s.results().size() == 3 && chips.size() == 4);
    CHECK(chips[0].value == "65.2" && chips[1].value == "66.8" && chips[2].value == "66.3" && chips[3].value == "66.1");
    // The advice is the average's: 66 (66.1), said so though this one alone read 66.3 at 69.0
    const std::string line = ipd_screen::logLine(s.view());
    CHECK(line.find("set it to 66 (advised; average 66.1 mm of 3 [65.2 66.8 66.3], set 69.0 mm; this one 66.3 mm, frames ") == 0);
    // Closing and opening again keeps them
    s.close();
    s.tick(400.0, 64.0);
    CHECK(s.results().size() == 3);
}

void couldNotMeasureKeepsTheEarlierResult() {
    // Every way of not measuring, with results from before: it says so, why, and that the earlier result is kept (their
    // average, unchanged), one press away
    const auto expectKept = [](ipd_screen::Screen& s, const Run& run, ipd_screen::Failure why, const char* logged) {
        const ipd_screen::View& v = s.view();
        CHECK(run.failedAt >= 0 && run.resultAt < 0 && run.cues == ipd_screen::kCueFail);
        CHECK(v.phase == ipd_screen::Phase::Failed && v.failure == why && v.kept == 64 && s.results().size() == 2);
        CHECK(v.target == 0 && std::isnan(v.estimateMm) && v.results.empty());
        const std::string line = ipd_screen::logLine(v);
        CHECK(line.find("couldn't measure: ") == 0 && line.find(logged) != std::string::npos);
        CHECK(line.find("; the earlier result kept (64)") != std::string::npos);
        CHECK(s.backToResult() && v.phase == ipd_screen::Phase::Result && v.target == 64);
        CHECK(std::fabs(v.estimateMm - 0.5 * (s.results()[0] + s.results()[1])) < 1e-9);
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
        CHECK(std::fabs(run.failedAt - ipd_screen::kTimeoutSec) < 0.05);
        expectKept(s, run, ipd_screen::Failure::Unsteady, "never steady: last estimate ");
        // The next good one is added as usual
        steadyAt(s, 63.3, 64.0, 12.0, rng, 100.0);
        CHECK(s.results().size() == 3 && !s.view().fromBefore && s.view().failure == ipd_screen::Failure::None);
    }
    {
        ipd_screen::Screen s = measured(rng);
        s.open(0.0);
        expectKept(s, ticks(s, 0.0, 30.0, 64.0, true, false, 0.0, rng), ipd_screen::Failure::TooFew, "too few frames");
    }
    {
        ipd_screen::Screen s = measured(rng);
        s.open(0.0);
        expectKept(s, ticks(s, 0.0, 5.0, 64.0, false, false, 0.0, rng), ipd_screen::Failure::NoCameras,
                   "no frames from the eye cameras");
    }
    {
        ipd_screen::Screen s = measured(rng);
        expectKept(s, steadyAt(s, 60.3, 69.6, 15.0, rng), ipd_screen::Failure::FarOff, "estimate 61.");
    }
    {
        ipd_screen::Screen s = measured(rng);
        expectKept(s, steadyAt(s, 47.5, 64.0, 15.0, rng), ipd_screen::Failure::OddValue, "estimate 48.");
    }
    {
        ipd_screen::Screen s = measured(rng);
        expectKept(s, steadyAt(s, 71.3, 66.0, 15.0, rng), ipd_screen::Failure::OutOfRange, "estimate 7");
    }
    {
        // (the iris radii read wrong with the dial away from the middle)
        ipd_screen::Screen s = measured(rng);
        s.open(0.0);
        CHECK(irisOffFrames(s, 66.5) > 0 && s.view().phase == ipd_screen::Phase::Failed);
        CHECK(s.view().failure == ipd_screen::Failure::DialAway && s.view().kept == 64 && s.results().size() == 2);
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
    // Worn the whole time there is no time limit: an hour later on the narrow side they are still kept
    for (int t = 118; t <= 3600; ++t) s.worn(t, true);
    steadyAt(s, 63.0, 62.0, 1.0, rng, 3601.0);
    CHECK(s.view().phase == ipd_screen::Phase::Prepare && s.view().kept == 64);
    CHECK(s.backToResult() && s.view().results.size() == 2);
    // Lost for kForgetSec: gone (the value stays on the page until the eyes are back: aResultClosesWhenPutOnAgain)
    s.worn(3700.0, false);
    s.worn(3700.0 + ipd_screen::kForgetSec, false);
    CHECK(s.results().empty() && s.view().phase == ipd_screen::Phase::Result);
    // Put on again: nothing is kept on the narrow side nor through a failure, and the average starts from the next result
    s.worn(3709.0, true);
    steadyAt(s, 61.3, 62.0, 3.0, rng, 3710.0);
    CHECK(s.view().phase == ipd_screen::Phase::Prepare && s.view().kept == 0);
    steadyAt(s, 47.5, 64.0, 12.0, rng, 3720.0);
    CHECK(s.view().phase == ipd_screen::Phase::Failed && s.view().failure == ipd_screen::Failure::OddValue);
    CHECK(s.view().kept == 0 && !s.backToResult());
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
    const double nap = 600.0;
    // Tracked right before the sleep and right after it (never seen lost), the page closed: forgotten, nothing kept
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
        CHECK(s.view().phase == ipd_screen::Phase::Prepare && s.view().kept == 0);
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
        CHECK(s.tick(22.0, 64.0).showCaption);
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
    // Its own result, and one gone back to: taken off and put on again, it closes as with "Close"
    for (const bool gone : {false, true}) {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 66.0, 64.0, 10.0, 12.0, 0.0, rng);
        double t = 22.0;
        if (gone) {
            s.open(t);
            wornFor(s, 66.0, 62.0, t, 1.0, 0.0, rng);
            CHECK(s.view().phase == ipd_screen::Phase::Prepare && s.backToResult());
            t += 1.0;
        }
        const ipd_screen::View& v = s.view();
        CHECK(v.phase == ipd_screen::Phase::Result && v.target == 67 && v.fromBefore == gone);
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
        CHECK(v.phase == ipd_screen::Phase::Prepare && v.kept == 0);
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
    // A failure stays, without the value it kept (gone as soon as that is forgotten)
    {
        ipd_screen::Screen s;
        s.open(10.0);
        wornFor(s, 66.0, 64.0, 10.0, 12.0, 0.0, rng);
        s.open(22.0);
        wornFor(s, 66.0, NAN, 22.0, 2.0, 0.0, rng);
        const ipd_screen::View& v = s.view();
        CHECK(v.phase == ipd_screen::Phase::Failed && v.kept == 67);
        s.worn(24.0 + off, false);
        s.tick(24.0 + off, 64.0);
        CHECK(v.phase == ipd_screen::Phase::Failed && v.kept == 0);
        s.worn(25.0 + off, true);
        CHECK(!s.tick(25.0 + off, 64.0).hide && v.phase == ipd_screen::Phase::Failed && v.kept == 0);
        CHECK(v.failure == ipd_screen::Failure::NoSetting && !s.backToResult());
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
        // (at the middle: on the narrow side it would wait for the dial)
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
    // Waiting for the dial: the same, back as it turns
    {
        ipd_screen::Screen s;
        s.open(0.0);
        CHECK(s.tick(0.0, 60.0).showCaption && s.view().phase == ipd_screen::Phase::Prepare);
        CHECK(s.tick(hold - 0.1, 60.0).showCaption);
        const ipd_screen::Tick gone = s.tick(hold + 0.1, 60.0);
        CHECK(!gone.showCaption && !gone.showDot && !gone.hide && s.active());
        CHECK(s.tick(hold + 5.0, 61.0).showCaption);
        CHECK(ipd_screen::caption(uiText(Language::Ja), s.view()) == "ダイヤルを 64 mm まで広げてね（いま 61.0 mm）");
        CHECK(!s.tick(2 * hold + 5.1, 61.0).showCaption);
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
    aNarrowDialIsPreparedNotFailed();
    theDialThereAndStillItStartsByItself();
    onceRightItSaysSo();
    measureAgainAlwaysGetsToAMeasurement();
    startingOverForgetsTheEarlierResults();
    backToTheEarlierResult();
    leavingTheRangeWhileMeasuringWaitsForTheDialAgain();
    aHandLeavingTheDialDoesNotSendItBack();
    waitingForTheEyesItSaysSo();
    withTheHeadsetOffItDoesNotStart();
    aSteadyLookSaysTheTargetOnce();
    alreadyRightSaysSo();
    withinWhatAWearIsOffByNothingIsAskedFor();
    unsteadyOrTooFewSaysItCouldNotMeasure();
    noFramesOrNoCalibrationFailAtOnce();
    measuringAgainAndClosing();
    theLinesInBothLanguages();
    neverKeptToTheDialsEnds();
    theDialsWideSideMeasures();
    tooFarFromTheEstimateAsksForTheMiddle();
    theLogHasEachEyesNumbers();
    aRunningRadiusFarFromEveryFrameIsLogged();
    irisRadiiOffWithTheDialAwayStopEarly();
    theAnswerIsTheWearsAverage();
    couldNotMeasureKeepsTheEarlierResult();
    takenOffTheResultsAreForgotten();
    aSleepCountsAsTakenOff();
    aResultClosesWhenPutOnAgain();
    withoutTheSettingItSaysSoAtOnce();
    theCamerasFramesArePlacedFromTheirIrises();
    pastTheUsualTimeItSaysItIsStillMeasuring();
    outOfTheRangeTheDotNeverShows();
    aResultOrFailureLineLeavesTheView();
    if (gFailures > 0) {
        std::fprintf(stderr, "%d check(s) failed\n", gFailures);
        return 1;
    }
    std::printf("ipd-screen-test: all passed\n");
    return 0;
}

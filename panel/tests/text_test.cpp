// Tests for checking a typed target PC address and port (host_entry.cpp), the eye fit's failure texts in both languages and
// how a fit ends in its record (fit_text.cpp), and that no text draws an arrow or symbol as a character (they are icon
// markers, icons.h). Built with the panel as text-test; exits non-zero on failure.
#include "fit_text.h"
#include "host_entry.h"
#include "icons.h"

#include <cmath>
#include <cstdio>
#include <cstring>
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

using host_entry::HostError;
using host_entry::checkHost;

void testHosts() {
    // IPv4 addresses only (a host name can only be set in config.json)
    for (const char* good : {"192.168.1.20", "10.0.0.1", "0.0.0.0", "255.255.255.255"}) {
        CHECK(checkHost(good) == HostError::None);
    }
    CHECK(checkHost("") == HostError::Empty);
    // Not four numbers 0-255 separated by dots
    for (const char* bad : {"256.1.1.1", "1.2.3", "1.2.3.4.5", "1..2.3", ".1.2.3", "1.2.3.", "1234.1.1.1", "192", ".",
                            "192.168.1.20:9000", "my-pc", "auto", "1.2.3.4 ", "010.0.0.1", "192.168.010.5", "00.1.2.3"}) {
        CHECK(checkHost(bad) == HostError::Ipv4);
    }

    // The keypad: digits and dots, backspace, at most 15 characters
    std::string text;
    for (const char c : std::string("192.168.1.20")) text = host_entry::keypadInput(text, c);
    SAME(text, "192.168.1.20");
    text = host_entry::keypadInput(text, host_entry::kBackspace);
    SAME(text, "192.168.1.2");
    SAME(host_entry::keypadInput(text, 'a'), "192.168.1.2");
    SAME(host_entry::keypadInput("", host_entry::kBackspace), "");
    SAME(host_entry::keypadInput("255.255.255.255", '1'), "255.255.255.255");
}

/** The port's keypad: digits only, at most 5, no leading zero; OK only for 1-65535. */
void testPorts() {
    using host_entry::Keypad;
    using host_entry::PortError;
    using host_entry::checkPort;
    using host_entry::keypadInput;
    // Typed key by key, as from the main port's 9000
    std::string text = "9000";
    for (int i = 0; i < 4; ++i) text = keypadInput(text, host_entry::kBackspace, Keypad::Port);
    SAME(text, "");
    for (const char c : std::string("11112")) text = keypadInput(text, c, Keypad::Port);
    SAME(text, "11112");
    // Digits past 5 are left out; a dot or anything else isn't a port's key
    SAME(keypadInput(text, '3', Keypad::Port), "11112");
    SAME(keypadInput("1111", '.', Keypad::Port), "1111");
    SAME(keypadInput("1111", 'a', Keypad::Port), "1111");
    SAME(keypadInput("", host_entry::kBackspace, Keypad::Port), "");
    SAME(keypadInput("11112", host_entry::kBackspace, Keypad::Port), "1111");
    // A digit after a lone 0 takes its place (no "08000"); 0 stays a 0 until then
    SAME(keypadInput("", '0', Keypad::Port), "0");
    SAME(keypadInput("0", '8', Keypad::Port), "8");
    SAME(keypadInput("0", '0', Keypad::Port), "0");
    SAME(keypadInput("10", '0', Keypad::Port), "100");
    // The address's keypad is as it was (the default)
    SAME(keypadInput("192", '.'), "192.");
    SAME(keypadInput("11112", '3'), "111123");

    // 1-65535 only
    int port = -1;
    CHECK(checkPort("11112", port) == PortError::None && port == 11112);
    CHECK(checkPort("1", port) == PortError::None && port == 1);
    CHECK(checkPort("65535", port) == PortError::None && port == 65535);
    CHECK(checkPort("9000", port) == PortError::None && port == 9000);
    port = -1;
    CHECK(checkPort("", port) == PortError::Empty && port == -1);
    for (const char* bad : {"0", "65536", "70000", "99999", "123456", "9000.", "-1", "11 12", "abc"}) {
        CHECK(checkPort(bad, port) == PortError::Range && port == -1);
    }
}

void testFailureTexts() {
    using gaze_fit::Failure;
    using gaze_fit::Point;
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    gaze_fit::View fit;
    fit.phase = gaze_fit::Phase::Failed;

    // Unsteady: the samples usable and the spread, against what is needed, and the tries
    fit.failure = Failure::Unsteady;
    fit.point = Point::Center;
    fit.detail.tries = 3;
    fit.detail.last.samples = 30;
    fit.detail.last.spread = 3.4 / 45;
    SAME(failureText(ja, fit), "正面 の点で視線が落ち着きませんでした（目を閉じていたかも）");
    SAME(failureDetailText(ja, fit), "正面の点: 使えたサンプル 30/45・ばらつき 3.4°（2.7° まで）・3 回");
    SAME(failureDetailText(en, fit), "Center dot: 30 of 45 samples usable · spread 3.4° (max 2.7°) · 3 tries");
    // From 0.5.3 frameeyeosc says how many came in and how fast; the need is 60% of them, at least 12
    fit.detail.last.samples = 10;
    fit.detail.last.received = 26;
    fit.detail.last.rateHz = 15.2;
    fit.detail.last.spread = 0.2 / 45;
    SAME(failureDetailText(ja, fit), "正面の点: 使えたサンプル 10/26（毎秒 15・16 以上が必要）・ばらつき 0.2°（2.7° まで）・3 回");
    SAME(failureDetailText(en, fit), "Center dot: 10 of 26 samples usable at 15 Hz (needs 16) · spread 0.2° (max 2.7°) · 3 tries");
    fit.detail.last.received = 0;
    fit.detail.last.rateHz = NAN;
    // Without any usable sample there is no spread
    fit.detail.last.samples = 0;
    fit.detail.last.spread = NAN;
    SAME(failureDetailText(ja, fit), "正面の点: 使えたサンプル 0/45・ばらつき —（2.7° まで）・3 回");

    // The eyes did not read as shut: each eye against its limit
    fit = gaze_fit::View();
    fit.failure = Failure::NotClosed;
    fit.point = Point::Closed;
    fit.detail.tries = 3;
    fit.detail.last.samples = 200;
    fit.detail.last.openness[0] = 0.62;
    fit.detail.last.openness[1] = 0.40;
    fit.detail.closedBelow[0] = 0.56;
    fit.detail.closedBelow[1] = 0.53;
    SAME(failureDetailText(ja, fit), "目を閉じる: 左 0.62（0.56 未満が必要）・右 0.40（0.53 未満が必要）・3 回");
    SAME(failureDetailText(en, fit), "Eyes closed: L 0.62 (needs below 0.56) · R 0.40 (needs below 0.53) · 3 tries");
    // Too few samples are mentioned too
    fit.detail.last.samples = 20;
    SAME(failureDetailText(en, fit),
         "Eyes closed: 20 of 45 samples usable · L 0.62 (needs below 0.56) · R 0.40 (needs below 0.53) · 3 tries");
    // An eye the eye camera stood in for wasn't checked, so it isn't in the numbers
    fit.detail.last.samples = 200;
    fit.detail.closedBelow[1] = NAN;
    SAME(failureDetailText(ja, fit), "目を閉じる: 左 0.62（0.56 未満が必要）・3 回");

    // A point that hardly moved
    fit = gaze_fit::View();
    fit.failure = Failure::NoMovement;
    fit.point = Point::Up;
    fit.detail.movedDeg = 2.1;
    fit.detail.neededDeg = 3.75;
    SAME(failureDetailText(ja, fit), "上の点: 動いたのは 2.1°（3.8° 以上が必要）");
    SAME(failureDetailText(en, fit), "Up dot: moved 2.1° (needs 3.8°)");
    fit.point = Point::Right;
    fit.detail.movedDeg = 1.0;
    fit.detail.neededDeg = 5.0;
    SAME(failureDetailText(ja, fit), "右の点: 動いたのは 1.0°（5.0° 以上が必要）");
    SAME(failureDetailText(en, fit), "Right dot: moved 1.0° (needs 5.0°)");

    // Eyelids that barely changed: which eye and reading
    fit = gaze_fit::View();
    fit.failure = Failure::NoLidRange;
    fit.detail.eye = 1;
    fit.detail.lidPoint = Point::Down;
    fit.detail.lidOpen = 0.30;
    fit.detail.lidClosed = 0.25;
    SAME(failureDetailText(ja, fit), "右のまぶた（下）: 開き 0.30 と閉じ 0.25 の差 0.05（0.10 以上が必要）");
    SAME(failureDetailText(en, fit), "R eyelid (down dot): open 0.30 vs closed 0.25, 0.05 apart (needs 0.10)");

    // Nothing to add for the others
    fit = gaze_fit::View();
    fit.failure = Failure::Cancelled;
    SAME(failureDetailText(ja, fit), "");

    // Stopped: by "Stop", by leaving the tab, by opening the dashboard (no word of waiting for it to close)
    SAME(failureText(ja, fit), "止めました");
    SAME(failureText(en, fit), "Stopped");
    fit.failure = Failure::Left;
    SAME(failureText(ja, fit), "ほかのタブや画面に移ったので止めました");
    SAME(failureText(en, fit), "Stopped: you went to another tab or page");
    SAME(failureDetailText(en, fit), "");
    fit.failure = Failure::DashboardOpened;
    SAME(failureText(ja, fit), "ダッシュボードを開いたので止めました");
    SAME(failureText(en, fit), "Stopped: the dashboard was opened");
    // The fit's words no longer ask to close the dashboard (the intro says it can stay open)
    for (const UiText* t : {&ja, &en}) {
        for (const char* text : {t->fitHowTo, t->fitHowToCenter, t->fitRunningTitle}) {
            const std::string s = text;
            CHECK(s.find("ダッシュボード") == std::string::npos && s.find("dashboard") == std::string::npos);
        }
    }
}

/**
 * How a fit ends in its record: done, failed (red, with the numbers), or stopped (not a failure: grey, why only).
 */
void testFitRecord() {
    using gaze_fit::Failure;
    gaze_fit::View fit;
    fit.phase = gaze_fit::Phase::Failed;
    // Stopped: "Stop", another tab or page, the dashboard opened
    for (const Failure why : {Failure::Cancelled, Failure::Left, Failure::DashboardOpened}) {
        fit.failure = why;
        CHECK(fitStopped(fit));
        report::Summary s;
        fillFitResult(s, fit);
        CHECK(s.result == report::Result::Stopped);
        SAME(s.reason, failureText(uiText(Language::Ja), fit));
        SAME(s.reasonEn, failureText(uiText(Language::En), fit));
        CHECK(s.brief == s.reason && s.briefEn == s.reasonEn);
    }
    report::Summary s;
    fit.failure = Failure::Left;
    fillFitResult(s, fit);
    SAME(s.reason, "ほかのタブや画面に移ったので止めました");
    // A real failure stays one, with its numbers
    fit.failure = Failure::Unsteady;
    fit.point = gaze_fit::Point::Center;
    fit.detail.tries = 3;
    fit.detail.last.samples = 30;
    fit.detail.last.spread = 3.4 / 45;
    CHECK(!fitStopped(fit));
    fillFitResult(s, fit);
    CHECK(s.result == report::Result::Failed);
    SAME(s.brief, "正面 の点で視線が落ち着きませんでした（目を閉じていたかも）");
    SAME(s.reason, s.brief + " 正面の点: 使えたサンプル 30/45・ばらつき 3.4°（2.7° まで）・3 回");
    for (const Failure why : {Failure::NotRunning, Failure::NoResult, Failure::WriteFailed}) {
        fit.failure = why;
        CHECK(!fitStopped(fit));
        fillFitResult(s, fit);
        CHECK(s.result == report::Result::Failed);
    }
    // Done
    fit = gaze_fit::View();
    fit.phase = gaze_fit::Phase::Done;
    fit.mode = gaze_fit::Mode::Center;
    fit.values.offsetX = 0.021;
    fit.values.offsetY = -0.013;
    CHECK(!fitStopped(fit));
    fillFitResult(s, fit);
    CHECK(s.result == report::Result::Ok);
    CHECK(s.reasonEn.find("+0.021") != std::string::npos && s.reasonEn.find("-0.013") != std::string::npos);
    const std::string plain = s.reason;
    CHECK(standInText(uiText(Language::Ja), fit).empty());

    // An eye the eye camera stood in for (Valve's openness stuck at 0): said on the tab and in the record
    fit.notes.standIn[1] = true;
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    SAME(standInText(ja, fit), ja.fitStandInCenterRight);
    fillFitResult(s, fit);
    SAME(s.reason, plain + " " + ja.fitStandInCenterRight);
    CHECK(s.reasonEn.find(en.fitStandInCenterRight) != std::string::npos);
    fit.mode = gaze_fit::Mode::Full;
    SAME(standInText(en, fit), en.fitStandInRight);
    fit.notes.standIn[0] = true;
    SAME(standInText(ja, fit), std::string(ja.fitStandInLeft) + "\n" + ja.fitStandInRight);
    fillFitResult(s, fit);
    CHECK(s.reason.find('\n') == std::string::npos);
    // Only once it is done
    fit.phase = gaze_fit::Phase::Failed;
    CHECK(standInText(ja, fit).empty());
    // The words say which eye, in the panel's own names for them
    CHECK(std::string(ja.fitStandInRight).find("右目") != std::string::npos);
    CHECK(std::string(en.fitStandInLeft).find("left") != std::string::npos);
}

/**
 * No text in either table has an arrow or a symbol the panel draws with paths: they are icon markers, so the font
 * never draws them. Kept: "×" for "times" (×0.99) and "＋" as a word ("+ is right", "camera + Valve").
 */
void testFitCardLine() {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    const bool both[2] = {true, true};
    const bool left[2] = {true, false};
    const bool right[2] = {false, true};
    const bool neither[2] = {false, false};
    // Gaze and both eyelids: the one line of the approved card
    SAME(fitCardLine(ja, true, both), "視線もまぶたも、あなたの目に合わせてあるよ");
    SAME(fitCardLine(en, true, both), en.fitCardBoth);
    // A first whole fit with the eye camera standing in for one eye: the gaze and the other eye's eyelid
    SAME(fitCardLine(ja, true, left), ja.fitCardGazeLeftLid);
    SAME(fitCardLine(ja, true, right), ja.fitCardGazeRightLid);
    CHECK(std::string(ja.fitCardGazeLeftLid).find("左目") != std::string::npos);
    CHECK(std::string(en.fitCardGazeRightLid).find("right") != std::string::npos);
    // The gaze only, the eyelids only, one eyelid only, nothing
    SAME(fitCardLine(en, true, neither), en.fitCardGazeOnly);
    SAME(fitCardLine(ja, false, both), ja.fitCardLidsOnly);
    SAME(fitCardLine(ja, false, left), ja.fitCardLeftLidOnly);
    SAME(fitCardLine(en, false, right), en.fitCardRightLidOnly);
    CHECK(fitCardLine(ja, false, neither) == nullptr);
}

/** The card's line when the last whole fit kept the eyeball's old map (or made none): why, with the eye. */
void testEyeballMapLine() {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    EyeballMapStatus map;
    CHECK(eyeballMapLine(ja, map).empty());
    map.known = true;
    map.result = "fitted";
    CHECK(eyeballMapLine(ja, map).empty());
    map.result = "kept";
    map.reason = "misses";
    map.eye = "right";
    SAME(eyeballMapLine(ja, map), "眼球の写し方は前のままだよ（右目が点からずれてたので）。\nもう一度合わせてね");
    SAME(eyeballMapLine(en, map), "The eyeball mapping stayed as before (the right eye missed the dots).\nPlease fit again");
    map.reason = "not_settled";
    map.eye = "left";
    // (said as the camera's model not having settled, never as the wearer's eyes being restless)
    SAME(eyeballMapLine(ja, map), "眼球の写し方は前のままだよ（左目の形をカメラがまだつかめてなかったので）。\nもう一度合わせてね");
    map.eye = "both";
    SAME(eyeballMapLine(en, map),
         "The eyeball mapping stayed as before (the camera's model of the eyes hadn't settled yet).\nPlease fit again");
    // The eye camera saw no pupil at a dot (eyecam-rec finding none): said as that
    map.reason = "no_pupil";
    SAME(eyeballMapLine(ja, map), "眼球の写し方は前のままだよ（カメラに両目の瞳が映ってなかったので）。\nもう一度合わせてね");
    SAME(eyeballMapLine(en, map), "The eyeball mapping stayed as before (the eye camera saw no pupil in the eyes).\nPlease fit again");
    map.eye = "right";
    SAME(eyeballMapLine(ja, map, true), "瞳の位置の写し方は前のままだよ（カメラに右目の瞳が映ってなかったので）。\nもう一度合わせてね");
    map.reason = "not_settled";
    map.eye = "both";
    // Not one eye's, or another reason: in general words
    map.reason = "other";
    map.eye.clear();
    SAME(eyeballMapLine(ja, map), "眼球の写し方は前のままだよ（うまく測れなかったので）。\nもう一度合わせてね");
    map.reason = "misses";
    SAME(eyeballMapLine(en, map), "The eyeball mapping stayed as before (it couldn't be measured).\nPlease fit again");
    // A new map for one eye, the other kept: that eye, and why in its words
    map.result = "partial";
    map.reason = "misses";
    map.eye = "right";
    SAME(eyeballMapLine(ja, map), "右目の眼球の写し方は前のままだよ（点からずれてたので）。\nもう一度合わせてね");
    map.reason = "not_settled";
    map.eye = "left";
    SAME(eyeballMapLine(en, map),
         "The left eye's eyeball mapping stayed as before (the camera's model of it hadn't settled yet).\nPlease fit again");
    // With the pupil position chosen, its map is said as that source's
    SAME(eyeballMapLine(ja, map, true),
         "左目の瞳の位置の写し方は前のままだよ（目の形をカメラがまだつかめてなかったので）。\nもう一度合わせてね");
    SAME(eyeballMapLine(en, map, true),
         "The left eye's pupil position mapping stayed as before (the camera's model of it hadn't settled yet).\nPlease fit again");
    map.reason = "no_pupil";
    SAME(eyeballMapLine(ja, map, true), "左目の瞳の位置の写し方は前のままだよ（カメラに瞳が映ってなかったので）。\nもう一度合わせてね");
    SAME(eyeballMapLine(en, map, true),
         "The left eye's pupil position mapping stayed as before (the eye camera saw no pupil in it).\nPlease fit again");
    map.result = "kept";
    map.eye = "right";
    map.reason = "misses";
    SAME(eyeballMapLine(ja, map, true), "瞳の位置の写し方は前のままだよ（右目が点からずれてたので）。\nもう一度合わせてね");
    map.result = "partial";
    map.eye = "both";
    CHECK(eyeballMapLine(ja, map).empty());
    // None made (there was no map yet)
    map.result = "not_made";
    map.reason = "misses";
    map.eye = "right";
    SAME(eyeballMapLine(ja, map), "眼球の写し方はできなかったよ（右目が点からずれてたので）。\nもう一度合わせてね");
    // An eye's glint pair seen too little at the last whole fit (the pupil position's slip correction): which eye
    const bool neither[2] = {false, false};
    const bool left[2] = {true, false};
    const bool right[2] = {false, true};
    const bool both[2] = {true, true};
    SAME(pupilSlipShortLine(ja, neither), "");
    SAME(pupilSlipShortLine(ja, left),
         "左目の光の点があまり見えなかったので、ずれ直しはお休み中だよ。かぶり直して［全体を合わせ直す］をすると直ることがあるよ");
    SAME(pupilSlipShortLine(en, left),
         "The left eye's light dots were hard to see, so slip correction is off. Re-seating the headset and running a "
         "full fit again may fix it.");
    CHECK(std::string(pupilSlipShortLine(ja, right)).rfind("右目", 0) == 0);
    CHECK(std::string(pupilSlipShortLine(en, right)).rfind("The right eye's", 0) == 0);
    CHECK(std::string(pupilSlipShortLine(ja, both)).rfind("両目", 0) == 0);
    CHECK(std::string(pupilSlipShortLine(en, both)).rfind("Both eyes'", 0) == 0);
}

void testNoSymbolGlyphs() {
    static_assert(sizeof(UiText) % sizeof(const char*) == 0, "UiText holds only strings");
    const char* const glyphs[] = {"‹", "›", "▲", "▼", "△", "▽", "→", "←", "♪", "✓", "✗", "◯", "◎", "●", "▶", "▷"};
    int markers = 0;
    for (const Language language : {Language::Ja, Language::En}) {
        const UiText& t = uiText(language);
        const auto* bytes = reinterpret_cast<const unsigned char*>(&t);
        for (size_t at = 0; at < sizeof(UiText); at += sizeof(const char*)) {
            const char* text = nullptr;
            std::memcpy(&text, bytes + at, sizeof(text));
            if (text == nullptr) continue;
            const std::string s = text;
            markers += icon::any(s) ? 1 : 0;
            for (const char* glyph : glyphs) {
                if (s.find(glyph) != std::string::npos) {
                    ++gFailures;
                    std::fprintf(stderr, "FAILED: \"%s\" has %s (use an icon marker)\n", text, glyph);
                }
            }
        }
    }
    // The arrows, chevrons, the note, the marks and the like are there as markers
    CHECK(markers >= 20);
}

/**
 * The destination cards' lines: two each (sync, VRCFT), no widening any more, and FrameEyeOSC's sync is the double
 * ring (VRChat's the triangle, the other two the ring or a check), which the hint above the cards explains.
 */
void testOutputMarks() {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    static_assert(sizeof(ja.outputMarks[0]) / sizeof(ja.outputMarks[0][0]) == 2, "two lines a card");
    for (const UiText* t : {&ja, &en}) {
        for (const auto& lines : t->outputMarks) {
            for (const char* line : lines) {
                CHECK(line != nullptr && line[0] != '\0');
                if (line == nullptr) continue;
                CHECK(std::string(line).find("見開き") == std::string::npos);
                CHECK(std::string(line).find("ide eyes") == std::string::npos);
            }
        }
    }
    // ◎ is a Japanese grading mark; English says it in words with the check
    CHECK(std::string(ja.hintOutput).find(ICON_DOUBLE_RING) != std::string::npos);
    CHECK(std::string(en.hintOutput).find(ICON_DOUBLE_RING) == std::string::npos);
    SAME(ja.outputMarks[0][0], "同期 " ICON_TRIANGLE_OUTLINE);
    SAME(ja.outputMarks[1][0], "同期 " ICON_RING);
    SAME(ja.outputMarks[2][0], "同期 " ICON_DOUBLE_RING);
    SAME(en.outputMarks[1][0], ICON_CHECK " Synced to others");
    SAME(en.outputMarks[2][0], ICON_CHECK " Synced, pupils too");
    CHECK(std::string(ja.hintOutput).find(ICON_TRIANGLE_OUTLINE) != std::string::npos);
    SAME(ja.outputAllInOne, "全部入り");
    for (const UiText* t : {&ja, &en}) {
        CHECK(std::string(t->vrchatDirectHint).find("LiveLink") != std::string::npos);
        CHECK(std::string(t->vrchatDirectHint).find("FrameEyeOSC") != std::string::npos);
    }
    SAME(en.outputAllInOne, "All-in-one");
}

}  // namespace

/**
 * Run the tests.
 * @return 0 if all passed
 */
int main() {
    testHosts();
    testPorts();
    testFailureTexts();
    testFitRecord();
    testFitCardLine();
    testEyeballMapLine();
    testNoSymbolGlyphs();
    testOutputMarks();
    if (gFailures == 0) std::printf("text-test: all passed\n");
    return gFailures == 0 ? 0 : 1;
}

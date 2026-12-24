// Tests for the guest eye test (guest_test.cpp): the plan (its steps, lengths, names, cues and lines in both
// languages), a whole run on a made-up clock and samples (the steps in order, the re-seat waiting for the eyes, a
// failure without samples, a stop), the scores, the record's files, the owner's files (which ones, compared byte for
// byte), info.txt written and read back, labels and folder names, and on real folders in a temporary one (never the
// real ones): a whole session from the hand-over to the eye video moved in, proving that the owner's files are byte for
// byte as they were and that nothing was written outside the session's folder; a guest who declines leaving nothing;
// the list and deleting; the owner's files compared again once the hold is over (the headset taken off), an eye video
// left in eyecam-rec's folder listed and deleted with its session (nothing else there), and which presses the panel
// refuses while the hold is on. Built with the panel as guest-test; exits non-zero on failure.
#include "guest_test.h"

#include "json.h"
#include "panel.h"

#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <set>
#include <sstream>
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

using guest_test::Block;
using guest_test::Phase;
using guest_test::Step;
using guest_test::StepKind;

/** Unix time the tests pretend it is at the start. */
constexpr double kNow = 1'790'000'000.0;

/**
 * A folder for the test's own files, in $TMPDIR (else /tmp).
 * @return its path
 */
std::string tempDir() {
    std::string pattern = (std::filesystem::temp_directory_path() / "guest-test-XXXXXX").string();
    const char* dir = ::mkdtemp(pattern.data());
    return dir != nullptr ? dir : "/tmp";
}

/** A folder from tempDir, removed with what is in it when this goes. */
struct RemoveDir {
    std::string path;
    ~RemoveDir() {
        std::error_code error;
        std::filesystem::remove_all(path, error);
    }
};

void writeFile(const std::string& path, const std::string& text) {
    std::filesystem::create_directories(std::filesystem::path(path).parent_path());
    std::ofstream out(path, std::ios::binary | std::ios::trunc);
    out << text;
}

std::string readFile(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    std::ostringstream text;
    text << in.rdbuf();
    return text.str();
}

bool there(const std::string& path) {
    return ::access(path.c_str(), F_OK) == 0;
}

/**
 * Every file under a folder with its bytes (links not followed), paths relative to it.
 * @param root the folder
 * @return path -> bytes
 */
std::vector<std::pair<std::string, std::string>> tree(const std::string& root) {
    std::vector<std::pair<std::string, std::string>> out;
    std::error_code error;
    for (auto it = std::filesystem::recursive_directory_iterator(root, error);
         it != std::filesystem::recursive_directory_iterator(); it.increment(error)) {
        if (error) break;
        const std::string rel = std::filesystem::relative(it->path(), root).string();
        if (it->is_directory()) {
            out.emplace_back(rel + "/", "");
        } else {
            out.emplace_back(rel, readFile(it->path().string()));
        }
    }
    std::sort(out.begin(), out.end());
    return out;
}

/**
 * A made-up sample: Valve on the dot, the camera source `offset` degrees right of it, both pupils found unless the eyes
 * are narrowed or half-closed (then the right one only half of the time), both eyes open enough unless they're shut.
 * @param time the eye server's time
 * @param step the step shown
 * @param n a running count
 * @param mapped the camera source has its maps
 * @param offset the camera source's offset (degrees)
 * @return the sample
 */
gaze_measure::Sample sampleFor(double time, const Step* step, int n, bool mapped = true, double offset = 2.0) {
    gaze_measure::Sample s;
    s.time = time;
    s.mapped = mapped;
    s.usable = true;
    s.beforeSmoothing = true;
    double yaw = 0.0;
    double pitch = 0.0;
    if (step != nullptr) {
        yaw = step->yawDeg;
        pitch = step->pitchDeg;
    }
    gaze_measure::Position at {yaw, pitch};
    double target[2];
    gaze_measure::targetGaze(at, target);
    s.valve[0] = static_cast<float>(target[0] / 45.0);
    s.valve[1] = static_cast<float>(target[1] / 45.0);
    s.pupilState = mapped ? gaze_measure::PupilState::Pupil : gaze_measure::PupilState::None;
    s.pupil[0] = static_cast<float>((target[0] + offset) / 45.0);
    s.pupil[1] = static_cast<float>(target[1] / 45.0);
    s.openness[0] = s.openness[1] = 0.9f;
    s.raw.has = true;
    s.raw.eye[0].present = s.raw.eye[1].present = true;
    s.raw.eye[0].pupil = s.raw.eye[1].pupil = true;
    if (step != nullptr && (step->kind == StepKind::Squint || step->kind == StepKind::Half)) {
        s.raw.eye[0].pupil = false;
        s.raw.eye[1].pupil = n % 2 == 0;
        s.usable = step->kind == StepKind::Squint;
        s.openness[0] = s.openness[1] = step->kind == StepKind::Squint ? 0.6f : 0.3f;
    }
    if (step != nullptr && step->kind == StepKind::Blink && n % 30 < 8) {
        s.usable = false;
        s.valveHeld = true;
        s.raw.eye[0].pupil = s.raw.eye[1].pupil = false;
    }
    return s;
}

/**
 * Run a session on a made-up clock: 90 samples a second (none while the headset is off in a re-seat, for `offSec`),
 * a frame every 1/90 s.
 * @param session the session (started)
 * @param now the panel's clock (moved on)
 * @param stopAfter stop it after this many seconds (NaN: never)
 * @param offSec in a re-seat step, how long no samples come
 * @param mapped the camera source has its maps
 * @param onTick called with every tick (may be null)
 * @return the number of ticks that said a step changed
 */
template <class F>
int runSession(guest_test::Session& session, double& now, double stopAfter, double offSec, bool mapped, F onTick) {
    const double start = now;
    const double dt = 1.0 / 90.0;
    int changes = 0;
    int n = 0;
    double reseatSince = NAN;
    for (int frame = 0; frame < 90 * 1200 && session.active(); ++frame) {
        now += dt;
        if (std::isfinite(stopAfter) && now - start >= stopAfter) {
            session.stop(kNow + (now - start));
            break;
        }
        const int k = session.view().step;
        const std::vector<Step>& plan = session.plan();
        const Step* step = k >= 0 ? &plan[k] : nullptr;
        bool off = false;
        if (step != nullptr && step->kind == StepKind::Reseat) {
            if (!std::isfinite(reseatSince)) reseatSince = now;
            off = now - reseatSince >= 2.0 && now - reseatSince < 2.0 + offSec;
        }
        if (!off) session.add(now, kNow + (now - start), sampleFor(1000.0 + (now - start), step, n++, mapped));
        const guest_test::Tick tick = session.tick(now, kNow + (now - start));
        if (tick.changed) ++changes;
        onTick(tick);
    }
    // (the tick that reports the end)
    session.tick(now, kNow + (now - start));
    return changes;
}

void testPlan() {
    const std::vector<Step>& plan = guest_test::steps(false);
    const std::vector<Step>& withReseat = guest_test::steps(true);
    // The start, 3 fit rounds of 9, a rest, 6 eyelid dots of 5 steps and a blink, a rest, 2 held-out rounds of 9
    CHECK(plan.size() == 1u + 27u + 1u + 30u + 1u + 1u + 18u);
    CHECK(withReseat.size() == plan.size() + 1u + 9u);
    CHECK(plan.front().kind == StepKind::Settle && plan.front().seconds == guest_test::kSettleSec);
    CHECK(withReseat[plan.size()].kind == StepKind::Reseat);
    // About four minutes without the re-seat; the longest with it about five and a half
    CHECK(std::fabs(guest_test::plannedSec(false) - 271.5) < 1e-9);
    CHECK(std::fabs(guest_test::plannedSec(true) - (271.5 + guest_test::kReseatMinSec + 9 * guest_test::kDotSec)) <
          1e-9);
    CHECK(std::fabs(guest_test::maxRunSec(true) - (271.5 + guest_test::kReseatMaxSec + 9 * guest_test::kDotSec)) <
          1e-9);
    // Every dot of a round once; the fit block alternates its order, the held-out one starts the other way
    for (Block block : {Block::Fit, Block::Test}) {
        const int rounds = block == Block::Fit ? guest_test::kFitRounds : guest_test::kTestRounds;
        for (int r = 1; r <= rounds; ++r) {
            std::set<int> places;
            int first = -1;
            for (const Step& s : plan) {
                if (s.block != block || s.round != r) continue;
                CHECK(s.kind == StepKind::Dot && s.seconds == guest_test::kDotSec);
                if (first < 0) first = s.place;
                places.insert(s.place);
            }
            CHECK(places.size() == 9u);
            const bool reverse = block == Block::Fit ? r % 2 == 0 : r % 2 == 1;
            CHECK(first == (reverse ? 8 : 0));
        }
    }
    // The eyelid block: look, squint, open, half, open at the centre and the busy dots, then a blink
    int at = 0;
    for (size_t i = 0; i < plan.size(); ++i) {
        if (plan[i].block != Block::Lids || plan[i].kind == StepKind::Rest || plan[i].kind == StepKind::Blink) continue;
        const int place = guest_test::kLidPlaces[at / 5];
        const StepKind kinds[5] = {StepKind::Dot, StepKind::Squint, StepKind::Reopen, StepKind::Half, StepKind::Reopen};
        CHECK(plan[i].kind == kinds[at % 5]);
        CHECK(plan[i].place == place);
        ++at;
    }
    CHECK(at == 30);
    SAME(std::string(guest_test::kPlaceNames[guest_test::kLidPlaces[1]]), "down");
    SAME(std::string(guest_test::kPlaceNames[guest_test::kLidPlaces[3]]), "down_right");
    SAME(std::string(guest_test::kPlaceNames[guest_test::kLidPlaces[4]]), "up_left");
    // The dots sit where the gaze error check's places are
    for (const Step& s : withReseat) {
        if (s.place < 0) continue;
        CHECK(s.yawDeg == gaze_measure::kPositions[s.place].yawDeg);
        CHECK(s.pitchDeg == gaze_measure::kPositions[s.place].pitchDeg);
    }
    // Names: each its own; cues from the known set; a line in both languages
    std::set<std::string> names;
    const std::set<std::string> cues = {"settle", "look", "dot", "squint", "half", "open", "blink", "rest", "lids",
                                        "reseat"};
    for (size_t i = 0; i < withReseat.size(); ++i) {
        const std::string name = guest_test::stepName(withReseat, static_cast<int>(i));
        CHECK(!name.empty());
        CHECK(names.insert(name).second);
        CHECK(cues.count(guest_test::cueKey(withReseat, static_cast<int>(i))) == 1u);
        for (Language language : {Language::Ja, Language::En}) {
            CHECK(!guest_test::instruction(uiText(language), withReseat[i], false).empty());
        }
    }
    SAME(guest_test::stepName(plan, 1), "fit_1_center");
    SAME(guest_test::stepName(plan, 30), "lids_center_squint");
    SAME(guest_test::stepName(plan, 33), "lids_center_open2");
    SAME(guest_test::cueKey(plan, 1), "look");
    SAME(guest_test::cueKey(plan, 2), "dot");
    SAME(guest_test::cueKey(plan, 10), "look");
    SAME(guest_test::cueKey(plan, 30), "squint");
    SAME(guest_test::cueKey(plan, 32), "half");
    // The break before the eyelid block tells narrowing and half-closing apart: its own line and cue, longer
    CHECK(plan[28].kind == StepKind::Rest && plan[28].block == Block::Lids);
    CHECK(plan[28].seconds == guest_test::kLidsHowSec);
    SAME(guest_test::cueKey(plan, 28), "lids");
    SAME(guest_test::cueKey(plan, 60), "rest");
    for (Language language : {Language::Ja, Language::En}) {
        SAME(guest_test::instruction(uiText(language), plan[28], false), std::string(uiText(language).guestLidsHow));
        SAME(guest_test::instruction(uiText(language), plan[60], false), std::string(uiText(language).guestRest));
    }
    SAME(std::string(guest_test::endCue(true)), "done");
    // A rest's and a re-seat's samples never count
    CHECK(std::isinf(guest_test::settleSec(plan[28])));
    CHECK(std::isinf(guest_test::settleSec(withReseat[plan.size()])));
}

void testRun() {
    // The whole test without the re-seat: done, every step shown once in order, on time
    guest_test::Session session;
    double now = 100.0;
    session.start(now, kNow, false, true);
    std::vector<int> shown;
    const int changes = runSession(session, now, NAN, 0.0, true, [&](const guest_test::Tick& tick) {
        if (tick.changed) shown.push_back(tick.step);
    });
    const guest_test::View& v = session.view();
    CHECK(v.phase == Phase::Done);
    CHECK(changes == static_cast<int>(session.plan().size()));
    CHECK(v.stepsDone == static_cast<int>(session.plan().size()));
    for (size_t i = 0; i < shown.size(); ++i) CHECK(shown[i] == static_cast<int>(i));
    CHECK(std::fabs((now - 100.0) - guest_test::plannedSec(false)) < 0.1);
    CHECK(v.raw && v.mapped && v.result.eyeball);
    // The scores: Valve on the dots, the camera source 2° off; 3 fit rounds and 2 held out
    const guest_test::Result& r = v.result;
    CHECK(r.rounds.size() == 5u);
    CHECK(r.valveFit < 0.01 && r.valveTest < 0.01);
    // (2° sideways in gaze angles is a little less than 2° away up or down the dots: the rounds' medians 1.8-2)
    CHECK(r.cameraTest > 1.8 && r.cameraTest < 2.01 && r.cameraFit > 1.8 && r.cameraFit < 2.01);
    // The pupils: always found open, the left never and the right half the time narrowed or half-closed
    const guest_test::PupilSeen& open = r.looks[static_cast<int>(guest_test::Look::Open)];
    const guest_test::PupilSeen& squint = r.looks[static_cast<int>(guest_test::Look::Squint)];
    const guest_test::PupilSeen& half = r.looks[static_cast<int>(guest_test::Look::Half)];
    CHECK(open.share(0) == 1.0 && open.share(1) == 1.0);
    CHECK(squint.share(0) == 0.0 && std::fabs(squint.share(1) - 0.5) < 0.05);
    CHECK(half.samples > 100 && half.usableShare() == 0.0 && squint.usableShare() == 1.0);
    // Only counted samples: none in a rest
    for (const guest_test::Row& row : session.rows()) {
        if (row.step >= 0 && session.plan()[row.step].kind == StepKind::Rest) CHECK(!row.counted);
    }
    // The files: guest.json parses and has every step; steps.csv a line a step; samples.csv a line a sample
    const std::string json = guest_test::recordJson(v, session.rows(), session.shownAt(), session.shownUnix(),
                                                    session.startedAt(), v.result);
    JsonValue root;
    std::string error;
    CHECK(parseJson(json, root, error));
    const JsonValue* steps = root.get("steps");
    CHECK(steps != nullptr && steps->isArray() && steps->items.size() == session.plan().size());
    const JsonValue* result = root.get("result");
    CHECK(result != nullptr && result->text == "done");
    const std::string stepsCsv = guest_test::stepsCsv(session.plan(), session.rows(), session.shownAt(),
                                                      session.shownUnix(), session.startedAt());
    CHECK(static_cast<size_t>(std::count(stepsCsv.begin(), stepsCsv.end(), '\n')) == session.plan().size() + 1);
    CHECK(stepsCsv.find("\n30,lids_center_squint,squint,lids,0,0,center,0.0,0.0,") != std::string::npos);
    const std::string samplesCsv = guest_test::samplesCsv(session.plan(), session.rows(), session.shownAt());
    CHECK(static_cast<size_t>(std::count(samplesCsv.begin(), samplesCsv.end(), '\n')) == session.rows().size() + 1);

    // With the re-seat: the dots after it wait until the eyes were away and are back and settled
    guest_test::Session reseat;
    now = 100.0;
    reseat.start(now, kNow, true, false);
    double reseatShown = NAN;
    double nextShown = NAN;
    runSession(reseat, now, NAN, 5.0, false, [&](const guest_test::Tick& tick) {
        if (!tick.changed) return;
        if (reseat.plan()[tick.step].kind == StepKind::Reseat) reseatShown = now;
        if (std::isfinite(reseatShown) && !std::isfinite(nextShown) && reseat.plan()[tick.step].block == Block::Reseat &&
            reseat.plan()[tick.step].kind == StepKind::Dot) {
            nextShown = now;
        }
    });
    CHECK(reseat.view().phase == Phase::Done);
    // Off from 2 s to 7 s, then back and settled 3 s: the dots at about 10 s
    CHECK(std::fabs((nextShown - reseatShown) - 10.0) < 0.1);
    CHECK(reseat.view().result.rounds.size() == 6u);
    CHECK(!reseat.view().result.mapped && std::isnan(reseat.view().result.cameraTest));

    // A re-seat the eyes never come back from: failed after kReseatMaxSec
    guest_test::Session lost;
    now = 100.0;
    lost.start(now, kNow, true, false);
    runSession(lost, now, NAN, 1000.0, true, [](const guest_test::Tick&) {});
    CHECK(lost.view().phase == Phase::Failed && lost.view().timedOut);

    // Stopped part way: its scores are of what was recorded
    guest_test::Session stopped;
    now = 100.0;
    stopped.start(now, kNow, false, false);
    runSession(stopped, now, 90.0, 0.0, true, [](const guest_test::Tick&) {});
    CHECK(stopped.view().phase == Phase::Stopped);
    CHECK(stopped.view().stepsDone > 10 && stopped.view().stepsDone < 30);

    // No samples: the start waits kNoDataSettleSec, a dot kNoDataSec
    guest_test::Session quiet;
    now = 100.0;
    quiet.start(now, kNow, false, false);
    guest_test::Tick tick;
    for (int i = 0; i < 90 * 30 && quiet.active(); ++i) {
        now += 1.0 / 90.0;
        tick = quiet.tick(now, kNow);
    }
    CHECK(quiet.view().phase == Phase::Failed && quiet.view().noData);
    CHECK(std::fabs((now - 100.0) - guest_test::kNoDataSettleSec) < 0.05);
}

void testLabelsAndNames() {
    SAME(guest_test::cleanLabel("  mum / 2\n "), "mum  2");
    SAME(guest_test::cleanLabel("a=b\\c"), "abc");
    SAME(guest_test::cleanLabel("   "), "");
    // Cut to whole UTF-8 characters ("あ" is 3 bytes: 13 of them is 39)
    std::string kana;
    for (int i = 0; i < 20; ++i) kana += "あ";
    const std::string cut = guest_test::cleanLabel(kana);
    CHECK(cut.size() == 39u);
    CHECK(guest_test::isSessionName("guest_2026-12-08_10-20-30"));
    CHECK(guest_test::isSessionName("guest_2026-12-08_10-20-30_2"));
    CHECK(!guest_test::isSessionName("guest_2026-12-08_10-20-3"));
    CHECK(!guest_test::isSessionName("guest_2026-12-08_10-20-30_"));
    CHECK(!guest_test::isSessionName("guest_2026-12-08_10-20-30x"));
    CHECK(!guest_test::isSessionName("../guest_2026-12-08_10-20-30"));
    CHECK(!guest_test::isSessionName("rec_2026-12-08_10-20-30"));
    // Space: the longest test's video and the margin
    CHECK(guest_test::fits(-1, true));
    CHECK(guest_test::fits(guest_test::videoBytes(true) + guest_test::kMarginBytes, true));
    CHECK(!guest_test::fits(guest_test::videoBytes(true) + guest_test::kMarginBytes - 1, true));
    CHECK(guest_test::videoBytes(false) < guest_test::videoBytes(true));
    // info.txt written and read back
    guest_test::Info info;
    info.label = "guest-3";
    info.consentVersion = 1;
    info.consentTime = "2026-12-08 10:20:30 +0900";
    info.startUnix = kNow;
    info.endUnix = kNow + 300;
    info.result = "done";
    info.reseat = true;
    info.stepsDone = 88;
    info.stepCount = 88;
    info.samples = 27000;
    info.coreHold = "yes";
    info.hasRelaxed = true;
    info.relaxedStart = "0.8100 0.7900";
    info.relaxedEnd = "0.8100 0.7900";
    info.video = "video/rec_2026-12-08_10-20-31";
    info.ownerFiles = "same (7)";
    info.ownerLines = {"SAME /a", "ABSENT /b"};
    const guest_test::Info back = guest_test::parseInfo(guest_test::infoText(info));
    SAME(back.label, "guest-3");
    CHECK(back.version == guest_test::kRecordVersion && back.consentVersion == 1);
    CHECK(back.reseat && back.stepsDone == 88 && back.stepCount == 88 && back.samples == 27000);
    CHECK(std::fabs(back.endUnix - (kNow + 300)) < 0.01);
    SAME(back.coreHold, "yes");
    SAME(back.relaxedEnd, "0.8100 0.7900");
    SAME(back.video, "video/rec_2026-12-08_10-20-31");
    CHECK(back.ownerLines.size() == 2u && back.ownerLines[1] == "ABSENT /b");
    // A line end in a label can't add a line
    info.label = "x\ny=z";
    CHECK(guest_test::parseInfo(guest_test::infoText(info)).label == "x y=z");
}

/** The owner's files in a made-up home. */
struct Owner {
    std::string root;
    guest_test::OwnerDirs dirs;
    std::string eyecamHome;
};

Owner makeOwner(const std::string& root) {
    Owner o;
    o.root = root;
    o.dirs.configDir = root + "/config/frameeyeosc";
    o.dirs.calibrationPath = o.dirs.configDir + "/calibration";
    o.dirs.eyecamConfigDir = root + "/config/eyecam";
    o.dirs.panelState = root + "/state/frameeyeosc/panel.json";
    o.eyecamHome = root + "/eyecam";
    o.dirs.eyecamHome = o.eyecamHome;
    writeFile(o.dirs.configDir + "/config.json", "{\n  \"gaze_source\": \"eyeball\",\n  \"lid_open\": 0.75\n}\n");
    writeFile(o.dirs.calibrationPath, "left_relaxed=0.8100\nright_relaxed=0.7900\n");
    writeFile(o.dirs.configDir + "/eyeball_map", "version 2\nleft 1 2 3\nright 4 5 6\n");
    writeFile(o.dirs.configDir + "/eyeball_map_pupil", "version 2\nleft 7 8 9\n");
    writeFile(o.dirs.configDir + "/eyeball_map.tmp", "half written");
    writeFile(o.dirs.eyecamConfigDir + "/settings.json", "{\"widen_sensitivity\": 0.6}\n");
    writeFile(o.dirs.eyecamConfigDir + "/calib.json", "{\"wear\": {}}\n");
    writeFile(o.dirs.panelState, "{\"adv_page\": \"tools\"}\n");
    std::filesystem::create_directories(o.eyecamHome);
    return o;
}

void testOwnerFiles() {
    const RemoveDir tmp {tempDir()};
    const Owner o = makeOwner(tmp.path);
    const std::vector<std::string> paths = guest_test::ownerPaths(o.dirs);
    // config.json, the calibration, both maps (not the temporary one), eyecam's two, panel.json
    CHECK(paths.size() == 7u);
    CHECK(std::find(paths.begin(), paths.end(), o.dirs.configDir + "/eyeball_map.tmp") == paths.end());
    CHECK(std::find(paths.begin(), paths.end(), o.dirs.configDir + "/eyeball_map_pupil") != paths.end());
    // Without status.json's path: the config folder's calibration
    guest_test::OwnerDirs noPath = o.dirs;
    noPath.calibrationPath.clear();
    CHECK(guest_test::ownerPaths(noPath) == paths);
    const std::vector<guest_test::OwnerFile> before = guest_test::snapshotOwner(paths);
    guest_test::OwnerCheck c = guest_test::checkOwner(before, guest_test::ownerPaths(o.dirs));
    CHECK(c.ok() && c.same == 7);
    // A byte changed, a map removed, a new map: each said
    writeFile(o.dirs.calibrationPath, "left_relaxed=0.8100\nright_relaxed=0.7901\n");
    std::filesystem::remove(o.dirs.configDir + "/eyeball_map_pupil");
    writeFile(o.dirs.configDir + "/eyeball_map_extra", "x");
    c = guest_test::checkOwner(before, guest_test::ownerPaths(o.dirs));
    CHECK(!c.ok() && c.changed.size() == 3u && c.same == 5);
    const auto has = [&](const std::string& l) { return std::find(c.lines.begin(), c.lines.end(), l) != c.lines.end(); };
    CHECK(has("CHANGED " + o.dirs.calibrationPath));
    CHECK(has("REMOVED " + o.dirs.configDir + "/eyeball_map_pupil"));
    CHECK(has("NEW " + o.dirs.configDir + "/eyeball_map_extra"));
    // A file missing before and after is the same
    std::filesystem::remove(o.dirs.eyecamConfigDir + "/calib.json");
    const std::vector<guest_test::OwnerFile> gone = guest_test::snapshotOwner(guest_test::ownerPaths(o.dirs));
    c = guest_test::checkOwner(gone, guest_test::ownerPaths(o.dirs));
    CHECK(c.ok());
}

/**
 * frameeyeosc's status as the run reads it.
 * @param time its time
 * @param hold guest_hold
 * @return the status
 */
EyeStatus coreStatus(double time, bool hold) {
    EyeStatus s;
    s.present = true;
    s.running = true;
    s.time = time;
    s.tracking = true;
    s.hasRaw = s.hasSent = true;
    s.calibrationEnabled = true;
    s.relaxed = {{0.81, 0.79}};
    s.scales = {{0.93, 0.95}};
    s.squint = {{NAN, NAN}};
    s.eyeball = "in_use";
    s.hasGuestHold = true;
    s.guestHold = hold;
    return s;
}

void testWholeSession() {
    const RemoveDir tmp {tempDir()};
    const Owner o = makeOwner(tmp.path);
    const std::string root = tmp.path + "/state/frameeyeosc/guest";
    // Everything there is before (the owner's files with their bytes)
    const auto beforeAll = tree(tmp.path);

    // A guest who declines: nothing written at all
    guest_test::Run run;
    run.handOver(o.dirs, "guest-1", true);
    CHECK(run.holding() && run.stage() == guest_test::Stage::Consent);
    CHECK(run.ownerCount() == 7u);
    run.cancel();
    CHECK(!run.holding() && run.stage() == guest_test::Stage::Closed);
    CHECK(tree(tmp.path) == beforeAll);
    CHECK(!there(root));

    // The whole session
    SAME(guest_test::nextLabel(root), "guest-1");
    run.handOver(o.dirs, " guest-1\n", true);
    SAME(run.label(), "guest-1");
    guest_test::Snapshot snap;
    snap.appVersion = "0.11.0-test";
    snap.eyecamRec = "0123abcd";
    snap.gazeSource = "eyeball";
    snap.eyeballInput = "glint";
    snap.cameraLids = true;
    snap.trackerRate = 90;
    snap.cameraFps = 90;
    snap.ipdMm = 63.5;
    std::string error;
    CHECK(run.begin(root, kNow, snap, error));
    CHECK(run.holding() && run.stage() == guest_test::Stage::Running);
    const std::string dir = run.dir();
    CHECK(dir.compare(0, root.size() + 7, root + "/guest_") == 0);
    CHECK(there(dir + "/at_start/config.json") && there(dir + "/at_start/eyecam_settings.json"));
    SAME(readFile(dir + "/at_start/config.json"), readFile(o.dirs.configDir + "/config.json"));
    CHECK(guest_test::parseInfo(readFile(dir + "/info.txt")).result == "running");

    // eyecam-rec's recording of it, in its own folder
    const std::string rec = o.eyecamHome + "/rec_2026-12-08_10-20-31";
    writeFile(rec + "/frames.csv", "t\n");
    writeFile(rec + "/eye_L.raw", std::string(1000, 'x'));

    guest_test::Session session;
    double now = 100.0;
    session.start(now, kNow, true, true);
    double coreTime = kNow;
    runSession(session, now, NAN, 5.0, true, [&](const guest_test::Tick& tick) {
        // (frameeyeosc's status ten times a second)
        if (static_cast<int>(now * 90) % 9 == 0) {
            coreTime += 0.1;
            run.status(coreStatus(coreTime, true), coreTime, tick.step);
        }
    });
    CHECK(session.view().phase == Phase::Done);
    CHECK(run.finish(session.view(), session.rows(), session.shownAt(), session.shownUnix(), session.startedAt(),
                     "eyes_2026-12-08_10-20-30.csv", error));
    CHECK(run.owner().ok());
    CHECK(run.stage() == guest_test::Stage::Finished && !run.holding());
    // (the owner's files again once frameeyeosc's hold is over: not yet)
    CHECK(run.awaitingRelease());
    SAME(guest_test::parseInfo(readFile(dir + "/info.txt")).ownerAtRelease, "waiting for the headset to come off");
    // The video moved in once eyecam-rec ended it
    SAME(run.videoEnded(o.eyecamHome, rec, "", ""), "video/rec_2026-12-08_10-20-31");
    CHECK(!there(rec) && there(dir + "/video/rec_2026-12-08_10-20-31/eye_L.raw"));

    // The owner's files byte for byte as they were, nothing new or gone outside the session's folder
    std::vector<std::pair<std::string, std::string>> outside;
    for (const auto& entry : tree(tmp.path)) {
        if (entry.first.compare(0, 23, "state/frameeyeosc/guest") == 0) continue;
        outside.push_back(entry);
    }
    std::vector<std::pair<std::string, std::string>> expected;
    for (const auto& entry : beforeAll) {
        // (the recording eyecam-rec made during it was moved into the session)
        expected.push_back(entry);
    }
    CHECK(outside == expected);
    for (const auto& entry : outside) {
        if (entry.first.find("eyecam/rec_") != std::string::npos) CHECK(false);
    }

    // The session's files
    for (const char* name : {"info.txt", "guest.json", "steps.csv", "samples.csv", "core.csv"}) {
        CHECK(there(dir + "/" + name));
    }
    const guest_test::Info info = guest_test::parseInfo(readFile(dir + "/info.txt"));
    SAME(info.label, "guest-1");
    SAME(info.result, "done");
    SAME(info.coreHold, "yes");
    SAME(info.ownerFiles, "same (7)");
    CHECK(info.ownerLines.size() == 7u);
    SAME(info.relaxedStart, "0.8100 0.7900");
    SAME(info.relaxedEnd, info.relaxedStart);
    SAME(info.video, "video/rec_2026-12-08_10-20-31");
    SAME(info.eyeLog, "eyes_2026-12-08_10-20-30.csv");
    SAME(info.gazeSource, "eyeball");
    SAME(info.eyecamRec, "0123abcd");
    CHECK(info.stepsDone == info.stepCount && info.stepCount == static_cast<int>(guest_test::steps(true).size()));
    const std::string core = readFile(dir + "/core.csv");
    CHECK(core.compare(0, std::strlen(guest_test::coreCsvHeader()), guest_test::coreCsvHeader()) == 0);
    CHECK(std::count(core.begin(), core.end(), '\n') > 1000);
    CHECK(core.find(",in_use,") != std::string::npos);

    // The hold over (the headset taken off): the owner's files the same again, once
    CHECK(run.releaseCheck(error).ok() && !run.awaitingRelease());
    SAME(guest_test::parseInfo(readFile(dir + "/info.txt")).ownerAtRelease, "same (7)");
    CHECK(guest_test::parseInfo(readFile(dir + "/info.txt")).ownerReleaseLines.empty());
    CHECK(run.releaseCheck(error).ok());

    // The list, the next label, deleting
    std::vector<guest_test::Entry> list = guest_test::list(root);
    CHECK(list.size() == 1u && list[0].video && list[0].info.label == "guest-1" && list[0].bytes > 1000);
    SAME(guest_test::nextLabel(root), "guest-2");
    CHECK(!guest_test::removeSession(root, "../config", error));
    CHECK(!guest_test::removeSession(root, "guest_2026-01-01_00-00-00", error));
    CHECK(guest_test::removeSession(root, list[0].name, error));
    CHECK(!there(dir));
    CHECK(guest_test::list(root).empty());
    // ...and still nothing else touched
    outside.clear();
    for (const auto& entry : tree(tmp.path)) {
        if (entry.first.compare(0, 23, "state/frameeyeosc/guest") == 0) continue;
        outside.push_back(entry);
    }
    CHECK(outside == expected);

    // frameeyeosc that never said it held the learning, an owner's file changed during it: both said
    guest_test::Run second;
    second.handOver(o.dirs, "", false);
    CHECK(second.begin(root, kNow + 1000, snap, error));
    EyeStatus old = coreStatus(kNow + 1000, false);
    old.hasGuestHold = false;
    second.status(old, kNow + 1000, 0);
    writeFile(o.dirs.configDir + "/eyeball_map", "version 2\nleft 0 0 0\n");
    guest_test::Session quick;
    now = 100.0;
    quick.start(now, kNow + 1000, false, false);
    runSession(quick, now, 30.0, 0.0, true, [](const guest_test::Tick&) {});
    CHECK(second.finish(quick.view(), quick.rows(), quick.shownAt(), quick.shownUnix(), quick.startedAt(),
                        "none: test", error));
    CHECK(!second.owner().ok() && second.owner().changed.size() == 1u);
    SAME(second.videoEnded(o.eyecamHome, "", "eyecam-rec not running", ""), "none: eyecam-rec not running");
    const guest_test::Info info2 = guest_test::parseInfo(readFile(second.dir() + "/info.txt"));
    SAME(info2.ownerFiles, "CHANGED (1 of 7)");
    SAME(info2.coreHold, "no (a frameeyeosc without guest_hold)");
    SAME(info2.result, "stopped");
    // A recording that isn't eyecam-rec's own folder is never moved
    guest_test::Run third;
    third.handOver(o.dirs, "x", false);
    CHECK(third.begin(root, kNow + 2000, snap, error));
    const std::string elsewhere = tmp.path + "/rec_2026-12-08_10-20-31";
    std::filesystem::create_directories(elsewhere);
    CHECK(third.videoEnded(o.eyecamHome, elsewhere, "", "").compare(0, 8, "left at ") == 0);
    CHECK(there(elsewhere));
    CHECK(guest_test::parseInfo(readFile(third.dir() + "/info.txt")).videoLeft.empty());
}

/**
 * After the test: the owner's files compared again once the hold is over (a change while frameeyeosc still held it is
 * said, once), or why not; an eye video left in eyecam-rec's folder (the panel quit, eyecam-rec busy) listed with its
 * session and deleted with it, never anything else there.
 */
void testAfterTheTest() {
    const RemoveDir tmp {tempDir()};
    const Owner o = makeOwner(tmp.path);
    const std::string root = tmp.path + "/state/frameeyeosc/guest";
    guest_test::Snapshot snap;
    snap.gazeSource = "pupil";
    std::string error;
    // (returns the eye video's folder as the test's view had it: main.cpp's guestVideoDir)
    const auto runOne = [&](guest_test::Run& run, double at, const std::string& videoDir) -> std::string {
        run.handOver(o.dirs, "g", false);
        CHECK(run.begin(root, at, snap, error));
        guest_test::Session s;
        double now = 100.0;
        s.start(now, at, false, false);
        if (!videoDir.empty()) {
            s.setVideo(guest_test::VideoState::On);
            s.setVideoDir(videoDir);
        }
        runSession(s, now, 20.0, 0.0, true, [](const guest_test::Tick&) {});
        CHECK(run.finish(s.view(), s.rows(), s.shownAt(), s.shownUnix(), s.startedAt(), "none: test", error));
        return s.view().videoDir;
    };

    // A setting written after the test while frameeyeosc still held the learning (the guest at the panel): said at the
    // release, with the file
    guest_test::Run run;
    runOne(run, kNow, "");
    CHECK(run.owner().ok() && run.awaitingRelease());
    writeFile(o.dirs.configDir + "/config.json", "{\n  \"gaze_source\": \"valve\"\n}\n");
    const guest_test::OwnerCheck c = run.releaseCheck(error);
    CHECK(!c.ok() && c.changed.size() == 1u && c.changed[0] == o.dirs.configDir + "/config.json");
    guest_test::Info info = guest_test::parseInfo(readFile(run.dir() + "/info.txt"));
    SAME(info.ownerAtRelease, "CHANGED (1 of 7)");
    CHECK(info.ownerReleaseLines.size() == 1u && info.ownerReleaseLines[0] == "CHANGED " + o.dirs.configDir + "/config.json");
    // (the test's own comparison stays as it was at its end)
    SAME(info.ownerFiles, "same (7)");
    CHECK(!run.awaitingRelease());
    // ...the panel quitting before the headset came off: said instead
    guest_test::Run quit;
    runOne(quit, kNow + 100, "");
    quit.releaseNotChecked("the panel quit before the headset was off for 5 s");
    SAME(guest_test::parseInfo(readFile(quit.dir() + "/info.txt")).ownerAtRelease,
         "not checked: the panel quit before the headset was off for 5 s");
    CHECK(!quit.awaitingRelease());
    // ...a guest who declined: nothing to check, nothing written
    guest_test::Run declined;
    declined.handOver(o.dirs, "g", false);
    declined.cancel();
    CHECK(!declined.awaitingRelease() && declined.releaseCheck(error).ok());

    // The eye video left in eyecam-rec's folder: the panel quit before it was moved in (finish knew its folder)
    const std::string rec = o.eyecamHome + "/rec_2026-12-08_11-00-00";
    writeFile(rec + "/eye_L.raw", std::string(5000, 'x'));
    // (another recording there, and a link that looks like one: never touched)
    const std::string other = o.eyecamHome + "/rec_2026-12-08_09-00-00";
    writeFile(other + "/eye_L.raw", "keep");
    const std::string target = tmp.path + "/precious";
    writeFile(target + "/file", "keep");
    const std::string link = o.eyecamHome + "/rec_2026-12-08_12-00-00";
    std::filesystem::create_directory_symlink(target, link);
    CHECK(guest_test::isEyecamRecording(o.eyecamHome, rec) && guest_test::isEyecamRecording(o.eyecamHome, other));
    CHECK(!guest_test::isEyecamRecording(o.eyecamHome, link) && !guest_test::isEyecamRecording(o.eyecamHome, target));
    CHECK(!guest_test::isEyecamRecording(o.eyecamHome, o.eyecamHome + "/contrib") &&
          !guest_test::isEyecamRecording("", rec));
    guest_test::Run left;
    runOne(left, kNow + 200, rec);
    SAME(guest_test::parseInfo(readFile(left.dir() + "/info.txt")).videoLeft, rec);
    left.videoEnded(o.eyecamHome, "", "the panel quit before it was put away: left at " + rec, rec);
    info = guest_test::parseInfo(readFile(left.dir() + "/info.txt"));
    SAME(info.videoLeft, rec);
    const std::string leftName = left.dir().substr(left.dir().find_last_of('/') + 1);
    std::vector<guest_test::Entry> list = guest_test::list(root, o.eyecamHome);
    const auto entry = std::find_if(list.begin(), list.end(),
                                    [&](const guest_test::Entry& e) { return e.name == leftName; });
    CHECK(entry != list.end() && entry->videoLeft == rec && entry->videoLeftBytes == 5000 && !entry->video);
    // (without eyecam-rec's folder given, not looked for)
    CHECK(guest_test::list(root).front().videoLeft.empty());
    // A session whose info.txt names something else as left there: listed without it, deleting leaves it
    guest_test::Run forged;
    runOne(forged, kNow + 300, "");
    forged.videoEnded(o.eyecamHome, "", "x", link);
    CHECK(guest_test::parseInfo(readFile(forged.dir() + "/info.txt")).videoLeft.empty());
    writeFile(forged.dir() + "/info.txt", readFile(forged.dir() + "/info.txt") + "video_left=" + target + "\n");
    const std::string forgedName = forged.dir().substr(forged.dir().find_last_of('/') + 1);
    CHECK(guest_test::removeSession(root, forgedName, error, o.eyecamHome));
    CHECK(there(target + "/file") && there(link) && there(other + "/eye_L.raw"));
    // Deleting the session deletes its video there too, and nothing else
    CHECK(guest_test::removeSession(root, leftName, error, o.eyecamHome));
    CHECK(!there(rec) && !there(left.dir()));
    CHECK(there(other + "/eye_L.raw") && there(target + "/file") && there(link));
    // eyecam-rec still busy 60 s after the test, the way main.cpp ends it (its guestVideoDir as where it is left):
    // still listed with the session, deleted with it
    guest_test::Run busy;
    const std::string rec3 = o.eyecamHome + "/rec_2026-12-08_14-00-00";
    writeFile(rec3 + "/eye_L.raw", std::string(300, 'x'));
    const std::string guestVideoDir = runOne(busy, kNow + 500, rec3);
    SAME(guestVideoDir, rec3);
    SAME(busy.videoEnded(o.eyecamHome, "", "eyecam-rec still busy after the test: left at " + guestVideoDir,
                         guestVideoDir),
         "none: eyecam-rec still busy after the test: left at " + rec3);
    SAME(guest_test::parseInfo(readFile(busy.dir() + "/info.txt")).videoLeft, rec3);
    const std::string busyName = busy.dir().substr(busy.dir().find_last_of('/') + 1);
    list = guest_test::list(root, o.eyecamHome);
    CHECK(std::any_of(list.begin(), list.end(), [&](const guest_test::Entry& e) {
        return e.name == busyName && e.videoLeft == rec3 && e.videoLeftBytes == 300;
    }));
    CHECK(guest_test::removeSession(root, busyName, error, o.eyecamHome));
    CHECK(!there(rec3) && there(other + "/eye_L.raw"));
    // ...eyecam-rec's folder never seen (main.cpp: nothing left to name): nothing listed
    guest_test::Run unseen;
    runOne(unseen, kNow + 600, "");
    unseen.videoEnded(o.eyecamHome, "", "eyecam-rec's folder was never seen", "");
    CHECK(guest_test::parseInfo(readFile(unseen.dir() + "/info.txt")).videoLeft.empty());

    // The owner ends the hold by hand (the left column, confirmed): said next to the release check, which still comes
    // once frameeyeosc says the hold is over
    guest_test::Run byHand;
    runOne(byHand, kNow + 700, "");
    byHand.releasedByHand(kNow + 760);
    info = guest_test::parseInfo(readFile(byHand.dir() + "/info.txt"));
    CHECK(info.ownerReleasedBy.compare(0, 46, "by hand (the owner pressed it on the panel) at") == 0);
    SAME(info.ownerAtRelease, "waiting for the headset to come off");
    CHECK(byHand.awaitingRelease() && byHand.releaseCheck(error).ok());
    info = guest_test::parseInfo(readFile(byHand.dir() + "/info.txt"));
    SAME(info.ownerAtRelease, "same (7)");
    CHECK(!info.ownerReleasedBy.empty());
    // ...not for a test already checked, nor a declined one
    byHand.releasedByHand(kNow + 800);
    guest_test::Run none;
    none.handOver(o.dirs, "g", false);
    none.cancel();
    none.releasedByHand(kNow + 800);
    CHECK(none.dir().empty());
    // Without one by hand, nothing about it in info.txt
    CHECK(guest_test::parseInfo(readFile(run.dir() + "/info.txt")).ownerReleasedBy.empty());

    // A video moved in after all: nothing left
    guest_test::Run moved;
    const std::string rec2 = o.eyecamHome + "/rec_2026-12-08_13-00-00";
    writeFile(rec2 + "/eye_L.raw", "x");
    runOne(moved, kNow + 400, rec2);
    SAME(moved.videoEnded(o.eyecamHome, rec2, "", ""), "video/rec_2026-12-08_13-00-00");
    CHECK(guest_test::parseInfo(readFile(moved.dir() + "/info.txt")).videoLeft.empty());
}

/** What the panel still takes while the owner's learning is held: the guest test, the tabs and pages; nothing that
 *  writes the owner's setup. */
void testHeldButtons() {
    using guest_test::allowedWhileHeld;
    for (const PanelAction a :
         {PanelAction::None, PanelAction::Tab, PanelAction::Quit, PanelAction::GuestClose, PanelAction::GuestAgree,
          PanelAction::GuestDecline, PanelAction::GuestStop, PanelAction::GuestDeleteConfirm, PanelAction::AdvancedPage,
          PanelAction::LidsPage, PanelAction::DiagOpen, PanelAction::HistoryOpen, PanelAction::PreviewOpen,
          PanelAction::IntroClose, PanelAction::KeypadCancel, PanelAction::MeasureClose, PanelAction::GuestReleaseAsk,
          PanelAction::GuestReleaseCancel, PanelAction::GuestReleaseConfirm}) {
        CHECK(allowedWhileHeld(a));
    }
    // The eye fit and re-centering, the eye cameras' calibration and relearning (eyecam's calib.json), every setting
    // (config.json), the eye cameras' settings, the other checks and recordings, deleting data
    for (const PanelAction a :
         {PanelAction::FitStart, PanelAction::FitCenter, PanelAction::FitReset, PanelAction::FitCenterClear,
          PanelAction::SetAutoRecenter, PanelAction::EyecamCalib, PanelAction::EyecamRelearn, PanelAction::EyecamStart,
          PanelAction::EyecamStop, PanelAction::EyecamSensitivity, PanelAction::EyecamLidVeto, PanelAction::EyecamSource,
          PanelAction::SetBool, PanelAction::SetInteger, PanelAction::Step, PanelAction::SetNumber,
          PanelAction::NumberSlider, PanelAction::SetGazeSource, PanelAction::SetLidWiden, PanelAction::LidPreset,
          PanelAction::Preset, PanelAction::ResetAll, PanelAction::CalibrationReset, PanelAction::ScaleAuto,
          PanelAction::SetOutput, PanelAction::Language, PanelAction::GazeScaleLink, PanelAction::KeypadOk,
          PanelAction::HostEnter, PanelAction::PortEnter, PanelAction::ExtraSave, PanelAction::ExtraSend,
          PanelAction::RecordToggle, PanelAction::MeasureStart, PanelAction::SlipStart, PanelAction::ReseatStart,
          PanelAction::ContribStart, PanelAction::DataDeleteConfirm, PanelAction::EyeRateSet,
          PanelAction::PromptYes, PanelAction::UpdateInstall, PanelAction::AutostartOn}) {
        CHECK(!allowedWhileHeld(a));
    }
}

/**
 * Rows for the own maps' test: every dot step of the plan gets 30 counted samples (the others none). Valve reads each
 * dot through a bent, shifted calibration (another wearer's); each eye camera's pupil sits in its picture by a linear
 * function of the dot's direction, the left one 1.5 px off in the held-out rounds' rows when `drift` (a slip).
 * @param plan the steps
 * @param drift move the left pupil in the test block
 * @return the rows
 */
std::vector<guest_test::Row> ownRows(const std::vector<Step>& plan, bool drift) {
    std::vector<guest_test::Row> rows;
    double t = 1000.0;
    for (size_t i = 0; i < plan.size(); ++i) {
        const Step& step = plan[i];
        if (step.kind != StepKind::Dot) continue;
        for (int k = 0; k < 30; ++k) {
            guest_test::Row row;
            row.at = t;
            row.step = static_cast<int>(i);
            row.counted = true;
            row.sample = sampleFor(t, &step, k, false);
            double target[2];
            gaze_measure::targetGaze(gaze_measure::Position {step.yawDeg, step.pitchDeg}, target);
            // Valve: 0.8 of the way, 15 degrees low, its sides bent
            row.sample.valve[0] = static_cast<float>((0.8 * target[0] + 0.004 * target[0] * target[0]) / 45.0);
            row.sample.valve[1] = static_cast<float>((0.7 * target[1] - 15.0) / 45.0);
            const double slip = drift && step.block == Block::Test ? 1.5 : 0.0;
            row.sample.raw.eye[0].pupilX = static_cast<float>(210.0 + 3.5 * target[0] + 0.3 * target[1] + slip);
            row.sample.raw.eye[0].pupilY = static_cast<float>(190.0 - 3.0 * target[1]);
            row.sample.raw.eye[1].pupilX = static_cast<float>(185.0 + 3.2 * target[0]);
            row.sample.raw.eye[1].pupilY = static_cast<float>(205.0 - 2.8 * target[1] + 0.2 * target[0]);
            rows.push_back(row);
            t += 1.0 / 90.0;
        }
    }
    return rows;
}

void testOwnMaps() {
    // The guest's own maps: Valve's bent calibration and the pupils both map back onto the dots, while the owner's
    // camera source (no maps here) has no score
    const std::vector<Step>& plan = guest_test::steps(false);
    guest_test::Result r = guest_test::score(plan, ownRows(plan, false));
    CHECK(std::isnan(r.cameraTest));
    CHECK(r.valveTest > 10.0);
    CHECK(r.ownValve.fitPlaces == 9 && r.ownValve.fitSteps == 27 && r.ownValve.testRounds == 2);
    CHECK(r.ownValve.test < 0.05 && r.ownValve.fitRms < 0.05);
    CHECK(r.ownEye[0].test < 0.01 && r.ownEye[1].test < 0.01 && r.ownCamera.test < 0.01);
    CHECK(r.ownCamera.testRounds == 2 && r.ownCamera.fitPlaces == 9);
    // A pupil 1.5 px off in the held-out rounds: the left eye about 0.43 degrees off (3.5 px a degree), both eyes half
    guest_test::Result drift = guest_test::score(plan, ownRows(plan, true));
    CHECK(drift.ownEye[0].test > 0.35 && drift.ownEye[0].test < 0.5);
    CHECK(drift.ownCamera.test > 0.17 && drift.ownCamera.test < 0.25);
    CHECK(drift.ownEye[1].test < 0.01);
    // Without the left pupil at two places of the fit rounds: no left map (7 places), so no camera score either
    std::vector<guest_test::Row> rows = ownRows(plan, false);
    for (guest_test::Row& row : rows) {
        const Step& step = plan[row.step];
        if (step.block == Block::Fit && (step.place == 5 || step.place == 8)) row.sample.raw.eye[0].pupil = false;
    }
    guest_test::Result missing = guest_test::score(plan, rows);
    CHECK(missing.ownEye[0].fitPlaces == 7 && std::isnan(missing.ownEye[0].test) && std::isnan(missing.ownCamera.test));
    CHECK(missing.ownEye[1].test < 0.01 && missing.ownValve.test < 0.05);
    // guest.json carries them
    guest_test::View view;
    view.result = r;
    std::vector<double> none(plan.size(), NAN);
    const std::string json = guest_test::recordJson(view, ownRows(plan, false), none, none, 0.0, r);
    JsonValue root;
    std::string error;
    CHECK(parseJson(json, root, error));
    const JsonValue* summary = root.get("summary");
    CHECK(summary != nullptr && summary->get("own_camera_test_deg") != nullptr &&
          summary->get("own_valve_test_deg") != nullptr);
    const JsonValue* own = root.get("own");
    CHECK(own != nullptr && own->get("left") != nullptr && own->get("camera") != nullptr);
}

}  // namespace

int main() {
    testPlan();
    testRun();
    testOwnMaps();
    testLabelsAndNames();
    testOwnerFiles();
    testWholeSession();
    testAfterTheTest();
    testHeldButtons();
    if (gFailures > 0) {
        std::fprintf(stderr, "%d check(s) failed\n", gFailures);
        return 1;
    }
    std::printf("guest-test: all checks passed\n");
    return 0;
}

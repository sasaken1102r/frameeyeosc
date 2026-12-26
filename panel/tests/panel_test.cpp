// Tests for the Eyelids and eye cameras tabs as drawn (案E): which buttons they offer for each source of the eyelids
// (the widening slider's routing, its three sub-tabs each with its own controls inside the card and remembered while
// other tabs show, the sensitivity slider moved off the eye cameras page)
// and a setting's slider let go of, the setup's (3) with a pupil not found, and a calibration that went through without
// one eye, the Advanced tab's sub-tabs (switching, remembered while other tabs show, the update notice to "Version",
// the diagnostics from the eye cameras tab back to "Having trouble"), its pages fitting, the records (the newest three,
// one open, all of them scrolled: kept within the list, ▲ / ▼, only what shows can be pressed) and the failure screens'
// bar, the Eye fit tab while a fit runs (only "Stop" and the tabs), the icons in texts (measured and drawn in their
// own boxes, never starting a line, cut whole), and the other Frame apps (the row at the bottom of "Version" and its
// count, the list's rows by state, the confirmation's command and buttons, scrolling), and the eye preview (its button
// in the left column, alone or beside a notice; its sheet's buttons, what closes it, freeze, without the cameras), and
// "Help train the AI" (its row on Debug tools, each screen's buttons, its recording, the delete's confirmation), and the
// eye cameras page's "How the video is taken" card (its choices and the tool's Konsole button in each state, inside
// the card in both languages), and the Output tab's "Other apps" (its sub-tabs, the list, the add / change flow pressed
// through, each screen's buttons pressed in turn, frameeyeosc's reasons in words), and the port's keypad (the main
// port row's and step 3's). Built
// with the panel as panel-test (it renders offscreen with the panel's fonts) and
// run after it is built; exits non-zero on failure.
#include "config.h"
#include "draw.h"
#include "frame_apps.h"
#include "host_entry.h"
#include "i18n.h"
#include "icons.h"
#include "model.h"
#include "panel.h"
#include "setup_tools.h"
#include "target.h"
#include "text_layout.h"

#include <cairo.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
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

/** Where the eyelids come from in a test. */
enum class Lids { Valve, Both, Left, Saturated };

/**
 * A model: frameeyeosc running with the eyelids from there, eyecam-rec set up and idle (unless not).
 * @param lids where the eyelids come from
 * @param eyecam eyecam-rec runs and is set up (the eye cameras tab shows its page)
 * @return the model
 */
PanelModel modelWith(Lids lids, bool eyecam = true) {
    PanelModel m;
    m.config.exists = true;
    m.config.root.type = JsonValue::Type::Object;
    EyeStatus& s = m.status;
    s.present = s.running = true;
    s.camera.known = true;
    s.camera.present = lids != Lids::Valve && lids != Lids::Saturated;
    // (calibrated for this wear and the user, the levels learnt: the cameras measure the eyelids, cameraHalfLids)
    s.camera.calibState = 7;
    s.camera.used[0] = lids == Lids::Both || lids == Lids::Left;
    s.camera.used[1] = lids == Lids::Both;
    s.opennessSaturated = lids == Lids::Saturated;
    if (eyecam) {
        eyecam::Status& e = m.eyecam.status;
        e.present = true;
        e.state = eyecam::State::Idle;
        e.stateText = "idle";
        e.hasSetupDone = e.setupDone = true;
        e.hasBuffers = true;
        e.calibState = eyecam::kCalibWearBit | eyecam::kCalibAutoBit;  // calibrated: the user's can run too
        e.autoGrab = "ok";
        e.hasWidenSensitivity = true;
        e.widenSensitivity = 0.5;
        e.fpsL = e.fpsR = NAN;
        m.eyecam.visible = true;
        m.eyecam.password = eyecam::PasswordState::Set;
    }
    return m;
}

/**
 * The usable buttons with this action (and key) as last drawn.
 * @param panel the panel
 * @param action the action
 * @param key the key (nullptr = any)
 * @return them
 */
std::vector<EyePanel::HitArea> hits(const EyePanel& panel, PanelAction action, const char* key = nullptr) {
    std::vector<EyePanel::HitArea> found;
    for (const EyePanel::HitArea& area : panel.hitAreas()) {
        if (area.hit.action != action) continue;
        if (key != nullptr && (area.hit.key == nullptr || std::string(area.hit.key) != key)) continue;
        found.push_back(area);
    }
    return found;
}

/**
 * Whether a usable tab button to this tab was drawn (outside the tab row).
 * @param panel the panel
 * @param tab the tab
 * @return true if there is one below the tab row
 */
bool pointsTo(const EyePanel& panel, PanelTab tab) {
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
        if (area.hit.arg == static_cast<int>(tab) && area.y > 100) return true;
    }
    return false;
}

void testWidenRouting(const FontSet& fonts) {
    // The cameras on both eyes: their sensitivity, no lid_widen stops
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Lids);
        panel.render(modelWith(Lids::Both));
        CHECK(hits(panel, PanelAction::EyecamSensitivity).size() == 1);
        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
        CHECK(!pointsTo(panel, PanelTab::Eyecam));
    }
    // One eye: still the sensitivity (the Valve eye's level goes with it, in the loop)
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Lids);
        panel.render(modelWith(Lids::Left));
        CHECK(hits(panel, PanelAction::EyecamSensitivity).size() == 1);
        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
    }
    // ...but an eyecam-rec without widen_sensitivity can't be moved
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Lids);
        PanelModel m = modelWith(Lids::Both);
        m.eyecam.status.hasWidenSensitivity = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
    }
    // Valve's values (the eye cameras in use, neither eye on them now): lid_widen's four stops side by side
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Lids);
        panel.render(modelWith(Lids::Valve));
        const std::vector<EyePanel::HitArea> stops = hits(panel, PanelAction::SetLidWiden, key::kLidWiden);
        CHECK(stops.size() == 4);
        for (size_t i = 0; i < stops.size(); ++i) {
            CHECK(stops[i].hit.arg == static_cast<int>(i));
            if (i > 0) CHECK(std::fabs(stops[i - 1].x + stops[i - 1].w - stops[i].x) < 1e-6);
        }
        CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
        // ...locked on frameeyeosc's command line: none
        PanelModel locked = modelWith(Lids::Valve);
        locked.status.locked.push_back(key::kLidWiden);
        panel.render(locked);
        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
    }
    // A SteamOS that caps openness, no camera: greyed (nothing to press), the way to the eye cameras instead
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Lids);
        PanelModel m = modelWith(Lids::Saturated);
        m.eyecam.status.hasSetupDone = true;
        m.eyecam.status.setupDone = false;  // not set up yet
        panel.render(m);
        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
        CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
        CHECK(pointsTo(panel, PanelTab::Eyecam));
        // ...without eyecam-rec (no eye cameras tab) no button to it
        panel.render(modelWith(Lids::Saturated, false));
        CHECK(!pointsTo(panel, PanelTab::Eyecam));
        // ...with one camera eye, the slider drives the cameras again
        PanelModel left = modelWith(Lids::Left);
        left.status.opennessSaturated = true;
        panel.render(left);
        CHECK(hits(panel, PanelAction::EyecamSensitivity).size() == 1);
    }
}

void testRelearnButton(const FontSet& fonts) {
    // "Relearn my eyes" at the right of the eye cameras' state row: usable while eyecam-rec reads the cameras live
    // with the eye video and the cameras drive the eyelids (or learn to)
    EyePanel panel(fonts);
    PanelModel m = modelWith(Lids::Both);
    panel.setTab(PanelTab::Eyecam);
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamRelearn).empty());  // not live yet
    eyecam::Status& e = m.eyecam.status;
    e.live = e.locked = true;
    e.hasBaseline = true;
    e.baseline = "ready";
    panel.render(m);
    const std::vector<EyePanel::HitArea> relearn = hits(panel, PanelAction::EyecamRelearn);
    CHECK(relearn.size() == 1);
    // ...on the card, within the panel's right edge, at the state row (above the calibration buttons)
    const std::vector<EyePanel::HitArea> calib = hits(panel, PanelAction::EyecamCalib);
    if (relearn.size() == 1 && !calib.empty()) {
        CHECK(relearn[0].x + relearn[0].w <= panel.width() && relearn[0].y + relearn[0].h <= calib[0].y);
    }
    // While learning (the countdown in the pill) it can be pressed again; not while a command waits, nor with the
    // cameras unused, camera_lids off or no eye video
    e.baseline = "warming";
    e.warmupRemainingS = 12;
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamRelearn).size() == 1);
    m.eyecam.busy = true;
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamRelearn).empty());
    m.eyecam.busy = false;
    e.locked = false;
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamRelearn).empty());
    e.locked = true;
    PanelModel valve = modelWith(Lids::Valve);
    valve.eyecam.status = e;
    valve.status.camera.calibState = 5;
    panel.render(valve);
    CHECK(hits(panel, PanelAction::EyecamRelearn).empty());
    // The model's rule: the cameras in use, or learning to
    CHECK(relearnUse(CameraUse::Both) && relearnUse(CameraUse::Left) && relearnUse(CameraUse::Right) &&
          relearnUse(CameraUse::Warming));
    for (CameraUse other : {CameraUse::Unknown, CameraUse::Off, CameraUse::NotCalibrated, CameraUse::NoCamera,
                            CameraUse::Error, CameraUse::Valve}) {
        CHECK(!relearnUse(other));
    }
}

void testSliderMoved(const FontSet& fonts) {
    // The eye cameras' page: no sensitivity slider any more, a pointer to the Eyelids tab instead
    EyePanel panel(fonts);
    const PanelModel m = modelWith(Lids::Both);
    panel.setTab(PanelTab::Eyecam);
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
    const std::vector<EyePanel::HitArea> pointer = hits(panel, PanelAction::LidsPage);
    CHECK(pointer.size() == 1 && pointer[0].hit.arg == static_cast<int>(LidsPage::Look));
    CHECK(hits(panel, PanelAction::SetBool, key::kCameraLids).empty());  // the switch is on the Basic tab now
    CHECK(hits(panel, PanelAction::EyecamCalib).size() == 2);
    // ...the pointer goes there, to "Look" where the slider is (also when another sub-tab was open last)
    panel.setLidsPage(LidsPage::Fine);
    if (pointer.size() == 1) {
        panel.pointerDown(pointer[0].x + pointer[0].w / 2, pointer[0].y + pointer[0].h / 2, 0.0);
        panel.pointerUp();
    }
    CHECK(panel.tab() == PanelTab::Lids && panel.lidsPage() == LidsPage::Look);
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamSensitivity).size() == 1);
}

void testNumberSlider(const FontSet& fonts) {
    // lid_sync's slider: pressed, dragged and let go of gives its value once, on its step grid
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Lids);
    const PanelModel m = modelWith(Lids::Valve, false);
    panel.render(m);
    const std::vector<EyePanel::HitArea> sliders = hits(panel, PanelAction::NumberSlider, key::kLidSync);
    CHECK(sliders.size() == 1);
    if (sliders.size() != 1) return;
    const EyePanel::HitArea& area = sliders[0];
    std::string name;
    double value = 0.0;
    CHECK(!panel.takeNumberSlider(name, value));
    panel.pointerDown(area.x + 18 + 2, area.y + area.h / 2, 0.0);  // the track's left end: 0
    panel.pointerMove(area.x + area.w - 18 - 2, area.y + area.h / 2);  // dragged to the right end: 1
    panel.pointerUp();
    CHECK(panel.takeNumberSlider(name, value));
    CHECK(name == key::kLidSync);
    CHECK(std::fabs(value - 1.0) < 1e-9);
    CHECK(!panel.takeNumberSlider(name, value));
    // ...a point near the middle snaps onto the 0.05 grid
    panel.pointerDown(area.x + area.w * 0.513, area.y + area.h / 2, 0.0);
    panel.pointerUp();
    CHECK(panel.takeNumberSlider(name, value));
    CHECK(std::fabs(value / 0.05 - std::round(value / 0.05)) < 1e-6 && value > 0.4 && value < 0.6);
    // ...locked: no slider to press
    PanelModel locked = m;
    locked.status.locked.push_back(key::kLidSync);
    panel.render(locked);
    CHECK(hits(panel, PanelAction::NumberSlider).empty());
}

}  // namespace

void testPupilBitsRow(const FontSet& fonts) {
    // The Output tab's "How the avatar takes pupils": five usable segments where the pupils go straight to VRChat
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Output);
    const auto segments = [&](PanelModel m) {
        panel.render(m);
        return hits(panel, PanelAction::SetInteger, key::kPupilBits);
    };
    PanelModel direct = modelWith(Lids::Both);
    std::vector<EyePanel::HitArea> found = segments(direct);
    CHECK(found.size() == 5);
    for (size_t i = 0; i < found.size(); ++i) CHECK(found[i].hit.arg == static_cast<int>(i));
    PanelModel livelink = direct;
    livelink.config.root.set(key::kOutput, JsonValue::makeString(kOutputLivelink));
    CHECK(segments(livelink).size() == 5);
    // Greyed (drawn, nothing to press): LiveLink without "Send pupils straight to VRChat", or the cameras off
    PanelModel pupilsOff = livelink;
    pupilsOff.config.root.set(key::kPupilsToVrchat, JsonValue::makeBool(false));
    CHECK(segments(pupilsOff).empty());
    CHECK(hits(panel, PanelAction::SetBool, key::kPupilsToVrchat).size() == 2);
    PanelModel camerasOff = direct;
    camerasOff.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
    CHECK(segments(camerasOff).empty());
    // Not there: without the eye cameras; locked: nothing to press
    CHECK(segments(modelWith(Lids::Valve, false)).empty());
    PanelModel locked = direct;
    locked.status.locked.push_back(key::kPupilBits);
    CHECK(segments(locked).empty());
    // The other VRChat rows are still all there above it
    panel.render(direct);
    CHECK(hits(panel, PanelAction::SetBool, key::kNativeEyes).size() == 2);
    CHECK(hits(panel, PanelAction::SetActiveType).size() == 3);
}

/**
 * Whether the screen as last drawn offers a way out: a usable control besides the tab row (the tab buttons are at the
 * top; the left column's card to a tab counts).
 * @param panel the panel
 * @return true if there is one
 */
bool hasWayOut(const EyePanel& panel) {
    for (const EyePanel::HitArea& area : panel.hitAreas()) {
        // (the eye preview's button in the left column is always there: not a way out of the tab)
        if (area.hit.action == PanelAction::PreviewOpen) continue;
        if (area.hit.action != PanelAction::Tab || area.y > 100) return true;
    }
    return false;
}

/**
 * eyecam-rec in a state, set up (or not) as modelWith makes it, with these fields.
 * @param state the state ("error", "calibrating", ...)
 * @param setUp setup_done
 * @return the model
 */
PanelModel eyecamIn(const char* state, bool setUp = true) {
    PanelModel m = modelWith(Lids::Both);
    eyecam::Status& e = m.eyecam.status;
    e.stateText = state;
    e.state = eyecam::parseState(state);
    e.setupDone = setUp;
    e.locked = true;  // the headset on, both eyes seen (the setup's (3) waits for that, with nothing else to press)
    return m;
}

void testErrorBack(const FontSet& fonts) {
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Eyecam);
    // A failed user calibration, the headset taken off since (calib_state lost bit 0): not a dead end any more. No
    // grey "Calibrate again", but this wear's calibration and "Back"
    PanelModel m = eyecamIn("error");
    m.eyecam.lastRun = eyecam::Run::CalibUser;
    m.eyecam.status.message = "右目: 下を見ても目の開きが変わっていない";
    m.eyecam.status.calibState = eyecam::kCalibAutoBit;
    panel.render(m);
    std::vector<EyePanel::HitArea> calib = hits(panel, PanelAction::EyecamCalib);
    CHECK(calib.size() == 1);
    if (calib.size() == 1) CHECK(calib[0].hit.arg == static_cast<int>(eyecam::Calib::Wear));
    CHECK(hits(panel, PanelAction::EyecamBack).size() == 1);
    // ...with bit 0 still there: the user's again, and "Back"
    m.eyecam.status.calibState = eyecam::kCalibWearBit | eyecam::kCalibAutoBit;
    panel.render(m);
    calib = hits(panel, PanelAction::EyecamCalib);
    CHECK(calib.size() == 1);
    if (calib.size() == 1) CHECK(calib[0].hit.arg == static_cast<int>(eyecam::Calib::User));
    CHECK(hits(panel, PanelAction::EyecamBack).size() == 1);
    // ..."Back" pressed (the loop calls dismissError): the page
    m.eyecam.flow.dismissError(m.eyecam.lastRun, m.eyecam.status);
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamBack).empty());
    CHECK(hits(panel, PanelAction::LidsPage).size() == 1);  // the page's pointer to the widening

    // The recording's error on the Advanced tab (at the bottom of its page): "Start again" and "Back"; after "Back",
    // "Start recording" alone
    PanelModel rec = eyecamIn("error");
    rec.eyecam.lastRun = eyecam::Run::Recording;
    rec.eyecam.status.message = "右のカメラの映像が 3 秒届きません";
    panel.setTab(PanelTab::Advanced);
    panel.setAdvPage(AdvPage::Tools);
    panel.render(rec);
    CHECK(hits(panel, PanelAction::EyecamStart).size() == 1);
    CHECK(hits(panel, PanelAction::EyecamBack).size() == 1);
    rec.eyecam.flow.dismissError(rec.eyecam.lastRun, rec.eyecam.status);
    panel.render(rec);
    CHECK(hits(panel, PanelAction::EyecamStart).size() == 1);
    CHECK(hits(panel, PanelAction::EyecamBack).empty());
}

void testPupilSetup(const FontSet& fonts) {
    // The setup's (3) with an eye's pupil not found: still pressable (the video is there), with the warning under it
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Eyecam);
    PanelModel m = eyecamIn("idle", false);
    m.eyecam.status.hasPupil = true;
    m.eyecam.status.live = true;
    m.eyecam.status.pupil[0] = 0.97;
    m.eyecam.status.pupil[1] = 0.03;
    panel.render(m);
    std::vector<EyePanel::HitArea> calib = hits(panel, PanelAction::EyecamCalib);
    CHECK(calib.size() == 1);
    if (calib.size() == 1) CHECK(calib[0].hit.arg == static_cast<int>(eyecam::Calib::Wear));
    // ...not without the video
    m.eyecam.status.locked = false;
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamCalib).empty());
}

void testSearchSetup(const FontSet& fonts) {
    // The setup's (3) while the video isn't found, for each reason eyecam-rec gives (and an older one without it):
    // nothing to press but the tabs, drawn without trouble
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Eyecam);
    for (const char* reason : {"not_worn", "no_video", "one_eye", ""}) {
        for (const Language language : {Language::Ja, Language::En}) {
            PanelModel m = eyecamIn("idle", false);
            m.language = language;
            m.eyecam.status.locked = false;
            m.eyecam.status.hasBuffers = true;
            m.eyecam.status.hasSearch = reason[0] != '\0';
            m.eyecam.status.search = reason;
            m.eyecam.status.prox = 12.0;
            panel.render(m);
            CHECK(hits(panel, PanelAction::EyecamCalib).empty());
            // Beside the reason, a way to the diagnostics page (not without one)
            CHECK(hits(panel, PanelAction::DiagOpen).size() == (reason[0] != '\0' ? 1u : 0u));
        }
    }
    // Pressed, it shows the page on the Advanced tab
    PanelModel m = eyecamIn("idle", false);
    m.eyecam.status.locked = false;
    m.eyecam.status.hasBuffers = true;
    m.eyecam.status.hasSearch = true;
    m.eyecam.status.search = "not_worn";
    panel.render(m);
    const std::vector<EyePanel::HitArea> link = hits(panel, PanelAction::DiagOpen);
    CHECK(link.size() == 1);
    if (link.empty()) return;
    const PanelHit hit = panel.pointerDown(link[0].x + link[0].w / 2, link[0].y + link[0].h / 2, 0.0);
    panel.pointerUp();
    CHECK(hit.action == PanelAction::DiagOpen);
    CHECK(panel.tab() == PanelTab::Advanced && panel.diagOpen());
    panel.render(m);
    CHECK(hits(panel, PanelAction::DiagClose).size() == 1);
}

/**
 * Press the one usable button with this action.
 * @param panel the panel (rendered)
 * @param action the action
 * @return what the press returned (action None if there is no such button)
 */
PanelHit press(EyePanel& panel, PanelAction action) {
    const std::vector<EyePanel::HitArea> found = hits(panel, action);
    if (found.size() != 1) return {};
    const PanelHit hit = panel.pointerDown(found[0].x + found[0].w / 2, found[0].y + found[0].h / 2, 0.0);
    panel.pointerUp();
    return hit;
}

/**
 * Press a usable button with this action and argument.
 * @param panel the panel (rendered)
 * @param action the action
 * @param arg its argument
 * @return what the press returned (action None if there is no such button)
 */
PanelHit pressArg(EyePanel& panel, PanelAction action, int arg) {
    for (const EyePanel::HitArea& area : hits(panel, action)) {
        if (area.hit.arg != arg) continue;
        const PanelHit hit = panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
        panel.pointerUp();
        return hit;
    }
    return {};
}

/**
 * Press a tab in the tab row.
 * @param panel the panel (rendered)
 * @param tab the tab
 */
void pressTab(EyePanel& panel, PanelTab tab) {
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
        if (area.hit.arg != static_cast<int>(tab) || area.y > 100) continue;
        panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
        panel.pointerUp();
        return;
    }
}

/**
 * Made-up records, newest first, a minute apart.
 * @param count how many
 * @return them
 */
std::vector<report::Summary> records(int count) {
    std::vector<report::Summary> list;
    for (int i = 0; i < count; ++i) {
        report::Summary s;
        s.kind = i % 3 == 0 ? report::Kind::Fit : i % 3 == 1 ? report::Kind::CalibWear : report::Kind::Recenter;
        s.result = i % 4 == 1 ? report::Result::Failed : i % 4 == 2 ? report::Result::Partial : report::Result::Ok;
        s.start = 1791287109.0 - i * 60;
        s.end = s.start + 8;
        s.brief = i % 4 == 1 ? "正面の点で視線が落ち着きませんでした" : "";
        s.reason = "理由";
        s.folder = report::folderName(s.kind, s.start);
        list.push_back(s);
    }
    return list;
}

void testWidenSwitch(const FontSet& fonts) {
    // "Widening" on the Eyelids tab's "Look": On / Off (widen), whatever drives the eyelids; Off greys the slider
    for (const Lids lids : {Lids::Valve, Lids::Saturated, Lids::Both, Lids::Left}) {
        for (const bool eyecam : {true, false}) {
            for (const Language language : {Language::Ja, Language::En}) {
                EyePanel panel(fonts);
                panel.setTab(PanelTab::Lids);
                panel.setLidsPage(LidsPage::Look);
                PanelModel m = modelWith(lids, eyecam);
                m.language = language;
                panel.render(m);
                std::vector<EyePanel::HitArea> both = hits(panel, PanelAction::SetBool, key::kWiden);
                CHECK(both.size() == 2);
                if (both.size() == 2) CHECK(both[0].hit.arg == 1 && both[1].hit.arg == 0);
                // Pressing "Off" asks for widen = false
                const PanelHit off = pressArg(panel, PanelAction::SetBool, 0);
                CHECK(off.action == PanelAction::SetBool && off.arg == 0 && std::string(off.key) == key::kWiden);
                // Off: the slider can't be moved (nothing it sets shows), the switch still can
                m.config.root.set(key::kWiden, JsonValue::makeBool(false));
                panel.render(m);
                CHECK(hits(panel, PanelAction::SetBool, key::kWiden).size() == 2);
                CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
                CHECK(hits(panel, PanelAction::SetLidWiden).empty());
                for (const EyePanel::HitArea& area : panel.hitAreas()) {
                    if (area.hit.action == PanelAction::Tab && area.y < 100) continue;
                    if (area.hit.action == PanelAction::PreviewOpen) continue;
                    CHECK(area.x >= 400 && area.y >= 110 && area.y + area.h <= 676);
                }
                // Locked by frameeyeosc's command line (--no-widen): nothing to press
                m.status.locked.push_back(key::kWiden);
                panel.render(m);
                CHECK(hits(panel, PanelAction::SetBool, key::kWiden).empty());
            }
        }
    }
}

void testLidVetoSwitch(const FontSet& fonts) {
    // "Half-shut check (AI)" on the Eyelids tab's "Look": On / Off, only with the eye cameras in use and an eyecam-rec
    // that says lid_veto; it shows what status.json says
    for (const Lids lids : {Lids::Valve, Lids::Saturated, Lids::Both, Lids::Left}) {
        for (const Language language : {Language::Ja, Language::En}) {
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Lids);
            panel.setLidsPage(LidsPage::Look);
            PanelModel m = modelWith(lids);
            m.language = language;
            // An older eyecam-rec without lid_veto: no row
            panel.render(m);
            CHECK(hits(panel, PanelAction::EyecamLidVeto).empty());
            m.eyecam.status.hasLidVeto = true;
            for (const bool on : {false, true}) {
                m.eyecam.status.lidVeto = on;
                panel.render(m);
                const std::vector<EyePanel::HitArea> both = hits(panel, PanelAction::EyecamLidVeto);
                CHECK(both.size() == 2);
                if (both.size() == 2) CHECK(both[0].hit.arg == 1 && both[1].hit.arg == 0);
                // Pressing the other choice asks eyecam-rec for it
                const PanelHit hit = pressArg(panel, PanelAction::EyecamLidVeto, on ? 0 : 1);
                CHECK(hit.action == PanelAction::EyecamLidVeto && hit.arg == (on ? 0 : 1));
                // Everything still on the page
                for (const EyePanel::HitArea& area : panel.hitAreas()) {
                    if (area.hit.action == PanelAction::Tab && area.y < 100) continue;
                    if (area.hit.action == PanelAction::PreviewOpen) continue;
                    CHECK(area.x >= 400 && area.y >= 110 && area.y + area.h <= 676);
                }
            }
            // The cameras switched off (camera_lids), or eyecam-rec gone: no row
            m.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
            panel.render(m);
            CHECK(hits(panel, PanelAction::EyecamLidVeto).empty());
            m.config.root.set(key::kCameraLids, JsonValue::makeBool(true));
            m.eyecam.visible = false;
            panel.render(m);
            CHECK(hits(panel, PanelAction::EyecamLidVeto).empty());
        }
    }
    // Not set up: no row
    PanelModel m = modelWith(Lids::Both, false);
    m.eyecam.status.hasLidVeto = true;
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Lids);
    panel.setLidsPage(LidsPage::Look);
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamLidVeto).empty());
    // Not on the other pages
    m = modelWith(Lids::Both);
    m.eyecam.status.hasLidVeto = true;
    for (const LidsPage page : {LidsPage::Blinks, LidsPage::Fine}) {
        panel.setLidsPage(page);
        panel.render(m);
        CHECK(hits(panel, PanelAction::EyecamLidVeto).empty());
    }
}

void testDiagPage(const FontSet& fonts) {
    // The Advanced tab offers it, with eyecam-rec and without
    for (const bool eyecam : {true, false}) {
        for (const Language language : {Language::Ja, Language::En}) {
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Advanced);
            PanelModel m = modelWith(Lids::Both, eyecam);
            m.language = language;
            panel.render(m);
            // First "Version" (the version history there); the diagnostics on "Having trouble"
            CHECK(panel.advPage() == AdvPage::Version);
            CHECK(hits(panel, PanelAction::HistoryOpen).size() == 1);
            CHECK(hits(panel, PanelAction::DiagOpen).empty());
            pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Trouble));
            CHECK(panel.advPage() == AdvPage::Trouble);
            panel.render(m);
            CHECK(hits(panel, PanelAction::HistoryOpen).empty());
            CHECK(press(panel, PanelAction::DiagOpen).action == PanelAction::DiagOpen);
            CHECK(panel.diagOpen() && !panel.historyOpen());
            // The page: only "Back" and the tabs
            panel.render(m);
            CHECK(hits(panel, PanelAction::DiagOpen).empty());
            CHECK(hits(panel, PanelAction::HistoryOpen).empty());
            for (const EyePanel::HitArea& area : panel.hitAreas()) {
                CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::DiagClose ||
                      area.hit.action == PanelAction::PreviewOpen);
            }
            // "Back" returns to "Having trouble"; another tab closes it too
            CHECK(press(panel, PanelAction::DiagClose).action == PanelAction::None);
            CHECK(!panel.diagOpen() && panel.tab() == PanelTab::Advanced);
            CHECK(panel.advPageShown() && panel.advPage() == AdvPage::Trouble);
            panel.render(m);
            press(panel, PanelAction::DiagOpen);
            panel.render(m);
            panel.pointerDown(0, 0, 0.0);  // (nothing there)
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
                if (area.hit.arg != static_cast<int>(PanelTab::Basic)) continue;
                panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
                panel.pointerUp();
            }
            CHECK(panel.tab() == PanelTab::Basic && !panel.diagOpen());
            panel.setTab(PanelTab::Advanced);
            CHECK(!panel.diagOpen());
        }
    }
    // The eye cameras' page: beside its "why no video" line only
    for (const char* reason : {"no_video", ""}) {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Eyecam);
        PanelModel m = eyecamIn("idle");
        m.eyecam.status.live = true;
        m.eyecam.status.locked = false;
        m.eyecam.status.hasSearch = reason[0] != '\0';
        m.eyecam.status.search = reason;
        m.status.camera.used[0] = m.status.camera.used[1] = false;
        m.status.camera.present = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::DiagOpen).size() == (reason[0] != '\0' ? 1u : 0u));
    }
}

/**
 * The Advanced tab's ▲ (-1) or ▼ (1) as last drawn.
 * @param panel the panel
 * @param direction -1 or 1
 * @param area where to write it
 * @return true if it is usable
 */
bool arrow(const EyePanel& panel, int direction, EyePanel::HitArea& area) {
    for (const EyePanel::HitArea& found : hits(panel, PanelAction::AdvancedScroll)) {
        if (found.hit.arg != direction) continue;
        area = found;
        return true;
    }
    return false;
}

/**
 * Press the Advanced tab's ▲ or ▼.
 * @param panel the panel
 * @param direction -1 or 1
 * @return true if it was there to press
 */
bool pressArrow(EyePanel& panel, int direction) {
    EyePanel::HitArea area;
    if (!arrow(panel, direction, area)) return false;
    panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
    panel.pointerUp();
    return true;
}

/**
 * The usable sub-tab buttons' pages as last drawn.
 * @param panel the panel
 * @return their args
 */
std::vector<int> subTabs(const EyePanel& panel) {
    std::vector<int> args;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::AdvancedPage)) {
        if (area.y < 200) args.push_back(area.hit.arg);
    }
    return args;
}

/**
 * The usable sub-tab buttons of the Eyelids tab as last drawn.
 * @param panel the panel
 * @return their args (the pages)
 */
std::vector<int> lidsTabs(const EyePanel& panel) {
    std::vector<int> args;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::LidsPage)) {
        if (area.y < 200) args.push_back(area.hit.arg);
    }
    return args;
}

/**
 * The image below the tabs' card (from 2 px under its edge to the bottom, right of the left column), as last drawn.
 * @param panel the panel (rendered)
 * @return its pixels
 */
std::vector<uint8_t> belowCard(EyePanel& panel) {
    const std::vector<uint8_t>& rgba = panel.toRgba();
    const size_t w = static_cast<size_t>(panel.width());
    std::vector<uint8_t> band;
    for (size_t y = 678; y < static_cast<size_t>(panel.height()); ++y) {
        const size_t from = (y * w + 410) * 4;
        band.insert(band.end(), rgba.begin() + from, rgba.begin() + (y + 1) * w * 4);
    }
    return band;
}

/**
 * Mark ③ on "Blinks & squint"'s sent eyelid bars: both values where they land, each faded while it applies to neither
 * eye, the second badge moved aside where they'd overlap, gone when off; none on "Valve eyelids".
 */
void testSnapMark(const FontSet& fonts) {
    // Eye data coming, no cameras: lid_open_snap (0.53) applies, camera_lid_open_snap (0.63) is faded. The bars run from
    // x 472 over 590 px for 0..1
    PanelModel m = modelWith(Lids::Valve, false);
    m.status.tracking = m.status.hasSent = true;
    m.status.lidsVrcft = {0.75, 0.6};
    const auto xOf = [](double value) { return std::round(472 + value * 590); };
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Lids);
    panel.setLidsPage(LidsPage::Blinks);
    panel.render(m);
    const EyePanel::SnapMark& mark = panel.snapMark();
    CHECK(mark.shown);
    CHECK(mark.x[0] == xOf(0.53) && mark.x[1] == xOf(0.63));
    CHECK(!mark.faded[0] && mark.faded[1]);
    CHECK(mark.badgeX[0] == mark.x[0] && mark.badgeX[1] == mark.x[1]);
    // ...and the row of both values under the bars, on one line, inside the page
    CHECK(hits(panel, PanelAction::Step, key::kLidOpenSnap).size() == 2);
    CHECK(hits(panel, PanelAction::Step, key::kCameraLidOpenSnap).size() == 2);
    const double rowY = hits(panel, PanelAction::Step, key::kLidOpenSnap)[0].y;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::Step, key::kCameraLidOpenSnap)) {
        CHECK(area.x + area.w <= 1154 && std::fabs(area.y - rowY) < 1e-9 && area.y + area.h <= 676);
    }
    CHECK(std::fabs(findSetting(key::kCameraLidOpenSnap)->defaultNumber - 0.63) < 1e-9);
    // The left eye on the cameras: both apply; both eyes: only the cameras' one
    PanelModel left = modelWith(Lids::Left, false);
    left.status.tracking = left.status.hasSent = true;
    panel.render(left);
    CHECK(panel.snapMark().shown && !panel.snapMark().faded[0] && !panel.snapMark().faded[1]);
    PanelModel both = modelWith(Lids::Both, false);
    both.status.tracking = both.status.hasSent = true;
    panel.render(both);
    CHECK(panel.snapMark().faded[0] && !panel.snapMark().faded[1]);
    // Close together: the second badge moves aside, its line stays where the value is
    m.config.root.set(key::kCameraLidOpenSnap, JsonValue::makeNumber(0.55));
    panel.render(m);
    CHECK(panel.snapMark().x[1] == xOf(0.55));
    CHECK(std::fabs(panel.snapMark().badgeX[1] - panel.snapMark().badgeX[0]) >= 22 - 1e-9);
    // Off (0.75): no line; the row stays (only - to press)
    m.config.root.set(key::kLidOpenSnap, JsonValue::makeNumber(0.75));
    m.config.root.set(key::kCameraLidOpenSnap, JsonValue::makeNumber(0.75));
    panel.render(m);
    CHECK(!panel.snapMark().shown && std::isnan(panel.snapMark().x[0]) && std::isnan(panel.snapMark().x[1]));
    CHECK(hits(panel, PanelAction::Step, key::kLidOpenSnap).size() == 1);
    CHECK(hits(panel, PanelAction::Step, key::kCameraLidOpenSnap).size() == 1);
    // Valve eyelids: neither the mark nor the row, and nothing below the switch that opens "Blinks & squint"
    m.config.root.set(key::kLidOpenSnap, JsonValue::makeNumber(0.53));
    m.config.root.set(key::kCameraLidOpenSnap, JsonValue::makeNumber(0.63));
    panel.setLidsPage(LidsPage::Fine);
    panel.render(m);
    CHECK(!panel.snapMark().shown && hits(panel, PanelAction::Step, key::kLidOpenSnap).empty());
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::LidsPage)) CHECK(area.y < 200);
    // Other pages: nothing
    panel.setLidsPage(LidsPage::Look);
    panel.render(m);
    CHECK(!panel.snapMark().shown);
}

/**
 * Whether two renders offer the very same buttons in the very same places.
 * @param a the buttons of one
 * @param b the other's
 * @return true if they do
 */
bool sameButtons(const std::vector<EyePanel::HitArea>& a, const std::vector<EyePanel::HitArea>& b) {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        const bool keys = (a[i].hit.key == nullptr) == (b[i].hit.key == nullptr) &&
                          (a[i].hit.key == nullptr || std::string(a[i].hit.key) == b[i].hit.key);
        if (a[i].hit.action != b[i].hit.action || a[i].hit.arg != b[i].hit.arg || !keys) return false;
        if (a[i].x != b[i].x || a[i].y != b[i].y || a[i].w != b[i].w || a[i].h != b[i].h) return false;
    }
    return true;
}

void testRemovedEyeBehavior(const FontSet& fonts) {
    // eye_behavior went in 0.10: no switch on Advanced > Version, and a config.json that still says 1 (until the panel
    // takes it out) offers the very same rows as without it, the ones v1 faded included
    PanelModel m = modelWith(Lids::Valve);
    m.config.root.set(key::kCameraLidFloor, JsonValue::makeNumber(0.25));
    PanelModel v1 = m;
    v1.config.root.set(key::kRemovedEyeBehavior, JsonValue::makeNumber(1, true));
    EyePanel panel(fonts);
    const auto same = [&]() {
        panel.render(m);
        const std::vector<EyePanel::HitArea> plain = panel.hitAreas();
        const bool snap = panel.snapMark().shown;
        panel.render(v1);
        return sameButtons(panel.hitAreas(), plain) && panel.snapMark().shown == snap;
    };
    panel.setTab(PanelTab::Advanced);
    panel.setAdvPage(AdvPage::Version);
    CHECK(same() && hits(panel, PanelAction::SetInteger).empty());
    panel.setTab(PanelTab::Lids);
    panel.setLidsPage(LidsPage::Blinks);
    CHECK(same());
    CHECK(panel.snapMark().shown && hits(panel, PanelAction::Step, key::kLidOpenSnap).size() == 2);
    CHECK(hits(panel, PanelAction::Step, key::kCameraLidOpenSnap).size() == 2);
    CHECK(hits(panel, PanelAction::Step, key::kCameraLidFloor).size() == 2);
    for (const bool independent : {false, true}) {
        m.config.root.set(key::kIndependentEyes, JsonValue::makeBool(independent));
        v1.config.root.set(key::kIndependentEyes, JsonValue::makeBool(independent));
        panel.setTab(PanelTab::Gaze);
        panel.setGazePage(GazePage::Reach);
        CHECK(same());
        CHECK(hits(panel, PanelAction::Step, key::kOwnEyeGaze).empty() == !independent);
        panel.setTab(PanelTab::Basic);
        CHECK(same());
    }
    // No row anywhere sends to the Version page any more
    for (const PanelTab tab : {PanelTab::Basic, PanelTab::Gaze, PanelTab::Lids}) {
        panel.setTab(tab);
        panel.render(v1);
        for (const EyePanel::HitArea& area : hits(panel, PanelAction::AdvancedPage)) {
            CHECK(area.hit.arg != static_cast<int>(AdvPage::Version) || area.y < 100);
        }
    }
}

void testBrowsPage(const FontSet& fonts) {
    // The Eyelids tab's "Brows": "Widen raises brows" On / Off (brow_from_widen), whatever drives the eyelids and
    // whatever "Widening" says; "Brow raise strength" (brow_strength) only while it is on
    for (const Lids lids : {Lids::Valve, Lids::Saturated, Lids::Both, Lids::Left}) {
        for (const bool eyecam : {true, false}) {
            for (const Language language : {Language::Ja, Language::En}) {
                for (const bool widen : {true, false}) {
                    EyePanel panel(fonts);
                    panel.setTab(PanelTab::Lids);
                    panel.setLidsPage(LidsPage::Brows);
                    PanelModel m = modelWith(lids, eyecam);
                    m.language = language;
                    if (!widen) m.config.root.set(key::kWiden, JsonValue::makeBool(false));
                    panel.render(m);
                    // The four sub-tabs side by side in the bar, the others pressable, in order
                    CHECK((lidsTabs(panel) == std::vector<int> {0, 1, 2}));
                    std::vector<EyePanel::HitArea> tabs;
                    for (const EyePanel::HitArea& area : hits(panel, PanelAction::LidsPage)) {
                        if (area.y < 200) tabs.push_back(area);
                    }
                    for (size_t i = 1; i < tabs.size(); ++i) CHECK(tabs[i].x >= tabs[i - 1].x + tabs[i - 1].w - 1);
                    std::vector<EyePanel::HitArea> both = hits(panel, PanelAction::SetBool, key::kBrowFromWiden);
                    CHECK(both.size() == 2);
                    if (both.size() == 2) CHECK(both[0].hit.arg == 1 && both[1].hit.arg == 0);
                    CHECK(hits(panel, PanelAction::NumberSlider, key::kBrowStrength).empty());
                    // Pressing "On" asks for brow_from_widen = true
                    const PanelHit on = pressArg(panel, PanelAction::SetBool, 1);
                    CHECK(on.action == PanelAction::SetBool && on.arg == 1 && std::string(on.key) == key::kBrowFromWiden);
                    // On: the strength's slider below it; nothing else of the Eyelids tab's here
                    m.config.root.set(key::kBrowFromWiden, JsonValue::makeBool(true));
                    panel.render(m);
                    CHECK(hits(panel, PanelAction::SetBool, key::kBrowFromWiden).size() == 2);
                    const std::vector<EyePanel::HitArea> sliders = hits(panel, PanelAction::NumberSlider, key::kBrowStrength);
                    CHECK(sliders.size() == 1);
                    if (sliders.size() == 1) CHECK(sliders[0].y > both[0].y + both[0].h + 30);
                    CHECK(hits(panel, PanelAction::SetBool, key::kWiden).empty());
                    CHECK(hits(panel, PanelAction::NumberSlider, key::kLidSync).empty());
                    CHECK(hits(panel, PanelAction::LidPreset).empty());
                    for (const EyePanel::HitArea& area : panel.hitAreas()) {
                        if (area.hit.action == PanelAction::Tab && area.y < 100) continue;
                        if (area.hit.action == PanelAction::PreviewOpen) continue;
                        CHECK(area.x >= 400 && area.y >= 110 && area.y + area.h <= 676);
                    }
                    // Locked by frameeyeosc's command line: nothing to press
                    m.status.locked.push_back(key::kBrowFromWiden);
                    m.status.locked.push_back(key::kBrowStrength);
                    panel.render(m);
                    CHECK(hits(panel, PanelAction::SetBool, key::kBrowFromWiden).empty());
                    CHECK(hits(panel, PanelAction::NumberSlider, key::kBrowStrength).empty());
                }
            }
        }
    }
    // The strength's slider gives its value on the 0.05 grid, 0..1
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Lids);
    panel.setLidsPage(LidsPage::Brows);
    PanelModel m = modelWith(Lids::Valve, false);
    m.config.root.set(key::kBrowFromWiden, JsonValue::makeBool(true));
    panel.render(m);
    const std::vector<EyePanel::HitArea> sliders = hits(panel, PanelAction::NumberSlider, key::kBrowStrength);
    CHECK(sliders.size() == 1);
    if (sliders.size() != 1) return;
    const EyePanel::HitArea& area = sliders[0];
    std::string name;
    double value = 0.0;
    panel.pointerDown(area.x + 18 + 2, area.y + area.h / 2, 0.0);
    panel.pointerUp();
    CHECK(panel.takeNumberSlider(name, value));
    CHECK(name == key::kBrowStrength && std::fabs(value) < 1e-9);
    panel.pointerDown(area.x + area.w * 0.62, area.y + area.h / 2, 0.0);
    panel.pointerUp();
    CHECK(panel.takeNumberSlider(name, value));
    CHECK(name == key::kBrowStrength && std::fabs(value / 0.05 - std::round(value / 0.05)) < 1e-6);
    CHECK(value > 0.4 && value < 0.8);
}

void testLidsPages(const FontSet& fonts) {
    // The Eyelids tab's three sub-tabs, for each source of the eyelids: each with its own controls and none of the
    // others', and nothing drawn or to press below the card
    for (const Lids lids : {Lids::Valve, Lids::Saturated, Lids::Both, Lids::Left}) {
        for (const bool eyecam : {true, false}) {
            for (const Language language : {Language::Ja, Language::En}) {
                PanelModel m = modelWith(lids, eyecam);
                m.language = language;
                // What is below the card on another tab (nothing of a tab's own reaches there)
                EyePanel basic(fonts);
                basic.render(m);
                const std::vector<uint8_t> plain = belowCard(basic);
                EyePanel panel(fonts);
                panel.setTab(PanelTab::Lids);
                for (const LidsPage page : {LidsPage::Look, LidsPage::Blinks, LidsPage::Fine, LidsPage::Brows}) {
                    panel.setLidsPage(page);
                    panel.render(m);
                    // The other three sub-tabs can be pressed
                    std::vector<int> others;
                    for (int i = 0; i < 4; ++i) {
                        if (i != static_cast<int>(page)) others.push_back(i);
                    }
                    CHECK(lidsTabs(panel) == others);
                    const bool look = page == LidsPage::Look;
                    const bool blinks = page == LidsPage::Blinks;
                    const bool fine = page == LidsPage::Fine;
                    const bool brows = page == LidsPage::Brows;
                    // Brows: raising them with widening (off by default: no strength), with the eye cameras or without
                    CHECK(hits(panel, PanelAction::SetBool, key::kBrowFromWiden).size() == (brows ? 2u : 0u));
                    CHECK(hits(panel, PanelAction::NumberSlider, key::kBrowStrength).empty());
                    // Look: the widening (whatever drives it), the smoothing presets, the sync slider
                    CHECK(hits(panel, PanelAction::LidPreset).size() == (look ? 4u : 0u));
                    // ...and widening at all (widen), with the eye cameras or without
                    CHECK(hits(panel, PanelAction::SetBool, key::kWiden).size() == (look ? 2u : 0u));
                    CHECK(hits(panel, PanelAction::NumberSlider, key::kLidSync).size() == (look ? 1u : 0u));
                    if (!look) {
                        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
                        CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
                        CHECK(!pointsTo(panel, PanelTab::Eyecam));
                    } else if (lids == Lids::Valve) {
                        // (only while the eye cameras are in use: one line about them in its place otherwise)
                        CHECK(hits(panel, PanelAction::SetLidWiden).size() == (eyecam ? 4u : 0u));
                    } else if (lids == Lids::Saturated) {
                        // One row: no slider, the way to the eye cameras while their tab is there
                        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
                        CHECK(hits(panel, PanelAction::EyecamSensitivity).empty());
                        CHECK(pointsTo(panel, PanelTab::Eyecam) == eyecam);
                    } else {
                        CHECK(hits(panel, PanelAction::SetLidWiden).empty());
                        CHECK(hits(panel, PanelAction::EyecamSensitivity).size() == (eyecam ? 1u : 0u));
                    }
                    // Blinks & squint: the hold, both eyes together, and the eyelid floor (while the eye cameras are in
                    // use; off, its minimum, by default: only + can be pressed)
                    CHECK(hits(panel, PanelAction::Step, key::kBlinkHoldMs).empty() == !blinks);
                    CHECK(hits(panel, PanelAction::Step, key::kBlinkSyncBelow).empty() == !blinks);
                    CHECK(hits(panel, PanelAction::Step, key::kCameraLidFloor).size() == (blinks && eyecam ? 1u : 0u));
                    // Valve eyelids: the scales, the two marks (no widening marks), the smoothing values, and the
                    // auto calibration for eyes without a fit, unless the cameras drive both
                    CHECK(hits(panel, PanelAction::ScaleAuto).size() == (fine ? 1u : 0u));
                    for (const char* name : {key::kLidClosed, key::kLidOpen, key::kLidMinCutoff, key::kLidBeta}) {
                        CHECK(hits(panel, PanelAction::Step, name).empty() == !fine);
                    }
                    // "Treat nearly open as open" (lid_open_snap, 0.53 by default: both ways) is on Blinks & squint,
                    // whatever drives the eyelids, with the cameras' value beside it
                    CHECK(hits(panel, PanelAction::Step, key::kLidOpenSnap).size() == (blinks ? 2u : 0u));
                    CHECK(hits(panel, PanelAction::Step, key::kCameraLidOpenSnap).size() == (blinks ? 2u : 0u));
                    const bool camerasBoth = lids == Lids::Both;
                    for (const char* name : {key::kLidWidenStart, key::kLidWide}) {
                        CHECK(hits(panel, PanelAction::Step, name).empty());
                    }
                    const bool calibration = fine && !camerasBoth;
                    CHECK(hits(panel, PanelAction::SetBool, key::kLidCalibration).size() == (calibration ? 2u : 0u));
                    // ...but without the user calibration (calib_state 5: no bit 1) Valve's values still move the
                    // eyelids between closed and open, so the auto calibration shows with the cameras on both too
                    if (fine && camerasBoth) {
                        PanelModel unmeasured = m;
                        unmeasured.status.camera.calibState = 5;
                        EyePanel other(fonts);
                        other.setTab(PanelTab::Lids);
                        other.setLidsPage(page);
                        other.render(unmeasured);
                        CHECK(hits(other, PanelAction::SetBool, key::kLidCalibration).size() == 2u);
                    }
                    // Every button besides the tab row (and the eye preview's in the left column): inside the card,
                    // from the sub-tabs down
                    for (const EyePanel::HitArea& area : panel.hitAreas()) {
                        if (area.hit.action == PanelAction::Tab && area.y < 100) continue;
                        if (area.hit.action == PanelAction::PreviewOpen) continue;
                        CHECK(area.x >= 400 && area.y >= 110 && area.y + area.h <= 676);
                    }
                    CHECK(belowCard(panel) == plain);
                }
            }
        }
    }
}

/**
 * The usable sub-tab buttons of the Gaze tab as last drawn.
 * @param panel the panel
 * @return their args (the pages)
 */
std::vector<int> gazeTabs(const EyePanel& panel) {
    std::vector<int> args;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::GazePage)) {
        if (area.y < 200) args.push_back(area.hit.arg);
    }
    return args;
}

void testGazePages(const FontSet& fonts) {
    // The Gaze tab's three sub-tabs: each with its own rows and none of the others', everything inside the card
    // (no scrolling), in both languages, with keys locked by the command line or not, one eye or both
    const char* scaleKeys[4] = {key::kGazeScaleLeft, key::kGazeScaleRight, key::kGazeScaleUp, key::kGazeScaleDown};
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool locked : {false, true}) {
            for (const bool oneEye : {false, true}) {
                PanelModel m = modelWith(Lids::Valve, false);
                m.language = language;
                if (locked) m.status.locked = {"raw", "independent_eyes", "gaze_hold_below", "gaze_scale_right"};
                if (oneEye) m.status.dominantEye = "left";
                EyePanel basic(fonts);
                basic.render(m);
                const std::vector<uint8_t> plain = belowCard(basic);
                EyePanel panel(fonts);
                panel.setTab(PanelTab::Gaze);
                for (const GazePage page : {GazePage::Motion, GazePage::Reach, GazePage::Glitch}) {
                    panel.setGazePage(page);
                    panel.render(m);
                    std::vector<int> others;
                    for (int i = 0; i < 3; ++i) {
                        if (i != static_cast<int>(page)) others.push_back(i);
                    }
                    CHECK(gazeTabs(panel) == others);
                    const bool motion = page == GazePage::Motion;
                    const bool reach = page == GazePage::Reach;
                    const bool glitch = page == GazePage::Glitch;
                    // Motion: smoothing on / off, the presets, the three values, the deadzone
                    CHECK(hits(panel, PanelAction::SetBool, key::kRaw).size() == (motion && !locked ? 2u : 0u));
                    CHECK(hits(panel, PanelAction::Preset).size() == (motion ? 3u : 0u));
                    for (const char* name : {key::kGazeMinCutoff, key::kGazeBeta, key::kGazeDCutoff, key::kGazeDeadzone}) {
                        CHECK(hits(panel, PanelAction::Step, name).empty() == !motion);
                    }
                    // Reach: the four scales at 100% (both ways), the two locks, moving the eyes separately
                    for (const char* name : scaleKeys) {
                        const bool pinned = locked && std::string(name) == key::kGazeScaleRight;
                        CHECK(hits(panel, PanelAction::Step, name).size() == (reach && !pinned ? 2u : 0u));
                    }
                    const std::vector<EyePanel::HitArea> locks = hits(panel, PanelAction::GazeScaleLink);
                    CHECK(locks.size() == (reach ? (locked ? 1u : 2u) : 0u));
                    for (const EyePanel::HitArea& area : locks) CHECK(area.w >= 44 && area.h >= 44);
                    if (reach && locked && locks.size() == 1) CHECK(locks[0].hit.arg == 1);
                    CHECK(hits(panel, PanelAction::SetBool, key::kIndependentEyes).size() == (reach && !locked ? 2u : 0u));
                    // ...and under it each eye's own gaze, nothing to press while they don't (testOwnEyeGazeRow)
                    CHECK(hits(panel, PanelAction::Step, key::kOwnEyeGaze).empty());
                    // Glitch guard: the hold, skipping unreliable gaze, the despike
                    CHECK(hits(panel, PanelAction::NumberOff, key::kGazeHoldBelow).size() ==
                          (glitch && !locked ? 1u : 0u));
                    CHECK(hits(panel, PanelAction::NumberOn, key::kGazeQualityLimit).size() == (glitch ? 1u : 0u));
                    CHECK(hits(panel, PanelAction::SetBool, key::kDespike).size() == (glitch ? 2u : 0u));
                    // Every button besides the tab row: inside the card, from the sub-tabs down; nothing below it
                    for (const EyePanel::HitArea& area : panel.hitAreas()) {
                        if (area.hit.action == PanelAction::Tab && area.y < 100) continue;
                        if (area.hit.action == PanelAction::PreviewOpen) continue;  // (the left column's)
                        CHECK(area.x >= 400 && area.y >= 110 && area.y + area.h <= 676 && area.x + area.w <= 1176);
                        if (area.hit.action == PanelAction::Step) CHECK(area.w >= 44 && area.h >= 44);
                    }
                    CHECK(belowCard(panel) == plain);
                }
            }
        }
    }
}

/** own_eye_gaze (Gaze > Reach, "Own gaze per eye", under "Move eyes separately"): − / ＋ in steps of 5 % only while
 *  the eyes move separately and it isn't locked; faded otherwise. Inside the card in both languages. */
void testOwnEyeGazeRow(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool independent : {false, true}) {
            for (const bool locked : {false, true}) {
                for (const double value : {0.0, 0.5, 1.0}) {
                    PanelModel m = modelWith(Lids::Valve, false);
                    m.language = language;
                    m.config.root.set(key::kIndependentEyes, JsonValue::makeBool(independent));
                    m.config.root.set(key::kOwnEyeGaze, JsonValue::makeNumber(value));
                    if (locked) m.status.locked.push_back(key::kOwnEyeGaze);
                    EyePanel panel(fonts);
                    panel.setTab(PanelTab::Gaze);
                    panel.setGazePage(GazePage::Reach);
                    panel.render(m);
                    const std::vector<EyePanel::HitArea> steps = hits(panel, PanelAction::Step, key::kOwnEyeGaze);
                    const bool usable = independent && !locked;
                    // At 0 % only ＋, at 100 % only −
                    CHECK(steps.size() == (!usable ? 0u : (value > 0 && value < 1 ? 2u : 1u)));
                    const std::vector<EyePanel::HitArea> separate =
                        hits(panel, PanelAction::SetBool, key::kIndependentEyes);
                    CHECK(separate.size() == 2);
                    for (const EyePanel::HitArea& area : steps) {
                        CHECK(area.w >= 44 && area.h >= 44 && area.x >= 400 && area.x + area.w <= 1176);
                        CHECK(area.y > separate[0].y + separate[0].h && area.y + area.h <= 664);
                    }
                }
            }
        }
    }
}

void testGazeScaleLocks(const FontSet& fonts) {
    PanelModel m = modelWith(Lids::Valve, false);
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Gaze);
    panel.render(m);
    // The first time: "Motion"; the locks closed
    CHECK(panel.gazePage() == GazePage::Motion && panel.gazeScaleLinked(0) && panel.gazeScaleLinked(1));
    CHECK((gazeTabs(panel) == std::vector<int> {1, 2}));
    CHECK(pressArg(panel, PanelAction::GazePage, static_cast<int>(GazePage::Reach)).action == PanelAction::None);
    CHECK(panel.gazePage() == GazePage::Reach && panel.tab() == PanelTab::Gaze);
    panel.render(m);
    // A lock opens and closes in the panel; the press goes on to the caller (which writes the second value)
    PanelHit hit = pressArg(panel, PanelAction::GazeScaleLink, 0);
    CHECK(hit.action == PanelAction::GazeScaleLink && hit.arg == 0);
    CHECK(!panel.gazeScaleLinked(0) && panel.gazeScaleLinked(1));
    panel.render(m);
    hit = pressArg(panel, PanelAction::GazeScaleLink, 1);
    CHECK(hit.action == PanelAction::GazeScaleLink && !panel.gazeScaleLinked(1));
    panel.render(m);
    CHECK(pressArg(panel, PanelAction::GazeScaleLink, 0).action == PanelAction::GazeScaleLink);
    CHECK(panel.gazeScaleLinked(0) && !panel.gazeScaleLinked(1));
    // Open and closed draw differently (the padlock's shackle)
    panel.render(m);
    const std::vector<uint8_t> closed = panel.toRgba();
    panel.setGazeScaleLinked(0, false);
    panel.render(m);
    CHECK(panel.toRgba() != closed);
    // A value of a pair locked by the command line: that pair's lock draws open, linked or not, and can't be pressed
    PanelModel rightLocked = m;
    rightLocked.status.locked = {key::kGazeScaleRight};
    panel.render(rightLocked);
    const std::vector<uint8_t> lockedOpen = panel.toRgba();
    panel.setGazeScaleLinked(0, true);
    panel.render(rightLocked);
    CHECK(panel.toRgba() == lockedOpen);
    const std::vector<EyePanel::HitArea> links = hits(panel, PanelAction::GazeScaleLink);
    CHECK(links.size() == 1 && links[0].hit.arg == 1);
    panel.setGazeScaleLinked(0, false);
    // − / ＋ go to the caller as Step on their own key
    const std::vector<EyePanel::HitArea> plus = hits(panel, PanelAction::Step, key::kGazeScaleUp);
    CHECK(plus.size() == 2 && plus[0].hit.arg == -1 && plus[1].hit.arg == 1);
    // 100% shows as "100%"; at 5% only ＋ can be pressed, at 200% only −, at 25% both
    m.config.root.set(key::kGazeScaleDown, JsonValue::makeNumber(0.05));
    m.config.root.set(key::kGazeScaleLeft, JsonValue::makeNumber(2.0));
    m.config.root.set(key::kGazeScaleRight, JsonValue::makeNumber(0.25));
    panel.render(m);
    const std::vector<EyePanel::HitArea> down = hits(panel, PanelAction::Step, key::kGazeScaleDown);
    CHECK(down.size() == 1 && down[0].hit.arg == 1);
    const std::vector<EyePanel::HitArea> left = hits(panel, PanelAction::Step, key::kGazeScaleLeft);
    CHECK(left.size() == 1 && left[0].hit.arg == -1);
    CHECK(hits(panel, PanelAction::Step, key::kGazeScaleRight).size() == 2);
    // Kept while another tab shows, shown again when the tab is chosen again; the Eyelids tab's sub-tab is its own
    pressTab(panel, PanelTab::Basic);
    panel.render(m);
    CHECK(gazeTabs(panel).empty() && panel.gazePage() == GazePage::Reach && !panel.gazeScaleLinked(0));
    pressTab(panel, PanelTab::Lids);
    panel.render(m);
    pressArg(panel, PanelAction::LidsPage, static_cast<int>(LidsPage::Fine));
    CHECK(panel.lidsPage() == LidsPage::Fine && panel.gazePage() == GazePage::Reach);
    pressTab(panel, PanelTab::Gaze);
    CHECK(panel.tab() == PanelTab::Gaze && panel.gazePage() == GazePage::Reach);
    // As remembered from before (the caller sets it at start)
    EyePanel next(fonts);
    next.setGazePage(GazePage::Glitch);
    next.setTab(PanelTab::Gaze);
    next.render(m);
    CHECK((gazeTabs(next) == std::vector<int> {0, 1}));
    CHECK(hits(next, PanelAction::SetBool, key::kDespike).size() == 2);
}

void testLidsRemembered(const FontSet& fonts) {
    const PanelModel m = modelWith(Lids::Valve, false);
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Lids);
    panel.render(m);
    // The first time: "Look"
    CHECK(panel.lidsPage() == LidsPage::Look);
    CHECK((lidsTabs(panel) == std::vector<int> {1, 2, 3}));
    CHECK(pressArg(panel, PanelAction::LidsPage, static_cast<int>(LidsPage::Fine)).action == PanelAction::None);
    CHECK(panel.lidsPage() == LidsPage::Fine && panel.tab() == PanelTab::Lids);
    panel.render(m);
    CHECK(hits(panel, PanelAction::ScaleAuto).size() == 1);
    // Kept while another tab shows (no sub-tabs there), shown again when the tab is chosen again
    pressTab(panel, PanelTab::Basic);
    panel.render(m);
    CHECK(lidsTabs(panel).empty() && panel.lidsPage() == LidsPage::Fine);
    pressTab(panel, PanelTab::Lids);
    CHECK(panel.tab() == PanelTab::Lids && panel.lidsPage() == LidsPage::Fine);
    // The Advanced tab's sub-tab is its own
    panel.render(m);
    pressTab(panel, PanelTab::Advanced);
    panel.render(m);
    pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Files));
    CHECK(panel.advPage() == AdvPage::Files && panel.lidsPage() == LidsPage::Fine);
    // As remembered from before (the caller sets it at start)
    EyePanel next(fonts);
    next.setLidsPage(LidsPage::Blinks);
    next.setTab(PanelTab::Lids);
    next.render(m);
    CHECK((lidsTabs(next) == std::vector<int> {0, 2, 3}));
    CHECK(!hits(next, PanelAction::Step, key::kBlinkHoldMs).empty());
}

/**
 * Advanced > Debug tools: the rings switch (gaze_debug_rings) on its own row under "Show gaze dots", On / Off lined up
 * with the dots' switch; only pressable while the dots are on, like the dots' distance.
 */
void testGazeRingsRow(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool dots : {false, true}) {
            for (const bool rings : {true, false}) {
                EyePanel panel(fonts);
                PanelModel m = modelWith(Lids::Both, true);
                m.language = language;
                m.config.root.set(key::kGazeDebugDots, JsonValue::makeBool(dots));
                if (!rings) m.config.root.set(key::kGazeDebugRings, JsonValue::makeBool(false));
                panel.setTab(PanelTab::Advanced);
                panel.setAdvPage(AdvPage::Tools);
                panel.render(m);
                const std::vector<EyePanel::HitArea> dotHits = hits(panel, PanelAction::SetBool, key::kGazeDebugDots);
                const std::vector<EyePanel::HitArea> ringHits = hits(panel, PanelAction::SetBool, key::kGazeDebugRings);
                CHECK(dotHits.size() == 2);
                CHECK(hits(panel, PanelAction::Step, key::kGazeDebugDotsDistanceM).empty() == !dots);
                if (!dots) {
                    // Greyed out: nothing to press
                    CHECK(ringHits.empty());
                    continue;
                }
                CHECK(ringHits.size() == 2);
                if (ringHits.size() != 2 || dotHits.size() != 2) continue;
                // On then Off, right under the dots' On / Off, the same size
                CHECK(ringHits[0].hit.arg == 1 && ringHits[1].hit.arg == 0);
                for (size_t i = 0; i < 2; ++i) {
                    CHECK(std::fabs(ringHits[i].x - dotHits[i].x) < 0.5 && std::fabs(ringHits[i].w - dotHits[i].w) < 0.5);
                    CHECK(ringHits[i].y >= dotHits[i].y + dotHits[i].h);
                }
                // Pressing the other choice gives the key to set
                bool found = false;
                for (const EyePanel::HitArea& area : hits(panel, PanelAction::SetBool, key::kGazeDebugRings)) {
                    if (area.hit.arg != (rings ? 0 : 1)) continue;
                    const PanelHit pressed = panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
                    panel.pointerUp();
                    CHECK(pressed.action == PanelAction::SetBool && std::string(pressed.key) == key::kGazeDebugRings);
                    found = true;
                }
                CHECK(found);
            }
        }
    }
}

/**
 * Advanced > Debug tools: the other gaze source's chip (gaze_debug_dots_compare) on the "Extra dots" row under the rings,
 * right of the Valve raw chip; pressable only with the dots on and a pupil map (the eyeball sent), grey otherwise with
 * why on the row's hint line; its words say whose gaze it is (the pupils' or Valve's by gaze_source). With
 * PANEL_TEST_PNG_DIR set, the page is drawn to PNGs there too.
 */
void testGazeCompareRow(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        for (const int setup : {0, 1, 2, 3}) {
            // 0: no map; 1: a map, "valve"; 2: a map, "pupil", each eye's own gaze; 3: the dots off
            EyePanel panel(fonts);
            PanelModel m = modelWith(Lids::Both, true);
            m.language = language;
            m.config.root.set(key::kGazeDebugDots, JsonValue::makeBool(setup != 3));
            m.config.root.set(key::kGazeDebugDotsCompare, JsonValue::makeBool(true));
            if (setup != 0) {
                for (const auto& eye : kPupilMapKeys) {
                    for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
                }
            }
            if (setup == 2) {
                m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[1]));
                m.config.root.set(key::kIndependentEyes, JsonValue::makeBool(true));
                // ("pupil" runs as the eyeball, whose other run is Valve's once the eyeball's gaze is sent)
                m.status.eyeball = "in_use";
            }
            panel.setTab(PanelTab::Advanced);
            panel.setAdvPage(AdvPage::Tools);
            panel.render(m);
            const std::vector<EyePanel::HitArea> compare = hits(panel, PanelAction::SetBool, key::kGazeDebugDotsCompare);
            const std::vector<EyePanel::HitArea> raw = hits(panel, PanelAction::SetBool, key::kGazeDebugDotsValveRaw);
            const std::vector<EyePanel::HitArea> rings = hits(panel, PanelAction::SetBool, key::kGazeDebugRings);
            const bool usable = setup == 1 || setup == 2;
            CHECK(compare.size() == (usable ? 1u : 0u));
            CHECK(raw.size() == (setup != 3 ? 1u : 0u));
            if (usable && compare.size() == 1 && raw.size() == 1 && rings.size() == 2) {
                // On: pressing it turns it off; on the raw chip's row, right of it, inside the card
                CHECK(compare[0].hit.arg == 0);
                CHECK(compare[0].y >= rings[0].y + rings[0].h && std::fabs(compare[0].y - raw[0].y) < 0.5);
                CHECK(raw[0].x <= rings[0].x && rings[0].x - raw[0].x < 8);
                CHECK(compare[0].x >= raw[0].x + raw[0].w && compare[0].x + compare[0].w <= 1154);
            }
            CHECK(panel.advancedMaxScroll() == 0.0);
            for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
            const char* names[4] = {"nomap", "valve", "pupil_eyes", "dotsoff"};
            if (pngDir != nullptr) {
                panel.writePng(std::string(pngDir) + "/tools_compare_" + names[setup] + "_" + lang +
                               "_2026-11-13_16-00-00.png");
            }
        }
    }
}

/**
 * Advanced > Debug tools: the Valve raw chip (gaze_debug_dots_valve_raw) first on the "Extra dots" row under the rings,
 * lined up with them, the same place whether the other gaze source's chip is there, grey or not drawn (as its row was
 * not: with Valve's gaze and the developer's checks hidden); pressable only
 * with the dots on, whatever the gaze source and with or without a map or the developer's checks; pressing it turns it
 * on or off. The page never scrolls and "Measure gaze error" stays under the row. With PANEL_TEST_PNG_DIR set, the
 * page is drawn to PNGs there too.
 */
void testGazeValveRawRow(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        double rawX = -1.0;
        for (const int setup : {0, 1, 2, 3, 4, 5}) {
            // 0: Valve, no map, the developer's checks hidden (no other chip), the raw dot off; 1: a map, the checks
            // shown, on; 2: the eyeball sent, the checks hidden, on; 3: the checks shown without a map (the other chip
            // grey), on; 4: the dots off, the checks hidden; 5: the dots off, the checks shown
            EyePanel panel(fonts);
            panel.setDevTools(setup == 1 || setup == 3 || setup == 5);
            PanelModel m = modelWith(Lids::Both, true);
            m.language = language;
            const bool dots = setup < 4;
            m.config.root.set(key::kGazeDebugDots, JsonValue::makeBool(dots));
            m.config.root.set(key::kGazeDebugDotsValveRaw, JsonValue::makeBool(setup != 0));
            if (setup == 1 || setup == 2) {
                for (const auto& eye : kPupilMapKeys) {
                    for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
                }
            }
            if (setup == 2) {
                m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[2]));
                m.status.eyeball = "in_use";
            }
            panel.setTab(PanelTab::Advanced);
            panel.setAdvPage(AdvPage::Tools);
            panel.render(m);
            const std::vector<EyePanel::HitArea> raw = hits(panel, PanelAction::SetBool, key::kGazeDebugDotsValveRaw);
            const std::vector<EyePanel::HitArea> rings = hits(panel, PanelAction::SetBool, key::kGazeDebugRings);
            const std::vector<EyePanel::HitArea> compare = hits(panel, PanelAction::SetBool, key::kGazeDebugDotsCompare);
            const std::vector<EyePanel::HitArea> measure = hits(panel, PanelAction::MeasureStart);
            CHECK(raw.size() == (dots ? 1u : 0u));
            CHECK(compare.size() == (setup == 1 || setup == 2 ? 1u : 0u));
            CHECK(panel.advancedMaxScroll() == 0.0);
            if (raw.size() == 1 && rings.size() == 2) {
                CHECK(raw[0].hit.arg == (setup == 0 ? 1 : 0));
                CHECK(raw[0].x <= rings[0].x && rings[0].x - raw[0].x < 8 && raw[0].y >= rings[0].y + rings[0].h);
                // The same place whatever the other chip does
                if (rawX < 0) rawX = raw[0].x;
                CHECK(std::fabs(raw[0].x - rawX) < 0.5);
                if (measure.size() == 1) CHECK(measure[0].y >= raw[0].y + raw[0].h);
            }
            for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
            // Pressing it the other way round
            if (setup == 1) {
                m.config.root.set(key::kGazeDebugDotsValveRaw, JsonValue::makeBool(false));
                panel.render(m);
                const std::vector<EyePanel::HitArea> off = hits(panel, PanelAction::SetBool, key::kGazeDebugDotsValveRaw);
                CHECK(off.size() == 1 && off[0].hit.arg == 1);
                m.config.root.set(key::kGazeDebugDotsValveRaw, JsonValue::makeBool(true));
                panel.render(m);
            }
            const char* names[6] = {"valve_off", "dev_map_on", "eyeball_on", "dev_nomap_on", "dotsoff", "dev_dotsoff"};
            if (pngDir != nullptr) {
                panel.writePng(std::string(pngDir) + "/tools_valveraw_" + names[setup] + "_" + lang +
                               "_2026-12-13_16-00-00.png");
            }
        }
    }
}

/**
 * A made-up gaze error check, run through gaze_measure::Session at 90 samples a second: Valve off by about (-7.6,
 * +2.4) and more at the right, the pupils by about (+0.5, -0.3), one place where only the left pupil was seen.
 * @param mapped with a pupil map
 * @param stopAfter stop after this many places (-1: the whole run)
 * @param easingPlaces the pupils easing all through the first this many places (their samples not scored)
 * @param own with the camera sources' own gazes (FEOS) too: the eyeball off by about (+1.4, 0), the pupil position by
 *     about (+0.4, -0.2)
 * @return the check's view
 */
gaze_measure::View madeUpMeasure(bool mapped, int stopAfter = -1, int easingPlaces = 0, bool own = false) {
    using namespace gaze_measure;
    Session session;
    double now = 10.0;
    session.start(now, 1.79e9);
    const double dt = 1.0 / 90;
    const double until = stopAfter < 0 ? now + kRunSec + 0.5 : now + kCountdownSec + stopAfter * kHoldSec + 0.5;
    for (; now < until && (session.active() || now < 10.1); now += dt) {
        session.tick(now, 1.79e9 + now);
        const int index = session.view().index;
        Sample sample;
        sample.mapped = mapped;
        sample.usable = true;
        double g[2] = {0, 0};
        if (index >= 0) targetGaze(kPositions[index], g);
        const double right = std::max(0.0, g[0]) * 0.15;
        // (worse where only the left pupil is seen, so Valve on the pupils' samples and on all of them differ)
        sample.valve[0] = static_cast<float>((g[0] - 7.6 + right - (index == 4 ? 9.0 : 0.0)) / 45);
        sample.valve[1] = static_cast<float>((g[1] + 2.4 - 0.05 * g[1]) / 45);
        if (mapped) {
            sample.pupilState = index == 4 ? PupilState::Left : PupilState::Pupil;
            sample.pupilBlending = index >= 0 && index < easingPlaces;
            sample.pupil[0] = static_cast<float>((g[0] + 0.5 + 0.03 * g[1]) / 45);
            sample.pupil[1] = static_cast<float>((g[1] - 0.3 - 0.04 * g[0]) / 45);
        }
        if (own) {
            sample.ownCame = true;
            const double off[2][2] = {{1.4, 0.0}, {0.4, -0.2}};
            for (int k = 0; k < 2; ++k) {
                sample.own[k].present = true;
                sample.own[k].state = PupilState::Pupil;
                sample.own[k].gaze[0] = static_cast<float>((g[0] + off[k][0]) / 45);
                sample.own[k].gaze[1] = static_cast<float>((g[1] + off[k][1]) / 45);
            }
        }
        session.add(now + 0.002, 1.79e9 + now, sample);
    }
    if (stopAfter >= 0) session.stop(now, 1.79e9 + now);
    return session.view();
}

/**
 * Advanced > Debug tools: "Measure gaze error" under the compare row (pressable while frameeyeosc runs, and no eye fit
 * does; its note says whether the pupils are measured too); while it runs its screen in the tab's place with only
 * "Stop" (and the tabs); its result with both sources, without a map, stopped. With PANEL_TEST_PNG_DIR set, each to a
 * PNG there.
 */
void testMeasure(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const auto png = [&](const EyePanel& panel, const std::string& name) {
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/measure_" + name + "_" + lang + "_2026-11-14_10-10-00.png");
        };
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        m.config.root.set(key::kGazeDebugDots, JsonValue::makeBool(true));
        for (const auto& eye : kPupilMapKeys) {
            for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
        }
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Tools);
        // The row: its button, under the "Extra dots" row
        panel.render(m);
        std::vector<EyePanel::HitArea> start = hits(panel, PanelAction::MeasureStart);
        const std::vector<EyePanel::HitArea> compare = hits(panel, PanelAction::SetBool, key::kGazeDebugDotsCompare);
        CHECK(start.size() == 1 && compare.size() == 1);
        if (start.size() == 1 && compare.size() == 1) CHECK(start[0].y >= compare[0].y + compare[0].h);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
        png(panel, "row");
        // ...not without frameeyeosc running, nor while an eye fit runs
        PanelModel stopped = m;
        stopped.status.running = false;
        panel.render(stopped);
        CHECK(hits(panel, PanelAction::MeasureStart).empty());
        // Running: its screen, only "Stop" and the tabs can be pressed
        m.measure.phase = gaze_measure::Phase::Running;
        m.measure.index = 6;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStop).size() == 1 && hits(panel, PanelAction::MeasureStart).empty());
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::MeasureStop);
        }
        png(panel, "running");
        // Done with both sources: "Again" and "Close"
        m.measure = madeUpMeasure(true);
        CHECK(m.measure.phase == gaze_measure::Phase::Done && m.measure.result.pupil.positions == 14);
        CHECK(m.measure.result.valve.positions == 15 && m.measure.result.valveSame.positions == 14);
        CHECK(m.measure.result.valve.meanError > m.measure.result.valveSame.meanError + 0.3);
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1 && hits(panel, PanelAction::MeasureStart).size() == 1);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
        png(panel, "result");
        // Measured with the eyeball source: the same screen, its camera gaze called the eyeball's
        m.measure.result.eyeball = true;
        panel.render(m);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
        png(panel, "result_eyeball");
        // With the camera sources' own gazes: the same screen with a line for the three sources (as the Eye fit tab's
        // cards show them), everything inside the card
        m.measure = madeUpMeasure(true, -1, 0, true);
        CHECK(m.measure.result.ownSeen && m.measure.result.own[0].positions == gaze_measure::kPositionCount);
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
        png(panel, "result_sources");
        // With a map but the pupils' samples too few at some places (dashed there), then everywhere (Valve on every
        // sample, said so)
        m.measure = madeUpMeasure(true, -1, 6);
        CHECK(m.measure.result.valveSame.positions == 9 && gaze_measure::valveSameMain(m.measure.result));
        panel.render(m);
        png(panel, "result_some_places");
        m.measure = madeUpMeasure(true, -1, gaze_measure::kPositionCount);
        CHECK(m.measure.result.valveSame.positions == 0 && !gaze_measure::valveSameMain(m.measure.result));
        CHECK(m.measure.result.valve.positions == gaze_measure::kPositionCount);
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1);
        png(panel, "result_fallback");
        // A reversed run: the same card, and which way it went said under the picture
        m.measure = madeUpMeasure(true);
        m.measure.order = gaze_measure::Order::Reverse;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1);
        png(panel, "result_reverse");
        // Without a pupil map: Valve only, and why
        m.measure = madeUpMeasure(false);
        CHECK(!m.measure.result.mapped && m.measure.result.valve.positions == 15);
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1);
        png(panel, "result_nomap");
        // Stopped partway, and failed
        m.measure = madeUpMeasure(true, 4);
        CHECK(m.measure.phase == gaze_measure::Phase::Stopped && m.measure.positionsDone == 4);
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1);
        png(panel, "stopped");
        m.measure = gaze_measure::View();
        m.measure.phase = gaze_measure::Phase::Failed;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureClose).size() == 1);
        png(panel, "failed");
    }
}

/**
 * A made-up headset slip test, run through slip_check::Session at 90 samples a second: Valve moves a few tenths of a
 * degree while pushed, the pupils a few degrees (up 3.1, down 2.4, left 1.8 to the right, right 2.9 to the left).
 * @param mapped with a pupil map
 * @param stopAt stop this many seconds in (-1: the whole test)
 * @return the test's view
 */
slip_check::View madeUpSlip(bool mapped, double stopAt = -1.0) {
    using namespace slip_check;
    const double valveSlip[kDirCount][2] = {{0.1, 0.4}, {0.0, -0.3}, {-0.5, 0.1}, {0.3, 0.0}};
    const double pupilSlip[kDirCount][2] = {{0.2, 3.1}, {-0.1, -2.4}, {1.8, 0.0}, {-2.9, 0.3}};
    Session session;
    double now = 10.0;
    session.start(now, 1.79e9);
    for (int guard = 0; guard < 20000 && session.active(); ++guard, now += 1.0 / 90) {
        if (stopAt >= 0 && now - 10.0 >= stopAt) {
            session.stop(1.79e9 + now);
            break;
        }
        const Tick tick = session.tick(now, 1.79e9 + now);
        if (!session.active() || tick.step < 0) break;
        const Step& step = kSteps[tick.step];
        double g[2] = {0, 0};
        gaze_measure::targetGaze({step.yawDeg, step.pitchDeg}, g);
        double v[2] = {g[0] - 3.0, g[1] + 1.2};
        double p[2] = {g[0] + 0.4, g[1] - 0.2};
        if (step.kind == StepKind::Push) {
            const int d = dirIndex(step.dir);
            for (int i = 0; i < 2; ++i) {
                v[i] += valveSlip[d][i];
                p[i] += pupilSlip[d][i];
            }
        }
        gaze_measure::Sample sample;
        sample.mapped = mapped;
        sample.usable = true;
        sample.beforeSmoothing = true;
        sample.valve[0] = static_cast<float>(v[0] / 45);
        sample.valve[1] = static_cast<float>(v[1] / 45);
        if (mapped) {
            sample.pupilState = gaze_measure::PupilState::Pupil;
            sample.pupil[0] = static_cast<float>(p[0] / 45);
            sample.pupil[1] = static_cast<float>(p[1] / 45);
        }
        session.add(now + 0.002, 1.79e9 + now, sample);
    }
    return session.view();
}

/**
 * Advanced > Debug tools: "Headset slip test" under "Measure gaze error" (pressable while frameeyeosc runs and no eye
 * fit or gaze error check does; its note says whether the eye video is recorded too); while it runs its screen in the
 * tab's place with only "Stop" (and the tabs); its result with both sources, without a map, stopped, failed; the
 * caption under the dot. With PANEL_TEST_PNG_DIR set, each to a PNG there.
 */
void testSlip(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const auto png = [&](const EyePanel& panel, const std::string& name) {
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/slip_" + name + "_" + lang + "_2026-11-14_15-00-00.png");
        };
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        for (const auto& eye : kPupilMapKeys) {
            for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
        }
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Tools);
        // The button: beside the gaze error check's, in its row, inside the card
        panel.render(m);
        const std::vector<EyePanel::HitArea> start = hits(panel, PanelAction::SlipStart);
        const std::vector<EyePanel::HitArea> measure = hits(panel, PanelAction::MeasureStart);
        CHECK(start.size() == 1 && measure.size() == 1);
        if (start.size() == 1 && measure.size() == 1) {
            CHECK(start[0].y == measure[0].y && start[0].x >= measure[0].x + measure[0].w);
            CHECK(start[0].x + start[0].w <= 1154);
        }
        png(panel, "row");
        // ...not without frameeyeosc
        PanelModel stopped = m;
        stopped.status.running = false;
        panel.render(stopped);
        CHECK(hits(panel, PanelAction::SlipStart).empty());
        // Running: its screen (a push step), only "Stop" and the tabs can be pressed
        m.slip.phase = slip_check::Phase::Running;
        m.slip.step = 10;
        m.slip.stepLeft = 3.2;
        panel.render(m);
        CHECK(hits(panel, PanelAction::SlipStop).size() == 1 && hits(panel, PanelAction::SlipStart).empty());
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::SlipStop);
        }
        png(panel, "running");
        m.slip.step = 34;
        m.slip.stepLeft = 4.6;
        panel.render(m);
        png(panel, "running_widen");
        m.slip.step = 11;
        m.slip.stepLeft = 4.1;
        panel.render(m);
        png(panel, "running_release");
        m.slip.step = 12;
        m.slip.stepLeft = 2.4;
        panel.render(m);
        png(panel, "running_reseat");
        m.slip.step = 6;
        m.slip.stepLeft = 1.7;
        panel.render(m);
        png(panel, "running_dot");
        m.slip.video = slip_check::VideoState::On;
        panel.render(m);
        png(panel, "running_video");
        // Done with both sources: "Again" and "Close"; the eye video recorded, then none
        m.slip = madeUpSlip(true);
        CHECK(m.slip.phase == slip_check::Phase::Done && m.slip.result.pupilDirs == 4 && m.slip.result.valveDirs == 4);
        CHECK(std::fabs(m.slip.result.pushes[0].pupil.dy - 3.1) < 1e-3 && std::fabs(m.slip.result.pushes[3].valve.dx - 0.3) < 1e-3);
        m.slip.video = slip_check::VideoState::On;
        m.slip.videoDir = "/home/steamos/eyecam/rec_2026-11-14_15-00-00";
        panel.render(m);
        CHECK(hits(panel, PanelAction::SlipClose).size() == 1 && hits(panel, PanelAction::SlipStart).size() == 1);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
        png(panel, "result");
        m.slip.video = slip_check::VideoState::Off;
        panel.render(m);
        png(panel, "result_novideo");
        // Without a pupil map: Valve only
        m.slip = madeUpSlip(false);
        CHECK(!m.slip.result.mapped && m.slip.result.pupilDirs == 0);
        panel.render(m);
        CHECK(hits(panel, PanelAction::SlipClose).size() == 1);
        png(panel, "result_nomap");
        // Stopped partway, and failed
        m.slip = madeUpSlip(true, 47.0);
        CHECK(m.slip.phase == slip_check::Phase::Stopped && m.slip.stepsDone == 13);
        panel.render(m);
        CHECK(hits(panel, PanelAction::SlipClose).size() == 1);
        png(panel, "stopped");
        m.slip = slip_check::View();
        m.slip.phase = slip_check::Phase::Failed;
        m.slip.video = slip_check::VideoState::Refused;
        panel.render(m);
        CHECK(hits(panel, PanelAction::SlipClose).size() == 1);
        png(panel, "failed");
        // The caption under the dot: a push step, the still one, the longest line
        const UiText& t = uiText(language);
        std::vector<uint8_t> rgba;
        const std::string dir = pngDir != nullptr ? std::string(pngDir) + "/" : std::string();
        const auto caption = [&](int step, double progress, int seconds, const std::string& name) {
            renderCaption(fonts, slip_check::instruction(t, slip_check::kSteps[step]), progress, seconds, rgba,
                          pngDir != nullptr ? dir + "slip_caption_" + name + "_" + lang + "_2026-11-14_15-00-00.png" : "");
            CHECK(rgba.size() == static_cast<size_t>(kCaptionImageW) * kCaptionImageH * 4);
        };
        caption(10, 0.64, 4, "push");
        caption(11, 0.5, 3, "release");
        caption(12, 0.8, 3, "reseat");
        caption(0, 0.3, 3, "still");
        caption(6, 1.0, 3, "dot");
        caption(38, 1.0, 3, "look");
    }
}

/**
 * A made-up headset re-seat test through reseat_check::Session: samples at 90 a second, none from 2 s to 6 s into each
 * re-seat (the headset off), each round's seat moving the pupils' gaze its own way.
 * @param mapped samples with a pupil map
 * @param stopAt stop this many seconds in (-1: to the end)
 * @return the test's view
 */
reseat_check::View madeUpReseat(bool mapped, double stopAt = -1.0) {
    using namespace reseat_check;
    Session session;
    double now = 10.0;
    session.start(now, 1.79e9);
    for (int guard = 0; guard < 200000 && session.active(); ++guard, now += 1.0 / 90) {
        if (stopAt >= 0 && now - 10.0 >= stopAt) {
            session.stop(1.79e9 + now);
            break;
        }
        const Tick tick = session.tick(now, 1.79e9 + now);
        if (!session.active() || tick.step < 0) break;
        const Step& step = steps()[tick.step];
        const double into = now - session.shownAt()[tick.step];
        if (step.kind == StepKind::Reseat && into >= 2.0 && into < 6.0) continue;
        double g[2] = {0, 0};
        gaze_measure::targetGaze({step.yawDeg, step.pitchDeg}, g);
        const double seat[2] = {(step.round % 3 - 1) * 1.8, (step.round % 2) * 1.2};
        gaze_measure::Sample sample;
        sample.mapped = mapped;
        sample.usable = true;
        sample.beforeSmoothing = true;
        sample.valve[0] = static_cast<float>((g[0] - 2.5 + 0.1 * seat[0]) / 45);
        sample.valve[1] = static_cast<float>((g[1] + 1.0 + 0.1 * seat[1]) / 45);
        if (mapped) {
            sample.pupilState = gaze_measure::PupilState::Pupil;
            sample.pupil[0] = static_cast<float>((g[0] + 0.4 + seat[0]) / 45);
            sample.pupil[1] = static_cast<float>((g[1] - 0.2 + seat[1]) / 45);
        }
        session.add(now + 0.002, 1.79e9 + now, sample);
    }
    return session.view();
}

/**
 * Advanced > Debug tools: "Headset re-seat test" in its own row under "Measure gaze error" (pressable while frameeyeosc
 * runs and no eye fit, gaze error check or slip test does); while it runs its screen in the tab's place with only
 * "Stop" (and the tabs); its result with both sources (a row per re-seat inside the card), without a map, stopped,
 * timed out; the captions under the dot. With PANEL_TEST_PNG_DIR set, each to a PNG there.
 */
void testReseat(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const auto png = [&](const EyePanel& panel, const std::string& name) {
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/reseat_" + name + "_" + lang + "_2026-11-14_19-30-00.png");
        };
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        for (const auto& eye : kPupilMapKeys) {
            for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
        }
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Tools);
        // The button: beside the slip test's, in the gaze error check's row, inside the card
        panel.render(m);
        const std::vector<EyePanel::HitArea> start = hits(panel, PanelAction::ReseatStart);
        const std::vector<EyePanel::HitArea> slip = hits(panel, PanelAction::SlipStart);
        const std::vector<EyePanel::HitArea> measure = hits(panel, PanelAction::MeasureStart);
        CHECK(start.size() == 1 && slip.size() == 1 && measure.size() == 1);
        if (start.size() == 1 && slip.size() == 1 && measure.size() == 1) {
            CHECK(start[0].y == slip[0].y && slip[0].y == measure[0].y);
            CHECK(slip[0].x >= measure[0].x + measure[0].w && start[0].x >= slip[0].x + slip[0].w);
            CHECK(start[0].x + start[0].w <= 1154);
        }
        png(panel, "row");
        // ...not without frameeyeosc, nor while the slip test runs
        PanelModel stopped = m;
        stopped.status.running = false;
        panel.render(stopped);
        CHECK(hits(panel, PanelAction::ReseatStart).empty());
        PanelModel slipping = m;
        slipping.slip.phase = slip_check::Phase::Running;
        slipping.slip.step = 0;
        panel.render(slipping);
        CHECK(hits(panel, PanelAction::ReseatStart).empty());
        // Running: its screen (a re-seat, then a dot), only "Stop" and the tabs can be pressed
        m.reseat.phase = reseat_check::Phase::Running;
        m.reseat.step = 11;
        m.reseat.round = 2;
        m.reseat.stepLeft = 5.2;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ReseatStop).size() == 1 && hits(panel, PanelAction::ReseatStart).empty());
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::ReseatStop);
        }
        png(panel, "running_reseat");
        m.reseat.stepLeft = 0.0;
        m.reseat.waiting = true;
        panel.render(m);
        png(panel, "running_waiting");
        m.reseat.waiting = false;
        m.reseat.step = 15;
        m.reseat.stepLeft = 1.4;
        m.reseat.video = reseat_check::VideoState::On;
        panel.render(m);
        png(panel, "running_dot");
        // Done with both sources: "Again" and "Close", every row inside the card
        m.reseat = madeUpReseat(true);
        CHECK(m.reseat.phase == reseat_check::Phase::Done && m.reseat.result.pupil.rounds == reseat_check::kRounds);
        CHECK(m.reseat.result.valve.rounds == reseat_check::kRounds && m.reseat.roundsDone == reseat_check::kRounds);
        m.reseat.video = reseat_check::VideoState::On;
        m.reseat.videoDir = "/home/steamos/eyecam/rec_2026-11-14_19-30-00";
        panel.render(m);
        CHECK(hits(panel, PanelAction::ReseatClose).size() == 1 && hits(panel, PanelAction::ReseatStart).size() == 1);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
        png(panel, "result");
        // Without a pupil map: Valve only
        m.reseat = madeUpReseat(false);
        CHECK(!m.reseat.result.mapped && m.reseat.result.pupil.rounds == 0);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ReseatClose).size() == 1);
        png(panel, "result_nomap");
        // Stopped partway, and timed out after a re-seat
        m.reseat = madeUpReseat(true, 75.0);
        CHECK(m.reseat.phase == reseat_check::Phase::Stopped && m.reseat.roundsDone == 2);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ReseatClose).size() == 1);
        png(panel, "stopped");
        m.reseat = reseat_check::View();
        m.reseat.phase = reseat_check::Phase::Failed;
        m.reseat.timedOut = true;
        m.reseat.video = reseat_check::VideoState::Refused;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ReseatClose).size() == 1);
        png(panel, "timed_out");
        // The captions under the dot: the re-seat, its waiting line, a dot
        const UiText& t = uiText(language);
        std::vector<uint8_t> rgba;
        const std::string dir = pngDir != nullptr ? std::string(pngDir) + "/" : std::string();
        const auto caption = [&](int step, bool waiting, double progress, int seconds, const std::string& name) {
            renderCaption(fonts, reseat_check::instruction(t, reseat_check::steps()[step], waiting), progress, seconds,
                          rgba, pngDir != nullptr ? dir + "reseat_caption_" + name + "_" + lang + "_2026-11-14_19-30-00.png" : "");
            CHECK(rgba.size() == static_cast<size_t>(kCaptionImageW) * kCaptionImageH * 4);
        };
        caption(1, false, 0.7, 6, "reseat");
        caption(1, true, 0.0, 0, "waiting");
        caption(5, false, 1.0, 2, "dot");
    }
}

/**
 * The guest eye test's sheet as main.cpp fills it in, made up.
 * @param stage the screen
 * @return the sheet
 */
guest_test::Sheet madeUpGuest(guest_test::Stage stage) {
    guest_test::Sheet g;
    g.stage = stage;
    g.label = "guest-3";
    g.freeBytes = 41'800'000'000LL;
    g.eyeData = true;
    g.videoOk = true;
    g.holdKnown = true;
    g.held = true;
    const char* names[3] = {"guest_2026-12-08_19-42-10", "guest_2026-12-08_19-30-55", "guest_2026-12-07_21-05-03"};
    const char* results[3] = {"done", "stopped", "failed"};
    for (int i = 0; i < 3; ++i) {
        guest_test::Entry e;
        e.name = names[i];
        e.info.label = "guest-" + std::to_string(3 - i);
        e.info.start = "2026-12-08 19:42:10 +0900";
        e.info.result = results[i];
        e.bytes = 7'900'000'000LL / (i + 1);
        e.video = i < 2;
        g.sessions.push_back(e);
        g.sessionsBytes += e.bytes;
    }
    if (stage == guest_test::Stage::Running) {
        g.test.phase = guest_test::Phase::Running;
        g.test.step = 30;
        g.test.stepLeft = 1.7;
        g.test.video = guest_test::VideoState::On;
    }
    if (stage == guest_test::Stage::Finished) {
        g.test.phase = guest_test::Phase::Done;
        g.test.stepsDone = static_cast<int>(guest_test::steps(false).size());
        g.test.result.mapped = true;
        g.test.result.eyeball = true;
        g.test.result.valveTest = 1.9;
        g.test.result.cameraTest = 3.4;
        for (int i = 0; i < guest_test::kLookCount; ++i) {
            g.test.result.looks[i].samples = g.test.result.looks[i].counted = 1000;
            g.test.result.looks[i].seen[0] = 900 - 200 * i;
            g.test.result.looks[i].seen[1] = 880 - 200 * i;
            g.test.result.looks[i].usable = 990 - 250 * i;
        }
        g.dir = "/home/steamos/.local/state/frameeyeosc/guest/guest_2026-12-08_19-42-10";
        g.info.ownerLines.assign(7, "SAME");
        g.info.coreHold = "yes";
        g.info.video = "video/rec_2026-12-08_19-43-11";
    }
    return g;
}

/**
 * Advanced > Debug tools: "Guest eyes" beside Eye recording's "Start recording" (developer only, while eyecam-rec runs;
 * pressable while frameeyeosc runs and no other check does); its sheet in the tab's place: the setup (label, re-seat round, "Hand it over" only with
 * eye data and room for the video, the sessions), the consent (no cross: "Agree and start" once frameeyeosc holds the
 * owner's learning, "No thanks"), the run (only "Stop" and the tabs), the result (the owner's files the same or which
 * changed), the list (a "Delete" per session) and its confirmation; every button inside the card; the steps' captions.
 * With PANEL_TEST_PNG_DIR set, each to a PNG there.
 */
void testGuest(const FontSet& fonts) {
    using guest_test::Stage;
    const auto withArg = [](const EyePanel& panel, PanelAction action, int arg) {
        size_t n = 0;
        for (const EyePanel::HitArea& area : hits(panel, action)) n += area.hit.arg == arg ? 1 : 0;
        return n;
    };
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const auto png = [&](const EyePanel& panel, const std::string& name) {
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/guest_" + name + "_" + lang + "_2026-12-08_19-42-10.png");
        };
        const auto inside = [&](const EyePanel& panel) {
            // (the left column's own buttons aside)
            for (const EyePanel::HitArea& area : panel.hitAreas()) {
                if (area.hit.action == PanelAction::Tab || area.x < 400) continue;
                CHECK(area.x + area.w <= 1160 && area.y >= 100 && area.y + area.h <= 690);
            }
        };
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        m.status.tracking = true;
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Tools);
        // The button: after Eye recording's "Start recording", in the same row, inside the card, the page not scrolled;
        // only with the developer's checks, and while eyecam-rec runs
        panel.render(m);
        const std::vector<EyePanel::HitArea> open = hits(panel, PanelAction::GuestOpen);
        const std::vector<EyePanel::HitArea> record = hits(panel, PanelAction::EyecamStart);
        CHECK(open.size() == 1 && record.size() == 1);
        if (open.size() == 1 && record.size() == 1) {
            CHECK(open[0].y == record[0].y && open[0].x >= record[0].x + record[0].w);
            CHECK(open[0].x + open[0].w <= 1154 && open[0].hit.arg == 0);
        }
        CHECK(panel.advancedMaxScroll() == 0.0);
        png(panel, "row");
        panel.setDevTools(false);
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestOpen).empty() && hits(panel, PanelAction::EyecamStart).size() == 1);
        panel.setDevTools(true);
        panel.render(modelWith(Lids::Both, false));
        CHECK(hits(panel, PanelAction::GuestOpen).empty());
        PanelModel stopped = m;
        stopped.status.running = false;
        panel.render(stopped);
        CHECK(hits(panel, PanelAction::GuestOpen).empty());
        PanelModel pending = m;
        pending.guest.videoPending = true;
        panel.render(pending);
        CHECK(hits(panel, PanelAction::GuestOpen).empty());
        // The setup
        m.guest = madeUpGuest(Stage::Setup);
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestHandOver).size() == 1);
        CHECK(withArg(panel, PanelAction::GuestReseat, 1) == 1 && hits(panel, PanelAction::GuestClose).size() == 1);
        CHECK(withArg(panel, PanelAction::GuestOpen, 1) == 1 && hits(panel, PanelAction::AdvancedPage).empty());
        inside(panel);
        png(panel, "setup");
        m.guest.reseat = true;
        panel.render(m);
        CHECK(withArg(panel, PanelAction::GuestReseat, 0) == 1);
        // ...without room for the video, or without eye data: no hand-over
        m.guest.freeBytes = 6'400'000'000LL;
        m.guest.videoOk = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestHandOver).empty());
        inside(panel);
        png(panel, "setup_nospace");
        m.guest = madeUpGuest(Stage::Setup);
        m.guest.eyeData = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestHandOver).empty());
        // The consent: no cross; "Agree and start" once frameeyeosc holds the learning
        m.guest = madeUpGuest(Stage::Consent);
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestAgree).size() == 1 && hits(panel, PanelAction::GuestDecline).size() == 1);
        CHECK(hits(panel, PanelAction::GuestClose).empty());
        inside(panel);
        png(panel, "consent");
        m.guest.held = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestAgree).empty() && hits(panel, PanelAction::GuestDecline).size() == 1);
        m.guest.holdKnown = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestAgree).size() == 1);
        png(panel, "consent_nohold");
        // The run: only "Stop" and the tabs
        m.guest = madeUpGuest(Stage::Running);
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestStop).size() == 1);
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::GuestStop || area.x < 400);
        }
        png(panel, "running");
        // The result, the owner's files the same; then one changed and the hold not seen
        m.guest = madeUpGuest(Stage::Finished);
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestClose).size() == 2);
        inside(panel);
        png(panel, "done");
        m.guest.ownerOk = false;
        m.guest.ownerChanged = {"/home/steamos/.config/frameeyeosc/calibration"};
        m.guest.info.coreHold = "no (a frameeyeosc without guest_hold)";
        m.guest.videoPending = true;
        panel.render(m);
        inside(panel);
        png(panel, "changed");
        // The list, and a delete's confirmation over it
        m.guest = madeUpGuest(Stage::List);
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestDelete).size() == 3 && withArg(panel, PanelAction::GuestDelete, 2) == 1);
        inside(panel);
        png(panel, "list");
        m.guest.confirm = 1;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestDelete).empty() && hits(panel, PanelAction::GuestDeleteConfirm).size() == 1);
        CHECK(hits(panel, PanelAction::GuestDeleteCancel).size() == 1);
        inside(panel);
        png(panel, "delete");
        // A session whose eye video is still in eyecam-rec's folder: listed as such, deletable
        m.guest = madeUpGuest(Stage::List);
        m.guest.sessions[1].video = false;
        m.guest.sessions[1].videoLeft = "/home/steamos/eyecam/rec_2026-12-08_19-31-02";
        panel.render(m);
        CHECK(withArg(panel, PanelAction::GuestDelete, 1) == 1);
        inside(panel);
        png(panel, "list_left");
        // ...and one whose owner's files changed once the hold was over: said in its row (in red, first)
        const std::vector<uint8_t> unchanged = panel.toRgba();
        m.guest.sessions[0].info.ownerAtRelease = "CHANGED (1 of 7)";
        panel.render(m);
        CHECK(panel.toRgba() != unchanged && withArg(panel, PanelAction::GuestDelete, 0) == 1);
        inside(panel);
        png(panel, "list_changed");
        // The result with the eye cameras in use: the owner's relearn hint, everything still inside
        m.guest = madeUpGuest(Stage::Finished);
        m.guest.cameras = true;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestClose).size() == 2);
        inside(panel);
        png(panel, "done_cameras");
        // The left column while the owner's learning is held (the panel's hold, then frameeyeosc's until the headset
        // is off, then a refused press): a line at its bottom, the eye preview's button still there; none without
        m.guest = guest_test::Sheet();
        panel.setTab(PanelTab::Lids);
        const auto bottom = [&]() {
            const std::vector<uint8_t> rgba = panel.toRgba();
            const size_t stride = static_cast<size_t>(panel.width()) * 4;
            return std::vector<uint8_t>(rgba.begin() + 615 * stride, rgba.begin() + 690 * stride);
        };
        panel.render(m);
        const std::vector<uint8_t> free = bottom();
        m.status.guestHold = true;
        m.guestHeldHere = true;
        panel.render(m);
        const std::vector<uint8_t> heldHere = bottom();
        CHECK(heldHere != free && hits(panel, PanelAction::PreviewOpen).size() == 1);
        // (while the panel holds it: no release by hand)
        CHECK(hits(panel, PanelAction::GuestReleaseAsk).empty());
        png(panel, "held_line");
        m.guestHeldHere = false;
        m.status.guestHoldUntilOff = true;
        panel.render(m);
        const std::vector<uint8_t> untilOff = bottom();
        CHECK(untilOff != free && untilOff != heldHere && hits(panel, PanelAction::PreviewOpen).size() == 1);
        // (frameeyeosc waiting for the headset to come off: the card, the owner's release by hand on it)
        CHECK(hits(panel, PanelAction::GuestReleaseAsk).size() == 1 && guestReleaseCardShown(m));
        inside(panel);
        png(panel, "held_until_off");
        m.guestRefusedShown = true;
        panel.render(m);
        CHECK(bottom() != untilOff && hits(panel, PanelAction::GuestReleaseAsk).size() == 1);
        inside(panel);
        png(panel, "held_refused");
        m.guestRefusedShown = false;
        // ...pressed: owner only, two buttons
        m.guestReleaseAsk = true;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestReleaseAsk).empty());
        CHECK(hits(panel, PanelAction::GuestReleaseCancel).size() == 1 &&
              hits(panel, PanelAction::GuestReleaseConfirm).size() == 1);
        CHECK(hits(panel, PanelAction::PreviewOpen).size() == 1);
        inside(panel);
        png(panel, "release_ask");
        // ...confirmed: being ended, nothing to press
        m.guestReleaseAsk = false;
        m.guestReleasing = true;
        panel.render(m);
        CHECK(hits(panel, PanelAction::GuestReleaseAsk).empty() && hits(panel, PanelAction::GuestReleaseConfirm).empty());
        inside(panel);
        png(panel, "releasing");
        m.guestReleasing = false;
        // ...frameeyeosc not running: its old status says nothing, its marker (still waiting) does
        m.status.running = false;
        PanelModel noCore = m;
        noCore.status.guestHold = false;
        noCore.status.guestHoldUntilOff = false;
        panel.render(m);
        const std::vector<uint8_t> stale = bottom();
        CHECK(hits(panel, PanelAction::GuestReleaseAsk).empty() && !guestReleaseCardShown(m));
        panel.render(noCore);
        CHECK(stale == bottom());
        m.guestMarker = true;
        panel.render(m);
        CHECK(bottom() != stale && hits(panel, PanelAction::GuestReleaseAsk).size() == 1);
        m.guestMarker = false;
        m.status = modelWith(Lids::Both, true).status;
        m.status.tracking = true;
        panel.setTab(PanelTab::Advanced);
        // The captions under the dot: the start, a dot, narrowing, the re-seat waiting
        const UiText& t = uiText(language);
        std::vector<uint8_t> rgba;
        const std::string dir = pngDir != nullptr ? std::string(pngDir) + "/" : std::string();
        const std::vector<guest_test::Step>& plan = guest_test::steps(true);
        const auto caption = [&](int step, bool waiting, const std::string& name) {
            renderCaption(fonts, guest_test::instruction(t, plan[step], waiting), 0.6, 2, rgba,
                          pngDir != nullptr ? dir + "guest_caption_" + name + "_" + lang + "_2026-12-08_19-42-10.png" : "");
            CHECK(rgba.size() == static_cast<size_t>(kCaptionImageW) * kCaptionImageH * 4);
        };
        caption(0, false, "settle");
        caption(1, false, "dot");
        caption(28, false, "lids_how");
        caption(30, false, "squint");
        caption(32, false, "half");
        caption(static_cast<int>(guest_test::steps(false).size()), true, "reseat_waiting");
    }
}

/**
 * Up to 20 records now (10 gaze error checks kept apart from 10 of the rest): "Having trouble" still shows the newest
 * three and the count, and "All records" scrolls down to the oldest, each row inside the view. With PANEL_TEST_PNG_DIR
 * set, the list to a PNG there.
 */
void testTwentyRecords(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        m.records.list = records(20);
        for (size_t i = 0; i < m.records.list.size(); i += 2) {
            report::Summary& s = m.records.list[i];
            s.kind = report::Kind::Measure;
            s.brief = i % 4 == 0 ? "Valve 7.5°・瞳 0.8°" : "";
            s.folder = report::folderName(s.kind, s.start);
        }
        panel.setAdvPage(AdvPage::Trouble);
        panel.setTab(PanelTab::Advanced);
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).size() == 3 && hits(panel, PanelAction::RecordsAll).size() == 1);
        CHECK(press(panel, PanelAction::RecordsAll).action == PanelAction::RecordsAll && panel.recordsAllOpen());
        panel.render(m);
        CHECK(panel.wantsScroll() && panel.recordsMaxScroll() > 0);
        if (pngDir != nullptr) {
            panel.writePng(std::string(pngDir) + "/records_all_20_" + (language == Language::Ja ? "ja" : "en") +
                           "_2026-11-13_21-00-00.png");
        }
        CHECK(panel.scroll(1e6));
        panel.render(m);
        const std::vector<EyePanel::HitArea> shown = hits(panel, PanelAction::RecordOpen);
        CHECK(!shown.empty());
        if (shown.empty()) continue;
        for (const EyePanel::HitArea& area : shown) CHECK(area.y + area.h <= 680);
        const EyePanel::HitArea last = shown.back();
        CHECK(panel.pointerDown(last.x + last.w / 2, last.y + last.h / 2, 0.0).action == PanelAction::RecordOpen);
        panel.pointerUp();
        CHECK(panel.recordShown() == m.records.list.back().folder);
    }
}

/**
 * The Gaze tab's smoothing row with smoothing off: its hint says only the smoothing is off. With PANEL_TEST_PNG_DIR
 * set, drawn to PNGs there.
 */
void testSmoothingOffHint(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        PanelModel m = modelWith(Lids::Valve, false);
        m.language = language;
        m.config.root.set(key::kRaw, JsonValue::makeBool(true));
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Gaze);
        panel.setGazePage(GazePage::Motion);
        panel.render(m);
        CHECK(hits(panel, PanelAction::SetBool, key::kRaw).size() == 2);
        if (pngDir != nullptr) {
            panel.writePng(std::string(pngDir) + "/gaze_smoothing_off_" + (language == Language::Ja ? "ja" : "en") +
                           "_2026-11-14_02-00-00.png");
        }
    }
}

void testSubTabs(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        m.records.list = records(4);
        panel.setTab(PanelTab::Advanced);
        panel.render(m);
        // The first time: "Version"; the other three can be pressed
        CHECK(panel.advPage() == AdvPage::Version && panel.advPageShown());
        CHECK((subTabs(panel) == std::vector<int> {1, 2, 3, 4}));
        CHECK(hits(panel, PanelAction::UpdateCheck).size() == 1 && hits(panel, PanelAction::HistoryOpen).size() == 1);
        CHECK(hits(panel, PanelAction::SetBool, key::kUpdateCheck).size() == 1);
        // Each page with its own buttons, and nothing of the others'
        CHECK(pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Trouble)).action == PanelAction::None);
        CHECK(panel.advPage() == AdvPage::Trouble);
        panel.render(m);
        CHECK((subTabs(panel) == std::vector<int> {0, 2, 3, 4}));
        CHECK(hits(panel, PanelAction::DiagOpen).size() == 1 && hits(panel, PanelAction::RecordsAll).size() == 1);
        CHECK(hits(panel, PanelAction::RecordOpen).size() == 3);
        CHECK(hits(panel, PanelAction::UpdateCheck).empty());
        pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Tools));
        CHECK(panel.advPage() == AdvPage::Tools);
        panel.render(m);
        CHECK(hits(panel, PanelAction::SetBool, key::kGazeDebugDots).size() == 2);
        CHECK(hits(panel, PanelAction::SetBool, key::kGazeDebugRings).empty());  // the dots off: greyed out
        CHECK(hits(panel, PanelAction::RecordToggle).size() == 1 && hits(panel, PanelAction::EyecamStart).size() == 1);
        CHECK(hits(panel, PanelAction::DiagOpen).empty());
        pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Files));
        CHECK(panel.advPage() == AdvPage::Files);
        panel.render(m);
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::AdvancedPage ||
                  area.hit.action == PanelAction::PreviewOpen);
        }
        // Remembered while another tab shows, and shown again when the tab is chosen again
        pressTab(panel, PanelTab::Basic);
        CHECK(panel.tab() == PanelTab::Basic && panel.advPage() == AdvPage::Files);
        panel.render(m);
        CHECK(subTabs(panel).empty());
        pressTab(panel, PanelTab::Advanced);
        CHECK(panel.tab() == PanelTab::Advanced && panel.advPage() == AdvPage::Files);
        // As remembered from before (the caller sets it at start)
        EyePanel next(fonts);
        next.setAdvPage(AdvPage::Tools);
        next.setTab(PanelTab::Advanced);
        next.render(m);
        CHECK((subTabs(next) == std::vector<int> {0, 1, 3, 4}));
        CHECK(hits(next, PanelAction::RecordToggle).size() == 1);
        // Without eyecam-rec, "Debug tools" has no eye capture
        PanelModel plain = modelWith(Lids::Valve, false);
        next.render(plain);
        CHECK(hits(next, PanelAction::EyecamStart).empty() && hits(next, PanelAction::RecordToggle).size() == 1);
    }
}

void testUpdateNotice(const FontSet& fonts) {
    // A new release: the left column's notice opens the Advanced tab on "Version", whichever sub-tab was open
    EyePanel panel(fonts);
    PanelModel m = modelWith(Lids::Both, false);
    m.update.state = frame_updater::UpdateState::Available;
    m.update.current = "0.7.5";
    m.update.latest = "0.7.6";
    m.update.installable = true;
    m.update.notes = "Eye fit with the dashboard open.";
    panel.setAdvPage(AdvPage::Files);
    panel.setTab(PanelTab::Gaze);
    panel.render(m);
    std::vector<EyePanel::HitArea> notice;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::AdvancedPage)) {
        if (area.x < 400) notice.push_back(area);
    }
    CHECK(notice.size() == 1);
    if (notice.empty()) return;
    CHECK(notice[0].hit.arg == static_cast<int>(AdvPage::Version));
    panel.pointerDown(notice[0].x + notice[0].w / 2, notice[0].y + notice[0].h / 2, 0.0);
    panel.pointerUp();
    CHECK(panel.tab() == PanelTab::Advanced && panel.advPage() == AdvPage::Version);
    panel.render(m);
    // There: the update button, and the notice can't be pressed again
    CHECK(hits(panel, PanelAction::UpdateInstall).size() == 1);
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::AdvancedPage)) CHECK(area.x > 400);
    // On another sub-tab it can
    pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Tools));
    panel.render(m);
    bool again = false;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::AdvancedPage)) again |= area.x < 400;
    CHECK(again);
    // Every update state's page fits and offers what it should
    using frame_updater::UpdateState;
    for (const UpdateState state : {UpdateState::Unknown, UpdateState::UpToDate, UpdateState::Available,
                                    UpdateState::Installing, UpdateState::Installed, UpdateState::CheckFailed,
                                    UpdateState::InstallFailed}) {
        for (const bool checking : {false, true}) {
            for (const Language language : {Language::Ja, Language::En}) {
                PanelModel u = m;
                u.language = language;
                u.update.state = state;
                u.update.checking = checking;
                u.update.checkedAt = 1791287109;
                u.update.error = "network";
                u.update.version = "0.7.6";
                u.update.step = "download";
                u.update.notes = std::string(400, 'x');
                panel.setTab(PanelTab::Advanced);
                panel.setAdvPage(AdvPage::Version);
                panel.render(u);
                CHECK(panel.advancedMaxScroll() == 0.0 && !panel.wantsScroll());
                const size_t installs = hits(panel, PanelAction::UpdateInstall).size();
                CHECK(installs == (state == UpdateState::Available || state == UpdateState::InstallFailed ? 1u : 0u));
                CHECK(hits(panel, PanelAction::UpdateDismiss).size() ==
                      (state == UpdateState::Installed || state == UpdateState::InstallFailed ? 1u : 0u));
                // "Check now" is always there, not while a check or an install runs
                CHECK(hits(panel, PanelAction::UpdateCheck).size() ==
                      (checking || state == UpdateState::Installing ? 0u : 1u));
                CHECK(hits(panel, PanelAction::HistoryOpen).size() == 1);
            }
        }
    }
}

/**
 * The prompt's buttons as last drawn: inside its card (760 wide, centred on the 1200 wide panel), none overlapping.
 * @param panel the panel (rendered with a prompt open)
 * @return true if they are
 */
bool promptButtonsFit(const EyePanel& panel) {
    const std::vector<EyePanel::HitArea>& areas = panel.hitAreas();
    for (size_t i = 0; i < areas.size(); ++i) {
        const EyePanel::HitArea& a = areas[i];
        if (a.x < 220 || a.x + a.w > 980) return false;
        for (size_t j = i + 1; j < areas.size(); ++j) {
            const EyePanel::HitArea& b = areas[j];
            if (a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h) return false;
        }
    }
    return !areas.empty();
}

void testPrompts(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        PanelModel m = modelWith(Lids::Both);
        m.language = language;
        // The recommendation after changing the output: Yes, No and "Don't ask again", which closes it and turns the
        // question off (the caller saves it to panel.json)
        for (const char* output : {kOutputVrchat, kOutputLivelink, kOutputModule}) {
            EyePanel panel(fonts);
            CHECK(panel.outputPrompt());
            panel.showPrompt(output);
            panel.render(m);
            CHECK(hits(panel, PanelAction::PromptYes).size() == 1 && hits(panel, PanelAction::PromptNo).size() == 1);
            CHECK(hits(panel, PanelAction::PromptNever).size() == 1 && panel.hitAreas().size() == 3);
            CHECK(promptButtonsFit(panel));
            const PanelHit never = press(panel, PanelAction::PromptNever);
            CHECK(never.action == PanelAction::PromptNever && never.arg == argOfOutput(output));
            CHECK(!panel.promptOpen() && !panel.outputPrompt());
        }
        // The update prompt keeps its two
        {
            EyePanel panel(fonts);
            panel.showUpdatePrompt("0.11.0");
            panel.render(m);
            CHECK(hits(panel, PanelAction::UpdateConfirm).size() == 1 && hits(panel, PanelAction::PromptNever).empty());
            CHECK(panel.hitAreas().size() == 2 && promptButtonsFit(panel));
        }
        // The user calibration's (the eye cameras turned on without one): "Do it now" opens the eye cameras tab,
        // "Later" closes it; asked at most once while the panel runs, and never over another prompt
        {
            EyePanel panel(fonts);
            CHECK(panel.askUserCalib() && panel.promptOpen() && panel.userCalibPromptOpen());
            CHECK(!panel.askUserCalib());
            panel.render(m);
            CHECK(hits(panel, PanelAction::UserCalibNow).size() == 1);
            CHECK(hits(panel, PanelAction::UserCalibLater).size() == 1);
            CHECK(panel.hitAreas().size() == 2 && promptButtonsFit(panel));
            CHECK(press(panel, PanelAction::UserCalibLater).action == PanelAction::None && !panel.promptOpen());
            CHECK(!panel.askUserCalib() && !panel.promptOpen());
        }
        {
            EyePanel panel(fonts);
            panel.showPrompt(kOutputVrchat);
            CHECK(!panel.askUserCalib() && !panel.userCalibPromptOpen());
            panel.render(m);
            CHECK(press(panel, PanelAction::PromptNo).action == PanelAction::PromptNo);
            CHECK(panel.outputPrompt());  // (No leaves the question on)
            CHECK(panel.askUserCalib());
            panel.render(m);
            CHECK(press(panel, PanelAction::UserCalibNow).action == PanelAction::None);
            CHECK(!panel.promptOpen() && panel.tab() == PanelTab::Eyecam);
        }
        // "Ask when changing output" on the "Having trouble" page (not on "Version"): On / Off, kept by the panel (the
        // caller saves it), inside the card
        {
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Advanced);
            panel.setAdvPage(AdvPage::Version);
            panel.render(m);
            CHECK(hits(panel, PanelAction::OutputPromptSet).empty());
            panel.setAdvPage(AdvPage::Trouble);
            panel.render(m);
            CHECK(hits(panel, PanelAction::OutputPromptSet).size() == 2);
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::OutputPromptSet)) {
                CHECK(area.x >= 400 && area.y >= 110 && area.y + area.h <= 676);
            }
            const PanelHit off = pressArg(panel, PanelAction::OutputPromptSet, 0);
            CHECK(off.action == PanelAction::OutputPromptSet && !panel.outputPrompt());
            panel.render(m);
            CHECK(pressArg(panel, PanelAction::OutputPromptSet, 0).action == PanelAction::None);
            panel.render(m);
            CHECK(pressArg(panel, PanelAction::OutputPromptSet, 1).action == PanelAction::OutputPromptSet);
            CHECK(panel.outputPrompt());
        }
    }
}

void testUpdateBeta(const FontSet& fonts) {
    // "Get test versions" on the Version page: On / Off, kept by the panel (the caller saves it); the page fits with the
    // badge, the keep-hint and a test version on offer, in both languages and every update state
    EyePanel panel(fonts);
    PanelModel m = modelWith(Lids::Both, false);
    m.update.state = frame_updater::UpdateState::UpToDate;
    m.update.current = "0.7.10";
    m.update.latest = "0.7.10";
    panel.setTab(PanelTab::Advanced);
    panel.setAdvPage(AdvPage::Version);
    panel.render(m);
    CHECK(!panel.updateBeta());
    CHECK(hits(panel, PanelAction::UpdateBeta).size() == 2);
    const PanelHit on = pressArg(panel, PanelAction::UpdateBeta, 1);
    CHECK(on.action == PanelAction::UpdateBeta && on.arg == 1 && panel.updateBeta());
    panel.render(m);
    // Pressing the chosen one again changes nothing (nothing to save)
    CHECK(pressArg(panel, PanelAction::UpdateBeta, 1).action == PanelAction::None && panel.updateBeta());
    panel.render(m);
    CHECK(pressArg(panel, PanelAction::UpdateBeta, 0).action == PanelAction::UpdateBeta && !panel.updateBeta());

    using frame_updater::UpdateState;
    for (const bool beta : {false, true}) {
        for (const Language language : {Language::Ja, Language::En}) {
            for (const UpdateState state : {UpdateState::Unknown, UpdateState::UpToDate, UpdateState::Available,
                                            UpdateState::Installing, UpdateState::Installed, UpdateState::CheckFailed,
                                            UpdateState::InstallFailed}) {
                for (const bool onTest : {false, true}) {
                    PanelModel u = m;
                    u.language = language;
                    u.update.state = state;
                    u.update.checkedAt = 1791287109;
                    u.update.error = "network";
                    u.update.version = "0.7.11-beta.1";
                    u.update.step = "download";
                    u.update.installable = true;
                    u.update.notes = std::string(400, 'x');
                    u.update.current = onTest ? "0.7.11-beta.2" : "0.7.10";
                    u.update.latest = beta ? "0.7.11-beta.12" : "0.7.11";
                    u.update.prerelease = beta;
                    u.update.testVersion = beta ? "" : "0.7.11-beta.12";
                    EyePanel p(fonts);
                    p.setUpdateBeta(beta);
                    p.setTab(PanelTab::Advanced);
                    p.setAdvPage(AdvPage::Version);
                    p.render(u);
                    CHECK(p.advancedMaxScroll() == 0.0 && !p.wantsScroll());
                    CHECK(hits(p, PanelAction::UpdateBeta).size() == 2);
                    for (const EyePanel::HitArea& area : p.hitAreas()) {
                        if (area.hit.action == PanelAction::Tab || area.x < 400) continue;
                        CHECK(area.y >= 110 && area.y + area.h <= 676);
                    }
                }
            }
        }
    }
}

void testDiagFromEyecam(const FontSet& fonts) {
    // The eye cameras tab's "Diagnostics": the page on the Advanced tab, "Back" to "Having trouble"
    EyePanel panel(fonts);
    panel.setAdvPage(AdvPage::Tools);
    panel.setTab(PanelTab::Eyecam);
    PanelModel m = eyecamIn("idle", false);
    m.eyecam.status.locked = false;
    m.eyecam.status.hasBuffers = true;
    m.eyecam.status.hasSearch = true;
    m.eyecam.status.search = "no_video";
    panel.render(m);
    CHECK(press(panel, PanelAction::DiagOpen).action == PanelAction::DiagOpen);
    CHECK(panel.tab() == PanelTab::Advanced && panel.diagOpen() && panel.advPage() == AdvPage::Trouble);
    panel.render(m);
    CHECK(press(panel, PanelAction::DiagClose).action == PanelAction::None);
    panel.render(m);
    CHECK(panel.advPageShown() && panel.advPage() == AdvPage::Trouble && hits(panel, PanelAction::DiagOpen).size() == 1);
    // The version history comes back to "Version"
    pressArg(panel, PanelAction::AdvancedPage, static_cast<int>(AdvPage::Version));
    panel.render(m);
    CHECK(press(panel, PanelAction::HistoryOpen).action == PanelAction::HistoryOpen);
    panel.render(m);
    CHECK(press(panel, PanelAction::HistoryClose).action == PanelAction::None);
    CHECK(panel.advPageShown() && panel.advPage() == AdvPage::Version);
}

void testPagesFit(const FontSet& fonts) {
    // Every sub-page fits its view (no ▲ / ▼, nothing cut), with eyecam-rec and without, in both languages, with
    // records, an eye log that failed and keys locked by the command line. All but "Having trouble", whose last row,
    // "Ask when changing output", is scrolled to with the eye camera speed and three records above it
    for (const bool eyecam : {true, false}) {
        for (const Language language : {Language::Ja, Language::En}) {
            for (const AdvPage page : {AdvPage::Version, AdvPage::Trouble, AdvPage::Tools, AdvPage::Files,
                                       AdvPage::Data}) {
                EyePanel panel(fonts);
                PanelModel m = modelWith(Lids::Both, eyecam);
                m.language = language;
                m.records.list = records(10);
                m.recording.error = "can't create ~/.local/share/frameeyeosc/recordings: Read-only file system";
                m.status.locked = {"output", "port", "raw", "lid_open", "independent_eyes", "gaze_offset_y",
                                   "steamlink_params", "native_eyes", "camera_lids", "pupil_bits"};
                m.update.state = frame_updater::UpdateState::Available;
                m.update.installable = true;
                m.update.latest = "0.7.6";
                m.update.notes = std::string(300, 'y');
                // (with "Having trouble"'s eye camera speed and the rate under it)
                m.eyeRate.setting.exists = true;
                m.eyeRate.setting.min = 15;
                m.status.tracking = true;
                m.status.trackerRate = 15;
                panel.setTab(PanelTab::Advanced);
                panel.setAdvPage(page);
                panel.render(m);
                if (page == AdvPage::Trouble) {
                    // Scrolled only a little (less than a third of the view), to the row
                    CHECK(panel.advancedMaxScroll() > 0.0 && panel.advancedMaxScroll() < 100.0);
                    CHECK(panel.wantsScroll() && !hits(panel, PanelAction::AdvancedScroll).empty());
                    // (before scrolling too: what runs past the view can't be pressed)
                    for (const EyePanel::HitArea& area : panel.hitAreas()) {
                        if (area.hit.action == PanelAction::Tab || area.x < 400) continue;
                        CHECK(area.y >= 110 && area.y + area.h <= 676);
                    }
                    CHECK(panel.scroll(200));
                    panel.render(m);
                    CHECK(hits(panel, PanelAction::OutputPromptSet).size() == 2);
                } else {
                    CHECK(panel.advancedMaxScroll() == 0.0);
                    CHECK(!panel.wantsScroll());
                    CHECK(hits(panel, PanelAction::AdvancedScroll).empty());
                    CHECK(!panel.scroll(40));
                }
                // Everything below the sub-tabs, inside the card
                for (const EyePanel::HitArea& area : panel.hitAreas()) {
                    if (area.hit.action == PanelAction::Tab || area.x < 400) continue;
                    CHECK(area.y >= 110 && area.y + area.h <= 676);
                }
            }
        }
    }
}

void testRecords(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both, false);
        m.language = language;
        m.records.dir = "/home/steamos/.local/state/frameeyeosc/reports";
        // None yet: "All records" can't be pressed
        panel.setAdvPage(AdvPage::Trouble);
        panel.setTab(PanelTab::Advanced);
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).empty() && hits(panel, PanelAction::RecordsAll).empty());
        // The newest three, each with "View"
        m.records.list = records(10);
        panel.render(m);
        const std::vector<EyePanel::HitArea> rows = hits(panel, PanelAction::RecordOpen);
        CHECK(rows.size() == 3);
        if (rows.size() != 3) continue;
        CHECK(rows[0].y < rows[1].y && rows[1].y < rows[2].y);
        // One opened: the caller reads it (RecordOpen comes back), the view shows only "Back" and the tabs
        const PanelHit open = panel.pointerDown(rows[1].x + rows[1].w / 2, rows[1].y + rows[1].h / 2, 0.0);
        panel.pointerUp();
        CHECK(open.action == PanelAction::RecordOpen);
        CHECK(panel.recordShown() == m.records.list[1].folder);
        m.records.opened = m.records.list[1];
        m.records.openedFound = true;
        m.records.opened.flow = {{m.records.opened.start, report::Source::Panel, "[fit] eye fit, IPD 69.6 mm, dashboard open"}};
        m.records.files = {{"report.txt", 4000}, {"logs.txt", 86000}, {"summary.json", 2000}};
        panel.render(m);
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::RecordBack ||
                  area.hit.action == PanelAction::PreviewOpen);
        }
        CHECK(!panel.wantsScroll() && !panel.advPageShown());
        // ...gone meanwhile: still a way back
        m.records.openedFound = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordBack).size() == 1);
        CHECK(press(panel, PanelAction::RecordBack).action == PanelAction::None);
        CHECK(panel.recordShown().empty() && panel.advPageShown() && panel.advPage() == AdvPage::Trouble);

        // All of them: taller than the view, scrolled from the top, the caller reads them again
        panel.render(m);
        CHECK(press(panel, PanelAction::RecordsAll).action == PanelAction::RecordsAll);
        CHECK(panel.recordsAllOpen());
        panel.render(m);
        CHECK(panel.wantsScroll());
        const double max = panel.recordsMaxScroll();
        CHECK(max > 0 && panel.recordsScroll() == 0.0);
        EyePanel::HitArea up;
        EyePanel::HitArea down;
        CHECK(!arrow(panel, -1, up) && arrow(panel, 1, down));
        // Only those that show can be pressed, and only the part of them that shows
        const double viewBottom = down.y + down.h;
        std::vector<EyePanel::HitArea> shown = hits(panel, PanelAction::RecordOpen);
        CHECK(shown.size() >= 6 && shown.size() < 10);
        for (const EyePanel::HitArea& area : shown) CHECK(area.y + area.h <= viewBottom + 1e-6);
        // Kept within the list
        CHECK(!panel.scroll(-50));
        CHECK(panel.scroll(1e6));
        CHECK(std::fabs(panel.recordsScroll() - max) < 1e-6);
        CHECK(!panel.scroll(10));
        panel.render(m);
        CHECK(arrow(panel, -1, up) && !arrow(panel, 1, down));
        const double viewTop = up.y;
        shown = hits(panel, PanelAction::RecordOpen);
        CHECK(!shown.empty());
        for (const EyePanel::HitArea& area : shown) CHECK(area.y >= viewTop - 1e-6);
        // ▲: a third of the view
        CHECK(pressArrow(panel, -1));
        CHECK(std::fabs(panel.recordsScroll() - std::max(0.0, max - (viewBottom - viewTop) / 3)) < 1e-6);
        panel.render(m);
        // The oldest opened from there: "Back" comes back to the list, where it was
        CHECK(panel.scroll(1e6));
        panel.render(m);
        shown = hits(panel, PanelAction::RecordOpen);
        if (!shown.empty()) {
            const EyePanel::HitArea last = shown.back();
            CHECK(panel.pointerDown(last.x + last.w / 2, last.y + last.h / 2, 0.0).action == PanelAction::RecordOpen);
            panel.pointerUp();
            CHECK(panel.recordShown() == m.records.list.back().folder);
            CHECK(!panel.recordsAllOpen() && !panel.wantsScroll());
            panel.render(m);
            CHECK(press(panel, PanelAction::RecordBack).action == PanelAction::None);
            CHECK(panel.recordsAllOpen() && std::fabs(panel.recordsScroll() - max) < 1e-6);
            panel.render(m);
            // ...and from the list to "Having trouble"
            CHECK(press(panel, PanelAction::RecordBack).action == PanelAction::None);
            CHECK(!panel.recordsAllOpen() && panel.advPageShown() && panel.advPage() == AdvPage::Trouble);
        }
        // Another tab closes them all
        panel.render(m);
        press(panel, PanelAction::RecordsAll);
        panel.render(m);
        pressTab(panel, PanelTab::Basic);
        CHECK(panel.tab() == PanelTab::Basic && !panel.recordsAllOpen());
        panel.setTab(PanelTab::Advanced);
        CHECK(panel.advPageShown());
    }
}

void testRecordBars(const FontSet& fonts) {
    // A failed fit: "View record" in its box, once its record is written; pressing it shows the record on the Advanced
    // tab
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::EyeFit);
        PanelModel m = modelWith(Lids::Valve, false);
        m.fit.phase = gaze_fit::Phase::Failed;
        m.fit.failure = gaze_fit::Failure::Unsteady;
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).empty());
        m.records.lastFit = "fit_2026-10-06_20-45-09";
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).size() == 1);
        CHECK(hits(panel, PanelAction::FitStart).size() == 1 && hits(panel, PanelAction::FitMenu).size() == 1);
        CHECK(press(panel, PanelAction::RecordOpen).action == PanelAction::RecordOpen);
        CHECK(panel.tab() == PanelTab::Advanced && panel.recordShown() == "fit_2026-10-06_20-45-09");
        CHECK(panel.advPage() == AdvPage::Trouble);
        panel.render(m);
        CHECK(press(panel, PanelAction::RecordBack).action == PanelAction::None);
        CHECK(panel.advPageShown() && panel.advPage() == AdvPage::Trouble);
        // Stopped (no failure), or with "Fine-tune" open: no button
        panel.setTab(PanelTab::EyeFit);
        m.fit.failure = gaze_fit::Failure::Cancelled;
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).empty());
        m.fit.failure = gaze_fit::Failure::NoMovement;
        panel.setFitDetails(true);
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).empty());
    }
    // A failed calibration from the eye cameras' page, and the setup's (3)
    for (const bool setUp : {true, false}) {
        for (const Language language : {Language::Ja, Language::En}) {
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Eyecam);
            PanelModel m = eyecamIn("error", setUp);
            m.language = language;
            m.eyecam.lastRun = eyecam::Run::CalibWear;
            m.eyecam.status.calibFailedEye = "LR";
            m.eyecam.status.message =
                "両目の瞳がうまく見えなかった（HMD のかぶり方を直して、もう一度）[左 2/81・右 5/81、15 必要]";
            panel.render(m);
            CHECK(hits(panel, PanelAction::RecordOpen).empty());
            m.records.lastCalib = "calib-wear_2026-10-06_19-43-02";
            panel.render(m);
            const std::vector<EyePanel::HitArea> bar = hits(panel, PanelAction::RecordOpen);
            CHECK(bar.size() == 1);
            CHECK(hits(panel, PanelAction::EyecamCalib).size() == 1 && hits(panel, PanelAction::EyecamBack).size() == 1);
            // Inside the card, apart from the buttons
            if (bar.size() == 1) {
                CHECK(bar[0].y + bar[0].h <= 676);
                for (const EyePanel::HitArea& area : hits(panel, PanelAction::EyecamCalib)) {
                    CHECK(bar[0].y + bar[0].h <= area.y || area.y + area.h <= bar[0].y);
                }
            }
            CHECK(press(panel, PanelAction::RecordOpen).action == PanelAction::RecordOpen);
            CHECK(panel.recordShown() == "calib-wear_2026-10-06_19-43-02");
        }
    }
}

/**
 * eyecam-rec idle after a "calib wear" that went through without one eye.
 * @param setup the setup's (its done screen), or one from the usual page
 * @param widen "measured" or "default"
 * @return the model
 */
PanelModel partialResult(bool setup, const char* widen) {
    PanelModel m = eyecamIn("idle", true);
    eyecam::Status before = m.eyecam.status;
    before.state = eyecam::State::Calibrating;
    before.protocol = eyecam::kCalibWearCommand;
    before.stepCount = 6;
    before.stepIndex = 5;
    if (setup) before.setupDone = false;
    if (!setup) m.eyecam.flow.follow(m.eyecam.status, 0.0);
    m.eyecam.flow.follow(before, 0.5);
    m.eyecam.status.lastCalibWiden = widen;
    m.eyecam.status.calibFailedEye = "R";
    m.eyecam.status.message = "校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ）[12/486、90 必要]";
    m.eyecam.flow.follow(m.eyecam.status, 1.0);
    m.eyecam.lastRun = eyecam::Run::CalibWear;
    return m;
}

void testPartialResult(const FontSet& fonts) {
    // One eye on its earlier values: on, or this wear's calibration again (the setup's done screen and the page's)
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Eyecam);
    for (const bool setup : {true, false}) {
        PanelModel m = partialResult(setup, "measured");
        CHECK(setup ? m.eyecam.flow.result() == eyecam::SetupResult::Done
                    : m.eyecam.flow.calibResult() == eyecam::CalibResult::Measured);
        panel.render(m);
        CHECK(hits(panel, PanelAction::SetupProceed).size() == 1);
        std::vector<EyePanel::HitArea> calib = hits(panel, PanelAction::EyecamCalib);
        CHECK(calib.size() == 1);
        if (calib.size() == 1) CHECK(calib[0].hit.arg == static_cast<int>(eyecam::Calib::Wear));
        // ...without a failed eye, as before: the done screen's one button (the page's calibrations not under it)
        m.eyecam.status.calibFailedEye.clear();
        panel.render(m);
        CHECK(hits(panel, PanelAction::SetupProceed).size() == 1);
        if (setup) CHECK(hits(panel, PanelAction::EyecamCalib).empty());
    }
    // A user calibration after it (calib_failed_eye kept from the wear's): its own result, no "again"
    {
        PanelModel m = eyecamIn("idle", true);
        m.eyecam.status.calibFailedEye = "R";
        eyecam::Status before = m.eyecam.status;
        before.state = eyecam::State::Calibrating;
        before.protocol = eyecam::kCalibUserCommand;
        before.stepCount = 4;
        before.stepIndex = 3;
        m.eyecam.flow.follow(m.eyecam.status, 0.0);
        m.eyecam.flow.follow(before, 0.5);
        m.eyecam.flow.follow(m.eyecam.status, 1.0);
        m.eyecam.lastRun = eyecam::Run::CalibUser;
        CHECK(m.eyecam.flow.calibResult() == eyecam::CalibResult::User);
        panel.render(m);
        CHECK(hits(panel, PanelAction::SetupProceed).size() == 1);
        CHECK(hits(panel, PanelAction::EyecamCalib).empty());
    }
}

void testCalibNeedsLids(const FontSet& fonts) {
    // camera_lids off: the page's calibrations can't be pressed (eyecam-rec doesn't process the video then); on: they can
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Eyecam);
    PanelModel m = eyecamIn("idle");
    m.eyecam.status.calibState = eyecam::kCalibWearBit | eyecam::kCalibAutoBit;
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamCalib).size() == 2);
    m.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
    panel.render(m);
    CHECK(hits(panel, PanelAction::EyecamCalib).empty());
    // The switch to turn it on again: on the Basic tab
    panel.setTab(PanelTab::Basic);
    panel.render(m);
    CHECK(hits(panel, PanelAction::SetBool, key::kCameraLids).size() == 2);
}

void testWayOut(const FontSet& fonts) {
    // Every screen of the eye cameras tab and of the Advanced tab's recording offers a usable control
    struct Screen {
        const char* name;
        PanelModel model;
        PanelTab tab;
    };
    std::vector<Screen> screens;
    const auto add = [&](const char* name, PanelModel m, PanelTab tab = PanelTab::Eyecam) {
        screens.push_back({name, m, tab});
    };
    add("page", eyecamIn("idle"));
    add("page, waiting for the tool", eyecamIn("waiting_fds"));
    {
        PanelModel m = eyecamIn("calibrating");
        m.eyecam.lastRun = eyecam::Run::CalibWear;
        m.eyecam.status.stepLabel = "close";
        m.eyecam.status.stepIndex = 1;
        m.eyecam.status.stepCount = 6;
        add("page, calibrating", m);
        m.eyecam.status.stepLabel.clear();
        add("page, calibrating, waiting for the video", m);
    }
    for (const eyecam::Run run : {eyecam::Run::CalibWear, eyecam::Run::CalibUser}) {
        for (const int bits : {eyecam::kCalibAutoBit, eyecam::kCalibWearBit | eyecam::kCalibAutoBit}) {
            PanelModel m = eyecamIn("error");
            m.eyecam.lastRun = run;
            m.eyecam.status.calibState = bits;
            add("page, calibration error", m);
            m.eyecam.busy = true;  // a command on its way: the retry waits, "Back" doesn't
            add("page, calibration error, busy", m);
        }
    }
    {
        PanelModel m = eyecamIn("idle", false);
        m.eyecam.password = eyecam::PasswordState::NotSet;
        m.eyecam.status.autoGrab = "missing";
        m.eyecam.status.hasBuffers = false;
        m.eyecam.status.state = eyecam::State::WaitingFds;
        m.eyecam.status.stateText = "waiting_fds";
        add("setup (1)", m);
        m.eyecam.password = eyecam::PasswordState::Set;
        add("setup (2)", m);
    }
    add("setup (3)", eyecamIn("idle", false));
    {
        PanelModel m = eyecamIn("calibrating", false);
        m.eyecam.lastRun = eyecam::Run::CalibWear;
        m.eyecam.status.stepLabel = "widen";
        m.eyecam.status.stepIndex = 3;
        m.eyecam.status.stepCount = 6;
        add("setup (3), calibrating", m);
        PanelModel e = eyecamIn("error", false);
        e.eyecam.lastRun = eyecam::Run::CalibWear;
        add("setup (3), error", e);
        // The setup's calibration ending: widening on the standard values, or done
        for (const char* widen : {"default", "measured"}) {
            PanelModel r = eyecamIn("idle", true);
            eyecam::Status before = r.eyecam.status;
            before.state = eyecam::State::Calibrating;
            before.setupDone = false;
            r.eyecam.flow.follow(before, 0.0);
            r.eyecam.status.lastCalibWiden = widen;
            r.eyecam.flow.follow(r.eyecam.status, 1.0);
            add("setup's result", r);
        }
        // ...one eye on its earlier values (the setup's, and the page's)
        for (const char* widen : {"default", "measured"}) {
            add("setup's result, one eye", partialResult(true, widen));
            add("page's result, one eye", partialResult(false, widen));
        }
        PanelModel both = eyecamIn("error", false);
        both.eyecam.lastRun = eyecam::Run::CalibWear;
        both.eyecam.status.calibFailedEye = "LR";
        both.eyecam.status.message = "両目の瞳がうまく見えなかった（HMD のかぶり方を直して、もう一度）[左 12/486・右 30/486、90 必要]";
        add("setup (3), both eyes failed", both);
    }
    {
        PanelModel m = eyecamIn("error");
        m.eyecam.lastRun = eyecam::Run::Recording;
        add("Advanced, recording error", m, PanelTab::Advanced);
        PanelModel s = eyecamIn("searching");
        add("Advanced, searching", s, PanelTab::Advanced);
        PanelModel r = eyecamIn("recording");
        r.eyecam.status.stepLabel = "widen";
        r.eyecam.status.stepIndex = 1;
        r.eyecam.status.stepCount = 9;
        add("Advanced, recording", r, PanelTab::Advanced);
    }
    EyePanel panel(fonts);
    for (const Screen& screen : screens) {
        panel.setTab(screen.tab);
        panel.render(screen.model);
        if (!hasWayOut(panel)) {
            ++gFailures;
            std::fprintf(stderr, "FAILED: no usable control on \"%s\"\n", screen.name);
        }
    }
    // The light warning, too
    panel.setTab(PanelTab::Advanced);
    panel.openEyecamConfirm(eyecam::State::Idle);
    panel.render(eyecamIn("idle"));
    CHECK(hasWayOut(panel));
}

void testToolNotice(const FontSet& fonts) {
    // Set up, the tool outdated (still works) or too old (the cameras stopped): the usual page with a card and its
    // Konsole button, and the left column's card to the tab; neither once the tool is current again
    EyePanel panel(fonts);
    for (const char* grab : {"outdated", "too_old", "current"}) {
        PanelModel m = modelWith(Lids::Both);
        eyecam::Status& e = m.eyecam.status;
        const bool current = std::string(grab) == "current";
        e.grabOutdated = !current;
        if (std::string(grab) == "too_old") {
            e.autoGrab = "too_old";
            e.state = eyecam::State::WaitingFds;
            e.stateText = "waiting_fds";
            e.hasBuffers = false;
        }
        panel.setTab(PanelTab::Eyecam);
        panel.render(m);
        // The page, not the checklist: its rows are there either way
        CHECK(hits(panel, PanelAction::LidsPage).size() == 1);
        CHECK(hits(panel, PanelAction::SetupKonsole).size() == (current ? 0u : 1u));
        if (!current) CHECK(hits(panel, PanelAction::SetupKonsole)[0].hit.arg == 0);  // install_grab.sh, not passwd
        // From another tab, the left column's card leads to the eye cameras tab
        panel.setTab(PanelTab::Basic);
        panel.render(m);
        CHECK(pointsTo(panel, PanelTab::Eyecam) == !current);
    }
    // dsp_service not answering (auto, no tool) once set up: still the usual page, with a card to install the tool
    // (passwd first while SteamOS has none) and the left column's card; the Basic tab's switch stays (set up). Not set
    // up yet: the checklist's tool step, as before
    for (const Language language : {Language::Ja, Language::En}) {
        for (const eyecam::PasswordState password : {eyecam::PasswordState::Set, eyecam::PasswordState::NotSet}) {
            PanelModel m = modelWith(Lids::Valve);
            m.language = language;
            m.eyecam.password = password;
            eyecam::Status& e = m.eyecam.status;
            e.autoGrab = "dsp_unreachable";
            e.state = eyecam::State::WaitingFds;
            e.stateText = "waiting_fds";
            e.hasBuffers = false;
            panel.setTab(PanelTab::Eyecam);
            panel.render(m);
            CHECK(hits(panel, PanelAction::LidsPage).size() == 1);
            const std::vector<EyePanel::HitArea> konsole = hits(panel, PanelAction::SetupKonsole);
            CHECK(konsole.size() == 1);
            if (konsole.size() == 1) {
                CHECK(konsole[0].hit.arg == (password == eyecam::PasswordState::NotSet ? setup_tools::kKonsolePasswd
                                                                                       : setup_tools::kKonsoleInstall));
            }
            for (const EyePanel::HitArea& area : panel.hitAreas()) {
                if (area.x > 400 && area.y > 100) CHECK(area.y + area.h <= 676 && area.x + area.w <= 1154);
            }
            panel.setTab(PanelTab::Basic);
            panel.render(m);
            CHECK(pointsTo(panel, PanelTab::Eyecam));
            CHECK(hits(panel, PanelAction::SetBool, key::kCameraLids).size() >= 1);
            e.setupDone = false;
            panel.setTab(PanelTab::Eyecam);
            panel.render(m);
            CHECK(hits(panel, PanelAction::LidsPage).empty() && hits(panel, PanelAction::SetBool, key::kCameraLids).empty());
        }
    }
}

/**
 * "Measure IPD": its button at the footer's left for everyone (not only with the developer's checks), and its pages in
 * place of the tab's while it is open (waiting for the dial, measuring, a result with the scale, that's it, couldn't
 * measure): each with its own buttons in one row inside the card, nothing of the fit's; the lines in the view. With
 * PANEL_TEST_PNG_DIR the pages and lines as PNGs.
 */
void testIpdPage(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    using ipd_screen::Phase;
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const UiText& t = uiText(language);
        for (const bool dev : {false, true}) {
            EyePanel panel(fonts);
            panel.setDevTools(dev);
            panel.setTab(PanelTab::EyeFit);
            PanelModel m = modelWith(Lids::Valve, false);
            m.language = language;
            panel.render(m);
            const std::vector<EyePanel::HitArea> open = hits(panel, PanelAction::IpdOpen);
            const std::vector<EyePanel::HitArea> fit = hits(panel, PanelAction::FitStart);
            CHECK(open.size() == 1 && fit.size() == 1);
            if (open.size() != 1 || fit.size() != 1) continue;
            // (at the footer's left, under everything else, inside the card)
            CHECK(open[0].x <= 440 && open[0].y > fit[0].y + fit[0].h + 300 && open[0].y + open[0].h <= 676);
            CHECK(open[0].hit.arg == 1);
            if (dev) continue;
            const std::string stamp = "_" + lang + "_2026-12-24_21-10-00.png";
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/ipd_button" + stamp);
            // Its pages: the buttons it has, left to right, in one row in the card, apart from each other; all different
            std::vector<std::vector<uint8_t>> drawn;
            const auto page = [&](const std::string& name, const std::vector<PanelAction>& buttons) {
                panel.render(m);
                std::vector<EyePanel::HitArea> row;
                for (const EyePanel::HitArea& area : panel.hitAreas()) {
                    CHECK(area.y + area.h <= 680);
                    if (area.x >= 416 && area.y > 90) row.push_back(area);
                }
                std::sort(row.begin(), row.end(), [](const auto& a, const auto& b) { return a.x < b.x; });
                CHECK(row.size() == buttons.size());
                for (size_t i = 0; i < row.size() && i < buttons.size(); ++i) {
                    CHECK(row[i].hit.action == buttons[i] && row[i].y == row[0].y && row[i].h >= 50);
                    CHECK(row[i].x >= 438 && row[i].x + row[i].w <= 1154.5);
                    if (i > 0) CHECK(row[i].x >= row[i - 1].x + row[i - 1].w + 8);
                }
                for (const std::vector<uint8_t>& other : drawn) CHECK(other != panel.toRgba());
                drawn.push_back(panel.toRgba());
                if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/ipd_page_" + name + stamp);
            };
            const PanelAction stop = PanelAction::IpdClose;
            const PanelAction again = PanelAction::IpdOpen;
            const PanelAction back = PanelAction::IpdBack;
            const PanelAction over = PanelAction::IpdStartOver;
            // Waiting for the dial: narrow, wide, past an end, nearly there (the labels moved apart)
            m.ipd.phase = Phase::Prepare;
            m.ipd.settingMm = 60.0;
            page("prepare", {stop});
            m.ipd.settingMm = 63.3;
            page("prepare_nearly", {stop});
            m.ipd.settingMm = 57.6;
            page("prepare_end", {stop});
            // ...there, but the eyes aren't seen
            m.ipd.settingMm = 63.9;
            m.ipd.eyesWanted = true;
            page("prepare_eyes", {stop});
            m.ipd.eyesWanted = false;
            m.ipd.narrower = true;
            m.ipd.settingMm = 70.4;
            page("prepare_wide", {stop});
            // ...once more, an earlier result kept; after a measurement that read wrong away from the middle
            m.ipd.narrower = false;
            m.ipd.settingMm = 60.0;
            m.ipd.kept = 60;
            page("prepare_again", {back});
            m.ipd.narrower = true;
            m.ipd.settingMm = 69.6;
            m.ipd.rangeHighMm = 65.7;
            page("prepare_again_near", {back});
            // Measuring; past the usual time still measuring, another line under the big one
            m.ipd = ipd_screen::View();
            m.ipd.phase = Phase::Measuring;
            m.ipd.progress = 0.6;
            m.ipd.secondsLeft = 6;
            m.ipd.settingMm = 64.0;
            page("measuring", {stop});
            m.ipd.overtime = true;
            m.ipd.progress = 0.8;
            m.ipd.secondsLeft = 12;
            page("measuring_overtime", {stop});
            // The first result, the dial followed, on it, near enough to it
            const auto result = [&](const std::string& name, std::vector<double> results, double setting, bool matched,
                                    bool okAsIs = false) {
                m.ipd = ipd_screen::View();
                m.ipd.phase = Phase::Result;
                m.ipd.target = 60;
                m.ipd.estimateMm = 60.1;
                m.ipd.settingMm = setting;
                m.ipd.matched = matched;
                m.ipd.okAsIs = okAsIs;
                const size_t count = results.size();
                m.ipd.results = std::move(results);
                page(name, count > 1 ? std::vector<PanelAction> {over, again, stop} : std::vector<PanelAction> {again, stop});
            };
            result("result", {60.1}, 64.0, false);
            result("result_nearly", {60.1}, 61.3, false);
            result("result_no_setting", {60.1}, NAN, false);
            result("matched", {60.1}, 60.0, true);
            result("matched_near", {60.1}, 60.9, true);
            result("overshot", {60.1}, 58.6, false);
            // ...the setting fine as it was: on the width measured, beside it
            result("fine", {60.1}, 60.4, true, true);
            result("fine_near", {60.1}, 62.0, true, true);
            // ...from the second on, each and the average
            result("result_second", {60.4, 59.7, 60.1}, 64.0, false);
            result("result_many", std::vector<double>(12, 60.1), 64.0, false);
            result("matched_second", {60.4, 59.7, 60.1}, 60.0, true);
            result("fine_near_second", {60.4, 59.7, 60.1}, 62.0, true, true);
            result("fine_near_many", std::vector<double>(12, 60.1), 58.2, true, true);
            result("result_second_no_setting", {60.4, 59.7}, NAN, false);
            // At the scale's ends the labels stay inside
            result("result_end", {60.1}, 69.9, false);
            m.ipd.target = 58;
            m.ipd.settingMm = 57.6;
            page("result_narrow_end", {again, stop});
            m.ipd.target = 70;
            m.ipd.settingMm = 69.2;
            page("result_wide_end", {again, stop});
            // Couldn't measure: with an earlier result kept, without; the longest text of each kind
            const auto failed = [&](const std::string& name, ipd_screen::Failure failure, int kept) {
                m.ipd = ipd_screen::View();
                m.ipd.phase = Phase::Failed;
                m.ipd.failure = failure;
                m.ipd.settingMm = 64.0;
                m.ipd.kept = kept;
                page(name, {kept > 0 ? back : stop, again});
            };
            failed("failed", ipd_screen::Failure::TooFew, 0);
            failed("failed_kept", ipd_screen::Failure::TooFew, 60);
            failed("failed_faroff_kept", ipd_screen::Failure::FarOff, 60);
            failed("failed_range_kept", ipd_screen::Failure::OutOfRange, 60);
            failed("failed_cameras", ipd_screen::Failure::NoCameras, 0);
            failed("failed_no_setting", ipd_screen::Failure::NoSetting, 0);
            failed("failed_geometry", ipd_screen::Failure::NoGeometry, 0);
            // Closed: the tab as before
            m.ipd = ipd_screen::View();
            panel.render(m);
            CHECK(hits(panel, PanelAction::IpdClose).empty() && hits(panel, PanelAction::FitStart).size() == 1);
            // The lines in the view
            std::vector<uint8_t> rgba;
            const std::string dir = pngDir != nullptr ? std::string(pngDir) + "/" : std::string();
            ipd_screen::View v;
            const auto line = [&](const std::string& name, double progress, int seconds) {
                renderCaption(fonts, ipd_screen::caption(t, v), progress, seconds, rgba,
                              pngDir != nullptr ? dir + "ipd_caption_" + name + stamp : "");
                CHECK(rgba.size() == static_cast<size_t>(kCaptionImageW) * kCaptionImageH * 4);
            };
            v.phase = Phase::Prepare;
            v.settingMm = 60.0;
            line("prepare", 0.0, 0);
            v.narrower = true;
            v.settingMm = 70.4;
            line("prepare_wide", 0.0, 0);
            v.eyesWanted = true;
            line("prepare_eyes", 0.0, 0);
            v.eyesWanted = false;
            v.phase = Phase::Measuring;
            line("measuring", 0.6, 6);
            v.overtime = true;
            line("measuring_overtime", 0.8, 12);
            v.overtime = false;
            v.phase = Phase::Result;
            v.target = 60;
            v.estimateMm = 60.1;
            v.settingMm = 63.9;
            line("advise", 0.0, 0);
            v.settingMm = 60.0;
            v.matched = true;
            line("matched", 0.0, 0);
            v.settingMm = 61.9;
            v.okAsIs = true;
            line("fine", 0.0, 0);
            v.phase = Phase::Failed;
            line("failed", 0.0, 0);
        }
    }
}

void testFitRunning(const FontSet& fonts) {
    // Before: the fit's buttons, no "Stop"
    EyePanel panel(fonts);
    panel.setTab(PanelTab::EyeFit);
    PanelModel m = modelWith(Lids::Valve, false);
    panel.render(m);
    CHECK(hits(panel, PanelAction::FitStart).size() == 1 && hits(panel, PanelAction::FitCenter).size() == 1);
    CHECK(hits(panel, PanelAction::FitStop).empty());
    // Running (started with the dashboard open, so the panel shows behind the dots): one big "Stop" low in the card
    // and the tabs; nothing else can be pressed (the rest is dimmed), in every step and mode
    for (const gaze_fit::Phase phase : {gaze_fit::Phase::Settling, gaze_fit::Phase::Capturing, gaze_fit::Phase::Reopen}) {
        for (const gaze_fit::Mode mode : {gaze_fit::Mode::Full, gaze_fit::Mode::Center}) {
            m.fit = gaze_fit::View();
            m.fit.phase = phase;
            m.fit.mode = mode;
            panel.render(m);
            const std::vector<EyePanel::HitArea> stop = hits(panel, PanelAction::FitStop);
            CHECK(stop.size() == 1);
            CHECK(stop.size() == 1 && stop[0].w >= 300 && stop[0].h >= 80 && stop[0].y > 500);
            CHECK(hits(panel, PanelAction::Tab).size() >= 5);  // the other tabs
            for (const EyePanel::HitArea& area : panel.hitAreas()) {
                CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::FitStop);
            }
        }
    }
    // Pressing "Stop" gives it to the caller (which stops the fit)
    {
        const EyePanel::HitArea stop = hits(panel, PanelAction::FitStop)[0];
        const PanelHit hit = panel.pointerDown(stop.x + stop.w / 2, stop.y + stop.h / 2, 0.0);
        panel.pointerUp();
        CHECK(hit.action == PanelAction::FitStop);
    }
    // Another tab chosen: the tab changes (the caller sees it and stops the fit)
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
        if (area.hit.arg != static_cast<int>(PanelTab::Basic)) continue;
        panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
        panel.pointerUp();
    }
    CHECK(panel.tab() == PanelTab::Basic);
    // A fit running while another tab shows (re-centering when the headset was put on): that tab as usual
    panel.render(m);
    CHECK(hits(panel, PanelAction::FitStop).empty() && panel.hitAreas().size() > hits(panel, PanelAction::Tab).size());
    // The eye preview open over the fit's tab as a fit starts (an automatic re-center): the left column (its button
    // too) can't be pressed either; the tabs and the sheet's own buttons can
    {
        EyePanel over(fonts);
        over.setTab(PanelTab::EyeFit);
        PanelModel idle = modelWith(Lids::Valve, false);
        over.render(idle);
        press(over, PanelAction::PreviewOpen);
        over.render(m);
        CHECK(over.previewOpen() && hits(over, PanelAction::PreviewClose).size() == 1);
        CHECK(hits(over, PanelAction::PreviewOpen).empty() && hits(over, PanelAction::Tab).size() >= 5);
        for (const EyePanel::HitArea& area : over.hitAreas()) {
            const PanelAction a = area.hit.action;
            CHECK(a == PanelAction::Tab || a == PanelAction::PreviewClose || a == PanelAction::PreviewSource ||
                  a == PanelAction::PreviewMirror || a == PanelAction::PreviewFreeze ||
                  a == PanelAction::PreviewCamera || a == PanelAction::PreviewMark ||
                  a == PanelAction::CameraViewOpen);
            CHECK(a == PanelAction::Tab || area.x >= 416);
        }
        // Its own buttons still work (the fit goes on behind it)
        press(over, PanelAction::PreviewMirror);
        CHECK(over.previewOpen());
        // The fit over: the left column again
        over.render(idle);
        CHECK(hits(over, PanelAction::PreviewOpen).size() == 1);
    }
    // Stopped: back to the buttons, with why
    panel.setTab(PanelTab::EyeFit);
    m.fit.phase = gaze_fit::Phase::Failed;
    m.fit.failure = gaze_fit::Failure::Cancelled;
    panel.render(m);
    CHECK(hits(panel, PanelAction::FitStop).empty() && hits(panel, PanelAction::FitStart).size() == 1);
    CHECK(hits(panel, PanelAction::FitMenu).size() == 1);
}

/**
 * The ink drawn in a column range of a surface.
 * @param surface the image (ARGB32)
 * @param x0 first column
 * @param x1 one past the last column
 * @param top first row with ink (written; -1 if none)
 * @param bottom last row with ink (written)
 * @return how many pixels have ink
 */
int inkIn(cairo_surface_t* surface, int x0, int x1, int& top, int& bottom) {
    cairo_surface_flush(surface);
    const int w = cairo_image_surface_get_width(surface);
    const int h = cairo_image_surface_get_height(surface);
    const int stride = cairo_image_surface_get_stride(surface);
    const unsigned char* data = cairo_image_surface_get_data(surface);
    int count = 0;
    top = -1;
    bottom = -1;
    for (int y = 0; y < h; ++y) {
        const auto* row = reinterpret_cast<const uint32_t*>(data + static_cast<size_t>(y) * stride);
        for (int x = std::max(0, x0); x < std::min(w, x1); ++x) {
            if ((row[x] >> 24) < 40) continue;
            ++count;
            if (top < 0) top = y;
            bottom = y;
        }
    }
    return count;
}

void testFitTabPolicy(const FontSet& fonts) {
    EyePanel panel(fonts);
    panel.setTab(PanelTab::EyeFit);
    PanelModel m = modelWith(Lids::Valve, false);
    m.config.root.set(key::kGazeOffsetX, JsonValue::makeNumber(0.012));
    m.config.root.set(key::kGazeGainUp, JsonValue::makeNumber(0.88));
    panel.render(m);
    // The whole fit and re-centering (the middle dot)
    CHECK(hits(panel, PanelAction::FitStart).size() == 1 && hits(panel, PanelAction::FitCenter).size() == 1);
    // Re-centering when put on: one switch, nothing or the middle dot; no tilt any more
    const std::vector<EyePanel::HitArea> recenter = hits(panel, PanelAction::SetAutoRecenter);
    CHECK(recenter.size() == 1);
    for (const EyePanel::HitArea& area : recenter) CHECK(area.hit.arg == 0 || area.hit.arg == 1);
    // Fine-tune: the zero point and all three gains by hand (the fit only writes the up gain now), the far-down hold;
    // no tilt and no per-eye values
    panel.setFitDetails(true);
    panel.render(m);
    for (const char* name : {key::kGazeOffsetX, key::kGazeOffsetY, key::kGazeGainX, key::kGazeGainUp,
                             key::kGazeGainDown, key::kGazeDownHoldXDeg}) {
        CHECK(hits(panel, PanelAction::Step, name).size() == 2);
    }
    for (const char* name : {key::kGazeRollDeg, key::kGazeOffsetXLeft, key::kGazeOffsetXRight, key::kGazeGainXLeft,
                             key::kGazeGainXRight}) {
        CHECK(hits(panel, PanelAction::Step, name).empty());
    }
    // Everything on the page stays inside the card
    for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
    // While the eye cameras calibrate (the user looks up and down for it), neither fit can be pressed; the rest of the
    // page can. Also from the moment the panel sent the calibration, before eyecam-rec says so
    panel.setFitDetails(false);
    m.eyecam.visible = true;
    m.eyecam.status.state = eyecam::State::Calibrating;
    panel.render(m);
    CHECK(hits(panel, PanelAction::FitStart).empty() && hits(panel, PanelAction::FitCenter).empty());
    CHECK(hits(panel, PanelAction::SetAutoRecenter).size() == 1 && hits(panel, PanelAction::FitMenu).size() == 1);
    m.eyecam.status.state = eyecam::State::Idle;
    m.eyecam.busy = true;
    m.eyecam.busyCommand = eyecam::kCalibUserCommand;
    panel.render(m);
    CHECK(hits(panel, PanelAction::FitStart).empty() && hits(panel, PanelAction::FitCenter).empty());
    // Over: back
    m.eyecam.busy = false;
    m.eyecam.busyCommand.clear();
    panel.render(m);
    CHECK(hits(panel, PanelAction::FitStart).size() == 1 && hits(panel, PanelAction::FitCenter).size() == 1);
}

/**
 * A model whose eye cameras aren't set up: eyecam-rec runs, nothing of its setup done (no camera tool yet).
 * @return the model
 */
PanelModel notSetUp() {
    PanelModel m = modelWith(Lids::Valve);
    eyecam::Status& e = m.eyecam.status;
    e.setupDone = false;
    e.autoGrab = "missing";
    e.hasBuffers = false;
    e.calibState = 0;
    e.state = eyecam::State::WaitingFds;  // (no tool: waiting for the camera buffers)
    e.stateText = "waiting_fds";
    return m;
}

/**
 * Whether every usable button besides the tab row is inside the card and at least 44 px high.
 * @param panel the panel
 * @return true if they all are
 */
bool allInsideAndTall(const EyePanel& panel) {
    for (const EyePanel::HitArea& area : panel.hitAreas()) {
        if (area.hit.action == PanelAction::Tab && area.y < 100) continue;
        // (the left column's card and the sub-tabs are not this change's; the content's own buttons are)
        if (area.x < 400) continue;
        if (area.y < 110 || area.y + area.h > 676 || area.h < 40) return false;
    }
    return true;
}

/**
 * Whether the card itself (not the left column) has a way to the eye cameras tab: the Basic tab's button, or a dashed
 * line in place of the camera rows.
 * @param panel the panel
 * @return true if there is one
 */
bool inCard(const EyePanel& panel) {
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
        if (area.hit.arg == static_cast<int>(PanelTab::Eyecam) && area.y > 100 && area.x > 400) return true;
    }
    return false;
}

/**
 * The usable choices of "How the video is taken" as last drawn.
 * @param panel the panel
 * @return their SourceChoice values, in order
 */
std::vector<int> sourceChoices(const EyePanel& panel) {
    std::vector<int> found;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::EyecamSource)) found.push_back(area.hit.arg);
    return found;
}

void testSourceCard(const FontSet& fonts) {
    using eyecam::SourceChoice;
    const int kAuto = static_cast<int>(SourceChoice::Auto);
    const int kDsp = static_cast<int>(SourceChoice::Dsp);
    const int kGrab = static_cast<int>(SourceChoice::Grab);
    // For measuring the card's texts as it draws them
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 400, 80);
    cairo_t* cr = cairo_create(surface);
    const Pen pen {cr, &fonts};
    for (const Language language : {Language::Ja, Language::En}) {
        const UiText& t = uiText(language);
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Eyecam);
        const auto card = [&](const char* source, const char* setting, const char* grab) {
            PanelModel m = modelWith(Lids::Both);
            m.language = language;
            m.eyecam.status.source = source;
            m.eyecam.status.sourceSetting = setting;
            m.eyecam.status.grabState = grab;
            return m;
        };
        // Every button of the card inside it, at least 44 px high (the page's rows above it too), the Konsole button's
        // label and the tool's line beside it at their full size
        const auto inside = [&](const PanelModel& m) {
            bool ok = allInsideAndTall(panel);
            for (const PanelAction action : {PanelAction::EyecamSource, PanelAction::SetupKonsole}) {
                for (const EyePanel::HitArea& area : hits(panel, action)) {
                    ok = ok && area.x >= 438 && area.x + area.w <= 1154 && area.h >= 42 && area.y + area.h <= 676;
                }
            }
            const eyecam::Status& s = m.eyecam.status;
            if (eyecam::sourceChoiceShown(s)) {
                const bool missing = eyecam::grabTool(s) == eyecam::GrabTool::Missing;
                const std::string label = missing ? t.srcInstall : t.srcRemove;
                ok = ok && pen.measure(label, 16, true) + 64 <= 380;
                const double buttonX = 1154 - 10 - (pen.measure(label, 16, true) + 64);
                for (const char* state : {t.srcToolIn, t.srcToolOut, t.srcToolBroken}) {
                    ok = ok && pen.measure(state, 16, false) <= buttonX - 14 - 454;
                }
                ok = ok && pen.measure(t.srcTitle, 18, true) <= 1154 - 10 - 300 - 14 - 488;
                ok = ok && pen.measure(t.srcNowGrab, 15, false) <= 1154 - 10 - 300 - 14 - 504;
            }
            return ok;
        };

        // dsp in use with auto, the tool not installed: dsp to choose (auto is set, the tool can't be), and "Install"
        PanelModel m = card("dsp", "auto", "missing");
        panel.render(m);
        CHECK(sourceChoices(panel) == std::vector<int>{kDsp});
        std::vector<EyePanel::HitArea> konsole = hits(panel, PanelAction::SetupKonsole);
        CHECK(konsole.size() == 1 && konsole[0].hit.arg == setup_tools::kKonsoleInstall);
        CHECK(inside(m));
        // ...SteamOS without a password: passwd first (sudo would fail), with why under it; still unknown: "Install"
        m.eyecam.password = eyecam::PasswordState::NotSet;
        panel.render(m);
        konsole = hits(panel, PanelAction::SetupKonsole);
        CHECK(konsole.size() == 1 && konsole[0].hit.arg == setup_tools::kKonsolePasswd);
        CHECK(sourceChoices(panel) == std::vector<int>{kDsp} && inside(m));
        CHECK(pen.measure(t.setupPassButton, 16, true) + 64 <= 380);
        m.eyecam.password = eyecam::PasswordState::Unknown;
        panel.render(m);
        konsole = hits(panel, PanelAction::SetupKonsole);
        CHECK(konsole.size() == 1 && konsole[0].hit.arg == setup_tools::kKonsoleInstall);
        // ...installed: the tool can be chosen, and removed (the buffers come from dsp_service), the password
        // whatever it is
        m = card("dsp", "auto", "ready");
        m.eyecam.password = eyecam::PasswordState::NotSet;
        panel.render(m);
        CHECK((sourceChoices(panel) == std::vector<int>{kDsp, kGrab}));
        konsole = hits(panel, PanelAction::SetupKonsole);
        CHECK(konsole.size() == 1 && konsole[0].hit.arg == setup_tools::kKonsoleUninstall);
        CHECK(inside(m));
        m = card("dsp", "dsp", "ready");
        panel.render(m);
        CHECK((sourceChoices(panel) == std::vector<int>{kAuto, kGrab}));
        CHECK(hits(panel, PanelAction::SetupKonsole).size() == 1 && inside(m));
        // ...the tool in use: "Remove" can't be pressed (switch to dsp first)
        for (const char* setting : {"grab", "auto"}) {
            m = card("grab", setting, "ready");
            panel.render(m);
            CHECK(sourceChoices(panel).size() == 2 && hits(panel, PanelAction::SetupKonsole).empty() && inside(m));
        }
        // ...installed but not usable: not to be chosen, removable while dsp is in use
        m = card("dsp", "auto", "no_cap");
        panel.render(m);
        CHECK(sourceChoices(panel) == std::vector<int>{kDsp});
        konsole = hits(panel, PanelAction::SetupKonsole);
        CHECK(konsole.size() == 1 && konsole[0].hit.arg == setup_tools::kKonsoleUninstall && inside(m));
        // ...waiting for the buffers, or after an error: the choice still there
        for (const eyecam::State state : {eyecam::State::WaitingFds, eyecam::State::Error}) {
            m = card("dsp", "dsp", "ready");
            m.eyecam.status.state = state;
            m.eyecam.status.stateText = state == eyecam::State::Error ? "error" : "waiting_fds";
            m.eyecam.status.hasBuffers = false;
            panel.render(m);
            if (hits(panel, PanelAction::LidsPage).size() == 1) {  // (the usual page, not an error's screen)
                CHECK((sourceChoices(panel) == std::vector<int>{kAuto, kGrab}) && inside(m));
            }
        }
        // ...a command on its way: nothing to choose until its reply
        m = card("dsp", "auto", "ready");
        m.eyecam.busy = true;
        panel.render(m);
        CHECK(sourceChoices(panel).empty());
        // ...recording (eyecam-rec refuses it then): shown, not to be chosen; the tool's Konsole still opens
        m = card("dsp", "auto", "missing");
        m.eyecam.status.state = eyecam::State::Recording;
        m.eyecam.status.stateText = "recording";
        panel.render(m);
        CHECK(sourceChoices(panel).empty() && hits(panel, PanelAction::SetupKonsole).size() == 1);
        // ...the tool's notice above it (outdated): the card still fits under the rows
        m = card("grab", "grab", "ready");
        m.eyecam.status.grabOutdated = true;
        panel.render(m);
        CHECK(sourceChoices(panel).size() == 2 && hits(panel, PanelAction::SetupKonsole).size() == 1 && inside(m));
        // An eyecam-rec without grab_state (no "set source"): only what is in use, nothing to press; without source,
        // no card
        for (const char* source : {"dsp", ""}) {
            m = card(source, source[0] != '\0' ? "auto" : "", "");
            panel.render(m);
            CHECK(sourceChoices(panel).empty() && hits(panel, PanelAction::SetupKonsole).empty() && inside(m));
        }
        // The card's buttons do what they say: a choice sends its setting, "Install" / "Remove" its Konsole
        m = card("dsp", "auto", "ready");
        panel.render(m);
        for (const EyePanel::HitArea& area : hits(panel, PanelAction::EyecamSource)) {
            const PanelHit hit = panel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
            panel.pointerUp();
            CHECK(hit.action == PanelAction::EyecamSource && hit.arg == area.hit.arg);
        }
    }
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
}

void testOutputCards(const FontSet& fonts) {
    // The Basic tab: three cards (VRChat, LiveLink, FrameEyeOSC), nothing more for the ETVR output removed in 0.10
    for (Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both);
        m.language = language;
        const auto with = [&](const char* output) {
            PanelModel copy = m;
            copy.config.root.set(key::kOutput, JsonValue::makeString(output));
            return copy;
        };
        for (const char* output : {kOutputVrchat, kOutputLivelink, kOutputModule}) {
            panel.render(with(output));
            const std::vector<EyePanel::HitArea> found = hits(panel, PanelAction::SetOutput);
            CHECK(found.size() == 3);
            if (found.size() != 3) continue;
            // The cards in a row, as wide as each other, in the order VRChat, LiveLink, FrameEyeOSC
            const int args[3] = {0, 2, 3};
            for (int c = 0; c < 3; ++c) {
                CHECK(found[c].hit.arg == args[c]);
                CHECK(found[c].y == found[0].y && std::fabs(found[c].w - found[0].w) < 0.5 && found[c].h > 80);
                if (c > 0) CHECK(found[c].x > found[c - 1].x + found[c - 1].w);
            }
            // Everything still fits, the rows below too
            CHECK(allInsideAndTall(panel));
            CHECK(hits(panel, PanelAction::ResetAll).size() == 1 && hits(panel, PanelAction::Quit).size() == 1);
            CHECK(hits(panel, PanelAction::Language).size() == 2 && hits(panel, PanelAction::AutostartOn).size() <= 1);
            const std::vector<EyePanel::HitArea> quit = hits(panel, PanelAction::Quit);
            if (!quit.empty()) CHECK(quit[0].y + quit[0].h <= 664);
        }
        // A config.json that still says "etvr" (until the panel brings it up to date), and an older frameeyeosc's
        // status.json, show VRChat directly
        panel.render(with(kOutputVrchat));
        const std::vector<EyePanel::HitArea> vrchat = panel.hitAreas();
        PanelModel etvr = with(kOutputRemovedEtvr);
        etvr.status.output = kOutputRemovedEtvr;
        panel.render(etvr);
        CHECK(sameButtons(panel.hitAreas(), vrchat));
        // Pressing a card switches to its output
        panel.render(with(kOutputLivelink));
        std::vector<EyePanel::HitArea> found = hits(panel, PanelAction::SetOutput);
        if (found.size() == 3) {
            const PanelHit card = panel.pointerDown(found[2].x + found[2].w / 2, found[2].y + found[2].h / 2, 0.0);
            panel.pointerUp();
            CHECK(card.action == PanelAction::SetOutput && card.arg == 3);
        }
        // Locked: drawn, nothing to press
        PanelModel locked = with(kOutputLivelink);
        locked.status.locked.push_back(key::kOutput);
        panel.render(locked);
        CHECK(hits(panel, PanelAction::SetOutput).empty());
        // The Output tab has no module row any more: the destination is chosen on the cards alone
        panel.setTab(PanelTab::Output);
        for (const char* output : {kOutputLivelink, kOutputModule}) {
            panel.render(with(output));
            CHECK(hits(panel, PanelAction::SetOutput).empty() && allInsideAndTall(panel));
        }
        // ...and "etvr" its rows for VRChat directly
        panel.render(with(kOutputVrchat));
        const std::vector<EyePanel::HitArea> direct = panel.hitAreas();
        panel.render(with(kOutputRemovedEtvr));
        CHECK(sameButtons(panel.hitAreas(), direct) && !hits(panel, PanelAction::SetBool, key::kNativeEyes).empty());
        // (FrameEyeOSC: no pupil rows, VRCFT sends them as the avatar takes them; LiveLink keeps its)
        panel.render(with(kOutputModule));
        CHECK(hits(panel, PanelAction::SetBool, key::kPupilsToVrchat).empty());
        CHECK(hits(panel, PanelAction::SetInteger, key::kPupilBits).empty());
        panel.render(with(kOutputLivelink));
        CHECK(hits(panel, PanelAction::SetBool, key::kPupilsToVrchat).size() == 2);
    }
}

/**
 * The red pixels (kDanger's, anti-aliased edges left out) right of the left column, as last drawn.
 * @param panel the panel (rendered)
 * @return how many there are
 */
int redRight(EyePanel& panel) {
    const std::vector<uint8_t>& rgba = panel.toRgba();
    const size_t w = static_cast<size_t>(panel.width());
    int count = 0;
    for (size_t y = 0; y < static_cast<size_t>(panel.height()); ++y) {
        for (size_t x = 410; x < w; ++x) {
            const uint8_t* p = &rgba[(y * w + x) * 4];
            if (p[0] > 200 && p[1] < 120 && p[2] < 110) ++count;
        }
    }
    return count;
}

void testModuleLinkError(const FontSet& fonts) {
    // A failed module link writes its own line and leaves the eye cameras' setup's alone (and the other way round)
    {
        PanelModel m = modelWith(Lids::Both);
        noteSpawnResult(m, true, "flatpak not found");
        CHECK(m.moduleLinkError == "flatpak not found" && m.eyecam.spawnError.empty());
        noteSpawnResult(m, false, "konsole: konsole not found");
        CHECK(m.eyecam.spawnError == "konsole: konsole not found" && m.moduleLinkError == "flatpak not found");
        // Opened the next time: only its own line goes
        noteSpawnResult(m, true, "");
        CHECK(m.moduleLinkError.empty() && m.eyecam.spawnError == "konsole: konsole not found");
        noteSpawnResult(m, false, "");
        CHECK(m.eyecam.spawnError.empty());
    }
    // Drawn only for FrameEyeOSC (where the link is), and only with a failure
    CHECK(moduleLinkErrorShown(kOutputModule, "flatpak not found"));
    CHECK(!moduleLinkErrorShown(kOutputModule, ""));
    for (const char* output : {kOutputVrchat, kOutputLivelink}) {
        CHECK(!moduleLinkErrorShown(output, "flatpak not found"));
    }
    for (Language language : {Language::Ja, Language::En}) {
        for (const bool camera : {true, false}) {
            EyePanel panel(fonts);
            PanelModel m = modelWith(camera ? Lids::Both : Lids::Valve);
            m.language = language;
            m.config.root.set(key::kOutput, JsonValue::makeString(kOutputModule));
            panel.setTab(PanelTab::Output);
            panel.render(m);
            const int before = redRight(panel);
            const std::vector<EyePanel::HitArea> link = hits(panel, PanelAction::OpenModulePage);
            // The red line under the link on the Output tab, the link where it was, everything still inside
            PanelModel failed = m;
            noteSpawnResult(failed, true, "flatpak not found");
            panel.render(failed);
            CHECK(redRight(panel) > before + 100);
            const std::vector<EyePanel::HitArea> still = hits(panel, PanelAction::OpenModulePage);
            CHECK(link.size() == 1 && still.size() == 1);
            if (link.size() == 1 && still.size() == 1) CHECK(link[0].y == still[0].y && link[0].x == still[0].x);
            CHECK(allInsideAndTall(panel));
            // ...and nowhere else: the Basic tab, and the eye cameras' setup at (2) (where the setup's own failure shows)
            // look as they did
            for (PanelModel* model : {&m, &failed}) model->eyecam.status = notSetUp().eyecam.status;
            panel.setSetupBegun(true);
            for (const PanelTab tab : {PanelTab::Basic, PanelTab::Eyecam}) {
                panel.setTab(tab);
                panel.render(m);
                const std::vector<uint8_t> clean = panel.toRgba();
                panel.render(failed);
                CHECK(panel.toRgba() == clean);
                if (tab != PanelTab::Eyecam) continue;
                // (the setup's own failure does show there)
                CHECK(hits(panel, PanelAction::SetupKonsole).size() == 1);
                PanelModel setupFailed = m;
                noteSpawnResult(setupFailed, false, "konsole: konsole not found");
                panel.render(setupFailed);
                CHECK(panel.toRgba() != clean);
            }
            // Another output: no line (the link isn't there either)
            PanelModel other = m;
            other.config.root.set(key::kOutput, JsonValue::makeString(kOutputLivelink));
            failed.config.root.set(key::kOutput, JsonValue::makeString(kOutputLivelink));
            panel.setTab(PanelTab::Output);
            panel.render(other);
            const std::vector<uint8_t> clean = panel.toRgba();
            panel.render(failed);
            CHECK(hits(panel, PanelAction::OpenModulePage).empty() && panel.toRgba() == clean);
        }
    }
}

void testCameraRows(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        // Not set up: the Basic tab's row leads to the eye cameras tab (no switch yet)
        PanelModel none = notSetUp();
        none.language = language;
        EyePanel panel(fonts);
        panel.render(none);
        CHECK(hits(panel, PanelAction::SetBool, key::kCameraLids).empty());
        CHECK(inCard(panel));
        CHECK(allInsideAndTall(panel));
        for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
            if (area.y > 100 && area.x > 400) CHECK(area.h >= 44);
        }
        // ...the camera-only rows aren't there: one dashed line each place instead, which leads to their tab
        panel.setTab(PanelTab::Lids);
        panel.setLidsPage(LidsPage::Look);
        panel.render(none);
        CHECK(hits(panel, PanelAction::SetLidWiden).empty() && hits(panel, PanelAction::EyecamSensitivity).empty());
        CHECK(inCard(panel) && allInsideAndTall(panel));
        panel.setLidsPage(LidsPage::Blinks);
        panel.render(none);
        CHECK(hits(panel, PanelAction::Step, key::kCameraLidFloor).empty() && inCard(panel));
        panel.setLidsPage(LidsPage::Fine);
        panel.render(none);
        CHECK(!inCard(panel));  // nothing there only for the cameras
        panel.setTab(PanelTab::Output);
        for (const char* output : {kOutputVrchat, kOutputLivelink, kOutputModule}) {
            PanelModel m = none;
            m.config.root.set(key::kOutput, JsonValue::makeString(output));
            panel.render(m);
            CHECK(hits(panel, PanelAction::SetInteger, key::kPupilBits).empty());
            CHECK(hits(panel, PanelAction::SetBool, key::kPupilsToVrchat).empty());
            CHECK(inCard(panel));
            CHECK(allInsideAndTall(panel));
        }
        // ...and their tab says what they add, with "Get started" into the setup checklist
        panel.setTab(PanelTab::Eyecam);
        panel.render(none);
        const std::vector<EyePanel::HitArea> begin = hits(panel, PanelAction::SetupBegin);
        CHECK(begin.size() == 1 && hits(panel, PanelAction::SetupKonsole).empty() && allInsideAndTall(panel));
        if (begin.size() == 1) {
            CHECK(begin[0].h >= 44);
            panel.pointerDown(begin[0].x + begin[0].w / 2, begin[0].y + begin[0].h / 2, 0.0);
            panel.pointerUp();
        }
        CHECK(panel.setupBegun());
        panel.render(none);
        // (the checklist's (2): the tool's Konsole with the sudo line typed in)
        const std::vector<EyePanel::HitArea> konsole = hits(panel, PanelAction::SetupKonsole);
        CHECK(konsole.size() == 1 && hits(panel, PanelAction::SetupBegin).empty());
        if (konsole.size() == 1) CHECK(konsole[0].hit.arg == 0);
        // ...the password missing: (1) first, its Konsole for passwd
        PanelModel noPassword = none;
        noPassword.eyecam.password = eyecam::PasswordState::NotSet;
        EyePanel fresh(fonts);
        fresh.setTab(PanelTab::Eyecam);
        fresh.render(noPassword);
        CHECK(hits(fresh, PanelAction::SetupBegin).size() == 1);
        fresh.setSetupBegun(true);
        fresh.render(noPassword);
        CHECK(hits(fresh, PanelAction::SetupBegin).empty() && hits(fresh, PanelAction::SetupKonsole).size() == 1);
        // ...the tool already in (the setup halfway): the checklist straight away
        PanelModel halfway = none;
        halfway.eyecam.status.autoGrab = "ok";
        halfway.eyecam.status.state = eyecam::State::Idle;
        halfway.eyecam.status.stateText = "idle";
        fresh.setSetupBegun(false);
        fresh.render(halfway);
        CHECK(hits(fresh, PanelAction::SetupBegin).empty());
        // ...without eyecam-rec (no tab): no way there from the Basic tab or the lines
        PanelModel gone = modelWith(Lids::Valve, false);
        gone.language = language;
        EyePanel plain(fonts);
        plain.render(gone);
        CHECK(!inCard(plain) && hits(plain, PanelAction::SetBool, key::kCameraLids).empty());

        // In use (set up, switched on): the switch on the Basic tab, the camera rows back, no lines
        PanelModel on = modelWith(Lids::Both);
        on.language = language;
        on.config.root.set(key::kOutput, JsonValue::makeString(kOutputLivelink));
        EyePanel used(fonts);
        used.render(on);
        const std::vector<EyePanel::HitArea> sw = hits(used, PanelAction::SetBool, key::kCameraLids);
        CHECK(sw.size() == 2 && allInsideAndTall(used));
        if (sw.size() == 2) CHECK(sw[0].hit.arg == 1 && sw[1].hit.arg == 0);  // "Use", "Don't use"
        CHECK(!inCard(used));
        used.setTab(PanelTab::Lids);
        used.setLidsPage(LidsPage::Look);
        used.render(on);
        CHECK(hits(used, PanelAction::EyecamSensitivity).size() == 1 && !inCard(used));
        used.setLidsPage(LidsPage::Blinks);
        used.render(on);
        CHECK(hits(used, PanelAction::Step, key::kCameraLidFloor).size() == 1 && !inCard(used));
        used.setTab(PanelTab::Output);
        used.render(on);
        CHECK(hits(used, PanelAction::SetBool, key::kPupilsToVrchat).size() == 2);
        CHECK(hits(used, PanelAction::SetInteger, key::kPupilBits).size() == 5 && !inCard(used));
        CHECK(allInsideAndTall(used));
        used.setTab(PanelTab::Eyecam);
        used.render(on);
        CHECK(hits(used, PanelAction::SetBool, key::kCameraLids).empty() && hits(used, PanelAction::SetupBegin).empty());
        CHECK(hits(used, PanelAction::EyecamCalib).size() == 2 && allInsideAndTall(used));

        // Set up but switched off: the switch on the Basic tab; their page as usual (the calibrations wait); the
        // camera rows go as without them
        PanelModel off = on;
        off.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
        off.status.camera.used[0] = off.status.camera.used[1] = false;
        EyePanel offPanel(fonts);
        offPanel.render(off);
        CHECK(hits(offPanel, PanelAction::SetBool, key::kCameraLids).size() == 2 && allInsideAndTall(offPanel));
        offPanel.setTab(PanelTab::Eyecam);
        offPanel.render(off);
        CHECK(hits(offPanel, PanelAction::SetupBegin).empty() && hits(offPanel, PanelAction::EyecamCalib).empty());
        CHECK(hits(offPanel, PanelAction::LidsPage).size() == 1);
        offPanel.setTab(PanelTab::Lids);
        offPanel.setLidsPage(LidsPage::Look);
        offPanel.render(off);
        CHECK(hits(offPanel, PanelAction::EyecamSensitivity).empty() && hits(offPanel, PanelAction::SetLidWiden).empty());
        CHECK(inCard(offPanel));
        offPanel.setTab(PanelTab::Output);
        offPanel.render(off);
        CHECK(hits(offPanel, PanelAction::SetInteger, key::kPupilBits).empty() && inCard(offPanel));
        // ...pressing a dashed line opens their tab
        for (const EyePanel::HitArea& area : hits(offPanel, PanelAction::Tab)) {
            if (area.y < 100 || area.hit.arg != static_cast<int>(PanelTab::Eyecam)) continue;
            offPanel.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
            offPanel.pointerUp();
            break;
        }
        CHECK(offPanel.tab() == PanelTab::Eyecam);
    }
}

void testIconText(const FontSet& fonts) {
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 400, 80);
    cairo_t* cr = cairo_create(surface);
    const Pen pen {cr, &fonts};
    const Color white {1, 1, 1};
    // Measuring: an icon is its own width between the runs of text (the font isn't asked for it)
    for (const bool bold : {false, true}) {
        const double size = 17;
        const double arrow = icon::advance(icon::Icon::ArrowRight, size);
        CHECK(arrow > size * 0.8 && arrow < size * 1.1);
        const double joined = pen.measure("Enter " ICON_ARROW_RIGHT " password", size, bold);
        const double parts = pen.measure("Enter ", size, bold) + arrow + pen.measure(" password", size, bold);
        CHECK(std::fabs(joined - parts) < 0.5);
        const double back = pen.measure(ICON_CHEVRON_LEFT " 戻る", size, bold);
        CHECK(std::fabs(back - icon::advance(icon::Icon::ChevronLeft, size) - pen.measure(" 戻る", size, bold)) < 0.5);
        // Drawn as wide as measured, left or right aligned
        CHECK(std::fabs(pen.text(10, 40, "Enter " ICON_ARROW_RIGHT " password", size, white, bold) - joined) < 0.5);
        CHECK(std::fabs(pen.text(390, 40, "Enter " ICON_ARROW_RIGHT " password", size, white, bold, true) - joined) <
              0.5);
    }
    // Drawing: each icon puts ink inside its own box only, around the middle of the line
    for (int k = 1; k <= 17; ++k) {
        cairo_save(cr);
        cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR);
        cairo_paint(cr);
        cairo_restore(cr);
        const std::string marker = std::string("\xEE\x80") + static_cast<char>(0x80 + k - 1);
        const icon::Icon which = icon::at(marker, 0);
        CHECK(which != icon::Icon::None);
        const double size = 20;
        const double x = 100;
        const double baseline = 50;
        const double w = pen.text(x, baseline, "a" + marker + "a", size, white);
        const double aW = pen.measure("a", size, false);
        CHECK(std::fabs(w - aW * 2 - icon::advance(which, size)) < 0.5);
        int top = 0;
        int bottom = 0;
        const double boxLeft = x + aW;
        const double boxRight = boxLeft + icon::advance(which, size);
        const int inside = inkIn(surface, static_cast<int>(boxLeft + 1), static_cast<int>(boxRight), top, bottom);
        CHECK(inside > 10);
        // Within the line, like a kanji: from about the capitals' top down to just under the baseline
        CHECK(top >= baseline - size * 0.9 && bottom <= baseline + size * 0.12 + 1);
        if (which != icon::Icon::Note) {
            // The others are centred about a third of the size above the baseline
            const double middle = (top + bottom) / 2.0;
            CHECK(middle > baseline - size * 0.42 && middle < baseline - size * 0.22);
        }
    }
    // Wrapping: an arrow or a "›" never starts a line, nor a closing mark (one with an arrow joined to it, "」→",
    // neither), and nothing is lost between the lines
    for (const Language language : {Language::Ja, Language::En}) {
        const UiText& t = uiText(language);
        for (const char* text : {t.setupPassKonsoleHow, t.setupCheckFlow, t.setupPassMemoText, t.recordSavedCalib,
                                 "「詳細」" ICON_ARROW_RIGHT "「困ったとき」" ICON_ARROW_RIGHT "「最近の記録」"}) {
            for (double width = 60; width <= 600; width += 7) {
                const std::vector<std::string> lines = wrapText(pen, text, 15, false, width, 20);
                std::string joined;
                for (size_t n = 0; n < lines.size(); ++n) {
                    const std::string& line = lines[n];
                    const size_t first = line.find_first_not_of(' ');
                    CHECK(first == std::string::npos || (icon::at(line, first) != icon::Icon::ArrowRight &&
                                                         icon::at(line, first) != icon::Icon::ChevronRight));
                    if (n > 0 && first != std::string::npos) {
                        for (const char* mark : {"」", "）", "。", "、"}) {
                            CHECK(line.compare(first, std::strlen(mark), mark) != 0);
                        }
                    }
                    joined += line;
                }
                // (unless a word wider than the line was cut)
                if (joined.find("…") != std::string::npos) continue;
                std::string wanted = text;
                wanted.erase(std::remove(wanted.begin(), wanted.end(), ' '), wanted.end());
                joined.erase(std::remove(joined.begin(), joined.end(), ' '), joined.end());
                CHECK(joined == wanted);
            }
        }
    }
    // Cutting with "…": an icon goes whole or not at all
    for (double width = 10; width <= 300; width += 3) {
        const std::string cut = ellipsize(pen, "正面 1 回目 0/153 " ICON_ARROW_RIGHT " もう一度", 14, false, width, false);
        CHECK(icon::plain(cut).find('\xEE') == std::string::npos);
        CHECK(pen.measure(cut, 14, false) <= std::max(width, pen.measure("…", 14, false)) + 0.01);
    }
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
}

/**
 * The other Frame apps as frameeyeosc's panel gets them: the built-in list without frameeyeosc, keyboard and perf not
 * installed, mic running and aux installed.
 * @param busy short names whose Konsole is open ("" = the menu)
 * @return the list
 */
AppsView appsWith(const std::vector<std::string>& busy = {}) {
    using frame_apps::AppState;
    frame_apps::ManagerConfig config {"frameeyeosc", {}};
    config.fetch.cacheDir.clear();  // the built-in list, not one fetched before
    frame_apps::AppsManager apps(config);
    apps.setForPreview({{"frameeyeosc", AppState::Running},
                        {"frame-jp-keyboard", AppState::Missing},
                        {"frame-mic-tuner", AppState::Running},
                        {"frame-perf-overlay", AppState::Missing},
                        {"frame-aux-shortcuts", AppState::Installed}},
                       busy);
    AppsView view;
    view.entries = apps.entries();
    view.menuBusy = apps.busy("");
    return view;
}

/**
 * The list's index of an app.
 * @param apps the list
 * @param key its short name
 * @return the index (-1 if it isn't there)
 */
int appIndex(const AppsView& apps, const std::string& key) {
    for (size_t i = 0; i < apps.entries.size(); ++i) {
        if (apps.entries[i].app.key == key) return static_cast<int>(i);
    }
    return -1;
}

void testApps(const FontSet& fonts) {
    using frame_apps::AppState;
    using frame_apps::LaunchResult;
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    // The list leaves frameeyeosc out; the count says how many of the four aren't installed
    AppsView apps = appsWith();
    CHECK(apps.entries.size() == 4 && appIndex(apps, "eye") < 0);
    CHECK(appsCountText(ja, apps.entries) == "4 個のうち 2 個が入っていません");
    CHECK(appsCountText(en, apps.entries) == "2 of 4 not installed");
    {
        std::vector<frame_apps::Entry> all = apps.entries;
        for (frame_apps::Entry& entry : all) entry.state = AppState::Installed;
        CHECK(appsCountText(ja, all) == "4 個すべて入っています");
        CHECK(appsCountText(en, all) == "All 4 are installed");
        all[1].state = AppState::Missing;
        CHECK(appsCountText(ja, all) == "4 個のうち 1 個が入っていません");
    }

    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both, false);
        m.language = language;
        m.update.state = frame_updater::UpdateState::UpToDate;
        m.update.current = "0.7.7";
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Version);
        // Without a list there is no row
        panel.render(m);
        CHECK(hits(panel, PanelAction::AppsOpen).empty());
        // With one: the row at the bottom of the card, the page still without ▲ / ▼
        m.apps = apps;
        panel.render(m);
        const std::vector<EyePanel::HitArea> row = hits(panel, PanelAction::AppsOpen);
        CHECK(row.size() == 1);
        if (row.size() == 1) {
            CHECK(row[0].h == 72 && row[0].y + row[0].h <= 676 - 12 && row[0].y + row[0].h >= 676 - 30);
            CHECK(row[0].x >= 430 && row[0].x + row[0].w <= 1160);
        }
        CHECK(panel.advancedMaxScroll() == 0.0 && panel.appsShown() && !panel.appsListOpen());
        // Every update state: the row stays reachable (under the rest, scrolled to, when the page is taller), inside
        // the card
        using frame_updater::UpdateState;
        for (const UpdateState state : {UpdateState::Unknown, UpdateState::UpToDate, UpdateState::Available,
                                        UpdateState::Installing, UpdateState::Installed, UpdateState::CheckFailed,
                                        UpdateState::InstallFailed}) {
            for (const bool checking : {false, true}) {
                PanelModel tall = m;
                tall.update.state = state;
                tall.update.installable = true;
                tall.update.latest = "0.7.8";
                tall.update.checking = checking;
                tall.update.checkedAt = 1791287109;
                tall.update.error = "network";
                tall.update.version = "0.7.8";
                tall.update.step = "download";
                tall.update.notes = std::string(400, 'x');
                panel.setAdvancedScroll(0);
                panel.render(tall);
                panel.scroll(10000);
                panel.render(tall);
                const std::vector<EyePanel::HitArea> found = hits(panel, PanelAction::AppsOpen);
                CHECK(found.size() == 1);
                if (found.size() == 1) CHECK(found[0].y >= 174 && found[0].y + found[0].h <= 664);
            }
        }
        panel.setAdvancedScroll(0);

        // The row opens the list (the caller fetches it if due): rows by state, the cross and "Open the installer"
        panel.render(m);
        CHECK(press(panel, PanelAction::AppsOpen).action == PanelAction::AppsOpen);
        CHECK(panel.appsListOpen() && !panel.appsConfirmOpen() && panel.appsShown() && !panel.advPageShown());
        CHECK(panel.tab() == PanelTab::Advanced && panel.advPage() == AdvPage::Version);
        panel.render(m);
        CHECK(hits(panel, PanelAction::AppsClose).size() == 1 && hits(panel, PanelAction::AppsMenu).size() == 1);
        CHECK(subTabs(panel).empty() && hits(panel, PanelAction::UpdateCheck).empty());
        // "Install" only on the two that aren't installed (keyboard, perf); a chip on the running and installed ones
        std::vector<int> installs;
        for (const EyePanel::HitArea& area : hits(panel, PanelAction::AppsInstall)) installs.push_back(area.hit.arg);
        CHECK((installs == std::vector<int> {appIndex(apps, "keyboard"), appIndex(apps, "perf")}));
        // Four fit: no ▲ / ▼, and the controller doesn't scroll it
        CHECK(hits(panel, PanelAction::AppsScroll).empty() && !panel.wantsScroll() && !panel.scroll(40));
        // Everything on the list inside the card, below the tab row
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            if (area.hit.action == PanelAction::Tab || area.x < 400) continue;
            CHECK(area.y >= 96 && area.y + area.h <= 676 && area.x >= 416 && area.x + area.w <= 1176);
        }
        // An app whose Konsole is open: no "Install" (its chip says so)
        {
            PanelModel busy = m;
            busy.apps = appsWith({"perf"});
            panel.render(busy);
            installs.clear();
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::AppsInstall)) installs.push_back(area.hit.arg);
            CHECK((installs == std::vector<int> {appIndex(apps, "keyboard")}));
        }

        // "Install": first the confirmation, with the command Konsole will run; only its buttons and the tabs work
        panel.render(m);
        CHECK(pressArg(panel, PanelAction::AppsInstall, appIndex(apps, "keyboard")).action == PanelAction::None);
        CHECK(panel.appsConfirmOpen() && panel.appsConfirmKey() == "keyboard");
        panel.render(m);
        CHECK(panel.appsConfirmEntry(m) != nullptr && panel.appsConfirmEntry(m)->app.name == "frame-jp-keyboard");
        CHECK(panel.appsConfirmCommand(m) == frame_apps::installerCommand("keyboard"));
        CHECK(panel.appsConfirmCommand(m) == "curl -fsSL https://frame.sasaken1102s.net | sh -s -- install keyboard");
        CHECK(hits(panel, PanelAction::AppsLaunch).size() == 1 && hits(panel, PanelAction::AppsCancel).size() == 1);
        CHECK(hits(panel, PanelAction::AppsInstall).empty() && hits(panel, PanelAction::AppsClose).empty() &&
              hits(panel, PanelAction::AppsMenu).empty());
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            if (area.x < 400) continue;
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::AppsLaunch ||
                  area.hit.action == PanelAction::AppsCancel);
            CHECK(area.y + area.h <= 676);
        }
        // "Open in Konsole" goes to the caller; one that didn't open stays with its reason, one that did goes back
        CHECK(press(panel, PanelAction::AppsLaunch).action == PanelAction::AppsLaunch);
        panel.setAppsLaunchResult(LaunchResult::NoKonsole);
        panel.render(m);
        CHECK(panel.appsConfirmOpen() && hits(panel, PanelAction::AppsLaunch).size() == 1);
        panel.setAppsLaunchResult(LaunchResult::Started);
        CHECK(panel.appsListOpen() && !panel.appsConfirmOpen());
        // "Cancel" goes back to the list too
        panel.render(m);
        pressArg(panel, PanelAction::AppsInstall, appIndex(apps, "perf"));
        panel.render(m);
        CHECK(panel.appsConfirmCommand(m) == frame_apps::installerCommand("perf"));
        CHECK(press(panel, PanelAction::AppsCancel).action == PanelAction::None);
        CHECK(panel.appsListOpen() && !panel.appsConfirmOpen());

        // "Open the installer": the menu's command; not while the menu's Konsole is still open
        panel.render(m);
        CHECK(press(panel, PanelAction::AppsMenu).action == PanelAction::None);
        CHECK(panel.appsConfirmOpen() && panel.appsConfirmKey().empty());
        panel.render(m);
        CHECK(panel.appsConfirmEntry(m) == nullptr);
        CHECK(panel.appsConfirmCommand(m) == frame_apps::installerCommand(""));
        CHECK(panel.appsConfirmCommand(m) == "curl -fsSL https://frame.sasaken1102s.net | sh");
        CHECK(press(panel, PanelAction::AppsLaunch).action == PanelAction::AppsLaunch);
        {
            PanelModel menuBusy = m;
            menuBusy.apps.menuBusy = true;
            panel.render(menuBusy);
            CHECK(hits(panel, PanelAction::AppsLaunch).empty());
            panel.closeAppsConfirm();
            panel.render(menuBusy);
            CHECK(hits(panel, PanelAction::AppsMenu).empty());
        }

        // An app only the site lists: its name and command from the list now; gone from it, it can't be opened
        {
            PanelModel site = m;
            frame_apps::Entry extra = apps.entries.front();
            extra.app.name = "frame-example";
            extra.app.key = "example";
            extra.state = AppState::Missing;
            site.apps.entries.push_back(extra);
            panel.render(site);
            CHECK(pressArg(panel, PanelAction::AppsInstall, 4).action == PanelAction::None);
            panel.render(site);
            CHECK(panel.appsConfirmEntry(site) != nullptr && panel.appsConfirmEntry(site)->app.name == "frame-example");
            CHECK(panel.appsConfirmCommand(site) == "curl -fsSL https://frame.sasaken1102s.net | sh -s -- install example");
            panel.render(m);
            CHECK(panel.appsConfirmEntry(m) == nullptr && panel.appsConfirmCommand(m) == frame_apps::installerCommand(""));
            CHECK(hits(panel, PanelAction::AppsLaunch).empty());
            CHECK(press(panel, PanelAction::AppsCancel).action == PanelAction::None);
        }

        // Many apps: the list scrolls (the controller and ▲ / ▼), and only what shows can be pressed
        {
            PanelModel many = m;
            for (int i = 0; i < 6; ++i) {
                frame_apps::Entry extra = apps.entries.front();
                extra.app.name = "frame-example-" + std::to_string(i);
                extra.state = AppState::Missing;
                many.apps.entries.push_back(extra);
            }
            panel.render(many);
            CHECK(panel.wantsScroll() && hits(panel, PanelAction::AppsScroll).size() == 1);
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::AppsInstall)) {
                CHECK(area.y >= 186 && area.y + area.h <= 590);
            }
            CHECK(panel.scroll(60));
            CHECK(panel.scroll(-1000));
            CHECK(!panel.scroll(-10));
            CHECK(pressArg(panel, PanelAction::AppsScroll, 1).action == PanelAction::None);
            panel.render(many);
            CHECK(hits(panel, PanelAction::AppsScroll).size() == 2);
            panel.scroll(10000);
            panel.render(many);
            CHECK(hits(panel, PanelAction::AppsScroll).size() == 1);
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::AppsInstall)) {
                CHECK(area.y >= 186 && area.y + area.h <= 590);
            }
        }

        // The cross goes back to "Version"; another tab closes the list too
        panel.render(m);
        CHECK(press(panel, PanelAction::AppsClose).action == PanelAction::None);
        CHECK(!panel.appsListOpen() && panel.advPageShown() && panel.advPage() == AdvPage::Version);
        panel.render(m);
        press(panel, PanelAction::AppsOpen);
        panel.render(m);
        pressTab(panel, PanelTab::Basic);
        CHECK(panel.tab() == PanelTab::Basic && !panel.appsListOpen());
        panel.render(m);
        pressTab(panel, PanelTab::Advanced);
        panel.render(m);
        CHECK(!panel.appsListOpen() && hits(panel, PanelAction::AppsOpen).size() == 1);
        // The version history opened over it closes it
        press(panel, PanelAction::AppsOpen);
        panel.openHistory();
        CHECK(!panel.appsListOpen() && panel.historyOpen());
    }
}

/**
 * Whether two areas overlap.
 * @param a one
 * @param b the other
 * @return true if they share some of their inside
 */
bool overlaps(const EyePanel::HitArea& a, const EyePanel::HitArea& b) {
    // (by more than half a pixel: a segmented control's choices meet edge to edge)
    return a.x + 0.5 < b.x + b.w && b.x + 0.5 < a.x + a.w && a.y + 0.5 < b.y + b.h && b.y + 0.5 < a.y + a.h;
}

/**
 * The eye preview's own buttons (the cross, "Enlarge cameras", the choices, the switches, freeze, the marks'
 * switches) as last drawn.
 * @param panel the panel
 * @return them
 */
std::vector<EyePanel::HitArea> previewButtons(const EyePanel& panel) {
    std::vector<EyePanel::HitArea> found;
    for (const EyePanel::HitArea& area : panel.hitAreas()) {
        const PanelAction a = area.hit.action;
        if (a == PanelAction::PreviewClose || a == PanelAction::PreviewSource || a == PanelAction::PreviewMirror ||
            a == PanelAction::PreviewCamera || a == PanelAction::PreviewMark || a == PanelAction::PreviewFreeze ||
            a == PanelAction::CameraViewOpen) {
            found.push_back(area);
        }
    }
    return found;
}

void testPreview(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both);
        m.language = language;
        m.update.state = frame_updater::UpdateState::UpToDate;
        m.eyecam.status.hasPreview = true;
        eye_preview::fake(m.preview, eye_preview::monotonicNs());
        // The button at the bottom of the left column: wide, inside the column, under the gaze
        panel.render(m);
        std::vector<EyePanel::HitArea> button = hits(panel, PanelAction::PreviewOpen);
        CHECK(button.size() == 1);
        if (button.size() == 1) {
            CHECK(button[0].x >= 44 && button[0].x + button[0].w <= 376 && button[0].w >= 300);
            CHECK(button[0].y >= 616 && button[0].y + button[0].h <= 670);
        }
        CHECK(!panel.previewOpen());

        // It opens the sheet over the tabs' content: its cross, "Enlarge cameras", three choices, two switches and
        // freeze, inside the card, apart from each other; the left column and every tab stay (none chosen: each closes
        // it)
        CHECK(press(panel, PanelAction::PreviewOpen).action == PanelAction::None);
        // The pictures start off, so an eye never shows by accident
        CHECK(panel.previewOpen() && !panel.previewPictures());
        panel.render(m);
        const std::vector<EyePanel::HitArea> own = previewButtons(panel);
        CHECK(own.size() == 8);
        CHECK(hits(panel, PanelAction::PreviewClose).size() == 1 && hits(panel, PanelAction::PreviewSource).size() == 3);
        CHECK(hits(panel, PanelAction::CameraViewOpen).size() == 1);
        CHECK(hits(panel, PanelAction::PreviewMirror).size() == 1 && hits(panel, PanelAction::PreviewCamera).size() == 1);
        CHECK(hits(panel, PanelAction::PreviewFreeze).size() == 1);
        for (size_t i = 0; i < own.size(); ++i) {
            const EyePanel::HitArea& a = own[i];
            CHECK(a.x >= 438 && a.x + a.w <= 1154 + 0.5 && a.y >= 96 && a.y + a.h <= 676);
            for (size_t j = i + 1; j < own.size(); ++j) CHECK(!overlaps(a, own[j]));
        }
        int tabs = 0;
        for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) tabs += area.y < 100 ? 1 : 0;
        CHECK(tabs == 7);
        // Nothing of the tab below it can be pressed
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            const bool sheet = area.x >= 416 && area.y >= 96;
            const PanelAction a = area.hit.action;
            const bool ownButton = a == PanelAction::PreviewClose || a == PanelAction::PreviewSource ||
                                   a == PanelAction::PreviewMirror || a == PanelAction::PreviewCamera ||
                                   a == PanelAction::PreviewMark || a == PanelAction::PreviewFreeze ||
                                   a == PanelAction::CameraViewOpen;
            if (sheet) CHECK(ownButton);
        }
        // The button stays, now closing it
        CHECK(hits(panel, PanelAction::PreviewOpen).size() == 1);

        // The pictures' switch (and only that) asks for them and stops; the choices and the mirror keep it open
        CHECK(press(panel, PanelAction::PreviewCamera).action == PanelAction::None);
        CHECK(panel.previewOpen() && panel.previewPictures());
        panel.render(m);
        press(panel, PanelAction::PreviewCamera);
        CHECK(panel.previewOpen() && !panel.previewPictures());
        panel.render(m);
        press(panel, PanelAction::PreviewCamera);
        CHECK(panel.previewPictures());
        // Closed and opened again: still on (the switch is kept while the panel runs)
        press(panel, PanelAction::PreviewClose);
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        CHECK(panel.previewOpen() && panel.previewPictures());
        panel.render(m);
        // Turned off, closed and opened again: off
        press(panel, PanelAction::PreviewCamera);
        CHECK(!panel.previewPictures());
        press(panel, PanelAction::PreviewClose);
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        CHECK(panel.previewOpen() && !panel.previewPictures());
        panel.render(m);
        press(panel, PanelAction::PreviewCamera);
        CHECK(panel.previewPictures());
        panel.render(m);

        // With the pictures: a switch for each mark over them, all on at first, one under the other in the space
        // between the two pictures (176 px wide, centred in each half of the sheet), apart from the other buttons
        {
            const std::vector<EyePanel::HitArea> marks = hits(panel, PanelAction::PreviewMark);
            CHECK(marks.size() == 3);
            CHECK(panel.previewMarks().lids && panel.previewMarks().pupil && panel.previewMarks().window);
            const double half = (1154 - 438) / 2.0;
            for (const EyePanel::HitArea& a : marks) {
                CHECK(a.x >= 438 + half / 2 + 88 && a.x + a.w <= 438 + half * 1.5 - 88);
                // (above the footer's gaze line)
                CHECK(a.y >= 96 && a.y + a.h <= 676 - 36 - 22);
            }
            const std::vector<EyePanel::HitArea> all = previewButtons(panel);
            CHECK(all.size() == 11);
            for (size_t i = 0; i < all.size(); ++i) {
                for (size_t j = i + 1; j < all.size(); ++j) CHECK(!overlaps(all[i], all[j]));
            }
            // Each takes its mark off the pictures and puts it back; the sheet stays open
            // (the two pictures' boxes only, without the switches between them)
            const auto pictureBoxes = [&](const std::vector<uint8_t>& rgba) {
                std::vector<uint8_t> out;
                for (int y = 440; y < 620; ++y) {
                    for (const int left : {529, 887}) {
                        const size_t from = (static_cast<size_t>(y) * panel.width() + left) * 4;
                        out.insert(out.end(), rgba.begin() + from, rgba.begin() + from + 176 * 4);
                    }
                }
                return out;
            };
            panel.pointerLeave();
            panel.render(m);
            const std::vector<uint8_t> every = panel.toRgba();
            for (const eye_preview::Mark mark :
                 {eye_preview::Mark::Lids, eye_preview::Mark::Pupil, eye_preview::Mark::Window}) {
                CHECK(pressArg(panel, PanelAction::PreviewMark, static_cast<int>(mark)).action == PanelAction::None);
                CHECK(panel.previewOpen() && panel.previewPictures());
                const eye_preview::Marks& shown = panel.previewMarks();
                CHECK(shown.lids == (mark != eye_preview::Mark::Lids));
                CHECK(shown.pupil == (mark != eye_preview::Mark::Pupil));
                CHECK(shown.window == (mark != eye_preview::Mark::Window));
                panel.pointerLeave();
                panel.render(m);
                CHECK(pictureBoxes(panel.toRgba()) != pictureBoxes(every));
                pressArg(panel, PanelAction::PreviewMark, static_cast<int>(mark));
                panel.pointerLeave();
                panel.render(m);
                CHECK(panel.toRgba() == every);
            }
            // Kept when it closes and opens again (while the panel runs)
            pressArg(panel, PanelAction::PreviewMark, static_cast<int>(eye_preview::Mark::Pupil));
            press(panel, PanelAction::PreviewClose);
            panel.render(m);
            press(panel, PanelAction::PreviewOpen);
            panel.render(m);
            CHECK(panel.previewMarks().lids && !panel.previewMarks().pupil && panel.previewMarks().window);
            // Without the pictures: no switches for them (and no room kept)
            press(panel, PanelAction::PreviewCamera);
            panel.render(m);
            CHECK(hits(panel, PanelAction::PreviewMark).empty() && previewButtons(panel).size() == 8);
            press(panel, PanelAction::PreviewCamera);
            panel.render(m);
            pressArg(panel, PanelAction::PreviewMark, static_cast<int>(eye_preview::Mark::Pupil));
            CHECK(panel.previewMarks().pupil);
            panel.render(m);
        }
        pressArg(panel, PanelAction::PreviewSource, static_cast<int>(eye_preview::Source::Raw));
        panel.render(m);
        press(panel, PanelAction::PreviewMirror);
        panel.render(m);
        CHECK(panel.previewOpen());

        // Freeze: what shows stays as it was while the values move on; "Resume" lets it move again
        panel.render(m);
        press(panel, PanelAction::PreviewFreeze);
        panel.pointerLeave();
        panel.render(m);
        const std::vector<uint8_t> frozen = panel.toRgba();
        PanelModel moved = m;
        moved.preview.packet.eyes[1].lid = 0.1f;
        moved.preview.packet.eyes[1].opennessScaled = 0.1f;
        moved.preview.packet.rawGaze[2] = -0.5f;
        panel.render(moved);
        CHECK(panel.toRgba() == frozen);
        press(panel, PanelAction::PreviewFreeze);
        panel.pointerLeave();
        panel.render(moved);
        CHECK(panel.toRgba() != frozen);

        // Brows sent: drawn over the eyes (a picture of its own), the sheet's buttons where they were; frozen with the
        // rest, and the brow's level shows
        {
            PanelModel browed = moved;
            eye_preview::fakeBrows(browed.preview, 0.0);
            pressArg(panel, PanelAction::PreviewSource, static_cast<int>(eye_preview::Source::Sent));
            panel.pointerLeave();
            panel.render(moved);
            const std::vector<uint8_t> plain = panel.toRgba();
            const std::vector<EyePanel::HitArea> before = previewButtons(panel);
            panel.render(browed);
            const std::vector<uint8_t> rest = panel.toRgba();
            CHECK(rest != plain);
            const std::vector<EyePanel::HitArea> after = previewButtons(panel);
            CHECK(after.size() == before.size());
            for (size_t i = 0; i < after.size() && i < before.size(); ++i) {
                CHECK(after[i].x == before[i].x && after[i].y == before[i].y && after[i].w == before[i].w);
            }
            eye_preview::fakeBrows(browed.preview, 1.0);
            panel.render(browed);
            const std::vector<uint8_t> raised = panel.toRgba();
            CHECK(raised != rest);
            press(panel, PanelAction::PreviewFreeze);
            panel.pointerLeave();
            panel.render(browed);
            const std::vector<uint8_t> held = panel.toRgba();
            eye_preview::fakeBrows(browed.preview, 0.0);
            panel.render(browed);
            CHECK(panel.toRgba() == held);
            press(panel, PanelAction::PreviewFreeze);
            panel.pointerLeave();
            panel.render(browed);
            CHECK(panel.toRgba() == rest);
            // Raw: no brows drawn (nothing measures them), but the eyes stay where they are with brows
            pressArg(panel, PanelAction::PreviewSource, static_cast<int>(eye_preview::Source::Raw));
            panel.pointerLeave();
            eye_preview::fakeBrows(browed.preview, 1.0);
            panel.render(browed);
            const std::vector<uint8_t> rawUp = panel.toRgba();
            eye_preview::fakeBrows(browed.preview, 0.0);
            panel.render(browed);
            CHECK(panel.toRgba() == rawUp);
            // Brows off again: exactly as without
            pressArg(panel, PanelAction::PreviewSource, static_cast<int>(eye_preview::Source::Sent));
            panel.pointerLeave();
            panel.render(moved);
            CHECK(panel.toRgba() == plain);
        }

        // Without the eye cameras in use: no pictures' switch and no "Camera" values to press, the rest as before
        CHECK(panel.previewPictures());
        for (const int why : {0, 1, 2, 3}) {
            PanelModel without = m;
            if (why == 0) without.eyecam.visible = false;
            if (why == 1) without.eyecam.status.setupDone = false;
            if (why == 2) without.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
            if (why == 3) without.eyecam.status.hasPreview = false;
            panel.render(without);
            CHECK(hits(panel, PanelAction::PreviewCamera).empty() && hits(panel, PanelAction::CameraViewOpen).empty());
            bool cameraValues = false;
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::PreviewSource)) {
                cameraValues |= area.hit.arg == static_cast<int>(eye_preview::Source::Camera);
            }
            // (an eyecam-rec without the pictures still has the camera's values)
            CHECK(cameraValues == (why == 3));
            CHECK(hits(panel, PanelAction::PreviewMirror).size() == 1 && hits(panel, PanelAction::PreviewClose).size() == 1);
            // The pictures' switch went off with them...
            CHECK(panel.previewOpen() && !panel.previewPictures());
            // ...and stays off once they can show again (no pictures by themselves when eyecam-rec comes back)
            panel.render(m);
            CHECK(hits(panel, PanelAction::PreviewCamera).size() == 1 && !panel.previewPictures());
            press(panel, PanelAction::PreviewCamera);
            CHECK(panel.previewPictures());
        }
        // eyecam-rec refusing "preview on": the same
        {
            PanelModel refused = m;
            refused.preview.refused = true;
            panel.render(refused);
            CHECK(hits(panel, PanelAction::PreviewCamera).empty() && !panel.previewPictures());
            panel.render(m);
            CHECK(!panel.previewPictures());
        }
        // Without frameeyeosc's samples, and with no pictures yet: drawn all the same
        PanelModel empty = m;
        empty.preview = eye_preview::View();
        panel.render(empty);
        CHECK(previewButtons(panel).size() == 8);

        // Its cross closes it; so does its button pressed again, and any tab
        press(panel, PanelAction::PreviewClose);
        CHECK(!panel.previewOpen());
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        CHECK(!panel.previewOpen());
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        panel.render(m);
        pressTab(panel, PanelTab::Gaze);
        CHECK(!panel.previewOpen() && panel.tab() == PanelTab::Gaze);
        // ...and the tab it was opened over, pressed while it shows
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        panel.render(m);
        pressTab(panel, PanelTab::Gaze);
        CHECK(!panel.previewOpen() && panel.tab() == PanelTab::Gaze);

        // A notice or a message at the bottom of the left column: the button a square at the right of it, both there
        for (const int which : {0, 1, 2}) {
            PanelModel shared = m;
            if (which == 0) {
                shared.update.state = frame_updater::UpdateState::Available;
                shared.update.latest = "0.7.8";
            }
            if (which == 1) shared.panelError = "rename failed: Read-only file system";
            if (which == 2) shared.eyecam.status.setupDone = false;
            panel.render(shared);
            button = hits(panel, PanelAction::PreviewOpen);
            CHECK(button.size() == 1);
            if (button.size() != 1) continue;
            CHECK(button[0].w == 44 && button[0].h == 44 && button[0].x + button[0].w <= 376 + 0.5);
            CHECK(button[0].y + button[0].h <= 670 + 0.5);
            for (const EyePanel::HitArea& area : panel.hitAreas()) {
                if (area.x < 416 && area.hit.action != PanelAction::PreviewOpen) CHECK(!overlaps(area, button[0]));
            }
            if (which == 0) CHECK(hits(panel, PanelAction::AdvancedPage).size() == 1);
        }
    }
}

/**
 * The usable buttons with this action and argument as last drawn.
 * @param panel the panel
 * @param action the action
 * @param arg its argument
 * @return how many
 */
size_t hitsArg(const EyePanel& panel, PanelAction action, int arg) {
    size_t count = 0;
    for (const EyePanel::HitArea& area : hits(panel, action)) count += area.hit.arg == arg ? 1 : 0;
    return count;
}

/**
 * Rows of the panel's picture (all columns).
 * @param rgba the picture (EyePanel::toRgba)
 * @param width its width
 * @param from the first row
 * @param to past the last
 * @return their bytes
 */
std::vector<uint8_t> rowsOf(const std::vector<uint8_t>& rgba, int width, int from, int to) {
    const size_t stride = static_cast<size_t>(width) * 4;
    return std::vector<uint8_t>(rgba.begin() + from * stride, rgba.begin() + to * stride);
}

void testCameraView(const FontSet& fonts) {
    // The eye cameras view (目のカメラ): opened from the sheet's "Enlarge cameras", over the whole panel with nothing
    // but "Close" and the marks' two switches to press; it asks for the pictures while it shows, its switches are the
    // sheet's marks, the search window never shows on it, and "Close" goes back to the sheet as it was
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = modelWith(Lids::Both);
        m.language = language;
        m.update.state = frame_updater::UpdateState::UpToDate;
        m.eyecam.status.hasPreview = true;
        eye_preview::fake(m.preview, eye_preview::monotonicNs());
        m.preview.hasPictures = true;
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        panel.render(m);
        // (the sheet's pictures off, as it opens)
        CHECK(panel.previewOpen() && !panel.previewPictures() && !panel.cameraViewOpen());
        // "Enlarge cameras" at the right of the sheet's title row, left of its cross
        const std::vector<EyePanel::HitArea> entry = hits(panel, PanelAction::CameraViewOpen);
        const std::vector<EyePanel::HitArea> cross = hits(panel, PanelAction::PreviewClose);
        CHECK(entry.size() == 1 && cross.size() == 1);
        if (entry.size() == 1 && cross.size() == 1) {
            CHECK(entry[0].x + entry[0].w <= cross[0].x && entry[0].x >= 438 + 200);
            CHECK(entry[0].y >= cross[0].y && entry[0].y + entry[0].h <= cross[0].y + cross[0].h);
        }
        CHECK(press(panel, PanelAction::CameraViewOpen).action == PanelAction::None);
        CHECK(panel.cameraViewOpen() && panel.previewOpen());
        // It wants the pictures (whatever the sheet's switch says)
        CHECK(panel.previewPictures());
        panel.pointerLeave();
        panel.render(m);

        // Only "Close" (top right) and the two switches (pupil, lids; no search window) at the bottom, apart, inside
        // the panel: no tab, no left column, no sheet
        {
            const std::vector<EyePanel::HitArea> areas = panel.hitAreas();
            CHECK(areas.size() == 3);
            const std::vector<EyePanel::HitArea> close = hits(panel, PanelAction::CameraViewClose);
            const std::vector<EyePanel::HitArea> marks = hits(panel, PanelAction::PreviewMark);
            CHECK(close.size() == 1 && marks.size() == 2);
            CHECK(hitsArg(panel, PanelAction::PreviewMark, static_cast<int>(eye_preview::Mark::Pupil)) == 1);
            CHECK(hitsArg(panel, PanelAction::PreviewMark, static_cast<int>(eye_preview::Mark::Lids)) == 1);
            if (close.size() == 1) CHECK(close[0].x + close[0].w >= 1100 && close[0].y + close[0].h <= 100);
            for (const EyePanel::HitArea& a : marks) CHECK(a.y >= 560 && a.y + a.h <= 680);
            for (size_t i = 0; i < areas.size(); ++i) {
                const EyePanel::HitArea& a = areas[i];
                CHECK(a.x >= 20 && a.x + a.w <= 1180 && a.y >= 20 && a.y + a.h <= 680);
                for (size_t j = i + 1; j < areas.size(); ++j) CHECK(!overlaps(a, areas[j]));
            }
            // The pupil's switch first, at the left picture's left edge
            if (marks.size() == 2) {
                const EyePanel::HitArea& first = marks[0].x < marks[1].x ? marks[0] : marks[1];
                CHECK(first.hit.arg == static_cast<int>(eye_preview::Mark::Pupil) && first.x >= 100 && first.x <= 120);
            }
        }

        // Each switch takes its mark off both pictures and puts it back (the sheet's marks); the view stays
        const int picturesTop = 110;
        const int picturesBottom = 570;
        panel.render(m);
        const std::vector<uint8_t> every = panel.toRgba();
        for (const eye_preview::Mark mark : {eye_preview::Mark::Pupil, eye_preview::Mark::Lids}) {
            CHECK(pressArg(panel, PanelAction::PreviewMark, static_cast<int>(mark)).action == PanelAction::None);
            CHECK(panel.cameraViewOpen() && panel.previewPictures());
            CHECK(panel.previewMarks().pupil == (mark != eye_preview::Mark::Pupil));
            CHECK(panel.previewMarks().lids == (mark != eye_preview::Mark::Lids));
            panel.pointerLeave();
            panel.render(m);
            CHECK(rowsOf(panel.toRgba(), panel.width(), picturesTop, picturesBottom) !=
                  rowsOf(every, panel.width(), picturesTop, picturesBottom));
            pressArg(panel, PanelAction::PreviewMark, static_cast<int>(mark));
            panel.pointerLeave();
            panel.render(m);
            CHECK(panel.toRgba() == every);
        }
        // The search window never shows (whatever the sheet's switch for it says)
        {
            eye_preview::Marks marks;
            marks.window = false;
            panel.setPreviewOptions(eye_preview::Source::Sent, true, false, false, marks);
            panel.render(m);
            CHECK(panel.toRgba() == every);
            marks.window = true;
            panel.setPreviewOptions(eye_preview::Source::Sent, true, false, false, marks);
        }
        // Always live: the pictures move in it
        {
            PanelModel moved = m;
            for (eye_preview::Picture& picture : moved.preview.pictures.eyes) picture.pupilX += 15;
            panel.render(moved);
            CHECK(panel.toRgba() != every);
        }
        // Seen from the front ("Mirror" off on the sheet): the eyes change columns, as on the sheet
        {
            panel.setPreviewOptions(eye_preview::Source::Sent, false, false, false, eye_preview::Marks {});
            panel.render(m);
            CHECK(panel.toRgba() != every);
            panel.setPreviewOptions(eye_preview::Source::Sent, true, false, false, eye_preview::Marks {});
            panel.render(m);
            CHECK(panel.toRgba() == every);
        }
        // No pictures yet, or stale: drawn all the same (waiting), the same buttons
        {
            PanelModel waiting = m;
            waiting.preview.hasPictures = false;
            panel.render(waiting);
            CHECK(panel.hitAreas().size() == 3 && panel.toRgba() != every);
        }
        // The cameras going away: it stays, says why, and still wants the pictures (they come back by themselves)
        {
            PanelModel without = m;
            without.eyecam.visible = false;
            panel.render(without);
            CHECK(panel.cameraViewOpen() && panel.previewPictures() && panel.hitAreas().size() == 3);
            // (the pictures still held aren't drawn: as with none)
            const std::vector<uint8_t> gone = panel.toRgba();
            PanelModel none = without;
            none.preview.hasPictures = false;
            panel.render(none);
            CHECK(rowsOf(panel.toRgba(), panel.width(), picturesTop, picturesBottom) ==
                  rowsOf(gone, panel.width(), picturesTop, picturesBottom));
            panel.render(m);
            CHECK(panel.previewPictures());
        }
        // Over a running fit (an automatic re-center): nothing dimmed, its buttons can be pressed
        {
            PanelModel fitting = m;
            fitting.fit.phase = gaze_fit::Phase::Capturing;
            panel.setTab(PanelTab::EyeFit);
            panel.render(fitting);
            CHECK(panel.hitAreas().size() == 3 && panel.toRgba() == every);
            panel.setTab(PanelTab::Basic);
        }

        // "Close": back to the sheet as it was (its pictures' switch off, so none wanted)
        CHECK(press(panel, PanelAction::CameraViewClose).action == PanelAction::None);
        CHECK(panel.previewOpen() && !panel.cameraViewOpen() && !panel.previewPictures());
        panel.render(m);
        CHECK(previewButtons(panel).size() == 8 && hits(panel, PanelAction::Tab).size() >= 7);
        // With the sheet's switch on: still on after the view
        press(panel, PanelAction::PreviewCamera);
        panel.render(m);
        press(panel, PanelAction::CameraViewOpen);
        CHECK(panel.cameraViewOpen() && panel.previewPictures());
        panel.render(m);
        press(panel, PanelAction::CameraViewClose);
        CHECK(!panel.cameraViewOpen() && panel.previewPictures());
        panel.render(m);
        // The dashboard closing closes both; the sheet opens again without the view
        press(panel, PanelAction::CameraViewOpen);
        CHECK(panel.cameraViewOpen());
        panel.closePreview();
        CHECK(!panel.previewOpen() && !panel.cameraViewOpen());
        panel.render(m);
        press(panel, PanelAction::PreviewOpen);
        CHECK(panel.previewOpen() && !panel.cameraViewOpen());
        panel.render(m);
        // The sheet's cross with the view opened before: both closed, and the next opening is the sheet
        press(panel, PanelAction::CameraViewOpen);
        panel.render(m);
        press(panel, PanelAction::CameraViewClose);
        panel.render(m);
        press(panel, PanelAction::PreviewClose);
        CHECK(!panel.previewOpen() && !panel.cameraViewOpen() && !panel.previewPictures());
        // openCameraView (--preview-sheet ...:cameraview) opens the sheet under it
        panel.openCameraView();
        CHECK(panel.previewOpen() && panel.cameraViewOpen() && panel.previewPictures());
    }
}

void testContrib(const FontSet& fonts) {
    // "Record for squint training": its row on Debug tools (only while eyecam-rec runs, usable once the cameras are set
    // up; "Recordings" once there is a folder), each screen's buttons in both languages, its recording shown in it, the
    // delete's confirmation, and what closes it
    {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Tools);
        panel.render(modelWith(Lids::Both, false));
        CHECK(hits(panel, PanelAction::ContribOpen).empty());
        PanelModel notSetUp = modelWith(Lids::Both, true);
        notSetUp.eyecam.status.setupDone = false;
        notSetUp.eyecam.status.calibState = 0;
        panel.render(notSetUp);
        CHECK(hits(panel, PanelAction::ContribOpen).empty());
    }
    const int record = static_cast<int>(contrib::Page::Record);
    const int manage = static_cast<int>(contrib::Page::Manage);
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Tools);
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        m.contrib.loaded = true;
        m.contrib.dir = "/home/steamos/eyecam/contrib";
        m.contrib.freeBytes = 30'000'000'000LL;
        m.status.tracking = true;
        panel.render(m);
        CHECK(hitsArg(panel, PanelAction::ContribOpen, record) == 1);
        CHECK(hitsArg(panel, PanelAction::ContribOpen, manage) == 0);
        CHECK(pressArg(panel, PanelAction::ContribOpen, record).action == PanelAction::ContribOpen);
        CHECK(panel.contribOpen() && panel.contribPage() == contrib::Page::Record && !panel.advPageShown());
        // The consent: "Agree and continue", the cross and "Cancel", no sub-tabs
        panel.render(m);
        CHECK(hitsArg(panel, PanelAction::ContribAgree, 1) == 1);
        CHECK(hits(panel, PanelAction::ContribClose).size() == 2);
        CHECK(hits(panel, PanelAction::AdvancedPage).empty() && hits(panel, PanelAction::ContribStart).empty());
        CHECK(pressArg(panel, PanelAction::ContribAgree, 1).action == PanelAction::None);
        CHECK(panel.contribAgreed());
        // ...then glasses or inserts: four answers (the caller writes the consent with it), and "Back"
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribEyewear).size() == 4);
        CHECK(hitsArg(panel, PanelAction::ContribAgree, 0) == 1);
        const int inserts = static_cast<int>(contrib::Eyewear::Inserts);
        const PanelHit answer = pressArg(panel, PanelAction::ContribEyewear, inserts);
        CHECK(answer.action == PanelAction::ContribEyewear && answer.arg == inserts);
        CHECK(!panel.contribAgreed());
        m.contrib.exists = true;
        m.contrib.info.consentVersion = contrib::kConsentVersion;
        m.contrib.info.eyewear = contrib::Eyewear::Inserts;
        // The start; none while a command waits or without the room
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribStart).size() == 1);
        m.eyecam.busy = true;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribStart).empty());
        m.eyecam.busy = false;
        m.contrib.freeBytes = 2'000'000'000LL;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribStart).empty());
        m.contrib.freeBytes = 30'000'000'000LL;
        // ...nor without frameeyeosc's eye data (Valve's values are recorded with it)
        m.status.tracking = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribStart).empty());
        m.status.tracking = true;
        // Its recording runs in the sheet: the eye capture's run with its "Stop"
        m.contrib.running = true;
        eyecam::Status& s = m.eyecam.status;
        s.state = eyecam::State::Recording;
        s.stateText = "recording";
        s.locked = true;
        s.protocol = contrib::kProtocol;
        s.stepLabel = "look_left";
        s.stepCount = 23;
        s.stepIndex = 19;
        s.elapsedS = 80;
        s.totalS = 94.5;
        s.stepRemainingS = 3;
        panel.render(m);
        CHECK(hits(panel, PanelAction::EyecamStop).size() == 1);
        CHECK(hits(panel, PanelAction::ContribStart).empty() && hits(panel, PanelAction::ContribDelete).empty());
        s.state = eyecam::State::Idle;
        s.stateText = "idle";
        m.contrib.running = false;
        // It didn't finish: "Record again"
        m.contrib.failure.shown = true;
        m.contrib.failure.why = contrib::Why::Incomplete;
        m.contrib.failure.message = "cues.csv";
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribStart).size() == 1);
        m.contrib.failure = contrib::Failure();
        // Recorded: pack, delete, close (and the cross)
        m.contrib.justDone = true;
        m.contrib.info.recordings.resize(2);
        m.contrib.info.recordings[0].bytes = m.contrib.info.recordings[1].bytes = 2'700'000'000LL;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribPack).size() == 1 && hits(panel, PanelAction::ContribDelete).size() == 1);
        CHECK(hits(panel, PanelAction::ContribClose).size() == 2 && hits(panel, PanelAction::ContribStart).empty());
        // Packing: no second one, no delete; packed with all of them: none until there are more
        m.contrib.progress.job = contrib::Job::Pack;
        m.contrib.progress.running = true;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribPack).empty() && hits(panel, PanelAction::ContribDelete).empty());
        m.contrib.progress = contrib::Progress();
        m.contrib.info.packed = "contrib_2026-10-25_14-25-02.tar.zst";
        m.contrib.info.packedCount = 2;
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribPack).empty());
        m.contrib.info.recordings.resize(3);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribPack).size() == 1);
        // Deleting: its confirmation first (only its buttons), "Cancel" back, then the delete (back to "Record")
        CHECK(press(panel, PanelAction::ContribDelete).action == PanelAction::None);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribDeleteConfirm).size() == 1);
        CHECK(hits(panel, PanelAction::ContribDelete).empty() && hits(panel, PanelAction::ContribPack).empty());
        CHECK(press(panel, PanelAction::ContribDeleteCancel).action == PanelAction::None);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribDeleteConfirm).empty());
        CHECK(hits(panel, PanelAction::ContribDelete).size() == 1);
        press(panel, PanelAction::ContribDelete);
        panel.render(m);
        CHECK(press(panel, PanelAction::ContribDeleteConfirm).action == PanelAction::ContribDeleteConfirm);
        // A tab closes it; the row offers "Recordings" now there is a folder, which opens the end's screen
        pressTab(panel, PanelTab::Basic);
        CHECK(!panel.contribOpen());
        panel.render(m);
        pressTab(panel, PanelTab::Advanced);
        m.contrib.justDone = false;
        panel.render(m);
        CHECK(panel.advPageShown() && hitsArg(panel, PanelAction::ContribOpen, manage) == 1);
        pressArg(panel, PanelAction::ContribOpen, manage);
        CHECK(panel.contribPage() == contrib::Page::Manage);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ContribPack).size() == 1 && hits(panel, PanelAction::ContribStart).empty());
    }
}

void testVrcFaceTrackingRow(const FontSet& fonts) {
    // The Output tab's "Also send to VRChat face tracking": On / Off right under "VRChat's own eyes too", only while
    // VRChat directly is the output. With the eye cameras in use (the pupil row under it), set up but off (the dashed
    // line) or not there at all, in both languages: inside the card, apart from the rows around it
    for (const Language language : {Language::Ja, Language::En}) {
        for (const int cameras : {0, 1, 2}) {  // in use, switched off, no eyecam-rec
            PanelModel m = cameras == 2 ? modelWith(Lids::Valve, false) : modelWith(Lids::Both);
            m.language = language;
            if (cameras == 1) {
                m.config.root.set(key::kCameraLids, JsonValue::makeBool(false));
                m.status.camera.used[0] = m.status.camera.used[1] = false;
            }
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Output);
            panel.render(m);
            const std::vector<EyePanel::HitArea> face = hits(panel, PanelAction::SetBool, key::kVrcFaceTracking);
            const std::vector<EyePanel::HitArea> native = hits(panel, PanelAction::SetBool, key::kNativeEyes);
            CHECK(face.size() == 2 && native.size() == 2);
            if (face.size() != 2 || native.size() != 2) continue;
            CHECK(face[0].hit.arg == 1 && face[1].hit.arg == 0);  // "On", "Off"
            for (const EyePanel::HitArea& a : face) {
                CHECK(a.x >= 438 && a.x + a.w <= 1154 + 0.5 && a.y >= 110 && a.y + a.h <= 676 && a.h >= 40);
                // (below the native eyes' row and its hint)
                for (const EyePanel::HitArea& n : native) CHECK(!overlaps(a, n) && a.y >= n.y + n.h + 16);
            }
            // ...and what comes under it (the pupils, or the dashed line to the eye cameras tab) further down
            std::vector<EyePanel::HitArea> below = hits(panel, PanelAction::SetInteger, key::kPupilBits);
            for (const EyePanel::HitArea& area : hits(panel, PanelAction::Tab)) {
                if (area.y > 100 && area.x > 400) below.push_back(area);
            }
            CHECK(below.size() == (cameras == 0 ? 5u : (cameras == 1 ? 1u : 0u)));
            for (const EyePanel::HitArea& b : below) CHECK(b.y >= face[0].y + face[0].h + 16 && b.y + b.h <= 676);
            CHECK(allInsideAndTall(panel));
            // Locked: drawn, nothing to press (the row above still there)
            PanelModel locked = m;
            locked.status.locked.push_back(key::kVrcFaceTracking);
            panel.render(locked);
            CHECK(hits(panel, PanelAction::SetBool, key::kVrcFaceTracking).empty());
            CHECK(hits(panel, PanelAction::SetBool, key::kNativeEyes).size() == 2);
            // The other outputs: not there, their rows as before
            for (const char* output : {kOutputLivelink, kOutputModule}) {
                PanelModel other = m;
                other.config.root.set(key::kOutput, JsonValue::makeString(output));
                panel.render(other);
                CHECK(hits(panel, PanelAction::SetBool, key::kVrcFaceTracking).empty());
                CHECK(hits(panel, PanelAction::SetBool, key::kNativeEyes).empty() && allInsideAndTall(panel));
            }
        }
    }
}

/**
 * A model for "Data": the eye logs counted, and eyecam-rec (running, idle) counting its recordings and calibration images.
 * @param language the language
 * @return the model
 */
PanelModel dataModel(Language language) {
    PanelModel m = modelWith(Lids::Both, true);
    m.language = language;
    m.savedData.eyeLogsCounted = true;
    m.savedData.eyeLogs = {12, 2'412'000'000LL};
    eyecam::Stored& s = m.eyecam.status.stored;
    s.present = true;
    s.scannedUnix = 1.0;
    s.recCount = 13;
    s.recBytes = 25'310'000'000LL;
    s.calibCount = 52;
    s.calibBytes = 21'940'000'000LL;
    return m;
}

/**
 * The usable "Delete"s on "Data", by kind.
 * @param panel the panel (rendered)
 * @return their kinds, top to bottom
 */
std::vector<int> dataDeletes(const EyePanel& panel) {
    std::vector<int> kinds;
    for (const EyePanel::HitArea& area : hits(panel, PanelAction::DataDelete)) kinds.push_back(area.hit.arg);
    return kinds;
}

void testSavedData(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        EyePanel panel(fonts);
        PanelModel m = dataModel(language);
        panel.setTab(PanelTab::Advanced);
        panel.setAdvPage(AdvPage::Data);
        panel.render(m);
        // A row a kind, each with its "Delete", inside the card, one under the other, with no scrolling
        CHECK((subTabs(panel) == std::vector<int> {0, 1, 2, 3}));
        CHECK((dataDeletes(panel) == std::vector<int> {0, 1, 2}));
        CHECK(panel.advancedMaxScroll() == 0.0 && hits(panel, PanelAction::AdvancedScroll).empty());
        const std::vector<EyePanel::HitArea> rows = hits(panel, PanelAction::DataDelete);
        for (size_t i = 0; i < rows.size(); ++i) {
            CHECK(rows[i].x > 400 && rows[i].x + rows[i].w <= panel.width() - 20);
            CHECK(rows[i].y >= 110 && rows[i].y + rows[i].h <= 676);
            if (i > 0) CHECK(rows[i].y >= rows[i - 1].y + rows[i - 1].h);
        }
        // eyecam-rec recording, calibrating, or deleting already: only the eye logs
        for (const eyecam::State state : {eyecam::State::Searching, eyecam::State::Recording,
                                          eyecam::State::Calibrating}) {
            PanelModel busy = dataModel(language);
            busy.eyecam.status.state = state;
            panel.render(busy);
            // (a recording shows its steps in the tab's place)
            if (state == eyecam::State::Calibrating) CHECK((dataDeletes(panel) == std::vector<int> {0}));
            CHECK(hits(panel, PanelAction::DataDelete).size() <= 1);
        }
        PanelModel deleting = dataModel(language);
        deleting.eyecam.status.stored.deleting = "rec";
        deleting.savedData.of(stored::Kind::EyecamRecordings).running = true;
        panel.render(deleting);
        CHECK((dataDeletes(panel) == std::vector<int> {0}));
        // An eye log's delete under way: not again; done: the others stay
        PanelModel logs = dataModel(language);
        logs.savedData.of(stored::Kind::EyeLogs).running = true;
        panel.render(logs);
        CHECK((dataDeletes(panel) == std::vector<int> {1, 2}));
        // eyecam-rec stopped (or one that doesn't count them): its rows, without a delete; not installed: none
        PanelModel stopped = dataModel(language);
        stopped.eyecam.visible = false;
        panel.render(stopped);
        CHECK((dataDeletes(panel) == std::vector<int> {0}));
        PanelModel older = dataModel(language);
        older.eyecam.status.stored = eyecam::Stored();
        panel.render(older);
        CHECK((dataDeletes(panel) == std::vector<int> {0}));
        PanelModel plain = modelWith(Lids::Valve, false);
        plain.language = language;
        plain.savedData = m.savedData;
        panel.render(plain);
        CHECK((dataDeletes(panel) == std::vector<int> {0}));
        // Nothing to delete, or not counted yet: nothing to press
        PanelModel none = dataModel(language);
        none.savedData.eyeLogs = stored::Usage();
        none.eyecam.status.stored.recCount = 0;
        none.eyecam.status.stored.calibCount = 0;
        panel.render(none);
        CHECK(dataDeletes(panel).empty());
        PanelModel counting = dataModel(language);
        counting.savedData.eyeLogsCounted = false;
        counting.eyecam.status.stored.scannedUnix = 0.0;
        panel.render(counting);
        CHECK(dataDeletes(panel).empty());
        // Each kind's confirmation in the page's place: only its two buttons, inside the card; "Cancel" goes back
        for (int kind = 0; kind < stored::kKindCount; ++kind) {
            panel.render(m);
            CHECK(pressArg(panel, PanelAction::DataDelete, kind).action == PanelAction::None);
            CHECK(panel.dataConfirm() == kind);
            for (const bool recording : {false, true}) {
                PanelModel shown = m;
                shown.recording.recording = recording;
                panel.render(shown);
                const std::vector<EyePanel::HitArea> yes = hits(panel, PanelAction::DataDeleteConfirm);
                const std::vector<EyePanel::HitArea> no = hits(panel, PanelAction::DataDeleteCancel);
                CHECK(yes.size() == 1 && no.size() == 1 && subTabs(panel).empty() && dataDeletes(panel).empty());
                for (const std::vector<EyePanel::HitArea>* buttons : {&yes, &no}) {
                    for (const EyePanel::HitArea& area : *buttons) {
                        CHECK(area.x > 400 && area.x + area.w <= panel.width() - 20);
                        CHECK(area.y >= 110 && area.y + area.h <= 676);
                    }
                }
                if (!yes.empty()) CHECK(yes[0].hit.arg == kind);
            }
            CHECK(press(panel, PanelAction::DataDeleteCancel).action == PanelAction::None);
            CHECK(panel.dataConfirm() == -1);
        }
        // Confirmed: the kind goes to the caller, and the page shows again
        panel.render(m);
        pressArg(panel, PanelAction::DataDelete, static_cast<int>(stored::Kind::CalibImages));
        panel.render(m);
        const PanelHit confirmed = press(panel, PanelAction::DataDeleteConfirm);
        CHECK(confirmed.action == PanelAction::DataDeleteConfirm);
        CHECK(confirmed.arg == static_cast<int>(stored::Kind::CalibImages) && panel.dataConfirm() == -1);
        // eyecam-rec started calibrating meanwhile: "Delete" can't be pressed on it
        panel.render(m);
        pressArg(panel, PanelAction::DataDelete, static_cast<int>(stored::Kind::EyecamRecordings));
        CHECK(panel.dataConfirm() == static_cast<int>(stored::Kind::EyecamRecordings));
        PanelModel calibrating = dataModel(language);
        calibrating.eyecam.status.state = eyecam::State::Calibrating;
        panel.render(calibrating);
        CHECK(hits(panel, PanelAction::DataDeleteConfirm).empty() && hits(panel, PanelAction::DataDeleteCancel).size() == 1);
        // Another tab closes it
        pressTab(panel, PanelTab::Basic);
        CHECK(panel.dataConfirm() == -1);
        // Done, and not all of it: drawn without trouble
        PanelModel done = dataModel(language);
        done.savedData.of(stored::Kind::EyeLogs).done = true;
        done.savedData.of(stored::Kind::EyeLogs).ok = true;
        done.savedData.of(stored::Kind::EyecamRecordings).done = true;
        done.savedData.of(stored::Kind::EyecamRecordings).error = std::string(300, 'x');
        panel.setTab(PanelTab::Advanced);
        panel.render(done);
        CHECK((dataDeletes(panel) == std::vector<int> {0, 1, 2}));
    }
}

/**
 * A model for "Other apps": frameeyeosc 0.10 running, sending to VRChat at 192.168.0.60:9000 (automatic), with these
 * entries in config.json.
 * @param language the language
 * @param list extra_outputs as JSON
 * @param lanOnly lan_only
 * @return the model
 */
PanelModel extrasModel(Language language, const std::string& list, bool lanOnly = true) {
    PanelModel m = modelWith(Lids::Valve, false);
    m.language = language;
    JsonValue entries;
    std::string error;
    CHECK(parseJson(list, entries, error));
    m.config.root.set(key::kExtraOutputs, entries);
    m.config.root.set(key::kLanOnly, JsonValue::makeBool(lanOnly));
    EyeStatus& s = m.status;
    s.output = kOutputVrchat;
    s.sending = true;
    s.targetMode = "auto";
    s.target = "192.168.0.60:9000";
    s.extrasKnown = true;
    s.lanOnly = lanOnly;
    s.net = "lan";
    return m;
}

/** Three entries: on the main output's PC, osc to a VPN address, and a public address. */
const char* const kThreeExtras = R"j([
    {"format": "feo1", "host": "main", "port": 11113},
    {"name": "Gaze", "format": "osc", "host": "100.101.5.7", "port": 9015},
    {"format": "feo1", "host": "203.0.113.5", "port": 11113}])j";

/**
 * frameeyeosc's state for kThreeExtras: the first two sending, the third refused (lan_only on) or sent to and marked
 * public (off).
 * @param m the model
 * @param lanOnly lan_only
 */
void liveThree(PanelModel& m, bool lanOnly) {
    const char* targets[3] = {"192.168.0.60:11113", "100.101.5.7:9015", lanOnly ? "" : "203.0.113.5:11113"};
    const char* nets[3] = {"lan", "vpn", lanOnly ? "" : "public"};
    const char* names[3] = {"App 1", "Gaze", "App 3"};
    m.status.extras.clear();
    for (int i = 0; i < 3; ++i) {
        ExtraLive e;
        e.index = i + 1;
        e.name = names[i];
        e.enabled = true;
        e.format = i == 1 ? "osc" : "feo1";
        e.port = i == 1 ? 9015 : 11113;
        e.target = targets[i];
        e.net = nets[i];
        e.sending = !e.target.empty();
        if (i == 2 && lanOnly) e.refused = "public address";
        m.status.extras.push_back(e);
    }
}

/**
 * Whether the card's own buttons (not the tab row, the sub-tabs or the left column) are inside the card, tall and
 * wide enough to point at, and apart from each other.
 * @param panel the panel (rendered)
 * @return true if so
 */
bool cardButtonsApart(const EyePanel& panel) {
    std::vector<EyePanel::HitArea> own;
    for (const EyePanel::HitArea& area : panel.hitAreas()) {
        if (area.x < 400 || area.y < 170) continue;
        own.push_back(area);
    }
    bool ok = true;
    for (size_t i = 0; i < own.size(); ++i) {
        const EyePanel::HitArea& a = own[i];
        if (a.x < 438 - 0.5 || a.x + a.w > 1154 + 0.5 || a.y + a.h > 676 || a.h < 40 || a.w < 40) {
            std::fprintf(stderr, "  button %d (arg %d) at %.0f,%.0f %.0fx%.0f\n", static_cast<int>(a.hit.action),
                         a.hit.arg, a.x, a.y, a.w, a.h);
            ok = false;
        }
        for (size_t j = i + 1; j < own.size(); ++j) ok = ok && !overlaps(a, own[j]);
    }
    return ok;
}

/**
 * The Output tab's sub-tabs and "Other apps"' list: a row per entry (Send / Stop, Change), "Add" below three, lan_only;
 * greyed while the command line locks them; the list without its live state from an older frameeyeosc; in both
 * languages, inside the card and apart.
 */
void testExtrasPage(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool lanOnly : {true, false}) {
            PanelModel m = extrasModel(language, kThreeExtras, lanOnly);
            liveThree(m, lanOnly);
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Output);
            panel.render(m);
            // The main destination first: the rows from before, and the other sub-tab to press
            CHECK(panel.outputPage() == OutputPage::Main);
            std::vector<EyePanel::HitArea> pages = hits(panel, PanelAction::OutputPage);
            CHECK(pages.size() == 1 && pages[0].hit.arg == static_cast<int>(OutputPage::Apps) && pages[0].y < 170);
            CHECK(hits(panel, PanelAction::HostAuto).size() == 1 && hits(panel, PanelAction::ExtraSend).empty());
            CHECK(allInsideAndTall(panel));
            CHECK(pressArg(panel, PanelAction::OutputPage, 1).action == PanelAction::None);
            CHECK(panel.outputPage() == OutputPage::Apps && panel.tab() == PanelTab::Output);
            panel.render(m);
            pages = hits(panel, PanelAction::OutputPage);
            CHECK(pages.size() == 1 && pages[0].hit.arg == static_cast<int>(OutputPage::Main));
            // Three rows (Send / Stop, Change), no "Add", lan_only's On / Off
            const std::vector<EyePanel::HitArea> sends = hits(panel, PanelAction::ExtraSend);
            CHECK(sends.size() == 6);
            for (size_t i = 0; i < sends.size(); ++i) {
                CHECK(sends[i].hit.arg == static_cast<int>(i / 2) * 2 + (i % 2 == 0 ? 1 : 0));
            }
            CHECK(hits(panel, PanelAction::ExtraEdit).size() == 3 && hits(panel, PanelAction::ExtraAdd).empty());
            CHECK(hits(panel, PanelAction::SetBool, key::kLanOnly).size() == 2);
            CHECK(allInsideAndTall(panel) && cardButtonsApart(panel));
            // Send / Stop goes to the caller
            CHECK(pressArg(panel, PanelAction::ExtraSend, 4).action == PanelAction::ExtraSend);
            // Two: "Add" across the card
            PanelModel two = extrasModel(language, R"j([{"format": "feo1", "host": "main", "port": 11113},
                {"enabled": false, "format": "osc", "host": "127.0.0.1", "port": 9015}])j", lanOnly);
            panel.render(two);
            const std::vector<EyePanel::HitArea> add = hits(panel, PanelAction::ExtraAdd);
            CHECK(add.size() == 1 && add[0].w > 700 && hits(panel, PanelAction::ExtraEdit).size() == 2);
            CHECK(allInsideAndTall(panel) && cardButtonsApart(panel));
            // None yet, and a list that isn't one (nothing to add to)
            PanelModel none = extrasModel(language, "[]", lanOnly);
            panel.render(none);
            CHECK(hits(panel, PanelAction::ExtraAdd).size() == 1 && hits(panel, PanelAction::ExtraEdit).empty());
            PanelModel odd = extrasModel(language, R"j({"format": "feo1"})j", lanOnly);
            panel.render(odd);
            CHECK(hits(panel, PanelAction::ExtraAdd).empty() && hits(panel, PanelAction::ExtraEdit).empty());
            CHECK(hits(panel, PanelAction::SetBool, key::kLanOnly).size() == 2);
            // Locked by the command line (--extra, --no-lan-only): drawn, nothing to press
            PanelModel locked = m;
            locked.status.locked = {key::kExtraOutputs, key::kLanOnly};
            locked.status.effective = locked.config.root;
            panel.render(locked);
            CHECK(hits(panel, PanelAction::ExtraSend).empty() && hits(panel, PanelAction::ExtraEdit).empty());
            CHECK(hits(panel, PanelAction::ExtraAdd).empty());
            CHECK(hits(panel, PanelAction::SetBool, key::kLanOnly).empty());
            // An older frameeyeosc (no "extras" in status.json): the list as written, still to be changed
            PanelModel old = m;
            old.status.extrasKnown = false;
            old.status.extras.clear();
            panel.render(old);
            CHECK(hits(panel, PanelAction::ExtraEdit).size() == 3 && hits(panel, PanelAction::ExtraSend).size() == 6);
            CHECK(allInsideAndTall(panel) && cardButtonsApart(panel));
            // ...and with frameeyeosc not running
            PanelModel stopped = m;
            stopped.status.running = false;
            panel.render(stopped);
            CHECK(hits(panel, PanelAction::ExtraEdit).size() == 3 && allInsideAndTall(panel));
            // Remembered while other tabs show
            pressTab(panel, PanelTab::Gaze);
            panel.render(m);
            pressTab(panel, PanelTab::Output);
            panel.render(m);
            CHECK(panel.outputPage() == OutputPage::Apps && hits(panel, PanelAction::ExtraEdit).size() == 3);
        }
    }
}

/**
 * The add / change flow, pressed through as the laser pointer would: the format (Next only once chosen), the host (an
 * address typed on the keypad; a public one only with lan_only off, never a broadcast), the port, and the summary
 * (Save not while it repeats the main output's or another entry's destination); a
 * change's delete with its confirmation in the panel; what the presses hand the caller and what that writes. Every
 * screen's buttons pressed in turn on a panel in that state ("sweep"): each does what it says, inside the card.
 */
void testExtrasFlow(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        PanelModel m = extrasModel(language, R"j([{"format": "feo1", "host": "main", "port": 11113}])j");
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Output);
        panel.setOutputPage(OutputPage::Apps);
        panel.render(m);
        CHECK(press(panel, PanelAction::ExtraAdd).action == PanelAction::None);
        CHECK(panel.extrasStep() == ExtrasStep::Format && panel.extrasDraft().name == "App 2");
        panel.render(m);
        // 1: two cards, Cancel; Next once one is chosen
        CHECK(hits(panel, PanelAction::ExtraFormat).size() == 2 && hits(panel, PanelAction::ExtraStep).empty());
        CHECK(hits(panel, PanelAction::ExtraCancel).size() == 1 && cardButtonsApart(panel));
        pressArg(panel, PanelAction::ExtraFormat, 1);
        CHECK(panel.extrasDraft().format == "osc" && panel.extrasDraft().port == 9015);
        panel.render(m);
        CHECK(press(panel, PanelAction::ExtraStep).action == PanelAction::None);
        CHECK(panel.extrasStep() == ExtrasStep::Host);
        panel.render(m);
        // 2: four choices (the main output's PC chosen), Back and Next
        CHECK(hits(panel, PanelAction::ExtraHost).size() == 4 && hits(panel, PanelAction::ExtraStep).size() == 2);
        CHECK(hits(panel, PanelAction::ExtraKey).empty() && cardButtonsApart(panel));
        pressArg(panel, PanelAction::ExtraHost, static_cast<int>(extras::HostChoice::Ip));
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraKey).size() == 12 && cardButtonsApart(panel));
        // (Next not yet: nothing typed; only Back)
        CHECK(hits(panel, PanelAction::ExtraStep).size() == 1);
        const auto type = [&](const std::string& text, const PanelModel& model) {
            for (const char c : text) {
                pressArg(panel, PanelAction::ExtraKey, c);
                panel.render(model);
            }
        };
        type("203.0.113.5", m);
        CHECK(panel.extrasDraft().ip == "203.0.113.5" && hits(panel, PanelAction::ExtraStep).size() == 1);
        // A press of Next that isn't drawn does nothing either (lan_only on)
        panel.openExtrasFlow(ExtrasStep::Host, panel.extrasDraft());
        // ...with lan_only off it can go on
        PanelModel open = extrasModel(language, R"j([{"format": "feo1", "host": "main", "port": 11113}])j", false);
        panel.render(open);
        CHECK(hits(panel, PanelAction::ExtraStep).size() == 2);
        panel.render(m);
        for (int i = 0; i < 11; ++i) pressArg(panel, PanelAction::ExtraKey, host_entry::kBackspace);
        panel.render(m);
        CHECK(panel.extrasDraft().ip.empty());
        type("255.255.255.255", m);
        CHECK(hits(panel, PanelAction::ExtraStep).size() == 1);
        for (int i = 0; i < 15; ++i) pressArg(panel, PanelAction::ExtraKey, host_entry::kBackspace);
        panel.render(m);
        type("192.168.1.30", m);
        CHECK(hits(panel, PanelAction::ExtraStep).size() == 2);
        pressArg(panel, PanelAction::ExtraStep, static_cast<int>(ExtrasStep::Port));
        CHECK(panel.extrasStep() == ExtrasStep::Port);
        panel.render(m);
        // 3: the port (nothing else to choose for osc), Back and "Add and send"; no delete while adding
        CHECK(hits(panel, PanelAction::ExtraPort).size() == 2 && hits(panel, PanelAction::SetBool).empty());
        CHECK(hits(panel, PanelAction::ExtraSave).size() == 1 && hits(panel, PanelAction::ExtraDelete).empty());
        CHECK(cardButtonsApart(panel));
        pressArg(panel, PanelAction::ExtraPort, 1);
        CHECK(panel.extrasDraft().port == 9016);
        panel.render(m);
        // Save goes to the caller, which writes it and closes the flow
        CHECK(press(panel, PanelAction::ExtraSave).action == PanelAction::ExtraSave);
        std::string error;
        CHECK(extras::applyDraft(m.config.root, panel.extrasDraft(), error));
        panel.closeExtrasFlow();
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraEdit).size() == 2 && hits(panel, PanelAction::ExtraAdd).size() == 1);
        const extras::List list = extrasList(m);
        CHECK(list.entries.size() == 2 && list.entries[1].host == "192.168.1.30" && list.entries[1].port == 9016);
        CHECK(list.entries.size() == 2 && list.entries[1].format == "osc");
        CHECK(extras::rawEntry(m.config.root, 1).find("lids") == std::string::npos);
        // The same destination as the first entry: no Save until the port changes
        press(panel, PanelAction::ExtraAdd);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraFormat, 0);
        panel.render(m);
        press(panel, PanelAction::ExtraStep);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraStep, static_cast<int>(ExtrasStep::Port));
        panel.render(m);
        CHECK(panel.extrasStep() == ExtrasStep::Port && hits(panel, PanelAction::ExtraSave).empty());
        pressArg(panel, PanelAction::ExtraPort, 1);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraSave).size() == 1);
        // ...or the main output's (VRChat at 9000 on the same PC)
        extras::Draft main = panel.extrasDraft();
        main.port = 9000;
        panel.openExtrasFlow(ExtrasStep::Port, main);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraSave).empty());
        // Changing the first: its values, and delete with a confirmation in the panel
        panel.closeExtrasFlow();
        panel.render(m);
        pressArg(panel, PanelAction::ExtraEdit, 0);
        CHECK(panel.extrasStep() == ExtrasStep::Format && panel.extrasDraft().edit == 0);
        CHECK(panel.extrasDraft().format == "feo1" && !panel.extrasDraft().original.empty());
        panel.render(m);
        pressArg(panel, PanelAction::ExtraStep, static_cast<int>(ExtrasStep::Host));
        panel.render(m);
        pressArg(panel, PanelAction::ExtraStep, static_cast<int>(ExtrasStep::Port));
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraDelete).size() == 1 && hits(panel, PanelAction::ExtraSave).size() == 1);
        CHECK(press(panel, PanelAction::ExtraDelete).action == PanelAction::None && panel.extrasDeleteOpen());
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraDeleteConfirm).size() == 1);
        CHECK(hits(panel, PanelAction::ExtraDeleteCancel).size() == 1 && hits(panel, PanelAction::ExtraSave).empty());
        CHECK(cardButtonsApart(panel));
        CHECK(press(panel, PanelAction::ExtraDeleteCancel).action == PanelAction::None && !panel.extrasDeleteOpen());
        panel.render(m);
        press(panel, PanelAction::ExtraDelete);
        panel.render(m);
        CHECK(press(panel, PanelAction::ExtraDeleteConfirm).action == PanelAction::ExtraDeleteConfirm);
        const extras::Draft gone = panel.extrasDraft();
        CHECK(extras::removeEntry(m.config.root, gone.edit, gone.original, error));
        CHECK(extrasList(m).entries.size() == 1 && extrasList(m).entries[0].host == "192.168.1.30");
        // Another tab closes the flow; the lock closes it too
        panel.openExtrasFlow(ExtrasStep::Host, extras::newDraft(1));
        panel.render(m);
        pressTab(panel, PanelTab::Basic);
        CHECK(panel.extrasStep() == ExtrasStep::List);
        panel.render(m);
        pressTab(panel, PanelTab::Output);
        CHECK(panel.tab() == PanelTab::Output && panel.outputPage() == OutputPage::Apps);
        panel.openExtrasFlow(ExtrasStep::Format, extras::newDraft(1));
        PanelModel locked = m;
        locked.status.locked = {key::kExtraOutputs};
        locked.status.effective = locked.config.root;
        panel.render(locked);
        CHECK(panel.extrasStep() == ExtrasStep::List && hits(panel, PanelAction::ExtraFormat).empty());

        // The sweep: each screen's buttons, each pressed on a panel in that state
        PanelModel three = extrasModel(language, kThreeExtras);
        liveThree(three, true);
        extras::Draft adding = extras::newDraft(1);
        extras::chooseFormat(adding, extras::kOsc);
        extras::Draft typed = adding;
        typed.host = extras::HostChoice::Ip;
        typed.ip = "100.101.5.8";
        const extras::List threeList = extrasList(three);
        extras::Draft editing = extras::draftOf(threeList.entries[1], extras::rawEntry(three.config.root, 1));
        extras::Draft kept = editing;
        kept.kept = "bridge-pc.local";
        kept.host = extras::HostChoice::Keep;
        const struct {
            ExtrasStep step;
            extras::Draft draft;
            bool confirm;
            size_t least;  ///< buttons it has at least, the tab row's left out
        } screens[] = {
            {ExtrasStep::List, adding, false, 6 + 3 + 2},
            {ExtrasStep::Format, extras::newDraft(1), false, 3},
            {ExtrasStep::Format, adding, false, 4},
            {ExtrasStep::Host, adding, false, 4 + 2},
            {ExtrasStep::Host, typed, false, 4 + 12 + 2},
            {ExtrasStep::Host, kept, false, 5 + 2},
            {ExtrasStep::Port, typed, false, 4},
            {ExtrasStep::Port, editing, false, 5},
            {ExtrasStep::Port, editing, true, 6},
        };
        for (const auto& screen : screens) {
            const auto setUp = [&](EyePanel& p) {
                p.setTab(PanelTab::Output);
                p.setOutputPage(OutputPage::Apps);
                p.render(three);
                if (screen.step != ExtrasStep::List) p.openExtrasFlow(screen.step, screen.draft, screen.confirm);
                p.render(three);
            };
            EyePanel shown(fonts);
            setUp(shown);
            CHECK(cardButtonsApart(shown) && allInsideAndTall(shown));
            std::vector<EyePanel::HitArea> own;
            for (const EyePanel::HitArea& area : shown.hitAreas()) {
                if (area.x > 400 && area.y > 100) own.push_back(area);
            }
            CHECK(own.size() >= screen.least);
            for (const EyePanel::HitArea& area : own) {
                EyePanel p(fonts);
                setUp(p);
                const PanelHit got = p.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
                // What it hands the caller is itself, or nothing (handled inside)
                CHECK(got.action == PanelAction::None || got == area.hit);
                const PanelAction a = area.hit.action;
                if (a == PanelAction::ExtraCancel) CHECK(p.extrasStep() == ExtrasStep::List);
                if (a == PanelAction::ExtraStep) CHECK(static_cast<int>(p.extrasStep()) == area.hit.arg);
                if (a == PanelAction::ExtraEdit) CHECK(p.extrasDraft().edit == area.hit.arg);
                if (a == PanelAction::ExtraAdd) CHECK(p.extrasStep() == ExtrasStep::Format);
                if (a == PanelAction::ExtraDelete) CHECK(p.extrasDeleteOpen());
                if (a == PanelAction::ExtraDeleteCancel) CHECK(!p.extrasDeleteOpen());
                if (a == PanelAction::ExtraHost) CHECK(static_cast<int>(p.extrasDraft().host) == area.hit.arg);
                if (a == PanelAction::ExtraSave || a == PanelAction::ExtraDeleteConfirm ||
                    a == PanelAction::ExtraSend) {
                    CHECK(got == area.hit);
                }
            }
        }
    }
}

/**
 * The port's keypad, pressed as the laser pointer would: the main output's port row (its value opens the keypad with
 * the port now; digits, backspace, OK and Cancel, no '.'; OK refuses 0 / above 65535 and stays open, takes 1-65535 as
 * the setting's SetInteger; not while the port is locked; − and ＋ stay), and "Other apps"' step 3 (OK puts it in
 * the draft as − and ＋ do, so the main output's port is refused there as before). In both languages, inside the card.
 */
void testPortKeypad(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        PanelModel m = extrasModel(language, R"j([{"format": "feo1", "host": "main", "port": 11113}])j");
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Output);
        panel.setOutputPage(OutputPage::Main);
        panel.render(m);
        // The row: − and ＋, the value between them
        CHECK(hits(panel, PanelAction::Step, key::kPort).size() == 2);
        const std::vector<EyePanel::HitArea> value = hits(panel, PanelAction::PortEnter, key::kPort);
        CHECK(value.size() == 1 && value[0].hit.arg == 9000 && cardButtonsApart(panel));
        CHECK(press(panel, PanelAction::PortEnter).action == PanelAction::None);
        CHECK(panel.keypadOpen() && panel.keypadFor() == KeypadFor::Port && panel.keypadText() == "9000");
        panel.render(m);
        // Only the keypad's buttons: ten digits and backspace (no '.'), OK and Cancel
        const std::vector<EyePanel::HitArea> keys = hits(panel, PanelAction::KeypadKey);
        CHECK(keys.size() == 11 && hits(panel, PanelAction::KeypadOk).size() == 1);
        CHECK(hits(panel, PanelAction::KeypadCancel).size() == 1 && panel.hitAreas().size() == 13);
        CHECK(std::none_of(keys.begin(), keys.end(), [](const EyePanel::HitArea& k) { return k.hit.arg == '.'; }));
        const auto type = [&](const std::string& text) {
            for (const char c : text) {
                pressArg(panel, PanelAction::KeypadKey, c == '<' ? host_entry::kBackspace : c);
                panel.render(m);
            }
        };
        // Above 65535: OK refuses it and stays open, the next key clears the error
        type("<<<<70000");
        CHECK(panel.keypadText() == "70000");
        CHECK(press(panel, PanelAction::KeypadOk).action == PanelAction::None && panel.keypadOpen());
        panel.render(m);
        type("<");
        CHECK(panel.keypadText() == "7000");
        // Past 5 digits nothing more goes in; nothing typed is refused too
        type("12");
        CHECK(panel.keypadText() == "70001");
        type("<<<<<");
        CHECK(press(panel, PanelAction::KeypadOk).action == PanelAction::None && panel.keypadOpen());
        panel.render(m);
        // Cancel: closed, nothing handed on
        CHECK(press(panel, PanelAction::KeypadCancel).action == PanelAction::None && !panel.keypadOpen());
        panel.render(m);
        CHECK(hits(panel, PanelAction::PortEnter).size() == 1);
        // OK with 11112: handed on as the port's SetInteger, closed
        press(panel, PanelAction::PortEnter);
        panel.render(m);
        type("<<<<11112");
        const PanelHit ok = press(panel, PanelAction::KeypadOk);
        CHECK(ok.action == PanelAction::SetInteger && ok.key != nullptr && std::string(ok.key) == key::kPort);
        CHECK(ok.arg == 11112 && !panel.keypadOpen());
        // Locked by the command line: no keypad (nor − and ＋)
        PanelModel locked = m;
        locked.status.locked = {key::kPort};
        locked.status.effective.set(key::kPort, JsonValue::makeNumber(9123, true));
        panel.render(locked);
        CHECK(hits(panel, PanelAction::PortEnter).empty() && hits(panel, PanelAction::Step, key::kPort).empty());

        // "Other apps"' step 3: the value opens the keypad with the draft's port; OK sets the draft's port
        panel.setOutputPage(OutputPage::Apps);
        panel.render(m);
        press(panel, PanelAction::ExtraAdd);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraFormat, 1);
        panel.render(m);
        press(panel, PanelAction::ExtraStep);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraStep, static_cast<int>(ExtrasStep::Port));
        panel.render(m);
        CHECK(panel.extrasStep() == ExtrasStep::Port && panel.extrasDraft().port == 9015);
        CHECK(hits(panel, PanelAction::ExtraPort).size() == 2 && hits(panel, PanelAction::ExtraPortEnter).size() == 1);
        CHECK(cardButtonsApart(panel) && hits(panel, PanelAction::ExtraSave).size() == 1);
        CHECK(press(panel, PanelAction::ExtraPortEnter).action == PanelAction::None);
        CHECK(panel.keypadOpen() && panel.keypadFor() == KeypadFor::ExtraPort && panel.keypadText() == "9015");
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraSave).empty() && hits(panel, PanelAction::KeypadKey).size() == 11);
        // 0 is refused; the draft keeps its port
        type("<<<<0");
        CHECK(press(panel, PanelAction::KeypadOk).action == PanelAction::None && panel.keypadOpen());
        CHECK(panel.extrasDraft().port == 9015);
        panel.render(m);
        // The main output's port (VRChat at 9000 on the same PC): set, and Save is held back as with − and ＋
        type("9000");
        CHECK(press(panel, PanelAction::KeypadOk).action == PanelAction::None && !panel.keypadOpen());
        CHECK(panel.extrasDraft().port == 9000 && panel.extrasStep() == ExtrasStep::Port);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraSave).empty());
        // Another port: Save is back; Cancel leaves the draft as it was
        press(panel, PanelAction::ExtraPortEnter);
        panel.render(m);
        type("<<<<9016");
        press(panel, PanelAction::KeypadOk);
        panel.render(m);
        CHECK(panel.extrasDraft().port == 9016 && hits(panel, PanelAction::ExtraSave).size() == 1);
        press(panel, PanelAction::ExtraPortEnter);
        panel.render(m);
        type("<<<<1");
        CHECK(press(panel, PanelAction::KeypadCancel).action == PanelAction::None && !panel.keypadOpen());
        CHECK(panel.extrasDraft().port == 9016);
        // A keypad left open on a step 3 that is gone (the flow closed) changes nothing when OK is pressed
        panel.render(m);
        press(panel, PanelAction::ExtraPortEnter);
        panel.render(m);
        panel.closeExtrasFlow();
        type("<<<<1234");
        press(panel, PanelAction::KeypadOk);
        CHECK(!panel.keypadOpen() && panel.extrasStep() == ExtrasStep::List);
    }
}

/**
 * The Eye fit tab's buttons as last drawn, inside the card and apart (the tabs and the left column left out, and the
 * area under the "..." menu that closes it).
 * @param panel the panel
 */
void checkEyeFitInside(const EyePanel& panel) {
    std::vector<EyePanel::HitArea> own;
    for (const EyePanel::HitArea& area : panel.hitAreas()) {
        if (area.hit.action == PanelAction::Tab || area.x < 416) continue;
        CHECK(area.y >= 96 && area.y + area.h <= 676 && area.x >= 416 && area.x + area.w <= 1176);
        if (area.hit.action == PanelAction::FitMenu && area.h > 100) continue;
        own.push_back(area);
    }
    for (size_t i = 0; i < own.size(); ++i) {
        for (size_t j = i + 1; j < own.size(); ++j) CHECK(!overlaps(own[i], own[j]));
    }
}

/**
 * The Eye fit tab: the fit box at the top (the whole fit, "Center only" and "?" in one row, the box growing under it
 * for a failure), "Gaze source" under it (its header with the gaze error check's button; a row per source, sorted by
 * the wearer's error once measured; the detail panel with the button that switches), the footer ("Measure IPD", the
 * re-center switch, "..."). Tapping a row only shows it in the detail panel; its button switches (to the caller). With
 * "Fine-tune" open, its pages in "Gaze source"'s place; with either camera source in use its gaze page is grey (its
 * values don't move the camera's gaze). Everything inside the card, in both languages. With PANEL_TEST_PNG_DIR set, the
 * tab is drawn to PNGs there too.
 */
void testGazeSourceRow(const FontSet& fonts) {
    using gaze_measure::GazeSource;
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    const int valve = static_cast<int>(GazeSource::Valve);
    const int eyeball = static_cast<int>(GazeSource::Eyeball);
    const int pupil = static_cast<int>(GazeSource::Pupil);
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const auto png = [&](const EyePanel& panel, const std::string& name) {
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/eyefit_" + name + "_" + lang + "_2026-12-13_21-50-00.png");
        };
        // The rows: three, one under the other at the left, the detail panel's button (when there is one) to their
        // right; their sources from the top
        const auto rows = [&](const EyePanel& panel) {
            const std::vector<EyePanel::HitArea> r = hits(panel, PanelAction::GazeSourcePick);
            std::vector<int> order;
            CHECK(r.size() == 3);
            for (size_t k = 0; k < r.size(); ++k) {
                order.push_back(r[k].hit.arg);
                if (k > 0) CHECK(r[k].x == r[0].x && r[k].y >= r[k - 1].y + r[k - 1].h);
            }
            for (const EyePanel::HitArea& use : hits(panel, PanelAction::SetGazeSource)) {
                CHECK(!r.empty() && use.x >= r[0].x + r[0].w);
            }
            return order;
        };
        // From the top: the fit's row ("?" at its end), the gaze error check's button, the rows, the footer (IPD at
        // the left, the switch, "..." at the right)
        const auto layout = [&](const EyePanel& panel) {
            const std::vector<EyePanel::HitArea> start = hits(panel, PanelAction::FitStart);
            const std::vector<EyePanel::HitArea> center = hits(panel, PanelAction::FitCenter);
            const std::vector<EyePanel::HitArea> help = hits(panel, PanelAction::FitHelp);
            const std::vector<EyePanel::HitArea> measure = hits(panel, PanelAction::MeasureStart);
            const std::vector<EyePanel::HitArea> r = hits(panel, PanelAction::GazeSourcePick);
            const std::vector<EyePanel::HitArea> ipd = hits(panel, PanelAction::IpdOpen);
            const std::vector<EyePanel::HitArea> rewear = hits(panel, PanelAction::SetAutoRecenter);
            const std::vector<EyePanel::HitArea> menu = hits(panel, PanelAction::FitMenu);
            CHECK(start.size() == 1 && center.size() == 1 && help.size() == 1 && measure.size() == 1);
            CHECK(r.size() == 3 && ipd.size() == 1 && rewear.size() == 1 && menu.size() == 1);
            checkEyeFitInside(panel);
            if (start.size() != 1 || center.size() != 1 || help.size() != 1 || measure.size() != 1 || r.size() != 3 ||
                ipd.size() != 1 || rewear.size() != 1 || menu.size() != 1) {
                return;
            }
            CHECK(start[0].y == center[0].y && center[0].x > start[0].x && help[0].x > center[0].x);
            CHECK(help[0].hit.arg == 1 && help[0].x + help[0].w > 1100);
            CHECK(measure[0].y >= start[0].y + start[0].h && r[0].y >= measure[0].y + measure[0].h);
            CHECK(measure[0].x + measure[0].w > 1100);
            CHECK(ipd[0].y >= r[2].y + r[2].h && ipd[0].x <= 440);
            CHECK(rewear[0].y == ipd[0].y && rewear[0].x > ipd[0].x + ipd[0].w);
            CHECK(menu[0].y == ipd[0].y && menu[0].x >= rewear[0].x + rewear[0].w && menu[0].hit.arg == 1);
            // The rows and the detail panel's texts end above what is under them, however far the fit box grew
            CHECK(panel.gazeRoomLeft() >= 0);
        };
        EyePanel panel(fonts);
        // (no "what's new" over the tab when it is chosen again below)
        panel.setIntrosSeen(intro::allIds());
        panel.setTab(PanelTab::EyeFit);
        PanelModel m = modelWith(Lids::Valve, false);
        m.language = language;
        // Before any fit: nothing measured, Valve / the eyeball / the pupil position; Valve in use (its button grey)
        panel.render(m);
        layout(panel);
        CHECK((rows(panel) == std::vector<int> {valve, eyeball, pupil}));
        CHECK(panel.gazeRowShown() == valve && hits(panel, PanelAction::SetGazeSource).empty());
        png(panel, "notyet");
        // ...Valve's and the pupil position's rows with the developer's error in their bar's place, and the detail
        // panel with it too; the eyeball's row and detail panel without one: all inside the card
        for (const int i : {pupil, eyeball}) {
            CHECK(pressArg(panel, PanelAction::GazeSourcePick, i).action == PanelAction::None);
            panel.render(m);
            layout(panel);
            CHECK(panel.gazeRowShown() == i);
            png(panel, i == pupil ? "notyet_pupil" : "notyet_eyeball");
        }
        CHECK(gaze_measure::kDeveloperErrors[valve].known && !gaze_measure::kDeveloperErrors[eyeball].known &&
              gaze_measure::kDeveloperErrors[pupil].known);
        {
            // (each line whole in its row at the smallest size, 10 px: not cut short)
            const UiText& t = uiText(language);
            cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 8, 8);
            cairo_t* cr = cairo_create(surface);
            const Pen pen {cr, &fonts};
            const double rowW = hits(panel, PanelAction::GazeSourcePick)[0].w - 28;
            for (const int i : {valve, pupil}) {
                char value[32];
                std::snprintf(value, sizeof(value), "%.1f°", gaze_measure::kDeveloperErrors[i].error);
                char line[256];
                std::snprintf(line, sizeof(line), t.gazeDevFormat, value);
                CHECK(pen.measure(line, 10, false) <= rowW);
            }
            cairo_destroy(cr);
            cairo_surface_destroy(surface);
        }
        CHECK(pressArg(panel, PanelAction::GazeSourcePick, valve).action == PanelAction::None);
        panel.render(m);
        // A whole fit in config.json (gaze and both eyelids), its time known from the records
        m.config.root.set(key::kGazeOffsetX, JsonValue::makeNumber(0.067));
        m.config.root.set(key::kGazeGainUp, JsonValue::makeNumber(0.78));
        for (const auto& eye : kLidFitKeys) {
            const double readings[4] = {0.05, 0.9, 0.85, 0.7};
            for (int i = 0; i < 4; ++i) m.config.root.set(eye[i], JsonValue::makeNumber(readings[i]));
        }
        m.records.lastWholeFit = 1794706680.0;  // 2026-11-15 (the time as the local clock shows it)
        panel.render(m);
        layout(panel);
        const double rowsTop = hits(panel, PanelAction::GazeSourcePick)[0].y;
        png(panel, "fitted_valve");
        // Tapping a row: only shown in the detail panel (handled inside, nothing written), its button switching to it
        CHECK(pressArg(panel, PanelAction::GazeSourcePick, pupil).action == PanelAction::None);
        panel.render(m);
        CHECK(panel.gazeRowShown() == pupil && chosenGazeSource(SettingsView(m)) == GazeSource::Valve);
        {
            const std::vector<EyePanel::HitArea> use = hits(panel, PanelAction::SetGazeSource, key::kGazeSource);
            CHECK(use.size() == 1 && use[0].hit.arg == gazeSourceArg(GazeSource::Pupil));
        }
        rows(panel);
        png(panel, "row_pupil_nomap");
        // ...its maps there: the same button (its words say no fit comes next)
        m.cameraMaps[0] = m.cameraMaps[1] = true;
        panel.render(m);
        png(panel, "row_pupil");
        CHECK(press(panel, PanelAction::SetGazeSource).action == PanelAction::SetGazeSource);
        // Another tab and back: the one in use again
        pressTab(panel, PanelTab::Gaze);
        panel.render(m);
        pressTab(panel, PanelTab::EyeFit);
        panel.render(m);
        CHECK(panel.tab() == PanelTab::EyeFit && panel.gazeRowShown() == valve);
        // "pupil" written and in use (frameeyeosc says so in status.json's "eyeball" for both camera sources), with the
        // last check's numbers: the rows sorted by the error, the pupil position recommended; a row tapped before goes
        // back to the one in use once another source is in use
        CHECK(pressArg(panel, PanelAction::GazeSourcePick, eyeball).action == PanelAction::None);
        panel.render(m);
        CHECK(panel.gazeRowShown() == eyeball);
        m.status.eyeball = "in_use";
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[1]));
        for (const auto& eye : kPupilMapKeys) {
            for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
        }
        m.gazeSources = gaze_measure::sourceErrors(madeUpMeasure(true, -1, 0, true).result, 1.79e9);
        CHECK(gaze_measure::recommendedSource(m.gazeSources) == pupil);
        panel.render(m);
        CHECK(panel.gazeRowShown() == pupil && hits(panel, PanelAction::SetGazeSource).empty());
        layout(panel);
        {
            const std::vector<int> order = rows(panel);
            CHECK(order.size() == 3 && order[0] == pupil);
            for (size_t k = 1; k < order.size(); ++k) {
                CHECK(m.gazeSources.source[order[k - 1]].error <= m.gazeSources.source[order[k]].error);
            }
        }
        CHECK(hits(panel, PanelAction::GazeSourcePick)[0].y == rowsTop);
        png(panel, "measured_pupil");
        // Measured before the last whole fit: the same rows in the same order (greyed, "previous value")
        m.gazeSources.stale = true;
        panel.render(m);
        layout(panel);
        png(panel, "stale");
        m.gazeSources.stale = false;
        // The header's button starts the gaze error check (the caller starts it); while it runs, its screen in this
        // tab's place with only "Stop" and the tabs; the rows again once it is over
        CHECK(press(panel, PanelAction::MeasureStart).action == PanelAction::MeasureStart);
        m.measure.phase = gaze_measure::Phase::Running;
        m.measure.index = 3;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStop).size() == 1 && hits(panel, PanelAction::FitStart).empty());
        for (const EyePanel::HitArea& area : panel.hitAreas()) {
            CHECK(area.hit.action == PanelAction::Tab || area.hit.action == PanelAction::MeasureStop);
        }
        png(panel, "measuring");
        // ...stopped partway: said in the header, the numbers before it kept
        m.measure = gaze_measure::View();
        m.measure.phase = gaze_measure::Phase::Stopped;
        panel.render(m);
        layout(panel);
        png(panel, "measure_stopped");
        m.measure = gaze_measure::View();
        // ...not while frameeyeosc is not running (no button to press)
        m.status.running = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStart).empty() && hits(panel, PanelAction::GazeSourcePick).size() == 3);
        checkEyeFitInside(panel);
        png(panel, "not_running");
        m.status.running = true;
        m.gazeSources = gaze_measure::SourceErrors();
        // "eyeball" chosen and in use; the last whole fit kept its old map: the box grows with why (two lines at
        // most), everything still inside the card
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[2]));
        panel.render(m);
        layout(panel);
        const double fitBottom = hits(panel, PanelAction::MeasureStart)[0].y;
        m.status.eyeballMap.known = true;
        m.status.eyeballMap.result = "fitted";
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStart)[0].y == fitBottom);
        m.status.eyeballMap.result = "kept";
        m.status.eyeballMap.reason = "misses";
        m.status.eyeballMap.eye = "right";
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStart)[0].y > fitBottom);
        layout(panel);
        png(panel, "map_kept");
        m.status.eyeballMap.reason = "not_settled";
        m.status.eyeballMap.eye = "both";
        panel.render(m);
        layout(panel);
        png(panel, "map_kept_unsettled");
        m.status.eyeballMap.result = "partial";
        m.status.eyeballMap.reason = "misses";
        m.status.eyeballMap.eye = "right";
        panel.render(m);
        layout(panel);
        png(panel, "map_partial");
        m.status.eyeballMap = EyeballMapStatus();
        // An eye's glint pair seen too little at the last whole fit: said only with the pupil position (the only
        // source its slip correction is for), the box growing with it, everything inside the card; gone once a whole
        // fit calibrates both eyes
        m.status.pupilSlipShort[0] = true;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStart)[0].y == fitBottom);
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[1]));
        panel.render(m);
        layout(panel);
        const double pupilBottom = hits(panel, PanelAction::MeasureStart)[0].y;
        m.status.pupilSlipShort[0] = false;
        panel.render(m);
        const double pupilPlain = hits(panel, PanelAction::MeasureStart)[0].y;
        CHECK(pupilBottom > pupilPlain);
        for (const int eyes : {0, 2}) {
            m.status.pupilSlipShort[0] = eyes != 1;
            m.status.pupilSlipShort[1] = eyes != 0;
            panel.render(m);
            layout(panel);
            CHECK(hits(panel, PanelAction::MeasureStart)[0].y == pupilBottom);
            png(panel, eyes == 0 ? "slip_short_left" : "slip_short_both");
        }
        // ...with the old map kept too: both lines
        m.status.eyeballMap.known = true;
        m.status.eyeballMap.result = "kept";
        m.status.eyeballMap.reason = "misses";
        m.status.eyeballMap.eye = "right";
        panel.render(m);
        layout(panel);
        CHECK(hits(panel, PanelAction::MeasureStart)[0].y > pupilBottom);
        png(panel, "slip_short_map_kept");
        m.status.eyeballMap = EyeballMapStatus();
        m.status.pupilSlipShort[0] = m.status.pupilSlipShort[1] = false;
        panel.render(m);
        CHECK(hits(panel, PanelAction::MeasureStart)[0].y == pupilPlain);
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[2]));
        // ...waiting (no eyeball map until the next whole fit, or no eye cameras): its one line under the rows, which
        // stay where they were
        for (const char* waiting : {"no_map", "no_camera", "no_calibration"}) {
            m.status.eyeball = waiting;
            panel.render(m);
            layout(panel);
            CHECK(hits(panel, PanelAction::GazeSourcePick)[0].y == rowsTop);
            if (std::string(waiting) != "no_calibration") png(panel, std::string("eyeball_") + waiting);
        }
        m.status.eyeball = "in_use";
        // "Fine-tune" open, on either page: "Back" at the top left and the page switch in "Gaze source"'s place (no
        // rows); with the eyeball in use the gaze page can't be changed
        panel.setFitDetails(true);
        for (const int page : {0, 1}) {
            panel.setFitDetailsPage(page);
            panel.render(m);
            CHECK(hits(panel, PanelAction::GazeSourcePick).empty() && hits(panel, PanelAction::FitDetailsPage).size() == 2);
            const std::vector<EyePanel::HitArea> back = hits(panel, PanelAction::FitDetails);
            CHECK(back.size() == 1 && back[0].hit.arg == 0 && back[0].x <= 440);
            CHECK(hits(panel, PanelAction::FitStart).size() == 1 && hits(panel, PanelAction::FitMenu).size() == 1);
            checkEyeFitInside(panel);
            png(panel, page == 0 ? "details_gaze_eyeball" : "details_lids_eyeball");
        }
        panel.setFitDetailsPage(0);
        panel.render(m);
        CHECK(hits(panel, PanelAction::Step, key::kGazeDownHoldXDeg).empty());
        CHECK(hits(panel, PanelAction::Step, key::kGazeOffsetX).empty());
        CHECK(hits(panel, PanelAction::Step, key::kGazeGainUp).empty());
        // ...and with "pupil" written too (it runs as the eyeball)
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[1]));
        panel.render(m);
        CHECK(hits(panel, PanelAction::Step, key::kGazeOffsetX).empty());
        // "Eyeball" chosen but Valve's gaze sent (waiting for a fit, no eye cameras, an older frameeyeosc, or it not
        // running): the page works, since its values shape what is sent
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[2]));
        for (const char* waiting : {"no_map", "no_camera", ""}) {
            m.status.eyeball = waiting;
            panel.render(m);
            CHECK(!hits(panel, PanelAction::Step, key::kGazeDownHoldXDeg).empty());
            CHECK(!hits(panel, PanelAction::Step, key::kGazeOffsetX).empty());
            CHECK(!hits(panel, PanelAction::Step, key::kGazeGainUp).empty());
            checkEyeFitInside(panel);
        }
        m.status.eyeball = "in_use";
        m.status.running = false;
        panel.render(m);
        CHECK(!hits(panel, PanelAction::Step, key::kGazeOffsetX).empty());
        m.status.running = true;
        // With Valve: the gaze page's steppers and the far-down hold there to press
        m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[0]));
        panel.render(m);
        CHECK(!hits(panel, PanelAction::Step, key::kGazeDownHoldXDeg).empty());
        CHECK(!hits(panel, PanelAction::Step, key::kGazeOffsetX).empty());
        png(panel, "details_gaze_valve");
        // The eyelid page with an eye that can't widen by itself: its line under the readings, inside the card
        m.config.root.set(kLidFitKeys[1][2], JsonValue::makeNumber(0.99));
        panel.setFitDetailsPage(1);
        panel.render(m);
        checkEyeFitInside(panel);
        png(panel, "details_lids_widen");
        m.config.root.set(kLidFitKeys[1][2], JsonValue::makeNumber(0.85));
        // "Back": the rows again
        CHECK(press(panel, PanelAction::FitDetails).action == PanelAction::None && !panel.fitDetails());
        panel.render(m);
        layout(panel);
        // A failed fit with its numbers and its record: the box grows under its row (the numbers, with "View record"
        // and "Reset" beside them), the rows and the footer still inside the card
        m.fit.phase = gaze_fit::Phase::Failed;
        m.fit.failure = gaze_fit::Failure::NoMovement;
        m.fit.detail.eye = -1;
        m.fit.detail.movedDeg = 3.2;
        m.fit.detail.neededDeg = 6.0;
        m.records.lastFit = "fit_2026-11-13_14-10-00";
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).size() == 1 && hits(panel, PanelAction::FitReset).size() == 1);
        layout(panel);
        {
            const std::vector<EyePanel::HitArea> reset = hits(panel, PanelAction::FitReset);
            const std::vector<EyePanel::HitArea> start = hits(panel, PanelAction::FitStart);
            const std::vector<EyePanel::HitArea> record = hits(panel, PanelAction::RecordOpen);
            CHECK(reset.size() == 1 && start.size() == 1 && record.size() == 1);
            if (reset.size() == 1 && start.size() == 1 && record.size() == 1) {
                CHECK(record[0].y >= start[0].y + start[0].h && record[0].y == reset[0].y);
                CHECK(record[0].x + record[0].w < reset[0].x && reset[0].x + reset[0].w <= 1140);
                CHECK(hits(panel, PanelAction::MeasureStart)[0].y > record[0].y + record[0].h);
            }
        }
        png(panel, "failed");
        // ..."Center only" failed at its one dot (its numbers are the longest), with each source in the detail panel,
        // measured or not: the texts there never run into the button under them
        {
            const gaze_fit::View movement = m.fit;
            const gaze_measure::SourceErrors before = m.gazeSources;
            m.fit.mode = gaze_fit::Mode::Center;
            m.fit.failure = gaze_fit::Failure::Unsteady;
            m.fit.point = gaze_fit::Point::Center;
            m.fit.detail = gaze_fit::FailureDetail();
            m.fit.detail.tries = 3;
            m.fit.detail.last.samples = 105;
            m.fit.detail.last.received = 113;
            m.fit.detail.last.rateHz = 90.6;
            m.fit.detail.last.spread = 2.8 / gaze_fit::kFullScaleDeg;
            for (const bool measured : {false, true}) {
                m.gazeSources = gaze_measure::SourceErrors();
                if (measured) {
                    m.gazeSources.unixTime = 1797860000;
                    for (int i = 0; i < gaze_measure::kGazeSourceCount; ++i) {
                        m.gazeSources.source[i].measured = true;
                        m.gazeSources.source[i].error = i == pupil ? 1.9 : 3.6 + i;
                    }
                }
                for (const int i : {valve, eyeball, pupil}) {
                    panel.setGazeRow(i);
                    panel.render(m);
                    layout(panel);
                    CHECK(panel.gazeRowShown() == i);
                    png(panel, std::string("failed_center_") + (measured ? "measured_" : "") + std::to_string(i));
                }
            }
            panel.setGazeRow(-1);
            m.gazeSources = before;
            m.fit = movement;
            panel.render(m);
        }
        // ...with "Fine-tune" open: only the row (no record, no "Reset")
        panel.setFitDetails(true);
        panel.render(m);
        CHECK(hits(panel, PanelAction::RecordOpen).empty() && hits(panel, PanelAction::FitReset).empty());
        panel.setFitDetails(false);
        m.fit = gaze_fit::View();
        m.records.lastFit.clear();
        // The "..." menu: Reset, Clear center correction, Fine-tune and the sounds over the footer; nothing else on
        // the tab while it is open
        CHECK(pressArg(panel, PanelAction::FitMenu, 1).action == PanelAction::None && panel.fitMenu());
        panel.render(m);
        CHECK(hits(panel, PanelAction::FitReset).size() == 1 && hits(panel, PanelAction::FitCenterClear).size() == 1);
        CHECK(hits(panel, PanelAction::FitDetails).size() == 1 && hits(panel, PanelAction::SetBool, key::kFitSounds).size() == 1);
        CHECK(hits(panel, PanelAction::FitStart).empty() && hits(panel, PanelAction::GazeSourcePick).empty());
        CHECK(hits(panel, PanelAction::IpdOpen).empty() && hits(panel, PanelAction::SetAutoRecenter).empty());
        CHECK(hits(panel, PanelAction::FitMenu).size() == 1 && hits(panel, PanelAction::FitMenu)[0].hit.arg == 0);
        checkEyeFitInside(panel);
        {
            // "Reset" writes the config only: usable with frameeyeosc not running too
            PanelModel stopped = m;
            stopped.status.running = false;
            panel.render(stopped);
            CHECK(hits(panel, PanelAction::FitReset).size() == 1);
            panel.render(m);
        }
        {
            // (the menu's items one under the other, above the footer, at the right)
            const std::vector<EyePanel::HitArea> reset = hits(panel, PanelAction::FitReset);
            const std::vector<EyePanel::HitArea> sounds = hits(panel, PanelAction::SetBool, key::kFitSounds);
            if (reset.size() == 1 && sounds.size() == 1) {
                CHECK(sounds[0].y > reset[0].y && sounds[0].y + sounds[0].h <= 610 && reset[0].x > 700);
            }
        }
        png(panel, "menu");
        // ...its sound switch keeps it open (it says its state); a press beside it closes it; "Fine-tune" in it opens
        // that and closes it
        {
            const std::vector<EyePanel::HitArea> sounds = hits(panel, PanelAction::SetBool, key::kFitSounds);
            if (sounds.size() == 1) {
                const PanelHit hit = panel.pointerDown(sounds[0].x + sounds[0].w / 2, sounds[0].y + sounds[0].h / 2, 0.0);
                panel.pointerUp();
                CHECK(hit.action == PanelAction::SetBool && panel.fitMenu());
            }
        }
        panel.render(m);
        CHECK(pressArg(panel, PanelAction::FitMenu, 0).action == PanelAction::None && !panel.fitMenu());
        panel.render(m);
        layout(panel);
        pressArg(panel, PanelAction::FitMenu, 1);
        panel.render(m);
        CHECK(press(panel, PanelAction::FitDetails).action == PanelAction::None);
        CHECK(!panel.fitMenu() && panel.fitDetails());
        panel.setFitDetails(false);
        // ...and another tab closes it
        panel.setFitMenu(true);
        panel.render(m);
        pressTab(panel, PanelTab::Basic);
        CHECK(!panel.fitMenu());
        panel.setTab(PanelTab::EyeFit);
        // The re-center switch: its press to the caller with the other value
        panel.render(m);
        {
            const std::vector<EyePanel::HitArea> rewear = hits(panel, PanelAction::SetAutoRecenter);
            CHECK(rewear.size() == 1);
            const int now = static_cast<int>(autoRecenter(m.config));
            if (rewear.size() == 1) CHECK(rewear[0].hit.arg == 1 - now);
            CHECK(press(panel, PanelAction::SetAutoRecenter).action == PanelAction::SetAutoRecenter);
        }
    }
}

/**
 * The Eye fit tab's help page: "? What each button does" opens it in place of the tab's content, "Back" (top left)
 * and another tab go back; its seven boxes fit the card at the largest sizes that fit (each language). With
 * PANEL_TEST_PNG_DIR set, it is drawn to a PNG there.
 */
void testFitHelpPage(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        EyePanel panel(fonts);
        panel.setTab(PanelTab::EyeFit);
        PanelModel m = modelWith(Lids::Valve, false);
        m.language = language;
        panel.render(m);
        CHECK(!panel.fitHelp());
        CHECK(pressArg(panel, PanelAction::FitHelp, 1).action == PanelAction::None);
        CHECK(panel.fitHelp());
        panel.render(m);
        // Only "Back" (and the tabs): none of the tab's own buttons
        const std::vector<EyePanel::HitArea> back = hits(panel, PanelAction::FitHelp);
        CHECK(back.size() == 1 && hits(panel, PanelAction::FitStart).empty() &&
              hits(panel, PanelAction::FitDetails).empty());
        if (back.size() == 1) CHECK(back[0].hit.arg == 0 && back[0].x <= 440 && back[0].y <= 120);
        // Everything inside the card
        CHECK(panel.fitHelpBottom() > 300 && panel.fitHelpBottom() <= 96 + 580 - 14);
        std::printf("fit help page (%s): size step %d, bottom %.0f\n", lang.c_str(), panel.fitHelpSizeStep(),
                    panel.fitHelpBottom());
        if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/fithelp_" + lang + "_2026-11-15_12-50-00.png");
        // (and, for a look, the eyeball source's whole fit at a corner: the tab as at any dot)
        {
            EyePanel running(fonts);
            running.setTab(PanelTab::EyeFit);
            PanelModel r = modelWith(Lids::Valve, false);
            r.language = language;
            r.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[2]));
            r.fit.phase = gaze_fit::Phase::Capturing;
            r.fit.count = gaze_fit::pointCount(gaze_fit::Mode::Full, true);
            r.fit.index = 5;
            r.fit.point = gaze_fit::Point::UpLeft;
            running.render(r);
            CHECK(hits(running, PanelAction::FitStop).size() == 1);
            if (pngDir != nullptr) running.writePng(std::string(pngDir) + "/eyefit_running_corner_" + lang + "_2026-11-16_12-40-00.png");
        }
        // Back: the tab again
        CHECK(pressArg(panel, PanelAction::FitHelp, 0).action == PanelAction::None);
        CHECK(!panel.fitHelp());
        panel.render(m);
        CHECK(hits(panel, PanelAction::FitStart).size() == 1);
        // Another tab closes it too
        panel.setFitHelp(true);
        panel.render(m);
        CHECK(pressArg(panel, PanelAction::Tab, static_cast<int>(PanelTab::Gaze)).action == PanelAction::None);
        CHECK(!panel.fitHelp());
    }
}

/**
 * "Clear center correction" in the Eye fit tab's "..." menu: pressable only while the gaze has a zero point that isn't
 * locked; the press goes to the caller (which writes it) and closes the menu; the fit box's "cleared" from
 * noteCenterCleared until a fit, a re-center or "Reset" is pressed. In both languages, with "Fine-tune" closed and open
 * on either page.
 */
void testCenterClear(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        PanelModel m = modelWith(Lids::Both, true);
        m.language = language;
        m.config.root.set(key::kGazeOffsetX, JsonValue::makeNumber(0.04));
        m.config.root.set(key::kGazeOffsetY, JsonValue::makeNumber(-0.02));
        m.config.root.set(key::kGazeGainUp, JsonValue::makeNumber(0.9));
        EyePanel panel(fonts);
        panel.setTab(PanelTab::EyeFit);
        // (the menu opened, as last drawn)
        const auto openMenu = [&](const PanelModel& model) {
            panel.setFitMenu(true);
            panel.render(model);
        };
        for (const int details : {-1, 0, 1}) {
            panel.setFitDetails(details >= 0);
            panel.setFitDetailsPage(std::max(0, details));
            panel.render(m);
            // Closed: in the menu only
            CHECK(hits(panel, PanelAction::FitCenterClear).empty() && hits(panel, PanelAction::FitCenter).size() == 1);
            openMenu(m);
            const std::vector<EyePanel::HitArea> clear = hits(panel, PanelAction::FitCenterClear);
            CHECK(clear.size() == 1 && hits(panel, PanelAction::FitCenter).empty());
            if (clear.size() == 1) CHECK(clear[0].h >= 40 && clear[0].x + clear[0].w <= 1178);
            checkEyeFitInside(panel);
            panel.setFitMenu(false);
        }
        panel.setFitDetails(false);
        // Pressed: to the caller, the menu closed
        openMenu(m);
        CHECK(press(panel, PanelAction::FitCenterClear).action == PanelAction::FitCenterClear);
        CHECK(!panel.centerCleared() && !panel.fitMenu());
        // ...which writes it and tells the panel; then nothing left to clear: grey
        m.config.root.set(key::kGazeOffsetX, JsonValue::makeNumber(0.0));
        m.config.root.set(key::kGazeOffsetY, JsonValue::makeNumber(0.0));
        panel.noteCenterCleared();
        openMenu(m);
        CHECK(panel.centerCleared() && hits(panel, PanelAction::FitCenterClear).empty());
        CHECK(hits(panel, PanelAction::FitReset).size() == 1);
        panel.setFitMenu(false);
        panel.render(m);
        // A re-center pressed: the box's "cleared" goes
        press(panel, PanelAction::FitCenter);
        CHECK(!panel.centerCleared());
        // ...as with "Reset"
        panel.noteCenterCleared();
        openMenu(m);
        press(panel, PanelAction::FitReset);
        CHECK(!panel.centerCleared() && !panel.fitMenu());
        // ...and a fit running (also one started from outside the panel; the menu closed with it)
        panel.noteCenterCleared();
        panel.setFitMenu(true);
        PanelModel fitting = m;
        fitting.fit.phase = gaze_fit::Phase::Settling;
        panel.render(fitting);
        CHECK(!panel.centerCleared() && hits(panel, PanelAction::FitCenterClear).empty() && !panel.fitMenu());
        // One axis only: still pressable
        m.config.root.set(key::kGazeOffsetY, JsonValue::makeNumber(0.03));
        openMenu(m);
        CHECK(hits(panel, PanelAction::FitCenterClear).size() == 1);
        // Locked on frameeyeosc's command line: grey
        PanelModel locked = m;
        locked.status.locked = {key::kGazeOffsetY};
        locked.status.effective.type = JsonValue::Type::Object;
        locked.status.effective.set(key::kGazeOffsetY, JsonValue::makeNumber(0.03));
        openMenu(locked);
        CHECK(hits(panel, PanelAction::FitCenterClear).empty());
        panel.setFitMenu(false);
    }
}

/**
 * The eye fit's target: the dot never shows the seconds (fit, re-centering and the gaze error check alike; a digit under
 * it pulled the eyes down), so the same ring with other seconds is the same picture and isn't drawn again; the eyes-shut
 * step keeps its big countdown. With PANEL_TEST_PNG_DIR set, the dot to a PNG there.
 * @param fonts the fonts
 */
void testTargetDot(const FontSet& fonts) {
    using gaze_fit::TargetStyle;
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    std::vector<uint8_t> none;
    std::vector<uint8_t> two;
    renderTarget(fonts, TargetStyle::Dot, "", 0, 0.6, none);
    renderTarget(fonts, TargetStyle::Dot, "", 2, 0.6, two,
                 pngDir != nullptr ? std::string(pngDir) + "/target_dot_2026-12-13_22-10-00.png" : "");
    CHECK(none.size() == static_cast<size_t>(kTargetImageSize) * kTargetImageSize * 4 && none == two);
    TargetPainter painter;
    CHECK(painter.paint(fonts, TargetStyle::Dot, "", 2, 0.6));
    CHECK(!painter.paint(fonts, TargetStyle::Dot, "", 1, 0.6));
    CHECK(painter.rgba() == none);
    // The eyes-shut step: the countdown is drawn
    const UiText& t = uiText(Language::En);
    std::vector<uint8_t> closeNone;
    std::vector<uint8_t> closeThree;
    renderTarget(fonts, TargetStyle::CloseEyes, t.targetClose, 0, 1.0, closeNone);
    renderTarget(fonts, TargetStyle::CloseEyes, t.targetClose, 3, 1.0, closeThree);
    CHECK(closeNone != closeThree);
}

/**
 * The step count under the target ("3/10"): drawn below the ring only (the dot and the ring as without it, nothing
 * changed within the ring's outer edge), so the dot's middle stays the only thing near it; a new count draws again,
 * none (or 0 of anything) is the picture without one. With PANEL_TEST_PNG_DIR set, the dot with "3/10" and "15/15" and
 * the eyes-shut step with "10/10" to PNGs there.
 * @param fonts the fonts
 */
void testTargetCount(const FontSet& fonts) {
    using gaze_fit::TargetStyle;
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    const auto png = [&](const char* name) { return pngDir != nullptr ? std::string(pngDir) + "/" + name : ""; };
    std::vector<uint8_t> plain;
    std::vector<uint8_t> three;
    std::vector<uint8_t> fifteen;
    std::vector<uint8_t> zeroOf;
    renderTarget(fonts, TargetStyle::Dot, "", 0, 0.6, plain);
    renderTarget(fonts, TargetStyle::Dot, "", 0, 0.6, three, png("target_count_3of10_2026-12-16_09-05-25.png"), {3, 10});
    renderTarget(fonts, TargetStyle::Dot, "", 0, 0.9, fifteen, png("target_count_15of15_2026-12-16_09-05-25.png"),
                 {15, 15});
    renderTarget(fonts, TargetStyle::Dot, "", 0, 0.6, zeroOf, "", {3, 0});
    CHECK(three != plain && zeroOf == plain);
    // Every changed pixel is below the ring (outside its outer edge), within the dark disc
    const int size = kTargetImageSize;
    const double c = size / 2.0;
    const double ringOuter = size * (0.36 + 0.045 / 2);
    bool belowRingOnly = true;
    int changed = 0;
    for (int y = 0; y < size; ++y) {
        for (int x = 0; x < size; ++x) {
            const size_t at = (static_cast<size_t>(y) * size + x) * 4;
            if (std::equal(plain.begin() + at, plain.begin() + at + 4, three.begin() + at)) continue;
            ++changed;
            const double r = std::hypot(x + 0.5 - c, y + 0.5 - c);
            if (y + 0.5 <= c || r <= ringOuter + 1.0 || r >= size * 0.48 + 1.0) belowRingOnly = false;
        }
    }
    CHECK(changed > 50 && belowRingOnly);
    // The painter draws again for a new count, not for the same one
    TargetPainter painter;
    CHECK(painter.paint(fonts, TargetStyle::Dot, "", 0, 0.6, {3, 10}));
    CHECK(painter.rgba() == three);
    CHECK(!painter.paint(fonts, TargetStyle::Dot, "", 0, 0.6, {3, 10}));
    CHECK(painter.paint(fonts, TargetStyle::Dot, "", 0, 0.6, {4, 10}));
    CHECK(painter.paint(fonts, TargetStyle::Dot, "", 0, 0.6));
    CHECK(painter.rgba() == plain);
    // The eyes-shut step's 3, 2, 1 with the last step's count under it
    const UiText& t = uiText(Language::En);
    std::vector<uint8_t> closeCount;
    std::vector<uint8_t> closePlain;
    renderTarget(fonts, TargetStyle::CloseEyes, t.targetClose, 3, 1.0, closePlain);
    renderTarget(fonts, TargetStyle::CloseEyes, t.targetClose, 3, 1.0, closeCount,
                 png("target_count_close_10of10_2026-12-16_09-05-25.png"), {10, 10});
    CHECK(closeCount != closePlain);
    const UiText& ja = uiText(Language::Ja);
    renderTarget(fonts, TargetStyle::CloseEyes, ja.targetClose, 2, 0.5, closeCount,
                 png("target_count_close_ja_6of6_2026-12-16_09-05-25.png"), {6, 6});
}

/** frameeyeosc's reasons, translated where known, as they are where not. */
void testExtraReasons() {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    CHECK(extraReasonText(ja, "public address") == ja.reasonPublicAddress);
    CHECK(extraReasonText(en, "same as main") == en.reasonSameAsMain);
    CHECK(extraReasonText(en, "same as the pupils") == en.reasonSameAsPupils);
    CHECK(extraReasonText(en, "duplicate") == en.reasonDuplicate);
    CHECK(extraReasonText(ja, "broadcast refused") == ja.reasonBroadcast);
    CHECK(extraReasonText(ja, "multicast refused") == ja.reasonMulticast);
    CHECK(extraReasonText(ja, "not an address to send to") == ja.reasonNotAddress);
    CHECK(extraReasonText(ja, "no Steam Link") == ja.reasonNoSteamLink);
    CHECK(extraReasonText(en, "could not resolve: Name or service not known") ==
          "can't find it: Name or service not known");
    CHECK(extraReasonText(ja, "sending failed: Network is unreachable (os error 101)") ==
          "送れない: Network is unreachable (os error 101)");
    CHECK(extraReasonText(en, "can't send yet: No route to host") == "can't send yet: No route to host");
    CHECK(extraReasonText(ja, "unknown key \"pupils\" (written by a newer frameeyeosc?)") == ja.reasonNewerEntry);
    CHECK(extraReasonText(en, "only 3 extra outputs are used") == en.reasonOverLimit);
    // Unknown: as it is
    CHECK(extraReasonText(ja, "port must be between 1 and 65535") == "port must be between 1 and 65535");
}

/**
 * The left column's rows under more destinations (statusLayout): in order and apart, ending above the bottom row, for
 * 0 to 4 destination lines with or without the slow-tracker line, per-eye gaze and the eye cameras' setup; where they
 * always were without destination lines. Then drawn: LiveLink with its pupils and three other apps, the eye tracker
 * slow, both gaze layouts, in both languages: the eyelid bars never reach the line above the gaze.
 */
void testStatusLayout(const FontSet& fonts) {
    for (int more = 0; more <= 4; ++more) {
        for (const bool slow : {false, true}) {
            for (const bool perEye : {false, true}) {
                for (const bool setup : {false, true}) {
                    const StatusLayout l = statusLayout(more, slow, perEye, setup);
                    // The destination lines end above the rates; the slow line between the rate and the line under it
                    if (more > 0) CHECK(180 + 21 + 1 + (more - 1) * 21 + 5 <= 228 + l.shift - 15);
                    if (slow) CHECK(250 + l.shift + 5 <= 269 + l.shift - 11 && 269 + l.shift + 4 <= 262.5 + l.dy);
                    // The eyelid rows: under their title, apart, and the line above the gaze 8 px under the second
                    CHECK(l.eyeTop[0] >= 282 + l.dy + 10);
                    CHECK(l.eyeTop[1] >= l.eyeTop[0] + 36 + 4);
                    CHECK(l.eyeTop[1] + 36 + 8 <= l.divider);
                    // The gaze: the box(es) and the lowest text above the bottom row
                    CHECK(l.box >= 48 && l.lowest + 4 <= l.limit);
                    CHECK((perEye ? 464 : 444) + l.g + l.box + 10 <= l.limit);
                    if (more == 0) {
                        CHECK(l.shift == 0 && l.divider == 402.5 && l.g == 0);
                        CHECK(l.box == (perEye ? (setup ? 100 : 132) : (setup ? 132 : 164)));
                    }
                }
            }
        }
    }
    // Drawn: no pixel of an eyelid bar (the accent) from the second eye's bars down to just under the line
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool perEye : {false, true}) {
            PanelModel m = extrasModel(language, kThreeExtras);
            liveThree(m, true);
            EyeStatus& s = m.status;
            s.output = kOutputLivelink;
            m.config.root.set(key::kOutput, JsonValue::makeString(kOutputLivelink));
            s.target = "192.168.0.60:11111";
            s.pupilTarget = "192.168.0.60:9000";
            s.pupilNet = "lan";
            s.tracking = s.hasRaw = s.hasSent = true;
            s.opennessScaled = {{0.84, 0.77}};
            s.lids = {{1.0, 1.0}};
            s.trackerRate = 15.0;
            s.missedRate = 0.0;
            s.maxProcessingMs = 1.4;
            if (perEye) m.config.root.set(key::kIndependentEyes, JsonValue::makeBool(true));
            CHECK(trackerRateCause(s) != TrackerRateCause::None);
            EyePanel panel(fonts);
            panel.render(m);
            CHECK(allInsideAndTall(panel));
            const StatusLayout l = statusLayout(4, true, perEye, false);
            CHECK(l.shift == 60);
            const std::vector<uint8_t>& rgba = panel.toRgba();
            const auto accent = [&](int x, int y) {
                const uint8_t* px = &rgba[(static_cast<size_t>(y) * panel.width() + x) * 4];
                return std::abs(px[0] - 0xe2) < 16 && std::abs(px[1] - 0x7d) < 16 && std::abs(px[2] - 0xfd) < 16;
            };
            int bar = 0;
            int below = 0;
            for (int x = 80; x < 310; ++x) {
                // (the second eye's sent bar: full, so its row has the accent)
                bar += accent(x, static_cast<int>(l.eyeTop[1]) + 28) ? 1 : 0;
                for (int y = static_cast<int>(l.eyeTop[1]) + 38; y <= static_cast<int>(l.divider) + 3; ++y) {
                    below += accent(x, y) ? 1 : 0;
                }
            }
            CHECK(bar > 200 && below == 0);
            // The preview button still at the bottom, inside the column
            const std::vector<EyePanel::HitArea> preview = hits(panel, PanelAction::PreviewOpen);
            CHECK(preview.size() == 1 && preview[0].y >= l.lowest && preview[0].y + preview[0].h <= 676);
        }
    }
}

/**
 * A row's own "Delete" in the list: next to "Change" in every row, greyed with it while locked; pressed, that row asks
 * in its place ("Cancel", a red "Delete"); one row at a time, and another row's button, a tab, the other sub-page, a
 * lock or the entry changing closes it; "Delete" hands the caller that row and how it was, which removeEntry takes
 * out (and refuses once it changed). Every button of the asking list pressed in turn. Both languages.
 */
void testExtrasRowDelete(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        PanelModel m = extrasModel(language, kThreeExtras);
        liveThree(m, true);
        EyePanel panel(fonts);
        panel.setTab(PanelTab::Output);
        panel.setOutputPage(OutputPage::Apps);
        panel.render(m);
        std::vector<EyePanel::HitArea> deletes = hits(panel, PanelAction::ExtraRowDelete);
        const std::vector<EyePanel::HitArea> edits = hits(panel, PanelAction::ExtraEdit);
        CHECK(deletes.size() == 3 && edits.size() == 3);
        for (size_t i = 0; i < deletes.size() && i < edits.size(); ++i) {
            CHECK(deletes[i].hit.arg == static_cast<int>(i) && deletes[i].y == edits[i].y);
            CHECK(deletes[i].x + deletes[i].w <= edits[i].x && deletes[i].w >= 40 && deletes[i].h >= 40);
        }
        CHECK(allInsideAndTall(panel) && cardButtonsApart(panel) && panel.extrasRowDelete() == -1);
        // The second asks: its own two buttons in its place, the other rows as they were
        CHECK(pressArg(panel, PanelAction::ExtraRowDelete, 1).action == PanelAction::None);
        CHECK(panel.extrasRowDelete() == 1 && panel.extrasRowDeleteOriginal() == extras::rawEntry(m.config.root, 1));
        panel.render(m);
        const std::vector<EyePanel::HitArea> yes = hits(panel, PanelAction::ExtraRowDeleteConfirm);
        const std::vector<EyePanel::HitArea> no = hits(panel, PanelAction::ExtraRowDeleteCancel);
        CHECK(yes.size() == 1 && no.size() == 1 && yes[0].hit.arg == 1 && no[0].hit.arg == 1);
        CHECK(hits(panel, PanelAction::ExtraRowDelete).size() == 2 && hits(panel, PanelAction::ExtraEdit).size() == 2);
        CHECK(hits(panel, PanelAction::ExtraSend).size() == 4 && allInsideAndTall(panel) && cardButtonsApart(panel));
        if (yes.size() == 1 && no.size() == 1) CHECK(no[0].x + no[0].w <= yes[0].x && yes[0].y == deletes[1].y);
        // Cancel
        CHECK(press(panel, PanelAction::ExtraRowDeleteCancel).action == PanelAction::None);
        CHECK(panel.extrasRowDelete() == -1);
        // One at a time: another row's "Delete" moves the question there
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 0);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 2);
        CHECK(panel.extrasRowDelete() == 2);
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraRowDeleteConfirm).size() == 1);
        // ...and any other button closes it: another row's Send / Stop, its Change (the flow), lan_only
        pressArg(panel, PanelAction::ExtraSend, 1);
        CHECK(panel.extrasRowDelete() == -1);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 2);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraEdit, 0);
        CHECK(panel.extrasRowDelete() == -1 && panel.extrasStep() == ExtrasStep::Format);
        panel.closeExtrasFlow();
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 2);
        panel.render(m);
        pressArg(panel, PanelAction::SetBool, 0);
        CHECK(panel.extrasRowDelete() == -1);
        // ...a tab, the other sub-page
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 1);
        panel.render(m);
        pressTab(panel, PanelTab::Gaze);
        CHECK(panel.extrasRowDelete() == -1);
        panel.render(m);
        pressTab(panel, PanelTab::Output);
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 1);
        panel.render(m);
        pressArg(panel, PanelAction::OutputPage, static_cast<int>(OutputPage::Main));
        CHECK(panel.extrasRowDelete() == -1);
        panel.setOutputPage(OutputPage::Apps);
        // ...a lock (and while locked: no Delete to press)
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 1);
        PanelModel locked = m;
        locked.status.locked = {key::kExtraOutputs};
        locked.status.effective = locked.config.root;
        panel.render(locked);
        CHECK(panel.extrasRowDelete() == -1 && hits(panel, PanelAction::ExtraRowDelete).empty());
        CHECK(hits(panel, PanelAction::ExtraRowDeleteConfirm).empty() && hits(panel, PanelAction::ExtraEdit).empty());
        // ...the entry changing under it (by hand, another write)
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 0);
        PanelModel changed = m;
        std::string error;
        CHECK(extras::setEnabled(changed.config.root, 0, false, error));
        panel.render(changed);
        CHECK(panel.extrasRowDelete() == -1);
        // Delete: the caller gets that row and how it was; taken out, the others as they were
        panel.render(m);
        pressArg(panel, PanelAction::ExtraRowDelete, 1);
        panel.render(m);
        const PanelHit got = press(panel, PanelAction::ExtraRowDeleteConfirm);
        CHECK(got.action == PanelAction::ExtraRowDeleteConfirm && got.arg == 1);
        const std::string first = extras::rawEntry(m.config.root, 0);
        const std::string third = extras::rawEntry(m.config.root, 2);
        // (changed meanwhile: refused, nothing written)
        PanelModel stale = m;
        CHECK(extras::setEnabled(stale.config.root, 1, false, error));
        const std::string staleText = writeJson(stale.config.root);
        CHECK(!extras::removeEntry(stale.config.root, got.arg, panel.extrasRowDeleteOriginal(), error));
        CHECK(writeJson(stale.config.root) == staleText);
        CHECK(extras::removeEntry(m.config.root, got.arg, panel.extrasRowDeleteOriginal(), error));
        CHECK(extras::rawEntry(m.config.root, 0) == first && extras::rawEntry(m.config.root, 1) == third);
        panel.closeExtrasFlow();
        panel.render(m);
        CHECK(hits(panel, PanelAction::ExtraRowDelete).size() == 2 && hits(panel, PanelAction::ExtraAdd).size() == 1);
        // A Delete pressed with no row asking does nothing
        CHECK(panel.pointerDown(0, 0, 0.0).action == PanelAction::None);

        // The sweep: each button of the list with a row asking, pressed on a panel in that state
        PanelModel three = extrasModel(language, kThreeExtras);
        liveThree(three, true);
        const auto setUp = [&](EyePanel& p) {
            p.setTab(PanelTab::Output);
            p.setOutputPage(OutputPage::Apps);
            p.render(three);
            p.openExtrasRowDelete(1);
            p.render(three);
        };
        EyePanel shown(fonts);
        setUp(shown);
        std::vector<EyePanel::HitArea> own;
        for (const EyePanel::HitArea& area : shown.hitAreas()) {
            if (area.x > 400 && area.y > 100) own.push_back(area);
        }
        CHECK(own.size() >= 4 + 2 + 2 + 2 + 2);
        for (const EyePanel::HitArea& area : own) {
            EyePanel p(fonts);
            setUp(p);
            const PanelHit hit = p.pointerDown(area.x + area.w / 2, area.y + area.h / 2, 0.0);
            CHECK(hit.action == PanelAction::None || hit == area.hit);
            const PanelAction a = area.hit.action;
            if (a == PanelAction::ExtraRowDeleteConfirm) CHECK(hit == area.hit && p.extrasRowDelete() == 1);
            else if (a == PanelAction::ExtraRowDelete) CHECK(p.extrasRowDelete() == area.hit.arg);
            else CHECK(p.extrasRowDelete() == -1);
        }
    }
}

/** The change's last button says when saving starts a stopped entry again; pressing it hands Save to the caller. */
void testExtrasSaveLabel(const FontSet& fonts) {
    const UiText& ja = uiText(Language::Ja);
    const UiText& en = uiText(Language::En);
    PanelModel m = extrasModel(Language::Ja, R"j([{"format": "feo1", "host": "main", "port": 11113},
        {"enabled": false, "format": "osc", "host": "127.0.0.1", "port": 9015}])j");
    const extras::List list = extrasList(m);
    CHECK(std::string(extrasSaveLabel(ja, extras::newDraft(2), list)) == "追加して送る");
    const extras::Draft running = extras::draftOf(list.entries[0], extras::rawEntry(m.config.root, 0));
    const extras::Draft stopped = extras::draftOf(list.entries[1], extras::rawEntry(m.config.root, 1));
    CHECK(std::string(extrasSaveLabel(ja, running, list)) == "変更を保存");
    CHECK(std::string(extrasSaveLabel(ja, stopped, list)) == "保存して送る");
    CHECK(std::string(extrasSaveLabel(en, running, list)) == "Save changes");
    CHECK(std::string(extrasSaveLabel(en, stopped, list)) == "Save and send");
    // Saved: it sends again
    EyePanel panel(fonts);
    panel.setTab(PanelTab::Output);
    panel.setOutputPage(OutputPage::Apps);
    panel.render(m);
    pressArg(panel, PanelAction::ExtraEdit, 1);
    panel.openExtrasFlow(ExtrasStep::Port, panel.extrasDraft());
    panel.render(m);
    CHECK(press(panel, PanelAction::ExtraSave).action == PanelAction::ExtraSave);
    std::string error;
    CHECK(extras::applyDraft(m.config.root, panel.extrasDraft(), error));
    CHECK(extrasList(m).entries[1].enabled);
}

/**
 * SteamVR's eye camera speed: the left column's "Set 90" only for a slow eye tracker with the setting below 90 (not for
 * frameeyeosc's own slowness, at 90, or without the setting), on the reason's line between the rate and the line
 * before the eyelids, with no destination lines and with four; pressing it hands it to the caller; the confirmation
 * and "not taken" in its place, not pressable. "Having trouble"'s two choices only with the setting, inside the card
 * and apart, the page still fitting. Both languages.
 */
void testEyeRate(const FontSet& fonts) {
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool many : {false, true}) {
            PanelModel m = extrasModel(language, many ? kThreeExtras : "[]");
            if (many) {
                liveThree(m, true);
                m.status.pupilTarget = "192.168.0.60:9000";
                m.status.pupilNet = "lan";
            }
            EyeStatus& s = m.status;
            s.tracking = s.hasRaw = s.hasSent = true;
            s.trackerRate = 15.0;
            s.missedRate = 0.0;
            s.maxProcessingMs = 1.4;
            s.droppedRate = 0.0;
            m.eyeRate.setting.exists = true;
            m.eyeRate.setting.min = 15;
            eye_rate::update(m.eyeRate, s, 0.0);
            CHECK(m.eyeRate.line == eye_rate::Line::Offer);
            EyePanel panel(fonts);
            panel.render(m);
            const StatusLayout l = statusLayout(many ? 4 : 0, true, false, false);
            const std::vector<EyePanel::HitArea> offer = hits(panel, PanelAction::EyeRateSet);
            CHECK(offer.size() == 1);
            if (offer.size() == 1) {
                const EyePanel::HitArea& a = offer[0];
                CHECK(a.x >= 44 && a.x + a.w <= 376);
                CHECK(a.y >= 228 + l.shift + 4 && a.y + a.h <= 262.5 + l.dy);
            }
            CHECK(press(panel, PanelAction::EyeRateSet).action == PanelAction::EyeRateSet);
            // frameeyeosc itself slow: today's line, nothing to press
            s.trackerRate = 46.0;
            s.missedRate = 44.0;
            eye_rate::update(m.eyeRate, s, 0.0);
            panel.render(m);
            CHECK(hits(panel, PanelAction::EyeRateSet).empty());
            // At 90, or a SteamVR without it: nothing either
            s.trackerRate = 15.0;
            s.missedRate = 0.0;
            for (const bool exists : {true, false}) {
                m.eyeRate.setting.exists = exists;
                m.eyeRate.setting.min = exists ? 90 : NAN;
                eye_rate::update(m.eyeRate, s, 0.0);
                panel.render(m);
                CHECK(hits(panel, PanelAction::EyeRateSet).empty());
            }
            // The confirmation, then "not taken": not pressable; then the offer again
            m.eyeRate.setting.exists = true;
            m.eyeRate.setting.min = 15;
            eye_rate::pressed(m.eyeRate, true, 10.0);
            eye_rate::update(m.eyeRate, s, 10.0);
            panel.render(m);
            CHECK(m.eyeRate.line == eye_rate::Line::Done && hits(panel, PanelAction::EyeRateSet).empty());
            eye_rate::update(m.eyeRate, s, 10.0 + eye_rate::kCheckSec);
            panel.render(m);
            CHECK(m.eyeRate.line == eye_rate::Line::Refused && hits(panel, PanelAction::EyeRateSet).empty());
            eye_rate::update(m.eyeRate, s, 10.0 + eye_rate::kCheckSec + eye_rate::kRefusedSec);
            panel.render(m);
            CHECK(hits(panel, PanelAction::EyeRateSet).size() == 1);
        }
        // "Having trouble": the two choices with the setting, in the card and apart, the page fitting
        for (const bool exists : {true, false}) {
            PanelModel m = modelWith(Lids::Both, false);
            m.language = language;
            m.records.list = records(10);
            m.status.tracking = true;
            m.status.trackerRate = 15;
            m.eyeRate.setting.exists = exists;
            m.eyeRate.setting.min = exists ? 15 : NAN;
            EyePanel panel(fonts);
            panel.setTab(PanelTab::Advanced);
            panel.setAdvPage(AdvPage::Trouble);
            panel.render(m);
            const std::vector<EyePanel::HitArea> choices = hits(panel, PanelAction::EyeRateChoose);
            if (exists) {
                CHECK(choices.size() == 2 && choices[0].hit.arg == static_cast<int>(eye_rate::Choice::Full) &&
                      choices[1].hit.arg == static_cast<int>(eye_rate::Choice::SteamVr));
            } else {
                CHECK(choices.empty());
            }
            // (the records' own "View" buttons are smaller, so only these two are checked against everything else)
            for (const EyePanel::HitArea& a : choices) {
                CHECK(a.x >= 438 - 0.5 && a.x + a.w <= 1154 + 0.5 && a.y >= 174 && a.y + a.h <= 664 && a.h >= 40);
                for (const EyePanel::HitArea& b : panel.hitAreas()) {
                    if (b.hit != a.hit) CHECK(!overlaps(a, b));
                }
            }
            // (with the setting the page scrolls a little to its last row, "Ask when changing output")
            CHECK(panel.wantsScroll() == exists);
            CHECK(pressArg(panel, PanelAction::EyeRateChoose, static_cast<int>(eye_rate::Choice::SteamVr)).action ==
                  (exists ? PanelAction::EyeRateChoose : PanelAction::None));
        }
    }
}

/**
 * The "what's new" intros (intro.h): none opens until setIntrosSeen is called (the tests, --dump-png); then the eyeball
 * gaze's opens the first time the Eye fit tab shows, not on another tab, not over another prompt nor a running fit, and
 * only its buttons can be pressed; "Got it" closes it and it is seen; once seen it never opens again; "Try it" closes it
 * seen too, on the Eye fit tab with the gaze source row outlined until kRowFlashSec has passed. Every intro's text fits
 * its card in both languages, its id is unique and its version not newer than this one. With PANEL_TEST_PNG_DIR set, the
 * intro and the outlined row are drawn to PNGs there too.
 */
void testIntros(const FontSet& fonts) {
    const char* pngDir = std::getenv("PANEL_TEST_PNG_DIR");
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 400, 80);
    cairo_t* cr = cairo_create(surface);
    const Pen pen {cr, &fonts};
    // The table: unique ids, versions this one has, texts that fit (the card: 820 wide, 40 each side; a paragraph after
    // its dot, 18 more)
    std::vector<std::string> ids;
    const auto numbers = [](const std::string& version) {
        int major = 0, minor = 0, patch = 0;
        std::sscanf(version.c_str(), "%d.%d.%d", &major, &minor, &patch);
        return std::vector<int> {major, minor, patch};
    };
    for (const intro::Intro& entry : intro::all()) {
        CHECK(std::find(ids.begin(), ids.end(), entry.id) == ids.end());
        ids.emplace_back(entry.id);
        CHECK(numbers(entry.since) <= numbers(FRAMEEYEOSC_VERSION));
        CHECK(intro::find(entry.id) == &entry);
        for (const Language language : {Language::Ja, Language::En}) {
            CHECK(wrapText(pen, intro::title(entry, language), 24, true, 740, 20).size() <= 2);
            const std::string body = intro::body(entry, language);
            size_t start = 0;
            int paragraphs = 0;
            while (start <= body.size()) {
                const size_t end = std::min(body.find('\n', start), body.size());
                const std::string paragraph = body.substr(start, end - start);
                if (!paragraph.empty()) {
                    ++paragraphs;
                    CHECK(wrapText(pen, paragraph, 17, false, 722, 20).size() <= 4);
                }
                start = end + 1;
            }
            CHECK(paragraphs >= 1 && paragraphs <= 5);
        }
    }
    CHECK(intro::allIds() == ids);
    CHECK(intro::find("no_such_intro") == nullptr);
    // A fresh install only with nothing of frameeyeosc's yet
    CHECK(intro::freshInstall(false, false, false));
    CHECK(!intro::freshInstall(true, false, false) && !intro::freshInstall(false, true, false) &&
          !intro::freshInstall(false, false, true));
    cairo_destroy(cr);
    cairo_surface_destroy(surface);

    for (const Language language : {Language::Ja, Language::En}) {
        const std::string lang = language == Language::Ja ? "ja" : "en";
        const auto png = [&](const EyePanel& panel, const std::string& name) {
            if (pngDir != nullptr) panel.writePng(std::string(pngDir) + "/intro_" + name + "_" + lang + "_2026-11-25_20-00-00.png");
        };
        PanelModel m = modelWith(Lids::Both);
        m.language = language;
        // Not until the seen ones are set
        {
            EyePanel panel(fonts);
            panel.setTab(PanelTab::EyeFit);
            panel.render(m);
            CHECK(panel.introOpen() == nullptr && !panel.promptOpen());
        }
        EyePanel panel(fonts);
        panel.setIntrosSeen({});
        panel.setTab(PanelTab::Basic);
        panel.render(m);
        CHECK(panel.introOpen() == nullptr);
        // The Eye fit tab: it opens over it, only its buttons usable, inside the panel
        pressTab(panel, PanelTab::EyeFit);
        panel.render(m);
        CHECK(panel.introOpen() != nullptr && std::string(panel.introOpen()->id) == "eyeball_gaze");
        CHECK(panel.promptOpen());
        CHECK(hits(panel, PanelAction::IntroClose).size() == 1 && hits(panel, PanelAction::IntroTry).size() == 1);
        CHECK(panel.hitAreas().size() == 2);
        for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y > 40 && area.y + area.h < 660);
        png(panel, "eyeball");
        // "Got it": closed and seen; the tab's rows usable again
        CHECK(press(panel, PanelAction::IntroClose).action == PanelAction::IntroClose);
        CHECK(panel.introOpen() == nullptr && panel.introsSeen() == std::vector<std::string> {"eyeball_gaze"});
        panel.render(m);
        CHECK(hits(panel, PanelAction::GazeSourcePick).size() == 3 && panel.rowFlash() == intro::Row::None);
        // Never again
        pressTab(panel, PanelTab::Basic);
        panel.render(m);
        pressTab(panel, PanelTab::EyeFit);
        panel.render(m);
        CHECK(panel.introOpen() == nullptr);
        // Seen before (panel.json): never opens
        EyePanel seen(fonts);
        seen.setIntrosSeen(intro::allIds());
        seen.setTab(PanelTab::EyeFit);
        seen.render(m);
        CHECK(seen.introOpen() == nullptr);
        // "Try it": closed and seen, on the Eye fit tab (its help page closed) with the gaze source row outlined for a
        // while
        EyePanel trying(fonts);
        trying.setIntrosSeen({"some_older_one"});
        trying.setTab(PanelTab::EyeFit);
        trying.setFitHelp(true);
        trying.render(m);
        CHECK(trying.introOpen() != nullptr);
        const std::vector<EyePanel::HitArea> tryIt = hits(trying, PanelAction::IntroTry);
        CHECK(tryIt.size() == 1);
        if (!tryIt.empty()) {
            const PanelHit hit = trying.pointerDown(tryIt[0].x + tryIt[0].w / 2, tryIt[0].y + tryIt[0].h / 2, 100.0);
            trying.pointerUp();
            CHECK(hit.action == PanelAction::IntroTry);
        }
        CHECK(trying.introOpen() == nullptr && trying.tab() == PanelTab::EyeFit && !trying.fitHelp());
        CHECK((trying.introsSeen() == std::vector<std::string> {"some_older_one", "eyeball_gaze"}));
        CHECK(trying.rowFlash() == intro::Row::GazeSource);
        trying.render(m);
        CHECK(hits(trying, PanelAction::GazeSourcePick).size() == 3);
        png(trying, "try");
        CHECK(!trying.tick(100.0 + EyePanel::kRowFlashSec - 0.1) && trying.rowFlash() == intro::Row::GazeSource);
        CHECK(trying.tick(100.0 + EyePanel::kRowFlashSec + 0.1) && trying.rowFlash() == intro::Row::None);
        // Not over another prompt: after it
        EyePanel prompted(fonts);
        prompted.setIntrosSeen({});
        CHECK(prompted.askUserCalib());
        prompted.setTab(PanelTab::EyeFit);
        prompted.render(m);
        CHECK(prompted.introOpen() == nullptr && prompted.userCalibPromptOpen());
        CHECK(press(prompted, PanelAction::UserCalibLater).action == PanelAction::None);
        prompted.render(m);
        CHECK(prompted.introOpen() != nullptr);
        // Not while a fit runs on the tab: after it
        PanelModel fitting = m;
        fitting.fit.phase = gaze_fit::Phase::Capturing;
        EyePanel busy(fonts);
        busy.setIntrosSeen({});
        busy.setTab(PanelTab::EyeFit);
        busy.render(fitting);
        CHECK(busy.introOpen() == nullptr);
        busy.render(m);
        CHECK(busy.introOpen() != nullptr);
        // ...and a fit starting by itself while it is open (the re-center when the headset goes on) puts it away, not
        // seen, with the fit's "Stop" usable; it comes back after the fit
        busy.render(fitting);
        CHECK(busy.introOpen() == nullptr && busy.introsSeen().empty());
        CHECK(hits(busy, PanelAction::FitStop).size() == 1);
        busy.render(m);
        CHECK(busy.introOpen() != nullptr);
        // --intro (screenshots): opened whatever was seen, on its tab
        EyePanel shown(fonts);
        CHECK(!shown.showIntro("no_such_intro") && shown.introOpen() == nullptr);
        CHECK(shown.showIntro("eyeball_gaze") && shown.tab() == PanelTab::EyeFit);
        shown.render(m);
        CHECK(hits(shown, PanelAction::IntroClose).size() == 1);
    }
}

/**
 * Advanced › Debug tools without the developer's checks (panel.json "dev_tools" off, as for everyone): with Valve's
 * gaze neither the other gaze's dot nor the gaze error check (they would compare it with the pupil position's), and
 * never the slip and re-seat tests; with the eyeball as the source, the other gaze's dot (Valve's) and the gaze error
 * check, alone on its row. With them on (the tests' default) all three buttons, as before.
 */
void testDevToolsHidden(const FontSet& fonts) {
    // Back to Valve with the checks hidden: "Other gaze too" goes off with the source (no row would show to turn it off);
    // to the eyeball, or with the checks shown, it stays as it is
    {
        const auto chosen = [](const char* source, bool compare, bool dev) {
            JsonValue root;
            root.type = JsonValue::Type::Object;
            root.set(key::kGazeSource, JsonValue::makeString(std::string(source) == kGazeSources[0] ? kGazeSources[2] : kGazeSources[0]));
            root.set(key::kGazeDebugDotsCompare, JsonValue::makeBool(compare));
            applyGazeSource(root, source, dev);
            const JsonValue* written = root.get(key::kGazeDebugDotsCompare);
            CHECK(root.get(key::kGazeSource)->text == source);
            return written != nullptr && written->isBool() && written->boolean;
        };
        CHECK(!chosen(kGazeSources[0], true, false));
        CHECK(chosen(kGazeSources[0], true, true));
        CHECK(chosen(kGazeSources[2], true, false));
        CHECK(!chosen(kGazeSources[0], false, false));
        // Without the key: none written
        JsonValue root;
        root.type = JsonValue::Type::Object;
        applyGazeSource(root, kGazeSources[0], false);
        CHECK(root.get(key::kGazeDebugDotsCompare) == nullptr);
    }
    for (const Language language : {Language::Ja, Language::En}) {
        for (const bool eyeball : {false, true}) {
            for (const bool dev : {false, true}) {
                EyePanel panel(fonts);
                panel.setDevTools(dev);
                CHECK(panel.devTools() == dev);
                PanelModel m = modelWith(Lids::Both, true);
                m.language = language;
                m.config.root.set(key::kGazeDebugDots, JsonValue::makeBool(true));
                for (const auto& eye : kPupilMapKeys) {
                    for (const char* name : eye) m.config.root.set(name, JsonValue::makeNumber(100.0));
                }
                if (eyeball) m.config.root.set(key::kGazeSource, JsonValue::makeString(kGazeSources[2]));
                m.status.eyeball = eyeball ? "in_use" : "";
                panel.setTab(PanelTab::Advanced);
                panel.setAdvPage(AdvPage::Tools);
                panel.render(m);
                const bool shown = dev || eyeball;
                CHECK(hits(panel, PanelAction::SetBool, key::kGazeDebugDotsCompare).size() == (shown ? 1u : 0u));
                // The Valve raw chip, with or without the checks
                CHECK(hits(panel, PanelAction::SetBool, key::kGazeDebugDotsValveRaw).size() == 1);
                CHECK(panel.advancedMaxScroll() == 0.0);
                CHECK(hits(panel, PanelAction::MeasureStart).size() == (shown ? 1u : 0u));
                CHECK(hits(panel, PanelAction::SlipStart).size() == (dev ? 1u : 0u));
                CHECK(hits(panel, PanelAction::ReseatStart).size() == (dev ? 1u : 0u));
                // The rest of the page is still there
                CHECK(hits(panel, PanelAction::SetBool, key::kGazeDebugRings).size() == 2);
                // With the eyeball chosen but not sent yet, its compare switch is grey (frameeyeosc has no other run)
                if (eyeball) {
                    m.status.eyeball = "no_map";
                    panel.render(m);
                    CHECK(hits(panel, PanelAction::SetBool, key::kGazeDebugDotsCompare).empty());
                    CHECK(hits(panel, PanelAction::MeasureStart).size() == 1);
                }
                for (const EyePanel::HitArea& area : panel.hitAreas()) CHECK(area.y + area.h <= 680);
            }
        }
    }
}

int main() {
    FontSet fonts;
    fonts.load(kFontPath, kBoldFontPath);
    testContrib(fonts);
    testWidenRouting(fonts);
    testWidenSwitch(fonts);
    testLidVetoSwitch(fonts);
    testLidsPages(fonts);
    testSnapMark(fonts);
    testRemovedEyeBehavior(fonts);
    testLidsRemembered(fonts);
    testIntros(fonts);
    testDevToolsHidden(fonts);
    testGazePages(fonts);
    testOwnEyeGazeRow(fonts);
    testGazeScaleLocks(fonts);
    testSliderMoved(fonts);
    testRelearnButton(fonts);
    testNumberSlider(fonts);
    testBrowsPage(fonts);
    testPupilBitsRow(fonts);
    testVrcFaceTrackingRow(fonts);
    testOutputCards(fonts);
    testModuleLinkError(fonts);
    testToolNotice(fonts);
    testSourceCard(fonts);
    testErrorBack(fonts);
    testWayOut(fonts);
    testCalibNeedsLids(fonts);
    testPupilSetup(fonts);
    testSearchSetup(fonts);
    testDiagPage(fonts);
    testSmoothingOffHint(fonts);
    testSubTabs(fonts);
    testSavedData(fonts);
    testGazeRingsRow(fonts);
    testGazeCompareRow(fonts);
    testGazeValveRawRow(fonts);
    testMeasure(fonts);
    testSlip(fonts);
    testReseat(fonts);
    testGuest(fonts);
    testTwentyRecords(fonts);
    testUpdateNotice(fonts);
    testUpdateBeta(fonts);
    testPrompts(fonts);
    testDiagFromEyecam(fonts);
    testPagesFit(fonts);
    testRecords(fonts);
    testRecordBars(fonts);
    testPartialResult(fonts);
    testFitRunning(fonts);
    testIpdPage(fonts);
    testFitTabPolicy(fonts);
    testCameraRows(fonts);
    testIconText(fonts);
    testApps(fonts);
    testPreview(fonts);
    testCameraView(fonts);
    testExtraReasons();
    testExtrasPage(fonts);
    testExtrasFlow(fonts);
    testExtrasSaveLabel(fonts);
    testExtrasRowDelete(fonts);
    testPortKeypad(fonts);
    testCenterClear(fonts);
    testTargetDot(fonts);
    testTargetCount(fonts);
    testGazeSourceRow(fonts);
    testFitHelpPage(fonts);
    testStatusLayout(fonts);
    testEyeRate(fonts);
    if (gFailures > 0) {
        std::fprintf(stderr, "%d check(s) failed\n", gFailures);
        return 1;
    }
    std::printf("panel-test: all passed\n");
    return 0;
}

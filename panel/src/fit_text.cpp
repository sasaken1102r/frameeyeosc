// The eye fit's words on the panel.
#include "fit_text.h"

#include <cctype>
#include <cmath>
#include <cstdio>
#include <vector>

namespace {

/**
 * printf into a string.
 * @param format the format
 * @param args its values
 * @return the text
 */
template <typename... Args>
std::string format(const char* format, Args... args) {
    char text[320];
    std::snprintf(text, sizeof(text), format, args...);
    return text;
}

/**
 * Join parts with the language's separator.
 * @param t texts
 * @param parts the parts
 * @return "a・b・c"
 */
std::string join(const UiText& t, const std::vector<std::string>& parts) {
    std::string out;
    for (const std::string& part : parts) {
        if (!out.empty()) out += t.failDetailSeparator;
        out += part;
    }
    return out;
}

/**
 * "where: what", with the first letter capitalized (for English).
 * @param where the place
 * @param what the numbers
 * @return the line
 */
std::string line(const std::string& where, const std::string& what) {
    std::string out = where + ": " + what;
    if (!out.empty() && std::islower(static_cast<unsigned char>(out[0]))) {
        out[0] = static_cast<char>(std::toupper(static_cast<unsigned char>(out[0])));
    }
    return out;
}

}  // namespace

const char* pointName(const UiText& t, gaze_fit::Point point) {
    switch (point) {
        case gaze_fit::Point::Center: return t.pointCenter;
        case gaze_fit::Point::Up: return t.pointUp;
        case gaze_fit::Point::Down: return t.pointDown;
        case gaze_fit::Point::Left: return t.pointLeft;
        case gaze_fit::Point::Right: return t.pointRight;
        case gaze_fit::Point::Closed: return t.pointClosed;
        case gaze_fit::Point::UpLeft: return t.pointCorners[0];
        case gaze_fit::Point::UpRight: return t.pointCorners[1];
        case gaze_fit::Point::DownRight: return t.pointCorners[2];
        case gaze_fit::Point::DownLeft: return t.pointCorners[3];
    }
    return "";
}

std::string failureText(const UiText& t, const gaze_fit::View& fit) {
    using gaze_fit::Failure;
    switch (fit.failure) {
        case Failure::None: return "";
        case Failure::Cancelled: return t.failCancelled;
        case Failure::Left: return t.failLeft;
        case Failure::DashboardOpened: return t.failDashboardOpened;
        case Failure::NotRunning: return t.failNotRunning;
        case Failure::NoResult: return t.failNoResult;
        case Failure::Unsteady: return format(t.failUnsteadyFormat, pointName(t, fit.point));
        case Failure::NotClosed: return t.failNotClosed;
        case Failure::NoMovement: return format(t.failNoMovementFormat, pointName(t, fit.point));
        case Failure::NoLidRange: return t.failLidRange;
        case Failure::WriteFailed: return t.failWrite;
    }
    return "";
}

std::string failureDetailText(const UiText& t, const gaze_fit::View& fit) {
    using gaze_fit::Failure;
    const gaze_fit::FailureDetail& d = fit.detail;
    const std::string dot = format(t.failDetailPointFormat, pointName(t, fit.point));
    // "26/26 usable at 15 a second, 16 needed", or from an older frameeyeosc "30/45"
    std::string samples;
    if (d.last.received > 0) {
        const std::string rate = std::isfinite(d.last.rateHz) ? format(t.failDetailRateFormat, d.last.rateHz) : "";
        samples = format(t.failDetailSamplesRateFormat, d.last.samples, d.last.received, rate.c_str(),
                         gaze_fit::samplesNeeded(d.last));
    } else {
        samples = format(t.failDetailSamplesFormat, d.last.samples, gaze_fit::kMinSamples);
    }
    const std::string tries = format(t.failDetailTriesFormat, d.tries);
    const char* eyes[2] = {t.failDetailEyeLeft, t.failDetailEyeRight};
    switch (fit.failure) {
        case Failure::Unsteady: {
            const bool known = d.last.samples > 0 && std::isfinite(d.last.spread);
            const std::string spread = known ? format("%.1f°", d.last.spread * gaze_fit::kFullScaleDeg) : "—";
            return line(dot, join(t, {samples, format(t.failDetailSpreadFormat, spread.c_str(),
                                                        gaze_fit::kMaxSpread * gaze_fit::kFullScaleDeg),
                                      tries}));
        }
        case Failure::NotClosed: {
            std::vector<std::string> parts;
            if (d.last.samples < gaze_fit::samplesNeeded(d.last)) parts.push_back(samples);
            for (int eye = 0; eye < 2; ++eye) {
                // An eye the eye camera stood in for wasn't checked
                if (!std::isfinite(d.closedBelow[eye])) continue;
                parts.push_back(format(t.failDetailClosedFormat, eyes[eye], d.last.openness[eye], d.closedBelow[eye]));
            }
            parts.push_back(tries);
            return line(pointName(t, gaze_fit::Point::Closed), join(t, parts));
        }
        case Failure::NoMovement: {
            if (!std::isfinite(d.movedDeg)) return "";
            return line(dot, format(t.failDetailMovedFormat, d.movedDeg, d.neededDeg));
        }
        case Failure::NoLidRange: {
            if (d.eye < 0) return "";
            const std::string where = format(t.failDetailLidWhereFormat, eyes[d.eye], pointName(t, d.lidPoint));
            if (!std::isfinite(d.lidOpen)) return line(where, t.failDetailLidNone);
            return line(where, format(t.failDetailLidFormat, d.lidOpen, d.lidClosed, d.lidOpen - d.lidClosed,
                                      gaze_fit::kMinLidRange));
        }
        default: return "";
    }
}

std::string standInText(const UiText& t, const gaze_fit::View& fit) {
    if (fit.phase != gaze_fit::Phase::Done) return "";
    const bool center = fit.mode == gaze_fit::Mode::Center;
    const char* notes[2] = {center ? t.fitStandInCenterLeft : t.fitStandInLeft,
                            center ? t.fitStandInCenterRight : t.fitStandInRight};
    std::string out;
    for (int eye = 0; eye < 2; ++eye) {
        if (!fit.notes.standIn[eye]) continue;
        if (!out.empty()) out += "\n";
        out += notes[eye];
    }
    return out;
}

const char* fitCardLine(const UiText& t, bool gaze, const bool lids[2]) {
    if (gaze) {
        if (lids[0] && lids[1]) return t.fitCardBoth;
        if (lids[0]) return t.fitCardGazeLeftLid;
        if (lids[1]) return t.fitCardGazeRightLid;
        return t.fitCardGazeOnly;
    }
    if (lids[0] && lids[1]) return t.fitCardLidsOnly;
    if (lids[0]) return t.fitCardLeftLidOnly;
    if (lids[1]) return t.fitCardRightLidOnly;
    return nullptr;
}

std::string eyeballMapLine(const UiText& t, const EyeballMapStatus& map, bool pupil) {
    const char* source = t.fitMapSource[pupil ? 1 : 0];
    if (!map.known || (map.result != "kept" && map.result != "not_made" && map.result != "partial")) return "";
    const int eye = map.eye == "left" ? 0 : map.eye == "right" ? 1 : map.eye == "both" ? 2 : -1;
    // A new map for one eye, the other's kept: that eye, and why
    if (map.result == "partial" && (eye == 0 || eye == 1)) {
        const char* why = map.reason == "misses"        ? t.fitEyeballWhyMisses
                          : map.reason == "no_pupil"    ? t.fitEyeballWhyNoPupil
                          : map.reason == "not_settled" ? t.fitEyeballWhyNotSettled
                                                        : t.fitEyeballOther;
        return format(t.fitEyeballPartialFormat, t.fitEyeballEyes[eye], source, why);
    }
    if (map.result == "partial") return "";
    std::string why;
    if (eye >= 0 && map.reason == "misses") {
        why = format(t.fitEyeballMisses, t.fitEyeballEyes[eye]);
    } else if (eye >= 0 && map.reason == "no_pupil") {
        why = format(t.fitEyeballNoPupil, t.fitEyeballEyes[eye]);
    } else if (eye >= 0 && map.reason == "not_settled") {
        why = format(t.fitEyeballNotSettled, t.fitEyeballEyes[eye]);
    } else {
        why = t.fitEyeballOther;
    }
    return format(map.result == "kept" ? t.fitEyeballKeptFormat : t.fitEyeballNotMadeFormat, source, why.c_str());
}

const char* pupilSlipShortLine(const UiText& t, const bool shortEyes[2]) {
    if (shortEyes[0] && shortEyes[1]) return t.fitSlipShort[2];
    if (shortEyes[0]) return t.fitSlipShort[0];
    if (shortEyes[1]) return t.fitSlipShort[1];
    return "";
}

bool fitStopped(const gaze_fit::View& fit) {
    using gaze_fit::Failure;
    if (fit.phase != gaze_fit::Phase::Failed) return false;
    return fit.failure == Failure::Cancelled || fit.failure == Failure::Left || fit.failure == Failure::DashboardOpened;
}

void fillFitResult(report::Summary& s, const gaze_fit::View& fit) {
    const UiText* tables[2] = {&uiText(Language::Ja), &uiText(Language::En)};
    if (fit.phase == gaze_fit::Phase::Done) {
        s.result = report::Result::Ok;
        for (int i = 0; i < 2; ++i) {
            const UiText& t = *tables[i];
            const char* title = fit.mode == gaze_fit::Mode::Center ? t.fitDoneCenter : t.fitDone;
            const std::string line = format(t.fitGazeCenterFormat, format("%+.3f", fit.values.offsetX).c_str(),
                                            format("%+.3f", fit.values.offsetY).c_str());
            // An eye the eye camera stood in for: why its lid fit stayed, and that a restart usually helps
            std::string standIn = standInText(t, fit);
            for (char& c : standIn) c = c == '\n' ? ' ' : c;
            (i == 0 ? s.reason : s.reasonEn) =
                std::string(title) + t.condSeparator + line + (standIn.empty() ? "" : " " + standIn);
        }
        return;
    }
    const bool stopped = fitStopped(fit);
    s.result = stopped ? report::Result::Stopped : report::Result::Failed;
    for (int i = 0; i < 2; ++i) {
        const UiText& t = *tables[i];
        const std::string why = failureText(t, fit);
        // Stopped: why only (there are no numbers behind it)
        const std::string detail = stopped ? std::string() : failureDetailText(t, fit);
        (i == 0 ? s.brief : s.briefEn) = why;
        (i == 0 ? s.reason : s.reasonEn) = why + (detail.empty() ? "" : " " + detail);
    }
}

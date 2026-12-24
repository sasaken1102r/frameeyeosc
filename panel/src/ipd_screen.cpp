// "Measure IPD": see ipd_screen.h.
#include "ipd_screen.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <numeric>

namespace ipd_screen {

namespace {

/** A UI text with its "%s" filled in, in order (as many as given). */
std::string fill(const char* format, const std::string& first, const std::string& second = "") {
    std::string text = format;
    size_t at = text.find("%s");
    if (at == std::string::npos) return text;
    text.replace(at, 2, first);
    at = text.find("%s", at + first.size());
    if (at != std::string::npos) text.replace(at, 2, second);
    return text;
}

/** The setting is where it should be: on the target, or within ipd::kOkMm of the estimate. */
bool settingFine(const View& v) {
    if (!std::isfinite(v.settingMm) || v.target == 0) return false;
    return std::fabs(v.settingMm - v.target) <= ipd::kMatchMm || std::fabs(v.settingMm - v.estimateMm) <= ipd::kOkMm;
}

/** A failure's name for the log. */
const char* failureName(Failure failure) {
    switch (failure) {
        case Failure::None: return "none";
        case Failure::NoGeometry: return "no factory eye-camera calibration";
        case Failure::NoCameras: return "no frames from the eye cameras";
        case Failure::NoSetting: return "SteamVR doesn't say the IPD setting";
        case Failure::TooFew: return "too few frames with a pupil and an iris";
        case Failure::Unsteady: return "never steady";
        case Failure::Implausible: return "pupils where no eye sits";
        case Failure::DialEnd: return "the dial near its end";
        case Failure::FarOff: return "the dial too far from the estimate";
        case Failure::DialAway: return "the iris radii read wrong with the dial away from the middle";
        case Failure::MiddleFirst: return "the dial narrower than the middle, not measured at the middle or wider first";
        case Failure::OutOfRange: return "an estimate the dial can't be set to";
        case Failure::OddValue: return "an estimate no IPD is likely to be";
    }
    return "?";
}

/** The setting is on the narrow side, where the iris reads wrong: nothing is measured there (kReferenceSlackMm). */
bool narrowSide(double settingMm) { return std::isfinite(settingMm) && settingMm < kDialMiddleMm - kReferenceSlackMm; }

/**
 * The average of some results.
 * @param results them (mm; at least one)
 * @return their mean
 */
double averageMm(const std::vector<double>& results) {
    return std::accumulate(results.begin(), results.end(), 0.0) / static_cast<double>(results.size());
}

}  // namespace

void Screen::worn(double bootNow, bool worn) {
    if (!std::isfinite(wornAt_)) wornAt_ = bootNow;
    const double unseen = bootNow - wornAt_;
    if (unseen >= kForgetSec) {
        if (!results_.empty()) {
            std::fprintf(stderr, "[ipd] the eyes not seen for %.0f s (taken off, or the Frame slept): its %zu result(s) "
                                 "forgotten\n",
                         unseen, results_.size());
            results_.clear();
        }
        if (worn) backDue_ = true;
    }
    if (worn) wornAt_ = bootNow;
}

void Screen::open(double now, bool gatherAtEnds) {
    estimator_.reset();
    guide_.reset();
    last_ = ipd::Estimate();
    const double setting = view_.settingMm;
    view_ = View();
    view_.phase = Phase::Measuring;
    view_.progress = 1.0;
    view_.secondsLeft = static_cast<int>(std::ceil(kSkipSec + kWindowSec));
    view_.settingMm = setting;
    start_ = now;
    seenAt_ = now;
    settingAt_ = now;
    gatherAtEnds_ = gatherAtEnds;
    endSeen_ = false;
    irisOffSince_ = NAN;
    hideDue_ = false;
    captionKey_.clear();
    failNext_ = Failure::None;
    failDetail_.clear();
}

void Screen::close() {
    if (view_.phase == Phase::Closed) return;
    const double setting = view_.settingMm;
    view_ = View();
    view_.settingMm = setting;
    estimator_.reset();
    guide_.reset();
    failNext_ = Failure::None;
    captionKey_.clear();
    hideDue_ = true;
}

void Screen::fail(Failure failure, const std::string& detail) {
    if (view_.phase != Phase::Measuring) return;
    failNext_ = failure;
    failDetail_ = detail;
}

void Screen::framesSeen(double now) {
    seenAt_ = now;
    framesError_.clear();
}

void Screen::add(int eye, double t, const ipd::Vec3& pupil) { add(eye, t, pupil, ipd::Detail()); }

void Screen::add(int eye, double t, const ipd::Vec3& pupil, const ipd::Detail& detail) {
    if (view_.phase != Phase::Measuring || eye < 0 || eye > 1 || t - start_ < kSkipSec) return;
    estimator_.add(eye, t, pupil, detail);
}

void Screen::addSeen(int eye, double t, const ipd::Camera& camera, double px, double py, bool flipped, double irisPx,
                     double settingMm, double radiusPx) {
    ipd::Vec3 p;
    if (ipd::pupilPosition(camera, px, py, flipped, irisPx, settingMm, p)) {
        add(eye, t, p, ipd::detailOf(camera, px, py, irisPx, settingMm, radiusPx));
    }
}

bool dialAtEnd(double settingMm) {
    return std::isfinite(settingMm) && (settingMm < kDialLowMm || settingMm > kDialHighMm);
}

std::string Screen::showAverage(double settingMm) {
    ipd::Estimate average;
    average.why = ipd::Why::Ready;
    average.mm = averageMm(results_);
    const ipd::Say say = guide_.update(average, settingMm);
    view_.phase = Phase::Result;
    view_.estimateMm = average.mm;
    view_.results = results_;
    view_.target = guide_.target();
    view_.okAsIs = guide_.okAsIs();
    view_.progress = 0.0;
    view_.secondsLeft = 0;
    return say == ipd::Say::Ok ? std::string(ipd::kCueOk) : ipd::cueName(view_.target);
}

Tick Screen::tick(double now, double settingMm) {
    Tick tick;
    const bool back = backDue_;
    backDue_ = false;
    if (back && view_.phase == Phase::Result) {
        // (somebody else may be wearing it: no value on the page, nor its line or "that's it" as the dial turns)
        std::fprintf(stderr, "[ipd] closed: the eyes back after the headset was taken off\n");
        close();
    }
    if (hideDue_) {
        tick.hide = true;
        hideDue_ = false;
    }
    view_.settingMm = settingMm;
    if (view_.phase == Phase::Closed) return tick;
    if (back && view_.phase == Phase::Measuring && failNext_ == Failure::None) {
        std::fprintf(stderr, "[ipd] the eyes back while measuring: starting over\n");
        open(now, gatherAtEnds_);
        view_.settingMm = settingMm;
    }
    const Phase before = view_.phase;
    // Couldn't measure: with results from before, their average (the results as they were); else why
    const auto failed = [&](Failure failure, const std::string& detail) {
        if (!results_.empty()) {
            tick.cue = showAverage(settingMm);
            view_.fromBefore = true;
            view_.failure = failure;
            view_.detail = detail;
            return;
        }
        view_.phase = Phase::Failed;
        view_.failure = failure;
        view_.detail = detail;
        view_.progress = 0.0;
        view_.secondsLeft = 0;
        tick.cue = kCueFail;
    };
    if (view_.phase == Phase::Measuring) {
        const double elapsed = now - start_;
        if (std::isfinite(settingMm)) settingAt_ = now;
        const double usual = kSkipSec + kWindowSec;
        // The usual time running down; past it, still measuring, the time left until kTimeoutSec
        view_.overtime = elapsed >= usual;
        const double left = view_.overtime ? kTimeoutSec - elapsed : usual - elapsed;
        view_.progress = std::clamp(left / (view_.overtime ? kTimeoutSec - usual : usual), 0.0, 1.0);
        view_.secondsLeft = left > 0.0 ? static_cast<int>(std::ceil(left)) : 0;
        if (narrowSide(settingMm) && !results_.empty()) {
            // (nothing is measured on the narrow side: the average at once, no dot)
            tick.cue = showAverage(settingMm);
            view_.fromBefore = true;
        } else if (failNext_ != Failure::None) {
            failed(failNext_, failDetail_);
        } else if (now - settingAt_ >= kNoSettingSec) {
            failed(Failure::NoSetting, "");
        } else if (dialAtEnd(settingMm) && !gatherAtEnds_) {
            failed(Failure::DialEnd, "set " + settingText(settingMm) + " mm");
        } else if (narrowSide(settingMm) && !(gatherAtEnds_ && dialAtEnd(settingMm))) {
            failed(Failure::MiddleFirst, "set " + settingText(settingMm) +
                                             " mm, no result at the middle or wider since the headset was put on");
        } else if (elapsed >= kNoFramesSec && now - seenAt_ >= kNoFramesSec) {
            failed(Failure::NoCameras, framesError_.empty() ? "no new frames from the eye cameras" : framesError_);
        } else if (elapsed >= kSkipSec) {
            estimator_.dropBefore(now - kWindowSec);
            last_ = estimator_.estimate(now, kWindowSec, kDotDistanceM, kSpanSec);
            if (dialAtEnd(settingMm)) endSeen_ = true;
            if (last_.why != ipd::Why::IrisOff) {
                irisOffSince_ = NAN;
            } else if (!std::isfinite(irisOffSince_)) {
                irisOffSince_ = now;
            }
            // (past the usual time, the iris radii read wrong for kAwaySec with the dial away from the middle)
            const bool away = view_.overtime && std::isfinite(settingMm) &&
                              std::fabs(settingMm - kDialMiddleMm) > kMiddleSlackMm && std::isfinite(irisOffSince_) &&
                              now - irisOffSince_ >= kAwaySec;
            // A steady estimate the dial can't be set to, or no person's: never advised (nor kept to the dial's ends)
            const bool ready = last_.why == ipd::Why::Ready;
            const bool odd = ready && !(last_.mm >= kHumanMinMm && last_.mm <= kHumanMaxMm);
            const bool outside = ready && !(last_.mm >= kAdviseMinMm && last_.mm < kAdviseMaxMm);
            // (further from the setting than was measured right, with the dial away from the middle: the middle first)
            const bool farOff = ready && !odd && !outside && std::isfinite(settingMm) &&
                                std::fabs(last_.mm - settingMm) > kFarOffMm &&
                                std::fabs(settingMm - kDialMiddleMm) > kMiddleSlackMm;
            if (ready && !endSeen_ && !odd && !outside && !farOff) {
                // This one's result among the wear's, and their average
                results_.push_back(last_.mm);
                tick.cue = showAverage(settingMm);
                view_.frames[0] = last_.frames[0];
                view_.frames[1] = last_.frames[1];
                view_.halvesMm = last_.halvesMm;
                view_.spreadMm[0] = last_.spreadMm[0];
                view_.spreadMm[1] = last_.spreadMm[1];
            } else if (ready && endSeen_) {
                // (gathered at an end for the log: the estimate goes there, never on the page)
                char text[200];
                std::snprintf(text, sizeof(text),
                              "gathered anyway (the developer's checks): estimate %.1f mm, set %s mm, frames %d/%d, "
                              "halves %.2f mm, spread %.2f/%.2f mm",
                              last_.mm, settingText(settingMm).c_str(), last_.frames[0], last_.frames[1],
                              last_.halvesMm, last_.spreadMm[0], last_.spreadMm[1]);
                failed(Failure::DialEnd, text);
            } else if (odd || outside || farOff) {
                char text[96];
                std::snprintf(text, sizeof(text), "estimate %.1f mm, set %s mm", last_.mm, settingText(settingMm).c_str());
                failed(odd ? Failure::OddValue : outside ? Failure::OutOfRange : Failure::FarOff, text);
            } else if (away || elapsed >= kTimeoutSec) {
                const Failure why = last_.why == ipd::Why::TooFew        ? Failure::TooFew
                                    : last_.why == ipd::Why::Implausible ? Failure::Implausible
                                    : away                               ? Failure::DialAway
                                                                         : Failure::Unsteady;
                char text[220];
                std::snprintf(text, sizeof(text),
                              "%s%slast estimate %.1f mm, set %s mm, frames %d/%d, halves %.2f mm, spread %.2f/%.2f mm",
                              endSeen_ ? failureName(why) : "", endSeen_ ? " (gathered anyway): " : "", last_.mm,
                              settingText(settingMm).c_str(), last_.frames[0], last_.frames[1], last_.halvesMm,
                              last_.spreadMm[0], last_.spreadMm[1]);
                failed(endSeen_ ? Failure::DialEnd : why, text);
            }
        }
    } else if (view_.phase == Phase::Result) {
        if (guide_.update(last_, settingMm) == ipd::Say::Matched) tick.cue = ipd::kCueMatched;
    }
    view_.matched = view_.phase == Phase::Result && settingFine(view_);
    // (the numbers whenever the window had frames: also when all were left out, Why::IrisOff)
    if (view_.phase != before && view_.phase != Phase::Measuring && last_.seen[0] + last_.seen[1] > 0) {
        view_.numbers = ipd::detailText(last_);
    }
    tick.showDot = view_.phase == Phase::Measuring;
    // The line: while measuring; a result or a failure for kCaptionHoldSec after what it says last changed
    if (view_.phase == Phase::Measuring) {
        captionKey_.clear();
        tick.showCaption = true;
    } else {
        const std::string key = std::to_string(static_cast<int>(view_.phase)) + "/" +
                                std::to_string(static_cast<int>(view_.failure)) + "/" + std::to_string(view_.target) +
                                "/" + std::to_string(view_.matched) + "/" + settingText(settingMm);
        if (key != captionKey_) {
            captionKey_ = key;
            captionSince_ = now;
        }
        tick.showCaption = now - captionSince_ < kCaptionHoldSec;
    }
    tick.changed = view_.phase != before;
    return tick;
}

std::string settingText(double mm) {
    if (!std::isfinite(mm)) return "?";
    char text[32];
    std::snprintf(text, sizeof(text), "%.1f", mm);
    return text;
}

std::string caption(const UiText& t, const View& v) {
    switch (v.phase) {
        case Phase::Closed: return "";
        case Phase::Measuring: return v.overtime ? t.ipdStillLookDot : t.ipdLookDot;
        case Phase::Result:
            if (v.matched) return fill(t.ipdFineFormat, settingText(v.settingMm));
            return fill(t.ipdAdviseFormat, std::to_string(v.target), settingText(v.settingMm));
        case Phase::Failed:
            return dialAtEnd(v.settingMm) || v.failure == Failure::FarOff || v.failure == Failure::DialAway ||
                           v.failure == Failure::MiddleFirst
                       ? t.ipdFailedDialCaption
                       : t.ipdFailedCaption;
    }
    return "";
}

std::string resultTitle(const UiText& t, const View& v) { return fill(t.ipdTargetFormat, std::to_string(v.target)); }

std::string basisLine(const UiText& t, const View& v) {
    if (v.phase != Phase::Result) return "";
    const std::string count = std::to_string(v.results.size());
    if (v.fromBefore && v.failure != Failure::None) {
        return v.results.size() > 1 ? fill(t.ipdFailedBeforeAverageFormat, count) : t.ipdFailedBefore;
    }
    if (v.fromBefore) return v.results.size() > 1 ? fill(t.ipdBeforeAverageFormat, count) : t.ipdBefore;
    return v.results.size() > 1 ? fill(t.ipdAverageFormat, count) : "";
}

std::string failureText(const UiText& t, const View& v) {
    const char* why = t.ipdFailUnsteady;
    switch (v.failure) {
        case Failure::NoGeometry: why = t.ipdFailNoGeometry; break;
        case Failure::NoCameras: why = t.ipdFailNoCameras; break;
        case Failure::NoSetting: why = t.ipdFailNoSetting; break;
        case Failure::TooFew: why = t.ipdFailTooFew; break;
        case Failure::Implausible: why = t.ipdFailImplausible; break;
        case Failure::DialEnd: why = t.ipdFailDialEnd; break;
        case Failure::FarOff:
        case Failure::DialAway: why = t.ipdFailFarOff; break;
        case Failure::MiddleFirst: why = t.ipdFailMiddleFirst; break;
        case Failure::OutOfRange: why = t.ipdFailOutOfRange; break;
        case Failure::OddValue: why = t.ipdFailOddValue; break;
        case Failure::None:
        case Failure::Unsteady: break;
    }
    return why;
}

std::string dialHint(const UiText& t, const View& v) {
    if (v.phase != Phase::Failed ||
        !(v.failure == Failure::DialEnd || v.failure == Failure::FarOff || v.failure == Failure::DialAway ||
          v.failure == Failure::MiddleFirst || dialAtEnd(v.settingMm))) {
        return "";
    }
    return fill(t.ipdDialMiddleFormat, std::to_string(kDialMiddleMm));
}

std::string logLine(const View& v) {
    char text[320];
    if (v.phase == Phase::Result) {
        // The average, the results it is over, and this press's own (the last of them) or why there is none
        std::snprintf(text, sizeof(text), "set it to %d (%s; average %.1f mm of %zu [", v.target,
                      v.okAsIs ? "fine as set" : "advised", v.estimateMm, v.results.size());
        std::string line = text;
        for (size_t i = 0; i < v.results.size(); ++i) {
            std::snprintf(text, sizeof(text), "%s%.1f", i == 0 ? "" : " ", v.results[i]);
            line += text;
        }
        line += "], set " + settingText(v.settingMm) + " mm; ";
        if (!v.fromBefore) {
            std::snprintf(text, sizeof(text), "this one %.1f mm, frames %d/%d, halves %.2f mm, spread %.2f/%.2f mm)",
                          v.results.empty() ? NAN : v.results.back(), v.frames[0], v.frames[1], v.halvesMm, v.spreadMm[0],
                          v.spreadMm[1]);
            line += text;
        } else if (v.failure == Failure::None) {
            line += "not measured: the dial narrower than the middle)";
        } else {
            line += std::string("couldn't measure this time: ") + failureName(v.failure) +
                    (v.detail.empty() ? "" : ": " + v.detail) + ")";
        }
        return v.numbers.empty() ? line : line + "; " + v.numbers;
    }
    if (v.phase == Phase::Failed) {
        std::snprintf(text, sizeof(text), "couldn't measure: %s%s%s", failureName(v.failure),
                      v.detail.empty() ? "" : ": ", v.detail.c_str());
        return v.numbers.empty() ? std::string(text) : std::string(text) + "; " + v.numbers;
    }
    return v.phase == Phase::Measuring ? "measuring" : "closed";
}

}  // namespace ipd_screen

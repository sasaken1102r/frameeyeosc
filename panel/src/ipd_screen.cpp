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

/** The setting is where it should be: still where it was fine as it was (ipd::Guide::okAsIs), on the target, or within
 *  ipd::kOkMm of the estimate. */
bool settingFine(const View& v) {
    if (!std::isfinite(v.settingMm) || v.target == 0) return false;
    return v.okAsIs || std::fabs(v.settingMm - v.target) <= ipd::kMatchMm ||
           std::fabs(v.settingMm - v.estimateMm) <= ipd::kOkMm;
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
        case Failure::FarOff: return "the dial too far from the estimate";
        case Failure::DialAway: return "the iris radii read wrong with the dial away from the middle";
        case Failure::OutOfRange: return "an estimate the dial can't be set to";
        case Failure::OddValue: return "an estimate no IPD is likely to be";
    }
    return "?";
}

/**
 * The average of some results.
 * @param results them (mm; at least one)
 * @return their mean
 */
double averageMm(const std::vector<double>& results) {
    return std::accumulate(results.begin(), results.end(), 0.0) / static_cast<double>(results.size());
}

}  // namespace

void Screen::worn(double bootNow, bool worn, bool known) {
    if (!std::isfinite(wornAt_)) wornAt_ = bootNow;
    wornNow_ = worn;
    offNow_ = known && !worn;
    const double unseen = bootNow - wornAt_;
    if (unseen >= kForgetSec) {
        if (!results_.empty()) {
            std::fprintf(stderr, "[ipd] the eyes not seen for %.0f s (taken off, or the Frame slept): its %zu result(s) "
                                 "forgotten\n",
                         unseen, results_.size());
            results_.clear();
        }
        if (worn) {
            backDue_ = true;
            nearMiddle_ = false;
        }
    }
    if (worn) wornAt_ = bootNow;
}

void Screen::open(double now) {
    begin(now, kSkipSec);
    settingAt_ = now;
    dialDue_ = true;
    hideDue_ = false;
    failNext_ = Failure::None;
    failDetail_.clear();
}

void Screen::startOver(double now) {
    std::fprintf(stderr, "[ipd] starting over: its %zu result(s) cleared\n", results_.size());
    results_.clear();
    open(now);
}

void Screen::begin(double now, double skipSec) {
    estimator_.reset();
    guide_.reset();
    last_ = ipd::Estimate();
    const double setting = view_.settingMm;
    view_ = View();
    view_.phase = Phase::Measuring;
    view_.progress = 1.0;
    view_.secondsLeft = static_cast<int>(std::ceil(skipSec + kWindowSec));
    view_.settingMm = setting;
    start_ = now;
    skipSec_ = skipSec;
    seenAt_ = now;
    dialDue_ = false;
    outSince_ = NAN;
    irisOffSince_ = NAN;
    captionKey_.clear();
}

void Screen::prepare(double now, double settingMm, const std::string& why) {
    view_ = View();
    view_.phase = Phase::Prepare;
    view_.settingMm = settingMm;
    view_.detail = why;
    view_.narrower = settingMm > rangeHighMm() - kStartInsideMm;
    askedDial_ = true;
    stillMm_ = settingMm;
    stillSince_ = now;
    unseenAt_ = -INFINITY;
    unseenSince_ = NAN;
    wornHere_ = false;
}

bool Screen::backToResult() {
    if (results_.empty() || (view_.phase != Phase::Prepare && view_.phase != Phase::Failed)) return false;
    const double setting = view_.settingMm;
    view_ = View();
    view_.settingMm = setting;
    guide_.reset();
    last_ = ipd::Estimate();
    showAverage(setting);
    view_.fromBefore = true;
    view_.matched = settingFine(view_);
    captionKey_.clear();
    return true;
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
    if (view_.phase != Phase::Measuring || eye < 0 || eye > 1 || t - start_ < skipSec_) return;
    estimator_.add(eye, t, pupil, detail);
}

void Screen::addSeen(int eye, double t, const ipd::Camera& camera, double px, double py, bool flipped, double irisPx,
                     double settingMm, double radiusPx) {
    ipd::Vec3 p;
    if (ipd::pupilPosition(camera, px, py, flipped, irisPx, settingMm, p)) {
        add(eye, t, p, ipd::detailOf(camera, px, py, irisPx, settingMm, radiusPx));
    }
}

std::string Screen::showAverage(double settingMm) {
    ipd::Estimate average;
    average.why = ipd::Why::Ready;
    average.mm = averageMm(results_);
    // (the dial turned to the middle for measuring isn't the wearer's setting to leave as it is)
    const ipd::Say say = guide_.update(average, settingMm, askedDial_ ? ipd::kOkMm : ipd::kFineMm);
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
        open(now);
        view_.settingMm = settingMm;
    }
    const Phase before = view_.phase;
    const bool known = std::isfinite(settingMm);
    if (known) settingAt_ = now;
    const bool noSetting = now - settingAt_ >= kNoSettingSec;
    const auto failed = [&](Failure failure, const std::string& detail) {
        view_.phase = Phase::Failed;
        view_.failure = failure;
        view_.detail = detail;
        view_.overtime = false;
        view_.progress = 0.0;
        view_.secondsLeft = 0;
        tick.cue = kCueFail;
        // (read wrong away from the middle: the next one near it, or it would only read wrong again)
        if (failure == Failure::FarOff || failure == Failure::DialAway) nearMiddle_ = true;
    };
    if (view_.phase == Phase::Prepare) {
        if (noSetting) {
            failed(Failure::NoSetting, "");
        } else if (known) {
            if (settingMm > rangeHighMm() - kStartInsideMm) view_.narrower = true;
            if (settingMm < kStartLowMm) view_.narrower = false;
            if (!inRange(settingMm, kStartInsideMm) || !(std::fabs(settingMm - stillMm_) <= kStillMm)) {
                stillMm_ = settingMm;
                stillSince_ = now;
                view_.eyesWanted = false;
            }
            wornHere_ = wornHere_ || wornNow_;
            const bool off = wornHere_ && offNow_;
            if (off) {
                if (!std::isfinite(unseenSince_)) unseenSince_ = now;
                unseenAt_ = now;
            } else if (now - unseenAt_ >= kStillSec) {
                unseenSince_ = NAN;
            }
            // In range and still, and worn, for kStillSec: it measures by itself (with the headset off, its dial turned in
            // the hand, there would be nobody to look at the dot). Only the eyes missing for kEyesSec: it says so, until
            // it starts or the dial moves (not on and off with eyes seen now and then)
            if (now - stillSince_ >= kStillSec && now - unseenAt_ >= kStillSec) {
                begin(now, kSkipAfterDialSec);
                view_.detail = "started by itself";
            } else if (off && !view_.eyesWanted && now - std::max(stillSince_, unseenSince_) >= kEyesSec) {
                view_.eyesWanted = true;
                std::fprintf(stderr, "[ipd] the dial is there (set %s mm), but the eyes aren't seen: waiting for them\n",
                             settingText(settingMm).c_str());
            }
        }
    } else if (view_.phase == Phase::Measuring) {
        const double elapsed = now - start_;
        const double usual = skipSec_ + kWindowSec;
        // The usual time running down; past it, still measuring, the time left until kTimeoutSec
        view_.overtime = elapsed >= usual;
        const double left = view_.overtime ? kTimeoutSec - elapsed : usual - elapsed;
        view_.progress = std::clamp(left / (view_.overtime ? kTimeoutSec - usual : usual), 0.0, 1.0);
        view_.secondsLeft = left > 0.0 ? static_cast<int>(std::ceil(left)) : 0;
        // Just opened with the dial out of range: Prepare at once
        const bool opened = dialDue_ && known;
        if (opened) dialDue_ = false;
        const bool out = known && !inRange(settingMm, opened ? 0.0 : -kLeaveOutsideMm);
        if (!out) {
            outSince_ = NAN;
        } else if (!std::isfinite(outSince_)) {
            outSince_ = now;
        }
        if (failNext_ != Failure::None) {
            failed(failNext_, failDetail_);
        } else if (noSetting) {
            failed(Failure::NoSetting, "");
        } else if (out && (opened || now - outSince_ >= kLeaveSec)) {
            prepare(now, settingMm, opened ? "" : "the dial left the range while measuring");
        } else if (elapsed >= kNoFramesSec && now - seenAt_ >= kNoFramesSec) {
            failed(Failure::NoCameras, framesError_.empty() ? "no new frames from the eye cameras" : framesError_);
        } else if (elapsed >= skipSec_ && !out) {
            estimator_.dropBefore(now - kWindowSec);
            last_ = estimator_.estimate(now, kWindowSec, kDotDistanceM, kSpanSec);
            if (last_.why != ipd::Why::IrisOff) {
                irisOffSince_ = NAN;
            } else if (!std::isfinite(irisOffSince_)) {
                irisOffSince_ = now;
            }
            // (asked to go near the middle it is there, also where the hand left it just past kMiddleSlackMm)
            const bool offMiddle = known && !nearMiddle_ && std::fabs(settingMm - kDialMiddleMm) > kMiddleSlackMm;
            // (past the usual time, the iris radii read wrong for kAwaySec with the dial away from the middle)
            const bool away = view_.overtime && offMiddle && std::isfinite(irisOffSince_) &&
                              now - irisOffSince_ >= kAwaySec;
            // A steady estimate the dial can't be set to, or no person's: never advised (nor kept to the dial's ends)
            const bool ready = last_.why == ipd::Why::Ready;
            const bool odd = ready && !(last_.mm >= kHumanMinMm && last_.mm <= kHumanMaxMm);
            const bool outside = ready && !(last_.mm >= kAdviseMinMm && last_.mm < kAdviseMaxMm);
            // (further from the setting than was measured right, with the dial away from the middle: the middle first)
            const bool farOff = ready && !odd && !outside && offMiddle && std::fabs(last_.mm - settingMm) > kFarOffMm;
            if (odd || outside || farOff) {
                char text[96];
                std::snprintf(text, sizeof(text), "estimate %.1f mm, set %s mm", last_.mm, settingText(settingMm).c_str());
                failed(odd ? Failure::OddValue : outside ? Failure::OutOfRange : Failure::FarOff, text);
            } else if (ready) {
                // This one's result among the wear's, and their average
                results_.push_back(last_.mm);
                nearMiddle_ = false;
                tick.cue = showAverage(settingMm);
                view_.frames[0] = last_.frames[0];
                view_.frames[1] = last_.frames[1];
                view_.halvesMm = last_.halvesMm;
                view_.spreadMm[0] = last_.spreadMm[0];
                view_.spreadMm[1] = last_.spreadMm[1];
            } else if (away || elapsed >= kTimeoutSec) {
                const Failure why = last_.why == ipd::Why::TooFew        ? Failure::TooFew
                                    : last_.why == ipd::Why::Implausible ? Failure::Implausible
                                    : away                               ? Failure::DialAway
                                                                         : Failure::Unsteady;
                char text[220];
                std::snprintf(text, sizeof(text),
                              "last estimate %.1f mm, set %s mm, frames %d/%d, halves %.2f mm, spread %.2f/%.2f mm",
                              last_.mm, settingText(settingMm).c_str(), last_.frames[0], last_.frames[1], last_.halvesMm,
                              last_.spreadMm[0], last_.spreadMm[1]);
                failed(why, text);
            }
        }
    } else if (view_.phase == Phase::Result) {
        if (guide_.update(last_, settingMm) == ipd::Say::Matched) tick.cue = ipd::kCueMatched;
        view_.okAsIs = guide_.okAsIs();
    }
    view_.matched = view_.phase == Phase::Result && settingFine(view_);
    if (view_.matched) askedDial_ = false;
    // (what the page says is kept: gone with the results, once the headset was off for kForgetSec)
    const bool keeps = view_.phase == Phase::Prepare || view_.phase == Phase::Failed;
    view_.kept = keeps && !results_.empty() ? ipd::targetMm(averageMm(results_)) : 0;
    view_.rangeHighMm = rangeHighMm() - kStartInsideMm;
    // (the numbers whenever the window had frames: also when all were left out, Why::IrisOff)
    if (before == Phase::Measuring && view_.phase != before && last_.seen[0] + last_.seen[1] > 0) {
        view_.numbers = ipd::detailText(last_);
    }
    // (just opened, the setting not known yet: no dot, the dial may be out of range)
    tick.showDot = view_.phase == Phase::Measuring && !dialDue_;
    // The line: while measuring; else for kCaptionHoldSec after what it says last changed
    if (view_.phase == Phase::Measuring) {
        captionKey_.clear();
        tick.showCaption = tick.showDot;
    } else {
        const std::string key = std::to_string(static_cast<int>(view_.phase)) + "/" +
                                std::to_string(static_cast<int>(view_.failure)) + "/" + std::to_string(view_.target) +
                                "/" + std::to_string(view_.matched) + "/" + std::to_string(view_.narrower) +
                                std::to_string(view_.eyesWanted) + "/" + settingText(settingMm);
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
    const std::string now = fill(t.ipdCaptionNowFormat, settingText(v.settingMm));
    const std::string middle = std::to_string(kDialMiddleMm);
    switch (v.phase) {
        case Phase::Closed: return "";
        // (the same words the second time too: "once more" is only clear beside the page's text)
        case Phase::Prepare:
            if (v.eyesWanted) return t.ipdPrepareEyes;
            return fill(v.narrower ? t.ipdNarrowFormat : t.ipdWidenFormat, middle) + now;
        case Phase::Measuring: return v.overtime ? t.ipdStillLookDot : t.ipdLookDot;
        case Phase::Result: return pageTitle(t, v) + now;
        case Phase::Failed: return t.ipdFailedCaption;
    }
    return "";
}

std::string pageTitle(const UiText& t, const View& v) {
    const std::string middle = std::to_string(kDialMiddleMm);
    switch (v.phase) {
        case Phase::Closed: return "";
        case Phase::Prepare:
            if (v.eyesWanted) return t.ipdPrepareEyesTitle;
            if (v.kept > 0) return fill(v.narrower ? t.ipdAgainNarrowFormat : t.ipdAgainWidenFormat, middle);
            return fill(v.narrower ? t.ipdNarrowFormat : t.ipdWidenFormat, middle);
        case Phase::Measuring: return t.ipdLookDot;
        case Phase::Result:
            if (v.matched) return v.okAsIs ? t.ipdFine : t.ipdMatched;
            return fill(t.ipdTargetFormat, std::to_string(v.target));
        case Phase::Failed: return t.ipdFailed;
    }
    return "";
}

std::string pageText(const UiText& t, const View& v) {
    const std::string middle = std::to_string(kDialMiddleMm);
    switch (v.phase) {
        case Phase::Closed: return "";
        case Phase::Prepare:
            if (v.eyesWanted) return t.ipdPrepareEyes;
            if (v.kept > 0) return fill(t.ipdAgainHowFormat, std::to_string(v.kept), middle);
            return fill(t.ipdPrepareHowFormat, middle);
        case Phase::Measuring: return v.overtime ? t.ipdStillMeasuring : t.ipdMeasuringHow;
        case Phase::Result:
            // (without the setting there is no "now" dot to follow the dial)
            if (!v.matched) return v.results.size() > 1 || !std::isfinite(v.settingMm) ? t.ipdRoughHow : t.ipdRoughTurnHow;
            // (fine up to that far from the estimate: then it isn't at the width itself, and doesn't say so)
            if (std::fabs(v.settingMm - v.target) > ipd::kMatchMm) {
                return fill(v.okAsIs ? t.ipdFineNearFormat : t.ipdMatchedNearFormat, std::to_string(v.target),
                            settingText(v.settingMm));
            }
            return fill(v.okAsIs ? t.ipdFineHowFormat : t.ipdMatchedHowFormat, std::to_string(v.target));
        case Phase::Failed: return failureText(t, v);
    }
    return "";
}

std::vector<Chip> resultChips(const UiText& t, const View& v) {
    std::vector<Chip> chips;
    const size_t count = v.results.size();
    if (v.phase != Phase::Result || count < 2) return chips;
    constexpr size_t kShown = 3;
    for (size_t i = count > kShown ? count - kShown : 0; i < count; ++i) {
        const bool thisTime = i + 1 == count && !v.fromBefore;
        chips.push_back({thisTime ? t.ipdThisTime : fill(t.ipdNthFormat, std::to_string(i + 1)), settingText(v.results[i]),
                         false});
    }
    chips.push_back({count > kShown ? fill(t.ipdAverageOfFormat, std::to_string(count)) : t.ipdAverage,
                     settingText(v.estimateMm), true});
    return chips;
}

std::string failureText(const UiText& t, const View& v) {
    switch (v.failure) {
        case Failure::NoGeometry: return t.ipdFailNoGeometry;
        case Failure::NoCameras: return t.ipdFailNoCameras;
        case Failure::NoSetting: return t.ipdFailNoSetting;
        case Failure::TooFew: return t.ipdFailTooFew;
        case Failure::Implausible: return t.ipdFailImplausible;
        case Failure::FarOff:
        case Failure::DialAway: return fill(t.ipdFailFarOffFormat, std::to_string(kDialMiddleMm));
        case Failure::OutOfRange: return t.ipdFailOutOfRange;
        case Failure::OddValue: return t.ipdFailOddValue;
        case Failure::None:
        case Failure::Unsteady: break;
    }
    return t.ipdFailUnsteady;
}

std::string logLine(const View& v) {
    char text[420];
    std::string line;
    switch (v.phase) {
        case Phase::Closed: return "closed";
        case Phase::Prepare:
            // Why it waits for the dial (none: it had not begun), and what it waits for
            std::snprintf(text, sizeof(text), "waiting for the dial: set %s mm, to %d mm (starts at %.1f-%.1f)",
                          settingText(v.settingMm).c_str(), kDialMiddleMm, kStartLowMm, v.rangeHighMm);
            line = text;
            if (!v.detail.empty()) line += "; " + v.detail;
            break;
        case Phase::Measuring:
            line = "measuring: set " + settingText(v.settingMm) + " mm";
            if (!v.detail.empty()) line += "; " + v.detail;
            break;
        case Phase::Result:
            // The average, the results it is over, and this press's own (the last of them) or that there is none
            std::snprintf(text, sizeof(text), "set it to %d (%s; average %.1f mm of %zu [", v.target,
                          v.okAsIs ? "fine as set" : "advised", v.estimateMm, v.results.size());
            line = text;
            for (size_t i = 0; i < v.results.size(); ++i) {
                std::snprintf(text, sizeof(text), "%s%.1f", i == 0 ? "" : " ", v.results[i]);
                line += text;
            }
            line += "], set " + settingText(v.settingMm) + " mm; ";
            if (v.fromBefore) {
                line += "back to it, nothing measured)";
            } else {
                std::snprintf(text, sizeof(text), "this one %.1f mm, frames %d/%d, halves %.2f mm, spread %.2f/%.2f mm)",
                              v.results.empty() ? NAN : v.results.back(), v.frames[0], v.frames[1], v.halvesMm,
                              v.spreadMm[0], v.spreadMm[1]);
                line += text;
            }
            break;
        case Phase::Failed:
            line = std::string("couldn't measure: ") + failureName(v.failure) + (v.detail.empty() ? "" : ": " + v.detail);
            break;
    }
    if (v.kept > 0) line += "; the earlier result kept (" + std::to_string(v.kept) + ")";
    return v.numbers.empty() ? line : line + "; " + v.numbers;
}

}  // namespace ipd_screen

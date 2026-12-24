// "Guest eye test": the steps and their timing, the scores, the record's files, the owner's files and the sessions'
// folders.
#include "guest_test.h"

#include "file_io.h"
#include "json.h"
#include "panel.h"

#include <dirent.h>
#include <fcntl.h>
#include <ftw.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <sstream>

namespace guest_test {

const char* const kPlaceNames[kPlaces] = {"center",  "left",       "right",    "up",       "down",
                                          "up_left", "down_right", "up_right", "down_left"};

namespace {

/**
 * The median of some numbers (NaN for none).
 * @param values the numbers (reordered)
 * @return the median
 */
double median(std::vector<double>& values) {
    if (values.empty()) return NAN;
    std::sort(values.begin(), values.end());
    const size_t n = values.size();
    return n % 2 == 1 ? values[n / 2] : (values[n / 2 - 1] + values[n / 2]) / 2;
}

/**
 * A number as JSON: null for NaN.
 * @param value the number
 * @return the value
 */
JsonValue number(double value) {
    return std::isfinite(value) ? JsonValue::makeNumber(value) : JsonValue::makeNull();
}

/**
 * An empty JSON object.
 * @return it
 */
JsonValue object() {
    JsonValue v;
    v.type = JsonValue::Type::Object;
    return v;
}

/**
 * A number for a CSV cell or info.txt ("" for NaN).
 * @param value the number
 * @param format its printf format
 * @return the text
 */
std::string cell(double value, const char* format = "%.6f") {
    if (!std::isfinite(value)) return "";
    char text[64];
    std::snprintf(text, sizeof(text), format, value);
    return text;
}

/**
 * Append one round of the nine dots.
 * @param out the plan
 * @param block its block
 * @param round its number in the block
 * @param reverse the other way round (from the last dot to the centre)
 */
void addRound(std::vector<Step>& out, Block block, int round, bool reverse) {
    for (int i = 0; i < kPlaces; ++i) {
        const int p = reverse ? kPlaces - 1 - i : i;
        const gaze_measure::Position& at = gaze_measure::kPositions[p];
        out.push_back({StepKind::Dot, block, round, p, kDotSec, at.yawDeg, at.pitchDeg});
    }
}

/**
 * The plan.
 * @param reseat with the re-seat round
 * @return the steps
 */
std::vector<Step> makeSteps(bool reseat) {
    std::vector<Step> out;
    out.push_back({StepKind::Settle, Block::Settle, 0, 0, kSettleSec, 0.0, 0.0});
    // Fitting: the order alternates, so a drift over the block and a dot's own offset can be told apart
    for (int r = 1; r <= kFitRounds; ++r) addRound(out, Block::Fit, r, r % 2 == 0);
    out.push_back({StepKind::Rest, Block::Lids, 0, 0, kLidsHowSec, 0.0, 0.0});
    for (int p : kLidPlaces) {
        const gaze_measure::Position& at = gaze_measure::kPositions[p];
        out.push_back({StepKind::Dot, Block::Lids, 0, p, kLookSec, at.yawDeg, at.pitchDeg});
        out.push_back({StepKind::Squint, Block::Lids, 0, p, kHoldSec, at.yawDeg, at.pitchDeg});
        out.push_back({StepKind::Reopen, Block::Lids, 0, p, kReopenSec, at.yawDeg, at.pitchDeg});
        out.push_back({StepKind::Half, Block::Lids, 0, p, kHoldSec, at.yawDeg, at.pitchDeg});
        out.push_back({StepKind::Reopen, Block::Lids, 0, p, kReopenSec, at.yawDeg, at.pitchDeg});
    }
    out.push_back({StepKind::Blink, Block::Lids, 0, 0, kBlinkSec, 0.0, 0.0});
    out.push_back({StepKind::Rest, Block::Test, 0, 0, kRestSec, 0.0, 0.0});
    // Held out: the other way from the fit block's first round
    for (int r = 1; r <= kTestRounds; ++r) addRound(out, Block::Test, r, r % 2 == 1);
    if (reseat) {
        out.push_back({StepKind::Reseat, Block::Reseat, 0, -1, kReseatMinSec, 0.0, 0.0});
        addRound(out, Block::Reseat, 1, false);
    }
    return out;
}

/**
 * Which look a step's eyes are in.
 * @param kind the step's kind
 * @param look where to write it
 * @return false for a step whose pupils aren't counted (the start, a rest, a re-seat)
 */
bool lookOf(StepKind kind, Look& look) {
    switch (kind) {
        case StepKind::Dot:
        case StepKind::Reopen: look = Look::Open; return true;
        case StepKind::Squint: look = Look::Squint; return true;
        case StepKind::Half: look = Look::Half; return true;
        case StepKind::Blink: look = Look::Blink; return true;
        default: return false;
    }
}

/**
 * A source's round: its dots against their places.
 * @param plan the steps
 * @param scores the steps' numbers
 * @param first the round's first step
 * @param which the source
 * @return the numbers
 */
RoundSource roundOf(const std::vector<Step>& plan, const std::vector<StepScore>& scores, size_t first,
                    SourceStep StepScore::*which) {
    RoundSource out;
    std::vector<double> errors;
    double sx = 0.0;
    double sy = 0.0;
    for (size_t i = first; i < first + kPlaces && i < plan.size(); ++i) {
        const SourceStep& s = scores[i].*which;
        if (!s.counts()) continue;
        double target[2];
        gaze_measure::targetGaze(gaze_measure::kPositions[plan[i].place], target);
        const double at[2] = {s.x, s.y};
        errors.push_back(gaze_measure::angleBetween(at, target));
        sx += s.x - target[0];
        sy += s.y - target[1];
    }
    if (static_cast<int>(errors.size()) < kMinDots) return out;
    out.dots = static_cast<int>(errors.size());
    out.dx = sx / out.dots;
    out.dy = sy / out.dots;
    out.error = median(errors);
    return out;
}

/**
 * The mean error of a block's rounds that count for a source.
 * @param rounds the rounds
 * @param block the block
 * @param which the source
 * @return degrees (NaN with none)
 */
double blockMean(const std::vector<RoundScore>& rounds, Block block, RoundSource RoundScore::*which) {
    double sum = 0.0;
    int n = 0;
    for (const RoundScore& r : rounds) {
        if (r.block != block || !(r.*which).counts()) continue;
        sum += (r.*which).error;
        ++n;
    }
    return n > 0 ? sum / n : NAN;
}

/** A source for the guest's own maps: its step medians scaled to about -1..1 over the dots (Q9's numbers of a size). */
enum class OwnSource { Valve, Left, Right };

/**
 * A source's numbers at a step, scaled for its map (Valve: degrees / 20; a pupil: (px - 200) / 100).
 * @param st the step's numbers
 * @param source which
 * @param out the two numbers
 * @return false if the source doesn't count at that step
 */
bool ownInput(const StepScore& st, OwnSource source, double out[2]) {
    if (source == OwnSource::Valve) {
        if (!st.valve.counts()) return false;
        out[0] = st.valve.x / 20.0;
        out[1] = st.valve.y / 20.0;
    } else {
        const SourceStep& p = st.pupilPx[source == OwnSource::Left ? 0 : 1];
        if (!p.counts()) return false;
        out[0] = (p.x - 200.0) / 100.0;
        out[1] = (p.y - 200.0) / 100.0;
    }
    return std::isfinite(out[0]) && std::isfinite(out[1]);
}

/**
 * Q9's six terms of a point.
 * @param in the two numbers
 * @param out 1, u, v, u^2, uv, v^2
 */
void q9Terms(const double in[2], double out[6]) {
    out[0] = 1.0;
    out[1] = in[0];
    out[2] = in[1];
    out[3] = in[0] * in[0];
    out[4] = in[0] * in[1];
    out[5] = in[1] * in[1];
}

/**
 * Least squares of a Q9 map (both axes) through the normal equations, partial pivoting.
 * @param in the points
 * @param target where each should map (degrees)
 * @param coef the map: coef[k][axis]
 * @return false if the points don't fix it (too few, or along a line)
 */
bool fitQ9(const std::vector<std::array<double, 2>>& in, const std::vector<std::array<double, 2>>& target,
           double coef[6][2]) {
    double a[6][8] = {};
    for (size_t i = 0; i < in.size(); ++i) {
        double t[6];
        q9Terms(in[i].data(), t);
        for (int r = 0; r < 6; ++r) {
            for (int c = 0; c < 6; ++c) a[r][c] += t[r] * t[c];
            a[r][6] += t[r] * target[i][0];
            a[r][7] += t[r] * target[i][1];
        }
    }
    for (int col = 0; col < 6; ++col) {
        int pivot = col;
        for (int r = col + 1; r < 6; ++r) {
            if (std::fabs(a[r][col]) > std::fabs(a[pivot][col])) pivot = r;
        }
        if (std::fabs(a[pivot][col]) < 1e-9) return false;
        if (pivot != col) {
            for (int c = 0; c < 8; ++c) std::swap(a[col][c], a[pivot][c]);
        }
        for (int r = 0; r < 6; ++r) {
            if (r == col) continue;
            const double f = a[r][col] / a[col][col];
            for (int c = col; c < 8; ++c) a[r][c] -= f * a[col][c];
        }
    }
    for (int k = 0; k < 6; ++k) {
        coef[k][0] = a[k][6] / a[k][k];
        coef[k][1] = a[k][7] / a[k][k];
    }
    return true;
}

/**
 * A point through a Q9 map.
 * @param coef the map
 * @param in the two numbers
 * @param out yaw, pitch (degrees)
 */
void applyQ9(const double coef[6][2], const double in[2], double out[2]) {
    double t[6];
    q9Terms(in, t);
    out[0] = 0.0;
    out[1] = 0.0;
    for (int k = 0; k < 6; ++k) {
        out[0] += coef[k][0] * t[k];
        out[1] += coef[k][1] * t[k];
    }
}

/** A source's own map, fitted. */
struct OwnMap {
    bool ok = false;
    double coef[6][2] = {};
};

/**
 * Fit a source's own map on the fit rounds' dot steps that count.
 * @param plan the steps
 * @param steps their numbers
 * @param source which
 * @param score where the fit's numbers go
 * @return the map (not ok below kOwnMinPlaces places, or when it can't be fitted)
 */
OwnMap fitOwn(const std::vector<Step>& plan, const std::vector<StepScore>& steps, OwnSource source, OwnScore& score) {
    OwnMap map;
    std::vector<std::array<double, 2>> in;
    std::vector<std::array<double, 2>> target;
    bool placeSeen[kPlaces] = {};
    for (size_t i = 0; i < plan.size() && i < steps.size(); ++i) {
        const Step& s = plan[i];
        if (s.kind != StepKind::Dot || s.block != Block::Fit || s.place < 0 || s.place >= kPlaces) continue;
        double v[2];
        if (!ownInput(steps[i], source, v)) continue;
        double t[2];
        gaze_measure::targetGaze(gaze_measure::kPositions[s.place], t);
        in.push_back({v[0], v[1]});
        target.push_back({t[0], t[1]});
        placeSeen[s.place] = true;
    }
    score.fitSteps = static_cast<int>(in.size());
    score.fitPlaces = static_cast<int>(std::count(placeSeen, placeSeen + kPlaces, true));
    if (score.fitPlaces < kOwnMinPlaces || !fitQ9(in, target, map.coef)) return map;
    double sum = 0.0;
    for (size_t i = 0; i < in.size(); ++i) {
        double at[2];
        applyQ9(map.coef, in[i].data(), at);
        sum += (at[0] - target[i][0]) * (at[0] - target[i][0]) + (at[1] - target[i][1]) * (at[1] - target[i][1]);
    }
    score.fitRms = std::sqrt(sum / static_cast<double>(in.size()));
    map.ok = true;
    return map;
}

/**
 * Score own maps on the held-out rounds: a round's error is the median of its dots' angles (with kMinDots of them),
 * the score the mean of the rounds'. With several maps (both eyes) a dot's direction is the mean of theirs, and it
 * counts only where every source counts.
 * @param plan the steps
 * @param steps their numbers
 * @param sources the sources...
 * @param maps ...and their maps (all ok)
 * @param score where the numbers go
 */
void testOwn(const std::vector<Step>& plan, const std::vector<StepScore>& steps, const std::vector<OwnSource>& sources,
             const std::vector<const OwnMap*>& maps, OwnScore& score) {
    for (const OwnMap* m : maps) {
        if (m == nullptr || !m->ok) return;
    }
    double sum = 0.0;
    for (size_t i = 0; i < plan.size(); ++i) {
        const Step& first = plan[i];
        if (first.kind != StepKind::Dot || first.block != Block::Test || first.round <= 0) continue;
        if (i > 0 && plan[i - 1].kind == StepKind::Dot && plan[i - 1].block == first.block &&
            plan[i - 1].round == first.round) {
            continue;
        }
        std::vector<double> errors;
        for (size_t j = i; j < i + kPlaces && j < plan.size() && j < steps.size(); ++j) {
            const Step& s = plan[j];
            if (s.kind != StepKind::Dot || s.block != first.block || s.round != first.round || s.place < 0) break;
            double at[2] = {0.0, 0.0};
            bool all = true;
            for (size_t k = 0; k < sources.size() && all; ++k) {
                double v[2];
                double out[2];
                all = ownInput(steps[j], sources[k], v);
                if (!all) break;
                applyQ9(maps[k]->coef, v, out);
                at[0] += out[0] / static_cast<double>(sources.size());
                at[1] += out[1] / static_cast<double>(sources.size());
            }
            if (!all) continue;
            double target[2];
            gaze_measure::targetGaze(gaze_measure::kPositions[s.place], target);
            errors.push_back(gaze_measure::angleBetween(at, target));
        }
        if (static_cast<int>(errors.size()) < kMinDots) continue;
        sum += median(errors);
        ++score.testRounds;
    }
    if (score.testRounds > 0) score.test = sum / score.testRounds;
}

/**
 * The guest's own maps for Valve's gaze and each eye camera's pupil, and their held-out scores.
 * @param plan the steps
 * @param result the scores so far (its steps), and where the own scores go
 */
void scoreOwn(const std::vector<Step>& plan, Result& result) {
    const OwnMap valve = fitOwn(plan, result.steps, OwnSource::Valve, result.ownValve);
    const OwnMap left = fitOwn(plan, result.steps, OwnSource::Left, result.ownEye[0]);
    const OwnMap right = fitOwn(plan, result.steps, OwnSource::Right, result.ownEye[1]);
    testOwn(plan, result.steps, {OwnSource::Valve}, {&valve}, result.ownValve);
    testOwn(plan, result.steps, {OwnSource::Left}, {&left}, result.ownEye[0]);
    testOwn(plan, result.steps, {OwnSource::Right}, {&right}, result.ownEye[1]);
    result.ownCamera.fitSteps = std::min(result.ownEye[0].fitSteps, result.ownEye[1].fitSteps);
    result.ownCamera.fitPlaces = std::min(result.ownEye[0].fitPlaces, result.ownEye[1].fitPlaces);
    testOwn(plan, result.steps, {OwnSource::Left, OwnSource::Right}, {&left, &right}, result.ownCamera);
}

JsonValue ownJson(const OwnScore& s) {
    JsonValue v = object();
    v.set("fit_steps", JsonValue::makeNumber(s.fitSteps, true));
    v.set("fit_places", JsonValue::makeNumber(s.fitPlaces, true));
    v.set("fit_rms_deg", number(s.fitRms));
    v.set("test_rounds", JsonValue::makeNumber(s.testRounds, true));
    v.set("test_deg", number(s.test));
    return v;
}

JsonValue pixelJson(const SourceStep& s) {
    JsonValue v = object();
    v.set("n", JsonValue::makeNumber(s.n, true));
    v.set("x_px", number(s.x));
    v.set("y_px", number(s.y));
    return v;
}

JsonValue sourceJson(const SourceStep& s) {
    JsonValue v = object();
    v.set("n", JsonValue::makeNumber(s.n, true));
    v.set("x_deg", number(s.x));
    v.set("y_deg", number(s.y));
    v.set("counts", JsonValue::makeBool(s.counts()));
    return v;
}

JsonValue seenJson(const PupilSeen& s) {
    JsonValue v = object();
    v.set("counted", JsonValue::makeNumber(s.counted, true));
    v.set("with_raw", JsonValue::makeNumber(s.samples, true));
    v.set("pupil_left", number(s.share(0)));
    v.set("pupil_right", number(s.share(1)));
    v.set("valve_usable", number(s.usableShare()));
    return v;
}

JsonValue roundJson(const RoundSource& s) {
    JsonValue v = object();
    v.set("dots", JsonValue::makeNumber(s.dots, true));
    v.set("error_deg", number(s.error));
    v.set("dx_deg", number(s.dx));
    v.set("dy_deg", number(s.dy));
    v.set("counts", JsonValue::makeBool(s.counts()));
    return v;
}

/**
 * The eye server's times of a step's first and last samples.
 * @param rows the samples
 * @param step the step
 * @param first where to write the first's
 * @param last ...the last's
 * @param count ...how many
 */
void sampleTimes(const std::vector<Row>& rows, int step, double& first, double& last, int& count) {
    first = NAN;
    last = NAN;
    count = 0;
    for (const Row& row : rows) {
        if (row.step != step) continue;
        if (count == 0) first = row.sample.time;
        last = row.sample.time;
        ++count;
    }
}

/**
 * The local time of a Unix time.
 * @param when the time
 * @param zone with the offset (" +0900")
 * @return "YYYY-MM-DD HH:MM:SS"
 */
std::string localTime(double when, bool zone) {
    const std::time_t t = static_cast<std::time_t>(when);
    std::tm tm {};
    localtime_r(&t, &tm);
    char text[64];
    std::strftime(text, sizeof(text), zone ? "%Y-%m-%d %H:%M:%S %z" : "%Y-%m-%d %H:%M:%S", &tm);
    return text;
}

/**
 * A folder's name part for a time.
 * @param when the time
 * @return "YYYY-MM-DD_HH-MM-SS"
 */
std::string stamp(double when) {
    const std::time_t t = static_cast<std::time_t>(when);
    std::tm tm {};
    localtime_r(&t, &tm);
    char text[32];
    std::strftime(text, sizeof(text), "%Y-%m-%d_%H-%M-%S", &tm);
    return text;
}

/**
 * Make a folder and the folders above it.
 * @param path the folder
 * @return true if it is there
 */
bool makeDirs(const std::string& path) {
    if (path.empty()) return false;
    struct stat st {};
    if (::stat(path.c_str(), &st) == 0) return S_ISDIR(st.st_mode);
    const size_t slash = path.find_last_of('/');
    if (slash != std::string::npos && slash > 0 && !makeDirs(path.substr(0, slash))) return false;
    return ::mkdir(path.c_str(), 0700) == 0 || errno == EEXIST;
}

/**
 * Whether a path is a folder of its own (not a link).
 * @param path the path
 * @return true if so
 */
bool isRealDir(const std::string& path) {
    struct stat st {};
    return ::lstat(path.c_str(), &st) == 0 && S_ISDIR(st.st_mode);
}

/**
 * The names in a folder (not "." and "..").
 * @param dir the folder
 * @return them, sorted
 */
std::vector<std::string> names(const std::string& dir) {
    std::vector<std::string> out;
    DIR* d = ::opendir(dir.c_str());
    if (d == nullptr) return out;
    while (const dirent* e = ::readdir(d)) {
        const std::string name = e->d_name;
        if (name != "." && name != "..") out.push_back(name);
    }
    ::closedir(d);
    std::sort(out.begin(), out.end());
    return out;
}

/**
 * Whether text holds a "YYYY-MM-DD_HH-MM-SS" stamp at a place.
 * @param text the text
 * @param at where it starts
 * @return true if so
 */
bool stampAt(const std::string& text, size_t at) {
    static const char kPattern[] = "dddd-dd-dd_dd-dd-dd";
    if (text.size() < at + sizeof(kPattern) - 1) return false;
    for (size_t i = 0; i + 1 < sizeof(kPattern); ++i) {
        const char c = text[at + i];
        if (kPattern[i] == 'd' ? (c < '0' || c > '9') : c != kPattern[i]) return false;
    }
    return true;
}

long long gTreeBytes = 0;

/**
 * nftw's callback for folderBytes.
 */
int addBytes(const char*, const struct stat* st, int type, struct FTW*) {
    if (type == FTW_F) gTreeBytes += st->st_size;
    return 0;
}

/**
 * The size of the regular files in a folder (links not followed).
 * @param path the folder
 * @return bytes
 */
long long folderBytes(const std::string& path) {
    gTreeBytes = 0;
    ::nftw(path.c_str(), addBytes, 16, FTW_PHYS);
    return gTreeBytes;
}

/**
 * nftw's callback for removeSession: everything, the deepest first.
 */
int removeOne(const char* path, const struct stat*, int type, struct FTW*) {
    const int rc = type == FTW_DP ? ::rmdir(path) : ::unlink(path);
    return rc == 0 ? 0 : errno;
}

/**
 * A line of info.txt's key and value.
 * @param out the text
 * @param key the key
 * @param value its value (line ends left out)
 */
void line(std::ostringstream& out, const char* key, const std::string& value) {
    std::string clean;
    for (char c : value) clean += (c == '\n' || c == '\r') ? ' ' : c;
    out << key << "=" << clean << "\n";
}

}  // namespace

bool allowedWhileHeld(PanelAction action) {
    switch (action) {
        // Nothing, the tabs, quitting
        case PanelAction::None:
        case PanelAction::Tab:
        case PanelAction::Quit:
        // The guest eye test itself
        case PanelAction::GuestOpen:
        case PanelAction::GuestClose:
        case PanelAction::GuestReseat:
        case PanelAction::GuestHandOver:
        case PanelAction::GuestAgree:
        case PanelAction::GuestDecline:
        case PanelAction::GuestStop:
        case PanelAction::GuestDelete:
        case PanelAction::GuestDeleteCancel:
        case PanelAction::GuestDeleteConfirm:
        case PanelAction::GuestReleaseAsk:
        case PanelAction::GuestReleaseCancel:
        case PanelAction::GuestReleaseConfirm:
        // Sub-tabs, scrolling, pages opened and closed (panel.json waits for the hold's end)
        case PanelAction::LidsPage:
        case PanelAction::GazePage:
        case PanelAction::OutputPage:
        case PanelAction::AdvancedPage:
        case PanelAction::AdvancedScroll:
        case PanelAction::FitDetails:
        case PanelAction::FitDetailsPage:
        case PanelAction::FitHelp:
        case PanelAction::FitMenu:
        case PanelAction::GazeSourcePick:
        case PanelAction::HistoryOpen:
        case PanelAction::HistoryClose:
        case PanelAction::HistoryRow:
        case PanelAction::HistoryScroll:
        case PanelAction::DiagOpen:
        case PanelAction::DiagClose:
        case PanelAction::RecordOpen:
        case PanelAction::RecordsAll:
        case PanelAction::RecordBack:
        case PanelAction::AppsOpen:
        case PanelAction::AppsClose:
        case PanelAction::AppsMenu:
        case PanelAction::AppsScroll:
        case PanelAction::AppsCancel:
        case PanelAction::PreviewOpen:
        case PanelAction::PreviewClose:
        case PanelAction::PreviewSource:
        case PanelAction::PreviewMirror:
        case PanelAction::PreviewCamera:
        case PanelAction::PreviewMark:
        case PanelAction::PreviewFreeze:
        case PanelAction::CameraViewOpen:
        case PanelAction::CameraViewClose:
        case PanelAction::IntroClose:
        case PanelAction::IntroTry:
        // Closing and cancelling
        case PanelAction::KeypadCancel:
        case PanelAction::ExtraCancel:
        case PanelAction::ExtraDeleteCancel:
        case PanelAction::ExtraRowDeleteCancel:
        case PanelAction::DataDeleteCancel:
        case PanelAction::ContribClose:
        case PanelAction::ContribDeleteCancel:
        case PanelAction::MeasureClose:
        case PanelAction::SlipClose:
        case PanelAction::ReseatClose:
        case PanelAction::PromptNo:
        case PanelAction::UserCalibLater:
        case PanelAction::UpdateCancel:
        case PanelAction::UpdateDismiss:
        case PanelAction::EyecamBack: return true;
        default: return false;
    }
}

const std::vector<Step>& steps(bool reseat) {
    static const std::vector<Step> with = makeSteps(true);
    static const std::vector<Step> without = makeSteps(false);
    return reseat ? with : without;
}

double maxRunSec(bool reseat) {
    double sum = 0.0;
    for (const Step& s : steps(reseat)) sum += s.kind == StepKind::Reseat ? kReseatMaxSec : s.seconds;
    return sum;
}

double plannedSec(bool reseat) {
    double sum = 0.0;
    for (const Step& s : steps(reseat)) sum += s.seconds;
    return sum;
}

double settleSec(const Step& step) {
    switch (step.kind) {
        case StepKind::Settle: return 10.0;
        case StepKind::Dot: return step.block == Block::Lids ? 0.6 : 0.8;
        case StepKind::Squint:
        case StepKind::Half: return 1.7;  // the spoken cue takes about 2 s of the 4 s
        case StepKind::Reopen: return 0.5;
        case StepKind::Blink: return 0.0;
        case StepKind::Rest:
        case StepKind::Reseat: return INFINITY;
    }
    return INFINITY;
}

const char* kindName(StepKind kind) {
    switch (kind) {
        case StepKind::Settle: return "settle";
        case StepKind::Rest: return "rest";
        case StepKind::Dot: return "dot";
        case StepKind::Squint: return "squint";
        case StepKind::Half: return "half";
        case StepKind::Reopen: return "reopen";
        case StepKind::Blink: return "blink";
        case StepKind::Reseat: return "reseat";
    }
    return "dot";
}

const char* blockName(Block block) {
    switch (block) {
        case Block::Settle: return "settle";
        case Block::Fit: return "fit";
        case Block::Lids: return "lids";
        case Block::Test: return "test";
        case Block::Reseat: return "reseat";
    }
    return "fit";
}

std::string stepName(const std::vector<Step>& plan, int index) {
    if (index < 0 || index >= static_cast<int>(plan.size())) return "";
    const Step& s = plan[index];
    const std::string place = s.place >= 0 && s.place < kPlaces ? kPlaceNames[s.place] : "";
    switch (s.kind) {
        case StepKind::Settle: return "settle";
        case StepKind::Reseat: return "reseat";
        case StepKind::Rest: return std::string("rest_") + blockName(s.block);
        case StepKind::Blink: return "lids_blink";
        case StepKind::Dot:
            if (s.block == Block::Lids) return "lids_" + place + "_look";
            return std::string(blockName(s.block)) + "_" + std::to_string(s.round) + "_" + place;
        case StepKind::Squint: return "lids_" + place + "_squint";
        case StepKind::Half: return "lids_" + place + "_half";
        case StepKind::Reopen: {
            // The first reopen after the squint, the second after the half-close
            const bool afterHalf = index > 0 && plan[index - 1].kind == StepKind::Half;
            return "lids_" + place + (afterHalf ? "_open2" : "_open1");
        }
    }
    return "";
}

std::string instruction(const UiText& t, const Step& step, bool waiting) {
    switch (step.kind) {
        case StepKind::Settle: return t.guestSettle;
        case StepKind::Rest: return step.block == Block::Lids ? t.guestLidsHow : t.guestRest;
        case StepKind::Dot: return t.slipLook;
        case StepKind::Squint: return t.guestSquint;
        case StepKind::Half: return t.guestHalf;
        case StepKind::Reopen: return t.guestReopen;
        case StepKind::Blink: return t.guestBlink;
        case StepKind::Reseat: return waiting ? t.reseatBack : t.reseatOff;
    }
    return t.slipLook;
}

std::string cueKey(const std::vector<Step>& plan, int index) {
    if (index < 0 || index >= static_cast<int>(plan.size())) return "";
    const Step& s = plan[index];
    switch (s.kind) {
        case StepKind::Settle: return "settle";
        case StepKind::Rest: return s.block == Block::Lids ? "lids" : "rest";
        case StepKind::Squint: return "squint";
        case StepKind::Half: return "half";
        case StepKind::Reopen: return "open";
        case StepKind::Blink: return "blink";
        case StepKind::Reseat: return "reseat";
        case StepKind::Dot: {
            // A round's (or the eyelid block's) first dot after something else: "look"; the next dots: "dot"
            const bool first = index == 0 || plan[index - 1].kind != StepKind::Dot ||
                               plan[index - 1].block != s.block || plan[index - 1].round != s.round;
            return first || s.block == Block::Lids ? "look" : "dot";
        }
    }
    return "";
}

const char* endCue(bool done) {
    return done ? "done" : "stopped";
}

std::string formatOne(const char* format, const std::string& value) {
    const std::string text = format;
    const size_t at = text.find("%s");
    if (at == std::string::npos) return text;
    return text.substr(0, at) + value + text.substr(at + 2);
}

std::string voiceDir() {
    const char* xdg = std::getenv("XDG_DATA_HOME");
    std::string base;
    if (xdg != nullptr && xdg[0] == '/') {
        base = xdg;
    } else {
        const char* home = std::getenv("HOME");
        base = std::string(home != nullptr ? home : ".") + "/.local/share";
    }
    return base + "/frameeyeosc/guest-voice";
}

std::string defaultDir() {
    const char* xdg = std::getenv("XDG_STATE_HOME");
    std::string base;
    if (xdg != nullptr && xdg[0] == '/') {
        base = xdg;
    } else {
        const char* home = std::getenv("HOME");
        base = std::string(home != nullptr ? home : ".") + "/.local/state";
    }
    return base + "/frameeyeosc/" + kFolderName;
}

// --- scores ---------------------------------------------------------------------------------------------------------

Result score(const std::vector<Step>& plan, const std::vector<Row>& rows) {
    Result result;
    const size_t n = plan.size();
    result.steps.resize(n);
    std::vector<std::vector<double>> vx(n), vy(n), cx(n), cy(n);
    // Each eye camera's pupil (px) in the counted samples with a pupil there, for the guest's own maps
    std::vector<std::vector<double>> px[2] = {std::vector<std::vector<double>>(n), std::vector<std::vector<double>>(n)};
    std::vector<std::vector<double>> py[2] = {std::vector<std::vector<double>>(n), std::vector<std::vector<double>>(n)};
    for (const Row& row : rows) {
        if (row.sample.mapped) result.mapped = true;
        if (!row.counted || row.step < 0 || row.step >= static_cast<int>(n)) continue;
        const gaze_measure::Sample& s = row.sample;
        StepScore& st = result.steps[row.step];
        ++st.seen.counted;
        if (s.usable) ++st.seen.usable;
        if (s.raw.has) {
            ++st.seen.samples;
            for (int eye = 0; eye < 2; ++eye) {
                const gaze_measure::RawEye& e = s.raw.eye[eye];
                if (e.pupil) ++st.seen.seen[eye];
                if (e.pupil && std::isfinite(e.pupilX) && std::isfinite(e.pupilY)) {
                    px[eye][row.step].push_back(e.pupilX);
                    py[eye][row.step].push_back(e.pupilY);
                }
            }
        }
        // Valve with both eyes open enough and not held; the camera source also only from both eyes, not easing
        if (!s.usable || s.valveHeld) continue;
        vx[row.step].push_back(s.valve[0] * 45.0);
        vy[row.step].push_back(s.valve[1] * 45.0);
        if (s.pupilState == gaze_measure::PupilState::Pupil && !s.pupilBlending) {
            cx[row.step].push_back(s.pupil[0] * 45.0);
            cy[row.step].push_back(s.pupil[1] * 45.0);
        }
    }
    for (size_t i = 0; i < n; ++i) {
        StepScore& st = result.steps[i];
        st.valve.n = static_cast<int>(vx[i].size());
        st.valve.x = median(vx[i]);
        st.valve.y = median(vy[i]);
        st.camera.n = static_cast<int>(cx[i].size());
        st.camera.x = median(cx[i]);
        st.camera.y = median(cy[i]);
        for (int eye = 0; eye < 2; ++eye) {
            st.pupilPx[eye].n = static_cast<int>(px[eye][i].size());
            st.pupilPx[eye].x = median(px[eye][i]);
            st.pupilPx[eye].y = median(py[eye][i]);
        }
        Look look;
        if (lookOf(plan[i].kind, look)) {
            PupilSeen& to = result.looks[static_cast<int>(look)];
            to.samples += st.seen.samples;
            to.seen[0] += st.seen.seen[0];
            to.seen[1] += st.seen.seen[1];
            to.usable += st.seen.usable;
            to.counted += st.seen.counted;
        }
    }
    // The rounds: each run of nine dots of a round block
    for (size_t i = 0; i < n; ++i) {
        const Step& s = plan[i];
        if (s.kind != StepKind::Dot || s.block == Block::Lids || s.round <= 0) continue;
        if (i > 0 && plan[i - 1].kind == StepKind::Dot && plan[i - 1].block == s.block && plan[i - 1].round == s.round) {
            continue;
        }
        RoundScore r;
        r.block = s.block;
        r.round = s.round;
        r.valve = roundOf(plan, result.steps, i, &StepScore::valve);
        r.camera = roundOf(plan, result.steps, i, &StepScore::camera);
        result.rounds.push_back(r);
    }
    result.valveFit = blockMean(result.rounds, Block::Fit, &RoundScore::valve);
    result.cameraFit = blockMean(result.rounds, Block::Fit, &RoundScore::camera);
    result.valveTest = blockMean(result.rounds, Block::Test, &RoundScore::valve);
    result.cameraTest = blockMean(result.rounds, Block::Test, &RoundScore::camera);
    scoreOwn(plan, result);
    result.missing = gaze_measure::missingOf(rows);
    return result;
}

// --- the session ----------------------------------------------------------------------------------------------------

void Session::start(double now, double unixNow, bool reseat, bool eyeball) {
    view_ = View();
    view_.phase = Phase::Running;
    view_.reseat = reseat;
    view_.result.eyeball = eyeball;
    eyeball_ = eyeball;
    view_.startUnix = unixNow;
    rows_.clear();
    rows_.reserve(30000);
    const size_t n = plan().size();
    shownAt_.assign(n, NAN);
    shownUnix_.assign(n, NAN);
    start_ = now;
    lastSample_ = now;
    usableSince_ = NAN;
    lastUsable_ = NAN;
    reseatOff_ = NAN;
    ended_ = false;
}

void Session::show(int step, double now, double unixNow) {
    view_.step = step;
    view_.stepsDone = step;
    shownAt_[step] = now;
    shownUnix_[step] = unixNow;
}

void Session::end(Phase phase, double unixNow) {
    view_.phase = phase;
    view_.endUnix = unixNow;
    view_.waiting = false;
    view_.result = score(plan(), rows_);
    view_.result.eyeball = eyeball_;
    ended_ = true;
}

void Session::stop(double unixNow) {
    if (!active()) return;
    end(Phase::Stopped, unixNow);
}

Tick Session::tick(double now, double unixNow) {
    Tick tick;
    if (!active()) {
        if (ended_) {
            tick.ended = true;
            ended_ = false;
        }
        return tick;
    }
    const std::vector<Step>& all = plan();
    const int count = static_cast<int>(all.size());
    if (view_.step < 0) {
        show(0, now, unixNow);
        tick.changed = true;
    }
    const auto finish = [&](Phase phase) {
        end(phase, unixNow);
        ended_ = false;
        tick.ended = true;
        return tick;
    };
    if (now - lastSample_ > kGapSec) usableSince_ = NAN;
    const int k = view_.step;
    const Step& s = all[k];
    // No samples for a while: frameeyeosc stopped, or the eyes aren't tracked (the start waits longer, a re-seat never)
    const double noData = s.kind == StepKind::Settle ? kNoDataSettleSec : kNoDataSec;
    if (s.kind != StepKind::Reseat && now - lastSample_ > noData) {
        view_.noData = true;
        return finish(Phase::Failed);
    }
    const double into = now - shownAt_[k];
    bool next = into >= s.seconds;
    if (s.kind == StepKind::Reseat) {
        const bool settled = std::isfinite(usableSince_) && now - usableSince_ >= kSettledSec;
        const bool wentOff = std::isfinite(reseatOff_) && reseatOff_ >= kOffSec;
        next = into >= kReseatMinSec && settled && (wentOff || into >= kNoOffSec);
        if (!next && into >= kReseatMaxSec) {
            view_.timedOut = true;
            return finish(Phase::Failed);
        }
    }
    if (next) {
        if (k + 1 >= count) {
            view_.stepsDone = count;
            return finish(Phase::Done);
        }
        // (a timed step's next one starts where it ends, so the frames between don't add up; after a re-seat, now)
        const double at = s.kind == StepKind::Reseat ? now : std::min(now, shownAt_[k] + s.seconds);
        show(k + 1, at, unixNow - (now - at));
        tick.changed = true;
    }
    const int cur = view_.step;
    const Step& c = all[cur];
    const double in = now - shownAt_[cur];
    const double left = std::max(0.0, c.seconds - in);
    const bool wentOff = c.kind == StepKind::Reseat && std::isfinite(reseatOff_) && reseatOff_ >= kOffSec;
    view_.stepLeft = left;
    view_.waiting = c.kind == StepKind::Reseat && in >= kReseatMinSec && wentOff;
    tick.showTarget = true;
    tick.step = cur;
    tick.yawDeg = c.yawDeg;
    tick.pitchDeg = c.pitchDeg;
    tick.progress = c.seconds > 0 ? std::clamp(left / c.seconds, 0.0, 1.0) : 0.0;
    tick.seconds = static_cast<int>(std::ceil(left - 1e-9));
    tick.waiting = view_.waiting;
    return tick;
}

void Session::add(double now, double unixNow, const gaze_measure::Sample& sample) {
    if (!active()) return;
    const double before = lastSample_;
    lastSample_ = now;
    ++view_.samples;
    if (sample.mapped) view_.mapped = true;
    if (!sample.beforeSmoothing) view_.beforeSmoothing = false;
    if (sample.raw.has) view_.raw = true;
    const bool usable = sample.usable && !sample.valveHeld;
    if (!usable || now - before > kGapSec) usableSince_ = NAN;
    if (usable && !std::isfinite(usableSince_)) usableSince_ = now;
    const std::vector<Step>& all = plan();
    const int k = view_.step;
    if (usable && k >= 0 && all[k].kind == StepKind::Reseat) {
        const double from = std::isfinite(lastUsable_) ? std::max(lastUsable_, shownAt_[k]) : shownAt_[k];
        reseatOff_ = std::max(std::isfinite(reseatOff_) ? reseatOff_ : 0.0, now - from);
    }
    if (usable) lastUsable_ = now;
    if (rows_.size() >= kMaxRows) return;
    Row row;
    row.at = now;
    row.wall = unixNow;
    row.sample = sample;
    for (int i = static_cast<int>(all.size()) - 1; i >= 0; --i) {
        if (std::isfinite(shownAt_[i]) && shownAt_[i] <= now) {
            row.step = i;
            break;
        }
    }
    if (row.step >= 0) row.counted = now >= shownAt_[row.step] + settleSec(all[row.step]);
    rows_.push_back(row);
}

void Session::setVideo(VideoState state, const std::string& reason) {
    view_.video = state;
    if (!reason.empty()) view_.videoReason = reason;
}

void Session::setVideoDir(const std::string& dir) {
    if (!dir.empty()) view_.videoDir = dir;
}

void Session::dismiss() {
    if (active()) return;
    const bool reseat = view_.reseat;
    view_ = View();
    view_.reseat = reseat;
    rows_.clear();
    ended_ = false;
}

// --- the files ------------------------------------------------------------------------------------------------------

std::string recordJson(const View& view, const std::vector<Row>& rows, const std::vector<double>& shownAt,
                       const std::vector<double>& shownUnix, double startedAt, const Result& result) {
    const std::vector<Step>& plan = steps(view.reseat);
    JsonValue root = object();
    const char* phases[] = {"idle", "running", "done", "stopped", "failed"};
    root.set("version", JsonValue::makeNumber(kRecordVersion, true));
    root.set("result", JsonValue::makeString(phases[static_cast<int>(view.phase)]));
    root.set("start_ms", JsonValue::makeNumber(std::llround(view.startUnix * 1000), true));
    root.set("end_ms", JsonValue::makeNumber(std::llround(view.endUnix * 1000), true));
    root.set("samples", JsonValue::makeNumber(view.samples, true));
    root.set("steps_done", JsonValue::makeNumber(view.stepsDone, true));
    root.set("timed_out", JsonValue::makeBool(view.timedOut));
    root.set("no_data", JsonValue::makeBool(view.noData));
    root.set("mapped", JsonValue::makeBool(result.mapped));
    root.set("camera_source", JsonValue::makeString(result.eyeball ? "eyeball" : "pupil"));
    root.set("values", JsonValue::makeString(view.beforeSmoothing ? "before smoothing" : "as sent (smoothed)"));
    root.set("raw", JsonValue::makeBool(view.raw));
    JsonValue p = object();
    p.set("reseat_round", JsonValue::makeBool(view.reseat));
    p.set("fit_rounds", JsonValue::makeNumber(kFitRounds, true));
    p.set("test_rounds", JsonValue::makeNumber(kTestRounds, true));
    p.set("settle_s", JsonValue::makeNumber(kSettleSec));
    p.set("dot_s", JsonValue::makeNumber(kDotSec));
    p.set("rest_s", JsonValue::makeNumber(kRestSec));
    p.set("lids_how_s", JsonValue::makeNumber(kLidsHowSec));
    p.set("look_s", JsonValue::makeNumber(kLookSec));
    p.set("hold_s", JsonValue::makeNumber(kHoldSec));
    p.set("reopen_s", JsonValue::makeNumber(kReopenSec));
    p.set("blink_s", JsonValue::makeNumber(kBlinkSec));
    p.set("reseat_min_s", JsonValue::makeNumber(kReseatMinSec));
    p.set("reseat_max_s", JsonValue::makeNumber(kReseatMaxSec));
    p.set("min_samples", JsonValue::makeNumber(kMinSamples, true));
    p.set("min_dots", JsonValue::makeNumber(kMinDots, true));
    p.set("fit", JsonValue::makeString("the fit block's rounds are for fitting the guest's own maps offline; the test "
                                       "block's rounds are held out (never used to fit or set a threshold)"));
    p.set("dot", JsonValue::makeString("fixed to the headset 0.9 m ahead at the step's yaw and pitch; no gaze capture "
                                       "is asked for: the samples are put to the step shown when they came, by the "
                                       "panel's clock"));
    p.set("counted", JsonValue::makeString("a step's samples count from counted_from_s after it was shown (a rest's "
                                           "and a re-seat's never)"));
    p.set("valve", JsonValue::makeString("combined gaze as gaze_source valve works it out, before smoothing and the "
                                         "gaze scale; samples with both eyes open enough, not held"));
    p.set("camera", JsonValue::makeString("combined gaze as the owner's camera source (eyeball or pupil, with the "
                                          "owner's maps) works it out, before smoothing and the gaze scale; also only "
                                          "from both eyes, not easing from another source"));
    p.set("own", JsonValue::makeString("the guest's own maps, the same for Valve and the eye cameras: a quadratic map "
                                       "(Q9) from each source's step medians (Valve's gaze; each eye camera's pupil in "
                                       "its picture, px) to the dots, fitted on every fit-round dot step that counts "
                                       "and scored on the held-out rounds as the rounds are; camera = the mean of the "
                                       "two eyes' mapped directions. Neither goes through the owner's calibration or "
                                       "maps"));
    p.set("pupil_seen", JsonValue::makeString("the share of a step's counted samples whose eye-camera frame had a "
                                              "pupil (the samples' raw values), per eye"));
    root.set("plan", p);
    JsonValue stepsOut;
    stepsOut.type = JsonValue::Type::Array;
    for (size_t i = 0; i < plan.size(); ++i) {
        const Step& s = plan[i];
        JsonValue v = object();
        v.set("index", JsonValue::makeNumber(static_cast<double>(i), true));
        v.set("name", JsonValue::makeString(stepName(plan, static_cast<int>(i))));
        v.set("kind", JsonValue::makeString(kindName(s.kind)));
        v.set("block", JsonValue::makeString(blockName(s.block)));
        v.set("round", JsonValue::makeNumber(s.round, true));
        v.set("place", s.place >= 0 ? JsonValue::makeString(kPlaceNames[s.place]) : JsonValue::makeNull());
        v.set("yaw_deg", JsonValue::makeNumber(s.yawDeg));
        v.set("pitch_deg", JsonValue::makeNumber(s.pitchDeg));
        v.set("seconds", JsonValue::makeNumber(s.seconds));
        v.set("counted_from_s", number(settleSec(s)));
        const bool shown = i < shownAt.size() && std::isfinite(shownAt[i]);
        v.set("shown_s", number(shown ? shownAt[i] - startedAt : NAN));
        v.set("shown_ms", shown && i < shownUnix.size() && std::isfinite(shownUnix[i])
                              ? JsonValue::makeNumber(std::llround(shownUnix[i] * 1000), true)
                              : JsonValue::makeNull());
        double first = NAN;
        double last = NAN;
        int count = 0;
        sampleTimes(rows, static_cast<int>(i), first, last, count);
        v.set("first_sample_time", number(first));
        v.set("last_sample_time", number(last));
        if (i < result.steps.size()) {
            v.set("valve", sourceJson(result.steps[i].valve));
            v.set("camera", sourceJson(result.steps[i].camera));
            v.set("pupil_left_px", pixelJson(result.steps[i].pupilPx[0]));
            v.set("pupil_right_px", pixelJson(result.steps[i].pupilPx[1]));
            v.set("seen", seenJson(result.steps[i].seen));
        }
        stepsOut.items.push_back(v);
    }
    root.set("steps", stepsOut);
    JsonValue rounds;
    rounds.type = JsonValue::Type::Array;
    for (const RoundScore& r : result.rounds) {
        JsonValue v = object();
        v.set("block", JsonValue::makeString(blockName(r.block)));
        v.set("round", JsonValue::makeNumber(r.round, true));
        v.set("valve", roundJson(r.valve));
        v.set("camera", roundJson(r.camera));
        rounds.items.push_back(v);
    }
    root.set("rounds", rounds);
    JsonValue looks = object();
    const char* lookNames[kLookCount] = {"open", "squint", "half", "blink"};
    for (int i = 0; i < kLookCount; ++i) looks.set(lookNames[i], seenJson(result.looks[i]));
    root.set("looks", looks);
    JsonValue summary = object();
    summary.set("valve_fit_deg", number(result.valveFit));
    summary.set("camera_fit_deg", number(result.cameraFit));
    summary.set("valve_test_deg", number(result.valveTest));
    summary.set("camera_test_deg", number(result.cameraTest));
    summary.set("own_valve_test_deg", number(result.ownValve.test));
    summary.set("own_camera_test_deg", number(result.ownCamera.test));
    summary.set("missing_datagrams", gaze_measure::missingJson(result.missing));
    root.set("summary", summary);
    JsonValue own = object();
    own.set("valve", ownJson(result.ownValve));
    own.set("left", ownJson(result.ownEye[0]));
    own.set("right", ownJson(result.ownEye[1]));
    own.set("camera", ownJson(result.ownCamera));
    root.set("own", own);
    JsonValue video = object();
    const char* states[] = {"off", "asked", "on", "refused"};
    video.set("state", JsonValue::makeString(states[static_cast<int>(view.video)]));
    video.set("protocol", JsonValue::makeString(kVideoProtocol));
    video.set("reason", JsonValue::makeString(view.videoReason));
    video.set("session_dir", JsonValue::makeString(view.videoDir));
    video.set("align", JsonValue::makeString("samples.csv's sample_time is the eye server's, as valve.csv's sample_time "
                                             "and frames.csv's t_cam in the eye video; each step's first_sample_time "
                                             "marks its start; samples.csv's cam_l_frame_ns / cam_r_frame_ns are the "
                                             "frames' CLOCK_MONOTONIC times"));
    root.set("video", video);
    return writeJson(root) + "\n";
}

std::string stepsCsv(const std::vector<Step>& plan, const std::vector<Row>& rows, const std::vector<double>& shownAt,
                     const std::vector<double>& shownUnix, double startedAt) {
    std::string out =
        "index,name,kind,block,round,place,place_name,yaw_deg,pitch_deg,shown_s,shown_unix,shown_for_s,"
        "first_sample_time,last_sample_time,samples,counted_from_s\n";
    for (size_t i = 0; i < plan.size(); ++i) {
        const Step& s = plan[i];
        const bool shown = i < shownAt.size() && std::isfinite(shownAt[i]);
        double shownFor = NAN;
        if (shown && i + 1 < shownAt.size() && std::isfinite(shownAt[i + 1])) shownFor = shownAt[i + 1] - shownAt[i];
        double first = NAN;
        double last = NAN;
        int count = 0;
        sampleTimes(rows, static_cast<int>(i), first, last, count);
        out += std::to_string(i) + "," + stepName(plan, static_cast<int>(i)) + "," + kindName(s.kind) + "," +
               blockName(s.block) + "," + std::to_string(s.round) + "," + std::to_string(s.place) + "," +
               (s.place >= 0 ? kPlaceNames[s.place] : "") + "," + cell(s.yawDeg, "%.1f") + "," +
               cell(s.pitchDeg, "%.1f") + "," + cell(shown ? shownAt[i] - startedAt : NAN, "%.4f") + "," +
               cell(shown && i < shownUnix.size() ? shownUnix[i] : NAN, "%.3f") + "," + cell(shownFor, "%.4f") +
               "," + cell(first) + "," + cell(last) + "," + std::to_string(count) + "," +
               cell(settleSec(s), "%.2f") + "\n";
    }
    return out;
}

std::string samplesCsv(const std::vector<Step>& plan, const std::vector<Row>& rows, const std::vector<double>& shownAt) {
    std::string out =
        "panel_s,unix,step,step_name,kind,block,round,step_s,counted,sample_time,mapped,usable,valve_held,pupil_state,"
        "pupil_blending,before_smoothing,valve_x,valve_y,camera_x,camera_y,openness_left,openness_right," +
        std::string(gaze_measure::kGuardColumns);
    out += gaze_measure::rawCsvHeader();
    out += '\n';
    out.reserve(out.size() + rows.size() * 380);
    char text[400];
    for (const Row& r : rows) {
        const gaze_measure::Sample& s = r.sample;
        const bool known = r.step >= 0 && r.step < static_cast<int>(plan.size());
        const std::string name = known ? stepName(plan, r.step) : "";
        const char* kind = known ? kindName(plan[r.step].kind) : "";
        const char* block = known ? blockName(plan[r.step].block) : "";
        const int round = known ? plan[r.step].round : -1;
        const double into = known && r.step < static_cast<int>(shownAt.size()) ? r.at - shownAt[r.step] : NAN;
        std::snprintf(text, sizeof(text),
                      "%.4f,%.3f,%d,%s,%s,%s,%d,%.3f,%d,%.6f,%d,%d,%d,%d,%d,%d,%.6f,%.6f,%.6f,%.6f,%.4f,%.4f,", r.at,
                      r.wall, r.step, name.c_str(), kind, block, round, into, r.counted ? 1 : 0, s.time,
                      s.mapped ? 1 : 0, s.usable ? 1 : 0, s.valveHeld ? 1 : 0, static_cast<int>(s.pupilState),
                      s.pupilBlending ? 1 : 0, s.beforeSmoothing ? 1 : 0, s.valve[0], s.valve[1], s.pupil[0],
                      s.pupil[1], s.openness[0], s.openness[1]);
        out += text;
        out += gaze_measure::guardCells(s);
        gaze_measure::appendRawCsv(out, s.raw);
        out += '\n';
    }
    return out;
}

const char* coreCsvHeader() {
    return "read_unix,status_time,step,tracking,tracker_rate,gaze_source_in_use,eyeball,raw_x,raw_y,raw_lx,raw_ly,raw_rx,"
           "raw_ry,sent_x,sent_y,sent_lx,sent_ly,sent_rx,sent_ry,openness_l,openness_r,lid_l,lid_r,squint_l,squint_r,"
           "pupil_dilation,camera_used_l,camera_used_r,camera_pupil_l,camera_pupil_r,relaxed_l,relaxed_r,scale_l,"
           "scale_r,learning,capture_id,capture_target,capture_done,guest_hold\n";
}

std::string coreCsvRow(const EyeStatus& s, double unixNow, int step) {
    const auto pair = [](const Pair& p, bool has) { return has ? cell(p.v[0], "%.5f") + "," + cell(p.v[1], "%.5f") : ","; };
    const auto flag = [](bool v) { return std::string(v ? "1" : "0"); };
    std::string out = cell(unixNow, "%.3f") + "," + cell(s.time, "%.3f") + "," + std::to_string(step) + "," +
                      flag(s.tracking) + "," + cell(s.trackerRate, "%.1f") + "," + s.gazeInUse + "," + s.eyeball +
                      "," + pair(s.gaze, s.hasRaw) + "," + pair(s.rawGazeEye[0], s.hasRaw) + "," +
                      pair(s.rawGazeEye[1], s.hasRaw) + "," + pair(s.sentGaze, s.hasSent) + "," +
                      pair(s.sentGazeEye[0], s.hasSent) + "," + pair(s.sentGazeEye[1], s.hasSent) + "," +
                      pair(s.openness, s.hasRaw) + "," + pair(s.lidsVrcft, s.hasSent) + "," + pair(s.squint, true) +
                      "," + cell(s.pupilDilation, "%.4f") + "," + flag(s.camera.used[0]) + "," +
                      flag(s.camera.used[1]) + "," + flag(s.camera.pupilUsed[0]) + "," + flag(s.camera.pupilUsed[1]) +
                      "," + pair(s.relaxed, true) + "," + pair(s.scales, true) + "," + flag(s.learning) + "," +
                      (s.capture.present ? std::to_string(s.capture.id) : "") + "," + s.capture.target + "," +
                      (s.capture.present ? flag(s.capture.done) : "") + "," +
                      (s.hasGuestHold ? flag(s.guestHold) : "") + "\n";
    return out;
}

// --- the owner's files ----------------------------------------------------------------------------------------------

std::vector<std::string> ownerPaths(const OwnerDirs& dirs) {
    std::vector<std::string> out;
    out.push_back(dirs.configDir + "/config.json");
    out.push_back(dirs.calibrationPath.empty() ? dirs.configDir + "/calibration" : dirs.calibrationPath);
    for (const std::string& name : names(dirs.configDir)) {
        if (name.compare(0, 11, "eyeball_map") != 0) continue;
        if (name.size() >= 4 && name.compare(name.size() - 4, 4, ".tmp") == 0) continue;
        out.push_back(dirs.configDir + "/" + name);
    }
    out.push_back(dirs.eyecamConfigDir + "/settings.json");
    out.push_back(dirs.eyecamConfigDir + "/calib.json");
    if (!dirs.panelState.empty()) out.push_back(dirs.panelState);
    std::vector<std::string> unique;
    for (const std::string& p : out) {
        if (std::find(unique.begin(), unique.end(), p) == unique.end()) unique.push_back(p);
    }
    return unique;
}

std::vector<OwnerFile> snapshotOwner(const std::vector<std::string>& paths) {
    std::vector<OwnerFile> out;
    for (const std::string& path : paths) {
        OwnerFile f;
        f.path = path;
        f.existed = file_io::read(path, f.bytes, kMaxOwnerBytes);
        if (!f.existed) f.bytes.clear();
        out.push_back(f);
    }
    return out;
}

OwnerCheck checkOwner(const std::vector<OwnerFile>& before, const std::vector<std::string>& pathsNow) {
    OwnerCheck c;
    std::vector<std::string> seen;
    for (const OwnerFile& f : before) {
        seen.push_back(f.path);
        std::string now;
        const bool exists = file_io::read(f.path, now, kMaxOwnerBytes);
        if (!f.existed && !exists) {
            ++c.same;
            c.lines.push_back("ABSENT " + f.path);
        } else if (f.existed && exists && now == f.bytes) {
            ++c.same;
            c.lines.push_back("SAME " + f.path);
        } else if (f.existed && !exists) {
            c.changed.push_back(f.path);
            c.lines.push_back("REMOVED " + f.path);
        } else if (!f.existed) {
            c.changed.push_back(f.path);
            c.lines.push_back("NEW " + f.path);
        } else {
            c.changed.push_back(f.path);
            c.lines.push_back("CHANGED " + f.path);
        }
    }
    for (const std::string& path : pathsNow) {
        if (std::find(seen.begin(), seen.end(), path) != seen.end()) continue;
        struct stat st {};
        if (::stat(path.c_str(), &st) != 0) continue;
        c.changed.push_back(path);
        c.lines.push_back("NEW " + path);
    }
    return c;
}

// --- info.txt -------------------------------------------------------------------------------------------------------

std::string infoText(const Info& info) {
    std::ostringstream out;
    out << "# Guest eye test (frameeyeosc panel). Stays on this headset; nothing is sent anywhere.\n";
    line(out, "version", std::to_string(info.version));
    line(out, "label", info.label);
    line(out, "consent_version", std::to_string(info.consentVersion));
    line(out, "consent_time", info.consentTime);
    line(out, "start", info.start);
    line(out, "start_unix", cell(info.startUnix, "%.3f"));
    line(out, "end", info.end);
    line(out, "end_unix", cell(info.endUnix > 0 ? info.endUnix : NAN, "%.3f"));
    line(out, "result", info.result);
    line(out, "why", info.why);
    line(out, "reseat_round", info.reseat ? "yes" : "no");
    line(out, "steps_done", std::to_string(info.stepsDone) + "/" + std::to_string(info.stepCount));
    line(out, "samples", std::to_string(info.samples));
    line(out, "app_version", info.appVersion);
    line(out, "eyecam_rec_sha256", info.eyecamRec.empty() ? std::string("unknown") : info.eyecamRec);
    line(out, "gaze_source", info.gazeSource);
    line(out, "eyeball_input", info.eyeballInput);
    line(out, "camera_lids", info.cameraLids);
    line(out, "tracker_rate", info.trackerRate);
    line(out, "camera_fps", info.cameraFps);
    line(out, "ipd_mm", info.ipdMm);
    line(out, "core_hold", info.coreHold);
    if (info.hasRelaxed) {
        line(out, "relaxed_start", info.relaxedStart);
        line(out, "relaxed_end", info.relaxedEnd);
    }
    line(out, "eye_log", info.eyeLog);
    line(out, "video", info.video);
    if (!info.videoLeft.empty()) line(out, "video_left", info.videoLeft);
    line(out, "owner_files", info.ownerFiles);
    for (const std::string& l : info.ownerLines) line(out, "owner_file", l);
    if (!info.ownerAtRelease.empty()) line(out, "owner_at_release", info.ownerAtRelease);
    if (!info.ownerReleasedBy.empty()) line(out, "owner_released", info.ownerReleasedBy);
    for (const std::string& l : info.ownerReleaseLines) line(out, "owner_file_at_release", l);
    return out.str();
}

Info parseInfo(const std::string& text) {
    Info info;
    info.version = 0;
    std::istringstream in(text);
    std::string l;
    while (std::getline(in, l)) {
        if (l.empty() || l[0] == '#') continue;
        const size_t eq = l.find('=');
        if (eq == std::string::npos) continue;
        const std::string key = l.substr(0, eq);
        const std::string value = l.substr(eq + 1);
        const auto integer = [&](int fallback) {
            char* end = nullptr;
            const long v = std::strtol(value.c_str(), &end, 10);
            return end != value.c_str() ? static_cast<int>(v) : fallback;
        };
        const auto real = [&]() {
            char* end = nullptr;
            const double v = std::strtod(value.c_str(), &end);
            return end != value.c_str() ? v : 0.0;
        };
        if (key == "version") info.version = integer(0);
        if (key == "label") info.label = value;
        if (key == "consent_version") info.consentVersion = integer(0);
        if (key == "consent_time") info.consentTime = value;
        if (key == "start") info.start = value;
        if (key == "start_unix") info.startUnix = real();
        if (key == "end") info.end = value;
        if (key == "end_unix") info.endUnix = real();
        if (key == "result") info.result = value;
        if (key == "why") info.why = value;
        if (key == "reseat_round") info.reseat = value == "yes";
        if (key == "steps_done") {
            const size_t slash = value.find('/');
            info.stepsDone = integer(0);
            if (slash != std::string::npos) info.stepCount = std::atoi(value.c_str() + slash + 1);
        }
        if (key == "samples") info.samples = integer(0);
        if (key == "app_version") info.appVersion = value;
        if (key == "eyecam_rec_sha256") info.eyecamRec = value == "unknown" ? std::string() : value;
        if (key == "gaze_source") info.gazeSource = value;
        if (key == "eyeball_input") info.eyeballInput = value;
        if (key == "camera_lids") info.cameraLids = value;
        if (key == "tracker_rate") info.trackerRate = value;
        if (key == "camera_fps") info.cameraFps = value;
        if (key == "ipd_mm") info.ipdMm = value;
        if (key == "core_hold") info.coreHold = value;
        if (key == "relaxed_start") {
            info.hasRelaxed = true;
            info.relaxedStart = value;
        }
        if (key == "relaxed_end") info.relaxedEnd = value;
        if (key == "eye_log") info.eyeLog = value;
        if (key == "video") info.video = value;
        if (key == "video_left") info.videoLeft = value;
        if (key == "owner_files") info.ownerFiles = value;
        if (key == "owner_file") info.ownerLines.push_back(value);
        if (key == "owner_at_release") info.ownerAtRelease = value;
        if (key == "owner_released") info.ownerReleasedBy = value;
        if (key == "owner_file_at_release") info.ownerReleaseLines.push_back(value);
    }
    return info;
}

std::string cleanLabel(const std::string& text) {
    std::string out;
    for (unsigned char c : text) {
        if (c < 0x20 || c == 0x7f || c == '/' || c == '\\' || c == '=') continue;
        out += static_cast<char>(c);
    }
    const size_t first = out.find_first_not_of(' ');
    if (first == std::string::npos) return "";
    out = out.substr(first, out.find_last_not_of(' ') - first + 1);
    if (out.size() > kMaxLabelBytes) {
        size_t cut = kMaxLabelBytes;
        // (back to the start of a UTF-8 character)
        while (cut > 0 && (static_cast<unsigned char>(out[cut]) & 0xC0) == 0x80) --cut;
        out.resize(cut);
        const size_t last = out.find_last_not_of(' ');
        out.resize(last == std::string::npos ? 0 : last + 1);
    }
    return out;
}

std::string nextLabel(const std::string& root) {
    int highest = 0;
    for (const std::string& name : names(root)) {
        if (!isSessionName(name)) continue;
        std::string text;
        if (!file_io::read(root + "/" + name + "/info.txt", text, 64 * 1024)) continue;
        const Info info = parseInfo(text);
        if (info.label.compare(0, 6, "guest-") != 0) continue;
        const std::string digits = info.label.substr(6);
        if (digits.empty() || digits.find_first_not_of("0123456789") != std::string::npos || digits.size() > 6) {
            continue;
        }
        highest = std::max(highest, std::atoi(digits.c_str()));
    }
    return "guest-" + std::to_string(highest + 1);
}

bool isSessionName(const std::string& name) {
    if (name.compare(0, 6, "guest_") != 0 || !stampAt(name, 6)) return false;
    const size_t end = 6 + 19;
    if (name.size() == end) return true;
    if (name[end] != '_' || name.size() == end + 1 || name.size() > end + 4) return false;
    return name.find_first_not_of("0123456789", end + 1) == std::string::npos;
}

bool makeSession(const std::string& root, double unixNow, std::string& dir, std::string& error) {
    if (!makeDirs(root)) {
        error = "can't create " + root + ": " + std::strerror(errno);
        return false;
    }
    const std::string base = root + "/guest_" + stamp(unixNow);
    for (int n = 1; n < 100; ++n) {
        const std::string candidate = n == 1 ? base : base + "_" + std::to_string(n);
        if (::mkdir(candidate.c_str(), 0700) == 0) {
            dir = candidate;
            return true;
        }
        if (errno != EEXIST) {
            error = "can't create " + candidate + ": " + std::strerror(errno);
            return false;
        }
    }
    error = "too many sessions in the same second";
    return false;
}

bool writeFile(const std::string& dir, const std::string& name, const std::string& text, std::string& error) {
    const std::string path = dir + "/" + name;
    const size_t slash = path.find_last_of('/');
    if (slash != std::string::npos && !makeDirs(path.substr(0, slash))) {
        error = "can't create the folder of " + path + ": " + std::strerror(errno);
        return false;
    }
    const std::string tmp = path + ".tmp";
    const int fd = ::open(tmp.c_str(), O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd < 0) {
        error = "can't write " + tmp + ": " + std::strerror(errno);
        return false;
    }
    size_t done = 0;
    while (done < text.size()) {
        const ssize_t n = ::write(fd, text.data() + done, text.size() - done);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) {
            error = "can't write " + tmp + ": " + std::strerror(errno);
            ::close(fd);
            ::unlink(tmp.c_str());
            return false;
        }
        done += static_cast<size_t>(n);
    }
    ::fsync(fd);
    ::close(fd);
    if (std::rename(tmp.c_str(), path.c_str()) != 0) {
        error = "can't rename " + tmp + ": " + std::strerror(errno);
        ::unlink(tmp.c_str());
        return false;
    }
    return true;
}

bool isEyecamRecording(const std::string& eyecamHome, const std::string& path) {
    if (eyecamHome.empty()) return false;
    const size_t slash = path.find_last_of('/');
    if (slash == std::string::npos) return false;
    const std::string base = path.substr(slash + 1);
    return path.substr(0, slash) == eyecamHome && base.compare(0, 4, "rec_") == 0 && stampAt(base, 4) &&
           isRealDir(path);
}

std::vector<Entry> list(const std::string& root, const std::string& eyecamHome) {
    std::vector<Entry> out;
    std::vector<std::string> found = names(root);
    for (auto name = found.rbegin(); name != found.rend(); ++name) {
        const std::string dir = root + "/" + *name;
        if (!isSessionName(*name) || !isRealDir(dir)) continue;
        Entry e;
        e.name = *name;
        std::string text;
        if (file_io::read(dir + "/info.txt", text, 64 * 1024)) e.info = parseInfo(text);
        e.bytes = folderBytes(dir);
        e.video = isRealDir(dir + "/video");
        if (isEyecamRecording(eyecamHome, e.info.videoLeft)) {
            e.videoLeft = e.info.videoLeft;
            e.videoLeftBytes = folderBytes(e.videoLeft);
        }
        out.push_back(e);
    }
    return out;
}

bool removeSession(const std::string& root, const std::string& name, std::string& error,
                   const std::string& eyecamHome) {
    const std::string dir = root + "/" + name;
    if (!isSessionName(name) || !isRealDir(dir)) {
        error = "not a guest session: " + name;
        return false;
    }
    // Its eye video left in eyecam-rec's folder first (only one of eyecam-rec's recordings there: info.txt says which)
    std::string text;
    if (file_io::read(dir + "/info.txt", text, 64 * 1024)) {
        const std::string left = parseInfo(text).videoLeft;
        if (isEyecamRecording(eyecamHome, left)) {
            const int rc = ::nftw(left.c_str(), removeOne, 16, FTW_DEPTH | FTW_PHYS);
            if (rc != 0) {
                error = "can't delete " + left + ": " + std::strerror(rc > 0 ? rc : errno);
                return false;
            }
        }
    }
    const int rc = ::nftw(dir.c_str(), removeOne, 16, FTW_DEPTH | FTW_PHYS);
    if (rc != 0) {
        error = "can't delete " + dir + ": " + std::strerror(rc > 0 ? rc : errno);
        return false;
    }
    return true;
}

long long videoBytes(bool reseat) {
    return static_cast<long long>(maxRunSec(reseat) * kVideoBytesPerSec);
}

bool fits(long long freeBytes, bool reseat) {
    return freeBytes < 0 || freeBytes >= videoBytes(reseat) + kMarginBytes;
}

// --- the whole session ----------------------------------------------------------------------------------------------

Run::~Run() {
    closeCore();
}

void Run::closeCore() {
    if (core_ != nullptr) {
        std::fclose(core_);
        core_ = nullptr;
    }
}

void Run::reset() {
    closeCore();
    stage_ = Stage::Closed;
    before_.clear();
    owner_ = OwnerCheck();
    label_.clear();
    reseat_ = false;
    dir_.clear();
    info_ = Info();
    lastCoreTime_ = 0.0;
    lastFlush_ = 0.0;
    videoPending_ = false;
    released_ = false;
}

void Run::handOver(const OwnerDirs& dirs, const std::string& label, bool reseat) {
    reset();
    dirs_ = dirs;
    before_ = snapshotOwner(ownerPaths(dirs));
    label_ = cleanLabel(label);
    reseat_ = reseat;
    stage_ = Stage::Consent;
}

void Run::cancel() {
    reset();
}

bool Run::writeInfo(std::string& error) {
    return writeFile(dir_, "info.txt", infoText(info_), error);
}

bool Run::begin(const std::string& root, double unixNow, const Snapshot& snapshot, std::string& error) {
    if (stage_ != Stage::Consent) {
        error = "not handed over";
        return false;
    }
    if (!makeSession(root, unixNow, dir_, error)) return false;
    info_ = Info();
    info_.label = label_;
    info_.consentVersion = kConsentVersion;
    info_.consentTime = localTime(unixNow, true);
    info_.start = info_.consentTime;
    info_.startUnix = unixNow;
    info_.result = "running";
    info_.reseat = reseat_;
    info_.stepCount = static_cast<int>(steps(reseat_).size());
    info_.appVersion = snapshot.appVersion;
    info_.eyecamRec = snapshot.eyecamRec;
    info_.gazeSource = snapshot.gazeSource;
    info_.eyeballInput = snapshot.eyeballInput;
    info_.cameraLids = snapshot.cameraLids ? "on" : "off";
    info_.trackerRate = cell(snapshot.trackerRate, "%.0f");
    info_.cameraFps = cell(snapshot.cameraFps, "%.0f");
    info_.ipdMm = cell(snapshot.ipdMm, "%.1f");
    info_.coreHold = "unknown";
    // The settings it ran with: the owner's files as read at the hand-over (copies; the originals are only read)
    bool ok = true;
    for (const OwnerFile& f : before_) {
        if (!f.existed) continue;
        std::string name;
        if (f.path == dirs_.configDir + "/config.json") name = "config.json";
        if (f.path == dirs_.eyecamConfigDir + "/settings.json") name = "eyecam_settings.json";
        if (f.path == dirs_.eyecamConfigDir + "/calib.json") name = "eyecam_calib.json";
        if (name.empty()) continue;
        std::string why;
        if (!writeFile(dir_, "at_start/" + name, f.bytes, why)) {
            ok = false;
            error = why;
        }
    }
    std::string why;
    if (!writeInfo(why)) {
        ok = false;
        error = why;
    }
    const std::string core = dir_ + "/core.csv";
    core_ = std::fopen(core.c_str(), "we");
    if (core_ == nullptr) {
        ok = false;
        error = "can't write " + core + ": " + std::strerror(errno);
    } else {
        std::fputs(coreCsvHeader(), core_);
    }
    stage_ = Stage::Running;
    return ok;
}

void Run::status(const EyeStatus& s, double unixNow, int step) {
    if (stage_ != Stage::Running || !s.present) return;
    if (s.hasGuestHold) {
        if (s.guestHold) info_.coreHold = "yes";
        else if (info_.coreHold == "unknown") info_.coreHold = "not yet";
    } else if (s.running && info_.coreHold == "unknown") {
        info_.coreHold = "no (a frameeyeosc without guest_hold)";
    }
    if (s.calibrationEnabled && std::isfinite(s.relaxed.v[0])) {
        const std::string relaxed = cell(s.relaxed.v[0], "%.4f") + " " + cell(s.relaxed.v[1], "%.4f");
        if (!info_.hasRelaxed) {
            info_.hasRelaxed = true;
            info_.relaxedStart = relaxed;
        }
        info_.relaxedEnd = relaxed;
    }
    if (core_ == nullptr || s.time == lastCoreTime_) return;
    lastCoreTime_ = s.time;
    std::fputs(coreCsvRow(s, unixNow, step).c_str(), core_);
    if (unixNow - lastFlush_ >= 1.0) {
        std::fflush(core_);
        lastFlush_ = unixNow;
    }
}

bool Run::finish(const View& view, const std::vector<Row>& rows, const std::vector<double>& shownAt,
                 const std::vector<double>& shownUnix, double startedAt, const std::string& eyeLog,
                 std::string& error) {
    closeCore();
    if (dir_.empty()) {
        error = "no session folder";
        stage_ = Stage::Finished;
        return false;
    }
    const std::vector<Step>& plan = steps(view.reseat);
    bool ok = true;
    std::string why;
    if (!writeFile(dir_, "guest.json", recordJson(view, rows, shownAt, shownUnix, startedAt, view.result), why)) {
        ok = false;
        error = why;
    }
    if (!writeFile(dir_, "steps.csv", stepsCsv(plan, rows, shownAt, shownUnix, startedAt), why)) {
        ok = false;
        error = why;
    }
    if (!writeFile(dir_, "samples.csv", samplesCsv(plan, rows, shownAt), why)) {
        ok = false;
        error = why;
    }
    // The owner's files against how they were at the hand-over (any eyeball_map* new since then counts too)
    owner_ = checkOwner(before_, ownerPaths(dirs_));
    info_.ownerLines = owner_.lines;
    const std::string total = std::to_string(owner_.same + owner_.changed.size());
    info_.ownerFiles = owner_.ok() ? "same (" + total + ")"
                                   : "CHANGED (" + std::to_string(owner_.changed.size()) + " of " + total + ")";
    const char* phases[] = {"idle", "running", "done", "stopped", "failed"};
    info_.result = phases[static_cast<int>(view.phase)];
    info_.why = view.timedOut ? "the eyes didn't come back after the re-seat"
                : view.noData ? "no samples from frameeyeosc"
                : view.phase == Phase::Stopped ? "stopped from the panel"
                                               : "";
    info_.end = localTime(view.endUnix, true);
    info_.endUnix = view.endUnix;
    info_.stepsDone = view.stepsDone;
    info_.samples = view.samples;
    info_.eyeLog = eyeLog;
    // ...and again once the hold is over (releaseCheck)
    if (!released_) info_.ownerAtRelease = "waiting for the headset to come off";
    if (info_.video.empty()) info_.video = "pending";
    // The eye video's folder as eyecam-rec's status said: kept as left there until it is moved in (a panel that quits
    // or crashes before leaves it listed, and deleted with the session)
    if (isEyecamRecording(dirs_.eyecamHome, view.videoDir)) info_.videoLeft = view.videoDir;
    if (!writeInfo(why)) {
        ok = false;
        error = why;
    }
    stage_ = Stage::Finished;
    return ok;
}

std::string Run::videoEnded(const std::string& eyecamHome, const std::string& sessionDir, const std::string& reason,
                            const std::string& leftAt) {
    videoPending_ = false;
    if (dir_.empty()) return "";
    if (sessionDir.empty()) {
        info_.video = "none: " + (reason.empty() ? std::string("not recorded") : reason);
        // (left in eyecam-rec's folder: listed and deleted with the session; nothing recorded there: nothing)
        info_.videoLeft = isEyecamRecording(eyecamHome, leftAt) ? leftAt : std::string();
    } else {
        const size_t slash = sessionDir.find_last_of('/');
        const std::string base = slash == std::string::npos ? sessionDir : sessionDir.substr(slash + 1);
        const std::string parent = slash == std::string::npos ? "" : sessionDir.substr(0, slash);
        const bool ours = parent == eyecamHome && base.compare(0, 4, "rec_") == 0 && stampAt(base, 4) &&
                          isRealDir(sessionDir);
        const std::string into = dir_ + "/video";
        info_.videoLeft.clear();
        if (!ours) {
            info_.video = "left at " + sessionDir + " (not one of eyecam-rec's recordings in its folder)";
        } else if (!makeDirs(into)) {
            info_.video = "left at " + sessionDir + " (can't create video/: " + std::strerror(errno) + ")";
            info_.videoLeft = sessionDir;
        } else if (std::rename(sessionDir.c_str(), (into + "/" + base).c_str()) != 0) {
            info_.video = "left at " + sessionDir + " (can't move it: " + std::strerror(errno) + ")";
            info_.videoLeft = sessionDir;
        } else {
            info_.video = "video/" + base;
        }
    }
    std::string error;
    writeInfo(error);
    return info_.video;
}

OwnerCheck Run::releaseCheck(std::string& error) {
    if (!awaitingRelease()) return OwnerCheck();
    released_ = true;
    const OwnerCheck c = checkOwner(before_, ownerPaths(dirs_));
    const std::string total = std::to_string(c.same + c.changed.size());
    info_.ownerAtRelease =
        c.ok() ? "same (" + total + ")" : "CHANGED (" + std::to_string(c.changed.size()) + " of " + total + ")";
    info_.ownerReleaseLines.clear();
    for (const std::string& l : c.lines) {
        if (l.compare(0, 5, "SAME ") != 0) info_.ownerReleaseLines.push_back(l);
    }
    writeInfo(error);
    return c;
}

void Run::releasedByHand(double unixNow) {
    if (!awaitingRelease()) return;
    info_.ownerReleasedBy = "by hand (the owner pressed it on the panel) at " + localTime(unixNow, true);
    std::string error;
    writeInfo(error);
}

void Run::releaseNotChecked(const std::string& why) {
    if (!awaitingRelease()) return;
    released_ = true;
    info_.ownerAtRelease = "not checked: " + why;
    std::string error;
    writeInfo(error);
}

}  // namespace guest_test

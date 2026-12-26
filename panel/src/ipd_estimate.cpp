#include "ipd_estimate.h"

#include "json.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <sstream>
#include <vector>

#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

namespace ipd {

namespace {

Vec3 add(const Vec3& a, const Vec3& b) { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
Vec3 sub(const Vec3& a, const Vec3& b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
Vec3 scale(const Vec3& a, double s) { return {a.x * s, a.y * s, a.z * s}; }
double dot(const Vec3& a, const Vec3& b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
double norm(const Vec3& a) { return std::sqrt(dot(a, a)); }
Vec3 cross(const Vec3& a, const Vec3& b) {
    return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x};
}

/**
 * A number member, finite.
 * @param object the object
 * @param key the member
 * @param out the number
 * @return false if missing or not a finite number
 */
bool number(const JsonValue* object, const char* key, double& out) {
    const JsonValue* v = object != nullptr ? object->get(key) : nullptr;
    if (v == nullptr || !v->isNumber() || !std::isfinite(v->number)) return false;
    out = v->number;
    return true;
}

/**
 * An array member of exactly n finite numbers.
 * @param object the object
 * @param key the member
 * @param n how many
 * @param out the numbers
 * @return false if not
 */
bool numbers(const JsonValue* object, const char* key, size_t n, std::vector<double>& out) {
    const JsonValue* v = object != nullptr ? object->get(key) : nullptr;
    if (v == nullptr || !v->isArray() || v->items.size() != n) return false;
    out.clear();
    for (const JsonValue& item : v->items) {
        if (!item.isNumber() || !std::isfinite(item.number)) return false;
        out.push_back(item.number);
    }
    return true;
}

/** The median of some values (they are reordered). */
double median(std::vector<double>& v) {
    if (v.empty()) return NAN;
    const size_t mid = v.size() / 2;
    std::nth_element(v.begin(), v.begin() + static_cast<long>(mid), v.end());
    const double hi = v[mid];
    if (v.size() % 2 == 1) return hi;
    const double lo = *std::max_element(v.begin(), v.begin() + static_cast<long>(mid));
    return (lo + hi) / 2.0;
}

/** A quantile (0..1) of some values by linear interpolation (they are sorted). */
double quantile(std::vector<double>& v, double q) {
    if (v.empty()) return NAN;
    std::sort(v.begin(), v.end());
    const double at = q * static_cast<double>(v.size() - 1);
    const size_t i = static_cast<size_t>(std::floor(at));
    const size_t j = std::min(i + 1, v.size() - 1);
    return v[i] + (v[j] - v[i]) * (at - static_cast<double>(i));
}

/**
 * Whether a frame's iris radius is near eyecam's running radius then (kRunningShare), or either is not given.
 * @param d what the frame was placed from
 * @return it counts
 */
bool nearRunning(const Detail& d) {
    if (!std::isfinite(d.irisPx) || !(d.radiusPx > 1.0)) return true;
    return std::fabs(d.irisPx - d.radiusPx) < kRunningShare * d.radiusPx;
}

template <typename T>
T valueAt(const uint8_t* bytes, size_t offset) {
    T value;
    std::memcpy(&value, bytes + offset, sizeof(T));
    return value;
}

// The live file's layout (eyecam's liveshm.rs; little-endian, as the Frame is)
constexpr uint32_t kLiveMagic = 0x4D435945;  // "EYCM"
constexpr size_t kLiveVersionAt = 4;
constexpr size_t kLiveSizeAt = 8;
constexpr size_t kLiveSeqAt = 24;
constexpr size_t kLiveLiveAt = 52;
constexpr size_t kLiveEyesAt = 56;
constexpr size_t kLiveEyeSize = 72;
constexpr size_t kLiveGlintVersionAt = 200;
constexpr size_t kLiveGlintAt = 208;
constexpr size_t kLiveGlintSize = 48;
constexpr size_t kLiveShapeVersionAt = 304;
constexpr size_t kLiveFlippedAt = 308;
constexpr size_t kLiveIrisVersionAt = 360;
constexpr size_t kLiveIrisAt = 368;
constexpr size_t kLivePointsVersionAt = 376;
constexpr size_t kLivePointsAt = 384;
constexpr size_t kLivePointsSize = 136;  // per eye; its r_used 8 bytes in
constexpr size_t kLiveLimbusVersionAt = 656;
constexpr size_t kLiveLimbusAt = 664;
constexpr size_t kLiveFileSize = 4096;

}  // namespace

bool parseGeometry(const std::string& json, Geometry& out, std::string& error) {
    JsonValue root;
    if (!parseJson(json, root, error)) {
        error = "not JSON: " + error;
        return false;
    }
    const JsonValue* cal = root.get("etCamCalib");
    if (cal == nullptr || !cal->isObject()) {
        error = "no etCamCalib";
        return false;
    }
    const JsonValue* ipdData = root.get("ipdData");
    if (ipdData == nullptr || !ipdData->isArray() || ipdData->items.size() < 2) {
        error = "no ipdData[0] / [1]";
        return false;
    }
    const char* sides[2] = {"left", "right"};
    const char* poses[2] = {"headFromCamL", "headFromCamR"};
    Geometry g;
    for (int eye = 0; eye < 2; ++eye) {
        const std::string side = sides[eye];
        const JsonValue* c = cal->get(side);
        Camera& cam = g.eye[eye];
        if (c == nullptr || !c->isObject()) {
            error = "no etCamCalib." + side;
            return false;
        }
        if (!number(c, "fx", cam.fx) || !number(c, "fy", cam.fy) || !number(c, "cx", cam.cx) ||
            !number(c, "cy", cam.cy) || cam.fx <= 0.0 || cam.fy <= 0.0) {
            error = "etCamCalib." + side + ": no usable fx / fy / cx / cy";
            return false;
        }
        std::vector<double> dist;
        if (!numbers(c, "dist", 5, dist)) {
            error = "etCamCalib." + side + ".dist: not 5 numbers";
            return false;
        }
        std::copy(dist.begin(), dist.end(), cam.dist);
        double rows = 0.0;
        if (number(c, "ny", rows) && rows > 1.0) cam.rows = rows;
        const JsonValue* pose = c->get("headFromCamera");
        std::vector<double> px;
        std::vector<double> pz;
        if (!numbers(pose, "plus_x", 3, px) || !numbers(pose, "plus_z", 3, pz)) {
            error = "etCamCalib." + side + ".headFromCamera: no plus_x / plus_z";
            return false;
        }
        Vec3 x {px[0], px[1], px[2]};
        Vec3 z {pz[0], pz[1], pz[2]};
        if (norm(x) < 1e-6 || norm(cross(x, z)) < 1e-6) {
            error = "etCamCalib." + side + ".headFromCamera: not a rotation";
            return false;
        }
        // Made exactly orthonormal: x as given, z made square to it, y = z x x (eyeball.rs parse_calibration)
        x = scale(x, 1.0 / norm(x));
        z = sub(z, scale(x, dot(x, z)));
        z = scale(z, 1.0 / norm(z));
        cam.axes[0] = x;
        cam.axes[1] = cross(z, x);
        cam.axes[2] = z;
        for (int end = 0; end < 2; ++end) {
            const JsonValue* entry = &ipdData->items[static_cast<size_t>(end)];
            const JsonValue* camPose = entry->get(poses[eye]);
            const JsonValue* inner = camPose != nullptr ? camPose->get("headFromCamera") : nullptr;
            std::vector<double> p;
            if (!numbers(inner, "position", 3, p)) {
                error = "ipdData[" + std::to_string(end) + "]." + poses[eye] + ": no position";
                return false;
            }
            (end == 0 ? cam.posLo : cam.posHi) = Vec3 {p[0], p[1], p[2]};
        }
    }
    // The cameras must sit either side of the middle and move apart as the dial opens
    const double lo = g.eye[1].posLo.x - g.eye[0].posLo.x;
    const double hi = g.eye[1].posHi.x - g.eye[0].posHi.x;
    if (!(lo > 0.0 && hi > lo && hi - lo < 30.0)) {
        error = "ipdData: the cameras' places make no sense";
        return false;
    }
    out = g;
    return true;
}

bool loadGeometry(const std::string& path, Geometry& out, std::string& error) {
    std::ifstream file(path, std::ios::binary);
    if (!file) {
        error = path + ": " + std::strerror(errno);
        return false;
    }
    std::ostringstream text;
    text << file.rdbuf();
    if (!parseGeometry(text.str(), out, error)) {
        error = path + ": " + error;
        return false;
    }
    return true;
}

Vec3 cameraPosition(const Camera& camera, double ipdMm) {
    const double a = (ipdMm - kIpdDataLoMm) / (kIpdDataHiMm - kIpdDataLoMm);
    return add(camera.posLo, scale(sub(camera.posHi, camera.posLo), a));
}

std::array<double, 2> undistort(const Camera& camera, double u, double v) {
    const double k1 = camera.dist[0], k2 = camera.dist[1], p1 = camera.dist[2], p2 = camera.dist[3],
                 k3 = camera.dist[4];
    const double x0 = (u - camera.cx) / camera.fx;
    const double y0 = (v - camera.cy) / camera.fy;
    double x = x0;
    double y = y0;
    for (int i = 0; i < 5; ++i) {
        const double r2 = x * x + y * y;
        const double radial = 1.0 + ((k3 * r2 + k2) * r2 + k1) * r2;
        if (radial <= 0.0) return {x0, y0};
        const double dx = 2.0 * p1 * x * y + p2 * (r2 + 2.0 * x * x);
        const double dy = p1 * (r2 + 2.0 * y * y) + 2.0 * p2 * x * y;
        x = (x0 - dx) / radial;
        y = (y0 - dy) / radial;
    }
    return {x, y};
}

bool pupilPosition(const Camera& camera, double px, double py, bool flipped, double irisPx, double ipdMm, Vec3& out) {
    if (!std::isfinite(px) || !std::isfinite(py) || !std::isfinite(ipdMm) || !(irisPx > 1.0)) return false;
    const double v = flipped ? camera.rows - 1.0 - py : py;
    const std::array<double, 2> n = undistort(camera, px, v);
    // The ray in the head frame
    Vec3 ray = add(add(scale(camera.axes[0], n[0]), scale(camera.axes[1], n[1])), camera.axes[2]);
    ray = scale(ray, 1.0 / norm(ray));
    // As far along it as the iris's radius says (focal length x radius / radius in px; the mean of fx and fy)
    const double distance = 0.5 * (camera.fx + camera.fy) * kIrisRadiusMm / irisPx;
    out = add(cameraPosition(camera, ipdMm), scale(ray, distance));
    return true;
}

double nearCorrectionMm(double ipdMm, double distanceM) {
    if (!(distanceM > 0.0) || !std::isfinite(ipdMm)) return 0.0;
    const double half = ipdMm / 2000.0;  // m
    return 2.0 * kPupilRadiusMm * std::sin(std::atan(half / distanceM));
}

bool parseLive(const uint8_t* bytes, size_t size, LiveSnapshot& out, std::string& error) {
    if (size < kLiveSizeWithIris) {
        error = "too short";
        return false;
    }
    if (valueAt<uint32_t>(bytes, 0) != kLiveMagic || valueAt<uint32_t>(bytes, kLiveVersionAt) != 1) {
        error = "not eyecam-rec's live file (version 1)";
        return false;
    }
    if (valueAt<uint32_t>(bytes, kLiveSizeAt) < kLiveSizeWithIris || valueAt<uint32_t>(bytes, kLiveIrisVersionAt) < 1 ||
        valueAt<uint32_t>(bytes, kLiveGlintVersionAt) < 1 || valueAt<uint32_t>(bytes, kLiveShapeVersionAt) < 1) {
        error = "an eyecam-rec without the iris part";
        return false;
    }
    LiveSnapshot s;
    s.live = valueAt<uint32_t>(bytes, kLiveLiveAt) != 0;
    // The glint points part (eyecam's running iris radius), when this copy and the file have it
    const bool points = size >= kLiveSizeWithPoints && valueAt<uint32_t>(bytes, kLiveSizeAt) >= kLiveSizeWithPoints &&
                        valueAt<uint32_t>(bytes, kLivePointsVersionAt) >= 1;
    // The limbus part (eyecam's running limbus radius): the reference when the file has it. The running iris radius
    // of the points part can sit on an edge beyond the limbus (the lids' scale is all eyecam keeps it for): on the
    // Frame 2026-12-21 a right eye ran at about 1.45 x its limbus, and its limbus frames were dropped as far off
    const bool limbus = size >= kLiveSizeWithLimbus && valueAt<uint32_t>(bytes, kLiveSizeAt) >= kLiveSizeWithLimbus &&
                        valueAt<uint32_t>(bytes, kLiveLimbusVersionAt) >= 1;
    const uint32_t flipped = valueAt<uint32_t>(bytes, kLiveFlippedAt);
    for (int eye = 0; eye < 2; ++eye) {
        const size_t e = kLiveEyesAt + static_cast<size_t>(eye) * kLiveEyeSize;
        const size_t g = kLiveGlintAt + static_cast<size_t>(eye) * kLiveGlintSize;
        LiveEye& v = s.eye[eye];
        v.tMonoNs = valueAt<uint64_t>(bytes, e);
        v.frameCount = valueAt<uint64_t>(bytes, e + 16);
        v.valid = valueAt<uint32_t>(bytes, e + 24) != 0;
        v.pupil = (valueAt<uint32_t>(bytes, g) & 1u) != 0;
        v.pupilX = valueAt<float>(bytes, g + 16);
        v.pupilY = valueAt<float>(bytes, g + 20);
        v.flipped = ((flipped >> eye) & 1u) != 0;
        v.irisPx = valueAt<float>(bytes, kLiveIrisAt + static_cast<size_t>(eye) * 4);
        if (limbus) {
            v.radiusPx = valueAt<float>(bytes, kLiveLimbusAt + static_cast<size_t>(eye) * 4);
        } else if (points) {
            v.radiusPx = valueAt<float>(bytes, kLivePointsAt + static_cast<size_t>(eye) * kLivePointsSize + 8);
        }
    }
    out = s;
    return true;
}

LiveReader::~LiveReader() { close(); }

void LiveReader::close() {
    if (map_ != nullptr) ::munmap(map_, kLiveFileSize);
    if (fd_ >= 0) ::close(fd_);
    map_ = nullptr;
    fd_ = -1;
    inode_ = 0;
}

bool LiveReader::read(const std::string& path, LiveSnapshot& out, std::string& error) {
    // A new writer replaces the file (a new inode): map that one
    struct stat st {};
    if (::stat(path.c_str(), &st) != 0) {
        close();
        error = path + ": " + std::strerror(errno);
        return false;
    }
    if (map_ != nullptr && static_cast<unsigned long>(st.st_ino) != inode_) close();
    if (map_ == nullptr) {
        if (st.st_size < static_cast<off_t>(kLiveFileSize)) {
            error = path + ": shorter than a page";
            return false;
        }
        fd_ = ::open(path.c_str(), O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
        if (fd_ < 0) {
            error = path + ": " + std::strerror(errno);
            return false;
        }
        void* p = ::mmap(nullptr, kLiveFileSize, PROT_READ, MAP_SHARED, fd_, 0);
        if (p == MAP_FAILED) {
            error = path + ": mmap: " + std::strerror(errno);
            ::close(fd_);
            fd_ = -1;
            return false;
        }
        map_ = p;
        inode_ = static_cast<unsigned long>(st.st_ino);
    }
    // The seqlock: seq even and the same before and after the copy
    const uint8_t* base = static_cast<const uint8_t*>(map_);
    const auto* seqPtr = reinterpret_cast<const uint32_t*>(base + kLiveSeqAt);
    uint8_t copy[kLiveSizeWithLimbus];
    for (int attempt = 0; attempt < 8; ++attempt) {
        const uint32_t before = __atomic_load_n(seqPtr, __ATOMIC_ACQUIRE);
        if (before % 2 != 0) continue;
        std::memcpy(copy, base, sizeof(copy));
        std::atomic_thread_fence(std::memory_order_acquire);
        const uint32_t after = __atomic_load_n(seqPtr, __ATOMIC_ACQUIRE);
        if (before != after) continue;
        return parseLive(copy, sizeof(copy), out, error);
    }
    error = "busy (being written)";
    return false;
}

void Estimator::reset() {
    eyes_[0].clear();
    eyes_[1].clear();
}

void Estimator::add(int eye, double t, const Vec3& pupil) { add(eye, t, pupil, Detail()); }

void Estimator::add(int eye, double t, const Vec3& pupil, const Detail& detail) {
    if (eye < 0 || eye > 1) return;
    eyes_[eye].push_back({t, pupil, detail});
}

Detail detailOf(const Camera& camera, double px, double py, double irisPx, double ipdMm, double radiusPx) {
    Detail d;
    d.px = px;
    d.py = py;
    d.irisPx = irisPx;
    d.radiusPx = radiusPx;
    if (irisPx > 1.0) d.distanceMm = 0.5 * (camera.fx + camera.fy) * kIrisRadiusMm / irisPx;
    if (std::isfinite(ipdMm)) d.cameraX = cameraPosition(camera, ipdMm).x;
    return d;
}

std::string detailText(const Estimate& e) {
    std::string text;
    for (int eye = 0; eye < 2; ++eye) {
        const Detail& d = e.detail[eye];
        char part[240];
        std::snprintf(part, sizeof(part),
                      "%s%s x %.1f (camera %.1f, %.1f mm at iris %.1f px (running %.1f) in %d of %d frames, pupil "
                      "%.0f/%.0f px)",
                      eye == 0 ? "" : " ", eye == 0 ? "L" : "R", e.pupil[eye].x, d.cameraX, d.distanceMm, d.irisPx,
                      d.radiusPx, e.frames[eye], e.seen[eye], d.px, d.py);
        text += part;
    }
    return text;
}

void Estimator::dropBefore(double before) {
    for (std::deque<Point>& points : eyes_) {
        while (!points.empty() && points.front().t < before) points.pop_front();
    }
}

Estimate Estimator::estimate(double now, double windowSec, double distanceM, double minSpanSec) const {
    Estimate e;
    const double from = std::isfinite(windowSec) ? now - windowSec : -INFINITY;
    // Each eye's frames in the window with an iris radius near eyecam's running one (kRunningShare; all of them
    // without it), and the window's middle (by those frames' times: both eyes)
    std::vector<Point> in[2];
    std::vector<Point> all[2];
    double first = INFINITY;
    double last = -INFINITY;
    for (int eye = 0; eye < 2; ++eye) {
        for (const Point& p : eyes_[eye]) {
            if (p.t < from || p.t > now) continue;
            ++e.seen[eye];
            all[eye].push_back(p);
            if (!nearRunning(p.d)) continue;
            in[eye].push_back(p);
            first = std::min(first, p.t);
            last = std::max(last, p.t);
        }
    }
    // Each eye's details: the medians of what its frames were placed from
    const auto fillDetail = [&e](int eye, const std::vector<Point>& points) {
        std::vector<double> details[6];
        for (const Point& p : points) {
            const double values[6] = {p.d.px, p.d.py, p.d.irisPx, p.d.distanceMm, p.d.cameraX, p.d.radiusPx};
            for (int k = 0; k < 6; ++k) {
                if (std::isfinite(values[k])) details[k].push_back(values[k]);
            }
        }
        double* medians[6] = {&e.detail[eye].px,         &e.detail[eye].py,      &e.detail[eye].irisPx,
                              &e.detail[eye].distanceMm, &e.detail[eye].cameraX, &e.detail[eye].radiusPx};
        for (int k = 0; k < 6; ++k) {
            if (!details[k].empty()) *medians[k] = median(details[k]);
        }
    };
    // Most of an eye's frames far from the running radius: that radius is off, not the frames (the details over all
    // the window's frames, for the log: the iris radius against the running one)
    for (int eye = 0; eye < 2; ++eye) {
        if (static_cast<double>(in[eye].size()) < kMinKeptShare * e.seen[eye]) {
            e.frames[0] = static_cast<int>(in[0].size());
            e.frames[1] = static_cast<int>(in[1].size());
            fillDetail(0, all[0]);
            fillDetail(1, all[1]);
            e.why = Why::IrisOff;
            return e;
        }
    }
    if (!(last - first >= minSpanSec)) {
        e.why = Why::TooFew;
        return e;
    }
    const double middle = (first + last) / 2.0;
    double xHalf[2][2] = {{NAN, NAN}, {NAN, NAN}};  // [eye][half]
    for (int eye = 0; eye < 2; ++eye) {
        e.frames[eye] = static_cast<int>(in[eye].size());
        std::vector<double> xs[2];
        std::vector<double> x;
        std::vector<double> y;
        std::vector<double> z;
        for (const Point& p : in[eye]) {
            xs[p.t < middle ? 0 : 1].push_back(p.p.x);
            x.push_back(p.p.x);
            y.push_back(p.p.y);
            z.push_back(p.p.z);
        }
        fillDetail(eye, in[eye]);
        if (xs[0].size() < static_cast<size_t>(kMinHalfFrames) || xs[1].size() < static_cast<size_t>(kMinHalfFrames)) {
            e.why = Why::TooFew;
            return e;
        }
        xHalf[eye][0] = median(xs[0]);
        xHalf[eye][1] = median(xs[1]);
        e.pupil[eye] = {median(x), median(y), median(z)};
        std::vector<double> sorted = x;
        e.spreadMm[eye] = quantile(sorted, 0.75) - quantile(sorted, 0.25);
    }
    const double near = nearCorrectionMm(e.pupil[1].x - e.pupil[0].x, distanceM);
    e.mm = e.pupil[1].x - e.pupil[0].x + near;
    e.halvesMm = std::fabs((xHalf[1][0] - xHalf[0][0]) - (xHalf[1][1] - xHalf[0][1]));
    for (int eye = 0; eye < 2; ++eye) {
        const Vec3& p = e.pupil[eye];
        const double out = eye == 0 ? -p.x : p.x;
        if (!(out >= kPupilXMinMm && out <= kPupilXMaxMm && std::fabs(p.y) <= kPupilYMaxMm && p.z >= kPupilZMinMm &&
              p.z <= kPupilZMaxMm)) {
            e.why = Why::Implausible;
            return e;
        }
    }
    if (e.halvesMm > kMaxHalvesMm || e.spreadMm[0] > kMaxSpreadMm || e.spreadMm[1] > kMaxSpreadMm) {
        e.why = Why::Unsteady;
        return e;
    }
    e.why = Why::Ready;
    return e;
}

std::string cueName(int mm) { return "ipd_" + std::to_string(mm); }

const char* whyName(Why why) {
    switch (why) {
        case Why::Ready: return "ready";
        case Why::TooFew: return "too few frames with a pupil and an iris";
        case Why::Unsteady: return "unsteady";
        case Why::Implausible: return "pupils where no eye sits";
        case Why::IrisOff: return "most iris radii far from eyecam's running one";
    }
    return "?";
}

int targetMm(double mm) {
    const long rounded = std::lround(mm);
    return static_cast<int>(std::clamp<long>(rounded, kDialMinMm, kDialMaxMm));
}

void Guide::reset() { *this = Guide(); }

Say Guide::update(const Estimate& estimate, double settingMm, double fineMm) {
    if (target_ == 0) {
        if (estimate.why != Why::Ready || !std::isfinite(estimate.mm)) return Say::Nothing;
        target_ = targetMm(estimate.mm);
        estimateMm_ = estimate.mm;
        from_ = estimate;
        okAsIs_ = std::isfinite(settingMm) && std::fabs(settingMm - estimate.mm) <= fineMm;
        matchedNow_ = std::isfinite(settingMm) && std::fabs(settingMm - target_) <= kMatchMm;
        matchedSaid_ = okAsIs_ || matchedNow_;
        fineMm_ = fineMm;
        return okAsIs_ ? Say::Ok : Say::Advise;
    }
    matchedNow_ = std::isfinite(settingMm) && std::fabs(settingMm - target_) <= kMatchMm;
    // (fine as it was, and turned away from there: the target is asked for now, and reaching it is said)
    if (okAsIs_ && !matchedNow_ && std::isfinite(settingMm) &&
        std::fabs(settingMm - estimateMm_) > fineMm_ + kFineLeaveMm) {
        okAsIs_ = false;
        matchedSaid_ = false;
    }
    if (matchedNow_ && !matchedSaid_) {
        matchedSaid_ = true;
        return Say::Matched;
    }
    return Say::Nothing;
}

}  // namespace ipd

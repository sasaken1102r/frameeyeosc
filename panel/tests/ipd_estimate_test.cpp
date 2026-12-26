// Tests for the IPD estimate (ipd_estimate.cpp): the factory calibration's geometry, a pupil's place from its picture
// and iris, the estimate's gates, the guide's sayings and eyecam-rec's live file. Built with the panel as ipd-test;
// exits non-zero on failure. The geometry here is made up (about the headset's shape), not any headset's file.
#include "ipd_estimate.h"

#include <cmath>
#include <cstdio>
#include <cstring>
#include <random>
#include <string>
#include <vector>

#include <unistd.h>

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
 * Whether two numbers are close.
 * @param a one
 * @param b the other
 * @param tolerance how close
 * @return |a - b| <= tolerance
 */
bool near(double a, double b, double tolerance) { return std::fabs(a - b) <= tolerance; }

/** A made-up factory calibration like the headset's: cameras below the nose side of each lens, looking up and out. */
const char* const kGeometryJson = R"({
  "etCamCalib": {
    "left": {"fx": 270.0, "fy": 270.0, "cx": 200.0, "cy": 190.0, "nx": 400, "ny": 400,
             "dist": [0.02, -0.04, -0.01, 0.004, 0.04],
             "headFromCamera": {"plus_x": [0.665, -0.177, 0.726], "plus_z": [-0.661, 0.313, 0.682],
                                "position": [-14.5, -14.2, -14.9]}},
    "right": {"fx": 275.0, "fy": 275.0, "cx": 202.0, "cy": 214.0, "nx": 400, "ny": 400,
              "dist": [0.04, -0.06, 0.02, 0.004, 0.03],
              "headFromCamera": {"plus_x": [-0.683, -0.154, 0.714], "plus_z": [0.661, 0.286, 0.694],
                                 "position": [14.3, -14.5, -15.5]}},
    "ipdSensor": {"x": 1, "y": 2, "z": 3, "temp": 25}
  },
  "ipdData": [
    {"ipdSensor": {"x": 1, "y": 2, "z": 3, "temp": 25},
     "headFromCamL": {"headFromCamera": {"plus_x": [0.665, -0.177, 0.726], "plus_z": [-0.661, 0.313, 0.682],
                                         "position": [-12.0, -14.1, -14.9]}},
     "headFromCamR": {"headFromCamera": {"plus_x": [-0.683, -0.154, 0.714], "plus_z": [0.661, 0.286, 0.694],
                                         "position": [11.6, -14.5, -15.5]}}},
    {"ipdSensor": {"x": 1, "y": 2, "z": 3, "temp": 25},
     "headFromCamL": {"headFromCamera": {"plus_x": [0.665, -0.177, 0.726], "plus_z": [-0.661, 0.313, 0.682],
                                         "position": [-17.0, -14.1, -15.0]}},
     "headFromCamR": {"headFromCamera": {"plus_x": [-0.683, -0.154, 0.714], "plus_z": [0.661, 0.286, 0.694],
                                         "position": [16.6, -14.4, -15.6]}}}
  ]
})";

ipd::Geometry geometry() {
    ipd::Geometry g;
    std::string error;
    if (!ipd::parseGeometry(kGeometryJson, g, error)) std::fprintf(stderr, "geometry: %s\n", error.c_str());
    return g;
}

/** Where a head-frame point shows in a camera's picture (as eyecam-rec gives it: the left eye's turned upright). */
struct Seen {
    double px;
    double py;
    double distance;
};

Seen project(const ipd::Camera& c, const ipd::Vec3& p, double ipdMm, bool flipped) {
    const ipd::Vec3 o = ipd::cameraPosition(c, ipdMm);
    const ipd::Vec3 d {p.x - o.x, p.y - o.y, p.z - o.z};
    const double cx = c.axes[0].x * d.x + c.axes[0].y * d.y + c.axes[0].z * d.z;
    const double cy = c.axes[1].x * d.x + c.axes[1].y * d.y + c.axes[1].z * d.z;
    const double cz = c.axes[2].x * d.x + c.axes[2].y * d.y + c.axes[2].z * d.z;
    const double x = cx / cz;
    const double y = cy / cz;
    // The distortion model forwards (undistort's inverse)
    const double r2 = x * x + y * y;
    const double radial = 1.0 + ((c.dist[4] * r2 + c.dist[1]) * r2 + c.dist[0]) * r2;
    const double xd = x * radial + 2.0 * c.dist[2] * x * y + c.dist[3] * (r2 + 2.0 * x * x);
    const double yd = y * radial + c.dist[2] * (r2 + 2.0 * y * y) + 2.0 * c.dist[3] * x * y;
    const double u = xd * c.fx + c.cx;
    const double v = yd * c.fy + c.cy;
    return {u, flipped ? c.rows - 1.0 - v : v, std::sqrt(d.x * d.x + d.y * d.y + d.z * d.z)};
}

/** The iris's radius in px for a pupil this far away. */
double irisPx(const ipd::Camera& c, double distance) { return 0.5 * (c.fx + c.fy) * ipd::kIrisRadiusMm / distance; }

void theGeometryIsReadAndChecked() {
    ipd::Geometry g;
    std::string error;
    CHECK(ipd::parseGeometry(kGeometryJson, g, error));
    CHECK(near(g.eye[0].fx, 270.0, 1e-9) && near(g.eye[1].cy, 214.0, 1e-9) && near(g.eye[0].rows, 400.0, 1e-9));
    CHECK(near(g.eye[0].posLo.x, -12.0, 1e-9) && near(g.eye[1].posHi.x, 16.6, 1e-9));
    // The axes are orthonormal
    for (const ipd::Camera& c : g.eye) {
        for (int i = 0; i < 3; ++i) {
            for (int j = 0; j < 3; ++j) {
                const double d = c.axes[i].x * c.axes[j].x + c.axes[i].y * c.axes[j].y + c.axes[i].z * c.axes[j].z;
                CHECK(near(d, i == j ? 1.0 : 0.0, 1e-9));
            }
        }
    }
    // What is missing is named
    const struct {
        const char* json;
        const char* says;
    } bad[] = {
        {"not json", "not JSON"},
        {"{}", "no etCamCalib"},
        {R"({"etCamCalib": {}})", "no ipdData"},
        {R"({"etCamCalib": {}, "ipdData": [{}, {}]})", "no etCamCalib.left"},
        {R"({"etCamCalib": {"left": {"fx": 1}}, "ipdData": [{}, {}]})", "etCamCalib.left: no usable"},
    };
    for (const auto& b : bad) {
        error.clear();
        CHECK(!ipd::parseGeometry(b.json, g, error));
        CHECK(error.find(b.says) != std::string::npos);
    }
    // ipdData without the cameras' places
    std::string noPlace = kGeometryJson;
    const size_t at = noPlace.find("\"position\": [-17.0");
    noPlace.replace(at, std::strlen("\"position\""), "\"place\"");
    CHECK(!ipd::parseGeometry(noPlace, g, error) && error.find("ipdData[1].headFromCamL") != std::string::npos);
    CHECK(!ipd::loadGeometry("/nonexistent/eyetracking.json", g, error));
}

void theCamerasFollowTheDial() {
    const ipd::Geometry g = geometry();
    // ipdData[0] at kIpdDataLoMm, ipdData[1] kIpdDataSpanMm wider, in between on the line
    const double lo = ipd::kIpdDataLoMm;
    CHECK(near(ipd::cameraPosition(g.eye[0], lo).x, -12.0, 1e-9));
    CHECK(near(ipd::cameraPosition(g.eye[0], lo + ipd::kIpdDataSpanMm).x, -17.0, 1e-9));
    CHECK(near(ipd::cameraPosition(g.eye[1], lo + 5.0).x, 14.1, 1e-9));
    CHECK(near(ipd::cameraPosition(g.eye[1], lo + 5.0).y, -14.45, 1e-9));
    // (pinned by a ruler: 1.3 mm below the first guess of 60)
    CHECK(near(lo, 58.7, 1e-9));
}

void undistortingUndoesTheLens() {
    const ipd::Geometry g = geometry();
    // No distortion: the plain normalised coordinates
    ipd::Camera plain = g.eye[0];
    std::fill(std::begin(plain.dist), std::end(plain.dist), 0.0);
    const std::array<double, 2> n = ipd::undistort(plain, 254.0, 136.0);
    CHECK(near(n[0], 0.2, 1e-12) && near(n[1], -0.2, 1e-12));
    // With it: a point projected with the lens comes back to its ray
    for (const ipd::Vec3 p : {ipd::Vec3 {-30, 0, 6}, ipd::Vec3 {-25, 5, 2}, ipd::Vec3 {-36, -6, 12}}) {
        const Seen s = project(g.eye[0], p, 64.0, false);
        const std::array<double, 2> u = ipd::undistort(g.eye[0], s.px, s.py);
        const ipd::Vec3 o = ipd::cameraPosition(g.eye[0], 64.0);
        const ipd::Vec3 d {p.x - o.x, p.y - o.y, p.z - o.z};
        const ipd::Camera& c = g.eye[0];
        const double cz = c.axes[2].x * d.x + c.axes[2].y * d.y + c.axes[2].z * d.z;
        const double cx = c.axes[0].x * d.x + c.axes[0].y * d.y + c.axes[0].z * d.z;
        CHECK(near(u[0], cx / cz, 1e-5));
    }
}

void aPupilIsPlacedFromItsPictureAndIris() {
    const ipd::Geometry g = geometry();
    const ipd::Vec3 eyes[2] = {{-30.5, -1.0, 7.0}, {31.0, -2.0, 9.0}};
    for (double setting : {58.0, 63.9, 69.5}) {
        for (int eye = 0; eye < 2; ++eye) {
            const bool flipped = eye == 0;
            const Seen s = project(g.eye[eye], eyes[eye], setting, flipped);
            ipd::Vec3 p;
            CHECK(ipd::pupilPosition(g.eye[eye], s.px, s.py, flipped, irisPx(g.eye[eye], s.distance), setting, p));
            CHECK(near(p.x, eyes[eye].x, 0.01) && near(p.y, eyes[eye].y, 0.01) && near(p.z, eyes[eye].z, 0.01));
        }
    }
    // An iris 4% larger in the picture: the pupil nearer the camera, along the same ray
    const Seen s = project(g.eye[0], eyes[0], 64.0, true);
    ipd::Vec3 p;
    CHECK(ipd::pupilPosition(g.eye[0], s.px, s.py, true, irisPx(g.eye[0], s.distance) * 1.04, 64.0, p));
    CHECK(p.x > eyes[0].x && p.z < eyes[0].z);
    // The shared guess (kIpdDataLoMm) 1:1: the same pictures placed with the dial taken 1 mm narrower read the pupils
    // 1 mm closer together (an estimate e mm too wide is mended by raising it e mm)
    {
        double x[2][2];
        for (int eye = 0; eye < 2; ++eye) {
            const Seen seen = project(g.eye[eye], eyes[eye], 64.0, eye == 0);
            for (int k = 0; k < 2; ++k) {
                ipd::Vec3 q;
                CHECK(ipd::pupilPosition(g.eye[eye], seen.px, seen.py, eye == 0, irisPx(g.eye[eye], seen.distance),
                                         64.0 - k, q));
                x[k][eye] = q.x;
            }
        }
        CHECK(near((x[0][1] - x[0][0]) - (x[1][1] - x[1][0]), 1.0, 1e-9));
        CHECK(near(ipd::kIpdDataHiMm - ipd::kIpdDataLoMm, ipd::kIpdDataSpanMm, 1e-12));
    }
    // Nothing without a pupil, an iris or a setting
    CHECK(!ipd::pupilPosition(g.eye[0], NAN, s.py, true, 50.0, 64.0, p));
    CHECK(!ipd::pupilPosition(g.eye[0], s.px, s.py, true, NAN, 64.0, p));
    CHECK(!ipd::pupilPosition(g.eye[0], s.px, s.py, true, 0.0, 64.0, p));
    CHECK(!ipd::pupilPosition(g.eye[0], s.px, s.py, true, 50.0, NAN, p));
}

void theLogGetsEachEyesNumbers() {
    const ipd::Geometry g = geometry();
    const ipd::Detail d = ipd::detailOf(g.eye[0], 180.0, 200.0, 49.6, 64.0);
    CHECK(near(d.distanceMm, 0.5 * (g.eye[0].fx + g.eye[0].fy) * ipd::kIrisRadiusMm / 49.6, 1e-9));
    CHECK(near(d.cameraX, ipd::cameraPosition(g.eye[0], 64.0).x, 1e-9) && d.px == 180.0 && d.irisPx == 49.6);
    CHECK(std::isnan(ipd::detailOf(g.eye[0], 1, 2, NAN, NAN).distanceMm));
    // Medians per eye with the estimate, and in its text
    ipd::Estimator e;
    for (int i = 0; i < 300; ++i) {
        const double t = i / 30.0;
        ipd::Detail left = d;
        left.irisPx = 49.0 + (i % 3);
        e.add(0, t, {-30.0, 0.0, 7.0}, left);
        e.add(1, t, {30.0, 0.0, 7.0});
    }
    const ipd::Estimate est = e.estimate(10.0, 10.0, 0.9);
    CHECK(est.why == ipd::Why::Ready && near(est.detail[0].irisPx, 50.0, 1e-9) && std::isnan(est.detail[1].irisPx));
    const std::string text = ipd::detailText(est);
    CHECK(text.find("L x -30.0 (camera ") == 0 &&
          text.find("at iris 50.0 px (running nan) in 300 of 300 frames, pupil 180/200 px) R x 30.0") != std::string::npos);
    CHECK(near(ipd::detailOf(g.eye[0], 180.0, 200.0, 49.6, 64.0, 51.0).radiusPx, 51.0, 1e-12));
}

void theEyesTurnInForANearDot() {
    // 10.5 mm x sin(atan(32 / 900)) per eye: 0.75 mm both
    CHECK(near(ipd::nearCorrectionMm(64.0, 0.9), 0.746, 0.002));
    CHECK(ipd::nearCorrectionMm(64.0, 100.0) < 0.01);
    CHECK(ipd::nearCorrectionMm(64.0, 0.0) == 0.0);
}

/** Frames of both eyes at a place each, with some noise, every 1 / rate s from t0 to t1. */
void feed(ipd::Estimator& e, double t0, double t1, double rate, const ipd::Vec3 (&eyes)[2], double noise,
          std::mt19937& rng) {
    std::normal_distribution<double> n(0.0, noise);
    const long count = std::lround((t1 - t0) * rate);
    for (long i = 0; i < count; ++i) {
        const double t = t0 + static_cast<double>(i) / rate;
        for (int eye = 0; eye < 2; ++eye) {
            e.add(eye, t, {eyes[eye].x + n(rng), eyes[eye].y + n(rng), eyes[eye].z + n(rng)});
        }
    }
}

void theEstimateNeedsEnoughSteadyPlausibleFrames() {
    std::mt19937 rng(7);
    const ipd::Vec3 eyes[2] = {{-30.0, -1.0, 6.0}, {31.0, -1.5, 9.0}};
    const double turnIn = ipd::nearCorrectionMm(61.0, 0.9);
    // Steady frames: the pupils' distance and the eyes turned in for the dot
    {
        ipd::Estimator e;
        feed(e, 0.0, 6.0, 30.0, eyes, 0.3, rng);
        const ipd::Estimate r = e.estimate(6.0, 6.0, 0.9);
        CHECK(r.why == ipd::Why::Ready);
        CHECK(near(r.mm, 61.0 + turnIn, 0.15));
        CHECK(r.frames[0] == 180 && r.frames[1] == 180);
        CHECK(r.halvesMm < 0.3 && r.spreadMm[0] < 1.0);
        // An infinite window takes every frame
        CHECK(e.estimate(6.0, INFINITY, 0.9).why == ipd::Why::Ready);
    }
    // Too few: 1.5 s at 30 a second leaves fewer than kMinHalfFrames in a half
    {
        ipd::Estimator e;
        feed(e, 0.0, 1.5, 30.0, eyes, 0.3, rng);
        CHECK(e.estimate(1.5, 6.0, 0.9).why == ipd::Why::TooFew);
    }
    // ...and frames before the window don't count
    {
        ipd::Estimator e;
        feed(e, 0.0, 6.0, 30.0, eyes, 0.3, rng);
        CHECK(e.estimate(20.0, 6.0, 0.9).why == ipd::Why::TooFew);
        e.dropBefore(3.0);
        CHECK(e.size(0) == 90 && e.size(1) == 90);
    }
    // One eye only
    {
        ipd::Estimator e;
        for (int i = 0; i < 180; ++i) e.add(0, i / 30.0, eyes[0]);
        CHECK(e.estimate(6.0, 6.0, 0.9).why == ipd::Why::TooFew);
    }
    // The second half 2 mm wider (the headset moved, or a dial turned): unsteady
    {
        ipd::Estimator e;
        feed(e, 0.0, 3.0, 30.0, eyes, 0.3, rng);
        const ipd::Vec3 wider[2] = {{-31.0, -1.0, 6.0}, {32.0, -1.5, 9.0}};
        feed(e, 3.0, 6.0, 30.0, wider, 0.3, rng);
        const ipd::Estimate r = e.estimate(6.0, 6.0, 0.9);
        CHECK(r.why == ipd::Why::Unsteady && near(r.halvesMm, 2.0, 0.3));
    }
    // Pupils spread sideways (the pupil found in different places)
    {
        ipd::Estimator e;
        feed(e, 0.0, 6.0, 30.0, eyes, 3.0, rng);
        CHECK(e.estimate(6.0, 6.0, 0.9).why == ipd::Why::Unsteady);
    }
    // Where no eye sits: too far out, too high, in front of the lens
    for (const ipd::Vec3 wrong : {ipd::Vec3 {-45.0, 0, 6}, ipd::Vec3 {-30.0, 15.0, 6}, ipd::Vec3 {-30.0, 0, -12.0}}) {
        ipd::Estimator e;
        const ipd::Vec3 placed[2] = {wrong, eyes[1]};
        feed(e, 0.0, 6.0, 30.0, placed, 0.3, rng);
        CHECK(e.estimate(6.0, 6.0, 0.9).why == ipd::Why::Implausible);
    }
}

void theEstimateDoesNotDependOnTheSetting() {
    // The dial turned half way through: the cameras move, the pictures change, the pupils stay where they are
    const ipd::Geometry g = geometry();
    const ipd::Vec3 eyes[2] = {{-29.5, -2.0, 7.5}, {30.5, -2.0, 11.0}};
    ipd::Estimator e;
    for (int i = 0; i < 360; ++i) {
        const double t = i / 60.0;
        const double setting = t < 3.0 ? 63.9 : 60.2;
        for (int eye = 0; eye < 2; ++eye) {
            const Seen s = project(g.eye[eye], eyes[eye], setting, eye == 0);
            ipd::Vec3 p;
            CHECK(ipd::pupilPosition(g.eye[eye], s.px, s.py, eye == 0, irisPx(g.eye[eye], s.distance), setting, p));
            e.add(eye, t, p);
        }
    }
    const ipd::Estimate r = e.estimate(6.0, 6.0, 0.9);
    CHECK(r.why == ipd::Why::Ready && r.halvesMm < 0.01);
    CHECK(near(r.mm, 60.0 + ipd::nearCorrectionMm(60.0, 0.9), 0.01));
}

void framesFarFromTheRunningRadiusDoNotCount() {
    // Both eyes on the dot, each frame placed from its own iris radius, eyecam's running radius beside it; some of the
    // left eye's frames take an edge beyond the limbus (1.5-2 times the radius, spread) or one inside it (0.7 times)
    const ipd::Geometry g = geometry();
    const ipd::Vec3 eyes[2] = {{-30.0, -1.0, 7.0}, {31.5, -2.0, 9.0}};
    const double setting = 63.9;
    const double truth = 61.5 + ipd::nearCorrectionMm(61.5, 0.9);
    std::mt19937 rng(11);
    std::normal_distribution<double> noise(0.0, 0.01);
    std::uniform_real_distribution<double> beyond(1.5, 2.0);
    /**
     * An estimate over 8 s at 60 frames a second per eye.
     * @param wrong whether the left eye's frame at t (s) reads wrong
     * @param factor ...and how much too wide its radius is then (0: drawn from 1.5-2)
     * @param running eyecam's running radius as a share of the right one (0: not given)
     * @param out the estimate
     */
    const auto measure = [&](auto wrong, double factor, double running, ipd::Estimate& out) {
        ipd::Estimator e;
        for (int i = 0; i < 480; ++i) {
            const double t = i / 60.0;
            for (int eye = 0; eye < 2; ++eye) {
                const Seen s = project(g.eye[eye], eyes[eye], setting, eye == 0);
                const double right = irisPx(g.eye[eye], s.distance);
                double iris = right * (1.0 + noise(rng));
                if (eye == 0 && wrong(t)) iris *= factor > 0.0 ? factor : beyond(rng);
                ipd::Vec3 p;
                if (!ipd::pupilPosition(g.eye[eye], s.px, s.py, eye == 0, iris, setting, p)) continue;
                e.add(eye, t, p, ipd::detailOf(g.eye[eye], s.px, s.py, iris, setting, running > 0.0 ? right * running : NAN));
            }
        }
        out = e.estimate(8.0, 8.0, 0.9);
    };
    const auto none = [](double) { return false; };
    const auto some = [](double t) { return t >= 1.0 && t < 4.0; };  // 3 of the 8 s
    const auto most = [](double t) { return t >= 1.0 && t < 6.0; };  // 5 of the 8 s
    ipd::Estimate r;
    // No wrong frames: every frame counts, with the running radius or without it
    measure(none, 0.0, 1.0, r);
    CHECK(r.why == ipd::Why::Ready && near(r.mm, truth, 0.05) && r.frames[0] == 480 && r.seen[0] == 480);
    measure(none, 0.0, 0.0, r);
    CHECK(r.why == ipd::Why::Ready && near(r.mm, truth, 0.05) && r.frames[0] == 480);
    // Most of them beyond the limbus: without the running radius the pupil reads nearer the camera, mm narrower
    measure(most, 0.0, 0.0, r);
    CHECK(r.frames[0] == 480 && r.mm < truth - 2.0);
    // Some of them: with the running radius they are left out, the estimate as without them...
    measure(some, 0.0, 1.0, r);
    CHECK(r.seen[0] == 480 && r.frames[0] == 480 - 180 && r.frames[1] == 480);
    CHECK(r.why == ipd::Why::Ready && near(r.mm, truth, 0.05));
    // ...also with the running radius off by as much as a turned dial or a broad iris leaves it
    for (const double off : {0.9, 1.1}) {
        measure(some, 0.0, off, r);
        CHECK(r.frames[0] == 480 - 180 && r.why == ipd::Why::Ready && near(r.mm, truth, 0.05));
    }
    // ...and an edge inside the limbus too
    measure(some, 0.7, 1.0, r);
    CHECK(r.frames[0] == 480 - 180 && r.why == ipd::Why::Ready && near(r.mm, truth, 0.05));
    // Most of them: fewer than half left, the running radius may be the one that is off (no estimate)
    measure(most, 0.0, 1.0, r);
    CHECK(r.why == ipd::Why::IrisOff && r.frames[0] == 480 - 300 && r.seen[0] == 480 && std::isnan(r.mm));
    // A running radius far from every frame's (not caught up yet, or taken over from another wearer): no estimate
    measure(none, 0.0, 1.4, r);
    CHECK(r.frames[0] == 0 && r.seen[0] == 480 && r.why == ipd::Why::IrisOff);
    CHECK(std::string(ipd::whyName(ipd::Why::IrisOff)).find("running") != std::string::npos);
    // ...its details over all the window's frames, for the log: each eye's iris radius against the running one
    for (int eye = 0; eye < 2; ++eye) {
        const double right = irisPx(g.eye[eye], project(g.eye[eye], eyes[eye], setting, eye == 0).distance);
        CHECK(near(r.detail[eye].irisPx, right, 0.01 * right) && near(r.detail[eye].radiusPx, 1.4 * right, 1e-6));
    }
    CHECK(ipd::detailText(r).find("in 0 of 480 frames") != std::string::npos);
}

ipd::Estimate ready(double mm) {
    ipd::Estimate e;
    e.why = ipd::Why::Ready;
    e.mm = mm;
    return e;
}

void theGuideSaysTheTargetOnceAndThenTheMatch() {
    ipd::Guide guide;
    ipd::Estimate notYet;
    CHECK(guide.update(notYet, 63.9) == ipd::Say::Nothing && !guide.advised());
    CHECK(guide.update(ready(60.8), 63.9) == ipd::Say::Advise);
    CHECK(guide.advised() && guide.target() == 61 && !guide.matched() && !guide.okAsIs());
    // Said once; the target stays though the estimate moves
    CHECK(guide.update(ready(62.4), 63.0) == ipd::Say::Nothing && guide.target() == 61);
    // The dial on it: "matched" once
    CHECK(guide.update(ready(61.0), 61.3) == ipd::Say::Matched && guide.matched());
    CHECK(guide.update(ready(61.0), 61.2) == ipd::Say::Nothing && guide.matched());
    CHECK(guide.update(ready(61.0), 62.0) == ipd::Say::Nothing && !guide.matched());
    CHECK(guide.update(ready(61.0), 61.0) == ipd::Say::Nothing && guide.matched());
    // Close enough already: "fine as it is", and no "matched" after it
    guide.reset();
    CHECK(guide.update(ready(63.2), 63.9) == ipd::Say::Ok && guide.okAsIs() && guide.target() == 63);
    CHECK(guide.update(ready(63.2), 63.0) == ipd::Say::Nothing);
    // ...up to what a wear's results are off by, either way; clearly past that another setting
    for (const double side : {-1.0, 1.0}) {
        guide.reset();
        CHECK(guide.update(ready(63.2), 63.2 + side * (ipd::kFineMm - 0.05)) == ipd::Say::Ok && guide.okAsIs());
        guide.reset();
        CHECK(guide.update(ready(63.2), 63.2 + side * (ipd::kFineMm + 0.05)) == ipd::Say::Advise && !guide.okAsIs());
        // (told to want it closer)
        guide.reset();
        CHECK(guide.update(ready(63.2), 63.2 + side * 1.5, ipd::kOkMm) == ipd::Say::Advise && !guide.okAsIs());
        guide.reset();
        CHECK(guide.update(ready(63.2), 63.2 + side * 0.9, ipd::kOkMm) == ipd::Say::Ok && guide.okAsIs());
        // (that nearer limit goes on after it: turned past it, the target is asked for, and reaching it is said, once)
        CHECK(guide.update(ready(63.2), 63.2 + side * (ipd::kOkMm + 0.4)) == ipd::Say::Nothing && !guide.okAsIs());
        CHECK(guide.update(ready(63.2), 63.0) == ipd::Say::Matched && !guide.okAsIs());
        CHECK(guide.update(ready(63.2), 63.1) == ipd::Say::Nothing);
        // Wobbling at the limit isn't turned away; clearly past it is
        guide.reset();
        CHECK(guide.update(ready(63.2), 63.2 + side * (ipd::kFineMm - 0.05)) == ipd::Say::Ok);
        CHECK(guide.update(ready(63.2), 63.2 + side * (ipd::kFineMm + 0.2)) == ipd::Say::Nothing && guide.okAsIs());
        CHECK(guide.update(ready(63.2), 63.2 + side * (ipd::kFineMm + 0.4)) == ipd::Say::Nothing && !guide.okAsIs());
        CHECK(guide.update(ready(63.2), 63.0) == ipd::Say::Matched);
    }
    // Without SteamVR's setting: the target all the same
    guide.reset();
    CHECK(guide.update(ready(64.6), NAN) == ipd::Say::Advise && guide.target() == 65);
    // Beyond the dial's ends: the nearest end
    CHECK(ipd::targetMm(55.2) == ipd::kDialMinMm && ipd::targetMm(73.9) == ipd::kDialMaxMm);
    CHECK(ipd::targetMm(61.5) == 62 && ipd::targetMm(61.49) == 61);
    CHECK(ipd::cueName(61) == "ipd_61");
}

/** A live file's bytes as eyecam-rec writes them (the parts named in its README). */
std::vector<uint8_t> liveBytes(uint32_t structSize, uint32_t irisVersion) {
    std::vector<uint8_t> b(4096, 0);
    const auto put32 = [&](size_t at, uint32_t v) { std::memcpy(&b[at], &v, 4); };
    const auto put64 = [&](size_t at, uint64_t v) { std::memcpy(&b[at], &v, 8); };
    const auto putF = [&](size_t at, float v) { std::memcpy(&b[at], &v, 4); };
    put32(0, 0x4D435945);
    put32(4, 1);
    put32(8, structSize);
    put32(24, 6);
    put32(52, 1);
    for (int eye = 0; eye < 2; ++eye) {
        const size_t e = 56 + 72 * static_cast<size_t>(eye);
        put64(e, 1000 + eye);
        put64(e + 16, 500 + eye);
        put32(e + 24, 1);
        const size_t g = 208 + 48 * static_cast<size_t>(eye);
        put32(g, eye == 0 ? 7 : 6);  // the right eye's frame without a pupil
        putF(g + 16, 240.5f + eye);
        putF(g + 20, 170.25f);
        putF(368 + 4 * static_cast<size_t>(eye), eye == 0 ? 55.5f : NAN);
        putF(384 + 136 * static_cast<size_t>(eye) + 8, eye == 0 ? 56.25f : 49.5f);  // the points part's r_used
        putF(664 + 4 * static_cast<size_t>(eye), eye == 0 ? 54.75f : NAN);         // the limbus part's limbus_ref
    }
    put32(376, structSize >= 656 ? 1 : 0);
    put32(656, structSize >= 672 ? 1 : 0);
    put32(200, 1);
    put32(304, 2);
    put32(308, 1);  // the left eye's picture turned upright
    put32(344, 1);
    put32(360, irisVersion);
    return b;
}

void theLiveFileIsRead() {
    ipd::LiveSnapshot s;
    std::string error;
    std::vector<uint8_t> b = liveBytes(376, 1);
    CHECK(ipd::parseLive(b.data(), 376, s, error));
    CHECK(s.live && s.eye[0].valid && s.eye[0].pupil && !s.eye[1].pupil);
    CHECK(s.eye[0].flipped && !s.eye[1].flipped);
    CHECK(s.eye[0].frameCount == 500 && s.eye[1].frameCount == 501 && s.eye[1].tMonoNs == 1001);
    CHECK(near(s.eye[0].pupilX, 240.5, 1e-6) && near(s.eye[1].pupilX, 241.5, 1e-6) && near(s.eye[0].pupilY, 170.25, 1e-6));
    CHECK(near(s.eye[0].irisPx, 55.5, 1e-6) && std::isnan(s.eye[1].irisPx));
    // ...without the glint points part: no running radius
    CHECK(std::isnan(s.eye[0].radiusPx) && std::isnan(s.eye[1].radiusPx));
    // With it (eyecam-rec writes 656 bytes): each eye's running radius, read only from a copy that holds it
    b = liveBytes(656, 1);
    CHECK(ipd::parseLive(b.data(), 656, s, error) && near(s.eye[0].radiusPx, 56.25, 1e-6) &&
          near(s.eye[1].radiusPx, 49.5, 1e-6) && near(s.eye[0].irisPx, 55.5, 1e-6));
    CHECK(ipd::parseLive(b.data(), 376, s, error) && std::isnan(s.eye[0].radiusPx));
    b[376] = 0;  // the part not written yet
    CHECK(ipd::parseLive(b.data(), 656, s, error) && std::isnan(s.eye[0].radiusPx));
    // With the limbus part after it (eyecam-rec writes 672 bytes): each eye's running limbus radius instead (NaN before
    // eyecam has one: no reference, as without either part), read only from a copy that holds it; the points part's
    // r_used from a copy without it
    b = liveBytes(672, 1);
    CHECK(ipd::parseLive(b.data(), 672, s, error) && near(s.eye[0].radiusPx, 54.75, 1e-6) &&
          std::isnan(s.eye[1].radiusPx) && near(s.eye[0].irisPx, 55.5, 1e-6));
    CHECK(ipd::parseLive(b.data(), 656, s, error) && near(s.eye[0].radiusPx, 56.25, 1e-6));
    b[656] = 0;  // the part not written yet
    CHECK(ipd::parseLive(b.data(), 672, s, error) && near(s.eye[1].radiusPx, 49.5, 1e-6));
    // An eyecam-rec without the iris part, a short copy, another file
    b = liveBytes(360, 0);
    CHECK(!ipd::parseLive(b.data(), 376, s, error) && error.find("iris") != std::string::npos);
    b = liveBytes(376, 0);
    CHECK(!ipd::parseLive(b.data(), 376, s, error));
    b = liveBytes(376, 1);
    CHECK(!ipd::parseLive(b.data(), 300, s, error));
    b[0] = 'X';
    CHECK(!ipd::parseLive(b.data(), 376, s, error));
    // Through the file: read, and refused while it is being written (seq odd)
    char path[] = "ipd-live-test-XXXXXX";
    const int fd = ::mkstemp(path);
    CHECK(fd >= 0);
    b = liveBytes(376, 1);
    CHECK(::write(fd, b.data(), b.size()) == static_cast<ssize_t>(b.size()));
    ipd::LiveReader reader;
    CHECK(reader.read(path, s, error) && s.eye[0].frameCount == 500 && std::isnan(s.eye[0].radiusPx));
    b = liveBytes(656, 1);
    CHECK(::pwrite(fd, b.data(), b.size(), 0) == static_cast<ssize_t>(b.size()));
    CHECK(reader.read(path, s, error) && near(s.eye[1].radiusPx, 49.5, 1e-6));
    b = liveBytes(672, 1);
    CHECK(::pwrite(fd, b.data(), b.size(), 0) == static_cast<ssize_t>(b.size()));
    CHECK(reader.read(path, s, error) && near(s.eye[0].radiusPx, 54.75, 1e-6));
    const uint32_t odd = 7;
    CHECK(::pwrite(fd, &odd, 4, 24) == 4);
    CHECK(!reader.read(path, s, error) && error.find("busy") != std::string::npos);
    ::close(fd);
    ::unlink(path);
    CHECK(!reader.read(path, s, error));
}

}  // namespace

int main() {
    theGeometryIsReadAndChecked();
    theCamerasFollowTheDial();
    undistortingUndoesTheLens();
    aPupilIsPlacedFromItsPictureAndIris();
    theEyesTurnInForANearDot();
    theLogGetsEachEyesNumbers();
    theEstimateNeedsEnoughSteadyPlausibleFrames();
    theEstimateDoesNotDependOnTheSetting();
    framesFarFromTheRunningRadiusDoNotCount();
    theGuideSaysTheTargetOnceAndThenTheMatch();
    theLiveFileIsRead();
    if (gFailures > 0) {
        std::fprintf(stderr, "%d check(s) failed\n", gFailures);
        return 1;
    }
    std::printf("ipd-test: all passed\n");
    return 0;
}

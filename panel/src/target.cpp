// Drawing the eye fit's target.
#include "target.h"

#include "draw.h"
#include "theme.h"

#include <algorithm>
#include <cmath>

namespace {

/**
 * Draw text centered on a point's x, shrinking it to fit a width.
 * @param pen drawing tools
 * @param cx center x
 * @param baseline text baseline
 * @param text the text
 * @param size the size to start from
 * @param maxWidth the width to fit
 * @param c the color
 */
void centeredText(const Pen& pen, double cx, double baseline, const std::string& text, double size, double maxWidth,
                  Color c) {
    while (size > 10 && pen.measure(text, size, true) > maxWidth) size -= 1;
    const double w = pen.measure(text, size, true);
    pen.text(cx - w / 2, baseline, text, size, c, true);
}

/**
 * Draw the target on a clear image of kTargetImageSize.
 * @param surface the image
 * @param fonts the fonts
 * @param style as renderTarget
 * @param label as renderTarget
 * @param seconds as renderTarget
 * @param progress as renderTarget
 * @param count as renderTarget
 */
void drawTarget(cairo_surface_t* surface, const FontSet& fonts, gaze_fit::TargetStyle style, const std::string& label,
                int seconds, double progress, TargetCount count) {
    using gaze_fit::TargetStyle;
    const int size = kTargetImageSize;
    cairo_t* cr = cairo_create(surface);
    cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);
    const Pen pen {cr, &fonts};
    const double c = size / 2.0;

    // A dark disc behind everything keeps the target readable over bright scenes
    pen.color(kBg, 0.72);
    cairo_arc(cr, c, c, size * 0.48, 0, 2 * M_PI);
    cairo_fill(cr);

    // The ring: a faint full circle, and the part left in the accent color, running down clockwise from the top
    if (style != TargetStyle::OpenEyes) {
        const double ring = size * 0.36;
        cairo_set_line_width(cr, size * 0.045);
        cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
        pen.color(kBorder, 0.55);
        cairo_arc(cr, c, c, ring, 0, 2 * M_PI);
        cairo_stroke(cr);
        const double left = std::clamp(progress, 0.0, 1.0);
        if (left > 0.001) {
            pen.color(kAccent);
            cairo_arc(cr, c, c, ring, -M_PI / 2, -M_PI / 2 + left * 2 * M_PI);
            cairo_stroke(cr);
        }
    }

    if (style == TargetStyle::Dot) {
        // The dot to look at: light, with a dark edge so it shows on light and dark backgrounds
        pen.color(kBg);
        cairo_arc(cr, c, c, size * 0.06, 0, 2 * M_PI);
        cairo_fill(cr);
        pen.color(kText);
        cairo_arc(cr, c, c, size * 0.042, 0, 2 * M_PI);
        cairo_fill(cr);
        // No seconds under the dot: a digit there pulled the eyes down while the gaze was measured (the ring shows the
        // time left)
    } else {
        // The eyes-shut step: its words (one line, or two a little smaller), and while counting down to closing, a
        // large number
        const bool counting = style == TargetStyle::CloseEyes && seconds > 0;
        const size_t newline = label.find('\n');
        const bool twoLines = newline != std::string::npos;
        double textSize = size * (twoLines ? 0.1 : 0.12);
        const double last = counting ? c - size * (twoLines ? 0.02 : 0.08) : c + size * (twoLines ? 0.1 : 0.045);
        if (twoLines) {
            // Both lines the same size, the upper one narrower inside the ring
            const std::string first = label.substr(0, newline);
            const std::string second = label.substr(newline + 1);
            while (textSize > 10 && (pen.measure(first, textSize, true) > size * 0.6 ||
                                     pen.measure(second, textSize, true) > size * 0.64)) {
                textSize -= 1;
            }
            centeredText(pen, c, last - textSize * 1.25, first, textSize, size, kText);
            centeredText(pen, c, last, second, textSize, size, kText);
        } else {
            centeredText(pen, c, last, label, textSize, size * 0.6, kText);
        }
        if (counting) centeredText(pen, c, c + size * 0.21, std::to_string(seconds), size * 0.18, size * 0.5, kAccent);
    }

    // The step count: below the ring, in the dark disc's rim (the ring between it and the dot), small and muted
    if (count.of > 0 && count.step > 0) {
        const std::string text = std::to_string(count.step) + "/" + std::to_string(count.of);
        centeredText(pen, c, c + size * 0.455, text, size * 0.075, size * 0.3, kTextMuted);
    }

    cairo_surface_flush(surface);
    cairo_destroy(cr);
}

}  // namespace

void renderTarget(const FontSet& fonts, gaze_fit::TargetStyle style, const std::string& label, int seconds,
                  double progress, std::vector<uint8_t>& rgba, const std::string& pngPath, TargetCount count) {
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, kTargetImageSize, kTargetImageSize);
    drawTarget(surface, fonts, style, label, seconds, progress, count);
    surfaceToRgba(surface, rgba);
    if (!pngPath.empty()) cairo_surface_write_to_png(surface, pngPath.c_str());
    cairo_surface_destroy(surface);
}

TargetPainter::~TargetPainter() {
    if (surface_ != nullptr) cairo_surface_destroy(surface_);
}

bool TargetPainter::paint(const FontSet& fonts, gaze_fit::TargetStyle style, const std::string& label, int seconds,
                          double progress, TargetCount count) {
    const long ring = std::lround(std::clamp(progress, 0.0, 1.0) * kRingSteps);
    // The dot doesn't show the seconds, so they don't make it draw again
    const int shown = style == gaze_fit::TargetStyle::Dot ? 0 : seconds;
    if (count.of <= 0 || count.step <= 0) count = TargetCount();
    const std::string key = std::to_string(static_cast<int>(style)) + "|" + std::to_string(shown) + "|" +
                            std::to_string(ring) + "|" + std::to_string(count.step) + "/" +
                            std::to_string(count.of) + "|" + label;
    if (key == key_) return false;
    if (surface_ == nullptr) {
        surface_ = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, kTargetImageSize, kTargetImageSize);
    }
    drawTarget(surface_, fonts, style, label, shown, static_cast<double>(ring) / kRingSteps, count);
    surfaceToRgba(surface_, rgba_);
    key_ = key;
    return true;
}

namespace {

/**
 * Draw the slip test's caption on a clear image of kCaptionImageW x kCaptionImageH.
 * @param surface the image
 * @param fonts the fonts
 * @param text as renderCaption
 * @param progress as renderCaption
 * @param seconds as renderCaption
 */
void drawCaption(cairo_surface_t* surface, const FontSet& fonts, const std::string& text, double progress,
                 int seconds) {
    const double w = kCaptionImageW;
    const double h = kCaptionImageH;
    cairo_t* cr = cairo_create(surface);
    cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);
    const Pen pen {cr, &fonts};
    // A dark band behind it, readable over bright scenes
    pen.color(kBg, 0.82);
    pen.roundedRect(8, 8, w - 16, h - 16, 28);
    cairo_fill(cr);
    // What to do, large (shrunk to fit one line)
    centeredText(pen, w / 2, 86, text, 60, w - 80, kText);
    // The bar: the step's time left, running down from the right; the seconds at its end
    const double barX = 70;
    const double barW = w - 2 * barX - 70;
    const double barY = 114;
    const double barH = 14;
    pen.color(kBorder, 0.55);
    pen.roundedRect(barX, barY, barW, barH, barH / 2);
    cairo_fill(cr);
    const double left = std::clamp(progress, 0.0, 1.0);
    if (left > 0.001) {
        pen.color(kAccent);
        pen.roundedRect(barX, barY, std::max(barH, barW * left), barH, barH / 2);
        cairo_fill(cr);
    }
    if (seconds > 0) pen.text(barX + barW + 18, barY + barH, std::to_string(seconds), 30, kTextMuted, true);
    cairo_surface_flush(surface);
    cairo_destroy(cr);
}

}  // namespace

void renderCaption(const FontSet& fonts, const std::string& text, double progress, int seconds,
                   std::vector<uint8_t>& rgba, const std::string& pngPath) {
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, kCaptionImageW, kCaptionImageH);
    drawCaption(surface, fonts, text, progress, seconds);
    surfaceToRgba(surface, rgba);
    if (!pngPath.empty()) cairo_surface_write_to_png(surface, pngPath.c_str());
    cairo_surface_destroy(surface);
}

CaptionPainter::~CaptionPainter() {
    if (surface_ != nullptr) cairo_surface_destroy(surface_);
}

bool CaptionPainter::paint(const FontSet& fonts, const std::string& text, double progress, int seconds) {
    const long bar = std::lround(std::clamp(progress, 0.0, 1.0) * kCaptionBarSteps);
    const std::string key = std::to_string(seconds) + "|" + std::to_string(bar) + "|" + text;
    if (key == key_) return false;
    if (surface_ == nullptr) {
        surface_ = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, kCaptionImageW, kCaptionImageH);
    }
    drawCaption(surface_, fonts, text, static_cast<double>(bar) / kCaptionBarSteps, seconds);
    surfaceToRgba(surface_, rgba_);
    key_ = key;
    return true;
}

void renderFill(const FontSet& fonts, bool bright, const std::string& label, std::vector<uint8_t>& rgba,
                const std::string& pngPath) {
    const int size = kFillImageSize;
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, size, size);
    cairo_t* cr = cairo_create(surface);
    const Pen pen {cr, &fonts};
    pen.color(bright ? kFillBright : kFillDark);
    cairo_paint(cr);
    // The instruction, about 5 degrees tall in the middle of the view
    centeredText(pen, size / 2.0, size / 2.0 + 14, label, 40, size * 0.5, bright ? kFillBrightText : kFillDarkText);
    cairo_surface_flush(surface);
    surfaceToRgba(surface, rgba);
    if (!pngPath.empty()) cairo_surface_write_to_png(surface, pngPath.c_str());
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
}

void renderGazeDot(DotKind kind, std::vector<uint8_t>& rgba, const std::string& pngPath) {
    const int size = kDotImageSize;
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, size, size);
    cairo_t* cr = cairo_create(surface);
    const double c = size / 2.0;
    if (kind == DotKind::Other) {
        // A diamond (a square on its corner), dark edge first
        const auto diamond = [&](double r) {
            cairo_move_to(cr, c, c - r);
            cairo_line_to(cr, c + r, c);
            cairo_line_to(cr, c, c + r);
            cairo_line_to(cr, c - r, c);
            cairo_close_path(cr);
        };
        cairo_set_source_rgb(cr, kBg.r, kBg.g, kBg.b);
        diamond(size * 0.49);
        cairo_fill(cr);
        cairo_set_source_rgb(cr, kDotOther.r, kDotOther.g, kDotOther.b);
        diamond(size * 0.36);
        cairo_fill(cr);
    } else if (kind == DotKind::ValveRaw) {
        // A plus sign (its middle where the gaze points), dark edge first
        const auto plus = [&](double r, double half) {
            cairo_rectangle(cr, c - r, c - half, 2 * r, 2 * half);
            cairo_rectangle(cr, c - half, c - r, 2 * half, 2 * r);
        };
        cairo_set_fill_rule(cr, CAIRO_FILL_RULE_WINDING);
        cairo_set_source_rgb(cr, kBg.r, kBg.g, kBg.b);
        plus(size * 0.48, size * 0.17);
        cairo_fill(cr);
        cairo_set_source_rgb(cr, kDotValveRaw.r, kDotValveRaw.g, kDotValveRaw.b);
        plus(size * 0.38, size * 0.08);
        cairo_fill(cr);
    } else {
        const Color fill = kind == DotKind::Left ? kDotLeft : (kind == DotKind::Right ? kDotRight : kDotBoth);
        cairo_set_source_rgb(cr, kBg.r, kBg.g, kBg.b);
        cairo_arc(cr, c, c, size * 0.46, 0, 2 * M_PI);
        cairo_fill(cr);
        cairo_set_source_rgb(cr, fill.r, fill.g, fill.b);
        cairo_arc(cr, c, c, size * 0.34, 0, 2 * M_PI);
        cairo_fill(cr);
    }
    cairo_surface_flush(surface);
    surfaceToRgba(surface, rgba);
    if (!pngPath.empty()) cairo_surface_write_to_png(surface, pngPath.c_str());
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
}

void renderGazeRing(DotKind kind, std::vector<uint8_t>& rgba, const std::string& pngPath) {
    const int size = kDotImageSize;
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, size, size);
    cairo_t* cr = cairo_create(surface);
    const double c = size / 2.0;
    const Color fill = kind == DotKind::Left ? kDotLeft : (kind == DotKind::Right ? kDotRight : kDotBoth);
    // The dark band, then the colour inside it; the middle stays clear (a dot at the same place shows through)
    cairo_set_fill_rule(cr, CAIRO_FILL_RULE_EVEN_ODD);
    cairo_set_source_rgb(cr, kBg.r, kBg.g, kBg.b);
    cairo_arc(cr, c, c, size * 0.47, 0, 2 * M_PI);
    cairo_new_sub_path(cr);
    cairo_arc(cr, c, c, size * 0.34, 0, 2 * M_PI);
    cairo_fill(cr);
    cairo_set_source_rgb(cr, fill.r, fill.g, fill.b);
    cairo_arc(cr, c, c, size * 0.435, 0, 2 * M_PI);
    cairo_new_sub_path(cr);
    cairo_arc(cr, c, c, size * 0.375, 0, 2 * M_PI);
    cairo_fill(cr);
    cairo_surface_flush(surface);
    surfaceToRgba(surface, rgba);
    if (!pngPath.empty()) cairo_surface_write_to_png(surface, pngPath.c_str());
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
}

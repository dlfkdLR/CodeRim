#ifndef CODERIM_GLYPH_POINTS_H
#define CODERIM_GLYPH_POINTS_H
#include <CoreGraphics/CGGeometry.h>
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Borrow separate 64-bit CGPoint buffers with count slots. On success the
   whole destination is initialized, with release-compatible arithmetic. */
uint8_t cr_project_glyph_points(const CGPoint *points, CGPoint *output, size_t count,
                                double x, double y, double width, double height);
#ifdef __cplusplus
}
#endif
#endif

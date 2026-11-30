#ifndef CODERIM_GLYPH_POINTS_H
#define CODERIM_GLYPH_POINTS_H
#include <CoreGraphics/CGGeometry.h>
#include <TargetConditionals.h>
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
#if TARGET_OS_OSX || TARGET_OS_IOS
/* Built-in artwork is immutable for the process lifetime. iOS includes Claude
   (0) and OpenAI (1). macOS also contains the nine desktop marks. An unknown
   glyph or contour returns zero or an empty span. */
typedef struct { const CGPoint *points; size_t count; } CRGlyphContour;
uint16_t cr_glyph_contour_count(uint8_t glyph);
CRGlyphContour cr_glyph_contour(uint8_t glyph, uint16_t contour);
#endif
/* Borrow separate 64-bit CGPoint buffers with count slots. On success the
   whole destination is initialized, with release-compatible arithmetic. */
uint8_t cr_project_glyph_points(const CGPoint *points, CGPoint *output, size_t count,
                                double x, double y, double width, double height);
#ifdef __cplusplus
}
#endif
#endif

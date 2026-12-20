#include <png.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* A recovered first frame or a partially valid stream is not screenshot evidence. */
static void PNGCBAPI reject_warning(png_structp png, png_const_charp message) {
    png_error(png, message);
}

static int PNGCBAPI ancillary_only(png_structp png, png_unknown_chunkp chunk) {
    (void)png;
    if (!(chunk->name[0] & 0x20) || !memcmp(chunk->name, "acTL", 4) ||
        !memcmp(chunk->name, "fcTL", 4) || !memcmp(chunk->name, "fdAT", 4)) return -1;
    return 1;
}

/* The simplified API can round two distinct samples to the same sRGB value.
 * Expand to straight RGBA without applying gamma or premultiplying alpha. */
static int decode(png_structp png, png_infop info, FILE *input, const char *output) {
    png_bytep volatile pixels = NULL;
    if (setjmp(png_jmpbuf(png))) {
        free(pixels);
        return 1;
    }
    png_init_io(png, input);
    png_set_crc_action(png, PNG_CRC_ERROR_QUIT, PNG_CRC_ERROR_QUIT);
    static const png_byte animation[] = "acTL\0fcTL\0fdAT";
    png_set_keep_unknown_chunks(png, PNG_HANDLE_CHUNK_ALWAYS, animation, 3);
    png_set_read_user_chunk_fn(png, NULL, ancillary_only);
    png_read_info(png, info);
    const png_uint_32 width = png_get_image_width(png, info);
    const png_uint_32 height = png_get_image_height(png, info);
    /* Never truncate a higher precision sample to manufacture a match. */
    if (png_get_bit_depth(png, info) > 8 || !height || !width ||
        width > 64u * 1024u * 1024u / height) return 1;

    const int color = png_get_color_type(png, info);
    png_set_expand(png);
    if (!(color & PNG_COLOR_MASK_COLOR)) png_set_gray_to_rgb(png);
    if (!(color & PNG_COLOR_MASK_ALPHA) && !png_get_valid(png, info, PNG_INFO_tRNS))
        png_set_add_alpha(png, 255, PNG_FILLER_AFTER);
    const int passes = png_set_interlace_handling(png);
    png_read_update_info(png, info);
    const size_t stride = (size_t)width * 4;
    if (png_get_bit_depth(png, info) != 8 || png_get_channels(png, info) != 4 ||
        png_get_rowbytes(png, info) != stride) return 1;
    pixels = calloc(height, stride);
    if (!pixels) return 1;
    for (int pass = 0; pass < passes; pass++)
        for (png_uint_32 y = 0; y < height; y++)
            png_read_row(png, pixels + y * stride, NULL);

    /* Finish through IEND before publishing even a single byte. */
    png_read_end(png, info);
    if (fgetc(input) != EOF || ferror(input)) png_error(png, "Trailing or unreadable PNG data");
    FILE *out = fopen(output, "wb");
    int ok = out && fwrite(pixels, stride, height, out) == height;
    if (out && fclose(out) != 0) ok = 0;
    free(pixels);
    if (!ok) return 1;
    return printf("%u %u\n", (unsigned)width, (unsigned)height) < 0;
}

int main(int argc, char **argv) {
    if (argc != 3) return 1;
    FILE *input = fopen(argv[1], "rb");
    if (!input) return 1;
    png_structp png = png_create_read_struct(PNG_LIBPNG_VER_STRING, NULL, NULL, reject_warning);
    png_infop info = png ? png_create_info_struct(png) : NULL;
    int failed = info ? decode(png, info, input, argv[2]) : 1;
    if (png) png_destroy_read_struct(&png, &info, NULL);
    fclose(input);
    return failed;
}

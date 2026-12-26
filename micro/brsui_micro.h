/*
 * better-rsui 0.3.0-micro -- a tiny, allocation-free UI library for MCUs.
 *
 * Design goals:
 *   - C99, no malloc/free, no floating point, no stdio in the core.
 *   - No animation: every brs_tick() is a cheap no-op; frames are drawn only
 *     when the page, a variable or the touch state changes.
 *   - Pages can be streamed in at any time over any transport:
 *       brs_page_begin() -> brs_page_feed()* -> brs_page_end()
 *     Parsing goes into a staging slot; the new page only replaces the old
 *     one when brs_page_end() sees a complete, well-formed document. A broken
 *     or truncated transfer therefore never takes the screen down.
 *   - Rendering uses a small band buffer (PFB) and a flush callback, so a
 *     240x240 panel needs only width*BRS_BAND*2 bytes of RAM.
 *   - Text uses a built-in 5x7 ASCII font. Any other code point (CJK, icons,
 *     emoji) is forwarded to the optional brs_glyph_cb so a board can plug in
 *     its own font ROM without linking one into every build.
 *
 * Memory supplied by the caller (see brs_config_t):
 *   arena       : 2 * arena_bytes (two equal slots: active + staging)
 *   arena_bytes : bytes per slot, split half for nodes and half for strings.
 *                 A 16 KiB slot typically holds ~150 nodes + CJK labels.
 *   pfb         : width * BRS_BAND pixels of RGB565 (240 px -> 7.5 KiB)
 *   pfb_pixels  : must be >= width * BRS_BAND
 */
#ifndef BRSUI_MICRO_H
#define BRSUI_MICRO_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define BRS_VERSION "0.3.0-micro"
#define BRS_BAND 16

typedef struct brs_ctx brs_ctx_t;

/* Called after every rendered band (height <= BRS_BAND rows, width = cfg.width,
 * RGB565 little-endian). Return 0 to continue, non-zero to abort the frame. */
typedef int (*brs_flush_cb)(void *user, const uint16_t *pfb, int16_t y, int16_t rows);

/* Called when a button / item with action="name" is tapped. */
typedef void (*brs_action_cb)(void *user, const char *action);

/* Optional glyph fallback. `x`, `y` = top-left of the glyph cell in pixels,
 * `scale` = integer pixel multiplier. Return the advance in pixels, or 0 when
 * the code point is unknown (a '?' box is then drawn). */
typedef int16_t (*brs_glyph_cb)(void *user, uint32_t cp, int16_t x, int16_t y,
                                uint8_t scale, uint16_t color);

typedef struct {
    int16_t width;      /* panel width in pixels                       */
    int16_t height;     /* panel height in pixels                      */
    void *arena;        /* 2 * arena_bytes of caller-owned RAM         */
    uint32_t arena_bytes; /* bytes per slot                            */
    uint16_t *pfb;      /* band buffer, >= width * BRS_BAND pixels     */
    uint32_t pfb_pixels;
    brs_flush_cb flush;
    brs_action_cb action;
    brs_glyph_cb glyph;
    void *user;
} brs_config_t;

/* Initialises the context in caller memory `ctx_mem` (at least
 * brs_context_size() bytes, 8-byte aligned). Returns 0 on success. */
uint32_t brs_context_size(void);
int brs_init(void *ctx_mem, const brs_config_t *cfg);
brs_ctx_t *brs_from_mem(void *ctx_mem);

/* ---- streaming page loader ------------------------------------------- */
int brs_page_begin(brs_ctx_t *ctx);
int brs_page_feed(brs_ctx_t *ctx, const void *data, uint32_t len);
/* 0 = page installed, -1 = parse error / overflow (previous page kept). */
int brs_page_end(brs_ctx_t *ctx);

/* ---- variables ({{name}} substitution inside text) ------------------- */
int brs_set_var(brs_ctx_t *ctx, const char *name, const char *value);
/* Invalidates the frame so the next brs_tick() redraws. */
void brs_invalidate(brs_ctx_t *ctx);

/* ---- input & loop ---------------------------------------------------- */
/* pressed=1 on finger-down, 0 on release. Returns 1 when a control was hit. */
int brs_touch(brs_ctx_t *ctx, int16_t x, int16_t y, int pressed);
/* Call from the main loop. Redraws only when dirty; returns 1 when a frame
 * was drawn. Never blocks, never animates. */
int brs_tick(brs_ctx_t *ctx);
/* Forces an immediate full-band redraw. Returns flush's non-zero value (or 0). */
int brs_render(brs_ctx_t *ctx);
/* Taps the control with the given action as if touched (for tests / wake). */
int brs_invoke(brs_ctx_t *ctx, const char *action);

#ifdef __cplusplus
}
#endif
#endif /* BRSUI_MICRO_H */

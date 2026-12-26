/* Reference glue for ESP32 + SPI LCD; header-only, no SDK dependency. */
#ifndef BRS_ESP32_PORT_H
#define BRS_ESP32_PORT_H
#include "../../brsui_micro.h"
#include <string.h>

typedef struct {
    int16_t width, height;
    void (*draw_band)(void *io, int16_t x0, int16_t y0, int16_t w, int16_t h, const uint16_t *px);
    void *io;
    void (*on_action)(void *io, const char *action);
    int16_t (*font_glyph)(void *io, uint32_t cp, int16_t x, int16_t y, uint8_t scale, uint16_t color);
} brs_esp32_t;

static int brs_esp32_flush(void *u, const uint16_t *pfb, int16_t y, int16_t rows) {
    brs_esp32_t *p = (brs_esp32_t *)u;
    p->draw_band(p->io, 0, y, p->width, rows, pfb);
    return 0;
}
static void brs_esp32_action(void *u, const char *a) {
    brs_esp32_t *p = (brs_esp32_t *)u;
    if (p->on_action) p->on_action(p->io, a);
}
static int16_t brs_esp32_glyph(void *u, uint32_t cp, int16_t x, int16_t y, uint8_t scale, uint16_t color) {
    brs_esp32_t *p = (brs_esp32_t *)u;
    return p->font_glyph ? p->font_glyph(p->io, cp, x, y, scale, color) : 0;
}
static inline void brs_esp32_fill_config(brs_esp32_t *p, brs_config_t *cfg, void *arena, uint32_t slot_bytes,
                                         uint16_t *pfb, void *ctx_mem) {
    memset(cfg, 0, sizeof(*cfg));
    cfg->width = p->width; cfg->height = p->height;
    cfg->arena = arena; cfg->arena_bytes = slot_bytes;
    cfg->pfb = pfb; cfg->pfb_pixels = (uint32_t)p->width * BRS_BAND;
    cfg->flush = brs_esp32_flush; cfg->action = brs_esp32_action; cfg->glyph = brs_esp32_glyph;
    cfg->user = p; (void)ctx_mem;
}
#endif

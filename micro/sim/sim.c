/* Host simulator for better-rsui micro: streams a page in small chunks,
 * renders band-by-band into a full framebuffer and writes a binary PPM.
 *
 *   sim <page.xml> <out.ppm> [--width W] [--height H] [--chunk N]
 *       [--touch X Y] [--invoke ACTION] [--var name=value ...]
 */
#include "../brsui_micro.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SIM_W 240
#define SIM_H 240

typedef struct {
    uint16_t fb[SIM_W * SIM_H];
    int w, h, flushes;
    char last_action[64];
} sim_t;

static int on_flush(void *user, const uint16_t *pfb, int16_t y, int16_t rows) {
    sim_t *s = (sim_t *)user;
    for (int r = 0; r < rows && y + r < s->h; r++)
        memcpy(&s->fb[(y + r) * s->w], &pfb[r * s->w], (size_t)s->w * 2u);
    s->flushes++;
    return 0;
}

static void on_action(void *user, const char *action) {
    sim_t *s = (sim_t *)user;
    snprintf(s->last_action, sizeof(s->last_action), "%s", action);
    printf("[action] %s\n", action);
}

/* A tiny 8x8 "glyph" for non-ASCII code points so CJK labels show as blocks. */
static int16_t on_glyph(void *user, uint32_t cp, int16_t x, int16_t y, uint8_t scale, uint16_t color) {
    (void)cp;
    if (x < 0) return (int16_t)(8 * scale); /* measure pass */
    /* draw a hollow block in the final framebuffer to show where the MCU
     * would blit a glyph from its external CJK font ROM */
    sim_t *s = (sim_t *)user;
    for (int r = 0; r < 8 * scale; r++) for (int c = 0; c < 8 * scale; c++) {
        if (r < scale || r >= 7 * scale || c < scale || c >= 7 * scale) {
            int px = x + c, py = y + r;
            if (px >= 0 && px < s->w && py >= 0 && py < s->h) s->fb[py * s->w + px] = color;
        }
    }
    return (int16_t)(8 * scale);
}

int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: %s page.xml out.ppm [--width W] [--height H] [--chunk N] [--touch X Y] [--invoke A] [--var k=v]\n", argv[0]); return 2; }
    static sim_t sim;
    static uint8_t arena[2 * 16384];
    static uint16_t pfb[SIM_W * BRS_BAND];
    static uint64_t ctx_mem[512];
    int w = SIM_W, h = SIM_H, chunk = 5, touch = 0, tx = 0, ty = 0;
    const char *invoke = NULL;
    for (int i = 3; i < argc; i++) {
        if (!strcmp(argv[i], "--width") && i + 1 < argc) w = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--height") && i + 1 < argc) h = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--chunk") && i + 1 < argc) chunk = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--touch") && i + 2 < argc) { touch = 1; tx = atoi(argv[++i]); ty = atoi(argv[++i]); }
        else if (!strcmp(argv[i], "--invoke") && i + 1 < argc) invoke = argv[++i];
        else if (!strcmp(argv[i], "--var") && i + 1 < argc) { i++; /* applied after init */ }
    }
    if (w > SIM_W) w = SIM_W;
    if (h > SIM_H) h = SIM_H;
    sim.w = w; sim.h = h;
    brs_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.width = (int16_t)w; cfg.height = (int16_t)h;
    cfg.arena = arena; cfg.arena_bytes = sizeof(arena) / 2;
    cfg.pfb = pfb; cfg.pfb_pixels = (uint32_t)sizeof(pfb) / 2;
    cfg.flush = on_flush; cfg.action = on_action; cfg.glyph = on_glyph; cfg.user = &sim;
    if (brs_init(ctx_mem, &cfg) != 0) { fprintf(stderr, "init failed\n"); return 1; }
    brs_ctx_t *ctx = brs_from_mem(ctx_mem);
    for (int i = 3; i < argc; i++) {
        if (!strcmp(argv[i], "--var") && i + 1 < argc) {
            char buf[64]; snprintf(buf, sizeof(buf), "%s", argv[++i]);
            char *eq = strchr(buf, '='); if (eq) { *eq = 0; brs_set_var(ctx, buf, eq + 1); }
        }
    }
    FILE *f = fopen(argv[1], "rb");
    if (!f) { perror(argv[1]); return 1; }
    static char xml[65536];
    size_t n = fread(xml, 1, sizeof(xml), f); fclose(f);
    if (brs_page_begin(ctx) != 0) { fprintf(stderr, "begin failed\n"); return 1; }
    if (chunk < 1) chunk = 1;
    for (size_t off = 0; off < n; off += (size_t)chunk) {
        uint32_t len = (uint32_t)(n - off < (size_t)chunk ? n - off : (size_t)chunk);
        if (brs_page_feed(ctx, xml + off, len) != 0) { fprintf(stderr, "feed error\n"); return 1; }
    }
    if (brs_page_end(ctx) != 0) { fprintf(stderr, "page rejected\n"); return 1; }
    printf("[pages] installed %zu bytes in %d-byte chunks (%d bands/flush=%d)\n", n, chunk, h, 0);
    if (invoke) { brs_invoke(ctx, invoke); }
    if (touch) {
        int hit = brs_touch(ctx, (int16_t)tx, (int16_t)ty, 1);
        brs_tick(ctx);
        brs_touch(ctx, (int16_t)tx, (int16_t)ty, 0);
        printf("[touch] (%d,%d) hit=%d action=%s\n", tx, ty, hit, sim.last_action[0] ? sim.last_action : "-");
    }
    brs_tick(ctx);
    sim.flushes = 0;
    brs_render(ctx);
    printf("[render] %dx%d bands_flushed=%d version=%s\n", w, h, sim.flushes, BRS_VERSION);
    FILE *o = fopen(argv[2], "wb");
    if (!o) { perror(argv[2]); return 1; }
    fprintf(o, "P6\n%d %d\n255\n", w, h);
    for (int i = 0; i < w * h; i++) {
        uint16_t p = sim.fb[i];
        unsigned char rgb[3] = { (unsigned char)(((p >> 11) & 31) * 255 / 31),
                                 (unsigned char)(((p >> 5) & 63) * 255 / 63),
                                 (unsigned char)((p & 31) * 255 / 31) };
        fwrite(rgb, 1, 3, o);
    }
    fclose(o);
    return 0;
}

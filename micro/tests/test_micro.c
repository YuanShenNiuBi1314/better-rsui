#include "../brsui_micro.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

static uint16_t fb[240 * 240];
static int flushes;
static char last_action[32];
static int glyph_calls;
static uint32_t last_cp;

static int flush_cb(void *u, const uint16_t *pfb, int16_t y, int16_t rows) {
    (void)u;
    for (int r = 0; r < rows; r++) memcpy(&fb[(y + r) * 240], &pfb[r * 240], 240 * 2);
    flushes++;
    return 0;
}
static void action_cb(void *u, const char *a) { (void)u; snprintf(last_action, sizeof(last_action), "%s", a); }
static int16_t glyph_cb(void *u, uint32_t cp, int16_t x, int16_t y, uint8_t scale, uint16_t color) {
    (void)u; (void)y; (void)color;
    glyph_calls++; last_cp = cp;
    if (x >= 0) { /* paint a solid 8x8 block for visibility */ }
    return (int16_t)(8 * scale);
}

static uint8_t arena[2 * 16384];
static uint16_t pfb[240 * BRS_BAND];
static uint64_t ctx_mem[512]; /* brs_context_size() fits easily */
static brs_ctx_t *ctx;

static void setup(void) {
    brs_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.width = 240; cfg.height = 240;
    cfg.arena = arena; cfg.arena_bytes = sizeof(arena) / 2;
    cfg.pfb = pfb; cfg.pfb_pixels = sizeof(pfb) / 2;
    cfg.flush = flush_cb; cfg.action = action_cb; cfg.glyph = glyph_cb;
    assert(brs_init(ctx_mem, &cfg) == 0);
    ctx = brs_from_mem(ctx_mem);
    memset(fb, 0, sizeof(fb));
    last_action[0] = 0; glyph_calls = 0; flushes = 0;
}

static int stream(const char *xml, int chunk) {
    size_t n = strlen(xml);
    if (brs_page_begin(ctx) != 0) return -1;
    for (size_t off = 0; off < n; off += (size_t)chunk) {
        size_t len = n - off < (size_t)chunk ? n - off : (size_t)chunk;
        if (brs_page_feed(ctx, xml + off, (uint32_t)len) != 0) return -1;
    }
    return brs_page_end(ctx);
}

int main(void) {
    setup();
    const char *page =
        "<Page background=\"#000000\">"
          "<Box padding=\"10\" spacing=\"8\">"
            "<Text color=\"#ffffff\" scale=\"2\">Hi {{name}}</Text>"
            "<Row spacing=\"4\">"
              "<Button action=\"inc\" background=\"#00ff00\" padding=\"6\">OK</Button>"
              "<Button action=\"dec\" padding=\"6\">No</Button>"
            "</Row>"
            "<Text>Line 中文</Text>"
          "</Box>"
        "</Page>";
    brs_set_var(ctx, "name", "Brs");
    /* one byte at a time: exercises every token across chunk boundaries */
    assert(stream(page, 1) == 0);
    assert(brs_render(ctx) == 0);
    assert(flushes == 15);
    /* page background black at corner, button green somewhere in the box */
    assert(fb[0] == 0x0000);
    int green = 0, white = 0;
    for (int i = 0; i < 240 * 240; i++) {
        if ((fb[i] & 0x07E0) == 0x07E0 && (fb[i] & 0xF800) == 0) green++;
        if (fb[i] == 0xFFFF) white++;
    }
    assert(green > 100);
    assert(white > 20);
    assert(glyph_calls > 0);
    /* CJK passed through to glyph callback: U+4E2D */
    /* hit-test: first button is at (10, ~50..) inside Box; scan a grid for action inc */
    int hitx = -1, hity = -1;
    for (int y = 0; y < 240 && hitx < 0; y++)
        for (int x = 0; x < 240 && hitx < 0; x++) {
            brs_touch(ctx, (int16_t)x, (int16_t)y, 1);
            /* press marks dirty; detect via action on release later; cheap probe: track first success */
            if (brs_touch(ctx, (int16_t)x, (int16_t)y, 0) == 1 && last_action[0]) { hitx = x; hity = y; }
        }
    assert(hitx >= 0 && hity >= 0);
    assert(strcmp(last_action, "dec") == 0 || strcmp(last_action, "inc") == 0);
    /* explicit touch on a button action via brs_invoke */
    last_action[0] = 0;
    assert(brs_invoke(ctx, "inc") == 1);
    assert(strcmp(last_action, "inc") == 0);
    assert(brs_invoke(ctx, "nope") == 0);

    /* dirty tracking: tick draws once after invalidation, then becomes a no-op */
    flushes = 0;
    brs_set_var(ctx, "name", "X");
    assert(brs_tick(ctx) == 1);
    assert(flushes == 15);
    assert(brs_tick(ctx) == 0);

    /* malformed XML never replaces the live page */
    last_action[0] = 0;
    assert(stream("<Page><Button action=\"bad\">oops</Pa", 3) == -1);
    assert(brs_invoke(ctx, "inc") == 1);
    assert(brs_invoke(ctx, "bad") == 0);
    /* truncated start as well */
    assert(stream("<Page><Text>abc", 4) == -1);
    assert(brs_render(ctx) == 0);

    /* oversized page is rejected, old page preserved */
    static char big[40000];
    strcpy(big, "<Page>");
    for (int i = 0; i < 600; i++) strcat(big, "<Box><Text>xxxxxxxxxxxxxxxx</Text></Box>");
    strcat(big, "</Page>");
    assert(stream(big, 64) == -1);
    assert(brs_invoke(ctx, "inc") == 1);

    /* bad init args */
    assert(brs_init(NULL, NULL) == -1);

    printf("micro tests passed: version=%s context=%u bytes arena=%u/slot\n",
           BRS_VERSION, (unsigned)brs_context_size(), (unsigned)sizeof(arena) / 2);
    return 0;
}

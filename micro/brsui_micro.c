/* better-rsui 0.3.0-micro -- see brsui_micro.h for the contract. */
#include "brsui_micro.h"

#include <string.h>

#define BRS_MAX_DEPTH 16
#define BRS_MAX_VARS 8
#define BRS_NAME_CAP 16
#define BRS_VAL_CAP 32
#define BRS_ACTION_CAP 20
#define BRS_VAR_NAME_CAP 12
#define BRS_VAR_VAL_CAP 24

enum { K_PAGE, K_BOX, K_ROW, K_TEXT, K_BUTTON, K_LIST, K_ITEM, K_COUNT };
static const char *const k_tag_names[K_COUNT] = {
    "Page", "Box", "Row", "Text", "Button", "List", "Item",
};

enum { F_HAS_BG = 1, F_PRESSED = 2 };

typedef struct {
    int16_t parent, first, last, next;
    int16_t lx, ly, lw, lh; /* absolute layout box, filled by brs_render */
    uint16_t bg, fg;
    uint16_t w, h; /* explicit size, 0 = auto */
    uint16_t tx_start, tx_len;
    uint8_t kind, flags, pad, gap, scale;
    char action[BRS_ACTION_CAP];
} brs_node_t;

typedef struct {
    char name[BRS_VAR_NAME_CAP];
    char value[BRS_VAR_VAL_CAP];
    uint8_t used;
} brs_var_t;

struct brs_ctx {
    brs_config_t cfg;
    uint8_t *arena;
    uint32_t slot_bytes;
    uint8_t active_slot;
    uint8_t dirty;

    /* active page accessors live in the active slot */
    brs_node_t *nodes;
    uint32_t node_count, node_cap;
    char *strs;
    uint32_t str_used, str_cap;
    int16_t root;

    /* parser state (operates on the staging slot) */
    uint8_t parsing, perr, doc_done, closing, selfclose, saw_name, cur_pushed;
    uint32_t saved_nodes, saved_strs;
    int16_t saved_root;
    uint8_t st; /* 0 text, 1 '<', 2 name, 3 attr-name, 4 '=', 5 val, 6 after-val, 7 gt/selfclose, 8 comment */
    uint8_t quote, comment_dashes;
    char name[BRS_NAME_CAP];
    uint8_t name_len;
    char attr[BRS_NAME_CAP];
    uint8_t attr_len;
    char val[BRS_VAL_CAP];
    uint8_t val_len, val_overflow;
    int16_t stack[BRS_MAX_DEPTH];
    uint8_t depth;
    int16_t cur; /* node being built / receiving attributes */

    /* input */
    int16_t press_idx;
    uint8_t touch_down;

    brs_var_t vars[BRS_MAX_VARS];
};

/* ------------------------------------------------------------------ */
/* 5x7 ASCII font, column-major (bit 0 = top row). 0x20..0x7E.          */
/* ------------------------------------------------------------------ */
static const uint8_t k_font5x7[95][5] = {
    {0x00,0x00,0x00,0x00,0x00},{0x00,0x00,0x5F,0x00,0x00},{0x00,0x07,0x00,0x07,0x00},{0x14,0x7F,0x14,0x7F,0x14},
    {0x24,0x2A,0x7F,0x2A,0x12},{0x23,0x13,0x08,0x64,0x62},{0x36,0x49,0x55,0x22,0x50},{0x00,0x05,0x03,0x00,0x00},
    {0x00,0x1C,0x22,0x41,0x00},{0x00,0x41,0x22,0x1C,0x00},{0x14,0x08,0x3E,0x08,0x14},{0x08,0x08,0x3E,0x08,0x08},
    {0x00,0x50,0x30,0x00,0x00},{0x08,0x08,0x08,0x08,0x08},{0x00,0x60,0x60,0x00,0x00},{0x20,0x10,0x08,0x04,0x02},
    {0x3E,0x51,0x49,0x45,0x3E},{0x00,0x42,0x7F,0x40,0x00},{0x42,0x61,0x51,0x49,0x46},{0x21,0x41,0x45,0x4B,0x31},
    {0x18,0x14,0x12,0x7F,0x10},{0x27,0x45,0x45,0x45,0x39},{0x3C,0x4A,0x49,0x49,0x30},{0x01,0x71,0x09,0x05,0x03},
    {0x36,0x49,0x49,0x49,0x36},{0x06,0x49,0x49,0x29,0x1E},{0x00,0x36,0x36,0x00,0x00},{0x00,0x56,0x36,0x00,0x00},
    {0x08,0x14,0x22,0x41,0x00},{0x14,0x14,0x14,0x14,0x14},{0x00,0x41,0x22,0x14,0x08},{0x02,0x01,0x51,0x09,0x06},
    {0x32,0x49,0x79,0x41,0x3E},{0x7E,0x11,0x11,0x11,0x7E},{0x7F,0x49,0x49,0x49,0x36},{0x3E,0x41,0x41,0x41,0x22},
    {0x7F,0x41,0x41,0x22,0x1C},{0x7F,0x49,0x49,0x49,0x41},{0x7F,0x09,0x09,0x09,0x01},{0x3E,0x41,0x49,0x49,0x7A},
    {0x7F,0x08,0x08,0x08,0x7F},{0x00,0x41,0x7F,0x41,0x00},{0x20,0x40,0x41,0x3F,0x01},{0x7F,0x08,0x14,0x22,0x41},
    {0x7F,0x40,0x40,0x40,0x40},{0x7F,0x02,0x0C,0x02,0x7F},{0x7F,0x04,0x08,0x10,0x7F},{0x3E,0x41,0x41,0x41,0x3E},
    {0x7F,0x09,0x09,0x09,0x06},{0x3E,0x41,0x51,0x21,0x5E},{0x7F,0x09,0x19,0x29,0x46},{0x46,0x49,0x49,0x49,0x31},
    {0x01,0x01,0x7F,0x01,0x01},{0x3F,0x40,0x40,0x40,0x3F},{0x1F,0x20,0x40,0x20,0x1F},{0x3F,0x40,0x38,0x40,0x3F},
    {0x63,0x14,0x08,0x14,0x63},{0x07,0x08,0x70,0x08,0x07},{0x61,0x51,0x49,0x45,0x43},{0x00,0x7F,0x41,0x41,0x00},
    {0x02,0x04,0x08,0x10,0x20},{0x00,0x41,0x41,0x7F,0x00},{0x04,0x02,0x01,0x02,0x04},{0x40,0x40,0x40,0x40,0x40},
    {0x00,0x01,0x02,0x04,0x00},{0x20,0x54,0x54,0x54,0x78},{0x7F,0x48,0x44,0x44,0x38},{0x38,0x44,0x44,0x44,0x20},
    {0x38,0x44,0x44,0x48,0x7F},{0x38,0x54,0x54,0x54,0x18},{0x08,0x7E,0x09,0x01,0x02},{0x0C,0x52,0x52,0x52,0x3E},
    {0x7F,0x08,0x04,0x04,0x78},{0x00,0x44,0x7D,0x40,0x00},{0x20,0x40,0x44,0x3D,0x00},{0x7F,0x10,0x28,0x44,0x00},
    {0x00,0x41,0x7F,0x40,0x00},{0x7C,0x04,0x18,0x04,0x78},{0x7C,0x08,0x04,0x04,0x78},{0x38,0x44,0x44,0x44,0x38},
    {0x7C,0x14,0x14,0x14,0x08},{0x08,0x14,0x14,0x18,0x7C},{0x7C,0x08,0x04,0x04,0x08},{0x48,0x54,0x54,0x54,0x20},
    {0x04,0x3F,0x44,0x40,0x20},{0x3C,0x40,0x40,0x20,0x7C},{0x1C,0x20,0x40,0x20,0x1C},{0x3C,0x40,0x30,0x40,0x3C},
    {0x44,0x28,0x10,0x28,0x44},{0x0C,0x50,0x50,0x50,0x3C},{0x44,0x64,0x54,0x4C,0x44},{0x00,0x08,0x36,0x41,0x00},
    {0x00,0x00,0x7F,0x00,0x00},{0x00,0x41,0x36,0x08,0x00},{0x10,0x08,0x08,0x10,0x08},
};

uint32_t brs_context_size(void) { return (uint32_t)sizeof(brs_ctx_t); }
brs_ctx_t *brs_from_mem(void *ctx_mem) { return (brs_ctx_t *)ctx_mem; }

/* ------------------------------------------------------------------ */
/* Arena slot helpers                                                   */
/* ------------------------------------------------------------------ */
static uint8_t *slot_base(brs_ctx_t *c, uint8_t slot) {
    return c->arena + (uint32_t)slot * c->slot_bytes;
}

static void slot_use(brs_ctx_t *c, uint8_t slot) {
    uint8_t *base = slot_base(c, slot);
    uint32_t half = c->slot_bytes / 2u;
    c->nodes = (brs_node_t *)base;
    c->node_cap = half / (uint32_t)sizeof(brs_node_t);
    if (c->node_cap > 30000u) c->node_cap = 30000u;
    c->strs = (char *)(base + half);
    c->str_cap = c->slot_bytes - half;
}

static int16_t node_new(brs_ctx_t *c, uint8_t kind) {
    if (c->node_count >= c->node_cap) { c->perr = 1; return -1; }
    int16_t idx = (int16_t)c->node_count++;
    brs_node_t *n = &c->nodes[idx];
    memset(n, 0, sizeof(*n));
    n->kind = kind;
    n->parent = c->depth ? c->stack[c->depth - 1] : -1;
    n->first = n->last = n->next = -1;
    n->tx_start = n->tx_len = 0;
    n->fg = 0xFFFF;
    n->scale = 1;
    n->pad = (kind == K_ITEM || kind == K_BUTTON) ? 4 : (kind == K_PAGE ? 4 : 0);
    n->gap = (kind == K_ROW || kind == K_BOX || kind == K_LIST || kind == K_PAGE) ? 2 : 0;
    n->bg = (kind == K_PAGE) ? 0x10A2 : (kind == K_BUTTON ? 0x2B5F : 0x2945);
    n->flags = (kind == K_PAGE || kind == K_BUTTON || kind == K_LIST) ? F_HAS_BG : 0;
    if (n->parent >= 0) {
        brs_node_t *p = &c->nodes[n->parent];
        if (p->last >= 0) c->nodes[p->last].next = idx; else p->first = idx;
        p->last = idx;
    } else {
        if (c->root >= 0) { c->perr = 1; return -1; }
        c->root = idx;
    }
    return idx;
}

static void node_text_push(brs_ctx_t *c, int16_t idx, char ch) {
    if (idx < 0 || c->perr) return;
    brs_node_t *n = &c->nodes[idx];
    if (n->kind != K_TEXT && n->kind != K_BUTTON && n->kind != K_ITEM) return;
    if (n->tx_len == 0 && (ch == ' ' || ch == '\n' || ch == '\r' || ch == '\t')) return;
    if (c->str_used >= c->str_cap) return; /* truncate silently */
    if (n->tx_len == 0xFFFF) return;
    if (n->tx_len == 0) n->tx_start = (uint16_t)c->str_used;
    c->strs[c->str_used++] = ch;
    n->tx_len++;
}

static void trim_texts(brs_ctx_t *c) {
    for (uint32_t i = 0; i < c->node_count; i++) {
        brs_node_t *n = &c->nodes[i];
        while (n->tx_len > 0) {
            char ch = c->strs[n->tx_start + n->tx_len - 1];
            if (ch == ' ' || ch == '\n' || ch == '\r' || ch == '\t') n->tx_len--; else break;
        }
    }
}

/* ------------------------------------------------------------------ */
/* Colours & attributes                                                 */
/* ------------------------------------------------------------------ */
static uint8_t hex_digit(char ch) {
    if (ch >= '0' && ch <= '9') return (uint8_t)(ch - '0');
    if (ch >= 'a' && ch <= 'f') return (uint8_t)(ch - 'a' + 10);
    if (ch >= 'A' && ch <= 'F') return (uint8_t)(ch - 'A' + 10);
    return 0;
}

static int parse_color(const char *s, uint8_t len, uint16_t *out) {
    if (len < 4 || s[0] != '#') return 0;
    uint8_t r, g, b;
    if (len >= 7) {
        r = (uint8_t)((hex_digit(s[1]) << 4) | hex_digit(s[2]));
        g = (uint8_t)((hex_digit(s[3]) << 4) | hex_digit(s[4]));
        b = (uint8_t)((hex_digit(s[5]) << 4) | hex_digit(s[6]));
    } else {
        r = (uint8_t)(hex_digit(s[1]) * 17);
        g = (uint8_t)(hex_digit(s[2]) * 17);
        b = (uint8_t)(hex_digit(s[3]) * 17);
    }
    *out = (uint16_t)(((uint16_t)(r >> 3) << 11) | ((uint16_t)(g >> 2) << 5) | (uint16_t)(b >> 3));
    return 1;
}

static int ci_eq(const char *a, const char *b) {
    while (*a && *b) {
        char x = *a++, y = *b++;
        if (x >= 'A' && x <= 'Z') x = (char)(x + 32);
        if (y >= 'A' && y <= 'Z') y = (char)(y + 32);
        if (x != y) return 0;
    }
    return *a == *b;
}

static void apply_attr(brs_ctx_t *c, int16_t idx, const char *name, const char *val, uint8_t len) {
    if (idx < 0 || c->perr) return;
    brs_node_t *n = &c->nodes[idx];
    uint16_t col;
    if (ci_eq(name, "background") || ci_eq(name, "bg")) {
        if (parse_color(val, len, &col)) { n->bg = col; n->flags |= F_HAS_BG; }
    } else if (ci_eq(name, "color") || ci_eq(name, "fg")) {
        if (parse_color(val, len, &col)) n->fg = col;
    } else if (ci_eq(name, "action") || ci_eq(name, "onclick")) {
        uint8_t k = 0;
        for (uint8_t i = 0; i < len && k < BRS_ACTION_CAP - 1; i++) n->action[k++] = val[i];
        n->action[k] = '\0';
    } else {
        uint32_t v = 0; uint8_t got = 0;
        for (uint8_t i = 0; i < len; i++) {
            if (val[i] >= '0' && val[i] <= '9') { v = v * 10 + (uint32_t)(val[i] - '0'); got = 1; }
            else break;
        }
        if (!got) return;
        if (ci_eq(name, "padding") || ci_eq(name, "pad")) n->pad = (uint8_t)(v > 60 ? 60 : v);
        else if (ci_eq(name, "spacing") || ci_eq(name, "gap")) n->gap = (uint8_t)(v > 60 ? 60 : v);
        else if (ci_eq(name, "width")) n->w = (uint16_t)(v > 32000 ? 32000 : v);
        else if (ci_eq(name, "height")) n->h = (uint16_t)(v > 32000 ? 32000 : v);
        else if (ci_eq(name, "scale") || ci_eq(name, "font")) n->scale = (uint8_t)(v < 1 ? 1 : (v > 4 ? 4 : v));
    }
}

/* ------------------------------------------------------------------ */
/* Streaming XML parser                                                 */
/* ------------------------------------------------------------------ */
static int tag_kind(const char *name) {
    for (int i = 0; i < K_COUNT; i++) if (ci_eq(name, k_tag_names[i])) return i;
    return -1;
}

static void finish_open(brs_ctx_t *c) {
    int k = tag_kind(c->name);
    uint8_t kind = (uint8_t)(k < 0 ? K_BOX : k);
    c->cur = node_new(c, kind);
    c->cur_pushed = 0;
}

/* Pushes the node built by finish_open onto the open-element stack. */
static void push_open(brs_ctx_t *c) {
    if (c->cur < 0 || c->selfclose || c->cur_pushed) return;
    if (c->depth >= BRS_MAX_DEPTH) { c->perr = 1; return; }
    c->stack[c->depth++] = c->cur;
    c->cur_pushed = 1;
}

static void finish_close(brs_ctx_t *c) {
    if (c->depth == 0) { c->perr = 1; return; }
    int16_t idx = c->stack[c->depth - 1];
    int k = tag_kind(c->name);
    if (k >= 0 && (uint8_t)k != c->nodes[idx].kind) { c->perr = 1; return; }
    c->depth--;
    if (c->depth == 0) c->doc_done = 1;
}

static void feed_byte(brs_ctx_t *c, uint8_t b) {
    char ch = (char)b;
    if (c->perr) return;
    switch (c->st) {
    case 0: /* text */
        if (ch == '<') { c->st = 1; }
        else if (c->depth > 0) node_text_push(c, c->stack[c->depth - 1], ch);
        else if (ch != ' ' && ch != '\n' && ch != '\r' && ch != '\t') c->perr = 1;
        break;
    case 1: /* after '<' */
        c->name_len = 0; c->closing = 0; c->selfclose = 0; c->saw_name = 0; c->cur = -1; c->cur_pushed = 0;
        if (ch == '/') { c->closing = 1; c->st = 2; }
        else if (ch == '!') { c->st = 8; c->comment_dashes = 0; }
        else if (ch == '?') { c->st = 8; c->comment_dashes = 200; } /* '?' decl: skip to '>' */
        else if (ch == ' ') { c->st = 1; }
        else if (ch == '>' || ch == '<') { c->perr = 1; }
        else {
            if (c->name_len < BRS_NAME_CAP - 1) c->name[c->name_len++] = ch;
            c->name[c->name_len] = '\0';
            c->st = 2;
        }
        break;
    case 2: /* tag name */
        if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') {
            c->saw_name = 1;
            if (c->closing) c->st = 7; else c->st = 3;
        } else if (ch == '>') {
            c->saw_name = 1;
            c->selfclose = 0;
            if (c->closing) finish_close(c); else { finish_open(c); push_open(c); }
            if (c->parsing && !c->perr) c->st = 0;
        } else if (ch == '/') {
            c->saw_name = 1;
            c->selfclose = 1;
            if (!c->closing) finish_open(c);
            c->st = 7;
        } else {
            if (c->name_len < BRS_NAME_CAP - 1) c->name[c->name_len++] = ch;
            c->name[c->name_len] = '\0';
        }
        break;
    case 3: /* whitespace between attributes; '>' or '/' or next attr */
        if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') break;
        if (ch == '>') {
            if (c->closing) finish_close(c);
            else { if (c->cur < 0) finish_open(c); push_open(c); }
            c->st = 0;
            break;
        }
        if (ch == '/') { c->selfclose = 1; c->st = 7; break; }
        if (c->cur < 0) finish_open(c);
        c->attr_len = 0;
        c->attr[c->attr_len++] = ch;
        c->attr[c->attr_len] = '\0';
        c->st = 9;
        break;
    case 9: /* attr name chars */
        if (ch == '=') {
            c->st = 5; c->val_len = 0; c->val_overflow = 0; c->quote = 0;
        } else if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') {
            c->st = 4;
        } else if (ch == '>') {
            c->st = 3;
            feed_byte(c, (uint8_t)'>');
        } else if (ch == '/') {
            c->st = 3;
            feed_byte(c, (uint8_t)'/');
        } else {
            if (c->attr_len < BRS_NAME_CAP - 1) c->attr[c->attr_len++] = ch;
            c->attr[c->attr_len] = '\0';
        }
        break;
    case 4: /* expect '=' or whitespace */
        if (ch == '=') { c->st = 5; c->val_len = 0; c->val_overflow = 0; c->quote = 0; }
        else if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') { /* wait */ }
        else if (ch == '>') { c->st = 3; feed_byte(c, (uint8_t)'>'); }
        else if (ch == '/') { c->st = 3; feed_byte(c, (uint8_t)'/'); }
        else { /* boolean attr / malformed: skip */ }
        break;
    case 5: /* value start or content */
        if (c->quote == 0) {
            if (ch == '"' || ch == '\'') { c->quote = b; }
            else if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') { /* wait */ }
            else if (ch == '>') { apply_attr(c, c->cur, c->attr, c->val, c->val_len); c->st = 3; feed_byte(c, (uint8_t)'>'); }
            else {
                c->quote = 1; /* unquoted */
                if (c->val_len < BRS_VAL_CAP - 1) c->val[c->val_len++] = ch;
            }
        } else if (c->quote == 1) {
            if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') {
                c->val[c->val_len] = '\0';
                apply_attr(c, c->cur, c->attr, c->val, c->val_len);
                c->st = 3; /* also handles '>' and '/' */
            } else if (ch == '>') {
                c->val[c->val_len] = '\0';
                apply_attr(c, c->cur, c->attr, c->val, c->val_len);
                c->st = 3;
                feed_byte(c, (uint8_t)'>');
            } else if (ch == '/') {
                c->val[c->val_len] = '\0';
                apply_attr(c, c->cur, c->attr, c->val, c->val_len);
                c->st = 3;
                feed_byte(c, (uint8_t)'/');
            } else if (c->val_len < BRS_VAL_CAP - 1) c->val[c->val_len++] = ch;
        } else {
            if ((uint8_t)ch == c->quote) {
                c->val[c->val_len] = '\0';
                apply_attr(c, c->cur, c->attr, c->val, c->val_len);
                c->quote = 0;
                c->st = 3; /* allow whitespace, '>', '/' or next attr */
                /* mark: next non-space in state 3 should start a new attr */
                c->attr_len = 0; c->attr[0] = '\0';
                c->st = 10;
            } else if (c->val_len < BRS_VAL_CAP - 1) c->val[c->val_len++] = ch;
        }
        break;
    case 10: /* after quoted value: whitespace, '>', '/', or next attr char */
        if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') break;
        if (ch == '>') { c->st = 3; feed_byte(c, (uint8_t)'>'); break; }
        if (ch == '/') { c->selfclose = 1; c->st = 7; break; }
        c->attr_len = 0;
        if (c->attr_len < BRS_NAME_CAP - 1) c->attr[c->attr_len++] = ch;
        c->attr[c->attr_len] = '\0';
        c->st = 9;
        break;
    case 7: /* expect '>' (closing tag or self-close) */
        if (ch == '>') {
            if (c->closing) finish_close(c); else push_open(c);
            c->st = 0;
        } else if (ch == '/' && !c->closing) {
            c->selfclose = 1;
        } else if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') {
            /* tolerate trailing blanks before '>' */
        } else {
            c->perr = 1;
        }
        break;
    case 8: /* comment / PI */
        if (c->comment_dashes == 200) {
            if (ch == '>') c->st = 0;
        } else if (ch == '-') {
            if (c->comment_dashes < 2) c->comment_dashes++;
        } else if (ch == '>' && c->comment_dashes >= 2) {
            c->st = 0;
            c->comment_dashes = 0;
        } else {
            c->comment_dashes = 0;
        }
        break;
    default:
        c->perr = 1;
        break;
    }
    /* auto-close of self-closing tags pushed accidentally is prevented above */
}

int brs_page_begin(brs_ctx_t *c) {
    if (!c || c->parsing) return -1;
    c->saved_nodes = c->node_count; c->saved_strs = c->str_used; c->saved_root = c->root;
    slot_use(c, (uint8_t)(1 - c->active_slot));
    c->node_count = 0; c->str_used = 0; c->root = -1; c->cur = -1; c->cur_pushed = 0;
    c->perr = 0; c->doc_done = 0; c->depth = 0; c->st = 0; c->cur = -1;
    c->closing = 0; c->selfclose = 0;
    c->parsing = 1;
    return 0;
}

static void abort_page(brs_ctx_t *c) {
    c->parsing = 0;
    c->perr = 0;
    slot_use(c, c->active_slot);
    c->node_count = c->saved_nodes;
    c->str_used = c->saved_strs;
    c->root = c->saved_root;
}

int brs_page_feed(brs_ctx_t *c, const void *data, uint32_t len) {
    if (!c || !c->parsing) return -1;
    const uint8_t *p = (const uint8_t *)data;
    for (uint32_t i = 0; i < len && !c->perr; i++) feed_byte(c, p[i]);
    if (c->perr) {
        /* aborts the transfer immediately and keeps the live page/input intact */
        abort_page(c);
        return -1;
    }
    return 0;
}

int brs_page_end(brs_ctx_t *c) {
    if (!c || !c->parsing) return -1;
    c->parsing = 0;
    if (c->perr || !c->doc_done || c->root < 0 || c->depth != 0) {
        abort_page(c);
        return -1;
    }
    trim_texts(c);
    c->active_slot = (uint8_t)(1 - c->active_slot);
    c->dirty = 1;
    c->press_idx = -1;
    c->touch_down = 0;
    return 0;
}

/* ------------------------------------------------------------------ */
/* Text helpers                                                         */
/* ------------------------------------------------------------------ */
static const char *find_var(brs_ctx_t *c, const char *name, uint8_t len) {
    for (int i = 0; i < BRS_MAX_VARS; i++) {
        brs_var_t *v = &c->vars[i];
        if (!v->used) continue;
        uint8_t k = 0;
        while (k < len && v->name[k] && v->name[k] == name[k]) k++;
        if (k == len && v->name[k] == '\0') return v->value;
    }
    return "?";
}

static uint32_t utf8_decode(const uint8_t *s, uint32_t len, uint32_t i, uint32_t *adv) {
    uint8_t b = s[i];
    if (b < 0x80) { *adv = 1; return b; }
    if ((b & 0xE0) == 0xC0 && i + 1 < len) { *adv = 2; return ((uint32_t)(b & 0x1F) << 6) | (s[i + 1] & 0x3F); }
    if ((b & 0xF0) == 0xE0 && i + 2 < len) {
        *adv = 3;
        return ((uint32_t)(b & 0x0F) << 12) | ((uint32_t)(s[i + 1] & 0x3F) << 6) | (s[i + 2] & 0x3F);
    }
    if ((b & 0xF8) == 0xF0 && i + 3 < len) {
        *adv = 4;
        return ((uint32_t)(b & 0x07) << 18) | ((uint32_t)(s[i + 1] & 0x3F) << 12) |
               ((uint32_t)(s[i + 2] & 0x3F) << 6) | (s[i + 3] & 0x3F);
    }
    *adv = 1;
    return 0xFFFD;
}

/* Iterates glyphs, expanding {{var}}. Calls sink for each code point.
 * sink returns 1 (measure) or advance (draw). */
typedef struct {
    const uint8_t *p;
    uint32_t len, i;
    uint8_t scale, in_var;
    char vbuf[BRS_VAR_VAL_CAP];
    uint32_t vi, vlen;
} text_iter_t;

static int iter_next(brs_ctx_t *c, text_iter_t *it, uint32_t *cp) {
    for (;;) {
        if (it->in_var) {
            if (it->vi < it->vlen) {
                uint32_t adv;
                *cp = utf8_decode((const uint8_t *)it->vbuf, it->vlen, it->vi, &adv);
                it->vi += adv;
                return 1;
            }
            it->in_var = 0;
        }
        if (it->i >= it->len) return 0;
        if (it->p[it->i] == '{' && it->i + 1 < it->len && it->p[it->i + 1] == '{') {
            uint32_t k = it->i + 2, e = k;
            while (e < it->len && e < k + BRS_VAR_NAME_CAP && it->p[e] != '}') e++;
            if (e + 1 < it->len && it->p[e] == '}' && it->p[e + 1] == '}') {
                const char *v = find_var(c, (const char *)it->p + k, (uint8_t)(e - k));
                it->vlen = (uint32_t)strlen(v);
                if (it->vlen >= BRS_VAR_VAL_CAP) it->vlen = BRS_VAR_VAL_CAP - 1;
                memcpy(it->vbuf, v, it->vlen);
                it->vi = 0; it->in_var = 1; it->i = e + 2;
                continue;
            }
        }
        uint32_t adv;
        *cp = utf8_decode(it->p, it->len, it->i, &adv);
        it->i += adv;
        return 1;
    }
}

static uint16_t glyph_advance(brs_ctx_t *c, uint32_t cp, uint8_t scale, int draw, int16_t x, int16_t y, uint16_t color) {
    if (cp >= 0x20 && cp <= 0x7E) return (uint16_t)(6 * scale);
    if (c->cfg.glyph) {
        int16_t adv = c->cfg.glyph(c->cfg.user, cp, draw ? x : (int16_t)-1, draw ? y : (int16_t)-1, scale, color);
        if (adv > 0) return (uint16_t)adv;
    }
    return (uint16_t)(6 * scale); /* '?' box */
}

static uint16_t text_width(brs_ctx_t *c, const char *text, uint32_t len, uint8_t scale) {
    text_iter_t it;
    memset(&it, 0, sizeof(it));
    it.p = (const uint8_t *)text; it.len = len; it.scale = scale;
    uint32_t cp, w = 0;
    while (iter_next(c, &it, &cp)) w += glyph_advance(c, cp, scale, 0, 0, 0, 0);
    return (uint16_t)(w > 0xFFFF ? 0xFFFF : w);
}

/* ------------------------------------------------------------------ */
/* Layout                                                               */
/* ------------------------------------------------------------------ */
static uint16_t wrap_max(uint16_t a, uint16_t b) { return a > b ? a : b; }

static void measure(brs_ctx_t *c, int16_t idx) {
    brs_node_t *n = &c->nodes[idx];
    int16_t child_avail = (int16_t)c->cfg.width;
    if (n->kind == K_TEXT) {
        n->lw = (int16_t)text_width(c, n->tx_len ? c->strs + n->tx_start : "", n->tx_len, n->scale);
        n->lh = (int16_t)(7 * n->scale);
    } else if (n->kind == K_BUTTON) {
        n->lw = (int16_t)(text_width(c, n->tx_len ? c->strs + n->tx_start : "", n->tx_len, n->scale) + 2u * n->pad);
        n->lh = (int16_t)(7 * n->scale + 2u * n->pad);
    } else {
        uint16_t sw = 0, sh = 0, cnt = 0, maxw = 0, maxh = 0;
        for (int16_t ch = n->first; ch >= 0; ch = c->nodes[ch].next) {
            measure(c, ch);
            brs_node_t *k = &c->nodes[ch];
            if (n->kind == K_ROW) {
                sw = (uint16_t)(sw + (uint16_t)k->lw);
                maxh = wrap_max(maxh, (uint16_t)k->lh);
            } else {
                sh = (uint16_t)(sh + (uint16_t)k->lh);
                maxw = wrap_max(maxw, (uint16_t)k->lw);
            }
            cnt++;
        }
        uint16_t gap_total = (uint16_t)(cnt > 1 ? (cnt - 1) * n->gap : 0);
        if (n->kind == K_ROW) {
            n->lw = (int16_t)(sw + gap_total + 2u * n->pad);
            n->lh = (int16_t)(maxh + 2u * n->pad);
        } else {
            n->lw = (int16_t)(maxw + 2u * n->pad);
            n->lh = (int16_t)(sh + gap_total + 2u * n->pad);
            (void)child_avail;
        }
    }
    if (n->kind == K_PAGE) {
        n->lw = c->cfg.width;
        n->lh = c->cfg.height;
    } else {
        if (n->w) n->lw = (int16_t)n->w;
        if (n->h) n->lh = (int16_t)n->h;
    }
}

static void layout(brs_ctx_t *c, int16_t idx, int16_t x, int16_t y, int16_t w, int16_t h) {
    brs_node_t *n = &c->nodes[idx];
    n->lx = x; n->ly = y; n->lw = w; n->lh = h;
    int16_t ix = (int16_t)(x + n->pad), iy = (int16_t)(y + n->pad);
    int16_t iw = (int16_t)(w - 2 * n->pad), ih = (int16_t)(h - 2 * n->pad);
    if (n->kind == K_TEXT || n->kind == K_BUTTON || n->kind == K_ITEM) {
        for (int16_t ch = n->first; ch >= 0; ch = c->nodes[ch].next) {
            layout(c, ch, ix, iy, c->nodes[ch].lw, c->nodes[ch].lh);
        }
        return;
    }
    if (n->kind == K_ROW) {
        int16_t cx = ix;
        for (int16_t ch = n->first; ch >= 0; ch = c->nodes[ch].next) {
            brs_node_t *k = &c->nodes[ch];
            layout(c, ch, cx, iy, k->lw, (k->h ? k->lh : ih));
            cx = (int16_t)(cx + c->nodes[ch].lw + n->gap);
        }
    } else {
        int16_t cy = iy;
        for (int16_t ch = n->first; ch >= 0; ch = c->nodes[ch].next) {
            brs_node_t *k = &c->nodes[ch];
            int16_t cw = k->w ? k->lw : ((k->kind == K_BOX || k->kind == K_LIST) && iw > 0 ? iw : k->lw);
            if (cw > iw && iw > 0 && k->kind != K_TEXT) cw = iw;
            int16_t ch_h = k->h ? k->lh : c->nodes[ch].lh;
            layout(c, ch, ix, cy, cw, ch_h);
            cy = (int16_t)(cy + ch_h + n->gap);
        }
    }
    (void)ih;
}

/* ------------------------------------------------------------------ */
/* Rendering                                                            */
/* ------------------------------------------------------------------ */
static void fill_rect(brs_ctx_t *c, int16_t x, int16_t y, int16_t w, int16_t h, uint16_t color, int16_t by, int16_t bh) {
    int16_t x0 = x < 0 ? 0 : x, y0 = y < by ? by : y;
    int16_t x1 = (int16_t)(x + w), y1 = (int16_t)(y + h);
    if (x1 > c->cfg.width) x1 = c->cfg.width;
    if (y1 > (int16_t)(by + bh)) y1 = (int16_t)(by + bh);
    for (int16_t yy = y0; yy < y1; yy++) {
        uint16_t *row = c->cfg.pfb + (uint32_t)(yy - by) * (uint32_t)c->cfg.width;
        for (int16_t xx = x0; xx < x1; xx++) row[xx] = color;
    }
}

static void draw_cp(brs_ctx_t *c, uint32_t cp, int16_t x, int16_t y, uint8_t scale, uint16_t color, int16_t by, int16_t bh) {
    if (cp >= 0x20 && cp <= 0x7E) {
        const uint8_t *g = k_font5x7[cp - 0x20];
        for (int col = 0; col < 5; col++) {
            uint8_t bits = g[col];
            for (int row = 0; row < 7; row++) {
                if (!(bits & (1u << row))) continue;
                int16_t px = (int16_t)(x + col * scale), py = (int16_t)(y + row * scale);
                fill_rect(c, px, py, scale, scale, color, by, bh);
            }
        }
    } else if (c->cfg.glyph) {
        c->cfg.glyph(c->cfg.user, cp, x, y, scale, color);
    } else {
        /* unknown glyph: hollow box 5x7 */
        fill_rect(c, x, y, 5 * scale, scale, color, by, bh);
        fill_rect(c, x, (int16_t)(y + 6 * scale), 5 * scale, scale, color, by, bh);
        fill_rect(c, x, y, scale, 7 * scale, color, by, bh);
        fill_rect(c, (int16_t)(x + 4 * scale), y, scale, 7 * scale, color, by, bh);
    }
}

static void draw_text(brs_ctx_t *c, const char *text, uint32_t len, int16_t x, int16_t y, uint8_t scale, uint16_t color, int16_t by, int16_t bh) {
    if (y + 7 * scale <= by || y >= by + bh) return;
    text_iter_t it;
    memset(&it, 0, sizeof(it));
    it.p = (const uint8_t *)text; it.len = len; it.scale = scale;
    uint32_t cp;
    int16_t cx = x;
    while (iter_next(c, &it, &cp)) {
        draw_cp(c, cp, cx, y, scale, color, by, bh);
        cx = (int16_t)(cx + glyph_advance(c, cp, scale, 0, 0, 0, color));
        if (cx > c->cfg.width) break;
    }
}

static void draw_node(brs_ctx_t *c, int16_t idx, int16_t by, int16_t bh) {
    brs_node_t *n = &c->nodes[idx];
    if (n->ly + n->lh <= by || n->ly >= by + bh) return;
    if (n->lx + n->lw <= 0 || n->lx >= c->cfg.width) return;
    uint16_t bg = n->bg;
    if ((n->flags & F_PRESSED) && n->kind == K_BUTTON) bg = (uint16_t)((bg >> 1) & 0x7BEF);
    if (n->flags & F_HAS_BG) fill_rect(c, n->lx, n->ly, n->lw, n->lh, bg, by, bh);
    for (int16_t ch = n->first; ch >= 0; ch = c->nodes[ch].next) draw_node(c, ch, by, bh);
    if (n->tx_len) {
        const char *t = c->strs + n->tx_start;
        int16_t tw = (int16_t)text_width(c, t, n->tx_len, n->scale);
        int16_t tx = (int16_t)(n->lx + n->pad), ty = (int16_t)(n->ly + n->pad);
        if (n->kind == K_BUTTON || n->kind == K_ITEM) {
            int16_t inner_w = (int16_t)(n->lw - 2 * n->pad);
            if (inner_w > tw) tx = (int16_t)(tx + (inner_w - tw) / 2);
            int16_t inner_h = (int16_t)(n->lh - 2 * n->pad);
            if (inner_h > 7 * n->scale) ty = (int16_t)(ty + (inner_h - 7 * n->scale) / 2);
        }
        draw_text(c, t, n->tx_len, tx, ty, n->scale, n->fg, by, bh);
    }
}

int brs_render(brs_ctx_t *c) {
    if (!c || !c->cfg.pfb || c->root < 0) return 0;
    c->dirty = 0;
    brs_node_t *root = &c->nodes[c->root];
    root->lx = 0; root->ly = 0; root->lw = c->cfg.width; root->lh = c->cfg.height;
    measure(c, c->root);
    layout(c, c->root, 0, 0, c->cfg.width, c->cfg.height);
    uint16_t page_bg = (root->flags & F_HAS_BG) ? root->bg : 0x10A2;
    for (int16_t y = 0; y < c->cfg.height; y = (int16_t)(y + BRS_BAND)) {
        int16_t rows = (int16_t)(c->cfg.height - y < BRS_BAND ? c->cfg.height - y : BRS_BAND);
        uint32_t px = (uint32_t)c->cfg.width * (uint32_t)rows;
        if (px > c->cfg.pfb_pixels) px = c->cfg.pfb_pixels;
        for (uint32_t i = 0; i < px; i++) c->cfg.pfb[i] = page_bg;
        draw_node(c, c->root, y, rows);
        if (c->cfg.flush) {
            int rc = c->cfg.flush(c->cfg.user, c->cfg.pfb, y, rows);
            if (rc) return rc;
        }
    }
    return 0;
}

/* ------------------------------------------------------------------ */
/* Input                                                                */
/* ------------------------------------------------------------------ */
static int16_t hit_control(brs_ctx_t *c, int16_t x, int16_t y) {
    int16_t best = -1;
    uint16_t count = (uint16_t)c->node_count;
    for (uint16_t i = 0; i < count; i++) {
        brs_node_t *n = &c->nodes[i];
        if (n->action[0] == '\0') continue;
        if (x >= n->lx && x < n->lx + n->lw && y >= n->ly && y < n->ly + n->lh) best = (int16_t)i;
    }
    return best;
}

int brs_invoke(brs_ctx_t *c, const char *action) {
    if (!c || !action || c->root < 0) return 0;
    for (uint16_t i = 0; i < (uint16_t)c->node_count; i++) {
        if (ci_eq(c->nodes[i].action, action)) {
            if (c->cfg.action) c->cfg.action(c->cfg.user, c->nodes[i].action);
            return 1;
        }
    }
    return 0;
}

int brs_touch(brs_ctx_t *c, int16_t x, int16_t y, int pressed) {
    if (!c || c->root < 0) return 0;
    if (pressed) {
        int16_t hit = hit_control(c, x, y);
        if (c->press_idx >= 0 && c->press_idx < (int16_t)c->node_count)
            c->nodes[c->press_idx].flags &= (uint8_t)~F_PRESSED;
        c->press_idx = hit;
        c->touch_down = 1;
        if (hit >= 0) { c->nodes[hit].flags |= F_PRESSED; c->dirty = 1; return 1; }
        return 0;
    }
    int16_t hit = hit_control(c, x, y);
    int16_t pressed_idx = c->press_idx;
    c->touch_down = 0;
    c->press_idx = -1;
    if (pressed_idx >= 0 && pressed_idx < (int16_t)c->node_count) {
        c->nodes[pressed_idx].flags &= (uint8_t)~F_PRESSED;
        c->dirty = 1;
        if (hit == pressed_idx && c->nodes[pressed_idx].action[0]) {
            char act[BRS_ACTION_CAP];
            memcpy(act, c->nodes[pressed_idx].action, BRS_ACTION_CAP);
            act[BRS_ACTION_CAP - 1] = '\0';
            if (c->cfg.action) c->cfg.action(c->cfg.user, act);
            return 1;
        }
    }
    return hit >= 0;
}

void brs_invalidate(brs_ctx_t *c) { if (c) c->dirty = 1; }

int brs_tick(brs_ctx_t *c) {
    if (!c || !c->dirty) return 0;
    brs_render(c);
    return 1;
}

int brs_set_var(brs_ctx_t *c, const char *name, const char *value) {
    if (!c || !name || !value) return -1;
    int slot = -1;
    for (int i = 0; i < BRS_MAX_VARS; i++) {
        if (!c->vars[i].used) { if (slot < 0) slot = i; continue; }
        if (ci_eq(c->vars[i].name, name)) { slot = i; break; }
    }
    if (slot < 0) return -1;
    brs_var_t *v = &c->vars[slot];
    uint8_t k = 0;
    while (name[k] && k < BRS_VAR_NAME_CAP - 1) { v->name[k] = name[k]; k++; }
    v->name[k] = '\0';
    k = 0;
    while (value[k] && k < BRS_VAR_VAL_CAP - 1) { v->value[k] = value[k]; k++; }
    v->value[k] = '\0';
    v->used = 1;
    c->dirty = 1;
    return 0;
}

int brs_init(void *ctx_mem, const brs_config_t *cfg) {
    if (!ctx_mem || !cfg || !cfg->arena || cfg->arena_bytes < 1024 || !cfg->pfb ||
        cfg->pfb_pixels < (uint32_t)cfg->width * BRS_BAND || cfg->width <= 0 || cfg->height <= 0)
        return -1;
    brs_ctx_t *c = (brs_ctx_t *)ctx_mem;
    memset(c, 0, sizeof(*c));
    c->cfg = *cfg;
    c->arena = (uint8_t *)cfg->arena;
    c->slot_bytes = cfg->arena_bytes;
    c->active_slot = 0;
    c->root = -1;
    c->press_idx = -1;
    slot_use(c, 0);
    c->dirty = 1;
    return 0;
}

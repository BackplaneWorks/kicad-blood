/* Drives the real library as a C host would: open, read the scene, pick, edit
 * as two actors, undo each, serialize, save. Usage: smoke FILE [OUT] */
#include "../kicad_blood.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define CHECK(c) do { if (!(c)) { const char *m = blood_last_trap_msg(); \
    fprintf(stderr, "%s:%d: %s failed (trap: %s)\n", __FILE__, __LINE__, #c, m ? m : ""); exit(1); } } while (0)
#define S(x) (const uint8_t *)(x), strlen(x)
typedef unsigned long long ull;

static double now(void) { struct timespec t; timespec_get(&t, TIME_UTC); return t.tv_sec * 1e3 + t.tv_nsec / 1e6; }

static uint8_t *text(uint64_t doc, uint64_t *n) {
    CHECK(kb_doc_serialize(doc, NULL, 0, n) == KB_E_SMALL);
    uint8_t *b = malloc(*n + 1);
    CHECK(kb_doc_serialize(doc, b, *n, n) == KB_OK);
    return b;
}

static int same(const kicad_scene_Item *a, const kicad_scene_Item *b) { return a->uuid_hi == b->uuid_hi && a->uuid_lo == b->uuid_lo; }

static int has(uint8_t *json, const char *want) { return strstr((char *)json, want) != NULL; }

/* An area claim stops another actor's commit into it, and nothing else. */
static void claims(uint64_t doc, const kicad_scene_Item *a, const kicad_scene_Item *b) {
    static uint8_t j[1 << 16];
    uint64_t n = 0, t1 = 0, t2 = 0, tx = 0, rev = 0;
    kicad_ffi_Region area = { a->x0, a->y0, a->x1, a->y1, 0 };
    kicad_ffi_Uuid ua = { a->uuid_hi, a->uuid_lo }, ub = { b->uuid_hi, b->uuid_lo };
    CHECK(kb_claim(doc, S("agent:1"), 0, NULL, 0, &area, 1, 60000, &t1) == KB_OK && t1);
    CHECK(kb_claim(doc, S("agent:2"), 0, &ua, 1, &area, 1, 60000, &t2) == KB_E_CLAIMED);
    CHECK(kb_conflict(doc, S("agent:2"), j, sizeof j - 1, &n) == KB_OK);
    j[n] = 0;
    CHECK(has(j, "agent:1") && has(j, "\"area\":[{"));
    /* b moves so that it lands on a's area: refused by geometry, not by uuid. */
    CHECK(kb_tx_begin(doc, S("agent:2"), S("trespass"), &tx) == KB_OK);
    CHECK(kb_tx_move(doc, tx, ub.hi, ub.lo, a->x0 - b->x0, a->y0 - b->y0) == KB_OK);
    CHECK(kb_tx_commit(doc, tx, &rev) == KB_E_CLAIMED);
    CHECK(kb_tx_commit(doc, tx, &rev) == KB_E_NO_TX);
    CHECK(kb_claim_heartbeat(doc, S("agent:1"), t1, 60000) == KB_OK);
    CHECK(kb_claim_release(doc, S("agent:2"), t1) == KB_E_NOT_FOUND);
    /* The person takes the area over; the agent notices at its heartbeat. */
    CHECK(kb_claim(doc, S(""), 1, NULL, 0, &area, 1, 60000, &t2) == KB_OK);
    CHECK(kb_claim_heartbeat(doc, S("agent:1"), t1, 60000) == KB_E_NOT_FOUND);
    CHECK(kb_claim_release(doc, S(""), t2) == KB_OK);
    CHECK(kb_changes(doc, 0, 0, j, sizeof j - 1, &n) == KB_OK);
    j[n] = 0;
    CHECK(has(j, "\"lost\":false") && has(j, "agent move") && !has(j, "trespass") && has(j, "\"bounds\":[{"));
}

/* Rotate, replace, delete and roll back, ending where it started. */
static void others(uint64_t doc, const kicad_scene_Item *a) {
    uint64_t tx = 0, rev = 0, n = 0;
    static uint8_t t1[1 << 24], t2[1 << 24];
    CHECK(kb_item_sexpr(doc, 0, a->uuid_hi, a->uuid_lo, t1, sizeof t1, &n) == KB_OK);
    uint64_t len = n;
    CHECK(kb_tx_begin(doc, S(""), S("turn"), &tx) == KB_OK);
    int32_t r = kb_tx_rotate(doc, tx, a->uuid_hi, a->uuid_lo, 90000000, a->at_x, a->at_y);
    CHECK(r == KB_OK);
    for (int i = 0; i < 3; i++) CHECK(kb_tx_rotate(doc, tx, a->uuid_hi, a->uuid_lo, 90000000, a->at_x, a->at_y) == KB_OK);
    CHECK(kb_tx_delete(doc, tx, a->uuid_hi, a->uuid_lo) == KB_OK);
    CHECK(kb_item_sexpr(doc, tx, a->uuid_hi, a->uuid_lo, t2, sizeof t2, &n) == KB_E_NOT_FOUND);
    CHECK(kb_tx_put(doc, tx, a->uuid_hi, a->uuid_lo, t1, len) == KB_OK);
    CHECK(kb_tx_rollback(doc, tx) == KB_OK);
    CHECK(kb_tx_begin(doc, S(""), S("delete"), &tx) == KB_OK);
    CHECK(kb_tx_delete(doc, tx, a->uuid_hi, a->uuid_lo) == KB_OK);
    CHECK(kb_tx_commit(doc, tx, &rev) == KB_OK);
    CHECK(kb_item_sexpr(doc, 0, a->uuid_hi, a->uuid_lo, t2, sizeof t2, &n) == KB_E_NOT_FOUND);
    CHECK(kb_undo(doc, S("")) == KB_OK);
    CHECK(kb_redo(doc, S("")) == KB_OK);
    CHECK(kb_undo(doc, S("")) == KB_OK);
}

int main(int argc, char **argv) {
    CHECK(argc > 1);
    CHECK(kb_abi_version() == 1);
    uint64_t doc = 0, n = 0;
    double t0 = now();
    CHECK(kb_doc_open(S(argv[1]), &doc) == KB_OK);
    double t1 = now();
    kicad_ffi_Info in;
    CHECK(kb_doc_info(doc, &in) == KB_OK);
    kicad_scene_Prim *prims = calloc(in.prim_count + 1, sizeof *prims);
    kicad_scene_Item *items = calloc(in.item_count + 1, sizeof *items);
    kicad_scene_Pt *pts = calloc(in.point_count + 1, sizeof *pts);
    uint8_t *str = calloc(in.string_bytes + 1, 1);
    double t2 = now();
    CHECK(kb_scene_prims(doc, prims, in.prim_count, &n) == KB_OK && n == in.prim_count);
    CHECK(kb_scene_items(doc, items, in.item_count, &n) == KB_OK && n == in.item_count);
    CHECK(kb_scene_points(doc, pts, in.point_count, &n) == KB_OK && n == in.point_count);
    CHECK(kb_scene_strings(doc, str, in.string_bytes, &n) == KB_OK && n == in.string_bytes);
    double t3 = now();
    printf("open+scene %.1f ms, copy %.1f ms, kind %u, %llu items, %llu prims, %llu points, box %.3f,%.3f..%.3f,%.3f mm\n",
        t1 - t0, t3 - t2, in.kind, (ull)in.item_count, (ull)in.prim_count, (ull)in.point_count,
        in.x0 / 1e6, in.y0 / 1e6, in.x1 / 1e6, in.y1 / 1e6);

    for (uint64_t i = 0; i < in.prim_count; i++) {
        CHECK(prims[i].item < in.item_count);
        CHECK((uint64_t)prims[i].first + prims[i].count <= (prims[i].kind == KB_PRIM_TEXT ? in.string_bytes : in.point_count));
    }

    /* The anchor of every track, via and drawn pad must pick that item. */
    static uint32_t hits[65536];
    uint64_t tried = 0, found = 0;
    for (uint64_t i = 0; i < in.item_count && tried < 500; i++) {
        uint32_t k = items[i].kind;
        if ((k != KB_ITEM_PAD && k != KB_ITEM_TRACK && k != KB_ITEM_VIA && k != KB_ITEM_WIRE) || !items[i].prim_count) continue;
        tried++;
        CHECK(kb_hit_test(doc, items[i].at_x, items[i].at_y, 0, NULL, 0, hits, 65536, &n) == KB_OK);
        for (uint64_t j = 0; j < n; j++) if (hits[j] == i) { found++; break; }
    }
    printf("picked %llu of %llu\n", (ull)found, (ull)tried);
    CHECK(found == tried);

    uint64_t len0, len1;
    uint8_t *before = text(doc, &len0);
    /* Two actors keep transactions open at the same time. */
    kicad_scene_Item pick[2];
    int have = 0;
    for (uint64_t i = 0; i < in.item_count && have < 2; i++)
        /* In a footprint file the footprint has no id and its children are edited. */
        if ((items[i].parent == KB_NONE || (in.kind == KB_DOC_FOOTPRINT_FILE && !items[items[i].parent].uuid_hi)) && items[i].uuid_hi && items[i].prim_count && items[i].kind != KB_ITEM_DIMENSION) pick[have++] = items[i];
    if (have == 2) {
        uint64_t a = 0, b = 0, rev = 0;
        CHECK(kb_tx_begin(doc, S(""), S("person move"), &a) == KB_OK);
        CHECK(kb_tx_begin(doc, S("agent:1"), S("agent move"), &b) == KB_OK);
        CHECK(kb_tx_move(doc, a, pick[0].uuid_hi, pick[0].uuid_lo, 1270000, -2540000) == KB_OK);
        CHECK(kb_tx_move(doc, b, pick[1].uuid_hi, pick[1].uuid_lo, 2540000, 0) == KB_OK);
        double t4 = now();
        int32_t ca = kb_tx_commit(doc, a, &rev);
        int32_t cb = kb_tx_commit(doc, b, &rev);
        printf("commit person %d, agent %d, revision %llu\n", ca, cb, (ull)rev);
        CHECK(ca == KB_OK && cb == KB_OK);
        kicad_ffi_Info in2;
        CHECK(kb_doc_info(doc, &in2) == KB_OK);
        printf("commit+rebuild %.1f ms\n", now() - t4);
        CHECK(in2.dirty == 1 && in2.item_count == in.item_count);
        CHECK(kb_scene_items(doc, items, in.item_count, &n) == KB_OK);
        for (uint64_t i = 0; i < n; i++) {
            if (same(&items[i], &pick[0])) CHECK(items[i].x0 == pick[0].x0 + 1270000 && items[i].y0 == pick[0].y0 - 2540000);
            if (same(&items[i], &pick[1])) CHECK(items[i].x1 == pick[1].x1 + 2540000 && items[i].y1 == pick[1].y1);
        }
        if (in.kind == KB_DOC_FOOTPRINT_FILE) {
            const char *line = "(fp_line (start 0 0) (end 1.5 0) (stroke (width 0.1) (type solid)) (layer \"F.Fab\") (uuid \"00000000-0000-4000-8000-00000000adde\"))";
            CHECK(kb_tx_begin(doc, S(""), S("add"), &a) == KB_OK);
            CHECK(kb_tx_put(doc, a, 0x4000, 0x800000000000addeull, S(line)) == KB_OK);
            CHECK(kb_tx_commit(doc, a, &rev) == KB_OK);
            CHECK(kb_doc_info(doc, &in2) == KB_OK && in2.item_count == in.item_count + 1);
        }
        if (argc > 2) CHECK(kb_doc_save(doc, S(argv[2])) == KB_OK);
        if (in.kind == KB_DOC_FOOTPRINT_FILE) CHECK(kb_undo(doc, S("")) == KB_OK);
        CHECK(kb_undo(doc, S("")) == KB_OK);
        CHECK(kb_undo(doc, S("agent:1")) == KB_OK);
        claims(doc, &pick[0], &pick[1]);
        others(doc, &pick[0]);
    }
    uint8_t *after = text(doc, &len1);
    CHECK(len0 == len1 && memcmp(before, after, len0) == 0);
    CHECK(kb_doc_close(doc) == KB_OK);
    CHECK(kb_doc_close(doc) == KB_E_HANDLE);
    CHECK(kb_doc_info(doc, &in) == KB_E_HANDLE);
    CHECK(kb_doc_open_bytes(S("(kicad_pcb"), &doc) == KB_E_PARSE);
    CHECK(kb_doc_open_bytes(S("(other)"), &doc) == KB_E_FORMAT);
    puts("ok");
    return 0;
}

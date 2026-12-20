// All sequencing, mixing and sample decoding belong to libxmp-lite.
#include "xmp.h"
#undef malloc
#undef calloc
#undef realloc

// libxmp-lite loads synchronously. Charge every allocation through player
// start, including freed scratch and the full new size of each realloc.
// No further allocation is needed for frame playback, reposition or teardown.
#ifdef _MSC_VER
#define LOCAL __declspec(thread)
#else
#define LOCAL _Thread_local
#endif
static LOCAL size_t remaining;
static LOCAL int exhausted;

static int debit(size_t bytes) {
    if (bytes > remaining) {
        exhausted = 1;
        return 0;
    }
    remaining -= bytes;
    return 1;
}

void *ax_xmp_malloc(size_t n) {
    return debit(n) ? malloc(n) : NULL;
}

void *ax_xmp_calloc(size_t n, size_t size) {
    if (size && n > remaining / size) {
        exhausted = 1;
        return NULL;
    }
    return debit(n * size) ? calloc(n, size) : NULL;
}

void *ax_xmp_realloc(void *p, size_t n) {
    return debit(n) ? realloc(p, n) : NULL;
}

xmp_context ax_xmp_open(const void *bytes, long length, const char *format,
                        size_t *budget, int *error) {
    struct xmp_test_info test;
    xmp_context ctx = NULL;
    remaining = *budget;
    exhausted = 0;
    *error = 0;
    if (xmp_test_module_from_memory(bytes, length, &test) ||
        strcmp(test.type, format)) {
        *error = 1;
    } else if (!(ctx = xmp_create_context()) ||
               xmp_load_module_from_memory(ctx, bytes, length) ||
               xmp_start_player(ctx, 48000, 0)) {
        *error = 2;
    }
    if (exhausted) *error = 3;
    if (*error && ctx) {
        xmp_free_context(ctx);
        ctx = NULL;
    }
    *budget -= remaining;
    remaining = 0;
    return ctx;
}

int ax_xmp_seek(xmp_context ctx, int order) {
    xmp_restart_module(ctx);
    // Position zero is represented by -1. Selecting it also leaves any
    // subsong we were in. libxmp ignores jumps to the current order, so
    // anchor at row zero before a nonzero jump (no audio is rendered).
    if (xmp_set_position(ctx, 0) != -1) return 0;
    if (!order) return 1;
    return xmp_set_row(ctx, 0) == 0 && xmp_set_position(ctx, order) == order;
}

int ax_xmp_frame(xmp_context ctx, const short **pcm, int *loops) {
    struct xmp_frame_info frame;
    int status = xmp_play_frame(ctx);
    if (status == -XMP_END) return 0;
    if (status) return -1;
    xmp_get_frame_info(ctx, &frame);
    if (frame.buffer_size <= 0 || frame.buffer_size / 2 > frame.total_size ||
        frame.buffer_size % 4 || !frame.buffer) return -1;
    *pcm = frame.buffer;
    *loops = frame.loop_count;
    return frame.buffer_size / 4;
}

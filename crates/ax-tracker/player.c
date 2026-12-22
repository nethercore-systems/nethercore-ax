// All sequencing, mixing and sample decoding belong to libxmp-lite.
#include "xmp.h"
#undef malloc
#undef calloc
#undef realloc
#undef free
#include "common.h"
#include "hio.h"
#include "loaders/it.h"

// it_load.c tolerates a failed decompress and substitutes silence. For admission
// use the same decoder, retaining one block and checking the return value.
long ax_xmp_it_size(const unsigned char *bytes, long size, int frames,
                    int flags, int convert) {
    MFILE mem = {bytes, 0, size, NULL};
    HIO_HANDLE reader = {0};
    uint8 scratch[65536];
    int16 pcm[16384];
    int channels = (flags & IT_SMP_STEREO) ? 2 : 1;
    int wide = flags & IT_SMP_16BIT;
    int block = wide ? 16384 : 32768;
    int delta = convert & IT_CVT_DIFF;
    reader.type = HIO_HANDLE_TYPE_MEMORY;
    reader.size = size;
    reader.handle.mem = &mem;
    while (channels--) {
        int left = frames;
        while (left > 0) {
            int n = left < block ? left : block;
            int status = wide
                ? itsex_decompress16(&reader, pcm, n, scratch, sizeof(scratch), delta)
                : itsex_decompress8(&reader, (uint8 *)pcm, n, scratch, sizeof(scratch), delta);
            if (status || hio_error(&reader)) return -1;
            left -= n;
        }
    }
    return hio_tell(&reader);
}

// libxmp-lite loads synchronously. Charge every allocation through player
// start, including freed scratch and the full new size of each realloc.
// No further allocation is needed for frame playback, reposition or teardown.
#ifdef _MSC_VER
#define LOCAL __declspec(thread)
#else
#define LOCAL _Thread_local
#endif
// Players are thread-bound. Link the library's allocations so a failed
// open can release unfinished work even before xmp_end_player is valid.
typedef union Block Block;
union Block {
    long double align; /* Widest scalar used by the lite sources. */
    struct {
        Block *next;
        Block **link;
        size_t bytes;
    } data;
};
static LOCAL Block *live;
static LOCAL size_t remaining;
static LOCAL int exhausted;

static int charge(size_t n) {
    if (remaining < sizeof(Block) || n > remaining - sizeof(Block)) {
        exhausted = 1;
        return 0;
    }
    remaining -= sizeof(Block) + n;
    return 1;
}

void *ax_xmp_malloc(size_t n) {
    Block *b;
    if (!charge(n)) return NULL;
    b = malloc(sizeof(Block) + n);
    if (!b) {
        exhausted = 1;
        return NULL;
    }
    b->data.bytes = n;
    b->data.link = &live;
    b->data.next = live;
    if (live) live->data.link = &b->data.next;
    live = b;
    return b + 1;
}

void ax_xmp_free(void *p) {
    if (p) {
        Block *b = (Block *)p - 1;
        *b->data.link = b->data.next;
        if (b->data.next) b->data.next->data.link = b->data.link;
        free(b);
    }
}

void *ax_xmp_calloc(size_t n, size_t size) {
    void *p;
    if (size && n > remaining / size) {
        exhausted = 1;
        return NULL;
    }
    p = ax_xmp_malloc(n * size);
    if (p) memset(p, 0, n * size);
    return p;
}

void *ax_xmp_realloc(void *p, size_t n) {
    void *next;
    size_t capacity = p ? ((Block *)p - 1)->data.bytes : 0;
    // Keep the original storage while the loader resizes related arrays.
    // Charge every request even if it can reuse the existing block.
    if (p && n <= capacity) return charge(n) ? p : NULL;
    next = ax_xmp_malloc(n);
    if (p && next) {
        memcpy(next, p, capacity);
        ax_xmp_free(p);
    }
    return next;
}

size_t ax_xmp_live_bytes(void) {
    size_t bytes = 0;
    Block *b;
    for (b = live; b; b = b->data.next) bytes += sizeof(Block) + b->data.bytes;
    return bytes;
}

xmp_context ax_xmp_open(const void *bytes, long length, const char *format,
                        size_t *budget, int *error) {
    struct xmp_test_info test;
    Block *before = live;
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
    if (*error) {
        if (ctx) xmp_free_context(ctx);
        // The player can fail after creating the mixer but before entering
        // PLAYING. libxmp cannot end that player. Release this open's tail.
        while (live != before) ax_xmp_free(live + 1);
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

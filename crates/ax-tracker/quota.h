// Forced into the pinned lite sources only. Include libc before replacing
// its allocation calls so declarations and the host CRT remain untouched.
#include <stdlib.h>
#include <string.h>

void *ax_xmp_malloc(size_t);
void *ax_xmp_calloc(size_t, size_t);
void *ax_xmp_realloc(void *, size_t);
void ax_xmp_free(void *);
#define malloc ax_xmp_malloc
#define calloc ax_xmp_calloc
#define realloc ax_xmp_realloc
#define free ax_xmp_free

/* WASI Preview 1 holds open descriptors outside linear memory. Refuse a
 * snapshot while a dynamic descriptor is live, or after a guest replaces a
 * preopen. Linker wrappers see the same calls made by Ruby and Rust's libc. */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <wasi/api.h>

#define MAX_FDS 65536u
static uint8_t open_bits[MAX_FDS / 8];
static uint32_t opened;
static bool unsafe_to_snapshot;

static bool set_open(__wasi_fd_t fd, bool open)
{
    if (fd >= MAX_FDS) {
        unsafe_to_snapshot = true;
        return false;
    }
    uint8_t mask = (uint8_t)(1u << (fd % 8));
    uint8_t *bits = &open_bits[fd / 8];
    bool was_open = (*bits & mask) != 0;
    if (open && !was_open) {
        *bits |= mask;
        ++opened;
    } else if (!open && was_open) {
        *bits &= (uint8_t)~mask;
        --opened;
    }
    return was_open;
}

extern __wasi_errno_t __real___wasi_path_open(__wasi_fd_t, __wasi_lookupflags_t,
    const char *, __wasi_oflags_t, __wasi_rights_t, __wasi_rights_t,
    __wasi_fdflags_t, __wasi_fd_t *);
extern __wasi_errno_t __real___wasi_fd_close(__wasi_fd_t);
extern __wasi_errno_t __real___wasi_fd_renumber(__wasi_fd_t, __wasi_fd_t);

__wasi_errno_t __wrap___wasi_path_open(__wasi_fd_t fd, __wasi_lookupflags_t flags,
    const char *path, __wasi_oflags_t oflags, __wasi_rights_t base,
    __wasi_rights_t inherit, __wasi_fdflags_t fdflags, __wasi_fd_t *out)
{
    __wasi_errno_t r = __real___wasi_path_open(fd, flags, path, oflags, base, inherit, fdflags, out);
    if (r == 0) set_open(*out, true);
    return r;
}

__wasi_errno_t __wrap___wasi_fd_close(__wasi_fd_t fd)
{
    __wasi_errno_t r = __real___wasi_fd_close(fd);
    if (r == 0 && !set_open(fd, false)) unsafe_to_snapshot = true;
    return r;
}

__wasi_errno_t __wrap___wasi_fd_renumber(__wasi_fd_t fd, __wasi_fd_t to)
{
    __wasi_errno_t r = __real___wasi_fd_renumber(fd, to);
    /* Renumbering can replace a preopen or move a stream. Conservatively
     * refuse saves after any real renumber instead of losing that effect. */
    if (r == 0 && fd != to) unsafe_to_snapshot = true;
    return r;
}

int susanoo_guest_no_open_files(void) { return !unsafe_to_snapshot && opened == 0; }

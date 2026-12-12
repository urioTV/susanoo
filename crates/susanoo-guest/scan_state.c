/* CRuby's `wasm/machine.c`, with the collector's stack scan made aware of Asyncify's state.
 *
 * Why this file exists
 * --------------------
 * On WASI the collector cannot see the values living in wasm locals, so CRuby spills the C stack into a buffer (an
 * Asyncify unwind, rewound afterwards) and marks that buffer. That spill is itself an unwind, and Binaryen's Asyncify
 * has exactly one state machine: a spill begun while another unwind or rewind is in flight overlaps it. The first one's
 * rewind then replays a frame that is no longer in the state it left, and the guest is corrupted.
 *
 * Measured on the real game (Infinite Fusion, a wild battle every ~150 frames, desktop `run_guest`):
 *  - unpatched, the guest traps about half the runs - a memory fault on a garbage address inside dlmalloc, or a call
 *    through an out-of-bounds table index. With CRuby's asserts on, it aborts in `wasm/setjmp.c` with
 *    "unexpected state", which is the overlap itself;
 *  - with this file, 8 runs of 3000 frames (five battles each) were clean.
 *
 * Two rules do it:
 *  1. a spill is never started while the state machine is busy (`susanoo_asyncify_state`, answered by the host from
 *     the module's own `asyncify_get_state` export) - the frames being replayed still have their values in the shadow
 *     stack, which the collector scans separately;
 *  2. once a spill is in flight the collector is held off until the end of the step, so no second collection can start
 *     inside its rewind. It is held off with the "no rest" call (this runs inside the collector, where `rb_gc_disable`
 *     is a bug) and let go at the next hand-back (`susanoo_gc_window_close`), outside every collection.
 *
 * The buffer is 24 KiB to match the pinned ruby.wasm archive's own `machine.o`, which this object replaces: the object
 * is linked before `libruby-static.a` and defines every symbol that member does.
 *
 * Upstream source: ruby/ruby 3.4.1, `wasm/machine.c` (Ruby licence, BSD-2-Clause).
 */

#include <stdlib.h>
#include "wasm/machine.h"
#include "wasm/asyncify.h"

#ifndef WASM_SCAN_STACK_BUFFER_SIZE
# define WASM_SCAN_STACK_BUFFER_SIZE 24576
#endif

/* The host answers with Binaryen Asyncify's state: 0 idle, 1 unwinding, 2 rewinding. */
__attribute__((import_module("env"), import_name("asyncify_state")))
int susanoo_asyncify_state(void);

/* The parts of the collector's own API this needs (`gc.c`). */
unsigned int rb_gc_disable_no_rest(void);
unsigned int rb_gc_enable(void);

struct asyncify_buf {
    void *top;
    void *end;
    uint8_t buffer[WASM_SCAN_STACK_BUFFER_SIZE];
};

static void
init_asyncify_buf(struct asyncify_buf* buf)
{
    buf->top = &buf->buffer[0];
    buf->end = &buf->buffer[WASM_SCAN_STACK_BUFFER_SIZE];
}

static void *_rb_wasm_active_scan_buf = NULL;

/* The VM is up: only then are the collector calls below valid. */
static int armed = 0;

/* The collector was on when the current spill window opened, and is to be let go at the next hand-back. */
static int collector_held = 0;

int
susanoo_gc_window_arm(void)
{
    armed = 1;
    return 0;
}

int
susanoo_gc_window_close(void)
{
    if (collector_held) {
        collector_held = 0;
        rb_gc_enable();
    }
    return 0;
}

void
rb_wasm_scan_locals(rb_wasm_scan_func scan)
{
    static struct asyncify_buf buf;
    static int spilling = 0;
    if (!spilling) {
        /* Another unwind or rewind is in flight: starting a spill now would overlap it. */
        if (susanoo_asyncify_state() != 0) return;
        spilling = 1;
        init_asyncify_buf(&buf);
        _rb_wasm_active_scan_buf = &buf;
        /* No collection may start inside this window: its rewind replays frames that can allocate, and a spill started
         * from one of them overlaps this one. `rb_gc_disable` would run the pending collection's rest and is a bug
         * inside a collection, so the "no rest" call is used. */
        if (armed && rb_gc_disable_no_rest() == 0) collector_held = 1;
        asyncify_start_unwind(&buf);
    } else {
        asyncify_stop_rewind();
        spilling = 0;
        _rb_wasm_active_scan_buf = NULL;
        scan(buf.top, buf.end);
    }
}

static void *rb_wasm_stack_base = NULL;

__attribute__((constructor))
int
rb_wasm_record_stack_base(void)
{
    rb_wasm_stack_base = rb_wasm_get_stack_pointer();
    return 0;
}

void *
rb_wasm_stack_get_base(void)
{
    return rb_wasm_stack_base;
}

void *
rb_wasm_handle_scan_unwind(void)
{
    return _rb_wasm_active_scan_buf;
}

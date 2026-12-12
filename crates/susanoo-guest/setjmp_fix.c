/* CRuby 3.4.1's WASI try/catch loop (wasm/setjmp.c) leaves the C stack
 * pointer where the longjmp's rewind left it before running the rescue. In
 * a fiber that is below the frame that rescued, so every `rescue` of a Ruby
 * exception in the game's fiber lost a few hundred bytes of stack, and a game
 * that rescues often (Pokémon Essentials) died with SystemStackError.
 *
 * Upstream fixed this in ruby/ruby 72fc9c7b15 ("Fix stack pointer corruption
 * in setjmp handler in WASI builds"): the stack pointer from before the first
 * call to try_f is restored before catch_f. The pinned 3.4.1 archive predates
 * it and keeps the loop's state private, so the same restore is made around
 * the two callbacks here: the linker wraps rb_wasm_try_catch_init
 * (-Wl,--wrap), and each try/catch has a record keyed by the address of its
 * `struct rb_wasm_try_catch`, a local of `vm_exec`. A record is replaced when
 * a new frame is initialised at the same address, never removed: the loop is
 * left and re-entered at every fiber switch (Asyncify unwinds through it), so
 * its return does not mean its frame ended. A live frame's address belongs to
 * it alone, even while its fiber is suspended, and the number of distinct
 * addresses is bounded by the fibers' stacks.
 *
 * The records are in linear memory, so a save state carries them with the
 * frames that point at them. */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

typedef void (*try_catch_fn)(void *);

/* wasm/setjmp.h of 3.4.1. */
struct rb_wasm_try_catch {
    try_catch_fn try_f;
    try_catch_fn catch_f;
    void *context;
    int state;
};

void __real_rb_wasm_try_catch_init(struct rb_wasm_try_catch *, try_catch_fn, try_catch_fn, void *);
void *rb_wasm_get_stack_pointer(void);
void rb_wasm_set_stack_pointer(void *);

struct record {
    struct rb_wasm_try_catch *owner; /* NULL: free */
    try_catch_fn try_f;
    try_catch_fn catch_f;
    void *context;
    void *stack_pointer;
};

/* Open addressing, grown when half full. */
static struct record *table;
static size_t capacity;
static size_t used;

static size_t slot_of(const struct rb_wasm_try_catch *owner, size_t cap)
{
    return ((uintptr_t)owner >> 3) * 2654435761u & (cap - 1);
}

static struct record *find(struct rb_wasm_try_catch *owner)
{
    if (!table) return NULL;
    for (size_t i = slot_of(owner, capacity);; i = (i + 1) & (capacity - 1)) {
        if (table[i].owner == owner) return &table[i];
        if (!table[i].owner) return NULL;
    }
}

static void put(struct record *record)
{
    for (size_t i = slot_of(record->owner, capacity);; i = (i + 1) & (capacity - 1)) {
        if (!table[i].owner || table[i].owner == record->owner) {
            if (!table[i].owner) used++;
            table[i] = *record;
            return;
        }
    }
}

static void grow(void)
{
    struct record *old = table;
    size_t old_capacity = capacity;
    capacity = capacity ? capacity * 2 : 1024;
    table = calloc(capacity, sizeof *table);
    if (!table) abort();
    used = 0;
    for (size_t i = 0; i < old_capacity; i++)
        if (old[i].owner) put(&old[i]);
    free(old);
}

/* A miss is not expected (the record is put before the tag is initialised), but a tag whose address was reused - the
 * same stack slot in another fiber - could have had its record overwritten, and dereferencing nothing here would trap
 * inside the VM instead of running the code. The original is run without the stack restore. */
static void wrapped_try(void *context)
{
    struct record *record = find(context);
    if (!record) {
        struct rb_wasm_try_catch *self = context;
        self->try_f(self->context);
        return;
    }
    if (!record->stack_pointer) record->stack_pointer = rb_wasm_get_stack_pointer();
    record->try_f(record->context);
}

static void wrapped_catch(void *context)
{
    struct record *record = find(context);
    if (!record) {
        struct rb_wasm_try_catch *self = context;
        self->catch_f(self->context);
        return;
    }
    if (record->stack_pointer) rb_wasm_set_stack_pointer(record->stack_pointer);
    record->catch_f(record->context);
}

void __wrap_rb_wasm_try_catch_init(struct rb_wasm_try_catch *try_catch, try_catch_fn try_f,
                                   try_catch_fn catch_f, void *context)
{
    if ((used + 1) * 2 > capacity) grow();
    struct record record = { try_catch, try_f, catch_f, context, NULL };
    put(&record);
    /* The record is found through the owner's own address. */
    __real_rb_wasm_try_catch_init(try_catch, wrapped_try, catch_f ? wrapped_catch : NULL, try_catch);
}

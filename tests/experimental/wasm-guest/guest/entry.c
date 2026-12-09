/* CRuby owns every Asyncify entry. Its setjmp and GC stack scanner must
 * complete their unwind/rewind before the guest returns to the host. */
#include <ruby.h>
#include <stdio.h>
#include <string.h>

extern int rb_wasm_rt_start(int (*)(int, char **), int, char **);
extern int susanoo_guest_define_classes(void);

static char scratch[65537];
static char result[65536];
static size_t result_len;
static int booted;

static int boot_main(int argc, char **argv)
{
    ruby_sysinit(&argc, &argv);
    RUBY_INIT_STACK;
    ruby_init();
    char *options[] = {"susanoo", "--disable-gems", "-EUTF-8", "-e_=0", NULL};
    void *node = ruby_options(4, options);
    int status = 0;
    if (!ruby_executable_node(node, &status)) return status ? status : -1;
    return ruby_exec_node(node);
}

static int define_main(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    return susanoo_guest_define_classes();
}

int susanoo_boot(void)
{
    if (booted) return -1;
    char *argv[] = {"susanoo", NULL};
    return rb_wasm_rt_start(boot_main, 1, argv);
}

int susanoo_register(void)
{
    int status = rb_wasm_rt_start(define_main, 0, NULL);
    booted = status == 0;
    return status;
}

static int eval_main(int argc, char **argv)
{
    (void)argc;
    int state = 0;
    VALUE value = rb_eval_string_protect(argv[0], &state);
    if (state) {
        VALUE message = rb_obj_as_string(rb_errinfo());
        fprintf(stderr, "Ruby: %s\n", StringValueCStr(message));
        rb_set_errinfo(Qnil);
        return state;
    }
    if (!RB_TYPE_P(value, T_STRING)) return -1;
    size_t len = (size_t)RSTRING_LEN(value);
    if (len > sizeof(result)) return -1;
    memcpy(result, RSTRING_PTR(value), len);
    result_len = len;
    RB_GC_GUARD(value);
    return 0;
}

int susanoo_eval(size_t len)
{
    result_len = 0;
    if (!booted || len >= sizeof(scratch) || memchr(scratch, '\0', len)) return -1;
    scratch[len] = '\0';
    char *argv[] = {scratch, NULL};
    return rb_wasm_rt_start(eval_main, 1, argv);
}

char *susanoo_scratch_ptr(void) { return scratch; }
size_t susanoo_scratch_capacity(void) { return sizeof(scratch) - 1; }
const char *susanoo_result_ptr(void) { return result; }
size_t susanoo_result_len(void) { return result_len; }

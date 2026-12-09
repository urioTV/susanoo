/* The engine's module has one thread. Rust's standard library refers to the
 * pthread calls for `std::thread::spawn`; WASI SDK 22's libc (the one CRuby
 * was built with) has no threads, so these answer as a system without them:
 * spawning fails with EAGAIN and the engine takes its sequential path. */
#include <errno.h>
#include <stddef.h>

int pthread_attr_init(void *attr) { (void)attr; return 0; }
int pthread_attr_destroy(void *attr) { (void)attr; return 0; }
int pthread_attr_setstacksize(void *attr, size_t size) { (void)attr; (void)size; return 0; }
int pthread_create(void *thread, const void *attr, void *(*start)(void *), void *arg)
{
    (void)thread; (void)attr; (void)start; (void)arg;
    return EAGAIN;
}
int pthread_detach(unsigned long thread) { (void)thread; return EINVAL; }
int pthread_join(unsigned long thread, void **result) { (void)thread; (void)result; return EINVAL; }

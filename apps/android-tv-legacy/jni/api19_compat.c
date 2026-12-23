/*
 * Android 4.4 (API 19) Bionic compatibility shim for Rust core-ffi (armeabi-v7a).
 *
 * Hardened in Phase B0:
 * - Atomic lock-free `dlsym` lazy resolution (`__atomic_load_n` / `__atomic_store_n`)
 *   eliminating weak-memory ARMv7 data races across Tokio worker threads.
 * - `pthread_cond_timedwait` monotonic-to-realtime clock conversion on API 19 when
 *   `pthread_condattr_setclock` is absent, eliminating 100% CPU busy-spin on `Condvar::wait_timeout`.
 */

#define _GNU_SOURCE
#define signal __ndk_inline_signal
#define mkfifo __ndk_inline_mkfifo
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/epoll.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#undef signal
#undef mkfifo

#ifndef EPOLL_CLOEXEC
#define EPOLL_CLOEXEC 02000000
#endif

#ifndef O_LARGEFILE
#define O_LARGEFILE 0100000
#endif

#ifndef O_TMPFILE
#define O_TMPFILE 020200000
#endif

static void *resolve_once(void **slot, int *state, const char *sym) {
    if (__atomic_load_n(state, __ATOMIC_ACQUIRE) == 0) {
        void *fn = dlsym(RTLD_NEXT, sym);
        __atomic_store_n(slot, fn, __ATOMIC_RELAXED);
        __atomic_store_n(state, 1, __ATOMIC_RELEASE);
    }
    return __atomic_load_n(slot, __ATOMIC_RELAXED);
}

static int has_native_condattr_setclock(void) {
    static void *fn_slot = NULL;
    static int fn_state = 0;
    return resolve_once(&fn_slot, &fn_state, "pthread_condattr_setclock") != NULL;
}

int epoll_create1(int flags) {
    typedef int (*fn_t)(int);
    static void *fn_slot = NULL;
    static int fn_state = 0;
    fn_t real_fn = (fn_t)resolve_once(&fn_slot, &fn_state, "epoll_create1");
    if (real_fn != NULL) {
        return real_fn(flags);
    }
#ifdef __NR_epoll_create1
    int fd = (int)syscall(__NR_epoll_create1, flags);
    if (fd >= 0 || errno != ENOSYS) {
        return fd;
    }
#endif
    int fallback_fd = epoll_create(1);
    if (fallback_fd >= 0 && (flags & EPOLL_CLOEXEC)) {
        int cur = fcntl(fallback_fd, F_GETFD, 0);
        if (cur >= 0) {
            (void)fcntl(fallback_fd, F_SETFD, cur | FD_CLOEXEC);
        }
    }
    return fallback_fd;
}

int pthread_condattr_setclock(pthread_condattr_t *attr, clockid_t clock_id) {
    typedef int (*fn_t)(pthread_condattr_t *, clockid_t);
    static void *fn_slot = NULL;
    static int fn_state = 0;
    fn_t real_fn = (fn_t)resolve_once(&fn_slot, &fn_state, "pthread_condattr_setclock");
    if (real_fn != NULL) {
        return real_fn(attr, clock_id);
    }
    (void)attr;
    (void)clock_id;
    return 0;
}

/*
 * On Android 4.4 (API 19), `pthread_condattr_setclock` does not exist so Bionic condvars always
 * wait on `CLOCK_REALTIME`. Rust's `Condvar::wait_timeout` passes `CLOCK_MONOTONIC` timestamps
 * (small uptime seconds << 1e9). Detect API 19 + monotonic timestamp and either delegate to
 * Bionic's `pthread_cond_timedwait_monotonic_np` or translate monotonic -> realtime cleanly.
 */
int pthread_cond_timedwait(pthread_cond_t *cond, pthread_mutex_t *mutex, const struct timespec *abstime) {
    typedef int (*wait_fn_t)(pthread_cond_t *, pthread_mutex_t *, const struct timespec *);
    static void *real_slot = NULL;
    static int real_state = 0;
    wait_fn_t real_wait = (wait_fn_t)resolve_once(&real_slot, &real_state, "pthread_cond_timedwait");
    if (real_wait == NULL) {
        return ENOSYS;
    }
    if (abstime != NULL && !has_native_condattr_setclock() && abstime->tv_sec < 1000000000L) {
        static void *mono_slot = NULL;
        static int mono_state = 0;
        wait_fn_t mono_wait = (wait_fn_t)resolve_once(
            &mono_slot, &mono_state, "pthread_cond_timedwait_monotonic_np");
        if (mono_wait != NULL) {
            return mono_wait(cond, mutex, abstime);
        }
        struct timespec mono_now;
        struct timespec real_now;
        if (clock_gettime(CLOCK_MONOTONIC, &mono_now) == 0 &&
            clock_gettime(CLOCK_REALTIME, &real_now) == 0) {
            int64_t dsec = (int64_t)abstime->tv_sec - (int64_t)mono_now.tv_sec;
            int64_t dnsec = (int64_t)abstime->tv_nsec - (int64_t)mono_now.tv_nsec;
            if (dnsec < 0) {
                dsec -= 1;
                dnsec += 1000000000LL;
            }
            if (dsec < 0) {
                return ETIMEDOUT;
            }
            struct timespec rt_target;
            int64_t sum_nsec = (int64_t)real_now.tv_nsec + dnsec;
            rt_target.tv_sec = (time_t)((int64_t)real_now.tv_sec + dsec + (sum_nsec / 1000000000LL));
            rt_target.tv_nsec = (long)(sum_nsec % 1000000000LL);
            return real_wait(cond, mutex, &rt_target);
        }
    }
    return real_wait(cond, mutex, abstime);
}

int dl_iterate_phdr(int (*callback)(void *info, size_t size, void *data), void *data) {
    typedef int (*fn_t)(int (*)(void *, size_t, void *), void *);
    static void *fn_slot = NULL;
    static int fn_state = 0;
    fn_t real_fn = (fn_t)resolve_once(&fn_slot, &fn_state, "dl_iterate_phdr");
    if (real_fn != NULL) {
        return real_fn(callback, data);
    }
    (void)callback;
    (void)data;
    return 0;
}

int open64(const char *pathname, int flags, ...) {
    mode_t mode = 0;
    if ((flags & O_CREAT) != 0 || (flags & O_TMPFILE) == O_TMPFILE) {
        va_list ap;
        va_start(ap, flags);
        mode = (mode_t)va_arg(ap, int);
        va_end(ap);
    }
    return open(pathname, flags | O_LARGEFILE, mode);
}

int openat64(int dirfd, const char *pathname, int flags, ...) {
    mode_t mode = 0;
    if ((flags & O_CREAT) != 0 || (flags & O_TMPFILE) == O_TMPFILE) {
        va_list ap;
        va_start(ap, flags);
        mode = (mode_t)va_arg(ap, int);
        va_end(ap);
    }
    return openat(dirfd, pathname, flags | O_LARGEFILE, mode);
}

int linkat(int olddirfd, const char *oldpath, int newdirfd, const char *newpath, int flags) {
    typedef int (*fn_t)(int, const char *, int, const char *, int);
    static void *fn_slot = NULL;
    static int fn_state = 0;
    fn_t real_fn = (fn_t)resolve_once(&fn_slot, &fn_state, "linkat");
    if (real_fn != NULL) {
        return real_fn(olddirfd, oldpath, newdirfd, newpath, flags);
    }
#ifdef __NR_linkat
    return (int)syscall(__NR_linkat, olddirfd, oldpath, newdirfd, newpath, flags);
#else
    (void)olddirfd;
    (void)newdirfd;
    (void)flags;
    return link(oldpath, newpath);
#endif
}

int mkfifo(const char *pathname, mode_t mode) {
    typedef int (*fn_t)(const char *, mode_t);
    static void *fn_slot = NULL;
    static int fn_state = 0;
    fn_t real_fn = (fn_t)resolve_once(&fn_slot, &fn_state, "mkfifo");
    if (real_fn != NULL) {
        return real_fn(pathname, mode);
    }
    return mknod(pathname, (mode & ~S_IFMT) | S_IFIFO, 0);
}

sighandler_t signal(int signum, sighandler_t handler) {
    struct sigaction sa;
    struct sigaction old_sa;
    sa.sa_handler = handler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_RESTART;
    if (sigaction(signum, &sa, &old_sa) != 0) {
        return SIG_ERR;
    }
    return old_sa.sa_handler;
}

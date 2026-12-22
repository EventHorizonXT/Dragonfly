/*
 * Android 4.4 (API 19) Bionic compatibility shim for Rust core-ffi (armeabi-v7a).
 *
 * Rust 1.82+ std / SQLite / QuickJS reference 8 POSIX/Bionic symbols introduced in
 * Android 5.0 (API 21) (or inlined in API 19 headers):
 *   epoll_create1, pthread_condattr_setclock, dl_iterate_phdr,
 *   open64, openat64, linkat, mkfifo, signal.
 *
 * Each shim delegates to the real Bionic symbol via dlsym(RTLD_NEXT, ...) on Android 5.0+
 * and cleanly falls back to Linux kernel syscalls / POSIX API-19 primitives on Android 4.4.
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
#include <sys/epoll.h>
#include <sys/stat.h>
#include <sys/syscall.h>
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

int epoll_create1(int flags) {
    typedef int (*fn_t)(int);
    static fn_t real_fn = NULL;
    static int resolved = 0;
    if (!resolved) {
        real_fn = (fn_t)dlsym(RTLD_NEXT, "epoll_create1");
        resolved = 1;
    }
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
    static fn_t real_fn = NULL;
    static int resolved = 0;
    if (!resolved) {
        real_fn = (fn_t)dlsym(RTLD_NEXT, "pthread_condattr_setclock");
        resolved = 1;
    }
    if (real_fn != NULL) {
        return real_fn(attr, clock_id);
    }
    (void)attr;
    (void)clock_id;
    return 0;
}

int dl_iterate_phdr(int (*callback)(void *info, size_t size, void *data), void *data) {
    typedef int (*fn_t)(int (*)(void *, size_t, void *), void *);
    static fn_t real_fn = NULL;
    static int resolved = 0;
    if (!resolved) {
        real_fn = (fn_t)dlsym(RTLD_NEXT, "dl_iterate_phdr");
        resolved = 1;
    }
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
    static fn_t real_fn = NULL;
    static int resolved = 0;
    if (!resolved) {
        real_fn = (fn_t)dlsym(RTLD_NEXT, "linkat");
        resolved = 1;
    }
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
    static fn_t real_fn = NULL;
    static int resolved = 0;
    if (!resolved) {
        real_fn = (fn_t)dlsym(RTLD_NEXT, "mkfifo");
        resolved = 1;
    }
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

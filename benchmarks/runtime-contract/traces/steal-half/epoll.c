/* LD_PRELOAD: notes each epoll_wait's thread, entry, return and event count, and writes them to $EPOLL_LOG at exit. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

struct row { uint64_t in, out; int tid, events, timeout; };
#define CHUNK 65536
struct chunk { struct chunk *next; int used; struct row rows[CHUNK]; };
static struct chunk *all;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static __thread struct chunk *mine;
static __thread int tid;

static uint64_t now(void) {
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static void note(uint64_t in, int events, int timeout) {
    if (!mine || mine->used == CHUNK) {
        mine = calloc(1, sizeof *mine);
        if (!mine) return;
        pthread_mutex_lock(&lock);
        mine->next = all;
        all = mine;
        pthread_mutex_unlock(&lock);
        tid = (int)syscall(SYS_gettid);
    }
    mine->rows[mine->used] = (struct row){in, now(), tid, events, timeout};
    mine->used++;
}

int epoll_wait(int fd, struct epoll_event *events, int max, int timeout) {
    static int (*real)(int, struct epoll_event *, int, int);
    if (!real) real = (int (*)(int, struct epoll_event *, int, int))dlsym(RTLD_NEXT, "epoll_wait");
    uint64_t in = now();
    int n = real(fd, events, max, timeout);
    note(in, n, timeout);
    return n;
}

int epoll_pwait(int fd, struct epoll_event *events, int max, int timeout, const sigset_t *mask) {
    static int (*real)(int, struct epoll_event *, int, int, const sigset_t *);
    if (!real) real = (int (*)(int, struct epoll_event *, int, int, const sigset_t *))dlsym(RTLD_NEXT, "epoll_pwait");
    uint64_t in = now();
    int n = real(fd, events, max, timeout, mask);
    note(in, n, timeout);
    return n;
}

__attribute__((destructor)) static void dump(void) {
    const char *path = getenv("EPOLL_LOG");
    if (!path) return;
    FILE *out = fopen(path, "w");
    if (!out) return;
    fprintf(out, "tid\tin\tout\tevents\ttimeout\n");
    for (struct chunk *c = all; c; c = c->next)
        for (int i = 0; i < c->used; i++)
            fprintf(out, "%d\t%llu\t%llu\t%d\t%d\n", c->rows[i].tid, (unsigned long long)c->rows[i].in,
                    (unsigned long long)c->rows[i].out, c->rows[i].events, c->rows[i].timeout);
    fclose(out);
}

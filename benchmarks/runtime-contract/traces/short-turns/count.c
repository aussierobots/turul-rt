/* LD_PRELOAD: per thread and wall-clock second, epoll_wait calls, time inside and events, blocking and zero-timeout
   apart. Written to $EPOLL_COUNT at exit. */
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

#define SECONDS 64
struct cell { uint64_t calls, ns, events; };
struct thread { struct thread *next; int tid; time_t first; struct cell cells[SECONDS][2]; };
static struct thread *all;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static __thread struct thread *mine;

static uint64_t now(struct timespec *t) {
    clock_gettime(CLOCK_REALTIME, t);
    return (uint64_t)t->tv_sec * 1000000000u + (uint64_t)t->tv_nsec;
}

static void note(uint64_t in, int events, int timeout) {
    struct timespec t;
    uint64_t out = now(&t);
    if (!mine) {
        mine = calloc(1, sizeof *mine);
        if (!mine) return;
        mine->tid = (int)syscall(SYS_gettid);
        mine->first = t.tv_sec;
        pthread_mutex_lock(&lock);
        mine->next = all;
        all = mine;
        pthread_mutex_unlock(&lock);
    }
    long s = t.tv_sec - mine->first;
    if (s < 0 || s >= SECONDS) return;
    struct cell *c = &mine->cells[s][timeout == 0];
    c->calls++;
    c->ns += out - in;
    if (events > 0) c->events += (uint64_t)events;
}

int epoll_wait(int fd, struct epoll_event *events, int max, int timeout) {
    static int (*real)(int, struct epoll_event *, int, int);
    if (!real) real = (int (*)(int, struct epoll_event *, int, int))dlsym(RTLD_NEXT, "epoll_wait");
    struct timespec t;
    uint64_t in = now(&t);
    int n = real(fd, events, max, timeout);
    note(in, n, timeout);
    return n;
}

int epoll_pwait(int fd, struct epoll_event *events, int max, int timeout, const sigset_t *mask) {
    static int (*real)(int, struct epoll_event *, int, int, const sigset_t *);
    if (!real) real = (int (*)(int, struct epoll_event *, int, int, const sigset_t *))dlsym(RTLD_NEXT, "epoll_pwait");
    struct timespec t;
    uint64_t in = now(&t);
    int n = real(fd, events, max, timeout, mask);
    note(in, n, timeout);
    return n;
}

__attribute__((destructor)) static void dump(void) {
    const char *path = getenv("EPOLL_COUNT");
    if (!path) return;
    FILE *out = fopen(path, "w");
    if (!out) return;
    fprintf(out, "tid\tsecond\tzero\tcalls\tns\tevents\n");
    for (struct thread *x = all; x; x = x->next)
        for (int s = 0; s < SECONDS; s++)
            for (int z = 0; z < 2; z++)
                if (x->cells[s][z].calls)
                    fprintf(out, "%d\t%lld\t%d\t%llu\t%llu\t%llu\n", x->tid, (long long)(x->first + s), z,
                            (unsigned long long)x->cells[s][z].calls, (unsigned long long)x->cells[s][z].ns,
                            (unsigned long long)x->cells[s][z].events);
    fclose(out);
}

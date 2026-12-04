#include <stdio.h>
#include <stdlib.h>
#include <stdatomic.h>
#include <errno.h>
#include <sys/event.h>
#include <sys/time.h>
#include <unistd.h>

/* Count registration, nonblocking and blocking calls separately. */
struct totals { atomic_ullong calls, empty, events, read, write, user; };
static struct totals counts[3];
static int counted(int kq,const struct kevent *changes,int nchanges,struct kevent *events,int max,const struct timespec *timeout) {
    int n = kevent(kq,changes,nchanges,events,max,timeout);
    int save = errno;
    int group = nchanges ? 0 : (timeout && !timeout->tv_sec && !timeout->tv_nsec ? 1 : 2);
    struct totals *t = &counts[group];
    atomic_fetch_add_explicit(&t->calls,1,memory_order_relaxed);
    if (n == 0) atomic_fetch_add_explicit(&t->empty,1,memory_order_relaxed);
    if (n > 0) atomic_fetch_add_explicit(&t->events,n,memory_order_relaxed);
    for (int i=0;i<n;i++) {
        switch(events[i].filter) {
        case EVFILT_READ: atomic_fetch_add_explicit(&t->read,1,memory_order_relaxed); break;
        case EVFILT_WRITE: atomic_fetch_add_explicit(&t->write,1,memory_order_relaxed); break;
        case EVFILT_USER: atomic_fetch_add_explicit(&t->user,1,memory_order_relaxed); break;
        }
    }
    errno=save;
    return n;
}
__attribute__((used)) static const struct { const void *newfn,*oldfn; } interpose
    __attribute__((section("__DATA,__interpose")))={(void*)counted,(void*)kevent};
__attribute__((destructor)) static void finish(void) {
    for(int i=0;i<3;i++) {
        struct totals *t=&counts[i];
        fprintf(stderr,"BENCH_KEVENT %d %llu %llu %llu %llu %llu %llu\n",i,
                atomic_load(&t->calls),atomic_load(&t->empty),atomic_load(&t->events),
                atomic_load(&t->read),atomic_load(&t->write),atomic_load(&t->user));
    }
}

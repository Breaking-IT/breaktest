#include <dlfcn.h>
#include <errno.h>
#include <mach-o/dyld.h>
#include <mach/mach_time.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <unistd.h>

enum { RECV=1, COPY, MOVE };
struct site { _Atomic uintptr_t key; _Atomic uint64_t calls, bytes, short_reads, again, buckets[6]; };
static struct site sites[32768];
static uint64_t first,last;
static uintptr_t base,end;
static _Atomic int enabled;
__attribute__((constructor)) static void start(void) {
    const struct mach_header_64 *h=NULL;
    for(uint32_t i=0;i<_dyld_image_count();i++){h=(void*)_dyld_get_image_header(i);if(h->filetype==MH_EXECUTE)break;}
    base=(uintptr_t)h;
    struct load_command *c=(void*)(h+1);
    for(unsigned i=0;i<h->ncmds;i++,c=(void*)((char*)c+c->cmdsize)){
        if(c->cmd==LC_SEGMENT_64 && !strcmp(((struct segment_command_64*)c)->segname,"__TEXT"))
            end=base+((struct segment_command_64*)c)->vmsize;
    }
    mach_timebase_info_data_t t; mach_timebase_info(&t);
    uint64_t now=mach_absolute_time(), sec=1000000000ull*t.denom/t.numer;
    first=now+55*sec;last=now+107*sec; atomic_store(&enabled,1);
}
static void count(uintptr_t pc,int op,size_t asked,ssize_t n,int err){
    if(!atomic_load_explicit(&enabled,memory_order_relaxed)||pc<base||pc>=end)return;
    uint64_t now=mach_approximate_time();if(now<first||now>=last)return;
    uintptr_t key=((pc-base)<<2)|op;
    size_t slot=((key*11400714819323198485ull)>>49);
    for(unsigned i=0;i<32768;i++,slot=(slot+1)&32767){
        struct site *s=&sites[slot];uintptr_t k=atomic_load_explicit(&s->key,memory_order_relaxed);
        if(!k){atomic_compare_exchange_strong(&s->key,&k,key);if(!k)k=key;}
        if(k!=key)continue;
        atomic_fetch_add_explicit(&s->calls,1,memory_order_relaxed);
        if(n>0){
            atomic_fetch_add_explicit(&s->bytes,n,memory_order_relaxed);
            if(op==RECV){
                if((size_t)n<asked)atomic_fetch_add_explicit(&s->short_reads,1,memory_order_relaxed);
                int i=n<=1024?0:n<=4096?1:n<=8192?2:n<=16384?3:n<=32768?4:5;
                atomic_fetch_add_explicit(&s->buckets[i],1,memory_order_relaxed);
            }
        }else if(n<0&&(err==EAGAIN||err==EWOULDBLOCK))atomic_fetch_add_explicit(&s->again,1,memory_order_relaxed);
        break;
    }
}
static ssize_t traced_recv(int fd,void *p,size_t len,int flags){
    ssize_t n=recv(fd,p,len,flags);int err=errno;
    count((uintptr_t)__builtin_return_address(0),RECV,len,n,err);errno=err;return n;
}
static ssize_t traced_readv(int fd,const struct iovec *iov,int cnt){
    ssize_t n=readv(fd,iov,cnt);int err=errno;size_t asked=0;
    for(int j=0;j<cnt;j++)asked+=iov[j].iov_len;
    count((uintptr_t)__builtin_return_address(0),RECV,asked,n,err);errno=err;return n;
}
static ssize_t traced_recvmsg(int fd, struct msghdr *msg, int flags){
    ssize_t n=recvmsg(fd,msg,flags);int err=errno;size_t asked=0;
    if(n>=0)for(int j=0;j<msg->msg_iovlen;j++)asked+=msg->msg_iov[j].iov_len;
    count((uintptr_t)__builtin_return_address(0),RECV,asked,n,err);errno=err;return n;
}
static void *traced_copy(void *d,const void *s,size_t n){
    count((uintptr_t)__builtin_return_address(0),COPY,n,n,0);return memcpy(d,s,n);
}
static void *traced_move(void *d,const void *s,size_t n){
    count((uintptr_t)__builtin_return_address(0),MOVE,n,n,0);return memmove(d,s,n);
}
#define INTERPOSE(a,b) __attribute__((used)) static const struct{const void *new,*old;} pair_##a __attribute__((section("__DATA,__interpose")))={(void*)a,(void*)b}
INTERPOSE(traced_recv,recv);INTERPOSE(traced_readv,readv);INTERPOSE(traced_recvmsg,recvmsg);INTERPOSE(traced_copy,memcpy);INTERPOSE(traced_move,memmove);
__attribute__((destructor)) static void finish(void){
    atomic_store(&enabled,0);const char *dir=getenv("BT_RX_DIR");if(!dir)return;
    char file[1024];snprintf(file,sizeof file,"%s/%d.tsv",dir,getpid());
    FILE *out=fopen(file,"w");if(!out)return;
    fprintf(out,"address\top\tcalls\tbytes\tshort\tagain\tle1k\tle4k\tle8k\tle16k\tle32k\tgt32k\n");
    for(int i=0;i<32768;i++){
        struct site *s=&sites[i];uintptr_t k=s->key;if(!k)continue;
        fprintf(out,"0x%llx\t%d\t%llu\t%llu\t%llu\t%llu",0x100000000ull+(k>>2)-4,(int)(k&3),(unsigned long long)s->calls,(unsigned long long)s->bytes,(unsigned long long)s->short_reads,(unsigned long long)s->again);
        for(int j=0;j<6;j++)fprintf(out,"\t%llu",(unsigned long long)s->buckets[j]);
        fputc('\n',out);
    }fclose(out);
}

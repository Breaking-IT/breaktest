#!/usr/bin/env python3
"""M3 analysis of an xctrace time-profile export. Usage: analyze.py <workload> <tp.xml> <outdir> [--h2]"""
import collections, json, pathlib, re, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from load import load, ALT

SYSCALLS = set('''recv recvfrom __recvfrom __recvfrom_nocancel recvmsg __recvmsg send sendto __sendto __sendto_nocancel
sendmsg __sendmsg writev __writev readv __readv kevent kevent64 __kevent __kevent64 read __read_nocancel __read write
__write_nocancel __write connect __connect __connect_nocancel close __close_nocancel __close accept __accept socket __socket
setsockopt __setsockopt getsockopt fcntl __fcntl ioctl __ioctl shutdown __shutdown poll select getpeername getsockname pread
pwrite __pread __pwrite open __open fsync __fsync fsync_nocancel __fsync_nocancel'''.split())
VM = set('mmap __mmap munmap __munmap madvise __madvise mremap vm_allocate vm_deallocate mach_vm_allocate mach_vm_deallocate'.split())
ALLOC_NAMES = set('''malloc free realloc calloc valloc posix_memalign aligned_alloc malloc_zone_malloc malloc_zone_free
malloc_zone_realloc malloc_zone_calloc __rust_alloc __rust_dealloc __rust_realloc __rust_alloc_zeroed __rdl_alloc
__rdl_dealloc __rdl_realloc __rdl_alloc_zeroed _malloc _free _realloc _calloc'''.split())
COPY_RE = re.compile(r'memmove|memcpy|bzero|memset')
RESULTS_ANC = re.compile(r'bt_writer_db|bt_local_db|bt_sink|bt_engine::metrics|hdrhistogram')


def rx(p):
    return re.compile(p)

TLS_RE = rx(r'(^|::|\s)(rustls|ring|webpki|tokio_rustls|rustls_pemfile|rustls_platform_verifier|aes|ghash|chacha20|poly1305|x25519|p256|p384|hkdf|hmac|der|x509_parser|rustls_native_certs)(::|$|\s)|ring_core|^_?Sec[A-Z]|__aes|aes_gcm|gcm_')
H2_RE = rx(r'(^|::|\s)h2(::|$|\s)|hpack|http::h2_client|H2Client')
LEAN_RE = rx(r'bt_engine::lean|http::read_ahead')
HTTP_RE = rx(r'bt_engine::http(::|$|\s)|bt_engine::exec::request|(^|::|\s)(http|url|httparse|cookie|cookie_store|percent_encoding|idna|hyper|hyper_util)(::|$|\s)')
BRIDGE_RE = rx(r'bt_engine::script(::|$|\s)|bt_engine::exec::jsflow')
CHECKS_RE = rx(r'(^|::|\s)(regex|regex_automata|regex_syntax|aho_corasick|serde_json|jsonpath_lib|jsonpath|simd_json)(::|$|\s)|bt_engine::exec::(assert|extract)|bt_engine::(assert|extract|check)|validations::run_utf8_validation|from_utf8|Utf8Chunks|str::converts')
METRICS_RE = rx(r'bt_engine::metrics|bt_sink|bt_writer_db|bt_local_db|hdrhistogram')
TOKIO_RE = rx(r'(^|::|\s)tokio(::|$|\s)|(^|::|\s)LocalSet(::|$|\s)')
GZIP_RE = rx(r'flate2|miniz_oxide|zlib_rs|libdeflate|brotli|Brotli|inflate|deflate|adler|zlib')
AMBIG_RE = rx(r'^(ZSTD|HUF|FSE|ZSTD_)|zstd|^crc32|crc32fast|^sha2|compress256|sha2::')
V8_GC_RE = rx(r'Scaven|Mark|Sweep|Evacuat|Compactor|CollectGarbage|PerformGarbageCollection|GarbageCollect|GCTracer|MinorMS|MinorMarkSweep|ConcurrentMarking|Heap::Collect|Heap::Scavenge|RememberedSet|YoungGeneration|PagedSpace::Free|SemiSpace')
V8_MICRO_RE = rx(r'Microtask')


def is_v8_name(name, binary):
    return name.startswith(('v8::', 'v8_', 'Builtins_', 'cppgc', 'heap::base', 'absl::')) or 'v8::' in name[:60] or name.startswith(('Runtime_', 'unibrow', 'icu_', 'icu::'))


def is_jit(name, binary):
    return name.startswith('0x') and binary == ''


def classify(name, binary):
    """Return (strength, category, sub). strength: 'strong', 'v8' (weak V8 class) or None."""
    m = name + ' ' + ALT.get(name, '')
    if binary == 'libsystem_malloc.dylib' or name in ALLOC_NAMES or name.startswith(('xzm_', '_xzm_', 'nanov2_', '_nanov2', 'szone_', 'magazine_', 'malloc_')):
        return 'strong', 'allocation', name
    if name in VM:
        return 'strong', 'allocation', 'vm:' + name
    if name in SYSCALLS and binary in ('libsystem_kernel.dylib', 'libsystem_c.dylib', 'libsystem_pthread.dylib', ''):
        return 'strong', 'syscalls', name.lstrip('_').replace('_nocancel', '')
    if COPY_RE.search(m) and binary.startswith('libsystem'):
        return 'strong', 'copy', re.sub(r'^_platform_|^_+', '', name)
    if binary.startswith('libz'):
        return 'strong', 'gzip', 'libz'
    if H2_RE.search(m):
        return 'strong', 'h2', name
    if LEAN_RE.search(m):
        return 'strong', 'lean', name
    if TLS_RE.search(m):
        return 'strong', 'tls', name
    if GZIP_RE.search(m) and not is_v8_name(name, binary):
        return 'strong', 'gzip', name
    if AMBIG_RE.search(m) and not is_v8_name(name, binary):
        return 'strong', 'ambig', name
    if BRIDGE_RE.search(m) or 'CFnFrom' in m or 'support::' in m and 'v8::support' in m:
        return 'strong', 'bridge', name
    if METRICS_RE.search(m):
        return 'strong', 'metrics', name
    if CHECKS_RE.search(m) and not is_v8_name(name, binary):
        return 'strong', 'checks', name
    if HTTP_RE.search(m):
        return 'strong', 'http', name
    if is_v8_name(name, binary) or binary in ('libicuuc.dylib',):
        if V8_GC_RE.search(m):
            return 'v8', 'v8gc', name
        if name.startswith('Builtins_') and not V8_MICRO_RE.search(m):
            return 'v8', 'js', name
        return 'v8', 'v8other', name
    if is_jit(name, binary):
        return 'v8', 'js', 'JIT'
    if TOKIO_RE.search(m):
        return 'strong', 'tokio', name
    if 'bt_engine::' in m:
        return 'strong', 'other', name
    return None, None, None


def attribute(frames, ctx=None):
    """frames leaf-first. Returns (category, sub, index_of_deciding_frame)."""
    remembered = None
    for i, (nm, bn) in enumerate(frames):
        st, cat, sub = classify(nm, bn)
        if st is None:
            if remembered:
                return remembered[0], remembered[1], remembered[2]
            continue
        if st == 'v8':
            if cat == 'v8gc':
                return 'v8gc', nm, i
            if remembered is None:
                remembered = (cat, nm if cat != 'js' else sub, i)
            continue
        if remembered:
            return remembered
        if cat == 'ambig':
            results = any(RESULTS_ANC.search(f[0]) for f in frames[i:])
            if re.search(r'zstd|ZSTD|HUF_|FSE_', nm):
                return ('metrics', nm, i) if results else ('gzip', nm, i)
            if re.search(r'crc32', nm):
                return ('metrics', nm, i) if results else ('gzip', nm, i)
            return ('metrics', nm, i) if results else ('other', nm, i)
        return cat, sub, i
    if remembered:
        return remembered
    return 'other', frames[0][0], 0


CATS = [
    ('syscalls', 'socket and event-loop syscalls'),
    ('tls', 'TLS and crypto'),
    ('gzip', 'gzip and other content decoding'),
    ('h2', 'HTTP/2 framing and HPACK (h2 crate, bt_engine::http::h2_client)'),
    ('lean', 'HTTP/1.1 lean connection and transport read-ahead (bt_engine::lean, http::read_ahead)'),
    ('js', 'JavaScript execution in V8 (JIT code, interpreter, builtins)'),
    ('v8gc', 'V8 garbage collection'),
    ('v8other', 'V8 other (compile, IC, runtime, handles, microtasks)'),
    ('bridge', 'Rust side of the script bridge'),
    ('http', 'request preparation and HTTP client outside the transport'),
    ('checks', 'checks and extraction (regex, assert, extract, UTF-8, JSON)'),
    ('metrics', 'metrics and results (metrics, sink, writer, local DB, hdrhistogram, zstd)'),
    ('allocation', 'allocation (malloc, free, realloc, calloc, VM)'),
    ('copy', 'memmove/memcpy/bzero/memset'),
    ('tokio', 'tokio runtime and timers'),
    ('other', 'other and unattributed'),
]


def short(name, binary=''):
    if re.match(r'^0x[0-9a-f]+$', name):
        return (binary or 'unknown') + ' (unsymbolicated)'
    parts = name.split('::')
    if '::' in name and len(parts) > 5 and not name.startswith(('v8::', 'std::', 'absl')):
        return '::'.join(parts[-5:])
    return name[:110]


CLEAN_SKIP = re.compile(r'^(alloc::|core::|std::|__rust|<deduplicated_symbol>|_platform_|_xzm|xzm|__bzero|memmove|malloc|free|realloc|calloc|nanov2|__rdl|_malloc|_free|_realloc|tokio::runtime::task::(raw|harness)|futures_util::future)')


def main():
    wl, path, outdir = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
    outdir.mkdir(parents=True, exist_ok=True)
    samples, (t0, t1) = load(path)
    N = len(samples)
    tot = sum(s[2] for s in samples)
    # ---- thread kinds -----------------------------------------------------
    by_tid = collections.defaultdict(list)
    for s in samples:
        by_tid[s[0]].append(s)

    def kind_of(xs):
        nm = xs[0][1].split(' (')[0]
        names = set()
        for x in xs[:400]:
            for f in x[3]:
                names.add(f[0])
        j = ' '.join(names)
        if nm.startswith('V8 Default'):
            return 'V8 platform/helper threads'
        if nm == 'bt-db-writer':
            return 'results writer thread (bt-db-writer)'
        if nm == 'bt-db-checkpoints' or 'bt_local_db::engine::storage::live::Pool' in j:
            return 'local DB engine threads (bt-db-checkpoints + pool)'
        if nm == 'bt-script-watchdog':
            return 'script watchdog'
        if 'bt_engine::runner::run_controlled' in j:
            return 'load worker threads'
        if 'runner::reporter' in j:
            return 'reporter thread'
        return 'other (' + nm + ')'

    tkind = {tid: kind_of(xs) for tid, xs in by_tid.items()}
    kinds = collections.Counter()
    kind_threads = collections.defaultdict(set)
    for s in samples:
        kinds[tkind[s[0]]] += 1
        kind_threads[tkind[s[0]]].add(s[0])
    thread_table = [{'kind': k, 'threads': len(kind_threads[k]), 'samples': n, 'percent': n / N * 100} for k, n in kinds.most_common()]
    per_thread = sorted(({'tid': tid, 'name': xs[0][1].split(' (')[0], 'kind': tkind[tid], 'samples': len(xs), 'percent': len(xs) / N * 100} for tid, xs in by_tid.items()), key=lambda r: -r['samples'])
    # V8 helper split
    v8split = collections.Counter()
    for s in samples:
        if tkind[s[0]].startswith('V8'):
            names = [f[0] for f in s[3]]
            j = ' '.join(names)
            if V8_GC_RE.search(j):
                v8split['GC (scavenge/mark/sweep) frames'] += 1
            elif 'CompileTask' in j or 'compiler::' in j or 'OptimizingCompile' in j:
                v8split['compiler (TurboFan/Maglev)'] += 1
            else:
                v8split['other'] += 1
    # ---- categories -------------------------------------------------------
    cat_n = collections.Counter()
    cat_sub = collections.defaultdict(collections.Counter)
    cat_thread = collections.defaultdict(collections.Counter)
    other_names = collections.Counter()
    leaf = collections.Counter()
    leaf_cat = collections.defaultdict(collections.Counter)
    alloc_ctx = collections.Counter()
    copy_ctx = collections.Counter()
    alloc_owner = collections.Counter()
    copy_owner = collections.Counter()
    alloc_total = copy_total = 0
    syscall_leaf_kind = collections.Counter()
    cores = collections.Counter()
    # callers of memmove: also split by "direct caller kind"
    for tid, tn, w, frames, core in samples:
        cat, sub, idx = attribute(frames)
        cat_n[cat] += 1
        tk = tkind[tid]
        cat_thread[cat][tk] += 1
        cores[core.split(' ')[-2] + ' ' + core.split(' ')[-1] if core else '?'] += 1
        if cat in ('syscalls',):
            cat_sub[cat][sub] += 1
        elif cat in ('bridge', 'http', 'checks', 'metrics', 'tls', 'h2', 'lean', 'tokio', 'v8other', 'gzip'):
            cat_sub[cat][short(sub)] += 1
        elif cat == 'copy' or cat == 'allocation':
            cat_sub[cat][sub] += 1
        elif cat == 'v8gc':
            cat_sub[cat][tk] += 1
        elif cat == 'js':
            cat_sub[cat]['JIT code' if sub == 'JIT' else 'builtins/interpreter: ' + short(sub)[:60]] += 1
        elif cat == 'other':
            other_names[short(sub)] += 1
        nm, bn = frames[0]
        if is_jit(nm, bn):
            key = 'V8 JIT code (unsymbolicated addresses, all)'
        elif re.match(r'^0x[0-9a-f]+$', nm):
            key = (bn or 'unknown') + ' (unsymbolicated, all addresses)'
        else:
            key = short(nm, bn)
        leaf[key] += 1
        leaf_cat[key][cat] += 1
        # alloc/copy contexts
        if cat in ('allocation', 'copy'):
            # frames below the allocator/copy chain
            k = 0
            while k < len(frames):
                st, c, _ = classify(*frames[k])
                if c in ('allocation', 'copy') and st == 'strong' or CLEAN_SKIP.search(frames[k][0]):
                    k += 1
                else:
                    break
            rest = frames[k:]
            caller = short(rest[0][0], rest[0][1]) if rest else '(none)'
            if rest and is_v8_name(*rest[0]):
                # collapse V8 caller to the nearest V8 function (kept) — also note JIT callers
                pass
            if rest and is_jit(*rest[0]):
                caller = 'V8 JIT code'
            ocat, osub, _ = attribute(rest) if rest else ('other', '', 0)
            ccount = alloc_ctx if cat == 'allocation' else copy_ctx
            ocount = alloc_owner if cat == 'allocation' else copy_owner
            is_copy = cat == 'copy' and not re.search(r'bzero|memset', sub)
            if cat == 'allocation':
                alloc_total += 1
                ccount[caller] += 1
                ocount[ocat] += 1
            elif is_copy:
                copy_total += 1
                ccount[caller] += 1
                ocount[ocat] += 1
    named = ['flow_resume', 'flow_state', 'flow_enter', 'flow_close', 'send_callback', 'response_object', 'flow_response', 'store_vars', 'site_shape', 'flow_shape', 'flow_url', 'global_function', 'js_flow_inner', 'finish_js_tx', 'sleep', 'pooled', 'rebind', 'request_string', 'request_json', 'record_http', 'Watch::start', 'Watch::end', 'pending_operation']
    incl = collections.Counter()
    clock = collections.Counter()
    for tid, tn, w, frames, core in samples:
        joined = [f[0] for f in frames]
        for nm_ in named:
            if any(nm_ in j for j in joined):
                incl[nm_] += 1
        if frames[0][0] in ('mach_absolute_time', 'clock_gettime', 'clock_gettime_nsec_np', 'mach_timebase_info', '__commpage_gettimeofday', 'gettimeofday') or frames[0][0].endswith('Timespec::now') or frames[0][0].endswith('Instant::now'):
            clock[attribute(frames)[0]] += 1
    # thread x category for the heaviest kinds
    def pct(n):
        return n / N * 100

    cat_table = []
    for key, label in CATS:
        n = cat_n.get(key, 0)
        row = {'key': key, 'category': label, 'samples': n, 'percent': pct(n)}
        if key in cat_sub:
            row['detail'] = [{'name': k, 'samples': v, 'percent': pct(v)} for k, v in cat_sub[key].most_common(25 if key in ('bridge', 'http', 'syscalls') else 12)]
        row['by_thread_kind'] = {k: v for k, v in cat_thread[key].most_common()}
        cat_table.append(row)
    result = {
        'workload': wl, 'runningSamples': N, 'sampleWeightMs': tot / 1e6, 'windowSeconds': (t1 - t0) / 1e9,
        'cores': dict(cores),
        'threadKinds': thread_table, 'threads': per_thread[:40], 'v8HelperSplit': dict(v8split),
        'categories': cat_table,
        'bridgeInclusive': [{'name': k, 'percent': pct(v)} for k, v in incl.most_common()],
        'clockLeaf': {'percent': pct(sum(clock.values())), 'byOwner': {k: pct(v) for k, v in clock.most_common()}},
        'otherTopNearestFrames': [{'name': k, 'percent': pct(v)} for k, v in other_names.most_common(25)],
        'topLeaf': [{'symbol': k, 'category': leaf_cat[k].most_common(1)[0][0], 'samples': v, 'percent': pct(v)} for k, v in leaf.most_common(40)],
        'allocation': {'samplesAttributed': alloc_total, 'percent': pct(alloc_total),
                       'topContexts': [{'caller': k, 'percent': pct(v), 'shareOfAlloc': v / max(1, alloc_total) * 100} for k, v in alloc_ctx.most_common(12)],
                       'byOwner': [{'owner': k, 'percent': pct(v)} for k, v in alloc_owner.most_common()]},
        'memmove': {'samplesAttributed': copy_total, 'percent': pct(copy_total),
                    'topContexts': [{'caller': k, 'percent': pct(v), 'shareOfCopy': v / max(1, copy_total) * 100} for k, v in copy_ctx.most_common(12)],
                    'byOwner': [{'owner': k, 'percent': pct(v)} for k, v in copy_owner.most_common()]},
    }
    (outdir / f'{wl}-analysis.json').write_text(json.dumps(result, indent=1))
    # ---- text report --------------------------------------------------------
    L = []
    L.append(f'# {wl}: {N} running samples, {tot/1e6:.0f} ms weight, window {(t1-t0)/1e9:.1f} s')
    L.append('\n## thread kinds')
    for r in thread_table:
        L.append(f"{r['percent']:6.1f}%  {r['samples']:6d}  {r['threads']:3d} thr  {r['kind']}")
    L.append('v8 helper split (samples): ' + json.dumps(dict(v8split)))
    L.append('cores: ' + json.dumps({k: round(v / N * 100, 1) for k, v in cores.items()}))
    L.append('\n## categories')
    for r in cat_table:
        L.append(f"{r['percent']:6.1f}%  {r['samples']:6d}  {r['category']}")
        for d in r.get('detail', [])[:(14 if r['key'] in ('bridge', 'http', 'syscalls') else 6)]:
            L.append(f"          {d['percent']:5.1f}%  {d['name']}")
    L.append('\n## bridge inclusive (any frame in stack)')
    for r in result['bridgeInclusive']:
        L.append(f"  {r['percent']:5.2f}%  {r['name']}")
    L.append('clock leaf: ' + json.dumps(result['clockLeaf']))
    L.append('\n## other: top nearest frames')
    for r in result['otherTopNearestFrames'][:15]:
        L.append(f"  {r['percent']:5.2f}%  {r['name']}")
    L.append('\n## top leaf')
    for r in result['topLeaf']:
        L.append(f"{r['percent']:6.2f}%  [{r['category']}] {r['symbol']}")
    for key in ('allocation', 'memmove'):
        L.append(f"\n## {key}: {result[key]['percent']:.2f}% of samples")
        for r in result[key]['topContexts'][:8]:
            L.append(f"  {r['percent']:5.2f}%  {r['caller']}")
        L.append('  by owner: ' + ', '.join(f"{r['owner']} {r['percent']:.2f}%" for r in result[key]['byOwner'][:8]))
    (outdir / f'{wl}-analysis.txt').write_text('\n'.join(L) + '\n')
    print('\n'.join(L))


main()

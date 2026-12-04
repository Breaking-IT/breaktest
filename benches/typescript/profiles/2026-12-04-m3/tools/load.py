"""Load an xctrace time-profile export into a list of samples (running only).
Each sample: (tid, thread_fmt, weight_ns, frames, core) where frames is leaf-first list of (name, binary)."""
import re, xml.etree.ElementTree as ET

import subprocess
CXXFILT = '/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/llvm-cxxfilt'


def strip_generics(s):
    """Remove generic argument lists and turn '<X as T>::f' into 'X::f'."""
    out = []
    i = 0
    n = len(s)
    while i < n:
        c = s[i]
        if c == '<':
            d = 1
            j = i + 1
            while j < n and d:
                if s[j] == '<':
                    d += 1
                elif s[j] == '>':
                    d -= 1
                j += 1
            inner = s[i + 1:j - 1]
            if out and ''.join(out[-2:]) == '::':
                del out[-2:]          # '::<args>' -> dropped
            elif out and (out[-1].isalnum() or out[-1] in '_>'):
                pass                  # 'Name<args>' -> args dropped
            else:
                k = inner.find(' as ')
                if k >= 0:
                    inner = inner[:k]
                out.append(strip_generics(inner))
            i = j
        else:
            out.append(c)
            i += 1
    return re.sub(r'\{closure#\d+\}', '{closure}', ''.join(out))


def demangle_all(names):
    """Batch-demangle Rust v0 names (_R...) with llvm-cxxfilt; returns dict name -> path without generics."""
    todo = sorted({n for n in names if n.startswith('_R')})
    res = {}
    if not todo:
        return res
    p = subprocess.run([CXXFILT], input='\n'.join(todo) + '\n', capture_output=True, text=True)
    outl = p.stdout.split('\n')
    for n, d in zip(todo, outl):
        res[n] = strip_generics(d) if d and d != n else n
    return res

B_RE = re.compile(r'B[0-9a-zA-Z]*_')
S_RE = re.compile(r's[0-9a-zA-Z]*_')
NUM_RE = re.compile(r'\d+')
ALT = {}   # display name -> module-path form from the simple demangler (keeps impl module paths, e.g. exec::jsflow)


def simple_path(name):
    """Rust v0 ident path without generic args; keeps module paths of inherent impls (cxxfilt drops them)."""
    s = name[2:]
    n = len(s)
    i = 0
    depth = 0
    out = []
    while i < n:
        c = s[i]
        if c == 'C' and i + 1 < n and s[i + 1] == 's':
            j = s.find('_', i)
            i = j + 1 if j >= 0 else n
        elif c == 'B' and B_RE.match(s, i):
            i = B_RE.match(s, i).end()
        elif c == 's' and S_RE.match(s, i):
            i = S_RE.match(s, i).end()
        elif c in 'IFDT':
            depth += 1
            i += 1
        elif c == 'E':
            depth = max(0, depth - 1)
            i += 1
        elif c.isdigit():
            m = NUM_RE.match(s, i)
            ln = int(m.group())
            j = m.end()
            if s[j:j + 1] == '_':
                j += 1
            ident = s[j:j + ln]
            if depth <= 1 and ident:
                out.append(ident)
            i = j + ln
        else:
            i += 1
    return '::'.join(out)


def strip_params(name):
    """C++ names from xctrace: drop the trailing parameter list."""
    if not name.endswith(')') and not name.endswith(') const'):
        return name
    end = name.rfind(')')
    d = 0
    for k in range(end, -1, -1):
        if name[k] == ')':
            d += 1
        elif name[k] == '(':
            d -= 1
            if d == 0:
                return name[:k]
    return name


def load(path):
    tree = ET.parse(path)
    ids = {e.attrib['id']: e for e in tree.iter() if 'id' in e.attrib}

    def res(e):
        return ids[e.attrib['ref']] if 'ref' in e.attrib else e

    dm = demangle_all([f.attrib.get('name', '') for f in tree.iter('frame') if 'name' in f.attrib])
    cache = {}

    def frame(f):
        f = res(f)
        k = f.attrib['id']
        if k not in cache:
            b = f.find('binary')
            bn = res(b).attrib.get('name', '') if b is not None else ''
            nm = f.attrib.get('name', '0x?')
            disp = strip_params(dm.get(nm, nm))
            if nm.startswith('_R'):
                ALT[disp] = ALT.get(disp, '') + ' ' + simple_path(nm) if simple_path(nm) not in ALT.get(disp, '') else ALT[disp]
            cache[k] = (disp, bn)
        return cache[k]

    samples = []
    first = last = None
    for row in tree.findall('.//row'):
        st = res(row.find('thread-state')).text
        if st != 'Running':
            continue
        bt = row.find('tagged-backtrace')
        if bt is None:
            continue
        bt = res(bt)
        frames = [frame(f) for f in bt.findall('frame')]
        if not frames:
            continue
        th = res(row.find('thread'))
        tid = res(th.find('tid')).text
        w = int(res(row.find('weight')).text)
        t = int(res(row.find('sample-time')).text)
        first = t if first is None else min(first, t)
        last = t if last is None else max(last, t)
        core = res(row.find('core')).attrib.get('fmt', '')
        samples.append((tid, th.attrib.get('fmt', ''), w, frames, core))
    return samples, (first, last)

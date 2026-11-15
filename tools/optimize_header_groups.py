#!/usr/bin/env python3
"""Factor shared header subsets without changing effective request headers."""
import argparse
import copy
import json
import pathlib
import subprocess


def requests(plan):
    # Only traverse executable steps, never arbitrary JSON bodies or script data.
    def steps(items):
        for step in items:
            if 'include' in step:
                raise ValueError('Expand included step files before optimizing header groups')
            if 'request' in step:
                yield step['request']
            for kind in ('transaction', 'parallel', 'repeat', 'while', 'forEach'):
                if isinstance(step.get(kind), dict):
                    yield from steps(step[kind].get('steps', []))
            if isinstance(step.get('if'), dict):
                for branch in ('then', 'else'):
                    yield from steps(step['if'].get(branch, []))
    for flow in plan.get('flows', {}).values():
        yield from steps(flow.get('steps', []))


def header_sets(plan):
    """The shared header sets of a plan (`shared.headers`)."""
    return (plan.get('shared') or {}).get('headers') or {}


def profile_headers(plan):
    """Headers of the default profile: the one marked `default`, or the only one."""
    profiles = plan.get('profiles') or {}
    chosen = [p for p in profiles.values() if p.get('default')] or (list(profiles.values()) if len(profiles) == 1 else [])
    return (chosen[0].get('headers') or {}) if chosen else {}


def effective_headers(plan, request, defaults=True):
    headers = {}
    sources = [profile_headers(plan)] if defaults else []
    sources += [header_sets(plan)[name] for name in request.get('useHeaders', [])]
    sources.append(request.get('headers', {}))
    for source in sources:
        for key, value in source.items():
            headers[key.lower()] = value
    return headers


def optimize(plan):
    """Return a copy. Greedily share profitable intersections of distinct sets.

    Count distinct configurations, not duplicated flows, so a disabled backup or
    repeated sampler cannot turn each complete header set into another profile.
    A group needs >=2 headers and must save mapping entries after references and
    group overhead. Unshared pairs remain inline. Groups are opt-in, not profile headers.
    """
    result = copy.deepcopy(plan)
    original = list(requests(plan))
    targets = list(requests(result))
    rows = [frozenset(effective_headers(plan, r, defaults=False).items()) for r in original]
    remaining = sorted(set(rows), key=lambda s: sorted(s))
    groups = []
    while True:
        candidates = {a & b for i, a in enumerate(remaining) for b in remaining[i + 1:] if len(a & b) >= 2}
        best = None
        for candidate in candidates:
            count = sum(candidate <= row for row in remaining)
            savings = (len(candidate) - 1) * count - len(candidate) - 2
            rank = (savings, count, len(candidate), tuple(sorted(candidate)))
            if savings > 0 and (best is None or rank > best[0]):
                best = rank, candidate
        if best is None:
            break
        group = best[1]
        groups.append(group)
        remaining = [row - group if group <= row else row for row in remaining]
    profiles = {f'shared-headers-{i + 1:02}': dict(sorted(group)) for i, group in enumerate(groups)}
    for target, row in zip(targets, rows):
        uses = []
        for name, group in zip(profiles, groups):
            if group <= row:
                uses.append(name)
                row -= group
        target.pop('useHeaders', None)
        target.pop('headers', None)
        if uses:
            target['useHeaders'] = uses
        if row:
            target['headers'] = dict(sorted(row))
    # `shared` keeps its place before `flows`; a plan without it gets it there.
    shared = dict(result.get('shared') or {})
    shared['headers'] = profiles
    if not profiles:
        # Nothing to share: no empty `headers`, and no empty `shared`.
        del shared['headers']
    if not shared:
        result.pop('shared', None)
    elif 'shared' in result:
        result['shared'] = shared
    else:
        flows = result.pop('flows', None)
        result['shared'] = shared
        if flows is not None:
            result['flows'] = flows
    for before, after in zip(original, targets):
        if effective_headers(plan, before) != effective_headers(result, after):
            raise ValueError('Header optimization changed effective headers')
    return result


def main():
    from convert_breaktest_jmx import ROOT, yaml_text
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=pathlib.Path)
    parser.add_argument('output', type=pathlib.Path)
    args = parser.parse_args()
    # Exclusive output creation protects existing plans and user edits.
    parsed = subprocess.run(['node', '-e', 'const fs=require("fs"), y=require("yaml"); console.log(JSON.stringify(y.parse(fs.readFileSync(0,"utf8"))))'], input=args.source.read_text(), text=True, capture_output=True, check=True, cwd=ROOT/'apps/studio')
    plan = json.loads(parsed.stdout)
    result = optimize(plan)
    with args.output.open('x') as output:
        output.write(yaml_text(result))
    print(f"{len(header_sets(plan))} -> {len(header_sets(result))} groups; {len(list(requests(result)))} requests verified")


if __name__ == '__main__':
    main()

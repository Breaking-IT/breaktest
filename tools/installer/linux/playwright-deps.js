'use strict';
// The system libraries Playwright's Chromium needs, read from the pinned playwright-core's own
// tables (`server/registry/nativeDeps.ts`, what `playwright install-deps` installs) and turned
// into package dependencies:
//
//   node playwright-deps.js <playwright-core dir> <deb-depends|deb-recommends|deb-suggests|sonames>
//
// Playwright keeps one list ("chromium") for the headless shell and full Chromium alike, and a
// second ("tools") with fonts, fontconfig and Xvfb. So:
//
//   deb-depends     the chromium list of every Debian and Ubuntu release Playwright knows,
//                   merged into one line: where releases name a library differently (the
//                   64-bit time_t renames, libasound2 -> libasound2t64), the newer name first
//                   with the older as alternative, so one .deb installs on all of them.
//                   fontconfig and freetype from the tools list are added: the shell renders
//                   text with them.
//   deb-recommends  the fonts of the tools list (apt installs recommends by default).
//   deb-suggests    xvfb, for headed runs on a machine without a display.
//   sonames         the shared libraries behind the chromium list (lib2package), one per line:
//                   the rpm requires them by soname, and the Arch package maps them to its
//                   package names (see arch/PKGBUILD).
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const [dir, what] = process.argv.slice(2);
if (!dir || !what) {
  console.error('usage: node playwright-deps.js <playwright-core dir> <deb-depends|deb-recommends|deb-suggests|sonames>');
  process.exit(2);
}
// Since Playwright 1.59 the tables are a module inside lib/coreBundle.js, which does not export
// them: that module's source is taken out of the bundle and run on its own. Earlier releases
// have them as lib/server/registry/nativeDeps.js.
function nativeDeps() {
  const own = path.resolve(dir, 'lib/server/registry/nativeDeps.js');
  if (fs.existsSync(own)) return require(own).deps;
  const bundle = fs.readFileSync(path.resolve(dir, 'lib/coreBundle.js'), 'utf8');
  const marker = '// packages/playwright-core/src/server/registry/nativeDeps.ts\n';
  const start = bundle.indexOf(marker);
  const end = start < 0 ? -1 : bundle.indexOf('\n// packages/', start + marker.length);
  if (end < 0) {
    console.error(`no nativeDeps module in ${dir}/lib/coreBundle.js`);
    process.exit(1);
  }
  // The bundle's lazy module initialiser, `__esm({ name() { ... } })`.
  const sandbox = { __esm: (module) => () => Object.values(module)[0]() };
  vm.runInNewContext(`${bundle.slice(start + marker.length, end)}\ninit_nativeDeps();`, sandbox);
  return sandbox.deps;
}
const deps = nativeDeps();

// The oldest releases the packages support (the build's glibc 2.35 and WebKitGTK 4.1 rule out
// older ones): their tables and newer ones count.
const OLDEST = { debian: 12, ubuntu: 22.04 };
// Only the x64 tables: the arm64 ones are copies of them.
const releases = Object.keys(deps)
  .filter((name) => /^(debian|ubuntu)[0-9.]+-x64$/.test(name))
  .filter((name) => {
    const [, distro, version] = name.match(/^(\D+)([\d.]+)/);
    return parseFloat(version) >= OLDEST[distro];
  })
  .sort((a, b) => {
    const [, da, va] = a.match(/^(\D+)([\d.]+)/);
    const [, db, vb] = b.match(/^(\D+)([\d.]+)/);
    return da === db ? parseFloat(vb) - parseFloat(va) : da.localeCompare(db);
  });
if (releases.length === 0) {
  console.error(`no Debian or Ubuntu tables in ${dir}`);
  process.exit(1);
}
// Newest first, so the first name seen for a library is the newest.
const newestFirst = [...releases].sort((a, b) => {
  const v = (n) => parseFloat(n.match(/[\d.]+/)[0]) + (n.startsWith('ubuntu') ? 0.5 : 0);
  return v(b) - v(a);
});

// The libraries (sonames) of the chromium list, and the package each release names for them.
function chromiumLibraries() {
  const libraries = new Map();
  for (const release of newestFirst) {
    const table = deps[release];
    for (const [lib, pkg] of Object.entries(table.lib2package)) {
      if (!table.chromium.includes(pkg)) continue;
      if (!libraries.has(lib)) libraries.set(lib, []);
      const names = libraries.get(lib);
      if (!names.includes(pkg)) names.push(pkg);
    }
  }
  return libraries;
}

// One group per library: its package names across releases, newest first.
function alternatives() {
  const groups = [];
  const seen = new Set();
  for (const names of chromiumLibraries().values()) {
    const key = names.join(' | ');
    if (seen.has(key)) continue;
    seen.add(key);
    groups.push(names);
  }
  // A package that is the alternative of one group and alone in another (libglib2.0-0 for
  // libgmodule on Ubuntu 22.04 only) is covered by the larger group.
  return groups.filter(
    (names) => !groups.some((other) => other !== names && other.length > names.length && names.every((n) => other.includes(n))),
  );
}

function tools(filter) {
  const out = [];
  for (const release of newestFirst) {
    for (const pkg of deps[release].tools) if (filter(pkg) && !out.includes(pkg)) out.push(pkg);
  }
  return out;
}

switch (what) {
  case 'deb-depends': {
    const lines = alternatives().map((names) => names.join(' | '));
    const listed = new Set(lines.flatMap((l) => l.split(' | ')));
    for (const release of newestFirst) {
      for (const pkg of deps[release].chromium) {
        if (!listed.has(pkg)) {
          listed.add(pkg);
          lines.push(pkg);
        }
      }
    }
    lines.push(...tools((p) => p === 'libfontconfig1' || p === 'libfreetype6'));
    console.log(lines.join(', '));
    break;
  }
  case 'deb-recommends':
    console.log(tools((p) => p.startsWith('fonts-') || p.startsWith('xfonts-')).join(', '));
    break;
  case 'deb-suggests':
    console.log(tools((p) => p === 'xvfb').join(', '));
    break;
  case 'sonames':
    console.log([...chromiumLibraries().keys()].sort().join('\n'));
    break;
  default:
    console.error(`unknown list ${what}`);
    process.exit(2);
}

'use strict';
// Local SPA test site for long-running headless browser load testing:
//   node spa-site.js [port] (binds 127.0.0.1, default 8081)
// Designed with zero app-side memory or listener leaks so browser/Playwright/CDP
// resource retention can be measured accurately across hundreds of iterations.
const http = require('http');
const crypto = require('crypto');

const port = Number(process.argv[2] || 8081);
const STATIC_CACHE = 'public, max-age=3600';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const apiDelay = () => 5 + Math.random() * 10;

// ---------- instrumentation ----------
const stats = {
  totalRequests: 0,
  totalRequestBytes: 0,
  totalResponseBytes: 0,
  routes: Object.create(null),
  sseConnectionsTotal: 0,
  sseConnectionsActive: 0,
};

function recordRoute(key, reqBytes, resBytes) {
  stats.totalRequests++;
  stats.totalRequestBytes += reqBytes;
  stats.totalResponseBytes += resBytes;
  let r = stats.routes[key];
  if (!r) r = stats.routes[key] = { count: 0, reqBytes: 0, resBytes: 0 };
  r.count++;
  r.reqBytes += reqBytes;
  r.resBytes += resBytes;
}

function estimateRequestHeaderBytes(req) {
  let n = req.method.length + req.url.length + 12;
  const raw = req.rawHeaders;
  for (let i = 0; i < raw.length; i += 2) {
    n += raw[i].length + raw[i + 1].length + 4;
  }
  return n + 2;
}

// ---------- generated static assets ----------
const assets = new Map();
const addAsset = (p, type, body) => assets.set(p, { type, body: Buffer.from(body) });

function generateCss() {
  let s = `
:root{--bg:#f6f8fa;--card:#ffffff;--ink:#1f2328;--muted:#636c76;--accent:#0969da;--border:#d0d7de;--ok:#1a7f37;--err:#cf222e}
*{box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;margin:0;background:var(--bg);color:var(--ink)}
header{display:flex;align-items:center;justify-content:space-between;padding:12px 24px;background:var(--card);border-bottom:1px solid var(--border)}
nav{display:flex;gap:12px;align-items:center}
nav button,button.primary,button.secondary{cursor:pointer;border-radius:6px;padding:6px 12px;font-size:14px;border:1px solid var(--border);background:var(--card);color:var(--ink)}
button.primary{background:var(--accent);color:#fff;border-color:var(--accent)}
main{max-width:1080px;margin:20px auto;padding:0 16px}
.card{background:var(--card);border:1px solid var(--border);border-radius:8px;padding:16px;margin-bottom:16px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:12px}
.item-card{border:1px solid var(--border);border-radius:8px;padding:12px;background:var(--card);display:flex;flex-direction:column;gap:8px}
.toolbar{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-bottom:12px}
input,select,textarea{padding:6px 10px;border:1px solid var(--border);border-radius:6px;font-size:14px}
.badge{display:inline-block;padding:2px 8px;border-radius:999px;background:#ddf4ff;color:#0969da;font-size:12px;font-weight:600}
.muted{color:var(--muted);font-size:13px}
.ok{color:var(--ok);font-weight:600}
.err{color:var(--err);font-weight:600}
.row{display:flex;gap:12px;align-items:center;flex-wrap:wrap}
`;
  for (let i = 0; i < 180; i++) {
    s += `.u-c${i}{color:hsl(${(i * 19) % 360},45%,38%);padding:${i % 4}px;margin:${i % 3}px}\n`;
  }
  return s;
}

function generateSvg(seed, w, h) {
  let shapes = '';
  for (let k = 0; k < 16; k++) {
    const cx = (k * 23 + seed * 7) % w;
    const cy = (k * 31 + seed * 11) % h;
    const r = 6 + (k % 10);
    shapes += `<circle cx="${cx}" cy="${cy}" r="${r}" fill="hsl(${(seed * 53 + k * 17) % 360},65%,${42 + (k % 3) * 10}%)" opacity="0.85"/>`;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}"><rect width="${w}" height="${h}" rx="8" fill="#eef2f6"/>${shapes}</svg>`;
}

// ~270 KB SPA bundle: includes realistic lazy modules + clean, leak-free client-side SPA.
function generateSpaBundle() {
  const N = Number(process.env.SPA_BUNDLE_ITEMS || 40000);
  let s = '"use strict";\n(function(){\n';
  for (let i = 0; i < 1600; i++) {
    s += `function __spaHelper${i}(a,b){var out=[];for(var k=0;k<a;k++){out.push((k*${i + 3}+b)%113)}return out.map(function(v){return v*3+${i}}).filter(Boolean)}\n`;
  }
  s += `
var __bootT0 = performance.now();
var __bootArr = [];
for (var i = 0; i < ${N}; i++) {
  __bootArr.push({ id: i, v: (i * 2654435761) % 1000003 });
}
__bootArr.sort(function(a, b) { return a.v - b.v; });
var __bootSum = 0;
for (var j = 0; j < __bootArr.length; j++) __bootSum += __bootArr[j].v % 7;
__bootArr = null; // allow immediate GC after boot computation
window.__spaBootSum = __bootSum;
window.__spaBootMs = performance.now() - __bootT0;

// Bounded SPA state: no unbounded history, logs, caches, or detached listeners.
var state = {
  user: null,
  route: '/',
  items: [],
  total: 0,
  page: 1,
  totalPages: 1,
  q: '',
  category: '',
  selectedItem: null,
  xhrSummary: null,
  cartCount: 0,
  notes: [],
  lastPoll: 'idle',
  lastSse: 'connecting',
  cartMessage: '',
  noteMessage: '',
};

var rootEl = null;
var headerEl = null;
var viewEl = null;
var footerEl = null;
var pollTimer = null;
var eventSource = null;
var activeAbort = null;
var sseActive = false;
var catalogReqId = 0;

function esc(v) {
  return String(v == null ? '' : v).replace(/[&<>"']/g, function(ch) {
    return ch === '&' ? '&amp;' : ch === '<' ? '&lt;' : ch === '>' ? '&gt;' : ch === '"' ? '&quot;' : '&#39;';
  });
}

function apiJson(url, opts) {
  return fetch(url, Object.assign({ credentials: 'same-origin' }, opts || {})).then(function(r) {
    if (!r.ok) {
      return r.text().catch(function() { return ''; }).then(function() {
        throw new Error('HTTP ' + r.status);
      });
    }
    return r.json();
  });
}

function xhrJson(url) {
  return new Promise(function(resolve, reject) {
    var xhr = new XMLHttpRequest();
    xhr.open('GET', url, true);
    xhr.withCredentials = true;
    xhr.onload = function() {
      if (xhr.status >= 200 && xhr.status < 300) {
        try { resolve(JSON.parse(xhr.responseText)); } catch (e) { reject(e); }
      } else {
        reject(new Error('XHR ' + xhr.status));
      }
    };
    xhr.onerror = function() { reject(new Error('XHR network error')); };
    xhr.send();
  });
}

function startBackgroundChannels() {
  if (!pollTimer) {
    pollTimer = setInterval(function() {
      if (!state.user) return;
      apiJson('/api/poll').then(function(d) {
        state.lastPoll = 'ok:' + d.unread + '@' + d.serverTime;
        var pollBadge = document.getElementById('poll-status');
        if (pollBadge) pollBadge.textContent = state.lastPoll;
      }).catch(function() {});
    }, 2000);
  }
  if (!eventSource && typeof EventSource === 'function') {
    eventSource = new EventSource('/api/events');
    eventSource.addEventListener('hello', function(ev) {
      state.lastSse = ev.data;
      var el = document.getElementById('sse-status');
      if (el) el.textContent = state.lastSse;
    });
    eventSource.addEventListener('tick', function(ev) {
      state.lastSse = ev.data;
      var el = document.getElementById('sse-status');
      if (el) el.textContent = state.lastSse;
    });
    sseActive = true;
  }
}

function stopBackgroundChannels() {
  if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
  if (eventSource) { eventSource.close(); eventSource = null; sseActive = false; }
  if (activeAbort) { activeAbort.abort(); activeAbort = null; }
}

function renderHeader() {
  if (!state.user) {
    headerEl.innerHTML = '<strong>BreakTest SPA</strong><span class="muted">Please sign in</span>';
    return;
  }
  headerEl.innerHTML =
    '<div class="row"><strong>BreakTest SPA</strong>' +
    '<nav>' +
    '<button type="button" data-nav="/">Dashboard</button>' +
    '<button type="button" data-nav="/catalog">Catalog</button>' +
    '<button type="button" data-nav="/account">Account</button>' +
    '</nav></div>' +
    '<div class="row">' +
    '<span class="badge" id="user-badge">' + esc(state.user) + '</span>' +
    '<span class="muted">Cart: <strong id="cart-count">' + state.cartCount + '</strong></span>' +
    '<span class="muted" id="poll-status">' + esc(state.lastPoll) + '</span>' +
    '<span class="muted" id="sse-status">' + esc(state.lastSse) + '</span>' +
    '</div>';
}

function renderLoginView() {
  viewEl.innerHTML =
    '<div class="card"><h1>Sign in</h1>' +
    '<div class="row" style="margin-bottom:12px">' +
    [1,2,3].map(function(i){ return '<img src="/static/avatar-' + i + '.svg" width="48" height="48" alt="avatar ' + i + '">'; }).join('') +
    '</div>' +
    '<form id="login-form" class="row">' +
    '<input id="login-username" name="username" type="text" aria-label="Username" placeholder="Username" required>' +
    '<button id="login-submit" type="submit" class="primary">Sign in</button>' +
    '</form>' +
    '<p id="login-error" class="err"></p></div>';
}

function renderDashboardView() {
  viewEl.innerHTML =
    '<div class="card"><h1>Dashboard</h1>' +
    '<p>Signed in as <strong id="dash-user">' + esc(state.user) + '</strong></p>' +
    '<div class="row">' +
    [1,2,3,4,5,6].map(function(i){ return '<img src="/static/avatar-' + i + '.svg" width="44" height="44" alt="badge ' + i + '">'; }).join('') +
    '</div>' +
    '<p class="muted">Recent notes: ' + state.notes.length + ' | Cart items: ' + state.cartCount + '</p>' +
    '</div>';
}

function renderCatalogView() {
  var cards = state.items.map(function(item) {
    return '<div class="item-card">' +
      '<img src="/static/item-' + ((item.id % 8) + 1) + '.svg" width="64" height="64" alt="' + esc(item.name) + '">' +
      '<a href="/item/' + item.id + '" data-item="' + item.id + '" class="item-link">' + esc(item.name) + '</a>' +
      '<span class="muted">' + esc(item.category) + ' — $' + item.price.toFixed(2) + '</span>' +
      '</div>';
  }).join('');
  viewEl.innerHTML =
    '<div class="card"><h1>Catalog</h1>' +
    '<div class="toolbar">' +
    '<input id="search-input" type="search" aria-label="Search catalog" value="' + esc(state.q) + '" placeholder="Search items...">' +
    '<select id="category-select" aria-label="Category">' +
    '<option value="">All categories</option>' +
    '<option value="Hardware"' + (state.category === 'Hardware' ? ' selected' : '') + '>Hardware</option>' +
    '<option value="Software"' + (state.category === 'Software' ? ' selected' : '') + '>Software</option>' +
    '<option value="Accessories"' + (state.category === 'Accessories' ? ' selected' : '') + '>Accessories</option>' +
    '</select>' +
    '<button id="search-btn" type="button" class="primary">Search</button>' +
    '<button id="prev-page" type="button"' + (state.page <= 1 ? ' disabled' : '') + '>Prev</button>' +
    '<button id="next-page" type="button"' + (state.page >= state.totalPages ? ' disabled' : '') + '>Next</button>' +
    '</div>' +
    '<p id="catalog-status" class="muted">Showing ' + state.items.length + ' of ' + state.total + ' (page ' + state.page + '/' + state.totalPages + ', q="' + esc(state.q) + '")</p>' +
    '<div class="grid" id="catalog-grid">' + cards + '</div>' +
    '</div>';
}

function renderItemView() {
  var item = state.selectedItem;
  if (!item) {
    viewEl.innerHTML = '<div class="card"><p>Loading item...</p></div>';
    return;
  }
  var summary = state.xhrSummary ? ('Stock: ' + state.xhrSummary.stock + ' | Rating: ' + state.xhrSummary.rating) : 'Loading summary...';
  viewEl.innerHTML =
    '<div class="card"><h1 id="item-title">' + esc(item.name) + '</h1>' +
    '<img src="/static/item-' + ((item.id % 8) + 1) + '.svg" width="96" height="96" alt="' + esc(item.name) + '">' +
    '<p id="item-desc">' + esc(item.description) + '</p>' +
    '<p id="item-xhr-summary" class="muted">' + esc(summary) + '</p>' +
    '<form id="cart-form" class="row">' +
    '<input id="qty-input" type="number" min="1" max="10" value="1" aria-label="Quantity">' +
    '<button id="add-to-cart" type="submit" class="primary">Add to cart</button>' +
    '</form>' +
    '<p id="cart-msg" class="ok">' + esc(state.cartMessage) + '</p>' +
    '</div>';
}

function renderAccountView() {
  var list = state.notes.map(function(n) { return '<li>' + esc(n.text) + '</li>'; }).join('');
  viewEl.innerHTML =
    '<div class="card"><h1>Account</h1>' +
    '<p>User: <strong id="account-user">' + esc(state.user) + '</strong></p>' +
    '<form id="note-form" class="row">' +
    '<input id="note-input" type="text" aria-label="Account note" placeholder="Add a note" required>' +
    '<button id="save-note" type="submit" class="primary">Save note</button>' +
    '</form>' +
    '<p id="note-msg" class="ok">' + esc(state.noteMessage) + '</p>' +
    '<ul id="notes-list">' + list + '</ul>' +
    '</div>';
}

function render() {
  renderHeader();
  if (!state.user) return renderLoginView();
  if (state.route === '/catalog') return renderCatalogView();
  if (state.route.indexOf('/item/') === 0) return renderItemView();
  if (state.route === '/account') return renderAccountView();
  return renderDashboardView();
}

function loadCatalog(opts) {
  if (opts && opts.q !== undefined) state.q = opts.q;
  if (opts && opts.category !== undefined) state.category = opts.category;
  if (opts && opts.page !== undefined) state.page = opts.page;
  var reqId = ++catalogReqId;
  var qs = 'q=' + encodeURIComponent(state.q) +
    '&category=' + encodeURIComponent(state.category) +
    '&page=' + state.page + '&limit=12';
  return apiJson('/api/items?' + qs).then(function(d) {
    if (reqId !== catalogReqId || state.route !== '/catalog') return;
    state.items = d.items;
    state.total = d.total;
    state.page = d.page;
    state.totalPages = d.totalPages;
    var gridEl = document.getElementById('catalog-grid');
    var statusEl = document.getElementById('catalog-status');
    var prevBtn = document.getElementById('prev-page');
    var nextBtn = document.getElementById('next-page');
    if (gridEl && statusEl) {
      gridEl.innerHTML = state.items.map(function(item) {
        return '<div class="item-card">' +
          '<img src="/static/item-' + ((item.id % 8) + 1) + '.svg" width="64" height="64" alt="' + esc(item.name) + '">' +
          '<a href="/item/' + item.id + '" data-item="' + item.id + '" class="item-link">' + esc(item.name) + '</a>' +
          '<span class="muted">' + esc(item.category) + ' — $' + item.price.toFixed(2) + '</span>' +
          '</div>';
      }).join('');
      statusEl.textContent = 'Showing ' + state.items.length + ' of ' + state.total + ' (page ' + state.page + '/' + state.totalPages + ', q="' + state.q + '")';
      if (prevBtn) prevBtn.disabled = state.page <= 1;
      if (nextBtn) nextBtn.disabled = state.page >= state.totalPages;
    } else {
      render();
    }
  });
}

function loadItem(id) {
  state.selectedItem = null;
  state.xhrSummary = null;
  state.cartMessage = '';
  render();
  return Promise.all([
    apiJson('/api/items/' + id).then(function(item) { state.selectedItem = item; }),
    xhrJson('/api/xhr-summary?id=' + id).then(function(sum) { state.xhrSummary = sum; }),
  ]).then(function() { render(); });
}

function loadAccount() {
  state.noteMessage = '';
  return apiJson('/api/me').then(function(me) {
    state.cartCount = me.cartCount;
    state.notes = me.notes;
    render();
  });
}

function navigate(path, push) {
  state.route = path;
  if (push !== false && window.location.pathname !== path) {
    history.pushState({ route: path }, '', path);
  }
  if (!state.user) { render(); return Promise.resolve(); }
  if (path === '/catalog') return loadCatalog();
  if (path.indexOf('/item/') === 0) return loadItem(path.slice('/item/'.length));
  if (path === '/account') return loadAccount();
  render();
  return Promise.resolve();
}

function mount() {
  rootEl = document.getElementById('app');
  rootEl.innerHTML = '<header id="spa-header"></header><main id="spa-view"></main><footer id="spa-footer" class="muted" style="max-width:1080px;margin:0 auto 24px;padding:0 16px">BreakTest SPA benchmark</footer>';
  headerEl = document.getElementById('spa-header');
  viewEl = document.getElementById('spa-view');
  footerEl = document.getElementById('spa-footer');

  // Single delegated click & submit handlers on rootEl: zero per-render listener leaks.
  rootEl.addEventListener('click', function(ev) {
    var navBtn = ev.target.closest('[data-nav]');
    if (navBtn) {
      ev.preventDefault();
      navigate(navBtn.getAttribute('data-nav'), true);
      return;
    }
    var itemLink = ev.target.closest('[data-item]');
    if (itemLink) {
      ev.preventDefault();
      navigate('/item/' + itemLink.getAttribute('data-item'), true);
      return;
    }
    if (ev.target.id === 'search-btn') {
      var qEl = document.getElementById('search-input');
      var cEl = document.getElementById('category-select');
      loadCatalog({ q: qEl ? qEl.value : '', category: cEl ? cEl.value : '', page: 1 });
      return;
    }
    if (ev.target.id === 'prev-page' && state.page > 1) {
      loadCatalog({ page: state.page - 1 });
      return;
    }
    if (ev.target.id === 'next-page' && state.page < state.totalPages) {
      loadCatalog({ page: state.page + 1 });
      return;
    }
  });

  rootEl.addEventListener('input', function(ev) {
    if (ev.target.id === 'search-input') {
      state.q = ev.target.value;
    }
  });

  rootEl.addEventListener('change', function(ev) {
    if (ev.target.id === 'category-select') {
      var qEl = document.getElementById('search-input');
      loadCatalog({ q: qEl ? qEl.value : '', category: ev.target.value, page: 1 });
    }
  });

  rootEl.addEventListener('submit', function(ev) {
    ev.preventDefault();
    if (ev.target.id === 'login-form') {
      var uEl = document.getElementById('login-username');
      var username = uEl ? uEl.value.trim() : '';
      apiJson('/api/login', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ username: username }),
      }).then(function(res) {
        state.user = res.username;
        state.cartCount = 0;
        state.notes = [];
        startBackgroundChannels();
        return navigate('/catalog', true);
      }).catch(function(err) {
        var eEl = document.getElementById('login-error');
        if (eEl) eEl.textContent = String(err.message || err);
      });
    } else if (ev.target.id === 'cart-form' && state.selectedItem) {
      var qtyEl = document.getElementById('qty-input');
      var qty = Math.max(1, Number(qtyEl ? qtyEl.value : 1) || 1);
      apiJson('/api/cart', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ id: state.selectedItem.id, qty: qty }),
      }).then(function(res) {
        state.cartCount = res.cartCount;
        state.cartMessage = 'Added ' + qty + ' to cart';
        render();
      });
    } else if (ev.target.id === 'note-form') {
      var noteEl = document.getElementById('note-input');
      var text = noteEl ? noteEl.value.trim() : '';
      if (!text) return;
      apiJson('/api/notes', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ text: text }),
      }).then(function(res) {
        state.notes = res.notes;
        state.noteMessage = 'Saved';
        render();
      });
    }
  });

  window.addEventListener('popstate', function() {
    navigate(window.location.pathname || '/', false);
  });
  window.addEventListener('beforeunload', stopBackgroundChannels);

  // Restore session if cookie already exists; otherwise render login.
  apiJson('/api/session').then(function(me) {
    if (!me.authenticated) {
      render();
      return;
    }
    state.user = me.username;
    state.cartCount = me.cartCount;
    state.notes = me.notes;
    startBackgroundChannels();
    return navigate(window.location.pathname || '/', false);
  }).catch(function() {
    render();
  });
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', mount);
} else {
  mount();
}
`;
  s += '})();\n';
  return s;
}

addAsset('/static/spa.css', 'text/css', generateCss());
addAsset('/static/spa.js', 'application/javascript', generateSpaBundle());
for (let i = 1; i <= 6; i++) addAsset(`/static/avatar-${i}.svg`, 'image/svg+xml', generateSvg(i, 48, 48));
for (let i = 1; i <= 8; i++) addAsset(`/static/item-${i}.svg`, 'image/svg+xml', generateSvg(i + 20, 96, 96));

// ---------- catalog data & bounded user sessions ----------
const ADJ = ['Red', 'Blue', 'Green', 'Fast', 'Compact', 'Durable', 'Smart', 'Classic'];
const CATS = ['Hardware', 'Software', 'Accessories'];
const ITEMS = [];
for (let id = 1; id <= 240; id++) {
  ITEMS.push({
    id,
    name: `Item ${id} - ${ADJ[id % ADJ.length]} Edition`,
    category: CATS[id % CATS.length],
    price: Math.round(((id * 11.37) % 150) * 100) / 100 + 5,
    description: `Detailed specification for ${ADJ[id % ADJ.length]} Edition item #${id}. `.repeat(6),
  });
}

const MAX_SESSIONS = 2000;
const sessions = new Map();

function getCookie(req, name) {
  const raw = req.headers.cookie;
  if (!raw) return null;
  for (const part of raw.split(';')) {
    const idx = part.indexOf('=');
    if (idx < 0) continue;
    if (part.slice(0, idx).trim() === name) return part.slice(idx + 1).trim();
  }
  return null;
}

function getSession(req) {
  const sid = getCookie(req, 'sid');
  return sid ? sessions.get(sid) || null : null;
}

const SHELL_HTML = Buffer.from(`<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>BreakTest SPA</title>
<link rel="stylesheet" href="/static/spa.css">
</head>
<body>
<div id="app">Loading...</div>
<script src="/static/spa.js"></script>
</body>
</html>`);

function sendBuf(req, res, routeKey, status, headers, buf, reqBytes) {
  const resBuf = Buffer.isBuffer(buf) ? buf : Buffer.from(buf);
  const allHeaders = Object.assign({ 'Content-Length': resBuf.length }, headers);
  res.writeHead(status, allHeaders);
  res.end(resBuf);
  recordRoute(routeKey, reqBytes, resBuf.length);
}

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let len = 0;
    req.on('data', (c) => {
      len += c.length;
      if (len > 1 << 20) { reject(new Error('Body too large')); req.destroy(); return; }
      chunks.push(c);
    });
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', reject);
  });
}

const server = http.createServer(async (req, res) => {
  const u = new URL(req.url, 'http://127.0.0.1');
  const p = u.pathname;
  const hdrBytes = estimateRequestHeaderBytes(req);

  if (p === '/__stats') {
    const body = JSON.stringify({
      ...stats,
      activeSessions: sessions.size,
    });
    res.writeHead(200, {
      'Content-Type': 'application/json',
      'Content-Length': Buffer.byteLength(body),
      'Cache-Control': 'no-store',
    });
    res.end(body);
    return;
  }

  if (p === '/favicon.ico') {
    res.writeHead(204);
    res.end();
    return;
  }

  try {
    const asset = assets.get(p);
    if (asset) {
      return sendBuf(
        req,
        res,
        `${req.method} ${p}`,
        200,
        { 'Content-Type': asset.type, 'Cache-Control': STATIC_CACHE },
        asset.body,
        hdrBytes
      );
    }

    if (req.method === 'GET' && (p === '/' || p === '/catalog' || p === '/account' || p.startsWith('/item/'))) {
      return sendBuf(
        req,
        res,
        `GET ${p}`,
        200,
        { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-cache' },
        SHELL_HTML,
        hdrBytes
      );
    }

    if (p === '/api/events' && req.method === 'GET') {
      res.writeHead(200, {
        'Content-Type': 'text/event-stream',
        'Cache-Control': 'no-store',
        Connection: 'keep-alive',
      });
      stats.sseConnectionsTotal++;
      stats.sseConnectionsActive++;
      let seq = 0;
      const writeEvent = (evName, payload) => {
        const msg = `event: ${evName}\nid: ${++seq}\ndata: ${payload}\n\n`;
        res.write(msg);
        stats.totalResponseBytes += Buffer.byteLength(msg);
      };
      writeEvent('hello', 'connected');
      recordRoute('GET /api/events', hdrBytes, 0);
      const timer = setInterval(() => {
        if (res.writableEnded) return;
        writeEvent('tick', `tick-${seq}`);
      }, 3000);
      req.on('close', () => {
        clearInterval(timer);
        stats.sseConnectionsActive--;
      });
      return;
    }

    const bodyBuf = (req.method === 'POST' || req.method === 'PUT') ? await readBody(req) : Buffer.alloc(0);
    const reqBytes = hdrBytes + bodyBuf.length;

    if (p === '/api/login' && req.method === 'POST') {
      await sleep(apiDelay());
      const payload = JSON.parse(bodyBuf.toString('utf8') || '{}');
      const username = String(payload.username || 'guest').slice(0, 64);
      const sid = crypto.randomBytes(12).toString('hex');
      if (sessions.size >= MAX_SESSIONS) {
        const oldest = sessions.keys().next().value;
        sessions.delete(oldest);
      }
      sessions.set(sid, { username, cart: [], notes: [] });
      return sendBuf(
        req,
        res,
        'POST /api/login',
        200,
        {
          'Content-Type': 'application/json',
          'Cache-Control': 'no-store',
          'Set-Cookie': `sid=${sid}; Path=/; HttpOnly; SameSite=Lax`,
        },
        JSON.stringify({ username, sid }),
        reqBytes
      );
    }

    if (p === '/api/session' && req.method === 'GET') {
      const s = getSession(req);
      if (!s) {
        return sendBuf(
          req,
          res,
          'GET /api/session',
          200,
          { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
          JSON.stringify({ authenticated: false }),
          reqBytes
        );
      }
      return sendBuf(
        req,
        res,
        'GET /api/session',
        200,
        { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
        JSON.stringify({
          authenticated: true,
          username: s.username,
          cartCount: s.cart.reduce((a, b) => a + b.qty, 0),
          notes: s.notes,
        }),
        reqBytes
      );
    }

    if (p === '/api/me' && req.method === 'GET') {
      const s = getSession(req);
      if (!s) {
        return sendBuf(
          req,
          res,
          'GET /api/me',
          401,
          { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
          '{"error":"unauthorized"}',
          reqBytes
        );
      }
      return sendBuf(
        req,
        res,
        'GET /api/me',
        200,
        { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
        JSON.stringify({
          username: s.username,
          cartCount: s.cart.reduce((a, b) => a + b.qty, 0),
          notes: s.notes,
        }),
        reqBytes
      );
    }

    if (p === '/api/items' && req.method === 'GET') {
      await sleep(apiDelay());
      const q = (u.searchParams.get('q') || '').trim().toLowerCase();
      const cat = (u.searchParams.get('category') || '').trim();
      const page = Math.max(1, Number(u.searchParams.get('page') || 1) || 1);
      const limit = Math.min(24, Math.max(1, Number(u.searchParams.get('limit') || 12) || 12));
      const filtered = ITEMS.filter((it) => {
        if (cat && it.category !== cat) return false;
        if (q && !it.name.toLowerCase().includes(q)) return false;
        return true;
      });
      const total = filtered.length;
      const totalPages = Math.max(1, Math.ceil(total / limit));
      const clampedPage = Math.min(page, totalPages);
      const start = (clampedPage - 1) * limit;
      return sendBuf(
        req,
        res,
        'GET /api/items',
        200,
        { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
        JSON.stringify({ items: filtered.slice(start, start + limit), total, page: clampedPage, totalPages }),
        reqBytes
      );
    }

    let m = p.match(/^\/api\/items\/(\d+)$/);
    if (m && req.method === 'GET') {
      await sleep(apiDelay());
      const id = Number(m[1]);
      const item = ITEMS[id - 1] || ITEMS[0];
      return sendBuf(
        req,
        res,
        `GET ${p}`,
        200,
        { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
        JSON.stringify(item),
        reqBytes
      );
    }

    if (p === '/api/xhr-summary' && req.method === 'GET') {
      await sleep(5 + Math.random() * 5);
      const id = Number(u.searchParams.get('id') || 1);
      return sendBuf(
        req,
        res,
        'GET /api/xhr-summary',
        200,
        { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
        JSON.stringify({ id, stock: 10 + (id % 25), rating: (4.0 + (id % 10) * 0.1).toFixed(1) }),
        reqBytes
      );
    }

    if (p === '/api/cart' && req.method === 'POST') {
      const s = getSession(req);
      if (!s) {
        return sendBuf(req, res, 'POST /api/cart', 401, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }, '{"error":"unauthorized"}', reqBytes);
      }
      await sleep(apiDelay());
      const payload = JSON.parse(bodyBuf.toString('utf8') || '{}');
      s.cart.push({ id: Number(payload.id || 1), qty: Math.max(1, Number(payload.qty || 1)) });
      if (s.cart.length > 20) s.cart.shift();
      const cartCount = s.cart.reduce((a, b) => a + b.qty, 0);
      return sendBuf(req, res, 'POST /api/cart', 200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }, JSON.stringify({ ok: true, cartCount }), reqBytes);
    }

    if (p === '/api/notes' && req.method === 'POST') {
      const s = getSession(req);
      if (!s) {
        return sendBuf(req, res, 'POST /api/notes', 401, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }, '{"error":"unauthorized"}', reqBytes);
      }
      await sleep(apiDelay());
      const payload = JSON.parse(bodyBuf.toString('utf8') || '{}');
      s.notes.push({ text: String(payload.text || '').slice(0, 120) });
      if (s.notes.length > 20) s.notes.shift();
      return sendBuf(req, res, 'POST /api/notes', 200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }, JSON.stringify({ ok: true, notes: s.notes }), reqBytes);
    }

    if (p === '/api/poll' && req.method === 'GET') {
      const s = getSession(req);
      if (!s) {
        return sendBuf(req, res, 'GET /api/poll', 401, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }, '{"error":"unauthorized"}', reqBytes);
      }
      return sendBuf(
        req,
        res,
        'GET /api/poll',
        200,
        { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
        JSON.stringify({ ok: true, username: s.username, serverTime: Date.now(), unread: s.notes.length }),
        reqBytes
      );
    }

    return sendBuf(req, res, `${req.method} ${p}`, 404, { 'Content-Type': 'text/plain', 'Cache-Control': 'no-store' }, 'not found', reqBytes);
  } catch (e) {
    try {
      return sendBuf(req, res, `${req.method} ${p}`, 500, { 'Content-Type': 'text/plain', 'Cache-Control': 'no-store' }, String(e), hdrBytes);
    } catch (_) { /* ignore */ }
  }
});

server.keepAliveTimeout = 30000;
server.listen(port, '127.0.0.1', () => process.stderr.write(`spa-site listening on 127.0.0.1:${port}\n`));

if (process.env.SITE_EXIT_ON_STDIN_CLOSE) {
  process.stdin.on('data', () => {});
  process.stdin.on('end', () => process.exit(0));
}
process.on('SIGTERM', () => process.exit(0));
process.on('SIGINT', () => process.exit(0));

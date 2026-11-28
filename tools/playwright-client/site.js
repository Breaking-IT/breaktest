'use strict';
// The local test site of the browser-flow checks: node site.js <port> (binds 127.0.0.1).
const http = require('http');

const port = Number(process.argv[2] || 8080);
let requests = 0;
let favicon = 0;

const STATIC_CACHE = 'public, max-age=3600';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const apiDelay = () => 5 + Math.random() * 15;

// ---------- generated static assets ----------
const assets = new Map();
const add = (p, type, body) => assets.set(p, { type, body: Buffer.from(body) });

function css(seed) {
  let s = `body{font-family:sans-serif;margin:16px}\n`;
  for (let i = 0; i < 150; i++) s += `.c${seed}-${i}{color:hsl(${(i * 13 + seed) % 360},50%,40%);margin:${i % 7}px;padding:${i % 5}px}\n`;
  return s;
}
function smallJs(seed) {
  let s = `window.__lib${seed}={};\n`;
  for (let i = 0; i < 60; i++) s += `window.__lib${seed}.f${i}=function(x){return x*${i + 1}+${seed}};\n`;
  return s;
}
function svg(i) {
  let body = '';
  for (let k = 0; k < 20; k++) body += `<circle cx="${(k * 13) % 120}" cy="${(k * 29) % 120}" r="${5 + (k % 9)}" fill="hsl(${(i * 47 + k * 11) % 360},60%,${40 + (k % 3) * 10}%)"/>`;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120" viewBox="0 0 120 120"><rect width="120" height="120" fill="#eee"/>${body}</svg>`;
}
// ~300 KB "app bundle": lots of unused (lazily parsed) functions plus a startup routine that
// sorts arrays and builds DOM, standing in for a SPA's boot cost. Records window.__bundleMs.
function bundle() {
  const N = Number(process.env.BUNDLE_ITEMS || 80000);
  let s = '"use strict";\n(function(){var __t0=performance.now();\n';
  for (let i = 0; i < 2000; i++) {
    s += `function unused${i}(a,b){var r=[];for(var k=0;k<a;k++){r.push((k*${i}+b)%97)}return r.map(function(x){return x*2+${i}}).filter(Boolean)}\n`;
  }
  s += `
var arr=[];
for(var i=0;i<${N};i++){arr.push({id:i,v:(i*2654435761)%1000003,name:'item'+i});}
arr.sort(function(a,b){return a.v-b.v;});
var sum=0;for(var j=0;j<arr.length;j++){sum+=arr[j].v%7;}
var map={};for(var m=0;m<5000;m++){map['k'+arr[m].id]=arr[m];}
var holder=document.createElement('div');holder.style.display='none';
var frag=document.createDocumentFragment();
for(var d=0;d<600;d++){var e=document.createElement('div');e.className='cell';e.textContent='cell '+arr[d].name;e.style.width=(100+d%50)+'px';frag.appendChild(e);}
holder.appendChild(frag);
document.addEventListener('DOMContentLoaded',function(){document.body.appendChild(holder);void document.body.offsetHeight;});
window.__bundleSum=sum;
window.__bundleMs=performance.now()-__t0;
`;
  s += '})();\n';
  return s;
}

add('/static/a.css', 'text/css', css(1));
add('/static/b.css', 'text/css', css(2));
add('/static/lib1.js', 'application/javascript', smallJs(1));
add('/static/lib2.js', 'application/javascript', smallJs(2));
add('/static/app.js', 'application/javascript', bundle());
add('/static/lib4.js', 'application/javascript', smallJs(4));
for (let i = 1; i <= 6; i++) add(`/static/img${i}.svg`, 'image/svg+xml', svg(i));
for (let i = 1; i <= 5; i++) add(`/static/d${i}.svg`, 'image/svg+xml', svg(i + 10));

// ---------- data ----------
const ADJ = ['Red', 'Blue', 'Green', 'Fast', 'Small', 'Large', 'Smart', 'Classic'];
const products = [];
for (let id = 1; id <= 200; id++) {
  products.push({ id, name: `Product ${id} - ${ADJ[id % ADJ.length]} widget`, price: Math.round((id * 7.31) % 100 * 100) / 100 + 1 });
}

// ---------- pages ----------
const head = (title, extra = '') => `<!doctype html><html><head><meta charset="utf-8"><title>${title}</title>
<link rel="stylesheet" href="/static/a.css"><link rel="stylesheet" href="/static/b.css">${extra}</head><body>
<nav><a href="/">Home</a> | <a href="/products">Products</a></nav>`;

const homePage = () => `${head('Shop home')}
<h1>Welcome to the shop</h1>
<div>${[1, 2, 3, 4, 5, 6].map((i) => `<img src="/static/img${i}.svg" width="60" height="60" alt="banner ${i}">`).join('')}</div>
<p>Browse our catalogue via the Products link above.</p>
<script src="/static/lib1.js"></script><script src="/static/lib2.js"></script>
<script src="/static/app.js"></script><script src="/static/lib4.js"></script>
</body></html>`;

const productsPage = () => `${head('Products')}
<h1>Products</h1>
<div><input name="q" type="search" aria-label="Search products"> <button id="s" type="button">Search</button></div>
<p id="status"></p><ul id="list"></ul>
<script src="/static/app.js"></script>
<script>
(function(){
  var list=document.getElementById('list'),status=document.getElementById('status'),q=document.querySelector('input[name=q]');
  function render(items){
    var frag=document.createDocumentFragment();
    items.forEach(function(p){var li=document.createElement('li');li.className='product';
      var a=document.createElement('a');a.href='/product/'+p.id;a.textContent=p.name;li.appendChild(a);
      li.appendChild(document.createTextNode(' $'+p.price));frag.appendChild(li);});
    list.innerHTML='';list.appendChild(frag);
  }
  fetch('/api/products').then(function(r){return r.json();}).then(function(d){render(d.items);});
  document.getElementById('s').addEventListener('click',function(){
    fetch('/api/search?q='+encodeURIComponent(q.value)).then(function(r){return r.json();}).then(function(d){
      render(d.items);status.textContent='Results for "'+d.q+'": '+d.items.length;});
  });
})();
</script></body></html>`;

const productPage = (id) => `${head('Product ' + id)}
<h1 id="title">Loading...</h1>
<div>${[1, 2, 3, 4, 5].map((i) => `<img src="/static/d${i}.svg" width="80" height="80" alt="photo ${i}">`).join('')}</div>
<p id="desc"></p>
<button id="add" type="button">Add to cart</button>
<p id="msg"></p>
<script src="/static/lib1.js"></script><script src="/static/app.js"></script><script src="/static/lib4.js"></script>
<script>
(function(){
  fetch('/api/product/${id}').then(function(r){return r.json();}).then(function(p){
    document.getElementById('title').textContent=p.name;document.getElementById('desc').textContent=p.description;});
  document.getElementById('add').addEventListener('click',function(){
    fetch('/api/cart',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({id:${id},qty:1})})
      .then(function(r){return r.json();}).then(function(){document.getElementById('msg').textContent='Added';});
  });
})();
</script></body></html>`;

const uploadPage = () => `${head('Upload')}
<h1>Upload</h1>
<form method="post" action="/upload" enctype="multipart/form-data">
<input type="file" name="file" aria-label="File"> <button type="submit">Upload</button>
</form></body></html>`;

// Minimal multipart/form-data reader: the parts' names, file names and bodies.
function multipart(body, type) {
  const m = /boundary=(?:"([^"]+)"|([^;]+))/.exec(type || '');
  if (!m) return [];
  const boundary = Buffer.from('--' + (m[1] || m[2]));
  const parts = [];
  let at = body.indexOf(boundary);
  while (at >= 0) {
    const start = at + boundary.length;
    if (body.slice(start, start + 2).toString() === '--') break;
    const next = body.indexOf(boundary, start);
    if (next < 0) break;
    const part = body.slice(start + 2, next - 2); // skip CRLF after boundary and before next
    const split = part.indexOf('\r\n\r\n');
    const headers = part.slice(0, split).toString();
    const name = /name="([^"]*)"/.exec(headers);
    const filename = /filename="([^"]*)"/.exec(headers);
    parts.push({ name: name && name[1], filename: filename && filename[1], data: part.slice(split + 4) });
    at = next;
  }
  return parts;
}

// ---------- server ----------
function send(res, status, type, body, cache) {
  res.writeHead(status, { 'Content-Type': type, 'Content-Length': Buffer.byteLength(body), 'Cache-Control': cache });
  res.end(body);
}

const server = http.createServer(async (req, res) => {
  const u = new URL(req.url, 'http://x');
  const p = u.pathname;
  if (p === '/__stats') {
    return send(res, 200, 'application/json', JSON.stringify({ requests, favicon }), 'no-store');
  }
  if (p === '/favicon.ico') {
    favicon++;
    res.writeHead(204);
    return res.end();
  }
  requests++;
  try {
    const a = assets.get(p);
    if (a) return send(res, 200, a.type, a.body, STATIC_CACHE);
    if (p === '/') return send(res, 200, 'text/html; charset=utf-8', homePage(), 'no-cache');
    if (p === '/products') return send(res, 200, 'text/html; charset=utf-8', productsPage(), 'no-cache');
    let m = p.match(/^\/product\/(\d+)$/);
    if (m) return send(res, 200, 'text/html; charset=utf-8', productPage(m[1]), 'no-cache');
    if (p === '/upload' && req.method === 'GET') return send(res, 200, 'text/html; charset=utf-8', uploadPage(), 'no-cache');
    if (p === '/upload' && req.method === 'POST') {
      const chunks = [];
      for await (const c of req) chunks.push(c);
      const file = multipart(Buffer.concat(chunks), req.headers['content-type']).find((x) => x.name === 'file');
      if (!file) return send(res, 400, 'text/plain', 'no file part', 'no-store');
      const sha = require('crypto').createHash('sha256').update(file.data).digest('hex');
      return send(res, 200, 'text/html; charset=utf-8', `${head('Uploaded')}
<h1>Uploaded</h1><p id="name">${file.filename}</p><p id="size">${file.data.length}</p><p id="sha256">${sha}</p></body></html>`, 'no-store');
    }
    if (p.startsWith('/api/')) {
      if (req.method === 'POST') for await (const _ of req) { /* drain */ }
      await sleep(apiDelay());
      if (p === '/api/products') return send(res, 200, 'application/json', JSON.stringify({ items: products }), 'no-store');
      if (p === '/api/search') {
        const q = (u.searchParams.get('q') || '').toLowerCase();
        const items = products.filter((x) => x.name.toLowerCase().includes(q));
        return send(res, 200, 'application/json', JSON.stringify({ q: u.searchParams.get('q') || '', items }), 'no-store');
      }
      m = p.match(/^\/api\/product\/(\d+)$/);
      if (m) {
        const pr = products[Number(m[1]) - 1] || products[0];
        return send(res, 200, 'application/json', JSON.stringify({ ...pr, description: 'A fine widget. '.repeat(20) }), 'no-store');
      }
      if (p === '/api/fail') return send(res, 500, 'application/json', JSON.stringify({ error: 'simulated failure', code: 'E_SPIKE' }), 'no-store');
      if (p === '/api/cart' && req.method === 'POST') return send(res, 200, 'application/json', '{"ok":true}', 'no-store');
    }
    send(res, 404, 'text/plain', 'not found', 'no-store');
  } catch (e) {
    try { send(res, 500, 'text/plain', String(e), 'no-store'); } catch (_) { /* ignore */ }
  }
});
server.keepAliveTimeout = 30000;
server.listen(port, '127.0.0.1', () => process.stderr.write(`site listening on 127.0.0.1:${port}\n`));

// When spawned by a harness: exit if the parent goes away (stdin pipe closes).
if (process.env.SITE_EXIT_ON_STDIN_CLOSE) {
  process.stdin.on('data', () => {});
  process.stdin.on('end', () => process.exit(0));
}
process.on('SIGTERM', () => process.exit(0));
process.on('SIGINT', () => process.exit(0));

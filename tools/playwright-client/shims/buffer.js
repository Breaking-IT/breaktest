// Minimal Uint8Array-based Buffer for the Playwright client protocol layer.
const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const REV = new Uint8Array(256).fill(255);
for (let i = 0; i < 64; i++) REV[B64.charCodeAt(i)] = i;
REV[45] = 62; REV[95] = 63; // url-safe

function b64decode(s) {
  s = String(s).replace(/[\s=]+/g, '');
  const out = new Uint8Array(Math.floor(s.length * 3 / 4));
  let acc = 0, bits = 0, n = 0;
  for (let i = 0; i < s.length; i++) {
    const v = REV[s.charCodeAt(i) & 255];
    if (v === 255) continue;
    acc = (acc << 6) | v; bits += 6;
    if (bits >= 8) { bits -= 8; out[n++] = (acc >> bits) & 255; }
  }
  return out.subarray(0, n);
}
function b64encode(u8) {
  let s = '';
  const n = u8.length;
  let i = 0;
  for (; i + 2 < n; i += 3) {
    const x = (u8[i] << 16) | (u8[i + 1] << 8) | u8[i + 2];
    s += B64[x >> 18] + B64[(x >> 12) & 63] + B64[(x >> 6) & 63] + B64[x & 63];
  }
  if (n - i === 1) { const x = u8[i] << 16; s += B64[x >> 18] + B64[(x >> 12) & 63] + '=='; }
  else if (n - i === 2) { const x = (u8[i] << 16) | (u8[i + 1] << 8); s += B64[x >> 18] + B64[(x >> 12) & 63] + B64[(x >> 6) & 63] + '='; }
  return s;
}
const hexOf = u8 => Array.from(u8, b => b.toString(16).padStart(2, '0')).join('');

class Buffer extends Uint8Array {
  static from(v, enc, len) {
    if (typeof v === 'string') {
      if (enc === 'base64' || enc === 'base64url') return wrap(b64decode(v));
      if (enc === 'hex') { const o = new Uint8Array(v.length >> 1); for (let i = 0; i < o.length; i++) o[i] = parseInt(v.substr(i * 2, 2), 16); return wrap(o); }
      return wrap(new TextEncoder().encode(v));
    }
    if (v instanceof ArrayBuffer) return new Buffer(v, enc, len);
    if (ArrayBuffer.isView(v)) return wrap(new Uint8Array(v.buffer, v.byteOffset, v.byteLength).slice());
    return wrap(Uint8Array.from(v));
  }
  static alloc(n) { return new Buffer(n); }
  static isBuffer(b) { return b instanceof Buffer; }
  static byteLength(v, enc) {
    if (typeof v !== 'string') return v.byteLength;
    return Buffer.from(v, enc).length;
  }
  static concat(list, total) {
    if (total === undefined) total = list.reduce((a, b) => a + b.length, 0);
    const out = new Buffer(total);
    let off = 0;
    for (const b of list) { if (off >= total) break; out.set(b.subarray(0, total - off), off); off += b.length; }
    return out;
  }
  toString(enc) {
    if (enc === 'base64') return b64encode(this);
    if (enc === 'base64url') return b64encode(this).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    if (enc === 'hex') return hexOf(this);
    return new TextDecoder().decode(this);
  }
  toJSON() { return { type: 'Buffer', data: Array.from(this) }; }
  equals(o) { return this.length === o.length && this.every((v, i) => v === o[i]); }
  slice(a, b) { return this.subarray(a, b); }
  subarray(a, b) { const s = super.subarray(a, b); return wrap(s); }
}
function wrap(u8) { return new Buffer(u8.buffer, u8.byteOffset, u8.length); }

export { Buffer };

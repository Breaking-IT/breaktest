export type ResponseImage = { mimeType: string; size: number; base64?: string };

/** Characters of a body put on screen at a time. A browser lays out a block of text as a
 * whole, and megabytes of it (worst on one line) stall the window for seconds. */
export const BODY_PAGE = 100_000;
/** Above this a body is not parsed just to decide which views to offer. */
const PARSE_LIMIT = 200_000;

/** Whether a body decoded as text is binary data: the start of it has a NUL, or more than a
 * few characters that text does not have (what could not be decoded, control characters). */
export function looksBinary(body: string): boolean {
  const length = Math.min(body.length, 4096);
  let odd = 0;
  for (let i = 0; i < length; i++) {
    const c = body.charCodeAt(i);
    if (c === 0) return true;
    if (c === 0xfffd || c < 9 || (c > 13 && c < 32 && c !== 27) || (c >= 0x7f && c <= 0x9f)) odd++;
  }
  return odd * 50 > length;
}

/** The first `limit` UTF-16 units of `text`, one fewer when that would split a surrogate pair:
 * half a pair is not text, and JSON readers such as serde_json reject it. */
export function cutText(text: string, limit: number): string {
  if (text.length <= limit) return text;
  const last = text.charCodeAt(limit - 1);
  return text.slice(0, last >= 0xd800 && last <= 0xdbff ? limit - 1 : limit);
}

/** The part of `text` on page `page` (from 0), and where it starts. */
export function bodyPage(text: string, page: number): { text: string; from: number; pages: number } {
  const pages = Math.max(1, Math.ceil(text.length / BODY_PAGE));
  if (pages === 1) return { text, from: 0, pages };
  const from = Math.min(Math.max(page, 0), pages - 1) * BODY_PAGE;
  return { text: text.slice(from, from + BODY_PAGE), from, pages };
}

export function responseViewFormat(body: string, contentType: string): 'html' | 'json' | null {
  const mime = contentType.split(';', 1)[0].trim().toLowerCase();
  if (mime === 'text/html' || mime === 'application/xhtml+xml') return 'html';
  const jsonType = mime === 'application/json' || mime === 'text/json' || mime.endsWith('+json');
  // A large body is taken at its word: the JSON view says so when it is not JSON after all.
  const jsonLike = jsonType || /^\s*[\[{]/.test(body);
  if (body.length > PARSE_LIMIT) { if (jsonLike) return 'json'; }
  else if (jsonLike) {
    try { JSON.parse(body); return 'json'; } catch { return null; }
  }
  return /^\s*(?:<!doctype\s+html\b|<(?:html|head|body|main|article|section|div|p|h[1-6]|table|ul|ol|form)\b)/i.test(body) ? 'html' : null;
}

/** Build a static document for a sandboxed frame, keeping only text and layout elements. */
export function htmlPreview(source: string): string {
  const template = document.createElement('template');
  template.innerHTML = source;
  const allowed = new Set('article section main header footer div span p br h1 h2 h3 h4 h5 h6 b strong i em small pre code blockquote ul ol li table thead tbody tfoot tr th td hr dl dt dd'.split(' '));
  template.content.querySelectorAll('script,style,template,iframe,object,noscript').forEach(node => node.remove());
  for (const el of Array.from(template.content.querySelectorAll('*')).reverse()) {
    if (!allowed.has(el.localName)) { el.replaceWith(...el.childNodes); continue; }
    for (const attr of Array.from(el.attributes)) el.removeAttribute(attr.name);
  }
  return '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'"><style>body{font:14px system-ui;overflow-wrap:anywhere}pre{white-space:pre-wrap}table{border-collapse:collapse}td,th{padding:4px;border:1px solid #aaa}</style>' + template.innerHTML;
}

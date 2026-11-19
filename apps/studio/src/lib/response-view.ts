export type ResponseImage = { mimeType: string; size: number; base64?: string };

export function responseViewFormat(body: string, contentType: string): 'html' | 'json' | null {
  const mime = contentType.split(';', 1)[0].trim().toLowerCase();
  if (mime === 'text/html' || mime === 'application/xhtml+xml') return 'html';
  if (mime === 'application/json' || mime === 'text/json' || mime.endsWith('+json') || /^\s*[\[{]/.test(body)) {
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

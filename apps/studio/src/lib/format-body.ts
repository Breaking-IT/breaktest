export function bodyFormat(body: string, headers: string): string | null {
  const type = headers.match(/^content-type:\s*([^;\r\n]+)/im)?.[1].toLowerCase() ?? '';
  if (/json/.test(type) || /^[\s]*[\[{]/.test(body)) return 'json';
  if (/html/.test(type) || /^\s*<!doctype html|^\s*<html/i.test(body)) return 'html';
  if (/javascript|ecmascript/.test(type)) return 'babel';
  if (/css/.test(type)) return 'css';
  if (/x-www-form-urlencoded/.test(type)) return 'form';
  return null;
}
export async function formatBody(body: string, headers: string): Promise<string> {
  const parser = bodyFormat(body, headers);
  if (parser === 'json') return JSON.stringify(JSON.parse(body), null, 2);
  if (parser === 'form') return Array.from(new URLSearchParams(body), ([key, value]) => `${key} = ${value}`).join('\n');
  if (!parser) throw new Error('Formatting is available for JSON, HTML, JavaScript, CSS and form data.');
  const [{ format }, babel, estree, html, postcss] = await Promise.all([
    import('prettier/standalone'), import('prettier/plugins/babel'), import('prettier/plugins/estree'), import('prettier/plugins/html'), import('prettier/plugins/postcss'),
  ]);
  return format(body, { parser, plugins: [babel.default, estree.default, html.default, postcss.default], printWidth: 100 });
}

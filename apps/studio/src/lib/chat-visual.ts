type Series = { name: string; values: number[] };
type Chart = { type: 'bar' | 'line'; title: string; labels: string[]; series: Series[] };
type Escape = (text: string) => string;

function label(value: unknown): value is string {
  return typeof value === 'string' && !!value.trim() && value.length <= 120;
}

function parseChart(source: string): Chart | null {
  let chart;
  try {
    chart = JSON.parse(source);
  } catch {
    return null;
  }
  if (!chart || !['bar', 'line'].includes(chart.type) || !label(chart.title)) return null;
  const { labels, series } = chart;
  if (
    !Array.isArray(labels) ||
    labels.length < (chart.type === 'line' ? 2 : 1) ||
    labels.length > 24 ||
    !labels.every(label)
  )
    return null;
  if (!Array.isArray(series) || !series.length || series.length > 4) return null;
  for (const item of series) {
    if (
      !label(item?.name) ||
      !Array.isArray(item.values) ||
      item.values.length !== labels.length ||
      !item.values.every((v: number) => Number.isFinite(v) && v >= 0)
    )
      return null;
  }
  return chart;
}

const colors = ['var(--accent)', 'var(--warn)', 'var(--ok)', 'var(--variable)'];

function renderChart({ type, title, labels, series }: Chart, escape: Escape): string {
  const max = Math.max(...series.flatMap((s) => s.values)) || 1;
  const legend = series
    .map((s, i) => `<span><i style="background:${colors[i]}"></i>${escape(s.name)}</span>`)
    .join('');
  const rows = labels
    .map((name, j) => {
      const values = series
        .map((s, i) => {
          const v = s.values[j];
          return `<div class="bt-value" title="${escape(s.name)}"><span class="bt-series">${escape(s.name)}: </span><svg aria-hidden="true" width="100%" height="8"><rect width="${(v / max) * 100}%" height="8" rx="2" fill="${colors[i]}"/></svg><span>${v}</span></div>`;
        })
        .join('');
      return `<div class="bt-group"><b>${escape(name)}</b>${values}</div>`;
    })
    .join('');
  let plot = rows;
  if (type === 'line') {
    const lines = series
      .map((s, i) => {
        const points = s.values.map((v, j) => {
          const x = 4 + (312 * j) / (labels.length - 1);
          const y = 124 - 120 * (v / max);
          return { x, y, tip: escape(`${labels[j]} · ${s.name}: ${v}`) };
        });
        return `<g stroke="${colors[i]}"><polyline fill="none" stroke-width="2" points="${points.map((p) => `${p.x},${p.y}`).join(' ')}"/>${points
          .map(
            (p) =>
              `<circle cx="${p.x}" cy="${p.y}" r="3" fill="var(--panel)" stroke-width="2"><title>${p.tip}</title></circle>`,
          )
          .join('')}</g>`;
      })
      .join('');
    plot = `<div class="bt-plot" aria-hidden="true"><div><span>${max}</span><span>0</span></div>
      <svg viewBox="0 0 320 128"><path d="M4 4H316M4 64H316M4 124H316" stroke="var(--line)"/>${lines}</svg>
      <footer><span>${escape(labels[0])}</span><span>${escape(labels[labels.length - 1])}</span></footer></div>
      <details><summary>View values</summary>${rows}</details>`;
  }
  return `<figure class="bt-visual"><figcaption>${escape(title)}</figcaption><div class="bt-legend">${legend}</div>${plot}</figure>\n`;
}

// Keep model SVG isolated in an image document. Never insert its markup into the chat DOM.
function renderImage(source: string, escape: Escape): string | null {
  if (typeof DOMParser === 'undefined' || /<!|<\?|[\uD800-\uDFFF]/u.test(source)) return null;
  const svg = new DOMParser().parseFromString(source, 'image/svg+xml').documentElement;
  const ns = 'http://www.w3.org/2000/svg';
  if (svg.localName !== 'svg' || svg.namespaceURI !== ns || !svg.hasAttribute('viewBox')) return null;
  const box = svg
    .getAttribute('viewBox')!
    .trim()
    .split(/[\s,]+/)
    .map(Number);
  if (box.length !== 4 || !box.every(Number.isFinite) || box[2] <= 0 || box[3] <= 0) return null;
  const title = svg.querySelector('title')?.textContent;
  if (!label(title)) return null;
  const children = svg.querySelectorAll('*');
  if (children.length > 300) return null;
  for (const node of [svg, ...children]) {
    if (
      node.namespaceURI !== ns ||
      !/^(svg|title|desc|g|rect|circle|ellipse|line|polyline|polygon|path|text|tspan)$/.test(node.localName)
    )
      return null;
    for (const attr of node.attributes) {
      if (/^(on|style$|href$|base$)/i.test(attr.localName) || /url\s*\(/i.test(attr.value)) return null;
    }
  }
  return `<figure class="bt-visual"><img alt="${escape(title)}" src="data:image/svg+xml,${encodeURIComponent(source)}"></figure>\n`;
}

export function renderChatVisual(kind: string, source: string, escape: Escape): string | null {
  if (source.length > 16384) return null;
  if (kind === 'bt-image') return renderImage(source, escape);
  if (kind !== 'bt-chart') return null;
  const chart = parseChart(source);
  return chart && renderChart(chart, escape);
}

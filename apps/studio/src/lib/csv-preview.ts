export type PreviewRow = { cells: string[]; offsets: number[]; line: number };

/** Read only the requested number of nonempty CSV records. Offsets use editor UTF-16 positions. */
export function csvPreview(text: string, delimiter = ",", limit = 2, quoted = true): PreviewRow[] {
  const separator = delimiter === "\\t" ? "\t" : delimiter || ",";
  const rows: PreviewRow[] = [];
  let pos = text.startsWith("\uFEFF") ? 1 : 0,
    line = 1;
  while (pos < text.length && rows.length < limit) {
    const start = pos,
      startLine = line;
    const cells: string[] = [],
      offsets = [pos];
    let cell = "",
      inQuotes = false;
    for (;;) {
      const c = text[pos];
      if (!inQuotes && (c === undefined || c === "\n" || c === "\r")) {
        if (pos > start) rows.push({ cells: [...cells, cell], offsets, line: startLine });
        if (c === "\r" && text[pos + 1] === "\n") pos++;
        pos++;
        line++;
        break;
      }
      if (c === undefined) return rows; // incomplete quoted record
      if (quoted && c === '"') {
        if (inQuotes && text[pos + 1] === '"') {
          cell += '"';
          pos++;
        } else inQuotes = !inQuotes;
      } else if (!inQuotes && text.startsWith(separator, pos)) {
        cells.push(cell);
        cell = "";
        pos += separator.length;
        offsets.push(pos);
        continue;
      } else {
        cell += c;
        if (c === "\n") line++;
      }
      pos++;
    }
  }
  return rows;
}

export function previewRows(text: string, delimiter = ",", limit = 10): string[][] {
  return csvPreview(text, delimiter, limit).map((row) => row.cells);
}

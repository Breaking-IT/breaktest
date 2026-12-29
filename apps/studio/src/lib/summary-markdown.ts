import MarkdownIt from "markdown-it";

// Saved results can come from another project. Never load external images,
// execute HTML or navigate the Studio webview from a summary.
const markdown = new MarkdownIt({ html: false, breaks: true })
  .disable(["image", "link", "autolink"]);

export function renderSummary(text: string) {
  return markdown.render(text);
}

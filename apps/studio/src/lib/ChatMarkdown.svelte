<script lang="ts">
  import "./chat-visual.css";
  import {renderChatMarkdown} from './chat-markdown';
  import {copyText, type OpenEvidence} from './chat-ux';
  let {text, openEvidence}: {text:string; openEvidence:OpenEvidence} = $props();
  // Preserve parsed replies when another message streams or history state refreshes.
  const html = $derived(renderChatMarkdown(text));

  function controls(node: HTMLElement) {
    function click(event: MouseEvent) {
      const button = event.target instanceof Element ? event.target.closest('button') : null;
      if (!button || !node.contains(button)) return;
      if (button.dataset.evidence) {
        void openEvidence(button.dataset.evidence);
        return;
      }
      const block = button.parentElement;
      if (button.dataset.copy === 'code') {
        void copyText(button, block?.querySelector('pre code')?.textContent ?? '');
      } else if (button.dataset.copy === 'table') {
        const rows = block?.querySelector('table')?.rows;
        if (rows) void copyText(button, Array.from(rows, row =>
          Array.from(row.cells, cell => cell.innerText.replace(/[\t\r\n]+/g,' ')).join('\t')).join('\n'));
      }
    }
    node.addEventListener('click',click);
    return { destroy: () => node.removeEventListener('click',click) };
  }
</script>

<div class="markdown" use:controls>{@html html}</div>

<style>
  .markdown :global(button[data-evidence]) {
    display:inline; padding:0; border:0; background:none; color:var(--accent); font:inherit;
    text-align:inherit; text-decoration:underline; text-underline-offset:2px; overflow-wrap:anywhere;
  }
  .markdown :global(button[data-evidence]:hover) { background:var(--select); }
  .markdown :global(.chat-block) { margin:.75em 0; min-width:0; }
  .markdown :global(.chat-block pre) { margin:4px 0; overflow:auto; }
  .markdown :global(.chat-block button[data-copy]) { display:block; margin-left:auto; padding:2px 6px; font-size:11px; color:var(--dim); }
</style>

<script lang="ts">
  import {renderChatMarkdown} from './chat-markdown';
  let {text}: {text:string} = $props();
  // Preserve parsed replies when another message streams or history state refreshes.
  const html = $derived(renderChatMarkdown(text));
</script>

{@html html}

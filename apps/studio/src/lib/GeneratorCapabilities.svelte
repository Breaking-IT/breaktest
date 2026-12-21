<script lang="ts">
  let { browser }: { browser: boolean } = $props();
</script>

<span class="capabilities">
  <span role="img" aria-label="HTTP supported" title="HTTP supported">
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="9" />
      <ellipse cx="12" cy="12" rx="4" ry="9" />
      <path d="M3 12h18" />
    </svg>
  </span>
  {#if browser}
    <span role="img" aria-label="Browser supported" title="Browser supported">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <rect x="2" y="4" width="20" height="16" rx="2.5" />
        <path d="M2 9h20M6 6.5h.2M9 6.5h.2" />
      </svg>
    </span>
  {/if}
</span>

<style>
  .capabilities { display:inline-flex; gap:8px; vertical-align:middle; color:var(--dim); min-width:42px }
  svg { display:block; width:17px; height:17px; fill:none; stroke:currentColor; stroke-width:1.75; stroke-linecap:round }
</style>

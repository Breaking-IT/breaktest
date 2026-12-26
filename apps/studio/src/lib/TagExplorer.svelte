<script lang="ts">
  import { mountTagExplorer, type TagBreakdown } from "../../../../crates/bt-report/assets/tag-explorer.mjs";
  import "../../../../crates/bt-report/assets/tag-explorer.css";
  let { runs }: { runs: (TagBreakdown | undefined)[] } = $props();
  let panel: HTMLElement;
  $effect(() => mountTagExplorer(panel, runs));
</script>

<section aria-label="Metric tags" bind:this={panel}></section>

<script lang="ts">
  // The plan as a tree: flows with their steps, scenarios, profiles.
  import type { OutlineNode } from "./backend";
  import Self from "./Outline.svelte";

  let { nodes, selected, depth = 0, onSelect }: { nodes: OutlineNode[]; selected: string; depth?: number; onSelect: (node: OutlineNode) => void } = $props();

  const icons: Record<string, string> = {
    flow: "◆",
    scenario: "▶",
    workload: "◇",
    profile: "●",
    request: "→",
    transaction: "▣",
    parallel: "⇉",
    repeat: "↻",
    while: "↻",
    if: "?",
    forEach: "∀",
    include: "⤷",
    think: "…",
    csv: "▤",
    set: "=",
    script: "ƒ",
  };
</script>

<ul class:root={depth === 0}>
  {#each nodes as node (node.path.join("/"))}
    {@const key = node.path.join("/")}
    <li>
      <button class="row ghost" class:selected={selected === key} class:top={depth === 0} style:padding-left="{8 + depth * 14}px" onclick={() => onSelect(node)} title={node.detail}>
        <span class="icon {node.kind}">{icons[node.kind] ?? "·"}</span>
        <span class="label">{node.label}</span>
        {#if node.detail && node.kind !== "request"}<span class="detail">{node.detail}</span>{/if}
      </button>
      {#if node.children.length}
        <Self nodes={node.children} {selected} depth={depth + 1} {onSelect} />
      {/if}
    </li>
  {/each}
</ul>

<style>
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .row {
    width: 100%;
    justify-content: flex-start;
    border-radius: 0;
    padding-top: 3px;
    padding-bottom: 3px;
    padding-right: 8px;
    gap: 7px;
  }

  .row:hover {
    background: var(--raised);
    border-color: transparent;
  }

  .row.selected {
    background: var(--select);
  }

  .row.top {
    font-weight: 600;
    margin-top: 4px;
  }

  .icon {
    width: 14px;
    text-align: center;
    color: var(--dim);
    flex: none;
  }

  .icon.request {
    color: var(--accent);
  }

  .icon.transaction,
  .icon.flow {
    color: var(--warn);
  }

  .icon.scenario {
    color: var(--ok);
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .detail {
    color: var(--dim);
    font-size: 11px;
    margin-left: auto;
    flex: none;
  }
</style>

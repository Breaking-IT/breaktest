<script lang="ts">
  import type { deliveryStatus } from "./delivery.ts";

  let { status, total, stopping, finalizing }: {
    status: ReturnType<typeof deliveryStatus>;
    total: number;
    stopping: boolean;
    finalizing: boolean;
  } = $props();
  const mib = (bytes: number) => (bytes / 1048576).toFixed(1);
</script>

{#if stopping && !finalizing}
  <span role="status">Waiting for {status.remaining} of {total} generators{#if status.reporting} · {mib(status.queued)} MiB queued{/if}</span>
{:else if !finalizing && status.highest >= 0.5}
  <span class:critical={status.highest >= 0.8} class="high" role="status">
    Busiest result queue {Math.floor(status.highest * 100)}% full · {mib(status.queued)} MiB queued across generators.
    {#if status.highest >= 0.8}Stop to drain results before the queue fills.{/if}
  </span>
{/if}

<style>
  span { display: inline-block; margin-right: 12px }
  .high { color: var(--warn) }
  .critical { color: var(--bad) }
</style>

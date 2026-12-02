<script lang="ts">
  // A transaction's filmstrip on its waterfall's time axis: as many thumbnails as fit, each
  // what the page showed at the end of its part of the axis (stripCells), the ones that changed
  // outlined, and a tick where each frame was presented. `hover` (ms from the start) draws the
  // line the list's preview is of.
  import { stripCells, offsetText, type FilmAxis, type FilmFrame } from "./filmstrip";

  let { frames, axis, hover = null, height = 40 }: { frames: FilmFrame[]; axis: FilmAxis; hover?: number | null; height?: number } = $props();
  let width = $state(0);
  const cells = $derived(width > 0 ? stripCells(frames, axis, width, height) : []);
  const ticks = $derived(frames.filter((f) => f.at >= axis.start).map((f) => Math.min(100, ((f.at - axis.start) / Math.max(1, axis.span)) * 100)));
</script>

<div class="strip" style:height={`${height + 4}px`} bind:clientWidth={width} role="img" aria-label={`Filmstrip: ${frames.length} ${frames.length === 1 ? "frame" : "frames"} of the page over ${offsetText(axis.span).slice(1)}; point at it or at the waterfall to see the page at that time`}>
  {#each cells as cell, i (i)}
    <span class="cell" class:changed={cell.changed} style:height={`${height}px`} style:left={`${cell.left}px`} style:width={`${cell.width}px`} title={`The page at ${offsetText(cell.at)}`}>
      {#if cell.frame}<img src={cell.frame.src} alt="" draggable="false" />{/if}
    </span>
  {/each}
  {#each ticks as at, i (i)}<i class="tick" style:left={`${at}%`}></i>{/each}
  {#if hover !== null}<i class="cursor" style:left={`${Math.min(100, Math.max(0, (hover / Math.max(1, axis.span)) * 100))}%`}></i>{/if}
</div>

<style>
  .strip { position: relative; background: var(--raised); border-radius: 4px; overflow: hidden; cursor: crosshair; }
  .cell { position: absolute; top: 0; display: flex; justify-content: center; padding: 0 1px; box-sizing: border-box; }
  .cell img { height: 100%; max-width: 100%; object-fit: contain; border: 1px solid var(--line); border-radius: 2px; box-sizing: border-box; background: #fff; opacity: 0.55; -webkit-user-drag: none; }
  .cell.changed img { opacity: 1; border-color: var(--accent); }
  .tick { position: absolute; bottom: 0; height: 3px; width: 1px; margin-left: -0.5px; background: var(--accent); pointer-events: none; }
  .cursor { position: absolute; top: 0; bottom: 0; width: 1px; margin-left: -0.5px; background: var(--text); pointer-events: none; }
</style>

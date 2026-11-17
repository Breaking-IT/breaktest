<script lang="ts">
  // The start screen's mark, above its title: the BreakTest mark in motion. Bars grow like a rising
  // chart; the hammer comes down on top of them three times, each blow pressing the chart
  // lower, until it lies flat; then the hammer lifts and the chart grows again.
  //
  // It is built from plain boxes animated with `transform` and `opacity` only, so the
  // browser's compositor runs it without layout, paint or script on each frame. It exists
  // only while the start screen is shown, stops while the window is hidden, and stands still
  // for people who ask their system for reduced motion.
  //
  // Geometry (stage units): the chart's ground is at y = 240 and its bars rise to the right.
  // The hammer turns around (90, 206); its striking face is 33 below the handle's axis, 190
  // along it, which puts it over the middle of the chart. At -21.8, -12 and -2 degrees that
  // face lies on the tops of the bars there when they are pressed to 68%, 36% and 6% of
  // their height: the three blows.
  const heights = [46, 64, 84, 100, 122, 140, 164, 186];
  // Chips that fly off at each blow: direction in stage units.
  const chips = [
    [-70, -46],
    [-34, -72],
    [8, -84],
    [44, -62],
    [74, -30],
    [-96, -18],
  ];
  let hidden = $state(document.hidden);
</script>

<svelte:document onvisibilitychange={() => (hidden = document.hidden)} />

<div class="backdrop" class:paused={hidden} aria-hidden="true">
  <div class="stage">
    <div class="chart">
      {#each heights as height, i (i)}
        <div class="press" style:left="{150 + i * 34}px" style:height="{height}px">
          <div class="bar" style:animation-delay="{i * 0.09}s"></div>
        </div>
      {/each}
      <div class="ground"></div>
    </div>
    {#each chips as [dx, dy], i (i)}
      <div class="chip" style:--dx="{dx}px" style:--dy="{dy}px" style:--turn="{(i % 2 ? -1 : 1) * (140 + i * 40)}deg"></div>
    {/each}
    <div class="hammer">
      <div class="handle"></div>
      <div class="head"></div>
      <div class="flash"></div>
    </div>
  </div>
</div>

<style>
  /* The mark stands above the title, in the flow of the start screen: nothing covers it, and
     it leaves the screen when the window is too low for it and the list below. */
  .backdrop {
    position: relative;
    flex: none;
    width: 300px;
    height: 150px;
    overflow: hidden;
    pointer-events: none;
    opacity: 0.85;
  }

  @media (max-height: 620px) {
    .backdrop {
      display: none;
    }
  }

  .stage {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 460px;
    height: 280px;
    transform: translate(-50%, -50%) scale(0.52);
  }

  .stage * {
    position: absolute;
  }

  .chart {
    inset: 0;
    animation: jolt 8s linear infinite;
  }

  /* Two layers per bar: the outer one is pressed down by the blows, all bars at once; the
     inner one grows, each bar a little after the one before. */
  .press {
    bottom: 40px;
    width: 24px;
    transform-origin: 50% 100%;
    animation: press 8s infinite both;
    will-change: transform;
  }

  .bar {
    inset: 0;
    border-radius: 2px 2px 0 0;
    background: linear-gradient(#f0c75f, #d9ad4d);
    transform-origin: 50% 100%;
    animation: grow 8s cubic-bezier(0.3, 0, 0.2, 1) infinite both;
    will-change: transform;
  }

  .ground {
    left: 130px;
    right: 30px;
    bottom: 38px;
    height: 2px;
    background: #d9ad4d;
    opacity: 0.6;
  }

  /* The hammer turns around the end of its handle. */
  .hammer {
    left: 90px;
    top: 206px;
    width: 0;
    height: 0;
    transform-origin: 0 0;
    animation: slam 8s infinite both;
    will-change: transform;
  }

  .handle {
    left: 0;
    top: -11px;
    width: 184px;
    height: 22px;
    border-radius: 7px;
    background: linear-gradient(#4c99c3, #2e7eaa);
  }

  .head {
    left: 168px;
    top: -33px;
    width: 44px;
    height: 66px;
    border-radius: 7px;
    background: linear-gradient(90deg, #f0c75f, #d9ad4d 55%, #f1c557);
  }

  /* A glow along the striking face, lit for an instant at each blow. */
  .flash {
    left: 115px;
    top: 22px;
    width: 150px;
    height: 22px;
    border-radius: 50%;
    background: radial-gradient(closest-side, #fff3c4, #f0c75f 45%, transparent);
    opacity: 0;
    animation: flash 8s linear infinite both;
    will-change: transform, opacity;
  }

  .chip {
    left: 278px;
    top: 0;
    width: 7px;
    height: 7px;
    border-radius: 1px;
    background: #f0c75f;
    opacity: 0;
    animation: chip 8s linear infinite both;
    will-change: transform, opacity;
  }

  .paused .chart,
  .paused .press,
  .paused .bar,
  .paused .hammer,
  .paused .flash,
  .paused .chip {
    animation-play-state: paused;
  }

  /* The chart grows in the first third and stands; it shrinks again, unseen, once the
     blows have pressed it flat, so that the next round starts from the ground. */
  @keyframes grow {
    0% {
      transform: scaleY(0.06);
    }
    32%,
    78% {
      transform: scaleY(1);
    }
    84%,
    100% {
      transform: scaleY(0.06);
    }
  }

  /* Blows land at 46%, 57% and 68%. Each presses the chart lower; it gives a little and
     springs back a touch. Flattened, it widens slightly. */
  @keyframes press {
    0%,
    45.4% {
      transform: scale(1, 1);
      animation-timing-function: cubic-bezier(0.7, 0, 1, 0.6);
    }
    46% {
      transform: scale(1.04, 0.64);
      animation-timing-function: ease-out;
    }
    48%,
    56.4% {
      transform: scale(1, 0.68);
      animation-timing-function: cubic-bezier(0.7, 0, 1, 0.6);
    }
    57% {
      transform: scale(1.06, 0.33);
      animation-timing-function: ease-out;
    }
    59%,
    67.4% {
      transform: scale(1.02, 0.36);
      animation-timing-function: cubic-bezier(0.7, 0, 1, 0.6);
    }
    68% {
      transform: scale(1.12, 0.05);
      animation-timing-function: ease-out;
    }
    70%,
    78% {
      transform: scale(1.1, 0.06);
    }
    84%,
    100% {
      transform: scale(1, 1);
    }
  }

  /* Raised; then three times: wind up, strike, rebound. After the last blow the hammer
     rests on the flattened chart, then lifts. */
  @keyframes slam {
    0%,
    36% {
      transform: rotate(-66deg);
      animation-timing-function: ease-in-out;
    }
    41% {
      transform: rotate(-74deg);
      animation-timing-function: cubic-bezier(0.7, 0, 1, 0.6);
    }
    46% {
      transform: rotate(-21.8deg);
      animation-timing-function: cubic-bezier(0.1, 0.7, 0.4, 1);
    }
    52% {
      transform: rotate(-58deg);
      animation-timing-function: cubic-bezier(0.7, 0, 1, 0.6);
    }
    57% {
      transform: rotate(-12deg);
      animation-timing-function: cubic-bezier(0.1, 0.7, 0.4, 1);
    }
    63% {
      transform: rotate(-52deg);
      animation-timing-function: cubic-bezier(0.7, 0, 1, 0.6);
    }
    68% {
      transform: rotate(-2deg);
      animation-timing-function: ease-out;
    }
    69.5% {
      transform: rotate(-5deg);
      animation-timing-function: ease-in;
    }
    71%,
    77% {
      transform: rotate(-2deg);
      animation-timing-function: ease-in-out;
    }
    92%,
    100% {
      transform: rotate(-66deg);
    }
  }

  /* Each blow shakes the chart, harder each time. */
  @keyframes jolt {
    0%,
    45.9%,
    50%,
    56.9%,
    61%,
    67.9%,
    73%,
    100% {
      transform: translate(0, 0);
    }
    46.6% {
      transform: translate(1px, 3px);
    }
    47.6% {
      transform: translate(-1px, -1px);
    }
    57.6% {
      transform: translate(-2px, 5px);
    }
    58.6% {
      transform: translate(1px, -2px);
    }
    68.6% {
      transform: translate(2px, 7px);
    }
    69.8% {
      transform: translate(-2px, -3px);
    }
    71% {
      transform: translate(1px, 1px);
    }
  }

  @keyframes flash {
    0%,
    45.9%,
    50%,
    56.9%,
    61%,
    67.9%,
    73%,
    100% {
      opacity: 0;
      transform: scale(0.3, 0.6);
    }
    46.2% {
      opacity: 1;
      transform: scale(0.8, 1);
    }
    57.2% {
      opacity: 1;
      transform: scale(1, 1.1);
    }
    68.2% {
      opacity: 1;
      transform: scale(1.3, 1.3);
    }
  }

  /* Chips start where the face meets the chart (y = 163, 199, 230) and fly up and out. */
  @keyframes chip {
    0%,
    45.9% {
      opacity: 0;
      transform: translate(0, 163px);
    }
    46% {
      opacity: 1;
      transform: translate(0, 163px);
      animation-timing-function: cubic-bezier(0.1, 0.6, 0.4, 1);
    }
    53% {
      opacity: 0;
      transform: translate(var(--dx), calc(163px + var(--dy))) rotate(var(--turn));
    }
    56.9% {
      opacity: 0;
      transform: translate(0, 199px);
    }
    57% {
      opacity: 1;
      transform: translate(0, 199px);
      animation-timing-function: cubic-bezier(0.1, 0.6, 0.4, 1);
    }
    64% {
      opacity: 0;
      transform: translate(calc(var(--dx) * 1.2), calc(199px + var(--dy) * 1.2)) rotate(var(--turn));
    }
    67.9% {
      opacity: 0;
      transform: translate(0, 230px);
    }
    68% {
      opacity: 1;
      transform: translate(0, 230px);
      animation-timing-function: cubic-bezier(0.1, 0.6, 0.4, 1);
    }
    77%,
    100% {
      opacity: 0;
      transform: translate(calc(var(--dx) * 1.6), calc(230px + var(--dy) * 1.6)) rotate(var(--turn));
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .chart,
    .press,
    .bar,
    .hammer,
    .flash,
    .chip {
      animation: none;
    }

    .hammer {
      transform: rotate(-52deg);
    }
  }
</style>

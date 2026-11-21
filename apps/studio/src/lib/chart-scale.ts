import { untrack } from "svelte";
import { cubicInOut } from "svelte/easing";
import { prefersReducedMotion, Tween } from "svelte/motion";

type ScaleFrame = {
  step: number;
  gutter: number;
  ticks: { value: number; opacity: number }[];
};

function frame(step: number, gutter: number): ScaleFrame {
  const ticks = [0, 1, 2, 3, 4].map(i => ({ value: i * step, opacity: 1 }));
  return { step, gutter, ticks };
}

export class ChartScale {
  private measured = false;
  private motion = new Tween(frame(1, 0), {
    duration: 320,
    easing: cubicInOut,
    interpolate(from, to) {
      // Keep shared ticks visible and pick up interrupted fades at their current opacity.
      const weights = new Map(from.ticks.map(tick => [tick.value, { from: tick.opacity, to: 0 }]));
      for (const tick of to.ticks) {
        weights.set(tick.value, { from: weights.get(tick.value)?.from ?? 0, to: 1 });
      }
      return t => ({
        step: from.step * (to.step / from.step) ** t,
        gutter: from.gutter + (to.gutter - from.gutter) * t,
        ticks: Array.from(weights, ([value, weight]) => ({
          value,
          opacity: weight.from + (weight.to - weight.from) * t,
        })),
      });
    },
  });

  get current() { return this.motion.current; }

  update(step: number, gutter: number, hasMeasurements: boolean) {
    const animate = !prefersReducedMotion.current && hasMeasurements && this.measured;
    this.measured = hasMeasurements;
    // Only measurement and preference changes should retrigger the caller's effect.
    untrack(() => {
      const target = this.motion.target;
      if (target.step === step && target.gutter === gutter) {
        if (!animate && this.motion.current !== target) void this.motion.set(target, { duration: 0 });
        return;
      }
      void this.motion.set(frame(step, gutter), animate ? {} : { duration: 0 });
    });
  }
}

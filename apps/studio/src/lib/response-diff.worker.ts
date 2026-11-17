import { responseDiffPercent, type RunMessage } from "./compare-document.ts";
import type { Recorded } from "./recorded.ts";

self.onmessage = ({ data }: MessageEvent<{ recorded: Recorded; sample: RunMessage }>) => {
  self.postMessage(responseDiffPercent(data.recorded, data.sample));
};

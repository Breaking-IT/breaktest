// Lays out a body for reading away from the window (format-body.ts `layOutOffThread`): one job,
// one answer, the map back to the raw body as one buffer.
import { layOut, type LayoutJob } from "./format-body.ts";

self.onmessage = async ({ data }: MessageEvent<LayoutJob>) => {
  const answer = await layOut(data);
  (self as unknown as Worker).postMessage(answer, "pieces" in answer && answer.pieces ? [answer.pieces.buffer] : []);
};

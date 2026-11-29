import type { Sample } from "./backend.ts";
import { cutText } from "./response-view.ts";

/** Characters of a body the agent bridge is given. */
export const BRIDGE_BODY = 100_000;

/** A sample as the agent bridge gets it, on every change of the validation: response and
 * request text up to `BRIDGE_BODY` characters, and image and binary upload bytes left out
 * (their type and size stay). The sample itself when nothing has to go. */
export function bridgeSample(sample: Sample): Sample & { requestBodyBinaryOmitted?: true } {
  let shown: Sample & { requestBodyBinaryOmitted?: true } = sample;
  if (sample.responseImage?.base64) { const { mimeType, size } = sample.responseImage; shown = { ...shown, responseImage: { mimeType, size } }; }
  if ((sample.responseBody?.length ?? 0) > BRIDGE_BODY) shown = { ...shown, responseBody: cutText(sample.responseBody!, BRIDGE_BODY), responseBodyTruncated: true };
  if ((sample.requestBody?.length ?? 0) > BRIDGE_BODY) shown = { ...shown, requestBody: cutText(sample.requestBody!, BRIDGE_BODY), requestBodyTruncated: true };
  if (sample.requestBodyBase64 != null) { shown = { ...shown, requestBodyBinaryOmitted: true }; delete shown.requestBodyBase64; }
  return shown;
}

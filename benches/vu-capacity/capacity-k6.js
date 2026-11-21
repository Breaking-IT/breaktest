import http from 'k6/http';
import { sleep } from 'k6';
import { Counter, Trend } from 'k6/metrics';

const users = Number(__ENV.USERS);
const loaded = __ENV.PROFILE === 'loaded';
const branches = new Counter('finished_branches');
const starts = new Trend('sleep_start');
const ends = new Trend('sleep_end');
export const options = {
  insecureSkipTLSVerify: true,
  discardResponseBodies: true,
  scenarios: { capacity: { executor: 'per-vu-iterations', vus: users, iterations: 1, maxDuration: '2m' } },
  summaryTrendStats: ['min', 'max'],
};

export default async function () {
  if (!loaded) {
    starts.add(Date.now());
    sleep(3);
    ends.add(Date.now());
    return;
  }
  sleep((__VU - 1) * 0.005);
  let done = false;
  async function background() {
    while (!done) await new Promise(resolve => setTimeout(resolve, 250));
    branches.add(1);
  }
  const tasks = Array.from({ length: 5 }, background);
  try {
    const requests = Array.from({ length: 6 }, () =>
      http.asyncRequest('GET', __ENV.URL + '/hold', null, { timeout: '90s' }));
    const responses = await Promise.all(requests);
    if (responses.some(r => r.status !== 200)) throw Error('HTTP request failed');
  } finally {
    done = true;
    await Promise.all(tasks);
  }
}

export function handleSummary(data) {
  const m = data.metrics;
  return { [__ENV.RESULT]: JSON.stringify({
    iterations: m.iterations.values.count,
    valid: loaded ? m.http_reqs.values.count === 6 * users && m.http_req_failed.values.rate === 0 &&
      m.finished_branches.values.count === 5 * users :
      m.sleep_start.values.max < m.sleep_end.values.min,
  }) };
}

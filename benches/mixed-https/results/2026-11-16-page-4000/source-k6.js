import exec from 'k6/execution';
// Two page transactions, each with ten concurrent static assets.
import http from 'k6/http';
import encoding from 'k6/encoding';
import { check, sleep, group } from 'k6';
const base = __ENV.BASE_URL || 'https://127.0.0.1:18443';
const users = Number(__ENV.USERS || 4000);
const ramp = __ENV.RAMP || '5s';
const seconds = Number(__ENV.SECONDS || 45);
const rampSeconds = parseFloat(ramp);
export const options = {
  scenarios: {
    many: rampSeconds > 0
      ? {executor: 'ramping-vus', startVUs: 0, stages: [{duration: ramp, target: users}, {duration: `${seconds - rampSeconds}s`, target: users}], gracefulRampDown: '0s', gracefulStop: '7s'}
      : {executor: 'constant-vus', vus: users, duration: `${seconds}s`, gracefulStop: '7s'},
  },
  batch: 10, batchPerHost: 10,
  insecureSkipTLSVerify: true,
  discardResponseBodies: false,
  thresholds: {checks: ['rate==1'], http_req_failed: ['rate==0']},
  noConnectionReuse: false,
  noVUConnectionReuse: false,
};
const vars = {counter: 0, token: 'benchmark-token-0123456789'};
const active = () => Date.now() < exec.scenario.startTime + seconds * 1000;
const headers = {'User-Agent':'benchmark-client','Accept':'application/octet-stream','Accept-Encoding':'gzip'};
function transaction(offset) {
  if (!active()) return;
  group(`T${offset/3+1}`, () => {
  const counter = Number(vars.counter) + 1;
  const token = vars.token;
  const stamp = new Date().toISOString();
  const random = Math.floor(Math.random() * 1000000);
  vars.counter = String(counter);
  vars.stamp = stamp;
  vars.encoded = encoding.b64encode(token + '|' + counter + '|' + stamp + '|' + random);
  const response = http.get(`${base}/request/${offset}`, {tags: {name: `T${offset/3+1}-large`}, headers: {'User-Agent': 'benchmark-client', 'Accept': 'application/octet-stream', 'Accept-Encoding': 'gzip', 'X-Bench-Encoded': vars.encoded, 'X-Bench-User': String(__VU)}});
  const match = /token=(benchmark-token-[0-9]+)/.exec(response.body || '');
  vars.token = match ? match[1] : '';
  check(response, {'status 200': r => r.status === 200, 'payload end': r => (r.body || '').includes('END-OF-PAYLOAD'), 'token': () => vars.token === 'benchmark-token-0123456789'});
    sleep(0.25);
    http.get(`${base}/request/${offset+1}`, {headers, tags:{name:`T${offset/3+1}-small4k`}});
    sleep(0.25);
    http.get(`${base}/request/${offset+2}`, {headers, tags:{name:`T${offset/3+1}-small1k`}});
    http.batch(Array.from({length: 10}, (_, i) => ({method: 'GET',
      url: `https://127.0.0.1:${18444+i%4}/request/${6 + (offset/3)*10 + i}`,
      params: {headers, responseType: 'none', tags: {name: `T${offset/3+1}-asset${String(i+1).padStart(2,'0')}`}}
    })));
  });
}
export default function () {
  const began = Date.now();
  transaction(0);
  sleep(2.5);
  transaction(3);
  const remaining = 26000 - (Date.now() - began);
  if (remaining > 0) sleep(remaining / 1000);
}
export function handleSummary(data) { return {[__ENV.SUMMARY_FILE || 'k6-summary.json']: JSON.stringify(data, null, 2)}; }

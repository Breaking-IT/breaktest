import http from 'k6/http';
import { group, sleep } from 'k6';
const base = __ENV.BASE_URL || 'https://127.0.0.1:18443';
const cycleMs = Number(__ENV.CYCLE_MS || 40);
export const options = {
  scenarios: {one: {executor:'constant-vus',vus:1,duration:__ENV.DURATION || '30s',gracefulStop:'0s'}},
  insecureSkipTLSVerify: true,
  discardResponseBodies: true,
  noConnectionReuse: false,
  noVUConnectionReuse: false,
  thresholds: {http_req_failed:['rate==0']},
};
export default function () {
  const began=Date.now();
  for(let transaction=0;transaction<4;transaction++) {
    group(`Transaction ${transaction+1}`,()=>{
      for(let request=0;request<10;request++) {
        const index=transaction*10+request;
        http.get(`${base}/request/${index}`,{tags:{name:`Request ${index+1}`},headers:{'User-Agent':'benchmark-client','Accept':'application/octet-stream'}});
      }
    });
  }
  const remaining=cycleMs-(Date.now()-began);
  if(remaining>0)sleep(remaining/1000);
}
export function handleSummary(data) {return {[__ENV.SUMMARY_FILE || 'k6-summary.json']:JSON.stringify(data,null,2)};}

import { flow, defineProject } from "breaktest";
const TOKEN = "benchmark-token-0123456789";
const deadline = DEADLINE;
export const purchase = flow({name:"Mixed HTTPS", onError:"stop"}, async vu => {
    async function page(name: string, large: number, small: number, tiny: number, asset: number) {
        if (Date.now() >= deadline) vu.stop("user");
        await vu.transaction(name, async () => {
            vu.state.counter = Number(vu.state.counter || 0) + 1;
            vu.state.user = vu.state.user || String(vu.id);
            const token = vu.state.token || TOKEN;
            const encoded = btoa(`${token}|${vu.state.counter}|${new Date().toISOString()}|${Math.floor(Math.random()*1000000)}`);
            const response = await vu.get(`/request/${large}`, {
                name:`${name}-large`, headers:{"X-Bench-Encoded":encoded,"X-Bench-User":String(vu.state.user)},
                extract:{token:{regex:"token=(benchmark-token-[0-9]+)"}},
                check:[{status:200},{contains:"END-OF-PAYLOAD"},{equals:TOKEN,in:{variable:"token"}}],
            });
            vu.state.token = response.extracted.token;
            await vu.sleep("250ms");
            await vu.get(`/request/${small}`, {name:`${name}-small4k`});
            await vu.sleep("250ms");
            await vu.get(`/request/${tiny}`, {name:`${name}-small1k`});
            await vu.parallel(Array.from({length:10}, (_,i)=>()=>vu.get(`/request/${asset+i}`,{name:`${name}-asset${String(i+1).padStart(2,"0")}`})),{concurrency:10});
        });
    }
    await page("T1",0,1,2,6);
    await vu.sleep("2500ms");
    await page("T2",3,4,5,16);
});
export default defineProject({
    name:"Mixed gzip HTTPS TypeScript",
    profiles:{local:{http:{baseUrl:"https://127.0.0.1:18443",version:"2",maxConnectionsPerHost:10},headers:{"User-Agent":"benchmark-client","Accept":"application/octet-stream","Accept-Encoding":"gzip"},cookies:false}},
    tests:{many:{duration:"HARDSTOP",profile:"local",flows:[{flow:purchase,stages:[{users:USERS,ramp:"RAMP"}],pacing:"26s",newUserEachIteration:false}]}},
});

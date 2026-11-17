import {flow,defineProject} from 'breaktest';
export const main=flow({name:'Main'},async vu=>{const r=await vu.get('/data',{name:'GET',check:{status:200}});if(r.status!==200)throw new Error('x');});
export default defineProject({profiles:{local:{http:{baseUrl:'http://127.0.0.1:18080',version:'1.1'},cookies:false}},tests:{many:{duration:'120s',profile:'local',flows:[{flow:main,stages:[{users:200,ramp:'0s'}],loops:2500}]}}});

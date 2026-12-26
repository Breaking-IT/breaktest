import assert from "node:assert/strict";
import test from "node:test";
import { combineTags, tagChange, tagMetric } from "../../../crates/bt-report/assets/tag-explorer.mjs";

const data={
  keys:["device","service"],
  sets:[["mobile","api"],["mobile","store"],["desktop","store"],[null,"api"],["","api"]],
  buckets:[[0,0,10,1,5],[0,1,20,0,2],[0,2,50,5,8],[0,3,1,0,100],[0,4,3,1,6],[1,0,30,0,7]]
};
test("grouping and filtering pool counts, distinguish missing values and retain per-period trends",()=>{
  const all=combineTags(data,"device",new Map());
  assert.equal(all.size,4);
  assert.equal(tagMetric(all.get("mobile"),"avg"),5);
  assert.equal(tagMetric(all.get("mobile").timeline.get(0),"avg"),3);
  assert.equal(tagMetric(all.get("desktop"),"error"),10);
  assert.equal(tagMetric(all.get(null),"count"),1);
  assert.equal(tagMetric(all.get(""),"count"),3);
  const filtered=combineTags(data,"service",new Map([["device","mobile"]]));
  assert.equal(tagMetric(filtered.get("api"),"avg"),6.5);
  assert.equal(combineTags(data,"service",new Map([["missing","a"]])).size,0);
});
test("regression flags separate percentage points and relative duration",()=>{
  assert.equal(tagChange(100,109,"avg",10).regression,false);
  assert.equal(tagChange(100,110,"avg",10).regression,true);
  assert.deepEqual(tagChange(1,2,"error",1),{text:"+1 pp",regression:true});
  assert.equal(tagChange(1,2,"count",1).regression,false);
  assert.equal(tagChange(null,2,"avg",1).text,"—");
});

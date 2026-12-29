'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const load = require('../src/renderer/core/profileGroup.js');
const timeout = {ok:false,code:'BRIDGE_TIMEOUT'};
const card = p=>({ok:true,data:{row:p.row+1,profileName:p.identity.profileName,groups:[]}});
const batch = calls=>({ok:true,data:calls.map(c=>({id:c.id,result:card(c.payload)})).reverse()});
const noop = ()=>{};

function fixture(count){
  const done = [], failures = [], closed = new Set();
  const jobs = Array.from({length:count},(_,index)=>{
    const row=index+2;
    const payload={row,identity:{profileName:'Profile '+row}};
    return {payload,active:()=>!closed.has(row),
      complete:result=>done.push([row,result]),
      failed:result=>failures.push([row,result.code])};
  });
  return {jobs,done,failures,closed};
}

test('O1 splits a timed out batch and only retries missing cards, preserving identity',async()=>{
  const {jobs,done,failures}=fixture(12);
  const seen=[];
  let pending=0;
  async function send(calls){
    seen.push(calls.map(c=>c.payload.row));
    pending++;
    await Promise.resolve();
    assert.equal(pending--,1);
    if(seen.length===1)return timeout;
    if(seen.length===2)return {ok:true,data:batch(calls).data.slice(0,1)};
    return batch(calls);
  }
  await load(jobs,{batchApi:send,callApi:async(action,payload)=>{
    assert.equal(action,'o1.profileByRow');
    seen.push([payload.row]);
    return card(payload);
  }},noop,noop);
  assert.deepEqual(seen.slice(0,3),[[2,3,4,5],[2,3],[2]]);
  assert.equal(seen.flat().filter(r=>r===3).length,2);
  assert.equal(failures.length,0);
  assert.equal(done.length,12);
  for(const [row,result] of done)assert.deepEqual(result,card(jobs[row-2].payload));
  assert.equal(new Set(done.map(([r])=>r)).size,12);
});

test('O1 cancels remaining reads when a group is replaced or closed',async()=>{
  const {jobs,done,failures,closed}=fixture(16);
  let count=0;
  await load(jobs,{batchApi:async calls=>{
    count++;
    jobs.forEach(job=>closed.add(job.payload.row));
    return batch(calls);
  }},noop,noop);
  assert.equal(count,1);
  assert.deepEqual([done,failures],[[],[]]);
});

test('O1 stops on a prolonged outage without a per-row request storm',async()=>{
  const {jobs,done,failures}=fixture(32);
  let calls=0;
  const fail=async()=>{calls++;return timeout;};
  await load(jobs,{batchApi:fail,callApi:fail},noop,noop);
  assert.equal(calls,3);
  assert.equal(done.length,0);
  assert.equal(new Set(failures.map(([r])=>r)).size,32);
});

test('O1 skips duplicate result IDs and never retries a definitive identity error',async()=>{
  const {jobs,done,failures}=fixture(3);
  const conflict={ok:false,code:'IDENTITY_MISMATCH'};
  const singles=[];
  await load(jobs,{
    batchApi:async calls=>({ok:true,data:[{id:0,result:conflict},{id:1,result:card(calls[0].payload)},
      {id:1,result:card(calls[1].payload)},{id:2,result:card(calls[2].payload)}]}),
    callApi:async(_,p)=>{singles.push(p.row);return card(p);}
  },noop,noop);
  assert.deepEqual(singles,[3]);
  assert.deepEqual(done,[[2,conflict],[4,card(jobs[2].payload)],[3,card(jobs[1].payload)]]);
  assert.deepEqual(failures,[]);
});

(function(root, factory){
  const load = factory();
  if(typeof module === 'object' && module.exports) module.exports = load;
  else root.loadO1Group = load;
})(globalThis, function(){
  'use strict';
  const action = 'o1.profileByRow';
  const transient = new Set(['BRIDGE_TIMEOUT','BRIDGE_ERROR','LOCK_TIMEOUT','LOCK_BUSY','INCOMPLETE_BATCH']);
  const offline = new Set(['BRIDGE_RESET','BRIDGE_NOT_READY']);
  const missing = {ok:false, code:'INCOMPLETE_BATCH', error:'Google вернул неполный ответ'};
  const pause = ms => new Promise(resolve=>setTimeout(resolve,ms));

  async function read(api, jobs){
    try{
      if(jobs.length === 1){
        return [await api.callApi(action, jobs[0].payload, {cache:false})];
      }
      const calls = jobs.map(({payload},i)=>({id:String(i), action, payload}));
      const response = await api.batchApi(calls);
      if(!response?.ok || !Array.isArray(response.data)){
        // Older deployments can reject the batch itself but accept each read.
        const error = response?.ok === false && (transient.has(response.code) || offline.has(response.code))
          ? response : missing;
        return jobs.map(()=>error);
      }
      const results = new Map();
      for(const entry of response.data){
        if(entry?.id == null) continue;
        const id = String(entry.id);
        results.set(id, results.has(id) ? missing : entry.result);
      }
      return calls.map(call=>results.get(call.id));
    }catch(_){
      return jobs.map(()=>({ok:false,code:'BRIDGE_ERROR',error:'Не удалось получить ответ Google'}));
    }
  }

  // One request at a time. Google can still be processing a timed-out batch.
  // Never resend an acknowledged card or lose its identity after a row move.
  return async function load(jobs, api, repaint, wait = pause){
    const queue = jobs.map(job=>({job,attempt:0})).reverse();
    let width = 4;
    let stalls = 0;
    while(queue.length){
      const chunk = [];
      while(queue.length && chunk.length < width && (!chunk.length || queue[queue.length-1].attempt === chunk[0].attempt)){
        const item = queue.pop();
        if(item.job.active()) chunk.push(item);
      }
      if(!chunk.length) break;
      const replies = await read(api, chunk.map(item=>item.job));
      const retry = [];
      let disconnected;
      let stalled = 0;
      let lastFailure;
      for(const [index, item] of chunk.entries()){
        const {job,attempt} = item;
        if(!job.active()) continue;
        let result = replies[index];
        const card = result?.data || result;
        if(result?.ok !== false && (!card?.row || !card.profileName || !Array.isArray(card.groups))) result = missing;
        if(result.ok === false && transient.has(result.code)){
          stalled++;
          lastFailure = result;
        }
        if(result.ok !== false || (!transient.has(result.code) && !offline.has(result.code))){
          job.complete(result);
        }else if(offline.has(result.code)){
          disconnected = result;
          job.failed(result);
        }else if(attempt < 2){
          retry.push({job,attempt:attempt+1});
        }else{
          job.failed(result);
        }
      }
      repaint();
      stalls = stalled === chunk.length ? stalls + 1 : 0;
      if(disconnected || stalls >= 3){
        for(const {job} of [...retry,...queue]) if(job.active()) job.failed(disconnected || lastFailure);
        repaint();
        break;
      }
      if(retry.length){
        queue.push(...retry.reverse());
        width = Math.max(1,Math.floor(chunk.length/2));
        await wait(600 * retry[0].attempt);
      }else if(width < 4){
        width++;
      }
    }
  };
});

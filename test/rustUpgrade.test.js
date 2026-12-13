'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const crypto = require('node:crypto');
const test = require('node:test');
const vm = require('node:vm');
const {preservePreV3} = require('../src/main/upgrade');
const {DurableWriteQueue,readWalSnapshot,writeWalSnapshot} = require('../src/main/durableWriteQueue');
const core = require('../src/main/rustCore');
const {formatExpense} = require('../src/renderer/core/expense');
const version = require('../package.json').version;
const endpoint = 'https://example.test/exec';
const identity = {profileName:'Профиль',accountName:'06'};
const packet = {row:7,identity,updates:{X:'0,14',W:'13.12.26'}};
function temporary(t){
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),'sproutg-3-test-'));
  t.after(()=>fs.rmSync(dir,{recursive:true,force:true}));
  return dir;
}
function legacySnapshot(items=[],completedIds=[]){
  const data = {schemaVersion:1,revision:13,writtenAt:1670000000000,completedIds,items};
  return {...data,checksum:crypto.createHash('sha256').update(JSON.stringify(data)).digest('hex')};
}
function openQueue(t,dir,callApi){
  const store = new Map();
  const controller = new DurableWriteQueue({
    store,walPath:path.join(dir,'sproutg-pending-writes.wal.json'),
    getEndpointKey:()=>endpoint,commitStore:patch=>{
      for(const [key,value] of Object.entries(patch)) store.set(key,structuredClone(value));
    },
    bridgeManager:{getState:()=>({ready:true,bridgeVersion:'2.4.3'}),callApi}
  });
  t.after(()=>clearTimeout(controller.timer));
  return controller;
}
async function flush(queue){
  clearTimeout(queue.timer);
  queue.timer=null;
  await queue.flush();
  clearTimeout(queue.timer);
}

test('first packaged launch preserves v2 settings, points, drafts and WAL exactly once',t=>{
  const dir=temporary(t);
  const oldStore = JSON.stringify({settings:{theme:'dark-classic'},points:{days:{sample:{total:42}}}});
  fs.writeFileSync(path.join(dir,'sproutg-desktop.json'),oldStore);
  const storage = path.join(dir,'Local Storage','leveldb');
  fs.mkdirSync(storage,{recursive:true});
  fs.writeFileSync(path.join(storage,'000001.log'),'sample draft');
  const wal=path.join(dir,'sproutg-pending-writes.wal.json');
  fs.writeFileSync(wal,JSON.stringify(legacySnapshot()));
  const backup=preservePreV3(dir,version);
  assert.equal(fs.readFileSync(path.join(backup,'sproutg-desktop.json'),'utf8'),oldStore);
  assert.equal(fs.readFileSync(path.join(backup,'Default Local Storage','leveldb','000001.log'),'utf8'),'sample draft');
  assert.equal(readWalSnapshot(path.join(backup,path.basename(wal))).snapshot.revision,13);
  assert.equal(JSON.parse(fs.readFileSync(path.join(backup,'rollback.json'))).verification.verified,true);
  assert.equal(preservePreV3(dir,version),null);
  assert.equal(fs.readdirSync(path.join(dir,'rollback-backups')).length,1);
});

test('native WAL remains readable by 2.4.3 and retains a valid backup when the primary is corrupt',t=>{
  const file=path.join(temporary(t),'журнал.json');
  const old=legacySnapshot([{payload:packet}]);
  fs.writeFileSync(file,JSON.stringify(old));
  writeWalSnapshot(file,{...old,revision:14});
  const {checksum,...payload}=JSON.parse(fs.readFileSync(file,'utf8'));
  assert.equal(checksum,crypto.createHash('sha256').update(JSON.stringify(payload)).digest('hex'));
  assert.deepEqual(JSON.parse(fs.readFileSync(file+'.bak')),old);
  fs.writeFileSync(file,'{"truncated":');
  writeWalSnapshot(file,{...old,revision:15});
  assert.deepEqual(JSON.parse(fs.readFileSync(file+'.bak')),old);
  assert.throws(()=>core.commit(file,'{}','bad checksum'));
  assert.equal(readWalSnapshot(file).snapshot.revision,15);
});

test('crash before attempts changed still probes the v2 writer, preserves cell spelling and advances sequence',async t=>{
  const dir=temporary(t);
  const seq=Date.now()+86400000;
  const item={id:'write-1-11',seq:11,writerId:'old-writer',action:'mcc.updateCells',
    payload:packet,endpointKey:endpoint,attempts:0};
  const wal=path.join(dir,'sproutg-pending-writes.wal.json');
  fs.writeFileSync(wal,JSON.stringify(legacySnapshot([item],['write-99-'+seq])));
  const calls=[];
  const queue=openQueue(t,dir,async(action,payload)=>{
    calls.push(action);
    assert.equal(payload.writer,'old-writer');
    assert.equal(payload.items[0].updates.X,'0,14');
    return {ok:true,data:{complete:true,results:[{ok:true,writeId:item.id,applied:{X:'0.14',W:'2026-12-13'}}]}};
  });
  await flush(queue);
  assert.deepEqual(calls,['sheets.writeStatus']);
  assert.ok(queue.seq>=seq);
  assert.equal(queue.pending.size,0);
  assert.deepEqual(queue.store.get('pendingWrites'),[]);
  assert.deepEqual(queue.store.get('pendingWritesBackup'),[]);
  assert.equal(queue.store.get('pendingWritesSnapshot').revision,readWalSnapshot(wal).snapshot.revision);
});

test('conflicting amount, overlapping fields and wrong write ID never mark a receipt as applied',()=>{
  const item={action:'mcc.updateCells',payload:packet,id:'write-2-2'};
  const verdict=r=>core.run('receipt',{item,sent:packet.updates,result:{ok:true,writeId:item.id,...r}});
  const applied={X:'0.14',W:'2026-12-13'};
  assert.equal(verdict({applied}),'accepted');
  assert.equal(verdict({applied:{...applied,X:'0.15'}}),'conflict');
  assert.equal(verdict({applied,supersededColumns:['X']}),'conflict');
  assert.equal(verdict({applied,writeId:'other'}),'unknown');
  assert.equal(verdict({applied,requestedRow:9}),'conflict');
  assert.equal(verdict({applied:{W:applied.W}}),'unknown');
  assert.equal(verdict({applied:{W:applied.W},supersededColumns:['X']}),'accepted');
});

test('server target mismatch stays blocked over a restart without retrying',async t=>{
  const dir=temporary(t);
  let count=0;
  const transport=async()=>{count++;return {ok:true,data:{results:[{ok:false,code:'WRITE_TARGET_UNCERTAIN',error:'Check target'}]}};};
  const q=openQueue(t,dir,transport);
  const pending=q.enqueue('mcc.updateCells',packet);
  await flush(q);
  assert.equal((await pending).blocked,true);
  const restored=openQueue(t,dir,transport);
  await flush(restored);
  assert.equal(restored.getState().blocked,1);
  assert.equal(restored.getState().lastErrorCode,'WRITE_TARGET_UNCERTAIN');
  assert.equal(count,1);
});

test('Rust normalization matches renderer expenses across comma, currency and precision cases',()=>{
  assert.equal(core.version,version);
  for(const a of ['','-','+','000','-05','12','-0','1000000000000000000']){
    for(const b of ['',',1','.030',',1400',',333','not a number']){
      for(const c of ['','$',' €']){
        const raw=a+b+c;
        assert.equal(core.run('expense',raw),formatExpense(raw),raw);
      }
    }
  }
});

test('score updates touch a single day and 20-minute interval and use historical rules',()=>{
  const payload={page:'MCC',group:'Аккаунт MCC',value:'+',row:4};
  const save=(day,previous)=>core.run('score',{day,payload,slot:18,previous});
  assert.equal(save('2026-05-31','').daily.total,100);
  const today=save('2026-12-13','');
  assert.equal(today.daily.total,80);
  assert.equal(today.work.slots['18'].total,1);
  assert.equal(save('2026-12-13','+').daily,undefined);
  payload.value='Вышел';
  assert.equal(save('2026-12-13','+').daily.total,50);
});

test('updater only installs after the renderer, direct writes, queue and window state have drained',async()=>{
  const src=fs.readFileSync(path.resolve(__dirname,'../src/main.js'),'utf8');
  const fn=src.slice(src.indexOf('async function installDownloadedUpdate('),src.indexOf('function parseVersionParts('));
  for (const fault of ['draft','pending','disk','bounds','installer',null]) {
    const calls=[];
    const ctx=vm.createContext({
      app:{isPackaged:true},updateState:{downloaded:true},installBarrierToken:'',installBarrierWatchdog:null,
      setUpdateState:state=>state,clearTimeout(){},setTimeout(){},
      beginWriteBarrier:async()=>{calls.push('prepare');return {ok:fault!=='draft',barrierToken:'test'};},
      releaseWriteBarrier:()=>calls.push('release'),
      cancelInstallExitBarrier:()=>calls.push('cancel'),
      writeQueueController:{drain:async()=>{
        calls.push('drain');
        if(fault==='disk') throw Error('disk');
        return fault==='pending'?1:0;
      }},
      flushGoogleSession:async()=>calls.push('session'),
      saveMainWindowBounds:async()=>{calls.push('bounds');if(fault==='bounds') throw Error('bounds');},
      autoUpdater:{quitAndInstall:()=>{calls.push('install');if(fault==='installer') throw Error('installer');}}
    });
    vm.runInContext(fn,ctx);
    const result=await ctx.installDownloadedUpdate();
    if(fault)assert.equal(result.status,'error',fault);
    if(fault==='draft')assert.deepEqual(calls,['prepare']);
    if(['pending','disk'].includes(fault))assert.deepEqual(calls,['prepare','drain','release']);
    if(fault==='bounds')assert.deepEqual(calls,['prepare','drain','session','bounds','cancel']);
    if(fault==='installer')assert.equal(calls.at(-1),'cancel');
    if(!fault)assert.deepEqual(calls,['prepare','drain','session','bounds','install']);
  }
});

test('a clock rollback and a switch between deployments cannot merge edits from different books',()=>{
  const old={id:'a',kind:'cells',action:'mcc.updateCells',payload:packet,seq:1,endpointKey:'one'};
  const item={...old,id:'b',seq:2,endpointKey:'two'};
  const result=core.run('enqueue',{item,items:[old]});
  assert.deepEqual(result.changes,[]);
  assert.deepEqual(core.run('plan',{items:[old,item],endpoint:'two'}).ready,['b']);
});

test('non-finite amounts cannot become a cell deletion while crossing the native boundary',async t=>{
  const q=openQueue(t,temporary(t),()=>{throw Error('must never send');});
  for(const amount of [NaN,Infinity,-Infinity]){
    const reply=await q.enqueue('mcc.updateCells',{...packet,updates:{X:amount}});
    assert.equal(reply.code,'BAD_WRITE');
  }
  assert.equal(q.pending.size,0);
});

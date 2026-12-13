'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {READ_ACTIONS, LEGACY_TO_ACTION} = require('../src/shared/actions');
const {registerApiIpc} = require('../src/main/apiIpc');

const read = file => fs.readFileSync(path.join(__dirname,'..','src','renderer',file),'utf8');
const app = read('app.js');
const api = read('core/api.js');

function section(from,to,source=app) {
  const start = source.indexOf(from), end = source.indexOf(to,start+1);
  assert.ok(start>=0 && end>start, from);
  return source.slice(start,end);
}

test('Only O1 retains filters, while MCC search, overview and tabs remain',()=>{
  const html = read('app.html');
  assert.equal((html.match(/<h3>Фильтры<\/h3>/g) || []).length,1);
  for (const id of ['fltDate','workList','mccOverviewList','mccProfileInput','mccProfileTabsSelect']) {
    assert.ok(html.includes('id="'+id+'"'));
  }
  assert.doesNotMatch([html,read('app.css'),app,api].join('\n'),
    /mcc\.(?:lists|workList|stageList)|mcc(?:Filter|StageFilter|WorkFilter)|refreshMccFilters/i);
  for (const action of ['mcc.lists','mcc.stageList','mcc.workList']) assert.equal(READ_ACTIONS.has(action),false);
  assert.equal(LEGACY_TO_ACTION.getMccProfilesOverview.action,'mcc.overview');
  assert.equal(LEGACY_TO_ACTION.getMccProfile.action,'mcc.profile');
});

test('Collapsed or already loaded MCC overview does no work until explicitly refreshed',()=>{
  let collapsed=true, reads=0, renders=0;
  const runner = {
    withSuccessHandler(cb){this.success=cb;return this;},
    withFailureHandler(){return this;},
    getMccProfilesOverview(){reads++;}
  };
  const ctx=vm.createContext({
    activePage:'MCC', mccOverviewState:{loaded:false,loading:false}, toast(){},
    document:{getElementById:()=>({classList:{contains:()=>collapsed}})},
    google:{script:{run:runner}},renderMccOverviewList(){renders++;}
  });
  vm.runInContext(section('  function loadMccOverview(', '  function renderMccOverviewList('),ctx);
  const silent=()=>ctx.loadMccOverview({silent:true});
  silent();
  assert.equal(reads,0);
  collapsed=false;
  silent();
  silent();
  assert.equal(reads,1);
  runner.success({ok:true,items:[]});
  silent();
  assert.equal(reads,1);
  assert.equal(renders,1);
  ctx.loadMccOverview();
  assert.equal(reads,2);
});

test('Clearing the O1 filter discards a late result or error without changing the new list',()=>{
  const pending=[], errors=[];
  const runner={
    withSuccessHandler(success){pending.push({success});return this;},
    withFailureHandler(failure){pending.at(-1).failure=failure;return this;},
    listProfilesByGroupDate(){}
  };
  const ctx=vm.createContext({
    sproutgReq:{},google:{script:{run:runner}},document:{getElementById:()=>({})},
    activeFilterState:null,cachedList:[],cachedFilterLabel:'',
    toast(){},renderFilterList(){},updateHeaderNav(){},updateO1TabsColors(){},
    toRuDate:d=>d,apiPayload:r=>r,setError:e=>errors.push(e)
  });
  vm.runInContext(section('  function nextReqToken(', '  function scheduleFiltersRefresh(')+
    section('  function clearFilter(', '  function getActiveFilterList('),ctx);
  const search=day=>ctx.fetchFilter({group:'Ads Видео',from:day,to:day});
  search('2026-12-11');
  ctx.clearFilter();
  pending[0].success({ok:true,items:[{row:11}]});
  assert.equal(ctx.cachedList.length,0);
  assert.equal(ctx.activeFilterState,null);
  search('2026-12-12');
  ctx.clearFilter();
  pending[1].failure('late error');
  assert.deepEqual(errors,[]);
  search('2026-12-13');
  pending[2].success({ok:true,items:[{row:13}]});
  assert.equal(ctx.cachedList[0].row,13);
});

test('Proxy data follows the original profile and the latest request, even on reused row numbers',()=>{
  const callbacks=[], accepted=[];
  const runner={
    withSuccessHandler(cb){callbacks.push(cb);return this;},
    withFailureHandler(){return this;},updateMccProxyFromValue(){},updateProxyFromValue(){}
  };
  const ctx=vm.createContext({
    current:{row:7,profileName:'A'},mccProfile:{profileRow:{row:10}},sproutgReq:{},
    google:{script:{run:runner}},mccWriteIdentity_:()=>({}),refreshColors(){},
    applyO1ProxyFields:values=>accepted.push(values.G),applyMccProxyFields:values=>accepted.push(values.AH)
  });
  vm.runInContext(section('  function nextReqToken(', '  function scheduleFiltersRefresh(')+
    section('  function updateProxyFieldsFromServer(', '  function applyO1ProxyFields('),ctx);
  ctx.updateProxyFieldsFromServer('MCC',ctx.mccProfile.profileRow,'first');
  ctx.mccProfile.profileRow={row:10};
  callbacks[0]({ok:true,values:{AH:'wrong profile'}});
  ctx.updateProxyFieldsFromServer('O1',ctx.current,'one');
  ctx.updateProxyFieldsFromServer('O1',ctx.current,'two');
  callbacks[2]({ok:true,values:{G:'latest'}});
  callbacks[1]({ok:true,values:{G:'stale'}});
  ctx.updateProxyFieldsFromServer('MCC',ctx.mccProfile.profileRow,'second');
  callbacks[3]({ok:true,values:{AH:'current profile'}});
  assert.deepEqual(accepted,['latest','current profile']);
});

test('No profile reveal during refresh, session restore or reduced motion',()=>{
  let reduce=false;
  const frames=[];
  const shell={animate:(keyframes,options)=>frames.push([keyframes,options])};
  const ctx=vm.createContext({window:{matchMedia:()=>({matches:reduce})},workSessionPending:null});
  vm.runInContext(section('  function reducedMotion_(', '  function localDateKey('),ctx);
  ctx.runProfileReveal(shell,{});
  ctx.runProfileReveal(shell,{preserveScrollSnapshot:{scrollTop:0}});
  ctx.workSessionPending={};
  ctx.runProfileReveal(shell,{});
  ctx.workSessionPending=null;
  reduce=true;
  ctx.runProfileReveal(shell,{});
  assert.equal(frames.length,1);
  assert.ok(frames[0][1].duration<=200);
  assert.equal(ctx.scrollBehavior_(),'instant');
});

test('IPC preserves bounded text suggestions for both O1 and MCC',async()=>{
  const handlers=new Map();
  registerApiIpc({handle:(key,handler)=>handlers.set(key,handler)},{
    callApi:async()=>({ok:false,code:'ACTION_FAILED',error:'missing',
      suggestions:['one',{},'two',...Array(30).fill('three')]})
  },null);
  for(const [route,action] of [['legacy-call','o1.profileByName'],['api-call','mcc.profile']]){
    const reply=await handlers.get('sproutg:'+route)(null,action,{});
    assert.equal(reply.ok,false);
    assert.equal(reply.suggestions.length,20);
    assert.deepEqual(reply.suggestions.slice(0,2),['one','two']);
  }
});

test('Verification pool cache tracks MCC, Pass and O1 revisions independently of ordinary MCC reads',()=>{
  const ctx=vm.createContext({cacheGeneration:0,domainGenerations:new Map()});
  vm.runInContext(section('  function readDomain(', '  function invalidateDomains(',api),ctx);
  const generation=()=>ctx.readGeneration('mcc.verificationPools');
  const profile=ctx.readGeneration('mcc.profile');
  for(const domain of ['pass','o1','mcc']){
    const before=generation();
    ctx.domainGenerations.set(domain,1);
    assert.notEqual(generation(),before);
    if(domain!=='mcc') assert.equal(ctx.readGeneration('mcc.profile'),profile);
  }
});

'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

test('concurrent MCC searches share only the current read and receive separate editable results', async () => {
  const pending = [];
  const noop = () => {};
  const window = {
    addEventListener:noop, dispatchEvent:noop,
    SproutgDurableFailureTargets:{ entries:noop, normalizeRecords:items=>items },
    sproutg:{
      onNotice:noop, onBridgeState:noop, onApplySettings:noop, getBridgeState:async()=>null,
      apiCall:(action,payload)=>new Promise(resolve=>pending.push({action,payload,resolve}))
    }
  };
  const ctx = vm.createContext({ window, structuredClone, clearTimeout, CustomEvent:class {},
    localStorage:{ getItem:()=>null }, document:{ getElementById:()=>null,
      documentElement:{ classList:{ toggle:noop, remove:noop } } } });
  vm.runInContext(fs.readFileSync(path.join(__dirname, '../src/renderer/core/api.js'), 'utf8'), ctx);
  const search = name=>new Promise(resolve=>window.google.script.run.withSuccessHandler(resolve).getMccProfile(name));
  const ok = value=>({ ok:true, data:{ rows:[{value}] }, version:'1' });
  const first = search('A'), second = search('A'), other = search('B');
  assert.deepEqual(pending.map(x=>[x.action,x.payload.profileName]), [['mcc.profile','A'],['mcc.profile','B']]);
  window.sproutgApi.invalidate('mcc');
  const afterEdit = search('A');
  assert.equal(pending.length, 3);
  pending[0].resolve(ok('before'));
  pending[1].resolve(ok('other'));
  const [a,b] = await Promise.all([first,second,other]);
  a.rows[0].value = 'changed in tab';
  assert.equal(b.rows[0].value, 'before');
  const follower = search('A');
  assert.equal(pending.length, 3);
  pending[2].resolve(ok('after'));
  assert.equal((await afterEdit).rows[0].value, 'after');
  assert.equal((await follower).rows[0].value, 'after');
  const refresh = search('A');
  assert.equal(pending.length, 4);
  pending[3].resolve({ok:false, code:'BRIDGE_TIMEOUT'});
  assert.equal((await refresh).code, 'BRIDGE_TIMEOUT');
});

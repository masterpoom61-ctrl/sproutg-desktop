'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const source=fs.readFileSync(require.resolve('../src/renderer/core/history.js'),'utf8');

function fixture(){
  const storage=new Map();
  const window={addEventListener(){}};
  const document={getElementById:()=>({addEventListener(){}})};
  const localStorage={getItem:k=>storage.get(k)??null,setItem:(k,v)=>storage.set(k,v)};
  vm.runInNewContext(source,{window,document,localStorage});
  return {history:window.SproutHistory,storage};
}
test('history colours only recognised country suffixes',()=>{
  const {history}=fixture();
  for(const code of ['BG','BY','KG','SP','HR','ME','HU','CZ','TH','RS','PL']){
    const [name,suffix,paint]=history.nameParts('rrc123 MCC '+code);
    assert.equal(name,'rrc123 MCC ');
    assert.equal(suffix,code);
    assert.match(paint,/^linear-gradient/);
  }
  assert.notEqual(history.nameParts('a BG')[2],history.nameParts('a BY')[2]);
  assert.equal(history.nameParts('MCC ZZ').length,1);
  assert.equal(history.nameParts('ABY').length,1);
});
test('O1 history isolates deployments, deduplicates visits and keeps only ordered navigation data',()=>{
  const {history,storage}=fixture();
  const page=history.create('first',{});
  const rows=[{row:7,profileName:'A BY',groups:['private']},{row:3,profileName:'B BG'}];
  for(const item of [...rows,rows[0]]) page.visit(item);
  page.group(rows,{label:'Filter'});
  page.group(rows,{label:'Filter'});
  page.group([...rows].reverse(),{label:'Filter'});
  const data=JSON.parse([...storage.values()][0]);
  assert.deepEqual(data.profiles.map(x=>x.row),[7,3]);
  assert.deepEqual(data.groups.map(g=>g.items.map(x=>x.row)),[[3,7],[7,3]]);
  assert.ok(!JSON.stringify(data).includes('private'));
  assert.ok(history.create('first',{}).has('A BY'));
  assert.ok(!history.create('second',{}).has('A BY'));
});

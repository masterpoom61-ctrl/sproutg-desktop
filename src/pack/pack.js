'use strict';
const api = window.sproutgPack;
const $ = id => document.getElementById(id);
const stage = $('stage');
const next = $('next');
const notice = $('message');
const fields = ['F','R','S'];
const checks = new Map();
const edits = new WeakMap();

const jobs = new Set();
const stub = () => ({
  id:crypto.randomUUID(), step:1, geo:Array(8).fill(''), repeat:4, slot:0,
  rows:[], filter:'', stats:[], creating:false
});
let pack, scope, bridge, reading=false, ready=false, frozen=false;
let editing=false, selectedGeo='', direct=null;
const activeRows=()=>direct?.rows || pack.rows;
let cacheTail = Promise.resolve();
let diskError = '';
let refreshTimer, checkCount=0;
const checkQueue = [];

function node(tag, name='', text=''){
  const output=document.createElement(tag);
  output.className=name;
  output.textContent=text;
  return output;
}
function button(label, title, action, name=''){
  const b=node('button',name,label);
  b.title=title;
  b.setAttribute('aria-label',title);
  b.onclick=()=>run(action);
  return b;
}
function message(text='', error=false){
  notice.textContent=text;
  notice.dataset.error=String(error);
}
function report(error){
  message(String(error?.message || error),true);
}
function run(action){
  const job=Promise.resolve().then(action);
  jobs.add(job);
  job.catch(report).finally(()=>jobs.delete(job));
  return job;
}
function save(){
  const snapshot=structuredClone(pack);
  cacheTail=cacheTail.catch(()=>{}).then(async()=>{
    const result=await api.cache({action:'put',pack:snapshot},scope);
    if(result!==true) throw Error(result?.error || 'Заготовка не сохранена на диске');
    diskError='';
  });
  cacheTail.catch(e=>{diskError=String(e);report(e);});
  return cacheTail;
}
async function request(action,data={}){
  const response=await api.api(action,data,scope);
  if(!response?.ok) throw Error(response?.error || 'Нет ответа Google');
  return response.data;
}
function current(row){return row && activeRows().includes(row);}
function complete(row){return fields.every(col=>row[col]?.trim());}
function queueBusy(){return bridge?.writeQueue?.pending>0;}
function pending(){return pack.creating || activeRows().some(row=>row.marking || row.waiting);}
function valid(){return pack.geo.every(g=>/^[A-Z]{2}$/.test(g)) && Number.isInteger(pack.repeat) && pack.repeat>0 && pack.repeat<=100;}
function progress(){
  $('direct').hidden=!!direct;
  $('direct').disabled=frozen || reading || pack.creating || pending();
  $('steps').hidden=!!direct;
  if(direct){
    const count=direct.rows.length;
    const bar=document.querySelector('progress');
    bar.max=count || 1;
    bar.value=count;
    $('summary').textContent=count+' без даты';
    next.textContent='К заготовке';
    next.disabled=frozen || reading || pending();
    $('refresh').disabled=reading;
    return;
  }
  const count=pack.rows.length;
  const design=pack.step===1;
  const done=design ? pack.geo.filter(Boolean).length :
    pack.rows.filter(r=>pack.step===2 ? complete(r) : r.D).length;
  $('summary').textContent=design ? pack.geo.length+' × '+pack.repeat+' = '+(pack.geo.length*pack.repeat) :
    done+' / '+count;
  const bar=document.querySelector('progress');
  bar.max=design ? pack.geo.length : count;
  bar.value=done;
  document.querySelectorAll('[data-step]').forEach((b,i)=>{
    b.disabled=i>0 && !count;
    b.setAttribute('aria-selected',String(i+1===pack.step));
  });
  next.textContent=design ? (count?'К данным':pack.creating?'Проверить создание':'Создать заготовку') :
    pack.step===2 ? 'К Octo' : 'Новая заготовка';
  next.disabled=frozen || (design && !count && (!valid() || !ready || reading || pack.creating && queueBusy())) ||
    (pack.step===3 && (done!==count || pending() || queueBusy()));
  $('refresh').disabled=reading;
  document.querySelectorAll('[data-counter]').forEach(b=>{
    const rows=pack.rows.filter(r=>r.geo===b.dataset.counter);
    const count=rows.filter(complete).length;
    b.dataset.fill=count===0?'empty':count===rows.length?'done':'partial';
    b.replaceChildren(tag(b.dataset.counter),node('span','',count+' / '+rows.length));
  });
}
function render(){
  const y=stage.scrollTop;
  stage.replaceChildren();
  $('steps').style.display=direct?'none':'';
  stage.classList.toggle('editing',editing);
  if(direct)octo();
  else if(pack.step===1)builder();
  else if(pack.step===2) details();
  else octo();
  progress();
  stage.scrollTop=y;
}
function change(fn){
  fn();
  render();
  return save();
}
function repeatLast(){
  pack={...stub(),geo:[...pack.geo],repeat:pack.repeat,stats:pack.stats,styles:{...pack.styles}};
  checks.clear();
  ready=true;
  render();
  return save();
}
function choose(geo){
  if(pack.creating || pack.rows.length)return;
  if(!pack.stats.some(item=>item.geo===geo) && !pack.styles[geo]){
    selectedGeo=geo;
    render();
    $('newColor')?.focus();
    return;
  }
  if(pack.geo.filter((g,i)=>i!==pack.slot && g===geo).length>=2){
    message('В паке уже есть два '+geo,true);
    return;
  }
  message();
  return change(()=>{
    pack.geo[pack.slot]=geo;
    const vacant=pack.geo.indexOf('');
    pack.slot=vacant<0 ? (pack.slot+1)%pack.geo.length : vacant;
  });
}
function tag(geo){
  const span=node('span','tag',geo || '＋');
  if(geo){
    const info=pack.stats.find(item=>item.geo===geo);
    const color=info?.color || pack.styles[geo];
    if(/^#[0-9a-f]{6}$/i.test(color)){
      const [r,g,b]=color.slice(1).match(/../g).map(x=>parseInt(x,16));
      span.style.background=color;
      span.style.color=info?.font || (r*299+g*587+b*114>146000?'#172033':'#fff');
    }
  }
  return span;
}
function pct(n,total){return total ? Math.round(n*100/total)+'%' : '—';}
function rate(value,base,positive){
  const cell=node('span','rate',pct(value,base));
  if(base){
    const ratio=Math.max(0,Math.min(1,value/base));
    const hue=Math.round((positive?ratio:1-ratio)*135);
    cell.style.setProperty('--tone','hsl('+hue+' 78% 47%)');
  }
  return cell;
}
function builder(){
  const locked=pack.creating || pack.rows.length>0;
  const controls=node('div','controls');
  const sizes=node('div','line');
  for(const size of [6,8,10]){
    const b=button(size,'Позиции · '+size,()=>change(()=>{
      pack.geo=Array.from({length:size},(_,i)=>pack.geo[i]||'');
      pack.slot=Math.min(pack.slot,size-1);
    }));
    b.classList.toggle('chosen',pack.geo.length===size);
    b.disabled=locked;
    sizes.append(b);
  }
  const times=node('label','line','Паков');
  const input=node('input');
  Object.assign(input,{type:'number',min:1,max:100,value:pack.repeat,disabled:locked,id:'repeat'});
  input.oninput=()=>{
    pack.repeat=Number(input.value);
    controls.lastChild.textContent=pack.geo.length*pack.repeat+' строк';
    progress();
    save();
  };
  times.append(input);
  controls.append(sizes,times,node('span','muted',pack.geo.length*pack.repeat+' строк'));
  if(pack.rows.length && !pending())controls.append(button('Повторить пак','Новая заготовка по этому шаблону',repeatLast));
  stage.append(controls);
  const grid=node('div','builder'), slots=node('div','slots'), right=node('div');
  grid.append(slots,right);
  pack.geo.forEach((g,i)=>{
    const line=node('div','slot'+(i===pack.slot && !locked?' current':''));
    const place=button('','Позиция '+(i+1),()=>change(()=>{pack.slot=i;}),'place');
    place.append(node('small','',i+1),tag(g));
    place.disabled=locked;
    line.append(place);
    for(const [text,delta] of [['↑',-1],['↓',1],['×',0]]){
      const b=button(text,delta===0?'Убрать':delta>0?'Ниже':'Выше',()=>change(()=>{
        if(delta) [pack.geo[i+delta],pack.geo[i]]=[g,pack.geo[i+delta]];
        else pack.geo[i]='';
        pack.slot=i+delta;
      }),'tiny');
      b.disabled=locked || !g || i+delta<0 || i+delta>=pack.geo.length;
      line.append(b);
    }
    slots.append(line);
  });
  const search=node('input','search');
  Object.assign(search,{placeholder:'Поиск или новый GEO · Enter',maxLength:2,disabled:locked,id:'geo'});
  const catalog=node('div','catalog');
  const paint=node('div','paint');
  function configure(geo){
    if(locked)return;
    const value=node('input');
    Object.assign(value,{type:'color',id:'newColor',value:pack.styles[geo] || '#cfe4ff',title:'Заливка '+geo});
    const sample=node('span','tag',geo);
    const preview=()=>{
      sample.style.background=value.value;
      const [r,g,b]=value.value.slice(1).match(/../g).map(v=>parseInt(v,16));
      sample.style.color=r*299+g*587+b*114>146000?'#172033':'#fff';
    };
    value.oninput=preview;
    preview();
    paint.replaceChildren(sample,value,button('Добавить','Сохранить цвет '+geo,()=>{
      pack.styles[geo]=value.value;
      selectedGeo='';
      return choose(geo);
    }),button('×','Отмена',()=>{selectedGeo='';paint.replaceChildren();},'tiny'));
  }
  if(selectedGeo)configure(selectedGeo);
  function filter(){
    const query=search.value.toUpperCase();
    if(/^[A-Z]{2}$/.test(query) && !pack.stats.some(g=>g.geo===query))configure(query);
    else if(query || !selectedGeo)paint.replaceChildren();
    catalog.replaceChildren();
    const titles=node('div','geo muted');
    for(const key of ['GEO','Всего','Номер','С 2','Бан']) titles.append(node('span','',key));
    catalog.append(titles);
    const matches=pack.stats.filter(item=>item.geo.includes(query));
    if(/^[A-Z]{2}$/.test(query) && !matches.length) matches.push({geo:query,count:0,number:0,second:0,banned:0});
    for(const item of matches){
      const {geo,count,number,second,banned}=item;
      const b=button('',geo+' · Номер '+number+' · С 2 '+second+' · CL '+banned,()=>choose(geo),'geo');
      b.disabled=locked || pack.geo.filter(g=>g===geo).length>=2 && pack.geo[pack.slot]!==geo;
      b.append(tag(geo));
      b.append(node('span','',count),rate(number,number+second,true),
        rate(second,number+second,false),rate(banned,number,false));
      catalog.append(b);
    }
  }
  search.oninput=filter;
  search.onkeydown=e=>{
    if(e.key==='Enter' && /^[a-z]{2}$/i.test(search.value)) run(()=>choose(search.value.toUpperCase()));
  };
  filter();
  right.append(search,paint,catalog);
  stage.append(grid,node('div','hint',pack.geo.map(g=>g||'·').join(' → ')+'  × '+pack.repeat+'  ·  M / F'));
}
function updateCheck(name){
  const check=checks.get(name);
  for(const el of document.querySelectorAll('[data-proxy]')){
    if(el.dataset.proxy!==name)continue;
    el.classList.remove('good','bad','muted');
    el.classList.add(check?.tone || 'muted');
    el.title=check?.message || 'Нет данных';
    if(!el.dataset.copy && el.matches('button'))el.textContent=check?.symbol || '↻';
  }
}
function check(row){
  const value=row.F;
  const item={message:value?'Проверяется…':'Нет данных',symbol:value?'…':'↻'};
  checks.set(row.name,item);
  updateCheck(row.name);
  if(value)checkQueue.push({row,item,value});
  pump();
}
function pump(){
  while(checkCount<4 && checkQueue.length){
    const {row,item,value}=checkQueue.shift();
    if(item!==checks.get(row.name) || value!==row.F || !current(row))continue;
    checkCount++;
    api.proxy(value).then(result=>{
      if(item!==checks.get(row.name) || value!==row.F)return;
      item.tone=result.ok?'good':'bad';
      item.symbol=result.ok?'✓':'!';
      item.message=(result.message || 'Ошибка соединения')+' · '+(result.ms||0)+' мс';
      updateCheck(row.name);
    }).catch(()=>{item.message='Проверка недоступна';item.tone='bad';updateCheck(row.name);})
      .finally(()=>{checkCount--;pump();});
  }
}
function copy(value){
  return api.copy(value).then(r=>message(r.ok?'Скопировано':'Буфер обмена недоступен',!r.ok));
}
function field(row,key){
  const line=node('div','field');
  const input=node('input');
  const label={F:'Прокси',R:'ФИО · R',S:'ФИО · S'}[key];
  Object.assign(input,{placeholder:label,value:row[key],readOnly:Boolean(row[key]) && !editing,spellcheck:false,autocomplete:'off'});
  input.setAttribute('aria-label',row.name+' '+label);
  input.dataset.col=key;
  const retry=button('↻','Проверить',()=>check(row),'tiny');
  function inputValue(){
    row[key]=input.value;
    row.dirty[key]=true;
    if(key==='F')check(row);
    save();
    progress();
    message('Черновик');
  }
  input.oninput=inputValue;
  input.onpaste=e=>{
    e.preventDefault();
    const text=e.clipboardData.getData('text/plain').replace(/[\r\n]+$/,'');
    if(/[\r\n]/.test(text)){
      if(key!=='R' && key!=='S')return message('Вставьте один прокси',true);
      return run(()=>pasteNames(row,key,text));
    }
    const parts=text.split('\t');
    if(parts.length>1 && (key!=='R' || parts.length!==2))return message('Вставьте пару в R',true);
    input.value=parts[0].trim();
    if(parts.length===2){
      row.S=parts[1].trim();
      row.dirty.S=true;
      const sibling=line.parentElement.querySelector('[data-col=S]');
      sibling.value=row.S;
      sibling.readOnly=!!row.S && !editing;
    }
    inputValue();
    input.readOnly=!!row[key] && !editing;
    run(()=>commit(row));
  };
  input.onclick=()=>{if(input.readOnly)run(()=>copy(row[key]));};
  input.onkeydown=e=>{if(e.key==='Enter')input.blur();};
  input.onblur=()=>{
    input.readOnly=!!input.value && !editing;
    run(()=>commit(row));
  };
  line.append(input);
  if(key==='F'){
    input.dataset.proxy=retry.dataset.proxy=row.name;
    line.append(retry);
  }

  return line;
}
function profile(row){
  const b=button(row.name,'Скопировать профиль',()=>copy(row.name),'profile');
  const color=tag(row.geo);
  b.style.background=color.style.background;
  b.style.color=color.style.color;
  return b;
}
async function pasteNames(first,key,text){
  const lines=text.split(/\r\n|\n|\r/);
  const parts=lines.map(line=>line.split('\t').map(s=>s.trim()));
  const width=parts[0].length;
  if(width>2 || (width===2 && key!=='R') || parts.some(pair=>pair.length!==width))
    throw Error('Вставьте одну колонку или две колонки начиная с R');
  const group=pack.rows.filter(r=>r.geo===first.geo);
  const start=group.indexOf(first);
  if(start<0 || start+parts.length>group.length)throw Error('Недостаточно следующих профилей в '+first.geo);
  const targets=group.slice(start,start+parts.length);
  const entries=[...stage.querySelectorAll('.entry')];
  for(const [i,pair] of parts.entries()){
    if(pair.some(v=>!v || v.startsWith('=')))throw Error('Проверьте пустые ячейки и формулы');
    if(!editing && (targets[i][key] || (pair.length===2 && targets[i].S)))
      throw Error('Для замены заполненных ФИО включите карандаш');
  }
  parts.forEach((pair,i)=>{
    const row=targets[i];
    pair.forEach((value,j)=>{
      const col=j===1?'S':key;
      row[col]=value;
      row.dirty[col]=true;
      const input=entries[start+i].querySelector('[data-col='+col+']');
      input.value=value;
      input.readOnly=!editing;
    });
  });
  progress();
  await save();
  await Promise.all(targets.map(commit));
}
function editor(){
  const edit=button('',editing?'Закончить редактирование':'Редактировать все строки',()=>{
    editing=!editing;
    render();
  },'tiny editor');
  edit.innerHTML='<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m4 16 13-13 4 4L8 20l-5 1zM14 6l4 4"/></svg>';
  edit.classList.toggle('chosen',editing);
  edit.setAttribute('aria-pressed',String(editing));
  return edit;
}
function details(){
  const tabs=node('div','tabs');
  const geos=[...new Set(pack.rows.map(r=>r.geo))];
  if(!geos.includes(pack.filter))pack.filter=geos[0];
  for(const geo of geos){
    const b=button('',geo,()=>change(()=>{pack.filter=geo;}));
    b.classList.toggle('chosen',geo===pack.filter);
    b.dataset.counter=geo;
    tabs.append(b);
  }
  tabs.append(editor());
  stage.append(tabs);
  for(const row of pack.rows.filter(r=>r.geo===pack.filter)){
    const line=node('div','entry');
    const names=node('div','names');
    names.append(field(row,'R'),field(row,'S'));
    const sex=node('span','sex',row.W || '—');
    sex.dataset.sex=row.W;
    const name=node('div','who');
    name.append(profile(row),sex);
    line.append(name,field(row,'F'),names);
    stage.append(line);
    updateCheck(row.name);
  }
}
function octo(){
  const controls=node('div','octoBar');
  const range=node('small','interval');
  const rows=activeRows();
  let selected=rows;
  if(direct){
    if(rows.length){
      const start=rows[0].row,end=rows.at(-1).row;
      const from=node('input'), to=node('input');
      Object.assign(from,{type:'number',min:2,value:direct.from??start,title:'Первая строка O1'});
      Object.assign(to,{type:'number',min:2,value:direct.to??end,title:'Последняя строка O1'});
      const filter=()=>{
        if(!from.checkValidity() || !to.checkValidity() || !from.value || !to.value || +to.value<+from.value)
          throw Error('Проверьте диапазон строк');
        direct.from=+from.value;
        direct.to=+to.value;
        render();
      };
      controls.append(node('small','','O1'),from,node('small','','–'),to,button('OK','Выбрать диапазон',filter));
      selected=rows.filter(row=>row.row>=(direct.from??start) && row.row<=(direct.to??end));
      range.textContent=selected.length ? selected[0].name+' – '+selected.at(-1).name+' · '+selected.length : 'Нет профилей без даты';
    }else range.textContent='Нет профилей без даты';
  }else if(rows.length)range.textContent=rows[0].name+' – '+rows.at(-1).name;
  controls.append(range,editor());
  stage.append(controls);
  for(const row of selected){
    const item=node('div','listRow');
    const mark=node('input');
    const title=row.D || (row.marking?'Ожидается подтверждение':'Профиль создан вручную');
    Object.assign(mark,{type:'checkbox',checked:!!row.D,disabled:!!row.D||!!row.marking,title});
    mark.setAttribute('aria-label',title+' · '+row.name);
    mark.onchange=()=>{
      mark.checked=false;
      mark.disabled=true;
      row.marking=true;
      run(async()=>{
        await save();
        await submit('pack.mark',{id:pack.id,name:row.name,direct:!!direct},row);
      });
    };
    const resolution=node('span','resolution',row.E || '—');
    const copyProxy=button('Копировать прокси','Скопировать прокси '+row.name,()=>copy(row.F),'copyProxy');
    copyProxy.disabled=!row.F;
    copyProxy.dataset.proxy=row.name;
    copyProxy.dataset.copy='yes';
    const proxy=field(row,'F');
    proxy.hidden=!editing;
    item.append(mark,profile(row),resolution,copyProxy,proxy);
    stage.append(item);
    updateCheck(row.name);
  }
}
async function submit(action,data,row){
  let result;
  try {
    result=await request(action,data);
  }catch(e){
    if(row)row.marking=false;
    schedule();
    render();
    throw e;
  }
  if(row)row.waiting=true;
  message(result.serverConfirmed?'Обновление…':'В очереди');
  await save();
  schedule();
}
async function commit(row){
  if(!current(row) || !Object.keys(row.dirty).length)return;
  const updates={};
  for(const col of Object.keys(row.dirty)){
    const value=row[col].trim();
    if(value.startsWith('=')){
      report('Вставьте текст без формулы');
      return;
    }
    updates[col]=value;
  }
  row.dirty={};
  row.waiting=true;
  message('Сохранение…');
  try{
    edits.set(row,(edits.get(row)||0)+1);
    const reply=await request('o1.updateCells',{row:row.row,identity:{profileName:row.name},updates});
    if(!reply.serverConfirmed && !reply.queued && !reply.superseded)throw Error('Нет подтверждения записи');
    message(reply.serverConfirmed?'Сохранено':'В очереди');
  }catch(error){
    for(const key of Object.keys(updates))row.dirty[key]=true;
    throw error;
  }finally{
    edits.set(row,Math.max(0,(edits.get(row)||0)-1));
    await save();
    schedule();
  }
}
function schedule(){
  clearTimeout(refreshTimer);
  refreshTimer=setTimeout(()=>run(async()=>{
    bridge=await api.state();
    if(!pending())return;
    if(!bridge.ready){message('Ожидание подключения');return;}
    if(queueBusy()){
      const queue=bridge.writeQueue;
      if(queue.blocked)message(queue.lastError || 'Запись заблокирована',true);
      else message('В очереди · '+queue.pending);
      schedule();
    }else if(!reading)await refresh();
    else schedule();
  }),1500);
}
async function refresh(){
  if(reading)return;
  reading=true;
  progress();
  const id=pack.id;
  try{
    bridge=await api.state();
    if(!bridge.ready)throw Error('Ожидание подключения');
    if(direct){
      await readDirect();
    }else if(pack.creating || pack.rows.length){
      const result=await request('pack.read',{id});
      if(pack.id!==id)return;
      if(!result.rows.length){
        if(!pack.creating)throw Error('Проверьте журнал заготовки');
        message(queueBusy()?'Создание…':'Повторите запрос с тем же ID',!queueBusy());
        return;
      }
      const old=new Map(pack.rows.map(row=>[row.name,row]));
      if(!old.size)pack.step=2;
      const focused=stage.contains(document.activeElement) && document.activeElement.tagName==='INPUT';
      pack.rows=result.rows.map(data=>{
        // An input may still have focus while a different row is acknowledged.
        // Its handlers must keep the same object and the newest local values.
        const row=old.get(data.name) || {name:data.name,dirty:{}};
        const before=row.F;
        for(const [key,value] of Object.entries(data)){
          if(fields.includes(key) && (row.dirty[key] || edits.get(row) || (row.waiting && queueBusy())))continue;
          row[key]=value;
        }
        row.marking=!!row.marking && !row.D && queueBusy();
        row.waiting=!!row.waiting && (!!edits.get(row) || queueBusy());
        if(before!==row.F || (row.F && !checks.has(row.name)))check(row);
        return row;
      });
      pack.creating=false;
      if(focused)stage.addEventListener('focusout',()=>{
        setTimeout(()=>{if(!stage.contains(document.activeElement))render();},0);
      },{once:true});
      else render();
      message(queueBusy()?'В очереди':pack.rows.some(row=>Object.keys(row.dirty).length)?'Черновик':'Сохранено');
    }else{
      const data=await request('pack.catalog');
      pack.stats=data.stats;
      ready=true;
      render();
      message();
    }
    await save();
  }finally{
    reading=false;
    progress();
    if(pending() && queueBusy())schedule();
  }
}
async function flush(){
  document.activeElement?.blur();
  await Promise.resolve();
  if(pack)await save();
  await Promise.allSettled([...jobs]);
  if(pack)for(const row of activeRows()){
    if(Object.keys(row.dirty).length)await commit(row);
  }
  await cacheTail;
  if(diskError)throw Error(diskError);
}
async function close(){
  if(frozen)return;
  frozen=true;
  stage.inert=true;
  try{await flush();await api.close();}
  catch(e){frozen=false;stage.inert=false;report(e);}
}
async function start(){
  const settings=await api.getSettings();
  applySettingsUi(settings);
  scope=settings.tabScope;
  if(!scope)throw Error('Подключите SproutG.Web в настройках');
  bridge=await api.state();
  const saved=await api.cache({action:'get'},scope);
  if(saved?.ok===false)throw Error(saved.error);
  pack=saved || stub();
  pack.styles ||= {};
  render();
  for(const row of pack.rows)if(row.F)check(row);
  ready=pack.creating || !!pack.stats.length;
  if(pending() && queueBusy())schedule();
  else if(bridge.ready)await refresh();
  else message('Ожидание подключения');
  for(const row of pack.rows)if(Object.keys(row.dirty).length)run(()=>commit(row));
}
api.onSettings(applySettingsUi);
api.onClose(close);
api.onBarrier(async ({id})=>{
  frozen=true;
  stage.inert=true;
  try{await flush();api.barrierResult({id,ok:true});}
  catch(error){api.barrierResult({id,ok:false,error:String(error)});}
});
api.onRelease(()=>{frozen=false;stage.inert=false;if(pack)progress();});
api.onState(state=>{
  const connected=!bridge?.ready && state.ready;
  bridge=state;
  if(connected && pack && !reading)run(refresh);
  if(pack && !reading && pending() && state.ready)schedule();
});
async function readDirect(){
  const data=await request('pack.pending');
  if(!direct)return;
  const old=new Map(direct.rows.map(r=>[r.name,r]));
  direct.rows=data.rows.map(item=>{
    const row=old.get(item.name) || {name:item.name,dirty:{}};
    const keep=row.dirty.F || edits.get(row) || row.waiting && queueBusy();
    const before=row.F;
    if(keep)item.F=row.F;
    Object.assign(row,item);
    row.marking=!!row.marking && queueBusy();
    row.waiting=!!row.waiting && queueBusy();
    if(before!==row.F)checks.delete(row.name);
    return row;
  });
  render();
  message('O1 · дата в D не указана');
}
$('direct').onclick=()=>run(async()=>{
  if(!pack || reading || frozen || direct || pending())return;
  document.activeElement?.blur();
  await Promise.resolve();
  await save();
  if(pending())throw Error('Дождитесь сохранения');
  bridge=await api.state();
  if(!bridge.ready)throw Error('Ожидание подключения');
  direct={rows:[]};
  editing=false;
  try{await refresh();}
  catch(e){direct=null;render();throw e;}
});
$('close').onclick=close;
$('refresh').onclick=()=>run(pack?refresh:start);
$('steps').onclick=e=>{
  const step=Number(e.target.dataset.step);
  if(step && pack && !direct && !frozen && (step===1 || pack.rows.length))
    run(()=>change(()=>{pack.step=step;}));
};
next.onclick=()=>{
  if(next.disabled)return;
  next.disabled=true;
  run(async()=>{
    if(direct){
      if(pending() || reading)return;
      direct=null;
      editing=false;
      render();
      message();
      await refresh();
    }else if(pack.step===1 && !pack.rows.length){
      const version=String(bridge.bridgeVersion || '').split('.').map(Number);
      if(!bridge.ready)throw Error('Ожидание подключения');
      if(!(version[0]>3 || version[0]===3 && version[1]>2 || version[0]===3 && version[1]===2 && version[2]>=1))throw Error('Обновите SproutG.Web до 3.2.1');
      if(pack.creating){
        await refresh();
        if(pack.rows.length || queueBusy())return;
      }
      if(!valid() || !ready)return;
      // Reusing the same request ID also covers a lost reply after restart.
      pack.creating=true;
      render();
      message('Создание…');
      await save();
      const styles=Object.fromEntries(Object.entries(pack.styles).filter(([geo])=>pack.geo.includes(geo)));
      await submit('pack.create',{id:pack.id,geo:pack.geo,repeat:pack.repeat,styles});
    }else if(pack.step===3){
      if(!confirm('Перейти к новой заготовке?'))return;
      pack={...stub(),geo:[...pack.geo],repeat:pack.repeat,stats:pack.stats,styles:{...pack.styles}};
      checks.clear();
      ready=false;
      render();
      await save();
      await refresh();
    }else await change(()=>pack.step++);
  }).then(progress,progress);
};
run(start);

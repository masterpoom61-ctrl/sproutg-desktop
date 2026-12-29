// Offline HTML Service stub. The unmodified, private Index.html runs the actual transport.
let workListReads=0;
let groupReads=0;
const timeout={ok:false,code:'BRIDGE_TIMEOUT',error:'Google не ответил вовремя'};
const testCard=p=>({ok:true,data:{row:p.row,profileName:p.identity.profileName,groups:[]}});
const cells=new Map();
const packs=new Map();
function mockPack(action,p){
  if(action==='pack.pending')return {rows:[...packs.values()].flat().filter(row=>!row.D).map(({row,name,geo,D,E,F})=>({row,name,geo,D,E,F}))};
  if(action==='pack.catalog')return {stats:['AZ','ME','MN','KG','HU'].map(geo=>({geo,count:4,number:2,second:1,banned:1}))};
  if(action==='pack.create' && !packs.has(p.id)){
    packs.set(p.id,Array.from({length:p.geo.length*p.repeat},(_,i)=>{
      const geo=p.geo[i%p.geo.length];
      return {row:i+5,name:'abc'+String(i+1).padStart(3,'0')+geo,geo,W:Math.floor(i/p.geo.length)%2?'F':'M',E:'1920×1080',D:'',F:'',R:'',S:''};
    }));
  }
  const rows=p.direct?[...packs.values()].flat():packs.get(p.id)||[];
  if(action==='pack.mark'){
    const found=rows.find(r=>r.name===p.name);
    if(found && !found.D)found.D='25.12.2026';
  }
  if(action==='pack.create')return {names:rows.map(r=>r.name)};
  return action==='pack.read'?{rows}:{saved:true,credited:true};
}
window.google={script:{get run(){
  let ok;
  return {withSuccessHandler(cb){ok=cb;return this},withFailureHandler(){return this},
    apiCall(action,p){
      if(action.startsWith('pack.'))return ok({ok:true,data:mockPack(action,p)});
      if(action.endsWith('updateCellsBatch')){
        const results=p.items.map(item=>{
          const result={ok:true,writeId:item.writeId,requestedRow:item.row,row:item.row+1,applied:item.updates};
          for(const rows of packs.values()){
            const found=rows.find(r=>r.name===item.identity?.profileName);
            if(found)Object.assign(found,item.updates);
          }
          cells.set(item.writeId,result);
          return result;
        });
        ok({ok:true,data:{results}});
      }else if(action==='o1.workLists' && p.mode==='today'){
        if(!workListReads++)return ok(timeout);
        const items=Array.from({length:9},(_,i)=>({row:i+71,profileName:'Test '+(i+71)+' ME'}));
        ok({ok:true,data:{mode:'today',groups:{'Ads Видео':items}}});
      }else if(action==='o1.profileByRow' && p.row>=71 && p.row<=79){
        ok(testCard(p));
      }else if(action==='o1.groupDateList'){
        ok({ok:true,data:{items:[{row:52,profileName:'Two BY'},{row:51,profileName:'One BG'}]}});
      }else if((action==='o1.profileByName' && p.profileName==='Card BG') || (action==='o1.profileByRow' && p.row===45)){
        const refresh=action==='o1.profileByRow';
        setTimeout(()=>ok({ok:true,data:{row:45,profileName:'Card BG',groups:[{name:'Аккаунт',fields:[
          {col:'X',label:'Gmail',value:refresh?'updated':'cached'}
        ]}]}}),refresh?800:0);
      }else if(action==='o1.profileByName' && p.profileName==='Layout O1'){
        ok({ok:true,data:{row:42,profileName:p.profileName,groups:[{name:'Аккаунт',fields:[
          {col:'O',label:'Дата',isDateField:true,value:''},
          {col:'Y',label:'Номер',value:''},
          {col:'AE',label:'Статус',isDropdown:true,options:['С 2','С 1','Номер С 1','C1'],value:''}
        ]}]}});
      }else if(action==='mcc.profile' && p.profileName==='Layout 30'){
        const rows=Array.from({length:30},(_,i)=>({
          row:i+12,accountName:String(i+1).padStart(2,'0'),values:{N:i%2?'+' : '?'}
        }));
        ok({ok:true,data:{profileName:p.profileName,profileRow:{row:11,values:{}},rows}});
      }else if(action==='sheets.writeStatus'){
        const results=p.items.map(x=>cells.get(x.writeId));
        ok({ok:true,data:{complete:results.every(Boolean),results}});
      }else ok({ok:true,version:'3.0.0',data:{items:[],name:action,profile:p.profileName||'',rows:[],pools:{},fields:[],accounts:[]}});
    },
    apiBatch(calls){
      if(calls[0]?.action==='o1.profileByRow' && calls[0].payload.row>=71){
        if(!groupReads++)return ok(timeout);
        if(groupReads===2)return ok({ok:true,data:[{id:calls[1].id,result:testCard(calls[1].payload)}]});
        if(groupReads===3)return ok({ok:false,code:'BRIDGE_RESET',error:'Соединение было прервано'});
      }
      ok({ok:true,data:calls.map(c=>({id:c.id,result:{ok:true,data:c.action.startsWith("pack.")?mockPack(c.action,c.payload):c.action==='o1.profileByRow'
        ? {row:c.payload.row,profileName:c.payload.identity.profileName,groups:[]}
        : {name:c.action}}}))});
    }
  }
}}};

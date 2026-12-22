// Offline HTML Service stub. The unmodified, private Index.html runs the actual transport.
const cells=new Map();
window.google={script:{get run(){
  let ok;
  return {withSuccessHandler(cb){ok=cb;return this},withFailureHandler(){return this},
    apiCall(action,p){
      if(action.endsWith('updateCellsBatch')){
        const results=p.items.map(item=>{
          const result={ok:true,writeId:item.writeId,requestedRow:item.row,row:item.row+1,applied:item.updates};
          cells.set(item.writeId,result);
          return result;
        });
        ok({ok:true,data:{results}});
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
      ok({ok:true,data:calls.map(c=>({id:c.id,result:{ok:true,data:c.action==='o1.profileByRow'
        ? {row:c.payload.row,profileName:c.payload.identity.profileName,groups:[]}
        : {name:c.action}}}))});
    }
  }
}}};

(async()=>{
  const send = (payload)=>window.__TAURI_INTERNALS__.invoke("desktop",{operation:"self-check",args:[payload]});
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  const assert=(ok,key)=>{if(!ok)throw Error(key)};
  try{
    await wait(350);
    assert(location.host==='tauri.localhost','not a local document');
    assert(!window.require && !window.process,'Node access');
    assert(!document.querySelector('iframe,script[src^="http"],link[href^="http"]'),'remote resource');
    if(!window.sproutg){
      const api=window.sproutgSettings||window.sproutgCompany||window.sproutgStats;
      assert((await api.getSettings()).theme,'settings');
      assert(document.body.innerText.trim().length>4,'empty page');
      if(window.sproutgStats)assert((await api.getPoints()).days,'points');
      return send({ok:true,page:location.pathname});
    }
    const a=window.sproutg;
    assert(document.getElementById('homeVersion').textContent==='v3.1.1','version');
    assert(document.querySelectorAll('#pageSelector .sectionLink').length===3,'home');
    assert(document.querySelectorAll('#pageMcc .filtersGrid').length===0,'filters');
    assert(!document.querySelector('[onclick]'),'inline click handler');
    for (const [page, id] of [['O1','pageO1'],['MCC','pageMcc'],['EXTRA','pageExtra']]) {
      document.querySelector('#pageSelector [data-app-value="'+page+'"]').click();
      assert(document.getElementById(id).classList.contains('active'),'open '+page);
      document.getElementById('btnHome').click();
      assert(!document.getElementById('pageSelector').classList.contains('hidden'),'home '+page);
    }
    await a.openStats();
    await a.openSettings();
    await a.openCompany();
    await window.__TAURI_INTERNALS__.invoke("desktop",{operation:"open-url",args:[]});
    for(let i=0;i<100 && !(await a.getBridgeState()).ready;i++)await wait(100);
    const st=await a.getBridgeState();
    assert(st.ready,'No Google HTML service transport: '+st.status);
    const legacy=await a.legacyCall('mcc.profile',{profileName:'Тест 01'});
    assert(legacy.ok && legacy.profile==='Тест 01','legacy read');
    const read=await a.apiCall('o1.profileByName',{profileName:'Тест 02'});
    assert(read.data?.name==='o1.profileByName','api read');
    const batch=await a.apiBatch([{id:'b1',action:'mcc.overview',payload:{}}]);
    assert(batch.data?.[0]?.id==='b1','batch read');
    const dangerous=await a.apiBatch([{id:'b2',action:'mcc.updateCells',payload:{}}]);
    assert(!dangerous.ok,'batch allowed writing');
    const result=await a.apiCall('mcc.updateCells',{row:9,identity:{profileName:'Test',accountName:'06'},updates:{X:'0,14'}});
    assert(result.ok,'write: '+(result.code||''));
    for(let i=0;i<50 && (await a.getBridgeState()).writeQueue.pending;i++)await wait(80);
    const q=(await a.getBridgeState()).writeQueue;
    assert(q.pending===0 && q.confirmationRevision===1,'queue '+JSON.stringify(q));
    await a.setSetting({theme:'light-classic'});
    assert((await a.getSettings()).theme==='light-classic','theme');
    await send({ok:true,bridge:st.bridgeVersion,confirmed:q.confirmationRevision});
  }catch(e){await send({ok:false,reason:String(e).slice(0,200)})}
})();

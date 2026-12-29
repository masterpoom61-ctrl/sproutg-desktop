(async()=>{
  const send = (payload)=>window.__TAURI_INTERNALS__.invoke("desktop",{operation:"self-check",args:[payload]});
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  const assert=(ok,key)=>{if(!ok)throw Error(key)};
  async function checkTitlebar(api) {
    const saved=await api.getBridgeState();
    const controls=document.querySelectorAll('#bridgeBadge, #topbar button');
    assert(controls.length===9,'title bar controls');
    let checks=0;
    for (const [width,zoom,fontScale] of [
      [422,0.9,0.95], [420,1,1], [420,1.25,1.45], [420,1.6,1.45],
      [540,1,1.45], [1200,1,1]
    ]) {
      await send({testWidth:width});
      await api.setSetting({zoom,fontScale});
      for(let i=0;i<50 && Math.abs(innerWidth-width/zoom)>2;i++)await wait(20);
      assert(Math.abs(innerWidth-width/zoom)<=2,'test viewport '+innerWidth+' / '+width+' @ '+zoom);
      for (const status of ['login-required','connecting','ready','missing-url','error','timeout']) {
        window.__sproutgReceive('bridge-state',{status,ready:status==='ready'});
        if(status==='timeout'){
          const badge=document.getElementById('bridgeBadge');
          assert(!badge.querySelector('.bridgeBadge__spinner') && badge.dataset.health==='bad','timeout indicator');
        }
        if(status==='login-required'){
          const label=document.querySelector('#bridgeBadge .bridgeBadge__label');
          assert(label.innerText.startsWith('Войти') && label.scrollWidth<=label.clientWidth+1,'login label '+innerWidth);
          if(width===422)assert(label.innerText==='Войти в Google','full login at 90%');
        }
        let edge=0;
        for(const button of controls){
          const r=button.getBoundingClientRect();
          const info=button.id+' '+status+' '+innerWidth+'px ['+r.left+','+r.right+']';
          assert(r.left>=edge && r.right<=innerWidth && r.width>=24 && r.height>=24,info);
          assert(button.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)),info+' hit');
          edge=r.right;
        }
        checks++;
      }
    }
    window.__sproutgReceive('bridge-state',saved);
    return checks;
  }
  async function checkO1(){
    await send({testWidth:522});
    await window.sproutg.setSetting({zoom:1,fontScale:1});
    await wait(180);
    document.querySelector('#pageSelector [data-app-value="O1"]').click();
    document.querySelector('#fixedHeaderO1 .sheetToggle').click();
    assert(document.querySelector('#pageMcc.active'),'switch to MCC');
    document.querySelector('#fixedHeaderMcc .sheetToggle').click();
    assert(document.querySelector('#pageO1.active'),'switch to O1');
    const button=document.getElementById('o1History');
    const edit=document.getElementById('btnEdit').getBoundingClientRect();
    const toggle=document.querySelector('#fixedHeaderO1 .sheetToggle').getBoundingClientRect();
    assert(Math.abs(edit.top-toggle.top)<5 && edit.right<=innerWidth,'O1 header row');
    document.getElementById('profile').value='Card BG';
    document.querySelector('[data-app-action="search"]').click();
    const marker=()=>document.querySelector('#out [data-col="X"]')?.textContent;
    for(let i=0;i<60 && marker()!=='cached';i++)await wait(60);
    assert(marker()==='cached','history source');
    await wait(300);
    document.querySelector('#tabsBar .tabClose').click();
    button.click();
    const item=document.querySelector('#profileHistory:popover-open button');
    assert(item?.querySelector('.historyCode')?.textContent==='BG' && item.querySelector('time'),'history badge');
    item.click();
    for(let i=0;i<30 && marker()!=='cached';i++)await wait(20);
    assert(marker()==='cached','O1 disk cache');
    for(let i=0;i<60 && marker()!=='updated';i++)await wait(50);
    assert(marker()==='updated','O1 refreshed');
    document.getElementById('profile').value='Layout O1';
    document.querySelector('[data-app-action="search"]').click();
    const field=col=>document.querySelector('#out [data-col="'+col+'"]');
    for(let i=0;i<80 && !field('AE');i++)await wait(60);
    assert(field('AE') && field('O'),'O1 layout');
    function change(col,value){
      field(col).value=value;
      field(col).dispatchEvent(new Event('change',{bubbles:true}));
    }
    change('AE','С 2');
    assert(!field('O').value,'unrelated status');
    const today=new Date().toLocaleDateString('sv-SE',{timeZone:'Asia/Ho_Chi_Minh'});
    change('AE','С 1');
    assert(field('O').value===today,'C 1 date');
    change('O','2025-02-13');
    change('AE','Номер С 1');
    assert(field('O').value==='2025-02-13','preserve existing date');
    const phone=field('Y');
    assert(phone instanceof HTMLInputElement,'empty number');
    phone.value='+00 (123) 45-67';
    phone.dispatchEvent(new InputEvent('input',{inputType:'insertFromPaste',bubbles:true}));
    assert(phone.value==='001234567','paste digits');
    for(let i=0;i<80 && phone.value;i++)await wait(60);
    assert(!phone.value && !phone.dataset.unsaved,'clear saved number');
    phone.dispatchEvent(new Event('blur'));
    document.getElementById('btnEdit').click();
    assert(field('Y').value==='001234567','retain number after blur');
    document.getElementById('btnEdit').click();
    document.getElementById('fltDate').value='2026-12-22';
    document.querySelector('[data-app-action="runFilter"]').click();
    const open='#fltList .workGroupActions button';
    for(let i=0;i<60 && !document.querySelector(open);i++)await wait(50);
    assert(document.querySelector(open),'group filter');
    document.querySelector(open).click();
    const tabNames=()=>Array.from(document.querySelectorAll('#tabsBar .tabPill span[title]'),el=>el.title).join(',');
    await wait(600);
    assert(tabNames()==='One BG,Two BY','group source '+tabNames());
    document.querySelector('#tabsBar .tabClose').click();
    button.click();
    const group=document.querySelector('#profileHistory .historyList:last-child button');
    assert(group?.textContent.includes('Ads Видео'),'group history');
    group.click();
    assert(tabNames()==='One BG,Two BY','group order '+tabNames());
    await wait(500);
    assert(tabNames()==='One BG,Two BY','group after refresh');
    document.querySelector('[data-app-action="loadWork"][data-app-value="today"]').click();
    const work='#workList .workGroupActions button:not(:disabled)';
    for(let i=0;i<60 && !document.querySelector(work);i++)await wait(50);
    assert(document.querySelector(work),'work list after timeout');
    document.querySelector(work).click();
    document.querySelector(work).click();
    const expected=Array.from({length:9},(_,i)=>'Test '+(71+i)+' ME').join(',');
    const failed='#tabsBar .loadFailed';
    for(let i=0;i<100 && !document.querySelector(failed);i++)await wait(50);
    assert(tabNames()===expected && document.querySelectorAll(failed).length===7,'preserve tabs after reset '+tabNames());
    document.querySelector(failed).click();
    assert(document.querySelector('#out .o1LoadingCard button'),'retry available');
    document.querySelector('#out .o1LoadingCard button').click();
    for(let i=0;i<80 && document.querySelector('#tabsBar .tabSpinner');i++)await wait(50);
    assert(tabNames()===expected && !document.querySelector('#tabsBar .tabSpinner, #tabsBar .loadFailed'),'work tabs recovered');
    assert(document.querySelector('#profilePill').textContent==='Test 73 ME','selection after retry');
    document.getElementById('btnHome').click();
  }
  async function checkMccNavigation(api) {
    await send({testWidth:420});
    await api.setSetting({zoom:0.9,fontScale:0.95,graphicsMode:'ultra',theme:'aurora'});
    document.querySelector('#pageSelector [data-app-value="MCC"]').click();
    document.getElementById('mccProfileInput').value='Layout 30';
    document.querySelector('[data-app-action="mccSearch"]').click();
    for(let i=0;i<80 && !document.getElementById('mcc-verification-29');i++)await wait(60);
    assert(document.getElementById('mcc-verification-29'),'MCC layout fixture '+document.getElementById('mccErr').innerText);
    document.getElementById('mccProfileTabsSelect').click();
    const recent=document.querySelector('#profileHistory:popover-open button');
    assert(recent?.textContent.startsWith('Layout 30'),'MCC history');
    recent.click();
    assert(document.getElementById('mcc-verification-29'),'MCC cached');
    await wait(650);
    const tabs='#mccAccountTabs .tabPill';
    const results=[];
    async function jump(selector,target,name) {
      document.querySelector(selector).click();
      await wait(950);
      const gap=document.getElementById(target).getBoundingClientRect().top-document.getElementById('fixedHeaderMcc').getBoundingClientRect().bottom;
      const active=document.getElementById('mccNavAccount').textContent;
      const tab=document.querySelector(tabs+'.active')?.textContent;
      results.push({target,gap:Math.round(gap),active,tab,name});
    }
    await jump(tabs+'[data-idx="2"]','mcc-account-2','03');
    await jump('#mcc-account-2 .mccCardHeader button','mcc-verification-2','03');
    await jump(tabs+'[data-idx="2"]','mcc-account-2','03');
    await jump('#mccNext','mcc-account-3','04');
    await jump('#mcc-account-3 .mccCardHeader button','mcc-verification-3','04');
    await jump('#mcc-verification-3 .mccVerificationTitleActions button:last-child','mcc-account-3','04');
    // Replace an in-progress jump and verify the far end of the horizontal tab bar.
    document.getElementById('mccNext').click();
    await wait(60);
    await jump(tabs+'[data-idx="29"]','mcc-account-29','30');
    await jump('#mcc-account-29 .mccCardHeader button','mcc-verification-29','30');
    await api.setSetting({zoom:1.25,fontScale:1.15,graphicsMode:'lite'});
    await wait(250);
    await jump(tabs+'[data-idx="2"]','mcc-account-2','03');
    await jump('#mcc-account-2 .mccCardHeader button','mcc-verification-2','03');
    assert(results.every(x=>Math.abs(x.gap-10)<=2 && x.active===x.name && x.tab===x.name),'MCC '+JSON.stringify(results.map(x=>[x.name,x.gap,x.active,x.tab])));
    document.getElementById('btnHome').click();
    await api.setSetting({zoom:0.9,fontScale:0.95,graphicsMode:'ultra'});
    return results.map(x=>x.gap);
  }
  try{
    await wait(350);
    assert(location.host==='tauri.localhost','not a local document');
    assert(!window.require && !window.process,'Node access');
    assert(!document.querySelector('iframe,script[src^="http"],link[href^="http"]'),'remote resource');
    if(window.sproutgPack){
      const until=async (fn,reason)=>{
        for(let i=0;i<200;i++){if(fn())return;await wait(65);}
        throw Error(reason+' '+document.getElementById('message').textContent);
      };
      const find=q=>document.querySelector(q);
      const click=q=>find(q).click();
      await until(()=>find('.catalog button'),'catalog');
      await send({testWidth:368});
      const geoSearch=find('#geo');
      geoSearch.value='ZZ';
      geoSearch.dispatchEvent(new Event('input'));
      assert(find('#newColor'),'new GEO color');
      find('#newColor').value='#72caee';
      click('.paint button');
      await until(()=>find('.slot .tag')?.textContent==='ZZ','new geo');
      click('.slot button[title="Убрать"]');
      await wait(100);
      assert([...document.querySelectorAll('.catalog button .rate')].length>0,'rate gradient');
      for(const size of [6,10,8]){
        [...document.querySelectorAll('.controls button')].find(el=>+el.textContent===size).click();
        await wait(55);
        assert(document.querySelectorAll('.slot').length===size,'size '+size);
      }
      for(const geo of ['AZ','ME','MN','KG','HU','ME','MN','KG']){
        click('.catalog button[title^="'+geo+' "]');
        await wait(60);
      }
      assert(find('#summary').innerText.includes('32') && !find('#next').disabled,'preview');
      click('#next');click('#next');
      await until(()=>find('[data-col=R]'),'create');
      const paste=(key,value)=>{
        const clipboardData=new DataTransfer();
        clipboardData.setData('text/plain',value);
        find('[data-col='+key+']').dispatchEvent(new ClipboardEvent('paste',{clipboardData,cancelable:true}));
      };
      assert(document.querySelectorAll('.tabs .editor').length===1 && !find('.entry .editor'),'one pencil');
      assert(find('.entry .sex')?.textContent==='M','male');
      assert(document.querySelectorAll('.entry .sex[data-sex=F]').length===2,'female');
      paste('R','Anna\tTest\r\nB\tSecond\r\nC\tThird\r\nD\tFourth');
      await until(()=>[...document.querySelectorAll('[data-col=S]')].at(-1)?.value==='Fourth','paste rows');
      assert(find('[data-col=S]').value==='Test','two cells');
      paste('F','bad');
      await until(()=>find('[data-col=F].bad'),'proxy failure');
      paste('F','invalid');
      await until(()=>find('[data-col=F].bad'),'proxy replacement');
      click('#next');
      await until(()=>document.querySelectorAll('.listRow').length===32,'stage three');
      assert(find('.listRow .resolution')?.textContent.includes('1080'),'screen');
      await until(()=>find('.listRow .copyProxy.bad'),'proxy shared between steps');
      assert(!find('.listRow .copyProxy').disabled && !!find('.listRow .copyProxy.bad'),'copy status');
      assert(document.querySelectorAll('.editor').length===1,'single pencil in Octo');
      click('.listRow input[type=checkbox]');
      await until(()=>find('.listRow input:checked'),'mark');
      await until(()=>!find('#direct').disabled,'direct enabled');
      await wait(180);
      click('#direct');
      await until(()=>document.querySelectorAll('.listRow').length===31,'only pending');
      assert(!find('.listRow input:checked') && find('.interval').textContent.includes('31'),'filtered range');
      await until(()=>!find('#next').disabled,'leave direct');
      click('#next');
      await until(()=>!find('#direct').hidden && find('.listRow input:checked'),'return to draft');
      const score=await window.__TAURI_INTERNALS__.invoke('desktop',{operation:'get-points',args:[]});
      const history=Object.values(score.workDays).map(day=>day.byType||{});
      assert(history.reduce((n,day)=>n+(day['Заготовки O1']||0),0)===32,'O1 count');
      assert(history.reduce((n,day)=>n+(day['Заготовки Octo']||0),0)===1,'Octo count');
      assert(Object.values(score.days).every(day=>!day.byKey?.['Заготовки O1']&&!day.byKey?.['Заготовки Octo']),'no points');
      const widths=[];
      for(const zoom of [0.9,1,1.25,1.6]){
        await send({testZoom:zoom});
        await wait(180);
        widths.push(innerWidth);
        for(const step of [1,2,3]){
          click('[data-step="'+step+'"]');
          await wait(90);
          for(const box of document.querySelectorAll('#shell,main,.catalog,.entry,.listRow,footer,header,nav,.controls,.names')){
            assert(box.scrollWidth<=box.clientWidth+2,'pack overflow '+step+' '+box.className+' '+box.scrollWidth+'/'+box.clientWidth+' @'+zoom);
          }
        }
      }
      assert(Math.min(...widths)<250 && Math.max(...widths)>395,'zoom '+widths);
      const cache=await window.sproutgPack.cache({action:'get'},(await window.sproutgPack.getSettings()).tabScope);
      assert(cache.step===3 && cache.rows.length===32 && cache.rows[0].S==='Test' && cache.rows[0].D && cache.rows[0].F==='invalid','recovery '+JSON.stringify([cache.step,cache.rows.length,cache.rows[0].S==='Test',!!cache.rows[0].D,cache.rows[0].F==='invalid']));
      click('[data-step="1"]');
      await wait(180);
      click('.controls button[title^="Новая заготовка"]');
      await until(()=>find('#repeat') && !find('#repeat').disabled,'repeat pack');
      assert(find('#summary').innerText.includes('32') && find('.slot .tag').textContent===cache.geo[0],'last pack');
      return send({ok:true,rows:32,widths});
    }
    if(!window.sproutg){
      const api=window.sproutgSettings||window.sproutgCompany||window.sproutgStats;
      assert((await api.getSettings()).theme,'settings');
      assert(document.body.innerText.trim().length>4,'empty page');
      if(window.sproutgSettings && document.getElementById('btnCheckUpdate')){
        const ids=['btnCheckUpdate','btnDownloadUpdate','btnInstallUpdate'];
        for(const [status,active] of [['not-available',0],['available',1],['downloading',-1],['downloaded',2],['checking',-1],['idle',0]]){
          window.__sproutgReceive('update-state',{status,availableVersion:'9.0.0'});
          ids.forEach((key,i)=>{
            const b=document.getElementById(key);
            assert(b.disabled===(i!==active) && b.classList.contains('updateNext')===(i===active),'update '+key+' '+status);
          });
        }
      }
      if(window.sproutgStats)assert((await api.getPoints()).days,'points');
      if(window.sproutgCompany)assert(Math.abs(innerHeight-334)<=1,'default height '+innerHeight);
      await send({testPlacement:true});
      if(window.sproutgCompany){
        await wait(250);
        const grid=document.getElementById('companyFormGrid');
        const submit=document.getElementById('companySubmitBtn').getBoundingClientRect();
        assert(Math.abs(innerWidth-340)<=1 && Math.abs(innerHeight-280)<=1,'compact size '+innerWidth+'x'+innerHeight);
        assert(grid.querySelectorAll('input').length===6,'company fields');
        assert(grid.scrollHeight<=grid.clientHeight+1,'company overflow '+grid.scrollHeight+'/'+grid.clientHeight);
        assert(submit.bottom<=innerHeight && submit.top>=grid.getBoundingClientRect().bottom,'company footer');
      }
      return send({ok:true,page:location.pathname,placement:true});
    }
    const a=window.sproutg;
    assert(document.getElementById('homeVersion').textContent==='v3.2.2','version');
    assert(document.querySelectorAll('#pageSelector .sectionLink').length===3,'home');
    assert(document.querySelectorAll('#pageMcc .filtersGrid').length===0,'filters');
    assert(!document.querySelector('[onclick]'),'inline click handler');
    const layouts=await checkTitlebar(a);
    for (const [page, id] of [['O1','pageO1'],['MCC','pageMcc'],['EXTRA','pageExtra']]) {
      document.querySelector('#pageSelector [data-app-value="'+page+'"]').click();
      assert(document.getElementById(id).classList.contains('active'),'open '+page);
      document.getElementById('btnHome').click();
      assert(!document.getElementById('pageSelector').classList.contains('hidden'),'home '+page);
    }
    await a.openStats();
    window.__sproutgReceive('update-state',{status:'available',availableVersion:'9.0.0'});
    assert(document.getElementById('newReleaseNotice')?.textContent.includes('9.0.0'),'update announcement');
    document.querySelector('#newReleaseNotice button').click();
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
    await a.openPack();
    await send({testPlacement:true});
    await checkO1();
    const gaps=await checkMccNavigation(a);
    await wait(450);
    const spinner=document.querySelector('.apiSpinner');
    assert(!document.documentElement.classList.contains('api-busy'),'unexpected busy');
    assert(!spinner.getAnimations().length,'hidden spinner running');
    document.documentElement.classList.add('api-busy','api-working');
    assert(getComputedStyle(spinner).animationName==='apiSpin','spinner while busy');
    document.documentElement.classList.remove('api-busy','api-working');
    assert(!spinner.getAnimations().length,'spinner after completed request');
    await send({ok:true,layouts,gaps,bridge:st.bridgeVersion,confirmed:q.confirmationRevision});
  }catch(e){await send({ok:false,reason:String(e).slice(0,200)})}
})();

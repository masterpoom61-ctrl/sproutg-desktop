(() => {
  'use strict';
  const listeners = new Map();
  const invoke = (op, ...args) => window.__TAURI_INTERNALS__.invoke('desktop', {
    operation: op.replace(/^sproutg:/, ''), args
  });
  const host = {
    invoke,
    send(name,...args) {invoke(name,...args).catch(error=>console.error(name,String(error)));},
    on(name,callback) {
      if (!listeners.has(name)) listeners.set(name,new Set());
      listeners.get(name).add(callback);
      return ()=>listeners.get(name)?.delete(callback);
    }
  };
  Object.defineProperty(window,'__sproutgReceive',{value:(name,value)=>{
    for (const fn of listeners.get('sproutg:'+name) || []) {
      try {fn(null,value)} catch(e){console.error(name,e)}
    }
  }});
  const expose=(name,api)=>Object.defineProperty(window,name,{value:Object.freeze(api)});
  /* LOCAL_BINDINGS */
  const drag = e=>!e.target.closest('button,input,textarea,select,a,[role=button],.bridgeBadge,.tbbtn,.winbtn') &&
    e.target.closest('.drag,.settingsShell .header,.wrap>.title,.topbar,.statsTopbar,.companyHeader');
  window.addEventListener('mousedown', e=>{
    if(e.button===0 && e.detail===1 && drag(e)) host.send('drag');
  });
  window.addEventListener('dblclick',e=>{
    if (drag(e) && window.sproutg) host.send('window-control','maximize-toggle');
  });
  window.addEventListener('keydown',e=>{
    const ctrl=e.ctrlKey||e.metaKey;
    let op,args=[];
    if(e.altKey && e.key==='Enter') {op='window-control';args=['fullscreen'];}
    else if(e.key==='F9') op='toggle-aot';
    else if(ctrl && ['+','=','-'].includes(e.key)) {op='zoom';args=[e.key==='-'?'out':'in'];}
    else if(e.key==='F5'||(ctrl && e.key.toLowerCase()==='r')) op='reload-web';
    if(op){e.preventDefault(); if(!e.repeat)host.send(op,...args);}
  },true);
  window.addEventListener('DOMContentLoaded',()=>host.send('ui-ready'),{once:true});
})();

// Injected only into the isolated Google WebView2, never into a visible app page.
(() => {
  const localTest = __SELFTEST__;
  const run = __GENERATION__;
  const childOrigin = origin => {
    try {
      const u = new URL(origin);
      return (localTest && origin === location.origin) ||
        (u.protocol === 'https:' && (u.hostname === 'script.googleusercontent.com' ||
        u.hostname.endsWith('-script.googleusercontent.com')));
    } catch {return false;}
  };
  const topOrigin = localTest ? location.origin : 'https://script.google.com';
  if (window === window.top) {
    if(location.origin !== topOrigin || (!localTest && location.pathname.replace(/^\/macros\/u\/\d+\//,'/macros/').replace(/\/$/,'') !== __DEPLOYMENT__))return;
    let frame, target;
    let rounds=0;
    const timer=setInterval(()=>{if(++rounds>10)clearInterval(timer);else challenge()},800);
    const publish = msg => window.chrome.webview.postMessage(JSON.stringify({sproutg:run, data:msg}));
    const challenge = () => frame?.postMessage({sgRelay:run,command:{
      source:'sproutg-desktop',type:'PING',bridgeNonce:run,id:run
    }},target);
    // Only the script iframe can bind, and its own HTML Service listener
    // receives a same-window, same-origin event just as in Desktop 3.0.
    window.addEventListener('message',e=>{
      if(!childOrigin(e.origin) || e.data?.sgFrom!==run || !e.source) return;
      const msg=e.data.message;
      if(msg?.source!=='sproutg-bridge')return;
      if(msg.type==='BRIDGE_READY' && !msg.bridgeNonce){
        if(!frame || frame===e.source){frame=e.source;target=e.origin;challenge()}
        return;
      }
      if(e.source!==frame || e.origin!==target || msg.bridgeNonce!==run)return;
      if(msg.type==='API_RESULT'||(msg.type==='BRIDGE_READY'&&msg.challengeId===run))
        publish(msg);
    });
    window.__sgAck=()=>clearInterval(timer);
    Object.defineProperty(window,'__sgSend',{value:message=>{
      if(frame && message.bridgeNonce===run)frame.postMessage({sgRelay:run,command:message},target);
    }});
    return;
  }
  if(!childOrigin(location.origin))return;
  const receive = e=>{
    if(e.source===window.top && e.origin===topOrigin && e.data?.sgRelay===run){
      const command=e.data.command;
      if(command?.source==='sproutg-desktop' && command.bridgeNonce===run)
        window.postMessage(command,location.origin);
    } else if (e.source===window && e.origin===location.origin && e.data?.source==='sproutg-bridge') {
      window.top.postMessage({sgFrom:run,message:e.data},topOrigin);
    }
  };
  // HTML Service can replace the initial document with document.open().
  // That removes window listeners, even though the same frame stays alive.
  // Watch only the document root. Reusing the callback avoids duplicate calls.
  const bind = () => window.addEventListener('message', receive);
  bind();
  new MutationObserver(bind).observe(document, {childList:true});
})();

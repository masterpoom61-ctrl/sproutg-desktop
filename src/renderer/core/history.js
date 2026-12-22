(() => {
  'use strict';
  // Horizontal colour bands inside the country code, including local aliases.
  const colours = {r:'#ef3849',w:'#fff',b:'#3581ed',g:'#12ad70',y:'#ffda35',k:'#20242d',o:'#ff922d',c:'#4ecdec',m:'#b52444'};
  const flags = {};
  for(const [bands,codes] of Object.entries({
    wgr:'BG',rrg:'BY',rwb:'HR NL LU PY',rbw:'RS',ryr:'ES SP ME KG MK VN CN',
    wbr:'RU SK SI CZ',rwr:'AT CA PE CH',wr:'PL JP',rww:'TR SG',rw:'ID MC',
    mwm:'LV',ygr:'LT',bkw:'EE',by:'UA',kry:'DE',kyr:'BE',bwr:'FR IS',
    gwr:'IT MX IR',gwo:'IE',rwg:'HU',rwbwr:'TH',byr:'RO MD TD',bwy:'BA',
    rkr:'AL',bwyw:'UY',bwb:'GR IL',wbw:'FI',bwyb:'SE',rbr:'NO KH',rwrw:'DK GE',
    bwrwb:'GB UK AU NZ',rwbw:'US',gr:'PT',cy:'KZ',cwg:'UZ',brg:'AZ',
    rbo:'AM',owg:'IN',ygb:'BR',cwc:'AR',ybr:'CO VE EC',grg:'BD',gw:'PK SA',
    rkwg:'AE PS KW',rwk:'EG IQ YE',rwgk:'JO',gwrw:'OM',rgr:'MA',wrw:'MT',
    ykw:'BN',brwy:'PH',kgy:'JM',ryg:'BO',ywg:'CY',gwg:'NG',
    rby:'MN',bwyby:'XK',brwyb:'MY',brwyw:'TW',rwbk:'KR',rwrr:'HK',
    rwyg:'TJ',gwrgy:'TM',rwgw:'MV',brwr:'NP',
    rgw:'LB',wrwr:'BH',wm:'QA',rkw:'SY',rkg:'AF',
    gby:'RW',grw:'DZ',krgy:'KE',rwkg:'SD',gyk:'TZ',gybr:'ZW',
    gyrg:'SN',yrg:'ET',gyrk:'GH',owgw:'CI',gwyb:'SL',grby:'ZA',
    bwbw:'HN',bwrwbw:'CR',bwg:'GT',
    rwbr:'PA',bwbr:'CU',rwbwrw:'DO',wby:'SM',yw:'VA',bry:'AD',rbyr:'LI'
  })){
    for(const code of codes.split(' ')) flags[code]=bands;
  }

  function nameParts(name){
    const match=/(?:^|[\s_-])([A-Z]{2})$/i.exec(name);
    const bands=match && flags[match[1].toUpperCase()];
    if(!bands) return [name];
    const stops=[...bands].map((c,i)=>colours[c]+' '+100*i/bands.length+'% '+100*(i+1)/bands.length+'%');
    return [name.slice(0,-2), name.slice(-2), 'linear-gradient(180deg,'+stops.join(',')+')'];
  }

  function create(scope, handlers){
    const key='o1:history:v1:'+scope;
    let profiles=[], groups=[];
    try{
      const data=scope && JSON.parse(localStorage.getItem(key));
      if(Array.isArray(data?.profiles)) profiles=data.profiles.filter(p=>p?.profileName && p.row);
      if(Array.isArray(data?.groups)) groups=data.groups.filter(g=>g?.items?.length && g.nav);
    }catch{}
    function save(){
      if(!scope) return;
      try{ localStorage.setItem(key,JSON.stringify({profiles,groups})); }catch{}
    }
    function visit(profile){
      const profileName=String(profile?.profileName || '').trim();
      if(!profileName || !profile.row || profile.__loading) return;
      const changed=profiles[0]?.profileName!==profileName;
      profiles=profiles.filter(x=>x.profileName!==profileName);
      profiles.unshift({profileName,row:profile.row,lastUsed:Date.now()});
      profiles.length=Math.min(60,profiles.length);
      save();
      return changed;
    }
    function group(items,{label,stage,key}){
      const signature=JSON.stringify(items.map(x=>x.profileName || x.row));
      groups=groups.filter(g=>g.nav.label!==label || JSON.stringify(g.items.map(x=>x.profileName || x.row))!==signature);
      groups.unshift({nav:{label,stage,key},items:items.map(({profileName,row})=>({profileName,row})),lastUsed:Date.now()});
      groups.length=Math.min(10,groups.length);
      save();
    }
    const panel=document.getElementById('profileHistory');
    const element=(tag,cls,value)=>{
      const el=document.createElement(tag);
      el.className=cls;
      el.textContent=value;
      return el;
    };
    function section(title,list,open,active){
      if(!list.length) return;
      panel.append(element('div','historyHeading',title));
      const body=document.createElement('div');
      body.className='historyList';
      for(const entry of list){
        const button=document.createElement('button');
        button.type='button';
        const [name,code,gradient]=entry.nav
          ? [entry.nav.label.replace(/^Основной фильтр → /,'')+' · '+entry.items.length]
          : nameParts(entry.profileName);
        if(entry.profileName && entry.profileName===active) button.setAttribute('aria-current','true');
        button.append(element('span','historyName',name));
        if(code){
          const badge=element('span','historyCode',code);
          badge.style.backgroundImage=gradient;
          button.append(badge);
        }
        const used=new Date(entry.lastUsed);
        const valid=entry.lastUsed>0 && Number.isFinite(+used);
        const stamp=valid ? used.toLocaleString('ru-RU',{day:'2-digit',month:'2-digit',hour:'2-digit',minute:'2-digit'}) : '—';
        button.append(element('time','',stamp));
        button.title=(entry.nav ? entry.items.map(x=>x.profileName).join(', ') : entry.profileName)
          +(valid ? '\nПоследнее использование · '+used.toLocaleString('ru-RU') : '');
        button.onclick=()=>{panel.hidePopover();open(entry);};
        body.append(button);
      }
      panel.append(body);
    }
    for(const [page,id] of [['O1','o1History'],['MCC','mccProfileTabsSelect']]){
      const trigger=document.getElementById(id);
      let closing=false;
      trigger.onpointerdown=()=>{closing=panel.matches(':popover-open');};
      trigger.onclick=event=>{
        if(panel.matches(':popover-open') || (event.detail && closing)){
          closing=false;
          panel.hidePopover();
          return;
        }
        panel.replaceChildren();
        const o1=page==='O1';
        const list=o1 ? profiles : [...handlers.mcc()].sort((a,b)=>b.lastUsed-a.lastUsed);
        section('Профили · последнее использование',list,o1?handlers.openO1:handlers.openMcc,handlers.active(page));
        if(o1) section('Группы вкладок',groups,handlers.openGroup);
        if(!panel.childElementCount) panel.append(element('div','historyHeading','История пока пуста'));
        panel.showPopover({source:trigger});
        const rect=trigger.getBoundingClientRect();
        panel.style.left=Math.max(6,Math.min(innerWidth-panel.offsetWidth-6,rect.right-panel.offsetWidth+45))+'px';
        panel.style.top=rect.bottom+5+'px';
        panel.scrollTop=0;
        trigger.setAttribute('aria-expanded','true');
      };
      panel.addEventListener('toggle',()=>{if(!panel.matches(':popover-open')) trigger.setAttribute('aria-expanded','false');});
    }
    window.addEventListener('resize',()=>panel.hidePopover());
    return {visit,group,has:name=>profiles.some(p=>p.profileName===name)};
  }
  window.SproutHistory={create,nameParts};
})();

const endpoint='http://127.0.0.1:47839/v1/sync';
let running=false, timer=null, dirty=false;
const previous=new Map();
async function connection(){
  let {token,client,since,acks}=await chrome.storage.local.get(['token','client','since','acks']);
  if(!token)return null;
  if(!client){client=crypto.randomUUID();await chrome.storage.local.set({client})}
  return {token,client,since:since||Date.now(),acks:acks||[]};
}
async function sync(){
  if(running){dirty=true;return}running=true;let active=false;
  try{
    const s=await connection();if(!s)return;
    const [current,recent,notice]=await Promise.all([
      chrome.downloads.search({state:'in_progress',orderBy:['-startTime'],limit:25}),
      chrome.downloads.search({startedAfter:new Date(Math.max(s.since,Date.now()-86400000)).toISOString(),orderBy:['-startTime'],limit:15}),
      chrome.storage.local.get('error')
    ]);
    const all=[...new Map([...current,...recent].filter(d=>!d.incognito &&
      (d.danger==='safe'||d.danger==='accepted'||d.danger==='allowlistedByPolicy'||d.danger==='deepScannedSafe')).map(d=>[d.id,d])).values()].slice(0,30);
    const now=Date.now();
    const items=all.map(d=>{
      const last=previous.get(d.id);
      let speed=last?.speed||0;
      if(!last||now-last.at>=700){
        speed=last?Math.max(0,Math.round((d.bytesReceived-last.size)*1000/(now-last.at))):0;
        previous.set(d.id,{at:now,size:d.bytesReceived,speed});
      }
      if(d.state==='in_progress'||d.canResume)active=true;
      return {id:d.id,name:d.filename.split(/[\\/]/).pop()||'下载文件',path:d.state==='complete'?d.filename:'',
        state:d.state,paused:d.paused,resumable:d.canResume,received:Math.max(0,d.bytesReceived),total:d.totalBytes,
        speed,eta:d.estimatedEndTime?Math.max(0,Math.round((Date.parse(d.estimatedEndTime)-now)/1000)):(speed&&d.totalBytes>0?Math.round((d.totalBytes-d.bytesReceived)/speed):0)};
    });
    for(const id of previous.keys())if(!all.some(d=>d.id===id))previous.delete(id);
    const response=await fetch(endpoint,{method:'POST',headers:{'Content-Type':'application/json','Authorization':'Bearer '+s.token},
      body:JSON.stringify({client:s.client,browser:/Edg\//.test(navigator.userAgent)?'Microsoft Edge':'Chrome / Chromium',items,ack:s.acks,error:notice.error||''}),
      signal:AbortSignal.timeout(3000)});
    if(!response.ok)throw Error('岛仔未接受连接');
    const {actions}=await response.json();const acks=[];let error='';
    for(const a of actions){
      if(!all.some(d=>d.id===a.id)||!['pause','resume','cancel'].includes(a.action))continue;
      try{await chrome.downloads[a.action](a.id)}catch(e){error=(e.message||'浏览器操作失败').slice(0,240)}
      acks.push(a.seq);
    }
    await chrome.storage.local.set({acks,error});if(acks.length)dirty=true;
    return true;
  }catch{return false}
  finally{running=false;clearTimeout(timer);if(dirty||active){timer=setTimeout(sync,dirty?100:1500)}dirty=false}
}
chrome.runtime.onInstalled.addListener(()=>{chrome.alarms.create('sync',{periodInMinutes:0.5});sync()});
chrome.runtime.onStartup.addListener(()=>{chrome.alarms.create('sync',{periodInMinutes:0.5});sync()});
chrome.alarms.onAlarm.addListener(a=>{if(a.name==='sync')sync()});
chrome.downloads.onCreated.addListener(()=>sync());
chrome.downloads.onChanged.addListener(()=>sync());
chrome.downloads.onErased.addListener(()=>sync());
chrome.runtime.onMessage.addListener((msg,sender,respond)=>{
  if(sender.id!==chrome.runtime.id)return;
  (async()=>{
    if(msg.type==='pair' && /^[\w-]{32}$/.test(msg.token)){
      await chrome.storage.local.set({token:msg.token,since:Date.now(),acks:[],error:''});
      chrome.alarms.create('sync',{periodInMinutes:0.5});return {ok:!!(await sync())};
    }
    if(msg.type==='disconnect'){await chrome.storage.local.remove(['token','client','since','acks','error']);return {ok:true}}
    return {ok:false};
  })().then(respond,()=>respond({ok:false}));return true;
});

const result=document.querySelector('#result');
chrome.storage.local.get('token').then(s=>{result.textContent=s.token?'已保存配对':'尚未配对'});
document.querySelector('form').onsubmit=async e=>{
  e.preventDefault();const token=document.querySelector('#token').value.trim();
  if(!/^[\w-]{32}$/.test(token)){result.textContent='配对码格式错误';return}
  const reply=await chrome.runtime.sendMessage({type:'pair',token});
  result.textContent=reply?.ok?'已连接岛仔':'连接失败，请检查岛仔是否运行、配对码是否正确';
};
document.querySelector('#disconnect').onclick=async()=>{await chrome.runtime.sendMessage({type:'disconnect'});result.textContent='已断开'};

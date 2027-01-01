// Gizli penceredeki sayfayı izler: durum değişimleri, mesajlar, sayfanın yavaşlatılıp yavaşlatılmadığı.
let page;
for (let i = 0; i < 90 && !page; i++) {
  try { page = (await (await fetch('http://127.0.0.1:9333/json')).json()).find((x) => x.type === 'page' && /^http:\/\/127\.0\.0\.1/.test(x.url)); } catch { /* daha açılmadı */ }
  if (!page) await new Promise((r) => setTimeout(r, 1000));
}
if (!page) { console.log('SAYFA bulunamadı'); process.exit(1); }
console.log('SAYFA bulundu', page.title);
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => { ws.onopen = r; }); let n = 0; const wait = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); wait.get(d.id)?.(d.result?.result?.value ?? JSON.stringify(d)); };
const ev = (expression) => new Promise((r) => { wait.set(++n, r); ws.send(JSON.stringify({ id: n, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } })); });
for (let i = 0; i < 60 && (await ev(`!!window.FerideHidden`)) !== true; i++) await new Promise((r) => setTimeout(r, 500));
await ev(`(async()=>{const L=await import('/js/views/live.js');window.__t=0;setInterval(()=>window.__t++,100);window.__L=L;return 1})()`);
const t0 = Date.now(); let last = ''; let t = 0; const stamp = () => String(Math.round((Date.now() - t0) / 1000)).padStart(4);
const secs = Number(process.argv[2]);
while (Date.now() - t0 < secs * 1000) {
  const s = await ev(`JSON.stringify([document.hidden, window.__L.wakeState(), window.__L.isActive(), document.querySelector('.live')?.dataset.state||'', document.querySelector('.live-you')?.textContent||'', (document.querySelector('.live-her')?.textContent||'').slice(0,160), window.__L.wakeErrorText()])`);
  if (s !== last) { console.log(`SAYFA ${stamp()} sn ${s}`); last = s; }
  await new Promise((r) => setTimeout(r, 400));
  if (Math.floor((Date.now() - t0) / 60000) > t) { t++; const k = await ev('window.__t'); console.log(`SAYFA ${stamp()} sn zamanlayıcı ${k} kez (beklenen ~${Math.round((Date.now() - t0) / 100)})`); }
}
console.log('SAYFA mesajlar', await ev(`JSON.stringify([...document.querySelectorAll('#agentpanel .msg')].map(m=>m.className+': '+m.innerText.slice(0,200)))`)); process.exit(0);

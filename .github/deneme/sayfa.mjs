const l = await (await fetch('http://127.0.0.1:9333/json')).json();
const ws = new WebSocket(l.find((x) => x.type === 'page').webSocketDebuggerUrl);
ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression: "JSON.stringify({hidden: document.hidden, bildirim: Notification.permission, baslik: document.title})" } }));
ws.onmessage = (m) => { console.log(JSON.parse(m.data).result.result.value); process.exit(0); };

import fs from 'node:fs';
const i = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const ws = new WebSocket(`ws://127.0.0.1:${i.port}/ws?token=${i.token}&events=none`);
ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: process.argv[3], params: JSON.parse(process.argv[4] || '{}') }));
ws.onmessage = (m) => { console.log(process.argv[3], m.data.slice(0, 600)); process.exit(0); };
ws.onerror = () => { console.log('bağlanamadı'); process.exit(1); };

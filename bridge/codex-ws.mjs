// The native Rust adapter owns all Codex RPC routing. This process only
// translates one JSON object per line to one message on an explicit local WS.
import { createInterface } from 'node:readline';
const port = Number(process.env.ACP_CODEX_WS_PORT);
if (!Number.isInteger(port) || port<1 || port>65535) process.exit(1);
const socket = new WebSocket('ws://127.0.0.1:'+port);
const timer = setTimeout(()=>process.exit(1),10000);
socket.addEventListener('error',()=>process.exit(1));
socket.addEventListener('close',()=>process.exit(0));
socket.addEventListener('message',({data})=>{
  if (typeof data !== 'string' || data.length>32*1024*1024) process.exit(1);
  const msg=JSON.parse(data);
  if (!msg || typeof msg!=='object' || Array.isArray(msg)) process.exit(1);
  process.stdout.write(JSON.stringify(msg)+'\n');
});
socket.addEventListener('open',()=>{
  clearTimeout(timer);
  const lines=createInterface({input:process.stdin,crlfDelay:Infinity});
  lines.on('line',line=>{
    if (socket.readyState!==WebSocket.OPEN || socket.bufferedAmount>32*1024*1024) process.exit(1);
    socket.send(line);
  });
  lines.on('close',()=>{socket.close();setTimeout(()=>process.exit(0),300).unref();});
});

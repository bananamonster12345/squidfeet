import {Agent,request,fetch as uf} from 'undici'; import ipaddr from 'ipaddr.js'; import dns from 'node:dns'; import net from 'node:net'; import http from 'node:http';
const ok=ip=>{let a=ipaddr.parse(ip); if(a.kind()==='ipv6'&&a.isIPv4MappedAddress())a=a.toIPv4Address(); return a.range()==='unicast'};
const fake={'rebind.test':['8.8.8.8','127.0.0.1']}; let n=0; // first answer public, second private
const lookup=(h,o,cb)=>{ const done=(e,as)=>{ if(e)return cb(e); const bad=as.find(x=>!ok(x.address)); if(bad)return cb(new Error('SSRF_BLOCKED '+bad.address)); o.all?cb(null,as):cb(null,as[0].address,as[0].family)}; if(fake[h])return done(null,[{address:fake[h][Math.min(n++,1)],family:4}]); dns.lookup(h,{all:true},done)};
const agent=new Agent({connect:{lookup,timeout:1500}});
const guarded=async u=>{const h=new URL(u).hostname.replace(/^\[|\]$/g,''); if(net.isIP(h)&&!ok(h))throw new Error('SSRF_BLOCKED literal '+h); return request(u,{dispatcher:agent})};
const s=http.createServer((q,r)=>r.end('SECRET')).listen(0); await new Promise(r=>s.once('listening',r)); const p=s.address().port;
for(const u of [`http://127.0.0.1:${p}/`,`http://2130706433:${p}/`,`http://0x7f.1:${p}/`,`http://[::1]:${p}/`,`http://[::ffff:127.0.0.1]:${p}/`,`http://localhost:${p}/`,'http://169.254.169.254/latest/meta-data/','http://10.0.0.1/','http://100.64.0.1/','http://[64:ff9b::7f00:1]/',`http://rebind.test:${p}/`,`http://rebind.test:${p}/`]){ try{const r=await guarded(u);console.log('REACHED',u,await r.body.text())}catch(e){console.log(e.message.startsWith('SSRF')?'blocked':'other  ',u,'|',e.message||e.code)} }
// lookup-only guard without the literal check
try{const r=await request(`http://127.0.0.1:${p}/`,{dispatcher:agent});console.log('lookup-only guard, literal IP -> REACHED',await r.body.text())}catch(e){console.log('lookup-only blocked',e.message)}
process.exit(0)

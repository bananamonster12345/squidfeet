import {PgBoss} from 'pg-boss'; import pg from 'pg'; import fs from 'node:fs';
const url='postgres://spike:spike@localhost/spike'; const pool=new pg.Pool({connectionString:url});
const boss=new PgBoss({connectionString:url,superviseIntervalSeconds:1,maintenanceIntervalSeconds:1,monitorIntervalSeconds:1}); boss.on('error',e=>console.error('E',e.message)); await boss.start();
const next={a:'b',b:'c',c:null};
await boss.work('step',{pollingIntervalSeconds:0.5},async([job])=>{
  const {run,node}=job.data;
  fs.appendFileSync('effects.log',`${node}\n`);                       // the external side effect
  if(node==='b' && process.env.CRASH) process.kill(process.pid,'SIGKILL'); // dies after effect, before commit
  const c=await pool.connect();
  try{ await c.query('begin');
    const r=await c.query(`update step_run set status='ok',attempt=attempt+1 where run=$1 and node=$2 and status<>'ok'`,[run,node]);
    if(r.rowCount && next[node]){ await c.query(`insert into step_run values($1,$2,'pending',0) on conflict do nothing`,[run,next[node]]);
      await boss.send('step',{run,node:next[node]},{db:{executeSql:(t,v)=>c.query(t,v)},retryLimit:5,retryDelay:0,expireInSeconds:3}); }
    await c.query('commit'); }catch(e){await c.query('rollback');throw e}finally{c.release()}
});

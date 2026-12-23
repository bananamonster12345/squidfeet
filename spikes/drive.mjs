import {PgBoss} from 'pg-boss'; import pg from 'pg'; import {spawn} from 'node:child_process'; import fs from 'node:fs';
const url='postgres://spike:spike@localhost/spike'; const pool=new pg.Pool({connectionString:url}); fs.rmSync('effects.log',{force:true});
const boss=new PgBoss(url); await boss.start(); await boss.createQueue('step').catch(()=>{}); await pool.query('drop table if exists step_run; create table step_run(run int,node text,status text,attempt int,primary key(run,node))');
// 1 atomicity: rolled-back tx must leave no job
const c=await pool.connect(); await c.query('begin'); await c.query(`insert into step_run values(99,'a','pending',0)`); await boss.send('step',{run:99,node:'a'},{db:{executeSql:(t,v)=>c.query(t,v)}}); await c.query('rollback'); c.release();
const q=await pool.query(`select count(*)::int n from pgboss.job where name='step'`); console.log('jobs after rollback:',q.rows[0].n);
await pool.query(`insert into step_run values(1,'a','pending',0)`); await boss.send('step',{run:1,node:'a'},{retryLimit:5,expireInSeconds:3});
const w1=spawn('node',['worker.mjs'],{env:{...process.env,CRASH:'1'},stdio:'inherit'}); const sig=await new Promise(r=>w1.on('exit',(c,s)=>r(s))); console.log('worker 1 died:',sig, JSON.stringify((await pool.query('select node,status from step_run order by node')).rows));
const t=Date.now(); const w2=spawn('node',['worker.mjs'],{stdio:'inherit'});
while(Date.now()-t<45000){ const r=await pool.query(`select count(*)::int n from step_run where status='ok'`); if(r.rows[0].n===3)break; await new Promise(r=>setTimeout(r,300)); }
console.log('recovered after s:',(Date.now()-t)/1000, JSON.stringify((await pool.query('select node,status,attempt from step_run order by node')).rows)); w2.kill('SIGKILL');
const e=fs.readFileSync('effects.log','utf8').trim().split('\n'); console.log('side effects:',e.join(','));process.exit(0);

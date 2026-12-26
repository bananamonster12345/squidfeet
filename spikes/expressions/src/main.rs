use std::time::{Duration,Instant}; use serde_json::{Value,json};
fn data()->Value{json!({"steps":{"fetch":{"jobs":(0..1000).map(|i|json!({"title":format!("Job {i}"),"pay":4000+i,"city":if i%2==0{"SG"}else{"KL"}})).collect::<Vec<_>>()}},"n":json!((0..1000).collect::<Vec<_>>())})}
fn main(){let a:Vec<String>=std::env::args().collect(); let d=data(); let t=Instant::now();
 let r:Result<String,String>=match a[1].as_str(){
 "cel"=>(||{let p=cel::Program::compile(&a[2]).map_err(|e|e.to_string())?;let mut c=cel::Context::default();
   for(k,v) in d.as_object().unwrap(){c.add_variable(k.clone(),v).map_err(|e|e.to_string())?;}
   p.execute(&c).map_err(|e|e.to_string())?.json().map(|v|v.to_string()).map_err(|e|e.to_string())})(),
 "jinja"=>(||{let mut e=minijinja::Environment::new();e.set_fuel(Some(100_000));e.set_undefined_behavior(minijinja::UndefinedBehavior::Strict);
   let x=e.compile_expression(&a[2]).map_err(|e|e.to_string())?;let v=x.eval(minijinja::value::Serde(&d)).map_err(|e|e.to_string())?;<Value as serde::Deserialize>::deserialize(v).map(|v|v.to_string()).map_err(|e|e.to_string())})(),
 "jsonata"=>(||{let mut j=jsonata_rs::Context::new();j.set_time_limit(Some(Duration::from_millis(500)));j.set_max_depth(Some(200));let s=d.to_string();
   let e=jsonata_rs::Expression::parse(&a[2]).map_err(|e|e.to_string())?; let v=j.evaluate_json(&e,&s).map_err(|e|e.to_string())?; Ok(v.to_json().unwrap_or("undefined".into()))})(),
 _=>Err("?".into())};
 let s=match r{Ok(s)=>format!("ok {} bytes: {}",s.len(),s.chars().take(90).collect::<String>()),Err(e)=>format!("ERR {}",e.chars().take(110).collect::<String>())};
 let m=std::fs::read_to_string("/proc/self/status").unwrap().lines().find(|l|l.starts_with("VmHWM")).unwrap().split_whitespace().nth(1).unwrap().parse::<u64>().unwrap()/1024;
 println!("{:>5} ms {:>4} MB {}",t.elapsed().as_millis(),m,s);}

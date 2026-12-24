import subprocess
T=[
("filter+map",{"cel":'steps.fetch.jobs.filter(j, j.city=="SG" && j.pay>4900).map(j, j.title)',"jinja":'steps.fetch.jobs|selectattr("city","eq","SG")|selectattr("pay","gt",4900)|map(attribute="title")|list',"jsonata":'steps.fetch.jobs[city="SG" and pay>4900].title'}),
("build objects",{"cel":'steps.fetch.jobs.map(j, {"t":j.title,"yearly":j.pay*12})',"jinja":'steps.fetch.jobs|map(attribute="title")|list',"jsonata":'steps.fetch.jobs.{"t":title,"yearly":pay*12}'}),
("sort+sum",{"cel":'steps.fetch.jobs.map(j,j.pay).sum()',"jinja":'(steps.fetch.jobs|sort(attribute="pay",reverse=true)|first).title ~ " " ~ (steps.fetch.jobs|sum(attribute="pay"))',"jsonata":'$sum(steps.fetch.jobs.pay)'}),
("missing key",{"cel":'steps.nope.x',"jinja":'steps.nope.x',"jsonata":'steps.nope.x'}),
("cubic loop",{"cel":'n.map(a, n.map(b, n.map(c, a*b*c)))',"jinja":'[n,n,n]|map("batch",1)|map("list")|list',"jsonata":'n.($a:=$; $$.n.($b:=$; $$.n.($a*$b*$)))'}),
("endless recursion",{"jsonata":'($f:=function($x){$f($x+1)}; $f(1))'}),
("tail recursion+grow",{"jsonata":'($f:=function($x){$f($x & $x)}; $f("aaaaaaaa"))'}),
("string bomb",{"cel":'n.map(a, n.map(b, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"+string(a)+string(b)))',"jinja":'"a"*2000000000',"jsonata":'$pad("a",2000000000)'}),
("list bomb",{"jinja":'range(99999999)|list',"jsonata":'[1..9999999]'}),
("format bomb",{"jinja":'"%1999999999s"|format("a")',"jsonata":'$join([1..9999999].($pad("x",1000)))'}),
("indent/replace bomb",{"jinja":'(("a"*30000)|replace("a","b"*30000))|length'}),
("deep parens",{"cel":'('*20000+'1'+')'*20000,"jinja":'('*20000+'1'+')'*20000,"jsonata":'('*20000+'1'+')'*20000}),
("deep brackets",{"cel":'['*20000+']'*20000,"jinja":'['*20000+']'*20000,"jsonata":'['*20000+']'*20000}),
("regex",{"cel":'("a"+"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!").matches("^(a+)+$")',"jsonata":'$match("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!",/^(a+)+$/)'}),
("prototype",{"jinja":'"".__class__.__mro__',"jsonata":'{"__proto__":{"x":1}}.x'}),
("overflow",{"cel":'9223372036854775807+1',"jinja":'9223372036854775807+1',"jsonata":'9223372036854775807+1'}),
]
for name,ex in T:
    print('==',name)
    for l,e in ex.items():
        try:
            r=subprocess.run(['bash','-c','ulimit -v 3000000; exec "$@"','x','target/release/spike',l,e],capture_output=True,text=True,timeout=4)
            o=r.stdout.strip() or f'CRASH exit {r.returncode} {r.stderr.strip()[:110]!r}'
        except subprocess.TimeoutExpired: o='NOT STOPPED after 4 s'
        print(f'  {l:8}{o}')

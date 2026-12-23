import json,os,sys,collections
c=collections.defaultdict(list)
for r,d,f in os.walk(sys.argv[1]):
    if 'package.json' in f and os.path.basename(os.path.dirname(r)) in ('node_modules',) or ('package.json' in f and os.path.basename(os.path.dirname(os.path.dirname(r)))=='node_modules' and os.path.basename(os.path.dirname(r)).startswith('@')):
        try:p=json.load(open(r+'/package.json'))
        except Exception:continue
        if 'name' not in p or 'version' not in p: continue
        l=p.get('license') or p.get('licenses') or 'NONE'
        if isinstance(l,dict): l=l.get('type')
        if isinstance(l,list): l=' OR '.join(x.get('type','?') if isinstance(x,dict) else str(x) for x in l)
        c[l].append(p['name']+'@'+p['version'])
for k,v in sorted(c.items(),key=lambda x:-len(x[1])): print(len(v),k,'' if len(v)>12 else v)

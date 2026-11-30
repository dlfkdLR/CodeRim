"""Replay public/candidate fields and sequential mutations, preserving exact rendered UTF-8."""
import argparse, hashlib, json, random, statistics, subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('host',type=Path);p.add_argument('output',type=Path);a=p.parse_args()
randomizer=random.Random(721149)
ids=['codex','claude','é','e\u0301','Å','A\u030a','👩‍💻','\0','', '한글','한글','ID','id','xß','xSS']
def make(n,providers,tasks,late=False):
    dev=[dict(id='d'+str(i),name='Computer '+str(i),platform='macOS',online=i%3!=2,lastSeen=123) for i in range(n)]
    cat=[dict(id='provider-'+str(i),name='Source '+str(i)) for i in range(providers)]
    found=[dict(id='focus-'+str(i),name='Device '+str(i),state='ready',windows=[dict(name='Week',remainingPercent=22)],todayTokens=4,localState='ready') for i in range(min(2,providers))]
    ss=[dict(providerID='provider-'+str(max(0,providers-i-1) if late else i),phase='waiting') for i in range(tasks)]
    for row in ss:row['title']='Owned'
    return dict(devices=dev,providers=cat,state=dict(connection='connected',updatedAt=123,staleAt=8000000000,providers=found,sessions=ss,workingCount=1,waitingCount=1,additionalSessionCount=0,unavailableCount=0))
matrix=[make(*v) for v in [(0,0,0),(1,2,0),(2,2,2),(2,100,2),(16,100,2,True),(16,100,1,True)]]
cases=list(matrix)
for _ in range(850):
    x=make(randomizer.choice([0,1,2,8,16]),randomizer.choice([0,1,2,20,100]),randomizer.choice([0,1,2,8]))
    for dev in x['devices']:dev['online']=randomizer.choice([False,False,True])
    for opt in x['providers']:
        opt['id']=randomizer.choice(ids);opt['name']=randomizer.choice(ids)
    s=x['state']
    for key in ('workingCount','waitingCount','additionalSessionCount'):s[key]=randomizer.choice([-3,0,1,2,8])
    for item in s['providers']:
        item['id']=randomizer.choice(ids);item['name']=randomizer.choice(ids)
        item['windows']=randomizer.choice([[],item['windows']]);item['todayTokens']=randomizer.choice([None,0,10])
        item['state']=randomizer.choice(['ready','partial','stale','needsAuth','unknown']);item['localState']=randomizer.choice(['ready','partial','stale',''])
    for task in s['sessions']:task['providerID']=randomizer.choice(ids)
    cases.append(x)
def call(arch,side,f,measure=False):
    prog=a.host/(arch+'-'+side)/'driver'
    return subprocess.check_output([str(prog)]+(['--measure'] if measure else []),input=json.dumps(f).encode())
results={};cost={};sides=['public','previous','candidate','legacy']
for arch in ['arm64','x86_64']:
    outputs={s:call(arch,s,cases) for s in sides}
    for s in sides:assert outputs[s]==outputs['public'],(arch,s)
    results[arch]=hashlib.sha256(outputs['public']).hexdigest()
    samples={s:[] for s in sides}
    for iteration in range(5):
        order=sides[iteration%4:]+sides[:iteration%4]
        if iteration%2:order.reverse()
        for side in order:samples[side].append(json.loads(call(arch,side,matrix,True)))
    cost[arch]={s:[[round(statistics.median(v[i]['timings'][j]['nanosecondsPerSnapshot'] for v in samples[s]),2) for j in range(3)] for i in range(len(matrix))] for s in sides}
    for i in range(len(matrix)):
        for j in range(3):assert len({samples[s][0][i]['timings'][j]['checksum'] for s in sides})==1
summary={'inputSnapshots':len(cases),'outputsPerVariant':4*len(cases),'matrix':[[len(x['devices']),len(x['providers']),len(x['state']['sessions'])] for x in matrix],'readsPerSnapshot':[1,3,12],'sha256ByArch':results,'fiveSampleMedianNanosecondsPerSnapshot':cost}
a.output.write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps({k:v for k,v in summary.items() if k!='fiveSampleMedianNanosecondsPerSnapshot'}))

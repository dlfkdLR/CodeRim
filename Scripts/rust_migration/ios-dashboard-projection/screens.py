"""Compare complete test attachments and ordered accessibility records, with original PNGs retained."""
import argparse,json,sys,tempfile
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'ui_comparison'))
from pixels import difference
p=argparse.ArgumentParser();p.add_argument('reference',type=Path);p.add_argument('candidate',type=Path);p.add_argument('decoder',type=Path);p.add_argument('output',type=Path);a=p.parse_args()
def files(directory):
    runs=json.loads((directory/'manifest.json').read_text())
    return {item['suggestedHumanReadableName'].split('_')[0]+Path(item['exportedFileName']).suffix:directory/item['exportedFileName'] for run in runs for item in run['attachments']}
before,after=files(a.reference),files(a.candidate)
result={}
with tempfile.TemporaryDirectory() as scratch:
    for filename in sorted(before.keys() & after.keys()):
        name=filename.removesuffix('.png')
        tree=name+'-accessibility.json'
        if name==filename or tree not in before or tree not in after:continue
        old,new=[json.loads(group[tree].read_text()) for group in (before,after)]
        result[name]={'pixels':difference(str(a.decoder),before[filename],after[filename],Path(scratch)/'pixels'),
                      'oldElements':len(old),'newElements':len(new),'axEqual':old==new,
                      'differentRows':[[i,x,y] for i,(x,y) in enumerate(zip(old,new)) if x!=y],
                      'releasedImage':str(before[filename]),'candidateImage':str(after[filename])}
assert result
a.output.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n')

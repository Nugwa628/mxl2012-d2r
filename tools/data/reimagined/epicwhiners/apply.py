"""Stage lighting profiles on a clean sprite-scene build, resolving each map's own biome/vis."""
import argparse
import json
from pathlib import Path
d=Path(__file__).resolve().parent
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--profiles',type=Path,default=d/'profile.json')
parser.add_argument('--scene-root',type=Path,required=True)
parser.add_argument('--asset-root',type=Path,required=True)
parser.add_argument('--out',type=Path,required=True)
args=parser.parse_args()
if args.out.resolve() in {args.scene_root.resolve(),args.asset_root.resolve()}:
 parser.error('Supply a separate output root so repeated builds start from the original lights.')
def write(rel,obj):
 path=args.out/rel;path.parent.mkdir(parents=True,exist_ok=True);path.write_text(json.dumps(obj,separators=(',',':')))
for name,v in json.loads(args.profiles.read_text()).items():
 scene,=(args.scene_root/'hd/env/preset').rglob(name+'.json')
 s=json.loads(scene.read_text());biome=Path(s['biomeFilename']).relative_to('data')
 if biome.stem!='mxl2012_classic_'+name:raise ValueError(f'{name} needs its own biome')
 b=json.loads((args.asset_root/biome).read_text())
 vis,={Path(row['visualDataFilename']).relative_to('data') for row in b['visualDataFilenames']}
 if vis.stem!=biome.stem:raise ValueError(f'{name} needs its own vis')
 vis_source=args.scene_root/vis
 vf=json.loads((vis_source if vis_source.is_file() else args.asset_root/vis).read_text())
 key,=[c for e in vf['entities'] if e['name']=='global_key_light' for c in e['components'] if c['type']=='DirectionalLightDefinitionComponent']
 key.update(color=dict(zip('xyz',v['key'])),power=v['power'])
 n=0
 for e in s['entities']:
  for c in e['components']:
   if c['type']=='PointLightDefinitionComponent':
    n+=1;c['power']*=v['lamp_power_scale'];c['radius']*=v['radius_scale'];c['color']={k:1-v['lamp_saturation']*(1-x) for k,x in c['color'].items()}
 write(vis,vf);write(scene.relative_to(args.scene_root),s)
 print(name,n)

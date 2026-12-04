import json,pathlib,sys
from PIL import Image
root=pathlib.Path(sys.argv[1])
rows=[]
for path in root.rglob('01*.png'):
    image=Image.open(path).convert('RGB')
    colors=image.getcolors(image.width*image.height)
    wanted={(224,240,255),(51,102,153),(226,255,226)}
    count=sum(n for n,color in colors if color in wanted)
    rows.append({'path':str(path.relative_to(root)),'width':image.width,'height':image.height,'knownFixturePixels':count})
(root/'fixture-pixels.json').write_text(json.dumps(rows,indent=2))

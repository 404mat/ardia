import json
import sys
from PIL import Image
image = Image.open(sys.argv[1]).convert('RGB')
counts = {'cyan': 0, 'red': 0, 'green': 0}
red_x = red_y = 0
for y in range(image.height):
    for x in range(image.width):
        r, g, b = image.getpixel((x, y))
        if abs(r-17) < 5 and abs(g-215) < 5 and abs(b-207) < 5:
            counts['cyan'] += 1
        if abs(r-231) < 5 and abs(g-37) < 5 and abs(b-91) < 5:
            counts['red'] += 1
            red_x += x
            red_y += y
        if abs(r-73) < 5 and abs(g-217) < 5 and abs(b-41) < 5:
            counts['green'] += 1
counts['size'] = image.size
counts['redCenter'] = [round(red_x/counts['red']), round(red_y/counts['red'])] if counts['red'] else None
print(json.dumps(counts))

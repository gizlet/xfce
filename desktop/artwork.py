"""Draw the original Alpenglow wallpaper and menu glyph. Requires Pillow 11.3.0.

SPDX-License-Identifier: CC0-1.0
Only the ready-to-use PNGs are loaded on the handheld.
"""
from pathlib import Path
from random import Random

from PIL import Image, ImageColor, ImageDraw

OUT = Path(__file__).parent / "overlay/usr/local/share/gizlet"
S = 2
W, H = 1024, 768
random = Random(1983)
image = Image.new("RGB", (W * S, H * S))
draw = ImageDraw.Draw(image)


def mix(a, b, t):
    rgb = ImageColor.getrgb
    return tuple(round(x + t * (y - x)) for x, y in zip(rgb(a), rgb(b)))


def gradient(stops):
    for (y0, a), (y1, b) in zip(stops, stops[1:]):
        for y in range(y0 * S, y1 * S):
            draw.line((0, y, W * S, y), mix(a, b, (y / S - y0) / (y1 - y0)))


def poly(color, *points):
    draw.polygon([(round(x * S), round(y * S)) for x, y in points], fill=color)


def disk(color, x, y, radius):
    draw.ellipse(tuple(round(v * S) for v in (x - radius, y - radius, x + radius, y + radius)), fill=color)


def pine(color, x, bottom, h):
    tip = bottom - h
    poly(color, (x - h * .017, bottom), (x, tip), (x + h * .018, bottom))
    for j in range(7):
        top = tip + h * .097 * j
        w = (.035 + j * .017) * h
        base = top + h * (.173 + j * .023)
        poly(color, (x, top), (x - w * .7, base - .055 * h), (x - w, base),
             (x - w * .34, base - h * .009), (x, base + h * .01),
             (x + w, base - .01 * h), (x + w * .65, base - .061 * h))


def ridge(color, points, trees=0):
    edge = []
    for (x0, y0), (x1, y1) in zip(points, points[1:]):
        for x in range(x0, x1, 3):
            y = y0 + (y1 - y0) * (x - x0) / (x1 - x0) + random.uniform(-2, 2)
            edge.append((x, y))
            if trees:
                pine(color, x, y + 3, random.uniform(trees * .25, trees))
    poly(color, *edge, points[-1], (points[-1][0], H), (points[0][0], H))


# A low, warm sun in a cool sky. Keep the top-left quiet for desktop icons.
gradient([(0, '#4eb8be'), (146, '#91d5c5'), (325, '#ffe1a4'), (510, '#ffb36a')])
disk('#ffe790', 743, 228, 103)
disk('#fff4bc', 743, 228, 94)
for x, y, width, height, color in (
    (33, 177, 241, 20, '#e9ecc7'), (139, 181, 139, 6, '#fff1cd'),
    (436, 145, 240, 16, '#e0ebca'), (517, 152, 196, 6, '#fff2c5'),
    (775, 234, 292, 25, '#ffefc3'), (832, 241, 184, 8, '#ffcf8e'),
    (508, 277, 197, 12, '#ffefc3'), (676, 284, 140, 5, '#fff4bc')):
    poly(color, *((x + a * width, y + b * height) for a, b in (
        (0, 0), (.25, -.24), (.31, -.65), (.48, -.66), (.52, -1), (.69, -.95),
        (.73, -.65), (.82, -.5), (.88, -.23), (1, 0), (.32, .13))))
for x, y, s in ((517, 219, 1.1), (561, 197, .78), (553, 237, .54), (590, 219, .46)):
    poly('#266460', *((x + a * s, y + b * s) for a, b in (
        (-15, -6), (-7, -5), (0, -1), (7, -7), (15, -8), (8, -5), (0, 3), (-7, -2))))

# Mountain faces. Slanted snowfields catch light from the right.
ridge('#deb883', [(0, 258), (72, 232), (200, 374), (324, 315), (435, 318),
                  (478, 291), (550, 355), (638, 323), (692, 358), (842, 289), (1024, 334)])
ridge('#80afa0', [(0, 272), (85, 321), (162, 247), (205, 262), (308, 168),
                  (369, 243), (392, 234), (470, 320), (515, 338), (610, 420),
                  (698, 364), (725, 376), (856, 275), (882, 282), (952, 222), (1024, 268)])
poly('#4f918b', (31, 381), (162, 247), (144, 301), (156, 297), (124, 361),
     (308, 168), (274, 246), (295, 228), (264, 305), (321, 276), (248, 397))
poly('#b1c8a1', (308, 168), (368, 243), (361, 275), (395, 311), (321, 268), (337, 302), (288, 232))
poly('#ffefc8', (213, 255), (308, 168), (369, 243), (392, 234), (434, 281),
     (389, 255), (374, 273), (318, 211), (332, 246), (295, 212), (256, 256), (267, 232))
poly('#c7ddd0', (213, 255), (308, 168), (284, 216), (295, 212), (256, 256), (267, 232))
poly('#ffefc8', (894, 272), (952, 222), (1004, 254), (959, 245), (940, 263), (942, 250))
ridge('#52988a', [(0, 246), (77, 293), (106, 292), (245, 363), (317, 337), (389, 376),
                  (450, 351), (594, 430), (706, 396), (748, 405), (915, 318), (1024, 284)], 8)
ridge('#30796f', [(0, 337), (116, 375), (155, 366), (334, 428), (457, 405), (566, 460),
                  (710, 433), (777, 441), (919, 364), (1024, 355)], 15)
ridge('#1c605c', [(0, 393), (102, 395), (200, 428), (251, 416), (402, 469), (661, 482),
                  (804, 457), (851, 440), (966, 426), (1024, 409)], 21)

# A broken reflection between two wooded headlands.
gradient([(482, '#ffdf93'), (490, '#abe1ba'), (567, '#60b6a8'), (768, '#1a7277')])
for y in range(488, 718, 2):
    x = random.uniform(0, W)
    w = random.uniform(12, 143)
    poly(random.choice(('#b6dec0', '#84c6ae', '#529d96')), (x, y), (x + w, y), (x + w * .3, y + 1.2))
    if random.random() < .64:
        x = random.gauss(743, (y - 440) * .29)
        w = random.uniform(10, 60 if y > 575 else 99)
        poly('#ffe59c' if y < 580 else '#cae3a8', (x - w, y), (x + w, y), (x, y + 2))
poly('#195753', (0, 357), (165, 448), (261, 459), (377, 496), (474, 518), (0, 518))
poly('#2e8278', (0, 518), (469, 518), (296, 527), (368, 533), (0, 566))
for x in range(0, 367, 5):
    pine('#195753', x, 468 + .10 * x, random.uniform(18, 126 - .27 * x))
poly('#174c4d', (1024, 401), (924, 474), (853, 509), (822, 513), (1024, 513))
for x in range(870, 1024, 6):
    pine('#174c4d', x, 512, random.uniform(18, x - 838))
# Copper sail and its reflection.
poly('#123e42', (566, 599), (637, 599), (622, 608), (579, 608))
poly('#ffb554', (574, 594), (606, 532), (606, 594))
poly('#fff3c2', (611, 551), (631, 594), (611, 594))
for y, w in ((611, 46), (616, 32), (621, 17), (626, 21), (631, 10)):
    poly('#fec978', (599 - w / 2, y), (599 + w / 2, y), (585, y + 2))

ridge('#164b48', [(0, 485), (177, 546), (280, 616), (386, 648), (497, 774),
                  (599, 790), (738, 690), (877, 669), (1024, 553)], 6)
for x, y, h in ((39, 569, 266), (89, 591, 195), (154, 584, 252), (208, 603, 134),
                (297, 658, 115), (846, 705, 139), (953, 694, 283), (1002, 673, 192)):
    pine('#164b48', x, y, h)
ridge('#0b3337', [(0, 570), (78, 605), (206, 659), (295, 716), (475, 783),
                  (620, 811), (827, 713), (966, 671), (1024, 633)], 12)
for x, y, h in ((12, 653, 262), (108, 669, 169), (218, 718, 111), (916, 737, 200), (1014, 688, 352)):
    pine('#0b3337', x, y, h)
image.resize((W, H), Image.Resampling.LANCZOS).save(OUT / 'alpenglow.png', optimize=True)

icon = Image.new('RGBA', (128, 128))
draw = ImageDraw.Draw(icon)
for x, y in ((8, 8), (70, 8), (8, 70), (70, 70)):
    draw.rounded_rectangle((x, y, x + 49, y + 49), 10, '#d9812e' if (x, y) == (70, 8) else '#16594c')
icon.resize((48, 48), Image.Resampling.LANCZOS).save(OUT / 'apps.png')

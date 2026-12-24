#!/usr/bin/env python3
"""Writes the Classic and Aqua versions of the Sweep icon as Icon Composer files, next to this script."""
import json, os

HERE = os.path.dirname(os.path.abspath(__file__))
CYAN = "#35d6f5"


def beat(x0, period, base, amp, rise_only=False):
    """One beat of the wave: a steep rise to the top, the notch, a slow fall back to the base."""
    s, top, n1, n2 = period / 400, base - amp, round(base - amp * .39), round(base - amp * .48)
    x = lambda v: round(x0 + v * s)
    rise = f"C{x(48)} {base} {x(68)} {top} {x(120)} {top}"
    if rise_only:
        return rise
    return rise + (f"C{x(168)} {top} {x(178)} {n1} {x(228)} {n1}C{x(253)} {n1} {x(263)} {n2} {x(288)} {n2}"
                   f"C{x(338)} {n2} {x(358)} {base} {x(400)} {base}")


TRACE = "M-40 660" + beat(-40, 340, 660, 330) + beat(300, 340, 660, 330) + beat(640, 340, 660, 330, True)
POINT = (742, 330)


def svg(body):
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">{body}</svg>\n'


def write_icon(name, fill, groups, assets):
    """Baked art: every group has Icon Composer's glass, shadow and highlight switched off."""
    folder = os.path.join(HERE, name + ".icon")
    os.makedirs(os.path.join(folder, "Assets"), exist_ok=True)
    for file, body in assets.items():
        with open(os.path.join(folder, "Assets", file), "w") as out:
            out.write(svg(body))
    document = {
        "fill": fill,
        "groups": [{
            "name": group,
            "layers": [{"image-name": file, "name": file[:-4], "glass": False} for file in files],
            "shadow": {"kind": "none", "opacity": 0.5},
            "translucency": {"enabled": False, "value": 0},
            "specular": False,
        } for group, files in groups],
        "supported-platforms": {"squares": "shared"},
    }
    with open(os.path.join(folder, "icon.json"), "w") as out:
        json.dump(document, out, indent=2)


def classic():
    """A Platinum tile with a sunken screen, drawn on a 32-pixel grid. The tail fades by dithering."""
    grid = [[None] * 32 for _ in range(32)]

    def rect(x, y, w, h, c):
        for j in range(y, y + h):
            for i in range(x, x + w):
                grid[j][i] = c

    def line(x0, y0, x1, y1, paint):
        dx, dy, sx, sy = abs(x1 - x0), -abs(y1 - y0), (1 if x0 < x1 else -1), (1 if y0 < y1 else -1)
        e = dx + dy
        while True:
            paint(x0, y0)
            if (x0, y0) == (x1, y1):
                return
            e2 = 2 * e
            if e2 >= dy:
                e += dy; x0 += sx
            if e2 <= dx:
                e += dx; y0 += sy

    rect(3, 5, 27, 23, "#fff"); rect(2, 4, 27, 23, "#000"); rect(3, 5, 25, 21, "#06141c")
    for y in range(8, 25, 4):
        for x in range(6, 27, 4):
            grid[y][x] = "#0f4050"

    def paint(x, y):
        for d in (0, 1):
            if x < 9:
                if (x + y + d) % 2 == 0:
                    grid[y + d][x] = "#177a90"
            else:
                grid[y + d][x] = "#1c9bb5" if x < 15 else "#33ddff"

    wave = [(3, 19), (5, 19), (7, 10), (9, 16), (10, 15), (12, 19), (14, 19), (16, 10), (18, 16), (19, 15), (21, 19), (22, 19), (24, 9)]
    for a, b in zip(wave, wave[1:]):
        line(*a, *b, paint)
    rect(23, 6, 3, 5, "#88e8ff"); rect(22, 7, 5, 3, "#88e8ff"); rect(23, 7, 3, 3, "#fff")

    rects = ""
    for y, row in enumerate(grid):
        x = 0
        while x < 32:
            end = x + 1
            while end < 32 and row[end] == row[x]:
                end += 1
            if row[x]:
                # Each run overlaps its neighbours a little, or the renderer leaves hairlines between pixels.
                rects += f'<rect x="{x}" y="{y}" width="{end - x + .06}" height="1.06" fill="{row[x]}"/>'
            x = end
    write_icon("SpO2-Classic", {"solid": "srgb:0.86667,0.86667,0.86667,1.00000"},
               [("Screen", ["screen.svg"]), ("Bevel", ["bevel.svg"])], {
        "screen.svg": f'<g transform="translate(96 96) scale(26)" shape-rendering="crispEdges">{rects}</g>',
        # Lit along the top and left, shaded along the bottom and right.
        "bevel.svg": '<path fill="#fff" d="M0 0H1024V1024H0Z"/><rect x="28" y="28" width="1024" height="1024" rx="230" fill="#888"/>'
                     '<rect x="28" y="28" width="968" height="968" rx="202" fill="#ddd"/>',
    })


def aqua():
    """A glass tube with a chrome rim: glow, gel point and gloss are all painted in, as Aqua icons were."""
    tail = lambda id, end: (f'<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="620" y2="0">'
                            f'<stop offset="0" stop-color="{CYAN}" stop-opacity=".12"/><stop offset="1" stop-color="{end}"/></linearGradient>')
    stroke = lambda width, opacity, paint: (f'<path d="{TRACE}" fill="none" stroke="{paint}" stroke-width="{width}" opacity="{opacity}" '
                                            'stroke-linecap="round" stroke-linejoin="round"/>')
    px, py = POINT
    write_icon("SpO2-Aqua", {
        "linear-gradient": ["srgb:0.07059,0.20000,0.25098,1.00000", "srgb:0.01176,0.03529,0.05098,1.00000"],
        "orientation": {"start": {"x": 0.5, "y": 0}, "stop": {"x": 0.5, "y": 1}},
    }, [("Glass", ["rim.svg", "gloss.svg"]), ("Point", ["point.svg"]), ("Trace", ["trace.svg", "glow.svg"]), ("Grid", ["grid.svg"])], {
        "rim.svg": '<defs><linearGradient id="chrome" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fdfdfe"/>'
                   '<stop offset=".5" stop-color="#8f99a4"/><stop offset="1" stop-color="#eef1f4"/></linearGradient></defs>'
                   '<rect x="0" y="0" width="1024" height="1024" rx="230" fill="none" stroke="url(#chrome)" stroke-width="64"/>',
        "gloss.svg": '<defs><linearGradient id="gloss" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".34"/>'
                     '<stop offset="1" stop-color="#fff" stop-opacity=".03"/></linearGradient></defs>'
                     '<ellipse cx="512" cy="60" rx="720" ry="400" fill="url(#gloss)"/>',
        "point.svg": f'<defs><radialGradient id="halo"><stop offset="0" stop-color="{CYAN}" stop-opacity=".75"/>'
                     f'<stop offset=".45" stop-color="{CYAN}" stop-opacity=".25"/><stop offset="1" stop-color="{CYAN}" stop-opacity="0"/></radialGradient>'
                     '<radialGradient id="gel" cx=".42" cy=".7" r=".7"><stop offset="0" stop-color="#e8fbff"/><stop offset=".5" stop-color="#5fdcf6"/>'
                     '<stop offset="1" stop-color="#0f86a8"/></radialGradient>'
                     '<linearGradient id="shine" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".95"/>'
                     '<stop offset="1" stop-color="#fff" stop-opacity=".1"/></linearGradient></defs>'
                     f'<circle cx="{px}" cy="{py}" r="260" fill="url(#halo)"/><circle cx="{px}" cy="{py}" r="74" fill="url(#gel)"/>'
                     f'<ellipse cx="{px}" cy="{py - 34}" rx="46" ry="28" fill="url(#shine)"/>',
        "trace.svg": f'<defs>{tail("tail", "#c8f6ff")}</defs>' + stroke(44, 1, "url(#tail)"),
        "glow.svg": f'<defs>{tail("tail", CYAN)}</defs>' + stroke(170, .07, "url(#tail)") + stroke(120, .1, "url(#tail)") + stroke(84, .16, "url(#tail)"),
        "grid.svg": f'<path d="M0 256H1024M0 512H1024M0 768H1024M256 0V1024M512 0V1024M768 0V1024" stroke="{CYAN}" stroke-opacity=".16" stroke-width="5"/>',
    })


classic()
aqua()

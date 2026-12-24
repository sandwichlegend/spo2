#!/usr/bin/env python3
"""Writes the Bondi version of the Sweep icon, once per flavor, into bondi/ next to this script."""
import json, os

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bondi")
# The tints the Bondi theme uses, from app/src/ui/plastic.rs.
FLAVORS = {"Bondi": (0, .486, .6), "Blueberry": (.184, .373, .784), "Grape": (.435, .247, .702),
           "Strawberry": (.753, .165, .294), "Tangerine": (.761, .337, .047), "Lime": (.302, .486, .055)}
WHITE, BLACK = (1, 1, 1), (0, 0, 0)


def mix(a, b, t):
    return tuple(x + (y - x) * t for x, y in zip(a, b))


def hexa(c):
    return "#" + "".join(f"{round(v * 255):02x}" for v in c)


def srgb(c):
    return "srgb:" + ",".join(f"{v:.5f}" for v in c) + ",1.00000"


def beat(x0, period, base, amp, rise_only=False):
    """One beat of the wave: a steep rise to the top, the notch, a slow fall back to the base."""
    s, top, n1, n2 = period / 400, base - amp, round(base - amp * .39), round(base - amp * .48)
    x = lambda v: round(x0 + v * s)
    rise = f"C{x(48)} {base} {x(68)} {top} {x(120)} {top}"
    if rise_only:
        return rise
    return rise + (f"C{x(168)} {top} {x(178)} {n1} {x(228)} {n1}C{x(253)} {n1} {x(263)} {n2} {x(288)} {n2}"
                   f"C{x(338)} {n2} {x(358)} {base} {x(400)} {base}")


def bowed(x, y, w, h, r, bow):
    """A rounded rectangle whose sides bulge outward, like the face of a picture tube."""
    cx, cy = x + w / 2, y + h / 2
    return (f"M{x + r} {y}Q{cx} {y - bow} {x + w - r} {y}Q{x + w} {y} {x + w} {y + r}Q{x + w + bow} {cy} {x + w} {y + h - r}"
            f"Q{x + w} {y + h} {x + w - r} {y + h}Q{cx} {y + h + bow} {x + r} {y + h}Q{x} {y + h} {x} {y + h - r}"
            f"Q{x - bow} {cy} {x} {y + r}Q{x} {y} {x + r} {y}Z")


def svg(body):
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">{body}</svg>\n'


def group(name, files, glass, translucency=None):
    return {"name": name, "layers": [{"image-name": f, "name": f[:-4], "glass": glass} for f in files],
            "shadow": {"kind": "neutral" if glass else "none", "opacity": .5},
            "translucency": {"enabled": translucency is not None, "value": translucency or 0}, "specular": glass}


# Two beats and the next rise, ending at the bright point.
X0, PERIOD, BASE, AMP = 152, 290, 620, 300
TRACE = f"M{X0} {BASE}" + beat(X0, PERIOD, BASE, AMP) + beat(X0 + PERIOD, PERIOD, BASE, AMP) + beat(X0 + 2 * PERIOD, PERIOD, BASE, AMP, True)
PX, PY = round(X0 + 2 * PERIOD + 120 * PERIOD / 400), BASE - AMP

for flavor, tint in FLAVORS.items():
    pale, glow = hexa(mix(tint, WHITE, .9)), hexa(mix(tint, WHITE, .35))
    assets = {
        "point.svg": f'<circle cx="{PX}" cy="{PY}" r="54" fill="#fff"/>',
        "trace.svg": f'<defs><linearGradient id="tail" gradientUnits="userSpaceOnUse" x1="{X0}" y1="0" x2="620" y2="0">'
                     f'<stop offset="0" stop-color="{glow}" stop-opacity=".3"/><stop offset="1" stop-color="{pale}"/></linearGradient></defs>'
                     f'<path d="{TRACE}" fill="none" stroke="url(#tail)" stroke-width="48" stroke-linecap="round" stroke-linejoin="round"/>',
        "halo.svg": f'<defs><radialGradient id="halo"><stop offset="0" stop-color="{glow}" stop-opacity=".95"/>'
                    f'<stop offset=".45" stop-color="{glow}" stop-opacity=".35"/><stop offset="1" stop-color="{glow}" stop-opacity="0"/></radialGradient></defs>'
                    f'<circle cx="{PX}" cy="{PY}" r="240" fill="url(#halo)"/>',
        # The reflection on the glass, and the faint grid behind the trace.
        "glass.svg": '<defs><linearGradient id="shine" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".1"/>'
                     '<stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient></defs>'
                     '<ellipse cx="512" cy="262" rx="340" ry="96" fill="url(#shine)"/>'
                     f'<path d="M170 300H854M170 460H854M170 620H854M341 190V730M512 190V730M683 190V730" stroke="{glow}" stroke-opacity=".13" stroke-width="5"/>',
        "tube.svg": f'<defs><linearGradient id="tube" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{hexa(mix(tint, BLACK, .72))}"/>'
                    f'<stop offset="1" stop-color="{hexa(mix(tint, BLACK, .95))}"/></linearGradient></defs>'
                    f'<path d="{bowed(124, 140, 776, 640, 110, 14)}" fill="url(#tube)"/>',
        "bezel.svg": f'<path d="{bowed(80, 96, 864, 728, 150, 18)}" fill="#eef6f7"/><rect x="402" y="880" width="220" height="30" rx="15" fill="#eef6f7"/>',
        # The fine vertical ribbing moulded into the first iMacs' plastic.
        "ribs.svg": "".join(f'<rect x="{x}" y="0" width="14" height="1024" fill="#fff" opacity=".12"/>' for x in range(13, 1024, 40)),
    }
    folder = os.path.join(OUT, f"SpO2-{flavor}.icon")
    os.makedirs(os.path.join(folder, "Assets"), exist_ok=True)
    for file, body in assets.items():
        with open(os.path.join(folder, "Assets", file), "w") as out:
            out.write(svg(body))
    with open(os.path.join(folder, "icon.json"), "w") as out:
        json.dump({
            "fill": {"linear-gradient": [srgb(mix(tint, WHITE, .32)), srgb(mix(tint, BLACK, .22))],
                     "orientation": {"start": {"x": .5, "y": 0}, "stop": {"x": .5, "y": 1}}},
            "groups": [group("Trace", ["point.svg", "trace.svg"], True),
                       group("Screen", ["halo.svg", "glass.svg", "tube.svg"], False),
                       group("Bezel", ["bezel.svg"], True, .3),
                       group("Plastic", ["ribs.svg"], False)],
            "supported-platforms": {"squares": "shared"},
        }, out, indent=2)

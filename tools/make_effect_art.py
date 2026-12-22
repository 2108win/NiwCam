"""Draws the pictures of "Hiệu ứng": app/Assets/Masks/*.png and app/Assets/Backgrounds/*.jpg.

All of it is our own drawing (the SVG is written below), so there is nothing to credit. Needs Pillow
and Microsoft Edge (headless, it turns the SVG into pixels):  python tools/make_effect_art.py [name...]

Masks are drawn in face units, as rust/fx/src/face_mask.rs hangs them: (0, 0) between the eyes, 1 = half
the face's width; the eyes at x -0.45 and 0.45, the tip of the nose near y 0.55, the mouth at 1.03, the
chin at 1.6, the hair's top near -1.6. The picture spans x -2..2, y -2.4..1.6.
"""
import math
import random
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parent.parent
EDGE = Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
MASK_SIZE = 768


def gradient(name, stops, kind="linear", attrs='x1="0" y1="0" x2="0" y2="1"'):
    inner = "".join(f'<stop offset="{o}" stop-color="{c}" stop-opacity="{a}"/>' for o, c, a in
                    [(s + (1,))[:3] for s in stops])
    return f'<{kind}Gradient id="{name}" {attrs}>{inner}</{kind}Gradient>'


def both(shape):
    """The shape and its mirror image across the nose."""
    return f'{shape}<g transform="scale(-1,1)">{shape}</g>'


def masks():
    m = {}

    lens = "M.10,-.17 C.20,-.27 .72,-.30 .87,-.22 C.94,-.16 .90,.10 .80,.24 C.70,.36 .36,.37 .24,.25 C.13,.13 .07,-.05 .10,-.17Z"
    m["sunglasses"] = gradient("g", [(0, "#1B1D22"), (.55, "#2B2F38"), (1, "#4A505E")]) + both(
        f'<path d="M.82,-.24 L1.04,-.21 L1.04,-.08 L.86,-.04Z" fill="#0C0D10"/>'
        f'<path d="{lens}" fill="url(#g)" fill-opacity=".97" stroke="#0C0D10" stroke-width=".085" stroke-linejoin="round"/>'
        ) + '<path d="M-.16,-.15 C-.08,-.24 .08,-.24 .16,-.15" fill="none" stroke="#0C0D10" stroke-width=".10" stroke-linecap="round"/>' + "".join(
        f'<path d="M{x + .02},-.15 L{x + .20},-.17 L{x + .04},.17 L{x - .06},.08Z" fill="#fff" fill-opacity=".16"/>' for x in (-.74, .24))

    m["round-glasses"] = gradient("g", [(0, "#F4DC9A"), (.5, "#C99A3B"), (1, "#8C6420")]) + both(
        '<circle cx=".46" cy=".03" r=".365" fill="#DCEBFF" fill-opacity=".14"/>'
        '<path d="M.30,-.20 A.30,.30 0 0 1 .55,-.24" fill="none" stroke="#fff" stroke-opacity=".55" stroke-width=".035" stroke-linecap="round"/>'
        '<circle cx=".46" cy=".03" r=".365" fill="none" stroke="url(#g)" stroke-width=".055"/>'
        '<path d="M.81,-.05 L1.04,-.09" stroke="#B58632" stroke-width=".055" stroke-linecap="round"/>'
        ) + '<path d="M-.12,-.07 C-.06,-.15 .06,-.15 .12,-.07" fill="none" stroke="#C99A3B" stroke-width=".055" stroke-linecap="round"/>'

    m["cat"] = gradient("g", [(0, "#4B4550"), (1, "#26222B")]) + gradient("p", [(0, "#F7B7C3"), (1, "#D97F93")]) + both(
        '<path d="M.28,-1.36 C.42,-1.75 .72,-2.12 .96,-2.22 C1.08,-1.95 1.14,-1.45 1.02,-1.02 C.80,-1.24 .55,-1.36 .28,-1.36Z" fill="url(#g)" stroke="#1C1920" stroke-width=".03" stroke-linejoin="round"/>'
        '<path d="M.50,-1.42 C.60,-1.68 .76,-1.90 .90,-1.98 C.98,-1.78 1.00,-1.45 .94,-1.22 C.80,-1.34 .66,-1.41 .50,-1.42Z" fill="url(#p)"/>'
        '<path d="M.52,-1.40 C.60,-1.52 .68,-1.60 .72,-1.62 M.62,-1.36 C.70,-1.48 .78,-1.55 .82,-1.57 M.74,-1.32 C.80,-1.42 .86,-1.47 .90,-1.49" stroke="#FBE3E8" stroke-width=".03" fill="none" stroke-linecap="round"/>'
        '<path d="M.36,.62 C.62,.56 .90,.54 1.16,.56 M.36,.70 C.62,.70 .90,.72 1.14,.78 M.34,.78 C.58,.84 .82,.92 1.02,1.02" stroke="#fff" stroke-width=".026" fill="none" stroke-linecap="round" stroke-opacity=".92"/>'
        ) + '<path d="M-.15,.47 C-.08,.42 .08,.42 .15,.47 C.14,.58 .05,.65 0,.66 C-.05,.65 -.14,.58 -.15,.47Z" fill="#2A2530"/>' \
            '<path d="M-.08,.49 C-.03,.46 .02,.46 .05,.48" stroke="#8A8494" stroke-width=".025" fill="none" stroke-linecap="round"/>'

    m["bunny"] = gradient("g", [(0, "#FFFFFF"), (1, "#DDD8DC")]) + gradient("p", [(0, "#FBC6D2"), (1, "#EE9DB0")]) + both(
        '<g transform="rotate(12 .42 -1.3)">'
        '<path d="M.20,-1.20 C.08,-1.60 .14,-2.18 .40,-2.30 C.68,-2.20 .78,-1.62 .64,-1.16 C.52,-1.24 .34,-1.26 .20,-1.20Z" fill="url(#g)" stroke="#C9C2C8" stroke-width=".025"/>'
        '<path d="M.31,-1.30 C.23,-1.62 .26,-2.02 .40,-2.12 C.56,-2.02 .62,-1.62 .54,-1.28 C.46,-1.32 .38,-1.33 .31,-1.30Z" fill="url(#p)"/></g>'
        ) + '<path d="M-.12,.48 C-.06,.43 .06,.43 .12,.48 C.11,.56 .04,.62 0,.62 C-.04,.62 -.11,.56 -.12,.48Z" fill="#EE8FA6"/>'

    m["moustache"] = gradient("g", [(0, "#5A3A22"), (1, "#2E1B0F")]) + both(
        '<path d="M0,.70 C.10,.62 .26,.62 .38,.72 C.48,.80 .60,.82 .70,.72 C.76,.66 .72,.58 .66,.60 C.78,.52 .90,.62 .84,.76 C.76,.94 .52,1.00 .32,.94 C.18,.90 .06,.86 0,.78Z" fill="url(#g)"/>'
        '<path d="M.06,.74 C.18,.70 .28,.76 .38,.83 M.08,.79 C.20,.80 .32,.88 .46,.90" stroke="#8A6040" stroke-width=".018" fill="none" stroke-linecap="round" stroke-opacity=".8"/>')

    half = "M0,-.20 C.18,-.38 .52,-.46 .82,-.42 C1.00,-.52 1.14,-.60 1.22,-.62 C1.20,-.30 1.08,.10 .84,.30 C.62,.46 .30,.44 .14,.28 C.08,.22 .04,.20 0,.20Z"
    eye = "M.20,.04 C.28,-.14 .58,-.18 .74,-.02 C.66,.16 .34,.20 .20,.04Z"
    m["masquerade"] = gradient("g", [(0, "#8E3BB5"), (.6, "#5B2183"), (1, "#3A1459")]) + gradient("o", [(0, "#FBE7A8"), (.5, "#D9A83F"), (1, "#9C6E1E")]) + both(
        f'<path d="{half}{eye}" fill="url(#g)" fill-rule="evenodd"/>'
        f'<path d="M0,-.20 C.18,-.38 .52,-.46 .82,-.42 C1.00,-.52 1.14,-.60 1.22,-.62 C1.20,-.30 1.08,.10 .84,.30 C.62,.46 .30,.44 .14,.28 C.08,.22 .04,.20 0,.20" fill="none" stroke="url(#o)" stroke-width=".05" stroke-linejoin="round"/>'
        f'<path d="{eye}" fill="none" stroke="url(#o)" stroke-width=".04"/>'
        '<path d="M.20,-.26 C.34,-.36 .52,-.36 .66,-.30 M.90,-.34 C.98,-.20 .94,.02 .84,.12 M.30,.30 C.46,.36 .62,.32 .74,.20" fill="none" stroke="#E9C368" stroke-width=".025" stroke-linecap="round"/>'
        '<circle cx=".94" cy="-.38" r=".045" fill="#E9C368"/><circle cx="1.04" cy="-.44" r=".035" fill="#E9C368"/>'
        ) + '<path d="M0,-.34 L.08,-.22 L0,-.08 L-.08,-.22Z" fill="#4FC3F7" stroke="#E9C368" stroke-width=".03" stroke-linejoin="round"/>'

    m["crown"] = gradient("g", [(0, "#FFF0B3"), (.45, "#F2C14B"), (1, "#B57A1C")]) + gradient("b", [(0, "#D99A2B"), (1, "#8F5C12")]) + (
        '<path d="M-.92,-1.22 L-1.04,-1.86 L-.62,-1.52 L-.36,-2.06 L0,-1.58 L.36,-2.06 L.62,-1.52 L1.04,-1.86 L.92,-1.22 C.46,-1.06 -.46,-1.06 -.92,-1.22Z" fill="url(#g)" stroke="#9C6A16" stroke-width=".03" stroke-linejoin="round"/>'
        '<path d="M-.92,-1.22 C-.46,-1.06 .46,-1.06 .92,-1.22 L.95,-1.38 C.46,-1.22 -.46,-1.22 -.95,-1.38Z" fill="url(#b)"/>'
        + "".join(f'<circle cx="{x}" cy="{y}" r=".075" fill="#FFF3C4" stroke="#B57A1C" stroke-width=".02"/>' for x, y in ((-1.04, -1.88), (-.36, -2.09), (.36, -2.09), (1.04, -1.88)))
        + "".join(f'<circle cx="{x}" cy="{y}" r=".07" fill="{c}"/><circle cx="{x - .02}" cy="{y - .025}" r=".02" fill="#fff" fill-opacity=".8"/>' for x, y, c in
                  ((-.62, -1.21, "#D7263D"), (0, -1.165, "#2E7DD7"), (.62, -1.21, "#D7263D"), (-.32, -1.175, "#2FA36B"), (.32, -1.175, "#2FA36B"))))

    m["santa"] = gradient("g", [(0, "#E8323C"), (1, "#A9141F")], attrs='x1="0" y1="0" x2=".3" y2="1"') + (
        '<path d="M-1.02,-1.02 C-1.00,-1.70 -.50,-2.30 .20,-2.28 C.90,-2.26 1.34,-1.80 1.42,-1.20 C1.16,-1.42 .98,-1.46 .90,-1.40 C.98,-1.26 1.02,-1.14 1.02,-1.02Z" fill="url(#g)"/>'
        '<path d="M.90,-1.40 C.78,-1.62 .56,-1.82 .30,-1.92" fill="none" stroke="#7F0D16" stroke-width=".04" stroke-linecap="round" stroke-opacity=".6"/>'
        + "".join(f'<circle cx="{x:.3f}" cy="{-.98 - .10 * (1 - x * x):.3f}" r=".155" fill="#F7F7F9"/>' for x in [i * .135 - 1.08 for i in range(17)])
        + "".join(f'<circle cx="{x:.3f}" cy="{-.93 - .10 * (1 - x * x):.3f}" r=".10" fill="#E3E6EC" fill-opacity=".55"/>' for x in [i * .27 - .95 for i in range(8)])
        + "".join(f'<circle cx="{1.42 + .10 * math.cos(a):.3f}" cy="{-1.12 + .10 * math.sin(a):.3f}" r=".13" fill="#F7F7F9"/>' for a in [i * math.tau / 8 for i in range(8)])
        + '<circle cx="1.42" cy="-1.12" r=".17" fill="#FFFFFF"/>')

    m["clown"] = gradient("g", [(0, "#FF9A8F"), (.35, "#F0362E"), (1, "#A60F14")], "radial", 'cx=".36" cy=".30" r=".75"') + gradient(
        "c", [(0, "#F0506A", .55), (1, "#F0506A", 0)], "radial", 'cx=".5" cy=".5" r=".5"') + both(
        '<circle cx=".66" cy=".62" r=".28" fill="url(#c)"/>') + (
        '<circle cx="0" cy=".50" r=".25" fill="url(#g)"/><ellipse cx="-.08" cy=".41" rx=".065" ry=".04" fill="#fff" fill-opacity=".75" transform="rotate(-25 -.08 .41)"/>')
    return m


W, H = 1920, 1080


def fill(paint):
    return f'<rect width="{W}" height="{H}" fill="{paint}"/>'


def studio(middle, edge):
    return gradient("g", [(0, middle), (1, edge)], "radial", 'cx=".5" cy=".42" r=".75"') + fill("url(#g)")


def slope(*stops):
    return gradient("g", list(stops), attrs='x1="0" y1="0" x2=".55" y2="1"') + fill("url(#g)")


def blurred(name, amount, body):
    return f'<filter id="{name}" x="-10%" y="-10%" width="120%" height="120%"><feGaussianBlur stdDeviation="{amount}"/></filter><g filter="url(#{name})">{body}</g>'


def backgrounds():
    b = {
        "green": fill("#00B140"),
        "white": studio("#FFFFFF", "#DFE3E8"),
        "dark": studio("#565C66", "#17191D"),
        "cream": studio("#F8EEE1", "#D8C2A6"),
        "ocean": slope((0, "#BFE6F5"), (.5, "#5AA9D6"), (1, "#1F5C99")),
        "sunset": slope((0, "#3B2C6B"), (.45, "#C8557A"), (.75, "#F39A5F"), (1, "#FBD08A")),
        "violet": slope((0, "#D9CCF5"), (.5, "#9A84DB"), (1, "#5A46A8")),
    }

    r = random.Random(7)
    dots = ""
    for _ in range(95):
        x, y = r.uniform(-60, W + 60), r.gauss(520, 230)
        size, tint = r.uniform(22, 78), r.choice(["#FFC36B", "#FF9A4D", "#FFE2A8", "#7FB8FF", "#FF6F7D", "#8CE0C9"])
        dots += (f'<circle cx="{x:.0f}" cy="{y:.0f}" r="{size:.0f}" fill="{tint}" fill-opacity="{r.uniform(.10, .38):.2f}"/>'
                 f'<circle cx="{x:.0f}" cy="{y:.0f}" r="{size:.0f}" fill="none" stroke="{tint}" stroke-opacity=".30" stroke-width="3"/>')
    b["night"] = gradient("g", [(0, "#0B1226"), (.6, "#1B1E3C"), (1, "#0D0F1D")]) + fill("url(#g)") + blurred("f", 5, dots)

    r = random.Random(11)
    hills = gradient("g", [(0, "#F7D9B8"), (.45, "#F2B9A0"), (1, "#B9A3C4")]) + fill("url(#g)") + \
        '<circle cx="1390" cy="330" r="86" fill="#FFF3DC" fill-opacity=".9"/>'
    for i, (base, tall, tint) in enumerate([(560, 210, "#A99ABF"), (660, 190, "#857CA8"), (770, 170, "#5F6190"), (880, 140, "#3F4872"), (985, 110, "#27304F")]):
        phases = [(r.uniform(0, 6.28), k) for k in (1.3, 2.9, 5.7, 11.3)]
        ridge = " ".join(
            f"{x},{base - tall * (.5 + sum(math.sin(x / W * k * 6.28 / 2 + p) / (j + 1.3) for j, (p, k) in enumerate(phases)) * .42):.0f}"
            for x in range(-20, W + 41, 20))
        hills += f'<polygon points="-20,{H} {ridge} {W + 40},{H}" fill="{tint}"/>'
    b["mountains"] = blurred("f", 2.5, hills)

    # A living room, out of focus like behind a portrait lens.
    room = gradient("g", [(0, "#EFE6DA"), (1, "#DCCBB6")]) + gradient("sky", [(0, "#DDF0FA"), (1, "#FFFDF4")]) + gradient(
        "lamp", [(0, "#FFE9B8", .95), (1, "#FFE9B8", 0)], "radial", 'cx=".5" cy=".5" r=".5"') + fill("url(#g)")
    room += '<rect x="170" y="110" width="560" height="600" rx="6" fill="#FFFFFF"/>' + "".join(
        f'<rect x="{x}" y="{y}" width="255" height="275" fill="url(#sky)"/>' for x in (190, 455) for y in (130, 415))
    room += '<path d="M90,70 C120,300 110,560 80,790 L230,790 C250,560 240,300 215,70Z" fill="#F7EFE4"/><path d="M690,70 C670,300 680,560 700,790 L850,790 C820,560 825,300 830,70Z" fill="#F7EFE4"/>'
    room += '<rect x="1080" y="250" width="620" height="26" rx="6" fill="#A9794D"/><rect x="1080" y="470" width="620" height="26" rx="6" fill="#A9794D"/>'
    r = random.Random(3)
    for shelf in (250, 470):
        x = 1110
        while x < 1480:
            w, h = r.randint(20, 42), r.randint(105, 165)
            room += f'<rect x="{x}" y="{shelf - h}" width="{w}" height="{h}" rx="3" fill="{r.choice(["#7F9C8C", "#D98F5C", "#5E7A94", "#E3C27A", "#B5655A", "#F3EDE2"])}"/>'
            x += w + 3
    room += '<circle cx="1600" cy="205" r="44" fill="#C98B5B"/><rect x="1555" y="380" width="90" height="90" rx="14" fill="#E8DDD0"/>' + "".join(
        f'<ellipse cx="{1600 + 62 * math.sin(a):.0f}" cy="{345 - 58 * math.cos(a):.0f}" rx="18" ry="52" fill="#6E9A6C" transform="rotate({math.degrees(a):.0f} {1600 + 62 * math.sin(a):.0f} {345 - 58 * math.cos(a):.0f})"/>' for a in (-1.1, -.55, 0, .55, 1.1))
    room += '<rect x="0" y="860" width="1920" height="220" fill="#B98F68"/><rect x="980" y="700" width="800" height="230" rx="46" fill="#7C94A8"/><rect x="940" y="770" width="110" height="170" rx="40" fill="#6B8398"/><rect x="1710" y="770" width="110" height="170" rx="40" fill="#6B8398"/>'
    room += '<rect x="1180" y="720" width="170" height="130" rx="26" fill="#E6B566" transform="rotate(-8 1265 785)"/>'
    room += '<rect x="872" y="520" width="12" height="400" fill="#5B4A3C"/><path d="M800,520 L956,520 L925,400 L831,400Z" fill="#FFF0CC"/><circle cx="878" cy="470" r="330" fill="url(#lamp)"/>'
    b["room"] = blurred("f", 11, room)

    r = random.Random(5)
    books = fill("#4A3527")
    for row in range(4):
        top = 20 + row * 268
        books += f'<rect x="0" y="{top}" width="{W}" height="240" fill="#33241A"/>'
        x = -10
        while x < W:
            if r.random() < .07:
                books += f'<circle cx="{x + 60}" cy="{top + 190}" r="48" fill="{r.choice(["#C9A46A", "#7E9A86", "#B9C2C9"])}"/>'
                x += 130
                continue
            w, h = r.randint(26, 58), r.randint(150, 222)
            tint = r.choice(["#8C3B33", "#C9793F", "#D9B36A", "#3F6470", "#54795F", "#7A5A86", "#E3D7C3", "#2F4660", "#A85A4A"])
            books += f'<rect x="{x}" y="{top + 240 - h}" width="{w}" height="{h}" rx="3" fill="{tint}"/><rect x="{x + 5}" y="{top + 240 - h + 26}" width="{w - 10}" height="7" fill="#fff" fill-opacity=".35"/>'
            x += w + 3
        books += f'<rect x="0" y="{top + 240}" width="{W}" height="28" fill="#6B4C36"/>'
    b["books"] = gradient("s", [(0, "#FFDFA8", .30), (1, "#000000", .35)], "radial", 'cx=".3" cy=".25" r=".95"') + blurred("f", 9, books) + fill("url(#s)")
    return b


def render(svg, view, size, out):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        page = Path(tmp) / "art.html"
        page.write_text(
            f'<!DOCTYPE html><style>*{{margin:0}}svg{{display:block}}</style>'
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}" width="{size[0]}" height="{size[1]}" preserveAspectRatio="none">{svg}</svg>',
            encoding="utf-8")
        shot = Path(tmp) / "shot.png"
        subprocess.run([str(EDGE), "--headless=new", "--disable-gpu", f"--user-data-dir={tmp}/profile", "--hide-scrollbars",
                        "--force-device-scale-factor=1", "--default-background-color=00000000",
                        f"--window-size={size[0]},{size[1]}", f"--screenshot={shot}", page.as_uri()],
                       check=True, timeout=60, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        image = Image.open(shot).convert("RGBA").crop((0, 0, *size))
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.suffix == ".png":
        image.save(out, optimize=True)
        # What the app's gallery shows. Ears say cat or bunny better than ears far above a small nose.
        thumb = image.crop((0, 0, size[0], size[1] * 27 // 80)) if out.stem in ("cat", "bunny") else image
        thumb = thumb.crop(thumb.getbbox())
        thumb.thumbnail((112, 72), Image.LANCZOS)
        thumb.save(out.with_suffix(".thumb.png"), optimize=True)
    else:
        # A little grain, or the smooth slopes show steps once the camera compresses them.
        picture = image.convert("RGB")
        if out.stem != "green":  # chroma key: one exact colour
            picture = ImageChops.add(picture, Image.effect_noise(size, 4).convert("RGB"), offset=-128)
        picture.save(out, quality=88, subsampling=0, optimize=True)
    print(f"{out.relative_to(ROOT)}  {out.stat().st_size // 1024} KB")


def main():
    only = set(sys.argv[1:])
    for name, svg in masks().items():
        if not only or name in only:
            render(svg, "-2 -2.4 4 4", (MASK_SIZE, MASK_SIZE), ROOT / "app/Assets/Masks" / f"{name}.png")
    for name, svg in backgrounds().items():
        if not only or name in only:
            render(svg, f"0 0 {W} {H}", (W, H), ROOT / "app/Assets/Backgrounds" / f"{name}.jpg")


if __name__ == "__main__":
    main()

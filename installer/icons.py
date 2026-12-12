"""Builds the app icons from assets/raccord.png (1024 px, drawn by installer/logo.py).

Writes assets/raccord.ico (Windows), assets/raccord.icns (macOS) and assets/raccord.res (Windows
resource linked into Raccord.exe by build.rs). Run: python installer/icons.py
"""
import io, struct
from pathlib import Path
from PIL import Image

root = Path(__file__).resolve().parent.parent
src = Image.open(root / "assets" / "raccord.png").convert("RGBA")

def png(size):
    b = io.BytesIO()
    src.resize((size, size), Image.LANCZOS).save(b, "PNG", optimize=True)
    return b.getvalue()

ico_sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
images = [png(s) for s in ico_sizes]

# .ico: directory + PNG images.
head = struct.pack("<HHH", 0, 1, len(images))
off = 6 + 16 * len(images)
dirs, data = b"", b""
for s, im in zip(ico_sizes, images):
    dirs += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(im), off + len(data))
    data += im
(root / "assets" / "raccord.ico").write_bytes(head + dirs + data)

# .icns: PNG entries.
icns = b""
for tag, s in [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512),
               (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512)]:
    im = png(s)
    icns += tag + struct.pack(">I", len(im) + 8) + im
(root / "assets" / "raccord.icns").write_bytes(b"icns" + struct.pack(">I", len(icns) + 8) + icns)

# .res: one RT_ICON per image and RT_GROUP_ICON 1, in the format link.exe reads.
def entry(rtype, name, payload, flags):
    hdr = struct.pack("<II", len(payload), 32) + struct.pack("<HHHH", 0xFFFF, rtype, 0xFFFF, name)
    hdr += struct.pack("<IHHII", 0, flags, 0x0409, 0, 0)
    pad = (-len(payload)) % 4
    return hdr + payload + b"\0" * pad

res = struct.pack("<II", 0, 32) + struct.pack("<HHHH", 0xFFFF, 0, 0xFFFF, 0) + struct.pack("<IHHII", 0, 0, 0, 0, 0)
group = struct.pack("<HHH", 0, 1, len(images))
for i, (s, im) in enumerate(zip(ico_sizes, images), 1):
    res += entry(3, i, im, 0x1010)
    group += struct.pack("<BBBBHHIH", s % 256, s % 256, 0, 0, 1, 32, len(im), i)
res += entry(14, 1, group, 0x1030)
(root / "assets" / "raccord.res").write_bytes(res)
print("icons written")

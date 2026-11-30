#!/usr/bin/env python3
# scripts/fonts/build-text-fonts.py
"""Builds the three fonts that msx-text embeds.

NOTICE: see docs/guide/text.md, section "Fonts". The faces are Noto Sans
Regular, Bold and Italic cut down to the code points listed in
`UNICODES`, with the kerning of the `kern` feature kept in GPOS and hinting
dropped. A code point that Noto Sans lacks (arrows, math, shapes) is drawn from
DejaVu Sans, scaled to the 1000 unit em of Noto Sans, so the coverage of the
previous DejaVu fonts stays the same. The result is renamed, as the licenses
ask of a modified font.

Usage:
    python3 scripts/fonts/build-text-fonts.py NOTO_DIR DEJAVU_REGULAR DEJAVU_BOLD OUT_DIR

NOTO_DIR holds NotoSans-Regular.ttf, NotoSans-Bold.ttf and NotoSans-Italic.ttf
(the resvg test fonts are these files). DEJAVU_REGULAR and DEJAVU_BOLD are
DejaVuSans.ttf and DejaVuSans-Bold.ttf (the fonts-dejavu-core package has
them). Needs fonttools (pip install fonttools). The output does not depend on
the time of the run.
"""
import io
import sys
from pathlib import Path

from fontTools import subset
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

# The code points of the previous DejaVu subsets, as ranges.
RANGES = [
    (0x20, 0x7E), (0xA0, 0x17F), (0x370, 0x377), (0x37A, 0x37F), (0x384, 0x38A), (0x38C, 0x38C),
    (0x38E, 0x3A1), (0x3A3, 0x4FF), (0x2010, 0x2027), (0x2030, 0x203A), (0x2070, 0x2071),
    (0x2074, 0x208E), (0x2090, 0x209C), (0x20A0, 0x20B5), (0x20B8, 0x20BA), (0x20BD, 0x20BD),
    (0x2190, 0x2199), (0x2200, 0x2212), (0x2260, 0x2265), (0x25A0, 0x25CF), (0x2713, 0x2714),
]
UNICODES = [c for a, b in RANGES for c in range(a, b + 1)]

FACES = [
    # output name, noto file, dejavu donor ("regular" or "bold"), style name
    ("NotoSans-Regular-msx.ttf", "NotoSans-Regular.ttf", "regular", "Regular"),
    ("NotoSans-Bold-msx.ttf", "NotoSans-Bold.ttf", "bold", "Bold"),
    ("NotoSans-Italic-msx.ttf", "NotoSans-Italic.ttf", "regular", "Italic"),
]


def cut(path):
    opts = subset.Options()
    opts.layout_features = ["kern"]
    opts.hinting = False
    opts.notdef_outline = True
    opts.glyph_names = False
    opts.name_IDs = [0, 1, 2, 3, 4, 6, 13, 14]
    opts.drop_tables += ["GSUB", "GDEF", "gasp", "STAT", "DSIG"]
    font = TTFont(path, recalcTimestamp=False)
    sub = subset.Subsetter(opts)
    sub.populate(unicodes=UNICODES)
    sub.subset(font)
    # Reload from bytes so the glyph names are rebuilt for the merge below.
    buf = io.BytesIO()
    font.save(buf)
    buf.seek(0)
    return TTFont(buf, recalcTimestamp=False)


def add_missing(font, donor_path):
    """Adds the code points Noto Sans lacks from the donor, scaled to this font's em."""
    donor = TTFont(donor_path)
    cmap = font.getBestCmap()
    donor_cmap = donor.getBestCmap()
    scale = font["head"].unitsPerEm / donor["head"].unitsPerEm
    glyph_set = donor.getGlyphSet()
    order = list(font.getGlyphOrder())
    added = []
    for cp in UNICODES:
        if cp in cmap or cp not in donor_cmap:
            continue
        name = f"msx{cp:04X}"
        # Components are decomposed, because the donor glyphs are not in this font.
        recording = DecomposingRecordingPen(glyph_set)
        glyph_set[donor_cmap[cp]].draw(recording)
        pen = TTGlyphPen(None)
        recording.replay(TransformPen(pen, (scale, 0, 0, scale, 0, 0)))
        glyph = pen.glyph()
        font["glyf"].glyphs[name] = glyph
        advance = round(donor["hmtx"][donor_cmap[cp]][0] * scale)
        glyph.recalcBounds(font["glyf"])
        font["hmtx"].metrics[name] = (advance, getattr(glyph, "xMin", 0))
        order.append(name)
        added.append((cp, name))
    font.setGlyphOrder(order)
    font["glyf"].glyphOrder = order
    for table in font["cmap"].tables:
        if table.isUnicode() and table.format in (4, 12):
            for cp, name in added:
                table.cmap[cp] = name
    return len(added)


def rename(font, style):
    family = "Noto Sans MSX"
    full = f"{family} {style}"
    ps = f"NotoSansMSX-{style}"
    for rec in list(font["name"].names):
        if rec.nameID in (1, 2, 3, 4, 6):
            text = {1: family, 2: style, 3: f"{ps};msx-text", 4: full, 6: ps}[rec.nameID]
            rec.string = text
    font["post"].formatType = 3.0


def main(argv):
    if len(argv) != 5:
        print(__doc__)
        return 2
    noto, dj_regular, dj_bold, out = argv[1], argv[2], argv[3], Path(argv[4])
    out.mkdir(parents=True, exist_ok=True)
    for name, noto_file, donor, style in FACES:
        font = cut(Path(noto) / noto_file)
        added = add_missing(font, dj_bold if donor == "bold" else dj_regular)
        rename(font, style)
        font.save(out / name)
        print(f"{name}: {len(font.getBestCmap())} code points ({added} from DejaVu), {(out / name).stat().st_size} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

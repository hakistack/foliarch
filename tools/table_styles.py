#!/usr/bin/env python3
"""Pack LibreOffice's list of the table styles that every workbook knows, made
from the presetTableStyles.xml of ECMA-376, into one line per style.

    cd libreoffice-core/sc/source/core/data
    tools/table_styles.py defaulttablestyles.inc \\
        > crates/foliarch-ooxml/src/xlsx/table_styles.txt

A line holds, separated by `|`, the name and the parts of the style. A part
starts with its name, followed by what it changes: `bold`, `font=`, `fill=` and
the lines `top=`, `bottom=`, `left=`, `right=`, `horizontal=` and `vertical=`
with their style. Colours are the number of a theme colour and a tint.
"""

import re
import sys

SIDES = ("top", "bottom", "left", "right", "horizontal", "vertical")


def main():
    source = open(sys.argv[1], encoding="utf-8").read()

    def table(name):
        body = re.search(rf"\b{name}\[\] = \{{(.*?)\}};", source, re.S).group(1)
        rows = re.findall(r"\{((?:[^{}]|\{[^{}]*\})*)\}", body)
        return [[v.strip() for v in re.split(r",(?![^{]*\})", row)] for row in rows]

    def color(row):
        tint = round(float(row[1].rstrip("f")), 4)
        return row[0] + (f":{tint:g}" if tint else "")

    colors = [color(row) for row in table("aThemeColors")]
    fills = [colors[int(row[0])] for row in table("aFills")]
    fonts = [(row[0] == "true", colors[int(row[1])]) for row in table("aFonts")]
    lines = [
        row[0].rsplit("::", 1)[1].lower() + ":" + colors[int(row[1])]
        for row in table("aBorderElements")
    ]
    borders = [
        [f"{side}={lines[int(i)]}" for side, i in zip(SIDES, row) if int(i) >= 0]
        for row in table("aBorders")
    ]

    def change(row):
        fill, border, font = map(int, row)
        words = []
        if font >= 0:
            bold, own = fonts[font]
            words += ["bold"] * bold + [f"font={own}"]
        if fill >= 0:
            words.append(f"fill={fills[fill]}")
        if border >= 0:
            words += borders[border]
        return words

    changes = [change(row) for row in table("aDxfs")]
    parts = []
    for element, index in table("aTableStyleElements"):
        name = element.rsplit("::", 1)[1]
        name = name[0].lower() + name[1:]
        parts.append(" ".join([name, *changes[int(index)]]))
    for name, _, _, _, ids in table("aTableStyles"):
        own = [parts[int(i)] for i in ids.strip("{} ").split(",")]
        print("|".join([name.strip('"'), *own]))


main()

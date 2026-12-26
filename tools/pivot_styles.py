#!/usr/bin/env python3
"""Pack the styles for pivot tables that every workbook knows, from the
presetTableStyles.xml of ECMA-376 Part 1, into one line per style.

The file is in OfficeOpenXML-SpreadsheetMLStyles.zip, inside the archive of the
fifth edition: https://ecma-international.org/publications-and-standards/standards/ecma-376/

    tools/pivot_styles.py presetTableStyles.xml \\
        > crates/foliarch-ooxml/src/xlsx/pivot_styles.txt

The lines are like those of `tools/table_styles.py`. The styles for tables in the
same file are left out. Their `dxfId` counts from 1, that of these from 0.
"""

import sys
import xml.etree.ElementTree as ElementTree

SIDES = ("top", "bottom", "left", "right", "horizontal", "vertical")


def color(node):
    tint = round(float(node.get("tint", "0")), 4)
    return node.get("theme") + (f":{tint:g}" if tint else "")


def change(dxf):
    words = []
    font = dxf.find("font")
    if font is not None:
        words += ["bold"] * (font.find("b") is not None)
        words.append("font=" + color(font.find("color")))
    fill = dxf.find("fill/patternFill/bgColor")
    if fill is not None:
        words.append("fill=" + color(fill))
    for side in SIDES:
        line = dxf.find("border/" + side)
        if line is not None and line.get("style"):
            words.append(f"{side}={line.get('style')}:{color(line.find('color'))}")
    return words


def main():
    styles = ElementTree.parse(sys.argv[1]).getroot()
    for style in sorted(styles, key=lambda style: style.tag):
        if not style.tag.startswith("PivotStyle"):
            continue
        changes = [change(dxf) for dxf in style.find("dxfs")]
        parts = [
            " ".join([part.get("type"), *changes[int(part.get("dxfId"))]])
            for part in style.iter("tableStyleElement")
        ]
        print("|".join([style.tag, *parts]))


main()

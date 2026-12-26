#!/usr/bin/env python3
"""Write the table styles of presentations that Office knows without a definition
in the file.

    tools/drawing_table_styles.py \\
        libreoffice-core/oox/source/drawingml/table/predefined-table-styles.cxx \\
        > crates/foliarch-ooxml/src/docx/drawing_table_styles.txt

The source gives the identifiers with their family and colour. The definition of
each family below follows the ones that PowerPoint wrote into files of
LibreOffice's test suite, with `@1` for the colour and `@2` for the next one.

The output has a line for each identifier with its family and colour, and then
one for each family with its definition as DrawingML without prefixes.

Notation: a colour is a name with changes, such as `@1.tint20000`. A border is
its width in EMU and its colour, or `ref` with the number of a line of the theme
and its colour. `-` stands for none.
"""

import re
import sys

OUTER = "left right top bottom"
INNER = "insideH insideV"
ALL = f"{OUTER} {INNER}"

# The border that Office draws as two lines.
DOUBLE = "50800"


def color(text):
    name, *changes = text.split(".")
    if not changes:
        return f'<schemeClr val="{name}"/>'
    changes = (re.fullmatch(r"([a-z]+)(\d+)", change).groups() for change in changes)
    inner = "".join(f'<{kind} val="{value}"/>' for kind, value in changes)
    return f'<schemeClr val="{name}">{inner}</schemeClr>'


def paint(text):
    return "<noFill/>" if text == "-" else f"<solidFill>{color(text)}</solidFill>"


def border(text):
    if text == "-":
        return "<ln><noFill/></ln>"
    if text.startswith("ref"):
        return f'<lnRef idx="{text[3]}">{color(text[5:])}</lnRef>'
    width, line = text.split(":")
    kind = ' cmpd="dbl"' if width == DOUBLE else ""
    return f'<ln w="{width}"{kind}>{paint(line)}</ln>'


def reference(text):
    return f'<fillRef idx="{text[0]}">{color(text[2:])}</fillRef>'


def background(text):
    return f"<tblBg>{reference(text)}</tblBg>"


def part(name, text="", bold=False, borders=None, fill=None, ref=None):
    """A part of a table: colour of its text, borders by side, and its fill or
    the number of a fill of the theme with its colour."""
    out = f"<{name}>"
    if text or bold:
        on = ' b="on"' if bold else ""
        out += f"<tcTxStyle{on}>{color(text) if text else ''}</tcTxStyle>"
    out += "<tcStyle>"
    if borders:
        lines = ((side, line) for sides, line in borders.items() for side in sides.split())
        out += "<tcBdr>"
        out += "".join(f"<{side}>{border(line)}</{side}>" for side, line in lines)
        out += "</tcBdr>"
    if fill:
        out += f"<fill>{paint(fill)}</fill>"
    if ref:
        out += reference(ref)
    return f"{out}</tcStyle></{name}>"


def bands(fill):
    return [part("band1H", fill=fill), part("band1V", fill=fill)]


def columns(text="", fill=None):
    names = ("lastCol", "firstCol")
    return [part(name, text, True, fill=fill) for name in names]


FAMILIES = {
    "none": [part("wholeTbl", "tx1", borders={ALL: "-"}, fill="-")],
    "grid": [part("wholeTbl", "tx1", borders={ALL: "12700:tx1"}, fill="-")],
    "themed1": [
        background("2:@1"),
        part("wholeTbl", "dk1", borders={ALL: "ref1:@1"}, fill="-"),
        part("band1H", fill="@1.alpha40000"),
        part("band1V", borders={"top bottom": "ref1:@1"}, fill="@1.alpha40000"),
        part(
            "lastCol",
            bold=True,
            borders={"left": "ref2:@1", "right top bottom insideH": "ref1:@1", "insideV": "-"},
        ),
        part(
            "firstCol",
            bold=True,
            borders={"right": "ref2:@1", "left top bottom insideH": "ref1:@1", "insideV": "-"},
        ),
        part(
            "lastRow",
            bold=True,
            borders={"left right": "ref1:@1", "top bottom": "ref2:@1", INNER: "-"},
            fill="-",
        ),
        part(
            "firstRow",
            "lt1",
            True,
            borders={"left right top": "ref1:@1", "bottom": "ref2:lt1", INNER: "-"},
            fill="@1",
        ),
    ],
    "themed2": [
        background("3:@1"),
        part("wholeTbl", "lt1", borders={OUTER: "ref1:@1.tint50000", INNER: "-"}, fill="-"),
        *bands("lt1.alpha20000"),
        part("lastCol", bold=True, borders={"left": "ref2:lt1"}),
        part("firstCol", bold=True, borders={"right": "ref2:lt1"}),
        part("lastRow", bold=True, borders={"top": "ref2:lt1"}, fill="-"),
        part("seCell", borders={"left top": "-"}),
        part("swCell", borders={"right top": "-"}),
        part("firstRow", bold=True, borders={"bottom": "ref3:lt1"}, fill="-"),
        part("neCell", borders={"bottom": "-"}),
    ],
    "light1": [
        part(
            "wholeTbl",
            "tx1",
            borders={f"left right {INNER}": "-", "top bottom": "12700:@1"},
            fill="-",
        ),
        *bands("@1.alpha20000"),
        *columns(),
        part("lastRow", bold=True, borders={"top": "12700:@1"}, fill="-"),
        part("firstRow", bold=True, borders={"bottom": "12700:@1"}, fill="-"),
    ],
    "light2": [
        part("wholeTbl", "tx1", borders={OUTER: "ref1:@1", INNER: "-"}, fill="-"),
        part("band1H", borders={"top bottom": "ref1:@1"}),
        part("band1V", borders={"left right": "ref1:@1"}),
        part("band2V", borders={"left right": "ref1:@1"}),
        *columns(),
        part("lastRow", bold=True, borders={"top": "50800:@1"}),
        part("firstRow", "bg1", True, ref="1:@1"),
    ],
    "light3": [
        part("wholeTbl", "tx1", borders={ALL: "12700:@1"}, fill="-"),
        *bands("@1.alpha20000"),
        *columns(),
        part("lastRow", bold=True, borders={"top": "50800:@1"}, fill="-"),
        part("firstRow", bold=True, borders={"bottom": "25400:@1"}, fill="-"),
    ],
    "medium1": [
        part("wholeTbl", "dk1", borders={f"{OUTER} insideH": "12700:@1", "insideV": "-"}, fill="lt1"),
        *bands("@1.tint20000"),
        *columns(),
        part("lastRow", bold=True, borders={"top": "50800:@1"}, fill="lt1"),
        part("firstRow", "lt1", True, fill="@1"),
    ],
    "medium2": [
        part("wholeTbl", "dk1", borders={ALL: "12700:lt1"}, fill="@1.tint20000"),
        *bands("@1.tint40000"),
        *columns("lt1", "@1"),
        part("lastRow", "lt1", True, borders={"top": "38100:lt1"}, fill="@1"),
        part("firstRow", "lt1", True, borders={"bottom": "38100:lt1"}, fill="@1"),
    ],
    "medium3": [
        part(
            "wholeTbl",
            "dk1",
            borders={f"left right {INNER}": "-", "top bottom": "25400:dk1"},
            fill="lt1",
        ),
        *bands("dk1.tint20000"),
        *columns("lt1", "@1"),
        part("lastRow", bold=True, borders={"top": "50800:dk1"}, fill="lt1"),
        part("seCell", "dk1", True),
        part("swCell", "dk1", True),
        part("firstRow", "lt1", True, borders={"bottom": "25400:dk1"}, fill="@1"),
    ],
    "medium4": [
        part("wholeTbl", "dk1", borders={ALL: "12700:@1"}, fill="@1.tint20000"),
        *bands("@1.tint40000"),
        *columns(),
        part("lastRow", bold=True, borders={"top": "25400:@1"}, fill="@1.tint20000"),
        part("firstRow", bold=True, fill="@1.tint20000"),
    ],
    "dark1": [
        part("wholeTbl", "lt1", borders={ALL: "-"}, fill="@1"),
        *bands("@1.shade60000"),
        part("lastCol", bold=True, borders={"left": "25400:lt1"}, fill="@1.shade60000"),
        part("firstCol", bold=True, borders={"right": "25400:lt1"}, fill="@1.shade60000"),
        part("lastRow", bold=True, borders={"top": "25400:lt1"}, fill="@1.shade40000"),
        part("seCell", borders={"left": "-"}),
        part("swCell", borders={"right": "-"}),
        part("firstRow", bold=True, borders={"bottom": "25400:lt1"}, fill="dk1"),
        part("neCell", borders={"left": "-"}),
        part("nwCell", borders={"right": "-"}),
    ],
    "dark2": [
        part("wholeTbl", "dk1", borders={ALL: "-"}, fill="@1.tint20000"),
        *bands("@1.tint40000"),
        *columns(),
        part("lastRow", bold=True, borders={"top": "50800:dk1"}, fill="@1.tint20000"),
        part("firstRow", "lt1", True, fill="@2"),
    ],
}


def main():
    source = open(sys.argv[1], encoding="utf-8").read()
    entry = r'u"(\{[0-9A-F-]+\})"_ustr,\s*std::make_pair\(u"([^"]+)"_ustr, u"([^"]*)"_ustr\)'
    for identifier, family, accent in re.findall(entry, source):
        family, accent = family.replace("-Style-", "").lower(), accent.lower()
        if not accent:
            if family == "dark1":
                # No file of the test suite defines it.
                continue
            family = {"themed1": "none", "themed2": "grid"}.get(family, family)
            accent = "tx1" if family.startswith("light") else "dk1"
        print(identifier, family, accent)
    for family, parts in FAMILIES.items():
        print(f"{family} <tblStyle>{''.join(parts)}</tblStyle>")


if __name__ == "__main__":
    main()

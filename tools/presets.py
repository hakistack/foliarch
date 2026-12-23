#!/usr/bin/env python3
"""Pack LibreOffice's definitions of preset shapes, and of the outlines that
text is bent to, into one line per shape.

    cd libreoffice-core/oox/source
    tools/presets.py drawingml/customshapes/presetShapeDefinitions.xml \\
        export/presetTextWarpDefinitions.xml > crates/folio-ooxml/src/docx/presets.txt

A line holds, separated by `|`: name, adjustments, guides, text rectangle and
paths. A path starts with its width, height, fill mode and stroke flag.
"""

import sys
import xml.etree.ElementTree as ET

STEPS = {"moveTo": "M", "lnTo": "L", "cubicBezTo": "C", "quadBezTo": "Q", "arcTo": "A", "close": "Z"}


def local(node):
    return node.tag.rsplit("}", 1)[-1]


def guides(shape, name):
    parent = next((n for n in shape if local(n) == name), [])
    return ";".join(f"{n.get('name')}={' '.join(n.get('fmla').split())}" for n in parent)


def path(node):
    fill = node.get("fill", "norm")
    stroke = "0" if node.get("stroke") == "false" else "1"
    words = [node.get("w", "0"), node.get("h", "0"), fill, stroke]
    for step in node:
        words.append(STEPS[local(step)])
        if local(step) == "arcTo":
            words += [step.get(name) for name in ("wR", "hR", "stAng", "swAng")]
        for point in step:
            words += [point.get("x"), point.get("y")]
    return " ".join(words)


def main():
    for shape in (shape for path in sys.argv[1:] for shape in ET.parse(path).getroot()):
        rect = next((n for n in shape if local(n) == "rect"), None)
        area = " ".join(rect.get(side) for side in "ltrb") if rect is not None else "l t r b"
        paths = next(n for n in shape if local(n) == "pathLst")
        parts = [guides(shape, "avLst"), guides(shape, "gdLst"), area]
        print("|".join([local(shape), *parts, ";".join(path(n) for n in paths)]))


if __name__ == "__main__":
    main()

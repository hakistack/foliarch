#!/usr/bin/env python3
"""Packs signs and names of languages for numbers and dates.

Usage: tools/locales.py LIBREOFFICE_CORE

Reads i18npool/source/localedata/data (MPL-2.0) and writes
crates/foliarch-calc/src/locales.txt. Each line has the languages, the signs for
decimals and groups, the words for before and after noon and for true and false,
and the long and short names of days and months. The last fields have the months
as they follow a day, where they differ, and codes: for a short date, for one with
two and with four digits of the year, for the usual long date, for dates with the
short and the long name of the month, for these with the short and the long name
of the day, and for the time.
"""

import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = Path(sys.argv[1]) / "i18npool/source/localedata/data"
trees = {}


def tree(name):
    if name not in trees:
        trees[name] = ET.parse(FOLDER / f"{name}.xml").getroot()
    return trees[name]


def part(name, tag):
    """A section, which can be that of another language."""
    node = tree(name).find(tag)
    if node is not None and node.get("ref"):
        return part(node.get("ref"), tag)
    return node


def names(name, tag):
    """Long and short names of days or months in the calendar of a language."""
    calendars = part(name, "LC_CALENDAR").findall("Calendar")
    usual = [c for c in calendars if c.get("unoid") == "gregorian"] or calendars
    node = usual[0].find(tag)
    if node is None:
        return [], []
    if node.get("ref"):
        return names(node.get("ref").removesuffix("_gregorian"), tag)
    text = lambda key: [item.findtext(key) or "" for item in node]
    return text("DefaultFullName"), text("DefaultAbbrvName")


def date_codes(name):
    """Codes for dates in digits, with the letters of English."""
    codes = {}
    time = ""
    for item in part(name, "LC_FORMAT").findall("FormatElement"):
        code = re.sub(r"\[[^]]*\]", "", item.findtext("FormatCode") or "")
        codes.setdefault(item.get("formatindex"), code)
        kind = [item.get(key) for key in ("usage", "type", "default")]
        if kind == ["TIME", "medium", "true"]:
            clock, noon, _ = re.split(r"(\w+/\w+|$)", code, maxsplit=1)
            letters = str.maketrans("HTUMS", "hhhms")
            time = clock.translate(letters) + ("AM/PM" if noon else "")
    # The code with four digits of the year tells the letters.
    groups = re.findall(r"(\w)(\1*)", re.sub(r'"[^"]*"', "", codes.get("21", "")))
    if sorted(len(rest) + 1 for _, rest in groups)[1:] not in ([1, 4], [2, 4]):
        return ""
    year = next(letter for letter, rest in groups if len(rest) == 3)
    others = [letter for letter, _ in groups if letter != year]
    month = next((letter for letter in others if letter in "MKΜМ"), None)
    if month is None or len(set(others)) != 2:
        return ""
    names = {year: "y", month: "m", next(c for c in others if c != month): "d"}
    after_day = part(name, "LC_CTYPE").findtext("Separators/LongDateDayOfWeekSeparator")

    def english(code):
        out = ""
        for text, letter in re.findall(r'("[^"]*")|(.)', code):
            if letter == "N":
                out += "N"
            elif text:
                out += text[1:-1] if re.fullmatch(r'"[./ -]*"', text) else text
            elif letter.isalpha():
                out += names.get(letter, "?")
            else:
                out += letter
        after = f'"{after_day}"' if after_day else ""
        day = lambda found: ("ddd", "dddd", "dddd" + after)[len(found[0]) - 2]
        return "" if "?" in out else re.sub("N{2,4}", day, out)

    digits = [english(codes.get(index, "")) for index in ("18", "20", "21")]
    digits = ["" if "mmm" in code else code for code in digits]
    named = [english(codes.get(index, "")) for index in ("19", "23", "25", "29", "30")]
    return "|".join([*digits, *named, time])


def main():
    lines = {}
    for file in sorted(FOLDER.glob("*_*.xml")):
        name = file.stem
        signs = part(name, "LC_CTYPE")
        words = part(name, "LC_MISC").find("ReservedWords")
        days, months = names(name, "DaysOfWeek"), names(name, "MonthsOfYear")
        after = names(name, "GenitiveMonths")
        if len(days[0]) != 7 or len(months[0]) != 12:
            continue
        fields = [
            signs.findtext("Separators/DecimalSeparator"),
            signs.findtext("Separators/ThousandSeparator"),
            signs.findtext("TimeAM"),
            signs.findtext("TimePM"),
            words.findtext("trueWord"),
            words.findtext("falseWord"),
            *("|".join(part) for part in (*days, *months)),
            "|".join(after[0]) if after[0] != months[0] else "",
            date_codes(name),
        ]
        tag = "-".join(p for p in name.split("_") if p)
        lines.setdefault("\t".join(field or "" for field in fields), []).append(tag)
    out = "".join(f"{' '.join(tags)}\t{line}\n" for line, tags in lines.items())
    (ROOT / "crates/foliarch-calc/src/locales.txt").write_text(out)


main()

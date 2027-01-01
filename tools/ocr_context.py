#!/usr/bin/env python3
"""Counts which letters follow others, for reading doubtful letters in pictures.

    python3 tools/ocr_context.py context.bin

Needs NumPy, 8 GB of memory and one to two hours, most of it for downloads. The texts are

- 90 books each in Spanish, English, French, German, Italian and Portuguese from Project
  Gutenberg, whose authors, translators and editors all died in 1955 or before. Their texts are
  free of copyright in the United States and where it ends 70 years after death. What Project
  Gutenberg added is removed.
- the articles of Wikinews in the same languages, under Creative Commons Attribution 2.5 or 4.0.
  French ones changed since 2 January 2025 are left out, as they are under another licence.

The file has for each language the runs of up to ORDER letters that occur often enough, sorted,
with how unlikely the last letter is after the others (Witten-Bell smoothing).
`crates/foliarch-ocr/src/context.rs` reads it. It has no texts, and no run longer than ORDER
letters.
"""

import argparse
import bz2
import hashlib
import html
import pathlib
import re
import struct
import time
import unicodedata
import urllib.request
import xml.etree.ElementTree as ElementTree

import numpy as np

# Longest run of letters, and how often one of three letters or more must occur.
ORDER = 6
LEAST = 16
# Letters that the file knows.
LETTERS = 240
# Most letters of one source in one language.
MOST = 30_000_000
DUMP = "https://dumps.wikimedia.org/{0}wikinews/latest/{0}wikinews-latest-pages-articles.xml.bz2"
# Wikinews is closed, so its dumps stay the same. SHA-256 of each.
DUMPS = {
    "es": "035766e8ecb4d94b9b7ad4b3e21d7255a4a27ea3a50586269ef5890473d41fa1",
    "en": "244b51017405cfab4433b8ddb68d7a20be837d219f2569a7b27224ab11a14a1b",
    "fr": "9f42eaba3f51c7b7bafa1bd27079567b77479703b34720fa13c09c033857527a",
    "de": "603c1842b08913b1c992de289a2372096621071490fb6266ae52054791857f9a",
    "it": "13712353889b5481e2e5478f835f92f166a1a4c52ee30613f57e37ac4c5e40a9",
    "pt": "07872a9b50a00f231fcc4b2ab2b0f218622cdee8155940efc36e7d22f97c07c4",
}
# Articles that were changed on this day or later are left out.
ENDS = {"fr": "2025-01-02"}
# Wikimedia refuses programs that do not say who they are.
AGENT = {"User-Agent": "foliarch-ocr-context (https://github.com/hakistack/foliarch)"}
# The mirror of Project Gutenberg for programs.
BOOK = "https://gutenberg.pglaf.org/cache/epub/{0}/pg{0}.txt"
BOOKS = {
    "es": """
        10822 11529 12275 12276 12627 13507 13904 14311 16082 21282 24925 25777 25988 26314
        26506 26655 28002 28592 29014 29137 29703 29770 29831 30122 30280 32364 36253 36940
        37067 37637 39444 39446 39613 40810 42321 43030 43400 45180 45831 47184 48954 49149
        49433 49836 52597 54228 54522 55038 55448 55812 56219 57035 57261 58910 60210 61739
        62984 63328 63424 63767 63816 63922 64058 65034 65685 65937 66514 67137 67705 67843
        68452 69164 71413 71469 71614 72768 73179 73257 74029 74087 75613 75814 76410 76572
        77353 77759 78521 78775 79315 79970
    """,
    "en": """
        268 1592 1939 2133 2376 2706 2966 3091 3171 3244 3973 4929 5914 5940 6926 7159 7380
        7792 8517 9607 10329 11483 12746 14903 16513 16713 18102 18164 20961 21035 21479
        21495 21702 22321 22600 24674 27061 27409 28097 30506 31924 32446 33942 34229 35141
        35310 36507 37231 37242 39011 41922 42905 43825 44267 47757 48237 48458 48758 48994
        49173 49512 50573 51780 51949 53526 54294 54591 55690 55779 56527 56730 56792 57379
        57546 58699 59685 61196 64662 64786 64825 68169 68679 69647 70356 70405 72051 72434
        74192 74669 75181
    """,
    "fr": """
        5082 5711 8876 11199 11589 12950 13247 13654 14693 15871 16812 17271 17419 17501
        18197 18623 18864 19588 21896 21912 27807 28702 30553 31440 31817 31952 34872 35005
        36011 38581 39774 40193 40516 40530 43748 45323 45590 46828 46842 50718 50997 51703
        54089 55456 55855 56461 60610 61390 61697 64067 64119 64614 64939 66674 66771 66787
        67273 68036 68086 68632 69165 69194 70396 70423 71635 71715 71764 71926 72071 72393
        73077 74090 74106 74905 75003 75625 77110 77666 77790 77841 77936 78284 78399 78400
        78438 78478 78720 79506 79514 79532
    """,
    "de": """
        3065 6004 9086 9623 9860 11108 13805 13921 15070 17413 19755 23393 23396 24017 24043
        24206 24677 29376 31294 31461 33329 33864 35181 35192 35318 35635 36862 37945 38033
        38125 39623 39919 40391 40920 42651 43933 44174 44921 45189 46184 46411 46805 46912
        47175 47467 48488 48587 49722 50234 50283 50683 51377 51722 52016 52185 53037 53569
        54560 55895 56164 56546 57293 57872 57952 58851 60089 60353 60522 60579 61480 61584
        62006 63589 63991 64533 66535 67192 67666 67991 69320 70355 70560 70774 75588 76213
        76309 76593 77700 78001 79802
    """,
    "it": """
        7121 9302 10502 16952 17805 17852 17853 17896 25177 25285 25312 26171 27358 27825
        28231 28321 28785 29864 30164 30725 30878 31077 32193 32264 32599 34352 34734 34983
        35660 35801 36165 37099 37123 37783 37986 38204 38259 38637 39389 42237 42335 42387
        43356 44355 45126 46162 46213 46466 46726 46874 46875 47041 47069 47138 47294 48206
        48352 49231 49310 49670 53184 53801 54831 56943 57940 59064 59298 60160 61541 61548
        62384 62901 64106 64810 65028 65586 68766 70952 71446 72596 73083 73236 73667 74265
        75764 75916 76951 77018 79208 79567
    """,
    "pt": """
        11299 13092 14296 14503 14620 15047 16218 16384 17515 18220 20482 20841 21581 21779
        21950 21961 22015 22509 22643 23105 23145 23346 23400 23851 24455 24462 24625 24691
        24824 25240 25537 25635 25844 25945 26025 26777 26850 27255 27350 27364 27541 27599
        27715 28055 28128 28154 28155 28691 28928 29347 29377 29394 29884 29968 29999 30161
        30699 30777 30926 31552 32381 32387 32586 32646 32870 32872 33159 33182 33581 33749
        34290 34756 34963 49367 55797 61653 61665 62624 63534 63655 63943 67561 67935 68691
        68905 68986 70121 70672 70764 70819
    """,
}


def download(url: str) -> bytes:
    request = urllib.request.Request(url, headers=AGENT)
    with urllib.request.urlopen(request, timeout=60) as answer:
        return answer.read()


def book(number: str) -> str:
    """The text of a book without what Project Gutenberg added."""
    text = download(BOOK.format(number)).decode("utf-8", "replace")
    time.sleep(1)
    inside = re.search(
        r"\*\*\* ?START OF TH.*?\*\*\*(.*)\*\*\* ?END OF TH", text, re.DOTALL
    )
    if not inside:
        raise SystemExit(f"book {number} has no marks where its text starts and ends")
    notes = r"(?im)^.*(gutenberg|pgdp|distributed proofread|produced by|transcriber).*$"
    return re.sub(notes, "", inside[1])


def plain(text: str) -> str:
    """The sentences of an article in the markup of MediaWiki."""
    notes = r"<!--.*?-->|<ref[^>/]*/>|<ref.*?</ref>|<(gallery|math|timeline)[^>]*>.*?</\1>"
    text = re.sub(notes, "", text, flags=re.DOTALL)
    for pattern, new in [
        (r"\{\{[^{}]*\}\}|\{\|[^{}]*\|\}", ""),
        (r"\[\[(?:[^\[\]|]*:)[^\[\]]*\]\]", ""),
        (r"\[\[(?:[^\[\]|]*\|)?([^\[\]|]*)\]\]", r"\1"),
    ]:
        # From the inside out.
        count = 1
        while count:
            text, count = re.subn(pattern, new, text)
    text = re.sub(r"\[https?:\S+ ?([^\]]*)\]", r"\1", text)
    text = html.unescape(re.sub(r"<[^>]*>|'''?|https?:\S+", "", text))
    lines = (re.sub(r"^[=:;*# ]+|[= ]+$", "", line).strip() for line in text.split("\n"))
    return "\n".join(
        line
        for line in lines
        if len(line) > 50
        and sum(c.isalpha() or c == " " for c in line) > 0.8 * len(line)
        and not re.search(r"[{|]", line)
    )


def news(language: str) -> str:
    """The articles of Wikinews in a language."""
    data = download(DUMP.format(language))
    if hashlib.sha256(data).hexdigest() != DUMPS[language]:
        raise SystemExit(f"the dump of Wikinews for {language} is not the expected one")
    out = []
    root = ElementTree.fromstring(bz2.decompress(data))
    for page in root.iterfind("{*}page"):
        text = page.findtext("{*}revision/{*}text")
        changed = page.findtext("{*}revision/{*}timestamp")
        is_article = page.findtext("{*}ns") == "0" and page.find("{*}redirect") is None
        if text and is_article and changed < ENDS.get(language, "9"):
            out.append(plain(text))
    return "\n".join(out)


def clean(text: str) -> str:
    """A text with plain marks, one digit for all, and single spaces."""
    text = unicodedata.normalize("NFC", text)
    text = text.translate(str.maketrans("’‘“”–—", "''\"\"--"))
    text = re.sub(r"[_*=|~^\[\]{}<>\\]+", " ", text)
    return re.sub(r"\s+", " ", re.sub(r"\d", "0", text))


def part(texts: list[str]) -> str:
    """At most MOST letters, from the middle of each text and as many of each as there are."""
    out = []
    left = MOST
    for index, text in enumerate(texts):
        text = clean(text)
        count = min(len(text), left // (len(texts) - index))
        start = (len(text) - count) // 2
        out.append(text[start : start + count])
        left -= count
    return " ".join(out)


def short(chance: np.ndarray) -> bytes:
    """Chances as logarithms in steps of 1/16."""
    return np.round(-np.log(chance) * 16).clip(0, 255).astype(np.uint8).tobytes()


def count(codes: np.ndarray, letters: np.ndarray) -> bytes:
    """The runs of letters in the text of a language."""
    places = np.searchsorted(letters, codes).clip(0, len(letters) - 1)
    # The place of each letter from 1, and 0 for rare ones.
    places = np.where(letters[places] == codes, places + 1, 0).astype(np.uint64)
    eight = np.uint64(8)
    kinds = np.arange(1, len(letters) + 1, dtype=np.uint64)
    often = np.bincount(places.astype(np.int64), minlength=len(letters) + 1)[1:]
    chance = (often + 1) / (often.sum() + len(letters))
    out = [kinds.astype(np.uint8).tobytes(), short(chance)]
    runs, is_known = places, places > 0
    for length in range(2, ORDER + 1):
        # Runs are numbers with the last letter in the lowest byte.
        runs = runs[:-1] << eight | places[length - 1 :]
        is_known = is_known[:-1] & (places[length - 1 :] > 0)
        longer, often = np.unique(runs[is_known], return_counts=True)
        # Only those that continue a run of the file.
        start = np.searchsorted(kinds, longer >> eight).clip(0, len(kinds) - 1)
        goes_on = kinds[start] == longer >> eight
        longer, often, start = longer[goes_on], often[goes_on], start[goes_on]
        # How often each run goes on, and with how many letters.
        total = np.bincount(start, often, len(kinds))
        variety = np.bincount(start, minlength=len(kinds))
        if length > 2:
            stays = often >= LEAST
            longer, often, start = longer[stays], often[stays], start[stays]
        # What is left out counts for the letters that the file does not have after a run.
        # Without that, rare ones such as hyphens would seem far too unlikely.
        whole = np.maximum(total + variety, 1)
        rest = (total - np.bincount(start, often, len(kinds)) + variety) / whole
        rest = np.where(total > 0, rest, 1)
        next_kinds = np.bincount(start, minlength=len(kinds))
        out += [short(rest), next_kinds.astype(np.uint8).tobytes()]
        # Mixed with the chance after a letter less.
        end = np.searchsorted(kinds, longer & np.uint64((1 << 8 * (length - 1)) - 1))
        chance = often / whole[start] + rest[start] * chance[end]
        kinds = longer
        out += [(kinds & np.uint64(255)).astype(np.uint8).tobytes(), short(chance)]
    return b"".join(out)


def count_all(texts: list[str]) -> bytes:
    """The file for a text in each language, which share their list of letters."""
    texts = [np.frombuffer(text.encode("utf-32-le"), np.uint32) for text in texts]
    often = sum(np.bincount(text, minlength=0x110000) for text in texts)
    letters = np.sort(np.argsort(-often, kind="stable")[:LETTERS]).astype(np.uint32)
    head = struct.pack("<BBI", len(texts), ORDER, len(letters))
    out = [b"FOLCTX\x01", head, letters.astype("<u4").tobytes()]
    return b"".join(out + [count(text, letters) for text in texts])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("file", type=pathlib.Path)
    file = parser.parse_args().file
    texts = []
    for language, numbers in BOOKS.items():
        books = part([book(number) for number in numbers.split()])
        articles = part([news(language)])
        print(f"{language}: {len(books)} letters of books, {len(articles)} of news", flush=True)
        texts.append(f"{books} {articles}")
    data = count_all(texts)
    file.write_bytes(data)
    print(f"{file}: {len(data)} bytes, SHA-256 {hashlib.sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()

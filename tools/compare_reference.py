#!/usr/bin/env python3
"""Compare Foliarch with LibreOffice on a directory of documents.

LibreOffice is only a reference here; Foliarch never uses it. The steps are:

1. convert every file with Foliarch,
2. write a fontconfig file that gives LibreOffice the substitutes Foliarch chose
   for missing fonts, so that the comparison measures layout, not font choice,
3. convert the files with LibreOffice (kept until the substitutes change),
4. compare page counts and the position of every word.

A word is in place when it is on the same page and at most 2 points away. The
n-th occurrence of a word is compared with the n-th occurrence.

With --pdf, the reference is a PDF beside each document, such as one that Word
wrote, instead of LibreOffice's. Then a second summary covers the files whose PDF
uses only fonts that have a free twin with the same widths, because every other
font puts words elsewhere, whatever the layout does.

Needs soffice, pdftotext, pdffonts and Python 3.9.

    cargo build --release
    tools/compare_reference.py path/to/corpus --work /tmp/compare
    tools/compare_reference.py path/to/corpus --work /tmp/sheets --types xlsx xlsm
    tools/compare_reference.py docxide-pdf/tests/fixtures --work /tmp/word --pdf reference.pdf
"""

import argparse
import collections
import concurrent.futures
import hashlib
import html
import json
import os
import pathlib
import re
import shutil
import subprocess
from xml.sax.saxutils import escape

ROOT = pathlib.Path(__file__).resolve().parent.parent
WORD = re.compile(
    r'<word xMin="([\d.-]+)" yMin="[\d.-]+" xMax="[\d.-]+" yMax="([\d.-]+)">(.*?)</word>|<page '
)
# Fonts whose free twins have the same widths, and free fonts themselves.
TWINS = re.compile(
    "TimesNewRoman|Arial(?!Narrow|Black|Unicode|Rounded)|Calibri(?!-?Light)|CourierNew"
    "|Symbol|Wingdings|Liberation|Carlito|Caladea|DejaVu|OpenSymbol|Noto"
)
TOLERANCE = 2.0
BATCH = 40


def key(path):
    """A file name that is unique even if the corpus repeats names."""
    return f"{hashlib.md5(str(path).encode()).hexdigest()[:8]}-{path.stem}"


def convert_foliarch(args, root, path, out):
    target = out / f"{key(path.relative_to(root))}.pdf"
    command = [args.foliarch, "convert", path, "-o", target, "--overwrite", "--json"]
    try:
        run = subprocess.run(command, capture_output=True, text=True, timeout=120)
        return json.loads(run.stdout)
    except subprocess.TimeoutExpired:
        return {"ok": False, "error": "timeout"}
    except json.JSONDecodeError:
        return {"ok": False, "error": f"crash: {run.stderr[-400:]}"}


def font_configuration(results):
    """Rules that prefer Foliarch's substitute for every family it replaced."""
    chosen = collections.defaultdict(collections.Counter)
    for result in results.values():
        for found in result.get("diagnostics", []):
            match = re.fullmatch(
                r"(.+) is not installed; (.+) was used", found["message"], re.S
            )
            # Writer converts text in symbol fonts itself.
            if match and match[2] != "OpenSymbol":
                chosen[match[1]][match[2]] += 1
    rules = [(name, uses.most_common(1)[0][0]) for name, uses in sorted(chosen.items())]
    rules += [("sans", "Liberation Sans"), ("serif", "Liberation Serif")]
    # A weak binding lets the language of East Asian text win over the family.
    body = "".join(
        f'<match target="pattern"><test name="family"><string>{escape(name)}</string></test>'
        f'<edit name="family" mode="prepend" binding="weak"><string>{escape(used)}</string>'
        "</edit></match>\n"
        for name, used in rules
    )
    return (
        '<?xml version="1.0"?>\n<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">\n'
        f"<fontconfig>\n{body}<include>/etc/fonts/fonts.conf</include>\n</fontconfig>\n"
    )


def convert_reference(args, work, out, index, files):
    """Converts a batch with one process, then retries what is missing."""
    source, profile = work / f"in-{index}", work / f"profile-{index}"
    source.mkdir(exist_ok=True)
    for name, path in files:
        shutil.copy(path, source / f"{name}{path.suffix}")
    environment = {**os.environ, "FONTCONFIG_FILE": str(work / "fonts.conf")}
    command = [
        args.soffice,
        f"-env:UserInstallation=file://{profile}",
        "--headless",
        "--convert-to",
        "pdf",
        "--outdir",
        out,
    ]

    def convert(names, timeout):
        inputs = [source / f"{name}{suffixes[name]}" for name in names]
        try:
            subprocess.run(
                command + inputs, capture_output=True, timeout=timeout, env=environment
            )
        except subprocess.TimeoutExpired:
            subprocess.run(["pkill", "-9", "-f", str(profile)], check=False)

    suffixes = {name: path.suffix for name, path in files}
    names = list(suffixes)
    convert(names, 300)
    for name in names:
        if not (out / f"{name}.pdf").exists():
            convert([name], 60)
    shutil.rmtree(source)
    shutil.rmtree(profile, ignore_errors=True)


def words(path):
    run = subprocess.run(
        ["pdftotext", "-bbox", path, "-"], capture_output=True, errors="replace", text=True
    )
    found, page = [], 0
    for match in WORD.finditer(run.stdout):
        if match[3] is None:
            page += 1
            continue
        # Writer draws list bullets with characters of its own symbol font,
        # and the number of leader dots depends on rounding.
        text = re.sub("[\ue000-\uf8ff●▪■·]", "•", html.unescape(match[3]))
        text = re.sub(r"([._-])\1{3,}", r"\1\1\1", text)
        found.append((text, page, float(match[1]), float(match[2])))
    return page, found


def has_twins(path):
    """Whether every font of a PDF has a twin with the same widths."""
    run = subprocess.run(["pdffonts", path], capture_output=True, errors="replace", text=True)
    names = [line.split()[0].split("+")[-1] for line in run.stdout.splitlines()[2:] if line]
    return bool(names) and all(TWINS.match(name) for name in names)


def compare(name, foliarch, reference):
    pages, own = words(foliarch / f"{name}.pdf")
    expected_pages, expected = words(reference / f"{name}.pdf")
    positions = collections.defaultdict(list)
    for word in own:
        positions[word[0]].append(word)
    seen, found, in_place = collections.Counter(), 0, 0
    for text, page, x, y in expected:
        index = seen[text]
        seen[text] += 1
        if index < len(positions[text]):
            found += 1
            _, own_page, own_x, own_y = positions[text][index]
            near = abs(own_x - x) <= TOLERANCE and abs(own_y - y) <= TOLERANCE
            in_place += own_page == page and near
    return name, {
        "pages": pages,
        "reference_pages": expected_pages,
        "words": len(expected),
        "found": found,
        "in_place": in_place,
    }


def summary(results, compared):
    files = compared.values()
    total = sum(f["words"] for f in files) or 1
    shares = [f["in_place"] / f["words"] for f in files if f["words"]]
    return {
        "files": len(results),
        "converted": sum(r["ok"] for r in results.values()),
        "compared": len(compared),
        "same_page_count": sum(f["pages"] == f["reference_pages"] for f in files),
        "words": total,
        "words_found": round(sum(f["found"] for f in files) / total, 4),
        "words_in_place": round(sum(f["in_place"] for f in files) / total, 4),
        "files_with_text": len(shares),
        "files_with_95_percent_in_place": sum(s >= 0.95 for s in shares),
        "mean_share_in_place": round(sum(shares) / (len(shares) or 1), 4),
    }


def reference_by_libreoffice(args, pool, results, files, reference):
    """Converts the files with LibreOffice unless that was done before."""
    fonts = args.work / "fonts.conf"
    configuration = font_configuration(results)
    if not fonts.exists() or fonts.read_text() != configuration:
        # References made with other substitutes are not comparable.
        for path in reference.glob("*.pdf"):
            path.unlink()
        fonts.write_text(configuration)
    missing = [
        item for item in files.items() if not (reference / f"{item[0]}.pdf").exists()
    ]
    batches = [missing[i : i + BATCH] for i in range(0, len(missing), BATCH)]
    list(
        pool.map(
            lambda batch: convert_reference(args, args.work, reference, *batch),
            enumerate(batches),
        )
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("corpus", type=pathlib.Path)
    parser.add_argument("--work", type=pathlib.Path, required=True)
    parser.add_argument("--types", nargs="+", default=["docx"], help="extensions of the files")
    parser.add_argument("--foliarch", default=ROOT / "target/release/foliarch")
    parser.add_argument("--soffice", default="soffice")
    parser.add_argument("--pdf", help="name of the PDF beside each document to compare with")
    parser.add_argument("--jobs", type=int, default=os.cpu_count())
    args = parser.parse_args()

    foliarch, reference = args.work / "foliarch", args.work / "reference"
    foliarch.mkdir(parents=True, exist_ok=True)
    reference.mkdir(exist_ok=True)
    root = args.corpus.resolve()
    types = {f".{kind.lower()}" for kind in args.types}
    paths = [path for path in sorted(root.rglob("*")) if path.suffix.lower() in types]
    files = {key(path.relative_to(root)): path for path in paths if path.is_file()}
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        converted = pool.map(
            lambda path: convert_foliarch(args, root, path, foliarch), files.values()
        )
        results = dict(zip(files, converted))

        if args.pdf:
            for name, path in files.items():
                if (pdf := path.with_name(args.pdf)).exists():
                    shutil.copy(pdf, reference / f"{name}.pdf")
        else:
            reference_by_libreoffice(args, pool, results, files, reference)

        both = [
            name
            for name in files
            if results[name]["ok"] and (reference / f"{name}.pdf").exists()
        ]
        compared = dict(pool.map(lambda name: compare(name, foliarch, reference), both))
        twins = pool.map(lambda name: has_twins(reference / f"{name}.pdf"), both)
        with_twins = {name for name, found in zip(both, twins) if found}

    totals = summary(results, compared)
    if args.pdf:
        some = [{n: v for n, v in found.items() if n in with_twins} for found in (results, compared)]
        totals["with_twins_of_all_fonts"] = summary(*some)
    failures = {str(files[n]): r["error"] for n, r in results.items() if not r["ok"]}
    report = {"summary": totals, "failures": failures, "files": compared}
    (args.work / "report.json").write_text(json.dumps(report, indent=1))
    print(json.dumps(totals, indent=2))
    print(f"details: {args.work / 'report.json'}")


if __name__ == "__main__":
    main()

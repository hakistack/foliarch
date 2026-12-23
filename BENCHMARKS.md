# Benchmarks

Measured on 2026-12-23 with Folio 0.1.0, LibreOffice 26.8.3.1 and office2pdf
0.12.1, on a cloud machine with 4 processors (Intel Xeon, 2.6 GHz), 8 GB of
memory and Linux 6.1.

## Folio converts a document 5 to 21 times as fast as LibreOffice

Median of 7 runs. Each run is a new process and includes its start. Memory is
the peak of the process.

| Document | Pages | | Folio | LibreOffice | office2pdf |
|---|---|---|---|---|---|
| `tdf121661` | 1 | Time | 0.07 s | 0.37 s | 0.21 s |
| | | Memory | 35 MB | 195 MB | 38 MB |
| `fdo78420` | 23 | Time | 0.11 s | 2.37 s | 0.48 s |
| | | Memory | 36 MB | 234 MB | 73 MB |
| `FDO77715` | 46 | Time | 0.17 s | 1.11 s | 0.66 s |
| | | Memory | 36 MB | 228 MB | 110 MB |
| `testchartoleobjectembeddings` | 90 | Time | 0.25 s | 4.29 s | 1.82 s |
| | | Memory | 48 MB | 395 MB | 374 MB |

The converters do not do the same work. Folio leaves out the charts, diagrams
and one image of the last document, which the others draw at least in part.
office2pdf makes 45 pages of the third document and 83 of the last.

Many small files at once, 200 documents of the corpus chosen at random:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Folio, 1 thread | 0.90 s | 223 | 63 MB |
| Folio, 2 threads | 0.50 s | 399 | 87 MB |
| Folio, 4 threads | 0.32 s | 617 | 140 MB |
| LibreOffice, 1 process | 14.93 s | 13 | 381 MB |

Most of these documents have one page, so this measures the fixed cost of a
file. It says little about long documents.

## The pages mostly match those of LibreOffice, the words less often

The corpus is every DOCX file in the LibreOffice source tree: 2246 files, most
of them written to reproduce one bug. Folio converts 2230. Of the other 16, 4
are encrypted, 4 are ODT files with the wrong name and 8 are damaged or not
Word documents. LibreOffice also converts 2218 of the 2230.

A word is in place when it is on the same page and at most 2 points away from
where LibreOffice puts it.

| Compared with LibreOffice | Same fonts | LibreOffice's own fonts |
|---|---|---|
| Files with the same number of pages | 2151 of 2218 (97.0%) | 2147 of 2218 (96.8%) |
| Files with at least 95% of the words in place | 975 of 1884 (52%) | 927 of 1884 (49%) |
| Share of words in place, mean of all files | 66.2% | 63.7% |
| Share of all words in place | 47.4% | 42.0% |
| Share of all words found on any page | 93.1% | 93.4% |

The first column gives LibreOffice the substitutes that Folio chose for missing
fonts, so it measures layout. The second leaves LibreOffice its own choice, as
[ADR 3](docs/adr/0003-substitute-fonts-by-metrics.md) explains. 1884 files have
text at all.

One early difference moves everything below it, so long documents lower the
share of all words more than short ones do.

Folio reports nothing but replaced fonts for 1133 of the files. In that group,
1108 (97.8%) have the same number of pages, and 677 of the 969 with text (70%)
have at least 95% of the words in place.

## Documents that were not used to tune Folio

185 DOCX files from the tests of office2pdf and rwml, none of which is in the
corpus above. Folio converts 168; the others are 13 damaged archives, 2
encrypted files, one with a DTD and one that is nested too deeply.

| Same fonts | |
|---|---|
| Files with the same number of pages | 166 of 167 |
| Files with at least 95% of the words in place | 108 of 152 (71%) |
| Share of words in place, mean of all files | 86.1% |
| Share of all words in place | 52.4% |

These files led to four fixes: the line height of East Asian fonts, a line
break between a quotation mark and a bracket, the class of East Asian fonts,
and Korean words that stay whole. They are therefore no longer independent. Before the fixes, 166 files
had the same number of pages and 108 had 95% of the words in place too, but the
mean share was 82.4%.

## What these numbers do not say

- LibreOffice is not Word. Where LibreOffice departs from Word on purpose or by
  mistake, Folio may be closer to Word and still count as different.
- Nothing was compared with Word itself, because it does not run here.
- LibreOffice had no hyphenation patterns installed. The 249 files that ask for
  automatic hyphenation were compared without it on both sides.
- pdftotext reports East Asian words 2 to 3 points higher in Folio's PDF than in
  LibreOffice's although they are drawn at the same height. Such words count as
  displaced.
- Only positions of words are compared. Images, borders and colours were looked
  at by eye on a small sample.
- Nothing was measured on Windows or macOS.

## Reproduce

```sh
cargo build --release
tools/benchmark.py a.docx b.docx --batch directory/ --office2pdf path/to/office2pdf
tools/compare_reference.py path/to/corpus --work /tmp/compare
```

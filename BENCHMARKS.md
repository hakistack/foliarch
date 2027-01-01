# Benchmarks

Measured on 2026-12-23 with Foliarch 0.1.0, which was called Oficrab then,
LibreOffice 26.8.3.1 and office2pdf 0.12.1, on a cloud machine with 4 processors
(Intel Xeon, 2.6 GHz), 8 GB of memory and Linux 6.1.

## Foliarch converts a document 5 to 21 times as fast as LibreOffice

Median of 7 runs. Each run is a new process and includes its start. Memory is
the peak of the process.

| Document | Pages | | Foliarch | LibreOffice | office2pdf |
|---|---|---|---|---|---|
| `tdf121661` | 1 | Time | 0.08 s | 0.76 s | 0.22 s |
| | | Memory | 36 MB | 218 MB | 37 MB |
| `fdo78420` | 23 | Time | 0.12 s | 2.57 s | 0.51 s |
| | | Memory | 38 MB | 236 MB | 73 MB |
| `FDO77715` | 46 | Time | 0.19 s | 1.34 s | 0.69 s |
| | | Memory | 38 MB | 230 MB | 110 MB |
| `tdf93284` | 76 | Time | 0.12 s | 0.66 s | 0.16 s |
| | | Memory | 38 MB | 203 MB | 35 MB |
| `testchartoleobjectembeddings` | 90 | Time | 0.39 s | 4.65 s | 1.85 s |
| | | Memory | 52 MB | 399 MB | 374 MB |

The converters do not do the same work. LibreOffice makes 91 pages of the last
document. office2pdf makes 45 pages of the third one and 83 of the last, and
the PDF it writes for the fourth has only 2 KB.

Many small files at once, 200 documents of the corpus chosen at random:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 1.43 s | 140 | 182 MB |
| Foliarch, 2 threads | 0.79 s | 252 | 205 MB |
| Foliarch, 4 threads | 0.43 s | 462 | 253 MB |
| LibreOffice, 1 process | 17.80 s | 11 | 405 MB |

Most of these documents have one page, so this measures the fixed cost of a
file. It says little about long documents.

## Workbooks take half to a twentieth of LibreOffice's time

Measured in the same way.

| Workbook | Pages | | Foliarch | LibreOffice | office2pdf |
|---|---|---|---|---|---|
| `tdf118668` | 3 | Time | 0.08 s | 0.44 s | 0.36 s |
| | | Memory | 37 MB | 172 MB | 96 MB |
| `forum-mso-de-104083` | 54 | Time | 0.25 s | 0.94 s | 8.18 s |
| | | Memory | 41 MB | 240 MB | 454 MB |
| `forum-mso-en4-134670` | 87 | Time | 0.27 s | 6.32 s | 2.87 s |
| | | Memory | 38 MB | 211 MB | 667 MB |
| `column-style-autofilter` | 976 | Time | 1.38 s | 2.65 s | 14.54 s |
| | | Memory | 100 MB | 324 MB | 2352 MB |

LibreOffice makes 60 pages of the second workbook and 977 of the last one. It
also calculates some formulas again; Foliarch only does that without a stored result.

200 workbooks of the corpus chosen at random, most of them with one or two
pages:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 1.03 s | 194 | 72 MB |
| Foliarch, 2 threads | 0.51 s | 394 | 93 MB |
| Foliarch, 4 threads | 0.33 s | 614 | 136 MB |
| LibreOffice, 1 process | 18.42 s | 11 | 383 MB |

## Presentations take a sixth to a thirteenth of LibreOffice's time

Measured in the same way. All three converters make the same number of pages.

| Presentation | Pages | | Foliarch | LibreOffice | office2pdf |
|---|---|---|---|---|---|
| `tdf137691_dataTable` | 1 | Time | 0.08 s | 0.48 s | 0.24 s |
| | | Memory | 38 MB | 191 MB | 43 MB |
| `tdf104788` | 6 | Time | 0.07 s | 0.69 s | 0.24 s |
| | | Memory | 37 MB | 220 MB | 44 MB |
| `slide-section-test` | 13 | Time | 0.09 s | 1.14 s | 0.30 s |
| | | Memory | 40 MB | 258 MB | 56 MB |
| `office2pdf_introduction_ko` | 30 | Time | 0.67 s | 5.37 s | 5.46 s |
| | | Memory | 69 MB | 509 MB | 455 MB |
| `customGeo` | 48 | Time | 0.99 s | 11.95 s | 13.47 s |
| | | Memory | 41 MB | 706 MB | 505 MB |

200 presentations of the corpus chosen at random, most of them with one slide:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 0.90 s | 222 | 40 MB |
| Foliarch, 2 threads | 0.53 s | 375 | 68 MB |
| Foliarch, 4 threads | 0.32 s | 623 | 128 MB |
| LibreOffice, 1 process | 44.28 s | 4.5 | 394 MB |

## Word documents come closer to Word than LibreOffice's

The tests of [docxide-pdf](https://github.com/sverrejb/docxide-pdf) (`a4f7f49`)
contain 1375 documents that can be read, each with the PDF file that Word made of it.
1096 are small tests of single rules, the others were collected on the web. A word is
in place when it is on the same page and at most 2 points away from where Word puts it.

In 612 of the 1362 documents with text, some fonts of Word have no twin here, and other
fonts put words elsewhere whatever the layout does. The first table therefore covers the 750 documents
with text whose fonts all have a free twin with the same widths, such as Carlito for
Calibri.

| Fonts of the same width | Foliarch | Foliarch on 2026-12-24 | WordCraft | LibreOffice |
|---|---|---|---|---|
| Same number of pages | 733 of 750 | 727 of 750 | 735 of 750 | 726 of 746 |
| All words in place | 480 | 309 | 472 | 307 |
| At least 95% of the words in place | 525 (70%) | 352 (47%) | 502 (67%) | 341 (46%) |
| Share of words in place, mean of all files | 84.4% | 69.9% | 83.4% | 68.6% |

| All documents | Foliarch | Foliarch on 2026-12-24 | WordCraft | LibreOffice |
|---|---|---|---|---|
| Same number of pages | 1319 of 1375 | 1310 of 1375 | 1323 of 1375 | 1301 of 1371 |
| At least 95% of the words in place | 764 of 1362 | 505 of 1362 | 733 of 1362 | 485 of 1358 |
| Share of words in place, mean of all files | 72.0% | 58.5% | 72.3% | 57.1% |

The rules that made the difference were found with these documents, so the numbers
show how well Foliarch follows them and not how well it does on others. WordCraft
(`2ae361d`) was tuned on some of them too. Nothing here was measured on documents that
neither had seen.

## The pages mostly match those of LibreOffice, the words less often

The corpus is every DOCX file in the LibreOffice source tree: 2246 files, most
of them written to reproduce one bug. Foliarch converts 2230. Of the other 16, 4
are encrypted, 4 are ODT files with the wrong name and 8 are damaged or not
Word documents. LibreOffice also converts 2218 of the 2230.

A word is in place when it is on the same page and at most 2 points away from
where LibreOffice puts it. LibreOffice gets the substitutes that Foliarch chose for
missing fonts, as [ADR 3](docs/adr/0003-substitute-fonts-by-metrics.md) explains.

| Compared with LibreOffice, same fonts | Rules of Word | Before, on 2026-12-24 |
|---|---|---|
| Files with the same number of pages | 2173 of 2218 (98.0%) | 2176 of 2218 (98.1%) |
| Files with at least 95% of the words in place | 1163 of 1884 (62%) | 1234 of 1884 (65%) |
| Share of words in place, mean of all files | 76.0% | 79.4% |
| Share of all words in place | 54.5% | 56.1% |
| Share of all words found on any page | 97.9% | 97.9% |

The share went down on purpose: these documents now follow Word where LibreOffice does
not. [LIBREOFFICE-MAPPING.md](LIBREOFFICE-MAPPING.md) lists the rules. Documents without
styles or defaults, which programs write and Word does not, changed most. 1884 files
have text at all.

One early difference moves everything below it, so long documents lower the
share of all words more than short ones do.

## Pages of workbooks match as often

The corpus is every XLSX and XLSM file in the LibreOffice source tree: 555 files,
of which Foliarch converts 552. The content of the other three is no workbook. LibreOffice also converts 549 of the 552. The
control set is 153 workbooks from the tests of office2pdf. Foliarch converts 134 of
them; the others are 15 damaged or hostile files, 3 encrypted ones and one with
more than 20,000 pages. LibreOffice's result for one of the 134 is missing.

| Compared with LibreOffice, same fonts | Corpus | Control set |
|---|---|---|
| Files with the same number of pages | 541 of 549 (98.5%) | 129 of 133 (97.0%) |
| Files with at least 95% of the words in place | 303 of 518 (58%) | 83 of 128 (65%) |
| Share of words in place, mean of all files | 84.7% | 84.4% |
| Share of all words in place | 84.3% | 95.6% |
| Share of all words found on any page | 98.7% | 99.4% |

The most common differences are deliberate: LibreOffice builds pivot tables anew,
calculates some formulas again and aligns errors and truth values at the right.
[LIBREOFFICE-MAPPING.md](LIBREOFFICE-MAPPING.md) lists them.

The control set led to three fixes: names and tables in the formulas of
conditions, text in shapes that are too low for it, and one text that thousands
of cells share. It is therefore no longer independent. Before the first two,
which move few words, the number of pages was the same.

## Presentations have the same pages, but only two thirds of the words in place

The corpus is 566 PPTX, PPTM, PPSX and POTX files from the LibreOffice source
tree, of which Foliarch converts 562. The other 4 are damaged or no presentations. LibreOffice also converts 561 of
the 562. The control set is 95 presentations from the tests of office2pdf. Foliarch
converts 84 of them; the other 11 are damaged archives.

| Compared with LibreOffice, same fonts | Corpus | Control set |
|---|---|---|
| Files with the same number of pages | 561 of 561 | 84 of 84 |
| Files with at least 95% of the words in place | 218 of 366 (60%) | 47 of 71 (66%) |
| Share of words in place, mean of all files | 71.0% | 85.7% |
| Share of all words in place | 67.2% | 59.7% |
| Share of all words found on any page | 97.3% | 89.8% |

The number of pages says little here, because each slide is one page. The 215
words that are missing are mostly text that both show, but write or divide into
words differently.

The control set led to four fixes: the style of a shape against that of its
placeholder, the character properties that a paragraph sets for itself, slides
without a master, and shades with `a:gamma`. It is therefore no longer
independent. Before them, 58.8% of all words were in place and the mean was 84.6%.

## SmartArt without a drawing is close to that of Office

Most files store the drawing that Office made of a diagram. Foliarch arranged the
diagrams of the presentations in the corpus without looking at it, and the
result was compared with that drawing. The rules were found with the same
diagrams, so this shows how well they are described, and not how well unknown
ones come out.

| Compared with the drawings by Office | |
|---|---|
| Shapes at most 1 mm away | 560 of 657 |
| Texts with the same font size | 86 of 110 |
| Texts whose font size differs by at most 1 point or 10% | 103 of 110 |

Three diagrams were dropped because the result could not be right, and five
have a layout that Foliarch does not know. Both cases are reported. In the 37
presentations and 2 documents of the corpus that have no such drawing, every
diagram could be arranged.

## Calculated cells agree with the results of Excel

The results of all formulas were taken out of the workbooks of both sets, Foliarch
calculated them, and the results were compared with those that the files had
stored. The time was set to 2026-12-23. 144 workbooks have formulas. The
comparison was also used to find mistakes, so it is not an independent check.

| Cells | |
|---|---|
| The same result | 28,788 |
| Another result | 1,843 |
| Left empty and reported | 477 |

The other results have these reasons:

- 1,528 are in `tdf171828`, stored by LibreOffice, whose names did not reach the
  row above, so that most of its table of payments is blank. Foliarch fills it; the
  rows that were checked by hand are right.
- 209 are in `NumberFormatTests` and differ from Excel: fractions with other
  characters around the slash, and formats that start with a comma.
- The others were out of date when the file was saved, depend on today, need a
  sheet that is not in the file, were `#NAME?` because an old version did not
  know the function, or were stored as text or in another way by the program
  that wrote the file.

Of the cells left empty, 276 calculate with every cell of two whole columns, 66
need `FORECAST.ETS`, 54 call a function in another workbook, and the rest are
spread over 25 workbooks.

In 108 workbooks, all cells have the same result. Their pages are the same with
and without the stored results, compared as images with 50 dpi.

The functions were also compared with the test documents of LibreOffice
(`sc/qa/unit/data/functions`), which led to several fixes, among them `MOD` of
large numbers and lists in braces.

The financial functions were compared with results of Excel 2010 that the library
ExcelFinancialFunctions publishes for its own tests. Its rules were followed when
these functions were written, but its results are Excel's. The files contain some
calculations twice.

| Calculations with 52 functions | |
|---|---|
| The same result, to 12 digits | 199,345 |
| Nearly the same: `XIRR`, `RATE`, `ODDFYIELD` | 28 |
| Not calculated: `XIRR` | 2 |

The 28 results differ by less than 0.00000001. Excel searches for these rates and
stops earlier.

## Spreadsheets of OpenDocument take a quarter of LibreOffice's time

Measured in the same way on 2026-12-24. office2pdf does not read them.

| Spreadsheet | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| `tdf103734` | 5 | Time | 0.08 s | 0.48 s |
| | | Memory | 38 MB | 172 MB |
| `tdf119343` | 40 | Time | 0.18 s | 0.70 s |
| | | Memory | 38 MB | 181 MB |
| `scMathFunctions3` | 208 | Time | 0.20 s | 0.86 s |
| | | Memory | 39 MB | 185 MB |
| `scBigFile` | 1328 | Time | 1.76 s | 8.13 s |
| | | Memory | 75 MB | 385 MB |

LibreOffice makes 6 pages of the first one. 200 files of the corpus chosen at random:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 7.56 s | 26 | 119 MB |
| Foliarch, 2 threads | 4.53 s | 44 | 143 MB |
| Foliarch, 4 threads | 4.29 s | 46 | 203 MB |
| LibreOffice, 1 process | 23.67 s | 8 | 418 MB |

One encrypted file is refused by Foliarch.

## Documents of Word 97 to 2003 take a fifth of LibreOffice's time or less

Measured in the same way on 2026-12-25, on another machine with 8 processors, of which 4
were used. office2pdf does not read these documents.

| Document | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| `60279` | 2 | Time | 0.08 s | 0.37 s |
| | | Memory | 52 MB | 195 MB |
| `saved-by-table` | 18 | Time | 0.09 s | 0.45 s |
| | | Memory | 53 MB | 207 MB |
| `53379` | 29 | Time | 0.12 s | 2.22 s |
| | | Memory | 57 MB | 448 MB |
| `Bug61268` | 136 | Time | 1.53 s | 53.26 s |
| | | Memory | 126 MB | 2327 MB |

LibreOffice makes 138 pages of the last one. 200 files of the corpus chosen at random:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 0.91 s | 219 | 157 MB |
| Foliarch, 2 threads | 0.56 s | 357 | 165 MB |
| Foliarch, 8 threads | 0.35 s | 568 | 312 MB |
| LibreOffice, 1 process | 12.96 s | 15 | 375 MB |

Foliarch left out one of the 200, a template whose extension `.dot` it did not know then.

## Pages of old Word documents match in 19 of 20 files

The corpus is 360 files with the extension `.doc` or `.dot` from the tests of
LibreOffice, many of them damaged on purpose. Foliarch converts 265. The others are damaged,
encrypted, older than Word 97 or no Word documents. The control set is 160 files from the
tests of Apache POI (`ae74620`). Foliarch converts 135 of them and refuses 14 of Word 6, 95
and 2, 3 encrypted ones and 8 that are damaged or something else.

| Compared with LibreOffice, same fonts | Corpus | Control set |
|---|---|---|
| Files with the same number of pages | 238 of 249 (95.6%) | 127 of 135 (94.1%) |
| Files with at least 95% of the words in place | 135 of 221 (61%) | 72 of 124 (58%) |
| Share of words in place, mean of all files | 78.3% | 76.8% |
| Share of all words in place | 76.4% | 32.2% |
| Share of all words found on any page | 98.4% | 98.7% |

A few long documents hold most words of the control set, and one early difference moves
everything after it. The numbers of the control set hardly changed when its files led to
two fixes: names of fields in other languages, and changes that authors made to the
formatting of their own text. Since then it is no longer independent.

LibreOffice itself differs from Word here, too. After a title, for example, it gives an
empty line the size of the title in some files, although the file states another one.
No PDF files that Word made of such documents were available, so how close Foliarch comes to
Word is not known.

## Workbooks of Excel 97 to 2003 take a fifth to seven tenths of LibreOffice's time

Measured in the same way on 2026-12-25 on the machine with 8 processors, best of 5 runs.
office2pdf does not read these workbooks.

| Workbook | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| `general` | 20 | Time | 0.08 s | 0.34 s |
| | | Memory | 53 MB | 186 MB |
| `49423` | 80 | Time | 0.10 s | 0.52 s |
| | | Memory | 55 MB | 180 MB |
| `xor` | 70 | Time | 0.45 s | 0.65 s |
| | | Memory | 58 MB | 201 MB |
| `florida_data.ashx` | 261 | Time | 0.74 s | 1.40 s |
| | | Memory | 60 MB | 226 MB |

The 175 workbooks among 200 files of the corpus chosen at random:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 4.73 s | 37 | 159 MB |
| Foliarch, 2 threads | 2.75 s | 64 | 236 MB |
| Foliarch, 8 threads | 1.74 s | 101 | 362 MB |
| LibreOffice, 1 process | 21.11 s | 8 | 450 MB |

The other 25 are damaged on purpose or no workbooks, and Foliarch refuses them.

## Pages of old Excel workbooks match in 99 of 100 files of the corpus and 93 of the others

The corpus is 348 files with the extension `.xls` from the tests of LibreOffice. Foliarch
converts 308. Of the others, 30 are no workbooks, 3 are older than Excel 97, and 7 are
damaged. The second set is 419 files from the tests of Apache POI (`ae74620`). Foliarch
converts 393 and refuses 5 encrypted ones, 5 older than Excel 97 and 16 that are damaged
or something else.

| Compared with LibreOffice, same fonts | Corpus | Apache POI |
|---|---|---|
| Files with the same number of pages | 305 of 308 (99.0%) | 365 of 393 (92.9%) |
| Files with at least 95% of the words in place | 127 of 295 (43%) | 80 of 355 (23%) |
| Share of words in place, mean of all files | 63.5% | 49.3% |
| Share of all words in place | 88.1% | 50.8% |
| Share of all words found on any page | 97.3% | 93.6% |

Most differences in place have one cause. Excel gives columns without a width whole
pixels in multiples of 8 (Microsoft KB 214123), and Foliarch does the same. LibreOffice gives
them another width, and it leaves other margins in cells. When Foliarch copied both for a
test, 92.9% of the words of the corpus were in place instead of 87.2%. No PDF files that
Excel made of such workbooks were available, so how close Foliarch comes to Excel is not
known. The files of Apache POI led to some fixes, so that they are no independent control.

## Binary workbooks take a sixth to a half of LibreOffice's time

XLSB files, measured in the same way on 2026-12-26 on the machine with 8 processors, best of
5 runs. office2pdf does not read them. The files come from public repositories on GitHub.

| Workbook | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| `charts` | 1 | Time | 0.07 s | 0.42 s |
| | | Memory | 55 MB | 210 MB |
| `multisheet_paginated` | 30 | Time | 0.10 s | 0.49 s |
| | | Memory | 55 MB | 193 MB |
| `10x10000` | 186 | Time | 0.66 s | 1.51 s |
| | | Memory | 73 MB | 240 MB |
| `65K_Records_Data` | 4098 | Time | 8.48 s | 20.45 s |
| | | Memory | 754 MB | 982 MB |

100 files chosen at random, among them some of the largest:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 45.72 s | 2.2 | 2610 MB |
| Foliarch, 2 threads | 34.54 s | 2.9 | 2774 MB |
| Foliarch, 8 threads | 32.88 s | 3.0 | 3234 MB |
| LibreOffice, 1 process | 178.25 s | 0.6 | 2960 MB |

More threads help little here, because one workbook has 15,144 pages and takes about 30 s
and 2.5 GB alone.

## Pages of binary workbooks match in 97 of 100 files of one set and 93 of the other

The first set is 123 files from the tests of LibreOffice, Apache POI, calamine, Apache Tika
and ExcelDataReader. Foliarch converts 122. The second is 462 files that a search on GitHub
found. Some of them have the names of files in the first set. Foliarch converts 457. Of the
six that it refuses, two have a damaged record for their sheets and four do not say what
their parts are.

| Compared with LibreOffice, same fonts | Tests of readers | GitHub |
|---|---|---|
| Files with the same number of pages | 116 of 120 (96.7%) | 423 of 454 (93.2%) |
| Files with at least 95% of the words in place | 53 of 105 (50%) | 158 of 425 (37%) |
| Share of words in place, mean of all files | 72.8% | 62.2% |
| Share of all words in place | 94.1% | 48.3% |
| Share of all words found on any page | 98.5% | 97.2% |

Both sets led to fixes, so that neither is an independent control. LibreOffice does not draw
the data bars, colour scales, icons, table styles and sparklines of these files; Foliarch does,
which was only checked by eye. No PDF files that Excel made of them were available.

## Presentations of PowerPoint 97 to 2003 take a fourth to a fortieth of LibreOffice's time

Measured in the same way on 2026-12-25 on the machine with 8 processors, best of 5 runs.
Both make the same number of pages. office2pdf does not read these presentations.

| Presentation | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| `47261` | 14 | Time | 0.08 s | 0.36 s |
| | | Memory | 54 MB | 144 MB |
| `53446` | 29 | Time | 0.14 s | 1.07 s |
| | | Memory | 60 MB | 170 MB |
| `customGeo` | 48 | Time | 0.29 s | 2.71 s |
| | | Memory | 60 MB | 231 MB |
| `42474-2` | 68 | Time | 0.11 s | 5.15 s |
| | | Memory | 58 MB | 443 MB |

100 of the files of Apache POI chosen at random:

| Converter | Time | Files per second | Memory |
|---|---|---|---|
| Foliarch, 1 thread | 1.68 s | 52 | 180 MB |
| Foliarch, 2 threads | 0.85 s | 104 | 198 MB |
| Foliarch, 8 threads | 0.44 s | 200 | 348 MB |
| LibreOffice, 1 process | 27.65 s | 3 | 494 MB |

Foliarch converts 88 of the 100 and LibreOffice 91.

## Old presentations have the same pages, but only two thirds of the words in place

The corpus is 73 files with the extension `.ppt` from the tests of LibreOffice. Foliarch
converts 47. Of the others, 8 are no presentations and 18 are damaged, most of them on
purpose. The second set is 147 files from the tests of Apache POI (`ae74620`). Foliarch
converts 124 and refuses 10 encrypted ones, 2 older than PowerPoint 97, one that exceeds
the limit for expanded data and 10 that are damaged. LibreOffice makes PDF files of 117
of the 124.

| Compared with LibreOffice, same fonts | Corpus | Apache POI |
|---|---|---|
| Files with the same number of pages | 46 of 47 | 117 of 117 |
| Files with at least 95% of the words in place | 11 of 28 (39%) | 31 of 105 (30%) |
| Share of words in place, mean of all files | 67.0% | 68.5% |
| Share of all words in place | 40.7% | 48.9% |
| Share of all words found on any page | 65.0% | 94.6% |

A presentation has as many pages as slides, so the number of pages proves little. The
one file that differs is damaged and names two slides that it does not have. One Chinese
file has 690 of the 705 words that are missing from the corpus: LibreOffice leaves gaps
between Chinese and Latin letters, and pdftotext then divides the lines into other
words. Elsewhere, bullets that touch their word and characters of symbol fonts count as
missing. No PDF files that PowerPoint made of such presentations were available, so how
close Foliarch comes to PowerPoint is not known. The files of Apache POI led to some fixes,
so that they are no independent control.

## Pages of OpenDocument spreadsheets match in 99 of 100 files

The corpus is 822 files from the tests of LibreOffice, 42 of them in a single XML
file. Foliarch refuses 11: 8 are encrypted, and 3 are something else. The control set is 212 files
from the tests of ODF Toolkit, PhpSpreadsheet, pandas, calamine and odfpy. Foliarch
refuses 6 of them, and LibreOffice made no PDF of 3 others. Four more files were left
out. They fill a sheet to its end, and the machine stopped while LibreOffice
converted them.

| Compared with LibreOffice, same fonts | Corpus | Control set |
|---|---|---|
| Files with the same number of pages | 804 of 811 (99.1%) | 200 of 203 (98.5%) |
| Files with at least 95% of the words in place | 601 of 805 (75%) | 134 of 201 (67%) |
| Share of words in place, mean of all files | 91.7% | 88.1% |
| Share of all words in place | 91.9% | 13.4% |
| Share of all words found on any page | 98.2% | 99.1% |

A single table in Chinese has 83% of all words in the control set. Foliarch divides
it into 1288 pages instead of 1264, which moves its words. Without this file the
share is 75.8%.

The control set found three mistakes that the corpus, written by LibreOffice, could
not show: styles without a parent, single rows that shrink, and rows whose cells mix
scripts. Before the fixes, 197 files had the same number of pages and the mean
share was 72.1%. The control set is therefore no longer independent. In its
charts, long names of categories stand on two lines where LibreOffice turns them.

Some files show random numbers or the current date, and LibreOffice calculates
some formulas again. Their words can never match.

## OpenDocument texts, presentations and RTF take a tenth of LibreOffice's time

Measured in the same way on 2026-12-25, on a machine with 8 processors. Each time is the best of
five.

| Document | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| `tdf152307.odt` | 15 | Time | 0.07 s | 1.74 s |
| | | Memory | 55 MB | 241 MB |
| `CREDITS.fodt` | 77 | Time | 0.27 s | 2.19 s |
| | | Memory | 82 MB | 286 MB |
| `tdf120731` | 126 | Time | 0.23 s | 0.80 s |
| | | Memory | 56 MB | 220 MB |
| `placeholder-box-textalignment` | 10 | Time | 0.05 s | 0.40 s |
| | | Memory | 53 MB | 190 MB |
| `AllTransitions` | 76 | Time | 0.07 s | 0.49 s |
| | | Memory | 54 MB | 187 MB |
| `tdf124722.rtf` | 22 | Time | 0.09 s | 0.65 s |
| | | Memory | 53 MB | 211 MB |

LibreOffice makes 78 pages of the second one. 100 files of each kind chosen at random:

| Converter | ODT | ODP | RTF |
|---|---|---|---|
| Foliarch, 1 thread | 0.41 s | 0.29 s | 0.25 s |
| Foliarch, 8 threads | 0.16 s | 0.14 s | 0.12 s |
| LibreOffice, 1 process | 5.89 s | 6.25 s | 2.86 s |

Foliarch refuses 2 of these ODT files and 4 of the RTF files, which are damaged on purpose or
encrypted.

## Pages of OpenDocument texts and presentations match, their words in three quarters

The corpus is the files with the extensions `.odt`, `.fodt`, `.odp`, `.fodp` and `.rtf` from the
tests of LibreOffice: 2,087 texts, 386 presentations and 658 RTF files. The control set is one of
each content from the tests of Apache Tika, ODF Toolkit, pandoc and odfpy: 175, 37 and 64.

| Compared with LibreOffice, same fonts | ODT | ODP | RTF |
|---|---|---|---|
| Files with the same number of pages | 1974 of 2043 (96.6%) | 380 of 380 | 593 of 612 (96.9%) |
| Files with at least 95% of the words in place | 1039 of 1718 (60%) | 135 of 206 (66%) | 345 of 517 (67%) |
| Share of words in place, mean of all files | 74.0% | 76.4% | 75.9% |
| Share of all words in place | 71.6% | 77.1% | 41.2% |
| Share of all words found on any page | 95.8% | 96.7% | 91.5% |

| Control set | ODT | ODP | RTF |
|---|---|---|---|
| Files with the same number of pages | 164 of 166 (98.8%) | 34 of 34 | 62 of 62 |
| Files with at least 95% of the words in place | 120 of 150 (80%) | 12 of 30 (40%) | 31 of 57 (54%) |
| Share of words in place, mean of all files | 91.1% | 68.5% | 73.0% |
| Share of all words found on any page | 96.9% | 72.9% | 99.2% |

The presentations were converted a day after LibreOffice did it, so words of the present date count
as missing. A presentation has as many pages as slides, so their number proves little. Most of the RTF files
with another number of pages are damaged on purpose. One text in Chinese has most of the words of
the control set: Foliarch makes 648 pages of it instead of 788.

The control set led to fixes, such as the usual style of objects on slides, so it is no longer
independent. Nothing was compared with Word, so how close Foliarch comes to it in RTF files is not
known. The LibreOffice used here has no equations: it leaves them empty, and those of Foliarch were
looked at by eye. In four presentations of the control set LibreOffice sets letters apart, which
pdftotext takes for other words; the letters are the same.

## OpenDocument drawings take a fifteenth of LibreOffice's time and look like its pages in most files

The corpus is the 81 files with the extensions `.odg` and `.fodg` from the tests of LibreOffice, most
of them with one shape. The control set is 154 drawings from public repositories on GitHub, such as
diagrams, plans and labels. Measured on 2026-12-26 in the same way.

| Compared with LibreOffice, same fonts | Corpus | Control set |
|---|---|---|
| Files with the same number of pages | 77 of 77 | 148 of 149 |
| Files with at least 95% of the words in place | 17 of 33 (52%) | 73 of 112 (65%) |
| Share of words in place, mean of all files | 64.0% | 83.4% |
| Share of all words in place | 58.5% | 79.1% |
| Share of all words found on any page | 85.2% | 89.2% |

Words say little about drawings, so pictures of the first four pages were compared, too: the area
that differs, as a share of the area that LibreOffice does not leave white. It is under 10% in
52 of 77 files of the corpus and in 115 of 149 files of the control set. Many pages with more have
only a few thin lines, a scene with solid bodies, or no styles, for which LibreOffice takes those
of its newest template. The control set led to many fixes, so it is no longer independent.

| Converter | 3 pages (`3page`) | 77 files of the corpus |
|---|---|---|
| Foliarch, 1 thread | 0.05 s, 54 MB | 0.35 s |
| Foliarch, 8 threads | | 0.16 s |
| LibreOffice, 1 process | 0.36 s, 184 MB | 5.34 s |

## Pages of CSV files match unless Foliarch keeps what Calc rewrites

The corpus is 138 CSV and TSV files: 68 from the tests of LibreOffice, 47 lists of
interfaces from its `qadevOOo/objdsc`, 7 from the `csv` crate, 3 from rwml, and 13
written for this purpose. The control set is 48 other lists from `qadevOOo/objdsc`,
which are simple and were not used to tune Foliarch.
LibreOffice was asked to detect the separator and the encoding
(`--infilter="Text - txt - csv (StarCalc):DETECT,34,DETECT,1,,0,false,false"`).

| Compared with LibreOffice, same fonts | Corpus | Control set |
|---|---|---|
| Files with the same number of pages | 135 of 138 (97.8%) | 48 of 48 |
| Files with at least 95% of the words in place | 106 of 138 (77%) | 48 of 48 |
| Share of all words in place | 95.6% | 100% |
| Share of all words found on any page | 98.6% | 100% |

Most differences are deliberate: values stay as written, formulas are not
calculated, and spaces and colons do not separate fields.

| Table with 8 columns | Pages | | Foliarch | LibreOffice |
|---|---|---|---|---|
| 10,000 rows | 378 | Time | 1.6 s | 3.1 s |
| | | Memory | 75 MB | 286 MB |
| 100,000 rows | 3774 | Time | 16.5 s | 32.2 s |
| | | Memory | 639 MB | 917 MB |

## Foliarch reads clean scans as well as Tesseract and poor photos much better

Measured on 2026-12-31 with the models of `tools/ocr_models.py`, among them the reader for
handwriting, and Tesseract 5.5.0 with its most accurate models (`tessdata_best`) and its fast
ones. The pages are scans with 300 dpi from
the tests of UNLV and ISRI: Spanish newspapers, and English letters, magazines and
newspapers, whose text was typed by hand. What is outside of the zones with
known text was made white. The pages cannot be published here, because their rights
are reserved.

A word is found when it is anywhere on the page, exactly as written apart from
punctuation at its ends. "In order" is the longest common sequence of words. Words that are
divided at the end of a line were joined for all.

| Share of words | | Foliarch | Tesseract, best | Tesseract, fast |
|---|---|---|---|---|
| 100 pages that were used to tune Foliarch | Found | 98.92% | 98.65% | 98.64% |
| | Right, of those that were read | 98.40% | 98.13% | 98.15% |
| | Found in order | 96.10% | 95.99% | 96.00% |
| 100 other pages | Found | 98.91% | 98.10% | 97.97% |
| | Right, of those that were read | 98.34% | 97.91% | 97.78% |
| | Found in order | 96.02% | 96.05% | 95.91% |
| 40 pages as poor photos | Found | 98.29% | 35.17% | 35.15% |
| | Right, of those that were read | 97.69% | 93.27% | 93.40% |
| | Found in order | 94.81% | 34.21% | 34.17% |

The other 100 pages were unseen in the first version. Since then, they and the poor photos
served to choose which words are read twice and which areas are tables.

The poor photos are 40 of the first 100 pages, turned by 1 to 3 degrees, with 130 dpi,
uneven light, blur, noise and strong JPEG compression. They are simulated; no
real photos were measured. Tesseract does far better when someone prepares them:
enlarged 2.3 times and with `thresholding_method=2`, it found 96.52% in an earlier
measurement, of which 96.43% were right, and 91.30% in order.

Foliarch takes about two thirds of the time of the most accurate models of Tesseract, and
nearly twice that of its fast ones, which are as accurate on clean pages. Measured in one go on
8 virtual processors (4 cores, 2.6 GHz), with 8 processes of one thread for Tesseract:

| Time, and time of all processors together | Foliarch | Foliarch 0.4.0 | Tesseract, best | Tesseract, fast |
|---|---|---|---|---|
| 100 pages, tuned | 49 s, 241 s | 61 s, 323 s | 74 s, 468 s | 26 s, 160 s |
| 100 pages, others | 51 s, 252 s | 61 s, 338 s | 78 s, 517 s | 26 s, 170 s |
| 40 poor photos | 22 s, 108 s | 24 s, 135 s | 11 s, 51 s | 4 s, 21 s |

Tesseract is quick with the photos because it overlooks most lines. One page alone takes
Foliarch 0.7 s and 320 MB, against 0.9 s and 362 MB in 0.4.0. In an earlier measurement, Tesseract
took 2.1 s with its best models and 1.3 s with its fast ones, but only 82 and 68 MB.

Lines of print in Spanish, French, German, Portuguese, Polish, Chinese and Japanese
were read with one wrong character or none, but that was one clean line each. Of Korean, Russian
and Greek, little or nothing is read.

## The letters before mend a third of the wrong words

Measured on 2027-01-01 with the pages of the section above and `context.bin` of the release
`ocr-context-1`, which says how often letters follow others in six languages. A word is wrong if it
is nowhere on the page:

| Words that are wrong, of those that were read | Without | With |
|---|---|---|
| 100 pages that were used to tune Foliarch | 421 | 281 |
| 100 other pages | 407 | 257 |
| 40 pages as poor photos | 268 | 148 |

| Words found | Without | With |
|---|---|---|
| 100 pages that were used to tune Foliarch | 98.92% | 99.17% |
| 100 other pages | 98.91% | 99.29% |
| 40 pages as poor photos | 98.29% | 98.85% |

All 240 pages take 126 s instead of 117 s, and 604 s instead of 578 s of all processors together, as the
mean of two runs. One page alone takes as long as before, 0.7 to 0.8 s, and 334 MB instead of 320 MB.

The language comes from the words that are read surely. To test that, law texts of the European Union were
drawn as poor scans, 12 pages in each of 11 languages and 72,940 words in all. The share of words with
a mistake, signs included:

| Language | Without | With |
|---|---|---|
| Spanish | 11.8% | 5.7% |
| English | 17.5% | 11.9% |
| French | 34.9% | 28.4% |
| German | 23.1% | 13.0% |
| Italian | 14.9% | 8.9% |
| Portuguese | 12.3% | 9.7% |
| Dutch, not in the file | 15.7% | 16.6% |
| Polish, not in the file | 33.9% | 35.4% |
| Swedish, not in the file | 34.3% | 34.5% |
| Czech, not in the file | 41.5% | 41.5% |
| Greek, whose letters are not read | 97.5% | 96.7% |

The mean of olmOCR-bench rises from 64.4% to 66.1%: small print from 72.2% to 77.1% and old
scans from 23.4% to 28.1%, while columns fall from 76.8% to 75.6% and tables stay at 67.6%. What it does for
handwriting is in [its section](#handwriting-is-read-only-in-part).

The weights were chosen with the first 100 pages and half of the lines of handwriting. The results of
the other 100 pages were seen along the way, so they are not entirely new. Three of the 12 pages in ten of
the languages served to set when a text counts as foreign. The benchmark was only measured.

## Foliarch says how many of its words are wrong

Every word has a number that says how likely it is right. It comes from how sure the networks
are of its letters, whether two of them read the same, and whether it has digits. The weights were
fitted to the 100 tuned pages and the 40 poor photos of the section above, so only the other
100 pages test them. Measured on 2026-12-31 with what `convert --json` says about each page:

| Pages | Words | Wrong, as Foliarch expects | Really wrong | Correlation over the pages |
|---|---|---|---|---|
| 100 other pages | 44,086 | 479 | 407 | 0.94 |
| 100 tuned pages | 40,349 | 434 | 421 | 0.92 |
| 40 poor photos | 16,224 | 289 | 268 | 0.91 |

On the other 100 pages, 2.0% of the words are less than 90% sure, and 51% of the wrong ones are
among them. Whoever checks only these leaves 0.47% of the words wrong instead of 0.95%. HTML files
mark them.

With `context.bin`, the estimate was adapted with the tuned pages and the poor photos. On the other
100 pages it then expects 300 wrong words, and 257 are; on the tuned ones 261 and 281, on the poor
photos 186 and 148. Of handwriting, it expects 921 wrong words among 3,125, but 1,474 are.

This holds for print. Of 3,262 words of handwriting in the last table of the section on
handwriting, Foliarch expected 1,140 to be wrong, but 1,979 were. A word that nobody saw is
not counted.

## Foliarch keeps the tables of scans, which Tesseract does not write

Measured on 2026-12-31 with olmOCR-bench of the Allen Institute for AI and its own checker, on pictures
of its pages, without the pages of formulas. A test passes when a cell has the right
neighbours, a sentence is there, two sentences follow each other, or a header is gone. The
188 pages with tables were divided by their names. The rules were made with 100 of them, and
nobody looked at the other 88:

| Tests passed | Foliarch, HTML | Foliarch 0.4.0, its rows taken as tables | Tesseract, best |
|---|---|---|---|
| Tables, 100 pages for the rules | 71.2% | 42.2% | |
| Tables, 88 other pages | 65.8% | 40.0% | 0.0% |

| Tests passed, all 845 pages | Foliarch, HTML | Tesseract, best |
|---|---|---|
| Tables | 67.6% | 0.2% |
| Several columns | 76.8% | 67.1% |
| Long pages in small print | 72.2% | 65.8% |
| Old scans | 23.4% | 20.3% |
| Headers and footers are left out | 82.0% | 37.6% |
| Mean | 64.4% | 38.2% |

Words divided at the end of a line were joined for Tesseract, too; without that, its mean is 34.7%.
Pages with several columns and small print served to tell prose from tables. Three old scans have more
than 100 million pixels, which Foliarch refuses, and count as failed. Large models, most of which need a
graphics card, are better: of those that
[the benchmark lists](https://github.com/allenai/olmocr/tree/main/olmocr/bench), most pass between 73%
and 88% of the tables and 33% to 50% of the old scans.

Foliarch puts headers and footers in elements of their own, `<header>` and `<footer>`, which were
left out of the text here. With their text, 26.2% of the tests of headers pass and the mean is 53.3%.
The rule that finds them was made with half of the pages, divided by their names. On the other half
it passes 81.3% of these tests, where it was 24.3% without the rule. It costs text now and then: on that
half, 334 instead of 337 of 434 tests of columns pass when headers and footers are left out.

A headline, a caption or the end of a column is at the edge of a page, too. The scans of UNLV and
ISRI say what people took for a header or footer, a letterhead or text. On 234 of them that did not serve
to make the rule, 209 words of text come into a header or footer, in 34 of the pages. It
was 395 words before the rule asked how sure the network is that lines are text, and the
same 48 of 85 lines of headers and footers are found. If everything outside of the marked
zones is white, as around a clipping, it is 279 words instead of 562. Some of what counts as text
here belongs at the edge, such as "(over, please)", the number of a form and the name of a photographer.

## A search takes less than a millisecond and finds the page in spite of the reader's errors

Measured on 2026-12-25 on one thread, with 2.24 million words of real English and
Spanish text in 114,482 passages, and 2,000 queries of each kind:

| Query | Median | 99 of 100 below |
|---|---|---|
| A word | 0.22 ms | 1.9 ms |
| The first letter of a word | 1.07 ms | 2.2 ms |
| The first three letters | 0.14 ms | 0.4 ms |
| A word with an error | 0.20 ms | 0.6 ms |
| Five words | 0.72 ms | 2.5 ms |
| A phrase of two words | 0.20 ms | 2.0 ms |

Making this index took 1.0 s, and loading it 0.6 s. It needs 112 MB of memory and 42 MB
on disk. The `search` command loads the index every time, so a program that searches
often should use the library.

A filter costs more time than it saves, because it is checked last, for the documents
with some of the words. A query of two words takes 0.31 ms without one and 0.74 ms with
one (99 of 100 are below 2.6 ms). The labels of all passages add 2.8 MB to the file.

The pages of the section above were read by Foliarch and put into an index. Then it was
asked for words that the true text has on one page only, up to 20 for each page:

| | 100 clean pages | 40 poor photos |
|---|---|---|
| The right page comes first | 1901 of 1913 (99.4%) | 796 of 800 (99.5%) |
| The word was read with an error | 20 | 6 |
| The right page still comes first | 8 | 2 |

Some of the words that were not found are two words that the reader joined, or that the
true text joins.

## Questions find passages that words miss

Measured on 2026-12-25 with multilingual-e5-small on 8 processors. The questions are
those of Belebele and XQuAD, which people wrote for a given text. Each text is a document
of its own, and the numbers say how often the right one comes first, and how often it is
among the first ten:

| Questions | Texts | Words only | With `--ask` |
|---|---|---|---|
| 900 in Spanish | 488 in Spanish | 44.0%, 65.8% | 90.6%, 97.8% |
| 900 in Spanish | 488 in English | 14.4%, 38.8% | 79.0%, 93.8% |
| 900 in English | 488 in Spanish | 26.6%, 50.4% | 84.4%, 96.4% |
| 1190 in Spanish | 240 in Spanish | 80.3%, 93.6% | 95.6%, 99.9% |
| The same | The same, with up to 30% of the words misread | 75.5%, 90.9% | 94.4%, 99.9% |

The words were misread by a script that exchanges letters as OCR does, not by a scan.
In documents of eight texts each, the first group finds the right document for 87.3% of
the questions, and the right place in it for 75.4%. These questions are longer than most
queries, for which nothing was measured. The share of the words in the score was chosen
with XQuAD, the last two rows, and MIRACL. Belebele was looked at as well, so no row is
an independent test of that share.

| Work | Time |
|---|---|
| Reading 310 scanned pages into an index | 195 s and 202 s in two runs |
| The same with vectors | 219 s |
| The vectors of these pages alone, 65,000 words | 14 s |
| Vectors of the texts above | about 9,000 words in a second |
| Loading the model | 0.3 s |
| The vector of a question | 12 to 15 ms |
| Comparing it with 1,000 passages | below 1 ms |
| Comparing it with 100,000 passages | 43 ms |

`search --ask` needs 0.6 s and 365 MB of memory in all, most of it for the model. A vector
takes 384 bytes, so that 100,000 passages need 38 MB more.

## Handwriting is read only in part

Measured on 2026-12-25 on pictures of single lines, with and without `hand.onnx` of the
release `ocr-hand-1`. The table shows the share of characters that are wrong: letters
that have to be changed, added or removed, divided by the letters of the line.

| Lines | | Without | With |
|---|---|---|---|
| 200 of IAM, English | New | 14.9% | 13.9% |
| 200 of RIMES, French letters | New | 22.7% | 18.8% |
| 200 of GNHK, photos of English notes | New | 28.6% | 27.3% |
| 200 of POPP, French census | New | 90.7% | 78.7% |
| 200 others of IAM | Chose the training step | 14.2% | 11.7% |
| 200 others of RIMES | Chose the training step | 21.0% | 17.7% |
| 200 others of GNHK | Chose the training step | 32.0% | 31.0% |
| 200 of Belfort, French registers | Chose the training step | 40.5% | 26.6% |
| 200 of English school notebooks | Chose the training step | 56.1% | 56.5% |

Between 37% and 97% of the words still have a mistake. The network learned from other parts of
GNHK, Belfort and the notebooks, so writers and paper there may be alike; it never saw
IAM, RIMES or POPP. No lines in Spanish were measured, because none with a known text were
at hand.

Print stays as it was. With the reader for handwriting, Foliarch finds 98.55% of the words on
25 of the 100 other pages above instead of 98.48%, and 98.54% on the 40 poor photos
instead of 98.58%. The PDF file with 27 pages takes about 1 s longer.

Since 2026-12-31 its reading also counts when it is slightly less sure than the one before. How much
less was chosen with the first two of these sets, so only POPP tests it. IAM and RIMES were not
measured again:

| Lines | Characters wrong, before and after | Words wrong, before and after |
|---|---|---|
| 200 others of GNHK | 31.0%, 30.9% | 63.3%, 62.0% |
| 200 of Belfort | 26.6%, 25.4% | 68.6%, 64.8% |
| 200 of POPP | 78.7%, 78.3% | 96.8%, 96.4% |

With `context.bin`, which the section on [the letters before](#the-letters-before-mend-a-third-of-the-wrong-words)
describes, many more words come out. The names and numbers of POPP gain nothing:

| Lines | Characters wrong, without and with | Words wrong, without and with |
|---|---|---|
| 200 others of GNHK | 30.9%, 27.7% | 62.0%, 51.5% |
| 200 of Belfort | 25.4%, 19.6% | 64.8%, 46.5% |
| 200 of POPP | 78.3%, 79.9% | 96.4%, 95.9% |

## Documents from code take about 4 milliseconds a page

Measured on 2026-12-26 with the code after 0.3.0. Median of 20 runs in one process, from the
description to the bytes of the PDF. The fonts were listed before, which took 74 ms once.
The documents are the examples of `foliarch-pdf`.

| Document | Pages | Time | Size |
|---|---|---|---|
| Letter | 1 | 1.2 ms | 14 KB |
| Invoice with 12 items | 1 | 3.0 ms | 25 KB |
| Invoice with 300 items | 10 | 36 ms | 67 KB |
| Invoice with 3,000 items | 130 | 407 ms | 520 KB |
| Report with a table of contents | 10 | 21 ms | 48 KB |
| Statement with 4,200 rows | 96 | 538 ms | 698 KB |
| Catalogue with 24 images | 3 | 12 ms | 58 KB |

From C#, similar invoices with 12, 300 and 3,000 items take 4.6, 46 and 481 ms, with their
description.

They were not compared with other generators. Random documents check that every word is there
once and on its page, with boxes, rows, lists, tables, charts, codes, layers, figures, table
footers, boxes in lines and parts. Of 10,000 with one level of them inside of others, 8,601 were
laid out, and of 3,000 with two levels 1,517. None of these lost a word or had one outside of its
page. The others were refused, because a chart, box or code had no room.

Sheets and slides inside of documents were checked with 420 files of seven formats chosen at random,
of which 390 can be read. All of these were laid out, and 611 of 5.2 million letters were missing.
In the files that were looked at, they belonged to the headers and footers of the sheets, which are
left out on purpose, to dates of slides, or to words that the sheet's own pages cut in two. With
PDF/A-2a and PDF/UA-1, 32 files were refused, nearly all for images without a description, and
veraPDF found no mistake in the 356 results that it checked.

A reader of barcodes (zxing-cpp) read all of 400 random QR codes and barcodes.

## An invoice from an HTML template takes 8 milliseconds

Measured on 2026-12-27 with the code after 0.3.0, on 8 processors. The documents are the
templates in `docs/templates`, with more lines where the table says so. Each number is a median of
31 runs in one process, or of 5 for the long ones, with the fonts already listed.

| Document | Pages | Filling the template | Reading HTML and CSS | Pages and drawing | Writing the PDF | Together |
|---|---|---|---|---|---|---|
| Invoice with 3 lines | 1 | 0.03 ms | 2.7 ms | 3.4 ms | 1.6 ms | 7.7 ms |
| Invoice with 300 lines | 18 | 1.3 ms | 7.9 ms | 12 ms | 7.6 ms | 29 ms |
| Report | 2 | 0.04 ms | 1.6 ms | 3.4 ms | 2.4 ms | 7.3 ms |
| Certificate | 1 | 0.01 ms | 1.6 ms | 1.9 ms | 1.8 ms | 5.4 ms |
| Statement with 3,000 rows | 132 | 16 ms | 64 ms | 130 ms | 54 ms | 264 ms |
| Statement with 30,000 rows | 1,313 | 0.19 s | 1.0 s | 3.4 s | 0.5 s | 5.1 s |

Compiling a template with its layout takes 0.3 ms, once. As a command, the statement with
30,000 rows needs 212 MB of memory and that with 3,000 rows 93 MB. The small documents need 51 MB
with the fonts.

1,000 invoices with 12 lines each, from one compiled template and one engine:

| Threads | Time | Invoices per second | Memory |
|---|---|---|---|
| 1 | 9.0 s | 111 | 54 MB |
| 2 | 4.7 s | 213 | 54 MB |
| 4 | 2.4 s | 420 | 54 MB |

As a command that starts anew for each document, Foliarch takes 0.08 to 0.09 s for the four
templates and headless Chrome 0.45 to 0.52 s (median of 7 runs, from the same HTML). Most of
Foliarch's time goes to listing the fonts of the system.

## A contract from a Word template takes 7 milliseconds

Measured on 2026-12-27 on 8 processors with `docs/templates/contract.docx`, which has a page, a table,
a list and a QR code. Compiling the template takes 0.5 ms, once. Filling it takes 1 ms and gives the
Word document; its PDF file takes another 6 ms. With one compiled template and one engine, 1,000
contracts take 6.9 s in one thread and 1.9 s in four, which is 520 per second.

As a command that starts anew, a contract with 120 lines on 7 pages takes 0.1 s, and one with
10,000 lines on 501 pages 1.4 s and 168 MB of memory.

To see what filling a template does to the rest of a document, up to 40% of the texts of 300 public
Word documents were replaced with tags for the same words, 10,735 in all, some divided by Word's
runs, and blocks were put around paragraphs and rows. All 300 filled documents have the text and
the number of pages of the original, and Microsoft's validator for Open XML finds nothing in them
that it does not find in the original. When the blocks of 400 other documents repeated their content
three times, it found repeated numbers of old text boxes (VML) in two of them and of a tracked
change in one.

## A table with 50,000 rows needs 243 MB from code and 224 MB from HTML

Measured on 2026-12-27 on 8 processors with 16 GB of memory. The table has five columns, borders,
rows of two colours, a repeated header and page numbers, on Letter pages. Each number is one run
of a program that reads the rows from a JSON file and lists the fonts. The memory of Foliarch is
the largest the process had, that of Chrome 161 the largest of all its processes together, with
shared memory counted once and without tags in the PDF. Its HTML lacks only the line of totals.

| Rows | | From code | From code, totals on each page | HTML | Chrome, same HTML |
|---|---|---|---|---|---|
| 1,000 | Time | 0.19 s | 0.18 s | 0.15 s | 0.70 s |
| | Memory | 52 MB | 52 MB | 52 MB | 524 MB |
| 10,000 | Time | 1.3 s | 1.9 s | 1.2 s | 4.5 s |
| | Memory | 60 MB | 60 MB | 89 MB | 1,917 MB |
| 50,000 | Time | 6.4 s | 9.4 s | 7.4 s | Not finished |
| | Memory | 243 MB | 245 MB | 224 MB | More than 13,600 MB |

Finished pages are written at once and leave memory. From code, long tables are also laid out 200
rows at a time, so that a row costs less than 5 KB: its description, its cells and the data that the
program read. A footer that is on each page has to be known before the first one, so a table with
more than 10,000 rows and a footer is laid out twice.

In HTML the elements of all rows stay in memory until the last page, about 3 KB for each row. The
boxes of a table with 5,000 rows or more do not: they are made again for the widths of the columns,
for the heights of the rows and for drawing, which takes time. Keeping them took 4.5 seconds and
611 MB for 50,000 rows. Tables whose rows depend on each other, such as those with `rowspan`,
still keep them.

A sheet of a workbook inside of a document from code costs a little more than on its own: one with
50,000 rows and five columns took 2.9 s and 276 MB, against 2.3 s and 184 MB for the conversion of
the file.

An engine that also reads the rows one by one needs 62 MB for the same 50,000 rows.

Files with a structure, for PDF/A-2a and PDF/UA-1, cost more. A plain HTML table with 50,000 rows
and five columns took 8.3 s instead of 6.6 s, 712 MB instead of 275 MB, and its file had 38 MB
instead of 2.5 MB: every cell is an element of its own, and krilla does not compress them. The
invoice of the examples grew from 32 to 42 KB. A sheet with 50,000 rows and eight columns took 7.9 s
instead of 5.3 s, 914 MB instead of 236 MB, and its file had 57 MB instead of 2.2 MB. PDF/A-2b and 2u cost nothing that can be measured.

## HTML looks like in Chrome with a few exceptions

Words of 40 documents were compared with the PDF files that Chrome prints. A word is in its
place if it is less than 1.5 points away.

| | Documents | Same number of pages | Words in place, mean of the documents |
|---|---|---|---|
| Documents made to test one part of CSS each, and a report of 9 pages | 11 | 11 | 94.5% |
| Invoices from public projects, and samples of WeasyPrint | 29 | 24 | 49.7% |

The second group is hard on purpose, and one difference at the top of a page moves all words
below it. The known causes are old rules for documents without `<!DOCTYPE html>`, which Foliarch
follows only in part, controls of forms, samples whose `@page` rules Chrome does not know or
follows differently, and pages that are too wide: Foliarch makes them up to half as large, where
Chrome stops earlier and cuts the rest off. Eleven of the 29 have at least 95% of their words in place. These files led
to many corrections, so they are no longer independent.

## Text of PDF files is that of pdftotext

150 PDF files that LibreOffice made from the DOCX corpus, chosen at random. Foliarch
finds 99.78% of the words that `pdftotext` finds, and 96.34% in the same order. The
order differs mostly in tables and columns, where neither is always right.

## Documents that were not used to tune Foliarch

185 DOCX files from the tests of office2pdf and rwml, none of which is in the
corpus above. Foliarch converts 168; the others are 13 damaged archives, 2
encrypted files, one with a DTD and one that is nested too deeply.

| Same fonts | |
|---|---|
| Files with the same number of pages | 167 of 167 |
| Files with at least 95% of the words in place | 110 of 152 (72%) |
| Share of words in place, mean of all files | 87.7% |
| Share of all words in place | 72.0% |

These files led to four fixes: the line height of East Asian fonts, a line
break between a quotation mark and a bracket, the class of East Asian fonts,
and Korean words that stay whole. They are therefore no longer independent. Before the fixes, 166 files
had the same number of pages and 108 had 95% of the words in place too, but the
mean share was 82.4%.

This was measured before Foliarch followed the rules of Word. With 218 files that both
convert now, from newer versions of the same projects, the change lowered the mean share
from 84.4% to 74.8%, and 216 files have the same number of pages before and after. Most
files that lost have no styles, so that they get those of Word's template.

## What these numbers do not say

- LibreOffice is not Office. Where LibreOffice departs from Office on purpose or by
  mistake, Foliarch may be closer to Office and still count as different.
- Word documents were compared with PDF files that Word wrote, not with Word itself,
  which does not run here. Most of the files do not name the version.
- Both divide words by patterns of their own. In the 249 files that ask for
  automatic hyphenation, a different division moves the words after it.
- pdftotext reports East Asian words 2 to 3 points higher in Foliarch's PDF than in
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
tools/compare_reference.py docxide-pdf/tests/fixtures --work /tmp/word --pdf reference.pdf
tools/compare_reference.py path/to/corpus --work /tmp/sheets --types xlsx xlsm
tools/compare_reference.py path/to/corpus --work /tmp/slides --types pptx
tools/compare_reference.py path/to/corpus --work /tmp/binary --types ppt
tools/compare_reference.py path/to/corpus --work /tmp/texts --types odt fodt
```

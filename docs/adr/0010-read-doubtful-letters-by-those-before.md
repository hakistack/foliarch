# 10. Read doubtful letters by those before

Accepted, 2027-01-01.

## Context

The networks read each letter by its picture. Where a picture is poor, they hesitate between
"house" and "housc", although only one of them is a word. Large language models know that, but
PaddleOCR-VL needed 4.5 s for a line on the processor and 1.4 GB of memory in a trial, and it can
write what is not on the page.

## Decision

`foliarch-ocr` counts how often letters follow others. For each step of a line, it follows the
twelve likeliest readings among the letters that the network saw, and weighs them by how likely
each letter is after the five before it. A letter that the network gave less than 0.1% never
appears, so nothing can come up that the picture does not suggest. All digits count as
one letter, because only the picture tells them apart.

The counts are in a file of their own, `context.bin`, with 9 MB for Spanish, English, French,
German, Italian and Portuguese. Foliarch works without it. The quick network reads the
page once, and the words of which it is sure tell the language: of the page, and of each line, since
pages can have several. If these words fit none of the six, the letters are read as
before. If there are too few of them, every language is tried and the best reading counts. On poor pages
in Dutch and Polish, that costs about one word in a hundred.

Runs of letters that occurred fewer than 16 times are left out of the file. How often they occurred
together still counts for the letters that are missing. Without that, hyphens, capitals and
names seemed far too unlikely and disappeared.

A single file for all languages together was smaller, but harmed those that it did not have: it
turned 34% into 51% wrong words in Polish. A dictionary on top mended only 4 to 5 more words of several
hundred, and a list of words cannot judge names.

## Consequences

- Results are in [BENCHMARKS.md](../../BENCHMARKS.md).
- The context can turn a rare word into a common one, such as "alínea" into "alinea". How sure
  Foliarch is of a word still comes from the picture.
- Names, codes and numbers gain little.
- `tools/ocr_context.py` makes the file from books without copyright and from Wikinews, whose licence
  only asks for the source. Wikipedia would have been larger, but its licence covers what is
  made from it. The file is in the release `ocr-context-1`, from which `tools/ocr_models.py`
  downloads it.

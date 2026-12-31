# 5. Read pictures with PP-OCRv6

Accepted, 2026-12-24.

## Context

Scanned PDF files and pictures have no text. Tesseract is the usual reader, but it
is a C++ library with 25 years of rules, and porting it would bring its weaknesses
with it: on 40 pages made to look like bad photos it found 35% of the words, or
96.5% after careful preparation of the picture. On clean pages it is excellent.

PaddlePaddle publishes the networks of PP-OCRv6 under the Apache License. They find
and read lines, know the accents of Spanish, and are small. Networks need a runtime.

## Decision

`foliarch-ocr` runs three networks of PP-OCRv6 with code of its own
([ADR 6](0006-run-networks-with-own-code.md)): the tiny detector, the tiny reader, and
the small reader for words in which the tiny one doubts a letter. On 100 pages that
finds 99.02% of the words, against 99.03% with the small reader alone, in about 60% of
its time. Everything around the networks is Foliarch's own, above all the order of
reading, which the models do not give.

A fourth network reads handwriting. It is the small reader, trained further on openly
licensed handwriting and on lines written with fonts, and reduced to 349 Latin letters
and signs. It only sees words that are still doubtful after the small reader and whose
letters it knows, and its reading counts unless it is clearly less sure. Used for every doubtful
word, it harmed print. It lies in a release of the repository, because it is ours; its
card names the training material.

The models stay outside of the repository and of the binary. `tools/ocr_models.py`
downloads fixed revisions and checks them. Foliarch works without the fourth.

`foliarch-scan` reads and draws PDF files with hayro 0.7.1, because krilla uses the same
version of its parser.

## Consequences

- Foliarch finds as many words as Tesseract on clean pages and far more on poor photos. It
  is about as fast as its accurate models and slower than its fast ones
  ([BENCHMARKS.md](../../BENCHMARKS.md)).
- Without the models, pictures stay unread, and Foliarch says so.
- What the networks cannot do, such as slanted handwriting and Cyrillic, Greek, Korean
  and Arabic letters, needs other models or more training.

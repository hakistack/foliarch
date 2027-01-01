# 9. Find tables with a small network and rules

Accepted, 2026-12-31.

## Context

Foliarch read the words of a table, but wrote them as rows of text, and Tesseract does the
same. Whoever scans invoices or forms needs the cells. Large models turn a page
into a table in one step, but they need a graphics card or many seconds for a page, and they can
write numbers that are not on it.

## Decision

PP-DocLayout-S, a network of 4.9 MB, only says where tables are. Foliarch finds the cells
itself. Columns are the cheapest cuts through the gaps between phrases, which dynamic
programming finds. Drawn lines enclose cells, and where there are none, the text says whether a
line goes on in the cell above. Every word of a cell comes from the readers, so it has a
place on the page and a confidence, and nothing can be made up.

PP-DocLayoutV4 found more of the tables, 76.5% instead of 72.7% of the relations in the prototype.
It has 137 MB, takes about 2 seconds for a page instead of 0.03, and needs operators that
`foliarch-net` does not have.

The network takes columns of prose for tables, and is then up to 0.75 sure of them. Foliarch gives
them back in three cases: many lines are long and end at the right edge of their column, the edge
of the area cuts more than a tenth of the lines, or the network is less than 0.5 sure and the
lines go on in the next one or stand at other heights than their neighbours. If 30% of the
lines are numbers, length and height do not count.

The same network knows headers, footers and page numbers, so these cost no time. It is seldom sure
of them, and takes lines of the text for them, too. They count from a confidence of 0.2 on, but
only in the upper and lower 15% of the page and with a gap to the text. Of lines that are close
together, a third is enough for all. Headlines, captions and the ends of columns are at the edges,
too, so lines stay in the text if the network is more than 0.25 surer that they are text, a
heading, a title, a caption or a footnote. For large letters and for 16 words or more, 0.1 is enough.
Headers and footers are kept apart and not
left out, because a letterhead can be the most important part of a page.

## Consequences

- Results are in [BENCHMARKS.md](../../BENCHMARKS.md), for pages that were used to
  tune the rules and for others.
- Lists in several columns and letterheads can still come out as a table.
- Without the network, tables stay rows of text.

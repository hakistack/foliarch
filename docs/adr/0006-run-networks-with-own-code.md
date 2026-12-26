# 6. Run networks with code of our own

Accepted, 2026-12-24.

## Context

Reading pictures was slow, and most of the time went into the networks. `rten` ran
them: of 30 seconds for four pages on one core, its convolutions took 21. It filters
single channels number by number, without the wide registers of the processor. Packing
the weights ahead of time gained almost nothing, and `tract` was not faster. The ONNX
Runtime is much faster, but it is a native library.

The networks of PP-OCRv6 need about 25 kinds of operators, and most of their time goes
into two: filters over all channels and filters over single ones.

## Decision

`foliarch-net` reads ONNX files and runs those operators. It keeps the channels of a pixel
next to each other, so that several outputs of several pixels are summed in registers.
`pulp` gives safe access to them and chooses the widest that the processor has while
Foliarch runs. Normalizations become part of the filter before them when a network is
loaded.

A network with an operator that is not known is refused when it is loaded.

## Consequences

- The results are those of the ONNX Runtime; numbers differ by less than 0.00003.
- All pictures that an engine reads at the same time share its threads, so that none
  waits for work while others are busy.
- Other models can need operators that have to be added first.
- There is no `unsafe` in Foliarch for this. `pulp` contains it.

# 7. Find passages with multilingual-e5-small

Accepted, 2026-12-25.

## Context

The search finds words. Whole questions share only some words with their answers, and
none if the answer is in another language: of 900 questions in Spanish, the right one of
488 texts came first for 44%, and for 14% when the texts were in English.

Networks turn texts into vectors that can be compared. These were measured with PyTorch
on the same questions, which are those of Belebele:

| Model | Right text first, Spanish | Texts in English | Size | Words in a second |
|---|---|---|---|---|
| multilingual-e5-small | 88.4% | 79.8% | 471 MB | 8,300 |
| granite-embedding-97m-multilingual-r2 | 84.4% | 78.8% | 195 MB | 5,900 |
| harrier-oss-v1-270m | 87.9% | 86.1% | 536 MB | 1,900 |
| potion-multilingual-128M | 60.8% | 48.8% | 512 MB | 533,000 |

## Decision

Foliarch uses multilingual-e5-small. Within Spanish none was better, and only the slowest one
is better across languages.

That one is Harrier, which ran in Foliarch first. Its card names the MIT License, but its
weights come from Gemma 3 270M: the cosine between their tables of tokens is 0.83. The
Gemma Terms of Use probably apply to it, with duties for everyone who passes it on or
offers a service with it. The models that e5-small was made from are under the MIT
License, like itself.

`foliarch-embed` has its tokens and its network in code of its own, on the matrices of
`foliarch-net`. The numbers have 8 bits in the file, and those of the layers 32 in memory.
The results are those of PyTorch with the same 8 bits, and as good as with the original
numbers.

The words of the question count as well, by how rare they are. A share of 0.07 beside the
cosine was chosen with the questions of XQuAD and MIRACL. Larger ones do harm across
languages.

`foliarch-search` does not know the model. The index keeps its name and refuses vectors of
another one.

## Consequences

- Making an index takes longer: see [BENCHMARKS.md](../../BENCHMARKS.md).
- The model stays outside of the repository and of the binary.
- Another model needs its own network and tokens in `foliarch-embed`, new indexes, and
  another share for the words.
- All passages are compared with a question. Millions of them would need a list of
  neighbours.

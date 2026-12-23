# Security

Folio is meant for documents from strangers. Please report vulnerabilities in
private to the maintainers, not in a public issue.

## What the engine does

- It opens only the files you name. Links, external images and templates in a
  document are never followed, and macros are never run.
- Parts are read by name from the archive in memory. Nothing is extracted to
  disk, so a path in an archive cannot leave a directory.
- XML with a DTD is refused, which rules out entity expansion and external
  entities.
- Folio's own crates forbid `unsafe` code. Dependencies may contain some.
- Output goes to a temporary file in the target directory and is renamed when it
  is complete.

## Limits

`folio::Limits` sets them, and the command line has options for the first four.

| Limit | Default | Applies to |
|---|---|---|
| `max_input_bytes` | 256 MiB | the input file |
| `max_expanded_bytes` | 1 GiB | all parts read from the archive together |
| `max_pages` | 20,000 | pages |
| `max_duration` | none | page layout, checked before every paragraph and table |
| `max_container_entries` | 20,000 | files in the archive |
| `max_xml_nodes` | 20,000,000 | one XML part |
| `max_xml_depth` | 256 | nesting of elements |
| `max_image_pixels` | 100,000,000 | one image |

The defaults suit a desktop. A service should lower them.

## What the limits do not cover

- `max_duration` does not stop the import, the PDF export or one very long
  paragraph. A service should also run conversions in a process that it can
  stop, with a memory limit.
- There is no cancellation from another thread.
- Fonts are trusted. Do not add directories that strangers can write to. Fonts
  embedded in documents are not loaded.

## Tests

`cargo test` converts damaged and truncated documents. `fuzz/` has three
targets for `cargo fuzz`: `convert` takes whole files, `document_xml` takes the
main part of a valid package, and `metafile` takes images that Folio converts.
On 2026-12-23 the first two ran for ten minutes and the last one for five,
without a crash, time-out or memory error.

# 4. Use LibreOffice only as a reference

Accepted, 2026-12-22.

## Context

LibreOffice could convert the formats that Foliarch does not read yet. A user could
then not tell which engine produced a file, and would still have to install it.

## Decision

No crate starts LibreOffice. Only scripts in `tools/` do, to compare results.
A conversion that Foliarch cannot do fails with `UnsupportedConversion`. The JSON
output names the engine, which is always `native`.

## Consequences

If a reference backend is ever added to the engine, it needs a separate crate,
an explicit option and another engine name in reports.

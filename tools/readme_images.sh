#!/bin/bash
# Makes the pictures of README.md in docs/images from the samples, the templates and the examples.
# Needs pdftoppm (Poppler), ImageMagick 7 and the fonts Carlito and Liberation.
set -euo pipefail
cd "$(dirname "$0")/.."
foliarch=${FOLIARCH:-target/release/foliarch}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for file in docs/samples/*; do
  "$foliarch" convert "$file" -o "$work/$(basename "${file%.*}").pdf"
done
for name in invoice report statement certificate; do
  "$foliarch" render "docs/templates/$name.html" --data "docs/templates/$name.json" -o "$work/t-$name.pdf"
done
"$foliarch" convert docs/templates/contract.docx -o "$work/w-template.pdf"
"$foliarch" render docs/templates/contract.docx --data docs/templates/contract.json -o "$work/w-contract.pdf"
cargo run --quiet -p foliarch-pdf --example gallery -- "$work"
cargo run --quiet -p foliarch-pdf --example invoice -- "$work/bill.pdf"
cargo run --quiet -p foliarch --example board -- "$work/board.pdf"

# picture NAME FILE:PAGE:HEIGHT...: pages side by side, with a shadow on a panel
picture() {
  local name=$1 pages=() file page height
  shift
  while IFS=: read -r file page height; do
    local png="$work/$name-${#pages[@]}"
    pdftoppm -singlefile -f "$page" -scale-to-x -1 -scale-to-y "$height" -png "$work/$file.pdf" "$png"
    magick "$png.png" -bordercolor '#d5dedc' -border 1 \
      \( +clone -background '#0f172a' -shadow 28x10+0+6 \) +swap -background none -layers merge +repage "$png.png"
    pages+=("$png.png")
  done < <(printf '%s\n' "$@")
  magick "${pages[@]}" -background '#e8efed' -gravity center +append +repage -bordercolor '#e8efed' -border 24x20 \
    -strip -define png:compression-level=9 "docs/images/$name.png"
}

mkdir -p docs/images
picture office proposal:1:620 review:1:380 budget:1:620
picture templates t-invoice:1:520 t-report:1:520 t-statement:1:520 t-certificate:1:340
picture word w-template:1:640 w-contract:1:640
picture code figures:1:620 bill:1:620 board:1:620

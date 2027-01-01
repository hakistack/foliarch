#!/usr/bin/env python3
"""Downloads the models that read text in pictures.

    python3 tools/ocr_models.py DIRECTORY

They are PP-OCRv6 and PP-DocLayout-S of PaddlePaddle, under the Apache License 2.0.
The script takes fixed revisions, checks them and writes what Foliarch looks for:

    detect.onnx                   finds the lines
    quick.onnx, quick.txt         reads them
    read.onnx, characters.txt     reads those again that were doubtful
    layout.onnx                   finds tables, headers and footers
    hand.onnx, hand.txt           reads what is still doubtful, such as handwriting
    context.bin                   says which letters follow others in six languages

Foliarch trained the reader for handwriting further and made `context.bin` with
`tools/ocr_context.py`. Both are in releases of its repository. GitHub limits requests
without an account; GITHUB_TOKEN, for example from `gh auth token`, raises that limit.
If GitHub refuses, the script says so and leaves them out; Foliarch works without them.
"""

import argparse
import hashlib
import json
import os
import pathlib
import sys
import urllib.error
import urllib.request

URL = "https://huggingface.co/PaddlePaddle/PP-OCRv6_{}_onnx/resolve/{}/inference.{}"
# Model, revision, and for each file its extension, SHA-256 and name in the directory.
MODELS = [
    (
        "tiny_det",
        "2ba1506c0380b8f0b03dd142459aac66d4421f6c",
        [("onnx", "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8", "detect.onnx")],
    ),
    (
        "tiny_rec",
        "2612ab37152ae0a677521bae4e1e3d4fb4cf7c30",
        [
            ("onnx", "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6", "quick.onnx"),
            ("yml", "66170210bad538e83fff3c4a3867e547d6bf20b50d64b20347c4b913f3034ea1", "quick.txt"),
        ],
    ),
    (
        "small_rec",
        "b8f84f0b80c529de40b4fbb3544b84fa7233a513",
        [
            ("onnx", "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634", "read.onnx"),
            ("yml", "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1", "characters.txt"),
        ],
    ),
]
# PP-DocLayout-S as somebody else exported it. Its weights are those of PaddlePaddle.
LAYOUT = (
    "https://huggingface.co/stefanj0/PP-DocLayout-S-ONNX/resolve/"
    "7e851b9e5ad66613d7318a3213ab3336ebe0a514/pp_doclayout_s.onnx"
)
LAYOUT_CHECKSUM = "33688dbee1c23e34b81777e97cb428eb40f24b242c02b5f623484959e830aec8"
RELEASE = "https://api.github.com/repos/hakistack/foliarch/releases/tags/{}"
# Tag of each release of Foliarch, and the SHA-256 of its files.
RELEASES = {
    "ocr-hand-1": {
        "hand.onnx": "1832d067465bc54828bbe66422f81424714efe2fa8cbc83bdd67db96f8fe516a",
        "hand.txt": "316f83995696741b179cce9a0f889e5e16103218bf665b8d7e927609d95ad6dd",
    },
    "ocr-context-1": {
        "context.bin": "f74c8dcc9b5a3c2929f88c09106aa2531b234e6f7bdcd4d83b3ec69d839383a9",
    },
}


def characters(config: str) -> str:
    """The list `character_dict` of a configuration, one entry on each line."""
    out = []
    inside = False
    for line in config.split("\n"):
        if line.strip() == "character_dict:":
            inside = True
        elif inside and line.startswith("  - "):
            entry = line[4:]
            if entry[0] == entry[-1] == "'" and len(entry) > 1:
                entry = entry[1:-1].replace("''", "'")
            elif entry[0] == '"' and len(entry) > 1:
                raise SystemExit(f"unexpected entry {entry}")
            out.append(entry)
        elif inside and line.strip():
            break
    return "".join(entry + "\n" for entry in out)


def download(request: urllib.request.Request, checksum: str) -> bytes:
    with urllib.request.urlopen(request) as answer:
        data = answer.read()
    if hashlib.sha256(data).hexdigest() != checksum:
        raise SystemExit(f"{request.full_url} is not the expected file")
    return data


def github(url: str, accept: str) -> urllib.request.Request:
    request = urllib.request.Request(url, headers={"Accept": accept})
    if token := os.environ.get("GITHUB_TOKEN"):
        # Not for the server that GitHub sends us to.
        request.add_unredirected_header("Authorization", f"Bearer {token}")
    return request


def write(path: pathlib.Path, data: bytes) -> None:
    path.write_bytes(data)
    print(f"{path}: {len(data)} bytes")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("directory", type=pathlib.Path)
    directory = parser.parse_args().directory
    directory.mkdir(parents=True, exist_ok=True)
    for model, revision, files in MODELS:
        for extension, checksum, name in files:
            url = URL.format(model, revision, extension)
            data = download(urllib.request.Request(url), checksum)
            if extension == "yml":
                data = characters(data.decode()).encode()
            write(directory / name, data)
    write(directory / "layout.onnx", download(urllib.request.Request(LAYOUT), LAYOUT_CHECKSUM))
    for tag, files in RELEASES.items():
        url = RELEASE.format(tag)
        try:
            with urllib.request.urlopen(github(url, "application/vnd.github+json")) as answer:
                assets = {asset["name"]: asset["url"] for asset in json.load(answer)["assets"]}
        except urllib.error.HTTPError as error:
            print(f"left out {', '.join(files)}: {url}: {error}", file=sys.stderr)
            continue
        for name, checksum in files.items():
            request = github(assets[name], "application/octet-stream")
            write(directory / name, download(request, checksum))


if __name__ == "__main__":
    main()

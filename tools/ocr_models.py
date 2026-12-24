#!/usr/bin/env python3
"""Downloads the models that read text in pictures.

    python3 tools/ocr_models.py DIRECTORY

They are PP-OCRv6 models of PaddlePaddle, under the Apache License 2.0. The
script takes fixed revisions, checks them and writes what Folio looks for:

    detect.onnx                   finds the lines
    quick.onnx, quick.txt         reads them
    read.onnx, characters.txt     reads those again that were doubtful
"""

import argparse
import hashlib
import pathlib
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


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("directory", type=pathlib.Path)
    directory = parser.parse_args().directory
    directory.mkdir(parents=True, exist_ok=True)
    for model, revision, files in MODELS:
        for extension, checksum, name in files:
            url = URL.format(model, revision, extension)
            with urllib.request.urlopen(url) as answer:
                data = answer.read()
            if hashlib.sha256(data).hexdigest() != checksum:
                raise SystemExit(f"{url} is not the expected file")
            if extension == "yml":
                data = characters(data.decode()).encode()
            (directory / name).write_bytes(data)
            print(f"{directory / name}: {len(data)} bytes")


if __name__ == "__main__":
    main()

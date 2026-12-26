#!/usr/bin/env python3
"""Downloads the model that tells what texts are about, for searches by meaning.

    python3 tools/meaning_model.py FILE

It is multilingual-e5-small of intfloat, under the MIT License. The script needs NumPy.
It takes a fixed revision, checks it and writes one file of about 120 MB for Foliarch.
Each number has one byte there instead of four, which does not change what is found:
`crates/foliarch-embed/src/file.rs` describes the format.
"""

import argparse
import base64
import hashlib
import json
import pathlib
import struct
import urllib.request

import numpy as np

URL = "https://huggingface.co/intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/"
FILES = {
    "model.safetensors": "1a55775f53449dac10a2bcbc312469fac40b96d53198c407081a831f81c98477",
    "tokenizer.json": "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
}
# Vectors can only be compared when this is the same, so it has to change with them.
NAME = "multilingual-e5-small 8-bit 1"
LAYERS, HEADS = 12, 12


def download(name: str, directory: pathlib.Path | None) -> bytes:
    if directory:
        data = (directory / name).read_bytes()
    else:
        with urllib.request.urlopen(URL + name) as answer:
            data = answer.read()
    if hashlib.sha256(data).hexdigest() != FILES[name]:
        raise SystemExit(f"{name} is not the expected file")
    return data


def numbers(*values: int) -> bytes:
    return struct.pack(f"<{len(values)}I", *values)


def text(value: str) -> bytes:
    data = value.encode()
    return numbers(len(data)) + data


def replacements(packed: bytes) -> dict[str, str]:
    """What the tokenizer writes for some letters.

    The keys are in a double-array trie of the library Darts-clone: a node has its
    children at an offset, combined with their byte by an exclusive or.
    """
    size = int.from_bytes(packed[:4], "little")
    units = struct.unpack(f"<{size // 4}I", packed[4 : 4 + size])
    values = packed[4 + size :]
    out = {}

    def offset(unit: int) -> int:
        return (unit >> 10) << ((unit & 1 << 9) >> 6)

    left = [(offset(units[0]), b"")]
    while left:
        node, key = left.pop()
        for byte in range(1, 256):
            child = node ^ byte
            # The lowest byte of a unit is its own, and the highest bit marks a value.
            if child >= len(units) or units[child] & (1 << 31 | 0xFF) != byte:
                continue
            longer = key + bytes([byte])
            below = child ^ offset(units[child])
            if units[child] >> 8 & 1:
                start = units[below] & ~(1 << 31)
                out[longer.decode()] = values[start : values.index(0, start)].decode()
            left.append((below, longer))
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("file", type=pathlib.Path)
    parser.add_argument("--from", dest="source", type=pathlib.Path, help="directory with the files of the model")
    arguments = parser.parse_args()

    tokenizer = json.loads(download("tokenizer.json", arguments.source))
    letters = replacements(base64.b64decode(tokenizer["normalizer"]["normalizers"][0]["precompiled_charsmap"]))
    vocabulary = tokenizer["model"]["vocab"]
    special = {token["content"]: token["id"] for token in tokenizer["added_tokens"]}
    weights = download("model.safetensors", arguments.source)
    length = int.from_bytes(weights[:8], "little")
    header = json.loads(weights[8 : 8 + length])

    def tensor(name: str) -> np.ndarray:
        entry = header[name]
        if entry["dtype"] != "F32":
            raise SystemExit(f"{name} has another type")
        start, end = (8 + length + offset for offset in entry["data_offsets"])
        return np.frombuffer(weights[start:end], "<f4").reshape(entry["shape"])

    def matrix(rows: np.ndarray) -> bytes:
        factors = np.maximum(np.abs(rows).max(axis=1), 1e-9) / 127
        values = np.round(rows / factors[:, None]).astype("i1")
        return factors.astype("<f4").tobytes() + values.tobytes()

    def dense(*names: str) -> bytes:
        rows, bias = (np.concatenate([tensor(f"{name}.{part}") for name in names]) for part in ("weight", "bias"))
        return matrix(rows) + bias.tobytes()

    def norm(name: str) -> bytes:
        return tensor(f"{name}.LayerNorm.weight").tobytes() + tensor(f"{name}.LayerNorm.bias").tobytes()

    # The table has some rows more than there are tokens.
    table = tensor("embeddings.word_embeddings.weight")[: len(vocabulary)]
    # All texts are of the first of two kinds that the network can tell apart.
    positions = tensor("embeddings.position_embeddings.weight") + tensor("embeddings.token_type_embeddings.weight")[0]
    inner = header["encoder.layer.0.intermediate.dense.weight"]["shape"][0]

    part = arguments.file.with_name(arguments.file.name + ".part")
    with part.open("wb") as out:
        out.write(b"foliarch-embed" + numbers(1) + text(NAME))
        out.write(numbers(len(letters)))
        for key, value in sorted(letters.items()):
            out.write(text(key) + text(value))
        out.write(numbers(len(vocabulary)))
        for token, score in vocabulary:
            out.write(text(token) + struct.pack("<f", score))
        out.write(numbers(special["<s>"], special["</s>"], special["<unk>"]))
        out.write(numbers(table.shape[1], LAYERS, HEADS, inner, len(positions)))
        out.write(matrix(table) + positions.astype("<f4").tobytes() + norm("embeddings"))
        for layer in range(LAYERS):
            at = f"encoder.layer.{layer}."
            out.write(dense(*(f"{at}attention.self.{name}" for name in ("query", "key", "value"))))
            out.write(dense(f"{at}attention.output.dense") + norm(f"{at}attention.output"))
            out.write(dense(f"{at}intermediate.dense") + dense(f"{at}output.dense") + norm(f"{at}output"))
        size = out.tell()
    part.replace(arguments.file)
    print(f"{arguments.file}: {size} bytes")


if __name__ == "__main__":
    main()

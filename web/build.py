#!/usr/bin/env python3
"""Build the Robot Tones web page.

1. Copy the squash tables out of ../squash.py into tables.json, so the
   JavaScript squasher uses exactly the same numbers as the Python one.
2. Glue page.html + tables.json + codec.js into one self-contained index.html.

Run from anywhere:  ../.venv/bin/python build.py
"""
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import squash  # noqa: E402


def freqs(cum):
    """Running totals -> the counts themselves (smaller to store)."""
    return [cum[i + 1] - cum[i] for i in range(len(cum) - 1)]


def tables():
    return {
        "WORDS": squash.WORDS,
        "PUNCT": squash.PUNCT,
        "STOPS": squash.STOPS,
        "SPACE_AFTER": squash.SPACE_AFTER,
        "LETTERS": squash.LETTERS,
        "TOTAL": squash.TOTAL,
        "BITS": squash.BITS,
        "CHAR_BITS": squash.CHAR_BITS,
        "MAIN": {k: freqs(v) for k, v in squash.MAIN.items()},
        "CASE": {k: freqs(v) for k, v in squash.CASE.items()},
        "UPBIT": freqs(squash.UPBIT),
        "SPELLT": [freqs(r) for r in squash.SPELLT],
        "DIGIT1": freqs(squash.DIGIT1),
        "DIGITN": freqs(squash.DIGITN),
        "CHAR_CLASS": freqs(squash.CHAR_CLASS),
        "UNIFORM": {str(k): freqs(v) for k, v in squash._UNIFORM.items()},
        "TOKENS": {"END": squash.END, "SPELL": squash.SPELL, "NUMBER": squash.NUMBER,
                   "CHAR": squash.CHAR, "SPACE": squash.SPACE, "GLUE": squash.GLUE,
                   "P0": squash.P0, "W0": squash.W0},
    }


def main():
    t = json.dumps(tables(), separators=(",", ":"), ensure_ascii=False)
    (HERE / "tables.json").write_text(t + "\n", encoding="utf-8")
    page = (HERE / "page.html").read_text(encoding="utf-8")
    codec = (HERE / "codec.js").read_text(encoding="utf-8")
    for marker in ("/*@TABLES@*/", "/*@CODEC@*/"):
        if page.count(marker) != 1:
            sys.exit(f"page.html must contain {marker} exactly once")
    # keep "</script" out of inlined code
    t = t.replace("</", "<\\/")
    codec = codec.replace("</script", "<\\/script")
    html = page.replace("/*@TABLES@*/", "var SQUASH_TABLES = " + t + ";")
    html = html.replace("/*@CODEC@*/", codec)
    (HERE / "index.html").write_text(html, encoding="utf-8")
    print(f"tables.json {len(t)} bytes, index.html {len(html.encode())} bytes")


if __name__ == "__main__":
    main()

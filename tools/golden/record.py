"""Run SoulSync's rule functions on fixed inputs and save the answers. See README.md."""

import copy
import json
import re
import sys
import unicodedata
from collections import defaultdict
from difflib import SequenceMatcher
from pathlib import Path

from adapters import ADAPTERS
from cases import generated
from pairs import similarity_pairs

HERE = Path(__file__).parent
OUT = HERE.parent.parent / "tests" / "golden"


def _dump(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def _write(name, lines):
    path = OUT / name
    path.write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    print(f"{path.name}: {len(lines)} lines, {path.stat().st_size / 1024:.0f} KB")


def _ranges(test):
    """Code points that pass the test, as [first, last] pairs."""
    out = []
    for code in range(sys.maxunicode + 1):
        if 0xD800 <= code <= 0xDFFF or not test(chr(code)):
            continue
        if out and out[-1][1] == code - 1:
            out[-1][1] = code
        else:
            out.append([code, code])
    return out


def _changed(function):
    chars = (chr(c) for c in range(sys.maxunicode + 1) if not 0xD800 <= c <= 0xDFFF)
    return {c: function(c) for c in chars if function(c) != c}


def unicode_facts():
    word, space = re.compile(r"\w"), re.compile(r"\s")
    return {
        "unicode": unicodedata.unidata_version,
        "assigned": _ranges(lambda c: unicodedata.category(c) != "Cn"),
        "word": _ranges(word.match),
        "space": _ranges(space.match),
        "lower": _changed(str.lower),
        "casefold": _changed(str.casefold),
    }


def rule_answers():
    cases = list(generated())
    captured = (HERE / "captured_inputs.jsonl").read_text(encoding="utf-8")
    cases += [(c["fn"], c["in"]) for c in map(json.loads, captured.splitlines())]
    files, seen = defaultdict(list), set()
    for name, given in cases:
        given = json.loads(_dump(given))  # the exact values Rust will read
        key = (name, _dump(given))
        if key in seen:
            continue
        seen.add(key)
        file, function = ADAPTERS[name]
        try:
            answer = function(**copy.deepcopy(given))
        except (TypeError, ValueError) as error:  # a test that passed the wrong type on purpose
            print(f"skipped one {name} case: {error}")
            continue
        files[file].append(_dump({"fn": name, "in": given, "out": answer}))
    return files


if __name__ == "__main__":
    if sys.version_info[:2] != (3, 11):
        sys.exit("Use Python 3.11, the version SoulSync ships with.")
    OUT.mkdir(parents=True, exist_ok=True)
    _write("ratio.jsonl", [_dump([a, b, SequenceMatcher(None, a, b).ratio()]) for a, b in similarity_pairs()])
    _write("unicode.json", [_dump(unicode_facts())])
    for file, lines in sorted(rule_answers().items()):
        _write(f"{file}.jsonl", lines)

"""Compare numeric mutations of emitted RFC 6 fixtures with both Python validators."""

import random
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from jsonschema import Draft202012Validator

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "specs"))
import validate_specs as specs

NUMBERS = re.compile(r'(?<=[\[:,])-?\d+(?:\.\d+)?(?:e[+-]?\d+)?(?=[,}\]])')
VALUES = """
    -0 0.0 1.0 1e0 -1 1.5 -1e-401 1e-401 1e-400 1e-350 1e-324 5e-324
    1e-99 1e-10 1e-9 1e-6 0.99999999999999999999 1.00000000000000000001
    72.00000000000000000001 72 1.7976931348623157e308 1.79769313486231571e308
    1e309 1e-99999 -1e-99999 1e20 0.05 0.05000000000000000001
    0.04999999999999999999 0.000000000000000000001
""".split()


def mutations(directory):
    inputs = sorted(directory.glob("*.json"))
    if len(inputs) != 7:
        raise ValueError("expected all seven emitted fixtures")
    positions = []
    for path in inputs:
        text = path.read_text(encoding="utf-8")
        for match in NUMBERS.finditer(text):
            positions.append((path.name, text, *match.span()))
    rng = random.Random(634)
    for i in range(24_000):
        name, text, start, end = rng.choice(positions)
        value = rng.choice(VALUES)
        if i % 7 == 0:
            number = text[start:end]
            value = number + ("" if "." in number else ".") + "0" * rng.choice([16, 24, 45]) + "1"
        yield (name, start, value), text[:start] + value + text[end:]


def main(binary):
    schema = specs.strict_json_loads(specs.PAGE_DIFF_SCHEMA_PATH.read_text(encoding="utf-8"))
    draft = Draft202012Validator(schema)
    accepted = 0
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        subprocess.run([binary, directory], check=True)
        stream = mutations(directory)
        while batch := [item for _, item in zip(range(256), stream)]:
            data = "".join(text + "\n" for _, text in batch)
            result = subprocess.run(
                [binary, "--validate-lines"], input=data, text=True, capture_output=True, check=True
            )
            for ((case, text), answer) in zip(batch, result.stdout.splitlines(), strict=True):
                try:
                    doc = specs.strict_json_loads(text)
                except ValueError:
                    valid = False
                else:
                    valid = not specs.validate_page_diff(doc, schema)
                    independent = draft.is_valid(doc) and not specs.validate_page_diff_semantics(doc)
                    if valid != independent:
                        raise AssertionError((case, "Python validator disagreement"))
                if answer != str(int(valid)):
                    raise AssertionError((case, "Rust disagreement", answer, valid))
                accepted += valid
    print(f"24000 cases, {accepted} accepted, {24000 - accepted} rejected, 0 disagreements")


if __name__ == "__main__":
    main(sys.argv[1])

import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { WeavonError, check, chunk, extract, inspect, version } from "../index.mjs";

const PARITY = fileURLToPath(new URL("../../../crates/weavon-c/tests/parity/", import.meta.url));
const FIXTURE_FEATURES = { "notes.md": "markdown", "page.html": "html", "table.csv": "office", "report.docx": "office" };
const FORMAT_FEATURES = { markdown: "markdown", docx: "office", pptx: "office", xlsx: "office", ods: "office", pdf: "pdf" };
const RECORD_HINT = "differs; after an intended change, run crates/weavon-c/tools/record_parity.py";

test(
  "the package gives the results of the Rust program",
  { skip: existsSync(PARITY) ? false : "the parity files are in the source tree only" },
  (t) => {
    const { version: current, features } = version();
    const prefix = `weavon-${current}/`;
    let compared = 0;
    for (const [fixture, feature] of Object.entries(FIXTURE_FEATURES)) {
      if (!features.includes(feature)) {
        t.diagnostic(`${fixture}: the module has no ${feature} feature`);
        continue;
      }
      const text = readFileSync(`${PARITY}expected/${fixture}.json`, "utf8");
      const expected = JSON.parse(text.replaceAll("weavon-VERSION/", prefix));
      const input = readFileSync(`${PARITY}${fixture}`);
      const options = { source: fixture };
      const { max_tokens: maxTokens, overlap_tokens: overlapTokens } = expected.chunk_options;
      const actual = {
        inspect: inspect(input, options),
        extract: extract(input, options),
        extract_address: extract(input, { ...options, address: expected.address }),
        check: check(input, options),
        chunks: chunk(input, { ...options, maxTokens, overlapTokens }),
      };
      for (const [member, result] of Object.entries(actual)) {
        assert.deepEqual(result, expected[member], `${fixture} ${member} ${RECORD_HINT}`);
      }
      compared += 1;
    }
    assert.ok(compared >= 2, `only ${compared} files had a reader`);
  },
);

test(
  "each address gives the result of the Rust program",
  { skip: existsSync(PARITY) ? false : "the parity files are in the source tree only" },
  (t) => {
    const { version: current, features } = version();
    const text = readFileSync(`${PARITY}expected/addresses.json`, "utf8");
    const table = JSON.parse(text.replaceAll("weavon-VERSION/", `weavon-${current}/`));
    let compared = 0;
    for (const [fixture, expected] of Object.entries(table)) {
      const feature = FORMAT_FEATURES[expected.inspect.format];
      if (!features.includes(feature)) {
        t.diagnostic(`${fixture}: the module has no ${feature} feature`);
        continue;
      }
      const source = `addresses/${fixture}`;
      const input = readFileSync(`${PARITY}${source}`);
      assert.deepEqual(inspect(input, { source }), expected.inspect, `${fixture} ${RECORD_HINT}`);
      for (const [address, result] of Object.entries(expected.read)) {
        const read = () => extract(input, { source, address });
        const label = `${fixture} ${address} ${RECORD_HINT}`;
        if (result.error) {
          assert.throws(
            read,
            (error) => error instanceof WeavonError && error.message === result.error,
            label,
          );
        } else {
          assert.deepEqual(read(), result, label);
        }
      }
      compared += 1;
    }
    assert.ok(compared >= 1, "no file had a reader");
  },
);

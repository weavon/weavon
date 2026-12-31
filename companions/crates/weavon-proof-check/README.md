# weavon-proof-check

This crate replays Weavon proof certificates. It reads an RFC 7 certificate, recomputes the claim from the witness, and refuses the certificate when any part differs. It also writes certificates, and it replays each witness before it writes.

The library is `no_std` with `alloc` and runs on Rust <!-- fact:msrv -->1.88<!-- /fact -->. Its only dependency is `weavon-base`. It never opens a file, a socket or a clock. The caller passes bytes and a `Fuel` budget that meters each step and each allocation.

## Replay a certificate

There are two levels of replay. Choose by what you hold.

**Standalone.** You have only the certificate bytes. `wire::replay_certificate` checks the closed JSON shape and the witness inside the envelope. The answer covers the arithmetic of the witness, and it gives no coverage credit.

```rust
use weavon_base::Fuel;
use weavon_proof_check::wire::{CheckerResult, replay_certificate};

let mut fuel = Fuel::new(1 << 20, 1 << 20, 32);
let answer = replay_certificate(b"{\"passed\":true}", &mut fuel);
assert_eq!(answer, Ok(CheckerResult::Rejected));
```

**Grounded.** You can also resolve the pinned files. Implement `Pins`, which has two methods.

- `load(role, id, digest)` returns one pinned file. The crate hashes the bytes again.
- `observe(profile, request)` returns a fresh canonical answer to one request. The crate compares it with the claim. The answer must come from a tool that is independent of the producer. [Answer a request](#answer-a-request) has the details.

Then call the replay that fits the claim.

| Claim | Evidence | Grounded replay |
| --- | --- | --- |
| `norm_clash` | Farkas, integer split | `norm::replay` |
| `layout_optimum`, `layout_too_full` | cost table, lower bound | `cost::verify_layout` |
| `figure_cover` | ledger | `coverage::credit` or `verify` |
| `all_dependents_accounted` | ledger, living graph report | `coverage::credit` or `verify` |
| `safe_output` | disarm report | `coverage::credit` or `disarm::verify` |
| `content_preserved` | ledger, disarm report | `coverage::credit` or `disarm::verify` |
| `no_norm_clash`, `merge_conserves_edits`, `tex_dual_output_aligned` | ledger | `coverage::credit` |
| `glyph_mapping_evidence` (v1.1) | glyph evidence file | `coverage::credit` |
| `norm_impossible`, `inverse_typeset_feasible`, `faithful_redaction`, `pdf_profile_conformance` | as RFC 7 pairs them | standalone only, `coverage::credit` refuses them |

`Verified` means that the witness proves the claim over a nonempty population. `Inapplicable` means that the population is empty. `Error::Budget` says that the budget ran out, and it says nothing about the proof.

## Contract clashes

`norm::Instance::decode` reads an RFC 10 graph, an independent clause inventory, a policy and a manifest. It reads each contract source again and requires a finding for each structural gap.

`norm::check_clash` replays one `Clash` against that case. It requires all of these facts.

1. The path follows the policy and ends at a target state. In one context, all edges that can reach a target have the same active clauses, so the answer does not depend on the path. An edge counts only when its guards hold in the state that it reaches.
2. Each core clause is active at that state, and no active override defeats it.
3. The proof holds. A linear proof needs exact weights and a contradiction. An integer split has at most 16 bounds on a path and never splits a real variable. A derivation follows the equality, guard, override and deontic rules.
4. Each clause deletion has a model that satisfies the rest. The model is empty when the core has no variables. A ban also holds in the model on each day that it covers, even when only the window of a different norm has a variable for that day.

`norm::emit` writes the finding, its certificate and its deletion inputs. RFC 7 has no evidence kind for a derivation, so a derivation has a finding and no certificate. `norm::graph` inserts replayed findings into the base graph.

A certificate pins its finding, and the finding names its certificate. The pinned digest is therefore the digest of the finding without `certificate_digest_sha256`.

A producer can use three helpers. `norm::check_model` checks one model. `norm::check_linear` checks the arithmetic of one linear proof without a case, so it never replaces `norm::check_clash`. `norm::coverage` writes the RFC 10 coverage of a clause array.

The policy lists the states of each context. The first state has the key `initial`, and an edge never goes back in time. `active` names the clauses in force after the edge. A guard is a predicate over the values of the reached state.

```json
{
  "contexts": [
    {
      "id": "default",
      "states": [
        {"key": "initial", "day": "2026-01-01", "valuation": []},
        {"key": "closing", "day": "2026-03-01", "valuation": []}
      ],
      "targets": ["closing"],
      "edges": [
        {
          "from": "initial",
          "to": "closing",
          "event": "closing_due",
          "guards": [],
          "active": ["cl_1_buyer", "cl_2_tax", "cl_3_cap"]
        }
      ]
    }
  ]
}
```

A context can also have `windows`. Each window has a `row`, an inclusive `first_day` and `last_day`, and `choices` with one Boolean variable for each day. A norm without a window applies on every day.

## Answer a request

A replay asks the host one question and gives its SHA-256 to `observe`. `coverage::request` and `disarm::request` write the manifest behind that digest. The host answers a manifest only after it has read every file that the manifest names. It keeps the answer under the digest of the manifest, and it returns `Error::Evidence` for every other digest.

The manifest is canonical JSON. This one asks for the ledger of a merge.

```json
{
  "claim": "merge_conserves_edits",
  "inputs": [
    {
      "artifact_id": "source.bin",
      "byte_size": 6,
      "digest_sha256": "41cf6794ba4200b839c53531555f0f3998df4cbb01a4d5cb0b94e3ca5e23947d",
      "role": "source"
    }
  ],
  "operation": "ledger",
  "output": {
    "artifact_id": "result.bin",
    "byte_size": 6,
    "digest_sha256": "f6a214f7a5fcda0c2cee9660b7fc29f5649e3c68aad48e20e950137c98913a68",
    "role": "result"
  },
  "policy": {
    "policy_digest_sha256": "8e5d61495beb224b73f2378c946e8e82cb27775deb3a5ce359da8cdafcf97022",
    "policy_id": "replay.ledger_v1",
    "policy_version": "1.0.0"
  },
  "population": {
    "digest_sha256": "e91b6c3da70442391562d72e77e3a07a9f735b584350229bd7a7f1a4044ca403",
    "source": "independent.fixture",
    "unit": "edit"
  },
  "profile": "replay.merge_conserves_edits",
  "profile_version": "1.0.0",
  "revision": {
    "generation": 7,
    "revision_id": "rev-7",
    "source_tree_digest_sha256": "41cf6794ba4200b839c53531555f0f3998df4cbb01a4d5cb0b94e3ca5e23947d"
  },
  "schema": "weavon.replay_request",
  "schema_version": "1.0"
}
```

The manifest never holds the claimed answer. It leaves out the evidence and the counts, the report body that RFC 14 lists as an input, and the output of a glyph claim. The inputs keep the order of the certificate.

The answer is canonical JSON too. Its shape depends on the operation.

| Operation | Profile | Answer |
| --- | --- | --- |
| `ledger` | `replay.<claim>` | the complete array of ledger entries |
| `join`, `height_bound` | `replay.cost_table` | the evidence object without `kind`, `mode`, `table_digest_sha256` and the chosen or least value |
| `report` | `replay.all_dependents_accounted` | `commit`, `edges`, `generation`, `nodes`, `read_set`, `reviews`, `revision_id` of the report |
| `report` | `replay.figure_cover` | `generation`, `inventory`, `model`, `output`, `page_diff`, `revision_id`, `source`, `source_analysis` of the report |
| `report` | `replay.disarm_report` | `active_inventory`, `budget`, `build`, `generation`, `input`, `isolation`, `preservation`, `profile`, `revision_id`, `safe_bytes`, `transcript` of the report |
| `glyph` | `pdf.glyph-v1` | for each occurrence, its `occurrence_id` with `outline_sha256` or with `unavailable` |

The two disarm claims share the question of their report. That manifest has no `claim` and no `population`. Its output has the role `result` and the identifier `candidate`, and it is absent when the report has no candidate.

## Glyph distances

A glyph claim says how much each drawn outline differs from pinned reference outlines. It never says that the document text is correct. The host reads the PDF and its font programs, and gives the outline of each occurrence. This crate draws the outlines and computes every distance again.

An outline is `[[[x, y], ...], ...]`, one array for each closed contour. The first entry of a contour is a point. A later entry has two integers for a line, four for a quadratic curve and six for a cubic one. A coordinate is at most 2^20 in size.

1. A curve becomes 16 chords at equal steps of its parameter. A contour that lies on one line has no ink.
2. The ink box is scaled so that its longer side is 56 pixels, and it is centered on 64 by 64 pixels. Each pixel has 8 by 8 samples with the nonzero winding rule. A pixel is dark when at least 32 samples are inside.
3. A reference has 15 variants. They are the shears by -2 to 2 eighths, applied before the scaling, each with the plain, the greatest and the least coverage of a 3 by 3 neighborhood.
4. Each variant is compared at 25 shifts of at most 2 pixels along each axis.

A comparison has four parts in thousandths. Each division rounds half up.

| Part | Value |
| --- | --- |
| J, grayscale | 1 minus the sum of the lesser coverages over the sum of the greater ones |
| C, edges | the mean distance to the nearest edge of the other drawing, taken in both directions and averaged. Each distance is at most 8 pixels, which is 1000, and it is rounded before the mean |
| T, topology | 500 times the sum of two differences, in the number of parts and in the number of holes, at most 1000 |
| A, aspect | the difference of the two aspect ratios over the greater one |

An edge pixel is a dark pixel with a side neighbor that is not dark. A part or a hole has at least 4 pixels. Ink also connects across corners, and paper does not.

The score is `(45 J + 35 C + 15 T + 5 A) / 100`. The distance to a reference is the comparison with the least score, and equal scores keep the least parts. `glyph::distance` returns its four parts. An outline without a dark pixel has no distance, so its occurrence is `empty_outline`. An occurrence without a measurement stays in the total.

`glyph::tally` replays only the arithmetic of claimed distances. Only `coverage::credit` draws the outlines.

## Names that a host resolves

RFC 7 leaves these names open. This crate fixes them.

| File | Role | Identifier |
| --- | --- | --- |
| Input or output of a certificate | the role in the envelope | the artifact ID in the envelope |
| Policy | `policy` | policy ID, which is `norm.replay` for a clash |
| Source tree | `source_tree` | revision ID |
| Population | `population` | population source |
| Contract source | `contract_source` | `artifact_id` of the document in the graph |
| Base graph, inventory, manifest | `norm_graph`, `inventory`, `manifest` | graph ID |
| Deletion models | `deletion_inputs` | finding ID |
| Detached report | the artifact schema | the proof profile |
| Glyph inputs | `source_pdf`, `text_show_inventory`, `references`, `normalization` | the artifact ID in the envelope |
| Glyph output | `glyph_evidence` | the artifact ID in the envelope |
| Drawn outline | `glyph_outline` | the first occurrence that draws it |
| Reference outline | `reference_outline` | reference ID |

## Limits

`Rejected` and an `Error` say that this crate gives no credit. They do not say that the claim is false. An input outside these limits is refused, never rounded.

| Value | Limit |
| --- | --- |
| Count, byte size, generation | below 2^64 on every target, also on 32-bit ones |
| Numerator or denominator in a certificate | signed 128 bits, in lowest terms |
| Numerator or denominator during a computation | 131,072 bits |
| Pairs in a sign test | 120, with no result below six nonzero differences |
| Bounds on one path of an integer split | 16 |
| Outline coordinate | 2^20 in size |

Each value has the same fuel cost on 32-bit and 64-bit targets.

- `coverage::credit` refuses `norm_impossible`, `inverse_typeset_feasible`, `faithful_redaction` and `pdf_profile_conformance`, because no replay here reads their sources.
- `cost::verify_layout` replays the pinned certificate. It does not check the page frames of the layout.
- RFC 7 binds no claim to `certificate_id`, `producer` or `checker_version`. A grounded replay of a clash or a report compares complete certificates, so it does bind them.

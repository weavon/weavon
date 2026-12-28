# 0009. Scope guard

Status. Accepted. Recorded on 2026-12-09, amended on 2026-12-25. The pack signature and executable pack rules refer to [0013](0013-pack-signatures.md), which is proposed.

## Context

Weavon reads, converts, checks and changes documents. Many requests ask for a larger product around those jobs. Each such product brings its own large code base, its own dependencies and its own security risks. A clear list of what Weavon does not build lets a contributor and a reviewer close such a request with one link.

## Decision

Weavon does not build these products.

1. A WYSIWYG editor (an editor that shows the document as it prints while the user types).
2. An embedded JavaScript browser engine.
3. A framework that trains or fine-tunes machine learning models.
4. Cloud large language models (LLMs), embedded LLMs, embedding models, or generative prose rewriting.
5. Chat with your documents.
6. A document management system.
7. A hosted e-signature service.
8. A Turing-complete layout language (a layout language in which a document can run any program).

A request for one of these products gets a reply with a link to this record. Weavon can give such a product an interface instead, for example a command of [0001](0001-commands.md), a hook of [0004](0004-seams.md), or the chunks of [0002](0002-locators.md).

### Optional offline perception packs

When geometry alone cannot identify a field or formula, a user may install a pack to recognize it offline. Examples include an `FFDetr` ONNX model to locate blank fields on a flat PDF form and optical character recognition (OCR) for formulas on scanned pages.

A perception pack must be deterministic and meet all five rules.

1. **Separate installation.** The user installs the pack explicitly. Its model files stay outside the `weavon` binary, which must meet the limits in `spec/size-budgets.json`.
2. **Verification and repeatability.** Before loading a pack, Weavon checks its signature and each file's pinned SHA-256 digest as described in [0013](0013-pack-signatures.md). The pack makes no network calls and returns the same output for the same input.
3. **Fixed architecture.** A pack accepts page images or layout regions and returns only coordinates, field types, or formula markup. The exclusions above still apply.
4. **Explicit review.** A pack cannot change document text without an explicit request from the user or caller. `FFDetr` may suggest blanks on flat forms only for interactive review. Weavon must never fill these blanks unattended.
5. **Process and resource limits.** The pack runs in a separate process as an executable pack or through a typed hook under [0004](0004-seams.md) and [0013](0013-pack-signatures.md). It must obey `Context::limits`.

## Reasons

- Each item is a product of its own size, and other projects build it.
- An embedded browser engine or a Turing-complete layout language would run untrusted programs inside a converter. A document converter must stop at its limits on each input.
- Cloud model calls need network access. A conversion must give the same output offline.
- The executable pack design for OCR in [0013](0013-pack-signatures.md) also lets users install a model for a specific task without adding it to every copy of Weavon.
- A hosted service needs servers, accounts and storage. Weavon is a program and a library.
- Weavon serves these products better as a dependency. Its locators, chunks, structured output and signatures are the inputs that such products need.

## Rejected options

- **Decide each request on its own.** Each discussion would start again, and the decisions could differ.
- **Build a small version of each product.** A small version of an editor or a chat tool still brings its dependencies and its risks into Weavon.
- **Optional features behind Cargo features.** The code would still need tests, reviews and security fixes in this repository.
- **Bundle model weights with Weavon.** Every user would download the weights, even for conversions that use no model.
- **Allow prose generation or cloud calls in a perception pack.** Rewriting prose can change the meaning of a document. Cloud calls require a connection.

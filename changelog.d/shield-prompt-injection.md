### Added

- Add `weavon::shield`, a scan that finds hidden instructions for AI models in untrusted documents. It reads the hidden channels of HTML, Markdown, LaTeX, reStructuredText, AsciiDoc, Org, RTF, DOCX, PPTX, XLSX, OpenDocument, EPUB and PDF files, finds invisible Unicode text, chat-role tokens and active content, and gives a verdict with findings as text, JSON, SARIF or diagnostics. A scan that cannot read a part of the document never gives a clean verdict. `UntrustedEnvelope` wraps document text in boundary lines that the text cannot forge.

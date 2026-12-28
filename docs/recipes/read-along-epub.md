# Build a read-along EPUB 3 with Media Overlays

Use [read_along_epub.py](../../tools/recipes/read_along_epub.py) to combine any `weavon` source document, a WebVTT or SRT cue file, and a recorded audio track into an EPUB 3 Media Overlays package.
The script copies the audio file without decoding or synthesizing speech.

## Build the edition

```sh
python3 tools/recipes/read_along_epub.py book.md \
  --media-overlays cues.vtt --audio book.mp3 \
  --report alignment.json -o read-along.epub
```

The script performs five steps.

1. Converts the input document to EPUB 3 with `weavon -t epub3`.
2. Matches timed cues to spine passages in order and assigns stable element IDs in each chapter XHTML file.
3. Writes one SMIL 3.0 Media Overlay document per matched chapter with exact `clipBegin` and `clipEnd` timestamps from the cue file.
4. Copies the audio file into `EPUB/audio/`, appends the `-epub-media-overlay-active` highlight rule to the stylesheet, and updates `EPUB/content.opf` with manifest entries, `media-overlay` links, and `media:duration` metadata.
5. Validates the package structure and writes a JSON alignment report listing matched passages, unmatched passages, unmatched cues, and time gaps above `--gap-ms` (default 500 milliseconds).

## Test

The [read-along EPUB tests](../../tools/recipes/tests/test_read_along_epub.py) build an EPUB 3 edition from a multi-chapter Markdown book, WebVTT cues, and an audio file through `weavon`.
They verify that SMIL timestamps match every cue, that every SMIL fragment resolves to an XHTML element ID, that the audio bytes copy unchanged, and that the report lists planted unmatched passages and time gaps.

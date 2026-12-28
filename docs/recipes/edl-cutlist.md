# Build EDL cut lists, retimed captions, and SSML

Use [edl.lua](../../tools/recipes/edl.lua) and [edl_cutlist.py](../../tools/recipes/edl_cutlist.py) to generate CMX 3600 edit decision lists, retime WebVTT or SRT captions after cuts, shift subtitle tracks, and export W3C SSML.
The workflow runs on text and timecodes only and needs no audio codecs.

## Write an EDL with the Lua writer

Describe the kept segments in a Markdown table and run `weavon` with `-t tools/recipes/edl.lua`.

```markdown
---
title: Episode 12
fps: 30
---

| source | reel | in | out | precision | note |
| --- | --- | --- | --- | --- | --- |
| interview.wav | AX | 00:00:05.000 | 00:00:18.500 | word | intro |
| interview.wav | AX | 00:01:02.000 | 00:01:24.000 | cue-only | chapter two |
```

```sh
weavon cuts.md -t tools/recipes/edl.lua -o episode12.edl
```

Each entry lists the source reel, source in and out SMPTE timecodes, cumulative record in and out timecodes, and `* FROM CLIP NAME`.
Any row without word-level or frame-level precision gets `* WARNING: CUE-ONLY CUT`.

## Cut captions, retime subtitles, and export SSML

Use [edl_cutlist.py](../../tools/recipes/edl_cutlist.py) to apply a JSON cut list to a WebVTT, SRT, or word-timed JSON transcript.

```sh
python3 tools/recipes/edl_cutlist.py cut transcript.vtt \
  --cuts cuts.json --source interview.wav --fps 30 \
  --edl edit.edl --captions retimed.vtt --report cut-report.json
```

Shift or scale an existing caption track with `retime`.

```sh
python3 tools/recipes/edl_cutlist.py retime captions.srt --offset 1.5 --rate 1.001 -o shifted.srt
```

Convert timed cues into W3C SSML 1.1 with pause elements derived from cue gaps.

```sh
python3 tools/recipes/edl_cutlist.py ssml retimed.vtt --lang en-US -o speech.ssml
```

## Test

The [EDL cut list tests](../../tools/recipes/tests/test_edl_cutlist.py) check that every cue-only cut is flagged while word-timed cuts stay clear.
They also verify SMPTE timecodes, retimed caption alignment, subtitle shifting, SSML XML validity, and live execution of `edl.lua` through `weavon`.

# Merge chat exports without losing conflicts

Use [chat_merge.py](../../tools/recipes/chat_merge.py) to combine two or more JSON chat exports by stable message ID.
The script keeps every conflicting version of a message, records missing attachments, flags timestamps with no time zone, and prints per-export SHA-256 provenance.

## Prepare the exports

The script reads JSON exports with a `messages`, `chat_messages`, `items`, or `mapping` field, or a top-level list of message objects.
Each message uses `id` (or `message_id` or `ts`) as its stable key.

```json
{
  "messages": [
    {
      "id": "m-101",
      "sender": "ada",
      "timestamp": "2026-12-20T09:15:00Z",
      "text": "Approved the budget.",
      "attachments": [{"name": "budget.pdf", "path": "budget.pdf"}]
    }
  ]
}
```

## Merge the exports

Write a Markdown record or pass an HTML, PDF, or DOCX output path so the script renders the merged timeline through `weavon`.

```sh
python3 tools/recipes/chat_merge.py export_a.json export_b.json \
  --attachments-dir files/ --json-report report.json -o merged.html
```

To join the merged record with cover notes into one document, write Markdown first and run `weavon build`.

```sh
python3 tools/recipes/chat_merge.py export_a.json export_b.json -o merged.md
weavon build cover.md merged.md -s -o dossier.html
```

## What the script checks

- Two exports with identical copies of a message produce one entry that lists both source exports.
- Two exports with different text, sender, timestamp, reply target, edit state, or attachment list keep both versions under the same message ID and name every differing field.
- An attachment marked `missing` or absent under `--attachments-dir` appears as `MISSING ATTACHMENT` in the output and counts toward `missing_attachment_count` in the JSON report.
- A timestamp without an explicit UTC or numeric offset carries a missing time zone flag.

## Test

The [chat merge tests](../../tools/recipes/tests/test_chat_merge.py) merge two exports with 10 planted conflicts and verify that all 10 conflicts and all 20 versions survive.
They also check missing attachments, missing time zones, ChatGPT and Claude export layouts, and live HTML output through `weavon`.

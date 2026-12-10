# ADR 0009 — Omitting base64 payloads while reading

[日本語](0009-omit-base64-payloads.md) | **English**

- Status: **Accepted / Implemented locally**
- Date: 2026-12-10
- Related: [ADR 0002 (Japanese)](0002-cursor-and-resource-boundaries.md), [ADR 0007](0007-untrusted-log-evidence.en.md),
  [ADR 0008](0008-explicit-uninspected-skip.en.md), `src/query/{strip,reader,export_v2,runner}.rs`

## 1. Problem

Claude Code writes each screenshot a tool reads twice as base64 on one line: as `source.data` of the image block
in the tool result and as `toolUseResult.file.base64`. In one local transcript, 83 lines totaling 107.5 MB
exceeded 1 MiB; without base64 they totaled 0.09 MB. Codex writes images as data URLs in `image_url`
(`data:image/png;base64,...`).

Such lines exceed `--max-record-bytes` (1 MiB by default), become `uninspected`, and a default search stops there.
`--skip-uninspected` (ADR 0008) reads past them, but the text of skipped lines is not searched. Yet images only ever
render as `[image]` in both the viewer and legacy extraction; no output uses the base64 bytes.

## 2. Options considered

| Option | Assessment |
|---|---|
| A. Drop base64 payloads while reading and apply the limit to what remains (always on) | Rendered text is unchanged, lines with images become fully searchable, and the memory limit still holds. **Chosen** |
| B. Drop them only with an explicit flag | The default still stops, and users must know the flag. Nothing in the output is lost by dropping, so there is no reason to switch |
| C. Raise the default limit | The needed value depends on the number of images, and per-line memory grows |
| D. Drop every long string regardless of key | Loses long text such as tool output |

## 3. Decision

Every JSONL line (`SourceReader`) and every OpenCode v2 export element passes through `Base64Stripper` while it is read.

- **Dropped values:** JSON string values whose base64 part reaches 4 KiB and that are either
  1. the value of a `data` or `base64` key made only of base64 characters (`A-Z a-z 0-9 + / = - _` and `\/` `\n` `\r`), or
  2. a data URL starting with `data:<type>;base64,` under any key; the `data:<type>;base64,` header is kept.
- **Replacement:** the payload becomes `[base64 omitted: N bytes]`, where N counts the removed raw JSON bytes. Keys
  and sibling values (`media_type`, `dimensions`, `originalSize`, ...) stay.
- **Limit:** `--max-record-bytes` applies to the bytes retained after removal. A payload stops being retained once it
  passes 4 KiB, so a whole line is never held in memory.
- **Positions:** `source.byte_start` / `byte_end`, `event_id`, cursors, anchors, and `scan.read_bytes` describe the
  original file.
- **Misdetection:** if a non-base64 byte appears after removal started, the line is re-read without removal when it
  fits the limit, so no text is lost; otherwise it stays `uninspected` as before.
- **Counts:** the number and bytes of removed values appear as `counts.base64_omitted: {"values", "bytes"}`.
- Objects and arrays are tracked up to 256 levels; deeper content is not removed.

## 4. Consequences

- Claude Code and Codex lines with images are no longer `uninspected`, and default settings search their full text. On a
  local transcript of about 244 MB, a default search returned `status: ok` with 0 `uninspected`, removing 487 values
  (about 200 MB). It took about 1.0–1.2 s, about 1.6 times `main` with 83 lines skipped (0.65–0.72 s).
- Images still render as `[image]`, so rendered text is unchanged. Read the original file through `source.byte_*`
  if the base64 payload is needed.
- `--skip-uninspected` (ADR 0008) remains for lines that exceed the limit for reasons other than base64.
- Legacy extraction (`-o`) is unchanged; it already writes images as `[image]`.
- Verified by the unit tests in `src/query/strip.rs`, `base64_claude_screenshot_line_is_read_without_payload`,
  `base64_codex_image_url_is_omitted`, `base64_lookalike_text_is_reread_and_kept_whole`,
  `base64_omitted_lines_keep_cursor_and_event_lookup`, and `base64_export_data_url_part_is_omitted_not_uninspected`.

# ADR 0008 — Explicitly skipping uninspected records

[日本語](0008-explicit-uninspected-skip.md) | **English**

- Status: **Accepted / Implemented locally**
- Date: 2026-12-10
- Related: [ADR 0002 (Japanese)](0002-cursor-and-resource-boundaries.md), [ADR 0007](0007-untrusted-log-evidence.en.md),
  [viewer requirements (Japanese)](../requirements/session_viewer_cli.md), `src/query/{runner,cursor}.rs`, `src/cli.rs`

## 1. Problem

`view` / `search` do not parse a line above `--max-record-bytes` (1 MiB by default). They report it as
`uninspected` with its byte range and stop scanning there (ADR 0002 §5). This contract keeps unread
records from being treated as processed, and `a09_budgets_record_limit_and_retry` locks it in.

Recent Claude Code transcripts store screenshots read by tools as base64 twice on one line, so dozens of
lines exceed 1 MiB. A search with the default limit stops at the first such line and cannot reach any
later conversation. A larger limit works, but users cannot know the needed value in advance.

## 2. Options considered

| Option | Assessment |
|---|---|
| A. An explicit `--skip-uninspected` that keeps recording over-limit lines and continues scanning | Leaves the default contract unchanged and matches the requirement that a later explicit skip record its ranges separately and exclude them from completeness claims. **Chosen** |
| B. Continue scanning by default | No flag needed, but it breaks the default contract (rows after an over-limit line are not treated as processed) |
| C. Raise the default limit | The needed value depends on the number of images, so any value can still stop a scan; it also raises the per-line memory limit |
| D. Skip only the base64 images inside an over-limit line and read its text | Needs partial parsing of over-limit lines and changes the reader design that never parses them (N01). Deferred (later implemented by [ADR 0009](0009-omit-base64-payloads.en.md), which drops base64 payloads while reading) |

## 3. Decision

Add `--skip-uninspected` to `view` and `search`. It is off by default, and behavior without it is unchanged.

When it is on:

- Over-limit lines are still counted in `counts.uninspected`, and scanning continues after them.
- The response stays `status: partial` with rc1. No `append_cursor` is issued, and `exhausted` is `false`.
- `counts.uninspected.records` is the total skipped. `samples` lists the first 8, each with a `retry_cursor`
  that rereads that position with a larger limit.
- One response skips at most 4,096 lines. Past that it stops at that line as in the default mode and returns
  `counts.uninspected.skip_limit_reached: true`, so the recorded start offsets do not grow with the input.
  The line it stops at is always added to `samples`, beyond the first 8, so its `retry_cursor` continues the scan.
  A cursor in this mode may resume at an over-limit line, which is skipped and counted again (a cursor without
  the mode still needs a larger limit there, or it fails with `offset_out_of_range`).
- A page cursor carries the mode (`skip_uninspected`) and the number of lines skipped before it
  (`skipped_uninspected`). The next page reports that number as `counts.uninspected.skipped_before_cursor` and
  stays `partial`, so a later page alone is never read as complete coverage.
- Omitting the flag on resume inherits the mode. Adding `--skip-uninspected` to a cursor issued without it is a
  `filter_mismatch`, so skipping never starts silently mid-way. An append cursor is issued only when nothing was
  skipped, so it carries only the mode, with a count of 0.
- Both new fields use `#[serde(default)]`; older cursors still decode, and `CURSOR_VERSION` stays 1.

## 4. Consequences

- The default contract and existing users are unaffected. For Claude Code transcripts, adding
  `--skip-uninspected` after a `partial` response lets a search continue past image lines.
- Text inside a skipped line is not searched. Reread it with its `retry_cursor` or a larger `--max-record-bytes`.
- `--with-pair` correlation already counted uninspected lines and continued, so it is unchanged; a counterpart
  inside a skipped range is reported as `unknown_pair`.
- Verified by `d1_skip_uninspected_reads_rows_after_oversized_record`,
  `d1_skip_uninspected_page_cursor_keeps_partial_and_mode`,
  `t_skip_uninspected_reads_message_after_oversized_element`, `cursor_without_skip_fields_decodes`, and
  `a09_budgets_record_limit_and_retry`.

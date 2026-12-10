# Input formats and sources

[日本語](INPUT_FORMATS.md) | **English**

The supported formats differ in how much of their structure is documented and whether that structure is guaranteed to remain stable.
Each parser ignores unknown fields. Use `--format` to select the format if automatic detection fails.

| Format | Reference | Basis for support and limitations |
|---|---|---|
| Codex CLI 0.152.0 | [official `recorder.rs`](https://github.com/openai/codex/blob/rust-v0.152.0/codex-rs/rollout/src/recorder.rs) / [official compatibility tests](https://github.com/openai/codex/blob/rust-v0.152.0/codex-rs/rollout/src/tests.rs) | References use the same tag as the tested `codex-cli 0.152.0`. Support is based on the code that writes one JSONL line at a time and examples containing `timestamp` / `ordinal` / `type` / `payload`. |
| Claude Code | [official Sessions docs](https://code.claude.com/docs/en/sessions#where-transcripts-are-stored) / [official `.claude` directory docs](https://code.claude.com/docs/en/claude-directory) | Official docs describe the storage location and each line as a message, tool, or metadata object. The internal line format may change between releases. The parser supports verified forms of `sessionId` / `uuid` / `message.content`; future compatibility is not guaranteed. |
| OpenCode 1.18.26 run | [CLI docs — `run --format json`](https://dev.opencode.ai/docs/cli/#run) / [v1.18.26 `run.ts`](https://github.com/anomalyco/opencode/blob/v1.18.26/packages/opencode/src/cli/cmd/run.ts) / [SDK type definitions](https://github.com/anomalyco/opencode/blob/v1.18.26/packages/sdk/js/src/v2/gen/types.gen.ts) / [session schema](https://github.com/anomalyco/opencode/blob/v1.18.26/packages/schema/src/v1/session.ts) | Targets stdout NDJSON from `run --format json`; types and implementation are pinned to the verified version. |
| OpenCode 2.2.5 export | [v2.2.5 CLI export](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/cli/src/commands/handlers/session/export.ts) / [Desktop export](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/app/src/session/commands/export.ts) / [official types](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/client/src/promise/generated/types.ts) | Supports `{"info":...,"messages":[...]}` from `opencode session export <session-id>` for `view -i` / `search -i`. Legacy extraction and automatic `sessions` discovery are out of scope. Preserves original JSON byte ranges, lines, and subevents. Whole-document cap 128 MiB, `--max-record-bytes`, and fixed-snapshot page cursors only. Desktop output was not measured. |

After updating the Codex reference tag, the Claude Code CLI, or the supported OpenCode version,
add synthetic test fixtures and confirm that `just check` passes before accepting the change.

## Provenance kept and information lost

| Format | Kept | Lost or limited |
|---|---|---|
| Codex CLI | `timestamp` / `ordinal` / `type` / `payload`, session_meta id/cwd, call_id, tool name, output | Encrypted reasoning bodies cannot be restored. Code-mode custom tools may be dropped by legacy extraction. Unknown `type` values become `unknown` |
| Claude Code | `sessionId` / `uuid` / `cwd`, text/thinking/tool_use/tool_result in message.content, provenance of `isMeta` / `isCompactSummary`, `origin.kind` on user rows, prompts sent during a turn (`attachment.type: queued_command`) | The internal line format may change between releases. `attachment` records other than `queued_command` and UI-only records are omitted by default. No Claude version is pinned |
| OpenCode run | NDJSON from `run --format json`, sessionID, text/reasoning/tool_use/tool_output parts | User prompts or model names absent from run JSONL are not invented. Databases are out of scope |
| OpenCode 2.2.5 export | `info.id` / `info.title`, user text in `messages[*]`, assistant text/reasoning/tool content, tool state (completed/error/running/streaming), `time.created`, original JSON byte range/line/subevent | Unknown message/content types keep only a count and position, not a body. Databases, automatic `sessions` discovery, append monitoring, and export-completeness guarantees are out of scope. Whole-document reads are capped at 128 MiB |

For OpenCode v2 tool errors, both the output body and `state.error.message` are searchable.
Unknown tool states become `unknown`, not pending calls. Unknown tool content keeps a count and
position without exposing its body.

The 128 MiB cap limits the input file, not total process memory. The reader holds the original
bytes and an index of element positions. Metadata and tool-pair scans also re-read the whole file.
The `info` object is capped at 2 MiB and `info.id` at 512 bytes. Each element can produce at most
256 events; exceeding that limit produces a partial result. Keep the file unchanged while reading.
Reading the whole export does not prove that it contains the original session's complete history.

The following was observed in Claude Code 2.1.319–2.1.341 transcripts and is locked in by synthetic tests.

- A message's origin comes from `origin.kind` on each user row: `human` is `human`,
  `auto-continuation` and `task-notification` are `framework`, and anything else or a missing value
  is `unknown`. The turn-wide `turnOrigin` / `promptSource` fields are not used. `tool_result` rows
  carry no `origin`.
- A prompt sent while the assistant is responding is left as `attachment.type: queued_command` after
  `queue-operation` rows (enqueue and remove). The viewer reads it as one user event whose text is
  `attachment.prompt` (a string or an array of text blocks), with its origin from
  `attachment.origin.kind`. Legacy extraction writes `human` as `kind: user` and `framework` as
  `kind: injected` / `origin=framework`.
- Leading `mode` / `permission-mode` rows carry `sessionId` but no `cwd`, so `sessions` reads `cwd`
  from later rows independently of the session id.
- `mode`, `permission-mode`, `session-owner`, `atis-latch`, `api-request`, `api-request-route`,
  `api-request-blob`, `api-request-shape`, `data-flow-records`, `last-prompt`, `ai-title`, `agent-name`,
  `queue-operation`, `system`, `file-history-snapshot`, `file-history-delta`, `tools-used`, `derived-from`,
  `cost-state`, and `attachment` other than `queued_command` are known types without conversation. The
  viewer counts them in `counts.excluded_known_type` and shows them in no scope. Unlisted types are
  still `unknown`.
- Tool results that read screenshots write the image twice as base64 (`source.data` and
  `toolUseResult.file.base64`), so one line can exceed 1 MiB. The viewer drops these payloads while reading and
  keeps siblings such as `media_type` ([ADR 0009](adr/0009-omit-base64-payloads.en.md)); Codex `image_url` data URLs
  are handled the same way. Lines that exceed the limit for other reasons can be read past with
  `--skip-uninspected` ([ADR 0008](adr/0008-explicit-uninspected-skip.en.md)).

Legacy extraction keeps `isMeta` as `injected` / `origin=framework` and `isCompactSummary` as
`compacted` / `origin=compaction`. The viewer excludes both from hard scope. Extraction does not
apply the viewer's exclusions, so reasoning, internal instructions, and compaction text may remain
in the output.

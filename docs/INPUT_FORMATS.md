# 入力形式と参照資料

**日本語** | [English](INPUT_FORMATS.en.md)

対応する形式は、仕様の公開範囲や、将来も同じ形式で読めるかどうかが異なります。
各パーサーは未知のフィールドを無視します。形式を自動判定できない場合は、`--format` で指定できます。

| 形式 | 参照URL | 対応の根拠と制約 |
|---|---|---|
| Codex CLI 0.152.0 | [公式 `recorder.rs`](https://github.com/openai/codex/blob/rust-v0.152.0/codex-rs/rollout/src/recorder.rs) / [公式互換テスト](https://github.com/openai/codex/blob/rust-v0.152.0/codex-rs/rollout/src/tests.rs) | 検証に使った `codex-cli 0.152.0` と同じタグを参照。JSONLを1行ずつ書く実装と、`timestamp` / `ordinal` / `type` / `payload` を含む実例に基づく。 |
| Claude Code | [公式 Sessions 文書](https://code.claude.com/docs/en/sessions#where-transcripts-are-stored) / [公式 `.claude` directory 文書](https://code.claude.com/docs/en/claude-directory) | 保存場所と、各行がメッセージ・ツール・メタデータのオブジェクトであることは公式文書に基づく。各行の内部形式はリリースごとに変わり得る。`sessionId` / `uuid` / `message.content` は確認済みの形式に対応しているが、将来の互換性は保証しない。 |
| OpenCode 1.18.26 run | [CLI公式文書 — `run --format json`](https://dev.opencode.ai/docs/cli/#run) / [v1.18.26 `run.ts`](https://github.com/anomalyco/opencode/blob/v1.18.26/packages/opencode/src/cli/cmd/run.ts) / [SDK型定義](https://github.com/anomalyco/opencode/blob/v1.18.26/packages/sdk/js/src/v2/gen/types.gen.ts) / [session schema](https://github.com/anomalyco/opencode/blob/v1.18.26/packages/schema/src/v1/session.ts) | `run --format json` が標準出力に書き出すNDJSONに対応。型定義と実装の参照先は、検証したバージョンに固定。 |
| OpenCode 2.2.5 export | [v2.2.5 CLI export](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/cli/src/commands/handlers/session/export.ts) / [Desktop export](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/app/src/session/commands/export.ts) / [公式型](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/client/src/promise/generated/types.ts) | `opencode session export <session-id>` の `{"info":...,"messages":[...]}` に対応。`view -i` / `search -i` 専用で、legacy抽出と `sessions` の自動探索は対象外。要素の元JSON byte範囲・行・subeventを保持する。全体128 MiB、`--max-record-bytes`、固定snapshotのpage cursorのみ。Desktop出力は実測していない。 |

Codexは実装タグを更新したとき、Claude CodeはCLI更新後、OpenCodeは対応対象バージョンを更新したときに、
合成データのテストケースを追加し、`just check` の成功を確認してから変更を取り込みます。

## 保持する由来と失う情報

| 形式 | 保持するもの | 失われ得るもの・制約 |
|---|---|---|
| Codex CLI | `timestamp` / `ordinal` / `type` / `payload`、session_meta の id・cwd、call_id、ツール名、出力 | 暗号化 reasoning の本文は復元できない。code mode の custom tool は legacy 抽出では取り出せない場合がある。未知の `type` は `unknown` になる |
| Claude Code | `sessionId` / `uuid` / `cwd`、message.content の text・thinking・tool_use・tool_result、`isMeta` / `isCompactSummary` の由来、user 行の `origin.kind`、ターン中に送った発言（`attachment.type: queued_command`） | 行内形式はリリース間で変わり得る。`queued_command` 以外の `attachment` や UI 専用 record は既定で抽出しない。Claude の検証版は固定していない |
| OpenCode run | `run --format json` の NDJSON、sessionID、part の text・reasoning・tool_use / tool_output | run JSONL に含まれないユーザープロンプトやモデル名は補わない。DB は対象外 |
| OpenCode 2.2.5 export | `info.id` / `info.title`、`messages[*]` の user text、assistant content の text・reasoning・tool、tool state（completed/error/running/streaming）、`time.created`、元JSONのbyte範囲・行・subevent | 未知の message/content type は本文を表示せず件数と位置だけ残す。DB、`sessions` の自動探索、append監視、exportの完全性保証は対象外。全体読取りのため128 MiB上限がある |

OpenCode v2 exportのツールエラーは、出力本文と `state.error.message` の両方を検索できます。
未知のツール状態は `unknown` とし、結果待ちとは判定しません。未知のツール内容も本文を表示せず、件数と位置を残します。

128 MiBは入力ファイルの上限であり、プロセス全体のメモリ上限ではありません。
読取り時は元のバイト列に加えて要素の位置一覧を保持し、メタデータ確認やツール対応の走査でも全体を読み直します。
`info` は2 MiB、`info.id` は512バイトまでです。1要素から生成するイベントは最大256件で、超過は部分結果になります。
処理中のファイル変更は避けてください。保存済みファイルを読み切っても、元セッションの全履歴が含まれることは保証できません。

Claude Code 2.1.319〜2.1.341 の記録で次を観測し、合成データのテストで固定しています。

- 発言の出所は各 user 行の `origin.kind` で決めます。`human` は `human`、`auto-continuation` と
  `task-notification` は `framework`、それ以外や欠落は `unknown` です。ターン全体に付く
  `turnOrigin` / `promptSource` は使いません。`tool_result` の行には `origin` がありません。
- アシスタントの応答中に送った発言は、`queue-operation`（enqueue と remove）の後の
  `attachment.type: queued_command` に残ります。viewer はこれを `attachment.prompt` を本文とする
  user イベント1件として読み（文字列と text ブロックの配列の両方）、出所は `attachment.origin.kind` で決めます。
  legacy 抽出では `human` を `kind: user`、`framework` を `kind: injected` / `origin=framework` にします。
- 先頭の `mode` / `permission-mode` 行は `sessionId` を持ち `cwd` を持たないので、`sessions` は
  `cwd` を session id とは別に後ろの行から読みます。
- `mode`、`permission-mode`、`session-owner`、`atis-latch`、`api-request`、`api-request-route`、
  `api-request-blob`、`api-request-shape`、`data-flow-records`、`last-prompt`、`ai-title`、`agent-name`、
  `queue-operation`、`system`、`file-history-snapshot`、`file-history-delta`、`tools-used`、`derived-from`、
  `cost-state`、`queued_command` 以外の `attachment` は会話を含まない既知の type として、viewer の
  `counts.excluded_known_type` に数え、どの scope にも出しません。一覧に無い type は今までどおり `unknown` です。
- 画面の画像を読んだツールの結果は、画像を `source.data` と `toolUseResult.file.base64` に base64 で 2 回書くため、1 行が 1 MiB を超えることがあります。viewer はこの本体を読みながら外し、`media_type` などは残します（[ADR 0009](adr/0009-omit-base64-payloads.md)）。Codex の `image_url` の data URL も同じです。base64 以外の理由で上限を超える行は `--skip-uninspected` で後ろを読めます（[ADR 0008](adr/0008-explicit-uninspected-skip.md)）。

`isMeta` は legacy 抽出で `injected` / `origin=framework`、`isCompactSummary` は
`compacted` / `origin=compaction` として残します。viewer はこれらを hard scope から除外します。
抽出は閲覧と同じ除外規則を適用しないため、reasoning・内部指示・圧縮済み文が成果物に残り得ます。

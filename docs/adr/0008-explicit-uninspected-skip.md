# ADR 0008 — 未検査の記録の明示的な読み飛ばし

**日本語** | [English](0008-explicit-uninspected-skip.en.md)

- Status: **Accepted / Implemented locally**
- Date: 2026-12-10
- 関連: [ADR 0002](0002-cursor-and-resource-boundaries.md), [ADR 0007](0007-untrusted-log-evidence.md),
  [閲覧要件](../requirements/session_viewer_cli.md), `src/query/{runner,cursor}.rs`, `src/cli.rs`

## 1. 問題

`view` / `search` は、`--max-record-bytes`（既定 1 MiB）を超える行を解析せず、`uninspected` として
範囲だけを返し、その位置で走査をやめる（ADR 0002 §5）。この動作は、読んでいない記録を
処理済みと扱わないための契約で、テスト `a09_budgets_record_limit_and_retry` が固定している。

最近の Claude Code の記録では、画面の画像を読んだツールの結果が 1 行に base64 で 2 回入り、
1 MiB を超える行が数十行ある。既定の上限で検索すると、最初の大きな行で走査が止まり、
その後ろの会話をまったく検索できない。上限を上げれば読めるが、利用者は必要な値を事前に知らない。

## 2. 検討した選択肢

| 選択肢 | 評価 |
|---|---|
| A. 明示オプション `--skip-uninspected` で、超過行を記録したまま走査を続ける | 既定の契約を変えない。要件書の「明示的な skip を後から実装する場合は、skip 範囲を別記録にして完全性の主張から除く」に一致する。**採用** |
| B. 既定で走査を続ける | オプション不要だが、既定の契約（超過行の後ろを処理済みと扱わない）を変える破壊的変更になる |
| C. 既定の上限を上げる | 画像の数で必要な値が変わり、どの値でも止まり得る。1 行あたりのメモリ上限も上がる |
| D. 超過行のうち画像の base64 だけを読み飛ばして本文を読む | 上限を超えた行を部分的に解析する仕組みが必要で、「上限を超えた行は解析しない」という読取りの設計（N01）を変える。今回は見送る（後に [ADR 0009](0009-omit-base64-payloads.md) で、base64 の本体を読みながら外す形で実装） |

## 3. 決定

`view` と `search` に `--skip-uninspected` を追加する。既定は無効で、無効のときの動作は変わらない。

有効のとき:

- 超過行は今までどおり `counts.uninspected` に数え、その後ろも走査する。
- 応答は `status: partial`、rc1 のままにする。`append_cursor` は出さず、`exhausted` は `false`。
- `counts.uninspected.records` は読み飛ばした総数。`samples` は先頭 8 件で、それぞれに
  より大きな上限で同じ位置から読み直す `retry_cursor` が付く。
- 1 応答で読み飛ばせるのは 4,096 件まで。超えたらその位置で既定と同じく止まり、
  `counts.uninspected.skip_limit_reached: true` を返す。開始位置の記録が入力の大きさに比例して増えないようにするため。
  止まった行は 8 件の上限に関係なく `samples` に入るので、その `retry_cursor` から続きを読める。
  このモードの cursor は上限を超えた行から再開でき、その行をもう一度読み飛ばして数える
  （フラグなしの cursor は今までどおり、上限を上げないと `offset_out_of_range` になる）。
- page cursor はモード（`skip_uninspected`）と、その位置より前で読み飛ばした件数（`skipped_uninspected`）を持つ。
  続きのページはその件数を `counts.uninspected.skipped_before_cursor` に出し、`partial` のままにする。
  これにより、後のページだけを見て「全体を読んだ」と誤解しない。
- 再開時にフラグを省くとモードを引き継ぐ。フラグなしで作った cursor に `--skip-uninspected` を付けると
  `filter_mismatch` にする（途中から黙って読み飛ばしを始めない）。append cursor は読み飛ばしが
  無いときだけ出るので、モードだけを持ち、件数は 0 とする。
- 追加した 2 つのフィールドは `#[serde(default)]` で、旧 cursor はそのまま読める（`CURSOR_VERSION` は 1 のまま）。

## 4. 結果

- 既定の契約と既存の利用者は変わらない。Claude Code の記録では、`partial` の応答を見て
  `--skip-uninspected` を付ければ、画像の行の後ろまで検索できる。
- 読み飛ばした行の本文は検索の対象にならない。その行が必要なら `retry_cursor` か、より大きな
  `--max-record-bytes` で読み直す。
- `--with-pair` の対応付けは以前から未検査の行を数えて続行しており、変更しない。読み飛ばした範囲にある
  相手は `unknown_pair` になる。
- 検証: `d1_skip_uninspected_reads_rows_after_oversized_record`、
  `d1_skip_uninspected_page_cursor_keeps_partial_and_mode`、
  `t_skip_uninspected_reads_message_after_oversized_element`、`cursor_without_skip_fields_decodes`、
  `a09_budgets_record_limit_and_retry`。

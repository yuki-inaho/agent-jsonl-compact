# ADR 0009 — 読取り時に base64 のデータ本体を外す

**日本語** | [English](0009-omit-base64-payloads.en.md)

- Status: **Accepted / Implemented locally**
- Date: 2026-12-10
- 関連: [ADR 0002](0002-cursor-and-resource-boundaries.md), [ADR 0007](0007-untrusted-log-evidence.md),
  [ADR 0008](0008-explicit-uninspected-skip.md), `src/query/{strip,reader,export_v2,runner}.rs`

## 1. 問題

Claude Code は、ツールが読んだ画面の画像を、1 行の中に base64 で 2 回書く（ツール結果の画像ブロックの
`source.data` と、`toolUseResult.file.base64`）。手元の記録では 1 MiB を超える行が 83 行・107.5 MB あり、
base64 を除くと合計 0.09 MB だった。Codex も画像を `image_url` の data URL（`data:image/png;base64,...`）で書く。

これらの行は `--max-record-bytes`（既定 1 MiB）を超えて `uninspected` になり、既定の検索はそこで止まる。
ADR 0008 の `--skip-uninspected` で後ろは読めるが、読み飛ばした行のテキストは検索できない。一方で、画像は
閲覧でも旧抽出でも `[image]` としか出力されず、base64 の本体はどの出力にも使われていない。

## 2. 検討した選択肢

| 選択肢 | 評価 |
|---|---|
| A. 読みながら base64 の本体を外し、外した後の大きさに上限を適用する（常に有効） | 表示される本文は変わらず、画像を含む行も全文を検索できる。メモリの上限も保てる。**採用** |
| B. 明示オプションで外す | 既定では止まったままになり、利用者が引数を知る必要がある。外して失う出力が無いので、切り替える理由が無い |
| C. 既定の上限を上げる | 画像の数で必要な値が変わり、1 行あたりのメモリも増える |
| D. 長い文字列をキーに関係なくすべて外す | 長いテキスト（ツールの出力など）まで失う |

## 3. 決定

JSONL の各行（`SourceReader`）と OpenCode v2 export の各要素を、読みながら `Base64Stripper` に通す。

- **外す値:** JSON の文字列の値で、base64 部分が 4 KiB 以上のもの。
  1. キーが `data` または `base64` で、値が base64 の文字（`A-Z a-z 0-9 + / = - _` と `\/` `\n` `\r`）だけのもの。
  2. `data:<type>;base64,` で始まる data URL（キーは問わない）。`data:<type>;base64,` の部分は残す。
- **置き換え:** 本体を `[base64 omitted: N bytes]`（N は元の JSON 上の byte 数）にする。キーと隣の値
  （`media_type`、`dimensions`、`originalSize` など）は残す。
- **上限:** `--max-record-bytes` は外した後に保持する byte 数に適用する。外す値は 4 KiB を超えた時点で保持をやめるので、
  行全体をメモリに入れない。
- **位置:** `source.byte_start` / `byte_end`、`event_id`、cursor、anchor、`scan.read_bytes` は元のファイルを指す。
- **誤判定:** 外し始めた後で base64 でない文字が出た値は、テキストを失わないよう、元の行が上限以内なら
  外さずに読み直す。上限を超えていれば今までどおり `uninspected` にする。
- **集計:** 外した値の数と byte 数を `counts.base64_omitted: {"values", "bytes"}` に出す。
- オブジェクトと配列の入れ子は 256 段まで追う。それより深い部分は外さない。

## 4. 結果

- 画像を含む Claude Code / Codex の行が `uninspected` にならず、既定の設定で全文を検索できる。手元の約 244 MB の記録では、
  既定の検索が `status: ok`・`uninspected` 0 になり、487 個・約 200 MB を外した。所要時間は約 1.0〜1.2 秒で、
  `main` で 83 行を読み飛ばした場合（0.65〜0.72 秒）の約 1.6 倍だった。
- 画像の出力は今までどおり `[image]` で、表示される本文は変わらない。base64 の本体が必要なら、
  `source.byte_*` で元のファイルを読む。
- `--skip-uninspected`（ADR 0008）は、base64 以外の理由で上限を超える行のために残す。
- 旧抽出（`-o`）は変えない。画像は既に `[image]` として出力している。
- 検証: `src/query/strip.rs` の単体テスト、`base64_claude_screenshot_line_is_read_without_payload`、
  `base64_codex_image_url_is_omitted`、`base64_lookalike_text_is_reread_and_kept_whole`、
  `base64_omitted_lines_keep_cursor_and_event_lookup`、`base64_export_data_url_part_is_omitted_not_uninspected`。

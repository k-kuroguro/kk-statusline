# テストと性能計測

テストの種類、実行方法、snapshot の更新方法、新しいテストの足し方をまとめます。

## 1. 実行方法

開発に使うタスクは `mise.toml` に定義されています。

| コマンド | 中身 | 用途 |
|---|---|---|
| `mise run test` | `cargo fmt --check` → `cargo clippy --all-targets -- -D warnings` → `cargo test` | 普段の確認 |
| `mise run bench` | `scripts/bench.sh` | 描画時間が目標を超えていないか確かめる |
| `cargo test` | 単体テストと結合テストを実行 | 個別に試す |
| `UPDATE_SNAPSHOTS=1 cargo test` | snapshot を現在の出力で書き換える | 表示を意図的に変えたとき |
| `scripts/baseline.sh` | 移行元の ccstatusline の出力を `tests/baseline/` に保存する | 移行元との比較用の基準を取り直すとき |

`clippy` は警告をエラーとして扱います (`-D warnings`)。警告が残るとテストは通りません。

## 2. テストの種類

テストは 3 種類あります。

| 種類 | 場所 | 何を確かめるか |
|---|---|---|
| 単体テスト | `src/` の各ファイル末尾の `#[cfg(test)] mod tests` | 関数単位の動き |
| 結合テスト (snapshot) | `tests/snapshot.rs` の `snapshot!` 行 | バイナリを実行した出力が期待どおりか |
| 結合テスト (振る舞い) | `tests/snapshot.rs` のその他の関数 | 特定の状況で正しく動くか |
| 性能計測 | `scripts/bench.sh` | 描画時間の中央値 |

### 2.1 単体テスト

| ファイル | 件数 | 主な内容 |
|---|---|---|
| `src/git.rs` | 2 | porcelain v2 の解析、`--shortstat` の解析 |
| `src/text.rs` | 3 | ANSI と OSC 8 を除いた幅、列数での切り詰め、数値と時間の書式 |
| `src/transcript.rs` | 13 | トークンの重複除去、追記分の読み足し、TTL の読み取り、書き換えの検出、部分的な行の扱い、タイムスタンプの変換など |

`src/transcript.rs` のテストは、差分で読んだ結果と、先頭から全部読んだ結果が同じになることを確かめるものが多くあります。キャッシュの「続きから読む」処理は間違えやすいので、このように比べています。

`src/config.rs`、`src/items.rs`、`src/layout.rs` には単体テストがありません。
- 設定は `Config::default()` が毎回既定値を読むので、既定値の誤りは他のテストが失敗して見つかります。
- 項目と行の組み立ては、結合テストの snapshot で確かめます。

### 2.2 結合テスト (snapshot)

`tests/snapshot.rs` の `snapshot!` マクロが、シナリオごとに 1 つのテストを作ります。

```rust
snapshot!(full, "full", "dirty", 160);
// 名前, fixture の JSON, git のシナリオ, 幅
```

現在は 15 件あります。内容は次のとおりです。

| テスト名 | fixture | シナリオ | 幅 | 確かめること |
|---|---|---|---|---|
| `full` | full | dirty | 160 | 全項目が出る |
| `first_response` | first | dirty | 160 | 初回応答前 (context が `??`) |
| `after_compact` | compact | dirty | 160 | compact 直後 |
| `no_rate_limits` | no_limits | dirty | 160 | rate limit がない |
| `outside_git` | full | nongit | 160 | git の外 |
| `linked_worktree` | full | worktree | 160 | linked worktree の印 |
| `detached` | full | detached | 160 | detached HEAD の表示 |
| `rebasing` | full | rebase | 160 | rebase 中 |
| `merging` | full | merge | 160 | merge 中 |
| `unborn` | full | unborn | 160 | コミットがない repo |
| `conflict` | full | conflict | 160 | conflict のある状態 |
| `wide_characters` | full | wide | 160 | 全角、絵文字を含むブランチ名 |
| `columns_120` | full | wide | 120 | 幅 120 |
| `columns_80` | full | dirty | 80 | 幅 80 |
| `columns_50` | full | dirty | 50 | 幅 50 (最も狭い) |

snapshot テストの流れは次のとおりです。

1. 一時ディレクトリを作り、`scripts/scenario.sh <シナリオ>` で git の状態を作る。
2. `tests/fixtures/<fixture>.json` を読み、`__CWD__` と `__TRANSCRIPT__` を実際の値に置き換える。
3. 環境変数を固定して、バイナリを実行する。
   - `COLUMNS` は指定の幅
   - `KK_STATUSLINE_NOW=1796342400` で現在時刻を固定
   - `XDG_CACHE_HOME` と `XDG_CONFIG_HOME` を一時ディレクトリに向ける (実際のキャッシュに触れない)
   - `GIT_CONFIG_GLOBAL` と `GIT_CONFIG_SYSTEM` を `/dev/null` にする (利用者の git 設定の影響を受けない)
   - PATH の先頭に `tests/fixtures` を置く (偽の `gh` が使われる)
4. バックグラウンドの更新が終わるまで待つ (`settle`)。`.lock` がすべて消えるまで確かめる。
5. もう一度実行し、その出力を `tests/snapshots/<名前>.txt` と比べる。
   - 比較の前に、ANSI のエスケープと OSC 8 を除き、NBSP を空白に戻す (`plain`)。

キャッシュを作ってから描画させるため、テストは 2 回実行します (`warm`)。1 回目でキャッシュを作り、2 回目の出力を見ます。

### 2.3 振る舞いのテスト

| テスト | 確かめること |
|---|---|
| `no_line_exceeds_the_available_width` | 幅 10 〜 199 のすべてで、どの行も `列数 - 4` 以内に収まる |
| `cold_cache_omits_slow_items_without_failing` | キャッシュがなく `wait_ms = 0` のとき、git の項目を出さず、PR 番号は出る。トークンは `in 0 out 0` |
| `cold_cache_waits_for_git` | キャッシュがなくても、既定の待ち時間の中で git を取れる |
| `broken_input_and_config_still_print_something` | 壊れた設定や JSON (空、不正な文字列、配列、型の違い) でも、何かを出力して exit 0 |
| `custom_commands_run_in_the_background_and_time_out` | 任意コマンドは裏で動き、時間切れのものは出力しない。他のコマンドの出力は出る |
| `breakpoints_move_and_hide_items` | 幅によって項目が隠れたり、別の行に移ったりする |
| `unknown_context_shows_question_marks` | 量が分からない context は `??` を出し、`0%` にしない |
| `expired_usage_window_keeps_columns_aligned` | リセットを過ぎた使用量は、残り時間の場所を空白で埋め、他の行と桁がそろう |

## 3. fixture と scenario

### fixture (`tests/fixtures/`)

| ファイル | 内容 |
|---|---|
| `full.json` | 全部入りの stdin。context、rate limit、prompt cache、PR などを含む |
| `first.json` | 初回応答前の状態 (context の使用量がない) |
| `compact.json` | compact 直後の状態 |
| `no_limits.json` | rate limit が null の状態 |
| `transcript.jsonl` | 累計トークンと応答時刻を求めるための会話記録 |
| `gh` | 本物の `gh` の代わりの偽物。`--jq` 付きならタイトルだけ、なければ JSON を返す |

時刻は `1796342400` (`KK_STATUSLINE_NOW`) を基準にしています。fixture の期限や時刻はこの値を基準に作られていて、`baseline.sh` も同じ基準で時刻をずらしてから実行します。

### scenario (`scripts/scenario.sh`)

`scenario.sh <名前> <空のディレクトリ>` は、次の git の状態を作ります。

| 名前 | 状態 |
|---|---|
| `nongit` | git のディレクトリではない |
| `dirty` | 追跡ファイルの変更、staged、untracked、stash があり、差分の行数もある |
| `worktree` | linked worktree の中 |
| `detached` | detached HEAD |
| `rebase` | rebase が途中で止まっている |
| `merge` | merge の途中 (コミットしていない) |
| `unborn` | コミットがない repo |
| `conflict` | merge の conflict が残っている |
| `wide` | 全角と絵文字を含む長いブランチ名 |

## 4. snapshot の更新

表示を意図的に変えたら、snapshot も変わります。次の手順で更新します。

```sh
UPDATE_SNAPSHOTS=1 cargo test   # snapshot を書き換える
git diff tests/snapshots        # 変更が意図どおりか必ず確かめる
```

書き換えてしまうと失敗が見えなくなるので、差分は必ず読んでください。

## 5. 新しいテストを足すとき

- 表示の一部を確かめたいとき: `tests/snapshot.rs` に `snapshot!(名前, "fixture", "シナリオ", 幅);` を足し、`UPDATE_SNAPSHOTS=1 cargo test` で snapshot を作る。差分を確かめる。
- 特定の状況の振る舞いを確かめたいとき: 振る舞いのテストとして関数を足す。`Case::new` で一時ディレクトリを作り、`case.config(...)` や `case.input` を書き換えてから `case.run()` する。
- 関数の細かい動きを確かめたいとき: その `src/` のファイル末尾の `mod tests` に `#[test]` を足す。一時ファイルを使うテストは、`transcript.rs` のようにプロセス ID を含む名前にして、テストの最後に消す (並列に走るテストと衝突しないため)。
- 新しいシナリオが必要なとき: `scripts/scenario.sh` の `case` に分岐を足す。

## 6. 性能計測 (`scripts/bench.sh`)

`mise run bench` は、描画時間の中央値を計ります。`hyperfine` を使います。

| 測り方 | 回数 | 目標 (README と要件の値) | 失敗の基準 |
|---|---|---|---|
| キャッシュあり (warm) | 3 回の準備運転のあと 50 回 | 10 ms | 中央値が 30 ms (3 倍) を超えたら失敗 |
| キャッシュなし (cold) | 30 回。毎回キャッシュを消してから | 50 ms | 中央値が 150 ms (3 倍) を超えたら失敗 |

- 幅は 160、入力は `full.json`、シナリオは `dirty` です。
- 目標の 3 倍を基準にするのは、CI の共有ランナーのばらつきを吸収するためです。
- 目標 (10 ms、50 ms) は要件で決めた暫定の値です。自作版はまだ正式に計測していません。

## 7. CI とリリース

### CI (`.github/workflows/ci.yml`)

`main` への push と、すべての pull request で次を実行します。

1. `mise run test` (fmt、clippy、cargo test)
2. `mise run bench` (性能の基準)

### リリース (`.github/workflows/release.yml`)

`v*` のタグを push すると次が動きます。

1. `mise run test`
2. `x86_64-unknown-linux-musl` 向けに `cargo build --release --locked`
3. `kk-statusline-<タグ>-x86_64-unknown-linux-musl.tar.gz` を作る
4. `gh release create` で GitHub Releases に載せる (`--generate-notes` で変更履歴を自動生成)

利用者は `mise use -g github:k-kuroguro/kk-statusline` で入れます。

## 8. 移行元との比較 (`tests/baseline/`)

`tests/baseline/` には、移行元の ccstatusline (TypeScript、deno で動く) の出力を保存してあります。`scripts/baseline.sh` が、同じ fixture とシナリオで作り直します。

テストは、これらのファイルを自動では比べません。移行で表示が変わっていないかを、目で確かめるための基準です。

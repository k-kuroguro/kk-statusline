# kk-statusline: 自作 Claude Code status line (Rust) 要件定義 — ドラフト v0.1

調査日: 2026-12-04

## 1. 既存ツールの特徴

| ツール | 言語 | いいところ | 弱いところ |
|---|---|---|---|
| [ccstatusline](https://github.com/sirmalloc/ccstatusline) (現用 fork の本家) | TS | widget が非常に多い。複数行、flex separator、widget の merge、非表示時の区切り自動除去。git 出力を TTL と `.git/HEAD`・`index` の mtime でキャッシュ。OSC8 リンク。TUI | 起動が重い (`bunx @latest` で約 430ms)。使用量の取得に OAuth トークンで API を呼ぶ経路がある。機能が広く変化が速い |
| [CCometixLine](https://github.com/Haleclipse/CCometixLine) | Rust | 単一バイナリ。行ごとの left/right グループ、狭いと折り返し。`[ … ]` で空フィールドを省略するテンプレート。pace bar (枠の経過時間に対する消費)。git は描画経路外で実行。モデル registry | 一部の値は companion mod が必要。標準の見た目は Nerd Font 前提 |
| [claude-powerline](https://github.com/Owloops/claude-powerline) | TS | pace 表示、cache TTL タイマー、閾値で色変化、コスト予算表示、`NO_COLOR` 対応、CI でベンチ | Node が必要。block/weekly は Pro/Max のデータがないと出ない |
| [claude-hud](https://github.com/jarrodwatts/claude-hud) | TS | 実行中の tool / subagent / todo の表示。任意コマンド実行を明示的な opt-in にする安全設計 | テーマの自由度が低い。Node 22+ |
| [claude-code-statusline](https://github.com/sotayamashita/claude-code-statusline) | Rust | Starship 風の `format` と TOML。core と cli の分離。50ms のベンチ閾値 | アーカイブ済み。module は 4 つ |
| [starship-claude](https://github.com/martinemde/starship-claude) | Bash | Starship の資産を流用。context を「劣化し始める帯」で色分け (40% / 60%) | Starship 依存。コストや使用量はない |
| [ccusage statusline](https://ccusage.com/guide/statusline) | TS | session / 今日 / 5h block のコスト、burn rate | レイアウト固定 |
| [rz1989s](https://github.com/rz1989s/claude-code-statusline) | Bash | 最大 9 行、行ごとの component 配列、MCP 状態、操作別 TTL キャッシュ | 設定が約 227 項目と肥大。依存が多い |

## 2. 前提: 公式の仕様 ([docs](https://code.claude.com/docs/en/statusline))

- stdin の JSON だけで次が取れる: model、effort、context_window、cost、`rate_limits` (5h / 7d / spend)、`prompt_cache` (TTL、失効時刻、hit_ratio、miss と原因)、`pr` (番号、URL、review_state)、worktree、`workspace.repo`
- 欠落や `null` になるフィールドが多い (初回応答前、`/compact` 直後、非サブスクなど)
- `COLUMNS` / `LINES` が環境変数で渡る。Claude Code が左右に余白を足すので、`…` で切られないよう出力は `COLUMNS - 4` 列以内にする (settings の `padding` を使うならさらに `2 × padding` 引く)
- 更新は 300ms debounce。実行中に次の更新が来ると**キャンセル**される。exit 0 以外は空表示
- `refreshInterval` (1 秒以上) を設定しないと、カウントダウンはイベント時しか進まない

→ 使用量 API、認証情報、料金表は不要。transcript の解析が必要なのは in / out のセッション累計だけ。

## 3. 要件

### 3.1 方針
- 自分専用。Linux (WSL2) を主対象にする
- 速く、依存が少なく、壊れても何かは表示する
- 非目標: TUI 設定画面、テーマ集、他エージェント対応、Windows ネイティブ、使用量 API の呼び出し、コストの自前計算、プラグイン機構

### 3.2 表示 (現在の ccstatusline の機能を移し、追加機能を足す)

| 行 | 左 | 右 | 取得元 |
|---|---|---|---|
| 1 | model, effort \| git (branch と件数、+追加 -削除)、worktree の印 | PR 番号・タイトル | stdin、git、タイトルのみ `gh` (worktree の印は git) |
| 2 | context bar \| in / out | 5h bar と % ↺残り時間 | stdin (in / out の累計は transcript) |
| 3 | cache の hit 率、read / write、last miss、TTL タイマー | 7d bar と % ↺残り時間 | stdin |

- F1: % と残り時間は固定幅にして、行をまたいで縦に揃える (現 fork の `padPercent` / `padDays`)。期限を過ぎた使用量の枠は bar と % を残し、残り時間の場所を空白で埋める
- F2: 長くなりうる項目 (branch、PR タイトル、任意コマンドの出力など) は項目ごとに最大文字数を設定できる。超えたら省略記号で切る。幅ごとに値を変えられる (PR タイトルの現在値は 50)
- F3: 値がない項目は、ラベルと区切りごと消す
- F4: cache タイマーは hot / fresh / draining / urgent / cold の記号で表す (現行どおり)。`prompt_cache` がない間 (resume 直後など) は transcript の最後の応答の時刻と、直近の書き込みの TTL から推定する
- F5: branch と PR は OSC8 リンクにする
- F6: last miss は経過時間と原因を表示する (現行どおり)
- F7: in / out は transcript (`transcript_path`) を message ID で重複除去して累計する。同じ ID の行は合算せず 1 件だけ採用する (同じ usage が重複して記録されるため)。前回読んだ位置から追記分だけ読む。位置は `session_id` 単位で保存し、ファイルが前回より小さければ先頭から読み直す。読めなければ stdin の直近値を出す。描画中は追記分だけ読み、位置がまだない初回だけ裏の更新で全体を読む (全体を読み終わるまで in / out は 0 を出す)。context の量が分からない間 (初回応答前、compact 直後) は `??` を出す

追加機能:
- A1: context と使用量は閾値で色を変える
- A2: git は zsh プロンプトと同じ要素を表示する (書式は status line 側で決める): branch、behind、ahead、unmerged、staged、unstaged、untracked、stash の件数。0 件は出さない。今の行数表示 (+追加 -削除) も残す。`git status --porcelain=v2 --branch`、stash 数、`git diff --shortstat HEAD` から作る。行数は HEAD との差分 (staged と unstaged をまとめたもの。untracked は含まない) とし、コミットがない repo では空の tree と比べる。detached HEAD のときは branch 欄に、zsh プロンプトと同じくシアンの `:` + 短縮 SHA (例 `:e053533`) を出す
- A3: linked worktree にいることだけが分かる表示を出す (名前は出さない)。`git rev-parse --git-dir` と `--git-common-dir` が異なることで判定する (stdin の `worktree` は Claude が作った worktree にしか入らず、`wt` で作ったものを拾えないため)

### 3.3 レイアウトと設定
- L1: 行ごとに left / right を持つ。right は右寄せ。幅は `COLUMNS` から取り (なければ 80 とみなす)、§2 の 4 列 (と `padding`) を引いた幅を使える幅とする
- L2: レスポンシブにする。Bootstrap 風に名前付きブレークポイントを定義し、項目ごとに表示の有無、表示形式、最大幅、置く行を幅で切り替える (狭い方から引き継ぐ。グリッドは持たない)。それでもはみ出すときは、バーを最小長まで縮める → PR タイトルを切り詰める → 優先度の低い項目から消す、の順で削る。項目の優先度は設定で指定する (C1)
- L2a: バー (context、5h、7d) は最小と最大の長さを指定でき、余った幅に応じて伸び縮みする。値は幅ごとに変えられる。最小でも入らないときの扱いは L2 に従う
- L3: 表示幅は Unicode と Nerd Font を考慮して数え、ANSI と OSC8 は幅に含めない
- C1: `~/.config/kk-statusline/config.toml` で並び、色、閾値、記号、項目の優先度を指定する。dotfiles で管理する
- C1a: 色は名前と値を一か所で定義し (例 `[colors]` に `accent = "#00ffff"`)、各項目はその名前で指定する
- C2: 設定がなければ組み込みの既定値で動く。壊れていれば既定値で描画し、stderr に理由を出す

### 3.4 非機能
- N1: 描画はキャッシュありで 10ms 以下、なしでも 50ms 以下 (git を待つ初回は除く。N2) (暫定の目標。自作版は未計測)。参考: 現行の status line コマンドは中央値 269ms、このリポジトリ (112 ファイル) の `git status` は 5.3ms、`git diff --shortstat HEAD` は 2.9ms (2026-12-04、WSL2 で計測)
- N1a: CI で実行時間を測り、`hyperfine` の中央値が N1 の 3 倍 (キャッシュあり 30ms / なし 150ms) を超えたら失敗させる (共有ランナーの揺れを吸収するため)
- N2: git、`gh`、任意コマンドは描画と切り離し、別プロセスで更新する。描画はキャッシュを読むだけ (初回でキャッシュがなければその項目は出さない。git だけは例外で、キャッシュがなければ描画中に実行し、上限 (既定 800ms) を超えたら出さずに裏の更新に回す。描画中も入力は止まらないことを確認済み)。結果は次の描画で反映されるので `refreshInterval` を設定する
- N3: git は `--no-optional-locks` で呼ぶ。キャッシュは worktree 単位 (キーは `git rev-parse --show-toplevel`) で、TTL (既定 5 秒、設定で変えられる) と `HEAD` / `index` の mtime で更新を判断する。mtime を見るパスは `git rev-parse --git-dir` で取る (linked worktree では `.git` がファイルで、`HEAD` と `index` は `.git/worktrees/<name>/` にあるため)。古い値は表示しつつ裏で更新する。ファイルを編集しただけでは `index` の mtime は変わらないので、unstaged の件数と行数が最大 TTL 分遅れることは許容する
- N3a: PR タイトルのキャッシュは PR 番号をキーにし、番号が変わったときと長めの TTL (例 10 分) で取り直す
- N4: キャッシュは `${XDG_CACHE_HOME:-~/.cache}/kk-statusline/` に atomic write する (同じディレクトリの一時ファイルに書いて rename。途中キャンセルに備える)
- N5: 未知のフィールドは無視し、欠落はすべて `Option` で扱う。panic しない。万一 panic やエラーがあっても exit 0 で何かを出す (`main` で `catch_unwind` し、`panic = "abort"` にはしない)
- N6: 任意コマンドの項目を持てる。TOML に書いたコマンドを裏で実行し、出力の 1 行目を表示する。stdin の JSON を渡し、TTL とタイムアウトを指定できる。タイムアウトしたらプロセスグループごと kill する。リポジトリ内の設定ファイルは読まない (意図しないコマンド実行を防ぐ)
- N7: 単一バイナリ。裏の更新も同じバイナリのサブコマンド (例 `kk-statusline refresh`) で動かす。非同期ランタイムは使わない。crate は `serde`、`serde_json`、`toml`、`unicode-width` 程度
- N8: 裏の更新はロックで多重起動を防ぎ、失敗したら間隔を空けて再試行する。残ったロックは期限で解除する。描画がキャンセルされても更新は続くよう、`setsid` で新しいセッションに切り離して起動する

### 3.5 テストと配布
- 実際の stdin JSON を fixture にして、出力を snapshot テストする (全項目あり、初回応答前、compact 直後、`rate_limits` が null、git 外、linked worktree、detached HEAD、rebase / merge の途中、unborn repo、conflict あり、全角・絵文字を含む branch 名や PR タイトル、狭い幅)
- 移行前に、現行 ccstatusline の出力を各 fixture で保存し、比較の基準にする
- 別リポジトリで開発し、GitHub Releases で配布して mise の `github:` で導入する (現 fork と同じ流れ)

### 3.6 開発の進め方
小さい機能から作る。段階の案:
1. stdin だけの表示 (model、effort、context、5h / 7d) と左右寄せ
2. TOML 設定とレスポンシブ
3. cache、last miss、閾値の色
4. 裏で更新する仕組み (ロック、再試行間隔)、git、worktree の印
5. PR タイトル (`gh`)、任意コマンド、in / out の累計 (transcript)

## 4. 受け入れ条件 (全段階の完了時)
1. 現在の 3 行と同じ情報が出る (3.5 で保存した現行出力と比べる)
2. 追加機能 A1–A3、レスポンシブ (L2 / L2a)、任意コマンド (N6) が動く
3. N1 を満たす
4. 3.5 の fixture すべてで exit 0
5. `deno` と `jq` なしで動く
6. `config/claude/settings.json` の `statusLine` を差し替え、`refreshInterval` を設定している

## 5. 決定事項と未決事項

決定:
- PR タイトルは表示する。`gh` を裏で実行してキャッシュする
- 並びや色は TOML の設定ファイルで指定する
- cache が冷えたときの再書き込み量は入れない
- レスポンシブは Bootstrap 風の設定 (グリッドなし)
- 小さい機能から作る
- git の情報は git コマンドで取る (ライブラリは使わない)
- worktree は中にいることだけを示す
- `NO_COLOR` には対応しない
- git の裏実行、任意コマンドの裏実行、ロックと再試行間隔を入れる
- 開発体験の追加機能は CI の性能チェックだけ (省略記法とプレビュー用コマンドは入れない)
- 基本は現在の ccstatusline の設定を Rust に移し、他ツールの機能を追加する
- 集計範囲は現行どおり (in / out はセッション累計、cache は直近の応答分)
- ツール名は `kk-statusline`

未決: なし

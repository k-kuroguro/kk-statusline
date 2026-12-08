# kk-statusline

自分用の Claude Code status line。Rust の単一バイナリで、Linux (WSL2) 向け。

- stdin の JSON、git、`gh`、transcript から情報を集める。使用量 API や認証情報は使わない
- 遅い処理は描画から切り離し、裏で更新してキャッシュする
- 端末の幅に合わせて、bar の長さや表示する項目を変える

表示例:

```
Opus 5.5 high | ⎇ main +1*1?1$1 (+3)                       PR #1234 feat: …
ctx ━━━━━━━───────── 84k/200k (42%) | in 4.0k out 1.2k     5h ━━━━──────────── 23.5% ↺   2h30m
cache hr 93.9% r 77.0k (91.7%) w 5.0k (6.0%) ● 59m 30s     7d ━━━━━━━━━━━━━━━─ 91.2% ↺      5d
```

## 必要なもの

- `git`
- PR タイトルを出す場合は、ログイン済みの `gh`
- Nerd Font (worktree、HOT、COLD の記号。`[symbols]` で差し替えられる)

## 導入

GitHub Releases で `x86_64-unknown-linux-musl` のバイナリを配る (タグ `v*` を push すると作られる)。mise で入れる場合:

```sh
mise use -g github:k-kuroguro/kk-statusline
```

ソースからビルドする場合は `cargo build --release` (`target/release/kk-statusline`)。

`~/.claude/settings.json` (または `$CLAUDE_CONFIG_DIR/settings.json`):

```json
{
  "statusLine": {
    "type": "command",
    "command": "\"$(mise where github:k-kuroguro/kk-statusline)/kk-statusline\"",
    "padding": 0,
    "refreshInterval": 1
  }
}
```

- `refreshInterval`: 裏で更新した値は次の描画で出る。指定しないと次のイベントまで反映されず、カウントダウンも進まない
- `padding`: 0 以外にする場合は、設定ファイルの `padding` も同じ値にする

引数なしで実行すると stdin の JSON を読んで描画する。ほかに `--version` がある (`refresh` は内部用)。入力や設定が壊れていても exit 0 で何かを出力する。

## 表示する項目

| 項目名 | 内容 |
|---|---|
| `model` | モデル名。末尾の `(...)` は省く |
| `effort` | effort level |
| `branch` | ブランチ名。detached HEAD は `:<sha>`。リポジトリ情報があればリンクになる |
| `git_status` | `↓` behind、`↑` ahead、`!` conflict、`+` staged、`*` unstaged、`?` untracked、`$` stash の件数。0 は出さない |
| `git_lines` | HEAD との差分の追加 / 削除行数 `(+8-4)` |
| `worktree` | linked worktree の中にいるときの記号 |
| `pr` | `PR #番号` (リンク) とタイトル。`format = "short"` はタイトルを省く |
| `context` | context の使用量の bar。`short` はトークン数を省いて % だけ |
| `tokens_in` / `tokens_out` | transcript から数えたセッション累計。同じ message ID は 1 回だけ数える |
| `usage_5h` / `usage_7d` | rate limit の bar、%、リセットまでの時間。`short` は時間を省く |
| `cache_hit` | 直近の応答の read / (read + write) |
| `cache_read` / `cache_write` | 直近の応答のトークン数。`short` でなければ入力全体に占める割合も出す |
| `cache_miss` | 最後の cache miss からの経過時間と原因。`short` は原因を省く |
| `cache_timer` | prompt cache の残り時間 |
| `cmd.<name>` | 任意コマンドの出力 |

`prompt_cache` が stdin にない間 (resume 直後など) は、transcript から残り時間を推定する。

値がない項目は、ラベルと区切りごと消える。次の場合は例外。

| 状態 | 表示 |
|---|---|
| context の量が分からない (初回応答前、compact 直後) | `??/200k` (`short` は `??`) |
| transcript をまだ数えていない | `in 0 out 0`。裏の読み込みが終わると累計になる |
| 使用量の枠がリセット時刻を過ぎた | bar と % は古い値のまま、残り時間は空白 |

`cache_timer` の記号は、残り時間の割合で変わる。

| 記号 | 状態 |
|---|---|
| `●` | 50% より多い |
| `◑` | 20% より多い |
| `◔` | 20% 以下 |
| `󰜗 COLD` | 期限切れ |
| `󰈸 HOT` | 応答中 (stdin に `prompt_cache` がない場合など) |

## 設定

`~/.config/kk-statusline/config.toml` (`$XDG_CONFIG_HOME` があればその下)。書いた値だけが [組み込みの既定値](src/default.toml) に重なる。テーブルはキー単位で重なり、配列は置き換わる。壊れていれば既定値で描画し、理由を stderr に出す。リポジトリ内の設定ファイルは読まない。

### 全体

| キー | 既定値 | 内容 |
|---|---|---|
| `padding` | `0` | `settings.json` の `statusLine.padding` と同じ値 |
| `nerd_font_width` | `1` | Nerd Font の 1 文字が占める列数。右側がずれる場合は `2` |
| `[git] ttl` | `5` | キャッシュを新しいとみなす秒数。`HEAD` か `index` が変わったときも更新する |
| `[git] retry` | `30` | 失敗後に再試行するまでの秒数 |
| `[git] wait_ms` | `800` | キャッシュがないとき描画中に git を待つ上限 (ミリ秒)。`0` なら待たない |
| `[pr] ttl` | `600` | PR タイトルを取り直すまでの秒数 |
| `[pr] retry` | `60` | 失敗後に再試行するまでの秒数 |

git が `wait_ms` を超えた場合は、出さずに裏の更新に回す。`wait_ms` を `refreshInterval` より長くすると、描画が次の更新でキャンセルされることがある。

### 配置 `[[lines]]`

1 つの `[[lines]]` が 1 行で、`left` と `right` にグループの配列を書く。グループの間には区切り (`symbols.separator`) が入る。ラベルを付けるグループはテーブルで書く。`lines` は配列なので、書くと既定の配置全体が置き換わる。

```toml
[[lines]]
left = [["model", "effort"], ["branch", "git_status"]]
right = [["pr"]]

[[lines]]
left = [{ label = "cache", items = ["cache_hit", "cache_timer"] }]
right = [["usage_5h"]]
```

### 項目 `[items.<name>]`

| キー | 内容 |
|---|---|
| `show` | `false` で隠す |
| `format` | `"short"` / `"full"` |
| `color` | `[colors]` の名前、ANSI 色名、`#rrggbb` |
| `label` | 値の前に付ける文字 |
| `bold` | 太字 |
| `priority` | 幅が足りないとき、小さいものから消す |
| `max_width` | 超えたら省略記号で切る列数 (`branch`、`pr` のタイトル、文字の項目) |
| `min_width` | PR タイトルを切り詰める下限 (既定 10) |
| `bar_min` / `bar_max` | bar の長さの範囲 |
| `warn` / `crit` | 色を変える % の閾値 (`context`、`usage_*`) |
| `line` / `side` | 置き場所の上書き。行番号 (1 始まり) と `"left"` / `"right"` |

`"cmd.<name>"` のようにドットを含む名前は引用符で囲む。

### 幅ごとの上書き

`[breakpoints]` は端末の幅 (`COLUMNS`) の下限。既定は `sm = 70`、`md = 100`、`lg = 140`。`at.<breakpoint>.<キー>` はその幅以上で有効になり、狭い方から順に重なる。基本の値が一番狭い画面向けになる。

```toml
[items.effort]
at.md.show = false       # 100 列以上では隠す

[items.pr]
max_width = 30
at.lg.max_width = 60     # 140 列以上
```

描画に使える幅は `COLUMNS - 4 - 2 × padding`。はみ出す行は、次の順で削る。

1. bar を最小の長さにする
2. PR タイトルを切り詰める
3. `priority` の小さい項目から消す

右側の bar は、行をまたいで同じ長さに揃える。

### 色と記号

```toml
[colors]
accent = "#00ffff"   # "#rrggbb"、0-255 の番号、ANSI 色名 (bright_ 付きも可)

[items.model]
color = "accent"

[symbols]
branch = "git:"
```

名前の一覧は [既定値](src/default.toml) を参照。`NO_COLOR` には対応しない。

### 任意コマンド

```toml
[commands.clock]
command = "date +%H:%M"   # sh -c で実行する
ttl = 30                  # 取り直すまでの秒数 (既定 60)
timeout = 5               # 秒 (既定 5)
retry = 30                # 失敗後に再試行するまでの秒数 (既定 30)

[items."cmd.clock"]
priority = 10
max_width = 20

[[lines]]
left = [["cmd.clock"]]
```

上の `[[lines]]` は例で、これだけを書くと 1 行の表示になる。

- 現在のディレクトリで実行し、stdin に Claude Code の JSON を渡す
- 出力の 1 行目を使う。色などのエスケープは除く
- 裏で実行するので、初回の描画には出ない
- 時間切れはプロセスグループごと止める

## 更新とキャッシュ

| 対象 | 取り方 |
|---|---|
| git | キャッシュを表示し、古ければ裏で更新する。キャッシュがないときだけ描画中に実行する |
| PR タイトル、任意コマンド | 裏で実行する。初回の描画には出ない |
| tokens | 描画中は追記分だけ読む。初回の全体読み込みは裏で行う |
| それ以外 | stdin の JSON を毎回使う |

裏の更新は同じバイナリを別セッションで起動するので、描画がキャンセルされても続く。ロックで多重起動を防ぎ、残ったロックは期限で解除する。

キャッシュは `${XDG_CACHE_HOME:-~/.cache}/kk-statusline/` に置く。消しても次の描画で作り直す。

## 困ったとき

端末で直接実行すると、設定や入力の誤りが stderr に出る。

```sh
echo '{"model":{"display_name":"test"},"cwd":"'"$PWD"'"}' | COLUMNS=120 kk-statusline
```

- git が出ない: `[git] wait_ms` を超えている可能性がある。次の描画で出るか確認する
- 更新が反映されない: `refreshInterval` を確認する
- PR タイトルが出ない: `gh pr view <URL>` が成功するか確認する

## 開発

```sh
mise run test                   # fmt, clippy, test
mise run bench                  # 描画時間の確認
UPDATE_SNAPSHOTS=1 cargo test   # snapshot の更新
scripts/baseline.sh             # 移行元 ccstatusline の出力を取り直す
```

- `tests/snapshot.rs`: バイナリを実行する結合テスト。`tests/fixtures/` の入力と `scripts/scenario.sh` のリポジトリを使い、`tests/snapshots/` と比べる
- `tests/baseline/`: 移行元の出力 (比較の基準)
- 要件は [docs/statusline-requirements.md](docs/statusline-requirements.md)

# kk-statusline

自分用の Claude Code ステータスライン。Rust 製の単一バイナリで、Linux (WSL2) 向けです。

- stdin の JSON、git、`gh`、transcript から情報を集めます。使用量 API や認証情報は使いません。
- 時間のかかる処理は描画から切り離し、バックグラウンドで更新してキャッシュします。
- ターミナルの幅に合わせて、バーの長さや表示する項目を変えます。

表示例:

```
Opus 5.5 high | ⎇ main +1*1?1$1 (+3)                       PR #1234 feat: …
ctx ━━━━━━━───────── 84k/200k (42%) | in 4.0k out 1.2k     5h ━━━━──────────── 23.5% ↺   2h30m
cache hr 93.9% r 77.0k (91.7%) w 5.0k (6.0%) ● 59m 30s     7d ━━━━━━━━━━━━━━━─ 91.2% ↺      5d
```

## 必要なもの

- `git`
- PR タイトルを表示する場合は、ログイン済みの `gh`
- Nerd Font (worktree、HOT、COLD の記号。`[symbols]` で差し替えられます)

## 導入

GitHub Releases で `x86_64-unknown-linux-musl` のバイナリを配布しています (タグ `v*` を push すると作られます)。mise で入れる場合は次のとおりです。

```sh
mise use -g github:k-kuroguro/kk-statusline
```

ソースからビルドする場合は `cargo build --release` を実行します (出力先は `target/release/kk-statusline`)。

`~/.claude/settings.json` (または `$CLAUDE_CONFIG_DIR/settings.json`) に次を書きます。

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

- `refreshInterval`: バックグラウンドで更新した値は、次の描画で表示されます。指定しないと次のイベントまで反映されず、カウントダウンも進みません。
- `padding`: 0 以外にする場合は、設定ファイルの `padding` も同じ値にしてください。

引数なしで実行すると、stdin の JSON を読んで描画します。ほかに `--version` と `clean` があります (`refresh` は内部用です)。`clean` はキャッシュを全部消します。`clean --days N` は N 日以上更新されていないものだけを消します。入力や設定が壊れていても、exit 0 で何かを出力します。

## 表示する項目

| 項目名 | 内容 |
|---|---|
| `model` | モデル名。末尾の `(...)` は省きます |
| `effort` | effort level |
| `branch` | ブランチ名。detached HEAD のときは `:<sha>`。リポジトリ情報があればリンクになります |
| `git_status` | `↓` behind、`↑` ahead、`!` conflict、`+` staged、`*` unstaged、`?` untracked、`$` stash の件数。0 件は出しません |
| `git_lines` | HEAD との差分の追加行数と削除行数 `(+8-4)` |
| `worktree` | linked worktree の中にいるときの記号 |
| `pr` | `PR #番号` (リンク) とタイトル。`format = "short"` にするとタイトルを省きます |
| `context` | context の使用量のバー。`short` はトークン数を省いて % だけを出します |
| `tokens_in` / `tokens_out` | transcript から数えたセッション累計。同じ message ID は 1 回だけ数えます |
| `usage_5h` / `usage_7d` | rate limit のバー、%、リセットまでの時間。`short` は時間を省きます |
| `cache_hit` | 直近の応答の read / (read + write) |
| `cache_read` / `cache_write` | 直近の応答のトークン数。`short` でなければ入力全体に占める割合も出します |
| `cache_miss` | 最後の cache miss からの経過時間と原因。`short` は原因を省きます |
| `cache_timer` | prompt cache の残り時間 |
| `cmd.<name>` | 任意コマンドの出力 |

`prompt_cache` が stdin にない間 (resume 直後など) は、transcript から残り時間を推定します。

値がない項目は、ラベルと区切りごと消えます。次の場合は例外です。

| 状態 | 表示 |
|---|---|
| context の量が分からない (初回応答前、compact 直後) | `??/200k` (`short` は `??`) |
| transcript をまだ数えていない | `in 0 out 0`。バックグラウンドの読み込みが終わると累計になります |
| 使用量の枠がリセット時刻を過ぎた | バーと % は古い値のまま、残り時間は空白 |

`cache_timer` の記号は、残り時間の割合で変わります。

| 記号 | 状態 |
|---|---|
| `●` | 50% より多い |
| `◑` | 20% より多い |
| `◔` | 20% 以下 |
| `󰜗 COLD` | 期限切れ |
| `󰈸 HOT` | 応答中 (stdin に `prompt_cache` がない場合など) |

## 設定

`~/.config/kk-statusline/config.toml` (`$XDG_CONFIG_HOME` があればその下) を読みます。書いた値だけが[組み込みの既定値](src/default.toml)に重なります。テーブルはキー単位で重なり、配列は置き換わります。設定が壊れていれば既定値で描画し、理由を stderr に出します。リポジトリ内の設定ファイルは読みません。

### 全体

| キー | 既定値 | 内容 |
|---|---|---|
| `padding` | `0` | `settings.json` の `statusLine.padding` と同じ値 |
| `nerd_font_width` | `1` | Nerd Font の 1 文字が占める列数。右側がずれる場合は `2` |
| `[git] ttl` | `5` | キャッシュを新しいとみなす秒数。`HEAD` か `index` が変わったときも更新します |
| `[git] retry` | `30` | 失敗後に再試行するまでの秒数 |
| `[git] wait_ms` | `800` | キャッシュがないとき、描画中に git を待つ上限 (ミリ秒)。`0` なら待ちません |
| `[pr] ttl` | `600` | PR タイトルを取り直すまでの秒数 |
| `[pr] retry` | `60` | 失敗後に再試行するまでの秒数 |

git が `wait_ms` を超えた場合は、表示せずにバックグラウンドの更新に回します。`wait_ms` を `refreshInterval` より長くすると、描画が次の更新でキャンセルされることがあります。

### 配置 `[[lines]]`

1 つの `[[lines]]` が 1 行に対応します。`left` と `right` にグループの配列を書きます。グループの間には区切り (`symbols.separator`) が入ります。ラベルを付けるグループはテーブルで書きます。`lines` は配列なので、書くと既定の配置全体が置き換わります。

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
| `show` | `false` で隠します |
| `format` | `"short"` / `"full"` |
| `color` | `[colors]` の名前、ANSI 色名、`#rrggbb` |
| `label` | 値の前に付ける文字 |
| `bold` | 太字にします |
| `priority` | 幅が足りないとき、小さいものから消します |
| `max_width` | 超えたら省略記号で切る列数 (`branch`、`pr` のタイトル、文字の項目) |
| `min_width` | PR タイトルを切り詰める下限 (既定は 10) |
| `bar_min` / `bar_max` | バーの長さの範囲 |
| `warn` / `crit` | 色を変える % のしきい値 (`context`、`usage_*`) |
| `line` / `side` | 置き場所の上書き。行番号 (1 始まり) と `"left"` / `"right"` |

`"cmd.<name>"` のように、ドットを含む名前は引用符で囲みます。

### 幅ごとの上書き

`[breakpoints]` は、ターミナルの幅 (`COLUMNS`) の下限です。既定は `sm = 70`、`md = 100`、`lg = 140` です。`at.<breakpoint>.<キー>` は、その幅以上のときに有効になります。狭い方から順に重なります。基本の値は、一番狭い画面向けに書きます。

```toml
[items.effort]
at.md.show = false       # 100 列以上では隠す

[items.pr]
max_width = 30
at.lg.max_width = 60     # 140 列以上
```

描画に使える幅は `COLUMNS - 4 - 2 × padding` です。はみ出す行は、次の順に削ります。

1. バーを最小の長さにする
2. PR タイトルを切り詰める
3. `priority` の小さい項目から消す

右側のバーは、行をまたいで同じ長さにそろえます。

### 色と記号

```toml
[colors]
accent = "#00ffff"   # "#rrggbb"、0-255 の番号、ANSI 色名 (bright_ 付きも可)

[items.model]
color = "accent"

[symbols]
branch = "git:"
```

名前の一覧は[既定値](src/default.toml)を参照してください。`NO_COLOR` には対応していません。

### 任意コマンド

```toml
[commands.clock]
command = "date +%H:%M"   # sh -c で実行する
ttl = 30                  # 取り直すまでの秒数 (既定は 60)
timeout = 5               # 秒 (既定は 5)
retry = 30                # 失敗後に再試行するまでの秒数 (既定は 30)

[items."cmd.clock"]
priority = 10
max_width = 20

[[lines]]
left = [["cmd.clock"]]
```

上の `[[lines]]` は例です。これだけを書くと、1 行の表示になります。

- 現在のディレクトリで実行し、stdin に Claude Code の JSON を渡します。
- 出力の 1 行目を使います。色などのエスケープは除きます。
- バックグラウンドで実行するので、初回の描画には出ません。
- 時間切れになったら、プロセスグループごと止めます。

## 更新とキャッシュ

| 対象 | 取り方 |
|---|---|
| git | キャッシュを表示し、古ければバックグラウンドで更新します。キャッシュがないときだけ描画中に実行します |
| PR タイトル、任意コマンド | バックグラウンドで実行します。初回の描画には出ません |
| tokens | 描画中は追記分だけを読みます。初回の全体読み込みはバックグラウンドで行います |
| それ以外 | stdin の JSON を毎回使います |

バックグラウンドの更新は、同じバイナリを別セッションで起動します。そのため、描画がキャンセルされても続きます。ロックで多重起動を防ぎ、残ったロックは期限で解除します。

キャッシュは `${XDG_CACHE_HOME:-~/.cache}/kk-statusline/` に置きます。消しても、次の描画で作り直されます。

## 困ったとき

ターミナルで直接実行すると、設定や入力の誤りが stderr に出ます。

```sh
echo '{"model":{"display_name":"test"},"cwd":"'"$PWD"'"}' | COLUMNS=120 kk-statusline
```

- git が出ない: `[git] wait_ms` を超えている可能性があります。次の描画で出るか確認してください。
- 更新が反映されない: `refreshInterval` を確認してください。
- PR タイトルが出ない: `gh pr view <URL>` が成功するか確認してください。

## 開発

```sh
mise run test                   # fmt, clippy, test
mise run bench                  # 描画時間の確認
UPDATE_SNAPSHOTS=1 cargo test   # snapshot の更新
scripts/baseline.sh             # 移行元 ccstatusline の出力を取り直す
```

- `tests/snapshot.rs`: バイナリを実行する結合テストです。`tests/fixtures/` の入力と `scripts/scenario.sh` のリポジトリを使い、`tests/snapshots/` と比べます。
- `tests/baseline/`: 移行元の出力です (比較の基準)。
- 要件は [docs/statusline-requirements.md](docs/statusline-requirements.md) にあります。

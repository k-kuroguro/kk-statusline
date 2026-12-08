# 描画の処理内容

引数なしで起動したとき (Claude Code が呼ぶとき) に、何が起きるかを順に説明します。全体の流れは [architecture.md](architecture.md) を、キャッシュの細部は [cache-and-background.md](cache-and-background.md) を参照してください。

## 1. 起動から出力まで

`src/main.rs` の `render()` が次の順で処理します。

```mermaid
flowchart LR
    S[stdin を読む<br/>最大 8 MiB] --> P[JSON として解釈<br/>失敗なら Null]
    P --> C[設定を読む<br/>失敗なら既定値]
    C --> X[Context を作る<br/>現在時刻を取る]
    X --> L[layout::render<br/>幅 = COLUMNS か 80]
    L --> E{行が空?}
    E -- はい --> F[kk-statusline だけを出す]
    E -- いいえ --> O[行を出力]
```

- stdin が壊れていても止まりません。エラーを stderr に出し、値のない状態として続けます。
- 設定が壊れていれば、既定値で描画し、理由を stderr に出します。
- 幅は環境変数 `COLUMNS` から取ります。なければ 80、上限は 1000 です。
- 使える幅 (`available`) は `COLUMNS - 4 - 2 × padding` です。`4` は Claude Code が左右に足す余白、`padding` は設定の値です。
- 行の出力では、空白を NBSP (U+00A0) に置き換えます。Claude Code が行頭の空白を削るのを防ぐためです。
- 描画全体が `catch_unwind` で守られています。予想外の panic があっても `kk-statusline: internal error` を出して exit 0 で終わります。

## 2. 設定の作られ方

設定は次の順で組み立てます (`src/config.rs`)。

1. `src/default.toml` (組み込みの既定値) を読む。
2. `${XDG_CONFIG_HOME:-~/.config}/kk-statusline/config.toml` があれば読み、1 に重ねる。
3. 重ね方: テーブル (`[items.model]` など) はキー単位で重なり、配列 (`lines` など) は丸ごと置き換わる。

設定の値は、起動のたびに読み直します。キャッシュには入れません。そのため設定を変えたら、次の描画ですぐ反映されます。

### 幅による上書き (ブレークポイント)

`[breakpoints]` は、幅の下限です。既定値は `sm = 70`、`md = 100`、`lg = 140` です。

`at.<ブレークポイント>.<キー>` は、その幅以上のときに重なります。狭い方から順に重なるので、広い幅のほうが優先されます。

```toml
[items.pr]
max_width = 30          # 基本の値 (狭い幅)
at.lg.max_width = 60    # 140 列以上ならこちら
```

項目ごとの設定は、描画の前に幅で解決されます。設定の型が誤っていれば、読み込みの時点ですべてのブレークポイントを試して見つけ、既定値に戻します。

## 3. 項目の中身を作る

`items.rs` の `Context::content(name, item)` が、項目名ごとに `Content` を作ります。値がない項目は `None` を返し、ラベルや区切りごと消えます。

`Content` には 3 種類あります。

| 種類 | 意味 | 例 |
|---|---|---|
| `Text` | 固定の文字列 | `model`、`branch` |
| `Bar` | 割合を示すバーと後ろの文字列。バーの長さは後で決める | `context`、`usage_5h`、`usage_7d` |
| `Shrink` | 前半 (head) は固定、後半 (body) は幅に応じて切る | `pr` (PR 番号とタイトル) |

### 項目ごとの表示

| 項目 | 表示 | 値がなくなる条件 |
|---|---|---|
| `model` | モデル名。末尾の ` (...)` は省く | `model` がない |
| `effort` | effort の level | `effort/level` がない |
| `branch` | `⎇ main`。detached のときは `:e053533` (短縮 SHA)。リポジトリ情報があれば OSC 8 のリンク | git の外 |
| `git_status` | 追跡 (`↓` behind、`↑` ahead) と変更の件数 (unmerged `!`、staged `+`、unstaged `*`、untracked `?`、stash `$`)。0 は出さない | 全部 0、または git の外 |
| `git_lines` | `(+8-4)` (HEAD との差分の行数) | 差分がない |
| `worktree` | linked worktree の記号 | 通常のワークツリー |
| `pr` | `PR #1234` (リンク) と、その後にタイトル | `pr` がない。タイトルはキャッシュがあるときだけ |
| `context` | `ctx` のバーと `84k/200k (42%)`。`short` は `42%` | 上限サイズがない。量が分からないときは `??/200k` |
| `tokens_in` / `tokens_out` | `in 4.0k` / `out 1.2k` (セッション累計) | transcript も stdin の使用量もないとき。初回の全体読み込みの間は `0` と出す |
| `usage_5h` / `usage_7d` | 使用量のバー、% と、リセットまでの時間 (`↺ 2h30m`) | rate limit がない。リセット時刻を過ぎると時間だけ空白 |
| `cache_hit` | 直近の応答の read / (read + write) の %。小数 1 桁 | 直近の read が 0 |
| `cache_read` / `cache_write` | 直近の応答のトークン数。full では入力全体に占める % も | 値が 0 |
| `cache_miss` | 最後の miss からの経過と原因 (`2h ago, ttl expired`) | miss の記録がない |
| `cache_timer` | 残り時間の記号と値 (下の表) | `caching_observed` が false。推定もできない |
| `cmd.<名前>` | 任意コマンドの出力の 1 行目 | キャッシュがまだない |

`short` の形式は、項目の `format = "short"` で指定します。`context` は既定で `short` ですが、幅 70 列以上 (`sm`) では `full` になります。

### cache_timer の記号

残り時間の割合で記号が変わります。割合は `残り ÷ (TTL - 5 秒)` です。5 秒を引くのは、期限ぎりぎりでの誤表示を防ぐためです。

| 記号 | 割合 | 表示 |
|---|---|---|
| `●` (fresh) | 50% より多い | 残り時間 |
| `◑` (draining) | 20% より多い | 残り時間 |
| `◔` (urgent) | 20% 以下 | 残り時間 |
| `󰜗 COLD` | 0 以下 | `COLD` |
| `󰈸 HOT` | 応答中 | `HOT` |

TTL は `prompt_cache.ttl` が `1h` なら 3600 秒、それ以外は 300 秒です。

残り時間の出所は、次の順で選びます。

1. stdin の `prompt_cache` に `warm` や `expires_at` があれば、それを使う。
2. なければ transcript の末尾から推定する (resume 直後など)。応答中なら `HOT`、応答待ちなら最後の書き込み時刻と TTL から計算する。

### 値の書式

| 関数 | 例 |
|---|---|
| `tokens(n, decimals)` | `999` → `999`、`4000` → `4.0k`、`1000000` → `1.0M` |
| `duration(秒)` | `2d1m`、`2h30m`。0 の単位は省く。0 秒は `0m` |
| `countdown(秒)` | `59s`、`1m 1s`、`1hr 0m 5s` (秒まで出す) |

### 色

- 色は `[colors]` の名前で指定します。値は次のどれかです。
  - `0` から `255` の番号 (256 色)
  - `#rrggbb` (トゥルーカラー)
  - ANSI の色名 (`red` など)。`bright_` を付けると明るい色
- 名前が解決できなければ、色なしで出します。
- `context` と `usage_*` は、`warn` と `crit` のしきい値で色を変えます。`crit` を先に見ます。

### 文字列の安全化

- 外から来た文字列 (ブランチ名、PR タイトル、任意コマンドの出力) は `text::clean` で制御文字と、双方向テキストの制御文字を除きます。
- 表示幅は `unicode-width` で数えます。ANSI の色や OSC 8 は幅に含めません。
- 私用領域の文字 (Nerd Font のアイコン) は、設定の `nerd_font_width` (既定 1) の列数で数えます。

## 4. 行の組み立て

`src/layout.rs` の `render()` が、項目を行に並べて幅に収めます。

### 4.1 配置を集める (`collect`)

`[[lines]]` を上から順に見ます。各行で `left` → `right` の順に、グループ、項目と進みます。

- `show = false` の項目は飛ばします。
- `Content` が `None` の項目は飛ばします。
- `line` や `side` で別の行・側に移す項目は、移動先の末尾に新しいグループとして足します。行番号は 1 から 16 の範囲に収めます。

集めた項目は、(行、右側か、グループ番号) の順に並べます。

### 4.2 幅に収める

行ごとに、次の手順を幅に入るまで繰り返します。ここでのバーは最小の長さ (`bar_min`) で計ります。

1. PR タイトルを切る: その行にある `Shrink` のうち、本文が `min_width` (既定 10) より長いものを、はみ出した分だけ縮めます。下限は `min_width` です。
2. 項目を消す: 1 で縮められるものがなければ、その行でもっとも `priority` の小さい項目を消します。同じ `priority` なら、後ろにある項目から消します。

`priority` は、大きいほど残します。既定値は `model` の 100 が最大で、`tokens_in` や `cache_read` の 25 〜 30 が小さい側です。

### 4.3 バーの長さを決める (`bar_lengths`)

- バーは最小の `bar_min` から始め、1 列ずつ伸ばします。行に収まる間は伸ばし、`bar_max` (上限は 200) に達するか、入らなくなったら止めます。
- 右側にあるバーは、すべての行で長さをそろえます。そろえた値は、もっとも短いものに合わせます。こうすると、右端の縦の並びがそろいます。
- バーを 1 目盛り伸ばすたびに、行の実際の表示幅を測り直します。記号ごとに表示幅が違うため、計算で求めると行がはみ出すことがあるからです。

### 4.4 行を出力する

- 左側と右側の間は、残りの幅で埋めます (`pad`)。右側がない行は左側だけを出します。
- 左側と右側の間には、最低 2 列 (`GAP`) を空けます。
- グループの間には、設定の区切り (既定は `|`) を ` | ` の形で入れます。
- グループにラベルがあれば、`cache` のように薄い色で前に付けます。
- 項目に `label` があれば、値の前に薄い色で付けます (`ctx`、`5h` など)。
- 項目の `bold = true` なら太字にします。

### 4.5 バーの描画

バーは、`bar_filled` の記号 (既定 `━`) と `bar_empty` の記号 (既定 `─`) を並べたものです。埋まる量は `割合 ÷ 100 × 長さ` を四捨五入して決めます。

## 5. 表示例と既定の配置

既定の配置 (`default.toml`) は 3 行です。

```
1行目  左: model effort | branch git_status git_lines worktree    右: pr
2行目  左: context | tokens_in tokens_out                          右: usage_5h
3行目  左: cache: cache_hit cache_read cache_write cache_miss cache_timer    右: usage_7d
```

README の表示例は、この配置を 160 列で描画したものです。

## 6. 変えたいときの目安

| やりたいこと | 方法 |
|---|---|
| 項目を隠す | `[items.<名前>] show = false` |
| 狭い幅で隠す | `[items.<名前>] at.md.show = false` |
| 項目の並びを変える | `[[lines]]` を書く (書いた時点で既定の配置は置き換わる) |
| 項目を別の行に移す | `[items.<名前>] line = 2` (`side = "right"` で右側へ) |
| 色を変える | `[colors]` に名前を足し、`[items.<名前>] color = "名前"` |
| 切り詰めの長さ | `max_width` (幅ごとに `at.lg.max_width` のように変えられる) |
| 残すものの優先度 | `priority` (大きいほど残る) |
| 新しい項目を足す | `items.rs` の `content()` に分岐を足し、`default.toml` に `[items.<名前>]` を足す。テストを足す (testing.md を参照) |

# ディレクトリ構成

リポジトリの中身と、各ファイルの役割をまとめます。

```
kk-statusline/
├── Cargo.toml              パッケージの定義と依存 crate、リリース時の最適化設定
├── Cargo.lock              依存のバージョンを固定したファイル
├── README.md               利用者向けの説明 (導入、設定、困ったとき)
├── mise.toml               開発に使うツールのバージョンと、タスク (test / bench)
├── rustfmt.toml            フォーマットの設定
├── .gitignore              /target を無視する
│
├── .github/workflows/
│   ├── ci.yml              push / PR で test と bench を実行
│   └── release.yml         タグ v* で musl 向けにビルドし、GitHub Releases に載せる
│
├── src/                    プログラム本体
│   ├── main.rs             入口。描画、refresh、--version の振り分け
│   ├── run.rs              子プロセスを時間制限付きで実行する
│   ├── input.rs            stdin の JSON を読む
│   ├── config.rs           設定の読み込み、既定値との合成、幅ごとの解決
│   ├── default.toml        組み込みの既定値 (色、記号、配置、項目の設定)
│   ├── items.rs            項目 1 つ分の表示内容を作る
│   ├── layout.rs           行の組み立て、幅への合わせ方
│   ├── text.rs             表示幅、切り詰め、色、トークン数や時間の書式
│   ├── cache.rs            キャッシュの読み書き、ロック、バックグラウンド起動
│   ├── git.rs              git の状態を集めてキャッシュする
│   ├── external.rs         PR タイトル (gh) と任意コマンドの項目
│   └── transcript.rs       transcript から累計トークンと応答待ちを求める
│
├── tests/                  結合テストとその材料
│   ├── snapshot.rs         バイナリを実行して出力を snapshot と比べる
│   ├── fixtures/           テスト用の入力 (stdin の JSON、transcript、偽の gh)
│   ├── snapshots/          期待する出力 (snapshot.rs が比べる)
│   └── baseline/           移行元 (ccstatusline) の出力。目視の比較用
│
├── scripts/
│   ├── scenario.sh         テスト用の git の状態 (dirty、worktree など) を作る
│   ├── bench.sh            描画時間を計り、目標の 3 倍を超えたら失敗する
│   └── baseline.sh         移行元 ccstatusline の出力を tests/baseline/ に保存する
│
└── docs/                   このドキュメント
    ├── README.md           入口。読む順番と用語集
    ├── architecture.md     全体の構造
    ├── directory-structure.md  このファイル
    ├── rendering.md        表示の作り方
    ├── cache-and-background.md  キャッシュとバックグラウンド更新
    ├── testing.md          テストと性能計測
    └── statusline-requirements.md  要件 (作る前にまとめたもの)
```

## src/ の詳細

ファイルごとに、関わる段階と、主な関数や型を書きます。段階は [architecture.md](architecture.md) の 3 の流れにそろえてあります。

| ファイル | 段階 | 主な内容 |
|---|---|---|
| `main.rs` | 入口 | `render()`: 描画の全体。`refresh()`: バックグラウンドの作業を振り分ける。`read_stdin()` は 8 MiB まで読む。出力では空白を NBSP に置き換えて、行頭の空白が消えないようにする |
| `run.rs` | 外部処理 | `run(command, input, timeout)`: 子プロセスを新しいプロセスグループで起動し、時間切れなら `SIGKILL` でグループごと止める。標準出力は 1 MiB まで |
| `input.rs` | 入力 | `Input`: JSON をポインタ (`/model/display_name` など) で読む。型が違えば `None` を返す。`dir()` は `workspace/current_dir`、なければ `cwd` |
| `config.rs` | 設定 | `Config::load()`: 既定値に利用者の設定を重ねる。`item(name, columns)`: 幅に応じた項目の設定を返す。`Command`: 任意コマンドの設定 |
| `default.toml` | 設定 | 既定の色、記号、ブレークポイント、配置 (`[[lines]]`)、項目ごとの設定 |
| `items.rs` | 項目 | `Context`: 1 回の描画の状態 (git や tokens は必要になったときに一度だけ作る)。`content(name, item)`: 項目名から `Content` を作る。`Content` は `Text` / `Bar` / `Shrink` の 3 種類 |
| `layout.rs` | 組み立て | `render(context, columns)`: 行の組み立ての全体。`collect` で配置、`render_piece` で 1 項目の文字列、`bar_lengths` でバーの長さ、`render_side` でグループの連結 |
| `text.rs` | 共通 | `width` (表示幅)、`truncate` (省略記号で切る)、`clean` (制御文字を除く)、`paint` (色)、`link` (OSC 8)、`tokens` / `duration` / `countdown` (書式) |
| `cache.rs` | キャッシュ | `now()`、`dir()`、`key()` (ファイル名のハッシュ)、`read` / `write` / `write_atomic`、`busy()`、`spawn()` (バックグラウンド起動)、`finish()` (終了の記録) |
| `git.rs` | git | `load()`: キャッシュを返し、古ければ更新を依頼する。`collect()`: git を呼んで `Status` を作る。`parse_status`、`parse_shortstat` は単体テストあり |
| `external.rs` | 外部 | `pr_title()`、`refresh_pr()` (`gh`)、`command_output()`、`refresh_command()` (任意コマンド)。ANSI の除去もここ |
| `transcript.rs` | transcript | `load()`: 累計トークン。`tail()`: 応答待ちの判定。`consume` / `advance` / `scan` / `apply` などの読み方。FORMAT 番号で古いキャッシュを捨てる |

## tests/ の詳細

| パス | 役割 |
|---|---|
| `tests/snapshot.rs` | 結合テスト。`snapshot!` マクロで、シナリオごとに出力を比べる |
| `tests/fixtures/full.json` など | stdin に渡す JSON。`__CWD__` と `__TRANSCRIPT__` は実行時に置き換える |
| `tests/fixtures/transcript.jsonl` | 累計トークンと応答時刻を求めるための会話記録 |
| `tests/fixtures/gh` | 本物の `gh` の代わりに PATH の先頭に置く、固定の応答を返すスクリプト |
| `tests/snapshots/*.txt` | 期待する出力。`UPDATE_SNAPSHOTS=1 cargo test` で書き換える |
| `tests/baseline/*.txt` | 移行元の ccstatusline (TypeScript、deno で動く) の出力。テストは読まず、移行の確認に使う |

## scripts/ の詳細

- `scenario.sh <名前> <空のディレクトリ>`: git の状態を作り、最後の行に作業ディレクトリを出す。名前は `nongit`、`dirty`、`worktree`、`detached`、`rebase`、`merge`、`unborn`、`conflict`、`wide`。
- `bench.sh`: `cargo build --release` のあと、`hyperfine` でキャッシュありとなしの描画時間を計る。
- `baseline.sh`: 移行元の ccstatusline を deno で動かし、その出力を `tests/baseline/` に保存する。時刻はテストに合わせてずらす。

## 生成されるファイル (リポジトリの外)

kk-statusline はリポジトリの外にファイルを作ります。場所は次のとおりです。

- キャッシュ: `${XDG_CACHE_HOME:-~/.cache}/kk-statusline/`
- 設定 (読むだけ): `${XDG_CONFIG_HOME:-~/.config}/kk-statusline/config.toml`

詳しくは [cache-and-background.md](cache-and-background.md) を参照してください。

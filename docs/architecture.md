# アーキテクチャ

kk-statusline の全体の構造と、データがどこから来てどこへ流れるかを説明します。個々の処理の細部は [rendering.md](rendering.md) と [cache-and-background.md](cache-and-background.md) を読んでください。

## 1. 何をするプログラムか

Claude Code は、設定 (`settings.json` の `statusLine`) に書かれたコマンドを、画面が更新されるたびに起動します。

```mermaid
sequenceDiagram
    participant CC as Claude Code
    participant KK as kk-statusline
    participant FS as キャッシュ / transcript / git
    CC->>KK: 起動 (stdin に JSON を流し込む)
    KK->>FS: キャッシュを読む、必要なら transcript を読む
    KK-->>CC: 標準出力に数行の文字列を書いて終了 (exit 0)
    Note over KK,FS: 古いキャッシュがあれば、別プロセスで更新を始める
```

Claude Code からは「コマンドを実行して、標準出力の文字列を表示する」だけに見えます。kk-statusline は次の方針で作られています。

- 描画は数十ミリ秒で終える。遅い処理は描画の外に出す。
- 入力が壊れていても、設定が壊れていても、exit 0 で何かを出力する。
- 描画のたびに新しいプロセスになるので、残すべき状態はキャッシュファイルに書く。
- 非同期ランタイムは使わず、crate は `serde`、`serde_json`、`toml`、`unicode-width`、`libc` だけにする。

## 2. 起動の種類

同じバイナリが、引数によって 3 通りに動きます (`src/main.rs`)。

| 起動 | 役割 | 出力 |
|---|---|---|
| 引数なし | 描画 (Claude Code が呼ぶ) | 表示する行 |
| `refresh <key> <種類> ...` | バックグラウンドの更新 (描画が起動する) | なし (結果はキャッシュに書く) |
| `--version` | バージョン表示 | `kk-statusline 0.1.0` |

描画は `refresh` を子プロセスとして起動します。その `refresh` も同じバイナリなので、作るものは 1 つのバイナリだけです。

## 3. 全体の流れ

描画 (引数なし) の流れは次のとおりです。

```mermaid
flowchart TD
    A[stdin の JSON を読む<br/>input.rs] --> B[設定を作る<br/>config.rs: 既定値 + ユーザー設定]
    B --> C[行ごとに項目を集める<br/>layout.rs]
    C --> D{項目ごとの中身を作る<br/>items.rs}
    D --> E[git の情報<br/>git.rs]
    D --> F[PR タイトル / 任意コマンド<br/>external.rs]
    D --> G[トークン数 / 応答待ちの判定<br/>transcript.rs]
    D --> H[stdin の値をそのまま使う]
    E --> I[(キャッシュ<br/>cache.rs)]
    F --> I
    G --> I
    E -. 古い・ないとき .-> J[[バックグラウンドの refresh]]
    F -. 古い・ないとき .-> J
    G -. 初回・大きな追記 .-> J
    J --> I
    D --> K[幅に合わせて切る・伸ばす<br/>layout.rs]
    K --> L[標準出力に行を書く<br/>main.rs]
```

描画は次の 4 段階で進みます。

1. 入力と設定: stdin を読み、既定値に利用者の設定を重ねる。
2. 項目の中身: 設定に並んだ項目ごとに、表示する文字列を作る。値がない項目は作らない (`None`)。
3. 行の組み立て: 幅を計算し、入らなければバーを縮め、PR タイトルを切り、優先度の低い項目を消す。
4. 出力: 行を標準出力に書く。

この流れの中で、遅くなりうる処理 (git、`gh`、任意コマンド、transcript の全体読み込み) は、キャッシュを読むだけにして、更新はバックグラウンドに回します。

## 4. データの取得元

項目ごとに、値を何から取るかをまとめます。

| 項目 | 取得元 | 取り方 |
|---|---|---|
| `model`、`effort` | stdin | そのまま使う |
| `context`、`usage_5h`、`usage_7d` | stdin | そのまま使う (使用量 API は呼ばない) |
| `cache_hit`、`cache_read`、`cache_write`、`cache_miss` | stdin | そのまま使う |
| `cache_timer` | stdin の `prompt_cache`。なければ transcript | stdin が優先。なければ transcript から推定 |
| `tokens_in`、`tokens_out` | transcript | セッション累計。差分だけ読む |
| `branch`、`git_status`、`git_lines`、`worktree` | git | キャッシュ + バックグラウンド更新 |
| `pr` | `gh` | PR タイトルをキャッシュ + バックグラウンド更新 |
| `cmd.<名前>` | 利用者が書いた任意コマンド | キャッシュ + バックグラウンド実行 |

使用量 API や認証情報は使いません。料金も計算しません。transcript を読むのは、セッションの入力・出力トークンの累計と、応答待ちかどうかの判定だけです。

## 5. モジュールの依存関係

```mermaid
flowchart LR
    main --> render["render (引数なし)"]
    render --> input
    render --> config
    render --> layout
    main --> refresh[refresh 分岐]
    layout --> items
    layout --> text
    layout --> config
    items --> git
    items --> external
    items --> transcript
    items --> text
    items --> config
    items --> input
    git --> cache
    git --> run
    git --> config
    external --> cache
    external --> run
    external --> config
    transcript --> cache
    cache --> std_process["子プロセスの起動 (setsid)"]
    run --> libc
```

要点は次のとおりです。

- `main.rs` が入口です。描画と `refresh` の 2 つに振り分けます。
- `layout.rs` は行の組み立てを担当し、中身は `items.rs` に任せます。
- `items.rs` が外部の情報 (`git.rs`、`external.rs`、`transcript.rs`) を呼びます。
- 外部の情報はすべて `cache.rs` を通ります。キャッシュの読み書きと、バックグラウンド起動の判断はここにまとめています。
- `run.rs` は、外部コマンドを時間制限付きで実行する共通部品です。git、`gh`、任意コマンドで使います。
- `text.rs` は表示幅や色など、文字列の共通部品です。

## 6. 主な設計判断

| 判断 | 理由 |
|---|---|
| 描画と更新を別プロセスにする | git や `gh` の遅さを描画に持ち込まないため |
| 更新は同じバイナリの `refresh` で行う | 非同期ランタイムを入れずに済むため |
| `setsid` で切り離して起動する | Claude Code が描画をキャンセルしても、更新を続けるため |
| キャッシュは一時ファイルに書いてから rename する | 途中でキャンセルされても、壊れたファイルを読まないため |
| 設定の誤りでは既定値で描画する | 設定を間違えても、ステータスラインが消えないため |
| `panic` を捕まえて exit 0 で何か出す | 予想外の入力でも、表示が空にならないため |
| 項目は値がなければ丸ごと消す | ラベルだけが残る見た目を防ぐため |
| 同じ幅のバーは行をまたいで長さをそろえる | 縦に並んだ数字やバーを見やすくするため |
| 設定はユーザーのホーム配下だけを読む | リポジトリ内の設定で、意図しないコマンドが動くのを防ぐため |
| `NO_COLOR` は扱わない | 自分専用の表示で、要件に含めなかったため |

## 7. 外部から見た制約

- Claude Code は、実行中の描画をキャンセルすることがあります。キャンセルされても、バックグラウンドの更新は続きます (`setsid`)。
- 表示は `COLUMNS - 4 - 2 × padding` 桁以内に収めます。Claude Code が左右に余白を足すためです。
- 表示の更新には `refreshInterval` の設定が必要です。結果が次の描画で反映されるためです。

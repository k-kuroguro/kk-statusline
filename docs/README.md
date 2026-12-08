# kk-statusline ドキュメント

kk-statusline は、Claude Code の画面下に出す「ステータスライン」を作る小さなプログラムです。Rust で書かれた単一のバイナリで、Linux (WSL2) で動きます。

このディレクトリは、kk-statusline をはじめて読む人が、全体の仕組みから個々の処理まで理解できるようにまとめたものです。

## 読む順番

| 文書 | 内容 | こんなときに |
|---|---|---|
| [architecture.md](architecture.md) | 全体の構造、データの流れ、設計方針 | まず全体像をつかみたい |
| [directory-structure.md](directory-structure.md) | ディレクトリとファイルの役割 | どこに何があるか知りたい |
| [rendering.md](rendering.md) | 表示の作り方 (入力、項目、行の組み立て、幅への合わせ方) | 表示が崩れた、項目を足したい |
| [cache-and-background.md](cache-and-background.md) | キャッシュとバックグラウンド更新の仕組み | 表示が古い、更新されない、ファイルが増える |
| [testing.md](testing.md) | テスト、snapshot、性能計測、CI | テストを足す、結果を更新する |

ほかに次の文書があります。

- [../README.md](../README.md): 導入方法と設定の書き方 (利用者向け)
- [statusline-requirements.md](statusline-requirements.md): 作る前にまとめた要件 (なぜこの作りにしたか)

## 1 分で分かる要点

1. Claude Code は、画面を更新するたびに kk-statusline を起動し、stdin に JSON (モデル名、context の使用量、rate limit など) を渡します。
2. kk-statusline は、その JSON と git の状態、transcript (会話の記録) から情報を集め、数行の文字列を標準出力に書いて終了します。
3. git、`gh`、任意のコマンドは、結果が出るまで時間がかかることがあります。そこで描画では、遅い処理の結果をキャッシュから読むだけにします。更新は別プロセス (バックグラウンド) で行い、次の描画で新しい値が出ます。
4. 描画は毎回、新しいプロセスとして始まり、終わったら消えます。状態はすべてファイル (キャッシュ) に残します。

## 用語集

| 用語 | 意味 |
|---|---|
| ステータスライン | Claude Code の画面下に出る数行の表示 |
| stdin | 標準入力。Claude Code が JSON を流し込む先 |
| 描画 | 表示する文字列を作って出力すること。引数なしの起動がこれにあたる |
| 項目 (item) | 表示の部品 1 つ。例: `model`、`branch`、`context`。設定で並びや色を決める |
| グループ | 同じ行の中で、区切り (`|`) で分けた項目のまとまり |
| 行 (line) | 表示の 1 行。`[[lines]]` 1 つに対応する |
| left / right | 行の左寄せ、右寄せ |
| 幅 (columns) | ターミナルの桁数。環境変数 `COLUMNS` から取る |
| ブレークポイント | 幅の区切り (`sm` / `md` / `lg`)。幅に応じて設定を変えるのに使う |
| 既定値 | `src/default.toml` に書いた、設定がないときの値 |
| キャッシュ | 前回の結果をファイルに保存したもの。`${XDG_CACHE_HOME:-~/.cache}/kk-statusline/` に置く |
| バックグラウンド更新 | 表示を止めずに、別プロセスでキャッシュを作り直すこと |
| refresh | バックグラウンドで動くサブコマンド (`kk-statusline refresh ...`) |
| ロック (lock) | 同じ更新が二重に走らないための印のファイル |
| fail | 更新の失敗を記録した印のファイル。しばらく再試行しない目安になる |
| TTL | キャッシュを新しいとみなす秒数 (time to live) |
| transcript | Claude Code が会話を記録した JSONL ファイル。トークン数と応答時刻の出所 |
| message ID | 応答 1 件ごとの ID。同じ応答が複数行に書かれることがあるので、重複を除くのに使う |
| prompt cache | Claude API のプロンプトキャッシュ。残り時間 (TTL) と hit 率を表示する |
| hit / miss | キャッシュが使えた / 使えなかった応答 |
| fingerprint | ファイルの一部 (先頭と末尾付近) から作る指紋のような値。内容が書き換えられていないかを確かめる |
| identity | ファイルの同一性 (パス、デバイス番号、inode、更新時刻) |
| fixture | テストに使う固定の入力データ |
| snapshot | 出力を保存しておき、変わったら気づくためのテスト方式 |
| linked worktree | `git worktree add` で作った、もう一つの作業ツリー |
| detached HEAD | ブランチを指さずに特定のコミットを指している状態 |
| OSC 8 | ターミナルでリンクを張るためのエスケープ列 |
| Nerd Font | アイコン (記号) を含むフォント。一部の記号は私用領域の文字 |

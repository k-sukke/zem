# zem.toml の整理

> 経緯: west.yml 導入（[west-yml-design.md](west-yml-design.md)）の後、zem.toml は「west.yml からの環境の組み立てへの入力」だけにする方針になった。
> 最終形は `[target]` / `[sdk]` / `[python]` / `[env]` のみ。**ファイル形式の後方互換は不要**（移行コードは書かない）。
> 進め方は [multi-mcu-progress.md](multi-mcu-progress.md) と同じ: 段階ごとに PR を積み、各段階で USB 接続の XIAO ESP32C3 で確認する。

## 段階

| 段階 | 内容 | 状態 |
|---|---|---|
| 1 | `[build]` の削除、テンプレートの整理 | 実装済み |
| 2 | `[blobs]` の削除（同意は保存せず、sync が毎回聞く／`--accept-blobs`） | 実装済み |
| 3 | `[target] board` → `boards` 配列（段階 1: 名前だけ、段階 2: 複数 board の解決、段階 3: `-b` の検査） | 段階 1〜3 実装済み |

## 段階 1: `[build]` の削除とテンプレート

### 決めたこと

- **`[build] dir` を削除**し、ビルドディレクトリは `<project>/build` に固定した。別の場所に作りたいときは `west build -d`（flash も `west flash -d <dir>`）。
  zem が設定変更時に消す CMake キャッシュは `<project>/build` のものだけなので、別のディレクトリでは board などを変えた後に古いキャッシュが残る。その場合は `zem west build -p -d <dir>`。
  `west-config` の `build.dir-fmt` は常に固定のパスになる。`.gitignore` への `build/` 追加は元から固定だった。
- **`[build] cmake_args` も削除**した。判断の根拠:
  - README・テスト・docs での使い道は「毎回付ける固定引数」だけだった（README の例は `-DEXTRA_CONF_FILE=debug.conf` と、
    `ZEPHYR_EXTRA_MODULES` の案内）。
  - 代わりに、その場の引数は `zem west build -- -D...`、毎回付けたい `ZEPHYR_EXTRA_MODULES` は `[env.set]`（Zephyr は環境変数も読む）、
    アプリ固有の設定はアプリの `CMakeLists.txt` / `prj.conf` で足りる（`west config build.cmake-args` は zem が再生成して上書きするので使えない）。
  `[env.set]` の値は west-config に入らないため、変えても CMake キャッシュは自動では消えない。変えたら `zem west build -p`（README に記載）。
  - zem が `build.cmake-args` に入れるもの（`USER_CACHE_DIR`、`CMAKE_FIND_USE_PACKAGE_REGISTRY=OFF`、`BOARD_ROOT`）は残る。
- 「設定が変わったら CMake キャッシュを捨てる」処理（`Session::write_west_config`）は残した。トリガーは board、board root、
  west の場所などで、`cmake_args` がなくなっても必要。
- **doctor** は `build/` 決め打ちで `zephyr/runners.yaml` を探し、見つからなければ「not built yet」の Info で検査を飛ばす（現行挙動のまま、変更なし）。
- **テンプレート**: `zem init` が書く zem.toml は `[target]`、`[sdk]`、`[python]` にした。
  `[sdk]` / `[python]` は zem が管理するホストツールなので、再現性のため既定値を実値で書く（値は `Default` と同じ定数・メソッドから作り、二重管理しない）。`[env]` は既定が空なので `[env.set]` をコメントで例示するだけ。

### 変更点

`Build` 構造体と `ZemConfig.build`、`Session::build_dir()`（定数 `build`）、`west_config::WestConfigInputs.cmake_args`、
`src/config/template.rs` とそのスナップショット、README、テスト（`tests/cli.rs` の cmake_args テストは board の変更でキャッシュが落ちる確認に置き換え）。

## 段階 2（課題 3）: ブロブのライセンス同意

### 決めたこと

- `[blobs]` を zem.toml から削除した。**同意は zem.toml にも zem.lock にも保存しない**。`zem init` の `accept` 埋め処理と、ベンダープロファイルの `blob_modules` も削除した。
- **同意の対象は module.yml の `blobs` に広げた**（ベンダー定義の `blob_modules` ではなく）。理由:
  - ベンダー表を保守しない方針（静的解決の削除と同じ）。module.yml がブロブの事実上の正で、自作・フォークした HAL も同じ扱いになる。
  - west.yml に載せたモジュールは、利用者が「使う」と宣言したものなので、そのブロブを聞くのは妥当。`zem init` の west.yml は必要な HAL だけを import するので、通常は質問が増えない。全モジュールを import している場合は、モジュールごとに聞く（まとめて 1 回ではない）。
- **取得済みの判定を同意の前に行う**（`blob_candidates`）: module.yml の `blobs` のファイルがすべてワークスペースにある、または zem が取得済みと記録している（ワークスペースのマーカー）モジュールは、候補に入れない（聞かない）。`--update` のときだけ全部を候補に入れ、再び聞く。
- **対話**: 標準入力と標準エラーが端末のときだけ、モジュールごとに `[y/N]`（既定は N）で聞く。モジュール名・説明・ライセンスファイルのパスを示す。dialoguer を使う。
- **非対話**: `zem sync --accept-blobs`（全部）、`--accept-blobs=hal_espressif,...`（プロジェクト名またはモジュール名で指定）。フラグが無く端末も無ければ、聞かず・取得せず、警告 1 行（取得しなかったモジュール名と対処）だけ。sync は失敗しない。
- 同意はその sync だけのもの。CI は `--accept-blobs` を毎回渡す。
- 取得済みのブロブを共有チェックアウトへ足す処理（`share_blobs`）は、取得の有無に関わらず、ブロブがワークスペースにあるモジュールに行う。

### 確認

- `decide`（同意の決定）と `blob_candidates`（候補の選択）を純関数にして単体テスト。非対話・フラグ無しでは `ensure_blobs` に何も渡らない。
- `--accept-blobs` の clap の読み取り（なし／単独／リスト）のテスト。

## 課題 4 段階 1: `boards` 配列

`[target] board = "x"` を `[target] boards = ["x"]` に変えた。中身が 1 つのときの挙動は変わらない。

### 決めたこと

- **空配列**はエラー（`[target].boards is empty`）。**重複**もエラー（前後の空白を除いて比べる）。どちらも `validate` が返す。
- **2 つ以上**は、形式としては読めるが `validate` が「まだ対応していない」と断る。段階 2 でこの検査を外す。
- **旧 `board` キー**は、serde の「unknown field `board`」に、`boards = ["x"]` に書き換える旨のヒントを付けて返す（位置付き）。移行コードは書かない。
- **state**: `.zem/state.json` の `target`（単数）を `targets`（TargetState のリスト、`[target].boards` と同じ順）に変えた。TargetState の中身（board / soc / arch / toolchains / board_roots）は変えない。スキーマを 2 → 3 にしたので、古い state は「再 sync が必要」になる。
  段階 2 は `targets` の要素を増やすだけで済む。ツールチェーンと board root は `ProjectState::toolchains()` / `board_roots()` が和集合（重複なし）で返す。
- **session / west config**: `Session::board()` を `single_board()`（宣言が 1 つのときだけ `Some`）に変えた。west config の `build.board` は `Some` のときだけ書く（宣言が 2 つ以上なら書かない: 段階 3 の方針を先取り。段階 1 では常に 1 つ）。doctor の flash 検査は `single_board()` が `None` なら飛ばす。
- sync plan は `boards: Vec<String>`（1 つなら表示は `board`、複数なら `boards`）。sync の Board ステップは、段階 1 では先頭の board だけを解決する。

## 課題 4 段階 2: 複数 board の解決

`[target] boards` に 2 つ以上書けるようにし、sync が宣言された全 board の環境を用意する。

### 決めたこと

- `validate` の「2 つ以上は未対応」を外した（空・重複の検査は残す）。
- **board ごとの解決**（`resolve_boards`）: 宣言順に、各 board を Zephyr のツリー・プロジェクトの `boards/`・モジュールの `board_root` から探す。1 つでも解決できなければ sync は失敗し、複数宣言のときは `cannot resolve board \`<board>\`` に元のエラーをぶら下げて、どの board かを示す。1 つだけのときは今までのエラーのまま。
- **ツールチェーンは和集合**（`sdk_toolchains`）: board の宣言順に各 board のツールチェーン、続けて `[sdk].toolchains`、重複なし。SDK にはこれを全部入れる。zem.lock の `SDK toolchains` はこの結合結果を比べる（1 つのときは従来と同じ文字列）。
- **state**: `targets` は board ごとに 1 要素（宣言順）。各要素の `toolchains` はその board のものに `[sdk].toolchains` を足したもの、`board_roots` はプロジェクトの board root（全 board 共通）。和集合は `ProjectState::toolchains()` / `board_roots()` が返す。
- **出力**: Board ステップは board ごとに 1 行（`✓ <board> (<soc> / <arch>)`、最後の行に所要時間）。HAL が west.yml に無い board は、board ごとに警告する（HAL は今までどおり west.yml が決める）。
- ブロブは board に依存しない（課題 3）ので変更なし。`zem west build -b <board>` の選択と `build.board` を書く条件（宣言が 1 つのときだけ）は段階 3 / 段階 1 で入れたとおり。

## 課題 4 段階 3: `-b` の検査

`zem west build` だけが対象。ほかの west コマンドには何もしない。

### 決めたこと

- **宣言が 1 つ**: 今までどおり。`-b` 無しで通り（west config の `build.board` が既定になる）、`-b` が宣言外ならエラー。
- **宣言が 2 つ以上**: west config に `build.board` を書かない（段階 1）。`-b` 無しなら、west に任せず zem が `BoardRequired`（宣言された board の一覧と `zem west build -b <board>` の例）で止める。
- **`-b` の読み取り**（`parse_build_args`）: `-b X` / `-bX` / `-b=X` / `--board X` / `--board=X`、argparse の省略形（`--bo` 以上）、store_true の短いフラグに続く形（`-nb X`）。複数あれば最後が勝つ（argparse と同じ）。`--` より後ろは CMake の引数なので見ない。`-h` / `--help` のときは検査しない。
- **突き合わせ**（`is_declared`）: `state.targets` の解決済みの名前と、名前・修飾子を前方一致で比べる（`esp32s3_devkitc` / `esp32s3_devkitc/esp32s3` / `esp32s3_devkitc/esp32s3/procpu` は同じ board、`/appcpu` は別。リビジョンは無視）。宣言外は `BoardNotDeclared`（宣言された board と「zem.toml の `[target] boards` に足して `zem sync`」の案内）。
- **既存のビルドディレクトリは `-b` 無しでよい**（指示からの追加）: 宣言が複数でも、対象のビルドディレクトリ（`-d` があればそれ、無ければ `<project>/build`）に `CMakeCache.txt` があれば、west がキャッシュから board を読むので `-b` を要求しない。再ビルド（`zem west build`、`-t menuconfig` など）のたびに `-b` を求められるのを避けるため。キャッシュの `BOARD` が宣言外（zem.toml から外した board など）なら `BoardNotDeclared` にする。
- **対象外**: `zem run` / `zem shell` / `zem env` を適用した素の `west`。任意のコマンドを実行する経路で、引数を解釈できない（`zem west update` が検査されないのと同じ）。
- board を切り替えたときの west のエラー（`Build directory targets board A, but board B was specified`）と `build.pristine` は、決定どおり zem は触らない。
- **見ないもの**: `--` の後ろの `-DBOARD=...`、環境変数 `BOARD`、`-h` の省略形（`--he`）。いずれも west / CMake 側の別経路で、宣言外の board を渡せてしまうが、zem は `-b` と既存キャッシュだけを検査する。

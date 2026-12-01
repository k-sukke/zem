# zem.toml の整理

> 経緯: west.yml 導入（[west-yml-design.md](west-yml-design.md)）の後、zem.toml は「west.yml からの環境の組み立てへの入力」だけにする方針になった。
> 最終形は `[target]` / `[sdk]` / `[python]` / `[env]` のみ。**ファイル形式の後方互換は不要**（移行コードは書かない）。
> 進め方は [multi-mcu-progress.md](multi-mcu-progress.md) と同じ: 段階ごとに PR を積み、各段階で USB 接続の XIAO ESP32C3 で確認する。

## 段階

| 段階 | 内容 | 状態 |
|---|---|---|
| 1 | `[build]` の削除、テンプレートの整理 | 実装済み |
| 2 | `[blobs]` の削除（同意は保存せず、sync が毎回聞く／`--accept-blobs`） | 実装済み |
| 3 | `[target] board` → `boards` 配列（段階 1: 名前だけ、段階 2: 複数 board の解決、段階 3: `-b` の検査） | 未着手 |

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

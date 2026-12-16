# `.zephyr-version` 方式（バージョンモード）の設計

> 状態: **方向は決定済み（2026-12-16）**。この文書は段階 0。実装は段階 1 から（進捗は [version-mode-progress.md](version-mode-progress.md)）。
> 前提: v0.5.0 のプロジェクトモード（[west-yml-design.md](west-yml-design.md)、[zem-toml-cleanup.md](zem-toml-cleanup.md)）と、
> SDK 1.x 対応（PR #42、未マージ）。この作業は #42 の上に積む（`store/sdk.rs` を大きく使うため）。
> **ファイル形式の後方互換は不要**（移行コードは書かない）。

---

## 1. 目的と背景

zem を「プロジェクトごとに zem.toml / zem.lock / west.yml を持つ」方式から、**rustup / nvm 型のバージョン管理**に作り替える。
プロジェクトに置くのは 1 行の `.zephyr-version` とアプリ本体だけにする。

```sh
zem list                         # インストールできる Zephyr のバージョン
zem use v4.2.0                   # このフォルダで使うバージョンを固定（.zephyr-version を書く）
zem west build -b xiao_esp32c3   # 足りない HAL / toolchain は確認してから取得
zem west flash
```

理由:

- Zephyr のリリースタグが 1 つ決まれば、zephyr のコミット、HAL のコミット（Zephyr の west.yml が SHA で固定している）、
  SDK のバージョン（ツリーの `SDK_VERSION`）が決まる。プロジェクトが持つべき情報は「どのバージョンか」だけで足りる。
- zem.toml と zem.lock がプロジェクトに増えることが、zem の「簡単さ」と合わない。
- アプリの設定はアプリ自身のファイル（`CMakeLists.txt`、`prj.conf`、`boards/*.overlay`）に書く。zem は環境だけを受け持つ
  （flash / monitor / debug は west と Zephyr の道具に任せる、という今の方針と同じ）。

## 2. 廃止するもの

- **zem.toml、zem.lock、プロジェクトの west.yml を読む方式（v0.5 のプロジェクトモード）をすべて廃止する。** 併存させない。
- `zem sync` を廃止する（`zem install` と `zem board add` が置き換える）。
- 移行コードは書かない。ただし、プロジェクトのルートを探す途中（§4）で `zem.toml` / `zem.lock` を見つけたら、
  「もう読まない。`zem use <ver>` で `.zephyr-version` を作る」と案内するエラーを出す（§4.3）。
- **独自の west.yml には対応しない**（フォークした HAL、社内モジュールの別リポジトリ、nRF Connect SDK のようなベンダー manifest）。
  - 社内モジュールは、アプリのリポジトリに入れて `CMakeLists.txt` の `list(APPEND ZEPHYR_EXTRA_MODULES ...)` で使ってもらう（README に書く）。
  - 将来の拡張の余地は残す: 内部では「バージョンから内部用の west.yml を作り、それを使う」形にする（§6.2）。
    ユーザーの west.yml を受け付けるようになったときも、この内部用 manifest を差し替えるだけで済む。
- `[env]` の設定（`isolation = "strict"`、`passthrough`、`set`）と `[python].requirements`、`[sdk]` / `[python]` のバージョン指定。
  **隔離そのもの（既定の denylist）は残す。** strict などの扱いは §11 で判断を仰ぐ。
- `build_tools = "host"`（ホストの cmake / ninja を使う設定）。cmake と ninja は常にバージョンの venv に入れる。
- `zem west build` の「宣言外の board を断る」検査（`BoardNotDeclared` / `BoardRequired`）。§7 の不足検出に置き換える。

## 3. `.zephyr-version`

- 中身は 1 行。前後の空白と末尾の改行は無視する。空行以外が 2 行以上あればエラー。**コメントは書けない**。
- 書けるのは次の 2 つだけ:
  - **リリースタグ**: `v` で始まり、`vX.Y.Z` または `vX.Y.Z-rcN` の形（`zem list --all` に出るもの）。
  - **40 桁の完全なコミット SHA**（16 進、小文字に正規化して比べる）。
- それ以外（ブランチ名 `main`、短い SHA、`4.2.0` のような `v` なし、`v4.2`）はエラー。
  エラーには `zem use <ver>` で正確な値を書けることを添える。
- ファイル名は zem 専用にしない（ほかのツールも読めるように `.zephyr-version`）。
- 同じ規則を環境変数 `ZEM_ZEPHYR_VERSION` と `~/.zem/version` にも当てはめる（読む場所が違うだけ）。
- 書くとき（`zem use`）は `<値>\n` の 1 行だけを書く。

> 補足: `~/.zem` はこの文書を通して `ZEM_HOME`（既定 `~/.zem`）のこと。

## 4. バージョンの決め方とプロジェクトのルート

### 4.1 優先順

1. 環境変数 `ZEM_ZEPHYR_VERSION`
2. カレントディレクトリ（`--project-dir` があればそれ）から上へ、ホームディレクトリの手前までたどって最初に見つかった `.zephyr-version`
   （今の `config::find_project_root` と同じ歩き方。ホームディレクトリそのものに `.zephyr-version` があればエラー: 今の `ProjectIsHome` と同じ理由で、
   プロジェクトのデータの置き場が `~/.zem` と紛らわしくなるため）
3. `~/.zem/version`（`zem use --global` が書く）

### 4.2 プロジェクトのルート

- `.zephyr-version` が見つかれば、それがあるディレクトリをルートにする（1 で決まった場合も、2 の探索でファイルが見つかればそれをルートにする）。
- 見つからず 1 か 3 で決まったときは、カレントディレクトリをルートにする。
- どれでも決まらなければ、`zem use <ver>` を案内してエラー。
- ルートは今と同じく正規化したパス（`platform::canonicalize`）で扱う。Windows の大文字小文字やシンボリックリンク越しの違いで、
  同じプロジェクトが別のルートにならないようにするため。

### 4.3 旧形式の検出

ルートを探す歩き方の中で、`.zephyr-version` より先に（同じディレクトリを含む）`zem.toml` か `zem.lock` が見つかったら、
`LegacyProject` エラーで止める。文面は「zem 0.6 は zem.toml / zem.lock を読まない。`zem use <ver>` で `.zephyr-version` を作り、
古いファイルを消す」。west.yml はアプリが別の目的で持っている可能性があるので、検出の対象にしない。

### 4.4 `zem current`

使われるバージョンと出どころを 1 行で出す。

```
v4.2.0 (/path/to/app/.zephyr-version)
v4.2.0 (ZEM_ZEPHYR_VERSION)
v4.2.0 (~/.zem/version)
```

インストールされていなければ、その旨と `zem install <ver>` を添える（エラーにはしない）。

## 5. コマンド

| コマンド | 動作 |
|---|---|
| `zem list` | `git ls-remote --tags` で Zephyr のタグを取得（`~/.zem/cache` に 1 日キャッシュ）。安定版（`vX.Y.Z`、rc なし）を新しい順に、インストール済みか・今のフォルダで使われているかの印つきで表示 |
| `zem list --all` / `--installed` | rc も含める / 手元にあるものだけ（`--installed` はネットワークに出ない。SHA のインストールもここに出る） |
| `zem use <ver>` | `4.2` → `v4.2.x` の最新、`v4.2.0` → そのまま、SHA → そのまま。**正確な値**を `.zephyr-version` に書く。未インストールならインストールする |
| `zem use --global <ver>` | `~/.zem/version` に書く |
| `zem install <ver>` | バージョンの環境を用意する（§6） |
| `zem uninstall <ver>` | 削除する。登録済みのプロジェクトが使っていれば一覧を示して断る（`--force` で削除） |
| `zem current` | 使われるバージョンと、その出どころ（§4.4） |
| `zem board add <board>... [--accept-blobs[=MODULE,...]]` | ボードに必要な HAL と toolchain を取得する（§7） |
| `zem board list` | 今のバージョンで、すぐにビルドできる（HAL と toolchain がそろった）ボード |
| `zem board list --all [検索語]` | そのバージョンの Zephyr にあるすべてのボードを検索し、ビルドできるかを表示 |
| `zem init` | アプリの雛形（今の hello world）と `.zephyr-version` を作る。バージョンは引数か対話で決める |
| `zem west` / `run` / `shell` / `env` | 今と同じ（環境の作り方だけ §8 で変わる） |
| `zem cache list` / `gc`、`zem doctor` | 新しい構成に合わせて直す（§9） |

- ボードの削除コマンドは作らない（環境は追加だけで育てる。片付けは `uninstall` / `cache gc`）。
- `zem west` は引数を west にそのまま渡す方針を守る。**`zem west` に zem 独自のフラグを足さない。**

### 5.1 バージョン指定の解釈（`use` / `install` / `uninstall` / `init`）

| 入力 | 解釈 |
|---|---|
| `4.2`、`v4.2` | タグ一覧のうち `v4.2.Z`（rc なし）の最新 |
| `4`、`v4` | `v4.Y.Z`（rc なし）の最新 |
| `4.2.0` | `v4.2.0`（`v` を補う。一覧に無ければエラー） |
| `v4.2.0`、`v4.3.0-rc1` | そのまま。一覧に無ければエラー |
| 40 桁の SHA | そのまま（存在の確認は `install` の `west update` に任せる） |
| `latest` | 最新の安定版 |
| それ以外 | エラー |

- 短い形（`4.2`）を解釈するにはタグ一覧が要る。キャッシュが新しければネットワークに出ない。
  ネットワークに出られず、キャッシュも無ければ、正確なタグを書くよう案内して止める。
- `uninstall` は短い形を受け付けない（消す対象を推測しない）。インストール済みの正確な値だけ。
- `zem use` はタグの存在を確かめてから書く。すでにインストール済みの値は、一覧を見ずに書く（オフラインで切り替えられるように）。

### 5.2 `zem list` の表示

```
  v4.3.0
* v4.2.1   installed
  v4.2.0   installed
  v4.1.0
  ...
```

- `*` は今のフォルダで使われる版（§4.1 の結果）。`installed` は `~/.zem/versions/<ver>/` が完成しているもの。
- タグ一覧は `ls-remote` の結果から `refs/tags/v*` を拾い、`^{}` の行を除く。並びはセマンティックバージョンの順（rc は正式版より前）。
- キャッシュは `~/.zem/cache/zephyr-tags.json`（取得時刻つき）。1 日より古ければ取り直し、取り直しに失敗したら古いキャッシュを
  警告つきで使う。

## 6. `~/.zem` の構成とバージョンの環境

### 6.1 構成

```
~/.zem/
├── version                 # zem use --global
├── versions/<tag or sha>/
│   ├── workspace/          # west init 済み。HAL は必要になったものだけ
│   │   ├── .west/
│   │   ├── manifest/west.yml   # 内部用 manifest（§6.2）
│   │   ├── zephyr/
│   │   └── modules/hal/...     # 取得したものだけ
│   ├── venv/               # このバージョン用の Python 環境（west 込み）
│   └── state.json          # 取得済みの HAL、toolchain、pip freeze の結果、SDK のバージョン
├── projects/<root のパスのハッシュ>/   # 今のプロジェクト直下の .zem/ の中身（§8）
├── sdk/<sdk version>/      # 今と同じ。複数バージョンで共有し、toolchain は足していく
├── tools/  python/  cache/ # 今と同じ
└── checkouts/              # 続けるかは §11
```

- **ワークスペースの鍵を「manifest のハッシュ」から「Zephyr のバージョン」に変える**（`home/keys.rs` の `WorkspaceKey`）。
  ディレクトリ名はバージョンの文字列そのもの（タグ `v4.2.0`、SHA は 40 桁）。どちらもファイル名に使える文字だけなので、ハッシュにしない。
- 今の `workspaces/`、`venvs/`（requirements の digest で共有していた venv）、`zephyr-index/` は使わなくなる。
  `cache gc` は、これらの古いディレクトリを「旧形式の残り」として消せるようにする（§9）。
- venv はバージョンごとに持つ。今は requirements が同じなら venv を共有していたが、「HAL を足すと pip のパッケージも足す」（§7）ため、
  バージョンをまたいで共有すると、片方への追加がもう片方を変えてしまう。ディスクは増える（1 つ数百 MB）が、`uninstall` / `gc` で片付く。

### 6.2 内部用 manifest

```yaml
manifest:
  remotes:
    - name: zephyrproject-rtos
      url-base: https://github.com/zephyrproject-rtos
  projects:
    - name: zephyr
      remote: zephyrproject-rtos
      revision: v4.2.0          # または SHA
      import:
        name-allowlist:         # 取得した HAL（§7.2）
          - hal_espressif
  self:
    path: manifest
```

- **HAL がまだ 1 つも無いときは `import` を書かない**（`west-commands: scripts/west-commands.yml` だけを書く）。
  west は空の `name-allowlist` を「絞り込みなし」と読み、Zephyr の全モジュールを import してしまうため
  （今の `manifest/template.rs` が `modules` が空のときに同じ扱いをしている理由）。
  指示では `import: name-allowlist: []` だったが、意図（何も取得しない）に合わせてこう変えた。
- 今の `manifest::template::render(revision, Some(modules))` をそのまま使える（allowlist つきの manifest を作る処理）。
- allowlist は state.json の「取得済みの HAL」から毎回作り直す（ファイルを手で書き換えない）。

### 6.3 `zem install <ver>`

1. 固定版の uv と Python（既定 3.12）で、west の入った venv を `versions/<ver>/venv/` に作る（`store/uv.rs`、`store/venv.rs`）
2. 内部用 manifest（allowlist は空）で `west init -l` / `west update`（`store/workspace.rs`。浅い取得と、拒否されたときの再試行は今と同じ）
3. Zephyr の `scripts/requirements*.txt` を venv に入れ、`pip freeze` の結果を `state.json` に記録する
4. cmake と ninja を venv に入れる（今の `build_tools = "venv"` と同じ）
5. ツリーの `SDK_VERSION` の SDK を用意する（minimal のみ。toolchain はまだ入れない。`store/sdk.rs`）

- 途中で失敗したら、`versions/<ver>/` は未完成のまま残す（state.json の `complete` が無い）。次の `install` は未完成の環境を
  消してから作り直す。`zem list --installed` や `zem west` は未完成の環境を「インストールされていない」と扱う。
- 2 回目以降の `install` は何もしない（「already installed」）。**環境は追加だけで育てる**ので、既存の HAL・パッケージ・toolchain を
  更新したり消したりしない。作り直したいときは `uninstall` してから `install`。

### 6.4 state.json（バージョンごと）

```json
{
  "schema": 1,
  "version": "v4.2.0",
  "zephyr_commit": "…",
  "sdk_version": "0.17.4",
  "python": "3.12",
  "hals": ["hal_espressif"],
  "toolchains": ["riscv64-zephyr-elf"],
  "blobs": ["hal_espressif"],
  "freeze": ["anytree==2.12.1", "..."],
  "complete": true
}
```

- 実際に何があるかはディスクを見れば分かるもの（HAL のディレクトリ、SDK の toolchain）も、state に記録する。
  `zem board list` を速くするためと、`doctor` が食い違いを見つけられるようにするため。食い違いはディスクを正とする。

### 6.5 ロック

- バージョン単位のファイルロック `version-<ver>`（`store::lock`）を、install、board add、uninstall のあいだ保持する。
  2 つの zem が同じバージョンに同時に HAL を足しても、片方はもう片方を待つ。
- 待ったあとは state を読み直し、もう足りているものは取得しない。
- `zem west` などの実行は、不足が無ければロックを取らない（ビルド中に `board add` が別のボードを足しても困らない: 追加だけなので）。
- SDK は今と同じく SDK のバージョン単位のロック（複数のバージョンが同じ SDK を共有するため）。

## 7. ボードの取得

### 7.1 ボードの決め方と、必要なものの求め方

- `zem west build` のとき、`-b`（解析は今の `cli/build_board.rs` の `parse_build_args` を流用）か、
  既存のビルドディレクトリ（`-d` があればそれ、無ければ `<root>/build`）の `CMakeCache.txt` の `BOARD` からボードを決める。
  どちらも無ければ何も検査せず west に任せる（west が「board が無い」と言う）。
- ボードから、今の board 解決（`board/`）で SoC、アーキテクチャ、toolchain、必要な HAL を求める。
  HAL の求め方は、v0.5 の `zem init` が west.yml の allowlist を決めていた処理（`ResolvedTarget::hal_modules`）を流用する。
  探す場所は、そのバージョンの Zephyr のツリーと、プロジェクトの `boards/`（今の board root と同じ）。
- **HAL の中にしかないボード**（HAL の `board_root` にあるもの）は、HAL を取得するまで見つけられない。v1 では対応しない
  （見つからなければ「このバージョンの Zephyr にそのボードは無い」と言い、`zem board list --all` を案内する）。

### 7.2 足りないものがあるとき

足りないもの = allowlist に無い HAL、SDK に無い toolchain、取得していない blob（ボードの HAL が module.yml で blob を持つもの）。

- **端末から実行したとき**（標準入力と標準エラーが端末）: 何が必要か（HAL 名、toolchain 名、blob のライセンスファイル）を示し、
  `[Y/n]` で**一度だけ**確認する。blob の同意もこの確認に含める。サイズは安く分かるなら表示し、分からなければ出さない
  （toolchain は release の sha256.sum と同じ場所から分かるなら出す。HAL は出さない）。
  `n` なら何もせず止める（終了コード 1）。
- **端末でないとき（CI）**: 取得せずにエラーで止め、実行すべきコマンド `zem board add <board> --accept-blobs` を表示する
  （blob が要らないボードでは `--accept-blobs` を付けない）。
- `zem board add` は同じ処理を確認なしで行う。blob は今の `--accept-blobs` と同じ扱い（無ければ端末で聞き、端末でなければ取得しない）。
  **同意は保存しない**。ただし、取得済みの blob は二度と聞かない（ディスクにあるため）。

例:

```
$ zem west build -b xiao_esp32c3
xiao_esp32c3 needs (Zephyr v4.2.0):
  HAL        hal_espressif
  toolchain  riscv64-zephyr-elf (≈ 120 MB)
  blobs      hal_espressif — license: modules/hal/espressif/zephyr/blobs/license.txt
Fetch them now? [Y/n]
```

### 7.3 取得の手順

1. 内部用 manifest の allowlist に HAL を足し、`west update <hal>` でその HAL だけ取得する
2. HAL の `zephyr/module.yml` の pip requirements を、**今の freeze 結果を制約にして** `uv pip install`
   （既存のパッケージを動かさない。衝突したら失敗させ、何が衝突したかを出す）。新しい freeze を記録する
3. 足りない toolchain を SDK に足す
4. blob を取得する（同意したモジュールだけ。`west blobs fetch <module>`）

- 取得したものは必ず 1 行ずつ表示する（`✓ HAL hal_espressif`、`✓ toolchain riscv64-zephyr-elf`、…）。
- ネットワークに出られないときは、何が足りないかを示して止める。
- 手順 2 で失敗したら、手順 1 で足した HAL は allowlist に残す（ワークスペースはもう更新済み）が、state の `hals` には入れない。
  次の実行でもう一度足りないと判定され、手順 2 からやり直す。

### 7.4 `zem board list`

- 既定: 今のバージョンで、すぐにビルドできる（HAL と toolchain がそろった）ボード。
  HAL を要しないボード（qemu など）は、toolchain がそろっていれば含める。
- `--all [検索語]`: そのバージョンの Zephyr のツリーにあるすべてのボード。検索語はボード名と、ベンダーのディレクトリ名（`boards/<vendor>/`）/ SoC 名への部分一致。
  各行に「ready」か、足りないもの（HAL / toolchain）を出す。
- どちらも、バージョンがインストールされていなければ `zem install` を案内して止める（ツリーが無いと読めないため）。

## 8. プロジェクトごとのデータと `zem west`

### 8.1 置き場

- 今のプロジェクト直下の `.zem/`（west-config、activate スクリプト、shell の rc、ログ、state.json）を
  **`~/.zem/projects/<root のパスのハッシュ>/` に移す**。プロジェクトに置くのは `.zephyr-version` だけになる。
- ハッシュは正規化したルートのパスから作る（`home/keys.rs` に `ProjectKey` を足す。ドメインタグつき）。
  ディレクトリの中に `root` ファイル（ルートのパス）を置き、`cache list` / `gc` が持ち主を分かるようにする。
- プロジェクトを移動・名前変更すると別のディレクトリになる。古いほうは `gc` が消す（§9）。中身はすべて作り直せるので困らない。
- `.gitignore` への `.zem/` の追記はやめる。`build/` は `zem init` の雛形の `.gitignore` に入れるだけにする（既存のアプリの `.gitignore` は触らない）。

### 8.2 west-config

書くもの（今と同じ）: `manifest.path` / `zephyr.base`（バージョンのワークスペース）、`build.dir-fmt`（`<root>/build`）、
`build.cmake-args` の `USER_CACHE_DIR`、`CMAKE_FIND_USE_PACKAGE_REGISTRY=OFF`、`BOARD_ROOT`。
**`build.board` は書かない**（宣言された board がなくなるため）。

「設定が変わったら CMake キャッシュを捨てる」処理（`Session::write_west_config`）は残す。バージョンを切り替えると
`zephyr.base` が変わるので、`<root>/build` のキャッシュは捨てる（今と同じ挙動）。

### 8.3 `Session` の作り直し

`Session::open(cwd)` がすることは次のとおりになる。

1. §4 でバージョンとルートを決める
2. `versions/<ver>/` が完成していなければ、`zem install <ver>` を案内して止める
   （`zem use` 以外で暗黙にインストールしない。`zem west` が数分ダウンロードを始めると驚くため）
3. プロジェクトのデータ（west-config、activate スクリプト）を書く（中身が同じなら書かない）
4. 登録簿に「このルートをこのバージョンで、いつ使ったか」を記録する（§9）
5. 環境（`EnvBuilder`）を、バージョンの venv、SDK、ワークスペースから作る

今の `session::check`（zem.toml / west.yml の内容ハッシュと state の比較による「sync し直して」）は廃止する。

> 未定: 2 の「暗黙にインストールしない」は、`zem west build` の不足検出（§7.2）と同じように、端末なら確認して install する案もある。
> 段階 4 で挙動を決めて記録する（ユーザーに見える挙動なので、決める前に聞く）。

### 8.4 `zem env` / activate

- `. .zem/activate.sh` の案内は `eval "$(zem env)"` に寄せる（README と `zem init` の出力）。
- activate スクリプトはプロジェクトのデータに残す（`zem shell` の rc が使うため）。場所は `zem env --path` で分かるようにする。

## 9. 登録簿、gc、doctor

### 9.1 登録簿（`store/registry.rs`）

```json
{ "schema": 2,
  "projects": { "<root>": { "version": "v4.2.0", "last_used": 1765843200 } } }
```

`Session::open` のたびに更新する（書き込みは中身が変わったとき、または `last_used` が 1 時間以上古いときだけ）。

### 9.2 `cache gc` で消してよいもの

- どの登録済みプロジェクト（ルートがまだ存在し、`.zephyr-version` がそのバージョンを指すもの）にも、`~/.zem/version` にも参照されていないバージョン
  - 環境変数 `ZEM_ZEPHYR_VERSION` だけで使っているバージョンは守れない。`gc` の出力でそれを注意する（`zem use --global` を勧める）。
- ルートがもう存在しないプロジェクトの `projects/<hash>/`（と登録簿の項目）
- どのインストール済みバージョンも使っていない SDK
- 旧形式の残り（`workspaces/`、`venvs/`、`zephyr-index/`、使っていなければ `checkouts/`）
- 今と同じ: ゴミ箱、作りかけのディレクトリ、ダウンロードの残り

`--dry-run` と、ロックを持つものを飛ばす挙動は今と同じ。

### 9.3 `cache list`

バージョンごとに、サイズ、HAL、toolchain、使っているプロジェクトを出す。SDK と、その他の共有物（Python、uv、ダウンロード）は今と同じ。

### 9.4 `doctor`

zem.toml の検査をやめ、次を見る。

- バージョンの解決（§4。どこから決まったか、値が正しいか、旧形式のファイルが無いか）
- バージョン環境の健全性（`complete`、venv の Python と west、ワークスペースの zephyr のコミットが期待どおりか、
  state の HAL と toolchain がディスクにあるか、SDK）
- ホストツール（今と同じ。git など）
- 書き込みの検査（`ZEM_HOME` とプロジェクトのデータの置き場）
- flash の検査（`doctor/flash.rs`）は、`<root>/build` があればそのボードで行う（今は宣言が 1 つのときだけだった）

## 10. 段階

[multi-mcu-progress.md](multi-mcu-progress.md)、[zem-toml-cleanup.md](zem-toml-cleanup.md) と同じく、段階ごとに PR を積む（前の段階のブランチの上）。
進捗・計画との差分・未解決事項は [version-mode-progress.md](version-mode-progress.md) に残す。

| 段階 | 内容 |
|---|---|
| 0 | この文書 |
| 1 | `.zephyr-version` の読み書きと探索、`ZEM_ZEPHYR_VERSION`、`~/.zem/version`、`zem use` / `current` / `list`（環境はまだ作らない。`use` はファイルを書くだけ） |
| 2 | `~/.zem/versions/<ver>/` と `zem install` / `uninstall`（`store/workspace.rs`、`venv.rs`、`sdk.rs`、`uv.rs` を流用）。`use` が未インストールならインストールする |
| 3 | `zem board add` / `list`、HAL・pip・toolchain・blob の追加取得 |
| 4 | プロジェクトのデータを `~/.zem/projects/` へ、`Session` の作り直し、`zem west` の不足検出と確認、`run` / `shell` / `env` |
| 5 | zem.toml / zem.lock / west.yml 方式と `zem sync` の削除、`zem init` の作り直し、gc と doctor、README（英語）と CHANGELOG、0.6.0 |

- 段階 1〜3 のあいだは、旧方式（`zem sync` / `zem west` の zem.toml 経路）を壊さない。新しいコマンドは足すだけにする。
  段階 4 で `zem west` などが新方式に切り替わり、段階 5 で旧方式のコードを消す。
- 各段階で `cargo fmt`、`cargo clippy`、`cargo test`（`tests/cli.rs`、`tests/e2e.rs` を含む）と `scripts/check-platform-boundary.sh` が通ること。
  偽の Zephyr ツリー（`src/board/fixtures.rs`）とテストの書き方は既存のものに合わせる。
- 実機確認はユーザーが行う（USB 接続の XIAO ESP32C3、macOS / Windows 11 on ARM / Ubuntu 24.04）。段階 3・4・5 の終わりで手順を示して依頼する。

## 11. 判断を仰ぐこと

実装中に出てきたら止めて聞く。今の時点で分かっているもの:

| 項目 | 選択肢 | 提案 |
|---|---|---|
| `[env]` の strict 隔離・passthrough・追加の環境変数 | 廃止 / 環境変数で指定 / `~/.zem/config.toml` | **廃止**（段階 5）。既定の denylist による隔離は残す。要望が出たら `~/.zem/config.toml` で戻す |
| `zem list` で LTS を区別するか | しない / 一覧を zem に埋め込む / Zephyr の文書から取る | **しない**（v1）。LTS は数年に 1 つで、埋め込みは保守が要る |
| `checkouts/` の共有を続けるか | 続ける / やめる | **やめる**。バージョンごとに zephyr は 1 つで、HAL は必要なものだけになるので、重複は「バージョンをまたいだ同じ HAL のコミット」だけ。ハードリンクの複製の複雑さに見合わない |
| `zem west` などで、バージョンが未インストールのとき | 案内して止める / 端末なら確認して install | §8.3 の未定。段階 4 で聞く |
| HAL の中にしかないボード | 対応しない / HAL を全部見に行く | v1 は対応しない（§7.1） |

# プロジェクトの west.yml と併用する設計

> 状態: **承認済み（2026-11-29）。ステップ 1〜4 を実装済み（PR は §7）**（§6 に、実装で設計から変えた点を記録）
> 作成: 2026-11-29。対象: v0.3.4 の次
> 前提: 既存の `zem.toml` / `zem.lock` / `state.json` との互換性は持たない。移行コードも書かない
> 制約: 2026-12-09 の Zephyr meetup が終わるまで main は変えない。デモ環境（Homebrew の zem v0.3.4 と既存の `~/.zem`）には触れない

---

## 1. 目的

今の zem は `zem.toml` から `west.yml` を生成し、`~/.zem/workspaces/<zephyr url+revision>/manifest/` に隠している。
そのため、自社の private モジュールや HAL の fork を使えない。T2 構成の `west.yml` をすでに持つチームは zem を採用できない。

方針を次のように変える。

- **ソース（Zephyr 本体、モジュール、private リポジトリ、HAL の fork）はプロジェクトの `west.yml` が決める。** 正は 1 つで、zem.toml にはソースを書かない。
- **zem は `west.yml` が扱わない層だけを担当する。** 具体的には SDK とツールチェーン、Python、blob、ホストからの隔離、それらをまとめたロック、プロジェクト専用の west 設定、ホストツールの確認。

## 2. 決定事項

### 2.1 プロジェクトの構成

```
my-app/
├── west.yml        # 必須。置き場所はルートに固定（設定項目にしない）
├── zem.toml        # 必須
├── zem.lock        # sync が書く。コミットする
├── boards/         # 任意。自作ボード
├── CMakeLists.txt
├── prj.conf
└── src/main.c
```

### 2.2 `zem.toml`

west.yml で書けないことだけを書く。

```toml
[target]
board = "xiao_esp32c3"            # 必須

[blobs]
accept = ["hal_espressif"]        # ライセンスに同意するモジュールを個別に指定

# 以下は省略可（書かなければ既定値）
[python]
version = "3.12"
requirements = ["requirements.txt"]   # プロジェクト独自の requirements ファイル（zem.toml からの相対パス）
build_tools = "venv"                  # "venv"（cmake と ninja を venv に入れる）| "host"

[sdk]
version = "auto"                      # zephyr/SDK_VERSION に従う
toolchains = []                       # ボードから決まる分に追加するもの

[env]
isolation = "denylist"                # | "strict"
passthrough = []
set = {}

[build]
dir = "build"
cmake_args = []
```

- **なくすもの**: `schema`、`[project]`、`[zephyr]`、`[modules]`、`[target].arch`、`[target].board_roots`、`[blobs].accept_licenses`、`[python].extra_requirements`
  - `[project].name` は使い道がほぼない（表示用のみ）ため、ディレクトリ名で代用する。
  - `[target].arch` は、ツリーから決まらないボードを助けるための逃げ道だった。今後は、自作ボードに twister の yaml を書いてもらう（エラー文言もそう案内する）。
  - `[target].board_roots` は、モジュールの `board_root` に役割を移す（§2.5）。プロジェクト外のボード定義は、`zephyr/module.yml` を持つリポジトリにして west.yml に載せる。
  - `extra_requirements`（パッケージ名の列）は、`requirements`（ファイルの列）に置き換える。
- **改名**: `install_cmake_ninja`（bool）→ `build_tools = "venv" | "host"`
- **検証**: `[blobs].accept` の各名前について、west.yml を解決した結果に存在し、かつ `module.yml` に `blobs:` を持つモジュールでなければエラーにする（sync 時）。
- `deny_unknown_fields` は今どおり有効にする。旧形式の `zem.toml` は「unknown field `zephyr`」などのエラーになるので、その場合は「v0.4 で形式が変わった。`zem init --force` で作り直す」とヒントを出す（移行コードは書かない）。

### 2.3 `zem init`

`zem.toml`、hello world（`CMakeLists.txt`、`prj.conf`、`src/main.c`）、最小の `west.yml` を書き出す。

```yaml
manifest:
  remotes:
    - name: zephyrproject-rtos
      url-base: https://github.com/zephyrproject-rtos
  projects:
    - name: zephyr
      remote: zephyrproject-rtos
      revision: v4.2.0
      import:
        name-allowlist: [hal_espressif]
```

- `name-allowlist` に入れる HAL は、Zephyr のツリーでボードを解決して決める（今の sync と同じ `board_yml::resolve` → ベンダープロファイルの `hal_modules`、アーキテクチャのモジュール）。
  - init の時点ではツリーがないので、**Zephyr を浅い部分クローン**で取得する。`git fetch --depth 1 --filter=blob:none origin <rev>`（ブランチ、タグ、SHA のどれでもよい）のあと、`git sparse-checkout set --no-cone` で `/west.yml`、`boards/**/*.{yml,yaml}`、`soc/**/*.{yml,yaml}` だけを取り出す（v4.2.0 で約 17 MB）。
  - 取得先は `~/.zem/cache/zephyr-index/<rev のハッシュ>/` とし、同じリビジョンの init では使い回す。`zem cache gc` の対象に入れる。
  - ネットワークに出られない場合や、ボードがツリーで見つからない場合（プロジェクトの `boards/` にしかない自作ボードなど）は、警告を出したうえで、zephyr の `import` を書かない west.yml（Zephyr 本体だけ。ステップ 2 から `west-commands` も書く。§6）を書き出す。
    HAL を足す場所は、コメントで示す。sync は §2.4 の警告で HAL の不足を知らせる。
    ※ west は空の allowlist を「絞り込みなし」と扱い、全モジュールを取ってしまう。そのため、`name-allowlist: []` は書かない。
- **既に `west.yml` があるディレクトリ**（既存の T2 プロジェクトに zem を入れる場合）では、`west.yml` を上書きしない。`zem.toml` だけを書き、hello world も既存のファイルがあれば書かない。`--force` は `zem.toml` だけを対象にする（west.yml は決して上書きしない）。
- `--feature` は廃止する（モジュールの追加は west.yml の `name-allowlist` を編集する）。`--zephyr-version` は west.yml の `revision` に書く値として残す。
- `--offline` を足す。ボードの検索を行わず、import のない west.yml を書く（テストと、ネットワークのない環境のため）。
- `--name` は hello world の CMake のプロジェクト名にだけ使う。

### 2.4 ボードの HAL の自動追加をやめる

sync はボードを解決したあと、ベンダーの `hal_modules` とアーキテクチャのモジュール（`cmsis_6` など）のうち、
**`zephyr/west.yml` に存在するのに解決結果に含まれないもの**を警告する。west.yml には手を入れない。

```
warning: board xiao_esp32c3 usually needs hal_espressif, which west.yml does not include
  add it to `import: name-allowlist:` of the zephyr project in west.yml
```

### 2.5 sync

1. **west.yml を読む**（§3.1 の制約を検証）。
2. **リビジョンを固定する**（§3.2）。トップレベルの各プロジェクトのうち、ブランチ名で書かれたものを SHA に置き換えた「固定済み manifest」を作る。
3. **workspace の鍵を決める**。固定済み manifest を正規化（YAML → キーをソートした JSON）してハッシュし、`~/.zem/workspaces/ws-<16 桁>/` とする。中身が同じ manifest どうしだけが workspace を共有する。
4. **workspace を作る**（無ければ）。`manifest/west.yml` に固定済み manifest を書き、`west init -l manifest` → `west update --narrow -o=--depth=1`。
   そのあと `west manifest --freeze --active-only` の出力で `manifest/west.yml` を置き換える（§3.2）。
   **既存の workspace を別の manifest で `west update` しない**（`zem sync --update` は固定し直すので、別の鍵になる。同じ鍵のままなら、チェックアウトの修復のためだけに同じ manifest で update をかけ直す。§6）。今の「Zephyr のリビジョンごとに作り、モジュールを足していき、`project-filter` で絞る」仕組みはなくす。
5. **ボードを解決する**。探す場所は Zephyr のツリー、プロジェクトの `boards/`、各モジュールの `board_root`。
   - モジュールの `board_root` は、`zephyr/module.yml`（または `.yaml`）の `build.settings.board_root` から読む（モジュールのディレクトリからの相対パス）。今は未対応なので対応する。
   - `west build` には、プロジェクトの `boards/` だけを `BOARD_ROOT` で渡す。モジュールの `board_root` は Zephyr のビルドが自分で拾う。
   - モジュールの `soc_root` にある独自 SoC は、ベンダー判定（`soc/<dir>`）の対象外で v1 では未対応。エラー文言で案内する。
6. **Python**。Zephyr の requirements に加えて、各モジュールの `module.yml` の `package-managers.pip.requirement-files` と、`[python].requirements` を入れる。
7. **SDK**。`SDK_VERSION`（または `[sdk].version`）に従い、ボードのツールチェーンと `[sdk].toolchains` だけを入れる。
8. **blob**。`[blobs].accept` に書いたモジュールだけを `west blobs fetch <name> --auto-accept` で取得する。ボードのベンダーが blob を要するモジュール（`blob_modules`）が `accept` にない場合は警告する。
9. **project の状態を書く**。`zem.lock`、`state.json`、`.zem/west-config`、activate スクリプト、レジストリ。

### 2.6 `zem.lock` v2

```toml
# Generated by `zem sync`. Commit this file; do not edit it by hand.

version = 2

[manifest]
sha256 = "…"                 # プロジェクトの west.yml のバイト列の sha256

[[projects]]
name = "zephyr"
url = "https://github.com/zephyrproject-rtos/zephyr"
commit = "…"

[[projects]]
name = "hal_espressif"
url = "https://github.com/zephyrproject-rtos/hal_espressif"
commit = "…"

[sdk]
version = "0.17.4"
toolchains = ["riscv64-zephyr-elf"]

[python]
version = "3.12"
packages = ["west==1.5.0", "…"]
```

- `projects` は、解決した manifest の有効なプロジェクトすべて（`zephyr` を含む）を名前順に並べる。
- `--locked` の意味は「**west.yml を解決した結果がロックと一致すること**」。つまり、west.yml の sha256、プロジェクト一覧（name・url・commit）、SDK、Python のすべてが一致しなければエラーにする。
- `--locked` でない sync も、west.yml の sha256 がロックと同じなら、ロックの commit を使ってブランチを固定する（ネットワークに出ずに再現する。§3.2）。

### 2.7 `state.json`

- 設定ハッシュは `zem.toml` と `west.yml` の両方のバイト列から作る。
- どちらかが変わっていたら、`zem west` / `run` / `shell` / `env` は止まって `zem sync` を促す（今の zem.toml と同じ扱い）。
- `modules` には、解決した有効なプロジェクトすべて（名前 → パス）を記録する。project-filter がなくなるので、workspace のプロジェクト＝このプロジェクトのモジュールになる。

### 2.8 プロジェクトの west 設定（`.zem/west-config`）

`WEST_CONFIG_LOCAL` で使う点は今と同じ。`[manifest] path = manifest`、`file = west.yml` は残し、`project-filter` はなくす。

### 2.9 T3 構成

ローカルの west.yml から会社の manifest リポジトリを `import` すれば表せる。zem 側に特別な設定は設けない。

```yaml
manifest:
  projects:
    - name: company-manifest
      url: git@github.com:acme/zephyr-manifest
      revision: main
      import: true
```

### 2.10 git の認証

git の認証に必要な環境変数は、strict モードでも通す。

- Unix / Windows 共通: `SSH_AUTH_SOCK`（Unix はすでに許可済み）、`GIT_SSH`、`GIT_SSH_COMMAND`、`GIT_ASKPASS`、`SSH_ASKPASS`、`SSH_ASKPASS_REQUIRE`、`GIT_TERMINAL_PROMPT`、`GCM_*`（Git Credential Manager）
- `HOME` / `USERPROFILE` はすでに許可済みなので、`~/.ssh` と `~/.gitconfig`（credential helper、`url.<base>.insteadOf`）はそのまま効く。
- `GIT_CONFIG_GLOBAL` / `GIT_CONFIG_*` は、ユーザーの git 設定を差し替えるために使われることがあるため通す。`GIT_DIR` や `GIT_WORK_TREE` は west の動作を壊すため、sync と `zem west` では除外する（`zem run` などでは残す。§6）。

## 3. 未決事項の調査結果と決定案

調査には west v1.5.0 を使い、ローカルの git リポジトリ（`file://`）で挙動を確かめた。

### 3.1 workspace の置き場所と self-import

**west の前提**: manifest リポジトリ（`manifest.path`）が workspace（topdir）の中にあること。

**比べた案**:

| 案 | 内容 | 結果 |
|---|---|---|
| A. プロジェクトの親を topdir にする（本来の T2） | `my-app/../.west/` | プロジェクトの外を汚し、共有もできない。不採用 |
| B. `~/.zem/workspaces/<hash>/manifest` をプロジェクトへの symlink にする | self-import と `west-commands` がそのまま動く | 同じハッシュの別プロジェクトと共有したとき、symlink がどちらか一方を指してしまう。Windows では symlink に権限が要る。不採用 |
| **C. 単一ファイルの west.yml を `~/.zem` 側にコピーする** | `manifest/` は git リポジトリでなくてよい（今の zem と同じ。`west init -l` は通る） | **採用** |

**C の制約（v1）**:

- **`self.import`（self-import、submanifest）はエラーにする。** 「v1 は未対応。参照先のファイルを別のリポジトリに置き、プロジェクトとして `import` する」と案内する。
  理由: コピーした west.yml からは、リポジトリ内の別ファイルが見えない。参照先もコピーする方法はあるが、ディレクトリ指定や `file:` 指定などの書き方が多く、ハッシュにも含める必要がある。完全対応はスコープ外とする。
- **`self.west-commands` は警告して無視する。** 拡張コマンドのスクリプトはリポジトリ内にあり、コピーした manifest からは参照できない。
  確かめたところ、指定先が存在しなくても west はエラーにしない（`west help` も通常どおり動く）。そのため、凍結した manifest からは `west-commands` を削る。
- **`self.path` は無視する**（常に `manifest` に書く）。
- **`zephyr` という名前のプロジェクトがなく、`import:` もない west.yml はエラーにする**（ZEPHYR_BASE が決まらないため。import がある場合は T3 として受け付け、解決した結果に `zephyr` がなければ sync の途中でエラーにする）。

### 3.2 リビジョンの固定（`west manifest --freeze` 相当）と workspace の鍵

**調べたこと**:
- `west manifest --freeze` は、import を展開した**平らな**プロジェクト一覧を、リビジョンを SHA にして出力する。ただし、すべてのプロジェクトがクローン済みでなければ失敗する。
  つまり、freeze の結果を、クローンする前の workspace の鍵には使えない。
- group-filter で無効になったプロジェクトがあると `--freeze` は「uncloned」で失敗するが、`--active-only` を付ければ通る。
- `--narrow -o=--depth=1` で、ブランチの先端ではない SHA も取得できた（`file://`。protocol v2）。GitHub でも取得できる（今の zem もこの方法で動いている）。

**決定案（二段階で固定する）**:

1. **トップレベルの固定**（クローンの前）: プロジェクトの west.yml にある各プロジェクトについて、URL（`url`、または `remote` の `url-base` と `repo-path`/`name`）とリビジョン（`revision`、`defaults.revision`、どちらもなければ west の既定値 `master`）を求める。
   - 40 桁の SHA → そのまま使う。
   - それ以外で、`zem.lock` の `manifest.sha256` が west.yml と一致する → ロックにある同じ名前の commit で置き換える（ネットワークに出ない）。
   - それ以外 → `git ls-remote <url> refs/heads/<rev> refs/tags/<rev> refs/tags/<rev>^{}` を実行し、**ブランチもタグも** SHA に置き換える（注釈付きタグは `^{}` の指すコミット）。
     タグを残すと、ロックのあるプロジェクト（ロックの commit で置き換える）とないプロジェクト（タグのまま）とで鍵が変わり、同じ中身なのに workspace を共有できなくなるため、すべて SHA にそろえる。
   - `zem sync --update` はロックを使わず、必ず ls-remote する。
   - 書き換えは YAML の値（`serde_yaml_ng::Value`）に対して行う。知らないキー（`groups`、`userdata`、`submodules`、`clone-depth` など）は、そのまま残す。
2. **鍵**: 固定済み manifest を正規化（キーをソートした JSON）し、`"zem-workspace-v2"`、固定済み manifest、ロックの上書き一覧（次の 3.）を連結したものの sha256 の先頭 16 桁を鍵にする。コメントや書式だけが違う west.yml どうしも共有できる。
3. **全体の固定**（クローンの後）: `west manifest --freeze --active-only` の結果で `manifest/west.yml` を置き換える。
   これで workspace の中身は SHA で完全に決まり、import 先の manifest がブランチを指していても、あとから動かない。
   さらに、west.yml の sha256 がロックと一致する場合は、凍結した一覧のうちロックと名前と URL が一致するプロジェクトの commit をロックの値に置き換え、変わったものがあればもう一度 `west update` する。
   これにより、import 先がブランチを指している場合も、ロックどおりに再現できる。

**残る注意点**: 同じ west.yml でもロックのないプロジェクトどうしでは、import 先のブランチの位置は、最初にその workspace を作った時点のものになる（以降は固定）。Zephyr 本体の west.yml はすべて SHA かタグなので、通常の構成では問題にならない。

### 3.3 共有 workspace での `west update` の直打ち

`zem west update`（と `zem west init`）は **zem が止める**:

```
error: `west update` is managed by zem
  edit west.yml and run `zem sync` (or `zem sync --update` to move branches forward)
```

理由:
- workspace の `manifest/west.yml` は凍結済みなので、`west update` は通常は何も起こさない。しかし、`--rebase` や `-k` などのオプションを付けると、共有している他のプロジェクトのチェックアウトを変えてしまう。
- プロジェクトの west.yml を書き換えたあとの `west update` は、そもそも設定ハッシュの不一致で止まる（§2.7）。そのため、利用者が期待する「west.yml の変更を反映する」には、どの道 sync が必要になる。

zem を通さない素の `west` は、zem の workspace を知らないので、対策は要らない。
モジュールを編集しながら開発したい場合は、共有 workspace のチェックアウトを直接いじらず、プロジェクト内に置いて `ZEPHYR_EXTRA_MODULES`（`[build].cmake_args`）で渡すよう README で案内する。
共有 workspace のチェックアウトを変更すると、同じ workspace を使う他のプロジェクトにも影響する。そのことも README に明記する。

### 3.4 浅い取得

- 既定は今と同じ `west update --narrow -o=--depth=1`。凍結後はすべて SHA なので、`--narrow` で必要なコミットだけを取る。
- 浅い SHA 取得を拒否するサーバー（ステップ 1 で実装）（`uploadpack.allowReachableSHA1InWant` が無効な自前の git サーバーなど）では、エラーになったら一度だけ `--narrow` と depth を外した `west update` で再試行する（west がブランチとタグをすべて取得し、その中から SHA を探す）。
- west.yml に `clone-depth` が書かれていれば、west がそれに従う（zem は手を出さない）。
- 浅い取得をやめる設定（`[sync].shallow = false` など）は、v1 では設けない。要望が出たら足す。

### 3.5 Python の既定バージョン

**3.12 のままにする。** 理由は次のとおり。
- uv が Python を用意するので、ホストに入っている Python の版には左右されない。
- Zephyr 4.x の最低要件（3.10）を満たしている。
- 3.13 以降では、`pyocd` の依存などで wheel が揃っていないものが残る可能性がある。3.12 は、v0.3.x の実機確認で動作を確かめた実績がある。

## 4. 懸念

1. **ディスク使用量**: 中身が違う manifest ごとに、workspace を丸ごと持つ（Zephyr は浅い取得でも数百 MB）。west.yml にモジュールを 1 つ足すだけで、Zephyr ごと取得し直すことになる。
   v1 はこれを受け入れる（git オブジェクトの共有はスコープ外）。将来の候補は、west の `--name-cache`（既存の workspace から `git clone` する。初回のセットアップでしか使わず、あとに依存を残さない）。
   `zem cache gc` が、どのプロジェクトからも参照されない workspace を消すことが前提になる。
   → プロジェクト単位でチェックアウトを共有する設計を [checkout-sharing-design.md](checkout-sharing-design.md) で検討中。
2. **ls-remote の分のネットワーク**: ロックがないか、west.yml が変わったときは、ブランチやタグのプロジェクトごとに ls-remote する。private リポジトリでは、ここで初めて認証エラーが出ることがある。エラー文言で、どのプロジェクトの URL かを示す。
3. **west のバージョン**: `--active-only` は west 1.4.0 で入った（1.2.0、1.3.0 にはない。確認済み）。共有の west venv には `west>=1.4` を入れる。
4. **プロジェクトの名前の衝突**: 2 つのプロジェクトが同じ鍵になるのは中身が同じときだけなので、名前の衝突は起こらない（今の project-filter 方式の問題は解消する）。
5. **meetup のデモ**: 開発中のバイナリは `target/debug/zem` だけを使い、テストでは必ず `ZEM_HOME` をスクラッチのディレクトリに向ける。`cargo install` はしない。

## 5. 実装のステップ（stacked PR）

各ステップで `cargo fmt` / `cargo clippy` / `cargo test` と、XIAO ESP32C3 での実機確認（`zem init` → `sync` → `zem west build` → `zem west flash` → `Hello World! xiao_esp32c3/esp32c3`）を行う。
ブランチは `west-yml/<n>-<name>` とし、base は前のステップのブランチにする。

| # | ブランチ | 内容 | 追加の実機確認 |
|---|---|---|---|
| 0 | `west-yml/design` | この設計メモ | — |
| 1 | `west-yml/1-core` | 新しい `zem.toml`（`[blobs].accept`、`build_tools`、`requirements`、`[sdk].toolchains`）と旧形式のヒント。west.yml の読み込みと検証（§3.1）、ブランチとタグの固定、正規化、鍵（§3.2）。`WorkspaceStore` の作り直し（凍結、ロックによる上書き、浅い取得の再試行、project-filter の削除）。`zem.lock` v2、`state.json` のハッシュに west.yml を追加、`--locked` の新しい定義。HAL と blob の警告（§2.4）。`[blobs].accept` の取得（名前が解決結果にあるかだけ確認）。`zem init` が west.yml を書く（HAL は Zephyr のボード情報を部分取得して解決）。README と CHANGELOG | ブランチを指す会社 manifest の import（T3 相当、ローカルの git リポジトリ）、ロックで import 先を古いコミットに固定する経路、`--locked` の一致と不一致、コメントだけの変更で workspace を共有すること |
| 2 | `west-yml/2-modules` | モジュールの `board_root` によるボードの解決、`module.yml` の pip requirements | ローカルに作った private 相当のリポジトリ（`zephyr/module.yml`、`board_root`、requirements を持つ）を west.yml に追加。`hal_espressif` を fork 相当のローカルリポジトリに差し替え |
| 3 | `west-yml/3-guards` | `[blobs].accept` が `module.yml` の `blobs:` を持つかの検証、`zem west update` / `init` の阻止、git 認証の環境変数（strict モード） | strict モードで SSH の private リポジトリ相当（`GIT_SSH_COMMAND`）を取得 |
| 4 | `west-yml/4-cleanup` | `zem cache gc` / `list` と `zem doctor` の追従（zephyr-index キャッシュ）、残りの文書 | gc で古い workspace と index が消えること |

各 PR の本文には、テスト計画と実機での結果を書く。レビューは、差分とリポジトリだけを渡した中立な子セッションに依頼する。
マージとリリースは、ユーザーの指示があるまで行わない。

## 6. 実装で設計から変えた点

- **タグも SHA に固定する**（§3.2）。設計案ではタグ名を残す予定だったが、ロックの有無で鍵が変わってしまうため。
- **`[python].requirements` はステップ 1 で実装した**（venv の鍵に、ファイルの中身のハッシュを含める）。
- **ロックで import 先を上書きする経路**は、まず固定済み manifest の鍵で workspace を作り（なければ）、凍結した一覧とロックを比べ、違うプロジェクトがあれば「固定済み manifest＋上書き一覧」の鍵で別の workspace を凍結済み manifest から作る。
  既存の workspace の中身は決して書き換えない。この経路では workspace を 2 つ作ることがあるが、import 先がブランチを指し、かつロックが古い場合に限られる。
- `zem sync --update` は、鍵が変わらなければ（すべて SHA の west.yml）、既存の workspace に `west update` をかけ直す（チェックアウトの修復）。manifest は変えない。
- sync のステップは 8 つになった（「Resolve west.yml」を追加）。
- **レビューを受けて直した点**（中立な子セッションのレビュー）:
  - ロックで import 先を上書きした場合、元の workspace（凍結した manifest を読むために要る）も `state.json` と `projects.json` に `base_workspace` として記録し、`zem cache gc` が消さないようにした。
  - `zem sync --update` が import 先のブランチを動かさなかった。workspace に固定済み manifest（`manifest/pinned.yml`）も残し、`--update` では `west manifest --resolve` でそこからブランチのプロジェクトを洗い出して ls-remote し、動いていれば上書きと同じ仕組みで派生した workspace を作るようにした。
  - 同じ名前のブランチとタグがあるとき、git と同じくタグを優先するようにした。`refs/tags/...` と書かれたリビジョンも、指すコミットに解決する。
  - `zem.lock` の west.yml の sha256 は、改行を LF にそろえ BOM を除いてから計算する（Windows の `core.autocrlf` で一致しなくなるのを防ぐ）。
  - west.yml 自身の `group-filter` で無効になるプロジェクトは、リビジョンを解決しない。短縮した SHA は「40 桁で書く」と案内する。
  - `--locked` の不一致は、項目ごとに名前を出す（SDK のツールチェーンは SDK を入れる前に確かめる）。
  - `url-base` のない remote、west.yml があるときの `--zephyr-version`（無視する旨を警告）、ブランチを指す init 用のボード情報（毎回取り直す）。
- **ステップ 2 で足した点**:
  - import のない `zephyr` プロジェクトには、Zephyr の拡張コマンド（`west build` / `flash` / `blobs`）がない。west.yml を書いてみて分かった。`west-commands: scripts/west-commands.yml` も import もない場合は、sync の前にエラーにする。`zem init --offline` の west.yml には `west-commands` を書く（あとで import を足しても、west は重複を問題にしないことを確認済み）。
  - モジュールの `board_root` で見つかったボードは、`BOARD_ROOT` には渡さない（Zephyr が自分でモジュールから拾う）。`boards/` のない `board_root` は無視する（Zephyr と同じ）。
  - モジュールの pip requirements は、プロジェクト名の順で入れ、中身を venv の鍵に含める。
- **v1 の制約（CodeRabbit の指摘から）**: ロックで上書きする import 先のプロジェクトが、それ自身も `import:` を持ち、しかもロックのコミットと現在のコミットとで import する中身が違う場合（多段の import がブランチを指す構成）、凍結後にリビジョンを差し替えても、ロック時点の import の結果は再現できない。
  この場合、`--locked` はプロジェクト一覧の不一致としてエラーになる（黙って違うものを使うことはない）。`--locked` を付けない sync は、解決した結果でロックを更新する（`updated zem.lock` と表示される）。多段の import をロックどおりに解決するには、import の解決中にリビジョンを差し替える必要があり、v1 のスコープ外とする。
- **ステップ 3 で決めた点**:
  - `[blobs].accept` にはプロジェクト名を書くが、`west blobs fetch` には module.yml の `name:`（モジュール名）を渡す。fork で名前が変わっても動くようにするため。
  - `zem west update` / `init` の判定は、west の全体オプション（`-v`、`-z <path>` など）を飛ばした最初の引数で行う。`zem run west update` は止めない（`zem run` は任意のコマンドを渡すためのもので、中身を解釈しない）。
  - git の認証の変数は、strict の許可リストに OS を問わず入れる。`GIT_DIR` など、別のリポジトリを指させる変数は、zem や west が workspace で git を動かすとき（sync と `zem west`）だけ除く（`[env].passthrough` にあれば残す）。`zem run` / `shell` / activate では残す（git のフックから zem 経由でツールを動かす場合に、`GIT_INDEX_FILE` が要るため。レビューの指摘）。
- **ステップ 4 で決めた点**: `zem init` 用のボード情報（`~/.zem/cache/zephyr-index/`）は、どのプロジェクトも使い続けないので、`zem cache gc` で消す（次の init で取り直す。v4.2.0 で約 17 MB）。`zem cache list` には、ハッシュではなく `zephyr <revision>` の名前で出す。`zem doctor` は west.yml の行（Zephyr のリビジョンと、列挙されたプロジェクトの数）を出し、west.yml がなければそう言う。

## 7. PR と再開の手順

すべて未マージ。2026-12-09 の meetup が終わり、ユーザーの指示があるまでマージもリリースもしない。

| PR | ブランチ | base | 内容 |
|---|---|---|---|
| #24 | `west-yml/design` | `main` | この設計メモ |
| #25 | `west-yml/1-core` | #24 | west.yml の読み込み、固定、workspace、`zem.lock` v2、`zem init` |
| #26 | `west-yml/2-modules` | #25 | モジュールの `board_root` と pip requirements、zephyr の `west-commands` の確認 |
| #27 | `west-yml/3-guards` | #26 | `[blobs].accept` の検証、`zem west update` の阻止、strict での git 認証 |
| #28 | `west-yml/4-cleanup` | #27 | `zem cache` と `zem doctor` の追従、文書 |

**マージ手順**: 下から順にマージする。マージの前に、次の PR の base を `main` に付け替えること（このリポジトリは head ブランチを自動で消すため、付け替える前に消えると次の PR が閉じられる）。
リリースは、ファイル形式が変わるので minor（v0.4.0）がよい。

**確認の仕方**: 開発中のバイナリは `target/debug/zem` だけを使い、`ZEM_HOME` を必ずスクラッチのディレクトリに向ける。Homebrew の zem v0.3.4 と `~/.zem` には触れない。

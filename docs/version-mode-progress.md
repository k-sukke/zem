# バージョンモードの進捗

> 設計: [version-mode-design.md](version-mode-design.md)。段階ごとに PR を積む（前の段階のブランチの上）。
> 中断・再開できるように、段階ごとの状態、計画との差分、未解決事項をここに残す。

## 状態

| 段階 | 内容 | ブランチ / PR | 状態 |
|---|---|---|---|
| 0 | 設計メモ | `claude/version-mode-design`（#42 `claude/sdk-1x` の上） | #43 |
| 1 | `.zephyr-version`、`zem use` / `current` / `list` | `claude/version-mode-1`（段階 0 の上） | #44 |
| 2 | `zem install` / `uninstall` | `claude/version-mode-2`（段階 1 の上） | #45 |
| 3 | `zem board add` / `list` | `claude/version-mode-3`（段階 2 の上） | #46 |
| 4 | プロジェクトのデータの移動、`Session`、`zem west` の不足検出 | `claude/version-mode-4`（段階 3 の上） | #47 |
| 5 | 旧方式の削除、`init`、gc / doctor、README、0.6.0 | `claude/version-mode-5`（段階 4 の上） | #48 |

## 計画との差分

- **土台のブランチ**: main ではなく、SDK 1.x 対応（#42、`claude/sdk-1x`。その下に Renesas 対応 #41）の上に積んだ。
  段階 2 以降で `store/sdk.rs` を使うため、先に main に入っていなくても衝突しないようにした。#41 / #42 がマージされたら main に付け替える。
- **内部用 manifest の空の allowlist**: 指示の `import: name-allowlist: []` は、west が「絞り込みなし」と読んで全モジュールを
  import してしまう。HAL が無いときは `import` を書かない形にした（設計 §6.2）。

## 段階 1 で決めたこと

- **モジュール**: `src/version/`（`mod.rs`: 値の解析、`.zephyr-version` の探索、優先順。`tags.rs`: タグ一覧とキャッシュ、
  `4.2` などの指定の解釈）と `src/cli/version.rs`（`use` / `current` / `list`）。`ZemHome` に `version`、`versions/`、
  `cache/zephyr-tags.json` の場所を足した。
- **`zem use` が書く場所**: 上へたどって最初に見つかった `.zephyr-version` のディレクトリ（サブフォルダで実行してもプロジェクトのファイルを
  書き換える）。無ければカレントディレクトリ。zem 0.5 のプロジェクト（`zem.toml` / `zem.lock` があるディレクトリ）が先に見つかれば、
  そのディレクトリに書き、古いファイルを消すよう警告する。`zem use` 自身は旧形式でエラーにしない（エラーの案内どおりに移行できるように）。
- **旧形式の検出**: 同じディレクトリに `.zephyr-version` と `zem.toml` が両方あっても `LegacyProject` にする（設計 §4.3 のとおり）。
  `ZEM_ZEPHYR_VERSION` で決まる場合も、たどる途中で見つかればエラー。`zem list` の `*` 印だけは、解決できなくても一覧を出す。
- **v4.0 未満**: 今の `zem init` と同じく受け付けない（`VersionTooOld`）。`zem list` にも出さない。SHA は確かめない。
- **オフライン**: インストール済みの正確な値（と SHA）は一覧なしで書く。一覧が要るときにネットワークに出られなければ、
  1 日より古いキャッシュを警告つきで使い、キャッシュも無ければ `ReleaseListUnavailable`。`git ls-remote` には `GIT_TERMINAL_PROMPT=0` を渡す。
- **インストール済みの判定**: `versions/<ver>/state.json` の `complete` が `true`。段階 2 で state の残りを決める。
- `zem current` は未インストールのとき「is not installed」だけを出す（`zem install` の案内は、コマンドができる段階 2 で足す）。
- `zem use` の後、`ZEM_ZEPHYR_VERSION` が設定されていれば、それが優先されると警告する。`--global` のとき、今のフォルダが
  別の版を使っていればそれも示す。
- 段階 1〜3 のあいだ、`LegacyProject` の文面（「もう読まない」）は `zem sync` が残っている現状と合わないが、新しいコマンドでしか出ないので、
  最終形の文面のままにした。

### レビュー後の修正（段階 1）

- 1 日以内のキャッシュに無いタグ・シリーズを指定されたら、一度だけ取り直してから「無い」と言う（当日のリリース対策）。
  未来の `fetched_at`（時計のずれ）は古いキャッシュ扱い。取得処理を差し替えられるようにして、キャッシュの各経路をテストした。
- `3.7` のようなシリーズも `VersionTooOld`。`04.2` は不正（タグと同じく先頭 0 を認めない）。
- `.zephyr-version` 先頭の UTF-8 BOM は無視。UTF-16（PowerShell 5.1 の `echo >`）は「UTF-8 で保存するか `zem use`」と案内。
- ホーム直下の `.zephyr-version` は専用のエラー（消して `zem use --global` を使うよう案内）。
- 一覧が無いときのヘルプに「インストール済みと完全な SHA なら使える」を足した。
- `zem list` は、現在のバージョンが rc や SHA で既定の一覧に無いときも、その行を足して `*` を付ける。
- `ZephyrVersion` の `Ord`（新しい順）をやめ、`cmp_newest_first` にした（`max()` が最古になる罠を避ける）。
- **（要確認）** サブフォルダでの `zem use` は、親の `.zephyr-version` を書き換える今の動き（設計どおり）のまま。書いたファイルが
  今のフォルダに無いときは「その下のすべてのフォルダに効く」と一言出す。pyenv の `local` のように常に今のフォルダに書く案もある。

## 段階 2 で決めたこと

- **置き場所**: `src/version/env.rs`（`VersionDir`、`VersionState`、内部用 manifest、`install` / `uninstall`）。
  sync の進捗表示 `Steps` を `src/progress.rs` に移して共有した。`store::venv::Builder` の `create` / `install` / `freeze` を公開した。
- **ワークスペース**: 既存の `WorkspaceStore::ensure` を `Source::Frozen`（凍結しない）で使う。内部用 manifest は zephyr をタグ（または SHA）の
  まま書き、`west manifest --freeze` はしない（段階 3 で allowlist を書き換えて `west update <hal>` するため）。チェックアウトの共有（`checkouts/`）は使わない。
- **venv**: `versions/<ver>/venv` に、管理下の uv で Python 3.12 を作り、`west>=1.4` → Zephyr の `requirements-base.txt` と
  `requirements-run-test.txt`（今の sync と同じ組）と `cmake`、`ninja` を入れる。v0.5 の共有の west venv（`tools/west`）は使わない。
- **未完成の環境**: `state.json` の `complete` が書かれるのは最後。次の install は、未完成のディレクトリをゴミ箱経由で消してから作り直す。
  ログは `versions/<ver>/install.log`（失敗時に場所を表示）。同時実行はバージョン単位のロック `version-<ver>` で待ち、待った後にもう一度確かめる。
- **`zem install` の引数なし**（設計に無い追加）: 今のフォルダで使われる版（§4 の解決結果）を入れる。リポジトリを clone して
  `zem install` だけで環境がそろうように（CI 向け）。
- **`zem use`**: `.zephyr-version`（または `~/.zem/version`）を書いてから、未インストールならインストールする。失敗しても書いたファイルは残し、
  「書いたが未インストール、`zem install` で再試行」と出す。`--verbose` を付けた。
- **`zem uninstall`**: 正確な値だけ（`4.2` や `latest`、`v` なしは受け付けない）。未インストールならエラー（使用者の検査より先）。
  使用者の検査は、段階 2 では `~/.zem/version` だけ。登録簿にプロジェクトのバージョンを残すのは段階 4 なので、そこで足す。SDK は消さない。
- **`cache gc`**: インストール済みバージョンの SDK（と、段階 3 で足す toolchain）を使用中として扱うようにした。これが無いと、
  `zem install` が入れた SDK を gc が消してしまう。`cache list` へのバージョンの表示は段階 5。
- **確認**: macOS で v4.2.2 を実際にインストールした（約 60 秒、703 MB。zephyr のみの浅い取得、69 パッケージ、SDK 0.17.4 の minimal）。
  `west list`、2 回目の `install`（何もしない）、`cache gc --dry-run`（SDK を消さない）を確認した。

### レビュー後の修正（段階 2）

- 削除（`uninstall` と、作り直し前の破棄）は、ロックの中でまず `state.json` を消してから。途中で失敗しても「インストール済み」に
  見えない。ロックを待つ間に別の `uninstall` が消していたら「インストールされていない」を返す。
- `zem cache gc` は、すべての `version-*` ロックを試し取りして持ったまま判断する。使用中のものや状態が読めないものがあれば、
  その回は SDK とツールチェーンを消さない（インストール・ボード追加が SDK を取ってから記録するまでの隙間で消さないため）。
- 状態の判定を一本化: 別のスキーマ（別リリースの zem）は「インストール済みだが読めない」でエラー（破棄しない）。壊れた JSON は
  中断したインストール扱いで、`install` が作り直す。
- west が zephyr のコミットを返さなかったら、空文字を記録せずエラーにする。

## 段階 3 で決めたこと

- **置き場所**: `src/version/boards.rs`（`Installed`、`needs`、`add`、`list`）と `src/cli/board.rs`。board 解決は
  `board_yml::Catalog`（board.yml と soc.yml を 1 回ずつ読む）を足し、`board_yml::resolve` もその上に載せた（`zem board list --all` が
  837 行を約 0.1 秒で出す）。
- **計画との差分: HAL だけの `west update` はできない**。west は import 経由のプロジェクトを名前指定で更新しない
  （`refusing to update project ... resolved via project imports`）。代わりに、内部用 manifest の zephyr をインストール時のコミット
  （state の `zephyr_commit`）に固定し、名前なしの `west update --narrow -o=--depth=1` を流す。zephyr と取得済みの HAL は
  コミットが手元にあるので取り直さない（実測: 2 回目の追加で `fetching` は新しい HAL だけ）。インストール直後の manifest はタグのまま。
- **計画との差分: blob の同意は HAL を取得した後にしか聞けない**。ライセンスのパスや blob の有無は HAL の `zephyr/module.yml` にあり、
  取得前には分からない。`zem board add` は HAL と toolchain を取得してから、blob があれば今の sync と同じくモジュールごとに `[y/N]` で聞く
  （`--accept-blobs` なら聞かない、端末でなければ取得せず警告）。設計 §7.2 の「`zem west build` で一度だけ確認」は、段階 4 で
  「1 回目: HAL と toolchain（と、取得済み HAL の blob）、HAL が新たに blob を持っていればその後にもう一度」になる見込み。段階 4 で決める前に聞く。
- **必要な HAL**: board 解決の `hal_modules`（ベンダーの HAL とアーキテクチャのモジュール。Zephyr の west.yml にあるものだけ）のうち、state の
  `hals` に無いもの。toolchain は SDK のディレクトリに無いもの。blob は、そのボードの HAL のうち、module.yml に blob があり、ファイルが無く、
  state の `blobs` にも無いもの。
- **pip**: 新しい HAL の module.yml の requirements を、今の freeze を `versions/<ver>/constraints.txt` に書いて `-c` で渡して入れる。
  解けなければ「環境は変えない、作り直すなら uninstall / install」の案内を付ける。HAL は pip が通ってから state の `hals` に入れる
  （失敗しても manifest には残るが、次回もう一度足りないと判定される）。対応中のベンダーの HAL（espressif、rpi_pico、renesas、cmsis）には
  pip requirements が無いので、この経路は単体テストと形だけの確認。
- **HAL の場所**: Zephyr の west.yml の `path`（無ければ名前）から求める。
- **`zem board list`**: 既定は「HAL と toolchain がそろったもの」の名前だけ。`--all` は全ボードと、`ready` / `needs ...` / `- vendor soc/xx not supported`。
  検索語はボード名・SoC 名・ボードのベンダーディレクトリの部分一致で、`--all` が無くても使える。SoC が複数のボードは `board/soc` ごとに 1 行。
  blob は「ready」の判定に入れない（ビルドに要らないこともあり、同意が要るため）。
- **`--accept-blobs`** は `require_equals` にした（`zem board add --accept-blobs xiao_esp32c3` で board が値に取られないように）。
- **確認**: macOS、スクラッチの `ZEM_HOME`。v4.2.2 に `xiao_esp32c3`（hal_espressif、riscv64-zephyr-elf、blob、約 110 秒）、続けて
  `xiao_rp2040`（hal_rpi_pico、cmsis、cmsis_6、arm-zephyr-eabi、約 37 秒）。その環境の venv / SDK を手で環境変数に設定して、
  `west build -b xiao_esp32c3 zephyr/samples/hello_world` が通った。`zem west` がこの環境を使うのは段階 4 なので、実機確認は段階 4 とまとめて依頼する。

### レビュー後の修正（段階 3）

- ロックを取った後に状態を読み直し、バージョンが消えていたら「インストールされていない」で止まる（幽霊の `state.json` を書かない）。
- HAL の pip の制約は、記録した freeze ではなく、その時点の `uv pip freeze`（手で変えたパッケージを戻さない）。
- blob は、ファイルが無いものだけが候補なので、ワークスペースの取得済み印があっても取り直す。
- プロジェクトの `boards/` を見るのは `.zephyr-version` があるフォルダだけ（グローバル既定のときの Zephyr の clone などで、
  全ボードが二重定義にならないように）。
- `✓ HAL` は pip が通って記録した後に出す。記録された zephyr のコミットが空ならエラー。
- `board list` の検索語は、設計 §7.4 をベンダーのディレクトリ名に合わせて直した。
- `NotInZephyr` のヘルプ（旧 `sync` と共通）は段階 5 で直す。

## 段階 4 で決めたこと

- プロジェクトのデータ（west-config、activate スクリプト、shell の rc）は `ZEM_HOME/projects/<フォルダ名>-<正規化したルートのハッシュ>/`
  に置く。中の `root` ファイルがルートのパスを持つ（段階 5 の gc が消えたプロジェクトを見分ける）。プロジェクトに書くのは
  `.zephyr-version` だけで、`.zem/` も `.gitignore` の追記もしない（`init` の `.gitignore` は段階 5 で作り直す）。
- 登録簿は `ZEM_HOME/project-uses.json`（ルート → バージョンと最終使用時刻）。`Session::open` のたびに記録する（同じバージョンで
  1 時間以内なら書かない）。記録の失敗ではコマンドを止めない。
- `zem uninstall` の使用者: グローバル既定に加えて、登録簿のプロジェクトのうち、今の `.zephyr-version` がそのバージョンを
  指すもの。記録が古くても（ファイルを書き換えた、移動した）ファイルの中身で判断する。
- `Session` はバージョンの環境から組み立てる: venv、SDK、`zephyr_base`。west-config に `build.board` は書かない。BOARD_ROOT は
  プロジェクトの `boards/` があるときだけ。west-config が変わったら（バージョンの切り替えなど）`build/CMakeCache.txt` を消す。
- **（仮決め・要確認）未インストールのバージョン**: `zem west` / `run` / `shell` / `env` は暗黙にインストールせず、
  `zem install <ver>` を案内するエラーにする。
- **（仮決め・要確認）`zem west build` の確認**: ボードは `-b`、無ければビルドディレクトリ（`-d` か `build/`）の CMakeCache の
  `BOARD`。`--help` と、ボードが分からないときは何もしない（west に任せる）。zem が解決できないボード（未対応ベンダーなど）も
  注記だけ出して west に任せる。
  - 足りないのが blob だけなら、端末の有無にかかわらず警告して続ける（`zem board add <board>` を案内）。断っても記録しないので、
    毎回 `[Y/n]`（Enter で同意）を出すと同意が形だけになるため。
  - 端末あり: 足りない HAL / toolchain（と取得済み HAL の blob）を一覧して `[Y/n]` を一度聞く。新しく取った HAL が blob を持って
    いれば、その後にモジュールごとに聞く（既定は no）。断ったらエラー。
  - 端末なし: 何も取らず、`zem board add <board>` を案内するエラー。案内に `--accept-blobs` は付けない（見ていないライセンスへの
    一括同意を勧めない。`zem board add` が端末で聞く）。
  - ボードは `-b`、ビルドディレクトリの CMakeCache の `BOARD`（無ければ `CACHED_BOARD`）、環境変数 `BOARD` の順（west と同じ）。
    west-config の変更で CMakeCache を消す前に読む。消すときの注記に、元のボード（`-b <board>`）を出す。
- **（仮決め・要確認）`[env]`**: 新方式に `zem.toml` が無いので、strict 隔離・passthrough・追加変数は使えなくなった（提案どおり廃止の
  扱い）。`zem west` は常に `GIT_DIR` などを落とす。
- `zem env --path`（新設）: そのシェルの activate スクリプトのパスを表示する。ヒントは `eval "$(zem env)"` / `. (zem env --path)` に。
- `zem shell` の表示はボード一覧の代わりに Zephyr のバージョンを出す。
- `zem doctor` の Flash 節は、`build/CMakeCache.txt` のボードで調べる（同期済みの状態ではなく）。Project 節の書き換えは段階 5。
- `WestManaged`（`west update` / `init` の拒否）は残し、ヘルプを `zem board add` / `zem use` に向けた。

レビュー後の修正: activate スクリプトは中身が変わったときだけ書く（Windows で実行中のスクリプトを置き換えない）。グローバル既定で
ホーム直下でも動く（プロジェクトに何も書かないので、ホームを拒む理由が無い）。`zem use`（ローカル）と `zem board add` でも
使用を記録する。プロジェクトの `boards/` は `.zephyr-version` のあるフォルダだけ。west-config の見出しから zem.toml を消した。

確認: `zem west build -b xiao_esp32c3 -s hello`（実ネットワークで入れた v4.2.2）が通った。`fpb_ra6e2` は、端末なしでは
`zem board add fpb_ra6e2` を案内して止まり、疑似端末で `y` → hal_renesas 取得 → blob を聞く（`n`）→ ビルド成功。

## 段階 5 で決めたこと

- 旧方式のコードを削除した: `zem.toml`（`src/config/`）、`zem.lock`、`zem sync`（`src/sync/`）、プロジェクトの west.yml の解決、
  ワークスペースと venv のキー、`checkouts/` の共有、`registry`（`projects.json`）、`zem init` のボード索引
  （`cache/zephyr-index`）、`[env]` の strict 隔離（allowlist）。blob の同意は `src/version/blobs.rs` に移した。
  hello world のひな形は `src/cli/app_template.rs`。
- `zem init [VERSION]`: ひな形（`CMakeLists.txt` が無いときだけ）と `.zephyr-version` を書き、そのバージョンを入れる
  （`--no-install` で入れない）。ボードは聞かない。既に `.zephyr-version` があれば `--force` が要る。旧方式のファイルがあれば
  `LegacyProject` で止める。`.gitignore` には `build/` だけを足す。次の一歩は `zem west build -b <board>`。
- `zem cache gc`:
  - バージョンの使用者は、グローバル既定・このシェルの `ZEM_ZEPHYR_VERSION`・登録簿のプロジェクトのうち今の
    `.zephyr-version` がそれを指すもの。
  - SDK と toolchain は、使用者のいるバージョンが使うものだけ残す。読めない（別リリースの）state のバージョンがあれば SDK を全部残す。
  - 消えたプロジェクト（`root` が無い）のデータと登録を消す（dry-run では登録を消さない）。
  - 入れかけのバージョン（state が不完全）、SDK の展開途中、旧方式の残り（`workspaces/`、`venvs/`、`checkouts/`、
    `cache/zephyr-index`、`tools/west`、`projects.json`）を消す。
  - 使用中（ロック中）のバージョンがあれば、そのバージョンと SDK を全部残す。
  - 別のシェルの `ZEM_ZEPHYR_VERSION` だけで使っているバージョンは分からないので、消したときに注記を出す。
- `zem doctor` の Project 節: バージョンとその出所、venv（Python・west）、Zephyr の HEAD と `state.zephyr_commit`、HAL、SDK と
  toolchain、プロジェクトのデータの書き込み可否。旧方式のファイルは Fail。Build tools 節は cmake / ninja を venv のものとして
  案内だけにした（`[python].build_tools = "host"` が無くなったため）。
- `NotInZephyr` のヘルプは `zem board list --all <name>` と、HAL だけが定義するボードは未対応であることを案内する。
- バージョン番号は上げない（これまでどおり `cargo release minor` が main で上げる）。CHANGELOG に `## 0.6.0` を書いた。
- README は英語で書き直した（0.5 からの移行の節、既知の制限に「自前の west.yml は使えない」「`segger` など SoC の HAL 以外の
  モジュールはまだ取れない」）。
- e2e（`tests/e2e.rs`、`--ignored`）は `init` → `board add --accept-blobs` → `west build -b` に書き換えた。未実行。

レビュー後の修正: クローンしたばかりで zem がまだ記録していないプロジェクトのバージョンを gc が消していたので、`zem install`
（引数なし）と `zem cache gc` / `list` も、実行したフォルダのプロジェクトを記録する。記録のルートは正規化する。gc がロックを
取った後に現れたバージョンがあれば SDK と toolchain を消さない。`Session::prepare` は root ファイルを west-config より先に書く
（gc が書きかけのデータディレクトリを消さない）。`zem init` のボード一覧（`KnownBoard`）など使われなくなったコードを消した。
README と CHANGELOG に、`[env]`・`build_tools = "host"`・`[python].requirements` が無くなったこと、0.5 の残りを消す前の
`--dry-run` を書いた。

## 実機確認（2026-12-17、main の a6ed3fe、XIAO ESP32C3）

| 環境 | 結果 |
|---|---|
| macOS（Apple Silicon） | 通過。`zem init 4.2` → v4.2.2 を 1 分 18 秒で導入。端末なしの `zem west build -b xiao_esp32c3` は `BoardNotReady`。疑似端末で `y`（HAL と toolchain を取得）→ blob は `n` → ビルド 1 分 17 秒 → `zem west flash` → `Hello World! xiao_esp32c3/esp32c3`（build dbb536326e61）。`zem use 4.1` → v4.1.0 を導入、端末なしの `zem board add` は blob を除いて取得、ビルド・書き込み・起動（build 7823374e8721）。`zem uninstall v4.1.0` は使用中で拒否、`zem cache gc` は v4.2.2・SDK 0.17.4・toolchain の 1.6 GiB を削除。ホストの `IDF_PATH` / `IDF_TOOLS_PATH` があってもビルドは SDK の toolchain を使った |
| Ubuntu 24.04（aarch64、UTM） | 通過。macOS と同じ手順（init 53 秒、疑似端末のビルド 52 秒、4.2.2 と 4.1.0 の書き込みと起動、gc 1.7 GiB、doctor） |
| Windows 11 ARM（UTM、x86_64 の zem.exe をエミュレーション） | 通過。VM から Git for Windows・OpenSSH Server が消え LongPathsEnabled が 0 だったので入れ直した（Git 2.56.1）。init 108 秒、`ssh -tt` の端末で `y` / blob `n` → ビルド、COM4 に書き込み・起動（v4.2.2 と v4.1.0）、使用中の uninstall 拒否、gc、`zem env --shell powershell` / `cmd` の `--path` のスクリプト、doctor（long paths と core.longpaths が有効） |

見つかったこと:

- バージョンを切り替えた後の `zem west build`（`-b` なし）は、zem が CMakeCache を消すので west がボードを知らず失敗する。注記は
  `-b xiao_esp32c3` を案内する（設計どおり）が、`-b` を付けない習慣が切り替えで崩れる。
- 確認の表示は dialoguer のテーマで `(y/n) › yes` / `(y/n) › no`（既定値が入った状態）で、README とコメントの `[Y/n]` / `[y/N]` と違う。

判断（2026-12-17）: 切り替え直後の `-b` なしのビルドは今のまま（注記で `-b` を案内する）。確認の表示は README とコメントを実際の
表示に合わせた（設計メモの `[Y/n]` は既定値の意味なので残す）。



設計 §11 の表を参照。ユーザーの判断待ち:

- `[env]` の strict 隔離・passthrough・追加の環境変数の扱い（提案: 廃止）
- `zem list` の LTS 表示（提案: しない）
- `checkouts/` の共有を続けるか（提案: やめる）
- `zem west` などで、バージョンが未インストールのときの挙動（段階 4 で仮決め: エラーで `zem install` を案内）
- `zem west build` の確認で、新しい HAL の blob をどう聞くか（段階 4 で仮決め: 取得後にモジュールごと）
- 段階 3〜5 の実機確認（macOS・Windows 11 ARM・Ubuntu 24.04 の XIAO ESP32C3）と e2e の実行
- `segger`（RTT）など、SoC の HAL 以外のモジュールを足す方法（提案: 次のリリースで `zem board add` か別のコマンド）

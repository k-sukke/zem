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
| 4 | プロジェクトのデータの移動、`Session`、`zem west` の不足検出 | | 未着手 |
| 5 | 旧方式の削除、`init`、gc / doctor、README、0.6.0 | | 未着手 |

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

## 未解決事項

設計 §11 の表を参照。ユーザーの判断待ち:

- `[env]` の strict 隔離・passthrough・追加の環境変数の扱い（提案: 廃止）
- `zem list` の LTS 表示（提案: しない）
- `checkouts/` の共有を続けるか（提案: やめる）
- `zem west` などで、バージョンが未インストールのときの挙動（段階 4 で決める）
- `zem west build` の確認で、新しい HAL の blob をどう聞くか（段階 3 の「計画との差分」。段階 4 で決める）
- 段階 3 の実機確認（`zem west` が無いので段階 4 とまとめる）

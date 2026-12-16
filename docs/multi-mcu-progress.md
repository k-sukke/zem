# 対応 MCU 拡張の進捗記録

> zem.toml の整理は [zem-toml-cleanup.md](zem-toml-cleanup.md)
> 計画: [multi-mcu-readiness.md](multi-mcu-readiness.md)（ステップ S1〜S8 と PR の進め方）
> 最終更新: 2026-11-28。この文書は作業を中断・再開するための記録で、計画との差分と未解決事項もここに残す

---

> **2026-11-29 追記**: プロジェクトの west.yml を使う設計に作り替え中（[west-yml-design.md](west-yml-design.md)、PR #24〜#28、未マージ）。
> `[modules]`、`[target].board_roots`、HAL の自動追加はなくなり、モジュールの `board_root` に対応した。以下の記述は v0.3.x 時点のもの。

## 1. 現在地（v0.3.0 リリース時点）

**他社 MCU を足すための土台は整った。** readiness.md の S1〜S3・S4a・S6〜S8-1 を #8〜#13 で実装し、すべて `main` にマージ済み。
ベンダーは `src/vendor/` のプロファイル 1 つで表され、SoC・CPU アーキテクチャ・ツールチェーンは Zephyr のツリーから決まる。
ここで区切って v0.3.0（minor）をリリースする。

残る大きな課題は次の 2 つ（詳細は §8）。

1. **自作ボード（製品の基板）の対応** — zem が Zephyr 本体のボードしか探さないため、製品の基板を独自のボード定義で扱えない。
   大半の製品は評価ボードではないため、**他社 MCU より優先する**（ユーザー合意）。
2. **他社 MCU の書き込み・モニターまで含めたツールチェーンの整備** — 2 社目のプロファイルと、ホスト側の書き込みツール（S5）。

以降の PR は**セルフレビュー → マージ**の流れで進める（ユーザー合意）。

すべてマージ済み。

| PR | ブランチ | base | ステップ | 内容 |
|---|---|---|---|---|
| [#7](https://github.com/k-sukke/zem/pull/7) | `docs/multi-mcu-readiness` | `main` | — | 計画の文書化、`PLAN.md` → `docs/mvp-plan.md` |
| [#8](https://github.com/k-sukke/zem/pull/8) | `refactor/vendor-neutral-target-types` | `main` | S1 | `Soc` enum → `SocId` newtype、`Arch` を Zephyr の全アーキテクチャに拡張、`ResolvedTarget` を所有文字列に |
| [#9](https://github.com/k-sukke/zem/pull/9) | `refactor/vendor-profile` | #8 | S2 + S6 | `src/vendor/` と `VendorProfile` を新設し、ESP32 固有の値（SoC・既知ボード・HAL・blobs・除外する環境変数と PATH・USB ID）を移動。`state.json` に `target.vendor` |
| [#10](https://github.com/k-sukke/zem/pull/10) | `refactor/vendor-neutral-wording` | #9 | S8-1 | 複数ベンダーの偽 Zephyr ツリー（`src/board/fixtures.rs`）、`soc/**/soc.yml` の探索、`board.yml` の `vendor`、エラー文言とテンプレートの一般化 |
| [#11](https://github.com/k-sukke/zem/pull/11) | `feat/tree-board-resolution` | #10 | S3 | 名前から SoC が分からないボードを sync 時にツリーから解決する 2 段 sync、CPU クラスタの補完、`absent_through` の削除、モジュールが空のときの `west.yml` の修正 |
| [#12](https://github.com/k-sukke/zem/pull/12) | `feat/default-cpucluster` | `main` | 振り返り 2〜4 | 既定クラスタを `SocInfo.default_cpucluster` に一本化（`KnownBoard.default_qualifiers` を削除）、未対応 SoC の案内、E2E の ZEM_HOME 作成漏れの修正 |
| [#13](https://github.com/k-sukke/zem/pull/13) | `feat/arch-toolchains` | `main` | S4a | ベンダーを `soc/<dir>` で判定、アーキテクチャを twister から取得、ツールチェーンをアーキテクチャの既定値から決定。プロファイルに全 SoC を列挙しなくてよくなった |

**マージ手順（スタック）**: 下の PR からマージする。**次の PR の base を先に手動で `main` に付け替える**こと（`gh pr edit <n> --base main`）。
このリポジトリはマージ後に head ブランチを自動削除する設定で、付け替え前に base ブランチが消えると次の PR が自動で閉じられる（#10 で発生。base ブランチを元のコミットで作り直して再オープンし、復旧した）。

## 2. 作業の進め方（合意事項）

- ステップごとに前のブランチから切って PR を積む（スタック）。各 PR は ESP32 の挙動を変えないことを基本とし、変える場合は PR 本文に明記する。
- 各ステップで、USB 接続の **Seeed XIAO ESP32C3**（`xiao_esp32c3`、macOS では `/dev/cu.usbmodem1101`、ESP USB-Serial/JTAG）を使い、
  `zem init → sync → west build → west flash` と起動ログ（`Hello World! xiao_esp32c3/esp32c3`）を確認する。
  起動ログは、zem の venv の pyserial で RTS を一度立ててリセットし、数秒読み取って確認している。
- ファイル形式（`zem.toml` / `zem.lock` / `state.json` / `~/.zem`）の互換性は試作段階のため考慮しない（S7）。

## 3. 計画からの変更点

| 変更 | 理由 |
|---|---|
| `soc.yml` 探索の一般化を S3（#11）ではなく #10 で実施 | 偽ツリーで他ベンダーのテストを書くのに必要だったため |
| S7 の PR（互換性方針の文書化）をなくし、PR 番号を詰めた | 互換性を考慮しない方針になったため |
| `SocId` は素の `String` ではなく、`board` の外では作れない newtype にした | 開いた集合を表しつつ、出どころを限定するため（readiness.md S1 に理由を記載） |
| ボードを後回しにしたとき、`validate` は警告を出さない | 警告にすると、正しく使えているボードでも sync や doctor のたびに出続けるため。案内は `init` / `--dry-run` / `doctor` の表示だけにした |
| `absent_through`（SoC が最初に入った Zephyr のバージョン）を削除 | 計画どおり。その結果、「v4.2.0 で ESP32-H2」は init では止まらず、sync の Board ステップで `NotInZephyr` になる |

## 4. 確認済みのこと

- #11 時点の macOS で `cargo test --test e2e -- --ignored` の 2 本（ホスト環境から分離したビルド、ワークスペース共有とモジュールの追加）が通過。

- 各 PR で clippy・単体テスト・CLI テスト・platform 境界チェックが通過。GitHub Actions の Linux / macOS / Windows もすべて通過。
- 実機（XIAO ESP32C3、macOS）で #8・#9・#10・#11 それぞれの `init → sync → build → flash` と起動を確認。
- #9: シェルに `IDF_PATH` / `IDF_TOOLS_PATH` がある状態で、doctor が警告し、ビルドには混入しない。
- #11: 実際の Zephyr v4.2.0 ツリーで、表にない `ttgo_t8c3` と `tdongle_s3`（`/esp32s3/procpu` に補完）の sync とビルドが通る。
  空の ZEM_HOME から `ttgo_t8c3` を sync すると、Board ステップで `hal_espressif` が追加される。2 回目の sync は何もせず、`--locked` も通る。
  `nucleo_f401re` は sync の Board ステップで `unsupported_soc` になる。

## 5. 振り返りの論点と結論（2026-11-28）

| # | 論点 | 結論 | 対応 |
|---|---|---|---|
| 1 | CodeRabbit が #8〜#11 をレビューしていない（base が `main` 以外の PR は対象外とみられる） | #8 は CodeRabbit のレビューで指摘なし。以降の PR はセルフレビュー → マージでよい（ユーザー合意） | 対応済み |
| 2 | プロファイルのない SoC のエラーが遅い（Zephyr 本体の取得後、初回は約 500 MB・40 秒） | 仕組みは足さず案内だけ改善。名前から SoC が分からないボードでは、`init` と `--dry-run` で対応している SoC と「それ以外は sync の Board ステップで止まる」ことを示す | #12（対応済み） |
| 3 | CPU クラスタの補完が `soc.yml` の最初のクラスタ頼み | v4.2.0 のマルチコア SoC 53 個を調べると、先頭が主コアでない例がある（`mimx8ml8` は `adsp`、`fu540` / `polarfire` は監視用の `e51`、`s32z270` は `rtu0` / `rtu1`）。順序での推測をやめ、`SocInfo` に SoC ごとの既定クラスタを持たせる。既定のない SoC でクラスタが省略されていれば、有効なターゲットを列挙してエラーにする | #12（対応済み） |
| 4 | 静的なボード表（`KnownBoard`）の役割 | `init` の候補一覧として残す。`default_qualifiers` は削除し、補完は 3 の `SocInfo` に一本化する。表の陳腐化は S8-2 の実ツリー照合テストで検出する | #12（対応済み） |
| 5 | 実機確認が macOS のみ | #11 で sync の流れが変わったため、マージ前に Linux（QEMU の Ubuntu）と Windows（UTM）でも確認する。VM はユーザーが操作する（`xiao_esp32c3` で init → sync → build → flash、加えて `ttgo_t8c3` の sync）。macOS の E2E は Claude が実行する | macOS の E2E（#11 時点）は 2 本とも通過。Linux / Windows はユーザー確認待ち |
| 6 | アウトオブツリーのボード（アプリの `boards/`、モジュールの `board_root`）を sync が探さない | 自作ボードのプロジェクトが `NotInZephyr` で sync できず、実用上の障害になる。S3 の残りとして独立した PR にする。探索順はアプリの `boards/` → 有効なモジュールの `board_root` → `zephyr/boards` | #13（S4 の前） |

## 6. セルフレビュー記録

CodeRabbit がレビューしないため、#8 から順にセルフレビューする。指摘は PR ごとにここへ記録し、
対応方針（修正 / 見送り / 後続ステップで対応）と状態を残す。

**修正の入れ方**: スタックなので、指摘はその PR のブランチで直し、上のブランチを順に rebase する（`git rebase --update-refs` が使える）。

### #8 S1: 型をベンダー非依存に

| # | 種別 | 指摘 | 方針 | 状態 |
|---|---|---|---|---|
| 8-1 | 要修正 | `Arch::Nios2` は Zephyr v4.0 以降には存在しない。v4.2.0 の `arch/` は `arc arm arm64 mips posix riscv rx sparc x86 xtensa`（他に `common/`）。zem は v4.0 以降が対象なので不要。readiness.md S1 の一覧も同様に誤り | `Nios2` を削除し、readiness.md の一覧も直す。`Arch` の一覧とツリーの照合は、S8-2 の実ツリー照合テストで行う | 対応済み |
| 8-2 | 軽微 | `SocId` の `PartialOrd` / `Ord` / `Hash` の derive が使われていない | 削除（必要になってから足す） | 対応済み |
| 8-3 | 確認 | `KnownBoard.soc` が `&str` になり、表の SoC 名の誤字はコンパイル時に検出できない | テスト（既知ボードの SoC が表にあること）と、`resolve_static` の `expect` で担保されている。現状維持 | 見送り |
| 8-4 | 確認 | `ResolvedTarget.soc` は `SocId`、`state.json` の `TargetState.soc` は `String`。型がそろっていない | `state.json` は保存用のデータなので文字列のままでよい。現状維持 | 見送り |
| 8-5 | 好み | `missing_toolchains` / `SdkStore::ensure` / `ensure_blobs` が `S: AsRef<str>` のジェネリクス。テストが `&[&str]` を渡すためだけ | `&[String]` に寄せると単純だが、どちらでもよい。現状維持 | 見送り |
| 8-6 | 確認 | readiness.md S1 の完了条件（ESP32 の名前が `espressif.rs` 以外に出ない）は #8 単体では満たしていない（`resolve.rs` の `hal_espressif`） | #9 で満たしている。PR 本文に明記済み | 対応済み（#9） |

### #9 S2: ベンダープロファイル

| # | 種別 | 指摘 | 方針 | 状態 |
|---|---|---|---|---|
| 9-1 | 要修正 | `VendorProfile.id` のコメントが「board.yml の `vendor` と `soc/<vendor>/` に一致する」となっているが、どちらとの照合にも使っていない。そもそも board.yml の `vendor` はボードのメーカー（`xiao_esp32c3` なら `seeed`）なので、SoC のベンダーとは一致しない | コメントを「SoC ベンダーの識別子。`state.json` に記録する」に直す | 対応済み |
| 9-2 | 軽微 | `ResolvedTarget` が `&'static VendorProfile` を持ち、`derive(Debug)` でプロファイル全体（ボード表など）が出力される。テスト失敗時や `{:?}` の出力が読みにくい | `VendorProfile` の `Debug` を `id` だけにする | 対応済み |
| 9-3 | 軽微 | 古い `state.json` を読むと「corrupt。ファイルを消して `zem sync`」と出るが、実際は `zem sync` だけで上書きされる | ヒントを「`zem sync` を実行」に寄せる | 対応済み |
| 9-4 | 確認 | プロファイルの環境変数が `env_prefixes` / `env_vars` / `notable_env_vars` の 3 つに分かれていて、やや複雑 | 除外（分離）と警告（doctor）で目的が違うので現状維持 | 見送り |
| 9-5 | 確認 | 全ベンダーの変数を除外するので、将来ランナー（J-Link 等）が必要とする変数まで消える可能性 | S5 でランナー要件と allowlist を扱うときに考える | 対応済み（`feat/doctor-flash`、`docs/host-tools.md` §4） |

### #10 S8-1: 複数ベンダーのフィクスチャ・文言

| # | 種別 | 指摘 | 方針 | 状態 |
|---|---|---|---|---|
| 10-1 | **要修正（バグ）** | `soc.yml` のパーサーが `family → series → socs` しか読まない。本物の v4.2.0 では `family` 直下の `socs`、トップレベルの `series` / `socs` もあり、940 SoC 中 73 個を読めていない。うち 7 個はマルチコア（`max32655` `max32666` `max32680` `max32690` `max78000` `max78002` `openisa_rv32m1`）で、#11 のツリー解決ではクラスタの検証・補完を誤る（MVP 時点からの潜在バグ） | 3 つの形すべてを読む。フィクスチャに各形を入れてテストする | 対応済み |
| 10-2 | 要修正 | フィクスチャを本物と照合すると差分がある。`rpi_pico` に `w` バリアントがない、native の `soc.yml` は実際は `soc/native/inf_clock/soc.yml` で `family` 直下に `socs`、`native_sim` の board.yml は `boards:` のリスト形式 | 本物の v4.2.0 の内容に合わせる（10-1 のテストも兼ねる） | 対応済み |
| 10-3 | 軽微 | `board.yml` の `vendor` を読むようにしたが、#11 でもテスト以外で使っていない（ベンダーは SoC から決めている。9-1 のとおりボードのメーカーなので用途もない） | フィールドを削除する | 対応済み |
| 10-4 | 確認 | `soc_cpuclusters` は SoC が見つからないと空を返すため、`soc.yml` が読めないマルチコア SoC は「シングルコア扱い」になり、補完されないまま `west build` で失敗する | 10-1 を直せば実害はほぼない。現状維持 | 見送り |
| 10-5 | 確認 | `find_board` / `soc_cpuclusters` は呼ぶたびにツリーを全走査する（Board ステップで 0.3〜0.6 秒） | 許容範囲。現状維持 | 見送り |

### #11 S3: ツリーからのボード解決

| # | 種別 | 指摘 | 方針 | 状態 |
|---|---|---|---|---|
| 11-1 | 要修正 | sync はツリー解決に、静的解決で修飾子を補った名前を渡している。そのため静的表の SoC が誤っているときは `SocNotOnBoard` で失敗し、PR 本文の「食い違ったらツリーが正」になっていない（警告に届くのは修飾子なしで静的解決できた場合だけ） | ツリーにはユーザーが書いた名前（`zem.toml` の値）を渡す。ESP32 のマルチコア SoC では、`soc.yml` の最初のクラスタと静的表の既定値（`procpu` / `hpcore`）が一致することを v4.2.0 で確認済みなので、結果は変わらない | 対応済み |
| 11-2 | 確認 | 2 回目の `workspace.ensure` に `opts.update` を渡していない | 1 回目で更新済みなので不要。現状維持 | 見送り |
| 11-3 | 確認 | `state.json` の `target.source` は常に `board_yml` になり、`qualifier` などの値は `--dry-run` でしか見えない | 情報として十分。現状維持 | 見送り |

### #12 振り返り 2〜4: 既定クラスタ・案内

| # | 種別 | 指摘 | 方針 | 状態 |
|---|---|---|---|---|
| 12-1 | 要修正 | 既定クラスタがツリーに存在するかのテストが、フィクスチャに `esp32` / `esp32c6` のクラスタがないため黙って飛ばしていた | フィクスチャに v4.2.0 の `esp32`・`esp32c6` を足し、既定値を持つ SoC は必ず照合する | 対応済み |
| 12-2 | 要修正 | ボード名の接頭辞から SoC を推測した場合にも既定の修飾子を付けるようになり、`zem init` が推測した名前を `zem.toml` に書き込んでいた。#11 の「`zem.toml` の値をツリーで解決する」方針と矛盾する | 推測の場合は名前をそのまま残す（sync でツリーが補う）。`esp32s3_eye` で init は名前のまま、sync で `/esp32s3/procpu` が補われることを確認 | 対応済み |
| 12-3 | 確認 | ツリー解決で、ベンダーの判定をクラスタの検証より先に行うようにした | 未対応 SoC は修飾子の誤りより先に `unsupported_soc` で知らせるほうが分かりやすい。現状維持 | 見送り |

### #13 S4a: ベンダー判定とツールチェーン

実ツリー（v4.2.0）の調査結果: ボードターゲット 982 個中 925 個（94%）が twister メタデータで `arch` を持つ。持たないのは Intel ADSP や一部の nRF54L 派生など。
アーキテクチャ別では arm 674、xtensa 86、riscv 79、arm64 33、arc 25 など。Xtensa 以外は SDK のツールチェーン名がアーキテクチャから一意に決まる（arc は `arc64-zephyr-elf` を使う SoC があり、その場合はプロファイルで指定する）。

一時テストで v4.2.0 の全ボードターゲットを新しいロジックで解決し、Espressif の SoC を使う 99 個がすべて解決できること、他ベンダーの 947 個は `unsupported_soc` になることを確認した。

| # | 種別 | 指摘 | 方針 | 状態 |
|---|---|---|---|---|
| 13-1 | 要修正 | SoC を複数持つボード（`sam_v71_xult`、`nrf52840dk` など）を名前だけで指定すると、エラーの「有効なターゲット」に曖昧な裸の名前が並んでいた（実ツリーの走査で 69 件） | SoC が複数あるボードでは `board/soc` を挙げる | 対応済み |
| 13-2 | 確認 | 名前に未知の SoC の修飾子があっても `init` で拒否しなくなった（`nrf52840dk/nrf52840` など） | SoC の所属はツリーが決めるので、後回しが正しい。未対応ベンダーなら sync の Board ステップで `soc/<dir>` 付きのエラーになる | 見送り |
| 13-3 | 確認 | twister と SoC 表のアーキテクチャが食い違ったら twister を優先する | twister はボードターゲット（クラスタ）単位なので正確。ESP32 系では一致を確認済み | 見送り |

### まとめて直した対象（2026-11-28 対応済み）

8-1, 8-2, 9-1, 9-2, 9-3, 10-1, 10-2, 10-3, 11-1。それぞれ該当 PR のブランチに修正コミットを積み、`git rebase --update-refs` で上のブランチを付け替えて force push した。

- 各ブランチで clippy・テストが通過。
- 10-1 は、修正後のパーサーで本物の v4.2.0 を走査し、940 SoC・788 ボードがすべて見つかることを一時テストで確認した（このテストは S8-2 の実ツリー照合テストの原型になる）。
- 11-1 の後も、ボード名だけ書いた `esp32s3_devkitc` が `esp32s3_devkitc/esp32s3/procpu` に解決されることと、XIAO ESP32C3 での書き込み・起動を確認した。

## 7. 次の作業

1. ~~v0.3.0 をリリースする~~（済み。Windows・Linux の実機確認も済み）。
2. ~~**課題 1: 自作ボードの対応**（§8.1）~~ — `feat/custom-boards` で対応。プロジェクトの `boards/` と `[target].board_roots` を探す。
   モジュールの `board_root`・独自 SoC（`SOC_ROOT`）・ボード拡張（`extend:`）は未対応のまま（README の Known limitations）。
3. **課題 2: 他社 MCU の書き込み・モニターを含むツールチェーン**（§8.2）。2 社目の RP2040 / RP2350 は `feat/rp2040` でビルドまで対応（§9）。
   残りは書き込みツールとモニター。方針は「zem は環境管理だけ、書き込み・モニターは west の従来のやり方」（ユーザー合意、2026-11-29）。
   どのツールを隔離環境に整備できるかと理由は `docs/host-tools.md`。pyOCD（run-test の requirements）は対応済み。
   OpenOCD などの取得（§2）と、J-Link などの検出・案内（§3）は長期の課題。
4. S4b: SDK のバージョンごとの配置（`SdkLayout`）。Zephyr v4.2 は SDK 0.17.2 なので、対応する Zephyr を上げるときに SDK 1.x の実物で確認してから。
   → 2026-12-10 に対応した。バージョンごとの表（`SdkLayout`）は作らず、リリースと SDK 自身から読む形にした。
   - 配布名: リリースの `sha256.sum` に並ぶ名前から、`toolchain_[<種類>_]<host>_<toolchain>` に当たる 1 つを選ぶ（0.17: `toolchain_<host>_…`、1.0: `toolchain_gnu_<host>_…`）。
   - 置き場所: SDK の `cmake/zephyr/gnu/generic.cmake`（なければ `cmake/zephyr/generic.cmake`）の `TOOLCHAIN_HOME`。Zephyr v4.4 の `cmake/toolchain/zephyr/generic.cmake` と同じ順で選ぶ（0.17: SDK の直下、1.0: `gnu/`）。
   - minimal の名前（`zephyr-sdk-<v>_<host>_minimal`）は 0.16 から変わらず、Zephyr の `west sdk` も同じ名前を使うので、そのままにした。
   - Zephyr v4.4.0 + SDK 1.0.1 で FPB-RA6E2 の sync → build → flash → 起動を確認。SDK 0.17.2 へのツールチェーンの追加も確認。

## 8. 残る課題

### 8.1 自作ボード（製品の基板）の対応

> **対応状況（`feat/custom-boards`）**: Zephyr はアプリのディレクトリを `BOARD_ROOT` に自動では入れない（`boards.cmake` は `ZEPHYR_BASE` だけを足す）ため、
> zem が探索と受け渡しの両方を受け持つ。`zem sync` は「プロジェクト（`boards/` にボード定義があるとき）→ `[target].board_roots` → Zephyr」の順に探し、
> 同じ名前が 2 か所にあれば Zephyr と同じくエラーにする。見つけたルートは `state.json` の `target.board_roots` に（プロジェクトを動かしても使えるよう zem.toml からの相対パスで）残し、west の設定の `-DBOARD_ROOT` で渡す。
> XIAO ESP32C3 を複製した `acme_c3` で、sync → build → flash → `Hello World! acme_c3/esp32c3` まで実機で確認した。
> モジュールの `board_root` は、zem が今は Zephyr の west.yml にあるモジュールしか扱わず、ボードを持つものがほぼないため後回しにした。

**何が困るか**: Zephyr では、アプリの隣（`boards/<vendor>/<board>/board.yml` と devicetree など）やモジュールの `board_root` に
独自のボードを定義でき、`west build` はそれを見つける。一方 `zem sync` は Board ステップで `zephyr/boards` しか探さないため、
「board ... does not exist in Zephyr」で止まる。

既存の評価ボードに devicetree overlay（`boards/<board>.overlay` / `app.overlay`）と Kconfig を重ねれば、LED や SPI・CAN などのピンは変えられる。
しかし、次のようなものは「評価ボード＋差分」として無理に表すことになり、製品の基板には向かない。

| 場面 | overlay での扱い |
|---|---|
| モジュールが違う（フラッシュ容量・PSRAM など） | パーティションや Kconfig を上書きし続ける |
| 評価ボードにある部品が製品の基板にない（ボタン・LED・USB 変換 IC など） | `/delete-node/` や `status = "disabled"` で 1 つずつ消す |
| 書き込みの設定（`board.cmake`） | overlay では変えられない |
| 複数のアプリ・製品で同じ基板を使う | overlay をアプリごとに複製する |
| ファームウェアや MCUboot から見たボード名 | 評価ボードの名前のまま |

**方針**: Board ステップのボード探索を、アプリの `boards/` → 有効なモジュールの `board_root` → `zephyr/boards` の順にする
（`soc_root` も同様）。ボードの探索とクラスタ・アーキテクチャの決定は #11〜#13 の仕組みをそのまま使う。
アプリ側のボードを使うとき、`west build` に `BOARD_ROOT` を渡す必要があるかを確認する（アプリのディレクトリは Zephyr の既定の `BOARD_ROOT` に入っている）。
テストは、フィクスチャにアプリ側のボードとモジュール側のボードを足し、XIAO ESP32C3 を土台にした自作ボード定義で実機の書き込みまで確認する。

### 8.2 他社 MCU の書き込み・モニターまで含めたツールチェーン

**何が困るか**: ESP32 は、書き込み（esptool）とモニター（`west espressif monitor`）が `hal_espressif` に同梱されていて、zem はホスト側に何も用意しなくてよかった。
他社の多くは、書き込みにホスト側のツール（J-Link、OpenOCD、pyOCD、picotool、nrfutil、STM32CubeProgrammer、LinkServer など）が必要で、一部はライセンス同意が要る。
また、モニターは汎用のシリアルターミナルになり、`west espressif monitor` のような専用コマンドがない。

**方針**（readiness.md S5 を具体化）:

1. 2 社目のプロファイル（RP2040: HAL は `hal_rpi_pico`、Cortex-M のため Zephyr v4.2.0 では `cmsis_6` も必要。v4.0 に `cmsis_6` があるか要確認）でビルドまで通す。
   合わせて実ツリー照合テスト（S8-2）、E2E のビルドマトリクスとサポート Tier（S8-3・S8-4）を入れる。
2. 書き込みツールを「pip で入る（pyOCD など）」「zem が取得できる（picotool、OpenOCD など）」「案内だけ（J-Link など）」に分け、
   doctor に Flash セクションを足す（ボードの `board.cmake` が挙げるランナーと、ホストで見つかったツールの突き合わせ）。
3. モニター: `zem` が汎用のシリアルモニターを用意するか、`west` の拡張に任せるかを決める（pyserial の `miniterm` が venv にある）。
4. strict モードで J-Link などが使う環境変数・PATH を通す仕組み（§6 の 9-5）。

## 9. RP2040 で確かめた土台の効き（2026-11-29）

2 社目（Raspberry Pi）のプロファイルを足して、#8〜#16 の土台がどこまで効いたかを確かめた。

**そのまま効いたもの**（プロファイルのデータを足すだけで済んだ）

| 土台 | RP2040 での結果 |
|---|---|
| ベンダーを `soc/<dir>` で判定（#13） | `soc/raspberrypi/` の SoC はすべて Raspberry Pi。プロファイルに SoC を全部並べなくてよい |
| アーキテクチャを twister から取得（#13） | `arch: arm` から `arm-zephyr-eabi`。ツールチェーンの指定は不要 |
| SDK のツールチェーン導入（S4a） | `arm-zephyr-eabi` を minimal SDK に追加で導入 |
| CPU クラスタの補完（#12） | v4.2 の RP2350 はクラスタが `m33` だけだが、v4.3 で `hazard3`（RISC-V）が加わる。プロファイルの既定を `m33` にして、`rpi_pico2` → `rpi_pico2/rp2350a/m33`。`.../hazard3` は twister から RISC-V になる（中立レビューで指摘） |
| ツリーからのボード解決（#11） | zem の一覧にない `adafruit_kb2040` もビルドできた |
| 2 段 sync と追加のみの `west update`（#11） | `hal_rpi_pico`、続いて CMSIS を共有ワークスペースに追加 |
| 環境変数・PATH の除外、USB 名（#9） | `PICO_*`、`~/.pico-sdk`、RP2040 BOOTSEL / Debug Probe の USB ID をデータとして追加 |
| 自作ボード（#15） | ベンダーに依存しないため、RP2040 の自作ボードもそのまま使える |

**足りなかったもの**

1. **アーキテクチャ単位のモジュール**（この PR で対応）: Cortex-M は CMSIS が要る。どの CMSIS かは Zephyr のバージョンで変わる。
   - v4.0: `cmsis` だけ
   - v4.1: 両方あるが、M は `cmsis`
   - v4.2: M は `cmsis_6`

   ベンダー単位の `hal_modules` では表せないため、`Arch::modules()` を足した。その中から、リリースの `west.yml` にあるものだけを入れる。
2. **書き込みツール（S5）**: `rpi_pico` の既定ランナーは OpenOCD。zem は用意も確認もしない。
   `-r uf2` なら BOOTSEL のボードへのコピーだけで済み、psutil も venv にある。
   doctor にも書き込みの項目がない。
3. **モニター**: コンソールは UART0。`west espressif monitor` に当たるものがないので、汎用のシリアルモニターが要る（§8.2 の 3）。
4. **ボード固有のモジュールと blobs**: `rpi_pico/rp2040/w` は、Wi-Fi チップの `hal_infineon` がないまま警告だけでビルドが通る。
   `[modules].extra` で足せても、blobs は SoC のプロファイルの `blob_modules` しか取らない。
   ボードの devicetree から必要なモジュールを決める仕組みは、まだない。
5. **実機**: Raspberry Pi のボードが手元にないため、書き込みと起動は未確認。

## 10. 静的解決の削除（2026-11-29）

ユーザーの判断で、ボード名・修飾子・zem の表から SoC を推測する静的解決（`resolve_static`、`ResolutionSource`、
`KnownBoard.soc`、`vendor::find_soc` など）を削除した。理由は、他社を増やすほど保守する表が増えるため。
ボードは `zem sync` の Board ステップで、Zephyr のツリーとプロジェクトの board root から**だけ**解決する。

- `zem init` はボード名を入力のまま書き、既定の CPU クラスタは sync が補う。
- dry-run と sync 前の doctor は、ターゲットを「sync で解決」と表示する。
- ボード名の SoC の誤り（`SocNotOnBoard`）と `[target].arch` の不一致は、sync で初めて分かる。
- 初回の sync は、HAL を足すために `west update` をもう 1 回実行する（追加のみ）。
  2 回目は、ワークスペースにモジュールが足りないときだけ実行する。
- プロファイルの `socs` は、ツリーにない情報（Xtensa のツールチェーン、主の CPU クラスタ、twister がないときのアーキテクチャ）だけを持つ。
- `boards` は init の候補一覧だけに使う。

§1〜§6 の `resolve_static` / `ResolutionSource` についての記述は、当時の記録として残す。


## 11. Renesas で確かめた土台の効き（2026-12-10）

3 社目として Renesas のプロファイル（`soc/renesas`、`hal_renesas`）を足した（#41）。

**そのまま効いたもの**: ツリーからのボード解決、twister からのアーキテクチャ、`Arch::modules()` の CMSIS、doctor の jlink の確認。
プロファイルに SoC を並べる必要はなかった（RA は単一コア）。RZ の単一クラスタは自動で補われ、R-Car などの複数クラスタは名前で指定する。

**足りなかったもの**

1. **リビジョン付きのボード**（#41 で対応）: `rsk_rx130` の twister ファイルは `identifier: rsk_rx130@512kb` で、
   アーキテクチャが引けなかった。照合のときにリビジョンを無視するようにした。
2. **`rfp` ランナー**: doctor に PATH の `rfp-cli` の確認を足した。
3. **blobs**: `hal_renesas` の blob は SmartBond 用だけだが、RA でも sync のたびに同意を聞かれる。

**実機**: FPB-RA6E2（J-Link OB に仮想 COM ポートあり）と FPB-RA4E1（なし、RTT）で、init → sync → build → doctor → flash → 起動まで確認した。
J-Link Software はユーザーが `brew install --cask segger-jlink` で入れた（sudo が要る）。

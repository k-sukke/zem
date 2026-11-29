# プロジェクト単位でチェックアウトを共有する設計

> 状態: **方向は承認済み（2026-11-29）。blob は案 A（共有）**。ただし実装中に、ディレクトリのシンボリックリンクでは動かないことが分かった（§3.3）。
> **ハードリンクで作る複製に切り替える案（§9）を承認済み。共有するファイルは読み取り専用にしない（ユーザーの判断: シンプルさを優先、HAL や Zephyr はふつういじらない）。§9.3 のステップ 1〜4 を実装済み（§9.4〜§9.8）**。v0.4.0 のリリースとの順序は未定
> 作成: 2026-11-29。前提: [west-yml-design.md](west-yml-design.md)（v0.4 系、main にマージ済み・未リリース）
> 対象: west-yml-design.md §4 の懸念 1（ディスク使用量）

---

## 1. 背景

今は、中身が違う manifest ごとに workspace を丸ごと持つ（`~/.zem/workspaces/ws-<hash>/`）。
ところが manifest が違っても、中のプロジェクトの多くは**同じ URL の同じコミット**である。

実機確認で作った workspace（スクラッチの `ZEM_HOME`）を測った結果は次のとおり。

| workspace | 中身 |
|---|---|
| ws-2f90… | zephyr@413b789、hal_espressif@2b6e472（fork）、acme-boards@9d8bfb5 |
| ws-32ee… | zephyr@413b789、hal_espressif@f3453bd |
| ws-4729… | zephyr@413b789、hal_espressif@f3453bd、acme-boards@9d8bfb5 |
| ws-8d91… | zephyr@413b789、hal_espressif@f3453bd、company@200b4c7、acme@df22494 |
| ws-ebbf… | zephyr@413b789、hal_espressif@f3453bd、company@200b4c7、acme@f2d0d76 |

- 合計 3.0 GB。うち zephyr@413b789（469 MB。うち `.git` は 105 MB）が 5 回、hal_espressif@f3453bd（139 MB。うち blob 35 MB）が 4 回ある。
- 違うのは数百 KB のモジュールだけ。
- **(URL, コミット) ごとにチェックアウトを 1 つだけ持てば、約 0.75 GB になる。**
- west.yml にモジュールを 1 つ足したときも、取得するのはそのモジュールだけになる（今は Zephyr ごと、約 40 秒）。

git オブジェクトだけの共有（west の `--auto-cache`、alternates、ローカル clone）では、作業ツリー（zephyr で 364 MB）が残るので効果が小さい。
CoW コピー（APFS の clonefile、btrfs の reflink）は効果が大きいが、ext4 と NTFS では効かない。
そのため、**チェックアウトそのものを共有し、workspace からはリンクで指す**方式を採る。

## 2. 案

```
~/.zem/
├── checkouts/
│   ├── zephyr-1a2b3c4d/                     # <名前>-<URL のハッシュ>
│   │   └── 413b789deb391d3a37d06b463288a5fe765ee57e/   # コミットごとに 1 つ（git リポジトリ）
│   └── hal_espressif-5e6f7a8b/
│       ├── f3453bdeced28642424692aae32cce4eec3f2d7f/
│       └── …
└── workspaces/
    └── ws-<hash>/
        ├── .west/  manifest/              # 今と同じ（workspace ごと）
        ├── zephyr -> ~/.zem/checkouts/zephyr-1a2b3c4d/413b789…
        └── modules/hal/espressif -> ~/.zem/checkouts/hal_espressif-5e6f7a8b/f3453bd…
```

- workspace（`.west/`、凍結した manifest、マーカー）は今と同じく manifest ごとに持つ。その中の各プロジェクトのディレクトリを、チェックアウトへのリンクにする。
- リンクは、Unix ではシンボリックリンク、Windows ではディレクトリのジャンクション（管理者権限も開発者モードも要らない）。
- チェックアウトの鍵は（正規化した URL、コミット）。west.yml での `path` が manifest ごとに違っても、同じチェックアウトを指す。

**共有してよい理由**: workspace を共有してよい理由と同じ。リビジョンはすべてコミットに固定してあり、作ったあとは変えない。

## 3. 調査結果

west v1.5.0 と、スクラッチの `ZEM_HOME` にある Zephyr v4.2.0 の workspace で確かめた。

### 3.1 west はリンクのプロジェクトをふつうに扱う

ローカルの git リポジトリで試した。プロジェクトのディレクトリを、manifest のコミットにあるチェックアウトへのシンボリックリンクにした。

- `west update --narrow -o=--depth=1` は、そのプロジェクトをクローン済みとみなし、取得しない。リンクでないプロジェクトだけを取得する。
- 同じチェックアウトを 2 つ目の workspace からリンクしても問題ない（`HEAD is now at …` のあと何もしない）。
- west は、チェックアウトの中に `manifest-rev` の ref を書く。中身は同じコミットなので、共有しても食い違わない。
- `west list` が返すのはリンクのほうのパス（`ws/modules/modA`）。`west manifest --freeze --active-only` と `west status` も通る。

### 3.2 Zephyr のビルドは、`ZEPHYR_BASE` が実体のパスなら通る

Zephyr v4.2.0、`xiao_esp32c3`、hello world で試した。
`zephyr/` と `modules/hal/espressif` を、既存の workspace へのシンボリックリンクにした workspace を用意した。

- **`ZEPHYR_BASE` をリンクのパスにすると、ビルドが失敗した。**
  生成された `snippets-rwdata.ld` が `../../../zh/workspaces/ws-32ee…/zephyr/arch/riscv/core/swi_tables.ld` を include していた。実体のパスとリンクのパスを混ぜて相対パスを作ったため、`..` の数が合わなくなった。
- **`ZEPHYR_BASE` を実体のパスにすると、ビルドが通り、実機で `Hello World! xiao_esp32c3/esp32c3` が出た。**
  `hal_espressif` はリンクのままだったが、`zephyr_modules.txt` には実体のパスが入っていた（モジュールのパスは Zephyr 側で解決される）。
- ビルドの前後で、共有したチェックアウトの中に新しいファイルは書かれなかった（ビルドはツリーの外）。

**決定**: Zephyr に渡すパス（`ZEPHYR_BASE`、`.zem/west-config` の `zephyr.base`、state.json の各パス）は、すべて実体のパスにする。
zem は今も `west list` の結果を正規化しているので、`state.zephyr_base` はそのままで実体のパスになる。

### 3.3 シンボリックリンクでは、Zephyr の CMake から west を呼べない（実装中に判明）

ステップ 1 をシンボリックリンクで実装して実機で試したところ、`zem west build` が `unknown command "build"` になった。

- zem は、プロジェクトのディレクトリで west を動かす。west は workspace を探すとき、カレントディレクトリから上をたどり、見つからなければ `ZEPHYR_BASE` から上をたどる（シンボリックリンクは解決しない）。
- `ZEPHYR_BASE` を実体（`checkouts/zephyr-…/<commit>`）にすると、その上に `.west` がないので、west は workspace を見つけられない。
- 一方、リンクのパス（`ws-…/zephyr`）にすると、§3.2 のとおり Zephyr のビルドが壊れる。
- 試しに、`ZEPHYR_BASE` はリンクのパス、west の設定 `zephyr.base` は実体、`zephyr.base-prefer = configfile` にしてみた。west 自身は workspace を見つけたが、CMake が中から呼ぶ west には、実体の `ZEPHYR_BASE` が渡る。そのため、そちらが `Could not find a west workspace` で止まった。

**結論**: ディレクトリのシンボリックリンク（Windows のジャンクションも同じ）では、「west が workspace を見つけられること」と「Zephyr に実体のパスを渡すこと」を両立できない。§4 以降のリンクを前提にした作り方は、§9 で置き換える。

## 4. 作り方

### 4.1 workspace を作る流れ

1. **トップレベルのプロジェクト**（固定済み manifest に直接あるもの。URL とコミットが分かっている）のうち、チェックアウトがすでにあるものはリンクを張る。ないものは `west update <名前>` で取得する（import 元の zephyr はここで揃う）。
2. **import を解決する**: `west manifest --resolve --active-only` で、import 先を含めた全プロジェクトの URL とリビジョンを得る。import 元は手順 1 でそろっているので、ほかのプロジェクトを取得しなくても解決できる。
3. 解決した結果のうち、コミットのチェックアウトがすでにあるものはリンクを張る。
4. `west update --narrow -o=--depth=1` で、残り（まだどこにもないもの）だけを取得する。浅い取得を拒否された場合の再試行は今と同じ。
5. `west manifest --freeze --active-only` で凍結する（今と同じ）。
6. **取り込み**: リンクでないプロジェクトのディレクトリを、`checkouts/` に rename で移し、元の場所にリンクを張る。
   - rename は同じ `ZEM_HOME` の中なので、原子的に行える。
   - 移す直前にチェックアウトがすでにできていた場合（別の sync が並行して作った場合）は、こちらの複製をゴミ箱へ移してリンクだけ張る。

2 つ目以降の workspace は、手順 1〜3 でほぼすべてがリンクになる。そのため、手順 4 で取得するのは新しいプロジェクトだけになる。

### 4.2 共有しないもの（v1）

次のプロジェクトは今と同じく workspace の中に実体を置き、取り込まない。

- **ほかのプロジェクトのパスの中にあるプロジェクト、またはほかのプロジェクトを中に含むプロジェクト**（入れ子の `path`）。リンクの中にリンクを張ると、共有したチェックアウトを汚すため。
- **`submodules` を持つプロジェクト**。サブモジュールの扱いを確かめるまで。
- **作業ツリーに変更があるチェックアウト**（§5.2）。

### 4.3 ロック

- チェックアウトごとのロック `checkout-<鍵>`。取得、取り込み、blob の取得のあいだ保持する。
- workspace のロックを先に取り、チェックアウトのロックは鍵の順に取る（デッドロックを避ける）。

### 4.4 gc

- workspace のマーカーに、リンクしているチェックアウトの鍵を記録する。
- `zem cache gc` は、使われていない workspace を消したあと、どの workspace のマーカーにも載っていないチェックアウトを消す。
- `zem cache list` には `checkout zephyr@413b789 …` のように出し、使っている workspace の数を添える。

### 4.5 Windows

- ジャンクションを作るには、`junction` クレートを使うか `mklink /J` を呼ぶ。std にはない。
- git と west がジャンクションを通常のディレクトリとして扱うかは、Windows の VM（zem-win）で確かめる。
- ジャンクションはローカルのドライブにしか張れない。`ZEM_HOME` は常にローカルなので、問題にならない見込み。

## 5. 懸念と未決事項

### 5.1 blob の扱い（未決）

blob は、モジュールのチェックアウトの中（`zephyr/blobs/`）に置かれる。チェックアウトを共有すると、blob も共有される。

- **案 A（推奨）: そのまま共有する。** blob を取得したかの記録は、workspace のマーカーからチェックアウトのマーカーに移す。
  - `[blobs].accept` に書いていないプロジェクトからも、ほかのプロジェクトが取得した blob のファイルは見える。ただし同じユーザーの `~/.zem` の中のことで、ライセンスの同意の記録（どのプロジェクトが accept したか）は今と変わらない。
- **案 B: blob を持つモジュールは共有しない。** 単純だが、`hal_espressif`（139 MB）が共有の対象から外れ、効果が減る。

### 5.2 チェックアウトを直接いじった場合

共有の範囲が、同じ manifest のプロジェクトから、同じコミットを使う全プロジェクトに広がる。

- リンクを張る前に、チェックアウトの `HEAD` がそのコミットで、作業ツリーに変更がないことを確かめる（`git status --porcelain`）。
- 変更があれば、警告してそのチェックアウトは使わず、workspace の中に別に取得する。
- `zem doctor` でも、変更のあるチェックアウトを知らせる。

### 5.3 Zephyr のスクリプトがリンクのパスを使う箇所

§3.2 のとおり、zem が渡すパスを実体にすればビルドと書き込みは通る。ただし、次はまだ確かめていない。

- west の拡張コマンドで、`project.abspath`（リンクのパス）を使って相対パスを作るもの: `west twister`、`west sdk`、`west spdx`、デバッグ系のランナーなど
- IDE が表示するパス

実装の最初のステップで、`west build`、`flash`、`blobs`、`espressif monitor`、`twister` を確かめる。

### 5.4 既存の workspace

互換は持たない。既存の workspace（実体を持つもの）はそのまま動き、使われなくなれば gc で消える。取り込みは新しく作る workspace だけで行う。

## 6. 効果の見積もり

- ディスク: §1 の例で 3.0 GB → 約 0.75 GB。
- west.yml にモジュールを 1 つ足したときの sync: Zephyr の取得（約 40 秒）がなくなり、そのモジュールの取得だけになる。
- blob（案 A）: 同じ HAL のコミットなら、取得は一度だけになる（今は workspace ごとに約 30〜60 秒）。

## 7. ステップ分割（stacked PR）

| # | 内容 | 実機確認 |
|---|---|---|
| 1 | `checkouts/` と取り込み（§4.1 の手順 5〜6）、チェックアウトの鍵とロック、Zephyr に渡すパスがすべて実体であることの確認、共有しないものの判定（§4.2）。これだけで、2 つ目以降の workspace のディスクは減る（ただし一度は取得する） | 同じ Zephyr で west.yml の違う 2 つのプロジェクトをビルド・書き込みし、zephyr のチェックアウトが 1 つになることを確かめる。`west flash`、`blobs`、`espressif monitor`、`twister` を確かめる |
| 2 | 事前のリンク（§4.1 の手順 1〜4）。取得そのものを省く | モジュールを 1 つ足した west.yml で、zephyr を取得しないことを確かめる |
| 3 | blob（§5.1）、変更のあるチェックアウトの扱い（§5.2）、gc と `zem cache list`、`zem doctor` | gc でチェックアウトが参照の数どおりに残り、消えること |
| 4 | Windows のジャンクション | zem-win で sync → build → flash |

## 8. 確認したいこと

1. この方向（チェックアウトの共有とリンク）で進めてよいか。
2. blob の扱い: 案 A（共有）でよいか。
3. ステップの分け方と、v0.4.0 のリリースとの順序。このあとに出すか、v0.4.0 に含めるか。

## 9. 改案: ハードリンクで作る複製（確認待ち）

workspace の中のプロジェクトを、リンクではなく**実体のディレクトリ**にする。ただし、中のファイルは共有チェックアウトの**ハードリンク**にする。

- ディレクトリは workspace ごとに本物なので、west にも Zephyr にもふつうのパスに見える。§3.2 と §3.3 の問題は起きない。
- ファイルの中身は inode を共有するので、ディスクはほとんど増えない。
- `.git` のうち `objects/` はハードリンクにする（git のオブジェクトは書き換えられない）。それ以外（`index`、`HEAD`、ref など、workspace ごとに書かれるもの）はコピーにする。

### 9.1 確かめたこと（2026-11-29、実機）

- **複製の作成**: zephyr@413b789、hal_espressif、littlefs のチェックアウトから、ハードリンクの複製で workspace を作った（試作は Python で、48,359 個のリンクに 18 秒）。
- **ディスク**: 611 MB の workspace が、共有チェックアウトと合わせて数えると **6.4 MB しか増えなかった**（増えたのは `.git` のコピーした部分）。
- **ビルドと書き込み**: `ZEPHYR_BASE` を複製の `zephyr/` にしたまま、`zem west build` → `zem west flash` が通った。メッセージを書き換えた hello world で `Hello from p14! xiao_esp32c3/esp32c3` が出たので、古いファームウェアではないことも確認できている。
- **git**: 複製の中の `git status` はクリーン（`index` の stat 情報が、同じ inode なので一致する）。

### 9.2 シンボリックリンク案と比べて

- **よくなる点**:
  - パスの問題がない。
  - Windows でも NTFS のハードリンクは管理者権限なしで作れるので、ジャンクションが要らない。
  - 共有チェックアウトを消しても、workspace の複製は残る（inode の参照数で管理される）。そのため gc は「使われていないチェックアウトを消す」だけでよく、消しても壊れない。
- **悪くなる点**:
  - 複製を作る時間（ファイル数ぶんのリンク。Rust で数秒の見込み。macOS の APFS では clonefile でディレクトリごと一瞬で複製できるので、使えるところでは使う）。
  - **ファイルをその場で書き換えると、共有チェックアウトとほかの workspace にも反映される**。git の checkout や多くのエディタは、別のファイルに書いてから置き換えるので、リンクが切れるだけで済む。ただし、vim のようにハードリンクを保つためにその場で書くエディタもある。
    - 対策: 共有チェックアウトのファイルを読み取り専用にする（ハードリンクは同じ inode なので、複製の側も読み取り専用になる）。手で編集しようとすると警告が出るようになる。ビルドや blob の取得は新しいファイルを作るだけなので、影響しない。
- **ファイルシステムをまたげない**: ハードリンクは同じボリュームの中でしか張れない。`ZEM_HOME` の中だけで閉じているので、問題にならない。万一張れない場合は、ふつうのコピーに戻す。

### 9.3 作り方（§4.1 の置き換え）

1. トップレベルのプロジェクトのうち、共有チェックアウトがあるものは、ハードリンクの複製を workspace に作る。ないものは `west update <名前>` で取得する。
2. `west manifest --resolve --active-only` で import を解決し、共有チェックアウトがあるものは同じく複製を作る。
3. `west update` で残りを取得し、`--freeze` で凍結する（west は、複製をクローン済みかつ固定したコミットにあるとみなす。§3.1 と同じ）。
4. 新しく取得したプロジェクトは、その workspace の中のものを共有チェックアウトにハードリンクで複製し（逆向き）、ファイルを読み取り専用にする。
5. §4.2（入れ子、サブモジュール、変更のあるもの）は、そのまま共有しない。

ステップ分割は §7 と同じ考え方で、1 は手順 4 だけ（取得はするが、ディスクは減る）、2 は手順 1〜3（取得も省く）、3 は blob、gc、doctor、4 は Windows。Windows はハードリンクで動くはずなので、4 は確認だけになる見込み。

### 9.4 ステップ 1 の実装で決めた点（2026-11-29）

- **共有する時機**: 新しい workspace を作って凍結した直後に、プロジェクトごとに共有する。
  - 共有チェックアウトにそのコミットがあれば（`git rev-parse HEAD` で確認）、workspace の中のものをそこからの複製に差し替える。
  - なければ、workspace の中のものを共有チェックアウトに複製し、ファイルを読み取り専用にする（inode が同じなので、workspace の側も読み取り専用になる）。
  - 複製は、staging のディレクトリに作ってから rename で入れる。
- **gc の数え方**: ハードリンクで共有しているファイルは、一度だけ数える（チェックアウトの側に数える）。そのため、workspace の大きさは、その workspace にだけあるもの（git のメタデータと blob）になる。最後のコミットを消したリポジトリのディレクトリも消す。
- **Windows**: 読み取り専用のファイルは、Windows では消すことも置き換えることもできない（git の checkout と gc がこれをする）。そのため、ステップ 4 で確かめるまでは共有しない。
- **実機の結果**（XIAO ESP32C3、スクラッチの `ZEM_HOME`）:
  - west.yml が違う 2 つのプロジェクト（`mbedtls` を足したものと `littlefs` を足したもの）の `kernel/sched.c` が、共有チェックアウトと同じ inode（読み取り専用）になった。
  - 各 workspace に固有のディスクは約 41 MB（blob 35 MB と git のメタデータ）。
  - どちらも、自分のメッセージ（`Hello from p13!` / `Hello from p14!`）で起動した。`git status` はクリーン。
  - 片方のプロジェクトを消して gc すると、その workspace と、そこでしか使っていない `littlefs` のチェックアウトだけが消え、残ったほうは sync し直してもビルドできた。
- **残り**: 2 つ目以降の workspace も、いったん取得してから差し替えている（ステップ 2 で取得そのものを省く）。blob はまだ workspace ごと（ステップ 3）。

### 9.5 読み取り専用をやめた点と、レビューを受けて直した点

- **読み取り専用にしない**（ユーザーの判断）。HAL や Zephyr を `~/.zem` の中でいじることはふつうないので、仕組みを単純にするほうを選んだ。
  - その場で書き換えると（vim はハードリンクが複数あるファイルをその場で書く、シェルの `>>` など）、同じコミットを使う全 workspace に反映される。README にそう書く。
  - 守りとして、共有チェックアウトを複製に使う前に、`git status --porcelain --untracked-files=no` で変更がないことを確かめる。変更があれば、そのチェックアウトは使わず、次の workspace のきれいなものと置き換える。
- **中断への強さ**（レビューの指摘）:
  - 共有は workspace の印（マーカー）を書く前に行う（`WorkspaceStore::ensure` の中）。途中で止まれば、印のない workspace として次の sync がやり直す（west update が欠けたプロジェクトを取り直す）。
  - 差し替えは、複製を先に作ってから、rename を 2 回して入れ替える。古いほうは staging ごと消える。前回の中断で残った staging は、次の共有の最初に消す。
- **失敗しても sync を止めない**: ハードリンクが張れない（別のファイルシステム、EMLINK、容量不足など）場合は、そのプロジェクトは自分のチェックアウトを持ったまま続ける。エラーにするのは、入れ替えの途中で workspace を壊したかもしれないときだけ。
- **gc との競合**: gc が空のリポジトリのディレクトリを消すのと、staging を作るのが重なることがあるので、staging の作成は 2 回まで試す。
- **知っておくこと**: ハードリンクを張ると inode の ctime が変わるので、ほかの workspace の `git status` が、次の 1 回だけ作業ツリー全体を読み直す（zephyr で数秒）。動作には影響しない。

### 9.6 ステップ 2（取得の前に複製する）と、macOS の clonefile

- **取得の前に複製**: 新しい workspace では、`west update` の前に、固定済み manifest にあるプロジェクトのうち、共有チェックアウトにきれいなものがあるものを複製しておく。
  それで import 元がそろえば、`west manifest --resolve --active-only` で import 先も分かるので、同じく複製する。west は複製をクローン済みかつ固定したコミットにあるとみなし、残りだけを取得する。
  複製したプロジェクトは、凍結後の共有の対象から外す。
- **macOS では clonefile を使う**: 4.8 万ファイルの zephyr のチェックアウトを、手元の Mac（APFS）で複製した時間は次のとおり。

  | 方法 | 時間 |
  |---|---|
  | ファイルごとのハードリンク | 18.4 秒 |
  | `cp -c`（ファイルごとの clone） | 11.3 秒 |
  | **ディレクトリごとの `clonefile(2)`** | **1.0 秒** |

  APFS の clone は、ブロックを copy-on-write で共有する。ファイル自体は別物なので、その場で書き換えても、ほかの workspace には影響しない（ハードリンクより安全）。
  clonefile が使えない場合（別のボリューム、APFS でない）は、ハードリンクにする。Linux はハードリンクのまま（ext4 では速い）。
- **gc の数え方を変えた**: clone は inode を共有しないので、inode では共有が分からない。そこで workspace の記録（`.zem-checkouts.json`）を「workspace の中のパス → チェックアウト」にし、workspace の大きさは、複製したプロジェクトのディレクトリを除いて数える。
  そのぶん、複製したプロジェクトの中にある blob と git のメタデータは、workspace の大きさに入らない（少なめに出る）。
- **実機の結果**（XIAO ESP32C3）:
  - 共有チェックアウトにない `segger` を足した west.yml では、zephyr と hal_espressif を複製し、segger だけを取得した（West workspace の段 34.8 秒、ハードリンクのとき）。
  - 全部が共有チェックアウトにある west.yml では、何も取得せず、**13.6 秒**で workspace ができた（clonefile）。どちらも、自分のメッセージで起動した。
  - 残りで一番時間がかかるのは、workspace ごとの blob の取得（約 50 秒）。これはステップ 3 で共有する。
- **レビューを受けて直した点**（ステップ 2）:
  - `import: path-prefix:` を持つプロジェクトは、west がそのプロジェクト自身も prefix の下に置く。zem は prefix を付けずに複製していたので、複製が無駄になり、本物は共有されなかった。prefix を付けるようにした。
  - さらに `west update` のあとで、複製したプロジェクトが west の置いた場所にあるかを確かめ、違えば（パスの読み違い、west が無効にしたプロジェクトなど）その複製と記録を消す。
  - west.yml を読めないときは、複製を飛ばして west に全部取得させる（複製は最適化にすぎないので、sync は止めない）。
  - 入れ子のプロジェクトは、外側から複製する。
  - `zem cache` の workspace の大きさは、複製したプロジェクトを除くので、下限になる（README に明記）。Linux で、変更された共有チェックアウトを置き換えた場合などに、古い workspace だけが持つファイルが数えられないことがある。

### 9.7 ステップ 3（blob の共有）と `zem doctor`

- **blob はチェックアウトに足す**: `west blobs fetch` のあと、`[blobs].accept` のプロジェクトが共有チェックアウトの複製なら、複製の `zephyr/blobs/` にあってチェックアウトにないファイルを、チェックアウトに足す（一時ファイルに clone かコピーしてから rename）。
  次にそのコミットの workspace を作ると、複製に blob も入っている。`west blobs fetch` は、ある blob のハッシュを確かめるだけで、取得しない。
- **§5.1 の案 A から変えた点**: 取得したかの記録は、チェックアウトのマーカーに移さず、workspace のマーカーに残した。新しい workspace でも `west blobs fetch` は一度は走らせ、ハッシュの確認は west に任せる（壊れた blob や足りない blob は、そこで取り直される）。zem は blob の中身を判断しない。
  - チェックアウトにすでにあるファイルは上書きしない。足すのは、ないファイルだけ。
  - gc で消えたチェックアウトに、`zephyr/blobs/` だけを作り直すことはしない。
  - 失敗しても sync は止めない（次の workspace が自分で取得するだけ）。
- **表示**: module.yml にある blob がすべて揃っていた場合は、`checked hal_espressif (already present)` と出す。`zephyr/blobs/` には git で管理されているファイル（`license.txt`）もあるので、ディレクトリの中身ではなく、module.yml の `blobs:` の `path` で判断する。
- **`zem doctor`**: 同期済みのプロジェクトの workspace にある複製のうち、追跡しているファイルに変更があるもの（`git status --porcelain --untracked-files=no`）を警告する（§5.2）。
- **レビューを受けて直した点**（ステップ 3）:
  - チェックアウトがあるかは、チェックアウトのロックを取ってから確かめる（gc が消した直後に `zephyr/blobs/` だけを作り直さない）。
  - 足すのは module.yml の `blobs:` にあるファイルだけ（`.DS_Store` などは足さない）。macOS では clone、それ以外ではコピーにして、ハードリンクにはしない。
  - Linux でも、workspace の複製の中の blob はハードリンクにせず、コピーにする。ハッシュが合わない blob を、west は `open(path, 'wb')` でその場に書き直すので、ハードリンクだと、ほかの workspace とチェックアウトの blob まで書き換わる（途中で止まれば、壊れたものが全員に残る）。
  - `zem doctor` の `git status` は `--no-optional-locks` を付ける（index を書かないので、並行する sync の git とぶつからない）。
  - `[blobs].accept` にないプロジェクトでも、ほかのプロジェクトが取得した blob は workspace に入り、ビルドで使われる。そのときの sync の警告は「workspace にあり、ビルドで使われる。ライセンスを確かめて accept に足す」にした（README にも明記）。
  - 残した点: blob がそろっていても、west がハッシュの合わないものを取り直すことはある。そのときも表示は `checked … (already present)` のまま（ログには west の取得が出る）。
- **実機の結果**（XIAO ESP32C3）: 既存の workspace の sync で、取得済みの blob（80 ファイル、35 MB）が hal_espressif のチェックアウトに入った。そのあと、まだない組み合わせ（hal_espressif と littlefs だけ）の west.yml では、workspace が 8.1 秒、blob の段が **1.4 秒**（これまでは約 50 秒）、sync 全体で 12.5 秒だった。ビルドと書き込みのあと、自分のメッセージ（`Hello from p21!`）で起動した。レビューの修正のあと、別の組み合わせ（segger を足したもの）でも、workspace 9.1 秒、blob 0.8 秒で、`Hello from p22!` で起動した。

### 9.8 ステップ 4（Windows）

- **Windows でも共有する**: NTFS のハードリンクは管理者権限も開発者モードも要らないので、Linux と同じ作り方（clone なし、ハードリンク）にした。ReFS のブロッククローン（Dev Drive）は使わない。
- **ディレクトリへのシンボリックリンク**: Windows では、ファイルへのリンクとディレクトリへのリンクを作り分ける必要がある。複製するときは、元のリンクの種類（`is_symlink_dir`）に合わせて作る（Unix では区別しない）。git for Windows はふつう `core.symlinks=false` なので、リポジトリのシンボリックリンクはふつうのファイルになり、ここは通らない。作れない場合（権限がない場合）は、そのプロジェクトは複製しない（取得の前なら west が取得し、凍結後なら自分のチェックアウトを持つ）。
- **テスト**: 安定版の Rust では、Windows のファイルの識別子（file index）が取れない。そのため、inode を比べるテストは、識別子の分かる OS でだけ比べる。共有とgc のテストはそのまま Windows でも走る（CI の windows-latest と、VM で確認）。
- **§9.4 の読み取り専用の懸念**: 読み取り専用はやめたので（§9.5）、当てはまらない。git の objects はもとから読み取り専用だが、これは共有の前から同じで、gc で消せることを VM で確かめた。
- **実機の結果**（Windows 11 Arm の VM、x64 のバイナリを MinGW でクロスビルド、XIAO ESP32C3 を USB で渡す）:
  - 空の `ZEM_HOME` から w1（hal_espressif、littlefs、mbedtls）: sync 284 秒（Python、Zephyr、SDK の取得を含む）。4 つのプロジェクトが共有チェックアウトに入った。workspace の鍵は macOS と同じ。
  - w2（hal_espressif、littlefs）: 何も取得せず、workspace が 24.4 秒、blob の段が 5.0 秒（`checked hal_espressif (already present)`）、sync 全体で 34.4 秒。
  - `fsutil hardlink list` で、`zephyr\kernel\sched.c` が共有チェックアウトと 2 つの workspace の 3 か所から同じファイルになっていることを確かめた。`git status` はクリーン。
  - w2 をビルドして書き込み、`Hello from w2!` で起動した。
  - w1 を消して `zem cache gc` すると、その workspace と、そこでしか使っていない mbedtls のチェックアウトだけが消えた。w2 はそのあとも sync とビルドができた。
- **ユニットテスト**: VM で、共有と gc のテスト 22 件が通った。全体では 203 件が通り、2 件（insta のスナップショット）は VM にスナップショットのファイルがないために落ちた（CI の windows-latest では通る）。
- **レビューを受けて直した点**（ステップ 4）:
  - 差し替えの rename は、数回まで間をおいて試す。Windows では、中のファイルを別のプロセス（ウイルス対策、インデクサー）が開いていると、ディレクトリの rename が一時的に失敗する。元に戻す rename まで失敗したときは、workspace のチェックアウトを staging ごと残し、エラーにその場所を出す（以前は staging と一緒に消えていた）。
  - Windows では、別の workspace のハードリンクを通してファイルが開かれていると、gc がそのファイルを消せない（共有モードはファイルごと）。そのときは、その store を飛ばして残りの gc を続け、`could not be removed` と出す。
  - `zem doctor` のヒントの「Linux では」を「ハードリンクの場合（Linux、Windows）」にした。
  - 知っておくこと: チェックアウトのパスは、workspace より 30 文字ほど長い（`checkouts\<名前>-<hash>\<コミット>`）。git の `core.longpaths` がないと、深いファイルがあるリポジトリでは、共有チェックアウトでの `git status` が失敗して、毎回置き換えになることがある（壊れはしない）。`zem doctor` は、`core.longpaths` が未設定なら警告する。
  - NTFS のハードリンクは 1 ファイル 1023 個まで。超えた場合は、複製をあきらめて自分のチェックアウトを持つ（workspace は壊れない）。

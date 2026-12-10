# 書き込み・デバッグ用ホストツールの整備範囲

zem の責務はインストールと環境の管理であり、書き込み・モニター・デバッグは west と Zephyr の従来のやり方に任せる
（`west flash -r <runner>`、`west rtt`、`west debug`、`west espressif monitor`、snippet の `cdc-acm-console` / `rtt-console`、
任意のシリアルターミナル）。zem が受け持つのは、それらが zem の隔離環境の中でもそのまま動くようにすることだけで、
`zem monitor` のような独自コマンドは作らない。

この文書は、ホスト側のツールのうち、どこまでを zem が隔離環境に整備できるかと、できないものの理由をまとめる（2026-11-29）。

## 1. venv に入る（zem が完全に管理する）

Python パッケージは、プロジェクトの venv（`~/.zem/venvs/`）に入れれば、OS 側に何も要らない。

| ツール | 用途 | 状態 |
|---|---|---|
| pyserial（`miniterm`） | シリアルモニター（`zem run python -m serial.tools.miniterm <port> 115200`） | 対応済み（`requirements-base.txt`） |
| psutil | `west flash -r uf2` | 対応済み（`requirements-base.txt`） |
| pyOCD | CMSIS-DAP（Raspberry Pi Debug Probe など）での `west flash -r pyocd`、`west rtt` | `requirements-run-test.txt` を入れるようにして対応。libusb は依存パッケージ（`libusb-package`）が同梱する |

ESP32 の esptool は venv ではなく `hal_espressif` に同梱のものを使う（zem が入れるものはない）。

venv には Zephyr の `requirements-base.txt` と `requirements-run-test.txt` を入れる。
`requirements.txt`（全部入り）のうち、build-test と compliance は Zephyr 自身の CI 用なので入れない。
extras には NXP の書き込みに使う `spsdk` / `lpc_checksum` があるので、NXP のプロファイルを足すときに必要な分を入れる。

**注意**: run-test は Zephyr のバージョンが上がると重くなる。upstream の `main` には `opencv-python`・`numpy` などが加わっている。
重くなりすぎたら、ファイル全体ではなく `pyocd` だけを入れる形に切り替える。

**ボードごとの違い**: pyOCD のランナーがあるかはボード次第。Zephyr v4.2 では、`rpi_pico` にはあるが `rpi_pico2` にはない
（upstream の `main` で追加済み）。
`west rtt` を使うには、イメージに RTT が要る。RP2040 / RP2350 では `segger` モジュールがあるときだけ RTT が有効になるので、
west.yml の `name-allowlist` への `segger` の追加と `-DSNIPPET=rtt-console` の両方が要る。

## 2. zem が取得できる（長期的な課題）

再配布できるオープンなライセンスで、macOS・Windows・Linux 向けのビルド済みバイナリがあるもの。
uv や Zephyr SDK と同じく `~/.zem/tools` に取得して管理できる。

| ツール | 配布元 | ライセンス | 注意点 |
|---|---|---|---|
| OpenOCD | xPack OpenOCD | GPL | RP2350 は新しいビルドでないと対応していない可能性がある（要確認） |
| picotool | Raspberry Pi の pico-sdk-tools リリース | BSD-3 | |
| probe-rs | GitHub リリース | MIT / Apache-2.0 | Zephyr にランナーがある |
| Zephyr SDK のホストツール | Zephyr SDK | 各ツールのライセンス | Linux 版しかない（OpenOCD などを含む）。macOS と Windows は個別の配布に頼る |

従来のやり方（パッケージマネージャや公式インストーラ）より一歩踏み込むので、doctor による検出と入手先の案内だけにする（ユーザー合意、2026-11-29）。
取得まで行うのは、利用者の要望が出てからにする。

## 3. zem では整備できない（検出と案内だけ）

| ツール | 理由 |
|---|---|
| SEGGER J-Link | ダウンロード時に利用規約への同意が要り、無断の再配布は禁止。zem が代わりに同意して取得するのは筋が悪い。Windows では USB ドライバも入る |
| STM32CubeProgrammer | ST のサイトでライセンス同意と登録（ログインまたはメールアドレス）が要る（要再確認）。インストーラがドライバも入れる |
| NXP LinkServer | アカウントとライセンス同意が要る |
| Renesas Flash Programmer（`rfp-cli`） | Renesas のサイトでログインとライセンス同意が要る |
| nrfutil（Nordic） | 無料で直接ダウンロードできるが、独自ライセンスで再配布の条件がはっきりしない。また `nrfutil device` は内部で J-Link を使うので、§2 に移しても J-Link は利用者が入れる必要がある（要再確認） |

### SEGGER J-Link の入れ方（Renesas RA など）

Renesas の FPB・EK ボードはオンボードの J-Link OB で書き込むので、`jlink` ランナー（既定）に J-Link Software が要る。
FPB-RA6E2 で確かめた手順（2026-12-10）:

| OS | 入れ方 | 注意 |
|---|---|---|
| macOS | `brew install --cask segger-jlink`、または SEGGER の `.pkg` | cask の中身は `.pkg` で、`sudo` のパスワードを聞かれる。端末なしでは入らない（Claude のような非対話の実行では失敗する）。`JLinkExe` は `/usr/local/bin` に入る |
| Windows | SEGGER のインストーラ | USB ドライバも入る（管理者権限）。ランナーはレジストリの `InstallPath` から探す |
| Linux | SEGGER の `.deb` / `.rpm` | udev ルールが入る（root）。`JLinkExe` が PATH に入る |
| Linux | SEGGER の `.tgz` | 展開するだけでは何も設定されない。同梱の `99-jlink.rules` を `/etc/udev/rules.d/` にコピーして udev のルールを読み直し（`sudo udevadm control -R`）、展開したディレクトリを PATH に足す |

FPB-RA4E1 の J-Link OB（`1366:0101`）には仮想 COM ポートがなく、コンソールは RTT で読む（README の Supported boards）。

入れた直後の最初の `west flash` では、J-Link OB のファームウェアが更新されて USB がつなぎ直され、開いていたシリアルポートが切れた（書き込み自体は成功）。開き直せばよい。

いずれも SEGGER の利用規約への同意が要るので、zem は入れない（§3 の表）。`zem doctor` の Flash の項目が `JLinkExe` の有無を示す。

今後の候補（要望が出てから）:

- doctor の案内に OS ごとの入れ方（macOS の `brew install --cask segger-jlink` など）を足す。
- 実機検証用の VM（Windows・Linux）にも J-Link を入れ、USB パススルーで FPB-RA6E2 を確かめる。
- J-Link を使わない書き込み: Zephyr v4.2 には Renesas Flash Programmer の `rfp` ランナー（`rfp-cli`、ブートモードのシリアルポート経由）があり、
  既定にしているのは `xiao_ra4m1` だけ。ランナーの探し方は v4.3.0 で変わった。v4.2 までは PATH の `rfp-cli` だけ。v4.3 以降の Windows は、レジストリ
  `HKLM\SOFTWARE\Classes\rpjfile\shell\Open\command` が指す RFP のフォルダの `rfp-cli.exe`（キーがなければ PATH）。
  doctor はビルドの `version.h` から Zephyr のバージョンを読み、同じ探し方をする（Windows のインストーラは PATH に足さない）。
  FPB・EK ボードの既定は `jlink`（`ek_ra2a1`・`ek_ra2l1` は pyocd・openocd も挙げる）。
- FPB-RA4E1・FPB-RA6E2 の RTT（2026-12-10、Zephyr v4.2.0、J-Link 10.12、macOS）で分かった 2 点。zem ではなく Zephyr と J-Link の問題なので、README に回避策を書くだけにした。
  1. `west rtt` が端末からでも `[Errno 22] Invalid argument` で止まる。jlink ランナーが RTT のポートが開くのを待つとき、`connect()` に失敗したソケットで
     `connect()` をやり直しており、macOS（BSD）ではそれが EINVAL になる。upstream は v4.4.0 で直した（失敗のたびにソケットを作り直す）。v4.3.0 までは未修正。
  2. J-Link が R7FA4E10D・R7FA6E2BB の RTT の制御ブロックを自動では見つけない（JLinkRTTLogger も同じ）。J-Link スクリプトの
     `SetRTTSearchRanges` で探す範囲（SRAM の先頭、`0x20000000`）を渡すと見つかる。範囲 `0x8000` を両方で確かめた（RA6E2 では SRAM 全体の `0xA000` も）。
     制御ブロックはどちらも SRAM の先頭近く（hello world で `0x20000410`）にある。`west rtt` の `--tool-opt` は GDB サーバーに渡るので、`-scriptfile` で渡せる。
  - macOS で v4.4.0 未満のときは、`JLinkGDBServerCL ... -scriptfile` を自分で起動して `nc localhost 19021` で読めることを確かめた。
    v4.4.0 では `zem west rtt --tool-opt="-scriptfile rtt.jlinkscript"` で読めることを FPB-RA4E1 で確かめた（スクリプトなしでは読めないのは同じ）。
- Zephyr v4.4.0 の `fpb_ra4e1` は起動の途中、HAL の `R_BSP_Init_RTC` の `FSP_HARDWARE_REGISTER_WAIT` で止まる（RTT を使わないビルドでも同じ。v4.2.0 では起動する）。
  ボードの devicetree は v4.2.0 と同じくサブクロック（`&subclk`）を有効にしており、新しい HAL は RTC のレジスタの更新を待つ。
  overlay で `&subclk { status = "disabled"; };` にすると起動した。基板にサブクロックの水晶がないのか、ほかの理由かは未確認で、upstream への報告もまだ。

### ツールに関係なく OS 側で要るもの

管理者権限が要るか、利用者の環境の外にある設定で、zem は触れない。

- **Linux**: プローブやシリアルを一般ユーザーで開くための udev ルールと、`dialout` / `plugdev` グループへの追加（root が要る）。
- **Windows**: USB ドライバ。たとえば picotool で RP2040 の BOOTSEL を扱うには、Zadig などで WinUSB を入れる必要がある（管理者権限が要る）。
- **macOS**: 通常は追加の設定は要らない。

## 4. 今後の作業

1. **doctor に Flash の項目を足す**（済み）: ビルドの `runners.yaml`（ボードの `board.cmake` が挙げるランナーと既定のランナー）を読み、
   必要なホストツールが見つかるかを示す。見つからなければ、§2・§3 の入手先と、`-r uf2` のように追加のツールが要らないランナーを案内する。
2. **strict モードでもツールを通す**（済み）: strict モードは PATH を残すので、J-Link などは PATH にあればそのまま使える。
   足りなかったのは次の 2 点で、どちらも直した（`docs/multi-mcu-progress.md` §6 の 9-5）。
   - ランナーが読む設定用の変数（`ESPTOOL_PORT`・`PYOCD_DAPARG`・`BMP_GDB_SERIAL`・`T32_DIR`）
   - Windows の `PROGRAMW6432`（stm32cubeprogrammer ランナーが既定のインストール先を探すのに使い、ないと KeyError で落ちる）

   また、Raspberry Pi の `~/.pico-sdk` を PATH から除くのをやめた。VS Code 拡張が OpenOCD と picotool をそこに置くため。
3. **§2 のツールの取得**: 要望が出てから検討する。それまでは doctor の入手先の案内だけにする。

### doctor の Flash の項目

ビルド後の `build/zephyr/runners.yaml` から、ボードのランナーと既定のランナーを読む。
ツールは、**そのランナー自身と同じ探し方**で探す（中立レビューで、PATH とベンダーのディレクトリを一律に探すとずれることが分かった）。

| ランナー | 探し方（Zephyr v4.2 のランナーと同じ） |
|---|---|
| openocd、blackmagicprobe | CMake が見つけて `runners.yaml` の `config.openocd` / `config.gdb` に書いたパス。PATH は見ない |
| jlink | Windows: レジストリ `HKCU\Software\SEGGER\J-Link` の `InstallPath`、次に PATH の `JLink.exe`。ほかの OS: PATH の `JLinkExe` だけ |
| stm32cubeprogrammer | Linux: PATH、次に `~/STMicroelectronics/...`。macOS: アプリ内の決まったパスだけ。Windows: PATH、`%PROGRAMFILES(X86)%`、`%PROGRAMW6432%` |
| rfp | Zephyr v4.3 以降の Windows: レジストリ `HKLM\SOFTWARE\Classes\rpjfile\shell\Open\command` の RFP のフォルダの `rfp-cli.exe`、キーがなければ PATH。それ以外: PATH の `rfp-cli` |
| pyocd、probe-rs、nrfutil、nrfjprog、linkserver、dfu-util | PATH |

ビルドの `CMakeCache.txt` のボード（`CACHED_BOARD`）が今のボードと違うとき、またはキャッシュがないときは、古いビルドとして一覧を出さない。

- 既定のランナーのツールが見つからない場合: 警告にする。
- ほかのランナーの場合: 情報として入手先を示すだけにする（`-r` で選ぶもののため）。
- zem が知らないランナーの場合: 「確認していない」と表示する。

Windows 以外で `JLinkExe` だけを探すのは、JDK の `jlink` に一致しないため。macOS の大文字・小文字を区別しないファイルシステムでは、`JLink` という名前で探すと JDK の `jlink` に一致してしまう。
nrfutil は、本体のほかに `nrfutil install device` で device コマンドを入れる必要がある（案内に含める）。
strict モードでは、ツール自身が読む変数（probe-rs の `PROBE_RS_*` など）は残らないので、`[env].passthrough` で通す。
4. **README** に、ランナーの切り替え（`west flash -r`）、`west rtt`（`segger` と `rtt-console` が必要）、snippet によるコンソールの切り替えを載せる（済み）。

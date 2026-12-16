# バージョンモードの進捗

> 設計: [version-mode-design.md](version-mode-design.md)。段階ごとに PR を積む（前の段階のブランチの上）。
> 中断・再開できるように、段階ごとの状態、計画との差分、未解決事項をここに残す。

## 状態

| 段階 | 内容 | ブランチ / PR | 状態 |
|---|---|---|---|
| 0 | 設計メモ | `claude/version-mode-design`（#42 `claude/sdk-1x` の上） | #43 |
| 1 | `.zephyr-version`、`zem use` / `current` / `list` | `claude/version-mode-1`（段階 0 の上） | PR 作成 |
| 2 | `zem install` / `uninstall` | | 未着手 |
| 3 | `zem board add` / `list` | | 未着手 |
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

## 未解決事項

設計 §11 の表を参照。ユーザーの判断待ち:

- `[env]` の strict 隔離・passthrough・追加の環境変数の扱い（提案: 廃止）
- `zem list` の LTS 表示（提案: しない）
- `checkouts/` の共有を続けるか（提案: やめる）
- `zem west` などで、バージョンが未インストールのときの挙動（段階 4 で決める）

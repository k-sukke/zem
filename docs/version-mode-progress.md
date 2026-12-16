# バージョンモードの進捗

> 設計: [version-mode-design.md](version-mode-design.md)。段階ごとに PR を積む（前の段階のブランチの上）。
> 中断・再開できるように、段階ごとの状態、計画との差分、未解決事項をここに残す。

## 状態

| 段階 | 内容 | ブランチ / PR | 状態 |
|---|---|---|---|
| 0 | 設計メモ | `claude/version-mode-design`（#42 `claude/sdk-1x` の上） | PR 作成 |
| 1 | `.zephyr-version`、`zem use` / `current` / `list` | | 未着手 |
| 2 | `zem install` / `uninstall` | | 未着手 |
| 3 | `zem board add` / `list` | | 未着手 |
| 4 | プロジェクトのデータの移動、`Session`、`zem west` の不足検出 | | 未着手 |
| 5 | 旧方式の削除、`init`、gc / doctor、README、0.6.0 | | 未着手 |

## 計画との差分

- **土台のブランチ**: main ではなく、SDK 1.x 対応（#42、`claude/sdk-1x`。その下に Renesas 対応 #41）の上に積んだ。
  段階 2 以降で `store/sdk.rs` を使うため、先に main に入っていなくても衝突しないようにした。#41 / #42 がマージされたら main に付け替える。
- **内部用 manifest の空の allowlist**: 指示の `import: name-allowlist: []` は、west が「絞り込みなし」と読んで全モジュールを
  import してしまう。HAL が無いときは `import` を書かない形にした（設計 §6.2）。

## 未解決事項

設計 §11 の表を参照。ユーザーの判断待ち:

- `[env]` の strict 隔離・passthrough・追加の環境変数の扱い（提案: 廃止）
- `zem list` の LTS 表示（提案: しない）
- `checkouts/` の共有を続けるか（提案: やめる）
- `zem west` などで、バージョンが未インストールのときの挙動（段階 4 で決める）

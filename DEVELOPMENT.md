# 開発

ビルド・起動・テスト・配布物の作り方。

## 技術スタック

- backend: Rust + axum
  - DB: SQLite (sqlx)
  - 設定: `config.toml` + `directories`
  - ロギング: tracing
  - 認証: tower-sessions + argon2
  - OpenAPI 仕様生成: utoipa
  - システムトレイへの常駐: tao + tray-icon
  - アプリのウィンドウ: wry (OS の WebView)
  - frontend の埋め込み配信: rust-embed
- frontend: SvelteKit (SPA モード, `adapter-static`) + TypeScript
  - UI: shadcn-svelte (bits-ui) + Tailwind CSS v4
  - API クライアント: openapi-fetch + openapi-typescript
  - i18n: Paraglide (`en` / `ja`)
  - テスト: vitest (unit) + Playwright (e2e)
- パッケージ管理: pnpm (frontend)
- タスクの実行: just 1.56 以上 (`dev-backend` などが、式を渡したレシピの `[env]` 属性を使うため)

## セットアップ

Linux では、ウィンドウとトレイのビルドに WebKitGTK と GTK とトレイの開発用のパッケージが必要 (Ubuntu は `libwebkit2gtk-4.1-dev`・`libgtk-3-dev`・`libayatana-appindicator3-dev`、Arch Linux は `webkit2gtk-4.1`・`libayatana-appindicator`)。

```sh
just install   # frontend の依存関係と lefthook の hook をインストール (pnpm)
```

第三者のライセンス表示を作成するのに cargo-about が必要 (フロントエンドのビルドのたびに `just licenses` と同じものが流れる)。

```sh
cargo install --locked cargo-about@0.9.3 --features cli   # `--features cli` が無いとコマンドが入らない
```

`just install` で lefthook の hook が有効になる。
`git commit` 時に、コミットする内容を整形する (`cargo fmt` と oxfmt と同じ結果)。

- 整形するのは、コミットに入るファイルのうち、ステージした内容だけ (`scripts/format-staged.mjs`)。ステージしていない変更は、コミットに入れず、作業フォルダに残す。
- 整形できないファイル (構文の誤り、`pnpm install` をしていない worktree など) は、知らせて、そのままコミットする。
- `git add -N` をしただけのファイルと、一部だけをステージしたファイルが両方あると、lefthook がコミットを止める (evilmartians/lefthook #1561。変更は失われない)。`git add -N` のファイルを `git add` するか `git reset -- <ファイル>` で外して、コミットし直す。
- rebase や、衝突なしのマージでは整形しない。崩れは push の前と CI の検査が止めるので、`just fmt` で整形してコミットする。

`git commit` 時に `src/**/*.rs`(・`migrations/**/*.sql`)の変更があれば
`openapi.json` / `schema.d.ts` / `.sqlx/` の再生成漏れを自動検知する。
`git push` 時には整形 (`just fmt-check`) だけを確認する。
[oxfmt](https://oxc.rs/docs/guide/usage/formatter.html) は、バージョンを上げると整形の結果が変わることがあるので、`frontend/package.json` でバージョンを固定する。
上げるとき (Dependabot が、ほかの依存と分けた PR を作る) は、そのブランチで `just install` と `just fmt` を実行し、変わったファイルも同じ PR に入れる。
`just ci` (フォーマット→lint→型検査→生成物→test→build→e2e) は、GitHub Actions の CI が PR ごとに実行する (`.github/workflows/ci.yml`)。
PR の CI が使うキャッシュ (Rust の依存のビルド結果・ライセンス表示・apt のパッケージ) は、main への push のとき (か手動の実行) に `.github/workflows/ci-cache.yml` が作る。
PR の中で作ったキャッシュは、ほかの PR から読めないため。

### GitHub Actions の部品

ワークフローが `uses:` で使う部品 (アクション) は、部品が中で使う部品も含めて、`.github/workflows/actions.lock` に記録したコミットのものだけが動く ([ワークフローの lockfile](https://docs.github.com/en/actions/concepts/security/workflow-dependency-lockfiles))。
作者のアカウントが乗っ取られてタグが差し替えられても、別のコードを動かさないため。

`uses:` を足す・変える・消すときと、ワークフローのファイルを足す・消すときは、lockfile を作り直して一緒にコミットする。忘れると、PR の CI の確認 (`gh actions-lock --verify`) が失敗する。

```sh
gh extension install github/gh-actions-lock --pin v<バージョン>   # 初回だけ。バージョンは ci.yml の github/gh-actions-lock と揃える
gh actions-lock                                                  # uses: と actions.lock を書き換える。actions.lock は手で直さない
```

- ci.yml の `github/gh-actions-lock` が上がったら、手元も `gh extension remove actions-lock` で外して、同じバージョンを入れ直す。
- 公開から1日たっていないバージョンに固定されたら (`was released 12h ago` のように出る)、`uses:` を1つ前のバージョンに書き換えて、もう一度実行する。
- バージョンのタグで指した部品は、Dependabot の月1回の PR が `uses:` と `actions.lock` を一緒に上げる。
- ブランチで指した `dtolnay/rust-toolchain@master` だけは、Dependabot が上げない。上げるときは `gh actions-lock --relock` を実行し、`actions.lock` の差分がこの部品だけであることを確認する。ほかの部品のコミットも変わっていたら、タグが差し替えられているので、コミットせずに理由を調べる。入る Rust は、上げなくても最新の stable になる。

## 開発

```sh
just dev-backend   # サーバーを起動する (サーバーだけの exe `weblav-service` で動かし、トレイは出さない。`frontend/build/` がなければ frontend をビルド。画面は frontend/build/ のものを配る)
```

- `WEBLAV_HOME` に元の clone の `data/dev-runtime/` がセットされる。
  git worktree の中でも、`just` のコマンドは元の clone の `data/` を使う (`justfile` の `data_dir`)。
- CLI は `just dev-cli <引数>` で開発版の `weblav-cli` に渡す (例: `just dev-cli --create-user admin --admin`)。
- clone・pull したら、`just check`・`just ci` の前に一度 `just frontend-build` を流す。
  依存の入れ忘れにも気づけるうえ、paraglide の生成物 (`frontend/src/lib/paraglide`、Git 管理外) が作成し直される。
  この生成物は vite のビルドのときにしか作成されず、古いままだと、足したメッセージのキーが見つからず `check` が止まる。
  `just dev-backend` は `frontend/build/` があればビルドを飛ばすので、作成し直しにはならない。
- 画面を直しながら HMR で見るときは、`just dev-backend` を起動したまま、別の端末で `cd frontend && pnpm run dev` を流す (`/api` は backend に渡る)。
- 開発用 DB を作成してある元の clone では、pull・rebase の後に lefthook (post-merge・post-rewrite) が `just dev-db-migrate` で増えたマイグレーションを当てる (要 sqlx-cli。→ 下の「sqlx (コンパイル時クエリチェック)」)。
  `sqlx::query!` はビルドの時点で開発用 DB を見るので、未適用のマイグレーションがあると `no such table` でビルドが止まる。
  起動時のマイグレーションはビルドの後なので、`just dev-backend` では当たらない。それ以外で `migrations/` が増えたとき (ブランチを切り替えたとき・衝突を解いて完了したマージなど) は、`just dev-db-migrate` を手で実行する。

### sqlx (コンパイル時クエリチェック)

`sqlx::query!`/`query_as!` は SQL をコンパイル時に検証する。
検証結果は `.sqlx/` にキャッシュされる。

クエリを追加・変更したときは開発用 DB が必要だ。
pre-commit hook(lefthook)が `src/**`(・`migrations/**`)の変更のたびに
`just sqlx-prepare` を実行して差分を確認するため、早めに作成しておくとよい。
`.env` は `cargo sqlx` を直に実行するときに使う (`just` のコマンドは `justfile` の `DATABASE_URL` を使う):

```sh
# 次の2行は元の clone (git worktree でない方) で流す
cp .env.example .env
mkdir -p data/dev-runtime && cargo sqlx database setup  # migrations/ を適用した開発用 DB を作成
just sqlx-prepare                                       # .sqlx/ を再生成する (クエリ変更のたびに実行してコミット)
```

再生成漏れは pre-commit hook(lefthook)と GitHub の CI が検知する。
CI の `just ci` は `SQLX_OFFLINE=true` で実行し (`.github/workflows/ci.yml`)、キャッシュで検査する。
手元の `just ci` は開発用の DB を見るので、検知しない。

この DB (`data/dev-runtime/weblav.db`) は `just dev-backend` が使う DB と同じもの。
`.env` の `DATABASE_URL` は相対パスなので、git worktree の中では開けない。
`just` のコマンドは絶対パスで渡し直すので (`justfile` の `DATABASE_URL`)、worktree でもそのまま使える。
`cargo sqlx database setup`・`cargo sqlx migrate run` は元の clone で実行する。
worktree で `cargo check` などを直に実行するときは `SQLX_OFFLINE=true` を付ける。
マイグレーション追加は `cargo sqlx migrate add <name>`。sqlx-cli のインストールは
`cargo install sqlx-cli --no-default-features --features sqlite`。

### 注意すること

- **`.sqlx` の再生成漏れ**。
  スキーマを変えると、既存の `sqlx::query!` が全て再チェックの対象になる。
  `just sqlx-prepare` をコミットのたびに実行する。
  検知するのは lefthook と GitHub の CI (→ docs/architecture.md「アーキテクチャ」)。
  マイグレーションを書いたら、先に `sqlx migrate run` で開発用 DB に当ててから `cargo check` する。
- **開発用の DB は `data/dev-runtime/weblav.db` の1つ**。
  sqlx のコンパイル時検査 (`DATABASE_URL`) と `just dev-backend` (`WEBLAV_HOME` 配下) が共用する。
- **適用済みのマイグレーションを書き換えたら、DB を消さないと起動しない**。
  sqlx は `_sqlx_migrations` にチェックサムを記録しており、内容が変わると
  `migration <version> was previously applied but has been modified` で止まる。
  手順は「起動中の WebLAV を止める → DB とその `-wal` / `-shm` を消す → 当て直す」。
  `data/dev-runtime/session.key` は消さなくてよい。
  ほかの環境に渡って適用されたマイグレーションは、編集も改名もせず、変更は新しいファイルとして足す (→ docs/architecture.md「スキーマ」)。
- **公開範囲の継承を取りこぼさない**。
  祖先の判定は、単体で開く全経路 (グループ・フォルダー・ファイル配信・アーカイブ) が `ensure_viewable` を呼ぶ (→ docs/access.md「祖先のグループを辿る」)。
- **公開範囲の比較を SQL に持ち込まない**。
  `visibility` は TEXT で保存しており、SQLite の文字列比較は `'authenticated' < 'public'` となる。
  レベルの順序 (`public` < `authenticated`) と逆になるため、`WHERE visibility < ?` は黙って期待と反対の結果を返す。
  順序の定義は `Visibility` の `Ord` ただ1つに保ち、比較は Rust 側で行う。
- **テストや画面の撮影の一時ディレクトリを `std::env::temp_dir()` / `tmpdir()` に置かない**。
  整理漏れが目に付かない場所に溜まるため。
  Rust のテストは `test_support::project_temp_dir` か `CARGO_TARGET_TMPDIR`、`just flip-videos` のフィクスチャは `target/` 配下を使う。
- **アーカイブの走査と更新の競合**。
  再スキャンの per-archive 排他を `path` の更新・削除にも掛ける。
  `path` を変更したら `archive_items` を全削除する。
  忘れると、変更前の公開フラグが変更後の無関係なファイルへ引き継がれる (→ docs/archive.md「スキャン」)。

## テスト

```sh
just test        # テスト実行 (cargo test + node --test + vitest)
just e2e-local   # E2E を実行する。テストごとに使い捨ての backend (一時 WEBLAV_HOME・空きポート) を起動する。開発用 DB は使わない
just ci-check    # frontend-build → fmt-check → lint → check → api-types-check → test
just ci-app      # frontend-build → build → e2e-local
just ci          # ci-check → ci-app を一括実行 (CI が流す)
```

`just ci` が 15 分を超える機械 (Nano の Windows) では、`just ci-check` と `just ci-app` を別々に実行する。
間にほかの重い処理を挟め、時々落ちるテストや環境のせいで落ちたときに、落ちたほうだけをやり直せるため。
同じコミットで両方が通れば、`just ci` が通ったのと同じ。落ちてコードを直したら、両方をやり直す。

vitest と Playwright は、落ちたテストを2回まで実行し直す。
実行し直して通ったテストは最後に出る (vitest は `⚠ Flaky test` の行、Playwright は集計の `N flaky`。GitHub Actions では注記にもなり、vitest は警告、Playwright は落ちた回のエラーと集計の flaky の数)。
時々落ちているので、出たら原因を調べて直す。
CI では、落ちたときの画面と trace を成果物 `test-failure-records` に上げる。

`just e2e-local` は、Playwright の WebKit が求めるライブラリの無いマシン (Arch Linux など) では WebKit を外して流し、最後に `⚠ WebKit は流していない` と出す。
そのときの WebKit は PR の CI で見る。CI では外さない。

Windows の `just` は、cargo を `scripts/cargo-retry.mjs` から実行する。
C++ のコンパイラが書いた `.o` を、ほかのプロセスが読んでいるとまれに失敗する (C1056) ので、そのときだけ2回までやり直し、`⚠ Flaky test` の行を出す。

### vitest の並列の数

vitest は、画面のテストのファイルごとにページを開き、既定では論理 CPU の数より1つ少ない数まで同時に開く。
Nano ではそれが多すぎるので、測った数を `frontend/vite.config.ts` の `MEASURED_TEST_WORKERS` に書いて使う。表に無い機械は既定のまま。
待ちの時間切れや flaky が出たら、`pnpm exec vitest run --project client --maxWorkers <数>` で測って表に足す。

Nano (Core i5-1130G7、4 コア・8 論理 CPU) で測った結果 (2026-12-28):

| 同時に開く数 | すべてのテストの秒 (回ごと) | 最初のクリックの ms (中央値 / 最大) |
| -----------: | --------------------------: | ----------------------------------: |
|     7 (既定) |                     68 / 39 |                          680 / 4201 |
|            4 |                     40 / 30 |                           236 / 840 |
|            3 |                     37 / 27 |                        測っていない |
|            2 |                     32 / 30 |                           111 / 289 |

最初のクリックは、音声のプレイヤーを出して押すだけのテストを 80 ファイル並べて、2回測ったうちの大きいほう。
ほかの重い処理と重なると、既定の数では最大 10.6 秒かかり、`actionTimeout` (10 秒) に届く。

### e2e の並列の数

Playwright のワーカーの数は、機械ごとに測った数を `frontend/playwright.config.ts` の `MEASURED_WORKERS` に書いて使う。
機械のキーは、CI (`CI` がある) なら `ci`、それ以外はホスト名 (最初の `.` より前を小文字にしたもの。macOS ではネットワークによって `.local` などが付くため)。
対象は手元 (`local`) だけ (e2e はどれもテストごとに起動する使い捨ての backend に当て、デプロイ先は無い)。
機械の大きさから数を出す式にしないのは、1台で測った係数がほかの機械に合わないため (Aero で決めた式では、4 vCPU の CI が 1 になった)。

| 機械                 | ワーカー | 根拠                      |
| -------------------- | -------: | ------------------------- |
| Aero (`aero-13be`)   |        4 | 下の「Aero で測った結果」 |
| Nano (`x1-nano-g1`)  |        2 | 下の「Nano で測った結果」 |
| CI (`ubuntu-latest`) |        2 | 下の「CI の記録」         |

表に無い機械 (mac など) は 2 で流す。測ったどの機械でも崩れなかった、いちばん少ない数のため。ランナーの既定 (論理 CPU の半分) は、メモリを見ず、Aero の 8 のように使えるメモリが尽きる数になることがあるので使わない。
そこで初めて流すときか、待ちの時間切れや接続の切断でまとめて落ちる・flaky が増える・遅くなるようになったときに測って、表に足す。
測った機械でも、同じことが起きたときと、テストや画面が増えて1つのワーカーのメモリが増えたときは測り直す。
その回だけ変えるときは `E2E_WORKERS=<数>` を付ける (測るときもこれで変える)。

測り方は、ワーカーの数を 2 から倍々に増やして1回ずつ流し、崩れた (落ちた・流し直しが多い・使えるメモリの底が 1 GB を下回った) か速くならなくなった所で止め、最速の数の両隣の間を詰め、最速から 5% 以内で最も少ない数をさらに2回流して確かめる。

#### Aero で測った結果 (2026-12-12)

- 機械: Aero (Ryzen 7 7735U、8 コア・16 論理 CPU、メモリ 15 GB)。測っている間も、ほかのセッションが 10 GB ほどを使っていた (測り始めの使えるメモリは 5 GB)
- 対象: Chromium (`e2e`) と Firefox (`firefox`) の 215 件を順に流した所要時間の合計。WebKit は Aero (Arch) では Playwright が求めるライブラリが無く起動しないので、CI でしか流れず、測っていない
- 流し直しは設定どおり2回まで

| ワーカー |   秒 (回ごと) | 落ちた / flaky / 流し直し | 使えるメモリの底 MB | 崩れず |
| -------: | ------------: | ------------------------: | ------------------: | :----: |
|        2 |           293 |                 0 / 0 / 0 |                2930 |  はい  |
|        4 | 250・249・253 |                 0 / 0 / 0 |          1357〜2025 |  はい  |
|        6 |           265 |                 0 / 0 / 0 |                1025 |  はい  |
|        8 |           290 |                 0 / 0 / 0 |                 214 | いいえ |

4 で最速で、それより増やすと遅くなる。backend も同じ機械で動き、テストのファイルごとに1つのワーカーなので (16 ファイル)、先に頭打ちになる。
8 は通ったが、使えるメモリの底が 1 GB を下回り、スワップに入る所にいた。

#### Nano で測った結果 (2026-12-23)

- 機械: Nano (Core i5-1130G7、4 コア・8 論理 CPU、メモリ 16 GB、Windows 11)。測り始めの使えるメモリは 7.9 GiB
- 対象: Chromium (`e2e`)・WebKit (`webkit`)・Firefox (`firefox`) の 72 件 (うち 3 件は skip) を通しで流した所要時間
- 書体の woff2 を gzip で圧縮し直すのをやめる前の版で測った

| ワーカー |                     秒 (回ごと) | 落ちた / flaky | 通ったか |
| -------: | ------------------------------: | -------------: | :------: |
|        1 | > 181 (54 件目までで打ち切った) |              - |   遅い   |
|        2 |             176.2・187.7・189.1 |          0 / 0 |   はい   |
|        4 |                    171.7・197.3 |          0 / 0 |   はい   |
|        6 |                           179.4 |          0 / 2 |  いいえ  |

2 と 4 の差は回ごとの揺れの中に収まるので、少ない 2 にする。3・5・8 のワーカーと、使えるメモリの底は測っていない。

#### CI の記録

CI では測っておらず、ランナーの既定の 2 (4 vCPU) で長く崩れずに流れていた記録から決めた。

- 2026-12-06〜12 の CI の 27 回が、どれも 2 ワーカーで落ちずに通った。3つのブラウザーを流すようになった 2026-12-11 からの 4 回は、e2e の合計が 8.7〜13.3 分で、flaky は 4 回を合わせて 1 件
- 1 ワーカーにした回 (2026-12-12) は 12.1 分で、同じ日の 2 ワーカーの回 (8.7・9.0 分) より遅かった

## ビルド

```sh
just build  # frontend をビルドしてから release バイナリをビルド (`just --list` には出ない内部用。打てば動く)
```

サインアップ UI はない。最初の管理者は `just dev-cli --create-user <name> --admin` で作成する。以降のユーザーは管理画面 (`/admin/users`) から足す。
管理者がパスワードを忘れたときは、リカバリコードでログイン画面から再設定する (→ docs/access.md「リカバリコード」)。

## 配布

(→ `docs/distribution.md`)

```sh
just msix         # Windows: dist/weblav-v<version>.msix を作る (build → makeappx、試しに入れるための自己署名つき)
just install-windows  # Windows: 試しの MSIX を作って上から入れ直す (動いていれば、ウィンドウを開かずに自動で戻る。止まっていれば起動しない)
just bundle-mac   # (`just --list` には出ない内部用。打てば動く) macOS: target/release/bundle/WebLAV.app を作る。手元で常用するためのもので、配る版は just release-mas
just install-mac  # macOS: .app を作って /Applications に入れ直す (起動はしない)
just install-linux  # Linux: ~/.local/bin に入れ直し、ランチャーの項目を置く (起動はしない)
```

- Windows は Microsoft Store の MSIX だけで配る。
- ビルドは Windows 実機で手動で行う (CI は配布物を作成しない)。Windows SDK が必要だ。
- WebLAV はログインした人のシステムトレイに常駐し、サーバーを同じプロセスで動かす (→ `docs/distribution.md`「常駐 (Windows)」)。
- exe のバージョン・アイコンは `build.rs` (`winresource`) が毎回埋め込む
  (`[package.metadata.winresource]`、`Cargo.toml`)。
- アイコンの絵 (`assets/icon.svg`、macOS のメニューバー用は `assets/tray-icon-mac.svg`) を直したら `just generate-icon` で
  `assets/icon.ico`・`assets/tray-icon-64.rgba`・`assets/tray-icon-mac-64.rgba`・`assets/msix/*.png`・
  `frontend/src/lib/assets/favicon.svg`・`frontend/static/` の `apple-touch-icon.png` と `icon-*.png` を作成し直してコミットする
  (Node製のスクリプトなので Mac でも実行できる)。
- ダブルクリック起動 (システムトレイに常駐) はコンソールを出さない (`windows_subsystem = "windows"`、リリースビルドのみ)。
  そのためコマンドプロンプトからは CLI として使えず、CLI はコンソール用の別 exe `weblav-cli` に分けてある (全 OS 共通)。
  `weblav-cli` は開発・テスト用で、リリース版 (MSIX・.app) には入れない。

## 設定とデータの置き場所

- `WEBLAV_HOME` が設定されていればそのディレクトリ直下
- なければ `directories` crate が解決する OS 標準のアプリデータディレクトリ配下
  - macOS: `~/Library/Containers/com.amiiby.weblav/Data/Library/Application Support/com.amiiby.weblav/` (.app はサンドボックスで動くため。`weblav-service` は `~/Library/Application Support/com.amiiby.weblav/`)
  - Linux: `~/.config/weblav/` (設定) / `~/.local/share/weblav/` (データ)
  - Windows: `%APPDATA%\amiiby\weblav\config\` (設定) / `%LOCALAPPDATA%\amiiby\weblav\data\` (データ)。
    MSIX で入れたときは、どちらも `%LOCALAPPDATA%\Packages\<パッケージ名>\LocalCache\{Roaming,Local}\` の下にリダイレクトされる (→ `docs/distribution.md`「MSIX (Windows)」)

`config.toml` がなければ既定値で起動する。パス・項目・既定値は `config.example.toml` を参照。

## CLI

`weblav-cli` は開発・テスト用 (リリース版には入らない)。

```
weblav [--background]                      システムトレイに常駐し、サーバーを同じプロセスで動かす (`--background` はウィンドウを開かない。ログイン時の自動起動が付ける)
weblav-service                             サーバーだけを動かす (Ctrl+C / SIGTERM まで動く。開発と e2e 用)
weblav-cli --create-user [<name>] [--admin]  ユーザーを作成する (名前を省くと対話入力、パスワードは常に対話入力)
weblav-cli --openapi                       OpenAPI 仕様 (JSON) を標準出力に書き出す
weblav-cli -v | --version                  バージョンを表示する
```

## API

`/api/v1` 配下。仕様は `openapi.json` (コミット対象)。
API を変更したら `just api-types` で型を再生成してコミットする。
再生成漏れは pre-commit hook(lefthook)と `just ci` (CI が実行する) の両方で検知する。

エラーは常に `{"error":{"code":"...","message":"..."}}` の形で返る。
ただしこれは `fetch` から呼ぶクライアント向けの契約で、**ブラウザーが URL を直接開く経路 (ファイルのダウンロード) だけは画面へリダイレクトする** (→ `docs/architecture.md`「エラーの契約と表示言語」)。

## その他のコマンド

```sh
just openapi     # openapi.json を生成 (`just --list` には出ない内部用。打てば動く)
just api-types   # openapi.json から frontend 用の TypeScript 型を生成
just sqlx-prepare # sqlx::query! 系マクロのオフラインキャッシュ (.sqlx/) を再生成 (要 開発用 DB)
just licenses    # Rust の依存のライセンス表示 (frontend/static/third-party-licenses/rust.json。git 管理外) を作る。フロントエンドのビルドが毎回流すので、ふだんは必要ない (要 cargo-about)
just fmt         # コード整形 (cargo fmt + oxfmt。frontend と e2e・scripts)
just lint        # Lint (clippy + eslint + 表記の検査)
just check       # フロントエンドの型検査 (svelte-check。Rust の型検査は lint の clippy が兼ねる)
just clean       # ビルド成果物を削除
```

コマンド一覧は `just --list` でも確認できる (`build`・`openapi`・`bundle-mac` は内部用で出ない)。

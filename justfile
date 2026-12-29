set windows-shell := ["cmd.exe", "/c"]

frontend_dir := "frontend"
# git 管理外の data/ (開発用の DB・設定・テスト用のコンテンツ)。git worktree の中からでも元の clone のものを使う。
# worktree ごとに写すと、DB と設定が分かれるため (frontend/scripts/data-dir.ts と同じ)。
data_dir := join(parent_directory(`git rev-parse --path-format=absolute --git-common-dir`), "data")
# sqlx のマクロと sqlx-cli が見る開発用の DB。.env の相対パスは worktree からは開けないので、絶対パスで上書きする。
# `sqlite://C:/...` だと URL の解析で `C:` がホストとポートに取られるため、スラッシュを付けない形にする
dev_db := data_dir / "dev-runtime" / "weblav.db"
export DATABASE_URL := "sqlite:" + dev_db
# DATABASE_URL があるとマクロは DB につなぎに行くので、DB をまだ作っていない clone では .sqlx/ のキャッシュを読ませる。
# 呼び出し側 (CI など) が渡した値はそのまま使う
export SQLX_OFFLINE := env("SQLX_OFFLINE", if path_exists(dev_db) == "true" { "false" } else { "true" })
bin_name := "weblav"
# Windows では、まれな C1056 のときだけビルドをやり直す (→ scripts/cargo-retry.mjs)
cargo := if os() == "windows" { "node scripts/cargo-retry.mjs cargo" } else { "cargo" }
# e2e/ と scripts/ も frontend の設定で整形する。oxfmt は `..` を含むパスを受け付けないので、リポジトリの直下から実行する
oxfmt := "node " + frontend_dir + "/node_modules/oxfmt/bin/oxfmt -c " + frontend_dir + "/.oxfmtrc.jsonc " + frontend_dir + " e2e scripts"

# 使えるコマンド一覧を表示
default:
    @just --list

# frontend の依存関係と lefthook の hook をインストールする
[group('開発')]
install:
    pnpm install
    cd {{ frontend_dir }} && pnpm install
    cd {{ frontend_dir }} && pnpm exec playwright install chromium webkit firefox

# SvelteKit(SPA) をビルドして frontend/build/ に出力
[group('生成')]
frontend-build:
    cd {{ frontend_dir }} && pnpm run build

# frontend をビルドしてから release バイナリをビルド
[private]
build: frontend-build
    {{ cargo }} build --release

# VM の確認の --no-build が、古いアプリで確認しないために見る印を置く。ビルドより先に流し、できたら同じ名前で finish を流す
[private]
start-build recipe:
    node scripts/build-stamp.mjs start {{ recipe }}

# assets/icon.svg・tray-icon-mac.svg から exe・システムトレイ・メニューバー・MSIX・ブラウザーのタブ・スマートフォンのホーム画面用の画像 (assets/icon.ico・tray-icon-64.rgba・tray-icon-mac-64.rgba・msix/*.png・frontend の favicon・apple-touch-icon.png・icon-*.png) を再生成する
[group('生成')]
generate-icon:
    pnpm run generate:icon

# ビルドはWindows 実機で手動で行う想定 (→ docs/distribution.md)。検査は流さない。main に入るものは CI が
# `just ci` を通しているので、main で作れば検査済みのものになる (ほかのブランチで作ると検査を通らない)。
# 証明書は先に installer/msix/new-test-cert.ps1 で作っておく (→ docs/distribution.md「MSIX (Windows)」)。
# Store に上げる版は `just msix --store` で、Store の発行元のまま署名せずに作る (dist/weblav-v<version>-store.msix)。
# Windows版の MSIX を作る (dist/weblav-v<version>.msix、要: Windows SDK)。試しに入れるための自己署名の証明書で署名する
[group('配布')]
[windows]
msix *args: build
    node scripts/msix.mjs {{ args }}

# 試しの MSIX を作ってこの PC に上から入れ直す (データとログイン時の起動の設定は残る)。動いていれば、ウィンドウを開かずに自動で戻る。止まっていれば起動しない
[group('配布')]
[windows]
install-windows: (msix "--install")

# macOS 版の .app を作る (target/release/bundle/WebLAV.app)。Apple Development の証明書 (なければ ad-hoc) で署名し、手元で常用するためのもの。配る版は release-mas・release-mac (→ docs/distribution.md「ビルド・配布の方法」)
[private]
[macos]
bundle-mac: (start-build "bundle-mac") build
    node scripts/bundle-mac.mjs
    node scripts/build-stamp.mjs finish bundle-mac

# 公証とアップロードに使う Apple Account とアプリ用パスワードをキーチェーンに登録する
[group('配布')]
[macos]
mac-credentials:
    node scripts/release-mac.mjs --store-credentials

# 要: Apple Distribution と Mac Installer Distribution の証明書、環境変数 APPLE_PROVISIONING_PROFILE と (上げるとき) キーチェーンの認証情報 (→ docs/distribution.md「Mac の配るバージョン」)
# ユニバーサル版を Mac App Store 向けに署名して pkg にし、App Store Connect に上げる。--no-upload で上げずに pkg までにする
[group('配布')]
[macos]
release-mas *args:
    node scripts/release-mac.mjs --app-store {{ args }}

# 要: Developer ID Application の証明書とキーチェーンの認証情報 (→ docs/distribution.md「Mac の配るバージョン」)
# ユニバーサル版を Developer ID で署名・公証し、DMG を target/release-mac/<版>/ に置く。Mac App Store の審査が通らないときだけ使う
[group('配布')]
[macos]
release-mac:
    node scripts/release-mac.mjs

# 動いている WebLAV を SIGTERM で止め、終わるまで待つ (トレイは受けて片付けないので、処理中のリクエストは切れる)
[private]
[unix]
stop-weblav:
    -pkill -U "$(id -u)" -x weblav
    for _ in $(seq 50); do pgrep -U "$(id -u)" -x weblav >/dev/null || exit 0; sleep 0.2; done; echo "WebLAV が10秒たっても終わりません" >&2; exit 1

# macOS 版の .app を作って /Applications に入れ直す。動いていた WebLAV は止まったままにし、起動は使う人がする
[group('配布')]
[macos]
install-mac: bundle-mac stop-weblav
    rm -rf /Applications/WebLAV.app
    cp -R target/release/bundle/WebLAV.app /Applications/

# macos-check-vm が VM に送る、確かめ用の WebLAV Check を作る。作った後は macos-check-vm に --no-build を付けて流す (→ e2e/README.md「ビルドと確認を分ける」)
[group('検査')]
[macos]
macos-check-build: (start-build "macos-check-build") build
    node scripts/bundle-mac.mjs --check
    node scripts/build-stamp.mjs finish macos-check-build

# vm-checks の流し手で macOS の VM を起こし、確かめ用の WebLAV Check を送って、OS とつながる所 (メニューバー・アプリのウィンドウ・
# フォルダー選択の窓・ログイン項目・ごみ箱・NAS など) を見る。手元の画面と入力は使わない。
# 例: just macos-check-vm macos-27 menu-bar。--no-build で作り直さない。詳細は e2e/README.md の「macOS の確認」
[group('検査')]
[macos]
macos-check-vm vm *args:
    node e2e/macos-vm-run.mjs {{ vm }} {{ args }}

# 撮影用の macOS の VM の中で、ウィンドウ・フォルダー選択の窓・メニューバーのメニューを、日本語と英語で撮る。
# 例: just macos-capture-vm macos-27 window。詳細は e2e/README.md の「ウィンドウを撮る」
[group('生成')]
[macos]
macos-capture-vm vm *args:
    node e2e/macos-capture-run.mjs {{ vm }} {{ args }}

# MSIX 版の確認のうち、VM の中では流せないもの (WACK・LAN の NAS の共有) を手元で見る。ほかは msix-check-vm で VM の中で流す。
# 確かめ用の別のパッケージを入れて動かし、回している間は常用の WebLAV を止め、終わっても起動し直さない。WACK と NAS で UAC の確かめの窓が出る。
# --no-build で作り直さない。引数でテストファイルを選べる (例: just msix-check wack)。詳細は e2e/README.md の「MSIX 版の確認」
[group('検査')]
[windows]
msix-check *args:
    cd e2e && node msix-run.mjs {{ args }}

# msix-check-vm が VM に入れる、確かめ用の MSIX を作る。作った後は msix-check-vm に --no-build を付けて流す (→ e2e/README.md「ビルドと確認を分ける」)
[group('検査')]
[windows]
msix-check-build: (start-build "msix-check-build") build
    node e2e/msix-build.mjs
    node scripts/build-stamp.mjs finish msix-check-build

# MSIX 版の確認のうち、画面・トレイ・マウスを使うもの (パッケージ・トレイ・アプリのウィンドウ・フォルダー選択の窓・ごみ箱・電源の切れた NAS・mDNS) を、
# Hyper-V の VM の中で、vm-checks の流し手で流す。手元の画面と入力は使わない。
# 例: just msix-check-vm win10-22h2 tray。詳細は e2e/README.md の「MSIX 版の確認」
[group('検査')]
[windows]
msix-check-vm vm *args:
    node e2e/msix-vm-run.mjs {{ vm }} {{ args }}

# Smart App Control がオンの Windows の VM に、Microsoft Store の公開中の版を入れて起動し、止められないことを見る。
# variant は、vm-checks の variants のうち Smart App Control をオンにした状態の名前 (例: just store-check-vm win11-26h2 sac)。
# 省くと VM のきれいな状態で流す。Store の署名は Store から入れたときにしか付かないので、手元で作った MSIX では見られない。
# 詳細は e2e/README.md の「Store の版の確認」
[group('検査')]
[windows]
store-check-vm vm variant='':
    node e2e/store-vm-run.mjs {{ vm }} {{ variant }}

# vm-checks の流し手で VM を起こし、配る .deb を入れて、OS とつながる所 (トレイ・ログイン時に起動・多重起動・フォルダー選択の窓・ごみ箱・NAS) を見る。
# .deb は、今のコミットと同じ中身で release-linux の workflow が作ったもの (--deb で別のものを指せる)。手元の画面と入力は使わない。
# 例: just linux-check-vm arch-hyprland tray。詳細は e2e/README.md の「Linux の確認」
[group('検査')]
[linux]
linux-check-vm vm *args:
    cd e2e && node linux-vm-run.mjs {{ vm }} {{ args }}

# ログイン時の起動 (XDG Autostart) は今の実行ファイルのパスを書くので、置き場所は毎回同じにする。
# .deb で配るまでの、開発する人の手元の常用版 (→ docs/distribution.md「ビルド・配布の方法」)。
# Linux 版を ~/.local に入れ直す。動いていた WebLAV は止まったままにし、起動は使う人がする
[group('配布')]
[linux]
install-linux: build stop-weblav
    install -Dm755 target/release/{{ bin_name }} ~/.local/bin/{{ bin_name }}
    install -Dm644 assets/icon.svg ~/.local/share/icons/hicolor/scalable/apps/weblav.svg
    mkdir -p ~/.local/share/applications
    printf '[Desktop Entry]\nType=Application\nName=WebLAV\nExec=%s\nIcon=weblav\nTerminal=false\nCategories=Network;\n' "$HOME/.local/bin/{{ bin_name }}" > ~/.local/share/applications/weblav.desktop

# frontend/build が無ければビルドする (内部用)
[private]
ensure-frontend-build:
    @{{ if path_exists(justfile_directory() / frontend_dir / "build") == "true" { "echo frontend/build exists" } else { "just frontend-build" } }}

# トレイは出さずに済むよう、サーバーだけの `weblav-service` を動かす。
# 開発版のサーバーを起動する (DBはdata/dev-runtime/配下、Ctrl+Cで止める)
[group('開発')]
[env("WEBLAV_HOME", data_dir / "dev-runtime")]
dev-backend: ensure-frontend-build
    cargo run --bin weblav-service

# 開発版のCLIを引数付きで起動する。--create-user/--openapi/-v等を渡す (DBはdev-backendと同じ)
[group('開発')]
[env("WEBLAV_HOME", data_dir / "dev-runtime")]
dev-cli *args: ensure-frontend-build
    cargo run --quiet --bin weblav-cli -- {{ args }}

# 開発用DBを使わないので、途中で落ちても汚さない。`just ci` (CI) から呼ばれる。
# E2Eブラウザーテストを実行する。テストごとに使い捨てのbackend (一時WEBLAV_HOME・空きポート) を起動する
[group('検査')]
e2e-local: ensure-frontend-build
    {{ cargo }} build --bin weblav-service
    cd {{ frontend_dir }} && node scripts/run-e2e.ts

# pull・rebase の後に lefthook (post-merge・post-rewrite) が流す。
# 開発用の DB に、まだ当てていないマイグレーションを当てる (DB が無い clone と worktree の中では何もしない)
[group('開発')]
dev-db-migrate:
    node scripts/dev-db-migrate.mjs

# DB は just dev-backend と同じもの (DATABASE_URL)。
# sqlx::query! 系マクロのオフラインキャッシュ(.sqlx/)を再生成する (クエリ変更時に実行してコミットする)
[group('生成')]
sqlx-prepare: ensure-frontend-build
    {{ cargo }} sqlx prepare -- --all-targets

# .sqlx/ が最新か確認する (再生成して差分・未追跡ファイルが無いことを見る)。pre-commit hook から呼ばれる
[group('検査')]
sqlx-prepare-check: sqlx-prepare
    node scripts/check-generated.mjs sqlx-prepare .sqlx/

# OpenAPI仕様(openapi.json)をサーバー起動なしで生成する
[private]
openapi: ensure-frontend-build
    {{ cargo }} run --quiet --bin weblav-cli -- --openapi > openapi.json

# openapi.json から frontend 用の TypeScript 型を生成する
[group('生成')]
api-types: openapi
    cd {{ frontend_dir }} && pnpm run generate:api-types

# API変更時に再生成を忘れるとレビュー・型検査どちらでも気づけない
# (既存フィールドの変更・削除でも型エラーにならない)ため、専用のチェックが要る。
# openapi.json / schema.d.ts が最新か確認する (再生成して差分が無いことを見る)。pre-commit hook と `just ci` から呼ばれる
[group('検査')]
api-types-check: api-types
    node scripts/check-generated.mjs api-types openapi.json frontend/src/lib/api/schema.d.ts

# フロントエンドのビルドが毎回流すので、ふだんは直接呼ばなくてよい。入力が変わっていなければ作り直さない。
# 配布物に入る Rust の依存のライセンス表示を作る (要: cargo-about。→ docs/third-party-licenses.md)
[group('生成')]
licenses:
    node scripts/generate-rust-licenses.mjs

# マニュアルの画像のうち、画面と仕組みの図を、使い捨ての backend で日本語と英語の両方で撮り直す (→ docs/help.md)。名前を渡すとその画像だけ、--lang=en でその言語だけを撮る (例: just manual-shots --lang=en roots-page settings-page)
[group('生成')]
manual-shots *names: frontend-build
    {{ cargo }} build --bin weblav-service
    cd {{ frontend_dir }} && node scripts/manual-shots.ts {{ names }}

# 名前を渡すと、その筋書きだけを撮る (例: just flip-videos browse admin。筋書きは frontend/scripts/flip-stories.ts)。
# 画面の操作を1つずつ撮り、1秒に1コマで切り替わる動画と、全コマを並べた一覧の画像 (.sheet.png) にする (要: ffmpeg。出力は docs/generated/flip/)
[group('生成')]
flip-videos *names: frontend-build
    {{ cargo }} build --bin weblav-service
    cd {{ frontend_dir }} && node scripts/flip-videos.ts {{ names }}

# ビルドより前に、原稿のフォルダーの指定を確かめる (相対パスはリポジトリの直下から)
[private]
spec-dir:
    @node -e "const d = process.env.WEBLAV_SPEC_DIR; if (!d || !require('fs').statSync(d, { throwIfNoEntry: false })?.isDirectory()) { console.error('WEBLAV_SPEC_DIR に仕様書の原稿のフォルダーを指定してください'); process.exit(1); }"

# アプリ仕様書を生成してmoに追加する (ブラウザーは開かない。要: mo。原稿のフォルダーを WEBLAV_SPEC_DIR で渡す)
[group('生成')]
spec: spec-dir frontend-build
    {{ cargo }} build
    cd {{ frontend_dir }} && node scripts/generate-spec.ts
    mo -R docs/generated/spec/ --target weblav-spec --no-open

# コードを整形する (cargo fmt + oxfmt)
[group('開発')]
fmt:
    cargo fmt
    {{ oxfmt }}

# フォーマット崩れがないか確認する (pre-push hook から呼ばれる。書き換えない)
[group('検査')]
fmt-check:
    cargo fmt --check
    {{ oxfmt }} --check

# Lint を実行する (clippy + eslint + 表記の検査)
[group('検査')]
lint: ensure-frontend-build
    {{ cargo }} clippy --all-targets -- -D warnings
    cd {{ frontend_dir }} && pnpm run lint
    node scripts/check-tailwind-arbitrary.mjs
    node scripts/check-long-vowel.mjs
    node scripts/check-parentheses.mjs
    node scripts/check-ui-text-rules.mjs
    node scripts/check-e2e-list.mjs

# フロントエンドを型検査する (svelte-check)。Rust の型検査は `lint` の clippy が兼ねる
[group('検査')]
check: ensure-frontend-build
    cd {{ frontend_dir }} && pnpm run check

# pnpm exec で呼ぶのは、format-staged.test.mjs が PATH の lefthook を使うため
# テストを実行する (cargo test + node --test + vitest)
[group('検査')]
test: ensure-frontend-build
    {{ cargo }} test
    pnpm exec node --test e2e/lib/foundation.test.mjs e2e/lib/build-freshness.test.mjs scripts/check-e2e-list.test.mjs scripts/check-ui-text-rules.test.mjs scripts/package-contents.test.mjs scripts/msix.test.mjs scripts/format-staged.test.mjs scripts/cargo-retry.test.mjs
    cd {{ frontend_dir }} && pnpm exec vitest run

# 先に frontend-build を流すのは、残っている frontend/build で ensure-frontend-build が飛ばされ、
# Paraglide の生成物が古いまま型検査に進まないようにするため (just は同じレシピを1回しか流さないので、ci の中では重ならない)。
# `just ci` の前半: 配るビルドをせずに分かるもの (フォーマット→lint→型検査→生成物→test)
[group('検査')]
ci-check: frontend-build fmt-check lint check api-types-check test

# e2e は build の後に置き、その時点のフロントで流す。
# `just ci` の後半: 配る形のビルドと、画面の E2E (build→e2e)
[group('検査')]
ci-app: build e2e-local

# 1回が長くなる機械では、ci-check と ci-app に分けて流す (→ DEVELOPMENT.md「テスト」)。
# 一連の品質チェック (フォーマット→lint→型検査→生成物→test→build→e2e)。CI (GitHub Actions) が PR ごとに流す
[group('検査')]
ci: ci-check ci-app

# ビルド成果物を削除する
[group('開発')]
[unix]
clean:
    cargo clean
    rm -rf {{ frontend_dir }}/build {{ frontend_dir }}/.svelte-kit

[windows]
clean:
    cargo clean
    if exist {{ frontend_dir }}\build rmdir /s /q {{ frontend_dir }}\build
    if exist {{ frontend_dir }}\.svelte-kit rmdir /s /q {{ frontend_dir }}\.svelte-kit

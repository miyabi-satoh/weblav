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
# 使っているレシピを数えるため、data/just-usage.tsv を作ったマシンでだけ、起動のたびに1行足す (scripts/just-usage.mjs)。
# just は変数をレシピより先に評価するので、どのレシピを打っても通る。node が無くても just を止めないよう 0 で終える (sh と cmd で同じ書き方)。
_usage := if path_exists(data_dir / "just-usage.tsv") == "true" { `node scripts/just-usage.mjs || exit 0` } else { "" }

# 使えるコマンド一覧を表示
default:
    @just --list

# frontend の依存関係と lefthook の hook をインストールする
install:
    pnpm install
    cd {{ frontend_dir }} && pnpm install
    cd {{ frontend_dir }} && pnpm exec playwright install chromium webkit firefox

# SvelteKit(SPA) をビルドして frontend/build/ に出力
frontend-build:
    cd {{ frontend_dir }} && pnpm run build

# frontend をビルドしてから release バイナリをビルド
build: frontend-build
    cargo build --release

# release ビルドしてバイナリを起動
[unix]
run: build
    ./target/release/{{ bin_name }}

[windows]
run: build
    .\target\release\{{ bin_name }}.exe

# assets/icon.svg・tray-icon-mac.svg から exe・システムトレイ・メニューバー・MSIX・ブラウザーのタブ用の画像 (assets/icon.ico・tray-icon-64.rgba・tray-icon-mac-64.rgba・msix/*.png・frontend の favicon) を再生成する
generate-icon:
    pnpm run generate:icon

# ビルドはWindows 実機で手動で行う想定 (→ docs/distribution.md)。検査は流さない。main に入るものは CI が
# `just ci` を通しているので、main で作れば検査済みのものになる (ほかのブランチで作ると検査を通らない)。
# 証明書は先に installer/msix/new-test-cert.ps1 で作っておく (→ docs/distribution.md「MSIX (Windows)」)。
# Store に上げる版は `just msix --store` で、Store の発行元のまま署名せずに作る (dist/weblav-v<version>-store.msix)。
# Windows版の MSIX を作る (dist/weblav-v<version>.msix、要: Windows SDK)。試しに入れるための自己署名の証明書で署名する
[windows]
msix *args: build
    node scripts/msix.mjs {{ args }}

# 試しの MSIX を作ってこの PC に上から入れ直し、起動し直す (データとログイン時の起動の設定は残る)
[windows]
install-windows: (msix "--install")

# macOS 版の .app を作る (target/release/bundle/WebLAV.app)。証明書なしの署名で、手元で常用するためのもの。配る版は release-mas・release-mac (→ docs/distribution.md「ビルド・配布の方法」)
[macos]
bundle-mac: build
    node scripts/bundle-mac.mjs

# 公証とアップロードに使う Apple Account とアプリ用パスワードをキーチェーンに登録する
[macos]
mac-credentials:
    node scripts/release-mac.mjs --store-credentials

# 要: Apple Distribution と Mac Installer Distribution の証明書、環境変数 APPLE_PROVISIONING_PROFILE と (上げるとき) キーチェーンの認証情報 (→ docs/distribution.md「Mac の配るバージョン」)
# ユニバーサル版を Mac App Store 向けに署名して pkg にし、App Store Connect に上げる。--no-upload で上げずに pkg までにする
[macos]
release-mas *args:
    node scripts/release-mac.mjs --app-store {{ args }}

# 要: Developer ID Application の証明書とキーチェーンの認証情報 (→ docs/distribution.md「Mac の配るバージョン」)
# ユニバーサル版を Developer ID で署名・公証し、DMG を target/release-mac/<版>/ に置く。Mac App Store の審査が通らないときだけ使う
[macos]
release-mac:
    node scripts/release-mac.mjs

# 動いている WebLAV を SIGTERM で止め、終わるまで待つ (トレイは受けて片付けないので、処理中のリクエストは切れる)
[private]
[unix]
stop-weblav:
    -pkill -U "$(id -u)" -x weblav
    for _ in $(seq 50); do pgrep -U "$(id -u)" -x weblav >/dev/null || exit 0; sleep 0.2; done; echo "WebLAV が10秒たっても終わりません" >&2; exit 1

# macOS 版の .app を作って /Applications に入れ直し、起動し直す
[macos]
install-mac: bundle-mac stop-weblav
    rm -rf /Applications/WebLAV.app
    cp -R target/release/bundle/WebLAV.app /Applications/
    open /Applications/WebLAV.app

# 確かめ用の WebLAV Check をビルドし、OS とつながる所を動かして見る。
# --prepare はビルドとダイアログを出さない事前確認だけを行う (入力の鍵を取る前に流す)。--no-build はビルドを省く。
# Terminal.app から流す。エージェントは bash scripts/in-terminal.sh just macos-check ... を使う (→ e2e/README.md「macOS の確認」)。
[macos]
macos-check *args:
    cd e2e && node macos-run.mjs {{ args }}

# MSIX 版で、OS とつながる所 (トレイ・サインイン時に起動・ファイアウォール・フォルダー選択の窓・ごみ箱・NAS・mDNS・更新とアンインストール・WACK) を見る。
# 確かめ用の別のパッケージを入れて動かし、回している間は常用の WebLAV を止める。WACK で UAC の確かめの窓が出る。
# --no-build で作り直さない。引数でテストファイルを選べる (例: just msix-check tray)。詳細は e2e/README.md の「MSIX 版の確認」
[windows]
msix-check *args:
    cd e2e && node msix-run.mjs {{ args }}

# 配る .deb を VM (e2e/vm/vm.sh) に入れて、OS とつながる所 (トレイ・ログイン時に起動・多重起動・フォルダー選択の窓・ごみ箱・NAS) を見る。
# .deb は、今のコミットと同じ中身で release-linux の workflow が作ったもの (--deb で別のものを指せる)。手元の画面と入力は使わない。
# 例: just linux-check-vm arch-hyprland tray。詳細は e2e/README.md の「Linux の確認」
[linux]
linux-check-vm vm *args:
    cd e2e && node linux-vm-run.mjs {{ vm }} {{ args }}

# ログイン時の起動 (XDG Autostart) は今の実行ファイルのパスを書くので、置き場所は毎回同じにする。
# .deb で配るまでの、開発する人の手元の常用版 (→ docs/distribution.md「ビルド・配布の方法」)。
# Linux 版を ~/.local に入れ直し、起動し直す
[linux]
install-linux: build stop-weblav && start-weblav-linux
    install -Dm755 target/release/{{ bin_name }} ~/.local/bin/{{ bin_name }}
    install -Dm644 assets/icon.svg ~/.local/share/icons/hicolor/scalable/apps/weblav.svg
    mkdir -p ~/.local/share/applications
    printf '[Desktop Entry]\nType=Application\nName=WebLAV\nExec=%s\nIcon=weblav\nTerminal=false\nCategories=Network;\n' "$HOME/.local/bin/{{ bin_name }}" > ~/.local/share/applications/weblav.desktop

# トレイが GTK を初期化できないと、起動してすぐ落ちる。端末の多重化ツールの中などでは表示の環境変数が
# 抜けていることがあるので、Wayland のソケットがあれば補う。落ちたことに気づけるよう、少し待って動いているかを見る。
[linux]
[private]
start-weblav-linux:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ -z "${WAYLAND_DISPLAY:-}" ] && [ -z "${DISPLAY:-}" ]; then
        socket=$(find "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}" -maxdepth 1 -type s -name 'wayland-*' -printf '%f\n' 2>/dev/null | sort -V | head -n 1 || true)
        if [ -n "$socket" ]; then export WAYLAND_DISPLAY="$socket"; fi
    fi
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    setsid -f ~/.local/bin/{{ bin_name }} >"$log" 2>&1
    # 起動の直後の GTK の初期化で落ちるのは1秒もかからないので、3秒待てば見分けられる
    sleep 3
    if pgrep -U "$(id -u)" -x {{ bin_name }} >/dev/null; then exit 0; fi
    echo "WebLAV が起動の直後に終わりました (WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-} DISPLAY=${DISPLAY:-})" >&2
    cat "$log" >&2
    exit 1

# frontend/build が無ければビルドする (内部用)
[private]
ensure-frontend-build:
    @{{ if path_exists(justfile_directory() / frontend_dir / "build") == "true" { "echo frontend/build exists" } else { "just frontend-build" } }}

# トレイは出さずに済むよう、サーバーだけの `weblav-service` を動かす。
# 開発版のサーバーを起動する (DBはdata/dev-runtime/配下、Ctrl+Cで止める)
[env("WEBLAV_HOME", data_dir / "dev-runtime")]
dev-backend: ensure-frontend-build
    cargo run --bin weblav-service

# 開発版のCLIを引数付きで起動する。--create-user/--openapi/-v等を渡す (DBはdev-backendと同じ)
[env("WEBLAV_HOME", data_dir / "dev-runtime")]
dev-cli *args: ensure-frontend-build
    cargo run --quiet --bin weblav-cli -- {{ args }}

# frontend を開発モードで起動 (HMR, /api は backend にプロキシ)
dev-frontend:
    cd {{ frontend_dir }} && pnpm run dev

# backend/frontend をまとめて起動する (concurrently でラベル付き・1ターミナルに集約)
dev:
    cd {{ frontend_dir }} && pnpm exec concurrently -n backend,frontend -c blue,green "just dev-backend" "just dev-frontend"

# 開発用DBを使わないので、途中で落ちても汚さない。`just ci` (CI) から呼ばれる。
# E2Eブラウザーテストを実行する。テストごとに使い捨てのbackend (一時WEBLAV_HOME・空きポート) を起動する
e2e-local: ensure-frontend-build
    cargo build --bin weblav-service
    cd {{ frontend_dir }} && node scripts/run-e2e.ts

# pull・rebase の後に lefthook (post-merge・post-rewrite) が流す。
# 開発用の DB に、まだ当てていないマイグレーションを当てる (DB が無い clone と worktree の中では何もしない)
dev-db-migrate:
    node scripts/dev-db-migrate.mjs

# DB は just dev-backend と同じもの (DATABASE_URL)。
# sqlx::query! 系マクロのオフラインキャッシュ(.sqlx/)を再生成する (クエリ変更時に実行してコミットする)
sqlx-prepare: ensure-frontend-build
    cargo sqlx prepare -- --all-targets

# .sqlx/ が最新か確認する (再生成して差分・未追跡ファイルが無いことを見る)。pre-commit hook から呼ばれる
sqlx-prepare-check: sqlx-prepare
    node scripts/check-generated.mjs sqlx-prepare .sqlx/

# OpenAPI仕様(openapi.json)をサーバー起動なしで生成する
openapi: ensure-frontend-build
    cargo run --quiet --bin weblav-cli -- --openapi > openapi.json

# openapi.json から frontend 用の TypeScript 型を生成する
api-types: openapi
    cd {{ frontend_dir }} && pnpm run generate:api-types

# API変更時に再生成を忘れるとレビュー・型検査どちらでも気づけない
# (既存フィールドの変更・削除でも型エラーにならない)ため、専用のチェックが要る。
# openapi.json / schema.d.ts が最新か確認する (再生成して差分が無いことを見る)。pre-commit hook と `just ci` から呼ばれる
api-types-check: api-types
    node scripts/check-generated.mjs api-types openapi.json frontend/src/lib/api/schema.d.ts

# フロントエンドのビルドが毎回流すので、ふだんは直接呼ばなくてよい。入力が変わっていなければ作り直さない。
# 配布物に入る Rust の依存のライセンス表示を作る (要: cargo-about。→ docs/third-party-licenses.md)
licenses:
    node scripts/generate-rust-licenses.mjs

# マニュアルの画像のうち、画面と仕組みの図を、使い捨ての backend で日本語と英語の両方で撮り直す (→ docs/help.md)。名前を渡すとその画像だけ、--lang=en でその言語だけを撮る (例: just manual-shots --lang=en roots-page settings-page)
manual-shots *names: frontend-build
    cargo build --bin weblav-service
    cd {{ frontend_dir }} && node scripts/manual-shots.ts {{ names }}

# 名前を渡すと、その筋書きだけを撮る (例: just flip-videos browse admin。筋書きは frontend/scripts/flip-stories.ts)。
# 画面の操作を1つずつ撮り、1秒に1コマで切り替わる動画と、全コマを並べた一覧の画像 (.sheet.png) にする (要: ffmpeg。出力は docs/generated/flip/)
flip-videos *names: frontend-build
    cargo build --bin weblav-service
    cd {{ frontend_dir }} && node scripts/flip-videos.ts {{ names }}

# ビルドより前に、原稿のフォルダーの指定を確かめる (相対パスはリポジトリの直下から)
[private]
spec-dir:
    @node -e "const d = process.env.WEBLAV_SPEC_DIR; if (!d || !require('fs').statSync(d, { throwIfNoEntry: false })?.isDirectory()) { console.error('WEBLAV_SPEC_DIR に仕様書の原稿のフォルダーを指定してください'); process.exit(1); }"

# アプリ仕様書を生成してmoに追加する (ブラウザーは開かない。要: mo。原稿のフォルダーを WEBLAV_SPEC_DIR で渡す)
spec: spec-dir frontend-build
    cargo build
    cd {{ frontend_dir }} && node scripts/generate-spec.ts
    mo -R docs/generated/spec/ --target weblav-spec --no-open

# コードを整形する (cargo fmt + prettier)
fmt:
    cargo fmt
    cd {{ frontend_dir }} && pnpm run format
    cd {{ frontend_dir }} && pnpm exec prettier --config prettier.config.js --ignore-path ../.gitignore --ignore-path .prettierignore --write ../e2e ../scripts

# ../e2e と ../scripts には root の .gitignore を当てる。既定の --ignore-path は frontend の中しか見ず、OS ごとの確認が e2e/failures/ に残す記録で落ちるため
# フォーマット崩れがないか確認する (pre-push hook から呼ばれる。書き換えない)
fmt-check:
    cargo fmt --check
    cd {{ frontend_dir }} && pnpm run format:check
    cd {{ frontend_dir }} && pnpm exec prettier --config prettier.config.js --ignore-path ../.gitignore --ignore-path .prettierignore --check ../e2e ../scripts

# Lint を実行する (clippy + eslint + 表記の検査)
lint: ensure-frontend-build
    cargo clippy --all-targets -- -D warnings
    cd {{ frontend_dir }} && pnpm run lint
    node scripts/check-tailwind-arbitrary.mjs
    node scripts/check-long-vowel.mjs
    node scripts/check-parentheses.mjs
    node scripts/check-ui-text-rules.mjs
    node scripts/check-e2e-list.mjs

# フロントエンドを型検査する (svelte-check)。Rust の型検査は `lint` の clippy が兼ねる
check: ensure-frontend-build
    cd {{ frontend_dir }} && pnpm run check

# テストを実行する (cargo test + vitest)
test: ensure-frontend-build
    cargo test
    node --test e2e/lib/foundation.test.mjs scripts/check-e2e-list.test.mjs scripts/package-contents.test.mjs
    cd {{ frontend_dir }} && pnpm exec vitest run

# e2e は build の後に置き、その時点のフロントで流す。
# 先に frontend-build を流すのは、残っている frontend/build で ensure-frontend-build が飛ばされ、
# Paraglide の生成物が古いまま型検査に進まないようにするため (just は同じレシピを1回しか流さないので、build の分と重ならない)。
# 一連の品質チェック (フォーマット→lint→型検査→生成物→test→build→e2e)。CI (GitHub Actions) が PR ごとに流す
ci: frontend-build fmt-check lint check api-types-check test build e2e-local

# ビルド成果物を削除する
[unix]
clean:
    cargo clean
    rm -rf {{ frontend_dir }}/build {{ frontend_dir }}/.svelte-kit

[windows]
clean:
    cargo clean
    if exist {{ frontend_dir }}\build rmdir /s /q {{ frontend_dir }}\build
    if exist {{ frontend_dir }}\.svelte-kit rmdir /s /q {{ frontend_dir }}\.svelte-kit

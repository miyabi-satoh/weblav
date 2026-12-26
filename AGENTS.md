# AGENTS.md

## プロジェクトルール

- shadcn-svelte の部品 (`frontend/src/lib/components/ui/`) を直すときは、取得し直し (`shadcn-svelte add`) で上書きされて消えることを考えに入れ、直した所に理由をコメントで残す。
- このリポジトリは公開する。
  要件・画面ごとの仕様・運用のルールは、このリポジトリに置いていない。
  技術の説明は `docs/<テーマ>.md` に、テーマごとに短く書く。
- フロントエンドの画面を追加・変更する作業は、着手前に docs/ui.md「見た目の決めごと」と、デザインキャンバス (非公開) の両方を見る。
  実装が不一致のまま溜まるのを防ぐため、画面ができてからではなく着手前に見る。
  判断の根拠は docs/ui.md 側にあり、キャンバスは画面ごとの具体を確認するための補助。
  キャンバスを開けない場合は docs/ui.md「見た目の決めごと」だけを根拠に実装を進め、キャンバスを開けないことをユーザーに伝える。

## コードの規約

この節は「このコードベースが既に採用している書き方」のうち、`just ci` の整形・lint・型の検査 (`cargo fmt` / `cargo clippy -D warnings` / `oxfmt` / `eslint` / `svelte-check` / 自前の検査スクリプトなど) の出力だけでは守り方が分からないものをまとめたもの。

新規実装は既存コードの中の似た処理を探し、その書き方に合わせること。
ここのルールより前に書かれたコードがルールと違っていても、新しく書くコードはルールに合わせ、既存のコードは遡って直さない。

### Backend (Rust)

- **エラー型**: `AppError` (`src/error.rs`) の1箇所に集約する。
  バリアントは実際にそれを生成する箇所ができた時点で追加する (投機的に増やさない)。
  各バリアントは `status_and_code()` で `(StatusCode, ErrorCode)` に対応させる。
  `ErrorCode` が直列化した snake_case の文字列は、frontend が表示文言を引くための契約なので、変更時は frontend 側の対応 (→ i18n の節) も確認する。
- **リクエスト抽出**: JSON ボディは `axum::extract::Json` ではなく `AppJson` (`src/error.rs`) を使う。
  抽出失敗時も共通の エラー envelope で返すため。
  `Path` / `Query` / `Multipart` は現状 axum のものをそのまま使っている (抽出失敗の頻度が低く、ラッパーを作成する動機がまだない)。
  同種のラッパーが必要になったら `AppJson` に倣って `src/error.rs` に追加する。
- **API 定義**: 各ハンドラに `#[utoipa::path]` を付ける。
  ステータスコードごとに日本語の説明を付ける。
  JSON フィールドは `#[serde(rename_all = "camelCase")]` で camelCase にする。
  リクエスト/レスポンスの型を変更したら `just api-types` を実行し、生成される `openapi.json`・`frontend/src/lib/api/schema.d.ts` の差分もコミットする (frontend の型が API の実装と静かに乖離しないようにするため)。
- **DB 操作**: `sqlx::query!` / `query_scalar!` 等のコンパイル時検査マクロを使う。
  SQL を変更したら `just sqlx-prepare` を実行し `.sqlx/` の差分もコミットする。
  開発用の DB がある手元では、`just ci` はその DB を見るので、実行し忘れに気づかない。検知するのは lefthook と、`.sqlx/` だけで検査する GitHub の CI (`SQLX_OFFLINE`)。
  `INSERT`・`UPDATE` の `RETURNING` で、NULL になりうる列を返すときは `col as "col?"` と明示する。sqlx 0.9 はその文で代入する列を NULL にならないと見立て、NULL を 0 や空として黙って読むため。
- **マイグレーション**: `migrations/` に1変更1ファイル。
  ファイル冒頭に、その変更をなぜ行うか・型ごとの必須カラムをどこで検証するか等をコメントで残す。
  SQLite の制約でテーブル再作成が必要な場合は、再作成するインデックスも同じファイルに書く。
  配ったマイグレーションの誤りを直すときは、docs/access.md「バックアップとリストア」の「更新の前のコピー」を先に読む (更新の前に写したデータを、直しの更新で上書きしないため)。
- **テスト**: 単体テストは実装ファイル内に `#[cfg(test)] mod tests` で同居させ、HTTP 経由の統合テストは `tests/api/<機能>.rs` に置く (入口の `tests/api/main.rs` には、2つ以上のファイルで使う補助だけを置く)。
  - ログイン (401)・管理者の権限 (403)・この PC の中からだけの口 (LAN から 404) は、`tests/api/guards.rs` の API の一覧の表で確認する。
    API を追加したら、どれかに当たるものはその表に追加する。口ごとの個別のテストは書かない。
  - 入力の検証・導出・並べ方のようなルールは、ハンドラの外にあるその関数の単体テストで場合ごとに確認する (DB が必要なものは `#[sqlx::test]`)。
    `tests/api/` には、そのルールが入口で使われていることを1件と、エラーの code (`assert_error`) を置く。
    ルールがハンドラの中に埋まっていて単体で呼べないものは、`tests/api/` で場合ごとに確認する。
  - OS とつながる所 (メニューバー・フォルダー選択の窓・ログイン項目・ごみ箱など) は、`e2e/` の OS ごとの確認 (`just macos-check-vm macos-27` など。→ `e2e/README.md`) で、配る形のアプリを動かして見る。
  DB が絡むテストは `#[sqlx::test]` を使う (`src/auth.rs` が例)。
  失敗時に原因が分かるよう、`.unwrap()` ではなく `.expect("失敗理由")` を使う。
  テスト名は `authenticate_succeeds_with_correct_password` のように、何を検証しているかが読んで分かる文にする。
  テスト用の一時ディレクトリは `src/test_support.rs` のヘルパーを使う。
- **ブロッキング I/O**: ファイルシステム操作 (`canonicalize`・`read_dir` 等)・Argon2 のハッシュ計算・件数に比例して重くなる CPU の計算 (アーカイブの全アイテムの導出など) は、`crate::error::run_blocking` (`spawn_blocking` に載せる) を通す。
  tokio のランタイムを止めないため。
- **バックエンドが出す文字列は英語で統一する**。`tracing` のログ・標準エラー出力・CLI の出力に加えて、API のエラー応答の `message` も英語にする。
  翻訳を持つのはフロントエンドだけで、利用者に見せる文言は画面側が組み立てる (→ docs/architecture.md「エラーの契約と表示言語」)。
  例外はシステムトレイのメニュー・ツールチップ (`src/tray/`) で、OS の表示言語を直接判定して日本語/英語を出し分ける (→ docs/architecture.md「システムトレイの表示言語」)。

### OS で分けるコード

- OS ごとの実装は `#[cfg(target_os = "macos")]`・`#[cfg(windows)]`・`#[cfg(target_os = "linux")]` で分け、Linux と macOS で同じものは `#[cfg(unix)]` にまとめる。
  ある OS でしか使わない変数や import にも同じ `cfg` を付ける (付けないと、ほかの OS の clippy で落ちる)。
- clippy は実行した OS の分しか見ない。
  GitHub の CI は Linux だけで実行するので、macOS か Windows だけのコードを変えたら、その OS で `just lint` を実行する。

### Frontend (Svelte)

- **複数の画面で共有する Tailwind の class は `#lib/*.ts` に定数として置く** (`list-row.ts`・`dialog-form.ts` など)。
  同じ長い class 文字列を画面ごとに書かない。
- **Tailwind の任意値クラス (`text-[13px]`・`h-(--x)`・`[mask-type:luminance]`・不透明度などの修飾の `bg-black/[0.5]` など) は使わない**。
  近い標準の段階に丸める (→ docs/ui.md「UI 全般」)。
  標準のユーティリティがないプロパティは、`routes/layout.css` に `@utility` で名前を付けて使う (`touch-callout-none` が例)。
  `just lint` で `scripts/check-tailwind-arbitrary.mjs` が検出する。
  `data-[size=default]:` のような任意値の variant と、shadcn-svelte の部品 (`components/ui/`) は対象外。
- **クエリを持つ URL は `#lib/href.ts` の `withQuery()` で組み立てる**。
  エスケープの仕方と、空のときに `?` を付けるかを画面ごとにばらけさせない。
  SvelteKit のルートだけでなく、API への直リンク (`#lib/api/urls.ts`) やログインの戻り先も同じ。
  - 値が空の項目もそのまま載る。落としたい項目は呼び出し側で入れないこと (アーカイブの絞り込みのように、空の値に意味がある画面があるため)。
  - href をヘルパー関数で組み立てると、`svelte/no-navigation-without-resolve` は `resolve()` まで追えないので使う側で抑制する。
    関数の中で `resolve()` をどう呼んでも、関数越しである限り同じように検出される。
    理由は毎回書かず、この規約を指すだけにする。
  - `<a>` の属性が1行に収まるときは `eslint-disable-next-line` を使う。
    複数行になると `href` の行を指せないので、その要素だけを `eslint-disable` / `eslint-enable` で囲む。
    囲む範囲を複数の要素にまたがらせない。
- **フォームの dirty 判定は `#lib/form-dirty.svelte.ts` の `FormDirtyState` を使う**。
  現在の値を返す関数を渡し、開いた時点で `markPristine()` を呼ぶ。開いた時点のスナップショットと構造比較する形に揃える (値ごとの比較にしない)。
- 双方向バインディングは `bind:value` (または `bind:value={getter, setter}`) を使う。
  `value={x} onchange={...}` のような手動同期で代替しない。
- shadcn-svelte 由来のコンポーネントをラップする場合、`type Props = ButtonProps & {...}` のように既存 Props を拡張し、使わない props は `...restProps` でそのまま下層に渡す。
- 画面・トレイ・エラー・マニュアルの文言は `ui-preferences` skill に従う。このリポジトリでの差は次のとおり。
  - 進行中の文言の末尾にも半角の `...` を使う。三点リーダーは書体のベースラインに揃わないため。
  - 読み上げラベル・見出し・「名前: 中身」の項目・数値の設定値・敬称の付く名前は引用符で囲まない。名前の範囲が明らかなため。
  - このアプリの用語は `docs/ui.md`「UI 全般」の表にある。
  `ui-preferences` の合格条件の「機械が見る」項目と、このリポジトリでの検査:
  - 数字と単位: `frontend/src/lib/messages.spec.ts` が日本語の文言の数字やプレースホルダーの後の普通の空白を見る。
  - 長音: `scripts/check-long-vowel.mjs`。
  - 括弧: `scripts/check-parentheses.mjs`。
  - `text-wrap: balance`・`pretty`、`auto-phrase`、`placeholder`: `scripts/check-ui-text-rules.mjs`。
  - アイコンと文字の縦のずれ: lint には含めず、該当箇所の作成・変更時に画面を撮って `measure-icon-text.mjs` で測る。
  - `ja-lint.mjs`: 非公開 skill 内にあり CI から参照できないため lint には含めず、文言変更時に `frontend/messages/ja.json` と `docs/manual/ja/` に手動で実行する。

### i18n (Paraglide)

- キーは**フラットな snake_case** (Paraglide のメッセージキーがそのまま関数名になるため、ネストしたオブジェクトは使わない)。
- 命名パターンは `<画面 or コンポーネント名>_<要素>_<種別>`。
  - 画面名は route 名 (`login`・`admin` 等) かコンポーネント名を使う
  - 種別のサフィックス例: `_label`・`_button`・`_title`・`_description`・`_error_title`
  - 例: `login_error_title`・`admin_contents_nav_title`・`admin_contents_add_button`
- 複数の画面・コンポーネントで同じ文言を使うものは、**横断プレフィックスにまとめて重複させない**。
  文言が画面ごとに変わるもの (「戻る」「このフォルダーにする」等) は、同じ役割のボタンでも画面側のプレフィックスに置く。
  新しい横断プレフィックスは、実際に重複が出た時点で足す。
  現状は次のとおり。
  - `error_` — API エラーの表示文言 (下記)
  - `contents_` — コンテンツ関連
  - `action_` — 画面によらず同じ汎用の操作ラベル (`action_cancel`・`action_close`・`action_copy`)
  - `common_` — 画面によらず同じ汎用の文言のうち、操作のラベル以外 (`common_error_title`・`common_new_password_label`)
  - `site_settings_` — サイト設定関連 (ホームの見出しと管理画面のサイト設定の両方で使う)
  - `account_` — 自分のアカウントのページの文言。ほかの画面からも同じ語で指すものを含む (ユーザーメニューの `account_title`・パスワードを確認し直す窓の `account_current_password_label`)
  - `media_` — 音声のプレイヤーと動画のビューアーで共有する再生の操作 (`media_play_button`)
  - `viewer_` — 画像と PDF のビューアーで共有する操作 (`viewer_zoom_in_button`)
  - `schedule_` — 自動で実行する処理の時刻の選択肢 (一覧の表示を使うフォルダーの自動の再スキャンで使う。`schedule_off`)
  - `not_shown_` — 表示しないもの (サイト設定と共有の編集ページの区画で共有する。`not_shown_title`)
  - `shares_` — 共有 (ホームの「共有」の区画・共有の一覧・共有の中の画面で共有する。`shares_heading`)
  - `computer_` — WebLAV を実行しているコンピューターのウィンドウだけに出すもの (サイト設定の区画・ユーザーメニューの終了・ポートの案内で共有する。`computer_quit_button`)
- **API エラーの表示文言は `error_<code>` に統一**し、`ErrorCode` の文字列とそのまま対応させる。
  例: `code: "not_found"` → キー `error_not_found`。
  個々の API 呼び出し側で文言を書き分けない。
  対応は共通のエラーハンドラ (`#lib/api/errors.ts`) の `MESSAGES` に書く (`ErrorCode` を追加すると、ここに追加するまで型の検査が通らない)。知らない値は `error_generic` に落とす。
- **422 の内訳 (`error.detail`) の文言も、同じ共通のエラーハンドラで組み立てる** (→ docs/architecture.md「エラーの契約と表示言語」)。
  `kind` で場合分けし、サーバーが渡した値を差し込む。呼び出し側は今までどおり `errorMessage(error)` を呼ぶだけでよい。
  キーは `error_detail_<kind の snake_case>`。
  ただし同じ文言がフォームの入力チェックにも必要な場合は、そちらのキーを使い回す (公開範囲の制約は `contents_form_visibility_*`)。同じ文言を2つ持つ方が害が大きいため。
- 英語の単数と複数の出し分け (`ui-preferences` skill) は、paraglide の `plural` で書く (`local countPlural = count: plural` を宣言し、`countPlural=one` と `countPlural=other` で分ける)。`frontend/messages/en.json` の `archive_view_count` が例。
  日本語は区分が1つなので文字列のままにする。上限で打ち切ったときの文言 (`_truncated`) のように件数が1にならないものは分けない。
- 日本語と英語の両方を同時に追加する。
  片方だけ追加してもう片方を後回しにしない。

### マニュアル (`docs/manual/`)

- 原典は日本語 (`ja/`)。訳を追加するときは同じファイル名で `en/` に置く (→ `docs/help.md`)。
- **画面の表示言語を追加するときは、マニュアルの訳も同時に追加する**。
  マニュアルは画面の表示言語に従って出すので、訳がない言語があると、その言語の利用者だけが日本語のマニュアルに落ちる。画面側だけ先に増やさない。
- 他のページへのリンクは原典のファイル名で書く (`[設置する](02-setup.md)`。→ `docs/help.md`)。

## Codex レビューの依頼

依頼文で対象から外す生成物は次のとおり。

- `openapi.json`・`frontend/src/lib/api/schema.d.ts` (`just api-types` が作成する)
- `.sqlx/**` (`just sqlx-prepare` が作成する)
- `frontend/src/lib/components/ui/**` (shadcn-svelte から取得したもの)
- ロックファイル (`Cargo.lock`・`pnpm-lock.yaml`・`frontend/pnpm-lock.yaml`)
- `just generate-icon` が作成するアイコン (`assets/icon.ico`・`assets/*.rgba`・`assets/msix/*.png`・`frontend/src/lib/assets/favicon.svg`・`frontend/static/` の `apple-touch-icon.png` と `icon-*.png`)

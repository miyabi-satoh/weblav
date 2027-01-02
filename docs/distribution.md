# 配布 (ビルド・常駐・MSIX)

Windows 版の配布物を作成する手段。
ランタイムや DB サーバーを別に入れさせず、WebLAV の実行ファイルだけで動くようにする。

## ビルド・配布の方法

- **配る相手は Windows・macOS・Ubuntu (デスクトップ)**。どれも、ログインした人のトレイに常駐する同じ形で動かす。
  - **機能と操作は OS で変えない**。マニュアル (→ help.md) のほとんどが、どの OS でも同じ手順で通じるようにするため。
    OS で違ってよいのは、入手・インストール・置き場所・OS の設定画面のように、OS の都合で決まるところだけ。
  - 画面のない Linux (systemd で `weblav-service` を動かす形) は、「共有フォルダーを設定できない人」に向けた WebLAV の相手から外れるので、対象にしない。
  - Ubuntu のトレイは、Windows・macOS と同じ `tao`・`tray-icon` で出す。アイコンのクリックは届かず右クリックのメニューだけになるので、トレイの操作はメニューに置く。トレイを出さないデスクトップでも、ウィンドウだけで使える。
    起動のたびにログへ出る `gtk_widget_get_scale_factor: assertion 'GTK_IS_WIDGET (widget)' failed` は、`tray-icon` が使う libayatana-appindicator 由来で、トレイの動きには響かない (tao #534)。
  - **macOS は、Mac App Store で配り、サンドボックスで動く形にする**。更新は Store が届けるので、アプリに更新の仕組みを持たない。審査が通らないときだけ、開発者 ID の署名と公証でストアの外から配る。
    サンドボックスは Mac App Store の要件でもあるが、それとは別に、LAN にファイルを出すサーバーなので、パスの扱いに不具合があっても、読めるのを利用者が窓で選んだフォルダーに抑えるため。
    - 権限 (`installer/macos/weblav.entitlements`) は、サンドボックス・ネットワークの受信と送信・窓で選んだ場所を読み書きすること・ブックマークだけ。書き込みは、共有の中でファイルを置く・動かす・消すため (→ `src/api/shares`)。
      ad-hoc 署名でも Apple Development の署名でも、この権限でサンドボックスの中で動く (実機で確認)。`just bundle-mac` の .app は常にサンドボックスで動かす。
    - 共有は、OS のフォルダー選択の窓 (NSOpenPanel) で選ばせる (→ folders.md「共有」)。サンドボックスでは、利用者が窓で選んだ場所しか読めず、その許可は起動し直すと消える。
      窓で選んだときに security-scoped bookmark (読み書きの許可) を作成して DB (`folder_bookmarks`) に残し、起動のたびとバックアップから戻したときに、登録中のフォルダーの分だけ許可を戻す (`src/folder_access.rs`)。ブックマークを作成できなければ、選んだ時点でエラーにして登録へ進ませない。
      ブックマークはデータではなくこの Mac の状態なので、バックアップから戻しても置き換えず、現在の行を残す。
      書き込みの許可はテストでは確認できないので、バージョンを作成したら実機で、共有にアップロード・名前の変更・削除ができること、起動し直しても続けてできることを確認する。
      戻せないもの (フォルダーが消えた・この Mac で選んだことがない) は、存在しないフォルダーと同じく読めないまま。戻せなくても、起動やバックアップからの復元は止めない。
    - 設定とデータの置き場所は、サンドボックスのコンテナ (`~/Library/Containers/com.amiiby.weblav/Data/Library/Application Support/com.amiiby.weblav`)。
    - サンドボックスより前の版は配っていないので、そこからの移行 (データをコンテナへ移動する・登録済みのフォルダーの許可を取り直す) は作成しない。
    - ブラウザーを開く (`open` crate) と「ログイン時に起動」(`SMAppService`) は、サンドボックスの中でもそのまま使える。
  マニュアル (→ help.md) には各 OS の手順を書く。
- Windows 版のビルドは **Windows の PC で手動**で行う (CI は Linux で `just ci` を実行するだけで、配布物は作成しない。→ DEVELOPMENT.md)。
- **Windows は Microsoft Store の MSIX だけで配る** (→ 「MSIX (Windows)」)。exe だけやほかのインストーラでは配らない。マニュアル (→ help.md) は Store 版で書く。
  - `just msix` で **`dist/weblav-v<version>.msix`** を作成する。検査は実行しないので、CI が成功した main で作成する。どの版か区別できるように、バージョン番号をファイル名に入れる。
  - Store に出すまで試すときは、自己署名の MSIX を入れる (→ 「MSIX (Windows)」)。
- 中の exe (`weblav.exe`) のビルドは `just build` と同じで、バージョン情報・アイコンの埋め込みは `build.rs` (→ 「バージョン・アイコンの埋め込み」) が毎回行うため専用の手順は必要ない。
- **MSVC のランタイムは静的リンクする** (`.cargo/config.toml` の `+crt-static`)。
  動的リンクでは `vcruntime140.dll` などが要り、Visual C++ の再頒布可能パッケージがない素の Windows で起動できないおそれがある。
  ビルドする PC には Visual Studio が入っているので、動的リンクのままでは確認しても気づけない。
  再頒布可能パッケージを同梱するより、配布物も手順も増えない。
- macOS は `just bundle-mac` で `target/release/bundle/WebLAV.app` を作成する (`scripts/bundle-mac.mjs`、`installer/macos/Info.plist`)。
  開発する人の手元で常用するためのもので、キーチェーンに Apple Development の証明書があればそれで、なければ証明書なし (ad-hoc) で署名する。どちらも hardened runtime を付ける。
  Apple Development を先に使うのは、署名の指定要件 (designated requirement) がビルドをまたいで変わらず、入れ直しても OS の許可 (ログイン項目など) やキーチェーンの読み書きの許可が残るため。ad-hoc はビルドのたびに変わるので、入れ直すと黙って外れる。
  配るバージョンは `just release-mas`・`just release-mac` で作成する (→ 「Mac の配るバージョン」)。
  `just install-mac` は、それを `/Applications` に入れ直す。動いていた WebLAV は止まったままにし、起動は使う人がする (自動の確認などを回している間に窓のフォーカスを奪わないため)。
- Linux は amd64 の .deb を配る (→「Linux の配るバージョン」)。手元で常用するときは `just install-linux` で、release の `weblav` を `~/.local/bin` に入れ、ランチャーの項目 (`~/.local/share/applications/weblav.desktop`) とアイコンを置く。動いていた WebLAV は止まったままにし、起動は使う人がする。
  データは `~/.local/share/weblav` (`ProjectDirs`)。

## バージョン・アイコンの埋め込み

- `winresource` (build-dependency、`cfg(windows)` 限定) が `build.rs` で
  exe に製品名・バージョン・アイコンを埋め込む。`[package.metadata.winresource]`
  (`Cargo.toml`) で `ProductName`・`FileDescription`・`OriginalFilename` を指定する
  (`FileDescription` は既定だと crate 名 `weblav` になり、Windows がツールやダイアログに
  アプリ名として出す値のため明示的に上書きする)。バージョンは `[package] version` を
  そのまま使う。
  リソースはパッケージ内の全 exe にリンクされるため、`weblav-cli.exe`・`weblav-service.exe` も同じアイコン・バージョン情報を持つ
  (`OriginalFilename` も `weblav.exe` のまま。exe ごとに分ける手段がなく、実害もないため許容する)。
- アイコンの絵 (`assets/icon.svg`) は、差し色 #146E6B の地に白のフォルダーと電波。
  パソコンのフォルダーを LAN の端末へ見せる、というアプリの働きを描く。
  頭文字の「W」は使わない。角丸の正方形に頭文字を置くアイコンはほかのアプリにも多く、タスクバーの大きさでは見分けられないため。
  電波の弧は、16px でも潰れない太さと間隔にしてある。
- この絵から
  `assets/icon.ico` (16/20/24/32/48/256px、exe 埋め込み用) と
  `assets/tray-icon-64.rgba` (システムトレイ用、生の RGBA) を
  `just generate-icon` (`scripts/generate-icon.mjs`、sharp、Node製) で作成する。
  ブラウザーのタブのアイコン (`frontend/src/lib/assets/favicon.svg`。`icon.svg` をコピーする)、
  スマートフォンのホーム画面に置いたときのアイコン (`frontend/static/` の `apple-touch-icon.png` と `icon-*.png`)、
  MSIX のロゴ (`assets/msix/*.png`) も、同じ手順で作成する。
  どれも生成物として **コミットする** (`build.rs` はビルドのたびに `.ico` を要求するため)。
  Node製にしたのは Mac でも同じ手順で作成し直せるようにするため
  (Inkscape 等の Windows 専用ツールを必要ないようにする)。
- システムトレイのアイコンは実行時に `include_bytes!` で埋め込む
  (画像デコード用の crate を増やさないため、生の RGBA のまま持つ)。
  実機で 100%・150% 表示スケーリングの両方で確認済み。
- macOS のメニューバーでは、`assets/tray-icon-mac.svg` (フォルダーの枠線と電波の単色の線画) から作成する
  `assets/tray-icon-mac-64.rgba` を、テンプレート画像として出す。
  メニューバーのアイコンは単色で、明暗は OS が付けるのが macOS の作法のため。

## バージョンとビルド番号

- バージョンは `Cargo.toml` の `[package] version` (`x.y.z`)。**Store に出すたびに上げる**。MSIX は版番号が上がっていないと上から入らず、前のバージョンを使っている人に届かないため。
  直しだけなら z、機能を追加したら y を上げる。
  利用者に見せるバージョンは、どの OS でも同じにする。
- ビルド番号は、ビルドしたコミットまでのコミットの数 (`git rev-list --count HEAD`)。`build.rs` が数えて実行ファイルに入れ (`WEBLAV_BUILD`)、サイト設定の「WebLAV について」にバージョンの後ろに括弧で添えて出す (`1.0.0 (123)`)。
  - バージョンを上げずに作成し直したものも見分けられ、問い合わせでバージョンと一緒に読み上げてもらえばどのコミットから作成したかが分かる (release のブランチ (→「バージョンとタグ」) では main と同じ数になりうるので、数だけでは決まらない)。
  - 試しの MSIX の版番号の4つ目と同じ数え方 (→「MSIX (Windows)」)。git のない場所でビルドしたときは版だけを出す。
  - Store に出す MSIX の4つ目は 0 にする (Microsoft Store が使う)。`just msix --store` は `--revision` を受け付けない。
  - macOS の `CFBundleVersion` は、手元で常用する `.app` (`just bundle-mac`) では同じコミットの数にする。配るバージョン (`just release-mas`・`just release-mac`) では、作成した時刻 (UTC) を `<年月日>.<時分>` にする (`20261214.905`。`scripts/mac-app.mjs`)。macOS の App Store Connect は、バージョンをまたいでも前に上げたものより大きいビルド番号しか受け付けず ([TN2420](https://developer.apple.com/library/archive/technotes/tn2420/_index.html))、コミットの数は、タグから切った release のブランチでは main で上げたものより小さくなりうるため。1つの数にしないのは、32 ビットに収まらないため (「.」で区切った3つまでの数を使える)。

## バージョンとタグ

- タグ `v<バージョン>` は、ストアに出すビルドを作成したコミットに、そのビルドを上げる・提出するときに付けて push する。審査の結果は待たない。
- バージョンごとにタグは1つで、どの OS の配るバージョンもそのタグから作成する。先に付けた OS のタグを、後の OS もそのまま使う (`git checkout v<バージョン>`)。
- `just release-mas`・`just release-mac`・`just msix --store` は、コミットしていない変更があるときと浅い履歴のときに止まり、次のどちらかのコミットからだけ作成する (`scripts/release-source.mjs`)。
  - GitHub にあるそのバージョンのタグのコミット。
  - タグがまだないバージョンなら、GitHub と同じ main か `release/<バージョン>` のブランチ (CI を通ったコミット)。
- Linux はタグの push でそのまま公開される (→「Linux の配るバージョン」)。
- 審査の間も main での作業は続ける。出したビルドはタグで固定されている。
- 審査で却下されたら、そのバージョンのタグから `release/<バージョン>` のブランチを切って直し (main の新しい機能は入れない)、パッチのバージョンを上げて、直したコミットに新しいタグを付けて出し直す。直しは main へマージするか cherry-pick する。
- 1.0.0 にはタグを付けない。Windows と macOS で出したビルドのコミットが違うため。
- 1.1.0 (審査で却下されて上げたときは、そのバージョン) だけは、Microsoft Store と Mac App Store の両方の更新の審査を通った後にタグを付ける。Linux で最初に配るバージョンで、ストアより先に公開しないため。
  タグを付けるまでに main が進むので、Windows と macOS のビルドは `release/1.1.0` のブランチ (却下されてバージョンを上げた後も同じブランチ) の同じコミットから作成し、そのコミットにタグを付ける。

## コンソールの扱い

- **ダブルクリック起動 (システムトレイに常駐) では、コンソールを一切出さない**。
  `main.rs` に `windows_subsystem = "windows"` を設定し、コンソールの生成自体をなくす
  (リリースビルドのみ。`debug_assertions` の間は `cargo run`/`just dev-backend` でコンソール付き)。
  コンソール付きで起動して `FreeConsole` で切り離す形は採らない。起動処理 (DB接続・ポート bind) の間は
  コンソールが実在し、その間にユーザーが誤って閉じると、`CTRL_CLOSE_EVENT` で切り離し前にプロセスごと終了するため。
- **CLI (`--create-user`・`--openapi`・`--version`) は、コンソールサブシステムの別 exe `weblav-cli` に分ける**
  (`src/bin/weblav-cli.rs`、内容は `weblav::cli`)。開発・テスト用で、リリース版には入れない。
  GUI サブシステムの exe は、コマンドプロンプトから CLI として使えないため (実機で確認)。
  - コマンドプロンプトは GUI サブシステムの子プロセスの終了を待たずにプロンプトへ戻る。
    `--create-user` のパスワード入力が cmd 自身の入力と取り合いになり、打ったパスワードがコマンドとして解釈される。
  - リダイレクト先のハンドルを子プロセスに渡さない (`STARTF_USESTDHANDLES` を使わない)。
    `>` で書き出したファイルは空になる。
  - `AttachConsole` で親のコンソールに繋ぎ直しても、上の2つはプロセスの内側からは解消できない。
- **サーバーだけを動かす `weblav-service` もコンソールサブシステム**にする。
  ターミナルから起動して、そのまま出力を見ながら確認できるようにするため (→ 「常駐 (Windows)」)。
- `weblav` 本体は引数付きで呼ばれたら、常駐せずに引数を受け付けない旨を伝えて終了する (メッセージボックス、→ 次項)。
- **システムトレイを出す前の起動失敗**は、stderr に加えて**メッセージボックスでも伝える** (`fatal_startup_error`)。
  macOS・Linux は rfd のダイアログで伝える (Linux は zenity がないと出ない)。
  ディレクトリの解決・設定の読み込み・ログの初期化・DB 接続・ポートの bind などが該当する (ログの初期化の後はログにも残る)。
  二重起動は失敗として扱わず、実行しているほうの画面を開く (→ 「常駐 (Windows)」)。
  ログの初期化までの失敗 (引数・ディレクトリの解決・設定の読み込み・ログの初期化) は、まだログがないのでログには残らない。
  ダブルクリック起動ではコンソールがなく、何も出さずに終了するとユーザーには起動しなかった
  ことしか分からないため。
- ログの出力先は既定で `file` (`LogOutput::File`、→ `config.example.toml`) であり、
  コンソールの有無に関わらず動く。`output = "stdout"` を明示した場合、常駐モードでは
  コンソールがないため出力先がなく消える (ユーザー判断: 既定のままとし、
  `config.example.toml` に注記するだけにする。`stdout` は開発時にターミナルから
  動かす用途)。

## 初回起動時の警告

- Store から入れた MSIX には Microsoft の署名が付くので、SmartScreen の警告は出ない見込み (→ 「MSIX (Windows)」)。Store に出した後でないと確認できない。
- ファイアウォールの規則はマニフェストの宣言で入るので、プライベートのネットワークでは、サーバーが起動しても「Windows セキュリティ」のダイアログは出ない (自己署名の MSIX で確認、→ 「MSIX (Windows)」)。
  パブリックのネットワークで初めて起動すると出る。「許可」を押すとパブリックの受信も開くので、マニュアルでは「キャンセル」を案内する。押しても、プライベートに変えればマニフェストの規則でつながる。

## 常駐 (Windows)

Windows では、Store の MSIX (→ 「MSIX (Windows)」) で入れ、ログインした人のシステムトレイに常駐するアプリとして動かす。
サーバーはトレイと同じプロセスで動く。macOS と同じ形。

### サービスにしない理由

- Microsoft Store から MSIX で配ると、署名を Microsoft に任せられる (→ 「MSIX (Windows)」)。
  サービスを MSIX に入れるには `packagedServices` の宣言が要り、Microsoft は「Store に出すアプリでは、ほとんどの場合承認しない」と書いている ([App capability declarations](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/app-capability-declarations))。
- ログインしたときの自動起動で、使い勝手はほぼ変わらない。
  誰もログインしていないときに使えないことと、1台を複数のアカウントで同時に使う場合は、対象外にする。1台の PC につき、サーバーは1つだけ動かす想定。
- 同種のサーバーにも前例がある。Plex Media Server は、Windows ではログインしたときに起動し、トレイから操作するアプリ。

### exe の分担

| exe | 役割 | 配布 |
|---|---|---|
| `weblav.exe` | システムトレイ・アプリのウィンドウ・サーバー | する |
| `weblav-cli.exe` | 開発・テスト用 (→ 「コンソールの扱い」) | しない |
| `weblav-service.exe` | サーバーだけ。開発 (`just dev-backend`・e2e) で使う | しない |

- サーバーの起動と停止は `weblav::server` (`start` と `Running::stop`) にまとめ、トレイと `weblav-service` が同じものを呼ぶ。

### システムトレイ (`weblav`)

- トレイにある操作は、どれもアプリのウィンドウの中からもできる (→ architecture.md「アプリのウィンドウ」)。アイコンを作れなくても、ログに残して動き続ける。
- メニューは「WebLAV を開く」「マニュアル」「表示言語」「ログイン時に起動」「再起動」「終了」 (表示言語は → architecture.md「システムトレイの表示言語」)。
- **Windows では、アイコンを固定の GUID で登録する** (`TRAY_ICON_GUID`)。Windows はアイコンを「^」の外に出すかの設定を、GUID がないと実行ファイルのパスで覚える。MSIX は版ごとに別のフォルダーへ入るので、更新のたびに利用者が出しておいたアイコンが「^」の中へ戻るため。GUID を変えると同じことが起きるので、変えない。
  Windows 10 は GUID を実行ファイルの置き場所と結びつけて覚え、更新で置き場所が変わると登録を断ることがある。断られたら、ログに残して GUID なしで登録し直す。「^」の外に出す設定は残らないが、アイコンは出る。前の版が消さずに終わったアイコンが残っている間も断る。tray-icon は断られても知らせないので、作成する前に、隠したアイコンを GUID で登録できるかを試す。残っているアイコンに当たると GUID での操作は成功するので、作成した後の差し替えでは見分けられない。更新で閉じられるときは、自分のアイコンを消してから終わる。タスクバーがまだ無いとき (エクスプローラーより先に起動したとき) も断られるので、そのときは GUID のまま、タスクバーが出たときの tray-icon の登録し直しに任せる。
  同じ GUID のアイコンは1つしか出せない。常用の版と開発中の exe・e2e のパッケージを同時に動かすと、後から起動した方の GUID での登録は断られる。
- **「ログイン時に起動」は、どの OS でも初めはオフにする**。頼まれる前から常駐を増やさず、使い続けると決めた人が、サイト設定かトレイのメニューでオンにする。マニュアルの「設置する」で案内する。1.0 の Windows 版はオンで始まっていたが、更新しても OS に残った状態 (オンならオン) のまま使える。
- **「ログイン時に起動」はチェック付きの項目で、OS の実際の状態を映す** (`src/tray/login_item.rs`)。
  オン・オフは weblav の設定に持たず、アイコンにポインタを載せたときと押したとき、サイト設定を開いたときに読み直す。利用者は OS の設定からも切り替えられるため。
  muda にはメニューが開く直前の通知がないので、その手前のトレイのイベントで読む。
  macOS でアクセシビリティ (VoiceOver など) から押されたときはポインタが載らないので、押されてから読み、読み終わるまで最大2秒、メニューを開くのを待つ。間に合わなければ前の状態のまま開き、届いた結果はメニューを閉じた後に項目へ入れる。
  - Windows: マニフェストの `StartupTask` を切り替える。パッケージの中からスタートアップ フォルダーに書いても、パッケージごとの場所にリダイレクトされて効かないため (→ 「MSIX (Windows)」)。
    `StartupTask` はパッケージの中でしか使えないので、パッケージの外 (開発中の exe) では項目を出さない。
    項目名はマニュアルに合わせて「サインイン時に起動」と書く。
    利用者が「設定」やタスクマネージャーで止めたもの (`DisabledByUser`)、ポリシーで決まっているものはアプリから変えられないので、押せなくして理由を添える。
  - macOS: `SMAppService` で .app をログイン項目に登録する。macOS 13 より前 (Info.plist の下限は 11) は項目を出さない。
    システム設定での許可待ち (`RequiresApproval`) のときは、押すとシステム設定のログイン項目を開く。
  - Linux: XDG Autostart の `~/.config/autostart/weblav.desktop` を作成する・消す (`XDG_CONFIG_HOME` があればその下)。
    デスクトップの設定で止めたマーク (`Hidden=true`・GNOME の `X-GNOME-Autostart-enabled=false`) があればオフとして出す。作成し直せば有効に戻るので、押せなくはしない。
    トレイのイベントが届かないので、メニューのために読み直すのは起動したときと押したときだけ。
- **設定のポートが使えなければ、上の番号へずらして起動する** (`OnPortUnavailable::TryNext`)。試すのは最大10個。使えないとみなすのは、使用中と、Windows で Hyper-V などが予約した範囲 (アクセス拒否) のとき。ブラウザーが断るポート (6000 など) は、待ち受けられても開けないので飛ばし、10個に数えない。
  - ずらした番号は `config.toml` に書かず、起動のたびに設定のポートから試す。ずれるのは別のソフトがポートを取ったような事故と見て、原因を取り除けば元に戻るようにするため。いつもずれるなら、管理画面のサイト設定でポートを変えてもらう (→ ui.md「UI 全般」)。
  - ずれている間と、バックアップから戻したポートを使えずに今のポートで動いている間 (→ access.md「バックアップとリストア」) は、メニューの先頭に押せない項目で「ポート 8370 を使えないため、8371 で実行中です」と出し続ける。ほかの端末のブックマークが開けない理由に気づけるように。tray-icon には通知 (バルーン) を出す口がないため、メニューに出す。ウィンドウでは、どのページでも上に出す。
  - 動いている間に管理画面でポートを変えると、知らせを消す (→ architecture.md「ポートの切り替え」)。
  - mDNS と共有で渡すアドレスは、実際のポートを案内する。
  - `weblav-service` はずらさずに失敗する (`Fail`)。開発や e2e で動かすとき、黙って別のポートで動かないように。
- **「再起動」は、終了と同じ確認をしてサーバーを止めきってから、次の WebLAV を起動して終わる** (`src/tray/restart.rs`)。不調のときに、終了してから手で起動しなくてよいように。画面が応答しなくても、終了と同じく1秒で確認を打ち切って進む。
  - 二重起動のロックを外した後に起動するので、次の WebLAV は待たずに動き出す。起動できなければ、開き直すよう伝えて終わる。
  - ウィンドウは、再起動の前に開いていたときだけ、`[tray] open_window_on_launch` によらずホームで開き直す。消えたままだと再起動に失敗したように見え、閉じて使っている人には余計なウィンドウが出るため。開いていたかは、データの置き場所の `weblav.restart` で渡し、次の WebLAV が読んで消す。macOS のサンドボックスの中から `open` で開くと、引数が渡らないため。起動できずに読まれなかったものは、2分で無効にする。
  - macOS: `open -n` で .app を開く。サンドボックスの中から実行ファイルを直に起動すると、親のサンドボックスを継いで、アプリとして動けないため。環境変数も渡らない (`open --env` も効かない) ので、`WEBLAV_HOME` を付けて動かしていた .app は、再起動すると既定の置き場所で動き出す。
  - Windows: MSIX では、アプリの ID で起動する (`IApplicationActivationManager`)。実行ファイルを直に起動すると、パッケージの外で動いて、データの置き場所が変わることがあるため ([UpdateProcThreadAttribute](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute) の `PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY`)。
  - Linux: 同じ場所の実行ファイルを起動する。動いている間にパッケージが更新されていれば、新しい版が動き出す。
- 「終了」でサーバーも止める。処理中の応答は最大10秒だけ待つ (`SHUTDOWN_GRACE`)。動画の再生などで接続が続くと、いつまでも止まらないため。
- サーバーが自分で落ちたら (`ServerExited`)、トレイも閉じてプロセスを終了する。トレイだけ残しても意味がないため。
- Windows のサインアウト・シャットダウン (`WM_ENDSESSION`) でも、サーバーを止めてから終了する。
  tao はこのとき `LoopDestroyed` を送った直後にプロセスを終了するので、そこで止める。
- **二重起動のロック (`single_instance`) で1つに絞る**。ロックファイルはデータの保存先の `weblav.lock`。
  重ねて起動したほうは、エラーを出す代わりに、実行しているほうにウィンドウを出させて終了する (`POST /api/v1/app/show-window`。この PC の中からだけ通す)。ログイン時の自動の起動が重なったときは、何も出さずに終了する。
  頼むアドレスは、実行しているほうがデータの保存先の `weblav.addr` に書いた実際の待ち受けのアドレス。ポートをずらして起動していることがあるため。
  - 実行しているほうは、応答できるようになってから書く。重ねて起動したほうは、これが現れるまで最大15秒待ってから頼む先を決め、現れなければ `config.toml` のアドレスを使う。
    待ち受け自体は DB の準備より前に始まる (ずらした番号を先に決めるため) ので、つながるかでは起動の途中かを見分けられない。
  - ロックファイルに書かないのは、Windows のファイルロックがほかのプロセスからの読み取りも止めるため。
  - 止まる途中 (「終了」のあと、処理中の応答を待つあいだ) に重ねて起動したときは、止まるのを最大20秒待ってから普通に起動する。止まりかけのほうに頼んで終了すると、どちらも実行中でない状態が残るため。
    止まる途中かは `weblav.addr` がないことで見分ける (止めるときに最初に消す)。起動の途中でもないが、そのときは書かれた時点で待つのをやめる。
  自動で起動したあとにスタートメニューから開いたとき、何も起きないと起動しなかったように見えるため。
- 起動の失敗はメッセージボックスで伝える (→ 「コンソールの扱い」)。

### 設定とデータの置き場所

- ログインした人ごとの置き場所に置く (`directories::ProjectDirs`)。macOS・Linux と同じ決め方。
  - 設定: `%APPDATA%\amiiby\weblav\config`
  - データ: `%LOCALAPPDATA%\amiiby\weblav\data`
  - MSIX で入れると、ここに書いたものはパッケージごとの場所にリダイレクトされる (→ 「MSIX (Windows)」)。
- 環境変数 `WEBLAV_HOME` があれば、そちらを使う (`just dev-backend` など)。
- 保存先の中は、共有の中にあっても一覧・スキャン・配信から外す (→ folders.md「共有」)。設置者が親フォルダーを選んでも巻き込まれない。

### 読めるファイル

- サーバーはログインした人として動くので、その人が読めるファイルだけを配れる。
- 登録したフォルダーの外を読ませない守り (→ folders.md「共有」) は、これまでどおり。

### 実機での確認

Windows の実機で次を確認した。
- スタートメニューからもう一度開いても、トレイのアイコンは増えない。
- 「終了」で、プロセスも待ち受けのポートも消える。

フォルダーの登録・UNC パス・ループバックの制限は、Windows のサービスとして `weblav-service` を動かしていたバージョンで確認した。サーバーの構造が同じなので、常駐アプリでも当てはまる見込み。

### ほかの OS

- macOS は Windows と同じく、トレイがサーバーを同じプロセスで動かす (`tray::run`)。
  ログイン項目でメニューバーに常駐させる。登録はトレイの「ログイン時に起動」で行う (→ システムトレイ)。サービス (LaunchDaemon) にすると、プライバシー保護 (TCC) のため、書類や外付け・ネットワークのボリュームを読むのに事前にフルディスクアクセスの許可が必要だ。
- Ubuntu も同じく、トレイがサーバーを同じプロセスで動かす (`tray::run`)。ログイン時の起動は XDG Autostart で行う (→ システムトレイ)。

## Mac の配るバージョン

Mac App Store に出すバージョンを `just release-mas` で作成して上げる。審査が通らないときに Store の外で配るバージョンは `just release-mac` で作成する。
どちらも手元の Mac で、CI が成功した main (却下の直しは `release/<バージョン>`、ほかの OS が先に出したバージョンはそのタグ。→「バージョンとタグ」) から実行する (`scripts/release-mac.mjs`。署名の鍵を手元に保管したままにするため)。
- コミットしていない変更があるときと、浅い履歴 (画面に出すビルド番号を数えられない) のときは、いつも止まる。
- 上げずに pkg までを作成する `just release-mas --no-upload` を除いて、作成してよいコミットか確かめる (→「バージョンとタグ」)。
- `CFBundleVersion` は作成した時刻なので (→「バージョンとビルド番号」)、同じコミットからも上げ直せる。

両方の CPU 向けに `cargo build --target` で作成した実行ファイルを `lipo` でまとめたユニバーサル版にし (動かせる最も古い macOS は、Info.plist の `LSMinimumSystemVersion` をビルドの `MACOSX_DEPLOYMENT_TARGET` にも使って揃える)、`.app` の組み立ては `just bundle-mac` と同じもの (`scripts/mac-app.mjs`) を使う。

- `just release-mas`: プロファイルを `Contents/embedded.provisionprofile` に埋め込み、Apple Distribution で署名し、Mac Installer Distribution で署名した pkg にして、`altool` で App Store Connect に上げる。上げたバージョンは、処理が完了すると TestFlight に出る。
  - 署名の権限は `installer/macos/weblav.entitlements` に、プロファイルと結ぶ権限 (`com.apple.application-identifier`・`com.apple.developer.team-identifier`) を追加したもの。この2つをプロファイルのないバージョンに付けると起動できないので、ファイルには書かず、script が実行するたびに追加する。
  - プロファイルの OS・App ID・期限は、ビルドの前に確認する。developer.apple.com では iPhone 用の「App Store Connect」と Mac 用の「Mac App Store Connect」が並び、取り違えやすいため。
  - pkg は `target/release-mas/<版>/` に置く。`just release-mas --no-upload` は、上げずに pkg までを作成する (作り方を変えたときに試す)。
- `just release-mac`: hardened runtime を付けて Developer ID で署名し、「アプリケーション」へのリンクと一緒に DMG にして署名・公証し、公証の結果を綴じて Gatekeeper が通すことを確認して、`target/release-mac/<版>/` に置く。
- 必要なもの:
  - キーチェーンの証明書。Store のバージョンは Apple Distribution と Mac Installer Distribution (キーチェーンでは 3rd Party Mac Developer Installer と出ることがある。Xcode の「Manage Certificates…」で作成できる)。Store の外のバージョンは Developer ID Application (作成できるのは Apple Developer の Account Holder だけ。[Create Developer ID certificates](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/))。
  - `APPLE_PROVISIONING_PROFILE` (Store の版だけ): Mac App Store Connect のプロビジョニングプロファイル (App ID `com.amiiby.weblav`、Apple Distribution の証明書と結ぶ) のパス。期限 (1年) が来たら developer.apple.com の Profiles で作成し直す。
  - キーチェーンの認証情報: 公証とアップロードに使う Apple Account のメールアドレスとアプリ用パスワード (`just release-mas --no-upload` では必要ない)。アプリ用パスワードは https://account.apple.com の「サインインとセキュリティ」で作成し、`just mac-credentials` で、ログインのキーチェーンの汎用パスワードの項目 `com.amiiby.apple-app-password` (アカウントはメールアドレス) に登録する。メールアドレスを聞いた後に、`security` がパスワードを2回聞く。登録し直すと前の項目と置き換わる。項目がないか複数あると、ビルドの前に止まる。公証では `notarytool` の引数で渡すので、公証を待つ間は同じ Mac のほかのプロセスから見える。アップロードでは環境変数で渡す。

## Linux の配るバージョン

- 配るのは amd64 の .deb だけ。Ubuntu には自前の apt リポジトリで、Arch Linux には .deb を展開するだけの AUR の `weblav-bin` で届ける。どちらも、更新は OS のふつうの更新で届く。
- 入れるのはトレイの `weblav` と、ランチャーの項目 (`installer/linux/weblav.desktop`) とアイコン。.deb は cargo-deb が `Cargo.toml` の `[package.metadata.deb]` から作成する。依存は cargo-deb が実行ファイルから書き出すもの (ウィンドウの WebKitGTK など) に、実行時に読み込むので書き出されないトレイの `libayatana-appindicator3-1` と起動失敗時のダイアログに使う `zenity` を追加する。ウィンドウで動画と音声を再生するための GStreamer のプラグインは、推奨 (apt は一緒に入れる) にする。AUR のパッケージには推奨がなく、任意の依存は一緒に入らないので、必須の依存にする。
- `.github/workflows/release-linux.yml` が、バージョンのタグの push で .deb を作成し、GitHub Releases に上げ、apt リポジトリと AUR を新しいバージョンにする。PR でこの workflow か `actions.lock` か `packaging/` か `installer/linux/` か `Cargo.toml` を変えたときは、使い捨ての鍵で公開の手前まで実行し、apt と pacman で実際に入れて、実行ファイルが読む共有ライブラリが揃うかまで確認する。
- 公開しているバージョン (GitHub Releases にある最新のバージョン) より古いバージョンのタグでは、.deb を作成するだけで公開しない。ストアの審査で断られたバージョンを直すブランチからは、main の新しいバージョンより後にタグを打つことがあり、公開すると apt・AUR・GitHub Releases の最新が古いバージョンに戻るため。公開の流れは1つずつ実行し、続けて push したタグも、前の流れが公開したバージョンと比べる。
- .deb は、支える中でいちばん古い Ubuntu (24.04) で作成する。glibc などのライブラリは、古いバージョンに合わせて作成すれば新しいバージョンでも動くため。
- apt リポジトリは GitHub Pages (`https://miyabi-satoh.github.io/weblav`) に置く (`packaging/apt/build-repo.sh`)。apt は Packages の `Filename` をリポジトリの URL からの相対で引くので、GitHub Releases の .deb は指せず、.deb も Pages に置く。置くのは現在の版だけにし、前のバージョンは GitHub Releases に残す。apt が更新に使うのは最新バージョンだけで、バージョンを重ねると Pages の容量の上限 (1 GB) に近づくため。
- 初めてタグを打つ前に、Pages の公開元を GitHub Actions にし、`github-pages` の環境の配備のルールに `v*` のタグを追加する (既定では main からしか配備できず、タグの push からの配備が止められる)。
- apt リポジトリの署名の鍵は GitHub の環境 `apt-signing` の secret (`APT_SIGNING_KEY`) に置く。この環境は `v*` のタグからだけ使える。公開鍵は workflow がその鍵から書き出して `weblav.gpg` として Pages に置き、利用者は `signed-by` でこのリポジトリにだけ結ぶ。
- AUR へは、`packaging/aur/PKGBUILD.in` に版とハッシュを埋め、`.SRCINFO` を作成して、secret (`AUR_SSH_PRIVATE_KEY`) の鍵で push する。secret がなければ、警告を出して AUR だけを飛ばす。配るアプリはソースの `LICENSE` でなく利用規約で扱うので、ライセンスには利用規約の URL を書いたファイルを入れる。

## MSIX (Windows)

Windows は Microsoft Store から MSIX で配り、ほかの形では配らない。
Store に MSIX で出すと、審査のあとで Microsoft が署名し直すので、証明書を買わずに SmartScreen の警告を避けられる ([Code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options))。
Smart App Control も、Store の署名がある MSIX を許可する範囲に入れている ([Smart App Control の許可の規則](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/create-appcontrol-policy-for-lightly-managed-devices))。

- マニフェストは `installer/msix/AppxManifest.xml`。`just msix` (`scripts/msix.mjs`) がバージョンと発行元を埋め、exe とロゴ (`assets/msix/`、`just generate-icon` で作成する) を並べて `makeappx` で固め、試しに入れるバージョンは `signtool` で署名する (`--store` では署名しない)。必要なのは Windows SDK。
- 内容は `weblav.exe` (→ 「exe の分担」)。
- 宣言するもの
  - `runFullTrust`: 普通のデスクトップアプリとして動かす。Store で「ほとんど承認しない」とされる機能 (`packagedServices` など) は使わない
  - `privateNetworkClientServer`: LAN から受ける。`internetClientServer` は付けない
    (Windows の実機で確認したところ、付けると Windows が自動で足す受信規則にパブリックのネットワークまで含まれると分かった。LAN の中だけで使う前提に反する)
  - `windows.startupTask`: ログインしたときに起動する。初めはオフ (`Enabled="false"`) で、サイト設定かトレイのメニューか「設定」でオンにする (→ 「システムトレイ (`weblav`)」)
  - `windows.firewallRules`: `weblav.exe` への TCP の受信を、プライベートとドメインのネットワークだけで許可する
- **Store の更新で閉じられたら、更新の後に起動し直す** (`RegisterApplicationRestart`。[Integrate your desktop app with Windows using packaging extensions](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/desktop-to-uwp-extensions) の「Restart automatically after receiving an update from the Microsoft Store」)。
  常駐していても、更新が入るとアプリは閉じられ、次のログインまで LAN からつながらなくなるため。依頼するのは更新される側の版なので、最初に出す版から入れておく。
- **Windows 11 は新しく接続したネットワークを既定でパブリックにする**。
  家庭の Wi-Fi でもパブリックのままだと他の端末からつながらないので、マニュアルでプライベートへの切り替えを案内する。
  トレイでパブリックであることを通知する機能は持たない。
  有線・Wi-Fi・VPN が重なるとどのネットワークを見るか決めにくく、出先ではパブリックが正しい状態で、確認する場所も直す場所も Windows の設定のため。
- 試しに入れるときの署名は、`installer/msix/new-test-cert.ps1` で作成する自己署名の証明書 (`CN=WebLAV Test`) で行う。
  このスクリプトは、証明書を作成する PC の「信頼されたユーザー」(LocalMachine の TrustedPeople) にも入れる。別の PC に入れるときは、そちらでも同じストアに入れる。
- Store に上げるバージョンは `just msix --store` で作成する (`dist/weblav-v<version>-store.msix`)。発行元をパートナー センターが示す値にし、署名はしない (Store が署名する)。
  - `Name`: `amiiby.WebLAV`・発行元の表示名: `amiiby`
  - Package Family Name: `amiiby.WebLAV_tv82n7df3ay6j`。マニュアルの「運用する」の置き場所はこれで書いている。自己署名で試しに入れたものは発行元が違うので、名前の後ろが変わる。
- **Store に出す版番号は、先頭を 1 以上にする**。`Cargo.toml` の `x.y.z` から `x.y.z.0` を作成する。
  4つ目は Store が使うので 0 のまま、先頭は 0 にできない ([App package requirements](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/app-package-requirements))。WACK はこれを咎めない (`0.1.0` でも通った)。
- 同じ版番号のまま内容を替えたものは、上から入れられない (0x80073CFB。`-ForceUpdateFromAnyVersion` でも同じ)。
  外すとデータ (下記) とログイン時の起動の状態も消えるので、試しのバージョンは版番号の4つ目をコミットの数にして、コミットが進むたびに上から入れられるようにしている。
  `just install-windows` が、作成して上から入れ直す。動いていれば、更新の後に起動し直す登録 (上の「Store の更新で閉じられたら」) が効き、ウィンドウを開かずに自動で戻る。止まっていれば起動しない。
  入っている版と4つ目が同じとき (コミット前の直しを入れ直すとき) は、その次の番号で作成する。
  作業中のブランチのバージョンを入れた後にスカッシュマージした main を入れると番号が下がるので、`-ForceUpdateFromAnyVersion` で下がる向きも上から入れる。

### 設定とデータの置き場所

- `%APPDATA%`・`%LOCALAPPDATA%` に書いたものは、パッケージごとの場所 (`%LOCALAPPDATA%\Packages\<パッケージ名>\LocalCache\{Roaming,Local}`) にリダイレクトされる (実機で確認)。
  - アンインストールで、設定とデータ (DB など) は尋ねられずに消える。
- 消えるのは Store アプリの普通の動きなので、置き場所は変えずに受け入れる。アンインストールの前にバックアップ (→ access.md「バックアップとリストア」) が必要なことは、マニュアルの「運用する」で伝える。
  - 仮想化を外す `unvirtualizedResources` は、資料で PC ゲーム向けとされ、ほかの用途は想定されていない ([App capability declarations](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/app-capability-declarations))。Store の審査を通らない見込みなので使わない。
  - `AppData` の外に置けばリダイレクトされないが、Windows の普通の置き場所から外れ、アンインストールしても残り続けるので採らない。

### 実機での確認

自己署名で作成したものを Windows の実機に入れて確認した。
トレイ・サインイン時に起動・ファイアウォールの規則・更新とアンインストール・WACK は、`just msix-check-vm` が VM の中で、配る形のまま自動で見る (→ e2e/README.md「MSIX 版の確認」)。

- ファイアウォールの規則は、ダイアログなしで入る (パブリックのネットワークで初めて起動したときに出るダイアログは → 「初回起動時の警告」)。対象はプライベートとドメインのネットワークだけで、LAN の他の端末からつながる。
- 起動するとトレイに出る。「サインイン時に起動」をオンにすると、ログインで自動起動するように登録される (実際のサインインでは確認していない)。
- Smart App Control がオンの PC で、Store から入れた版が止められずに動くことは、1.0.0 を SAC をオンにした Windows 11 の VM に Store から入れ、手で確認した (2026-11-19)。今は `just store-check-vm win11-26h2 sac` で、Windows 11 の VM の SAC をオンにした状態に Store から入れて起動し、SAC が止めた記録が無いことを自動で見る (→ e2e/README.md「Store の版の確認」)。Store の署名が付くのは Store から入れたときだけなので、Store に出した後でないと確認できない。
- WACK (Windows App Certification Kit) の必須のテストはすべてパスする (WACK 10.0.28000.3231)。手で流すときは、リポジトリの直下で、管理者の PowerShell から実行する (`/?` にも管理者の権限が必要)。
  ```
  $appcert = "${env:ProgramFiles(x86)}\Windows Kits\10\App Certification Kit\appcert.exe"
  & $appcert reset
  & $appcert test -appxpackagepath "$PWD\dist\weblav-v<version>.msix" -reportoutputpath "$PWD\data\wack-report.xml"
  ```
  - `appcert.exe` はフルパスで呼ぶ。管理者で開き直した PowerShell では PATH に入っていない。
  - `-appxpackagepath`・`-reportoutputpath` は絶対パスで渡す。相対パスでは「指定されたパッケージ ファイルは存在しません」「有効なパスである必要があります」で止まる。
  - 落ちるのは任意のテスト「ブロック済みの実行可能ファイル」だけ。`weblav.exe` が `CreateProcessW` と `PowerShell`・`cmd.exe` などを参照しているため (`PowerShell` はトレイから URL を開く `open` クレート)。
  - 任意のテストは Store の審査の判定に使われず ([Windows Desktop Bridge app tests](https://learn.microsoft.com/en-us/windows/uwp/debug-test-perf/windows-desktop-bridge-app-tests))、このテストは S モードの Windows で動かないおそれを通知するものなので、直さない。

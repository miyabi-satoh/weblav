# OS ごとの自動の確認

`just ci` の単体テスト・API のテスト・Playwright の E2E (`frontend/e2e/`) では通らない、OS とつながる所を、配る形のアプリで動かして見る。CI の runner には OS のメニューバーやデスクトップが無いので、その OS の VM で回す (Windows の、実物の NAS を使う確認だけは、手元の機で回す)。

## ビルドと確認を分ける

`just macos-check-vm` と `just msix-check-vm` は、確認用のアプリをビルドしてから VM の確認を実行する。依存からビルドする回は、合わせて15分を超えることがある。間にほかの重い処理を挟めるように、ビルドと、VM ごとの確認を1つずつ別に実行する。macOS の確認は、VM ごとの全部でも15分を超えるので、さらに `--shard` で2つに分ける。

```
# macOS
just macos-check-build
just macos-check-vm macos-27 --no-build --shard=1/2
just macos-check-vm macos-27 --no-build --shard=2/2
just macos-check-vm macos-26 --no-build --shard=1/2
just macos-check-vm macos-26 --no-build --shard=2/2

# Windows
just msix-check-build
just msix-check-vm win10-22h2 --no-build
just msix-check-vm win11-26h2 --no-build
```

`--shard=2/2` はウィンドウの中の操作 (`macos/window-*.test.mjs`)、`--shard=1/2` はそれ以外の全部を流す。両方を流すと、分けずに流したときと同じものを確認したことになる。

`--no-build` は、前に作ったアプリをそのまま使う。ビルドを始めた後にアプリに入るファイルが変わっていれば (コードを変えた・消した・コミットを切り替えたなど)、古いアプリで確認しないよう、確認を始める前 (VM なら起こす前) に止まる。手元で流す `just msix-check --no-build` も同じ。どのファイルを見るかは `lib/build-freshness.mjs` の `needsRebuild`。

## macOS の確認

```
just macos-check-vm macos-27          # macos/*.test.mjs を全部、macOS 27 の VM で
just macos-check-vm macos-26 menu-bar # macos/menu-bar.test.mjs だけ、macOS 26 の VM で
just macos-check-vm macos-27 --no-build # アプリを作り直さずに回す
just macos-check-vm macos-27 --shard=1/2 # 2つに分けた片方だけを回す
```

確認する項目は [テストの構成](../docs/testing.md#macos-の確認の一覧) にある。

- **VM の中で流す**。Apple シリコンの Mac の上で VM を使い捨ての複製から起こし、終われば捨てる。キーボード・マウス・画面は VM のものなので、その間もホストの Mac を使える。VM の起動と鍵は vm-checks skill の `vm.sh` がする。skill は `~/.claude/skills/vm-checks` に置き、別の場所なら環境変数 `VM_CHECKS_HOME` で指す。VM の作り方と、ゲストエージェントに与える許可 (画面収録・アクセシビリティ・フルディスクアクセス・System Events のオートメーション) は、その skill の README にある。
- **確かめ用の束はホストで作る**。既定ではブランチから `target/release/bundle-check/WebLAV Check.app` を作り、テストと一緒に VM に送る。確かめ用の写真と動画も `ffmpeg` (`brew install ffmpeg`) でホストに作って送る。ビルドは VM を起こす前に済ませる。
- **VM の用意** (`macos-vm/prepare.sh`): Finder をリスト表示・拡張子の表示にし、落ちたことを知らせるダイアログを止め (前面に残り、続くテストの操作が届かなくなるため)、NAS の代わりの共有を立て、WebLAV が送る速さを 240Mbit/s に絞る (`macos-vm/limit-speed.sh`)。絞らないと、落としている途中の場面 (`window-leave`) で、閉じて終了するまでの間に VM のディスクが埋まる。受けている途中の場面を見終えて残りを待つだけのところは、絞りを緩めて待つ時間を短くする (`lib/macos.mjs` の `loosenSpeedLimit`)。絞りは、入れたときにまれに macOS のカーネルの中で止まり、WebLAV のポートが応えなくなるので、通ることを確かめ、止まっていれば入れ直す。
- **NAS の共有** (`nas`) は、VM の中の SMB の共有で見る。macOS は自分の番地の 445 番への接続を断るので、別のポートの中継 (`macos-vm/smb-relay.mjs`) を挟む。初めてのサーバーの確認とパスワードの窓には `macos-vm/connect-nas.js` が答え、キーチェーンに保存させる (`security` コマンドで先に入れておいても、窓は出るため)。アプリから見える経路 (OS のマウント・取り出し・つなぎ直し・ごみ箱が使えないこと) は LAN の NAS と同じ。
- **フォーカスを使う** (フォルダー選択の窓に場所を打つ)。打つたびに WebLAV が前面かを確かめ、外れていたら打たずに落ちる。打つ間だけ英字の入力ソースにし、落ちても戻す (日本語のままだと変換に入るため)。
- **メニューは開いたままにしない**。項目はアクセシビリティから読んで押す (`lib/macos.mjs` の `readMenu`)。メニューを開いている間は、アプリのイベントループが止まるため。
- **ほかのアプリの窓を操作する** (`window-files` など)。Finder の窓を開いてファイルをドラッグし、終わったら閉じる。窓は Dock とメニューバーを除いた範囲 (`lib/macos-web.mjs` の `visibleArea`) に重ならないように置き、押す前に、その点が画面の中にあって狙った要素に当たるかを AX で確かめる (`pointInfo`)。YouTube の埋め込みを読むので、インターネットにつながっている必要がある。
- **既定のブラウザーを開く** (`window-links` など)。外へのリンクの先は、確認が VM の中に立てる仮のサーバー (`127.0.0.1`) にし、要求が届くのを見る。
  ログインが切れた場面は、確かめ用の DB を書き換えて作る (ログインの世代を上げる・作ったセッションをすぐ消すトリガーを一時的に置く)。
- **シナリオごとの起動**: 各確認は、Finder を前面にし、新しいアプリのデータと WebKit・Cookie の状態から起動する。起動し直しの確認は、そのシナリオの中で作ったデータを引き継ぐ。
- **画面が止まったら、残りを流さずに終わる**。VM の画面を描く WindowServer は、仮想の GPU のドライバーの呼び出しから戻らなくなることがあり、同じ VM では実行し直しても通らない。`screencapture`・`osascript`・`open` には上限を付け (`lib/macos-call.mjs`。指定しなければ 60 秒)、過ぎたらウィンドウの一覧を問い合わせる。それも 60 秒戻らなければ、画面が止まったとみて終了コード 124 で終わる。WebLAV の不具合ではないので、`just macos-check-vm` から実行し直す。
- **記録**: `target/vm-checks/<VM>/<日時>-macos-check/` に、テストの出力 (`output.txt`)・アプリの標準エラー (`app-stderr.log`)・落ちた回の記録 (`failures/<ファイル名>/<シナリオ名>/`。アプリのログ・画面の画像・ウィンドウの情報・送る速さの絞りとポートの状態・テストのメモ・エラー。ウィンドウかメニューの一覧の読み取りに、アプリが1秒以上応えなかったときは (起動を待つ間を除く)、応えない間のアプリと WebKit のプロセスのスタックも、テストごとに1回だけ取って `hang/` に残す)・実行中に出たシステムの確認のダイアログ (`failures/system-dialogs.txt`)・実行中に WebLAV が落ちたときの OS のクラッシュの記録 (`failures/crashes/weblav-<日時>.ips`) を残す。クラッシュの記録は、テストが成功していても集め、出力の最後に知らせて、実行を失敗にする。

### ウィンドウを撮る

`just macos-capture-vm macos-27` で、ホームのウィンドウ・共有の一覧・フォルダー選択の窓・メニューバーのメニューを、日本語と英語で撮る。場面の名前 (`window`・`share`・`folder-dialog`・`menu-bar`) を添えると、その場面だけを撮る。解像度・倍率・テーマを固定した撮影用の VM を使うので、何度撮っても同じ大きさになる。画像は `target/vm-captures/<VM>/<日時>-macos/shots/` に出る。場面は `macos-vm/scenes.mjs` にある。

### 通った行を測る

単体テスト・`frontend/e2e/`・この確認で通った Rust の行を、`cargo llvm-cov` で1つの報告にまとめられる。
OS とつながる所 (`src/tray/` など) は、この確認でしか通らない。

1. `node scripts/build-stamp.mjs start macos-check-build` でビルドを始めた時刻を控え、`just frontend-build` で画面を作る。`eval "$(cargo llvm-cov show-env --sh)"` の後に、`cargo llvm-cov clean --workspace`・`cargo test`・`cargo build --bins --features debug-embed`・`(cd frontend && node scripts/run-e2e.ts)` を流す (計測つきのデバッグビルドになる)。`debug-embed` を付けないと、画面とマニュアルをソースの置き場から読むので、サンドボックスの中のアプリでは出ない。`just e2e-local` は使わない (feature を付けずに `weblav-service` を作り直し、計測の記録と実行ファイルが合わなくなる)。
2. `node scripts/bundle-mac.mjs --check --binary target/debug/weblav` で確かめ用の束を作り、`node scripts/build-stamp.mjs finish macos-check-build` を流す。
3. `just macos-check-vm macos-27 --no-build --profile` で回す。通った行の記録は、記録の置き場の `cov/` に持ち帰る。サンドボックスの中のアプリはコンテナの外に書けないので、VM の中ではコンテナに書かせている。記録は、アプリがふつうに終わるときに書かれる (確かめ用のアプリは、まず終了の要求で止める)。書き続ける形 (`%c`) は、macOS では Rust の計測の区画がページにそろわず、空の記録になる。
4. `cov/` の `.profraw` を `target/` に写し、`cargo llvm-cov report` で報告を作る。

デバッグビルドは、objc2 がクラスの登録とメッセージの型を確かめるので、リリースビルドで見過ごされる食い違いで落ちる。落ちた理由の文言は標準エラーにだけ出るので、記録の `app-stderr.log` を見る (`open` で起動する経路だけ)。

## MSIX 版の確認

```
just msix-check-vm win10-22h2              # VM の中で、VM で流すものを全部
just msix-check-vm win10-22h2 tray         # VM の中で msix/tray.test.mjs だけ
just msix-check-vm win10-22h2 --no-build   # 作り直さずに、前に作った MSIX で回す
just msix-check-vm win11-26h2 wack         # VM の中で WACK だけ
just msix-check                            # 手元で、手元で流すもの (NAS)
```

見るもの: パッケージの更新・データの置き場・ファイアウォールの規則・アンインストール (`package`)、トレイのメニューとサインイン時に起動・多重起動 (`tray`)、アプリのウィンドウ (`window`)、フォルダー選択の窓・ごみ箱・使用中のファイル (`folders`)、NAS の共有と NAS が戻ったとき (`nas`)、電源の切れた NAS (`offline`)、mDNS の名前 (`mdns`)、WACK (`wack`)。確認する項目は [テストの構成](../docs/testing.md#windows-の確認の一覧) にある。

- **NAS のほかは VM の中で流す** (`package`・`tray`・`window`・`folders`・`offline`・`mdns`・`wack`。`lib/msix-places.mjs`)。手元の画面と入力を使わないので、回している間も PC を使える。Hyper-V の VM は、vm-checks の流し手 (`vm.ps1 run`。`~/.claude/skills/vm-checks/`、`VM_CHECKS_HOME` で変えられる) が、VM の鍵を取り、決めたチェックポイントに戻して起動し、ファイルを写して流し、記録を持ち帰って止める。VM の名前・アカウント・チェックポイントは流し手の設定 (`~/.claude/vm-checks.json`) にある。
  - 手元では、確かめ用のパッケージを作り、VM に写すもの (`e2e/`・確かめ用の MSIX・手元の `node.exe`・試しの署名の証明書の公開鍵) をリポジトリと同じ並びで `target/vm-checks/stage-msix/` に置くだけ。VM の中では、昇格したセッションで、証明書を `LocalMachine\TrustedPeople` に入れ、ネットワークをプライベートにしてから (`msix-vm/prepare.ps1`。Hyper-V の既定のスイッチはパブリックになり、WebLAV のファイアウォールの規則の外なので、許可を尋ねる窓が出るため)、ログインしたユーザーの画面で `msix-run.mjs --no-build` を流す (`msix-vm/guest.ps1`)。
  - Windows 10 のタスクバーの通知領域は UI Automation にアイコンが出ないので、トレイのアイコンは GUID で `Shell_NotifyIconGetRect` から位置を取って押す (`lib/windows-tray.mjs`)。更新の後に GUID での登録を断られたアイコンは、持ち主のウィンドウと番号で引く。隠れたアイコンは位置が取れないので、VM の中は「常にすべてのアイコンを通知領域に表示する」にする (`msix-vm/guest.ps1`)。Windows 10 の「非表示のアイコン」の中から押す道は見ていない。強制終了した WebLAV のアイコンは、マウスが上を通るまで通知領域に残って同じ GUID で引けてしまうので、トレイの確認は起動の前に通知領域の上をカーソルでなぞって消す (`clearTrayGhosts`)。VM の中では、指定の順によらず `package` を `tray` の後に流す。Windows はトレイのアイコンの GUID を最初に登録した実行ファイルのパスに結び付け、試しの署名のパッケージでは、`package` が先に起動する前の版のフォルダーから新しい版のフォルダーへ登録を引き継がず、後の `tray` で、アイコンを GUID で引けなくなるため (`lib/msix-places.mjs`)。`package` の最初の確認は、更新の後に登録を断られる動きを見られるよう、始めにエクスプローラーを強制終了して、この結び付きを忘れさせる。タスクバーの天気 (ニュースと関心事項) は、マウスが上を通ると開いてクリックを奪うので、ポリシーで出さない (`msix-vm/prepare.ps1`)。同じく前を覆うものとして、外へのリンクの確認で開く Edge の初回の案内をポリシーで出さず、ポートを塞ぐ確認で待ち受ける写した `node.exe` には、許可を尋ねる窓が出ないよう先に受信の規則を入れる (`msix-vm/prepare.ps1`)。
  - ウィンドウの中のページは、Chrome DevTools プロトコルで読んで操作する (`lib/windows-web.mjs`)。配る形のアプリには手を加えず、VM の中だけ、WebView2 のポリシー (`AdditionalBrowserArguments`) で `weblav.exe` のデバッグのポートを開ける (`msix-vm/prepare.ps1`)。
  - Windows 10 では、昇格していないと `Get-NetFirewallRule` が拒否されるので、ファイアウォールの規則は COM の API (`HNetCfg.FwPolicy2`) で読む。
  - WACK (`wack`) は管理者の権限が要るので、昇格したセッションの準備 (`msix-vm/prepare.ps1`) で昇格したタスクを登録し、テストがそれを始める。UAC の確かめの窓は出ない。VM には WACK が無いので、タスクの始めに、Windows SDK のインストーラーで WACK だけを入れる (`msix-vm/wack.ps1`。VM の中で落とすので、ネットワークが要る。40秒ほど)。きれいな状態のチェックポイントには入れない。ほかの確認も使う状態に、ふつうの PC に無いものを足さないため。インストーラーの版は `msix-vm-run.mjs` の `SDK_SETUP`。報告は、下の記録の `out/wack-report.xml`。
  - 記録 (VM の中の出力 `output.txt`・落ちたテストの材料 `out/failures/`・終わった時の画面) は `target/vm-checks/<VM>/<日時>-msix-check/` に持ち帰る。
  - VM の中の出力は、終わってから持ち帰って流す (途中は流れない)。Ctrl+C で止めると、流し手が VM を止める。
- **手元で流すのは、VM の中では流せないもの** (`nas`)。LAN の実物の NAS を使い、UAC の確かめの窓を出す (VM の中の窓は押せない)。手元で VM のものを選ぶと止まる (逆も同じ)。

- **作るもの**: 配る形の MSIX (`dist/weblav-v<版>.msix`。`just msix` と同じもので、WACK にかける) と、同じ exe から確かめ用のパッケージ (`amiiby.WebLAV.E2E`) を、版の4つ目だけ違う2つで作る (`target/msix-e2e/`。`scripts/msix.mjs --e2e`)。更新の確認は、古いほうを入れてから新しいほうで上から入れる。
- **常用の WebLAV とは別のパッケージで動かす**。確かめ用のパッケージは、名前と表示名だけが常用の版と違う。データ (パッケージごとの場所)・StartupTask・ファイアウォールの規則はパッケージごとに分かれるので、常用の版のものには触れない。ポートは 18370 にする。
- **回している間は常用の WebLAV を止める**。トレイのアイコンの名前が同じで見分けられないため。終わっても起動し直さず、起動は使う人がする (回している間に窓のフォーカスを奪わないため)。止めるのは強制終了 (`Stop-Process -Force`)。
- **画面のロックを解いて流す**。回している間は画面を消さない。
- **マウスを使う** (VM の中)。トレイのメニューの項目は、位置を読んで本物のマウスで押す。フォルダー選択の窓は窓のメッセージで操作し、キーは打たない。エクスプローラーの窓が開いて閉じる。
- **NAS の共有** (`nas`) は、環境変数 `WEBLAV_E2E_SMB` に手元の SMB の共有 (`\\<ホスト>\<共有>`) を書いたときだけ回す。共有の直下に確かめ用のフォルダー (`weblav-e2e-<ランダムな6文字>`) を作って消し、空いているドライブの文字に一時的に割り当てる。NAS が戻ったときの確認では、この PC から NAS への SMB をファイアウォールの規則で1分ほど止める (管理者の権限が要るので UAC の確かめの窓が出る。規則 `WebLAV-E2E-SMB-block-<回の印>` は、確かめが落ちても3分で外れる。PC を眠らせる・電源を切るなどで外れずに残ったら、管理者の PowerShell で `Remove-NetFirewallRule -Name 'WebLAV-E2E-SMB-block*'` で外す)。確かめ用のファイルは、一覧で中を読まれない拡張子にする (中を読んだ直後に止めると、NAS の側にファイルが開いたまま残り、確かめ用のフォルダーを消せなくなるため。Nano と Buffalo LinkStation の SMB 1 で、WebLAV を使わずに読んでも起きた)。途中で止まった回が残したフォルダーは、次の回の始めに消す。
- **電源の切れた NAS** (`offline`) は、返事をしない宛先 (`\\192.0.2.1\share`) を共有にして、手元のフォルダーが待たされないことを見る。登録の口は今つながるフォルダーしか受け付けないので、止めている間に DB で共有のパスを書き換える。NAS を待つので20秒ほどかかる。
- **シナリオごとの起動**: 各確認の前に、残った確かめ用の WebLAV を止め、画面がロックされていないことを確かめ、トレイの「非表示のアイコン」を閉じ、WebView2 のプロセスが終わるのを待ってから、確かめ用のパッケージを外す。各確認はパッケージを入れ直して、新しいデータで起動する (データとサインイン時に起動の状態を引き継がない)。起動し直しの確認は、そのシナリオの中で作ったデータを引き継ぐ。終わったらパッケージを外す。
- **落ちた回の記録**: `failures/windows/<ファイル名>/<シナリオ名>/` に、アプリのログ (`app-logs/`)、デスクトップ全体の画像 (`screen.png`)、見えている窓の一覧 (前から順に。プロセスの名前と位置つき) と前面の窓とディスプレイ (`windows.json`)、起動した WebLAV が動いているか (`processes.json`)、シナリオを始めてから weblav が落ちた OS の記録 (アプリケーションのイベントログ。`crashes.json`)、開始時の状態 (`start-state.json`)、パッケージを入れ損なったときに残っていたフォルダーとファイル・ファイルを開いていたプロセス・WebLAV と WebView2 のプロセス (`package-install.json`) と OS の配置のログ (`package-install.log`)、メモ (`notes.txt`) とエラー (`error.txt`) を残す。取れなかったものは `evidence-error.txt` に残す。ファイル単位のテスト出力は `failures/windows/<ファイル名>/test-output.log` に残す。
- **中断**: Ctrl+C は同じコンソールのテストのプロセスにも直に届き、テストは実行中のシナリオの後片付けを流してから止まる。2度目の Ctrl+C か、60 秒たっても止まらなければ強制的に止める。
- **残るもの**: ごみ箱に、消したものと上書きしたもの (`weblav-e2e-<時刻>`・`weblav-e2e-overwritten-<時刻>`) が入る。共有にしたフォルダーは `target/e2e-msix/` に作る (AppData の下に作ると、パッケージの中から書いたものが外から見えないため)。

## Store の版の確認

```
just store-check-vm win11-26h2 sac
```

Smart App Control (SAC) がオンの Windows の VM に、Microsoft Store の公開中の版を `winget install --source msstore` で入れて起動し、Store の署名で入ったこと・8370 で待ち受けること・SAC が止めた記録 (CodeIntegrity のイベント) が無いことを見る (`msix-vm/store-guest.ps1`)。評価版のイメージの winget は古く、Store の接続先の証明書の固定が今の証明書と合わずに断られる (0x8a15005e)。Windows Update では Store のアプリは新しくならないので、winget-cli の最新のリリースの App Installer と依存を、リリースごとに1回だけ `target/vm-checks/winget/<タグ>/` に落とし、VM に写して入れてから使う (`store-vm-run.mjs`)。Store の署名は Store から入れたときにしか付かないので、手元で作った MSIX では見られない。入るのは公開中の版で、手元のコミットの版ではないので、Store に出した後に流す。サインインし直したときの自動の起動は見ない (VM の流し手は、回の途中でサインアウトできない)。結果は `target/vm-checks/<VM>/<日時>-store-check/out/store-check.json` に持ち帰る。

2 つ目の引数は、SAC をオンにした状態のチェックポイントの名前 (vm-checks の `variants`) で、流し手の `-Variant` に渡す。`win11-26h2` は、きれいな状態を SAC オフにしてあり (`msix-check-vm` はこちらで流す)、オンの状態は `sac` にだけある。きれいな状態が SAC オンの VM なら省いてよい。SAC がオンでない状態で流すと、ゲストが最初に落とす。

## Linux の確認

```
just linux-check-vm arch-hyprland          # VM の Hyprland で linux/*.test.mjs を全部
just linux-check-vm ubuntu-2604 tray       # VM の GNOME 50 で linux/tray.test.mjs だけ
just linux-check-vm ubuntu-2404 --deb <ファイル>   # 指した .deb (リポジトリからのパス) で回す
```

確認する項目は [テストの構成](../docs/testing.md#linux-の確認の一覧) にある。

- **VM の中で回す**。手元の画面・キーボード・フォーカスは使わない。VM は [yorozuya](https://github.com/miyabi-satoh/yorozuya) の `vm-checks` skill にある Linux の流し手 (`scripts/linux/vm.sh`) が、VM の鍵を取り、ディスクに書かずに起こして、回し終えたら (落ちても中断しても) 止める。使う VM は WebLAV 用のイメージ `weblav-<VM>` で、vm-checks の共通のイメージ (ユーザー `e2e` で自動でログインし、ydotool・Node などの道具が入っている) に、`e2e/vm-setup/` のスクリプトで NAS の確認の samba などを足したもの。
  - skill のフォルダー (yorozuya の `.agents/skills/vm-checks`) は `~/.claude/skills/vm-checks` に置く。別の場所に置いたときは、環境変数 `VM_CHECKS_HOME` でそのフォルダーを指す。
  - `arch-hyprland`: Arch と Hyprland (uwsm の下で起動。トレイは waybar、フォルダー選択の窓は xdg-desktop-portal-gtk)。Hyprland は 3D 描画が要るので、virgl を `egl-headless` で使う。
  - `ubuntu-2404`・`ubuntu-2604`: GNOME 46・50 (トレイは Ubuntu の AppIndicator の拡張)。
  - 作る: `vm.sh create weblav-<VM> --os <VM> --setup e2e/vm-setup/<ubuntu か arch-hyprland>.sh` (ディスクは `~/VMs/vm-checks/weblav-<VM>`。流し手と同じく、環境変数 `VM_CHECKS_DIR` で `~/VMs/vm-checks` の代わりを指せる)。VM が無いと、`just linux-check-vm` が作るコマンドを出して止まる。`e2e/vm-setup/` を変えたら、ディスクのフォルダーを消してから作り直す (作るときの1回だけ流れる)。
  - OS を更新する: `vm.sh update weblav-<VM>`。回す側はディスクに書かないので、更新はこれでだけ残る。
  - 1回は45分までの見込みで回す (ふだんは5分ほど)。流し手の記録 (シリアルの出力 `console.log`・終わった時の画面 `end.png`) は `target/vm-checks/<VM>/<日時>-linux-check/` に残る。画面つきで見るときは `vm.sh start weblav-<VM>` (手元の入力を取るので、input-takeover の鍵を取ってから)。
- **配る .deb を入れて回す**。`release-linux` の workflow が作った .deb のうち、.deb に入るファイル (`lib/build-freshness.mjs` の `needsRebuild`) が今のコミットと同じ回のものを `gh` で落として (`target/linux-vm/<コミット>/`)、Ubuntu は apt で、Arch は AUR と同じ PKGBUILD (`packaging/aur/PKGBUILD.in`) で作ったパッケージを pacman で入れる。どちらも依存を引いて入れ、実行ファイルが読む共有ライブラリが揃っているかも見る。
  - 当たる回が無ければ、push してから `gh workflow run release-linux.yml --ref <ブランチ>` で作る (PR で workflow や `packaging/` を変えたときは、PR の回が作る)。
  - .deb に入る変更をコミットしていなければ、.deb と食い違うので止まる。
- **確かめ用の動画は、ホストで `ffmpeg` で作って送る** (`lib/media.mjs`)。
- **テストごとの作りは macOS と同じ** (docs/testing.md「OS ごとの確認の作り」)。各テストの前に、残った確かめ用の WebLAV と、前のテストが開いたほかのアプリを止め、フォルダー選択の窓が前面に残っていれば Esc で閉じる。ごみ箱を確かめるフォルダーは `~/weblav-e2e-tmp` に作る。WebLAV は、ホームと別のファイルシステムにあるフォルダーではごみ箱を使わないため。
- **落ちたテストの材料は手元に写す**。回すたびに手元の `e2e/failures/linux/` を空にし、回し終えたら VM の中の同じ場所のものを写す (別の VM を続けて回すと、前の VM の材料は消える)。docs/testing.md「OS ごとの確認の作り」の材料に加えて、トレイのメニュー・ブラウザーの代わりが受けた URL・ジャーナルを残す。落ちたファイルの出力は `<ファイル>/test-output.log` に残る。テストが落ちた回は、起動からのジャーナルと GNOME の拡張の状態を、流し手の記録の `session.txt` にも残す (次の回で消えない)。画面の撮り方は下の「画面を撮る」。
- **止める**: Ctrl+C で、VM の中のテストが後片付けを済ませてから終わる。2度目で VM の中のテストを強制的に止め、VM が応えないときは3度目で手元の接続を切る。テストを回す前 (VM の鍵の待ち・起動・.deb を入れる間) は、1度で VM を止めて終わる。回し終えて材料を写している間は、写し終えるのを待つ (3度目で写すのをやめて終わる)。
- **確かめ用の WebLAV はデータの置き場を分ける**。データの置き場 (`WEBLAV_HOME`) を `~/weblav-e2e` に、ポートを 18370 にして動かす。トレイの文言は、起動するときの `LANG` で日本語と英語を出し分けて見る。
- **トレイ**は D-Bus の StatusNotifierItem と dbusmenu で、メニューを読んで項目を押す。
- **アプリのウィンドウ**の中は、アクセシビリティ (AT-SPI。`lib/atspi.py`) で読み、要素にフォーカスを移して、ydotool で Enter や文字を打つ (`lib/linux-web.mjs`)。アクセシビリティの「押す」操作では、ページのメニューが開かないため。
- **フォルダー選択の窓**は portal が出すので、ほかのアプリの窓 (Hyprland は foot、GNOME はテキストエディター) を前面にしてから窓を出させ、前面がそこから外れることと、ydotool で場所の欄 (Ctrl+L) に打ったパスが選ばれることで、窓がキーを受ける前面に出たことを見る。前面の窓は、Hyprland は hyprctl、GNOME はアクセシビリティ (AT-SPI。`lib/atspi.py`) で読む (GNOME 46 の窓は前面と読めず、前面の窓が読めなくなる)。
  - 窓の操作はデスクトップで違う。GTK の窓 (Arch) は、場所の欄に打って Enter で決まる。GNOME 47 からの Nautilus の窓 (ubuntu-2604) は、Enter でそのフォルダーへ移るので、選ぶ要求がまだ終わっていなければ、続けて「Select」を押す。窓は「最近使用したもの」で開くことがあり、そこでは打った場所へ移らないので、先にホーム (Alt+Home) へ移る。
- **外へのリンク**を開くブラウザーは、開いた URL をファイルに書くだけの代わりにする (`x-scheme-handler/http` の既定を書き換える)。VM の中に窓が残り、続くテストの前面を乱さないため。
- **NAS の共有**は、VM の中の samba が出す `smb://localhost/e2e` を、gio (gvfs) でつなぐ。取り外した共有をパスワードを聞かずにつなぎ直せるのは、利用者がパスワードを保存したときなので、Ubuntu の VM は合言葉の無い鍵束にパスワードを保存してある (Arch の gvfs は、保存したものが無くても guest でつなぐ)。
- **GNOME の画面を消さない**。VM は手で触らないので、回す前に、使われていないときに画面を消す・ロックする設定を切り (`gsettings`)、もうロックされていれば解く。ロックされると、GNOME がトレイの拡張を切り、トレイも窓も読めない。
- **画面を撮る**: 回している間は `vm.sh screenshot weblav-<VM> <ファイル>` で、QEMU の外から VM の画面を撮れる (GNOME は中から撮らせない)。落ちたテストの画面は、GNOME はこれで撮り、Hyprland は VM の中の grim で撮る (egl-headless で描く Hyprland の VM は、QEMU の外からは撮れない)。
- **残るものは無い**。VM はディスクに書かずに起こすので、入れた WebLAV・ごみ箱・既定のブラウザーの代わり・画面を消さない設定は、回し終えると消える。

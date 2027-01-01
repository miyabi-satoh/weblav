#Requires -Version 7
# VM の中で、vm-checks の流し手 (vm.ps1 run -AdminScript) が、確認の前に昇格したセッションで実行する (e2e/msix-vm-run.mjs が渡す)。
$ErrorActionPreference = 'Stop'

# 試しの署名の証明書 (公開鍵だけ) を LocalMachine\TrustedPeople に入れ、確かめ用の MSIX を入れられるようにする
# (手元では installer/msix/new-test-cert.ps1 が入れる)
& certutil.exe -f -addstore TrustedPeople (Join-Path $env:VM_CHECKS_FILES 'test-cert.cer')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Hyper-V の既定のスイッチのネットワークは「パブリック」になる。WebLAV のファイアウォールの規則はプライベートとドメインだけなので
# (docs/distribution.md「MSIX (Windows)」)、パブリックのままでは待ち受けを始めると許可を尋ねる窓が出る。
# 使う人の家や教室の LAN と同じ、プライベートにする
Get-NetConnectionProfile | Set-NetConnectionProfile -NetworkCategory Private

# Windows 10 のタスクバーの天気 (ニュースと関心事項) は、マウスが上を通ると大きなフライアウトを開き、トレイのアイコンを押すクリックを奪う。
# ポリシーで出さない (効くのはエクスプローラーが起動し直してから。msix-vm/guest.ps1 が起動し直す)。
# Windows 11 (ビルド 22000 以降) はこのタスクバーの天気がなく、同じキーは保護されていて書くと拒まれるので、Windows 10 だけで書く
if ([Environment]::OSVersion.Version.Build -lt 22000) {
    $feeds = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\Windows Feeds'
    New-Item -Path $feeds -Force | Out-Null
    Set-ItemProperty -LiteralPath $feeds -Name EnableFeeds -Value 0 -Type DWord
}

# 外へのリンクの確認は既定のブラウザー (Edge) で画面を開く。初めて開くと全画面の案内が出て前を覆うので、ポリシーで出さない
$edge = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge'
New-Item -Path $edge -Force | Out-Null
Set-ItemProperty -LiteralPath $edge -Name HideFirstRunExperience -Value 1 -Type DWord

# ウィンドウの中のページを読むポート (lib/windows-web.mjs の DEBUG_PORT と揃える)。
# New-Item -Force はあるキーを中のキーごと作り直すので、上の Edge のキーより後に書く
$webview = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
New-Item -Path $webview -Force | Out-Null
Set-ItemProperty -LiteralPath $webview -Name 'weblav.exe' -Value '--remote-debugging-port=18390' -Type String

# ポートを塞ぐ確認 (lib/common.mjs の occupyPort) は、写した node.exe で待ち受ける。初めて待ち受けると許可を尋ねる窓が出て前を覆うので、
# 先に受信の規則を入れておく
$node = Join-Path $env:VM_CHECKS_FILES 'node\node.exe'
New-NetFirewallRule -DisplayName 'vm-checks node' -Direction Inbound -Program $node -Action Allow -Profile Any | Out-Null

# WACK (msix/wack.test.mjs) を流すときだけ、msix-vm-run.mjs が Windows SDK のインストーラーを写している。
# WACK だけを入れ (40秒ほど)、ログインしたユーザーが UAC の確かめの窓なしで始められる、昇格したタスクを登録する。
# ADR: きれいな状態のチェックポイントには入れない。ほかの確認も使う状態に、ふつうの PC に無いものを足すことになるため
$sdk = Join-Path $env:VM_CHECKS_FILES 'winsdksetup.exe'
if (Test-Path -LiteralPath $sdk) {
    $log = Join-Path $env:VM_CHECKS_OUT 'winsdksetup\setup.log'
    New-Item -ItemType Directory -Force -Path (Split-Path $log) | Out-Null
    $setup = Start-Process -FilePath $sdk -ArgumentList '/features OptionId.WindowsSoftwareLogoToolkit /quiet /norestart /ceip off /log', "`"$log`"" -Wait -PassThru
    if ($setup.ExitCode -ne 0) { throw "WACK を入れられません (winsdksetup の終了コード $($setup.ExitCode))" }
    $appcert = Get-Item -LiteralPath (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\App Certification Kit\appcert.exe')
    "WACK: $($appcert.VersionInfo.FileVersion)"
    $msix = @(Get-ChildItem -LiteralPath (Join-Path $env:VM_CHECKS_FILES 'dist') -Filter *.msix)
    if ($msix.Count -ne 1) { throw "WACK にかける MSIX が1つに決まりません: $($msix.Count)" }
    $wack = Join-Path $env:VM_CHECKS_FILES 'e2e\msix-vm\wack.ps1'
    # 名前は lib/msix-places.mjs の WACK_TASK・WACK_REPORT・WACK_EXIT_FILE と揃える
    $arguments = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$wack`" -Msix `"$($msix[0].FullName)`" -Report `"$env:VM_CHECKS_OUT\wack-report.xml`" -Log `"$env:VM_CHECKS_OUT\wack-output.txt`" -ExitFile `"$env:VM_CHECKS_OUT\wack-exit.txt`""
    $action = New-ScheduledTaskAction -Execute (Join-Path $PSHOME 'pwsh.exe') -Argument $arguments
    $principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Highest
    # ホストがノート PC だと、VM もバッテリーで動いていることがある。固まったら、テストの再試行が始め直せるよう、テストの待ちより先に止める
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes 8) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName 'weblav-wack' -Action $action -Principal $principal -Settings $settings | Out-Null
}
exit 0

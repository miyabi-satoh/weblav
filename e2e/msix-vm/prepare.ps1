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
# ポリシーで出さない (効くのはエクスプローラーが起動し直してから。msix-vm/guest.ps1 が起動し直す)
$feeds = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\Windows Feeds'
New-Item -Path $feeds -Force | Out-Null
Set-ItemProperty -LiteralPath $feeds -Name EnableFeeds -Value 0 -Type DWord
exit 0

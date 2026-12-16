#Requires -Version 7
# VM の中で、vm-checks の流し手 (vm.ps1 run -Interactive) が、ログインしたユーザーの画面で実行する (e2e/msix-vm-run.mjs が渡す)。
# 流し手が写したファイル (VM_CHECKS_FILES。e2e・target をリポジトリと同じ並びで置き、node に node.exe がある) で、
# MSIX 版の確認を作り直さずに流し、落ちたテストの材料 (e2e/failures/windows) を VM_CHECKS_OUT へ写す (流し手が手元へ持ち帰る)。
param([Parameter(ValueFromRemainingArguments)][string[]]$Tests)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$files = $env:VM_CHECKS_FILES
$env:PATH = "$(Join-Path $files 'node');$env:PATH"

# Windows 10 は、トレイのアイコンを「非表示のアイコン」の中に入れると UI Automation でも位置でも押せない
# (lib/windows-tray.mjs の ICON_RECT_TYPE)。「常にすべてのアイコンを通知領域に表示する」にする。
# エクスプローラーを起動し直して、これと msix-vm/prepare.ps1 が止めたタスクバーの天気を効かせる (チェックポイントは毎回戻るので、毎回する)
$explorer = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer'
Set-ItemProperty -LiteralPath $explorer -Name EnableAutoTray -Value 0 -Type DWord
$old = @(Get-Process -Name explorer -ErrorAction SilentlyContinue)
$old | Stop-Process -Force
# 前のエクスプローラーが終わってから、新しいものを待つ (終わる途中のタスクバーを、できたものと見ないため)
$old | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
$deadline = (Get-Date).AddSeconds(60)
while (-not (Get-Process -Name explorer -ErrorAction SilentlyContinue)) {
    if ((Get-Date) -ge $deadline) { throw 'エクスプローラーが起動し直しません' }
    Start-Sleep -Seconds 1
}
# タスクバーの通知領域 (Shell_TrayWnd の中の TrayNotifyWnd) ができるまで待つ
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class VmGuestTaskbar {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string cls, string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string name);
    public static bool Ready() { IntPtr tray = FindWindowW("Shell_TrayWnd", null); return tray != IntPtr.Zero && FindWindowExW(tray, IntPtr.Zero, "TrayNotifyWnd", null) != IntPtr.Zero; }
}
'@
$deadline = (Get-Date).AddSeconds(60)
while (-not [VmGuestTaskbar]::Ready()) {
    if ((Get-Date) -ge $deadline) { throw 'タスクバーの通知領域ができません' }
    Start-Sleep -Seconds 1
}
# 通知領域に、常駐のアイコンが並び終えるまで少し待つ
Start-Sleep -Seconds 3

$code = 1
try {
    Push-Location (Join-Path $files 'e2e')
    & node msix-run.mjs --no-build @Tests
    $code = $LASTEXITCODE
} finally {
    Pop-Location
    $failures = Join-Path $files 'e2e/failures/windows'
    if (Test-Path -LiteralPath $failures) { Copy-Item -LiteralPath $failures -Destination (Join-Path $env:VM_CHECKS_OUT 'failures') -Recurse -Force }
}
exit $code

#Requires -Version 7
# VM の中で、vm-checks の流し手 (vm.ps1 run -Interactive) が、ログインしたユーザーの画面で実行する (`just store-check-vm`)。
# Smart App Control (SAC) がオンの Windows に、Microsoft Store の版を winget で入れて起動し、SAC に止められずに待ち受けることを見る。
# Store の署名は Store から入れたときにしか付かないので、手元で作った MSIX では見られない (→ e2e/README.md「Store の版の確認」)。
# 結果は VM_CHECKS_OUT の store-check.json に書く。
# 写した winget-cli のリリースのタグ (store-vm-run.mjs が -GuestArgs で渡す)
param([Parameter(Mandatory)][string]$WingetTag)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

# docs/distribution.md「MSIX (Windows)」の Store の製品 ID と Package Family Name
$productId = '9N56ZV7G3N8S'
$familyName = 'amiiby.WebLAV_tv82n7df3ay6j'
$port = 8370
# SAC (App Control) が止めた・止めるはずだったときの CodeIntegrity のイベント
$blockIds = 3033, 3034, 3076, 3077, 3089, 3118

$result = [ordered]@{}
function Save-Result { $result | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $env:VM_CHECKS_OUT 'store-check.json') -Encoding utf8 }
function Fail([string]$message) { $result.error = $message; Save-Result; [Console]::Error.WriteLine($message); exit 1 }

$started = Get-Date
$result.smartAppControl = [string](Get-MpComputerStatus).SmartAppControlState
Write-Host "Smart App Control: $($result.smartAppControl)"
if ($result.smartAppControl -ne 'On') { Fail "Smart App Control がオンではありません: $($result.smartAppControl) (オンにした状態のチェックポイントを、just store-check-vm の 2 つ目の引数で選んだか確かめる)" }

# 写した winget-cli のリリースで App Installer を新しくする (store-vm-run.mjs の wingetFiles)。
# 同じか新しい版がもう入っていれば入れない (古い版を入れようとすると Add-AppxPackage が断る)
function Get-WingetVersion {
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) { return $null }
    $text = [string](& winget --version)
    if ($LASTEXITCODE -ne 0) { return $null }
    return $text
}
function ConvertTo-WingetVersion([string]$text) {
    if (-not $text) { return $null }
    try { return [version]($text.Trim().TrimStart('v') -replace '-.*$', '') } catch { return $null }
}
$want = ConvertTo-WingetVersion $WingetTag
if (-not $want) { Fail "winget-cli のリリースのタグを読めません: $WingetTag" }
$oldWinget = Get-WingetVersion
$oldVersion = ConvertTo-WingetVersion $oldWinget
$skip = $oldVersion -and $oldVersion -ge $want
if (-not $skip) { try {
    $deps = Join-Path $env:TEMP 'winget-deps'
    Expand-Archive -LiteralPath (Join-Path $env:VM_CHECKS_FILES 'DesktopAppInstaller_Dependencies.zip') -DestinationPath $deps -Force
    $arch = if ([Environment]::Is64BitOperatingSystem) { 'x64' } else { 'x86' }
    Add-AppxPackage -Path (Join-Path $env:VM_CHECKS_FILES 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe.msixbundle') -DependencyPath @(Get-ChildItem -LiteralPath (Join-Path $deps $arch) -Filter *.appx | ForEach-Object FullName) -ForceApplicationShutdown
} catch {
    Fail "winget を新しくできません: $($_.Exception.Message)"
} }
$result.winget = Get-WingetVersion
$before = if ($oldWinget) { $oldWinget } else { '(無し)' }
Write-Host ($skip ? "winget: $before (新しいので入れない)" : "winget: $before → $($result.winget)")
$nowVersion = ConvertTo-WingetVersion $result.winget
if (-not $nowVersion -or $nowVersion -lt $want) { Fail "winget が $WingetTag になっていません: $($result.winget)" }

Write-Host "Store から入れます ($productId)"
& winget install --id $productId --source msstore --exact --accept-package-agreements --accept-source-agreements --disable-interactivity
$result.wingetExitCode = $LASTEXITCODE
if ($LASTEXITCODE -ne 0) { Fail "winget で入れられません: $LASTEXITCODE" }

$package = Get-AppxPackage | Where-Object PackageFamilyName -eq $familyName | Select-Object -First 1
if (-not $package -or -not $package.InstallLocation) { Fail "入ったパッケージがありません: $familyName" }
$result.version = [string]$package.Version
$result.signatureKind = [string]$package.SignatureKind
Write-Host "入った版: $($result.version) ($($result.signatureKind))"
if ($result.signatureKind -ne 'Store') { Fail "Store の署名ではありません: $($result.signatureKind)" }

Start-Process "shell:AppsFolder\$familyName!WebLAV"
$deadline = (Get-Date).AddMinutes(2)
do {
    Start-Sleep -Seconds 2
    try { $status = (Invoke-WebRequest -Uri "http://127.0.0.1:$port/" -UseBasicParsing -TimeoutSec 5).StatusCode } catch { $status = $null }
} while (-not $status -and (Get-Date) -lt $deadline)
$result.httpStatus = $status
$result.processes = @(Get-Process -Name weblav -ErrorAction SilentlyContinue | ForEach-Object Path)
$installDir = $package.InstallLocation.TrimEnd('\') + '\'
$fromStore = @($result.processes | Where-Object { $_ -and $_.StartsWith($installDir, [StringComparison]::OrdinalIgnoreCase) })
Write-Host "待ち受け: $status、プロセス: $($result.processes -join ', ')"

try {
    $events = @(Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = $blockIds; StartTime = $started } -ErrorAction Stop)
} catch [Exception] {
    # 当たるイベントが無いときも、例外で返る
    if ($_.FullyQualifiedErrorId -notmatch 'NoMatchingEventsFound') { Fail "CodeIntegrity のログを読めません: $($_.Exception.Message)" }
    $events = @()
}
$result.codeIntegrityBlocks = @($events | ForEach-Object { [ordered]@{ id = $_.Id; time = $_.TimeCreated.ToString('o'); message = $_.Message } })
Write-Host "CodeIntegrity の止めた記録: $($events.Count) 件"

if (-not $status) { Fail "起動して $port で待ち受けません" }
if ($fromStore.Count -eq 0) { Fail "Store から入れた weblav.exe が動いていません ($($package.InstallLocation))" }
if ($events.Count -gt 0) { Fail "SAC が止めた記録があります ($($events.Count) 件)" }
Save-Result
exit 0

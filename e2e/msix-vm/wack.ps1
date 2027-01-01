#Requires -Version 7
# VM の中で、昇格したタスク (msix-vm/prepare.ps1 が登録する) として、WACK を入れて流す。始めるのは msix/wack.test.mjs。
# $Out に、報告 (wack-report.xml) と画面への出力 (wack-output.txt) を書き、終わったら終了コードを wack-exit.txt に書く
# (テストは wack-exit.txt ができるのを待つ。名前は lib/msix-places.mjs の WACK_REPORT・WACK_EXIT_FILE と揃える)
param([Parameter(Mandatory)][string]$SdkSetup, [Parameter(Mandatory)][string]$Msix, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$log = Join-Path $Out 'wack-output.txt'
$exitFile = Join-Path $Out 'wack-exit.txt'
$code = 1
try {
    # 前の回が固まって打ち切られていると、残っていることがある
    Get-Process -Name appcert, winsdksetup -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    $appcert = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\App Certification Kit\appcert.exe'
    $setupLogs = Join-Path $Out 'winsdksetup'
    # 入れている途中で打ち切られた WACK を使わないよう、appcert.exe でなく、入れ終えた印を見る
    $installed = Join-Path $setupLogs 'installed.txt'
    if (-not (Test-Path -LiteralPath $installed)) {
        # ADR: きれいな状態のチェックポイントには入れず、毎回 WACK だけを入れる (40秒ほど)。ほかの確認も使う状態に、
        # ふつうの PC に無いものを足さないため
        New-Item -ItemType Directory -Force -Path $setupLogs | Out-Null
        'WACK を入れます' | Out-File -LiteralPath $log -Encoding utf8 -Append
        $setup = Start-Process -FilePath $SdkSetup -ArgumentList '/features OptionId.WindowsSoftwareLogoToolkit /quiet /norestart /ceip off /log', "`"$setupLogs\setup-$(Get-Date -Format HHmmss).log`"" -Wait -PassThru
        # 3010 は、入ったが再起動が要る
        if ($setup.ExitCode -notin 0, 3010 -or -not (Test-Path -LiteralPath $appcert)) { throw "WACK を入れられません (winsdksetup の終了コード $($setup.ExitCode))" }
        Set-Content -LiteralPath $installed -Value $setup.ExitCode
    }
    "WACK $((Get-Item -LiteralPath $appcert).VersionInfo.FileVersion)" | Out-File -LiteralPath $log -Encoding utf8 -Append
    & $appcert reset | Out-File -LiteralPath $log -Encoding utf8 -Append
    # appcert は相対パスを受け付けないので、どちらも絶対パスで渡す
    & $appcert test -appxpackagepath $Msix -reportoutputpath (Join-Path $Out 'wack-report.xml') | Out-File -LiteralPath $log -Encoding utf8 -Append
    $code = $LASTEXITCODE
} catch {
    "$_" | Out-File -LiteralPath $log -Encoding utf8 -Append
} finally {
    # 書きかけをテストが読まないよう、別の名前で書いてから名前を変える
    Set-Content -LiteralPath "$exitFile.tmp" -Value $code
    Move-Item -Force -LiteralPath "$exitFile.tmp" -Destination $exitFile
}

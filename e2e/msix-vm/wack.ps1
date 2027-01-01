#Requires -Version 7
# VM の中で、昇格したタスク (msix-vm/prepare.ps1 が登録する) として WACK を流す。始めるのは msix/wack.test.mjs。
# 報告を $Report に、画面への出力を $Log に、終わったら終了コードを $ExitFile に書く (テストは $ExitFile ができるのを待つ)
param([Parameter(Mandatory)][string]$Msix, [Parameter(Mandatory)][string]$Report, [Parameter(Mandatory)][string]$Log, [Parameter(Mandatory)][string]$ExitFile)
$ErrorActionPreference = 'Stop'
$code = 1
try {
    $appcert = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\App Certification Kit\appcert.exe'
    & $appcert reset | Out-File -LiteralPath $Log -Encoding utf8
    # appcert は相対パスを受け付けないので、どちらも絶対パスで受け取る
    & $appcert test -appxpackagepath $Msix -reportoutputpath $Report | Out-File -LiteralPath $Log -Encoding utf8 -Append
    $code = $LASTEXITCODE
} catch {
    "$_" | Out-File -LiteralPath $Log -Encoding utf8 -Append
} finally {
    # 書きかけをテストが読まないよう、別の名前で書いてから名前を変える
    Set-Content -LiteralPath "$ExitFile.tmp" -Value $code
    Move-Item -Force -LiteralPath "$ExitFile.tmp" -Destination $ExitFile
}

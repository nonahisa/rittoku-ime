# Rittoku IME：配る一式を作る（中身を集める → Inno Setup で組む → 更新の札 update.json と Release ノートの末尾の行を書く）。
# 動かす所はどこでもよい（作者の置き場には書かない）。出来たものは -Out に置く。配る置き場（GitHub Release）へ上げるのは作者が決めてから。
# Inno Setup 6（ISCC.exe）が無ければ、中身と札の下書きまでで止める。
param(
  # 版の正はリポジトリの直下の version.json。渡すなら同じ値だけ
  [string]$Version = "",
  [string]$Out = "",
  # 部品の出どころ（組んだ所）。フロントエンドは fork の rittoku 系の枝（rittoku-031：元の 0.3.1 を取り込んだもの）
  [string]$Frontend = (Join-Path (Split-Path -Parent $PSScriptRoot) "frontend\target\release"),
  # エンジンは main の core（core-on-0.3.0 を main へ入れた。Nandina の口 --corrector はここから）
  # （リポジトリの中の道。フォルダーの名前を替えても合う）
  [string]$Engine = (Join-Path (Split-Path -Parent $PSScriptRoot) "engine\target\release"),
  # ONNX Runtime は 0.8.0-beta.2 から配らない（使うのは zenz だけで、配る版は zenz なし）
  [string]$Mixed = "",
  # 札の置き場（配る置き場が決まったら、その Release の URL の頭）
  [string]$ReleaseBase = "",
  # 札の要約（2〜3行）。1つの字に「|」で区切って渡してもよい（powershell -File では配列を渡せず、1つの字につながるため）
  [string[]]$Summary = @(),
  [string]$Iscc = ""
)
$ErrorActionPreference = "Stop"
function Say($s) { Write-Host $s }
$versionFile = Join-Path (Split-Path -Parent $PSScriptRoot) "version.json"
if (-not $Mixed) { Write-Host "-Mixed に元の setsuna-ime の crates/ime-core/data/mixed のフォルダーを渡してください"; exit 1 }
$fileVersion = (Get-Content -LiteralPath $versionFile -Raw -Encoding UTF8 | ConvertFrom-Json).version
if (-not $Version) { $Version = $fileVersion }
elseif ($Version -ne $fileVersion) { Say "版が version.json（$fileVersion）と違います：$Version。先に version.json を直してください"; exit 1 }
if (-not $Out) { $Out = Join-Path (Split-Path -Parent $PSScriptRoot) "out\$Version" }
if (-not $ReleaseBase) { $ReleaseBase = "https://github.com/OWNER/REPO/releases/download/v$Version" }
# ベータ版は 0.8.0-beta.1 の形。Windows のファイルの版は数字しか書けないので、ベータの番号を4つ目に（0.8.0.1）。ベータでない版は 4つ目を 0 に
if ($Version -notmatch '^(\d+)\.(\d+)\.(\d+)(?:-beta\.(\d+))?$') { Say "版は 0.4.0 か 0.8.0-beta.1 の形で書いてください：$Version"; exit 1 }
$fileVer = "$($Matches[1]).$($Matches[2]).$($Matches[3]).$(if ($Matches[4]) { $Matches[4] } else { 0 })"

$payload = Join-Path $Out "中身"
if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Recurse -Force }
New-Item -ItemType Directory -Force (Join-Path $payload "models\mixed") | Out-Null
$from = @{
  "rittoku_ime_tsf.dll" = Join-Path $Frontend "rittoku_ime_tsf.dll"
  # シム（0.6.0 から。元の setsuna-ime 0.3.0 の crates/tsf-shim。名前だけ Rittoku IME にそろえる）と、シムを通して本体を確かめる道具
  "rittoku_ime_tsf_shim.dll" = Join-Path $Frontend "setsuna_tsf_shim.dll"
  # 確かめの道具は元の名前のまま（シムがこの名前の exe の中でだけ、確かめる本体を読む。共通.ps1 の CheckName）
  "setsuna-tsf-check.exe" = Join-Path $Frontend "setsuna-tsf-check.exe"
  "rittoku-ime-settings.exe" = Join-Path $Frontend "rittoku-ime-settings.exe"
  "rittoku-ime-core.exe" = Join-Path $Engine "rittoku-ime-core.exe"
  "rittoku-ime-sakiyomi.exe" = Join-Path $Engine "rittoku-ime-sakiyomi.exe"
}
foreach ($k in $from.Keys) {
  if (-not (Test-Path -LiteralPath $from[$k])) { Say "部品がありません：$($from[$k])"; exit 1 }
  Copy-Item -LiteralPath $from[$k] (Join-Path $payload $k)
}
foreach ($f in "共通.ps1", "入れ替え.ps1", "前の版へ戻す.ps1", "外す.ps1", "部品を取る.ps1", "入力の一覧.ps1", "部品の一覧.json") {
  Copy-Item -LiteralPath (Join-Path $PSScriptRoot $f) (Join-Path $payload $f)
}
Get-ChildItem -LiteralPath $Mixed -File | Where-Object { $_.Extension -in ".tsv", ".txt" -and $_.Name -notin "README.md", "出どころ.txt" } | ForEach-Object { Copy-Item -LiteralPath $_.FullName (Join-Path $payload "models\mixed\$($_.Name)") }
$data = Join-Path $payload "data"
New-Item -ItemType Directory -Force $data | Out-Null
$repoBench = Join-Path (Split-Path -Parent $PSScriptRoot) "data"
Copy-Item -LiteralPath (Join-Path $repoBench "ジャンル用語") (Join-Path $data "ジャンル用語") -Recurse
Copy-Item -LiteralPath (Join-Path $repoBench "方言") (Join-Path $data "方言") -Recurse
Copy-Item -LiteralPath (Join-Path $repoBench "同音語の組.tsv") (Join-Path $data "同音語の組.tsv")
if (Test-Path -LiteralPath (Join-Path $repoBench "カタカナ英語.json")) { Copy-Item -LiteralPath (Join-Path $repoBench "カタカナ英語.json") (Join-Path $data "カタカナ英語.json") }
# 許諾：Rittoku IME の LICENSE と、使っているものの許諾の一覧（設定のアプリの「この IME について」から開く）
foreach ($f in "LICENSE", "THIRD_PARTY_NOTICES.md") { Copy-Item -LiteralPath (Join-Path (Split-Path -Parent $versionFile) $f) (Join-Path $payload $f) }
Say "中身を集めました：$payload"

if (-not $Iscc) {
  $Iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}
$setupName = "Rittoku-IME-Setup-$Version.exe"
$setup = Join-Path $Out $setupName
if ($Iscc) {
  & $Iscc "/DRVer=$Version" "/DRFileVer=$fileVer" "/DPayload=$payload" "/O$Out" (Join-Path $PSScriptRoot "rittoku-ime.iss") | Out-Host
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $setup)) { Say "インストーラーを組めませんでした（ISCC $LASTEXITCODE）"; exit 1 }
} else {
  Say "Inno Setup 6（ISCC.exe）が見つからないので、インストーラーは組みません。札は中身だけで下書きします"
}

$assets = @()
if (Test-Path -LiteralPath $setup) {
  $assets += [ordered]@{ platform = "windows-x64"; name = $setupName; url = "$ReleaseBase/$setupName"; sha256 = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLower(); bytes = (Get-Item -LiteralPath $setup).Length }
}
$Summary = @($Summary | ForEach-Object { $_ -split '\|' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$card = [ordered]@{ product = "rittoku-ime"; version = $Version; date = (Get-Date -Format "yyyy-MM-dd"); summary = $Summary; assets = $assets; minimumFrom = $null }
$cardPath = Join-Path $Out "update.json"
$json = $card | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText($cardPath, $json, (New-Object Text.UTF8Encoding $false))
# 札の形の検査（統合の 。Discord のボットの validateManifest と同じ決まり）。書いたファイルを読み直して見る。
# ボットが 0.9.0-beta.5 の札を「形が決まりと違う」と言ったのは、札ではなく、ボットがベータの版の形を知らなかったため（ボットの側で直した）
$raw = [IO.File]::ReadAllText($cardPath, [Text.Encoding]::UTF8)
$c = $raw | ConvertFrom-Json
$verRe = '^\d+(?:\.\d+){1,3}(?:-[0-9A-Za-z]+(?:\.[0-9A-Za-z]+)*)?$'
$bad = @()
if ([IO.File]::ReadAllBytes($cardPath)[0] -ne 0x7B) { $bad += "頭が { でない（BOM など）" }
if ($c.product -ne "rittoku-ime") { $bad += "product" }
if (-not ($c.version -is [string] -and $c.version -match $verRe)) { $bad += "version" }
if (-not ($c.date -is [string] -and $c.date -match '^\d{4}-\d{2}-\d{2}$')) { $bad += "date" }
if ($raw -notmatch '"summary":\s*\[') { $bad += "summary が配列でない" }
if (@($c.summary | Where-Object { -not ($_ -is [string]) -or -not $_.Trim() }).Count) { $bad += "summary に空の行" }
if ($raw -notmatch '"assets":\s*\[') { $bad += "assets が配列でない" }
foreach ($a in @($c.assets)) {
  if (-not ($a.platform -and $a.name -and $a.url -and ($a.sha256 -match '^[0-9a-f]{64}$') -and ($a.bytes -is [int] -or $a.bytes -is [long]))) { $bad += "assets の項目：$($a.name)" }
}
if ($raw -notmatch '"minimumFrom":\s*(null|"[^"]+")') { $bad += "minimumFrom" }
if ($bad.Count) { Say "更新の札の形が決まりと違います：$($bad -join '・')"; exit 1 }
$cardSha =(Get-FileHash -LiteralPath $cardPath -Algorithm SHA256).Hash.ToLower()
$note = Join-Path $Out "Releaseノートの末尾.txt"
[IO.File]::WriteAllText($note, "SHA-256：$cardSha`n", (New-Object Text.UTF8Encoding $false))
Say "更新の札：$cardPath"
# 末尾の行は更新の札（update.json）の SHA-256（統合の 更新の仕組み_共通.md の決まり。インストーラーの SHA-256 は札の中）
Say "Release ノートの末尾に書く行（update.json の SHA-256）：SHA-256：$cardSha"
exit 0

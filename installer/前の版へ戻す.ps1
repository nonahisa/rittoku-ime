# Rittoku IME：1つ前の版へ戻す（入れ替え.ps1 が <Root>\前の版 に残した部品を、同じやり方で置き直す）。管理者は要らない。
# 学習・作品の辞書には触れない。設定は、前の版に 設定のモデル.json があるときだけ、モデルの道（config.toml の model_manifest・analyzer_manifest）をそれへ戻す。戻したあとの「前の版」は、戻す前の版（もう一度動かすと元へ戻る）。
# 0.7.0 から：部品の置き場は -Root（%ProgramFiles%\rittoku-ime。書き込みに管理者が要るので、スタートメニューの「前の版へ戻す」は管理者として開く）。
# 戻した版が前の置き場（%LOCALAPPDATA%）の版でも、部品は -Root に置き直す（登録はシムのまま。シムが core.txt の本体＝戻した版を読む）。
# 設定は前の版のときの道（エンジン・モデル・辞書）へ戻すので、前の置き場の部品とモデルが残っていればそれを使う。
# 終わりの値：0 済み／1 前の版が無い／3 アプリの写しの中で動いている
param(
  [string]$Root = (Join-Path $env:ProgramFiles "rittoku-ime"),
  [string]$UserRoot = (Join-Path $env:LOCALAPPDATA "rittoku-ime"),
  [string]$Roaming = $env:APPDATA,
  [switch]$Trial,
  [switch]$NoStop
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "共通.ps1")
if ($Trial) { Assert-TrialPlaces -Root $Root -Roaming $Roaming; Assert-TrialPlaces -Root $UserRoot -Roaming $Roaming } else { Assert-RealShell }

$prev = Join-Path $Root "前の版"
$parts = @(Get-InstalledParts -Root $prev)
if (-not (Test-Path -LiteralPath $prev) -or -not $parts) { Say "前のバージョンがありません：$prev"; exit 1 }
$to = Get-InstalledVersion -Root $prev
$now = Get-InstalledVersion -Root $Root

# 戻す前のいまの部品を、入れ替えの途中の置き場へ写しておき、戻したあとの「前の版」にする
$swap = Join-Path $Root "入れる途中\戻す前-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
New-Item -ItemType Directory -Force $swap | Out-Null
foreach ($p in Get-InstalledParts -Root $Root) { if (Test-Path -LiteralPath (Join-Path $Root $p)) { Copy-Item -LiteralPath (Join-Path $Root $p) (Join-Path $swap $p) } }
if (Test-Path -LiteralPath (Join-Path $Root "core.txt")) { Copy-Item -LiteralPath (Join-Path $Root "core.txt") (Join-Path $swap "core.txt") }
# 前の版のモデルの道（入れ替え.ps1 が残したもの）。あれば、いまの道を戻したあとの「前の版」に残してから戻す
$prevCfgFile = Join-Path $prev "設定のモデル.json"
$prevCfg = $null
if (Test-Path -LiteralPath $prevCfgFile) {
  $j = Get-Content -LiteralPath $prevCfgFile -Raw -Encoding UTF8 | ConvertFrom-Json
  $prevCfg = [ordered]@{}
  foreach ($n in $j.PSObject.Properties) {
    $v = [ordered]@{}
    # 前の版のときに書いた鍵だけ（0.6 までの控えには部品の道が無い。無い鍵は替えない）
    foreach ($k in $script:PathKeys) { if ($n.Value.PSObject.Properties.Name -contains $k) { $v[$k] = $n.Value.$k } }
    $prevCfg[$n.Name] = $v
  }
  $now2 = Read-ModelConfig -Roaming $Roaming
  [IO.File]::WriteAllText((Join-Path $swap "設定のモデル.json"), ($now2 | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
}

if (-not $Trial -and -not $NoStop) {
  Get-Process rittoku-ime-core -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Root*" -or $_.Path -like "$UserRoot*" } | ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch {} }
}
Say "前のバージョンに戻します（$now → $to）"
# 台本（.ps1）は戻さず、いまの版のものを残す。前の版の台本は新しい作り（シムの core.txt など）を知らないので、
# それで「もう一度戻す」と、版は戻っても core.txt が古い本体を指したままになった（通しの試しで見つけた）
$changed = Install-Parts -From $prev -Root $Root -Parts @($parts | Where-Object { $_ -notlike "*.ps1" })
Set-Content -LiteralPath (Join-Path $Root "版.txt") -Value $to -Encoding UTF8
Set-Content -LiteralPath (Join-Path $UserRoot "版.txt") -Value $to -Encoding UTF8
Set-Content -LiteralPath (Join-Path $Root "部品.txt") -Value $parts -Encoding UTF8
# 入れる前の設定（丸ごと）があれば置き直す。いまの設定は、戻したあとの「前の版」に残す（もう一度戻すと元へ戻る）
if (Test-Path -LiteralPath (Join-Path $prev "設定の控え\一覧.json")) {
  $null = Save-ConfigCopies -Roaming $Roaming -To $swap
  $nr = Restore-ConfigCopies -Roaming $Roaming -From $prev
  if ($nr -gt 0) { Say "設定（$nr 個）を、$now を入れる前のものへ戻しました（$now を入れたあとに変えた設定は、$to では元のままです）" }
}
if ($prevCfg) {
  Write-ModelConfig -Roaming $Roaming -Values $prevCfg; Say "設定のモデルの場所を前のバージョンのものへ戻しました"
  # 管理者のアプリが読む一覧も、戻した道へ（最初の設定の値）
  $first = @($prevCfg.Values)[0]
  if ($first -and $first["engine_exe"]) { Write-InstalledToml -Root $Root -Cfg $first }
}
# シムがあれば、core.txt を戻した本体へ向ける（開いているアプリも、次にフォーカスが移ったときに戻る。確かめはしない：前に動いていた本体）
if (Test-Path -LiteralPath (Join-Path $Root $script:ShimName)) { $c = Update-Core -Root $Root -NoCheck; Say "本体：$c" }

Remove-Item -LiteralPath $prev -Recurse -Force
Rename-Item -LiteralPath $swap -NewName "前の版-移す"
Move-Item -LiteralPath (Join-Path $Root "入れる途中\前の版-移す") $prev
Set-Content -LiteralPath (Join-Path $prev "版.txt") -Value $now -Encoding UTF8
Set-Content -LiteralPath (Join-Path $prev "部品.txt") -Value (Get-Parts -From $prev | Where-Object { $_ -ne "版.txt" }) -Encoding UTF8
Say "戻しました（替えた部品：$($changed.Count) 個）。開き直したアプリから $to になります"
exit 0

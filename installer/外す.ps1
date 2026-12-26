# Rittoku IME：外す（「アプリと機能」から外したときに、インストーラーの外し役が動かす）。
# 外すのは部品・前の版・取ってきたモデルと辞書（取り直せるもの）。作者の学習・設定・作品の辞書・控えは残す
# （<Root>\控え と、エンジンの置き場の作者のもの、%APPDATA% の設定）。
# IME の登録を外すのは、インストーラーが管理者の確認を出して regsvr32 /u で行う（この台本はレジストリに触れない）。
# 終わりの値：0 済み／3 アプリの写しの中で動いている
param(
  [string]$Root = (Join-Path $env:ProgramFiles "rittoku-ime"),
  [string]$UserRoot = (Join-Path $env:LOCALAPPDATA "rittoku-ime"),
  [string]$Roaming = $env:APPDATA,
  [switch]$Trial
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "共通.ps1")
if ($Trial) { Assert-TrialPlaces -Root $Root -Roaming $Roaming; Assert-TrialPlaces -Root $UserRoot -Roaming $Roaming } else { Assert-RealShell }

if (-not $Trial) {
  Get-Process rittoku-ime-core, rittoku-ime-sakiyomi, rittoku-ime-settings -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Root*" } | ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch {} }
}
# 外す前にもう一度、作者のデータの控え
$bak = Save-UserData -Root $UserRoot -Roaming $Roaming -Name "$(Get-Date -Format 'yyyyMMdd-HHmmss')-外す前-$(Get-InstalledVersion -Root $Root)"
Say "作者のデータの控え：$bak"

$left = @()
# 部品.txt と 取った物.txt の行は、置き場の下の素直な名前だけを消す（壊れた行で置き場の外を消さない）
function Test-UnderRoot([string]$Rel) { $Rel -and -not [IO.Path]::IsPathRooted($Rel) -and $Rel -notmatch '(^|[\\/])\.\.([\\/]|$)' -and $Rel -notmatch ':' }
foreach ($p in Get-InstalledParts -Root $Root | Where-Object { Test-UnderRoot $_ }) {
  $f = Join-Path $Root $p
  if (-not (Test-Path -LiteralPath $f)) { continue }
  # 読み込まれている DLL は消せないので、名前を変えておく（次に Windows を起こし直したあと、消してよい）
  try { Remove-Item -LiteralPath $f -Force -ErrorAction Stop }
  catch { Rename-Item -LiteralPath $f -NewName ([IO.Path]::GetFileNameWithoutExtension($p) + ".old-外した" + [IO.Path]::GetExtension($p)); $left += $p }
}
# シムが読む、中身の名前の本体と core.txt（0.6.0 から）
# 0.8.0-beta.1 までが置いた ONNX Runtime（beta.2 からは配らない。上げたときに使用中で名前を変えて残したものも）
Get-ChildItem -LiteralPath $Root -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -match $script:CorePattern -or $_.Name -eq "core.txt" -or $_.Name -in @("onnxruntime.dll", "onnxruntime.old-使わない.dll") } | ForEach-Object {
  try { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction Stop } catch { $left += $_.Name }
}
foreach ($d in "前の版", "前の版.写しかけ", "入れる途中", "更新", "data", "data.写しかけ") {
  $f = Join-Path $Root $d
  if (Test-Path -LiteralPath $f) { Remove-Item -LiteralPath $f -Recurse -Force }
}
# モデルと辞書は「部品を取る.ps1」が取ったもの（models\取った物.txt に並ぶもの）だけを消す。
# 作者が自分で置いたモデル（作品で学習した zenz など）は残す
$got = Join-Path $Root "models\取った物.txt"
if (Test-Path -LiteralPath $got) {
  foreach ($rel in Get-Content -LiteralPath $got -Encoding UTF8 | Where-Object { $_.Trim() -and (Test-UnderRoot $_.Trim()) }) {
    Remove-Item -LiteralPath (Join-Path $Root "models\$rel") -Force -ErrorAction SilentlyContinue
  }
  Remove-Item -LiteralPath $got -Force
  Get-ChildItem -LiteralPath (Join-Path $Root "models") -Directory -Recurse | Sort-Object { $_.FullName.Length } -Descending |
    Where-Object { -not (Get-ChildItem -LiteralPath $_.FullName -Force) } | ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force }
}
foreach ($f in "版.txt", "部品.txt", "installed.toml", "rittoku-ime.ico") { Remove-Item -LiteralPath (Join-Path $Root $f) -Force -ErrorAction SilentlyContinue }
Remove-Item -LiteralPath (Join-Path $UserRoot "版.txt") -Force -ErrorAction SilentlyContinue
Say "外しました。学習・設定・控えは残しています（$UserRoot\控え、$Roaming\rittoku-ime）"
if ($left) { Say "使われていて消せなかった部品：$($left -join '・')（Windows を起こし直したあとに消せます）" }
exit 0

# Rittoku IME：入力の一覧に Rittoku IME を足す（-Remove で外す）。-Default を付けたときだけ、既定の入力にもする。
# 既定にするかは、初めて入れるときにインストーラーが訊く。
# 訳：登録（regsvr32）は IME を Windows に知らせるだけで、作者の入力の一覧には入らない。そのため、再起動のあとどの窓も既定の
# Microsoft IME で始まっていた（「4. 改善案」【共通】）。
# 足し方：Windows の InstallLayoutOrTip（input.dll。利用者ごとの設定 HKCU なので管理者は要らない）に "0411:{CLSID}{プロファイル}" を渡す。
#   外すとき ILOT_UNINSTALL。
# 既定：Windows の「既定の入力方式の上書き」（Set-WinDefaultInputMethodOverride）に書く。前は InstallLayoutOrTip の ILOT_DEFPROFILE だけで、
#   一覧の2番目に入るだけだった。サインインのあとは一覧の先頭（Microsoft IME）で始まり、既定にはなっていなかった（作者の PC で確かめた）。
#   前の上書きは <Root>\控え\既定の入力_前.txt に残し、外すとき、いまの上書きが Rittoku IME のままなら、それへ戻す（無ければ空にする）
# 前の一覧と既定は <Root>\控え\入力の一覧_<時刻>.txt に書いてから替える（戻すときに見る）。
# 終わりの値：0 済み（もう入っていたときも）／1 替えられなかった／2 一覧には足したが、既定にできなかった（外すときは、一覧からは外したが、既定が残った）／3 アプリの写しの中で動いている
param(
  [string]$Root = (Join-Path $env:LOCALAPPDATA "rittoku-ime"),
  [switch]$Remove,
  [switch]$Default,
  # 試しの置き場では一覧に触れない（作者の入力の設定は PC 全体の物）。何をするはずだったかだけを書く
  [switch]$Trial
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "共通.ps1")
if (-not $Trial) { Assert-RealShell }

$prof = "{ACEB29C0-964E-4FF1-8BDC-B507AAB78873}"
$tip = "0411:$($script:Clsid)$prof"
function Get-Tips { @(Get-WinUserLanguageList | ForEach-Object { $_.InputMethodTips }) }
function Get-Default { $o = Get-WinDefaultInputMethodOverride; if ($o) { [string]$o.InputMethodTip } else { "" } }

$has = (Get-Tips) -contains $tip
$isDefault = (Get-Default) -eq $tip
if ($Trial) {
  Say "試し：$(if ($Remove) { '外す' } elseif ($Default) { '足して既定にする' } else { '足す' })はず（いま 一覧に $has・既定 $isDefault）。一覧には触れない"
  exit 0
}
if (-not $Remove -and $has -and ($isDefault -or -not $Default)) { Say "入力の一覧：もう入っている（既定 $isDefault）"; exit 0 }
if ($Remove -and -not $has -and -not $isDefault) { Say "入力の一覧：入っていない"; exit 0 }

$bakDir = Join-Path $Root "控え"
New-Item -ItemType Directory -Force $bakDir | Out-Null
$bak = Join-Path $bakDir ("入力の一覧_" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".txt")
$lines = @("# $(if ($Remove) { '外す' } else { '足す' })前の入力の一覧（言語:入力の印）と既定") +
  @(Get-WinUserLanguageList | ForEach-Object { "$($_.LanguageTag)：" + ($_.InputMethodTips -join ' ') }) + @("既定：$(Get-Default)")
[IO.File]::WriteAllLines($bak, $lines, (New-Object System.Text.UTF8Encoding($true)))

Add-Type -Namespace RittokuSetup -Name Input -MemberDefinition '[DllImport("input.dll", CharSet = CharSet.Unicode)] public static extern bool InstallLayoutOrTip(string psz, uint dwFlags);' -ErrorAction SilentlyContinue
$ILOT_UNINSTALL = 0x1
$prevFile = Join-Path $bakDir "既定の入力_前.txt"
# 既定の上書きを書く（空なら消す）。書けたかは、あとで読み直して見る
function Set-Default([string]$To) {
  try { if ($To) { Set-WinDefaultInputMethodOverride -InputTip $To -ErrorAction Stop } else { Set-WinDefaultInputMethodOverride -ErrorAction Stop } }
  catch { Say "既定の入力を書けない：$($_.Exception.Message)" }
}
# 外すときは、既定から先に外す（一覧に無い IME を既定が指したまま残さない）
if ($Remove -and $isDefault) {
  $back = if (Test-Path -LiteralPath $prevFile) { "$(Get-Content -LiteralPath $prevFile -Raw -Encoding UTF8)".Trim() } else { "" }
  Set-Default $back
}
$ok = if ($Remove -or -not $has) { [RittokuSetup.Input]::InstallLayoutOrTip($tip, $(if ($Remove) { $ILOT_UNINSTALL } else { 0 })) } else { $true }
$has = (Get-Tips) -contains $tip
if (-not $Remove -and $Default -and $has -and -not $isDefault) {
  [IO.File]::WriteAllText($prevFile, (Get-Default), (New-Object System.Text.UTF8Encoding($true)))
  Set-Default $tip
}
$isDefault = (Get-Default) -eq $tip
Say "入力の一覧：InstallLayoutOrTip $ok・一覧に $has・既定 $isDefault（前の一覧の控え $bak）"
if ($Remove) { if ($has) { exit 1 } elseif ($isDefault) { exit 2 } else { exit 0 } }
if (-not $has) { exit 1 }
if ($Default -and -not $isDefault) { exit 2 }
exit 0

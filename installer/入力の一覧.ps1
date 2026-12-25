# Rittoku IME：作者の入力の一覧に Rittoku IME を足して既定にする（-Remove で外す）。
# 訳：登録（regsvr32）は IME を Windows に知らせるだけで、作者の入力の一覧には入らない。そのため、再起動のあとどの窓も既定の
# Microsoft IME で始まっていた（「4. 改善案」【共通】）。
# 足し方：Windows の InstallLayoutOrTip（input.dll。利用者ごとの設定 HKCU なので管理者は要らない）に "0411:{CLSID}{プロファイル}" を渡す。
#   足すとき ILOT_DEFPROFILE（既定にする）。外すとき ILOT_UNINSTALL。
# 前の一覧と既定は <Root>\控え\入力の一覧_<時刻>.txt に書いてから替える（戻すときに見る）。
# 終わりの値：0 済み（もう入っていたときも）／1 替えられなかった／3 アプリの写しの中で動いている
param(
  [string]$Root = (Join-Path $env:LOCALAPPDATA "rittoku-ime"),
  [switch]$Remove,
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
  Say "試し：$(if ($Remove) { '外す' } else { '足して既定にする' })はず（いま 一覧に $has・既定 $isDefault）。一覧には触れない"
  exit 0
}
if (-not $Remove -and $has -and $isDefault) { Say "入力の一覧：もう入っていて既定"; exit 0 }
if ($Remove -and -not $has -and -not $isDefault) { Say "入力の一覧：入っていない"; exit 0 }

$bakDir = Join-Path $Root "控え"
New-Item -ItemType Directory -Force $bakDir | Out-Null
$bak = Join-Path $bakDir ("入力の一覧_" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".txt")
$lines = @("# $(if ($Remove) { '外す' } else { '足す' })前の入力の一覧（言語:入力の印）と既定") +
  @(Get-WinUserLanguageList | ForEach-Object { "$($_.LanguageTag)：" + ($_.InputMethodTips -join ' ') }) + @("既定：$(Get-Default)")
[IO.File]::WriteAllLines($bak, $lines, (New-Object System.Text.UTF8Encoding($true)))

Add-Type -Namespace RittokuSetup -Name Input -MemberDefinition '[DllImport("input.dll", CharSet = CharSet.Unicode)] public static extern bool InstallLayoutOrTip(string psz, uint dwFlags);' -ErrorAction SilentlyContinue
$ILOT_UNINSTALL = 0x1; $ILOT_DEFPROFILE = 0x2
$ok = [RittokuSetup.Input]::InstallLayoutOrTip($tip, $(if ($Remove) { $ILOT_UNINSTALL } else { $ILOT_DEFPROFILE }))
$has = (Get-Tips) -contains $tip
$isDefault = (Get-Default) -eq $tip
Say "入力の一覧：InstallLayoutOrTip $ok・一覧に $has・既定 $isDefault（前の一覧の控え $bak）"
if ($Remove) { if ($has) { exit 1 } else { exit 0 } }
if ($has) { exit 0 } else { exit 1 }

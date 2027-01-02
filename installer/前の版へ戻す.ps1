# Rittoku IME：1つ前の版へ戻す（入れ替え.ps1 が <Root>\前の版 に残した部品を、同じやり方で置き直す）。管理者は要らない。
# 学習・作品の辞書には触れない。設定は、前の版に 設定のモデル.json があるときだけ、モデルの道（config.toml の model_manifest・analyzer_manifest）をそれへ戻す。戻したあとの「前の版」は、戻す前の版（もう一度動かすと元へ戻る）。
# 0.7.0 から：部品の置き場は -Root（%ProgramFiles%\rittoku-ime。書き込みに管理者が要るので、スタートメニューの「前の版へ戻す」は管理者として開く）。
# 戻した版が前の置き場（%LOCALAPPDATA%）の版でも、部品は -Root に置き直す（登録はシムのまま。シムが core.txt の本体＝戻した版を読む）。
# 設定は前の版のときの道（エンジン・モデル・辞書）へ戻すので、前の置き場の部品とモデルが残っていればそれを使う。
# 終わりの値：0 済み／1 前の版が無い・途中で止まった／3 アプリの写しの中で動いている
# 結果は窓で伝える（黒い窓は終わるとすぐ閉じるので、字だけだと、できたかどうかが分からない。。試しでは出さない）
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

function Show-End([string]$Text, [bool]$Bad) {
  Say $Text
  # 窓を開いたままインストーラーを開いても断られないように、鍵を先に外す（書き込みはもう終わっている）
  if ($script:alone) { $script:alone.Dispose() }
  if ($Trial) { return }
  Add-Type -AssemblyName System.Windows.Forms
  $icon = if ($Bad) { [System.Windows.Forms.MessageBoxIcon]::Error } else { [System.Windows.Forms.MessageBoxIcon]::Information }
  $null = [System.Windows.Forms.MessageBox]::Show($Text, "Rittoku IME", [System.Windows.Forms.MessageBoxButtons]::OK, $icon)
}
# 途中で止まったら、始める前の写しから全部を元へ戻す（半端に混ざった形で終わらない）
$state = $null; $work = $null; $swap = $null; $resuming = $false
trap {
  $why = $_.Exception.Message
  if ($resuming) { Show-End "前回の処理が中断されたままで、元に戻せませんでした。学習と単語は変更されていません。ほかのアプリを閉じてから、もう一度インストールしてください。`r`n`r`n$why" $true; exit 5 }
  if (-not $state) {
    foreach ($d in $work, $swap) { if ($d) { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue } }
    Show-End "前のバージョンに戻せませんでした。現在のバージョンのままです。`r`n`r`n$why" $true; exit 1
  }
  try {
    Restore-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming -From $state
    Remove-State $state
    foreach ($d in $swap, (Join-Path $Root "入れる途中\前の版-移す")) { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
    Show-End "前のバージョンに戻せませんでした。現在のバージョンのままです。`r`n`r`n$why" $true
  } catch {
    Show-End "前のバージョンに戻す処理が中断されました。学習と単語は変更されていません。もう一度インストールしてください。`r`n`r`n$why`r`n$($_.Exception.Message)" $true
  }
  exit 1
}
$script:StopNothing = $Trial -or $NoStop
$alone = Enter-Alone -Root $Root
if (-not $alone) { Show-End "別のインストール、または「前のバージョンに戻す」を実行中です。終了してから、もう一度開いてください。" $true; exit 6 }
$resuming = $true
$did = Resume-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming
$resuming = $false
$again = if ($did) { "`r`n中断後に変更した設定は、バックアップ（$UserRoot\控え）にあります。" } else { "" }
# 入れ替えの途中で落ちていたのなら、始める前＝前のバージョンへ戻ったところで終わり（続けると、もう1つ前まで戻る）
if ($did -eq "入れ替え") {
  $v = Get-InstalledVersion -Root $Root
  $v = if ($v -match '^\d') { "インストール前の $v " } else { "インストール前の状態" }
  Show-End "インストールが中断されていたため、${v}に戻しました。学習と単語は変更されていません。$again" $false
  exit 0
}
$prev = Join-Path $Root "前の版"
$parts = @(Get-InstalledParts -Root $prev)
if (-not (Test-Path -LiteralPath $prev) -or -not $parts -or -not (Test-WholeInstall -Root $prev)) { Show-End "前のバージョンが保存されていないため、戻せません。" $true; exit 1 }
$to = Get-InstalledVersion -Root $prev
$now = Get-InstalledVersion -Root $Root
# 0.7 より前は設定と部品の置き場の形が違い、戻すと変換できなくなる（設定のアプリのボタンと同じ守り。試しでは古い形も通す）
if (-not $Trial -and "$to" -match '^(\d+)\.(\d+)' -and [int]$Matches[1] -eq 0 -and [int]$Matches[2] -lt 7) { Show-End "前のバージョン（$to）は古い形式のため、戻せません。" $true; exit 1 }

# 戻す前のいまの部品を、入れ替えの途中の置き場へ写しておき、戻したあとの「前の版」にする
$swap = Join-Path $Root "入れる途中\戻す前-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
New-Item -ItemType Directory -Force $swap | Out-Null
foreach ($p in Get-InstalledParts -Root $Root) { if (Test-Path -LiteralPath (Join-Path $Root $p)) { Copy-Item -LiteralPath (Join-Path $Root $p) (Join-Path $swap $p) } }
if (Test-Path -LiteralPath (Join-Path $Root "core.txt")) { Copy-Item -LiteralPath (Join-Path $Root "core.txt") (Join-Path $swap "core.txt") }
Copy-PartTrees -Root $Root -To $swap
# 前の版のモデルの道（入れ替え.ps1 が残したもの）。あれば、いまの道を戻したあとの「前の版」に残してから戻す
$prevCfgFile = Join-Path $prev "設定のモデル.json"
$prevCfg = $null
if (Test-Path -LiteralPath $prevCfgFile) {
  $prevCfg = Read-ModelJson $prevCfgFile
  # 前のバージョンのあとで初めて使ったアプリの設定にも、同じ道を書く
  $first = @($prevCfg.Values)[0]
  if ($first) { foreach ($c in Get-ConfigFiles -Roaming $Roaming) { if (-not $prevCfg.Contains($c.Name)) { $prevCfg[$c.Name] = $first } } }
  $now2 = Read-ModelConfig -Roaming $Roaming
  [IO.File]::WriteAllText((Join-Path $swap "設定のモデル.json"), ($now2 | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
}

if (-not $Trial -and -not $NoStop) {
  # 開いたままの設定のアプリで保存すると、前のバージョンが知らない項目が設定に入り、設定が丸ごと読めなくなる。先に閉じてもらう
  # （保存していない直しがあれば、設定のアプリが訊く。答えが無ければ20秒で閉じる。点検）
  Say "設定アプリとエンジンを終了しています（20秒ほどかかる場合があります）"
  $open = @(Get-Process rittoku-ime-settings -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Root*" })
  foreach ($w in $open) { try { $null = $w.CloseMainWindow() } catch {} }
  foreach ($w in $open) { try { if (-not $w.WaitForExit(20000)) { $w.Kill(); $null = $w.WaitForExit(5000) } } catch {} }
}
$work = Join-Path $Root "入れる途中\始める前-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
Save-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming -To $work -Kind "戻す" -Version $to -NewParts $parts
$state = $work
Stop-Engine -Root $Root -UserRoot $UserRoot
Say "前のバージョンに戻しています（$now → $to）"
# 台本（.ps1）は戻さず、いまの版のものを残す。前の版の台本は新しい作り（シムの core.txt など）を知らないので、
# それで「もう一度戻す」と、版は戻っても core.txt が古い本体を指したままになった（通しの試しで見つけた）
$changed = Install-Parts -From $prev -Root $Root -Parts @($parts | Where-Object { $_ -notlike "*.ps1" })
Restore-PartTrees -From $prev -Root $Root
Set-Content -LiteralPath (Join-Path $Root "版.txt") -Value $to -Encoding UTF8
Set-Content -LiteralPath (Join-Path $UserRoot "版.txt") -Value $to -Encoding UTF8
Set-Content -LiteralPath (Join-Path $Root "部品.txt") -Value $parts -Encoding UTF8
# シムがあれば、core.txt を戻した本体へ向ける（開いているアプリも、次にフォーカスが移ったときに戻る。確かめはしない：前に動いていた本体）。
# 設定より先に：設定で止まっても、エンジンと打つ部分のバージョンが食い違わないように
if (Test-Path -LiteralPath (Join-Path $Root $script:ShimName)) { $c = Update-Core -Root $Root -NoCheck; Say "本体：$c" }
# 入れる前の設定（丸ごと）があれば置き直す。いまの設定は、戻したあとの「前の版」に残す（もう一度戻すと元へ戻る）
$cfgNote = ""
if (Test-Path -LiteralPath (Join-Path $prev "設定の控え\一覧.json")) {
  $null = Save-ConfigCopies -Roaming $Roaming -To $swap
  $nr = Restore-ConfigCopies -Roaming $Roaming -From $prev
  if ($nr -gt 0) { $cfgNote = "`r`n設定も、$to を使用していたときの内容に戻りました。" }
}
if ($prevCfg) {
  Write-ModelConfig -Roaming $Roaming -Values $prevCfg; Say "設定のモデルの場所を前のバージョンのものへ戻しました"
  # 管理者のアプリが読む一覧も、戻した道へ（最初の設定の値）
  $first = @($prevCfg.Values)[0]
  if ($first -and $first["engine_exe"]) { Write-InstalledToml -Root $Root -Cfg $first }
}

Remove-Item -LiteralPath $prev -Recurse -Force
Rename-Item -LiteralPath $swap -NewName "前の版-移す"
Move-Item -LiteralPath (Join-Path $Root "入れる途中\前の版-移す") $prev
Set-Content -LiteralPath (Join-Path $prev "版.txt") -Value $now -Encoding UTF8
Set-Content -LiteralPath (Join-Path $prev "部品.txt") -Value (Get-Parts -From $prev | Where-Object { $_ -ne "版.txt" }) -Encoding UTF8
Stop-Engine -Root $Root -UserRoot $UserRoot
Remove-State $work
$state = $null
Say "替えた部品：$($changed.Count) 個"
Show-End "$to に戻しました。アプリを開き直すと $to になります。学習と単語は変更されていません。$cfgNote$again" $false
exit 0

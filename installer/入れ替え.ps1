# Rittoku IME：インストーラー（Inno Setup）が中身を置いたあとに動かす、入れ替えの本体（全製品共通の更新の決まりに合わせた）。
# 管理者は要らない。モデル・辞書は入れ替えない（取るのは「部品を取る.ps1」）。学習・設定・作品の辞書には書き込まない（控えを取るだけ）。
#
# すること：
#   1. 作者のデータの控え：設定（%APPDATA%\setsuna-ime・rittoku-ime の config.toml・learning.jsonl など）と、
#      エンジンの置き場の作者のもの（学習・state.json・連携 など。部品・モデル・控えは除く）を <Root>\控え\<時刻>-<前の版> へ写す（新しい5つを残す）
#   2. 前の版：いま入っている部品を <Root>\前の版 へ写す（1つだけ残す。戻すときは「前の版へ戻す.ps1」）
#   3. 部品の入れ替え：替わった部品だけ、動いているものは名前を変えて脇へよけてから置く（読み込まれた DLL も入れ替えられる）。
#      DLL は Store 版のアプリ（AppContainer）からも読めるようにする（icacls。自分のファイルなので管理者は要らない）
#   4. 版.txt・部品.txt を書く。部品の一覧.json に config（モデルの道）があれば、設定（config.toml の [engine]）をその道へ書き替え、
#      元の道を <Root>\前の版\設定のモデル.json に残す（前の版へ戻すとき元へ戻す）。その道のモデルがまだ無ければ、何も替えずに止める
#   5. 登録の確かめ：IME（CLSID）がこの DLL を指していなければ、登録（regsvr32。管理者の確認が出る）を作者に頼む。
#      指していれば何もしない（ファイルの入れ替えだけで済む）
#
# 0.7.0 から：部品・モデル・core.txt・前の版は
# -Root（既定 %ProgramFiles%\rittoku-ime。管理者だけが書ける）、作者のデータの控えは -UserRoot（既定 %LOCALAPPDATA%\rittoku-ime。学習・設定・作品の知らせもここのまま）。
# インストーラーは管理者として動かす（開いたときの［はい］1回）。前の版が %LOCALAPPDATA% に入っていたら、それを前の版として残す（戻せるように。前の置き場の部品とモデルは消さない）。
# 管理者として動くアプリの IME が読む installed.toml も -Root に書く。
# 試し：-Trial を付けると、-Root・-UserRoot・-Roaming に本物の置き場（%ProgramFiles%\rittoku-ime・%LOCALAPPDATA%\rittoku-ime・%APPDATA%）を受けつけず、登録とエンジンを止める段を飛ばす。
# 終わりの値：0 済み／1 中身が足りない・止めた／2 登録が要る（作者に頼む）／3 アプリの写しの中で動いている／4 部品は替えたが、新しい本体が起きず、打つ側は前の本体のまま
# ／5 部品を替えたあとで止まった（設定か版の書き込みまで済んでいない。前のままでも、新しい版でもない）
param(
  [Parameter(Mandatory = $true)] [string]$From,
  [Parameter(Mandatory = $true)] [string]$Version,
  [string]$Root = (Join-Path $env:ProgramFiles "rittoku-ime"),
  [string]$UserRoot = (Join-Path $env:LOCALAPPDATA "rittoku-ime"),
  [string]$Roaming = $env:APPDATA,
  [switch]$Trial,
  [switch]$NoStop,
  [switch]$NoRegister
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "共通.ps1")

if ($Trial) { Assert-TrialPlaces -Root $Root -Roaming $Roaming; Assert-TrialPlaces -Root $UserRoot -Roaming $Roaming }
else { Assert-RealShell }

# 途中で止まったら、始める前の写しから全部を元へ戻して 1（前のまま）。戻すのにも失敗したら 5（前の版のままではない）
# 新しい本体が起きなくて元へ戻したときは 4
$state = $null; $work = $null; $resuming = $false; $why = 1
trap {
  Say "入れ替えの途中で止まりました：$($_.Exception.Message)"
  if ($resuming) { exit 5 }  # 前の回の途中から直せなかった
  if (-not $state) { if ($work) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }; exit 1 }
  try { Restore-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming -From $state; Remove-State $state; Say "始める前の形へ戻しました"; exit $why }
  catch { Say "元へ戻すのにも失敗しました：$($_.Exception.Message)"; exit 5 }
}
New-Item -ItemType Directory -Force $Root, $UserRoot | Out-Null
$script:StopNothing = $Trial -or $NoStop
$alone = Enter-Alone -Root $Root
if (-not $alone) { Say "ほかの入れ替えか「戻す」が動いています"; exit 6 }
$resuming = $true
$null = Resume-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming -PathsOnly
$resuming = $false
$parts = Get-Parts -From $From
if (-not $parts) { Say "入れる部品がありません：$From"; exit 1 }
foreach ($p in "rittoku_ime_tsf.dll", "rittoku-ime-core.exe", "rittoku-ime-settings.exe") {
  if ($parts -notcontains $p) { Say "部品の一式に $p がありません：$From"; exit 1 }
}
# この版のモデルの道。モデルがまだそろっていなければ、部品を替えずに止める（インストーラーは先に 部品を取る.ps1 を動かす）
$cfgNew = Get-ListModelConfig -List (Join-Path $From "部品の一覧.json") -Root $Root
if ($cfgNew) {
  # 確かめるのはモデルと辞書（部品を取る.ps1 が取るもの）だけ。エンジン・ONNX Runtime・mixed はこのあと置く
  $miss = @($cfgNew.Keys | Where-Object { $_ -in $script:ModelKeys -or $_ -eq "lexicon.file" } | ForEach-Object { $cfgNew[$_] } | Where-Object { -not (Test-Path -LiteralPath $_) })
  if ($miss) { Say "この版のモデルがまだありません（先に 部品を取る.ps1）：$($miss -join '・')"; exit 1 }
}
$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
# 部品がまだ -Root に無く、前の置き場（-UserRoot）に入っていたら、そこから移す（初めて Program Files へ入れるとき）
$moving = -not (Test-Path -LiteralPath (Join-Path $Root "版.txt")) -and (Test-Path -LiteralPath (Join-Path $UserRoot "版.txt"))
$from0 = if ($moving) { $UserRoot } else { $Root }
$before = Get-InstalledVersion -Root $from0

Say "1/5 作者のデータの控えを取ります"
$bak = Save-UserData -Root $UserRoot -Roaming $Roaming -Name "$stamp-$before"
Say "    $bak"

$work = Join-Path $Root "入れる途中\始める前-$stamp"
Save-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming -To $work -Kind "入れ替え" -Version $Version -NewParts $parts
$state = $work

$hasPrev = Test-Path -LiteralPath (Join-Path $Root "前の版\版.txt")
# 半分だけ入った上に入れるときも、前の版を上書きしない（上書きすると、戻す先まで半分の物になる。作者の PC で 0.11.0 の上に 0.11.1 を入れて起きた）
$half = $hasPrev -and -not $moving -and (Test-HalfInstalled -Root $Root)
$whole = Test-WholeInstall -Root $from0
$keepPrev = -not $whole -or ($hasPrev -and ($before -eq $Version -or $half))
if (-not $whole) {
  Say "2/5 前のバージョンの部品がそろっていないので、前の版は残しません"
} elseif ($half) {
  Say "2/5 いまの $before は打つ側の本体が前のままなので、前の版（$((Get-Content -LiteralPath (Join-Path $Root '前の版\版.txt') -Raw).Trim())）はそのまま残します"
} elseif ($keepPrev) {
  # 同じ版の入れ直しでは、前の版を上書きしない（上書きすると、前の版が同じ版になり、戻す先が無くなる。ノートPCで 0.7.6 を2回入れて起きた）
  Say "2/5 同じ版（$Version）の入れ直しなので、前の版（$((Get-Content -LiteralPath (Join-Path $Root '前の版\版.txt') -Raw).Trim())）はそのまま残します"
} else {
  Say "2/5 いまの部品を前の版として残します（$before）"
  Save-PreviousVersion -Root $from0 -Version $before -To (Join-Path $Root "前の版")
}
if ($moving) { Say "    前の版は前の置き場のもの（$UserRoot。そこの部品とモデルはそのまま残します）" }
$coreNow = Join-Path $from0 "core.txt"
if (-not $keepPrev -and (Test-Path -LiteralPath $coreNow) -and (Test-Path -LiteralPath (Join-Path $Root "前の版"))) { Copy-Item -LiteralPath $coreNow (Join-Path $Root "前の版\core.txt") -Force }
$prevDir = Join-Path $Root "前の版"
if ($cfgNew -and -not $keepPrev -and (Test-Path -LiteralPath $prevDir)) {  # 同じ版の入れ直しでは、前の版の core.txt と設定の道も残す
  # 前の版に戻すときの、元の設定のモデルの道
  $old = Read-ModelConfig -Roaming $Roaming
  [IO.File]::WriteAllText((Join-Path $prevDir "設定のモデル.json"), ($old | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
}
if (-not $keepPrev -and (Test-Path -LiteralPath $prevDir)) {
  # 前の版に戻すときの、入れる前の設定（丸ごと）。新しい版が設定に新しい鍵を書くと、前の版はその設定を読めないため
  $nc = Save-ConfigCopies -Roaming $Roaming -To $prevDir
  # 前の回が落ちていたのなら、その回を始める前の設定を残す（いまの設定には、新しい版の鍵が入っていることがある）
  $first = Join-Path $Root "入れる途中\$script:FirstConfig"
  if (Test-Path -LiteralPath $first) { Remove-Item -LiteralPath (Join-Path $prevDir "設定の控え") -Recurse -Force; Copy-Item -LiteralPath $first (Join-Path $prevDir "設定の控え") -Recurse }
  Say "    前の版へ戻すときのために、いまの設定（$nc 個）を残しました"
}

Stop-Engine -Root $Root -UserRoot $UserRoot

Say "3/5 部品を入れ替えます"
Set-Content -LiteralPath (Join-Path $work "替え始めた.txt") -Value "1" -Encoding UTF8
$changed = Install-Parts -From $From -Root $Root -Parts $parts
Say "    替えた部品：$($changed.Count) 個 $($changed -join '・')"
# 0.7.4 までの改名した確かめの道具（シムに確かめる本体を読ませられなかった。共通.ps1 の CheckName）は消す
$oldCheck = Join-Path $Root $script:OldCheckName
if ((Test-Path -LiteralPath $oldCheck) -and $parts -notcontains $script:OldCheckName) { try { Remove-Item -LiteralPath $oldCheck -Force -ErrorAction Stop } catch {} }
# 0.8.0-beta.2 から ONNX Runtime を配らない（使うのは zenz だけで、配る版は zenz なし）。前の版のインストーラーが置いたもの
# （前の部品.txt にあるもの）だけを消す。動いているエンジンが読み込んでいて消せなければ、名前を変えて残す（次に起きたエンジンは読まない）
$ort = Join-Path $Root "onnxruntime.dll"
if ((Test-Path -LiteralPath $ort) -and $parts -notcontains "onnxruntime.dll" -and (Get-InstalledParts -Root $Root) -contains "onnxruntime.dll") {
  try { Remove-Item -LiteralPath $ort -Force -ErrorAction Stop; Say "    使わなくなった onnxruntime.dll を消しました" }
  catch { try { Rename-Item -LiteralPath $ort -NewName "onnxruntime.old-使わない.dll" -Force; Say "    使わなくなった onnxruntime.dll は使用中なので、名前を変えて残しました" } catch {} }
}

# フロントエンドが読む英日混在のモデル（mixed、約6MB）はインストーラーに入れてある。取り直せるものとして、外すときに消す
$mixed = Join-Path $From "models\mixed"
if (Test-Path -LiteralPath $mixed) {
  $to = Join-Path $Root "models\$script:MixedDir"
  New-Item -ItemType Directory -Force $to | Out-Null
  $gotList = Join-Path $Root "models\取った物.txt"
  $got = @(if (Test-Path -LiteralPath $gotList) { Get-Content -LiteralPath $gotList -Encoding UTF8 | Where-Object { $_.Trim() } })
  foreach ($f in Get-ChildItem -LiteralPath $mixed -File) {
    Copy-Item -LiteralPath $f.FullName (Join-Path $to $f.Name) -Force
    if ($got -notcontains "$script:MixedDir\$($f.Name)") { $got += "$script:MixedDir\$($f.Name)" }
  }
  Set-Content -LiteralPath $gotList -Value $got -Encoding UTF8
}

# エンジンが読むデータ（0.7.1 から。エンジンは exe の隣の data を先に読む）。中身ごと置き直す
$dataFrom = Join-Path $From "data"
if (Test-Path -LiteralPath $dataFrom) {
  $dataTo = Join-Path $Root "data"
  $dataNew = "$dataTo.写しかけ"
  if (Test-Path -LiteralPath $dataNew) { Remove-Item -LiteralPath $dataNew -Recurse -Force }
  Copy-Item -LiteralPath $dataFrom $dataNew -Recurse
  if (Test-Path -LiteralPath $dataTo) { Remove-Item -LiteralPath $dataTo -Recurse -Force }
  Rename-Item -LiteralPath $dataNew -NewName "data"
  Say "    データ：$(@(Get-ChildItem -LiteralPath $dataTo -Recurse -File).Count) ファイル"
}

Say "4/5 版を書きます（$before → $Version）"
if ($cfgNew) {
  Write-ModelConfig -Roaming $Roaming -Values $cfgNew
  Say "    設定のモデルと部品の道：$(($cfgNew.Values | ForEach-Object { Split-Path -Leaf $_ }) -join '・')"
  Write-InstalledToml -Root $Root -Cfg $cfgNew
}
Set-Content -LiteralPath (Join-Path $Root "版.txt") -Value $Version -Encoding UTF8
# 設定のアプリ（更新の確かめ）は作者の置き場の 版.txt を読む
Set-Content -LiteralPath (Join-Path $UserRoot "版.txt") -Value $Version -Encoding UTF8
Set-Content -LiteralPath (Join-Path $Root "部品.txt") -Value $parts -Encoding UTF8

$shim = Join-Path $Root $script:ShimName
if (Test-Path -LiteralPath $shim) {
  # 本体を中身の名前で置き、core.txt を向ける（シムが登録されていれば、先に確かめる。試しでは登録が無いので確かめない）
  $core = Update-Core -Root $Root -NoCheck:$Trial
  if ($core) { Say "    本体：$core（開いているアプリも、次にフォーカスが移ったときにこの本体になります）" }
  else { $why = 4; throw "新しい本体が起きなかった" }
}

# 書いているあいだに起きた、替える前のエンジンも止める
Stop-Engine -Root $Root -UserRoot $UserRoot
Remove-State $work
$state = $null
Remove-Item -LiteralPath (Join-Path $Root "入れる途中\$script:FirstConfig") -Recurse -Force -ErrorAction SilentlyContinue
# 入れ替えはもう済んでいる。片づけでつまずいても、止まったとは言わない
if (Test-Path -LiteralPath $shim) { try {
  # 中身の名前の本体は、いまのものと前の版のものを残し、ほかは消す（アプリが持っていて消せないものは次に回す）
  $keep = @($core, (Get-CoreName -Root $Root), (Get-Content -LiteralPath (Join-Path $Root "前の版\core.txt") -Raw -ErrorAction SilentlyContinue)) | Where-Object { $_ } | ForEach-Object { $_.Trim() }
  Get-ChildItem -LiteralPath $Root -File | Where-Object { $_.Name -match $script:CorePattern -and $_.Name -notin $keep } |
    ForEach-Object { try { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction Stop } catch {} }
} catch { Say "    使わない本体を片づけられませんでした（次に回します）" } }
Say "5/5 IME の登録を確かめます"
# シムがあれば、登録はシムを指す（0.6.0 から）。無ければ本体の DLL
$dll = if (Test-Path -LiteralPath $shim) { $shim } else { Join-Path $Root "rittoku_ime_tsf.dll" }
if ($Trial -or $NoRegister) { Say "    試しなので、登録は確かめません"; exit 0 }
if (Test-Registered -Dll $dll) { Say "    登録は $(Split-Path -Leaf $dll) を指しています"; exit 0 }
Say "    IME の登録を $(Split-Path -Leaf $dll) へ替えます。管理者の確認が出たら［はい］を押してください（regsvr32）"
exit 2

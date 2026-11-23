# Rittoku IME：入れたあとの本物の置き場を、読むだけで確かめる（0.7.0 を作者の PC へ入れた日）。何も書き替えない。
# Claude アプリなど Store 版のアプリの中のシェルからは %LOCALAPPDATA% が写しの側に見えるので、アプリの外で動かす（WMI で起こす）：
#   $c = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"<この台本>`" -Out `"<結果の .txt>`""; Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $c }
# 書くのは -Out の結果のファイルだけ（字は書かない。道・大きさ・SHA-256 の頭・数だけ）
param([Parameter(Mandatory = $true)] [string]$Out)
$ErrorActionPreference = "Continue"
$o = New-Object System.Collections.Generic.List[string]
function Add($s) { $o.Add($s) }
$pf = Join-Path $env:ProgramFiles "rittoku-ime"
$la = Join-Path $env:LOCALAPPDATA "rittoku-ime"
$ra = Join-Path $env:APPDATA "rittoku-ime"
Add "時刻：$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
Add "版：Program Files=$((Get-Content (Join-Path $pf '版.txt') -ErrorAction SilentlyContinue) -join '')・作者の置き場=$((Get-Content (Join-Path $la '版.txt') -ErrorAction SilentlyContinue) -join '')・前の版=$((Get-Content (Join-Path $pf '前の版\版.txt') -ErrorAction SilentlyContinue) -join '')"
foreach ($f in "rittoku-ime-core.exe", "rittoku_ime_tsf.dll", "rittoku_ime_tsf_shim.dll", "setsuna-tsf-check.exe", "rittoku-ime-settings.exe", "onnxruntime.dll", "core.txt", "installed.toml") {
  $p = Join-Path $pf $f
  if (Test-Path -LiteralPath $p) { $i = Get-Item -LiteralPath $p; Add "PF $f`t$($i.Length)`t$((Get-FileHash -LiteralPath $p).Hash.Substring(0,12))" } else { Add "PF $f`tなし" }
}
$core = (Get-Content (Join-Path $pf "core.txt") -Raw -ErrorAction SilentlyContinue)
if ($core) { $core = $core.Trim(); Add "core.txt の本体：$core（ある＝$(Test-Path -LiteralPath (Join-Path $pf $core))）" }
try { $reg = (Get-ItemProperty -LiteralPath "Registry::HKEY_CLASSES_ROOT\CLSID\{C3F4DFA2-6E28-4AA0-9DAA-407B575EF52D}\InprocServer32" -ErrorAction Stop).'(default)'; Add "登録が指す DLL：$reg" } catch { Add "登録：読めない" }
foreach ($h in "HKCU", "HKLM") {
  $k = "Registry::$(if ($h -eq 'HKCU') { 'HKEY_CURRENT_USER' } else { 'HKEY_LOCAL_MACHINE' })\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B0B3C52-7F2E-4C21-9C2E-5E3D7A1F0B61}_is1"
  Add "アプリと機能の行 $h：$(Test-Path -LiteralPath $k)"
}
# 設定の道（本物と Store 版のアプリの写しの側）
$cfgs = @(Join-Path $ra "config.toml") + @(Get-ChildItem (Join-Path $env:LOCALAPPDATA "Packages") -Directory -ErrorAction SilentlyContinue | ForEach-Object { Join-Path $_.FullName "LocalCache\Roaming\rittoku-ime\config.toml" } | Where-Object { Test-Path -LiteralPath $_ })
foreach ($c in $cfgs) {
  if (-not (Test-Path -LiteralPath $c)) { continue }
  Add "設定：$c"
  $sec = ""
  foreach ($l in Get-Content -LiteralPath $c -Encoding UTF8) {
    if ($l -match '^\s*\[([^\]]+)\]\s*$') { $sec = $Matches[1]; continue }
    if ($l -match '^\s*(engine_exe|ort_dylib|model_manifest|analyzer_manifest|corrector_manifest|mixed_model|file)\s*=\s*["''](.*)["'']') {
      if ($sec -in "engine", "frontend", "lexicon") { Add "  [$sec] $($Matches[1]) = $($Matches[2])（ある＝$(Test-Path -LiteralPath $Matches[2])）" }
    }
  }
}
# 学習の振り分け
$lj = Join-Path $ra "learning.jsonl"
Add "共通の学習：$((Get-Content -LiteralPath $lj -ErrorAction SilentlyContinue | Measure-Object).Count) 行"
foreach ($f in Get-ChildItem (Join-Path $ra "learning") -Filter "*.jsonl" -ErrorAction SilentlyContinue) { Add "  分けた学習 $($f.Name)：$((Get-Content -LiteralPath $f.FullName | Measure-Object).Count) 行" }
foreach ($f in Get-ChildItem $ra -Filter "learning.jsonl.before-split-*" -ErrorAction SilentlyContinue) { Add "  控え $($f.Name)：$((Get-Content -LiteralPath $f.FullName | Measure-Object).Count) 行" }
Add "振り分けた印：$(Test-Path -LiteralPath (Join-Path $la '控え\学習を振り分けた.txt'))・入力の一覧に足した印：$(Test-Path -LiteralPath (Join-Path $la '控え\入力の一覧に足した.txt'))"
Add "控えの数：$(@(Get-ChildItem (Join-Path $la '控え') -Directory -ErrorAction SilentlyContinue).Count)"
# ノートPCの形：作者の置き場の 場所.json と、エンジンがそこから使う作者のデータの道（学習・単語のファイルの数）
$place = Join-Path $la "場所.json"
if (Test-Path -LiteralPath $place) {
  $pj = Get-Content -LiteralPath $place -Raw -Encoding UTF8 | ConvertFrom-Json
  foreach ($k in "ZENZ", "NOVEL", "LEARN", "WORDS", "STATE", "MACHINE") {
    $v = $pj."NOVEL_IME_$k"; if (-not $v) { $v = $pj."RITTOKU_$k" }
    if ($v) { Add "場所.json $k：$v（ある＝$(Test-Path -LiteralPath $v)・ファイル $(@(Get-ChildItem -LiteralPath $v -File -Recurse -ErrorAction SilentlyContinue).Count)）" }
  }
  foreach ($d in Get-ChildItem (Join-Path $la '控え') -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1) {
    Add "いちばん新しい控え $($d.Name)：場所の先 $(@(Get-ChildItem -LiteralPath (Join-Path $d.FullName '場所の先') -File -Recurse -ErrorAction SilentlyContinue).Count) ファイル"
  }
} else { Add "場所.json：なし" }
# 動いているエンジンと、読み込んでいるもの
foreach ($p in Get-CimInstance Win32_Process -Filter "Name='rittoku-ime-core.exe'" -ErrorAction SilentlyContinue) { Add "エンジン pid=$($p.ProcessId)：$($p.ExecutablePath)" }
$tl = Join-Path $ra "tsf.log"
if (Test-Path -LiteralPath $tl) {
  $tail = Get-Content -LiteralPath $tl -Tail 400 -Encoding UTF8 | Where-Object { $_ -match 'engine_exe|installed\.toml|elevated|core\.txt|shim|ready|error|失敗' } | Select-Object -Last 12
  Add "tsf.log（終わりの近くの、道と起動の行だけ）："; foreach ($l in $tail) { Add ("  " + ($l -replace '(reading|text|candidate)[^ ]*', '$1…')) }
}
[IO.File]::WriteAllLines($Out, $o, (New-Object Text.UTF8Encoding $true))

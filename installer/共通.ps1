# Rittoku IME のインストーラーの台本が共に使う関数（入れ替え・前の版へ戻す・外す・部品を取る）。単独では動かさない
$ErrorActionPreference = "Stop"
function Say($s) { Write-Host $s }

# IME の CLSID（元の setsuna-ime から変えていない。`crates/tsf/src/globals.rs`）
$script:Clsid = "{C3F4DFA2-6E28-4AA0-9DAA-407B575EF52D}"
# 部品ではない、作者のもの・入れ替えで作るもの（控え・前の版の対象から外す、または控えだけ取る）
$script:NotParts = @("models", "控え", "前の版", "入れる途中", "更新", "cache")  # cache：英日混在の表（作り直せる。約 11MB）

function Assert-RealShell {
  # Store 版のアプリ（Claude アプリなど）の中から動かすと、%LOCALAPPDATA% への書き込みがアプリの写しへ入る（これで写しにだけ入った）
  Add-Type -Namespace RittokuSetup -Name Pkg -MemberDefinition '[DllImport("kernel32.dll")] public static extern int GetCurrentPackageFullName(ref uint len, System.Text.StringBuilder name);' -ErrorAction SilentlyContinue
  $len = [uint32]0
  if ([RittokuSetup.Pkg]::GetCurrentPackageFullName([ref]$len, $null) -eq 122) {
    Say "Microsoft Store 版のアプリから起動されています。エクスプローラーからインストーラーを開いてください。"; exit 3
  }
  $probe = Join-Path $env:LOCALAPPDATA ("rittoku-probe-" + $PID)
  New-Item -ItemType Directory $probe -Force | Out-Null
  $inCopy = [bool](Get-ChildItem (Join-Path $env:LOCALAPPDATA "Packages") -Directory -ErrorAction SilentlyContinue | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName ("LocalCache\Local\" + (Split-Path -Leaf $probe))) } | Select-Object -First 1)
  Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
  if ($inCopy) { Say "このアプリからは正しい保存先に書き込めません。エクスプローラーからインストーラーを開いてください。"; exit 3 }
}

function Assert-TrialPlaces([string]$Root, [string]$Roaming) {
  # 試しでは本物の置き場に触れない（しくじり：試しが本物の置き場で写しを走らせた）
  $full = { param($x) [IO.Path]::GetFullPath($x).TrimEnd('\') }
  $local = & $full $env:LOCALAPPDATA
  # この下は使えない（その下全部）
  $under = @($env:APPDATA, (Join-Path $env:ProgramFiles "rittoku-ime"), (Join-Path $env:LOCALAPPDATA "rittoku-ime"), (Join-Path $env:LOCALAPPDATA "setsuna-ime"), (Join-Path $env:LOCALAPPDATA "novel-ime")) | ForEach-Object { & $full $_ }
  foreach ($p in $Root, $Roaming) {
    $f = & $full $p
    $bad = ($f -ieq $local) -or [bool]($under | Where-Object { $f -ieq $_ -or $f.StartsWith($_ + '\', [StringComparison]::OrdinalIgnoreCase) })
    if ($bad) { Say "試しで本物の置き場は使えません：$p"; exit 1 }
  }
}

function Get-Parts([string]$From) {
  if (-not (Test-Path -LiteralPath $From)) { return @() }
  @(Get-ChildItem -LiteralPath $From -File | Where-Object { $_.Extension -in ".exe", ".dll", ".ps1" -or $_.Name -eq "部品の一覧.json" } | ForEach-Object { $_.Name } | Sort-Object)
}

function Get-InstalledVersion([string]$Root) {
  $f = Join-Path $Root "版.txt"
  # 書いている最中に落ちると空で残る。空で落ちると、次の回の直しも毎回ここで止まる
  $v = if (Test-Path -LiteralPath $f) { "$(Get-Content -LiteralPath $f -Encoding UTF8 | Select-Object -First 1)".Trim() } else { "" }
  if ($v) { $v } else { "前の入れ方" }
}
# 戻せる形がそろっているか。外したあとに残った DLL だけの置き場は、前の版として残さず、戻しもしない
function Test-WholeInstall([string]$Root) {
  (Test-Path -LiteralPath (Join-Path $Root "rittoku-ime-core.exe")) -and (Test-Path -LiteralPath (Join-Path $Root "rittoku_ime_tsf.dll"))
}

function Get-InstalledParts([string]$Root) {
  $f = Join-Path $Root "部品.txt"
  if (Test-Path -LiteralPath $f) { @(Get-Content -LiteralPath $f -Encoding UTF8 | Where-Object { $_.Trim() }) }
  else { @(Get-ChildItem -LiteralPath $Root -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '^rittoku[-_].*\.(exe|dll)$' -or $_.Name -eq "onnxruntime.dll" } | ForEach-Object { $_.Name }) }
}

# 作者のデータの控え。設定の置き場（Roaming）の setsuna-ime・rittoku-ime の設定と記録（記録の .log は除く）と、
# エンジンの置き場の、部品・モデル・控えではないもの全部。新しい5つを残す。
# 写せなかった物は $script:NotSaved と <Root>\控え\写せなかった物.txt に残す（黙って抜けると「控えを取った」が嘘になる。点検）
$script:NotSaved = @()
function Copy-UserFile([string]$From, [string]$To) {
  for ($i = 1; $true; $i++) {
    try { New-Item -ItemType Directory -Force (Split-Path -Parent $To) -ErrorAction Stop | Out-Null; Copy-Item -LiteralPath $From $To -Force -ErrorAction Stop; return }
    catch { if ($i -ge 4) { $script:NotSaved += $From; Say "    写せなかったもの（使われている）：$($_.Exception.Message)"; return }; Start-Sleep -Milliseconds 200 }
  }
}
# フォルダーの中身を1つずつ写す（1つ写せなくても、残りは写す）。鍵のファイル（中身が無い）と記録は写さない
function Copy-UserTree([string]$From, [string]$To) {
  $base = (Get-Item -LiteralPath $From -Force).FullName.TrimEnd('\')
  # 開けないフォルダーがあっても、残りは写す（開けなかった所は「写せなかった物」に入れる）
  $bad = $null
  $files = @(Get-ChildItem -LiteralPath $base -Recurse -File -Force -ErrorAction SilentlyContinue -ErrorVariable bad)
  foreach ($e in $bad) { $script:NotSaved += "$($e.TargetObject)" }
  $files | Where-Object { $_.Extension -notin ".log", ".lock" -and $_.Name -notmatch '\.log\.\d+$' } | ForEach-Object {
    Copy-UserFile $_.FullName (Join-Path $To $_.FullName.Substring($base.Length + 1))
  }
}
function Save-UserData([string]$Root, [string]$Roaming, [string]$Name) {
  $script:NotSaved = @()
  $dst = Join-Path $Root "控え\$Name"
  New-Item -ItemType Directory -Force $dst | Out-Null
  foreach ($d in "setsuna-ime", "rittoku-ime") {
    $src = Join-Path $Roaming $d
    if (-not (Test-Path -LiteralPath $src)) { continue }
    $to = Join-Path $dst "設定\$d"
    New-Item -ItemType Directory -Force $to | Out-Null
    # 作品・アプリごとの学習（learning\<鍵>.jsonl）も入れる。0.12.3 までは、すぐ下のファイルだけを写していて抜けていた
    Copy-UserTree $src $to
  }
  $parts = Get-InstalledParts -Root $Root
  $to = Join-Path $dst "エンジンの置き場"
  New-Item -ItemType Directory -Force $to | Out-Null
  Get-ChildItem -LiteralPath $Root -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -notin $script:NotParts -and $_.Name -notin $parts -and $_.Name -notmatch '\.old-' -and $_.Name -notin "版.txt", "部品.txt", "core.txt" -and $_.Extension -ne ".ps1" -and $_.Name -notlike "*.WebView2" -and $_.Name -notmatch $script:CorePattern
  } | ForEach-Object {
    # 設定のアプリの WebView2 の置き場（作者のものではない、使っている間は鍵がかかる）は写さない。ほかで使われていて写せないファイルは飛ばして続ける（設定のアプリが開いていて入れ替えが止まった）
    if ($_.PSIsContainer) { Copy-UserTree $_.FullName (Join-Path $to $_.Name) } else { Copy-UserFile $_.FullName (Join-Path $to $_.Name) }
  }
  # 場所.json（ノートPCの形）が作者のデータを別の所に置いていれば、そこも写す（ノートPCを 0.7 へ。学習・単語が「ドキュメント\オリジナルIME」にある）
  $place = Join-Path $Root "場所.json"
  if (Test-Path -LiteralPath $place) {
    $pj = Get-Content -LiteralPath $place -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($k in "LEARN", "WORDS", "STATE", "MACHINE", "SHELL_LEARN") {
      foreach ($name in "RITTOKU_$k", "NOVEL_IME_$k") {
        $v = $pj.$name
        if (-not $v -or -not (Test-Path -LiteralPath $v)) { continue }
        $to = Join-Path $dst "場所の先\$k"
        New-Item -ItemType Directory -Force $to | Out-Null
        $leaf = Join-Path $to (Split-Path -Leaf $v)
        if (Test-Path -LiteralPath $v -PathType Container) { Copy-UserTree $v $leaf } else { Copy-UserFile $v $leaf }
        break
      }
    }
  }
  Get-ChildItem -LiteralPath (Join-Path $Root "控え") -Directory | Sort-Object Name -Descending | Select-Object -Skip 5 | ForEach-Object { Remove-Item -LiteralPath $_.FullName -Recurse -Force }
  # インストーラーは、このファイルがあれば画面で伝える
  $note = Join-Path $Root "控え\写せなかった物.txt"
  Remove-Item -LiteralPath $note -Force -ErrorAction SilentlyContinue
  if ($script:NotSaved) { [IO.File]::WriteAllLines($note, [string[]]$script:NotSaved, (New-Object Text.UTF8Encoding $true)) }
  $dst
}

function Save-PreviousVersion([string]$Root, [string]$Version, [string]$To = "") {
  $parts = Get-InstalledParts -Root $Root | Where-Object { Test-Path -LiteralPath (Join-Path $Root $_) }
  if (-not $parts) { return }
  $prev = if ($To) { $To } else { Join-Path $Root "前の版" }
  # 写しがそろってから替える（先に消すと、途中で止まったときに戻す先が無くなる）
  $new = "$prev.写しかけ"
  if (Test-Path -LiteralPath $new) { Remove-Item -LiteralPath $new -Recurse -Force }
  New-Item -ItemType Directory -Force $new | Out-Null
  foreach ($p in $parts) { Copy-Item -LiteralPath (Join-Path $Root $p) (Join-Path $new $p) }
  Copy-PartTrees -Root $Root -To $new
  Set-Content -LiteralPath (Join-Path $new "版.txt") -Value $Version -Encoding UTF8
  Set-Content -LiteralPath (Join-Path $new "部品.txt") -Value $parts -Encoding UTF8
  if (Test-Path -LiteralPath $prev) { Remove-Item -LiteralPath $prev -Recurse -Force }
  Rename-Item -LiteralPath $new -NewName (Split-Path -Leaf $prev)
}

# 部品と一緒に替わるフォルダー：エンジンの data と、英日混在のモデル（合わせて数MB）。「前の版」にも入れ、戻すときに一緒に戻す
# （前は戻さなかったので、データかモデルの形が替わる版から戻すと、前の版のエンジンが新しいデータを読む形だった）
function Copy-PartTrees([string]$Root, [string]$To) {
  foreach ($d in "data", $script:MixedDir) {
    $src = Join-Path $Root $(if ($d -eq $script:MixedDir) { "models\$d" } else { $d })
    if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src (Join-Path $To $d) -Recurse }
  }
}
# 「前の版」のフォルダーを置き直す。0.12 までに作った「前の版」には無いので、そのときは替えない
function Restore-PartTrees([string]$From, [string]$Root) {
  foreach ($d in "data", $script:MixedDir) {
    $src = Join-Path $From $d
    $dst = Join-Path $Root $(if ($d -eq $script:MixedDir) { "models\$d" } else { $d })
    if (-not (Test-Path -LiteralPath $src) -or (Test-SameTree $src $dst)) { continue }
    if (Test-Path -LiteralPath $dst) { Remove-Item -LiteralPath $dst -Recurse -Force }
    Copy-Item -LiteralPath $src $dst -Recurse
  }
}

# 替わった部品だけを置く。動いている（読み込まれた）ものは名前を変えて脇へよけてから。替えた部品の名前を返す
function Install-Parts([string]$From, [string]$Root, [string[]]$Parts) {
  $changed = @()
  $stamp = Get-Date -Format "yyyyMMdd-HHmmss-fff"
  $done = @()
  try {
    foreach ($p in $Parts) {
      $src = Join-Path $From $p
      $dst = Join-Path $Root $p
      if ((Test-Path -LiteralPath $dst) -and (Get-FileHash -LiteralPath $src).Hash -eq (Get-FileHash -LiteralPath $dst).Hash) { continue }
      $aside = $null
      if (Test-Path -LiteralPath $dst) {
        $aside = [IO.Path]::GetFileNameWithoutExtension($p) + ".old-$stamp" + [IO.Path]::GetExtension($p)
        Rename-Item -LiteralPath $dst -NewName $aside
      }
      $done += [pscustomobject]@{ Name = $p; Aside = $aside }
      Copy-Item -LiteralPath $src $dst
      if ($p -like "*.dll") {
        # Store 版のアプリ（AppContainer）からも読めるように
        & icacls $dst /grant "*S-1-15-2-1:(RX)" "*S-1-15-2-2:(RX)" | Out-Null
      }
      $changed += $p
    }
  } catch {
    # 途中で止まったら（空きが無い など）、替えた分を元へ戻す。戻さないと、部品が欠けたまま「前のまま動きます」と言うことになる
    $why = $_
    foreach ($d in $done[($done.Count)..0] | Where-Object { $_ }) {
      $dst = Join-Path $Root $d.Name
      try {
        if (Test-Path -LiteralPath $dst) {
          try { Remove-Item -LiteralPath $dst -Force -ErrorAction Stop }
          catch { Rename-Item -LiteralPath $dst -NewName ([IO.Path]::GetFileNameWithoutExtension($d.Name) + ".old-$stamp-2" + [IO.Path]::GetExtension($d.Name)) }
        }
        if ($d.Aside) { Rename-Item -LiteralPath (Join-Path $Root $d.Aside) -NewName $d.Name }
      } catch { Say "    $($d.Name) を元へ戻せませんでした：$($_.Exception.Message)" }
    }
    Say "    部品を替えられませんでした：$($why.Exception.Message)"
    throw $why
  }
  # 脇へよけた古い部品のうち、もう読み込まれていないものを消す（消せないものは次に回す）
  Get-ChildItem -LiteralPath $Root -File -Filter "*.old-*" -ErrorAction SilentlyContinue | ForEach-Object { try { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction Stop } catch {} }
  $changed
}

# 設定（config.toml の [engine]）のうち、版ごとに替わるモデルの道（0.3.0 の作りへ移したエンジンは v1.1 を読めないので、
# 入れ替えのときに v1.2 の道へ書き替え、前の版へ戻すときに元の道へ戻す）
$script:ModelKeys = @("model_manifest", "analyzer_manifest", "corrector_manifest")
# 0.7.0 から（部品とモデルを %ProgramFiles%\rittoku-ime へ移した）、部品の道も設定に書く。
# 「節.鍵」の形（節を書かないものは [engine]）。前の版へ戻すとき、ここに並ぶ鍵を元の値へ戻す
# 英日混在の表と重みの置き場。中身を替えるときは名前も替える：前のフォルダーが残り、前の版へ戻すと設定の道と一緒に前の重みへ戻る
# （0.12.0 で params.txt を替えた。同じ名前のままだと、戻した 0.11.7 が新しい重みを読み、few・show・took が崩れた）
$script:MixedDir = "mixed-v2"
$script:PathKeys = @("model_manifest", "analyzer_manifest", "corrector_manifest", "engine_exe", "ort_dylib", "frontend.mixed_model", "lexicon.file")
function Split-Key([string]$Key) { if ($Key -match '^([a-z_]+)\.(.+)$') { $Matches[1], $Matches[2] } else { "engine", $Key } }

# 設定の置き場（Roaming）の2つと、Store 版のアプリの写し（%LOCALAPPDATA%\Packages\<アプリ>\LocalCache\Roaming）の2つ。
# Claude アプリなどの中の IME は写しの config.toml を読むので、写しの側のモデルの道も同じに替える（入れる前の様子で見つけた）。
# 試し（Roaming が本物の %APPDATA% でない）では、写しの置き場を <Roaming の親>\Packages とする
function Get-ConfigFiles([string]$Roaming) {
  foreach ($d in "rittoku-ime", "setsuna-ime") {
    $f = Join-Path $Roaming "$d\config.toml"
    if (Test-Path -LiteralPath $f) { [pscustomobject]@{ Name = $d; Path = $f } }
  }
  $real = [IO.Path]::GetFullPath($Roaming).TrimEnd('\') -ieq [IO.Path]::GetFullPath($env:APPDATA).TrimEnd('\')
  $pk = if ($real) { Join-Path $env:LOCALAPPDATA "Packages" } else { Join-Path (Split-Path -Parent ([IO.Path]::GetFullPath($Roaming))) "Packages" }
  foreach ($p in Get-ChildItem -LiteralPath $pk -Directory -ErrorAction SilentlyContinue) {
    foreach ($d in "rittoku-ime", "setsuna-ime") {
      $f = Join-Path $p.FullName "LocalCache\Roaming\$d\config.toml"
      if (Test-Path -LiteralPath $f) { [pscustomobject]@{ Name = "写し:$($p.Name):$d"; Path = $f } }
    }
  }
}

# [engine] の key の値（"…" か '…' の中身）。無ければ $null
function Get-TomlValue([string[]]$Lines, [string]$Key) {
  $want, $Key = Split-Key $Key
  $sec = ""
  foreach ($l in $Lines) {
    if ($l -match '^\s*\[([^\]]+)\]\s*$') { $sec = $Matches[1].Trim(); continue }
    if ($sec -eq $want -and $l -match ('^\s*' + [regex]::Escape($Key) + '\s*=\s*(["''])(.*)\1\s*$')) { return $Matches[2] }
  }
  $null
}

# [engine] の key の行を書き替える（無ければ [engine] のすぐ下に足す。$null なら行を消す）。ほかの行はそのまま
function Set-TomlValue([string[]]$Lines, [string]$Key, $Value) {
  $want, $Key = Split-Key $Key
  $out = New-Object System.Collections.Generic.List[string]
  $sec = ""; $done = $false; $engineAt = -1
  $line = if ($null -ne $Value) { "$Key = `"$($Value -replace '\\', '/')`"" } else { $null }
  foreach ($l in $Lines) {
    if ($l -match '^\s*\[([^\]]+)\]\s*$') { $sec = $Matches[1].Trim(); $out.Add($l); if ($sec -eq $want) { $engineAt = $out.Count }; continue }
    if ($sec -eq $want -and $l -match ('^\s*' + [regex]::Escape($Key) + '\s*=')) {
      if (-not $done -and $null -ne $line) { $out.Add($line) }
      $done = $true; continue
    }
    $out.Add($l)
  }
  if (-not $done -and $null -ne $line) {
    if ($engineAt -ge 0) { $out.Insert($engineAt, $line) } else { $out.Add(""); $out.Add("[$want]"); $out.Add($line) }
  }
  , $out.ToArray()
}

function Read-ConfigLines([string]$Path) { [IO.File]::ReadAllText($Path, [Text.Encoding]::UTF8) -split "`r?`n" }
function Write-ConfigLines([string]$Path, [string[]]$Lines) {
  $nl = if ([IO.File]::ReadAllText($Path) -match "`r`n") { "`r`n" } else { "`n" }
  # 別のファイルに書いてから替える（じかに書くと、途中で止まったときに設定が切れて残る）。Replace は、元のファイルの権限も引き継ぐ
  $tmp = "$Path.入れ替え中"
  try {
    [IO.File]::WriteAllText($tmp, ($Lines -join $nl), (New-Object Text.UTF8Encoding $false))
    [IO.File]::Replace($tmp, $Path, [NullString]::Value)
  } finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}

# いまの設定のモデルの道：@{ "rittoku-ime" = @{ model_manifest = "…"; analyzer_manifest = "…" }; … }
function Read-ModelConfig([string]$Roaming) {
  $r = [ordered]@{}
  foreach ($c in Get-ConfigFiles -Roaming $Roaming) {
    $lines = Read-ConfigLines $c.Path
    $v = [ordered]@{}
    foreach ($k in $script:PathKeys) { $v[$k] = Get-TomlValue -Lines $lines -Key $k }
    $r[$c.Name] = $v
  }
  $r
}

# 設定のモデルの道を書く。$Values は Read-ModelConfig の形（設定の名前ごと）か、全部の設定に同じ値を書く @{ key = 値 }
function Write-ModelConfig([string]$Roaming, $Values) {
  foreach ($c in Get-ConfigFiles -Roaming $Roaming) {
    $v = if ($Values.Contains($c.Name)) { $Values[$c.Name] } elseif ($Values.Contains($script:ModelKeys[0])) { $Values } else { $null }
    if ($null -eq $v) { continue }
    $lines = Read-ConfigLines $c.Path
    $was = $lines -join "`n"
    foreach ($k in $script:PathKeys) { if ($v.Contains($k)) { $lines = Set-TomlValue -Lines $lines -Key $k -Value $v[$k] } }
    if (($lines -join "`n") -cne $was) { Write-ConfigLines -Path $c.Path -Lines $lines }  # 同じなら書かない
  }
}

# 設定（config.toml）の丸ごとの控え（元の setsuna-ime の main を取り込んだ版は、新しい鍵を設定に書く。
# 前の版はその鍵を知らないと設定を丸ごと読めず、既定に落ちてモデルの道も無くなる。前の版へ戻すときは、入れる前の設定を置き直す）。
# $To の下に 設定の控え\<番号>.toml と 設定の控え\一覧.json（名前・元の道・控えのファイル）を書く。前の控えは消す
function Save-ConfigCopies([string]$Roaming, [string]$To) {
  $dir = Join-Path $To "設定の控え"
  if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
  New-Item -ItemType Directory -Force $dir | Out-Null
  $list = @()
  $i = 0
  foreach ($c in Get-ConfigFiles -Roaming $Roaming) {
    $i++
    $file = "$i.toml"
    Copy-Item -LiteralPath $c.Path (Join-Path $dir $file) -Force
    $list += [ordered]@{ name = $c.Name; path = $c.Path; file = $file }
  }
  [IO.File]::WriteAllText((Join-Path $dir "一覧.json"), (ConvertTo-Json -InputObject @($list) -Depth 3), (New-Object Text.UTF8Encoding $false))
  $i
}

function Test-SameFile([string]$A, [string]$B) {
  (Test-Path -LiteralPath $A -PathType Leaf) -and (Test-Path -LiteralPath $B -PathType Leaf) -and (Get-FileHash -LiteralPath $A).Hash -eq (Get-FileHash -LiteralPath $B).Hash
}
# Save-ConfigCopies の控えを元の道へ置き直す。置き直した数を返す（控えが無ければ 0）。
# 元の道が -Roaming の親の下（%APPDATA% と、Store 版のアプリの写しのある %LOCALAPPDATA%\Packages の親）にあるときだけ置き直す。
# 試しでは -Roaming が一時のフォルダーなので、本物の置き場へは書かない
function Restore-ConfigCopies([string]$Roaming, [string]$From) {
  $dir = Join-Path $From "設定の控え"
  $idx = Join-Path $dir "一覧.json"
  if (-not (Test-Path -LiteralPath $idx)) { return 0 }
  $base = Split-Path -Parent ([IO.Path]::GetFullPath($Roaming))
  $n = 0
  $errs = @()
  # PowerShell 5.1 の ConvertFrom-Json は、並びを1つの物として返す。変数に受けてから回す（@( … | ConvertFrom-Json) だと中がほどけず、
  # 設定が2つ以上（Claude アプリなどの写しがある PC）で止まり、部品だけ戻って core.txt が新しいままになっていた）
  $list = Get-Content -LiteralPath $idx -Raw -Encoding UTF8 | ConvertFrom-Json
  foreach ($e in $list) {
    $src = Join-Path $dir $e.file
    if (-not (Test-Path -LiteralPath $src)) { continue }
    $dest = [IO.Path]::GetFullPath($e.path)
    if (-not $dest.StartsWith($base, [StringComparison]::OrdinalIgnoreCase)) { continue }
    $parent = Split-Path -Parent $dest
    if (-not (Test-Path -LiteralPath $parent)) { continue }
    # もう同じなら書かない（ほかのアプリがつかんでいて書けないときに、替わっていない設定のせいで止まらない）
    # 1つがつかまれていても、残りは戻す
    try { if (-not (Test-SameFile $src $dest)) { Copy-Item -LiteralPath $src $dest -Force }; $n++ } catch { $errs += $_.Exception.Message }
  }
  if ($errs) { throw ($errs -join "・") }
  $n
}

# 始める前の状態の写し（作者の PC の写しで、戻す台本が半端に止まるのを見つけたあと）。入れ替え・戻すの途中で止まったら
# Restore-State で全部を元へ置き直し、「全部済むか、何も変わらないか」にする。写すのは、部品・版と指し先の小さなファイル・設定・data・
# 英日混在のモデル・「前の版」。学習と単語には、どちらの台本も触れない
$script:StateFiles = "版.txt", "部品.txt", "core.txt", "installed.toml"
# $Kind：「入れ替え」か「戻す」。$Version：これからなるバージョン。$NewParts：これから入れる部品（元へ戻すとき、元に無かった物を消す）
function Save-State([string]$Root, [string]$UserRoot, [string]$Roaming, [string]$To, [string]$Kind, [string]$Version, [string[]]$NewParts = @()) {
  New-Item -ItemType Directory -Force (Join-Path $To "root"), (Join-Path $To "user") | Out-Null
  foreach ($f in @(Get-InstalledParts -Root $Root) + $script:StateFiles + $NewParts | Where-Object { $_ } | Select-Object -Unique) {
    $src = Join-Path $Root $f
    if (Test-Path -LiteralPath $src -PathType Leaf) { Copy-Item -LiteralPath $src (Join-Path $To "root\$f") }
  }
  $uv = Join-Path $UserRoot "版.txt"
  if (Test-Path -LiteralPath $uv) { Copy-Item -LiteralPath $uv (Join-Path $To "user\版.txt") }
  foreach ($d in "data", $script:MixedDir, "前の版") {
    $src = Join-Path $Root $(if ($d -eq $script:MixedDir) { "models\$d" } else { $d })
    if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src (Join-Path $To $d) -Recurse }
  }
  $null = Save-ConfigCopies -Roaming $Roaming -To $To
  [IO.File]::WriteAllText((Join-Path $To "設定のモデル.json"), ((Read-ModelConfig -Roaming $Roaming) | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
  Set-Content -LiteralPath (Join-Path $To "種類.txt") -Value $Kind, $Version -Encoding UTF8
  Set-Content -LiteralPath (Join-Path $To "入れる部品.txt") -Value $NewParts -Encoding UTF8
  Set-Content -LiteralPath (Join-Path $To "そろった.txt") -Value "1" -Encoding UTF8
}
# 済んだ（か、元へ戻し終えた）ので、写しを捨てる。印を先に消す：印の残った写しは「途中で落ちた」と読まれ、次の回に元へ戻される
function Remove-State([string]$Path) {
  Remove-Item -LiteralPath (Join-Path $Path "そろった.txt") -Force -ErrorAction Stop
  Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction SilentlyContinue
}
# 入れ替えと「戻す」は、同時に1つだけ。取れなければ $null（2つ目が、動いている最中の1つ目を「落ちた跡」と読んで元へ戻し、新旧が混ざる）。
# プロセスが終われば、落ちても外れる。戻り値は、終わるまで変数に持っておく
function Enter-Alone([string]$Root) {
  $d = Join-Path $Root "入れる途中"
  New-Item -ItemType Directory -Force $d | Out-Null
  try { [IO.FileStream]::new((Join-Path $d "動いている.lock"), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 8, [IO.FileOptions]::DeleteOnClose) } catch [IO.IOException] { $null } catch [UnauthorizedAccessException] { $null }
}
# この置き場のエンジンを止める。次に打ったとき、その時点の exe で起きる（止めないと、替える前のエンジンが答え続ける）
$script:StopNothing = $false
function Stop-Engine([string]$Root, [string]$UserRoot) {
  if ($script:StopNothing) { return }
  Get-Process rittoku-ime-core -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Root*" -or $_.Path -like "$UserRoot*" } | ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch {} }
}
# 設定のモデル.json を Write-ModelConfig の形で読む。書いたときにあった鍵だけ（0.6 までの控えには部品の道が無い。無い鍵は替えない）
function Read-ModelJson([string]$Path) {
  $j = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
  $r = [ordered]@{}
  foreach ($n in $j.PSObject.Properties) {
    $v = [ordered]@{}
    foreach ($k in $script:PathKeys) { if ($n.Value.PSObject.Properties.Name -contains $k) { $v[$k] = $n.Value.$k } }
    $r[$n.Name] = $v
  }
  $r
}
# 前の回が途中で落ちていたら（電源が切れた・元へ戻すのにも失敗した）、始める前の形へ戻してから進む。戻したら、その回の種類（入れ替え・戻す）を返す。
# -PathsOnly：入れ替えの途中で落ちた回を直して、また入れるとき。設定は道だけを戻し、落ちたあとで変えた設定は残す
$script:FirstConfig = "落ちた回の前の設定"
function Resume-State([string]$Root, [string]$UserRoot, [string]$Roaming, [switch]$PathsOnly) {
  $did = ""
  $top = Join-Path $Root "入れる途中"
  $found = @(Get-ChildItem -LiteralPath $top -Directory -Filter "始める前-*" -ErrorAction SilentlyContinue | Sort-Object Name)
  $ready = @($found | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName "そろった.txt") })
  # いまのバージョンが、写しの「前」でも「これから」でもなければ、そのあとで別に入れ直してある。古い写しで戻さない
  $stale = @($ready | Where-Object {
    $cur = Get-InstalledVersion -Root $Root
    $kind = @(Get-Content -LiteralPath (Join-Path $_.FullName "種類.txt") -Encoding UTF8)
    $cur -match '^\d' -and $cur -ne $kind[1] -and $cur -ne (Get-InstalledVersion -Root (Join-Path $_.FullName "root"))
  })
  foreach ($r in $stale) { Remove-State $r.FullName }
  $ready = @($ready | Where-Object { $_ -notin $stale })
  if ($ready) {
    $did = @(Get-Content -LiteralPath (Join-Path $ready[0].FullName "種類.txt") -Encoding UTF8)[0]
    Say "前の回が途中で止まっていたので、始める前の形へ戻してから進みます"
    # 落ちたあとで替えた設定も残るように、先に控えを取る
    $null = Save-UserData -Root $UserRoot -Roaming $Roaming -Name "$(Get-Date -Format 'yyyyMMdd-HHmmss')-途中から"
    # 落ちたあとで設定が替わっていても、「前の版」には、落ちた回を始める前の設定を残す（新しい版が書いた鍵を、前の版は読めない）。
    # また落ちてここへ戻ったときは、いちばん初めの物のまま
    if ($PathsOnly -and $did -eq "入れ替え") {
      $src = Join-Path $ready[0].FullName "設定の控え"
      $dst = Join-Path $top $script:FirstConfig
      Remove-Item -LiteralPath "$dst.写しかけ" -Recurse -Force -ErrorAction SilentlyContinue
      # 部品を替え始める前に落ちたのなら、そのあとの設定は前の版が書いた物なので、いまの設定のほうを残す
      $touched = Test-Path -LiteralPath (Join-Path $ready[0].FullName "替え始めた.txt")
      if ($touched -and (Test-Path -LiteralPath $src) -and -not (Test-Path -LiteralPath $dst)) { Copy-Item -LiteralPath $src "$dst.写しかけ" -Recurse -Force; Rename-Item -LiteralPath "$dst.写しかけ" -NewName $script:FirstConfig }
    }
    # 2つ以上あれば、古いほうが元の形
    Restore-State -Root $Root -UserRoot $UserRoot -Roaming $Roaming -From $ready[0].FullName -PathsOnly:($PathsOnly -and $did -eq "入れ替え")
    foreach ($r in $ready) { Remove-State $r.FullName }
  }
  foreach ($d in $found) { Remove-Item -LiteralPath $d.FullName -Recurse -Force -ErrorAction SilentlyContinue }
  Get-ChildItem -LiteralPath $top -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -like "戻す前-*" -or $_.Name -eq "前の版-移す" } |
    ForEach-Object { Remove-Item -LiteralPath $_.FullName -Recurse -Force -ErrorAction SilentlyContinue }
  # 直す回でなければ、残っていても古い物なので使わない
  if ($did -ne "入れ替え" -or -not $PathsOnly) { Remove-Item -LiteralPath (Join-Path $top $script:FirstConfig) -Recurse -Force -ErrorAction SilentlyContinue }
  Remove-Item -LiteralPath (Join-Path $top "$script:FirstConfig.写しかけ") -Recurse -Force -ErrorAction SilentlyContinue
  foreach ($d in "前の版.写しかけ", "data.写しかけ") { Remove-Item -LiteralPath (Join-Path $Root $d) -Recurse -Force -ErrorAction SilentlyContinue }
  $did
}
# 1つでつまずいても残りは戻し、最後にまとめて投げる
function Restore-State([string]$Root, [string]$UserRoot, [string]$Roaming, [string]$From, [switch]$PathsOnly) {
  Stop-Engine -Root $Root -UserRoot $UserRoot
  $NewParts = @(Get-Content -LiteralPath (Join-Path $From "入れる部品.txt") -Encoding UTF8 -ErrorAction SilentlyContinue)
  $errs = @()
  if (-not (Test-Path -LiteralPath (Join-Path $From "そろった.txt"))) { throw "始める前の写しがそろっていません" }
  $saved = @(Get-ChildItem -LiteralPath (Join-Path $From "root") -File | ForEach-Object { $_.Name })
  $parts = @($saved | Where-Object { $_ -notin $script:StateFiles })
  if ($parts) { try { $null = Install-Parts -From (Join-Path $From "root") -Root $Root -Parts $parts } catch { $errs += $_.Exception.Message } }
  foreach ($p in $NewParts | Where-Object { $_ -and $_ -notin $parts }) { Remove-Item -LiteralPath (Join-Path $Root $p) -Force -ErrorAction SilentlyContinue }
  foreach ($d in "data", $script:MixedDir, "前の版") {
    $src = Join-Path $From $d
    $dst = Join-Path $Root $(if ($d -eq $script:MixedDir) { "models\$d" } else { $d })
    try {
      if (Test-SameTree $src $dst) { continue }
      if (Test-Path -LiteralPath $dst) { Remove-Item -LiteralPath $dst -Recurse -Force }
      if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src $dst -Recurse }
    } catch { $errs += $_.Exception.Message }
  }
  try {
    if ($PathsOnly) { Write-ModelConfig -Roaming $Roaming -Values (Read-ModelJson (Join-Path $From "設定のモデル.json")) }
    else { $null = Restore-ConfigCopies -Roaming $Roaming -From $From }
  } catch { $errs += $_.Exception.Message }
  foreach ($f in $script:StateFiles) { try {
    if ($saved -contains $f) { if (-not (Test-SameFile (Join-Path $From "root\$f") (Join-Path $Root $f))) { Copy-Item -LiteralPath (Join-Path $From "root\$f") (Join-Path $Root $f) -Force } }
    else { Remove-Item -LiteralPath (Join-Path $Root $f) -Force -ErrorAction SilentlyContinue }
  } catch { $errs += $_.Exception.Message } }
  try {
    # core.txt は、アプリの箱（AppContainer）の中のシムも読む。指す本体が消えていれば置き直す
    if ($saved -contains "core.txt") {
      Grant-AppContainerRead (Join-Path $Root "core.txt")
      if (-not (Test-Path -LiteralPath (Join-Path $Root (Get-CoreName -Root $Root)))) { $null = Publish-Core -Root $Root }
    }
    $uv = Join-Path $From "user\版.txt"
    if (Test-Path -LiteralPath $uv) { Copy-Item -LiteralPath $uv (Join-Path $UserRoot "版.txt") -Force }
    else { Remove-Item -LiteralPath (Join-Path $UserRoot "版.txt") -Force -ErrorAction SilentlyContinue }
  } catch { $errs += $_.Exception.Message }
  Stop-Engine -Root $Root -UserRoot $UserRoot
  if ($errs) { throw ($errs -join "・") }
}
function Test-SameTree([string]$A, [string]$B) {
  if (-not (Test-Path -LiteralPath $A) -or -not (Test-Path -LiteralPath $B)) { return -not (Test-Path -LiteralPath $A) -and -not (Test-Path -LiteralPath $B) }
  $list = { param($d) $n = (Get-Item -LiteralPath $d -Force).FullName.Length; (Get-ChildItem -LiteralPath $d -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($n) + "|" + (Get-FileHash -LiteralPath $_.FullName).Hash } | Sort-Object) -join "`n" }
  (& $list $A) -eq (& $list $B)
}

# 部品の一覧.json の config（models からの道）を、置き場の道にして返す。一覧に config が無ければ $null
function Get-ListModelConfig([string]$List, [string]$Root) {
  if (-not (Test-Path -LiteralPath $List)) { return $null }
  $cfg = (Get-Content -LiteralPath $List -Raw -Encoding UTF8 | ConvertFrom-Json).config
  if (-not $cfg) { return $null }
  $v = [ordered]@{}
  foreach ($k in $script:ModelKeys) { if ($cfg.$k) { $v[$k] = (Join-Path (Join-Path $Root "models") ($cfg.$k -replace '/', '\')) } }
  # 部品の道（0.7.0 から。部品が Program Files へ移ったので、設定もそこを指す）。一覧に書いたときだけ（前の版の一覧には無い）
  if ($cfg."lexicon.file") {
    $v["engine_exe"] = Join-Path $Root "rittoku-ime-core.exe"
    # ort_dylib は 0.8.0-beta.2 から書かない（ONNX Runtime を配らない。エンジンは zenz があるときだけ探す）
    $v["frontend.mixed_model"] = Join-Path $Root "models\$script:MixedDir"
    $v["lexicon.file"] = Join-Path (Join-Path $Root "models") ($cfg."lexicon.file" -replace '/', '\')
  }
  $v
}

# 管理者として動くアプリの IME が読む部品の一覧（元の setsuna-ime の install.ps1 と同じ installed.toml。管理者だけが書ける置き場に置く。
# 管理者のアプリでは、config.toml の道ではなく、ここの道を使う）
function Write-InstalledToml([string]$Root, $Cfg) {
  $q = { param($x) '"' + ($x -replace '\\', '/').Replace('"', '\"') + '"' }
  $lines = @("# Rittoku IME のインストーラーが書いた：管理者として動くアプリの IME が動かす・読むもの", "[engine]")
  foreach ($k in "model_manifest", "analyzer_manifest", "corrector_manifest", "engine_exe") { if ($Cfg[$k]) { $lines += "$k = $(& $q $Cfg[$k])" } }
  $lines += "[frontend]"
  if ($Cfg["frontend.mixed_model"]) { $lines += "mixed_model = $(& $q $Cfg['frontend.mixed_model'])" }
  if ($Cfg["lexicon.file"]) { $lines += @("[lexicon]", "file = $(& $q $Cfg['lexicon.file'])") }
  [IO.File]::WriteAllText((Join-Path $Root "installed.toml"), (($lines -join "`r`n") + "`r`n"), (New-Object Text.UTF8Encoding $false))
}

# 0.7.0 から部品を置く所（管理者だけが書ける）。作者のもの（学習・設定・控え・作品の知らせ）は %LOCALAPPDATA%\rittoku-ime のまま
function Get-MachineRoot { Join-Path $env:ProgramFiles "rittoku-ime" }

# シム（元の setsuna-ime 0.3.0 の crates/tsf-shim）：
# 登録するのはシム。シムは隣の core.txt が指す本体（rittoku_ime_tsf_<SHA-256 の頭 12 桁>.dll）を読み、core.txt が替わると、
# 開いているアプリの中でも、変換の途中でないときに新しい本体へ差し替える
$script:ShimName = "rittoku_ime_tsf_shim.dll"
# 確かめの道具は元の名前のまま置く。シムは、名前が setsuna-tsf-check で始まる exe の中でだけ、core.txt の代わりに確かめる本体を読む
# （crates/tsf-shim の core_override）。0.7.0〜0.7.4 は rittoku-ime-tsf-check.exe と改名していて、確かめがいつも古い本体を読み、落ちていた
$script:CheckName = "setsuna-tsf-check.exe"
$script:OldCheckName = "rittoku-ime-tsf-check.exe"
$script:CorePattern = '^rittoku_ime_tsf_[0-9a-f]{12}\.dll$'

function Grant-AppContainerRead([string]$Path) {
  & icacls $Path /grant "*S-1-15-2-1:(RX)" "*S-1-15-2-2:(RX)" | Out-Null
}

# 本体（rittoku_ime_tsf.dll）を中身の名前で置き、その名前を返す（もうあれば置かない。アプリが持っているかもしれないので上書きしない）
function Publish-Core([string]$Root) {
  $src = Join-Path $Root "rittoku_ime_tsf.dll"
  if (-not (Test-Path -LiteralPath $src)) { return $null }
  $hash = (Get-FileHash -LiteralPath $src -Algorithm SHA256).Hash.ToLower().Substring(0, 12)
  $name = "rittoku_ime_tsf_$hash.dll"
  $dst = Join-Path $Root $name
  if (-not (Test-Path -LiteralPath $dst)) {
    $tmp = "$dst.置く途中"
    Copy-Item -LiteralPath $src $tmp -Force
    Move-Item -LiteralPath $tmp $dst
    Grant-AppContainerRead $dst
  }
  $name
}

# 半分だけ入っているか：core.txt が、置いてある本体（rittoku_ime_tsf.dll）と違う本体を指している。新しい本体が起きず、打つ側だけ前のまま
# 残ったときの形。シムの無い前の版（core.txt が無い）は半分とは見ない
function Test-HalfInstalled([string]$Root) {
  $src = Join-Path $Root "rittoku_ime_tsf.dll"
  $core = Get-CoreName -Root $Root
  if (-not $core -or -not (Test-Path -LiteralPath $src)) { return $false }
  return $core -ne "rittoku_ime_tsf_$((Get-FileHash -LiteralPath $src -Algorithm SHA256).Hash.ToLower().Substring(0, 12)).dll"
}

function Get-CoreName([string]$Root) {
  $f = Join-Path $Root "core.txt"
  if (Test-Path -LiteralPath $f) { (Get-Content -LiteralPath $f -Raw -Encoding UTF8).Trim() } else { $null }
}

# core.txt を書く（別のファイルに書いてから入れ替える。シムが書きかけを読まないように）
function Set-CoreName([string]$Root, [string]$Name) {
  $f = Join-Path $Root "core.txt"
  if ((Get-CoreName -Root $Root) -eq $Name) { return }
  $tmp = Join-Path $Root "core.txt.new"
  [IO.File]::WriteAllText($tmp, $Name, (New-Object Text.UTF8Encoding $false))
  Grant-AppContainerRead $tmp
  Move-Item -LiteralPath $tmp $f -Force
}

# 登録したシムを通して、本体 $Name が起きるかを別のプロセスで確かめる（元の setsuna-tsf-check。登録が要る。1分で打ち切る）
function Test-CoreComesUp([string]$Root, [string]$Name) {
  $check = Join-Path $Root $script:CheckName
  if (-not (Test-Path -LiteralPath $check)) { return $false }
  # 確かめの出力（落ちたわけ・シムと本体の記録の終わり）を 本体の確かめ.txt に残す（0.7.3 で落ちたわけが残っていなかった）。字は書かれない
  $log = Join-Path $Root "本体の確かめ.txt"
  # PC が混んでいると良い本体も落ちることがあるので、落ちたら少し待ってもう1回だけ確かめる（入れ直し）。1回目の出力は 本体の確かめ_1回目.txt に残す
  foreach ($n in 1, 2) {
    $p = Start-Process -FilePath $check -ArgumentList $Name -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $null = $p.Handle
    if (-not $p.WaitForExit(60000)) { try { $p.Kill() } catch {}; Add-Content -LiteralPath $log -Value "（1分で打ち切った）" -Encoding UTF8; return $false }
    if ($p.ExitCode -eq 0) { return $true }
    if ($n -eq 1) { Copy-Item -LiteralPath $log (Join-Path $Root "本体の確かめ_1回目.txt") -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 3 }
  }
  $false
}

# 本体を中身の名前で置き、core.txt をそれへ向ける。シムが登録されていれば、先に確かめて、起きなければ core.txt を替えない。
# 返す値：名前（向けた）／$null（確かめが通らず前のまま）
function Update-Core([string]$Root, [switch]$NoCheck) {
  $name = Publish-Core -Root $Root
  if (-not $name) { return $null }
  if ((Get-CoreName -Root $Root) -eq $name) { return $name }
  $shim = Join-Path $Root $script:ShimName
  if (-not $NoCheck -and (Test-Registered -Dll $shim) -and -not (Test-CoreComesUp -Root $Root -Name $name)) { return $null }
  Set-CoreName -Root $Root -Name $name
  $name
}

function Test-Registered([string]$Dll) {
  # 読むだけ。HKEY_CLASSES_ROOT の CLSID の InprocServer32 が、この DLL を指しているか
  try {
    $v = (Get-ItemProperty -LiteralPath "Registry::HKEY_CLASSES_ROOT\CLSID\$script:Clsid\InprocServer32" -ErrorAction Stop).'(default)'
    return [IO.Path]::GetFullPath($v) -ieq [IO.Path]::GetFullPath($Dll)
  } catch { return $false }
}

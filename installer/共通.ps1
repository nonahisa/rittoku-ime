# Rittoku IME のインストーラーの台本が共に使う関数（入れ替え・前の版へ戻す・外す・部品を取る）。単独では動かさない
$ErrorActionPreference = "Stop"
function Say($s) { Write-Host $s }

# IME の CLSID（元の setsuna-ime から変えていない。`crates/tsf/src/globals.rs`）
$script:Clsid = "{C3F4DFA2-6E28-4AA0-9DAA-407B575EF52D}"
# 部品ではない、作者のもの・入れ替えで作るもの（控え・前の版の対象から外す、または控えだけ取る）
$script:NotParts = @("models", "控え", "前の版", "入れる途中", "更新")

function Assert-RealShell {
  # Store 版のアプリ（Claude アプリなど）の中から動かすと、%LOCALAPPDATA% への書き込みがアプリの写しへ入る（これで写しにだけ入った）
  Add-Type -Namespace RittokuSetup -Name Pkg -MemberDefinition '[DllImport("kernel32.dll")] public static extern int GetCurrentPackageFullName(ref uint len, System.Text.StringBuilder name);' -ErrorAction SilentlyContinue
  $len = [uint32]0
  if ([RittokuSetup.Pkg]::GetCurrentPackageFullName([ref]$len, $null) -eq 122) {
    Say "Store 版のアプリの中で動いています。インストーラーをエクスプローラーから開き直してください。"; exit 3
  }
  $probe = Join-Path $env:LOCALAPPDATA ("rittoku-probe-" + $PID)
  New-Item -ItemType Directory $probe -Force | Out-Null
  $inCopy = [bool](Get-ChildItem (Join-Path $env:LOCALAPPDATA "Packages") -Directory -ErrorAction SilentlyContinue | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName ("LocalCache\Local\" + (Split-Path -Leaf $probe))) } | Select-Object -First 1)
  Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
  if ($inCopy) { Say "書き込みがアプリの写しへ入ります（本物の置き場に入りません）。インストーラーをエクスプローラーから開き直してください。"; exit 3 }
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
  if (Test-Path -LiteralPath $f) { (Get-Content -LiteralPath $f -Encoding UTF8 | Select-Object -First 1).Trim() } else { "前の入れ方" }
}

function Get-InstalledParts([string]$Root) {
  $f = Join-Path $Root "部品.txt"
  if (Test-Path -LiteralPath $f) { @(Get-Content -LiteralPath $f -Encoding UTF8 | Where-Object { $_.Trim() }) }
  else { @(Get-ChildItem -LiteralPath $Root -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '^rittoku[-_].*\.(exe|dll)$' -or $_.Name -eq "onnxruntime.dll" } | ForEach-Object { $_.Name }) }
}

# 作者のデータの控え。設定の置き場（Roaming）の setsuna-ime・rittoku-ime の設定と記録（記録の .log は除く）と、
# エンジンの置き場の、部品・モデル・控えではないもの全部。新しい5つを残す
function Save-UserData([string]$Root, [string]$Roaming, [string]$Name) {
  $dst = Join-Path $Root "控え\$Name"
  New-Item -ItemType Directory -Force $dst | Out-Null
  foreach ($d in "setsuna-ime", "rittoku-ime") {
    $src = Join-Path $Roaming $d
    if (-not (Test-Path -LiteralPath $src)) { continue }
    $to = Join-Path $dst "設定\$d"
    New-Item -ItemType Directory -Force $to | Out-Null
    Get-ChildItem -LiteralPath $src -File | Where-Object { $_.Extension -ne ".log" -and $_.Name -notmatch '\.log\.\d+$' } | ForEach-Object { Copy-Item -LiteralPath $_.FullName (Join-Path $to $_.Name) }
  }
  $parts = Get-InstalledParts -Root $Root
  $to = Join-Path $dst "エンジンの置き場"
  New-Item -ItemType Directory -Force $to | Out-Null
  Get-ChildItem -LiteralPath $Root -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -notin $script:NotParts -and $_.Name -notin $parts -and $_.Name -notmatch '\.old-' -and $_.Name -notin "版.txt", "部品.txt", "core.txt" -and $_.Extension -ne ".ps1" -and $_.Name -notlike "*.WebView2" -and $_.Name -notmatch $script:CorePattern
  } | ForEach-Object {
    # 設定のアプリの WebView2 の置き場（作者のものではない、使っている間は鍵がかかる）は写さない。ほかで使われていて写せないファイルは飛ばして続ける（設定のアプリが開いていて入れ替えが止まった）
    try { Copy-Item -LiteralPath $_.FullName (Join-Path $to $_.Name) -Recurse -ErrorAction Stop } catch { Say "    写せなかったもの（使われている）：$($_.Exception.Message)" }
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
        try { Copy-Item -LiteralPath $v $to -Recurse -ErrorAction Stop } catch { Say "    写せなかったもの（使われている）：$($_.Exception.Message)" }
        break
      }
    }
  }
  Get-ChildItem -LiteralPath (Join-Path $Root "控え") -Directory | Sort-Object Name -Descending | Select-Object -Skip 5 | ForEach-Object { Remove-Item -LiteralPath $_.FullName -Recurse -Force }
  $dst
}

function Save-PreviousVersion([string]$Root, [string]$Version, [string]$To = "") {
  $parts = Get-InstalledParts -Root $Root | Where-Object { Test-Path -LiteralPath (Join-Path $Root $_) }
  if (-not $parts) { return }
  $prev = if ($To) { $To } else { Join-Path $Root "前の版" }
  if (Test-Path -LiteralPath $prev) { Remove-Item -LiteralPath $prev -Recurse -Force }
  New-Item -ItemType Directory -Force $prev | Out-Null
  foreach ($p in $parts) { Copy-Item -LiteralPath (Join-Path $Root $p) (Join-Path $prev $p) }
  Set-Content -LiteralPath (Join-Path $prev "版.txt") -Value $Version -Encoding UTF8
  Set-Content -LiteralPath (Join-Path $prev "部品.txt") -Value $parts -Encoding UTF8
}

# 替わった部品だけを置く。動いている（読み込まれた）ものは名前を変えて脇へよけてから。替えた部品の名前を返す
function Install-Parts([string]$From, [string]$Root, [string[]]$Parts) {
  $changed = @()
  $stamp = Get-Date -Format "yyyyMMdd-HHmmss-fff"
  foreach ($p in $Parts) {
    $src = Join-Path $From $p
    $dst = Join-Path $Root $p
    if ((Test-Path -LiteralPath $dst) -and (Get-FileHash -LiteralPath $src).Hash -eq (Get-FileHash -LiteralPath $dst).Hash) { continue }
    if (Test-Path -LiteralPath $dst) {
      $aside = [IO.Path]::GetFileNameWithoutExtension($p) + ".old-$stamp" + [IO.Path]::GetExtension($p)
      Rename-Item -LiteralPath $dst -NewName $aside
    }
    Copy-Item -LiteralPath $src $dst
    if ($p -like "*.dll") {
      # Store 版のアプリ（AppContainer）からも読めるように
      & icacls $dst /grant "*S-1-15-2-1:(RX)" "*S-1-15-2-2:(RX)" | Out-Null
    }
    $changed += $p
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
  [IO.File]::WriteAllText($Path, ($Lines -join $nl), (New-Object Text.UTF8Encoding $false))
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
    foreach ($k in $script:PathKeys) { if ($v.Contains($k)) { $lines = Set-TomlValue -Lines $lines -Key $k -Value $v[$k] } }
    Write-ConfigLines -Path $c.Path -Lines $lines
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

# Save-ConfigCopies の控えを元の道へ置き直す。置き直した数を返す（控えが無ければ 0）。
# 元の道が -Roaming の親の下（%APPDATA% と、Store 版のアプリの写しのある %LOCALAPPDATA%\Packages の親）にあるときだけ置き直す。
# 試しでは -Roaming が一時のフォルダーなので、本物の置き場へは書かない
function Restore-ConfigCopies([string]$Roaming, [string]$From) {
  $dir = Join-Path $From "設定の控え"
  $idx = Join-Path $dir "一覧.json"
  if (-not (Test-Path -LiteralPath $idx)) { return 0 }
  $base = Split-Path -Parent ([IO.Path]::GetFullPath($Roaming))
  $n = 0
  foreach ($e in @(Get-Content -LiteralPath $idx -Raw -Encoding UTF8 | ConvertFrom-Json)) {
    $src = Join-Path $dir $e.file
    if (-not (Test-Path -LiteralPath $src)) { continue }
    $dest = [IO.Path]::GetFullPath($e.path)
    if (-not $dest.StartsWith($base, [StringComparison]::OrdinalIgnoreCase)) { continue }
    $parent = Split-Path -Parent $dest
    if (-not (Test-Path -LiteralPath $parent)) { continue }
    Copy-Item -LiteralPath $src $dest -Force
    $n++
  }
  $n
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
  $p = Start-Process -FilePath $check -ArgumentList $Name -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError "$log.err"
  $null = $p.Handle
  if (-not $p.WaitForExit(60000)) { try { $p.Kill() } catch {}; Add-Content -LiteralPath $log -Value "（1分で打ち切った）" -Encoding UTF8; return $false }
  $p.ExitCode -eq 0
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

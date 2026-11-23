# 使い方：powershell -ExecutionPolicy Bypass -File installer\組む.ps1 [-Engine <engine のフォルダー>] [-Frontend <frontend のフォルダー>]
# 配る exe・dll を組む。組んだ PC の道（ホームのフォルダーと組む所）は、exe・dll の中では ~ と . に置き替える（--remap-path-prefix）。
# 置き替えないと、crate の道（ホーム\.cargo\registry\…）や組む所の道が、パニックの知らせの字として exe・dll に残る。
# 組んだ物は、ふつうの target\release（CARGO_TARGET_DIR を決めていればそこ）。出す.ps1 の -Frontend・-Engine はそこを見る。
# フロントエンドは、配る物に入る部品だけを組む（TSF の DLL・シム・シムの確かめ・設定のアプリ）。
param(
  [string]$Engine = (Join-Path (Split-Path -Parent $PSScriptRoot) "engine"),
  [string]$Frontend = (Join-Path (Split-Path -Parent $PSScriptRoot) "frontend")
)
$ErrorActionPreference = "Stop"
$home_ = [Environment]::GetFolderPath("UserProfile")
$cargo = (Get-Command cargo -ErrorAction Stop).Source
$jobs = @(
  @{ Dir = (Resolve-Path $Frontend).Path; Pkgs = @("setsuna-tsf", "setsuna-tsf-shim", "setsuna-settings") },
  @{ Dir = (Resolve-Path $Engine).Path; Pkgs = @() }
)
$before = $env:RUSTFLAGS
try {
  foreach ($j in $jobs) {
    # あとに書いた置き替えが先に当たる（組む所はホームの下にあることが多いので、組む所をあとに）。
    # エンジンはフロントエンドの crate も組むので、両方の置き場を frontend・engine に置き替える
    $env:RUSTFLAGS = "--remap-path-prefix=$home_=~ --remap-path-prefix=$($jobs[0].Dir)=frontend --remap-path-prefix=$($jobs[1].Dir)=engine"
    $a = @("build", "--release", "--manifest-path", (Join-Path $j.Dir "Cargo.toml"))
    foreach ($p in $j.Pkgs) { $a += @("-p", $p) }
    Write-Host "組む：$($j.Dir)"
    & $cargo @a
    if ($LASTEXITCODE -ne 0) { throw "組めなかった：$($j.Dir)" }
  }
} finally {
  $env:RUSTFLAGS = $before
}
Write-Host "組めた"

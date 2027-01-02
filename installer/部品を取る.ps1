# Rittoku IME：モデルと辞書を、版を固めた一覧（部品の一覧.json）から取る。インストーラーが入れたあとに動かす。管理者は要らない。
# もうあって SHA-256 が合うものは取らない（入れ替えのたびに 500MB を取り直さない）。取ったものは一時の名前で置き、照らして合ったら名前を替える。
# 合わなければ止める（置かない）。取ったものの道を <Root>\models\取った物.txt に書く（外すときに、それだけを消す）。
# 送るのは一覧の URL への GET だけ（作品・学習・設定・機械の名前は送らない）。
# 終わりの値：0 済み／1 取れない・照らして合わない／3 アプリの写しの中で動いている
param(
  [string]$Root = (Join-Path $env:ProgramFiles "rittoku-ime"),
  # 前の置き場のモデル（0.7.0 で Program Files へ移るとき、同じ SHA-256 のものは取らずに写す）
  [string]$CopyFrom = (Join-Path $env:LOCALAPPDATA "rittoku-ime\models"),
  [string]$List = (Join-Path $PSScriptRoot "部品の一覧.json"),
  [string]$Roaming = $env:APPDATA,
  [switch]$Trial,
  # 試し：URL の頭をこれに替える（手元の http://127.0.0.1:… から取る）
  [string]$BaseUrl = ""
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "共通.ps1")
if ($Trial) { Assert-TrialPlaces -Root $Root -Roaming $Roaming; if ($CopyFrom) { Assert-TrialPlaces -Root $CopyFrom -Roaming $Roaming } } else { Assert-RealShell }
# TLS 1.2 と、使える Windows では 1.3 も（1.2 に固めない）
$tls = [Net.SecurityProtocolType]::Tls12
try { $tls = $tls -bor [Net.SecurityProtocolType]::Tls13 } catch {}
[Net.ServicePointManager]::SecurityProtocol = $tls

$items = (Get-Content -LiteralPath $List -Raw -Encoding UTF8 | ConvertFrom-Json).items
$models = Join-Path $Root "models"
New-Item -ItemType Directory -Force $models | Out-Null
$gotList = Join-Path $models "取った物.txt"
$got = @(if (Test-Path -LiteralPath $gotList) { Get-Content -LiteralPath $gotList -Encoding UTF8 | Where-Object { $_.Trim() } })
$total = ($items | Measure-Object bytes -Sum).Sum
Say ("変換モデルと辞書を確認しています（{0} 個、合計 {1:N0} MB）" -f $items.Count, ($total / 1MB))
$n = 0
foreach ($i in $items) {
  $n++
  $dst = Join-Path $models ($i.to -replace '/', '\')
  $rel = $i.to -replace '/', '\'
  if ((Test-Path -LiteralPath $dst) -and (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash -ieq $i.sha256) {
    # 一覧と同じもの（取り直せるもの）なので、外すときに消してよいものとして書く
    if ($got -notcontains $rel) { $got += $rel }
    Say "  $n. $($i.name)：ダウンロード済みです"; continue
  }
  New-Item -ItemType Directory -Force (Split-Path -Parent $dst) | Out-Null
  $old = if ($CopyFrom) { Join-Path $CopyFrom $rel } else { "" }
  if ($old -and (Test-Path -LiteralPath $old) -and (Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash -ieq $i.sha256) {
    $tmp = "$dst.写している途中"
    Copy-Item -LiteralPath $old $tmp -Force
    if ((Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash -ieq $i.sha256) {
      if (Test-Path -LiteralPath $dst) { Remove-Item -LiteralPath $dst -Force }
      Rename-Item -LiteralPath $tmp -NewName (Split-Path -Leaf $dst)
      if ($got -notcontains $rel) { $got += $rel }
      Say "  $n. $($i.name)：以前の保存先からコピーしました"; continue
    }
    Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
  }
  $url = if ($BaseUrl) { $BaseUrl.TrimEnd('/') + '/' + $i.name } else { $i.url }
  $tmp = "$dst.取っている途中"
  Say ("  $n. $($i.name)：ダウンロードしています（{0:N1} MB）" -f ($i.bytes / 1MB))
  try { Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing -UserAgent "rittoku-ime-setup" }
  catch { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue; Say "  ダウンロードできませんでした：$($i.name)。インターネット接続を確認してから、インストーラーをもう一度開いてください"; exit 1 }
  $h = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash
  if ($h -ine $i.sha256 -or (Get-Item -LiteralPath $tmp).Length -ne $i.bytes) {
    Remove-Item -LiteralPath $tmp -Force
    Say "  ダウンロードしたファイルの内容が正しくないため、保存しませんでした（SHA-256 の不一致）：$($i.name)。しばらく待ってから、インストーラーをもう一度開いてください"; exit 1
  }
  if (Test-Path -LiteralPath $dst) { Remove-Item -LiteralPath $dst -Force }
  Rename-Item -LiteralPath $tmp -NewName (Split-Path -Leaf $dst)
  if ($got -notcontains $rel) { $got += $rel }
}
Set-Content -LiteralPath $gotList -Value $got -Encoding UTF8
Say "変換モデルと辞書の準備が完了しました"
exit 0

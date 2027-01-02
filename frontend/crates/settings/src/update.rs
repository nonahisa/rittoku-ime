//! Rittoku IME：更新の確かめと知らせ（全製品共通の決まり：統合の）。
//!
//! - 新しい版の出どころは、配る置き場（GitHub の公開リポジトリ。既定は nonahisa/rittoku-ime）の Release のいちばん新しい版だけ。
//!   ベータは prerelease で出すので、`/releases/latest`（prerelease を返さない）ではなく一覧から版の数でいちばん新しいものを選ぶ。
//!   `更新.json` の `repository` を空の字にすると何も送らない
//! - Release に添えた更新の札 `update.json` を取り、その SHA-256 が Release ノートの末尾の `SHA-256：…` と同じかを照らす
//! - 札の Ed25519 の署名（Release に添えた `update.json.sig`、16進 128 字）を、下に埋めた公開鍵で照らす。無い・合わなければ止める
//!   （(b)：ベータの最初の版から署名する。秘密の側は作者の PC だけ）
//! - 確かめるのは、設定のアプリを開いたとき（前の確かめから1日たっていれば）と、作者が［更新確認］を押したときだけ。
//!   送るのは GitHub への GET だけ（作品・学習・設定・機械の名前は送らない）。設定で切れる
//! - 入れ替えは作者が［今すぐインストール］を押したときだけ。インストーラーを取ってきて SHA-256 と大きさを照らし、合えば動かす
//! - 落ちたら（つながらない・形が違う）決めつけずに、次の確かめまで黙る。作者が押したときだけ、理由を1行と次の一手を出す
//!
//! 置き場：エンジンの置き場（`ime_dirs()` の先。試しは `RITTOKU_STATE_DIR`）の `更新.json`（設定と、前の確かめ・飛ばす版）と
//! `更新\<版>\`（取ってきたインストーラー）。入れてある版は、インストーラーが書く `版.txt`。
//! 試し：`RITTOKU_UPDATE_API` で GitHub の API の頭を替えられる（手元の http://127.0.0.1:…）

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PRODUCT: &str = "rittoku-ime";
const PLATFORM: &str = "windows-x64";
const DAY_SECS: u64 = 24 * 60 * 60;
/// 配る置き場の既定
const DEFAULT_REPOSITORY: &str = "nonahisa/rittoku-ime";

/// 更新の札に署名した鍵の公開の側（16進 64 字）。秘密の側は作者の PC だけにある（リポジトリ・配る物に入れない）
#[cfg(not(any(test, feature = "update-test-key")))]
const UPDATE_PUBLIC_KEY: &str = "309a50fc20ad48a2239aa53d0e8eedec754b11ee4970479d93640db91d7c6a44";
/// 試しの鍵：種を 32 バイトの 7 にした Ed25519 の公開の側（試しの台本 が同じ種で署名する）。
/// 配る組みには入らない（`update-test-key` は試しの組みだけ。関所がこの字の無いことを見る）
#[cfg(any(test, feature = "update-test-key"))]
const UPDATE_PUBLIC_KEY: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";

fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    let s = s.trim().trim_start_matches('\u{feff}').trim();
    (s.len() % 2 == 0 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect())
}

/// 札のバイトそのものへの署名（`update.json.sig` の中身）を、公開鍵で照らす
pub fn verify_card(card: &[u8], sig_text: &str, public_key_hex: &str) -> Result<(), String> {
    let sig = hex_bytes(sig_text).filter(|s| s.len() == 64).ok_or("更新の情報の署名の形式を確認できません。インストールを中止しました")?;
    let key = hex_bytes(public_key_hex).filter(|k| k.len() == 32).ok_or("署名の検証に使う鍵を読み込めません")?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(card, &sig)
        .map_err(|_| "更新の情報の署名が一致しません。インストールを中止しました".to_string())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent("rittoku-ime-settings")
        .build()
        .into()
}

/// `0.4.0` か `0.8.0-beta.1` の形の版を、比べられる数の並びに（`v` は外す）。読めなければ None。
/// ベータは同じ数の正式の版より古い（0.8.0-beta.2 ＜ 0.8.0）。4つにそろえた数の後ろに、ベータなら [0, ベータの番号]、正式なら [1, 0] を足す
/// （ベータ版の準備：前は「0-beta」が数に読めず、ベータの札を新しいと見なかった）
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let s = s.trim().trim_start_matches('v');
    let (main, beta) = match s.split_once("-beta.") {
        Some((m, b)) => (m, Some(b.parse::<u64>().ok()?)),
        None => (s, None),
    };
    let mut v: Vec<u64> = main.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    if v.is_empty() || v.len() > 4 {
        return None;
    }
    v.resize(4, 0);
    v.extend(match beta {
        Some(b) => [0, b],
        None => [1, 0],
    });
    Some(v)
}

/// `new` が `installed` より新しいか。入れてある版が読めない（前の入れ方）ときは、新しいものとして扱う
pub fn is_newer(new: &str, installed: &str) -> bool {
    match (parse_version(new), parse_version(installed)) {
        (Some(n), Some(i)) => n > i,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Release ノートの末尾の `SHA-256：<16進64字>`（全角のコロンも半角も）
pub fn note_sha256(body: &str) -> Option<String> {
    let line = body.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let rest = line.strip_prefix("SHA-256")?.trim_start_matches(['：', ':', ' ']);
    let hex = rest.trim().to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// 札の中の、この機械の分のインストーラー
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
}

/// 照らし済みの札：版・要約・インストーラー
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub version: String,
    pub date: String,
    pub summary: Vec<String>,
    pub asset: Asset,
    pub minimum_from: Option<String>,
}

/// 札を読む。製品の名前・版・この機械の分のインストーラー（名前・URL・SHA-256・大きさ）が揃っていなければ理由を返す
pub fn parse_card(v: &Value) -> Result<Card, String> {
    if v["product"].as_str() != Some(PRODUCT) {
        return Err("更新の情報が Rittoku IME のものではありません".into());
    }
    let version = v["version"].as_str().filter(|s| parse_version(s).is_some()).ok_or("更新の情報のバージョンを読み取れません")?;
    let a = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["platform"].as_str() == Some(PLATFORM)))
        .ok_or("更新の情報に Windows のインストーラーがありません")?;
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let sha = s("sha256").to_ascii_lowercase();
    let name = s("name");
    // 名前は置き場の中の素直なファイル名だけ（`C:x.exe` のようにドライブを付けると、join で置き場の外へ出る）
    if name.is_empty()
        || name.contains(['/', '\\', ':'])
        || name.starts_with('.')
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || !name.to_ascii_lowercase().ends_with(".exe")
    {
        return Err("更新の情報のインストーラーの名前を読み取れません".into());
    }
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) || !s("url").starts_with("https://") && !test_api() {
        return Err("更新の情報のインストーラーの場所または SHA-256 を読み取れません".into());
    }
    Ok(Card {
        version: version.to_string(),
        date: v["date"].as_str().unwrap_or("").to_string(),
        summary: v["summary"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).take(3).collect()).unwrap_or_default(),
        asset: Asset { name, url: s("url"), sha256: sha, bytes: a["bytes"].as_u64().unwrap_or(0) },
        minimum_from: v["minimumFrom"].as_str().map(str::to_string),
    })
}

fn test_api() -> bool {
    std::env::var_os("RITTOKU_UPDATE_API").is_some()
}

fn api_base() -> String {
    std::env::var("RITTOKU_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".into())
}

/// 設定と、前の確かめ・飛ばす版・見つけた版（`更新.json`）
fn settings_path(root: &Path) -> PathBuf {
    root.join("更新.json")
}

/// 設定のファイルの中身。`Ok(None)` は壊れている
fn read(root: &Path) -> Result<Option<Value>, String> {
    let p = settings_path(root);
    let mut left = 4;
    loop {
        match std::fs::read(&p) {
            Ok(b) => return Ok(serde_json::from_slice::<Value>(b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b)).ok().filter(Value::is_object)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Some(json!({"v": 1}))),
            Err(e) if left == 0 => return Err(format!("更新の設定ファイルを読み込めないため、変更せずに中止しました（{e}）: {}", p.display())),
            Err(_) => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    }
}
/// 壊れていたときの設定：切ってあったかもしれないので、切から始める
fn rebuilt() -> Value {
    json!({"v": 1, "enabled": false})
}
const REBUILT: &str = "更新の設定ファイルが破損していたため、新しく作成しました。更新の自動確認は無効になっています";
/// 見るだけの読み（いま読めなければ既定）
fn load(root: &Path) -> Value {
    match read(root) {
        Ok(st) => st.unwrap_or_else(rebuilt),
        Err(_) => json!({"v": 1}),
    }
}

/// 書き直すための読み。いま読めないのを既定とみなして書くと、［更新確認］の入り切りや、スキップの記録が消えるので断る。
/// 壊れているものは、いつまで待っても読めない：脇へ写して、呼ぶ側が上から書く（断り続けると、更新の知らせが止まったままになる。レビュー）
fn load_to_write(root: &Path) -> Result<Value, String> {
    if let Some(st) = read(root)? {
        return Ok(st);
    }
    let p = settings_path(root);
    let aside = p.with_file_name(format!("更新.json.壊れた-{}", now()));
    std::fs::copy(&p, aside).map_err(|e| format!("更新の設定ファイルが破損しており、新しく作成できません（{e}）: {}", p.display()))?;
    Ok(rebuilt())
}
fn store(root: &Path, v: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    setsuna_core::shared_file::replace(&settings_path(root), v.to_string().as_bytes())
}
/// いまの設定を読み直し、`change` の欄だけを替えて書く。戻りは替えたあとの設定
fn change(root: &Path, change: impl FnOnce(&mut Value)) -> Result<Value, String> {
    let mut st = load_to_write(root)?;
    change(&mut st);
    store(root, &st).map_err(|e| format!("保存できませんでした（{e}）"))?;
    Ok(st)
}

fn installed_version(root: &Path) -> String {
    std::fs::read_to_string(root.join("版.txt"))
        .map(|s| s.trim_start_matches('\u{feff}').trim().to_string())
        .unwrap_or_else(|_| "前の入れ方".into())
}

/// 確かめを入れているか。既定は入（全製品共通）。置き場（`repository`）が空のあいだは、入でも何も送らない
const DEFAULT_ON: bool = true;

fn enabled(st: &Value) -> bool {
    st["enabled"].as_bool().unwrap_or(DEFAULT_ON)
}

/// 配る置き場。`更新.json` に `repository` が無ければ既定（nonahisa/rittoku-ime）、空の字なら無し（何も送らない）
fn repository(st: &Value) -> Option<String> {
    st.get("repository")
        .map_or(Some(DEFAULT_REPOSITORY), Value::as_str)
        .map(str::trim)
        .filter(|r| {
            let mut p = r.split('/');
            let ok = |s: Option<&str>| s.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
            ok(p.next()) && ok(p.next()) && p.next().is_none()
        })
        .map(str::to_string)
}

/// Release の一覧から、下書きでなく版（tag_name）が読めるもののうち、いちばん新しい版
fn pick_release(list: &Value) -> Option<&Value> {
    list.as_array()?
        .iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false))
        .filter_map(|r| Some((parse_version(r["tag_name"].as_str()?)?, r)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

/// いちばん新しい Release を見て、照らし済みの札を返す
fn fetch_card(repo: &str) -> Result<Card, String> {
    let agent = agent();
    let get = |url: &str| -> Result<(u16, Vec<u8>), String> {
        let resp = agent.get(url).header("Accept", "application/vnd.github+json").call().map_err(|e| format!("接続できませんでした（{e}）"))?;
        let status = resp.status().as_u16();
        let body = resp.into_body().with_config().limit(1 << 20).read_to_vec().map_err(|e| format!("読み込めませんでした（{e}）"))?;
        Ok((status, body))
    };
    // ベータは prerelease なので `/releases/latest` には出ない。一覧（新しい順の頭）から、下書きを除いて版の数でいちばん新しいもの
    let (status, body) = get(&format!("{}/repos/{repo}/releases?per_page=20", api_base()))?;
    if status == 404 {
        return Err("配布ページがまだありません".into());
    }
    if status != 200 {
        return Err(format!("配布ページから応答がありませんでした（{status}）"));
    }
    let list: Value = serde_json::from_slice(&body).map_err(|_| "Release の形式を確認できません".to_string())?;
    let rel = pick_release(&list).ok_or("配布ページに Release がまだありません")?;
    let want = note_sha256(rel["body"].as_str().unwrap_or("")).ok_or("Release ノートの末尾に更新の情報の SHA-256 がありません")?;
    let asset_url = |name: &str| {
        rel["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|a| a["name"].as_str() == Some(name)))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(str::to_string)
    };
    let card_url = asset_url("update.json").ok_or("Release に更新の情報（update.json）がありません")?;
    let sig_url = asset_url("update.json.sig").ok_or("Release に更新の情報の署名（update.json.sig）がありません。インストールを中止しました")?;
    let (status, card) = get(&card_url)?;
    if status != 200 {
        return Err(format!("更新の情報を取得できませんでした（{status}）"));
    }
    if sha256_hex(&card) != want {
        return Err("更新の情報の SHA-256 が Release ノートと一致しません。インストールを中止しました".into());
    }
    let (status, sig) = get(&sig_url)?;
    if status != 200 {
        return Err(format!("更新の情報の署名を取得できませんでした（{status}）"));
    }
    verify_card(&card, &String::from_utf8_lossy(&sig), UPDATE_PUBLIC_KEY)?;
    let v: Value = serde_json::from_slice(&card).map_err(|_| "更新の情報の形式を確認できません".to_string())?;
    parse_card(&v)
}

fn card_json(c: &Card) -> Value {
    json!({"version": c.version, "date": c.date, "summary": c.summary, "name": c.asset.name, "url": c.asset.url,
           "sha256": c.asset.sha256, "bytes": c.asset.bytes, "minimumFrom": c.minimum_from})
}

/// 画面へ返す、いまの様子
fn state(root: &Path, st: &Value, status: Option<String>) -> Value {
    // 取ってきている途中かを見る前に、番号を取る（画面は、番号の小さい＝先に見た答えで、ボタンを戻さない）
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let installed = installed_version(root);
    let found = st["found"].clone();
    let newer = found["version"].as_str().is_some_and(|v| is_newer(v, &installed) && st["skip"].as_str() != Some(v));
    json!({
        "type": "update",
        "available": true,
        "enabled": enabled(st),
        "repository": repository(st),
        "installed": installed,
        "last_check": st["last_check"].as_u64(),
        "found": if newer { found } else { Value::Null },
        "seq": seq,
        "installing": INSTALLING.load(Ordering::SeqCst),
        "status": status,
    })
}

/// 答えの順（別のスレッドの答えは、前後して画面に届く）
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// インストーラーを取ってきているあいだ true。画面はこのあいだボタンを押せなくし、こちらでも2つ目を断る
static INSTALLING: AtomicBool = AtomicBool::new(false);
/// 落とすと（途中で落ちても）false に戻す
struct Installing;
impl Installing {
    fn start() -> Option<Self> {
        (!INSTALLING.swap(true, Ordering::SeqCst)).then_some(Self)
    }
}
impl Drop for Installing {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::SeqCst);
    }
}

/// 失敗した・断ったときの答え（画面はその文を赤い太字にする）
fn failed(mut v: Value, bad: bool) -> Value {
    v["failed"] = json!(bad);
    v
}

/// ［更新確認］を押したときの、結果の1行。見つかったときも必ず返す（返さないと、画面は「確かめています…」のまま止まって見える）
fn checked_note(new: &str, installed: &str, skip: Option<&str>) -> String {
    if !is_newer(new, installed) {
        "最新のバージョンです".into()
    } else if skip == Some(new) {
        format!("新しいバージョン {new} は、スキップする設定になっています")
    } else {
        format!("新しいバージョン {new} が見つかりました")
    }
}

/// 確かめる（`force`：作者が押した。押していなければ1日に1回まで、置き場が決まっていて入れているときだけ）
fn check(root: &Path, force: bool) -> Value {
    if matches!(read(root), Ok(None)) {
        // 作り直した設定を書いてから、何が起きたかを伝える（書かないと、次に開いたときは「無い」＝入に見える）
        return match change(root, |_| ()) {
            Ok(st) => failed(state(root, &st, Some(REBUILT.into())), true),
            Err(e) => failed(state(root, &load(root), Some(e)), true),
        };
    }
    let mut st = match load_to_write(root) {
        Ok(st) => st,
        // 読めないあいだは、確かめに行かない（切ってあるかもしれない）
        Err(e) => return failed(state(root, &load(root), force.then_some(e)), force),
    };
    let Some(repo) = repository(&st) else {
        return failed(state(root, &st, force.then(|| "配布ページがまだ設定されていないため、確認できません".into())), force);
    };
    if !force && (!enabled(&st) || now().saturating_sub(st["last_check"].as_u64().unwrap_or(0)) < DAY_SECS) {
        return state(root, &st, None);
    }
    let card = fetch_card(&repo);
    let bad = card.is_err();
    let status = match card {
        Ok(c) => {
            let msg = Some(checked_note(&c.version, &installed_version(root), st["skip"].as_str()));
            st["found"] = card_json(&c);
            msg
        }
        // 決めつけない：次の確かめまで黙る。押したときだけ理由を1行
        Err(e) => force.then(|| format!("{e}。時間をおいて［更新確認］を押してください")),
    };
    // 取りに行っているあいだに［更新の確かめ］が切られていたら、それを書き戻さない：読み直して、確かめた分だけを替える
    let found = st["found"].clone();
    if let Ok(now_st) = change(root, |s| {
        s["last_check"] = json!(now());
        if !found.is_null() {
            s["found"] = found;
        }
    }) {
        st = now_st;
    }
    failed(state(root, &st, if force { status } else { None }), force && bad)
}

/// 取ってきて照らす。合えば道を返す
fn download(root: &Path, found: &Value) -> Result<PathBuf, String> {
    let v = json!({"product": PRODUCT, "version": found["version"], "assets": [{"platform": PLATFORM, "name": found["name"], "url": found["url"], "sha256": found["sha256"], "bytes": found["bytes"]}]});
    let c = parse_card(&v)?;
    let dir = root.join("更新").join(&c.version);
    std::fs::create_dir_all(&dir).map_err(|e| format!("保存先のフォルダーを作れませんでした（{e}）"))?;
    let dst = dir.join(&c.asset.name);
    if std::fs::read(&dst).is_ok_and(|b| sha256_hex(&b) == c.asset.sha256) {
        return Ok(dst);
    }
    let resp = agent().get(&c.asset.url).call().map_err(|e| format!("インストーラーをダウンロードできませんでした（{e}）"))?;
    if resp.status().as_u16() != 200 {
        return Err(format!("インストーラーをダウンロードできませんでした（{}）", resp.status().as_u16()));
    }
    let body = resp.into_body().with_config().limit(1 << 30).read_to_vec().map_err(|e| format!("インストーラーを読み込めませんでした（{e}）"))?;
    if sha256_hex(&body) != c.asset.sha256 || (c.asset.bytes != 0 && body.len() as u64 != c.asset.bytes) {
        return Err("インストーラーの SHA-256 が更新の情報と一致しません。インストールを中止しました".into());
    }
    let part = dst.with_extension("part");
    std::fs::write(&part, &body).and_then(|_| std::fs::rename(&part, &dst)).map_err(|e| format!("インストーラーを保存できませんでした（{e}）"))?;
    Ok(dst)
}

/// インストーラーを動かす（作者の画面に出る）。試し（RITTOKU_UPDATE_NO_RUN）では動かさない
fn run_installer(path: &Path) -> Result<(), String> {
    if std::env::var_os("RITTOKU_UPDATE_NO_RUN").is_some() {
        return Ok(());
    }
    std::process::Command::new(path).spawn().map(|_| ()).map_err(|e| format!("インストーラーを起動できませんでした（{e}）"))
}

/// 部品の置き場（Program Files）へ移った版。これより前の版は、作者の置き場（%LOCALAPPDATA%）に部品を置いていて、いまのエンジンとモデルの形も違う
const PARTS_MOVED: (u64, u64) = (0, 7);

/// 戻す先の版と台本。`parts` は、いま動いている設定のアプリの隣（部品の置き場）。
/// 0.7 より前の作者の置き場（`%LOCALAPPDATA%\rittoku-ime`）にも同じ名前の台本と `前の版` が残っていることがあるが、使わない：
/// それで戻すと、設定がそのころのモデルを指し、かなしか打てなくなる（レビュー。0.11.7 までのこのボタンは、そちらを動かしていた）
fn roll_back_target(parts: &Path) -> Result<(String, PathBuf), String> {
    let (script, prev) = (parts.join("前の版へ戻す.ps1"), parts.join("前の版"));
    if !script.is_file() || !prev.is_dir() {
        return Err("前のバージョンのバックアップがありません".into());
    }
    let version = installed_version(&prev);
    let mut n = version.split(['.', '-']).map(|x| x.parse::<u64>().ok());
    match (n.next().flatten(), n.next().flatten()) {
        (Some(a), Some(b)) if (a, b) >= PARTS_MOVED => Ok((version, script)),
        _ => Err(format!("前のバージョン（{version}）は形式が古いため、この画面からは復元できません")),
    }
}

/// 台本を管理者として起こす命令（部品の置き場は管理者だけが書ける。スタートメニューの「前の版へ戻す」と同じ形）
fn roll_back_command(script: &Path) -> String {
    let script = script.display().to_string().replace('\'', "''");
    format!("Start-Process powershell.exe -Verb RunAs -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File \"{script}\"'")
}

/// 前の版へ戻す台本（インストーラーが部品の置き場に入れた `前の版へ戻す.ps1`）を動かす。戻りは、戻す先の版
fn roll_back() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("設定アプリの場所を特定できません（{e}）"))?;
    let (version, script) = roll_back_target(exe.parent().ok_or("設定アプリの場所を特定できません")?)?;
    if std::env::var_os("RITTOKU_UPDATE_NO_RUN").is_some() {
        return Ok(version);
    }
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &roll_back_command(&script)]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // 管理者の確認を出すだけの窓は見せない
    }
    cmd.spawn().map(|_| version).map_err(|e| format!("前のバージョンへの復元を開始できませんでした（{e}）"))
}

/// 画面からの頼み：`update_load`（開いたとき。1日たっていれば確かめる）・`update_check`（今すぐ）・`update_save`（入れる／切る）・
/// `update_skip`（この版をスキップ）・`update_install`（取ってきて照らし、インストーラーを動かす）・`update_back`（前の版へ戻す）。
/// 通信が要るものは別のスレッドで行い、`proxy` で返す
pub fn handle(root: Option<PathBuf>, action: &str, message: &Value, proxy: &tao::event_loop::EventLoopProxy<crate::UserEvent>) -> Option<Value> {
    let Some(root) = root else {
        return Some(json!({"type": "update", "available": false}));
    };
    let later = |f: Box<dyn FnOnce() -> Value + Send>| {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(crate::UserEvent::Reply(f()));
        });
        None
    };
    match action {
        // 確かめも保存もせず、いまの形だけ（管理者として開いた設定。elevated.rs）
        "update_state" => Some(state(&root, &load(&root), None)),
        "update_load" => later(Box::new(move || check(&root, false))),
        "update_check" => later(Box::new(move || check(&root, true))),
        "update_save" => {
            let on = message["enabled"].as_bool().unwrap_or(false);
            Some(match change(&root, |s| s["enabled"] = json!(on)) {
                Ok(st) => state(&root, &st, Some(if on { "更新の自動確認を有効にしました（1日1回まで）".into() } else { "更新の自動確認を無効にしました".into() })),
                Err(e) => failed(state(&root, &load(&root), Some(e)), true),
            })
        }
        "update_skip" => {
            Some(match change(&root, |s| s["skip"] = s["found"]["version"].clone()) {
                Ok(st) => state(&root, &st, Some("このバージョンをスキップします。次のバージョンが公開されたら通知します".into())),
                Err(e) => failed(state(&root, &load(&root), Some(e)), true),
            })
        }
        "update_install" => {
            let Some(busy) = Installing::start() else {
                return Some(state(&root, &load(&root), Some("インストーラーをダウンロードしています。しばらくお待ちください".into())));
            };
            later(Box::new(move || {
                let st = load(&root);
                let found = st["found"].clone();
                let (bad, status) = if found.is_null() {
                    (true, "インストールできるバージョンがありません".to_string())
                } else {
                    match download(&root, &found).and_then(|p| run_installer(&p).map(|_| p)) {
                        Ok(_) => (false, format!("{} のインストーラーを開きました。画面の案内に沿って進めてください（学習と設定をバックアップしてから更新します）", found["version"].as_str().unwrap_or(""))),
                        Err(e) => (true, e),
                    }
                };
                drop(busy);
                failed(state(&root, &st, Some(status)), bad)
            }))
        }
        "update_back" => {
            let st = load(&root);
            let (bad, status) = match roll_back() {
                Ok(v) => (false, format!("{v} に復元します。「ユーザー アカウント制御」で［はい］を押すと開始し、開き直したアプリから {v} になります")),
                Err(e) => (true, e),
            };
            Some(failed(state(&root, &st, Some(status)), bad))
        }
        _ => None,
    }
}

/// 画面なしで確かめる（試しの台本から：`rittoku-ime-settings --check-update [--force] [--install]`）。結果を1行の JSON で出す
pub fn headless(root: Option<PathBuf>, force: bool, install: bool) -> Value {
    let Some(root) = root else {
        return json!({"type": "update", "available": false});
    };
    let mut v = check(&root, force);
    if install {
        let st = load(&root);
        v["install"] = match download(&root, &st["found"]) {
            Ok(p) => json!({"ok": true, "path": p}),
            Err(e) => json!({"ok": false, "error": e}),
        };
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// インストーラーを取ってきているあいだは2つ目を始めず、終わったら（途中で落ちても）また始められる
    #[test]
    fn only_one_installer_is_fetched_at_a_time() {
        let first = Installing::start();
        assert!(first.is_some() && Installing::start().is_none());
        drop(first);
        let _ = std::panic::catch_unwind(|| {
            let _busy = Installing::start().unwrap();
            panic!("取ってくる途中で落ちた");
        });
        assert!(Installing::start().is_some());
    }

    /// 「前の版に復元」は、部品の置き場の1つ前の版へだけ戻す。0.7 より前の版・無いときは断る
    #[test]
    fn rolls_back_only_to_a_version_that_still_works() {
        let d = std::env::temp_dir().join(format!("rittoku-rollback-{}", std::process::id()));
        let prev = d.join("前の版");
        std::fs::create_dir_all(&prev).unwrap();
        assert!(roll_back_target(&d).is_err(), "台本が無い");
        std::fs::write(d.join("前の版へ戻す.ps1"), "").unwrap();
        assert!(roll_back_target(&d).is_err(), "版が分からない");
        for (v, ok) in [("0.5.2", false), ("0.6.9", false), ("0.7.0", true), ("0.9.0-beta.14", true), ("0.11.7", true), ("1.0.0", true)] {
            std::fs::write(prev.join("版.txt"), format!("\u{feff}{v}\r\n")).unwrap();
            let r = roll_back_target(&d);
            assert_eq!(r.is_ok(), ok, "{v}: {r:?}");
            if let Ok((version, script)) = r {
                assert_eq!((version.as_str(), script), (v, d.join("前の版へ戻す.ps1")));
            }
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(
            roll_back_command(Path::new(r"C:\Program Files\a'b\戻す.ps1")),
            r#"Start-Process powershell.exe -Verb RunAs -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\a''b\戻す.ps1"'"#
        );
    }

    #[test]
    fn a_broken_settings_file_is_put_aside_and_told_once() {
        let d = std::env::temp_dir().join(format!("rittoku-update-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(settings_path(&d), "{壊れた").unwrap();
        assert_eq!(load(&d)["enabled"], false, "見るだけなら、触らない");
        assert!(settings_path(&d).is_file());
        let v = check(&d, false);
        assert_eq!((v["status"].as_str(), v["enabled"].as_bool()), (Some(REBUILT), Some(false)));
        assert!(check(&d, false)["status"].is_null(), "伝えるのは1回");
        assert_eq!(load(&d)["enabled"], false);
        let kept = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("壊れた")).count();
        assert_eq!(kept, 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_pressed_check_always_says_how_it_ended() {
        assert_eq!(checked_note("0.12.4", "0.12.5", None), "最新のバージョンです");
        assert!(checked_note("0.12.4", "0.9.2", None).contains("0.12.4 が見つかりました"));
        assert!(checked_note("0.12.4", "0.9.2", Some("0.12.4")).contains("スキップ"));
        assert!(checked_note("0.12.4", "0.9.2", Some("0.12.3")).contains("見つかりました"));
    }

    #[test]
    fn versions_compare_by_number_and_an_unknown_install_is_older() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v0.4.0", "0.3.9"));
        assert!(!is_newer("0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.0", "0.4.0"));
        assert!(is_newer("0.4.0", "前の入れ方"));
        // （beta を使わず、直しはパッチ）：beta.14 の次の 0.9.1 は新しい。0.10.0 はさらに新しい
        assert!(is_newer("0.9.1", "0.9.0-beta.14"));
        assert!(is_newer("0.10.0", "0.9.1"));
        assert!(!is_newer("0.9.0-beta.14", "0.9.1"));
        assert!(!is_newer("壊れた", "0.1.0"));
    }

    #[test]
    fn a_beta_is_older_than_its_release_and_newer_than_the_last_release() {
        assert!(is_newer("0.8.0-beta.1", "0.7.6"));
        assert!(is_newer("0.8.0-beta.2", "0.8.0-beta.1"));
        assert!(is_newer("0.8.0-beta.10", "0.8.0-beta.9"));
        assert!(is_newer("0.8.0", "0.8.0-beta.3"));
        assert!(!is_newer("0.8.0-beta.3", "0.8.0"));
        assert!(!is_newer("0.8.0-beta.1", "0.8.0-beta.1"));
        assert!(!is_newer("0.7.6", "0.7.6.0"), "4つ目の 0 は同じ");
        assert!(!is_newer("0.8.0-rc1", "0.7.6"), "読めない形は新しいと見ない");
    }

    #[test]
    fn the_card_sha_is_read_from_the_last_line_of_the_notes() {
        let h = "a".repeat(64);
        assert_eq!(note_sha256(&format!("変えたこと\n\nSHA-256：{h}\n")), Some(h.clone()));
        assert_eq!(note_sha256(&format!("SHA-256: {}", h.to_uppercase())), Some(h.clone()));
        assert_eq!(note_sha256(&format!("SHA-256：{h}\nほかの行")), None, "末尾の行だけ");
        assert_eq!(note_sha256("SHA-256：abc"), None);
    }

    #[test]
    fn a_card_needs_the_product_a_version_and_a_windows_installer() {
        let h = "b".repeat(64);
        let ok = json!({"product": "rittoku-ime", "version": "0.4.0", "summary": ["一", "二", "三", "四"],
            "assets": [{"platform": "windows-x64", "name": "Rittoku-IME-Setup-0.4.0.exe", "url": "https://example.com/x.exe", "sha256": h, "bytes": 10}]});
        let c = parse_card(&ok).unwrap();
        assert_eq!((c.version.as_str(), c.summary.len(), c.asset.bytes), ("0.4.0", 3, 10));
        let mut bad = ok.clone();
        bad["product"] = json!("novel-ai-assistant");
        assert!(parse_card(&bad).is_err());
        let mut bad = ok.clone();
        bad["assets"][0]["name"] = json!("..\\x.exe");
        assert!(parse_card(&bad).is_err());
        let mut bad = ok.clone();
        bad["assets"][0]["sha256"] = json!("zz");
        assert!(parse_card(&bad).is_err());
        for name in ["C:x.exe", ".exe", "a b.exe"] {
            let mut bad = ok.clone();
            bad["assets"][0]["name"] = json!(name);
            assert!(parse_card(&bad).is_err(), "{name}");
        }
        let mut bad = ok;
        bad["assets"][0]["platform"] = json!("android");
        assert!(parse_card(&bad).is_err());
    }

    #[test]
    fn nothing_is_sent_until_the_place_is_set_and_then_once_a_day() {
        let root = std::env::temp_dir().join(format!("rittoku-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // 既定は入で、置き場は nonahisa/rittoku-ime。置き場を空の字にすれば、開いたときも押しても送らない
        assert!(enabled(&load(&root)));
        assert_eq!(repository(&load(&root)).as_deref(), Some("nonahisa/rittoku-ime"));
        store(&root, &json!({"v": 1, "repository": ""})).unwrap();
        assert!(check(&root, false)["last_check"].is_null());
        // 置き場が決まっていない：押しても送らない
        let v = check(&root, true);
        assert!(v["status"].as_str().unwrap().contains("配布ページ"));
        assert_eq!((v["failed"].clone(), check(&root, false)["failed"].clone()), (json!(true), json!(false)), "押して断られたときだけ赤い字に");
        assert!(v["last_check"].is_null());
        // 決まっていても、切ってあれば開いたときは送らない
        store(&root, &json!({"v": 1, "repository": "owner/repo", "enabled": false})).unwrap();
        assert!(check(&root, false)["last_check"].is_null());
        // 入れてあっても、前の確かめから1日たっていなければ送らない
        store(&root, &json!({"v": 1, "repository": "owner/repo", "enabled": true, "last_check": now()})).unwrap();
        let v = check(&root, false);
        assert!(v["status"].is_null());
        assert_eq!(v["installed"], "前の入れ方");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_newest_release_is_picked_by_version_even_when_it_is_a_prerelease() {
        let list = json!([
            {"tag_name": "v0.8.0-beta.1", "prerelease": true, "draft": false},
            {"tag_name": "v0.8.0-beta.3", "prerelease": true, "draft": true},
            {"tag_name": "v0.8.0-beta.2", "prerelease": true, "draft": false},
            {"tag_name": "読めない", "draft": false},
        ]);
        assert_eq!(pick_release(&list).unwrap()["tag_name"], "v0.8.0-beta.2", "下書きは除き、prerelease も選ぶ");
        assert!(pick_release(&json!([])).is_none());
        assert!(pick_release(&json!({"message": "Not Found"})).is_none());
    }

    #[test]
    fn the_card_signature_is_checked_with_the_public_key() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let k = Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap();
        let pk: String = k.public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(pk, UPDATE_PUBLIC_KEY, "試しの組みの公開鍵は種 7 の鍵");
        let card = br#"{"product":"rittoku-ime","version":"0.8.0-beta.2"}"#;
        let sig: String = k.sign(card).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        assert!(verify_card(card, &format!("\u{feff}{sig}\n"), &pk).is_ok());
        assert!(verify_card(br#"{"product":"rittoku-ime","version":"9.9.9"}"#, &sig, &pk).unwrap_err().contains("一致しません"), "札を替えると合わない");
        assert!(verify_card(card, &sig[..100], &pk).unwrap_err().contains("形式"));
        assert!(verify_card(card, "zz", &pk).is_err());
        let other: String = Ed25519KeyPair::from_seed_unchecked(&[8u8; 32]).unwrap().public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        assert!(verify_card(card, &sig, &other).is_err(), "ほかの鍵では合わない");
    }

    #[test]
    fn a_found_version_shows_unless_skipped_or_not_newer() {
        let root = std::env::temp_dir().join(format!("rittoku-update-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("版.txt"), "\u{feff}0.3.0\r\n").unwrap();
        let st = json!({"found": {"version": "0.4.0"}});
        assert_eq!(state(&root, &st, None)["found"]["version"], "0.4.0");
        assert!(state(&root, &json!({"found": {"version": "0.4.0"}, "skip": "0.4.0"}), None)["found"].is_null());
        assert!(state(&root, &json!({"found": {"version": "0.3.0"}}), None)["found"].is_null());
        let _ = std::fs::remove_dir_all(&root);
    }
}

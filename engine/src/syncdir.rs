//! 同期のアプリの中身（ドライブなしで、送り先はふつうのフォルダー）。
//!
//! 置き場 `<置き場>/オリジナルIME/<機械ID>/` に、この機械の出来事の写し（`record::export_all`。決まった欄だけ・読みの長い行なし）を
//! `記録.txt`、行の数と SHA-256 を `目録.json` として書く（どちらも書き終えてから名前を替える。目録が最後）。
//! ほかの機械の置き場は、目録と中身が合うときだけ `record::import` で足す。その機械でない dev の行は足さない。
//!
//! - 記録.jsonl そのものは置き場へ写さない（読みの長い行が入っているため）
//! - 学習の置き場の `記録` のほか（頼みの記録・tsf.log・学習の数のファイル）は開かない
//! - 送り手の印（`記録/sender.json`）が、この機械の ID で7日より新しいときは送らない（受け取りは続ける。統合の拡張機能が送っているため）

use crate::record;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub const PLACE: &str = "オリジナルIME";
pub const BODY: &str = "記録.txt";
pub const INDEX: &str = "目録.json";
pub const SENDER: &str = "sender.json";
const SENDER_DAYS: i64 = 7;

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn write_atomic(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let tmp = p.with_file_name(format!("{}.書きかけ", p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
    fs::write(&tmp, b)?;
    fs::rename(&tmp, p)
}

/// 送り手の印で、送るのをやめるか（この機械の ID で、`at` が7日より新しい。先の時刻も1日までは許す）
pub fn sender_says_stop(me: &str, now: chrono::DateTime<chrono::FixedOffset>) -> bool {
    let Some(v) = fs::read_to_string(record::dir().join(SENDER)).ok().and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok()) else {
        return false;
    };
    if v["machineId"].as_str() != Some(me) {
        return false;
    }
    let Some(at) = v["at"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()) else { return false };
    let age = now.signed_duration_since(at);
    age < chrono::Duration::days(SENDER_DAYS) && age > -chrono::Duration::days(1)
}

/// 中身の行（頭と終わりの行を除く）
fn event_lines(text: &str) -> Vec<&str> {
    text.lines().map(|l| l.trim_start_matches('\u{feff}').trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// 自分の写しを置き場へ書く
pub fn send(root: &Path) -> anyhow::Result<Value> {
    let me = record::machine_id();
    if sender_says_stop(&me, chrono::Local::now().fixed_offset()) {
        return Ok(json!({"skipped": "sender"}));
    }
    let (text, lines, long) = record::export_all()?;
    let d = root.join(PLACE).join(&me);
    let sha = sha256_hex(text.as_bytes());
    let old = fs::read_to_string(d.join(INDEX)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
    if old.as_ref().and_then(|o| o["sha256"].as_str()) == Some(sha.as_str()) && fs::read(d.join(BODY)).map(|b| sha256_hex(&b) == sha).unwrap_or(false) {
        return Ok(json!({"lines": lines, "long_skipped": long, "unchanged": true}));
    }
    fs::create_dir_all(&d)?;
    write_atomic(&d.join(BODY), text.as_bytes())?;
    let idx = json!({"version": 1, "dev": me, "lines": lines, "sha256": sha, "at": chrono::Local::now().to_rfc3339()});
    write_atomic(&d.join(INDEX), idx.to_string().as_bytes())?;
    Ok(json!({"lines": lines, "long_skipped": long}))
}

/// ほかの機械の置き場の写しが、目録と合っているか。合っていれば中身の文字
fn ready(d: &Path, dev: &str) -> Result<String, &'static str> {
    let idx = fs::read_to_string(d.join(INDEX)).ok().and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok()).ok_or("目録が無い")?;
    let body = fs::read(d.join(BODY)).map_err(|_| "写しが無い")?;
    if idx["sha256"].as_str() != Some(sha256_hex(&body).as_str()) {
        return Err("SHA-256 が目録と違う");
    }
    let text = String::from_utf8(body).map_err(|_| "UTF-8 でない")?;
    let first = text.trim_start_matches('\u{feff}').lines().next().unwrap_or("");
    if !record::is_head(first) || !first.split(' ').any(|w| w == format!("dev={dev}")) {
        return Err("頭の行が違う");
    }
    if !text.lines().any(|l| l.trim() .starts_with(&format!("#end dev={dev} "))) {
        return Err("終わりの行が無い");
    }
    if idx["lines"].as_u64() != Some(event_lines(&text).len() as u64) {
        return Err("行の数が目録と違う");
    }
    Ok(text)
}

/// ほかの機械の置き場から足す
pub fn receive(root: &Path) -> anyhow::Result<Vec<Value>> {
    let me = record::machine_id();
    let mut out = vec![];
    let mut dirs: Vec<PathBuf> = fs::read_dir(root.join(PLACE)).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        let dev = d.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if !record::valid_dev(&dev) || dev == me {
            continue;
        }
        let text = match ready(&d, &dev) {
            Ok(t) => t,
            Err(why) => {
                out.push(json!({"dev": dev, "waiting": why}));
                continue;
            }
        };
        // その機械の置き場には、その機械の出来事しか認めない（ほかの機械の通し番号を先に取られないように）
        let head = if text.trim_start_matches('\u{feff}').starts_with(record::HEAD_DAY) { record::HEAD_DAY } else { record::HEAD };
        let mut keep = format!("{head} dev={dev}\n");
        let mut foreign_dev = 0;
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && (!l.starts_with('#') || l.starts_with(record::DAY_NOTE))) {
            match serde_json::from_str::<Value>(l) {
                Ok(v) if v["dev"].as_str().is_some_and(|x| x != dev) => foreign_dev += 1,
                _ => {
                    keep.push_str(l);
                    keep.push('\n');
                }
            }
        }
        let (added, already, own, bad) = record::import(&keep)?;
        out.push(json!({"dev": dev, "added": added, "already": already, "own": own, "bad": bad, "foreign_dev": foreign_dev}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_known_answers() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex("記録".as_bytes()).len(), 64);
    }
}

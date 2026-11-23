//! 同期のアプリ（いまは送り先がふつうのフォルダーの形。Google ドライブは段取り③）。
//!
//! 使い方：novel-ime-sync <置き場のフォルダー> [--send-only | --receive-only]
//! 標準出力に1行の JSON：{"machine", "sent": {lines, long_skipped} | {skipped: "sender"}, "received": [{dev, added, already, own, bad, foreign_dev} | {dev, waiting}]}
//! 学習の置き場はエンジンと同じ決まり（NOVEL_IME_LEARN など）。モデルは読まない。

use serde_json::json;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(root) = args.get(1).filter(|a| !a.starts_with("--")).map(PathBuf::from) else {
        eprintln!("使い方：novel-ime-sync <置き場のフォルダー> [--send-only | --receive-only]");
        std::process::exit(2);
    };
    if !root.is_dir() {
        eprintln!("置き場のフォルダーがありません：{}", root.display());
        std::process::exit(2);
    }
    let has = |f: &str| args.iter().any(|a| a == f);
    let run = || -> anyhow::Result<serde_json::Value> {
        let sent = if has("--receive-only") { json!(null) } else { novel_ime_core::syncdir::send(&root)? };
        let received = if has("--send-only") { vec![] } else { novel_ime_core::syncdir::receive(&root)? };
        Ok(json!({"machine": novel_ime_core::record::machine_id(), "sent": sent, "received": received}))
    };
    match run() {
        Ok(v) => println!("{v}"),
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    }
}

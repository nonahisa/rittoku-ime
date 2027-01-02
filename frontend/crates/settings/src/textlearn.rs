//! オリジナルIME：文章から覚える。
//! 面が渡した文章（ファイル・フォルダーの中身・貼り付けた文章）を、オリジナルIME のエンジン
//! （`<置き場>\novel-ime-core.exe learn-text --work <先> --name <名前> -`）へ標準入力で渡す。文章はこの機械の中だけで扱い、
//! どこにも書かない（エンジンが覚えるのは語と読みと直前の語の数だけ）。一覧（text-sources）と消す（forget-text）も同じエンジンで。
//! 覚えるのは時間がかかる（解析器を読む）ので、別のスレッドで動かし、終わったら `UserEvent::Reply` で返す

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use tao::event_loop::EventLoopProxy;

use crate::UserEvent;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// 置き場（新しい置き場が先）のうち、エンジンの exe がある所。名前は新しい名前（rittoku-ime-core）を先に、前の名前（rittoku-core・novel-ime-core）
pub(crate) fn find_engine(dirs: &[PathBuf]) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    find_engine_in(beside.as_deref(), dirs)
}

/// 設定のアプリの隣（0.7.0 からの置き場）が先。無ければ、前の置き場（%LOCALAPPDATA%）を新しい名前から
fn find_engine_in(beside: Option<&Path>, dirs: &[PathBuf]) -> Option<PathBuf> {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    if let Some(exe) = beside.map(|d| d.join(format!("rittoku-ime-core{ext}"))).filter(|p| p.is_file()) {
        return Some(exe);
    }
    dirs.iter()
        .flat_map(|d| ["rittoku-ime-core", "rittoku-core", "novel-ime-core"].map(|n| d.join(format!("{n}{ext}"))))
        .find(|p| p.is_file())
}

fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(NO_WINDOW);
    }
    c
}

/// `--work` の引数（空ならいまの作品）
fn work_args(target: &str) -> Vec<String> {
    if target.is_empty() { vec![] } else { vec!["--work".into(), target.into()] }
}

pub(crate) fn run_json(exe: &Path, args: &[String], stdin: Option<&str>) -> Result<Value, String> {
    let mut c = command(exe);
    c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("エンジンを起動できません: {e}"))?;
    if let Some(mut si) = child.stdin.take() {
        if let Some(t) = stdin {
            si.write_all(t.as_bytes()).map_err(|e| format!("エンジンに文章を送信できません: {e}"))?;
        }
    }
    let out = child.wait_with_output().map_err(|e| format!("エンジンが応答しません: {e}"))?;
    serde_json::from_slice(&out.stdout).map_err(|_| why_failed(&out.stderr))
}

/// エンジンが答えを出さずに終わったわけ（標準エラーの終わりの行）。前は、書けない・壊れているのも全部「エンジンが古いようです」だった
fn why_failed(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
        Some(l) => format!("エンジンが停止しました: {}", l.chars().take(200).collect::<String>()),
        None => "エンジンが応答しませんでした（エンジンのバージョンが古い可能性があります）".to_string(),
    }
}

fn sources(exe: &Path, target: &str) -> Value {
    let mut a = vec!["text-sources".to_string()];
    a.extend(work_args(target));
    run_json(exe, &a, None).map(|v| v["sources"].clone()).unwrap_or(json!([]))
}

/// 文章を1つずつエンジンへ渡して覚えさせ、面への答え（一覧と状態）を作る
fn learn_items(exe: &Path, target: &str, items: &[(String, String)]) -> Value {
    let (mut ok, mut chars, mut err) = (0usize, 0u64, None);
    // 同じ名前の文章は、前の分と入れ替わる。黙って替えずに、いくつ替えたかを伝える
    let before = sources(exe, target);
    let same = items.iter().filter(|(n, _)| before.as_array().is_some_and(|b| b.iter().any(|s| s["name"] == n.as_str()))).count();
    let swapped = if same > 0 { format!("。同じ名前の {same} 件は、以前の内容と置き換えました") } else { String::new() };
    for (name, text) in items {
        let mut a = vec!["learn-text".to_string()];
        a.extend(work_args(target));
        a.extend(["--name".to_string(), name.clone(), "-".to_string()]);
        match run_json(exe, &a, Some(text)) {
            Ok(v) if v["learned"].is_array() => {
                ok += 1;
                chars += v["learned"][0]["chars"].as_u64().unwrap_or(0);
            }
            Ok(_) => err = Some("学習できませんでした".to_string()),
            Err(e) => err = Some(e),
        }
    }
    let failed = err.is_some();
    let status = match err {
        Some(e) if ok == 0 => e,
        Some(e) => format!("{ok} 件を学習しました（{chars} 字）。学習できなかったものがあります: {e}"),
        None => format!("{ok} 件を学習しました（{chars} 字）{swapped}。次の入力から反映されます。"),
    };
    json!({"type": "text", "available": true, "sources": sources(exe, target), "status": status, "failed": failed, "done": true})
}

/// 作品・アプリごとの学習の数（面の「作品・アプリごとの学習」の行）。口の無い古いエンジンなら available: false（行を出さない）
fn chosen(exe: &Path) -> Value {
    match run_json(exe, &["clear-learning".into(), "--dry".into()], None) {
        Ok(v) if v["choices"].is_u64() => json!({"type": "chosen", "available": true, "count": v["choices"], "files": v["files"]}),
        _ => json!({"type": "chosen", "available": false}),
    }
}

/// 作品・アプリごとの学習を消す（エンジンがバックアップへ移す。登録した単語と、文章から覚えた分は残る。 D0086）
fn clear_chosen(exe: &Path) -> Value {
    let (failed, status) = match run_json(exe, &["clear-learning".into()], None) {
        // 消しているあいだに書き戻された分が残った
        Ok(v) if v["cleared"] == true && v["left"].as_u64().unwrap_or(0) > 0 => {
            (true, "作品・アプリごとの学習の一部を消去できませんでした。もう一度［作品・アプリの学習を消去］を押してください。".to_string())
        }
        Ok(v) if v["cleared"] == true => (false, match v["backup"].as_str() {
            Some(to) => format!("作品・アプリごとの学習を消去しました。学習履歴は残っています。バックアップ: {to}"),
            None => "作品・アプリごとの学習を消去しました。学習履歴は残っています。".to_string(),
        }),
        Ok(_) => (true, "作品・アプリごとの学習を消去できませんでした。".to_string()),
        Err(e) => (true, format!("作品・アプリごとの学習を消去できませんでした。{e}")),
    };
    let mut r = chosen(exe);
    r["status"] = json!(status);
    r["failed"] = json!(failed);
    r
}

/// 最近の学習の一覧。口の無い古いエンジン・保存先の分からないときは available: false（欄を出さない）
fn learned_items(exe: &Path) -> Value {
    match (run_json(exe, &["learned-list".into()], None), crate::learned::Places::real()) {
        (Ok(v), Some(p)) if v["items"].is_array() => json!({"type": "learned_list", "available": true, "items": crate::learned::list(&p, &v["items"])}),
        _ => json!({"type": "learned_list", "available": false}),
    }
}

/// `text_load`・`text_forget` はその場で、`text_learn` は別のスレッドで答える（None を返し、終わったら proxy へ）
pub fn handle(dirs: &[PathBuf], action: &str, message: &Value, proxy: &EventLoopProxy<UserEvent>) -> Option<Value> {
    // エンジンが見つからなくても、消す・戻すには答える（答えないと、画面のボタンが押せないままになる）
    if matches!(action, "text_learned_forget" | "text_learned_restore") {
        return Some(crate::learned::answer(crate::learned::Places::real(), action, message));
    }
    let Some(exe) = find_engine(dirs) else {
        return Some(json!({"type": "text", "available": false}));
    };
    let target = message["target"].as_str().unwrap_or_default().to_string();
    match action {
        "text_chosen_load" => Some(chosen(&exe)),
        "text_chosen_clear" => Some(clear_chosen(&exe)),
        // 最近の学習（learned.rs）。一覧はエンジンを起こして読むので、別のスレッドで
        "text_learned_load" => {
            let proxy = proxy.clone();
            let seq = message["seq"].clone();
            std::thread::spawn(move || {
                let mut r = learned_items(&exe);
                r["seq"] = seq;
                let _ = proxy.send_event(UserEvent::Reply(r));
            });
            None
        }
        "text_learn" => {
            let items: Vec<(String, String)> = message["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| Some((i["name"].as_str()?.to_string(), i["text"].as_str()?.to_string())))
                .filter(|(_, t)| !t.trim().is_empty())
                .collect();
            let proxy = proxy.clone();
            std::thread::spawn(move || {
                let _ = proxy.send_event(UserEvent::Reply(learn_items(&exe, &target, &items)));
            });
            None
        }
        "text_forget" => {
            let mut a = vec!["forget-text".to_string()];
            a.extend(work_args(&target));
            a.push(message["tag"].as_str().unwrap_or_default().to_string());
            let (failed, status) = match run_json(&exe, &a, None) {
                Ok(v) if v["forgot"] == true => (false, "削除しました。次の入力から反映されます。".to_string()),
                Ok(_) => (true, "削除できませんでした".to_string()),
                Err(e) => (true, e),
            };
            Some(json!({"type": "text", "available": true, "sources": sources(&exe, &target), "status": status, "failed": failed}))
        }
        _ => Some(json!({"type": "text", "available": true, "sources": sources(&exe, &target)})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_own_reason_is_told() {
        assert_eq!(why_failed("読んでいます\nError: 書けない\n\n".as_bytes()), "エンジンが停止しました: Error: 書けない");
        assert!(why_failed(b"").contains("古い"));
    }

    /// エンジンが動かないときの答えには、失敗の印が付く（画面が赤い太字にする）
    #[test]
    fn a_text_that_was_not_learned_is_marked_failed() {
        let r = learn_items(Path::new("無いエンジン.exe"), "", &[("a.txt".into(), "今日は晴れ。".into())]);
        assert_eq!(r["failed"], json!(true), "{r}");
        assert_eq!(learn_items(Path::new("無いエンジン.exe"), "", &[])["failed"], json!(false), "渡す物が無ければ、失敗ではない");
    }

    /// 本物のエンジン（NOVEL_IME_CORE の exe）で、覚える・一覧・消すを通す。学習は一時のフォルダーへ向ける
    /// `NOVEL_IME_CORE=<exe> cargo test -p setsuna-settings --release -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn learn_list_forget_through_the_real_engine() {
        let exe = PathBuf::from(std::env::var_os("NOVEL_IME_CORE").expect("NOVEL_IME_CORE"));
        let tmp = std::env::temp_dir().join(format!("setsuna-textlearn-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("NOVEL_IME_LEARN", tmp.join("学習"));
        std::env::set_var("NOVEL_IME_STATE", tmp.join("state.json"));
        let items = vec![
            ("フォルダー/a.txt".to_string(), "｜柚葵《ゆずき》は来た。\n柚葵は笑った。\n".to_string()),
            ("貼り付けた文章".to_string(), "今日は晴れ。".to_string()),
        ];
        let r = learn_items(&exe, "試しの作品", &items);
        println!("{r}");
        assert_eq!(r["done"], true);
        assert!(r["status"].as_str().unwrap().starts_with("2 件を学習しました"), "{r}");
        let s = r["sources"].as_array().unwrap();
        assert_eq!(s.len(), 2);
        assert!(!r.to_string().contains("柚葵"), "答えに本文が出ない");
        let tag = s.iter().find(|x| x["name"] == "フォルダー/a.txt").unwrap()["tag"].as_str().unwrap().to_string();
        let mut a = vec!["forget-text".to_string()];
        a.extend(work_args("試しの作品"));
        a.push(tag);
        assert_eq!(run_json(&exe, &a, None).unwrap()["forgot"], true);
        assert_eq!(sources(&exe, "試しの作品").as_array().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// 本物のエンジンで、作品・アプリごとの学習を数える・消す
    #[test]
    #[ignore]
    fn the_choices_are_counted_and_cleared_through_the_real_engine() {
        let exe = PathBuf::from(std::env::var_os("NOVEL_IME_CORE").expect("NOVEL_IME_CORE"));
        let tmp = std::env::temp_dir().join(format!("setsuna-chosen-{}", std::process::id()));
        let learn = tmp.join("学習");
        std::fs::create_dir_all(&learn).unwrap();
        std::env::set_var("NOVEL_IME_LEARN", &learn);
        std::env::set_var("NOVEL_IME_SHELL_LEARN", tmp.join("learning.jsonl"));
        std::fs::write(learn.join("app-a.exe.json"), r#"{"whole":{"かさ":{"笠":2}},"words":{}}"#).unwrap();
        assert_eq!(chosen(&exe), json!({"type": "chosen", "available": true, "count": 1, "files": 1}));
        let r = clear_chosen(&exe);
        assert_eq!((&r["count"], &r["failed"]), (&json!(0), &json!(false)), "{r}");
        assert!(r["status"].as_str().unwrap().contains("消す前"), "{r}");
        assert!(!learn.join("app-a.exe.json").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_engine_that_cannot_clear_says_so() {
        let exe = Path::new("無いエンジン.exe");
        assert_eq!(chosen(exe)["available"], json!(false));
        let r = clear_chosen(exe);
        assert_eq!(r["failed"], json!(true));
        assert!(r["status"].as_str().unwrap().contains("消去できませんでした"), "{r}");
    }

    /// 六徳 IME への改名：エンジンの exe は、新しい置き場・古い置き場のどちらに、新しい名前・古い名前のどちらであっても見つける
    #[test]
    fn the_engine_is_found_in_either_place_under_either_name() {
        let base = std::env::temp_dir().join(format!("rittoku-textlearn-{}", std::process::id()));
        let (new, old) = (base.join("rittoku-ime"), base.join("novel-ime"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        let dirs = vec![new.clone(), old.clone()];
        assert_eq!(find_engine(&dirs), None);
        let ext = if cfg!(windows) { ".exe" } else { "" };
        std::fs::write(old.join(format!("novel-ime-core{ext}")), "").unwrap();
        assert_eq!(find_engine(&dirs), Some(old.join(format!("novel-ime-core{ext}"))), "古い置き場の古い名前");
        std::fs::write(new.join(format!("rittoku-core{ext}")), "").unwrap();
        assert_eq!(find_engine(&dirs), Some(new.join(format!("rittoku-core{ext}"))), "新しい置き場の新しい名前が先");
        std::fs::write(new.join(format!("rittoku-ime-core{ext}")), "").unwrap();
        assert_eq!(find_engine(&dirs), Some(new.join(format!("rittoku-ime-core{ext}"))), "rittoku-ime-core（2026-11-18 の名前）がいちばん先");
        // 0.7.0 から、エンジンは設定のアプリの隣（Program Files）にある。置き場に残った前のエンジンより先に見る
        let beside = new.parent().unwrap().join("隣");
        std::fs::create_dir_all(&beside).unwrap();
        assert_eq!(find_engine_in(Some(&beside), &dirs), find_engine(&dirs), "隣に無ければ、前のとおり");
        std::fs::write(beside.join(format!("rittoku-ime-core{ext}")), "").unwrap();
        assert_eq!(find_engine_in(Some(&beside), &dirs), Some(beside.join(format!("rittoku-ime-core{ext}"))), "隣が先");
        assert_eq!(find_engine_in(Some(&beside), &[]), Some(beside.join(format!("rittoku-ime-core{ext}"))), "初めて入れた人");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn work_args_are_empty_for_the_current_work() {
        assert!(work_args("").is_empty());
        assert_eq!(work_args("app-notepad.exe"), ["--work", "app-notepad.exe"]);
    }
}

//! 六徳 IME：辞書チューニング。
//! 外の AI は MCP（エンジンの `mcp`）で辞書を読み、案を置くだけ。この面で作者が1件ずつ認めた案だけを、エンジンの `dict-apply` で当てる
//! （当てる前にエンジンが控えを置く）。入れる・切る（`dict-config`）・断る（`dict-reject`）・控えから戻す（`dict-restore`）もエンジンで。
//! 既定は切。入れる所に、学習の直前の語（本文のかけら）がつないだ AI の会社へ渡ることを書く

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::textlearn::{find_engine, run_json};

/// 案の1つの変更を、作者に読める1行に
pub fn describe(c: &Value) -> String {
    let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
    let w = |t: String, r: String| format!("{t}（{r}）");
    let work = s("work");
    let at = if work.is_empty() { String::new() } else { format!("［{work}］") };
    match c["op"].as_str().unwrap_or("") {
        "word_add" => format!("{at}登録する：{}", w(s("text"), s("reading"))),
        "word_remove" => format!("{at}登録を解除する：{}", w(s("text"), s("reading"))),
        "word_fix" => format!("{at}変更する：{} → {}", w(s("text"), s("reading")), w(s("to_text"), s("to_reading"))),
        "hide" => format!("表示しない：{}", w(s("text"), s("reading"))),
        "unhide" => format!("表示に戻す：{}", w(s("text"), s("reading"))),
        "raise" | "lower" | "unprioritize" => {
            let at = if work.is_empty() { "［共通］".to_string() } else { at };
            let how = match c["op"].as_str() {
                Some("raise") => "候補の順位を上げる",
                Some("lower") => "候補の順位を下げる",
                _ => "候補の順位の変更を解除する",
            };
            format!("{at}{how}：{}", w(s("text"), s("reading")))
        }
        op => format!("（不明な操作 {op}）"),
    }
}

/// Claude Code に登録する1行（作者が自分の Claude Code で1回打つ）。利用者の範囲（--scope user）にして、どのフォルダーで開いても使えるように
pub fn register_line(exe: &Path) -> String {
    format!("claude mcp add rittoku-dict --scope user -- \"{}\" mcp", exe.display())
}

fn state(exe: &Path, status: Option<String>) -> Value {
    let cfg = run_json(exe, &["dict-config".into()], None).unwrap_or(json!({}));
    let props = run_json(exe, &["dict-proposals".into()], None).unwrap_or(json!({}));
    let backups = run_json(exe, &["dict-backups".into()], None).unwrap_or(json!({}));
    let items: Vec<Value> = props["items"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .take(50)
        .map(|p| {
            let lines: Vec<String> = p["changes"].as_array().into_iter().flatten().map(describe).collect();
            json!({"id": p["id"], "status": p["status"], "reason": p["reason"], "client": p["client"], "at": p["at"], "lines": lines, "backup": p["backup"]})
        })
        .collect();
    let mut b: Vec<Value> = backups["backups"].as_array().cloned().unwrap_or_default();
    b.reverse();
    b.truncate(10);
    json!({
        "type": "tune",
        "available": cfg.get("enabled").is_some(),
        "enabled": cfg["enabled"].as_bool().unwrap_or(false),
        "register": register_line(exe),
        "proposals": items,
        "backups": b,
        "status": status,
    })
}

/// 測った答えを、作者に読める1行に
pub fn measured_line(v: &Value) -> String {
    if let Some(e) = v["error"].as_str() {
        return format!("測定できませんでした：{e}");
    }
    let n = v["segments"].as_u64().unwrap_or(0);
    let pct = |k: &str| v[k].as_f64().map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "—".into());
    let mark = match (v["before"].as_u64(), v["after"].as_u64()) {
        (Some(b), Some(a)) if a < b => "（下がる）",
        (Some(b), Some(a)) if a > b => "（上がる）",
        _ => "（変わらない）",
    };
    format!("第1候補の正解率 {} → {}{mark}（本文の {n} か所）", pct("before_rate"), pct("after_rate"))
}

pub fn handle(dirs: &[PathBuf], action: &str, message: &Value, proxy: &tao::event_loop::EventLoopProxy<crate::UserEvent>) -> Option<Value> {
    let Some(exe) = find_engine(dirs) else {
        return Some(json!({"type": "tune", "available": false}));
    };
    if action == "tune_measure" {
        // 測るのはエンジンがモデルを読んで本文を変換するので時間がかかる：別のスレッドで、終わったら返す
        let id = message["id"].as_str().unwrap_or("").to_string();
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let v = run_json(&exe, &["dict-measure".into(), id.clone()], None).unwrap_or_else(|e| json!({"error": e}));
            let line = measured_line(&v);
            let mut st = state(&exe, Some(line.clone()));
            st["failed"] = json!(v["error"].is_string());
            st["measured"] = json!({"id": id, "line": line});
            let _ = proxy.send_event(crate::UserEvent::Reply(st));
        });
        return None;
    }
    let arg = |k: &str| message[k].as_str().unwrap_or("").to_string();
    let failed = std::cell::Cell::new(false);
    let run = |args: Vec<String>, ok: &str| -> String {
        match run_json(&exe, &args, None) {
            Ok(v) if v.get("error").is_some() => {
                failed.set(true);
                format!("実行できませんでした：{}", v["error"].as_str().unwrap_or(""))
            }
            // 取り消しは、あとで同じ所が変わっていると1件も戻らないことがある
            Ok(v) if args[0] == "dict-restore" && v["changed"] == 0 => {
                failed.set(true);
                "取り消せる変更がありませんでした（後から変更されたか、すでに元に戻っています）。".to_string()
            }
            Ok(_) => ok.to_string(),
            Err(e) => {
                failed.set(true);
                e
            }
        }
    };
    let status = match action {
        "tune_switch" => {
            let on = message["enabled"].as_bool().unwrap_or(false);
            Some(run(
                vec!["dict-config".into(), if on { "on" } else { "off" }.into()],
                if on { "辞書チューニングを有効にしました。接続した AI が辞書を読み取れるようになります。" } else { "辞書チューニングを無効にしました。" },
            ))
        }
        "tune_apply" => Some(run(vec!["dict-apply".into(), arg("id")], "案を適用しました（適用前の状態をバックアップしました）。次の入力から反映されます。")),
        "tune_reject" => Some(run(vec!["dict-reject".into(), arg("id")], "案を却下しました。")),
        "tune_restore" => Some(run(vec!["dict-restore".into(), arg("name")], "案の適用を取り消しました（対象はその案による変更に限ります。後から追加した語は残ります）。")),
        _ => None,
    };
    // 案の一覧を読めないのを「案なし」に見せない
    let unread = run_json(&exe, &["dict-proposals".into()], None).map_or_else(Some, |v| v["error"].as_str().map(str::to_string));
    let status = match (status, unread) {
        (None, Some(e)) => {
            failed.set(true);
            Some(format!("案の一覧を読み込めませんでした：{e}"))
        }
        (s, _) => s,
    };
    let mut st = state(&exe, status);
    st["failed"] = json!(failed.get());
    Some(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_change_reads_as_one_line_for_the_author() {
        assert_eq!(describe(&json!({"op": "word_add", "work": "作品", "text": "叡智", "reading": "えいち"})), "［作品］登録する：叡智（えいち）");
        assert_eq!(describe(&json!({"op": "word_fix", "work": "作品", "text": "名前 空白", "reading": "なまえ", "to_text": "名前", "to_reading": "なまえ"})), "［作品］変更する：名前 空白（なまえ） → 名前（なまえ）");
        assert_eq!(describe(&json!({"op": "hide", "text": "愛宇", "reading": "あいう"})), "表示しない：愛宇（あいう）");
        assert_eq!(describe(&json!({"op": "raise", "work": "作品", "text": "叡智", "reading": "えいち"})), "［作品］候補の順位を上げる：叡智（えいち）");
        assert_eq!(describe(&json!({"op": "lower", "work": "", "text": "記者", "reading": "きしゃ"})), "［共通］候補の順位を下げる：記者（きしゃ）");
        assert_eq!(describe(&json!({"op": "nuke"})), "（不明な操作 nuke）");
    }

    #[test]
    fn a_measurement_reads_as_one_line_and_marks_a_drop() {
        assert_eq!(measured_line(&json!({"segments": 33, "before": 12, "after": 19, "before_rate": 0.3636, "after_rate": 0.5757})), "第1候補の正解率 36.4% → 57.6%（上がる）（本文の 33 か所）");
        assert_eq!(measured_line(&json!({"segments": 10, "before": 5, "after": 4, "before_rate": 0.5, "after_rate": 0.4})), "第1候補の正解率 50.0% → 40.0%（下がる）（本文の 10 か所）");
        assert_eq!(measured_line(&json!({"error": "案が無い"})), "測定できませんでした：案が無い");
    }

    #[test]
    fn the_register_line_names_the_engine_and_the_mcp_command() {
        assert_eq!(register_line(Path::new("C:/x/novel-ime-core.exe")), "claude mcp add rittoku-dict --scope user -- \"C:/x/novel-ime-core.exe\" mcp");
    }

    /// 本物のエンジン（NOVEL_IME_CORE の exe）で、入れる・案を認める・戻すを通す。置き場は一時のフォルダーへ向ける
    /// `NOVEL_IME_CORE=<exe> cargo test -p setsuna-settings --release -- --ignored --nocapture tune`
    #[test]
    #[ignore]
    fn switch_apply_and_restore_through_the_real_engine() {
        let exe = PathBuf::from(std::env::var_os("NOVEL_IME_CORE").expect("NOVEL_IME_CORE"));
        let tmp = std::env::temp_dir().join(format!("setsuna-tune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("単語")).unwrap();
        for (k, v) in [
            ("NOVEL_IME_LEARN", tmp.join("学習")),
            ("NOVEL_IME_WORDS", tmp.join("単語")),
            ("NOVEL_IME_STATE", tmp.join("state.json")),
            ("NOVEL_IME_MACHINE", tmp.join("機械.json")),
            ("RITTOKU_TUNE_CONFIG", tmp.join("辞書チューニング.json")),
            ("RITTOKU_TUNE_DIR", tmp.join("チューニング")),
            ("RITTOKU_HIDDEN", tmp.join("hidden.jsonl")),
        ] {
            std::env::set_var(k, v);
        }
        std::fs::write(tmp.join("単語").join("仮.json"), r#"{"英知":"えいち"}"#).unwrap();
        let dirs = vec![exe.parent().unwrap().to_path_buf()];
        // 試しはテストのスレッドで動くので、どのスレッドでも作れる形で（tao の Windows の決まり）
        use tao::platform::windows::EventLoopBuilderExtWindows;
        let el = tao::event_loop::EventLoopBuilder::<crate::UserEvent>::with_user_event().with_any_thread(true).build();
        let px = el.create_proxy();
        let handle = |d: &Vec<PathBuf>, a: &str, m: &Value| super::handle(d, a, m, &px).unwrap();
        let r = handle(&dirs, "tune_load", &json!({}));
        assert_eq!((r["available"].clone(), r["enabled"].clone()), (json!(true), json!(false)), "既定は切 {r}");
        let r = handle(&dirs, "tune_switch", &json!({"enabled": true}));
        assert_eq!(r["enabled"], true);
        // 案は MCP の道具が置く。ここでは案のファイルを直に置く（エンジンの形と同じ）
        let props = tmp.join("チューニング").join("案.json");
        std::fs::create_dir_all(props.parent().unwrap()).unwrap();
        std::fs::write(&props, r#"[{"id":"p1","status":"待ち","reason":"ゆれ","changes":[{"op":"word_remove","work":"仮","text":"英知","reading":"えいち"}]}]"#).unwrap();
        let r = handle(&dirs, "tune_load", &json!({}));
        assert_eq!(r["proposals"][0]["lines"][0], "［仮］登録を解除する：英知（えいち）");
        let r = handle(&dirs, "tune_apply", &json!({"id": "p1"}));
        assert!(r["status"].as_str().unwrap().starts_with("案を適用しました"), "{r}");
        assert_eq!(std::fs::read_to_string(tmp.join("単語").join("仮.json")).unwrap().trim(), "{}");
        let name = r["proposals"][0]["backup"].as_str().unwrap().to_string();
        let r = handle(&dirs, "tune_restore", &json!({"name": name}));
        assert!(r["status"].as_str().unwrap().starts_with("案の適用を取り消しました"), "{r}");
        assert!(std::fs::read_to_string(tmp.join("単語").join("仮.json")).unwrap().contains("英知"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

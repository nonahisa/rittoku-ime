//! 障害報告用の記録の試し。作り物の記録だけを使い、置き場は %TEMP% の下に作る（本物の置き場に触れない）

use super::*;

const USER: &str = "testwriter";
const PC: &str = "WRITERPC01";

fn names() -> Vec<String> {
    vec![USER.to_string(), PC.to_string()]
}

/// 出てはいけない目印（打った字・作品の名前・辞書の行・窓の題名らしい文・ユーザー名・PC の名前）
const SEEDS: &[&str] = &[
    "きょうはあめ", "秘密の作品名", "今日は雨", "Kyou", "SecretTitle", "OtherWord", "漢字", "ひみつ", "秘密",
    "MyNovelProject", "NovelDraft", "雨月", "testwriter", "TESTWRITER", "WRITERPC01", "sk-abcdefghijklmnop1234",
    "secret-path", "😀", "한국", "かさ", "InvisibleWork", "ab\\\"cd", "作業中の原稿",
    // 元の 11365a6 の外部辞書の記録
    "PrivateDict", "私の辞書",
];

/// 作り物の記録の行（ソースの形を写したもの。fork の child_daemon・async_jobs・key_event_sink・shim・エンジン）
fn fake_lines() -> Vec<&'static str> {
    vec![
        r#"2026-11-28 10:00:00.000 [100] request reading="きょうはあめ" context_len=5 context_tail="秘密の作品名""#,
        r#"2026-11-28 10:00:00.100 [100] candidates: ShowCandidates { list: ["今日は雨", "Kyou"], selected: 0 } at_ms=1"#,
        r#"2026-11-28 10:00:00.200 [100] rerank applied k=3 ms=1.0 top="SecretTitle" (was "OtherWord")"#,
        r#"2026-11-28 10:00:00.300 [100] on_async_done actions=[Commit("ab\"cd"), Commit('あ')]"#,
        r#"2026-11-28 10:00:00.400 [100] reader parse failed: x; line="{\"text\":\"漢字\"}""#,
        r#"2026-11-28 10:00:00.500 [100] process C:\Users\testwriter\Documents\MyNovelProject\.vscode-test\Code.exe started"#,
        r#"2026-11-28 10:00:00.600 [100] config Some("C:\\Users\\testwriter\\AppData\\Roaming\\rittoku-ime\\config.toml") app container=false"#,
        r#"2026-11-28 10:00:00.700 [100] core loaded: C:\Program Files\rittoku-ime\rittoku_ime_tsf_478da6cd86af.dll"#,
        r#"2026-11-28 10:00:00.800 [100] open D:/小説/雨月/NovelDraft/作業中の原稿.txt failed"#,
        r#"2026-11-28 10:00:00.900 [100] title 😀한국 end"#,
        r#"2026-11-28 10:00:01.000 [100] fetch https://example.com/secret-path?q=1 api_key=sk-abcdefghijklmnop1234"#,
        r#"2026-11-28 10:00:01.100 [100] host WRITERPC01 user TESTWRITER"#,
        r#"2026-11-28 10:00:01.200 [100] copy C:/Users/testwriter/AppData/Local/rittoku-ime/学習/InvisibleWork/learning.jsonl"#,
        r#"2026-11-28 10:00:01.300 [100] model C:/Users/testwriter/AppData/Local/rittoku-ime/models/Diphylleia-v1.0-flash/Diphylleia-v1.0-flash.manifest.json"#,
        "novel-ime-core 親 pid=12: [novel-ime-core] 作品の辞書で使わなかった行：ひみつ,秘密",
        "novel-ime-core 親 pid=12: 起きた：読み込み 0.7s・zenz あり",
        "novel-ime-core 親 pid=12: 知らない文の秘密",
        "novel-ime-core 親 pid=12: 作業メモリ：優先度をふつうに秘密・下限の目安 600MB をした",
        "novel-ime-core 親 pid=12: その作品は見つかりません：雨月",
        "novel-ime-core 親 pid=12: zenz を読み直せない：Aster の manifest C:/Users/testwriter/AppData/Local/rittoku-ime/models/x.manifest.json: unknown field。このあとは zenz なしで動く",
        // 元の 11365a6 の外部辞書（external_dict.rs）の記録の形
        r#"2026-11-28 10:00:01.400 [100] external dictionary C:\Users\testwriter\Documents\PrivateDict\words.tsv: 指定されたファイルが見つかりません。 (os error 2)"#,
        r#"2026-11-28 10:00:01.500 [100] external dictionary D:/私の辞書/words.tsv: UTF-8 ではありません"#,
    ]
}

fn assert_no_seed(text: &str) {
    for seed in SEEDS {
        assert!(!text.contains(seed), "目印 {seed:?} が残った:\n{text}");
    }
}

#[test]
fn the_net_lets_no_typed_text_out() {
    let mut net = Net::new(&names());
    let out: Vec<String> = fake_lines().iter().map(|l| net.line(l)).collect();
    let joined = out.join("\n");
    assert_no_seed(&joined);
    // 表の外の ASCII でない字が0字（印と決まった文だけ）
    guard(&joined, &[], &names()).expect("関門を通る");
    // 伏せたものの数が入っている
    assert!(net.stats.typed >= 8, "{:?}", net.stats);
    assert!(net.stats.values >= 3, "{:?}", net.stats);
    assert!(net.stats.names >= 2, "{:?}", net.stats);
}

#[test]
fn the_net_keeps_what_finds_the_bug() {
    let mut net = Net::new(&names());
    let l = |net: &mut Net, s: &str| net.line(s);
    // name="…" は name_len=n
    assert!(l(&mut net, r#"x reading="きょう" y"#).contains("reading_len=3"));
    // 打った字に " が入っても、引用符をまたいで伏せる
    assert_eq!(l(&mut net, r#"a Commit("ab\"cd") b"#), "a Commit(〈字 5〉) b");
    // Program Files の下と、ホームの exe はファイルの名前を残す
    assert_eq!(
        l(&mut net, r"core loaded: C:\Program Files\rittoku-ime\rittoku_ime_tsf_478da6cd86af.dll"),
        r"core loaded: C:\Program Files\rittoku-ime\rittoku_ime_tsf_478da6cd86af.dll"
    );
    assert_eq!(
        l(&mut net, r"process C:\Users\testwriter\Documents\MyNovelProject\.vscode-test\Code.exe started"),
        r"process ~\Documents\〈フォルダー〉\〈フォルダー〉\Code.exe started"
    );
    // {:?} のパス（\\ の区切り）。Rittoku の置き場はそのまま
    assert_eq!(
        l(&mut net, r#"config Some("C:\\Users\\testwriter\\AppData\\Roaming\\rittoku-ime\\config.toml")"#),
        r#"config Some("~\\AppData\\Roaming\\rittoku-ime\\config.toml")"#
    );
    // モデルの名前は残す。学習の下の作品は伏せる
    assert!(l(&mut net, "m C:/Users/testwriter/AppData/Local/rittoku-ime/models/Diphylleia-v1.0-flash/a.json")
        .contains("~/AppData/Local/rittoku-ime/models/Diphylleia-v1.0-flash/a.json"));
    assert_eq!(
        l(&mut net, "c C:/Users/testwriter/AppData/Local/rittoku-ime/学習/InvisibleWork/learning.jsonl"),
        "c ~/AppData/Local/rittoku-ime/学習/〈フォルダー〉/〈ファイル〉"
    );
    // 決まった文はそのまま、決まった語も残す
    assert_eq!(
        l(&mut net, "novel-ime-core 親 pid=12: 起きた：読み込み 0.7s・zenz あり"),
        "novel-ime-core 親 pid=12: 起きた：読み込み 0.7s・zenz あり"
    );
    // 決まった文の値は伏せる（表に載っている文でも）
    assert_eq!(
        l(&mut net, "novel-ime-core 親 pid=12: その作品は見つかりません：雨月"),
        "novel-ime-core 親 pid=12: その作品は見つかりません：〈値 2字〉"
    );
    // 決まった語の穴に知らない語が入れば伏せる
    assert!(l(&mut net, "作業メモリ：優先度をふつうに秘密・下限の目安 600MB をした").contains("ふつうに〈値 2字〉・"));
    // 表に無い文は〈字 n〉
    assert_eq!(l(&mut net, "novel-ime-core 親 pid=1: 知らない文"), "novel-ime-core 親 pid=1: 〈字 5〉");
    // パイプの名前（16進）とハッシュは残す
    assert_eq!(
        l(&mut net, r"\\.\pipe\rittoku-ime-hub-0e3f9a1b2c3d4e5f6a7b8c9d up"),
        r"\\.\pipe\rittoku-ime-hub-0e3f9a1b2c3d4e5f6a7b8c9d up"
    );
    // URL・鍵・SID
    assert_eq!(l(&mut net, "get https://example.com/a?b=1 ok"), "get 〈URL〉 ok");
    assert_eq!(l(&mut net, "get http://127.0.0.1:8080/x ok"), "get 〈手元のURL〉 ok");
    assert!(l(&mut net, "token=abcdEFGH12345678xyz").contains("token=***"));
    assert!(l(&mut net, "sid S-1-5-21-1111-2222-3333-1001 x").contains("〈SID〉"));
    // 私用の字（印の目じるしの範囲）が入ってきても、印にならない
    assert_eq!(l(&mut net, "a\u{E000}0\u{E001}b"), "a?0?b");
}

/// 作り物の置き場（%TEMP% の下だけ）
fn fake_places(tag: &str) -> (PathBuf, Places) {
    let root = std::env::temp_dir().join(format!("rittoku-report-test-{tag}-{}", std::process::id()));
    assert!(root.starts_with(std::env::temp_dir()), "試しは %TEMP% の外に触れない");
    let _ = std::fs::remove_dir_all(&root);
    let logs = root.join("roaming");
    let install = root.join("program");
    let state = root.join("local");
    for d in [&logs, &install, &state, &install.join("前の版")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let mut tsf = String::new();
    tsf.push_str("2026-11-26 09:00:00.000 [1] old line OutOfRangeMarker\n");
    for l in fake_lines().iter().filter(|l| l.starts_with("2026")) {
        tsf.push_str(l);
        tsf.push('\n');
    }
    tsf.push_str("2026-11-28 11:00:00.000 [100] apply failed hr=0x80004005\n");
    tsf.push_str("2026-11-28 11:00:01.000 [100] settings: x did not start: y\n");
    std::fs::write(logs.join("tsf.log.1"), "2026-11-28 09:30:00.000 [1] from the older file\n").unwrap();
    std::fs::write(logs.join("tsf.log"), tsf).unwrap();
    std::fs::write(logs.join("shim.log"), "2026-11-28 10:00:00.000 [5] core loaded: C:\\Program Files\\rittoku-ime\\x.dll\n").unwrap();
    let mut engine = String::new();
    for _ in 0..50 {
        engine.push_str("novel-ime-core 親 pid=12: 起きた：読み込み 0.7s・zenz あり\n");
    }
    for l in fake_lines().iter().filter(|l| l.starts_with("novel")) {
        engine.push_str(l);
        engine.push('\n');
    }
    std::fs::write(logs.join("engine-stderr.log"), engine).unwrap();
    std::fs::write(
        logs.join("config.toml"),
        "[diagnostics]\nlog_typed_text = true\n[frontend]\nlive_conversion = true\n",
    )
    .unwrap();
    // 読まないもの（読めば目印が出る）
    std::fs::write(state.join("learning.jsonl"), "{\"w\":\"秘密の作品名\"}\n").unwrap();
    std::fs::write(state.join("integration-works.json"), "{\"title\":\"InvisibleWork\"}").unwrap();
    std::fs::write(install.join("版.txt"), "\u{feff}0.9.0\r\n").unwrap();
    std::fs::write(install.join("前の版").join("版.txt"), "\u{feff}0.8.0-beta.4\r\n").unwrap();
    std::fs::write(install.join("core.txt"), "rittoku_ime_tsf_aaaa.dll\r\n").unwrap();
    std::fs::write(install.join("rittoku_ime_tsf_aaaa.dll"), b"tsf").unwrap();
    std::fs::write(install.join("rittoku_ime_tsf_shim.dll"), b"shim").unwrap();
    std::fs::write(install.join("rittoku-ime-core.exe"), b"engine").unwrap();
    std::fs::write(install.join("本体の確かめ.txt"), "ok C:\\Users\\testwriter\\secret-path\\a.txt\n（1分で打ち切った）\n").unwrap();
    std::fs::write(state.join("先読み.json"), "{\"enabled\":true,\"model\":\"SecretTitle\"}").unwrap();
    let places = Places {
        logs: logs.clone(),
        install,
        state: Some(state),
        config: Some(logs.join("config.toml")),
        out: logs.join("reports"),
        read_events: false,
    };
    (root, places)
}

fn now() -> NaiveDateTime {
    NaiveDateTime::parse_from_str("2026-11-28 12:00:00", "%Y-%m-%d %H:%M:%S").unwrap()
}

/// ボットの読み分け（novel-ai-community-bot の src/features/bugReportFile.ts の parseReportFile）を写したもの
fn bot_parse(text: &str) -> Option<(String, Vec<String>, Vec<usize>)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let start = lines.iter().position(|l| l.trim() == "# 要約")?;
    let end = lines.iter().enumerate().position(|(n, l)| n > start && l.trim() == "# 詳細").unwrap_or(lines.len());
    let mut fields: Vec<Vec<&str>> = vec![Vec::new(); 5];
    let mut seen = [false; 5];
    let mut current: Option<usize> = None;
    for line in &lines[start + 1..end] {
        let t = line.trim();
        if let Some(i) = HEADINGS.iter().position(|h| *h == t) {
            if seen[i] {
                return None;
            }
            seen[i] = true;
            current = Some(i);
            continue;
        }
        if t == "---" || t.starts_with("# ") || t.starts_with("## ") {
            current = None;
            continue;
        }
        if let Some(i) = current {
            fields[i].push(line);
        }
    }
    if !seen.iter().all(|s| *s) {
        return None;
    }
    let env = &fields[0];
    let product = env.iter().find_map(|l| l.trim().strip_prefix("製品:").map(|p| p.trim().to_string()))?;
    env.iter().find(|l| l.trim() == "記録の形 1")?;
    let hint = |l: &str| l.starts_with("（ここに、") && l.ends_with("）");
    let unfilled: Vec<usize> = (1..4)
        .filter(|i| fields[*i].iter().any(|l| hint(l.trim())) && fields[*i].iter().all(|l| l.trim().is_empty() || hint(l.trim())))
        .collect();
    let lens = fields.iter().map(|f| f.join("\n").trim().chars().count()).collect();
    let _ = unfilled.len();
    Some((product, unfilled.iter().map(|i| i.to_string()).collect(), lens))
}

#[test]
fn the_report_has_the_bot_shape_and_no_typed_text() {
    let (root, places) = fake_places("build");
    let id = "RIT-20261128-abcd";
    let r = match build(&places, 24, now(), id, &names()) {
        Ok(r) => r,
        Err(e) => panic!("{e}: {}", debug_leftover(&places, id)),
    };
    let doc = &r.document;
    // 見本を見るとき（作り物の記録だけ）：RITTOKU_REPORT_DUMP にファイルの道
    if let Some(p) = std::env::var_os("RITTOKU_REPORT_DUMP") {
        std::fs::write(p, doc).unwrap();
    }
    // 頭と題（ボットの頼み：ファイル名は報告ID・頭に「# 障害報告用の記録」）
    assert!(doc.starts_with("# 障害報告用の記録 RIT-20261128-abcd\n"), "{doc}");
    assert_eq!(r.file_name, "RIT-20261128-abcd.md");
    // 見出し5つが、この順で1回ずつ
    let mut at = 0;
    for h in HEADINGS {
        let i = doc[at..].find(&format!("\n{h}\n")).unwrap_or_else(|| panic!("{h} が無い"));
        at += i + 1;
    }
    for hint in HINTS {
        assert!(hint.starts_with("（ここに、") && hint.ends_with("）") && !hint.contains('\n'));
        assert!(doc.contains(&format!("\n{hint}\n")));
    }
    // 環境の欄
    for line in ["報告ID: RIT-20261128-abcd", FORMAT_LINE, PRODUCT_LINE, "版: 0.9.0（前の版 0.8.0-beta.4）"] {
        assert!(doc.contains(&format!("\n{line}\n")), "{line} が無い:\n{doc}");
    }
    assert!(doc.contains("打った字の記録 入"));
    assert!(doc.contains("ライブ変換 入"));
    assert!(doc.contains("先読み 入"));
    // ボットの読み方で読める
    let (product, unfilled, lens) = bot_parse(doc).expect("ボットが読める");
    assert_eq!(product, "Rittoku IME");
    assert_eq!(unfilled, vec!["1", "2", "3"]);
    assert!(lens[0] <= ENVIRONMENT_MAX_CHARS && lens[4] <= RECORD_MAX_CHARS, "{lens:?}");
    assert!(r.summary.chars().count() <= SUMMARY_MAX_CHARS);
    // 打った字・作品・ユーザー名・PC の名前は出ない。範囲の外の行も入らない
    assert_no_seed(doc);
    assert!(!doc.contains("OutOfRangeMarker"));
    assert!(doc.contains("from the older file"), "tsf.log.1 も読む");
    // 同じ形の行は畳む
    assert!(doc.contains(&format!("  {COLLAPSE_HEAD}49{COLLAPSE_TAIL}")), "{doc}");
    // 失敗の行の集計
    assert!(doc.contains("- apply failed：1回"), "{doc}");
    assert!(doc.contains("- did not start：1回"));
    // 最後の関門は build の中で通っている（通らなければ Err）
    // 保存は見せた字のまま
    let p = save(&places, &r).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), r.document);
    assert!(p.starts_with(std::env::temp_dir()));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_guard_stops_what_slipped_through() {
    let names = names();
    // 決まった文と印だけなら通る
    guard("novel-ime-core 親 pid=1: 〈字 3〉 〈値 2字〉 〈フォルダー〉", &[], &names).unwrap();
    // 表の外の字が1字でも残れば止める（数だけを返し、字は返さない）
    let e = guard("ok 秘 ok", &[], &names).unwrap_err();
    assert!(!e.contains('秘'), "{e}");
    // 印の形をまねた字も止める
    assert!(guard("〈秘密〉", &[], &names).is_err());
    // ユーザー名・PC の名前が残っていれば止める
    assert!(guard("path testwriter", &[], &names).is_err());
    assert!(guard("host writerpc01", &[], &names).is_err());
}

#[test]
fn the_report_id_has_the_agreed_shape() {
    let id = make_id(now());
    assert!(valid_id(&id), "{id}");
    assert!(id.starts_with("RIT-20261128-"));
    assert!(!valid_id("NAI-20261128-abcd"));
    assert!(!valid_id("RIT-20261128-ABCD"));
    // 形の違う ID では組まない
    let (root, places) = fake_places("id");
    assert!(build(&places, 24, now(), "../x", &names()).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn crashes_are_read_by_their_fields() {
    let xml = r#"<Events>
<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Application Error'/><EventID Qualifiers='0'>1000</EventID><TimeCreated SystemTime='T14:48:08.1234567Z'/></System><EventData><Data>notepad.exe</Data><Data>11.2410.21.0</Data><Data>abc</Data><Data>textinputframework.dll</Data><Data>10.0.26100.10068</Data><Data>def</Data><Data>c0000005</Data><Data>00000000000e2433</Data></EventData></Event>
<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>1000</EventID><TimeCreated SystemTime='T14:49:00Z'/></System><EventData><Data>game.exe</Data><Data>1</Data><Data>a</Data><Data>d3d11.dll</Data><Data>1</Data><Data>b</Data><Data>c0000005</Data></EventData></Event>
<Event><System><EventID>1001</EventID><TimeCreated SystemTime='2026-11-27T14:50:00Z'/></System><EventData><Data>123</Data><Data>4</Data><Data>APPCRASH</Data><Data>Not available</Data><Data>0</Data><Data>Code.exe</Data><Data>1.0</Data><Data>a</Data><Data>rittoku_ime_tsf_478da6cd86af.dll</Data><Data>0.9.0</Data><Data>b</Data><Data>c0000005</Data></EventData></Event>
</Events>"#;
    let c = parse_crashes(xml);
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!((c[0].id, c[0].app.as_str(), c[0].module.as_str(), c[0].code.as_str()), (1000, "notepad.exe", "textinputframework.dll", "c0000005"));
    assert_eq!((c[1].id, c[1].app.as_str(), c[1].module.as_str()), (1001, "Code.exe", "rittoku_ime_tsf_478da6cd86af.dll"));
}

#[test]
fn the_page_saves_only_what_it_showed() {
    let (root, places) = fake_places("session");
    let mut s = Session::default();
    // 見せる前の保存は断る
    let v = s.handle(Some(&places), "report_save", &json!({"id": "RIT-20261128-abcd"})).unwrap();
    assert_eq!(v["ok"], false);
    let r = build(&places, 24, now(), "RIT-20261128-abcd", &names()).unwrap();
    let shown = s.shown_reply(Ok(r.clone()));
    assert_eq!(shown["document"], r.document);
    // 違う ID の保存は断る
    let v = s.handle(Some(&places), "report_save", &json!({"id": "RIT-20261128-zzzz"})).unwrap();
    assert_eq!(v["ok"], false);
    let v = s.handle(Some(&places), "report_save", &json!({"id": "RIT-20261128-abcd"})).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let p = PathBuf::from(v["path"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(p).unwrap(), r.document);
    let _ = std::fs::remove_dir_all(root);
}

/// 関門で止まったときに、何が残ったかを見る（作り物の記録だけ。試しの中でだけ使う）
fn debug_leftover(places: &Places, id: &str) -> String {
    let mut p = places.clone();
    p.out = std::env::temp_dir();
    leftover_for_test(&p, id, &names())
}

#[test]
fn repeated_lines_and_pairs_are_folded() {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let out = collapse(v(&["a 1", "a 2", "a 3", "b"]));
    assert_eq!(out, v(&["a 1", &format!("  {COLLAPSE_HEAD}2{COLLAPSE_TAIL}"), "b"]));
    let out = collapse(v(&["x 1", "y 1", "x 2", "y 2", "x 3", "y 3", "z"]));
    assert_eq!(out, v(&["x 1", "y 1", &format!("  {COLLAPSE2_HEAD}2{COLLAPSE2_TAIL}"), "z"]));
}

#[test]
fn ascii_after_paths_and_unknown_texts_does_not_slip() {
    let mut net = Net::new(&names());
    let lines = [
        r"open C:\Users\x\Documents\Secret Novel Title failed",
        r"open C:\Users\x\Documents\memo draft.txt",
        r"open D:\Work\Hidden Book\chapter one.txt now",
        "novel-ime-core 親 pid=1: 新しい知らせ：SecretAsciiTitle",
        "novel-ime-core 親 pid=1: 登録できません：word AsciiWord already",
    ];
    for l in lines {
        let out = net.line(l);
        for seed in ["Novel", "Title", "draft", "Hidden", "Book", "chapter", "SecretAsciiTitle", "AsciiWord"] {
            assert!(!out.contains(seed), "{seed:?} が残った: {out}");
        }
    }
    // exe のパスは、exe の名前までがパス（その後ろはふつうの記録の字）
    assert_eq!(
        net.line(r"process C:\Users\x\My Projects\Code.exe started ok"),
        r"process ~\〈フォルダー〉\Code.exe started ok"
    );
}

#[test]
fn failures_skip_the_error_field_and_the_summary_shrinks() {
    let lines: Vec<String> = [
        "2026-11-28 10:00:00.000 [1] reader response id=3 candidates=5 error=None",
        "2026-11-28 10:00:01.000 [1] engine error: pipe closed",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let g = failures(&lines);
    assert_eq!(g.len(), 1, "{g:?}");
    assert_eq!(g[0].count, 1);
    // 長い失敗の行がたくさんあっても、要約は上限に収まり、書き出しは止まらない
    let (root, places) = fake_places("shrink");
    let long = "x".repeat(600);
    let mut tsf = String::new();
    for (i, k) in ["panic", "apply failed", "did not start", "not applied", "failed", "error"].iter().enumerate() {
        for j in 0..3 {
            tsf.push_str(&format!("2026-11-28 1{i}:0{j}:00.000 [1] {k} {long}\n"));
        }
    }
    std::fs::write(places.logs.join("tsf.log"), tsf).unwrap();
    let r = build(&places, 24, now(), "RIT-20261128-abcd", &names()).expect("縮めて組み上がる");
    assert!(r.summary.chars().count() <= SUMMARY_MAX_CHARS);
    assert!(r.document.contains("- panic：3回"), "{}", r.summary);
    let _ = std::fs::remove_dir_all(root);
}

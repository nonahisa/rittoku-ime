// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// オリジナルIME：
/// 設定の画面の「このIMEについて」に、元にした setsuna-ime と、外から取ったモデル・辞書の名前と許諾が出る
#[test]
fn the_about_card_names_where_the_parts_come_from() {
    let i = INDEX.find("<h2>この IME について</h2>").expect("この IME について の欄");
    let about = &INDEX[i..i + INDEX[i..].find("<div class=\"modal\"").unwrap_or(INDEX.len() - i)];
    for want in [
        "setsuna-ime（MIT）を元に、小説を書く人向けに作った IME",
        "MIT、github.com/esehehelp/setsuna-ime",
        // 公開の準備：いまの中身（0.3.1 の作り・Diphylleia・Nandina）に合わせ、作者の文章で学習した zenz の行は外した
        // 元の main 11365a6、12-06 に 5117a11、12-18 に ed20e2d、12-24 に 9da8cca（0.4.0）を取り込んだ
        "setsuna-ime の main 9da8cca",
        "Diphylleia-v1.1-flash・Nandina-v1.0-tiny（Apache-2.0",
        "setsuna-ime-dict（CC BY-SA 4.0",
        "JMdict（EDRDG）から作った表。CC BY-SA 4.0",
        "id=\"about_notices\"",
        "id=\"about_license\"",
        "<div class=\"title\">Rittoku IME</div>",
    ] {
        assert!(about.contains(want), "{want}");
    }
    // 0.8.0-beta.2 から ONNX Runtime を配らないので、その行も無い（a4215f5 で画面から外した）
    for gone in ["Cymbidium", "Aster", "zenz", "0.2.1", "0.2.3", "ONNX Runtime"] {
        assert!(!about.contains(gone), "{gone} は今の中身に無い");
    }
    // 設定の画面の題も
    assert!(INDEX.contains("<title>Rittoku IME 設定</title>") && INDEX.contains("<h1>Rittoku IME 設定</h1>"));
}

#[test]
fn works_reads_and_writes_the_rules() {
    let d = std::env::temp_dir().join(format!("novel-ime-works-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::env::set_var("NOVEL_IME_STATE_DIR", &d);
    std::fs::write(d.join("typed-apps.json"), r#"{"v":1,"apps":{"notepad.exe":"2026-11-15","Code.exe":"2026-11-15"}}"#).unwrap();
    std::fs::write(d.join("integration-works.json"), r#"{"v":1,"sender":"novel-ai-assistant","works":[{"workUid":"u1","title":"作品A","workDir":"C:/x"}]}"#).unwrap();
    let r = works("works_load", &json!({}));
    assert_eq!(r["available"], true);
    assert_eq!(r["apps"], json!(["Code.exe", "notepad.exe"]));
    assert_eq!(r["works"], json!([{"workUid": "u1", "title": "作品A"}]));
    assert_eq!(r["default"], "app");
    // 名乗ったアプリの一覧（一般の欄の名前）が先に並び、前の形の一覧は、新しい方に無い作品だけ（疎結合）
    let app = d.join("連携").join("com.example.editor");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("app.json"), r#"{"v":1,"appId":"com.example.editor","processes":["Editor.exe"]}"#).unwrap();
    std::fs::write(app.join("works.json"), r#"{"v":1,"works":[{"id":"e1","title":"書類"},{"id":"u1","title":"新しい題"}]}"#).unwrap();
    let r = works("works_load", &json!({}));
    assert_eq!(r["works"], json!([{"workUid": "e1", "title": "書類"}, {"workUid": "u1", "title": "新しい題"}]));
    let msg = json!({"default": "last", "rules": [
        {"app": "notepad.exe", "use": "work", "workUid": "u1"},
        {"app": " ", "use": "last"},
        {"app": "chrome.exe", "title": "カクヨム", "use": "bad"},
        {"app": "chrome.exe", "title": ["カクヨム", "編集"], "use": "titled"}]});
    let r = works("works_save", &msg);
    assert_eq!(r["default"], "last");
    // 題名の作品（titled）と、言葉の並びの題名は残る（投稿サイト）
    assert_eq!(r["rules"], json!([
        {"app": "notepad.exe", "use": "work", "workUid": "u1"},
        {"app": "chrome.exe", "title": ["カクヨム", "編集"], "use": "titled"}]));
    let saved: Value = serde_json::from_slice(&std::fs::read(d.join("app-dictionaries.json")).unwrap()).unwrap();
    assert_eq!(saved["v"], 1);
    std::fs::remove_dir_all(&d).unwrap();
    std::env::set_var("NOVEL_IME_STATE_DIR", d.join("無い"));
    assert_eq!(works("works_load", &json!({}))["available"], false);
}

/// 六徳 IME への改名：エンジンは新しい置き場（rittoku-ime）に
/// typed-apps.json を書き、統合は移る間どちらにも書く。設定のアプリは、両方の置き場のうちあとに書かれた方を読み、
/// 決まりは新しい置き場へ書く。新しい置き場が無い機械（古いエンジンのまま）では古い置き場だけで動く
#[test]
fn works_reads_the_newer_of_both_places_and_writes_to_the_new_one() {
    let base = std::env::temp_dir().join(format!("rittoku-works-{}", std::process::id()));
    let (new, old) = (base.join("rittoku-ime"), base.join("novel-ime"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("typed-apps.json"), r#"{"v":1,"apps":{"古い.exe":"2026-11-01"}}"#).unwrap();
    assert_eq!(dirs_under(&base), vec![old.clone()], "新しい置き場が無ければ古い置き場だけ");
    let r = works_in(&dirs_under(&base), "works_load", &json!({}));
    assert_eq!(r["apps"], json!(["古い.exe"]));
    std::fs::create_dir_all(&new).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    std::fs::write(new.join("typed-apps.json"), r#"{"v":1,"apps":{"新しい.exe":"2026-11-18"}}"#).unwrap();
    std::fs::write(new.join("integration-works.json"), r#"{"v":1,"works":[{"workUid":"新","title":"新"}]}"#).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    std::fs::write(old.join("integration-works.json"), r#"{"v":1,"works":[{"workUid":"古で新しい","title":"古"}]}"#).unwrap();
    let dirs = dirs_under(&base);
    assert_eq!(dirs, vec![new.clone(), old.clone()], "新しい置き場が先");
    let r = works_in(&dirs, "works_load", &json!({}));
    assert_eq!(r["apps"], json!(["新しい.exe"]), "あとに書かれた方");
    assert_eq!(r["works"], json!([{"workUid": "古で新しい", "title": "古"}]), "あとに書かれた方");
    works_in(&dirs, "works_save", &json!({"default": "last", "rules": []}));
    assert!(new.join("app-dictionaries.json").is_file() && !old.join("app-dictionaries.json").exists(), "決まりは新しい置き場へ");
    assert_eq!(works_in(&dirs, "works_load", &json!({}))["default"], "last");
    std::fs::remove_dir_all(&base).unwrap();
    assert!(dirs_under(&base).is_empty());
    assert_eq!(works_in(&[], "works_load", &json!({}))["available"], false);
}

/// 「書き直し」は、ページの入口もアプリ別の欄も出さない
#[test]
fn the_rewrite_page_has_no_way_in() {
    let html = include_str!("../../web/index.html");
    assert!(html.contains(r#"<button type="button" data-page="rewrite" data-desktop hidden>"#));
    assert!(html.contains(r#"key !== "rewrite""#));
    assert!(!html.contains(r#"showPage("rewrite")"#));
}

/// 読めない・壊れているファイルを、空として見せて上書きしない
#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let d = std::env::temp_dir().join(format!("rittoku-unreadable-{}", std::process::id()));
    std::fs::create_dir_all(d.join("連携")).unwrap();
    let dirs = vec![d.clone()];
    let saki = d.join("先読み.json");
    for bad in ["{\"v\":1,", "", "[]"] {
        for f in [d.join("app-dictionaries.json"), d.join("連携").join("許す.json"), saki.clone()] {
            std::fs::write(&f, bad).unwrap();
        }
        assert_eq!(works_in(&dirs, "works_save", &json!({"default": "last", "rules": []}))["failed"], true, "{bad}");
        assert_eq!(links_in(&dirs, "links_save", &json!({"grants": {}}))["failed"], true, "{bad}");
        assert_eq!(saki_in(&saki, "saki_save", &json!({"enabled": true}))["failed"], true, "{bad}");
        for f in [d.join("app-dictionaries.json"), d.join("連携").join("許す.json"), saki.clone()] {
            assert_eq!(std::fs::read_to_string(&f).unwrap(), bad, "触らない");
            std::fs::remove_file(&f).unwrap();
        }
    }
    assert_eq!(works_in(&dirs, "works_save", &json!({"default": "last", "rules": []}))["failed"], false, "無いときは書ける");
    assert_eq!(saki_in(&saki, "saki_save", &json!({"enabled": true}))["failed"], false);
    std::fs::remove_dir_all(&d).unwrap();
}

/// アプリ連動の口の段2：名乗った口のアプリ（`連携\<アプリID>pp.json`）を並べ、
/// 作者が「確定した字を送る」を入れた口だけを `連携\許す.json` に書く。ほかの口の、ほかの種類の許しは消さない
#[test]
fn links_lists_the_named_apps_and_writes_only_the_grants() {
    let base = std::env::temp_dir().join(format!("rittoku-links-{}", std::process::id()));
    let new = base.join("rittoku-ime");
    let link = new.join("連携");
    let app = |id: &str, body: Value| {
        std::fs::create_dir_all(link.join(id)).unwrap();
        std::fs::write(link.join(id).join("app.json"), body.to_string()).unwrap();
    };
    std::fs::create_dir_all(&new).unwrap();
    let dirs = dirs_under(&base);
    assert_eq!(links_in(&dirs, "links_load", &json!({}))["apps"], json!([]), "名乗った口が無ければ空");
    app("com.example.editor", json!({"v": 1, "appId": "com.example.editor", "name": "エディター", "processes": ["Editor.exe"]}));
    app("com.example.bad", json!({"v": 1, "appId": "com.example.other", "processes": ["X.exe"]}));
    app("Bad ID", json!({"v": 1, "appId": "Bad ID", "processes": ["Y.exe"]}));
    std::fs::write(new.join("integration-current-work.json"), r#"{"v":1}"#).unwrap();
    let r = links_in(&dirs, "links_load", &json!({}));
    assert_eq!(
        r["apps"],
        json!([
            {"appId": "com.example.editor", "name": "エディター", "commit": false},
            {"appId": "novel-ai-assistant", "name": "統合小説執筆環境", "commit": false}
        ]),
        "名乗りが合う口と、前の形の知らせの統合だけ"
    );
    std::fs::write(link.join("許す.json"), r#"{"v":1,"grants":{"com.example.gone":["context"],"novel-ai-assistant":["commit","context"]}}"#).unwrap();
    assert_eq!(links_in(&dirs, "links_load", &json!({}))["apps"][1]["commit"], true);
    let r = links_in(&dirs, "links_save", &json!({"grants": {"com.example.editor": true, "novel-ai-assistant": false, "com.example.bad": true}}));
    assert_eq!(r["apps"][0]["commit"], true);
    let saved: Value = serde_json::from_slice(&std::fs::read(link.join("許す.json")).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({"v": 1, "grants": {"com.example.editor": ["commit"], "com.example.gone": ["context"], "novel-ai-assistant": ["context"]}}),
        "名乗りの無い口へは許しを足さず、ほかの種類は残す"
    );
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(links_in(&[], "links_load", &json!({}))["available"], false);
}

/// 先読み：設定のアプリは `先読み.json` の入れる／切る・モデル・本数・待つ間を読み書きする。
/// 既定は切。本数は 2〜3、待つ間は 0.3〜5秒に収め、ほかの欄（host など）は残す
#[test]
fn lookahead_settings_round_trip_and_default_off() {
    let d = std::env::temp_dir().join(format!("rittoku-saki-settings-{}", std::process::id()));
    let p = d.join("先読み.json");
    let r = saki_in(&p, "saki_load", &json!({}));
    assert_eq!(r, json!({"type": "saki", "enabled": false, "model": "gemma4:e4b", "lines": 3, "wait_ms": 1200, "mode": "lines", "words": 5, "while_typing": true, "status": null, "failed": false}), "無ければ既定（切・文の形・打っている間も小窓を出す）");
    // 非推奨で、既定は切（D0118）：開いただけではファイルを作らず、入切の欄が無い・形が違うファイルも切と読む
    assert!(!p.exists(), "開いただけで設定を作らない");
    std::fs::create_dir_all(&d).unwrap();
    for old in ["{}", r#"{"model":"x"}"#, r#"{"enabled":null}"#, r#"{"enabled":"true"}"#] {
        std::fs::write(&p, old).unwrap();
        assert_eq!(saki_in(&p, "saki_load", &json!({}))["enabled"], false, "{old}");
    }
    let page = include_str!("../../web/index.html");
    assert!(page.contains(r#"<h2 id="saki_head" hidden>先読み（非推奨）</h2>"#));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(&p, r#"{"enabled":false,"host":"localhost","model":"x"}"#).unwrap();
    let r = saki_in(&p, "saki_save", &json!({"enabled": true, "model": " qwen3:8b ", "lines": 9, "wait_ms": 10}));
    assert_eq!((r["enabled"].clone(), r["model"].clone(), r["lines"].clone(), r["wait_ms"].clone()), (json!(true), json!("qwen3:8b"), json!(3), json!(300)));
    let saved: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(saved["host"], "localhost", "ほかの欄は残す");
    assert_eq!(saved["wait_ms"], 300);
    let r = saki_in(&p, "saki_save", &json!({"enabled": false, "model": "", "lines": 2, "wait_ms": 99999}));
    assert_eq!((r["model"].clone(), r["lines"].clone(), r["wait_ms"].clone()), (json!("gemma4:e4b"), json!(2), json!(5000)));
    // 予測の形（次の語を確率で出す形を足して、設定で選ぶ）。句の数は 3〜5、知らない形は文の形
    let r = saki_in(&p, "saki_save", &json!({"enabled": true, "model": "x", "lines": 2, "wait_ms": 800, "mode": "words", "words": 9}));
    assert_eq!((r["mode"].clone(), r["words"].clone(), r["lines"].clone()), (json!("words"), json!(5), json!(2)));
    let r = saki_in(&p, "saki_save", &json!({"enabled": true, "model": "x", "lines": 2, "wait_ms": 800, "mode": "words", "words": 1}));
    assert_eq!(r["words"], 3);
    let r = saki_in(&p, "saki_save", &json!({"enabled": true, "model": "x", "lines": 2, "wait_ms": 800, "mode": "??"}));
    assert_eq!(r["mode"], "lines");
    let saved: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!((saved["mode"].clone(), saved["host"].clone()), (json!("lines"), json!("localhost")));
    // 打っている間の小窓（で既定は入）：切を送ったときだけ切、送られなければ入
    let r = saki_in(&p, "saki_save", &json!({"enabled": true, "model": "x", "lines": 2, "wait_ms": 800, "while_typing": false}));
    assert_eq!(r["while_typing"], false);
    let r = saki_in(&p, "saki_save", &json!({"enabled": true, "model": "x", "lines": 2, "wait_ms": 800}));
    assert_eq!(r["while_typing"], true);
    let _ = std::fs::remove_dir_all(&d);
}

/// ［辞書］のページに「字を探す」欄があり、画面が頼みを送り、答えを描く
#[test]
fn the_dictionary_page_has_the_kanji_search() {
    let i = INDEX.find("<section class=\"page\" data-page=\"dict\">").expect("辞書のページ");
    let j = i + INDEX[i..].find("</section>").expect("辞書のページの終わり");
    let dict = &INDEX[i..j];
    for want in ["<h2>漢字の検索</h2>", "id=\"kanji_yomi\"", "id=\"kanji_min\"", "id=\"kanji_max\"", "id=\"kanji_go\"", "id=\"kanji_rows\""] {
        assert!(dict.contains(want), "{want}");
    }
    assert!(INDEX.contains("type: \"kanji\""));
    assert!(INDEX.contains("msg.type === \"kanji\""));
    // 本物の設定を読まないよう、Page を通さずに答えの作りを呼ぶ
    let r = setsuna_settings::kanji::answer(&json!({"type": "kanji", "yomi": "いき", "max_grade": 1}));
    assert!(r["rows"].as_array().unwrap().iter().any(|x| x["char"] == "生"));
}

/// IME-F-19：［変換］のページに「変換中の文字の線」があり、画面の選びの値を設定が読める
#[test]
fn the_convert_page_has_the_preedit_line() {
    let i = INDEX.find("<section class=\"page\" data-page=\"convert\">").expect("変換のページ");
    let j = i + INDEX[i..].find("</section>").expect("変換のページの終わり");
    assert!(INDEX[i..j].contains("id=\"preedit_line\""));
    assert!(INDEX.contains("segmented(\"preedit_line\", PREEDIT_LINES)"));
    let at = INDEX.find("const PREEDIT_LINES = ").expect("選びの並び") + "const PREEDIT_LINES = ".len();
    let end = at + INDEX[at..].find(';').unwrap();
    let choices: Vec<(setsuna_core::config::PreeditLine, String)> = serde_json::from_str(&INDEX[at..end]).expect("設定が読める値");
    assert_eq!(choices.len(), 4);
    assert_eq!(choices[0].0, setsuna_core::config::PreeditLine::default(), "初めが既定");
}

/// 画面は with_html で読むので安全な頁として扱われず、navigator.clipboard が無い（押しても黙って何も起きない。0.11.5 の窓で見つけた）。
/// 字のコピーは、アプリの側へ頼む（copy）
#[test]
fn the_page_copies_through_the_app() {
    let page = include_str!("../../web/index.html");
    assert!(!page.contains("navigator.clipboard"), "画面からは写せない");
    assert_eq!(page.matches("copyText(").count(), 3, "作り1つと、漢字の検索・辞書チューニングの2つ");
    assert!(page.contains(r#"send({ type: "copy", text })"#));
    assert!(include_str!("../main.rs").contains(r#"action == "copy""#));
}

/// 0.11.7（作者の選び「赤い字で目立たせる」）：保存に失敗した・断られたときの答えには印が付き、画面はその文を赤い太字にする。
/// 文を出す所は say 1つで、うまくいったあとに赤が残らない
#[test]
fn a_save_that_failed_is_shown_in_red() {
    assert_eq!(INDEX.matches("$(\"status\").textContent").count(), 1, "文を出すのは say だけ");
    assert!(INDEX.contains("$(\"status\").classList.toggle(\"failed\", bad)"));
    assert!(INDEX.contains(".bar .status.failed { color: var(--danger)"));
    let dir = std::env::temp_dir().join(format!("rittoku-failed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ok = saki_in(&dir.join("先読み.json"), "saki_save", &json!({"enabled": false}));
    assert_eq!(ok["failed"], json!(false), "{ok}");
    // 置き場の親がファイルなので書けない
    std::fs::write(dir.join("ふさぐ"), "x").unwrap();
    let bad = saki_in(&dir.join("ふさぐ").join("先読み.json"), "saki_save", &json!({"enabled": false}));
    assert_eq!(bad["failed"], json!(true), "{bad}");
    assert!(bad["status"].as_str().unwrap().starts_with("保存できませんでした"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 画面に出る文に、開発の中だけの言い回しを混ぜない（D0051「全製品、次の版から順に」）。
/// 言い換え：版 → バージョン、札 → 更新の情報、控え → バックアップ、置き場 → フォルダー・配布ページ
#[test]
fn the_screen_does_not_use_words_of_the_workshop() {
    const WORDS: [&str; 12] = ["いまの版", "この版", "次の版", "前の版", "新しい版", "版が", "の札", "関所", "控え", "道具", "作業場", "置き場"];
    let shown = |t: &str| !t.starts_with("//") && !t.starts_with("/*") && !t.starts_with('*') && !t.starts_with("<!--");
    for (name, text) in [("index.html", INDEX), ("update.rs", include_str!("../update.rs").split("mod tests").next().unwrap())] {
        for (i, l) in text.lines().enumerate().filter(|(_, l)| shown(l.trim())) {
            // 部品の置き場にあるフォルダーとファイルの名前は、画面の文ではない
            let l = l.split(" // ").next().unwrap().replace("前の版へ戻す.ps1", "").replace("\"前の版\"", "");
            for w in WORDS {
                assert!(!l.contains(w), "{name}:{} に「{w}」：{}", i + 1, l.trim());
            }
        }
    }
}

// 外に起こし直すときの引数の1行が、受け取る側で元の引数に戻る（単語の登録の字に " や \ があっても）
#[cfg(windows)]
#[test]
fn quoted_arguments_come_back_as_they_were() {
    use windows::{core::HSTRING, Win32::UI::Shell::CommandLineToArgvW};
    let args = ["", "学校", "a b", "\"", "C:\\x y\\", "\\\"", "a\\\\\"b"];
    let line = std::iter::once("x.exe".to_string()).chain(args.iter().map(|a| quoted(a))).collect::<Vec<_>>().join(" ");
    let mut n = 0;
    let got: Vec<String> = unsafe {
        let p = CommandLineToArgvW(&HSTRING::from(line), &mut n);
        (1..n as usize).map(|i| (*p.add(i)).to_string().unwrap()).collect()
    };
    assert_eq!(got, args);
}

// 手で流す：Store 版のアプリ（Claude アプリ）のシェルから、窓の出ないプログラムを外で起こす。
// `RITTOKU_OPEN`＝exe、`RITTOKU_OPEN_ARG`＝引数1つ。起きた側が %LOCALAPPDATA% に書いた物が写しへ入らないことは、起こした側で見る
#[cfg(windows)]
#[test]
#[ignore = "Store 版のアプリの中から手で流す"]
fn a_program_opens_outside_the_store_app() {
    assert!(setsuna_core::shared_file::redirected(), "写しへ入る所で流していない");
    assert!(shell_open(std::path::Path::new(&std::env::var("RITTOKU_OPEN").unwrap()), &quoted(&std::env::var("RITTOKU_OPEN_ARG").unwrap())));
}

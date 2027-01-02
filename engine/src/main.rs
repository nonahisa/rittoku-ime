//! novel-ime-core：変換の核を1つのプロセスで動かす。
//!
//! 使い方：
//!   novel-ime-core daemon                 1行ごとの JSON で話す
//!   novel-ime-core convert <読み> [文脈]   1回だけ変換して候補を出す
//!
//! daemon の頼みと返事（どれも "id" を付けて送り、同じ "id" で返る）：
//!   {"reading":"きょう","context":"…"}             → {"candidates":[…],"reading_pos":[…]}   Aster だけ（setsuna-engine.exe と同じ形）
//!   {"analyze":["今日は"]}                          → {"analyses":[[{"surface","reading"}]]}
//!   {"zenz":{"reading","context","cands":[…]}}     → {"scores":[…]}
//!   {"convert":{"reading","context","work","genre","dialect","dialogue","zenz","learn"}} → {"cands":[{"text","src"}],"ms","pref","pref_n"}
//!                                                    試しの画面の /convert と同じ決まり
//!   {"commit":{"reading","text","work"}}           → {"ok":true}            確定を覚える
//!   {"guess":{"text","work"}}                      → {"reading","from","guessed"}   再変換の読み
//!   {"check":{"reading","context","text"}}         → {"notes":[…]}          同音語の知らせ
//!   {"word":{"work","text","reading"}}             → {"added":true}         その場で単語登録
//!   {"info":true}                                  → {"works","genres","dialects","zenz","missing":[{"name","path"}]}
//! 起きたら最初に {"ready":true,…} を1行出す。

use anyhow::Result;
use novel_ime_core::convert::{ConvertReq, Core};
use novel_ime_core::{data, paths, zenz::Zenz, Base};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::time::Instant;

#[derive(Deserialize)]
struct ZenzReq {
    reading: String,
    #[serde(default)]
    context: String,
    cands: Vec<String>,
}
#[derive(Deserialize)]
struct CommitReq {
    reading: String,
    text: String,
    #[serde(default)]
    work: String,
}
#[derive(Deserialize)]
struct GuessReq {
    text: String,
    #[serde(default)]
    work: String,
}
#[derive(Deserialize)]
struct CheckReq {
    reading: String,
    #[serde(default)]
    context: String,
    text: String,
}
#[derive(Deserialize)]
struct WordReq {
    #[serde(default)]
    work: String,
    text: String,
    reading: String,
}

#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    id: u64,
    reading: Option<String>,
    #[serde(default)]
    context: String,
    analyze: Option<Vec<String>>,
    zenz: Option<ZenzReq>,
    convert: Option<ConvertReq>,
    commit: Option<CommitReq>,
    guess: Option<GuessReq>,
    check: Option<CheckReq>,
    word: Option<WordReq>,
    info: Option<bool>,
}

fn load() -> Result<Core> {
    let t0 = Instant::now();
    let base = Base::load(&paths::ort_dylib(), &paths::aster(), Some(&paths::analyzer()))?;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let zp = paths::zenz();
    let zenz = match zp.filter(|z| z.join("packed.onnx").exists()) { Some(z) => Some(Zenz::load(&z, threads)?), None => None };
    eprintln!("[core] 読み込み {:.1}s・zenz {}", t0.elapsed().as_secs_f64(), if zenz.is_some() { "あり" } else { "なし" });
    Ok(Core::new(base, zenz))
}

fn ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0
}

fn respond(core: &mut Core, line: &str) -> Value {
    let req: Request = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => return json!({"error": format!("頼みが読めない：{e}")}),
    };
    let t0 = Instant::now();
    let id = req.id;
    let r: Result<Value> = (|| {
        if let Some(texts) = req.analyze {
            let a: Vec<Value> = texts
                .iter()
                .map(|t| json!(core.base.analyze(t).iter().map(|w| json!({"surface": w.s, "reading": w.r})).collect::<Vec<_>>()))
                .collect();
            return Ok(json!({"analyses": a}));
        }
        if let Some(z) = req.zenz {
            let m = core.zenz.as_mut().ok_or_else(|| anyhow::anyhow!("zenz なし"))?;
            return Ok(json!({"scores": m.scores(&z.reading, &z.context, &z.cands)?}));
        }
        if let Some(q) = req.convert {
            core.retry_unsaved();
            return Ok(serde_json::to_value(core.convert(&q)?)?);
        }
        if let Some(q) = req.commit {
            core.commit(&q.reading, &q.text, &q.work)?;
            return Ok(json!({"ok": true}));
        }
        if let Some(q) = req.guess {
            let (reading, from, guessed) = core.guess_reading(&q.text, &q.work);
            return Ok(json!({"reading": reading, "from": from, "guessed": guessed}));
        }
        if let Some(q) = req.check {
            return Ok(json!({"notes": core.check_homophones(&q.reading, &q.context, &q.text)?}));
        }
        if let Some(q) = req.word {
            return Ok(json!({"added": data::toggle_word(&q.work, &q.text, &q.reading)?}));
        }
        if req.info.is_some() {
            let missing: Vec<_> = paths::missing().into_iter().map(|(n, p)| json!({"name": n, "path": p.display().to_string()})).collect();
            return Ok(json!({"works": data::works(), "genres": data::genres(), "dialects": data::dialects(), "zenz": core.zenz.is_some(), "missing": missing}));
        }
        let reading = req.reading.unwrap_or_default();
        let c = core.base.candidates(&reading, &req.context)?;
        Ok(json!({"candidates": c.iter().map(|x| &x.text).collect::<Vec<_>>(), "reading_pos": c.iter().map(|x| &x.reading_pos).collect::<Vec<_>>()}))
    })();
    match r {
        Ok(Value::Object(mut o)) => {
            o.insert("id".into(), json!(id));
            o.entry("ms").or_insert(json!(ms(t0)));
            Value::Object(o)
        }
        Ok(v) => json!({"id": id, "value": v}),
        Err(e) => json!({"id": id, "error": format!("{e:#}")}),
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // 起こし役（中継が Store 版のアプリの中にいるとき、crate::winproc::spawn_breakaway でこれを起こす）：残りの引数で親をふつうに起こし、すぐ終わる。
    // この起こし役の子は、Store 版のアプリの仕組みの外で起きる
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("--launch-outside") {
        let exe = std::env::current_exe()?;
        let rest: Vec<&std::ffi::OsStr> = args[2..].iter().map(std::ffi::OsStr::new).collect();
        setsuna_pipe::win::spawn_detached(&exe, &rest, exe.parent(), None)?;
        return Ok(());
    }
    // ほかのプログラムを、Store 版のアプリの仕組みの外で起こす（本物の IME で打つ試しの台本が、Claude アプリのターミナル欄から流されたとき。
    // 中から送ったキーは Chrome などへ届かないため）。
    //   run-outside <プログラム> [引数…]：中にいれば、起こし役（--launch-program-outside）を外へ出す指定で起こし、起こし役がプログラムを起こす。外にいれば、そのまま起こす
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("--launch-program-outside") {
        let prog = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_default());
        let rest: Vec<&std::ffi::OsStr> = args[3..].iter().map(std::ffi::OsStr::new).collect();
        novel_ime_core::winproc::spawn_hidden(&prog, &rest)?;
        return Ok(());
    }
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("run-outside") {
        let Some(prog) = args.get(2) else {
            eprintln!("使い方：novel-ime-core run-outside <プログラム> [引数…]");
            std::process::exit(2);
        };
        if novel_ime_core::winproc::in_package() {
            let exe = std::env::current_exe()?;
            let mut la: Vec<&std::ffi::OsStr> = vec![std::ffi::OsStr::new("--launch-program-outside"), std::ffi::OsStr::new(prog)];
            la.extend(args[3..].iter().map(std::ffi::OsStr::new));
            // 起こし役がプログラムを起こせなければ、起こせたとは言わない（設定のアプリは、この値を見て中で開くかを決める）
            if let Some(code) = novel_ime_core::winproc::spawn_breakaway_wait(&exe, &la, exe.parent(), 10_000)?.filter(|c| *c != 0) {
                println!("{}", json!({"outside": false, "via": "breakaway", "code": code}));
                std::process::exit(1);
            }
            println!("{}", json!({"outside": true, "via": "breakaway"}));
        } else {
            let rest: Vec<&std::ffi::OsStr> = args[3..].iter().map(std::ffi::OsStr::new).collect();
            novel_ime_core::winproc::spawn_hidden(std::path::Path::new(prog), &rest)?;
            println!("{}", json!({"outside": true, "via": "direct"}));
        }
        return Ok(());
    }
    // IME の殻（setsuna の TSF の部品）から setsuna-engine の代わりに起こされたとき（--manifest が付く）
    if args.iter().any(|x| x == "--manifest" || x.starts_with("--manifest=")) {
        if args.get(1).is_some_and(|x| x == "serve") {
            novel_ime_core::paths::drop_inherited_trial();
        }
        let ca = novel_ime_core::compat::Args::parse(&args[2..]);
        match args.get(1).map(String::as_str) {
            #[cfg(windows)]
            Some("serve") => return novel_ime_core::compat::serve(ca),
            // 殻が自分の子として起こした（共通の核につなげなかった）とき。Store 版のアプリの中ではモデルが見えないので、親へ渡す中継になる
            #[cfg(windows)]
            _ if novel_ime_core::winproc::in_package() => return novel_ime_core::relay::stdio(ca),
            _ => {
                let (mut eng, ready) = novel_ime_core::compat::load(&ca)?;
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                writeln!(out, "{ready}")?;
                out.flush()?;
                for line in BufReader::new(std::io::stdin().lock()).lines() {
                    let line = line?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    writeln!(out, "{}", eng.respond(&line))?;
                    out.flush()?;
                }
                return Ok(());
            }
        }
    }
    match args.get(1).map(String::as_str) {
        Some("daemon") => {
            let mut core = load()?;
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            writeln!(out, "{}", json!({"ready": true, "zenz": core.zenz.is_some()}))?;
            out.flush()?;
            for line in BufReader::new(std::io::stdin().lock()).lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                writeln!(out, "{}", respond(&mut core, &line))?;
                out.flush()?;
            }
        }
        Some("convert") => {
            let mut core = load()?;
            let q = json!({"id": 0, "convert": {"reading": args.get(2).cloned().unwrap_or_default(), "context": args.get(3).cloned().unwrap_or_default()}});
            println!("{}", respond(&mut core, &q.to_string()));
        }
        // 作品の一覧（1行に1つ、UTF-8）と、いまの作品。IME で使う作品を、試しの画面を起こさずに選ぶため（`作品を選ぶ.ps1`）
        Some("works") => {
            let st = data::state();
            println!("{}", json!({"works": data::works(), "work": st.work, "genre": st.genre, "dialect": st.dialect}));
        }
        // いまの作品を替える：set-work <作品（空で作品なし）> [ジャンル] [方言]。ジャンルと方言を渡さないときは、同じ作品なら前のまま、違う作品なら空
        Some("set-work") => {
            let work = args.get(2).cloned().unwrap_or_default();
            if !work.is_empty() && !data::works().contains(&work) {
                eprintln!("その作品は見つかりません：{work}");
                std::process::exit(1);
            }
            let mut st = data::state();
            let same = st.work == work;
            st.genre = args.get(3).cloned().unwrap_or_else(|| if same { st.genre.clone() } else { String::new() });
            st.dialect = args.get(4).cloned().unwrap_or_else(|| if same { st.dialect.clone() } else { String::new() });
            st.work = work;
            // 作者の手で選んだ時刻。次に打ったアプリに結びつく（`pick.rs` の `manual_for`）。作品なしを選んだときも、そのアプリの覚えを消すために時刻を書く
            st.work_at = chrono::Local::now().to_rfc3339();
            data::save_state(&st)?;
            println!("{}", json!({"work": st.work, "genre": st.genre, "dialect": st.dialect}));
        }
        // 文章から覚える（textlearn）：
        //   learn-text [--work <作品>] [--name <名前>] <ファイルかフォルダー…|->：.txt・.md を読み（フォルダーは中まで。「.」で始まるものは外す）、「-」は標準入力（コピーした文章）
        //   text-sources [--work <作品>]：渡した文章の一覧　forget-text [--work <作品>] <印>：その文章から覚えたものを消す
        // 出すのは数だけ（本文は出さない）。作品を言わなければ、いまの作品
        Some(cmd @ ("learn-text" | "text-sources" | "forget-text")) => {
            let mut rest: Vec<String> = args[2..].to_vec();
            let work = match rest.iter().position(|a| a == "--work") {
                Some(i) if i + 1 < rest.len() => {
                    let w = rest.remove(i + 1);
                    rest.remove(i);
                    w
                }
                _ => data::state().work,
            };
            let work = data::uid_aliases().get(&work).cloned().unwrap_or(work);
            // --name <名前>：標準入力の文章の名前（設定のアプリがファイルの名前を渡す。同じ名前をもう一度渡すと入れ替える）
            let stdin_name = match rest.iter().position(|a| a == "--name") {
                Some(i) if i + 1 < rest.len() => {
                    let n = rest.remove(i + 1);
                    rest.remove(i);
                    Some(n)
                }
                _ => None,
            };
            use novel_ime_core::textlearn;
            match cmd {
                "text-sources" => {
                    let v: Vec<_> = textlearn::list(&work).into_iter().map(|(t, n, at, c, k)| json!({"tag": t, "name": n, "at": at, "chars": c, "keys": k})).collect();
                    println!("{}", json!({"work": work, "sources": v}));
                }
                "forget-text" => {
                    let tag = rest.first().cloned().unwrap_or_default();
                    println!("{}", json!({"work": work, "forgot": textlearn::forget(&work, &tag)?}));
                }
                _ => {
                    if rest.is_empty() {
                        eprintln!("使い方：learn-text [--work <作品>] <ファイルかフォルダー…|->");
                        std::process::exit(2);
                    }
                    let mut files: Vec<(String, String)> = vec![];
                    fn walk(p: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
                        if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')) {
                            return;
                        }
                        if p.is_dir() {
                            if let Ok(rd) = std::fs::read_dir(p) {
                                let mut v: Vec<_> = rd.flatten().map(|e| e.path()).collect();
                                v.sort();
                                for q in v {
                                    walk(&q, out);
                                }
                            }
                        } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("txt") || x.eq_ignore_ascii_case("md")) {
                            out.push(p.to_path_buf());
                        }
                    }
                    for a in &rest {
                        if a == "-" {
                            let mut s = String::new();
                            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                            files.push((stdin_name.clone().unwrap_or_else(|| format!("コピーした文章 {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"))), s.trim_start_matches('\u{feff}').to_string()));
                        } else {
                            let mut ps = vec![];
                            walk(std::path::Path::new(a), &mut ps);
                            for p in ps {
                                let full = std::fs::canonicalize(&p).unwrap_or(p.clone()).to_string_lossy().trim_start_matches(r"\\?\").to_string();
                                files.push((full, String::from_utf8_lossy(&std::fs::read(&p)?).trim_start_matches('\u{feff}').to_string()));
                            }
                        }
                    }
                    // 解析器だけを使う（zenz は読まない）
                    let base = Base::load(&paths::ort_dylib(), &paths::aster(), Some(&paths::analyzer()))?;
                    let an = |s: &str| base.analyze(s);
                    let mut out = vec![];
                    for (name, text) in &files {
                        let r = textlearn::learn(&work, name, text, &an)?;
                        out.push(json!({"tag": r.tag, "name": name, "chars": r.chars, "words": r.words, "keys": r.keys}));
                    }
                    println!("{}", json!({"work": work, "learned": out}));
                }
            }
        }
        // 語を登録する：add-word <語> <読み>（いまの作品に。作品を選んでいないときは作品によらない登録）。IME の殻からは登録できないので、そのための口（`単語を登録する.ps1`）。
        // 同じ語がもう登録してあれば何もしない（試しの画面の登録は、同じ語を2回送ると外れる）
        Some("add-word") => {
            let (text, reading) = (args.get(2).cloned().unwrap_or_default(), novel_ime_core::hira(args.get(3).map(String::as_str).unwrap_or("")));
            let work = data::state().work;
            // 作品の番号の名前へ移した作品なら、その名前のファイルへ（計画 4.3）
            let work = data::uid_aliases().get(&work).cloned().unwrap_or(work);
            if data::user_words(&work).iter().any(|(w, r)| *w == text && *r == reading) {
                println!("{}", json!({"added": false, "already": true, "work": work}));
            } else {
                match data::toggle_word(&work, &text, &reading) {
                    Ok(added) => println!("{}", json!({"added": added, "already": false, "work": work})),
                    Err(e) => {
                        eprintln!("登録できません：{e:#}");
                        std::process::exit(1);
                    }
                }
            }
        }
        // 学習の受け渡し（同期のアプリができるまでのつなぎ）：
        //   sync-out [--again] [--max <バイト>]：前に渡したところから増えた、この機械の学習と登録した語の出来事を、決まった欄だけの文字で出す（既定 6000 バイトまで）
        //   sync-in <ファイル>：ほかの機械から受け取った文字を足す（同じ行は2回足さない。動いている核は次の頼みで読み直す）
        //   sync-info：この機械の ID と、記録の数
        //   sync-out --all [--file <先>]：この機械の出来事の全部の写し（拡張機能が運ぶ物。上限なし・印は動かさない）。--file なら先へ書く（書き終えてから名前を替える）
        //   sync-out --work <作品の番号>｜--all --day [--file <先>]：時刻を日付に丸めた写し（頭の行は `#novel-ime-sync 2`。0.13.0 までのエンジンは断る）。--work はその作品の分だけ
        //   sync-in --work <作品の番号> <ファイル>：作品の分の写しから、その作品の行だけを足す
        Some("sync-out") if args.iter().any(|a| a == "--work" || a == "--day") => {
            let after = |k: &str| args.iter().position(|a| a == k).map(|i| args.get(i + 1).cloned().unwrap_or_default());
            let (work, file) = (after("--work"), after("--file"));
            if work.is_none() && !args.iter().any(|a| a == "--all") || file.as_deref() == Some("") {
                eprintln!("使い方：sync-out --work <作品の番号> [--file <先>] | sync-out --all --day [--file <先>]");
                std::process::exit(2);
            }
            let c = novel_ime_core::record::export_day(work.as_deref())?;
            match file {
                Some(f) => {
                    let tmp = format!("{f}.書きかけ");
                    std::fs::write(&tmp, c.text.as_bytes())?;
                    std::fs::rename(&tmp, &f)?;
                }
                None => {
                    print!("{}", c.text);
                    std::io::stdout().flush()?;
                }
            }
            eprintln!("{}", json!({"lines": c.lines, "rest": 0, "long_skipped": c.long, "sentence_skipped": c.sentence, "gone_skipped": c.gone}));
        }
        Some("sync-out") => {
            let again = args.iter().any(|a| a == "--again");
            let max = args.iter().position(|a| a == "--max").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(6000);
            let file = args.iter().position(|a| a == "--file").and_then(|i| args.get(i + 1)).cloned();
            let (text, sent, rest, long, mark) = if args.iter().any(|a| a == "--all") {
                let (t, s, l) = novel_ime_core::record::export_all()?;
                (t, s, 0, l, None)
            } else {
                let (t, s, r, l, m) = novel_ime_core::record::export(max, again)?;
                (t, s, r, l, Some(m))
            };
            match file {
                Some(f) => {
                    let tmp = format!("{f}.書きかけ");
                    std::fs::write(&tmp, text.as_bytes())?;
                    std::fs::rename(&tmp, &f)?;
                }
                None => {
                    print!("{text}");
                    std::io::stdout().flush()?;
                }
            }
            if let Some(m) = &mark {
                novel_ime_core::record::mark_sent(m)?;
            }
            eprintln!("{}", json!({"lines": sent, "rest": rest, "long_skipped": long}));
        }
        Some("sync-in") => {
            // --work はどこに書いてもよい（見落とすと、作品の限りなしで全部を足してしまう）。余った引数は断る
            let at = args.iter().position(|a| a == "--work");
            let work = at.map(|i| args.get(i + 1).cloned().unwrap_or_default());
            let files: Vec<&String> = args.iter().enumerate().skip(2).filter(|(i, _)| at.is_none_or(|a| *i != a && *i != a + 1)).map(|(_, a)| a).collect();
            let [p] = files[..] else {
                eprintln!("使い方：sync-in <受け取った文字のファイル> | sync-in --work <作品の番号> <ファイル>");
                std::process::exit(2);
            };
            let text = String::from_utf8_lossy(&std::fs::read(p)?).to_string();
            let done = match &work {
                Some(w) => novel_ime_core::record::import_work(w, &text),
                None => novel_ime_core::record::import(&text),
            };
            match done {
                Ok((added, dup, own, bad)) => println!("{}", json!({"added": added, "already": dup, "own": own, "bad": bad})),
                Err(e) => {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
            }
        }
        // 辞書チューニング：mcp は手元の stdio の MCP サーバー（読む・案を置くだけ。既定は切）。
        // dict-apply・dict-reject・dict-restore・dict-backups は、設定のアプリが作者の操作で呼ぶ（AI の道具には無い）
        Some("mcp") => novel_ime_core::tune::serve_mcp(&load),
        // dict-measure <案>：その案の作品で、当てる前と当てたつもりの1位の当たり（設定のアプリの「測る」。数分かかることがある）
        Some("dict-measure") => {
            let id = args.get(2).cloned().unwrap_or_default();
            let mut core = load()?;
            match novel_ime_core::tune::measure_proposal(&id, &mut core) {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!("{}", json!({"error": e}));
                    std::process::exit(1);
                }
            }
        }
        Some(cmd @ ("dict-apply" | "dict-reject" | "dict-restore" | "dict-backups" | "dict-config" | "dict-proposals")) => {
            let arg = args.get(2).map(String::as_str).unwrap_or("");
            let r = match cmd {
                "dict-config" => novel_ime_core::tune::config(args.get(2).map(String::as_str)),
                "dict-proposals" => novel_ime_core::tune::all_proposals(),
                "dict-apply" => novel_ime_core::tune::apply(arg),
                "dict-reject" => novel_ime_core::tune::reject(arg),
                "dict-restore" => novel_ime_core::tune::restore(arg),
                _ => Ok(novel_ime_core::tune::backups()),
            };
            match r {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!("{}", json!({"error": e}));
                    std::process::exit(1);
                }
            }
        }
        // このプロセスの見え方：Store 版のアプリの仕組みの中か・置き場が見えるか（確かめる.ps1 と、殻の中の様子を見るため）
        Some("diag") => {
            #[cfg(windows)]
            let pkg = novel_ime_core::winproc::in_package();
            #[cfg(not(windows))]
            let pkg = false;
            let see = |p: std::path::PathBuf| json!({"path": p.display().to_string(), "visible": std::fs::metadata(&p).is_ok()});
            let s = json!({"in_package": pkg, "ort": see(paths::ort_dylib()), "state": see(paths::state()), "learn": see(paths::learn_dir())}).to_string();
            // diag <ファイル>：そこへも書く（画面の無い所から起こしたとき）
            if let Some(f) = args.get(2) {
                std::fs::write(f, &s)?;
            }
            println!("{s}");
        }
        // typo-probe <読み>…：読みと、打ち間違いを直した読みごとに、Aster の1位・点・解析器の語の数と辞書に無い語の数を出す（「もしかして」の決まりを決めるため）
        Some("typo-probe") => {
            let mut core = load()?;
            for r in &args[2..] {
                let mut rows = vec![];
                for v in std::iter::once(r.clone()).chain(novel_ime_core::convert::typo_variants(r)) {
                    let t = Instant::now();
                    // 文脈は NOVEL_IME_PROBE_CONTEXT で渡せる（アプリが前の字を渡すときの点を見るため）
                    let ctx = novel_ime_core::paths::var("NOVEL_IME_PROBE_CONTEXT").unwrap_or_default();
                    let c = core.base.candidates(&v, &ctx)?;
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    let Some(top) = c.iter().find(|c| novel_ime_core::text::passes(&c.text, &v)).or(c.first()) else { continue };
                    let toks = core.base.tokens(&top.text).unwrap_or_default();
                    let unk = toks.iter().filter(|t| t.reading.is_none()).count();
                    rows.push(json!({"読み": v, "1位": top.text, "点": top.score, "語": toks.len(), "辞書に無い": unk, "ms": (ms * 10.0).round() / 10.0}));
                }
                println!("{}", serde_json::to_string(&rows)?);
            }
        }
        // アプリ連動の口：その口のファイルが読めたか。作品の番号・題・時刻だけを出す
        Some("link-check") => {
            let Some(id) = args.get(2) else {
                eprintln!("使い方：link-check <アプリID>");
                std::process::exit(2);
            };
            let r = novel_ime_core::pick::Picker::default().link_report(id);
            println!("{r}");
            if r["ok"] != json!(true) {
                std::process::exit(1);
            }
        }
        // 作品・アプリごとの学習を消す（設定のアプリの［作品・アプリの学習を消去］。D0086）。消さずに `学習\消す前\<時刻>` へ移す。
        //   clear-learning --dry：数えるだけ。出すのは数と移した先だけ
        Some("clear-learning") => {
            let (files, choices) = data::learned_count()?;
            if args.iter().any(|a| a == "--dry") {
                println!("{}", json!({"files": files, "choices": choices}));
            } else {
                let (moved, to, left) = data::clear_learned()?;
                println!("{}", json!({"cleared": true, "files": moved, "left": left, "choices": choices, "backup": to.map(|p| p.display().to_string())}));
            }
        }
        // 覚えた変換の一覧（設定の「最近の学習」。D0221）。新しい順。消す・戻すは、設定のアプリがフロントエンドの学習のファイルへ1行足して頼む（`data::read_choices`）
        Some("learned-list") => println!("{}", json!({"items": data::learned_list()?})),
        // フロントエンドの共通の学習を、エンジンの学習と突き合わせて作品・アプリごとへ振り分ける。
        //   split-learning [--dry]：--dry は数えるだけ。出すのは数だけ（字は出さない）。インストーラーが入れるときに1回呼ぶ
        Some("split-learning") => {
            let dry = args.iter().any(|a| a == "--dry");
            println!("{}", data::split_shell_learning(dry)?);
        }
        Some("sync-info") => {
            let d = novel_ime_core::record::dir();
            let mut files = vec![];
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if let Some(dev) = n.strip_suffix(".jsonl") {
                    files.push(json!({"dev": dev, "lines": novel_ime_core::record::read(&e.path()).len()}));
                }
            }
            println!("{}", json!({"machine": novel_ime_core::record::machine_id(), "dir": d.display().to_string(), "records": files}));
        }
        _ => {
            eprintln!("使い方：novel-ime-core daemon | convert <読み> [文脈] | works | set-work <作品> [ジャンル] [方言] | add-word <語> <読み> | sync-out [--again] [--max <バイト>] | sync-out --all [--day] [--file <先>] | sync-out --work <作品の番号> [--file <先>] | sync-in [--work <作品の番号>] <ファイル> | sync-info");
            std::process::exit(2);
        }
    }
    Ok(())
}

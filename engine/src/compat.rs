//! setsuna-engine.exe と同じ形で答える口（IME の殻〔setsuna の TSF の部品〕から、この核を変換の核として使うため）。
//!
//! 殻は `daemon|serve --manifest <Aster> [--analyzer <解析器>] [--normalize-candidates] [--emit-alignment] … [--pipe <名前>] [--log <ファイル>]`
//! で起こし、1行ごとの JSON で `{"id","reading","context","continue_beam"}`・`{"id","analyze":[…]}` を送ってくる。
//! 返事の形は setsuna-engine と同じ（`candidates`・`candidate_scores`・`candidate_reading_pos`・`engine_ms`、`analyses`）。
//! 候補は、この核の決まり（照らし合わせ・作品辞書・学習・zenz など）で並べたもの。作品は `data::state()` から読む。

use crate::convert::Core;
use crate::zenz::Zenz;
use crate::{data, paths, Base};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use setsuna_artifact::DecodeDefaults;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// 核の知らせ（起きた・見つからない物・zenz を放した／読み直した）。殻が `--log` を付けたときはそのファイル（engine-stderr.log）へ。
/// 中継が起こした親の stderr はどこにも出ないので、eprintln でなくこれを使う
pub fn note(msg: &str) {
    #[cfg(windows)]
    // 記録を開くのは、受け口を包み直した pipe_guard の側（元の say に書くと、開いていない記録へ行って消える。見つけた）
    crate::pipe_guard::say(msg);
    #[cfg(not(windows))]
    eprintln!("[novel-ime-core] {msg}");
}

/// 同じ知らせは1度だけ記録に書く（メモリーに置けないファイルが2つあると、元の守りは直前の1つしか覚えないので、5秒ごとに2行ずつ増え続けた）
#[cfg(windows)]
fn say_once(msg: String) {
    static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&msg) && said.len() < 64 {
        crate::pipe_guard::say(&msg);
        said.push(msg);
    }
}

/// 試しで固まる読み（NOVEL_IME_TEST_HANG。ふだんは無い）
fn test_hang() -> Option<&'static str> {
    static H: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    H.get_or_init(|| crate::paths::var("NOVEL_IME_TEST_HANG").ok().filter(|s| !s.is_empty())).as_deref()
}

/// 頼みの記録の欄（`paths::req_log`。読みや文脈の中身は書かない）
const REQ_HEAD: &str = "時刻	種類	読みの字数	文脈	文脈の字数	zenz	zenzを待ったms	候補の数	ms	誤り	作品の決め方	縦書き	アプリ	試し";
/// 記録がこれより大きくなったら .old へ回す（前の .old は消える）
const REQ_MAX: u64 = 4 << 20;

/// 頼みの記録のアプリの欄：exe の名前だけ（フォルダーなし・小文字・タブと改行なし）。窓の題名は書かない
fn app_for_log(app: Option<&str>) -> String {
    let leaf = app.unwrap_or("").rsplit(['\\', '/']).next().unwrap_or("");
    leaf.chars().filter(|c| !c.is_control()).collect::<String>().to_lowercase()
}

fn write_req(path: &Path, row: &str) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > REQ_MAX) {
        let _ = std::fs::rename(path, path.with_extension("old.tsv"));
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let new = !path.exists();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = if new { writeln!(f, "{REQ_HEAD}
{row}") } else { writeln!(f, "{row}") };
    }
}

/// 起こされたときの引数（setsuna-engine と同じ名前。知らないものは読み飛ばす）
#[derive(Default, Debug)]
pub struct Args {
    pub manifest: Option<PathBuf>,
    pub analyzer: Option<PathBuf>,
    pub ort_dylib: Option<PathBuf>,
    pub pipe: Option<String>,
    pub log: Option<PathBuf>,
    pub exit_after_secs: u64,
    pub emit_alignment: bool,
    pub knobs: DecodeDefaults,
    /// 元の 0.3.0 の読みの直し役（`--corrector`、Nandina）と、そのしきい値（`--corrector-threshold`）。殻が config.toml の
    /// `[engine] corrector_manifest`・`corrector_threshold` から付ける
    pub corrector: Option<PathBuf>,
    pub corrector_threshold: Option<f32>,
    /// モデルを持つ親として起きるか（`--hub`。中継が付けて起こす。殻は付けない）
    pub hub: bool,
    /// 殻が付けた変換の設定（--manifest・--pipe・--log などを除いた残り、付いた順）。親の名前と、親を起こす引数に使う
    pub raw_flags: Vec<String>,
    /// アプリが1打ごとに読むファイル（読み辞書・英日混在の表）。親がメモリーに置いたままにする（元の 030ad8d の `--resident`、くり返せる）。
    /// 答えは替わらないので `raw_flags`（親の名前の元）には入れない：教えられないアプリ（AppContainer）も同じ親を見つける
    pub resident: Vec<PathBuf>,
}

fn flag_bool(v: Option<&str>) -> bool {
    !matches!(v, Some("false") | Some("0"))
}

impl Args {
    pub fn parse(rest: &[String]) -> Self {
        let mut a = Args { exit_after_secs: 600, ..Default::default() };
        let mut i = 0;
        while i < rest.len() {
            let (k, inline) = match rest[i].split_once('=') {
                Some((k, v)) => (k.to_string(), Some(v.to_string())),
                None => (rest[i].clone(), None),
            };
            // 値を取る引数：--x=v か --x v
            let takes = ["--manifest", "--analyzer", "--ort-dylib", "--pipe", "--log", "--exit-after-secs", "--corrector", "--corrector-threshold", "--resident"].contains(&k.as_str());
            let val = if takes && inline.is_none() {
                i += 1;
                rest.get(i).cloned()
            } else {
                inline.clone()
            };
            let v = val.as_deref();
            if !["--manifest", "--pipe", "--log", "--exit-after-secs", "--hub", "--resident"].contains(&k.as_str()) {
                match (&inline, takes) {
                    (None, true) => {
                        a.raw_flags.push(k.clone());
                        a.raw_flags.extend(val.clone());
                    }
                    _ => a.raw_flags.push(rest[i].clone()),
                }
            }
            match k.as_str() {
                "--hub" => a.hub = true,
                "--resident" => a.resident.extend(v.filter(|x| !x.is_empty()).map(PathBuf::from)),
                "--manifest" => a.manifest = v.map(PathBuf::from),
                "--analyzer" => a.analyzer = v.map(PathBuf::from),
                "--corrector" => a.corrector = v.filter(|x| !x.is_empty()).map(PathBuf::from),
                "--corrector-threshold" => a.corrector_threshold = v.and_then(|x| x.parse().ok()),
                "--ort-dylib" => a.ort_dylib = v.map(PathBuf::from),
                "--pipe" => a.pipe = v.map(String::from),
                "--log" => a.log = v.map(PathBuf::from),
                "--exit-after-secs" => a.exit_after_secs = v.and_then(|x| x.parse().ok()).unwrap_or(600),
                "--emit-alignment" => a.emit_alignment = flag_bool(v),
                // 元の 0.3.2（55bea78）で候補の正規化・記号の分割の設定が消えた（manifest の値だけ）。前のフロントエンドが渡しても止まらないよう、読んで捨てる
                "--normalize-candidates" | "--symbol-split" => {}
                "--symbol-token" => a.knobs.symbol_token = Some(flag_bool(v)),
                // 元の 11365a6 で数字分割（digit_split）が消えた。前のフロントエンドが渡しても止まらないよう、読んで捨てる
                "--digit-split" => {}
                "--beam-width" => a.knobs.beam_width = v.and_then(|x| x.parse().ok()),
                "--top-k" => a.knobs.top_k = v.and_then(|x| x.parse().ok()),
                "--top-k-per-step" => a.knobs.top_k_per_step = v.and_then(|x| x.parse().ok()),
                "--max-context" => a.knobs.max_context = v.and_then(|x| x.parse().ok()),
                "--vocab-blacklist" => {
                    a.knobs.vocab_blacklist = Some(v.map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default())
                }
                _ => {}
            }
            i += 1;
        }
        a
    }
}

/// ONNX Runtime の置き場を選ぶ。殻が渡した道（config.toml の ort_dylib）→ 場所.json・環境変数（`paths::ort_dylib`）→ 核の exe の隣、の順に、ファイルが見えるものを使う。
/// 殻が渡した道が見えなかったときは、訳（OS の答え）を記録に書く（ノートPCで、殻から起きた核だけが「見つからない」で止まった）
fn pick_ort(explicit: Option<PathBuf>) -> PathBuf {
    let next_to_exe = std::env::current_exe().ok().map(|e| e.with_file_name("onnxruntime.dll"));
    let tries: Vec<(&str, PathBuf)> = [("殻が渡した道", explicit), ("場所.json", Some(paths::ort_dylib())), ("核の隣", next_to_exe)]
        .into_iter()
        .filter_map(|(n, p)| p.map(|p| (n, p)))
        .collect();
    for (i, (name, p)) in tries.iter().enumerate() {
        match std::fs::metadata(p) {
            Ok(m) if m.is_file() => {
                if i > 0 {
                    note(&format!("ONNX Runtime：{}（{}）を使う", name, p.display()));
                }
                return p.clone();
            }
            Ok(_) => note(&format!("ONNX Runtime が{}にファイルとして無い：{}", name, p.display())),
            Err(e) => note(&format!(
                "ONNX Runtime が{}で見えない：{}（{e}・LOCALAPPDATA={}）",
                name,
                p.display(),
                std::env::var("LOCALAPPDATA").unwrap_or_default()
            )),
        }
    }
    tries.into_iter().next().map(|(_, p)| p).unwrap_or_else(paths::ort_dylib)
}

/// 核を読み込み、殻が待つ ready の行を作る
pub fn load(a: &Args) -> Result<(Engine, String)> {
    let t0 = Instant::now();
    let manifest = a.manifest.clone().unwrap_or_else(paths::aster);
    // 殻が解析器を指さないときも、この核の決まり（作品辞書の差し込みなど）に要るので読む
    let analyzer = a.analyzer.clone().unwrap_or_else(paths::analyzer);
    let zp = paths::zenz();
    // ONNX Runtime を使うのは zenz だけ（変換と直し役は自前の計算）。zenz が無ければ探さず読まない（0.8.0-beta.2：配る物から onnxruntime.dll を外した）
    let has_zenz_files = zp.as_ref().is_some_and(|z| z.join("packed.onnx").exists());
    let ort = if has_zenz_files { pick_ort(a.ort_dylib.clone()) } else { PathBuf::new() };
    let base = Base::load_with_corrector(&ort, &manifest, Some(&analyzer), &a.knobs, a.corrector.as_deref(), a.corrector_threshold)
        .context("変換の核を読み込めない")?;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    // IME の殻と使うときは、zenz のスレッドを4つまでにする（Aster と取り合うと遅くなる。測った）
    let zenz = match zp.clone().filter(|z| z.join("packed.onnx").exists()) { Some(z) => Some(Zenz::load(&z, threads.min(4))?), None => None };
    let cfg = &base.session.config;
    let base_corrector = base.session.corrector().map(|(p, t)| (p.to_path_buf(), t));
    let ready = json!({
        "ready": true,
        "version": concat!("novel-ime-core ", env!("CARGO_PKG_VERSION")),
        "artifact_format": "native-int8", // 0.3.0 の作りのエンジンは自前の計算の重み（safetensors）だけを読む。元の setsuna-engine の名乗りと同じ
        "beam_width": cfg.beam_width,
        "top_k": cfg.max_candidates,
        "analyzer": true,
        // 元の setsuna-engine の名乗りと同じ欄（直し役の道としきい値。無ければ null）
        "corrector": base_corrector.as_ref().map(|c| c.0.display().to_string()),
        "corrector_threshold": base_corrector.as_ref().map(|c| c.1).filter(|t| t.is_finite()),
    })
    .to_string();
    note(&format!("起きた：読み込み {:.1}s・zenz {}", t0.elapsed().as_secs_f64(), if zenz.is_some() { "あり" } else { "なし" }));
    // 見つからない物は、黙ってその働きなしで動くので、ここで知らせる（ふだん使いの課題⑦）
    for (name, p) in paths::missing() {
        note(&format!("見つからない：{name}（{}）。この分の働きなしで動く", p.display()));
    }
    let st = data::state();
    if !st.work.is_empty() && !data::works().contains(&st.work) {
        note(&format!("いまの作品が作品のフォルダーに見つからない（{}）。作品辞書・台詞の語なしで動く。作品を選ぶ.ps1 で選び直す", paths::state().display()));
    }
    let mut core = Core::new(base, zenz);
    core.zenz_top = 5; // 打鍵ごとに呼ばれるので5件（10件と比べて1位の当たりは1ポイント足らず下がるだけ）
    let idle_secs = crate::paths::var("NOVEL_IME_ZENZ_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
    let has_zenz = core.zenz.is_some();
    Ok((
        Engine {
            core,
            emit_alignment: a.emit_alignment,
            zenz_dir: zp.unwrap_or_default(),
            zenz_threads: threads.min(4),
            zenz_idle: std::time::Duration::from_secs(idle_secs),
            last: Instant::now(),
            dropped: false,
            loading: None,
            had_zenz: has_zenz,
            req_log: crate::paths::var_os("NOVEL_IME_REQLOG").map(PathBuf::from),
            links: (a.hub || crate::paths::var_os("RITTOKU_LINK_PIPE").is_some()).then(crate::link::start),
        },
        ready,
    ))
}

pub struct Engine {
    pub core: Core,
    emit_alignment: bool,
    // 打たないあいだ zenz を放す（10分。NOVEL_IME_ZENZ_IDLE_SECS で替えられる）。次に打ち始めたら裏で読み直す
    zenz_dir: PathBuf,
    zenz_threads: usize,
    zenz_idle: std::time::Duration,
    last: Instant,
    dropped: bool,
    loading: Option<std::sync::mpsc::Receiver<Result<Zenz>>>,
    had_zenz: bool,
    /// 頼みの記録を書く先（親として動くときと、NOVEL_IME_REQLOG を付けたとき）
    pub req_log: Option<PathBuf>,
    /// アプリ連動の口の段2：確定の知らせを渡す客（親のときと、試しの RITTOKU_LINK_PIPE のとき）
    links: Option<crate::link::Links>,
}

impl Engine {
    /// 放した zenz を、打ち始めたときに裏で読み直す。スペースのときは、読み終わるのを待つ
    fn wake_zenz(&mut self, need: bool) {
        if self.dropped && self.loading.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let (dir, th) = (self.zenz_dir.clone(), self.zenz_threads);
            std::thread::spawn(move || {
                let _ = tx.send(Zenz::load(&dir, th));
            });
            self.loading = Some(rx);
        }
        if let Some(rx) = &self.loading {
            let got = if need { rx.recv().ok() } else { rx.try_recv().ok() };
            if let Some(z) = got {
                match z {
                    Ok(z) => {
                        self.core.zenz = Some(z);
                        note("zenz を読み直した");
                    }
                    Err(e) => {
                        // 読み直せなければ、そのあとは zenz なしで動く（何度も読みに行かない）
                        self.had_zenz = false;
                        note(&format!("zenz を読み直せない：{e:#}。このあとは zenz なしで動く"));
                    }
                }
                self.loading = None;
                self.dropped = false;
            }
        }
    }
}

/// 解析の頼みの1つ。前のフロントエンドは字だけ、元の 5117a11 からは前の文と打った読みを添えた形
/// （`{"text","context","reading"}`。元のエンジンの Analyze と同じ受け方）
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(untagged)]
enum AnalyzeItem {
    Text(String),
    In {
        text: String,
        #[serde(default)]
        context: String,
        #[serde(default)]
        reading: Option<String>,
        /// 再変換の読みを頼む（フロントエンドの再変換だけが付ける）：覚えた確定・ルビ・登録した語・作品辞書から読みを引けたら、
        /// 字を丸ごと1語にして返す。引けなければ、ふつうの解析
        #[serde(default)]
        reconvert: bool,
    },
}

/// 解析に添える前の文の字数の上限（元のエンジンの MAX_CONTEXT_CHARS と同じ）
const ANALYZE_CONTEXT_CHARS: usize = 4096;

/// `s` の終わりの `max` 字
fn tail(s: &str, max: usize) -> &str {
    if max == 0 {
        return "";
    }
    match s.char_indices().rev().nth(max - 1) {
        Some((i, _)) => &s[i..],
        None => s,
    }
}

#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    context: String,
    reading: Option<String>,
    #[serde(default)]
    continue_beam: usize,
    analyze: Option<Vec<AnalyzeItem>>,
    /// オリジナルIME の殻が足す：いま打っているアプリのプロセス名と、前面の窓の題名（題名はどこにも書かない。計画 4.1）
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    title: Option<String>,
    /// 殻がスペースのときに送る「もしかして」の確かめ直し
    #[serde(default)]
    recheck: bool,
    /// 試しの窓からの頼み（フロントエンドが RITTOKU_TRIAL=1 のプロセスの中で付ける）
    #[serde(default)]
    trial: bool,
    /// 殻が、手が止まったあとに送る zenz での並べ直し
    #[serde(default)]
    reorder: bool,
    /// 設定で「日付・時刻の変換候補」を切ってある（前のフロントエンドは付けない）
    #[serde(default)]
    no_dates: bool,
    /// 設定で「関西弁の候補」を入れてある（D0207。前のフロントエンドは付けない）
    #[serde(default)]
    kansai: bool,
    /// 確定した字を Backspace で消した直後の打ち始め（D0304。前のフロントエンドは付けない）
    #[serde(default)]
    erased: bool,
    /// 確定の知らせ（アプリ連動の口の段2。`{"commit":{"text","reading","app","private"}}`）。答えは `{"id":N,"ok":true}` だけ
    #[serde(default)]
    notice: Option<Value>,
    /// 音訓と学年から字を探す（`{"kanji":{"yomi","min_grade","max_grade","limit"}}`）。答えは `{"id","kanji":[{"char","old","grade","on","kun","match","reading"}]}`
    #[serde(default)]
    kanji: Option<Value>,
}

/// 字を探す頼みの答え（`kanji` モジュール。読みの中身は頼みの記録に書かない）
fn kanji_answer(id: u64, q: &Value, t0: Instant) -> String {
    let grade = |k: &str| q.get(k).and_then(Value::as_u64).map(|g| g.min(7) as u8);
    let query = crate::kanji::Query {
        yomi: q.get("yomi").and_then(Value::as_str).unwrap_or("").to_string(),
        min_grade: grade("min_grade"),
        max_grade: grade("max_grade"),
    };
    let limit = q.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
    let hits: Vec<Value> = crate::kanji::search(&query)
        .into_iter()
        .take(limit)
        .map(|h| {
            json!({
                "char": h.kanji.ch.to_string(),
                "old": h.kanji.old,
                "grade": h.kanji.grade,
                "on": h.kanji.on,
                "kun": h.kanji.kun,
                "match": match h.by { crate::kanji::Match::Exact => "exact", crate::kanji::Match::Prefix => "prefix" },
                "reading": h.reading,
            })
        })
        .collect();
    json!({"id": id, "kanji": hits, "engine_ms": t0.elapsed().as_secs_f64() * 1000.0}).to_string()
}

impl Engine {
    /// 確定の知らせ（アプリ連動の口の段2、案 5.1）。送らない時：private・試しの身なり・試しの作品（test-）・許された口が無い。
    /// どの時も中身はどこにも書かず、頼みの記録には「知らせ」の行（渡せた客の数だけ）を書く
    fn notice(&mut self, id: u64, n: &Value, trial: bool, t0: Instant) -> String {
        let app = n.get("commit").or_else(|| n.get("retract")).and_then(|c| c.get("app")).and_then(Value::as_str).unwrap_or("");
        let mut sent = 0;
        if !trial {
            self.core.heard(n);
        }
        // 本物の IME で打つ試しと、試しの作品の字は送らない
        if let (Some(links), false) = (self.links.clone(), trial || crate::record::is_test_work(&self.core.last_work)) {
            if let Some(o) = crate::link::outgoing(n, &chrono::Local::now().fixed_offset().to_rfc3339()) {
                let targets = self.core.commit_targets(&o.app);
                let line = o.body.to_string();
                sent = targets.iter().map(|t| links.send(t, &line, o.retract)).sum::<usize>();
            }
        }
        // 消した数だけの知らせは、打鍵ごとに来るので記録に書かない
        if let Some(p) = self.req_log.as_ref().filter(|_| n.get("erased").is_none()) {
            let row = format!(
                "{}\t知らせ\t0\t\t0\t\t0.0\t{sent}\t{:.1}\t0\t\t\t{}\t{}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                t0.elapsed().as_secs_f64() * 1000.0,
                app_for_log(Some(app)),
                if trial { "1" } else { "" }
            );
            write_req(p, &row);
        }
        json!({"id": id, "ok": true}).to_string()
    }

    pub fn respond(&mut self, line: &str) -> String {
        let t0 = Instant::now();
        let ms = |t0: Instant| t0.elapsed().as_secs_f64() * 1000.0;
        let req: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => return json!({"id": 0, "candidates": [], "candidate_scores": [], "engine_ms": 0.0, "error": format!("invalid request json: {e}")}).to_string(),
        };
        if let Some(texts) = &req.analyze {
            let mut a: Vec<Value> = vec![];
            for q in texts {
                let tokens = match q {
                    AnalyzeItem::Text(t) => self.core.base.tokens(t),
                    AnalyzeItem::In { text, context, reading, reconvert } => {
                        let known = if *reconvert { self.core.reconversion_reading(text, req.app.as_deref(), req.title.as_deref()) } else { None };
                        if let Some(r) = known {
                            a.push(json!([{"surface": text, "start": 0, "end": crate::text::clen(text), "reading": r}]));
                            continue;
                        }
                        self.core.base.tokens_in(tail(context, ANALYZE_CONTEXT_CHARS), text, reading.as_deref())
                    }
                };
                a.push(json!(tokens.unwrap_or_default()));
            }
            return json!({"id": req.id, "analyses": a, "engine_ms": ms(t0)}).to_string();
        }
        if let Some(n) = &req.notice {
            return self.notice(req.id, n, req.trial, t0);
        }
        if let Some(q) = &req.kanji {
            return kanji_answer(req.id, q, t0);
        }
        let Some(reading) = req.reading else {
            return json!({"id": req.id, "candidates": [], "candidate_scores": [], "engine_ms": 0.0, "error": "missing field `reading`"}).to_string();
        };
        // 試しだけ：この読みが来たら答えずに固まる（中継の番が親を止めて起こし直すかを見る）
        if test_hang().is_some_and(|h| h == reading) {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        }
        self.last = Instant::now();
        let kind = if req.reorder {
            "並べ直し"
        } else if req.recheck {
            "確かめ直し"
        } else if req.continue_beam > 0 {
            "もっと"
        } else if reading.is_empty() {
            "空"
        } else if self.core.same_as_last(&reading) {
            "スペース"
        } else if self.core.typing(&reading) {
            "打鍵"
        } else if self.core.last_reading().map_or(true, |r| crate::convert::new_composition(r, &reading)) {
            "打ち始め"
        } else {
            "打鍵（間あり）"
        };
        let tw = Instant::now();
        if self.had_zenz {
            // 待つのはスペース（同じ読みをもう一度）のときだけ。打ち始めの1打は待たずに、zenz なしで答える
            // 並べ直しは待たない（放したあとなら、読み直しを始めて zenz なしで答え、殻は何も入れ替えない）
            let need = !req.reorder && req.continue_beam == 0 && !reading.is_empty() && (data::state().zenz_live || self.core.same_as_last(&reading));
            self.wake_zenz(need);
        }
        let waited = ms(tw);
        let ans = self.core.engine_answer_full(&reading, &req.context, req.continue_beam, req.app.as_deref(), req.title.as_deref(), crate::convert::Ask { recheck: req.recheck, reorder: req.reorder, trial: req.trial, no_dates: req.no_dates, kansai: req.kansai, erased: req.erased });
        if let Some(p) = &self.req_log {
            let zenz = if self.core.reused {
                "前の答え"
            } else if self.core.zenz_used {
                "使った"
            } else if !self.had_zenz {
                "なし"
            } else if self.core.zenz.is_none() {
                "放したまま"
            } else {
                "使わず"
            };
            let (n, err) = match &ans {
                Ok((c, _)) => (c.len(), 0),
                Err(_) => (0, 1),
            };
            let row = format!(
                "{}	{kind}	{}	{}	{}	{zenz}	{waited:.1}	{n}	{:.1}	{err}	{}	{}	{}	{}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                crate::text::clen(&reading),
                self.core.ctx_from,
                self.core.ctx_len,
                ms(t0),
                self.core.pick_why,
                match self.core.pick_vertical { Some(true) => "縦", Some(false) => "横", None => "" },
                app_for_log(req.app.as_deref()),
                if req.trial { "1" } else { "" }
            );
            write_req(p, &row);
        }
        match ans {
            Ok((cands, pos)) => {
                // 判断2：元と同じ尺度の点（前は全部 0 で、迷う所の下線がほぼ全部の区切りに引かれた）
                let scores = self.core.scores_for(&reading, &cands);
                let mut o = json!({"id": req.id, "candidates": cands, "candidate_scores": scores, "engine_ms": ms(t0)});
                // エンジンが位置を決めた候補の印（フロントエンドは落とさず動かさない）
                if self.core.last_pinned.len() == cands.len() && self.core.last_pinned.iter().any(|&p| p) {
                    o["candidate_pinned"] = json!(self.core.last_pinned);
                }
                if self.emit_alignment {
                    o["candidate_reading_pos"] = json!(pos);
                }
                // いまの学習の鍵（ファイルの名前に使える形）。フロントエンドは自分の学習をこの名前のファイルに分ける
                if !reading.is_empty() {
                    o["learn_key"] = json!(crate::data::safe_name(&self.core.last_work));
                    // この読みに覚えている書き方：候補の窓の「学」の印と、Ctrl+Delete がエンジンだけの覚えにも効くように
                    let learned = self.core.learned_of(&reading, cands.first().map(String::as_str));
                    if !learned.is_empty() {
                        o["learned"] = json!(learned);
                    }
                    // 前の文に合わない同音語：フロントエンドの学習が1番目へ上げないように（D0301）
                    let unfit = self.core.unfit_of(&reading, &cands);
                    if !unfit.is_empty() {
                        o["unfit"] = json!(unfit);
                    }
                }
                // 打っている原稿が縦書きか（原稿エディターの新しい知らせがあるときだけ）。フロントエンドは、字の形では縦書きの原稿を見分けられない
                if let Some(v) = self.core.pick_vertical.filter(|_| !reading.is_empty()) {
                    o["vertical"] = json!(v);
                }
                // 直し役が読みを直したときの直した読み（元の setsuna-engine と同じ欄）
                if let Some((_, fixed)) = self.core.shown_corrected.as_ref().filter(|(typed, _)| *typed == reading) {
                    o["corrected_reading"] = json!(fixed);
                }
                o.to_string()
            }
            Err(e) => json!({"id": req.id, "candidates": [], "candidate_scores": [], "engine_ms": ms(t0), "error": format!("{e:#}")}).to_string(),
        }
    }
}

#[cfg(windows)]
impl setsuna_pipe::server::Service for Engine {
    fn handle(&mut self, line: &str) -> String {
        self.respond(line)
    }
    fn idle(&mut self) -> Option<String> {
        if self.core.zenz.is_some() && self.last.elapsed() >= self.zenz_idle {
            self.core.zenz = None;
            self.dropped = true;
            return Some(format!("zenz を放した（{}秒打たなかった）", self.zenz_idle.as_secs()));
        }
        None
    }
}

/// 名前付きパイプで、ログインの中の IME の殻すべてに答える（setsuna-engine serve と同じ）
#[cfg(windows)]
pub fn serve(a: Args) -> Result<()> {
    // 殻が起こしたものは中継になり、モデルを持つ親（1つだけ）へ頼みを渡す（crate::relay）
    if !a.hub {
        return crate::relay::serve(a);
    }
    let pipe = a.pipe.clone().context("--pipe が無い")?;
    let user = setsuna_pipe::win::user_sid().context("このプロセスのユーザー")?;
    let exit_after = std::time::Duration::from_secs(a.exit_after_secs);
    // 打たないあいだを見る間合い（zenz を放すのは Engine::idle が決める）
    let idle_secs: u64 = crate::paths::var("NOVEL_IME_ZENZ_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
    let idle_after = std::time::Duration::from_secs(idle_secs.clamp(1, 30));
    let log = a.log.clone();
    // 元の受け口を包み直したもの（サンドボックスの客の確定の知らせを止める。セキュリティの確かめ 5）
    crate::pipe_guard::serve(
        setsuna_pipe::server::ServeOptions { pipe_name: pipe, user_sid: user, idle_after, exit_after, log, label: "novel-ime-core 親" },
        move || {
            // 省電力の扱い（EcoQoS）を断る。起きた場所（Store 版のアプリの仕組みの中か）も書く
            let eco = crate::winproc::no_eco_qos();
            let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
            note(&format!(
                "親が起きた場所：Store 版の仕組みの{}・LOCALAPPDATA が{}・省電力の扱いを{}",
                if crate::winproc::in_package() { "中" } else { "外" },
                if std::fs::metadata(&local).is_ok() { "見える" } else { "見えない" },
                if eco { "断った" } else { "断れなかった" }
            ));
            let (mut eng, ready) = load(&a)?;
            // モデルを作業メモリから追い出されにくくする（下限の目安 600MB。ノートPCで 29MB まで減って遅くなった）
            let (prio, ws) = crate::winproc::keep_memory(600);
            note(&format!("作業メモリ：優先度をふつうに{}・下限の目安 600MB を{}", if prio { "した" } else { "できなかった" }, if ws { "伝えた" } else { "伝えられなかった" }));
            // アプリが1打ごとに読むファイルを、親がメモリーに置いたままにする（元の 030ad8d）。作業メモリの下限も、上の目安から固い形に替わる（多くて 512MB・全体の16分の1）
            if !a.resident.is_empty() {
                if let Err(e) = setsuna_pipe::resident::keep(a.resident.clone(), say_once) {
                    note(&format!("メモリーに置いたままにできない：{e}"));
                }
            }
            // 親として動くときは、頼みごとの記録を書く（ふだん使いの課題④）
            eng.req_log.get_or_insert_with(paths::req_log);
            Ok((eng, ready))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::Args;

    #[test]
    fn a_kanji_request_is_answered_from_the_table() {
        let q = serde_json::json!({"yomi": "いき", "max_grade": 3, "limit": 3});
        let a: serde_json::Value = serde_json::from_str(&super::kanji_answer(7, &q, std::time::Instant::now())).unwrap();
        assert_eq!(a["id"], 7);
        let hits = a["kanji"].as_array().unwrap();
        assert!(!hits.is_empty() && hits.len() <= 3);
        assert_eq!(hits[0]["char"], "息");
        assert_eq!(hits[0]["match"], "exact");
        assert!(hits.iter().all(|h| (1..=3).contains(&h["grade"].as_u64().unwrap())));
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    /// 殻が付ける読みの直し役の引数（`--corrector=道`・`--corrector-threshold=4`、空白で区切る形も）を読み、親を起こす引数にも残す
    #[test]
    fn reads_the_corrector_flags_and_passes_them_to_the_parent() {
        let a = Args::parse(&s(&["--manifest", "m.json", "--corrector=c/n.manifest.json", "--corrector-threshold=4"]));
        assert_eq!(a.corrector.as_deref(), Some(std::path::Path::new("c/n.manifest.json")));
        assert_eq!(a.corrector_threshold, Some(4.0));
        assert!(a.raw_flags.contains(&"--corrector=c/n.manifest.json".to_string()));
        let b = Args::parse(&s(&["--corrector", "x.json", "--corrector-threshold", "-1.5"]));
        assert_eq!(b.corrector.as_deref(), Some(std::path::Path::new("x.json")));
        assert_eq!(b.corrector_threshold, Some(-1.5));
        assert_eq!(b.raw_flags, s(&["--corrector", "x.json", "--corrector-threshold", "-1.5"]));
        let none = Args::parse(&s(&["--manifest=m.json"]));
        assert!(none.corrector.is_none() && none.corrector_threshold.is_none());
    }

    /// メモリーに置いたままにするファイルは、くり返して受け、親の名前の元（raw_flags）には混ぜない
    #[test]
    fn the_files_kept_in_ram_are_read_and_do_not_name_the_parent() {
        let a = Args::parse(&s(&["--manifest", "m.json", "--resident", "a b.lexicon", "--corrector=c.json", "--resident=t.bin", "--resident", ""]));
        assert_eq!(a.resident, ["a b.lexicon", "t.bin"].map(std::path::PathBuf::from));
        assert_eq!(a.raw_flags, s(&["--corrector=c.json"]), "名前は、無いときと同じ");
        assert!(Args::parse(&s(&["--manifest", "m.json"])).resident.is_empty());
    }

    /// 解析の頼みは、前のフロントエンドの字だけの形と、元の 5117a11 の前の文・読みを添えた形の両方を受ける（混ざっても）
    #[test]
    fn reads_both_shapes_of_an_analysis_request() {
        use super::{AnalyzeItem, Request};
        let r: Request = serde_json::from_str(r#"{"id":5,"analyze":["今日は"]}"#).unwrap();
        assert_eq!(r.analyze, Some(vec![AnalyzeItem::Text("今日は".into())]));
        let r: Request = serde_json::from_str(
            r#"{"id":6,"analyze":[{"text":"資料を作成","context":"会議の","reading":"しりょうをさくせい"},{"text":"絵"},"明日"]}"#,
        )
        .unwrap();
        assert_eq!(
            r.analyze,
            Some(vec![
                AnalyzeItem::In { text: "資料を作成".into(), context: "会議の".into(), reading: Some("しりょうをさくせい".into()), reconvert: false },
                AnalyzeItem::In { text: "絵".into(), context: String::new(), reading: None, reconvert: false },
                AnalyzeItem::Text("明日".into()),
            ])
        );
    }

    /// 前の文は終わりの字数だけを渡す
    #[test]
    fn the_context_is_cut_to_its_tail() {
        assert_eq!(super::tail("あいうえお", 2), "えお");
        assert_eq!(super::tail("あい", 5), "あい");
        assert_eq!(super::tail("あい", 0), "");
    }

    /// 元で消えた変換の設定のフラグ（前のフロントエンドが渡すことがある）を渡されても止まらない
    #[test]
    fn ignores_the_decode_flags_the_engine_no_longer_reads() {
        let a = Args::parse(&s(&["--manifest", "m.json", "--normalize-candidates=true", "--symbol-split=false", "--digit-split=1"]));
        assert_eq!(a.manifest.as_deref(), Some(std::path::Path::new("m.json")));
    }
}

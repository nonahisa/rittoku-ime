// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

impl Learning {
    /// Outside a Store app: make the log if it is missing (a Store app
    /// appends only to one that exists, `crate::shared_file`), and merge the
    /// Store apps' private copies of it under `local` (`%LOCALAPPDATA%`).
    pub(crate) fn take_package_copies(&mut self, local: &Path, cfg: &LearningCfg) {
        if !self.path.exists() {
            let _ = crate::shared_file::append(&self.path, b"");
        }
        for copy in crate::shared_file::package_copies(&self.path, local) {
            match self.absorb(&copy, cfg) {
                Ok(Some(n)) => crate::diagnostics::log(format!(
                    "learning: merged {n} choices of a Store app's copy {}",
                    copy.display()
                )),
                Ok(None) => {}
                Err(e) => crate::diagnostics::log(format!(
                    "learning: could not merge {}: {e}",
                    copy.display()
                )),
            }
        }
    }
}

/// Rittoku IME：作品・アプリごとのフロントエンドの学習。
/// 共通の学習（いまの `learning.jsonl`）の横の `learning\<鍵>.jsonl` に、エンジンが答えで知らせる鍵（`EngineResult::learn_key`。エンジンの学習と同じ作品・アプリの分け）ごとに書く。
/// 引くときは共通のあとに鍵のものを当てる（近い段が勝つ）。書くのは鍵のものだけ。鍵を知らせない前のエンジンでは、いまと同じく共通だけ
pub struct Learnings {
    common: Learning,
    place: Option<(String, Learning)>,
    /// エンジンが答えで知らせた、覚えている書き方（鍵, 読み, 書き方）。新しい順に少しだけ持つ（文節ごとに読みが違う）
    engine: std::collections::VecDeque<(String, String, Vec<String>)>,
    /// 前の文に合わない同音語（読み, 候補の字）。新しい順
    unfit: std::collections::VecDeque<(String, Vec<String>)>,
}
const ENGINE_KEPT: usize = 32;

/// 作品・アプリごとの学習の置き場（共通の学習の横）
pub fn keyed_dir(common: &Path) -> PathBuf {
    common.with_file_name("learning")
}
/// 作品・アプリごとの学習のファイルの全部（設定のアプリが数える・消すとき）
pub fn keyed_paths(common: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(keyed_dir(common))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    v.sort();
    v
}
/// エンジンの鍵をファイルの名前に：空・共通・道の字を含むもの・長すぎるものは None（共通に書く）
fn file_key(key: &str) -> Option<&str> {
    let ok = !key.is_empty()
        && key != "共通"
        && key.chars().count() <= 100
        && !key.chars().any(|c| r#"\/:*?"<>|"#.contains(c) || c.is_control())
        && key.trim_matches('.') == key;
    ok.then_some(key)
}

impl Learning {
    /// 同じ強さ・決まりで、別のファイルの学習
    pub(crate) fn sibling(&self, path: PathBuf) -> Learning {
        let cfg = LearningCfg {
            enabled: true,
            strength: self.strength,
            similarity_threshold: self.threshold,
            words: self.use_words,
            picks: self.picks,
        };
        Learning::at(path, &cfg)
    }
}

/// 設定の「最近の学習」（D0221「消す仕組みを製品にも入れましょう」）。消すときに、戻すための行を控える
impl Learning {
    /// 効いている選び直しの（読み, 書き方, 回数）。同じ書き方は、何と比べて選んだかによらず合わせる
    pub fn choices(&mut self) -> Vec<(String, String, u32)> {
        self.sync();
        let mut m: std::collections::BTreeMap<(String, String), u32> = Default::default();
        for ((r, c, _), &i) in self.by_key.iter().filter(|(_, &i)| self.entries[i].on()) {
            let n = m.entry((r.clone(), c.clone())).or_default();
            *n = n.saturating_add(self.entries[i].count);
        }
        m.into_iter().map(|((r, c), n)| (r, c, n)).collect()
    }
    /// エンジンへの頼みを覚えておく（30日まで。それより前の頼みは、エンジンがもう読んだ物とみなす）
    pub(crate) fn keep_request(&mut self, q: serde_json::Value) {
        const DAYS_30: u64 = 30 * 24 * 60 * 60 * 1_000_000;
        if q["t"].as_u64().is_some_and(|t| t + DAYS_30 > now_us()) {
            self.requests.push(q);
        }
    }
    /// 残しておく頼みの行（学習履歴を消すときに、新しいファイルへ書き直す）
    pub fn requests(&mut self) -> Vec<Vec<u8>> {
        self.sync();
        self.requests.iter().map(|q| serde_json::json!({"for_engine": q}).to_string().into_bytes()).collect()
    }
    /// Ctrl+Delete（`forget`）と同じ分を忘れ、戻すときに足す行を返す（忘れる物が無ければ空）
    pub fn forget_kept(&mut self, reading: &str, surface: &str) -> std::io::Result<Vec<Vec<u8>>> {
        self.sync();
        let count = |n: u32| (n > 1).then_some(n);
        let mut kept = Vec::new();
        for l in self.learned(reading, surface) {
            let r = match l {
                Learned::Sentence(i) => {
                    let Some(((r, c, x), _)) = self.by_key.iter().find(|(_, &j)| j == i) else { continue };
                    Record { reading: r.clone(), chosen: c.clone(), rejected: x.clone(), count: count(self.entries[i].count), no_words: true, not_for_engine: true, ..Record::default() }
                }
                Learned::Word(i) => Record { word: Some(self.words[i].word.clone()), count: count(self.words[i].count), not_for_engine: true, ..Record::default() },
            };
            kept.push(serde_json::to_vec(&r)?);
        }
        if !self.matching(reading, surface, false).is_empty() {
            self.append(&Record { reading: reading.to_string(), chosen: surface.to_string(), forget: true, not_for_engine: true, ..Record::default() })?;
        }
        Ok(kept)
    }
}

/// `forget_kept` が返した行を足して、元に戻す
pub fn put_back(path: &Path, kept: &[Vec<u8>]) -> std::io::Result<()> {
    if kept.is_empty() {
        return Ok(());
    }
    // 1回で書く（途中で止まって、文の分だけが戻ることのないように）
    let all: Vec<u8> = kept.iter().flat_map(|l| l.iter().copied().chain([b'\n'])).collect();
    crate::private_file::append_locked(path, &all)
}

fn now_us() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

/// エンジンの側の分を、`times` 回に戻す（None なら忘れる）頼みを1行足す。エンジンは次に打ったときに読む。
/// 足すのはその鍵のファイル：エンジンはファイルごとに読むので、別のファイルに書くと、すぐ前に選んだ行と順が前後して、消したのに戻る。
/// 鍵を添えるので、そのときどこで打っていても、そのアプリ・作品の分に効く。Store 版のアプリの中で鍵のファイルが無いとき（作れない）は共通へ
/// `mark`：頼みに付ける印。"exact"（この読みと書き方だけを忘れる）・"joined"（丸ごと1語として戻す）
pub fn tell_engine(common: &Path, key: &str, reading: &str, text: &str, times: Option<u32>, mark: Option<&str>) -> std::io::Result<()> {
    let mut e = serde_json::json!({"t": now_us(), "key": key, "reading": reading, "text": text});
    match times {
        Some(n) => e["times"] = n.into(),
        None => e["forget"] = true.into(),
    }
    if let Some(m) = mark {
        e[m] = true.into();
    }
    write_requests(common, key, &[e])
}
fn write_requests(common: &Path, key: &str, es: &[serde_json::Value]) -> std::io::Result<()> {
    let path = keyed_path(common, key).filter(|p| p.exists() || !crate::shared_file::packaged()).unwrap_or_else(|| common.to_path_buf());
    if !crate::shared_file::packaged() {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
    } else if !path.exists() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    }
    let lines: String = es.iter().map(|e| format!("{}\n", serde_json::json!({"for_engine": e}))).collect();
    crate::private_file::append_locked(&path, lines.as_bytes())
}

/// 続けて確定した語をつないだ物を、エンジンへ知らせる（「雲」「歩」→「雲歩」。エンジンが2回目で1語として覚える。D0246）
fn tell_joined(common: &Path, key: &str, words: &[(String, String)]) -> std::io::Result<()> {
    let es: Vec<_> = words.iter().map(|(r, s)| serde_json::json!({"t": now_us(), "key": key, "reading": r, "text": s, "once": true})).collect();
    write_requests(common, key, &es)
}
/// 鍵の学習のファイル（共通・ファイルの名前にできない鍵なら None）
pub fn keyed_path(common: &Path, key: &str) -> Option<PathBuf> {
    file_key(key).map(|k| keyed_dir(common).join(format!("{k}.jsonl")))
}

impl From<Learning> for Learnings {
    fn from(common: Learning) -> Self {
        Self { common, place: None, engine: Default::default(), unfit: Default::default() }
    }
}

impl Learnings {
    /// いまの鍵（エンジンが答えで知らせたもの）。替わったときだけ、その鍵のファイルを開く
    pub fn set_key(&mut self, key: &str) {
        let Some(k) = file_key(key) else {
            self.place = None;
            return;
        };
        if self.place.as_ref().is_some_and(|(p, _)| p == k) {
            return;
        }
        let path = keyed_dir(&self.common.path).join(format!("{k}.jsonl"));
        self.place = Some((k.to_string(), self.common.sibling(path)));
    }
    /// いまの鍵（無ければ None＝共通）
    pub fn key(&self) -> Option<&str> {
        self.place.as_ref().map(|(k, _)| k.as_str())
    }
    pub fn rerank(&mut self, reading: &str, candidates: Vec<String>) -> Vec<String> {
        let was = self.unfit.iter().any(|(r, _)| r == reading).then(|| candidates.clone());
        let list = self.common.rerank(reading, candidates);
        let list = match self.place.as_mut() {
            Some((_, l)) => l.rerank(reading, list),
            None => list,
        };
        // 前の文に合わない同音語が1番目へ来たら、元の並びのまま（覚えた「漢字」が「接続する感じ」の上へ出ないように。その候補だけを外して
        // 並べ直すと、「感じ」を選ばなかった覚えが残り、かなの「かんじ」などが先に出る）
        match was {
            Some(w) if list.first() != w.first() && self.unfit.iter().any(|(r, t)| r == reading && t.contains(&list[0])) => w,
            _ => list,
        }
    }
    /// 書くのは鍵のものだけ。Store 版のアプリの中で鍵のファイルがまだ無いとき（そこでは作れない。`crate::shared_file`）は共通へ
    /// （エンジンは共通の行を、そのとき打っていた所へ足す）
    pub fn record(&mut self, reading: &str, chosen: &str, rejected: &str) -> std::io::Result<()> {
        if let Some((_, l)) = self.place.as_mut() {
            match l.record(reading, chosen, rejected) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && crate::shared_file::packaged() => {}
                r => return r,
            }
        }
        self.common.record(reading, chosen, rejected)
    }
    /// 続けて確定した語をつないだ物（フロントエンドの側では数えない）
    pub fn joined(&self, words: &[(String, String)]) -> std::io::Result<()> {
        tell_joined(&self.common.path, self.key().filter(|k| !k.is_empty()).unwrap_or("共通"), words)
    }
    /// 忘れるのは共通と鍵のものの両方（どちらで覚えたものでも、作者が消したら出さない）
    /// 鍵の無い行は、エンジンが次に打った所へ当てる（別のアプリの学習まで消す）ので、鍵があるときは、共通の行をエンジンに数えさせない
    pub fn forget(&mut self, reading: &str, surface: &str) -> std::io::Result<bool> {
        let key = self.key().unwrap_or_default().to_string();
        // 1回選んだだけの分も、エンジンの1回目を消す（覚えていたとは言わない）
        self.common.sync();
        let once = !self.common.matching(reading, surface, false).is_empty();
        let a = !self.common.forget_kept(reading, surface)?.is_empty();
        let b = match self.place.as_mut() {
            Some((_, l)) => l.forget(reading, surface)?,
            None => false,
        };
        // エンジンだけが覚えている分（ほかのパソコンから届いた分など）も忘れる
        let mut c = false;
        for (_, _, texts) in self.engine.iter_mut().filter(|(k, r, _)| *k == key && r == reading) {
            c |= texts.iter().any(|t| t == surface);
            texts.retain(|t| t != surface);
        }
        if (a || c || once) && !b {
            tell_engine(&self.common.path, if key.is_empty() { "共通" } else { &key }, reading, surface, None, None)?;
        }
        Ok(a || b || c)
    }
    /// エンジンが答えで知らせた、前の文に合わない同音語（D0301）。同じ読みは、新しい答えの分に替える（前の文が替われば替わる）
    pub fn set_engine_unfit(&mut self, reading: &str, texts: Vec<String>) {
        self.unfit.retain(|(r, _)| r != reading);
        if !texts.is_empty() {
            self.unfit.push_front((reading.to_string(), texts));
            self.unfit.truncate(ENGINE_KEPT);
        }
    }
    /// エンジンが答えで知らせた、この読みに覚えている書き方（`set_key` のあとに呼ぶ）
    pub fn set_engine_learned(&mut self, reading: &str, texts: Vec<String>) {
        let key = self.key().unwrap_or_default().to_string();
        self.engine.retain(|(k, r, _)| *k != key || r != reading);
        if !texts.is_empty() {
            self.engine.push_front((key, reading.to_string(), texts));
            self.engine.truncate(ENGINE_KEPT);
        }
    }
    /// 覚えた候補の行（候補の窓の「学」の印）。語だけの覚えは、それで1番目に来た候補にだけ付ける（同じ語を含む行の全部には付けない）
    pub fn learned_among(&self, reading: &str, list: &[String]) -> Vec<usize> {
        let key = self.key().unwrap_or_default();
        let engine: Vec<&String> = self.engine.iter().filter(|(k, r, _)| k == key && r == reading).flat_map(|(_, _, t)| t).collect();
        let whole = |l: &Learning, c: &String| l.pairs.get(&(reading.to_string(), c.clone())).is_some_and(|v| v.iter().any(|(i, _)| l.entries[*i].on()));
        let all = || std::iter::once(&self.common).chain(self.place.as_ref().map(|(_, l)| l));
        list.iter()
            .enumerate()
            .filter(|(i, c)| engine.contains(c) || all().any(|l| whole(l, c)) || *i == 0 && all().any(|l| !l.learned(reading, c).is_empty()))
            .map(|(i, _)| i)
            .collect()
    }
    pub fn len(&mut self) -> usize {
        self.common.len() + self.place.as_mut().map_or(0, |(_, l)| l.len())
    }
    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }
}

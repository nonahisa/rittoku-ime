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
}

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
        };
        Learning::at(path, &cfg)
    }
}

impl From<Learning> for Learnings {
    fn from(common: Learning) -> Self {
        Self { common, place: None }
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
        let list = self.common.rerank(reading, candidates);
        match self.place.as_mut() {
            Some((_, l)) => l.rerank(reading, list),
            None => list,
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
    /// 忘れるのは共通と鍵のものの両方（どちらで覚えたものでも、作者が消したら出さない）
    pub fn forget(&mut self, reading: &str, surface: &str) -> std::io::Result<bool> {
        let a = self.common.forget(reading, surface)?;
        let b = match self.place.as_mut() {
            Some((_, l)) => l.forget(reading, surface)?,
            None => false,
        };
        Ok(a || b)
    }
    pub fn len(&mut self) -> usize {
        self.common.len() + self.place.as_mut().map_or(0, |(_, l)| l.len())
    }
    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }
}

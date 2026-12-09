//! オリジナルIME の変換の核（段階1）。
//!
//! 中身は試しの画面と同じ決まりを、1つのプロセスの中で動かす形にしたもの。
//! - 候補：setsuna-ime の engine（Aster、CTC）。setsuna-engine.exe の daemon と同じ設定（manifest の既定）で動かす
//! - 解析：setsuna-ime の analyzer（語と読み）
//! - 並べ替え：zenz（ONNX、頭を1回にして候補を並べる形。`zenz` モジュール）
//!
//! IME（TSF の DLL）とは別のプロセスとして動かし、1行ごとの JSON で話す（常駐の核）。

pub mod compat;
pub mod convert;
pub mod data;
/// 音訓と学年から字を探す
pub mod kanji;
pub mod link;
pub mod paths;
/// エンジンのパイプの受け口（元の setsuna_pipe::server を手元で包み直し、サンドボックスの客の確定の知らせを止める）
#[cfg(windows)]
pub mod pipe_guard;
pub mod pick;
pub mod record;
pub mod syncdir;
#[cfg(windows)]
pub mod relay;
pub mod text;
pub mod textlearn;
pub mod tune;
/// 鍵や URL・パスワードを告げる語のような字の見分け方（setsuna-ime の privacy.rs をそのまま使う。MIT。フロントエンドと同じ決まり）
#[path = "../../frontend/crates/ime-core/src/privacy.rs"]
pub mod privacy;
pub mod zenz;
#[cfg(windows)]
pub mod winproc;

use anyhow::{Context, Result};
use setsuna_analyzer::Analyzer;
use setsuna_artifact::{CtcNatManifest, DecodeDefaults};
use setsuna_engine::{Candidate, CandidateSource, ConversionRequest, EngineSession};
use std::path::Path;

/// 1語：表記と、ひらがなの読み（辞書に無い語は表記のまま）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct Word {
    pub s: String,
    pub r: String,
}

/// カタカナをひらがなに（ァ〜ヶ）。
pub fn hira(s: &str) -> String {
    s.chars()
        .map(|c| if ('ァ'..='ヶ').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c })
        .collect()
}

/// ひらがなをカタカナに（ぁ〜ゖ）。
pub fn kata(s: &str) -> String {
    s.chars()
        .map(|c| if ('ぁ'..='ゖ').contains(&c) { char::from_u32(c as u32 + 0x60).unwrap_or(c) } else { c })
        .collect()
}

/// Aster と解析器。
pub struct Base {
    pub session: EngineSession,
    pub analyzer: Option<Analyzer>,
    /// 直し役（Nandina）が、いちばん新しい頼みの読みを直したときの、直した読み（直さなかったときは None）。
    /// 直した読みの候補は打った読みと合わないので、読みの照らし合わせ（`text::passes`）でこの読みとも照らす
    pub last_corrected: Option<String>,
}

/// ONNX Runtime をプロセスに1度だけ読む（zenz のため。元の 0.2.3 の `setsuna_engine::runtime::init` と同じ読み方）
pub fn init_ort(dylib: &Path) -> bool {
    static DONE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DONE.get_or_init(|| {
        if !dylib.is_file() {
            return false;
        }
        let abs = std::path::absolute(dylib).unwrap_or_else(|_| dylib.to_path_buf());
        match ort::init_from(&abs) {
            Ok(b) => {
                b.commit();
                true
            }
            Err(_) => false,
        }
    })
}

impl Base {
    /// ONNX Runtime を読み、Aster と解析器を読み込む。ONNX Runtime はプロセスに1つで、zenz も同じものを使う。
    pub fn load(ort_dylib: &Path, aster_manifest: &Path, analyzer_manifest: Option<&Path>) -> Result<Self> {
        Self::load_with(ort_dylib, aster_manifest, analyzer_manifest, &DecodeDefaults::default())
    }

    /// 変換の設定（setsuna-engine.exe のフラグと同じもの）を与えて読み込む。
    pub fn load_with(ort_dylib: &Path, aster_manifest: &Path, analyzer_manifest: Option<&Path>, knobs: &DecodeDefaults) -> Result<Self> {
        Self::load_with_corrector(ort_dylib, aster_manifest, analyzer_manifest, knobs, None, None)
    }

    /// 元の 0.3.0 の読みの直し役（Nandina など、`--corrector`・`--corrector-threshold`）も読む。直し役の働きは元の
    /// EngineSession の中（変換の前に読みを直し、直した読みの候補を打った読みの位置へ戻して混ぜる）で、この核は呼び方を合わせるだけ。
    pub fn load_with_corrector(
        ort_dylib: &Path,
        aster_manifest: &Path,
        analyzer_manifest: Option<&Path>,
        knobs: &DecodeDefaults,
        corrector: Option<&Path>,
        corrector_threshold: Option<f32>,
    ) -> Result<Self> {
        // 0.3.0 のエンジンは自前で計算し、ONNX Runtime を使わない。zenz だけが使うので、ここで読む（無ければ zenz を読むときに断られる）
        init_ort(ort_dylib);
        let manifest = CtcNatManifest::load(aster_manifest)
            .with_context(|| format!("Aster の manifest {}", aster_manifest.display()))?;
        // 元の 0.3.2（55bea78）から、変換の設定（beam の幅など）は manifest の値だけ。殻が渡した値（knobs）は使わない
        let _ = knobs;
        let session = EngineSession::from_manifest_with_corrector(&manifest, corrector, corrector_threshold)?;
        let analyzer = match analyzer_manifest {
            Some(p) => Some(Analyzer::from_manifest_path(p).with_context(|| format!("解析器 {}", p.display()))?),
            None => None,
        };
        Ok(Self { session, analyzer, last_corrected: None })
    }

    /// Aster の候補（setsuna-engine.exe の daemon の `candidates` と同じ並び）。
    pub fn candidates(&mut self, reading: &str, context: &str) -> Result<Vec<Candidate>> {
        self.candidates_more(reading, context, 0)
    }

    /// `continue_beam` > 0 は、同じ頼みの候補をもっと出す（setsuna-engine と同じ）。
    pub fn candidates_more(&mut self, reading: &str, context: &str, continue_beam: usize) -> Result<Vec<Candidate>> {
        if reading.is_empty() {
            self.last_corrected = None;
            return Ok(vec![Candidate { text: String::new(), score: 0.0, source: CandidateSource::Fallback, reading_pos: vec![] }]);
        }
        let set = self.session.convert(ConversionRequest { context, reading, continue_beam })?;
        self.last_corrected = set.correction.as_ref().filter(|x| x.changed).map(|x| x.reading.clone());
        let mut c = set.candidates;
        if c.is_empty() {
            c.push(Candidate {
                text: reading.to_string(),
                score: 0.0,
                source: CandidateSource::Fallback,
                reading_pos: setsuna_engine::candidate::identity_pos(reading),
            });
        }
        if self.session.config.beam_width <= 1 && continue_beam == 0 {
            c.truncate(1);
        }
        Ok(c)
    }

    /// 解析器の語をそのまま（setsuna-engine の analyze の返事と同じ形）。
    pub fn tokens(&self, text: &str) -> Option<Vec<setsuna_analyzer::Token>> {
        self.analyzer.as_ref().map(|a| a.analyze(text))
    }

    /// 前の文（`context`）と打った読み（`reading`）を添えた解析（元の 5117a11 の analyze_in。前の文は語に含めない）
    pub fn tokens_in(&self, context: &str, text: &str, reading: Option<&str>) -> Option<Vec<setsuna_analyzer::Token>> {
        self.analyzer.as_ref().map(|a| a.analyze_in(context, text, reading))
    }

    /// 語に切って読みを付ける（試しの画面の analyze と同じ形。読みの無い語は表記をひらがなにしたもの）。
    pub fn analyze(&self, text: &str) -> Vec<Word> {
        match &self.analyzer {
            Some(a) => a
                .analyze(text)
                .into_iter()
                .map(|t| Word { r: hira(t.reading.as_deref().unwrap_or(&t.surface)), s: t.surface })
                .collect(),
            None => vec![],
        }
    }
}

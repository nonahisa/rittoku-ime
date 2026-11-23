//! zenz の並べ替え（ONNX）。
//!
//! 読みと文脈の頭（`\u{EE00}<カタカナの読み>\u{EE02}<左の文脈>\u{EE01}`）のあとに、候補（`<字></s>`）を全部つなげ、
//! 候補どうしが見えないように注意の表（(1,1,T,T)、効く所 0・効かない所 -1e4）で切り、
//! 位置の番号は候補ごとに頭の続きから振り直す。1回の計算で全部の候補の対数確率の和が出る。
//! 試しの画面の `ZenzOnnx.scores` と同じ計算（点が合うことを `check` で確かめる）。

use anyhow::{anyhow, Result};
use ort::session::builder::SessionBuilder;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use tokenizers::Tokenizer;

const NEG: f32 = -1e4;
const CONTEXT_CHARS: usize = 40;

pub struct Zenz {
    session: Session,
    tok: Tokenizer,
    eos: String,
}

impl Zenz {
    /// `folder` に packed.onnx と tokenizer.json がある。ONNX Runtime は先に `Base::load` で読んであること。
    pub fn load(folder: &Path, threads: usize) -> Result<Self> {
        let tok = Tokenizer::from_file(folder.join("tokenizer.json")).map_err(|e| anyhow!("zenz の字の表：{e}"))?;
        // 試すための切り替え：NOVEL_IME_ZENZ_THREADS（スレッドの数）・NOVEL_IME_ZENZ_SPIN=0（待つあいだ回り続けない）
        let threads = crate::paths::var("NOVEL_IME_ZENZ_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(threads);
        let mut b = SessionBuilder::new().map_err(|e| anyhow!("{e}"))?.with_intra_threads(threads).map_err(|e| anyhow!("{e}"))?;
        if crate::paths::var("NOVEL_IME_ZENZ_SPIN").is_ok_and(|v| v == "0") {
            b = b.with_intra_op_spinning(false).map_err(|e| anyhow!("{e}"))?;
        }
        let session = b
            .commit_from_file(folder.join("packed.onnx"))
            .map_err(|e| anyhow!("zenz の packed.onnx：{e}"))?;
        Ok(Self { session, tok, eos: "</s>".to_string() })
    }

    fn ids(&self, s: &str) -> Result<Vec<u32>> {
        Ok(self.tok.encode(s, false).map_err(|e| anyhow!("{e}"))?.get_ids().to_vec())
    }

    /// 候補ごとの点（字の対数確率の和）。候補の並びのまま返す。
    pub fn scores(&mut self, reading: &str, context: &str, cands: &[String]) -> Result<Vec<f32>> {
        if cands.is_empty() {
            return Ok(vec![]);
        }
        let ctx: String = {
            let c: Vec<char> = context.trim().chars().collect();
            c[c.len().saturating_sub(CONTEXT_CHARS)..].iter().collect()
        };
        let head = format!("\u{EE00}{}\u{EE02}{}\u{EE01}", crate::kata(reading), ctx);
        let pi = self.ids(&head)?;
        let outs: Vec<Vec<u32>> = cands.iter().map(|c| self.ids(&format!("{c}{}", self.eos))).collect::<Result<_>>()?;
        let p = pi.len();
        let t = p + outs.iter().map(|o| o.len()).sum::<usize>();
        let mut ids: Vec<i64> = pi.iter().map(|&x| x as i64).collect();
        let mut pos: Vec<i64> = (0..p as i64).collect();
        let mut bias = vec![NEG; t * t];
        for i in 0..p {
            for j in 0..=i {
                bias[i * t + j] = 0.0;
            }
        }
        let mut spans = Vec::with_capacity(outs.len());
        let mut at = p;
        for o in &outs {
            for (k, &tk) in o.iter().enumerate() {
                ids.push(tk as i64);
                pos.push((p + k) as i64);
                let row = (at + k) * t;
                for j in 0..p {
                    bias[row + j] = 0.0;
                }
                for j in at..=at + k {
                    bias[row + j] = 0.0;
                }
            }
            spans.push(at);
            at += o.len();
        }
        let ids_t = Tensor::from_array(([1usize, t], ids)).map_err(|e| anyhow!("{e}"))?;
        let pos_t = Tensor::from_array(([1usize, t], pos)).map_err(|e| anyhow!("{e}"))?;
        let bias_t = Tensor::from_array(([1usize, 1, t, t], bias)).map_err(|e| anyhow!("{e}"))?;
        let out = self
            .session
            .run(ort::inputs!["input_ids" => ids_t, "position_ids" => pos_t, "bias" => bias_t])
            .map_err(|e| anyhow!("{e}"))?;
        let (shape, lp) = out["logp"].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let v = shape.as_ref()[2] as usize;
        let at_ = |row: usize, tok: u32| lp[row * v + tok as usize];
        Ok(spans
            .iter()
            .zip(&outs)
            .map(|(&at, o)| {
                let mut s = at_(p - 1, o[0]);
                for k in 1..o.len() {
                    s += at_(at + k - 1, o[k]);
                }
                s
            })
            .collect())
    }
}

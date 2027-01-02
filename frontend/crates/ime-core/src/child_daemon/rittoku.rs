// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME：確かめ直しの頼みの番号（最後の1つ）
pub(crate) static RECHECK_REQ: AtomicU64 = AtomicU64::new(0);

/// オリジナルIME：この番号の頼みを、確かめ直しの頼みとして送る
pub fn mark_recheck(req_id: u64) {
    RECHECK_REQ.store(req_id, Ordering::SeqCst);
}

/// オリジナルIME：最後に確かめ直しの頼みとした番号
pub fn recheck_req() -> u64 {
    RECHECK_REQ.load(Ordering::SeqCst)
}

/// オリジナルIME：SPACE で送った頼みの番号（最後の1つ）。0.3.0 で元が答えの間合い（pacing）をやめたので、
/// 答えを待たせない役は無くなった。印は残す（ほかの見分けに使えるように）
pub(crate) static SPACE_REQ: AtomicU64 = AtomicU64::new(0);

/// オリジナルIME：この番号の頼みを、SPACE の頼みとして送る
pub fn mark_space(req_id: u64) {
    SPACE_REQ.store(req_id, Ordering::SeqCst);
}

/// オリジナルIME：並べ直しの頼みの番号（最後の1つ）
pub(crate) static REORDER_REQ: AtomicU64 = AtomicU64::new(0);

/// オリジナルIME：この番号の頼みを、並べ直しの頼みとして送る
pub fn mark_reorder(req_id: u64) {
    REORDER_REQ.store(req_id, Ordering::SeqCst);
}

/// オリジナルIME：最後に並べ直しの頼みとした番号
pub fn reorder_req() -> u64 {
    REORDER_REQ.load(Ordering::SeqCst)
}

/// オリジナルIME：いまのアプリの名前と窓の題名（キーを受けるたびに TSF の側が書き替える）
pub(crate) static APP_HINT: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

/// Rittoku IME：設定で「日付・時刻の変換候補」を切ってあるか（ブリッジが設定を読むたびに置く。頼みの `no_dates`）
pub(crate) static NO_DATES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Rittoku IME：`NO_DATES` を置く
pub fn set_no_dates(off: bool) {
    NO_DATES.store(off, Ordering::SeqCst);
}

/// Rittoku IME：設定で「関西弁の候補」を入れてあるか（`NO_DATES` と同じ道でエンジンへ渡す。頼みの `kansai`）
pub(crate) static KANSAI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Rittoku IME：`KANSAI` を置く
pub fn set_kansai(on: bool) {
    KANSAI.store(on, Ordering::SeqCst);
}

thread_local! {
    /// Rittoku IME：語の途中まで消した直後か（ブリッジの `after_erase`。頼みの `erased`。D0304）。頼みを出すときに、頼みごとに写す。
    /// 窓ごと（UI スレッドごと）に分ける：別の窓で消した印が、ほかの窓の変換に付かないように
    static ERASED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Rittoku IME：`ERASED` を置く
pub fn set_erased(on: bool) {
    ERASED.set(on);
}

pub(crate) fn erased() -> bool {
    ERASED.get()
}

/// 六徳 IME：溜めておく確定の知らせの数（エンジンが答えないあいだに増えた分は、古いものから捨てる）
pub(crate) const NOTICES: usize = 16;

/// 六徳 IME：確定の知らせの番号（変換・解析の番号と重ならない）
pub(crate) const NOTICE_IDS: u64 = 1 << 61;

impl Shared {
    /// 六徳 IME：確定の知らせを溜める（答えは待たない）
    pub(crate) fn notice(&self, notice: crate::engine_client::AppNotice) {
        let id = self.next_notice.fetch_add(1, Ordering::SeqCst);
        {
            let mut st = self.state.lock().unwrap();
            // Backspace を押し続けた分は1つにまとめる（溢れて、確定の知らせを押し出さないように）
            use crate::engine_client::AppNotice::Erased;
            if let (Erased { chars: new }, Some(Erased { chars: old })) = (&notice, st.notices.back_mut().and_then(|p| p.notice.as_mut())) {
                *old = old.zip(*new).map(|(a, b)| a + b);
                return;
            }
            if st.notices.len() >= NOTICES {
                st.notices.pop_front();
            }
            st.notices.push_back(Pending {
                erased: false,
                req_id: id,
                context: String::new(),
                reading: String::new(),
                continue_beam: 0,
                analyze: Vec::new(),
                dispatched_at: Instant::now(),
                notice: Some(notice),
                translate: None,
                ahead: false,
                async_translate: false,
            });
        }
        self.cv.notify_all();
    }
}

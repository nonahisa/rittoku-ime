// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// 六徳 IME：確定の知らせ（アプリ連動の口の段2）は、置いてある変換の頼みのあとに送り、答え（ok）は窓へ渡さない。
/// エンジンが答えないあいだに溜まった知らせは、決まった数を超えたら古いものから捨てる（打つ側は待たない）
#[test]
fn commit_notices_go_after_the_conversion_and_their_answers_go_nowhere() {
    use crate::engine_client::{AppNotice, NoticeSegment};
    let commit = |text: &str, reading: &str, id: u64| AppNotice::Commit { text: text.into(), reading: reading.into(), segments: Vec::new(), id, follows: None };
    let shared = Shared::new(&EngineCfg::default());
    let seg = |s: &str, r: &str, picked| NoticeSegment { surface: s.into(), reading: r.into(), picked };
    let typed = Instant::now();
    shared.notice(AppNotice::Commit {
        text: "傘の".into(),
        reading: "かさの".into(),
        segments: vec![seg("傘", "かさ", "candidate"), seg("の", "の", "first")],
        id: 12,
        follows: Some(11),
    });
    shared.state.lock().unwrap().pending = Some(Pending {
        erased: false,
        notice: None,
        req_id: 7,
        context: String::new(),
        reading: "きょう".into(),
        continue_beam: 0,
        analyze: Vec::new(),
        dispatched_at: typed,
        translate: None,
        ahead: false,
        async_translate: false,
    });
    let first = next_request(&shared).unwrap();
    assert_eq!(first.req_id, 7, "先に置いてあった変換の頼みが先");
    assert!(take_response(&shared, r#"{"id":7,"candidates":["今日"]}"#).is_some());
    let n = next_request(&shared).unwrap();
    let line = request_line(&shared, &n).unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["notice"]["commit"]["text"], "傘の");
    assert_eq!(v["notice"]["commit"]["reading"], "かさの");
    assert_eq!(v["notice"]["commit"]["segments"][0], serde_json::json!({"surface": "傘", "reading": "かさ", "picked": "candidate"}));
    assert_eq!((v["notice"]["commit"]["id"].as_u64(), v["notice"]["commit"]["follows"].as_u64()), (Some(12), Some(11)));
    let r = AppNotice::Retract { id: 12, left: "傘".into() }.to_json("Code.exe");
    assert_eq!(r, serde_json::json!({"retract": {"id": 12, "left": "傘", "app": "Code.exe", "private": false}}));
    let plain = commit("AB", "", 13).to_json("");
    assert!(plain["commit"].get("segments").is_none() && plain["commit"].get("follows").is_none(), "無い物は付けない");
    assert!(v.get("title").is_none() && v.get("reading").is_none(), "{line}");
    assert!(n.req_id >= NOTICE_IDS);
    assert!(take_response(&shared, &format!(r#"{{"id":{},"ok":true}}"#, n.req_id)).is_none(), "答えは窓へ渡さない");
    assert!(shared.state.lock().unwrap().in_flight.is_none(), "次の頼みを送れる");
    for i in 0..NOTICES + 5 {
        shared.notice(commit(&i.to_string(), "", 1));
    }
    let st = shared.state.lock().unwrap();
    assert_eq!(st.notices.len(), NOTICES);
    assert_eq!(st.notices.front().and_then(|p| p.notice.as_ref()), Some(&commit("5", "", 1)), "古いものから捨てる");
}

/// 頼みより先にあった確定の知らせは、頼みに追い越されない（前の字をくれないアプリでは、エンジンがいまの確定を知らずに変換していた。12-25 のレビュー）
#[test]
fn a_commit_notice_made_before_the_request_goes_first() {
    use crate::engine_client::AppNotice;
    let shared = Shared::new(&EngineCfg::default());
    let ask = |id: u64| Pending {
        erased: false,
        notice: None,
        req_id: id,
        context: String::new(),
        reading: "きょう".into(),
        continue_beam: 0,
        analyze: Vec::new(),
        dispatched_at: Instant::now(),
        translate: None,
        ahead: false,
        async_translate: false,
    };
    for i in 0..2 {
        shared.notice(AppNotice::Commit { text: "傘".into(), reading: "かさ".into(), segments: Vec::new(), id: i, follows: None });
    }
    shared.state.lock().unwrap().pending = Some(ask(7));
    for _ in 0..2 {
        let n = next_request(&shared).unwrap();
        assert!(n.notice.is_some(), "先にあった知らせが先");
        take_response(&shared, &format!(r#"{{"id":{},"ok":true}}"#, n.req_id));
    }
    assert_eq!(next_request(&shared).unwrap().req_id, 7);
}

/// Backspace を押し続けた分は1つの知らせにまとまり、確定の知らせを押し出さない
#[test]
fn a_held_backspace_is_one_notice() {
    use crate::engine_client::AppNotice;
    let shared = Shared::new(&EngineCfg::default());
    let commit = |id| AppNotice::Commit { text: "傘".into(), reading: "かさ".into(), segments: Vec::new(), id, follows: None };
    let waiting = || shared.state.lock().unwrap().notices.iter().map(|p| p.notice.clone().unwrap()).collect::<Vec<_>>();
    shared.notice(commit(1));
    for _ in 0..30 {
        shared.notice(AppNotice::Erased { chars: Some(1) });
    }
    assert_eq!(waiting(), vec![commit(1), AppNotice::Erased { chars: Some(30) }]);
    shared.notice(AppNotice::Erased { chars: None });
    shared.notice(AppNotice::Erased { chars: Some(1) });
    shared.notice(commit(2));
    shared.notice(AppNotice::Erased { chars: Some(1) });
    assert_eq!(waiting(), vec![commit(1), AppNotice::Erased { chars: None }, commit(2), AppNotice::Erased { chars: Some(1) }]);
    assert_eq!(AppNotice::Erased { chars: Some(2) }.to_json("LINE.exe"), serde_json::json!({"erased": {"chars": 2, "app": "LINE.exe"}}));
    assert_eq!(AppNotice::Erased { chars: None }.to_json("LINE.exe"), serde_json::json!({"erased": {"all": true, "app": "LINE.exe"}}));
}

#[test]
fn a_request_the_engine_never_answers_does_not_hold_up_typing() {
    // IME-N-05：エンジンが答えないままでも、キーの側（頼みを置く・分析を待つ）は止まらない。
    // 送り手は答えを待って止まったまま、新しい頼みは1つの枠に上書きされる。
    let cfg = EngineCfg {
        analyzer_manifest: Some(PathBuf::from("a.json")),
        ..EngineCfg::default()
    };
    let shared = Arc::new(Shared::new(&cfg));
    shared.ready.store(true, Ordering::SeqCst);
    shared.state.lock().unwrap().in_flight = Some(InFlight {
        notice: false,
        req_id: 0,
        reading: "か".into(),
        context: String::new(),
        dispatched_at: Instant::now(),
        analyze: false,
        async_translate: false,
    });
    let writer = {
        let shared = shared.clone();
        thread::spawn(move || next_request(&shared).map(|p| p.req_id))
    };
    let t = Instant::now();
    for id in 1..=100u64 {
        shared.state.lock().unwrap().pending = Some(Pending {
            erased: false,
            notice: None,
            req_id: id,
            context: String::new(),
            reading: "かな".into(),
            continue_beam: 0,
            analyze: Vec::new(),
            dispatched_at: Instant::now(),
            translate: None,
            ahead: false,
            async_translate: false,
        });
        shared.cv.notify_all();
    }
    assert!(shared
        .analyze(&[crate::engine_client::AnalyzeRequest::of("今日")], Duration::from_millis(20))
        .is_none());
    assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
    assert!(!writer.is_finished(), "the writer waits for the answer");
    assert_eq!(shared.state.lock().unwrap().pending.as_ref().map(|p| p.req_id), Some(100));
    // the client dropped: the writer lets go
    shared.alive.store(false, Ordering::SeqCst);
    shared.cv.notify_all();
    assert_eq!(writer.join().unwrap(), None);
}

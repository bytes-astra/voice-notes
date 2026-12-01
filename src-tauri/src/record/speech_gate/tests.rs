use super::*;
use crate::asr::cloud::mock::MockProvider;
use crate::asr::cloud::{CloudStreamingSession, EndpointKind};

#[test]
fn voice_hold_expires_at_700_ms_and_restarts_on_detection() {
    let mut gate = SpeechGate::new("流式");
    let start = gate.last_voice;
    assert!(gate.speaking_at(false, start + Duration::from_millis(699)));
    assert!(!gate.speaking_at(false, start + Duration::from_millis(700)));
    assert!(gate.speaking_at(true, start + Duration::from_secs(2)));
    assert!(gate.speaking_at(false, start + Duration::from_millis(2699)));
}

#[test]
fn client_commit_closes_once_then_replays_only_the_preroll_at_its_original_end() {
    let (provider, state) = MockProvider::new(EndpointKind::ClientCommit, 16_000);
    let mut session = CloudStreamingSession::new(Box::new(provider));
    session.connect().unwrap();
    let mut gate = SpeechGate::new("云端");
    let discard = AtomicBool::new(false);
    let end = session.advance_samples(100);
    gate.process(&mut session, &[0.1; 100], end, true, &discard, |_| {});
    gate.last_voice -= Duration::from_secs(1);
    for size in [6500, 100] {
        let end = session.advance_samples(size);
        gate.process(&mut session, &vec![0.2; size], end, false, &discard, |_| {});
    }
    assert_eq!(state.lock().unwrap().commits, 1);
    assert_eq!(state.lock().unwrap().sent.len(), 100);

    // 让 mock 丢掉预录，上传缺口的位置可以观测 push_at 收到的时刻。
    state.lock().unwrap().dropped_reply = 6400;
    session.advance_dropped(3200);
    let end = session.advance_samples(200);
    gate.process(&mut session, &[0.3; 200], end, true, &discard, |_| {});
    assert_eq!(session.take_upload_gaps(), vec![(300, 6400)]);
    assert_eq!(state.lock().unwrap().sent.len(), 100 + 6400 + 200);
}

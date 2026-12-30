use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
/// 실행 고리(live::run)의 정지 신호. 고리는 시세를 못 받으면 끝없이 다시 묻는 것이 정상이라, 시험이 기다리던 일이 안 일어나면 영영 안 끝난다(12-26: 한 시험이 15분 동안 모두의 차례를 쥠) → 2분이면 저절로 서고, 시험은 그 뒤의 단언에서 실패한다.
pub fn stop() -> Arc<AtomicBool> {
    let s = Arc::new(AtomicBool::new(false));
    let late = s.clone();
    std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(120)); eprintln!("the test did not finish within 2 min, the loop was stopped"); late.store(true, Ordering::SeqCst) });
    s
}

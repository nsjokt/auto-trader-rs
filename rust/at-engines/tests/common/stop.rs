use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
/// Stop signal of the run loop (live::run). Without quotes the loop rightly goes on asking for ever, so when what a test waits for does not happen it would never end (12-26: one test held up everybody's turn for 15 minutes) → it stops by itself after 2 minutes and the test fails at the assertion that follows.
pub fn stop() -> Arc<AtomicBool> {
    let s = Arc::new(AtomicBool::new(false));
    let late = s.clone();
    std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(120)); eprintln!("the test did not finish within 2 min, the loop was stopped"); late.store(true, Ordering::SeqCst) });
    s
}

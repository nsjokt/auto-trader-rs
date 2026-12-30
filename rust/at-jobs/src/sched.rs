//! 예약 실행기 — 시각표(JOBS)대로 작업을 하위 프로세스로 띄운다. 시각은 한국 시각(UTC+9 고정). 규칙 = scheduler.py(APScheduler) 그대로:
//!   한 작업은 겹쳐 돌지 않는다(그 차례는 건너뜀) · 기계가 잠든 사이 놓친 차례는 깨어나 한 번만 · 프로그램이 꺼져 있던 사이의 차례는 잊는다 · 간격 작업은 켜지고 한 간격 뒤부터.
//! 기록 = logs/scheduler_<이름>.log(또는 log 칸)에 이어 쓰고, 끝날 때마다 고친 시각을 찍는다 — 화면 서버(at-web)가 그 시각을 '마지막으로 돈 때'로 읽는다.
use crate::alerts;
use at_runtime::replay::iso_naive;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

pub type Res<T> = Result<T, String>;
const LOG_MAX: u64 = 10 * 1024 * 1024;           // 넘으면 .1 로 돌린다(한 벌만 보관)
const QUIET_S: f64 = 6.0 * 3600.0;               // 같은 작업의 같은 실패 알림 간격
const NEWS_S: f64 = 3600.0;                      // 까닭이 달라졌을 때의 간격 — 4시간마다 도는 장부의 다음 실패가 앞 알림에 가리지 않게

/// when = "every 초" 또는 크론 다섯 칸(분 시 일 월 요일, 0 = 일요일). cmd 의 첫 낱말 at-jobs = 이 프로그램.
#[derive(Clone, Copy)]
pub struct Job { pub label: &'static str, pub when: &'static str, pub cmd: &'static str, pub log: &'static str }
const fn job(label: &'static str, when: &'static str, cmd: &'static str) -> Job { Job { label, when, cmd, log: "" } }
const fn logged(label: &'static str, when: &'static str, cmd: &'static str, log: &'static str) -> Job { Job { label, when, cmd, log } }

/// 시각표. 모든 줄이 이 프로그램을 부른다. 봉·펀딩·환율 받기는 여기에 없다: 대조 감시(paritywatch)와 시세 서비스(at-data serve 의 archive.rs)가 한다.
pub const JOBS: &[Job] = &[
    job("alertflush", "every 60", "at-jobs flush"),
    job("dbbackup", "20 6 * * *", "at-jobs backup"),                      // 봉 마감(홀수 시 정각)·자정 UTC 와 안 겹치는 시각
    job("cleanup_events", "0 3 * * 0", "at-jobs cleanup"),
    logged("evaluation_weekly", "0 9 * * 1", "at-jobs report weekly --send", "logs/evaluation_weekly.log"),      // 옛 weeklybrief·paper_validation 도 여기
    logged("evaluation_monthly", "0 9 1 * *", "at-jobs report monthly --send", "logs/evaluation_monthly.log"),   // 옛 paper_monthly 도 여기
    #[cfg(private)]
    crate::private::JOB,
    logged("maint_tiers", "20 4 1 * *", "at-jobs tiers", "logs/maint_tiers.log"),
    job("basiswatch", "5 9,21 * * *", "at-jobs basis"),
    job("bithumbcaution", "every 3600", "at-jobs bithumb"),
    job("appranks", "7 10 * * *", "at-jobs appranks"),
    job("collect_top_n", "40 0 * * *", "at-jobs topn"),
    job("morningbrief", "0 7 * * *", "at-jobs brief"),
    job("pricealert", "every 300", "at-jobs pricealert"),
    job("livejudge", "2 1,5,9,13,17,21 * * *", "at-jobs ledger coin"),      // LLM 판단 장부 넷 — 2027-03 까지 하루도 거르지 않는다
    job("livejudgepos", "2 1,5,9,13,17,21 * * *", "at-jobs ledger pos"),
    job("livejudgesns", "2 1,5,9,13,17,21 * * *", "at-jobs ledger sns"),
    job("livejudgeus", "0 7 * * *", "at-jobs ledger us"),
    job("judgewatch", "every 300", "at-jobs judgewatch"),
    job("paritywatch", "every 300", "at-jobs parity"),
    logged("report_daily", "0 9 * * *", "at-jobs report daily --send", "logs/report_daily.log"),      // 전에는 옛 봇이 보냈다
];

pub enum When { Every(f64), Cron([u64; 5]) }      // 크론 = 칸마다 허용값의 비트

pub fn when(s: &str) -> Res<When> {
    let bad = || format!("not a timetable: {s}");
    if let Some(n) = s.strip_prefix("every ") { return n.parse().ok().filter(|n| *n > 0.0).map(When::Every).ok_or_else(bad) }
    let f: Vec<&str> = s.split(' ').collect();
    let mut c = [0u64; 5];
    if f.len() != 5 { return Err(bad()) }
    for (i, (lo, hi)) in [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)].into_iter().enumerate() {
        for part in if f[i] == "*" { format!("{lo}-{hi}") } else { f[i].into() }.split(',') {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            let (a, b): (u32, u32) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
            if a < lo || b > hi || a > b { return Err(bad()) }
            for k in a..=b { c[i] |= 1 << k }
        }
    }
    Ok(When::Cron(c))
}

/// 그 분(epoch 분)이 크론에 맞나 — 한국 시각으로.
pub fn hits(c: &[u64; 5], minute: i64) -> bool {
    let (day, m) = ((minute + 540).div_euclid(1440), (minute + 540).rem_euclid(1440));
    let on = |i: usize, v: i64| c[i] >> v & 1 == 1;
    if !on(0, m % 60) || !on(1, m / 60) || !on(4, (day + 4).rem_euclid(7)) { return false }      // 1970-01-01 = 목요일(4)
    let d = iso_naive(day * 86_400_000_000);
    on(3, d[5..7].parse().unwrap()) && on(2, d[8..10].parse().unwrap())
}

fn say(level: &str, now: f64, msg: &str) {
    let t = iso_naive((now * 1e3) as i64 * 1000 + 1);      // 끝의 1 = 소수부가 늘 나오게
    eprintln!("{} {},{} [{level}] scheduler: {msg}", &t[..10], &t[11..19], &t[20..23]);
}

extern "C" { fn kill(pid: i32, sig: i32) -> i32; }

struct Run { child: Child, since: Instant, from: u64 }      // from = 이번 글이 시작하는 자리
struct Item { job: Job, when: When, next: f64, run: Option<Run>, told: (f64, String) }
pub struct Sched { root: PathBuf, me: PathBuf, outbox: PathBuf, items: Vec<Item>, seen: i64, pub limit: Duration }

impl Sched {
    /// root = 작업이 도는 폴더, me = at-jobs 실행 파일, outbox = 실패 알림을 남길 보관함.
    pub fn new(jobs: &[Job], root: PathBuf, me: PathBuf, outbox: PathBuf, now: f64) -> Res<Sched> {
        let items = jobs.iter().map(|j| {
            let w = when(j.when).map_err(|e| format!("{}: {e}", j.label))?;
            Ok(Item { job: *j, next: if let When::Every(s) = w { now + s } else { 0.0 }, when: w, run: None, told: (f64::NEG_INFINITY, String::new()) })
        }).collect::<Res<Vec<_>>>()?;
        Ok(Sched { root, me, outbox, items, seen: (now / 60.0) as i64, limit: Duration::from_secs(3600) })
    }
    pub fn running(&self) -> usize { self.items.iter().filter(|i| i.run.is_some()).count() }

    /// 1초마다: 끝난 것을 거두고 차례가 된 것을 띄운다.
    pub fn step(&mut self, now: f64) {
        self.reap(now);
        let minute = (now / 60.0) as i64;
        for i in 0..self.items.len() {
            let it = &mut self.items[i];
            let due = match &it.when {
                When::Every(s) => { let due = now >= it.next; if due { it.next += (((now - it.next) / s).floor() + 1.0) * s } due }
                When::Cron(c) => (self.seen + 1..=minute).any(|m| hits(c, m)),
            };
            if !due { continue }
            if it.run.is_some() { say("WARNING", now, &format!("skip {}: the one before is still running", it.job.label)); continue }
            say("INFO", now, &format!("run {}: {}", it.job.label, it.job.cmd));
            let job = it.job;
            match self.start(&job) {
                Ok((child, from)) => self.items[i].run = Some(Run { child, since: Instant::now(), from }),
                Err(e) => self.failed(i, now, "exc", &e),
            }
        }
        self.seen = self.seen.max(minute);
    }

    /// 끝난 작업의 기록·실패 알림, 제한 시간을 넘긴 작업 끝내기.
    pub fn reap(&mut self, now: f64) {
        for i in 0..self.items.len() {
            let Some(r) = &mut self.items[i].run else { continue };
            let end = match r.child.try_wait() {
                Ok(None) if r.since.elapsed() < self.limit => continue,
                Ok(None) => {
                    unsafe { kill(-(r.child.id() as i32), 9); }      // 묶음째 — 작업이 띄운 자식(LLM 명령 등)이 남아 다음 차례와 겹치지 않게
                    let _ = r.child.wait();      // 방금 죽인 것을 거둘 뿐 — 알릴 것은 시간 초과다
                    Err(format!("ended after the time limit of {} s", self.limit.as_secs()))
                }
                Ok(Some(st)) => Ok(st.code().unwrap_or_else(|| -st.signal().unwrap_or(1))),
                Err(e) => Err(e.to_string()),
            };
            let from = r.from;
            self.items[i].run = None;
            // a job that prints nothing leaves the time it ran too — the screen reads from it how old it is
            if let Err(e) = File::options().append(true).open(self.log(&self.items[i].job)).and_then(|f| f.set_modified(SystemTime::now())) { say("WARNING", now, &format!("could not write the time {} ran: {e}", self.items[i].job.label)) }
            match end {
                Ok(0) => say("INFO", now, &format!("done {} rc=0", self.items[i].job.label)),
                Ok(rc) => { let why = self.said(i, from); self.failed(i, now, &rc.to_string(), &why) }
                Err(e) => self.failed(i, now, "exc", &e),
            }
        }
    }

    fn log(&self, j: &Job) -> PathBuf { self.root.join(if j.log.is_empty() { format!("logs/scheduler_{}.log", j.label) } else { j.log.into() }) }

    /// 이번에 찍은 글의 끝(알림에 붙일 까닭).
    fn said(&self, i: usize, from: u64) -> String {
        let p = self.log(&self.items[i].job);
        let read = || -> std::io::Result<Vec<u8>> { let (mut f, mut b) = (File::open(&p)?, vec![]); let end = f.metadata()?.len(); f.seek(SeekFrom::Start(from.max(end.saturating_sub(4096))))?; f.read_to_end(&mut b)?; Ok(b) };
        read().map_or_else(|e| format!("could not read the log: {e}"), |b| crate::brief::tail(String::from_utf8_lossy(&b).trim()))
    }

    fn start(&self, j: &Job) -> Res<(Child, u64)> {
        let log = self.log(j);
        let e = |x: std::io::Error| format!("{}: {x}", log.display());
        fs::create_dir_all(log.parent().unwrap()).map_err(e)?;
        if fs::metadata(&log).is_ok_and(|m| m.len() > LOG_MAX) { fs::rename(&log, format!("{}.1", log.display())).map_err(e)? }
        let out = File::options().append(true).create(true).open(&log).map_err(e)?;
        let from = out.metadata().map_err(e)?.len();
        let mut w = j.cmd.split_whitespace();
        let prog = w.next().ok_or("the command is empty")?;
        Command::new(if prog == "at-jobs" { self.me.as_os_str() } else { prog.as_ref() }).args(w).current_dir(&self.root)
            .stdin(Stdio::null()).stdout(out.try_clone().map_err(e)?).stderr(out).process_group(0).spawn().map(|c| (c, from)).map_err(|x| format!("{prog}: {x}"))
    }

    /// 실패는 늘 오류 줄로 남기고, 알림은 작업마다 6시간에 한 번(까닭이 달라지면 1시간) — 보관함에 두면 다음 비우기(1분)에 나간다.
    fn failed(&mut self, i: usize, now: f64, rc: &str, detail: &str) {
        let it = &mut self.items[i];
        let detail = if detail.is_empty() { String::new() } else { format!(" — {detail}") };
        say("ERROR", now, &format!("JOB FAILED {} rc={rc}{detail}", it.job.label));
        if now - it.told.0 < if it.told.1 == detail { QUIET_S } else { NEWS_S } { return }
        match alerts::put(&self.outbox, now, "scheduler", "error", &format!("job `{}` failed (rc={rc}){detail}", it.job.label)) {
            Ok(()) => it.told = (now, detail),
            Err(e) => say("ERROR", now, &e),
        }
    }
}

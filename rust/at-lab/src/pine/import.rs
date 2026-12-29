//! at-lab import — Pine 파일 하나를 후보로: 변환 → 생성물(pine/<이름>.rs) + 얇은 후보(candidates/<이름>.rs) → 등록 → 빌드. 빌드가 안 되면 전부 되돌린다.
use crate::Res;
use at_pine::convert::convert;
use std::path::{Path, PathBuf};

/// long·short·exit = indicator() 의 신호로 볼 plot 조건(columns). hold = 봉 수.
#[derive(Default)]
pub struct Ask { pub from: PathBuf, pub root: PathBuf, pub name: String, pub long: String, pub short: String, pub exit: String, pub hold: usize }

/// 파일 이름 → 모듈 이름.
pub fn name(p: &Path) -> String {
    let s: String = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let s = s.split('_').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("_");
    if s.starts_with(|c: char| c.is_ascii_alphabetic()) { s } else { format!("p_{s}") }
}
/// 쓴 글 두 개 → (생성물, 얇은 후보).
pub fn texts(a: &Ask, src: &str) -> Res<(String, String)> {
    let o = convert(src, &a.from.file_name().unwrap_or_default().to_string_lossy()).map_err(|v| format!("거부 {}곳\n{}", v.len(), v.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n")))?;
    let picked = !(a.long.is_empty() && a.short.is_empty() && a.exit.is_empty()) || a.hold > 0;
    if o.strategy && picked { return Err("strategy() 스크립트는 자기 진입·청산을 쓴다 — --long·--short·--exit·--hold 를 뺄 것".into()) }
    let make = "|s, tf, f| it::Pine::new(s, tf, f, it::Inputs::default())";
    let body = if o.strategy { format!("pine::fills(b, {make})") } else {
        let have = format!("고를 수 있는 plot: {}", o.plots.join(" · "));
        if a.long.is_empty() && a.short.is_empty() { return Err(format!("indicator() 다 — 어느 값을 신호로 볼지 --long·--short 로(예: --long 'RSI<30'). {have}")) }
        if a.exit.is_empty() && a.hold == 0 && (a.long.is_empty() || a.short.is_empty()) { return Err("한쪽만 들어가면 닫을 때가 없다 — --exit 나 --hold 를 줄 것".into()) }
        let names: Vec<&str> = o.plots.iter().map(|x| x.as_str()).collect();
        for t in [&a.long, &a.short, &a.exit] { if !t.is_empty() { super::read(&names, t)?; } }
        format!("pine::columns(b, {make}, {:?}, {:?}, {:?}, {})", a.long, a.short, a.exit, a.hold)
    };
    let what = if o.strategy { "옮긴 Pine 전략(자기 진입·청산)" } else { "옮긴 Pine 지표(고른 조건)" };
    let thin = format!("//! 옮긴 Pine 스크립트 — at-lab import 가 썼다. 판단 = crate::pine::{n}(생성물, 손으로 고치지 않는다).\nuse super::{{Candidate, Set}};\nuse crate::data::Bars;\nuse crate::pine::{{self, {n} as it}};\nuse crate::sim::{{Signals, PLAIN}};\n\npub static IT: Candidate = Candidate {{ id: \"{n}\", what: \"{what}\", market: \"\", sets: &[Set {{ name: \"base\", tf: \"\", p: [0.0; 4], rules: PLAIN }}], signal }};\n\nfn signal(b: &Bars, _: &[f64; 4]) -> Signals {{ {body} }}\n", n = a.name);
    Ok((o.code, thin))
}
/// 등록 줄을 넣은 두 mod.rs → (pine, candidates).
pub fn registered(name: &str, pine: &str, cands: &str) -> Res<(String, String)> {
    let line = format!("pub mod {name};");
    let again = |t: &str| t.lines().any(|l| l.trim() == line);
    if again(pine) || again(cands) { return Err(format!("{name} 이라는 후보가 이미 있다 — --name 으로 다른 이름을")) }
    let (a, b) = ("// 아래로 옮긴 생성물 — at-lab import 가 한 줄씩 적는다\n", "pub static ALL: &[&Candidate] = &[");
    if pine.matches(a).count() != 1 || cands.matches(b).count() != 1 { return Err("mod.rs 에서 등록할 자리를 못 찾음".into()) }
    Ok((pine.replace(a, &format!("{a}{line}\n")), cands.replace(b, &format!("{line}\n{b}&{name}::IT, "))))
}
/// 파일 넷을 쓰고 빌드한다. 실패하면 처음으로 되돌린다.
pub fn go(a: &Ask) -> Res<()> {
    let src = std::fs::read(&a.from).map_err(|e| format!("{}: {e}", a.from.display()))?;
    let (code, thin) = texts(a, &String::from_utf8_lossy(&src))?;
    let dir = a.root.join("rust/at-lab/src");
    let (pm, cm) = (dir.join("pine/mod.rs"), dir.join("candidates/mod.rs"));
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    if crate::candidates::find(&a.name).is_some() { return Err(format!("{} 이라는 후보가 이미 있다 — --name 으로 다른 이름을", a.name)) }      // also one mod.rs does not list (private/)
    let (pine, cands) = (read(&pm)?, read(&cm)?);
    let (np, nc) = registered(&a.name, &pine, &cands)?;
    let own = [dir.join(format!("pine/{}.rs", a.name)), dir.join(format!("candidates/{}.rs", a.name))];
    if let Some(p) = own.iter().find(|p| p.exists()) { return Err(format!("{} 이 이미 있다 — --name 으로 다른 이름을", p.display())) }
    let write = || -> Res<()> {
        for (p, t) in [(&own[0], &code), (&own[1], &thin), (&pm, &np), (&cm, &nc)] { at_ops::replace(p, t)? }
        let o = at_ops::cargo(&a.root).args(["build", "--release", "-q", "-p", "at-lab"]).output().map_err(|e| format!("cargo: {e}"))?;
        if o.status.success() { Ok(()) } else { Err(format!("빌드 실패\n{}", String::from_utf8_lossy(&o.stderr).lines().filter(|l| l.starts_with("error")).take(5).collect::<Vec<_>>().join("\n"))) }
    };
    write().map_err(|e| {
        let mut left: Vec<String> = [(&pm, &pine), (&cm, &cands)].iter().filter_map(|(p, t)| at_ops::replace(p, t).err()).collect();
        left.extend(own.iter().filter(|p| p.exists()).filter_map(|p| std::fs::remove_file(p).err().map(|e| format!("{}: {e}", p.display()))));
        if left.is_empty() { format!("{e}\n(파일은 되돌렸다)") } else { format!("{e}\n되돌리지 못한 파일: {}", left.join(" · ")) }
    })
}

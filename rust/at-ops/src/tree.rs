//! 작업 폴더(git worktree) — 담당·검수에게 줄 사본을 만들고 치운다. 치우기는 잃을 것이 없을 때만.
use crate::{ls, sh_in, Res};
use std::path::{Path, PathBuf};

/// 본 폴더의 것을 빌려 쓰는 자리(git 에 없다). 지울 때는 고리만 끊는다.
const LINKS: [&str; 2] = ["data/snapshots", "webapp/node_modules"];
/// git 이 안 보는 것 가운데 다시 만들 수 있는 것 — 이것만 남았으면 지워도 된다.
/// 자리까지 박는다 — 결과 폴더에 dist·target 이라는 이름이 있어도 결과물이다.
const REMADE: [&str; 5] = ["/rust/target/", "/webapp/node_modules", "/webapp/dist/", "__pycache__/", ".DS_Store"];

fn git(d: &Path, a: &[&str]) -> Res<String> { sh_in(d, &[&["git"], a].concat()) }
fn text(p: &Path) -> Res<&str> { p.to_str().ok_or_else(|| format!("{}: could not read the name", p.display())) }
struct Tree { dir: PathBuf, head: String, branch: Option<String>, locked: bool }
/// 본 폴더(첫 줄)를 뺀 작업 폴더들.
fn trees(root: &Path) -> Res<Vec<Tree>> {
    let t = git(root, &["worktree", "list", "--porcelain"])?;
    t.split("\n\n").filter(|b| !b.trim().is_empty()).skip(1).map(|b| {
        let get = |k: &str| b.lines().find_map(|l| l.strip_prefix(k)).map(String::from);
        Ok(Tree { dir: get("worktree ").ok_or("could not read the folder")?.into(), head: get("HEAD ").ok_or("could not read the commit")?, branch: get("branch refs/heads/"), locked: b.lines().any(|l| l.starts_with("locked")) })
    }).collect()
}
/// 지우면 잃는 것. 비어야 치울 수 있다.
fn loses(root: &Path, t: &Tree) -> Res<Vec<String>> {
    let mut bad = vec![];
    let n = git(root, &["rev-list", "--count", &format!("main..{}", t.head)])?;
    if t.locked { bad.push("locked (git worktree lock)".into()) }
    let busy = users(&t.dir)?;
    if !busy.is_empty() { bad.push(format!("a program running in it {}", busy.join(", "))) }
    if n.trim() != "0" { bad.push(format!("commits that are not in main: {}", n.trim())) }
    // 파일 하나씩 센다(status 는 폴더째 묶어 말한다) — .gitignore 에 있는 결과물도 잃는 것이다
    let mut keep: Vec<String> = git(&t.dir, &["status", "--porcelain", "-uno"])?.lines().filter_map(|l| l.get(3..)).map(String::from).collect();
    let skip: Vec<String> = REMADE.iter().map(|r| format!("--exclude={r}")).collect();
    let args: Vec<&str> = ["ls-files", "-o"].into_iter().chain(skip.iter().map(String::as_str)).collect();
    keep.extend(git(&t.dir, &args)?.lines().filter(|p| !(LINKS.contains(p) && t.dir.join(p).is_symlink())).map(String::from));
    // files made so that git answers 'nothing changed' even after an edit (assume-unchanged = lower case · skip-worktree = S)
    keep.extend(git(&t.dir, &["ls-files", "-v"])?.lines().filter(|l| l.starts_with(|c: char| c.is_ascii_lowercase() || c == 'S')).map(|l| format!("{} (marked to hide changes)", &l[2..])));
    if !keep.is_empty() { bad.push(format!("not committed {}: {}", keep.len(), keep.iter().take(8).cloned().collect::<Vec<_>>().join(" · "))) }
    Ok(bad)
}
/// 그 폴더(아래까지)를 작업 폴더로 삼아 도는 프로그램들.
fn users(d: &Path) -> Res<Vec<String>> {
    let d = d.canonicalize().map_err(|e| format!("{}: {e}", d.display()))?;
    // 남의 프로그램 하나를 못 읽어도 종료 코드가 1 이다 → 코드 대신 답에 이 프로그램이 있나로 본다
    let o = std::process::Command::new("lsof").args(["-a", "-d", "cwd", "-Fpn"]).output().map_err(|e| format!("lsof: {e}"))?;
    let (t, me) = (String::from_utf8_lossy(&o.stdout).into_owned(), format!("p{}", std::process::id()));
    if !t.lines().any(|l| l == me) { return Err("lsof: could not read the list of running programs".into()) }
    let (mut pid, mut out) = ("", vec![]);
    for l in t.lines() { if let Some(p) = l.strip_prefix('p') { pid = p } else if l.strip_prefix('n').is_some_and(|n| Path::new(n).starts_with(&d)) { out.push(pid.to_string()) } }
    Ok(out)
}
pub fn list(root: &Path) -> Res<String> {
    Ok(trees(root)?.iter().map(|t| {
        let s = if t.dir.exists() { loses(root, t).map_or_else(|e| e, |l| if l.is_empty() { "may be removed".into() } else { l.join(" / ") }) } else { "the folder is gone (git worktree prune)".into() };
        format!("{} [{}] {s}", t.dir.display(), t.branch.as_deref().unwrap_or("no branch"))
    }).collect::<Vec<_>>().join("\n"))
}
/// 커밋을 주면 그 커밋만 푼 사본(검수), 안 주면 폴더 이름의 새 가지(구현).
pub fn add(root: &Path, dir: &Path, commit: Option<&str>) -> Res<()> {
    let (d, name) = (text(dir)?, dir.file_name().and_then(|n| n.to_str()).ok_or("a folder name is needed")?);
    match commit { Some(c) => git(root, &["worktree", "add", "--detach", d, c])?, None => git(root, &["worktree", "add", "-b", name, d, "main"])? };
    for l in LINKS.iter().filter(|l| root.join(l).exists()) {
        let at = dir.join(l);
        std::fs::create_dir_all(at.parent().unwrap_or(dir)).and_then(|_| std::os::unix::fs::symlink(root.join(l), &at)).map_err(|e| format!("{}: {e}", at.display()))?;
    }
    Ok(())
}
/// 하나라도 잃을 것이 있으면 아무것도 지우지 않는다.
pub fn rm(root: &Path, dirs: &[String]) -> Res<()> {
    if dirs.is_empty() { return Err("a folder to remove is needed".into()) }
    let all = trees(root)?;
    let mut go = vec![];
    for d in dirs {
        let at = Path::new(d).canonicalize().map_err(|e| format!("{d}: {e}"))?;
        let t = all.iter().find(|t| t.dir.canonicalize().is_ok_and(|x| x == at)).ok_or_else(|| format!("{d}: not a working folder"))?;
        let bad = loses(root, t)?;
        if !bad.is_empty() { return Err(format!("{d}: {}", bad.join(" / "))) }
        go.push(t);
    }
    for t in go {
        git(root, &["worktree", "remove", text(&t.dir)?])?;
        if let Some(b) = &t.branch { // main 에 다 든 것은 위에서 봤다 — -d 는 본 폴더의 지금 가지와 견줘 거절한다
            git(root, &["branch", "-D", b])?; }
        println!("removed {}", t.dir.display());
    }
    for l in LINKS.iter().map(|l| root.join(l)).filter(|p| p.exists()) { if ls(&l)?.is_empty() { return Err(format!("{}: empty — check whether the deletion followed a link", l.display())) } }
    Ok(())
}

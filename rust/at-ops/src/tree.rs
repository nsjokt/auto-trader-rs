//! Working folders (git worktree) — makes and removes copies for workers and reviewers. Removes only when nothing would be lost.
use crate::{ls, sh_in, Res};
use std::path::{Path, PathBuf};

/// Places borrowed from the main folder (not in git). On removal only the link is cut.
const LINKS: [&str; 2] = ["data/snapshots", "webapp/node_modules"];
/// Of what git does not look at, the things that can be made again — with only these left a folder may be removed.
/// The place is part of it — a dist or target inside a results folder is still a result.
const REMADE: [&str; 5] = ["/rust/target/", "/webapp/node_modules", "/webapp/dist/", "__pycache__/", ".DS_Store"];

fn git(d: &Path, a: &[&str]) -> Res<String> { sh_in(d, &[&["git"], a].concat()) }
fn text(p: &Path) -> Res<&str> { p.to_str().ok_or_else(|| format!("{}: could not read the name", p.display())) }
struct Tree { dir: PathBuf, head: String, branch: Option<String>, locked: bool }
/// The working folders without the main one (first line).
fn trees(root: &Path) -> Res<Vec<Tree>> {
    let t = git(root, &["worktree", "list", "--porcelain"])?;
    t.split("\n\n").filter(|b| !b.trim().is_empty()).skip(1).map(|b| {
        let get = |k: &str| b.lines().find_map(|l| l.strip_prefix(k)).map(String::from);
        Ok(Tree { dir: get("worktree ").ok_or("could not read the folder")?.into(), head: get("HEAD ").ok_or("could not read the commit")?, branch: get("branch refs/heads/"), locked: b.lines().any(|l| l.starts_with("locked")) })
    }).collect()
}
/// What would be lost by removing it. Must be empty before it can go.
fn loses(root: &Path, t: &Tree) -> Res<Vec<String>> {
    let mut bad = vec![];
    let n = git(root, &["rev-list", "--count", &format!("main..{}", t.head)])?;
    if t.locked { bad.push("locked (git worktree lock)".into()) }
    let busy = users(&t.dir)?;
    if !busy.is_empty() { bad.push(format!("a program running in it {}", busy.join(", "))) }
    if n.trim() != "0" { bad.push(format!("commits that are not in main: {}", n.trim())) }
    // Counted file by file (status lumps folders together) — results named in .gitignore are losses too
    let mut keep: Vec<String> = git(&t.dir, &["status", "--porcelain", "-uno"])?.lines().filter_map(|l| l.get(3..)).map(String::from).collect();
    let skip: Vec<String> = REMADE.iter().map(|r| format!("--exclude={r}")).collect();
    let args: Vec<&str> = ["ls-files", "-o"].into_iter().chain(skip.iter().map(String::as_str)).collect();
    keep.extend(git(&t.dir, &args)?.lines().filter(|p| !(LINKS.contains(p) && t.dir.join(p).is_symlink())).map(String::from));
    // files made so that git answers 'nothing changed' even after an edit (assume-unchanged = lower case · skip-worktree = S)
    keep.extend(git(&t.dir, &["ls-files", "-v"])?.lines().filter(|l| l.starts_with(|c: char| c.is_ascii_lowercase() || c == 'S')).map(|l| format!("{} (marked to hide changes)", &l[2..])));
    if !keep.is_empty() { bad.push(format!("not committed {}: {}", keep.len(), keep.iter().take(8).cloned().collect::<Vec<_>>().join(" · "))) }
    Ok(bad)
}
/// Programs that run with that folder (or one below it) as their working folder.
fn users(d: &Path) -> Res<Vec<String>> {
    let d = d.canonicalize().map_err(|e| format!("{}: {e}", d.display()))?;
    // The exit code is 1 when even one foreign program cannot be read → instead of the code, is this program itself in the answer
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
/// With a commit: a copy of just that commit (review); without: a new branch named after the folder (implementation).
pub fn add(root: &Path, dir: &Path, commit: Option<&str>) -> Res<()> {
    let (d, name) = (text(dir)?, dir.file_name().and_then(|n| n.to_str()).ok_or("a folder name is needed")?);
    match commit { Some(c) => git(root, &["worktree", "add", "--detach", d, c])?, None => git(root, &["worktree", "add", "-b", name, d, "main"])? };
    for l in LINKS.iter().filter(|l| root.join(l).exists()) {
        let at = dir.join(l);
        std::fs::create_dir_all(at.parent().unwrap_or(dir)).and_then(|_| std::os::unix::fs::symlink(root.join(l), &at)).map_err(|e| format!("{}: {e}", at.display()))?;
    }
    Ok(())
}
/// If even one of them would lose something, nothing is removed.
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
        if let Some(b) = &t.branch { // that main has all of it was checked above — -d compares with the main folder's present branch and refuses
            git(root, &["branch", "-D", b])?; }
        println!("removed {}", t.dir.display());
    }
    for l in LINKS.iter().map(|l| root.join(l)).filter(|p| p.exists()) { if ls(&l)?.is_empty() { return Err(format!("{}: empty — check whether the deletion followed a link", l.display())) } }
    Ok(())
}

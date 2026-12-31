//! The copy outside the volume — both the backup and the store the host's replay reads. Copies locked files only (they do not change any more) and checks the fingerprints. The original is only read.
use crate::{calendar as cal, sha::sha256, store::put};
use at_runtime::data::Res;
use serde_json::{json, Value};
use std::path::Path;

const KEEP_DAYS: i64 = 14;

/// verified = how many existing copies were checked again (full), mismatch = files whose fingerprint differs from the manifest (left out of the copy's list).
#[derive(Debug, Default, PartialEq)]
pub struct Copied { pub series: usize, pub copied: usize, pub present: usize, pub verified: usize, pub mismatch: Vec<String> }

/// dest/market = a copy in the shape of the store (dividend and split records too), dest/manifests/<date> = that day's lists, corrections and conflicts (14 days). full = check every existing copy again too (once a week).
pub fn export(root: &Path, dest: &Path, now_ms: i64, full: bool) -> Res<Copied> {
    let at = |p: &Path| { let p = p.display().to_string(); move |e: std::io::Error| format!("{p}: {e}") };
    let (mut out, market, days) = (Copied::default(), dest.join("market"), dest.join("manifests"));
    let keep = days.join(cal::iso(now_ms.div_euclid(cal::DAY_MS)).replace('-', ""));
    // First the dividends and splits: a copied bar of a split day without its record would read as a crash
    let acts = root.join("actions");
    std::fs::create_dir_all(market.join("actions")).map_err(at(&market))?;      // even without a record: a copy without the folder is one made before they were copied
    if acts.exists() {
        for e in std::fs::read_dir(&acts).map_err(at(&acts))? {
            let p = e.map_err(at(&acts))?.path();
            let name = p.file_name().ok_or_else(|| format!("{}: no name", p.display()))?;
            put(&market.join("actions").join(name), &std::fs::read(&p).map_err(at(&p))?)?;
        }
    }
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).map_err(at(&d))? {
            let p = e.map_err(at(&d))?.path();
            if p.is_dir() { dirs.push(p) }
        }
        let mf = d.join("manifest.json");
        if !mf.exists() { continue }
        let raw = std::fs::read(&mf).map_err(at(&mf))?;
        let mut m: Value = serde_json::from_slice(&raw).map_err(|e| format!("{}: {e}", mf.display()))?;
        let rel = d.strip_prefix(root).map_err(|e| e.to_string())?;
        let mut have = m["files"].as_object().cloned().ok_or_else(|| format!("{}: no files", mf.display()))?;
        have.retain(|_, v| v["locked"] == true);
        for (k, v) in have.clone() {
            let to = market.join(rel).join(&k);
            let old = to.exists();
            if old { out.present += 1; if !full { continue } out.verified += 1 }
            let from = if old { to.clone() } else { d.join(&k) };
            let b = std::fs::read(&from).map_err(at(&from))?;
            if v["sha256"] != sha256(&b).as_str() {
                out.mismatch.push(rel.join(&k).display().to_string());
                have.remove(&k);
                if old { std::fs::remove_file(&to).map_err(at(&to))? }      // a damaged copy is copied anew from the original next time (left in place it would be back on tomorrow's list)
                continue
            }
            if !old { put(&to, &b)?; out.copied += 1 }
        }
        (m["files"], m["retired"]) = (have.into(), json!({}));
        put(&market.join(rel).join("manifest.json"), m.to_string().as_bytes())?;
        put(&keep.join(rel).join("manifest.json"), &raw)?;
        out.series += 1;
    }
    if out.series == 0 { return Err(format!("{}: no series to copy at all — look at the link of the store folder", root.display())) }
    for name in ["corrections.jsonl", "conflicts.jsonl"] {
        let p = root.join(name);
        if !p.exists() { continue }
        let b = std::fs::read(&p).map_err(at(&p))?;
        for d in [&keep, &market] { put(&d.join(name), &b)? }
    }
    let oldest = cal::iso(now_ms.div_euclid(cal::DAY_MS) - KEEP_DAYS).replace('-', "");
    for e in std::fs::read_dir(&days).map_err(at(&days))? {
        let e = e.map_err(at(&days))?;
        if *e.file_name().to_string_lossy() < *oldest { std::fs::remove_dir_all(e.path()).map_err(at(&e.path()))? }
    }
    put(&dest.join("last_export.json"), json!({"at": now_ms, "series": out.series, "copied": out.copied, "present": out.present, "verified": out.verified, "mismatch": out.mismatch}).to_string().as_bytes())?;
    Ok(out)
}

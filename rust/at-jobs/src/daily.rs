//! Records with one file per day — appending to a parquet file (of equal rows only the first) and marking the minutes it was alive (alive_YYYYMMDD.txt). Used by the liquidation (liq) and order-book (book) collectors.
//! A file is written whole and swapped in — a death in mid-write leaves the old one. One writing program per folder.
use crate::Res;
use arrow_array::{Array, ArrayRef, Float64Array, Int64Array, RecordBatch, StringArray};
use at_runtime::replay::{iso_naive, parse_iso};
use parquet::arrow::{arrow_reader::ParquetRecordBatchReaderBuilder, ArrowWriter};
use parquet::{basic::Compression, file::properties::WriterProperties};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Cell { I(i64), F(f64), S(String), No }
/// The first cell = ts (ms).
pub type Row = Vec<Cell>;
/// Column names and kinds (i integer · f decimal · s text).
pub type Cols<'a> = &'a [(String, char)];

/// Day (UTC) → 20261226
pub fn day(ms: i64) -> String { iso_naive(ms * 1000)[..10].replace('-', "") }

fn parse(f: File, cols: Cols) -> Res<Vec<Row>> {
    let mut out = vec![];
    for b in ParquetRecordBatchReaderBuilder::try_new(f).and_then(|b| b.build()).map_err(|e| e.to_string())? {
        let b = b.map_err(|e| e.to_string())?;
        if let Some(x) = b.schema().fields().iter().find(|x| cols.iter().all(|c| c.0 != *x.name())) { return Err(format!("unknown column {}", x.name())) }
        let at = out.len();
        out.resize(at + b.num_rows(), vec![]);
        for (name, kind) in cols {
            let a = b.column_by_name(name);
            let (i, f, s) = (a.and_then(|a| a.as_any().downcast_ref::<Int64Array>()), a.and_then(|a| a.as_any().downcast_ref::<Float64Array>()), a.and_then(|a| a.as_any().downcast_ref::<StringArray>()));
            if a.is_some() && !matches!((kind, i, f, s), ('i', Some(_), ..) | ('f', _, Some(_), _) | ('s', .., Some(_))) { return Err(format!("column {name} is of another type")) }
            for (k, r) in out[at..].iter_mut().enumerate() {
                r.push(if a.is_none_or(|a| a.is_null(k)) { Cell::No } else if let Some(a) = i { Cell::I(a.value(k)) } else if let Some(a) = f { Cell::F(a.value(k)) } else { Cell::S(s.unwrap().value(k).into()) });
            }
        }
    }
    Ok(out)
}
/// A file that cannot be read (cut off by the old collector) is moved aside and a new one is started — stopping there would lose what is still to come.
pub fn read(p: &Path, cols: Cols) -> Res<Vec<Row>> {
    let f = match File::open(p) { Ok(f) => f, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]), Err(e) => return Err(format!("{}: {e}", p.display())) };
    parse(f, cols).or_else(|e| {
        let aside = (0..).map(|n| PathBuf::from(format!("{}.broken{n}", p.display()))).find(|x| !x.exists()).unwrap();
        fs::rename(p, &aside).map_err(|x| format!("{}: {x}", p.display()))?;
        let say = format!("a record file that cannot be read was put aside and a new one started: {} — {e}", aside.display());
        eprintln!("{say}");
        let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if let Err(x) = crate::alerts::put(&dir.with_file_name("alert_outbox"), at_runtime::ledger::now_s(), "collector", "warning", &say) { eprintln!("the alert could not be left either: {x}") }      // the recording goes on all the same
        Ok(vec![])
    })
}
fn write(p: &Path, cols: Cols, rows: &[Row]) -> Res<()> {
    let col = |k: usize| -> ArrayRef {
        let cells = rows.iter().map(|r| &r[k]);
        match cols[k].1 {
            'i' => Arc::new(cells.map(|c| if let Cell::I(x) = c { Some(*x) } else { None }).collect::<Int64Array>()),
            'f' => Arc::new(cells.map(|c| if let Cell::F(x) = c { Some(*x) } else { None }).collect::<Float64Array>()),
            _ => Arc::new(cells.map(|c| if let Cell::S(x) = c { Some(x.as_str()) } else { None }).collect::<StringArray>()),
        }
    };
    let tmp = p.with_extension("tmp");
    let go = || -> Result<(), Box<dyn std::error::Error>> {
        let b = RecordBatch::try_from_iter_with_nullable(cols.iter().enumerate().map(|(k, c)| (&c.0, col(k), true)))?;
        let mut w = ArrowWriter::try_new(File::create(&tmp)?, b.schema(), Some(WriterProperties::builder().set_compression(Compression::SNAPPY).build()))?;
        w.write(&b)?;
        w.into_inner()?.sync_all()?;
        Ok(fs::rename(&tmp, p)?)
    };
    go().map_err(|e| {
        let _ = fs::remove_file(&tmp);      // even if this fails too, the thing to report is the write error
        format!("{}: {e}", p.display())
    })
}

/// Appends rows to the file of their day (<head>_YYYYMMDD.parquet). Of rows with the same key the one already there stays. Returns (rows newly written, day → rows in that file).
pub fn append(dir: &Path, head: &str, cols: Cols, rows: Vec<Row>, key: &dyn Fn(&Row) -> String) -> Res<(usize, BTreeMap<String, usize>)> {
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (mut days, mut new, mut total) = (BTreeMap::<String, Vec<Row>>::new(), 0, BTreeMap::new());
    for r in rows { if let Cell::I(ts) = r[0] { days.entry(day(ts)).or_default().push(r) } }
    for (d, l) in days {
        let p = dir.join(format!("{head}_{d}.parquet"));
        let mut all = read(&p, cols)?;
        let (mut seen, old): (HashSet<String>, usize) = (all.iter().map(key).collect(), all.len());
        all.extend(l.into_iter().filter(|r| seen.insert(key(r))));
        if all.len() > old { write(&p, cols, &all)? }
        new += all.len() - old;
        total.insert(d, all.len());
    }
    Ok((new, total))
}

// ── minutes it was alive: one line = "HH:MM" (UTC). A stretch without lines = collection had stopped (as opposed to a quiet market) ──
fn hhmm(l: &str) -> Option<i64> {
    let b = l.as_bytes();
    if b.len() != 5 || b[2] != b':' { return None }
    let (h, m): (i64, i64) = (l[..2].parse().ok()?, l[3..].parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}
/// Writes the minutes from `from` to `to` (epoch minutes, both ends included). Minutes already written are skipped, a cut-off last line is removed.
pub fn mark(dir: &Path, from: i64, to: i64) -> Res<()> {
    let mut days = BTreeMap::<i64, Vec<i64>>::new();
    for m in from..=to { days.entry(m.div_euclid(1440)).or_default().push(m.rem_euclid(1440)) }
    for (d, l) in days {
        let p = dir.join(format!("alive_{}.txt", day(d * 86_400_000)));
        let e = |x: std::io::Error| format!("{}: {x}", p.display());
        let mut f = File::options().append(true).create(true).open(&p).map_err(e)?;
        let old = String::from_utf8_lossy(&fs::read(&p).map_err(e)?).into_owned();
        let whole = &old[..old.rfind('\n').map_or(0, |i| i + 1)];
        if whole.len() < old.len() { f.set_len(whole.len() as u64).map_err(e)? }
        let last = whole.lines().filter_map(hhmm).max().unwrap_or(-1);
        f.write_all(l.iter().filter(|m| **m > last).map(|m| format!("{:02}:{:02}\n", m / 60, m % 60)).collect::<String>().as_bytes()).map_err(e)?;
    }
    Ok(())
}
/// The last minute it was alive (epoch minutes). No record = None, unreadable = an error.
pub fn last_alive(dir: &Path) -> Res<Option<i64>> {
    let er = |x: std::io::Error| format!("{}: {x}", dir.display());
    let all = match fs::read_dir(dir) { Ok(l) => l.collect::<Result<Vec<_>, _>>().map_err(er)?, Err(x) if x.kind() == std::io::ErrorKind::NotFound => vec![], Err(x) => return Err(er(x)) };
    let mut l: Vec<String> = all.into_iter().filter_map(|e| e.file_name().into_string().ok()?.strip_prefix("alive_")?.strip_suffix(".txt").map(String::from)).filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).collect();
    l.sort();
    for d in l.iter().rev() {
        if let Some(m) = fs::read_to_string(dir.join(format!("alive_{d}.txt"))).map_err(er)?.lines().filter_map(hhmm).max() {
            return Ok(Some(parse_iso(&format!("{}-{}-{}T00:00:00", &d[..4], &d[4..6], &d[6..]))?.div_euclid(60_000_000) + m))
        }
    }
    Ok(None)
}

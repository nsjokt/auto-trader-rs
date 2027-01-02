//! Writes a table to a parquet file. Shared by the tests of every crate: `#[path = "../../testkit/table.rs"] mod table;`
pub fn save(p: &std::path::Path, b: &arrow_array::RecordBatch) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let mut w = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(p).unwrap(), b.schema(), None).unwrap();
    w.write(b).unwrap();
    w.close().unwrap();
}

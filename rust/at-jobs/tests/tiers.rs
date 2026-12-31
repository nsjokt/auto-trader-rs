//! Maintenance margin tiers — with saved answers. An exchange that did not answer keeps its old values.
use at_jobs::tiers::run;
use at_jobs::Res;
use serde_json::{json, Value};

const NOW: i64 = 1_798_243_200_000_000;      // 2026-12-26T00:00
fn net(url: &str) -> Res<(u16, String)> {
    let c = ["ETH", "SOL", "BTC"].into_iter().find(|c| url.contains(c)).unwrap();
    Ok((200, if url.contains("instruments") { json!({"data": [{"ctVal": if c == "ETH" { "0.1" } else { "1" }}]}) }
        else if url.contains("position-tiers") { json!({"data": [{"minSz": "1001", "maxSz": "2000", "mmr": "0.01"}, {"minSz": "0", "maxSz": "1000", "mmr": "0.004"}]}) }
        else { json!({"result": {"list": [{"riskLimitValue": "300", "maintenanceMargin": "0.02", "mmDeduction": "4"}, {"riskLimitValue": "200", "maintenanceMargin": "0.005", "mmDeduction": ""}]}}) }.to_string()))
}

#[test]
fn shape_order_and_kept_venues() {
    let p = std::env::temp_dir().join(format!("at_tiers_{}.json", std::process::id()));
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&p).unwrap()).unwrap();
    let old = json!({"binance": {"LINKUSDT": [[0.0, 5000.0, 0.0065, 0.0]]}, "okx": {"ETHUSDT": [[0.0, 1.0, 0.5, 0.0]]}, "source": {"binance": "testnet"}, "updated_at": {"binance": "old", "okx": "old"}, "fetched_at": "old"});
    std::fs::write(&p, old.to_string()).unwrap();
    run(&p, NOW, &net).unwrap();
    let new = read();
    let at = "2026-12-26T00:00:00+00:00";
    assert_eq!((&new["binance"], &new["source"], &new["updated_at"], &new["fetched_at"]), (&old["binance"], &old["source"], &json!({"binance": "old", "okx": at, "bybit": at}), &json!(at)));
    assert_eq!(new["okx"], json!({"ETHUSDT": [[0.0, 100.0, 0.004, 0.0], [1001.0 * 0.1, 200.0, 0.01, 0.0]], "SOLUSDT": [[0.0, 1000.0, 0.004, 0.0], [1001.0, 2000.0, 0.01, 0.0]], "BTCUSDT": [[0.0, 1000.0, 0.004, 0.0], [1001.0, 2000.0, 0.01, 0.0]]}));
    assert_eq!(new["bybit"]["SOLUSDT"], json!([[0.0, 200.0, 0.005, 0.0], [200.0, 300.0, 0.02, 4.0]]));

    // If one exchange fails or gives odd values, only that one keeps its old values
    for bad in ["{\"data\": []}", "{\"data\": [{\"ctVal\": \"1\", \"minSz\": \"0\", \"maxSz\": \"5\", \"mmr\": \"1.5\"}]}", "{\"data\": [{\"ctVal\": \"1\", \"minSz\": \"0\", \"maxSz\": \"x\", \"mmr\": \"0.1\"}]}", "{\"code\": \"50011\", \"data\": []}",
        "{\"data\": [{\"ctVal\": \"1\", \"minSz\": \"0\", \"maxSz\": \"5\", \"mmr\": \"0.1\"}, {\"minSz\": \"9\", \"maxSz\": \"20\", \"mmr\": \"0.2\"}]}", "{\"data\": [{\"ctVal\": \"1\", \"minSz\": \"3\", \"maxSz\": \"5\", \"mmr\": \"0.1\"}]}",
        "{\"data\": [{\"ctVal\": \"1\", \"minSz\": \"0\", \"maxSz\": \"5\", \"mmr\": \"0.2\"}, {\"minSz\": \"5\", \"maxSz\": \"9\", \"mmr\": \"0.1\"}]}"] {
        std::fs::write(&p, old.to_string()).unwrap();
        let e = run(&p, NOW, &|u| if u.contains("okx") { Ok((200, bad.into())) } else { net(u) }).unwrap_err();
        assert!(e.contains("okx: ") && read()["okx"] == old["okx"] && read()["updated_at"] == json!({"binance": "old", "okx": "old", "bybit": at}), "{e}");
    }
    std::fs::write(&p, old.to_string()).unwrap();
    assert!(run(&p, NOW, &|_| Ok((503, String::new()))).is_err() && read() == old);
    std::fs::write(&p, "{\"binance\": {").unwrap();      // overwriting a broken table would lose Binance's part
    assert!(run(&p, NOW, &net).is_err() && std::fs::read_to_string(&p).unwrap() == "{\"binance\": {");
    std::fs::remove_file(&p).unwrap();
}

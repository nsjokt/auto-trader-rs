//! M107.2: the public config alone builds its plans in either shape; a strategy section the build has no registration for stops
//! (a build without the private part must not silently drop the engines a config asks for).
use at_engines::spec::plans;
use serde_json::{json, Value};

fn public() -> Value { at_runtime::yaml::read(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config.yaml")).unwrap() }

#[test]
fn a_strategy_section_this_build_does_not_have_stops() {
    let ids: Vec<&str> = plans(&public()).unwrap().iter().map(|p| p.decl.id).collect();
    assert_eq!(ids, ["directional", "directional"]);
    let mut c = public();
    c["no_such_strategy"] = json!({"runtime": "rust", "enabled": false});
    assert!(plans(&c).err().is_some_and(|e| e.contains("no_such_strategy")));
    let mut c = public();
    c["equity"] = json!({"no_such_stock": {"runtime": "rust"}});
    assert!(plans(&c).err().is_some_and(|e| e.contains("no_such_stock")));
}

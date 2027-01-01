use super::*;
use serde_json::json;

#[test]
fn only_new_stable_unambiguous_versions() {
    let mut release = json!({"tag_name":"v0.10.0","draft":false,"prerelease":false,"assets":[{"state":"uploaded","size":50,"digest":digest(b"test"),"name":"Roundcheck-0.10.0-windows-x64.zip"}]});
    let parse = |r: &serde_json::Value, current| select(&serde_json::to_vec(r).unwrap(), current);
    let asset = parse(&release, "0.9.9").unwrap().unwrap();
    assert!(parse(&release, "0.10.0").unwrap().is_none());
    assert!(parse(&release, "1.0.0").unwrap().is_none());
    assert!(verify(&asset, &[0; 50]).is_none());
    for bad in ["0.01.2", "0.1.1-rc.1", "0.1.1/foo", "1.2", "1.2.3.4"] {
        assert!(version(bad).is_none());
    }
    release["prerelease"] = json!(true);
    assert!(parse(&release, "0.3.0").is_err());
    release["prerelease"] = json!(false);
    let duplicate = release["assets"][0].clone();
    release["assets"].as_array_mut().unwrap().push(duplicate);
    assert!(parse(&release, "0.3.0").is_err());
}

#[test]
#[ignore = "Checks the public stable ZIP without executing it"]
fn published_package() {
    let asset = latest("0.0.0").unwrap().unwrap();
    let files = fetch(&asset).unwrap();
    assert!(files.iter().all(|f| !f.is_empty()));
}

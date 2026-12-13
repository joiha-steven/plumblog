use super::*;

/// The fixture's document for `name`, its files filtered by `keep`.
fn entry(name: &str, keep: fn(&str) -> bool) -> (PackageRef, PushedPlugin) {
    let value = fixture::value(name, 1);
    let r = PackageRef::parse(PackageKind::Plugin, &value).expect("a reference");
    let mut doc = PushedPlugin::parse(&fixture::doc(name, 1, ""), name).expect("a document");
    doc.files.retain(|p, _| keep(p));
    (r, doc)
}

/// A plugin that no longer loads is reported with its name, package and why, never dropped.
#[test]
fn an_unloadable_plugin_is_reported_not_dropped() {
    let set = Set {
        docs: vec![
            entry("good", |_| true),
            entry("broken", |p| p != "plugin.toml.json"),
        ],
        rejected: Vec::new(),
        incomplete: false,
    };
    let (loaded, unloaded) = set.plugins_with_files("partials/");
    let names: Vec<&str> = loaded.iter().map(|(p, _)| p.name()).collect();
    assert_eq!(names, ["good"]);
    let paths: Vec<&str> = loaded[0].1.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, ["partials/footer.html"]);
    assert_eq!(unloaded.len(), 1, "{unloaded:?}");
    assert_eq!(unloaded[0].name, "broken");
    assert_eq!(unloaded[0].package, fixture::value("broken", 1));
    assert!(!unloaded[0].detail.is_empty());
}

/// Through `read`: a document `check` rejects (here a hash that is not its reference's) is
/// reported by `plugins_with_files`, so the plugin Worker's deploy can log and skip it.
#[test]
fn a_document_read_rejects_is_reported_not_dropped() {
    let mut fake = fixture::Fake::default();
    let good = fixture::value("good", 1);
    let bad = fixture::value("bad", 2);
    fake.put(&good, fixture::doc("good", 1, ""));
    fake.put(&bad, fixture::doc("bad", 3, ""));
    let value = format!("{good},{bad}");
    let set = block(read(Some(&value), &fake.fetch(), true));
    assert!(!set.incomplete);
    assert_eq!(set.len(), 1, "theme reads keep only the good plugin");
    let (loaded, unloaded) = set.plugins_with_files("server/");
    let names: Vec<&str> = loaded.iter().map(|(p, _)| p.name()).collect();
    assert_eq!(names, ["good"]);
    assert_eq!(unloaded.len(), 1, "{unloaded:?}");
    assert_eq!(unloaded[0].name, "bad");
    assert_eq!(unloaded[0].package, bad);
    assert!(
        unloaded[0].detail.contains("hash"),
        "{}",
        unloaded[0].detail
    );
}

fn block<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("pending"),
    }
}

//! `blog restore` of encrypted backups (decision 2026-12-11-encrypted-backups): a `.sql.enc`
//! file and a weekly run the Worker encrypted (tools/worker-test/fixtures/site-backup-sealed,
//! written by backup-seal.test.mjs) restore with the key; without it, with another key, or from
//! a damaged file nothing changes, and nothing decrypted is ever saved.

use super::{
    DB, FILE, code, message, mutating, ok, opts, restore_with, save_backup, set_up, setting,
};
use crate::fake_cf::{Fake, Object};
use crate::seal::{TEST_SECRET, test_key};
use plumblog_auth::base64url::hex;
use plumblog_auth::sha256::sha256;
use plumblog_cli::migrations;
use plumblog_cli::restore::Options;
use plumblog_cli::seal::{SecretKey, seal};
use plumblog_cli::text::Code;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// As `blog backup` names it: the fingerprint of the key it was made for before `.sql.enc`.
const SEALED: &str = "backups/20261101T080000Z-plumblog.aaa8fff703b50b22.sql.enc";
const TEST_FINGERPRINT: &str = "aaa8fff703b50b22";
pub(super) const KEY_FILE: &str = "owner.key";

/// The live database's dump, sealed for the test key at [`SEALED`]; the plain one removed.
fn sealed_backup(fake: &Fake, dir: &crate::TempDir) -> Vec<u8> {
    let text = save_backup(fake, dir);
    std::fs::remove_file(dir.0.join(FILE)).unwrap();
    let s = seal(text.as_bytes(), &test_key().public()).unwrap();
    std::fs::write(dir.0.join(SEALED), &s).unwrap();
    std::fs::write(dir.0.join(KEY_FILE), TEST_SECRET).unwrap();
    s
}

fn sealed_opts(bundle: &Path, yes: bool, key_file: Option<&str>) -> Options {
    Options {
        file: PathBuf::from(SEALED),
        key_file: key_file.map(PathBuf::from),
        ..opts(bundle, yes)
    }
}

/// Every request after `from` only reads.
fn nothing_changed(fake: &Fake, from: usize) {
    let changed: Vec<String> = fake.requests()[from..]
        .iter()
        .filter(|r| mutating(r))
        .map(|r| format!("{} {}", r.method, r.path))
        .collect();
    assert!(changed.is_empty(), "{changed:?}");
}

#[test]
fn an_encrypted_file_restores_with_its_key_and_only_with_it() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    super::put(&fake, "only_in_backup", "b");
    let s = sealed_backup(&fake, &dir);
    fake.exec(DB, "DELETE FROM settings WHERE key = 'only_in_backup'");
    let n = fake.requests().len();

    let r = restore_with(&fake, &dir, &sealed_opts(&bundle, true, None));
    assert_eq!(code(&r), Code::RestoreKeyNeeded, "{}", r.out);
    assert!(message(&r).contains("--key-file") && message(&r).contains("PLUMBLOG_BACKUP_KEY"));
    assert_eq!(fake.requests().len(), n, "refused before any call");

    let other = SecretKey::generate().unwrap();
    std::fs::write(dir.0.join("other.key"), other.text()).unwrap();
    let r = restore_with(&fake, &dir, &sealed_opts(&bundle, true, Some("other.key")));
    assert_eq!(code(&r), Code::RestoreWrongKey, "{}", r.out);
    // Both keys named: the one the file's name says it needs, and the one given.
    assert!(
        message(&r).contains(TEST_FINGERPRINT)
            && message(&r).contains(&other.public().fingerprint()),
        "{}",
        message(&r)
    );
    // A file renamed without its fingerprint: the key it needs is unknown, the given one named.
    let bare = "backups/20261101T080000Z-plumblog.sql.enc";
    std::fs::copy(dir.0.join(SEALED), dir.0.join(bare)).unwrap();
    let o = Options {
        file: PathBuf::from(bare),
        ..sealed_opts(&bundle, true, Some("other.key"))
    };
    let r = restore_with(&fake, &dir, &o);
    assert_eq!(code(&r), Code::RestoreWrongKey, "{}", r.out);
    assert!(
        message(&r).contains("unknown") && message(&r).contains(&other.public().fingerprint()),
        "{}",
        message(&r)
    );
    std::fs::remove_file(dir.0.join(bare)).unwrap();

    std::fs::write(dir.0.join("junk.key"), "hello").unwrap();
    let r = restore_with(&fake, &dir, &sealed_opts(&bundle, true, Some("junk.key")));
    assert_eq!(code(&r), Code::RestoreKeyUnreadable, "{}", r.out);
    let r = restore_with(
        &fake,
        &dir,
        &sealed_opts(&bundle, true, Some("missing.key")),
    );
    assert_eq!(code(&r), Code::RestoreKeyUnreadable, "{}", r.out);

    // Cut, or a byte changed in its second block: named as such, nothing read further.
    std::fs::write(dir.0.join(SEALED), &s[..s.len() - 5]).unwrap();
    let r = restore_with(&fake, &dir, &sealed_opts(&bundle, true, Some(KEY_FILE)));
    let want = Code::RestoreEncryptedTruncated;
    assert_eq!(code(&r), want, "{}", r.out);
    let mut bad = s.clone();
    let at = bad.len() - 3;
    bad[at] ^= 1;
    std::fs::write(dir.0.join(SEALED), &bad).unwrap();
    let r = restore_with(&fake, &dir, &sealed_opts(&bundle, true, Some(KEY_FILE)));
    assert!(
        matches!(
            code(&r),
            Code::RestoreEncryptedDamaged | Code::RestoreWrongKey
        ),
        "{}",
        r.out
    );
    assert_eq!(
        fake.requests().len(),
        n,
        "every refusal came before any call"
    );

    // The key in the environment's place, then the key file: the restore runs.
    std::fs::write(dir.0.join(SEALED), &s).unwrap();
    let env = Options {
        key_text: Some(TEST_SECRET.into()),
        ..sealed_opts(&bundle, false, None)
    };
    let r = restore_with(&fake, &dir, &env);
    assert_eq!(code(&r), Code::RestoreUnconfirmed, "{}", r.out);
    assert!(
        r.out.contains("2026-11-01T08:00:00Z"),
        "the date from the name: {}",
        r.out
    );
    nothing_changed(&fake, n);
    let r = restore_with(&fake, &dir, &sealed_opts(&bundle, true, Some(KEY_FILE)));
    ok(&r);
    assert_eq!(setting(&fake, "only_in_backup").as_deref(), Some("\"b\""));
    assert!(!dir.0.join(FILE).exists(), "nothing decrypted written");
}

fn put_bytes(fake: &Fake, key: &str, body: Vec<u8>) {
    fake.state().objects.insert(
        format!("plumblog-media/{key}"),
        Object {
            body: String::new(),
            etag: Some(crate::fake_cf::md5_hex(&body)),
            bytes: Some(body),
        },
    );
}

/// The Worker's sealed run, put in R2 as the job left it; returns its id.
pub(super) fn upload_sealed_run(fake: &Fake) -> (String, Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/worker-test/fixtures/site-backup-sealed");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
            .unwrap();
    let run = manifest["run"].as_str().unwrap().to_string();
    for e in std::fs::read_dir(&root).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_str().unwrap().to_string();
        put_bytes(
            fake,
            &format!("_plumblog/backups/{run}/{name}"),
            std::fs::read(&p).unwrap(),
        );
    }
    (run, manifest)
}

fn site_opts(bundle: &Path, run: &str, yes: bool, key_file: Option<&str>) -> Options {
    Options {
        yes,
        allow_other_site: true,
        bundle: Some(bundle.to_path_buf()),
        from_site_backup: Some(run.into()),
        key_file: key_file.map(PathBuf::from),
        ..Options::default()
    }
}

#[test]
fn the_jobs_encrypted_copy_restores_through_the_command_in_memory() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let (run, manifest) = upload_sealed_run(&fake);
    std::fs::write(dir.0.join(KEY_FILE), TEST_SECRET).unwrap();
    let n = fake.requests().len();

    let r = restore_with(&fake, &dir, &site_opts(&bundle, &run, true, None));
    assert_eq!(code(&r), Code::RestoreKeyNeeded, "{}", r.out);
    let other = SecretKey::generate().unwrap();
    std::fs::write(dir.0.join("other.key"), other.text()).unwrap();
    let r = restore_with(
        &fake,
        &dir,
        &site_opts(&bundle, &run, true, Some("other.key")),
    );
    assert_eq!(code(&r), Code::RestoreWrongKey, "{}", r.out);
    assert!(
        message(&r).contains(manifest["recipient"].as_str().unwrap()),
        "{}",
        message(&r)
    );
    nothing_changed(&fake, n);

    let r = restore_with(&fake, &dir, &site_opts(&bundle, &run, true, Some(KEY_FILE)));
    ok(&r);
    assert!(r.out.contains("is encrypted for key"), "{}", r.out);
    assert!(!dir.0.join("backups").exists(), "nothing saved to disk");
    // What the restore put back is the plaintext the parts open to.
    let mut text = Vec::new();
    for p in manifest["parts"].as_array().unwrap() {
        let key = format!(
            "plumblog-media/_plumblog/backups/{run}/{}",
            p["name"].as_str().unwrap()
        );
        let body = fake.state().objects[&key].bytes.clone().unwrap();
        text.extend(plumblog_cli::seal::open(&body, &test_key()).unwrap());
    }
    let copy = rusqlite::Connection::open_in_memory().unwrap();
    copy.execute_batch(&format!(
        "BEGIN;\n{}\nCOMMIT;",
        String::from_utf8(text).unwrap()
    ))
    .unwrap();
    let want: i64 = copy
        .query_row("SELECT count(*) FROM posts", [], |r| r.get(0))
        .unwrap();
    assert!(want > 1);
    assert_eq!(
        fake.sql(DB, "SELECT count(*) AS n FROM posts")[0]["n"],
        want
    );
}

#[test]
fn a_changed_encrypted_part_is_refused_even_with_its_hash_rewritten() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let (run, mut manifest) = upload_sealed_run(&fake);
    std::fs::write(dir.0.join(KEY_FILE), TEST_SECRET).unwrap();
    // Part 2's last byte flipped, and the manifest made to agree: only the cipher can tell.
    let name = manifest["parts"][1]["name"].as_str().unwrap().to_string();
    let key = format!("plumblog-media/_plumblog/backups/{run}/{name}");
    let mut body = fake.state().objects[&key].bytes.clone().unwrap();
    let last = body.len() - 1;
    body[last] ^= 1;
    manifest["parts"][1]["sha256"] = hex(&sha256(&body)).into();
    put_bytes(&fake, &format!("_plumblog/backups/{run}/{name}"), body);
    put_bytes(
        &fake,
        &format!("_plumblog/backups/{run}/manifest.json"),
        manifest.to_string().into_bytes(),
    );
    let n = fake.requests().len();
    let r = restore_with(&fake, &dir, &site_opts(&bundle, &run, true, Some(KEY_FILE)));
    assert_eq!(code(&r), Code::RestoreEncryptedDamaged, "{}", r.out);
    assert!(message(&r).contains(&name), "{}", message(&r));
    nothing_changed(&fake, n);
}

/// The private key given in the environment never shows in `{:?}` (a log line, a panic).
#[test]
fn options_debug_never_prints_the_private_key() {
    assert_eq!(test_key().public().fingerprint(), TEST_FINGERPRINT);
    let o = Options {
        key_file: Some(PathBuf::from(KEY_FILE)),
        key_text: Some(TEST_SECRET.into()),
        ..Options::default()
    };
    let shown = format!("{o:?} {o:#?}");
    assert!(!shown.contains(TEST_SECRET), "{shown}");
    assert!(!shown.contains("plumblog-backup-secret"), "{shown}");
    assert!(shown.contains("key_text: Some(\"<hidden>\")"), "{shown}");
    assert!(shown.contains(KEY_FILE), "the rest still shows: {shown}");
    assert!(format!("{:?}", Options::default()).contains("key_text: None"));
}

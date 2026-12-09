//! `blog theme|plugin pack | keygen | verify` (docs/decisions/2026-12-08-package-zip.md): a
//! checked theme or plugin folder becomes one zip, signed with the author's key when given one.
//! Both kinds share every step but the build; `kind` picks it.

use super::{DOCUMENT, PUBLIC_KEY, Reason, SIGNATURE, SUMS};
use crate::release::minisign::SecretKey;
use crate::setup::Failure;
use crate::text::{Code, Text};
use crate::theme::store;
use plumblog_i18n::{Key, key};
use plumblog_model::package_store::PackageKind;
use plumblog_release::minisign::key_id_hex;
use plumblog_release::sha256_hex;
use plumblog_render::Problem;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Failure>;

/// The secret key file `keygen` writes next to `minisign.pub`.
pub const SECRET_FILE: &str = "package.key";

// Plain comments: clap prints doc comments of a derive as help text.
// `blog theme|plugin pack <folder> [--key <file>] [--out <folder>]`.
#[derive(clap::Args, Clone, Debug)]
pub struct PackArgs {
    pub dir: PathBuf,
    #[arg(long)]
    pub key: Option<PathBuf>,
    #[arg(long, default_value = ".")]
    pub out: PathBuf,
}

// `blog theme|plugin keygen <folder>`.
#[derive(clap::Args, Clone, Debug)]
pub struct KeygenArgs {
    pub dir: PathBuf,
}

// `blog theme|plugin verify <zip>`.
#[derive(clap::Args, Clone, Debug)]
pub struct VerifyArgs {
    pub zip: PathBuf,
}

/// A checked, built theme: what `install` sends and `pack` zips.
pub struct Built {
    pub id: String,
    pub version: String,
    /// The document as sent: the push document plus `id`.
    pub body: Vec<u8>,
    /// Each distinct file by its SHA-256.
    pub files: BTreeMap<String, Vec<u8>>,
}

fn fail(code: Code, text: &Text, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, text, k, args)
}

/// Checks and builds the folder as a `kind` package. A folder of the other kind is refused
/// first, with the command that fits it.
///
/// # Errors
/// As [`build`] or [`build_plugin`], or the folder is of the other kind.
pub fn build_as(text: &Text, kind: PackageKind, dir: &Path, out: &mut dyn Write) -> Result<Built> {
    let has = |f: &str| dir.join(f).is_file();
    let wrong = match kind {
        PackageKind::Theme if has("plugin.toml") && !has("theme.toml") => {
            Some(key!("cli.package.wrong.not_theme"))
        }
        PackageKind::Plugin if has("theme.toml") && !has("plugin.toml") => {
            Some(key!("cli.package.wrong.not_plugin"))
        }
        _ => None,
    };
    if let Some(k) = wrong {
        let args = [("path", dir.display().to_string())];
        return Err(fail(Code::PackageInvalid, text, k, &args));
    }
    match kind {
        PackageKind::Theme => build(text, dir, out),
        PackageKind::Plugin => build_plugin(text, dir, out),
    }
}

/// Checks and builds the theme in `dir`, printing the check's report to `out`.
///
/// # Errors
/// The check's findings, a build problem, or a `theme.toml` without `id`.
pub fn build(text: &Text, dir: &Path, out: &mut dyn Write) -> Result<Built> {
    let report = crate::theme::check_theme(text, dir)
        .map_err(|(code, message)| Failure { code, message })?;
    let _ = write!(out, "{report}");
    let built = store::build(dir).map_err(|(path, reason)| {
        let args = [("path", path), ("reason", reason.words(text))];
        fail(
            Code::ThemeInvalid,
            text,
            key!("cli.error.theme_invalid"),
            &args,
        )
    })?;
    let manifest: Value = built
        .doc
        .files
        .get("theme.toml.json")
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    let id = manifest
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let id = id.ok_or_else(|| {
        fail(
            Code::ThemeInvalid,
            text,
            key!("cli.theme.install.no_id"),
            &[],
        )
    })?;
    let internal = |e: serde_json::Error| crate::media_clean::internal(text, &e.to_string());
    let mut doc = serde_json::to_value(&built.doc).map_err(internal)?;
    doc["id"] = json!(id);
    let body = serde_json::to_vec(&doc).map_err(internal)?;
    let files = built
        .doc
        .assets
        .iter()
        .filter_map(|(path, sha)| Some((sha.clone(), built.assets.get(path)?.clone())))
        .collect();
    Ok(Built {
        id,
        version: built.doc.version.clone(),
        body,
        files,
    })
}

/// Checks and builds the plugin in `dir`: the plugin check first, then what a package may not
/// be (Worker bindings, undeclared hosts, a bundled plugin's name).
///
/// # Errors
/// The check's findings, the package problems, or a build problem.
pub fn build_plugin(text: &Text, dir: &Path, out: &mut dyn Write) -> Result<Built> {
    let report = crate::theme::check_plugin(text, dir)
        .map_err(|(code, message)| Failure { code, message })?;
    let _ = write!(out, "{report}");
    let problems = plugin_problems(text, dir)?;
    if !problems.is_empty() {
        let said: Vec<String> = problems
            .iter()
            .map(|p| crate::problem_text::said(text, p))
            .collect();
        let args = [("problems", said.join("; "))];
        let k = key!("cli.plugin.pack.err_problems");
        return Err(fail(Code::PackageInvalid, text, k, &args));
    }
    let built = store::build_plugin(dir).map_err(|(path, reason)| {
        let args = [("path", path), ("reason", reason.words(text))];
        let k = key!("cli.plugin.pack.err_build");
        fail(Code::PackageInvalid, text, k, &args)
    })?;
    let manifest: Value = built
        .doc
        .files
        .get("plugin.toml.json")
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    let id = manifest.get("id").and_then(Value::as_str);
    let no_id = || {
        fail(
            Code::PackageInvalid,
            text,
            key!("cli.plugin.pack.no_id"),
            &[],
        )
    };
    let id = id.map(str::to_owned).ok_or_else(no_id)?;
    let internal = |e: serde_json::Error| crate::media_clean::internal(text, &e.to_string());
    let mut doc = serde_json::to_value(&built.doc).map_err(internal)?;
    doc["id"] = json!(id);
    let body = serde_json::to_vec(&doc).map_err(internal)?;
    let files = built
        .doc
        .assets
        .iter()
        .filter_map(|(path, sha)| Some((sha.clone(), built.assets.get(path)?.clone())))
        .collect();
    Ok(Built {
        id,
        version: built.doc.version.clone(),
        body,
        files,
    })
}

/// What keeps the plugin in `dir` from installing as a package
/// (`plumblog_render::package_problems`).
fn plugin_problems(text: &Text, dir: &Path) -> Result<Vec<Problem>> {
    let files = crate::theme::files::DirFiles::read(dir).map_err(|e| {
        let args = [
            ("path", dir.display().to_string()),
            ("reason", e.to_string()),
        ];
        let k = key!("cli.theme.pack.err_read");
        fail(Code::PackageFileFailed, text, k, &args)
    })?;
    let name = crate::theme::folder_name(dir);
    let url = format!("/plugin/{name}");
    let plugin = plumblog_render::Plugin::load(&name, &files, &url).map_err(|e| {
        let args = [("problems", crate::problem_text::said(text, &e.problem))];
        let k = key!("cli.plugin.pack.err_problems");
        fail(Code::PackageInvalid, text, k, &args)
    })?;
    let bundled = crate::theme::embed::BUNDLED_PLUGINS;
    Ok(plumblog_render::package_problems(&plugin, &files, bundled))
}

/// The package zip of `b`, signed with `key` when given.
#[must_use]
pub fn zip(b: &Built, key: Option<&SecretKey>) -> Vec<u8> {
    let mut members = vec![(DOCUMENT.to_owned(), b.body.clone())];
    members.extend(
        b.files
            .iter()
            .map(|(sha, bytes)| (sha.clone(), bytes.clone())),
    );
    let mut sums = String::new();
    for (name, bytes) in &members {
        let _ = writeln!(sums, "{}  {name}", sha256_hex(bytes));
    }
    if let Some(k) = key {
        let sig = k.sign(sums.as_bytes(), &super::comment(&b.id, &b.version));
        members.push((PUBLIC_KEY.to_owned(), k.public().to_file().into_bytes()));
        members.push((SIGNATURE.to_owned(), sig.into_bytes()));
    }
    members.push((SUMS.to_owned(), sums.into_bytes()));
    super::zip::write(&members)
}

fn read_key(text: &Text, path: &Path) -> Result<SecretKey> {
    let p = ("path", path.display().to_string());
    let raw = std::fs::read_to_string(path).map_err(|e| {
        fail(
            Code::PackageFileFailed,
            text,
            key!("cli.theme.pack.err_read"),
            &[p.clone(), ("reason", e.to_string())],
        )
    })?;
    SecretKey::parse(raw.trim()).map_err(|_| {
        fail(
            Code::PackageKeyInvalid,
            text,
            key!("cli.theme.pack.err_key"),
            &[p],
        )
    })
}

/// `blog theme pack`: [`pack_as`] a theme.
///
/// # Errors
/// As [`pack_as`].
pub fn pack_to(text: &Text, a: &PackArgs, out: &mut dyn Write) -> Result<PathBuf> {
    pack_as(text, PackageKind::Theme, a, out)
}

/// `blog theme|plugin pack`: check, build, zip (signed with `--key`), write
/// `<author>-<name>-<version>.zip`.
///
/// # Errors
/// As [`build_as`], an unreadable key, or the zip not written.
pub fn pack_as(
    text: &Text,
    kind: PackageKind,
    a: &PackArgs,
    out: &mut dyn Write,
) -> Result<PathBuf> {
    let key = a.key.as_deref().map(|p| read_key(text, p)).transpose()?;
    let built = build_as(text, kind, &a.dir, out)?;
    let bytes = zip(&built, key.as_ref());
    // What a blog would refuse (over 500 files, a document over the install cap) fails here, not
    // at install.
    super::read(&bytes).map_err(|r| {
        let args = [("reason", reason_words(text, r))];
        let k = match kind {
            PackageKind::Theme => key!("cli.theme.pack.err_invalid"),
            PackageKind::Plugin => key!("cli.plugin.pack.err_invalid"),
        };
        fail(Code::PackageInvalid, text, k, &args)
    })?;
    let name = format!("{}-{}.zip", built.id.replace('/', "-"), built.version);
    let path = a.out.join(name);
    std::fs::write(&path, &bytes).map_err(|e| {
        let args = [
            ("path", path.display().to_string()),
            ("reason", e.to_string()),
        ];
        fail(
            Code::PackageFileFailed,
            text,
            key!("cli.theme.pack.err_write"),
            &args,
        )
    })?;
    let mut args = vec![
        ("path", path.display().to_string()),
        ("sha256", sha256_hex(&bytes)),
    ];
    match &key {
        Some(k) => {
            args.push(("key", key_id_hex(&k.public().key_id)));
            let _ = writeln!(out, "{}", text.t(key!("cli.theme.pack.signed"), &args));
        }
        None => {
            let _ = writeln!(out, "{}", text.t(key!("cli.theme.pack.unsigned"), &args));
        }
    }
    Ok(path)
}

/// `blog theme keygen`: a new author key, `package.key` (owner-only) and `minisign.pub` in `dir`.
///
/// # Errors
/// A key file already there, or a file not written.
pub fn keygen_to(text: &Text, a: &KeygenArgs, out: &mut dyn Write) -> Result<()> {
    let (secret, public) = (a.dir.join(SECRET_FILE), a.dir.join(PUBLIC_KEY));
    let shown = |p: &Path| p.display().to_string();
    match (secret.exists(), public.exists()) {
        (false, false) => {}
        // A pair: keep it. One alone: an earlier run stopped halfway; say which file to remove.
        (true, true) => {
            let args = [("path", shown(&secret)), ("public", shown(&public))];
            return Err(fail(
                Code::PackageKeyExists,
                text,
                key!("cli.theme.keygen.err_exists"),
                &args,
            ));
        }
        (s, _) => {
            let (lone, other) = if s {
                (&secret, &public)
            } else {
                (&public, &secret)
            };
            let args = [("path", shown(lone)), ("other", shown(other))];
            return Err(fail(
                Code::PackageKeyExists,
                text,
                key!("cli.theme.keygen.err_half"),
                &args,
            ));
        }
    }
    let k = SecretKey::generate().map_err(|e| crate::media_clean::internal(text, &e))?;
    let open = |p: &Path, private: bool| -> std::io::Result<std::fs::File> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        }
        let _ = private;
        o.open(p)
    };
    let pair = [
        (&secret, k.to_secret() + "\n", true),
        (&public, k.public().to_file(), false),
    ];
    // Only files this run opened (create_new made them) are removed on failure: anything that
    // was already there, a dangling link included, is never touched.
    let mut made: Vec<&Path> = Vec::new();
    let mut failed = None;
    for (p, body, private) in &pair {
        let wrote = open(p, *private).and_then(|mut f| {
            made.push(p);
            f.write_all(body.as_bytes())
        });
        if let Err(e) = wrote {
            failed = Some((*p, e));
            break;
        }
    }
    if let Some((p, e)) = failed {
        for m in made {
            let _ = std::fs::remove_file(m);
        }
        let args = [("path", shown(p)), ("reason", e.to_string())];
        return Err(fail(
            Code::PackageFileFailed,
            text,
            key!("cli.theme.pack.err_write"),
            &args,
        ));
    }
    let args = [
        ("key", key_id_hex(&k.public().key_id)),
        ("secret", secret.display().to_string()),
        ("public", public.display().to_string()),
    ];
    let _ = writeln!(out, "{}", text.t(key!("cli.theme.keygen.done"), &args));
    Ok(())
}

/// The plain words for a refused zip.
#[must_use]
pub fn reason_words(text: &Text, r: Reason) -> String {
    let k = match r {
        Reason::NotZip => key!("cli.package.bad.not_zip"),
        Reason::TooLarge => key!("cli.package.bad.too_large"),
        Reason::TooMany => key!("cli.package.bad.too_many"),
        Reason::Layout => key!("cli.package.bad.layout"),
        Reason::Zip64 => key!("cli.package.bad.zip64"),
        Reason::Flags => key!("cli.package.bad.flags"),
        Reason::Method => key!("cli.package.bad.method"),
        Reason::Crc => key!("cli.package.bad.crc"),
        Reason::Name => key!("cli.package.bad.name"),
        Reason::Duplicate => key!("cli.package.bad.duplicate"),
        Reason::Missing => key!("cli.package.bad.missing"),
        Reason::Sums => key!("cli.package.bad.sums"),
        Reason::Unlisted => key!("cli.package.bad.unlisted"),
        Reason::Hash => key!("cli.package.bad.hash"),
        Reason::Document => key!("cli.package.bad.document"),
        Reason::AssetMissing => key!("cli.package.bad.asset_missing"),
        Reason::AssetExtra => key!("cli.package.bad.asset_extra"),
        Reason::HalfSigned => key!("cli.package.bad.half_signed"),
        Reason::Key => key!("cli.package.bad.key"),
        Reason::Signature => key!("cli.package.bad.signature"),
        Reason::Comment => key!("cli.package.bad.comment"),
    };
    text.t(k, &[])
}

/// The zip at `zip` read with the Worker's rules: its bytes and what it holds. Its size is
/// checked before a byte is read.
///
/// # Errors
/// An unreadable file, or the zip's [`Reason`] in plain words.
pub fn checked_zip(text: &Text, zip: &Path) -> Result<(Vec<u8>, super::Package)> {
    let path = ("path", zip.display().to_string());
    // The cap first: the file is never read past what a blog would take.
    let len = std::fs::metadata(zip).map(|m| m.len());
    if len.is_ok_and(|n| n > super::MAX_ZIP as u64) {
        let args = [
            path.clone(),
            ("reason", reason_words(text, Reason::TooLarge)),
        ];
        return Err(fail(
            Code::PackageInvalid,
            text,
            key!("cli.theme.verify.err_invalid"),
            &args,
        ));
    }
    let bytes = std::fs::read(zip).map_err(|e| {
        fail(
            Code::PackageFileFailed,
            text,
            key!("cli.theme.pack.err_read"),
            &[path.clone(), ("reason", e.to_string())],
        )
    })?;
    let p = super::read(&bytes).map_err(|r| {
        fail(
            Code::PackageInvalid,
            text,
            key!("cli.theme.verify.err_invalid"),
            &[path.clone(), ("reason", reason_words(text, r))],
        )
    })?;
    Ok((bytes, p))
}

/// `blog theme verify`: reads a zip with the Worker's rules and says what it holds.
///
/// # Errors
/// As [`checked_zip`].
pub fn verify_to(text: &Text, a: &VerifyArgs, out: &mut dyn Write) -> Result<()> {
    let (_, p) = checked_zip(text, &a.zip)?;
    let kind = match p.kind {
        PackageKind::Theme => text.t(key!("cli.package.kind.theme"), &[]),
        PackageKind::Plugin => text.t(key!("cli.package.kind.plugin"), &[]),
    };
    let mut args = vec![
        ("kind", kind),
        ("id", p.id),
        ("version", p.version),
        ("count", p.files.len().to_string()),
    ];
    let k = match p.signer {
        Some(s) => {
            args.push(("key", s.key_id));
            key!("cli.theme.verify.signed")
        }
        None => key!("cli.theme.verify.unsigned"),
    };
    let _ = writeln!(out, "{}", text.t(k, &args));
    Ok(())
}

/// `blog theme pack`'s help texts.
#[must_use]
pub fn help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.theme.pack.about")))
        .mut_arg("dir", |a| a.help(t(key!("cli.theme.pack.dir_help"))))
        .mut_arg("key", |a| a.help(t(key!("cli.theme.pack.key_help"))))
        .mut_arg("out", |a| a.help(t(key!("cli.theme.pack.out_help"))))
}

/// `blog plugin pack | keygen | verify`, next to `blog plugin check`.
#[derive(clap::Subcommand, Clone, Debug)]
pub enum PluginPackage {
    Pack(PackArgs),
    Keygen(KeygenArgs),
    Verify(VerifyArgs),
}

impl PluginPackage {
    /// Runs the command, printing progress to stdout.
    ///
    /// # Errors
    /// The failure's code and plain message.
    pub fn run(&self, text: &Text) -> std::result::Result<String, (Code, String)> {
        use crate::theme::install::finish;
        match self {
            Self::Pack(a) => finish(|out| pack_as(text, PackageKind::Plugin, a, out).map(drop)),
            Self::Keygen(a) => finish(|out| keygen_to(text, a, out)),
            Self::Verify(a) => finish(|out| verify_to(text, a, out)),
        }
    }
}

/// The help texts of the plugin commands above.
#[must_use]
pub fn plugin_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.mut_subcommand("pack", |c| {
        c.about(t(key!("cli.plugin.pack.about")))
            .mut_arg("dir", |a| a.help(t(key!("cli.plugin.pack.dir_help"))))
            .mut_arg("key", |a| a.help(t(key!("cli.plugin.pack.key_help"))))
            .mut_arg("out", |a| a.help(t(key!("cli.plugin.pack.out_help"))))
    })
    .mut_subcommand("keygen", |c| {
        c.about(t(key!("cli.plugin.keygen.about")))
            .mut_arg("dir", |a| a.help(t(key!("cli.plugin.keygen.dir_help"))))
    })
    .mut_subcommand("verify", |c| {
        c.about(t(key!("cli.plugin.verify.about")))
            .mut_arg("zip", |a| a.help(t(key!("cli.plugin.verify.zip_help"))))
    })
}

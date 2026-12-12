//! `pull DOC [--version N] [--out DIR] [--assets] [--force]`: writes exactly `<name of N>.md`
//! (byte-identical to the pushed Version) and `<name of N>.annotary` (the server's full
//! projection with `base_version: N`). Refuses (exit 5) to overwrite a local `.md` whose content
//! differs from what its Sidecar recorded — or that has no Sidecar and differs from what would be
//! written — unless `--force`. `--assets` also writes every Asset of Version N (recursive `.md`
//! Assets and theirs included) to its `ref` relative to the `.md`, creating directories: a file
//! with the same hash is left alone, a differing file refuses the whole pull (exit 5) unless
//! `--force`, missing Assets are skipped with a note. stdout: `name.md name.annotary vN`; the
//! summary (`pull: N threads, M assets (K missing: …); W written, U unchanged`) goes to stderr.
//!
//! Questions (decision D2): pulling the head writes its Answers into the empty `Decided` cells of
//! the decisions table (`annotary_renderer::questions::fill_decided`, only those cells change)
//! with a note on stderr; the file then differs from the Sidecar's base, a local edit for `push`
//! (which records them), but not for the next `pull`, which would write the same bytes.
//! `--as-pushed` writes the exact bytes; an older Version is always exact.
//!
//! ADR 0003: a site pulls as the folder `<name>/` with every file and `<name>.annotary` beside it
//! (`site::pull`; `--assets` is implied), its Answers written into `annotary.questions.json`.

use std::path::{Path, PathBuf};

use clap::Args;
use serde_json::{Map, json};

use annotary_sidecar::identity::sha256_hex;

use crate::exit::{CliError, CliResult};
use crate::output::{FieldSpec, JsonMode, relative_age};

use super::Ctx;
use super::docref::{DeletedMode, read_binding, resolve, sidecar_path};
use super::push::write_sidecar;

#[derive(Args, Debug)]
pub struct PullArgs {
    /// Document id, unique Name, or path to a pulled .md
    pub doc: String,
    /// Pull Version N (writes N's Name; Threads as they were on N)
    #[arg(long, value_name = "N")]
    pub version: Option<u32>,
    /// Directory to write into (default: .)
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,
    /// Also write the Assets to their relative paths (off by default)
    #[arg(long)]
    pub assets: bool,
    /// With --assets: the folder Asset paths may reach, for `../` paths (default: the --out folder)
    #[arg(long, value_name = "DIR", requires = "assets")]
    pub assets_root: Option<PathBuf>,
    /// Overwrite local edits / differing asset files
    #[arg(long)]
    pub force: bool,
    /// Write the head's Markdown exactly as pushed (no answers filled into the Decided cells)
    #[arg(long)]
    pub as_pushed: bool,
}

pub const FIELDS: FieldSpec = FieldSpec {
    all: &["md", "sidecar", "version", "name", "id", "vault", "threads", "assets", "written", "answers"],
    default: &["md", "sidecar", "version"],
};

/// One Asset file to write (or leave alone).
struct Planned {
    reference: String,
    hash: String,
    path: PathBuf,
    /// A file with the same content is already there.
    unchanged: bool,
}

/// Where `out/reference` lands, when that stays inside `root` (both exist): the path with `..`
/// resolved, inside `root` once every folder on the way that exists is resolved through its
/// symlinks, and not a symlink itself. Another Member wrote the manifest, so nothing else is
/// written.
fn inside(root: &Path, out: &Path, reference: &str) -> Option<PathBuf> {
    use std::path::Component;
    let root = root.canonicalize().ok()?;
    let mut path = out.canonicalize().ok()?;
    for c in Path::new(reference).components() {
        match c {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if !path.starts_with(&root) || std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return None;
    }
    // The deepest folder on the way that exists decides; the rest is created inside it.
    let mut dir = path.parent();
    while let Some(d) = dir {
        if let Ok(real) = d.canonicalize() {
            return real.starts_with(&root).then_some(path);
        }
        dir = d.parent();
    }
    None
}

pub fn run(ctx: &Ctx, a: PullArgs) -> CliResult<()> {
    if ctx.out.json.as_ref() == Some(&JsonMode::ListFields) {
        return ctx.out.json_records(&FIELDS, Vec::new(), true);
    }
    let api = ctx.api()?;
    let doc = resolve(ctx, &api, &a.doc, None, DeletedMode::Any)?;
    let id = doc["id"].as_str().unwrap_or("").to_string();
    let head = doc["version"].as_u64().unwrap_or(0) as u32;
    let n = a.version.unwrap_or(head);
    let version = api.get(&format!("/api/v1/docs/{id}/versions/{n}"))?;
    // ADR 0003: a site is a folder of files (`site.rs`).
    if version["entry_path"].is_string() {
        return super::site::pull(ctx, &api, &doc, &version, &a);
    }
    let name = version["name"].as_str().unwrap_or("").to_string();
    let md_hash = version["md_hash"].as_str().unwrap_or("").to_string();

    let bytes = api.get_bytes(&format!("/api/v1/blobs/{md_hash}"))?;
    if sha256_hex(&bytes) != md_hash {
        return Err(CliError::internal(format!("blob {md_hash} did not verify")));
    }
    let sc_text = api.get_bytes(&format!("/api/v1/docs/{id}/sidecar?version={n}"))?;
    // Questions (decision D2): the head comes with its Answers written into the empty Decided
    // cells (the server never writes Markdown); `--as-pushed` and an older Version are exact.
    let mut filled = 0usize;
    let bytes = match std::str::from_utf8(&bytes) {
        Ok(text) if n == head && !a.as_pushed => {
            let fills =
                super::questions::fetch(&api, &id, None)?.map(|qs| super::questions::fills(&qs)).unwrap_or_default();
            let (out, count) = annotary_renderer::questions::fill_decided(text, &fills);
            filled = count;
            out.into_bytes()
        }
        _ => bytes,
    };

    let out_dir = a.out.clone().unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| CliError::usage(format!("cannot create {}: {e}", out_dir.display())))?;
    let md_path = out_dir.join(format!("{name}.md"));
    let sc_path = sidecar_path(&md_path);
    let md_file = format!("{name}.md");
    let sc_file = annotary_sidecar::file_name(&name);

    // Never clobber local edits.
    if !a.force
        && let Ok(local) = std::fs::read(&md_path)
    {
        match read_binding(&sc_path) {
            Ok(Some(b)) => {
                if b.id != id {
                    return Err(CliError::refused(format!("{md_file} here is bound to {} — not {id}", b.id))
                        .hint("`pull --force` overwrites it, or use --out DIR"));
                }
                let local_hash = sha256_hex(&local);
                match b.matches_base(&local_hash) {
                    Some(true) => {}
                    // The file a pull filled with Answers, as it would be filled again, is no
                    // local edit (any other file differing from the base still is).
                    Some(false) if filled > 0 && local == bytes => {}
                    Some(false) => {
                        let pulled = std::fs::metadata(&sc_path)
                            .and_then(|m| m.modified())
                            .ok()
                            .map(|t| {
                                let ts = jiff::Timestamp::try_from(t).unwrap_or_default();
                                format!(
                                    " (pulled {} ago)",
                                    relative_age(&annotary_store::time::format(ts), jiff::Timestamp::now())
                                )
                            })
                            .unwrap_or_default();
                        return Err(CliError::refused(format!(
                            "{md_file} has local edits since v{}{pulled}",
                            b.base_version
                        ))
                        .hint("commit them with `push`, or `pull --force` to overwrite"));
                    }
                    None => {
                        return Err(CliError::refused(format!(
                            "cannot tell whether {md_file} has local edits ({sc_file} lists no v{})",
                            b.base_version
                        ))
                        .hint("`pull --force` overwrites it"));
                    }
                }
            }
            Ok(None) => {
                if local != bytes {
                    return Err(CliError::refused(format!(
                        "{md_file} exists here without a Sidecar and differs from v{n}"
                    ))
                    .hint("`pull --force` overwrites it, or use --out DIR"));
                }
            }
            Err(e) => {
                return Err(CliError::refused(format!("cannot tell whether {md_file} has local edits: {}", e.message))
                    .hint("`pull --force` overwrites it"));
            }
        }
    }

    let sc = annotary_sidecar::parse(std::str::from_utf8(&sc_text).unwrap_or("")).ok();
    let threads = sc.as_ref().map(|s| s.threads.len()).unwrap_or(0);
    let assets = sc.as_ref().map(|s| s.assets.len()).unwrap_or(0);
    let missing: Vec<String> = sc
        .as_ref()
        .map(|s| s.assets.iter().filter(|a| a.missing).map(|a| a.reference.clone()).collect())
        .unwrap_or_default();

    // `--assets`: plan every Asset file before writing anything, so a refusal writes nothing.
    let mut planned: Vec<Planned> = Vec::new();
    let mut outside = 0usize;
    let assets_root = a.assets_root.as_deref().unwrap_or(&out_dir);
    let root_flag = if a.assets_root.is_some() { "--assets-root" } else { "--out" };
    if a.assets {
        if !assets_root.is_dir() {
            return Err(CliError::usage(format!("--assets-root {} is not a folder", assets_root.display())));
        }
        let mut differing: Vec<String> = Vec::new();
        for entry in sc.as_ref().map(|s| s.assets.as_slice()).unwrap_or(&[]) {
            let Some(hash) = entry.hash.as_deref().filter(|_| !entry.missing) else { continue };
            if annotary_store::manifest::check_ref(&entry.reference).is_err() {
                ctx.out.note(&format!("note: asset {} has an unusable path — not written", entry.reference));
                continue;
            }
            let Some(path) = inside(assets_root, &out_dir, &entry.reference) else {
                ctx.out.note(&format!("note: asset {} is outside {} — not written", entry.reference, root_flag));
                outside += 1;
                continue;
            };
            let unchanged = match std::fs::read(&path) {
                Ok(local) => {
                    if sha256_hex(&local) == hash {
                        true
                    } else {
                        differing.push(entry.reference.clone());
                        false
                    }
                }
                Err(_) => false,
            };
            planned.push(Planned { reference: entry.reference.clone(), hash: hash.to_string(), path, unchanged });
        }
        if !differing.is_empty() && !a.force {
            let count = differing.len();
            return Err(CliError::refused(format!(
                "{count} asset file{} here differ{} from v{n} ({})",
                plural(count),
                if count == 1 { "s" } else { "" },
                differing.join(", "),
            ))
            .hint("`pull --assets --force` overwrites them, or use --out DIR"));
        }
    }

    std::fs::write(&md_path, &bytes)
        .map_err(|e| CliError::usage(format!("cannot write {}: {e}", md_path.display())))?;
    write_sidecar(&sc_path, &sc_text)?;

    let mut written = 0usize;
    let mut unchanged = 0usize;
    for p in &planned {
        if p.unchanged {
            unchanged += 1;
            continue;
        }
        let data = api.get_bytes(&format!("/api/v1/blobs/{}", p.hash))?;
        if sha256_hex(&data) != p.hash {
            return Err(CliError::internal(format!("blob {} ({}) did not verify", p.hash, p.reference)));
        }
        if let Some(dir) = p.path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CliError::usage(format!("cannot create {}: {e}", dir.display())))?;
        }
        std::fs::write(&p.path, &data)
            .map_err(|e| CliError::usage(format!("cannot write {}: {e}", p.path.display())))?;
        written += 1;
    }

    // Summary (stderr).
    let mut summary = format!("pull: {threads} thread{}, {assets} asset{}", plural(threads), plural(assets));
    if !missing.is_empty() {
        summary.push_str(&format!(" ({} missing: {})", missing.len(), missing.join(", ")));
    }
    if a.assets {
        if !planned.is_empty() {
            summary.push_str(&format!("; {written} written, {unchanged} unchanged"));
        }
        if outside > 0 {
            summary.push_str(&format!("; {outside} outside {root_flag}, not written"));
        }
    } else if assets > 0 {
        summary.push_str("; assets not written (--assets)");
    }
    ctx.out.note(&summary);
    if filled > 0 {
        ctx.out.note(&format!(
            "{filled} answer{} written into the decisions table; push to record {}",
            plural(filled),
            if filled == 1 { "it" } else { "them" }
        ));
    }
    if n != head {
        ctx.out.note(&format!("(name on v{n} was \"{name}\"; Threads as they were on v{n}; head is v{head})"));
    }

    if ctx.out.is_json() {
        let mut rec = Map::new();
        rec.insert("md".into(), json!(md_file));
        rec.insert("sidecar".into(), json!(sc_file));
        rec.insert("version".into(), json!(n));
        rec.insert("name".into(), json!(name));
        rec.insert("id".into(), json!(id));
        rec.insert("vault".into(), doc["vault"].clone());
        rec.insert("threads".into(), json!(threads));
        rec.insert("assets".into(), json!(assets));
        rec.insert("written".into(), json!(written));
        rec.insert("answers".into(), json!(filled));
        return ctx.out.json_records(&FIELDS, vec![rec], true);
    }
    if ctx.out.tty {
        ctx.out.line(&format!("{md_file}  {sc_file}  v{n}"));
    } else {
        ctx.out.line(&format!("{md_file}\t{sc_file}\tv{n}"));
    }
    Ok(())
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

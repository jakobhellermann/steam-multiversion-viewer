// TODO(ai-review): review for style and correctness
//! .NET assemblies via `ilspycmd`: type listing, per-type decompile, and a background `-p` pass
//! that fills the per-type cache. A `-t` call costs ~0.25 s of assembly load, `-p` ~13 s for
//! every type, so `-p` pays off after ~10 types.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};

use camino::{Utf8Path, Utf8PathBuf};

use crate::cache::tool_command;
use crate::{TempInput, TransformError, tempfile_for};

pub mod diff;
pub mod links;
pub mod native;
pub mod refs;
pub mod tree;

#[cfg(test)]
mod test;

const ILSPYCMD: &str = "ilspycmd";

static BUNDLED_ILSPYCMD: OnceLock<PathBuf> = OnceLock::new();

/// Runs ilspycmd from `path` instead of looking it up on PATH.
pub fn use_bundled_ilspycmd(path: PathBuf) {
    BUNDLED_ILSPYCMD
        .set(path)
        .expect("bundled ilspycmd path is set once at startup");
}

fn ilspycmd_command() -> tokio::process::Command {
    match BUNDLED_ILSPYCMD.get() {
        Some(path) => tool_command(path),
        None => tool_command(ILSPYCMD),
    }
}

fn ilspycmd_spawn_error(e: std::io::Error) -> TransformError {
    match BUNDLED_ILSPYCMD.get() {
        Some(path) => TransformError::Io(std::io::Error::new(
            e.kind(),
            format!("running {}: {e}", path.display()),
        )),
        None if e.kind() == std::io::ErrorKind::NotFound => {
            TransformError::ToolNotFound { cmd: ILSPYCMD }
        }
        None => TransformError::Io(e),
    }
}

fn sha_short(sha: &[u8; 20]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(12);
    for b in &sha[..6] {
        write!(&mut hex, "{b:02x}").expect("write to String");
    }
    hex
}

/// DLL sha and whether refs are resolved; the two variants write separate caches.
type WarmupKey = ([u8; 20], bool);
type WarmupsSet = HashSet<WarmupKey>;
static WARMUPS_IN_FLIGHT: Mutex<Option<WarmupsSet>> = Mutex::new(None);

fn warmups_lock() -> std::sync::MutexGuard<'static, Option<WarmupsSet>> {
    WARMUPS_IN_FLIGHT.lock().expect("warmups poisoned")
}

/// Serialises concurrent `-t` decompiles of one type so only the first spawns ilspy.
const DECOMPILE_STRIPES: usize = 64;
static DECOMPILE_LOCKS: [tokio::sync::Mutex<()>; DECOMPILE_STRIPES] =
    [const { tokio::sync::Mutex::const_new(()) }; DECOMPILE_STRIPES];

fn decompile_stripe(sha: &[u8; 20], artifact: &str) -> &'static tokio::sync::Mutex<()> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sha.hash(&mut h);
    artifact.hash(&mut h);
    &DECOMPILE_LOCKS[(h.finish() as usize) % DECOMPILE_STRIPES]
}

/// A type listed by `ilspycmd -l`.
#[derive(Debug, Clone)]
pub struct EntityEntry {
    pub kind: EntityKind,
    /// Fully qualified, nested types as `Outer.Inner`.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Class,
    Interface,
    Struct,
    Delegate,
    Enum,
}

impl EntityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Struct => "struct",
            Self::Delegate => "delegate",
            Self::Enum => "enum",
        }
    }

    fn from_ilspy(label: &str) -> Option<Self> {
        match label {
            "Class" => Some(Self::Class),
            "Interface" => Some(Self::Interface),
            "Struct" => Some(Self::Struct),
            "Delegate" => Some(Self::Delegate),
            "Enum" => Some(Self::Enum),
            _ => None,
        }
    }
}

/// Every type in the assembly, cached per DLL sha.
pub async fn list_entities(
    store_root: &Utf8Path,
    dll_sha: &[u8; 20],
    dll_bytes: &[u8],
) -> Result<Vec<EntityEntry>, TransformError> {
    if !is_managed_pe(dll_bytes) {
        return Err(TransformError::Unsupported(
            "not a managed .NET assembly (no CLR header)".to_string(),
        ));
    }
    let raw = if let Some(cached) = crate::read_cached_artifact(store_root, dll_sha, "list")? {
        cached
    } else {
        tracing::info!(sha = %sha_short(dll_sha), "dll transform: list entities (ilspy -l)");
        let raw = run_ilspy(dll_bytes, &["-l", "c i s d e"]).await?;
        crate::write_cached_artifact(store_root, dll_sha, "list", &raw)?;
        raw
    };
    Ok(parse_entity_list(&raw))
}

/// Parses `Class Foo.Bar` lines. Drops compiler-generated types, which ilspy can't decompile.
fn parse_entity_list(raw: &str) -> Vec<EntityEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((kind, name)) = line.split_once(' ') else {
            continue;
        };
        let Some(kind) = EntityKind::from_ilspy(kind) else {
            continue;
        };
        if is_compiler_generated(name) {
            continue;
        }
        out.push(EntityEntry {
            kind,
            name: name.replace('+', "."),
        });
    }
    out
}

/// `<` and `>` only occur in names the C# compiler emits (`<Module>`, `<>c__DisplayClass0_0`).
fn is_compiler_generated(type_name: &str) -> bool {
    type_name.contains('<') || type_name.contains('>')
}

/// C# source of `type_name` as named by [`list_entities`]. A nested type yields its outermost
/// type's source, which is what both ilspy and the `-p` pass produce for it.
pub async fn decompile_type(
    store_root: &Utf8Path,
    dll_sha: &[u8; 20],
    dll_bytes: &[u8],
    refs: Option<&Utf8Path>,
    type_name: &str,
) -> Result<String, TransformError> {
    let resolved = resolve_outer(store_root, dll_sha, dll_bytes, type_name).await?;
    let artifact = type_artifact_name(&resolved, refs.is_some());
    if let Some(cached) = crate::read_cached_artifact(store_root, dll_sha, &artifact)? {
        return Ok(cached);
    }
    // A racing caller or the warmer may have filled the cache while we waited.
    let _permit = decompile_stripe(dll_sha, &artifact).lock().await;
    if let Some(cached) = crate::read_cached_artifact(store_root, dll_sha, &artifact)? {
        return Ok(cached);
    }
    if resolved == type_name {
        tracing::info!(sha = %sha_short(dll_sha), %type_name, "dll transform: decompile single type (ilspy -t)");
    } else {
        tracing::info!(sha = %sha_short(dll_sha), %type_name, resolved = %resolved, "dll transform: decompile single type (ilspy -t)");
    }
    let mut args: Vec<&str> = Vec::with_capacity(4);
    if let Some(dir) = refs {
        args.push("-r");
        args.push(dir.as_str());
    }
    args.push("-t");
    args.push(&resolved);
    let text = run_ilspy(dll_bytes, &args).await?;
    crate::write_cached_artifact(store_root, dll_sha, &artifact, &text)?;
    Ok(text)
}

/// The outermost type containing `type_name`, or `type_name` itself.
async fn resolve_outer(
    store_root: &Utf8Path,
    dll_sha: &[u8; 20],
    dll_bytes: &[u8],
    type_name: &str,
) -> Result<String, TransformError> {
    if !type_name.contains('.') {
        return Ok(type_name.to_string());
    }
    let entities = list_entities(store_root, dll_sha, dll_bytes).await?;
    let names: std::collections::HashSet<&str> = entities.iter().map(|e| e.name.as_str()).collect();
    Ok(outer_of(type_name, |s| names.contains(s)))
}

/// The shortest dot-prefix of `type_name` that is an entity: `Ns.Outer.Inner` → `Ns.Outer`.
fn outer_of(type_name: &str, is_entity: impl Fn(&str) -> bool) -> String {
    for (idx, _) in type_name.match_indices('.') {
        let prefix = &type_name[..idx];
        if is_entity(prefix) {
            return prefix.to_string();
        }
    }
    type_name.to_string()
}

/// Filesystem-safe cache name of a type's source; decompiles with resolved refs live under `rtypes/`.
fn type_artifact_name(type_name: &str, refs: bool) -> String {
    let mut out = String::with_capacity(type_name.len() + 7);
    out.push_str(if refs { "rtypes/" } else { "types/" });
    for c in type_name.chars() {
        let ok = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '`');
        out.push(if ok { c } else { '_' });
    }
    out
}

/// Whether `bytes` is a .NET assembly; ilspy crashes on native PEs instead of failing.
pub fn is_managed_pe(bytes: &[u8]) -> bool {
    dll_diff::dotnetdll::dll::DLL::parse(bytes).is_ok()
}

async fn run_ilspy(bytes: &[u8], args: &[&str]) -> Result<String, TransformError> {
    let tmp = tempfile_for(bytes)?;
    spawn_ilspy(&tmp, args).await
}

/// Spawns an `ilspycmd -p` pass filling [`decompile_type`]'s cache, unless one runs for this DLL.
/// Failures are only logged.
pub fn warm_full_decompile(
    store_root: &Utf8Path,
    dll_sha: [u8; 20],
    dll_bytes: Vec<u8>,
    refs: Option<Utf8PathBuf>,
) {
    if !is_managed_pe(&dll_bytes) {
        return;
    }
    let key = (dll_sha, refs.is_some());
    {
        let mut guard = warmups_lock();
        let set = guard.get_or_insert_with(HashSet::new);
        if !set.insert(key) {
            tracing::info!(sha = %sha_short(&dll_sha), "dll warmer: already in flight, skipping");
            return;
        }
    }
    let store_root = store_root.to_path_buf();
    tracing::info!(sha = %sha_short(&dll_sha), "dll warmer: start full decompile (ilspy -p)");
    tokio::spawn(async move {
        let result = run_warmer(&store_root, &dll_sha, &dll_bytes, refs.as_deref()).await;
        warmups_lock().as_mut().map(|s| s.remove(&key));
        match result {
            Ok(n) => {
                tracing::info!(sha = %sha_short(&dll_sha), types_cached = n, "dll warmer done")
            }
            Err(e) => tracing::warn!(sha = %sha_short(&dll_sha), %e, "dll warmer failed"),
        }
    });
}

/// [`warm_full_decompile`] in the caller's task; returns the number of types cached.
#[allow(dead_code)]
pub async fn run_full_decompile(
    store_root: &Utf8Path,
    dll_sha: &[u8; 20],
    dll_bytes: &[u8],
    refs: Option<&Utf8Path>,
) -> Result<usize, TransformError> {
    run_warmer(store_root, dll_sha, dll_bytes, refs).await
}

async fn run_warmer(
    store_root: &Utf8Path,
    dll_sha: &[u8; 20],
    dll_bytes: &[u8],
    refs: Option<&Utf8Path>,
) -> Result<usize, TransformError> {
    let tmp_dll = tempfile_for(dll_bytes)?;
    let outdir = warmer_outdir()?;
    let mut cmd = ilspycmd_command();
    cmd.arg("-p").arg("--nested-directories");
    if let Some(dir) = refs {
        cmd.arg("-r").arg(dir.as_std_path());
    }
    let status = cmd
        .arg("-o")
        .arg(outdir.path())
        .arg(tmp_dll.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status()
        .await
        .map_err(ilspycmd_spawn_error)?;
    if !status.success() {
        return Err(TransformError::ToolFailed {
            cmd: ILSPYCMD,
            stderr: "ilspycmd -p exited non-zero".to_string(),
        });
    }
    // Each `<namespace dirs>/<Type>.cs` is the source of `<namespace>.<Type>`.
    let mut count = 0usize;
    let mut stack: Vec<(std::path::PathBuf, String)> =
        vec![(outdir.path().to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                let name = match entry.file_name().to_str() {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                let sub_prefix = if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}.{name}")
                };
                stack.push((path, sub_prefix));
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(|s| s.to_string()) else {
                continue;
            };
            let Some(type_name) = name.strip_suffix(".cs") else {
                continue;
            };
            if is_compiler_generated(type_name) {
                continue;
            }
            let fqn = if prefix.is_empty() {
                type_name.to_string()
            } else {
                format!("{prefix}.{type_name}")
            };
            let artifact = type_artifact_name(&fqn, refs.is_some());
            if crate::read_cached_artifact(store_root, dll_sha, &artifact)
                .ok()
                .flatten()
                .is_some()
            {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(s) => s,
                Err(_) => continue,
            };
            if crate::write_cached_artifact(store_root, dll_sha, &artifact, &text).is_ok() {
                count += 1;
            }
        }
    }
    Ok(count)
}

/// Output directory of one warmer run, removed on drop.
struct WarmerOutdir(std::path::PathBuf);

impl WarmerOutdir {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for WarmerOutdir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn warmer_outdir() -> Result<WarmerOutdir, std::io::Error> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let path = std::env::temp_dir().join(format!("smv-dll-warm-{pid}-{seq}"));
    std::fs::create_dir_all(&path)?;
    Ok(WarmerOutdir(path))
}

async fn spawn_ilspy(tmp: &TempInput, args: &[&str]) -> Result<String, TransformError> {
    let child = ilspycmd_command()
        .args(args)
        .arg(tmp.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ilspycmd_spawn_error)?;
    let output = child.wait_with_output().await?;
    if !output.status.success() {
        return Err(TransformError::ToolFailed {
            cmd: ILSPYCMD,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_managed_pe_true_for_real_assembly() {
        let bytes = include_bytes!("../../../dll-diff/tests/fixtures/add_type/from.dll");
        assert!(is_managed_pe(bytes));
    }

    #[test]
    fn is_managed_pe_false_for_garbage() {
        assert!(!is_managed_pe(b""));
        assert!(!is_managed_pe(b"not a PE file at all"));
    }

    #[test]
    fn parses_simple_lines() {
        let raw = "Class UnityEngine.Vector3\nInterface IFoo\nEnum MyEnum\n";
        let out = parse_entity_list(raw);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].name, "UnityEngine.Vector3");
        assert_eq!(out[0].kind, EntityKind::Class);
        assert_eq!(out[2].kind, EntityKind::Enum);
    }

    #[test]
    fn names_nested_types_with_dots() {
        let raw = "Class HealthManager\nEnum HealthManager+IgnoreFlags\n";
        let names: Vec<String> = parse_entity_list(raw).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["HealthManager", "HealthManager.IgnoreFlags"]);
    }

    #[test]
    fn drops_compiler_generated() {
        let raw = "Class Foo\nClass <Module>\nClass <>f__AnonymousType0\nClass <PrivateImplementationDetails>{F1ED8DE2}\nStruct Bar\n";
        let out = parse_entity_list(raw);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].name, "Foo");
        assert_eq!(out[1].name, "Bar");
    }

    #[test]
    fn skips_unknown_kinds() {
        let raw = "Class Foo\nWhatever Bar\nStruct Baz\n";
        let out = parse_entity_list(raw);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].kind, EntityKind::Struct);
    }

    #[test]
    fn artifact_name_sanitises() {
        assert_eq!(type_artifact_name("Foo.Bar", false), "types/Foo.Bar");
        assert_eq!(
            type_artifact_name("<>f__AnonymousType0", false),
            "types/__f__AnonymousType0",
        );
        assert_eq!(
            type_artifact_name("Ns.Inner+Nested", true),
            "rtypes/Ns.Inner+Nested"
        );
    }

    #[test]
    fn outer_of_strips_nested_suffix() {
        let known: std::collections::HashSet<&str> =
            ["Foo", "Foo.Bar", "Ns.Outer"].into_iter().collect();
        // Pure namespace (no entity-prefix matches) — left alone.
        assert_eq!(outer_of("Ns.NoSuch", |s| known.contains(s)), "Ns.NoSuch");
        // Outer.Inner → Outer.
        assert_eq!(outer_of("Foo.Bar", |s| known.contains(s)), "Foo");
        // Longer chain — first matching prefix wins.
        assert_eq!(outer_of("Foo.Bar.Baz", |s| known.contains(s)), "Foo");
        // Namespaced outer.
        assert_eq!(
            outer_of("Ns.Outer.Inner", |s| known.contains(s)),
            "Ns.Outer"
        );
        // No dots — pass-through.
        assert_eq!(outer_of("Foo", |s| known.contains(s)), "Foo");
    }
}

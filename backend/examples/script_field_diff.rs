// TODO(ai-review): review for style and correctness
//! Serialized script fields only one Assembly-CSharp version has, with the constructor default
//! `diff::one_sided` compares them against. `unknown` rows are the initializers the diff can't
//! evaluate and therefore keeps.
//!
//! `cargo run --release --example script_field_diff`; env overrides: APP_ID, DEPOT_ID,
//! BASE_MANIFEST, TARGET_MANIFEST, BRANCH, ASSEMBLY.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use dll_diff::dotnetdll::prelude::{ReadOptions, Resolution};
use rabex_env::Environment;
use rabex_env::rabex::tpk::TpkTypeTreeBlob;
use rabex_env::rabex::typetree::TypeTreeNode;
use rabex_env::rabex::typetree::typetree_cache::sync::TypeTreeCache;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity_typetree_gen::{FieldDefault, FieldDefaults};
use rabex_env_steam_depot_vfs::SteamDepotGameFiles;
use steam_depot_vfs::DepotStore;
use steam_multiversion_viewer::config::Config;
use steam_multiversion_viewer::steam::SteamClient;
use steam_multiversion_viewer::steam::auth::{resume, saved_session};

const APP_ID: u32 = 1030300;
const DEPOT_ID: u32 = 1030303;
const BASE_MANIFEST: u64 = 7780372375671997910;
const TARGET_MANIFEST: u64 = 2072692337956276794;
const BRANCH: &str = "public";
const ASSEMBLY: &str = "Assembly-CSharp.dll";

/// `$name` env var, parsed, or `default` if unset.
fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    let app_id: u32 = env_or("APP_ID", APP_ID);
    let depot_id: u32 = env_or("DEPOT_ID", DEPOT_ID);
    let base_manifest: u64 = env_or("BASE_MANIFEST", BASE_MANIFEST);
    let target_manifest: u64 = env_or("TARGET_MANIFEST", TARGET_MANIFEST);
    let branch = std::env::var("BRANCH").unwrap_or_else(|_| BRANCH.to_string());
    let assembly = std::env::var("ASSEMBLY").unwrap_or_else(|_| ASSEMBLY.to_string());

    let session = saved_session().expect("no saved session: start the app and log in once");
    let (account, connection) = resume(session).await?;
    let auth = Arc::new(SteamClient::new(account, connection));

    let config = Config::load_or_default()?;
    let store = DepotStore::new(config.store_root.as_std_path().to_path_buf());
    let mut envs = Vec::new();
    for manifest in [base_manifest, target_manifest] {
        let manifest = store
            .open_depot_manifest(auth.clone(), app_id, depot_id, manifest, &branch)
            .await?;
        let game_files = SteamDepotGameFiles::new(Arc::new(manifest))?;
        envs.push(Environment::new(
            game_files,
            TypeTreeCache::new(TpkTypeTreeBlob::embedded()),
        ));
    }

    tokio::task::spawn_blocking(move || report(&envs[0], &envs[1], &assembly)).await?
}

fn report<R: EnvResolver>(
    base: &Environment<R>,
    target: &Environment<R>,
    assembly: &str,
) -> Result<()> {
    let base_types = type_names(base, assembly)?;
    let target_types = type_names(target, assembly)?;

    let mut rows = Vec::new();
    for full_name in base_types.intersection(&target_types) {
        let (Some(base_fields), Some(target_fields)) = (
            script_fields(base, assembly, full_name)?,
            script_fields(target, assembly, full_name)?,
        ) else {
            continue;
        };

        for (side, fields, other) in [
            ("base", &base_fields, &target_fields),
            ("target", &target_fields, &base_fields),
        ] {
            let only: Vec<&String> = fields.paths.difference(&other.paths).collect();
            let outermost = only
                .iter()
                .filter(|path| !only.iter().any(|q| path.starts_with(&format!("{q}."))));
            for path in outermost {
                let default = lookup(fields.defaults, path);
                rows.push((
                    kind(default),
                    side,
                    full_name.clone(),
                    path.to_string(),
                    default,
                ));
            }
        }
    }
    let rank = |kind: &str| KINDS.iter().position(|k| *k == kind);
    rows.sort_by(|a, b| (rank(a.0), &a.2, &a.3).cmp(&(rank(b.0), &b.2, &b.3)));

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (kind, side, full_name, path, default) in &rows {
        *counts.entry(kind).or_default() += 1;
        match default {
            Some(default) => println!("{kind:<8} {side:<6} {full_name}.{path} = {default:?}"),
            None => println!("{kind:<8} {side:<6} {full_name}.{path}"),
        }
    }
    println!("\n{counts:?}");
    Ok(())
}

/// Report order: `unknown` rows are the ones the diff keeps.
const KINDS: [&str; 4] = ["unknown", "const", "nested", "zero"];

fn kind(default: Option<&FieldDefault>) -> &'static str {
    match default {
        Some(FieldDefault::Unknown) => "unknown",
        Some(FieldDefault::Fields(fields)) if contains_unknown(fields) => "unknown",
        Some(FieldDefault::Fields(_)) => "nested",
        Some(_) => "const",
        None => "zero",
    }
}

fn contains_unknown(fields: &FieldDefaults) -> bool {
    fields.0.values().any(|field| match field {
        FieldDefault::Unknown => true,
        FieldDefault::Fields(nested) => contains_unknown(nested),
        FieldDefault::Array(elements) => elements.iter().any(|element| {
            matches!(element, FieldDefault::Unknown)
                || matches!(element, FieldDefault::Fields(nested) if contains_unknown(nested))
        }),
        _ => false,
    })
}

struct ScriptFields<'env> {
    /// Dotted field paths without the `Array.data` levels of the type tree.
    paths: BTreeSet<String>,
    defaults: &'env FieldDefaults,
}

fn script_fields<'env, R: EnvResolver>(
    env: &'env Environment<R>,
    assembly: &str,
    full_name: &str,
) -> Result<Option<ScriptFields<'env>>> {
    let Some(tree) = env.generate_typetree(assembly, full_name)? else {
        return Ok(None);
    };
    let defaults = env
        .field_defaults(assembly, full_name)?
        .expect("type with a type tree has defaults");

    let mut paths = BTreeSet::new();
    collect_paths(tree, "", &mut paths);
    Ok(Some(ScriptFields { paths, defaults }))
}

fn collect_paths(node: &TypeTreeNode, prefix: &str, out: &mut BTreeSet<String>) {
    for child in &node.children {
        let path = match child.m_Name.as_str() {
            "Array" | "data" => prefix.to_string(),
            name if prefix.is_empty() => name.to_string(),
            name => format!("{prefix}.{name}"),
        };
        if !path.is_empty() {
            out.insert(path.clone());
        }
        collect_paths(child, &path, out);
    }
}

fn lookup<'d>(defaults: &'d FieldDefaults, path: &str) -> Option<&'d FieldDefault> {
    let mut current = defaults;
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        let field = current.0.get(part)?;
        match field {
            FieldDefault::Fields(nested) if parts.peek().is_some() => current = nested,
            _ => return Some(field),
        }
    }
    None
}

fn type_names<R: EnvResolver>(env: &Environment<R>, assembly: &str) -> Result<BTreeSet<String>> {
    let bytes = env
        .game_files
        .read_path(&Path::new("Managed").join(assembly))?;
    let mut options = ReadOptions::default();
    options.skip_method_bodies = true;
    options.lazy_method_signatures = true;
    let res = Resolution::parse(bytes.as_ref(), options)?;
    Ok(res
        .type_definitions
        .iter()
        .filter(|def| def.encloser.is_none())
        .map(|def| def.type_name())
        .collect())
}

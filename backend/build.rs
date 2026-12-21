use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn main() {
    // Allow handling non-enabled ProjFS
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rustc-link-arg=/DELAYLOAD:ProjectedFSLib.dll");
        println!("cargo:rustc-link-arg=delayimp.lib");
    }

    // Embed the app icon into the Windows exe — taskbar, explorer and the
    // native window all fall back to it (tao gets no explicit window icon).
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../frontend/public/favicon.ico");
        res.compile().expect("failed to embed windows icon");
    }
    println!("cargo:rerun-if-changed=../frontend/public/favicon.ico");

    check_frontend_fresh();
}

fn check_frontend_fresh() {
    let sources = [
        "../frontend/src",
        "../frontend/public",
        "../frontend/index.html",
    ];
    let dist = Path::new("../frontend/dist/index.html");
    for source in sources {
        println!("cargo:rerun-if-changed={source}");
    }

    // CI checks the backend against an empty `dist`.
    if !dist.exists() {
        return;
    }
    let built = dist
        .metadata()
        .and_then(|m| m.modified())
        .expect("dist mtime");
    if let Some(newer) = sources
        .iter()
        .flat_map(|source| newer_than(Path::new(source), built))
        .next()
    {
        panic!(
            "frontend/dist is older than {}; run `pnpm run build` in frontend/",
            newer.display()
        );
    }
}

/// Files under `path` modified after `time`.
fn newer_than(path: &Path, time: SystemTime) -> Vec<PathBuf> {
    let metadata = path
        .metadata()
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if metadata.is_dir() {
        let entries = path
            .read_dir()
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        return entries
            .flat_map(|entry| newer_than(&entry.expect("read_dir entry").path(), time))
            .collect();
    }

    if metadata.modified().expect("mtime") > time {
        vec![path.to_path_buf()]
    } else {
        Vec::new()
    }
}

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!s.is_empty()).then_some(s)
}

fn strip_v(raw: &str) -> &str {
    let s = raw.trim();
    s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s)
}

fn tag_matches_pkg(tag_ver: &str, pkg_ver: &str) -> bool {
    tag_ver == pkg_ver
        || tag_ver.strip_prefix(pkg_ver).is_some_and(|rest| rest.starts_with('-') || rest.starts_with('.'))
}

fn main() {
    println!("cargo:rerun-if-env-changed=PHOENIX_BUILD_VERSION");
    for p in ["HEAD", "logs/HEAD", "packed-refs", "refs/tags"] {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", p])
            && std::path::Path::new(&path).exists()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let pkg_ver = env!("CARGO_PKG_VERSION");
    let version = std::env::var("PHOENIX_BUILD_VERSION")
        .ok()
        .map(|v| strip_v(&v).to_owned())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            let tag = git(&["describe", "--tags", "--match", "v*", "--abbrev=0"])?;
            let ver = strip_v(&tag);
            tag_matches_pkg(ver, pkg_ver).then(|| ver.to_owned())
        })
        .unwrap_or_else(|| pkg_ver.to_owned());
    println!("cargo:rustc-env=PHOENIX_BUILD_VERSION={version}");
}

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAGIC: [u8; 8] = [0x30, 0x5c, 0x72, 0xa7, 0x1b, 0x6d, 0xfb, 0xfc];
const EOF_MAGIC: [u8; 8] = [0xd8, 0x41, 0x0d, 0x97, 0x45, 0x6f, 0xfa, 0xf4];

#[cfg(test)]
fn js_key(head: &[u8]) -> Option<String> {
    asset_key(head, ".js")
}

#[cfg(test)]
fn asset_key(head: &[u8], ext: &str) -> Option<String> {
    match head_name(head) {
        Head::Asset(name) => (name.ends_with(ext) && !name.contains('/')).then_some(name),
        _ => None,
    }
}

enum Head {
    Asset(String),
    Other,
    Unknown,
}

fn head_name(head: &[u8]) -> Head {
    if head.len() < 24 || head[..8] != MAGIC {
        return if head.len() >= 8 && head[..8] != MAGIC { Head::Other } else { Head::Unknown };
    }
    let Some(kl) = head[12..16].try_into().ok().map(u32::from_le_bytes).map(|k| k as usize) else { return Head::Unknown };
    let Some(raw) = head.get(24..24 + kl) else { return Head::Unknown };
    let Ok(key) = std::str::from_utf8(raw) else { return Head::Other };
    let Some((_, name)) = key.rsplit_once("/assets/") else { return Head::Other };
    let name = name.split_once('?').map_or(name, |(n, _)| n);
    Head::Asset(name.to_owned())
}

fn read_head(p: &Path) -> Option<Head> {
    let mut head = [0u8; 1024];
    let mut f = std::fs::File::open(p).ok()?;
    let n = f.read(&mut head).unwrap_or(0);
    Some(head_name(&head[..n]))
}

fn index_file(cache: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cache.hash(&mut h);
    Some(crate::paths::cache_dir()?.join("discord-cache-keys").join(format!("{:016x}", h.finish())))
}

fn load_index(file: &Path) -> HashMap<String, Option<String>> {
    let Ok(text) = std::fs::read_to_string(file) else { return HashMap::new() };
    text.lines()
        .map(|l| match l.split_once('\t') {
            Some((f, n)) => (f.to_owned(), Some(n.to_owned())),
            None => (l.to_owned(), None),
        })
        .collect()
}

fn save_index(file: &Path, keys: &[(String, Option<String>)]) {
    let mut text = String::with_capacity(keys.len() * 32);
    for (f, n) in keys {
        text.push_str(f);
        if let Some(n) = n {
            text.push('\t');
            text.push_str(n);
        }
        text.push('\n');
    }
    let Some(dir) = file.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_extension(format!("tmp{}-{seq}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn scan(cache: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(cache) else { return Vec::new() };
    let file = index_file(cache);
    let known = file.as_deref().map(load_index).unwrap_or_default();
    let mut keys = Vec::with_capacity(known.len());
    let mut changed = false;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let is_file = match e.file_type() {
            Ok(t) if t.is_symlink() => e.path().is_file(),
            Ok(t) => t.is_file(),
            Err(_) => false,
        };
        if !is_file {
            continue;
        }
        let p = e.path();
        let fname = e.file_name();
        let fname = fname.to_str().filter(|f| !f.contains(['\t', '\n']));
        let name = match fname.and_then(|f| known.get(f)) {
            Some(n) => n.clone(),
            None => {
                let head = read_head(&p);
                let name = match &head {
                    Some(Head::Asset(n)) => Some(n.clone()),
                    _ => None,
                };
                let settled = match &head {
                    Some(Head::Asset(n)) => !n.contains(['\t', '\n']),
                    Some(Head::Other) => true,
                    _ => false,
                };
                if let Some(f) = fname.filter(|_| settled) {
                    changed = true;
                    keys.push((f.to_owned(), name.clone()));
                }
                if let Some(n) = name {
                    out.push((n, p));
                }
                continue;
            }
        };
        if let Some(f) = fname {
            keys.push((f.to_owned(), name.clone()));
        }
        if let Some(n) = name {
            out.push((n, p));
        }
    }
    if let Some(file) = file
        && (changed || keys.len() != known.len())
    {
        save_index(&file, &keys);
    }
    out
}

pub fn asset_files(cache: &Path) -> Vec<(String, PathBuf)> {
    scan(cache)
}

pub fn asset_entries(cache: &Path, ext: &str) -> Vec<(String, PathBuf)> {
    scan(cache).into_iter().filter(|(n, _)| n.ends_with(ext) && !n.contains('/')).collect()
}

pub fn js_entries(cache: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(u64, String, PathBuf)> = scan(cache)
        .into_iter()
        .filter(|(n, _)| n.ends_with(".js") && !n.contains('/'))
        .filter_map(|(n, p)| Some((std::fs::metadata(&p).ok()?.len(), n, p)))
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(_, k, p)| (k, p)).collect()
}

fn find(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    memchr::memmem::find(h.get(from..)?, n).map(|p| p + from)
}

pub fn read_bytes(entry: &Path) -> Option<Vec<u8>> {
    let b = std::fs::read(entry).ok()?;
    let kl = u32::from_le_bytes(b.get(12..16)?.try_into().ok()?) as usize;
    let start = 24 + kl;
    let end = find(&b, &EOF_MAGIC, start).unwrap_or(b.len());
    Some(b.get(start..end)?.to_vec())
}

pub fn read_body(entry: &Path) -> Option<String> {
    let b = std::fs::read(entry).ok()?;
    let kl = u32::from_le_bytes(b.get(12..16)?.try_into().ok()?) as usize;
    let start = 24 + kl;
    let end = find(&b, &EOF_MAGIC, start).unwrap_or(b.len());
    let body = b.get(start..end)?;
    if let Ok(s) = std::str::from_utf8(body) {
        return Some(s.to_owned());
    }
    let mut out = Vec::with_capacity(body.len() * 5);
    if brotli_decompressor::Decompressor::new(body, 4096).read_to_end(&mut out).is_ok()
        && let Ok(s) = String::from_utf8(out)
    {
        return Some(s);
    }
    let mut out = String::new();
    flate2::read::GzDecoder::new(body).read_to_string(&mut out).ok()?;
    Some(out)
}

const CACHE_SUBPATHS: &[&[&str]] = &[
    &["discord", "Cache", "Cache_Data"],
    &["discordcanary", "Cache", "Cache_Data"],
    &["discordptb", "Cache", "Cache_Data"],
    &["vesktop", "sessionData", "Cache", "Cache_Data"],
    &["equibop", "sessionData", "Cache", "Cache_Data"],
    &["legcord", "Cache", "Cache_Data"],
    &["armcord", "Cache", "Cache_Data"],
    &["WebCord", "Cache", "Cache_Data"],
    &["dorion", "Cache", "Cache_Data"],
];

fn cache_mtime(dir: &Path) -> std::time::SystemTime {
    std::fs::metadata(dir.join("index"))
        .or_else(|_| std::fs::metadata(dir))
        .and_then(|m| m.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

fn discord_caches_in(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for r in roots {
        for sub in CACHE_SUBPATHS {
            let p = sub.iter().fold(r.clone(), |acc, seg| acc.join(seg));
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(cache_mtime(a)));
    out
}

pub fn discord_caches() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(h) = crate::paths::home() {
        roots.push(h.join(".config"));
        roots.push(h.join(".var/app/com.discordapp.Discord/config"));
        roots.push(h.join(".var/app/com.discordapp.DiscordCanary/config"));
        roots.push(h.join(".var/app/com.discordapp.DiscordPTB/config"));
        roots.push(h.join(".var/app/dev.vencord.Vesktop/config"));
        roots.push(h.join(".var/app/io.github.equicord.equibop/config"));
        roots.push(h.join("snap/discord/current/.config"));
        roots.push(h.join("Library/Application Support"));
    }
    if let Some(x) = crate::paths::env_dir("XDG_CONFIG_HOME") {
        roots.insert(0, PathBuf::from(x));
    }
    if let Some(a) = crate::paths::env_dir("APPDATA") {
        roots.push(PathBuf::from(a));
    }
    if let Some(l) = crate::paths::env_dir("LOCALAPPDATA") {
        roots.push(PathBuf::from(l));
    }
    discord_caches_in(&roots)
}

pub fn unescape_js(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('x') => {
                let h: String = it.by_ref().take(2).collect();
                if let Some(ch) = u32::from_str_radix(&h, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some('u') => {
                let h: String = it.by_ref().take(4).collect();
                if let Some(ch) = u32::from_str_radix(&h, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(key: &str) -> Vec<u8> {
        let mut h = MAGIC.to_vec();
        h.extend_from_slice(&5u32.to_le_bytes());
        h.extend_from_slice(&(key.len() as u32).to_le_bytes());
        h.extend_from_slice(&[0; 8]);
        h.extend_from_slice(key.as_bytes());
        h
    }

    fn entry(dir: &Path, file: &str, key: &str) {
        let mut b = head(key);
        b.extend_from_slice(b"body");
        std::fs::write(dir.join(file), b).unwrap();
    }

    #[test]
    fn indexed_scan_matches_the_headers_and_follows_the_directory() {
        let dir = std::env::temp_dir().join(format!("phoenix-cache-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        entry(&dir, "aa_0", "1/0/https://discord.com/assets/web.a.js?x=1");
        entry(&dir, "bb_0", "1/0/https://discord.com/assets/b.css");
        entry(&dir, "cc_0", "1/0/https://cdn.discordapp.com/avatars/1/a.png");
        entry(&dir, "dd_0", "1/0/https://discord.com/assets/sounds/d.mp3");
        std::fs::write(dir.join("ee_0"), &MAGIC[..6]).unwrap();
        let sorted = |mut v: Vec<(String, PathBuf)>| {
            v.sort();
            v
        };
        for _ in 0..2 {
            assert_eq!(js_entries(&dir), vec![("web.a.js".to_owned(), dir.join("aa_0"))]);
            assert_eq!(asset_entries(&dir, ".css"), vec![("b.css".to_owned(), dir.join("bb_0"))]);
            assert!(asset_entries(&dir, ".mp3").is_empty());
            assert_eq!(sorted(asset_files(&dir)).len(), 3);
        }
        let index = std::fs::read_to_string(index_file(&dir).unwrap()).unwrap();
        let mut lines: Vec<&str> = index.lines().collect();
        lines.sort();
        assert_eq!(lines, ["aa_0\tweb.a.js", "bb_0\tb.css", "cc_0", "dd_0\tsounds/d.mp3"]);
        entry(&dir, "ee_0", "1/0/https://discord.com/assets/e.js");
        std::fs::remove_file(dir.join("aa_0")).unwrap();
        assert_eq!(js_entries(&dir), vec![("e.js".to_owned(), dir.join("ee_0"))]);
        let index = std::fs::read_to_string(index_file(&dir).unwrap()).unwrap();
        assert!(index.contains("ee_0\te.js") && !index.contains("aa_0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn js_key_accepts_query_and_rejects_other_assets() {
        assert_eq!(js_key(&head("1/0/https://discord.com/assets/web.abc.js?cdt=1")).as_deref(), Some("web.abc.js"));
        assert_eq!(js_key(&head("1/0/https://discord.com/assets/0a1b.js")).as_deref(), Some("0a1b.js"));
        assert_eq!(js_key(&head("1/0/https://discord.com/assets/x.css")), None);
        assert_eq!(js_key(&head("1/0/https://cdn.discordapp.com/avatars/1/a.png")), None);
    }

    #[test]
    fn discovers_vesktop_and_other_client_caches_newest_first() {
        use std::time::{Duration, SystemTime};

        let root = std::env::temp_dir().join(format!("phoenix-cache-clients-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let discord = root.join("discord/Cache/Cache_Data");
        let vesktop = root.join("vesktop/sessionData/Cache/Cache_Data");
        let equibop = root.join("equibop/sessionData/Cache/Cache_Data");
        for dir in [&discord, &vesktop, &equibop] {
            std::fs::create_dir_all(dir).unwrap();
        }

        let now = SystemTime::now();
        let write_index = |dir: &Path, age_secs: u64| {
            let f = std::fs::File::create(dir.join("index")).unwrap();
            f.set_modified(now - Duration::from_secs(age_secs)).unwrap();
        };
        write_index(&discord, 60);
        write_index(&vesktop, 0);
        write_index(&equibop, 120);

        let found = discord_caches_in(&[root.clone(), root.clone()]);
        assert_eq!(found, vec![vesktop, discord, equibop]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_caches_across_roaming_and_local_roots() {
        let base = std::env::temp_dir().join(format!("phoenix-cache-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let roaming = base.join("Roaming");
        let local = base.join("Local");
        let c1 = roaming.join("discord/Cache/Cache_Data");
        let c2 = local.join("vesktop/sessionData/Cache/Cache_Data");
        std::fs::create_dir_all(&c1).unwrap();
        std::fs::create_dir_all(&c2).unwrap();
        std::fs::File::create(c1.join("index")).unwrap();
        std::fs::File::create(c2.join("index")).unwrap();

        let found = discord_caches_in(&[roaming, local]);
        assert!(found.contains(&c1));
        assert!(found.contains(&c2));
        let _ = std::fs::remove_dir_all(&base);
    }
}

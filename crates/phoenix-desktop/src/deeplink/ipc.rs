use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;

use super::Message;

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_LINE: u64 = 8192;

const MAX_SOCKET_PATH: usize = 100;

#[cfg(test)]
thread_local! {
    static TEST_ENDPOINT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

pub fn endpoint() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(p) = TEST_ENDPOINT.with(|e| e.borrow().clone()) {
        return Some(p);
    }
    let dir = phoenix_base::paths::config_dir()?;
    let path = dir.join(if cfg!(unix) { "instance.sock" } else { "instance.port" });
    if !cfg!(unix) || path.as_os_str().len() < MAX_SOCKET_PATH {
        return Some(path);
    }
    Some(std::env::temp_dir().join(format!("discord-phoenix-{:016x}.sock", fnv(path.as_os_str().as_encoded_bytes()))))
}

pub fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(unix)]
fn read_message(stream: impl std::io::Read) -> Option<Message> {
    let mut line = String::new();
    BufReader::new(std::io::Read::take(stream, MAX_LINE)).read_line(&mut line).ok()?;
    Message::decode(&line)
}

#[cfg(any(not(unix), test))]
fn generate_secret() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let s1 = RandomState::new().build_hasher().finish();
    let mut h = RandomState::new().build_hasher();
    h.write_u64(SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    h.write_u32(std::process::id());
    format!("{s1:016x}{:016x}", h.finish())
}

#[cfg(any(not(unix), test))]
fn format_port_file(port: u16, secret: &str) -> String {
    format!("{port} {secret}\n")
}

#[cfg(any(not(unix), test))]
fn parse_port_file(content: &str) -> Option<(u16, String)> {
    let mut parts = content.split_whitespace();
    let port = parts.next()?.parse::<u16>().ok()?;
    let secret = parts.next()?.trim();
    (!secret.is_empty()).then(|| (port, secret.to_owned()))
}

#[cfg(any(not(unix), test))]
fn encode_authenticated(secret: &str, msg: &Message) -> String {
    let clean_secret = secret.replace(['\t', '\n', '\r'], "");
    format!("{clean_secret}\t{}", msg.encode())
}

#[cfg(any(not(unix), test))]
fn decode_authenticated(expected_secret: &str, line: &str) -> Option<Message> {
    if expected_secret.is_empty() {
        return None;
    }
    let (token, rest) = line.split_once('\t')?;
    if token.len() != expected_secret.len() {
        return None;
    }
    let diff = token.bytes().zip(expected_secret.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b));
    if diff != 0 {
        return None;
    }
    Message::decode(rest)
}

#[cfg(not(unix))]
fn read_authenticated_message(stream: impl std::io::Read, expected_secret: &str) -> Option<Message> {
    let mut line = String::new();
    BufReader::new(std::io::Read::take(stream, MAX_LINE)).read_line(&mut line).ok()?;
    decode_authenticated(expected_secret, &line)
}

#[cfg(unix)]
pub fn forward(msg: &Message) -> bool {
    use std::os::unix::net::UnixStream;
    let Some(path) = endpoint() else { return false };
    let Ok(mut s) = UnixStream::connect(&path) else { return false };
    let _ = s.set_write_timeout(Some(TIMEOUT));
    s.write_all(msg.encode().as_bytes()).and_then(|_| s.flush()).is_ok()
}

#[cfg(unix)]
pub fn listen(tx: UnboundedSender<Message>) -> bool {
    use std::os::unix::net::{UnixListener, UnixStream};
    let Some(path) = endpoint() else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if path.exists() && UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("instance socket unavailable: {e}");
            return false;
        }
    };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    std::thread::Builder::new()
        .name("phoenix-instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(TIMEOUT));
                if let Some(m) = read_message(&stream)
                    && tx.unbounded_send(m).is_err()
                {
                    break;
                }
            }
        })
        .is_ok()
}

#[cfg(not(unix))]
pub fn forward(msg: &Message) -> bool {
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    let Some(path) = endpoint() else { return false };
    let Some((port, secret)) = std::fs::read_to_string(&path).ok().and_then(|s| parse_port_file(&s)) else { return false };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, TIMEOUT) else { return false };
    let _ = s.set_write_timeout(Some(TIMEOUT));
    s.write_all(encode_authenticated(&secret, msg).as_bytes()).and_then(|_| s.flush()).is_ok()
}

#[cfg(not(unix))]
pub fn listen(tx: UnboundedSender<Message>) -> bool {
    use std::net::{Ipv4Addr, TcpListener};
    let Some(path) = endpoint() else { return false };
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else { return false };
    let Ok(port) = listener.local_addr().map(|a| a.port()) else { return false };
    let secret = generate_secret();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&path, format_port_file(port, &secret)).is_err() {
        return false;
    }
    std::thread::Builder::new()
        .name("phoenix-instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(TIMEOUT));
                if let Some(m) = read_authenticated_message(&stream, &secret)
                    && tx.unbounded_send(m).is_err()
                {
                    break;
                }
            }
        })
        .is_ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn long_profile_paths_get_a_short_stable_socket() {
        assert_eq!(fnv(b"a"), fnv(b"a"));
        assert_ne!(fnv(b"a"), fnv(b"b"));
        assert!(endpoint().is_some_and(|p| p.as_os_str().len() < MAX_SOCKET_PATH + 40));
    }

    #[test]
    fn a_second_launch_reaches_the_listening_instance() {
        let dir = std::env::temp_dir().join(format!("phoenix-ipc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        TEST_ENDPOINT.with(|e| *e.borrow_mut() = Some(dir.join("instance.sock")));
        let (tx, rx) = super::super::channel();
        assert!(!forward(&Message::default()));
        assert!(listen(tx));
        let msg = Message { token: None, url: Some("discord://-/channels/1/2".into()) };
        assert!(forward(&msg));
        let got = futures::executor::block_on(futures::StreamExt::into_future(rx)).0;
        assert_eq!(got, Some(msg));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[test]
    fn tcp_port_file_and_authenticated_messages_reject_invalid_secrets() {
        let secret = generate_secret();
        assert_eq!(secret.len(), 32);
        let formatted = format_port_file(45123, &secret);
        assert_eq!(parse_port_file(&formatted), Some((45123, secret.clone())));
        assert_eq!(parse_port_file("45123\n"), None);

        let msg = Message { token: Some("act".into()), url: Some("discord://-/channels/1/2".into()) };
        let wire = encode_authenticated(&secret, &msg);
        assert_eq!(decode_authenticated(&secret, &wire), Some(msg.clone()));
        assert_eq!(decode_authenticated("wrongsecret0000000000000000000000", &wire), None);
        assert_eq!(decode_authenticated("", &wire), None);
        assert_eq!(decode_authenticated(&secret, &msg.encode()), None);
    }
}

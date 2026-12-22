//! The signed Brainz executable doubles as a single-message Chrome host.
//! It only forwards frames to the paired, running app over a private Unix socket.
use super::{
    shelf::{self, Entry, Source},
    *,
};
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    sync::{Mutex, OnceLock},
};
use uuid::Uuid;

const ORIGIN: &str = "chrome-extension://lgmbocliiljeenbbeeccbdlkjdlapdgo/";
const HOST: &str = "app.brainz.shelf";
const CAP: usize = 32768;
fn folder() -> PathBuf {
    paths::data_dir().join("work-tabs")
}
pub(crate) fn manifest() -> PathBuf {
    paths::home_dir().join(
        "Library/Application Support/Google/Chrome/NativeMessagingHosts/app.brainz.shelf.json",
    )
}
fn socket() -> PathBuf {
    folder().join("bridge.sock")
}
fn frame(input: &mut impl Read) -> Result<Vec<u8>> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let n = u32::from_ne_bytes(size) as usize;
    ensure!((1..=CAP).contains(&n), "Invalid length");
    let mut bytes = vec![0; n];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}
fn send(output: &mut impl Write, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() <= CAP, "Oversize response");
    output.write_all(&(bytes.len() as u32).to_ne_bytes())?;
    output.write_all(bytes)?;
    output.flush()?;
    Ok(())
}
fn timeout(stream: &UnixStream) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;
    Ok(())
}
fn forward() -> Result<Vec<u8>> {
    let data = frame(&mut std::io::stdin())?;
    let mut stream = UnixStream::connect(socket())?;
    timeout(&stream)?;
    send(&mut stream, &data)?;
    frame(&mut stream)
}
pub fn native_host() -> bool {
    let mut args = std::env::args_os().skip(1);
    if !args.next().is_some_and(|s| s == ORIGIN) {
        return false;
    }
    if args.next().is_none() {
        let response = forward().unwrap_or_else(|_| br#"{"ok":false}"#.to_vec());
        if send(&mut std::io::stdout(), &response).is_err() {
            eprintln!("Brainz native message channel closed");
        }
    }
    true
}

#[derive(Deserialize, Serialize, Clone)]
struct Pair {
    brain: String,
    project: Option<String>,
    profile: Uuid,
}
impl Pair {
    fn file(&self) -> Result<PathBuf> {
        ensure!(
            self.brain.len() == 64 && self.brain.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid scope"
        );
        Ok(paths::data_dir()
            .join("recent-context")
            .join(&self.brain)
            .join("state.json"))
    }
}
struct Pending {
    pair: Pair,
    code: String,
    created: Instant,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static SERVER: OnceLock<Uuid> = OnceLock::new();
static SETUP: Mutex<()> = Mutex::new(());
fn pairing() -> Result<Pair> {
    Ok(serde_json::from_slice(&fs::read(
        folder().join("scope.json"),
    )?)?)
}
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing directory")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    ensure!(!parent.is_symlink(), "Unsafe directory");
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.persist(path)?;
    Ok(())
}
fn listen() -> Result<()> {
    if SERVER.get().is_some() {
        return Ok(());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder())?;
    ensure!(!folder().is_symlink(), "Unsafe folder");
    fs::set_permissions(folder(), fs::Permissions::from_mode(0o700))?;
    if socket().exists() {
        ensure!(UnixStream::connect(socket()).is_err(), "Already running");
        fs::remove_file(socket())?;
    }
    let server = UnixListener::bind(socket())?;
    fs::set_permissions(socket(), fs::Permissions::from_mode(0o600))?;
    let instance = Uuid::new_v4();
    std::thread::Builder::new()
        .name("brainz-tabs".into())
        .spawn(move || {
            for mut stream in server.incoming().flatten() {
                if timeout(&stream).is_err() {
                    continue;
                }
                let result = frame(&mut stream)
                    .and_then(|bytes| handle(serde_json::from_slice(&bytes)?, instance))
                    .unwrap_or_else(|_| json!({"ok":false}));
                if send(&mut stream, result.to_string().as_bytes()).is_err() {
                    log::debug!("Work tab connection closed before acknowledgement");
                }
            }
        })?;
    ensure!(SERVER.set(instance).is_ok(), "Chrome host already active");
    Ok(())
}
pub(crate) fn resume() {
    if folder().join("scope.json").is_file() {
        std::thread::spawn(|| {
            if let Ok(_lock) = SETUP.lock() {
                if listen().is_err() {
                    log::warn!("Work tabs unavailable. Check the Chrome pairing.");
                }
            }
        });
    }
}
pub(super) fn setup(file: &Path, project: Option<String>) -> Result<String> {
    let _lock = SETUP.lock().map_err(|_| anyhow!("Busy"))?;
    ensure!(
        !folder().join("scope.json").exists(),
        "Disconnect the previous profile first"
    );
    let brain = file
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .context("No Brain")?
        .to_string();
    let pair = Pair {
        brain,
        project,
        profile: Uuid::nil(),
    };
    ensure!(pair.file()? == file, "Different Brain");
    let path = std::env::current_exe()?;
    ensure!(
        path.ends_with("Contents/MacOS/brainz"),
        "Open the packaged Brainz app"
    );
    listen()?;
    let data = json!({"name":HOST,"description":"Brainz work tab suggestions","type":"stdio","path":path,"allowed_origins":[ORIGIN]});
    if manifest().exists() {
        ensure!(
            serde_json::from_slice::<Value>(&fs::read(manifest())?)? == data,
            "Another host is registered"
        );
    }
    write_private(&manifest(), data.to_string().as_bytes())?;
    let code = Uuid::new_v4().simple().to_string();
    *PENDING.lock().map_err(|_| anyhow!("Busy"))? = Some(Pending {
        pair,
        code: code.clone(),
        created: Instant::now(),
    });
    Ok(code)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    op: String,
    token: String,
    profile: Uuid,
    seq: u64,
    session: Option<Uuid>,
    generation: Option<u64>,
    site: Option<String>,
    resource: Option<Resource>,
    at: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Resource {
    kind: String,
    host: String,
    key: String,
    label: String,
    seconds: u32,
    visit: bool,
    intentional: bool,
}
impl Resource {
    fn source(&self) -> Result<Source> {
        ensure!(
            self.label.len() <= 80
                && !self.label.chars().any(char::is_control)
                && !Source::parse(&self.label).sensitive(),
            "Invalid label"
        );
        let url = format!("https://{}/{}", self.host, self.key);
        let source = Source::link(&url).context("Unsupported route")?;
        ensure!(
            source.value == url
                && !source.sensitive()
                && matches!(
                    (self.kind.as_str(), source.kind),
                    ("pr", shelf::Kind::Pr)
                        | ("look", shelf::Kind::Look)
                        | ("report", shelf::Kind::Report)
                        | ("doc", shelf::Kind::Document)
                        | ("prototype", shelf::Kind::Prototype)
                ),
            "Invalid resource"
        );
        Ok(source)
    }
}
fn handle(req: Request, session: Uuid) -> Result<Value> {
    let _lock = SETUP.lock().map_err(|_| anyhow!("Busy"))?;
    let now = chrono::Utc::now().timestamp();
    let secret = folder().join("profile.key");
    if req.op == "pair" {
        let mut guard = PENDING.lock().map_err(|_| anyhow!("Busy"))?;
        let pending = guard.as_ref().context("No setup")?;
        ensure!(
            pending.created.elapsed() < Duration::from_secs(300)
                && req.token == pending.code
                && !req.profile.is_nil(),
            "Expired"
        );
        let mut pair = pending.pair.clone();
        pair.profile = req.profile;
        let token = Uuid::new_v4().simple().to_string();
        crate::connector_secrets::save(&secret, &token)?;
        shelf::update(&pair.file()?, |s| {
            s.tabs = true;
            s.sequence = 0;
            s.generation += 1;
            Ok(())
        })?;
        write_private(&folder().join("scope.json"), &serde_json::to_vec(&pair)?)?;
        *guard = None;
        return Ok(json!({"ok":true,"token":token,"brain":&pair.brain[..8]}));
    }
    let pair = pairing()?;
    ensure!(
        pair.profile == req.profile
            && crate::connector_secrets::load(&secret)?.as_deref() == Some(req.token.as_str()),
        "Unpaired"
    );
    if req.op == "disconnect" {
        disconnect_locked()?;
        return Ok(json!({"ok":true}));
    }
    let state = shelf::update(&pair.file()?, |s| {
        ensure!(req.seq > s.sequence && s.tabs, "Old message");
        s.sequence = req.seq;
        match req.op.as_str() {
            "ping" => {}
            "clear" => s.clear(now),
            "forget" => {
                let host = req.site.context("No site")?;
                s.forget_site(&host, now);
            }
            "credit" => {
                ensure!(
                    req.session == Some(session)
                        && req.generation == Some(s.generation)
                        && req.at.is_some_and(|t| (0..=10).contains(&(now - t))),
                    "Expired credit"
                );
                let r = req.resource.context("Missing resource")?;
                let source = r.source()?;
                ensure!(
                    (1..=75).contains(&r.seconds)
                        && (!r.visit || r.seconds >= 20)
                        && (!r.intentional || r.visit),
                    "Invalid duration"
                );
                let key = source.key(&pair.project);
                if !s.blocked.contains(&r.host) && !s.dismissed.contains_key(&key) {
                    let entry = s.items.entry(key.clone()).or_insert_with(|| Entry {
                        source,
                        project: pair.project.clone(),
                        last: 0,
                        keep: 0,
                        buckets: Default::default(),
                        label: None,
                    });
                    entry.label = (!r.label.is_empty()).then_some(r.label);
                    entry.last = now;
                    let bucket = entry.buckets.entry(now / 60 * 60).or_default();
                    bucket.seconds = (bucket.seconds + r.seconds).min(135);
                    bucket.visits += u32::from(r.visit);
                    if r.intentional && matches!(r.kind.as_str(), "pr" | "look") {
                        s.credit_return(key, now, &r.host);
                    }
                }
            }
            _ => anyhow::bail!("Unknown operation"),
        }
        Ok(())
    })?;
    Ok(json!({"ok":true,"session":session,"generation":state.generation,"brain":&pair.brain[..8]}))
}
fn disconnect_locked() -> Result<()> {
    *PENDING.lock().map_err(|_| anyhow!("Busy"))? = None;
    if let Ok(pair) = pairing() {
        shelf::update(&pair.file()?, |s| {
            s.tabs = false;
            s.clear_tabs(chrono::Utc::now().timestamp());
            Ok(())
        })?;
        fs::remove_file(folder().join("scope.json"))?;
        crate::connector_secrets::forget(&folder().join("profile.key"))?;
    }
    if manifest().exists()
        && serde_json::from_slice::<Value>(&fs::read(manifest())?)?["allowed_origins"]
            == json!([ORIGIN])
    {
        fs::remove_file(manifest())?;
    }
    Ok(())
}
pub(super) fn disconnect() -> Result<()> {
    let _lock = SETUP.lock().map_err(|_| anyhow!("Busy"))?;
    disconnect_locked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framed_messages_are_bounded_and_typed() -> Result<()> {
        let mut bytes = Vec::new();
        send(&mut bytes, b"{}")?;
        assert_eq!(frame(&mut &bytes[..])?, b"{}");
        for invalid in [vec![0; 4], vec![255; 4], vec![2, 0, 0, 0, 1]] {
            assert!(frame(&mut &invalid[..]).is_err());
        }
        let mut r = Resource {
            host: "github.com".into(),
            kind: "pr".into(),
            key: "example/demo/pull/42".into(),
            label: "Review".into(),
            seconds: 20,
            visit: true,
            intentional: true,
        };
        assert!(r.source().is_ok());
        for bad in [
            "example/demo/pull/42?token=1",
            "login",
            "../a",
            "example/demo/pull/42/files",
            "example/demo/pull/42#frag",
        ] {
            r.key = bad.into();
            assert!(r.source().is_err());
        }
        Ok(())
    }
}

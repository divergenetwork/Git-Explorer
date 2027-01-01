//! Git, run.
//!
//! The rules:
//!
//! 1. **Every run is shut in**: see [`confine`](crate::confine). What git
//!    may do is the [`May`] it is run with, and no run may do more than it
//!    needs: reading changes nothing and reaches no network; switching
//!    changes the clone and reaches no network; fetching changes the clone
//!    and reaches where it is from.
//! 2. **Nothing that git is set up by is the repository's.** It reads no
//!    settings of the system's or of an account's, and the clone's own are
//!    written by git alone. The rest is stated here, and starts nothing: no
//!    hook, no pager, no editor, no helper, no submodule.
//! 3. **One at a time**, since ending one ends every process of its account.
//! 4. **One that is waited for no longer is ended**, and the next begins
//!    once it has. Git has no limit on how long it takes, and the shell has the
//!    one the agent states.
//! 5. **What it writes is answered by its two ends** where it is long.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::{Mutex, oneshot};

use crate::confine::Order;

/// How much of the start of what git wrote is answered: rule 5.
const HEAD: usize = 30_000;

/// How much of its end.
const TAIL: usize = 10_000;

/// The account git runs as, by its user and its group, which are one
/// number. The image names it.
pub const ACCOUNT: u32 = 61234;

/// Git, and what it fetches with.
const GIT: [&str; 2] = ["/usr/bin/git", "/usr/libexec/git-core/git-remote-http"];

/// What every run is set up with: rule 2.
const SETTINGS: [(&str, &str); 19] = [
    // Each thread it starts is refused, and it fails on one that is.
    ("grep.threads", "1"),
    ("pack.threads", "1"),
    ("core.preloadIndex", "false"),
    ("index.threads", "1"),
    ("checkout.workers", "1"),
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("core.pager", ""),
    ("credential.helper", ""),
    ("submodule.recurse", "false"),
    ("fetch.recurseSubmodules", "false"),
    ("gc.auto", "0"),
    ("maintenance.auto", "false"),
    ("advice.detachedHead", "false"),
    ("color.ui", "false"),
    ("core.quotePath", "false"),
    // What it holds to unpack a repository.
    ("core.deltaBaseCacheLimit", "32m"),
    ("core.bigFileThreshold", "32m"),
    // Not to another host with what it was given for this one: where it is
    // given nothing, this is set again.
    ("http.followRedirects", "false"),
];

/// Where the files of a clone are, in its folder: what an agent sees, and
/// nothing of git's own beside them.
pub const FILES: &str = "files";

/// Where git's own record of it is.
pub const RECORD: &str = "git";

/// What a run may do: rule 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum May<'a> {
    /// Read the clone.
    Read,
    /// Change the clone too, with what it has already.
    Switch,
    /// And fetch, from the port `port`, as whom `authorization` says. Where it
    /// is `new`, there is no clone yet, and this makes it.
    Fetch { port: u16, authorization: Option<&'a str>, new: bool },
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// What it wrote.
    pub wrote: String,
    /// Its errors, and what it says beside what it writes.
    pub said: String,
    /// Its exit code.
    pub code: i32,
    /// Whether it reached its time limit, and was ended.
    pub timed_out: bool,
}

impl Ran {
    /// Both, as an agent reads them.
    pub fn shown(&self) -> String {
        [self.wrote.trim_end(), self.said.trim_end()].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// What it wrote, where it did what it was asked.
    pub fn done(self) -> Result<String, String> {
        match self.code {
            0 => Ok(self.wrote.trim_end().to_string()),
            _ => Err(self.why()),
        }
    }

    /// Why it did not.
    pub fn why(&self) -> String {
        match self.code {
            // 128 and the signal's number.
            137 => "git was killed, as happens where the tool runs out of memory".to_string(),
            code if self.shown().is_empty() => format!("git failed, with the exit code {code}"),
            _ => self.shown(),
        }
    }
}

/// What was written, as it is kept: rule 5.
#[derive(Debug, Default)]
struct Output {
    head: Vec<u8>,
    tail: std::collections::VecDeque<u8>,
    bytes: u64,
}

impl Output {
    /// Take what was written next.
    fn take(&mut self, mut written: &[u8]) {
        self.bytes += written.len() as u64;
        let first = written.len().min(HEAD - self.head.len());
        self.head.extend_from_slice(&written[..first]);
        written = &written[first..];
        if written.len() >= TAIL {
            self.tail.clear();
            written = &written[written.len() - TAIL..];
        }
        let over = (self.tail.len() + written.len()).saturating_sub(TAIL);
        self.tail.drain(..over);
        self.tail.extend(written);
    }

    /// It, as text.
    fn said(self) -> String {
        let cut = self.bytes - (self.head.len() + self.tail.len()) as u64;
        let tail: Vec<u8> = self.tail.into();
        match cut {
            0 => String::from_utf8_lossy(&[self.head, tail].concat()).into_owned(),
            cut => format!("{}\n[... {cut} bytes are not here: ask for less at a time ...]\n{}", String::from_utf8_lossy(&self.head), String::from_utf8_lossy(&tail)),
        }
    }
}

/// Everything of `from`, by its two ends unless the `whole` is asked for.
async fn drained(mut from: impl AsyncRead + Unpin, whole: bool) -> String {
    if whole {
        let mut all = Vec::new();
        let _ = from.read_to_end(&mut all).await;
        return String::from_utf8_lossy(&all).into_owned();
    }
    let mut output = Output::default();
    let mut piece = vec![0; 16 * 1024];
    while let Ok(read @ 1..) = from.read(&mut piece).await {
        output.take(&piece[..read]);
    }
    output.said()
}

/// The program that shuts git in: this one, again.
fn launcher() -> Result<PathBuf, String> {
    // A test is another program, and is told where this one is.
    #[cfg(test)]
    if let Ok(launcher) = std::env::var("GIT_EXPLORER_TEST_LAUNCHER") {
        return Ok(PathBuf::from(launcher));
    }
    std::env::current_exe().map_err(|error| format!("the program could not find itself: {error}"))
}

/// The order git is run by on `arguments`, for the clone whose folder is
/// `clone`. It starts where the files are.
pub fn ordered(clone: &Path, may: May<'_>, arguments: &[&str]) -> Order {
    let mut settings = SETTINGS.to_vec();
    if let May::Fetch { authorization: None, .. } = may {
        settings.push(("http.followRedirects", "initial"));
    }
    let mut environment: Vec<(String, String)> = [
        ("LANG", "C.UTF-8"),
        ("HOME", "/nonexistent"),
        ("TERM", "dumb"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_ATTR_NOSYSTEM", "1"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ALLOW_PROTOCOL", "https"),
        ("GIT_OPTIONAL_LOCKS", "0"),
        // Who moves a branch, in the clone's own record of it.
        ("GIT_COMMITTER_NAME", "git-explorer"),
        ("GIT_COMMITTER_EMAIL", "git-explorer"),
    ]
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .to_vec();
    let (files, record) = (clone.join(FILES), clone.join(RECORD));
    if !matches!(may, May::Fetch { new: true, .. }) {
        // Stated, and looked for nowhere: a repository may hold what looks
        // like another.
        environment.push(("GIT_DIR".to_string(), record.display().to_string()));
        environment.push(("GIT_WORK_TREE".to_string(), files.display().to_string()));
    }
    for (number, (name, value)) in settings.iter().enumerate() {
        environment.push((format!("GIT_CONFIG_KEY_{number}"), name.to_string()));
        environment.push((format!("GIT_CONFIG_VALUE_{number}"), value.to_string()));
    }
    let mut read: Vec<PathBuf> = ["/usr/lib", "/lib", "/usr/share/git-core", "/dev/urandom"].map(PathBuf::from).to_vec();
    let mut secret = Vec::new();
    let mut count = settings.len();
    let fetches = match may {
        May::Fetch { port, authorization, .. } => {
            read.extend(["/etc/ssl", "/etc/resolv.conf", "/etc/hosts", "/etc/nsswitch.conf"].map(PathBuf::from));
            if authorization.is_some() {
                // Its value is the launcher's own environment's.
                environment.push((format!("GIT_CONFIG_KEY_{count}"), "http.extraHeader".to_string()));
                secret.push(format!("GIT_CONFIG_VALUE_{count}"));
                count += 1;
            }
            Some(port)
        }
        _ => None,
    };
    environment.push(("GIT_CONFIG_COUNT".to_string(), count.to_string()));
    let (read, write) = match may {
        May::Read => ([read, vec![files.clone(), record]].concat(), Vec::new()),
        _ => (read, vec![clone.to_path_buf()]),
    };
    Order {
        program: PathBuf::from(GIT[0]),
        arguments: arguments.iter().map(|argument| argument.to_string()).collect(),
        environment,
        directory: files,
        account: (ACCOUNT, ACCOUNT),
        read: read.into_iter().filter(|path| path.exists()).collect(),
        execute: GIT.map(PathBuf::from).into_iter().chain([PathBuf::from(format!("/lib/ld-musl-{}.so.1", std::env::consts::ARCH))]).collect(),
        write,
        secret,
        starts: fetches.is_some(),
        fetches,
    }
}

/// What runs git: rule 3.
#[derive(Default)]
pub struct Runner(Arc<Mutex<()>>);

impl Runner {
    /// Wait until nothing of git's is running.
    pub async fn idle(&self) {
        drop(self.0.lock().await);
    }

    /// Run git in `clone` on `arguments`, to its end.
    pub async fn git(&self, clone: &Path, may: May<'_>, arguments: &[&str]) -> Result<Ran, String> {
        let authorization = match may {
            May::Fetch { authorization, .. } => authorization,
            _ => None,
        };
        self.run(&ordered(clone, may, arguments), authorization, None, None).await
    }

    /// Run git as [`Runner::git`] does, on `input`, for what the program
    /// itself reads: the whole of it.
    pub async fn whole(&self, clone: &Path, may: May<'_>, arguments: &[&str], input: String) -> Result<Ran, String> {
        let authorization = match may {
            May::Fetch { authorization, .. } => authorization,
            _ => None,
        };
        self.run(&ordered(clone, may, arguments), authorization, Some(input), None).await
    }

    /// Run `order` to its end, with `secret` as what it passes on. Where it
    /// has an `input`, all that it wrote is answered, and where it has a
    /// `limit`, it is ended there.
    pub async fn run(&self, order: &Order, secret: Option<&str>, input: Option<String>, limit: Option<Duration>) -> Result<Ran, String> {
        // Rule 3.
        let held = self.0.clone().lock_owned().await;
        let written = serde_json::to_string(order).map_err(|error| error.to_string())?;
        let mut command = tokio::process::Command::new(launcher()?);
        command.arg("--launch").arg(written).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        for (name, value) in order.secret.iter().zip(secret) {
            command.env(name, value);
        }
        let mut git = command.spawn().map_err(|error| format!("git could not be run: {error}"))?;
        // Rule 4: it is waited for by a task of its own, which a caller that
        // goes away tells to end it.
        let (stay, gone) = oneshot::channel::<()>();
        let waited = tokio::spawn(async move {
            let (Some(wrote), Some(said)) = (git.stdout.take(), git.stderr.take()) else { return Err("git has no output".to_string()) };
            let (wrote, said) = (tokio::spawn(drained(wrote, input.is_some())), tokio::spawn(drained(said, false)));
            if let Some((mut to, input)) = git.stdin.take().zip(input) {
                // Not written whole to one that ended before it read it.
                tokio::spawn(async move { drop(to.write_all(input.as_bytes()).await) });
            }
            let ended = tokio::select! {
                ended = git.wait() => Some(ended),
                () = async { match limit { Some(limit) => tokio::time::sleep(limit).await, None => std::future::pending().await } } => None,
                _ = gone => None,
            };
            let (timed_out, ended) = match ended {
                Some(ended) => (false, ended),
                None => {
                    end(&mut git);
                    (true, git.wait().await)
                }
            };
            drop(held);
            let code = ended.map_err(|error| format!("git could not be waited for: {error}"))?.code().unwrap_or(-1);
            let (wrote, said) = (wrote.await.unwrap_or_default(), said.await.unwrap_or_default());
            match code == crate::UNCONFINED && said.contains(crate::NOT_RUN) {
                true => Err(said.trim().to_string()),
                false => Ok(Ran { wrote, said, code, timed_out }),
            }
        });
        let ran = waited.await;
        drop(stay);
        ran.map_err(|error| format!("git's run was lost: {error}"))?
    }
}

/// Tell the launcher to end git. It ends once git has.
fn end(git: &mut tokio::process::Child) {
    #[cfg(target_os = "linux")]
    if let Some(launcher) = git.id() {
        let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(launcher as i32), nix::sys::signal::Signal::SIGTERM);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = git.start_kill();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_long_is_answered_by_its_ends() {
        let said = |text: &str| {
            let mut output = Output::default();
            output.take(text.as_bytes());
            output.said()
        };
        let whole = "x".repeat(HEAD + TAIL);
        assert_eq!((said("é"), said(&whole)), ("é".to_string(), whole.clone()));
        let cut = said(&format!("a{whole}z"));
        assert!(cut.starts_with('a') && cut.ends_with('z') && cut.contains("[... 2 bytes are not here"));
    }

    #[test]
    fn no_run_may_do_more_than_it_needs() {
        let clone = Path::new("/clone");
        let read = ordered(clone, May::Read, &["log"]);
        assert_eq!((read.write.len(), read.fetches, read.secret.len(), read.starts), (0, None, 0, false));
        let switch = ordered(clone, May::Switch, &["switch", "main"]);
        assert_eq!((switch.write, switch.fetches), (vec![clone.to_path_buf()], None));
        // What it signs in with is in no order.
        let fetch = ordered(clone, May::Fetch { port: 443, authorization: Some("Authorization: Basic c2VjcmV0"), new: false }, &["fetch"]);
        assert_eq!((fetch.fetches, fetch.secret.len()), (Some(443), 1));
        assert!(!serde_json::to_string(&fetch).expect("JSON").contains("c2VjcmV0"));
        let redirects = |order: &Order| order.environment.iter().any(|(_, value)| value == "initial");
        assert!(!redirects(&fetch) && redirects(&ordered(clone, May::Fetch { port: 443, authorization: None, new: true }, &["fetch"])));
    }
}

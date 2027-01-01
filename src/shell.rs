//! The shell an agent explores the files with.
//!
//! What it runs is not read or judged here: whatever it says, it is held by
//! what the kernel lets it do, which is to read the clone. See
//! [`confine`](crate::confine). It is bash, with the programs of
//! [`PROGRAMS`], and no other can be started.
//!
//! It is given no more than git is when it reads, but that it may start
//! processes, and is ended at the limit the agent states.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::confine::Order;
use crate::run::{May, Ran, ordered};

/// The longest a command may take, in seconds.
pub const LONGEST: u64 = 600;

/// Where what it is asked for by another name is: `sh`, which is bash, and
/// `awk`, which is gawk. The image's own are one program with much else in it.
const NAMED: &str = "/usr/local/lib/git-explorer";

/// Every program it may start. `coreutils` is `ls`, `cat`, `sort` and the
/// rest of them in one.
const PROGRAMS: [&str; 15] = ["bash", "coreutils", "find", "xargs", "grep", "sed", "gawk", "diff", "cmp", "diff3", "sdiff", "file", "jq", "tree", "git"];

/// What it runs a command by: its errors go where its output does, in the
/// order they come.
const RUN: &str = "exec 2>&1; eval \"$1\"";

/// The limit a call states, in seconds.
pub fn limit(seconds: u64) -> Result<Duration, String> {
    match (1..=LONGEST).contains(&seconds) {
        true => Ok(Duration::from_secs(seconds)),
        false => Err(format!("`timeout_seconds` is from 1 to {LONGEST}, and {seconds} is not")),
    }
}

/// The program `name`, where the image has it.
fn program(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin"].iter().find_map(|folder| std::fs::canonicalize(Path::new(folder).join(name)).ok())
}

/// The order bash is run by on `command`, in the clone at `clone`.
pub fn order(clone: &Path, command: &str) -> Result<Order, String> {
    if command.contains('\0') {
        return Err("`command` holds a null character, which a shell cannot be given".to_string());
    }
    let reads = ordered(clone, May::Read, &[]);
    let mut environment = reads.environment;
    environment.push(("PATH".to_string(), format!("{NAMED}:/usr/bin:/bin")));
    Ok(Order {
        program: program("bash").ok_or("there is no bash")?,
        arguments: ["--noprofile", "--norc", "-c", RUN, "bash", command].map(str::to_string).to_vec(),
        environment,
        read: reads.read.into_iter().chain(["/usr/share/misc", "/usr/share/awk"].map(PathBuf::from).into_iter().filter(|path| path.exists())).collect(),
        execute: reads.execute.into_iter().chain(PROGRAMS.iter().filter_map(|name| program(name))).collect(),
        starts: true,
        ..reads
    })
}

/// What a run came to, as an agent reads it. An exit code that is not 0 is no
/// failure of the tool's: a `grep` that finds nothing has one.
pub fn said(ran: &Ran, limit: Duration) -> Result<String, String> {
    let wrote = ran.shown();
    let with = |note: String| if wrote.is_empty() { note } else { format!("{wrote}\n[{note}]") };
    match ran.code {
        _ if ran.timed_out => Err(with(format!("It reached its time limit, {} seconds, and was ended.", limit.as_secs()))),
        0 if wrote.is_empty() => Ok("It wrote nothing.".to_string()),
        0 => Ok(wrote),
        137 => Err(with("It was killed, as happens where the tool runs out of memory.".to_string())),
        code => Ok(with(format!("The exit code is {code}."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_came_to_is_said() {
        let ran = |wrote: &str, code: i32, timed_out: bool| said(&Ran { wrote: wrote.to_string(), said: String::new(), code, timed_out }, Duration::from_secs(5));
        assert_eq!(ran("one\n", 0, false), Ok("one".to_string()));
        assert_eq!(ran("", 1, false), Ok("The exit code is 1.".to_string()));
        assert_eq!(ran("one\n", 2, false), Ok("one\n[The exit code is 2.]".to_string()));
        assert!(ran("one\n", 143, true).is_err_and(|why| why.starts_with("one\n") && why.contains("5 seconds")));
        assert!(limit(0).is_err() && limit(LONGEST).is_ok() && limit(LONGEST + 1).is_err());
    }
}

//! What an agent may have git do.
//!
//! An agent states git's arguments as a list, and no shell reads them. The
//! first is the command:
//!
//! - One of [`READS`] is run as it was given, where nothing can be changed:
//!   what would change something is refused by the kernel, whatever option
//!   asks for it.
//! - `switch` and `checkout` go to a branch, a tag or a commit, and take
//!   nothing else: the files are changed to be that one's, and never
//!   otherwise.
//! - Any other is refused, and so is an option before the command, which is
//!   how git is set up to run another program.

/// The commands that read.
pub const READS: [&str; 30] = [
    "annotate", "blame", "branch", "cat-file", "cherry", "count-objects", "describe", "diff", "diff-index", "diff-tree", "for-each-ref", "grep", "log", "ls-files", "ls-tree", "merge-base", "name-rev", "range-diff", "reflog", "remote", "rev-list",
    "rev-parse", "shortlog", "show", "show-branch", "show-ref", "status", "tag", "var", "whatchanged",
];

/// What was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// To read.
    Read,
    /// To go to a branch, a tag or a commit: git's arguments for it.
    Switch(Vec<String>),
}

/// What `arguments` ask.
pub fn asked(arguments: &[String]) -> Result<Command, String> {
    if arguments.iter().any(|argument| argument.contains('\0')) {
        return Err("an argument holds a null character, which git cannot be given".to_string());
    }
    let (command, rest) = arguments.split_first().ok_or("`arguments` is empty: give a command, as [\"log\", \"--oneline\", \"-20\"]")?;
    match command.as_str() {
        "switch" | "checkout" => switch(command, rest).map(Command::Switch),
        "git" => Err("leave `git` out: the first argument is the command, as `log`".to_string()),
        command if READS.contains(&command) => Ok(Command::Read),
        "clone" | "fetch" | "pull" => Err(format!("`{command}` is not run here: use the `{}` tool", if command == "clone" { "clone_repository" } else { "fetch_repository" })),
        option if option.starts_with('-') => Err(format!("the first argument is a command, and {option:?} is an option")),
        other => Err(format!("`{other}` is not run here. What is: switch, checkout, {}", READS.join(", "))),
    }
}

/// A `switch` or a `checkout`.
fn switch(command: &str, rest: &[String]) -> Result<Vec<String>, String> {
    let (mut detach, mut target) = (false, None);
    for (number, argument) in rest.iter().enumerate() {
        match argument.as_str() {
            "--detach" | "-d" => detach = true,
            "--" if number + 1 == rest.len() => {}
            option if option.len() > 1 && option.starts_with('-') || option.is_empty() => return Err(only(command)),
            to if target.is_none() => target = Some(to),
            _ => return Err(only(command)),
        }
    }
    let target = target.ok_or_else(|| only(command))?;
    // What was left behind by nothing but git is not kept.
    let mut asked = vec![command.to_string(), "--force".to_string()];
    asked.extend(detach.then(|| "--detach".to_string()));
    asked.push(target.to_string());
    if command == "checkout" {
        // A branch, and not a file of that name.
        asked.push("--".to_string());
    }
    Ok(asked)
}

fn only(command: &str) -> String {
    format!("`{command}` takes one branch, tag or commit here, and `--detach`: nothing in the clone is changed otherwise")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(arguments: &[&str]) -> Vec<String> {
        arguments.iter().map(|argument| argument.to_string()).collect()
    }

    #[test]
    fn what_reads_is_run_and_the_rest_is_refused() {
        assert_eq!(asked(&list(&["log", "--oneline", "; rm -rf /"])), Ok(Command::Read));
        for wrong in [&[][..], &["-c", "alias.x=!sh", "x"], &["--exec-path=/tmp", "log"], &["commit"], &["push"], &["config", "--list"], &["bisect"], &["clone"], &["fetch"], &["git", "log"], &["LOG"], &["/bin/sh"], &["log", "a\0b"]] {
            assert!(asked(&list(wrong)).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_switch_goes_somewhere_and_does_nothing_else() {
        assert_eq!(asked(&list(&["switch", "main"])), Ok(Command::Switch(list(&["switch", "--force", "main"]))));
        assert_eq!(asked(&list(&["switch", "-"])), Ok(Command::Switch(list(&["switch", "--force", "-"]))));
        assert_eq!(asked(&list(&["checkout", "--detach", "v1", "--"])), Ok(Command::Switch(list(&["checkout", "--force", "--detach", "v1", "--"]))));
        for wrong in [&["switch"][..], &["switch", "-c", "new"], &["checkout", "-b", "new"], &["checkout", "main", "file"], &["checkout", "--", "file"], &["checkout", "--orphan", "x"], &["checkout", "-p"], &["switch", ""]] {
            assert!(asked(&list(wrong)).is_err(), "{wrong:?}");
        }
    }
}

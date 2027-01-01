//! The one clone.
//!
//! The rules:
//!
//! 1. **There is one.** Another takes its place, once it is whole: where
//!    it could not be cloned, the one before is there still.
//! 2. **Where it is, is kept, and its files are not**: see
//!    [`store`](crate::store). The first use in a container that has no
//!    clone makes it again, and goes back to the branch and the commit it
//!    was at. Where that cannot be, it is said.
//! 3. **What is cut short is made again.** A clone is not used while a run
//!    that changes it has not ended by itself, so a run that was ended part
//!    way leaves a clone that is not there, and rule 2 follows.
//! 4. **A branch is what the remote has.** Nothing is committed here, so a
//!    branch has nothing of its own: fetching moves the one it is on to the
//!    remote's, and forgets the others, which git makes again from the
//!    remote's when they are switched to.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use tokio::sync::{Mutex, MutexGuard};
use url::Url;

use crate::command::{self, Command};
use crate::run::{ACCOUNT, May, Ran, Runner};
use crate::store::{Credentials, Place, Store};

/// Where clones are: `now`, and the `next` while it is made.
const ROOT: &str = "/repository";

/// The clone, and what it is worked on with.
pub struct Clone {
    root: PathBuf,
    store: Store,
    runner: Runner,
    /// Where it is, while it is there and whole: rules 2 and 3.
    here: Mutex<Option<Place>>,
}

impl Default for Clone {
    fn default() -> Clone {
        Clone { root: PathBuf::from(ROOT), store: Store::default(), runner: Runner::default(), here: Mutex::default() }
    }
}

/// The address of a repository, as it is kept: `https` alone, and with
/// nothing in it to sign in with.
fn address(url: &str) -> Result<Url, String> {
    let read = Url::parse(url.trim()).map_err(|error| format!("`url` is not an address: {error}. It is as https://github.com/owner/name"))?;
    if read.scheme() != "https" || read.host_str().is_none_or(str::is_empty) {
        return Err("`url` is an https address, as https://github.com/owner/name".to_string());
    }
    if !read.username().is_empty() || read.password().is_some() {
        return Err("`url` has a name or a password in it: give them as `credentials`".to_string());
    }
    if read.query().is_some() || read.fragment().is_some() {
        return Err("`url` has more than a repository's address in it: leave out what follows `?` or `#`".to_string());
    }
    Ok(read)
}

/// The header that says who fetches.
fn authorization(credentials: &Credentials) -> String {
    format!("Authorization: Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", credentials.username, credentials.password)))
}

/// Remove the folder `path`, if it is there.
async fn removed(path: &Path) -> Result<(), String> {
    match tokio::fs::remove_dir_all(path).await {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("an earlier clone could not be removed: {error}")),
        _ => Ok(()),
    }
}

/// Give `path` to the account git runs as.
fn given(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    std::os::unix::fs::chown(path, Some(ACCOUNT), Some(ACCOUNT))?;
    let _ = (path, ACCOUNT);
    Ok(())
}

impl Clone {
    /// One beside others, for a test.
    #[cfg(all(test, target_os = "linux"))]
    fn at(root: PathBuf, database: String) -> Clone {
        Clone { root, store: Store::at(database), ..Clone::default() }
    }

    fn now(&self) -> PathBuf {
        self.root.join("now")
    }

    fn next(&self) -> PathBuf {
        self.root.join("next")
    }

    /// Fetch into the clone at `path`, from and as `place` says.
    async fn fetching(&self, path: &Path, place: &Place, arguments: &[&str]) -> Result<Ran, String> {
        let port = address(&place.url)?.port_or_known_default().unwrap_or(443);
        let authorization = place.credentials.as_ref().map(authorization);
        self.runner.git(path, May::Fetch { port, authorization: authorization.as_deref() }, arguments).await
    }

    /// Clone `place` as the next, with the files of its default branch where
    /// `files`.
    async fn cloned(&self, place: &Place, files: bool) -> Result<(), String> {
        let next = self.next();
        // What is removed is used by nothing.
        self.runner.idle().await;
        removed(&next).await?;
        tokio::fs::create_dir_all(&next).await.and_then(|()| given(&next)).map_err(|error| format!("there is nowhere to clone to: {error}"))?;
        let mut arguments = vec!["clone", "--quiet", "--no-recurse-submodules"];
        arguments.extend((!files).then_some("--no-checkout"));
        arguments.extend(["--", &place.url, "."]);
        let ran = self.fetching(&next, place, &arguments).await;
        let done = ran.and_then(|ran| match ran.code {
            0 => Ok(()),
            _ => Err(ran.why()),
        });
        if let Err(why) = done {
            let _ = removed(&next).await;
            let hint = match &place.credentials {
                // It is asked who it is, and there is no one to ask.
                None if why.contains("could not read Username") => "\nIt is not there, or it is private: give `credentials` that may read it.",
                Some(_) if why.contains("unable to update url base from redirection") || why.contains("error: 30") => "\nIt has moved: with `credentials`, give the address it is at now.",
                _ => "",
            };
            return Err(format!("{} could not be cloned: {why}{hint}", place.url));
        }
        Ok(())
    }

    /// Make the next the clone there is.
    async fn replaced(&self) -> Result<(), String> {
        removed(&self.now()).await?;
        tokio::fs::rename(self.next(), self.now()).await.map_err(|error| format!("the new clone could not take its place: {error}"))
    }

    /// The branch and the commit the clone at `path` is at.
    async fn stood(&self, path: &Path, place: Place) -> Result<Place, String> {
        let branch = self.runner.git(path, May::Read, &["symbolic-ref", "--quiet", "--short", "HEAD"]).await?;
        let commit = self.runner.git(path, May::Read, &["rev-parse", "--quiet", "--verify", "HEAD"]).await?;
        Ok(Place { branch: branch.done().ok().filter(|name| !name.is_empty()), commit: commit.done().ok().filter(|name| !name.is_empty()), ..place })
    }

    /// Where it is, as an agent is told.
    async fn told(&self, path: &Path, place: &Place) -> Result<String, String> {
        let on = match &place.branch {
            Some(branch) => format!("on the branch {branch}"),
            None => "on no branch".to_string(),
        };
        Ok(match &place.commit {
            None => format!("It is {on}, which has no commits."),
            Some(_) => format!("It is {on}, at {}", self.runner.git(path, May::Read, &["log", "-1", "--format=%h (%cs) %s"]).await?.done()?),
        })
    }

    /// Go back to where `place` says in the clone at `path`, and answer what
    /// could not be as it was: rule 2.
    async fn returned(&self, path: &Path, place: &Place) -> Result<Option<String>, String> {
        let switch = async |arguments: &[&str]| Ok::<_, String>(self.runner.git(path, May::Switch, arguments).await?.code == 0);
        let commit = place.commit.as_deref();
        // Its commit, where no branch has it any more.
        if let Some(commit) = commit
            && self.runner.git(path, May::Read, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).await?.code != 0
        {
            self.fetching(path, place, &["fetch", "--quiet", "--no-tags", "origin", commit]).await?;
        }
        if let Some(branch) = &place.branch
            && switch(&["checkout", "--quiet", "--force", branch, "--"]).await?
        {
            return Ok(match commit {
                Some(commit) if !switch(&["reset", "--quiet", "--hard", commit]).await? => Some(format!("The commit it was at, {commit}, is no longer there: it is at the branch's last.")),
                _ => None,
            });
        }
        if let Some(commit) = commit
            && switch(&["checkout", "--quiet", "--force", "--detach", commit, "--"]).await?
        {
            return Ok(place.branch.as_ref().map(|branch| format!("The branch it was on, {branch}, is no longer there: it is at the commit alone.")));
        }
        // An empty repository has nothing to go to, as before.
        let default = self.runner.git(path, May::Switch, &["reset", "--quiet", "--hard"]).await?;
        Ok(match (commit, default.code) {
            (None, _) => None,
            _ => Some("Neither the branch nor the commit it was at is there any more: it is at the default branch.".to_string()),
        })
    }

    /// The clone, which is there: rule 2. With it, what changed where it had
    /// to be made again.
    async fn ready(&self) -> Result<(MutexGuard<'_, Option<Place>>, Place, Option<String>), String> {
        let mut here = self.here.lock().await;
        if let Some(place) = here.clone() {
            return Ok((here, place, None));
        }
        let place = self.store.place().await?.ok_or("there is no repository yet: clone one with `clone_repository`")?;
        self.cloned(&place, false).await.map_err(|why| format!("the repository is cloned again when the tool starts, and was not: {why}"))?;
        let changed = self.returned(&self.next(), &place).await?;
        let place = self.stood(&self.next(), place).await?;
        self.replaced().await?;
        self.store.keep(&place).await?;
        *here = Some(place.clone());
        Ok((here, place, changed))
    }

    /// Clone the repository at `url` in place of the one there is: rule 1.
    pub async fn clone(&self, url: &str, credentials: Option<Credentials>) -> Result<String, String> {
        let place = Place { url: address(url)?.to_string(), credentials, ..Place::default() };
        let mut here = self.here.lock().await;
        self.cloned(&place, true).await?;
        let place = self.stood(&self.next(), place).await?;
        let told = self.told(&self.next(), &place).await?;
        // Kept first: where it then cannot take its place, it is cloned again.
        self.store.keep(&place).await?;
        *here = None;
        self.replaced().await?;
        *here = Some(place.clone());
        Ok(format!("{} is cloned. {told}", place.url))
    }

    /// Fetch what the remote has now: rule 4.
    pub async fn fetch(&self) -> Result<String, String> {
        let (mut here, place, changed) = self.ready().await?;
        let now = self.now();
        // Rule 3.
        *here = None;
        let ran = self.fetching(&now, &place, &["fetch", "--prune", "--tags", "--force", "--no-recurse-submodules", "origin"]).await?;
        if ran.code != 0 {
            // It ended by itself, and left what was there.
            *here = Some(place);
            return Err(format!("nothing was fetched: {}", ran.why()));
        }
        let mut notes: Vec<String> = changed.into_iter().collect();
        if let Some(branch) = &place.branch {
            let theirs = format!("refs/remotes/origin/{branch}");
            match self.runner.git(&now, May::Read, &["rev-parse", "--quiet", "--verify", &theirs]).await?.code {
                0 => drop(self.runner.git(&now, May::Switch, &["reset", "--quiet", "--hard", &theirs]).await?.done()?),
                _ if place.commit.is_some() => notes.push(format!("The remote has no branch {branch} any more.")),
                _ => {}
            }
        }
        let branches = self.runner.git(&now, May::Read, &["for-each-ref", "--format=%(refname)", "refs/heads"]).await?.done()?;
        for other in branches.lines().filter(|name| Some(*name) != place.branch.as_ref().map(|branch| format!("refs/heads/{branch}")).as_deref()) {
            self.runner.git(&now, May::Switch, &["branch", "--quiet", "-D", "--", other.trim_start_matches("refs/heads/")]).await?.done()?;
        }
        let place = self.stood(&now, place).await?;
        self.store.keep(&place).await?;
        let told = self.told(&now, &place).await?;
        *here = Some(place);
        let fetched = match ran.shown() {
            nothing if nothing.is_empty() => "There was nothing new.".to_string(),
            fetched => fetched,
        };
        Ok([vec![fetched], notes, vec![told]].concat().join("\n"))
    }

    /// Run git on `arguments`: see [`command`].
    pub async fn git(&self, arguments: &[String]) -> Result<String, String> {
        let asked = command::asked(arguments)?;
        let (mut here, place, changed) = self.ready().await?;
        let note = |said: String| match &changed {
            Some(changed) => format!("[The repository was cloned again. {changed}]\n{said}"),
            None => said,
        };
        let now = self.now();
        let ran = match asked {
            Command::Read => {
                let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
                self.runner.git(&now, May::Read, &arguments).await?
            }
            Command::Switch(arguments) => {
                let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
                // Rule 3.
                *here = None;
                let ran = self.runner.git(&now, May::Switch, &arguments).await?;
                let place = self.stood(&now, place).await?;
                self.store.keep(&place).await?;
                *here = Some(place);
                ran
            }
        };
        match (ran.code, ran.shown()) {
            (0, said) if said.is_empty() => Ok(note("git wrote nothing.".to_string())),
            (0, said) => Ok(note(said)),
            // A `grep` that finds nothing, and a `diff` that finds something.
            (1, said) if ran.said.trim().is_empty() => Ok(note(if said.is_empty() { "git found nothing.".to_string() } else { said })),
            _ => Err(note(ran.why())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_https_and_signs_no_one_in() {
        assert_eq!(address(" https://GitHub.com/owner/name.git ").expect("an address").as_str(), "https://github.com/owner/name.git");
        for wrong in ["", "owner/name", "http://github.com/a/b", "git@github.com:a/b", "ssh://github.com/a/b", "file:///etc", "ext::sh -c id", "https://", "https://me:pass@github.com/a/b", "https://me@github.com/a/b", "https://github.com/a/b?x=1", "https://github.com/a/b#x", "--upload-pack=id"] {
            assert!(address(wrong).is_err(), "{wrong}");
        }
        assert_eq!(authorization(&Credentials { username: "me".into(), password: "secret".into() }), "Authorization: Basic bWU6c2VjcmV0");
    }
}

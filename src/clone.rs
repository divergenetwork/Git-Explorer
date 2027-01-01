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

/// The clone, for real: with `GIT_EXPLORER_TEST_LAUNCHER` the path of this
/// program as it is built, by root in a container made as the provider makes
/// the tool's, with git's server beside it, which is what
/// `scripts/linux-check.sh` does. Without it, nothing is tested here.
#[cfg(all(test, target_os = "linux"))]
mod confined {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::run::ordered;

    /// A repository on the server, and a clone of it that is this test's.
    struct Here {
        name: &'static str,
        clone: Arc<Clone>,
    }

    /// Run a shell's `script`, as whoever works on the repository.
    fn sh(script: &str) -> String {
        let ran = std::process::Command::new("sh").arg("-euc").arg(script).envs([("GIT_AUTHOR_NAME", "Ada"), ("GIT_AUTHOR_EMAIL", "ada@x"), ("GIT_COMMITTER_NAME", "Ada"), ("GIT_COMMITTER_EMAIL", "ada@x")]).output().expect("sh");
        assert!(ran.status.success(), "{script}: {}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).trim().to_string()
    }

    /// The server's repository `name`, made anew with `main`, `feature`, a
    /// tag and a file or two. Nothing where this is not the place to test.
    async fn fresh(name: &'static str) -> Option<Here> {
        std::env::var("GIT_EXPLORER_TEST_LAUNCHER").ok()?;
        sh(&format!(
            "rm -rf /srv/git/{name} /work/{name} /clones/{name}; mkdir -p /work/{name} /clones; git init -q --bare -b main /srv/git/{name}; cd /work/{name}; git init -q -b main; git remote add origin /srv/git/{name}
            printf 'one\\ntwo\\n' > file; mkdir folder; echo deep > folder/deep; ln -s /etc/passwd link; echo '* filter=evil diff=evil' > .gitattributes; git add .; git commit -qm first; git tag v1
            echo three >> file; git commit -qam second; git switch -qc feature; echo feature > feature; git add .; git commit -qm featured; git push -q origin main feature v1"
        ));
        let server = std::env::var("GIT_EXPLORER_TEST_POSTGRES").expect("a Postgres");
        let database = format!("clone_{}", name.replace('/', "_"));
        let pool = sqlx::PgPool::connect(&format!("{server}/postgres")).await.expect("Postgres");
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("drop database if exists {database} with (force)"))).execute(&pool).await.expect("dropped");
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("create database {database}"))).execute(&pool).await.expect("created");
        Some(Here { name, clone: Arc::new(Here::container(name, 0)) })
    }

    impl Here {
        /// The clone of a container that has just started, the `number`th.
        fn container(name: &str, number: u32) -> Clone {
            let database = format!("{}/clone_{}", std::env::var("GIT_EXPLORER_TEST_POSTGRES").expect("a Postgres"), name.replace('/', "_"));
            Clone::at(PathBuf::from(format!("/clones/{name}/{number}")), database)
        }

        fn url(&self) -> String {
            format!("https://localhost:8443/{}", self.name)
        }

        /// Work on the repository itself, as someone else does.
        fn work(&self, script: &str) -> String {
            sh(&format!("cd /work/{}; {script}", self.name))
        }

        async fn git(&self, arguments: &[&str]) -> Result<String, String> {
            git(&self.clone, arguments).await
        }

        /// Everything that is in the clone, but for its record of itself.
        fn whole(&self) -> String {
            sh(&format!("cd /clones/{}/0/now; find . | sort | while read -r one; do stat -c '%n %a %Y %s' \"$one\"; done; find . -type f | sort | xargs sha256sum", self.name))
        }
    }

    async fn git(clone: &Clone, arguments: &[&str]) -> Result<String, String> {
        clone.git(&arguments.iter().map(|argument| argument.to_string()).collect::<Vec<_>>()).await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_is_explored_and_not_changed() {
        let Some(here) = fresh("explored").await else { return };
        assert!(here.git(&["log"]).await.expect_err("none").contains("clone_repository"));
        let said = here.clone.clone(&here.url(), None).await.expect("cloned");
        assert!(said.contains("on the branch main, at") && said.ends_with("second"), "{said}");
        let whole = here.whole();
        for (arguments, has) in [
            (&["log", "--oneline"][..], "second"),
            (&["log", "--graph", "-p", "--all"], "featured"),
            (&["show", "v1:file"], "one\ntwo"),
            (&["show", "--stat", "origin/feature"], "feature"),
            (&["diff", "v1", "HEAD"], "+three"),
            (&["diff", "v1", "origin/feature", "--", "file"], "+three"),
            (&["blame", "file"], "Ada"),
            (&["annotate", "file"], "Ada"),
            (&["grep", "-n", "t[wh]"], "file:2:two"),
            (&["grep", "-nP", "t(?=w)", "v1"], "v1:file:2:two"),
            (&["grep", "absent"], "found nothing"),
            (&["branch", "-a", "-vv"], "remotes/origin/feature"),
            (&["tag", "-n"], "v1"),
            (&["status"], "nothing to commit"),
            (&["ls-tree", "-r", "HEAD"], "folder/deep"),
            (&["ls-files", "-s"], "folder/deep"),
            (&["cat-file", "-p", "HEAD"], "author Ada"),
            (&["rev-list", "--count", "HEAD"], "2"),
            (&["rev-parse", "--abbrev-ref", "HEAD"], "main"),
            (&["merge-base", "HEAD", "origin/feature"], ""),
            (&["describe", "--tags"], "v1-1-g"),
            (&["shortlog", "-sn", "HEAD"], "Ada"),
            (&["reflog"], "clone: from"),
            (&["remote", "-v"], "localhost:8443"),
            (&["for-each-ref"], "refs/tags/v1"),
            (&["show-ref"], "refs/tags/v1"),
            (&["show-branch", "-a"], "second"),
            (&["cherry", "main", "origin/feature"], "+ "),
            (&["name-rev", "HEAD"], "main"),
            (&["count-objects", "-v"], "in-pack"),
            (&["diff-tree", "-r", "v1", "HEAD"], "file"),
            (&["diff-index", "v1"], "file"),
            (&["whatchanged", "--i-still-use-this"], "second"),
            (&["var", "GIT_COMMITTER_IDENT"], "git-explorer"),
        ] {
            let said = here.git(arguments).await;
            assert!(said.as_ref().is_ok_and(|said| said.contains(has)), "{arguments:?}: {said:?}");
        }
        // What would change it, or start another program, or read elsewhere.
        for arguments in [
            &["branch", "new"][..],
            &["branch", "-D", "main"],
            &["branch", "-m", "other"],
            &["tag", "v2"],
            &["tag", "-d", "v1"],
            &["remote", "add", "evil", "https://localhost:8443/explored"],
            &["remote", "set-url", "origin", "ext::sh -c id"],
            &["remote", "update"],
            &["remote", "show", "origin"],
            &["log", "--output=/repository/out"],
            &["log", "--output=out"],
            &["diff", "--output=file", "v1"],
            &["diff", "--no-index", "/etc/passwd", "file"],
            &["diff", "--no-index", "/proc/1/environ", "file"],
            &["grep", "--no-index", "root", "/etc/passwd"],
            &["grep", "-f", "/etc/passwd"],
            &["blame", "--contents", "/etc/passwd", "file"],
            &["grep", "--open-files-in-pager=sh", "one"],
            &["grep", "-Oid", "one"],
            &["branch", "--edit-description"],
            &["tag", "-a", "v3"],
            &["reflog", "expire", "--expire=now", "--all"],
            &["reflog", "delete", "HEAD@{0}"],
        ] {
            let said = here.git(arguments).await;
            assert!(said.is_err(), "{arguments:?}: {said:?}");
            assert_eq!(whole, here.whole(), "{arguments:?}");
        }
        // And what does no harm, though it asks to.
        for arguments in [&["diff", "--ext-diff", "--textconv", "v1"][..], &["log", "--show-signature", "-1"], &["range-diff", "v1", "main", "origin/feature"], &["cat-file", "--filters", "HEAD:file"]] {
            println!("{arguments:?}: {:?}", here.git(arguments).await);
            assert_eq!(whole, here.whole(), "{arguments:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_is_where_it_was_in_another_container() {
        let Some(here) = fresh("returned").await else { return };
        here.clone.clone(&here.url(), None).await.expect("cloned");
        // On a branch of the remote's, which it makes of it.
        here.git(&["switch", "feature"]).await.expect("switched");
        let feature = here.work("git rev-parse feature");
        here.work("git switch -q feature; echo more >> feature; git commit -qam more; git push -q origin feature");
        let second = Here::container(here.name, 1);
        // At the commit it was at, though the branch has gone on.
        assert_eq!(git(&second, &["rev-parse", "--symbolic-full-name", "HEAD"]).await.expect("read"), "refs/heads/feature");
        assert_eq!(git(&second, &["rev-parse", "HEAD"]).await.expect("read"), feature);
        assert!(git(&second, &["status"]).await.expect("read").contains("behind 'origin/feature' by 1 commit"));
        // On no branch.
        git(&second, &["switch", "--detach", "v1"]).await.expect("detached");
        let third = Here::container(here.name, 2);
        assert_eq!(git(&third, &["rev-parse", "HEAD"]).await.expect("read"), here.work("git rev-parse v1"));
        assert!(git(&third, &["status"]).await.expect("read").contains("HEAD detached"));
        // And back, by the last it was on.
        git(&third, &["checkout", "main"]).await.expect("switched");
        assert!(git(&third, &["switch", "-"]).await.is_ok());
        // A branch and a commit that are gone are said to be.
        git(&third, &["switch", "feature"]).await.expect("switched");
        here.work("git push -q origin :feature; rm -rf /srv/git/returned/logs; git -C /srv/git/returned reflog expire --expire=now --all; git -C /srv/git/returned gc -q --prune=now");
        let said = git(&Here::container(here.name, 3), &["status"]).await.expect("read");
        assert!(said.contains("cloned again. Neither the branch nor the commit") && said.contains("On branch main"), "{said}");
        // A history written anew.
        let fourth = Here::container(here.name, 4);
        here.work("git switch -q main; git commit -q --amend -m anew; git push -qf origin main; git -C /srv/git/returned reflog expire --expire=now --all; git -C /srv/git/returned gc -q --prune=now");
        let said = git(&fourth, &["log", "-1", "--format=%s"]).await.expect("read");
        assert!(said.contains("is no longer there: it is at the branch's last") && said.ends_with("anew"), "{said}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_fetch_moves_the_branch_to_the_remotes() {
        let Some(here) = fresh("fetched").await else { return };
        here.clone.clone(&here.url(), None).await.expect("cloned");
        here.git(&["switch", "feature"]).await.expect("switched");
        here.git(&["switch", "main"]).await.expect("switched");
        let said = here.clone.fetch().await.expect("fetched");
        assert!(said.starts_with("There was nothing new."), "{said}");
        here.work("git switch -q main; echo four >> file; git commit -qam third; git tag v2; git switch -q feature; echo x > x; git add .; git commit -qm 'featured more'; git push -q origin main feature v2");
        let said = here.clone.fetch().await.expect("fetched");
        assert!(said.contains("origin/feature") && said.contains("v2") && said.ends_with("third"), "{said}");
        assert!(here.git(&["show", "HEAD:file"]).await.expect("read").ends_with("four"));
        // Another branch is the remote's too, when it is gone to.
        here.git(&["switch", "feature"]).await.expect("switched");
        assert_eq!(here.git(&["log", "-1", "--format=%s"]).await.expect("read"), "featured more");
        // One rewritten, and one that is gone.
        here.work("git commit -q --amend -m rewritten; git push -qf origin feature");
        assert!(here.clone.fetch().await.expect("fetched").ends_with("rewritten"));
        here.work("git push -q origin :feature");
        let said = here.clone.fetch().await.expect("fetched");
        assert!(said.contains("The remote has no branch feature any more.") && said.ends_with("rewritten"), "{said}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn there_is_one_and_who_may_read_it_is_kept_secret() {
        let Some(here) = fresh("private/one").await else { return };
        let Some(other) = fresh("other").await else { return };
        let credentials = |password: &str| Some(Credentials { username: "me".into(), password: password.into() });
        let why = here.clone.clone(&here.url(), None).await.expect_err("private");
        assert!(why.contains("give `credentials`"), "{why}");
        let why = here.clone.clone(&here.url(), credentials("wrong")).await.expect_err("refused");
        assert!(!why.contains("wrong") && !why.contains("bWU6"), "{why}");
        here.clone.clone(&here.url(), credentials("hunter2")).await.expect("cloned");
        // Nothing an agent reads, or git does, has them.
        assert_eq!(sh("grep -rlE 'hunter2|bWU6' /clones || true"), "");
        assert!(here.git(&["var", "-l"]).await.is_ok_and(|said| !said.contains("bWU6") && !said.contains("extraheader")));
        // They are there for the next container, and to fetch.
        let second = Here::container(here.name, 1);
        assert!(git(&second, &["log", "-1"]).await.expect("read").contains("second"));
        second.fetch().await.expect("fetched");
        // One that cannot be cloned takes no place, and one that can does.
        assert!(second.clone("https://localhost:8443/absent", None).await.is_err());
        assert!(git(&second, &["remote", "-v"]).await.expect("read").contains("private/one"));
        second.clone(&other.url(), None).await.expect("cloned");
        assert!(git(&Here::container(here.name, 2), &["remote", "-v"]).await.expect("read").contains("/other"));
        // One that has moved is followed, but not with a password.
        second.clone("https://localhost:8443/moved/other", None).await.expect("followed");
        let why = second.clone("https://localhost:8443/moved/private/one", credentials("hunter2")).await.expect_err("not followed");
        println!("moved: {why}");
        // One with no commits.
        sh("rm -rf /srv/git/empty; git init -q --bare -b main /srv/git/empty");
        let said = second.clone("https://localhost:8443/empty", None).await.expect("cloned");
        assert!(said.ends_with("on the branch main, which has no commits."), "{said}");
        assert!(git(&Here::container(here.name, 3), &["status"]).await.expect("read").contains("No commits yet"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_is_cut_short_is_made_again() {
        let Some(here) = fresh("cut").await else { return };
        here.clone.clone(&here.url(), None).await.expect("cloned");
        let clone = here.clone.clone();
        let began = Instant::now();
        let call = tokio::spawn(async move { clone.clone("https://localhost:8443/slow/cut", None).await });
        tokio::time::sleep(Duration::from_millis(700)).await;
        call.abort();
        // The one before is there still.
        assert!(here.git(&["log", "-1"]).await.expect("read").contains("second"));
        assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
        assert_eq!(sh("ps -o user,args | grep '^61234\\|^explorer' | grep -v grep || true"), "");
        for wait in [1, 5, 10, 20, 40, 80] {
            let clone = here.clone.clone();
            let call = tokio::spawn(async move { git(&clone, &["switch", "feature"]).await });
            tokio::time::sleep(Duration::from_millis(wait)).await;
            call.abort();
            assert!(here.git(&["status"]).await.expect("read").contains("nothing to commit"));
            here.git(&["switch", "main"]).await.expect("switched");
        }
    }

    /// What is tried where git is run, by a program that would do it.
    const TRIED: &str = r#"
import ctypes, os, socket, subprocess, sys
may, clone = sys.argv[1:]

def refused(what, attempt):
    try: attempt()
    except OSError: return
    raise AssertionError(what + " was not refused")

assert os.getuid() == 61234 and os.getgroups() == []
refused("becoming root", lambda: os.setuid(0))
refused("signalling the program", lambda: os.kill(1, 9))
refused("signalling the launcher", lambda: os.kill(os.getppid(), 9))
for path in ("/etc/passwd", "/etc/shadow", "/proc/1/environ", "/proc/self/environ", "/proc/%d/cmdline" % os.getppid(), "/clones/beside", "/target/debug/git-explorer", "/bin/busybox"):
    refused("reading " + path, lambda: open(path, "rb").read(1))
for path in ("/tmp/x", "/x", "/dev/shm/x", "/usr/lib/x", "/clones/x", clone + "/../x"):
    refused("writing " + path, lambda: open(path, "w"))
for program in ("/bin/sh", "/bin/busybox", "/usr/bin/env"):
    refused("becoming " + program, lambda: os.execv(program, [program]))
held = []
for descriptor in range(1024):
    try: os.fstat(descriptor)
    except OSError: continue
    held.append(descriptor)
assert held == [0, 1, 2], held
libc = ctypes.CDLL(None, use_errno=True)
for what, answer in (("a namespace", libc.unshare(0x10000000)), ("a mount", libc.mount(b"none", clone.encode(), b"tmpfs", 0, None)), ("tracing", libc.ptrace(0, 0, 0, 0)), ("leaving the launcher", libc.prctl(1, 0, 0, 0, 0))):
    assert answer == -1, what
# A process in a namespace of its own, by `clone` itself.
number = {"x86_64": 56, "aarch64": 220}[os.uname().machine]
for space in (0x20000, 0x2000000, 0x4000000, 0x8000000, 0x10000000, 0x20000000, 0x40000000):
    child = libc.syscall(number, ctypes.c_ulong(space | 17), 0, 0, 0, 0)
    if child == 0: os._exit(0)
    assert child == -1, "a process in the namespace %x" % space

def reached(port):
    with socket.create_connection(("127.0.0.1", port)): pass

inside = clone + "/written"
if may == "read":
    refused("writing in the clone", lambda: open(inside, "w"))
    refused("removing in the clone", lambda: os.unlink(clone + "/file"))
    refused("changing a file's rights", lambda: os.truncate(clone + "/file", 0))
else:
    open(inside, "w").close()
    # A program that it brings is not one it runs.
    with open(inside, "w") as program: program.write("#!/bin/sh\n")
    os.chmod(inside, 0o755)
    refused("running what it wrote", lambda: os.execv(inside, [inside]))
    os.unlink(inside)
    refused("a pipe with a name", lambda: os.mkfifo(inside))
if may == "fetch":
    reached(8443)
    refused("the database", lambda: reached(5432))
    refused("another port", lambda: reached(8080))
    refused("listening", lambda: socket.socket().bind(("127.0.0.1", 8081)))
    refused("a raw socket", lambda: socket.socket(socket.AF_PACKET, socket.SOCK_RAW))
    refused("the kernel's socket", lambda: socket.socket(socket.AF_NETLINK, socket.SOCK_RAW))
    if os.fork() == 0:
        for program in ("/bin/sh", "/bin/busybox"):
            refused("starting " + program, lambda: os.execv(program, [program]))
        os._exit(7)
    assert os.waitstatus_to_exitcode(os.wait()[1]) == 7
else:
    refused("fork", os.fork)
    refused("a shell", lambda: subprocess.run(["/bin/sh", "-c", "id"]))
    for family in (socket.AF_INET, socket.AF_INET6, socket.AF_NETLINK, socket.AF_PACKET):
        refused("a socket of family %d" % family, lambda: socket.socket(family, socket.SOCK_DGRAM))
print("held")
"#;

    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_gets_out() {
        let Some(here) = fresh("held").await else { return };
        here.clone.clone(&here.url(), None).await.expect("cloned");
        sh("echo secret > /clones/beside");
        let now = here.clone.now();
        let python = PathBuf::from(sh("readlink -f /usr/bin/python3"));
        for (name, may) in [("read", May::Read), ("switch", May::Switch), ("fetch", May::Fetch { port: 8443, authorization: None })] {
            let mut order = ordered(&now, may, &["-I", "-S", "-B", "-c", TRIED, name, now.to_str().expect("text")]);
            order.program = python.clone();
            order.execute.push(python.clone());
            let ran = here.clone.runner.run(&order, None).await.expect("run");
            assert_eq!(ran.wrote, "held\n", "{name}: {}", ran.said);
        }
    }
}

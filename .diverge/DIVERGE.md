---
{
  "type": "tool",
  "name": "git-explorer",
  "description": "Lets an agent clone a git repository, public or private, and explore it with git and a shell, changing nothing.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "Git-Explorer takes no arguments.",
    "type": "object",
    "additionalProperties": false
  },
  "memory": 268435456,
  "disk": 2147483648,
  "mode": "lazy",
  "scope": "instance"
}
---
# Git-Explorer

Lets an agent clone a git repository, public or private, and explore it with git and a shell, without changing
anything.

## Setting it up

Create a tool template with this image and give it to an agent. Each agent has a clone of its own.

```json
{
  "type": "tool",
  "image": {
    "digest": "<this image's digest>",
    "references": [{"registry": "registry.diverge.network", "name": "diverge/git-explorer"}]
  },
  "extra_memory": 0,
  "extra_disk": 0,
  "authorizer": "none",
  "arguments": {}
}
```

- **`authorizer`** may be `"none"`: the tool asks nothing of your civilization.
- **`extra_disk`**, in bytes, is for a large repository. The tool has 2 GiB. It needs room for the repository's whole
  history and its files, and for twice that while one repository replaces another.
- **`extra_memory`**, in bytes, is for one with a very long history or very large files. The tool has 256 MiB.

## What the agent can do

| tool | |
|---|---|
| `clone_repository` | clones a repository from its `https` address, with a name and a password or token if it is private |
| `pull_repository` | gets what the remote has now |
| `git` | runs a git command that reads, such as `log`, `show`, `diff` or `blame`, and goes to a branch, a tag or a commit with `switch` or `checkout` |
| `shell` | runs a bash command on the files, such as `grep`, `find`, `sed`, `awk`, `sort`, `jq` or `tree`, for as long as the agent allows it, up to 10 minutes |

- **It has one repository at a time.** Cloning another replaces it.
- **It cannot commit, push, or change a file, a branch or a tag**, with either. The shell writes no file anywhere.
- **Submodules and Git LFS files are not fetched.** An LFS file shows as its pointer.

## What it is allowed to do

- It reaches the address the agent gives it, and nothing else of yours. To keep an agent from a private
  repository, do not give it credentials for one.
- The shell reads the repository and nothing else. It reaches no network, your civilization included, and installs
  nothing.

## What it keeps

- **The repository's address, the credentials the agent gave, and where the agent was**: what it has checked out,
  and every branch and tag as it last saw them. Give a token that can only read, and only what the agent needs.
  The credentials are kept as plain text in the tool's own database, until another repository is cloned or the
  tool is deleted. No tool shows them to the agent again.
- **Not the repository itself.** It is cloned again when the agent next uses it after the tool has stopped, so that
  first command takes as long as a clone. The agent is then exactly where it was, even if the remote has moved on.

## If it does not work

| what the agent sees | why | what to do |
|---|---|---|
| could not read Username | the repository is private, or is not there | give credentials, or correct the address |
| a clone with credentials fails on a redirect | the repository has moved, and credentials are not sent to another address | give the new address |
| no space left on device | the repository is larger than the disk | more `extra_disk`, in a new template |
| git or a command was killed | the tool ran out of memory | more `extra_memory`, in a new template |
| what it was on is no longer there | the branch or commit was removed from the remote while the tool was stopped | nothing: it is on the default branch |

## Source

[divergenetwork/Git-Explorer](https://github.com/divergenetwork/Git-Explorer)

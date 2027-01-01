# Git-Explorer

A [Diverge](https://diverge.network) tool that lets an agent clone a git
repository, public or private, and explore it with git, without changing
anything.

The agent has three tools: `clone_repository`, `pull_repository`, and
`git`, which runs the commands that read, and `switch` and `checkout`. It
has one repository at a time. When the tool has been stopped, the
repository is cloned again at its next use, with every branch, tag and
commit where it was. The [document](.diverge/DIVERGE.md) says how to set it
up.

What follows is for building and releasing the image.

## How it is built

| | |
|---|---|
| `src/repository.rs` | the one clone: made, pulled, and put back where it was |
| `src/command.rs` | what an agent may have git do |
| `src/run.rs`, `src/confine.rs` | git run, and what shuts it in: Landlock, seccomp and limits |
| `src/store.rs` | where the clone was, in the tool's own database |
| `src/mcp.rs` | the agent's tools |

`src/confine.rs` began as
[Sorcerer](https://github.com/divergenetwork/Sorcerer)'s.

```bash
cargo test
sh scripts/linux-check.sh                # every test, with git shut in for real: needs podman
podman build -f Containerfile .          # the image
```

[RELEASE.md](RELEASE.md) says how it is released.

MIT. © Objective Artificial Intelligence, Inc.

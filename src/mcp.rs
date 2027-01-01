//! The MCP server at `/mcp`: the tools its agent calls.

use std::sync::Arc;

use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::NAME;
use crate::repository::Repository;
use crate::{shell, store};

/// Every tool's name, in the order they are listed.
const NAMES: [&str; 4] = ["clone_repository", "pull_repository", "git", "shell"];

/// `clone_repository`'s parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Cloned {
    /// Its https address, as `https://github.com/owner/name`.
    url: String,
    /// Who to clone it as. Absent, it is public.
    #[serde(default)]
    credentials: Option<Credentials>,
}

/// Who a repository is cloned as.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Credentials {
    /// The account's name. For a GitHub token, any name.
    username: String,
    /// The password, or an access token.
    password: String,
}

/// `git`'s parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Git {
    /// The command and its arguments, each by itself, without `git`:
    /// `["log", "--oneline", "-20"]`.
    arguments: Vec<String>,
}

/// `shell`'s parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Shell {
    /// The command, as bash reads it.
    command: String,
    /// How long it may run, in seconds: 1 to 600.
    timeout_seconds: u64,
}

/// What a tool that takes nothing takes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// Every tool.
fn all() -> Vec<Tool> {
    vec![
        tool::<Cloned>(NAMES[0], "Clone a git repository, in place of the one there is. It is the one the other tools work on. The credentials are kept, to pull with, until another is cloned."),
        tool::<Nothing>(NAMES[1], "Get what the remote has now, and move your branches to it. Until then, nothing moves."),
        tool::<Git>(
            NAMES[2],
            "Run git on the repository. It can be read and not changed. `switch` and `checkout` go to one branch, tag or commit. Also run: annotate, blame, branch, cat-file, cherry, count-objects, describe, diff, diff-index, diff-tree, for-each-ref, grep, log, ls-files, ls-tree, merge-base, name-rev, reflog, remote, rev-list, rev-parse, shortlog, show, show-branch, show-ref, status, tag, var, whatchanged. No shell reads the arguments: there are no pipes, quotes or globs but git's own. Long output is cut in its middle.",
        ),
        tool::<Shell>(
            NAMES[3],
            "Run a bash command on the repository's files, from its top folder. It reads, and can write no file anywhere, not even a temporary one. There are bash, the coreutils, find, xargs, grep, sed, awk, diff, file, jq, tree and git, and no network. To go to another branch, tag or commit, use `git`. Long output is cut in its middle.",
        ),
    ]
}

/// A tool, its input schema the JSON Schema of its parameters.
fn tool<P: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    let schema = serde_json::to_value(schemars::schema_for!(P)).ok().and_then(|value| value.as_object().cloned()).unwrap_or_default();
    Tool::new(name, description, Arc::new(schema))
}

/// The call's arguments, read as the tool's parameters.
fn parameters<P: DeserializeOwned>(arguments: JsonObject) -> Result<P, String> {
    serde_json::from_value(Value::Object(arguments)).map_err(|error| format!("the parameters are not what this tool takes: {error}"))
}

/// Call the tool `name`.
async fn called(repository: &Repository, name: &str, arguments: JsonObject) -> Result<String, String> {
    match name {
        "clone_repository" => {
            let asked: Cloned = parameters(arguments)?;
            repository.replace(&asked.url, asked.credentials.map(|Credentials { username, password }| store::Credentials { username, password })).await
        }
        "pull_repository" => {
            let Nothing {} = parameters(arguments)?;
            repository.pull().await
        }
        "shell" => {
            let asked: Shell = parameters(arguments)?;
            repository.shell(&asked.command, shell::limit(asked.timeout_seconds)?).await
        }
        "git" => repository.git(&parameters::<Git>(arguments)?.arguments).await,
        _ => Err(format!("there is no tool named {name}")),
    }
}

/// The MCP server: one for each session the proxy opens, all sharing
/// the one clone.
#[derive(Clone)]
pub struct Server(pub Arc<Repository>);

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(Implementation::new(NAME, env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(all()))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if !NAMES.contains(&request.name.as_ref()) {
            return Err(ErrorData::invalid_params(format!("there is no tool named {}", request.name), None));
        }
        // A tool's own failure is its error result, for the agent to read.
        Ok(CallToolResponse::from(match called(&self.0, &request.name, request.arguments.unwrap_or_default()).await {
            Ok(said) => CallToolResult::success(vec![ContentBlock::text(said)]),
            Err(why) => CallToolResult::error(vec![ContentBlock::text(why)]),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_a_tool_and_every_command_is_named() {
        let all = all();
        assert_eq!(all.iter().map(|tool| tool.name.as_ref()).collect::<Vec<_>>(), NAMES);
        let description = all[2].description.as_deref().expect("described");
        assert!(description.contains(&format!("Also run: {}.", crate::command::READS.join(", "))));
        // What was given is in no failure.
        let why = parameters::<Cloned>(serde_json::from_str(r#"{"url":"https://x/y","credentials":{"username":"a","password":["hunter2"]}}"#).expect("JSON")).err().expect("refused");
        assert!(!why.contains("hunter2"), "{why}");
    }
}

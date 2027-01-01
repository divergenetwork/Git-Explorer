//! Git-Explorer: one agent's clone of a git repository, to explore with git
//! and a shell, and not to change.
//!
//! The program is an HTTP server on the container's loopback, at the port
//! [`diverge_sdk::container_proxy::inside::port()`] names, and the proxy the
//! provider puts beside it is its only caller:
//!
//! | path | what it is | where |
//! |---|---|---|
//! | `POST /register` | the registration, once | [`register`] |
//! | `/mcp` | the MCP server: the tools its agent calls | [`mcp`] |
//!
//! `--schema` prints the JSON Schema of the arguments it takes, which is the
//! `schema` of the image's `.diverge/DIVERGE.md`. `--launch` and `--confined`
//! are the program's own, for git: see [`confine`].
//!
//! The proxy sends the registration once, the moment the container starts,
//! and a program that is not listening then has failed to start. So the
//! program listens before anything else.

mod command;
mod confine;
mod mcp;
mod register;
mod repository;
mod run;
mod shell;
mod store;

use std::io::Write as _;
use std::sync::Arc;

use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};

/// The image's name, as its MCP server states it. The same as `name` in
/// `.diverge/DIVERGE.md`.
const NAME: &str = "git-explorer";

/// The exit code of a git that was not run, because it could not be shut in.
const UNCONFINED: i32 = 125;

/// What is said then.
const NOT_RUN: &str = "git was not run, because it could not be confined";

/// Git-Explorer takes no arguments.
#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Arguments {}

/// The program: the server, or on `--schema`, the schema.
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        [] => {}
        ["--schema"] => return schema(),
        // Before any thread is made: what confines a process confines the
        // thread that asks, and there is to be one.
        #[cfg(target_os = "linux")]
        ["--launch", order] => match confine::launch(order) {
            Ok(code) => std::process::exit(code),
            Err(why) => unconfined(&why),
        },
        #[cfg(target_os = "linux")]
        ["--confined", order, alive] => unconfined(&confine::confined(order, alive)),
        _ => {
            let _ = writeln!(std::io::stderr(), "usage: {NAME} [--schema]");
            std::process::exit(2);
        }
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("the runtime could not be built");
    runtime.block_on(serve());
}

/// A git that was not run: why, where its errors would be.
#[cfg(target_os = "linux")]
fn unconfined(why: &str) -> ! {
    let _ = writeln!(std::io::stderr(), "{NOT_RUN}: {why}");
    std::process::exit(UNCONFINED)
}

/// `--schema`: the JSON Schema of [`Arguments`] on stdout.
fn schema() {
    let text = serde_json::to_string_pretty(&schemars::schema_for!(Arguments)).expect("the schema is JSON");
    if let Err(error) = writeln!(std::io::stdout(), "{text}") {
        let _ = writeln!(std::io::stderr(), "{error}");
        std::process::exit(1);
    }
}

/// The server, for the container's life, bound on the loopback.
async fn serve() {
    let repository = Arc::new(repository::Repository::default());
    // No MCP session ends for being idle, and none for being slow to begin:
    // the proxy keeps one session for as long as it needs it.
    let mut sessions = LocalSessionManager::default();
    sessions.session_config.keep_alive = None;
    sessions.session_config.init_timeout = None;
    let mcp = StreamableHttpService::new(move || Ok(mcp::Server(repository.clone())), Arc::new(sessions), StreamableHttpServerConfig::default());
    let app = axum::Router::new().route("/register", axum::routing::post(register::register)).nest_service("/mcp", mcp);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", diverge_sdk::container_proxy::inside::port())).await.expect("the port could not be bound");
    axum::serve(listener, app).await.expect("the server stopped unexpectedly");
}

#[cfg(test)]
mod tests {
    use diverge_sdk::shared::containers::info::Document;

    use super::*;

    /// The image's `.diverge/DIVERGE.md` is one Diverge accepts, and says
    /// what the program says.
    #[test]
    fn the_document_agrees_with_the_program() {
        let document = Document::parse(include_str!("../.diverge/DIVERGE.md"), false).expect("the document is valid");
        let document = serde_json::to_value(&document).expect("the document is JSON");
        assert_eq!((document["type"].as_str(), document["name"].as_str(), document["scope"].as_str()), (Some("tool"), Some(NAME), Some("instance")));
        assert_eq!(document["schema"], serde_json::to_value(schemars::schema_for!(Arguments)).expect("the schema is JSON"));
    }
}

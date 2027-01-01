//! Where the clone was: the one row kept in this tool's own database, which
//! outlives the container. No file of a repository is.

use diverge_sdk::container_proxy::inside::{Client, Scope};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::OnceCell;

const TABLE: &str = "create table if not exists clone (one boolean primary key default true check (one), url text not null, username text, password text, branch text, commit text, switched text, refs text not null)";

/// How many times the table is tried to be made: two that make it at once
/// can fail each other.
const ENSURED: u32 = 5;

/// Who a repository is fetched as.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// Where the clone is.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Place {
    /// What it is a clone of.
    pub url: String,
    pub credentials: Option<Credentials>,
    /// The branch it is on; nothing where it is on a commit alone.
    pub branch: Option<String>,
    /// The commit it is at; nothing where the repository has none.
    pub commit: Option<String>,
    /// What git wrote of its last switch: what it was on before, which `-`
    /// names, and what it was asked to go to.
    pub switched: Option<String>,
    /// Every branch and tag it knows, the remote's among them, as lines of a
    /// commit and a name.
    pub refs: String,
}

/// The pool, made and its table ensured on first use. A failure leaves
/// nothing behind, so the next use tries again.
#[derive(Default)]
pub struct Store {
    /// Where the database is, where it is not the proxy's.
    at: Option<String>,
    instance: OnceCell<PgPool>,
}

fn failed(error: sqlx::Error) -> String {
    format!("the database could not be used: {error}")
}

/// A row of it.
type Row = (String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, String);

impl Store {
    /// A store on the database at `url`, and not on the proxy's.
    #[cfg(all(test, target_os = "linux"))]
    pub fn at(url: String) -> Store {
        Store { at: Some(url), ..Store::default() }
    }

    async fn instance(&self) -> Result<&PgPool, String> {
        self.instance
            .get_or_try_init(|| async {
                let url = self.at.clone().unwrap_or_else(|| Client::default().postgres_url(Scope::Instance));
                let pool = PgPoolOptions::new().max_connections(1).connect(&url).await?;
                let mut attempt = 1;
                while let Err(error) = sqlx::query(TABLE).execute(&pool).await {
                    if attempt == ENSURED {
                        return Err(error);
                    }
                    attempt += 1;
                }
                Ok(pool)
            })
            .await
            .map_err(failed)
    }

    /// Where the clone was last, if there was one.
    pub async fn place(&self) -> Result<Option<Place>, String> {
        let row: Option<Row> = sqlx::query_as("select url, username, password, branch, commit, switched, refs from clone").fetch_optional(self.instance().await?).await.map_err(failed)?;
        Ok(row.map(|(url, username, password, branch, commit, switched, refs)| Place { url, credentials: username.zip(password).map(|(username, password)| Credentials { username, password }), branch, commit, switched, refs }))
    }

    /// Keep that it is at `place`, and nothing of where it was.
    pub async fn keep(&self, place: &Place) -> Result<(), String> {
        let (username, password) = place.credentials.as_ref().map(|one| (&one.username, &one.password)).unzip();
        sqlx::query("insert into clone (url, username, password, branch, commit, switched, refs) values ($1, $2, $3, $4, $5, $6, $7) on conflict (one) do update set url = excluded.url, username = excluded.username, password = excluded.password, branch = excluded.branch, commit = excluded.commit, switched = excluded.switched, refs = excluded.refs")
            .bind(&place.url)
            .bind(username)
            .bind(password)
            .bind(&place.branch)
            .bind(&place.commit)
            .bind(&place.switched)
            .bind(&place.refs)
            .execute(self.instance().await?)
            .await
            .map_err(failed)?;
        Ok(())
    }
}

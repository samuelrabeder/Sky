//! Read-only access to the GitHub REST API.
//!
//! Read-only is structural: the client below has a single request method,
//! which sends `GET`. There is no code path that writes to GitHub. Results
//! are projected to a small set of fields; issue and pull request bodies are
//! truncated and are untrusted data like every tool result.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use reqwest::{redirect, Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use sky_integration_sdk::{
    ConnectionReport, ConnectionStatus, CredentialSlot, Entry, ErrorKind, Integration,
    IntegrationContext, IntegrationError, Manifest, PermissionKind, PermissionRequest, Risk,
    ToolOutput, ToolSpec, MANIFEST_SCHEMA_VERSION,
};
use sky_permissions::network::{check_outbound, HostClass};
use url::Url;

use super::parse_args;

pub const ID: &str = "sky.github";
pub const DEFAULT_API: &str = "https://api.github.com";
const API_VERSION: &str = "2022-11-28";
const MAX_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
const MAX_BODY_CHARS: usize = 4000;
const MAX_FILE_BYTES: usize = 512 * 1024;

pub struct GithubIntegration {
    manifest: Manifest,
    api: Url,
    host: String,
    client: Client,
}

impl GithubIntegration {
    /// Integration for github.com.
    pub fn new() -> Result<Self, IntegrationError> {
        Self::with_api_base(DEFAULT_API)
    }

    /// Integration for another API base (GitHub Enterprise Server, or a test
    /// server). HTTPS is required except for loopback addresses.
    pub fn with_api_base(base: &str) -> Result<Self, IntegrationError> {
        let class =
            check_outbound(base).map_err(|e| IntegrationError::invalid_input(e.to_string()))?;
        let mut api =
            Url::parse(base).map_err(|e| IntegrationError::invalid_input(e.to_string()))?;
        if api.scheme() != "https" && class != HostClass::Loopback {
            return Err(IntegrationError::invalid_input(
                "the GitHub API must use https",
            ));
        }
        if api.query().is_some() || api.fragment().is_some() {
            return Err(IntegrationError::invalid_input(
                "the API base must not have a query",
            ));
        }
        if !api.path().ends_with('/') {
            let path = format!("{}/", api.path());
            api.set_path(&path);
        }
        let host = api
            .host_str()
            .ok_or_else(|| IntegrationError::invalid_input("API base has no host"))?
            .trim_matches(['[', ']'])
            .to_ascii_lowercase();
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        headers.insert(
            "X-GitHub-Api-Version",
            HeaderValue::from_static(API_VERSION),
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&format!("Sky-Integrations/{}", env!("CARGO_PKG_VERSION")))
                .map_err(|e| IntegrationError::internal(e.to_string()))?,
        );
        let client = Client::builder()
            .default_headers(headers)
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| IntegrationError::internal(e.to_string()))?;
        let manifest = Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            id: ID.into(),
            name: "GitHub".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: "Reads repositories, issues, pull requests, commits and files from GitHub. Never writes.".into(),
            author: Some("Sky".into()),
            license: Some("MIT".into()),
            homepage: None,
            sdk: "^1.0".into(),
            entry: Entry::Builtin,
            permissions: vec![
                PermissionRequest {
                    kind: PermissionKind::Network,
                    scope: Some(host.clone()),
                    reason: "Send read requests to the GitHub API".into(),
                    required: true,
                },
                PermissionRequest {
                    kind: PermissionKind::Credential,
                    scope: Some("token".into()),
                    reason: "Read private repositories and raise the rate limit".into(),
                    required: false,
                },
            ],
            credentials: vec![CredentialSlot {
                slot: "token".into(),
                label: "Personal access token".into(),
                description: "Optional. A fine-grained token with read-only repository permissions is enough.".into(),
                required: false,
            }],
            timeout_ms: Some(20_000),
        };
        Ok(Self {
            manifest,
            api,
            host,
            client,
        })
    }

    fn url(&self, segments: &[&str], query: &[(&str, String)]) -> Result<Url, IntegrationError> {
        let mut url = self.api.clone();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| IntegrationError::internal("invalid API base"))?;
            path.pop_if_empty();
            for s in segments {
                path.push(s);
            }
        }
        if !query.is_empty() {
            let mut q = url.query_pairs_mut();
            for (k, v) in query {
                q.append_pair(k, v);
            }
        }
        Ok(url)
    }

    /// The only request method: GET.
    async fn get(&self, ctx: &IntegrationContext, url: Url) -> Result<Value, IntegrationError> {
        ctx.require_host(&self.host)?;
        let mut req = self.client.get(url.clone()).timeout(ctx.timeout());
        if let Some(token) = ctx.secret("token")? {
            req = req.header(AUTHORIZATION, format!("Bearer {}", token.expose()));
        }
        let resp = tokio::select! {
            r = req.send() => r.map_err(|e| {
                if e.is_timeout() {
                    IntegrationError::timeout(ctx.timeout())
                } else {
                    IntegrationError::not_connected(format!("cannot reach {}: {}", self.host, without_url(e)))
                }
            })?,
            _ = ctx.cancel_token().cancelled() => return Err(IntegrationError::cancelled()),
        };
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = read_limited(resp).await?;
        if status.is_success() {
            return serde_json::from_slice(&body)
                .map_err(|_| IntegrationError::protocol("GitHub returned invalid JSON"));
        }
        Err(map_status(status, &headers, &body))
    }
}

fn without_url(e: reqwest::Error) -> String {
    e.without_url().to_string()
}

async fn read_limited(mut resp: reqwest::Response) -> Result<Vec<u8>, IntegrationError> {
    if resp
        .content_length()
        .is_some_and(|l| l as usize > MAX_RESPONSE_BYTES)
    {
        return Err(IntegrationError::protocol("response is larger than 5 MiB"));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        IntegrationError::not_connected(format!("response interrupted: {}", without_url(e)))
    })? {
        if buf.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(IntegrationError::protocol("response is larger than 5 MiB"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn header_u64(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn map_status(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> IntegrationError {
    let message = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect::<String>();
    let rate_limited = status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN
            && header_u64(headers, "x-ratelimit-remaining") == Some(0));
    if rate_limited {
        let wait = header_u64(headers, "retry-after")
            .map(Duration::from_secs)
            .or_else(|| {
                let reset = header_u64(headers, "x-ratelimit-reset")?;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_secs();
                Some(Duration::from_secs(reset.saturating_sub(now).max(1)))
            });
        let mut e = IntegrationError::new(ErrorKind::RateLimited, "GitHub rate limit reached");
        if let Some(w) = wait {
            e = e.with_retry_after(w);
        }
        return e;
    }
    let suffix = if message.is_empty() {
        String::new()
    } else {
        format!(": {message}")
    };
    match status {
        StatusCode::UNAUTHORIZED => {
            IntegrationError::unauthorized(format!("GitHub rejected the token{suffix}"))
        }
        StatusCode::FORBIDDEN => {
            IntegrationError::permission_denied(format!("GitHub refused access{suffix}"))
        }
        StatusCode::NOT_FOUND => IntegrationError::not_found(format!(
            "not found on GitHub (or not visible with the current token){suffix}"
        )),
        StatusCode::UNPROCESSABLE_ENTITY | StatusCode::BAD_REQUEST => {
            IntegrationError::invalid_input(format!("GitHub rejected the request{suffix}"))
        }
        s if s.is_server_error() => {
            IntegrationError::unavailable(format!("GitHub error {}{suffix}", s.as_u16()))
        }
        s => IntegrationError::protocol(format!("unexpected GitHub status {}{suffix}", s.as_u16())),
    }
}

fn validate_owner(owner: &str) -> Result<(), IntegrationError> {
    let ok = (1..=39).contains(&owner.len())
        && !owner.starts_with('-')
        && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    ok.then_some(()).ok_or_else(|| {
        IntegrationError::invalid_input(format!("`{owner}` is not a valid GitHub owner"))
    })
}

fn validate_repo(repo: &str) -> Result<(), IntegrationError> {
    let ok = (1..=100).contains(&repo.len())
        && repo != "."
        && repo != ".."
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then_some(()).ok_or_else(|| {
        IntegrationError::invalid_input(format!("`{repo}` is not a valid repository name"))
    })
}

fn split_file_path(path: &str) -> Result<Vec<&str>, IntegrationError> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    let bad = path.len() > 1000
        || path.contains('\\')
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == ".." || p.chars().any(char::is_control));
    if bad {
        return Err(IntegrationError::invalid_input("invalid file path"));
    }
    Ok(parts)
}

fn validate_ref(r: &str) -> Result<(), IntegrationError> {
    let ok = (1..=250).contains(&r.len())
        && !r.contains("..")
        && r.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
    ok.then_some(())
        .ok_or_else(|| IntegrationError::invalid_input("invalid git ref"))
}

fn clip(v: &Value) -> Value {
    match v.as_str() {
        Some(s) if s.chars().count() > MAX_BODY_CHARS => {
            Value::String(s.chars().take(MAX_BODY_CHARS).collect::<String>() + "\n[truncated]")
        }
        _ => v.clone(),
    }
}

fn project_repo(r: &Value) -> Value {
    json!({
        "fullName": r["full_name"], "description": r["description"], "private": r["private"],
        "fork": r["fork"], "archived": r["archived"], "defaultBranch": r["default_branch"],
        "language": r["language"], "license": r["license"]["spdx_id"], "topics": r["topics"],
        "stars": r["stargazers_count"], "forks": r["forks_count"], "openIssues": r["open_issues_count"],
        "updatedAt": r["updated_at"], "pushedAt": r["pushed_at"], "url": r["html_url"],
    })
}

fn labels(v: &Value) -> Value {
    Value::Array(
        v["labels"]
            .as_array()
            .map(|a| a.iter().map(|l| l["name"].clone()).collect())
            .unwrap_or_default(),
    )
}

fn project_issue(i: &Value, with_body: bool) -> Value {
    let mut out = json!({
        "number": i["number"], "title": i["title"], "state": i["state"], "author": i["user"]["login"],
        "labels": labels(i), "comments": i["comments"], "createdAt": i["created_at"],
        "updatedAt": i["updated_at"], "closedAt": i["closed_at"], "url": i["html_url"],
        "isPullRequest": i.get("pull_request").is_some(),
    });
    if with_body {
        out["body"] = clip(&i["body"]);
    }
    out
}

fn project_pull(p: &Value, with_body: bool) -> Value {
    let mut out = json!({
        "number": p["number"], "title": p["title"], "state": p["state"], "draft": p["draft"],
        "author": p["user"]["login"], "labels": labels(p), "head": p["head"]["ref"], "base": p["base"]["ref"],
        "createdAt": p["created_at"], "updatedAt": p["updated_at"], "mergedAt": p["merged_at"], "url": p["html_url"],
    });
    if with_body {
        for (k, src) in [
            ("body", "body"),
            ("merged", "merged"),
            ("additions", "additions"),
            ("deletions", "deletions"),
            ("changedFiles", "changed_files"),
            ("commits", "commits"),
        ] {
            out[k] = if k == "body" {
                clip(&p[src])
            } else {
                p[src].clone()
            };
        }
    }
    out
}

fn project_commit(c: &Value) -> Value {
    let message = c["commit"]["message"].as_str().unwrap_or_default();
    json!({
        "sha": c["sha"], "author": c["commit"]["author"]["name"], "login": c["author"]["login"],
        "date": c["commit"]["author"]["date"], "message": message.lines().next().unwrap_or_default(),
        "url": c["html_url"],
    })
}

fn decode_file(v: &Value) -> Result<Value, IntegrationError> {
    use base64::Engine;
    let size = v["size"].as_u64().unwrap_or(0) as usize;
    let mut out = json!({"path": v["path"], "size": size, "sha": v["sha"], "url": v["html_url"]});
    if size > MAX_FILE_BYTES {
        out["text"] = Value::Null;
        out["note"] = json!("file is larger than 512 KiB; not returned");
        return Ok(out);
    }
    if v["encoding"] != "base64" {
        out["text"] = Value::Null;
        out["note"] =
            json!("file content not included by GitHub (too large or not a regular file)");
        return Ok(out);
    }
    let raw: String = v["content"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw)
        .map_err(|_| IntegrationError::protocol("GitHub returned invalid base64"))?;
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => out["text"] = json!(text),
        _ => {
            out["text"] = Value::Null;
            out["note"] = json!("binary file; not returned");
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RepoArgs {
    owner: String,
    repo: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ListArgs {
    owner: String,
    repo: String,
    state: Option<String>,
    per_page: Option<u32>,
    page: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NumberArgs {
    owner: String,
    repo: String,
    number: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CommitArgs {
    owner: String,
    repo: String,
    #[serde(rename = "ref")]
    git_ref: Option<String>,
    path: Option<String>,
    per_page: Option<u32>,
    page: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FileArgs {
    owner: String,
    repo: String,
    path: String,
    #[serde(rename = "ref")]
    git_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct MyReposArgs {
    sort: Option<String>,
    per_page: Option<u32>,
    page: Option<u32>,
}

fn paging(per_page: Option<u32>, page: Option<u32>) -> Vec<(&'static str, String)> {
    vec![
        ("per_page", per_page.unwrap_or(20).clamp(1, 50).to_string()),
        ("page", page.unwrap_or(1).clamp(1, 1000).to_string()),
    ]
}

fn state_param(state: Option<String>) -> Result<String, IntegrationError> {
    let s = state.unwrap_or_else(|| "open".into());
    if matches!(s.as_str(), "open" | "closed" | "all") {
        Ok(s)
    } else {
        Err(IntegrationError::invalid_input(
            "state must be open, closed or all",
        ))
    }
}

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: json!({"type": "object", "properties": props, "required": required, "additionalProperties": false}),
        risk: Risk::Low,
        read_only: true,
        requires: vec![PermissionKind::Network],
        timeout_ms: None,
    }
}

#[async_trait]
impl Integration for GithubIntegration {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let owner = json!({"type": "string", "description": "User or organisation"});
        let repo = json!({"type": "string"});
        let state = json!({"type": "string", "enum": ["open", "closed", "all"]});
        let per_page = json!({"type": "integer", "minimum": 1, "maximum": 50});
        let page = json!({"type": "integer", "minimum": 1});
        let number = json!({"type": "integer", "minimum": 1});
        vec![
            tool(
                "get_authenticated_user",
                "Show the account the token belongs to.",
                json!({}),
                &[],
            ),
            tool(
                "list_my_repositories",
                "List repositories the token can access.",
                json!({"sort": {"type": "string", "enum": ["updated", "created", "pushed", "full_name"]}, "perPage": per_page, "page": page}),
                &[],
            ),
            tool(
                "get_repository",
                "Show a repository's metadata.",
                json!({"owner": owner, "repo": repo}),
                &["owner", "repo"],
            ),
            tool(
                "list_issues",
                "List issues (pull requests excluded).",
                json!({"owner": owner, "repo": repo, "state": state, "perPage": per_page, "page": page}),
                &["owner", "repo"],
            ),
            tool(
                "get_issue",
                "Show one issue with its description.",
                json!({"owner": owner, "repo": repo, "number": number}),
                &["owner", "repo", "number"],
            ),
            tool(
                "list_pull_requests",
                "List pull requests.",
                json!({"owner": owner, "repo": repo, "state": state, "perPage": per_page, "page": page}),
                &["owner", "repo"],
            ),
            tool(
                "get_pull_request",
                "Show one pull request with its description and size.",
                json!({"owner": owner, "repo": repo, "number": number}),
                &["owner", "repo", "number"],
            ),
            tool(
                "list_commits",
                "List commits, optionally for a branch, tag or path.",
                json!({"owner": owner, "repo": repo, "ref": {"type": "string"}, "path": {"type": "string"}, "perPage": per_page, "page": page}),
                &["owner", "repo"],
            ),
            tool(
                "get_file",
                "Read a text file (at most 512 KiB) or list a folder.",
                json!({"owner": owner, "repo": repo, "path": {"type": "string"}, "ref": {"type": "string"}}),
                &["owner", "repo", "path"],
            ),
        ]
    }

    async fn check_connection(
        &self,
        ctx: &IntegrationContext,
    ) -> Result<ConnectionReport, IntegrationError> {
        let rate = self.get(ctx, self.url(&["rate_limit"], &[])?).await?;
        let core = &rate["resources"]["core"];
        let (remaining, limit) = (
            core["remaining"].as_u64().unwrap_or(0),
            core["limit"].as_u64().unwrap_or(0),
        );
        if ctx.secret("token")?.is_none() {
            return Ok(ConnectionReport::new(
                ConnectionStatus::Connected,
                format!("connected without a token ({remaining}/{limit} requests left this hour; public data only)"),
            ));
        }
        match self.get(ctx, self.url(&["user"], &[])?).await {
            Ok(user) => {
                let status = if remaining == 0 {
                    ConnectionStatus::Degraded
                } else {
                    ConnectionStatus::Connected
                };
                Ok(ConnectionReport::new(
                    status,
                    format!(
                        "signed in as {} ({remaining}/{limit} requests left)",
                        user["login"].as_str().unwrap_or("?")
                    ),
                ))
            }
            Err(e) if e.kind == ErrorKind::Unauthorized => Ok(ConnectionReport::new(
                ConnectionStatus::NeedsAuth,
                "GitHub rejected the token",
            )),
            Err(e) => Err(e),
        }
    }

    async fn call_tool(
        &self,
        ctx: &IntegrationContext,
        tool: &str,
        args: Value,
    ) -> Result<ToolOutput, IntegrationError> {
        let value = match tool {
            "get_authenticated_user" => {
                let _: serde_json::Map<String, Value> = parse_args(args)?;
                if ctx.secret("token")?.is_none() {
                    return Err(IntegrationError::unauthorized("no GitHub token is saved"));
                }
                let u = self.get(ctx, self.url(&["user"], &[])?).await?;
                json!({"login": u["login"], "name": u["name"], "type": u["type"], "url": u["html_url"],
                       "publicRepos": u["public_repos"], "privateRepos": u["total_private_repos"]})
            }
            "list_my_repositories" => {
                let a: MyReposArgs = parse_args(args)?;
                if ctx.secret("token")?.is_none() {
                    return Err(IntegrationError::unauthorized("no GitHub token is saved"));
                }
                let sort = a.sort.unwrap_or_else(|| "updated".into());
                if !matches!(
                    sort.as_str(),
                    "updated" | "created" | "pushed" | "full_name"
                ) {
                    return Err(IntegrationError::invalid_input("invalid sort"));
                }
                let mut q = paging(a.per_page, a.page);
                q.push(("sort", sort));
                let list = self.get(ctx, self.url(&["user", "repos"], &q)?).await?;
                Value::Array(
                    list.as_array()
                        .map(|a| a.iter().map(project_repo).collect())
                        .unwrap_or_default(),
                )
            }
            "get_repository" => {
                let a: RepoArgs = parse_args(args)?;
                validate_owner(&a.owner)?;
                validate_repo(&a.repo)?;
                ctx.note(format!("{}/{}", a.owner, a.repo));
                project_repo(
                    &self
                        .get(ctx, self.url(&["repos", &a.owner, &a.repo], &[])?)
                        .await?,
                )
            }
            "list_issues" | "list_pull_requests" => {
                let a: ListArgs = parse_args(args)?;
                validate_owner(&a.owner)?;
                validate_repo(&a.repo)?;
                ctx.note(format!("{}/{}", a.owner, a.repo));
                let mut q = paging(a.per_page, a.page);
                q.push(("state", state_param(a.state)?));
                let issues = tool == "list_issues";
                let kind = if issues { "issues" } else { "pulls" };
                let list = self
                    .get(ctx, self.url(&["repos", &a.owner, &a.repo, kind], &q)?)
                    .await?;
                let items = list.as_array().cloned().unwrap_or_default();
                Value::Array(if issues {
                    items
                        .iter()
                        .filter(|i| i.get("pull_request").is_none())
                        .map(|i| project_issue(i, false))
                        .collect()
                } else {
                    items.iter().map(|p| project_pull(p, false)).collect()
                })
            }
            "get_issue" | "get_pull_request" => {
                let a: NumberArgs = parse_args(args)?;
                validate_owner(&a.owner)?;
                validate_repo(&a.repo)?;
                ctx.note(format!("{}/{}#{}", a.owner, a.repo, a.number));
                let n = a.number.to_string();
                if tool == "get_issue" {
                    project_issue(
                        &self
                            .get(
                                ctx,
                                self.url(&["repos", &a.owner, &a.repo, "issues", &n], &[])?,
                            )
                            .await?,
                        true,
                    )
                } else {
                    project_pull(
                        &self
                            .get(
                                ctx,
                                self.url(&["repos", &a.owner, &a.repo, "pulls", &n], &[])?,
                            )
                            .await?,
                        true,
                    )
                }
            }
            "list_commits" => {
                let a: CommitArgs = parse_args(args)?;
                validate_owner(&a.owner)?;
                validate_repo(&a.repo)?;
                ctx.note(format!("{}/{}", a.owner, a.repo));
                let mut q = paging(a.per_page, a.page);
                if let Some(r) = a.git_ref {
                    validate_ref(&r)?;
                    q.push(("sha", r));
                }
                if let Some(p) = a.path {
                    q.push(("path", split_file_path(&p)?.join("/")));
                }
                let list = self
                    .get(ctx, self.url(&["repos", &a.owner, &a.repo, "commits"], &q)?)
                    .await?;
                Value::Array(
                    list.as_array()
                        .map(|a| a.iter().map(project_commit).collect())
                        .unwrap_or_default(),
                )
            }
            "get_file" => {
                let a: FileArgs = parse_args(args)?;
                validate_owner(&a.owner)?;
                validate_repo(&a.repo)?;
                let parts = split_file_path(&a.path)?;
                ctx.note(format!("{}/{}:{}", a.owner, a.repo, parts.join("/")));
                let mut q = Vec::new();
                if let Some(r) = a.git_ref {
                    validate_ref(&r)?;
                    q.push(("ref", r));
                }
                let mut segments = vec!["repos", a.owner.as_str(), a.repo.as_str(), "contents"];
                segments.extend(parts);
                let v = self.get(ctx, self.url(&segments, &q)?).await?;
                if let Some(entries) = v.as_array() {
                    json!({"type": "directory", "entries": entries.iter().map(|e| json!({
                        "name": e["name"], "path": e["path"], "type": e["type"], "size": e["size"]
                    })).collect::<Vec<_>>()})
                } else {
                    decode_file(&v)?
                }
            }
            other => {
                return Err(IntegrationError::not_found(format!(
                    "unknown tool `{other}`"
                )))
            }
        };
        Ok(ToolOutput::json(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_rules() {
        assert!(GithubIntegration::with_api_base("http://api.github.com").is_err());
        assert!(GithubIntegration::with_api_base("https://user:pw@api.github.com").is_err());
        assert!(GithubIntegration::with_api_base("http://169.254.169.254").is_err());
        assert!(GithubIntegration::with_api_base("ftp://x.example").is_err());
        let local = GithubIntegration::with_api_base("http://127.0.0.1:9").unwrap();
        assert_eq!(local.host, "127.0.0.1");
        let ghe = GithubIntegration::with_api_base("https://ghe.example.com/api/v3").unwrap();
        assert_eq!(
            ghe.url(&["repos", "a", "b"], &[]).unwrap().as_str(),
            "https://ghe.example.com/api/v3/repos/a/b"
        );
        GithubIntegration::new()
            .unwrap()
            .manifest()
            .validate(sky_integration_sdk::ManifestOrigin::Builtin)
            .unwrap();
    }

    #[test]
    fn input_validation() {
        assert!(validate_owner("samuel-r").is_ok());
        assert!(validate_owner("-x").is_err());
        assert!(validate_owner("a/b").is_err());
        assert!(validate_repo("Sky.rs_1").is_ok());
        assert!(validate_repo("..").is_err());
        assert!(validate_repo("a/b").is_err());
        assert_eq!(split_file_path("/src/lib.rs").unwrap(), ["src", "lib.rs"]);
        assert!(split_file_path("src/../x").is_err());
        assert!(split_file_path("a//b").is_err());
        assert!(validate_ref("feature/x").is_ok());
        assert!(validate_ref("a..b").is_err());
    }

    #[test]
    fn segments_are_percent_encoded() {
        let g = GithubIntegration::new().unwrap();
        let u = g
            .url(
                &["repos", "o", "r", "contents", "dir with space", "a#b?.md"],
                &[],
            )
            .unwrap();
        assert_eq!(
            u.path(),
            "/repos/o/r/contents/dir%20with%20space/a%23b%3F.md"
        );
        assert!(u.query().is_none());
    }
}

//! GitHub integration against a local HTTP mock.

use std::sync::Arc;

use serde_json::{json, Value};
use sky_integration_sdk::{ConnectionStatus, ErrorKind, Integration, PermissionKind, Secret};
use sky_integrations::builtin::github::{GithubIntegration, ID};
use sky_integrations::{
    CallOptions, HostConfig, IntegrationHost, IntegrationStore, LowRiskOnly, MemoryCredentialStore,
};
use wiremock::matchers::{header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

async fn setup(token: Option<&str>) -> (MockServer, IntegrationHost) {
    let server = MockServer::start().await;
    let gh = GithubIntegration::with_api_base(&server.uri()).unwrap();
    let host = IntegrationHost::new(
        IntegrationStore::open_in_memory().unwrap(),
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(LowRiskOnly),
        HostConfig::default(),
    );
    host.register_builtin(Arc::new(gh)).unwrap();
    host.grant(ID, PermissionKind::Network, "127.0.0.1", None)
        .unwrap();
    if let Some(t) = token {
        host.set_credential(ID, "token", Secret::new(t)).unwrap();
    }
    host.enable(ID).await.unwrap();
    (server, host)
}

async fn call(
    host: &IntegrationHost,
    tool: &str,
    args: Value,
) -> Result<Value, sky_integration_sdk::IntegrationError> {
    host.call_tool(ID, tool, args, CallOptions::default())
        .await
        .map(|r| serde_json::to_value(&r.output).unwrap()["content"][0]["value"].clone())
}

#[tokio::test]
async fn repository_issues_and_pulls_are_projected() {
    let (server, host) = setup(Some("ghp_test_token_123")).await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/hello"))
        .and(header("authorization", "Bearer ghp_test_token_123"))
        .and(header("x-github-api-version", "2022-11-28"))
        .and(header_exists("user-agent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "full_name": "octo/hello", "private": true, "default_branch": "main", "stargazers_count": 3,
            "license": {"spdx_id": "MIT"}, "owner": {"login": "octo", "id": 1}, "permissions": {"admin": true}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/hello/issues"))
        .and(query_param("state", "all"))
        .and(query_param("per_page", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"number": 1, "title": "Bug", "state": "open", "user": {"login": "a"}, "labels": [{"name": "bug"}], "body": "x"},
            {"number": 2, "title": "PR", "state": "open", "user": {"login": "b"}, "pull_request": {}}
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/hello/issues/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "number": 1, "title": "Bug", "state": "open", "user": {"login": "a"}, "body": "b".repeat(5000)
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/hello/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "number": 7, "title": "Feature", "state": "closed", "merged": true, "additions": 10,
            "head": {"ref": "feat"}, "base": {"ref": "main"}, "user": {"login": "c"}, "body": "desc"
        })))
        .mount(&server)
        .await;

    let repo = call(
        &host,
        "get_repository",
        json!({"owner": "octo", "repo": "hello"}),
    )
    .await
    .unwrap();
    assert_eq!(repo["fullName"], "octo/hello");
    assert_eq!(repo["license"], "MIT");
    assert!(
        repo.get("permissions").is_none() && repo.get("owner").is_none(),
        "only projected fields"
    );

    let issues = call(
        &host,
        "list_issues",
        json!({"owner": "octo", "repo": "hello", "state": "all", "perPage": 500}),
    )
    .await
    .unwrap();
    assert_eq!(
        issues.as_array().unwrap().len(),
        1,
        "pull requests are filtered out"
    );
    assert_eq!(issues[0]["labels"], json!(["bug"]));

    let issue = call(
        &host,
        "get_issue",
        json!({"owner": "octo", "repo": "hello", "number": 1}),
    )
    .await
    .unwrap();
    assert!(issue["body"].as_str().unwrap().ends_with("[truncated]"));

    let pr = call(
        &host,
        "get_pull_request",
        json!({"owner": "octo", "repo": "hello", "number": 7}),
    )
    .await
    .unwrap();
    assert_eq!(pr["merged"], true);
    assert_eq!(pr["head"], "feat");

    let e = call(
        &host,
        "list_issues",
        json!({"owner": "octo", "repo": "hello", "state": "weird"}),
    )
    .await
    .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
    let e = call(
        &host,
        "get_repository",
        json!({"owner": "../x", "repo": "hello"}),
    )
    .await
    .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
}

#[tokio::test]
async fn files_are_decoded_and_paths_encoded() {
    let (server, host) = setup(None).await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/contents/docs/read%20me.md"))
        .and(query_param("ref", "v1.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "file", "path": "docs/read me.md", "size": 11, "encoding": "base64", "content": "aGVsbG8g\nd29ybGQ="
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/contents/src"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"name": "lib.rs", "path": "src/lib.rs", "type": "file", "size": 10}
        ])))
        .mount(&server)
        .await;
    let f = call(
        &host,
        "get_file",
        json!({"owner": "o", "repo": "r", "path": "docs/read me.md", "ref": "v1.0"}),
    )
    .await
    .unwrap();
    assert_eq!(f["text"], "hello world");
    let d = call(
        &host,
        "get_file",
        json!({"owner": "o", "repo": "r", "path": "src"}),
    )
    .await
    .unwrap();
    assert_eq!(d["type"], "directory");
    let e = call(
        &host,
        "get_file",
        json!({"owner": "o", "repo": "r", "path": "../etc"}),
    )
    .await
    .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
    // No token: authenticated-only tools refuse without a request.
    let e = call(&host, "get_authenticated_user", json!({}))
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unauthorized);
}

#[tokio::test]
async fn errors_are_classified() {
    let (server, host) = setup(Some("bad-token")).await;
    Mock::given(method("GET"))
        .and(path("/repos/o/unauth"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"message": "Bad credentials"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/missing"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})))
        .mount(&server)
        .await;
    let reset = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 120;
    Mock::given(method("GET"))
        .and(path("/repos/o/limited"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "0")
                .insert_header("x-ratelimit-reset", reset.to_string().as_str())
                .set_body_json(json!({"message": "API rate limit exceeded"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/down"))
        .respond_with(ResponseTemplate::new(502))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/redirect"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:9/elsewhere"),
        )
        .mount(&server)
        .await;

    let get =
        |repo: &'static str| call(&host, "get_repository", json!({"owner": "o", "repo": repo}));
    let e = get("unauth").await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unauthorized);
    assert!(!e.message.contains("bad-token"));
    assert_eq!(get("missing").await.unwrap_err().kind, ErrorKind::NotFound);
    let e = get("limited").await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::RateLimited);
    let wait = e.retry_after.unwrap().as_secs();
    assert!((100..=121).contains(&wait), "{wait}");
    let e = get("down").await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unavailable);
    assert!(e.retryable);
    assert_eq!(
        get("redirect").await.unwrap_err().kind,
        ErrorKind::Protocol,
        "redirects are not followed"
    );
}

#[tokio::test]
async fn only_get_requests_are_ever_sent() {
    let (server, host) = setup(Some("tok-12345")).await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    for tool in [
        "list_my_repositories",
        "list_issues",
        "list_pull_requests",
        "list_commits",
    ] {
        let _ = call(&host, tool, json!({"owner": "o", "repo": "r"})).await;
    }
    let _ = call(&host, "list_my_repositories", json!({})).await;
    let requests: Vec<Request> = server.received_requests().await.unwrap();
    assert!(!requests.is_empty());
    assert!(requests.iter().all(|r| r.method.as_str() == "GET"));
}

#[tokio::test]
async fn connection_check_and_revoked_network() {
    let (server, host) = setup(Some("tok-12345")).await;
    Mock::given(method("GET"))
        .and(path("/rate_limit"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"resources": {"core": {"limit": 5000, "remaining": 4999}}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"login": "octo"})))
        .mount(&server)
        .await;
    let h = host.check_connection(ID).await.unwrap();
    assert_eq!(h.report.status, ConnectionStatus::Connected);
    assert!(h.report.detail.contains("octo"));

    // Revoking the network grant disables the integration.
    let grant = host
        .info(ID)
        .unwrap()
        .grants
        .into_iter()
        .find(|g| g.kind == PermissionKind::Network)
        .unwrap();
    host.revoke(ID, grant.id).await.unwrap();
    assert!(!host.info(ID).unwrap().enabled);
    let before = server.received_requests().await.unwrap().len();
    assert!(
        call(&host, "get_repository", json!({"owner": "o", "repo": "r"}))
            .await
            .is_err()
    );
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

#[tokio::test]
async fn token_rejected_shows_needs_auth() {
    let (server, host) = setup(Some("tok-12345")).await;
    Mock::given(method("GET"))
        .and(path("/rate_limit"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"resources": {"core": {"limit": 60, "remaining": 60}}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"message": "Bad credentials"})),
        )
        .mount(&server)
        .await;
    let h = host.check_connection(ID).await.unwrap();
    assert_eq!(h.report.status, ConnectionStatus::NeedsAuth);
}

/// Opt-in check against the real API: `SKY_GITHUB_LIVE_REPO=owner/repo`
/// (and optionally `SKY_GITHUB_LIVE_TOKEN`).
#[tokio::test]
async fn live_github() {
    let Ok(repo) = std::env::var("SKY_GITHUB_LIVE_REPO") else {
        eprintln!("SKY_GITHUB_LIVE_REPO not set; skipped");
        return;
    };
    let (owner, name) = repo.split_once('/').expect("owner/repo");
    let gh = GithubIntegration::new().unwrap();
    assert_eq!(
        gh.manifest().permissions[0].scope.as_deref(),
        Some("api.github.com")
    );
    let host = IntegrationHost::new(
        IntegrationStore::open_in_memory().unwrap(),
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(LowRiskOnly),
        HostConfig::default(),
    );
    host.register_builtin(Arc::new(gh)).unwrap();
    host.grant(ID, PermissionKind::Network, "api.github.com", None)
        .unwrap();
    if let Ok(t) = std::env::var("SKY_GITHUB_LIVE_TOKEN") {
        host.set_credential(ID, "token", Secret::new(t)).unwrap();
    }
    host.enable(ID).await.unwrap();
    let health = host.check_connection(ID).await.unwrap();
    eprintln!(
        "health: {:?} {}",
        health.report.status, health.report.detail
    );
    assert_eq!(health.report.status, ConnectionStatus::Connected);
    let r = call(
        &host,
        "get_repository",
        json!({"owner": owner, "repo": name}),
    )
    .await
    .unwrap();
    eprintln!(
        "repo: {} default branch {}",
        r["fullName"], r["defaultBranch"]
    );
    let readme = call(
        &host,
        "get_file",
        json!({"owner": owner, "repo": name, "path": "README.md"}),
    )
    .await
    .unwrap();
    eprintln!("README.md: {} bytes", readme["size"]);
    let commits = call(
        &host,
        "list_commits",
        json!({"owner": owner, "repo": name, "perPage": 3}),
    )
    .await
    .unwrap();
    eprintln!(
        "commits: {}",
        commits.as_array().map(|a| a.len()).unwrap_or(0)
    );
    assert!(commits.as_array().is_some());
}

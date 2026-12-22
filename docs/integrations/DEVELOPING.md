# Developing an integration

## Choose the kind

| You want to… | Build |
|---|---|
| Connect a tool or service that already has an MCP server | Nothing: the user adds it as a local MCP server, or you ship a `sky-extension.json` for it |
| Ship your own extension independently of Sky | An MCP server (any language) plus a [manifest](MANIFEST.md) |
| Add a first-party integration to Sky itself | A Rust type implementing `Integration` in `crates/sky-integrations/src/builtin/` |

## In-process integration (Rust)

The complete example is [`crates/sky-integrations/examples/hello_integration.rs`](../../crates/sky-integrations/examples/hello_integration.rs); run it with:

```sh
cargo run -p sky-integrations --example hello_integration
```

Steps:

1. **Manifest.** Build a `Manifest` with `entry: Entry::Builtin`, an id, a semantic version, `sdk: "^1.0"` and one `PermissionRequest` per capability. Request only what you use; mark a request `required` only if nothing works without it.
2. **Tools.** Return `ToolSpec`s with a JSON Schema, a `risk` (`Low` only for reads inside granted scopes) and the permission kinds in `requires`.
3. **Arguments.** Deserialize `args` into a struct with `#[serde(deny_unknown_fields)]` and check limits (lengths, counts) before doing anything.
4. **Scoped checks.** Use the context for every access: `ctx.require_host(host)` before each request, `PathPolicy::new(&ctx.permissions().folders(FsAccess::Read), …)` for paths, `ctx.secret(slot)` for credentials. Never cache grants or secrets in `self`.
5. **Cancellation.** In loops, call `ctx.check_cancelled()?`. Wrap blocking file work in `tokio::task::spawn_blocking`.
6. **Errors.** Return `IntegrationError` with the right kind; no secrets in messages.
7. **Activity log.** Call `ctx.note(target)` with what you touched (a path, `owner/repo#12`), never with contents.
8. **Register** in the app: `host.register_builtin(Arc::new(MyIntegration::new()))`.

### Testing without a host

```rust
use sky_integration_sdk::testing::{test_context, StaticPermissions};

let ctx = test_context(
    "org.example.mine",
    StaticPermissions { hosts: vec!["api.example.com".into()], ..Default::default() },
    [("token", "test-token")],
);
let out = MyIntegration::new().call_tool(&ctx, "my_tool", json!({"q": "x"})).await?;
```

For HTTP integrations use `wiremock` as in `crates/sky-integrations/tests/github_http.rs`; assert the method, headers and that nothing but the expected requests was sent. For host behaviour (grants, revocation, timeouts) see `tests/host.rs`.

## Out-of-process extension (MCP)

1. Write an MCP server that speaks stdio (one JSON-RPC message per line on stdout; logs to stderr only). Any MCP SDK works.
2. Write `sky-extension.json` ([reference](MANIFEST.md)). The `process` permission's scope must equal `entry.command`; prefer an absolute path, because a bare name is resolved through `PATH`.
3. Try it with the probe, which installs, grants, enables and lists tools through the real host:

   ```sh
   cargo run -p sky-integrations --example mcp_probe -- \
       --call my_tool --args '{"x": 1}' -- /path/to/server --stdio
   ```

4. Expect every tool call to need the user's approval; Sky treats all third-party tools as at least medium risk.

What Sky does not offer a server: sampling, roots, elicitation, logging. Requests for them get JSON-RPC error `-32601`.

## Checklist before submitting a built-in integration

- [ ] Manifest validates (`manifest.validate(ManifestOrigin::Builtin)` in a test).
- [ ] Every tool validates its arguments and has limits.
- [ ] No network, file or process access outside the context checks.
- [ ] HTTP: redirects off, response size limited, status codes mapped to error kinds.
- [ ] Tests: success, invalid input, permission denied, remote errors.
- [ ] Dependencies are MIT-compatible.
- [ ] [CATALOG.md](CATALOG.md) and the status table in [README.md](README.md) updated.

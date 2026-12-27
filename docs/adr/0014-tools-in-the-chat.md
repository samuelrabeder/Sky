# ADR 0014: Tools in the chat

- Status: Accepted (chapter 13, first part)
- Date: 2026-12-22

## Context

The providers can carry tool calls ([ADR 0010](0010-chat-content-parts-tools-structured-output.md)) and the permission broker can ask the user, but nothing connected the two. The first tools should be useful, only read, and show that a denial, a stop and a failure are handled.

## Decision

### Loop

`sky_agent::run` answers one user message. It sends the request with the tools of the session, reads the reply, handles its tool calls one after the other and asks again with the results, until a reply has no calls. For each call:

1. The call is checked against the tools this request offered and their argument schemas.
2. `Tool::plan` resolves the arguments and says what would be touched (`Need`: capability and scope). It must have no effect and may look at metadata only.
3. The broker decides every need. The question names the resolved path, not the text of the model.
4. Right before the tool starts, every approval is verified again.
5. The tool runs with a time limit. Outside content goes back as `Untrusted<String>` in its frame and taints the rest of the run.

A refused or failed call gets an error result; it is never skipped silently. Dropping the future ends the open request, withdraws a waiting question and discards the result of a running tool.

| Limit per reply | Value |
|---|---|
| Rounds with tool calls | 8 |
| Tool calls | 16 |
| Time to plan, and to run, one tool | 30 s each |
| Refused or unanswered questions before Sky stops asking | 3 |
| Outside content per call | 64 KiB (`read_file`: 200 lines or 16 KiB) |

After a limit the model may write one last answer. If it still asks for tools, the reply ends with the finish reason `toolLimit`, and the window says so.

### Tools

`current_time` (no permission), `list_folder` and `read_file` (`file.read`). The file tools see only the home folder, go through `PathPolicy`, and refuse credential stores and Sky's own data before the user is asked.

### Consent

- Off by default (`settings.tools.enabled`); the backend checks the setting as well. Each chat has a switch. It starts on when the model reports tool support, off when the server does not say, and is disabled when the model has none.
- The window reports whether the conversation already holds outside content (attachments, earlier tool results); memories count too. Such a question carries a warning and cannot be remembered.
- If what is read leaves the computer, the question names the recipient. A remembered permission does not apply then, and none is offered: "may read this folder" was not said about sending it away.
- Remembering a folder covers everything below it; the question says so.

### Window

- Tool calls appear only as steps (`toolStep`: tool, target, status, reason). Results stay in the backend.
- Steps are stored in the opaque `usage` JSON of the reply, without results and with shortened targets, so no migration is needed. The migration number reserved for agent runs stays free.
- Results are not sent again with later messages; the model sees its own answer.
- The Dot shows `working` while a tool runs and `paused` while a question is open.

## Consequences and limits

- A model learns whether a path exists before the user consents: asking about a missing file would be pointless. Missing and protected are not told apart.
- The activity log names the tool and the path, not the recipient.
- A plan with several needs asks one question after the other. An early approval can expire (30 s) while a later question is open; the call then fails and nothing runs. No built-in tool has more than one need.
- The taint is reported by the window. A compromised window could leave it out, and could answer questions itself; the limits that hold even then are the home folder, the protected paths and that the tools only read.
- A remembered folder permission also holds in a chat that already contains outside content, because reading is a medium risk. That is acceptable only while no tool sends anything out. With the first tool that can (web, mail, MCP), every send after a read must be asked one by one and never be remembered.
- The model decides when a question appears, and the next one takes the same place. Allowing therefore works only half a second after a question appears and never with the second click of a double click; denying works at once (R-54).
- Tool results are missing in the context meter.

## Alternatives

- **Tools in the window.** Rejected: the WebView shows untrusted text and must not hold file access.
- **Asking once per reply instead of once per call.** Rejected: the user could not judge what would be read.
- **Storing results.** Rejected for now: private file contents would end up in the chat database without the user noticing.

# ADR 0024: Phone access in the own network

- Status: Proposed. Needs a security review and an owner decision on the transport.
- Date: 2026-12-27

## Context

The user wants to follow a running task from the phone, answer questions and send the next message. Other products do this through their own servers. Sky has none and does not want one: chats stay on the computer.

## Decision

Sky serves a small web page itself. No app, no relay, no account.

- **Off by default.** Turning it on shows the address, a QR code and the connected devices. The tray shows that it is on.
- **Its own listener and its own code path.** The page does not get the Tauri commands. It talks to a separate, small interface, and everything not in the table below does not exist there.
- **Only chosen addresses.** The user picks a network interface; Sky never listens on all of them.

### What a phone may do

| Allowed | Not possible |
|---|---|
| List chats and tasks, read messages, see the steps | Settings, API keys, providers, memory |
| Send a message, stop a run, emergency stop | Lift the emergency stop |
| Answer a question with "Allow once" or "Deny" | "Always allow", raising a level, choosing a folder |
| See the diff or the full command before answering | Downloading files from the computer |

Each device has a second switch, off at first: "may answer permission questions". Every answer is logged with the device name.

### Pairing

1. The user opens "Connect phone". Sky shows a QR code with the address and a random code (128 bits, one use, two minutes).
2. The phone opens the page. The computer shows the device and asks for confirmation.
3. The phone gets a random token in a cookie (`HttpOnly`, `SameSite=Strict`, `Secure`). Sky stores only its hash.

Tokens expire after 30 days without use. Each device can be removed, which also closes its open connections.

### Transport

A phone browser accepts a page from a private address over HTTPS only with a certificate it trusts. That leaves these ways:

| Way | Protection | Effort for the user |
|---|---|---|
| **A. Private VPN** (WireGuard or a product built on it), Sky listens only on the VPN address | strong, works away from home | set up the VPN once |
| **B. Own certificate in the home network** | encrypted, but the first visit shows a warning, and an attacker in the network could sit in between at that moment | accept the warning |
| **C. Plain HTTP in the home network** | none | none |

Proposal: **A** recommended, **B** possible with a clear text, **C** never. Inside a VPN tunnel plain HTTP would be encrypted by the tunnel, but the browser then treats the page as insecure and refuses the `Secure` cookie; the prototype has to show which certificate path works on iOS and Android.

### Defence

- Check `Host` and `Origin` on every request (DNS rebinding, foreign websites).
- Limits per address: failed pairing codes, open connections, message size.
- The page is part of the program: strict CSP, no outside content, chat text rendered with the same rules as in the app.
- Sky's emergency stop also closes the listener.

## Limits

- No push messages: they need a server at the platform vendor. The page shows open questions when it is opened.
- The computer must be awake.
- Outside the home network only way A works.

## Order of work

1. Interface and token store in Rust with tests; listener only on `127.0.0.1`.
2. Page with chat list, chat and question.
3. Transport prototype on a real iPhone and Android phone. The project has none for tests, so the owner has to do this step.
4. Security review, then other addresses than `127.0.0.1`.

## Alternatives

- **Relay server:** easy for the user, but it needs operation, money and trust, and would be the first place outside the computer that sees chats.
- **Messenger bot:** the messenger's operator sees everything.
- **Native app:** solves certificates and push, but needs two more apps and store accounts.

# User guide

How to use projects, the message queue, tools, tool servers and the usage counts. Installing Sky and connecting a model are described in [SETUP.md](SETUP.md), providers in [PROVIDERS.md](PROVIDERS.md).

The texts below use the English labels. The interface is also available in German (Settings › General › Language). The main steps were tried in the built app on Linux (X11) with a local model: a project with a folder, two queued messages, a tool question, a tool server, a monthly limit, and a task folder at all three levels with undo. Not tried by hand: **Check credit** with a real key, servers with variables, and all of it on Windows, macOS or Wayland. The automatic tests cover these parts with stand-ins.

## Projects

A project groups chats and gives them common instructions.

1. Open the chat list and choose **New project**.
2. Enter a name. Instructions and a folder are optional.
3. Use the **+** next to the project to start a chat in it. To move an existing chat, open its **…** menu and choose **Move to project**.

- The instructions are sent with every message of the project's chats, after your general system prompt. With a cloud provider they go there too.
- The folder gives the model no access. While tools are on, the model is told its path, and Sky still asks before anything in it is read.
- The search in the chat list also finds projects by name.
- Deleting a project keeps its chats. They no longer use its instructions. The folder on disk is not touched.

## Writing while a reply runs

Press Enter (or the queue button) while the model answers. The message waits above the input field and is sent when the reply is complete. Several messages are sent in order.

- Waiting messages can be edited or removed.
- After a stop, an error, or a change of provider or model, they wait for **Send now**. Sky never sends a waiting message to another model by itself.
- They are kept in memory only and are gone when Sky quits.

## Tools in the chat

Tools let a model check the time, list folders and read text files. They are off until you turn them on under **Settings › Tools**. The model must support tools; most small local models do not.

- The **Tools** button below the input field turns them off for one chat.
- Sky sees only your home folder here, and never places that hold credentials or its own data.
- A reply lists the tools it used. **Not allowed**, **Not found** or another reason appears next to a step that did not work.

### Working in a folder

With a task folder the model can change text files, not only read them. Tools must be on.

1. Choose the folder button below the input field. The text says who receives what the model reads: nobody outside this computer with a local model, otherwise the named provider.
2. Pick the folder. The home folder itself, whole drives and places with credentials are refused.
3. Choose what the model may do. You can change it at any time, also while it works.

| Level | Reading in the folder | Changing files in the folder |
|---|---|---|
| **Plan** | without asking | never |
| **Ask** | without asking | Sky shows each change and asks |
| **Accept edits** | without asking | without asking |

- Files that can start programs by themselves ask at every level: names with a leading dot (except `.gitignore` and `.editorconfig`), executable files and some build server files. Build scripts such as `package.json` are not among them. Look at them before you build.
- The panel above the input field lists the files that were really changed. Trust that list more than the model's own summary.
- **Undo** puts one file back, **Undo all** the whole task. A file that was changed by someone else since is left alone.
- **Close folder** ends the access. The changes can still be undone for 30 days, also after a restart: open the folder button again and choose **Show**.
- **Add to reply** next to a waiting message gives it to the model while it works. If the reply ends first, it is sent as the next message.
- The folder belongs to one chat and is closed when Sky quits or after the emergency stop.
- With a new provider Sky asks before it sends anything from the folder there, until you allow it.

### Questions

Before a tool opens a folder or a file, Sky asks. The question names the place, the risk and, with a cloud provider, who receives the content.

| Answer | Effect |
|---|---|
| **Allow once** | This one time |
| **Allow for this session** | Until Sky quits |
| **Always allow** | Until you revoke it. For a folder this covers everything inside |
| **Deny** | Not this time |
| **Always deny** | Not again, without asking |

- No answer counts as a no. The question shows how much time is left.
- Longer permissions are not offered when the content goes to a cloud provider or when the chat already holds text from files or web pages. Such text can contain instructions for the model.
- For half a second after a question appears it cannot be allowed, so that a click meant for something else does not answer it.
- **Settings › Permissions** lists what you allowed and the recent decisions. You can revoke each one there.

The emergency stop (tray menu, or the shortcut shown under **Settings › Permissions**) ends running replies and tool servers and refuses everything until you resume.

## Tool servers

A tool server is a program that gives the model more tools through the Model Context Protocol (MCP), for example for a database or an issue tracker.

**A server runs with your rights, and Sky cannot limit or check it.** Connect only servers you trust.

1. Under **Settings › Tools** choose **Add server**.
2. Enter a name, the command and its arguments, one per line. If the server's instructions show a JSON block with `mcpServers`, open **Fill in from JSON**, paste it and choose **Fill in the form**.
3. Access keys belong under **Variables**. Their values are stored in the credential store of your system and are not shown again.
4. Choose **Add**, then **Start**. A window of the system shows the exact command. Check it before you confirm; an answer in the first second does not count.

- The first start can take over a minute, because runners such as `npx` and `uvx` download the server then. **Stop** also ends a start.
- `npx` needs Node.js and `uvx` needs uv; Sky does not install them.
- Sky asks before each use of a tool unless you allowed that tool for good. The question shows the arguments.
- No server starts together with Sky. After a restart all are off.
- Every running server makes each request longer, because the model is told about all its tools. With a local model on a slow computer it is worth stopping servers you do not need.
- Only servers on this computer that talk over standard input and output work, not servers reached by a web address.
- Removing a server deletes its stored values and the permissions for its tools.

## Usage and monthly limits

Sky counts requests and tokens per provider and model on this device. It stores no text with the counts.

- The ring next to the model picker shows how much of your own monthly limit for the current provider is used. A click opens the tokens per model for today, this week and this month.
- **Settings › Usage** has the full table. There you can enter a limit per provider, for example `500k` or `2M`.
- When a limit is reached, Sky sends nothing more to that provider until the next month. The message stays in the chat with a link to change the limit. A request that is already running is not cut off, so the count can end above the limit; a reply that uses tools stops before its next step.
- Limits count tokens, not money. A cost appears only when the service reports one.
- Requests without token counts, such as stopped replies, are listed separately and do not count towards the limit.
- **Check credit** asks the service about your key, only when you click. Not every service answers.

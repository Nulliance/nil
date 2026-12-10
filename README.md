<p align="center">
  <img src="src-tauri/icons/128x128.png" alt="Nil Agent" width="96" height="96">
</p>

# Nil Agent

A local-first desktop AI agent and persistent bot teammates. Your
conversations, memory and settings live in plain files on your own computer,
and the only network traffic is to the model, search and chat services you
choose.

- **Agent chats**: give an agent a folder and a task. It reads, searches and
  edits files, runs commands, browses the web and shows each step as it works.
  Edits and commands ask first by default, and every file change can be
  reverted.
- **Bots**: persistent AI teammates with a name, a job, their own instructions,
  workspace, model and permissions. They remember across conversations and run
  on schedules, even when you are not looking.
- **Groups**: put several bots in one conversation. They see each other's
  replies and can hand work to one another.
- **Any model**: Anthropic, OpenAI, Google Gemini, an OpenCode Go plan, your
  Claude or ChatGPT plan through the Claude Code or Codex app, any
  OpenAI-compatible endpoint, or a local server such as Ollama, LM Studio, vLLM
  or llama.cpp. Local models are discovered automatically.
- **Native and small**: one Rust application (a Leptos interface compiled to
  WebAssembly inside a Tauri 2 shell). No Electron, no account, no database, no
  telemetry.

<table>
  <tr>
    <td align="center">
      <img src="docs/screenshot-modern-dark.png" alt="The Nil Agent dashboard in the Modern skin (dark mode)">
      <br><sub><b>Modern</b> skin — Dark</sub>
    </td>
    <td align="center">
      <img src="docs/screenshot-modern-light.png" alt="The Nil Agent dashboard in the Modern skin (light mode)">
      <br><sub><b>Modern</b> skin — Light</sub>
    </td>
  </tr>
  <tr>
    <td align="center">
      <img src="docs/screenshot-dark.png" alt="The Nil Agent dashboard in the Classic skin (dark mode)">
      <br><sub><b>Classic</b> skin — Dark</sub>
    </td>
    <td align="center">
      <img src="docs/screenshot-light.png" alt="The Nil Agent dashboard in the Classic skin (light mode)">
      <br><sub><b>Classic</b> skin — Light</sub>
    </td>
  </tr>
</table>

Installers are built for Windows, macOS (Apple Silicon) and Linux from the
[Releases page](https://github.com/Nulliance/nil/releases).

## Start here

| I want to… | Go to |
|---|---|
| Install it | [Install](#install) |
| Learn how to use it | [Using Nil Agent](#using-nil-agent) |
| Connect a model or a local server | [Connect a model](#connect-a-model) |
| Control what the agent may do | [Permissions and safety](#permissions-and-safety) |
| Create a bot, a group or a schedule | [Bots](#bots), [Groups](#groups), [Schedules](#schedules) |
| Add tools with MCP, web search or chat-app updates | [Tools and integrations](#tools-and-integrations) |
| Build it from source | [Build from source](#build-from-source) |
| Fix a problem | [Troubleshooting](#troubleshooting) |
| Understand what stays on my computer | [How your data is handled](#how-your-data-is-handled) |
| Set your name and instructions for every chat and bot | [Personalization](#personalization) |
| Look up settings, tools, shortcuts or the architecture | [Reference](#reference) |
| Report a security problem | [Security](#security): email, never a public issue |
| Contribute | [Contributing](#contributing) |
| See the license | [MIT](LICENSE) |

## Install

Download the installer for your system from the
[Releases page](https://github.com/Nulliance/nil/releases):

| System | File | Notes |
|---|---|---|
| Windows 10 or 11 | `.exe` (NSIS) or `.msi` | The `.exe` installs for the current user only and needs no administrator rights. Needs the Microsoft Edge WebView2 runtime, which Windows 11 and current Windows 10 already include. |
| macOS | `.dmg` | Apple Silicon (M-series) only for now. |
| Linux | `.AppImage` or `.deb` | Needs WebKitGTK 4.1. The `.deb` pulls it in; for the AppImage, run `chmod +x` on it first. |

**These builds are not code-signed yet**, so your system will warn you the
first time:

- **Windows (SmartScreen):** choose **More info**, then **Run anyway**.
- **macOS (Gatekeeper):** right-click the app and choose **Open**. If macOS
  says the app is damaged, run
  `xattr -cr "/Applications/Nil Agent.app"` and open it again.
- **Linux:** no warning.

Each release is built by the public
[Release workflow](.github/workflows/release.yml) from the tagged source, so
you can also [build it yourself](#build-from-source).

On first launch, [connect a model](#connect-a-model). That is the only setup
needed.

## Using Nil Agent

The rail on the left holds everything: **Dashboard**, **Chats**, **Bots**,
**Schedules**, **Capabilities**, **Memory** and **Settings**. Press
**Ctrl+K** (**Cmd+K** on macOS) from anywhere to jump to any chat, bot, group,
page or settings section. It also finds words in your messages and the agent's
replies, in every conversation, starting with the one you have open; choose a
message to go to it. **Ctrl+F** opens the same finder.

### Chats

A chat is a one-off conversation with the agent in a folder you choose.

1. Choose **New chat** (**Ctrl+N**), pick a workspace folder and a model, and
   describe what you want.
2. For anything non-trivial the agent writes a short **plan** first and ticks
   off steps as it goes. Simple questions skip the plan.
3. Each tool call appears as a step you can open to see what the agent ran
   and what came back. Reasoning from models that expose it is shown in its
   own block, and replies stream as they are written.
4. File edits appear as changes with a line diff. **Revert** puts the file back
   as it was (a file the agent created is removed again).
5. When the agent needs permission, an **Ask** card appears in the
   conversation, and a desktop notification if the window is in the
   background. Answer it and the agent carries on.

Type **/** at the start of the message box for a command:

| Command | What it does |
|---|---|
| `/compact` | Summarise earlier turns to free up context. |
| `/new` | Start a fresh chat. |
| `/stop` | Stop the current reply. |
| `/memory` | Open **Memory**. |
| `/settings` | Open **Settings**. |

In a bot's or a group's conversation, only `/compact` and `/stop` are offered.
Use the arrow keys to choose, **Enter** to run and **Tab** to complete.

If you send a message while the agent is still working, it is **queued** and
runs next, or, if you choose **Steer** in Settings, it is slipped in ahead of
the queue so the agent can change course. **Esc** in the message box stops the
current run.

**Images and files.** Attach files with the paperclip, drop them on the
message box, or paste a screenshot. Images (PNG, JPEG, GIF, WebP) and PDFs go
to the model as they are, for it to look at. Small text files are written into
the message, and anything else is named with its path so the agent can open it
with its tools. Pasted images are kept in the `attachments` folder inside the
data folder. Click an image in a conversation to see it full size. PDFs go to
Anthropic, OpenAI and Google models; other models are told a PDF was attached
and read it with their tools if they can. A model that cannot see images will
say so, or its provider will refuse the request.

**What the agent shows you.** Replies can hold images, from the web or from
files on your computer, drawn in the conversation, and links to files that open
in their own app. The agent can also look at images and PDFs in the workspace
itself. Code blocks are colored by language (Rust, JavaScript and TypeScript,
Python, C and C++, Java, Kotlin, C#, Go, Swift, Ruby, shell, PowerShell, SQL,
Lua, HTML, CSS, JSON, YAML and TOML) and have a **Copy** button.
Math written in TeX is drawn as math: `$…$` or `\(…\)` within a line, and
`$$…$$`, `\[…\]` or a `math` code block set apart. Fractions, roots, sums
and integrals, matrices, cases, Greek letters and the usual symbols are
covered; a dollar amount such as $5 stays as written.

**Voice input.** Press the microphone beside **Attach files**, speak, and press
it again when you are done. What you said is written into the message box for
you to check before sending; **Esc** or the close button throws the recording
away. A speech service writes it down, chosen in **Settings → General → Voice
input**. **Automatic** uses the first one already set up: your OpenAI key, then
your Google key, then the custom endpoint, then a local server that speaks
OpenAI's API (such as a Whisper server; Ollama has no speech models).

**Branch in new chat.** Right-click a message in a chat (or select it and
press **Enter**) and choose **Branch in new chat** to start a new chat holding
the conversation up to that message, to take it another way without losing the
original.

Chats keep their usage (tokens in and out, tokens served from the provider's
cache, and time) so you can see what a conversation cost. Chats can be pinned,
filed into categories and renamed from the sidebar's right-click menu.

### Bots

A bot is a persistent teammate rather than a one-off conversation. Create one
from **New bot** and give it:

| Field | What it does |
|---|---|
| **Name and colour** | How it appears in the sidebar and in groups. |
| **Job** | One line that says what it is for. It is part of the bot's prompt. |
| **Instructions** | Standing instructions, on top of your [personal ones](#personalization). |
| **Workspace** | The folder it works in. |
| **Model** | Its own model, independent of the app default. |
| **Permissions** | Whether it may edit files, run commands and use the web without asking. |
| **Capabilities** | Which of the tool families below it may use. |

A bot has one long-running conversation. When it grows long, older messages
are summarised into a checkpoint, but nothing is lost: the bot can search its
own earlier history and read exact passages back when it needs them. Bots
also keep **memory**: short facts they decide are worth remembering, which you
can read, edit and delete in **Memory**.

### Groups

**New group** (**Ctrl+Shift+N**) puts several bots in one conversation. Each
bot sees what its teammates said, labelled by who said it, and answers as
itself. A bot can **hand off** a task to another bot, which arrives in that
bot's own conversation with a note saying where it came from.

Type **@** and a bot's name to address one bot, or **@all** for everyone.

### Schedules

A schedule runs a bot's task at times you set, using a standard five-field
cron expression such as `0 9 * * 1-5` (09:00 on weekdays). Create schedules in
**Schedules**, or just ask a bot to make one: it can list, create and
switch schedules itself.

- Scheduled runs wait their turn behind your own conversations and never
  interrupt what you are doing. At most **2** run at once by default.
- With **Run schedules while app is in tray**, the app keeps working after you
  close the window. Quit it from the tray icon to stop everything.
- **Quiet hours**, when switched on (22:00 to 08:00 by default), pause
  schedules overnight.
- **Catch up missed schedules on launch** runs, once, anything that came due
  while the app was closed.
- You are notified when a schedule finishes or fails.

### Subagents

For a big job, the agent can start up to **4** subagents at once (a setting).
Each gets a role and a prompt, works on its own part with its own steps, and
returns a summary. You can open one to watch it and send it a message. Turn
them off in **Settings → Memory, subagents & schedules**.

### Agent capabilities

**Agent capabilities** switches whole families of tools on or off, for the app
and per bot:

| Capability | What it allows |
|---|---|
| **Files** | Read, search and edit files in the workspace. |
| **Terminal** | Run commands and read what they print. |
| **Web search** | Look things up and cite where they came from. |
| **Browser** | Open pages and fill in forms. |
| **Messages** | Send you updates in a chat app. |
| **Schedules** | Start work at times you set. |

## Connect a model

Open **Settings → Providers & API keys**.

| Provider | What to enter |
|---|---|
| **Anthropic** | An API key from the Anthropic console. |
| **OpenAI** | An API key from the OpenAI platform. |
| **Google** | A Gemini API key from Google AI Studio. |
| **OpenCode Go** | An OpenCode API key covered by your Go plan (your personal key or a service account key). The base URL is `https://opencode.ai/inference/go`. **Test connection** checks the key and loads Go's chat models into the picker; they also load at startup once a key is saved. Go replies count toward your plan's 5-hour, weekly and monthly limits, and output is capped at 64K tokens per reply so every Go model accepts it. |
| **Claude Code** or **Codex** | Nothing. Install the official `claude` or `codex` program and sign in once by running it in a terminal; the app finds it by itself, or you can give its path. Replies then come from your Claude or ChatGPT plan. The picker lists each program's models by name: Claude Opus, Sonnet and Haiku for Claude Code, and the models Codex offers your plan. The program runs each turn with its own tools in the chat's folder, under the chat's permissions. It cannot stop to ask, so anything that would need asking is declined. Nil Agent never reads or copies its sign-in. Both are switched off until you turn them on. |
| **Custom endpoint** | Any OpenAI-compatible base URL and key (OpenRouter, a company gateway, and so on). Switched off until you fill it in. |
| **Local server** | Nothing, if it is on the default port. Ollama is expected at `http://localhost:11434`. Choose **OpenAI-compatible** to use LM Studio, vLLM or llama.cpp instead. For Ollama, **Context length** (32K tokens by default) sets how much of a conversation a model holds, never more than its own limit; more needs more memory. |

Each provider has a **Test connection** button that checks the key and lists
the models it can see, with the response time. With **Look for local models
when the app starts** on, models installed on your local server show up in the
picker by themselves.

Then in **Settings → Models & generation**:

- **Default model** and **Utility model** (a cheaper model for small chores:
  chat titles and extracting durable facts when a conversation is compacted).
  Star favourites to keep them at the top of the picker.
- **Reasoning**: Off, Low, Medium (default) or High. It can also be set from
  the model picker in the message box. For a model that takes it, the picker
  shows an **Effort** column and the model button shows the effort beside the
  name. Claude through Anthropic's API takes all four. OpenAI's reasoning
  models (the o-series and GPT-5 onwards), Claude Code and Codex always
  reason, so they take Low to High, and run at Low when it is Off. Gemini 3
  and later take it as a thinking level (Gemini 3 Pro has no Medium, so it
  runs at High), and Gemini 2.5 as a budget of thinking tokens; either way you
  see a summary of its thinking. Local gpt-oss models through Ollama take Low
  to High as well. Other models ignore it, and the picker leaves it out.
- **Response style**: Focused, Balanced (default) or Creative.
- **Context window**: each model's own window, as its provider reports it.
  **Context window when unknown** (256K by default) covers models whose
  provider does not say. **Output limit** is 32K tokens by default.
- **Custom models** for names the app does not know yet.

Models are routed to the provider that matches their name. For example, a
`claude-…` model goes to Anthropic, a `gpt-…` model to OpenAI, and open-weight
names such as `gpt-oss-…` to your local server. Models listed under OpenCode Go
carry an `opencode-go/` prefix (for example `opencode-go/kimi-k3`) and always go
to Go, even when Anthropic or OpenAI sell a model of the same name.

## Permissions and safety

An agent that can edit files and run commands needs limits. Nil Agent's
defaults are cautious, and you can loosen them per bot.

In **Settings → Permissions & safety**, **Without asking** offers three modes
for chats and new bots: **Ask first** (the default), **Edit freely** and
**Full auto**, or your own mix of the switches below. Each bot can be changed
on its own page.

| Action | Default | Setting |
|---|---|---|
| Edit or create files | **Ask** | **Edit files** |
| Run commands | **Ask**, except the always-allowed list | **Run commands** |
| Search and read the web | Allowed | **Search and read the web** |
| Send messages to a chat app or webhook | **Ask** | **Send messages to people without asking** |
| Touch files outside the workspace | **Blocked** | **Keep edits inside allowed folders** |

- **Workspace only.** File tools stay inside the workspace and any extra
  allowed folders you add. Paths matching the ignore list (`.git`,
  `node_modules`, `target`, `.env` by default) are skipped.
- **Always allowed.** A command that **starts with** `git status`,
  `git diff`, `cargo test` or `cargo check` runs without asking. Add your own,
  and keep them narrow: the match is on the start of the command line, so
  a short prefix such as `git` or `npm` would let anything after it run
  unprompted.
- **Never run.** A command that **contains** `rm -rf`, `sudo` or
  `format` anywhere is refused outright, even in **Full auto**. Add your own. It is a safety net,
  not a sandbox: it cannot recognise every dangerous command.
- **Limits.** The agent checks in with you after **25** steps and stops a
  command after **120 s** by default (at most 600 s), so a runaway agent stops
  by itself.
- **MCP tools are not covered** by these rules; see [MCP servers](#mcp-servers).
- **Subagents** inherit the permissions of the agent that started them. If you
  turn inheritance off, they ask for approval for everything.

A permission request shows what is about to happen: the command to run, or
the action and its target.

## Tools and integrations

### Built-in tools

The agent works through a fixed set of tools, shown as steps in the
conversation. The full list is under **Built-in tools** in [Reference](#reference).

### Web search

Choose the search service in **Settings → Tools & MCP servers**:

| Service | Key needed |
|---|---|
| **Parallel** (default) | No. Queries go to Parallel's public search service. |
| **TinyFish** | Yes (it has a free tier) |
| **Built-in** | No, but it returns only quick instant answers |
| **Brave Search** | Yes |
| **Tavily** | Yes |
| **SearXNG** (your own instance) | A base URL |

Searches go to the service you choose, so choose **SearXNG** (your own
instance) or turn off **Web search** if queries must not leave your network.

Pages are fetched by the app itself, straight from your computer, whichever
search service you choose. The agent reads a long page in parts, as far as it
needs. With the **Browser** capability on, it can also read a page's forms and
links, submit a form, or open a link in your normal browser.

### MCP servers

Nil Agent is an [MCP](https://modelcontextprotocol.io/) client. Add servers
under **Settings → Tools & MCP servers** and their tools become available to
the agent next to the built-in ones.

| Transport | Fields |
|---|---|
| **Stdio** | A command, its arguments and any environment variables. |
| **HTTP/SSE** | A URL. |

Stdio servers run as your user with whatever access you give them, and
**MCP tool calls run without a permission prompt**: the permission rules above
cover the built-in tools only. Only add servers you trust, and switch a server
off when you are not using it.

### Updates in a chat app

With the **Messages** capability on, the agent can send you a short update
when a long job or a schedule finishes. Choose where in **Settings →
Tools & MCP servers**: a desktop notification (default), **Slack**, **Discord**
or **Telegram**, or any **webhook** URL that accepts a JSON `POST`. Slack,
Discord and webhooks need a URL; Telegram needs a bot token and a chat ID.
Sending to anything other than the desktop asks first, unless you turn on
**Send messages to people without asking**.

## Personalization

In **Settings → General & appearance → Personalization**, give your name and
**Instructions for everything**: how you like things done, in your own words.
They apply to every chat, every bot and every subagent, and a bot's own
instructions come on top of them.

## Appearance, tray and shortcuts

- **Theme:** System, Light or Dark. **Skin:** Modern (the default) or Classic.
- **Color:** Standard, Indigo, Ocean, Forest, Plum or Sand, each in light and dark.
- **Background:** your own picture behind the main area.
- **Tray:** the app can keep running in the system tray, and start at login.
  Both are optional, in **Settings → General & appearance**.
- **Notifications:** for permission requests, finished schedules and faults,
  each switched on or off separately.

| Shortcut | Action |
|---|---|
| **Ctrl/Cmd + K** or **Ctrl/Cmd + F** | Find a chat, bot, group, page, setting or message |
| **Ctrl/Cmd + =** / **Ctrl/Cmd + -** | Make the whole interface larger or smaller (remembered) |
| **Ctrl/Cmd + 0** | Back to normal size |
| **Ctrl/Cmd + N** | New chat |
| **Ctrl/Cmd + Shift + N** | New group |
| **Ctrl/Cmd + ,** | Settings |
| **Enter** | Send (or **Ctrl/Cmd + Enter**, if you turn off **Send on Enter**) |
| **Shift + Enter** | New line in the message |
| **/** | Commands, at the start of a message (see [Chats](#chats)) |
| **@** | Address a bot in a group (see [Groups](#groups)) |
| **Esc** | Stop the current run, throw away a voice recording, or close a menu |

## Build from source

You need [Rust](https://rustup.rs/) (stable), plus:

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
cargo install tauri-cli --version "^2" --locked
```

and your platform's Tauri prerequisites:

- **Windows:** Visual Studio Build Tools with the **Desktop development with
  C++** workload, and the WebView2 runtime. Without the C++ workload the build
  stops with `linker 'link.exe' not found`.
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Linux (Debian/Ubuntu):**

  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf
  ```

Then:

```sh
git clone https://github.com/Nulliance/nil.git nil-agent
cd nil-agent
cargo tauri dev        # the full desktop app, with live reload
cargo tauri build      # optimised installers for your platform
```

`cargo tauri build` writes the installers to `target/release/bundle/`.

To work on the interface alone, run `trunk serve` and open
[http://localhost:14210](http://localhost:14210). It runs in **browser preview
mode**, with no Rust backend and settings kept in the browser's local storage.

### Make a release

1. Change the version in `Cargo.toml` (`[workspace.package]`) and in
   `src-tauri/tauri.conf.json`, and commit.
2. Tag and push it:

   ```sh
   git tag v0.2.0
   git push origin v0.2.0
   ```

3. The [Release workflow](.github/workflows/release.yml) builds Windows, macOS
   and Linux installers and attaches them to a **draft** release. Review it,
   then publish.

You can also run the workflow by hand from the Actions tab to test the build
without a tag.

Once a release is published, the app finds it: it looks for a newer release
once a day (and from **Settings → Data & System → Updates → Check now**),
says when one is out, and opens its page to download the installer. The
repository must be public for the app to see its releases.

## Troubleshooting

| Problem | What to do |
|---|---|
| Windows says "Windows protected your PC" | The installer is not code-signed yet. Choose **More info**, then **Run anyway**. |
| macOS says the app is damaged or from an unidentified developer | Right-click the app and choose **Open**, or run `xattr -cr "/Applications/Nil Agent.app"`. |
| The AppImage does nothing on Linux | Run `chmod +x` on it, and install `libwebkit2gtk-4.1` and FUSE 2 if your distribution does not include them. |
| A provider says "unauthorized" or lists no models | Open **Settings → Providers & API keys**, paste the key again and press **Test connection**. Check that the provider is switched on. |
| No local models appear | Start the server first. For Ollama, check that `http://localhost:11434` opens in a browser. For LM Studio or vLLM, choose the **OpenAI-compatible** protocol and enter the server's address. Then restart the app or press **Test connection**. |
| Voice input says it needs a speech service | Add an OpenAI or Google key in **Settings → Providers & API keys**, or choose a service in **Settings → General → Voice input**. |
| Voice input says microphone access was turned down | Allow the microphone for Nil Agent in your system's privacy settings (on Windows, **Settings → Privacy & security → Microphone**), then try again. |
| A model name is not recognised | Add it under **Custom models** and choose its provider. |
| The agent says a command was blocked | It matched the **Never run** list (`rm -rf`, `sudo`, `format` by default). Edit the list in **Settings → Permissions & safety**, or run the command yourself. |
| The agent says a path is outside the workspace | Add the folder under **Additional allowed folders** in **Settings → Workspace & shell**, or change the chat's workspace. |
| The agent stopped after many steps | It reached **Steps before checking in** (25 by default). Say "continue", or raise the limit. |
| Closing the window did not quit the app | It is running in the system tray so schedules can run. Quit from the tray icon, or turn off **Keep running in system tray**. |
| A schedule did not run | Check that its bot is switched on, that the app is running (or in the tray), and that **Quiet hours** are not active. Enable **Catch up missed schedules on launch** to run ones missed while closed. |
| `link.exe not found` or a linker error when building | Install the Visual Studio C++ build tools (see [Build from source](#build-from-source)). |
| `There is not enough space on the disk` when building | Rust builds are large. `cargo clean` removes the `target/` folder, which can reach tens of gigabytes. |
| The app misbehaves after an upgrade | Quit it, then rename `settings.json` in the data folder and start again. Your conversations in `state.json` are untouched. |
| Something else went wrong | Set the log level to **Debug** in **Settings → Data & system**, reproduce it, and read the log file in the data folder. **Open folder** is on the same page. |

## How your data is handled

**Everything is local.** Conversations, bots, memory, schedules and settings
are JSON files in your data folder, written atomically, so a crash cannot
leave a half-written file. There is no Nil Agent server, no account, no
analytics and no telemetry.

**What does leave your computer:**

- **Your messages and any file contents the agent reads** go to the model
  provider you chose. A local server on your own machine keeps them on your
  machine. Read the provider's privacy terms for the rest.
- **Web searches** go to the search service. **Pages the agent fetches** are
  requested from your computer, so only those sites see them.
- **Attachments** go to the model provider with your message, and again with
  later messages in the same conversation, as the conversation so far does.
- **Voice input** recordings go to the speech service you chose. The
  microphone is only on while you are speaking into the message box.
- **Updates** go to the chat app or webhook you configured, if any.
- **MCP servers** receive whatever the agent sends to their tools.
- **Looking for app updates** asks GitHub for the project's newest release,
  once a day. It is the same request for everyone and sends nothing about you.
  Switch it off in **Settings → Data & System → Updates**.

**Where your API keys are stored.**

- **Windows:** encrypted at rest with the Windows Data Protection API (DPAPI),
  tied to your user account.
- **macOS and Linux:** stored in `settings.json` as plain text, in a file only
  your user can read. Anyone who can read your home folder, or a backup of
  it, can read the keys. Keep it out of shared folders and cloud sync.
- **Export:** **Settings → Data & system → Backup & portability** exports
  your settings with the keys **removed**, unless you tick **Include API keys
  in export**.

**What the agent can reach.** Within the permission rules above, it acts with
your user's rights: commands it runs are your commands. Review what it asks
for. Do not point an agent at a folder containing secrets you would not paste
into the model's provider, and keep files such as `.env` on the ignore list.

**Undo.** Every file edit is recorded with the file's previous content, so
**Revert** can put it back. It does not undo what a command did, so look at
commands before you approve them.

## Reference

<details>
<summary><strong>Built-in tools</strong></summary>

| Capability | Tools |
|---|---|
| Files | `read_file`, `write_file`, `edit_file`, `list_files`, `search_files` |
| Terminal | `run_command` |
| Web search | `web_search`, `fetch_url` |
| Browser | `browse_page`, `submit_form`, `open_url` |
| Messages | `send_message_update` |
| Schedules | `list_schedules`, `create_schedule`, `toggle_schedule` |
| Planning and memory | `update_plan`, `remember_fact` (when memory is on) |
| Subagents | `spawn_subagent` (when subagents are on) |
| Bots | `search_history`, `read_history`, `handoff_to_bot` |

Tools from MCP servers appear alongside these, named
`mcp__<server>__<tool>`.

</details>

<details>
<summary><strong>Settings and defaults</strong></summary>

| Area | Setting | Default |
|---|---|---|
| General | Send on Enter | On |
| General | While the agent is busy | Queue |
| General | Voice input | Automatic, each service's usual speech model |
| General | Stream replies, show token usage | On |
| General | Notifications (permissions, schedules, faults) | On |
| General | Launch Nil Agent at login | Off |
| General | Keep running in tray | On |
| Models | Reasoning | Medium |
| Models | Response style (temperature) | Balanced (0.6); Focused 0.2, Creative 1.0 |
| General | Your name, instructions for everything | Empty |
| Models | Context window | Each model's own; 256,000 tokens when unknown |
| Models | Output limit | 32,768 tokens |
| Models | Local context length (Ollama) | 32,768 tokens |
| Workspace | Shell | System default (or PowerShell, Bash, Zsh) |
| Workspace | Ignored patterns | `.git`, `node_modules`, `target`, `.env` |
| Permissions | Mode | Ask first |
| Permissions | Edit files, run commands, send messages without asking | Off |
| Permissions | Search and read the web without asking | On |
| Permissions | Keep edits inside allowed folders | On |
| Permissions | Steps before checking in / command time limit | 25 (1 to 50) / 120 s (5 to 600 s) |
| Permissions | Always allowed | `git status`, `git diff`, `cargo test`, `cargo check` |
| Permissions | Never run | `rm -rf`, `sudo`, `format` |
| Memory | Global memory, remember from chats and bots, daily work log | On |
| Memory | Most remembered facts | 500 |
| Schedules | Run in background / catch up missed / quiet hours | On / Off / Off (22:00 to 08:00) |
| Schedules | Concurrent scheduled runs | 2 |
| Subagents | Enabled / concurrent / inherit permissions | On / 4 / On |
| Search | Provider | Parallel |
| Data | Log level | Info |
| Data | Data folder | `~/.nil-agent` |

</details>

<details>
<summary><strong>Data folder</strong></summary>

The data folder is `.nil-agent` in your home folder. **Settings → Data &
system → Open folder** opens it. If you used a version from before the rename
to Nil Agent, the app moves your old `.null-agent` folder to this name the
first time it starts, and keeps using the old one if the move fails.

| File | Contents |
|---|---|
| `settings.json` | Settings, including provider keys (see [How your data is handled](#how-your-data-is-handled)). |
| `state.json` | Bots, conversations, schedules, memory and the work log. |
| `nil-agent.log` | Diagnostic log, at the level you chose. Rotated to `nil-agent.log.old` when it grows. |

Copy the folder to back up or move your installation. Quit the app first.

</details>

<details>
<summary><strong>Architecture</strong></summary>

| Component | Specification |
|---|---|
| Interface | [Leptos](https://leptos.dev/) 0.8 (client-side rendering), compiled to WebAssembly and built by [Trunk](https://trunkrs.dev/). Component kit, motion and markdown renderer are in-repo. |
| Desktop shell | [Tauri](https://tauri.app/) 2, with a single `main` window, a system tray and an embedded copy of the built interface. |
| Backend | Async Rust on Tokio, with `reqwest` for HTTP. Streaming clients for Anthropic, OpenAI, Google Gemini and OpenAI-compatible (including OpenCode Go) or Ollama endpoints, and the `claude` and `codex` programs driven in non-interactive mode. |
| Agent loop | Tool-calling loop with a step budget, context pruning that protects recent tool output, checkpoint-based compaction, and provider prompt caching (cache breakpoints for Anthropic, cache keys for OpenAI-compatible APIs). |
| Tools | In-process workspace, shell, web and browser tools, plus an MCP client for stdio and HTTP/SSE servers. |
| Scheduler | Dependency-free five-field cron parser, checked every 30 seconds, with quiet hours, a background queue and missed-run catch-up. |
| Persistence | Atomic JSON files in the data folder. No database. |
| Secrets | Windows DPAPI on Windows; owner-only file permissions on Unix. |
| Security boundary | Strict Tauri content security policy (no remote scripts), a single capability set for the `main` window, and the permission engine described above. |
| Workspace crates | `ui/` (`nil-ui`) and `src-tauri/` (`nil-desktop`), with the Rust release profile tuned for size (`opt-level = "s"`, thin LTO). |

The interface and backend share one JSON protocol, defined in
[`src-tauri/src/protocol.rs`](src-tauri/src/protocol.rs) and mirrored in
[`ui/src/backend.rs`](ui/src/backend.rs).

Repository layout:

```text
ui/             Leptos frontend (components, app screens, styles, fonts, logos)
docs/           Screenshots for this README
src-tauri/      Tauri backend (agent, providers, tools, MCP, scheduler, state)
.github/        CI and release workflows
```

Stylesheets may only use the design tokens in
[`ui/styles/tokens.css`](ui/styles/tokens.css), which a test
(`ui/tests/consistency.rs`) enforces.

</details>

<details>
<summary><strong>Development and tests</strong></summary>

```sh
cargo test --workspace
cargo check --target wasm32-unknown-unknown -p nil-ui
```

The tests cover the cron parser, prompt construction and pruning, the provider
request builders (including cache breakpoints), the permission rules for
subagents, the queue and steering order, the Markdown renderer, the UI motion
logic and the CSS design-token consistency check. CI runs both commands on
every push and pull request.

**Settings → Data & system → Component reference** opens a live catalogue of
every interface component.

</details>

## Security

Nil Agent runs commands and edits files on your behalf, so security reports
matter. **Email [hi@jacobzymet.com](mailto:hi@jacobzymet.com). Never open a
public issue or pull request for a security problem.** Describe what happens,
how to reproduce it and what it affects, without real API keys or other
people's data. Expect an acknowledgement within 7 days.

Examples that count: bypassing the workspace or permission rules, running a
blocked command, leaking API keys into logs or exports, or content in a web
page or MCP response that makes the app act without the permission it should
have asked for.

## Contributing

Bug reports and pull requests are welcome. Before you open a pull request:

- Run `cargo test --workspace` and `cargo check --target wasm32-unknown-unknown -p nil-ui`.
  Both must pass.
- For anything visual, use the design tokens in
  [`ui/styles/tokens.css`](ui/styles/tokens.css), never raw colours or sizes
  in a stylesheet.
- Keep the permission model strict. A change that makes the agent act without
  asking needs a clear reason, in the pull request description.
- Never commit API keys, real conversations or personal data.

## License

Copyright (c) 2026 Nulliance. Nil Agent is free software under the
[MIT License](LICENSE).

Bundled third-party material keeps its own license: the model maker logos in
`ui/logos/` come from [Lobe Icons](https://github.com/lobehub/lobe-icons) (MIT)
and the opencode logo from [opencode](https://github.com/anomalyco/opencode)
(MIT), and all remain their owners' trademarks (see
[`ui/logos/README.md`](ui/logos/README.md)). The interface fonts (Geist, Geist
Mono, Instrument Sans and Damion) are open fonts distributed under their own
licenses. Rust dependencies are listed in `Cargo.lock`.

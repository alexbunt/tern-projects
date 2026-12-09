# tern-projects

A curated project sidebar and unified agent history search for [Tern](https://stencil.so/tern).

Bring order to your AI coding sessions across **OMP, Claude Code, Codex, Pi, OpenCode, and Cursor**.

![tern-projects sidebar overview](docs/screenshots/showcase-overview.png)

---

## Quickstart

Install a package containing the plugin and its matching indexer. For a source checkout, run `scripts/build.sh` before `tern plugin link .`; rebuild after changing the indexer.

**Toggle the sidebar:**
- **macOS:** `⌘ ⌥ S`
- **Windows / Linux:** `Ctrl + Alt + S`

*(Or open **Projects** from the Tern command palette).*

Projects opens a sidebar in each tab without taking focus. Closing it leaves the other panes running; reopen it with the shortcut. Use **Projects: Git** to show or hide GitGraph.

Packages include the indexer; the Tern daemon does not build it. Building a source checkout requires Rust/Cargo and a C toolchain.

### Updates

This fork does not check for or install official Projects releases. Update it through the package manager or fork checkout you installed it from. The official `tern plugin install … --force` command would replace an installed fork with upstream Projects.

Your project library is stored separately from the plugin files. Wait for any permanent chat deletions to finish before updating.

---

## What it does

If you use multiple AI coding agents, your sessions are scattered across hidden SQLite databases and JSONL files. `tern-projects` unifies them into a fast, native sidebar:

- 📁 **Curated "My Projects" & Multi-Folder Workspaces** — Real projects rarely live in a single directory. Group an app, its backend API, shared libraries, and documentation into one named project with a custom icon.
- 🎯 **Primary Launch Directories** — Pick one folder as **Primary** (where fresh agent sessions spawn), while additional directories are automatically supplied via `--add-dir` to harnesses that support multi-folder workspaces (OMP, Claude Code, Codex).
- 🔍 **Instant Full-Text Search** — FTS5-powered search across all your past sessions. Filter by **Worktree**, **Repository**, or **All history** with live keyword highlighting.
- 🚀 **Fresh Chat Launching** — Press `⌘N` (`Ctrl+N`) to launch a new chat in your preferred CLI (`omp`, `claude`, `codex`, `pi`, `opencode`, or `cursor`).
- **New chat placement** — Under **Projects Settings → New chats → Open new chats in**, choose **New tab** (default), **Split right**, **Split down**, or **New window** (local desktop only).
- 📌 **Global and Project Pins & Recents** — Pin a chat globally to keep it in **Pinned**, or pin it inside its project or folder to keep it at the top there. Recents shows your 15 most recent chats, scoped to **This folder** by default (like Search's Worktree scope). Folder pins lead that list; **All** shows chats across folders in recency order. The scope choice is remembered.
- **Chat Names and Forks** — Use **Rename…** from a chat's actions to give it a searchable name in Projects without changing its transcript. Detected forks are marked in lists and show their source chat when available.
- 📂 **Follows Your Terminal** — The panel's folder (used by **New chat**, Recents' **This folder** and Search's **Worktree** / **Repository**) follows the terminal or agent you last focused in the same tab, like Tern's Files pane: `cd` there, or click another terminal, and the panel updates without reopening. Open dialogs and the current page stay; **Refresh** reads the folder again.
- 👁️ **Read-only Chat Preview** — Select an OMP or Claude Code chat and choose **Preview** (or press `Space` in Projects) to read it in a drawer inside the panel without starting the agent: your messages on the right, the agent's on the left, tool calls condensed to one line, the newest part of long chats. The drawer follows your selection; `Esc`, `Space` or its close button closes it.
- **Resume placement** — Under **Projects Settings → Chats → Resume chats**, choose **New tab** (default), **Split right**, **Split down**, or **New window** (local desktop only). This choice is independent of New chat placement. Both choices are remembered across plugin updates. Chats that use an external app still open there.
- 🗄️ **Local Archiving & Safe Deletion** — Archive threads to hide them without losing data, or permanently delete sessions via verified native CLI calls.

Changing a project's name or source folders does not discard its existing indexed chats. When source folders change, existing automatic memberships (including archived chats) are retained in the durable library; project lists and scoped search keep using them after an index rebuild. New chats still follow the configured folders, so reusing an old path does not attach unrelated new chats. Explicit **Move to project** and **No project** choices take precedence. Original transcripts and their recorded working directories are not rewritten.

For chats already hidden by a folder change made before this fix, find them in **All history** and use **Move to project** to restore their association.

![tern-projects details, menus, and search results](docs/screenshots/showcase-details.png)

## Git workspaces

Create a workspace from a project in the Projects tree. Git creates one branch and worktree per repository, based on the source folders' committed HEADs. Existing changes and ignored files are not copied. Folders inside the same repository map into the same worktree. Install dependencies and configure local environments in each workspace yourself.

Click a workspace to switch to its Tern session. New Chat, Resume and Focus Live Pane are separate actions. Workspace chats use mapped folders only. Codex resume can restore mapped roots; OMP, Claude Code, Pi, OpenCode and Cursor resume are refused when their full workspace scope cannot be verified. A workspace's name is a label: renaming it does not rename its branches or paths.

Tern's native New Tab chooser and Agent choice require **New Tabs** to use the current folder and a workspace-root pane to be available. Otherwise Projects refuses the action rather than opening in the wrong directory.

Switching sessions keeps programs running. Closing a Tern window and reopening it with `tern reopen` retains its panes and programs; browser pages reload. A daemon stop is different: it stops programs. A cold restart may restore panes, but not the original processes.

Close a workspace's Tern session separately from **Remove Workspace**. Removal checks for live panes, dirty worktrees and uncertain identities, then removes worktrees without force. Close other Tern windows and clients first so native file and browser panes can be checked. The preview warns about ignored files, which can be lost. Branches are retained; publication is not inferred from remote-tracking refs. Multiple repositories have no atomic merge or removal.

## Disposable OVNFS checkouts (optional)

Install [OVNFS](https://github.com/stencil-hq/ovnfs) to add a **Workspaces** tab for disposable checkouts, grouped by your Projects folders. The tab is hidden when OVNFS is not installed; after installing it, press **Refresh** (`Ctrl+R`) without reopening the panel. Discovery checks `PATH`, `~/.local/bin`, and Windows `%LOCALAPPDATA%\Programs\ovnfs`.

Create or fork workspaces, inspect source changes and unreturned commits, preview applying changes, save commits as a new branch, and remove checkouts. Unassigned workspaces offer **Add as project**. Git subfolder projects explicitly capture the whole repository. **New chat** uses your default harness or the same harness picker as Projects, starting in the checkout.

Fold projects, source groups, and workspace trees to focus the list. **Clean up** offers to remove workspaces in a group with no source changes, no unreturned commits, and no live agent. Review the list before confirming; every removal is revalidated.

OVNFS is never started automatically: a stopped daemon offers **Start**, and errors show their reason. Workspaces polls only while its view is visible; agent status comes from Tern's native agent model, not a specific harness. Applying or removing is blocked while agents are working or waiting for input; removal also requires closing live agent panes. Preview and removal confirmations are revalidated, and operations are never replayed after a plugin reload. Removal also deletes ignored, cached, and oversized files that are not counted as source changes.

After one initial visibility check, the window agent bridge is queried only while Workspaces is visible. If window agent data is unavailable, the checkout list still loads after a short wait and shows an agent-status notice; apply and removal still require a fresh Tern agent check.

The workspace UI has been verified on **Linux only**. macOS and Windows have not been tested interactively.

---

## Keyboard-First Controls

Default controls are listed below. Tern’s preset and your overrides can change global shortcuts; **Settings → Global shortcuts** shows the bindings actually in effect.

| Action | macOS | Windows / Linux |
|---|---|---|
| **Toggle Projects sidebar** | `⌘ ⌥ S` | `Ctrl + Alt + S` |
| **Search everywhere** | `⌃ ⌥ ⌘ S` | `Ctrl + Alt + Shift + S` |
| **Cycle views** (Projects ➔ Found ➔ Search ➔ Settings) | `Tab` / `Shift + Tab` | `Tab` / `Shift + Tab` |
| **Quick Search** from Projects or Settings | `/` | `/` |
| **New chat** (in current project/folder) | `⌘ N` | `Ctrl + N` |
| **New chat with…** (choose harness) | `⇧ ⌘ N` | `Shift + Ctrl + N` |
| **Resume chat** | `Enter` | `Enter` |
| **Preview chat** (OMP, Claude Code) | `Space` | `Space` |
| **Fold / unfold project** | `←` / `→` | `←` / `→` |
| **Context menu / Actions** | `Shift + F10` | `Shift + F10` |
| **Copy resume command** | `⌃ Y` | `Ctrl + Y` |
| **Dismiss / Clear search / Close modal** | `Esc` | `Esc` |

Inside any text field, standard terminal editing shortcuts just work (`⌘A`/`Ctrl+A` select all, `⌘⌫`/`Ctrl+U` delete line prefix, `⌥⌫`/`Ctrl+⌫` delete word).

### Customize global shortcuts

In Projects Settings, scroll to **Global shortcuts** and choose **Edit in Tern**. In Tern Settings, choose **Keyboard** and search for **Projects**. Use Tern’s shortcut recorder to add or remove bindings. Projects refreshes the displayed bindings while its Settings page is open, including multiple shortcuts and key sequences.

Tern currently omits some unbound plugin commands from its Keyboard page. For those, use the copy button beside the command, then **Open settings.json**. Merge the desired entries into your existing `keybinds` object, for example:

```json
{
  "keybinds": {
    "ctrl+alt+p": "plugin.tern-projects.projects",
    "ctrl+alt+shift+p": "plugin.tern-projects.search",
    "ctrl+alt+shift+o": "plugin.tern-projects.settings"
  }
}
```

These are examples, not new defaults. User bindings replace an occupied chord, so choose keys deliberately. Tern owns persistence and keymap precedence; Projects does not keep a separate shortcut configuration. See [Tern’s keymap layering](https://docs.stencil.so/tern/guides/commands.html#keymap-layering).

**Panel controls** such as arrows, Tab, New chat, and Refresh remain fixed, apply only inside the panel, and are listed separately from editable global shortcuts.

---

## Supported Coding Harnesses

| Agent | Fresh Launch Command | Native Resume | Multi-Folder Support | Deletion Support |
|---|---|---|---|---|
| **OMP** | `omp --cwd <primary> [--add-dir <extra>...]` | `omp --resume <path>` | ✅ Multiple `--add-dir` | Transcript, artifacts, and session-attributed prompt history |
| **Claude Code** | `claude [--add-dir <extra>...]` | `claude --resume <id>` | ✅ Multiple `--add-dir` | Exact session history filtering |
| **Codex** | `codex --cd <primary> [--add-dir <extra>...]` | `codex resume <id>` | ✅ Multiple `--add-dir` | `codex delete <uuid> --force` |
| **Pi** | `pi` | `pi --session <path>` | Single root | Exact file unlinking |
| **OpenCode** | `opencode <primary>` | `opencode --session <id>` | Single root | `opencode session delete <id>` |
| **Cursor** | `cursor-agent` / native CLI | Resumes in directory | Directory | Clean database record pruning |

OMP keeps one history entry per distinct prompt and associates it with the most recent session that used it. Deleting a chat removes entries currently attributed to that session; entries attributed to another session or with no recorded session are retained.

Permanent deletion refuses unknown history schemas or triggers, ambiguous source identities, busy stores, and stale confirmations. History cleanup is checked under a write transaction before transcripts are removed; unrelated chats, unattributed prompt history, and project files are retained. Filesystem removal and SQLite commit are not crash-atomic: a process crash or later filesystem/commit failure can leave partial cleanup. Such failures are reported, and the plugin does not automatically retry.

---

## How It Works

- **Read-only indexing**: indexing and search never alter project files or original transcripts. Only explicitly confirmed permanent chat deletion removes verified harness-owned data.
- **Fast SQLite FTS**: Full-text indexing runs in a separate local SQLite database (`index.sqlite`), refreshing in the background every two minutes.
- **Durable Library**: Your custom projects, icons, pins, and preferences are stored in an independent `library.sqlite` so reindexing the cache never wipes your setup.

---

## Contributing

Contributions are welcome! AI-assisted bug-fix PRs require an issue; enhancement PRs do not. See [CONTRIBUTING.md](CONTRIBUTING.md) for setup and submission details.

---

## Contributors

Thanks to everyone who has contributed to tern-projects.

<p>
<a href="https://github.com/flosrn"><img src="docs/contributors/flosrn.png" width="48" height="48" alt="@flosrn" title="@flosrn"></a>
<a href="https://github.com/lumiarna"><img src="docs/contributors/lumiarna.png" width="48" height="48" alt="@lumiarna" title="@lumiarna"></a>
<a href="https://github.com/Zestful-ss"><img src="docs/contributors/Zestful-ss.png" width="48" height="48" alt="@Zestful-ss" title="@Zestful-ss"></a>
<a href="https://github.com/panosAthDBX"><img src="docs/contributors/panosAthDBX.png" width="48" height="48" alt="@panosAthDBX" title="@panosAthDBX"></a>
<a href="https://github.com/mtardal"><img src="docs/contributors/mtardal.png" width="48" height="48" alt="@mtardal" title="@mtardal"></a>
<a href="https://github.com/122yjs"><img src="docs/contributors/122yjs.png" width="48" height="48" alt="@122yjs" title="@122yjs"></a>
<a href="https://github.com/chrisro320"><img src="docs/contributors/chrisro320.png" width="48" height="48" alt="@chrisro320" title="@chrisro320"></a>
<a href="https://github.com/theLastOfCats"><img src="docs/contributors/theLastOfCats.png" width="48" height="48" alt="@theLastOfCats" title="@theLastOfCats"></a>
</p>

---

## Changelog

See [CHANGELOG.md](CHANGELOG.md) for release notes.

---

## License

[MIT](LICENSE) © 2026 thegeneralist01

# jt — minimal Jira tracker

A fast terminal UI for Jira Cloud: projects on the left, issues on the right, nothing else.

## Setup

1. Create an API token: https://id.atlassian.com/manage-profile/security/api-tokens
2. Create the config (`~/.config/jt/config.toml` on Linux, `%APPDATA%\jt\config.toml` on Windows; jt creates a template on first run):

   ```toml
   base_url  = "https://your-site.atlassian.net"
   email     = "you@example.com"
   api_token = "..."            # or set JIRA_API_TOKEN
   # projects = ["ABC", "XYZ"]  # optional: only show these projects
   # refresh_minutes = 5        # auto-refresh interval, 0 = off

   # optional: GitHub pull requests per project (read-only)
   # github_token = "..."       # else GITHUB_TOKEN, else `gh auth token`
   # [github]
   # ABC = "my-org/abc-repo"
   # XYZ = ["my-org/xyz-api", "my-org/xyz-web"]
   ```

3. Install and run:

   ```sh
   cargo install --path .
   jt
   ```

## Keys

Press `?` inside jt for the full list.

| Key | Action |
|---|---|
| `j`/`k`, arrows, `Home`/`End` | move |
| `Tab`, `h`/`l` | switch pane |
| `1`–`9` | jump to pinned project |
| `*` | pin / unpin project |
| `Enter` | show / hide issue detail |
| `J`/`K` | scroll detail |
| `o` | open issue / PR in browser |
| `g` | focus pull requests; if already focused, hide them (shows them when hidden) |
| `/` | text filter |
| `f` | filters (status, assignee, priority, type, JQL), saved per project |
| `t` | sort by column |
| `V` | plain list, or group by status, project, priority, assignee, label or type |
| `v` | switch between the plain list and the last grouping |
| `x` / `X` | fold the group under the cursor / unfold all (`Enter` opens a folded group) |
| `←` / `→` | in the issue list: previous / next group (`h`/`l` still switch pane) |
| `C` | columns: reorder (`←`/`→` or `J`/`K`), show / hide (`Space`) |
| `L` | label priority: reorder, hide labels |
| `e` | edit the config in `$EDITOR` (add repos…); reloads on save |
| `Space`, `Ctrl+a` | mark issue / all |
| `s` / `a` / `p` | change status / assignee / priority (marked issues or selected) |
| `z` | focus projects; if already focused, hide them (shows them when hidden) |
| `c` | mark listed issues as seen (clears `◆`) |
| `r` / `R` | refresh project + PRs / everything |
| `Ctrl+c` | quit |

- **Groups** — the list is split by status (in progress first, backlog last), so the status isn't
  repeated on every row. `V` groups by project, priority, assignee, label or type instead, or
  shows a plain **List** with column names and the sort marked on one (`t`); `v` switches between
  the list and the last grouping. `x` folds the group under the cursor, `Enter` on a folded group
  opens it, `X` opens all. The choice is kept in `view.toml` (`group`).
  The priority most issues share is left blank: only the exceptions are written out.
- **Layout** — no boxes: each pane has a title bar (lit for the focused one), and the sidebar
  and detail sit on a darker surface. Columns size to their content and the least
  important ones give way to the summary; a narrow window moves the detail under the list. The
  footer shows only the few keys for the focused pane (`?` lists all).
- **◎ My work** (top of the sidebar): everything assigned to you across all projects.
- **Cache:** jt opens instantly with the last data (`~/.cache/jt/cache.json`, `%LOCALAPPDATA%\jt\cache.json` on Windows) and refreshes in the background.
- **Auto-refresh** every `refresh_minutes` (default 5). Issues new or changed since you last looked show `◆`; the sidebar shows `+N` per project. Moving the cursor onto an issue marks it seen.
- **PR column:** when the project has GitHub repos, each issue shows its open PR (`#123`, `+N` if more), linked by the Jira key in the PR title or branch. Color = review state. Switching focus between issues and PRs keeps the selection linked (issue → its PR and back).
- **Labels column:** shows the most important label plus `+N` for the rest. Importance is the order you set with `L` (unlisted labels come after, A→Z).

Pins, filters and the column / label layout are stored next to the config (`pinned.txt`, `filters.toml`, `view.toml`).

## Windows build (from Linux)

```sh
rustup target add x86_64-pc-windows-gnu
cargo install cargo-zigbuild   # needs zig on PATH (e.g. `mise install zig@0.13`)
PATH="$(mise where zig@0.13):$PATH" cargo zigbuild --release --target x86_64-pc-windows-gnu
# -> target/x86_64-pc-windows-gnu/release/jt.exe
```

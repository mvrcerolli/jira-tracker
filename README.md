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
| `Tab`, `←`/`→` | switch pane (in the grouped issue list `←`/`→` move between groups) |
| `Alt+↑` / `Alt+↓` | previous / next project |
| `Alt+1`–`9` | jump to pinned project |
| `1`–`9` | open view |
| `Alt+]` / `Alt+[` | next / previous view (plain `]` / `[` too) |
| `n` / `N` / `D` | new view (a copy of the open one) / rename / delete (asks first) |
| `*` | pin / unpin the open project |
| `Enter` | show / hide issue detail |
| `J`/`K` | scroll detail |
| `o` | open issue / PR in browser |
| `g` | focus pull requests; if already focused, hide them (shows them when hidden) |
| `/` | text filter |
| `f` | filters (status, assignee, priority, type, JQL), saved per project in the open view |
| `t` | sort by column |
| `v` | plain list, or group by status, project, priority, assignee, label or type |
| `x` / `X` | fold the group under the cursor / unfold all (`Enter` opens a folded group) |
| `C` | columns: reorder (`←`/`→` or `J`/`K`), show / hide (`Space`) |
| `L` | label priority: reorder, hide labels |
| `e` | edit the config in `$EDITOR` (add repos…); reloads on save |
| `Space`, `Ctrl+a` | mark issue / all |
| `s` / `a` / `p` | change status / assignee / priority (marked issues or selected) |
| `z` | show / hide the projects sidebar |
| `r` / `R` | refresh project + PRs / everything |
| `Ctrl+c` | quit |

- **Views** — tabs along the top. Each view keeps its own grouping, folds, sort, columns and
  filters (per project), so one can be "everything by status" and another "bugs, as a list sorted
  by priority". Saved in `views.toml`; label priority is shared by all views.
- **Groups** — the list is split by status (in progress first, backlog last), so the status isn't
  repeated on every row. `v` groups by project, priority, assignee, label or type instead, or
  shows a plain **List** with column names and the sort marked on one (`t`). `x` folds the group under the cursor, `Enter` on a folded group
  opens it, `X` opens all.
- **Layout** — no boxes: each pane has a title bar (lit for the focused one, with a spinner while it loads), and the sidebar
  and detail sit on a darker surface. The sidebar only shows the open project; it never takes
  the keyboard (`Alt+↑`/`↓` and `Alt+1`–`9` change project from anywhere). Columns size to their content and the least
  important ones give way to the summary; a narrow window moves the detail under the list. The
  footer shows only the few keys for the focused pane (`?` lists all).
- **◎ My work** (top of the sidebar): everything assigned to you across all projects.
- **Cache:** jt opens instantly with the last data (`~/.cache/jt/cache.json`, `%LOCALAPPDATA%\jt\cache.json` on Windows) and refreshes in the background.
- **Auto-refresh** every `refresh_minutes` (default 5).
- **Pull requests** sit beside the issues (under them in a narrow window), one two-line card each: the PR number, title and age on the first line; the linked issue, review state, checks and author on the second. The card's edge color shows the review state.
- **PR column:** when the project has GitHub repos, each issue shows its open PR (`#123`, `+N` if more), linked by the Jira key in the PR title or branch. Color = review state. Switching focus between issues and PRs keeps the selection linked (issue → its PR and back).
- **Labels column:** shows the most important label plus `+N` for the rest. Importance is the order you set with `L` (unlisted labels come after, A→Z).

Pins, views (grouping, sort, columns, filters) and label priority are stored next to the config (`pinned.txt`, `views.toml`, `view.toml`). An older `filters.toml` becomes the first view.

## Windows build (from Linux)

```sh
rustup target add x86_64-pc-windows-gnu
cargo install cargo-zigbuild   # needs zig on PATH (e.g. `mise install zig@0.13`)
PATH="$(mise where zig@0.13):$PATH" cargo zigbuild --release --target x86_64-pc-windows-gnu
# -> target/x86_64-pc-windows-gnu/release/jt.exe
```

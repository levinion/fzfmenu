# fzfmenu

fzfmenu is a task runner powered by [fzf](https://github.com/junegunn/fzf). Plugins provide JSON candidates and run commands when you select an item. Inspired by [using fzf as a dmenu/rofi replacement](https://www.reddit.com/r/commandline/comments/jatyek/using_fzf_as_a_dmenurofi_replacement/).

![](assets/fzfmenu.png)


## Build / Install

With Rust and Cargo installed:

```shell
git clone https://github.com/levinion/fzfmenu
cd fzfmenu
make
```

Homebrew:

```shell
brew tap levinion/fzfmenu https://github.com/levinion/fzfmenu && brew install fzfmenu
```

AUR (Arch Linux), the source release, the prebuilt binary, or the latest git version:

```shell
$AUR_HELPER -S fzfmenu
$AUR_HELPER -S fzfmenu-bin
$AUR_HELPER -S fzfmenu-git
```

## Usage

Install **fzf**, create a configuration file as shown below, then run:

```shell
fzfmenu
```

Use another configuration file:

```shell
fzfmenu --config /path/to/config.toml
```

Inspect the full JSON objects instead of formatted rows:

```shell
fzfmenu --debug
```

Debug mode applies to reloads and plugin switches. fzf searches the full JSON instead of the formatted display text; runners and previews still receive the original objects.

To open fzfmenu in a new terminal, for example with foot:

```shell
foot -e fzfmenu
```

## Configuration

This Linux example lists running processes and lets you terminate one. It uses `pgrep` and `ps` from procps; `fields` splits each `pgrep` line into a PID and the rest of the command line, so no `jq` is needed.

Save this as `~/.config/fzfmenu/config.toml`:

```toml
[[plugins]]
name = "killer"
description = "Find and terminate running processes."
prefix = "kl "
picker = 'pgrep -fa -- "${FZFMENU_QUERY:-.}" || true'
fields = ["pid", "command"]
format = "{pid}  {command}"
preview = "ps -p {pid} -o pid,ppid,%cpu,%mem,args"
runner = "kill -9 -- {pid}"
dynamic = true
background = true

[plugins.keys]
ctrl-t = "kill -STOP -- {pid}"
ctrl-y = { command = "kill -CONT -- {pid}", mode = "execute" }
```

Run `fzfmenu` and type `kl firefox` to find Firefox processes. The menu shows their PIDs and commands; the preview shows details for the highlighted process. Press Enter to terminate it with SIGKILL, which stops it immediately without allowing cleanup.

A single-column plugin needs no `format` at all; the raw line is shown as-is:

```toml
[[plugins]]
name = "files"
prefix = "f "
picker = "fd -t f"
fields = ["path"]
runner = "xdg-open {path}"
```

### Plugin options

| Option | Required / default | Purpose |
| --- | --- | --- |
| `name` | Required | Unique plugin name, shown in the menu border. |
| `prefix` | Required | Text that activates the plugin. `""` makes it the default plugin. |
| `picker` | Required | Shell command that prints plain-text lines (with `fields`), a JSON array of objects, or one JSON object per line (JSONL, without `fields`). |
| `fields` | Optional | Field names for plain-text picker lines, such as `["pid", "command"]`. Must not be empty. Lines are split on runs of ASCII whitespace by default, with the last field taking the remainder. |
| `delimiter` | Optional | Separator used with `fields` instead of whitespace, such as `"\t"` or `":"`. Splitting keeps the remainder in the last field. |
| `format` | Optional | Display text built from fields, such as `"{pid}  {command}"`. Defaults to the raw picker line with `fields`, or the compact JSON object without. |
| `description` | Optional | Description shown by `--list-plugins`. |
| `runner` | Optional | Shell command run when an item is selected. `{field}` placeholders are substituted and POSIX-quoted. |
| `preview` | Optional | Shell command that previews the highlighted item. Runs only when an item is highlighted. |
| `keys` | Optional | Key bindings under `[plugins.keys]`, bound while the plugin is active and unbound when it is left. A value is a plain command string (run silently) or a table with `command` and optional `mode` (`silent`, `execute`, `become` or `reload`) and `background`. |
| `dynamic` | `false` | Re-run the picker when the query changes. Otherwise, fzf filters the existing candidates. |
| `multiple` | `false` | Enable multi-select; the runner is called once per selected object. |
| `background` | `false` | Run the runner detached in its own process group without waiting for it. |

When several prefixes match, the longest one wins. In this example, `prefix = "kl "` means `kl firefox` activates the killer plugin and gives its picker the query `firefox`.

### Picker output and display

With `fields = ["pid", "command"]`, each non-blank picker line becomes an object whose values are strings. By default a line is split on runs of ASCII whitespace (space/tab): leading whitespace is dropped, the first fields take successive tokens and the last field takes the trimmed remainder, so values may themselves contain spaces:

```
1234 /usr/bin/firefox --new-window
5678 /usr/bin/foot
```

Set `delimiter = "\t"` or `delimiter = ":"` to split on a separator instead; the last field still keeps the remainder, and missing trailing columns become `""`. With `format = "{pid}  {command}"`, the first row shows `kl 1234  /usr/bin/firefox --new-window`; without `format` the raw line is shown. Selecting it runs `kill -9 -- '1234'` for the runner and `ps -p '1234' ...` for the preview, with `{pid}` substituted from the whole object.

Without `fields`, a picker writes a JSON array to stdout, or JSONL (one JSON object per line, blank lines ignored), and logs to stderr. Return `[]` or nothing when nothing matches. `format` replaces `{key}` with a top-level field's value; without `format` the compact JSON object is shown. Fuzzy search uses the display text, including the plugin prefix.

Strings appear as written; other values appear as JSON. Missing keys keep their placeholders, and replacements happen once. Tabs, line breaks and NUL characters are shown as spaces without changing the original object.

Items can have identical display text. fzfmenu keeps each item in a separate JSON envelope with its source plugin, for example `{"plugin":"killer","item":{"pid":1234,"command":"firefox"}}`. The envelope stays with the candidate but is hidden from the normal display, so runners use the selected item's source plugin rather than the current query, even after a picker refresh.

### Passing data to commands

`FZFMENU_QUERY` contains the query without the plugin prefix. When you type `kl firefox`, the picker receives `firefox`. The example uses `dynamic = true`, so it fetches matching processes again as you type. fzf also provides `FZF_QUERY`, containing the full prompt text: `kl firefox`.

In `picker`, `preview`, `runner` and `keys` commands, `{field}` and `{nested.field}` placeholders are replaced with the selected object's field values, each POSIX single-quoted as one shell argument, and `{query}` is replaced with the current query without the plugin prefix, also quoted. Missing fields keep their placeholders. This makes commands like `runner = "kill -9 -- {pid}"` safe without manual quoting.

As a fallback for complex cases, commands also receive the complete selected object in `FZFMENU_ITEM` and the query in `FZFMENU_QUERY`. Read a field with `jq` when quoting or nesting is not enough:

```shell
printf '%s' "$FZFMENU_ITEM" | jq -r '.pid'
```

The runner uses that PID rather than parsing the menu's display text. Changing `format` does not change the selected object. When nothing is highlighted, preview, runner and key commands do not run at all.

Picker, runner, preview and key commands run with `sh -c`. Quote environment variables when using them in shell commands. Each object must fit within the operating system's environment-variable size limits.

### Previews

Previews use the same `{field}` substitution as runners, so a preview can read any field in the highlighted object, including fields omitted from `format`, without extracting it with `jq` first:

```toml
preview = "ps -p {pid} -o pid,ppid,%cpu,%mem,args"
```

Changing `format` or enabling debug mode does not change the object. When no item is highlighted the preview command is not run, so no empty-input guard is needed.

### Hooks

Hooks run [fzf actions](https://github.com/junegunn/fzf/blob/master/man/man1/fzf.1) when a plugin is entered, refreshed or left. fzfmenu tracks the active plugin in a temporary state file, even when no candidates match; the border label is display-only:

| Hook | When it runs |
| --- | --- |
| `on_enter` | When the plugin is activated. |
| `on_reload` | When its candidates are refreshed. |
| `on_leave` | When switching away from the plugin. |

For example, add these to a plugin to show instructions while it is active:

```toml
on_enter = ["change-header(Enter sends SIGKILL to the selected process)"]
on_leave = ["change-header()"]
```

Key bindings declared in `[plugins.keys]` are bound automatically when the plugin is entered and unbound when it is left, so they never leak into another plugin.

Hook actions are passed to fzf verbatim. Native `transform-*` actions that need the selected candidate should read field `{1}` (the candidate envelope JSON, since rows are tab-delimited) with `jq`, rather than `{}`. Each list entry contains one action.

For actions generated by a script, use `on_enter_script`, `on_reload_script` or `on_leave_script`. The script prints one action per stdout line and can read `FZFMENU_QUERY`. It must exit successfully and output valid UTF-8; failed scripts do not apply partial actions. A leave script receives an empty query when the new prompt no longer matches that plugin's prefix.

More configurations and plugins are available in [my dotfiles](https://github.com/levinion/dotfiles/blob/main/linux/user/fzfmenu/.config/fzfmenu/config.toml).

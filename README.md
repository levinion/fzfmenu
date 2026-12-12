# fzfmenu

fzfmenu is a task runner powered by [fzf](https://github.com/junegunn/fzf). Plugins provide JSON candidates and run commands when you select an item. Inspired by [using fzf as a dmenu/rofi replacement](https://www.reddit.com/r/commandline/comments/jatyek/using_fzf_as_a_dmenurofi_replacement/).

![](assets/fzfmenu.png)


## Build

With Rust and Cargo installed:

```shell
git clone https://github.com/levinion/fzfmenu
cd fzfmenu
make
```

An AUR package is also available for Arch Linux:

```shell
$AUR_HELPER -S fzfmenu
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

This Linux example lists running processes and lets you terminate one. It uses `pgrep` and `ps` from procps, plus `jq` to create and read JSON.

Save this as `~/.config/fzfmenu/config.toml`:

```toml
[[plugins]]
name = "killer"
description = "Find and terminate running processes."
prefix = "kl "
picker = '''pgrep -fa -- "${FZFMENU_QUERY:-.}" | jq -Rsc '[splits("\n") | select(length > 0) | capture("^(?<pid>[0-9]+) +(?<command>.*)$") | .pid |= tonumber]' '''
format = "{pid}  {command}"
preview = '''[ -z "$FZFMENU_ITEM" ] || ps -p "$(printf '%s' "$FZFMENU_ITEM" | jq -er '.pid')" -o pid,ppid,%cpu,%mem,args'''
runner = '''kill -9 -- "$(printf '%s' "$FZFMENU_ITEM" | jq -er '.pid | select(type == "number" and . > 0 and . == floor)')"'''
dynamic = true
background = true
```

Run `fzfmenu` and type `kl firefox` to find Firefox processes. The menu shows their PIDs and commands; the preview shows details for the highlighted process. Press Enter to terminate it with SIGKILL, which stops it immediately without allowing cleanup.

### Plugin options

| Option | Required / default | Purpose |
| --- | --- | --- |
| `name` | Required | Unique plugin name, shown in the menu border. |
| `prefix` | Required | Text that activates the plugin. `""` makes it the default plugin. |
| `picker` | Required | Shell command that prints a JSON array of objects. |
| `format` | Required | Display text built from JSON fields, such as `"{pid}  {command}"`. |
| `description` | Optional | Description shown by `--list-plugins`. |
| `runner` | Optional | Shell command run when an item is selected. |
| `preview` | Optional | Shell command that previews the highlighted item. |
| `dynamic` | `false` | Re-run the picker when the query changes. Otherwise, fzf filters the existing candidates. |
| `multiple` | `false` | Enable multi-select; the runner is called once per selected object. |
| `background` | `false` | Run the runner detached in its own process group without waiting for it. |

When several prefixes match, the longest one wins. In this example, `prefix = "kl "` means `kl firefox` activates the killer plugin and gives its picker the query `firefox`.

### Picker output and display

The picker converts `pgrep` output into objects like these:

```json
[
  {"pid": 1234, "command": "/usr/bin/firefox"},
  {"pid": 5678, "command": "/usr/bin/foot"}
]
```

With `format = "{pid}  {command}"`, the first row shows `kl 1234  /usr/bin/firefox`. Selecting it gives the runner the whole first object; `jq` extracts `1234`, and `kill` terminates that process.

A picker writes its JSON array to stdout and logs to stderr. Return `[]` when nothing matches. `format` replaces `{key}` with a top-level field's value. Fuzzy search uses the display text, including the plugin prefix.

Strings appear as written; other values appear as JSON. Missing keys keep their placeholders, and replacements happen once. Tabs, line breaks and NUL characters are shown as spaces without changing the original object.

Items can have identical display text. fzfmenu keeps each item in a separate JSON envelope with its source plugin, for example `{"plugin":"killer","item":{"pid":1234,"command":"firefox"}}`. The envelope stays with the candidate but is hidden from the normal display, so runners use the selected item's source plugin rather than the current query, even after a picker refresh.

### Passing data to commands

`FZFMENU_QUERY` contains the query without the plugin prefix. When you type `kl firefox`, the picker receives `firefox`. The example uses `dynamic = true`, so it fetches matching processes again as you type. fzf also provides `FZF_QUERY`, containing the full prompt text: `kl firefox`.

Runners receive the complete selected object in `FZFMENU_ITEM`. Previews and shell commands in hook actions receive the highlighted object through the same variable; it is empty when no item is highlighted. Read a field with `jq`:

```shell
printf '%s' "$FZFMENU_ITEM" | jq -r '.pid'
```

The runner uses that PID rather than parsing the menu's display text. Changing `format` does not change the selected object.

Picker, runner, preview and hook commands run with `sh -c`. Quote environment variables when using them in shell commands. Each object must fit within the operating system's environment-variable size limits.

### Previews

Previews read `FZFMENU_ITEM` just like runners. This command extracts the highlighted process's PID with `jq` and shows its CPU, memory and command line:

```toml
preview = '''[ -z "$FZFMENU_ITEM" ] || ps -p "$(printf '%s' "$FZFMENU_ITEM" | jq -er '.pid')" -o pid,ppid,%cpu,%mem,args'''
```

Quote the extracted value to pass it as one shell argument. You can read any field in the object, including fields omitted from `format`. Changing `format` or enabling debug mode does not change the object.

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

Shell commands in hook actions also read `FZFMENU_ITEM`. This is an alternative way to set a preview of the highlighted process's command:

```toml
on_enter = ['''change-preview(printf '%s' "$FZFMENU_ITEM" | jq -r '.command')''', "show-preview"]
on_leave = ["hide-preview"]
```

For item-dependent text, use a shell action such as `transform-header(printf '%s' "$FZFMENU_ITEM" | jq -r '.command')`, which prints the desired header. Each list entry contains one action.

For actions generated by a script, use `on_enter_script`, `on_reload_script` or `on_leave_script`. The script prints one action per stdout line and can read `FZFMENU_QUERY`. It must exit successfully and output valid UTF-8; failed scripts do not apply partial actions. A leave script receives an empty query when the new prompt no longer matches that plugin's prefix.

More configurations and plugins are available in [my dotfiles](https://github.com/levinion/dotfiles/blob/main/linux/user/fzfmenu/.config/fzfmenu/config.toml).

use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

struct Fixture {
    root: PathBuf,
    config: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = loop {
            let root = std::env::temp_dir().join(format!(
                "fzfmenu test ' {}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::DirBuilder::new().mode(0o700).create(&root) {
                Ok(()) => break root,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        };
        let config = root.join("config '测试'.toml");
        fs::write(
            &config,
            r#"
[[plugins]]
name = "json"
prefix = "j "
picker = '''cat "$TEST_ITEMS"'''
format = "{name}"
dynamic = true
runner = '''printf '%s\n' "$FZFMENU_ITEM" >> "$TEST_ITEMS_OUT"'''
"#,
        )
        .unwrap();
        let fixture = Self { root, config };
        fixture.set_items(json!([
            {"name":"same", "pid":1, "payload":"a\nb\tc"},
            {"name":"same", "pid":2, "hidden":"secret"}
        ]));
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn set_items(&self, items: Value) {
        fs::write(self.path("items.json"), items.to_string()).unwrap();
    }

    fn command(&self, query: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fzfmenu"));
        command
            .arg("--config")
            .arg(&self.config)
            .env_remove("FZFMENU_CONFIG_PATH")
            .env_remove("FZFMENU_CONFIG")
            .env_remove("FZFMENU_EXE")
            .env_remove("FZFMENU_DEBUG")
            .env("FZF_QUERY", query)
            .env_remove("FZFMENU_STATE_FILE")
            .env("TEST_ITEMS", self.path("items.json"))
            .env("TEST_ITEMS_OUT", self.path("items.out"));
        command
    }

    fn picker(&self) -> Output {
        self.command("j query").arg("_picker").output().unwrap()
    }

    fn runner(&self, selection: &str) -> Output {
        fs::write(self.path("selected"), selection).unwrap();
        self.command("unrelated query")
            .env_remove("FZF_QUERY")
            .arg("_runner")
            .arg(self.path("selected"))
            .output()
            .unwrap()
    }

    fn preview_command(&self, selection: &str) -> Command {
        fs::write(self.path("selected"), selection).unwrap();
        let mut command = self.command("j query");
        command.arg("_preview").arg(self.path("selected"));
        command
    }

    fn preview(&self, selection: &str) -> Output {
        self.preview_command(selection).output().unwrap()
    }

    fn key(&self, key: &str, selection: &str) -> Output {
        fs::write(self.path("selected"), selection).unwrap();
        self.command("j query")
            .arg("_key")
            .arg(key)
            .arg(self.path("selected"))
            .output()
            .unwrap()
    }

    fn controller(&self, query: &str, label: &str) -> Output {
        let state = self.path("fzfmenu.state");
        fs::write(&state, label.trim()).unwrap();
        self.command(query)
            .arg("_controller")
            .env("FZFMENU_STATE_FILE", &state)
            .env("TEST_HOOK_LOG", self.path("hooks.out"))
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn selection(rows: &str) -> String {
    rows.lines()
        .map(|row| row.split_once('\t').unwrap().0)
        .collect::<Vec<_>>()
        .join("\n")
}

fn json_lines(path: PathBuf) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn wait_for_json_lines(path: &PathBuf, expected: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(contents) = fs::read_to_string(path) {
            let records: Vec<Value> = contents
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect();
            if records.len() >= expected {
                return records;
            }
        }
        assert!(Instant::now() < deadline, "timed out waiting for {path:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn managed_json_preserves_original_objects_after_refresh_without_ids() {
    let fixture = Fixture::new();
    let rows = stdout(fixture.picker());
    let original = selection(&rows);
    let candidates: Vec<Value> = original
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        candidates[0],
        json!({"plugin":"json", "item":{"name":"same", "pid":1, "payload":"a\nb\tc"}})
    );
    assert_eq!(candidates[0].as_object().unwrap().len(), 2);
    assert!(!candidates[0].as_object().unwrap().contains_key("id"));
    fixture.set_items(json!([{"name":"same", "pid":3}]));
    stdout(fixture.picker());
    stdout(fixture.runner(&original));
    assert_eq!(
        json_lines(fixture.path("items.out")),
        vec![
            json!({"name":"same", "pid":1, "payload":"a\nb\tc"}),
            json!({"name":"same", "pid":2, "hidden":"secret"})
        ]
    );

    let item =
        json!({"name":"duplicate", "plugin":"not metadata", "item":{"id":99}, "id":"user id"});
    fixture.set_items(json!([item.clone(), item.clone()]));
    let rows = stdout(fixture.picker());
    assert_eq!(rows.lines().next(), rows.lines().nth(1));
    stdout(fixture.runner(&selection(&rows)));
    assert_eq!(
        &json_lines(fixture.path("items.out"))[2..],
        &[item.clone(), item]
    );
}

#[test]
fn candidate_files_handle_large_multiselections() {
    let fixture = Fixture::new();
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        config.replace(
            "runner = '''printf '%s\\n' \"$FZFMENU_ITEM\" >> \"$TEST_ITEMS_OUT\"'''",
            "",
        ),
    )
    .unwrap();
    let row =
        json!({"plugin":"json", "item":{"name":"same", "padding":"x".repeat(1024)}}).to_string();
    let data = format!("{row}\n").repeat(4096);
    stdout(fixture.runner(&data));
    assert!(fixture.path("selected").exists());
    assert!(!fixture.path("items.out").exists());
}

#[test]
fn picker_rejects_invalid_output_and_failed_commands() {
    let fixture = Fixture::new();
    fixture.set_items(json!([]));
    assert_eq!(stdout(fixture.picker()), "");
    fixture.set_items(json!([1]));
    let output = fixture.picker();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    fs::write(fixture.path("items.json"), "invalid JSON").unwrap();
    assert!(!fixture.picker().status.success());
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        config.replace("cat \"$TEST_ITEMS\"", "printf '[]'; exit 7"),
    )
    .unwrap();
    let output = fixture.picker();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("picker for json exited"));
}

#[test]
fn format_is_single_pass_and_debug_changes_only_display() {
    let fixture = Fixture::new();
    let item = json!({"name":"alice\tline\nend\u{0000}", "literal":"{name}", "hidden":{"pid":42}});
    fixture.set_items(json!([item.clone()]));
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        config.replace("{name}", "{name} {literal} {missing}"),
    )
    .unwrap();
    let normal = stdout(fixture.picker());
    assert!(normal.ends_with("\tj alice line end  {name} {missing}\n"));
    let debug = stdout(
        fixture
            .command("j query")
            .args(["_picker", "--debug"])
            .output()
            .unwrap(),
    );
    assert_eq!(selection(&normal), selection(&debug));
    let display = debug
        .trim_end()
        .split_once('\t')
        .unwrap()
        .1
        .strip_prefix("j ")
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(display).unwrap(), item);
    stdout(fixture.runner(&selection(&debug)));
    assert_eq!(json_lines(fixture.path("items.out")), vec![item]);
}

#[test]
fn runner_routes_by_candidate_plugin_and_rejects_entire_invalid_selection() {
    let fixture = Fixture::new();
    let old = selection(&stdout(fixture.picker()));
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!(
            r#"{config}
[[plugins]]
name = "fallback"
prefix = ""
picker = "printf '[]'"
format = "{{name}}"
runner = '''printf 'fallback\n' >> "$TEST_ITEMS_OUT"'''
on_enter_script = "exit 7"
"#
        ),
    )
    .unwrap();
    let failed = fixture.controller("other query", " json ");
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    stdout(fixture.runner(&old));
    assert_eq!(json_lines(fixture.path("items.out")).len(), 2);
    fs::remove_file(fixture.path("items.out")).unwrap();
    let first = old.lines().next().unwrap();
    for invalid in [
        json!({"plugin":"fallback", "item":{"name":"other"}}).to_string(),
        json!({"plugin":"json", "item":42}).to_string(),
        "invalid JSON".to_owned(),
    ] {
        let output = fixture.runner(&format!("{first}\n{invalid}\n"));
        assert!(!output.status.success());
        assert!(!fixture.path("items.out").exists());
        assert!(fixture.path("selected").exists());
    }
    let output = fixture.runner(&json!({"plugin":"unknown", "item":{}}).to_string());
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown candidate plugin"));
    fs::write(&fixture.config, "invalid TOML [").unwrap();
    assert!(!fixture.runner(&old).status.success());
    stdout(fixture.runner("\n"));
}

#[test]
fn previews_and_actions_receive_original_json_and_literal_shell_syntax() {
    for debug in [false, true] {
        let fixture = Fixture::new();
        let path = "file ' \"; $(touch \"$TEST_SIDE_EFFECT\"); {pid}\nline\tend";
        let title = ")+execute-silent(touch \"$TEST_SIDE_EFFECT\")+change-header(";
        let item = json!({"name":"same", "path":path, "title":title, "pid":42, "q":"data query", "1":"data field", "meta":{"nested":true}});
        fixture.set_items(json!([item.clone()]));
        let script =
            r#"printf '%s\n' {pid} {q} {1} {title} {} ${HOME}; printf '%s\n' "$FZFMENU_ITEM""#;
        let config = fs::read_to_string(&fixture.config).unwrap();
        fs::write(&fixture.config, format!(r#"{config}
preview = '''{script}'''
on_enter = ['''transform-header(printf '%s' {{}} | jq -jr '.item.title')''', 'change-header({{title}})']
"#)).unwrap();
        let mut picker = fixture.command("j query");
        if debug {
            picker.arg("--debug");
        }
        let data = selection(&stdout(picker.arg("_picker").output().unwrap()));
        let actions = stdout(fixture.controller("j query", ""));
        assert!(actions.contains("change-preview("), "{actions}");
        assert!(actions.contains(r#""$FZFMENU_EXE" _preview"#), "{actions}");
        assert!(actions.contains("{rf1}\n"), "{actions}");
        assert!(
            actions.contains("transform-header(printf '%s' {} | jq -jr '.item.title')"),
            "{actions}"
        );
        assert!(actions.contains("change-header({title})"), "{actions}");
        assert!(!actions.contains("_runner --command"), "{actions}");
        fixture.set_items(json!([{"name":"same", "pid":99}]));
        stdout(fixture.picker());
        let home = std::env::var("HOME").unwrap_or_default();
        let output = stdout(
            fixture
                .preview_command(&data)
                .env("TEST_SIDE_EFFECT", fixture.path("side-effect"))
                .env("FZFMENU_ITEM", "stale data")
                .output()
                .unwrap(),
        );
        assert_eq!(
            output,
            format!("42\ndata query\ndata field\n{title}\n{{}}\n{home}\n{item}\n")
        );
        assert!(!fixture.path("side-effect").exists());
        for remove in [false, true] {
            if remove {
                fs::remove_file(&fixture.config).unwrap();
            } else {
                fs::write(&fixture.config, "invalid TOML [").unwrap();
            }
            assert!(!fixture.preview(&data).status.success());
            assert_eq!(stdout(fixture.preview("\n")), "");
        }
        assert_eq!(
            stdout(
                fixture
                    .preview_command("\n")
                    .env("FZFMENU_ITEM", "stale data")
                    .output()
                    .unwrap()
            ),
            ""
        );
    }
}

#[test]
fn hook_actions_pass_through_verbatim() {
    let fixture = Fixture::new();
    let script = r#"printf '%s\n' '(literal) [literal] {1} {q} ~ ! @ # $ % ^ & * ; / | +'; printf '%s' "$FZFMENU_ITEM""#;
    let actions = vec![
        format!("execute-silent({script})"),
        "execute[printf hi]".to_owned(),
        "execute:printf hi".to_owned(),
        "change-preview()".to_owned(),
        "execute-silent()".to_owned(),
        "transform-header(printf '%s' {})".to_owned(),
        "bind(ctrl-y:execute(echo $FZFMENU_ITEM))".to_owned(),
    ];
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!(
            "{config}\non_enter = {}\n",
            serde_json::to_string(&actions).unwrap()
        ),
    )
    .unwrap();
    let output = stdout(fixture.controller("j query", ""));
    assert!(output.starts_with(&actions.join("+")), "{output}");
    assert!(!output.contains("_runner"), "{output}");
}

#[test]
fn empty_selection_short_circuits_preview_runner_and_key() {
    let fixture = Fixture::new();
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!(
            "{config}\npreview = '''printf 'preview' >> \"$TEST_ITEMS_OUT\"'''\n[plugins.keys]\nctrl-y = '''printf 'key' >> \"$TEST_ITEMS_OUT\"'''\n"
        ),
    )
    .unwrap();
    assert_eq!(stdout(fixture.preview("\n")), "");
    assert_eq!(stdout(fixture.runner("\n")), "");
    assert_eq!(stdout(fixture.key("ctrl-y", "\n")), "");
    assert!(!fixture.path("items.out").exists());
    fs::write(&fixture.config, "invalid TOML [").unwrap();
    assert_eq!(stdout(fixture.preview("\n")), "");
    assert_eq!(stdout(fixture.runner("\n")), "");
    assert_eq!(stdout(fixture.key("ctrl-y", "\n")), "");
}

#[test]
fn picker_accepts_jsonl_items() {
    let fixture = Fixture::new();
    fs::write(
        fixture.path("items.json"),
        "{\"name\":\"one\",\"pid\":1}\n\n{\"name\":\"two\",\"pid\":2}\n",
    )
    .unwrap();
    let rows = stdout(fixture.picker());
    assert_eq!(rows.lines().count(), 2);
    let candidates: Vec<Value> = selection(&rows)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(candidates[0]["item"]["pid"], 1);
    assert_eq!(candidates[1]["item"]["pid"], 2);
    stdout(fixture.runner(&selection(&rows)));
    assert_eq!(
        json_lines(fixture.path("items.out")),
        vec![
            json!({"name":"one", "pid":1}),
            json!({"name":"two", "pid":2})
        ]
    );
}

#[test]
fn fields_picker_parses_plain_text_lines_without_format() {
    let fixture = Fixture::new();
    fs::write(
        &fixture.config,
        r#"
[[plugins]]
name = "text"
prefix = "t "
picker = '''printf '1234  /usr/bin/firefox --new-window\n5678\t/usr/bin/foot\n\n91011\n' '''
fields = ["pid", "command"]
runner = '''printf '%s\n' "$FZFMENU_ITEM" >> "$TEST_ITEMS_OUT"'''
"#,
    )
    .unwrap();
    let rows = stdout(
        fixture
            .command("t firefox")
            .arg("_picker")
            .output()
            .unwrap(),
    );
    let lines: Vec<&str> = rows.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0].split_once('\t').unwrap().1,
        "t 1234  /usr/bin/firefox --new-window"
    );
    assert_eq!(lines[1].split_once('\t').unwrap().1, "t 5678 /usr/bin/foot");
    stdout(fixture.runner(&selection(&rows)));
    assert_eq!(
        json_lines(fixture.path("items.out")),
        vec![
            json!({"pid": "1234", "command": "/usr/bin/firefox --new-window"}),
            json!({"pid": "5678", "command": "/usr/bin/foot"}),
            json!({"pid": "91011", "command": ""})
        ]
    );
}

#[test]
fn keys_bind_on_enter_unbind_on_leave_and_run_from_key_subcommand() {
    let fixture = Fixture::new();
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!(
            "{config}\n[plugins.keys]\nctrl-y = '''printf 'plain:%s\\n' \"$FZFMENU_ITEM\" >> \"$TEST_ITEMS_OUT\"'''\nctrl-d = {{ command = '''printf 'detailed:%s\\n' {{name}} >> \"$TEST_ITEMS_OUT\"''', mode = \"become\" }}\n"
        ),
    )
    .unwrap();
    let data = selection(&stdout(fixture.picker()));
    let actions = stdout(fixture.controller("j query", ""));
    assert!(actions.contains("bind(ctrl-d:become("), "{actions}");
    assert!(actions.contains("_key ctrl-d"), "{actions}");
    assert!(actions.contains("ctrl-y:execute-silent("), "{actions}");
    assert!(actions.contains("_key ctrl-y"), "{actions}");
    let leave = stdout(fixture.controller("no match", " json "));
    assert!(leave.contains("unbind(ctrl-d,ctrl-y)"), "{leave}");
    stdout(fixture.key("ctrl-y", &data));
    stdout(fixture.key("ctrl-d", &data));
    assert!(!fixture.path("selected").exists());
    let contents = fs::read_to_string(fixture.path("items.out")).unwrap();
    assert!(contents.contains("plain:"), "{contents}");
    assert!(contents.contains("detailed:same"), "{contents}");
}

#[test]
fn unified_runner_preserves_process_groups_and_command_failures() {
    for background in [false, true] {
        let fixture = Fixture::new();
        let script = fixture.path("runner.py");
        fs::write(&script, r#"import json, os, sys
with open(os.environ['TEST_ITEMS_OUT'], 'a') as output:
    output.write(json.dumps({'item':json.loads(os.environ['FZFMENU_ITEM']), 'pid':os.getpid(), 'group':os.getpgrp()}) + '\n')
sys.exit(int(os.environ['TEST_STATUS']))
"#).unwrap();
        let command = r#"exec python3 "$TEST_RUNNER_SCRIPT""#;
        let config = fs::read_to_string(&fixture.config).unwrap().replace(
            r#"printf '%s\n' "$FZFMENU_ITEM" >> "$TEST_ITEMS_OUT""#,
            command,
        );
        fs::write(
            &fixture.config,
            format!("{config}\nbackground = {background}\npreview = '''{command}'''\n"),
        )
        .unwrap();
        let data = selection(&stdout(fixture.picker()));
        fs::write(fixture.path("selected"), &data).unwrap();
        let failed = fixture
            .command("j query")
            .arg("_runner")
            .arg(fixture.path("selected"))
            .env("TEST_RUNNER_SCRIPT", &script)
            .env("TEST_STATUS", "7")
            .output()
            .unwrap();
        let records = if background {
            assert!(failed.status.success());
            wait_for_json_lines(&fixture.path("items.out"), 2)
        } else {
            assert!(!failed.status.success());
            assert!(String::from_utf8_lossy(&failed.stderr).contains("candidate command exited"));
            json_lines(fixture.path("items.out"))
        };
        assert_eq!(records.len(), if background { 2 } else { 1 });
        for record in &records {
            assert_eq!(record["pid"] == record["group"], background);
        }
        stdout(
            fixture
                .preview_command(data.lines().next().unwrap())
                .env("TEST_RUNNER_SCRIPT", &script)
                .env("TEST_STATUS", "0")
                .output()
                .unwrap(),
        );
        let records = json_lines(fixture.path("items.out"));
        let shell_record = records.last().unwrap();
        assert!(
            records[..records.len() - 1]
                .iter()
                .any(|record| record["item"] == shell_record["item"])
        );
        assert_ne!(shell_record["pid"], shell_record["group"]);
    }
    let fixture = Fixture::new();
    let data = selection(&stdout(fixture.picker()));
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(&fixture.config, format!("{config}\npreview = \"exit 7\"\n")).unwrap();
    let failed = fixture.preview(&data);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("candidate command exited"));
}

#[test]
fn hooks_preserve_query_and_leave_enter_reload_order() {
    let fixture = Fixture::new();
    let config = fs::read_to_string(&fixture.config)
        .unwrap()
        .replace("dynamic = true", "dynamic = false");
    fs::write(&fixture.config, format!(r#"{config}
on_enter_script = '''printf '%s\n' 'change-header(enter-script)'; printf 'enter:%s\n' "$FZFMENU_QUERY" >> "$TEST_HOOK_LOG"'''
on_enter = ['change-header(enter-config)']
on_reload_script = '''printf '%s\n' 'change-header(reload-script)'; printf 'reload:%s\n' "$FZFMENU_QUERY" >> "$TEST_HOOK_LOG"'''
on_reload = ['change-header(reload-config)']
on_leave_script = '''printf '%s\n' 'change-header(leave-script)'; printf 'leave:%s\n' "$FZFMENU_QUERY" >> "$TEST_HOOK_LOG"'''
on_leave = ['change-header(leave-config)']
[[plugins]]
name = "next"
prefix = "x "
picker = "printf '[]'"
format = "{{name}}"
dynamic = true
on_enter = ['change-header(next-enter)']
on_reload = ['change-header(next-reload)']
"#)).unwrap();
    let actions = stdout(fixture.controller("j first", ""));
    assert!(actions.starts_with("change-header(enter-script)+change-header(enter-config)+change-header(reload-script)+change-header(reload-config)+change-border-label( json )+reload("));
    assert_eq!(stdout(fixture.controller("j changed", " json ")), "");
    let actions = stdout(fixture.controller("x next", " json "));
    assert!(actions.starts_with("change-header(leave-script)+change-header(leave-config)+change-header(next-enter)+change-header(next-reload)+change-border-label( next )+reload("));
    assert!(
        stdout(fixture.controller("x changed", " next "))
            .starts_with("change-header(next-reload)+change-border-label( next )+reload(")
    );
    assert_eq!(
        fs::read_to_string(fixture.path("hooks.out")).unwrap(),
        "enter:first\nreload:first\nleave:\n"
    );
}

#[test]
fn state_file_tracks_empty_plugins_and_leaving_to_no_match() {
    let fixture = Fixture::new();
    fixture.set_items(json!([]));
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(&fixture.config, format!("{config}\npreview = \"printf preview\"\nmultiple = true\non_leave = ['change-header(left-empty-plugin)']\n")).unwrap();
    let enter = stdout(fixture.controller("j query", ""));
    assert!(enter.contains("show-preview"));
    assert!(enter.contains("change-multi"));
    assert!(enter.contains("change-border-label( json )"));
    let leave = stdout(fixture.controller("no plugin", " json "));
    assert!(leave.starts_with("change-header(left-empty-plugin)+hide-preview+change-multi(0)+change-border-label()+reload("));
    assert_eq!(stdout(fixture.controller("still no plugin", "")), "");
}

#[test]
fn hook_failures_emit_no_actions_and_can_be_retried() {
    for hook in ["on_enter_script", "on_reload_script", "on_leave_script"] {
        for (script, error) in [
            (
                "printf '%s\\n' 'change-header(partial)'; exit 7",
                "hook script for json exited",
            ),
            ("printf '\\377\\n'", "hook script output must be UTF-8"),
        ] {
            let fixture = Fixture::new();
            let config = fs::read_to_string(&fixture.config).unwrap();
            fs::write(
                &fixture.config,
                format!(
                    r#"{config}
{hook} = '''{script}'''
[[plugins]]
name = "next"
prefix = "x "
picker = "printf '[]'"
format = "{{name}}"
"#
                ),
            )
            .unwrap();
            let (query, label) = if hook == "on_leave_script" {
                ("x next", " json ")
            } else {
                ("j query", "")
            };
            let failed = fixture.controller(query, label);
            assert!(!failed.status.success());
            assert!(failed.stdout.is_empty());
            assert!(String::from_utf8_lossy(&failed.stderr).contains(error));
        }
    }
    let fixture = Fixture::new();
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!("{config}\non_enter_script = \"exit 7\"\n"),
    )
    .unwrap();
    assert!(fixture.controller("j retry", "").stdout.is_empty());
    fs::write(
        &fixture.config,
        format!("{config}\non_enter = ['change-header(retry-enter)']\n"),
    )
    .unwrap();
    assert!(
        stdout(fixture.controller("j retry", ""))
            .starts_with("change-header(retry-enter)+change-border-label( json )+reload(")
    );
}

#[test]
fn plugin_names_must_be_unique_for_json_routing_and_border_labels() {
    let fixture = Fixture::new();
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!(
            r#"{config}
[[plugins]]
name = "json"
prefix = "x "
picker = "printf '[]'"
format = "{{name}}"
"#
        ),
    )
    .unwrap();
    let failed = fixture.picker();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("plugin names must be unique"));
}

#[test]
fn concurrent_pickers_produce_self_contained_json() {
    let fixture = Fixture::new();
    let children: Vec<_> = (0..8)
        .map(|_| {
            fixture
                .command("j query")
                .arg("_picker")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let rows = stdout(child.wait_with_output().unwrap());
        let first: Value = serde_json::from_str(selection(&rows).lines().next().unwrap()).unwrap();
        assert_eq!(first["plugin"], "json");
        assert_eq!(first["item"]["pid"], 1);
    }
}

#[test]
fn main_preserves_tmpdir_and_fzf_exit_status() {
    for (debug, code, tmpdir) in [
        (false, 0, true),
        (true, 0, false),
        (false, 2, true),
        (false, 130, false),
    ] {
        let fixture = Fixture::new();
        let config = fs::read_to_string(&fixture.config).unwrap();
        fs::write(
            &fixture.config,
            config.replace(
                ">> \"$TEST_ITEMS_OUT\"",
                ">> \"$TEST_ITEMS_OUT\"; printf '%s' \"${TMPDIR-unset}\" > \"$TEST_RUNNER_TMPDIR_OUT\"",
            ),
        )
        .unwrap();
        let bin = fixture.path("bin");
        fs::create_dir(&bin).unwrap();
        let fzf = bin.join("fzf");
        fs::write(&fzf, format!(r#"#!/bin/sh
set -eu
[ "${{FZFMENU_CONFIG_PATH+x}}" != x ]
[ "$FZF_DEFAULT_COMMAND" = : ]
printf '%s' "${{TMPDIR-unset}}" > "$TEST_FZF_TMPDIR_OUT"
printf '%s' "$FZFMENU_EXE" > "$TEST_EXE_OUT"
printf '%s' "$FZFMENU_CONFIG" > "$TEST_CONFIG_OUT"
printf '%s' "${{FZFMENU_DEBUG-unset}}" > "$TEST_DEBUG_OUT"
printf '%s\n' "$@" > "$TEST_ARGS_OUT"
while [ "$#" -gt 0 ]; do
    if [ "$1" = --bind ]; then
        shift
        case "$1" in
            start,change:transform\(*) controller=${{1#start,change:transform(}}; controller=${{controller%)}} ;;
            enter:become\(*) runner=${{1#enter:become(}}; runner=${{runner%)}} ;;
        esac
    fi
    shift
done
printf '%s' "$FZFMENU_STATE_FILE" > "$TEST_STATE_FILE_OUT"
eval "$controller" > "$TEST_ACTIONS_OUT"
actions=$(cat "$TEST_ACTIONS_OUT")
picker=${{actions##*reload(}}
picker=${{picker%)}}
eval "$picker" > "$TEST_ROWS_OUT"
cut -f1 "$TEST_ROWS_OUT" > "$TEST_SELECTED"
runner=$(python3 -c 'import os, sys; print(sys.argv[1].replace("{{+rf1}}", os.environ["TEST_SELECTED"]))' "$runner")
eval "$runner"
exit {code}
"#)).unwrap();
        fs::set_permissions(&fzf, fs::Permissions::from_mode(0o755)).unwrap();
        let mut command = fixture.command("j query");
        if debug {
            command.arg("--debug");
        }
        if tmpdir {
            command.env("TMPDIR", &fixture.root);
        } else {
            command.env_remove("TMPDIR");
        }
        let expected_tmpdir = if tmpdir {
            fixture.root.to_str().unwrap()
        } else {
            "unset"
        };
        let output = command
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("TEST_FZF_TMPDIR_OUT", fixture.path("fzf-tmpdir.out"))
            .env("TEST_RUNNER_TMPDIR_OUT", fixture.path("runner-tmpdir.out"))
            .env("TEST_ARGS_OUT", fixture.path("args.out"))
            .env("TEST_SELECTED", fixture.path("selected"))
            .env("TEST_STATE_FILE_OUT", fixture.path("state-file.out"))
            .env("TEST_EXE_OUT", fixture.path("exe.out"))
            .env("TEST_CONFIG_OUT", fixture.path("config.out"))
            .env("TEST_DEBUG_OUT", fixture.path("debug.out"))
            .env("TEST_ACTIONS_OUT", fixture.path("actions.out"))
            .env("TEST_ROWS_OUT", fixture.path("rows.out"))
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read_to_string(fixture.path("fzf-tmpdir.out")).unwrap(),
            expected_tmpdir
        );
        assert_eq!(
            fs::read_to_string(fixture.path("runner-tmpdir.out")).unwrap(),
            expected_tmpdir
        );
        let args = fs::read_to_string(fixture.path("args.out")).unwrap();
        assert!(args.contains("{+rf1}"));
        assert!(args.contains("_runner --cleanup"));
        assert!(!fixture.path("selected").exists());
        let state_file = fs::read_to_string(fixture.path("state-file.out")).unwrap();
        assert!(!state_file.is_empty());
        assert!(!PathBuf::from(&state_file).exists());
        let exe = fs::read_to_string(fixture.path("exe.out")).unwrap();
        assert!(PathBuf::from(&exe).exists(), "{exe}");
        assert_eq!(
            fs::read_to_string(fixture.path("config.out")).unwrap(),
            fs::canonicalize(&fixture.config).unwrap().to_str().unwrap()
        );
        assert_eq!(
            fs::read_to_string(fixture.path("debug.out")).unwrap(),
            if debug { "1" } else { "unset" }
        );
        assert!(args.contains(r#""$FZFMENU_EXE" _controller"#));
        assert!(args.contains("--with-nth=2.."));
        assert_eq!(json_lines(fixture.path("items.out")).len(), 2);
        let rows = fs::read_to_string(fixture.path("rows.out")).unwrap();
        for row in rows.lines() {
            let (data, display) = row.split_once('\t').unwrap();
            let data: Value = serde_json::from_str(data).unwrap();
            assert_eq!(data["plugin"], "json");
            if debug {
                assert_eq!(
                    serde_json::from_str::<Value>(display.strip_prefix("j ").unwrap()).unwrap(),
                    data["item"]
                );
            }
        }
    }
}

#[test]
fn candidate_file_paths_are_literal_and_do_not_consume_command_stdin() {
    let fixture = Fixture::new();
    let tmpdir = fixture.path("quotes ' \" $HOME `literal`\nFZFMENU_FILE\nline");
    fs::create_dir(&tmpdir).unwrap();
    let file = tmpdir.join("fzf-temp-selection");
    let data = selection(&stdout(fixture.picker()));
    let first = data.lines().next().unwrap();
    fs::write(&file, first).unwrap();
    let config = fs::read_to_string(&fixture.config).unwrap();
    fs::write(
        &fixture.config,
        format!(
            "{config}\npreview = '''IFS= read -r input; printf '%s\\n%s' \"$input\" \"$FZFMENU_ITEM\"'''\n"
        ),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_fzfmenu"))
        .arg("--config")
        .arg(&fixture.config)
        .arg("_preview")
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"original stdin\n")
        .unwrap();
    let output = stdout(child.wait_with_output().unwrap());
    let candidate: Value = serde_json::from_str(first).unwrap();
    assert_eq!(output, format!("original stdin\n{}", candidate["item"]));
    assert!(file.exists());
}

#[test]
fn fzf_spawn_failure_is_reported() {
    let fixture = Fixture::new();
    let output = fixture
        .command("j query")
        .env("PATH", &fixture.root)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot start fzf"));
}

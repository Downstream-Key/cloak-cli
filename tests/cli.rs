//! Runs the real program against a stand-in for Cloak.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

const ID: &str = "01a29e6d-76a4-7044-83da-7da3e849b596";
const SECRET: &str = "01a29e6d-0000-7044-83da-7da3e849b596";
const TOKEN: &str = "cloak_example";
/// What AI tools set for the commands they run.
const MARKS: [&str; 10] = [
    "AI_AGENT",
    "CLAUDECODE",
    "CODEX_SANDBOX",
    "CODEX_THREAD_ID",
    "CODEX_CI",
    "ANTIGRAVITY_CONVERSATION_ID",
    "GEMINI_CLI",
    "OPENCODE",
    "COPILOT_CLI",
    "CURSOR_AGENT",
];

#[derive(Clone, Debug)]
struct Request {
    line: String,
    authorization: String,
    body: String,
}

struct Cloak {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
    folder: PathBuf,
}

impl Drop for Cloak {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Answers every request with what `reply` says, in a folder linked to a workspace.
fn cloak(name: &str, reply: fn(&str) -> (u16, String)) -> Cloak {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = Request {
                line: String::new(),
                authorization: String::new(),
                body: String::new(),
            };
            reader.read_line(&mut request.line).unwrap();
            request.line = request.line.replace(" HTTP/1.1", "").trim().to_owned();
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let Some((key, value)) = header.trim().split_once(": ") else {
                    break;
                };
                match key.to_lowercase().as_str() {
                    "content-length" => length = value.parse().unwrap(),
                    "authorization" => value.clone_into(&mut request.authorization),
                    _ => {}
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            request.body = String::from_utf8(body).unwrap();
            let (status, text) = reply(&request.line);
            log.lock().unwrap().push(request);
            write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nlocation: http://127.0.0.1:1/\r\nconnection: close\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    let folder = std::env::temp_dir().join(format!("cloak-cli-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("cloak.toml"), format!("workspace = '{ID}'\n")).unwrap();
    let cloak = Cloak { url, seen, folder };
    cloak.processes("");
    cloak
}

impl Cloak {
    /// What `ps` says is running. `$PPID` in it is the `cloak` that asks.
    fn processes(&self, listed: &str) {
        let bin = self.folder.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let ps = bin.join("ps");
        fs::write(&ps, format!("#!/bin/sh\necho \"{listed}\"\n")).unwrap();
        fs::set_permissions(&ps, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cloak"));
        command
            .args(arguments)
            .current_dir(&self.folder)
            .env("CLOAK_URL", &self.url)
            .env("CLOAK_TOKEN", TOKEN)
            // These tests may well be run by an AI. Only the ones about that say so.
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.folder.join("bin").display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .stdin(Stdio::null());
        for mark in MARKS {
            command.env_remove(mark);
        }
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    fn typed(&self, arguments: &[&str], input: &str) -> Output {
        let mut child = self
            .command(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

fn out(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn err(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn values(line: &str) -> (u16, String) {
    let value = if line.contains("/production/") {
        "live"
    } else {
        "two\\nlines"
    };
    (
        200,
        format!(r#"{{"values":{{"KEY":"{value}","EMPTY":""}}}}"#),
    )
}

#[test]
fn a_program_gets_the_secrets_and_nothing_of_ours() {
    let cloak = cloak("run", values);
    let script = r#"printf '%s|%s|%s|%s' "$KEY" "${EMPTY-unset}" "${CLOAK_TOKEN-unset}" "$MINE""#;
    let output = cloak
        .command(&["run", "--", "sh", "-c", script])
        .env("MINE", "kept")
        .env("KEY", "replaced")
        .output()
        .unwrap();
    assert_eq!(out(&output), "two\nlines||unset|kept", "{}", err(&output));
    let [request] = &cloak.seen()[..] else {
        panic!("one request")
    };
    assert_eq!(
        request.line,
        format!("GET /api/workspaces/{ID}/projects/main/development/values")
    );
    assert_eq!(request.authorization, format!("Bearer {TOKEN}"));
}

fn for_an_ai(line: &str) -> (u16, String) {
    if line == "POST /api/ai/run" {
        (
            200,
            r#"{"values":{"KEY":"sk_test_12345","PORT":"3000"}}"#.into(),
        )
    } else {
        (200, "{}".into())
    }
}

#[test]
fn an_ai_runs_a_program_with_its_pass_and_never_sees_the_values() {
    let cloak = cloak("pass", for_an_ai);
    fs::remove_file(cloak.folder.join("cloak.toml")).unwrap();
    let script = r#"printf 'key %s port %s\n' "$KEY" "$PORT"; echo "oops $KEY" >&2; printf '%s' "${CLOAK_TOKEN-unset}"; exit 7"#;
    let output = cloak
        .command(&["run", "--pass", "abc", "--", "sh", "-c", script])
        .env("CLAUDECODE", "1")
        .output()
        .unwrap();
    assert_eq!(
        out(&output),
        "key [KEY hidden] port [PORT hidden]\nunset",
        "{}",
        err(&output)
    );
    assert_eq!(err(&output), "oops [KEY hidden]\n");
    assert_eq!(output.status.code(), Some(7));
    let [request] = &cloak.seen()[..] else {
        panic!("one request")
    };
    assert_eq!(request.body, r#"{"pass":"abc"}"#);
    // The person's own login isn't sent along.
    assert_eq!(request.authorization, "");

    // It says where, so the pass can't say something else.
    for arguments in [&["-e", "production"][..], &["-w", ID, "-e", "staging"][..]] {
        let all = [&["run", "--pass", "abc"], arguments, &["--", "true"]].concat();
        assert!(!cloak.run(&all).status.success());
    }
    assert_eq!(cloak.seen().len(), 1);
}

#[test]
fn stopping_cloak_stops_the_program_of_an_ai() {
    let cloak = cloak("stop", for_an_ai);
    let script = "trap 'echo stopped; exit 3' TERM; echo ready; while :; do sleep 0.05; done";
    let mut child = cloak
        .command(&["run", "--pass", "abc", "--", "sh", "-c", script])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    // What it prints comes through at once, not at the end.
    assert_eq!(lines.next().unwrap().unwrap(), "ready");
    Command::new("kill")
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "stopped");
    assert_eq!(child.wait().unwrap().code(), Some(3));
}

#[test]
fn a_used_pass_starts_nothing() {
    for (name, reply, said) in [
        (
            "used",
            (|_| (404, r#"{"error":"pass_gone"}"#.into())) as fn(&str) -> (u16, String),
            "already used",
        ),
        (
            "ended",
            |_| (401, r#"{"error":"signed_out"}"#.into()),
            "has ended or was revoked",
        ),
    ] {
        let cloak = cloak(name, reply);
        let output = cloak.run(&["run", "--pass", "abc", "--", "echo", "started"]);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(out(&output), "");
        assert!(err(&output).contains(said), "{}", err(&output));
    }
}

#[test]
fn an_ai_never_gets_the_login_of_the_person() {
    let cloak = cloak("mark", values);
    let refused = |output: &Output| {
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(out(output), "");
        let said = err(output);
        assert!(said.contains("cannot use your login"), "{said}");
        assert!(said.contains(&format!("{}/mcp", cloak.url)), "{said}");
    };
    for arguments in [
        &["run", "--", "echo", "started"][..],
        &["secrets"][..],
        &["get", "KEY"][..],
        &["set", "KEY=1"][..],
    ] {
        for mark in MARKS {
            refused(&cloak.command(arguments).env(mark, "1").output().unwrap());
        }
    }
    // Also when it cleared the marks, but is still what started this.
    cloak.processes("$PPID 20 cloak\n20 10 /bin/zsh\n10 1 /opt/homebrew/bin/claude");
    refused(&cloak.run(&["run", "--", "echo", "started"]));
    assert!(cloak.seen().is_empty());

    cloak.processes("$PPID 20 cloak\n20 1 /bin/zsh\n10 1 /opt/homebrew/bin/claude");
    assert_eq!(
        out(&cloak.run(&["run", "--", "echo", "started"])),
        "started\n"
    );
    let output = cloak
        .command(&["run", "--", "echo", "started"])
        .env("AI_AGENT", "")
        .output()
        .unwrap();
    assert_eq!(out(&output), "started\n");
}

#[test]
fn the_environment_can_be_chosen() {
    let cloak = cloak("environment", values);
    for arguments in [
        &["run", "-e", "production", "--", "sh", "-c", "printf $KEY"][..],
        &["run", "--env=production", "--", "sh", "-c", "printf $KEY"][..],
        &["run", "-e", "prod", "--", "sh", "-c", "printf $KEY"][..],
    ] {
        assert_eq!(out(&cloak.run(arguments)), "live");
    }
    assert!(
        !cloak
            .run(&["run", "-e", "qa", "--", "true"])
            .status
            .success()
    );
}

#[test]
fn it_answers_what_the_program_answered() {
    let cloak = cloak("exit", values);
    let code = |arguments: &[&str]| cloak.run(arguments).status.code();
    assert_eq!(code(&["run", "--", "sh", "-c", "exit 42"]), Some(42));
    assert_eq!(code(&["run", "--", "no-such-program-here"]), Some(127));
    assert_eq!(code(&["run", "--", "/"]), Some(126));
}

#[test]
fn a_program_never_starts_without_its_secrets() {
    for (name, reply) in [
        (
            "refused",
            (|_| (403, r#"{"error":"forbidden"}"#.into())) as fn(&str) -> (u16, String),
        ),
        ("signed-out", |_| (401, r#"{"error":"signed_out"}"#.into())),
        ("broken", |_| (502, "<html>".into())),
        ("nonsense", |_| {
            (200, r#"{"values":"secret-looking"}"#.into())
        }),
        ("moved", |_| (302, String::new())),
    ] {
        let cloak = cloak(name, reply);
        let output = cloak.run(&["run", "--", "echo", "started"]);
        assert_eq!(output.status.code(), Some(1), "{name}");
        assert_eq!(out(&output), "", "{name}");
        assert!(err(&output).starts_with("error: "), "{name}");
        assert!(!err(&output).contains("secret-looking"), "{name}");
        assert_eq!(cloak.seen().len(), 1, "{name}");
    }
    let cloak = cloak("offline", values);
    let output = cloak
        .command(&["run", "--", "echo", "started"])
        .env("CLOAK_URL", "http://127.0.0.1:1")
        .output()
        .unwrap();
    assert_eq!(out(&output), "");
    assert!(
        err(&output).contains("Could not connect"),
        "{}",
        err(&output)
    );
}

#[test]
fn not_signed_in_says_where() {
    let cloak = cloak("where", |_| (401, r#"{"error":"signed_out"}"#.into()));
    let output = cloak.run(&["secrets"]);
    assert!(
        err(&output).contains(&format!("not signed in to {}.", cloak.url)),
        "{}",
        err(&output)
    );
}

#[test]
fn help_shows_every_command() {
    let cloak = cloak("help", values);
    let help = out(&cloak.run(&["--help"]));
    for command in [
        "login", "logout", "setup", "run", "secrets", "get", "set", "import",
    ] {
        assert!(help.contains(&format!("\n  {command} ")), "{command}");
    }
}

#[test]
fn a_login_only_goes_to_safe_addresses() {
    let cloak = cloak("address", values);
    let output = cloak
        .command(&["run", "--", "true"])
        .env("CLOAK_URL", "http://evil.example")
        .output()
        .unwrap();
    assert!(err(&output).contains("https://"), "{}", err(&output));
}

fn secrets(line: &str) -> (u16, String) {
    let body = if line.starts_with("POST") {
        r#"{"changed":1}"#.into()
    } else if line.ends_with("/versions/3") {
        r#"{"value":"the value"}"#.into()
    } else {
        format!(
            r#"{{"secrets":[{{"id":"{SECRET}","name":"KEY","version":3,"isSet":true}},{{"id":"{SECRET}","name":"OTHER","version":null,"isSet":false}}]}}"#
        )
    };
    (200, body)
}

#[test]
fn listing_shows_names_and_getting_shows_one_value() {
    let cloak = cloak("list", secrets);
    assert_eq!(out(&cloak.run(&["secrets"])), "KEY\nOTHER  (no value)\n");
    assert_eq!(out(&cloak.run(&["get", "KEY"])), "the value\n");
    for missing in ["OTHER", "UNKNOWN"] {
        let output = cloak.run(&["get", missing]);
        assert!(!output.status.success());
        assert!(err(&output).contains("has no value"));
    }
}

#[test]
fn setting_takes_the_value_from_what_is_typed() {
    let cloak = cloak("set", secrets);
    let output = cloak.typed(&["set", "KEY", "-e", "staging"], "line one\nline two\n");
    assert_eq!(out(&output), "KEY is set in staging.\n");
    let [request] = &cloak.seen()[..] else {
        panic!("one request")
    };
    assert_eq!(
        request.line,
        format!("POST /api/workspaces/{ID}/projects/main/staging")
    );
    assert_eq!(
        request.body,
        r#"{"replace":true,"values":[{"name":"KEY","value":"line one\nline two"}]}"#
    );
}

#[test]
fn agents_and_scripts_need_no_folder_and_no_questions() {
    fn reply(line: &str) -> (u16, String) {
        if line == "GET /api/me" {
            two_workspaces(line)
        } else if line.ends_with("/values") {
            values(line)
        } else {
            secrets(line)
        }
    }
    let cloak = cloak("agent", reply);
    fs::remove_file(cloak.folder.join("cloak.toml")).unwrap();
    let to = ["-w", "Side Project", "-e", "staging"];
    let with = |arguments: &[&str]| cloak.run(&[arguments, &to[..]].concat());

    // Only the first = splits it.
    let output = with(&["set", "LIMIT=20", "URL=a=b", "EMPTY="]);
    assert_eq!(
        out(&output),
        "Set 3 secrets in staging, 1 changed.\n",
        "{}",
        err(&output)
    );
    let last = cloak.seen().pop().unwrap();
    assert_eq!(
        last.line,
        format!("POST /api/workspaces/{SECRET}/projects/main/staging")
    );
    assert_eq!(
        last.body,
        r#"{"replace":true,"values":[{"name":"LIMIT","value":"20"},{"name":"URL","value":"a=b"},{"name":"EMPTY","value":""}]}"#
    );
    assert_eq!(
        out(&with(&["set", "LIMIT=20"])),
        "LIMIT is set in staging.\n"
    );
    assert_eq!(out(&with(&["secrets"])), "KEY\nOTHER  (no value)\n");
    assert_eq!(out(&with(&["get", "KEY"])), "the value\n");
    fs::write(cloak.folder.join("a.env"), "A=1").unwrap();
    assert!(with(&["import", "a.env"]).status.success());
    let output = cloak.run(&[
        "run",
        "-w",
        "Side Project",
        "-e",
        "production",
        "--",
        "sh",
        "-c",
        "printf $KEY",
    ]);
    assert_eq!(out(&output), "live");

    // An id saves asking which workspace has that name.
    let before = cloak.seen().len();
    assert!(
        cloak
            .run(&["secrets", "-w", ID, "-e", "staging"])
            .status
            .success()
    );
    assert_eq!(cloak.seen().len(), before + 1);

    // Never a guess at which environment.
    let output = cloak.run(&["set", "LIMIT=20", "-w", "Side Project"]);
    assert!(!output.status.success());
    assert!(err(&output).contains("--env"), "{}", err(&output));
    assert_eq!(cloak.seen().len(), before + 1);
}

/// Someone who can edit: KEY is their own, SHARED is everyone's.
fn own_and_shared(line: &str) -> (u16, String) {
    let body = if line.starts_with("POST") {
        r#"{"changed":1}"#.into()
    } else if line.contains("/mine/versions/") {
        r#"{"value":"my own"}"#.into()
    } else if line.contains("/versions/") {
        r#"{"value":"everyone's"}"#.into()
    } else if line.ends_with("/mine") {
        format!(
            r#"{{"secrets":[{{"id":"{SECRET}","name":"KEY","version":2,"isSet":true,"isOwn":true}},{{"id":"{ID}","name":"SHARED","version":null,"isSet":true,"isOwn":false}}]}}"#
        )
    } else {
        format!(
            r#"{{"secrets":[{{"id":"{SECRET}","name":"KEY","version":1,"isSet":true}},{{"id":"{ID}","name":"SHARED","version":5,"isSet":true}}]}}"#
        )
    };
    (200, body)
}

#[test]
fn development_is_your_own_unless_you_name_it() {
    let cloak = cloak("own", own_and_shared);
    let posted_to = |arguments: &[&str]| {
        let output = cloak.run(&[&["set", "KEY=1"], arguments].concat());
        let line = cloak.seen().pop().unwrap().line;
        let place = line.rsplit('/').next().unwrap().to_owned();
        (place, out(&output))
    };
    let own = (
        "mine".to_owned(),
        "KEY is set in development (only you).\n".to_owned(),
    );
    let shared = |name: &str| (name.to_owned(), format!("KEY is set in {name}.\n"));
    assert_eq!(posted_to(&[]), own);
    assert_eq!(posted_to(&["--mine"]), own);
    assert_eq!(posted_to(&["-w", ID, "--mine"]), own);
    assert_eq!(posted_to(&["-e", "development"]), shared("development"));
    assert_eq!(posted_to(&["-e", "production"]), shared("production"));
    for (short, name) in [
        ("dev", "development"),
        ("stg", "staging"),
        ("prod", "production"),
    ] {
        assert_eq!(posted_to(&["-e", short]), shared(name));
    }

    // A folder for another environment keeps to it, unless told otherwise.
    let file = cloak.folder.join("cloak.toml");
    fs::write(
        file,
        format!("workspace = '{ID}'\nenvironment = 'staging'\n"),
    )
    .unwrap();
    assert_eq!(posted_to(&[]), shared("staging"));
    assert_eq!(posted_to(&["--mine"]), own);

    let before = cloak.seen().len();
    let output = cloak.run(&["set", "KEY=1", "--mine", "-e", "staging"]);
    assert!(!output.status.success());
    assert_eq!(cloak.seen().len(), before);
}

#[test]
fn getting_finds_what_programs_get() {
    let cloak = cloak("effective", own_and_shared);
    assert_eq!(out(&cloak.run(&["get", "KEY"])), "my own\n");
    assert_eq!(out(&cloak.run(&["get", "SHARED"])), "everyone's\n");
    assert_eq!(
        out(&cloak.run(&["get", "KEY", "-e", "development"])),
        "everyone's\n"
    );
    let output = cloak.run(&["get", "SHARED", "--mine"]);
    assert!(err(&output).contains("no value of your own"));
    assert_eq!(out(&cloak.run(&["secrets"])), "KEY\nSHARED\n");
    assert_eq!(out(&cloak.run(&["secrets", "--mine"])), "KEY\n");
}

#[test]
fn on_read_a_shared_value_stays_hidden() {
    // To them development is their own, whichever way they ask.
    fn reply(line: &str) -> (u16, String) {
        if line.starts_with("POST") {
            (200, r#"{"changed":1,"isPersonal":true}"#.into())
        } else {
            own_and_shared("GET /mine")
        }
    }
    let cloak = cloak("read", reply);
    for arguments in [
        &["get", "SHARED"][..],
        &["get", "SHARED", "-e", "development"][..],
    ] {
        let output = cloak.run(arguments);
        assert!(!output.status.success());
        assert!(err(&output).contains("cannot read it"), "{}", err(&output));
    }
    assert_eq!(
        out(&cloak.run(&["set", "KEY=1", "-e", "development"])),
        "KEY is set in development (only you).\n"
    );
}

#[test]
fn setup_only_takes_environments_that_are_open() {
    let cloak = cloak("closed", |_| {
        (
            200,
            format!(
                r#"{{"email":"tom@northwindlabs.dev","workspaces":[{{"id":"{ID}","name":"Northwind Labs","suspended":false,"environments":["development"]}}]}}"#
            ),
        )
    });
    let setup = |environment| cloak.run(&["setup", "-w", "Northwind Labs", "-e", environment]);
    let output = setup("production");
    assert!(
        err(&output).contains("access to production"),
        "{}",
        err(&output)
    );
    assert!(setup("development").status.success());
}

#[test]
fn nothing_typed_changes_nothing() {
    let cloak = cloak("blank", secrets);
    for output in [
        cloak.run(&["set", "KEY"]),
        cloak.typed(&["set", "KEY"], "\n"),
    ] {
        assert!(!output.status.success());
        assert!(err(&output).contains("KEY="), "{}", err(&output));
    }
    let output = cloak.run(&["set", "KEY", "hunter2"]);
    assert!(!output.status.success());
    assert!(!err(&output).contains("hunter2"));
    assert!(cloak.seen().is_empty());
}

#[test]
fn importing_sends_a_whole_file() {
    let cloak = cloak("import", secrets);
    fs::write(cloak.folder.join(".env"), "A=1\n# no\nB='2'\n").unwrap();
    let output = cloak.run(&["import"]);
    assert_eq!(
        out(&output),
        "Imported 2 secrets to development (only you), 1 changed.\n"
    );
    assert!(
        cloak.seen()[0]
            .body
            .contains(r#"[{"name":"A","value":"1"},{"name":"B","value":"2"}]"#)
    );
    fs::write(cloak.folder.join("empty.env"), "# nothing\n").unwrap();
    assert!(!cloak.run(&["import", "empty.env"]).status.success());
    assert_eq!(cloak.seen().len(), 1);
}

fn two_workspaces(_: &str) -> (u16, String) {
    (
        200,
        format!(
            r#"{{"email":"maya@northwindlabs.dev","workspaces":[{{"id":"{ID}","name":"Northwind Labs","suspended":false}},{{"id":"{SECRET}","name":"Side Project","suspended":false}},{{"id":"x","name":"Old","suspended":true}}]}}"#
        ),
    )
}

#[test]
fn setup_links_a_folder() {
    let cloak = cloak("setup", two_workspaces);
    // It only asks in a terminal. Without one, both have to be given.
    for arguments in [
        &["setup"][..],
        &["setup", "--workspace", "Side Project"][..],
    ] {
        let output = cloak.run(arguments);
        assert!(err(&output).contains("--workspace"), "{}", err(&output));
    }
    for name in ["Old", "Unknown"] {
        assert!(
            !cloak
                .run(&["setup", "--workspace", name, "-e", "staging"])
                .status
                .success()
        );
    }
    let output = cloak.run(&["setup", "--workspace", "Side Project", "-e", "staging"]);
    assert_eq!(
        out(&output),
        "Linked to Side Project, staging. Saved in cloak.toml.\n",
        "{}",
        err(&output)
    );
    let saved = fs::read_to_string(cloak.folder.join("cloak.toml")).unwrap();
    assert!(saved.contains(SECRET) && saved.contains("environment = \"staging\""));
    assert!(!saved.contains(TOKEN));
}

//! Starts `.cmd` files on Windows, where npm, npx, pnpm and yarn are some. Needs Node.
#![cfg(windows)]

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::thread;

/// Gives every pass the same secret.
fn cloak() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim().to_lowercase();
                if line.is_empty() {
                    break;
                }
                if let Some(value) = line.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let body = r#"{"values":{"KEY":"sk_test_12345"}}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    url
}

/// A folder with `show`, which prints what it was given and answers with 7.
fn programs(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cloak-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let script = "console.log(JSON.stringify(process.argv.slice(2)), process.env.KEY)";
    fs::write(folder.join("show.js"), script).unwrap();
    let batch = "@node \"%~dp0show.js\" %*\r\n@exit /b 7\r\n";
    fs::write(folder.join("show.cmd"), batch).unwrap();
    folder
}

fn run(folder: &PathBuf, program: &[&str]) -> Output {
    let path = std::env::var("PATH").unwrap();
    Command::new(env!("CARGO_BIN_EXE_cloak"))
        .args(["run", "--pass", "abc", "--"])
        .args(program)
        .current_dir(folder)
        .env("PATH", format!("{};{path}", folder.display()))
        .env("CLOAK_URL", cloak())
        .output()
        .unwrap()
}

#[test]
fn a_cmd_file_starts_by_its_name() {
    let folder = programs("name");
    // Rust by itself doesn't find it. Once it does, `program.rs` can go.
    let path = std::env::var("PATH").unwrap();
    let alone = Command::new("show")
        .env("PATH", format!("{};{path}", folder.display()))
        .output();
    assert_eq!(alone.unwrap_err().kind(), ErrorKind::NotFound);

    // Its arguments arrive as they were, and none of them is a command.
    let given = ["a b", "c&echo d", "100%", "%PATH%", "say \"hi\"", ""];
    let output = run(&folder, &[&["show"], &given[..]].concat());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        r#"["a b","c&echo d","100%","%PATH%","say \"hi\"",""] [KEY hidden]"#,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(7));

    // By its path too, with slashes either way.
    for name in ["./show", ".\\show", "show.cmd"] {
        assert_eq!(run(&folder, &[name]).status.code(), Some(7), "{name}");
    }
    assert_eq!(run(&folder, &["no-such-program"]).status.code(), Some(127));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn npm_starts() {
    let folder = programs("npm");
    let output = run(&folder, &["npm", "--version"]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let version = String::from_utf8_lossy(&output.stdout);
    assert_eq!(version.trim().split('.').count(), 3, "{version}");
    fs::remove_dir_all(folder).unwrap();
}

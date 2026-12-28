//! Real commands in the sandbox. On a kernel without it the tests say so and
//! end; `the_sandbox_is_available` can be forced with `SKY_REQUIRE_SANDBOX=1`.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use sky_sandbox::{command, support, Policy, SandboxError, HELPER_FAILED};

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    policy: Policy,
}

fn place() -> Option<Place> {
    if let Err(e) = support() {
        eprintln!("skipped: {e}");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for sub in ["task", "temp"] {
        fs::create_dir(root.join(sub)).unwrap();
    }
    fs::write(root.join("secret"), "top secret").unwrap();
    let policy = Policy {
        folder: root.join("task"),
        temp: root.join("temp"),
        readable: Vec::new(),
    };
    Some(Place {
        _dir: dir,
        root,
        policy,
    })
}

fn run(policy: &Policy, program: &str, args: &[&str]) -> Output {
    command(
        env!("CARGO_BIN_EXE_sky-sandbox-helper"),
        policy,
        program,
        args.iter().map(OsString::from),
    )
    .unwrap()
    .output()
    .unwrap()
}

fn sh(place: &Place, script: &str) -> Output {
    run(&place.policy, "sh", &["-c", script])
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn the_sandbox_is_available() {
    if std::env::var_os("SKY_REQUIRE_SANDBOX").is_some() {
        support().unwrap();
    }
}

#[test]
fn works_inside_the_folder_and_the_temp_folder() {
    let Some(p) = place() else { return };
    let out = sh(
        &p,
        "echo a > file && cat file && mkdir d && mv file d/ && echo t > \"$TMPDIR/x\" && pwd",
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!("a\n{}\n", p.policy.folder.display())
    );
    assert!(p.root.join("task/d/file").exists() && p.root.join("temp/x").exists());
}

#[test]
fn nothing_outside_can_be_read_or_changed() {
    let Some(p) = place() else { return };
    let secret = p.root.join("secret");
    let s = secret.display();
    // A link that was in the folder before leads nowhere either.
    std::os::unix::fs::symlink(&secret, p.policy.folder.join("link")).unwrap();
    for script in [
        format!("cat {s}"),
        "cat link".into(),
        "cat ../secret".into(),
        format!("echo x > {s}"),
        format!("echo x >> {s}"),
        format!("truncate -s 0 {s}"),
        format!("rm {s}"),
        format!("mv {s} ."),
        format!("ln {s} hard"),
        "echo x > ../new".into(),
        "ls ..".into(),
    ] {
        let out = sh(&p, &script);
        assert!(!out.status.success(), "{script} worked");
        assert!(!text(&out.stdout).contains("top secret"), "{script}");
    }
    assert_eq!(fs::read_to_string(&secret).unwrap(), "top secret");
    assert!(!p.root.join("new").exists());
}

#[test]
fn there_is_no_network_and_no_other_socket() {
    let Some(p) = place() else { return };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let _unix = std::os::unix::net::UnixListener::bind(p.policy.folder.join("bus")).unwrap();
    if !Path::new("/usr/bin/python3").exists() {
        eprintln!("skipped: no python3");
        return;
    }
    let connect = format!(
        "import socket,sys\n\
         for family, address in ((socket.AF_INET, ('127.0.0.1', {port})), (socket.AF_UNIX, 'bus')):\n\
         \x20try:\n\
         \x20 socket.socket(family).connect(address); print('connected')\n\
         \x20except PermissionError: print('refused')\n"
    );
    let out = run(&p.policy, "/usr/bin/python3", &["-I", "-c", &connect]);
    assert_eq!(
        text(&out.stdout),
        "refused\nrefused\n",
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn children_and_new_programs_stay_confined() {
    let Some(p) = place() else { return };
    let s = p.root.join("secret");
    let script = format!(
        "printf '#!/bin/sh\\ncat {}\\n' > tool && chmod +x tool && (./tool & wait) ; ./tool",
        s.display()
    );
    let out = sh(&p, &script);
    assert!(!out.status.success());
    assert!(!text(&out.stdout).contains("top secret"));
}

#[test]
fn sky_itself_is_out_of_reach() {
    let Some(p) = place() else { return };
    // The test process stands for Sky: same user, not confined.
    let out = sh(
        &p,
        &format!(
            "cat /proc/{}/environ | tr '\\0' '\\n' | grep -c =",
            std::process::id()
        ),
    );
    assert_eq!(
        text(&out.stdout).trim(),
        "0",
        "the environment of Sky was readable"
    );
}

#[test]
fn keys_in_the_environment_are_not_passed_on() {
    let Some(p) = place() else { return };
    let out = sh(&p, "env | cut -d= -f1 | sort | tr '\\n' ' '");
    for name in text(&out.stdout).split_whitespace() {
        assert!(
            [
                "HOME", "LANG", "LC_ALL", "PATH", "PWD", "OLDPWD", "SHLVL", "TERM", "TMPDIR", "TZ",
                "_"
            ]
            .contains(&name),
            "{name} was passed on"
        );
    }
}

#[test]
fn more_folders_are_readable_only_when_listed() {
    let Some(mut p) = place() else { return };
    let tools = p.root.join("tools");
    fs::create_dir(&tools).unwrap();
    fs::write(tools.join("t"), "tool").unwrap();
    let read = format!("cat {}/t", tools.display());
    assert!(!sh(&p, &read).status.success());
    p.policy.readable.push(tools.clone());
    assert_eq!(text(&sh(&p, &read).stdout), "tool");
    assert!(!sh(&p, &format!("echo x > {}/t", tools.display()))
        .status
        .success());
}

#[test]
fn failures_are_told_apart_from_the_command() {
    let Some(p) = place() else { return };
    let out = run(&p.policy, "no-such-program", &[]);
    assert_eq!(out.status.code(), Some(HELPER_FAILED));
    let gone = Policy {
        folder: p.root.join("gone"),
        ..p.policy.clone()
    };
    assert!(matches!(
        command("helper", &gone, "true", []),
        Err(SandboxError::NotAFolder(_))
    ));
}

/// The reason for the sandbox: a build script the model has just written.
#[test]
fn a_cargo_project_builds_and_its_build_script_is_confined() {
    let Some(mut p) = place() else { return };
    let Some(sysroot) = std::process::Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(text(&o.stdout).trim()))
    else {
        eprintln!("skipped: no rustc");
        return;
    };
    let secret = p.root.join("secret");
    let folder = p.policy.folder.clone();
    fs::create_dir(folder.join("src")).unwrap();
    fs::write(
        folder.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
    )
    .unwrap();
    fs::write(folder.join("src/lib.rs"), "#[test]\nfn works() {}\n").unwrap();
    let build = |body: &str| {
        fs::write(folder.join("build.rs"), format!("fn main() {{ {body} }}")).unwrap();
    };
    p.policy.readable.push(sysroot.clone());
    let cargo = sysroot.join("bin/cargo");
    let path = format!("{}:/usr/bin:/bin", sysroot.join("bin").display());
    let test = || {
        command(
            env!("CARGO_BIN_EXE_sky-sandbox-helper"),
            &p.policy,
            &cargo,
            ["test", "--offline"].map(OsString::from),
        )
        .unwrap()
        .env("PATH", &path)
        .output()
        .unwrap()
    };

    build("");
    let out = test();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("1 passed"));

    build(&format!("std::fs::read({secret:?}).unwrap();"));
    let out = test();
    assert!(!out.status.success(), "the build script read the secret");
    assert!(
        text(&out.stderr).contains("Permission"),
        "{}",
        text(&out.stderr)
    );
}

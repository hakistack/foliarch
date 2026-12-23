//! The command line as scripts use it: files, exit codes and JSON.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

#[path = "../../folio/tests/common/mod.rs"]
mod common;

use common::{Docx, p};

fn folio(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_folio"))
        .current_dir(directory)
        .args(args)
        .output()
        .unwrap()
}

fn write(directory: &Path, name: &str, text: &str) {
    let path = directory.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, Docx::new(p("", text)).build()).unwrap();
}

#[test]
fn a_directory_keeps_its_structure_and_bad_files_do_not_stop_the_rest() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "in/a.docx", "a");
    write(root, "in/deep/b.docx", "b");
    std::fs::write(root.join("in/broken.docx"), "not a document").unwrap();
    std::fs::write(root.join("in/~$a.docx"), "lock file").unwrap();

    let args = [
        "convert", "in", "--to", "pdf", "--outdir", "out", "-r", "--json",
    ];
    let output = folio(root, &args);
    assert_eq!(output.status.code(), Some(1));
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let count = |ok: bool| lines.iter().filter(|line| line["ok"] == ok).count();
    assert_eq!((count(true), count(false)), (2, 1));
    assert!(root.join("out/a.pdf").exists() && root.join("out/deep/b.pdf").exists());
    assert!(!root.join("out/broken.pdf").exists());
}

#[test]
fn mistakes_in_the_command_have_no_effect() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "x/a.docx", "a");
    write(root, "y/a.docx", "a");
    let colliding = [
        "convert", "x/a.docx", "y/a.docx", "--to", "pdf", "--outdir", "out",
    ];
    let no_format = ["convert", "x/a.docx"];
    for args in [&colliding[..], &no_format] {
        assert_eq!(folio(root, args).status.code(), Some(2));
    }
    assert!(!root.join("out").exists());
}

#[test]
fn text_goes_to_standard_output() {
    let directory = tempfile::tempdir().unwrap();
    write(directory.path(), "a.docx", "Grüße");
    let output = folio(directory.path(), &["extract-text", "a.docx"]);
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "Grüße");
}

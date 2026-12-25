//! The command line as scripts use it: files, exit codes and JSON.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

#[path = "../../folio/tests/common/mod.rs"]
mod common;

use common::{Docx, p, zip};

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

#[test]
fn an_index_finds_words_with_errors_and_keeps_one_version_of_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "in/lease.docx", "Contrato de arrendamiento en Madrid");
    write(root, "in/deep/memo.docx", "Nota \u{9b}31m sobre Madrid");
    let index = |inputs: &[&str]| folio(root, &[&["index", "all.idx"], inputs].concat());
    assert!(index(&["in", "-r"]).status.success());
    let search = |query: &str| -> Value {
        let output = folio(root, &["search", "all.idx", query, "--json"]);
        assert!(output.status.success());
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let found = search("arendamiento madrid");
    assert_eq!(
        (&found["total"], &found["complete"]),
        (&2.into(), &1.into())
    );
    assert_eq!(found["hits"][0]["file"], "in/lease.docx");
    assert_eq!(search("-contrato madrid")["total"], 1);

    write(root, "in/lease.docx", "Anulado");
    std::fs::write(root.join("in/broken.docx"), "not a document").unwrap();
    // The other files are read in spite of the broken one.
    let output = index(&["in/broken.docx", "in/lease.docx"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(search("arrendamiento")["total"], 0);
    assert_eq!(search("anulado")["total"], 1);

    let output = folio(root, &["search", "all.idx", "sobre"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("sobre Madrid") && !text.contains('\u{9b}'),
        "{text}"
    );
}

#[test]
fn headers_know_the_time_but_the_folder_only_on_request() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let package = "http://schemas.openxmlformats.org/package/2006/relationships";
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let relationship = |kind: &str, target: &str| {
        format!(
            r#"<Relationships xmlns="{package}"><Relationship Id="r" Type="{office}/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    let book = zip(vec![
        ("[Content_Types].xml".into(), r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#.into()),
        ("_rels/.rels".into(), relationship("officeDocument", "xl/workbook.xml")),
        ("xl/_rels/workbook.xml.rels".into(), relationship("worksheet", "s.xml")),
        ("xl/workbook.xml".into(), format!(r#"<workbook xmlns="{main}" xmlns:r="{office}"><sheets><sheet name="A" sheetId="1" r:id="r"/></sheets></workbook>"#)),
        ("xl/s.xml".into(), format!(r#"<worksheet xmlns="{main}"><sheetData/><headerFooter><oddHeader>&amp;D &amp;T &amp;Z&amp;F</oddHeader></headerFooter></worksheet>"#)),
    ]);
    std::fs::write(root.join("a.xlsx"), book).unwrap();
    let convert = |more: &[&str]| {
        let args = ["convert", "a.xlsx", "--to", "pdf", "--overwrite", "--json"];
        let output = folio(root, &[&args, more].concat());
        let found = serde_json::from_slice::<Value>(&output.stdout).ok()?;
        let found = found["diagnostics"].as_array()?.iter();
        let codes = found.filter_map(|own| own["code"].as_str().map(String::from));
        // Fonts depend on the system.
        Some(
            codes
                .filter(|code| code.starts_with("xlsx"))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(convert(&[]).unwrap(), ["xlsx.header-file-path"]);
    assert!(convert(&["--show-folder"]).unwrap().is_empty());
    let pdf = |time| {
        convert(&["--now", time]).unwrap();
        std::fs::read(root.join("a.pdf")).unwrap()
    };
    let first = pdf("2026-12-23T11:04");
    assert!(first == pdf("2026-12-23T11:04") && first != pdf("2026-12-24T11:04"));
    assert_eq!(convert(&["--now", "yesterday"]), None);
}

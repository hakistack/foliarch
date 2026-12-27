//! The command line as scripts use it: files, exit codes and JSON.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

#[path = "../../foliarch/tests/common/mod.rs"]
mod common;

use common::{Docx, p, zip};

fn foliarch(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_foliarch"))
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
    let output = foliarch(root, &args);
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
        assert_eq!(foliarch(root, args).status.code(), Some(2));
    }
    assert!(!root.join("out").exists());
}

#[test]
fn text_goes_to_standard_output() {
    let directory = tempfile::tempdir().unwrap();
    write(directory.path(), "a.docx", "Grüße");
    let output = foliarch(directory.path(), &["extract-text", "a.docx"]);
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "Grüße");
}

#[test]
fn an_index_finds_words_with_errors_and_keeps_one_version_of_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "in/lease.docx", "Contrato de arrendamiento en Madrid");
    write(root, "in/deep/memo.docx", "Nota \u{9b}31m sobre Madrid");
    let index = |inputs: &[&str]| foliarch(root, &[&["index", "all.idx"], inputs].concat());
    assert!(index(&["in", "-r"]).status.success());
    let search = |query: &str| -> Value {
        let output = foliarch(root, &["search", "all.idx", query, "--json"]);
        assert!(output.status.success());
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let found = search("arendamiento madrid");
    assert_eq!(
        (&found["total"], &found["complete"]),
        (&2.into(), &1.into())
    );
    let first = found["hits"][0]["file"].as_str().unwrap();
    assert_eq!(Path::new(first), Path::new("in/lease.docx"));
    assert_eq!(search("-contrato madrid")["total"], 1);

    write(root, "in/lease.docx", "Anulado");
    std::fs::write(root.join("in/broken.docx"), "not a document").unwrap();
    // The other files are read in spite of the broken one. Another way to write a
    // path does not make another document.
    let output = index(&["in/broken.docx", "./in//lease.docx"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(search("arrendamiento")["total"], 0);
    assert_eq!(search("anulado")["total"], 1);

    // Questions need a model, and an index that was made with it.
    let ask = ["search", "all.idx", "sobre", "--ask"];
    assert_eq!(foliarch(root, &ask).status.code(), Some(2));
    let with_model = [&ask[..], &["--meaning-model", "all.idx"]].concat();
    let output = foliarch(root, &with_model);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("model"));

    let output = foliarch(root, &["search", "all.idx", "sobre"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("sobre Madrid") && !text.contains('\u{9b}'),
        "{text}"
    );
}

#[test]
fn a_search_can_be_limited_to_kinds_folders_and_days() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "in/old.docx", "renta");
    write(root, "in/deep/new.docx", "renta");
    // A name that only starts like the folder.
    write(root, "in/deeper/other.docx", "renta");
    std::fs::write(root.join("in/deep/table.csv"), "renta;1\n").unwrap();
    let set = |name: &str, day: &str| {
        let day: jiff::civil::Date = day.parse().unwrap();
        // The last second of the day.
        let next = day
            .tomorrow()
            .unwrap()
            .to_zoned_datetime(jiff::tz::TimeZone::system());
        let time = std::time::SystemTime::try_from(next.unwrap().timestamp()).unwrap();
        let file = std::fs::File::options().write(true).open(root.join(name));
        let time = time - std::time::Duration::from_secs(1);
        file.unwrap().set_modified(time).unwrap();
    };
    set("in/old.docx", "2020-02-29");
    set("in/deep/new.docx", "2024-05-06");
    set("in/deep/table.csv", "2024-05-07");
    set("in/deeper/other.docx", "2024-05-08");
    assert!(
        foliarch(root, &["index", "all.idx", "./in", "-r"])
            .status
            .success()
    );
    let search = |filter: &[&str]| -> Vec<String> {
        let command = ["search", "all.idx", "renta", "--json"];
        let output = foliarch(root, &[&command, filter].concat());
        assert!(output.status.success(), "{output:?}");
        let found: Value = serde_json::from_slice(&output.stdout).unwrap();
        let hits = found["hits"].as_array().unwrap().iter();
        let names = hits.map(|hit| {
            let file = Path::new(hit["file"].as_str().unwrap());
            file.file_stem().unwrap().to_str().unwrap().to_owned()
        });
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    };
    assert_eq!(search(&["--kind", "csv"]), ["table"]);
    assert_eq!(search(&["--kind", "csv,docx"]).len(), 4);
    assert_eq!(search(&["--folder", "in/deep/"]), ["new", "table"]);
    assert_eq!(search(&["--folder", "."]).len(), 4);
    assert_eq!(search(&["--folder", "in/deep", "--kind", "docx"]), ["new"]);
    // Both days count.
    let days = ["--since", "2024-05-06", "--until", "2024-05-07"];
    assert_eq!(search(&days), ["new", "table"]);
    assert_eq!(search(&["--until", "2020-02-28"]), [""; 0]);
    assert_eq!(search(&["--until", "2020-02-29"]), ["old"]);
    let wrong = ["search", "all.idx", "renta", "--since", "2023-02-29"];
    assert_eq!(foliarch(root, &wrong).status.code(), Some(2));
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
        let output = foliarch(root, &[&args, more].concat());
        let found = serde_json::from_slice::<Value>(&output.stdout).ok()?;
        let found = found["diagnostics"].as_array()?.iter();
        let codes = found.filter_map(|own| own["code"].as_str().map(String::from));
        // Fonts depend on the system.
        Some(
            codes
                .filter(|code| code.starts_with("excel"))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(convert(&[]).unwrap(), ["excel.header-file-path"]);
    assert!(convert(&["--show-folder"]).unwrap().is_empty());
    let pdf = |time| {
        convert(&["--now", time]).unwrap();
        std::fs::read(root.join("a.pdf")).unwrap()
    };
    let first = pdf("2026-12-23T11:04");
    assert!(first == pdf("2026-12-23T11:04") && first != pdf("2026-12-24T11:04"));
    assert_eq!(convert(&["--now", "yesterday"]), None);
}

#[test]
fn a_template_becomes_one_document_for_each_file_with_data() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let put = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    std::fs::create_dir(root.join("t")).unwrap();
    put("t/style.css", "@page { size: A5 } h1 { break-after: page }");
    put("t/part.html", "<p>{{ name }}</p>");
    put(
        "t/letter.folio.html",
        "<link rel=\"stylesheet\" href=\"style.css\"><h1>Hello</h1><folio-include src=\"part.html\"/>",
    );
    put("ana.json", r#"{"name": "Ana & Co"}"#);
    put("bo.json", r#"{"name": "Bo"}"#);
    put("bad.json", r#"{"nmae": "x"}"#);

    let mut args = vec!["render", "t/letter.folio.html", "--outdir", "out", "--json"];
    args.extend([
        "--data", "ana.json", "--data", "bad.json", "--data", "bo.json",
    ]);
    let output = foliarch(root, &args);
    assert_eq!(output.status.code(), Some(1));
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        (&lines[0]["ok"], &lines[0]["pages"]),
        (&true.into(), &2.into())
    );
    assert_eq!(
        lines[0]["diagnostics"].as_array().unwrap().len(),
        0,
        "{}",
        lines[0]
    );
    let problem = &lines[1]["problems"][0];
    assert_eq!(
        (&problem["file"], &problem["line"]),
        (&"part.html".into(), &1.into())
    );
    assert!(root.join("out/ana.pdf").exists() && root.join("out/bo.pdf").exists());
    assert!(!root.join("out/bad.pdf").exists());

    // HTML goes to the standard output, and a PDF file next to the template.
    let html = foliarch(
        root,
        &[
            "render",
            "t/letter.folio.html",
            "--data",
            "ana.json",
            "--to",
            "html",
        ],
    );
    assert!(
        String::from_utf8(html.stdout)
            .unwrap()
            .ends_with("<p>Ana &amp; Co</p>")
    );
    let args = ["render", "t/letter.folio.html", "--data", "ana.json"];
    assert_eq!(foliarch(root, &args).status.code(), Some(0));
    assert!(root.join("t/letter.pdf").exists());
    // It does not replace the file, unless the command says so.
    assert_eq!(foliarch(root, &args).status.code(), Some(1));

    let check = |data: &str| {
        foliarch(
            root,
            &["template", "check", "t/letter.folio.html", "--data", data],
        )
        .status
        .code()
    };
    assert_eq!((check("ana.json"), check("bad.json")), (Some(0), Some(1)));
}

#[test]
fn a_word_template_becomes_a_pdf_or_a_word_document() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "letter.docx", "Dear {{ name }}, welcome");
    std::fs::write(root.join("ana.json"), r#"{"name": "Ana & Co"}"#).unwrap();

    let render = |output: &str, others: &[&str]| {
        let args = ["render", "letter.docx", "--data", "ana.json", "-o", output];
        foliarch(root, &[&args[..], others].concat()).status.code()
    };
    assert_eq!(render("out.docx", &[]), Some(0));
    assert_eq!(render("out.pdf", &[]), Some(0));
    for name in ["out.docx", "out.pdf"] {
        let text = foliarch(root, &["extract-text", name]).stdout;
        let text = String::from_utf8(text).unwrap();
        assert_eq!(text.trim(), "Dear Ana & Co, welcome", "{name}");
    }
    // Its pages have the size that the template says.
    assert_eq!(render("other.pdf", &["--page-size", "A5"]), Some(2));
    assert_eq!(render("other.html", &[]), Some(2));

    write(root, "bad.docx", "{{ if name }}");
    let check = |name: &str| foliarch(root, &["template", "check", name]).status.code();
    assert_eq!(
        (check("letter.docx"), check("bad.docx")),
        (Some(0), Some(1))
    );
}

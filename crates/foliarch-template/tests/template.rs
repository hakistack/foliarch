//! Templates with their data, as programs use them.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

use foliarch_core::calendar::Moment;
use foliarch_core::{Error, TemplateProblem};
use foliarch_template::{Model, Sources, Templates};

fn sources(files: &[(&str, &str)]) -> Sources {
    let add = |all: Sources, (name, text): &(&str, &str)| all.with(*name, text.as_bytes());
    files.iter().fold(Sources::new(), add)
}

fn render(files: &[(&str, &str)], text: &str, data: &str) -> Result<String, Error> {
    let template = Templates::new()
        .sources(sources(files))
        .compile_named("main.html", text)?;
    template.render(&Model::from_json(data)?)
}

fn problems(result: Result<String, Error>) -> Vec<TemplateProblem> {
    match result {
        Err(Error::Template(problems)) => problems,
        other => panic!("{other:?}"),
    }
}

/// File, line, column and code of the first problem, and its message.
fn problem(result: Result<String, Error>) -> (String, String) {
    let first = problems(result).remove(0);
    let place = format!(
        "{}:{}:{} {}",
        first.file, first.line, first.column, first.code
    );
    (place, first.message)
}

#[test]
fn a_layout_surrounds_a_document_and_its_slots() {
    let layout = "<html><head><title>{{ title }}</title><folio-slot name=\"head\"></folio-slot></head>\
        <body><folio-slot name=\"top\"><h1>usual</h1></folio-slot><main><folio-slot/></main>\
        <folio-slot name=\"end\"><footer>usual</footer></folio-slot></body></html>";
    let document = "<!-- a bill --><folio-include src=\"layout.html\">\
        <style slot=\"head\">p { color: red }</style>\
        <template slot=\"top\"><h1>Bill</h1></template>\
        <p>{{ total }}</p></folio-include>";
    let html = render(
        &[("layout.html", layout)],
        document,
        r#"{"title": "T", "total": 3}"#,
    );
    let expected = "<!-- a bill --><html><head><title>T</title>\
        <style slot=\"head\">p { color: red }</style></head>\
        <body><h1>Bill</h1><main><p>3</p></main><footer>usual</footer></body></html>";
    assert_eq!(html.unwrap(), expected);
}

#[test]
fn slots_pass_through_several_files() {
    let files = [
        (
            "outer.html",
            "[<folio-slot></folio-slot>|<folio-slot name='side'>-</folio-slot>]",
        ),
        (
            "inner.html",
            "<folio-include src='outer.html'><i slot='side'>s</i>(<folio-slot></folio-slot>)</folio-include>",
        ),
    ];
    let html = render(
        &files,
        "<folio-include src='inner.html'>x</folio-include>",
        "{}",
    );
    assert_eq!(html.unwrap(), "[(x)|<i slot='side'>s</i>]");
}

#[test]
fn a_part_sees_the_data_of_the_place_that_includes_it() {
    let files = [("line.html", "<li>{{ item.name }}</li>")];
    let text = "<ul><folio-include src=\"line.html\" sb-for=\"item in items\"/></ul>\
        <folio-include src=\"line.html\" sb-if=\"item != null\"/>";
    let html = Templates::new()
        .allow_missing(true)
        .sources(sources(&files))
        .compile(text)
        .and_then(|template| {
            template.render(&Model::from_json(
                r#"{"items": [{"name": "a"}, {"name": "b&"}]}"#,
            )?)
        });
    assert_eq!(html.unwrap(), "<ul><li>a</li><li>b&amp;</li></ul>");
}

#[test]
fn values_in_styles_are_harmless() {
    let text = "<style>:root { --main: {{ color }} }</style>\
        <p style=\"width: {{ part * 100 }}%; color: {{ color }}\">x</p>";
    let html = render(&[], text, r##"{"color": "#06c", "part": 0.35}"##).unwrap();
    assert_eq!(
        html,
        "<style>:root { --main: #06c }</style><p style=\"width: 35.00%; color: #06c\">x</p>",
    );
    let text = "<p id=a\n\tstyle = \"color: {{ color }}\">x</p><p STYLE='color: {{ color }}'>y</p>";
    let html = render(&[], text, r#"{"color": "red"}"#).unwrap();
    assert_eq!(html.to_lowercase().matches("style").count(), 2, "{html}");
    assert!(
        html.is_ascii() && html.matches("color: red").count() == 2,
        "{html}"
    );
    for value in [
        "red } * { display: none",
        "url(x)\\\"",
        "red; position: fixed",
        "a/*",
    ] {
        let data = format!(r#"{{"color": "{value}", "part": 1}}"#);
        let in_sheet = "<p>\n</p><style>a { color: {{ color }} }</style>";
        let (place, _) = problem(render(&[], in_sheet, &data));
        assert_eq!(place, "main.html:2:23 template.style", "{value}");
        let in_element = "<p style='color: {{ color }}'>x</p>";
        let (place, _) = problem(render(&[], in_element, &data));
        assert!(place.starts_with("main.html:1:"), "{place}");
    }
}

#[test]
fn problems_have_the_place_in_the_file_that_has_them() {
    let files = [
        ("part.html", "<p>ok</p>\n<p>  {{ customer.nmae }}</p>"),
        ("broken.html", "<p>\n  <b>{{ 1 + }}</b></p>"),
        ("a.html", "<folio-include src='b.html'/>"),
        ("b.html", "\n <folio-include src='a.html'/>"),
        ("plain.html", "<p>no slot</p>"),
    ];
    let data = r#"{"customer": {"name": "x"}}"#;
    let place = |text: &str| problem(render(&files, text, data));

    let (at, message) = place("<div>\n<folio-include src='part.html'/></div>");
    assert_eq!(at, "part.html:2:18 SBR2001", "{message}");
    assert!(message.contains("nmae"), "{message}");
    let (at, _) = place("<folio-include src='broken.html'/>");
    assert!(at.starts_with("broken.html:2:"), "{at}");
    // The function that this crate adds before does not move what follows.
    let (at, _) = place("<p style='color: {{ customer.name }}'>{{ other }}</p>");
    assert_eq!(at, "main.html:1:42 SBR2001");

    let (at, message) = place("<folio-include src='a.html'/>");
    assert_eq!(at, "b.html:2:2 template.cycle");
    assert!(message.contains("a.html → b.html → a.html"), "{message}");
    let (at, message) = place("<p></p> <folio-include src='none.html'/>");
    assert_eq!(at, "main.html:1:29 template.include");
    assert!(message.contains("none.html"), "{message}");
    let (at, _) = place("<folio-include src='{{ x }}'/>");
    assert_eq!(at, "main.html:1:21 template.include");
    let (at, _) = place("<folio-include src='plain.html'><p slot='x'>a</p></folio-include>");
    assert_eq!(at, "main.html:1:33 template.slot");
    let (at, _) = place("<folio-include src='plain.html'>a</folio-include>");
    assert_eq!(at, "main.html:1:33 template.slot");
    let (at, _) = place("<folio-include src='plain.html'>");
    assert_eq!(at, "main.html:1:1 template.syntax");
}

#[test]
fn a_template_that_includes_more_and_more_ends() {
    let twice = |name: &str| format!("<folio-include src='{name}'/>").repeat(10);
    let names: Vec<String> = (0..20).map(|index| format!("{index}.html")).collect();
    let texts: Vec<String> = names.iter().skip(1).map(|name| twice(name)).collect();
    let mut files: Vec<(&str, &str)> = names
        .iter()
        .zip(&texts)
        .map(|(name, text)| (&**name, &**text))
        .collect();
    files.push(("19.html", ""));
    let (place, _) = problem(render(&files, "<folio-include src='0.html'/>", "{}"));
    assert!(place.ends_with("template.limit"), "{place}");
}

#[test]
fn amounts_are_exact_and_dates_can_be_written() {
    let text = "<p>{{ a + b }} {{ big }} {{ date.to_string day '%d/%m/%Y' }} \
        {{ time | date.to_string '%H:%M' }} {{ text }} {{ nothing }}</p>";
    let data = r#"{"a": 0.1, "b": 0.2, "big": 1234567.89, "day": {"$date": "2026-02-28"},
        "time": {"$date": "2026-02-28T14:05:00.123+01:00"}, "text": "2026-02-28", "nothing": null}"#;
    let html = render(&[], text, data).unwrap();
    assert_eq!(html, "<p>0.3 1234567.89 28/02/2026 14:05 2026-02-28 </p>");
    let data = r#"{"a": {"$decimal": "1234567890123456789.10"}, "b": {"$decimal": "0.05"}}"#;
    let html = render(&[], "{{ a }} {{ a + b }}", data).unwrap();
    assert_eq!(html, "1234567890123456789.10 1234567890123456789.15");
    // A member with the name of the functions hides them.
    let text = "{{ date | date.to_string '%F' }}";
    let (_, message) = problem(render(&[], text, r#"{"date": {"$date": "2026-02-28"}}"#));
    assert!(message.contains("hides the functions `date."), "{message}");
    let wrong_amount = r#"{"d": {"$decimal": "1,5"}}"#;
    for wrong in [
        r#"{"d": {"$date": "2026-02-30"}}"#,
        wrong_amount,
        "[1]",
        "{",
    ] {
        assert!(
            matches!(Model::from_json(wrong), Err(Error::Template(_))),
            "{wrong}"
        );
    }
}

#[test]
fn a_template_gets_nothing_that_the_program_does_not_allow() {
    let data = Model::from_json(r#"{"x": "<b>"}"#).unwrap();
    let place = |templates: &Templates, text: &str| {
        problem(templates.compile(text).and_then(|own| own.render(&data))).0
    };
    let usual = Templates::new();
    assert!(place(&usual, "<p>{{ date.now }}</p>").ends_with("SBR4001"));
    assert!(place(&usual, "<p sb-html='x'></p>").ends_with("SBR1105"));
    assert!(place(&usual, "<p>{{ missing }}</p>").ends_with("SBR2001"));
    assert!(usual.load("/etc/passwd").is_err());

    let open = Templates::new()
        .allow_missing(true)
        .allow_raw_html(true)
        .now(Moment::parse("2026-12-26T10:00").unwrap());
    let text = "<p sb-html='x'></p>{{ date.now | date.to_string '%F' }}{{ missing.name }}";
    let html = open
        .compile(text)
        .and_then(|own| own.render(&data))
        .unwrap();
    assert_eq!(html, "<p><b></p>2026-12-26");
    // Data can bring a present of their own, but only if the program allows one.
    let later = data.now(Moment::parse("2027-01-02T03:04").unwrap());
    let present = "{{ date.now | date.to_string '%F' }}";
    assert_eq!(
        open.compile(present).unwrap().render(&later).unwrap(),
        "2027-01-02"
    );
    assert!(usual.compile(present).unwrap().render(&later).is_err());
}

#[test]
fn endless_templates_stop() {
    let text = "<i sb-for='a in 1..999999'><b sb-for='b in 1..999999'>x</b></i>";
    assert!(!problems(render(&[], text, "{}")).is_empty());
}

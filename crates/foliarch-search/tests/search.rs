//! What callers can rely on.

#![allow(clippy::unwrap_used)]

use foliarch_core::scan::{LineGap, PagePicture, ScanPage, TextLine, TextWord};
use foliarch_core::{Error, Twips};
use foliarch_search::{Document, Filter, Index, Page, Source, Word};

/// An index of documents with a title and a page. Their ids are their numbers.
fn index(documents: &[(&str, &str)]) -> Index {
    let mut index = Index::new(&["title", "body"]);
    for (number, (title, page)) in documents.iter().enumerate() {
        add(&mut index, &number.to_string(), title, page);
    }
    index
}

fn add(index: &mut Index, id: &str, title: &str, page: &str) {
    let document = Document {
        id,
        fields: vec![("title", title)],
        pages: vec![Page::from(page)],
        ..Default::default()
    };
    index.add(&document).unwrap();
}

/// Ids of all documents that a query finds.
fn ids(index: &Index, query: &str) -> Vec<String> {
    let results = index.search(query, usize::MAX, 0);
    assert_eq!(results.total, results.hits.len());
    results.hits.into_iter().map(|hit| hit.id).collect()
}

/// Whether a query, as a finished word, finds a document with only this word.
fn finds(word: &str, query: &str) -> bool {
    !ids(&index(&[("", word)]), &format!("{query} -zzz")).is_empty()
}

#[test]
fn errors_are_allowed_up_to_the_length_of_the_word() {
    for (word, query, is_found) in [
        // Three letters must be right, whatever the document has.
        ("casa", "cas", false),
        ("cas", "casa", true),
        ("sol", "s0l", false),
        // Four letters can have one error of each kind, but not two.
        ("casa", "csa", false),
        ("casa", "caso", true),
        ("casa", "acsa", true),
        ("casa", "casas", true),
        ("casa", "coso", false),
        ("camion", "caimno", false),
        // Seven letters still can have only one, and eight two.
        ("factura", "fectora", false),
        ("facturas", "fectoras", true),
        ("facturas", "fectorax", false),
        ("facturas", "afctruas", true),
        // Characters that look alike cost half as much.
        ("sols", "5o1s", true),
        ("sols", "5o15", false),
        ("modem", "rnodern", true),
        ("rnodern", "modem", true),
        ("claro", "daro", true),
        ("claro", "dara", false),
    ] {
        assert_eq!(finds(word, query), is_found, "{query} for {word}");
    }
}

#[test]
fn each_rule_of_the_order_decides_when_those_before_are_equal() {
    let query = "ley común";
    let documents = [
        // More important field, but older than the next.
        ("ley común", ""),
        ("", "otra ley común"),
        ("", "ley muy común"),
        ("", "común ley"),
        ("", "una ley que ya no es común"),
        ("ley", "común"),
        // The page is less important than the title.
        ("", "ley comun"),
        ("ley comunes", ""),
        ("ley cornun", ""),
        ("ley camun", ""),
        ("", "común y común"),
        ("ley", "ley"),
    ];
    let index = index(&documents);
    let expected = ["0", "1", "3", "2", "4", "5", "6", "7", "8", "9", "11", "10"];
    assert_eq!(ids(&index, query), expected);
    let results = index.search(query, 3, 4);
    assert_eq!((results.total, results.complete), (12, 10));
    let hits: Vec<_> = results.hits.iter().map(|hit| &*hit.id).collect();
    assert_eq!(hits, ["4", "5", "6"]);
    assert_eq!(index.search(query, 5, 11).hits.len(), 1);
    assert_eq!(index.search(query, 5, 12).hits, []);
}

#[test]
fn phrases_and_excluded_words_are_exact() {
    let index = index(&[
        ("", "la casa blanca"),
        ("", "blanca casa"),
        ("casa", "blanca"),
        ("", "la CASA-Bláncá del río"),
        ("", "casa blanco"),
    ]);
    assert_eq!(ids(&index, "\"casa blanca\""), ["0", "3"]);
    assert_eq!(ids(&index, "\"casa blanca\" rio"), ["3", "0"]);
    assert_eq!(ids(&index, "\"casa blan"), ["4", "3", "0"]);
    assert_eq!(ids(&index, "blanca -\"casa blanca\""), ["2", "1", "4"]);
    assert_eq!(ids(&index, "casa -blanca"), ["4"]);
    assert_eq!(ids(&index, "-blanca"), [""; 0]);
}

#[test]
fn replaced_and_removed_documents_leave_nothing() {
    let mut index = index(&[("viejo", "papel"), ("otro", "papel")]);
    // Often enough that the index is built again in between.
    for round in 0..50 {
        add(&mut index, "0", "nuevo", &format!("carta{round}"));
        assert_eq!(index.len(), 2);
        assert_eq!(ids(&index, "viejo"), [""; 0]);
        assert_eq!(ids(&index, "\"papel\""), ["1"]);
        assert_eq!(ids(&index, &format!("\"carta{round}\"")), ["0"]);
        assert_eq!(ids(&index, "nuevo"), ["0"]);
    }
    let unknown = Document {
        id: "0",
        fields: vec![("subject", "carta")],
        ..Default::default()
    };
    assert!(matches!(
        index.add(&unknown),
        Err(Error::InvalidDocument { .. })
    ));
    assert_eq!(ids(&index, "nuevo"), ["0"]);

    assert!(index.remove("0"));
    assert!(!index.remove("0"));
    assert_eq!(ids(&index, "nuevo"), [""; 0]);
    assert_eq!(ids(&index, "papel"), ["1"]);
    assert!(index.remove("1"));
    assert!(index.is_empty());
    assert_eq!(ids(&index, "papel"), [""; 0]);
}

#[test]
fn filters_need_a_value_of_every_label_and_a_time() {
    let mut index = Index::new(&["title"]);
    for (id, kind, folders, time) in [
        ("0", "pdf", vec!["a"], Some(10)),
        ("1", "doc", vec!["a", "a/b"], Some(20)),
        ("2", "pdf", vec!["a", "a/b"], None),
        ("3", "png", vec![], Some(30)),
    ] {
        let mut labels = vec![("kind", kind)];
        labels.extend(folders.into_iter().map(|folder| ("folder", folder)));
        let document = Document {
            id,
            fields: vec![("title", "casa blanca")],
            labels,
            time,
            ..Default::default()
        };
        index.add(&document).unwrap();
    }
    let find = |index: &Index, query, labels: &[(&'static str, &[&'static str])], times| {
        let labels = labels.iter().map(|(name, values)| (*name, values.to_vec()));
        let filter = Filter {
            labels: labels.collect(),
            times,
        };
        let results = index.search_filtered(query, &filter, 10, 0);
        assert_eq!(
            (results.total, results.complete),
            (results.hits.len(), results.total)
        );
        results
            .hits
            .into_iter()
            .map(|hit| hit.id)
            .collect::<Vec<_>>()
    };
    let check = |index: &Index| {
        for query in ["casa", "\"casa blanca\"", "blanca casa"] {
            assert_eq!(find(index, query, &[], None), ["3", "2", "1", "0"]);
            assert_eq!(
                find(index, query, &[("kind", &["pdf", "png"])], None),
                ["3", "2", "0"]
            );
            let both: [(_, &[_]); 2] = [("kind", &["pdf"]), ("folder", &["a/b"])];
            assert_eq!(find(index, query, &both, None), ["2"]);
            // The first time counts and the last one does not.
            assert_eq!(find(index, query, &[], Some(10..30)), ["1", "0"]);
            // A value belongs to its name.
            assert_eq!(find(index, query, &[("folder", &["pdf"])], None), [""; 0]);
            assert_eq!(find(index, query, &[("kind", &[])], None), [""; 0]);
        }
        // Labels are not text.
        assert_eq!(ids(index, "pdf"), [""; 0]);
    };
    check(&index);
    check(&Index::load(&index.save()).unwrap());
    // Often enough that the index is built again in between.
    for _ in 0..20 {
        add(&mut index, "other", "", "papel");
        check(&index);
    }
}

/// A direction in the plane, by its angle.
fn vector(degrees: f32) -> Vec<f32> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    vec![cos, sin]
}

/// Ids of the documents that answer a question.
fn answers(index: &Index, question: &str, degrees: f32) -> Vec<String> {
    let answers = index.answers(question, &vector(degrees), &Filter::default(), 9, 0);
    answers
        .unwrap()
        .into_iter()
        .map(|answer| answer.id)
        .collect()
}

#[test]
fn answers_have_the_direction_of_the_question_and_then_its_words() {
    let mut index = Index::with_vectors(&["name", "text"], "model", 2);
    let rent = "El inquilino paga cada mes al dueño.";
    let mut put = |id: &str, name: &str, text: &str, degrees: &[f32]| {
        let document = Document {
            id,
            fields: vec![("name", name), ("text", text)],
            labels: vec![("kind", id)],
            vectors: degrees.iter().map(|&degrees| vector(degrees)).collect(),
            ..Default::default()
        };
        index.add(&document)
    };
    // Two passages, of which the second one is nearer.
    let long = format!("{}fin. {}", "uno ".repeat(99), "dos ".repeat(60));
    put("old", "", rent, &[0.0]).unwrap();
    put("old", "", rent, &[90.0]).unwrap();
    put("near", "", rent, &[20.0]).unwrap();
    put("long", "", &long, &[80.0, 10.0]).unwrap();
    put("named", "Acta 4711", rent, &[15.0]).unwrap();
    put("without", "", rent, &[]).unwrap();
    assert!(put("long", "", &long, &[1.0]).is_err());

    let index = Index::load(&index.save()).unwrap();
    assert_eq!(index.model(), Some("model"));
    assert_eq!(answers(&index, "", 0.0), ["long", "named", "near", "old"]);
    assert_eq!(answers(&index, "", 88.0), ["old", "long", "near", "named"]);
    // A rare word outweighs a small difference and not a large one.
    assert_eq!(answers(&index, "el acta 4711", 0.0)[0], "named");
    assert_eq!(answers(&index, "acta 4711", 100.0)[0], "old");
    // Quotation marks and minus signs are only punctuation.
    let expected = ["named", "near", "long", "old"];
    assert_eq!(answers(&index, "«mes cada» -mes", 0.0), expected);

    let filter = Filter {
        labels: vec![("kind", vec!["near", "long"])],
        times: None,
    };
    let found = index.answers("¿dos meses?", &vector(5.0), &filter, 1, 0);
    let answer = &found.unwrap()[0];
    assert_eq!(answer.id, "long");
    assert!(answer.text.starts_with("dos dos") && answer.text.ends_with("dos"));
    assert_eq!(answer.highlights[1], 4..7);
    let next = index.answers("¿dos meses?", &vector(5.0), &filter, 9, 1);
    assert_eq!(next.unwrap().len(), 1);
    assert!(index.answers("", &[1.0], &filter, 9, 0).is_err());
}

#[test]
fn an_answer_on_a_scan_has_the_places_of_its_lines() {
    let words = [
        "La", "renta", "se", "paga", "por", "ade-", "lantado", "en", "enero",
    ];
    let words = words.iter().enumerate().map(|(at, text)| {
        let (row, column) = (at / 3, at % 3);
        let [x, y] = [column as f32 * 100.0, row as f32 * 50.0];
        Word {
            text: text.trim_end_matches('-'),
            area: Some([x, y + at as f32 % 2.0, x + 90.0, y + 40.0]),
            is_divided: text.ends_with('-'),
        }
    });
    let page = Page {
        words: words.collect(),
    };
    let mut document = Document {
        id: "scan",
        pages: vec![Page::from("Página 1"), page],
        ..Default::default()
    };
    assert_eq!(
        document.passages(),
        ["La renta se paga por adelantado en enero"]
    );
    document.vectors = vec![vector(0.0)];
    let mut index = Index::with_vectors(&[], "model", 2);
    // Often enough that the index is built again in between.
    for _ in 0..9 {
        index.add(&document).unwrap();
    }
    let found = index.answers("adelantado", &vector(0.0), &Filter::default(), 9, 0);
    let [answer] = &found.unwrap()[..] else {
        panic!("one document has one answer");
    };
    assert_eq!(answer.source, Source::Page(1));
    assert_eq!(answer.highlights.len(), 1);
    assert_eq!(
        &answer.text[answer.highlights[0].clone()],
        "ade\u{ad}lantado"
    );
    assert_eq!(
        answer.areas,
        [
            [0.0, 0.0, 290.0, 40.0],
            [0.0, 50.0, 290.0, 90.0],
            [0.0, 100.0, 290.0, 140.0]
        ]
    );
}

fn line(start: [f32; 2], angle: f32, words: &[(&str, [f32; 2])]) -> TextLine {
    let words = words.iter().map(|&(text, span)| TextWord {
        text: text.into(),
        span,
        confidence: 1.0,
    });
    TextLine {
        start,
        length: 1000.0,
        height: 100.0,
        angle,
        words: words.collect(),
        confidence: 1.0,
        gap: LineGap::Line,
    }
}

#[test]
fn a_hit_shows_where_the_words_are_on_a_scan() {
    let page = |lines| ScanPage {
        size: [Twips(12_000), Twips(16_000)],
        picture: PagePicture::File([].into(), Default::default()),
        lines,
        header: 0,
        footer: 0,
        tables: Vec::new(),
        is_unread: false,
    };
    let pages = [
        page(vec![line([0.0, 50.0], 0.0, &[("Nada", [0.0, 300.0])])]),
        page(vec![
            line(
                [1000.0, 2000.0],
                0.0,
                &[("El", [0.0, 100.0]), ("arren-", [200.0, 700.0])],
            ),
            line(
                [1000.0, 2200.0],
                0.0,
                &[("damiento,", [0.0, 800.0]), ("Ana-", [900.0, 999.0])],
            ),
            // Upwards, and a name does not go on with a capital letter.
            line([500.0, 3000.0], -90.0, &[("María", [0.0, 400.0])]),
        ]),
    ];
    let mut index = Index::new(&["title"]);
    let document = Document {
        id: "scan",
        fields: vec![("title", "Piso")],
        pages: pages.iter().map(Page::from).collect(),
        ..Default::default()
    };
    index.add(&document).unwrap();
    let index = Index::load(&index.save()).unwrap();

    let hit = index.search("arrendamient", 1, 0).hits.remove(0);
    assert_eq!(hit.source, Source::Page(1));
    let [page] = &hit.pages[..] else {
        panic!("{hit:?}");
    };
    assert_eq!(page.page, 1);
    assert_eq!(
        page.areas,
        [
            [1200.0, 1950.0, 1700.0, 2050.0],
            [1000.0, 2150.0, 1800.0, 2250.0]
        ]
    );
    let shown: Vec<_> = hit
        .highlights
        .iter()
        .map(|r| &hit.snippet[r.clone()])
        .collect();
    assert_eq!(shown, ["arren\u{ad}damiento"]);

    let hit = index.search("\"ana maria\"", 1, 0).hits.remove(0);
    assert_eq!(
        hit.pages[0].areas,
        [
            [1900.0, 2150.0, 1999.0, 2250.0],
            [450.0, 2600.0, 550.0, 3000.0]
        ]
    );
    let hit = index.search("piso", 1, 0).hits.remove(0);
    assert_eq!(
        (hit.source, hit.pages),
        (Source::Field("title".into()), vec![])
    );
}

#[test]
fn snippets_stay_short_and_whole_in_long_texts() {
    let before = "ñandú ".repeat(5000);
    let after = " ñandú".repeat(5000);
    let text = format!("{before}la CASA, y otra casa{after}");
    let mut index = Index::new(&["body"]);
    let areas = |at: usize| Some([at as f32, 0.0, at as f32 + 1.0, 1.0]);
    let words = text.split(' ').enumerate().map(|(at, text)| Word {
        text,
        area: areas(at),
        is_divided: false,
    });
    let page = Page {
        words: words.collect(),
    };
    let document = Document {
        id: "long",
        fields: vec![("body", &text)],
        pages: vec![page],
        ..Default::default()
    };
    index.add(&document).unwrap();
    let hit = index.search("casa", 1, 0).hits.remove(0);
    assert!(hit.snippet.len() <= 240 && hit.snippet.starts_with("ñandú ñ"));
    let shown: Vec<_> = hit
        .highlights
        .iter()
        .map(|r| &hit.snippet[r.clone()])
        .collect();
    assert_eq!(shown, ["CASA", "casa"]);
    let areas: Vec<_> = [5001, 5004].into_iter().filter_map(areas).collect();
    assert_eq!(hit.pages[0].areas, areas);
}

/// Lowest price to turn a word into another one, or into its start, from the whole
/// table of the distance. It knows which of the letters `rnmcld1` look alike.
fn price(query: &[char], word: &[char], is_prefix: bool) -> usize {
    let joined = |two: &[char], one| {
        [("rn", 'm'), ("nn", 'm'), ("cl", 'd')]
            .iter()
            .any(|&(a, b)| b == one && a.chars().eq(two.iter().copied()))
    };
    let mut table = vec![vec![usize::MAX; word.len() + 1]; query.len() + 1];
    for i in 0..=query.len() {
        for j in 0..=word.len() {
            let mut best = if i + j == 0 { 0 } else { usize::MAX };
            let mut step = |a: usize, b: usize, price| {
                if a <= i && b <= j {
                    best = best.min(table[i - a][j - b] + price);
                }
            };
            step(1, 0, 2);
            step(0, 1, 2);
            if i > 0 && j > 0 {
                let (a, b) = (query[i - 1], word[j - 1]);
                let price = match (a, b) {
                    _ if a == b => 0,
                    ('1', 'l') | ('l', '1') => 1,
                    _ => 2,
                };
                step(1, 1, price);
                if i > 1 && joined(&query[i - 2..i], b) {
                    step(2, 1, 1);
                }
                if j > 1 && joined(&word[j - 2..j], a) {
                    step(1, 2, 1);
                }
                if i > 1 && j > 1 && query[i - 2] == b && word[j - 2] == a {
                    step(2, 2, 2);
                }
            }
            table[i][j] = best;
        }
    }
    let last = &table[query.len()];
    match is_prefix {
        true => last.iter().copied().min().unwrap(),
        false => last[word.len()],
    }
}

#[test]
fn no_word_within_the_limits_is_missed() {
    let mut state = 1_u32;
    let mut random = |below: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % below
    };
    // Few letters, which can be confused with each other, so that much is similar.
    let mut word = |lengths: [u32; 2]| -> Vec<char> {
        let length = lengths[0] + random(lengths[1] - lengths[0] + 1);
        let letters = ['r', 'n', 'm', 'c', 'l', 'd', '1'];
        (0..length).map(|_| letters[random(7) as usize]).collect()
    };
    let words: Vec<_> = (0..1000).map(|_| word([1, 10])).collect();
    let mut index = Index::new(&[]);
    for (id, word) in words.iter().enumerate() {
        let text: String = word.iter().collect();
        let document = Document {
            id: &id.to_string(),
            fields: vec![],
            pages: vec![Page::from(&*text)],
            ..Default::default()
        };
        index.add(&document).unwrap();
    }
    let mut matches = 0;
    for _ in 0..100 {
        let query = word([2, 10]);
        let max = match query.len() {
            0..=3 => 0,
            4..=7 => 2,
            _ => 4,
        };
        let text: String = query.iter().collect();
        for (text, is_prefix) in [(text.clone(), true), (text + " -zzz", false)] {
            let prices = words.iter().map(|word| price(&query, word, is_prefix));
            let expected = prices.enumerate().filter(|&(_, price)| price <= max);
            let expected: Vec<_> = expected
                .map(|(id, price)| (id.to_string(), price))
                .collect();
            let hits = index.search(&text, usize::MAX, 0).hits.into_iter();
            let mut found: Vec<_> = hits.map(|hit| (hit.id, hit.errors)).collect();
            found.sort_by_key(|(id, _)| id.parse::<usize>().unwrap());
            assert_eq!(found, expected, "{text}");
            matches += found.len();
        }
    }
    assert!(matches > 200, "{matches}");
}

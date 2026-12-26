//! What callers can rely on.

#![allow(clippy::unwrap_used)]

use foliarch_embed::Embedder;

const WIDTH: usize = 6;

/// A file with a network of two layers, whose numbers look random, and eight tokens.
fn model() -> Vec<u8> {
    let mut out = b"foliarch-embed".to_vec();
    let mut state = 1_u32;
    let mut random = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 16
    };
    let number = |out: &mut Vec<u8>, number: u32| out.extend(number.to_le_bytes());
    let text = |out: &mut Vec<u8>, text: &str| {
        number(out, text.len() as u32);
        out.extend(text.as_bytes());
    };
    number(&mut out, 1);
    text(&mut out, "tiny");
    number(&mut out, 1);
    text(&mut out, "ａ");
    text(&mut out, "a");
    let tokens = ["<", ">", "?", "▁", "a", "b", "▁query:", "▁passage:"];
    number(&mut out, tokens.len() as u32);
    for (index, token) in tokens.iter().enumerate() {
        text(&mut out, token);
        out.extend((-(index as f32)).to_le_bytes());
    }
    // The first, last and unknown token, then width, layers, heads, inner and positions.
    for value in [0, 1, 2, WIDTH as u32, 2, 2, 10, 7] {
        number(&mut out, value);
    }
    let mut floats = |out: &mut Vec<u8>, count: usize| {
        out.extend((0..count).flat_map(|_| (random() as f32 / 65_536.0).to_le_bytes()));
    };
    let mut state = 7_u32;
    let mut matrix = |out: &mut Vec<u8>, outputs: usize, inputs: usize| {
        out.extend((0..outputs).flat_map(|_| 0.01_f32.to_le_bytes()));
        out.extend((0..outputs * inputs).map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as u8
        }));
    };
    matrix(&mut out, tokens.len(), WIDTH);
    floats(&mut out, 7 * WIDTH + 2 * WIDTH);
    for _ in 0..2 {
        matrix(&mut out, 3 * WIDTH, WIDTH);
        floats(&mut out, 3 * WIDTH);
        matrix(&mut out, WIDTH, WIDTH);
        floats(&mut out, WIDTH + 2 * WIDTH);
        matrix(&mut out, 10, WIDTH);
        floats(&mut out, 10);
        matrix(&mut out, WIDTH, 10);
        floats(&mut out, WIDTH + 2 * WIDTH);
    }
    out
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The largest difference between two numbers at the same place.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    let differences = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    differences.fold(0.0, f32::max)
}

#[test]
fn texts_become_directions() {
    let embedder = Embedder::load(&model(), 2).unwrap();
    assert_eq!((embedder.name(), embedder.dimensions()), ("tiny", WIDTH));
    let [plain, wide, turned, empty, long, longer] =
        &embedder.passages(&["a b", " ａ\nb ", "b a", "", "a b a b", "a b a b a"])[..]
    else {
        panic!("each text has a vector");
    };
    assert!((cosine(plain, plain) - 1.0).abs() < 1e-5);
    assert_eq!(plain, wide);
    assert!(difference(plain, turned) > 1e-3, "{plain:?} {turned:?}");
    assert!(difference(plain, empty) > 1e-3, "{plain:?} {empty:?}");
    // There are seven positions, and two tokens for each word.
    assert_eq!(long, longer);
    // A question is not read like a passage.
    let question = embedder.question("a b");
    assert_eq!(question, embedder.question("a  b"));
    assert!(
        difference(plain, &question) > 1e-3,
        "{plain:?} {question:?}"
    );
}

#[test]
fn a_model_made_for_oficrab_is_read() {
    let old = [b"oficrab-embed", &model()[b"foliarch-embed".len()..]].concat();
    let [old, new] = [old, model()].map(|bytes| Embedder::load(&bytes, 1).unwrap());
    assert_eq!(old.question("a b"), new.question("a b"));
}

#[test]
fn damaged_files_are_refused_or_harmless() {
    let bytes = model();
    for end in 0..bytes.len() {
        assert!(Embedder::load(&bytes[..end], 1).is_err(), "{end}");
    }
    assert!(Embedder::load(&[&bytes[..], &[0]].concat(), 1).is_err());
    let mut loaded = 0;
    // Name, letters, tokens and sizes come first.
    for at in 0..250 {
        for number in [0, 1, 7, 264, 1 << 20, 1 << 31, u32::MAX] {
            let mut bytes = bytes.clone();
            bytes[at..at + 4].copy_from_slice(&number.to_le_bytes());
            if let Ok(embedder) = Embedder::load(&bytes, 1) {
                loaded += 1;
                embedder.question("ab é a");
            }
        }
    }
    assert!(loaded > 100, "{loaded}");
}

/// Needs the file of `tools/meaning_model.py` that `FOLIARCH_MEANING_MODEL` names.
#[test]
#[ignore = "needs a model"]
fn questions_are_near_their_answers_in_other_words_and_languages() {
    let path = std::env::var_os("FOLIARCH_MEANING_MODEL").unwrap();
    let embedder = Embedder::open(path.as_ref(), 4).unwrap();
    let passages = embedder.passages(&[
        "El inquilino abonará la renta dentro de los cinco primeros días de cada mes.",
        "The patient was given antibiotics for ten days after the operation.",
        "La cosecha de café se retrasó por las lluvias de octubre.",
    ]);
    for (question, right) in [
        ("when does the tenant have to pay?", 0),
        ("¿qué medicinas tomó el enfermo?", 1),
        ("bad weather for farmers", 2),
    ] {
        let vector = embedder.question(question);
        let scores: Vec<_> = passages.iter().map(|p| cosine(p, &vector)).collect();
        let best = (0..3).max_by(|&a, &b| scores[a].total_cmp(&scores[b]));
        assert_eq!(best, Some(right), "{question}: {scores:?}");
    }
}

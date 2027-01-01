//! Chooses among the letters that a network saw with the help of the letters before them.

use foliarch_core::Error;

use crate::failure;

/// What a file starts with.
const MAGIC: &[u8] = b"FOLCTX\x01";
/// Longest run of letters that a file may count.
const MAX_ORDER: usize = 8;
/// Steps of the numbers in a file for a factor of e.
const STEPS: f32 = 16.0;
/// Readings of a line that are followed at the same time.
const WIDTH: usize = 12;
/// Letters that are less likely were not seen.
pub(crate) const SEEN: f32 = 1e-3;
/// How much the letters before count against what the network saw.
const WEIGHT: f32 = 0.25;
/// What each letter adds, as the letters before make every reading less likely.
const LETTER: f32 = 0.5;
/// Texts in a language cost less than this for a letter, and those in others more.
const FOREIGN: f32 = 3.5;
/// Fewer letters than this do not tell the language.
const ENOUGH: f32 = 20.0;
/// How many letters the rest of the page counts when the language of a line is chosen.
const PAGE: f32 = 30.0;

/// How often letters follow others in texts of some languages.
pub(crate) struct Context {
    /// The letters it knows, sorted.
    letters: Vec<char>,
    languages: Vec<Language>,
}

/// How often letters follow others in a language.
///
/// The runs of letters of each length are sorted, so those that continue a run lie together.
pub(crate) struct Language {
    /// Runs of one letter, of two, and so on.
    levels: Vec<Level>,
}

/// How well a text fits each language.
pub(crate) struct Fit {
    /// How unlikely its letters are in each.
    costs: Vec<f32>,
    letters: f32,
}

/// Runs of the same length.
#[derive(Default)]
struct Level {
    /// The last letter of each, as its place in the list from 1.
    last: Vec<u8>,
    /// How unlikely the last letter is after the others.
    cost: Vec<u8>,
    /// What a letter costs more that never follows the run.
    skip: Vec<u8>,
    /// Where the longer runs start that continue it, and where the last of them end. Empty for
    /// the longest.
    next: Vec<u32>,
}

/// The ends of a text that the file has: its last letter, its last two, and so on.
#[derive(Clone, Copy, Default)]
struct Past {
    runs: [u32; MAX_ORDER - 1],
    len: usize,
    is_capital: bool,
}

/// What a file knows of a letter.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Letter {
    /// Its place in the list from 1, or 0 if it is not there.
    place: u8,
    is_capital: bool,
}

impl Context {
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let mut data = Bytes(data);
        if data.take(MAGIC.len())? != MAGIC {
            return Err(failure("is no file of letters in context"));
        }
        let &[count, order] = data.take(2)? else {
            return Err(failure("ends too early"));
        };
        let order = usize::from(order);
        if !(2..=MAX_ORDER).contains(&order) {
            return Err(failure(format!("counts runs of {order} letters")));
        }
        let &[a, b, c, d] = data.take(4)? else {
            return Err(failure("ends too early"));
        };
        let letters = u32::from_le_bytes([a, b, c, d]) as usize;
        let letters = data.take(letters.saturating_mul(4))?.as_chunks().0.iter();
        let letters = letters.map(|c| char::from_u32(u32::from_le_bytes(*c)));
        let letters: Vec<_> = letters
            .collect::<Option<_>>()
            .ok_or_else(|| failure("has a letter that does not exist"))?;
        if !letters.is_sorted() || letters.len() > usize::from(u8::MAX) {
            return Err(failure("has its letters in disorder"));
        }
        let languages = (0..count).map(|_| Language::read(&mut data, order, letters.len()));
        Ok(Self {
            languages: languages.collect::<Result<_, _>>()?,
            letters,
        })
    }

    /// How well words fit each language. Only plain ones count.
    pub(crate) fn fit<'a>(&self, words: impl Iterator<Item = &'a str> + Clone) -> Fit {
        let words = words.filter(|word| {
            let mut letters = word.chars();
            letters.next().is_some_and(char::is_alphabetic) && letters.all(char::is_lowercase)
        });
        let letters: usize = words.clone().map(|word| word.chars().count() + 1).sum();
        let costs = self.languages.iter();
        let costs = costs.map(|language| self.follow(language, words.clone()).1);
        Fit {
            costs: costs.collect(),
            letters: letters as f32,
        }
    }

    /// The languages that a line may have, by what is sure in the line and on its page. All of
    /// them if that is too little, and none if it seems to be one that the file does not have.
    pub(crate) fn languages(&self, line: &Fit, page: &Fit) -> &[Language] {
        let share = PAGE.min(page.letters) / page.letters.max(1.0);
        let letters = line.letters + share * page.letters;
        if letters < ENOUGH {
            return &self.languages;
        }
        let costs = line.costs.iter().zip(&page.costs);
        let costs = costs.map(|(line, page)| line + share * page);
        let best = costs.enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
        match best.filter(|(_, cost)| *cost < FOREIGN * letters) {
            Some((index, _)) => &self.languages[index..=index],
            None => &[],
        }
    }

    /// The likeliest row of classes, of which 0 stands for nothing, by what the network saw at
    /// each step and by the words before, in the language that explains them best. `letters`
    /// says what the file knows of each class.
    pub(crate) fn choose(
        &self,
        languages: &[Language],
        before: &[&str],
        letters: &[Letter],
        rows: &[f32],
    ) -> Option<Vec<usize>> {
        let readings = languages.iter().map(|language| {
            let (past, _) = self.follow(language, before.iter().copied());
            language.choose(letters, rows, past)
        });
        let best = readings.max_by(|a, b| a.1.total_cmp(&b.1));
        best.map(|(classes, _)| classes)
    }

    /// The past after words and a space, and how unlikely their letters are in a language.
    fn follow<'a>(&self, language: &Language, words: impl Iterator<Item = &'a str>) -> (Past, f32) {
        let space = self.find(" ");
        let mut past = language.follow(&Past::default(), space).0;
        let mut sum = 0.0;
        for word in words {
            let mut buffer = [0; 4];
            let letters = word
                .chars()
                .map(|letter| self.find(letter.encode_utf8(&mut buffer)));
            for letter in letters.chain([space]) {
                let (after, cost) = language.follow(&past, letter);
                past = after;
                sum += cost;
            }
        }
        (past, sum)
    }

    /// What the file knows of a letter. Typographic marks count as the plain ones, and all
    /// digits as one, because only the picture tells them apart.
    pub(crate) fn find(&self, text: &str) -> Letter {
        let mut letters = text.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return Letter::default();
        };
        let plain = match letter {
            '’' | '‘' => '\'',
            '“' | '”' => '"',
            '–' | '—' => '-',
            '0'..='9' => '0',
            _ if letter.is_whitespace() => ' ',
            _ => letter,
        };
        Letter {
            place: self
                .letters
                .binary_search(&plain)
                .map_or(0, |index| index as u8 + 1),
            is_capital: letter.is_uppercase(),
        }
    }
}

impl Language {
    fn read(data: &mut Bytes, order: usize, letters: usize) -> Result<Self, Error> {
        let mut levels: Vec<Level> = Vec::with_capacity(order);
        for length in 1..=order {
            let count = match levels.last() {
                Some(shorter) => shorter.next.last().map_or(0, |end| *end as usize),
                None => letters,
            };
            let mut level = Level {
                last: data.take(count)?.to_vec(),
                cost: data.take(count)?.to_vec(),
                ..Level::default()
            };
            if length < order {
                level.skip = data.take(count)?.to_vec();
                let mut end = 0u32;
                level.next.push(end);
                for kinds in data.take(count)? {
                    end = end
                        .checked_add(u32::from(*kinds))
                        .ok_or_else(|| failure("has too many runs of letters"))?;
                    level.next.push(end);
                }
            }
            levels.push(level);
        }
        if !levels[0].last.iter().copied().eq(1..=letters as u8) {
            return Err(failure("has its letters in disorder"));
        }
        Ok(Self { levels })
    }

    /// The past after one more letter, and how unlikely the letter was, as a logarithm.
    fn follow(&self, past: &Past, letter: Letter) -> (Past, f32) {
        let Letter { place, is_capital } = letter;
        if place == 0 {
            return (Past::default(), f32::from(u8::MAX) / STEPS);
        }
        let first = u32::from(place) - 1;
        let mut after = Past::default();
        after.runs[0] = first;
        after.len = 1;
        after.is_capital = is_capital;
        let mut cost = u32::from(self.levels[0].cost[first as usize]);
        for length in 1..=past.len {
            let run = past.runs[length - 1] as usize;
            let level = &self.levels[length - 1];
            let (from, to) = (level.next[run] as usize, level.next[run + 1] as usize);
            let longer = &self.levels[length];
            match longer.last[from..to].binary_search(&place) {
                Ok(index) => {
                    cost = u32::from(longer.cost[from + index]);
                    // A run that is there has all its ends there too.
                    if length + 1 < self.levels.len() && after.len == length {
                        after.runs[length] = (from + index) as u32;
                        after.len = length + 1;
                    }
                }
                Err(_) => cost += u32::from(level.skip[run]),
            }
        }
        (after, cost as f32 / STEPS)
    }

    /// The likeliest row of classes, of which 0 stands for nothing, by what the network saw
    /// at each step and by the letters before, and its score.
    fn choose(&self, letters: &[Letter], rows: &[f32], past: Past) -> (Vec<usize>, f32) {
        let mut paths = vec![Path {
            node: 0,
            class: 0,
            is_new: false,
            past,
            extra: 0.0,
            nothing: 0.0,
            letter: f32::NEG_INFINITY,
            score: 0.0,
        }];
        // Every path is a node, which has its last class and the node before. The first is empty.
        let mut nodes = vec![(0, 0)];
        let mut seen: Vec<(usize, f32)> = Vec::new();
        for row in rows.chunks_exact(letters.len()) {
            seen.clear();
            let likely = row.iter().enumerate().filter(|(_, chance)| **chance > SEEN);
            seen.extend(likely.map(|(class, chance)| (class, chance.ln())));
            let chance = |class: usize| {
                let found = seen.iter().find(|(other, _)| *other == class);
                found.map_or(f32::NEG_INFINITY, |(_, chance)| *chance)
            };
            // Paths that stay as they are come first, each in its place.
            let same = paths.iter().map(|path| Path {
                nothing: path.sum() + chance(0),
                letter: path.letter + chance(path.class),
                ..*path
            });
            let mut next: Vec<Path> = same.collect();
            for path in &paths {
                for &(class, chance) in seen.iter().filter(|(class, _)| *class > 0) {
                    // The same letter twice needs nothing in between.
                    let before = match class == path.class {
                        true => path.nothing,
                        false => path.sum(),
                    };
                    if before == f32::NEG_INFINITY {
                        continue;
                    }
                    let node = (path.node, class);
                    if let Some(index) = paths.iter().position(|path| nodes[path.node] == node) {
                        next[index].letter = add(next[index].letter, before + chance);
                        continue;
                    }
                    let (past, cost) = self.follow(&path.past, letters[class]);
                    let gain = match letters[class] {
                        Letter { place: 0, .. } => 0.0,
                        // Words in capitals are too rare in texts to hold it against them.
                        Letter { is_capital, .. } if is_capital && path.past.is_capital => {
                            (LETTER - WEIGHT * cost).max(0.0)
                        }
                        _ => LETTER - WEIGHT * cost,
                    };
                    next.push(Path {
                        node: path.node,
                        class,
                        is_new: true,
                        past,
                        extra: path.extra + gain,
                        nothing: f32::NEG_INFINITY,
                        letter: before + chance,
                        score: 0.0,
                    });
                }
            }
            for path in &mut next {
                path.score = path.sum() + path.extra;
            }
            if next.len() > WIDTH {
                next.select_nth_unstable_by(WIDTH, |a, b| b.score.total_cmp(&a.score));
                next.truncate(WIDTH);
            }
            for path in next.iter_mut().filter(|path| path.is_new) {
                nodes.push((path.node, path.class));
                path.node = nodes.len() - 1;
                path.is_new = false;
            }
            paths = next;
        }
        let best = paths.iter().max_by(|a, b| a.score.total_cmp(&b.score));
        let (mut node, score) = best.map_or((0, 0.0), |path| (path.node, path.score));
        let mut classes = Vec::new();
        while node > 0 {
            classes.push(nodes[node].1);
            node = nodes[node].0;
        }
        classes.reverse();
        (classes, score)
    }
}

/// One reading of the start of a line.
#[derive(Clone, Copy)]
struct Path {
    /// Its node, or the one before if it is new.
    node: usize,
    /// The last class.
    class: usize,
    is_new: bool,
    past: Past,
    /// What its letters are worth by those before them.
    extra: f32,
    /// How likely it is by the network if it ends in nothing, and if it ends in its last
    /// letter, as logarithms.
    nothing: f32,
    letter: f32,
    score: f32,
}

impl Path {
    fn sum(&self) -> f32 {
        add(self.nothing, self.letter)
    }
}

/// The logarithm of the sum of two numbers that are logarithms.
fn add(a: f32, b: f32) -> f32 {
    let (small, large) = if a < b { (a, b) } else { (b, a) };
    if small == f32::NEG_INFINITY {
        return large;
    }
    large + (small - large).exp().ln_1p()
}

/// The rest of a file.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (part, rest) = self
            .0
            .split_at_checked(count)
            .ok_or_else(|| failure("ends too early"))?;
        self.0 = rest;
        Ok(part)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A file with runs of up to three letters, as `tools/ocr_context.py` writes it.
    fn file(texts: &[&str]) -> Vec<u8> {
        let mut letters: Vec<char> = texts.concat().chars().collect();
        letters.sort();
        letters.dedup();
        let mut out = MAGIC.to_vec();
        out.extend([texts.len() as u8, 3]);
        out.extend((letters.len() as u32).to_le_bytes());
        out.extend(letters.iter().flat_map(|c| u32::from(*c).to_le_bytes()));
        let short = |chance: f32| (-chance.ln() * STEPS).round() as u8;
        for text in texts {
            let places = text
                .chars()
                .map(|c| letters.binary_search(&c).unwrap() as u8 + 1);
            let places: Vec<u8> = places.collect();
            let runs = |length: usize| {
                let mut runs: BTreeMap<&[u8], f32> = BTreeMap::new();
                for run in places.windows(length) {
                    *runs.entry(run).or_default() += 1.0;
                }
                runs
            };
            let all: Vec<u8> = (1..=letters.len() as u8).collect();
            let mut level = runs(1);
            all.chunks(1).for_each(|letter| {
                level.entry(letter).or_default();
            });
            let sum = (places.len() + letters.len()) as f32;
            let mut chances: BTreeMap<&[u8], f32> = level
                .iter()
                .map(|(run, n)| (*run, (n + 1.0) / sum))
                .collect();
            for length in 1..=3 {
                out.extend(level.keys().map(|run| run[length - 1]));
                out.extend(chances.values().copied().map(short));
                if length == 3 {
                    break;
                }
                let longer = runs(length + 1);
                // How often each run goes on, and with how many letters.
                let total = |run: &[u8]| {
                    let next = longer.iter().filter(|(longer, _)| longer.starts_with(run));
                    next.fold((0.0, 0.0), |(sum, kinds), (_, n)| (sum + n, kinds + 1.0))
                };
                let totals: Vec<_> = level.keys().map(|run| total(run)).collect();
                out.extend(totals.iter().map(|(sum, kinds)| match *kinds {
                    0.0 => 0,
                    _ => short(kinds / (sum + kinds)),
                }));
                out.extend(totals.iter().map(|(_, kinds)| *kinds as u8));
                chances = longer
                    .iter()
                    .map(|(run, n)| {
                        let (sum, kinds) = total(&run[..length]);
                        (*run, (n + kinds * chances[&run[1..]]) / (sum + kinds))
                    })
                    .collect();
                level = longer;
            }
        }
        out
    }

    const SPANISH: &str = " la casa es de la hermana y el camino de la casa pasa por la plaza ";
    const ENGLISH: &str = " the house of the sister and the way to the house that is over there ";

    /// What is read where the network sees one of some letters at each step, each with its
    /// chance.
    fn read(context: &Context, before: &[&str], steps: &[&[(char, f32)]]) -> String {
        let mut letters: Vec<char> = steps.iter().copied().flatten().map(|seen| seen.0).collect();
        letters.sort();
        letters.dedup();
        let mut known = vec![Letter::default()];
        known.extend(letters.iter().map(|c| context.find(&c.to_string())));
        let mut rows = Vec::new();
        for seen in steps {
            let mut row = vec![0.0; known.len()];
            for (letter, chance) in *seen {
                row[letters.binary_search(letter).unwrap() + 1] = *chance;
            }
            rows.extend(row);
            // Nothing divides the letters.
            rows.push(1.0);
            rows.extend(vec![0.0; known.len() - 1]);
        }
        let classes = context.choose(&context.languages, before, &known, &rows);
        let classes = classes.unwrap_or_default();
        classes.iter().map(|class| letters[class - 1]).collect()
    }

    #[test]
    fn letters_before_decide_what_the_network_hardly_tells_apart() {
        let context = Context::read(&file(&[SPANISH, ENGLISH])).unwrap();
        let steps: [&[_]; 4] = [
            &[('c', 0.9)],
            &[('o', 0.5), ('a', 0.45)],
            &[('s', 0.9)],
            &[('o', 0.5), ('a', 0.45)],
        ];
        assert_eq!(read(&context, &["la"], &steps), "casa");
        // Where the network is sure, it is right.
        let steps: [&[_]; 2] = [&[('c', 0.9)], &[('o', 0.97), ('a', 0.02)]];
        assert_eq!(read(&context, &["la"], &steps), "co");
    }

    #[test]
    fn only_the_picture_tells_digits_apart() {
        let context = Context::read(&file(&[" el 0 de 0000 y el 0 de 0000 "])).unwrap();
        let steps: [&[_]; 2] = [&[('7', 0.5), ('1', 0.45)], &[('1', 0.5), ('0', 0.45)]];
        assert_eq!(read(&context, &["de"], &steps), "71");
    }

    #[test]
    fn a_line_has_the_language_of_its_words_and_page_or_none() {
        let context = Context::read(&file(&[SPANISH, ENGLISH])).unwrap();
        let fit = |text: &'static str| context.fit(text.split(' '));
        let choose = |line, page| {
            let found = context.languages(&fit(line), &fit(page));
            let places = found.iter().map(|language| {
                let all = context.languages.iter();
                all.take_while(|other| !std::ptr::eq(*other, language))
                    .count()
            });
            places.collect::<Vec<_>>()
        };
        let (spanish, english) = ("la casa de la hermana pasa", "the house of the sister");
        assert_eq!(choose("", spanish), [0]);
        assert_eq!(choose("", english), [1]);
        assert_eq!(
            choose("the way to the house that is over there", spanish),
            [1]
        );
        assert_eq!(choose("", "łódź źdźbło wszczął brzęczący gżegżółka"), []);
        // Too little to tell.
        assert_eq!(choose("", "la casa"), [0, 1]);
    }

    #[test]
    fn damaged_files_are_refused() {
        let whole = file(&[SPANISH, ENGLISH]);
        for end in 0..whole.len() {
            assert!(Context::read(&whole[..end]).is_err(), "{end} bytes");
        }
        // Other numbers may be read, but must not lead outside of the lists.
        for index in 0..whole.len() {
            for value in [0, 1, 255] {
                let mut damaged = whole.clone();
                damaged[index] = value;
                if let Ok(context) = Context::read(&damaged) {
                    read(&context, &["la", "casa"], &[&[('c', 0.9)], &[('a', 0.9)]]);
                }
            }
        }
    }
}

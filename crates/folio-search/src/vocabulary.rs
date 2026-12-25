//! All different words, and the search for those that are like another.

use std::collections::HashMap;
use std::ops::Range;

use crate::text::fold;

/// What an error costs that every typist makes: a letter too much, too few or
/// wrong, or two exchanged.
pub const EDIT: usize = 2;
/// The highest price of all errors in a word.
pub const MAX_ERRORS: usize = 2 * EDIT;

/// Characters that look alike, in lower case. Taking one for the other costs half
/// as much as another error, because it is what reading a picture does.
const ALIKE: [(char, char); 18] = [
    ('0', 'o'),
    ('1', 'l'),
    ('1', 'i'),
    ('l', 'i'),
    ('5', 's'),
    ('8', 'b'),
    ('2', 'z'),
    ('6', 'g'),
    ('6', 'b'),
    ('9', 'g'),
    ('9', 'q'),
    ('g', 'q'),
    ('7', 't'),
    ('c', 'e'),
    ('u', 'v'),
    ('h', 'b'),
    ('i', 'j'),
    ('f', 't'),
];

/// Two letters that look like one.
const JOINED: [(char, char, char); 8] = [
    ('r', 'n', 'm'),
    ('n', 'n', 'm'),
    ('c', 'l', 'd'),
    ('v', 'v', 'w'),
    ('i', 'i', 'u'),
    ('l', 'i', 'h'),
    ('r', 'i', 'n'),
    ('i', 'n', 'm'),
];

/// The words of all documents, numbered in the order in which they came.
#[derive(Default)]
pub struct Vocabulary {
    /// By their letters in lower case with accents.
    numbers: HashMap<Box<str>, u32>,
    /// The same words without accents. Each tree has more than twice as many as the
    /// next, so there are few, and a word moves only a few times.
    trees: Vec<Tree>,
    /// New words that are not in a tree yet.
    new: Vec<(Vec<char>, u32)>,
}

/// Words by their letters. The nodes that follow a node are side by side, and
/// come after those that follow the node before it.
struct Tree {
    /// The first one stands for no letters, and the last one only for the end.
    nodes: Vec<Node>,
    /// Numbers of the words in alphabetical order.
    numbers: Vec<u32>,
}

/// A letter that follows those of the nodes above.
#[derive(Clone, Copy)]
struct Node {
    letter: char,
    /// The first node that follows. The last one is before the first of the next
    /// node.
    next: u32,
    /// The words that start with the letters until here. The first ones have no
    /// more letters.
    words: [u32; 2],
}

/// A word that is like the one that was looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// Its number.
    pub number: u32,
    /// Price of the errors.
    pub errors: u8,
    /// Whether it goes on after the letters that were looked for.
    pub is_longer: bool,
}

impl Vocabulary {
    /// How many words there are.
    pub fn len(&self) -> usize {
        self.numbers.len()
    }

    /// Number of a word in lower case.
    pub fn number(&self, word: &str) -> Option<u32> {
        self.numbers.get(word).copied()
    }

    /// Number of a word, and whether the vocabulary did not have it before. New ones
    /// are only found after [`Self::settle`].
    pub fn number_or_new(&mut self, word: &str) -> (u32, bool) {
        if let Some(number) = self.number(word) {
            return (number, false);
        }
        let number = self.numbers.len() as u32;
        self.numbers.insert(word.into(), number);
        self.new.push((fold(word), number));
        (number, true)
    }

    /// Makes new words findable by their letters without accents.
    pub fn settle(&mut self) {
        let new = std::mem::take(&mut self.new);
        if new.is_empty() {
            return;
        }
        let mut count = new.len();
        let mut kept = self.trees.len();
        while kept > 0 && self.trees[kept - 1].numbers.len() <= 2 * count {
            kept -= 1;
            count += self.trees[kept].numbers.len();
        }
        let old: Vec<_> = self.trees.drain(kept..).map(|tree| tree.words()).collect();
        let mut words: Vec<_> = new.iter().map(|word| (&*word.0, word.1)).collect();
        for (letters, ends) in &old {
            let mut start = 0;
            words.extend(ends.iter().map(|&(end, number)| {
                let word = &letters[start..end];
                start = end;
                (word, number)
            }));
        }
        // Sorting is quick for lists that are already sorted one by one.
        words.sort();
        self.trees.push(Tree::new(&words));
    }

    /// Finds all words that are like some letters, each once.
    pub fn find(&self, pattern: &Pattern, found: &mut Vec<Match>) {
        for tree in &self.trees {
            match pattern.max_errors {
                0 => tree.find_exact(pattern, found),
                EDIT => tree.find_similar::<{ EDIT + 1 }>(pattern, found),
                _ => tree.find_similar::<{ MAX_ERRORS + 1 }>(pattern, found),
            }
        }
    }
}

impl Tree {
    /// Takes words in alphabetical order.
    fn new(words: &[(&[char], u32)]) -> Self {
        let all = [0, words.len() as u32];
        let mut nodes = vec![Node {
            letter: ' ',
            next: 0,
            words: all,
        }];
        let mut at = 0;
        // Nodes from here on have one more letter.
        let mut level = 1;
        let mut depth = 0;
        while at < nodes.len() {
            if at == level {
                level = nodes.len();
                depth += 1;
            }
            nodes[at].next = nodes.len() as u32;
            let [first, end] = nodes[at].words;
            let mut rest = first;
            for same in words[first as usize..end as usize]
                .chunk_by(|a, b| a.0.get(depth) == b.0.get(depth))
            {
                let start = rest;
                rest += same.len() as u32;
                if let Some(&letter) = same[0].0.get(depth) {
                    nodes.push(Node {
                        letter,
                        next: 0,
                        words: [start, rest],
                    });
                }
            }
            at += 1;
        }
        nodes.push(Node {
            letter: ' ',
            next: nodes.len() as u32,
            words: [0, 0],
        });
        Self {
            nodes,
            numbers: words.iter().map(|word| word.1).collect(),
        }
    }

    /// The letters of all words in alphabetical order, and where each ends, with
    /// its number.
    fn words(&self) -> (Vec<char>, Vec<(usize, u32)>) {
        let nodes = &self.nodes[1..self.nodes.len() - 1];
        let mut ends: Vec<_> = self.numbers.iter().map(|&number| (0, number)).collect();
        for node in nodes {
            for end in &mut ends[node.words[0] as usize..node.words[1] as usize] {
                end.0 += 1;
            }
        }
        let mut length = 0;
        // Where the next letter of each word goes.
        let mut places = Vec::with_capacity(ends.len());
        for end in &mut ends {
            places.push(length);
            length += end.0;
            end.0 = length;
        }
        let mut letters = vec![' '; length];
        for node in nodes {
            for place in &mut places[node.words[0] as usize..node.words[1] as usize] {
                letters[*place] = node.letter;
                *place += 1;
            }
        }
        (letters, ends)
    }

    /// Nodes that follow a node.
    fn after(&self, node: usize) -> Range<usize> {
        self.nodes[node].next as usize..self.nodes[node + 1].next as usize
    }

    /// Words that end at a node.
    fn ending(&self, node: usize) -> Range<usize> {
        let [first, end] = self.nodes[node].words;
        let after = &self.nodes[self.after(node)];
        first as usize..after.first().map_or(end, |after| after.words[0]) as usize
    }

    fn add(&self, words: Range<usize>, errors: u8, is_longer: bool, found: &mut Vec<Match>) {
        found.extend(self.numbers[words].iter().map(|&number| Match {
            number,
            errors,
            is_longer,
        }));
    }

    fn find_exact(&self, pattern: &Pattern, found: &mut Vec<Match>) {
        let mut node = 0;
        for &letter in &pattern.letters {
            let after = self.after(node);
            let nodes = &self.nodes[after.clone()];
            match nodes.binary_search_by_key(&letter, |node| node.letter) {
                Ok(index) => node = after.start + index,
                Err(_) => return,
            }
        }
        let ending = self.ending(node);
        self.add(ending.clone(), 0, false, found);
        if pattern.is_prefix {
            self.add(
                ending.end..self.nodes[node].words[1] as usize,
                0,
                true,
                found,
            );
        }
    }

    fn find_similar<const N: usize>(&self, pattern: &Pattern, found: &mut Vec<Match>) {
        let state = pattern.start::<N>();
        let start = pattern.start_errors(&state);
        self.follow(pattern, 0, &state, None, start, found);
    }

    /// Goes on from a node to all where words can still match. `start` is the lowest
    /// price for which words from here on start with what was looked for.
    fn follow<const N: usize>(
        &self,
        pattern: &Pattern,
        node: usize,
        state: &State<N>,
        before: Option<Before<N>>,
        start: u8,
        found: &mut Vec<Match>,
    ) {
        let right = pattern.only_right(state, before);
        for next in self.after(node) {
            let Node { letter, words, .. } = self.nodes[next];
            let places = pattern.at(letter);
            // Most nodes end here, without the work of a step.
            let after = match right.is_some_and(|right| right.is_missed(places)) {
                true => None,
                false => pattern.step(state, before, letter, places),
            };
            let Some(after) = after else {
                if start != u8::MAX {
                    self.add(words[0] as usize..words[1] as usize, start, true, found);
                }
                continue;
            };
            let start = start.min(pattern.start_errors(&after));
            let whole = pattern.errors(&after);
            let errors = whole.min(start);
            if errors != u8::MAX {
                let ending = self.ending(next);
                self.add(ending.clone(), errors, start < whole, found);
                if start == 0 {
                    // Nothing that follows is better.
                    self.add(ending.end..words[1] as usize, 0, true, found);
                    continue;
                }
            }
            let before = Before {
                state,
                letter,
                places,
            };
            self.follow(pattern, next, &after, Some(before), start, found);
        }
    }
}

/// Letters to look for.
pub struct Pattern {
    letters: Vec<char>,
    is_prefix: bool,
    max_errors: usize,
    /// For letters in ASCII, what they can stand for.
    ascii: Box<[Places; 128]>,
    /// For the others.
    others: Vec<(char, Places)>,
}

/// Positions in the letters that were looked for, as bits.
#[derive(Clone, Copy, Default)]
struct Places {
    /// Where the letter is.
    same: u64,
    /// Where one is that looks like it.
    alike: u64,
    /// Where two are that look like it together.
    two: u64,
    /// Where one is that looks like this letter and another after it.
    first: u64,
}

/// Places of the letters that can follow in a word without an error of the full
/// price.
#[derive(Clone, Copy)]
struct Right {
    /// Of those that are right.
    same: u64,
    /// Of those that look alike, alone or with another one.
    alike: u64,
}

impl Right {
    fn is_missed(self, letter: Places) -> bool {
        let alike = letter.alike | letter.two | letter.first;
        self.same & letter.same == 0 && self.alike & alike == 0
    }
}

/// Which parts of the letters that were looked for can have been passed, as bits
/// from none to all, for each price of errors up to the highest.
///
/// This is the table of the Damerau-Levenshtein distance of which only the cells
/// with a low price are kept, one bit for each.
type State<const N: usize> = [u64; N];

/// The last letter of a word, and the state before it.
#[derive(Clone, Copy)]
struct Before<'a, const N: usize> {
    state: &'a State<N>,
    letter: char,
    places: Places,
}

impl Pattern {
    /// Letters of a word, which other words can start with if it is not finished.
    /// Errors are only allowed on request.
    pub fn new(letters: Vec<char>, is_prefix: bool, with_errors: bool) -> Self {
        let max_errors = match letters.len() {
            _ if !with_errors => 0,
            0..=3 => 0,
            4..=7 => EDIT,
            _ => 2 * EDIT,
        };
        let mut pattern = Self {
            letters: Vec::new(),
            is_prefix,
            max_errors,
            ascii: Box::new([Places::default(); 128]),
            others: Vec::new(),
        };
        for (at, &letter) in letters.iter().enumerate() {
            pattern.places(letter).same |= 1 << at;
            for (a, b) in ALIKE {
                if a == letter {
                    pattern.places(b).alike |= 1 << at;
                } else if b == letter {
                    pattern.places(a).alike |= 1 << at;
                }
            }
            for (a, b, one) in JOINED {
                if one == letter {
                    pattern.places(a).first |= 1 << at;
                }
                if a == letter && letters.get(at + 1) == Some(&b) {
                    pattern.places(one).two |= 1 << at;
                }
            }
        }
        pattern.letters = letters;
        pattern
    }

    fn places(&mut self, letter: char) -> &mut Places {
        if letter.is_ascii() {
            return &mut self.ascii[letter as usize];
        }
        let known = self.others.iter().position(|other| other.0 == letter);
        let index = known.unwrap_or_else(|| {
            self.others.push((letter, Places::default()));
            self.others.len() - 1
        });
        &mut self.others[index].1
    }

    fn at(&self, letter: char) -> Places {
        match self.ascii.get(letter as usize) {
            Some(places) => *places,
            None => {
                let other = self.others.iter().find(|other| other.0 == letter);
                other.map(|other| other.1).unwrap_or_default()
            }
        }
    }

    /// The state before the first letter.
    fn start<const N: usize>(&self) -> State<N> {
        std::array::from_fn(|errors| (2 << (errors / EDIT)) - 1)
    }

    /// Which letters can follow if there were too many errors for another one, or
    /// nothing if any letter can.
    fn only_right<const N: usize>(
        &self,
        state: &State<N>,
        before: Option<Before<N>>,
    ) -> Option<Right> {
        let last = N - 1;
        let mut right = Right {
            same: state[last],
            alike: state[last - 1],
        };
        if let Some(before) = before {
            if before.state[last - 1] & before.places.first != 0 {
                return None;
            }
            right.same |= before.state[last - EDIT] & before.places.same >> 1;
        }
        (state[last - EDIT] == 0).then_some(right)
    }

    /// The state after one more letter of a word, or nothing if no word that goes
    /// on from here can match.
    #[inline]
    fn step<const N: usize>(
        &self,
        state: &State<N>,
        before: Option<Before<N>>,
        letter: char,
        places: Places,
    ) -> Option<State<N>> {
        // Two letters of the word that are exchanged or look like one.
        let mut exchanged = [0; N];
        let mut joined = [0; N];
        if let Some(before) = before {
            let places = places.same & before.places.same >> 1;
            if places != 0 {
                exchanged = before.state.map(|passed| (passed & places) << 2);
            }
            if before.places.first != 0 {
                let places = self.joined(before.letter, letter);
                joined = before.state.map(|passed| (passed & places) << 1);
            }
        }
        let mut next = [0; N];
        for errors in 0..N {
            let mut passed = (state[errors] & places.same) << 1;
            if errors >= 1 {
                let cheaper = state[errors - 1];
                passed |= (cheaper & places.alike) << 1
                    | (cheaper & places.two) << 2
                    | joined[errors - 1];
            }
            if errors >= EDIT {
                let cheaper = state[errors - EDIT];
                passed |=
                    cheaper | cheaper << 1 | exchanged[errors - EDIT] | next[errors - EDIT] << 1;
            }
            next[errors] = passed & ((2 << self.letters.len()) - 1);
        }
        // The next letter can still form a pair with this one.
        let is_lost = next[N - 1] == 0 && state[N - 2] & places.first == 0;
        (!is_lost).then_some(next)
    }

    /// Where a letter is that looks like these two.
    fn joined(&self, first: char, second: char) -> u64 {
        let joined = JOINED.iter().filter(|j| (j.0, j.1) == (first, second));
        joined.fold(0, |all, j| all | self.at(j.2).same)
    }

    /// Lowest price for which everything was found, or `u8::MAX`.
    fn errors<const N: usize>(&self, state: &State<N>) -> u8 {
        let end = 1 << self.letters.len();
        let errors = state.iter().position(|passed| passed & end != 0);
        errors.map_or(u8::MAX, |errors| errors as u8)
    }

    /// The same if the word may go on.
    fn start_errors<const N: usize>(&self, state: &State<N>) -> u8 {
        match self.is_prefix {
            true => self.errors(state),
            false => u8::MAX,
        }
    }
}

//! Which documents a search looks at.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::index::Index;

/// Conditions that a document has to meet to be found. Without any, all do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter<'a> {
    /// Names of labels, each with some values. A document needs one of the values of
    /// every name.
    pub labels: Vec<(&'a str, Vec<&'a str>)>,
    /// Times from the first one up to the second one, without it. Documents without
    /// a time are left out.
    pub times: Option<Range<i64>>,
}

/// All labels that documents have. Each different one has a number.
#[derive(Default)]
pub(crate) struct Labels {
    /// By name and value.
    numbers: HashMap<Arc<str>, HashMap<Arc<str>, u32>>,
    /// Name and value of each.
    pub all: Vec<[Arc<str>; 2]>,
}

impl Labels {
    fn number(&self, name: &str, value: &str) -> Option<u32> {
        self.numbers.get(name)?.get(value).copied()
    }

    pub fn number_or_new(&mut self, name: &str, value: &str) -> u32 {
        if let Some(number) = self.number(name, value) {
            return number;
        }
        let number = self.all.len() as u32;
        let label = [name, value].map(Arc::<str>::from);
        let [name, value] = label.clone();
        self.numbers.entry(name).or_default().insert(value, number);
        self.all.push(label);
        number
    }
}

impl Index {
    /// Tells which documents meet the conditions.
    pub(crate) fn meets(&self, filter: &Filter) -> impl Fn(usize) -> bool {
        let groups = filter.labels.iter().map(|(name, values)| {
            let mut is_wanted = vec![false; self.labels.all.len()];
            for value in values {
                if let Some(number) = self.labels.number(name, value) {
                    is_wanted[number as usize] = true;
                }
            }
            is_wanted
        });
        let groups: Vec<_> = groups.collect();
        let times = filter.times.clone();
        move |document| {
            let is_in_time = times.as_ref().is_none_or(|times| {
                let time = self.documents[document].time;
                time.is_some_and(|time| times.contains(&time))
            });
            let own = self.labels_of(document as u32);
            let has = |group: &Vec<bool>| own.iter().any(|&label| group[label as usize]);
            is_in_time && groups.iter().all(has)
        }
    }
}

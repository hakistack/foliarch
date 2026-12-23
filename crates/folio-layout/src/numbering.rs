//! Counts list items and writes their labels.

use std::collections::{HashMap, HashSet};

use folio_core::word::{List, ListLevel, NumberFormat, NumberingRef};

/// Current number of each level, by list definition.
#[derive(Clone, Default)]
pub(crate) struct Counters {
    values: HashMap<u32, [Option<u32>; 9]>,
    /// List instances whose restarts have been applied.
    started: HashSet<u32>,
}

impl Counters {
    /// Counts one item and returns its level definition and label.
    pub fn next<'l>(
        &mut self,
        lists: &'l HashMap<u32, List>,
        item: NumberingRef,
    ) -> Option<(&'l ListLevel, String)> {
        let list = lists.get(&item.num_id)?;
        let index = usize::from(item.level);
        let level = list.levels.get(index)?;
        let values = self.values.entry(list.abstract_id).or_default();
        if self.started.insert(item.num_id) {
            for level in &list.restarts {
                values[usize::from(*level).min(8)] = None;
            }
        }
        // Levels above count as used, so the next item there gets number two.
        for (value, level) in values[..index].iter_mut().zip(&list.levels) {
            value.get_or_insert(level.start);
        }
        let next = values[index].map_or(level.start, |value| value.saturating_add(1));
        values[index] = Some(next);
        for (deeper, value) in values.iter_mut().enumerate().skip(index + 1) {
            let rule = list.levels.get(deeper).and_then(|level| level.restart);
            if rule.is_none_or(|restart| index < usize::from(restart)) {
                *value = None;
            }
        }

        let mut label = String::new();
        let mut chars = level.text.chars().peekable();
        while let Some(c) = chars.next() {
            let referenced = chars
                .peek()
                .filter(|_| c == '%')
                .and_then(|d| d.to_digit(10));
            let Some(referenced) = referenced.filter(|d| *d > 0) else {
                label.push(c);
                continue;
            };
            chars.next();
            let referenced = referenced as usize - 1;
            if let Some(source) = list.levels.get(referenced) {
                let value = values[referenced].unwrap_or(source.start);
                let format = match source.format {
                    NumberFormat::Bullet | NumberFormat::None => source.format,
                    _ if level.decimal => NumberFormat::Decimal,
                    format => format,
                };
                label.push_str(&format.format(value));
            }
        }
        Some((level, label))
    }
}

#[cfg(test)]
mod tests {
    use folio_core::word::{Alignment, LabelSuffix, ParagraphProps, RunProps};

    use super::*;

    fn level(start: u32, format: NumberFormat, text: &str) -> ListLevel {
        ListLevel {
            start,
            format,
            text: text.into(),
            suffix: LabelSuffix::Tab,
            alignment: Alignment::Start,
            decimal: false,
            restart: None,
            picture: None,
            paragraph: ParagraphProps::default(),
            run: RunProps::default(),
        }
    }

    #[test]
    fn levels_restart_and_instances_share_counters() {
        let levels = vec![
            level(1, NumberFormat::UpperRoman, "%1."),
            level(3, NumberFormat::LowerLetter, "%1.%2)"),
        ];
        let list = |restarts| List {
            abstract_id: 7,
            levels: levels.clone(),
            restarts,
        };
        let lists = HashMap::from([(1, list(vec![])), (2, list(vec![])), (3, list(vec![0]))]);
        let mut counters = Counters::default();
        let labels: Vec<_> = [(1, 0), (1, 1), (1, 1), (2, 0), (2, 1), (3, 0), (1, 0)]
            .into_iter()
            .map(|(num_id, level)| {
                let item = NumberingRef { num_id, level };
                counters.next(&lists, item).unwrap().1
            })
            .collect();
        assert_eq!(labels, ["I.", "I.c)", "I.d)", "II.", "II.c)", "I.", "II."]);
    }
}

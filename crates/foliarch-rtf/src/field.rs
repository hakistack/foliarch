//! Fields.

use std::sync::Arc;

use foliarch_core::equation::Equation;
use foliarch_core::field::Field;
use foliarch_core::word::{Inline, RunProps};

use crate::body::Reader;
use crate::format::RunState;
use crate::lex::{Node, groups, words};
use crate::text::plain;

impl Reader<'_> {
    pub fn start_field(&mut self) {
        if !self.story.fields.begin(Field::default()) {
            let message = "fields inside of too many others show all of their text";
            crate::unsupported(&mut self.diagnostics, "rtf.field", message);
        }
    }

    pub fn start_result(&mut self) {
        if let Some(field) = self.story.fields.innermost().filter(|f| !f.in_result) {
            field.start_result(|name| {
                let message = format!("field format {name} is written as decimal");
                crate::approximated(&mut self.diagnostics, "rtf.field-format", message);
            });
        }
    }

    /// Ends a field, whose formatting is `look`.
    pub fn end_field(&mut self, look: &RunState) {
        self.start_result();
        let Some(field) = self.story.fields.end() else {
            return;
        };
        let choice = self.story.choice.take();
        if !self.story.fields.keep_content() {
            return;
        }
        let changes = self.changes(look);
        let link = self.story.fields.link().cloned();
        let new_run = |props: &RunProps, item| foliarch_core::word::Run {
            props: props.clone().into(),
            changes: changes.clone(),
            paragraph_style: None,
            link: link.clone(),
            content: vec![item],
            tag: 0,
        };
        if let Some(choice) = choice {
            // It looks like the name of the field.
            let mut pieces = field.instruction.iter();
            let name = pieces.find(|(text, _)| !text.trim().is_empty());
            let props = name.map(|(_, props)| props.clone());
            let props = props.unwrap_or_else(|| look.props(&self.tables));
            let run = new_run(&props, Inline::Text(choice));
            self.story.runs.push(run);
        }
        // A computed field without a stored result still has a value.
        if let Some(kind) = field.computed.filter(|_| !field.emitted) {
            self.push(Inline::Field(kind), look);
        }
        if field.emitted || !field.is_equation {
            return;
        }
        match Equation::new(&field.instruction, new_run) {
            Some(Equation::Raised(mut runs)) => self.story.runs.append(&mut runs),
            Some(Equation::Ruby(ruby)) if ruby.text.is_empty() => {
                self.story.runs.extend(ruby.base);
            }
            Some(Equation::Ruby(ruby)) => {
                let props = ruby.base.first().or(ruby.text.first());
                let props = props.map(|run| run.props.clone()).unwrap_or_default();
                let run = new_run(&props, Inline::Ruby(Arc::new(ruby)));
                self.story.runs.push(run);
            }
            None => crate::unsupported(
                &mut self.diagnostics,
                "rtf.equation-field",
                "an EQ field was dropped, except for raised, lowered and combined text",
            ),
        }
    }

    /// Reads what a field of a form contains.
    pub fn form_field(&mut self, nodes: &[Node]) {
        /// Stands for the default value.
        const UNDEFINED: i32 = 25;
        // Another group is around all of it.
        let nodes = groups(nodes).next().unwrap_or(nodes);
        let find = |wanted: &str| {
            let mut all = words(nodes);
            all.find(|(name, _)| *name == wanted)
                .and_then(|(_, value)| value)
        };
        let value = find("ffres").filter(|value| *value != UNDEFINED);
        let value = value.or_else(|| find("ffdefres")).unwrap_or(0);
        match find("fftype") {
            Some(1) => {
                let symbol = if value != 0 { "\u{2612}" } else { "\u{2610}" };
                self.story.choice = Some(symbol.to_owned());
            }
            Some(2) => {
                let mut entries = groups(nodes)
                    .filter(|entry| crate::lex::destination(entry) == Some("ffl"))
                    .map(|entry| plain(entry, self.tables.coding));
                let entry = usize::try_from(value).ok().and_then(|i| entries.nth(i));
                self.story.choice = entry;
            }
            _ => {}
        }
        // The stored result is an older one.
        if self.story.choice.is_some()
            && let Some(field) = self.story.fields.innermost()
        {
            field.is_hidden = true;
        }
    }
}

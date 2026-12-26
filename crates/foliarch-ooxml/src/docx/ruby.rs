//! Small text above other text, such as the reading of Japanese characters.
//!
//! Word stores it as `w:ruby` or, like its combined characters, as an `EQ`
//! field.

use std::sync::Arc;

use foliarch_core::Result;
use foliarch_core::equation::{Equation, resize};
use foliarch_core::word::{Inline, LinkTarget, Paragraph, Ruby, RubyAlign, Run, RunProps};
use roxmltree::Node;

use super::body::BodyReader;
use super::xml::{child, integer, val};

impl BodyReader<'_, '_, '_> {
    pub fn ruby(
        &mut self,
        node: Node,
        link: Option<&Arc<LinkTarget>>,
        out: &mut Vec<Run>,
    ) -> Result<()> {
        let mut parts = [Paragraph::default(), Paragraph::default()];
        for (part, name) in parts.iter_mut().zip(["rubyBase", "rt"]) {
            if let Some(n) = child(node, name) {
                self.inlines(n, link, part)?;
            }
        }
        for part in &mut parts {
            self.pending_bookmarks.append(&mut part.bookmarks);
        }
        let [base, mut text] = parts.map(|part| part.runs);
        let props = child(node, "rubyPr");
        let size = props
            .and_then(|n| child(n, "hps"))
            .and_then(val)
            .and_then(integer);
        if let Some(size) = size.filter(|size| (1..=3276).contains(size)) {
            resize(&mut text, size);
        }
        let align = match props.and_then(|n| child(n, "rubyAlign")).and_then(val) {
            Some("left") => RubyAlign::Start,
            Some("right") => RubyAlign::End,
            Some("distributeLetter") => RubyAlign::DistributeLetters,
            Some("distributeSpace") => RubyAlign::DistributeSpace,
            Some("rightVertical") => {
                self.ctx.approximated(
                    "docx.ruby-vertical",
                    "ruby at the side of vertical text is above it",
                );
                RubyAlign::Center
            }
            _ => RubyAlign::Center,
        };
        self.push_ruby(Ruby { base, text, align }, link, out);
        Ok(())
    }

    fn push_ruby(&mut self, ruby: Ruby, link: Option<&Arc<LinkTarget>>, out: &mut Vec<Run>) {
        let mut items = ruby.base.iter().chain(&ruby.text).flat_map(|r| &r.content);
        if !items.all(|item| matches!(item, Inline::Text(_))) {
            self.ctx.unsupported(
                "docx.ruby-content",
                "ruby with more than text is shown without the text above it",
            );
            out.extend(ruby.base);
            return;
        }
        if ruby.text.is_empty() {
            out.extend(ruby.base);
            return;
        }
        let Some(props) = ruby.base.first().or(ruby.text.first()).map(|r| &r.props) else {
            return;
        };
        let props = props.clone();
        out.push(self.new_run(&props, link, Inline::Ruby(Arc::new(ruby))));
    }

    /// Shows an `EQ` field, which Word calculates from its instruction.
    pub fn equation_field(
        &mut self,
        pieces: &[(String, RunProps)],
        link: Option<&Arc<LinkTarget>>,
        out: &mut Vec<Run>,
    ) {
        match Equation::new(pieces, |props, item| self.new_run(props, None, item)) {
            Some(Equation::Raised(mut runs)) => {
                runs.iter_mut().for_each(|run| run.link = link.cloned());
                out.append(&mut runs);
            }
            Some(Equation::Ruby(ruby)) => self.push_ruby(ruby, link, out),
            None => self.ctx.unsupported(
                "docx.equation-field",
                "an EQ field was dropped, except for raised, lowered and combined text",
            ),
        }
    }
}

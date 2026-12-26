/// How a diagnostic affects the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DiagnosticKind {
    /// Content was dropped from the output.
    Unsupported,
    /// Content is present but laid out or drawn differently from the source.
    Approximated,
    /// A requested font was replaced.
    FontSubstitution,
    /// The document is damaged and was read as far as possible.
    Malformed,
}

/// One kind of fidelity problem, with the number of times it occurred.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// How the problem affects the output.
    pub kind: DiagnosticKind,
    /// Stable identifier, such as `docx.floating-image`.
    pub code: &'static str,
    /// Explanation for people.
    pub message: String,
    /// Occurrences.
    pub count: usize,
}

/// Problems found during a conversion, in order of first occurrence.
///
/// Repeated problems are counted instead of stored again, so a hostile
/// document cannot grow the list without adding distinct messages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    items: Vec<Diagnostic>,
}

impl Diagnostics {
    /// Past this many, the list already shows a heavily affected document.
    const MAX_DISTINCT: usize = 1000;

    /// Records one occurrence of a problem.
    pub fn report(&mut self, kind: DiagnosticKind, code: &'static str, message: impl Into<String>) {
        self.add(Diagnostic {
            kind,
            code,
            message: message.into(),
            count: 1,
        });
    }

    /// Adds the problems found by a later step.
    pub fn extend(&mut self, other: Self) {
        for item in other.items {
            self.add(item);
        }
    }

    fn add(&mut self, new: Diagnostic) {
        let known = self
            .items
            .iter_mut()
            .find(|d| d.kind == new.kind && d.code == new.code && d.message == new.message);
        if let Some(item) = known {
            item.count += new.count;
        } else if self.items.len() < Self::MAX_DISTINCT {
            self.items.push(new);
        }
    }

    /// Number of distinct problems.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether no problem was found.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Iterates over the problems.
    pub fn iter(&self) -> std::slice::Iter<'_, Diagnostic> {
        self.items.iter()
    }
}

impl<'a> IntoIterator for &'a Diagnostics {
    type Item = &'a Diagnostic;
    type IntoIter = std::slice::Iter<'a, Diagnostic>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

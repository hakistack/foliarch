//! Finds words in documents and scanned pages, while they are being typed and in
//! spite of typing and reading errors.
//!
//! ```
//! use foliarch_search::{Document, Index, Page};
//!
//! let mut index = Index::new(&["title"]);
//! index.add(&Document {
//!     id: "lease.pdf",
//!     fields: vec![("title", "Contrato de arrendamiento")],
//!     pages: vec![Page::from("La renta se paga en enero.")],
//!     ..Default::default()
//! })?;
//!
//! // An error, a missing accent and a word that is not finished.
//! let results = index.search("contarto ene", 10, 0);
//! assert_eq!(results.total, 1);
//! assert_eq!(results.hits[0].id, "lease.pdf");
//! assert_eq!(results.hits[0].pages[0].page, 0);
//! # Ok::<_, foliarch_core::Error>(())
//! ```
//!
//! [`Page`] can be made from a [`ScanPage`](foliarch_core::scan::ScanPage), which is what
//! Foliarch reads in a picture. Then a hit says in which areas of the page the words are.
//!
//! # Queries
//!
//! - `lease madrid` finds documents with any of the words. Those with both come first,
//!   and [`Results::complete`] counts them.
//! - The last word can be the start of a longer one, unless a quotation mark ends it.
//! - `"lease of land"` has to be in the document, with these words one after the other
//!   in one field or on one page. A phrase whose second quotation mark is missing is
//!   still being typed.
//! - `-madrid` and `-"lease of land"` must not be in the document. A query with nothing
//!   else finds nothing.
//!
//! Words are letters and digits; everything else divides them. Case and accents do not
//! matter, not even in phrases. Only the first 48 letters of a word count.
//!
//! A [`Filter`] leaves out documents by their labels, such as folders, and by their time.
//!
//! # Errors
//!
//! A letter too much, too few or wrong, or two exchanged, is one error. Words of up to
//! 3 letters must be right, those of 4 to 7 can have one error, and longer ones two. The
//! length is that of the word in the query. Phrases and excluded words must be right.
//!
//! Characters that look alike in print count as half an error. So a document that was
//! read badly is found before one with another word, and a word can have twice as many
//! of them. They are 0/O, 1/l, 1/I, l/I, I/J, 2/Z, 5/S, 6/G, 6/b, 7/t, f/t, 8/B, h/b, 9/g,
//! 9/q, g/q, c/e and u/v, and the pairs rn/m, nn/m, in/m, cl/d, ii/u, li/h, ri/n and vv/w.
//!
//! # Questions
//!
//! An index [with vectors](Index::with_vectors) also finds the passages that say what a
//! question asks for, in other words or another language. The caller gets the vectors of
//! [`Document::passages`] and of the question from a network, such as that of
//! `foliarch-embed`, and [`Index::answers`] compares them. The rules above and below are for
//! [`Index::search`] only.
//!
//! # Order
//!
//! Each rule decides only between documents that are equal by the ones before:
//!
//! 1. More words and phrases of the query are in the document.
//! 2. The words have fewer errors in all. For each, the best place in the document
//!    counts.
//! 3. The words are exact: other accents are a little worse, and longer words that only
//!    start like the last one of the query are worse than that. Case does not count.
//! 4. The words are closer together. For each two that follow each other in the query,
//!    the words between them count, up to 16, and one more if they are the other way
//!    round. Words in different fields or on different pages are 16 apart.
//! 5. The words are in more important fields. That is the order given to
//!    [`Index::new`], and pages come last.
//! 6. The document was added or replaced later.
//!
//! For rules 4 and 5, and for what a hit shows, only the places with the fewest errors
//! count.
//!
//! # How it works
//!
//! Every different word is once in a tree of letters. The search goes through the tree
//! with the letters of the query and the errors made so far, and leaves a branch when
//! there are too many. For each word there is a list of the documents that have it, from
//! which the first three rules follow without looking into the documents. Only those that
//! can still be among the wanted ones are read, as a list of numbers of words.

mod document;
mod filter;
mod index;
mod meaning;
mod query;
mod saved;
mod search;
mod text;
mod vocabulary;

pub use document::{Document, Page, Word};
pub use filter::Filter;
pub use index::Index;
pub use meaning::Answer;
pub use search::{Hit, PageHit, Results, Source};

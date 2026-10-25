//! A record, the labels the trusted side gives it, and the checks every
//! store relies on.

use std::fmt;
use std::time::SystemTime;

use crate::Error;

/// The longest a record's text may be, in characters: a sentence or a short
/// paragraph, so a pack can hold several.
pub const MAX_TEXT: usize = 500;

/// The longest a scope, thread, source or name of a person may be, in
/// characters.
pub const MAX_NAME: usize = 200;

/// The most records one call returns.
pub const MAX_LIMIT: usize = 200;

/// Whose memory a record is in: a name the application chooses, such as
/// `agent:researcher`, `team:support` or `org`. agent-lore gives scopes no
/// meaning; every call names the scopes it may read or the one it writes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Scope(String);

impl Scope {
    /// A scope, if `name` is 1 to [`MAX_NAME`] characters with no control
    /// characters.
    pub fn new(name: &str) -> Result<Scope, Error> {
        check_name("a scope", name)?;
        Ok(Scope(name.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a record is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// True of the world: "The supplier's invoices are due on the 5th."
    Fact,
    /// How to do the work better: "Cite the company's own page."
    Lesson,
    /// What the people served like: "Three bullets, no emoji."
    Preference,
    /// What happened in one run: "Asked for 5 leads; found 4."
    Episode,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Fact, Kind::Lesson, Kind::Preference, Kind::Episode];

    /// The name stored in the database and used in tools.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Fact => "fact",
            Kind::Lesson => "lesson",
            Kind::Preference => "preference",
            Kind::Episode => "episode",
        }
    }

    /// The kind with this name, if there is one.
    pub fn parse(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == name)
    }
}

/// Whether a record may be believed. The application sets it, never the
/// agent: a run that had read outside content, such as a web page, writes
/// untrusted records, because that content may have put words in its mouth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trust {
    Trusted,
    Untrusted,
}

impl Trust {
    pub fn as_str(self) -> &'static str {
        match self {
            Trust::Trusted => "trusted",
            Trust::Untrusted => "untrusted",
        }
    }

    pub fn parse(name: &str) -> Option<Trust> {
        match name {
            "trusted" => Some(Trust::Trusted),
            "untrusted" => Some(Trust::Untrusted),
            _ => None,
        }
    }
}

/// A record to remember.
///
/// Built with [`Write::new`] and changed with struct update syntax:
/// `Write { thread: Some("ticket-42".into()), ..Write::new(Kind::Episode, text) }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub kind: Kind,
    pub text: String,
    /// The conversation or piece of work an episode belongs to.
    pub thread: Option<String>,
    pub trust: Trust,
    /// The run that wrote it, as the application names runs.
    pub source: Option<String>,
    /// A record in the same scope that this one replaces. The old one is
    /// kept, marked replaced, and no longer recalled.
    pub replaces: Option<i64>,
    /// When it was first written, for a record brought from another store;
    /// unset is now. A record already there is left as it is.
    pub written_at: Option<SystemTime>,
}

impl Write {
    /// A record of `kind` saying `text`, untrusted until the application
    /// says otherwise: forgetting to label a record must not make it
    /// believed.
    pub fn new(kind: Kind, text: impl Into<String>) -> Write {
        Write {
            kind,
            text: text.into(),
            thread: None,
            trust: Trust::Untrusted,
            source: None,
            replaces: None,
            written_at: None,
        }
    }
}

/// A new text for a record, which becomes its next version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub text: String,
    pub trust: Trust,
    /// Who changed it: a person, or a run.
    pub by: Option<String>,
}

/// A record as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub id: i64,
    pub scope: Scope,
    pub kind: Kind,
    pub text: String,
    pub thread: Option<String>,
    pub trust: Trust,
    pub source: Option<String>,
    /// 1 when written; one more for each revision.
    pub version: i32,
    /// The record that replaced this one, if one did.
    pub replaced_by: Option<i64>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
    /// When it was last recalled or packed.
    pub last_used_at: Option<SystemTime>,
    /// How many times it was recalled or packed.
    pub uses: i32,
    /// The record in a narrower scope this one was promoted from, if it
    /// was (RFC 0001 step 5).
    pub promoted_from: Option<i64>,
    /// Who promoted it, as the application names people.
    pub promoted_by: Option<String>,
}

/// What [`Lore::remember`](crate::Lore::remember) did.
#[derive(Debug, Clone, PartialEq)]
pub struct Remembered {
    pub record: Record,
    /// False when the scope already had a record saying the same thing,
    /// ignoring case and spacing; that record is returned instead.
    pub created: bool,
}

/// One version of a record's text. Once the record is forgotten, every
/// version's text is gone, and only that it existed remains.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub record_id: i64,
    pub version: i32,
    pub text: Option<String>,
    pub trust: Trust,
    pub written_at: SystemTime,
    pub written_by: Option<String>,
}

/// Which records [`Lore::list`](crate::Lore::list) returns, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Only these kinds; empty for every kind.
    pub kinds: Vec<Kind>,
    /// Only this thread's records.
    pub thread: Option<String>,
    /// Only records with an id below this one: the last id of the previous
    /// page.
    pub before: Option<i64>,
    pub limit: usize,
}

impl Default for Filter {
    fn default() -> Filter {
        Filter {
            kinds: Vec::new(),
            thread: None,
            before: None,
            limit: 50,
        }
    }
}

/// The text a record is compared by to find duplicates: lower case, with
/// every run of spaces, tabs and newlines made one space.
pub(crate) fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The text, trimmed, if it is not empty, at most [`MAX_TEXT`] characters
/// and holds no NUL, which Postgres cannot store.
pub(crate) fn check_text(text: &str) -> Result<String, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Invalid("a record needs text".to_string()));
    }
    let chars = text.chars().count();
    if chars > MAX_TEXT {
        return Err(Error::Invalid(format!(
            "a record is at most {MAX_TEXT} characters; this one is {chars}"
        )));
    }
    if text.contains('\0') {
        return Err(Error::Invalid(
            "a record cannot hold a NUL character".to_string(),
        ));
    }
    Ok(text.to_string())
}

/// Checks a scope, thread, source or person's name. No control characters,
/// so a newline can separate scopes where Postgres keeps them for its
/// row-level security.
pub(crate) fn check_name(what: &str, name: &str) -> Result<(), Error> {
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(Error::Invalid(format!(
            "{what} is 1 to {MAX_NAME} characters"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(Error::Invalid(format!(
            "{what} cannot hold control characters"
        )));
    }
    Ok(())
}

/// Checks an optional name, as [`check_name`] does.
pub(crate) fn check_optional(what: &str, name: &Option<String>) -> Result<(), Error> {
    match name {
        Some(n) => check_name(what, n),
        None => Ok(()),
    }
}

/// English words too common to search by: the Snowball list Postgres's
/// `english` configuration uses.
const STOP_WORDS: &[&str] = &[
    "i",
    "me",
    "my",
    "myself",
    "we",
    "our",
    "ours",
    "ourselves",
    "you",
    "your",
    "yours",
    "yourself",
    "yourselves",
    "he",
    "him",
    "his",
    "himself",
    "she",
    "her",
    "hers",
    "herself",
    "it",
    "its",
    "itself",
    "they",
    "them",
    "their",
    "theirs",
    "themselves",
    "what",
    "which",
    "who",
    "whom",
    "this",
    "that",
    "these",
    "those",
    "am",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "have",
    "has",
    "had",
    "having",
    "do",
    "does",
    "did",
    "doing",
    "a",
    "an",
    "the",
    "and",
    "but",
    "if",
    "or",
    "because",
    "as",
    "until",
    "while",
    "of",
    "at",
    "by",
    "for",
    "with",
    "about",
    "against",
    "between",
    "into",
    "through",
    "during",
    "before",
    "after",
    "above",
    "below",
    "to",
    "from",
    "up",
    "down",
    "in",
    "out",
    "on",
    "off",
    "over",
    "under",
    "again",
    "further",
    "then",
    "once",
    "here",
    "there",
    "when",
    "where",
    "why",
    "how",
    "all",
    "any",
    "both",
    "each",
    "few",
    "more",
    "most",
    "other",
    "some",
    "such",
    "no",
    "nor",
    "not",
    "only",
    "own",
    "same",
    "so",
    "than",
    "too",
    "very",
    "s",
    "t",
    "can",
    "will",
    "just",
    "don",
    "should",
    "now",
];

/// The words of a search, lower case, letters and digits only, at most 32.
/// Any of them may match: each store ranks records that match more, or
/// match rarer words, higher.
pub(crate) fn search_words(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        // Common words match everything; Postgres's English search drops
        // them, and SQLite's does not, so they are dropped here for both.
        // "or" and "and" are also operators in Postgres's web search syntax.
        .filter(|w| !STOP_WORDS.contains(&w.as_str()))
        .take(32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ignores_case_and_spacing() {
        assert_eq!(
            normalize("  Cite the\n\tCompany's  page "),
            "cite the company's page"
        );
    }

    #[test]
    fn text_is_checked() {
        assert_eq!(check_text("  a lesson  ").unwrap(), "a lesson");
        assert!(check_text("   ").is_err());
        assert!(check_text(&"x".repeat(MAX_TEXT)).is_ok());
        assert!(check_text(&"x".repeat(MAX_TEXT + 1)).is_err());
        assert!(check_text("a\0b").is_err());
    }

    #[test]
    fn scopes_hold_no_control_characters() {
        assert!(Scope::new("agent:researcher").is_ok());
        assert!(Scope::new("").is_err());
        assert!(Scope::new("a\nb").is_err());
        assert!(Scope::new(&"s".repeat(MAX_NAME + 1)).is_err());
    }

    #[test]
    fn search_words_drop_operators_and_punctuation() {
        assert_eq!(
            search_words("The company page OR \"citations\", and -aggregators"),
            vec!["company", "page", "citations", "aggregators"]
        );
        assert!(search_words(" !! ").is_empty());
    }

    #[test]
    fn kinds_round_trip() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()), Some(k));
        }
        assert_eq!(Kind::parse("rumour"), None);
    }
}

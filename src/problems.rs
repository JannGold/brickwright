//! Telling whoever runs a map about errors in its scripts. Many maps repeat
//! the same mistakes all the time, so each is only worth showing once.

use std::cell::RefCell;
use std::collections::HashSet;

#[derive(Default)]
struct Shown {
    seen: HashSet<String>,
    explained: bool,
}

impl Shown {
    /// What to print for an error, if anything.
    fn note(&mut self, problem: String) -> Option<String> {
        if self.seen.insert(problem.clone()) {
            return Some(problem);
        }
        let first = !self.explained;
        self.explained = true;
        first.then(|| {
            "note: some of these script errors are repeating. Each is only shown once.".into()
        })
    }
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::default();
}

/// Prints an error, unless it has been printed before.
pub fn report(problem: String) {
    if let Some(text) = SHOWN.with_borrow_mut(|shown| shown.note(problem)) {
        eprintln!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_problem_shows_once() {
        let mut shown = Shown::default();
        let mut note = |text: &str| shown.note(text.into());
        assert_eq!(note("a").as_deref(), Some("a"));
        assert_eq!(note("b").as_deref(), Some("b"));
        assert!(note("a").unwrap().starts_with("note: "));
        assert_eq!(note("a"), None);
        assert_eq!(note("b"), None);
        assert_eq!(note("c").as_deref(), Some("c"));
    }
}

//! Colours for program code.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::LazyLock};
use eframe::egui::Color32;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};
use crate::{markdown::Span, theme::Palette};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token { Keyword, Text, Number, Comment, Function, Type }

impl Token {
    pub fn colour(self, p: &Palette) -> Color32 {
        match self {
            Token::Keyword => p.keyword,
            Token::Text => p.string,
            Token::Number => p.number,
            Token::Comment => p.soft,
            Token::Function => p.function,
            Token::Type => p.kind,
        }
    }
}

static LANGUAGES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

static SCOPES: LazyLock<Vec<(Scope, Token)>> = LazyLock::new(|| [
    ("comment", Token::Comment), ("string", Token::Text), ("constant", Token::Number), ("keyword.operator", Token::Keyword),
    ("keyword", Token::Keyword), ("storage", Token::Keyword), ("variable.language", Token::Keyword),
    ("entity.name.function", Token::Function), ("support.function", Token::Function), ("variable.function", Token::Function),
    ("entity.name", Token::Type), ("support.type", Token::Type), ("support.class", Token::Type), ("entity.other", Token::Type),
].into_iter().map(|(name, token)| (Scope::new(name).expect("a valid scope name"), token)).collect());

fn token(stack: &ScopeStack) -> Option<Token> {
    stack.scopes.iter().rev().find_map(|scope| SCOPES.iter().find(|(prefix, _)| prefix.is_prefix_of(*scope)).map(|(_, t)| *t))
}

type Tokens = Rc<Vec<(Span, Token)>>;
thread_local! { static DONE: RefCell<HashMap<(String, String), Tokens>> = RefCell::default(); }

/// The coloured pieces of `code`. Finished work is kept, because this runs whenever the page is redrawn.
pub fn tokens(language: &str, code: &str) -> Tokens {
    // shortcut: very long blocks stay uncoloured so typing never stalls, colour them on a thread if that is missed.
    if language.is_empty() || code.len() > 100_000 { return Rc::default() }
    let key = (language.to_string(), code.to_string());
    if let Some(done) = DONE.with_borrow(|d| d.get(&key).cloned()) { return done }
    let result = Rc::new(read(language, code).unwrap_or_default());
    DONE.with_borrow_mut(|d| {
        if d.len() > 300 { d.clear() }
        d.insert(key, result.clone());
    });
    result
}

fn read(language: &str, code: &str) -> Option<Vec<(Span, Token)>> {
    let mut state = ParseState::new(LANGUAGES.find_syntax_by_token(language)?);
    let mut stack = ScopeStack::new();
    let mut out: Vec<(Span, Token)> = vec![];
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let mut at = 0;
        let mut push = |from: usize, to: usize, stack: &ScopeStack| {
            let Some(token) = token(stack).filter(|_| from < to) else { return };
            out.push((start + from..start + to, token));
        };
        for (position, operation) in state.parse_line(line, &LANGUAGES).ok()? {
            push(at, position, &stack);
            at = position;
            stack.apply(&operation).ok()?;
        }
        push(at, line.len(), &stack);
        start += line.len();
    }
    Some(out)
}

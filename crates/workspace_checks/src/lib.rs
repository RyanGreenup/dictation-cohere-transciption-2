//! Architecture checks shared by every workspace crate's tests.
//!
//! Each crate calls [`assert_layers_point_down`] from `tests/architecture.rs`,
//! and `tests/workspace.rs` in this crate asserts that every member does.
//!
//! The check reads source text, not the compiled crate. It sees every
//! `crate::` and `super::` path, in a `use` item or inline. It does not see a
//! higher layer that is reached through a re-export in the crate root or
//! through a macro expansion. Split the layers into crates when you need the
//! compiler to enforce the direction.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use walkdir::WalkDir;

/// Layers from innermost to outermost. A module may import its own layer or a lower one.
pub const RANK: &[(&str, u8)] = &[("domain", 0), ("service", 1), ("adapter", 2), ("app", 3)];

/// Panics with every path under `src` that reaches a higher layer.
///
/// # Panics
///
/// Panics when an upward import exists or a source file cannot be read.
pub fn assert_layers_point_down(src: impl AsRef<Path>) {
    let bad = upward_imports(src.as_ref());
    assert!(bad.is_empty(), "upward imports:\n{}", bad.join("\n"));
}

/// Lists every line under `src` with a path that reaches a higher layer.
///
/// Each entry has the form `<file>:<line>: <source line>`.
///
/// # Panics
///
/// Panics when a source file cannot be read.
pub fn upward_imports(src: &Path) -> Vec<String> {
    let mut bad = vec![];
    for entry in WalkDir::new(src).sort_by_file_name().into_iter().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let Some((from, depth)) = module_of(src, path) else {
            continue;
        };
        let source = fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        let lines: Vec<&str> = source.lines().collect();
        for (line, name) in root_references(&tokens(&source), depth) {
            if rank(name).is_some_and(|to| from < to) {
                bad.push(format!(
                    "{}:{line}: {}",
                    path.display(),
                    lines[line - 1].trim()
                ));
            }
        }
    }
    bad
}

/// The part of the source text that the check needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'a> {
    Ident(&'a str),
    PathSep,
    Open,
    Close,
    Comma,
    Other,
}

/// Splits `source` into tokens, each with its 1-based line number. Line comments are skipped.
fn tokens(source: &str) -> Vec<(usize, Token<'_>)> {
    let mut found = vec![];
    for (index, line) in source.lines().enumerate() {
        let mut rest = line.split_once("//").map_or(line, |(code, _)| code);
        while let Some(first) = rest.chars().next() {
            let (token, len) = if first.is_alphabetic() || first == '_' {
                let len = rest
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len());
                (Some(Token::Ident(&rest[..len])), len)
            } else if rest.starts_with("::") {
                (Some(Token::PathSep), 2)
            } else {
                let token = match first {
                    '{' => Some(Token::Open),
                    '}' => Some(Token::Close),
                    ',' => Some(Token::Comma),
                    other if other.is_whitespace() => None,
                    _ => Some(Token::Other),
                };
                (token, first.len_utf8())
            };
            found.extend(token.map(|token| (index + 1, token)));
            rest = &rest[len..];
        }
    }
    found
}

/// Lists the top-level modules that the tokens name, each with its line number.
///
/// A path names a top-level module when it starts with `crate::`, or with as
/// many `super::` as the file has modules above it (`depth`). A group such as
/// `crate::{a, b::C}` names `a` and `b`.
fn root_references<'a>(tokens: &[(usize, Token<'a>)], depth: usize) -> Vec<(usize, &'a str)> {
    let starts_path = |at: usize, word: &str| {
        matches!(tokens.get(at), Some(&(_, Token::Ident(name))) if name == word)
            && matches!(tokens.get(at + 1), Some((_, Token::PathSep)))
    };
    let mut found = vec![];
    let mut at = 0;
    while at < tokens.len() {
        let mut supers = 0;
        while starts_path(at + 2 * supers, "super") {
            supers += 1;
        }
        let target = if supers > 0 && supers >= depth {
            at + 2 * supers
        } else if supers == 0 && starts_path(at, "crate") {
            at + 2
        } else {
            at += (2 * supers).max(1);
            continue;
        };
        match tokens.get(target) {
            Some(&(line, Token::Ident(name))) => found.push((line, name)),
            Some((_, Token::Open)) => found.extend(group_heads(&tokens[target..])),
            _ => {}
        }
        at = target;
    }
    found
}

/// Lists the first path segment of each item in the group that `tokens` starts with.
fn group_heads<'a>(tokens: &[(usize, Token<'a>)]) -> Vec<(usize, &'a str)> {
    let mut heads = vec![];
    let mut nesting = 0_usize;
    let mut at_head = false;
    for &(line, token) in tokens {
        match token {
            Token::Open => {
                nesting += 1;
                at_head = nesting == 1;
            }
            Token::Close => {
                nesting = nesting.saturating_sub(1);
                if nesting == 0 {
                    break;
                }
                at_head = false;
            }
            Token::Comma => at_head = nesting == 1,
            Token::Ident(name) if at_head => {
                heads.push((line, name));
                at_head = false;
            }
            _ => at_head = false,
        }
    }
    heads
}

/// The layer of a source file and the number of modules above its items.
///
/// The layer is the first module under `src`: `src/<layer>.rs` or
/// `src/<layer>/...`. Files outside a layer, such as `lib.rs`, give `None`.
fn module_of(src: &Path, file: &Path) -> Option<(u8, usize)> {
    let relative = file.strip_prefix(src).ok()?.with_extension("");
    let mut modules: Vec<&str> = relative.iter().filter_map(OsStr::to_str).collect();
    if modules.last() == Some(&"mod") {
        modules.pop();
    }
    Some((rank(modules.first()?)?, modules.len()))
}

/// The rank of the layer with this module name.
fn rank(name: &str) -> Option<u8> {
    RANK.iter()
        .find(|&&(layer, _)| layer == name)
        .map(|&(_, rank)| rank)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, source) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, source).unwrap();
        }
        dir
    }

    #[test]
    fn flags_imports_from_a_higher_layer() {
        let src = tree(&[
            ("domain.rs", "use crate::app::Router;\n"),
            ("service/orders.rs", "pub(crate) use crate::adapter;\n"),
        ]);
        let bad = upward_imports(src.path());
        assert_eq!(bad.len(), 2, "{bad:?}");
    }

    #[test]
    fn allows_imports_from_the_same_or_a_lower_layer() {
        let src = tree(&[
            (
                "app/main.rs",
                "use crate::domain::Order;\nuse crate::app::Config;\n",
            ),
            (
                "adapter.rs",
                "pub use crate::service::{Checkout, Refund};\n",
            ),
            ("lib.rs", "use crate::app;\n"),
        ]);
        assert_eq!(upward_imports(src.path()), Vec::<String>::new());
    }

    #[test]
    fn flags_grouped_inline_and_super_paths() {
        let src = tree(&[
            (
                "domain.rs",
                "use crate::{\n    app::Router,\n    domain,\n};\n",
            ),
            ("service.rs", "fn run() {\n    crate::app::start();\n}\n"),
            ("domain/order.rs", "use super::super::adapter::Db;\n"),
            ("service/mod.rs", "use super::app;\n"),
        ]);
        let bad = upward_imports(src.path());
        assert_eq!(bad.len(), 4, "{bad:?}");
        assert!(
            bad.iter()
                .any(|line| line.ends_with("domain.rs:2: app::Router,")),
            "{bad:?}"
        );
    }

    #[test]
    fn ignores_comments_and_paths_that_stay_in_the_layer() {
        let src = tree(&[
            (
                "domain.rs",
                "// use crate::app::Router;\n/// See crate::app.\n",
            ),
            ("domain/order.rs", "use super::app;\nuse mycrate::app;\n"),
        ]);
        assert_eq!(upward_imports(src.path()), Vec::<String>::new());
    }
}

//! The module specifiers a JavaScript file imports, read by a small lexer: enough to skip
//! comments, strings, templates and regular expressions, so none of those looks like an import.
//! A check against mistakes, not a sandbox.

/// One import, static, dynamic or a re-export.
#[derive(Debug, PartialEq, Eq)]
pub enum Import {
    /// The specifier as written.
    Path(String),
    /// `import(...)` of something that is not one plain string.
    Computed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    Word(&'a str),
    Str(&'a str),
    Punct(u8),
    /// A number, a regular expression or a template with `${}`.
    Value,
}

/// Each import of `source` with its line, in order.
pub fn imports(source: &str) -> Vec<(usize, Import)> {
    let tokens = Lexer::new(source).run();
    let at = |i: usize| tokens.get(i).map(|t| t.1);
    let mut out = Vec::new();
    for (i, &(line, token)) in tokens.iter().enumerate() {
        let Token::Word(word @ ("import" | "from")) = token else {
            continue;
        };
        // `x.import(...)` is a method of `x`.
        if i > 0 && at(i - 1) == Some(Token::Punct(b'.')) {
            continue;
        }
        match at(i + 1) {
            Some(Token::Str(s)) => out.push((line, Import::Path(s.to_owned()))),
            Some(Token::Punct(b'(')) if word == "import" => {
                let import = match (at(i + 2), at(i + 3)) {
                    (Some(Token::Str(s)), Some(Token::Punct(b')' | b','))) => {
                        Import::Path(s.to_owned())
                    }
                    _ => Import::Computed,
                };
                out.push((line, import));
            }
            _ => {}
        }
    }
    out
}

struct Lexer<'a> {
    source: &'a str,
    at: usize,
    line: usize,
    tokens: Vec<(usize, Token<'a>)>,
    /// One per open `{`: whether it is a template's `${`.
    braces: Vec<bool>,
}

const fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

impl<'a> Lexer<'a> {
    const fn new(source: &'a str) -> Self {
        Self {
            source,
            at: 0,
            line: 1,
            tokens: Vec::new(),
            braces: Vec::new(),
        }
    }

    fn peek(&self, ahead: usize) -> u8 {
        self.source
            .as_bytes()
            .get(self.at + ahead)
            .copied()
            .unwrap_or(0)
    }

    fn done(&self) -> bool {
        self.at >= self.source.len()
    }

    fn bump(&mut self) {
        if self.peek(0) == b'\n' {
            self.line += 1;
        }
        self.at += 1;
    }

    fn push(&mut self, token: Token<'a>) {
        self.tokens.push((self.line, token));
    }

    fn run(mut self) -> Vec<(usize, Token<'a>)> {
        while !self.done() {
            match (self.peek(0), self.peek(1)) {
                (b'/', b'/') => self.line_comment(),
                (b'/', b'*') => self.block_comment(),
                (b'/', _) if self.regex_may_start() => self.regex(),
                (b'\'' | b'"', _) => self.string(),
                (b'`', _) => {
                    self.bump();
                    self.template(true);
                }
                (b'{', _) => self.open_brace(false),
                (b'}', _) => self.close_brace(),
                (b, _) if word_byte(b) => self.word(),
                (b, _) => {
                    if !b.is_ascii_whitespace() {
                        self.push(Token::Punct(b));
                    }
                    self.bump();
                }
            }
        }
        self.tokens
    }

    fn line_comment(&mut self) {
        while !self.done() && self.peek(0) != b'\n' {
            self.bump();
        }
    }

    fn block_comment(&mut self) {
        self.at += 2;
        while !self.done() && (self.peek(0), self.peek(1)) != (b'*', b'/') {
            self.bump();
        }
        self.at += 2;
    }

    /// A `/` starts a regular expression where a value cannot have just ended.
    fn regex_may_start(&self) -> bool {
        match self.tokens.last().map(|t| t.1) {
            None => true,
            Some(Token::Punct(p)) => p != b')' && p != b']',
            Some(Token::Word(w)) => matches!(
                w,
                "return"
                    | "typeof"
                    | "instanceof"
                    | "in"
                    | "of"
                    | "new"
                    | "delete"
                    | "void"
                    | "throw"
                    | "case"
                    | "do"
                    | "else"
                    | "yield"
                    | "await"
            ),
            Some(Token::Str(_) | Token::Value) => false,
        }
    }

    /// A regular expression ends on its own line; without an end it was a division.
    fn regex(&mut self) {
        let mut end = self.at + 1;
        let mut class = false;
        let bytes = self.source.as_bytes();
        while let Some(&b) = bytes.get(end) {
            match b {
                b'\n' => break,
                b'\\' => end += 1,
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => {
                    self.at = end + 1;
                    self.push(Token::Value);
                    return;
                }
                _ => {}
            }
            end += 1;
        }
        self.push(Token::Punct(b'/'));
        self.bump();
    }

    fn string(&mut self) {
        let quote = self.peek(0);
        self.bump();
        let start = self.at;
        while !self.done() && self.peek(0) != quote && self.peek(0) != b'\n' {
            if self.peek(0) == b'\\' {
                self.bump();
            }
            self.bump();
        }
        let text = self.source.get(start..self.at).unwrap_or_default();
        self.push(Token::Str(text));
        self.bump();
    }

    /// The text of a template from here to its end or its next `${`. `whole` is true from the
    /// opening backtick, where a template without `${` is a plain string.
    fn template(&mut self, whole: bool) {
        let start = self.at;
        while !self.done() {
            match (self.peek(0), self.peek(1)) {
                (b'`', _) => {
                    let text = self.source.get(start..self.at).unwrap_or_default();
                    self.push(if whole {
                        Token::Str(text)
                    } else {
                        Token::Value
                    });
                    self.bump();
                    return;
                }
                (b'$', b'{') => {
                    if whole {
                        self.push(Token::Value);
                    }
                    self.bump();
                    self.open_brace(true);
                    return;
                }
                (b'\\', _) => {
                    self.bump();
                    self.bump();
                }
                _ => self.bump(),
            }
        }
    }

    fn open_brace(&mut self, template: bool) {
        self.braces.push(template);
        self.push(Token::Punct(b'{'));
        self.bump();
    }

    fn close_brace(&mut self) {
        let template = self.braces.pop() == Some(true);
        if template {
            self.bump();
            self.template(false);
        } else {
            self.push(Token::Punct(b'}'));
            self.bump();
        }
    }

    fn word(&mut self) {
        let start = self.at;
        while word_byte(self.peek(0)) {
            self.at += 1;
        }
        let text = self.source.get(start..self.at).unwrap_or_default();
        self.push(Token::Word(text));
    }
}

#[cfg(test)]
mod tests {
    use super::{Import, imports};

    fn paths(source: &str) -> Vec<String> {
        imports(source)
            .into_iter()
            .map(|(_, i)| match i {
                Import::Path(p) => p,
                Import::Computed => "?".to_owned(),
            })
            .collect()
    }

    #[test]
    fn every_form_of_import_is_read() {
        let source = r#"import a from "./a.mjs";
import { b as c } from './b.mjs'
import * as d from "./d.mjs";
import "./e.mjs";
export * from "./f.mjs";
export { g } from "./g.mjs";
const h = await import("./h.mjs");
const i = await import(/* why */ `./i.mjs`, { with: {} });
const j = `${await import("./j.mjs")}`;
import{k}from"./k.mjs"
"#;
        let want: Vec<String> = ["a", "b", "d", "e", "f", "g", "h", "i", "j", "k"]
            .iter()
            .map(|n| format!("./{n}.mjs"))
            .collect();
        assert_eq!(paths(source), want);
    }

    #[test]
    fn a_path_that_is_not_one_string_is_computed() {
        for source in [
            "import(name)",
            "import(`./${name}.mjs`)",
            "import(\"./\" + name)",
        ] {
            assert_eq!(paths(source), ["?"], "{source}");
        }
    }

    #[test]
    fn text_that_only_looks_like_an_import_is_not() {
        let source = r#"// import "../a.mjs"
/* export * from "../b.mjs" */
const c = 'import("../c.mjs")';
const d = `from "../d.mjs" ${1 + 1} import "../d.mjs"`;
const e = /import\("..\/e.mjs"\)|['"`]/g;
ctx.import("../f.mjs");
const g = import.meta.url;
const from = x.from("../g");
"#;
        assert_eq!(paths(source), Vec::<String>::new());
    }

    #[test]
    fn a_division_does_not_hide_what_follows() {
        let source = "const a = (1) / 2; const b = c / 3;\nimport(\"../x.mjs\") / 1";
        assert_eq!(imports(source), [(2, Import::Path("../x.mjs".to_owned()))]);
    }
}

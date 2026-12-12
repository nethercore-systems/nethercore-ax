use mlua::{Error, Result};

// Runtime globals alone cannot disable implicit table iteration or interpolation.
// ponytail: lexical subset for bundled fixtures; use Luau's AST before widening syntax.
pub fn check_source(source: &str) -> Result<()> {
    check_chunk(source, false)
}

// Reuse the Game lexer so comments and strings cannot be mistaken for imports.
pub(crate) fn check_chunk(source: &str, single_entry: bool) -> Result<()> {
    let unsupported = |form: &str| Error::runtime(format!("unsupported fixture syntax: {form}"));
    for mut line in source.lines() {
        if line.contains(['\r', '\0']) {
            return Err(unsupported("bare CR or NUL"));
        }
        while let Some(&c) = line.as_bytes().first() {
            if line.starts_with("--[") || line.starts_with("--!") {
                return Err(unsupported("block comment or directive"));
            }
            if line.starts_with("--") {
                break;
            }
            if matches!(c, b'\'' | b'"') {
                let Some(end) = line[1..].find(['\\', char::from(c)]) else {
                    return Err(unsupported("unterminated string"));
                };
                if line.as_bytes()[end + 1] != c {
                    return Err(unsupported("string escape"));
                }
                line = &line[end + 2..];
            } else if c.is_ascii_alphanumeric() || c == b'_' {
                let end = line
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(line.len());
                let word = &line[..end];
                if single_entry && matches!(word, "require" | "loadstring" | "loadfile" | "dofile")
                {
                    return Err(unsupported("imports and dynamic code"));
                }
                if matches!(word, "in" | "class")
                    || (c.is_ascii_digit() && !word.bytes().all(|b| b.is_ascii_digit()))
                {
                    return Err(unsupported(word));
                }
                line = &line[end..];
            } else if line.starts_with("[[")
                || line.starts_with("[=")
                || !b" \t\r+-*/=<>~.,;(){}[]".contains(&c)
            {
                return Err(unsupported(
                    &line[..line.chars().next().unwrap().len_utf8()],
                ));
            } else {
                line = &line[1..];
            }
        }
    }
    Ok(())
}

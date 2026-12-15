//! Splice only the requested value. toml_edit supplies key and value spans;
//! preserve comments, other tables and developer declarations byte for byte.
use toml_edit::Document;

pub(super) fn quote(text: &str) -> String {
    serde_json::to_string(text)
        .unwrap()
        .replace('\u{7f}', "\\u007f")
}

pub(super) fn replace(
    source: &str,
    id: &str,
    property: bool,
    key: &str,
    value: &str,
    axis: Option<usize>,
) -> Result<String, &'static str> {
    let doc = Document::parse(source).map_err(|_| "Invalid project")?;
    // Only an explicit table header or a literal brace starts a new scope.
    // Dotted tables contribute path components, not insertion points.
    let mut parent = doc.as_item();
    let mut scope = parent;
    let mut name = String::new();
    let mut missing = false;
    for part in ["scene", "records", id]
        .into_iter()
        .chain(property.then_some("properties"))
    {
        let Some(child) = parent.get(part) else {
            if part != "properties" {
                return Err("Unknown record");
            }
            name.push_str("properties.");
            missing = true;
            break;
        };
        parent = child;
        if child.as_table_like().ok_or("Expected table")?.is_dotted() {
            name += &format!("{}.", quote(part));
        } else {
            scope = child;
            name.clear();
        }
    }
    let mut result = source.to_owned();
    if let Some(item) = parent.get(key).filter(|_| !missing) {
        let mut span = item.span().ok_or("Missing value")?;
        if let Some(i) = axis {
            span = item
                .as_array()
                .and_then(|a| a.get(i - 1))
                .and_then(|v| v.span())
                .ok_or("Missing axis")?;
        }
        if !property && key == "mesh" && value.is_empty() {
            let table = parent.as_table_like().ok_or("Missing record")?;
            let leaf = table.key(key).ok_or("Missing mesh key")?;
            let start = leaf.span().ok_or("Missing mesh span")?.start;
            if scope.is_inline_table() {
                span.start = if table.is_dotted() {
                    // The decor belongs to the entire path, not just the leaf.
                    let pos = leaf
                        .leaf_decor()
                        .prefix()
                        .and_then(|p| p.span())
                        .map_or_else(
                            || source[..start].rfind(['{', ',', '\n']).map_or(0, |p| p + 1),
                            |p| p.end,
                        );
                    let path = toml_edit::Key::parse(&source[pos..leaf.span().unwrap().end])
                        .map_err(|_| "Cannot isolate inline mesh path")?;
                    if path.len() < 2 || path[path.len() - 2].get() != id {
                        return Err("Cannot isolate inline mesh path");
                    }
                    pos
                } else {
                    start
                };
                let after = source[span.end..].trim_start();
                if after.starts_with(',') {
                    span.end = source.len() - after.len() + 1;
                } else {
                    span.start = source[..span.start]
                        .trim_end()
                        .strip_suffix(',')
                        .ok_or("Cannot detach mesh across comments")?
                        .len();
                }
            } else {
                span.start = source[..start].rfind('\n').map_or(0, |i| i + 1);
            }
        }
        result.replace_range(span, value);
        return Ok(result);
    }
    name += &quote(key);
    if let Some(inline) = scope.as_inline_table() {
        let pos = inline.span().ok_or("Missing inline table")?.start + 1;
        result.insert_str(
            pos,
            &format!(
                "{name} = {value}{}",
                if inline.is_empty() { "" } else { ", " }
            ),
        );
    } else {
        let pos = if std::ptr::eq(scope, doc.as_item()) {
            0
        } else {
            let start = scope.span().ok_or("Missing table header")?.start;
            if !source[start..].starts_with('[') {
                return Err("Missing table header");
            }
            source[start..]
                .find('\n')
                .map_or(source.len(), |i| start + i + 1)
        };
        let nl = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let prefix = if pos > 0 && !source[..pos].ends_with('\n') {
            nl
        } else {
            ""
        };
        result.insert_str(pos, &format!("{prefix}{name} = {value}{nl}"));
    }
    Ok(result)
}

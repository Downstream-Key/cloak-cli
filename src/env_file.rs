//! Reads `.env` files by the same rules as Cloak's website and the dotenv package.

use regex::Regex;

const LINE: &str = r#"(?m)^\s*(?:export\s+)?([A-Za-z0-9_.-]+)(?:\s*=\s*?|:\s+?)(\s*'(?:\\'|[^'])*'|\s*"(?:\\"|[^"])*"|\s*`(?:\\`|[^`])*`|[^#\r\n]+)?\s*(?:#.*)?$"#;

/// The names and values. When a name is there twice, the last one counts.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let line = Regex::new(LINE).expect("the pattern is valid");
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut values: Vec<(String, String)> = Vec::new();
    for found in line.captures_iter(&text) {
        let name = found[1].to_owned();
        let raw = found.get(2).map_or("", |m| m.as_str()).trim();
        let mut value = unquote(raw).to_owned();
        if raw.starts_with('"') {
            value = value.replace("\\n", "\n").replace("\\r", "\r");
        }
        match values.iter_mut().find(|(known, _)| *known == name) {
            Some(known) => known.1 = value,
            None => values.push((name, value)),
        }
    }
    values
}

fn unquote(raw: &str) -> &str {
    for quote in ['\'', '"', '`'] {
        if let Some(inside) = raw
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inside;
        }
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::parse;

    fn check(text: &str, expected: &[(&str, &str)]) {
        let expected: Vec<_> = expected
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        assert_eq!(parse(text), expected);
    }

    // The same cases as apps/web/lib/secrets.test.ts on the website's side.
    #[test]
    fn reads_what_people_put_in_env_files() {
        check(
            &[
                "# a comment",
                "PLAIN=value",
                "export EXPORTED=yes",
                "  SPACED = around  ",
                "EMPTY=",
                "URL=postgres://u:p@host:5432/db?a=b=c",
                "NOTE=kept # dropped",
                "HASH=\"a # b\"",
                "SINGLE='a \\n b'",
                "DOUBLE=\"a\\nb\"",
                "TWICE=one",
                "TWICE=two",
                "not a line",
            ]
            .join("\r\n"),
            &[
                ("PLAIN", "value"),
                ("EXPORTED", "yes"),
                ("SPACED", "around"),
                ("EMPTY", ""),
                ("URL", "postgres://u:p@host:5432/db?a=b=c"),
                ("NOTE", "kept"),
                ("HASH", "a # b"),
                ("SINGLE", "a \\n b"),
                ("DOUBLE", "a\nb"),
                ("TWICE", "two"),
            ],
        );
    }

    #[test]
    fn keeps_the_lines_of_a_quoted_key_together() {
        let key = "-----BEGIN KEY-----\nabc=\n-----END KEY-----";
        check(
            &format!("KEY=\"{key}\"\nNEXT=1"),
            &[("KEY", key), ("NEXT", "1")],
        );
    }

    #[test]
    fn finds_nothing_in_nothing() {
        check("", &[]);
        check("\"", &[]);
        check("QUOTE=\"", &[("QUOTE", "\"")]);
    }
}

//! Process command line and environment block construction (portable, unit-tested everywhere).
use std::collections::BTreeMap;

/// One argument quoted per the MSVC `CommandLineToArgvW` rules.
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '\x0b', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for c in a.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                out.push(c);
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

pub fn command_line(program: &str, args: &[String]) -> String {
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(quote_arg)
        .collect::<Vec<_>>()
        .join(" ")
}

/// `base` overlaid with `over` (names compare case-insensitively, `over` wins and keeps its
/// spelling), sorted case-insensitively as `CreateProcess` expects, UTF-16, double-NUL terminated.
pub fn env_block(
    base: impl IntoIterator<Item = (String, String)>,
    over: &BTreeMap<String, String>,
) -> Vec<u16> {
    let mut map: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (k, v) in base
        .into_iter()
        .chain(over.iter().map(|(k, v)| (k.clone(), v.clone())))
    {
        map.insert(k.to_uppercase(), (k, v));
    }
    let mut out: Vec<u16> = vec![];
    for (k, v) in map.values() {
        out.extend(format!("{k}={v}").encode_utf16());
        out.push(0);
    }
    if out.is_empty() {
        out.push(0); // an empty block still needs two NULs
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_rules() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(
            quote_arg(r"C:\Program Files\x\"),
            r#""C:\Program Files\x\\""#
        );
        assert_eq!(quote_arg(r"C:\nospace\"), r"C:\nospace\");
        assert_eq!(quote_arg(r#"a\"b c"#), r#""a\\\"b c""#);
    }

    #[test]
    fn command_line_joins() {
        let args = vec!["--port=1".to_string(), "a b".to_string()];
        assert_eq!(
            command_line(r"C:\Program Files\e.exe", &args),
            r#""C:\Program Files\e.exe" --port=1 "a b""#
        );
    }

    #[test]
    fn env_merge_sort_and_terminate() {
        let base = vec![
            ("Path".to_string(), "C:\\w".to_string()),
            ("SystemRoot".into(), "C:\\Windows".into()),
        ];
        let over: BTreeMap<_, _> = [
            ("PATH".to_string(), "X".to_string()),
            ("A".into(), "1".into()),
        ]
        .into();
        let s = String::from_utf16(&env_block(base, &over)).unwrap();
        assert_eq!(s, "A=1\0PATH=X\0SystemRoot=C:\\Windows\0\0");
    }

    #[test]
    fn empty_env_block_has_two_nuls() {
        assert_eq!(env_block(vec![], &BTreeMap::new()), [0, 0]);
    }
}

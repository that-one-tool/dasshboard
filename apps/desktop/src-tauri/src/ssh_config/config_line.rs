//! What one line of the config says: keyword and value, without comment and
//! quotes, and the tokens a value may hold.

/// Split an SSH-config line into `(keyword_lowercased, value)`. Keywords are
/// case-insensitive and the separator may be whitespace or `=` (both
/// `Port 22` and `Port=22` are valid), optionally with surrounding spaces.
/// A trailing comment is dropped. Returns `None` for a blank or comment (`#`)
/// line.
pub(super) fn split_keyword(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    // Keyword ends at the first whitespace or '='; the value is the remainder
    // with a single leading '=' (and surrounding whitespace) stripped.
    let split_at = trimmed.find(|c: char| c.is_whitespace() || c == '=')?;
    let keyword = trimmed[..split_at].to_ascii_lowercase();
    let rest = trimmed[split_at..].trim_start();
    let value = rest.strip_prefix('=').unwrap_or(rest).trim();
    Some((keyword, unquote(strip_comment(value)).to_string()))
}

/// The value up to a `#` that starts a token outside quotes.
fn strip_comment(value: &str) -> &str {
    let mut open_quote = None;
    let mut previous = ' ';
    for (index, character) in value.char_indices() {
        if starts_comment(previous, character, open_quote) {
            return value[..index].trim_end();
        }
        open_quote = track_quote(open_quote, character);
        previous = character;
    }
    value
}

fn starts_comment(previous: char, character: char, open_quote: Option<char>) -> bool {
    (character, open_quote) == ('#', None) && previous.is_whitespace()
}

/// The quote still open after `character`.
fn track_quote(open_quote: Option<char>, character: char) -> Option<char> {
    match open_quote {
        None => matches!(character, '"' | '\'').then_some(character),
        Some(quote) => (quote != character).then_some(quote),
    }
}

/// `%h` in a `HostName` is the alias, `%%` a percent sign; other sequences stay.
pub(super) fn expand_host_name(value: &str, alias: &str) -> String {
    let parts: Vec<String> = value
        .split("%%")
        .map(|part| part.replace("%h", alias))
        .collect();
    parts.join("%")
}

/// Strip one layer of matching surrounding quotes from an SSH-config value
/// (`"my host"` → `my host`). Values without quotes pass through untouched.
fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if value.len() >= 2
        && ((bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\''))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Auth;
    use crate::ssh_config::export_ssh_config_impl;
    use crate::ssh_config::jump_spec::JumpSpec;
    use crate::ssh_config::parse::{parse_hosts, ParsedHost};
    use crate::ssh_config::test_support::*;

    fn value_of(line: &str) -> String {
        split_keyword(line).expect(line).1
    }

    fn only_host(config: &str) -> ParsedHost {
        let mut hosts = parse_hosts(config);
        assert_eq!(hosts.len(), 1, "{config:?}");
        hosts.remove(0)
    }

    #[test]
    fn a_hash_starting_a_token_begins_a_comment() {
        for (line, expected) in [
            ("HostName 10.0.0.1 # main", "10.0.0.1"),
            ("HostName 10.0.0.1\t# main", "10.0.0.1"),
            ("Port=22 # x", "22"),
            ("HostName # nothing", ""),
            ("HostName=#nothing", ""),
            ("IdentityFile \"~/my # key\" # note", "~/my # key"),
            ("IdentityFile '~/my # key' # note", "~/my # key"),
        ] {
            assert_eq!(value_of(line), expected, "{line:?}");
        }
    }

    #[test]
    fn a_hash_inside_a_token_or_quotes_is_part_of_the_value() {
        for (line, expected) in [
            ("User a#b", "a#b"),
            ("User \"my # host\"", "my # host"),
            ("User \"never # closed", "\"never # closed"),
        ] {
            assert_eq!(value_of(line), expected, "{line:?}");
        }
    }

    #[test]
    fn a_comment_on_a_host_line_names_no_device() {
        let host = only_host("Host web db # prod\n");
        assert_eq!(host.aliases, ["web", "db"]);
        assert!(parse_hosts("Host * # defaults\n").is_empty());
    }

    #[test]
    fn a_host_name_that_is_only_a_comment_leaves_the_alias_as_address() {
        assert_eq!(only_host("Host a\n  HostName # nothing\n").host_name, None);
    }

    #[test]
    fn a_commented_proxy_jump_links_to_the_named_host() {
        let host = only_host("Host a\n  ProxyJump bastion # via\n");
        assert_eq!(host.jump, hop("bastion", None, None));
    }

    #[test]
    fn ignores_one_byte_order_mark_at_the_start_of_the_file() {
        for config in [
            "\u{feff}Host a\n",
            "\u{feff}# saved by an editor\nHost a\n",
            "\u{feff}Host *\n  ProxyJump b\nHost a\n",
        ] {
            assert_eq!(only_host(config).name, "a", "{config:?}");
        }
        let marked_defaults = only_host("\u{feff}Host *\n  ProxyJump b\nHost a\n");
        assert_eq!(marked_defaults.jump, hop("b", None, None));
    }

    #[test]
    fn a_byte_order_mark_inside_the_file_is_left_alone() {
        let host = only_host("Host a\n  User x\u{feff}y\n");
        assert_eq!(host.user.as_deref(), Some("x\u{feff}y"));
        assert!(parse_hosts("\u{feff}\u{feff}Host a\n").is_empty());
    }

    #[test]
    fn a_host_name_expands_the_alias_and_percent_tokens() {
        for (value, expected) in [
            ("%h.corp", "web.corp"),
            ("%h-%h", "web-web"),
            ("%%h", "%h"),
            ("%%%h", "%web"),
            ("%d", "%d"),
            ("50%", "50%"),
        ] {
            let host = only_host(&format!("Host web www\n  HostName {value}\n"));
            assert_eq!(host.host_name.as_deref(), Some(expected), "{value}");
        }
    }

    #[test]
    fn a_match_block_sees_the_expanded_host_name() {
        let host = only_host("Host db\n  HostName %h.corp\nMatch host db.corp\n  ProxyJump b\n");
        assert_eq!(host.jump, JumpSpec::Unsupported);
    }

    #[test]
    fn values_the_exporter_quotes_read_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(dir.path());
        for (id, user, key_path) in [("a", "me #1", "/keys/my #key"), ("b", "#me", "#key")] {
            let auth = Auth::Key {
                key_path: key_path.to_string(),
            };
            let connection = ssh_conn("h.example", 22, user, auth, None, false);
            let device = ssh_device(id, id, connection);
            state.device_store.upsert(device).unwrap();
        }
        let file = dir.path().join("config");
        export_ssh_config_impl(&state, &file).unwrap();
        let hosts = parse_hosts(&std::fs::read_to_string(file).unwrap());
        let read_back: Vec<_> = hosts
            .iter()
            .map(|host| (host.user.as_deref(), host.identity_file.as_deref()))
            .collect();
        assert_eq!(
            read_back,
            [
                (Some("me #1"), Some("/keys/my #key")),
                (Some("#me"), Some("#key"))
            ]
        );
    }
}

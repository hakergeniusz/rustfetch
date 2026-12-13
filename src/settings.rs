//! Desktop settings reads, ported from fastfetch's
//! common/impl/settings.c ffSettingsGetGnome (GSettings first, then the
//! dconf client). Upstream links libgio/libdconf; this port shells out
//! to the gsettings/dconf tools instead, which are present wherever
//! those libraries would be, and degrades to None when they are absent.

/// Splits fastfetch's "schema-id" or "schema-id:object-path" form.
fn split_schema(schema_with_path: &str) -> (&str, Option<&str>) {
    match schema_with_path.split_once(':') {
        Some((schema, path)) => (schema, Some(path)),
        None => (schema_with_path, None),
    }
}

/// Run a settings tool and return its stdout; None when the tool is
/// missing or exits non-zero.
fn run_tool(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// Parse one GVariant text value of the string/bool/int32 kinds (the
/// only types variant_string in the dlopen version handled).
fn parse_variant_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text == "true" || text == "false" {
        return Some(text.to_string());
    }
    if let Ok(int) = text.parse::<i32>() {
        return Some(int.to_string());
    }
    let bytes = text.as_bytes();
    let quote = bytes[0];
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let mut out = String::new();
    let mut chars = text[1..].chars();
    loop {
        let ch = chars.next()?;
        if ch as u32 == u32::from(quote) {
            // Must be the end of the value (allowing trailing space,
            // already trimmed).
            return if chars.as_str().trim().is_empty() { Some(out) } else { None };
        }
        if ch == '\\' {
            let esc = chars.next()?;
            out.push(match esc {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
        } else {
            out.push(ch);
        }
    }
}

/// ffSettingsGetGSettings via the gsettings tool: the effective value
/// (which already falls back to the schema default when unset).
fn get_gsettings(schema_with_path: &str, key: &str) -> Option<String> {
    let (schema_name, path) = split_schema(schema_with_path);
    let schema_arg = match path {
        Some(path) if path.ends_with('/') => format!("{schema_name}:{path}"),
        Some(path) => format!("{schema_name}:{path}/"),
        None => schema_name.to_string(),
    };
    let output = run_tool("gsettings", &["get", &schema_arg, key])?;
    parse_variant_text(&output)
}

/// ffSettingsGetDConf via the dconf tool: the merged user value; empty
/// output means unset (the schema-default fallback is covered by the
/// gsettings path above).
fn get_dconf(schema_with_path: &str, key: &str) -> Option<String> {
    let (schema_name, path) = split_schema(schema_with_path);
    let dconf_key = match path {
        Some(path) => format!("{path}{key}"),
        None => format!("/{}/{}", schema_name.replace('.', "/"), key),
    };
    let output = run_tool("dconf", &["read", &dconf_key])?;
    parse_variant_text(&output)
}

/// Every key of a (non-relocatable) schema via one list-recursively
/// spawn, which costs about the same as a single get. Empty when the
/// tool or schema is unavailable; callers fall back to per-key reads.
pub fn get_all(schema: &str) -> Vec<(String, String)> {
    let Some(output) = run_tool("gsettings", &["list-recursively", schema]) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for line in output.lines() {
        // Lines are "schema key value" with the value the rest of the line.
        let mut tokens = line.split_whitespace();
        let _schema = tokens.next();
        let Some(key) = tokens.next() else {
            continue;
        };
        let trimmed = line.trim_start();
        let after_schema = trimmed.strip_prefix(_schema.unwrap_or("")).unwrap_or("").trim_start();
        let value_text = after_schema.strip_prefix(key).unwrap_or("").trim();
        if let Some(value) = parse_variant_text(value_text) {
            result.push((key.to_string(), value));
        }
    }
    result
}

/// ffSettingsGetGnome: GSettings when available, dconf otherwise.
pub fn get(schema_with_path: &str, key: &str) -> Option<String> {
    get_gsettings(schema_with_path, key).or_else(|| get_dconf(schema_with_path, key))
}

#[cfg(test)]
mod tests {
    use super::{parse_variant_text, split_schema};

    #[test]
    fn split_schema_takes_the_first_colon() {
        assert_eq!(
            split_schema("org.gnome.desktop.interface"),
            ("org.gnome.desktop.interface", None)
        );
        assert_eq!(
            split_schema(
                "org.gnome.Terminal.Legacy.Profile:/org/gnome/terminal/legacy/profiles:/:uuid/"
            ),
            (
                "org.gnome.Terminal.Legacy.Profile",
                Some("/org/gnome/terminal/legacy/profiles:/:uuid/")
            )
        );
    }

    #[test]
    fn parses_variant_text_scalars() {
        let cases: &[(&str, Option<&str>)] = &[
            ("'Ubuntu'", Some("Ubuntu")),
            ("'it\\'s'", Some("it's")),
            ("\"Adwaita\"", Some("Adwaita")),
            ("true", Some("true")),
            ("false", Some("false")),
            ("42", Some("42")),
            ("-7", Some("-7")),
            ("['a', 'b']", None),
            ("", None),
            ("uint32 3", None),
            ("'unterminated", None),
        ];
        for (input, expected) in cases {
            assert_eq!(parse_variant_text(input).as_deref(), *expected, "input: {input:?}");
        }
    }
}

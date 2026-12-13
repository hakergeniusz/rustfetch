//! D-Bus reads via the gdbus tool, ported from fastfetch's
//! common/impl/dbus.c (which dlopens libdbus). Replies are parsed from
//! gdbus's GVariant text output and re-rendered in exactly the format
//! the dlopen version produced (unannotated g_variant_print style), so
//! the parsers in media/bluetooth/display keep working unchanged.
//! When gdbus is missing, every entry point fails like a missing libdbus.

pub const DBUS_BUS_SESSION: std::ffi::c_int = 0;
pub const DBUS_BUS_SYSTEM: std::ffi::c_int = 1;

/// Upstream's per-call processing timeout (ms), rounded up to gdbus's
/// whole-second --timeout.
const GDBUS_TIMEOUT_SECS: &str = "3";

/// One parsed GVariant value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Str(String),
    Bool(bool),
    Byte(u8),
    Int(i64),
    UInt(u64),
    Double(f64),
    Array(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    Tuple(Vec<Value>),
    Variant(Box<Value>),
}


impl Value {
    fn unwrapped(&self) -> &Value {
        match self {
            Value::Variant(inner) => inner.unwrapped(),
            other => other,
        }
    }

    pub(crate) fn as_uint(&self) -> Option<u64> {
        match self.unwrapped() {
            Value::UInt(u) => Some(*u),
            Value::Int(i) => u64::try_from(*i).ok(),
            Value::Byte(b) => Some(u64::from(*b)),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self.unwrapped() {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self.unwrapped() {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn as_str_array(&self) -> Option<Vec<String>> {
        match self.unwrapped() {
            Value::Array(items) => items
                .iter()
                .map(|item| match item {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }

    pub(crate) fn as_dict(&self) -> Option<&Vec<(Value, Value)>> {
        match self.unwrapped() {
            Value::Dict(entries) => Some(entries),
            _ => None,
        }
    }
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, wanted: char) -> Option<()> {
        self.skip_ws();
        if self.bump() == Some(wanted) { Some(()) } else { None }
    }

    /// A quoted string with GVariant escapes (single or double quotes).
    fn parse_quoted(&mut self) -> Option<String> {
        let quote = self.bump()?;
        let mut out = String::new();
        loop {
            let ch = self.bump()?;
            if ch == quote {
                return Some(out);
            }
            if ch == '\\' {
                let esc = self.bump()?;
                match esc {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let hex = self.text.get(self.pos..self.pos + 4)?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        self.pos += 4;
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    },
                    other => out.push(other),
                }
            } else {
                out.push(ch);
            }
        }
    }

    /// Skip a GVariant type annotation: @type followed by whitespace.
    fn skip_annotation(&mut self) {
        if self.peek() != Some('@') {
            return;
        }
        self.pos += 1;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || "{}()[]*,".contains(c)) {
            self.pos += 1;
        }
        self.skip_ws();
    }

    fn parse_value(&mut self) -> Option<Value> {
        self.skip_ws();
        self.skip_annotation();
        self.skip_ws();
        // Bare type keywords gdbus prints before some atoms (uint32 5,
        // byte 0x12, boolean true).
        for (word, kind) in [
            ("uint16", 2u8),
            ("int16", 3),
            ("uint32", 4),
            ("int32", 5),
            ("uint64", 6),
            ("int64", 7),
            ("double", 8),
            ("boolean", 9),
            ("byte", 10),
            ("string", 11),
            ("objectpath", 12),
            ("objpath", 12),
            ("signature", 11),
        ] {
            if self.text[self.pos..].starts_with(word)
                && self.text[self.pos + word.len()..].starts_with(|c: char| c.is_whitespace())
            {
                self.pos += word.len();
                self.skip_ws();
                return self.parse_atom_as(kind);
            }
        }
        match self.peek()? {
            '\'' | '"' => Some(Value::Str(self.parse_quoted()?)),
            '<' => {
                self.pos += 1;
                let inner = self.parse_value()?;
                self.expect('>')?;
                Some(Value::Variant(Box::new(inner)))
            },
            '[' => {
                self.pos += 1;
                Some(Value::Array(self.parse_list(']')?))
            },
            '{' => {
                self.pos += 1;
                self.parse_dict()
            },
            '(' => {
                self.pos += 1;
                Some(Value::Tuple(self.parse_list(')')?))
            },
            't' if self.text[self.pos..].starts_with("true") => {
                self.pos += 4;
                Some(Value::Bool(true))
            },
            'f' if self.text[self.pos..].starts_with("false") => {
                self.pos += 5;
                Some(Value::Bool(false))
            },
            _ => self.parse_number(),
        }
    }

    fn parse_atom_as(&mut self, kind: u8) -> Option<Value> {
        match kind {
            11 | 12 => match self.parse_value()? {
                Value::Str(text) => Some(Value::Str(text)),
                other => Some(other),
            },
            9 => match self.parse_value() {
                Some(Value::Bool(b)) => Some(Value::Bool(b)),
                _ => None,
            },
            10 => {
                // byte: decimal or 0x hex.
                self.skip_ws();
                let start = self.pos;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '-') {
                    self.pos += 1;
                }
                let token = &self.text[start..self.pos];
                let value = token
                    .strip_prefix("0x")
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                    .or_else(|| token.parse::<u8>().ok())?;
                Some(Value::Byte(value))
            },
            8 => match self.parse_number()? {
                Value::Int(i) => Some(Value::Double(i as f64)),
                Value::UInt(u) => Some(Value::Double(u as f64)),
                other => Some(other),
            },
            2 | 4 | 6 => match self.parse_number()? {
                Value::Int(i) => u64::try_from(i).ok().map(Value::UInt),
                other => Some(other),
            },
            _ => self.parse_number(),
        }
    }

    fn parse_number(&mut self) -> Option<Value> {
        self.skip_ws();
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-')) {
            self.pos += 1;
        }
        let token = &self.text[start..self.pos];
        if token.is_empty() {
            return None;
        }
        if token.contains('.') || token.contains('e') || token.contains('E') {
            token.parse::<f64>().ok().map(Value::Double)
        } else if let Ok(u) = token.parse::<u64>() {
            Some(Value::UInt(u))
        } else {
            token.parse::<i64>().ok().map(Value::Int)
        }
    }

    /// Comma-separated values up to (and consuming) the terminator.
    fn parse_list(&mut self, terminator: char) -> Option<Vec<Value>> {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(terminator) {
                self.pos += 1;
                return Some(items);
            }
            self.peek()?;
            items.push(self.parse_value()?);
            self.skip_ws();
            if self.peek() == Some(',') {
                self.pos += 1;
            }
        }
    }

    fn parse_dict(&mut self) -> Option<Value> {
        let mut entries = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some('}') {
                self.pos += 1;
                return Some(Value::Dict(entries));
            }
            self.peek()?;
            let key = self.parse_value()?;
            self.expect(':')?;
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            if self.peek() == Some(',') {
                self.pos += 1;
            }
        }
    }

    /// The gdbus reply tuple: parenthesized out-args, trailing comma ok.
    fn parse_reply_tuple(&mut self) -> Option<Vec<Value>> {
        self.skip_ws();
        self.expect('(')?;
        self.parse_list(')')
    }
}

/// Render a value the way the dlopen version did (unannotated
/// g_variant_print): strings single-quoted, variants in <>, dicts in {},
/// arrays in [], tuples in (), joined with ", ".
fn render_value(value: &Value, out: &mut String) {
    match value {
        Value::Str(s) => {
            out.push('\u{27}');
            for c in s.chars() {
                if c == '\u{27}' || c == '\\' {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push('\u{27}');
        },
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Byte(b) => out.push_str(&b.to_string()),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::UInt(u) => out.push_str(&u.to_string()),
        Value::Double(d) => {
            let text = d.to_string();
            out.push_str(&text);
            if !text.contains('.') && !text.contains('e') {
                out.push_str(".0");
            }
        },
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                render_value(item, out);
            }
            out.push(']');
        },
        Value::Dict(entries) => {
            out.push('{');
            for (i, (key, val)) in entries.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                render_value(key, out);
                out.push_str(": ");
                render_value(val, out);
            }
            out.push('}');
        },
        Value::Tuple(items) => {
            out.push('(');
            for (i, item) in items.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                render_value(item, out);
            }
            out.push(')');
        },
        Value::Variant(inner) => {
            out.push('<');
            render_value(inner, out);
            out.push('>');
        },
    }
}

fn render(value: &Value) -> String {
    let mut out = String::new();
    render_value(value, &mut out);
    out
}

/// ffDBusGetString semantics on a parsed value: strings (empty is None),
/// bytes as chars, variants unwrapped, byte arrays joined as chars and
/// string arrays joined with ", ".
fn get_string_from_value(value: &Value) -> Option<String> {
    match value {
        Value::Str(s) => (!s.is_empty()).then(|| s.clone()),
        Value::Byte(b) => Some((*b as char).to_string()),
        Value::Variant(inner) => get_string_from_value(inner),
        Value::Array(items) => {
            let mut bytes = String::new();
            let mut values: Vec<String> = Vec::new();
            for item in items {
                if let Value::Byte(b) = item {
                    bytes.push(*b as char);
                } else if let Some(text) = get_string_from_value(item) {
                    values.push(text);
                }
            }
            if !bytes.is_empty() {
                Some(bytes)
            } else if values.is_empty() {
                None
            } else {
                Some(values.join(", "))
            }
        },
        _ => None,
    }
}

/// Quote a string as a GVariant single-quoted argument for gdbus.
fn gvariant_arg(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\u{27}');
    for c in text.chars() {
        if c == '\u{27}' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('\u{27}');
    out
}

/// One gdbus call; stdout text on success, None on any failure.
fn gdbus_call(bus: std::ffi::c_int, dest: &str, path: &str, method: &str, args: &[String]) -> Option<String> {
    let bus_flag = if bus == DBUS_BUS_SYSTEM { "--system" } else { "--session" };
    let output = std::process::Command::new("gdbus")
        .args([
            "call",
            "--timeout",
            GDBUS_TIMEOUT_SECS,
            bus_flag,
            "--dest",
            dest,
            "--object-path",
            path,
            "--method",
            method,
        ])
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// ffDBusLoadData: library load and bus connection checks, returning
/// upstream's error strings; callers pass DBUS_BUS_SESSION or _SYSTEM.
pub fn load(bus: std::ffi::c_int) -> Result<(), &'static str> {
    // gdbus missing means the loading step failed; a failed call to the
    // daemon itself means there is no bus to talk to.
    match std::process::Command::new("gdbus").arg("--version").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() {
        Ok(_) => {},
        Err(_) => return Err("Failed to load DBus library"),
    }
    match gdbus_call(bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus.ListNames", &[]) {
        Some(_) => Ok(()),
        None => Err("Failed to connect to DBus"),
    }
}

/// org.freedesktop.DBus.Properties.Get returning a string-ish value.
pub fn get_property_string(
    dest: &str,
    path: &str,
    interface: &str,
    property: &str,
) -> Option<String> {
    get_property_string_on_bus(DBUS_BUS_SESSION, dest, path, interface, property)
}

/// Same on an explicit bus; login managers live on the system bus.
pub fn get_property_string_on_bus(
    bus: std::ffi::c_int,
    dest: &str,
    path: &str,
    interface: &str,
    property: &str,
) -> Option<String> {
    let text = gdbus_call(
        bus,
        dest,
        path,
        "org.freedesktop.DBus.Properties.Get",
        &[gvariant_arg(interface), gvariant_arg(property)],
    )?;
    let mut parser = Parser::new(&text);
    let args = parser.parse_reply_tuple()?;
    let first = args.first()?;
    get_string_from_value(first)
}

/// org.freedesktop.DBus.Properties.GetAll on the session bus: every
/// property of one interface, each value rendered gdbus-like with the
/// outer variant unwrapped.
pub fn get_all_properties(
    dest: &str,
    path: &str,
    interface: &str,
) -> Option<Vec<(String, String)>> {
    get_all_properties_on_bus(DBUS_BUS_SESSION, dest, path, interface)
}

/// Same on an explicit bus (1 = the system bus, used by bluetoothradio).
pub fn get_all_properties_on_bus(
    bus: std::ffi::c_int,
    dest: &str,
    path: &str,
    interface: &str,
) -> Option<Vec<(String, String)>> {
    let text = gdbus_call(
        bus,
        dest,
        path,
        "org.freedesktop.DBus.Properties.GetAll",
        &[gvariant_arg(interface)],
    )?;
    let mut parser = Parser::new(&text);
    let args = parser.parse_reply_tuple()?;
    let Value::Dict(entries) = args.first()? else {
        return None;
    };
    let mut props: Vec<(String, String)> = Vec::new();
    for (key, value) in entries {
        let unwrapped = match value {
            Value::Variant(inner) => (**inner).clone(),
            other => other.clone(),
        };
        props.push((render(key), render(&unwrapped)));
    }
    (!props.is_empty()).then_some(props)
}

/// Calls a zero-argument method on the session bus and returns its reply
/// rendered as gdbus-like text, for parsers written against gdbus call
/// output.
pub fn call_method_printed(
    dest: &str,
    path: &str,
    interface: &str,
    method: &str,
) -> Option<String> {
    call_method_printed_on_bus(DBUS_BUS_SESSION, dest, path, interface, method)
}

/// Same on an explicit bus (1 = the system bus, used by bluetooth).
pub fn call_method_printed_on_bus(
    bus: std::ffi::c_int,
    dest: &str,
    path: &str,
    interface: &str,
    method: &str,
) -> Option<String> {
    let full_method = format!("{interface}.{method}");
    let text = gdbus_call(bus, dest, path, &full_method, &[])?;
    let mut parser = Parser::new(&text);
    let args = parser.parse_reply_tuple()?;
    if args.is_empty() {
        return None;
    }
    let parts: Vec<String> = args.iter().map(render).collect();
    Some(format!("({})", parts.join(", ")))
}


/// One Properties.Get reply value (still variant-wrapped), for callers
/// that need typed values rather than rendered text.
pub(crate) fn get_property_value_on_bus(
    bus: std::ffi::c_int,
    dest: &str,
    path: &str,
    interface: &str,
    property: &str,
) -> Option<Value> {
    let text = gdbus_call(
        bus,
        dest,
        path,
        "org.freedesktop.DBus.Properties.Get",
        &[gvariant_arg(interface), gvariant_arg(property)],
    )?;
    let mut parser = Parser::new(&text);
    parser.parse_reply_tuple()?.into_iter().next()
}

/// A method call returning typed reply values (still variant-wrapped
/// where the signature wraps them).
pub(crate) fn call_method_values_on_bus(
    bus: std::ffi::c_int,
    dest: &str,
    path: &str,
    interface: &str,
    method: &str,
    args: &[&str],
) -> Option<Vec<Value>> {
    let full_method = format!("{interface}.{method}");
    let owned: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let text = gdbus_call(bus, dest, path, &full_method, &owned)?;
    Parser::new(&text).parse_reply_tuple()
}

/// Whether the bus currently has an owner for `name`.
pub(crate) fn name_has_owner(bus: std::ffi::c_int, name: &str) -> bool {
    call_method_values_on_bus(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        &[gvariant_arg(name).as_str()],
    )
    .and_then(|values| values.first().and_then(|v| v.as_bool()))
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{Parser, Value, get_string_from_value, render};

    #[test]
    fn parses_gdbus_reply_shapes() {
        // Properties.GetAll reply for org.freedesktop.DBus on this host.
        let text = "({'Features': <@as []>, 'Interfaces': <['org.freedesktop.DBus.Monitoring']>},)";
        let mut parser = Parser::new(text);
        let args = parser.parse_reply_tuple().unwrap_or_else(|| panic!("tuple parse"));
        assert_eq!(args.len(), 1);
        let Value::Dict(entries) = &args[0] else {
            panic!("expected dict");
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(render(&entries[0].0), "'Features'");
        assert_eq!(render(&entries[0].1), "<[]>");
        assert_eq!(render(&entries[1].0), "'Interfaces'");
    }


    #[test]
    fn renders_like_the_dlopen_version() {
        let value = Value::Variant(Box::new(Value::Str("it's".to_string())));
        assert_eq!(render(&value), "<'it\\'s'>");
        let array = Value::Array(vec![Value::Str("a".into()), Value::UInt(3)]);
        assert_eq!(render(&array), "['a', 3]");
        let tuples = Value::Tuple(vec![Value::Str("x".into()), Value::Double(1.0)]);
        assert_eq!(render(&tuples), "('x', 1.0)");
    }

    #[test]
    fn get_string_unwraps_variants_and_arrays() {
        let variant = Value::Variant(Box::new(Value::Str("Playing".into())));
        assert_eq!(get_string_from_value(&variant).as_deref(), Some("Playing"));
        let bytes = Value::Array(vec![Value::Byte(b'a'), Value::Byte(b'b')]);
        assert_eq!(get_string_from_value(&bytes).as_deref(), Some("ab"));
        assert_eq!(get_string_from_value(&Value::Str(String::new())), None);
    }
}

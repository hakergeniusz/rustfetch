//! Desktop settings reads, ported from fastfetch's
//! common/impl/settings.c ffSettingsGetGnome (GSettings first, then the
//! dconf client).
//!
//! Fast path: dlopened libgio-2.0 read in-process (the one quarantined
//! unsafe module in the crate; see the allow attribute in main.rs).
//! Fallbacks when libgio is unavailable: the gsettings and dconf tools
//! via subprocess, which are present wherever those libraries would be.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::OnceLock;

type GVariant = c_void;
type GSettingsSchema = c_void;
type GSettingsSchemaSource = c_void;
type GSettings = c_void;

const RTLD_FLAGS: c_int = libc::RTLD_LAZY | libc::RTLD_LOCAL;

/// dlsym a symbol, returning null when missing.
unsafe fn sym(handle: *mut c_void, name: &str) -> *mut c_void {
    match CString::new(name) {
        Ok(name) => unsafe { libc::dlsym(handle, name.as_ptr()) },
        Err(_) => std::ptr::null_mut(),
    }
}

/// dlopen the first soname that exists; null when none do.
unsafe fn lib(names: &[&str]) -> *mut c_void {
    for name in names {
        if let Ok(cname) = CString::new(*name) {
            let handle = unsafe { libc::dlopen(cname.as_ptr(), RTLD_FLAGS) };
            if !handle.is_null() {
                return handle;
            }
        }
    }
    std::ptr::null_mut()
}

/// GVariant accessors from libgio (via its glib dependency).
struct VariantFns {
    type_string: TypeStringFn,
    dup_string: DupStringFn,
    get_boolean: GetBooleanFn,
    get_int32: GetInt32Fn,
    unref: UnrefFn,
    free: FreeFn,
}

type TypeStringFn = unsafe extern "C" fn(*mut GVariant) -> *const c_char;
type DupStringFn = unsafe extern "C" fn(*mut GVariant, *mut usize) -> *mut c_char;
type GetBooleanFn = unsafe extern "C" fn(*mut GVariant) -> c_int;
type GetInt32Fn = unsafe extern "C" fn(*mut GVariant) -> i32;
type UnrefFn = unsafe extern "C" fn(*mut GVariant);
type FreeFn = unsafe extern "C" fn(*mut c_void);

type LookupFn =
    unsafe extern "C" fn(*mut GSettingsSchemaSource, *const c_char, c_int) -> *mut GSettingsSchema;
type SchemaSourceGetDefaultFn = unsafe extern "C" fn() -> *mut GSettingsSchemaSource;
type HasKeyFn = unsafe extern "C" fn(*mut GSettingsSchema, *const c_char) -> c_int;
type ListKeysFn = unsafe extern "C" fn(*mut GSettingsSchema) -> *mut *const c_char;
type NewFullFn =
    unsafe extern "C" fn(*mut GSettingsSchema, *mut c_void, *const c_char) -> *mut GSettings;
type GSettingsGetFn = unsafe extern "C" fn(*mut GSettings, *const c_char) -> *mut GVariant;

/// Function-pointer bundle for libgio; the schema source is fetched once.
/// Raw pointers shared across the module threads, hence the Send/Sync impl.
struct GSettingsApi {
    schema_source: *mut GSettingsSchemaSource,
    lookup: LookupFn,
    has_key: HasKeyFn,
    list_keys: ListKeysFn,
    new_full: NewFullFn,
    get_value: GSettingsGetFn,
    get_user_value: GSettingsGetFn,
    get_default_value: GSettingsGetFn,
    variants: VariantFns,
}

unsafe impl Send for GSettingsApi {}
unsafe impl Sync for GSettingsApi {}

/// Interprets a dlsym'd pointer as the function type the call site expects.
/// Panics on a null pointer or a mismatched size.
unsafe fn fntype<T>(ptr: *mut c_void) -> T {
    assert!(!ptr.is_null());
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) }
}

fn gsettings_api() -> Option<&'static GSettingsApi> {
    static API: OnceLock<Option<&'static GSettingsApi>> = OnceLock::new();
    *API.get_or_init(|| unsafe {
        let gio = lib(&["libgio-2.0.so.0", "libgio-2.0.so"]);
        if gio.is_null() {
            return None;
        }
        macro_rules! need {
            ($name:literal) => {
                match sym(gio, $name) {
                    ptr if !ptr.is_null() => ptr,
                    _ => return None,
                }
            };
        }
        let schema_source_get_default: SchemaSourceGetDefaultFn =
            fntype(need!("g_settings_schema_source_get_default"));
        let schema_source = schema_source_get_default();
        if schema_source.is_null() {
            return None;
        }
        let api = Box::leak(Box::new(GSettingsApi {
            schema_source,
            lookup: fntype(need!("g_settings_schema_source_lookup")),
            has_key: fntype(need!("g_settings_schema_has_key")),
            list_keys: fntype(need!("g_settings_schema_list_keys")),
            new_full: fntype(need!("g_settings_new_full")),
            get_value: fntype(need!("g_settings_get_value")),
            get_user_value: fntype(need!("g_settings_get_user_value")),
            get_default_value: fntype(need!("g_settings_get_default_value")),
            variants: VariantFns {
                type_string: fntype(need!("g_variant_get_type_string")),
                dup_string: fntype(need!("g_variant_dup_string")),
                get_boolean: fntype(need!("g_variant_get_boolean")),
                get_int32: fntype(need!("g_variant_get_int32")),
                unref: fntype(need!("g_variant_unref")),
                free: fntype(need!("g_free")),
            },
        }));
        Some(api as &'static GSettingsApi)
    })
}

/// Reads a GVariant's payload as a display string; unknown types yield None.
/// The variant is always unreffed when non-null.
unsafe fn variant_string(variant: *mut GVariant, fns: &VariantFns) -> Option<String> {
    if variant.is_null() {
        return None;
    }
    let kind = unsafe { CStr::from_ptr((fns.type_string)(variant)) }.to_bytes();
    let value = match kind {
        b"s" => unsafe {
            let mut len = 0usize;
            let ptr = (fns.dup_string)(variant, &mut len);
            if ptr.is_null() {
                None
            } else {
                let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
                (fns.free)(ptr as *mut c_void);
                Some(s)
            }
        },
        b"b" => Some(if unsafe { (fns.get_boolean)(variant) } == 0 {
            "false".to_string()
        } else {
            "true".to_string()
        }),
        b"i" => Some(unsafe { (fns.get_int32)(variant) }.to_string()),
        _ => None,
    };
    unsafe { (fns.unref)(variant) };
    value
}

/// One key's effective value on an already-looked-up schema: get_value,
/// then user value, then schema default, like upstream's chain.
unsafe fn settings_value(
    api: &GSettingsApi,
    schema: *mut GSettingsSchema,
    path: Option<&str>,
    key: &str,
) -> Option<String> {
    unsafe {
        let ckey = CString::new(key).ok()?;
        if (api.has_key)(schema, ckey.as_ptr()) == 0 {
            return None;
        }
        let cpath = match path {
            // Relocatable schema; the path must end with a slash.
            Some(path) if !path.ends_with('/') => CString::new(format!("{path}/")).ok(),
            Some(path) => CString::new(path).ok(),
            None => None,
        };
        // The schema and the GSettings object are intentionally not unreffed,
        // matching fastfetch; the process is short-lived.
        let settings = (api.new_full)(
            schema,
            std::ptr::null_mut(),
            cpath.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
        );
        if settings.is_null() {
            return None;
        }
        let variant = (api.get_value)(settings, ckey.as_ptr());
        let variant = if variant.is_null() {
            (api.get_user_value)(settings, ckey.as_ptr())
        } else {
            variant
        };
        let variant = if variant.is_null() {
            (api.get_default_value)(settings, ckey.as_ptr())
        } else {
            variant
        };
        variant_string(variant, &api.variants)
    }
}

/// ffSettingsGetGSettings in-process: effective value, then user value,
/// then default.
fn get_gsettings_inprocess(schema_with_path: &str, key: &str) -> Option<String> {
    let api = gsettings_api()?;
    let (schema_name, path) = split_schema(schema_with_path);
    unsafe {
        let cname = CString::new(schema_name).ok()?;
        let schema = (api.lookup)(api.schema_source, cname.as_ptr(), 1);
        if schema.is_null() {
            return None;
        }
        settings_value(api, schema, path, key)
    }
}

/// Every key of one schema in-process via g_settings_schema_list_keys.
fn get_all_inprocess(schema_name: &str) -> Vec<(String, String)> {
    let Some(api) = gsettings_api() else {
        return Vec::new();
    };
    unsafe {
        let Ok(cname) = CString::new(schema_name) else {
            return Vec::new();
        };
        let schema = (api.lookup)(api.schema_source, cname.as_ptr(), 1);
        if schema.is_null() {
            return Vec::new();
        }
        let keys = (api.list_keys)(schema);
        if keys.is_null() {
            return Vec::new();
        }
        let mut result = Vec::new();
        let mut cursor = keys;
        while !(*cursor).is_null() {
            let key = CStr::from_ptr(*cursor).to_string_lossy().into_owned();
            if let Some(value) = settings_value(api, schema, None, &key) {
                result.push((key, value));
            }
            cursor = cursor.add(1);
        }
        result
    }
}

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
fn get_gsettings_subprocess(schema_with_path: &str, key: &str) -> Option<String> {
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
fn get_all_subprocess(schema: &str) -> Vec<(String, String)> {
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

/// ffSettingsGetGnome: in-process GSettings first, then the gsettings
/// tool, then dconf.
pub fn get(schema_with_path: &str, key: &str) -> Option<String> {
    get_gsettings_inprocess(schema_with_path, key)
        .or_else(|| get_gsettings_subprocess(schema_with_path, key))
        .or_else(|| get_dconf(schema_with_path, key))
}

/// Every key of a schema: in-process list_keys, else one list-recursively
/// spawn.
pub fn get_all(schema: &str) -> Vec<(String, String)> {
    let inprocess = get_all_inprocess(schema);
    if !inprocess.is_empty() {
        return inprocess;
    }
    get_all_subprocess(schema)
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

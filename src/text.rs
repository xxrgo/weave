//! Language-neutral eligibility. A parser is an enrichment, never the admission test.
pub fn eligible_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "agents.md" | "agents.override.md" | "claude.md" | "claude.local.md"
    ) {
        return false;
    }
    let ext = lower.rsplit_once('.').map_or("", |(_, v)| v);
    if lower.split(['-', '_', '.']).any(|part| {
        matches!(
            part,
            "env"
                | "secret"
                | "secrets"
                | "password"
                | "passwords"
                | "passwd"
                | "credential"
                | "credentials"
                | "keychain"
                | "apikey"
                | "token"
                | "tokens"
                | "cookie"
                | "cookies"
                | "vault"
                | "htpasswd"
                | "netrc"
                | "keystore"
                | "backup"
                | "dump"
        )
    }) {
        return false;
    }
    if matches!(
        lower.as_str(),
        "id_rsa"
            | "id_ed25519"
            | "id_dsa"
            | "id_ecdsa"
            | "auth.json"
            | "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "composer.lock"
            | "cargo.lock"
    ) || lower.ends_with('~')
        || lower.contains(".min.")
        || lower.contains(".generated.")
        || lower.ends_with(".g.cs")
        || lower.contains(".pb.")
        || lower.ends_with(".map")
    {
        return false;
    }
    !matches!(
        ext,
        "pem"
            | "key"
            | "p12"
            | "pfx"
            | "cert"
            | "crt"
            | "der"
            | "jks"
            | "kdbx"
            | "gpg"
            | "asc"
            | "bak"
            | "old"
            | "tmp"
            | "log"
            | "swp"
            | "patch"
            | "diff"
            | "zip"
            | "gz"
            | "bz2"
            | "xz"
            | "zst"
            | "7z"
            | "rar"
            | "tar"
            | "jar"
            | "tgz"
            | "exe"
            | "dll"
            | "lib"
            | "obj"
            | "class"
            | "o"
            | "a"
            | "so"
            | "dylib"
            | "pyc"
            | "pyo"
            | "wasm"
            | "pdf"
            | "docx"
            | "xlsx"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "png"
            | "ico"
            | "jpg"
            | "jpeg"
            | "webp"
            | "bmp"
            | "avif"
            | "gif"
            | "mp4"
            | "mp3"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
    )
}

/// Data and documentation have a text-only contract. Other unparsed extensions
/// might contain code, so mark structural coverage incomplete.
pub fn prose_or_data(path: &str) -> bool {
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "md" | "txt"
            | "rst"
            | "adoc"
            | "csv"
            | "tsv"
            | "json"
            | "jsonc"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "css"
            | "html"
            | "svg"
    )
}

/// Keep the content test independent of parser availability and extension.
fn sensitive_name(name: &str) -> bool {
    matches!(
        name,
        "password"
            | "passwd"
            | "auth"
            | "authorization"
            | "token"
            | "secret"
            | "apikey"
            | "api_key"
            | "api-key"
            | "access_token"
            | "secret_key"
            | "client_secret"
            | "private_key"
    ) || [
        "_password",
        "_token",
        "_secret",
        "_api_key",
        "_access_key_id",
        "_secret_access_key",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

// A name alone is not a credential in a field declaration. Admit only
// complete, unquoted shapes with no payload. In particular, a prefix
// such as String::new() does not make the remainder of a line safe.
fn empty_field(key: &str, tail: &str, comma: bool, in_code: bool) -> bool {
    let (name, public) = ["pub ", "pub(crate) ", "pub(super) ", "pub(self) "]
        .iter()
        .find_map(|p| key.strip_prefix(p).map(|s| (s, true)))
        .unwrap_or((key, false));
    if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return false;
    }
    let Some(value) = tail.strip_prefix(':').map(str::trim) else {
        return false;
    };
    if (in_code || comma)
        && matches!(
            value,
            "String::new()" | "String::default()" | "Default::default()"
        )
    {
        return true;
    }
    (public || in_code)
        && matches!(
            value,
            "String"
                | "&str"
                | "Option<String>"
                | "Option<&str>"
                | "Vec<u8>"
                | "None"
                | "Option::None"
        )
}

fn sensitive_segment(segment: &str, in_code: bool) -> bool {
    let comma = segment.ends_with(',');
    let segment = segment
        .strip_suffix(',')
        .or_else(|| segment.strip_suffix('}'))
        .or_else(|| segment.strip_suffix('`'))
        .unwrap_or(segment);
    let Some(at) = segment.find(['=', ':']) else {
        return false;
    };
    let raw = segment[..at].trim();
    if !(4..=160).contains(&raw.len()) {
        return false;
    }
    let mut key = raw.strip_prefix("export ").unwrap_or(raw).trim_start();
    // Check prefixes only on unquoted keys. Config strings are values
    // even when their spelling happens to resemble source syntax.
    let quoted = key.starts_with(['\'', '"']);
    if quoted {
        let Some(inner) = key[1..].strip_suffix(key.chars().next().unwrap()) else {
            return false;
        };
        key = inner;
    } else {
        for prefix in [
            "pub ",
            "pub(crate) ",
            "pub(super) ",
            "pub(self) ",
            "let ",
            "static ",
            "const ",
            "mut ",
        ] {
            key = key.strip_prefix(prefix).unwrap_or(key).trim_start();
        }
        // A forwarded field may also be assigned a literal elsewhere.
        // Include local declarations and dotted writes, but not comparisons
        // such as login.password == '' or ordinary member reads.
        if let Some(value) = segment[at..].strip_prefix('=').map(str::trim_start)
            && (value.is_empty() || value.starts_with(['\'', '"', '[']))
        {
            if let Some(name) = key.strip_prefix("local")
                && name.starts_with(char::is_whitespace)
            {
                key = name.trim_start();
            } else if let Some((base, member)) = key.rsplit_once('.')
                && base.split('.').all(|s| identifier(s.trim()))
            {
                key = member.trim();
            }
        }
    }
    if !sensitive_name(&key.to_ascii_lowercase()) {
        return false;
    }
    quoted || !empty_field(raw, &segment[at..], comma, in_code)
}

/// Declared prose may contain an inline assignment far from the start
/// of a sentence. Code-specific type exceptions do not apply here.
pub(crate) fn declaration_prose(s: &str) -> bool {
    classify(s).is_ok()
        && !s.match_indices(['=', ':']).any(|(at, _)| {
            let prefix = s[..at].trim_end();
            let key = prefix
                .rsplit(|c: char| c.is_whitespace() || "({[,;\u{0060}".contains(c))
                .next()
                .unwrap_or_default();
            sensitive_segment(&s[prefix.len() - key.len()..], false)
        })
}

fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn visibility(s: &str) -> &str {
    ["pub ", "pub(crate) ", "pub(super) ", "pub(self) "]
        .iter()
        .find_map(|p| s.strip_prefix(p))
        .unwrap_or(s)
        .trim_start()
}

fn path(s: &str) -> bool {
    s.split("::").all(identifier)
}

const INTEGERS: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

// Only complete type forms, never arbitrary identifiers as sensitive values.
// Peel single-argument wrappers iteratively to bound stack use.
fn field_type(mut ty: &str) -> bool {
    while let Some((wrapper, inner)) = ty.split_once('<') {
        if !path(wrapper)
            || !wrapper
                .rsplit("::")
                .next()
                .is_some_and(|w| w.starts_with(char::is_uppercase))
        {
            return false;
        }
        let Some(inner) = inner.strip_suffix('>') else {
            return false;
        };
        ty = inner.trim();
    }
    if let Some(n) = ty.strip_prefix("[u8;").and_then(|s| s.strip_suffix(']')) {
        let n = n.trim();
        return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(reference) = ty.strip_prefix('&') {
        ty = reference.trim_start();
        if let Some((lt, inner)) = ty.strip_prefix('\'').and_then(|s| s.split_once(' ')) {
            if !identifier(lt) {
                return false;
            }
            ty = inner.trim_start();
        }
        if ty == "str" {
            return true;
        }
    }
    path(ty) && matches!(ty.rsplit("::").next(), Some("String" | "CancellationToken"))
}

// These shapes can keep declaration context for a neighboring field.
// A sensitive key still requires one of the narrower types above.
fn neighboring_type(mut ty: &str) -> bool {
    if let Some(borrow) = ty.strip_prefix('&') {
        ty = borrow.trim_start();
        if let Some(rest) = ty.strip_prefix('\'') {
            let Some((lifetime, value)) = rest.split_once(' ') else {
                return false;
            };
            if !identifier(lifetime) {
                return false;
            }
            ty = value.trim_start();
        }
        ty = ty.strip_prefix("mut ").unwrap_or(ty).trim_start();
    }
    if let Some(slice) = ty.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return path(slice);
    }
    while let Some((wrapper, arg)) = ty.split_once('<') {
        let Some(inner) = arg.strip_suffix('>') else {
            return false;
        };
        if !path(wrapper) {
            return false;
        }
        ty = inner.trim();
    }
    path(ty)
}
fn function_name(name: &str) -> bool {
    if identifier(name) {
        return true;
    }
    let Some((base, params)) = name.strip_suffix('>').and_then(|s| s.split_once('<')) else {
        return false;
    };
    identifier(base)
        && params.len() <= 256
        && params.split(',').all(|arg| {
            let (id, bounds) = arg.trim().split_once(':').unwrap_or((arg.trim(), ""));
            identifier(id)
                && (bounds.is_empty()
                    || bounds.split('+').all(|ty| {
                        let ty = ty.trim();
                        ty.strip_prefix('\'').map_or_else(|| path(ty), identifier)
                    }))
        })
}
fn result_type(ty: &str) -> bool {
    if let Some(tuple) = ty.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return tuple.is_empty()
            || tuple
                .trim_end_matches(',')
                .split(',')
                .all(|x| neighboring_type(x.trim()));
    }
    neighboring_type(ty)
}

// Only trust numeric origins within one straight-line function body.
enum Context<'a> {
    Other,
    Fields,
    Parameters(Vec<&'a str>),
    Body(Vec<&'a str>),
}

impl<'a> Context<'a> {
    // Return true only for a fully accounted-for declaration or binding.
    // Ordinary statements still go through the general credential scanner.
    fn advance(&mut self, line: &'a str) -> bool {
        if line.is_empty() || line.starts_with("//") {
            return false;
        }
        let decl = visibility(line);
        if let Some(name) = decl
            .strip_prefix("struct ")
            .and_then(|s| s.strip_suffix('{'))
        {
            let name = name.trim();
            *self = if identifier(name)
                || name.split_once("<'").is_some_and(|(id, lt)| {
                    identifier(id) && lt.strip_suffix('>').is_some_and(identifier)
                }) {
                Self::Fields
            } else {
                Self::Other
            };
            return false;
        }
        let decl = decl.strip_prefix("async ").unwrap_or(decl);
        let args =
            if let Some((name, args)) = decl.strip_prefix("fn ").and_then(|s| s.split_once('(')) {
                if !function_name(name) {
                    *self = Self::Other;
                    return false;
                }
                *self = Self::Parameters(Vec::new());
                args
            } else {
                line
            };

        let prior = std::mem::replace(self, Self::Other);
        match prior {
            Self::Other => false,
            Self::Fields => {
                let Some(fields) = line.strip_suffix(',') else {
                    return false;
                };
                if !declarations(fields, None) {
                    return false;
                }
                *self = Self::Fields;
                true
            }
            Self::Parameters(mut numbers) => {
                let (params, result) = args
                    .split_once(')')
                    .map_or((args, None), |(a, b)| (a, Some(b)));
                let params = params.trim();
                if !params.is_empty()
                    && !declarations(
                        params.strip_suffix(',').unwrap_or(params),
                        Some(&mut numbers),
                    )
                {
                    return false;
                }
                if let Some(result) = result {
                    let Some(result) = result.strip_suffix('{').map(str::trim) else {
                        return false;
                    };
                    if !result.is_empty()
                        && !result
                            .strip_prefix("->")
                            .is_some_and(|s| result_type(s.trim()))
                    {
                        return false;
                    }
                    *self = Self::Body(numbers);
                } else {
                    *self = Self::Parameters(numbers);
                }
                true
            }
            Self::Body(mut numbers) => {
                let Some(stmt) = line.strip_suffix(';') else {
                    return false;
                };
                if let Some((name, expr)) = local_binding(line) {
                    let safe_binding = (name == "token" || name.ends_with("_token"))
                        && (expr
                            .strip_suffix(".clone()")
                            .is_some_and(|id| numbers.contains(&id))
                            || cancellation(expr));
                    numbers.retain(|&id| id != name);
                    if safe_binding {
                        *self = Self::Body(numbers);
                        return true;
                    }
                } else if stmt.starts_with("let") || stmt.contains('=') {
                    // Includes `let(x, ...) = ...` without a space.
                    return false;
                }
                // No destructuring, macros, branches, closures or nested scopes.
                if stmt
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" _=.,()".contains(&b))
                {
                    *self = Self::Body(numbers);
                }
                false
            }
        }
    }
}

fn declarations<'a>(list: &'a str, mut numbers: Option<&mut Vec<&'a str>>) -> bool {
    for item in list.split(',').map(str::trim) {
        if numbers.is_some() && matches!(item, "self" | "&self" | "&mut self") {
            continue;
        }
        let Some((name, ty)) = item.split_once(':') else {
            return false;
        };
        let name = if numbers.is_some() {
            name.trim()
        } else {
            visibility(name.trim())
        };
        let ty = ty.trim();
        if !identifier(name) {
            return false;
        }
        if !field_type(ty) && (sensitive_name(&name.to_ascii_lowercase()) || !neighboring_type(ty))
        {
            return false;
        }
        if let Some(ids) = numbers.as_mut() {
            if ids.contains(&name) || ids.len() >= 64 {
                return false;
            }
            if INTEGERS.contains(&ty.strip_prefix('&').unwrap_or(ty)) {
                ids.push(name);
            }
        }
    }
    true
}

fn local_binding(line: &str) -> Option<(&str, &str)> {
    let (name, expr) = line
        .strip_prefix("let ")?
        .strip_suffix(';')?
        .split_once('=')?;
    identifier(name.trim()).then_some((name.trim(), expr.trim()))
}
fn cancellation(expr: &str) -> bool {
    expr.rsplit_once("::").is_some_and(|(ty, call)| {
        matches!(call, "new()" | "default()")
            && path(ty)
            && ty.rsplit("::").next() == Some("CancellationToken")
    })
}

fn mentions(line: &str, id: &str) -> bool {
    let word = |c: char| c == '_' || c.is_alphanumeric();
    line.match_indices(id).any(|(n, _)| {
        !line[..n].ends_with(|c| c == '.' || word(c)) && !line[n + id.len()..].starts_with(word)
    })
}

/// Narrow local evidence for a counter cloned across callbacks. Require
/// both an explicitly typed zero origin and arithmetic on an alias.
/// An arbitrary getter, method name, or clone alone never qualifies.
fn counter(before: &str, id: &str) -> bool {
    if !identifier(id) || id.len() > 96 {
        return false;
    }
    let mut rows = Vec::new();
    let mut size = 0;
    let mut found = false;
    for raw in before.lines().rev().take(512) {
        size += raw.len() + 1;
        if size > 65536 {
            return false;
        }
        let row = raw.trim();
        if row.is_empty() || row.starts_with("//") {
            continue;
        }
        if row.contains("fn ") || row.contains("!(") || row.contains("!{") || row.contains("![") {
            return false;
        }
        if let Some((name, value)) = local_binding(row)
            && name == id
        {
            let Some((factory, arg)) = value.strip_suffix(')').and_then(|v| v.split_once('('))
            else {
                return false;
            };
            found = factory.split('.').all(identifier)
                && arg.strip_prefix('0').is_some_and(|s| INTEGERS.contains(&s));
            break;
        }
        rows.push(row);
    }
    if !found {
        return false;
    }
    let mut alias = None;
    let mut incremented = false;
    let mut depth = 0i32;
    for row in rows.into_iter().rev() {
        // Treat an unmatched close and any fresh binding as loss of origin.
        let mut quoted = false;
        let mut escape = false;
        for ch in row.chars() {
            if ch == '"' && !escape {
                quoted = !quoted;
            }
            if !quoted {
                if ch == '{' {
                    depth += 1;
                }
                if ch == '}' {
                    depth -= 1;
                    if depth < 0 {
                        return false;
                    }
                }
            }
            escape = ch == '\\' && !escape;
        }
        if mentions(row, id) {
            let Some((next, value)) = local_binding(row) else {
                return false;
            };
            if value.strip_suffix(".clone()") != Some(id) || next == id {
                return false;
            }
            if depth == 0 && alias.is_none() && !sensitive_name(&next.to_ascii_lowercase()) {
                alias = Some(next);
                continue;
            }
        }
        if let Some(writer) = alias
            && mentions(row, writer)
        {
            if row.split_whitespace().collect::<String>()
                != format!("{writer}.set({writer}.get()+1);")
            {
                return false;
            }
            incremented = true;
        }
    }
    incremented
}

// Recognize complete Lua source forms, independent of filename or parser.
// A bare configuration value such as password=user.password is ambiguous.
// Require the enclosing table assignment and account for every field.
fn lua_table(line: &str) -> bool {
    let Some((target, value)) = line.split_once('=') else {
        return false;
    };
    let target = target.trim();
    if !(target
        .strip_prefix("local ")
        .is_some_and(|n| identifier(n.trim()))
        || target
            .split_once('.')
            .is_some_and(|(a, b)| identifier(a) && identifier(b)))
    {
        return false;
    }
    let Some(fields) = value
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
    else {
        return false;
    };
    fields.split(',').all(|field| {
        let Some((key, expr)) = field.split_once('=') else {
            return false;
        };
        let (key, expr) = (key.trim(), expr.trim());
        identifier(key)
            && (matches!(expr, "''" | "\"\"")
                || (!sensitive_name(&key.to_ascii_lowercase()) && expr == key)
                || expr
                    .split_once('.')
                    .is_some_and(|(base, member)| identifier(base) && member == key))
    })
}

fn lua_binding(source: &str, raw: &str) -> bool {
    let offset = raw.as_ptr() as usize - source.as_ptr() as usize;
    let before = &source[..offset];
    let line = raw.trim();
    let indent = &raw[..raw.len() - raw.trim_start().len()];
    let mut remaining = 65536usize;
    let mut prior = before.lines().rev().take(128).take_while(|s| {
        remaining = remaining.saturating_sub(s.len() + 1);
        remaining > 0
    });
    if lua_table(line) {
        // Require a nearby enclosing local function, not a standalone record.
        let Some(header) = prior.find(|s| !s.trim().is_empty() && !s.starts_with(indent)) else {
            return false;
        };
        return header
            .trim()
            .strip_prefix("local function ")
            .and_then(|s| s.strip_suffix(')')?.split_once('('))
            .is_some_and(|(name, args)| {
                identifier(name)
                    && (args.is_empty() || args.split(',').all(|a| identifier(a.trim())))
            });
    }

    // A replacement for a local identity function must have a complete
    // header and a bounded, indented body without string payloads.
    let Some((key, expr)) = line.split_once('=') else {
        return false;
    };
    let key = key.trim();
    let Some(arg) = expr
        .trim()
        .strip_prefix("function(")
        .and_then(|s| s.strip_suffix(')'))
    else {
        return false;
    };
    if !identifier(key) || !identifier(arg) {
        return false;
    }
    let original = format!("local function {key}({arg}) return {arg} end");
    if !prior.any(|s| s.trim() == original) {
        return false;
    }
    let mut used = false;
    for row in source[offset..].lines().skip(1).take(32) {
        if row.len() > 1024 || row.contains(['\'', '"', '[', ']']) || row.contains("--") {
            return false;
        }
        let Some(body) = row.strip_prefix(indent) else {
            return false;
        };
        if body.trim_end() == "end" {
            return used;
        }
        if !body.starts_with(char::is_whitespace) {
            return false;
        }
        used |= mentions(body, arg);
    }
    false
}

/// A conservative privacy filter, not a guarantee of secret detection.
pub fn classify(source: &str) -> Result<(), &'static str> {
    if source
        .as_bytes()
        .iter()
        .any(|&b| b < 0x20 && !matches!(b, b'\r' | b'\n' | b'\t' | 12))
    {
        return Err("binary source");
    }
    let source = source.trim_start_matches('\u{feff}');
    let structured = source.trim_start().starts_with(['{', '[']);
    let mut code_depth = 0usize;
    let mut context = Context::Other;
    let mut ambiguous = structured;
    let mut searches = 0usize;
    for raw in source.lines() {
        let line = raw.trim_start();
        // Do not infer declarations inside possible multi-line examples.
        let allowed = !ambiguous && context.advance(line.trim_end());
        let decl = line.strip_prefix("pub ").unwrap_or(line);
        let declaration = ["struct ", "impl ", "enum ", "fn "]
            .iter()
            .any(|k| decl.starts_with(k))
            && decl.contains('{');
        // Multiple assignments may share a line. Do not invent a field
        // boundary at punctuation in a quoted example or log message.
        // Preserve the conservative splitting of structured data.
        let mut quoted = false;
        let mut escape = false;
        let boundary = |c: char| {
            if structured {
                return matches!(c, ',' | '{' | '}' | ';');
            }
            if c == '"' && !escape {
                quoted = !quoted
            }
            escape = c == '\\' && !escape;
            // Evaluate each inline example independently. An empty
            // declaration must not hide a later value-bearing example.
            !quoted && matches!(c, ',' | '{' | '}' | ';' | '`')
        };
        if line.starts_with("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            return Err("sensitive input excluded");
        }
        for segment in line.split_inclusive(boundary) {
            if !allowed && sensitive_segment(segment, code_depth > 0 && !structured) {
                if !ambiguous
                    && searches < 8
                    && raw.len() <= 1024
                    && (line.contains('{') || line.contains("function("))
                {
                    searches += 1;
                    if lua_binding(source, raw) {
                        break;
                    }
                }
                if !ambiguous
                    && code_depth > 0
                    && let Some((name, expr)) = local_binding(line.trim_end())
                    && (name == "token" || name.ends_with("_token"))
                {
                    if cancellation(expr) {
                        continue;
                    }
                    if name == "token"
                        && searches < 8
                        && let Some(id) = expr.strip_suffix(".clone()")
                    {
                        searches += 1;
                        let prefix = &source[..line.as_ptr() as usize - source.as_ptr() as usize];
                        if counter(prefix, id) {
                            continue;
                        }
                    }
                }
                return Err("sensitive input excluded");
            }
            if segment.ends_with('{') && (declaration || code_depth > 0) {
                code_depth += 1;
            } else if segment.ends_with('}') {
                code_depth = code_depth.saturating_sub(1);
            }
        }
        ambiguous = ambiguous || quoted || line.contains("/*") || line.contains("r#");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_not_confused_with_quoted_fixture_content() {
        assert!(classify(r#""api_key = synthetic\n","#).is_ok());
        for content in [
            "api_key = sensitive",
            r#"{"name":"x","api_key":"example"}"#,
            "export SERVICE_TOKEN=secret",
            "  'client_secret': 'value'",
            "auth = raw",
        ] {
            assert!(classify(content).is_err());
        }
    }
}

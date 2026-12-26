//! Target resolution, package discovery, and manifest parsing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Package {
    pub rel: String,
    pub dir: PathBuf,
}

#[derive(Default)]
pub(crate) struct ManifestDeclarations {
    eslint: bool,
    vite_plus: bool,
}

pub(crate) struct AllManifests {
    dirs: BTreeMap<PathBuf, ManifestDeclarations>,
}

impl AllManifests {
    /// Whether the package or one of its ancestors up to `root` declares `dependency`.
    pub(crate) fn declares(&self, root: &Path, package_dir: &Path, dependency: &str) -> bool {
        dirs_up_to_root(root, package_dir)
            .filter_map(|dir| self.dirs.get(dir))
            .any(|declarations| match dependency {
                "eslint" => declarations.eslint,
                "vite-plus" => declarations.vite_plus,
                _ => false,
            })
    }
}

/// Yields `dir` and its ancestors, ending at `root`.
fn dirs_up_to_root<'a>(root: &'a Path, dir: &'a Path) -> impl Iterator<Item = &'a Path> {
    dir.ancestors().take_while(move |dir| dir.starts_with(root))
}

pub(crate) fn load_all_manifests(
    root: &Path,
    packages: &[Package],
) -> Result<AllManifests, String> {
    let dirs: BTreeSet<&Path> = packages
        .iter()
        .flat_map(|package| dirs_up_to_root(root, &package.dir))
        .collect();
    let mut manifests = AllManifests {
        dirs: BTreeMap::new(),
    };
    for dir in dirs {
        let path = dir.join("package.json");
        let display = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("cannot read '{display}': {error}")),
            Ok(_) => {}
        }
        let resolved =
            fs::canonicalize(&path).map_err(|error| format!("cannot read '{display}': {error}"))?;
        if !resolved.starts_with(root) {
            return Err(format!(
                "cannot read '{display}': resolves outside target root"
            ));
        }
        let metadata =
            fs::metadata(&resolved).map_err(|error| format!("cannot read '{display}': {error}"))?;
        if !metadata.is_file() {
            return Err(format!("cannot read '{display}': not a regular file"));
        }
        let text = fs::read_to_string(&resolved)
            .map_err(|error| format!("cannot read '{display}': {error}"))?;
        let json = JsonParser::parse(&text)
            .map_err(|reason| format!("cannot parse '{display}': {reason}"))?;
        let entries = match json {
            Json::Object(entries) => entries,
            _ => return Err(format!("cannot parse '{display}': not a JSON object")),
        };
        let mut declarations = ManifestDeclarations::default();
        for section in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ] {
            for (_, value) in entries.iter().filter(|(key, _)| key == section) {
                let Json::Object(dependencies) = value else {
                    return Err(format!(
                        "cannot parse '{display}': dependency section '{section}' is not an object"
                    ));
                };
                for (name, _) in dependencies {
                    if name == "eslint" {
                        declarations.eslint = true;
                    }
                    if name == "vite-plus" {
                        declarations.vite_plus = true;
                    }
                }
            }
        }
        manifests.dirs.insert(dir.to_path_buf(), declarations);
    }
    Ok(manifests)
}

/// Resolves `--target` to a canonical directory.
pub(crate) fn resolve_target(target_path: &Path) -> Result<PathBuf, String> {
    let canonical = match fs::canonicalize(target_path) {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(format!(
                "target directory not found: '{}'",
                target_path.display()
            ))
        }
        Err(error) => {
            return Err(format!(
                "cannot access target '{}': {error}",
                target_path.display()
            ))
        }
    };
    if !canonical.is_dir() {
        return Err(format!(
            "target is not a directory: '{}'",
            target_path.display()
        ));
    }
    Ok(canonical)
}

pub fn discover(root: &Path) -> Result<Vec<Package>, String> {
    let Some(patterns) = workspace_patterns(root)? else {
        if is_package(root, root)? {
            return Ok(vec![Package {
                rel: ".".to_string(),
                dir: root.to_path_buf(),
            }]);
        }
        return Err(no_packages_message());
    };

    let mut includes = BTreeSet::new();
    let mut excludes = BTreeSet::new();
    for raw in patterns {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (exclude, pattern) = match raw.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let pattern = pattern.trim();
        if Path::new(pattern).is_absolute() {
            return Err(format!(
                "workspace pattern must be relative to target root: '{raw}'"
            ));
        }
        let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
        let segments: Vec<String> = if pattern.is_empty() || pattern == "." {
            Vec::new()
        } else {
            pattern
                .split('/')
                .filter(|segment| !segment.is_empty() && *segment != ".")
                .map(str::to_string)
                .collect()
        };
        if segments.iter().any(|segment| segment == "..") {
            return Err(format!("workspace pattern escapes target: '{raw}'"));
        }
        let mut matches = Vec::new();
        expand_from(root, &segments, &mut matches)?;
        if exclude {
            excludes.extend(matches);
        } else {
            includes.extend(matches);
        }
    }

    let mut packages = Vec::new();
    for path in includes {
        if excludes
            .iter()
            .any(|excluded| path == *excluded || (excluded != root && path.starts_with(excluded)))
        {
            continue;
        }
        if !is_package(root, &path)? {
            continue;
        }
        packages.push(Package {
            rel: relative_display(root, &path),
            dir: path,
        });
    }
    packages.sort_by(|a, b| a.rel.cmp(&b.rel));
    if packages.is_empty() {
        return Err(no_packages_message());
    }
    Ok(packages)
}

fn no_packages_message() -> String {
    "no inspectable packages found under target (need package.json and tsconfig.json)".to_string()
}

fn validated_file(root: &Path, path: &Path, label: &str) -> Result<Option<PathBuf>, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot inspect {label} '{}': {error}",
                path.display()
            ))
        }
    }
    let resolved = fs::canonicalize(path)
        .map_err(|error| format!("cannot resolve {label} '{}': {error}", path.display()))?;
    if !resolved.starts_with(root) {
        return Err(format!(
            "{label} resolves outside target root: '{}'",
            path.display()
        ));
    }
    if !resolved.is_file() {
        return Ok(None);
    }
    Ok(Some(resolved))
}

fn is_package(root: &Path, dir: &Path) -> Result<bool, String> {
    for manifest in ["package.json", "tsconfig.json"] {
        if validated_file(root, &dir.join(manifest), "package manifest")?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn relative_display(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    if rel.as_os_str().is_empty() {
        return ".".to_string();
    }
    rel.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn expand_from(current: &Path, segments: &[String], out: &mut Vec<PathBuf>) -> Result<(), String> {
    let Some((segment, rest)) = segments.split_first() else {
        out.push(current.to_path_buf());
        return Ok(());
    };
    if segment == "**" {
        expand_from(current, rest, out)?;
        for child in child_dirs(current)? {
            expand_from(&child, segments, out)?;
        }
    } else if segment.contains('*') {
        for child in child_dirs(current)? {
            let name = child
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if wildcard_match(segment, name) {
                expand_from(&child, rest, out)?;
            }
        }
    } else if !is_skipped_name(segment) {
        let child = current.join(segment);
        if is_real_dir(&child) {
            expand_from(&child, rest, out)?;
        }
    }
    Ok(())
}

fn child_dirs(current: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(current)
        .map_err(|error| format!("cannot read directory '{}': {error}", current.display()))?;
    let mut children = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|error| format!("cannot read directory '{}': {error}", current.display()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_skipped_name(&name) {
            continue;
        }
        let path = entry.path();
        if is_real_dir(&path) {
            children.push(path);
        }
    }
    children.sort();
    Ok(children)
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
}

fn is_skipped_name(name: &str) -> bool {
    name == "node_modules" || name == ".git" || name.starts_with('.')
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < text.len() {
        if pi < pattern.len() && pattern[pi] == text[ti] {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(star_pos) = star {
            pi = star_pos + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

fn workspace_patterns(root: &Path) -> Result<Option<Vec<String>>, String> {
    let mut declared = false;
    let mut patterns = Vec::new();

    let package_json = root.join("package.json");
    if let Some(resolved_package_json) = validated_file(root, &package_json, "package manifest")? {
        let text = fs::read_to_string(&resolved_package_json)
            .map_err(|error| format!("cannot read '{}': {error}", package_json.display()))?;
        let json = JsonParser::parse(&text)
            .map_err(|error| format!("cannot parse '{}': {error}", package_json.display()))?;
        if let Some(workspaces) = json.get("workspaces") {
            declared = true;
            match workspaces {
                Json::Array(items) => extend_string_array(items, &mut patterns, &package_json)?,
                Json::Object(_) => {
                    let packages = workspaces.get("packages").ok_or_else(|| {
                        format!(
                            "invalid package.json workspaces in '{}': missing packages list",
                            package_json.display()
                        )
                    })?;
                    match packages {
                        Json::Array(items) => {
                            extend_string_array(items, &mut patterns, &package_json)?
                        }
                        _ => {
                            return Err(format!(
                                "invalid package.json workspaces in '{}': packages must be an array of strings",
                                package_json.display()
                            ))
                        }
                    }
                }
                _ => {
                    return Err(format!(
                        "invalid package.json workspaces in '{}': expected an array or object",
                        package_json.display()
                    ))
                }
            }
        }
    }

    let pnpm_workspace = root.join("pnpm-workspace.yaml");
    if let Some(resolved_pnpm_workspace) =
        validated_file(root, &pnpm_workspace, "pnpm-workspace.yaml")?
    {
        let text = fs::read_to_string(&resolved_pnpm_workspace)
            .map_err(|error| format!("cannot read '{}': {error}", pnpm_workspace.display()))?;
        if let Some(packages) = parse_pnpm_packages(&text, &pnpm_workspace)? {
            declared = true;
            patterns.extend(packages);
        }
    }

    Ok(declared.then_some(patterns))
}

fn extend_string_array(
    items: &[Json],
    patterns: &mut Vec<String>,
    path: &Path,
) -> Result<(), String> {
    for item in items {
        match item {
            Json::String(value) => patterns.push(value.clone()),
            _ => {
                return Err(format!(
                    "invalid package.json workspaces in '{}': expected string entries",
                    path.display()
                ))
            }
        }
    }
    Ok(())
}

/// Returns the `packages` patterns, or `None` when the file has no top-level `packages` key.
fn parse_pnpm_packages(text: &str, path: &Path) -> Result<Option<Vec<String>>, String> {
    let mut patterns = Vec::new();
    let mut in_packages = false;
    let mut found_packages = false;
    for (index, raw_line) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = strip_yaml_comment(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indented = line.chars().next().is_some_and(char::is_whitespace);
        if !in_packages {
            if indented {
                continue;
            }
            let Some((key, value)) = trimmed.split_once(':') else {
                continue;
            };
            if unquote_yaml(key) == "packages" {
                if !value.trim().is_empty() {
                    return Err(format!(
                        "invalid '{}' line {line_no}: only a block list is supported",
                        path.display()
                    ));
                }
                in_packages = true;
                found_packages = true;
            }
            continue;
        }
        if !indented && !trimmed.starts_with('-') {
            in_packages = false;
            continue;
        }
        let Some(item) = trimmed.strip_prefix('-') else {
            return Err(format!(
                "invalid '{}' line {line_no}: expected a list item",
                path.display()
            ));
        };
        let item = unquote_yaml(item.trim());
        if !item.is_empty() {
            patterns.push(item);
        }
    }
    Ok(found_packages.then_some(patterns))
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if let Some(active_quote) = quote {
            if active_quote == '"' && ch == '\\' && !escaped {
                escaped = true;
                continue;
            }
            if ch == active_quote && !escaped {
                quote = None;
            }
            escaped = false;
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '#'
            && (index == 0
                || line[..index]
                    .chars()
                    .last()
                    .is_some_and(char::is_whitespace))
        {
            return &line[..index];
        }
    }
    line
}

fn unquote_yaml(value: &str) -> String {
    let value = value.trim();
    for quote in ['"', '\''] {
        let inner = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote));
        if let Some(inner) = inner {
            return inner.to_string();
        }
    }
    value.to_string()
}

#[derive(Debug)]
enum Json {
    Null,
    Bool,
    Number,
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(entry_key, _)| entry_key == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }
}

struct JsonParser {
    chars: Vec<char>,
    pos: usize,
}

impl JsonParser {
    fn parse(text: &str) -> Result<Json, String> {
        let mut parser = Self {
            chars: text.chars().collect(),
            pos: 0,
        };
        let value = parser.value()?;
        parser.skip_ws();
        if parser.pos != parser.chars.len() {
            return Err(format!("trailing data at char {}", parser.pos));
        }
        Ok(value)
    }

    fn skip_ws(&mut self) {
        while self
            .peek()
            .is_some_and(|ch| matches!(ch, ' ' | '\n' | '\r' | '\t'))
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn consume_char(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn literal(&mut self, expected: &str) -> Result<(), String> {
        for ch in expected.chars() {
            if !self.consume_char(ch) {
                return Err(format!("unexpected token at char {}", self.pos));
            }
        }
        Ok(())
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('"') => self.string().map(Json::String),
            Some('t') => {
                self.literal("true")?;
                Ok(Json::Bool)
            }
            Some('f') => {
                self.literal("false")?;
                Ok(Json::Bool)
            }
            Some('n') => {
                self.literal("null")?;
                Ok(Json::Null)
            }
            Some('-') | Some('0'..='9') => {
                self.number()?;
                Ok(Json::Number)
            }
            _ => Err(format!("unexpected token at char {}", self.pos)),
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        if !self.consume_char('{') {
            return Err(format!("expected '{{' at char {}", self.pos));
        }
        let mut entries = Vec::new();
        self.skip_ws();
        if self.consume_char('}') {
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            if !self.consume_char(':') {
                return Err(format!("expected ':' at char {}", self.pos));
            }
            let value = self.value()?;
            entries.push((key, value));
            self.skip_ws();
            if self.consume_char('}') {
                break;
            }
            if !self.consume_char(',') {
                return Err(format!("expected ',' or '}}' at char {}", self.pos));
            }
        }
        Ok(Json::Object(entries))
    }

    fn array(&mut self) -> Result<Json, String> {
        if !self.consume_char('[') {
            return Err(format!("expected '[' at char {}", self.pos));
        }
        let mut items = Vec::new();
        self.skip_ws();
        if self.consume_char(']') {
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws();
            if self.consume_char(']') {
                break;
            }
            if !self.consume_char(',') {
                return Err(format!("expected ',' or ']' at char {}", self.pos));
            }
        }
        Ok(Json::Array(items))
    }

    fn string(&mut self) -> Result<String, String> {
        if !self.consume_char('"') {
            return Err(format!("expected string at char {}", self.pos));
        }
        let mut out = String::new();
        loop {
            let ch = *self
                .chars
                .get(self.pos)
                .ok_or_else(|| "unterminated string".to_string())?;
            self.pos += 1;
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let escaped = *self
                        .chars
                        .get(self.pos)
                        .ok_or_else(|| "unterminated escape".to_string())?;
                    self.pos += 1;
                    match escaped {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            if self.pos + 4 > self.chars.len() {
                                return Err("short unicode escape".to_string());
                            }
                            let hex: String = self.chars[self.pos..self.pos + 4].iter().collect();
                            let mut code = u32::from_str_radix(&hex, 16)
                                .map_err(|_| format!("invalid unicode escape '{hex}'"))?;
                            self.pos += 4;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if !(self.consume_char('\\') && self.consume_char('u')) {
                                    return Err("unpaired high surrogate".to_string());
                                }
                                if self.pos + 4 > self.chars.len() {
                                    return Err("short unicode escape".to_string());
                                }
                                let low_hex: String =
                                    self.chars[self.pos..self.pos + 4].iter().collect();
                                let low = u32::from_str_radix(&low_hex, 16)
                                    .map_err(|_| format!("invalid unicode escape '{low_hex}'"))?;
                                self.pos += 4;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid low surrogate".to_string());
                                }
                                code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err("unpaired low surrogate".to_string());
                            }
                            let ch = char::from_u32(code)
                                .ok_or_else(|| format!("invalid unicode code point '{hex}'"))?;
                            out.push(ch);
                        }
                        _ => return Err(format!("invalid escape at char {}", self.pos)),
                    }
                }
                _ => out.push(ch),
            }
        }
    }

    fn number(&mut self) -> Result<(), String> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|ch| matches!(ch, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(format!("expected number at char {}", self.pos));
        }
        Ok(())
    }
}

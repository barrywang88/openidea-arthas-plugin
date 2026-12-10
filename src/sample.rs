//! Sample values for parameters and fields, built as arthas-idea-plugin builds them: a
//! type of the project becomes the JSON of its fields, parsed into the object at run
//! time; JDK types get a value of their own. Everything here is a starting point for
//! the user to edit.

use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use openidea_plugin::FileKind;

use crate::java::{FieldInfo, Literal, Source};

/// The sources of the project's types. `fqn` is `a.b.Outer$Inner`.
pub trait Sources {
    fn source(&mut self, fqn: &str) -> Option<Source>;

    /// The directories whose files could not be listed for lack of an `fs.read` grant.
    fn denied_roots(&self) -> &[String] {
        &[]
    }
}

/// A sampler over no project: only JDK types get a value.
pub struct NoSources;

impl Sources for NoSources {
    fn source(&mut self, _fqn: &str) -> Option<Source> {
        None
    }
}

/// The library whose call parses a sample JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonLib {
    Fastjson,
    Fastjson2,
    Jackson,
    Gson,
}

impl JsonLib {
    pub fn from_setting(id: &str) -> JsonLib {
        match id {
            "fastjson2" => JsonLib::Fastjson2,
            "jackson" => JsonLib::Jackson,
            "gson" => JsonLib::Gson,
            _ => JsonLib::Fastjson,
        }
    }

    /// `json` as it stands inside the string literal of the call.
    fn parse(self, json: &str, cls: &str) -> String {
        let template = match self {
            JsonLib::Fastjson => "@com.alibaba.fastjson.JSON@parseObject(\"{}\",{})",
            JsonLib::Fastjson2 => "@com.alibaba.fastjson2.JSON@parseObject(\"{}\",{})",
            JsonLib::Jackson => "new com.fasterxml.jackson.databind.ObjectMapper().readValue(\"{}\",{})",
            JsonLib::Gson => "new com.google.gson.Gson().fromJson(\"{}\",{})",
        };
        // The JSON may itself contain `{}`, so the placeholders are filled from a prefix.
        let (head, tail) = template.split_once("{}").unwrap_or((template, ""));
        format!("{head}{json}{}", tail.replacen("{}", cls, 1))
    }
}

#[derive(Debug, PartialEq)]
enum Value {
    Null,
    /// A string as the JSON holds it.
    Str(String),
    /// An expression to evaluate instead, such as `(#p=new java.util.Date(),#p)`.
    Ognl(String),
    Num(String),
    Bool(bool),
    List(Vec<Value>),
    Object(Vec<(String, Value)>),
}

const COLLECTIONS: &[&str] = &[
    "Collection", "List", "ArrayList", "LinkedList", "Set", "HashSet", "LinkedHashSet", "TreeSet", "SortedSet",
    "Queue", "Deque", "ArrayDeque", "PriorityQueue", "Stack", "Vector", "Iterable", "EnumSet", "CopyOnWriteArrayList",
];
const MAPS: &[&str] = &[
    "Map", "HashMap", "LinkedHashMap", "TreeMap", "SortedMap", "NavigableMap", "ConcurrentMap", "ConcurrentHashMap",
    "Hashtable", "EnumMap", "WeakHashMap", "IdentityHashMap",
];
/// The key of a sample map entry (arthas-idea-plugin's `TypeDefaultValue.DEFAULT_MAP_KEY`).
const MAP_KEY: &str = "key";

pub struct Sampler<'a> {
    sources: Box<dyn Sources + 'a>,
    json: JsonLib,
    /// `a.b.X` for every type being expanded, to stop at a circular field.
    expanding: Vec<String>,
    /// One timestamp per generated command, so every Date field receives the same value.
    now_millis: String,
    /// Types of the project whose source could not be read, so the command can say so.
    missing: Vec<String>,
}

impl<'a> Sampler<'a> {
    pub fn new(sources: Box<dyn Sources + 'a>, json: JsonLib) -> Self {
        Sampler {
            sources,
            json,
            expanding: Vec::new(),
            now_millis: current_time_millis(),
            missing: Vec::new(),
        }
    }

    /// The project types whose source was not found: their fields are missing from the JSON.
    pub fn missing(&self) -> &[String] {
        &self.missing
    }

    /// The directories that could not be searched on disk for lack of an `fs.read` grant.
    pub fn denied_roots(&self) -> &[String] {
        self.sources.denied_roots()
    }

    /// The text of a sample value for a parameter or field of type `raw`, written in `ctx`.
    pub fn sample(&mut self, raw: &str, ctx: &Source) -> String {
        let raw = raw.trim();
        if let Some(expr) = primitive_array_literal(raw) {
            return expr;
        }
        // `T[]`: arthas-idea-plugin builds an array holding one sample of the component.
        if let Some(component) = raw.strip_suffix("[]") {
            let (base, _) = ctx.resolve_generics(component);
            let value = self.sample(component, ctx);
            return format!("(new {base}[]{{{value}}})");
        }
        let (base, args) = ctx.resolve_generics(raw);
        if base.rsplit('.').next() == Some("Class") {
            let target = args.first().map(|a| ctx.resolve_generics(a).0).unwrap_or_else(|| "java.lang.Object".into());
            return format!("(@{target}@class)");
        }
        if let Some(expr) = self.collection(&base, &args, ctx) {
            return expr;
        }
        if let Some(expr) = self.enum_constant(&base) {
            return expr;
        }
        let value = self.value(raw, ctx, 0);
        match &value {
            Value::Object(_) | Value::List(_) => {
                let text = json(&value).replace('\\', "\\\\").replace('"', "\\\"");
                self.json.parse(&text, &format!("@{base}@class"))
            }
            Value::Str(s) => format!("\"{s}\""),
            Value::Ognl(o) => o.clone(),
            _ => json(&value),
        }
    }

    /// `java.util` collections and maps in an expression, as arthas-idea-plugin writes them.
    fn collection(&mut self, base: &str, args: &[String], ctx: &Source) -> Option<String> {
        if !base.starts_with("java.") {
            return None;
        }
        let simple = base.rsplit('.').next().unwrap_or("");
        if MAPS.contains(&simple) {
            // OGNL has no generics: a map literal, or a named one for the concrete types.
            let (class, empty) = match simple {
                "LinkedHashMap" => ("@java.util.LinkedHashMap@", "null"),
                "Hashtable" => ("@java.util.Hashtable@", "new java.lang.Object()"),
                "TreeMap" | "SortedMap" | "NavigableMap" => ("@java.util.TreeMap@", "new java.lang.Object()"),
                "ConcurrentMap" | "ConcurrentHashMap" => ("@java.util.concurrent.ConcurrentHashMap@", "new java.lang.Object()"),
                "EnumMap" => ("@java.util.EnumMap@", "null"),
                "WeakHashMap" => ("@java.util.WeakHashMap@", "null"),
                "IdentityHashMap" => ("@java.util.IdentityHashMap@", "null"),
                _ => ("", "null"),
            };
            let value = match args.get(1) {
                Some(v) => self.sample(v, ctx),
                None => empty.to_owned(),
            };
            return Some(format!("(#{class}{{\"{MAP_KEY}\": {value}}})"));
        }
        if COLLECTIONS.contains(&simple) {
            let element = args.first().map(|arg| self.sample(arg, ctx));
            let built = |var: &str, class: &str| match &element {
                Some(v) => format!("(#{var}=new {class}(),#{var}.add({v}),#{var})"),
                None => format!("(#{var}=new {class}(),#{var})"),
            };
            return Some(match simple {
                "LinkedList" => built("list", "java.util.LinkedList"),
                "Vector" => built("vector", "java.util.Vector"),
                "Stack" => built("stack", "java.util.Stack"),
                "CopyOnWriteArrayList" => built("list", "java.util.concurrent.CopyOnWriteArrayList"),
                "TreeSet" | "SortedSet" => built("set", "java.util.TreeSet"),
                "LinkedHashSet" => built("set", "java.util.LinkedHashSet"),
                "Set" | "HashSet" | "EnumSet" => built("set", "java.util.HashSet"),
                // `List`, `ArrayList`, `Collection`, `Queue`, …: an OGNL list literal.
                _ => match &element {
                    Some(v) => format!("{{{v}}}"),
                    None => "{}".to_owned(),
                },
            });
        }
        None
    }

    /// `@a.b.Order@ASC`: an enum parameter names its first constant, as in arthas-idea-plugin.
    fn enum_constant(&mut self, base: &str) -> Option<String> {
        if base.starts_with("java.") {
            return None;
        }
        let source = self.sources.source(base)?;
        let chain: Vec<&str> = base.rsplit('.').next().unwrap_or("").split('$').collect();
        if source.type_kind(&chain) != Some(crate::java::ClassKind::Enum) {
            return None;
        }
        Some(match source.enum_constant_names(&chain).first() {
            Some(name) => format!("@{base}@{name}"),
            None => "null".to_owned(),
        })
    }

    fn value(&mut self, raw: &str, ctx: &Source, depth: usize) -> Value {
        if depth > 12 {
            return Value::Null;
        }
        let raw = raw.trim();
        let raw = raw.strip_prefix("? extends ").or_else(|| raw.strip_prefix("? super ")).unwrap_or(raw);
        if let Some(elem) = raw.strip_suffix("...").or_else(|| raw.strip_suffix("[]")) {
            return Value::List(vec![self.value(elem, ctx, depth + 1)]);
        }
        let (base, args) = ctx.resolve_generics(raw);
        if let Some(v) = basic(&base) {
            return v;
        }
        let simple = base.rsplit('.').next().unwrap_or("");
        if simple == "Class" {
            return Value::Str(args.first().map(|a| ctx.resolve_generics(a).0).unwrap_or_else(|| "java.lang.Class".into()));
        }
        if !base.starts_with("java.") {
            return self.project_type(&base, depth);
        }
        if COLLECTIONS.contains(&simple) {
            return match args.first().map(|a| self.value(a, ctx, depth + 1)) {
                Some(v) if v != Value::Null => Value::List(vec![v]),
                _ => Value::List(Vec::new()),
            };
        }
        if MAPS.contains(&simple) {
            return Value::Object(Vec::new());
        }
        match jdk_ognl(&base) {
            Some(o) => Value::Ognl(o.to_owned()),
            None => Value::Null,
        }
    }

    /// A type of the project: the object of its instance fields, including inherited fields.
    fn project_type(&mut self, base: &str, depth: usize) -> Value {
        if self.expanding.iter().any(|t| t == base) {
            return Value::Null;
        }
        let Some(source) = self.sources.source(base) else {
            // Keep the typed invocation when the parameter's source is outside the
            // OpenIDEA projects (for example, a dependency's jar). The fields cannot be
            // recovered without that source, but `null` would change the method call
            // semantics and is less useful than an empty DTO.
            if !self.missing.iter().any(|t| t == base) {
                self.missing.push(base.to_owned());
            }
            return if depth == 0 { Value::Object(Vec::new()) } else { Value::Null };
        };
        let chain: Vec<&str> = base.rsplit('.').next().unwrap_or("").split('$').collect();
        if source.type_kind(&chain) == Some(crate::java::ClassKind::Enum) {
            return source
                .enum_constant_names(&chain)
                .first()
                .cloned()
                .map(Value::Str)
                .unwrap_or(Value::Null);
        }

        self.expanding.push(base.to_owned());
        let mut fields = self.project_fields(&source, &chain, depth);
        self.expanding.pop();
        // A type with nothing to fill is `{}` as a parameter and left out as a field.
        if fields.is_empty() && depth > 0 {
            Value::Null
        } else {
            Value::Object(std::mem::take(&mut fields))
        }
    }

    fn project_fields(&mut self, source: &Source, chain: &[&str], depth: usize) -> Vec<(String, Value)> {
        let mut fields = Vec::new();
        for f in source.fields(chain) {
            if let Some((name, v)) = self.field_value(&f, source, depth) {
                fields.push((name, v));
            }
        }
        if let Some(parent) = source.super_type(chain) {
            if !self.expanding.iter().any(|t| t == &parent) {
                if let Some(parent_source) = self.sources.source(&parent) {
                    let parent_chain: Vec<&str> = parent.rsplit('.').next().unwrap_or("").split('$').collect();
                    self.expanding.push(parent.clone());
                    fields.extend(self.project_fields(&parent_source, &parent_chain, depth));
                    self.expanding.pop();
                }
            }
        }
        fields
    }

    fn field_value(&mut self, f: &FieldInfo, source: &Source, depth: usize) -> Option<(String, Value)> {
        if f.is_static || f.is_transient {
            return None;
        }
        let value = match &f.literal {
            Some(Literal::Str(s)) => Value::Str(s.clone()),
            Some(Literal::Int(n)) => Value::Num(n.clone()),
            // The Idea plugin uses a truthy sample for boolean fields, even when the
            // Java declaration initializes one to `false`; this keeps query flags
            // such as ignorePage/ignoreCount useful in generated Arthas expressions.
            Some(Literal::Bool(_)) => Value::Bool(true),
            None => json_field_value(self, &f.raw, source, depth),
        };
        (value != Value::Null).then(|| (f.name.clone(), value))
    }
}

/// `(new long[]{0L})` for primitive arrays in a method call (arthas-idea-plugin).
fn primitive_array_literal(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let elem = raw.strip_suffix("[]")?;
    Some(match elem {
        "long" => "(new long[]{0L})".into(),
        "int" => "(new int[]{0})".into(),
        "byte" => "(new byte[]{0})".into(),
        "short" => "(new short[]{0})".into(),
        "boolean" => "(new boolean[]{true})".into(),
        "char" => "(new char[]{'c'})".into(),
        "float" => "(new float[]{0F})".into(),
        "double" => "(new double[]{0D})".into(),
        _ => return None,
    })
}

fn json_field_value(sampler: &mut Sampler<'_>, raw: &str, source: &Source, depth: usize) -> Value {
    let (base, _) = source.resolve_generics(raw);
    match base.as_str() {
        "long" | "java.lang.Long" => Value::Num("0".into()),
        "int" | "byte" | "short" | "java.lang.Integer" | "java.lang.Byte" | "java.lang.Short" => Value::Num("0".into()),
        "float" | "java.lang.Float" => Value::Num("0".into()),
        "double" | "java.lang.Double" => Value::Num("0".into()),
        "boolean" | "java.lang.Boolean" => Value::Bool(true),
        "java.math.BigDecimal" => Value::Num("1".into()),
        "java.math.BigInteger" => Value::Num("0".into()),
        "java.util.Date" | "java.sql.Date" | "java.sql.Timestamp" => Value::Num(sampler.now_millis.clone()),
        _ => sampler.value(raw, source, depth + 1),
    }
}

fn basic(base: &str) -> Option<Value> {
    Some(match base {
        "boolean" | "java.lang.Boolean" => Value::Bool(true),
        "java.lang.String" => Value::Str(" ".into()),
        "int" | "byte" | "short" | "java.lang.Integer" | "java.lang.Byte" | "java.lang.Short" => Value::Num("0".into()),
        "long" | "java.lang.Long" => Value::Ognl("0L".into()),
        "double" | "java.lang.Double" => Value::Ognl("0D".into()),
        "float" | "java.lang.Float" => Value::Ognl("0F".into()),
        "char" => Value::Ognl("'c'".into()),
        _ => return None,
    })
}

fn current_time_millis() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().to_string())
        .unwrap_or_else(|_| "0".into())
}

/// `(#p=new java.util.Date(),#p)`: the JDK types arthas-idea-plugin fills with an expression.
fn jdk_ognl(base: &str) -> Option<&'static str> {
    Some(match base {
        "java.math.BigDecimal" => "(#p=@java.math.BigDecimal@valueOf(1L),#p)",
        "java.math.BigInteger" => "(#p=new java.math.BigInteger(\"0\"),#p)",
        "java.util.Date" => "(#p=new java.util.Date(),#p)",
        "java.sql.Timestamp" => "(#p=new java.sql.Timestamp(@java.lang.System@currentTimeMillis()),#p)",
        "java.sql.Date" => "(#p=new java.sql.Date(@java.lang.System@currentTimeMillis()),#p)",
        "java.util.UUID" => "(#p=@java.util.UUID@randomUUID(),#p)",
        "java.time.LocalDateTime" => "(#p=@java.time.LocalDateTime@now(),#p)",
        "java.time.LocalDate" => "(#p=@java.time.LocalDate@now(),#p)",
        "java.time.Instant" => "(#p=@java.time.Instant@now(),#p)",
        _ => return None,
    })
}

fn json(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Str(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
        Value::Ognl(o) => format!("\"{}\"", o.replace('\\', "\\\\").replace('"', "\\\"")),
        Value::Num(n) => n.clone(),
        Value::Bool(b) => b.to_string(),
        Value::List(items) => format!("[{}]", items.iter().map(json).collect::<Vec<_>>().join(",")),
        Value::Object(fields) => {
            format!("{{{}}}", fields.iter().map(|(k, v)| format!("\"{k}\":{}", json(v))).collect::<Vec<_>>().join(","))
        }
    }
}

/// The sources of the open projects: `<package path>/<Type>.java`, found anywhere in them.
///
/// A controller in one module (`wms-web`) is routinely used with DTOs and query objects of
/// another one (`wms-is`, `framework`), and OpenIDEA opens each module as its own project.
/// Searching only the invoking window's project therefore finds no source for them and the
/// sample JSON comes out empty, so every open project is searched — the invoking one first.
///
/// A module that is neither open nor a workspace member is out of reach of `project.read`
/// (an attached Maven module of an open project is not readable either), so the directories
/// above the invoking project are searched on disk as a last resort, which needs an
/// `fs.read` grant for them.
pub struct ProjectSources {
    projects: Vec<openidea_plugin::host::Project>,
    cache: HashMap<String, Option<String>>,
    /// The directories above the invoking project: a sibling module lives in one of them.
    roots: Vec<String>,
    /// The roots whose listing was refused for lack of an `fs.read` grant.
    denied: Vec<String>,
    disk: Option<Box<dyn Disk>>,
    /// Directory listings and file texts read from disk, kept for the whole command.
    listings: HashMap<String, Option<Vec<(String, FileKind)>>>,
    texts: HashMap<String, Option<String>>,
}

impl ProjectSources {
    /// Every open project: the invoking window's first, then the others.
    pub fn open() -> Self {
        let mut projects: Vec<openidea_plugin::host::Project> = Vec::new();
        let mut roots: Vec<String> = Vec::new();
        let invoking = openidea_plugin::host::invoking_project();
        let others = openidea_plugin::host::projects().unwrap_or_default();
        for project in invoking.into_iter().chain(others) {
            let root = project.root().unwrap_or_default();
            if !roots.contains(&root) {
                roots.push(root);
                projects.push(project);
            }
        }
        let above = roots.first().map(|root| ancestors(root)).unwrap_or_default();
        ProjectSources {
            projects,
            cache: HashMap::new(),
            roots: above,
            denied: Vec::new(),
            disk: Some(Box::new(HostDisk)),
            listings: HashMap::new(),
            texts: HashMap::new(),
        }
    }

    /// The source of `fqn` in one project, by package path, simple name, declaration text
    /// and finally the symbol index: each step covers what the previous one can miss.
    fn find_in(&self, project: &openidea_plugin::host::Project, fqn: &str) -> Option<String> {
        let (top, _) = fqn.split_once('$').unwrap_or((fqn, ""));
        let package = package_of(top);
        let file = format!("{}.java", top.replace('.', "/"));
        if let Some(text) = read_matching(project, &format!("**/{file}"), package) {
            return Some(text);
        }
        let Some(simple) = top.rsplit('.').next().filter(|name| name.len() > 2) else {
            return None;
        };
        if let Some(text) = read_matching(project, &format!("**/{simple}.java"), package) {
            return Some(text);
        }
        if let Some(text) = search_by_declaration(project, simple, package) {
            return Some(text);
        }
        search_by_symbols(project, simple, package)
    }

    /// The source of `fqn` in the modules on disk that no open project covers. A granted
    /// root that was searched without a hit ends the search: a wider one repeats it.
    fn find_on_disk(&mut self, fqn: &str) -> Option<String> {
        let Some(disk) = self.disk.take() else { return None };
        let (top, _) = fqn.split_once('$').unwrap_or((fqn, ""));
        let package = package_of(top).to_owned();
        let rel = format!("{}.java", top.replace('.', "/"));
        let mut found = None;
        let mut refused = Vec::new();
        for root in self.roots.clone() {
            match scan(&*disk, &mut self.listings, &mut self.texts, &root, &rel, &package) {
                Ok(Some(text)) => {
                    found = Some(text);
                    break;
                }
                Ok(None) => break,
                Err(Denied) => refused.push(root),
            }
        }
        self.disk = Some(disk);
        for root in refused {
            if !self.denied.contains(&root) {
                self.denied.push(root);
            }
        }
        found
    }
}

impl Sources for ProjectSources {
    fn source(&mut self, fqn: &str) -> Option<Source> {
        if let Some(cached) = self.cache.get(fqn) {
            return cached.as_ref().map(|t| Source::new(t));
        }
        let in_projects = self.projects.iter().find_map(|project| self.find_in(project, fqn));
        let found = match in_projects {
            Some(text) => Some(text),
            None => self.find_on_disk(fqn),
        };
        self.cache.insert(fqn.to_owned(), found.clone());
        found.map(|t| Source::new(&t))
    }

    fn denied_roots(&self) -> &[String] {
        &self.denied
    }
}

/// Files outside the open projects, read through an `fs.read` grant.
pub trait Disk {
    /// The entries of a directory, `None` when it is not one or does not exist.
    fn entries(&self, path: &str) -> Result<Option<Vec<(String, FileKind)>>, Denied>;
    /// The text of a file, `None` when it is not a readable text file.
    fn text(&self, path: &str) -> Result<Option<String>, Denied>;
}

/// No `fs.read` grant covers the path.
#[derive(Debug, PartialEq, Eq)]
pub struct Denied;

struct HostDisk;

impl Disk for HostDisk {
    fn entries(&self, path: &str) -> Result<Option<Vec<(String, FileKind)>>, Denied> {
        match openidea_plugin::host::fs::read_dir(path) {
            Ok(entries) => Ok(Some(entries.into_iter().map(|e| (e.name, e.kind)).collect())),
            Err(openidea_plugin::Error::Denied(_)) => Err(Denied),
            Err(_) => Ok(None),
        }
    }

    fn text(&self, path: &str) -> Result<Option<String>, Denied> {
        match openidea_plugin::host::fs::read_file(path) {
            Ok(text) => Ok(Some(text)),
            Err(openidea_plugin::Error::Denied(_)) => Err(Denied),
            Err(_) => Ok(None),
        }
    }
}

/// The directories above `root`, nearest first: a sibling module lives in one of them.
fn ancestors(root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut path = root.trim_end_matches(['/', '\\']);
    for _ in 0..3 {
        let Some(cut) = path.rfind(['/', '\\']) else { break };
        if cut == 0 {
            break;
        }
        path = &path[..cut];
        out.push(path.to_owned());
    }
    out
}

/// Directories that hold no sources of their own: build output, and the `src` tree itself,
/// whose files are found from the module directory above it.
const SKIP_DIRS: &[&str] = &[
    "src", "target", "build", "out", "dist", "node_modules", "resources", "bin", "logs", "docs", "test", "tmp",
];
/// `module/submodule/src/main/java` is two levels below the workspace root; one more
/// covers a module nested in a group.
const MAX_DEPTH: usize = 3;
/// A bound on the host calls one lookup may spend on a tree it does not know.
const MAX_DIRS: usize = 700;

/// The file `rel` (a package path such as `a/b/C.java`) under `root`, by walking the module
/// directories breadth first, nearest first.
fn scan(
    disk: &dyn Disk,
    listings: &mut HashMap<String, Option<Vec<(String, FileKind)>>>,
    texts: &mut HashMap<String, Option<String>>,
    root: &str,
    rel: &str,
    package: &str,
) -> Result<Option<String>, Denied> {
    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    queue.push_back((root.trim_end_matches(['/', '\\']).to_owned(), 0));
    let mut visited = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        visited += 1;
        if visited > MAX_DIRS {
            break;
        }
        let Some(entries) = entries_of(disk, listings, &dir)? else { continue };
        let has = |name: &str| entries.iter().any(|(n, _)| n == name);
        if has("src") {
            for layout in ["src/main/java", "src/test/java"] {
                if let Some(text) = source_at(disk, texts, &format!("{dir}/{layout}/{rel}"), package)? {
                    return Ok(Some(text));
                }
            }
        }
        if let Some(first) = rel.split('/').next().filter(|part| !part.is_empty()) {
            if has(first) {
                if let Some(text) = source_at(disk, texts, &format!("{dir}/{rel}"), package)? {
                    return Ok(Some(text));
                }
            }
        }
        if depth < MAX_DEPTH {
            let mut subdirs: Vec<&String> = entries
                .iter()
                .filter(|(name, kind)| *kind == FileKind::Directory && !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()))
                .map(|(name, _)| name)
                .collect();
            // The module of a type is often named after its package (`wms-is` for
            // `com.wumart.scm.wms.is…`): look there first.
            subdirs.sort_by_cached_key(|name| std::cmp::Reverse(score(name, package)));
            for name in subdirs {
                queue.push_back((format!("{dir}/{name}"), depth + 1));
            }
        }
    }
    Ok(None)
}

/// How likely `name` holds `package`: its parts (`wms-is` → `wms`, `is`) appearing in it.
fn score(name: &str, package: &str) -> usize {
    name.split(['-', '_', '.']).filter(|part| part.len() > 1 && package.contains(part)).count()
}

fn entries_of(
    disk: &dyn Disk,
    listings: &mut HashMap<String, Option<Vec<(String, FileKind)>>>,
    dir: &str,
) -> Result<Option<Vec<(String, FileKind)>>, Denied> {
    if let Some(cached) = listings.get(dir) {
        return Ok(cached.clone());
    }
    let entries = disk.entries(dir)?;
    listings.insert(dir.to_owned(), entries.clone());
    Ok(entries)
}

fn source_at(
    disk: &dyn Disk,
    texts: &mut HashMap<String, Option<String>>,
    path: &str,
    package: &str,
) -> Result<Option<String>, Denied> {
    if !texts.contains_key(path) {
        let text = disk.text(path)?;
        texts.insert(path.to_owned(), text);
    }
    Ok(texts
        .get(path)
        .and_then(|text| text.as_ref())
        .filter(|text| is_package_source(text, package))
        .cloned())
}

/// The first file matching `glob` whose `package` declaration is the wanted one.
fn read_matching(project: &openidea_plugin::host::Project, glob: &str, package: &str) -> Option<String> {
    let paths = project.find_files(glob, 128).ok()?;
    paths.into_iter().find_map(|path| {
        let text = project.read_file(&path).ok()?;
        is_package_source(&text, package).then_some(text)
    })
}

fn search_by_declaration(project: &openidea_plugin::host::Project, simple: &str, package: &str) -> Option<String> {
    let search = openidea_plugin::TextQuery {
        pattern: simple.to_owned(),
        case_sensitive: true,
        whole_word: true,
        include: vec!["**/*.java".into()],
        ..Default::default()
    };
    let matches = project.search_text(&search, 128).ok()?.matches;
    matches.into_iter().find_map(|matched| {
        let text = project.read_file(&matched.location.path).ok()?;
        is_package_source(&text, package).then_some(text)
    })
}

/// The symbol index knows the declarations even when the file search skips the module.
fn search_by_symbols(project: &openidea_plugin::host::Project, simple: &str, package: &str) -> Option<String> {
    let symbols = project.symbols(simple, 64).ok()?;
    symbols.into_iter().filter(|symbol| symbol.name == simple).find_map(|symbol| {
        let path = symbol.location.path;
        if !path.ends_with(".java") {
            return None;
        }
        let text = project.read_file(&path).ok()?;
        is_package_source(&text, package).then_some(text)
    })
}

fn is_package_source(text: &str, package: &str) -> bool {
    let wanted = format!("package {package}");
    text.lines().any(|line| {
        // A UTF-8 BOM is not whitespace for `trim`.
        let line = line.trim_start_matches('\u{feff}').trim();
        let Some(rest) = line.strip_prefix(&wanted) else { return false };
        rest.trim_start().starts_with(';') || rest.trim().is_empty()
    })
}

fn package_of(fqn: &str) -> &str {
    fqn.rsplit_once('.').map(|(p, _)| p).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{split_generics, Source};

    struct Map(HashMap<&'static str, &'static str>);

    impl Sources for Map {
        fn source(&mut self, fqn: &str) -> Option<Source> {
            self.0.get(fqn).map(|t| Source::new(t))
        }
    }

    const FREEZE_REQ: &str = "package com.wumart.req;\
        public class FreezeReq { private FreezeMetaDTO freezeMetaDTO; private List<FreezeItemDTO> freezeItemList; public static int CACHE; private transient int t; }";
    const META: &str = "package com.wumart.req; public class FreezeMetaDTO { private Long merchantId = 0L; private Integer whId; }";

    #[test]
    fn a_project_type_becomes_the_json_of_its_fields() {
        let src = Source::new("package p; class A { void f(com.wumart.req.FreezeReq q) {} }");
        let sources = Map(HashMap::from([
            ("com.wumart.req.FreezeReq", FREEZE_REQ),
            ("com.wumart.req.FreezeMetaDTO", META),
        ]));
        let mut sampler = Sampler::new(Box::new(sources), JsonLib::Fastjson);
        let out = sampler.sample("com.wumart.req.FreezeReq", &src);
        assert_eq!(
            out,
            "@com.alibaba.fastjson.JSON@parseObject(\"{\\\"freezeMetaDTO\\\":{\\\"merchantId\\\":0,\\\"whId\\\":0}}\",@com.wumart.req.FreezeReq@class)"
        );
    }

    #[test]
    fn jdk_types_get_a_value_of_their_own() {
        let src = Source::new("package p; class A {}");
        let mut s = Sampler::new(Box::new(NoSources), JsonLib::Fastjson);
        assert_eq!(s.sample("int", &src), "0");
        assert_eq!(s.sample("java.math.BigDecimal", &src), "(#p=@java.math.BigDecimal@valueOf(1L),#p)");
        // Collections, maps and `Class<T>` in an expression, as arthas-idea-plugin writes them.
        assert_eq!(s.sample("java.util.Map<String, Object>", &src), "(#{\"key\": null})");
        assert_eq!(s.sample("java.util.TreeMap<String, String>", &src), "(#@java.util.TreeMap@{\"key\": \" \"})");
        assert_eq!(s.sample("Class<Foo>", &src), "(@p.Foo@class)");
        assert_eq!(s.sample("java.util.List<java.lang.String>", &src), "{\" \"}");
        assert_eq!(s.sample("java.util.List", &src), "{}");
        assert_eq!(s.sample("java.util.Set<Long>", &src), "(#set=new java.util.HashSet(),#set.add(0L),#set)");
        assert_eq!(s.sample("java.util.LinkedList<Long>", &src), "(#list=new java.util.LinkedList(),#list.add(0L),#list)");
        assert_eq!(s.sample("java.lang.Object", &src), "null");
    }

    #[test]
    fn an_enum_parameter_names_its_first_constant() {
        let src = Source::new("package p; class A {}");
        let sources = Map(HashMap::from([(
            "com.example.OrderType",
            "package com.example; public enum OrderType { Asc, Desc }",
        )]));
        let mut s = Sampler::new(Box::new(sources), JsonLib::Fastjson);
        assert_eq!(s.sample("com.example.OrderType", &src), "@com.example.OrderType@Asc");
    }

    #[test]
    fn an_object_array_holds_one_sample_of_its_component() {
        let src = Source::new("package p; class A {}");
        let mut s = Sampler::new(Box::new(NoSources), JsonLib::Fastjson);
        assert_eq!(s.sample("java.lang.String[]", &src), "(new java.lang.String[]{\" \"})");
    }

    #[test]
    fn project_sources_build_nested_dto_json_in_nested_module_paths() {
        let mock = openidea_plugin::mock::MockHost::install();
        mock.add_file(
            "wms-is/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/dto/freeze/FreezeReqDTO.java",
            "package com.wumart.scm.wms.is.api.dto.freeze; import java.util.List; public class FreezeReqDTO { private FreezeMetaDTO freezeMetaDTO; private List<FreezeItemDTO> freezeItemList; }",
        );
        mock.add_file(
            "wms-is/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/dto/freeze/FreezeMetaDTO.java",
            "package com.wumart.scm.wms.is.api.dto.freeze; public class FreezeMetaDTO { private Long merchantId; private String reasonCode; }",
        );
        mock.add_file(
            "wms-is/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/dto/freeze/FreezeItemDTO.java",
            "package com.wumart.scm.wms.is.api.dto.freeze; import java.math.BigDecimal; public class FreezeItemDTO { private Long stockId; private BigDecimal qty; }",
        );
        let mut sources = ProjectSources::open();
        let ctx = Source::new(
            "package com.wumart.scm.wms.is.service.impl.freeze; import com.wumart.scm.wms.is.api.dto.freeze.*; import java.util.*; class FreezeServiceImpl {}",
        );
        assert_eq!(
            sources
                .source("com.wumart.scm.wms.is.api.dto.freeze.FreezeReqDTO")
                .unwrap()
                .fields(&["FreezeReqDTO"])[0]
                .name,
            "freezeMetaDTO"
        );
        let mut sampler = Sampler::new(Box::new(sources), JsonLib::Fastjson);
        assert_eq!(
            sampler.sample("FreezeReqDTO", &ctx),
            "@com.alibaba.fastjson.JSON@parseObject(\"{\\\"freezeMetaDTO\\\":{\\\"merchantId\\\":0,\\\"reasonCode\\\":\\\" \\\"},\\\"freezeItemList\\\":[{\\\"stockId\\\":0,\\\"qty\\\":1}]}\",@com.wumart.scm.wms.is.api.dto.freeze.FreezeReqDTO@class)"
        );
    }

    #[test]
    fn actual_grs_query_sources_generate_the_full_typed_json() {
        let mock = openidea_plugin::mock::MockHost::install();
        mock.add_file(
            "wms-is/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java",
            include_str!("../../wms-is/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java"),
        );
        mock.add_file(
            "framework/core/src/main/java/com/wumart/scm/framework/core/arch/service/contract/BaseQuery.java",
            include_str!("../../framework/core/src/main/java/com/wumart/scm/framework/core/arch/service/contract/BaseQuery.java"),
        );
        mock.add_file(
            "framework/core/src/main/java/com/wumart/scm/framework/core/support/query/PageRequest.java",
            include_str!("../../framework/core/src/main/java/com/wumart/scm/framework/core/support/query/PageRequest.java"),
        );
        let mut sampler = Sampler::new(Box::new(ProjectSources::open()), JsonLib::Fastjson);
        let ctx = Source::new("package p; class C {}");
        let out = sampler.sample(
            "com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery",
            &ctx,
        );
        for field in [
            r#"\"whId\":0"#,
            r#"\"pickTaskNoList\":[\" \"]"#,
            r#"\"creditNoteTriggerTime\":"#,
            r#"\"id\":0"#,
            r#"\"selectedColumnList\":[\" \"]"#,
            r#"\"orderByFields\":[{\"field\":\" \",\"orderType\":\"Asc\"}]"#,
            r#"\"toIgnoreIdSorting\":true"#,
            r#"\"ignorePage\":true"#,
            r#"\"ignoreCount\":true"#,
            r#"\"curPage\":0"#,
            r#"\"pageSize\":0"#,
            r#"\"startIdForPage\":0"#,
        ] {
            assert!(out.contains(field), "missing {field} in {out}");
        }
    }

    #[test]
    fn a_type_of_another_open_project_is_found() {
        // The controller is in `wms-web`, the query object in `wms-is` and its base class in
        // `framework`: three projects, as OpenIDEA opens one project per module.
        let mock = openidea_plugin::mock::MockHost::install();
        mock.add_project("/other");
        mock.add_file(
            "/other/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java",
            "package com.wumart.scm.wms.is.api.query.grs;\
             import com.wumart.scm.framework.core.arch.service.contract.BaseQuery;\
             public class GrsPickTaskQuery extends BaseQuery { private Long whId; private String pickTaskNo; }",
        );
        mock.add_file(
            "/other/framework/core/src/main/java/com/wumart/scm/framework/core/arch/service/contract/BaseQuery.java",
            "package com.wumart.scm.framework.core.arch.service.contract;\
             import java.util.List;\
             public abstract class BaseQuery { private Long id; private List<String> selectedColumnList; }",
        );
        let mut sampler = Sampler::new(Box::new(ProjectSources::open()), JsonLib::Fastjson);
        let ctx = Source::new(
            "package com.wumart.scm.wms.web.controller.grs;\
             import com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery; class C {}",
        );
        let out = sampler.sample("com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery", &ctx);
        assert!(out.contains(r#"\"whId\":0"#), "{out}");
        assert!(out.contains(r#"\"pickTaskNo\":\" \""#), "{out}");
        assert!(out.contains(r#"\"id\":0"#), "{out}");
        assert!(out.contains(r#"\"selectedColumnList\":[\" \"]"#), "{out}");
        assert!(sampler.missing().is_empty(), "{:?}", sampler.missing());
    }

    #[test]
    fn a_type_of_a_module_that_is_not_open_is_read_from_disk() {
        // `wms-is` and `framework` are neither open nor workspace members: `project.read`
        // cannot reach them, so the sources come from the directories above the project.
        let mock = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "editor.read", "clipboard", "fs.read:/w"]);
        mock.set_project_root(Some("/w/wms-web"));
        mock.add_external_file(
            "/w/wms-is/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java",
            "package com.wumart.scm.wms.is.api.query.grs;\
             import com.wumart.scm.framework.core.arch.service.contract.BaseQuery;\
             public class GrsPickTaskQuery extends BaseQuery { private Long whId; private String pickTaskNo; }",
        );
        mock.add_external_file(
            "/w/framework/core/src/main/java/com/wumart/scm/framework/core/arch/service/contract/BaseQuery.java",
            "package com.wumart.scm.framework.core.arch.service.contract;\
             public abstract class BaseQuery { private Long id; }",
        );
        let mut sampler = Sampler::new(Box::new(ProjectSources::open()), JsonLib::Fastjson);
        let ctx = Source::new("package p; class C {}");
        let out = sampler.sample("com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery", &ctx);
        assert!(out.contains(r#"\"whId\":0"#), "{out}");
        assert!(out.contains(r#"\"pickTaskNo\":\" \""#), "{out}");
        assert!(out.contains(r#"\"id\":0"#), "{out}");
        assert!(sampler.missing().is_empty(), "{:?}", sampler.missing());
        assert!(sampler.denied_roots().is_empty(), "{:?}", sampler.denied_roots());
    }

    #[test]
    fn a_missing_fs_grant_is_reported() {
        let mock = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "editor.read", "clipboard"]);
        mock.set_project_root(Some("/w/wms-web"));
        let mut sources = ProjectSources::open();
        assert!(sources.source("com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery").is_none());
        assert_eq!(sources.denied_roots(), ["/w".to_owned()]);
    }

    #[test]
    fn project_type_includes_query_base_fields_nested_order_entry_and_enum_value() {
        let src = Source::new("package p; class C {}");
        let query = r#"package q;
            import java.util.Date;
            import java.util.List;
            import com.example.BaseQuery;
            class Query extends BaseQuery {
                private Long whId;
                private List<String> pickTaskNoList;
                private Date createdTimeFrom;
            }
        "#;
        let base = r#"package com.example;
            import java.util.List;
            class BaseQuery extends PageRequest {
                private Long id;
                private List<String> selectedColumnList = new java.util.ArrayList<>();
                private List<OrderByEntry> orderByFields;
                private boolean toIgnoreIdSorting = false;
                private boolean enableWildcard = true;
                static class OrderByEntry {
                    private String field;
                    private OrderType orderType;
                }
                enum OrderType { Asc, Desc }
            }
        "#;
        let page = r#"package com.example;
            class PageRequest {
                private Integer curPage;
                private Integer pageSize;
            }
        "#;
        let sources = Map(HashMap::from([
            ("q.Query", query),
            ("com.example.BaseQuery", base),
            ("com.example.BaseQuery$OrderByEntry", base),
            ("com.example.BaseQuery$OrderType", base),
            ("com.example.PageRequest", page),
        ]));
        let mut sampler = Sampler::new(Box::new(sources), JsonLib::Fastjson);
        let out = sampler.sample("q.Query", &src);
        assert!(out.contains(r#"\"whId\":0"#));
        assert!(out.contains(r#"\"pickTaskNoList\":[\" \"]"#));
        assert!(out.contains(r#"\"createdTimeFrom\":"#));
        assert!(out.contains(r#"\"id\":0"#));
        assert!(out.contains(r#"\"orderByFields\":[{\"field\":\" \",\"orderType\":\"Asc\"}]"#));
        assert!(out.contains(r#"\"curPage\":0"#));
        assert!(out.contains(r#"\"pageSize\":0"#));
    }

    #[test]
    fn generics_split() {
        assert_eq!(split_generics("Map<String, List<Item>>"), ("Map", vec!["String", "List<Item>"]));
        assert_eq!(split_generics("int[]"), ("int[]", vec![]));
    }
}

//! Sample values for parameters and fields, built as arthas-idea-plugin builds them: a
//! type of the project becomes the JSON of its fields, parsed into the object at run
//! time; JDK types get a value of their own. Everything here is a starting point for
//! the user to edit.

use std::collections::HashMap;

use crate::java::{FieldInfo, Literal, Source};

/// The sources of the project's types. `fqn` is `a.b.Outer$Inner`.
pub trait Sources {
    fn source(&mut self, fqn: &str) -> Option<Source>;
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

pub struct Sampler<'a> {
    sources: Box<dyn Sources + 'a>,
    json: JsonLib,
    /// `a.b.X` for every type being expanded, to stop at a circular field.
    expanding: Vec<String>,
}

impl<'a> Sampler<'a> {
    pub fn new(sources: Box<dyn Sources + 'a>, json: JsonLib) -> Self {
        Sampler { sources, json, expanding: Vec::new() }
    }

    /// The text of a sample value for a parameter or field of type `raw`, written in `ctx`.
    pub fn sample(&mut self, raw: &str, ctx: &Source) -> String {
        if let Some(expr) = primitive_array_literal(raw) {
            return expr;
        }
        let value = self.value(raw, ctx, 0);
        match &value {
            Value::Object(_) | Value::List(_) => {
                let (base, _) = ctx.resolve_generics(raw);
                let text = json(&value).replace('\\', "\\\\").replace('"', "\\\"");
                self.json.parse(&text, &format!("@{base}@class"))
            }
            Value::Str(s) => format!("\"{s}\""),
            Value::Ognl(o) => o.clone(),
            _ => json(&value),
        }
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

    /// A type of the project: the object of its instance fields.
    fn project_type(&mut self, base: &str, depth: usize) -> Value {
        if self.expanding.iter().any(|t| t == base) {
            return Value::Null;
        }
        let Some(source) = self.sources.source(base) else { return Value::Null };
        let chain: Vec<&str> = base.rsplit('.').next().unwrap_or("").split('$').collect();
        self.expanding.push(base.to_owned());
        let mut fields = Vec::new();
        for f in source.fields(&chain) {
            if let Some((name, v)) = self.field_value(&f, &source, depth) {
                fields.push((name, v));
            }
        }
        self.expanding.pop();
        // A type with nothing to fill is `{}` as a parameter and left out as a field.
        if fields.is_empty() && depth > 0 {
            Value::Null
        } else {
            Value::Object(fields)
        }
    }

    fn field_value(&mut self, f: &FieldInfo, source: &Source, depth: usize) -> Option<(String, Value)> {
        if f.is_static || f.is_transient {
            return None;
        }
        let value = match &f.literal {
            Some(Literal::Str(s)) => Value::Str(s.clone()),
            Some(Literal::Int(n)) => Value::Num(n.clone()),
            Some(Literal::Bool(b)) => Value::Bool(*b),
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

/// The sources of the open project: `<package path>/<Type>.java`, found anywhere in it.
pub struct ProjectSources {
    project: Option<openidea_plugin::host::Project>,
    cache: HashMap<String, Option<String>>,
}

impl ProjectSources {
    pub fn new(project: Option<openidea_plugin::host::Project>) -> Self {
        ProjectSources { project, cache: HashMap::new() }
    }
}

impl Sources for ProjectSources {
    fn source(&mut self, fqn: &str) -> Option<Source> {
        if let Some(cached) = self.cache.get(fqn) {
            return cached.as_ref().map(|t| Source::new(t));
        }
        let mut found = self.find(fqn);
        if found.is_none() {
            if let Some(simple) = fqn.rsplit('.').next() {
                if simple.len() > 2 {
                    found = self.find_by_simple_name(simple);
                }
            }
        }
        self.cache.insert(fqn.to_owned(), found.clone());
        found.map(|t| Source::new(&t))
    }
}

impl ProjectSources {
    fn find_by_simple_name(&self, simple: &str) -> Option<String> {
        let project = self.project.as_ref()?;
        let file = format!("{simple}.java");
        let path = project.find_files(&format!("**/{file}"), 16).ok()?.into_iter().find(|p| {
            project.read_file(p).ok().filter(|text| text.contains(&format!("class {simple}")) || text.contains(&format!("interface {simple}"))).is_some()
        })?;
        project.read_file(&path).ok()
    }

    fn find(&self, fqn: &str) -> Option<String> {
        let project = self.project.as_ref()?;
        let (top, _) = fqn.split_once('$').unwrap_or((fqn, ""));
        let file = format!("{}.java", top.replace('.', "/"));
        let path = project.find_files(&format!("**/{file}"), 8).ok()?.into_iter().find(|p| {
            project.read_file(p).ok().filter(|text| text.contains(&format!("package {}", package_of(top)))).is_some()
        })?;
        project.read_file(&path).ok()
    }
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
        assert_eq!(s.sample("java.util.Map<String, Object>", &src), "@com.alibaba.fastjson.JSON@parseObject(\"{}\",@java.util.Map@class)");
        assert_eq!(s.sample("Class<Foo>", &src), "\"p.Foo\"");
        assert_eq!(s.sample("java.util.List<java.lang.String>", &src), "@com.alibaba.fastjson.JSON@parseObject(\"[\\\" \\\"]\",@java.util.List@class)");
        assert_eq!(s.sample("java.lang.Object", &src), "null");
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
        let project = mock.invocation().project().unwrap();
        let mut sources = ProjectSources::new(Some(project));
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
    fn generics_split() {
        assert_eq!(split_generics("Map<String, List<Item>>"), ("Map", vec!["String", "List<Item>"]));
        assert_eq!(split_generics("int[]"), ("int[]", vec![]));
    }
}

//! A small, dependency-free Java source model.
//!
//! OpenIDEA plugins have no Java semantic model (nothing like IntelliJ's PSI), so a
//! plugin reads the file as text. This finds the type, method or field at a caret and
//! the facts an Arthas command needs about it: the binary class name, the parameter
//! types and whether it is `static`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Token {
    start: usize,
    end: usize,
    ident: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Interface,
    Enum,
    Record,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Class,
    Method,
    Field,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub kind: MemberKind,
    /// `name`, `<init>` for a constructor.
    pub name: String,
    pub class_kind: ClassKind,
    /// Parameter types with generics erased, resolved against the file's imports.
    pub params: Vec<String>,
    /// Parameter types as written, generics included.
    pub raw_params: Vec<String>,
    pub is_static: bool,
    pub is_final: bool,
    /// The type of a field, resolved like `params`.
    pub ty: String,
    tok_start: usize,
    tok_end: usize,
    name_tok: usize,
    body: Option<(usize, usize)>,
}

impl Member {
    pub fn is_field(&self) -> bool {
        self.kind == MemberKind::Field
    }

    pub fn is_class(&self) -> bool {
        self.kind == MemberKind::Class
    }

    pub fn is_method(&self) -> bool {
        self.kind == MemberKind::Method
    }

    /// A method target recovered from a call site when its declaration is outside the
    /// currently open file and the project source is unavailable.
    pub fn method_stub(name: &str) -> Self {
        Member {
            kind: MemberKind::Method,
            name: name.to_owned(),
            class_kind: ClassKind::Class,
            params: Vec::new(),
            raw_params: Vec::new(),
            is_static: false,
            is_final: false,
            ty: String::new(),
            tok_start: 0,
            tok_end: 0,
            name_tok: 0,
            body: None,
        }
    }

    /// A method recovered from a call site when its declaration is not in the project.
    pub fn inferred_method(name: &str, params: Vec<String>) -> Self {
        Member {
            kind: MemberKind::Method,
            name: name.to_owned(),
            class_kind: ClassKind::Class,
            raw_params: params.clone(),
            params,
            is_static: false,
            is_final: false,
            ty: String::new(),
            tok_start: 0,
            tok_end: 0,
            name_tok: 0,
            body: None,
        }
    }
}

/// A field as far as a sample value needs to know it.
#[derive(Debug, Clone)]
pub struct FieldInfo {
    pub name: String,
    /// The type as written, with its generics: `List<FreezeItemDTO>`.
    pub raw: String,
    pub is_static: bool,
    pub is_transient: bool,
    /// A literal initializer: the text of a string without its quotes, a number, a boolean.
    pub literal: Option<Literal>,
}

impl Literal {
    /// The initializer `text` when it is a single string, number or boolean.
    fn parse(text: &str) -> Option<Literal> {
        let text = text.trim();
        if let Some(inner) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
            return Some(Literal::Str(inner.to_owned()));
        }
        match text {
            "true" => Some(Literal::Bool(true)),
            "false" => Some(Literal::Bool(false)),
            _ => {
                let n = text.strip_prefix('-').unwrap_or(text);
                let n = n.strip_suffix(['f', 'F', 'd', 'D', 'l', 'L']).unwrap_or(n);
                (n.len() > 1 || n.starts_with(|c: char| c.is_ascii_digit()))
                    .then(|| ())
                    .filter(|_| n.strip_prefix("0x").is_none() && n.strip_prefix("0b").is_none())
                    .filter(|_| n.strip_prefix("0X").is_none())
                    .filter(|_| n.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-' | '_')))
                    .map(|_| Literal::Int(text.replace('_', "")))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    Str(String),
    Int(String),
    Bool(bool),
}

/// `Map<String, List<Item>>` as `Map` and its arguments at the top level.
pub fn split_generics(ty: &str) -> (&str, Vec<&str>) {
    match ty.find('<') {
        None => (ty, Vec::new()),
        Some(open) if ty.ends_with('>') => {
            let mut args = Vec::new();
            let (mut depth, mut start) = (0i32, open + 1);
            for (i, c) in ty[open + 1..ty.len() - 1].char_indices() {
                match c {
                    '<' => depth += 1,
                    '>' => depth -= 1,
                    ',' if depth == 0 => {
                        args.push(ty[start..open + 1 + i].trim());
                        start = open + 1 + i + 1;
                    }
                    _ => {}
                }
            }
            if start < ty.len() - 1 {
                args.push(ty[start..ty.len() - 1].trim());
            }
            (&ty[..open], args)
        }
        Some(open) => (&ty[..open], Vec::new()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// Fully qualified type of the receiver, resolved from the current file's imports.
    pub class: String,
    /// Name of the invoked method.
    pub method: String,
    /// Types inferred for the expressions passed at the call site.
    /// `None` means the source model could not resolve that argument.
    pub arg_types: Vec<Option<String>>,
}

#[derive(Debug)]
pub struct Located {
    /// Binary name of the type at the caret, e.g. `com.example.Outer$Inner$1`.
    pub class: String,
    /// The method or field at the caret; `None` anywhere else in the type.
    pub member: Option<Member>,
    /// Methods of this type that share `member`'s name: above 1, parameter types
    /// are needed to tell them apart.
    pub same_name: usize,
}

pub struct Source {
    masked: String,
    tokens: Vec<Token>,
    package: String,
    imports: Vec<String>,
    /// Packages from `import com.foo.bar.*` (no trailing `.*`).
    star_imports: Vec<String>,
    /// The text as read, for string literals.
    text: String,
}

const NOT_A_NAME: &[&str] = &[
    "if", "for", "while", "switch", "catch", "synchronized", "return", "new", "this", "super", "try", "else", "do",
    "throw", "static", "public", "private", "protected", "abstract", "final",
];
const MODIFIERS: &[&str] = &[
    "public", "private", "protected", "static", "final", "abstract", "synchronized", "native", "strictfp",
    "transient", "volatile", "default", "sealed",
];
const PRIMITIVES: &[&str] =
    &["boolean", "byte", "short", "int", "long", "char", "float", "double", "void", "var"];
const JAVA_LANG: &[&str] = &[
    "Object", "String", "CharSequence", "Character", "Boolean", "Byte", "Short", "Integer", "Long", "Float", "Double",
    "Number", "Math", "System", "Class", "Void", "Thread", "Runnable", "Comparable", "Iterable", "Enum", "Throwable",
    "Exception", "RuntimeException", "Error", "StringBuilder", "StringBuffer", "Cloneable", "Process", "Runtime",
];

fn is_known_jdk_type(package: &str, base: &str) -> bool {
    match package {
        "java.util" => matches!(
            base,
            "Collection"
                | "List"
                | "ArrayList"
                | "LinkedList"
                | "Set"
                | "HashSet"
                | "LinkedHashSet"
                | "TreeSet"
                | "SortedSet"
                | "Queue"
                | "Deque"
                | "ArrayDeque"
                | "PriorityQueue"
                | "Stack"
                | "Vector"
                | "Iterable"
                | "EnumSet"
                | "Map"
                | "HashMap"
                | "LinkedHashMap"
                | "TreeMap"
                | "SortedMap"
                | "NavigableMap"
                | "ConcurrentMap"
                | "ConcurrentHashMap"
                | "Hashtable"
                | "EnumMap"
                | "WeakHashMap"
                | "IdentityHashMap"
                | "Date"
                | "UUID"
        ),
        "java.math" => matches!(base, "BigDecimal" | "BigInteger" | "MathContext" | "RoundingMode"),
        "java.time" => matches!(base, "Instant" | "LocalDate" | "LocalDateTime" | "LocalTime" | "ZoneId" | "ZonedDateTime"),
        "java.sql" => matches!(base, "Date" | "Time" | "Timestamp"),
        _ => false,
    }
}

impl Source {
    pub fn new(text: &str) -> Self {
        let mut src = Source {
            masked: mask(text),
            tokens: Vec::new(),
            package: String::new(),
            imports: Vec::new(),
            star_imports: Vec::new(),
            text: text.to_owned(),
        };
        src.tokens = lex(&src.masked);
        let (package, imports, star_imports) = src.declarations();
        src.package = package;
        src.imports = imports;
        src.star_imports = star_imports;
        src
    }

    fn s(&self, i: usize) -> &str {
        self.tokens.get(i).map(|t| &self.masked[t.start..t.end]).unwrap_or("")
    }

    fn is(&self, i: usize, word: &str) -> bool {
        self.tokens.get(i).is_some_and(|t| t.ident) && self.s(i) == word
    }

    fn punct(&self, i: usize) -> Option<char> {
        let t = self.tokens.get(i)?;
        (!t.ident).then(|| self.masked.as_bytes()[t.start] as char)
    }

    /// Bracket depth change at token `i`; with `angles`, `<` and `>` count too.
    fn delta(&self, i: usize, angles: bool) -> i32 {
        match self.punct(i) {
            Some('(') | Some('[') | Some('{') => 1,
            Some(')') | Some(']') | Some('}') => -1,
            Some('<') if angles => 1,
            Some('>') if angles => -1,
            _ => 0,
        }
    }

    /// Token index of the bracket closing the one at `open`, or `hi` when unclosed.
    fn matching(&self, open: usize, hi: usize) -> usize {
        let mut depth = 0i32;
        let mut i = open;
        while i < hi {
            match self.punct(i) {
                Some('(') | Some('[') | Some('{') => depth += 1,
                Some(')') | Some(']') | Some('}') => {
                    depth -= 1;
                    if depth == 0 {
                        return i;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        hi
    }

    /// Whether tokens `[a, b)` hold an assignment (`=`, not `==` or `+=`) outside brackets.
    fn assigns(&self, a: usize, b: usize) -> bool {
        let mut depth = 0i32;
        for k in a..b {
            if self.punct(k) == Some('=') {
                let before = k.saturating_sub(1);
                let not_joint = |c: Option<char>| !matches!(c, Some('=') | Some('<') | Some('>') | Some('!'));
                if depth == 0 && not_joint(self.punct(before)) && not_joint(self.punct(k + 1))
                    && !matches!(self.punct(before), Some('+') | Some('-') | Some('*') | Some('/') | Some('%') | Some('&') | Some('|') | Some('^'))
                {
                    return true;
                }
            }
            depth = (depth + self.delta(k, false)).max(0);
        }
        false
    }

    /// End of the declaration starting at `start`: the `{` of its body or the `;`,
    /// skipping initializer bodies such as `= new Foo() { ... }`.
    fn header_end(&self, start: usize, hi: usize) -> (usize, bool) {
        let mut i = start;
        loop {
            let mut depth = 0i32;
            while i < hi {
                match self.punct(i) {
                    Some('{') if depth == 0 => break,
                    Some(';') if depth == 0 => return (i, false),
                    _ => depth = (depth + self.delta(i, false)).max(0),
                }
                i += 1;
            }
            if i >= hi {
                return (hi, false);
            }
            if !self.assigns(start, i) {
                return (i, true);
            }
            i = self.matching(i, hi) + 1;
        }
    }

    /// Declarations directly inside tokens `[lo, hi)` (a file or a type body).
    /// Fields are implicitly `static` in an interface or an enum.
    fn members(&self, lo: usize, hi: usize, owner: ClassKind) -> Vec<Member> {
        // Fields are implicitly `static` in an interface or an enum.
        let implicit_static = matches!(owner, ClassKind::Interface | ClassKind::Enum);
        let mut out = Vec::new();
        let mut i = lo;
        let mut constants = owner == ClassKind::Enum;
        while i < hi {
            let start = i;
            let (end, brace) = self.header_end(start, hi);
            let next = if brace { self.matching(end, hi) + 1 } else { end + 1 };
            if matches!(self.s(start), "package" | "import" | "module") {
                // Not a declaration of the enclosing type.
            } else if constants && self.enum_constants(start, end, next, brace, &mut out) {
                // Enum constants, each optionally with arguments and a class body.
            } else if brace {
                if let Some(c) = self.class_decl(start, end, next) {
                    out.push(c);
                } else if let Some(m) = self.method_decl(start, end) {
                    out.push(Member { tok_end: next, ..m });
                }
            } else if let Some(m) = self.method_decl(start, end) {
                out.push(Member { tok_end: next, ..m });
            } else {
                out.extend(self.field_decls(start, end, implicit_static));
            }
            constants &= brace;
            i = next;
        }
        out
    }

    /// Constants at the start of an enum body, `RED, GREEN(1) { ... };`, as fields.
    fn enum_constants(&self, start: usize, end: usize, next: usize, brace: bool, out: &mut Vec<Member>) -> bool {
        if self.has_modifier(start, end, "class") {
            return false; // `enum E { ; class C {} }` and other members were reached
        }
        let mut depth = 0i32;
        let mut piece: Vec<usize> = Vec::new();
        for k in start..=end {
            if k == end || (self.punct(k) == Some(',') && depth == 0) {
                if let Some(&name_tok) = piece.first().filter(|_| self.tokens[piece[0]].ident) {
                    out.push(Member {
                        kind: MemberKind::Field,
                        name: self.s(name_tok).to_owned(),
                        class_kind: ClassKind::Enum,
                        params: Vec::new(),
            raw_params: Vec::new(),
                        is_static: true,
                        is_final: true,
                        ty: String::new(),
                        tok_start: name_tok,
                        tok_end: next,
                        name_tok,
                        body: None,
                    });
                }
                piece.clear();
            } else {
                depth = (depth + self.delta(k, false)).max(0);
                piece.push(k);
            }
        }
        brace
    }

    fn class_decl(&self, start: usize, brace: usize, next: usize) -> Option<Member> {
        let mut depth = 0i32;
        for k in start..brace {
            depth = (depth + self.delta(k, false)).max(0);
            if depth != 0 || !self.tokens[k].ident {
                continue;
            }
            let kind = match self.s(k) {
                "class" => ClassKind::Class,
                "interface" => ClassKind::Interface,
                "enum" => ClassKind::Enum,
                "record" if self.punct(k + 2) == Some('(') => ClassKind::Record,
                _ => continue,
            };
            let name = self.s(k + 1);
            if !self.tokens.get(k + 1).is_some_and(|t| t.ident) || NOT_A_NAME.contains(&name) {
                continue;
            }
            return Some(Member {
                kind: MemberKind::Class,
                name: name.to_owned(),
                class_kind: kind,
                params: Vec::new(),
                raw_params: Vec::new(),
                is_static: false,
                is_final: false,
                ty: String::new(),
                tok_start: start,
                tok_end: next,
                name_tok: k + 1,
                body: Some((brace + 1, next.saturating_sub(1))),
            });
        }
        None
    }

    /// A method or constructor declaration whose header is tokens `[start, end)`.
    fn method_decl(&self, start: usize, end: usize) -> Option<Member> {
        let mut depth = 0i32;
        let mut k = start;
        while k < end {
            // An annotation such as `@RequestMapping("/list.do")` is part of a
            // declaration header, not a method named `RequestMapping`. Skipping its
            // optional argument list prevents annotated methods from becoming `<init>`.
            if self.punct(k) == Some('@') {
                let mut next = k + 1;
                while next + 1 < end && self.tokens[next].ident && self.punct(next + 1) == Some('.') {
                    next += 2;
                }
                if next < end && self.tokens[next].ident {
                    next += 1;
                }
                if self.punct(next) == Some('(') {
                    next = self.matching(next, end).saturating_add(1);
                }
                k = next;
                continue;
            }
            if self.punct(k) == Some('=') && self.assigns(start, k + 1) {
                return None; // a field whose initializer calls a method
            }
            if self.punct(k) == Some('(') && depth == 0 {
                if k == start {
                    return None;
                }
                let name_tok = k - 1;
                let name = self.s(name_tok);
                if !self.tokens[name_tok].ident || NOT_A_NAME.contains(&name) {
                    return None;
                }
                let close = self.matching(k, end);
                // `Foo(...)` right after modifiers and annotations is a constructor.
                let constructor = self.only_modifiers(start, name_tok);
                return Some(Member {
                    kind: MemberKind::Method,
                    name: if constructor { "<init>".into() } else { name.to_owned() },
                    class_kind: ClassKind::Class,
                    params: self.params(k, close),
                    raw_params: self.params(k, close),
                    is_static: self.has_modifier(start, name_tok, "static"),
                    is_final: self.has_modifier(start, name_tok, "final"),
                    ty: String::new(),
                    tok_start: start,
                    tok_end: end,
                    name_tok,
                    body: None,
                });
            }
            depth = (depth + self.delta(k, false)).max(0);
            k += 1;
        }
        None
    }

    fn only_modifiers(&self, a: usize, b: usize) -> bool {
        let mut k = a;
        while k < b {
            if self.punct(k) == Some('@') {
                let mut j = k + 2;
                if self.punct(j) == Some('(') {
                    j = self.matching(j, b) + 1;
                }
                k = j;
            } else if MODIFIERS.contains(&self.s(k)) {
                k += 1;
            } else {
                return false;
            }
        }
        true
    }

    /// The type in `private final Map<String, Object> cache`, without modifiers and annotations.
    fn decl_type(&self, part: &[usize]) -> String {
        let mut words = Vec::new();
        let mut k = 0;
        while k < part.len() {
            if self.punct(part[k]) == Some('@') {
                let mut j = k + 2;
                if self.punct(part[j]) == Some('(') {
                    j = part.iter().position(|&t| t == self.matching(j, usize::MAX) + 1).unwrap_or(part.len());
                }
                k = j;
            } else {
                if !MODIFIERS.contains(&self.s(part[k])) {
                    words.push(self.s(part[k]));
                }
                k += 1;
            }
        }
        tighten(&words.join(" "))
    }

    fn has_modifier(&self, a: usize, b: usize, word: &str) -> bool {
        (a..b).any(|k| self.is(k, word))
    }

    /// Parameter types of the list between `open` and `close`.
    fn params(&self, open: usize, close: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut part = Vec::new();
        for k in open + 1..close {
            if self.punct(k) == Some(',') && depth == 0 {
                out.extend(self.param_type(&part));
                part.clear();
                continue;
            }
            depth = (depth + self.delta(k, true)).max(0);
            part.push(k);
        }
        out.extend(self.param_type(&part));
        out
    }

    /// The type of one parameter: annotations, `final` and the name removed.
    fn param_type(&self, part: &[usize]) -> Option<String> {
        let mut rest = part;
        loop {
            match rest.first() {
                Some(k) if self.is(*k, "final") => rest = &rest[1..],
                Some(k) if self.punct(*k) == Some('@') => {
                    let mut j = 2;
                    if self.punct(part[j]) == Some('(') {
                        j = self.matching(part[j], usize::MAX) - part[0] + 1;
                    }
                    rest = rest.get(j..).unwrap_or(&[]);
                }
                _ => break,
            }
        }
        let name = *rest.last()?;
        let mut ty = tighten(&rest[..rest.len() - 1].iter().map(|k| self.s(*k)).collect::<Vec<_>>().join(" "));
        if let Some(base) = ty.strip_suffix(". . .") {
            ty = format!("{}[]", base.trim_end());
        }
        (!ty.is_empty() && self.tokens[name].ident).then_some(ty)
    }

    fn field_decls(&self, start: usize, end: usize, implicit_static: bool) -> Vec<Member> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut part = Vec::new();
        let mut first = true;
        let mut declared = String::new();
        for k in start..=end {
            if k == end || (self.punct(k) == Some(',') && depth == 0) {
                if !part.is_empty() {
                    if let Some(mut m) = self.field_decl(&part, implicit_static, first) {
                        // `int a, b`: the later declarators have the first one's type.
                        if first {
                            declared = m.ty.clone();
                        } else if !declared.is_empty() {
                            m.ty = declared.clone();
                        }
                        out.push(m);
                    }
                }
                part.clear();
                first = false;
            } else {
                depth = (depth + self.delta(k, true)).max(0);
                part.push(k);
            }
        }
        out
    }

    /// One declarator (`name = value`) of a field declaration; `typed` is false after a comma.
    fn field_decl(&self, part: &[usize], implicit_static: bool, first: bool) -> Option<Member> {
        let depth = |eq: usize| part[..eq].iter().map(|&k| self.delta(k, true)).sum::<i32>() == 0;
        let eq = (0..part.len()).find(|&k| self.punct(part[k]) == Some('=') && depth(k));
        let name_tok = match eq {
            // `a = 1`: the name is before the `=`; `b` after a comma has no type before it.
            Some(e) if e > 0 => Some((part[e - 1], first)),
            Some(_) => None,
            None => part.len().checked_sub(1).map(|i| (part[i], i > 0)),
        }?;
        let (name_tok, typed) = name_tok;
        let name = self.s(name_tok);
        // After a comma (`int a, b`) the type is the first declarator's, so there is nothing before the name.
        if !self.tokens[name_tok].ident || NOT_A_NAME.contains(&name) || !(typed || !first || implicit_static) {
            return None;
        }
        Some(Member {
            kind: MemberKind::Field,
            name: name.to_owned(),
            class_kind: ClassKind::Class,
            params: Vec::new(),
            raw_params: Vec::new(),
            is_static: self.has_modifier(part[0], name_tok, "static") || implicit_static,
            is_final: self.has_modifier(part[0], name_tok, "final"),
            ty: self.decl_type(&part[..part.iter().position(|&k| k == name_tok).unwrap_or(0)]),
            tok_start: part[0],
            tok_end: part.last().unwrap() + 1,
            name_tok,
            body: None,
        })
    }

    /// `{` of each anonymous class body in `[lo, hi)` and its matching `}`, in source order.
    fn anonymous(&self, lo: usize, hi: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for i in lo..hi {
            if !self.is(i, "new") {
                continue;
            }
            let mut j = i + 1;
            while j < hi && !matches!(self.punct(j), Some('(') | Some('{') | Some(';') | Some(')') | Some(',')) {
                j += 1;
            }
            if self.punct(j) == Some('(') {
                let close = self.matching(j, hi);
                if self.punct(close + 1) == Some('{') {
                    out.push((close + 1, self.matching(close + 1, hi)));
                }
            }
        }
        out
    }

    fn contains(&self, member: &Member, caret: usize) -> bool {
        let first = self.tokens.get(member.tok_start).map(|t| t.start);
        let last = self.tokens.get(member.tok_end.saturating_sub(1)).map(|t| t.end);
        matches!((first, last), (Some(a), Some(b)) if a <= caret && caret < b)
    }

    fn declarations(&self) -> (String, Vec<String>, Vec<String>) {
        let mut package = String::new();
        let mut imports = Vec::new();
        let mut star_imports = Vec::new();
        let hi = self.tokens.len();
        let mut i = 0;
        while i < hi && self.punct(i) != Some('{') {
            let head = self.s(i);
            if matches!(head, "package" | "import") {
                let mut name = String::new();
                let mut j = i + 1;
                while j < hi && self.punct(j) != Some(';') {
                    if self.tokens[j].ident && !self.is(j, "static") {
                        name.push_str(self.s(j));
                    } else if self.punct(j) == Some('.') {
                        name.push('.');
                    } else if self.punct(j) == Some('*') {
                        name.push('*');
                    }
                    j += 1;
                }
                if head == "package" {
                    package = name;
                } else if name.ends_with('*') {
                    let pkg = name.trim_end_matches('*').trim_end_matches('.');
                    if !pkg.is_empty() {
                        star_imports.push(pkg.to_owned());
                    }
                } else {
                    imports.push(name);
                }
                i = j;
            }
            i += 1;
        }
        (package, imports, star_imports)
    }

    /// A parameter type as Arthas names it: primitives stay short, everything else
    /// becomes fully qualified, as arthas-idea-plugin does with resolved type names.
    /// `List<FreezeItemDTO>` as its resolved type and its type arguments as written.
    pub fn resolve_generics(&self, ty: &str) -> (String, Vec<String>) {
        let text = tighten(ty);
        let (base, args) = split_generics(&text);
        (self.resolve_type(base), args.into_iter().map(str::to_owned).collect())
    }

    /// The fields declared by the type `chain` names, from the file's outer type inwards.
    pub fn fields(&self, chain: &[&str]) -> Vec<FieldInfo> {
        let Some(owner) = self.type_decl(chain) else {
            return Vec::new();
        };
        let brace = self.header_end(owner.tok_start, owner.tok_end).0;
        let (body_lo, body_hi) = (brace + 1, self.matching(brace, owner.tok_end));
        self.members(body_lo, body_hi, owner.class_kind)
            .into_iter()
            .filter(|m| m.is_field())
            .map(|m| self.field_info(&m))
            .collect()
    }

    /// The direct superclass of the type `chain`, resolved against this source file.
    pub fn super_type(&self, chain: &[&str]) -> Option<String> {
        let owner = self.type_decl(chain)?;
        let brace = self.header_end(owner.tok_start, owner.tok_end).0;
        let mut extends = None;
        for k in owner.name_tok + 1..brace {
            if self.is(k, "extends") {
                extends = Some(k + 1);
                break;
            }
        }
        let start = extends?;
        let end = (start..brace)
            .find(|&k| self.is(k, "implements") || self.is(k, "permits"))
            .unwrap_or(brace);
        let raw = tighten(&self.tokens[start..end].iter().map(|t| &self.masked[t.start..t.end]).collect::<Vec<_>>().join(" "));
        (!raw.is_empty()).then(|| self.resolve_type(&raw))
    }

    /// The kind of the type `chain`.
    pub fn type_kind(&self, chain: &[&str]) -> Option<ClassKind> {
        self.type_decl(chain).map(|m| m.class_kind)
    }

    /// Enum constants declared by the type `chain`, in source order.
    pub fn enum_constant_names(&self, chain: &[&str]) -> Vec<String> {
        let Some(owner) = self.type_decl(chain) else {
            return Vec::new();
        };
        if owner.class_kind != ClassKind::Enum {
            return Vec::new();
        }
        let brace = self.header_end(owner.tok_start, owner.tok_end).0;
        let (body_lo, body_hi) = (brace + 1, self.matching(brace, owner.tok_end));
        let mut names = Vec::new();
        for name in self
            .members(body_lo, body_hi, owner.class_kind)
            .into_iter()
            .filter(|m| m.is_field())
            .map(|m| m.name)
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    fn type_decl(&self, chain: &[&str]) -> Option<Member> {
        let (mut lo, mut hi) = (0, self.tokens.len());
        let mut kind = ClassKind::Class;
        for (i, name) in chain.iter().enumerate() {
            let owner = self.members(lo, hi, kind).into_iter().find(|m| m.is_class() && m.name == **name)?;
            if i + 1 < chain.len() {
                let brace = self.header_end(owner.tok_start, owner.tok_end).0;
                (lo, hi) = (brace + 1, self.matching(brace, owner.tok_end));
                kind = owner.class_kind;
            }
            if i + 1 == chain.len() {
                return Some(owner);
            }
        }
        None
    }

    fn field_info(&self, m: &Member) -> FieldInfo {
        // The initializer's tokens, when it has exactly one: `= "x"`, `= 42`, `= true`.
        let eq = (m.name_tok + 1..m.tok_end).find(|&k| self.punct(k) == Some('='));
        let init = eq.map(|e| {
            let mut end = m.tok_end;
            for k in e + 1..m.tok_end {
                if matches!(self.punct(k), Some(';') | Some(',')) {
                    end = k;
                    break;
                }
            }
            (e + 1, end)
        });
        let literal = match init {
            Some((a, b)) if a < b => Literal::parse(&self.text[self.tokens[a].start..self.tokens[b - 1].end]),
            _ => None,
        };
        FieldInfo {
            name: m.name.clone(),
            raw: tighten(&m.ty),
            is_static: m.is_static,
            is_transient: self.has_modifier(m.tok_start, m.name_tok, "transient"),
            literal,
        }
    }

    /// A name the file cannot place (a nested or type-variable) is left as written.
    fn resolve_type(&self, ty: &str) -> String {
        let mut t = tighten(ty);
        if t.ends_with("...") {
            t = format!("{}[]", &t[..t.len() - 3]);
        }
        let mut arrays = String::new();
        while let Some(base) = t.strip_suffix("[]") {
            arrays.insert_str(0, "[]");
            t = base.to_owned();
        }
        let base = t.split('<').next().unwrap_or("").trim().to_owned();
        if base.contains('.') || PRIMITIVES.contains(&base.as_str()) {
            return format!("{base}{arrays}");
        }
        let qualified = match self.imports.iter().rev().find(|i| i.rsplit('.').next() == Some(base.as_str())) {
            Some(imported) => imported.clone(),
            None if !base.contains('.') && self.nested_type(&base).is_some() => self.nested_type(&base).unwrap_or_default(),
            None if JAVA_LANG.contains(&base.as_str()) => format!("java.lang.{base}"),
            // One or two capital letters is a type variable (`T`, `K`): Arthas sees the erased type.
            None if self.package.is_empty() || base.len() <= 2 => return format!("{base}{arrays}"),
            // A file may import both a project package and `java.util.*`. Prefer the
            // standard-library wildcard for known JDK types, otherwise prefer a
            // non-`java.*` wildcard so DTOs do not become `java.util.Foo`.
            None if let Some(pkg) = self.star_import_for(&base) => format!("{pkg}.{base}"),
            None => format!("{}.{}", self.package, base),
        };
        format!("{qualified}{arrays}")
    }

    fn nested_type(&self, base: &str) -> Option<String> {
        fn find(source: &Source, lo: usize, hi: usize, owner: ClassKind, prefix: &str, target: &str) -> Option<String> {
            for member in source.members(lo, hi, owner).into_iter().filter(|m| m.is_class()) {
                let name = if prefix.is_empty() { member.name.clone() } else { format!("{prefix}${}", member.name) };
                if member.name == target {
                    let qualified = if source.package.is_empty() { name } else { format!("{}.{name}", source.package) };
                    return Some(qualified);
                }
                if let Some((body_lo, body_hi)) = member.body {
                    if let Some(found) = find(source, body_lo, body_hi, member.class_kind, &name, target) {
                        return Some(found);
                    }
                }
            }
            None
        }
        find(self, 0, self.tokens.len(), ClassKind::Class, "", base)
    }

    fn star_import_for(&self, base: &str) -> Option<&str> {
        self.star_imports
            .iter()
            .rev()
            .find(|pkg| is_known_jdk_type(pkg, base))
            .or_else(|| self.star_imports.iter().rev().find(|pkg| !pkg.starts_with("java.")))
            .or_else(|| self.star_imports.last())
            .map(String::as_str)
    }

    /// The method declaration named `name` in the first top-level type in this file.
    /// Parameter types are resolved against this source's imports.
    pub fn method_named(&self, name: &str) -> Option<(Member, usize)> {
        self.method_named_with_arity(name, None)
    }

    /// The method declaration named `name`, preferring the overload with `arity`
    /// parameters when the call site provides an argument count.
    pub fn method_named_with_arity(&self, name: &str, arity: Option<usize>) -> Option<(Member, usize)> {
        let types = self.members(0, self.tokens.len(), ClassKind::Class);
        for ty in types.into_iter().filter(|m| m.is_class()) {
            let (lo, hi) = ty.body?;
            let methods: Vec<Member> = self
                .members(lo, hi, ty.class_kind)
                .into_iter()
                .filter(|m| m.is_method() && m.name == name)
                .collect();
            let Some(member) = arity
                .and_then(|n| methods.iter().find(|m| m.params.len() == n).cloned())
                .or_else(|| methods.first().cloned())
            else {
                continue;
            };
            let same_name = methods.len();
            return Some((Member {
                params: member.params.iter().map(|p| self.resolve_type(p)).collect(),
                raw_params: member.params.clone(),
                ty: self.resolve_type(&member.ty),
                ..member
            }, same_name));
        }
        None
    }

    /// Finds a simple instance call such as `grsPickTaskService.pageListRows(...)`
    /// at the caret. OpenIDEA does not expose IntelliJ's PSI/resolve model, so the
    /// receiver type is recovered from a field declaration in the current class.
    pub fn call_at(&self, caret: usize) -> Option<Call> {
        let token = self
            .tokens
            .iter()
            .enumerate()
            .find(|(_, t)| t.ident && t.start <= caret && caret < t.end)
            .map(|(i, _)| i)?;
        if !self.tokens.get(token + 1).is_some_and(|_| self.punct(token + 1) == Some('('))
            || self.punct(token.checked_sub(1)?) != Some('.')
        {
            return None;
        }
        let receiver = token.checked_sub(2)?;
        let receiver_token = self.tokens.get(receiver)?;
        if !receiver_token.ident {
            return None;
        }

        let (lo, hi, kind) = self.named_type_context(caret)?;
        let field = self
            .members(lo, hi, kind)
            .into_iter()
            .find(|m| m.is_field() && m.name == self.s(receiver))?;
        let class = self.resolve_type(&field.ty);
        if class.is_empty() {
            return None;
        }
        let open = token + 1;
        let close = self.matching(open, self.tokens.len());
        let arg_types = self
            .argument_ranges(open, close)
            .into_iter()
            .map(|(start, end)| self.argument_type(start, end, token))
            .collect();
        Some(Call { class, method: self.s(token).to_owned(), arg_types })
    }

    fn argument_ranges(&self, open: usize, close: usize) -> Vec<(usize, usize)> {
        if close <= open + 1 {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        let mut start = open + 1;
        let mut depth = 0i32;
        for k in open + 1..close {
            if self.punct(k) == Some(',') && depth == 0 {
                if start < k {
                    ranges.push((start, k));
                }
                start = k + 1;
            } else {
                depth = (depth + self.delta(k, true)).max(0);
            }
        }
        if start < close {
            ranges.push((start, close));
        }
        ranges
    }

    fn argument_type(&self, start: usize, end: usize, call_token: usize) -> Option<String> {
        let first = self.tokens.get(start)?;
        let last = self.tokens.get(end.checked_sub(1)?)?;
        let text = self.text[first.start..last.end].trim();
        if text == "null" {
            return None;
        }
        if text.starts_with('"') || text.starts_with('\'') {
            return Some("java.lang.String".into());
        }
        if let Some(name) = text.strip_prefix("new ").and_then(|s| s.split(['(', '[', '<', ' ']).next()) {
            if !name.is_empty() {
                return Some(self.resolve_type(name));
            }
        }
        if start + 1 == end && self.tokens[start].ident {
            let name = self.s(start);
            if let Some(method) = self.enclosing_method(call_token) {
                if let Some(ty) = self.method_parameter_type(&method, name) {
                    return Some(self.resolve_type(&ty));
                }
                if let Some(ty) = self.local_variable_type(&method, name, call_token) {
                    return Some(self.resolve_type(&ty));
                }
            }
            if let Some((lo, hi, kind)) = self.named_type_context(self.tokens[call_token].start) {
                if let Some(field) = self
                    .members(lo, hi, kind)
                    .into_iter()
                    .find(|m| m.is_field() && m.name == name)
                {
                    return Some(self.resolve_type(&field.ty));
                }
            }
        }
        None
    }

    fn enclosing_method(&self, token: usize) -> Option<Member> {
        let (lo, hi, kind) = self.named_type_context(self.tokens.get(token)?.start)?;
        self.members(lo, hi, kind)
            .into_iter()
            .find(|m| m.is_method() && self.contains(m, self.tokens[token].start))
    }

    fn method_parameter_type(&self, method: &Member, name: &str) -> Option<String> {
        // `tok_start` includes annotations such as `@RequestMapping("/list.do")`;
        // start at the declaration name so the annotation's parentheses are not
        // mistaken for the method parameter list.
        let open = (method.name_tok + 1..method.tok_end).find(|&k| self.punct(k) == Some('('))?;
        let close = self.matching(open, method.tok_end);
        for (start, end) in self.argument_ranges(open, close) {
            let name_token = (start..end).rfind(|&k| self.tokens[k].ident)?;
            if self.s(name_token) == name {
                let indices: Vec<usize> = (start..name_token + 1).collect();
                return self.param_type(&indices);
            }
        }
        None
    }

    fn local_variable_type(&self, method: &Member, name: &str, before: usize) -> Option<String> {
        let body = self.header_end(method.tok_start, method.tok_end).0;
        let mut start = body + 1;
        for k in body + 1..before {
            if matches!(self.punct(k), Some(';') | Some('{') | Some('}')) {
                start = k + 1;
            }
            if self.s(k) != name || !self.tokens[k].ident {
                continue;
            }
            let next = self.punct(k + 1);
            if !matches!(next, Some('=') | Some(';') | Some(',')) {
                continue;
            }
            let indices: Vec<usize> = (start..k + 1).collect();
            if let Some(ty) = self.param_type(&indices) {
                return Some(ty);
            }
        }
        None
    }

    fn named_type_context(&self, caret: usize) -> Option<(usize, usize, ClassKind)> {
        let mut members = self.members(0, self.tokens.len(), ClassKind::Class);
        let mut range = (0, self.tokens.len());
        let mut kind = ClassKind::Class;
        let mut found = false;
        while let Some(c) = members.iter().find(|m| m.is_class() && self.contains(m, caret)) {
            range = c.body?;
            kind = c.class_kind;
            members = self.members(range.0, range.1, kind);
            found = true;
        }
        found.then_some((range.0, range.1, kind))
    }

    /// What the caret points at: its type, and the method or field it is in.
    pub fn locate(&self, caret: usize) -> Option<Located> {
        let n = self.tokens.len();
        let mut members = self.members(0, n, ClassKind::Class);
        let mut simple = String::new();
        let mut range = (0, n);
        // Descend through the nested named types around the caret.
        while let Some(c) = members.iter().find(|m| m.is_class() && self.contains(m, caret)) {
            simple.push_str(if simple.is_empty() { "" } else { "$" });
            simple.push_str(&c.name);
            range = c.body?;
            members = self.members(range.0, range.1, c.class_kind);
        }
        if simple.is_empty() {
            return None;
        }

        // Anonymous classes are numbered per named class, in source order.
        let nested: Vec<(usize, usize)> =
            members.iter().filter(|m| m.is_class()).map(|m| (m.tok_start, m.tok_end)).collect();
        let mut inner: Option<(usize, usize, usize)> = None; // number, `{`, `}`
        let mut number = 0;
        for (open, close) in self.anonymous(range.0, range.1) {
            if nested.iter().any(|&(a, b)| a <= open && open < b) {
                continue; // belongs to the nested class's own numbering
            }
            number += 1;
            let inside = match (self.tokens.get(open), self.tokens.get(close)) {
                (Some(a), Some(b)) => a.start < caret && caret <= b.start,
                _ => false,
            };
            if inside {
                inner = Some((number, open, close)); // the last one is the innermost
            }
        }
        if let Some((number, open, close)) = inner {
            simple.push_str(&format!("${number}"));
            members = self.members(open + 1, close, ClassKind::Class);
        }

        // A caret anywhere in a declaration targets it; one on the name wins.
        let on_name = |m: &&Member| match self.tokens.get(m.name_tok) {
            Some(t) => caret >= t.start && caret < t.end,
            None => false,
        };
        let hit = members
            .iter()
            .filter(|m| !m.is_class() && self.contains(m, caret))
            .min_by_key(|m| (!on_name(m), m.tok_end - m.tok_start));
        let class = if self.package.is_empty() { simple } else { format!("{}.{}", self.package, simple) };
        let member = hit.map(|m| Member {
            params: m.params.iter().map(|p| self.resolve_type(p)).collect(),
            raw_params: m.params.clone(),
            ty: self.resolve_type(&m.ty),
            ..m.clone()
        });
        let same_name = match &member {
            Some(m) if m.is_method() => members.iter().filter(|o| o.is_method() && o.name == m.name).count(),
            _ => 0,
        };
        Some(Located { class, member, same_name })
    }
}

/// The source with comments and literals blanked, byte for byte.
fn mask(text: &str) -> String {
    let b = text.as_bytes();
    let mut m = b.to_vec();
    let n = b.len();
    fn blank(m: &mut [u8], from: usize, to: usize) {
        let to = to.min(m.len());
        for x in &mut m[from..to] {
            if *x != b'\n' && *x != b'\r' {
                *x = b' ';
            }
        }
    }
    let mut i = 0;
    while i < n {
        let from = i;
        match b[i] {
            b'/' if i + 1 < n && b[i + 1] == b'/' => {
                while i < n && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < n && b[i + 1] == b'*' => {
                while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'"' => {
                let block = b[i..].starts_with(b"\"\"\"");
                i += if block { 3 } else { 1 };
                while i < n {
                    if b[i] == b'\\' {
                        i += 2;
                    } else {
                        let end = b[i] == b'"' && (!block || b[i..].starts_with(b"\"\"\""));
                        i += if block && end { 3 } else { 1 };
                        if end {
                            break;
                        }
                    }
                }
            }
            b'\'' => {
                i += 1;
                while i < n {
                    if b[i] == b'\\' {
                        i += 2;
                    } else {
                        i += 1;
                        if b[i - 1] == b'\'' {
                            break;
                        }
                    }
                }
            }
            _ => {
                i += 1;
                continue;
            }
        }
        blank(&mut m, from, i);
    }
    String::from_utf8(m).unwrap_or_default()
}

fn lex(text: &str) -> Vec<Token> {
    let b = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let ident = b[i].is_ascii_alphabetic() || b[i] == b'_' || b[i] == b'$';
        if ident {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
                i += 1;
            }
        } else if b[i].is_ascii_punctuation() {
            i += 1;
        } else {
            i += 1;
            continue;
        }
        tokens.push(Token { start, end: i, ident });
    }
    tokens
}

/// `Map < String , Integer >` as written tightly: `Map<String,Integer>`.
fn tighten(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(['<', ',', '[']) {
                out.push(' ');
            }
        } else {
            if matches!(c, '<' | '>' | ',' | '[' | '.' | ']') {
                while out.ends_with(' ') {
                    out.pop();
                }
            }
            out.push(c);
        }
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"
    package com.example.demo.service;

    import java.math.BigDecimal;
    import java.util.Map;
    import org.slf4j.Logger;

    public abstract class OrderService<T> extends Base implements Runnable {
        // a comment with a { brace and a "quote"
        private static final String FORMAT = "{not;code}";
        private final Map<String, Integer> cache = new HashMap<>(); /* { */
        private int a = 1, b = compute(1, 2);
        private final Logger log;

        public Order find(String id) { return cache.get(id); }

        public Order find(String id, final BigDecimal... amount) throws Exception {
            Runnable first = new Runnable() {
                @Override public void run() { int x = 1; }
            };
            Runnable second = new Runnable() {
                @Override public void run() { }
            };
            return null;
        }

        static Order of(Map<String, Object> attrs) { return null; }
        abstract void plan();

        enum Status { OPEN, CLOSED }

        static class Nested {
            void go() {}
            private String name;
        }
    }
    "##;

    fn at(needle: &str) -> (Source, usize) {
        let caret = SAMPLE.find(needle).expect("needle") + needle.len() / 2;
        (Source::new(SAMPLE), caret)
    }

    fn member(needle: &str) -> Located {
        let (src, caret) = at(needle);
        src.locate(caret).expect("located")
    }

    #[test]
    fn method_in_a_named_class() {
        let l = member("void plan()");
        assert_eq!(l.class, "com.example.demo.service.OrderService");
        let m = l.member.expect("member");
        assert_eq!((m.name.as_str(), m.is_static), ("plan", false));
        assert!(m.params.is_empty());
    }

    #[test]
    fn overloaded_methods_are_counted() {
        let l = member("Order find(String id) {");
        assert_eq!(l.class, "com.example.demo.service.OrderService");
        let m = l.member.expect("member");
        assert_eq!(m.name, "find");
        assert!(l.same_name >= 2);
        assert_eq!(m.params, ["java.lang.String"]);
    }

    #[test]
    fn parameter_types_are_resolved() {
        let l = member("BigDecimal... amount");
        assert_eq!(l.member.unwrap().params, ["java.lang.String", "java.math.BigDecimal[]"]);
        let l = member("Order of(Map<String, Object> attrs)");
        let m = l.member.unwrap();
        assert!(m.is_static);
        assert_eq!(m.params, ["java.util.Map"]);
    }

    #[test]
    fn anonymous_classes_are_numbered_per_named_class() {
        let first = member("public void run() { int x = 1; }");
        let second = member("public void run() { }");
        assert_eq!(first.class, "com.example.demo.service.OrderService$1");
        assert_eq!(second.class, "com.example.demo.service.OrderService$2");
        assert_eq!(first.member.unwrap().name, "run");
    }

    #[test]
    fn nested_classes_and_fields() {
        let l = member("void go()");
        assert_eq!(l.class, "com.example.demo.service.OrderService$Nested");
        assert_eq!(l.same_name, 1);
        let l = member("private String name;");
        assert_eq!(l.class, "com.example.demo.service.OrderService$Nested");
        let m = l.member.unwrap();
        assert_eq!((m.name.as_str(), m.is_static), ("name", false));
    }

    #[test]
    fn wildcard_imports_do_not_turn_project_dtos_into_java_util_types() {
        let src = Source::new(
            "package p; import com.example.dto.*; import java.util.*; class A { void run(Foo foo, List<String> values) {} }",
        );
        assert_eq!(src.resolve_generics("Foo").0, "com.example.dto.Foo");
        assert_eq!(src.resolve_generics("List<String>").0, "java.util.List");
    }

    #[test]
    fn fields_split_by_commas_and_initializers() {
        let m = member("int a = 1, b").member.unwrap();
        assert_eq!((m.name.as_str(), m.is_static), ("a", false));
        let m = member(", b = compute").member.unwrap();
        assert_eq!(m.name, "b");
        let m = member("String FORMAT =").member.unwrap();
        assert_eq!((m.name.as_str(), m.is_static), ("FORMAT", true));
        let m = member("Integer> cache =").member.unwrap();
        assert_eq!((m.name.as_str(), m.is_static), ("cache", false));
        let m = member("Logger log;").member.unwrap();
        assert_eq!(m.name, "log");
    }

    #[test]
    fn constructor_is_named_init() {
        let src = Source::new("class A { A(int x) {} }");
        let caret = "class A { ".len();
        let l = src.locate(caret).unwrap();
        assert_eq!(l.class, "A");
        assert_eq!(l.member.unwrap().name, "<init>");
    }

    #[test]
    fn enum_constants_are_static_fields() {
        let src = Source::new("enum E { OPEN(\"o\"), CLOSED { void x() {} } }");
        let caret = "enum E { OP".len();
        let l = src.locate(caret).unwrap();
        assert_eq!((l.class.as_str(), l.member.as_ref().unwrap().is_static), ("E", true));
    }

    #[test]
    fn outside_the_type() {
        let (src, caret) = at("import java.util.Map;");
        assert!(src.locate(caret).is_none());
        let (src, caret) = at("extends Base implements Runnable");
        let l = src.locate(caret).unwrap();
        assert_eq!(l.class, "com.example.demo.service.OrderService");
        assert!(l.member.is_none());
    }

    #[test]
    fn generic_return_type_method_is_located() {
        let text = "\
            package com.wumart.scm.wms.is.service.impl.freeze;\n\
            import com.wumart.scm.framework.core.arch.service.contract.Response;\n\
            import com.wumart.scm.wms.is.api.dto.freeze.*;\n\
            import java.util.*;\n\
            class FreezeServiceImpl {\n\
            @Override\n\
            public Response<FreezeResultDTO> expressFreeze(FreezeReqDTO freezeReqDTO) {\n\
            }\n\
            }";
        let src = Source::new(text);
        let caret = text.find("expressFreeze").unwrap() + 8;
        let m = src.locate(caret).unwrap().member.unwrap();
        assert_eq!(m.name, "expressFreeze");
        assert_eq!(m.params, ["com.wumart.scm.wms.is.api.dto.freeze.FreezeReqDTO"]);
    }

    #[test]
    fn star_import_resolves_dto_types() {
        let text = "package com.example.impl; import com.example.api.dto.*; class S { void f(FreezeReqDTO q) {} }";
        let src = Source::new(text);
        let caret = text.find("FreezeReqDTO").unwrap() + 4;
        let located = src.locate(caret).unwrap();
        assert_eq!(located.member.unwrap().params, ["com.example.api.dto.FreezeReqDTO"]);
    }

    #[test]
    fn interface_members() {
        let src = Source::new("package p; interface I { int X = 1; void load(String s); }");
        let x = "package p; interface I { int X".len() - 1;
        assert!(src.locate(x).unwrap().member.unwrap().is_static);
        let caret = "package p; interface I { int X = 1; void load".len();
        let l = src.locate(caret).unwrap();
        assert_eq!(l.member.unwrap().params, ["java.lang.String"]);
    }
}




//! Arthas commands for the Java element at the caret, after arthas-idea-plugin.

use crate::java::{Located, Member, Source};
use crate::sample::Sampler;

/// The plugin's settings, read from Settings › Plugins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// `-c <hash>`: empty lets Arthas choose the classloader.
    pub classloader_hash: String,
    pub invoke_count: u32,
    pub expand_depth: u32,
    pub monitor_count: u32,
    pub monitor_interval: u32,
    pub time_tunnel_count: u32,
    pub vmtool_limit: u32,
    pub telnet_ip: String,
    pub telnet_port: u32,
    pub profiler_event: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            classloader_hash: String::new(),
            // `-n 10` was asked for; arthas-idea-plugin's own default is 5.
            invoke_count: 10,
            expand_depth: 3,
            monitor_count: 10,
            monitor_interval: 10,
            time_tunnel_count: 5,
            vmtool_limit: 5,
            telnet_ip: "127.0.0.1".into(),
            telnet_port: 3658,
            profiler_event: "cpu".into(),
        }
    }
}

impl Settings {
    pub fn classloader(&self) -> String {
        if self.classloader_hash.is_empty() {
            String::new()
        } else {
            format!("-c {} ", self.classloader_hash)
        }
    }
}

/// `Order` for `com.example.Order$Nested`.
fn simple_name(class: &str) -> &str {
    class.rsplit(['$', '.']).next().unwrap_or(class)
}

/// Method name in watch/trace/stack templates (arthas-idea-plugin uses the simple name only).
fn method_pattern(method: &Member, _same_name: usize) -> String {
    method.name.clone()
}

/// The command `id` generates for the element at the caret; `None` when `id` needs
/// something else there (`Err` says what). A command without a `located` entry in
/// [`CONTEXT`] never looks at the editor.
pub fn generate(
    id: &str,
    located: Option<&Located>,
    s: &Settings,
    sampler: &mut Sampler,
    source: &Source,
) -> Result<Option<String>, String> {
    let fixed = match id {
        "boot" => "curl -L \"https://arthas.aliyun.com/as.sh\" >as.sh; chmod a+x as.sh; ./as.sh".to_owned(),
        "telnet" => format!("telnet {} {}", s.telnet_ip, s.telnet_port),
        "dashboard" => "dashboard".to_owned(),
        "thread" => "thread".to_owned(),
        "thread-highest" => "thread -i 3000 -n 5".to_owned(),
        "thread-blocked" => "thread -b".to_owned(),
        "jvm" => "jvm".to_owned(),
        "heapdump" => "heapdump /tmp/dump.hprof".to_owned(),
        "perfcounter" => "perfcounter -d".to_owned(),
        "sysprop" => "sysprop".to_owned(),
        "sysenv" => "sysenv".to_owned(),
        "vmoption" => "vmoption".to_owned(),
        "ognl-properties" => "ognl '@java.lang.System@getProperties()'".to_owned(),
        "ognl-env" => "ognl '@java.lang.System@getenv()'".to_owned(),
        "profiler-start" => {
            if s.profiler_event == "cpu" {
                "profiler start".to_owned()
            } else {
                format!("profiler start --event {}", s.profiler_event)
            }
        }
        "profiler-stop" => "profiler stop".to_owned(),
        "profiler-resume" => "profiler resume".to_owned(),
        "options" => "options".to_owned(),
        "reset" => "reset".to_owned(),
        "stop" => "stop".to_owned(),
        "version" => "version".to_owned(),
        _ => return context_command(id, located, s, sampler, source),
    };
    Ok(Some(fixed))
}

/// Commands about the class, method or field at the caret. The templates and their
/// options follow arthas-idea-plugin.
fn context_command(id: &str, located: Option<&Located>, s: &Settings, sampler: &mut Sampler, source: &Source) -> Result<Option<String>, String> {
    let located = located.ok_or("PUT_CARET_IN_CLASS")?;
    let class = &located.class;
    let member = located.member.as_ref();
    let method = || member.filter(|m| m.is_method());
    let field = || member.filter(|m| m.is_field()).ok_or("PUT_CARET_ON_FIELD");
    let static_field = || field().and_then(|f| f.is_static.then_some(f).ok_or("PUT_CARET_ON_STATIC_FIELD"));
    let pattern = |m: &Member| method_pattern(m, located.same_name);
    // A method's name (its parameter types too when it is overloaded), `*` anywhere else in the type.
    let name = || method().map(pattern).unwrap_or_else(|| "*".to_owned());
    // `run(0," ")`: a method call with a sample value for every parameter.
    let mut call = |m: &Member| {
        format!("{}({})", m.name, m.raw_params.iter().map(|p| sampler.sample(p, source)).collect::<Vec<_>>().join(","))
    };

    let command = match id {
        "watch" => {
            // Same branching as arthas-idea-plugin ArthasWatchCommandAction + ShellScriptCommandEnum.
            let (observables, condition) = match member {
                Some(f) if f.is_field() && f.is_static => {
                    (format!("{{params,returnObj,throwExp,@{}@{}}}", class, f.name), "")
                }
                Some(f) if f.is_field() => {
                    (format!("{{params,returnObj,throwExp,target.{}}}", f.name), NON_STATIC_CONDITION)
                }
                _ => ("{params,returnObj,throwExp}".to_owned(), ""),
            };
            format!(
                "watch {} {} '{}' -n {} -x {}{}",
                class,
                name(),
                observables,
                s.invoke_count,
                s.expand_depth,
                if condition.is_empty() { String::new() } else { format!(" {condition}") }
            )
        }
        "watch-stack" => {
            format!("watch {} {} 'new Throwable()' -n {} -x {}", class, name(), s.invoke_count, s.expand_depth)
        }
        "trace" => format!("trace {} {} -n {} --skipJDKMethod false", class, name(), s.invoke_count),
        "stack" => format!("stack {} {} -n {}", class, name(), s.invoke_count),
        "monitor" => {
            format!("monitor {} {} -n {} --cycle {}", class, name(), s.monitor_count, s.monitor_interval)
        }
        "tt" => format!("tt -t {} {} -n {}", class, name(), s.time_tunnel_count),
        "jad" => format!("jad --source-only {}{}", class, method().map(|m| format!(" {}", m.name)).unwrap_or_default()),
        "ognl" => {
            let m = member.filter(|m| m.is_static && !m.is_class()).ok_or("PUT_CARET_ON_STATIC_MEMBER")?;
            let target = if m.is_method() { format!("@{}@{}", class, call(m)) } else { format!("@{}@{}", class, m.name) };
            format!("ognl -x {} {}'{}'", s.expand_depth, s.classloader(), target)
        }
        "ognl-set" => {
            let f = static_field()?;
            let mut command = format!("ognl -x {} {}'#field=@{}@class.getDeclaredField(\"{}\"),", s.expand_depth, s.classloader(), class, f.name);
            if f.is_final {
                command.push_str("#modifiers=#field.getClass().getDeclaredField(\"modifiers\"),#modifiers.setAccessible(true),#modifiers.setInt(#field,#field.getModifiers() & ~@java.lang.reflect.Modifier@FINAL),");
            }
            let value = sampler.sample(&f.ty, source);
            command.push_str(&format!("#field.setAccessible(true),#field.set(null,{value})'"));
            command
        }
        "vmtool-set-field" => {
            let f = field()?;
            if f.is_static {
                return Err("PUT_CARET_ON_INSTANCE_FIELD".into());
            }
            let value = sampler.sample(&f.ty, source);
            let mut command = format!(
                "vmtool -x {} --action getInstances --className {}  --express '#field=instances[0].getClass().getDeclaredField(\"{}\"),",
                s.expand_depth, class, f.name
            );
            if f.is_final {
                command.push_str("#modifiers=#field.getClass().getDeclaredField(\"modifiers\"),#modifiers.setAccessible(true),#modifiers.setInt(#field,#field.getModifiers() & ~@java.lang.reflect.Modifier@FINAL),");
            }
            command.push_str(&format!("#field.setAccessible(true),#field.set(instances[0],{value})'"));
            command
        }
        "getstatic" => format!("getstatic {} {} -x {}", class, static_field()?.name, s.expand_depth),
        // Keep the two Idea-plugin vmtool templates separate: invoke the first
        // instance for `vmtool`, or list instances for `vmtool-instances`.
        "vmtool" => vmtool_invoke(class, member, s, sampler, source),
        "vmtool-instances" => vmtool_instances(class, s),
        "sc" => format!("sc -d {}", class),
        "sm" => match method() {
            Some(m) => format!("sm -d {} {}", class, m.name),
            None => format!("sm {} *", class),
        },
        "dump" => format!("dump {} -d /tmp/output", class),
        "logger" => format!("logger --name {} --level debug", class),
        "classloader" => "classloader -l".to_owned(),
        "mc" => {
            let file = simple_name(class);
            format!("mc /tmp/{}.java {}", file, s.classloader())
        }
        "retransform" => {
            format!("retransform /tmp/{}.class", simple_name(class))
        }
        // Commands that need no Java element are handled by `generate`.
        _ => return Ok(None),
    };
    Ok(Some(command))
}

const NON_STATIC_CONDITION: &str =
    "'method.initMethod(),method.constructor!=null || !@java.lang.reflect.Modifier@isStatic(method.method.getModifiers())'";

/// Keep the Idea-plugin `VM_TOOL_INVOKE` and `VM_TOOL_INSTANCE` templates
/// separate: putting `--limit` on the invoke template changes its meaning.
fn vmtool_instances(class: &str, s: &Settings) -> String {
    format!(
        "vmtool -x  1 --action getInstances --className {}  --limit {}",
        class, s.vmtool_limit
    )
}

fn vmtool_invoke(class: &str, member: Option<&Member>, s: &Settings, sampler: &mut Sampler, source: &Source) -> String {
    let express = match member {
        Some(m) if m.is_method() && !m.is_static && m.name != "<init>" => {
            let args = m.raw_params.iter().map(|p| sampler.sample(p, source)).collect::<Vec<_>>().join(",");
            format!("instances[0].{}({})", m.name, args)
        }
        Some(m) if m.is_field() && !m.is_static => format!("instances[0].{}", m.name),
        _ => "instances[0]".to_owned(),
    };
    format!(
        "vmtool -x {} --action getInstances --className {}  --express '{}'",
        s.expand_depth, class, express
    )
}

/// Commands that need the Java element at the caret.
pub fn reads_editor(id: &str) -> bool {
    CONTEXT.contains(&id)
}

/// The commands in the editor's context menu, which need a Java element.
pub const CONTEXT: &[&str] = &[
    "watch", "watch-stack", "trace", "stack", "monitor", "tt", "jad", "ognl", "ognl-set", "getstatic", "vmtool",
    "vmtool-instances", "vmtool-set-field", "sc", "sm", "dump", "logger", "classloader", "mc", "retransform",
];

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::java::Source;
    use crate::sample::{JsonLib, NoSources, Sampler, Sources};

    struct FixtureSources(HashMap<&'static str, &'static str>);

    impl Sources for FixtureSources {
        fn source(&mut self, fqn: &str) -> Option<Source> {
            self.0.get(fqn).map(|t| Source::new(t))
        }
    }

    fn generate_with(
        id: &str,
        located: Option<&Located>,
        s: &Settings,
        sampler: &mut Sampler,
        ctx: &Source,
    ) -> Result<Option<String>, String> {
        generate(id, located, s, sampler, ctx)
    }

    /// Generation over no project: types of the project have no sample value.
    fn plain(id: &str, located: Option<&Located>, s: &Settings, ctx: &Source) -> Result<Option<String>, String> {
        generate_with(id, located, s, &mut Sampler::new(Box::new(NoSources), JsonLib::Fastjson), ctx)
    }

    fn generate_at(id: &str, needle: &str) -> Result<Option<String>, String> {
        const SAMPLE: &str = "package p; class A { static String NAME = \"x\"; int count; void run() {} void run(int n) {} static int total() { return 1; } }";
        let src = Source::new(SAMPLE);
        let caret = SAMPLE.find(needle).unwrap() + needle.len() / 2;
        plain(id, src.locate(caret).as_ref(), &Settings::default(), &src)
    }

    #[test]
    fn method_commands() {
        assert_eq!(
            generate_at("watch", "void run() {}").unwrap().unwrap(),
            "watch p.A run '{params,returnObj,throwExp}' -n 10 -x 3"
        );
        assert_eq!(
            generate_at("trace", "void run(int n)").unwrap().unwrap(),
            "trace p.A run -n 10 --skipJDKMethod false"
        );
        assert_eq!(generate_at("stack", "void run() {}").unwrap().unwrap(), "stack p.A run -n 10");
        assert_eq!(generate_at("monitor", "void run() {}").unwrap().unwrap(), "monitor p.A run -n 10 --cycle 10");
        assert_eq!(generate_at("tt", "void run() {}").unwrap().unwrap(), "tt -t p.A run -n 5");
        assert_eq!(generate_at("jad", "void run() {}").unwrap().unwrap(), "jad --source-only p.A run");
        assert_eq!(generate_at("sm", "void run() {}").unwrap().unwrap(), "sm -d p.A run");
        assert_eq!(
            generate_at("watch-stack", "void run() {}").unwrap().unwrap(),
            "watch p.A run 'new Throwable()' -n 10 -x 3"
        );
        assert_eq!(
            generate_at("vmtool", "void run() {}").unwrap().unwrap(),
            "vmtool -x 3 --action getInstances --className p.A  --express 'instances[0].run()'"
        );
    }

    #[test]
    fn field_commands() {
        assert_eq!(generate_at("ognl", "String NAME").unwrap().unwrap(), "ognl -x 3 '@p.A@NAME'");
        assert_eq!(generate_at("ognl", "int total()").unwrap().unwrap(), "ognl -x 3 '@p.A@total()'");
        assert_eq!(generate_at("getstatic", "String NAME").unwrap().unwrap(), "getstatic p.A NAME -x 3");
        assert_eq!(
            generate_at("vmtool", "int count").unwrap().unwrap(),
            "vmtool -x 3 --action getInstances --className p.A  --express 'instances[0].count'"
        );
        assert_eq!(
            generate_at("watch", "String NAME").unwrap().unwrap(),
            "watch p.A * '{params,returnObj,throwExp,@p.A@NAME}' -n 10 -x 3"
        );
        assert_eq!(
            generate_at("watch", "int count").unwrap().unwrap(),
            "watch p.A * '{params,returnObj,throwExp,target.count}' -n 10 -x 3 'method.initMethod(),method.constructor!=null || !@java.lang.reflect.Modifier@isStatic(method.method.getModifiers())'"
        );
        assert_eq!(
            generate_at("ognl-set", "String NAME").unwrap().unwrap(),
            "ognl -x 3 '#field=@p.A@class.getDeclaredField(\"NAME\"),#field.setAccessible(true),#field.set(null,\" \")'"
        );
    }

    #[test]
    fn a_final_static_field_is_unsealed_first() {
        let sample = "package p; class A { static final int LIMIT = 1; }";
        let src = Source::new(sample);
        let located = src.locate(sample.find("LIMIT").unwrap() + 2).unwrap();
        let src = Source::new(sample);
        assert_eq!(
            plain("ognl-set", Some(&located), &Settings::default(), &src).unwrap().unwrap(),
            "ognl -x 3 '#field=@p.A@class.getDeclaredField(\"LIMIT\"),#modifiers=#field.getClass().getDeclaredField(\"modifiers\"),#modifiers.setAccessible(true),#modifiers.setInt(#field,#field.getModifiers() & ~@java.lang.reflect.Modifier@FINAL),#field.setAccessible(true),#field.set(null,0)'"
        );
    }

    #[test]
    fn class_commands() {
        // With no method under the caret, a method pattern is `*`.
        assert_eq!(generate_at("jad", "class A").unwrap().unwrap(), "jad --source-only p.A");
        assert_eq!(generate_at("sc", "class A").unwrap().unwrap(), "sc -d p.A");
        assert_eq!(generate_at("sm", "class A").unwrap().unwrap(), "sm p.A *");
        assert_eq!(generate_at("dump", "class A").unwrap().unwrap(), "dump p.A -d /tmp/output");
        assert_eq!(generate_at("logger", "class A").unwrap().unwrap(), "logger --name p.A --level debug");
        assert_eq!(generate_at("classloader", "class A").unwrap().unwrap(), "classloader -l");
        assert_eq!(
            generate_at("vmtool", "class A").unwrap().unwrap(),
            "vmtool -x 3 --action getInstances --className p.A  --express 'instances[0]'"
        );
        assert_eq!(
            generate_at("vmtool-instances", "class A").unwrap().unwrap(),
            "vmtool -x  1 --action getInstances --className p.A  --limit 5"
        );
        assert_eq!(generate_at("trace", "class A").unwrap().unwrap(), "trace p.A * -n 10 --skipJDKMethod false");
        let src = Source::new("package p; class A {}");
        assert_eq!(plain("getstatic", Some(&at("class A")), &Settings::default(), &src), Err("PUT_CARET_ON_FIELD".into()));
    }

    #[test]
    fn sample_values_fill_in_parameters() {
        let sample = "package p; class A { void call(int n, long[] all, String s, java.util.Map<String, Object> m) {} }";
        let src = Source::new(sample);
        let located = src.locate(sample.find("call").unwrap() + 2).unwrap();
        let out = plain("vmtool", Some(&located), &Settings::default(), &src).unwrap().unwrap();
        assert_eq!(
            out,
            "vmtool -x 3 --action getInstances --className p.A  --express 'instances[0].call(0,(new long[]{0L}),\" \",null)'"
        );
    }

    #[test]
    fn vmtool_invoke_with_star_import_and_nested_dto_json() {
        const SERVICE: &str = "package com.wumart.scm.wms.is.service.impl.freeze;\
            import com.wumart.scm.wms.is.api.dto.freeze.*;\
            import java.util.*;\
            class FreezeServiceImpl { public void expressFreeze(FreezeReqDTO freezeReqDTO) {} }";
        const REQ: &str = "package com.wumart.scm.wms.is.api.dto.freeze;\
            import java.util.List;\
            public class FreezeReqDTO { private FreezeMetaDTO freezeMetaDTO; private List<FreezeItemDTO> freezeItemList; }";
        const META: &str = "package com.wumart.scm.wms.is.api.dto.freeze;\
            public class FreezeMetaDTO { private Long merchantId; private Long whId; private Integer taskType; private Long operatorId;\
            private Long reasonId; private String reasonCode; private String reasonDesc; private Long collectRuleId; private Long processTypeId; }";
        const ITEM: &str = "package com.wumart.scm.wms.is.api.dto.freeze;\
            import java.math.BigDecimal;\
            public class FreezeItemDTO { private Long stockId; private BigDecimal qty; private String identifier; private Long refTaskId;\
            private Long reasonId; private String reasonCode; private String reasonDesc; }";
        let src = Source::new(SERVICE);
        assert_eq!(
            src.resolve_generics("FreezeReqDTO").0,
            "com.wumart.scm.wms.is.api.dto.freeze.FreezeReqDTO"
        );
        let caret = SERVICE.find("expressFreeze").unwrap() + 6;
        let located = src.locate(caret).unwrap();
        let sources = FixtureSources(HashMap::from([
            ("com.wumart.scm.wms.is.api.dto.freeze.FreezeReqDTO", REQ),
            ("com.wumart.scm.wms.is.api.dto.freeze.FreezeMetaDTO", META),
            ("com.wumart.scm.wms.is.api.dto.freeze.FreezeItemDTO", ITEM),
        ]));
        let mut sampler = Sampler::new(Box::new(sources), JsonLib::Fastjson);
        let out = generate_with("vmtool", Some(&located), &Settings::default(), &mut sampler, &src).unwrap().unwrap();
        assert_eq!(
            out,
            r#"vmtool -x 3 --action getInstances --className com.wumart.scm.wms.is.service.impl.freeze.FreezeServiceImpl  --express 'instances[0].expressFreeze(@com.alibaba.fastjson.JSON@parseObject("{\"freezeMetaDTO\":{\"merchantId\":0,\"whId\":0,\"taskType\":0,\"operatorId\":0,\"reasonId\":0,\"reasonCode\":\" \",\"reasonDesc\":\" \",\"collectRuleId\":0,\"processTypeId\":0},\"freezeItemList\":[{\"stockId\":0,\"qty\":1,\"identifier\":\" \",\"refTaskId\":0,\"reasonId\":0,\"reasonCode\":\" \",\"reasonDesc\":\" \"}]}",@com.wumart.scm.wms.is.api.dto.freeze.FreezeReqDTO@class))'"#
        );
    }

    #[test]
    fn settings_are_applied() {
        const SAMPLE: &str = "package p; class A { static String NAME = \"x\"; void run() {} }";
        let ctx = Source::new(SAMPLE);
        let mut s = Settings::default();
        s.classloader_hash = "1b6d3586".into();
        s.invoke_count = 5;
        s.expand_depth = 1;
        assert_eq!(s.classloader(), "-c 1b6d3586 ");
        assert_eq!(
            plain("ognl", Some(&at("String NAME")), &s, &ctx).unwrap().unwrap(),
            "ognl -x 1 -c 1b6d3586 '@p.A@NAME'"
        );
        assert_eq!(plain("mc", Some(&at("class A")), &s, &ctx).unwrap().unwrap(), "mc /tmp/A.java -c 1b6d3586 ");
        assert_eq!(
            plain("watch", Some(&at("void run() {}")), &s, &ctx).unwrap().unwrap(),
            "watch p.A run '{params,returnObj,throwExp}' -n 5 -x 1"
        );
        s.profiler_event = "alloc".into();
        assert_eq!(plain("profiler-start", None, &s, &ctx).unwrap().unwrap(), "profiler start --event alloc");
    }

    fn at(needle: &str) -> Located {
        const SAMPLE: &str = "package p; class A { static String NAME = \"x\"; void run() {} }";
        let src = Source::new(SAMPLE);
        src.locate(SAMPLE.find(needle).unwrap() + needle.len() / 2).unwrap()
    }

    #[test]
    fn explains_what_the_caret_needs() {
        let ctx = Source::new("package p; class A { void run() {} }");
        assert_eq!(plain("getstatic", Some(&at("void run() {}")), &Settings::default(), &ctx), Err("PUT_CARET_ON_FIELD".into()));
        assert_eq!(plain("ognl", Some(&at("void run() {}")), &Settings::default(), &ctx), Err("PUT_CARET_ON_STATIC_MEMBER".into()));
        assert_eq!(plain("sc", None, &Settings::default(), &ctx), Err("PUT_CARET_IN_CLASS".into()));
    }

    #[test]
    fn fixed_commands_ignore_the_caret() {
        let s = Settings::default();
        let ctx = Source::new("");
        let boot = "curl -L \"https://arthas.aliyun.com/as.sh\" >as.sh; chmod a+x as.sh; ./as.sh";
        for (id, cmd) in [("boot", boot), ("telnet", "telnet 127.0.0.1 3658"), ("thread-blocked", "thread -b"), ("thread-highest", "thread -i 3000 -n 5"), ("dashboard", "dashboard"), ("heapdump", "heapdump /tmp/dump.hprof")] {
            assert_eq!(plain(id, None, &s, &ctx).unwrap().as_deref(), Some(cmd));
        }
        assert_eq!(plain("profiler-start", None, &s, &ctx).unwrap().as_deref(), Some("profiler start"));
        assert_eq!(plain("profiler-stop", None, &s, &ctx).unwrap().as_deref(), Some("profiler stop"));
    }
}

//! Arthas Idea: generates Arthas commands for the Java class, method or field at the
//! caret. A port of the IntelliJ plugin arthas-idea-plugin to OpenIDEA.
//!
//! OpenIDEA plugins run in a WebAssembly sandbox without a Java semantic model, so the
//! file is read as text ([`java`]) and the commands are copied to the clipboard, ready
//! to be pasted into an Arthas session. Values under Settings › Plugins › Arthas Idea
//! fill in the `-n`, `-x`, classloader hash and other options.
//!
//! Build: `cargo build --release --target wasm32-wasip2` and copy
//! `target/wasm32-wasip2/release/openidea_arthas_plugin.wasm` to `dist/plugin.wasm`.

mod commands;
mod java;
mod sample;

use sample::{JsonLib, ProjectSources, Sampler, Sources};
use openidea_plugin::host::{self, setting_number, setting_string};
use openidea_plugin::{Error, Invocation, NotificationLevel, Plugin, Position, register_plugin};

#[derive(Default)]
struct Arthas;

impl Plugin for Arthas {
    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        let settings = settings();
        // Every open project: the caret's module often uses types of a sibling one.
        let mut sources = ProjectSources::open();
        // Only commands about the caret's element read the editor.
        let found = if commands::reads_editor(id) { at_caret(ctx, &mut sources)? } else { None };
        let (located, source) = match found {
            Some((src, located)) => (Some(located), src),
            None => (None, java::Source::new("")),
        };
        let json = setting_string("jsonLib").unwrap_or_default();
        let mut sampler = Sampler::new(Box::new(sources), JsonLib::from_setting(&json));
        let command = match commands::generate(id, located.as_ref(), &settings, &mut sampler, &source) {
            Ok(Some(command)) => command,
            Ok(None) => return Err(Error::NotFound(format!("command {id}"))),
            Err(reason) => {
                let (title, body) = message(&reason);
                host::notify(NotificationLevel::Warning, title, body);
                return Ok(None);
            }
        };
        host::copy_to_clipboard(&command)?;
        let title = if chinese() {
            "Arthas Idea 0.1.12 — 命令已复制"
        } else {
            "Arthas Idea 0.1.12 — command copied"
        };
        let mut body = command.clone();
        if id == "vmtool" {
            let on_instance_method = located.as_ref().and_then(|l| l.member.as_ref()).is_some_and(|m| {
                m.is_method() && !m.is_static && m.name != "<init>"
            });
            if !on_instance_method {
                let hint = if chinese() {
                    "\n\n提示：请将光标放在要调用的实例方法名上（如 expressFreeze），才会生成带 --express 和 JSON 参数的命令；仅类名/字段只会生成 instances[0]。"
                } else {
                    "\n\nTip: put the caret on an instance method name to get --express with sample JSON parameters."
                };
                body.push_str(hint);
            }
        }
        let missing = sampler.missing().to_vec();
        let denied = sampler.denied_roots().to_vec();
        if !missing.is_empty() {
            body.push_str(&missing_hint(&missing, &denied));
        }
        host::notify(NotificationLevel::Info, title, &body);
        if !missing.is_empty() && !denied.is_empty() {
            offer_permission(&denied);
        }
        Ok(Some(command))
    }
}

/// What to tell the user about the project types whose source was not found: their
/// fields are missing from the sample JSON, which is why it can come out as `{}`.
fn missing_hint(missing: &[String], denied: &[String]) -> String {
    let list = missing.iter().map(|t| format!("\n  - {t}")).collect::<String>();
    let grant = if denied.is_empty() {
        String::new()
    } else {
        let dirs = denied.join(", ");
        if chinese() {
            format!("\n\n这些类型不在已打开的项目里，插件已尝试直接读取 {dirs}，但没有读取权限。授予 fs.read 后即可生成完整 JSON。")
        } else {
            format!("\n\nThese types are in no open project; reading {dirs} directly was refused. Grant fs.read to get the full JSON.")
        }
    };
    if chinese() {
        format!("\n\n未找到以下类型的源码，其字段未写入示例 JSON（请确认对应模块已在 OpenIDEA 中打开）：{list}{grant}")
    } else {
        format!(
            "\n\nNo source found for these types, so their fields are missing from the sample JSON (open their module in OpenIDEA):{list}{grant}"
        )
    }
}

/// Offers the permissions page, where the `fs.read` grant that reads the modules which
/// are not open can be given.
fn offer_permission(denied: &[String]) {
    let dirs = denied.join(", ");
    let (title, body) = if chinese() {
        (
            "Arthas Idea — 需要读取权限",
            format!("读取 {dirs} 需要 fs.read 权限，授予后跨模块的查询对象就能生成完整 JSON。是否打开权限页？"),
        )
    } else {
        (
            "Arthas Idea — read permission needed",
            format!("Reading {dirs} needs an fs.read grant; with it a query object of another module gets its full JSON. Open the permissions page?"),
        )
    };
    if host::confirm(title, &body).unwrap_or(false) {
        let _ = host::open_permissions();
    }
}

register_plugin!(Arthas);

fn settings() -> commands::Settings {
    let count = |key: &str, fallback: u32| setting_number(key).map(|n| n as u32).filter(|n| *n > 0).unwrap_or(fallback);
    let defaults = commands::Settings::default();
    // The schema's default shows in the settings page; an emptied field falls back to it.
    let text = |key: &str, fallback: &str| {
        let value = setting_string(key).unwrap_or_default();
        if value.trim().is_empty() { fallback.to_owned() } else { value.trim().to_owned() }
    };
    commands::Settings {
        classloader_hash: text("classloaderHash", ""),
        invoke_count: count("invokeCount", defaults.invoke_count),
        expand_depth: count("expandDepth", defaults.expand_depth),
        monitor_count: count("monitorCount", defaults.monitor_count),
        monitor_interval: count("monitorInterval", defaults.monitor_interval),
        time_tunnel_count: count("timeTunnelCount", defaults.time_tunnel_count),
        vmtool_limit: count("vmtoolLimit", defaults.vmtool_limit),
        telnet_ip: text("telnetIp", &defaults.telnet_ip),
        telnet_port: count("telnetPort", 3658),
        profiler_event: text("profilerEvent", &defaults.profiler_event),
    }
}

/// The type, method or field at the caret of the focused Java editor.
fn at_caret(ctx: &Invocation, sources: &mut ProjectSources) -> Result<Option<(java::Source, java::Located)>, Error> {
    let editor = ctx.editor().ok_or("no file is open in the editor")?;
    let document = editor.document()?;
    if editor.language() != "java" && !editor.path().ends_with(".java") {
        return Err(Error::Invalid(if chinese() { "请在 Java 文件中使用" } else { "Open a Java file first" }.into()));
    }
    let position = editor.selections()?.first().map(|r| r.start).unwrap_or(Position::new(0, 0));
    let offset = openidea_plugin::text::offset(&document.text, position).unwrap_or(0);
    let source = java::Source::new(&document.text);

    // Prefer the method call under the caret over the enclosing controller method.
    // The OpenIDEA SDK has text/editor context but no IntelliJ PSI, so resolve the
    // receiver from the current class field and then read the target declaration
    // from the project when it is available.
    if let Some(call) = source.call_at(offset) {
        let inferred = inferred_call_member(&call);
        let target = sources.source(&call.class);
        let (context_source, member, same_name) = match target {
            Some(target) => {
                let arity = Some(call.arg_types.len());
                let declaration = target.method_named_with_arity(&call.method, arity);
                match declaration.or_else(|| inferred.clone().map(|m| (m, 0))) {
                    Some((member, same_name)) => (target, member, same_name),
                    None => (target, java::Member::method_stub(&call.method), 0),
                }
            }
            None => match inferred {
                Some(member) => (source, member, 0),
                None => (source, java::Member::method_stub(&call.method), 0),
            },
        };
        return Ok(Some((
            context_source,
            java::Located { class: call.class, member: Some(member), same_name },
        )));
    }

    Ok(source.locate(offset).map(|located| (source, located)))
}


fn inferred_call_member(call: &java::Call) -> Option<java::Member> {
    // Keep the call arity even when one argument cannot be resolved. A call such as
    // `service.pageListRows(query)` must never degrade to `pageListRows()` merely
    // because the project source for `query` is outside the current OpenIDEA project.
    let params = call
        .arg_types
        .iter()
        .map(|ty| ty.clone().unwrap_or_else(|| "java.lang.Object".into()))
        .collect();
    Some(java::Member::inferred_method(&call.method, params))
}

fn chinese() -> bool {
    host::locale().to_ascii_lowercase().starts_with("zh")
}

fn message(reason: &str) -> (&'static str, &'static str) {
    let zh = chinese();
    match reason {
        "PUT_CARET_IN_CLASS" if zh => ("无法生成 Arthas 命令", "请将光标放在 Java 类（或其方法、字段）上。"),
        "PUT_CARET_IN_CLASS" => ("No Arthas command", "Put the caret inside a Java class, method or field."),
        "PUT_CARET_ON_STATIC_FIELD" if zh => ("无法生成 Arthas 命令", "请将光标放在 static 字段上。"),
        "PUT_CARET_ON_STATIC_FIELD" => ("No Arthas command", "Put the caret on a static field."),
        "PUT_CARET_ON_STATIC_MEMBER" if zh => ("无法生成 Arthas 命令", "请将光标放在 static 字段或 static 方法上。"),
        "PUT_CARET_ON_STATIC_MEMBER" => ("No Arthas command", "Put the caret on a static field or a static method."),
        "PUT_CARET_ON_INSTANCE_FIELD" if zh => ("无法生成 Arthas 命令", "请将光标放在非 static 字段上。"),
        "PUT_CARET_ON_INSTANCE_FIELD" => ("No Arthas command", "Put the caret on a non-static field."),
        _ if zh => ("无法生成 Arthas 命令", "请将光标放在字段上。"),
        _ => ("No Arthas command", "Put the caret on a field."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    const SAMPLE: &str = "package demo;\nclass Order {\n    static String NAME = \"x\";\n    int count;\n    void run() {}\n}\n";

    /// A Java editor with the caret on `needle`.
    fn open(needle: &str) -> MockHost {
        let line = SAMPLE.lines().position(|l| l.contains(needle)).unwrap() as u32;
        let text = SAMPLE.lines().nth(line as usize).unwrap();
        let column = (text.find(needle).unwrap() + needle.len() / 2) as u32;
        let host = MockHost::install();
        host.open_editor("/project/src/main/java/demo/Order.java", "java", SAMPLE, &[(line, column, line, column)]);
        host
    }

    #[test]
    fn watch_copies_the_command_for_the_method_at_the_caret() {
        let host = open("void run() {}");
        let out = Arthas.run_command("watch", &host.invocation(), None).unwrap();
        let expected = "watch demo.Order run '{params,returnObj,throwExp}' -n 10 -x 3";
        assert_eq!(out.as_deref(), Some(expected));
        assert_eq!(host.clipboard().as_deref(), Some(expected));
        assert_eq!(host.notifications()[0].level, NotificationLevel::Info);
    }

    #[test]
    fn a_static_field_without_the_editor_being_read_by_fixed_commands() {
        let host = open("static String NAME");
        let out = Arthas.run_command("getstatic", &host.invocation(), None).unwrap();
        assert_eq!(out.as_deref(), Some("getstatic demo.Order NAME -x 3"));
    }

    #[test]
    fn settings_from_the_settings_page_are_used() {
        let host = MockHost::install();
        host.set_setting("telnetPort", "8563");
        host.set_setting("invokeCount", "7");
        let out = Arthas.run_command("telnet", &host.invocation(), None).unwrap();
        assert_eq!(out.as_deref(), Some("telnet 127.0.0.1 8563"));
    }

    #[test]
    fn a_wrong_caret_is_explained_in_the_ide_language() {
        let host = MockHost::install();
        host.set_locale("zh-CN");
        host.open_editor("/project/src/Order.java", "java", "class Order { void run() {} }\n", &[(0, 6, 0, 6)]);
        assert_eq!(Arthas.run_command("getstatic", &host.invocation(), None).unwrap(), None);
        let note = &host.notifications()[0];
        assert_eq!((note.level, note.body.as_str()), (NotificationLevel::Warning, "请将光标放在字段上。"));
        assert!(host.clipboard().is_none());
    }

    #[test]
    fn a_call_site_targets_the_injected_service_method() {
        let host = MockHost::install();
        host.add_file(
            "src/main/java/com/wumart/scm/wms/is/api/service/grs/GrsPickTaskService.java",
            "package com.wumart.scm.wms.is.api.service.grs; interface GrsPickTaskService { void pageListRows(Object query); }",
        );
        let text = "package com.wumart.scm.wms.web.controller.grs;\nimport com.wumart.scm.wms.is.api.service.grs.GrsPickTaskService;\nclass GrsPickTaskController { private GrsPickTaskService grsPickTaskService; void list(Object query) { grsPickTaskService.pageListRows(query); } }\n";
        let line = text.lines().position(|line| line.contains("pageListRows")).unwrap() as u32;
        let line_text = text.lines().nth(line as usize).unwrap();
        let column = (line_text.find("pageListRows").unwrap() + 3) as u32;
        host.open_editor("/project/src/main/java/com/wumart/scm/wms/web/controller/grs/GrsPickTaskController.java", "java", text, &[(line, column, line, column)]);

        let out = Arthas.run_command("watch", &host.invocation(), None).unwrap();
        assert_eq!(
            out.as_deref(),
            Some("watch com.wumart.scm.wms.is.api.service.grs.GrsPickTaskService pageListRows '{params,returnObj,throwExp}' -n 10 -x 3")
        );
    }

    #[test]
    fn vmtool_call_site_infers_parameter_type_when_service_source_is_unavailable() {
        let host = MockHost::install();
        host.add_file(
            "src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java",
            "package com.wumart.scm.wms.is.api.query.grs; public class GrsPickTaskQuery { private long whId; private String pickTaskNo; }",
        );
        let text = "package com.wumart.scm.wms.web.controller.grs;\nimport com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery;\nimport com.wumart.scm.wms.is.api.service.grs.GrsPickTaskService;\nclass GrsPickTaskController { private GrsPickTaskService grsPickTaskService; void list() { GrsPickTaskQuery query = new GrsPickTaskQuery(); grsPickTaskService.pageListRows(query); } }\n";
        let line = text.lines().position(|line| line.contains("pageListRows")).unwrap() as u32;
        let line_text = text.lines().nth(line as usize).unwrap();
        let column = (line_text.find("pageListRows").unwrap() + 3) as u32;
        host.open_editor(
            "/project/src/main/java/com/wumart/scm/wms/web/controller/grs/GrsPickTaskController.java",
            "java",
            text,
            &[(line, column, line, column)],
        );

        let out = Arthas.run_command("vmtool", &host.invocation(), None).unwrap().unwrap();
        assert!(out.contains(
            r#"pageListRows(@com.alibaba.fastjson.JSON@parseObject("{\"whId\":0,\"pickTaskNo\":\" \"}",@com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery@class))"#
        ));
        assert!(!out.contains("pageListRows()"));
    }

    #[test]
    fn actual_grs_page_list_rows_call_infers_query_argument() {
        let host = MockHost::install();
        host.add_file(
            "src/main/java/com/wumart/scm/wms/is/api/service/grs/GrsPickTaskService.java",
            r#"package com.wumart.scm.wms.is.api.service.grs;
               import com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery;
               interface GrsPickTaskService {
                   PagedResultsResponse<GrsPickTaskExportLineDTO> pageListRows(GrsPickTaskQuery query);
               }"#,
        );
        host.add_file(
            "src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java",
            r#"package com.wumart.scm.wms.is.api.query.grs;
               class GrsPickTaskQuery { private Long whId; private String pickTaskNo; }"#,
        );
        let text = r#"package com.wumart.scm.wms.web.controller.grs;
import com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery;
import com.wumart.scm.wms.is.api.service.grs.GrsPickTaskService;
class GrsPickTaskController {
    private GrsPickTaskService grsPickTaskService;
    void list(GrsPickTaskQuery query) {
        PagedResultsResponse<GrsPickTaskExportLineDTO> result = grsPickTaskService.pageListRows(query);
    }
}
"#;
        let line = text.lines().position(|line| line.contains("pageListRows")).unwrap() as u32;
        let line_text = text.lines().nth(line as usize).unwrap();
        let column = (line_text.find("pageListRows").unwrap() + 3) as u32;
        host.open_editor(
            "/project/src/main/java/com/wumart/scm/wms/web/controller/grs/GrsPickTaskController.java",
            "java",
            text,
            &[(line, column, line, column)],
        );
        let out = Arthas.run_command("vmtool", &host.invocation(), None).unwrap().unwrap();
        assert!(out.contains(
            r#"pageListRows(@com.alibaba.fastjson.JSON@parseObject("{\"whId\":0,\"pickTaskNo\":\" \"}",@com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery@class))"#
        ));
        assert!(!out.contains("pageListRows()"));
    }

    #[test]
    fn vmtool_call_keeps_typed_parameter_when_dto_source_is_unavailable() {
        let host = MockHost::install();
        let text = r#"package p;
import q.GrsPickTaskQuery;
import q.GrsPickTaskService;
class Controller {
    private GrsPickTaskService service;
    @RequestMapping("/list.do")
    void list(GrsPickTaskQuery query) { service.pageListRows(query); }
}
"#;
        let line = text.lines().position(|line| line.contains("pageListRows")).unwrap() as u32;
        let line_text = text.lines().nth(line as usize).unwrap();
        let column = (line_text.find("pageListRows").unwrap() + 3) as u32;
        host.open_editor("/project/Controller.java", "java", text, &[(line, column, line, column)]);
        let out = Arthas.run_command("vmtool", &host.invocation(), None).unwrap().unwrap();
        assert!(out.contains(
            r#"pageListRows(@com.alibaba.fastjson.JSON@parseObject("{}",@q.GrsPickTaskQuery@class))"#
        ));
        assert!(!out.contains("pageListRows(null)"));
    }

    #[test]
    fn a_call_site_finds_the_service_and_dto_in_another_open_project() {
        // The controller is open in this window's project; the service and its query object
        // live in another module, which OpenIDEA opens as a project of its own.
        let host = MockHost::install();
        host.add_project("/other");
        host.add_file(
            "/other/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/service/grs/GrsPickTaskService.java",
            "package com.wumart.scm.wms.is.api.service.grs;\
             import com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery;\
             public interface GrsPickTaskService { void pageListRows(GrsPickTaskQuery query); }",
        );
        host.add_file(
            "/other/wms-is-api/src/main/java/com/wumart/scm/wms/is/api/query/grs/GrsPickTaskQuery.java",
            "package com.wumart.scm.wms.is.api.query.grs;\
             public class GrsPickTaskQuery { private Long whId; private String pickTaskNo; }",
        );
        let text = "package com.wumart.scm.wms.web.controller.grs;\nimport com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery;\nimport com.wumart.scm.wms.is.api.service.grs.GrsPickTaskService;\nclass GrsPickTaskController { private GrsPickTaskService grsPickTaskService; void list(GrsPickTaskQuery query) { grsPickTaskService.pageListRows(query); } }\n";
        let line = text.lines().position(|line| line.contains("pageListRows")).unwrap() as u32;
        let line_text = text.lines().nth(line as usize).unwrap();
        let column = (line_text.find("pageListRows").unwrap() + 3) as u32;
        host.open_editor(
            "/project/src/main/java/com/wumart/scm/wms/web/controller/grs/GrsPickTaskController.java",
            "java",
            text,
            &[(line, column, line, column)],
        );

        let out = Arthas.run_command("vmtool", &host.invocation(), None).unwrap().unwrap();
        assert!(out.contains(
            r#"pageListRows(@com.alibaba.fastjson.JSON@parseObject("{\"whId\":0,\"pickTaskNo\":\" \"}",@com.wumart.scm.wms.is.api.query.grs.GrsPickTaskQuery@class))"#
        ), "{out}");
    }

    #[test]
    fn annotated_methods_are_not_misread_as_constructors() {
        let host = MockHost::install();
        let text = "package p; class Controller { @RequestMapping(\"/list.do\") public void list() {} }\n";
        let column = text.find("list()").unwrap() as u32 + 1;
        host.open_editor("/project/Controller.java", "java", text, &[(0, column, 0, column)]);
        let out = Arthas.run_command("watch", &host.invocation(), None).unwrap();
        assert_eq!(out.as_deref(), Some("watch p.Controller list '{params,returnObj,throwExp}' -n 10 -x 3"));
    }

    #[test]
    fn context_commands_need_a_java_file() {
        let host = MockHost::install();
        host.open_editor("/project/notes.txt", "text", "hello", &[(0, 1, 0, 1)]);
        let err = Arthas.run_command("watch", &host.invocation(), None).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)));
        // A command that does not look at the editor still works there.
        assert_eq!(Arthas.run_command("jvm", &host.invocation(), None).unwrap().as_deref(), Some("jvm"));
    }
}

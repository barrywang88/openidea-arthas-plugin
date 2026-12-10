# OpenIDEA Arthas Plugin

An OpenIDEA plugin for generating [Arthas](https://arthas.aliyun.com/) commands from Java source code.

It provides editor commands for common Arthas workflows, including:

- `watch`, `trace`, `stack`, `monitor`, and `tt`
- `ognl` and static/instance field operations
- `vmtool` instance inspection and method invocation
- `jad`, `sc`, `sm`, `dump`, `classloader`, and `retransform`
- thread, JVM, profiler, dashboard, and session commands

The plugin reads the current Java editor context and copies the generated command to the clipboard. It does not make network requests, execute local processes, or connect to a target JVM itself.

## Source access and permissions

The plugin requires only `editor.read`, `clipboard`, and `project.read`. It does **not** request the high-risk `fs.read` capability and never reads files outside projects opened in OpenIDEA.

For a method whose parameter type lives in another Maven module, open that module in the same OpenIDEA window before generating the command. The plugin searches the invoking project first and then all other open projects, so cross-module DTO/query fields can be included in the generated `vmtool --express` JSON. If a module is not open, its type fields cannot be inspected and the generated JSON will fall back to the available type information.

## Installation

Download the latest signed `.oiplugin` package from the [GitHub Releases](https://github.com/barrywang88/openidea-arthas-plugin/releases) page and install it from OpenIDEA's plugin settings.

## Development

This plugin is written in Rust and compiled to WebAssembly/WASI with the OpenIDEA Plugin SDK.

```bash
cargo build --target wasm32-wasip2 --release
```

The distributable package is generated from `plugin.toml` and contains the compiled `dist/plugin.wasm`.

## License

Apache-2.0

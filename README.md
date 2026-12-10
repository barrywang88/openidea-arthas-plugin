# OpenIDEA Arthas Plugin

An OpenIDEA plugin for generating [Arthas](https://arthas.aliyun.com/) commands from Java source code.

It provides editor commands for common Arthas workflows, including:

- `watch`, `trace`, `stack`, `monitor`, and `tt`
- `ognl` and static/instance field operations
- `vmtool` instance inspection and method invocation
- `jad`, `sc`, `sm`, `dump`, `classloader`, and `retransform`
- thread, JVM, profiler, dashboard, and session commands

The plugin reads the current Java editor context and copies the generated command to the clipboard. It does not make network requests, execute local processes, or connect to a target JVM itself.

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

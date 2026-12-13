# Rust 开发构建对照（#143）

## 方法

2026-12-13，Apple M5（10 核、24 GiB）、macOS 27.2.1，aarch64-apple-darwin，rustc 1.100.1（20ddd0171）、Cargo 1.100.1（3acc79c0c）。按 `git archive 8ff50c955cee808f2939e485f4acc769e1641f13` 生成源码副本，在对应的 Cargo.toml 调整 dev 配置。每组各用新的绝对路径 `CARGO_TARGET_DIR`。首次离线缺少 aho-corasick 和 vite，先在两份 Cargo.lock 所在目录分别执行 `cargo fetch --locked --target aarch64-apple-darwin`，桌面用 `npm ci --no-audit`、`npm run build` 生成一次前端，复用已准备的 CEF 154.0.34（`CEF_PATH`）。不清系统缓存。保留 Cargo 默认并发。

先从空 target 构建。再在 `crates/ai4ld-core/src/lib.rs` 的 `Error::io` 消息末尾加 ASCII `!` 并重建，恢复原文后再重建。然后仅在副本的 `crates/ai4ld-cli/src/main.rs` 或 `desktop/src-tauri/src/main.rs` 末尾追加下列探针，运行两次测试。用 `/usr/bin/time -p` 的 real 计整条命令，`du -sk "$CARGO_TARGET_DIR"` 换算 MiB，分别记录首建和第二次测试后的占用。

```rust
#[test]
#[should_panic(expected = "cannot access key")]
fn trace_probe() {
    let mut n = serde_json::json!(4);
    n["a"] = serde_json::Value::Null;
}
```

```sh
# 根目录
cargo build --workspace --locked --offline
RUST_BACKTRACE=1 scripts/test-offline -p ai4ld-cli --bin ai4ld -- --nocapture

# desktop 目录
cargo build --manifest-path src-tauri/Cargo.toml --features desktop-test --locked --offline
RUST_BACKTRACE=1 cargo test --manifest-path src-tauri/Cargo.toml --features desktop-test --locked --offline -- --nocapture
```

## 结果

时间单位为秒。L 表示 `debug = "line-tables-only"`，dev / 依赖列的斜线后表示 `[profile.dev.package."*"]` 单独设置的 debug 级别。行号取自 panic 后的调用栈，检查 `trace_probe` 写入处和 `serde_json` 的 `value/index.rs:102`，不计 panic 标题。根工作区每次 3 项通过（含原有 CLI 退出码和参考检查），桌面每次仅探针 1 项通过，未运行应用或测量打包。

| 工作区 | dev / 依赖 | 增量 | 首建 | 改动 / 恢复 | 首测 / 复测 | MiB 首建 / 复测 | 栈帧行号 |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| 根 | 默认 | 开 | 17.13 | 4.45 / 2.53 | 10.26 / 0.14 | 1286 / 1827 | 两者 |
| 桌面 | 0 | 开 | 50.81 | 11.53 / 2.79 | 1.43 / 0.80 | 1983 / 1985 | 无 |
| 根 | L | 开 | 15.49 | 2.16 / 2.11 | 8.08 / 0.15 | 1005 / 1400 | 两者 |
| 根 | 默认 / 0 | 开 | 16.59 | 2.29 / 2.27 | 9.65 / 0.14 | 1099 / 1645 | 仅调用方 |
| 根 | 默认 | 关 | 15.64 | 8.09 / 7.83 | 8.60 / 0.14 | 973 / 1249 | 两者 |
| 桌面 | L / 0 | 开 | 100.65 | 9.87 / 8.35 | 4.01 / 1.98 | 2021 / 2036 | 仅调用方 |
| 桌面 | L | 开 | 116.99 | 7.57 / 5.82 | 2.89 / 1.91 | 2406 / 2425 | 两者 |
| 桌面 | 0 | 关 | 103.78 | 14.18 / 12.47 | 2.37 / 1.50 | 1686 / 1687 | 无 |
| 根 | 默认 / L | 开 | 37.15 | 10.51 / 11.91 | 45.07 / 0.50 | 1268 / 1816 | 两者 |
| 根（复核） | 默认 | 开 | 39.69 | 7.66 / 3.56 | 30.80 / 0.16 | 1287 / 1830 | 两者 |
| 桌面（复核） | 0 | 开 | 87.08 | 3.69 / 3.42 | 2.23 / 1.24 | 1988 / 2004 | 无 |

表中按实验启动顺序排列。首轮两边基线共用源码，根的改动和测试与桌面冷构建重叠，桌面首次改动还重编了 aws-lc-sys、CEF 等依赖。后续各组各用一份副本。从桌面 L / 0 开始，部分测量与另一工单的桌面冷构建、本票根工作区全检重叠，1 分钟平均负载曾从约 5 升至 51。样本少且顺序固定，本次取舍主要依据占用、重编内容和回溯质量。CI 净耗时需单独测量。

## 取舍

根工作区 dev 采用行表，test 随之生效。与首轮基线相比，首次构建少约 282 MiB，两次测试后少约 427 MiB，应用与依赖的关键行号都能定位。若只给依赖设置行表，复测占用减少约 11 MiB。关闭依赖调试信息会丢失依赖中触发 panic 的那一帧行号，栈帧核对失败。行表会损失局部变量调试信息，实测 `ai4ld::trace_probe` 也简化为 `trace_probe`。需要完整调试时给根构建或离线测试追加 `--config 'profile.dev.debug=2'`（在 `--` 之前），已用探针核对完整符号和行号恢复。

桌面维持 `debug = 0`。行表改善回溯，但仅给宿主启用时仍缺少依赖的关键行号，全面启用后多占约 420–440 MiB。两边保留增量，关闭后虽可减小目录，却要为频繁修改 Core 付出更多重编译成本。

最终工作树未加探针，`cargo fmt --all --check`、`scripts/test-offline --workspace -j 3`（832 通过、63 忽略）及 `cargo build --workspace --locked --offline -j 3` 通过。

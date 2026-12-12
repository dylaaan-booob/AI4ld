# 隔离验证 CLI

审查已提交的 CLI 时，使用审查任务指定的提交 SHA。在仓库根目录执行

```sh
scripts/review-cli "$sha"
```

脚本打印完整提交 SHA，用 Git 归档建立临时源码副本，在独立的 Cargo 输出目录中运行该提交的 CLI 测试。审查报告记录 SHA 和实际运行的用例。未提交的改动不在归档内，开发中验证本地修改用 `cargo test --locked -p ai4ld-cli`。

## 一次性复现

把复现用例写成仓库外的 Rust 集成测试，执行 `scripts/review-cli "$sha" /绝对路径/probe.rs`。脚本仅向临时副本添加该测试，只运行这个测试文件。核对输出中预期用例的名称和结果。退出时清理副本和构建产物。

```rust
mod common;

#[test]
fn duplicate_project_preserves_the_original() {
    let s = common::Sandbox::new();
    let first = s.json(".", &["project", "create", "实验"]);
    s.failure(".", &["project", "create", "实验"], "path_already_exists");
    assert_eq!(s.json("Research/实验/main", &["context"]), first);
}
```

[Sandbox](../../crates/ai4ld-cli/tests/common/mod.rs) 为每个样本隔离 HOME 和 Git 配置，使用 Cargo 提供的当次 CLI 路径。给每一步传入样本内的工作目录。准备步骤用 `s.git`、`s.cli` 或 `s.json`，意外失败时立即停止。预期业务错误用 `s.failure` 检查诊断，其他预期退出码用 `s.expect_exit`。

工作目录检查只约束子进程的起始目录。写入文件、传入 `-C` 或指定 Git 目标时，也要让实际路径留在样本内。只运行可信的提交和用例。

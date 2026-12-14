# 测试与隔离验收

## 按业务找样本

- [项目、工作树、托管运行、Run ID 与执行服务](samples/workspace.md)
- [文献库、调查、选入、API 补全与请求协调](samples/library.md)
- [bioRxiv、medRxiv、arXiv、PMLR、Crossref 与修订归属](samples/preprints.md)
- [PubMed、Europe PMC、OpenCitations 与医学版本声明](samples/biomedical.md)
- [OpenAlex 词项、MeSH、LCSH、Count 与 Group](samples/discovery.md)
- [出版来源、名录、关注期刊、检索范围与调查接续](samples/sources.md)
- [桌面宿主、后台选测和集中前台验收](samples/browser.md)

按风险选择能区分不同失败原因的样本。先确认请求、目标集合或故障已到达预期阶段，再看结局。新增或改名时更新相应业务页，用原生枚举核对选择。适配外部平台或计划联网时先查[外部证据](#外部证据)。

## 按阶段选测

| 阶段 | 要补的证据 |
| --- | --- |
| TDD | 在约定入口先让最小用例因目标行为失败，再验证修复。改测试时用原故障或相邻反例证明断言能区分两者。 |
| 单票 | 验证修改的行为和实际调用方。原生参数或解析变更选对应 Provider 和接入样本。共享存储、执行服务或调度变更扩至受影响的跨进程、并发和失败路径。影响面不清时跑完整工作区。 |
| [同步集成](issue-tracker.md#同步集成分支) | 合并成功后看新增差异和冲突解决，重验交叉行为。相同来源、制品条件和范围的结论仍适用时可引用原结果。 |
| 独立审查 | 覆盖主要业务路径和高风险共享机制，说明未充分检查的重要路径。修复若引入关键机制、改变外部依赖条件或扩大影响范围，独立复核相关增量和实际调用方。常规局部修补按影响回归。对指定提交另构造能推翻关键假设的反例。CLI 用下述归档或探针。Core 使用该提交的干净副本和独立 target。 |
| PR CI | 核对最新 head 对应的实际 checkout SHA 和[完整离线检查](../../.github/workflows/ci.yml)，包括脚本测试、工作区测试和普通构建。依赖特性可能随目标组合改变。 |
| 模块交付 | 对照验收条件汇总证据，补跨票衔接、必要的外部契约或整库验证。标明尚未验证的能力和影响。PR 合并代表代码集成完成，真实网页适用性按下述[平台验收](#真实网页平台验收)确认。 |
| main | 核对实际合入提交及其完整离线 CI。PR 的结果不能代替 main。 |

复用时附原记录。源码、锁文件、构建特性或工具链、输入、隔离条件、验收目的有变化，或出现偶发失败，重验受影响的范围。保留首次失败、复测条件和结果。

## 工作区离线检查

在 Apple Silicon macOS 的仓库根目录执行。首次构建或锁文件变化后，在允许联网时先用 `cargo fetch --locked --target aarch64-apple-darwin` 准备依赖。工作区包含[合成名录](../../tools/registry/README.md#默认离线检查)，PATH 需有 Python 3.9+。

```sh
scripts/test-offline -p ai4ld-cli -- --list
scripts/test-offline -p ai4ld-cli -- --ignored --list
scripts/test-offline -p ai4ld-core --lib -- --list
scripts/test-offline -p ai4ld-cli --bin ai4ld -- --exact reference::cli_reference_is_current
scripts/test-offline --workspace
```

按 Cargo 目标和 libtest 完整名核对。用 `--test search` 等限定集成目标。过滤词默认按子串匹配，多词取并集。对照 `--ignored --list` 判断哪些需额外条件。枚举、帮助和仅编译不执行测试。实际运行看原始名单。Cargo 成功但有测试目标开始后未结算时，`test-offline` 返回 3。全部结算但没有通过项时返回 2。仅在明确更新时执行[参考生成命令](../cli/reference.md)，它先写文件再比较。

[离线脚本](../../scripts/test-offline)与[归档脚本](../../scripts/review-cli)使用锁定的 Cargo 离线解析和[隔离环境](../../scripts/test_env.py)。离线执行由 macOS sandbox-exec 阻断进程树对 IP 的出站连接，含环回 TCP，保留 Unix socket 和受控传输。依赖缺失或沙盒不可用时停止。使用短临时 HOME、TMPDIR 和隔离 Git。各样本按需隔离项目、配置、数据库和进程，核实清理。不得使用个人凭据、科研文件或应用数据。

工具链和依赖缓存仍由调用者提供。工作区可指定 `CARGO_TARGET_DIR`，归档始终独建。两者保留 `OPENALEX_REGISTRY`，仅传核实过的隔离副本绝对路径。两者都不继承 `AI4LD_UPDATE_REFERENCE`、`AI4LD_ADMISSION_WORKER`、`AI4LD_PROMOTION_WORKER`。并发收录和晋升用例由父测试启动 worker 并核对结果。

## 指定提交的 CLI

将 `sha` 设为审查指定的提交。当前检出的脚本打印完整 SHA，用 Git 归档该提交并编译，忽略工作树未提交内容。一次调用按顺序复用同一份源码和构建。下例只运行两项。

```sh
scripts/review-cli "$sha" --case offline_select_shares_uuid_and_completion_across_processes \
  --case refresh_selects_provider_and_purpose_on_the_same_doi
```

| 选择 | 实际执行条件 |
| --- | --- |
| 省略或 `--offline` | CLI 默认组，排除忽略项。 |
| `--case` 加完整名 | 在该提交 CLI 各目标中须唯一，含模块路径。也会执行忽略项，联网例会真实请求。 |
| `--stress` | 仅选 run_id 目标中忽略的 `repeated_concurrent_submissions`。 |
| `--registry` | 串行运行 CLI 中忽略且函数名以 `rebuilt_` 开头的用例。先[重建整库](samples/sources.md#来源名录验收)。 |
| `--online` | 串行运行 CLI 中忽略且函数名以 `online_` 开头的用例。此组和精确选择其中一例都解除 IP 限制。 |

记录 SHA、来源（工作区含本地差异、归档或外加探针）、目标、选择、实际运行条件及退出码。根据原生日志区分通过、失败、中止、忽略、被过滤和未验证。重复选择会再执行，按目标和完整名去重报告。后续组未运行时单列原因。

归档正常完成返回 0。组内 Cargo 失败时记录原始退出码和日志，继续后续组，最终返回 1。用法错误、空选择或名称不唯一停止，返回 2，先前组已失败则仍为 1。归档、准备或枚举失败，或 Cargo 成功但有目标未结算、通过数与预期不符，返回 3。不要用后续成功或包装命令的退出码覆盖原始失败。

## 外部证据

**迁移期临时约定**　默认直接复用 Allfold 已有的实站观察、研究、真实结构样本和已验证实现，按 AI4ld 架构适配。可从[固定提交和差异示例](../research/verification/README.md#首轮设计讨论已确认的范围)查起。仅对新增需求、实际行为差异、外部契约变化或证据缺口补研究。用 AI4ld 的实际入口验证接入。相关能力迁移完成后删除这项约定。

服务可用且实查能独立核实当前响应、权限、分页或端到端接入时，优先按业务页的完整名选一例。只核对测试分组时用离线枚举。共享脱敏结果，同一服务串行，额度耗尽即停，无需另建预算系统。

记录来源链接或提交、采样日期、查询与样本、访问身份类别及网络条件、可知的额度、实际到达的步骤和最小脱敏响应。区分本次与其他提交的观察，原样重测与换样对照分列。保留原始错误类别，移除凭据、个人信息和私有路径。

- 响应有效但业务断言失败时，对照原生证据定位偏差。权限或额度受限、上游故障、网络失败分别记录，避免推断未取得的状态码或宣称查无结果。
- 正式路径尚未接入时标明未接入。已有入口但未执行或未到达目标时标明未验证。受控传输不能证明正式托管或联网成功。
- 受限时，官方契约、已有真实响应和受控验证足以支持判断的能力可以列明未验项交付。关键证据不足时只暂停受影响的能力。

### 真实网页平台验收

网页、原生控件、浏览器交互和下载行为中，决定能否成功或能否接受结果的外部条件要有独立于合成测试的证据。实施期间先用离线样本、受控故障和真实 CEF 环回核实本地能力。合成站点能验证程序如何响应，无法证明真实站点提供同样的控件和行为。

涉及真实网页的模块默认在 PR 合入、main CI 通过后，按稳定提交集中验收一次。先核对可复用证据，公开页面与机构认证分开安排。工单不各自访问实站。机构访问遵循 [ADR 0024](../adr/0024-service-preparation-ownership.md#真实登录的验收边界)。根据观察调整实现，记录改动和验收对象，在同次安排和有效登录状态下只继续未完成的步骤。

取得充分证据后留存最小脱敏结构和行为样本，替换对应的正常合成页面、控件或响应，删除已完全取代且没有独立价值的用例。反例优先局部修改真实结构，保留受控故障、并发、取消、资源生命周期、异常响应和错误归属测试。后续调整用离线样本回归。仅平台变化、新增外部依赖、关键证据不足或实际使用出现无法解释的问题时补验实站。

## 一次性复现

把复现用例写成仓库外的 Rust 集成测试，执行 `scripts/review-cli "$sha" /绝对路径/probe.rs`。脚本仅向临时副本添加该测试，只运行这个文件中未忽略的用例，不能与其他组混用。探针用 `--nocapture` 保留原始日志，用 libtest 的 `--logfile` 独立核对外层通过数，子进程的输出不参与计数。仅此单目标模式依赖该已弃用选项。若工具链不再支持或记录缺失，验收失败。核对输出中预期用例的名称和结果。退出时清理副本和构建产物。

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

# AI4ld Testing & Verification · 审查与测量底稿

2026-12-13。基准为 [6f794be](https://github.com/dylaaan-booob/AI4ld/commit/6f794bef68e2afbc5fe304fb85fbefb4c2772f23)，本地、origin/main 与 GitHub main 一致，起始工作区干净。当前历史从 `1f24aeb` 起，Allfold 仅作为名录输入的来源。本文记录研究结果和待讨论建议，未改变生产行为、测试、CI 或工程约定。

**最高优先级是两处已复现的 Paper 身份问题。** 预印本的正式发表声明可将旧请求改投重收录的新 UUID。同一批相互冲突的修订声明仅改变分页和返回顺序，就会改变已有 Paper 的 DOI。默认测试和历史 CI 均通过。见[可复现反例及结果](counterexamples.md)。另有两个容易误判的成功信号，即测试因错误原因通过，以及指定测试组实际执行零项。

## 如何查证

- [工作空间、托管运行和共享执行服务](../verification-foundation.md)覆盖 #1、#9、#11 和共享 IPC。[文献身份、调查、关系和补全](../verification-literature.md)覆盖 #23、#36、#50、#52、#68、#69。[来源与高级检索](../verification-discovery.md)覆盖 #75 和本次 Retro 的跨语言、聚合与联网证据。三篇由独立静态审查形成，以下实验在静态审查后进行。
- [历史索引](history.csv)从 GitHub 的原生父项、PR 关闭引用和合并记录关联全部 80 张 Issue 和 11 个已合并 PR，均已关闭。#35 无独立关闭引用，`b786e9c` 直接进入 main。共取回 15 条普通评论，审查报告在 PR 普通评论中，原生 PR reviews 和行评论均为零。关联 PR 只表示交付范围，不能据此推断每个条件都曾验证。
- [逐例索引](cases.csv)由两 crate 75 个含测试的源文件、`--list`、`--ignored --list`、离线执行及 main 日志交叉核对。以 Cargo 目标和完整名为键，`tests/search.rs` 包含子模块，`src/lib.rs` 包含 Core 源内测试。每行给出具体场景、同组风险、源文件起始行、关键断言或助手行及处理建议。摘录按位置抽取首、中、末，省略处回原函数查证。完整名体现用例意图，观察到达情况另见专题。按组审查，未对每条断言单独做变异验证。没有仅凭同名、数量或耗时决定删除或下沉的用例。
- [43 个目标的耗时与选择](targets.csv)用 Cargo 目标连接逐例索引。并发下用目标时间评估运行该组的成本，不能均摊为单例时长。0.00 是 libtest 的显示精度。另有 0 项 Core doctest。[本机执行](local.csv)含墙钟、子进程 CPU 和退出码，命令列为范围记录，涉及临时样本的命令不能在原仓库直接重放。[CI 明细](ci.csv)按 run ID 回查 GitHub Jobs 与日志。[文档过滤](selectors.csv)指向 cli-review.md 的行号。所有清单均是基准快照。测试源码中用于断言的模拟授权头已遮盖。

## 执行范围与可疑通过

| 目标 | 默认通过 | 联网忽略 | 压力忽略 | 完整制品忽略 |
|---|---:|---:|---:|---:|
| CLI 源内及集成 | 288 | 31 | 1 | 3 |
| Core 源内 | 372 | 0 | 0 | 1 |
| Core 集成 | 97 | 0 | 0 | 1 |
| 合计 | 757 | 31 | 1 | 5 |

两处 `#[test]` 相关的条件分支让同一用例再以子进程执行。[Admission](../../../crates/ai4ld-core/tests/library.rs#L146) 和 [Promotion](../../../crates/ai4ld-cli/tests/library_flows.rs#L58) 由环境变量决定 worker，直接继承错误变量可能跳过父断言并写入 cwd。[命令参考](../../../crates/ai4ld-cli/src/reference.rs#L30)在 `AI4LD_UPDATE_REFERENCE=1` 时先写再比，普通检查须去掉此变量。CLI 的 dev-dependency 开启 Core test-support，工作区测试还启用 Tokio test-util，单包 CLI 测试未启用后者。用 `cargo tree -e features -i tokio` 对比 workspace、CLI、排除 dev 的图确认。正常构建仍有独立价值。[Cargo 特性说明](https://doc.rust-lang.org/cargo/reference/features.html)

[归档脚本](../../../scripts/review-cli)用当前检出的脚本归档指定提交并独建 target。一次组合调用实际耗时 79.30 秒，离线 288 通过、35 忽略，随后精确重跑异常帧 1 项通过，最后故意传不存在的名称，返回 2。独立通过仍为 288。默认、压力、按名称和外部 probe 走沙盒，在线组与 online_ 名称直通 Cargo。脚本按名称尾段前缀决定单例联网，批量组实际为 libtest 子串匹配加 ignored。本次仅用离线枚举核对两种规则恰好对应相同 31 项，未发起业务联网。用当前脚本对 [#22 合入版本](https://github.com/dylaaan-booob/AI4ld/commit/848148d) 执行 `--stress`，0 执行、4 过滤、退出 0。该版本确实还没有压力例。现版 `--case` 查存在性，压力、在线和外部 probe 缺少同等保证。后续组的用法错误也可能改变最终退出码。建议保留每组原始结果并核对非空选择、预期目标及名称。中止、过滤、忽略与通过分列。

| 隔离实验 | 实际信号 | 解释与处理建议 |
|---|---|---|
| [端点替换](../../../crates/ai4ld-cli/tests/runtime.rs#L139) | macOS Unix listener 发送 255，客户端读完关闭，再设 SO_RCVTIMEO，100/100 EINVAL。保持对端打开或发送前设置各 0/100。归档原测试仅在发送后加 25 ms，真实 CLI 下复现错误 22，join 失败，Drop 超时再次 panic，最终 SIGABRT、Cargo 101。 | 这是测试端顺序竞态。上述比例是强制顺序，不是自然发生率。保留端点 inode、权限、拒绝原因、原 Run 副作用和清理验证。超时前移，失败清理避免二次 panic。另一条异常帧误通过已由 [dec21f8](https://github.com/dylaaan-booob/AI4ld/commit/dec21f8) 修复。 |
| [Crossref 补全](../../../crates/ai4ld-cli/tests/crossref_revisions.rs#L147) | 原样仅打印 attempts，自动 3 项及刷新 1 项皆为 no_access。单独撤掉 Europe PMC 冷却不变。只去掉阻断 private 的文件，保持 IP 禁止，4 项全变 network，原断言仍通过。 | 已实证错误原因能冒充目标失败。核对接管、确切目标集合、逐项原因和重开结果。保留按服务分别放行的在线样本。 |
| [来源匹配](../../../crates/ai4ld-core/src/library/sources/tests.rs#L109) | linking_only 原行实际 InvalidResponse。仅同步嵌套 ids 后为 OutOfScope。两行均通过原断言。 | 一例证明副本矛盾，一例证明 ISSN-L 不能独立匹配，分别核对原因。 |
| [分组游标](../../../crates/ai4ld-core/src/provider/openalex/tests/keyword_cases.rs#L1546) | 把末尾 2024 改为递增的 2026，原断言仍通过。前面 2025 → -111 已违反数值递增。 | 先验证有序合法对照，再单独破坏页内或跨页顺序。当前测试能查出前段倒序，未隔离尾项。 |

## 名录与 Rust 之外的检查

按[维护记录](../../../tools/registry/2026-10-14/review.json)逐一核对四个输入的字节数和摘要，按[版次清单](../../../tools/registry/2026-10-14/manifest.json)核对保存制品和清单，只处理普通文件的隔离副本。Python 3.12.14、SQLite 3.53.1、Unicode 15.0.0，禁网执行 [test_build.py](../../../tools/registry/test_build.py) 五项共 8.82 秒。下表均为 Rebuild 的方法。

| 源码行与方法 | 独立反例与判据 | 建议 |
|---|---|---|
| 18 test_project_checks_real_partition_bytes_and_keeps_unnumbered_sources | 合成压缩分区先破坏再恢复，查投影不得发布、角色和候选统计。第一次破坏仅查 stderr 与缺文件。 | 核对失败码，保留新投影小样本并贯通 Rust。现需外部许可。 |
| 77 test_bad_input_cannot_replace_a_previous_artifact | 摘要清单损坏，非零、定位、无 stdout、旧内容逐字节保留。 | 保留发布失败前后对照。 |
| 92 test_review_requires_complete_consistent_partition_inventory | 同步篡改行数与摘要，仍应因清单不一致拒绝。 | 补失败码，保留语义层校验。 |
| 114 test_candidate_reports_relationship_counts_but_cannot_replace_a_release | 候选表数、分布、关系和第二次写入失败。 | 按需整库，复查第二次失败后字节不变。 |
| 130 test_fixed_projection_reproduces_reviewed_sqlite_and_public_manifest | 最终大小、摘要与反序列化清单。 | 保留发布复现。可评估把同一次输出交给 Rust，另留清单字节比较。 |

另执行正式 build.py 的 --output，4.37 秒，268,629 个来源、56,803,328 字节，SHA-256 为 `120d1d55de9c8fb53e93fa2b138d58214e2cb90c44528cd866c3d6412899899d`。SQLite 与旧制品、stdout 与清单分别逐字节相同。设置 OPENALEX_REGISTRY 指向重建文件，`scripts/test-offline --workspace --no-fail-fast -- --ignored rebuilt_` 恰选 5 项全过，19.02 秒。CLI 3 项 6.76 秒，安装 1 项 8.85 秒，正式读取 1 项 2.54 秒。固定投影缺 136 个原分区，不能还原原始 ISSN-L 角色。

额外试验从第一项合成测试的临时目录取出正式 --candidate 的 SQLite 和同次返回的 manifest，交给 Rust Registry::verify 和 lookup。按 ID 查到 S100000117 的 ISSN-L 为 2698-6752，号码数组为空、按号零命中。Nature 两个号码和全角别名均指向 S137773608，出版者正确。合成 0.14 秒，热目标追加探针含编译 0.59 秒，均通过。尚未消除外部许可依赖，未覆盖共享号码和整库分布，也未接入 CI。正式托管未接入。

## 时间花在哪里

Apple M5，10 核、24 GiB，macOS 27.2.1 26B131 arm64，Git 2.56.1，rustc/Cargo 1.100.1，锁定 Cargo.lock。独立 Git worktree 与 git archive 各有自己的空 target。Cargo 下载缓存已备，操作系统缓存未清空。未设 jobs、RUST_TEST_THREADS，使用工具链默认值，除明确的双目标试验外测量主序列串行。同期有轻量历史查询、静态审查。计时用单调时钟包围命令。临时短 HOME 和 TMPDIR，按白名单构造环境，隔离系统及全局 Git、无用户凭据，测试走 [test-offline](../../../scripts/test-offline)，其余构建与实验另套相同 IP 限制。未运行联网组。这里的冷指相应目录没有构建输出。对照优化时应同机同锁文件、同选择和并发重测，报告变化范围，并核对通过、失败与忽略的具体名单。

| 范围 | 墙钟秒 | 分解和适用条件 |
|---|---:|---|
| 独立工作树首次工作区 --no-run --timings | 22.44 | Cargo 报 22.02，45 个项目构建单元含普通库、命令和测试目标。Core lib test 耗时 14.2，普通库 7.1，任务有重叠。 |
| 第一次工作区 --list、热 --list | 14.89、0.65 | 第一次 Cargo 编译阶段只有 0.15 秒。其余时间包括启动枚举，未进一步归因到系统缓存或安全检查。 |
| 工作区热测试，--no-fail-fast | 51.56、51.16、51.15 | 三轮名单相同。各目标 libtest 合计 50.94、50.52、50.54，其中 Core 全部仅 4.20、4.29、4.20。 |
| 归档副本从空 target 按 CI 顺序全检 | 108.72 | fmt 0.46，Clippy 12.09，离线测试 86.83（编译 19.97，libtest 51.40，另约 15.46），正常构建 9.34。无 checkout 和安装工具链时间。 |
| 同目录无改动全检 | 51.87 | 0.44、0.22、51.12、0.09，连同上一轮均通过。 |
| 增量 --no-run | 0.10 / 0.62 / 4.35 | 无改动 / 仅在 CLI tests/search/openalex.rs 末尾添加注释 / 仅改 Core library/search/mod.rs 注释。Cargo timings 分别显示后两者重建 1 和 45 个项目单元。恢复各需 0.46、3.84。此为重编范围，不代表复杂逻辑改动成本。 |
| 单独测一次 search 测试链接 | 1.44 | 热依赖下 cargo rustc 单目标 test profile，临时 linker 用 /usr/bin/time 包住 /usr/bin/cc，驱动墙钟 0.22。无法由此推算所有目标的链接成本。 |
| 切换选择范围 | 22.37 / 0.26 / 11.00 | 工作区热后首次仅选 CLI 枚举在线名，编译 12.33。CLI 热枚举全部 0.26。仅选 Core --lib 首次枚举编译 10.40。三个图的特性不同。热 CLI 精确离线 Select 一例 3.05。 |
| Run ID 压力 | 8.92 | 6 客户端、100 个 ID，逐轮重叠结算，恰一份副作用。该次通过不证明无竞争。 |
| 已编译 search + runtime 同时执行 | 12.98、12.67 | 直接在同一沙盒规则下同时跑两个已有 libtest 二进制，每轮 88+9 通过、30 忽略。工作区原顺序下两者中位耗时之和 17.58。仅说明有重叠空间，未验证全套并发稳定性及 CI 收益。 |

[八轮分段实验，单位微秒](microseconds.csv)使用现有 Sandbox，每轮独立 HOME。中位数依次为三次 git config 加建样本 38.2 ms、十次 CLI --version 单次均值 4.62 ms、project create 95.6 ms、十次 library list 单次均值 3.98 ms、50 次小文件建读删单次均值 0.081 ms、两次 run start --wait -- /usr/bin/true 分别 71.1 和 65.2 ms、轮询至 socket 消失 1022 ms、清理目录 8.7 ms。首轮版本调用均值 63.8 ms，未剔除。两次 Run 含 Git 和存储，未隔离每项系统调用，也未逐轮核实服务 PID。[闲退计时](../../../crates/ai4ld-core/src/run/ipc.rs#L535)为一秒，[RunSandbox 清理](../../../crates/ai4ld-cli/tests/common/run.rs#L39)等待端点消失，有 pids 时另等退出。

优先检查多次建仓和等待服务退出。search 目标本机约 12.3 秒，run 开头的八个目标合计约 20.8 秒。只查状态的用例可先对照普通 Sandbox 加第二个目录，确保无需项目、跨目录结果、诊断和无 socket 仍受保护。涉及实际仓库归属、清理、重启、跨进程时序的样本保留原条件。未证明可以批量去掉 Git、复用服务、换成内存库或缩短生产闲退时间。

### GitHub CI

[66 次工作流](ci.csv)均成功，54 次 PR、12 次 main，job 合计 5,944 秒，未扣重叠，不能解释为开发等待时间。逐项从 Jobs 获取整秒时间，日志取得 checkout SHA、Cargo test 编译和各目标 libtest 报时。日志中下一目标的 Running 可能先于前一目标的结果行，按实际用例名归组。0 秒表示整秒差为零。52 次直接 cargo test，14 次走沙盒。PR 日志中的 checkout 均区别于触发 head。

- [#74 末次](https://github.com/dylaaan-booob/AI4ld/actions/runs/49005569172) 在 c59ad9f 用原命令通过 598 项。[合并后](https://github.com/dylaaan-booob/AI4ld/actions/runs/49006501845) b45947d 已含 #73，沙盒下 599 通过。组合变化带来新增证据。
- #91 九次 PR job 合计 1,186 秒，112–147 秒，中位 134 秒，默认通过数从 605 增到 757。[最终 PR](https://github.com/dylaaan-booob/AI4ld/actions/runs/49022040641) 的 head 为 682caa1，checkout 0db4c3d，job 134 秒。[main](https://github.com/dylaaan-booob/AI4ld/actions/runs/49050847695) 为 6f794be，job 150 秒，fmt 1、Clippy 20、测试 108、正常构建 16。测试编译 29.39，libtest 77.80，单 search 24.38。两者与本机不在同一环境。682caa1 与 main 的 Git tree 相同，未据此声称两者就是同一次验收。
- [工作流](../../../.github/workflows/ci.yml)检查 arm64，装 stable，再格式、全目标严格 Clippy、工作区离线测试、普通构建。无显式缓存步骤。把热本机耗时从 CI 直接扣除会高估缓存收益。先比较同条件下的还原和保存时间、命中内容与重编范围，再决定是否引入缓存或拆 job。

## 历史演进与下一步选择

以下本机会话前缀取自本次重建仓库。复盘记录只用于追踪提出过什么，实际落地看代码、[工单与审查原文](history.csv)。

| 阶段及原会话 | 已落实 | 尚无落地依据或保留条件 |
|---|---|---|
| #1，01a26817 | #9 → #10 处理旧二进制、准备失败越界、合并失败后继续检查和长输出。项目用 PR 合并结单。 | 并行合并仍会冲突，未改变并行策略。 |
| #11，01a268ab | #22 已处理 socket 路径与认领锁，随后 [b786e9c](https://github.com/dylaaan-booob/AI4ld/commit/b786e9c) 加入可选并发回归。 | 当时只采纳压力回归，未要求额外合并流程。四个过长路径的早期探针没有达到目标，不能当作四次正确通过。 |
| #23，01a268ef | #35 统一自身 DOI 与正式声明的表达、精简参考生成。 | 人为重复自身 DOI 的探针没有证实两个真实独立身份。交接问题在会话处理，额外 Provider 约定当时未采纳。 |
| #36，01a26974 | #50 → #51 补离线成功 Select、归档分组、拼写与位置证据。现行项目指引要求共享原提交并单读长规格。 | #47 两次外部准备失败均不能验证 Select。[旧 SDK 链接故障](https://github.com/dylaaan-booob/AI4ld/pull/51)在工具链对齐后复核通过。一次 Run 失联偶发失败原因未定，不归到当前 EINVAL。 |
| #52，01a26a64 | #68 → #73 网络隔离、双连接确定性 SQLite、按来源拆测试。#69–72 → #74 补修订语义。 | 额外报告自动化当时未采纳。第二次 Retro 的 Crossref 原因、文档入口、名称校验及退出码仍是问题。 |
| #75，01a26b6e | #91 修正号码角色、分组、配置警告和坏帧。历史 8 个探针、三次提交与联网观察详见[来源专题](../verification-discovery.md)。 | 本轮五条建议未实施。禁止把工单联网、独立探针、最终归档与 main 累加。 |

[验收文档](../../agents/cli-review.md)共 390 行、34,289 字节。114 次明确 --case 引用对应 112 个唯一名称，84 默认、25 联网、3 整库。第 172/182 行和 312/355 行各复用一次。28 个 Core --lib 示例合计匹配 465 次、278 个唯一名称，依据实际 Core 独立枚举与子串并集计算，未逐条重跑。其余在线用例仍可由 --online 选到。[合并示例](../../agents/issue-tracker.md#L23)和文档 137、146、157 行直接 cargo test，缺进程级 IP 限制。参考更新是显式写入操作，不能混入只读校验。

本机 #75 子会话 01a26bad-0516 的 679、843 条分别列出合并前后工作区检查，832 条为 cli-review.md 冲突，01a26baf-8463 的 602、686 条也有该文件冲突。01a26be9-3197 第 19 条读取含此文档的输出被截断，第 145 条外层 zsh 因 status 只读而失败。另见 01a26b96-5836 第 509 条、01a26bc5-c5ea 第 745、840 条。path 还会改变 PATH。应直接保留子进程退出值和原始日志，区分工具失败、包装失败与验证失败。建议中央文档只维护隔离、选择、清理、报告和按业务入口查找方式，业务样本与原生差异靠近对应测试，避免复制完整清单。

### 建议讨论的分工

1. **缺陷发现。** 身份、证据、删除和覆盖用正式 Core 加真实 SQLite，受控传输卡在请求与回复之间，成对改变顺序、分片、错误原因或一个身份条件。保留 Git 与文件、真实命令参数、stdout/stderr、跨进程、运行接管、崩溃与清理的独立证据。示例见三篇专题。下沉或合并要先让等效断言对相同历史故障报错，再比较通过结果、读取范围和代价。现阶段可去重的是重复执行和重复说明。
2. **共享机制。** Coordinator 集中验证同请求共享、取消、节奏、凭据和重启。各 Provider 单独证明请求路径、原生参数、解析、非等价的缺失语义和接入。Search 统一保留生命周期、迟到写保护和结果顺序，Completion 核对每个目标、覆盖和交付责任。每种接管协议需要真实 IPC 代表例。共享冷却不能证明选对服务，保留只阻断目标服务的对照。
3. **交付复用。** TDD 先跑能变红的最小目标，单票扩至改变的接口与调用方。同步集成成功后按实际差异复核交叉行为，快进且树、构建、配置和范围相同可引用已有结果。独立审查针对高风险假设另构造反例，指定提交 CLI 归档可一次多组。PR CI 验证远程组合和正常构建，交付补足受影响外部契约与未覆盖条件，main 核实实际合入和 CI。只保留相同结论的重复执行可讨论减免。来源、构建特性、工具链、隔离、输入、验收目的变化或有竞态疑点时重验受影响范围。
4. **外部证据。** 复用官方链接、查询及采样日期、最小脱敏原生响应和已知差异。每次实查单列 SHA、入口、原样本、网络条件、访问身份类别、消耗与剩余量（可知时）、到达步骤、判据和实际回执。明确业务偏差、上游错误、权限或额度、未接入、未验证。避免并发重复探测同一契约，为真实 CLI 留预算，收到额度耗尽信号即停。OpenAlex [认证](https://help.openalex.org/api/authentication/)说明匿名基础查询与后续游标权限不同，[分组说明](https://help.openalex.org/api/grouping/)允许多字段并受查询类型影响。历史探针没有保留状态码，不能认定 429。LCSH 直连受限与代理实查分别记录，Registry 真实制品经受控传输不等于托管可用。
5. **后续模块。** 按总体交接稿的跨模块时机，机构访问验收区分服务准备与实际授权，Browser 使用隔离 profile 和真实导航，Web Completion 区分 API 缺口、触发和取得证据，材料验证字节、来源、重复与失败保留，Human Interface 另验真实渲染和交互。依赖实际落地后加入对应场景，不提前建通用替身或生产入口。

### 首轮设计讨论已确认的范围

两项身份问题将独立修复、审查和交付，在下一业务模块前完成。单票及同步集成按风险选测，PR 和 main 保留完整离线检查。此处是专项决定，尚未实施。

迁移期允许直接复用 Allfold 既有外部 API 接入方案、实现、测试样本及验证成果。符合 AI4ld 需求的部分默认复用并适配现有架构，只在新增需求、实际行为差异、外部契约变化或证据不足时补充研究和验证。保留 AI4ld 实际集成验证。相关能力迁移完成后删除项目中的临时约定。

复用范围可从 Allfold 固定提交 336f47f2 查证。[原聚合实现](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/application/provider_search.py#L385-L455) 已处理 Count、单字段 Group、互斥 ISSN 拆分及截断，但删除了游标。[原测试](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_professional_search.py#L130-L158)可用于判断分片和全局排名。[LCSH 查询](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/application/research_vocabulary.py#L157-L193)与[受控样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_professional_search.py#L239-L263)支持复用建议与详情契约。多层、完整分组翻页、调查内保存及跨进程重读应核对 AI4ld 自己的路径。已有探针和测试足以回答的问题不重复访问外部服务。

后续讨论已确认[批量精查的可见性与选入时机](https://github.com/dylaaan-booob/AI4ld/blob/226183c5b775fc428d033363546376d39948966d/docs/adr/0021-crossref-batch-identity.md)。测试执行、工作树构建复用和并行方案按真实流程中的耗时、可靠性、隔离与维护成本比较后决定是否采用，不单独建设长期测量设施。外部服务可用时，进行有独立价值的联网验收。访问受限且官方契约、已有真实样本与受控验证足以支持相关判断时，记录未完成项后可以交付。关键证据不足时仅暂停受影响的能力。无需专门的访问预算管理机制。

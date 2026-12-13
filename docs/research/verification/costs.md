# 测试成本复核（#101）

2026-12-13。在 [dbd909b](https://github.com/dylaaan-booob/AI4ld/commit/dbd909bf2af55459d80e25dc2e9b8ba685e5f57f) 上比较。相对[研究基线](README.md#时间花在哪里)，锁文件和本机环境相同（Apple M5，10 核、24 GiB，macOS 27.2.1，Git 2.56.1，Rust 1.100.1），已有 #97–100 的检验变化。下列秒数按单调时钟包围命令。依赖已下载，未清系统缓存。默认 Cargo 和 libtest 并发。使用短临时 HOME、隔离 Git、`scripts/test-offline` 和独立归档，未运行真实联网、压力或整库。同期有 #92 修复审查、#102 核名和本票其他构建。以下区分串行对照和并发下的观察。

## 保留每例独立的 Git 配置

在[测试 Sandbox](../../../crates/ai4ld-cli/tests/common/mod.rs) 的临时 HOME 一次写入原有三项配置，省去每个样本三次 `git config --global`。实际建仓、提交、工作树、Git 全局配置覆盖与删除均保持原样。[新建项目](../../../crates/ai4ld-cli/tests/create.rs) 另读首次提交的真实作者。临时样本把姓名换成 other，作者断言失败（101），恢复 Scientist 后通过。原有缺邮箱、未出生分支、暂存笔记检查仍执行。

- 独立探针各建 8 个 HOME，计到 Sandbox 构造完成。原方式中位 40.53 ms（29.64–45.97），直接写 0.088 ms（0.076–0.375）。逐例真实建仓核对 trunk、作者和邮箱，再改写该 HOME 的作者。两组并发负载有变化，未按样本数外推墙钟收益。
- 用原归档 A 与改动工作树 B 各自的热 target，依次运行 A、B、B、A。对 `scripts/test-offline --workspace` 分别追加 `--test` 选择 config、discovery、metadata、library、paper_note、sandbox，含同名 Core 目标。每轮 77 项通过，用时 3.70、2.43、2.20、2.54 秒。B 当时尚未加 Git 助手的局部 dead_code 标注。
- 含作者断言的最终 B 与 A 再按同一顺序串行运行 config、sandbox、create（`-- --test-threads=1`）。每轮 26 项通过，用时 4.17、4.27、3.45、3.96 秒。两组范围重叠。采用的依据是消除重复进程和降低样本准备成本，整体提速幅度未确定。

## 构建与运行的取舍

| 范围 | 实测及决定 |
| --- | --- |
| 独立工作树 | 空 target 下 `--workspace --no-run --timings` 35.89 秒，首轮 `-- --list` 14.75 秒，随后 `--no-fail-fast` 66.41 秒，764 通过、37 忽略。同期还有另一组 Cargo 构建。 |
| 归档副本全检 | 原提交另建空 target，按 CI 顺序运行 fmt、严格 Clippy、脚本 8 项、工作区测试、普通构建，分别 0.67、22.47、10.42、128.69、18.92 秒，合计 181.17 秒。工作区编译 40.07 秒，764 通过、37 忽略。构建与其他实验重叠。 |
| 增量与链接 | 对热产物副本，仅改 CLI tests/search/openalex.rs 注释后 `--no-run --timings` 重建 1 个单元，用时 2.72 秒，恢复 0.81 秒。改 Core library/search/mod.rs 注释重建 45 个，用时 27.05 秒，恢复 8.19 秒。未把整个耗时归于链接。工作区热后 `--workspace --test search --no-run` 0.90 秒。首次改为 `-p ai4ld-cli --test search --no-run` 重建 12 个单元，34.99 秒，再次 0.69 秒。开发时可在同一特性组合内缩小目标，保留独立包和普通构建验证。 |
| 跨目录复用 | `cp -cR` 复制 2 GiB 热 target 到同提交的独立归档耗时 4.35 秒，随后 `--no-run` 0.63 秒。把 create 测试预期分支从 trunk 改为 wrong 并保留归档的旧 mtime，该例仍通过。仅更新 mtime 就因分支不符退出 101，恢复后通过。另在同一 target 并发执行上述两种 search 构建，落后半秒启动的工作区构建重建 0 个单元，仍报告等待构建目录锁，用时 34.55 秒。保留各树独立输出和指定提交的空 target。 |
| 服务与并行 | 每组 3 次真实 `run start --wait -- /usr/bin/true` 后等服务退出，两组共 1.00–1.03 秒每次。跨目录 registry status/remove 在无项目的临时目录也能通过，单改这类小样本无充分收益依据。保留项目上下文、服务闲退和进程清理。search 目标按 10、16 线程运行的 libtest 用时 13.94、12.81 秒，另一轮反序 9.76、13.24 秒，每次 88 通过、30 忽略。增加并发有重叠空间，仍缺全套稳定性和 CI 收益依据，未统一增加线程或另建调度器。 |
| GitHub CI | [PR 运行](https://github.com/dylaaan-booob/AI4ld/actions/runs/49058932119) head dbd909b，实际 checkout eaddd1f，job 约 141 秒。Clippy 19、脚本 4、工作区 103（编译 28.51，search 22.97）、普通构建 11 秒。[历史 main](ci.csv) 在 6f794be 的 job 为 150 秒。无同环境缓存传输净收益数据，不增加缓存、拆分 job 或额外工具。 |

## 首次失败和复核

热工作区改动后首次 `--workspace --no-fail-fast` 用时 64.79 秒，763 通过、37 忽略、1 失败，退出 101。[来源补全用例](../../../crates/ai4ld-cli/tests/search/sources.rs) `completed_source_check_reports_preference_failure_without_losing_coverage` 收到 completed，预期的 preference_warning.kind 却为 null。保留原判断，不把该轮计为提速。

使用 `scripts/review-cli dbd909b` 加仓库外探针，在未改动的基线独立归档复现等待窗口（31.34 秒，Cargo 101，归档脚本 1）。沿用该例的受控名录和 2198-4298，预置 S7407061930 缺号关注，持有 config.toml.lock。真实 `library complete --wait` 在锁释放前返回 completed，stderr 为空。写入损坏配置并释放锁，等服务退出后跨目录 `completion wait` 同一编号，回执包含 config 告警，stderr 为 config_error，覆盖仍有一项。探针用受控配置变更扩大窗口，原例从一开始就使用损坏配置。[补全处理](../../../crates/ai4ld-core/src/library/completion/mod.rs#L954)先提交结局，再采用号码和保存告警，[等待方](../../../crates/ai4ld-core/src/run/ipc.rs#L718)看到终态即返回。生产行为另行处理。

最终工作树复核 fmt、严格 Clippy、脚本 8 项、`scripts/test-offline --workspace` 和普通构建均通过。已有工作区测试产物，修改公共测试助手后重新编译，五步用时 0.60、13.62、13.18、71.76、11.25 秒。按 Cargo 目标、完整名和结果核对，764 通过、37 忽略，与改动前热工作区一致。该轮通过不能消除上述竞态。

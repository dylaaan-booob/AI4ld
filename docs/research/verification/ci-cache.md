# GitHub Actions 依赖缓存实测

2026-12-13，在公开仓库的 [PR #145](https://github.com/dylaaan-booob/AI4ld/pull/145) 测量两项完整作业。均使用 GitHub 托管的 macos-15-arm64 镜像 20261207.0585.1、rustc/Cargo 1.100.1 和 [#143 的 dev 配置](rust-build.md)。表中按 Jobs API 的开始和结束时间计算秒数，含设置、依赖恢复、压缩上传与清理，不含排队。两项作业并行。每行的两个作业均检出同一合并提交。

| 实验 | PR head | checkout | workspace | desktop | 恢复或未命中查询 | 缓存后处理 |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| [原基线](https://github.com/dylaaan-booob/AI4ld/actions/runs/49122088220) | b1bacb5 | ee81714 | 451 | 540 | — | — |
| [合入 #141 后无缓存](https://github.com/dylaaan-booob/AI4ld/actions/runs/49122683906) | 790e904 | 1e55cb6 | 490 | 614 | — | — |
| [冷缓存](https://github.com/dylaaan-booob/AI4ld/actions/runs/49122792345/attempts/1) | 79b6efd | 2c7fca8 | 442 | 513 | 1 / 1 | 25 / 22 |
| [同提交命中](https://github.com/dylaaan-booob/AI4ld/actions/runs/49122792345/attempts/2) | 79b6efd | 2c7fca8 | 361 | 171 | 4 / 23 | 0 / 1 |
| [Core 加一行注释](https://github.com/dylaaan-booob/AI4ld/actions/runs/49123838644) | b781d1b | 688ddb9 | 286 | 215 | 6 / 22 | 1 / 2 |

最后两列按 workspace / desktop 排列。首次未命中后，actions/cache 分别压缩上传 148,375,277 和 713,538,010 字节。#141 将脚本测试从 18 项增至 24 项，同覆盖对照取 790e904。Rust 离线测试每轮 832 通过、63 忽略。不同托管机的速度有波动，冷缓存跑得较快不能归因于缓存。

## 取舍

保留[两项作业各自的依赖缓存](../../../.github/workflows/ci.yml)。同提交重跑和 Core 小改均命中各自冷写入时的完整键，跳过上传。相对 790e904，workspace 分别少用 129、204 秒，desktop 分别少用 443、399 秒。即使用较快的原基线和较慢的命中结果对照，净差仍有 90 和 325 秒。每种条件各测一次，结果支持保留这两组缓存，无法单独估计每个子目录的贡献。

- workspace 的 Clippy 步骤从 80 秒降至 28、19 秒。Cargo 的 `Checking` 和 `Compiling` 记录从 330 条降至 6 条，余下的均为 Core 和 CLI。测试和普通构建都重新编译了项目。
- desktop 的 bundle 步骤从 466 秒降至 71、98 秒，其中 Helper 的 release 构建从 150 秒降至 1.30、1.86 秒。整项作业的 Cargo 检查和编译记录从 756 条降至 64 条，仍编译宿主、Core、Helper 程序和部分第三方依赖，包括 objc2 和 aws-lc-sys。每轮均重新打包、执行全特性 Clippy、编译 desktop-test。

## 缓存范围与失效

- 用 actions/cache v5 对应的 `@actions/cache` 5.1.0 解析本机 Cargo 1.100.1 的构建目录，核对包名与排除范围。根和桌面独立保存 crates.io 索引、压缩包和各自的 `target/debug/build/<包名>`，排除 `ai4ld-*`。不保存整个 target、增量目录、应用包、Cargo 凭据或浏览器数据。每个 runner 只写本机副本。
- 桌面同时保存解包的 CEF 154.0.34，省略压缩原包。Tauri CLI 3.0.0-alpha.6 [生成 Helper 清单并用路径依赖构建](https://github.com/tauri-apps/tauri/blob/tauri-cli-v3.0.0-alpha.6/crates/tauri-bundler/src/bundle/macos/cef_helper.rs)，因此保留两个 CEF crate 的展开源码及 Helper 的 host 和 arm64 release 依赖。清单、生成的锁文件、Helper 源码及其可执行文件均由打包步骤重新产生。
- 两项作业按操作系统、架构、镜像版本、rustc、Cargo 及各自的锁文件和清单区分。两者都纳入工具链配置、Cargo 配置与工作流，覆盖构建命令及特性选择。桌面还纳入 Core 清单、npm 清单及锁文件和 Tauri 配置。无回退键。用 `@actions/glob` 在归档副本逐项修改锁文件、清单、工具链文件、工作流和桌面配置，相应摘要改变。单改 Core 源文件，两项摘要均保持不变。依赖变更的失效验证在本地完成，远端测了无缓存、首次写入和两种命中。

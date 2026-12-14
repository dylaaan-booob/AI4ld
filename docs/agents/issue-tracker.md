# Issue tracker

项目需求、规格和工单集中在 GitHub Issues，通过 `gh` 操作。执行写入前用 `gh repo view --json nameWithOwner` 确认当前仓库解析为 `dylaaan-booob/AI4ld`。

## Issue 操作

- 创建 Issue 用 `gh issue create --title "..." --body-file <文件>`。
- 列出待办用 `gh issue list --state open`，按需加 `--label`。获取工单用 `gh issue view <编号> --json number,title,body,labels,comments`。
- 分开读取当前工单和父规格。长父规格单独输出，超出单次输出预算时按章节分段读完。其他工单、[相关 ADR](domain.md) 和源码按需另读。长 diff 先看 `--stat`，再按文件查看。输出被截断时先补读缺失部分。
- 使用 GitHub 原生子 Issue 表达父子关系。创建时用 `gh issue create --parent <父编号> ...`，已有工单用 `gh issue edit <父编号> --add-sub-issue <子编号>`。
- 使用 GitHub 原生 Issue 依赖记录阻塞。创建时用 `gh issue create --blocked-by <阻塞项编号> ...`，已有工单用 `gh issue edit <工单编号> --add-blocked-by <阻塞项编号>`。
- 用 `gh issue view <编号> --json blockedBy` 读取 GitHub 原生依赖，建立初始任务图。执行 `implement-spec` 期间，主 Agent 跟踪已合入集成分支的工单，每次合入后重新判断哪些工单可以开始。本次实施中的前置工单合入集成分支后即解除相应阻塞，无需提前关闭 Issue。本次实施范围外的阻塞项仍以 GitHub 上的关闭状态为准。
- 添加评论用 `gh issue comment <编号> --body-file <文件>`。更新标签用 `gh issue edit <编号> --add-label <标签>` 或 `--remove-label <标签>`。
- 工程实施通过合并 Pull Request 结单。PR 以仓库默认分支为目标，在正文中为对应规格和每张工单分别写明 `Closes #<编号>`。实施期间保持这些 Issue 开放，由 GitHub 在 PR 合并后自动关闭。无需代码交付的 Issue 可先评论说明结果，再用 `gh issue close <编号>` 手动关闭。

## 同步集成分支

并行工单复用同一段已验证实现时，优先共享原提交及其祖先关系，避免重复 cherry-pick 产生相同补丁的独立提交。若原提交或其祖先包含尚未就绪的其他改动，等所需能力合入集成分支后再同步。

在工单分支上先提交已验证的修改，再合入最新集成分支。用 `&&` 连接合并和依赖合并结果的检查。按[实际差异和调用方选测](cli-review.md#按阶段选测)。例如，`integration` 为本次集成分支名且需核对整个工作区时，执行

```sh
git merge --no-edit "$integration" && scripts/test-offline --workspace
```

合并失败时停止后续验证。保留原命令的输出和退出码。若外层脚本赋值或日志管道出错，单独报告包装错误，不能据此判断测试结果。处理冲突时先合并源码和测试，若涉及 CLI 语法或参考文档，从合并后的 clap 定义[重新生成命令参考](../cli/reference.md)。完成合并后，用 `git merge-base --is-ancestor "$integration" HEAD` 确认包含集成分支最新提交，验证通过后再交给合并代理。

## 合入后释放工单编译产物

实施者在新工单工作树中使用独占构建目录，将验收日志、诊断和截图保存在工作树外。交接时列明工作树、分支、验收通过的提交、证据位置、本票新建的构建目录、相关进程退出情况及后续复用需求。

合并代理在当前集成分支根目录运行 [release-target](../../scripts/release-target)，逐个处理本次交接的独占目录。参数依次为集成分支、工作树物理绝对路径、工单分支、验收提交完整 SHA 和目录（`target` 或 `desktop/src-tauri/target`）。

```sh
scripts/release-target "$integration" "$tree" "$branch" "$sha" target
scripts/release-target "$integration" "$tree" "$branch" "$sha" target --release "$digest"
```

第一条命令只预览。核对清单确实只有本票可重建的产物，外部证据可读，实施、验收及相关进程都已结束，无需复用，期间不会再启动。确认后将预览末行摘要作为第二条命令的 `digest`。清理前检查失败或有疑问就保留。清理后复核外部证据。删除或事后核对失败时查验实际剩余内容，不推定全部保留。记录结果，工作树和分支留到最终清理。

## Pull requests as a triage surface

**PRs as a request surface: no.**

`triage` 的受理范围为 GitHub Issues。

## Wayfinding

- `wayfinder` 用带 `wayfinder:map` 标签的 Issue 维护工作地图。子工单通过 GitHub 原生子 Issue 关联，类型标签为 `wayfinder:research`、`wayfinder:prototype`、`wayfinder:grilling` 或 `wayfinder:task`。
- 按地图顺序选择未关闭、未分派且没有未关闭阻塞项的子工单。用 `gh issue edit <编号> --add-assignee @me` 领取。
- 完成后在工单记录结果并关闭，在地图的 Decisions-so-far 中补充结论和链接。

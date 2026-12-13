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

每票合入集成分支后，合并代理及时核对并释放闲置产物。任一条件不满足或无法确认就保留。仅处理本轮交接的工单，不扫描历史工作树。工作树和分支留到原流程最终清理。

1. 用 `git worktree list --porcelain` 核对工单路径、分支和 HEAD。在该工单根目录确认 HEAD 仍是已验收的提交，且 `git merge-base --is-ancestor HEAD "$integration"` 成功。确认实施者和验收者均不再使用产物，构建、测试、执行服务、桌面宿主和 Helper 等相关进程均已退出，清理期间不会再启动。
2. 逐个核对本票新建的 `target/`（含桌面增量验证产物）或 `desktop/src-tauri/target/`。只有整个目录都用于本票独占且可重建的编译产物时才可释放。跳过路径含符号链接、挂载或重定向的目录，以及外部目录、共享缓存和其他工作树。不要依据当前 Cargo 配置推断清理范围。
3. 以根目录的 `target/` 为例，用 `find -P target -ls` 展开核对内容，用 `git ls-files -- target/` 排除跟踪文件，查看 `lsof -nP +D target` 的输出和诊断。发现占用、检查异常、混有无关文件、未提交工作或尚需保留的证据时跳过。macOS 上有占用时也可能返回 1，空输出不能代替进程退出确认。
4. 记录 `git status --short` 和 `du -sk target` 的结果，用 `git clean -ndX -- target/` 预览。预览可能折叠整个忽略目录，不能证明内容归属。确认只列出已核实的目录且交接条件未变，才执行 `git clean -fdX -- target/`。桌面独立构建时把上述路径完整替换为 `desktop/src-tauri/target/`。复核目录占用、工作树状态和证据可读性，记录结果或跳过原因。

## Pull requests as a triage surface

**PRs as a request surface: no.**

`triage` 的受理范围为 GitHub Issues。

## Wayfinding

- `wayfinder` 用带 `wayfinder:map` 标签的 Issue 维护工作地图。子工单通过 GitHub 原生子 Issue 关联，类型标签为 `wayfinder:research`、`wayfinder:prototype`、`wayfinder:grilling` 或 `wayfinder:task`。
- 按地图顺序选择未关闭、未分派且没有未关闭阻塞项的子工单。用 `gh issue edit <编号> --add-assignee @me` 领取。
- 完成后在工单记录结果并关闭，在地图的 Decisions-so-far 中补充结论和链接。

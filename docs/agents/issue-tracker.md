# Issue tracker

项目需求、规格和工单集中在 GitHub Issues，通过 `gh` 操作。执行写入前用 `gh repo view --json nameWithOwner` 确认当前仓库解析为 `dylaaan-booob/AI4ld`。

## Issue 操作

- 创建 Issue 用 `gh issue create --title "..." --body-file <文件>`。
- 获取工单用 `gh issue view <编号> --json number,title,body,labels,comments`。列出待办用 `gh issue list --state open`，按需加 `--label`。
- 使用 GitHub 原生子 Issue 表达父子关系。创建时用 `gh issue create --parent <父编号> ...`，已有工单用 `gh issue edit <父编号> --add-sub-issue <子编号>`。
- 使用 GitHub 原生 Issue 依赖记录阻塞。创建时用 `gh issue create --blocked-by <阻塞项编号> ...`，已有工单用 `gh issue edit <工单编号> --add-blocked-by <阻塞项编号>`。
- 用 `gh issue view <编号> --json blockedBy` 读取 GitHub 原生依赖，建立初始任务图。执行 `implement-spec` 期间，主 Agent 跟踪已合入集成分支的工单，每次合入后重新判断哪些工单可以开始。本次实施中的前置工单合入集成分支后即解除相应阻塞，无需提前关闭 Issue。本次实施范围外的阻塞项仍以 GitHub 上的关闭状态为准。
- 添加评论用 `gh issue comment <编号> --body-file <文件>`。更新标签用 `gh issue edit <编号> --add-label <标签>` 或 `--remove-label <标签>`。
- 工程实施通过合并 Pull Request 结单。PR 以仓库默认分支为目标，在正文中为对应规格和每张工单分别写明 `Closes #<编号>`。实施期间保持这些 Issue 开放，由 GitHub 在 PR 合并后自动关闭。无需代码交付的 Issue 可先评论说明结果，再用 `gh issue close <编号>` 手动关闭。

## Pull requests as a triage surface

**PRs as a request surface: no.**

`triage` 的受理范围为 GitHub Issues。

## Wayfinding

- `wayfinder` 用带 `wayfinder:map` 标签的 Issue 维护工作地图。子工单通过 GitHub 原生子 Issue 关联，类型标签为 `wayfinder:research`、`wayfinder:prototype`、`wayfinder:grilling` 或 `wayfinder:task`。
- 按地图顺序选择未关闭、未分派且没有未关闭阻塞项的子工单。用 `gh issue edit <编号> --add-assignee @me` 领取。
- 完成后在工单记录结果并关闭，在地图的 Decisions-so-far 中补充结论和链接。

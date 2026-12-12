# 分离 CLI 业务结果、诊断和用户介入信号

外部 AI 需要直接消费科研领域对象，并判断操作是否完成、是否需要研究者参与。CLI 在 stdout 输出完成后的业务结果，在 stderr 逐行输出业务诊断，用退出码表达整体执行结果。命令语法和原生帮助由 clap 维护，Core 提供类型化领域结果和错误。

## 结果的范围

`context` 是工作空间定位入口。它只返回 `directory`、`project`（`name`、`main_worktree`）、`worktree`（`path`、`branch`、`head`）和 `workspace_note`（`path`、`exists`），目录语义见 [ADR 0002](0002-explicit-workspace-context.md)。路径均为绝对路径，目录对应规范化的实际位置。Git Common Directory 供内部识别仓库，新增工作树的默认存放目录只在需要时解析。定位不读取笔记正文、扫描文件变更、计算 Diff 或列举其他工作树。

分支名不带 `refs/heads/` 前缀。detached HEAD 时 `branch` 为 `null`，尚无首次提交时保留分支名且 `head` 为 `null`。其他情况下 `head` 为完整提交 SHA，不能据此推断未提交内容。笔记不存在仍返回固定路径。查询失败须报告错误，不能用空值代替。

创建和注册返回最终 Context。项目列表及解除注册复用 Project，解除注册返回变更前的信息。工作树列表只在 Worktree 上增加本次调用的 `current`，包括仍有效的锁定工作树。确认已失效的项只产生警告，不自动清理或修复 Git 记录。列表直接输出数组，领域对象使用紧凑 JSON，单值配置输出实际生效的文本值。

## 诊断

| 退出码 | 含义与输出 |
|---|---|
| 0 | 成功。默认无诊断，非阻断性警告不影响业务结果。显式帮助与版本沿用 clap。 |
| 1 | 业务失败。必要步骤未完成时遵循[现场保留原则](0014-preserve-partial-results.md)。 |
| 2 | 参数解析或用法错误，由 clap 提供原生诊断。 |
| 4 | 具体业务明确需要用户介入，诊断说明原因。首版只确立契约，不为触发该状态增加命令或恢复机制。 |

失败时 stdout 为空。每条业务诊断是一个独立 JSON 对象，包含 `level`、稳定的 snake_case `code` 和 `message`，按需附加 `path`、`cause`。Git 输出和退出码由 AI4ld 结合操作解释，不直接透传。

命令参考由真实 clap 定义确定性生成，领域说明单独维护。两者随源代码版本管理，CI 比较生成结果并用实际 CLI 调用验证业务契约。CLI 运行不依赖文档文件。

# 本机 Git 仓库与 Worktree 的识别和创建

按 [AI4ld 术语表](../../GLOSSARY.md) 和 [ADR 0001](../adr/0001-git-research-workspace.md)，一个 Research Project 对应一个普通 Git 仓库，可以包含多个 Worktree。下文区分仓库归属、工作树位置和应用保存的项目 ID。

## 开源实现

以下结论来自固定提交的源码阅读，未运行这些应用。

### synthetic-sciences/openscience

- [从目录打开项目](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/project/project.ts#L279-L339)时，`sandbox` 取自 `git rev-parse --show-toplevel`，`worktree` 取自 `--git-common-dir` 的父目录。在常规 `.git` 布局下，前者指当前工作树，后者指主工作树。
- [查找记录](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/project/project.ts#L111-L150)时比较规范化的 `worktree` 路径。[选择 ID](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/project/project.ts#L350-L403) 时复用匹配的 `prj_` 记录，否则创建随机 UUID。路径的 SHA-256 用于锁文件名。打开其他工作树会把路径加入 `sandboxes`，[读取列表](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/project/project.ts#L800-L809)时只检查目录是否存在。
- [按 ID 打开](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/project/project.ts#L225-L265)时，目标目录缺失会报 `missing_directory`。[旧记录迁移](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/project/project.ts#L473-L498)合并同一路径下的历史记录。[创建工作树](https://github.com/synthetic-sciences/openscience/blob/c3aacb5da3befeea370d89b2dbde8aadab60128c/backend/cli/src/worktree/index.ts#L291-L336)另行选择目录和分支，调用 `git worktree add --no-checkout -b`，再异步检出和启动。

**推论**　若只移动关联工作树，且 Git 仍能解析到原共享目录，从新位置打开仍可找到同一项目。若主目录移动后新旧路径不再解析到同一位置，且新位置没有记录，从新位置打开会获得新 ID。复制到新位置且拥有独立 `.git` 的仓库和另行 clone 的仓库同理。反过来，用另一个仓库替换原路径的内容可能复用旧 ID。上述查找不依赖首次提交。

### ai4s-research/open-science

[新建项目](https://github.com/ai4s-research/open-science/blob/a64b40f34385d059afd6ec89899ee2f62feaf24d/crates/osd-core/src/project.rs#L248-L276)时把随机 ID 写入 [`.openscience/project.json`](https://github.com/ai4s-research/open-science/blob/a64b40f34385d059afd6ec89899ee2f62feaf24d/crates/osd-core/src/project.rs#L90-L115)。[原地导入外部目录](https://github.com/ai4s-research/open-science/blob/a64b40f34385d059afd6ec89899ee2f62feaf24d/crates/osd-core/src/project.rs#L397-L463)时，应用在自己的目录中保存该文件和外部路径 `source_path`。[列出项目](https://github.com/ai4s-research/open-science/blob/a64b40f34385d059afd6ec89899ee2f62feaf24d/crates/osd-core/src/project.rs#L599-L660)时跳过已失效的外部路径。[复制导入](https://github.com/ai4s-research/open-science/blob/a64b40f34385d059afd6ec89899ee2f62feaf24d/crates/osd-core/src/project.rs#L470-L500)会清除复制来的应用元数据并写入新记录。

**推论**　应用管理的项目目录改名后，只要保留元数据且仍在扫描范围内，原 ID 就可继续使用。原地导入的外部目录移动后，若旧路径消失，项目就会从列表中消失。若手工复制项目，连同元数据一起放入扫描范围，就可能产生重复 ID，按 ID 查找只取首个匹配项。该导入逻辑没有按 Git 共享目录归并工作树。

### VS Code 内置 Git 扩展

[查找已打开的仓库](https://github.com/microsoft/vscode/blob/ecdea5e3f9b2c3d2cffa2dd57dfc1bbf0dacb5bc/extensions/git/src/model.ts#L1065-L1086)时先比较工作树根路径，再比较 `realpath`。[解析 Git 目录](https://github.com/microsoft/vscode/blob/ecdea5e3f9b2c3d2cffa2dd57dfc1bbf0dacb5bc/extensions/git/src/git.ts#L583-L614)时分别读取 `--git-dir` 和 `--git-common-dir`，随后[从共享目录枚举工作树](https://github.com/microsoft/vscode/blob/ecdea5e3f9b2c3d2cffa2dd57dfc1bbf0dacb5bc/extensions/git/src/git.ts#L3222-L3271)，读取各自的 `HEAD` 和关联工作树的 `gitdir`。[创建工作树](https://github.com/microsoft/vscode/blob/ecdea5e3f9b2c3d2cffa2dd57dfc1bbf0dacb5bc/extensions/git/src/repository.ts#L1900-L1947)时可从分支名生成目录并避开已知的路径冲突，默认起点为 `HEAD`，底层[调用 Git](https://github.com/microsoft/vscode/blob/ecdea5e3f9b2c3d2cffa2dd57dfc1bbf0dacb5bc/extensions/git/src/git.ts#L2417-L2431)。

**推论**　同一仓库的工作树可以分开打开，同时查到彼此的归属。读出 `HEAD` 中的分支引用不要求该分支已经有提交。显式指定 `HEAD` 为创建起点则需要解析出对应提交，不能依赖 [Git 在省略起点时自动建立未生分支的行为](https://git-scm.com/docs/git-worktree/2.56.0#_commands)。这里的路径比较只说明运行期如何去重，不能证明目录移动后能恢复原项目身份。

### ResearAI/DeepScientist

[创建函数和路径约定](https://github.com/ResearAI/DeepScientist/blob/b36624417f0c6b8238ec02db37b94d6db2faa5b0/src/deepscientist/gitops/service.py#L54-L92)将运行 ID 映射到 `.ds/worktrees/` 下的目录，并按分支是否存在选择 `git worktree add` 或 `git worktree add -b`。函数遇到非空目标目录直接返回 `ok=True, created=False`，报告的 `head` 从源仓库目录读取。

**推论**　这个返回值无法证明目标目录是指定仓库的 Worktree，也无法确认目标当前检出的提交。要核实外部工具创建的工作树，应从目标目录重新查询 Git。

### GitHub Desktop

仓库缺失时，[界面提供 Locate](https://github.com/desktop/desktop/blob/55215bf2b21ea579b8582288b7aa79ecaf6158e5/app/src/ui/missing-repository.tsx#L78-L88)。用户选择目录后，[应用重新查询 Git 并更新路径](https://github.com/desktop/desktop/blob/55215bf2b21ea579b8582288b7aa79ecaf6158e5/app/src/lib/stores/app-store.ts#L10214-L10258)，包括工作树根、Git 目录和主工作树位置。[存储层按原记录 ID 更新](https://github.com/desktop/desktop/blob/55215bf2b21ea579b8582288b7aa79ecaf6158e5/app/src/lib/stores/repositories-store.ts#L525-L635)。

**推论**　用户可以通过指定新位置来延续一条记录。内部记录 ID 使引用该记录的其他数据可以保持关联，但判断新旧位置是否对应同一仓库仍然需要额外依据，此处由用户选择。

## 工具的公开契约

- [Worktrunk 项目配置](https://worktrunk.dev/config/)按主要远程仓库 URL 派生的名称区分配置，无远程时使用仓库规范化路径。这种配置允许多个 Clone 共用偏好。AI4ld 还需要分别判断每个本地仓库是否已注册。[其裸仓库示例](https://worktrunk.dev/tips-patterns/)把共享仓库放在项目目录的 `.git/`，把各工作树放在同级子目录，另需约定新工作树的路径。
- [Codex 桌面端 Worktree 文档](https://developers.openai.com/codex/app/worktrees/)以本地检出目录为操作入口，从所选分支的 HEAD 提交创建默认处于 detached HEAD 的工作树。Codex 管理的工作树有自动清理和快照恢复机制。该文档没有明确承诺以裸仓库根为入口，也不足以判断从裸仓库的关联工作树使用全部桌面功能是否可靠。本次未操作 Codex 桌面端进行兼容性验收。
- [Apple 的文件定位指南](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/AccessingFilesandDirectories/AccessingFilesandDirectories.html)说明持久化 URL bookmark 通常能在改名或移动后重新找到文件。若未来需要 macOS 自动追踪，可单独评估这种机制。Git 工作树之间的链接仍需由 Git 维护。

## 本机 Git 行为验证

在 Apple Silicon macOS 上用 Git 2.56.1、隔离配置和临时目录验证。普通仓库和裸仓库均指定初始分支名 `main`，无远程。每种创建测试均使用未占用的目标路径。对照 [git-rev-parse](https://git-scm.com/docs/git-rev-parse) 和 [git-worktree](https://git-scm.com/docs/git-worktree)。

| 运行目录 | `--is-bare-repository` | `--show-toplevel` | `--git-common-dir` 指向 |
|---|---|---|---|
| 普通主工作树 | false | 主工作树根 | 主工作树的 .git |
| 普通关联工作树 | false | 当前工作树根 | 主工作树的 .git |
| 裸仓库根 | true | 失败，退出码 128 | 裸仓库根 |
| 裸仓库的关联工作树 | false | 当前工作树根 | 裸仓库根 |

从各工作树执行 `git worktree list --porcelain` 返回同一份列表。裸仓库的首项带有 `bare` 标记。若需要区分共享仓库布局，仅在当前工作树检查 `--is-bare-repository` 不够。

| 起始状态 | 操作 | 实测结果 |
|---|---|---|
| 普通仓库无提交，仅有未跟踪的 WORKSPACE.md | `git worktree add -b try ../try HEAD` | 退出码 128，HEAD 无法解析 |
| 同上 | `git worktree add ../other` | 自动采用 orphan，新工作树只有 .git |
| 仅提交 WORKSPACE.md 后 | 分别使用上面两种命令 | 都成功，起点为同一提交，均检出笔记 |
| 新建空裸仓库 | `git worktree add ../main` | 成功，首个工作树可写入笔记并提交 |
| 在 main 首次提交后 | 从裸根执行 `git worktree add ../other` | 成功，继承笔记 |
| 裸根 HEAD 指向 main，只有 first 分支已提交 | 从裸根添加工作树 | 默认起点失败，显式指定 first 成功 |

补充验证了两种会影响用户文件的情形。

- 在没有配置提交身份的隔离环境中，暂存新建的 `WORKSPACE.md` 后执行 `git -c user.useConfigOnly=true commit -m "Initialize workspace"`，退出码为 128。仓库没有提交，笔记仍处于已暂存状态。
- 以临时身份提交初始笔记后，再暂存笔记的修改并新增一个未跟踪文件。执行 `git worktree add -b test ../test HEAD` 后，新工作树只有已提交的笔记，源工作树的暂存条目和未跟踪文件均保持原状。

普通主工作树不能用 `git worktree remove` 移除。裸仓库的第一棵干净工作树与其他关联工作树一样可被移除。单独移动普通主目录或裸仓库根后，两种布局的关联工作树均出现 `git status` 失败，在新根执行 `git worktree repair` 后恢复。

## 共享配置与路径解析补充验证

在隔离的 Git 2.56.1 环境中使用 `P/main` 主工作树和 `P/proof` 关联工作树，另建一个 Git 目录分离的非裸仓库。

- 两棵工作树都能用 `git config --local` 读到 `P/main/.git/config` 中的 `ai4ld.name` 和 `ai4ld.worktreeRoot`。启用 `extensions.worktreeConfig` 并为 `proof` 单独设置同名配置后，默认读取结果受覆盖，`--local` 仍读到共享值。参见 [git-config 的配置作用域](https://git-scm.com/docs/git-config#Documentation/git-config.txt---local)。
- 从 `P/proof/sub` 执行 `git worktree list --porcelain` 能列出两棵工作树。在容器 `P` 中执行 `git rev-parse --show-toplevel` 返回 128，Git 不向下查找工作树。
- 用 `git init --separate-git-dir` 将共享目录与主工作树分离后，从主工作树或显式指定共享目录运行 `git worktree list --porcelain`，首项都给出了分离的 Git 目录。直接在真实主工作树内运行 `git rev-parse --show-toplevel` 则返回正确的工作树根目录。这一结果只覆盖实测的分离布局。

## 设计结论

Git 工作树之间的链接由 Git 维护，项目身份由仓库本地共享配置标记。重新发现已移动的项目时可以重建索引，Git 链接损坏仍需单独修复。已确定的范围见 [ADR 0006](../adr/0006-non-bare-research-projects.md)、[ADR 0008](../adr/0008-project-identity-and-index.md) 和 [ADR 0009](../adr/0009-worktree-locations.md)。

## 修复关联工作树默认存放目录

只要共享配置中的 [`ai4ld.name` 有效](../adr/0008-project-identity-and-index.md)，`ai4ld.worktreeRoot` 缺失或无效时，仓库仍是科研项目。AI4ld 不提供专用更新或修复命令。在任一工作树或其子目录中用 [`git config --local`](https://git-scm.com/docs/git-config#_options) 检查该项，确认目标后写入并复查。

```sh
git config --local --get-all ai4ld.worktreeRoot
git config --local --replace-all ai4ld.worktreeRoot ..
git config --local --get-all ai4ld.worktreeRoot
```

按 [ADR 0009](../adr/0009-worktree-locations.md)，AI4ld 相对于**主工作树根目录**解析路径。主工作树为 `Probability/main/` 时，`..` 指向 `Probability/`。若原地接入 `Probability/`，可将写入值改为 `../Probability.worktrees`。

在隔离的 Git 2.56.1 仓库中，从 `Probability/proof/sub/` 查询缺失项时无输出，退出码为 1。`--replace-all` 可补写缺失项，也能将重复值合为一个值，主工作树能读到相同结果。普通写入遇到重复值时退出码为 5。

若 Git 报 `bad config line`，实测查询和写入均失败，需先按报错的文件和行号修正语法。[`git worktree repair`](https://git-scm.com/docs/git-worktree#_commands) 用于修复工作树管理文件，实测执行成功后仍未补写缺失的配置项。

## 笔记初始化与删除状态

在 Git 2.56.1 的隔离仓库中，从不包含笔记的提交创建 detached HEAD 工作树，新增空的 `WORKSPACE.md` 并暂存。使用 [`git commit --only -m note -- WORKSPACE.md`](https://git-scm.com/docs/git-commit) 后，新提交仅包含笔记变更，父提交为指定起点，HEAD 仍为 detached。源分支没有移动，其他已暂存的修改保持原状。

| 已跟踪笔记的状态 | `git status --porcelain=v1` 的 XY 列 | 暂存区有该路径 | HEAD 有该路径 |
|---|---|---|---|
| 未暂存删除 | ` D` | 是 | 是 |
| 已暂存删除 | `D ` | 否 | 是 |
| 删除已提交，之后没有其他修改 | 无记录 | 否 | 否 |

正在删除的笔记不能只依靠磁盘文件是否存在来判断。删除已经提交后，仅看当前工作树、暂存区和 HEAD，表现与从未存在相同。

当 `.gitignore` 忽略新建的空笔记时，普通暂存和直接按路径提交均失败。实验中使用 [`git add -f -- WORKSPACE.md`](https://git-scm.com/docs/git-add) 后可以只提交该文件。[ADR 0011](../adr/0011-workspace-note-lifecycle.md) 已确定 AI4ld 初始化始终遵循 Git 忽略规则，不使用该强制暂存方式。

## 容器目录与命名边界

在本机 Git 2.56.1 隔离临时目录中补充验证了以下行为。

- 已有主工作树 `P/main` 和关联工作树 `P/proof` 时，在容器 `P` 运行 `git rev-parse --show-toplevel` 返回 128。接着在 `P` 执行 `git init` 成功建立外层 `P/.git`。原先两棵工作树仍共享 `P/main/.git`。因此仅凭向上发现失败，无法区分普通目录和已有项目容器。
- `git -c init.defaultBranch=trunk init other/main` 创建名为 `main` 的工作树目录，初始分支为 `trunk`。目录名称不会决定初始分支名。
- `git check-ref-format --branch route/one` 返回 0，`git check-ref-format --branch 'proof 1'` 返回 128。Git 分支名和单个文件系统目录名的有效范围不同。

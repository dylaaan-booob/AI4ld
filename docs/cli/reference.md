# AI4ld CLI 0.1.0

由 clap 原生帮助生成。在仓库根目录运行 `AI4LD_UPDATE_REFERENCE=1 cargo test --locked -p ai4ld-cli cli_reference_is_current` 以更新。

## `ai4ld`

```text
定位科研工作空间

Usage: ai4ld [OPTIONS] <COMMAND>

Commands:
  context   返回当前目录、科研项目、工作树和工作区笔记位置
  project   管理科研项目
  worktree  管理当前科研项目的工作树
  config    管理用户全局配置
  help      Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help

  -V, --version
          Print version
```

## `ai4ld context`

```text
返回当前目录、科研项目、工作树和工作区笔记位置

Usage: ai4ld context [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld project`

```text
管理科研项目

Usage: ai4ld project [OPTIONS] <COMMAND>

Commands:
  create      在默认科研目录中新建项目，提交空工作区笔记并返回主工作树上下文
  register    原地注册已有目录或工作树，返回目标目录的上下文
  list        列出索引中可核实的科研项目
  unregister  从当前工作树解除整个项目的注册，保留仓库和文件
  help        Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld project create`

```text
在默认科研目录中新建项目，提交空工作区笔记并返回主工作树上下文

Usage: ai4ld project create [OPTIONS] <NAME>

Arguments:
  <NAME>
          单个目录名，允许中文和空格

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld project register`

```text
原地注册已有目录或工作树，返回目标目录的上下文

Usage: ai4ld project register [OPTIONS] <DIR>

Arguments:
  <DIR>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --name <NAME>
          首次注册时使用的项目名称，默认为主工作树目录名

      --worktree-root <DIR>
          新增工作树的默认存放目录，相对路径以本次调用的工作目录为基准

  -h, --help
          Print help
```

## `ai4ld project list`

```text
列出索引中可核实的科研项目

Usage: ai4ld project list [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld project unregister`

```text
从当前工作树解除整个项目的注册，保留仓库和文件

Usage: ai4ld project unregister [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld worktree`

```text
管理当前科研项目的工作树

Usage: ai4ld worktree [OPTIONS] <COMMAND>

Commands:
  create  创建关联工作树并返回初始化后的上下文
  list    列出可用工作树并标记当前工作树
  help    Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld worktree create`

```text
创建关联工作树并返回初始化后的上下文

Usage: ai4ld worktree create [OPTIONS] <NAME>

Arguments:
  <NAME>
          单个目录名，允许中文和空格

Options:
      --branch <BRANCH>
          新分支名，默认使用目录名

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --detach
          直接检出起始提交，不建分支

      --from <START_POINT>
          起始分支或提交，默认使用当前工作树的 HEAD

  -h, --help
          Print help
```

## `ai4ld worktree list`

```text
列出可用工作树并标记当前工作树

Usage: ai4ld worktree list [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config`

```text
管理用户全局配置

Usage: ai4ld config [OPTIONS] <COMMAND>

Commands:
  get   读取当前生效的配置
  set   设置默认科研目录，按需创建目录并返回实际路径
  help  Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config get`

```text
读取当前生效的配置

Usage: ai4ld config get [OPTIONS] <KEY>

Arguments:
  <KEY>
          Possible values:
          - research-dir: 新建项目的默认科研目录

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help (see a summary with '-h')
```

## `ai4ld config set`

```text
设置默认科研目录，按需创建目录并返回实际路径

Usage: ai4ld config set [OPTIONS] <KEY> <DIR>

Arguments:
  <KEY>
          Possible values:
          - research-dir: 新建项目的默认科研目录

  <DIR>
          相对路径以本次调用的工作目录为基准

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help (see a summary with '-h')
```

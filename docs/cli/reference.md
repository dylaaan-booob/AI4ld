# AI4ld CLI 0.1.0

由 clap 原生帮助生成。在仓库根目录运行 `AI4LD_UPDATE_REFERENCE=1 cargo test --locked -p ai4ld-cli --bin ai4ld cli_reference_is_current` 以更新。

## `ai4ld`

```text
管理科研工作空间、共享文献和本地程序

Usage: ai4ld [OPTIONS] <COMMAND>

Commands:
  access      查找机构和 CARSI 产品，管理跨项目共享的访问服务
  context     返回当前目录、科研项目、工作树和工作区笔记位置
  project     管理科研项目
  worktree    管理当前科研项目的工作树
  library     访问本机跨项目共享的文献库
  material    管理正文、补充材料和后台获取任务
  source      查找出版来源与核实原生标识
  search      检索文献与管理调查
  completion  查询和控制独立执行的文献补全
  run         独立托管本地程序并查询结果
  config      管理用户全局配置
  help        Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help

  -V, --version
          Print version
```

## `ai4ld access`

```text
查找机构和 CARSI 产品，管理跨项目共享的访问服务

Usage: ai4ld access [OPTIONS] <COMMAND>

Commands:
  show               查看本机共享的机构和访问服务配置及其版本
  credential-status  向桌面宿主查询厦门大学凭据状态。仅研究者可在桌面设置中管理凭据
  prepare            按顺序重新准备一个或多个服务，可混选 CARSI 和 Direct，保留成功页
  retry              释放页面后按原顺序重试已结算批次中未打开的服务
  progress           按准备标识或批次标识读取进度或结局，不会启动新宿主
  wait               等待指定准备或批次结算，Ctrl-C 只停止本次等待
  cancel             请求取消指定准备或整批未完成需求，仍需用 wait 确认实际结束
  open               呈现现有服务页，无保留页时先准备。任务占用期间仅可查看
  status             查看最近尝试、本次会话成功记录和当前服务页。已准备不表示论文访问权限
  present            按研究者的选择呈现待介入的原页或弹窗
  review             请求复核当前介入页面，结果见同步进度或 status
  institution        选择机构或清除选择，换校时清除原校专用参数并保留服务
  add                添加独立访问服务，返回最新配置
  update             替换指定服务的完整入口，保留服务 UUID
  discover           按期刊已知 ISSN 和 eISSN 查询公开 GOKB，比较 CARSI 候选。不会保存或验证订阅
  map                为来源指定默认服务，无需先关注或选择机构
  resolve            按文献各条出版记录查适用服务。多个服务时请研究者选择，公开访问无需配置
  unmap              解除某一来源的服务映射，保留服务
  remove             移除指定访问服务，同时解除确认过的来源映射
  products           按正式产品名或 production 查找本机 CARSI 产品。url 仅作目录证据
  institutions       按中英文名称或 IdP Entity ID 查找机构，省略条件列出整个本机目录
  help               Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access show`

```text
查看本机共享的机构和访问服务配置及其版本

Usage: ai4ld access show [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access credential-status`

```text
向桌面宿主查询厦门大学凭据状态。仅研究者可在桌面设置中管理凭据

Usage: ai4ld access credential-status [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access prepare`

```text
按顺序重新准备一个或多个服务，可混选 CARSI 和 Direct，保留成功页

Usage: ai4ld access prepare [OPTIONS] <ID>...

Arguments:
  <ID>...


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --portal
          仅本次通过 Portal 准备单个 CARSI 服务，跳过 WAYFless

      --background
          提交后立即返回，用 latest.id 或 batch_id 查询、等待或取消

      --timeout <TIMEOUT>
          缩短本次调用期限，单位秒。单服务执行最长 600 秒，含人工等待

  -h, --help
          Print help
```

## `ai4ld access retry`

```text
释放页面后按原顺序重试已结算批次中未打开的服务

Usage: ai4ld access retry [OPTIONS] <BATCH>

Arguments:
  <BATCH>


Options:
      --background
          提交新批次后立即返回

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --timeout <TIMEOUT>
          缩短此次调用期限，单位秒，包含排队时间

  -h, --help
          Print help
```

## `ai4ld access progress`

```text
按准备标识或批次标识读取进度或结局，不会启动新宿主

Usage: ai4ld access progress [OPTIONS] <ATTEMPT>

Arguments:
  <ATTEMPT>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access wait`

```text
等待指定准备或批次结算，Ctrl-C 只停止本次等待

Usage: ai4ld access wait [OPTIONS] <ATTEMPT>

Arguments:
  <ATTEMPT>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access cancel`

```text
请求取消指定准备或整批未完成需求，仍需用 wait 确认实际结束

Usage: ai4ld access cancel [OPTIONS] <ATTEMPT>

Arguments:
  <ATTEMPT>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access open`

```text
呈现现有服务页，无保留页时先准备。任务占用期间仅可查看

Usage: ai4ld access open [OPTIONS] <ID>

Arguments:
  <ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access status`

```text
查看最近尝试、本次会话成功记录和当前服务页。已准备不表示论文访问权限

Usage: ai4ld access status [OPTIONS] <ID>

Arguments:
  <ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access present`

```text
按研究者的选择呈现待介入的原页或弹窗

Usage: ai4ld access present [OPTIONS] <ID> <REQUEST> <REVISION>

Arguments:
  <ID>
          访问服务 UUID

  <REQUEST>
          同步诊断的 request_id 或 status 中待介入请求的 id

  <REVISION>
          同一请求的最新 revision

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access review`

```text
请求复核当前介入页面，结果见同步进度或 status

Usage: ai4ld access review [OPTIONS] <ID> <REQUEST> <REVISION>

Arguments:
  <ID>
          访问服务 UUID

  <REQUEST>
          同步诊断的 request_id 或 status 中待介入请求的 id

  <REVISION>
          同一请求的最新 revision

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access institution`

```text
选择机构或清除选择，换校时清除原校专用参数并保留服务

Usage: ai4ld access institution [OPTIONS] [IDP_ENTITY_ID]

Arguments:
  [IDP_ENTITY_ID]
          来自 institutions 的完整 IdP Entity ID

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --clear
          取消选择机构

      --revision <REVISION>
          show 中的 institution_revision，首次选择可以省略

  -h, --help
          Print help
```

## `ai4ld access add`

```text
添加独立访问服务，返回最新配置

Usage: ai4ld access add [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --direct <URL>
          公开 HTTP(S) 入口，不得含账号、密钥或一次性信息

      --carsi <PRODUCTION>
          目录中的完整 production，每个产品限一个服务。模板缺参时使用 Portal

      --product-tenant-id <PRODUCT_TENANT_ID>
          智通达纸电全链一体化平台的公开 tenant ID

      --institution-resource-url <INSTITUTION_RESOURCE_URL>
          龙源电子阅览室的公开 HTTP(S) 机构资源地址

      --gale-location-id <GALE_LOCATION_ID>
          GALE数据库的公开 location ID

      --institution-revision <INSTITUTION_REVISION>
          保存机构专用参数时提供 show 中的 institution_revision

  -h, --help
          Print help
```

## `ai4ld access update`

```text
替换指定服务的完整入口，保留服务 UUID

Usage: ai4ld access update [OPTIONS] --revision <REVISION> <ID>

Arguments:
  <ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --revision <REVISION>
          show 中该服务的 revision

      --direct <URL>
          公开 HTTP(S) 入口，不得含账号、密钥或一次性信息

      --carsi <PRODUCTION>
          目录中的完整 production，每个产品限一个服务。模板缺参时使用 Portal

      --product-tenant-id <PRODUCT_TENANT_ID>
          智通达纸电全链一体化平台的公开 tenant ID

      --institution-resource-url <INSTITUTION_RESOURCE_URL>
          龙源电子阅览室的公开 HTTP(S) 机构资源地址

      --gale-location-id <GALE_LOCATION_ID>
          GALE数据库的公开 location ID

      --institution-revision <INSTITUTION_REVISION>
          保存机构专用参数时提供 show 中的 institution_revision

  -h, --help
          Print help
```

## `ai4ld access discover`

```text
按期刊已知 ISSN 和 eISSN 查询公开 GOKB，比较 CARSI 候选。不会保存或验证订阅

Usage: ai4ld access discover [OPTIONS] --issn <ISSN>

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --issn <ISSN>
          期刊 ISSN 或 eISSN，无需关注或选择机构

      --source-id <SOURCE_ID>
          可用已核实的 OpenAlex Source ID 指定同号期刊

  -h, --help
          Print help
```

## `ai4ld access map`

```text
为来源指定默认服务，无需先关注或选择机构

Usage: ai4ld access map [OPTIONS] [SERVICE_ID]

Arguments:
  [SERVICE_ID]
          已有服务的 UUID

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --carsi <PRODUCTION>
          按完整 production 复用 CARSI 服务并保存期刊映射，尚未配置时新建服务

      --issn <ISSN>
          期刊 ISSN 或 eISSN

      --source-id <SOURCE_ID>
          可用已核实的 OpenAlex Source ID 指定同号期刊

      --conference <CONFERENCE>
          手动指定会议 OpenAlex Source ID

      --revision <REVISION>
          修改已有映射时提供 show 中该映射的 revision

  -h, --help
          Print help
```

## `ai4ld access resolve`

```text
按文献各条出版记录查适用服务。多个服务时请研究者选择，公开访问无需配置

Usage: ai4ld access resolve [OPTIONS] <PAPER>

Arguments:
  <PAPER>
          文献 UUID 或直接标识

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access unmap`

```text
解除某一来源的服务映射，保留服务

Usage: ai4ld access unmap [OPTIONS] <REVISION>

Arguments:
  <REVISION>
          show 中该映射的 revision

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access remove`

```text
移除指定访问服务，同时解除确认过的来源映射

Usage: ai4ld access remove [OPTIONS] --revision <REVISION> <ID>

Arguments:
  <ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --unlink <MAPPING_REVISION>
          确认一并解除的映射版本，对该服务的每个 mapping 重复指定

      --revision <REVISION>
          show 中该服务的 revision

  -h, --help
          Print help
```

## `ai4ld access products`

```text
按正式产品名或 production 查找本机 CARSI 产品。url 仅作目录证据

Usage: ai4ld access products [OPTIONS] [QUERY]

Arguments:
  [QUERY]


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld access institutions`

```text
按中英文名称或 IdP Entity ID 查找机构，省略条件列出整个本机目录

Usage: ai4ld access institutions [OPTIONS] [QUERY]

Arguments:
  [QUERY]


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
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

## `ai4ld library`

```text
访问本机跨项目共享的文献库

Usage: ai4ld library [OPTIONS] <COMMAND>

Commands:
  web-complete    访问当前出版记录的文章页查证摘要、出版时间线和 PDF 线索，已有摘要也可执行。默认接管后返回
  complete        仅用 API 查证缺少可靠覆盖的目标，含仅凭 ISSN 待核实的出版来源。默认在接管后返回
  refresh         仅用 API 强制刷新全部或指定目标，包括已有可靠覆盖的目标
  sources         按当前书目的出版来源统计文献，未决文献单列为 unresolved。将 source 值传给 library list --source 可列出对应文献
  list            列出文献 UUID、题名和主要身份
  show            按 UUID、正式版或预印本的直接标识查看当前书目、各出版记录的来源、关注与默认号码、版本证据及出版时间线
  note            读取或保存全局共享的文献笔记
  delete-preview  预览永久删除的目标、材料原件、在途任务、影响和当前版本，供研究者核对
  delete          仅在宿主取得研究者明确授权后，从全局文献库永久删除文献、身份、证据、共享笔记和可核实的材料原件
  help            Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld library web-complete`

```text
访问当前出版记录的文章页查证摘要、出版时间线和 PDF 线索，已有摘要也可执行。默认接管后返回

Usage: ai4ld library web-complete [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --wait
          等到临时页关闭与补全结算，中断等待不取消任务

  -h, --help
          Print help
```

## `ai4ld library complete`

```text
仅用 API 查证缺少可靠覆盖的目标，含仅凭 ISSN 待核实的出版来源。默认在接管后返回

Usage: ai4ld library complete [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --wait
          同次等待补全结局

  -h, --help
          Print help
```

## `ai4ld library refresh`

```text
仅用 API 强制刷新全部或指定目标，包括已有可靠覆盖的目标

Usage: ai4ld library refresh [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --doi <DOI>...
          用 Crossref 精查指定 DOI

      --reverse <DOI>...
          用 Crossref 反查指定正式 DOI 的预印本

      --openalex-doi <DOI>...
          用 OpenAlex 按 DOI 查 Work

      --source-issn <ISSN>...
          按出版记录的 ISSN 或 eISSN 重新查证 OpenAlex 来源，优先查本机名录

      --pubmed-doi <DOI>...
          用 PubMed 核实正式出版记录自身的 DOI

      --pubmed-pmid <PMID>...
          用 PubMed EFetch 按 PMID 刷新完整书目，包括版本声明所指的正式版或预印本

      --pubmed-summary <PMID>...
          仅用 PubMed ESummary 更新指定 PMID 的概要

      --europe-pmc <KEY>...
          用 Europe PMC 来源键刷新 core，含版本声明所指的正式 PMCID（如 PMC:PMC456）

      --europe-pmc-reverse <PMID>...
          用 Europe PMC 按已确认的正式 PMID 反查预印本

      --pmlr <ARTICLE>...
          用 PMLR 文章键或规范文章 URL 刷新已确认的正式出版记录

      --arxiv <ID>...
          用 arXiv 裸号刷新最新版，或附 vN 重查已精查的修订

      --biorxiv <DOI>...
          按已核实的 bioRxiv 平台线索和自身 DOI 刷新全部修订

      --medrxiv <DOI>...
          按已核实的 medRxiv 平台线索和自身 DOI 刷新全部修订

      --work-id <WORK_ID>...
          精查已关联的 OpenAlex Work

      --wait
          同次等待补全结局

  -h, --help
          Print help
```

## `ai4ld library sources`

```text
按当前书目的出版来源统计文献，未决文献单列为 unresolved。将 source 值传给 library list --source 可列出对应文献

Usage: ai4ld library sources [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld library list`

```text
列出文献 UUID、题名和主要身份

Usage: ai4ld library list [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --source <SOURCE>
          按 library sources 的 source 值筛选当前书目。可用 OpenAlex Source ID、arxiv、biorxiv、medrxiv 或 unresolved

  -h, --help
          Print help
```

## `ai4ld library show`

```text
按 UUID、正式版或预印本的直接标识查看当前书目、各出版记录的来源、关注与默认号码、版本证据及出版时间线

Usage: ai4ld library show [OPTIONS] <KEY>

Arguments:
  <KEY>
          文献 UUID 或直接标识，PMLR 可用完整文章键或出版方文章链接

Options:
      --abstract
          包含当前书目与各条预印本记录的摘要及其来源

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld library note`

```text
读取或保存全局共享的文献笔记

Usage: ai4ld library note [OPTIONS] <COMMAND>

Commands:
  read  输出文献笔记的 Markdown 原文
  save  按编辑基准保存文献笔记，正文已变化时返回待复核的合并候选
  help  Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld library note read`

```text
输出文献笔记的 Markdown 原文

Usage: ai4ld library note read [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
      --base
          改为输出包含文献 UUID 和准确原文的 JSON 编辑基准

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld library note save`

```text
按编辑基准保存文献笔记，正文已变化时返回待复核的合并候选

Usage: ai4ld library note save [OPTIONS] --base <FILE> --proposed <FILE> <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
      --base <FILE>
          read --base 返回的 JSON 对象，或上次待复核结果中的 current 对象

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --proposed <FILE>
          编辑后的完整 UTF-8 Markdown 文件

  -h, --help
          Print help
```

## `ai4ld library delete-preview`

```text
预览永久删除的目标、材料原件、在途任务、影响和当前版本，供研究者核对

Usage: ai4ld library delete-preview [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld library delete`

```text
仅在宿主取得研究者明确授权后，从全局文献库永久删除文献、身份、证据、共享笔记和可核实的材料原件

Usage: ai4ld library delete [OPTIONS] --authorized-revision <REVISION> <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
      --authorized-revision <REVISION>
          研究者授权所依据的 delete-preview 结果中的 revision

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material`

```text
管理正文、补充材料和后台获取任务

Usage: ai4ld material [OPTIONS] <COMMAND>

Commands:
  import    复制本地普通文件，保留源文件，默认等待执行服务关联原件。无需摘要或浏览器
  body      按当前出版记录获取正文，已有可用原件时直接复用。默认返回 acquisition_id，无需摘要
  download  匿名下载公网 HTTP(S) 附件，默认返回 acquisition_id。需要登录时在普通用户页下载后显式导入
  repair    用本地文件修复已确认缺失的原件，保留材料标识，默认等待关联
  replace   用本地文件明确替换当前原件，默认等待关联，关联成功后才退役旧件
  present   研究者选择处理后，呈现这次正文获取等待验证的原页或弹窗
  review    请求复核当前页面，验证未通过时继续等待
  status    查看材料获取进度、正文访问障碍与恢复、待介入请求、传输终态、原件关联及清理结果
  wait      等待材料获取结算，待介入时在 stderr 提示，中断等待不取消任务
  cancel    请求停止尚未完成的传输。受理后请用 wait 核对实际结果
  list      查看笔记是否有内容、各份材料与原件身份、版本、可用性和可读路径
  open      重新核实原件后，请求 macOS 用默认应用打开
  locate    重新核实原件后，请求 Finder 在文件夹中选中它
  remove    移除指定材料，保留 Paper、笔记和其他材料。写入期间须等待或取消并等待结算
  help      Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material import`

```text
复制本地普通文件，保留源文件，默认等待执行服务关联原件。无需摘要或浏览器

Usage: ai4ld material import [OPTIONS] <PAPER_ID> <KIND> <FILE>

Arguments:
  <PAPER_ID>
          选入后取得的 Paper UUID

  <KIND>
          body 仅接受以 %PDF- 开头的正文，已有正文时拒绝覆盖。每次 supplement 新增独立附件

          [possible values: body, supplement]

  <FILE>
          导入源，相对路径以本次工作目录为准

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --version <VERSION>
          原件的版本说明，省略表示未知

      --background
          执行服务接管后即返回 acquisition_id

  -h, --help
          Print help
```

## `ai4ld material body`

```text
按当前出版记录获取正文，已有可用原件时直接复用。默认返回 acquisition_id，无需摘要

Usage: ai4ld material body [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>
          选入后取得的 Paper UUID

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --repair <MATERIAL_ID> <ORIGINAL_ID>
          修复已确认缺失的正文

      --replace <MATERIAL_ID> <ORIGINAL_ID>
          明确替换当前正文，可能改变版本。关联成功后才退役旧件

      --wait
          等到任务完成并返回材料详情

  -h, --help
          Print help
```

## `ai4ld material download`

```text
匿名下载公网 HTTP(S) 附件，默认返回 acquisition_id。需要登录时在普通用户页下载后显式导入

Usage: ai4ld material download [OPTIONS] <PAPER_ID> <URL>

Arguments:
  <PAPER_ID>
          选入后取得的 Paper UUID

  <URL>
          明确指定的公开附件网址。禁止登录信息、非公网目标和 HTTPS 降级

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --repair <MATERIAL_ID> <ORIGINAL_ID>
          修复已确认缺失的附件

      --replace <MATERIAL_ID> <ORIGINAL_ID>
          明确替换当前附件，关联成功后才退役旧件

      --wait
          等到原件关联完成并返回材料详情

  -h, --help
          Print help
```

## `ai4ld material repair`

```text
用本地文件修复已确认缺失的原件，保留材料标识，默认等待关联

Usage: ai4ld material repair [OPTIONS] <PAPER_ID> <MATERIAL_ID> <ORIGINAL_ID> <FILE>

Arguments:
  <PAPER_ID>
          材料所属的 Paper UUID

  <MATERIAL_ID>
          material list 中的材料标识

  <ORIGINAL_ID>
          同一项的当前原件标识。原件已变化时须重新核对

  <FILE>
          本地普通文件，正文须以 %PDF- 开头，保留导入源

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --version <VERSION>
          新原件的版本说明，省略表示未知

      --background
          执行服务接管后即返回 acquisition_id

  -h, --help
          Print help
```

## `ai4ld material replace`

```text
用本地文件明确替换当前原件，默认等待关联，关联成功后才退役旧件

Usage: ai4ld material replace [OPTIONS] <PAPER_ID> <MATERIAL_ID> <ORIGINAL_ID> <FILE>

Arguments:
  <PAPER_ID>
          材料所属的 Paper UUID

  <MATERIAL_ID>
          material list 中的材料标识

  <ORIGINAL_ID>
          同一项的当前原件标识。原件已变化时须重新核对

  <FILE>
          本地普通文件，正文须以 %PDF- 开头，保留导入源

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --version <VERSION>
          新原件的版本说明，省略表示未知

      --background
          执行服务接管后即返回 acquisition_id

  -h, --help
          Print help
```

## `ai4ld material present`

```text
研究者选择处理后，呈现这次正文获取等待验证的原页或弹窗

Usage: ai4ld material present [OPTIONS] <ACQUISITION_ID> <REQUEST_ID> <REVISION>

Arguments:
  <ACQUISITION_ID>


  <REQUEST_ID>
          status 的 intervention.id

  <REVISION>
          status 的 intervention.revision

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material review`

```text
请求复核当前页面，验证未通过时继续等待

Usage: ai4ld material review [OPTIONS] <ACQUISITION_ID> <REQUEST_ID> <REVISION>

Arguments:
  <ACQUISITION_ID>


  <REQUEST_ID>
          status 的 intervention.id

  <REVISION>
          status 的 intervention.revision

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material status`

```text
查看材料获取进度、正文访问障碍与恢复、待介入请求、传输终态、原件关联及清理结果

Usage: ai4ld material status [OPTIONS] <ACQUISITION_ID>

Arguments:
  <ACQUISITION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material wait`

```text
等待材料获取结算，待介入时在 stderr 提示，中断等待不取消任务

Usage: ai4ld material wait [OPTIONS] <ACQUISITION_ID>

Arguments:
  <ACQUISITION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --progress
          在 stderr 逐行报告任务 ID、已收字节和已知总量

  -h, --help
          Print help
```

## `ai4ld material cancel`

```text
请求停止尚未完成的传输。受理后请用 wait 核对实际结果

Usage: ai4ld material cancel [OPTIONS] <ACQUISITION_ID>

Arguments:
  <ACQUISITION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material list`

```text
查看笔记是否有内容、各份材料与原件身份、版本、可用性和可读路径

Usage: ai4ld material list [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material open`

```text
重新核实原件后，请求 macOS 用默认应用打开

Usage: ai4ld material open [OPTIONS] <PAPER_ID> <MATERIAL_ID> <ORIGINAL_ID>

Arguments:
  <PAPER_ID>
          材料所属的 Paper UUID

  <MATERIAL_ID>
          material list 中的材料标识

  <ORIGINAL_ID>
          同一项的当前原件标识。原件已变化时须重新核对

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material locate`

```text
重新核实原件后，请求 Finder 在文件夹中选中它

Usage: ai4ld material locate [OPTIONS] <PAPER_ID> <MATERIAL_ID> <ORIGINAL_ID>

Arguments:
  <PAPER_ID>
          材料所属的 Paper UUID

  <MATERIAL_ID>
          material list 中的材料标识

  <ORIGINAL_ID>
          同一项的当前原件标识。原件已变化时须重新核对

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld material remove`

```text
移除指定材料，保留 Paper、笔记和其他材料。写入期间须等待或取消并等待结算

Usage: ai4ld material remove [OPTIONS] <PAPER_ID> <MATERIAL_ID> <ORIGINAL_ID>

Arguments:
  <PAPER_ID>
          材料所属的 Paper UUID

  <MATERIAL_ID>
          material list 中的材料标识

  <ORIGINAL_ID>
          同一项的当前原件标识。原件已变化时须重新核对

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source`

```text
查找出版来源与核实原生标识

Usage: ai4ld source [OPTIONS] <COMMAND>

Commands:
  registry  管理可选的完整 OpenAlex 来源名录
  lookup    按标识查证或按名称发现来源，优先查询本机名录，未安装或未命中时查询 OpenAlex
  known     在本机查找已核实来源，名称与别名按规范化后的完整名称匹配
  help      Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source registry`

```text
管理可选的完整 OpenAlex 来源名录

Usage: ai4ld source registry [OPTIONS] <COMMAND>

Commands:
  status  查看本机来源名录的可用状态和版次
  check   联网核对项目发布的清单，不下载数据库
  update  安装或更新名录，校验完整制品后替换 [alias: install]
  remove  移除来源名录，保留已核实身份和历史
  help    Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source registry status`

```text
查看本机来源名录的可用状态和版次

Usage: ai4ld source registry status [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source registry check`

```text
联网核对项目发布的清单，不下载数据库

Usage: ai4ld source registry check [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source registry update`

```text
安装或更新名录，校验完整制品后替换

Usage: ai4ld source registry update [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source registry remove`

```text
移除来源名录，保留已核实身份和历史

Usage: ai4ld source registry remove [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld source lookup`

```text
按标识查证或按名称发现来源，优先查询本机名录，未安装或未命中时查询 OpenAlex

Usage: ai4ld source lookup [OPTIONS] <--source-id <SOURCE_ID>|--issn <ISSN>|--name <NAME>>

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --source-id <SOURCE_ID>
          OpenAlex Source ID 或其规范 URL

      --issn <ISSN>
          ISSN 或 eISSN，接受带或不带连字符的号码

      --name <NAME>
          名称、历史刊名、别名或缩写

      --session <SESSION>
          将查证存入指定调查，之后用 search sources 读取

      --limit <LIMIT>
          名称取前 N 条，按号查证先检查完整返回再限制显示

          [default: 25]

      --background
          关联调查时可在执行服务接管后直接返回 search_id

  -h, --help
          Print help
```

## `ai4ld source known`

```text
在本机查找已核实来源，名称与别名按规范化后的完整名称匹配

Usage: ai4ld source known [OPTIONS] <--source-id <SOURCE_ID>|--issn <ISSN>|--name <NAME>>

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --source-id <SOURCE_ID>
          OpenAlex Source ID 或其规范 URL

      --issn <ISSN>
          ISSN 或 eISSN，接受带或不带连字符的号码

      --name <NAME>
          名称、历史刊名、别名或缩写

  -h, --help
          Print help
```

## `ai4ld search`

```text
检索文献与管理调查

Usage: ai4ld search [OPTIONS] <COMMAND>

Commands:
  guide        查看各提供方可用的查询条件、范围和限制
  session      管理本机跨项目的文献调查
  concept      在词表中发现词项或核实详情。用 search terms 读取，另发 search keyword 检索文献
  keyword      按原生条件检索 OpenAlex Works、arXiv、PubMed、Europe PMC 或 WoS Core Collection
  count        按 OpenAlex Keyword 的原生条件统计匹配的 Work，不创建文献候选
  group        统计 OpenAlex Work 的原生分布，默认各层取计数最高的 25 组
  groups       分页查看 Group 的顶层分组及其下级组。拆分后若无可靠全局结果，用 --part 查看分项
  group-pages  分页回读 Group 逐页的原生参数、Work 总量、当页组数及未完成原因
  counts       分页查看 Count 的实际请求参数、分项计数和未完成原因
  interval     按发布区间检索 bioRxiv 或 medRxiv 的首发与后续修订，含首尾两天
  exact        精查一个或多个 DOI、OpenAlex Work ID、PubMed PMID、arXiv 预印本、PMLR 文章或 Europe PMC 来源键，不应用关注来源范围
  citation     查询 OpenAlex、OpenCitations、PubMed 或 Europe PMC 引用关系。OpenCitations 仅记录关系，端点可另行精查
  related      查询 OpenAlex 相关 Works 或 PubMed 相似文献。仅表示相似性
  relations    按原始顺序读取关系、原始参考条目和未解析端点
  status       查看本次检索进度或最终结局
  present      按研究者选择呈现本次 WoS 检索待介入的原页或弹窗
  review       请 WoS 检索任务复核当前介入页
  wait         等待检索结束，中断等待不取消执行
  cancel       请求执行器取消剩余检索，最终结局通过 wait 或 status 查询
  history      按发起顺序读取调查中的检索概要
  show         读取检索条件、分组、原生总数和实际限制
  sources      读取来源查找保存的出版来源及依据，包含已知竞争身份
  terms        按原生顺序读取一次词汇检索的词项和可用详情
  results      按原生顺序读取检索结果
  result       读取一次出现的书目证据
  select       按顺序逐项选入共享文献库，成功后返回 UUID，自动补全另行执行
  exclude      排除候选，保留共享文献和补全
  pending      将候选恢复为待定，保留共享文献和补全
  candidate    查看当前候选、原结果 ID、筛选历史及当前证据
  candidates   按首次发现顺序读取当前候选
  help         Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search guide`

```text
查看各提供方可用的查询条件、范围和限制

Usage: ai4ld search guide [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search session`

```text
管理本机跨项目的文献调查

Usage: ai4ld search session [OPTIONS] <COMMAND>

Commands:
  create  创建文献调查并返回调查 UUID
  list    按创建时间从新到旧列出文献调查
  show    按 UUID 读取文献调查
  delete  整体删除调查，保留共享文献和笔记
  help    Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search session create`

```text
创建文献调查并返回调查 UUID

Usage: ai4ld search session create [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --context <TEXT>
          简短的研究背景

  -h, --help
          Print help
```

## `ai4ld search session list`

```text
按创建时间从新到旧列出文献调查

Usage: ai4ld search session list [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search session show`

```text
按 UUID 读取文献调查

Usage: ai4ld search session show [OPTIONS] <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search session delete`

```text
整体删除调查，保留共享文献和笔记

Usage: ai4ld search session delete [OPTIONS] <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search concept`

```text
在词表中发现词项或核实详情。用 search terms 读取，另发 search keyword 检索文献

Usage: ai4ld search concept [OPTIONS] --provider <PROVIDER> --vocabulary <VOCABULARY> <--prefix <PREFIX>|--id <ID>> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          OpenAlex 支持 keyword 和 topic。MeSH 支持 descriptor，查词后自行编写 PubMed 原生表达式。LCSH 支持 subject，查规范主题词

          [possible values: openalex, mesh, lcsh]

      --vocabulary <VOCABULARY>
          [possible values: keyword, topic, descriptor, subject]

      --prefix <PREFIX>
          查询自动补全建议

      --id <ID>
          词项原生标识或 URI，例如 machine-learning、keywords/machine-learning、T10181、MeSH D001249 或 LCSH sh85008180

      --limit <LIMIT>
          仅限前缀查询，按原生顺序取前 N 项。OpenAlex 默认保留全部建议，MeSH 和 LCSH 默认 10，最多分别为 50 和 250

      --background
          执行服务接管后返回 search_id，默认同步等待

  -h, --help
          Print help
```

## `ai4ld search keyword`

```text
按原生条件检索 OpenAlex Works、arXiv、PubMed、Europe PMC 或 WoS Core Collection

Usage: ai4ld search keyword [OPTIONS] --provider <PROVIDER> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: openalex, arxiv, pubmed, europe-pmc, wos]

      --scope <SCOPE>
          OpenAlex 和 Europe PMC 必填。Europe PMC 可选 journal 或 preprint（SRC:PPR）。arXiv 固定 preprint，PubMed 和 WoS 固定 journal

          [possible values: journal, conference, preprint]

      --category <CATEGORY>
          arXiv 类别，例如 cs.LG。可单独查询，不自动套用关注来源

      --sort-by <SORT_BY>
          arXiv 原生排序字段

          [possible values: relevance, lastUpdatedDate, submittedDate]

      --sort-order <SORT_ORDER>
          arXiv 原生排序方向

          [possible values: ascending, descending]

      --issn [<ISSN>...]
          临时替换期刊 ISSN 或 eISSN，显式空列表不发请求。未指定范围列表时用默认号码

      --source-id <SOURCE_ID>...
          仅 OpenAlex。期刊可按 ID 只查指定的已关注期刊，与 --issn 互斥。会议须指定已配置的 ID

      --search <SEARCH>
          WoS 高级检索式（必填，整体分组后与 IS 相交，需 Web of Science CARSI 服务）、Europe PMC 原生表达式（整体加括号）、OpenAlex 文本、arXiv 原生表达式（ti:、au:、ANDNOT）或 PubMed 原生表达式（必填，支持词组、布尔、字段和 MeSH）

      --search-exact <SEARCH_EXACT>
          仅 OpenAlex，保留词形，支持布尔式和通配符

      --from <YYYY-MM-DD>
          WoS 的 DOP 须同时提供起止日，含首尾，精度取决于原生记录。出版日期下界（Europe PMC 用 FIRST_PDATE，PubMed 用 [dp]），arXiv 按 GMT 提交日期，含当日

      --to <YYYY-MM-DD>
          出版日期上界，arXiv 按 GMT 提交日期，含当日

      --keyword-id <KEYWORD_ID>...


      --topic-id <TOPIC_ID>...


      --primary-topic-id <PRIMARY_TOPIC_ID>...


      --sort <SORT>
          OpenAlex 原生排序，多键以逗号分隔

      --limit <LIMIT>
          跨页、跨组原始行数上限，省略则持续翻页。WoS 默认分批导出全部命中，重复、无效及范围不符的记录均占用限量。arXiv 窗口为 30000 条，PubMed 需超过 9999 个 PMID 时按出版日期分段

      --background
          执行服务接管后返回检索身份，默认同步等待

  -h, --help
          Print help
```

## `ai4ld search count`

```text
按 OpenAlex Keyword 的原生条件统计匹配的 Work，不创建文献候选

Usage: ai4ld search count [OPTIONS] --provider <PROVIDER> --scope <SCOPE> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: openalex]

      --scope <SCOPE>
          与 Keyword 共用 core 语料和范围。可省略文本只用过滤条件

          [possible values: journal, conference, preprint]

      --issn [<ISSN>...]
          临时替换期刊 ISSN 或 eISSN，显式空列表不发请求。未指定范围列表时用默认号码

      --source-id <SOURCE_ID>...
          仅 OpenAlex。期刊可按 ID 只查指定的已关注期刊，与 --issn 互斥。会议须指定已配置的 ID

      --search <SEARCH>
          OpenAlex 原生文本表达式

      --search-exact <SEARCH_EXACT>
          保留词形，支持布尔式和通配符

      --from <YYYY-MM-DD>
          出版日期下界，含当日

      --to <YYYY-MM-DD>
          出版日期上界，含当日

      --keyword-id <KEYWORD_ID>...


      --topic-id <TOPIC_ID>...


      --primary-topic-id <PRIMARY_TOPIC_ID>...


      --background
          执行服务接管后返回检索身份，默认同步等待

  -h, --help
          Print help
```

## `ai4ld search group`

```text
统计 OpenAlex Work 的原生分布，默认各层取计数最高的 25 组

Usage: ai4ld search group [OPTIONS] --provider <PROVIDER> --scope <SCOPE> --group-by <GROUP_BY> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: openalex]

      --scope <SCOPE>
          与 Keyword 共用 core 语料和范围。可省略文本只用过滤条件

          [possible values: journal, conference, preprint]

      --issn [<ISSN>...]
          临时替换期刊 ISSN 或 eISSN，显式空列表不发请求。未指定范围列表时用默认号码

      --source-id <SOURCE_ID>...
          仅 OpenAlex。期刊可按 ID 只查指定的已关注期刊，与 --issn 互斥。会议须指定已配置的 ID

      --search <SEARCH>
          OpenAlex 原生文本表达式

      --search-exact <SEARCH_EXACT>
          保留词形，支持布尔式和通配符

      --from <YYYY-MM-DD>
          出版日期下界，含当日

      --to <YYYY-MM-DD>
          出版日期上界，含当日

      --keyword-id <KEYWORD_ID>...


      --topic-id <TOPIC_ID>...


      --primary-topic-id <PRIMARY_TOPIC_ID>...


      --background
          执行服务接管后返回检索身份，默认同步等待

      --group-by <GROUP_BY>
          一至三个原生字段，逗号分隔，例如 publication_year,type。布尔与主题层级字段只能单独使用

      --group-limit <GROUP_LIMIT>
          每层每个父组最多返回的组数，1 至 100

      --all-groups
          按键序遍历可分页的单字段分组，续页需 Key

      --sort <SORT>
          分组排序，如 count:desc、key:asc 或 cited_by_count.mean:desc

      --include-unknown
          每一层均请求包含未知值

  -h, --help
          Print help
```

## `ai4ld search groups`

```text
分页查看 Group 的顶层分组及其下级组。拆分后若无可靠全局结果，用 --part 查看分项

Usage: ai4ld search groups [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --part <PART>
          指定原生范围的序号，从 1 起，见 search group-pages

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search group-pages`

```text
分页回读 Group 逐页的原生参数、Work 总量、当页组数及未完成原因

Usage: ai4ld search group-pages [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search counts`

```text
分页查看 Count 的实际请求参数、分项计数和未完成原因

Usage: ai4ld search counts [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search interval`

```text
按发布区间检索 bioRxiv 或 medRxiv 的首发与后续修订，含首尾两天

Usage: ai4ld search interval [OPTIONS] --provider <PROVIDER> --from <YYYY-MM-DD> --to <YYYY-MM-DD> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: biorxiv, medrxiv]

      --from <YYYY-MM-DD>


      --to <YYYY-MM-DD>


      --category <CATEGORY>
          单个原生类别，空格可以写成下划线。省略时检索全部类别

      --limit <LIMIT>
          按原始行截取。retrieved 包括末页超额行，included 为纳入的原始行数

      --background
          后台执行，接管后返回 search_id

  -h, --help
          Print help
```

## `ai4ld search exact`

```text
精查一个或多个 DOI、OpenAlex Work ID、PubMed PMID、arXiv 预印本、PMLR 文章或 Europe PMC 来源键，不应用关注来源范围

Usage: ai4ld search exact [OPTIONS] --provider <PROVIDER> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: pubmed, europe-pmc, biorxiv, medrxiv, arxiv, pmlr, crossref, openalex]

      --id <ID>...
          仅 arXiv，接受新旧编号、arXiv: 前缀或摘要页 URL。裸号取最新版，附 vN 指定修订

      --key <KEY>...
          仅 Europe PMC，来源键如 MED:31452104、PMC:PMC123、PPR:PPR97325

      --article <ARTICLE>...
          仅 PMLR，接受文章键或规范 URL，例如 pmlr-v300-hirose26a

      --pmid <PMID>...
          仅 PubMed，按 PMID 或 PubMed 文章 URL 直接 EFetch，与 DOI 分别去重

      --doi <DOI>...
          Crossref、OpenAlex 或 Europe PMC 的 DOI。Europe PMC 逐项核对所有页，争议 DOI 不分配。PubMed 按 [aid] 核实唯一正式记录。bioRxiv、medRxiv 按自身 DOI 查全部修订

      --work-id <WORK_ID>...
          仅 OpenAlex，接受 W 编号或 OpenAlex Work URL

      --background
          执行服务接管后返回检索身份，默认同步等待

  -h, --help
          Print help
```

## `ai4ld search citation`

```text
查询 OpenAlex、OpenCitations、PubMed 或 Europe PMC 引用关系。OpenCitations 仅记录关系，端点可另行精查

Usage: ai4ld search citation [OPTIONS] --provider <PROVIDER> --direction <DIRECTION> <--doi <DOI>|--work-id <WORK_ID>|--pmid <PMID>|--omid <OMID>|--key <KEY>> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: openalex, opencitations, pubmed, europe-pmc]

      --key <KEY>
          仅 Europe PMC，种子来源键如 MED:31452104。查证端点时保留有歧义的候选

      --pmid <PMID>
          OpenCitations、PubMed 或 Europe PMC 种子 PMID

      --omid <OMID>
          OpenCitations 种子 OMID，格式为 br/数字

      --doi <DOI>
          OpenAlex 或 OpenCitations 种子自身的 DOI

      --work-id <WORK_ID>
          仅 OpenAlex，种子 Work ID 或 Work URL

      --limit <LIMIT>
          最多取得的原始关系数，默认不限

      --background
          执行服务接管后返回检索身份，默认同步等待

      --direction <DIRECTION>
          Possible values:
          - references:       OpenCitations、PubMed 或 Europe PMC 出向参考文献
          - citations:        OpenCitations、PubMed 或 Europe PMC 入向施引文献
          - referenced-works: OpenAlex 种子引用的 Works
          - cites:            OpenAlex 引用种子的 Works
          - raw-references:   OpenAlex 参考条目原文及提供方链接，不生成候选

  -h, --help
          Print help (see a summary with '-h')
```

## `ai4ld search related`

```text
查询 OpenAlex 相关 Works 或 PubMed 相似文献。仅表示相似性

Usage: ai4ld search related [OPTIONS] --provider <PROVIDER> <--doi <DOI>|--work-id <WORK_ID>|--pmid <PMID>> <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --provider <PROVIDER>
          [possible values: openalex, pubmed]

      --pmid <PMID>
          仅 PubMed，按 ELink 推荐顺序剔除自指，再按限量截取并分批核实 PMID

      --doi <DOI>
          OpenAlex 或 OpenCitations 种子自身的 DOI

      --work-id <WORK_ID>
          仅 OpenAlex，种子 Work ID 或 Work URL

      --limit <LIMIT>
          最多取得的原始关系数，默认不限

      --background
          执行服务接管后返回检索身份，默认同步等待

  -h, --help
          Print help
```

## `ai4ld search relations`

```text
按原始顺序读取关系、原始参考条目和未解析端点

Usage: ai4ld search relations [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search status`

```text
查看本次检索进度或最终结局

Usage: ai4ld search status [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search present`

```text
按研究者选择呈现本次 WoS 检索待介入的原页或弹窗

Usage: ai4ld search present [OPTIONS] <SEARCH_ID> <REQUEST_ID> <REVISION>

Arguments:
  <SEARCH_ID>


  <REQUEST_ID>


  <REVISION>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search review`

```text
请 WoS 检索任务复核当前介入页

Usage: ai4ld search review [OPTIONS] <SEARCH_ID> <REQUEST_ID> <REVISION>

Arguments:
  <SEARCH_ID>


  <REQUEST_ID>


  <REVISION>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search wait`

```text
等待检索结束，中断等待不取消执行

Usage: ai4ld search wait [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search cancel`

```text
请求执行器取消剩余检索，最终结局通过 wait 或 status 查询

Usage: ai4ld search cancel [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search history`

```text
按发起顺序读取调查中的检索概要

Usage: ai4ld search history [OPTIONS] <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search show`

```text
读取检索条件、分组、原生总数和实际限制

Usage: ai4ld search show [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search sources`

```text
读取来源查找保存的出版来源及依据，包含已知竞争身份

Usage: ai4ld search sources [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search terms`

```text
按原生顺序读取一次词汇检索的词项和可用详情

Usage: ai4ld search terms [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search results`

```text
按原生顺序读取检索结果

Usage: ai4ld search results [OPTIONS] <SEARCH_ID>

Arguments:
  <SEARCH_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --first
          只看本次首次发现的候选

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld search result`

```text
读取一次出现的书目证据

Usage: ai4ld search result [OPTIONS] <RESULT_ID>

Arguments:
  <RESULT_ID>


Options:
      --abstract
          包含摘要

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search select`

```text
按顺序逐项选入共享文献库，成功后返回 UUID，自动补全另行执行

用回执中的 completion_id 查询或等待。自动补全在 API 查证后检查当前书目， 仍缺摘要且有可靠入口时访问文章页。无待查 API 目标时也可能接续。

PMLR 会议文章与 arXiv 预印本有明确线索时，按需查证官方卷和同一次修订。 conference.status 为 unresolved 时仍可独立收录，日后可能发生 UUID 冲突。 预印本声明分别给出正式 DOI 和 PMID 时，按配对线索用 EFetch 核实正式记录自身的 DOI。 publication.status 为 unresolved 表示关系未决，保留各自独立成立的身份。

Usage: ai4ld search select [OPTIONS] <SESSION_ID> <CANDIDATE_ID>...

Arguments:
  <SESSION_ID>


  <CANDIDATE_ID>...
          接受归并前的 ID，同一候选只处理一次

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help (see a summary with '-h')
```

## `ai4ld search exclude`

```text
排除候选，保留共享文献和补全

Usage: ai4ld search exclude [OPTIONS] <SESSION_ID> <CANDIDATE_ID>...

Arguments:
  <SESSION_ID>


  <CANDIDATE_ID>...
          接受归并前的 ID，同一候选只处理一次

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search pending`

```text
将候选恢复为待定，保留共享文献和补全

Usage: ai4ld search pending [OPTIONS] <SESSION_ID> <CANDIDATE_ID>...

Arguments:
  <SESSION_ID>


  <CANDIDATE_ID>...
          接受归并前的 ID，同一候选只处理一次

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search candidate`

```text
查看当前候选、原结果 ID、筛选历史及当前证据

Usage: ai4ld search candidate [OPTIONS] <CANDIDATE_ID>

Arguments:
  <CANDIDATE_ID>


Options:
      --abstract
          包含摘要

  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld search candidates`

```text
按首次发现顺序读取当前候选

Usage: ai4ld search candidates [OPTIONS] <SESSION_ID>

Arguments:
  <SESSION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld completion`

```text
查询和控制独立执行的文献补全

Usage: ai4ld completion [OPTIONS] <COMMAND>

Commands:
  present  研究者选择处理后，呈现这次网页补全的原页或验证弹窗
  review   请网页补全重新核实当前页面，验证未通过时继续等待
  cancel   请求取消独立补全，最终结局通过 wait 或 status 查询
  history  按提交顺序读取指定 UUID 的补全记录
  status   读取补全交付状态、API 和网页阶段的进度与结局
  wait     等待整次补全结算，包括自动接续的网页阶段。中断等待不取消执行
  help     Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld completion present`

```text
研究者选择处理后，呈现这次网页补全的原页或验证弹窗

Usage: ai4ld completion present [OPTIONS] <COMPLETION_ID> <REQUEST_ID> <REVISION>

Arguments:
  <COMPLETION_ID>


  <REQUEST_ID>


  <REVISION>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld completion review`

```text
请网页补全重新核实当前页面，验证未通过时继续等待

Usage: ai4ld completion review [OPTIONS] <COMPLETION_ID> <REQUEST_ID> <REVISION>

Arguments:
  <COMPLETION_ID>


  <REQUEST_ID>


  <REVISION>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld completion cancel`

```text
请求取消独立补全，最终结局通过 wait 或 status 查询

Usage: ai4ld completion cancel [OPTIONS] <COMPLETION_ID>

Arguments:
  <COMPLETION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld completion history`

```text
按提交顺序读取指定 UUID 的补全记录

Usage: ai4ld completion history [OPTIONS] <PAPER_ID>

Arguments:
  <PAPER_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --offset <OFFSET>
          跳过的记录数

          [default: 0]

      --limit <LIMIT>
          本次最多显示的记录数，不限制联网取得量

          [default: 50]

  -h, --help
          Print help
```

## `ai4ld completion status`

```text
读取补全交付状态、API 和网页阶段的进度与结局

Usage: ai4ld completion status [OPTIONS] <COMPLETION_ID>

Arguments:
  <COMPLETION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld completion wait`

```text
等待整次补全结算，包括自动接续的网页阶段。中断等待不取消执行

Usage: ai4ld completion wait [OPTIONS] <COMPLETION_ID>

Arguments:
  <COMPLETION_ID>


Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run`

```text
独立托管本地程序并查询结果

Usage: ai4ld run [OPTIONS] <COMMAND>

Commands:
  start     在注册工作树中启动程序，默认确认启动后返回 Run ID。Ctrl-C 可请求取消尚未完成的准备
  snapshot  在原仓库补留可证实与启动前跟踪内容一致的 Git 版本
  attach    按本次工作目录补充文件关联，记录补充时的内容
  stop      请求停止受控进程组，默认发送 SIGTERM，不自动升级。用 wait 确认实际结果
  wait      等待退出和结算，无法继续确认时返回已知事实和不确定状态。Ctrl-C 只中断本次等待
  list      从任意有效目录列出本机 Run，按记录创建顺序从新到旧排列
  log       将指定一路日志的原始字节写入 CLI 标准输出，可直接重定向
  status    按 Run ID 查询启动、运行和退出状态
  result    按 Run ID 读取运行结果、启动时的工作空间信息、日志状态和托管副本路径
  help      Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run start`

```text
在注册工作树中启动程序，默认确认启动后返回 Run ID。Ctrl-C 可请求取消尚未完成的准备

Usage: ai4ld run start [OPTIONS] -- <COMMAND>...

Arguments:
  <COMMAND>...
          PROGRAM [ARG…]，相对路径以执行目录为准。裸名称先查本次 PATH，未命中时补查登录 Shell 环境

          参数原样传递，标准输入为 EOF。管道和重定向需显式运行 Shell。

          程序路径、参数和输出会保存，请通过环境、凭据存储或适当文件传递凭据。

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --wait
          等待主进程退出和结果结算，失联时返回能确认的状态

      --run-id <UUID>
          预先保存的 UUID，省略时自动生成。失联后用原 ID 查询或重提，重新执行请换新 ID

      --snapshot
          启动前在原仓库按索引跟踪范围留存磁盘版本，失败时不启动程序

      --before <FILE>
          程序启动前采集普通文件，可重复指定

      --copy-before <FILE>
          启动前采集并保存托管副本，可重复指定

      --after <FILE>
          主进程退出后采集普通文件，声明时可以不存在，可重复指定

      --copy-after <FILE>
          主进程退出后采集并保存托管副本，可重复指定

      --defer-hash
          对 --before 和 --after 只记录大小，托管副本始终计算哈希

  -h, --help
          Print help (see a summary with '-h')
```

## `ai4ld run snapshot`

```text
在原仓库补留可证实与启动前跟踪内容一致的 Git 版本

Usage: ai4ld run snapshot [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run attach`

```text
按本次工作目录补充文件关联，记录补充时的内容

Usage: ai4ld run attach [OPTIONS] <RUN_ID> <FILE>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

  <FILE>
          工作树内外的普通文件，原有记录保持不变

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --copy
          保存本次关联的托管副本，计算 SHA-256

      --defer-hash
          只记录文件大小，延后计算当前哈希

  -h, --help
          Print help
```

## `ai4ld run stop`

```text
请求停止受控进程组，默认发送 SIGTERM，不自动升级。用 wait 确认实际结果

Usage: ai4ld run stop [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --force
          发送 SIGKILL，程序将没有机会保存检查点

  -h, --help
          Print help
```

## `ai4ld run wait`

```text
等待退出和结算，无法继续确认时返回已知事实和不确定状态。Ctrl-C 只中断本次等待

Usage: ai4ld run wait [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run list`

```text
从任意有效目录列出本机 Run，按记录创建顺序从新到旧排列

Usage: ai4ld run list [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run log`

```text
将指定一路日志的原始字节写入 CLI 标准输出，可直接重定向

Usage: ai4ld run log [OPTIONS] <RUN_ID> <STREAM>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

  <STREAM>
          程序的标准输出或标准错误

          [possible values: stdout, stderr]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run status`

```text
按 Run ID 查询启动、运行和退出状态

Usage: ai4ld run status [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld run result`

```text
按 Run ID 读取运行结果、启动时的工作空间信息、日志状态和托管副本路径

Usage: ai4ld run result [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>
          提交前保存或提交时返回的运行标识

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --verify
          分别校验原文件和托管副本，比较当前与采集时的 SHA-256

  -h, --help
          Print help
```

## `ai4ld config`

```text
管理用户全局配置

Usage: ai4ld config [OPTIONS] <COMMAND>

Commands:
  sources   管理文献检索的关注来源
  provider  管理全局文献数据提供方的访问配置
  get       读取当前生效的配置
  set       设置默认科研目录，按需创建目录并返回实际路径
  help      Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config sources`

```text
管理文献检索的关注来源

Usage: ai4ld config sources [OPTIONS] <COMMAND>

Commands:
  show      查看默认号码、各刊选用的号码、已知共享号码、会议和预印本类别
  follow    按 --source-id 或 --paper 关注已核实的期刊，或替换该刊选用的号码
  unfollow  取消对期刊的关注，保留其他选择仍需的号码
  set       替换指定的列表，选项后不提供值表示清空该列表
  help      Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config sources show`

```text
查看默认号码、各刊选用的号码、已知共享号码、会议和预印本类别

Usage: ai4ld config sources show [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config sources follow`

```text
按 --source-id 或 --paper 关注已核实的期刊，或替换该刊选用的号码

Usage: ai4ld config sources follow [OPTIONS] <--source-id <SOURCE_ID>|--paper <PAPER>>

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --source-id <SOURCE_ID>
          在本机已知的期刊 OpenAlex Source ID

      --paper <PAPER>
          按文献 UUID 或直接标识定位 Paper，关注当前书目已核实的期刊

      --issn <ISSN>...
          选用的一个或多个 ISSN 或 eISSN。仅缺号时可省略，首次核实无歧义的号码后自动纳入，已有选择不扩展

  -h, --help
          Print help
```

## `ai4ld config sources unfollow`

```text
取消对期刊的关注，保留其他选择仍需的号码

Usage: ai4ld config sources unfollow [OPTIONS] --source-id <SOURCE_ID>

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --source-id <SOURCE_ID>
          已关注期刊的 OpenAlex Source ID

  -h, --help
          Print help
```

## `ai4ld config sources set`

```text
替换指定的列表，选项后不提供值表示清空该列表

Usage: ai4ld config sources set [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

      --issn [<ISSN>...]
          离线替换期刊默认号码，移除某刊最后一个选用号码会取消对该刊的关注

      --conference [<CONFERENCE>...]
          会议的 OpenAlex Source ID

      --arxiv [<ARXIV>...]
          arXiv 关注类别，例如 cs.LG。检索时用 --category 显式选择

      --biorxiv [<BIORXIV>...]
          bioRxiv 关注类别，例如 cell_biology。区间检索时用 --category 显式选择

      --medrxiv [<MEDRXIV>...]
          medRxiv 关注类别，例如 cardiovascular_medicine。区间检索时用 --category 显式选择

  -h, --help
          Print help
```

## `ai4ld config provider`

```text
管理全局文献数据提供方的访问配置

Usage: ai4ld config provider [OPTIONS] <COMMAND>

Commands:
  show   查看全局访问配置。密钥仅显示是否已设置
  set    从非终端标准输入读取一行新值，更新一项访问配置
  clear  清除一项访问配置
  help   Print this message or the help of the given subcommand(s)

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config provider show`

```text
查看全局访问配置。密钥仅显示是否已设置

Usage: ai4ld config provider show [OPTIONS]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config provider set`

```text
从非终端标准输入读取一行新值，更新一项访问配置

Usage: ai4ld config provider set [OPTIONS] <FIELD>

Arguments:
  <FIELD>
          [possible values: ncbi-key, openalex-key, opencitations-token, crossref-key, crossref-mailto]

Options:
  -C, --directory <DIR>
          本次调用的工作目录，默认为进程当前目录

          [default: .]

  -h, --help
          Print help
```

## `ai4ld config provider clear`

```text
清除一项访问配置

Usage: ai4ld config provider clear [OPTIONS] <FIELD>

Arguments:
  <FIELD>
          [possible values: ncbi-key, openalex-key, opencitations-token, crossref-key, crossref-mailto]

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

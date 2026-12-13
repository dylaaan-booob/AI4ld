# 维护 OpenAlex 来源名录

构建工具供维护和离线测试使用。研究者使用共享 Rust Core 读取已验证的 SQLite，应用不内置投影、数据库或 Python 环境。

## 默认离线检查

`scripts/test-offline --workspace` 包含 [Rust 名录测试](../../crates/ai4ld-core/tests/registry.rs)，单独运行用 `scripts/test-offline -p ai4ld-core --test registry`。测试用 PATH 中的 `python3`（3.9 起，仅标准库）在临时目录生成[合成分区](sample.py)、测试许可和独立清单，调用 `build.py --project` 和 `--candidate`。Rust 用本次输出的清单校验同一份 SQLite，再按 ID、号码和名称查询。七条记录的号码角色、别名、机构等均按测试需要构造，不代表实际快照。

其中 S100000117 只有合法的 ISSN-L，按 0036-8075 检索无命中。Nature 的 0028-0836 同时是检索号和链接号。2698-6752 有两个来源，限制返回一条仍须报告两个。另查全零、校验位错误、无号会议、出版者与机构、全角字符和大小写折叠。用重算摘要的损坏数据库分别检查 Rust 能否拒绝无效检索号和链接号。

## 2026-10-14 的输入与交付

[OpenAlex Sources](https://help.openalex.org/data/sources/attributes/) 的[数据许可](https://openalex.s3.amazonaws.com/LICENSE.txt)为 CC0 1.0。该版投影、许可、分区清单、分区摘要和对照 SQLite 来自 [Allfold 固定提交](https://github.com/dylaaan-booob/allfold/tree/336f47f2f9a5bafd78cd9063f9954102c80ec792)。Allfold 的应用代码使用 AGPL-3.0。本工具独立实现构建和查询，仅使用 CC0 数据及既有文件格式。[v2.sql](v2.sql) 记录对照数据库 `sqlite_schema` 中的表、索引定义及顺序。字节级复现依赖这些定义，包含空白。

| 材料 | 角色 |
| --- | --- |
| `sources-manifest.json` | OpenAlex 的 Sources JSONL 分区清单，136 个压缩分区共 364,324,898 字节 |
| `partition-sha256.json` | 每个原始分区的相对路径与 SHA-256 |
| `sources.jsonl.gz` | 按 Source ID 排序的完整字段投影，10,663,870 字节。保留所有来源，舍去与来源查找无关的字段 |
| `LICENSE-OpenAlex.txt` | 与本版输入一同保存的许可原文 |
| [review.json](2026-10-14/review.json) | 维护记录，含输入大小与摘要、构建环境、类型分布、无号数量和关系数。顶层发布清单的摘要沿用原版记录 |
| [manifest.json](2026-10-14/manifest.json) | 通过可信渠道交付的版次清单，含数据集、许可、格式、各表数量、制品大小与 SHA-256 |
| `registry.sqlite` | 可分发的 SQLite，56,803,328 字节，SHA-256 为 `120d1d55de9c8fb53e93fa2b138d58214e2cb90c44528cd866c3d6412899899d` |

固定提交保存了压缩投影和逐分区校验记录，未保存 136 个原始分区及顶层发布清单。下述复现核验投影、许可、来源清单、分区清单的一致性和 SQLite 完整性。要重新逐字节核验原始分区，需另有该版的原始缓存。

新投影独立校验 `issn[]` 和 `issn_l`。只有前者进入号码索引，两处同时出现的号码保留两种角色。2026-10-14 的固定投影已把 ISSN-L 并入 `issns`，原始分区缺失，无法从投影恢复各号码在原始数组中的角色。复现该版时保留原有索引，只能据此确认投影中的号码关系。

## 隔离复现

在 AI4ld 根目录使用 Python 3.12.14、SQLite 3.53.1、Unicode 15.0.0。可用 `uv python install 3.12.14` 准备。将 `archive` 指向包含固定提交的本机 Git 仓库，仅通过 Git 读取数据。已有上述四个输入文件时，先确认来源目录及文件均非符号链接、四项均为常规文件，并按维护记录核对大小与摘要。执行到 `mkdir` 后，只将这四个文件复制到 `$OPENALEX_INPUTS`，跳过 Git 导出步骤。

```sh
set -eu
work=$(mktemp -d)
export OPENALEX_INPUTS="$work/inputs"
mkdir "$OPENALEX_INPUTS"
archive=/path/to/allfold
rev=336f47f2f9a5bafd78cd9063f9954102c80ec792
for file in sources.jsonl.gz sources-manifest.json partition-sha256.json
do
    git -C "$archive" show "${rev}:tools/openalex-sources/$file" > "$OPENALEX_INPUTS/$file"
done
git -C "$archive" show "${rev}:resources/LICENSE-OpenAlex.txt" > "$OPENALEX_INPUTS/LICENSE-OpenAlex.txt"
```

```sh
export OPENALEX_REGISTRY="$work/registry.sqlite"
python3.12 -B tools/registry/test_build.py
python3.12 -B tools/registry/build.py "$OPENALEX_INPUTS" --output "$OPENALEX_REGISTRY" > "$work/manifest.json"
cmp "$work/manifest.json" tools/registry/2026-10-14/manifest.json
scripts/test-offline --workspace --no-fail-fast -- --ignored rebuilt_
```

构建工具只读输入。临时数据库与输出在同一文件系统，核对输入、格式、计数、完整性、外键及最终摘要后才原子替换输出。指定新的路径保存标准输出，避免 shell 预先截断旧清单。上述命令选入完整制品的 Core 读取、安装和三项 CLI 测试，使用受控传输检查换库保护、补全和期刊范围。整库核对 268,629 个来源、Nature 两个号码、`2698-6752` 的两个 ID、`S100000117` 无号期刊、会议、中文别名和同名异刊。

Core 使用 `Registry::verify(path, &manifest)` 验证独占的下载临时文件，使用 `Registry::open(path)` 只读打开已核实的文件。后者检查格式、元数据和必备列，读取时复核命中行，避免每次查询遍历整库。`Registry::lookup` 按 Source ID、经校验的 ISSN 或规范化名称精确匹配，分别返回版次、限量前的总数和实际返回项。名称按 NFKC、大小写折叠和空白合并处理，保留标点。名称或别名只用于发现，不能单独认证来源。有效号码保留多对多关系，单列 ISSN-L，数组次序不表示印刷版或电子版。仅 `P` 开头的出版者 ID 支持采用对应的出版者名称。

## 复核新版

1. 从 OpenAlex 的[发布清单](https://openalex.s3.amazonaws.com/data/jsonl/manifest.json)核实版次、[Sources 清单](https://openalex.s3.amazonaws.com/data/jsonl/sources/manifest.json)、许可和全部原始分区。核对原始分区路径、压缩大小、行数和独立取得的摘要，按上述格式留存输入和维护记录。分区缓存按 `data/jsonl/sources/updated_date=YYYY-MM-DD/part_NNNN.gz` 原路径组织。上游可更换快照，应保存本版材料。
2. 在新的 `$edition` 目录建立同结构清单与记录。先填入数据集、格式、许可、版次、`rows.sources`、快照信息、输入文件字节数和 SHA-256。首次生成投影时省略 `review.json` 的 `inputs["sources.jsonl.gz"]`。执行下列第一行，核对结果并将返回的大小及摘要写入该项。有固定摘要时会同时校验投影，只能新建文件。
3. 生成候选版，检查 `candidate.json` 中的 `review` 和 `manifest`。对照上版审查各类来源及无号条目、ISSN-L、共享号码、别名、缩写、出版者、名称索引和制品摘要的变化。该版数值不限制未来版本。审核完成后分别固定至新版 `review.json`、`manifest.json` 并重新构建。候选文件禁止覆盖已有输出。

```sh
python3.12 -B tools/registry/build.py "$inputs" --edition "$edition" --project "$cache"
python3.12 -B tools/registry/build.py "$inputs" --edition "$edition" --candidate "$work/candidate.sqlite" > "$work/candidate.json"
python3.12 -B tools/registry/build.py "$inputs" --edition "$edition" --output "$work/registry.sqlite" > "$work/release.json"
```

发布时只交付审核后的清单及相应 SQLite，保留维护记录和输入以备复核。清单不指定下载地址。本流程不向外部服务上传制品。

## 应用获取与发行约定

项目分发使用固定的 [GitHub 原始文件](https://docs.github.com/en/rest/repos/contents#get-repository-content)渠道，根地址为 `https://raw.githubusercontent.com/dylaaan-booob/AI4ld/refs/heads/registry/openalex-sources/`。应用匿名请求 `manifest.json`，按已验证的日期请求 `YYYY-MM-DD/registry.sqlite`，禁止重定向和自定义下载地址。清单和制品共用独立的请求节奏，每秒至多启动一次，最多一个在途请求。制品传输预算为 10 分钟。读取本机安装的名录用 `Library::source_registry().lookup`，查询期间持有同一资源的共享锁。校验临时制品在写锁外进行，换库和移除时才独占资源。

当前项目仓库为私有仓库，尚未启用匿名分发。发行接入时须确定可公开读取的项目渠道，按实际地址更新并验收。先交付对应版次制品并核实，再发布审核后的清单。离线验收只使用受控传输，见[名录验收](../../docs/agents/samples/sources.md#来源名录验收)。

# 文献浏览

## 构建桌面应用

在 Apple Silicon macOS 的图形会话下构建。普通 CLI、执行服务与 Core 仍由根工作区构建和离线验证。桌面应用单独锁定 Cargo 和 npm 依赖，直接引用同一份 Core 源码。首次构建需要联网准备依赖和 CEF 发行包，或提供已核实的缓存。

本次实测采用 macOS 27.2.1、Xcode 27.2、Rust 1.100.1、Node 24.21、npm 12.2 和 Python 3.9。Tauri 3.0.0-alpha.6、tauri-runtime-cef 3.0.0-alpha.7 及 Tauri CLI 3.0.0-alpha.6 搭配 cef 154.5.0、CEF 154.0.34（Chromium 154.0.8037.98）。在仓库根目录执行

```sh
cd desktop
export CEF_PATH="$PWD/cef"
npm ci
npm run bundle -- --debug
```

使用完整的 `src-tauri/target/debug/bundle/macos/AI4ld.app`。原生沙箱要求 Framework 与 Helper 位于应用包内。正常构建会使用当前用户的应用数据。不要用日常环境运行验收样本。

## 真实平台验收包

按[真实网页平台验收](../cli-review.md#真实网页平台验收)和 [ADR 0024](../../adr/0024-service-preparation-ownership.md#真实登录的验收边界)安排真实访问。先核对[近期记录](../../research/verification-web.md)。以下命令只从可信提交构建，不启动程序。依赖准备同下节。普通环回样本继续使用下节的测试包。

```sh
scripts/review-desktop HEAD --platform-build
```

输出目录的 `run.json` 记录提交和工具链。保留同目录下配套的 `bin/ai4ld` 和 `bin/AI4ld.app`。在独立工作目录使用该 CLI 的正式命令，按需冷启动同目录宿主。沿用同一制品可减少临时签名变化带来的系统授权。更换版本前先确认验收宿主与执行服务已退出，避免接入旧进程。

验收包将配置、文献库、Chromium 文献 Profile 和本地通信放在当前用户私有的 `~/.ai4ld-review/` 下，跨版本保留。无需设置 HOME 或 CFFIXED_USER_HOME。首次按需用正式入口配置机构和服务。验收宿主可用系统已保存的机构凭据自动登录，拒绝修改日常凭据。不要在日常科研项目目录执行验收或指定日常项目路径。

### 按需诊断和观察

默认无阶段日志。要观察一次任务，在启动前执行以下命令，已有日志时先移走旧文件。只在私有目录中操作。

```sh
(umask 077 && mkdir -p "$HOME/.ai4ld-review" && set -C && : > "$HOME/.ai4ld-review/trace.log")
tail -f "$HOME/.ai4ld-review/trace.log"
```

停止查看后将文件移出该目录即停止记录。只留必要的脱敏片段。按毫秒时间、进程号、原生页号与业务进度核对阶段。页号 0 表示任务级事件。按挂接或取得页面时的临时任务标识核对结束请求与实际终态。重启后页号可能复用。

- `access.challenge_header` 是宿主对匹配主响应的判断，`access.waiting` 是 Prepare 进入复核阶段，`access.intervention` 表示请求介入。以同一页的 `document.replace` 和 CLI 的 `latest.access` 判断进展，`service.retained` 和 `Opened` 核实最终落点。
- `auth.*_dispatched` 表示发起动作，`document.school_post` 表示浏览器观测到学校登录请求。结合主文档响应、替换、`landing.*` 分类及实际落点确认结果。请求不证明学校已接受登录。
- `controls.*` 标明控件失败位置。先看失败时的隐藏状态和 `portal.*`，再按需从同一套验收包启动桌面可执行文件，呈现已有窗口并选择任务标签只读查看。前台显示可能改变渲染。本人介入仅用正式入口，任务照常结算，已关闭的页面不能恢复。
- 对照 `export.*`、`download.*`、`file.received` 和 CLI 历史。原生回调和网页回执顺序可变，文件交付后仍需解析和回读。结合服务页保留、占用、释放、任务结束请求和 `page.closed` 核对资源去向。日志按需尽力记录，缺少事件时保留未确认结论。

## 隔离桌面验收

在仓库根目录使用 [review-desktop](../../../scripts/review-desktop)。日常开发用 `--worktree`。指定提交验收传入 Git 修订（省略时为 HEAD），从该提交解包，忽略工作树改动。两种来源互斥，只运行可信源码。直接调用单个 Python 样本会在启动前退出。需要 Apple Silicon macOS 图形会话、Xcode、Swift、Node 和环回 HTTP。先按上节准备 npm、Cargo 和 CEF 依赖，已有 CEF 缓存可指定绝对路径 `CEF_PATH`。测试使用离线 npm 和 Cargo 解析，缺失的 CEF 发行包可能另行下载。日常 [工作区离线检查](../cli-review.md#工作区离线检查) 仍禁止所有 IP 外连。

```sh
scripts/review-desktop --list
scripts/review-desktop --worktree --case task
scripts/review-desktop HEAD
scripts/review-desktop HEAD --case task --case get
scripts/review-desktop HEAD --foreground --case intervention
scripts/review-desktop HEAD --all
```

| 选择 | 隐藏宿主（默认） | 前台（显式选择） |
| --- | --- | --- |
| downloads | 普通页与弹窗下载、CLI 显式导入、重名、取消、中断、清理与退出 | 切页、隐藏、重开及进度、预览与实际路径 |
| wos | 正式 Keyword 调用、连续导出、在途筛选、介入、取消、失联与自动补全 | 呈现失败反馈、原页与验证弹窗 |
| web | 正式 CLI 查证文章、隐藏验证、服务恢复、共享与取消 | 原页验证、弹窗与自动复核 |
| access | 机构选择、服务增删、来源映射、文献访问查询、CLI 共用配置和过期编辑 | 核对目录、映射、期刊发现和文献适用服务 |
| prepare | Direct 跨站跳转、页面关联、等待介入、同址复核、取消和保留旧页 | 首次打开、回到原页、关闭再开、原页与弹窗介入 |
| authentication | 合成厦大登录、拒绝、人工接手、Shibboleth、凭据变更和存储失败 | 设置、CLI 呈现原页及合成登录框编辑 |
| portal | 首次选校、资源筛选与查询、精确会话失效、原页和弹窗访问 | 仅后台 |
| wayfless | CARSI 模板编码、跨站跳转、错误落点、原页认证与换校保护 | 从机构页面打开弹窗，保留弹窗中的实际目标 |
| mixed | 同机构混合批次、站点冷却、共享会话失效、取消与按需恢复 | 选择 CARSI 和 Direct，检查逐项进度和取消 |
| batch | Direct 批次、失败补位、释放重试、占用、弹窗与取消 | 核对逐项结果、选择顺序和批次操作 |
| managed | CLI 托管、共享、取消、超时、配置保护、会话清理与重置、宿主失联 | 准备进度与影响预览 |
| host | 并发冷启、焦点、崩溃重连 | 重开窗口、执行服务闲退后恢复原文档 |
| get | 无页面 GET、取消、失回执和崩溃 | 页面共享、选页和可见窗口对照 |
| body_access | 正文 GET 和原生表单受阻、介入与共享恢复 | 呈现原页、复核与弹窗验证 |
| body_article | CLI 从已存线索及当前文章取文，处理原页动作、介入和认证 | 仅后台 |
| body_platform | 按文章 Host 识别平台选择器和引用字段，按新取得的标识继续选源 | 仅后台 |
| body_fallback | 原生预印本、任务过期和 OpenAlex 已存位置 | 仅后台 |
| body_openalex | OpenAlex 按需补查、临时链接和预印本回退 | 仅后台 |
| body_publisher | CLI 选入、出版方直达、标识转换和按需补查 | 仅后台 |
| body_discovery | CLI 选入、PMLR 来源回退、换件、取消及故障结算 | 仅后台 |
| body_get | 正文流式传输、原响应、取消、失联和正式 CLI 回读 | 仅后台 |
| body_native | 原始文档表单、子 Frame、弹窗原响应、真实原生下载与执行服务结算 | 仅后台 |
| task | 连续建页、等待中断和取消 | 用户页焦点、任务占用、隐藏后继续 |
| popup | 取消后迟到创建和实际关闭 | opener、表单、子 Frame、原生中止、焦点 |
| service | 保留、替换、取消、重启 | 用户操作和使用权切换 |
| recovery | 导航恢复、退避、替换、请求次数 | 同一恢复用例在取图后隐藏窗口继续 |
| reset | 清理、退出和完整重置后的网站数据与认证缓存，目录更换 | 预览、影响变更与确认界面 |
| browser、intervention、capacity、session | 不自动切换至前台 | 多页浏览、人工接手、混合容量、会话清理与退出 |

`access` 复用 `session_research` 的受控 Crossref 记录。通过 GUI 为印刷号指定默认服务，核对电子号、CLI 回读与文献适用服务，检查删除确认、解除映射以及调查和出版记录保持不变。前台对照 `access-product.png` 与 `access-settings.png`。

实施者先在后台选测。由一名验收者合并需要前台的场景，一次传入多个 `--case`。仅在需要两类检查时用 `--all`，它先后台再前台。前台会显示并激活样本窗口，需允许按窗口截图。不要逐票重复整套前台检查。

各工作树和独立归档可以同时构建。同一工作树的增量构建按顺序进行。所需版本的 CEF 发行包尚未就绪时，共用同一 `CEF_PATH` 的打包命令通过该目录下的 `.ai4ld-review.lock` 串行下载和解压。已就绪时可并行读取，无需在缓存中创建锁文件。归档只在复用和发布制品时共用构建锁。每次都将应用、CLI 和两个测试驱动安装到独立临时目录后，再取得同一 macOS 用户的桌面锁串行运行样本。桌面锁为 `$(getconf DARWIN_USER_TEMP_DIR)/ai4ld-review-desktop.lock`，更换 `HOME` 仍共用该锁。每把锁最多等待 600 秒，传 `--lock-timeout 30` 可改为 30 秒。超时返回 3，错误给出锁的用途与路径。确认占用进程结束后重试，勿删除使用中的锁。

### 制品与记录

- 构建使用隔离源码和临时 HOME。测试包显式开启 `desktop-test`，核对宿主、测试驱动和 CEF Framework。普通调试包不参与验收。样本在短临时目录使用独立 HOME、CFFIXED_USER_HOME、TMPDIR 和 Profile。默认采用 Mock 密钥存储、限制域名解析并关闭浏览器后台联网，不能据此宣称完全阻断外网。
- `--worktree` 按 Git 清单复制当前已跟踪文件和未被忽略的未跟踪文件，排除根 `target/`，反映删除和未暂存修改。仅在枚举清单时使用调用者的 Git 全局忽略规则，不继承 `GIT_DIR`、`GIT_WORK_TREE` 等可能指向其他仓库或工作树的环境变量。仅支持普通文件。复制期间避免修改源码。构建时用系统 rsync 按内容同步到本工作树的 `target/review-desktop/src/`，保留两处 Cargo target 和未变文件的时间戳。这样可以复用上次验收的编译结果，开发用的普通包和 `node_modules` 保持原状。确认闲置后可按[工单清理约定](../issue-tracker.md#合入后释放工单编译产物)释放该目录。
- 每个工作树和归档分别核对构建输入、工具链、特性和制品摘要。归档在 `~/Library/Caches/AI4ld-Review/` 只保留一套完整制品和共享依赖缓存。缓存中的 `build.json` 损坏时，按报错路径确认缓存位置，用 `--rebuild` 跳过旧记录并重新构建。
- 每次运行输出独立的 `Evidence` 目录，位于 `~/Library/Logs/AI4ld-Review/`。用 `run.json`、`build.json` 和 `results.json` 对照来源、提交、构建输入和样本摘要、制品来源与选测结果。`run.json` 中的 `runner_env` 和 `sample_env` 分别记录当前入口和样本源码中 `scripts/test_env.py` 的摘要，任一变化都需重跑样本。工作树记录的提交是基线，验收结论对应复制时的文件。在各模式和场景目录中核对 `run.log`、退出码、原生 libtest 记录和截图。Python 必须启用断言。Rust 用例按完整名称及实际执行次数逐项核对，沿用 CLI 探针的 `--logfile` 机制。
- 若原记录与待验提交、工具、制品、运行条件和目的仍相符，传 `--reuse <原 Evidence 目录>` 引用完整的成功结果。复测只选受影响场景，保留首次失败和复测两份记录。不同提交间按[阶段规则](../cli-review.md#按阶段选测)判断原证据的适用范围。
- 前台自动检查通过后仍需查看截图。对照对应的 PID、窗口、页面状态、地址、正文及实际交互结果。图像空白或缺失时仅重验受影响的场景。工具查询失败或证据不全不能证明窗口不可见。GET 取消后分别记录宿主存活、端点和窗口状态，并与主动呈现的样本对照。

### 增量验证实测

在 Apple M5、macOS 27.2.1、Rust 1.100.1 上，预先准备 npm、Cargo 依赖和 CEF 发行包。以 `8ff50c9` 的应用和默认根工作区配置测试第一轮，第二轮在 `1a7c234` 使用 [#143 的行表配置](../../research/verification/rust-build.md)，桌面保持 `debug = 0`。每轮依次执行三次 `/usr/bin/time -lp scripts/review-desktop --worktree --case task`，第三次给 Core 测试驱动 `immediate_task_navigation` 增加一行日志。每次均执行三个 libtest 调用，只有改动后出现标记。耗时包含后台样本和清理，用 `du -sk` 记录运行结束后验收目录及主要子目录的磁盘占用，单位 MiB。

| 根配置 | 阶段 | 总秒数 | 总占用 | 根 target | 桌面 target | 制品 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 默认 | 空目录构建 | 346.47 | 5556.2 | 2399.9 | 2576.6 | 516.7 |
| 默认 | 源码未变 | 12.13 | 5556.2 | 2399.9 | 2576.6 | 516.7 |
| 默认 | 改动驱动 | 32.08 | 5585.3 | 2430.3 | 2575.3 | 516.7 |
| 行表 | 空目录构建 | 219.92 | 4984.3 | 1856.6 | 2553.0 | 511.8 |
| 行表 | 源码未变 | 15.62 | 4984.3 | 1856.6 | 2553.0 | 511.8 |
| 行表 | 改动驱动 | 30.51 | 4987.2 | 1861.4 | 2551.1 | 511.8 |

第一轮冷构建与其他 Rust 实验重叠，第二轮启动时 1 分钟平均负载为 6.85，冷构建结束时为 18.34。桌面宿主配置保持不变，编译耗时也从 106 秒降至 58.57 秒。各条件仅测一次，不能把耗时变化归因于行表。第一轮另给 `fixture::drive` 加一行日志并恢复原 mtime，26.33 秒后样本通过，日志同时出现宿主和驱动标记。

保留驱动改动时，`scripts/review-desktop 8ff50c9 --case task` 从独立归档冷构建并运行，用时 271.56 秒，日志没有工作树标记。持有桌面锁时，`--lock-timeout 1` 在制品安装后超时退出，未运行样本。另一次在安装后释放锁，等待中的后台样本通过。

## 动态访问

`scripts/review-desktop --worktree --case prepare --case wayfless --case recovery` 核实每个页面的主响应、加载和原页变化。对照 Allfold [主响应判定](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/browser/browser-errors.cjs) 和 [本地化页](https://github.com/dylaaan-booob/allfold/blob/e67e136/electron/tests/document-probes.fixture.cjs)。CEF 按主框架、导航和请求记录单一明确的挑战头，按文档读取，不把整组响应头带出宿主。只观察站点自行处理，验证控件由研究者操作。

- `prepare` 先以普通用户页访问相同的环回站点，再以 Direct 任务页访问。两者都从数字环回地址发出请求，Direct 的 `entry.test` 由测试包映射。记录站点收到的导航和 `document.visibilityState`。在隐藏宿主中，普通页和任务页可能报告不同的可见性。比较两者是否等到站点跳转。对照初看有普通正文的 403 后出现处理提示、计时文字不断改变的 403，以及稍后才出现可见验证控件的 403。核对进度、介入请求、同址换文档、取消、过期请求、旧服务页及成功回读。用以 Attention Required 开头的普通文章标题与 HTTP 200 的 Unusual Traffic Detected (Error 418) 对照。
- `wayfless` 对照带挑战头、具有正常主内容结构的 200、403、503 和普通拒绝。核对带说明段落的验证、登录和拒绝页。保留标题和可见控件，只删除重复的页内标题，检查验证与登录仍进入原页介入。用相同登录标题下的隐藏验证控件和侧栏登录作对照。检查服务器实收次数和最终 `Opened`。在 `recovery` 的 `main_document` 核对子框架、独立弹窗、重复头（含末尾空值）和迟到响应。`portal` 的挑战文档也带有表面可用的详情控件，核对同址重载后才点击一次，服务器没有收到 `/premature-click`。
- `web` 的中间文档含相同 DOI 和不同摘要。核对原页到达 IEEE 后才采信文章内容。用 Too many requests 开头的正常论文标题核对 DOI 和正文。网页补全与正文发现均覆盖介入后仍在处理、随后到达文章的过程。若验证后换成明确登录页，核对原服务只恢复一次。网页补全还在原文档中转为登录，检查没有默认服务时的结局。`body_article` 和 `body_access` 另检查验证 GET、原生表单、一次性动作、换文档和单次恢复。`wos` 的编辑页先返回带挑战头的 503，页面自行重载后才允许提交，按实收查询及导出结果核对提交次数和结果文档。填写导出范围时若出现限流对话框，核实没有发出导出手势或下载请求。
- 复核时限沿用 WoS 渲染和文章跳转两个已有窗口。仅证据不足的页面短暂复核，明确仍在处理时给站点继续运行的时间，明确需要本人操作时提示介入。同一文档的处理提示暂时消失时保留原有观察期限，普通文本更新不会延长等待。总期限和取消仍由原任务控制。环回延迟仅用于检验阶段变化。

## 网页补全

元数据字段与文章身份核实参考 Allfold 固定提交的 [document-preload.cjs](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/preload/document-preload.cjs)。本模块在 CEF 实际文档中读取 citation 元标签、可见摘要和有明确事件标签的日期，按原生文章入口或自身 DOI 核实。环回样本不代表所有出版平台都具备这些字段。

`scripts/review-desktop --worktree --case web` 使用正式 CLI、隔离宿主和两条期刊号码。仅在 desktop-test 包中，将指定的合成 DOI 导航至环回站点。按服务器收到的文章与入口路径检查首次访问、隐藏介入后同址换文档、无默认服务、普通 403、按需恢复、反复登录受阻、可选登录、多个候选和共享 Prepare 时只取消文章需求。对照实际关闭的页面、服务页、摘要、日期精度、部分无效日期和错误 DOI。集中前台验收时加 `--foreground`，查看 `web-intervention.png` 和 `web-popup.png`，核对原页按钮、弹窗和同一补全的最终状态。

`scripts/test-offline -p ai4ld-cli --test completion web_` 核对显式提交、已有摘要的原生修订、无宿主、过期介入及执行器失联。`scripts/test-offline -p ai4ld-core --test browser web_completion::` 用受控桌面响应在文章访问期间修改文献，检查日期写入、并发摘要和笔记、晋升、换版及删除重收录。

[联合实站记录](../../research/verification-web.md)列出样本依据和未验项。环回覆盖 Wiley、Nature 和 Europe PMC 的摘要层级、IEEE 的 DOI 与桌面摘要、PubMed 与 PMC 的不同日期精度。检查推荐卡片、移动预览、导航、侧栏及重复区块不能误收。用中转页和延迟换文档检查原页只读等待、恢复后的再次跳转、错误 DOI 拒收及实际请求次数。Core 的 `web_completion::conflicting_posting_dates_do_not_backdate_first_publication` 用 medRxiv 同一次观测的日期核对原值保留、摘要独立写入和首次公开日期。

### PDF 发现证据

`web_completion::pmc_discovery_keeps_only_the_current_article_pdf` 在 PMC123 文章中同时提供 PMC123 和 PMC456 的 PDF，核对只保留前者并记录部分覆盖。

对照 Allfold 固定提交的 [PDF 发现事实](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/pdf_facts.py)、[文章元数据样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_document_metadata.py) 和 [PDF 线索样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/tests/pdf-clues.fixture.cjs)，在 Rust 和 CEF 中分别核实以下行为。

- `scripts/test-offline -p ai4ld-core --lib -- arxiv_location_and_journal_record_have_distinct_histories_and_pdf_targets pdf_facts_filter_signed_links_versions_supplements_and_foreign_dois exact_key_and_url_reach_one_doi_free_publisher_record` 在 OpenAlex、Crossref 与 PMLR 结果上用 `Fact<Discovery>::pdf_discovery` 核对具体目标、链接版本、字段和位置。API 保留原始位置证据，复用时按归属过滤。`source.provider` 和 `source.record_id` 定位待刷新记录，OpenAlex 仍需按选中位置核对 DOI。缺少可确认目标时不提供可复用事实。
- 受控 `web_completion::` 样本中，`pdf_discovery_is_bound_to_the_native_revision` 对照同一预印本的不同修订和另一篇预印本。`platform_identity_and_refresh_survive_without_signed_or_other_article_links` 检查同平台不同 PII 及签名入口。`failed_article_fields_leave_other_facts_intact` 逐项令摘要、日期、PDF 采集失败，复查留下的两类结果。
- 上述 `web` 环回样本用一次文章请求取得摘要、日期和 PDF 线索。通过另一 CLI 进程回读稳定地址和限制，核对临时签名、一次性表单及补充材料没有进入事实。`article_pdf_only` 在调用方持有的实际 Document 上单独运行 `Article::collect_pdf`，复核身份、结果与书目未变，检查服务端未收到 PDF 请求或表单提交。样本没有追踪 Reader、访问真实出版平台或下载正文。

## Web of Science 原生检索

`scripts/test-offline -p ai4ld-cli --test search wos_` 运行 `wos_records_native_scope_and_dates_before_requiring_a_service` 和 `wos_rejects_incomplete_dop_or_unsafe_grouping_without_recording_a_search`，核对默认范围、显式空范围、表达式分组、日期、未配置服务与跨进程历史。

`scripts/review-desktop --worktree --case wos` 在隐藏宿主中使用独立的 `ai4ld-loopback`，命令与常规 CLI 一致，Core 启用 `test-support`，仅接受带端口的 HTTP localhost 代替 WoS 来源。其他桌面样本仍使用普通 CLI。环回站点复用 Portal 的预选、资源查询和访问控件。检查 WoS 只走门户，区分登录错误、全空白、延迟验证和 Smart Search 延迟显示。核对检索直接进入 Core Collection 高级检索，未点击通往 All Databases 的顶栏链接。核对站点实收表达式、入口次数、页面切换、焦点、取消和跨进程回读。实站机构访问与导出不在本样本内。

[WoS 导出样本](../../../desktop/tests/wos-export.html)结合 [Allfold 自定义控件样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/tests/wos-custom.test.cjs)与[实站观察](../../research/verification-web.md)。核对当时 28 个叶子字段的顺序、10 项默认选择及分组的混合选中状态。默认导出本页时两个区间框都禁用，但结束框仍说明上限。选择 Records from 后再写入，若仍禁用则不得下载。首批在同文档导出浮层上配置，核对站点收到的八个字段、两次保存、区间和文件请求。核对 CEF 下载请求、主 Frame、原生编号、文件长度和实际终态。以多个 CLI 进程回读原始位置、排除、选入。CLI 和执行服务禁止 IP 外连，独立后台 CEF 访问环回站点。

- 对照 [Allfold 的链接观察](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/page-actions.cjs#L405-L444)和[原生下载核对](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/wos-operations.cjs#L303-L362)。分别验证同步链接、延后点击、原始和重新构造的 Blob、带片段的同源重定向。下载链接保持原样。把页面观察到的地址、CEF 请求和主 Frame 下载事件与同一原生下载的初始或最终地址核对，忽略片段，保留查询参数。当前支持同源 HTTP(S) 和 Blob，跨来源或无法关联的下载不交付。
- 区分异步导出与无关下载。仅延后点击不足以判定来源。反例包括未观察到对应点击的旧 Blob、点击被取消后同址下载、观察到的地址与原生下载不符以及一次导出触发两次下载。核对空结果和临时文件清理。
- 使用[实站结果页头样本](../../desktop/tests/wos-export.html)核对提交回执、Core Collection 结果地址和命中数。移除检索式回显、排序按钮及地址中的排序段，让计数从占位值更新后再显示导出按钮，仍能导出且省略 `wos.sort`。在提交回执后延迟从编辑页切到结果页，核对一次提交和一次导出。若编辑页在取快照与只读观察之间被结果文档替换，继续核实同源 Core Collection 结果。对照提交异常后换页、验证后进入其他数据库和导出时切换结果集。
- 撤掉历史未选字段或增加默认勾选的新字段，均应仍只导出指定八项。另测撤掉目标字段、重复或禁用字段、重开后调换等量字段、仅留 max、换排序、同址换文档、换来源、延迟无关点击和重复下载。查看 `first_problem`、站点实收请求和空结果。另测缺失 EF 的文件及容量小于命中数的区间。
- 慢下载在独占目录已有文件时取消，核对实际取消、服务端连接断开、临时目录清理及空结果。下载不予重放。

- 在同一结果页连续下载。后批重新读取容量（3 变 4），按原始行限量 6，核对两次保存、字段、首尾、缺号和重复。第二批暂缓返回，另起 CLI 核对在途排除、恢复待定、逐项选入以及原文献未提前取得摘要。分别检查竞争 DOI、竞争 PMID、后批损坏、验证后同址换文档、取消和未受影响的候选。
- 每次派发在受控页面内通过 CDP 发送 F24 按下与松开，随即恢复输入限制，复核导出控件后由脚本点击一次。隐藏 CEF 中仅设置 `Runtime.evaluate.userGesture` 会在第二次下载时超时。宿主不再写共享 Profile 的多文件下载权限，遇到明确禁止时拒绝下载。用 `download setting at dispatch` 核对隔离 Profile 各次派发均为询问值 3，并对照站点实收的请求数与区间。
- 通过 stderr 核对同步检索及独立等待的同一介入请求。中断等待后再中断同步调用。结果页另测隐藏介入后继续、重载与取消。以独立启动的执行服务模拟失联，核对读取不补写，重新选入后原 UUID 才取得新 PMID。
- 选入缺摘要且带合成 DOI 的 WoS 结果。CLI 和执行服务禁止 IP 外连，沿用 `web` 样本专属的 DOI 环回导航。通过 `completion wait` 与 `library show` 核对一次文章访问取得的摘要、在线日期和 PDF 证据，删除调查后再核对 UUID。
- 集中前台验收时加 `--foreground`。测试宿主第一次呈现时模拟窗口不可用，查看反馈，再呈现并请求复核。查看 `wos-intervention.png` 中的原页按钮、未通过反馈和 `wos-popup.png` 中的验证页。放行后同一次查询取得两批。

查询语义和控件参考 Allfold 固定提交 [wos.py](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/providers/wos.py) 和 [page-actions.cjs](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/workflows/page-actions.cjs)。CEF 用原生主文档响应和独占页面的实际运行上下文核实目标。

## 机构与访问服务配置

用 `scripts/test-offline -p ai4ld-cli --test access` 核对本机目录、服务和配置。`legacy_duplicate_products_remain_readable_but_cannot_be_selected_implicitly` 在两个不同映射保留同一产品的旧配置上，核对更新任一服务、按产品映射和 WoS 检索的歧义诊断及原文件不变。目录构建与可复查例外见[维护说明](../../../tools/carsi/README.md)。

| 样本 | 判据 |
| --- | --- |
| institutions_are_searchable_offline_in_both_languages、fixed_products_keep_complete_names_and_only_runtime_evidence | 中英文、Entity ID、全量计数、五字段、完整产品名、无协议地址与停止服务原因 |
| direct_service_edits_are_shared_across_worktrees_and_keep_identity、changing_institution_keeps_services_and_drops_only_school_parameters | 跨工作树重读、服务 UUID、过期写入、换校后专用参数和文献 Profile |
| only_applicable_public_parameters_can_be_saved_for_a_catalog_product、direct_entries_reject_private_and_transient_addresses_without_echoing_secrets、public_search_terms_are_distinct_from_authorization_parameters、direct_and_carsi_inputs_cannot_be_mixed | 模板参数、合法公开查询、编码后的敏感参数、本地地址和诊断脱敏 |
| concurrent_carsi_adds_share_one_product_and_reject_duplicate_edits、journal_mappings_reuse_the_product_and_its_institution_parameters、separate_products_can_share_a_catalog_url | 同产品并发添加与重复更新、并发期刊映射、保留专用参数、共用网址的不同产品 |
| concurrent_writers_merge_independent_changes_and_reject_stale_edits、failed_publication_preserves_the_original_configuration、malformed_access_settings_do_not_echo_form_values_or_get_overwritten | 两个 CLI 争改同一服务时只接受一个版本，保留并发新增服务和关注偏好。阻止建立临时文件后原配置仍可用 |

`scripts/review-desktop HEAD --case access` 在隔离宿主中操作受信任设置，按英文选校后从 CLI 读取 IdP，搜索 VIP-CSTJ 并保存。CLI 更新服务后，旧编辑应收到冲突。刷新设置后核对 Direct 入口，移除并通过 CLI 复核。集中前台验收时加 `--foreground`，查看 `access-product.png` 和 `access-settings.png`。再为共用号码的两个来源分别配置环回服务，在文献查询结果中选择第二项并准备。核对实际到站请求，确认配置保持不变。

`preparing_an_unknown_service_fails_before_starting_a_browser` 和 `prepare_checks_the_whole_selection_before_starting_the_desktop` 通过正式 CLI 核对未知服务在启动宿主前即被拒绝。

`scripts/review-desktop HEAD --case prepare` 通过正式 CLI 和受信任设置操作同一 Direct 服务。仅在 `desktop-test` 包中，原生导航派发前将合成地址 `http://entry.test:端口` 的主机替换为 `127.0.0.1`。本机站点返回 302 跳转到 localhost，正式配置仍拒绝本地地址字面量。样本不验证公网 DNS、代理或机构登录。

对照实际入口请求、跨站主文档、同步进度与页面编号。200 登录表单等待介入时取消和普通 403 失败都应保留旧页，原址刷新和关闭不改历史。再次从 GUI 准备后，用 `use_prepared_service` 独占已保留页，核对 CLI 报告占用、拒绝替换且没有再次请求入口。集中前台检查 `direct-opened.png`、`direct-status.png`、`direct-reopened.png` 和 `direct-occupied.png`。

前台 `prepare` 和 `wayfless` 在介入页关闭设置面板、恢复页面高度后，等待连续两帧在实际 CEF 点击坐标命中可见按钮。等待超时时记录选页、可用高度和文档请求次数。

同一 `prepare` 样本检查带可选个人登录表单的正常文章、阻断性登录表单和含验证控件的 403。同步 CLI 在原调用结束前报告待介入请求，`status` 可读取同一请求的版本。后台检查 GUI 取消、页面未被自动选中、同址换文档后原任务自动复核、过期复核被拒绝。两个 CLI 调用共享一次介入时，第一次点击取消必须说明会影响所有等待方，确认后两次调用均应收到实际取消结果。前台对照 `prepare-cancel-all.png`。前台检查 CLI 呈现原页、复核未通过后继续等待，点击原页按钮打开实际弹窗。环回站点放行后由弹窗通知原页重新加载，对照 `prepare-intervention.png` 和 `prepare-intervention-popup.png`。样本使用合成页面，不含真实机构认证。

`scripts/review-desktop HEAD --case wayfless` 通过 CLI 和桌面设置验证机构入口。测试包把合成请求限定到 127.0.0.1，保留模板路径及参数，由 localhost 代表指定的目标主机。核对 INCITES 跳转、GALE 缺参转入门户后在原服务补参、tenant、机构资源网址及 Statista 编码，按无协议目录地址、模板嵌套目标和机构资源网址核实落点。缺参、缺模板、停止服务均不派发 WAYFless 请求。集中前台验收用 `--foreground` 查看 `wayfless-intervention.png` 和 `wayfless-opened.png`，核对实际保留的页面编号。样本不访问真实机构。

后台 `wayfless` 通过正式 CLI 在有直达模板的产品上指定一次 `--portal`。让门户预选保持在途，加入默认和显式调用，再撤回首项。核对弹窗目标、配置与下一次默认入口。对照直达已在途时显式调用的 `access_conflict`。检查 `prepare`、`wos` 和 `wayfless` 的 `latest.access` 区分 Direct、WoS、缺参、缺模板及显式选择。

- 让原入口持续拒绝 403，复用 `portal` 的门户目录、资源详情及访问控件。用同一任务的 `entry.wayfless`、`page.closed` 和 `entry.portal` 记录核对先后和页面编号，分别检查应用派发与站点实收。核对 `Opened`、保留页和 `last_success.access`。另让门户失败，核对错误主机、未离开发起页、403、404 和 410 的不同转入原因及原保留页。
- 对照同样的 Forbidden 页面自行完成、带 Retry-After、原页复核中取消、空壳和断连。让其他路径返回 403，再经 `history.replaceState` 改回入口地址。另让主文档经 IdP、一次性票据或自动 POST 后落错主机，在 404 原页发出 Fetch POST，或由 403 原页向子框架提交表单。检查没有新的门户请求。`authentication` 用合成账号提交后落错主机，结合丢弃页面回执、凭据拒绝和服务端 POST 次数检查没有重复认证。

`scripts/review-desktop HEAD --case portal` 使用隐藏宿主、桌面设置和 CLI。合成门户通过原生 XHR 模拟页面自身的筛选和查询，检查延迟控件、遮罩、隐藏模板、误回 HTML 的脚本、无关请求、混合数组、缺少 res、尾随空格、多 ID、资源与详情 ID 不一致及详情重定向。让已访问的目标返回带等待期的 429，并在详情页加载后由另一项访问触发门户的 503。按服务器时间和点击次数核对等待、超时、取消、等待中回到登录页和到期后只点击一次。核对预选学校的完整编码、从 wxds 返回目录且不重发登录、门户选校页从 403 挑战自行同址加载为 200 后只提交一次选校以及介入后接续、查询期间原页重新加载、迟到登录跳转、相似地址、详情页失效、原页换文档、空白弹窗后跳转、即时竞争、验证期间原页后到的竞争目标和未抵达目标。用站点收到的点击信号和最终服务页编号核实结果。后台目录和详情页在 body 淡入期间各记录一次实际点击。WoS 样本让 body 始终透明，保留正常脚本，核对从 CLI 发起到读回记录。对照脚本误回 HTML 的透明空白页，确认没有发出资源请求。测试包将控件等待缩至 3 秒。配合 `wayfless` 核对转入门户前的入口次数。两个样本均只访问环回站点。

`scripts/review-desktop HEAD --case mixed` 用两个重叠批次核对同机构的串行阶段。首项环回响应 429 后检查 Retry-After 等待、Direct 独立成功及共享服务只访问一次。首次打开后让一个服务保持在途，另一个服务的筛选请求返回登录页。对照调试包的 `carsi-delay`、`carsi-entry` 和服务器 `received` 记录，核对实际入口间隔、未发起原因、在途结算与保留页。入口和目标均限环回。再从桌面准备混合批次，两个文献任务用 `concurrent_record_recovery` 共享在途服务。取消批次后两项任务仍取得同一页面，待发项未访问。后台在六个保留页下批量替换四个服务，确认首项有空间打开门户详情。再对照清理、完整重置、延后关闭和重启，检查已准备状态失效。前台集中检查 `mixed-progress.png`。

`scripts/review-desktop HEAD --case batch` 先保留两个用户页，按与配置列表不同的顺序提交八个 Direct 服务。对照环回服务器收到的请求，检查慢响应、单项 HTTP 403、按序补位、容量不足时未派发和释放后的重试。用 `capacity::batch_competition` 占用服务页并创建任务页与弹窗，核对占用期间拒绝替换、等待可取消。桌面设置读取 CLI 批次，重试未完成项，重新选择并取消新批次。集中前台对照 `batch-retry.png` 和 `batch-progress.png`。

## 机构认证与系统钥匙串

`scripts/review-desktop HEAD --case authentication` 使用后台测试包的内存存储和合成身份。通过桌面设置保存、更新和删除凭据，核对 CLI 只读状态，模拟钥匙串读写失败。对照普通配置、命令输出和诊断，检查日志不含表单、凭据和临时查询内容。前台在输入前截取 `credentials-empty.png` 和 `authentication-manual.png`。用 CLI 呈现原页，核对合成 CAS 页的双击选择、复制及两栏粘贴。放行后验证同一准备请求取得原页。

环回站点用 `127.0.0.1` 表示当前机构，`localhost` 表示另一来源。对照原页、入口、表单实际到达次数及最终结果。检查旧入口在发出前被改写、扫码页延迟显示账号入口与密码表单、未保存凭据时仍能切换、凭据拒绝、额外验证、缺少凭据、跨来源表单、非可信页面、其他机构、Direct、等待中变更凭据及取消。更新凭据时核对所有共享调用和排队请求的结束原因、Direct 继续等待，以及新登录使用更新后的凭据。分别检查登录已提交、删除凭据和保存失败时的原页及实际提交次数。让主文档提交后丢失动作回执，核实表单没有再次提交。用站点放行模拟人工登录完成，核实同一页继续通过 Shibboleth 条款及属性释放，检查原表单字段、提交按钮、额外验证和返回相同条款时的提交次数。在 `portal` 样本中另查选校后进入厦大 CAS、回到资源页后访问产品，以及登录拒绝后未点击 Visit、未访问下一项 CARSI 入口且 Direct 成功。该样本不验证公网、学校 TLS、订阅权限或研究者真实登录。

`wayfless` 后台样本分别在落点直接显示验证组件，以及在加载后立即跳到验证页。核对同一准备请求进入待介入状态、入口只到达一次、放行后原任务完成。另用加载完成前自动提交的表单核实同一任务到达新文档，服务器只收到一次提交。`authentication` 对照自动登录授权、服务端实际收到的表单和最终结果。

单独执行 `scripts/review-desktop HEAD --case authentication --system-keychain` 时，在隔离 HOME 内通过 Security.framework 创建独立的临时 macOS 钥匙串，使用本次随机生成的唯一 `org.ai4ld.review.<UUID>` 项。通过 GUI 保存并更新合成身份，完整重置后重启宿主，核对原文献 Profile 已移除、旧凭据仍可在环回页面使用，再由 GUI 删除并确认未保存。最后仅删除本次建立的临时钥匙串。测试包不能访问生产项。此模式不参与默认组、前台组或结果复用。

适配依据为 Allfold 固定提交 [336f47f2 的认证实现](https://github.com/dylaaan-booob/allfold/tree/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/auth)及其 [Browser 运行样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/tests/browser-runtime.test.cjs)。本项目以 Rust、CEF 和浏览器原生表单实现相应行为，未引入 Electron 代码。Allfold 许可见[随附文本](../../../tools/carsi/LICENSE-Allfold.txt)。

## 期刊访问途径发现

从正式 CLI 进入执行服务，不需要机构、Provider 密钥或 CEF。离线运行 `scripts/test-offline -p ai4ld-cli --test gokb`。`gokb_worker` 只由这些样本在临时 HOME 内启动。它在共享 Coordinator 的传输边界提供[公开接口结构](../../research/verification-gokb.md)的合成响应，并记录实际收到的匿名请求参数。

| 样本 | 判据 |
| --- | --- |
| discovery_uses_public_runtime_even_without_provider_credentials_and_obeys_cooldown、interrupting_a_shared_lookup_cancels_only_the_interrupted_cli | 无效号码本地拒绝，私有配置不可读时仍遵守冷却。两个同号 CLI 共用查询，中断其中之一，另一个完整取得结果 |
| discovery_for_a_shared_number_does_not_traverse_competing_identities、empty_discovery_checks_both_numbers_even_when_only_one_is_selected_for_search、unique_product_preserves_current_associations_and_verified_route_without_saving | 仅按共享号码查证，不扩大到不同来源的其他号码。印刷号和电子号独立查证，空结果、Current TIPP 及路由目标可核对，查询不写配置 |
| ambiguous_journals_keep_all_products_and_explain_conflicts_books_and_unavailable_entries | 多 UUID、多个平台、同 Host 多产品、连字符全名、电子书、冲突、停用产品及无协议目录地址 |
| incomplete_pages_never_suggest_even_when_the_first_hundred_tipps_share_one_platform、empty_records_from_an_unexpected_media_type_are_not_no_results | 对照第 101 条 TIPP，核验缺页、记录类型、重复 UUID、总量、偏移、关联、媒体类型 |
| rejects_false_identifiers_windows_and_associations_without_overwriting_a_concurrent_mapping、explicit_choice_creates_and_maps_a_service_atomically_and_rejects_late_saves、conference_mapping_rejects_journal_only_parameters | 命名空间、错误响应、超窗、平台错误、跨期刊 TIPP 冲突与并发保存。旧版本不能额外创建服务，会议拒绝期刊专用参数 |

`scripts/review-desktop HEAD --case access` 在原有运行结束后，由桌面测试包冷启动受控执行服务。查询期间手选其他入口，再核对迟到的建议、资源包和实际选择。空配置时只有点击保存才会创建服务和映射。集中前台验收时查看 `access-discovery.png`。不访问任何真实服务页面。

仅需重新验证公开 GOKB 时用 `scripts/review-cli HEAD --case online_gokb_nature_journal_platforms`。不得与其他 GOKB 联网验证并发。检查[独立联网记录](../../research/verification-gokb.md)后再决定是否需复测。

## 主动浏览

- 等待受信任页面加载和业务 Request Context 初始化。核对请求、子 Frame、存储共享关系、原生浏览器标识及各 Helper 的 macOS 沙箱状态。
- Tauri 的 macOS Renderer Helper 仍会暴露 `window.ipc`。文献页由单独的 CEF Client 管理，不注册 Tauri 协议或命令处理器。样本核对主文档与子 Frame 都没有 Tauri API，并确认两者发出的传输消息在原生边界被丢弃。此阶段拒绝未托管的弹窗。
- 在第一页有未完成请求时打开第二页，等重定向请求到达后切回第一页，再放行两个响应。对照 `page.png`、`background.png` 与 `switched.png`，核对选页、内容、标题、地址和按钮焦点。检查两页各自的历史状态、前进与后退（`history.png`）、刷新请求次数和同一文档内的 `pushState`。
- 同文档样本用 CEF 原生鼠标事件点击文献页按钮，后退能回到原地址，文档只请求一次。本次对照中，页面在定时器里自动执行 `pushState` 时，CEF 报告可后退，但点击后退后地址没有改变。历史操作遵循 CEF 的原生结果。
- 分别关闭后台页、当前页（`closed.png`），再带着两页退出。用 CEF 的浏览器标识将每页和实际 OnBeforeClose 配对。等待进程返回 0，并核实已观察到的子进程全部结束。重启时检查旧页没有自动加载。核对 `reopened.png` 和 `failure.png` 中的受控访问结果与错误原因。
- 用本地同源站点检查两页间的 Cookie 和 localStorage 共享、sessionStorage 隔离。核对同一可缓存资源在两页与重启后都能读到，服务器只收到一次请求。重启后检查持久 Cookie 与 localStorage 保留、会话 Cookie 和显式过期的 Cookie 不再发送。
- 测试范围不含真实机构、外网认证、系统钥匙串或正式签名发布。默认离线测试与普通构建另按[工作区离线检查](../cli-review.md#工作区离线检查)执行。可用 `cargo tree --locked --offline -p ai4ld-cli` 和 `otool -L target/debug/ai4ld` 核对普通 CLI 依赖和链接。

## 普通用户页与弹窗下载

`scripts/review-desktop --worktree --case downloads` 在临时 HOME 的 Downloads 中核对普通下载。正常桌面包用系统下载目录，平台验收包改用 `~/.ai4ld-review/Downloads`。样本不访问真实机构。

后台样本复用 `session_research` 的受控 Crossref 记录，在启动宿主前通过正式 CLI 选入一篇 Paper。普通用户页保存首份 `tides.csv` 后，先用 `material list` 核对这篇 Paper 的材料列表仍为空，再用 `material import <paper-id> supplement <path>` 显式导入下载文件。新 CLI 进程读回的唯一材料应与导入结果一致。核对下载源与库内原件是两个独立文件，内容均与站点返回的 CSV 字节一致。

- 通过 CEF 鼠标事件点击站点按钮，核对用户页和弹窗的请求都带有合成的 HttpOnly Cookie。在已存在同名文件时并发下载两份不同内容，检查进度、文件名、字节和最终路径。尝试关闭来源标签，再让弹窗执行 `window.close()`。保留页面到原生下载结束，撤回会话清理后放行两个响应。
- 在同一页并发下载两项未知长度的响应。取消其中一项，检查正在取消、已取消、服务器连接断开和另一项继续。清理预览后再启动同名下载，要求重新确认。确认后核对两项连接断开、页面释放、下载目录仅保留三个已完成文件。
- 清理后重新打开页面。让站点提前中断响应，核对错误提示且无截断文件。浏览器可能自行重试 GET，以站点记录为准。另在仅收到响应头时保持下载，设置该站点禁止自动下载，核对下一项被拒绝。退出时只列出仍在传输的一项，确认后核对连接、宿主和 Helper 退出及已完成文件。
- 集中前台验收加 `--foreground`。对照 `download-progress.png` 和 `download-preview.png`，隐藏窗口后放行响应，重新打开核对 `download-saved.png` 及后续的 `download-interrupted.png`。改动下载或关闭逻辑后，按影响回归 `wos`、`popup` 和 `reset`。

## 桌面宿主连接与重开

Rust 调用方使用 `ai4ld_core::browser::BrowserClient::connect().await`。它在私有的 `~/.ai4ld/browser.sock` 上连接已有实例。仅冷启动时按顺序从 `~/Applications`、调用程序旁、`/Applications` 定位 `AI4ld.app`。现有客户端的操作只发往原实例。若回执丢失，只向原实例查询相同操作 ID，宿主在内存中保留最近 16 项完成结果。找不到结果时明确报告无法确认。执行服务继续独立使用 `~/.ai4ld/exec.sock`。

在仓库根目录执行离线样本。浏览器测试覆盖启动失败、端点与根缓存目录排他、就绪及身份核对、转发完整请求后丢弃回执。执行服务测试还覆盖并发收帧上限、握手期间端点被替换、并发冷启动和闲退。

```sh
scripts/test-offline -p ai4ld-core --test browser
scripts/test-offline -p ai4ld-cli --test runtime
```

- 隔离 HOME 内的配套应用指向该调试包。6 个独立 Rust 进程并发连接，比较实际 PID 和实例 UUID。每个进程发起一个地址不同的原生 GET，核对响应及服务端收到的完整路径列表，确保各到达一次。通过 AppKit 和 Core Graphics 采样前台应用及屏幕窗口。重复启动应用应显示原窗口。强制结束样本宿主后重新连接，原客户端不得操作新实例。用新客户端打开任务页后，核对旧任务和旧页引用不能取消或关闭新页面。
- 打开本地合成文献页和第二个用户页，选中第一页并记录当前 Document 生成的随机值。触发关闭窗口请求，核实屏幕上无宿主窗口，再运行隔离的 Managed Run 并等待执行服务进程消失。通过 macOS `open` 重新显示同一 PID 的窗口，核对两页和选中状态，此时允许页面回传随机值并核实文献只加载一次。截图见 `background-reopened.png`、`document.png` 和 `document-reopened.png`。

### 托管服务准备

- 运行 `scripts/test-offline -p ai4ld-cli --test access`。其中 `detached_preparation_never_relaunches_a_missing_host` 核对按调用标识查询、等待和取消都不会重启宿主。
- 运行 `scripts/test-offline -p ai4ld-core --test browser -- --exact managed_preparation_settles_only_after_native_closure unconfirmed_service_does_not_prevent_batch_cancellation_or_hide_other_results`。通过原生 IPC 和受控任务回执验证调用期限、迟到关闭、未确认结局、跨会话取消和配置占用。批次中首项无法确认时，其他项仍可取消并取得实际结局。这里的页面回执来自测试端。
- 运行 `scripts/review-desktop HEAD --case managed --case prepare`。用隔离的 Direct 环回站点暂缓响应，检查 CLI 返回后 GUI 可看到准备，等待时 Ctrl-C 不撤销需求，同步调用 Ctrl-C 只撤销自己的需求。检查 GUI 取消、超时与原生关闭之间的状态和重新准备后的旧回执。修改入口或删除服务应拒绝尚未结算的准备和占用中的服务页。换校与仅修改映射均应保留 Direct 页。
- `recovery_requires_a_definite_barrier_and_target_record` 核对公开访问、单独 403、可选登录、权限未知、目标记录不适用和共享会话失效。上述托管离线样本同时检查恢复调用撤回及等待原生保留回执期间加入共享。
- `managed` 中，GUI 发起准备后让 CLI 加入，重新打开设置并撤回 GUI 的调用，确认 CLI 仍在等待。宿主重启后运行 `concurrent_record_recovery`，让两个 Rust 调用从同一篇合成期刊记录发起恢复，再从 CLI 主动准备。核对三个不同调用标识、一次入口请求、同一目标页和代次。再次遇阻时不得循环准备，显式重新准备必须产生新代次。
- 在准备进行中确认清理和完整重置，延迟原生关闭，检查新的 Prepare 被拒绝。清理后同一宿主可以再次准备，重置或崩溃后新宿主不能恢复旧状态或重发访问。前台对照 `managed-progress.png`、`managed-clear.png` 和 `managed-reset.png`。

## 后台任务页

`task` 脚本使用隔离 HOME、临时 Profile 和环回 HTTP，单独运行 Core 的 `immediate_task_navigation`、`task_caller` 和 `task_interrupt`。默认离线组忽略这些用例。

- Rust 调用方通过 `BrowserClient::begin_task` 取得当前实例内的任务标识。`new_task_page` 创建主、辅页，等待原生事件订阅就绪。连续 12 次建页后立即导航，核对实际请求数与销毁记录。初版在订阅就绪前导航，实测会漏掉主 Frame 提交事件。
- `start_page_action` 提交导航或指定 Document 的脚本操作。用返回的操作标识查询 `page_result`，仅保留页面最近一次操作的结果，文档替换会使旧引用失效。检查 302 最终地址、页面内随机值、同 URL 新文档、脚本等待中重新加载和跨任务冲突。对照 `task-background.png`、`task-held.png` 检查焦点、选页和只读状态，再隐藏窗口继续操作。用被阻止的端口制造辅助页失败，通过 `close_task_page` 单独关闭并核对主页面仍在。
- `wait_page_action` 收到 SIGINT 时请求取消当前任务，独立托管工作使用 `wait_managed_page_action`，中断只撤回等待。让页面脚本等待本地响应，托管样本等待超过 5 秒后中断，再显式调用 `cancel_task`。调试样本让正在等待响应的脚本先交付真实迟到回执，再于 CEF 主线程发起关闭。普通包不等待这类测试回执。对照 `cancel`、`late`、`closed` 和实际任务状态。
- 业务在成功或失败后使用 `finish_task`，有在途页面操作时拒绝提前结束。取消或正常结束后，用 `wait_task_end` 核实所有临时页面的实际关闭。宿主在内存中另存最近 16 项任务终态。浏览器任务结束只说明页面资源的处理结果，科研结果仍由相应业务结算。

## 不依赖页面的 GET

`get` 脚本调用 Core 的忽略样本 `native_get`，另用测试端直接发送一帧请求，模拟丢失回执。

- Rust 调用方用 `BrowserClient::start_get(url, limit)` 发起单次 HTTP(S) GET。原生请求使用文献 Request Context。遇到重定向时返回状态码和 CEF 解析的目标，由调用方决定是否继续。核对目标没有自动访问、503 未重试、缺少 Location 的 302 不误报为重定向。
- 核对二进制正文、512 KiB 上限、实际超限和正文短于声明长度。上限针对 CEF 交付的字节，给 4 MiB 本地消息中的 JSON 编码和元数据留出空间。超限或中途断开都不交付部分正文。
- `BrowserGet::wait()` 可以撤回等待后继续调用。慢响应超过 5 秒，仍只收到一次请求。`cancel()` 返回取消是否已受理，最终结局以 OnRequestComplete 为准。用服务端连接关闭和再次取消核实。宿主另存最近 16 项 GET 完成结果，超出保留范围或失去原实例时报告无法确认。
- 在无可见窗口时冷启动，丢弃发起回执后向原实例查询。再让宿主在另一请求到达后异常退出，核对每项均只到达一次。另起前台样本，在独立 Profile 中先用 GET 写入合成 Cookie，核对标签页仍为空。打开文献页，核对双向 Cookie、缓存资源实际请求次数、受信任 UI 与业务 Context 隔离，以及 GET 前后的当前选页。截图为 `native-get.png`。

## 通过文献 Profile 获取正文

先查 [#175 实站样本和证据边界](../../research/verification-web.md#材料传输与正文发现的接入依据)。`web` 在同一篇文章中放入重复的 download 链接、后置长 PDF 地址和多字节摘要，检查去重、回读及未发起下载。`body_access` 把登录表单置于长样式后，另以长 JSON 验证仍受一次恢复预算约束，核对可选登录、普通 403 和已发 POST 均不触发重放。

```sh
scripts/test-offline -p ai4ld-core --test browser -- body::
scripts/review-desktop --worktree --case body_discovery --case body_get --case get
```

[Core 样本](../../../crates/ai4ld-core/tests/browser/body.rs)通过真实桌面 IPC 提供受控响应。检查缺摘要时下载、来源与版本、完整和部分 206，下载期间改变预印本修订、晋升、同版补全和笔记。受控宿主只用于稳定安排提交顺序。

[body_discovery](../../../desktop/tests/body_discovery.py) 由 `session_research` 提供两次受控 PMLR 观测，正式 CLI 选入并执行 `material body`。在网页补全仍等待文章时取得正文。沿用 [Hirose 的文章结构](../../../crates/ai4ld-core/src/provider/samples/article.html)，移除摘要，用第二次观测补充另一个官方 PDF 地址。[R036](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/providers/pmlr.py#L83-L94) 使用已核实记录实际提供的地址。仅测试包将 CEF 请求映射到环回站点，不能据此推断实站可用性。

- 对照首项成功、首项 403 后回退、严格子范围 206、完整 206 和截断。核对同一任务中的实际请求、传输终态、关闭、版本依据和原件关联，排除跳转至错卷、其他论文、附件和预印本的 PDF。
- 替换时暂缓第二来源，核对旧件可读、竞争写入及移除被拒、附件和笔记仍可更新。中断等待后继续，检查替换与修复后的标识、路径和字节。
- 测试包在 CEF 输出处注入写入与关闭错误。暂缓关闭后分别占用发布目录、换入外来文件、阻止临时目录清理、取消、删除重收录、结束执行器或终止宿主。失联时核对任务与单次尝试的未确认终态、最后确认的字节数和写入关闭状态。核对关联与清理的不同结果，后续来源未经派发。打开和定位见[集中前台验收](library.md#单件操作和-macos-验收)。

运行 `scripts/review-desktop --worktree --case web --case body_article --case body_platform`。两组正文样本共用 `web_completion_article` 选入的合成期刊记录，执行服务只通过本地套接字连接隔离宿主。对照 Allfold [F6](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/docs/pdf-source-discovery.md#f6-html-meta-与-dom-发现) 及[原生表单结构](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/tests/body-native.fixture.cjs)。

- 正文 GET 挑战沿用 [Allfold 的普通请求恢复和进展对照](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_body_downloads.py#L201-L238)。在 `body_article` 中核对挑战响应、普通 403 和无效正文的区别，备用直达成功时不打开验证页，备用失败后通过原任务介入或取消。服务端实收与原件、`attempts[].access` 一起核对。验证页直接返回 PDF 附件和介入后返回附件时，即使没有新文档，也只根据实际主框架 GET 的响应继续原请求。验证页仅更换临时参数时停止重复验证，访问状态变化后允许继续。带可见验证框的两种英文提示都可请求介入。同一响应既要求站点验证又用 503 明示等待时，核对下一次同源请求的实收时间、验证恢复后跳转到其他 DOI 时拒收及原件保留。隐藏控件和后台脚本不能单独触发恢复，已派发表单收到验证页也不重放。Core 离线用 `body::publisher_challenge_cannot_open_an_authenticated_api_in_a_page` 验证受限接口，`body::only_blocking_login_requires_a_body_access_service` 对照登录、401 和普通拒绝。测试只使用合成响应，不说明实站拒绝的原因。
- [body_article](../../../desktop/tests/body_article.py) 以正式 CLI 比对两类 Meta 的有效顺序、页面重开次数、稳定事实回读、已过期的签名及下载字节。原页表单、命名子 Frame 和跨站弹窗核对方法、Referer、成功字段、回执丢失和服务器实收。验证无服务、映射冲突、仍需登录、恢复成功、隐藏介入、取消和换文档后的原任务继续。已派发的 POST 不因收到登录页而重放。原生下载完成后的迟到取消保留已关联正文。
- [body_platform](../../../desktop/tests/body_platform.py) 只在 `desktop-test` 通过 `article_sample` 为选择器与文档核对提供受控文章地址。CEF 实际文档和下载使用环回服务器。核对 Nature、Silverchair 系列控件、JAMA、Optica、De Gruyter、Emerald、eLife、SIAM、ScienceDirect 及引用中的资源标识。该样本不验证真实域名下的跨站行为或出版方权限。

[body_fallback](../../../desktop/tests/body_fallback.py) 复用 Hirose Atom、bioRxiv 与 medRxiv 原生修订结构和 OpenAlex 多版本 Work。核对当前入口、错误终点、已知修订回退、原件实际版本及字节。传输时交错写笔记、同版补充和换版。仓储请求发出后，在另一进程选入同 DOI 的 PubMed 记录，核对重定向到不同 PMID 时回退取得接受稿。正式记录在文章页要求登录且没有可用服务时继续尝试独立公开仓储，对照最佳位置与其他位置、跨版歧义、错误 DOI、附件、接受稿与未知版本。

[body_openalex](../../../desktop/tests/body_openalex.py) 以 `test-support` CLI 将 Provider 请求限制在本次环回端口。复用 PubMed 样本并移除自身 DOI，核对 PMID 精确补查、同址位置反证、临时签名处理，以及原生入口失败后 OpenAlex 对同记录预印本终点的复核。另用 PMCID 精确命中的外部接受稿作正例，分别在位置和重定向终点混入其他 PMC 正文、PMLR 论文及 Europe PMC 预印本。两组均通过正式命令、隔离执行服务、真实 CEF 环回与跨进程回读核对结果。

用 `body_openalex` 阻塞 arXiv 裸号刷新，在另一 CLI 进程中读取已关联的 v8 和正在执行的刷新任务，放行后核对书目采用 Atom 实际返回的 v10。对照复用、同版、旧版和无号正文。让 bioRxiv、medRxiv 两项 DOI 刷新各自返回 403。仅在隔离服务接管换件后临时改变执行服务端点权限，独立核对刷新交付失败的警告、补全记录和仍可读的原件。

[body_publisher](../../../desktop/tests/body_publisher.py) 用 `scripts/review-desktop --worktree --case body_publisher` 验证。复用 [Allfold 平台规则及案例](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_pdf_rules.py)，由 `session_research` 提交受控 Crossref 响应。使用隔离 CLI `ai4ld-loopback` 和桌面测试包，执行服务的 Provider 与真实 CEF 都只向环回服务器发送样本请求。分别核对 DOI 模板、ScienceDirect 变体与错误终点、IEEE Reader 顺序、Cell、JSTOR、按需查询、换为作者接受稿和跨进程版本证据。同一 SAGE 请求对照 Crossref 明确标注接受稿和版本标注互相冲突两种情形。SAGE 和 Crossref 分别在终点和中途跳转到 Europe PMC 预印本，核对服务器实收、回退取得的接受稿和换件失败时仍可读的旧件。合成密钥仅供本机核对 Crossref 头的作用域。

[body_limits](../../../desktop/tests/body_limits.py) 随 `body_publisher` 运行。按 [RFC 9110 §10.2.3](https://www.rfc-editor.org/rfc/rfc9110.html#section-10.2.3) 和 [RFC 6585 §4](https://www.rfc-editor.org/rfc/rfc6585.html#section-4)，从服务端核对 429、503 指定的秒数及 HTTP 日期，比较独立仓储和并发任务的实收时间。已有同源请求较晚返回的短限制不能提前解除等待。等待中取消后检查任务结算及服务器未收到该请求。302 仅延后本次重定向，另一同站任务可先到达。另对照不合法秒数、未给等待时间的 503，以及带 Retry-After 的正常 200。

沿用 [Allfold 的会话冷却](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/browser/browser-recovery.cjs)。正文传输、任务页主文档导航和原生正文动作按当前 Browser Session 与实际响应的 origin（协议、主机、端口）共享，换 Paper 或入口路径不能绕过。浏览器没有服务端如何划分配额的额外依据，不把限制推及兄弟域名。API 补查继续由执行服务按 Provider、凭据及既有服务规则协调。匿名附件传输、研究者自主浏览另有请求上下文。冷却期间，已发现且可直接使用的其他来源仍可先尝试，不会提前触发新的补查。

[body_response](../../../desktop/tests/body_response.py) 随 `body_publisher` 运行。按 Allfold [F7](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/docs/pdf-source-discovery.md#f7-受控中间页面与特殊平台) 核对 ScienceDirect 重定向后的相对签名入口、Reader 延后与恢复、IEEE 的 getPDF 与 Stamp、OUP 引用导出和 Optica 同级 Frame。对比普通 CDN 重定向、同 DOI 的 Atypon 阅读器接续、同站或跨站 HTML 另选文件时的版本证据。核对从普通入口跳到不同 PII 或 IEEE 文档时拒收。Nature 和 SAGE 另选或跳转到已登记的接受稿时，分别核对初始尝试和原件的版本证据。核对同站后续文档省略 DOI、出现其他 DOI 或明确预印本类型时的取舍。用隐藏文字、换行及同址 Meta 验证附件排除。分别验证 20 跳 HTTP、连续阅读器文档、相同地址和正文下的授权变化、重复设置同值时停止及验证页排除。临时请求仅用于当次获取。宿主仅对当前 URL 适用的 Cookie 计算摘要，使用进程随机密钥，排除 URL 和时间字段。该结果不能证明实站授权或所有分区 Cookie 的行为。`body_fallback` 另核对 bioRxiv 和 medRxiv 原生入口转到当前文章 HTML 后解析同一记录的修订版 PDF。

在离线 Core 用 `scripts/test-offline -p ai4ld-core --test browser -- optional_publisher_access conditional_routes elsevier_full_text` 和 `scripts/test-offline -p ai4ld-core --lib -- publisher_lookup_requires publisher_doi_uses pdf_facts` 核对尚无正式凭据配置的条件路径、授权边界、专用接口与字段归属。授权范围沿用 [Allfold 的文件接口约束](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/workflows/body-stream.cjs#L168-L181)。这些样本不证明具有真实订阅或官方 API 权限。

[body_get](../../../desktop/tests/body_get.py) 使用隔离的后台 CEF 包和环回站点。内部入口 `run::submit_body` 接收已确认的 Paper、`Article::current`、请求和有依据的版本，实际执行服务接管任务。保留未知版本时传入 `None`。正文没有手填网址命令。

- `body::profile_get` 发起无页面请求，服务器逐跳记录方法、请求头和合成 Cookie。跨站后仅保留适用的 Accept 和 Accept-Language，Referer 裁到来源站点，跳回时不恢复原路径。用[单页 PDF](../../../crates/ai4ld-cli/tests/material/manuscript.pdf)追加二进制字节，将前两个字节先单独送出，不提供总长。检查无额外请求、无新标签页、执行服务退出后的 `material status`、`material list` 和整个文件的字节。
- 在 `localhost` 设置合成 Partitioned Cookie，比较无页面 GET 与 `127.0.0.1` 文档中的真实 `localhost` 子 Frame。本版 CEF 中，子 Frame 未收到无页面请求的值，子 Frame 设置同名 Cookie 后可在原 Frame 读回。无页面请求改变首方网址后仍收到原值。依赖原文档分区的动作须在原上下文中执行，不能凭 `set_first_party_for_cookies` 推断能复用该分区。
- `body::response_reuse` 通过 `Library::download_body` 的回调在私有文件关闭写入后就地读取当前 HTML 与 403 JSON。核实重定向、响应头、命中缓存时服务器未收到第二次请求、签名过期、错误 MIME、截断、部分 206 和 gzip 解码后字节。运行期解析由文献业务提供，任务和原件只保留可公开的来源站点。
- 分别在慢写、网络完成后等待关闭、传输中和成功关联后通过 CLI 取消。测试包在写入或关闭时阻塞对应 CEF 工作线程，等到取消已投递再释放。检查期间 UI 仍可查询、关闭前无关联、迟到取消不撤销已完成传输。分别清理会话和退出，核对实际连接关闭、原生终态、任务结果及退出。强制结束执行器或宿主时核对未确认状态和请求次数。环回样本不验证真实平台权限或发现规则。

## 主文档与任务导航恢复

通过 `BrowserClient` 读取 `task_pages`、`service_page` 的当前快照，或 `page_result` 的操作完成快照。`main_document` 记录顶层文档的提交、原始 HTTP 状态、加载与网络失败。核实目标时同时核对页面、`document`、`committed`、`loaded` 和 `error`。`status` 缺失表示无法确认原始响应。HTTP 错误页也可加载完成，是否存在阻断性认证由业务核对。单独保留页面不会补齐原始证据。

`recovery` 样本通过隔离 HOME 和环回 HTTP 运行 Core 的 `navigation_recovery`，后台还运行 `main_document`。恢复后的任务页截图为 `recovery.png`。

- 只有业务确认目标可重复访问后，才用 `TaskAction::RepeatableNavigation` 指定网址和绝对截止时间。入口点击先用 `Evaluate` 在原 Document 执行一次。取得并核实目标后，把该 Document 作为 `from_document` 交给后续导航。未确认的导航继续用 `Navigate`。页面自行提交的表单可通过 `task_pages` 查看主 Frame 的实际加载错误。
- 后台样本对照原生弹窗 202 与子 Frame 200、空白弹窗经 `127.0.0.1` 和 `localhost` 两次跳转后的 403、同文档改址及随后同址新文档 404。图片断连不算主文档失败。测试包暂扣 410 原响应，在下一次真实加载完成后才投递旧响应与新提交，核对前一页状态无法确认、后一页仍为 200、所有主页面各请求一次。
- 核对环回站点收到的浏览器标识。此版 CEF 的页面、弹窗及重定向请求带有 Chrome/154、Chromium 154 和 macOS Client Hints。无页面 GET 带有 Chrome/154，未观察到这两项 Client Hints。保留 CEF 原生行为。
- 仅在直接导航出现连接关闭、空响应、连接重置、连接或网络超时、网络切换错误，且实际 GET、请求标识、Frame、loader 和原生失败回执一致时，随机等待 450–650 毫秒再尝试一次。重定向后失败、无效重定向及已识别的一次性回调直接交还业务。按 `document` 日志中的 loader 核对宿主尝试次数，同时核对服务端各次到达的时间。初次故障后放行可恢复，持续断开时返回两次失败原因。已经过期时不发起，等待中到期不再导航，在途超时用服务端连接关闭验证。
- Chromium 的[网络错误页自动重载](https://github.com/chromium/chromium/blob/154.0.8037.98/components/error_page/content/browser/net_error_auto_reloader.cc)可能先于业务冷却结束。任务页主框架加载失败后，宿主在下一次 UI 调度中核对任务、操作、loader 和失败状态，再调用 [CEF StopLoad](https://github.com/chromiumembedded/cef/blob/14c5a08/libcef/browser/browser_host_base.cc)。让一次性回调错误页停留超过 1 秒，检查没有第二个 Document。另一页设置 2 秒冷却时，核对 `host retry /backoff` 只出现一次，且环回站点在冷却后才收到恢复请求。
- HTTP 429 与 503 的原文档交还业务检查。按浏览器会话和响应来源（协议、主机、端口）记录冷却，支持 `Retry-After` 秒数或 HTTP 日期，无有效值时等待 1 秒。可重复导航在原期限内等待并在实际重试前再次检查，普通 `Navigate` 在冷却中直接报告未派发。样本核对跨页冷却、其他站点先行、等待中取消、期限不足，以及退避中其他页面延长冷却且原失败回执迟到。
- 比较一次性 GET、已收到正文的 POST 和来源不明的导航。此构建在响应头中给出两个冲突的 Content-Length 时，GET 和 POST 各到达一次。服务器在收到请求后未返回任何字节就重置 TCP 连接时，单个 loader 的一次 Document 请求在服务器端也可能出现 2–3 次，实测包括 POST。宿主没有另发导航。业务不能根据宿主的尝试次数推断服务器只处理了一次。
- 在等待恢复时用调试包触发原生重载。即使相同网址的新 Document 也失败，旧计时器也不能再发导航。再检查同址新页面成功、取消并实际关闭两种情况。调试包会在 700 毫秒后再次投递原始失败回执，核对新文档操作结果、关闭事件与服务器记录。

## 正文访问恢复

`scripts/test-offline -p ai4ld-core --test browser -- body::` 通过受控传输核对原响应。`body::direct_download_checks_the_response_against_the_publication_record` 对照 DOI、PMID、PMCID、PMLR 和 Europe PMC 预印本终点。`body::europe_pmc_aliases_identify_the_same_record_on_both_sites` 对照 Europe PMC 的 MED、PMC 标识及 NCBI 的数字路径。`body::download_checks_ids_learned_while_the_file_is_in_flight` 在传输中补充 PMCID，分别核实同号接收和异号拒收。`body::a_redirect_cannot_change_the_article_identified_on_the_way` 核对链内出现两条不同 PMC 记录时不关联文件。`body::direct_download_keeps_the_native_revision_of_the_final_file` 按 arXiv 终点核对实际修订。`body::only_blocking_login_requires_a_body_access_service` 使用没有默认服务的文献，对照明确要求认证的 JSON、只含登录表单的页面、可选登录和普通 403，核实是否进入服务恢复。`body::strict_subranges_are_not_complete_bodies` 对照总长已知和未知的字节区间，验证起点非零的响应不能成为原件。

`scripts/review-desktop --worktree --case body_access` 在同一隔离宿主上运行 `body_native::body_access`。沿用 [Allfold 的登录与可选表单样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_pdf_discovery.py#L1753-L1775)和 `portal` 环回目录。通过服务端实收顺序、CLI 任务状态、原件列表及文件字节，检查已登录的直接访问、普通 403、签名过期、无默认服务、多服务冲突、一次恢复预算和共享会话失效。确认准备期间取消单项需求不影响另一调用方，旧介入请求不能再操作原页。

在同一文档中解除验证或登录障碍后，原表单只派发一次。处理中的页面必须先收到 `/usable` 再收到唯一的 POST。验证期间取消、换文档或准备后仍受阻时，服务器不得收到 POST。已派发的表单遇到登录页也不得重发。传输期间取消和正常完成后的迟到取消另见 `body_native` 和 `body_get`。

集中前台验收时选 `--foreground --case body_access`。对照 `body-intervention.png` 的原页及未通过反馈、`body-popup.png` 的验证弹窗。确认通知、原文档与最终文件属于同一次请求。环回样本不访问真实机构或出版平台。

## 当前文档的正文传输

`scripts/review-desktop --worktree --case body_native` 在隐藏宿主运行。涉及下载回调、页面占用或弹窗分派时，另选 `--case wos --case popup`。通过现有任务页使用权和当前文档确定已选中的控件、方法、实际请求地址和 HTML 目标。将 `Source::Native` 和目标出版记录交给 `run::submit_body`。调用方保留页面，完成后可继续使用。测试使用隔离的本机文献库和环回 HTTP，没有接入正文自动发现或实站登录。

- `body_native::original_action` 采用 [Allfold 的 R059 表单结构和重定向样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/tests/body-native.fixture.cjs#L60-L128)。重复布局的等价表单只提交一次，隐藏字段不同的同址表单不发请求。核对原始 POST 的成功控件和 Cookie、303 后的实际 GET、子 Frame 的附件及弹窗返回的 JSON。对照服务端请求次数和 CLI 回读的正文、版本与文件字节。另由 `Library::download_body` 读取同一次传输的当前响应和重定向，检查同 URL 新文档、重复输出和新建具名子 Frame 内的内联 PDF。实测主文档 302 和原生表单 303 后下一跳的等待时间。用流式 GET 的 429、原生子 Frame 的 503 依次限制下一次请求，核对两种传输共享冷却。调试包只扣留动作已派发的页面回执，按实际导航和下载证据结算。冲突表单保留拒绝回执，无需等候不会发出的请求。网络请求到达后，在交接位置放入第三方文件，检查原件关联失败且原文件不变。
- `body_native::in_progress` 在已收到部分字节时尝试结束任务和关闭页面，再分别经 CLI 取消、确认清理会话、终止执行服务、确认退出和强制结束宿主。核对服务器侧断开、一次性 POST 次数、文献库终态、已收进度和清理结果。实测取消时 CEF 可先将原生项的字节数归零，后报告网络失败。完成时也可能先收到网络成功，再创建原生项。按两个终态和实际文件核对。
- 对照完整传输、单个严格子范围 206、声明长度大于实收长度的 POST。实测截断后，若等待下一轮检查才取消，CEF 可能在同一下载项上另发 GET。收到网络失败就取消原生项，核实该环回样本只收到一次 POST，正常 303 的 GET 仍可完成。用调试包在原生项正常完成后暂缓交接，再由 CLI 取消，检查原件仍成功关联。这里只能证明所测故障条件下的实收次数。

## 原生弹窗

`popup` 脚本运行 Core 的 `native_popup` 和 `cancel_during_popup_creation` 两项忽略样本。后台另在普通页用 CEF 点击新标签链接和脚本开窗按钮，核对选页、关闭后返回、请求次数及无手势开窗被拒绝。`prepare` 在空闲服务页检查容量不足和释放后再打开新页时的原服务状态。

- 在任务页的当前 Document 上提交 `TaskAction::OpenPopup`。脚本作为异步函数体执行，需要延迟触发时在函数内显式等待。一次操作只接收一个原生弹窗。只有这个动作提供短暂的用户手势，普通 `Evaluate` 保持原有权限。通过 `PageResult.popup` 取得创建的页面标识，通过 `task_pages` 核对其来源、地址和当前 Document。页面创建后可能继续导航或自行关闭。
- 检查原生 `window.open`、链接默认的 `noopener`、先开空白页再跳转、子 Frame 表单 POST 和 303 重定向。核对实际发起 Frame、操作编号、请求次数、表单正文和 Cookie。检查弹窗及其子 Frame 均无 Tauri API，原生层丢弃两者的 IPC 消息。核实 Helper 沙箱、后台弹窗与用户页的选择及焦点。切回用户页并等所有弹窗创建完成后，再让原页报告正文可见和绘制状态。核对 `popup.png` 中的 Reading 标签、Research notes 正文及后台页签。
- 让测试包暂缓取消文件选择回调，触发 [CEF 的真实创建中止路径](https://github.com/chromiumembedded/cef/blob/14c5a08/libcef/browser/browser_info_manager.cc#L239-L260)，不打开系统选择器或读取文件。检查 OnBeforePopupAborted、调用方错误、未访问目标及原页后续操作。正常创建后单独关闭发起页，核对弹窗的原 Document 仍可操作。
- 在测试包的 OnBeforePopup 中安排任务取消，延后发起页的原生关闭，检查实际迟到的 OnAfterCreated 和两页各自的 OnBeforeClose。普通构建不注入这一时序。检查任务终态、用户页存续及宿主退出。

## 人工介入

`intervention` 脚本运行 Core 的 `intervention` 和 `intervention_races` 两个忽略样本。需要图形会话、临时 Profile 和环回 HTTP。脚本通过受信任 UI 的实际按钮与 CEF 鼠标事件完成任务流程。

编辑操作经 AppKit 向测试宿主窗口发送鼠标、⌘A、⌘C、⌘V 事件，并调用实际 Edit 菜单项。仅开启编辑样本的 `desktop-test` 进程在 CEF 启动前把 `generalPasteboard` 指向独立命名的剪贴板，不读取或恢复个人剪贴板。对照 `editing-paper.png`、`editing-entry.png`、`editing-manual.png`。环回页只报告合成文本的选择、焦点和输入是否符合预期。检查密码框不能复制内容、网页可以阻止粘贴。另在切页、接管、撤回及关闭后尝试粘贴。仅看 Chromium 是否忽略键盘事件会漏掉 AppKit 仍能向旧页面发送的菜单命令。

- 业务通过 `BrowserClient::request_intervention` 指定任务页、当前 Document、步骤和原因。另一调用方可以在同步等待期间并发使用 `wait_for_intervention`，也可以用 `interventions` 查询该任务的所有请求。撤回观察不改变任务。研究者选择处理后，GUI 或 `present_intervention` 呈现原页。对照 `intervention-pending.png`、`intervention-entry.png` 和 `intervention-popup.png`，核对两个任务独立等待、用户页焦点、隐藏重开及访问次数。两项请求都已进入等待后，在隐藏期间重新加载受信任 UI，检查新监听器能同步当前任务、请求和选页，原文献不重载。
- 点击继续或 `review_intervention` 只提出复核请求。业务读取最新快照，核实后将该快照与结论交给 `resolve_intervention`。未通过时保留等待，也可以在业务自动确认后直接通过。核对原 Document 中的随机值及同一任务继续执行的结果。人工点击创建的原生弹窗由同一请求接管，核实真实 opener 和实际点击。对照 `intervention-manual.png`、`intervention-resumed.png` 和本地请求记录，确认继续执行后人工输入失效。
- 调用方自行确定期限，用 `withdraw_intervention` 撤回请求。取消任务可用 `cancel_intervention`，再用 `wait_task_end` 核实实际结束。复核期间取消、同址 Document 被替换、人工导航、弹窗自行关闭时检查旧结果失效。呈现失败由直接调用返回，也通过请求的 `feedback` 提供给业务。该样本没有接入真实认证或机构服务。

## 服务页

`service` 使用上述 `desktop-test` 应用、隔离 HOME 与环回 HTTP。业务以 UUID 区分访问服务，自行核实目标后调用 `retain_service_page`，传入实际任务页和 Document。首次保留传 `None`，替换传先前取得的 `ServicePage`。本接口不判断 Prepare 是否成功，也不推导访问权限。

- `service_page` 检查普通目标在任务结束后仍可通过 `acquire_service_page` 借用。使用原 Document 执行操作，最后通过 `release_service_page` 请求关闭，核对 OnBeforeClose。请求关闭后、原生销毁前，查询仍可见 `closing`。
- `service_popup` 核对入口和辅助页确已关闭，弹窗原 Document 中的随机值仍可读取，目标只访问一次。占用期间其他任务不能取得、释放或替换目标。结束后替换，检查旧引用、迟到的保留决定和其他服务。
- `service_control` 通过原生鼠标事件、按钮和服务端请求检查任务占用期间的只读状态。比较 `service-held.png` 和 `service-idle.png`。任务完成或在操作间隙取消时归还使用权，之后可刷新、关闭。空闲期也跟踪实际 Document 的变化，刷新后最近一次任务操作的成功结局保持不变。
- `service_cancel` 用同网址新文档拒绝过期的保留决定。让页面脚本等待本地响应，接受取消后才放行。取消有在途操作的页面会关闭它，以免把仍有副作用的文档交给后续任务。核对迟到回执、真实关闭、任务终态及服务页消失。
- `service_restart` 检查脚本失败后服务页仍在，刷新后核实 `last_operation` 仍保留原脚本的具体错误，与当前加载错误独立。重启相同 Profile 后，合成持久 Cookie 仍可发送，服务页不会恢复。为同一服务重新保留页面，旧引用不能释放新目标。

## 页面容量

`capacity` 脚本在上述隔离的 `desktop-test` 调试包和环回 HTTP 站点上运行 Core 忽略样本 `capacity::mixed_pages`。2026-12-13 在 Apple M5、24 GiB 统一内存、macOS 27.2.1 和上文所列版本上运行。每个阶段到达后等待 200 毫秒，用 `ps` 采样宿主及直接子进程，包括受信任 UI。

| 文献页面 | 进程总数 | Renderer 数 | RSS 合计（MiB） |
| --- | ---: | ---: | ---: |
| 未打开 | 6 | 2 | 679 |
| 1 个用户页、5 个服务页 | 12 | 8 | 1391 |
| 再加入 2 个待介入任务、1 个活动任务和 1 个新任务，各用 1 页 | 16 | 12 | 1860 |
| 两个活动任务并发各开 1 个同源弹窗 | 16 | 12 | 1870 |

这组轻量页面每增加一个独立页面，进程 RSS 合计平均增加约 118 MiB。两个同源弹窗未增加渲染进程。RSS 会重复计算共享内存，采样也不代表峰值。按已实测可并行工作的规模，文献浏览器总上限取 12。用户页和服务页合计最多 6 个，给上述四项工作留出空间。使用量达到 10 后只允许新弹窗，避免普通建页占掉最后两个名额。跨站、复杂页面和其他硬件的开销可能不同。

- `new_task_page` 遇到临时竞争返回 `WouldBlock`。调用方可用 `wait_for_page_capacity` 等待最多 20 秒，随时撤回。等待只查询，不预占名额。实际建页时宿主重新核对任务与容量。若即使其他活动任务全部完成，也必须处理待介入任务或释放已有页面，立即说明原因。样本核对等待期间转为人工阻塞、撤回等待、取消任务和刚获得可用状态时取消。
- 用文件选择器触发真实创建中止，核对目标未被访问。早期在满载后切换到借用的服务页，文件选择器偶尔未进入待处理状态。现用首个任务页，在保留前确认选择器待处理才触发弹窗。测试包重复投递实际中止与创建回调，检查仍可开满两窗且各只访问一次。满额后检查人工点击与业务操作均未访问额外目标。对照 `capacity.png` 中两个介入请求和容量反馈。
- 隐藏后向真实页面的观察器注入 `Inspector.targetCrashed`，未实际使渲染进程崩溃。取消有未返回脚本的任务，放行环回响应，核对 `late` 事件、关闭中的页面、真实 OnBeforeClose 和剩余名额。取消、迟到结果和请求关闭都不能提前取得名额，原生销毁后仅能再建一页。

## 清理会话和退出浏览器

脚本单独启用 Core 的 `test-support` 来运行 `session_research`、`capacity::clear_session` 和 `capacity::session_restart`。同一临时 HOME 内，文献页使用环回 HTTP，普通 CLI 和执行服务沿用离线 IP 限制。截图保存在 `session-*.png`。

- 在两个用户页、一个服务页、待介入任务、脚本等待中的任务、等待页面容量的任务和无页面 GET 同时存在时隐藏窗口，经 AppKit 的 `terminate:` 请求退出。对照 `session-native.png` 与工具栏的 `session-preview.png`。两次选择保留现状后核对原页、请求和在途状态。核对任务短标识、待介入步骤、页面数量及 GET 站点。等待容量的观察者可以直接撤回，所以只展示宿主上次检查时容量不足的事实。用同数目的新任务替换等待者，验证旧确认失效，核对 `session-changed.png` 中的新增标记。对比受信任 UI 剩余高度和原生文献页 NSView 的实际高度，在普通窗口和最小窗口（`session-narrow.png`）检查多行提示和操作按钮的可见性。
- 确认后一并取消当前浏览器工作。检查容量等待结束、新任务和新 GET 被拒绝、原 GET 的实际取消结果及连接关闭。测试构建延后任务页关闭，在此期间放行原脚本的迟到响应。对照 `session-draining.png`、`late` 和十个浏览器各自的 `closed` 记录。清理完成后在同一实例核对任务终态、待介入列表和服务页，再打开文献页（`session-continued.png`）。
- 从工具栏确认退出（`session-quit.png`），检查已观察到的 Helper、宿主和端点都已退出或释放。用同一 Profile 重启，再在原生 GET 和服务页并存时强制结束测试宿主并重启。两次重启后均核对旧引用失效和旧页未恢复。强制结束时原 GET 的结果无法确认。实测清理后新页可读到持久 Cookie、会话 Cookie 和 localStorage，正常重启后只保留持久 Cookie 和 localStorage。两次新页的 sessionStorage 均为空。
- 使用受控 Crossref 样本与 CLI 选入一篇合成文献，阻断后续联网补全。分阶段比对同一调查的检索历史、结果、候选决定、同一 Paper 的详情和已完成 Run 的结果与日志。另一项运行跨过清理、退出、重启和强制终止，最后自行完成并核实日志。浏览器任务的终态只表示宿主已处理相应资源，科研业务仍自行结算。本样本未接入机构认证和 Prepare 成功判断。

## 完整重置文献浏览数据

`reset` 只使用隔离 HOME、测试包和环回 HTTP。关闭窗口保留原会话。清理会话、退出浏览器和完整重置都先预览影响，确认后关闭相关页面、取消相关任务并等待原生操作结束。完整重置退出宿主，待 CEF 关闭后在宿主仍持有根目录锁时核对并删除 `Chromium/Literature`。下次按需启动会创建新目录。

- 用同一站点设置持久 Cookie、会话 Cookie、localStorage 和 sessionStorage，访问可缓存资源，并完成合成的 HTTP Basic 认证。用未指定凭据的同源请求检查是否复用认证缓存。服务器只记录是否收到认证字段。清理后重新打开页面，除标签页自己的 sessionStorage 外仍能使用这些数据。普通退出后重新启动，持久 Cookie、localStorage 和可缓存资源仍在。完整重置后重新启动，所有旧值消失，原缓存资源再次到达服务器。
- 用 `session_research` 建立合成科研记录并启动无关 Run。用 `capacity::reset_profile` 在预览后加入任务页、弹窗、服务页和原生 GET。确认旧预览时必须重新核对。第二次确认后检查 GET 结局和连接关闭、新工作被拒绝、延迟原生关闭期间目录保留。按标识核对四页的 OnBeforeClose、宿主与 Helper 退出、配置与其他 Profile 保留。通过 CLI 复查 Paper、Search Session、已完成 Run 和仍活动的 Run。重启后拒绝旧任务与服务页引用。前台对照 `reset-preview.png` 和 `reset-changed.png`。
- 在预览后用另一个实体目录替换文献 Profile。检查宿主报告失败并保留替换目录。测试包跳过失败时的原生警告框，用进程退出码和目录内容核对。

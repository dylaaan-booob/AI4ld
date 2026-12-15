# 机构访问和网页检索联合验收

2026-12-14，Apple Silicon macOS，基线 [706592c](https://github.com/dylaaan-booob/AI4ld/commit/706592c8e45070a6ca5325474abe9e6347f03775)，[main CI](https://github.com/dylaaan-booob/AI4ld/actions/runs/49143035924) 已通过。[#155](https://github.com/dylaaan-booob/AI4ld/issues/155) 跟踪 [#139](https://github.com/dylaaan-booob/AI4ld/pull/139) 和 [#154](https://github.com/dylaaan-booob/AI4ld/pull/154) 的平台适用性。未下载正文。

## 公开文章

独立数据目录与文献 Profile。归档调试包允许公网，第一次验收副本关闭机构凭据读写。仓库外 Core 探针使用给定标识和修订构造空书目，以 Article::current 定位，在真实 CEF 任务页串行导航，执行原有 observe、checked 和 PDF 线索筛选。仅记录响应状态、结构、元数据日期、摘要字节数和线索数。未验证从这些站点的检索到入库写回。空结果不证明平台缺少相应内容。

| 入口及公开标识 | 此次观察 |
| --- | --- |
| [arXiv 1706.03762v1](https://arxiv.org/abs/1706.03762v1) | 200，目标版本地址一致，citation_abstract 1136 字节，citation_date 和 citation_online_date 均为 2017/06/12，保留一个 PDF 地址，覆盖为部分。 |
| [PMLR v70 guo17a](https://proceedings.mlr.press/v70/guo17a.html) | 200，article 内 div#abstract.abstract，893 字节，citation_publication_date 为 2017/07/17，两处 PDF 线索。 |
| [bioRxiv](https://www.biorxiv.org/content/10.1101/2020.01.23.917526v1) | 403，未确认版本或阻断原因。 |
| [medRxiv](https://www.medrxiv.org/content/10.1101/2020.09.09.20191205v1) | 200，版本地址一致，摘要 2385 字节。dc.date 和 citation_date 为 2020-09-10，citation_publication_date 为 2020/01/01。[原生版本记录](https://api.biorxiv.org/details/medrxiv/10.1101/2020.09.09.20191205)明确列出 version 1 的 date 为 2020-09-10。基线离线重放把 1 月 1 日选为首次公开日。修复后日期区间冲突时保留各原值并报告歧义，不以其中最早者推断首发。未保留 PDF 地址。 |
| [PubMed 31452104](https://pubmed.ncbi.nlm.nih.gov/31452104/)、[PMC3531190](https://pmc.ncbi.nlm.nih.gov/articles/PMC3531190/) | 两者均为 203，页面判空，未取得文章内容。 |
| [Europe PMC MED:31452104](https://europepmc.org/article/MED/31452104) | 200。初次可见摘要区域但没有 article 或 main，另一次读取时结构尚未出现。补查同一入口，在加载后等待 5 秒，div#abstract 中依次为 h2、hr 和 div.abstract，末项 1098 字节，导航另有 a.abstract。基线漏采。citation_publication_date 为 2019/01/01，未核实实际精度。 |
| [Nature](https://doi.org/10.1038/nsmb.1371) | 200，DOI 一致，三个 article，未取得摘要。在线日期 2008/01/20，出版月 2008/02，一条 PDF 线索。 |
| [Wiley](https://doi.org/10.1002/sim.10183) | 200，DOI 一致。article 内 div.abstract-group 下的 section.article-section__abstract 含 h3 和正文 div，单个 p 共 1269 字节。基线漏采，在线日期 2024/07/23，出版日期 2024/09/30，一条 PDF 线索。 |
| [另一个 Wiley DOI](https://doi.org/10.1002/cl2.1125) | 落在 SAGE，目标身份未确认，拒绝交付。 |
| [Elsevier 样本一](https://doi.org/10.1016/j.molcel.2009.09.013)、[样本二](https://doi.org/10.1016/j.softx.2015.06.001) | 均返回 PageUnavailable，未取得可核实的 ScienceDirect 主文档或 HTTP 状态。 |
| [IEEE Xplore](https://doi.org/10.1109/CVPR.2016.90) | 202，判空，未核实身份。 |

Wiley 和 Europe PMC 的最小结构见 [web.py](../../desktop/tests/web.py)。文章文字和标识替换为本地占位值，保留日期精度、标题和正文层级。受控站点可验证解析、独立留存和身份反例，不代表已验证其他文章、权限或 PDF 内容。

## 机构访问

北京时间。事先核对两张 PR 的验收记录和研究者确认，之前没有真实机构登录。两类入口共涉及两个产品。入口发起次数与学校收件次数分开记录。

| 时间 | 入口 | 结果 |
| --- | --- | --- |
| 09:30 | Web of Science，厦大 WAYFless，一次 | 未启用自动登录，当前文档核验失败。 |
| 09:31 | GALE，缺专用参数，CARSI 门户一次 | 主文档导航失败，未确认门户选校。 |
| 09:37 | Web of Science，厦大 WAYFless，一次 | 保持独立数据目录，恢复应用凭据功能，AI4ld 报告可用。当前文档核验失败。基线的 dispatched 只表示入口派发，学校表单提交次数不明，暂停进一步认证。 |

两次 WoS 均未确认进入数据库。未确认 hCaptcha、厦大认证、Prepare 成功、会话复用、受阻恢复及真实检索导出。不能用 GALE 的门户尝试代替 WoS 入口。后续按 [ADR 0024](../adr/0024-service-preparation-ownership.md) 复核记录后继续，不为复现故障反复登录。实际出现阻断验证时，由研究者在原页或弹窗处理，再由同一任务复核。

## 直接操作复查

2026-12-14，北京时间。使用 #158 的 `1880e41` 归档调试包，独立数据目录和文献 Profile，沿用应用的凭据功能。验收副本只改数据根目录、记录主文档阶段和响应类别，并在普通 Prepare 失败结算前临时提供原页观察机会。未改变认证选择、提交或是否成功的判定。上次任务页已关闭，以下是新观察，无法据此反推 09:30 或 09:37 的实际页面。

- 10:16，通过桌面机构访问界面为 Web of Science 点一次准备。WAYFless 发起页返回 200，经厦大身份提供方到学校登录页。原任务进入待介入，应用报告凭据已配置且可用。直接打开原页可见企业微信扫码和账号登录选项，此时没有观察到学校登录 POST，也没有 WoS 验证码。
- 在原页切到账号登录后，出现学号或工号、密码和登录按钮。只读检查确认当前地址符合学校 CAS 登录路径，产品表单识别返回 login。该结果只适用于切换后的页面。进入介入状态后，复核不会再代替用户提交密码。
- 10:19，研究者操作后观察到学校登录 POST 一次，随后跳到身份提供方，界面显示“关于身份认证与隐私的声明”。该页面的确认需由研究者决定。到达此处仍不能认定 WoS 订阅访问成功。
- 10:20，研究者确认声明后，学校身份提供方继续跳转，回到 www.webofknowledge.com。主文档返回 200，应用将其报告为 Opened。直接观察原服务页，Clarivate 明确报告机构登录请求出错，建议联系图书馆或管理员。只读核对同一主文档的可见 h1 与提示一致。未见 Core Collection 或 hCaptcha。响应成功和允许的主机名掩盖了实际错误，[wayfless 样本](../../desktop/tests/wayfless.py)重放该结构，排除误报。
- 10:22–10:23，保留错误页，在同一 Profile 的普通标签打开 CARSI 通用资源页。手动选厦门大学后直接进入资源列表，没有再次要求学校登录。学校可用资源中有唯一的 Web of Science，标有“校购”。点击卡片标题和图标未见新页。普通标签没有执行 Prepare 的资源匹配、官方详情页和 Visit 流程，不能据此判断门户能否进入数据库。按研究者要求暂停实站操作。

### 对照 Allfold 固定提交 336f47f2

[入口构造](https://github.com/dylaaan-booob/allfold/blob/336f47f2/src/allfold/application/carsi_entry.py#L55-L71)分别生成产品 WAYFless 和可选的门户预选机构地址。[门户操作](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/browser-operations.cjs#L73-L108)在启用预选时携带学校标识进入 Shibboleth，回到 wxds 后再进入目录。实站验收所用的 1880e41 保留了产品 WAYFless、[门户内选校](../../crates/ai4ld-core/src/access/prepare/institution.js)和 wxds 回跳，但[入口构造](../../crates/ai4ld-core/src/access/prepare/carsi.rs)没有对应的预选分支。预选学校与指定某个产品优先走门户是两个不同决定。

[Allfold 的认证协调](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/browser/browser-runtime.cjs#L367-L451)按文档记录已尝试的步骤，确认条款时用原表单及提交控件构造同源导航。1880e41 在单次准备内按步骤去重，识别适用条款后勾选并点击页面提交控件。此次没有取得声明页消失前的结构、识别分支或操作回执，无法判定具体卡在哪一步。未为复现重放认证。

### 12 月 14 日的迁移复核与环回验证

- Portal 入口现在用当前机构的 IdP 直达 CARSI Shibboleth，返回 wxds 后进入资源目录。若仍显示选校页，继续按名称和 IdP 匹配。AI4ld 进入 Portal 时默认预选，不另设 Allfold 的开关。截至 `0217794`，产品 WAYFless 的优先顺序保持不变。
- 在厦大 CAS 等待延迟呈现的账号入口和密码表单。切换账号页不读钥匙串，核实密码表单后才为登录读取。切换后观察当前文档。密码、已支持的必需条款和属性释放分别限制为一次，回到同一表单时交给研究者。声明沿用原文档的表单字段与提交控件，通过浏览器原生同源 POST 导航。额外验证和无法核实的表单仍需人工介入。
- 原隔离应用的本地对照页收到了三次点击，只有当前页导航到达目标。对照 [Allfold 的新页处理](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/browser/browser-runtime.cjs#L178-L199)，旧版 AI4ld 只允许有任务归属的弹窗。现在选中的普通页和空闲服务页可以在用户点击后打开独立文献页，仍受容量限制。后台脚本不能自行开窗。任务操作和人工介入继续单独核对归属。
- 另查了目录与模板参数、选校、门户筛选、资源匹配与详情、访问落点、会话失效、页面保留和按需恢复。在 `9ae2525` 发现一处限流处理差异。[Allfold 的 Visit](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/browser-operations.cjs#L441-L453) 在点击前检查门户及已知目标站点的等待期，成功后按详情页记录落点来源。AI4ld 已在详情页点击前补上这项检查。只为已核实并成功保留的服务页记录站点来源，清理会话时丢弃。环回站点分别让目标返回 429、门户返回 503，按等待期限核对实际点击次数。
- 厦大凭据变更沿用原任务的取消、原生页面关闭和结果回读机制。写入成功后结束依赖原版本的准备，未派发的队列项与已发起的请求分别报告。已进入保留阶段的操作完成结算，新调用不能加入旧版本任务。保留此前成功的服务页和不依赖该凭据的任务。
- 上述调整先使用隔离 CEF 环回和合成身份验证。前一轮声明没有自动接续的具体原因未确定。

### 12 月 14 日 11:34 起，WoS 经 Portal 登录

使用 `0217794` 的独立调试副本，沿用同一验收数据目录和文献 Profile。副本为 WoS 指定 Portal，记录主文档类别、状态码、表单动作类别，并临时保留失败现场。未改日常访问配置。

- 11:34，CLI 发起一次 Web of Science 准备。预选厦大后，应用切到账号登录并派发登录动作，观察到学校登录 POST 一次。身份提供方返回门户，资源目录和产品详情主文档均返回 200。没有记录到应用单独派发声明或属性释放操作，不能据此判定这次经过了相同的声明页。
- 11:35，经过 Clarivate 跳转到 WoS，主文档返回 200。研究者与 Agent 在原页看到 Smart Search 已选中 Web of Science Core Collection，页脚有 Xiamen University 标识。未见 hCaptcha。应用却报告“无法确认目标页面内容”，原准备以 Failed 结束。未记录当时页面分类的具体分支。延迟渲染可以在环回复现同类误判。
- 在同一 Profile 的普通文献页直接打开 Smart Search，复用已有访问，未重新登录。手动点击顶栏 Advanced Search 后显示 All Databases 的 Fielded Search。直接打开两边查询实现使用的 `/wos/woscc/advanced-search`，显示 Web of Science Core Collection、Query Builder 和 Query Preview。两次直接操作都没有提交检索。
- 对照 [Allfold 的服务落点判断](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/browser-operations.cjs#L235-L273) 与 [查询导航](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/wos-operations.cjs#L129-L161)，WoS 默认走 Portal，准备阶段不要求检索编辑器出现。查询负责进入并核实 Core Collection。调整后的自动 Prepare、实站提交、排序、多批导出及 F24 仍待实站验证。

### 12 月 14 日 11:52 起，自动准备、原生检索和导出入口

研究者关闭上一实例后授权再测一次。基于 `829aa3c`，沿用独立验收目录与文献 Profile。验收副本只调整数据根目录，增加分类观察和临时现场保留。使用提交内的默认 Portal 入口。未记录认证参数、登录内容或结果集标识。

- 11:52，发起一次准备，学校登录 POST 一次。经目录和详情页到达 WoS。连续三次观察到应用框架，之后读到页面内容。Prepare 返回 `Opened`，服务页可复用，未触发临时现场保留。Smart Search 当时显示 All Databases。
- 11:53，CLI 在原服务页发起一次 Core Collection 高级检索，原生条件为 `(TI=("Deep learning") AND PY=2015) AND IS=(0028-0836 OR 1476-4687)`，限取两条。WoS 提示机构有异常活动，要求人机验证。原任务呈现原页，由研究者处理一次。11:55 确认页面显示一条结果 Deep learning，排序 Relevance。原任务结束于 `wos_result_unconfirmed`，没有进入下载，调查中没有保存结果。未重发查询。
- 只读核对同一结果页。旧程序读到命中数 1，但没有读到排序。完整表达式在同一个结果页头内独立的 `button[data-ta="search-terms"]` 中，与计数节点分开。排序为 `button[data-ta="selectSortOption"]`，可见文字 Relevance，地址中的排序段为 `relevance`。相应的最小结构和受控反例见 [WoS 环回样本](../../desktop/tests/wos-export.html)。
- 直接打开 Export → Plain text file，页面显示每批上限 1000，默认内容为 Author, Title, Source。未更改设置或点击最终导出。在浮层打开和关闭后均能读到原查询和排序。
- 对照 [Allfold 结果页判断](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/wos-operations.cjs#L22-L39)，去掉导出前的检索式回显和排序文案比对。保留原生提交、Core Collection 结果地址、文档和计数检查。排序标识按可识别的地址格式记录，导出上限由当次控件提供。
- 尚未在实站验证修复后整次查询的自动结算、八个导出字段的设置与回读、F24、原生下载归属及连续多批导出。不为复测重复登录或触发验证。

### 12 月 14 日 12:10、12:18，后台门户与连续检索

研究者分别退出应用并授权下一次访问。两次均复用独立目录和文献 Profile，使用 `829aa3c` 的验收宿主和 `ede75e4` 的 CLI、执行服务。两次各向学校提交一次登录表单。未修改正常检索路径。

- 12:10，单独准备停在 CARSI 资源目录。呈现原页后能看到本校资源 228 条。直接取消本校筛选后目录显示 364 条，搜索 Web of Science 仅有一条校购匹配。经详情页进入 WoS，首次点击未观察到请求，之后观察到正常跳转。Smart Search 选中 All Databases，页面可确认厦门大学机构标识。这个过程没有成功保留服务页，没有启动检索。临时观察界面上的“复核中”只表示收到了复核请求，该观察分支不会恢复失败的任务。
- 12:18，直接运行一次 `search keyword --provider wos`，沿用 11:53 的检索条件。自动登录后 CARSI 资源目录主文档返回 200。尚未呈现原页时，目录只发出首次加载请求，输入框、搜索按钮和筛选框各有一个，都有布局且自身可见。`document.hidden` 为 true，整个 body 的 opacity 过渡处于 running，时间停在 0，透明度为 0。原逻辑检查祖先透明度，三个控件都被排除。
- 仅呈现同一页后，过渡结束，body 透明度变为 1，三个控件都通过检查，目录请求数未变。未手动代办后续步骤。准备结算为 `resource_uninitialized`，检索报告 `wos_service_error`，未向 WoS 提交，命中数未知，CLI 读回 0 条记录。
- [后台门户样本](../../desktop/tests/portal.py)延长同类过渡的延迟，在旧版本复现相同错误。实站只在目录页确认过该现象。
- 对照 Allfold 的历史验收记录（2026-10-28，Run WoS）及[目录与详情控件判断](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/page-actions.cjs#L54-L66)。历史空白页曾出现脚本误回登录 HTML、jQuery 不可用。此次脚本正常，两种情况均可表现为 body 透明。目录和详情页按控件自身、所在面板、加载状态及实际操作结果判断，忽略 body 透明度，不依赖动画类型。后续实站结果见下节。

### 12 月 14 日 12:38、12:43，CLI 连续检索与原生导出

研究者授权使用修复版再试一次。基于 `b756797` 的独立验收包，沿用原数据目录与文献 Profile，保留脱敏的主文档分类观察。两次查询均使用 11:53 的条件。以下两次分别记入 Search 历史，未选入文献。

- 12:38，从 CLI 发起 WoS 检索，自动提交一次学校登录表单，经过 Portal 目录、详情页和 WoS 主页。准备成功后自动进入 Core Collection，确认命中 1 条，排序为 relevance。Plain Text 设置已打开，CLI 报 `wos_export_controls`，读回 0 条。
- 现场默认选中 All records on page，两个区间框均禁用，但结束框的可访问说明已给出当次上限 1000。原程序读取上限时就要求控件可写。实际切换到 Records from 后两个框均启用。打开 Edit 核对四组、28 个叶子字段和当时默认选中的 10 项，取消返回原页，未手动保存或导出。[后台样本](../../desktop/tests/wos-export.html)复现同一错误。参照 [Allfold](https://github.com/dylaaan-booob/allfold/blob/336f47f2/electron/src/workflows/page-actions.cjs#L251-L270)，读上限时只要求唯一可见，选中区间后才检查可写性。
- 12:43，研究者授权再提交一次相同查询。只更新 CLI 和执行服务中的导出逻辑，复用本次服务页，没有重启宿主或重发机构登录。再次确认命中 1 条，完成八项自定义选择、保存和重新打开核对，读取上限 1000，进入第 1 至第 1 条的下载操作。结算为 `wos_download_unconfirmed`，该批取得 0 条，CLI 跨进程回读 0 条。未重新派发下载。
- 准备历史仍为 Opened，但服务页已关闭。现场没有保留页面回执、下载请求和 CEF 原生回调之间的对应证据。无法判断具体失败环节，也无法据此判定 F24 失效。完整 TXT 接收、解析、候选回读以及连续多批仍待实站验证。

### 12 月 14 日 13:22、13:29，同一版本从 CLI 发起的两次检索

两次均由研究者退出上一实例后分别授权。使用 `992d941` 的同一套 CLI、执行服务和桌面验收包，沿用独立数据目录与文献 Profile。验收包调整了数据根目录，增加脱敏的导航和原生下载阶段记录。两次都从 `search keyword --provider wos` 发起，使用 11:53 的条件，限取两条。每次学校登录表单各提交一次，经 Portal 目录和产品详情页进入 WoS，Core Collection 都命中一条。

- 13:22，首次打开 Plain Text 设置时，Record Content 只有四个基础选项，缺少 Custom selection。任务以 `wos_export_controls` 结束，未派发下载，CLI 读回零条。呈现同一页、选择 Records from 和重开下拉菜单均未补出该项。取消设置后，在同一结果页重新打开 Plain Text，出现 Custom selection (10) 和 Edit。没有再次提交检索或导出。无法确定首次缺项的原因。
- 13:29，未改代码，重新从 CLI 发起相同检索。这次未复现缺项，无需人工介入或重开设置。任务完成八个字段的选择、保存和回读，读取当次上限 1000，导出第 1 至第 1 条。宿主记录一次 F24 派发成功，页面回执是 Blob 链接，主 Frame 下载事件与原生请求匹配，唯一下载完成，共 1185 字节。
- `search show` 返回 `completed`，命中、取得、有效记录和确认候选均为 1。独立 CLI 进程用 `search results` 和 `search result --abstract` 读回 LeCun、Bengio 和 Hinton 的《Deep learning》，Nature，2015 年 5 月 28 日，DOI `10.1038/nature14539`，UT `WOS:000355286600030`。两种 ISSN 均匹配，摘要与原生 AB 一致。该次查询只新增一条历史，未选入文献库。

本次确认了单批真实检索至 CLI 回读。尚未验证连续多批实站导出，单批成功也不能证明 F24 对后续批次的作用。保留 13:22 的失败记录，未增加自动重开设置的逻辑。

## 12 月 14 日，合入 #160 和 #162 后的集中验收

[49727a1](https://github.com/dylaaan-booob/AI4ld/commit/49727a1606dcf37c1d21acd2d015309f1b903f6b) 的 [main CI](https://github.com/dylaaan-booob/AI4ld/actions/runs/49239632074) 通过后，使用该提交的 `--platform-build` 归档包。Apple Silicon macOS，独立空数据目录和文献 Profile，按需开启阶段日志。下文为北京时间。只核查文章页与 PDF 线索，未点击 PDF 或下载正文。

### 16:06–16:16，公开文章与写回

未配置访问服务。通过 CLI 的 Search 精查、区间或关键词检索选入记录，等自动 API 补全结算后运行 `library web-complete`。所选记录当时已有摘要。下表中“已存在”表示网页也识别到了摘要，不能据此断言二者逐字一致。另用 `library show` 核实下述四条取得网页证据的记录均保存了与任务报告一致的 PDF 发现事实。

| 入口 | 结果 |
| --- | --- |
| [Nature](https://www.nature.com/articles/nsmb.1371) | 首次启动等待系统授权，原任务继续。200，DOI 匹配，日期含在线日 2008-01-20 和出版月 2008-02，取得稳定 PDF 地址，摘要漏采。直接操作见隐私选择层，未改变偏好。公开 HTML 中，摘要位于主 article 的 section[aria-labelledby=Abs1]，同一 article 另含推荐文章卡片。旧逻辑排除了含 article 的上层节点。 |
| [Wiley](https://doi.org/10.1002/sim.10183) | 200，任务完成，摘要已存在，在线日 2024-07-23、出版日 2024-09-30，保留文章及 PDF 地址。 |
| [bioRxiv v2](https://www.biorxiv.org/content/10.1101/2024.12.23.629519v2) | 前次样本此次在 bioRxiv 精查未得记录，改取 2025-03-21 至 03-28 cell_biology 的第二行。200，修订 v2 匹配，摘要已存在。2025-03-21 与 2025/01/01 冲突，保留原值并标歧义，未推断首发。保留带版本的文章地址，PDF 覆盖部分。 |
| [PubMed](https://pubmed.ncbi.nlm.nih.gov/22696767/) | 选取无 DOI 的 PMID。203，判空后关闭。普通标签显示检查浏览器，无需操作即进入文章，有摘要和 2012 May。随后在同一 Profile 再做一次显式补全，200，摘要已存在，仅有文章地址，网页日期解析无效。 |
| [PMC](https://pmc.ncbi.nlm.nih.gov/articles/PMC3531190/) | 普通标签可见 GenBank、摘要、2012 Nov 26 及 PDF 按钮。该条有 DOI，正式入口优先按 DOI 导航。另找无 DOI 样本时，一次检索耗尽请求时间，另一次直接公开查询返回 503。 |
| [IEEE Xplore](https://doi.org/10.1109/CVPR.2016.90) | 202，判空后关闭。普通标签自动进入文档 7780459，可见题名、摘要、PDF 按钮和加入平台的日期。后者不能当作出版日。再次显式补全时得到 200 和目标页分类，但 DOI 未核实，拒绝写回。 |
| [Elsevier](https://doi.org/10.1016/j.molcel.2009.09.013) | 先得到 200，随后换文档返回 403，任务报告 page_unavailable。普通标签最终显示 Cell 的 CAPTCHA，未处理。该页属于 Cell，不能据此判断 ScienceDirect 的可用性或是否需要机构恢复。 |

### 16:16–16:21，WoS 实站连续多批导出

同一验收实例中首次配置厦大和 Web of Science。由 CLI 发起一次后台检索，指定 Nature 两个 ISSN，限取 1,001 条。通过 CARSI Portal 预选学校。系统授权后，观测到账号切换、登录派发和一次学校登录 POST。原任务发出介入请求，呈现后继续，经目录唯一匹配及详情页到达 WoS。未记录学校介入页的具体内容。

Prepare 返回 Opened，检索接管同一服务页，提交一次。研究者在原页通过 WoS 验证，原任务自动继续。页面显示 Web of Science Core Collection。界面与 CLI 一致，`(PY=2023) AND IS=(0028-0836 OR 1476-4687)`、Relevance、3,282 条。界面共 66 页。回读 Prepare 仍是 Opened，保留页的 original_document 为 false。

- 控件上限 1,000。第 1–1,000 条和第 1,001 条分别完成配置和核实。两次均记录 F24 派发、Blob 回执、原生下载匹配及完成、导出后复核和文件交付。结果页在两批间没有换文档。此证据确认当前机制可用，不能单独证明 F24 的必要性。
- 调查内只有一次 WoS 检索。`search show` 为 completed，两批分别取得 1,000 和 1 条有效记录。`search results` 跨进程读回 1,001 行、1,001 个不同候选。抽查 1、1,000、1,001 的原始位置与 UT 分别为 WOS:001128871300003、WOS:001091881500002、WOS:001086924500004。三条的 SN 和 EI 均与范围一致。未选入这批记录。

### 16:21–16:29，公开页面的结构观察与修订验证

保持上述宿主和 Profile。独立 Core 探针只读取公开样本的结构、长度和日期等必要信息。候选修改只重建 CLI 和执行服务，等上一执行服务退出后使用。下述实站结果不包含后来在宿主内对换文档回执的调整。

- 同一任务页等待后，IEEE 由 202 变为 200，PMC 则由 200 换为另一份 200 文档。IEEE 的 DOI 在摘要区的链接中，另有移动预览与桌面摘要。Nature 的摘要标题由 aria-labelledby 指向。修订后再次通过 CLI 访问，Nature 识别摘要并保留 PDF 地址，PubMed 识别摘要及 2012 May 的月精度，IEEE 核实 DOI、识别摘要、保存平台编号 7780459 和需要重新访问页面的线索。IEEE 没有可靠出版日期或稳定 PDF 直链。
- 用原生标识在临时库中构造缺少摘要的记录，直接运行 Core 的 Web Completion，未经过 Search 选入。PMC3531190 收到 200，写回 1,227 字节摘要、2012-11-26 和 PDF 地址。Europe PMC 的 MED:31452104 首次未采到摘要，结构复查发现 div#abstract 在标题和分隔线后还有 div.section-content 和一层 div。修订后写回 1,098 字节摘要，保留平台给出的 2019/01/01，未独立核实日精度。
- [GROMACS](https://doi.org/10.1016/j.softx.2015.06.001) 的检索和选入使用正式 CLI。网页任务先收到 200，随后 403。普通标签确认经 Elsevier linkinghub 进入 ScienceDirect 的人机验证页，研究者手动通过。首次重做显式补全时两次 200 仍失败。独立观察确认宿主报告导航被替换，同一任务页最终可读文章。调整为等候原页的最终文档后，新一次显式补全核实 DOI、摘要和平台标识 S2352711015000059，保留在线日 2015-07-15、出版日 2015-09-01 及文章地址。没有稳定 PDF 直链。此次人工验证在普通标签，不是原任务内介入。

### 16:29–16:31，其他服务的 WAYFless

本轮机构访问共三个产品，串行使用同一宿主和 Profile。Wiley 首次准备因页位已满未派发。关闭已完成的普通验收页后发起一次 WAYFless，主文档 HTTP 403，停止该入口。NATURE 一次 WAYFless，主文档先后两次 200，中间出现一次 POST 和文档替换，Prepare 报主文档导航失败。两次均未见新的学校登录 POST，不能据此认定成功复用。未重放认证。

[受控 WAYFless 样本](../../desktop/tests/wayfless.py)在 200 页面加载完成前提交一次表单，旧宿主报同类导航失败。新宿主沿用已有文档替换通知，仅观察同一任务页的实际新文档。此实验不能确定 NATURE 实站失败的唯一原因。Wiley 和 NATURE 的机构访问均未验证成功。此次没有文章明确要求机构登录，真实受阻后的按需恢复仍未验证。单独的 403、人机验证或可选登录均未作为触发恢复的依据。

### 16:51–16:56，Nature 与 Wiley 的 WAYFless 落点及登录复用

按研究者确认的验收范围，#155 不再要求实站验证文章受阻后的机构恢复。此前实例已退出，使用 [873e460](https://github.com/dylaaan-booob/AI4ld/commit/873e46040f8ddc28294ddcdb0cedf6ee137e8924) 构建的新平台验收包，沿用独立目录和文献 Profile。通过正式 CLI 串行准备已有的两个服务。两者都走 WAYFless，未重新准备 WoS。

- 16:51 发起 NATURE。研究者处理 macOS 系统授权后，16:53 观测到切换账号登录、派发登录和一次厦大登录 POST。多次换文档后主文档 200，Prepare 返回 Opened。用 `access open` 打开保留的 Nature 首页，再在同一 Profile 的普通标签访问[已核对的文章](https://www.nature.com/articles/nsmb.1371)，页面明确显示厦门大学提供完整访问权限。未点击 PDF。此次证实修订版能完成该流程，无法反推此前失败的唯一原因。
- 16:54 Wiley 首次准备的首个主文档返回 403，被分类为普通页面，任务失败并关闭该页。随后在普通标签查看 [Wiley 公开首页](https://onlinelibrary.wiley.com/)，看到 Cloudflare 验证，未操作或刷新，页面自行进入首页。该观察不能证明已关闭的首个文档与公开首页相同。
- 16:56 在同一宿主重新发起一次 Wiley 准备。首个文档仍为 403，这次识别出验证页并进入待介入状态。无需手动处理，原任务在同一页继续，后续主文档返回 200，Prepare 为 Opened。用 `access open` 呈现原服务页，Wiley Online Library 页头可见厦门大学校徽。两次 Wiley 准备均未再提交厦大登录表单。

最后通过 `access status` 回读，两项均为 Prepared，服务页仍在，original_document 均为 true。以上验证了本次成功落点及机构访问复用。Wiley 首次 403 的分类差异仍有不确定性，未增加自动重试。未做文章受阻后的实站恢复。

## 材料传输与正文发现的接入依据

2026-12-15，Apple Silicon macOS。[#175](https://github.com/dylaaan-booob/AI4ld/pull/175) 合入 [5007f81](https://github.com/dylaaan-booob/AI4ld/commit/5007f81d591276573417c389c073e693fb0860de) 且 [main CI 通过](https://github.com/dylaaan-booob/AI4ld/actions/runs/49424511972)后，用该提交的配套隔离制品验收。正式 CLI 经 PMLR 和 Crossref 选入五篇 Paper。北京时间 08:06–08:13 沿用上次隔离 Profile，Nature 页面显示厦门大学提供完整访问。未发起 Prepare 或新登录，日志未见学校登录 POST。

| 实际入口 | 操作及原件字节数 |
| --- | --- |
| 正式 CLI | [Guo](https://proceedings.mlr.press/v70/guo17a.html) 指定公开 HTTPS 附件 574,190，任务 ID 经 wait、status 和 list 核对。[Koh](https://proceedings.mlr.press/v70/koh17a.html) 单独取得公开 HTTPS 文件后本地导入正文 4,815,350。 |
| 普通用户页 → CLI | [AlphaFold](https://www.nature.com/articles/s41586-021-03819-2) 的公开 Supplementary Video 1 保存到下载目录。导入前列表为空，显式导入后两个独立文件均为 4,057,322 字节，版本未知。 |
| 共享 Core → CEF 流式 GET | Guo 正文 828,420，[Nature NSMB](https://www.nature.com/articles/nsmb.1371) 998,824，AlphaFold 3,651,992。旧卷 Guo 页给出 HTTP 地址，人工核实相同主机和路径后选用 HTTPS，未验证通用升级规则。 |
| 共享 Core → 原页动作 | [Hirose](https://proceedings.mlr.press/v300/hirose26a.html) 的 HTTPS 链接以 `target="_blank"` 打开跨站弹窗，取得 530,018 字节正文。 |

退出宿主后从另一目录启动新 CLI，七份原件均可用，标识、关联和 SHA-256 与退出前一致。两次本地导入均保留源文件。共享接口由外部 Rust 探针提供已核实的出版记录和动作，经 `Article::current`、`run::submit_body`、执行服务、真实 CEF 和正式 CLI 读回。尚未接入自动发现、候选回退和晋升后换版。站点实收请求数未知。

### 原页失败及结构对照

- AlphaFold 同站链接 `<a download href="/article.pdf">PDF</a>` 在原生动作中为 0 字节、`InvalidBody`，未关联。独立提交已确认的可重复 GET 后成功。以同一基线做 CEF 环回，分别返回 attachment 和 inline。去掉 download、改用普通弹窗或弹窗经 301 跳转均取得文件，带 download 的请求均未到服务器。第二轮观察到 CanDownload 时尚无请求与响应归属证据，宿主拒绝交付。此对照只解释环回中的失败。
- Koh 旧卷 `<a href="http://publisher.example/article.pdf" target="_blank">PDF</a>` 建立弹窗，观察到两次文档请求事件，0 字节、`InvalidBody`，未关联。没有可核实的最终响应，原因未定。单独导入成功不证明该动作可用。
- NSMB 的 Supplementary Text and Figures 在普通页内联显示，未形成下载。未验证必须登录的附件、实站受阻后的机构恢复和一次性 POST 交付。

### 后续取用

按 [ADR 0029](../adr/0029-material-download-context.md) 区分可重复 GET 与依赖文档的实际动作。即使有签名或 download 属性，已确认可安全独立请求的 GET 仍优先走流式传输。解析首次非 PDF 响应时读取同一文件。依赖页面的表单（含 GET）、POST 和一次性动作在原页派发，核对请求、响应和输出，不能因失败自动重放。参见 [Allfold 传输依据](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/docs/body-downloads.md#L347-L377)及[等价表单修复](https://github.com/dylaaan-booob/allfold/commit/331e0aa8d2570b0660a5f7226df6f63857b025f1)。等价的多个提交控件可表示一个动作，字段不同则不能任选。

`BrowserClient::start_get` 只回传小响应，512 KiB 为 JSON 字节数组和元数据在 4 MiB IPC 帧内留出空间。材料文件不走此接口。Web Completion 的 `Partial` 或 `truncated` 只说明线索不完整，不能据此判定无正文。

## 2026-12-15，Wiley 机构访问与正文获取

Apple Silicon macOS，隔离文献 Profile。以下结果分别核实论文权限、入口可达性和服务准备。

- [#190](https://github.com/dylaaan-booob/AI4ld/pull/190) 合入后，未确认机构权限时，[目标论文](https://doi.org/10.1002/sim.10183) 的 R002 和 P3 均返回 403。研究者经 Wiley 官网机构入口登录后，页面显示厦门大学和 Full Access，正式 CLI 的 R002 首次请求返回 200，关联了 15 页正式版。此前正文 403 的具体原因未确认。复用已有登录状态的 Core 探针经 CARSI Portal 到达 Wiley 并确认机构标识。未验证全新会话下 CLI `--portal` 的完整登录。
- [#195](https://github.com/dylaaan-booob/AI4ld/pull/195) 合入后，正式 CLI 默认 Prepare 只派发一次 WAYFless 入口，原页六次收到带明确挑战头的 403，前两次早于介入请求。人工介入后仍未到校，按 [ADR 0024](../adr/0024-service-preparation-ownership.md#真实登录的验收边界) 取消并结算，未自动转 Portal。12 月 14 日另一次 Prepare 曾在原页自行通过验证并取得 Opened。
- 以下对照使用 `59e3698` 的隔离实验制品和各自全新的 Profile，均未实际登录。应用在普通空白标签页提交同一地址后，无人操作即到达厦大登录页，浏览历史核实了终点，无法还原逐次 HTTP 响应。前台 Prepare 分别用 `Page.navigate` 和 `load_url` 仍遇到重复挑战。另一次无人操作的前台 Prepare 约 0.48 秒即收到首次挑战，随后又收到两次，期间未请求介入。第三次挑战后由实验监控取消。首次导航长延迟和人工操作均非重复挑战的必要条件，原因待查，自动准备的可靠性未获验证。

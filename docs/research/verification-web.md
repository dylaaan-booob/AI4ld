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

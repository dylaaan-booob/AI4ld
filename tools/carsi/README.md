# 随应用提供的 CARSI 目录

在仓库根目录用 Python 3.9+ 和含 [Allfold 固定提交](https://github.com/dylaaan-booob/allfold/tree/336f47f2f9a5bafd78cd9063f9954102c80ec792) 的本地仓库重建。工具读取 Git 对象，与 Allfold 工作区状态无关。正常编译、启动和查询只读取编入 Core 的两个 JSON。

```sh
python3 tools/carsi/build.py /path/to/allfold
git diff -- crates/ai4ld-core/src/access
```

| Allfold 输入 | Git blob | 处理 |
| --- | --- | --- |
| frontend/ui/carsi-institutions.json | 7c64f8c6fefd6c17066d6051a01bf08c08973609 | [来源记录](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/frontend/ui/SOURCES.md)说明 2026-10-27 从 CARSI 公开机构信息提取。保留全部 1,028 条。 |
| src/allfold/application/carsi-catalog.sqlite | edc5e2f1e43cd3de651d93309ab7186b4f6e3695 | 按原始顺序保留 362 条，模板 180、门户 181、停止运行 1。用 production 查原表的 entry_sources、entry_note 了解入口证据。url 去除首尾空白，保留 3 条无协议地址作为 Host 证据。 |

## 复核英文名

2026-12-13 匿名获取 [CARSI 中文目录](https://www.carsi.edu.cn/SPlist.html) 和[英文目录](https://www.carsi.edu.cn/SPlist_en.html)，各 364 条。两份 SPList 以唯一、完整的 searchStr 关联，按中文 production 核对身份，英文 production 去除首尾空白后记录在 [names.csv](names.csv)。重建时用固定版 searchStr 的完整中文名分隔位置核实英文全名，保留 ASCE E-books、VIP-CSTJ 等正式名称中的连字符。7 个英文名为“无”，Oxford Law Pro 的英文栏为网址，这 8 条采用中文目录的正式名称。

359 条与基线的 searchStr 完全一致。另 3 条在脚本中明确核对以下变化，只取英文名，保留基线 production 和 url。

- 相干光量子计算云平台改名为专用量子计算云平台，网址与英文名 qbosn 一致。
- HBN中国社会科学研究数据库的 ssd.harborn.cn 变为 cssd.harborn.cn。
- 浙商大AI马克思的路径从 /chatdeepseek/ 变为 /chat/。

数据挖掘与统计分析系统（DMSAS）和启悟学习社区没有对应的基线记录，本版不收录。将两份静态页面保留原文件名放入同一目录，运行 `python3 tools/carsi/build.py /path/to/allfold --pages /path/to/pages` 可重新核对名称。新名字与维护表不一致时停止。公开页面会变动，本次原始响应的 SHA-256 为

```text
86cb791b3e67b294f22f4f22b106c0fc75e78836a11c87a2886fc71af08f10dd  SPlist.html
da494ef001455afbbfa4ce45b8554de9e362b0c3939c760102f74a25fa6b71d7  SPlist_en.html
```

## 出处与许可

Allfold copyright © 2026 Adrian Gao。[上游声明](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/docs/third-party.md)将 Allfold 自有代码列为 AGPL-3.0-only，附[许可证原文](LICENSE-Allfold.txt)。本次复用上表列出的数据，2026-12-13 按本页记录投影产品字段并补全名称。保留原有权利和声明。CARSI 公共目录和第三方产品信息未查到独立的开放数据许可，不能由代码许可推定其再分发授权。对外分发前另行核实。未打包 CARSI 的页面、脚本或商标图形。

2026-12-13 按同一提交的 [carsi_entry.py](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/application/carsi_entry.py)、[入口样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_carsi_entries.py) 和 [serviceLanding](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/workflows/browser-operations.cjs#L235-L249) 的规则，在 Rust Core 中实现模板编码和目标页识别。使用 AI4ld 的实际主文档和任务归属核实结果，未引入 Electron 运行时。

2026-12-13 参考同一提交的 [browser-operations.cjs](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/workflows/browser-operations.cjs) 和 [page-actions.cjs](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/electron/src/workflows/page-actions.cjs)，在 Core 的 `access/prepare` 下适配机构选择、资源响应识别和访问控件。保留 Allfold 原作者和许可声明。原文件中页面操作注明 AGPLv3-or-later，许可证见上文。页面行为按 AI4ld 的任务、主文档、弹窗身份和原生请求观察方式调整，测试使用独立环回页面。

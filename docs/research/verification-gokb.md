# 期刊访问途径发现的外部证据

## 接口和来源

按 [Allfold 固定版的 GOKB 契约](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/docs/gokb-api.md)、[查询](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/providers/gokb.py)、[匹配规则](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/src/allfold/application/journal_resolver.py)和[受控样本](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/tests/test_resource_resolver.py)在 Rust 中实现。Allfold copyright © 2026 Adrian Gao，[AGPL-3.0-only 及目录来源](../../tools/carsi/README.md#出处与许可)。平台名与目录中的完整 `product_name` 或 `production` 比较。保留无协议目录地址的 Host 证据，不能将它直接用于导航。对同一产品存在 Host 冲突时禁止可靠建议。

[GOKB find 接口](https://github.com/openlibraryenvironment/gokb/blob/ed459e44eaef207cc79502fc15855b32ecf980f9/server/grails-app/services/com/k_int/ESSearchService.groovy#L1080-L1227)每页按 UUID 升序取 100 条，完整窗口 10,000 条。执行服务串行发出请求，本地间隔至少一秒，整个查询最多 60 秒。请求范围和冷却机制见[验收样本](../agents/samples/browser.md#期刊访问途径发现)。

## 公开匿名联网

2026-12-13 在 Apple Silicon macOS 使用临时 HOME 和空白配置，通过 `ai4ld access discover --issn 0028-0836` 访问 `https://gokb.org/gokb/api/find`。使用当前网络，未指定代理或地址族，无登录或访问密钥，未取得服务端额度信息。以下检查串行开展。

- 本地临时提交的隔离归档 `12087d228cf3d0d68435b3d71c551c574f6f6282` 的 `online_gokb_nature_journal_platforms` 已取得 CLI 结果。测试要求刊名恰好为 Nature，断言失败。Cargo 退出 101，归档脚本退出 1。
- 同一号码在工作树 CLI 上复查，CLI SHA-256 为 `2383736dc39d670f508a8078fc712772e82d6bdd17c77d1b6935a6c9764dd405`。退出 0。期刊名为 `Nature <London>`，UUID 为 `a4e79a6a-a6fc-413a-971f-13fc598eef7e`。取得 23 条 Current TIPP 和 5 个平台。例如 TIPP `14d52de8-f80f-4b1f-95c3-4fc40f795f5d` 将该刊关联到 Nature-Journals (SLUB-Kollektion) 和 `nature.com`。CARSI 候选为 EBSCO 和 NATURE，`status=ambiguous`，无预选。联网断言改按期刊 UUID 和号码核验。
- 使用修订后的断言单独复测同一号码。工作树代码对应本地临时提交 `0ec72e26a7359da6631c6a1d07c0c2ab8adfaae2` 的 `crates/`。按 `scripts/test_env.py` 隔离配置，运行 `cargo test --offline --locked -p ai4ld-cli --test gokb -- --ignored --exact online_gokb_nature_journal_platforms`，Cargo 离线解析依赖，样本允许联网。1 项通过，退出 0。已核对期刊 UUID、号码、存在 Current TIPP、平台 Host、NATURE 候选及没有浏览器端点。

本次公开查询只查 GOKB。没有访问 CARSI、机构或出版平台，也未核实订阅、登录或全文权限。多页、损坏响应、并发取消和其他异常由受控样本核实。

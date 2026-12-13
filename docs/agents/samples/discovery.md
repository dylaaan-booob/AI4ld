# 词汇检索与 OpenAlex 聚合

[隔离、选例与联网条件](../cli-review.md)

## OpenAlex 词汇检索验收

```sh
scripts/review-cli "$sha" --case concept::concept_guide_namespace_validation_and_background_cancellation \
  --case concept::concept_synchronous_failures_share_the_openalex_cooldown_and_keep_history \
  --case concept::offline_concept_terms_and_work_evidence_survive_reopen_but_not_session_deletion
```

用预置冷却验证真实 IPC 取消及同步失败的 `service_limit`。用受控传输查 Topic，再按选定标识查 Works，跨目录复查两条历史和各自证据，删除调查后拒绝迟到结果。

联网用例 `concept::online_openalex_concept_keywords_and_topics` 匿名访问 OpenAlex，用 `machine translat` 和 `natural lang` 查建议，按返回的 URI 核对 `machine-translation` 和 `T10181` 的详情、别名、层级和相互关联。建议顺序、词表和关联可能变化。

另用 `scripts/test-offline -p ai4ld-core --lib concept_tests` 核对访问路径、身份冲突、[详情未命中](https://help.openalex.org/api/errors/)、不完整响应、敏感请求头、重试与共享请求的独立取消。

## MeSH 描述词验收

```sh
scripts/review-cli "$sha" --case mesh::mesh_guide_validation_and_ipc_cancellation \
  --case mesh::mesh_synchronous_cooling_is_reported_and_keeps_history_without_credentials \
  --case mesh::offline_mesh_and_pubmed_have_distinct_history_and_reject_late_results_after_deletion
```

真实 CLI 检查帮助、命名空间、IPC 取消及预置冷却的 `service_limit`。受控传输分别提供 Software 描述词和 PubMed 期刊检索，跨目录复查原表达式、文献标引和词项，删除调查后拒收迟到结果。

联网用例 `mesh::online_mesh_asthma_descriptor_and_direct_children` 匿名访问 [NLM MeSH RDF](https://id.nlm.nih.gov/mesh/)，按 Asthma 前缀取两项，按返回的 D001249 URI 查证同义词、限定词、概念范围说明和直接下位词。上游词表及顺序可能变化。

执行 `scripts/test-offline -p ai4ld-core --lib mesh_tests` 另查受控地址、节奏、身份冲突、附加响应不完整、单订阅取消、冷却恢复及 PubMed 隔离。访问限制和历史数据的适用范围见 [MeSH 使用说明](../../cli/README.md#查找-mesh-描述词)。

## LCSH 规范主题词验收

```sh
scripts/review-cli "$sha" --case lcsh::lcsh_guide_validation_and_ipc_cancellation \
  --case lcsh::lcsh_synchronous_cooling_reports_service_limit_with_unreadable_credentials \
  --case lcsh::offline_lcsh_reopens_terms_and_blocks_late_evidence_after_session_deletion
```

真实 CLI 检查帮助、原生编号和命名空间，用预置冷却验证 IPC 取消和无凭据时的 `service_limit`。受控 JSON-LD 写入后跨目录回读查询、规范标目与变体，删除调查后拒绝迟到结果。

联网用例 `lcsh::online_lcsh_artificial_intelligence_heading_and_relations` 匿名访问 [Linked Data Service](https://id.loc.gov/views/pages/swagger-api-docs/)，按 `Artificial intelligence` 取前两条建议，再用首条的 URI 查证 `sh85008180`、变体、上下位及相关主题。词表和顺序可能变化，直连遇到 HTTP 403 时按 `no_access` 记录，不能据此认定查无结果。

执行 `scripts/test-offline -p ai4ld-core --lib lcsh_tests` 核验集合过滤、身份与标目冲突、缺失节点和局部损坏、404、凭据隔离、单订阅取消和跨重启冷却。访问条件与数据来源见 [LCSH 使用说明](../../cli/README.md#查找-lcsh-规范主题词)。

## OpenAlex Count 验收

```sh
scripts/review-cli "$sha" --case openalex::count_guide_and_empty_journals_distinguish_no_request_from_zero_works \
  --case openalex::count_background_cancellation_keeps_the_submitted_scope_and_plan \
  --case openalex::offline_count_reopens_native_requests_and_rejects_late_results_after_deletion
```

通过预置冷却核对真实 IPC 的限流失败和后台取消，另用受控 Works 响应验证跨进程回读分项、修改默认号码后的历史与删除保护。

联网用例 `openalex::online_openalex_count_nature_works` 匿名按 Nature 两个号码查 2024 年 Works 总量，核对分项及候选，数量随服务更新。

执行 `scripts/test-offline -p ai4ld-core --lib keyword_cases::count_` 验证原生请求、跨字段拆分、互斥和重叠、超时及异常计数、访问限制、取消、预算与执行器丢失。

## OpenAlex Group 验收

```sh
scripts/review-cli "$sha" --case openalex::group_guide_validates_native_combinations_and_empty_scope_locally \
  --case openalex::group_background_cancellation_keeps_the_submitted_query_and_native_page \
  --case openalex::offline_group_reopens_partial_pages_and_rejects_late_results_after_deletion
```

预置服务冷却检查真实 IPC 的后台取消，受控 Works 分组响应验证匿名续页受限后回读参数、第一页和失败原因，以及删除调查后拒收迟到响应。

联网用例 `openalex::online_openalex_group_nature_year_type_and_full_distribution` 匿名查 2024 年 Nature（0028-0836），按年份和类型分组后另发类型全分布查询。样本随上游更新。匿名预算不足时记录实际限制。

运行 `scripts/test-offline -p ai4ld-core --lib keyword_cases::group_` 核对原生排序和未知值、逐层限量、重叠与互斥、局部第一遗漏全局第一、重复键和游标停滞、计数变化、取消及预算耗尽。

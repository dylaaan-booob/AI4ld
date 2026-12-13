# 出版来源、名录与期刊范围

[隔离、选例与联网条件](../cli-review.md)

## 来源名录验收

```sh
scripts/review-cli "$sha" --case sources::source_registry_local_status_and_removal_need_no_service \
  --case sources::source_registry_transfer_uses_its_own_cooldown_without_search_history \
  --case sources::interrupting_a_registry_update_reports_cancellation_and_preserves_the_installation \
  --case sources::source_registry_hits_keep_competing_ids_and_release_after_removal \
  --case sources::invalid_registry_is_a_local_failure_and_keeps_previous_evidence_available
```

上述用例只使用隔离 HOME。预置冷却检查真实 IPC 的 `service_limit` 与 Ctrl-C 取消，受控下载提供与正式格式相同的小型数据库，随后通过真实 CLI 跨目录核对查找、历史、损坏和移除。

小型合成分区由 `scripts/test-offline -p ai4ld-core --test registry` 通过 Python 构建和 Rust 读取，无需完整快照。固定投影已混合 ISSN 和 ISSN-L，整库复现无法还原原始号码角色。

按[名录构建说明](../../../tools/registry/README.md)准备 2026-10-14 版，设置 `OPENALEX_REGISTRY` 为重建副本的绝对路径，再执行

```sh
scripts/review-cli "$sha" --case sources::rebuilt_source_registry_cli_uses_real_aliases_numbers_and_the_recorded_snapshot
scripts/test-offline -p ai4ld-core --lib registry::installation -- --include-ignored
```

首条命令归档指定提交。如需一并检查下文的整库补全及更新，改用 `scripts/review-cli "$sha" --registry`。第二条在工作区检查 Core 安装。要在工作区同时运行两项 Core 和三项 CLI 整库验证，见[隔离复现](../../../tools/registry/README.md#隔离复现)。

整库通过受控传输安装。CLI 核对 Nature、中文别名、无号期刊、会议、共享号码和名录未命中后的在线受限结果。Core 另用只改版次的临时副本模拟前版，检查并发读取、错误清单与制品、重试、取消、替换和移除。未访问正式托管服务。

## 出版来源验收

```sh
scripts/review-cli "$sha" --case sources::source_lookup_validates_locally_and_cancels_its_scheduled_search \
  --case sources::standalone_source_failures_use_the_openalex_cooldown_without_new_history \
  --case sources::offline_source_lookup_reopens_history_and_excludes_late_responses
```

真实 IPC 通过预置 OpenAlex 冷却验证取消、独立查询失败及关联调查的失败结算。受控 Search 按名称、Source ID 和号码取得 Nature，跨进程回读、复查本机身份，删除调查后拒收迟到结果。

联网用例 `sources::online_openalex_source_nature_and_shared_issn` 使用匿名公开接口，按 ID 和名称查 Nature，按 1476-4687 查证并保存，再查 2698-6752。公开接口返回数量会随时间变化，单条结果只代表本次观察。

`scripts/test-offline -p ai4ld-core --lib -- ::sources:: identical_source_lookups` 使用受控传输。共享号码的样本取自 [Allfold 固定提交](https://github.com/dylaaan-booob/allfold/tree/336f47f2f9a5bafd78cd9063f9954102c80ec792/resources) 中的 OpenAlex CC0 来源数据。2026-10-14 的投影同时包含 S7407053284 和 S7407061930。测试先返回两条再只返回后一条，核对限量下的竞争身份、历史和重启回读。另验标识冲突、同名异源、旧名、无号条目、不完整响应、认证头和共享请求中的独立取消。

## 按出版来源查阅文献库

```sh
scripts/review-cli "$sha" --case sources::source_preferences_are_discoverable_without_a_session_or_network \
  --case sources::library_counts_a_multi_number_journal_once_per_current_paper \
  --case sources::library_lists_shared_number_owners_separately_and_leaves_the_number_alone_unresolved \
  --case library_promotes_the_current_source_without_borrowing_any_preprint_platform \
  --case unreadable_preferences_leave_library_sources_visible_with_a_diagnostic
```

以上离线用例以受控 OpenAlex Work 和真实 Library 建立数据，用隔离 CLI 跨目录复查当前书目计数、按来源列举、逐条记录的关注和号码、配置损坏时的诊断。涵盖 Nature 的不同载体、共享 2698-6752 的两个来源与仅有号码的未决记录、按文献关注和取消后的历史、三种原生预印本平台及晋升。另用 `scripts/test-offline -p ai4ld-core --lib -- verification_reuses_the_publisher_uuid a_newly_verified_competitor_blocks` 核对删除调查后的 PMLR 会议位置，以及发现竞争来源后原归属转为未决。

## 出版来源补全验收

```sh
scripts/review-cli "$sha" --case sources::source_completion_reopens_known_proofs_and_refreshes_only_the_selected_number
```

此例用受控来源查证和 Crossref 记录建立调查，再通过真实 CLI 选入。用 IPC 验证自动查证的交付、两个号码各自的覆盖、删除调查后的跨目录回读、补缺和定向刷新。按[名录构建说明](../../../tools/registry/README.md)准备 2026-10-14 版并设置 `OPENALEX_REGISTRY` 后，还可运行

```sh
scripts/review-cli "$sha" --case sources::rebuilt_registry_completes_both_nature_numbers_via_ipc
```

第二例由受控传输安装完整制品，核对 Nature 的 0028-0836 和 1476-4687 均归 S137773608。两例都用服务冷却检查移除名录后定向刷新的 `service_limit` 和已有覆盖，不访问外部服务。运行 `scripts/test-offline -p ai4ld-core --lib -- completion::tests::source verified_positions_compete` 检查实际按号请求、空结果和不完整响应、竞争身份、类型冲突、新增号码、名录损坏、共享请求的取消和删除重收录。

## 关注期刊与默认范围验收

```sh
scripts/review-cli "$sha" --case sources::source_preferences_are_discoverable_without_a_session_or_network \
  --case sources::follow_selects_only_the_requested_numbers_of_a_verified_journal \
  --case sources::follow_requires_matching_journal_evidence_and_allows_an_id_only_when_numbers_are_absent \
  --case sources::changing_or_removing_a_journals_last_number_preserves_independent_preferences_and_evidence \
  --case sources::shared_number_keeps_each_selected_identity_after_a_concurrent_update_or_cancellation \
  --case sources::an_offline_number_survives_removing_a_later_selection_of_the_same_journal \
  --case sources::keyword_providers_use_the_selected_number_at_submission_and_accept_only_usable_overrides \
  --case sources::offline_follow_uses_verified_numbers_even_when_a_later_observation_omits_them
```

用受控来源查找提供期刊、会议、同名条目、缺号和共享号码的证据。隔离 CLI 跨目录验证帮助、按号设置、选刊、并发更新、调整和取消。OpenAlex、PubMed、Europe PMC 的真实 IPC 通过预置冷却检查默认范围、临时替换、显式空列表和非空请求的 `service_limit`。最后一例以受控 Europe PMC 查询检查请求在途时取消对 Science 的关注，核对已保存的范围和候选。

## 缺号期刊首次自动选号验收

```sh
scripts/review-cli "$sha" --case sources::id_only_follow_accepts_the_first_uncontested_numbers_and_preserves_direct_selections \
  --case sources::id_only_follow_rejects_shared_incomplete_or_conflicting_evidence_and_stops_after_first_selection \
  --case sources::registry_adds_only_uncontested_numbers_of_id_only_journals_and_keeps_their_provenance \
  --case sources::standalone_lookup_checks_the_installed_registry_for_competing_issns \
  --case sources::an_accepted_openalex_publication_position_supplies_the_journals_first_numbers \
  --case sources::newly_verified_position_on_an_existing_paper_sets_the_default_without_another_select \
  --case sources::core_admission_and_targeted_supplement_apply_verified_journal_positions \
  --case sources::a_late_source_result_respects_unfollow_and_explicit_selection_from_another_process
```

以上离线用例用受控响应和隔离 CLI 检查共享号码、类型冲突、查证不完整、已核实的出版位置、迟到结果与并发选号。另用 `scripts/test-offline -p ai4ld-core --lib source_completion_supplies` 核对按号码和 Work 补全后再次提交查询的默认范围。

按[名录构建说明](../../../tools/registry/README.md)准备 2026-10-14 版并设置 `OPENALEX_REGISTRY`，执行 `scripts/review-cli "$sha" --case sources::rebuilt_registry_update_supplies_three_providers_without_rewriting_earlier_searches`。通过受控传输将小型模拟前版升级到完整制品，核对 Nature 两个号码自动纳入后，三家期刊检索的默认、替换和空范围以及更新前的实际结果。非空查询通过预置冷却检查 IPC 与 `service_limit`，不访问外部服务。

## 期刊 Source ID 与调查接续验收

```sh
scripts/review-cli "$sha" --case openalex::journal_id_guide_and_help_describe_the_same_choice_for_each_works_query \
  --case openalex::keyword_rejects_incompatible_scopes_and_invalid_native_parameters_before_recording \
  --case sources::journal_id_scope_uses_only_followed_journals_and_survives_unfollow \
  --case sources::journal_id_scope_rechecks_conflicting_source_types_before_recording \
  --case sources::offline_journal_discovery_continues_through_terms_aggregates_and_selection
```

隔离 CLI 和 IPC 检查选项互斥、关注与来源类型、预置冷却下的 `service_limit` 及取消关注后的回读。受控 Search 在同一次调查中查找[名录快照](../../../tools/registry/README.md)里缺号的 S100000117 和 Nature，查词后按同一条件执行 Count、Group 和 Keyword。用真实 CLI 选入两篇文献，跨目录复查各次原生结果。独立名录查找和自动补全不增加历史。Nature 的题名、日期和 DOI 取自 [PMID 26017442](https://pubmed.ncbi.nlm.nih.gov/26017442/)，另一篇文献、Work ID、词项标引和统计量为测试数据。补全只验证交付和受限结算。

执行 `scripts/test-offline -p ai4ld-core --lib keyword_cases::journal_ids_` 核对主次位置、同一位置的冲突身份、期刊类型和版本、101 个 ID 的拆分顺序、跨页原始限量及与词项组合后的统计重叠。

## 来源与访问服务

```sh
scripts/test-offline -p ai4ld-cli --test access -- journal_service_needs concurrent_mapping_edits
scripts/test-offline -p ai4ld-cli --test search -- shared_number_offers a_later_verified_eissn a_native_print_electronic_pair a_later_crossref_pair conference_service_applies service_resolution_rejects
```

这些样本使用隔离 CLI、受控 OpenAlex 来源与 Work、本机 Library，核对无身份映射、共享号码、后续反证、印刷与电子刊号、先后取得的 OpenAlex 身份与 Crossref 配对、删除文献后保存的映射、ISSN-L、会议与预印本分别归属、托管副本、并发改写及删除前的关联确认。无须启动桌面或登录任何服务。桌面与 CLI 共用配置的检查见 [access 样本](browser.md)。

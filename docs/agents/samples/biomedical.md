# PubMed、Europe PMC 与 OpenCitations

[隔离、选例与联网条件](../cli-review.md)

## PubMed 精查验收

```sh
scripts/review-cli "$sha" --case pubmed::pubmed_exact_guide_and_validation_are_local \
  --case pubmed::offline_pubmed_selection_reload_and_targeted_refresh_via_ipc \
  --case access_is_application_wide_private_and_survives_concurrent_updates
```

核对帮助与参数、跨目录选入、补全交付、指定用途刷新和私有配置。预置服务冷却验证失败结算。

联网用例 `pubmed::online_pubmed_pmid_and_doi_reach_one_candidate` 匿名查询 PMID `31452104` 和 DOI `10.1007/978-1-4939-9752-7_10`，核实两次出现对应同一候选。

执行 `scripts/test-offline -p ai4ld-core --lib pubmed` 验证受控 XML 和 JSON、乱序与冲突、按证据补全、带 Key 的 POST 共享、取消与冷却恢复。真实 Key 不参与测试。

## PubMed 期刊检索验收

```sh
scripts/review-cli "$sha" --case pubmed::pubmed_keyword_guide_validation_and_empty_scopes_are_local \
  --case pubmed::offline_pubmed_keyword_scope_pages_and_selection_survive_reopen
```

核对原生参数、空范围、受控 History 批次写入后跨目录回读生效条件和缺失项、选入与 PMID 复用。预置冷却只验证真实 IPC 后台失败结算和补全交付。

联网用例 `pubmed::online_pubmed_keyword_nature_title_and_publication_date` 匿名向 NCBI 查询 2024 年 Nature（0028-0836）的 `cancer[ti]`，按 History 复核前两项，避免与其他 E-utilities 联网测试并发。

运行 `scripts/test-offline -p ai4ld-core --lib pubmed_keyword` 验证受控重叠分段、总量与父样本变化、单日超窗、响应异常、限量和取消。

## PubMed 引用与相似性验收

```sh
scripts/review-cli "$sha" --case pubmed::pubmed_elink_guide_validation_and_ipc_cancellation \
  --case offline_pubmed_elink_mixed_history_selection_and_late_efetch
```

核对参数和真实 IPC 取消。受控 ELink 与 EFetch 写入后，真实 CLI 跨目录查看关系、结果、候选，选入并复查 UUID，删除调查后拒绝迟到响应。预置冷却仅验证补全交付和失败结算。

联网用例 `pubmed::online_pubmed_elink_references`、`pubmed::online_pubmed_elink_citations`、`pubmed::online_pubmed_elink_similar` 匿名串行查询 PMID `35361970`，各取前两条非自指关系，逐条核对 EFetch。避免与其他 NCBI 联网测试并发。

运行 `scripts/test-offline -p ai4ld-core --lib pubmed_elink` 核对受控的种子、方向、重复、乱序、部分缺失、窗口风险、共享节奏和批次取消。

## Europe PMC 来源键验收

```sh
scripts/review-cli "$sha" --case europe_pmc_exact_guide_and_invalid_keys_are_local \
  --case offline_europe_pmc_select_reopen_and_crossref_reuse
```

第二例用受控 Europe PMC core 和 Crossref 记录写入两个调查，真实 CLI 跨目录选入、重启回读和复用 UUID。预置配置读取失败和服务冷却，仅验证补全交付和定向刷新失败结算。

联网用例 `europe_pmc::online_europe_pmc_med_core` 通过公开 REST 查询 `MED:31452104`，回读来源键及 PMID。服务超时或拒绝访问时记录原样本和失败原因。

另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc` 验证受控身份冲突、PPR 兄弟键、日期更正及跨来源补全。

## Europe PMC DOI 归属验收

```sh
scripts/review-cli "$sha" --case europe_pmc_exact_guide_and_invalid_keys_are_local \
  --case europe_pmc::offline_europe_pmc_doi_keeps_disputed_records_after_select
```

受控 REST 响应为同一 DOI 返回 PPR 和 MED，跨目录通过真实 CLI 回读问题、分别选入、核对原始声明和 Library。后续联网补全受阻，未验证其在线成功。

联网用例 `europe_pmc::online_europe_pmc_doi_verifies_ppr` 匿名查询 `10.26434/chemrxiv.5901226.v3`，核对 `PPR:PPR97325` 和自身 DOI。

另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc_doi` 验证跨页两种顺序、已有所有者、取消、总量变化、游标、重复与来源错配。

## 共同发表与修订级 DOI 验收

```sh
scripts/review-cli "$sha" --case publication_pair_guide_and_targeted_refresh_are_local \
  --case offline_publication_pair_select_pending_and_reverse_refresh
```

核对原生帮助与 guide。受控 Search 和 PMID EFetch 核验后，由真实 CLI 跨目录选入两篇预印本，复查共同 UUID、历史和旧 ID 改判。预置冷却仅检查定向反查的 IPC 与失败结算。

联网用例 `online_europe_pmc_chemrxiv_revision_dois_and_article` 匿名查询 Europe PMC 的 PPR36064、PPR97325 和 MED:31012313，再隔离后续补全，验证 ChemRxiv 两个实测 DOI 对应同一条预印本及正式论文。

运行 `scripts/test-offline -p ai4ld-core --lib europe_pmc` 核对受控的正反向声明、角色冲突、核验期间所有者变更、反查覆盖及预印本书目。

## PMID 和 PMCID 版本声明验收

```sh
scripts/review-cli "$sha" --case medical_version_help_distinguishes_declarations_from_reverse_discovery \
  --case europe_pmc::offline_medical_declarations_reopen_automatic_complete_and_targeted_refresh
```

两例均离线。第一例核对帮助和 Query Guide。第二例用受控 Europe PMC core 写入含正式 PMID 和 PMCID 的预印本声明，跨目录用真实 CLI 选入、等待自动补全、补缺和定向刷新。预置服务冷却核对 IPC 交付、`service_limit`、历史回读和重选，不验证线上取回。

另用 `scripts/test-offline -p ai4ld-core --lib medical_completion` 核对双向声明、晋升、覆盖、竞争身份及迟到响应。

## Europe PMC 引用验收

```sh
scripts/review-cli "$sha" --case europe_pmc::europe_pmc_citation_guide_validation_and_ipc_cancellation \
  --case europe_pmc::offline_europe_pmc_citation_disputed_candidates_and_late_response_after_deletion
```

验证帮助及本地校验、预置冷却时的真实 IPC 取消、受控端点查证后的跨目录回读、独立排除和删除调查后的迟到响应。

联网用例 `europe_pmc::online_europe_pmc_citation_checks_both_directions_and_core_records` 匿名查询 PMID `31452104` 的参考文献与 `MED:31452104` 的施引文献，各取前两行，核对原生顺序与 core 记录。样本可能随上游更新。

另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc::citations` 检查原生页码和页长、限量截断、乱序取回、重复和缺失端点、跨页 DOI 歧义、选入和未完成查证。

## Europe PMC Keyword 验收

```sh
scripts/review-cli "$sha" --case europe_pmc::europe_pmc_keyword_guide_validation_and_empty_journals_stay_local \
  --case europe_pmc::europe_pmc_keyword_background_cancellation_keeps_scope_until_session_deletion \
  --case europe_pmc::offline_europe_pmc_keyword_reloads_increment_and_blocks_late_page_after_deletion
```

用预置服务冷却检查范围替换、IPC 取消和调查删除。受控 core 写入后，跨目录选入、变更配置、补入摘要并复查原始结果和 Paper，覆盖调查删除后的迟到响应。自动补全仅检查失败结算。

联网用例 `europe_pmc::online_europe_pmc_keyword_nature_and_preprints` 通过公开 REST 在同一调查按 `TITLE:cancer` 和 2024 年首次出版日期分别查询 Nature（0028-0836）与 PPR，各取前两行。

另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc::keyword` 核对角色与修订、跨组重叠、游标、总量变化和异常页。

## OpenCitations 验收

```sh
scripts/review-cli "$sha" --case opencitations::opencitations_cli_validates_locally_and_cancels_or_deletes_inflight_searches \
  --case opencitations::offline_opencitations_reloads_relations_and_rejects_a_late_response_after_cli_deletion
```

第一例使用预置服务冷却和真实 IPC 检查参数、取消及删除。第二例由受控传输交给 Search 写入关系，以真实 CLI 回读并在第二次响应到达前删除调查。

联网用例 `online_opencitations_native_seeds_and_explicit_crossref_followup` 匿名查询 DOI `10.7717/peerj-cs.421`、PMID `33817056` 和 OMID `br/06101801781` 的两个方向，逐次取前三条，再主动向 Crossref 查证引用端点。上游顺序变化可能影响样本。

Token 请求头、共享节奏与冷却恢复由 `scripts/test-offline -p ai4ld-core --lib opencitations` 受控验证。

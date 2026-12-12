# 隔离验证 CLI

审查已提交的 CLI 时，使用审查任务指定的提交 SHA。在仓库根目录执行

```sh
scripts/review-cli "$sha"
```

脚本打印完整提交 SHA，用 Git 归档建立临时源码副本，在独立的 Cargo 输出目录中运行该提交的 CLI 测试。审查报告记录 SHA 和实际运行的用例。未提交的改动不在归档内，开发中验证本地修改用 `scripts/test-offline -p ai4ld-cli`。

## 离线执行边界

在 Apple Silicon macOS 上，首次构建或锁文件变化后，先在允许联网的环境运行 `cargo fetch --locked --target aarch64-apple-darwin` 准备依赖。CI 在离线测试前运行全目标 Clippy，已准备工作区依赖。

`scripts/test-offline --workspace` 运行锁定的工作区测试。它同时使用 Cargo 的离线解析和 macOS 的 `sandbox-exec`，禁止测试进程及其子进程向 IP 地址发起连接，包含环回 TCP。Unix socket、进程间通信和受控传输可用。缺少依赖或无法启用沙盒时命令失败。直接运行 `cargo test` 不提供进程级网络限制。

归档的默认组、离线 `--case` 和仓库外探针都使用这层限制。CLI 样本独立设置 HOME、Git 和应用目录。取消场景用短冷却维持等待，交付场景用超过执行预算的冷却核对 `service_limit`。新增访问服务时更新共享的测试冷却清单。意外的 `network` 错误不能证明预期的冷却或访问失败。

## 按需验收

一次调用只归档一次。可以在同一个临时构建目录中按给定顺序运行多组测试或多个完整用例名。

```sh
scripts/review-cli "$sha" --offline --online --stress
scripts/review-cli "$sha" --case offline_select_shares_uuid_and_completion_across_processes \
  --case online_openalex_preprint_select_and_crossref_completion
```

- 省略参数或传 `--offline` 运行默认组。Cargo 会列出忽略的用例。
- `--online` 串行运行标记为忽略且函数名以 `online_` 开头的联网用例，实际请求 OpenAlex、Crossref、OpenCitations、arXiv、PMLR、bioRxiv、medRxiv、Europe PMC、NCBI E-utilities、NLM MeSH 或美国国会图书馆 Linked Data Service。包括按 arXiv DOI 查正式版、Select 后跨来源补全及 Crossref 多拼写反查。`pmlr::online_pmlr_openalex_select_then_exact_and_refresh` 按 W7152366616 发现并选入会议论文，复查 PMLR 的 Hirose 和 Chen 文章页，再定向刷新 Hirose 文章。使用隔离 HOME 和公共访问，受服务可用性及访问条件限制。
- `--stress` 单独运行 Run ID 并发压力用例。在线和压力组均不进入默认 CI。
- `--case` 按 libtest 完整名称（含模块路径）精确运行，包括被忽略的用例。名称不存在时返回用法错误。指定联网或压力用例会实际运行它。

按输出中的提交 SHA、测试目标和名称记录结果，区分通过、失败、忽略和未被选中的用例。测试失败后仍执行后续组，最终返回非零。脚本不重试。联网失败时保留原查询与原因，明确区分原用例复测和更换样本的对照结果。若另行使用获授权的访问配置，通过隔离 HOME 中的正式配置命令从标准输入设置，避免记录含邮箱的配置回执，结束后清理临时环境。

### bioRxiv 与 medRxiv 验收

```sh
scripts/review-cli "$sha" --case rxiv_guide_configuration_and_invalid_combinations_stay_local \
  --case rxiv::offline_rxiv_interval_exact_and_promotion_keep_the_note_and_revision_history \
  --case rxiv::online_rxiv_biorxiv_interval_and_medrxiv_exact
```

前两例离线核对命令、范围配置、真实 IPC 后台结局，以及受控区间和 Exact 写入后跨进程选入、晋升、笔记和首次公开日期。删除调查后另查正式版的 Crossref 纸本及电子版号码、bioRxiv 两次修订的来源、原 UUID 和笔记。预置服务冷却验证补全交付及定向刷新失败。在线例匿名按 bioRxiv 2025-03-21 至 03-28 的 `cell_biology` 取前两行，再向 medRxiv 精查 `10.1101/2020.09.09.20191205`，核实修订和正式声明。两站共享同一主机，请串行运行。`scripts/test-offline -p ai4ld-core --lib '::rxiv'` 另核对受控分页、跨页竞争声明、修订书目、自动补全、请求共享、单订阅取消和跨重启冷却。

### arXiv 验收

```sh
scripts/review-cli "$sha" --case arxiv_exact_guide_and_local_validation_distinguish_revisions \
  --case arxiv::offline_arxiv_revision_select_refresh_and_history_across_processes \
  --case arxiv::online_arxiv_latest_select_then_verify_v1
```

前两例离线。跨目录用例由受控 Atom 写入候选，在隔离 HOME 预置服务冷却，验证真实 CLI 的选入、补全交付、指定修订刷新及失败结局。在线例通过公开 API 按裸号查 `1706.03762`，选入后再精查 `1706.03762v1`。运行期间避免并发使用 arXiv 旧版 API。限流时记录原样本和已完成步骤。执行 `scripts/test-offline -p ai4ld-core --lib arxiv` 可核对受控的修订匹配、晋升、日期更正、单连接限速及请求共享。

arXiv Keyword 可另选以下用例。

```sh
scripts/review-cli "$sha" --case arxiv_keyword_guide_and_validation_keep_native_options_separate \
  --case arxiv_source_settings_keep_native_categories_and_other_sources_independent \
  --case arxiv::arxiv_keyword_interrupt_preserves_the_background_query_until_session_deletion \
  --case arxiv::offline_arxiv_keyword_reloads_occurrences_and_blocks_a_late_page_after_cli_deletion \
  --case arxiv::online_arxiv_keyword_category_keeps_native_order_and_raw_limit
```

前四例离线核对参数、类别设置、真实 IPC 中断与删除，以及受控 Atom 写入后的跨目录回读、选入和迟到页保护。预置冷却下的自动补全验证失败结算。最后一例在隔离 HOME 后台查询 `cat:cs.LG`，按上游顺序取两条并逐条复查类别和修订。样本随上游变化。不要同时运行其他 arXiv 联网用例。分页异常、30000 条窗口、修订归并与共享节奏由 `scripts/test-offline -p ai4ld-core --lib arxiv` 的受控用例覆盖。

### PubMed 期刊检索验收

```sh
scripts/review-cli "$sha" --case pubmed::pubmed_keyword_guide_validation_and_empty_scopes_are_local \
  --case pubmed::offline_pubmed_keyword_scope_pages_and_selection_survive_reopen \
  --case pubmed::online_pubmed_keyword_nature_title_and_publication_date
```

前两例离线核对原生参数、空范围、受控 History 批次写入后跨目录回读生效条件和缺失项、选入与 PMID 复用。预置冷却只验证真实 IPC 后台失败结算和补全交付。最后一例匿名向 NCBI 查询 2024 年 Nature（0028-0836）的 `cancer[ti]`，按 History 复核前两项，避免与其他 E-utilities 联网测试并发。运行 `scripts/test-offline -p ai4ld-core --lib pubmed_keyword` 验证受控重叠分段、总量与父样本变化、单日超窗、响应异常、限量和取消。

### PubMed 引用与相似性验收

```sh
scripts/review-cli "$sha" --case pubmed::pubmed_elink_guide_validation_and_ipc_cancellation \
  --case offline_pubmed_elink_mixed_history_selection_and_late_efetch \
  --case pubmed::online_pubmed_elink_references --case pubmed::online_pubmed_elink_citations \
  --case pubmed::online_pubmed_elink_similar
```

前两例离线核对参数和真实 IPC 取消。受控 ELink 与 EFetch 写入后，真实 CLI 跨目录查看关系、结果、候选，选入并复查 UUID，删除调查后拒绝迟到响应。预置冷却仅验证补全交付和失败结算。后三例匿名串行查询 PMID `35361970`，各取前两条非自指关系，逐条核对 EFetch。避免与其他 NCBI 联网测试并发。运行 `scripts/test-offline -p ai4ld-core --lib pubmed_elink` 核对受控的种子、方向、重复、乱序、部分缺失、窗口风险、共享节奏和批次取消。

### PubMed 精查验收

```sh
scripts/review-cli "$sha" --case pubmed::pubmed_exact_guide_and_validation_are_local \
  --case pubmed::offline_pubmed_selection_reload_and_targeted_refresh_via_ipc \
  --case access_is_application_wide_private_and_survives_concurrent_updates \
  --case pubmed::online_pubmed_pmid_and_doi_reach_one_candidate
```

前三例离线核对帮助与参数、跨目录选入、补全交付、指定用途刷新和私有配置。预置服务冷却验证失败结算。最后一例匿名查询 PMID `31452104` 和 DOI `10.1007/978-1-4939-9752-7_10`，核实两次出现对应同一候选。执行 `scripts/test-offline -p ai4ld-core --lib pubmed` 验证受控 XML 和 JSON、乱序与冲突、按证据补全、带 Key 的 POST 共享、取消与冷却恢复。真实 Key 不参与测试。

### OpenCitations 验收

```sh
scripts/review-cli "$sha" --case opencitations::opencitations_cli_validates_locally_and_cancels_or_deletes_inflight_searches \
  --case opencitations::offline_opencitations_reloads_relations_and_rejects_a_late_response_after_cli_deletion \
  --case online_opencitations_native_seeds_and_explicit_crossref_followup
```

前两例离线。第一例使用预置服务冷却和真实 IPC 检查参数、取消及删除。第二例由受控传输交给 Search 写入关系，以真实 CLI 回读并在第二次响应到达前删除调查。在线例匿名查询 DOI `10.7717/peerj-cs.421`、PMID `33817056` 和 OMID `br/06101801781` 的两个方向，逐次取前三条，再主动向 Crossref 查证引用端点。上游顺序变化可能影响样本。Token 请求头、共享节奏与冷却恢复由 `scripts/test-offline -p ai4ld-core --lib opencitations` 受控验证。

## 一次性复现

把复现用例写成仓库外的 Rust 集成测试，执行 `scripts/review-cli "$sha" /绝对路径/probe.rs`。脚本仅向临时副本添加该测试，只运行这个测试文件。核对输出中预期用例的名称和结果。退出时清理副本和构建产物。

```rust
mod common;

#[test]
fn duplicate_project_preserves_the_original() {
    let s = common::Sandbox::new();
    let first = s.json(".", &["project", "create", "实验"]);
    s.failure(".", &["project", "create", "实验"], "path_already_exists");
    assert_eq!(s.json("Research/实验/main", &["context"]), first);
}
```

[Sandbox](../../crates/ai4ld-cli/tests/common/mod.rs) 为每个样本隔离 HOME 和 Git 配置，使用 Cargo 提供的当次 CLI 路径。给每一步传入样本内的工作目录。准备步骤用 `s.git`、`s.cli` 或 `s.json`，意外失败时立即停止。预期业务错误用 `s.failure` 检查诊断，其他预期退出码用 `s.expect_exit`。

工作目录检查只约束子进程的起始目录。写入文件、传入 `-C` 或指定 Git 目标时，也要让实际路径留在样本内。只运行可信的提交和用例。

### Crossref 单向修订声明验收

```sh
scripts/review-cli "$sha" --case offline_crossref_revision_preserves_note_across_sessions \
  --case online_crossref_chemrxiv_unilateral_revision
```

离线例以受控 Crossref 响应驱动 Search，跨目录和调查通过真实 CLI 检查选入、笔记、旧结果和 UUID。在线例匿名按 `10.26434/chemrxiv.5901226.v3`、`10.26434/chemrxiv.5901226.v1` 先后精查，核对 `has-version`、`asserted_by`、单一候选、书目和日期。两例均隔离选入后的联网补全，只核对交付和失败结算。执行 `cargo test --locked -p ai4ld-core --lib crossref_revisions` 可另核对两种方向与顺序、同批、历史候选、冲突和删除重收录。

### Crossref、PPR 与正式版验收

```sh
scripts/review-cli "$sha" --case offline_crossref_and_ppr_reuse_each_revision_across_processes \
  --case online_crossref_and_ppr_chemrxiv_then_article
```

离线例用受控 Search 按两种来源顺序写入两个调查，真实 CLI 跨目录选入及回读，检查原生键、两条 DOI、三个修订号、首发日期、书目和四次查证的覆盖。在线例在同一调查依次匿名精查 Crossref 的 `10.26434/chemrxiv.5901226.v3`、`10.26434/chemrxiv.5901226.v1` 和 Europe PMC 的 PPR36064、PPR97325、MED:31012313，核对共同候选、选入后的正式版和修订依据。两例均限制选入后的联网补全，只验证交付和失败结算。另用 `cargo test --locked -p ai4ld-core --lib crossref_revisions` 检验晋升前后取得修订声明、独立预印本、竞争编号及角色、日期更正和历史笔记。

### Crossref 修订补全验收

```sh
scripts/review-cli "$sha" --case offline_crossref_revision_completion_tracks_the_unbound_target_and_retry \
  --case online_crossref_chemrxiv_revision_completion_and_promotion
```

离线例预置访问失败，检查真实 IPC 自动补查和定向刷新结局、未绑定 DOI、笔记与历史。在线例匿名精查并选入 `10.26434/chemrxiv.5901226.v3`。实际样本中，正式版 `10.1021/acsinfecdis.9b00099` 指向 v3 和 v2，二者各自指向 v1。检查自动补查三项目标、同一 UUID 下的三次修订及晋升，再单独刷新 v1。预置 OpenAlex、NCBI 和 Europe PMC 冷却，自动补全整体为 `partial`，单独核对 Crossref 各项目标。上游登记变化可能影响样本。

执行 `cargo test --locked -p ai4ld-core --lib -- crossref_revisions::completion library::completion` 核对受控补全、增量与覆盖、循环、角色和编号冲突、取消、并发重收录以及正式 DOI 多拼写反查。

### arXiv 与 PMLR 会议关系验收

```sh
scripts/review-cli "$sha" --case pmlr_guide_help_and_invalid_targets_are_local \
  --case offline_pmlr_arxiv_selection_rechecks_owners_and_preserves_history \
  --case online_pmlr_arxiv_hirose_exact_pair_and_proof
```

离线用例由受控 Atom 与 HTML 驱动 Search 和卷核验，跨目录调用真实 Select 和回读命令。另一路在核验前预置 PMLR 服务冷却，通过 IPC 检查卷不可查时的独立收录和未决回执。在线用例分别查询 `pmlr-v300-hirose26a` 和 `2604.07191`，同批选入时按需请求完整官方卷。避免同时访问 arXiv 旧版 API。受控对照用 `scripts/test-offline -p ai4ld-core --lib pmlr` 及 `scripts/test-offline -p ai4ld-core --test pmlr`。

### Europe PMC 来源键验收

```sh
scripts/review-cli "$sha" --case europe_pmc_exact_guide_and_invalid_keys_are_local \
  --case offline_europe_pmc_select_reopen_and_crossref_reuse \
  --case europe_pmc::online_europe_pmc_med_core
```

前两例离线。第二例用受控 Europe PMC core 和 Crossref 记录写入两个调查，真实 CLI 跨目录选入、重启回读和复用 UUID。预置配置读取失败和服务冷却，仅验证补全交付和定向刷新失败结算。第三例通过公开 REST 查询 `MED:31452104`，回读来源键及 PMID。服务超时或拒绝访问时记录原样本和失败原因。另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc` 验证受控身份冲突、PPR 兄弟键、日期更正及跨来源补全。

### Europe PMC DOI 归属验收

```sh
scripts/review-cli "$sha" --case europe_pmc_exact_guide_and_invalid_keys_are_local \
  --case europe_pmc::offline_europe_pmc_doi_keeps_disputed_records_after_select \
  --case europe_pmc::online_europe_pmc_doi_verifies_ppr
```

前两例离线。受控 REST 响应为同一 DOI 返回 PPR 和 MED，跨目录通过真实 CLI 回读问题、分别选入、核对原始声明和 Library。后续联网补全受阻，未验证其在线成功。第三例匿名查询 `10.26434/chemrxiv.5901226.v3`，核对 `PPR:PPR97325` 和自身 DOI。另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc_doi` 验证跨页两种顺序、已有所有者、取消、总量变化、游标、重复与来源错配。

### 共同发表与修订级 DOI 验收

```sh
scripts/review-cli "$sha" --case publication_pair_guide_and_targeted_refresh_are_local \
  --case offline_publication_pair_select_pending_and_reverse_refresh \
  --case online_europe_pmc_chemrxiv_revision_dois_and_article
```

离线用例核对原生帮助与 guide。受控 Search 和 PMID EFetch 核验后，由真实 CLI 跨目录选入两篇预印本，复查共同 UUID、历史和旧 ID 改判。预置冷却仅检查定向反查的 IPC 与失败结算。在线用例匿名查询 Europe PMC 的 PPR36064、PPR97325 和 MED:31012313，再隔离后续补全，验证 ChemRxiv 两个实测 DOI 对应同一条预印本及正式论文。运行 `scripts/test-offline -p ai4ld-core --lib europe_pmc` 核对受控的正反向声明、角色冲突、核验期间所有者变更、反查覆盖及预印本书目。

### PMID 和 PMCID 版本声明验收

```sh
scripts/review-cli "$sha" --case medical_version_help_distinguishes_declarations_from_reverse_discovery \
  --case europe_pmc::offline_medical_declarations_reopen_automatic_complete_and_targeted_refresh
```

两例均离线。第一例核对帮助和 Query Guide。第二例用受控 Europe PMC core 写入含正式 PMID 和 PMCID 的预印本声明，跨目录用真实 CLI 选入、等待自动补全、补缺和定向刷新。预置服务冷却核对 IPC 交付、`service_limit`、历史回读和重选，不验证线上取回。另用 `scripts/test-offline -p ai4ld-core --lib medical_completion` 核对双向声明、晋升、覆盖、竞争身份及迟到响应。

### Europe PMC 引用验收

```sh
scripts/review-cli "$sha" --case europe_pmc::europe_pmc_citation_guide_validation_and_ipc_cancellation \
  --case europe_pmc::offline_europe_pmc_citation_disputed_candidates_and_late_response_after_deletion \
  --case europe_pmc::online_europe_pmc_citation_checks_both_directions_and_core_records
```

前两例离线验证帮助及本地校验、预置冷却时的真实 IPC 取消、受控端点查证后的跨目录回读、独立排除和删除调查后的迟到响应。第三例匿名查询 PMID `31452104` 的参考文献与 `MED:31452104` 的施引文献，各取前两行，核对原生顺序与 core 记录。样本可能随上游更新。另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc::citations` 检查原生页码和页长、限量截断、乱序取回、重复和缺失端点、跨页 DOI 歧义、选入和未完成查证。

### Europe PMC Keyword 验收

```sh
scripts/review-cli "$sha" --case europe_pmc::europe_pmc_keyword_guide_validation_and_empty_journals_stay_local \
  --case europe_pmc::europe_pmc_keyword_background_cancellation_keeps_scope_until_session_deletion \
  --case europe_pmc::offline_europe_pmc_keyword_reloads_increment_and_blocks_late_page_after_deletion \
  --case europe_pmc::online_europe_pmc_keyword_nature_and_preprints
```

前三例离线。用预置服务冷却检查范围替换、IPC 取消和调查删除。受控 core 写入后，跨目录选入、变更配置、补入摘要并复查原始结果和 Paper，覆盖调查删除后的迟到响应。自动补全仅检查失败结算。最后一例通过公开 REST 在同一调查按 `TITLE:cancer` 和 2024 年首次出版日期分别查询 Nature（0028-0836）与 PPR，各取前两行。另用 `scripts/test-offline -p ai4ld-core --lib europe_pmc::keyword` 核对角色与修订、跨组重叠、游标、总量变化和异常页。

### OpenAlex Count 验收

```sh
scripts/review-cli "$sha" --case openalex::count_guide_and_empty_journals_distinguish_no_request_from_zero_works \
  --case openalex::count_background_cancellation_keeps_the_submitted_scope_and_plan \
  --case openalex::offline_count_reopens_native_requests_and_rejects_late_results_after_deletion \
  --case openalex::online_openalex_count_nature_works
```

前三例离线。通过预置冷却核对真实 IPC 的限流失败和后台取消，另用受控 Works 响应验证跨进程回读分项、修改默认号码后的历史与删除保护。最后一例匿名按 Nature 两个号码查 2024 年 Works 总量，核对分项及候选，数量随服务更新。执行 `scripts/test-offline -p ai4ld-core --lib keyword_cases::count_` 验证原生请求、跨字段拆分、互斥和重叠、超时及异常计数、访问限制、取消、预算与执行器丢失。

### OpenAlex 词汇检索验收

```sh
scripts/review-cli "$sha" --case concept::concept_guide_namespace_validation_and_background_cancellation \
  --case concept::concept_synchronous_failures_share_the_openalex_cooldown_and_keep_history \
  --case concept::offline_concept_terms_and_work_evidence_survive_reopen_but_not_session_deletion \
  --case concept::online_openalex_concept_keywords_and_topics
```

前三例离线。用预置冷却验证真实 IPC 取消及同步失败的 `service_limit`。用受控传输查 Topic，再按选定标识查 Works，跨目录复查两条历史和各自证据，删除调查后拒绝迟到结果。最后一例匿名访问 OpenAlex，用 `machine translat` 和 `natural lang` 查建议，按返回的 URI 核对 `machine-translation` 和 `T10181` 的详情、别名、层级和相互关联。建议顺序、词表和关联可能变化。另用 `scripts/test-offline -p ai4ld-core --lib concept_tests` 核对访问路径、身份冲突、[详情未命中](https://help.openalex.org/api/errors/)、不完整响应、敏感请求头、重试与共享请求的独立取消。

### MeSH 描述词验收

```sh
scripts/review-cli "$sha" --case mesh::mesh_guide_validation_and_ipc_cancellation \
  --case mesh::mesh_synchronous_cooling_is_reported_and_keeps_history_without_credentials \
  --case mesh::offline_mesh_and_pubmed_have_distinct_history_and_reject_late_results_after_deletion \
  --case mesh::online_mesh_asthma_descriptor_and_direct_children
```

前三例离线。真实 CLI 检查帮助、命名空间、IPC 取消及预置冷却的 `service_limit`。受控传输分别提供 Software 描述词和 PubMed 期刊检索，跨目录复查原表达式、文献标引和词项，删除调查后拒收迟到结果。最后一例匿名访问 [NLM MeSH RDF](https://id.nlm.nih.gov/mesh/)，按 Asthma 前缀取两项，按返回的 D001249 URI 查证同义词、限定词、概念范围说明和直接下位词。上游词表及顺序可能变化。

执行 `scripts/test-offline -p ai4ld-core --lib mesh_tests` 另查受控地址、节奏、身份冲突、附加响应不完整、单订阅取消、冷却恢复及 PubMed 隔离。访问限制和历史数据的适用范围见 [MeSH 使用说明](../cli/README.md#查找-mesh-描述词)。

### LCSH 规范主题词验收

```sh
scripts/review-cli "$sha" --case lcsh::lcsh_guide_validation_and_ipc_cancellation \
  --case lcsh::lcsh_synchronous_cooling_reports_service_limit_with_unreadable_credentials \
  --case lcsh::offline_lcsh_reopens_terms_and_blocks_late_evidence_after_session_deletion \
  --case lcsh::online_lcsh_artificial_intelligence_heading_and_relations
```

前三例离线。真实 CLI 检查帮助、原生编号和命名空间，用预置冷却验证 IPC 取消和无凭据时的 `service_limit`。受控 JSON-LD 写入后跨目录回读查询、规范标目与变体，删除调查后拒绝迟到结果。最后一例匿名访问 [Linked Data Service](https://id.loc.gov/views/pages/swagger-api-docs/)，按 `Artificial intelligence` 取前两条建议，再用首条的 URI 查证 `sh85008180`、变体、上下位及相关主题。词表和顺序可能变化，直连遇到 HTTP 403 时按 `no_access` 记录，不能据此认定查无结果。

执行 `scripts/test-offline -p ai4ld-core --lib lcsh_tests` 核验集合过滤、身份与标目冲突、缺失节点和局部损坏、404、凭据隔离、单订阅取消和跨重启冷却。访问条件与数据来源见 [LCSH 使用说明](../cli/README.md#查找-lcsh-规范主题词)。

### 来源名录验收

```sh
scripts/review-cli "$sha" --case sources::source_registry_local_status_and_removal_need_no_service \
  --case sources::source_registry_transfer_uses_its_own_cooldown_without_search_history \
  --case sources::interrupting_a_registry_update_reports_cancellation_and_preserves_the_installation \
  --case sources::source_registry_hits_keep_competing_ids_and_release_after_removal \
  --case sources::invalid_registry_is_a_local_failure_and_keeps_previous_evidence_available
```

上述用例只使用隔离 HOME。预置冷却检查真实 IPC 的 `service_limit` 与 Ctrl-C 取消，受控下载提供与正式格式相同的小型数据库，随后通过真实 CLI 跨目录核对查找、历史、损坏和移除。按[名录构建说明](../../tools/registry/README.md)准备 2026-10-14 版，设置 `OPENALEX_REGISTRY` 为重建副本的绝对路径，再执行

```sh
scripts/review-cli "$sha" --case sources::rebuilt_source_registry_cli_uses_real_aliases_numbers_and_the_recorded_snapshot
scripts/test-offline -p ai4ld-core --lib registry::installation -- --include-ignored
```

首条命令归档指定提交，后者使用当前工作树。整库通过受控传输安装。CLI 核对 Nature、中文别名、无号期刊、会议、共享号码和名录未命中后的在线受限结果。Core 另用只改版次的临时副本模拟前版，检查并发读取、错误清单与制品、重试、取消、替换和移除。未访问正式托管服务。

### 出版来源验收

```sh
scripts/review-cli "$sha" --case sources::source_lookup_validates_locally_and_cancels_its_scheduled_search \
  --case sources::standalone_source_failures_use_the_openalex_cooldown_without_new_history \
  --case sources::offline_source_lookup_reopens_history_and_excludes_late_responses \
  --case sources::online_openalex_source_nature_and_shared_issn
```

前三例离线。真实 IPC 通过预置 OpenAlex 冷却验证取消、独立查询失败及关联调查的失败结算。受控 Search 按名称、Source ID 和号码取得 Nature，跨进程回读、复查本机身份，删除调查后拒收迟到结果。最后一例使用匿名公开接口，按 ID 和名称查 Nature，按 1476-4687 查证并保存，再查 2698-6752。公开接口返回数量会随时间变化，单条结果只代表本次观察。

`scripts/test-offline -p ai4ld-core --lib -- ::sources:: identical_source_lookups` 使用受控传输。共享号码的样本取自 [Allfold 固定提交](https://github.com/dylaaan-booob/allfold/tree/336f47f2f9a5bafd78cd9063f9954102c80ec792/resources) 中的 OpenAlex CC0 来源数据。2026-10-14 的投影同时包含 S7407053284 和 S7407061930。测试先返回两条再只返回后一条，核对限量下的竞争身份、历史和重启回读。另验标识冲突、同名异源、旧名、无号条目、不完整响应、认证头和共享请求中的独立取消。

### 按出版来源查阅文献库

```sh
scripts/review-cli "$sha" --case sources::source_preferences_are_discoverable_without_a_session_or_network \
  --case sources::library_counts_a_multi_number_journal_once_per_current_paper \
  --case sources::library_lists_shared_number_owners_separately_and_leaves_the_number_alone_unresolved \
  --case library_promotes_the_current_source_without_borrowing_any_preprint_platform \
  --case unreadable_preferences_leave_library_sources_visible_with_a_diagnostic
```

以上离线用例以受控 OpenAlex Work 和真实 Library 建立数据，用隔离 CLI 跨目录复查当前书目计数、按来源列举、逐条记录的关注和号码、配置损坏时的诊断。涵盖 Nature 的不同载体、共享 2698-6752 的两个来源与仅有号码的未决记录、按文献关注和取消后的历史、三种原生预印本平台及晋升。另用 `scripts/test-offline -p ai4ld-core --lib -- verification_reuses_the_publisher_uuid a_newly_verified_competitor_blocks` 核对删除调查后的 PMLR 会议位置，以及发现竞争来源后原归属转为未决。

### 出版来源补全验收

```sh
scripts/review-cli "$sha" --case sources::source_completion_reopens_known_proofs_and_refreshes_only_the_selected_number
```

此例用受控来源查证和 Crossref 记录建立调查，再通过真实 CLI 选入。用 IPC 验证自动查证的交付、两个号码各自的覆盖、删除调查后的跨目录回读、补缺和定向刷新。按[名录构建说明](../../tools/registry/README.md)准备 2026-10-14 版并设置 `OPENALEX_REGISTRY` 后，还可运行

```sh
scripts/review-cli "$sha" --case sources::rebuilt_registry_completes_both_nature_numbers_via_ipc
```

第二例由受控传输安装完整制品，核对 Nature 的 0028-0836 和 1476-4687 均归 S137773608。两例都用服务冷却检查移除名录后定向刷新的 `service_limit` 和已有覆盖，不访问外部服务。运行 `scripts/test-offline -p ai4ld-core --lib -- completion::tests::source verified_positions_compete` 检查实际按号请求、空结果和不完整响应、竞争身份、类型冲突、新增号码、名录损坏、共享请求的取消和删除重收录。

### 缺号期刊首次自动选号验收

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

按[名录构建说明](../../tools/registry/README.md)准备 2026-10-14 版并设置 `OPENALEX_REGISTRY`，执行 `scripts/review-cli "$sha" --case sources::rebuilt_registry_update_supplies_three_providers_without_rewriting_earlier_searches`。通过受控传输将小型模拟前版升级到完整制品，核对 Nature 两个号码自动纳入后，三家期刊检索的默认、替换和空范围以及更新前的实际结果。非空查询通过预置冷却检查 IPC 与 `service_limit`，不访问外部服务。

### 关注期刊与默认范围验收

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

均为离线用例。用受控来源查找提供期刊、会议、同名条目、缺号和共享号码的证据。隔离 CLI 跨目录验证帮助、按号设置、选刊、并发更新、调整和取消。OpenAlex、PubMed、Europe PMC 的真实 IPC 通过预置冷却检查默认范围、临时替换、显式空列表和非空请求的 `service_limit`。最后一例以受控 Europe PMC 查询检查请求在途时取消对 Science 的关注，核对已保存的范围和候选。

### 期刊 Source ID 与调查接续验收

```sh
scripts/review-cli "$sha" --case openalex::journal_id_guide_and_help_describe_the_same_choice_for_each_works_query \
  --case openalex::keyword_rejects_incompatible_scopes_and_invalid_native_parameters_before_recording \
  --case sources::journal_id_scope_uses_only_followed_journals_and_survives_unfollow \
  --case sources::journal_id_scope_rechecks_conflicting_source_types_before_recording \
  --case sources::offline_journal_discovery_continues_through_terms_aggregates_and_selection
```

均为离线用例。隔离 CLI 和 IPC 检查选项互斥、关注与来源类型、预置冷却下的 `service_limit` 及取消关注后的回读。受控 Search 在同一次调查中查找[名录快照](../../tools/registry/README.md)里缺号的 S100000117 和 Nature，查词后按同一条件执行 Count、Group 和 Keyword。用真实 CLI 选入两篇文献，跨目录复查各次原生结果。独立名录查找和自动补全不增加历史。Nature 的题名、日期和 DOI 取自 [PMID 26017442](https://pubmed.ncbi.nlm.nih.gov/26017442/)，另一篇文献、Work ID、词项标引和统计量为测试数据。补全只验证交付和受限结算。

执行 `scripts/test-offline -p ai4ld-core --lib keyword_cases::journal_ids_` 核对主次位置、同一位置的冲突身份、期刊类型和版本、101 个 ID 的拆分顺序、跨页原始限量及与词项组合后的统计重叠。

### OpenAlex Group 验收

```sh
scripts/review-cli "$sha" --case openalex::group_guide_validates_native_combinations_and_empty_scope_locally \
  --case openalex::group_background_cancellation_keeps_the_submitted_query_and_native_page \
  --case openalex::offline_group_reopens_partial_pages_and_rejects_late_results_after_deletion \
  --case openalex::online_openalex_group_nature_year_type_and_full_distribution
```

前三例离线。预置服务冷却检查真实 IPC 的后台取消，受控 Works 分组响应验证匿名续页受限后回读参数、第一页和失败原因，以及删除调查后拒收迟到响应。最后一例匿名查 2024 年 Nature（0028-0836），按年份和类型分组后另发类型全分布查询。样本随上游更新。匿名预算不足时记录实际限制。运行 `scripts/test-offline -p ai4ld-core --lib keyword_cases::group_` 核对原生排序和未知值、逐层限量、重叠与互斥、局部第一遗漏全局第一、重复键和游标停滞、计数变化、取消及预算耗尽。

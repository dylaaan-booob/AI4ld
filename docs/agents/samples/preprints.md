# 预印本、会议论文与修订关系

[隔离、选例与联网条件](../cli-review.md)

## bioRxiv 与 medRxiv 验收

```sh
scripts/review-cli "$sha" --case rxiv_guide_configuration_and_invalid_combinations_stay_local \
  --case rxiv::offline_rxiv_interval_exact_and_promotion_keep_the_note_and_revision_history
```

核对命令、范围配置、真实 IPC 后台结局，以及受控区间和 Exact 写入后跨进程选入、晋升、笔记和首次公开日期。删除调查后另查正式版的 Crossref 纸本及电子版号码、bioRxiv 两次修订的来源、原 UUID 和笔记。预置服务冷却验证补全交付及定向刷新失败。

联网用例 `rxiv::online_rxiv_biorxiv_interval_and_medrxiv_exact` 匿名按 bioRxiv 2025-03-21 至 03-28 的 `cell_biology` 取前两行，再向 medRxiv 精查 `10.1101/2020.09.09.20191205`，核实修订和正式声明。两站共享同一主机，请串行运行。

`scripts/test-offline -p ai4ld-core --lib '::rxiv'` 另核对受控分页、跨页竞争声明、修订书目、自动补全、请求共享、单订阅取消和跨重启冷却。

## arXiv 验收

```sh
scripts/review-cli "$sha" --case arxiv_exact_guide_and_local_validation_distinguish_revisions \
  --case arxiv::offline_arxiv_revision_select_refresh_and_history_across_processes
```

跨目录用例由受控 Atom 写入候选，在隔离 HOME 预置服务冷却，验证真实 CLI 的选入、补全交付、指定修订刷新及失败结局。

联网用例 `arxiv::online_arxiv_latest_select_then_verify_v1` 通过公开 API 按裸号查 `1706.03762`，选入后再精查 `1706.03762v1`。运行期间避免并发使用 arXiv 旧版 API。限流时记录原样本和已完成步骤。

执行 `scripts/test-offline -p ai4ld-core --lib arxiv` 可核对受控的修订匹配、晋升、日期更正、单连接限速及请求共享。

arXiv Keyword 可另选以下用例。

```sh
scripts/review-cli "$sha" --case arxiv_keyword_guide_and_validation_keep_native_options_separate \
  --case arxiv_source_settings_keep_native_categories_and_other_sources_independent \
  --case arxiv::arxiv_keyword_interrupt_preserves_the_background_query_until_session_deletion \
  --case arxiv::offline_arxiv_keyword_reloads_occurrences_and_blocks_a_late_page_after_cli_deletion
```

核对参数、类别设置、真实 IPC 中断与删除，以及受控 Atom 写入后的跨目录回读、选入和迟到页保护。预置冷却下的自动补全验证失败结算。

联网用例 `arxiv::online_arxiv_keyword_category_keeps_native_order_and_raw_limit` 在隔离 HOME 后台查询 `cat:cs.LG`，按上游顺序取两条并逐条复查类别和修订。样本随上游变化。不要同时运行其他 arXiv 联网用例。

分页异常、30000 条窗口、修订归并与共享节奏由 `scripts/test-offline -p ai4ld-core --lib arxiv` 的受控用例覆盖。

## arXiv 与 PMLR 会议关系验收

```sh
scripts/review-cli "$sha" --case pmlr_guide_help_and_invalid_targets_are_local \
  --case offline_pmlr_arxiv_selection_rechecks_owners_and_preserves_history
```

由受控 Atom 与 HTML 驱动 Search 和卷核验，跨目录调用真实 Select 和回读命令。另一路在核验前预置 PMLR 服务冷却，通过 IPC 检查卷不可查时的独立收录和未决回执。

联网用例 `online_pmlr_arxiv_hirose_exact_pair_and_proof` 分别查询 `pmlr-v300-hirose26a` 和 `2604.07191`，同批选入时按需请求完整官方卷。避免同时访问 arXiv 旧版 API。

联网用例 `pmlr::online_pmlr_openalex_select_then_exact_and_refresh` 按 OpenAlex W7152366616 发现并选入会议论文，复查 PMLR 的 Hirose 和 Chen 文章页，再定向刷新 Hirose 文章。

受控对照用 `scripts/test-offline -p ai4ld-core --lib pmlr` 及 `scripts/test-offline -p ai4ld-core --test pmlr`。

## Crossref 单向修订声明验收

```sh
scripts/review-cli "$sha" --case offline_crossref_revision_preserves_note_across_sessions
```

以受控 Crossref 响应驱动 Search，跨目录和调查通过真实 CLI 检查选入、笔记、旧结果和 UUID。

联网用例 `online_crossref_chemrxiv_unilateral_revision` 匿名按 `10.26434/chemrxiv.5901226.v3`、`10.26434/chemrxiv.5901226.v1` 先后精查，核对 `has-version`、`asserted_by`、单一候选、书目和日期。两例均隔离选入后的联网补全，只核对交付和失败结算。

执行 `scripts/test-offline -p ai4ld-core --lib crossref_revisions` 可另核对两种方向与顺序、同批、历史候选、冲突和删除重收录。

## Crossref、PPR 与正式版验收

```sh
scripts/review-cli "$sha" --case offline_crossref_and_ppr_reuse_each_revision_across_processes
```

用受控 Search 按两种来源顺序写入两个调查，真实 CLI 跨目录选入及回读，检查原生键、两条 DOI、三个修订号、首发日期、书目和四次查证的覆盖。

联网用例 `online_crossref_and_ppr_chemrxiv_then_article` 在同一调查依次匿名精查 Crossref 的 `10.26434/chemrxiv.5901226.v3`、`10.26434/chemrxiv.5901226.v1` 和 Europe PMC 的 PPR36064、PPR97325、MED:31012313，核对共同候选、选入后的正式版和修订依据。两例均限制选入后的联网补全，只验证交付和失败结算。

另用 `scripts/test-offline -p ai4ld-core --lib crossref_revisions` 检验晋升前后取得修订声明、独立预印本、竞争编号及角色、日期更正和历史笔记。

## Crossref 修订补全验收

```sh
scripts/review-cli "$sha" --case offline_crossref_revision_completion_tracks_the_unbound_target_and_retry
```

预置访问失败，检查真实 IPC 自动补查和定向刷新结局、未绑定 DOI、笔记与历史。

联网用例 `online_crossref_chemrxiv_revision_completion_and_promotion` 匿名精查并选入 `10.26434/chemrxiv.5901226.v3`。实际样本中，正式版 `10.1021/acsinfecdis.9b00099` 指向 v3 和 v2，二者各自指向 v1。检查自动补查三项目标、同一 UUID 下的三次修订及晋升，再单独刷新 v1。预置 OpenAlex、NCBI 和 Europe PMC 冷却，自动补全整体为 `partial`，单独核对 Crossref 各项目标。上游登记变化可能影响样本。

执行 `scripts/test-offline -p ai4ld-core --lib -- crossref_revisions::completion library::completion` 核对受控补全、增量与覆盖、循环、角色和编号冲突、取消、并发重收录以及正式 DOI 多拼写反查。

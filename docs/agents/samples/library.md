# 文献库、调查与 API 补全

[隔离、选例与联网条件](../cli-review.md) · [Search](../../../crates/ai4ld-cli/tests/search.rs) · [补全](../../../crates/ai4ld-cli/tests/completion.rs)

## 身份、笔记与调查

```sh
scripts/test-offline -p ai4ld-core --test library -- --exact concurrent_admissions_share_one_doi_owner
scripts/review-cli "$sha" --case concurrent_promotion_and_note_save_preserve_both_changes \
  --case late_relation_keeps_each_paper_and_its_own_note \
  --case offline_select_shares_uuid_and_completion_across_processes
```

第一条在当前工作区核对并发收录。归档检查晋升与笔记并发写入、独立 UUID 之间迟到的声明，以及并发 Select 共用 UUID 和补全、删除后重选不继承旧笔记。删除调查与删除 Paper 分开验证。用 `scripts/test-offline -p ai4ld-core --lib deleting_a_session_withdraws` 在删除后放行迟到页，检查是否拒收。

## 本地材料导入与删除

```sh
scripts/test-offline -p ai4ld-cli --test material
scripts/test-offline -p ai4ld-core --test material --test promotion --test deletion
scripts/review-cli "$sha" --case local_body_survives_source_move_and_restart_across_projects \
  --case concurrent_imports_choose_one_body_and_retain_each_supplement \
  --case deletion_requires_new_authorization_and_preserves_foreign_files
```

[CLI 样本](../../../crates/ai4ld-cli/tests/material.rs)复用隔离 Crossref 检索结果，正式选入缺摘要的文献。检查移走源文件、跨项目与执行服务重启后的原件身份和字节，正文与附件的五字节前缀对照、多进程并发、同一文件导入不同文献、笔记独立性和删除授权。隔离 HOME 阻止启动日常桌面应用。

在同一 CLI 目标中，`background_receipt_wait_and_restart_identify_the_same_import` 查验接管、等待、重启和实际关联。`blocked_delivery`、`missing_import_receipt` 和 `executor_lost_after_acceptance` 分别阻止交付、截断真实执行服务的回执、在大文件复制时终止隔离执行器。后两例检查单次导入和未确认状态。`interrupted_wait` 和 `cancellation_before_and_after` 在 Core 真实复制回调中通过独立 CLI 观察进度、中断等待、取消并确认写入关闭与最终结果。

[Core 样本](../../../crates/ai4ld-core/tests/material.rs)在真实复制进度回调中截短源文件、换入其他输出或删除后重收录同一 DOI。用隔离目录的 macOS ACL 单独阻止临时文件清理，核对关联成功、可读路径、跨进程可查的警告及另一传输不受影响。预览后新增任务、传输中授权删除、最后一块写完才删除分别检查旧授权失效、停止及关联失败。`promotion_and_note_save_during_local_import_preserve_each_original` 在已有正文和附件时，于另一附件复制期间完成晋升和笔记编辑。

`local_body_survives_source_move_and_restart_across_projects` 同时核对手动导入正文的普通获取复用。`body_requires_the_observed_original_and_never_repairs_implicitly` 对照错误材料、过期标识、缺失、不可访问及换件。`missing_body_receipt_returns_the_accepted_reuse_by_id` 截断执行服务回执，按 ID 读回复用结果。下载、换源和结算见[真实 CEF 环回](browser.md#通过文献-profile-获取正文)。

### 公开附件下载

```sh
scripts/test-offline -p ai4ld-cli --test material download
```

[下载样本](../../../crates/ai4ld-cli/tests/material/download.rs)由正式 CLI 提交请求并跨进程核对任务、笔记和重启后实际原件。父测试单独启动 `download::download_worker`，仅为该执行服务提供受控 DNS 答案和 Unix socket 端点。每一跳仍需通过公网检查。检查端点实收 GET、Cookie 和 Referer 缺席、混合公网与私网解析遭拒以及无额外连接。`https_redirect_cannot_continue_over_http` 使用系统 OpenSSL 临时生成证书，仅该样本客户端信任它，Python TLS 端点核对降级遭拒。未访问公网，也未验证实际站点的 DNS 与网络可达性。

`cancel_stalled_replacement_without_blocking_parallel_download_or_promotion` 在传输停顿时并行下载、晋升、写笔记并取消替换。`write_and_association_failures_retire_no_existing_original` 只对测试执行服务限制文件大小，并在隔离库内注入 SQLite 更新故障。另核对跨分块 PDF、截断响应、修复与替换及临时文件清理。

`replace_only_after_complete_attachment_then_repair_by_identity` 仅改变 JSON 说明字段使响应跨过 65,536 字节，另将登录、验证线索放在长脚本和样式之后。每次拒收后核对原件身份、文件字节和关联。`large_datasets_and_appendix_with_an_optional_login_keep_all_bytes` 检查可选登录后的表格、大型 JSON 和二进制附件。`unicode_attachment_url_is_checked_after_normalization_without_a_byte_cutoff` 核对端点实收的多字节路径。

### 单件操作和 macOS 验收

`replace_a_body_at_a_fresh_path_and_reject_old_requests` 使用[可打开的单页 PDF](../../../crates/ai4ld-cli/tests/material/manuscript.pdf)核实新旧字节、过期请求及旧删除授权。`while_replacing_one_supplement_keep_it_readable_and_block_only_its_writers_until_settled` 在 Core 复制期间从另一个 CLI 进程尝试替换、移除及取消，确认仅阻止同一目标的写入。Core 的 `replacement_preserves_the_previous_original_on_copy_publication_or_association_failure` 分别在复制、发布和 SQLite 关联时注入故障，并检查同路径换件。

离线样本只对缺失、无法访问、换件及过期原件调用打开和定位。集中前台验收时，使用隔离 HOME 和该提交的 CLI，选入测试文献，导入上述 PDF。在同一条 `material list` 记录中取得三个标识，执行 [open 和 locate](../../cli/README.md#操作一份原件)。核对返回路径和字节、默认应用中实际显示的页文、Finder 所选文件与目录，留存截图。关闭本次打开的文档与 Finder 窗口，确认执行服务已退出。

要核对实际获取后的文件，可在指定提交的隔离验收副本中，仅为本次前台取证修改 [body_discovery.py](../../../desktop/tests/body_discovery.py)。在核对 `Path(replacement["path"]).read_bytes() == MANUSCRIPT` 和 `material list` 后、循环尝试错误终点前插入下列调用，运行 `scripts/review-desktop --worktree --case body_discovery`。宿主仍隐藏，默认应用和 Finder 会在前台打开。分别核对页文、文件和截图后关闭本次窗口。记录临时样本差异，日常后台样本不调用这两个操作。

```python
        for action in ("open", "locate"):
            opened = query("material", action, paper, replacement["material_id"], replacement["original_id"])
            assert opened == replacement and Path(opened["path"]).read_bytes() == MANUSCRIPT
            time.sleep(25)
```

## 执行责任与访问失败

```sh
scripts/review-cli "$sha" --case lost_receipt_uses_the_committed_owner_instead_of_replaying_the_submission \
  --case refresh_selects_provider_and_purpose_on_the_same_doi
scripts/test-offline -p ai4ld-core --lib -- exact_consumers_cancel retry_after_seconds
```

核对丢失回执时的责任归属和同一 DOI 不同用途的实际目标。按每个目标检查交付、结算和失败原因。取消时用短冷却维持等待，验证限流时用超过执行预算的冷却。不可读的私有配置可能先触发 `no_access`，公共服务仍可到达 `service_limit`。意外的 `network` 不能证明两者。正文补查的 `doi-handle`、`springer-metadata`、`ieee-metadata` 各自独立冷却。新增服务同步[冷却清单](../../../crates/ai4ld-cli/tests/common/providers.rs)。

Core 的受控对照验证共享请求中单个订阅者退出和跨重启冷却。验证 Provider 接入还要核对该服务的原生请求、回复及其在调查或补全中的去向。

## 自动补全接续网页

```sh
scripts/test-offline -p ai4ld-cli --test completion -- automatic::
scripts/test-offline -p ai4ld-cli --test search -- arxiv::offline_arxiv_revision_select_refresh_and_history_across_processes
```

[自动补全样本](../../../crates/ai4ld-cli/tests/completion/automatic.rs)由正式 CLI 跨进程提交、查询、等待和取消。对照首次选入已覆盖的 arXiv 记录、已有 v1 摘要后 Search 取得缺摘要的 v2，以及 API 有失败时的实际网页目标。用两个调查先后选入相同 DOI，阻塞文章页后再增加期刊号，核对并发访问次数、删除调查后的结算、重访和并发摘要写入。重访时从同一次采集回读摘要、在线发表日期和稳定 PDF 线索，并核对文献库中的留存。执行器失联时检查各阶段及重启后的已提交事实。

常规 `RunSandbox` 和通用联网样本在隔离 HOME 中阻止启动已安装的桌面应用。只有需要测试宿主的样本单独准备端点。两个忽略的辅助进程由父样本启动，分别提供受控 API 和文章页 IPC。它们不执行真实 CEF 或机构登录。[桌面验收](browser.md)另行核对真实渲染和页面操作。

## 按需联网

| 完整名 | 独立观察 |
| --- | --- |
| `online_crossref_single_then_batch_discovery_and_cleanup` | Crossref 单查 `10.1038/nature12373`，再与 `10.1038/nature14539` 同查，核对新增候选及删除后的历史。 |
| `online_background_crossref_can_be_read_in_another_directory` | 前一 DOI 后台提交，跨目录等待并回读。 |
| `online_concurrent_selections_and_reselection_share_only_live_paper_notes` | Crossref 查 `10.3390/su16177745` 后执行并发选入，后续补全受阻。 |
| `online_complete_then_force_a_specific_doi_refresh` | Crossref 对 `10.1038/nature12373` 补缺、再次跳过和显式刷新。 |
| `online_openalex_preprint_select_and_crossref_completion` | OpenAlex 查 `10.48550/arxiv.1102.1523`，删除调查后核对 Crossref 补全与正式 DOI 的 UUID。 |
| `online_crossref_reverse_finds_optica_preprints_with_uppercase_relation_object` | 按 `10.1364/oe.572415` 反查，核对两条预印本标识的归属，需要 Crossref 和 OpenAlex。 |

## WoS Plain Text 与选入

```sh
scripts/test-offline -p ai4ld-core --lib -- provider::wos::records::tests library::search::tests::wos_records
```

[解析样本](../../../crates/ai4ld-core/src/provider/wos/records/tests.rs)根据 [Allfold 导出观察](https://github.com/dylaaan-booob/allfold/blob/336f47f2f9a5bafd78cd9063f9954102c80ec792/docs/wos-export.md)和合成样本构造。核对 BOM、续行、闭合记录数、区间、字段状态、期刊范围和两类日期的独立精度。

[调查样本](../../../crates/ai4ld-core/src/library/search/tests/wos_records.rs)向已接管的 WoS 查询交付受控批次，再打开隔离文献库。结构损坏的批次仅贡献可辨认的闭合行数。完整批次按 `evidence.discovery.wos.position` 从 1 开始回读，`fields` 保留各标签的原值及解析状态。对比 `retrieved`、`valid`、`confirmed` 和 `distinct_candidates`。用同一 UT 报告两个 DOI、最后一行才把 UT 与 Crossref DOI 配对、所报 PMID 已归另一 Paper 等情形，核对选入、晋升、已有 UUID、笔记和筛选历史。检索期间删除并重收录相同 DOI 时，`wos_does_not_supplement_a_replacement_through_an_accession_bridge` 核对相关 UT 不得把书目写入新 UUID。单独的 Early Access 沿用[当前书目日期规则](../../cli/README.md)，事件仍为在线发表。

这些样本不经过 CARSI、CEF 或原生下载。检查下载归属和真实页面时另按[桌面验收](browser.md)执行。

# 项目、工作树与托管运行

[隔离与选例](../cli-review.md) · [CLI 集成测试](../../../crates/ai4ld-cli/tests)

## Git 与科研文件

```sh
scripts/review-cli "$sha" --case failing_hook_keeps_changes_and_reports_actual_note_state \
  --case tracked_note_deletion_is_preserved_in_index_and_worktree \
  --case failed_post_checkout_reports_the_worktree_and_actual_new_head_without_initializing
```

检查实际 Git Hook 失败后留下的内容、接入时已删除笔记的索引和磁盘状态、检出报错后仍存在的分支和工作树。改变路径处理时，核对故障确实作用于样本内的目标路径，并检查 Git 原始输出，避免文本裁剪掩盖路径差异。延伸到项目发现和索引用 `scripts/test-offline -p ai4ld-cli --test discovery --test projects`。

## 独立托管与执行服务

```sh
scripts/review-cli "$sha" --case both_worktrees_protect_disk_c_without_moving_head_a_or_index_b \
  --case interrupted_settlement_retains_exit_and_completed_evidence \
  --case invalid_clients_are_disconnected_without_interrupting_an_active_run \
  --case panic_during_handshake_reaps_the_client_and_preserves_the_original_failure \
  --case panic_before_cancellation_releases_the_background_service
```

快照需区分 HEAD、暂存区和磁盘三个版本。结算中断后检查确认过的退出结果与已留存证据。验证坏帧先完成正确版本握手，另在真实客户端等待握手、后台 Search 等待取消时分别注入 panic，核对客户端退出、服务锁释放及原始错误。端点替换、服务闲退和并发启动见 `scripts/test-offline -p ai4ld-cli --test runtime`。

## Run ID

默认用 `scripts/test-offline -p ai4ld-cli --test run_id` 检查同 ID 的重复提交、失败留存和换 ID 重做。需要放大认领或结算竞态时另跑 `scripts/review-cli "$sha" --stress`。该例在同一 Run Store 中并发提交 100 轮，检查每个 ID 的终态和恰好一次的文件副作用。

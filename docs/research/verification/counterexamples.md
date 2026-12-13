# 两个在默认测试之外复现的身份问题

2026-12-13，在 `6f794be` 的隔离归档中，只向 [Crossref 修订测试模块](../../../crates/ai4ld-core/src/library/search/tests/crossref_revisions.rs)末尾追加本页两个探针。逐文件与独立工作树比对，所有其他已跟踪文件相同。使用现有受控 Coordinator、真实 Library、临时 SQLite 和正式 Search、Select、Delete。第一次探索与单独串行复核均重现，未运行真实外部服务。以下对照仅用于诊断，未成为仓库测试。

## 旧请求改写新 UUID

先查并选入正式论文 A，另一调查查预印本 B。收到实际请求后暂扣回复。对照组直接回 B 及其指向 A 的正式发表声明，B 正常绑定 A。实验组先删除 A，再用原候选明确选入，确认 UUID 已变，且此刻 B 无所有者。随后给出完全相同的响应。

串行复核中旧 UUID 为 `3995782d…`，新 UUID 为 `32d81adb…`。结果行的 paper_id 和 Library 对 B 的反查都指向新 UUID，conflict 为空。违反 [#33](https://github.com/dylaaan-booob/AI4ld/issues/33) 和 [#69](https://github.com/dylaaan-booob/AI4ld/issues/69) 的过期请求约束。这里确认了新增身份绑定，未测试笔记损坏或真实数据受影响。

[078c3e4](https://github.com/dylaaan-booob/AI4ld/commit/078c3e4) 处理的回归样本是修订关系。[withdraw 与 endpoints](../../../crates/ai4ld-core/src/library/search/revisions.rs#L11) 为在途 Crossref 记录被撤销的 DOI，但[检查](../../../crates/ai4ld-core/src/library/search/revisions.rs#L178)走修订目标，正式发表声明另走 publications。该差异能解释为何原回归通过。修复验收还应把“查询期间首次收录”和“删除后重新收录”分开，核对原响应可复查、新书目与补全责任不受旧请求影响。

## 同一批版本证据因分页而改变归属

已有 A，版本号 1。B 为版本 2，声明与 A 有修订关系。C 也是版本 1，指向 B。B 与 C 都有直接 DOI。固定一次 Exact 的输入顺序和上游总数，只变更返回顺序与分页，逐次检查游标和收到的两条结果。

| 返回 | 原 A 整体未变 | B 归入 A | C 已绑定 | 带冲突的结果行 |
|---|---|---|---|---|
| 一页 B、C | 是 | 否 | 否 | 2 |
| 一页 C、B | 是 | 否 | 否 | 2 |
| 两页 B → C | 否 | 是 | 否 | 1 |
| 两页 C → B | 是 | 否 | 否 | 1 |

[同页用例](../../../crates/ai4ld-core/src/library/search/tests/crossref_revisions.rs#L949)会交换顺序，但一次交回全部证据。当前 [Crossref 按页交付](../../../crates/ai4ld-core/src/provider/crossref/mod.rs#L197)，[Search 按页提交](../../../crates/ai4ld-core/src/library/search/mod.rs#L1503)。证据齐备时持久化归属仍不同。现象已复现，真实上游返回这种分页的频率未知。应依据 [#69](https://github.com/dylaaan-booob/AI4ld/issues/69)、[#70](https://github.com/dylaaan-booob/AI4ld/issues/70) 的整组要求，明确一轮查询内何时允许增补身份，另定分页中断时哪些事实可保留。原始出现、身份归属和历史诊断的记录时点可不同。探针比较完整元组是诊断手段，长期断言应分别表达上述要求。

## 复核办法

取下方 Rust 代码块作为 `probe.rs`，只追加到新的临时归档，不能直接交给 `review-cli`，它依赖 Core 私有测试助手。已备齐本机锁定依赖时，可从仓库根目录在 sh 中执行以下命令。不要把探针插入日常工作树。

```sh
set -eu
tmp=$(mktemp -d /tmp/ai4ld-proof.XXXXXXXX)
git archive -o "$tmp/base.tar" 6f794bef68e2afbc5fe304fb85fbefb4c2772f23
mkdir "$tmp/src" "$tmp/home" "$tmp/samples"
tar -xf "$tmp/base.tar" -C "$tmp/src"
sed -n '/^```rust$/,/^```$/p' docs/research/verification/counterexamples.md |
  sed '1d;$d' >"$tmp/probe.rs"
test -s "$tmp/probe.rs"
cat "$tmp/probe.rs" >>"$tmp/src/crates/ai4ld-core/src/library/search/tests/crossref_revisions.rs"
cd "$tmp/src"
env -i PATH="$PATH" HOME="$tmp/home" TMPDIR="$tmp/samples" \
  CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null \
  scripts/test-offline --workspace --lib -- --test-threads=1 --nocapture \
  measured_revision_page_order late_crossref_publication
```

基准上的预期信号是运行两项、两项失败、373 项过滤，Cargo 退出 101。核对具体断言与上表。依赖缺失、编译失败和零匹配均不能复现问题。复核目录由 mktemp 单独建立，复核后仅清理该临时目录。

```rust

#[tokio::test]
async fn late_crossref_publication_must_not_retarget_a_replacement() {
    const ARTICLE: &str = "10.1234/formal";
    for replace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let article = json!({"DOI": ARTICLE, "type":"journal-article","title":["Article"]});
        let candidate = search(&lib, s, &[article]).await[0].candidate_id.unwrap();
        let old = select(&lib, s, candidate).await.paper_id.unwrap();
        let other = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let (client, mut wire) = controlled(tmp.path());
        let query = Query::CrossrefExact { doi: vec![EARLY.into()] };
        let (done, current) = tokio::join!(
            lib.execute_search(other, id, query, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                if replace {
                    lib.delete(old, lib.delete_preview(old).unwrap().revision).unwrap();
                    let new = select(&lib, s, candidate).await.paper_id.unwrap();
                    assert_ne!(old, new);
                }
                let current = lib.get(ARTICLE).unwrap().paper_id;
                assert!(lib.lookup(EARLY).unwrap().is_none());
                let mut b = early();
                b["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":ARTICLE}]});
                let body = json!({"status":"ok","message-type":"work","message":b});
                reply.send(Ok(response(200, body.to_string().as_bytes()))).unwrap();
                current
            }
        );
        done.unwrap();
        let row = lib.search_results(id, false, Page::default()).unwrap().remove(0);
        let binding = lib.lookup(EARLY).unwrap().map(|p| p.paper_id);
        assert_eq!(lib.get(ARTICLE).unwrap().paper_id, current);
        assert_eq!(binding, (!replace).then_some(current),
            "replace={replace}, old={old}, current={current}, result={:?}, conflict={:?}",
            row.paper_id, row.conflict);
    }
}

#[tokio::test]
async fn measured_revision_page_order() {
    const THIRD: &str = "10.1234/third";
    let mut verdicts = vec![];
    for split in [false,true] {
      for rev in [false,true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s=lib.create_session(None).unwrap().session_id;
        let row=search(&lib,s,&[release(EARLY,1,None)]).await.remove(0);
        let owner=select(&lib,s,row.candidate_id.unwrap()).await.paper_id.unwrap();
        let before=lib.get(EARLY).unwrap();
        let mut works=vec![release(LATE,2,Some(EARLY)),release(THIRD,1,Some(LATE))];
        if rev {works.reverse();}
        let query=Query::CrossrefExact{doi:vec![LATE.into(),THIRD.into()]};
        let id=Uuid::new_v4();
        let (client, mut wire) = controlled(tmp.path());
        let (done,())=tokio::join!(lib.execute_search(s,id,query,&client,Wait::default()),async {
          for (i,chunk) in works.chunks(if split {1}else{2}).enumerate() {
            let (req,reply)=tokio::time::timeout(std::time::Duration::from_secs(3),wire.recv()).await.unwrap().unwrap();
            assert!(req.url().query_pairs().any(|(k,v)| k=="cursor" && v==if i==0 {"*"}else{"next"}));
            let mut body=json!({"status":"ok","message-type":"work-list","message":{"items":chunk,"total-results":2}});
            if split && i==0 {body["message"]["next-cursor"]=json!("next");}
            reply.send(Ok(response(200,body.to_string().as_bytes()))).unwrap();
          }
        });
        done.unwrap();
        let rows=lib.search_results(id,false,Page::default()).unwrap();
        assert_eq!(rows.len(),2);
        let same=lib.get(EARLY).unwrap()==before;
        let attached=lib.lookup(LATE).unwrap().map(|p|p.paper_id)==Some(owner);
        let other=lib.lookup(THIRD).unwrap().is_some();
        let conflicts=rows.iter().filter(|r|r.conflict.is_some()).count();
        eprintln!("split={split} reversed={rev} same={same} attached={attached} other={other} conflicts={conflicts}");
        verdicts.push((same,attached,other,conflicts));
      }
    }
    assert!(verdicts.iter().all(|v| v==&verdicts[0]));
}
```

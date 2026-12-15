# AI4ld 科研工作空间

在 Apple Silicon macOS 上使用系统 Git 和 Rust Stable。从仓库根目录运行 `cargo build --workspace --locked` 后，可直接调用 `target/debug/ai4ld`。下文假定 `ai4ld` 在 PATH 中。完整语法见[命令参考](reference.md)，也可运行 `ai4ld --help`、`ai4ld worktree list --help` 和 `ai4ld --version`。

## 默认科研目录

在任意目录都可读取或设置 `research-dir`。以下两种设置方式都指向用户主目录下的 `科研 项目/文献`。每条命令成功时在 stdout 输出当前生效的绝对路径文本。

```sh
ai4ld config get research-dir
ai4ld -C "$HOME" config set research-dir '科研 项目/文献'
ai4ld config set research-dir "$HOME/科研 项目/文献"
```

初始值为 `~/Research`。查询不创建科研目录或配置。设置时先解析符号链接并检查已有父目录，目标在 Git 仓库内时报 `research_dir_in_repository`，包括未注册仓库和关联工作树。检查通过后按需递归建目录，在目标位置创建并移除临时子目录以确认权限，再将实际路径保存到 `~/Library/Application Support/AI4ld/config.toml` 的 `research_dir` 字段。修改此项只影响以后新建的项目。

即使显式选择 `~/Research`，也会保存该选择。显式目录后来失效时，查询仍返回已保存的路径，可以再次设置来重建目录。配置读取、解析或保存失败时报 `config_error`，保留原配置和已建立的目录。

## 机构和访问服务

在任意目录通过 `access` 查本机目录和公开配置。这些操作不启动桌面宿主，不访问学校、产品或登录页。配置与桌面“机构访问”共用，保存在 `config.toml` 的 `[access]` 节，跨项目和工作树生效。

```sh
ai4ld access institutions 厦门大学
ai4ld access products 'ASCE E-books'
ai4ld access show
ai4ld access institution 'https://idp.xmu.edu.cn/idp/shibboleth'
ai4ld access add --carsi 'ASCE电子书'
ai4ld access add --direct 'https://library.example/catalog?lang=zh'
```

省略查找条件可列出完整[固定目录](../../tools/carsi/README.md)。按中英文名或 IdP Entity ID 查机构，用完整的 `idp_entity_id` 选定。按 `product_name` 或 `production` 查 CARSI 产品，用完整的 `production` 配置服务。`url` 只提供目录证据，可能没有协议。`unavailable_reason` 非空的产品保留不可用原因。可用产品没有 WAYFless 模板或缺少专用参数时，从 Portal 进入。模板所需 IdP 来自所选机构，Statista 的嵌套目标也使用该身份。直接提供原始公开参数，应用按模板编码。Gale location 和机构资源网址各编码一次，产品 tenant 编码两次，Statista 使用 Base64 编码后的 IdP 构造嵌套目标。

变更后返回与 `show` 同形的最新配置。下例中 `SCHOOL_REV` 取自 `institution_revision`，首次选择机构可省略版本。换校或取消选择时清除原校专用参数，保留服务和文献浏览数据。仅在适用产品上填写公开的 `--gale-location-id`、`--product-tenant-id` 或 `--institution-resource-url`。服务 `ID` 和 `REV` 分别取自 `services` 中目标项的 `id` 和 `revision`。修改会替换完整入口，未提供的专用参数一并移除。

```sh
ai4ld access add --carsi GALE数据库 --gale-location-id demo --institution-revision "$SCHOOL_REV"
ai4ld access update "$ID" --revision "$REV" --direct 'https://library.example/journals'
ai4ld access remove "$ID" --revision "$NEW_REV"
ai4ld access institution --clear --revision "$SCHOOL_REV"
```

每个 CARSI 产品只配置一个服务，以目录中的完整 `production` 区分。同一网址的不同产品可以分别配置。需要补充机构参数时，用 `access update` 修改原服务，保留 UUID 和来源映射。换校会清除原校的专用参数。

若收到 `access_conflict`，重新查看当前配置再决定是否修改。保存机构专用参数需核对机构版本。服务 UUID 在修改入口后保持不变。更换机构会更新 CARSI 服务的版本。更新或移除入口会释放失效的保留页。相关服务正在准备或页面被占用时，先等待或取消并确认结算，再保存配置。单独修改映射不影响服务页。并发修改其他服务或其他设置会合并。

只提供稳定、公开的 HTTP(S) 入口和公开机构标识。不要在命令行或配置中输入账号、密码、临时票据、含签名的链接或回调信息。离线校验会拒绝用户信息、片段、明显的临时参数及本地和私有地址字面量，无法核实 DNS 结果或识别任意私密字符串。配置服务不表示取得订阅权限。

### 厦门大学凭据

研究者可以在桌面应用的「机构访问」中保存、完整更新或删除厦门大学账号和密码。两项内容一起保存在系统钥匙串，独立于 Provider 配置和文献浏览数据。换校后仍可删除。清理会话和重置浏览数据都不会删除凭据。

`ai4ld access credential-status` 按需连接或后台启动桌面宿主，只查询状态。`configured` 为是否已保存，无法读取时为 `null`。`available` 表示当前选中了厦门大学且能读取已保存的凭据，无法据此确定账号有效或机构已登录。`action` 提示需要检查钥匙串（`check_keychain`）、选择厦门大学（`select_xmu`）、保存凭据或手动登录（`save_or_sign_in`），无需处理时为 `null`。

已选厦门大学时，CARSI 准备在可信的厦大登录页尝试切换到账号登录。切换时不读取钥匙串。确认密码表单可用后，才为提交读取已保存的凭据。其他机构登录由研究者接手。适用的机构身份提供方页面可继续确认 Shibboleth 必需条款和身份属性释放。Direct 不使用这套专项处理。没有可用凭据、需要额外验证或无法确认表单时，请研究者在原页操作。若机构明确拒绝凭据，准备以 `institution_credentials_rejected` 结束，请先由研究者核对账号和密码。

成功保存或删除厦大凭据后，依赖原凭据的排队和在途准备以 `institution_credentials_changed` 结束。共享同一次准备的调用方都会收到原因。已提交的表单无法撤回，应用不会自动重放。已经开始保留目标页的操作按实际结果结算。设置显示完成后可重新准备。修改失败不会撤销原任务，修改凭据也不会退出网站或清除已保留的服务页。

### 准备和打开服务

在配有 AI4ld.app 的 Mac 上，以下命令按需连接或后台启动桌面宿主。将 `ID` 换成 `access show` 中 CARSI 或 Direct 服务的 UUID。

```sh
ai4ld access prepare "$ID"
ai4ld access status "$ID"
ai4ld access open "$ID"

ai4ld access prepare "$ID" --background --timeout 120
ai4ld access prepare "$CARSI_ID" --portal
ai4ld access progress "$ATTEMPT"
ai4ld access cancel "$ATTEMPT"
ai4ld access wait "$ATTEMPT"
```

`prepare` 在共享的文献浏览数据中重新访问入口，同步等待并将进度逐行写入 stderr。检查最新主文档的实际响应、加载和认证障碍后，成功才替换旧页。准备本身不会激活窗口。`open` 请求呈现服务页，成功呈现时返回 `presented: true`。已有页面时保留当前浏览位置，任务占用期间仅可查看。没有保留页才发起准备。`status` 只读取状态。

从同步进度的 `attempt.access`、`progress` 或 `status` 的 `latest.access` 核对实际访问。按出现顺序查看 `entry` 的入口、`waiting` 的复核依据、`document_replaced` 的原页换文档、`observed` 的复核结果和 `intervention` 的介入请求。成功后可从 `last_success.access` 回读。记录仅含类别及已知的主响应状态码，不保存页面内容或地址。

`challenge_header` 表示当前主响应明确要求站点验证，`challenge_page` 表示页面出现可见验证控件，`processing` 表示站点仍在处理，`http` 表示仅凭错误状态还不足以判定障碍。任务会在原页复核，等待期间可取消。只有出现介入请求时才需要研究者接手。页面访问进展不保证检索、文章核实或正文获取成功。

将 `CARSI_ID` 换成单个 CARSI 服务的 UUID。`--portal` 仅为本次准备指定 Portal，可配合 `--background` 和 `--timeout` 使用。Direct 和多服务批次不接受该选项。下次未指定时，仍沿用原服务配置。已有同服务准备时，默认调用共享该任务。`--portal` 可以加入从 Portal 开始的任务。任务已选择 WAYFless 时，指定 Portal 会收到 `access_conflict`，原任务继续。

Web of Science 始终通过 CARSI Portal 进入，目录中保留的 WAYFless 模板仅作来源记录。其他 CARSI 服务按当前机构优先使用 WAYFless 入口。仅当目标主机能由目录、模板或适用的机构资源网址核实，且主文档已加载、HTTP 为 2xx 并已离开认证页面，才返回 `Opened`。同名页面和仍停留在 IdP 的页面不足以证明成功。缺模板或缺少必需参数时直接进入 CARSI Portal。

原始 WAYFless 入口持续返回 403、同源入口返回 404 或 410、明确落错平台或停留在发起页时，任务先核实仍处于认证前的入口请求链。确认可切换后，等待原页关闭，在同一准备和原期限内从新页面进入 Portal 一次。若已进入认证、提交表单、遇到一次性回调或明确限流，或发生断连、回执不明、取消，任务不会据此重启认证。

核对 `entry.route` 的顺序可区分 `direct`、`wayfless` 和 `portal`。从 Portal 开始时，`entry.reason` 为 `explicit`、`wos`、`no_template` 或 `missing_parameter`。从 WAYFless 切换后，第二个入口事件的 `reason` 为 `wrong_host`、`initiator` 或含状态码的拒绝记录，如 `{"refused":403}`。

进入 Portal 时，AI4ld 通过 Shibboleth 预选当前机构。若门户仍显示选校页，应用尝试按机构名称和 IdP 匹配。完成认证后返回资源目录。进入资源阶段后，程序按完整的 `production` 核对筛选和搜索结果。请区分门户尚未初始化、请求未完成、响应损坏、未找到产品和多个资源 ID 匹配。出现 `carsi_session_expired` 表示本次门户页、详情页或对应资源请求回到了官方登录入口，本次准备停止。点击“访问资源”前，应用检查门户和已知目标站点的限流等待期。目标以本次浏览器会话中该详情页已核实的落点为准，首次访问时参考目录中的完整网址。等待计入执行期限，可以取消。访问资源时可能沿用详情页或打开新窗口。无法确认唯一目标时不会再次点击。成功后仅保留实际到达的服务页。

`--background` 在宿主受理后返回。用结果里的 `latest.id` 作为 `ATTEMPT`，它标识这次调用，和服务 UUID 不同。`progress` 查看这次调用，`wait` 等待它结束，两者和 `cancel` 都不会启动新宿主。普通同步准备收到 Ctrl-C 时请求取消本次调用。中断 `wait` 只停止等待。人工等待计入单服务默认 600 秒的执行期限，`--timeout` 可以指定更早的调用期限（秒）。

`latest.outcome` 中的 `Queued` 和 `Preparing` 表示排队与执行。`Cancelling` 和 `TimingOut` 表示已请求结束，等待 `settled: true` 后再核对 `Cancelled`、`TimedOut`、`Failed` 或 `Opened`。多个调用共用一次准备时，各调用保留自己的标识，撤回其中一项不影响其他需求。此时 `settled` 只表达该调用已结束。`Unconfirmed` 表示无法确认原生操作结束，请检查浏览器会话。批次会继续等待其余项，保留全部结果和 `settled: false`。取消批次时也会继续撤回其余需求。清理会话会撤销本会话的已准备状态，仍可在原宿主上按准备标识查已结束的调用。

提交或读取成功时退出 0，stdout 返回业务状态。准备结果为 `Failed` 时另有 `prepare_failed` 诊断。服务不存在、桌面宿主无法连接或无法确认结果时退出 1，stdout 为空。发现失联时请先核实状态，避免重复访问。

- `status` 中的 `latest` 表示当前或最近一次准备。按准备标识操作时，`latest` 对应指定调用。成功时 `outcome` 为 `Opened`，`target_opened` 为真，`target_page_id` 标识当时核实的实际页面。失败时另看 `error`。
- `prepared` 和 `last_success` 表示本次浏览器会话中有无成功记录及其内容。刷新、继续浏览、关闭单页或重新准备失败仍保留该记录。它不能证明论文全文访问权限。
- `page` 为 `null` 表示没有当前保留页，否则可检查页面编号、`original_document`、`occupied`、`closing` 和当前加载错误。同址刷新也会更换文档。

### 批量准备与重试

```sh
ai4ld access prepare "$FIRST" "$SECOND" "$THIRD" --background
ai4ld access progress "$BATCH"
ai4ld access wait "$BATCH"
ai4ld access cancel "$BATCH"
ai4ld access retry "$BATCH"
```

传入多个不同的服务 UUID 时，宿主按选择顺序安排访问。返回的 `batch_id` 对应上例的 `BATCH`。按同一顺序检查 `items` 中各服务的 `latest`、`last_success` 和 `page`。单项也可用自己的 `latest.id` 查询、等待或取消。`settled` 表示整批调用是否已结算。取消整批只撤回尚未完成的需求。省略 `--background` 会同步等待，`--timeout` 从本次调用开始计时，包含排队。

可以混选 CARSI 和 Direct。对同一机构，重叠的批次、单项准备和按需恢复先按顺序尝试 CARSI 服务。不可用的产品注明原因，单个产品失败后继续。首次取得 `Opened` 后，每次发起下一项前随机等待 0–1 秒，已发出的访问可以并行。站点冷却和页面容量也可能延长等待。Direct 独立进行。

机构明确拒绝凭据（`institution_credentials_rejected`）或确认 CARSI 资源访问会话失效（`carsi_session_expired`）时，本轮尚未发起的 CARSI 项逐项说明停止原因。`latest.reason` 给出上述稳定代码，`latest.dispatched` 表明入口访问是否已派发。准备结算时，若共享任务曾授权自动提交厦大登录表单，返回 `latest.automatic_login_authorized=true`。它不能证明学校收到表单或认证成功。字段缺失也无法排除人工登录、其他会话或旧版本的操作。已发出的访问按实际结果结算。检查原因后可手动重试。显式准备会重新访问入口，同一服务已有准备正在进行时共享这次访问。

容量受用户页、服务页、任务页及弹窗影响。准备失败释放名额后，后续项按序补位。已有服务页可在原名额上替换，失败保留旧页。容量不足时，先在桌面关闭不用的用户页或服务页，再对已结算批次执行 `retry`。它按原顺序将本批未取得 `Opened` 的服务提交到新批次，支持 `--background` 和 `--timeout`。再次重试使用新批次的标识。入口发生变化或会话已结束时，请重新核对配置并选择服务。

### 处理待介入请求

同步等待期间，stderr 的 `intervention_required` 会给出 `service_id`、`request_id`、`revision` 和所需操作。准备仍在进行，先联系研究者。研究者可从桌面待处理列表选择原页或弹窗。也可以按研究者的选择运行以下命令。

```sh
ai4ld access present "$ID" "$REQUEST" "$REVISION"
ai4ld access status "$ID"
ai4ld access review "$ID" "$REQUEST" "$CURRENT_REVISION"
```

从 `latest.interventions` 取请求的 `id` 与最新 `revision`。呈现、换文档和复核都可能更新版本，旧版本失效。同步诊断和请求的 `feedback` 会说明仍需处理的情况。操作回执只表明请求已受理。继续后由原任务检查当前文档，障碍解除后才继续准备。隐藏窗口保留请求，不延长准备期限。

主动准备与文献任务按需发起的恢复可以共享同一项准备。`access cancel "$ATTEMPT"` 只撤回指定调用。研究者在介入页确认取消任务时，所有等待方都会收到该任务的实际结局。

### 查询期刊的 CARSI 候选

```sh
ai4ld access discover --issn 0028-0836
ai4ld access discover --issn 2698-6752 --source-id S7407053284
```

`discover` 用执行服务匿名访问公开 GOKB。只需提供 ISSN 或 eISSN，同号期刊默认只查询该号码。可用 `--source-id` 指明已核实的来源。本次查询的 `issns` 包含本机可靠确认的同刊号码，与检索选号无关。不查询会议或预印本平台，也不访问产品、机构或登录页。中断只撤回本次需求。

| `status` | 含义 |
| --- | --- |
| `no_results` | 已查完全部号码，未找到期刊 |
| `unresolved` | 查到期刊，未找到可靠产品 |
| `ambiguous` | 多个期刊身份或多个候选产品，需要核对 |
| `unique` | 一个期刊、一个可靠产品，`suggestion` 提供该产品的 `production` |

检查 `candidates` 中的产品全名、目录 Host、已核实的路由目标和匹配依据。按 `evidence[].platform_uuid` 对照 `platforms` 与 `tipps`，再按 `journal_uuid` 查 `journals`。每条 Current TIPP 保留资源包名称和 UUID。Host 冲突、电子书及停用产品不能作为可靠建议。联网失败、分页不完整或关联矛盾时命令失败，stdout 为空。所有查询均不更改配置，也不证明订阅权限。

研究者决定采用产品后，可在下一步用已有服务 UUID 指定映射。也可以执行 `ai4ld access map --issn 0028-0836 --carsi NATURE`，复用已有服务及参数，尚未配置时一并新建服务。如已有映射，需传入原映射的 `--revision`。版本冲突时不会额外创建服务。

### 按来源指定默认服务

`access show` 的 `mappings` 列出来源、服务 UUID 和映射版本。为期刊首次保存时，提供一个可靠的 ISSN 或 eISSN 即可，无需关注、选择机构或取得 OpenAlex 身份。本机已知多个来源共用号码时，可以只按该号码指定服务，也可以用 `--source-id` 选择已核实的期刊。会议直接用 `--conference` 手动指定 OpenAlex Source ID。与已知类型冲突的 ID、预印本平台均不能作为会议使用。

```sh
ai4ld access map "$ID" --issn 0028-0836
ai4ld access map "$ID" --issn 2698-6752 --source-id S7407053284
ai4ld access map "$ID" --conference "$CONFERENCE_ID"
ai4ld access resolve "$PAPER"
```

映射记录保存时确认的号码。解析文献时同时采用本机后来核实的号码，包括同一 OpenAlex 期刊身份下的其他 ISSN 和同一出版证据中明确配对的印刷号、电子号。单独的 ISSN-L 或共享号码不能用来合并期刊。修改映射使用已有映射的 `revision`，解除映射保留服务。每个来源至多一个默认服务。换校、取消关注均保留映射。移除服务前先核对它的全部映射，逐项通过 `--unlink` 确认一并解除。若其他进程改变了关联，重新读取后再决定。

```sh
ai4ld access map "$OTHER_ID" --issn 0028-0836 --revision "$MAPPING_REV"
ai4ld access unmap "$NEW_MAPPING_REV"
ai4ld access remove "$ID" --revision "$REV" --unlink "$REV_A" --unlink "$REV_B"
```

`resolve` 接受文献 UUID 或直接标识，先返回当前书目，再列其余出版记录。逐条按 `version` 核对实际来源，`source_id` 仍可未决，`issns` 仅列该记录观察到的期刊号码。排除明确冲突的来源后，`service_ids` 返回去重的服务 UUID。只有一个时 `default_service_id` 为该 UUID。多个时请研究者选择。空列表表示没有适用的默认服务。配置不影响出版事实、检索范围或调查历史，也不能证明有权访问某篇文献。公开访问无需配置。

## Provider 访问配置

从任意有效目录运行以下命令。设置对本机当前用户的所有调查和补全生效。正在运行的执行服务为每次新请求读取当前配置，已发出的请求和它的重试沿用原访问条件。

每次建立连接最多等待 10 秒。连接超时按网络故障处理，最多重试两次。连接建立后，读取响应不受这 10 秒限制。各次尝试共用原有的 60 秒执行预算，更早的显式截止时间和取消仍然生效。

```sh
ai4ld config provider show
ai4ld config provider set ncbi-key < "$HOME/private/ncbi-key"
ai4ld config provider set opencitations-token < "$HOME/private/opencitations-token"
ai4ld config provider set openalex-key < "$HOME/private/openalex-key"
ai4ld config provider set crossref-mailto < "$HOME/private/crossref-mailto"
ai4ld config provider clear openalex-key
```

示例中的输入文件由用户自行保管。也可以从密码管理器通过管道提供一行值，避免把密钥写入命令或 shell 历史。命令拒绝终端直接输入、空值和多行输入。重复设置会替换对应值，清除用 `clear`。成功时返回整组配置的当前状态，例如 `{"ncbi_key":true,"opencitations_token":true,"openalex_key":true,"crossref_key":false,"crossref_mailto":"researcher@example.org"}`。密钥和 Token 字段仅表示是否已设置，不能证明服务接受凭据。

- [NCBI E-utilities](https://ncbiinsights.ncbi.nlm.nih.gov/2017/11/02/new-api-keys-for-the-e-utilities/) 的匿名访问按同一 IP 每秒 3 次控制，同一 IP 带 Key 的访问也计入该窗口。带 Key 请求本身按同一 Key 默认每秒 10 次控制。执行服务协调本机各次查询和补全，其他机器或程序的请求也可能占用配额。带 Key 请求只用表单 POST，不跟随重定向。
- [OpenCitations Index v2](https://api.opencitations.net/index/v2) 支持匿名访问。可选的 [Access Token](https://opencitations.net/accesstoken/) 通过 `authorization` 请求头原样发送。每 IP 每分钟最多 180 次请求，执行服务内的所有调查共享请求间隔和冷却，切换 Token 不改变此限制。同一公网 IP 下其他程序的请求也会占用配额。
- [OpenAlex](https://help.openalex.org/api/authentication/) 的 `openalex-key` 通过 Authorization 请求头发送。未设置时可用基础查询，游标的后续页需要密钥。
- [Crossref](https://www.crossref.org/documentation/retrieve-metadata/rest-api/access-and-authentication/) 默认使用 Public 池。配置 `crossref-mailto` 后向服务传递联系邮箱，使用 Polite 池。Metadata Plus 用户可设置 `crossref-key`，密钥通过专用请求头发送，优先于邮箱。清除密钥后恢复已配置的邮箱或匿名访问。

访问配置与普通配置分开保存。应用目录下的 `private/` 仅限本人访问（0700），其中的 `providers.json` 仅限本人读写（0600）。文件依靠操作系统权限保护，内容未加密。同一账户下的其他程序也能读取，请勿共享该文件。目录或文件权限过宽、内容无法解析或写入失败时返回 `config_error`。应用保留有效的服务冷却时间，重启执行服务不会提前恢复请求。

## 从任一工作树定位

假设一个已注册的科研项目有主工作树 `~/Research/概率/main`，以及在其他位置由 Git 创建的关联工作树 `~/proof`。从任一工作树根目录或其中的子目录执行以下命令。

```sh
ai4ld context
ai4ld -C "$HOME/proof/计算" context
ai4ld --directory "$HOME/Research/概率/main" worktree list
```

每次调用独立解析目录。相对的 `-C` 或 `--directory` 以进程当前目录为基准，其他相对输入以本次指定的目录为基准。目录无效时命令失败。容器目录不会自动进入 `main`，独立嵌套仓库也不会沿用外层项目身份。若 Git 跳过了损坏或不可访问的 `.git`，AI4ld 会阻止对外层仓库的操作，也不会在其下初始化新仓库或设置科研目录。

仅支持标准非裸仓库及其原生关联工作树。请勿接入通过 `--separate-git-dir` 分离主工作树的仓库。可识别的分离布局会报 `unsupported_repository_layout`。若分离的 Git 目录恰好名为 `place/.git`，在关联工作树中 Git 可能把 `place` 报作主工作树，且没有记录实际主工作树的位置。此时 AI4ld 也会以 `place` 为基准解析位置，无法可靠识别这种布局。

`context` 在 stdout 返回单行 JSON 对象。例如，从尚无提交的主工作树子目录执行时，结果可以是

```json
{"directory":"/Users/me/Research/概率/main/计算","project":{"name":"概率","main_worktree":"/Users/me/Research/概率/main"},"worktree":{"path":"/Users/me/Research/概率/main","branch":"trunk","head":null},"workspace_note":{"path":"/Users/me/Research/概率/main/WORKSPACE.md","exists":false}}
```

- `directory` 保留实际子目录，`worktree.path` 和 `project.main_worktree` 分别指向当前、主工作树根目录。路径均为绝对路径。
- `branch` 是本地分支短名，detached HEAD 时为 `null`。`head` 是完整提交 SHA，尚无提交时为 `null`。查询不检查文件变更。
- `WORKSPACE.md` 是普通科研文件。查询只检查路径本身，缺失时保留固定路径并返回 `exists: false`，不会读取或创建文件。由研究者和 AI 使用宿主工具直接读写。
- `worktree list` 输出工作树对象数组，每项比 `context` 中的 `worktree` 多一个布尔字段 `current`。列表包含有效的外部和锁定工作树，忽略笔记冲突。若关联工作树的 Git 元数据未指回当前目录，不能从该目录操作原项目。列表跳过失效项并逐项警告，不清理或修复 Git。

## 创建关联工作树

在已注册项目的任一工作树或子目录中运行。以下示例依次创建同名新分支、单独命名的层级分支和直接检出提交的工作树。

```sh
ai4ld worktree create proof
ai4ld worktree create '数值 验证' --branch experiments/check --from proof
ai4ld worktree create '复现 1' --detach --from "$(git rev-parse HEAD)"
```

`NAME` 是单个目录名，与新项目目录名使用相同规则。新分支默认同名。若不符合 Git 命名规则（如含空格），命令报告 `invalid_branch_name`，可用 `--branch` 指定新分支或用 `--detach` 直接检出。两项互斥。已存在的分支和目标路径分别触发 `branch_already_exists` 和 `path_already_exists`，包括已有空目录。

两种模式都默认从当前工作树的 HEAD 提交开始，`--from` 可指定其他分支或提交。本地分支和标签同名时，短名指本地分支。起点无法解析时报告 `invalid_start_point`。命令按下节的共享配置定位父目录，验证通过后按需创建。配置缺失或不可用时报告 `invalid_worktree_root`，可用下节的 Git 命令修正。

新工作树只继承检出内容，保留来源的暂存区和未提交修改。只检查目标的 `WORKSPACE.md`，保留已有内容和正在进行的删除。缺失时创建空笔记并仅提交该文件。成功返回新根目录的 Context，`head` 是初始化后的实际提交，detached HEAD 的 `branch` 为 `null`。后续原生 Git 切换或改名的结果可通过 `context` 和 `worktree list` 查看。

Git 检出或 Hook 失败时，分支或工作树可能已经存在。笔记冲突、忽略或提交失败也会保留已有成果。根据 stderr 中的路径和已核实状态，使用 `git worktree list`、`git branch` 和目标目录中的 `git status` 检查现场。

## 共享配置和项目索引

同一仓库的所有工作树共享 `ai4ld.name` 和 `ai4ld.worktreeRoot`。前者是项目名称及注册标记，后者是相对于**主工作树根目录**的新增关联工作树默认存放目录。后者缺失或无效不影响查询和收录。可在任一工作树中查看配置。确认需要修改后，再执行示例中对应的写入命令。

```sh
git config --local --get-all ai4ld.name
git config --local --get-all ai4ld.worktreeRoot
git config --local --replace-all ai4ld.name '概率 研究'
git config --local --replace-all ai4ld.worktreeRoot ..
```

`..` 指主工作树父目录。修改配置不移动已有工作树。用户全局或单个工作树的同名配置不提供项目身份。

查询成功时，AI4ld 将规范化的 Git Common Directory 路径收录到 `~/Library/Application Support/AI4ld/projects.json`。索引丢失后可再次访问项目以恢复收录。查询不会创建默认科研目录。

## 列举项目和解除注册

在工作树之外也可运行 `ai4ld project list`。命令只核实索引中已知的位置，直接返回当前项目名称和主工作树根目录的数组。例如

```json
[{"name":"概率 研究","main_worktree":"/Users/me/Research/概率/main"}]
```

索引缺失时返回 `[]`，不会扫描磁盘。多个同名仓库分别列出，原址更换仓库后采用新仓库的信息。移动项目后，可在新位置运行 `ai4ld context` 重新收录。列举会清理已不存在的位置、已确认的非仓库和失去项目身份的记录，包括未挂载磁盘上的缺失路径。暂时无权访问或配置异常时保留记录，略过该项并报告 `project_unavailable`。全部暂不可用时仍返回 `[]` 和逐项警告。索引无法读取或解析时报告 `index_read_failed`，系统 Git 不可用导致查询失败时报告 `git_error`。

从任一工作树或其子目录运行以下命令，解除**整个仓库**的注册。

```sh
ai4ld -C "$HOME/proof/计算" project unregister
```

成功时返回解除前的项目对象，例如

```json
{"name":"概率 研究","main_worktree":"/Users/me/Research/概率/main"}
```

命令依次移除共享配置中的 `ai4ld.worktreeRoot`、`ai4ld.name` 和索引记录，保留其他配置、文件、暂存状态、分支、工作树及历史。位置配置缺失和笔记冲突不影响解除注册。身份移除后若索引清理失败，命令仍成功并报告 `index_update_failed`，下次列举时可清理失效记录。

## 管理文献调查

在任意有效目录创建 Search Session，无需注册项目。可以用 `--context` 记录简短的研究背景。

```sh
ai4ld search session create --context '低标注率下的分类风险估计'
```

创建后返回调查 UUID 和研究背景。省略背景时 `context` 为 `null`。

```json
{"session_id":"3795fad7-3b1f-44ab-a55e-14d2c1c7c788","context":"低标注率下的分类风险估计"}
```

调查保存在本机的 `~/Library/Application Support/AI4ld/library.sqlite`。关闭终端、移除工作树或解除项目注册后，仍可以列举调查，再按 UUID 读取。列表按创建顺序从新到旧排列，空列表返回 `[]`。本地读取无需启动执行服务。

```sh
ai4ld -C "$HOME" search session list
ai4ld search session show 3795fad7-3b1f-44ab-a55e-14d2c1c7c788
```

如需整体清理一次调查，运行 `ai4ld search session delete <SESSION_ID>`。成功时返回 `session_id` 和 `"status":"deleted"`，保留其他调查、共享文献、笔记和科研文件。读取或删除不存在的调查时报告 `search_session_not_found` 并退出 1。UUID 格式无效时退出 2。

## 管理可选的 OpenAlex 来源名录

```sh
ai4ld source registry status
ai4ld source registry check
ai4ld source registry install
ai4ld source registry update
ai4ld source registry remove
```

完整名录按需安装，独立于应用更新。当前已用[重建制品和受控传输](../../tools/registry/README.md)验证下载和安装，正式分发随发行接入。分发服务不可用时仍可直接在线查来源。

| 命令 | 结果 |
| --- | --- |
| `status` | 在本机检查名录是否可读，返回 `not_installed` 或 `installed` 和版次 `release`。 |
| `check` | 只下载项目清单。可用版次返回 `available`、当前安装版次 `installed`、可用版次 `release` 和字节数 `bytes`。已安装同一版且通过核对时返回 `current`。 |
| `update` 或 `install` | 首次安装返回 `installed`。替换旧版返回 `updated`、原版次 `previous` 和新版次 `release`。已是当前版时返回 `current`，不重复下载数据库。 |
| `remove` | 本机移除后返回 `removed`，原本未安装时返回 `not_installed`。 |

下载由执行服务协调，Ctrl-C 可请求取消。清单或制品无效时报告 `invalid_registry`，格式不支持时报告 `unsupported_registry_format`，访问失败或取消时报告 `registry_access` 和原因。通过大小、摘要及数据库有效性检查后才整库替换。下载期间可继续读取旧版。并发变更或过期清单导致本次更新无法应用时报告 `registry_changed`，可用 `status` 复查。更新和移除均保留本机已核实的身份、出版事实和调查历史，不触发全库重查。

替换名录前会检查关注配置。已有配置损坏时会保留旧版并报告错误。若成功安装后自动选号失败，命令仍返回安装结果并给出警告。修复配置后再次执行 `source registry update` 会重新核对缺号期刊，已是当前版时也会核对。

## 查找出版来源

```sh
ai4ld source lookup --name Nature --limit 5
ai4ld source lookup --source-id S137773608
ai4ld source lookup --issn 1476-4687 --session "$session_id"
ai4ld search show "$search_id"
ai4ld search sources "$search_id" --offset 0 --limit 20
ai4ld source known --issn 0028-0836
```

`source lookup` 从任意有效目录查询 [OpenAlex Sources](https://help.openalex.org/data/sources/attributes/)，无需下载名录。已安装时优先在本机按标识或规范化后的完整名称、别名、缩写精确匹配。命中时 `route` 为 `registry`，`registry_release` 给出版次。名录确无结果或尚未安装时查询在线服务，`route` 为 `online`。查过本机名录的查询仍记录该版次，各条证据单独记录自身出处。名录无效时报告错误，可先更新或移除。

独立查询返回 `sources` 和查证结局。加 `--session` 会保存一次主动查询，返回含 `search_id` 和 `source_lookup` 的检索概要。加 `--background` 需要指定调查，接管后用 `search status`、`wait`、`cancel` 管理。查询不产生文献候选或筛选决定。独立查找和调查内的查证均会保存已核实的来源身份，删除调查后仍可用 `source known` 在本机按标识或规范化完整名称、别名和缩写查找。

- `--name` 本机按 Unicode NFKC、大小写折叠及空白合并匹配，在线按原生文本匹配，返回 `discovery`。显示名称、历史别名和缩写按上游实际提供的值保留。OpenAlex 暂未填充缩写字段，在线名称搜索也不保证覆盖所有旧名。名称相同不证明来源相同。
- `--source-id` 接受 S 编号或 OpenAlex 规范 URL。`--issn` 接受 ISSN 或 eISSN，用号码过滤列表并核对每条记录。结果的 `issns` 表示载体未明的号码，`issn_l` 是链接号码。数组顺序不能说明印刷版或电子版。仅当托管组织有有效的 OpenAlex 出版者编号（P 编号）时，`publisher` 才保留其名称。托管机构使用 I 编号时，该字段为 `null`。
- `confirmed` 表示在本次精查及已知证据内可核实目标。`ambiguous` 保留共享号码的 `competing_ids`，`previously_known` 列明本机已有但本次未返回的身份。`empty` 表示本次没有命中。`incomplete` 表示响应不足以确认结论，`failed` 表示访问失败。部分成果随警告返回，未取得有效结果的失败会退出 1，已关联调查时可凭诊断中的 `search_id` 查看原因。
- `--limit` 默认 25，可设为 1 至 100。按名称只取指定数量。按号码先检查本机名录中全部匹配或在线至多 100 条，再限制显示，上游还有记录时不能判为唯一。`total` 为所用名录或在线服务的匹配数，可能未知，`retrieved` 为取得的原始行数，`limited` 提醒显示或取得量受限。`search sources` 可分页回读全部已保存证据，原生行在前，已知的其他竞争身份在后。

## 关注来源

```sh
ai4ld source lookup --source-id S137773608
ai4ld config sources follow --source-id S137773608 --issn 0028-0836
ai4ld config sources show
ai4ld config sources follow --source-id S137773608 --issn 1476-4687
ai4ld config sources unfollow --source-id S137773608
```

`follow` 按本机已核实的 OpenAlex Source ID 关注期刊。选用一个或多个该刊的 ISSN 或 eISSN，重复执行会替换该刊的选择。例如 Nature 的两个号码都已核实，第一次只选 `0028-0836`，第二次改用 `1476-4687`。只有确实缺号的期刊才可省略 `--issn`，此时只关注该刊的 ID。来源身份尚未核实、类型冲突或号码与期刊不符时，原配置保持不变。

也可从已收录的文献关注期刊。先用 `ai4ld library show "$paper_id"` 核对当前来源和号码。以 Nature 论文为例，可执行 `ai4ld config sources follow --paper "$paper_id" --issn 0028-0836`。每次在 `--paper` 与 `--source-id` 中选一个。`--paper` 接受 UUID 或任一已确认的直接标识，始终采用该文献当前书目已核实的期刊。晋升后即使传入预印本标识，也会核对正式版。来源未决或属于其他类型时无法据此关注。选号规则与按 ID 关注相同，收录本身不会新增关注。

仅按 ID 关注的缺号期刊，在来源查找、安装或更新名录、收录或补充出版记录时，首次取得可靠且无歧义的 ISSN 或 eISSN 后会自动选用这些号码。按同一 Source ID 核对期刊身份，逐个排除有竞争来源的号码。仅凭同名、单独的 ISSN-L、未完成的来源查证或类型冲突的记录不会自动选号。名录更新只在本机核对缺号的关注期刊，不会联网重查文献库。

按号查证还有结果未取得时，单独核实 Source ID 无法排除同号的竞争来源。应再次按该号码完成查证。若来源查找、检索、选入或补全已保存成果，之后自动选号失败，命令仍返回成果并给出警告。检索和补全概要的 `preference_warning` 保留首个选号问题，可用相应的 `wait` 或 `status` 命令复核。

手动或自动选定号码后，新发现的同刊号码不会扩大范围。后续 OpenAlex、PubMed 和 Europe PMC 期刊检索使用更新后的默认范围，仍可用 `--issn` 临时替换或清空。已有调查记录保留提交时的条件、有效范围和结果。

通过 `config sources show` 查看应用级设置。配置变更也返回同样的结果。

- `issn` 是有序的默认期刊范围。可用 `config sources set --issn 0036-8075` 离线直接选号，无须先确定所属来源。
- `journals` 逐刊列出 `source_id`、关注时的 `name` 和实际选用的 `issn`。直接选号不会自动分配期刊身份。先直接选了某号码，后来又在关注期刊时选用它，`also_by_number` 会标出这种重叠。
- `shared_issn` 列出本机已知的共用号码和相关 `source_ids`。即使只关注其中一家，按号码检索也可能检出其他来源。没有这项提示并不能证明号码只属于一家。

`unfollow` 取消对指定期刊的关注。其他期刊或独立的按号选择仍需的号码会保留。`config sources set` 只替换指定的完整列表，依输入顺序规范化去重，选项后不传值可清空对应列表。替换默认号码后，各刊保留仍在列表内的选择。移除某刊最后一个选用号码即取消对它的关注，原本仅按 ID 关注的缺号期刊不受影响。关注与取消都保留已核实的来源事实、文献和历史。

OpenAlex、PubMed 和 Europe PMC 的期刊 Keyword 共用提交时的默认号码。`--issn` 后的列表只替换本次范围。显式空列表或空的默认范围都记为 `empty_scope: true`，不会向提供方发请求。`search show` 会保留当时的查询条件和生效范围。

## 查找 OpenAlex 词项

```sh
ai4ld search concept "$session_id" --provider openalex --vocabulary keyword --prefix 'machine translat' --limit 5
ai4ld search terms "$search_id" --offset 0 --limit 5
ai4ld search concept "$session_id" --provider openalex --vocabulary keyword --id keywords/machine-translation
ai4ld search concept "$session_id" --provider openalex --vocabulary topic --prefix 'natural lang'
ai4ld search concept "$session_id" --provider openalex --vocabulary topic --id https://openalex.org/T10181 --background
ai4ld search wait "$search_id"
ai4ld search terms "$search_id"
ai4ld search keyword "$session_id" --provider openalex --scope preprint --keyword-id machine-translation --topic-id T10181 --limit 10
```

每次 `search concept` 返回独立的 `search_id`，用它回读当次词项。默认同步等待，也可用 `--background` 提交后查询状态或取消。一次查词只记一条调查历史，不产生文献候选、筛选决定或补全。另发 `search keyword` 才会按你选定的标识过滤 Works。`search result` 的 `evidence.discovery.openalex` 保留该 Work 自身的 `keywords`、`topics` 和 `primary_topic`，和之前查到的词项分开保存。

- `--prefix` 调用相应词表的[自动补全](https://help.openalex.org/api/autocomplete/)，只取原生建议页。`--limit` 可按原始行顺序再截取，`search terms --limit` 只控制回读页长。`search show` 的 `concept.total` 为已知上游总数，`retrieved` 为收到的原始行数，`valid` 为保存的词项数，`limited` 提醒上游或本次限量导致的截断。
- `--id` 取一项详情，接受原生标识或 OpenAlex 规范 URI。[Keyword](https://help.openalex.org/data/keywords/) 接受短名和 `keywords/` 路径。形似其他实体编号的短名可用完整路径明确词表。可查名称、别名、说明及带权重和层级的相关主题。[Topic](https://help.openalex.org/data/topics/) 接受 T 编号，保留主题的领域、学科、子学科、同级主题和相关 Keyword。`legacy_keywords` 是原有描述短语，不能当作 Keyword 标识。
- `completed` 且总数为 0 表示没有命中。身份或词表不符时，`concept.problems` 中的 `unexpected_term` 表示对应项未采用。响应不完整时，已核实的词项仍可回读，`incomplete_fields` 指出缺少或无效的详情字段。同步查询失败时可用诊断中的 `search_id` 检查结局。

词项数据来自 OpenAlex（[CC0、认证及访问限制](https://help.openalex.org/api/authentication/)）。与 Works 和 Sources 共享访问节奏、可选的 Bearer Key 和冷却。匿名查询共享所在网络的[可用额度](https://help.openalex.org/access/example-costs/)。

## 查找 MeSH 描述词

```sh
ai4ld search concept "$session_id" --provider mesh --vocabulary descriptor --prefix Asthma --limit 5
ai4ld search terms "$search_id"
ai4ld search concept "$session_id" --provider mesh --vocabulary descriptor --id D001249
ai4ld search terms "$search_id"
ai4ld search show "$search_id"
ai4ld search keyword "$session_id" --provider pubmed --search '"Asthma/blood"[MeSH Terms]' --issn 0028-0836 --limit 5
```

每次查词获得新的 `search_id`，可以用 `--background` 后台执行。[NLM Lookup](https://id.nlm.nih.gov/mesh/lookup) 按描述词名称前缀返回建议，采用[原生限量](https://id.nlm.nih.gov/mesh/swagger/swagger.json)（默认 10，范围 1–50）。`concept.total` 为 `null`，达到限量时 `limited: true` 提醒可能截断。按标识查询接受 D 加 6 位或 9 位数字，以及形如 `http://id.nlm.nih.gov/mesh/D001249` 的 HTTP 或 HTTPS URI。

详情按[描述词](https://hhs.github.io/meshrdf/descriptors)和 Lookup 返回的标识核对。查阅 `terms` 中的首选词及其他词形、`aliases` 中的同义词、`tree_numbers` 中的树号、`broader` 和 `narrower` 中的上下位描述词、`related` 中的相关项和 `qualifiers` 中允许的限定词。范围说明 `scope_note` 来自 `preferred_concept` 对应的概念。未直接返回下位词时，按 `broaderDescriptor` [反查直接下位词](https://hhs.github.io/meshrdf/sparql-and-uri-requests)，达到 1,000 项时提示可能截断。附加查证失败时保留已核实的信息，缺项和原因分别见 `incomplete_fields` 与 `search show` 的 `concept.problems`。

查词不增加候选，也不自动生成或扩展 PubMed 查询。自行选用词项并提交原生检索式后，用新的 `search_id` 查看当次 PubMed 检索。每条文献自身的标引见 `search result` 的 `evidence.discovery.mesh`。

MeSH 数据由美国国家医学图书馆（U.S. National Library of Medicine, NLM）提供。历史结果和测试样本可能已过时，NLM 未对本应用作出认可。参见 [MeSH 使用条件](https://www.nlm.nih.gov/databases/download/terms_and_conditions_mesh.html)。AI4ld 匿名访问 `id.nlm.nih.gov`，本机按每秒一次、单请求并发协调，不使用 PubMed 的密钥或配额。NLM 的 [SPARQL 访问政策](https://hhs.github.io/meshrdf/acceptable-use-policy) 限制每个 IP 每分钟 500 次，超过后暂停服务 30 秒。MeSH 遇到 HTTP 429 至少冷却 30 秒，更长的 `Retry-After` 也会保留。

## 查找 LCSH 规范主题词

```sh
ai4ld search concept "$session_id" --provider lcsh --vocabulary subject --prefix 'Artificial intelligence' --limit 2
ai4ld search terms "$search_id"
ai4ld search concept "$session_id" --provider lcsh --vocabulary subject --id sh85008180 --background
ai4ld search wait "$search_id"
ai4ld search terms "$search_id"
ai4ld search show "$search_id"
```

每次查词返回各自的 `search_id`，不创建文献候选或触发补全。[Suggest 2.0](https://id.loc.gov/views/pages/swagger-api-docs/#suggest-service-2.json) 使用前缀匹配，限定 `collection_LCSHAuthorizedHeadings`，按原生顺序取一页。可以命中变体，`label` 始终是规范标目。默认取 10 项，`--limit` 可指定 1–250。用 `search show` 查看上游总数 `concept.total`、实收行数 `retrieved` 和通过核验的词项数 `valid`。`limited: true` 提醒结果有截断，`search terms --limit` 只控制回读页长。

详情接受 [LCSH 控制号](https://www.loc.gov/marc/lccn_structure.html)（`sh` 加 8 位或 10 位数字）或形如 `http://id.loc.gov/authorities/subjects/sh85008180` 的 HTTP 或 HTTPS URI。按[目标节点](https://id.loc.gov/authorities/subjects/sh85008180.jsonld)核对身份和规范标目。变体见 `aliases`，上下位和相关主题的 URI 见 `broader`、`narrower`、`related`，定义和范围说明见 `definitions`、`scope_notes`。空数组表示没有取得相应内容。已声明的变体节点缺失、关系不属于 LCSH 或说明损坏时保留可核实部分，详见 `incomplete_fields` 和 `concept.problems`。标目冲突或缺少目标节点时不采用该词项。`completed` 且 `concept.total` 为 0 才表示没有命中。

数据由美国国会图书馆的 [Linked Data Service](https://www.loc.gov/apis/additional-apis/linked-data-service/) 提供，其[使用说明](https://id.loc.gov/about/)将数据列为公有领域，按现状提供，未列强制署名条件。词项保留提供方和原始 URI，便于引用与复查。匿名访问 `id.loc.gov`，无需密钥。AI4ld 在本机对该服务每秒最多发起一次请求，并发为一。这是本机限制。HTTP 429 和 503 响应中的有效 `Retry-After` 在重启后仍生效。

## OpenAlex Keyword

```sh
ai4ld config sources set --issn 0028-0836 1476-4687 --conference S183492911
ai4ld config sources show
ai4ld search keyword "$session_id" --provider openalex --scope journal --search 'climate OR biodiversity' --limit 30
ai4ld search keyword "$session_id" --provider openalex --scope journal --issn 0036-8075 --from 2024-01-01 --to 2024-12-31 --sort publication_date:desc
ai4ld search keyword "$session_id" --provider openalex --scope conference --source-id S183492911 --keyword-id machine-learning
ai4ld search keyword "$session_id" --provider openalex --scope preprint --search-exact 'machin* AND learning' --limit 10
```

| 范围 | 生效条件 |
| --- | --- |
| `journal` 按号码 | 未指定列表时使用默认号码。`--issn` 临时替换整个列表。空范围返回 `empty_scope: true`，不发请求。有范围但线上无结果时，已查组显示 `total: 0`。复核期刊主出版位置的 ISSN 或 eISSN，排除提交稿。 |
| `journal` 按来源 | 用 `--source-id` 选择一个或多个已关注期刊，包括暂时缺号的期刊。按[主出版位置](https://help.openalex.org/data/works/attributes/)的 Source ID 和期刊类型复核，排除提交稿和仅次要位置符合的记录。 |
| `conference` | 用 `--source-id` 显式选择一个或多个已配置的会议，优先取合格主位置，再按位置顺序取首个合格会议位置，排除提交稿。一次命中最多产生一个候选，其他位置保留为发现线索。 |
| `preprint` | 单独过滤并复核预印本类型。会议和预印本均不使用期刊列表。 |

按期刊 ID 查询整刊，只用本次选定的 ID，不附加默认号码。即使仅为 Nature 选用了纸本号码，按 ID 也能检出该刊电子版。号码与 ID 不能同时指定，即使 `--issn` 后没有值。提交时仍须有相符的期刊身份依据。可从 `config sources show` 的 `journals` 选取 ID，在同一调查中沿用条件先统计再取回书目。例如已关注 Nature 时可执行

```sh
ai4ld search count "$session_id" --provider openalex --scope journal --source-id S137773608 --keyword-id machine-learning
ai4ld search group "$session_id" --provider openalex --scope journal --source-id S137773608 --keyword-id machine-learning --group-by publication_year
ai4ld search keyword "$session_id" --provider openalex --scope journal --source-id S137773608 --keyword-id machine-learning --limit 20
```

三类检索均使用 OpenAlex core 语料，排除附属内容。可省略文本只用过滤条件。按[原生检索规则](https://help.openalex.org/api/searching/)，`--search` 使用词干处理，`--search-exact` 保留词形并支持 `machin*` 和 `wom?n`，通配符前的单词片段至少三个字符。两者互斥，均可使用大写 AND、OR、NOT、括号和引号。日期上下界都含当日。已知标识用 `--keyword-id machine-learning`、`--topic-id T10283`、`--primary-topic-id T10283`，同一字段多值取并集，字段间取交集。

[原生排序](https://help.openalex.org/api/sorting/)可用逗号组合，如 `--sort publication_year:desc,cited_by_count:desc`，显式字段省略方向为升序。支持字段依据 [Works 属性表](https://api.openalex.org/properties/works) 的 sort 能力，`created_date` 和 `updated_date` 需要相应权限。文本检索省略排序时默认按相关度降序，`relevance_score` 需要文本条件。相关度跨页可能重复或遗漏，`relevance_paging_risk` 提醒即使计数相符也无法保证覆盖所有命中。

默认同步，`--background` 可交由服务继续执行。`search show` 分开保存请求 `query` 和提交时的 `effective_scope`，修改配置不会改写历史。按[单字段 OR 上限](https://help.openalex.org/api/filtering/)及编码后请求长度拆分，在来源顺序内逐组读取，组内保留原生顺序。各组 `filter`、`total`、`retrieved` 分别表示原生条件、已知上游总数和原始取得量，未查组 `observed_at` 为 0、`total` 为 null。不同组可重叠，不能相加推算全局总数。

`search keyword --limit N` 限制跨页、跨组取得的原始行数，重复和范围复核未通过的行都占用名额。前组可能用完全部名额，后组完全未查。`limited: true` 表示由此提前停止，结果不保证是全范围排序的前 N 篇。`search results --limit` 只调节显示页长。省略取得量会继续[游标分页](https://help.openalex.org/api/paging/)，续页需要 Key。若遇访问限制、超时、游标无进展、总数变化或取消，可在 `groups[].problems` 查看原因。已保存的页仍可查阅。

## OpenAlex Count

```sh
ai4ld search count "$session_id" --provider openalex --scope journal --issn 0028-0836 1476-4687 --from 2024-01-01 --to 2024-12-31
ai4ld search count "$session_id" --provider openalex --scope preprint --search-exact 'machin* AND learning' --topic-id T10283 --background
ai4ld search wait "$search_id"
ai4ld search show "$search_id"
ai4ld search counts "$search_id" --offset 0 --limit 25
```

`search count` 使用与 OpenAlex Keyword 相同的 core 语料、范围、日期、文本和词项过滤。可省略文本，不接受书目排序或取得量上限。每个原生请求只取[第一页](https://help.openalex.org/api/paging/)的[至多一个 Work ID](https://help.openalex.org/api/selecting-fields/)，检查响应与 `meta.count` 是否相符。查询不取书目，不生成候选。上游匹配的 Work 数与本地复核出版位置、版本和候选归并后的数量可能不同。

一次 Count 只记一条历史。`search show` 保留原始 `query` 和提交时的 `effective_scope`。`aggregate.planned` 是计划请求数，`verified` 是已核实计数的请求数。空范围记 `empty_scope: true`，不发请求，`aggregate.work_count` 为 null。非空范围实际查无结果时为 0。`search counts` 按顺序列出每个已结算请求的参数 `params`、时间 `observed_at_ms`、分项 `work_count`、核对用的首个 `sample_work_id` 和 `problem`，`--limit` 只控制本地回读页长。

[每个字段一次最多用 OR 连接 100 个值](https://help.openalex.org/api/filtering/)。拆分后，只有全部分项核实且非零部分互斥时才合计。例如一个 [Work](https://help.openalex.org/data/works/attributes/) 至多有一个主出版来源和一个 Primary Topic。只按互不相交的期刊 Source ID 或主主题拆分时可以相加。同刊多个 ISSN、多个会议位置、Keyword 或 Topic 可能让同一个 Work 在不同请求中命中。若不同请求实际返回相同的首个 Work ID，即使主主题条件互斥，也会报告 `duplicate` 并保留分项。无法排除重叠时，状态为 `partial`，`aggregate.possible_overlap` 为 true，总量为 null。超时、访问受限、预算耗尽或取消时同样保留已核实的分项，总量未知。

## OpenAlex Group

```sh
ai4ld search group "$session_id" --provider openalex --scope journal --issn 0028-0836 --from 2024-01-01 --to 2024-12-31 --group-by publication_year,type --group-limit 5
ai4ld search group "$session_id" --provider openalex --scope preprint --topic-id T10283 --group-by primary_topic.id --sort cited_by_count.mean:desc --include-unknown
ai4ld search group "$session_id" --provider openalex --scope preprint --search-exact 'machin*' --group-by topics.id --all-groups --background
ai4ld search wait "$search_id"
ai4ld search show "$search_id"
ai4ld search group-pages "$search_id" --offset 0 --limit 10
ai4ld search groups "$search_id" --offset 0 --limit 25
ai4ld search groups "$search_id" --part 1
```

当同一字段的分组键与主主题或期刊主来源过滤条件冲突时，`out_of_scope` 标明该分项无法核实。分项结果仍可查阅，不能据此合计 Work 总量或全局排名。

Group 沿用 Count 的语料和全部[过滤条件](https://help.openalex.org/api/filtering/)，直接统计 OpenAlex Work，不取书目，不产生候选。每次 Group 在调查中保存一条历史。原始查询见 `query`，例如 `--sort` 记作 `group_sort`，提交时的生效范围见 `effective_scope`。

用 `--group-by` 按顺序给出一至三个[支持 group_by 的 Works 字段](https://api.openalex.org/properties/works)，用逗号分隔。布尔字段（如 `has_doi`）和主题层级字段（`primary_topic` 或 `topics` 下的 `domain.id`、`field.id`、`subfield.id`）只能单独使用。默认隐藏未知值，`--include-unknown` 请求每层包含未知值。按[原生 Group 规则](https://help.openalex.org/api/grouping/)，各层默认按 `count:desc` 返回前 25 组。可选 `count:asc`、`key:asc`、`key:desc`，或按数值字段的 `mean`、`sum`、`min`、`max` 升序或降序排列。返回的统计量保留原名，例如 `mean_cited_by_count`。

`--group-limit N` 作用于顶层及每个父组下的子组，按[分页文档](https://help.openalex.org/api/paging/)支持的范围取 1 至 100。上游仍可接受的旧页长不作为依赖。默认不续页。只有可分页的单字段分组可以用 `--all-groups` 请求完整分布，此时每页最多 100 组，按原生键序取到 `next_cursor` 为 null，与 `--sort` 和 `--group-limit` 互斥。布尔分组和多层分组不能用游标。续页[需要 Key](https://help.openalex.org/api/authentication/)。缺少 Key、超时、预算耗尽、取消、计数变化或游标无进展时，已经核实的页可以继续回读，不能把已取回的键序前缀当成计数排名。

- `search show` 中的 `aggregate.work_count` 是可核实的 Work 总量，`planned` 和 `verified` 按原生范围计数，同一范围的游标续页不重复累加。一个 Work 可以属于多组，不能用组内计数之和替代总量。空范围不会发请求，实际查无结果时总量为 0。
- `search group-pages` 按页给出原生范围序号 `part`（从 1 起）、请求参数、观测时间、本范围的 Work 总量、当页顶层组数 `groups_count`、顶层截断风险 `limited` 和未完成原因。布尔字段有时一次返回真、假两组，展示时仍按指定数量截取。概要中的 `retrieved` 为原生页返回的顶层组数之和，`valid` 是各分项保存的顶层组数之和。
- `search groups` 分页返回顶层分组，每组保留字段、原生键、显示名、计数及下级 `groups`，同名不同键分别列出。子组数见父组的 `groups_count`，父组的 `limited` 提示该层子组可能截断。概要的 `limited` 汇总各层。未知组标有 `unknown`，保留 `unknown`、数值哨兵 `-111` 等原生键。回读命令的 `--limit` 只调节本地页长。

单个原生范围直接回读已保存的组。拆分后，默认只返回可证实的全局分组，也可以用 `--part N` 单独读取分项。`aggregate.groups_count` 只在能给出所请求的全局结果时记录顶层返回组数。若非空范围可能重叠，无法相加得到总量。即使总量可靠，分项任一层可能截断（`possibly_truncated`）、同键显示名冲突或按数值统计量排序但未能核实全局次序（`unconfirmed_ranking`）时，也只保留各分项。原因见 `first_problem`。例如两份榜单的第一名各有 10 篇且主题不同，同一主题在两份榜单都以 9 篇排名第二。只合并各自第一名会漏掉合计 18 篇的全局第一，详见 [ADR 0020](../adr/0020-openalex-aggregate-evidence.md)。

## bioRxiv 与 medRxiv

```sh
ai4ld config sources set --biorxiv cell_biology --medrxiv "cardiovascular medicine"
ai4ld search interval "$session_id" --provider biorxiv --from 2025-03-21 --to 2025-03-28 --category cell_biology --limit 2 --background
ai4ld search wait "$search_id"
ai4ld search show "$search_id"
ai4ld search exact "$session_id" --provider medrxiv --doi 10.1101/2020.09.09.20191205
ai4ld search exact "$session_id" --provider biorxiv --doi 10.1101/339747 10.1101/2025.03.20.644333
```

两站使用[共同的 details 接口](https://api.biorxiv.org/)，无需凭据。执行服务对同一主机串行请求，按本地策略间隔至少一秒，共享限流冷却。每次查询由 `--provider` 指定平台，不提供任意文本 Keyword。默认同步，`--background` 返回的 `search_id` 可用于等待和回读。

`interval` 必须指定起止日期，含首尾，按平台实际发布日取得首版和后续修订。用 `config sources show` 查看分平台保存的关注类别。检索时可用 `--category` 显式选一个已保存或临时类别，空格可写成下划线。省略时不限类别。原始参数见 `query`，实际区间和类别见 `groups[].filter`，后续配置变更不改变该次范围。

`--limit` 截取原始行，重复、无效和范围外行都占名额。上游按页返回，`retrieved` 包括末页超出剩余额度的行，`included` 表示从起点按顺序纳入的原始行数，`valid` 仅计已核实的记录。例如总数 77、首批返回 30、限量 2 时，`retrieved` 为 30，`included` 为 2，`limited` 为真。未指定限量时按实际页长继续。已取得的有效页逐页保存。分页异常、无进展或取消时，按已纳入范围结算并保留局限。不同页可能含同一 DOI 的不同修订，因此在区间取数结束后统一核对声明、关联候选和更新已有文献。

`exact` 接受指定平台的一个或多个自身 DOI（`10.1101/` 或 `10.64898/`，不附修订号），按首次出现顺序去重。每项核对平台、DOI 和正整数修订号，保留各次修订及其入口。原生响应未提供总数时，`groups[].total` 为 `null`。首版 `date` 提供首次公开证据，后续修订不证明首发。当前书目取最新已核实修订，新版缺项不借旧版。原始类别和正式声明见 `discovery.rxiv`，`published` 中的正式 DOI 归目标记录所有。多次修订指向竞争目标时不分配归属。

## arXiv Keyword

```sh
ai4ld config sources set --arxiv cs.LG cs.CL physics.data-an
ai4ld search keyword "$session_id" --provider arxiv --category cs.LG --limit 2
ai4ld search keyword "$session_id" --provider arxiv --from 2024-01-01 --to 2024-01-01 --background
ai4ld search keyword "$session_id" --provider arxiv --search 'ti:"neural nets" OR (au:Vaswani ANDNOT abs:survey)' --category cs.LG --from 2017-06-01 --to 2017-06-30 --sort-by submittedDate --sort-order descending --limit 20
```

arXiv 只检索预印本，使用[公开 Atom API](https://info.arxiv.org/help/api/user-manual.html)，无需凭据。至少给出原生表达式、一个类别或提交日期的任一边界。可用 `config sources show` 查看保存的类别，用 `--category` 显式指定已保存或临时选取的类别。省略时不增加类别条件。期刊和会议范围不适用。

`--search` 接受字段、引号、括号和大写 AND、OR、ANDNOT。CLI 将整段表达式放在括号内，与 `cat:` 和 `submittedDate` 取交集。日期按 GMT 从下界的 00:00 到上界的 23:59，含首尾两天。只指定一端时，缺少的下界用 1991-01-01，上界用 9999-12-31。`--sort-by` 可选 `relevance`、`lastUpdatedDate`、`submittedDate`，`--sort-order` 可选 `ascending` 或 `descending`。省略的参数交由上游决定。

默认同步等待，`--background` 在服务接管后返回。Keyword 和 Exact、补全共享单连接及至少三秒的请求间隔。用 `search show` 查看原条件、`groups[].filter` 对应的实际表达式、上游总量 `total` 和原始取得量 `retrieved`。每页至多 1000 条，按实际条数推进。`--limit` 按上游顺序跨页计数，重复、类别不符及标识异常的条目也占名额。`search results --limit` 只限制展示页长。

用户限量提前停止时返回 `limited: true`。未设限量时持续翻页，直至取完或遇到限制。超出 30000 条的原生窗口会报告 `native_window`。遇到重复页、空页无进展、起点不符或总量变化时，检查 `groups[].problems` 和已保存的结果。总量变化后 `total` 为 null。分页元数据矛盾的响应仍计入原始取得量，该页不生成候选。

用 `search result` 回读当时的修订、类别和声明，按编号在同一调查中发起 Exact 可继续核实。Keyword 的有效条目只确认实际返回的修订。选入后，尚未覆盖最新版时会按裸号补查。补全不增加调查历史。

## Web of Science Core Collection 期刊检索

先用 `access show` 核对所选机构和服务。缺少服务时执行 `ai4ld access add --carsi "Web of Science"`。无须预先准备或逐刊建立来源映射。非空范围会按需启动后台桌面宿主并访问机构服务。

准备服务只核实机构入口和实际落点，可能停在 Smart Search。发起检索时，AI4ld 直接进入 [Core Collection 高级检索](https://www.webofscience.com/wos/woscc/advanced-search)，核实原生检索控件后再提交。手动点击站点顶栏的 Advanced Search 可能打开 All Databases。

```sh
ai4ld search keyword "$SESSION" --provider wos --search 'TS=(deep NEAR/3 learn*) OR TI=(model?)' --issn 0028-0836 1476-4687 --from 2024-02-29 --to 2024-03-01 --background
ai4ld search status "$SEARCH"
ai4ld search wait "$SEARCH"
ai4ld search show "$SEARCH"
```

省略 `--issn` 使用提交时的默认期刊号码，显式列表替换默认值，空列表仅记录 `empty_scope`。查询保留字段、布尔、邻近和通配符语义，完整分组后与 `IS` 取交集。可同时指定起止日，按 `DOP` 包含首尾，同日使用单日条件。原生记录可能只有年月甚至年份，日期过滤不能保证逐日精度。

用 `query.search`、`effective_scope` 和 `wos.native` 对照原表达式、实际范围和高级检索条件。`wos.total` 是本次确认的命中数，未知时为 null。仅本次提交后原检索页仍显示本次表达式且出现明确无结果提示才记 0。正命中在同一结果文档上导出 Plain Text，`wos.batch` 记录本批的起止位置 `first`、`last`（从 1 起，含首尾）和区间控件说明给出的 `capacity`。显式 `--limit` 小于命中数时返回 `limited`，重复、无效、期刊范围外记录都计入限量。省略限量时按每批重新核实的上限连续导出至全部命中。`wos.batches` 保留已结算各批的区间、容量、取得量、有效量和问题。

若旧配置中存在多个 Web of Science 服务，检索报告 `wos_service_ambiguous`。请先核对各服务 UUID 和来源映射。有命中时直接从 Core Collection 结果页导出，无需读取检索式回显和排序按钮。能从结果地址识别排序时，`wos.sort` 记录其中的排序标识，否则省略。缺少提交回执、无法确认结果页，或导出时发现结果文档、结果集地址、排序路径或命中数已经改变，检索报告 `wos_result_unconfirmed`。

同步检索和独立等待期间，stderr 会报告介入请求。后台用 `search status` 查看 `wos.intervention`，按研究者选择将其 `id` 和 `revision` 传给 `ai4ld search present "$SEARCH" "$REQUEST" "$REVISION"`。处理原页或弹窗后由任务复核，也可以使用最新状态中的参数执行 `search review` 请求复核。中断同步检索请求取消，中断 `search wait` 只停止等待。

每批核实后即可排除或恢复待定。在途新增候选的选入返回 `search_in_progress`，不排队，已有候选沿用此前确认的证据。检索完成、后批失败或取消时统一核对已取得的 UT、DOI 和可用 PMID，冲突限制关联组。执行器失联时读取历史保留已提交的事实，明确选入再按当前归属核对。

`retrieved` 按原始记录计，`valid`、`confirmed`、`distinct_candidates` 分别反映有效记录、身份确认和去重候选数量。文件结构损坏或区间数量不符时只报告闭合记录数和 `wos_export` 原因，整批不进入筛选。用 `search results` 查看逐次出现，再用 `search result` 查看 `evidence.discovery.wos` 的位置和原生字段。结果文档被替换、字段或区间无法核实、下载来源或终态不明时停止。可用 `search cancel` 请求取消，再用 `search wait` 核实结局。

## PubMed 期刊检索

```sh
ai4ld search keyword "$session_id" --provider pubmed --search '"lung cancer"[ti] OR "Neoplasms"[MeSH Terms]' --from 2024-01-01 --to 2024-12-31
ai4ld search keyword "$session_id" --provider pubmed --search 'cancer[ti]' --issn 0028-0836 --limit 2 --background
ai4ld search show "$search_id"
```

`--search` 必填。词组、字段、布尔和 MeSH 条件作为完整操作数，与期刊和可选的出版日期 `[dp]` 取交集。日期含首尾两天，单边范围缺省端用 0001-01-01 或 9999-12-31。可省略 `--scope journal`。省略 `--issn` 使用提交时关注的 ISSN 和 eISSN。显式列表完全替换原范围，空范围记为 `empty_scope: true`，不发请求。原始查询和生效范围分别见 `query`、`effective_scope`。默认匿名访问，可经标准输入用 `config provider set ncbi-key` 配置。

按配置或传入顺序每组最多 100 个期刊号。ESearch 建立 History 后，每批最多 100 个 PMID，通过 WebEnv 和 query_key 取回 EFetch 书目。按 PMID 核对批次、恢复原生顺序并检查实际期刊，不能核实的项保留位置和问题。选入后，合格记录覆盖对应 PMID 的 EFetch 和 Summary。默认同步，省略取得上限时继续到取完或遇到限制。`--limit` 跨页、跨组按原始 PMID 位置计数，重复、缺失和范围不符均占名额。已提交批次的位置数见 `retrieved`，有效书目数和候选数分别见 `valid` 和 `distinct_candidates`。

[NCBI 的窗口说明](https://ncbiinsights.ncbi.nlm.nih.gov/2022/11/22/updated-pubmed-eutilities-live/)提到 10,000 条，实测 ESearch 会把该请求调整为 9,999 条。仍需更多记录时按出版日期分段，先查较早区间，段内沿用原生顺序。分段顺序见 `groups`，每组的 `filter` 是实际查询式。父组先列出，`total` 为父查询给出的总量，父样本不计入取得量。随后列出子区间及其批次结局 `targets`。不同日期段和期刊组可能重叠，各组总数不能相加。完整分段的 PMID 去重数量与父总量或父样本不符时，父组报告 `total_changed` 并撤销该总量。

`limited` 表示显式限量截断，`observed_at: 0` 表示未访问。单日仍超窗时取窗口内记录并报告 `native_window`。遇到 `missing_history`、`entrez_error`、`entrez_warning` 或批次缺失时，通过 `groups[].problems` 和 `search results` 复核受影响区间及已提交成果。存在这些问题时不能推断已取得全量。

## Europe PMC Keyword

```sh
ai4ld search keyword "$session_id" --provider europe-pmc --scope journal --issn 0028-0836 --search 'TITLE:cancer OR ABSTRACT:tumour' --from 2024-01-01 --to 2024-12-31 --limit 20
ai4ld search keyword "$session_id" --provider europe-pmc --scope preprint --search 'TITLE:cancer' --limit 2 --background
```

使用公开 REST 的 core 记录，无需凭据。必须指定范围。期刊检索按提交时配置的 ISSN 和 eISSN 查询，显式 `--issn` 列表全部替换配置。实际列表为空时记录 `empty_scope: true`，不发请求。每组最多 100 个期刊号，逐条核实期刊及出版角色。预印本固定使用 `SRC:PPR`，不接受 `--issn`，也不读取期刊配置。可单独按范围检索。原生表达式用括号整体保留，和范围及可选的 [FIRST_PDATE](https://europepmc.org/doc/EBI_Europe_PMC_Web_Service_Reference.pdf#page=56) 取交集。起止日期均含当日，未指定的一端用 `*`。上游可能估算不完整的日期。

默认同步，按组内原生顺序从 `cursorMark=*` 逐页读取。省略 `--limit` 时继续至取完或遇到限制。显式上限按跨页、跨组的原始行计数，重复和范围外记录同样占名额。`search show` 保留原始 `query`、提交时的 `effective_scope` 和各组实际表达式 `filter`。各组可能重叠，`total` 不能相加。未访问组的 `observed_at` 为 0。总量变化或超出预期数量时撤销该组总量，异常页不写入候选。游标停滞、异常响应或取消时保留已提交页，按 `groups[].problems` 复核未完成部分。

`search result` 回读当时的原始证据，`search candidate` 查看当前筛选决定，`library show` 查看已有 Paper 吸收的增量。可靠 core 记录可按来源键选入并满足对应键的查证，无需另跑 DOI Exact。

## 精查与接续调查

`ai4ld search guide` 在本地列出可用查询、必填参数、范围与限制。以下示例使用同一调查的 UUID。每次 `exact` 都向执行服务提交新的检索，默认同步等待，即使该目标在以前的检索中已经命中。等价的在途请求可以共用一次网络访问。

```sh
ai4ld search guide
ai4ld search exact "$session_id" --provider pubmed --pmid 31452104 35361970 --doi 10.1007/978-1-4939-9752-7_10
ai4ld search exact "$session_id" --provider europe-pmc --key MED:31452104 PPR:PPR97325
ai4ld search exact "$session_id" --provider europe-pmc --doi 10.26434/chemrxiv.5901226.v3
ai4ld search exact "$session_id" --provider arxiv --id 1706.03762v1 cond-mat/0207270v1 1706.03762
ai4ld search exact "$session_id" --provider pmlr --article pmlr-v300-hirose26a https://proceedings.mlr.press/v80/chen18h.html
ai4ld search exact "$session_id" --provider crossref --doi 10.1038/nature12373
ai4ld search exact "$session_id" --provider crossref --doi 10.1038/nature12373 10.1038/nature14539
ai4ld search exact "$session_id" --provider openalex --work-id W2146292423 W2741809807
ai4ld search exact "$session_id" --provider openalex --doi 10.48550/arxiv.1102.1523
ai4ld search exact "$session_id" --provider openalex --work-id W2146292423 --doi 10.1109/mcse.2011.37
ai4ld search history "$session_id"
ai4ld search show "$search_id"
```

PubMed Exact 接受一个或多个 PMID、PubMed 文章 URL 或 DOI，不套用期刊范围。先处理 PMID，再处理 DOI，各自按首次出现顺序去重。PMID 每组最多 100 项，直接 EFetch 并按实际 PMID 还原顺序。上游不提供可信总量时 `total` 为 null。DOI 各自用带引号的 `[aid]` 查询 ESearch。用 ESummary 核实唯一正式记录自身的 DOI，缺少直接 DOI 或类型不明确时继续查 EFetch。此时 `total` 和 `retrieved` 指 ESearch 的总量和取回的 PMID 数，不能据此推断已核实的条数。

`search show` 的 `groups[].targets` 按 PMID 或 DOI 给出结局。缺失、重复、应用错误、查询被改写、身份矛盾或多个竞争正式结果均不证明查无结果。原样精确短语的明确零命中可记为空。用 `search result` 查看各次证据。完整记录区分自身 ArticleIdList、有效 ELocationID、作者关键词、MeSH 主题与限定词、摘要段落、日期及参考文献。参考文献和关联版本的标识不归当前文章。参考文献不触发后续查询。明确的 PreprintOf 和 PreprintIn 声明可用于核对版本归属。

arXiv Exact 使用[原生 Atom API](https://info.arxiv.org/help/api/user-manual.html) 的 `id_list`，无需凭据，不套用期刊或类别范围。`--id` 接受新旧编号、带 `arXiv:` 前缀的编号和 `https://arxiv.org/abs/…` 链接。裸号取最新版，附 `vN` 则精查第 N 次修订。按首次出现顺序去重，每组最多 10 项，同一编号的不同目标分别请求。执行服务按[使用条款](https://info.arxiv.org/help/api/tou.html)共享单连接，间隔至少三秒。上游仍可能限流。

用 `search show` 核对 `targets[].arxiv` 和逐项状态，用 `search result` 核对当时返回的 `source.record_id`、`discovery.version`、落地页及 PDF 入口。`discovery.arxiv` 保留同次修订的类别、题名、署名、comment 和 journal_ref 等声明。遇到 `revision_mismatch`，`target` 是组内从 0 开始的目标下标，`returned` 是实际修订号或 null。错版、异常分页、未经确认的 404 或应用错误均不能确认查无结果。

Europe PMC Exact 通过[公开 REST 服务](https://europepmc.org/RestfulWebService)逐项查询 `core`，无需凭据，不应用期刊范围。每次选择 `--key` 或 `--doi`。用 `--key` 给出一个或多个 `source:id`，来源转大写，记录号区分大小写。MED 接数字 PMID，PMC 接带 PMC 前缀的数字编号，PPR 接带 PPR 前缀的数字编号。检索与补全共享本地单连接、每秒一次的访问节奏。

按首次出现顺序为每个规范键发一次查询。用 `search show` 查看 `targets[].europe_pmc` 和逐项结局。仅接受与目标的来源、记录号及 MED 的 PMID 或 PMC 的 PMCID 一致的记录。零命中且结果数组为空才能确认查无结果。非预期 HTTP 响应、应用错误、数量或身份矛盾均不形成空覆盖。

用 `--doi` 给出一个或多个 DOI。原始输入保留在 `query.doi`。规范化去重后，每个 `targets[].doi` 单独一组，按首次出现顺序执行，不限制取得量。用 `cursorMark` 翻页，核对 `hitCount`、游标进展、来源键和记录自身 DOI。仅唯一命中且 DOI 归记录自身时确认 DOI 覆盖。

若预印本和正式记录报告同一 DOI，或声明表明该 DOI 属于另一版本，组内报告 `ambiguous_doi`。可独立确认的原生记录按页保留，允许分别选入。首个未查完的结果可能显示 `unconfirmed_doi`。用 `search show` 和 `search candidate` 的 `problems` 查看最终争议、重复、总量变化、游标停滞或中断原因。未确认的 DOI 不分配给候选，不形成 DOI 覆盖。搜索期间不会据此给已有 Paper 补入部分别名。

`search result` 中的 `discovery.europe_pmc` 保留原生 DOI 拼写、关联编号、出版类型、声明和版本列表。`Preprint in` 指向预印本，`Preprint of` 指向正式发表。声明所指编号归目标所有。PPR 记录中的关联 PMID、PMCID 不能确认自身身份。只有原生 PPR 的版本列表中合格的 PPR 成员可以补入兄弟键。仅有新版编号时仍保留已有书目。查得新版书目后，旧版缺失或多出的字段不会拼入新版。首发日期及更正依据见 `library show` 的 `timeline`、`bibliography.dates` 和各修订的 `firstPublishDate` 证据。

PMLR Exact 使用[出版方公开文章页](https://proceedings.mlr.press/v300/hirose26a.html)，无需凭据，不套用期刊范围。只接受 `--article`，可混合完整的 BibTeX 键和规范文章 URL，按区分大小写的文章键去重并依次访问。每篇一组，`targets[].pmlr` 给出规范键，`total` 未知。检索、选入核验与补全共享单个并发请求和每秒一次的本地访问节奏。

核验会比对文章地址、BibTeX 键、出版者、卷、题名、作者顺序、会议及可得的 DOI。核验通过的文章没有 DOI 也可独立收录。`citation_publication_date` 提供出版日期，会议举行日期不作替代。仅保存归属明确的落地页和 PDF 入口。页面矛盾、非预期 HTML、访问失败和未经核实的 404 都保留为失败，未完成项可重试。

Crossref Exact 将输入中的 DOI 规范化并按首次出现顺序去重。任一 DOI 无效时整条查询在联网前报 `invalid_query`。精查不限制出版来源。执行服务按请求大小和原生过滤能力分组，依次读完各组，核对每条记录本身的 DOI。返回顺序可以与输入顺序不同。

规范化后有多个目标时，每页的结果、候选和进度即时可查。`pending_identity: true` 表示这次出现的版本归属尚待核对。已有候选继续使用此前确认的证据。查询结束时，系统跨页、跨请求组核对版本关系和当时的文献归属。冲突组的候选保留各自的证据，不向已有文献写入部分别名或书目。归并后仍可用在途取得的候选 ID 查看原始结果和筛选决定。

后页超时、访问失败或取消时，查看 `search show` 的 `state`、`groups[].problems` 和 `groups[].targets[].status`。未查完的目标不记为 `empty`。无关目标缺失不影响证据充分的增补。若版本声明指向本次未查完的 DOI，现有证据也无法核实该端的身份和角色，关联组保留原始结果，在 `conflict.reason` 中报告 `incomplete_evidence`，不写入有争议的身份、书目或查询覆盖。可以重新精查缺少证据的关联组。

执行器在结算前失联时，`execution_problem` 为 `executor_lost`。已保存结果上的 `pending_identity` 表示该次出现尚未核对。读取历史不会重放请求、自动选入或增补文献。此时可直接执行 `search select`，按该候选关联的已保存证据和当前所有者重新判断。仅选入成功且产生有效增量时才交付相应补全。未选的独立组保留原状，原检索仍记录失联。

同一调查可一次或分次精查不同修订的 DOI。例如

```sh
ai4ld search exact "$session_id" --provider crossref --doi 10.26434/chemrxiv.5901226.v3 10.26434/chemrxiv.5901226.v1
```

用 `search result` 查看 `evidence.source.record_id` 和 `evidence.relations`。Crossref 的 `is-version-of` 与 `has-version` 均能提供修订声明。`kind` 和 `target` 记录实际方向与目标，有登记方时 `asserted_by` 保留 `subject` 或 `object`。一端声明即可，两端均须另有自身直接身份和预印本角色，且整组没有竞争声明或身份冲突。单独查到一端时，声明不占用另一端 DOI。普通引用、评论和补充材料关系不能确认修订。

可继续在同一调查核对 ChemRxiv 的原生键和正式论文。

```sh
ai4ld search exact "$session_id" --provider europe-pmc --key PPR:PPR36064 PPR:PPR97325 MED:31012313
```

PPR36064 和 PPR97325 分别给出 v1、v3 的自身 DOI。两种来源无论先后，都可在 `library show` 的 `preprints[].revisions` 中按 `record` 核对相应键、编号和 DOI。只在版本列表见到 PPR97290 时，保留它的 v2 编号和键，不能据此填写 DOI 或认定该键已查。原生版本列表补入的首发日期及更正见 `timeline`。晋升后，预印本书目和各次查证的覆盖仍可从该条预印本的 `bibliography` 读取。

OpenAlex Exact 至少需要一个 Work ID 或 DOI。可同时使用两种标识，先查 Work ID，再查 DOI。Work ID 接受 `W` 加数字或 `https://openalex.org/W…`，忽略大小写。各类标识分别按首次出现顺序规范化并去重，查询不限制出版来源。[列表过滤](https://help.openalex.org/api/filtering/)按原生 OR 数量和编码后的请求长度分组，含过滤分隔符的 DOI 单独查询。续页需要 OpenAlex Key。返回的 Work ID 和顶层 DOI 分别与相应目标核对。

[OpenAlex 的 DOI 过滤](https://help.openalex.org/data/works/dois/)也能匹配其他位置。若同一 Work 的正式出版位置和预印本位置都明确给出各自 DOI，并能核实两者的类型，检索会呈现正式版候选，保留 `evidence.linked_preprints` 和各自的位置依据。例如按 `10.48550/arxiv.1102.1523` 查询 W2146292423 时，候选使用正式版 DOI `10.1109/mcse.2011.37`。`location_matches` 列出命中的 Work ID 和原位置下标。成功核实的预印本 DOI 查询可以完成，缺少预印本独立书目不会使 Complete 重复该查询。正式版的题名、作者、日期或摘要不会填到预印本记录上。

Select 可一次收录这些已确认的记录。若 Library 已有其中一版，Search 或 API Completion 可直接晋升或补入另一版，保留 UUID 和笔记。多个已有 UUID 或竞争声明仍报冲突。普通托管、数据集和归属未明的位置仅保留线索。仅命中这类位置时目标显示 `partial`，分组记录 `location_only`。完整响应可覆盖对应 Work，按 DOI 查得时还覆盖实际核实的 DOI。

用 `search result` 或 `search candidate` 查看 `evidence`。提供方记录号在 `source.record_id`，`discovery.openalex` 保留顶层 DOI、主位置与所选位置下标、各位置的标识、版本及来源。Work ID、Work 级 PMID 和 PMCID 仅作线索。缺少自身 DOI 的会议记录不能凭托管链接确认 PMLR 身份。`discovery.locations` 按原位置下标区分落地页与 PDF，`target` 为空时不能确定链接归属。预印本入口不能用作正式版 PDF。检索不下载材料。字段缺口见 `discovery.gaps`，不完整作者保留在 `partial_authors`。OpenAlex 日期按提供的精度保存，不证明首次公开。

同步命令返回一次检索的概要。用 `search_id` 读取 `show` 中的原始 `query`、各组生效的 `targets`、已知上游总数 `total`、实际取得量 `retrieved` 和限制 `problems`。目标的 `empty` 状态表示已确认无结果。未完成的分页不能证明未命中。时间为 Unix 毫秒。计数按整次检索累计。

| 字段 | 含义 |
|---|---|
| `retrieved` | 各组实际取得的原始行数，包含异常行 |
| `relations` | 保存的原始关系条目数，包括重复、缺标识和异常项 |
| `unresolved_relations` | 尚未关联到可信书目结果的条目数，包含只提供关系的查询 |
| `valid` | 通过目标核对并保留书目证据的行数 |
| `confirmed` | 有可靠身份且未发现归属冲突的行数 |
| `matched_papers` | 命中已有文献的不同 UUID 数 |
| `distinct_candidates` | 本次结果涉及的不同候选数 |
| `new_candidates` | 在这次检索中首次发现的候选数 |

`completed` 包括查无结果。已取得可用结果但仍有局限时返回 `partial`，退出 0 并在 stderr 给出警告。全部失败或收到 Ctrl-C 后取消时，命令退出 1，stdout 为空，诊断提供 `search_id`。执行服务按页提交，取消保留已提交的结果。可在另一目录通过 `history` 和 `show` 核查 `running`、`failed`、`cancelled` 或其他已保存状态。读取失败结局本身可以成功。

检索或补全接管后发生本地存储故障时，若仍能更新执行记录，`execution_problem.local_failure` 给出原因，进度以已提交结果为准。如果连执行记录也无法写入，恢复访问后只能按最后一次提交和执行器是否仍在判断，可能显示 `executor_lost`。

```sh
ai4ld search results "$search_id" --offset 0 --limit 20
ai4ld search results "$search_id" --first
ai4ld search result "$result_id" --abstract
ai4ld search candidates "$session_id"
ai4ld search candidate "$candidate_id" --abstract
```

- `results` 保留当时每次出现的顺序、候选和 Paper 归属。组、页和页内位置从 0 开始。附加 `--first` 只列出本次首次发现的候选所对应的首条结果。异常行可带 `problem`，没有合格证据时不建立候选。
- `candidates` 按首次发现顺序列出调查的当前候选、决定、书目概要和当前匹配的 Paper。新候选为 `pending`。已有 Paper 可以按原 UUID 吸收合格证据，单纯发现不会创建 Paper。文献删除后历史仍保留当时的 UUID。
- `result` 查看当次证据，`candidate` 查看当前候选和最近一次命中的证据。二者按需加 `--abstract` 读取摘要。历史、结果和候选列表默认跳过 0 条，返回至多 50 条。`--offset` 和 `--limit` 只控制本次展示，不影响联网取得量。

这些读取均不唤起执行服务。整体删除调查会撤回该调查的在途检索，并清除其历史、关系和候选。其他调查、共享文献和笔记继续保留。

### 逐项筛选候选文献

```sh
ai4ld search select "$session_id" "$first" "$second"
ai4ld search exclude "$session_id" "$second"
ai4ld search pending "$session_id" "$second"
ai4ld search candidate "$first"
```

三条筛选命令都接受一个或多个候选 ID，按给定顺序处理。再次发现同一文献会保留这次调查的决定。其他调查独立筛选。排除或恢复待定只改变本调查的决定，已收录文献仍能从检索取得可靠增补。选入不修改项目或科研文件。

可靠的直接身份或已核实的版本关系可归并候选。仅在归并时优先保留 `selected`，其次是 `excluded`、`pending`。之后可以通过任一原 ID 重新决定整篇文献的状态。同批重复操作只执行一次，回执的 `requested_ids` 列出不同的请求 ID，`candidate_id` 表示当前去向。用旧 ID 查看 `candidate` 时，`original_results` 给出该 ID 当时关联的结果 ID，可用 `search result` 复核各次证据。整篇文献的 `decisions` 保留决定时间、请求及当时的候选、结果和 Paper UUID。对选入记录，`paper_exists` 表示当时的文献是否仍在库中。

`match_status` 表示当前匹配情况，取值为 `clues_only`、`unmatched`、`matched` 或 `conflict`。当前匹配的 UUID 见 `paper_id`。删除文献后，历史选入及旧引用仍指向原 UUID。读取和重新发现不会重建文献。再次明确选入时，按当前库中情况复用或新建，旧笔记和旧引用不会迁移。

`select` 在提交每一项时重新核对候选和当前文献库。缺少可靠直接身份的 OpenAlex 会议候选，如果所选会议位置带有 PMLR 文章 URL，执行服务在选入时查证官方文章页，比对规范化题名、会议和已有的完整有序作者。无需另行提交 Exact，Work 顶层的预印本 DOI 不能充当会议论文的标识。其他 OpenAlex Work 线索仍按需精查并核对出版位置。核验结果可从 `search candidate` 读取，`search result` 保留发现时的证据，内部查证不增加检索历史。新建文献须有可靠直接标识和可用题名。若一项包含多条合格预印本，按首次发现顺序收录，保留各自的书目。

命令成功时返回 JSON 数组，即使部分候选未选入也退出 0。请逐项读取 `outcome`。

- `created`、`reused`、`supplemented`、`promoted` 分别表示新建、复用、增补和晋升，均返回 `paper_id`。
- `insufficient_evidence` 表示证据不足，`verification_unavailable` 表示无法通过执行服务查证，`verification_failed` 携带具体查证问题。`conflict` 提供冲突原因和各标识当前的归属。`not_found` 表示本调查没有这个候选。失败项保留原决定，不影响其他成功项。
- `search_in_progress` 表示该候选在尚未结束的多目标 Crossref 精查中首次出现。选入保留原决定，不查证、不交付补全，也不会自动重试。其他项正常处理。此时可排除或恢复待定，查询结束后可再次明确选入。
- `excluded` 和 `pending` 表示排除或恢复待定。调查不存在时整条命令失败，退出 1。

批量筛选遇到本地存储故障时，命令退出 1，stdout 为空。stderr 保留此前的交付警告，错误诊断含 `session_id`。若在逐项处理期间失败，`failed_id` 标明失败的请求 ID，`settled` 列出此前已结算的回执。

首次收录或后续选入、检索带来新增适用目标时，文献变更和补全责任同时保存。选入回执中的 `completion_id` 和 `delivery` 表示本次补全和交付情况，无新增责任时为空。若同批晋升归并前后分别产生了补全责任，后续交付列在同一回执的 `additional_deliveries` 中。接管成功后即可取得文献 UUID，无需等补全结束。交付受阻或无法确认时保留已收录结果并给出警告。检索概要的 `first_delivery_problem` 给出首项交付问题的补全 ID。用 `completion history "$paper_id"` 查看各次结局，必要时用 `library complete "$paper_id"` 补查 API，或用 `library web-complete "$paper_id"` 单独访问文章页。单纯重选和其他联网操作不会重放遗留任务。整体删除调查会停止后续筛选和在途查证，已经提交的文献、笔记和补全继续保留。

### 用 PubMed 追踪引用与相似文献

```sh
ai4ld search citation "$session_id" --provider pubmed --pmid 35361970 --direction references --limit 2
ai4ld search citation "$session_id" --provider pubmed --pmid 35361970 --direction citations --limit 2
ai4ld search related "$session_id" --provider pubmed --pmid 35361970 --limit 2
ai4ld search relations "$search_id"
ai4ld search results "$search_id"
```

每次指定一个 PMID，不限期刊。默认同步，可用 `--background`。匿名访问或从标准输入运行 `config provider set ncbi-key`，带 Key 时使用表单 POST。ELink 与 EFetch 共用 Entrez 的访问节奏和冷却。

`references` 查种子引用的文献（`pubmed_pubmed_refs`），`citations` 查引用种子的文献（`pubmed_pubmed_citedin`）。`related` 沿用 `pubmed_pubmed` 的推荐顺序。相似性不证明引用或版本关系。这些关系本身不创建 Paper，也不触发补全。

`retrieved` 是 ELink 剔除自指后返回的关系数。默认纳入整份列表。`--limit` 按原始顺序截取，重复、缺少 PMID 和查证失败的条目都占名额。`limited` 表示显式截取，`included` 和 `relations` 记录实际纳入数。`groups[].total` 仅描述本次可见列表。参考文献和相似文献达到 [NCBI 公布的关联上限](https://www.ncbi.nlm.nih.gov/entrez/query/static/entrezlinks.html)（分别为 5000 和 500，含自指），或施引文献达到 5000 条风险阈值时，报告 `possibly_truncated` 并将总量留空。

先保存关系，再按每批至多 100 条关系去重请求 EFetch。用 `search relations` 查看原始位置 `index`、种子 `seed`、端点 `pmid` 和问题。自指会使位置不连续。核实的书目按出现顺序进入 `search results`，每次出现通过 `result_id` 和 `relation` 对应原始关系。有效文献行数 `valid` 可多于候选数。缺失项保留在关系中，后续可按 PMID 主动精查。

### 用 Europe PMC 查证引用端点

```sh
ai4ld search citation "$session_id" --provider europe-pmc --pmid 31452104 --direction references --limit 2
ai4ld search citation "$session_id" --provider europe-pmc --key MED:31452104 --direction citations --background
ai4ld search relations "$search_id" --offset 0 --limit 10
ai4ld search results "$search_id"
```

用一个来源键或对应 MED 的 PMID 查参考文献（`references`）或施引文献（`citations`）。公开 REST 无需凭据，不限期刊，与 Europe PMC Exact 和补全共享访问节奏。默认同步取完。检索的 `--limit` 按上游关系顺序截取，重复、未匹配和缺少标识的行都占名额。整轮保持相同页长，`retrieved` 包括末页超额行，`included` 和 `relations` 只算截取范围。读取时的 `--limit` 只控制展示。

`search relations` 先保存原始行 `raw`、种子、方向及位置。`page_number` 是从 1 开始的请求页码，`page` 和页内 `index` 从 0 开始。核对响应种子、方向、页码、页长或总量失败时保留前页。优先按合格来源键核实 core，缺键或 `match=N` 时可按 DOI 查证。每条关系的 `verification_results` 列出查得的文献结果 ID，结果的 `relation` 指回原位置。只有唯一确认的端点才有 `result_id`。查证失败或 DOI 归属有争议时计入 `unresolved_relations`，可独立核实的记录仍可筛选，不分配争议 DOI。一条原始关系可以对应多条有效结果，核验不占关系限量。引用本身不建库，也不递归检索。

### 用 OpenCitations 追踪引用两端

每次用 DOI、PMID 或 OMID 指定一项种子，支持 `--background`，不应用关注来源。OMID 使用 `br/` 加数字，保留前导零。`references` 检查种子是否位于 `citing` 端，列出种子引用的文献。`citations` 检查种子是否位于 `cited` 端，列出引用种子的文献。

```sh
ai4ld search citation "$session_id" --provider opencitations --doi 10.7717/peerj-cs.421 --direction references --limit 3
ai4ld search citation "$session_id" --provider opencitations --pmid 33817056 --direction citations
ai4ld search citation "$session_id" --provider opencitations --omid br/06101801781 --direction references
ai4ld search show "$search_id"
ai4ld search relations "$search_id" --offset 0 --limit 20
```

Index 一次返回整个数组。`groups[].total` 记录原始数组长度，未取得有效响应时为 `null`。`--limit` 按原生次序截取，默认不限。`retrieved` 记录实际保留的条目数，`limited` 表示有后续条目被截去。关系的 `group`、`page` 和 `index` 从 0 起，展示分页不改变原位置。重复 OCI、错误种子、缺失端点、缺失 OCI 或异常项会占用名额，见 `problem`。种子错位的条目不能证明该方向的引用。

`oci` 标识引用本身。`citing` 和 `cited` 分别保留原文 `raw` 与有序 `identifiers`，同一端可有多个 DOI。`creation` 和 `timespan` 保留服务给出的日期精度与间隔。`journal_sc` 和 `author_sc` 分别表示期刊和作者自引，`false` 表示明确否定，`null` 表示未知。

有效空数组和仅有关系的检索均可完成。OpenCitations 不自动查证端点，文献结果和新增候选数均为零，也不触发入库或补全。若在被引端看到 `10.7717/peerj-cs.163`，可主动执行 `ai4ld search exact "$session_id" --provider crossref --doi 10.7717/peerj-cs.163`。这次查证有独立的 `search_id`，原检索的关系和未解析数保持不变。

### 沿 OpenAlex 引用链或相似性继续检索

每次查询指定一个种子。用 `--work-id` 核对返回的 Work ID，或用 `--doi` 核对顶层 DOI 或明确关联的预印本 DOI。仅命中普通托管位置时不能确认种子。查询不受关注来源限制，支持 `--background`。种子核实、分批取证和重试都属于同一次检索。

```sh
ai4ld search citation "$session_id" --provider openalex --work-id W2741809807 --direction referenced-works
ai4ld search citation "$session_id" --provider openalex --work-id W2741809807 --direction cites --limit 101
ai4ld search citation "$session_id" --provider openalex --doi 10.7717/peerj.4375 --direction raw-references
ai4ld search related "$session_id" --provider openalex --work-id W2741809807
ai4ld search relations "$search_id" --offset 0 --limit 20
```

| 入口或方向 | `basis` | 端点含义 |
|---|---|---|
| `referenced-works` | `referenced_works` | 种子引用的 Work。列表达到 5,000 项或与声明数量不符时提示可能截断。 |
| `cites` | `cites` | 引用种子的 Work。按 [Works 游标](https://help.openalex.org/api/paging/)翻页，续页需要 Key。总数取自该查询的 `meta.count`。 |
| `raw-references` | `raw_references` | 种子的[原始参考条目](https://help.openalex.org/data/works/references/)。上游一次返回整份列表，逐项保留 `raw_reference_string`、`raw_doi` 与可空的 Work ID，不生成候选。 |
| `related` | `related_works` | 最多十个[相关 Work](https://help.openalex.org/data/works/attributes/)，仅表示相似性。 |

发起查询时的 `--limit` 限制原始关系数，默认不限。重复、缺少标识和未解析的条目都占用名额。整份返回的数组按原顺序截取后再解析，`limited: true` 表示仍有条目未取。原始条目的 DOI 可能不同于所链接 Work 的 DOI，多条原始记录也可能对应同一 Work。两种出向列表的下标不能直接对齐。

用 `search relations` 分页读取已保存关系，`index` 从 0 起，`direction` 为 `outgoing`、`incoming` 或 `related`。有 `result_id` 时可用 `search result` 核查书目，`problem` 标出未解析原因或证据缺口。`search show` 的组内 `targets` 首项给出已核实的种子 Work ID，后续项记录分批查证的目标。只有关系事实时仍能复读，关系本身不会创建 Paper 或证明版本归属。

### 在后台检索

加上 `--background` 后，执行服务接管检索，命令返回含 `search_id` 的概要。关闭提交终端后仍可从任意有效目录接续。排队、Provider 冷却、重试和结算期间，服务会继续执行。

```sh
ai4ld search exact "$session_id" --provider crossref --doi 10.1038/nature12373 --background
ai4ld search status "$search_id"
ai4ld search wait "$search_id"
```

`delivery` 表示提交进度。`recorded` 表示查询已保存，`accepted` 表示服务已接管。若丢失回执，命令会核对持久记录。无法确认接管时，提交命令退出 1，诊断保留 `search_id`。可用 `status` 或 `history` 核查 `delivery: unconfirmed` 和 `execution_problem: handoff_failed`。

`state` 表示执行进度或结局。接管后为 `running`。`wait` 等到检索结束，与 `status` 返回相同格式的概要。后台提交和读取均可成功退出，即使执行结局为 `failed` 或 `cancelled`。若执行器失联且没有最终结算，已取得记录时显示 `partial`，否则显示 `failed`。`execution_problem` 为 `executor_lost`，`finished_at_ms` 保留空值。可通过 `show` 和 `results` 查看已提交的页面。

对 `wait` 按 Ctrl-C 只中断本次等待，退出 1 并报告 `search_interrupted`。要取消剩余检索，请运行 `ai4ld search cancel "$search_id"`。`accepted: true` 表示执行器已收到取消请求，最终结局以 `wait` 为准。已结束的检索返回 `accepted: false`。中断同步检索会请求取消本次检索。其他等待者和共享同一请求的其他检索仍可继续。

## 查询共享文献库

本机所有项目共享同一份文献库，存放在 `~/Library/Application Support/AI4ld/library.sqlite`。研究者可在任意有效目录查询已收录的文献。相对的 `-C` 或 `--directory` 以进程当前目录为基准。查询无需项目索引、工作区笔记或执行服务。

```sh
ai4ld library list
ai4ld library sources
ai4ld library list --source S137773608
ai4ld library list --source arxiv
ai4ld library list --source unresolved
ai4ld library show 'https://doi.org/10.1234/Paper.7'
ai4ld library show 'pmid:2991' --abstract
ai4ld library show 'MED:2991'
ai4ld library show 'arxiv:2301.01001v2'
ai4ld library show 'pmlr-v300-hirose26a'
ai4ld library show 'c0452074-63ab-4204-b9c2-555d4bd7b8aa'
```

`list` 按收录时间从新到旧返回 JSON 数组，每项包含稳定的文献 UUID（`paper_id`）、题名（`title`）和主要身份（`primary_identity`）。空库返回 `[]`。

`library sources` 每组返回来源标识 `source`、已知名称 `name` 和篇数 `count`。把 `source` 传给 `library list --source` 就能按同一规则列举该组文献。有效标识在库中没有对应文献时返回 `[]`。两个命令都只读取本机保留的出版事实，每次按当前证据判断归属，无需安装名录。

- 每篇 Paper 只计入当前书目对应的一组。期刊的多个号码不会重复计数。晋升后按正式版来源统计，正式版来源未决时计入 `unresolved`。
- 优先按核实的 OpenAlex Source ID 归组。若记录没有这类归属证据，凭原生平台直接标识可归入 `arxiv`、`biorxiv` 或 `medrxiv`。平台名称、DOI 前缀、PMLR 会议名称都不足以推断 Source ID。
- 缺少可靠标识或存在未消除的歧义时，单列为 `unresolved`。例如 `S7407053284` 和 `S7407061930` 共享 `2698-6752`，有明确出版位置的论文分别计入相应来源，仅有该共享号码的论文列为未决。不能将 ISSN 当作 `--source` 的值。

`show` 按 UUID 或任一已确认的直接标识精确读取一篇文献，另含全部直接标识（`direct_identifiers`）。`source_scopes` 首项对应当前书目，后续项列出其他预印本记录。各项的 `version` 对应该记录的 `primary_identity`，`source` 与分组标识含义相同。当前配置无法读取时，命令仍返回文献并报告警告，`source_scopes` 为 `null`。

| 字段 | 含义 |
| --- | --- |
| `followed` | 是否明确关注该期刊或配置了该会议 ID。单独选用号码或预印本类别不会据此建立来源身份。 |
| `observed_issn` | 该出版记录实际观测到的去重号码。各号码的载体和依据见 `publication_sources`。 |
| `selected_issn` | 明确关注该期刊时为它选用的号码，可以包含本条记录没有提供的同刊号码。 |
| `default_issn` | 本条记录的实际号码与当前默认期刊范围的交集。共享号码可能出现在未关注或来源未决的记录中。 |

例如只为 Nature 选用 `0028-0836`，一篇已核实归属 Nature 且仅提供 `1476-4687` 的文献仍显示 `followed: true`，`selected_issn` 为 `["0028-0836"]`，`default_issn` 为空。取消关注后，来源与计数都保留，先前检索的有效范围也不会改变。

有增量书目时，`show` 在 `bibliography` 中给出当前版本的有序作者、出版类型、出版来源和卷期页等信息。加上 `--abstract` 可同时读取已有摘要（`abstract_text`）。列表不含书目详情和摘要。

`bibliography.publication_sources` 逐条列出当前出版记录的来源依据。晋升后，这里只列正式版，各条预印本的依据仍在 `preprints[].bibliography.publication_sources` 中。删除原调查后可照常读取。

- 每项的 `source` 记录提供方、原生记录号和观测时间（`observed_at`，Unix 毫秒）。`value` 给出来源类型 `kind`、名称、已知的 OpenAlex `source_id`、版本或修订 `version`，以及这次观测的卷、期、页码和文章号。期刊、会议、预印本平台及其他来源分别标为 `journal`、`conference`、`preprint_platform` 和 `other`。
- `value.issns[]` 按号码及其角色保存。纸本为 `print`，电子版为 `electronic`，ISSN-L 为 `linking`，载体未明为 `unspecified`。同号可兼有多种角色。[OpenAlex 的号码列表和 ISSN-L](https://help.openalex.org/data/sources/attributes/) 分别记录，不按列表顺序分配载体。[PubMed EFetch](https://dtd.nlm.nih.gov/ncbi/pubmed/doc/out/250101/el-ISSN.html) 按 `IssnType` 和 `ISSNLinking` 区分。
- OpenAlex 位置见 `value.location`，其中 `index` 从 0 开始，`primary` 表示是否为主位置。若主位置未在返回的数组中找到，`index` 为 `null`。普通托管副本仅保留在发现线索中。PMLR 核实会议文章时，出版方事实与 OpenAlex 会议位置各自保留提供方和原生标识。Work 上另一预印本的 DOI 仍归该预印本。
- `bibliography` 中的 `source_name`、`issn`、`issns`、`source_id` 和卷期页是当前书目采用的字段。存在竞争来源时，请逐项核对 `publication_sources`。共享号码不能消除来源冲突，不相容的卷期页不会拼到一起。

有明确的 OpenAlex 来源 ID 或可靠号码时，`bibliography.source_attribution` 给出按本机当前证据核实的归属，各条预印本书目也分别判断。`basis` 为 `direct` 表示出版记录直接指明唯一来源，为 `issn` 表示所有号码都已完成查证，且只有一个相容来源。两种情况的 `source_id` 给出核实的 ID。若仍缺依据、只有空结果或存在竞争身份，`basis` 为 `unresolved`，`source_id` 为 `null`。`candidate_ids` 列出待核对或已确认的身份。新发现的竞争证据可以使原先按号码归属的文献转为未决。原始位置、卷期页、直接标识和既往查证记录仍保留。

字段的 `source` 与题名的 `title_source` 标明各自依据。引用数 `citation_counts` 按提供方分别保留较新观测，数值可以下降。`coverage` 只记录对具体目标和用途的可靠命中（`matched`）或确认无结果（`empty`）。缺少记录时不能推断查无结果。CLI 查询只读取本地证据。

`discovery` 按观测保留提供方的原始类型、版本、参考条目、未能完整解析的作者和链接线索。`gaps` 标明不完整的字段。`locations` 中的 `field` 和从 0 开始的 `index` 标识原位置，`target` 和 `version` 标明指向的记录和已知版本。PDF 和落地页链接只表示发现线索，不能证明已取得正文。

`show` 的 `timeline` 根据已保存的事件计算两个日期。没有合格证据的日期为 `null`。

- `publication_date` 是当前版本的书目日期。正式版采用出版或书目来源日期，仅有在线发表日期时采用该日期。晋升后不沿用预印本日期。
- `first_public` 是正式出版、在线发表和各条已确认预印本记录首次公开中最早的日期。普通来源日期、收稿、接收、会议举办、后续修订和未来日期均不能证明已公开。是否属于未来按本机当前日期判断。同一条预印本记录的后续修订明确早于声称的 v1 时，系统撤销该 v1 对首次公开日期的贡献并重新计算。先后不明时保留该证据。

日期保留原精度。能确定先后时取较早者，范围重叠时取更精确者。例如 `{"day":[2026,6,7]}` 优先于 `{"year":2026}`，而 `{"month":[2026,4]}` 早于六月七日。

`timeline.assessments` 逐条给出两个日期的判定。按 `version` 找到当前版本或对应的预印本记录，再用从 0 开始的 `index` 读取该版本的 `bibliography.dates`。其中 `source` 记录来源，`event` 保留原始日期、标签、精度及修订等限定。`selected` 表示采用，`replaced_by_native` 表示同版本原生出版或首次发布证据已替代该聚合日期，`contradicted_by_revision` 表示后续修订推翻了这条 v1 声明。同日的其他独立证据分别判断。

DOI 接受裸值、`doi:` 前缀及 `doi.org` 或 `dx.doi.org` 的 HTTP 和 HTTPS 链接。匹配时忽略首尾空白和大小写，保留后缀中的标点。其他可查标识见下表。

| 标识 | 示例 | 匹配规则 |
|---|---|---|
| PMID | `2991`、`pmid:2991` | 数字或 PubMed 文章链接 |
| PMCID | `PMC4087`、`pmcid:PMC4087` | PMC 前缀加数字，或 PMC 文章链接。仅链接中的编号可省略 PMC |
| WoS | `WOS:001` | WOS 前缀后接数字，或至少含一位数字的 15 位英数字登录号 |
| Europe PMC | `MED:2991`、`europe_pmc:MED:2991` | 来源和记录号均由英文字母或数字组成。仅来源忽略大小写。来源与其他前缀重名时加 `europe_pmc:` |
| PMLR | `pmlr-v300-hirose26a`、`https://proceedings.mlr.press/v300/hirose26a.html` | 完整文章键或出版方文章链接，可加 `pmlr:` 前缀。卷号和区分大小写的文章键必须一致 |
| arXiv | `2301.01001`、`arxiv:math.AG/0101234v2` | 新旧编号、arxiv.org 的 `/abs/` 链接或相应的 DataCite DOI（如 `10.48550/arXiv.2301.01001`） |
| bioRxiv、medRxiv | `biorxiv:10.1101/123456v2`、`medrxiv:10.64898/2025.12.07.123456` | 平台前缀和原生 DOI，末尾可带修订号。预印本自身的 DOI 也可按 DOI 查询 |

查询带修订号的标识会定位整篇文献。详情的 `preprints` 按收录顺序列出各条预印本记录。每条记录有自己的 `primary_identity`、`direct_identifiers`、`title`、`bibliography` 和已知修订（`revisions`）。预印本自身的 DOI 属于其直接标识，包括 arXiv 的 DataCite DOI。明确标为预印本时，可先凭 DOI 确认身份，平台标识和修订只在取得相应证据后补入。bioRxiv 与 medRxiv 的修订按平台区分。Europe PMC 原生 PPR 版本列表可以把多个记录键指向同一条预印本记录。不同修订可能各有 DOI。Crossref 的修订声明与原生 PPR 版本列表均可独立证明修订关系。`revisions[].doi` 只列实际取得的自身 DOI，未知修订号时省略 `version`。各次发布的原文入口见 `bibliography.discovery[].value.locations`。

`bibliography_revision` 标明当前书目所据修订。优先比较有依据的修订号，缺少可比较的编号时，若两次发布各自的 `posted` 日期范围不重叠且没有更强反证，可采用较晚修订的书目。新版缺项不从旧版补入。先后未明时保留首次取得的合格书目。关系方向和 DOI 后缀都不能证明先后。上述 ChemRxiv 两条记录分别有 2018-02-19 和 2019-03-28 的发布证据。只取得这两条未编号的 Crossref 记录时，书目来自较晚修订，`publication_date` 仍取该预印本记录较早的合格发布日期，`first_public` 缺少首发依据，值为 `null`。

Europe PMC 的 `Preprint of` 指明正式目标，`Preprint in` 指向预印本。PPR 的版本列表中出现 MED 或 PMC 键时，只有明确的发表声明指向该键，才用列表补充正式目标的证据。根据题名和第一作者相似性推断的链接只作线索，其原始 note 仍在 `discovery.europe_pmc.comments`。

预印本声明的正式版 DOI 见 `published_dois`，正式 PMID 和 PMCID 见 `published_ids`，正式版声明的预印本见 `bibliography.has_preprints`。声明本身不占用目标标识。多条有可靠直接身份的预印本明确指向同一正式 DOI、PMID 或 PMCID 且没有冲突时，即可共用 UUID 和笔记，正式记录取得前仍不能用声明中的标识定位文献。共同发表不能证明预印本互为修订或内容相同。后来取得可靠修订证据时，同一 UUID 下仅合并已核实属于同一预印本的记录。两条声明都指向尚未取得的第三次发布时，仍需核实该次发布的直接身份和角色。若存在竞争声明、版本冲突或多个已有 UUID，文献库保留原有归属。

一条声明可同时给出正式 DOI 和 PMID。同一条 Europe PMC 记录中彼此独立、尚无共同标识的声明在 `discovery.europe_pmc.separate_targets` 中分组保留，核实前不据此归并。若不同声明各自只给其中一项，在同一调查或文献库中有相同来源身份或规范化题名等配对线索时，选入前可按 PMID 定向请求 PubMed EFetch。内部核验不新增 Search。`publication.status` 为 `verified` 表示查回正式记录且自身 DOI 相同，`distinct` 表示两篇预印本对应的正式 DOI 不同。`unresolved` 的 `reason` 区分查询不可用（`efetch_unavailable`）、缺少自身 DOI（`missing_article_doi`）、缺少正式出版角色（`missing_article_role`）和核验未完成（`verification_incomplete`）。关系未决时合格记录可独立收录，日后可能发生 UUID 冲突。角色矛盾或多个已有 UUID 时不自动合并。

arXiv 各修订定位同一预印本。`bibliography_revision` 标明当前书目所据的修订。新版书目缺少的摘要或完整作者不会从旧版补入，单独出现的较高版本号和晚到的旧版也不会替换当前书目。`published` 提供首发证据，`updated` 对应实际返回的修订。新版更正首发日期后会重新计算时间线，旧依据标记为 `corrected_by_source`。不会按编号推造 DataCite DOI，也不会仅凭首发日期补入 v1。

仅有预印本时，`list` 和 `show` 采用首次收录的合格记录作为当前书目，题名、作者、摘要、主要身份和出版日期都取自这条记录。其他记录的可靠证据可以改变首次公开日期。取得正式版且版本声明、双方身份与出版类型均核实后，当前书目改用正式版，原 UUID 和笔记保持不变。正式版先收录时适用相同的归属规则。加上 `--abstract` 可查看各版本已有的摘要。

出版方确认的无 DOI PMLR 文章可以单独收录。选入时，OpenAlex 会议位置或文章相关材料中的明确 arXiv 线索可触发原生精查。没有跨站链接时，也可根据同一调查或文献库内的规范化题名、完整有序作者及会议年份声明查已知卷。内部核验沿用两家服务的访问节奏，不遍历其他卷或修订，也不增加 Search。可依次执行以下命令，候选 ID 取自两次查询结果。

```sh
ai4ld search exact "$session" --provider pmlr --article pmlr-v300-hirose26a
ai4ld search exact "$session" --provider arxiv --id 2604.07191
ai4ld search select "$session" "$article_candidate" "$preprint_candidate"
```

只有官方文章、完整卷的规范地址、会议和年份均经核对，且卷内规范化题名和完整有序作者唯一命中该文，才能采用同一次 arXiv 修订中的题名、作者和 `comment` 或 `journal_ref` 声明确认关系。完整且无冲突的旧修订仍可作证，不覆盖新版书目。已关联 arXiv 的正式记录补入 PMLR 键也要核验。成功时 `conference.status` 为 `verified`，两条记录共享 UUID 和笔记。`library show` 的 `bibliography.conference_match` 保留双方身份、所据修订、题名、作者、声明、会议、年份和卷地址。

`conference.status` 为 `unresolved` 时，本次明确选入的合格记录仍可独立收录。`reason` 区分原生查询不可用（`arxiv_unavailable`）、证据不足（`insufficient_evidence`）、卷访问失败（`volume_unavailable`）、卷内容无法确认（`volume_not_confirmed`）及核验未完成（`verification_incomplete`）。`uuid_conflict_possible` 提醒双方独立收录后可能发生 UUID 冲突。可重新选入以查证未决关系。相互竞争的正式目标或多个已有 UUID 导致 `outcome.conflict`，保留原归属和笔记。

题名、作者、ISSN、会议系列 Source ID 和 OpenAlex Work 不能用于精确定位文献。查无记录时报告 `paper_not_found`，文献库访问失败时报告 `library_store_error`，两者均退出 1。

## 自动补全

首次收录、书目换版（包括晋升）或首次获得适用的文章入口时，即使 API 已有覆盖，也检查当前书目的摘要。每轮新增 API 目标查证结束后，执行服务重新读取文献。即使部分查证失败，只要当前书目仍缺摘要且有可靠 DOI 或适用的原生文章入口，就在同一 `completion_id` 下接续[网页补全](#网页补全)。例如，arXiv 新版缺少摘要时访问新版，旧版的摘要不填入新版。

`completion status` 和 `completion wait` 的 `state` 描述整次任务。用 `api_state` 和 `web_state` 分别查看各阶段。API 已有覆盖时可以没有任何 `attempts`，未发起网页阶段时没有 `web_state`。一阶段取得成果而另一阶段失败时，整体为 `partial`。用 `attempts` 查 API 目标、查询覆盖和问题，用 `web` 查网页入口、介入需求和各项结果。执行器失联时查看 `execution_problem`，已经取得的证据仍可回读。

同一 Paper、版本和入口的并发自动访问共用一次采集，`shared_web_with` 指向负责采集的补全。取消一项不会撤销其他需求。等待包括适用的网页阶段，中断等待保留任务。`completion cancel` 受理后阻止后续阶段，实际结局以 `completion wait` 为准。下一轮即使只增加期刊号，仍缺摘要时也可重访。普通读取、无新证据的重选和重启不会触发重访。

## 网页补全

`library web-complete` 按 Paper UUID 单独访问当前出版记录的文章页。即使已有摘要也可查证日期和 PDF 线索。它不下载正文，不执行 API 补全。`library complete` 和 `library refresh` 仍只调用 API。

```sh
ai4ld library web-complete "$paper_id" --wait
ai4ld completion status "$completion_id"
ai4ld completion present "$completion_id" "$request_id" "$revision"
ai4ld completion review "$completion_id" "$request_id" "$revision"
ai4ld completion cancel "$completion_id"
ai4ld completion wait "$completion_id"
ai4ld library show "$paper_id" --abstract
```

省略 `--wait` 时，执行服务接管后即返回 `completion_id`。等待期间可从 stderr 的 `intervention_required` 或状态中的 `web.intervention` 读取请求标识与当前修订。研究者选择处理后才使用 `present`，在原页面或弹窗上完成验证。页面自动通过核实时会继续原任务，也可用最新修订请求 `review`。隐藏窗口不结束等待。网页操作期限为 10 分钟。Ctrl-C 只结束等待，`cancel` 的 `accepted` 表示已受理，最终结局看 `wait`。

`web.target` 保留网页阶段开始时确定的出版记录、修订及所用入口。优先采用可定位的 arXiv、bioRxiv、medRxiv 或 PMLR 文章页，其他记录按可靠 DOI 或适用的医学文献原生入口访问。没有入口时报告 `no_entry`，无法连接配套应用时报告 `host_unavailable`。网页身份不符、目标换版或原 UUID 已删除时拒绝写入。

临时文章页先使用现有文献浏览数据。仅确认登录阻断时，才按该出版记录的映射尝试一次服务准备。`no_default_service` 表示没有可用的默认映射，`choose_service` 列出需要研究者选择的服务，`shared_session_expired` 表示 CARSI 资源访问会话已失效。处理后可重新发起。普通 403 保留 HTTP 状态。取消单次补全不会撤回其他调用方的准备需求。

`web.abstract_result` 与 `web.dates_result` 分别说明各项结果。`already_present` 表示保留原摘要，`missing` 表示未采集到对应字段，`ambiguous` 表示有竞争内容，`invalid` 表示存在不合格字段。即使部分日期无效，合格的年、月或日仍保存在 `web.dates` 和相应书目中。用 `library show` 的 `timeline` 查看每项事件的采用依据。

同一次文章访问的 PDF 发现证据见 `web.pdf`，也可从 `library show` 中对应书目的 `discovery[].value.pdf` 回读。`target` 和 `revision` 标明出版记录和适用修订，`source` 记录入口和观测时间（Unix 毫秒）。`locations` 区分文章地址与 PDF 地址，`platform` 可提供已识别的 ScienceDirect PII 或 IEEE 文章号。

`coverage` 为 `found` 时已取得稳定的 PDF 线索，`missing` 表示所检查的字段中未发现，`partial` 表示仅取得部分证据，`failed` 表示 PDF 采集失败。没有 `web.pdf` 时未取得这项观测。查看 `limitations` 和实际保留的地址判断哪些线索可以复用。`refresh_document` 表示需要重新访问文章页。临时签名链接或表单不会保存为可直接访问的地址。发现线索不代表已获访问权限或已取得正文。

## 补全和刷新元数据

凭已有文献的 UUID 提交 API Completion。默认在执行服务接管后返回 `completion_id`，加 `--wait` 可在同次调用中等待结算。补全归属于该 UUID，独立于调查、项目和发起终端。

```sh
ai4ld library complete "$paper_id"
ai4ld library refresh "$paper_id" --wait
ai4ld library refresh "$paper_id" --doi 10.1038/nature12373
ai4ld library refresh "$paper_id" --reverse 10.3390/su16177745 --wait
ai4ld library refresh "$paper_id" --openalex-doi 10.7717/peerj.4375
ai4ld library refresh "$paper_id" --work-id W2741809807
ai4ld library refresh "$paper_id" --source-issn 1476-4687 --wait
ai4ld library refresh "$paper_id" --arxiv 1706.03762 --wait
ai4ld library refresh "$paper_id" --pmlr pmlr-v300-hirose26a --wait
ai4ld completion history "$paper_id" --limit 20 --offset 0
ai4ld completion status "$completion_id"
ai4ld completion wait "$completion_id"
ai4ld completion cancel "$completion_id"
```

具体出版记录有可靠 ISSN 或 eISSN，缺少明确的来源身份时，首次收录或取得新号码会自动按号查证。只有刊名时不触发查证。先核对已安装名录和本机证据，缺少可用结果才按号访问 OpenAlex。按名称、Source ID 或其他号码查到同一期刊，都不能证明本号码只有一家来源。查证独立于关注设置和调查历史。重选、普通回读和名录更新不会发起全库查证。

在 `completion history` 或 `completion wait` 返回的 `attempts` 中，`target.version` 标识出版记录，`target.provider` 为 `openalex`，`target.purpose` 为 `source`，`target.key.issn` 是规范化的目标号码。`source_lookup` 保留当次来源、版次或观测时间，以及缺失和冲突依据。`route` 区分本机证据复用（`known`）、名录（`registry`）和在线查证（`online`）。有来源时，可从 `sources[].observation.record_id` 区分直接查得的 S 编号和提供出版位置的 W 编号。

可靠命中或确认查无才形成对应记录和号码的 `coverage`。查证不完整、`ambiguous_source`、`source_conflict`、失败或取消时保留已有可靠覆盖。可用 `library complete` 补查缺口。指定 `--source-issn` 刷新时，优先重新读取本机名录，未安装或未命中时重新联网查证。即使另有直接来源 ID，也能刷新该记录此前已覆盖的号码。

已收录的预印本用 `PreprintOf` 或 `Preprint of` 明确指出正式 PMID 或 PMCID 时，补全分别通过 PubMed EFetch 或 Europe PMC 的 PMC 来源键查证。正式版用 `PreprintIn` 或 `Preprint in` 指出预印本 PMID 时，补全也会用 EFetch 查证。普通关联编号、推测性匹配、引用和相似性关系不会触发这类补查。声明本身不授予标识。确认目标自身标识、出版角色和归属后，才晋升或补入预印本。Europe PMC 将几个目标分列在没有共同标识的声明里时，需要同一正式记录的自身标识分别印证每组声明。遇到竞争声明、角色冲突或多个 UUID 时，查看 `attempts[].problem` 中的冲突依据。

即使目标尚未绑定，也可以用 `library refresh "$paper_id" --pubmed-pmid 123 --wait` 或 `library refresh "$paper_id" --europe-pmc PMC:PMC456 --wait` 重查适用的声明。`attempts[].target.version` 标明发起查证的记录，查实的书目和命中覆盖归返回的出版记录。多条预印本共同声明一个正式 PMCID 时，确认查无的覆盖分别归各条声明记录。EFetch 未返回所查 PMID 时仍保留缺口，可用 `library complete "$paper_id" --wait` 补查。内部补查不会增改原调查结果。

Europe PMC 对已确认的正式 PMID 查询 MED core，按明确声明查证 PPR。反查的 `reverse` 覆盖归正式记录和该 PMID，预印本的书目及 `core` 覆盖归预印本自身。确认零命中只关闭所查用途的缺口。缺少可用关系字段时反查为 `partial` 并报告 `missing_relation_fields`，失败或不完整的刷新仍保留旧覆盖。已关联预印本时默认不穷尽反查，仍可执行 `library refresh "$paper_id" --europe-pmc-reverse 31012313 --wait`。

Europe PMC 按来源键补全。已取回的完整 PPR core 满足对应键的查证，新增兄弟键另行补查。OpenAlex 的 PMCID 线索须有同一出版记录的 DOI 等独立标识可核对，查得的记录交叉核对一致才可补入身份。单独执行 `library refresh "$paper_id" --europe-pmc MED:31452104 --wait` 可强制重查适用键。失败时保留原有可靠覆盖和其他已核实成果。

`complete` 按出版记录补缺。PMLR 正式出版记录按文章键查证。合格的 Exact 或选入核验可满足该目标，缺少摘要或 DOI 不会重复触发查证。根据自身 DOI 向适用的 Crossref 或 OpenAlex 查证。正式版 `has-preprint` 指向 arXiv DataCite DOI 时，`relations` 保留规范化 DOI，`has_preprints` 保留 arXiv 身份。声明本身不占用该身份，也不会把平台标识提交给 Crossref。该预印本的 DOI 经核实成为直接标识后，可按 DOI 向 OpenAlex 查 Work，自动补全跳过该 DataCite DOI 的 Crossref 精查。仅知道 DOI 或 Work ID 不能证明已查。完整响应直接证实的 Work 可满足对应 Work 精查，见 `attempts[].satisfied`。字段截断时可再按 Work ID 取单条记录。仅通过托管位置关联的 DOI 保留位置线索，不取得该 Work 的完整覆盖，也不沿普通引用、相似文献或托管位置继续查询。

仅共享 DOI 前缀不能区分 bioRxiv 和 medRxiv。已有原生身份，或预印本自身的来源和文章入口能指明所属平台时，自动补查未覆盖的原生 DOI。区间查询只说明当次命中的修订。合格的 DOI Exact 可满足全修订查证，明确的 `no posts found` 和空列表可以确认该平台查无结果。未核实的空响应、404、失败或取消不关闭缺口。新确认的正式 DOI 可继续触发 Crossref 查证。

PubMed 的 `confirm_doi`、`summary` 和 `efetch` 分别记录正式 DOI 核实、指定 PMID 的概要和完整取回。已确认 PMID 可直接补查 EFetch。期刊正式记录仍缺摘要且没有已确认 PMID 时才自动按 DOI 查证。OpenAlex Work 的 PMID 线索可在已有摘要时触发 EFetch，须以同一出版记录的 DOI 或 PMCID 独立核实才写入。合格 EFetch 同时满足 Summary，反向仍需完整取回。DOI 核实时如已取得完整记录，不重复请求。额外满足的能力见 `attempts[].satisfied`。

选入指定 arXiv 修订后，仅在裸号尚无可靠覆盖时自动查证最新版。原生查询按编号分别记录裸号 `exact` 和指定修订 `exact:vN` 的覆盖。字段缺口见 `discovery.gaps`，查证成功后仍可能缺少摘要。正式记录明确声明的 arXiv 身份也会触发原生查证。OpenAlex 的 Work、预印本 DOI 和 arXiv 的原生查证各自判断覆盖。原生记录新增的正式 DOI 声明可继续触发 Crossref 查证。

已收录的预印本有 Crossref 修订声明时，补全按 `is-version-of` 或 `has-version` 指向的 DOI 向 Crossref 精查另一端。核实该修订的自身 DOI、预印本角色和归属后，才把 DOI 加入同一条预印本记录，并继续查证新出现的发表目标等。重复声明和循环不会重复触发同一查询。各修订 DOI 的 Crossref 覆盖、原生平台覆盖和书目缺项分别记录，内部查证不新增 Search。

例如仅选入 ChemRxiv 的 `10.26434/chemrxiv.5901226.v3` 后，可用 `completion history "$paper_id"` 查看另一端的补查结果。即使目标还未绑定，也可用 `library refresh "$paper_id" --doi 10.26434/chemrxiv.5901226.v1 --wait` 定向重查。冲突、异常响应和取消不会形成可靠空覆盖。用 `library complete "$paper_id" --wait` 接续未完成的目标。

正式版尚未关联预印本时，补全会用 Crossref 的 [relation.type 和 relation.object 过滤](https://www.crossref.org/documentation/retrieve-metadata/rest-api/rest-api-filters/)反查正式 DOI。每条结果都须有指向目标 DOI 的 `is-preprint-of`，还要核实预印本自身 DOI、类型和当前归属。正式版的 `has-preprint` 和预印本的 `is-preprint-of` 可触发对所指 DOI 的定向精查。精查与反查各自记录覆盖。已经关联预印本后仍接受新声明，默认不再主动反查。

DOI 身份始终按规范化值匹配，`bibliography.doi_spellings` 保留观察到的写法。OpenAlex DOI 查询和 Crossref DOI 精查各用一种规范拼写。Crossref 的 `relation.object` 实测可区分大小写，例如 `10.1364/OE.572415`。反查按原拼写、全大写和全小写去重请求，合并各页核验结果，一次反查只记一个目标。部分失败保留已确认的证据和问题，不记可靠空覆盖。`empty` 只表明所查拼写均无结果，不排除其他混合大小写或未索引的关系。

`refresh` 强制刷新全部适用目标，包括已有预印本时的反查。也可组合下面的选项，每项接受一个或多个当前适用的标识。

| 选项 | 目标 |
|---|---|
| `--doi` | Crossref DOI 精查，包括已有明确版本声明指向的 DOI |
| `--reverse` | Crossref 正式 DOI 反查 |
| `--openalex-doi` | OpenAlex 按自身 DOI 查 Work |
| `--work-id` | OpenAlex 按已关联的 Work ID 精查 |
| `--source-issn` | OpenAlex 按该出版记录待核实或已有覆盖的 ISSN、eISSN 查来源 |
| `--biorxiv`、`--medrxiv` | 按已确认或有可靠线索的平台刷新预印本自身 DOI 的全部修订 |
| `--arxiv` | arXiv 裸号刷新最新版，附 `vN` 重查已有对应精查覆盖的修订 |
| `--pubmed-doi` | 查证符合条件或曾经查证的期刊正式 DOI |
| `--pubmed-pmid` | EFetch 已确认的 PMID、版本声明中的正式版或预印本 PMID、具备独立核对依据的 Work 线索 |
| `--pubmed-summary` | 按已确认的 PMID 刷新 ESummary |
| `--europe-pmc-reverse` | 按已确认的正式 PMID 反查预印本 |
| `--europe-pmc` | 按已知来源键、版本声明中的正式 PMCID 或具备独立核对依据的 PMC 线索刷新 Europe PMC core |
| `--pmlr` | PMLR 按已确认的文章键或规范文章 URL 精查 |

普通读取、修改笔记和重启均不发起补全。每批写入时重新核实原 UUID 和记录归属。指定刷新只强制查询所选目标，执行期间新增的适用目标按补缺规则继续处理。已删除的文献即使以相同 DOI 重新收录，也不会接收原补全的迟到证据。内部查证不会在调查中新增 Search。

`delivery` 记录责任交付。已保存为 `recorded`，已接管为 `accepted`，交付受阻为 `blocked`，接管未确认则为 `unconfirmed`。无法确认接管时，显式提交退出 1，诊断含 `completion_id`。可用 `status` 或按提交顺序排列的 `history` 查看 `delivery_cause`。执行器失联时，`execution_problem` 为 `executor_lost`，保留最后可确认的进度。再次运行 `complete` 可查证剩余缺口。

`state` 记录实际进度或结局。成功读取结局时命令退出 0，即使执行结果为 `partial`、`failed` 或 `cancelled`。`current` 是最后登记的待处理目标，`attempts` 逐项列出已结算的目标、状态和原因。同一目标有多项问题时，首项在 `problem`，其余见 `additional_problems`。无缺口时 `state` 为 `completed` 且 `attempts` 为空。只有可靠命中 `matched` 或确认无结果 `empty` 才能形成相应版本、Provider、标识和用途的覆盖。部分返回、失败和取消不会清除已有覆盖。

Ctrl-C 只结束本次等待。要取消执行，请用 `completion cancel`。`accepted: true` 表示执行器已收到请求，最终结局以 `wait` 或 `status` 为准。

## 导入和读取共享原件

选入文献后，用回执中的 Paper UUID 指定归属。即使还没有摘要，也可以在任意有效工作目录导入本地普通文件。

```sh
ai4ld material import "$paper_id" body ./manuscript.pdf --version '预印本 v2'
ai4ld material import "$paper_id" supplement ./appendix.pdf
ai4ld material import "$paper_id" supplement ./data.csv
ai4ld material list "$paper_id"
```

`import` 默认等待执行服务完成关联，返回这次导入的材料。相对文件路径以 `-C` 指定的目录或进程当前目录为准。导入保留源文件，将独立副本放在共享应用数据目录的 `Documents` 下。移动源文件、删除原调查或更换项目不影响副本。导入和读取都无需启动浏览器。

每篇文献只有一份当前正文。正文文件须以五字节 `%PDF-` 开头，否则报告 `invalid_body`。已有正文关联时，即使文件丢失，普通导入仍会报告 `body_exists`，正在写入时可能报告 `material_busy`。每次导入补充材料都会创建独立的附件，PDF 附录、数据、代码、Office 文件和压缩包均可导入。

`list` 直接读取共享文献库，返回 `paper_id`、共享笔记是否有内容（`has_note`）及材料列表 `items`。各项字段与导入成功结果相同。

| 字段 | 含义 |
| --- | --- |
| `material_id`、`original_id` | 材料的稳定标识、本次关联的具体原件标识。 |
| `kind`、`filename`、`is_pdf` | 正文 `body` 或补充材料 `supplement`、文件名、按实际字节识别的 PDF 标记。 |
| `acquisition`、`source`、`version` | 本地导入为 `import`，来源为 `null`，可用 `--version` 说明版本。下载为 `download`，来源只保留最终站点的协议、主机和端口。版本未知为 `null`。书目补全和晋升不改写已有原件的版本。 |
| `version_evidence` | 获取正文的规则、出版记录、观测来源、字段和次序。仅在 `version_of_record` 为真时确认正式版，手填说明本身不构成证明。 |
| `availability`、`path` | `available` 时可从绝对路径读取文件。缺失 `missing`、无法访问 `inaccessible`、身份变化 `changed` 时路径为 `null`，保留获取记录。文件身份核对不检测原地改写。 |

源文件复制、原件发布、数据库关联失败分别可见 `material_copy_failed`、`material_publication_failed`、`material_association_failed`。目标 UUID 已删除时报告 `paper_not_found`。确认关联后，临时文件清理失败会保留成功结果，同步导入在 stderr 报告 `material_cleanup_failed`，任务记录保留警告。

### 按 Paper 获取正文

选入后可以立即请求正文。无需等待摘要或补全任务，也无需提供网址。普通选入和网页补全只采集线索，不会自动执行本命令。

```sh
ai4ld material body "$paper_id"
ai4ld material body "$paper_id" --wait
ai4ld material body "$paper_id" --repair "$material_id" "$original_id" --wait
ai4ld material body "$paper_id" --replace "$material_id" "$original_id" --wait
```

默认返回 `acquisition_id`，加 `--wait` 返回材料详情。已有可用正文时直接复用，包括手动导入的文件。原件缺失、无法访问或文件身份变化时，普通获取保留现场并分别报告 `original_missing`、`original_inaccessible` 或 `original_changed`。

用 `material list` 核对正文和原件标识。仅在确认文件缺失时使用 `--repair`。已有可用原件时可用 `--replace` 明确换件，**替换可能改变版本**。两者沿用正常选源，成功保留材料标识，生成新的原件标识和路径。新原件成功关联前旧件仍可用。执行期间不能移除或再次写入同一正文，可以独立操作附件或笔记。

期刊和会议论文按已确认的出版平台、文章地址及目标记录选择正文。优先尝试平台适用的 DOI 入口、已有 PDF 链接和可由可靠标识确定的直达地址。缺少平台或必要标识时按需查询 DOI Handle 或 Crossref。现有配置没有提供出版商专用 API 密钥和授权，获取正文不会要求补配这些服务。Crossref 提供的 `am` 表示作者接受稿，`vor` 表示正式版。任务按实际正文请求记录 `attempts`，查询登记信息、跳过重复链接和一次请求的重定向不另计来源。

入口返回中间页或引用导出时，任务直接从本次响应提取目标链接。阅读器、站点验证和登录恢复让其他可用的独立直达入口先试，接续时仍沿用原来的尝试序号。例如第二个来源失败后，第一个来源的阅读器仍可能取得正文。此时 `fallback` 为 `true`，应按 `pdf_accepted` 和最终原件的 `version_evidence` 核对结果。出版方入口直接重定向到文件站点或按同一出版记录的阅读器规则继续时，可以保留适用的版本依据。中间页另选文件时，即使文件位于同一站点，也不能直接沿用原文件的版本证明。

正文传输或任务页收到 429 或 503 和有效的 `Retry-After` 时，同一文献浏览会话中发往该响应来源（协议、主机和端口均相同）的后续请求按指示等待。换入口或另开材料任务仍需等待。已经发现且可用的独立来源可以先试。

已有文章线索可直接使用时不会重开文章。先尝试文章头部的 `citation_pdf_url` 和 `fulltext_pdf_url`，再按平台控件和文章区域确定正文入口。只有现有来源不足或失败时，才按需重新采集 PDF 线索。该访问不会补录摘要或出版日期。可复用的线索见 `library show` 输出中的 `bibliography.discovery[].value.pdf`。签名和表单字段只用于本次请求。

依赖当前文档的动作在原页执行。提交后收到登录页或丢失回执时不自动再次提交。需要研究者验证时可通过材料任务查看介入请求。自动认证恢复按当前出版记录的服务映射执行，同一次获取的各来源共享一次机会。

对于没有 DOI 的 PMLR 论文，按出版记录和已观测的 PDF 地址尝试官方论文文件或对应卷的 mlresearch 仓库文件。核对最终地址的卷、论文标识和文件名。取得第一份完整、写入关闭且以 `%PDF-` 开头的正文后停止选源。没有合格入口时报告 `no_body_source`。发布或关联失败时不再尝试其他来源。

当前书目来自 arXiv、bioRxiv 或 medRxiv 时，优先请求同一记录的官方当前正文，再考虑已知的版本化入口。原件的 `version` 取自实际交付 PDF 的原生地址。书目仍为 v2 时可以保存 v3。终点未标修订号时版本为 `null`。执行期间书目晋升或切换到另一修订时，旧任务失去写入资格。

成功关联的预印本正文修订高于当前书目修订时，系统异步刷新同一记录的元数据。arXiv 按裸号查最新版，bioRxiv 和 medRxiv 按该平台的 DOI 查证。书目依据平台实际返回的证据更新，正文获取无需等待。复用已有正文、修订相同或更早、无法判断先后时跳过刷新。刷新交付失败时获取结果附带警告。用 `completion history "$paper_id"` 查看刷新记录。刷新失败不影响已关联的正文。

前序来源未成功时，OpenAlex 回退先试合格的最佳位置，再按原顺序尝试其他位置。可以使用已核实的仓储副本。作者接受稿标为 `acceptedVersion`。仓储位置的 `publishedVersion` 标签不能单独证明原件为正式版。用 `material list` 查看 `version_evidence` 中的目标、来源、字段及位置，按 `version_of_record` 判断是否具有正式版证据。

### 下载公开附件

将选定的附件网址作为单个参数传入。默认新增一份独立附件，执行服务接管后返回 `acquisition_id`。加 `--wait` 等到关联成功并直接取得材料详情。修复或替换时，从 `material list` 中同一份附件取得两个标识，分别适用下文的缺失和替换条件。

```sh
ai4ld material download "$paper_id" "$url"
ai4ld material download "$paper_id" "$url" --repair "$material_id" "$original_id" --wait
ai4ld material download "$paper_id" "$url" --replace "$material_id" "$original_id" --wait
```

只允许公开 HTTP(S) 附件。初始网址和每次跳转都要通过公网地址核验，网址中的用户名和密码、非公网地址、HTTPS 降级或正文目标会导致 `invalid_supplement_target`。请求不使用文献登录态，不触发服务准备。签名路径和查询参数仅供本次请求使用。命令行参数仍可能出现在终端历史中。

响应须完整，PDF 按实际开头的 `%PDF-` 识别。HTML 附录和 JSON 数据无需附件下载头。未完整收到文件、遇到明确的登录、验证或错误页面时，报告 `material_download_failed`，保留旧件。文件名使用 `supplement`，PDF 加 `.pdf`，其他文件可沿用最终网址中的常见扩展名。

需要机构访问时，由研究者或外部 AI 在内置浏览器的普通用户页或普通弹窗取得文件，确认下载完成及实际保存路径后，再用 `material import "$paper_id" supplement "$file"` 显式导入。普通浏览器下载不会自行关联文献。

### 后台获取和取消

本地导入加 `--background` 或下载省略 `--wait` 时，其他终端可凭 `acquisition_id` 查看或等待。导入须保留源文件直到传输结束。

```sh
ai4ld material import "$paper_id" supplement ./data.csv --background
ai4ld material status "$acquisition_id"
ai4ld material wait "$acquisition_id" --progress
# 若决定放弃尚未完成的工作
ai4ld material cancel "$acquisition_id"
ai4ld material wait "$acquisition_id"
```

`status` 和 `wait` 成功读取任务时退出 0，任务成败见 `state`。`wait --progress` 在 stderr 逐行输出进度 JSON，stdout 仅在结算后输出结果。等待时按 Ctrl+C 只中断本次观察，退出 1，诊断 `acquisition_interrupted` 附任务 ID。默认同步导入、`body --wait` 和 `download --wait` 在任务失败或取消时退出 1。

| 任务字段 | 如何判断 |
| --- | --- |
| `target` | 新增材料时 `new` 给出文献与材料种类。修复或替换时 `repair` 或 `replace` 记录提交时指定的文献、材料和原件标识。 |
| `delivery` | `accepted` 表示执行服务已接管。交付受阻为 `blocked`，回执无法确认且未查到接管记录为 `unconfirmed`。交付失败时按诊断中的任务 ID 核对。 |
| `reused`、`fallback` | 是否复用可用原件，是否发生来源回退。复用时传输为 `not_started`。 |
| `attempts` | 按实际尝试顺序记录正文来源、依据、响应状态、传输和关闭结果、失败原因及是否取得合格 PDF（`pdf_accepted`）。最终关联结果另见 `state` 和 `material`。 |
| `attempts[].access` | 遇到访问障碍时，保留当时的 HTTP 状态、分类和处置。重试后 `attempts[].status` 显示该来源最近一次传输的状态。 |
| `bytes`、`total` | 当前传输已写入字节、已知总量。总量未知时为 `null`。 |
| `cancel_requested` | `cancel` 返回 `accepted: true` 表示已登记停止请求。还要等待传输和写入实际结束。传输已完成且仍有资格关联时继续发布。 |
| `transfer`、`writer_closed` | 区分未开始、传输中、完成、失败、取消和无法确认。只有 `writer_closed: true` 才已确认文件写入关闭。 |
| `state`、`material` | `running` 表示尚未关联。`succeeded` 和 `material` 同时记录成功关联及当时的原件。当前可用性请重新查看 `material list`。失败、取消和失联未确认分别为 `failed`、`cancelled`、`unconfirmed`。 |
| `settled`、`error`、`warnings` | 结算后等待结束，检查失败原因及清理警告。执行器失联后保留已提交结果，无法确认的清理会报告并保留现场。系统不自动重放。 |

### 正文获取受阻时

正文请求由文献业务提交，当前没有手填正文网址的命令。`material download` 只接受公开附件，不使用文献登录态，也不会准备机构服务。

正文获取先检查共享文献 Profile 下的实际响应或原文档。明确需要登录时，按目标出版记录查找默认服务，最多准备一次。401 携带明确的认证要求时可触发准备。单独的 401 或 403、可选登录和不明响应不会触发准备。没有默认服务或存在冲突时，用 `access resolve "$paper_id"` 核对对应记录。确认 CARSI 资源访问会话失效后停止恢复。

普通正文 GET 收到明确的站点验证标记时，任务在其他独立直达入口失败后才打开临时验证页。必要时由研究者在原页处理。任务核实访问进展后，重新请求合格的正文入口。相同请求仍受同一验证阻挡且访问状态没有变化时，停止该入口的恢复。

用 `attempts[].access` 区分站点验证响应头（`challenge_header`）、验证页结构（`challenge_page`）、阻断性登录（`login`）和普通拒绝（`denied`）。`deferred` 表示已延后，其他入口成功时无需再处理。`resumed` 表示已恢复请求，是否取得合格正文仍看 `pdf_accepted`。`stopped` 表示该次障碍没有继续恢复，具体原因见 `failure`。

`material wait` 在等待期间通过 stderr 提示 `intervention_required`。`material status` 返回的 `intervention` 包含当前请求的 `id`、`revision`、原因及复核反馈。征得研究者同意后，使用这两个标识呈现任务原页或弹窗。切换或隐藏窗口时任务继续等待。验证完成后通常会自动继续，仍需复核时从最新状态重新取得标识。

```sh
ai4ld material present "$acquisition_id" "$request_id" "$revision"
ai4ld material status "$acquisition_id"
ai4ld material review "$acquisition_id" "$request_id" "$revision"
ai4ld material wait "$acquisition_id"
```

准备成功后仍要复核目标和访问结果。可重复的 GET 会重新请求，`bytes` 和 `total` 对应当前一次传输。原文档中的动作只在派发前恢复，已派发的一次性请求或 POST 不自动重放。等待中可用 `material cancel` 撤回这项材料需求，其他任务仍需要的服务准备继续执行。

### 操作一份原件

从 `material list` 的同一项取出 `paper_id`、`material_id` 和 `original_id`，再按需选择一条命令。每次都重新核实当前关联和文件身份。材料已移除或原件已更新时报告 `stale_original`，请重新列举并核对目标。

```sh
ai4ld material open "$paper_id" "$material_id" "$original_id"
ai4ld material locate "$paper_id" "$material_id" "$original_id"
ai4ld material repair "$paper_id" "$material_id" "$original_id" ./recovered.pdf
ai4ld material replace "$paper_id" "$material_id" "$original_id" ./revised.pdf --version '修订稿'
ai4ld material remove "$paper_id" "$material_id" "$original_id"
```

- `open` 请求 macOS 用默认应用打开原件，`locate` 请求 Finder 选中它。系统接受请求后返回核实过的材料详情，派发失败报告 `original_open_failed`。
- 只有确认缺失时才能 `repair`，原件仍在时报告 `original_present`。原件仍可用时，使用 `replace` 明确替换。缺失时打开、定位或替换会报告 `original_missing`。无法访问（`original_inaccessible`）或同路径换件（`original_changed`）时保留现场，先核实权限和文件归属。
- 本地 `repair` 与 `replace` 沿用导入规则，默认等到关联成功，`--background` 返回任务 ID。此前的获取回执仍可核对。新原件有独立的标识和路径，沿用原材料标识。版本说明仅取本次输入，省略表示未知。旧关联在新件成功前仍有效，失败或取消保留旧件。成功后才清理归属可核实的旧件，清理失败报告 `material_cleanup_failed`，已提交的结果仍有效。
- `remove` 移除指定材料，返回这三个标识。已经确认缺失也可移除。它保留文献、共享笔记、外部导入源和其他材料。移除与手动替换无需整篇删除授权，操作后原整篇删除预览失效。
- 同一份材料正在写入时，`material_busy` 的 `cause` 给出占用任务 ID。请用 `material wait` 等待，或先 `material cancel` 再等到结算并核对当前原件。

## 读写共享文献笔记

每篇文献在文献库中有一份当前 Markdown 笔记。项目里的 `WORKSPACE.md` 随 Git 历史变化，从旧提交找到的文献 UUID 仍指向当前笔记。移除引用、移除工作树或解除项目注册都不会删除笔记。

```sh
id=c0452074-63ab-4204-b9c2-555d4bd7b8aa
ai4ld library note read "$id" > note.md
```

原文输出保留所有换行。新收录的文献笔记为空，读取成功时输出零字节。编辑时只需一次 `read --base`，保留返回的 JSON 文件作为基准。它的 `paper_id` 是目标 UUID，`markdown` 是本次读取的完整原文。以下示例用 Python 将基准中的原文另存为草稿，保留末尾换行。

```sh
ai4ld library note read "$id" --base > base.json
python3 -c 'import json,sys; sys.stdout.buffer.write(json.load(sys.stdin)["markdown"].encode())' < base.json > draft.md
# 编辑 draft.md，保持 base.json 原样
ai4ld library note save "$id" --base base.json --proposed draft.md
```

`save` 以本次工作目录解析两个文件的相对路径，提案应包含完整的 UTF-8 Markdown。命令退出 0 时，先检查 JSON 中的 `status`。

| status | 保存结果 |
|---|---|
| `saved` | 已保存提案。 |
| `unchanged` | 提案与当前笔记相同，无需变更。 |
| `needs_review` | 当前正文已偏离编辑基准，提案和候选均未保存。 |

收到 `needs_review` 时，`current` 是新的编辑基准，包含 UUID 和生成候选时的完整正文。`proposed` 保留原提案，`candidate` 是系统 Git 对当前正文、旧基准和提案的三方合并结果。`conflicted` 为 `true` 时，解决 `<<<<<<< Current` 和 `>>>>>>> Proposed` 之间的文本冲突，移除冲突标记。即使 `conflicted` 为 `false`，发起修改的外部 AI 也应结合最新正文复核科研语义。

假设已将待复核结果保存在 `review.json`，可提取其中的 `current` 和 `candidate` 分别作为新基准和草稿。

```sh
python3 -c 'import json,sys; json.dump(json.load(sys.stdin)["current"], sys.stdout)' < review.json > latest.json
python3 -c 'import json,sys; sys.stdout.buffer.write(json.load(sys.stdin)["candidate"].encode())' < review.json > merged.md
# 复核并编辑 merged.md 后再次提交
ai4ld library note save "$id" --base latest.json --proposed merged.md
```

再次提交时仍会核对目标和基准。若有人在合并或复核期间修改了笔记，按新返回的 `needs_review` 继续协调。目标已不存在时报告 `paper_not_found`，不会重新创建。

基准无法读取、格式错误或属于另一篇文献时，命令报告 `invalid_note_base` 和重新读取方式。保存的提案中残留上述起止标记行时报告 `unresolved_note_conflict`。Git 无法执行合并时报告 `note_merge_failed`。以上业务失败均退出 1，stdout 为空。

## 永久删除全局文献

先用 UUID 预览目标和影响。预览只读，返回 `paper_id`、题名、主要身份、笔记是否有内容（`has_note`）、材料及实际可用路径（`materials`）、在途材料获取（`acquisitions`）、删除影响（`impact`）及当前版本（`revision`）。

```sh
ai4ld library delete-preview "$id"
```

宿主须向研究者明确展示目标 UUID 和影响，并取得研究者的明确授权。删除会永久移除全局文献、各版本的全部身份、书目证据、共享笔记和材料关联。提交后仅清理能确认归属的库内原件，保留外部导入源。无法核实或清理的文件会报告 `material_cleanup_failed` 警告。所有项目中的原 UUID 引用都将失效，科研文件和 Git 历史保持原样。即使以后再次收录同一出版记录，也会分配新 UUID。

外部 AI 无权自行决定删除。`revision` 只用于核对文献状态，CLI 无法验证真人授权。仅在取得授权后，将研究者已核对的预览中的 `revision` 作为下列命令的 `$revision`。

```sh
ai4ld library delete "$id" --authorized-revision "$revision"
```

命令在同一事务中核对目标和版本并删除，成功返回 `paper_id` 和 `status: "deleted"`。若版本属于其他文献，或预览后发生晋升、身份或书目证据变更、笔记写入、材料关联变化或新增受影响的材料获取，命令保留当前内容，报告 `user_intervention_required` 并退出 4。此时必须重新预览并取得研究者授权。书目和笔记变更不撤销有效的本地导入。删除先提交时，旧任务失去关联资格并收到停止请求，按预览中的任务 ID 等待结算。旧任务不能将结果交给重新收录的文献。目标已不存在时报告 `paper_not_found` 并退出 1。

## 结果和诊断

成功时退出码为 0，默认 stderr 为空。业务诊断只写入 stderr，每行一个 JSON 对象，含 `level`、`code` 和 `message`，可附 `path` 和 `cause`。警告 `worktree_unavailable`、`project_unavailable` 和 `index_update_failed` 不影响退出码及成功结果。失败时 stdout 为空。

| 退出码 | 含义 |
| --- | --- |
| 1 | 业务失败。目录和仓库诊断包括 `invalid_directory`、`not_a_repository`、`not_a_worktree`、`project_not_registered`、`nested_repository`、`unsupported_repository_layout`。笔记路径被目录、符号链接或特殊文件占用时报告 `workspace_note_conflict`，其他访问和 Git 故障分别报告 `io_error`、`git_error`。 |
| 2 | 参数或用法错误，使用 clap 原生诊断。 |
| 4 | 需要用户介入。例如，删除依据已变化时须重新取得研究者授权。 |

`scripts/test-offline --workspace` 会比较命令参考和实际 clap 定义。需要改写参考文件时，按[命令参考](reference.md)中的命令显式更新。

## 新建科研项目

```sh
ai4ld project create '概率 研究'
ai4ld -C "$(ai4ld config get research-dir)/概率 研究/main" context
```

项目名是单个目录名，支持中文和空格。空白名称、路径分隔符、`.` 和 `..` 会触发 `invalid_directory_name`。容器路径已存在时返回 `path_already_exists`。创建时可按需建立初始目录 `~/Research`。显式配置的目录失效时，创建命令会失败，保留原配置。

命令在容器的 `main/` 中运行 `git init`，初始分支遵循 Git 的 `init.defaultBranch`。随后将共享配置 `ai4ld.worktreeRoot` 设为 `..`，写入 `ai4ld.name`，创建空的 `WORKSPACE.md` 并只提交这份笔记。成功时返回主工作树根目录的 Context，其中 `head` 是初始化后的实际提交 SHA。

遇到忽略规则时报告 `workspace_note_ignored`，暂存或提交失败时报告 `workspace_note_commit_failed`。命令保留已有文件、配置和暂存状态。项目身份已写入时，可用上面的 `context` 命令核实现场。若 Git 尚未完成首次提交，`branch` 仍是实际分支名，`head` 为 `null`。

## 原地注册已有目录或工作树

假设 `~/Documents/Thesis` 是已有资料目录，或是某个仓库的主工作树。以下两种首次注册方式任选其一。

```sh
ai4ld project register "$HOME/Documents/Thesis"
ai4ld -C "$HOME/Documents" project register Thesis --name '概率 研究' --worktree-root explorations
```

第一条使用主工作树目录名 `Thesis`，共享配置 `ai4ld.worktreeRoot` 默认为 `../Thesis.worktrees`。第二条将 `explorations` 解析为 `~/Documents/explorations`，相对主工作树保存为 `../explorations`。注册时不创建这个目录。项目名称可以独立于目录名，空白名称会触发 `invalid_project_name`。

目标目录须已存在。可从主工作树或关联工作树的子目录接入整个仓库，返回的 Context 保留实际子目录。普通目录会原地运行 `git init`，遵循 Git 的默认初始分支。不能注册默认科研目录本身，也不能在其上级普通目录中初始化新仓库（`research_dir_registration`）。初始化前若发现直接子目录中有仓库或工作树入口，命令会报告 `nested_repository`，请指定实际工作树。

首次注册只在目标工作树根目录补建缺失的空 `WORKSPACE.md`，保留已有笔记和进行中的删除，不暂存、不提交。Git 忽略规则不影响注册。笔记准备完成后依次写入位置和项目名称，笔记或配置初始化失败时会报告已完成的步骤，保留已建立的仓库和文件。重复注册沿用已有配置，不补建笔记，仍会报告笔记路径冲突。

完整复制含本地配置的仓库会保留注册身份，原仓库与副本可以分别收录。普通 `git clone` 不带此身份，需要在克隆目录显式注册。

## 托管本地程序

在已注册工作树的根目录或子目录中指定程序路径或名称。以 `--` 分开 AI4ld 选项和程序参数。下面的程序在实际执行目录中运行，启动后可离开发起终端。

```sh
ai4ld -C "$HOME/proof/计算" run start -- /bin/sh ./train.sh '样本 1'
```

CLI 默认在发送前生成 UUID，程序成功启动后返回类似 `{"run_id":"43dc2c03-29da-451e-a066-e2cba8b7ac48"}` 的回执。从任意有效目录使用该标识查询。

```sh
ai4ld run status 43dc2c03-29da-451e-a066-e2cba8b7ac48
ai4ld run result 43dc2c03-29da-451e-a066-e2cba8b7ac48
```

- `status` 返回 `state`（`preparing`、`starting`、`start_failed`、`running`、`settling`、`finished` 或下文的失联状态），以及已知的记录、启动和退出时间（Unix 毫秒）、程序退出码 `exit_code` 或信号编号 `signal`。成功查询时 CLI 退出 0，即使程序自身以非零状态退出。尚未观察到的结果为 `null`。
- 工作空间检查完成后，`result` 还返回实际的 `directory`、`project`、`worktree` 和 `git_common_dir`。启动前记录分支、完整 HEAD、是否有未提交修改 `has_uncommitted_changes` 和是否有未忽略的未跟踪文件 `has_untracked_files`。存在此类文件时两项均为真。该记录不能还原文件内容。缺失或冲突的工作区笔记不阻止启动，收录项目失败仅警告。
- 程序使用本次调用的环境和普通用户权限，遵守宿主授权与沙箱限制，在独立进程组中运行。标准输入为 EOF。
- Run Store 位于 `~/Library/Application Support/AI4ld/runs/`。SQLite 保存运行记录，`stdout`、`stderr` 分别指向两路日志文件。主进程退出后即可结算。仍持有文件描述符的派生进程可能继续写入日志。
- 提交失败时 stdout 为空，stderr 诊断附可用的 `run_id`。未形成记录时查询报告 `run_not_found`。程序启动失败报告 `program_start_failed`，可查看已保存的尝试及失败原因。若通信中断，先按已有 ID 查询，避免重复执行。历史查询直接读取 Run Store，服务空闲退出后仍可用。

### 选择程序与传递参数

```sh
ai4ld -C "$HOME/proof/计算" run start -- ./tools/fit -C '样本 1' '' --help
ai4ld -C "$HOME/proof/计算" run start -- uv run train.py
ai4ld -C "$HOME/proof/计算" run start -- /bin/sh -c 'sort data | uniq > counts'
```

含 `/` 的程序路径直接使用，相对路径以执行目录为基准。裸名称按本次调用的 `PATH` 顺序查找可执行文件。相对的搜索目录也以执行目录为基准，空项指执行目录。即使多个调用共享执行服务，每个程序的当前目录和 `PWD` 都对应本次执行目录，项目中的工具链配置由程序自行读取。

仅在裸名称查找失败且调用方的 `SHELL` 指向绝对路径时，AI4ld 才启动该 Shell 的非交互登录会话补查导出的环境。补查成功后保留调用方变量，补入缺失的变量，并把新增搜索目录追加到 `PATH`。登录启动文件可能执行其中的命令。AI4ld 不向补查的 Shell 传入待运行的程序或参数，也不查找别名或函数。

`--` 后的参数原样传递，包括空参数和与 AI4ld 同名的选项。管道、重定向等语法需像第三个示例那样显式运行 Shell。运行记录会保存实际程序路径 `program`、参数 `args` 和两路输出。找不到可执行程序时，`program` 保留提交的名称。AI4ld 不保存整份环境。请通过环境、凭据存储或适当的文件传递凭据，避免让程序将其写入输出。

### 等待、中断和停止

`run start` 默认确认程序已启动就返回。需要在同一次调用中等待结果时，可以使用

```sh
ai4ld run start --wait -- /bin/sh ./train.sh
```

也可在任意有效目录运行 `ai4ld run wait "$id"`，其中 `id` 为 Run ID。多个客户端可以同时等待。主进程退出后先记录 `settling` 和实际退出结果，完成日志及声明的退出后文件采集等结算后再返回 `finished` 状态。等待成功时 CLI 退出 0，程序自身的退出码（包括 2、4）或终止信号分别在 JSON 的 `exit_code` 或 `signal` 中。启动失败时，`start --wait` 报告业务失败，独立的 `wait` 可以读到 `start_failed` 和失败原因。

退出后文件采集失败时，`start --wait` 和 `wait` 会报告警告，保留实际退出结果。若结算记录写入失败，正在等待的客户端仍可从执行服务取得已确认的退出结果和警告，最终写入失败时状态为 `unsettled`。服务退出后的查询只能返回已保存的事实，可能无法确认退出结果。

按 Ctrl-C 中断当前调用时，CLI 退出 1 并报告 `run_interrupted` 和 Run ID。只有发起原始提交的连接能请求取消该次启动准备。执行服务在准备步骤之间检查取消请求，保留已形成的记录和成果。若程序先启动，独立托管继续。中断等待或重复提交不会取消原计算，也不影响其他等待者。可用 `run status` 核实结果。

需要停止已托管的计算时，先执行 `ai4ld run stop "$id"`。服务向受控进程组发送 SIGTERM，程序可以继续保存检查点。服务不会超时升级。确认需要强制终止时才用 `ai4ld run stop --force "$id"` 发送 SIGKILL。

停止回执中的 `signal` 是请求的信号。`accepted` 为真表示系统已接受发送请求，此时程序仍可能运行。尚未启动、已退出或无法确认控制关系时不发送信号，返回 `accepted: false`。服务只通过仍持有的主进程控制进程组，不追踪已脱离该组的程序。`status` 和 `result` 的 `stop_requests` 记录已接受的信号和时间 `accepted_at_ms`。停止和正常结束可能同时发生，使用 `run wait` 确认实际退出结果。

### 执行服务与连接故障

同一用户在同一应用数据目录下提交的 Run、联网检索和文献补全共享执行服务。CLI 按需启动服务，核实服务就绪后再发送请求。所有启动准备、等待与停止请求、程序执行、联网检索、文献补全和结果结算结束后，服务空闲约一秒即退出。下一次提交会重新启动服务。

macOS 使用当前用户私有目录 `~/.ai4ld/`（0700）中的 `exec.sock`（0600）。双方核对系统提供的对端用户身份和协议版本。提交连接用独立的单字节指令请求取消准备。其余业务消息采用长度前缀和 JSON，每帧最多 4 MiB。服务为正在接收的帧共预留至多 32 MiB，接收超时、超出预算、截断或格式错误时关闭对应连接。CLI 等待服务就绪、服务接收请求各限时 5 秒，程序启动准备与执行用时不受此限。

目录或端点权限不符、套接字路径过长、版本不兼容或连接失败时，CLI 报告 `runtime_error`。请保留诊断中的 Run ID 并先查证记录。服务只清理经核实已失效的自身端点。版本不兼容时，等待原服务的工作完成并空闲退出后再提交，避免手动移除套接字。

### 服务异常退出后核实结果

用原 Run ID 执行 `run status`、`run wait` 或 `run result`，无需重新提交或启动服务。每次 Run 的执行服务从登记到结算一直独占该 Run 目录上的文件锁。查询未完成的记录时，AI4ld 会核实锁是否已释放，再读取最新记录。已记录的终态、退出结果、停止请求、日志和文件关联仍可访问。

| 服务中断时最后保存的状态 | 查询结果 |
| --- | --- |
| `preparing` | 确认原服务已经放弃控制时返回 `start_failed`，程序未启动。 |
| `starting` | 服务已保存启动准备结果，即将尝试启动。返回 `start_unknown`，程序可能已启动。 |
| `running` | 返回 `exit_unknown`，已确认启动，无法确认程序是否仍在运行或如何退出。 |
| `settling` | 返回 `unsettled`，保留已确认的主进程退出时间、退出码或信号，结算尚未确认完成。 |

等待期间失联且无法继续确认时，`wait` 结束并返回已知事实。即使 CLI 退出 0，也须检查 `state`。仅连接中断时，原服务可能仍在工作。无法确认准备是否结束时返回 `start_unknown`，稍后可再次查询。

停止回执丢失时用 `stop_requests` 核对已记录的请求。缺少记录时无法排除信号已发出但尚未来得及保存的情况。程序可能继续写入日志，实际退出以明确记录为准。新服务不会重放命令、补采历史文件或凭旧 PID 发送信号。失去控制后，即使用 `stop --force` 也会返回 `accepted: false`。

### 回执丢失后找回原提交

调用方可以在发送之前生成并保存一个全局唯一的 UUID。下面的示例用 `mktemp` 创建独立文件，请记下打印的文件路径。

```sh
id_file=$(mktemp) && uuidgen > "$id_file" && printf '%s\n' "$id_file" &&
  ai4ld -C "$HOME/proof/计算" run start --run-id "$(cat "$id_file")" -- /bin/sh ./train.sh '样本 1'
```

失联后从该文件读出 ID，用 `ai4ld run status "$(cat "$id_file")"` 核查。UUID 的大小写不影响查找。断开连接不会取消提交。若查询时还没有记录，可以用同一 ID 重发提交。

执行服务在检查工作空间之前登记 ID。并发或稍后重提同一 ID 只返回原运行的 `status`，其中 `preparing` 表示仍在准备，尚未确认程序启动。若原尝试启动失败，重提仍以退出码 1 返回原诊断。工作空间检查未完成时，记录中的目录和程序来自提交请求，项目与 Git 信息尚不可用。

重提不会比较或替换目录、程序、参数、环境和文件声明，也不会再次准备或执行。修正错误后重试或重复相同实验均需使用新 ID。

### 查找历史运行与读取日志

在任意有效目录使用 `ai4ld run list`，按记录创建顺序从新到旧查看本机所有 Run 的 JSON 数组，包括启动失败的尝试。列表提供 Run ID、状态、时间、程序和执行目录，也保留启动准备时已取得的项目、工作树和 Git 状态。尚未取得的工作空间信息不出现在记录中。服务异常退出后，列表和 `run status` 使用相同的状态判定。列表不检查版本对象、文件和日志的当前可用性。

切换分支、移除工作树、解除注册、移动或删除项目后，运行记录仍然保留。即使原位置已有其他仓库，历史查询也沿用当时记录的项目和路径。查询无需项目索引或运行中的执行服务，不注册项目或补建笔记。显式 `-C` 仍须指向有效目录。

将 `id` 设为列表中的 Run ID，可按需重定向任一路日志。

```sh
ai4ld run result "$id"
ai4ld run log "$id" stdout > output.bin
ai4ld run log "$id" stderr > program.err
```

`run result` 中的 `stdout` 和 `stderr` 是日志路径。`logs.stdout` 和 `logs.stderr` 分别给出查询时的状态。可打开的日志为 `readable`，`size` 表示字节数，空日志为 0。缺失为 `missing`，不可读为 `unreadable`，均保留其他运行事实。

`run log` 将所选日志的原始字节写入 CLI 标准输出，诊断只写入 CLI 标准错误。每次最多读取打开日志时已有的字节，后续追加内容可再次查询。空日志成功返回且不输出字节。缺失或无法打开时，命令退出 1，分别报告 `run_log_missing` 或 `run_log_unreadable`。

### 留存启动前版本

在提交时加上 `--snapshot`，可在程序改写工作树前将版本留在原 Git 仓库中。将 `id` 设为回执中的 Run ID，即可从任意有效目录核对记录。

```sh
ai4ld -C "$HOME/proof/计算" run start --snapshot -- /bin/sh ./train.sh
ai4ld run result "$id"
```

快照覆盖工作树根目录下当前索引跟踪的路径，取启动准备期间的磁盘字节、执行位、符号链接目标和删除情况。暂存新增会纳入。暂存删除后重建的同名文件、其他未跟踪文件和忽略的未跟踪文件均排除。采集不冻结工作树，不能证明程序实际读取了哪些数据，也不保存外部依赖或运行环境。

对子模块，快照只保留当时检出的提交引用，不复制子仓库内容。子模块目录存在但无法确认其检出提交时，快照失败。

完整树与 HEAD 相同时，专用 Ref 保护该提交。其余情况保护独立的 Git 树，不改变 HEAD、普通分支、用户索引或工作树。尚无首次提交时须有可留存的跟踪内容，已有 HEAD 时可以留存空树。明确请求的快照失败会报告 `run_snapshot_failed` 并阻止程序启动。后续程序启动失败仍保留已发布的快照。

- `run result` 中的 `worktree.head` 和快照的 `snapshot.oid` 是历史标识。`head_available` 和 `snapshot.available` 分别核对原 `git_common_dir` 中对应版本的树和文件对象是否仍可取得。`snapshot.reference` 是这个 Run 的专用 Ref，`snapshot.protected` 表示它当前仍指向记录的对象。`snapshot.retained_at_ms` 记录实际留存时间。移除关联工作树或删除普通分支不会移除该 Ref，移动或删除原仓库可能导致版本无法访问。
- 普通 Run 不写快照对象或 Ref。如果有 HEAD 且 Git 未报告跟踪文件变动，启动前会读取跟踪内容，将原始字节的 Git 哈希、路径和模式与当时 HEAD 的完整树比较。`head_matches_disk` 为 `true` 表示确认一致，`false` 表示确认不同，`null` 表示未确认。事后可用 `ai4ld run snapshot "$id"` 保护已核实一致且仍可读取的原提交。若已经留存过，也可按记录中的确切对象恢复缺失的专用 Ref。证据不足或原对象不可用时操作失败。

在原仓库中用 `git ls-tree -r "$oid"` 列举快照，用 `git cat-file blob "$oid:计算/train.sh"` 读取原始字节。其中 `oid` 取 `snapshot.oid`，文件路径相对于工作树根目录。普通检出可能应用 Git 过滤器或换行转换。

### 关联运行文件

在提交时用 `--before` 和 `--after` 分别声明要在程序启动前、主进程退出后采集的普通文件。两项都可以重复指定，支持工作树内外的路径。相对路径以提交时的执行目录为基准。下面的命令在程序覆盖 `data` 前后各采集一次，另声明一份可能尚未生成的报告。

```sh
ai4ld -C "$HOME/proof/计算" run start --before data --after data --after report.csv -- /bin/sh ./train.sh
ai4ld -C "$HOME/资料" run attach "$id" '评估结果.csv'
ai4ld run result "$id" --verify
```

将 `id` 设为回执中的 Run ID。`run attach` 从本次调用的工作目录解析路径，补充一条独立记录。文件关联只记录采集时观察到的事实，无法据此确认程序实际使用了哪些内容。

- `run result` 的 `file_plan` 保留提交声明，`files` 列出实际采集尝试。启动失败时不会执行退出后采集。主进程正常、非零或因信号退出时都会尝试采集，结算不等待派生进程关闭输出流。
- 每条记录包含采集阶段 `phase`（`before`、`after` 或 `supplement`）、原文件的绝对路径 `path`、实际采集时间 `observed_at_ms`（Unix 毫秒）、字节数 `size` 和可取得的 `sha256`。失败原因保存在 `error`，未取得的事实为 `null`。采集或校验失败产生 `run_file_failed` 警告，程序退出结果不变。后续查询也会报告采集失败。
- 对大文件可在 `run start` 或 `run attach` 使用 `--defer-hash` 跳过本次内容读取。查询时 `current.readable` 表示当前能否打开原路径的普通文件。加上 `--verify` 才计算当前的 `current.sha256` 并给出校验时间 `current.verified_at_ms`。两次哈希都可用时，`current.matches` 表示是否相同，否则为 `null`。本次校验不补写历史哈希。需要保存新的观察结果时使用 `run attach`。

### 保存和读取托管副本

要保留某次关联的实际内容，在提交时用 `--copy-before` 或 `--copy-after` 指定文件，事后补充时用 `run attach --copy`。以下示例保存 `data` 被覆盖前后的内容，只记录 `report.csv` 的大小。将 `id` 设为回执中的 Run ID 后，再保存评估结果。

```sh
ai4ld -C "$HOME/proof/计算" run start --copy-before data --copy-after data --after report.csv --defer-hash -- /bin/sh ./train.sh
ai4ld -C "$HOME/资料" run attach "$id" '评估结果.csv' --copy
ai4ld run result "$id" --verify
```

- 保存副本时，AI4ld 用同一批字节计算大小和 SHA-256。相同内容在 Run Store 中只保存一份，每次关联各自保留路径、阶段和时间。主进程退出后采集的副本不会随派生进程的后续写入而改变。`run start --defer-hash` 只影响 `--before` 和 `--after`。`run attach` 的 `--copy` 与 `--defer-hash` 互斥。
- 从任何有效目录运行 `ai4ld run result "$id"`，按 `files` 中的 `phase`、`path` 和 `observed_at_ms` 找到目标关联。用 `copy.path` 的绝对路径直接读取文件，例如将该值赋给 `saved` 后执行 `cat "$saved" > restored.bin`。文件内容不进入控制消息或 JSON。服务退出、解除注册或移除仓库后仍可读取副本。请勿修改共享副本。
- `copy.readable` 与 `current.readable` 分别表示托管副本和原路径当前能否打开。`--verify` 还会分别给出 `copy.matches` 和 `current.matches`，可据此核对两者与采集时的内容。原路径变化不会改写原有记录。未请求或未成功保存时 `copy` 为 `null`，即使记录了哈希也无法据此恢复文件。复制或校验失败时报告 `run_file_failed` 警告，保留已取得的证据和程序退出结果。

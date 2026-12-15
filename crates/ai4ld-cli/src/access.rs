use crate::print_value;
use ai4ld_core::access::prepare::{self, Action, Request, batch::Command};
use ai4ld_core::access::{self, Change, Entry, MappingTarget};
use ai4ld_core::browser::task::{InterventionAction, InterventionId, InterventionRevision};
use clap::Subcommand;
use std::process::ExitCode;
use uuid::Uuid;

#[derive(Subcommand)]
pub enum Access {
    /// 查看本机共享的机构和访问服务配置及其版本
    Show,
    /// 向桌面宿主查询厦门大学凭据状态。仅研究者可在桌面设置中管理凭据
    CredentialStatus,
    /// 按顺序重新准备一个或多个服务，可混选 CARSI 和 Direct，保留成功页
    Prepare {
        #[arg(required=true, num_args=1..)]
        id: Vec<Uuid>,
        /// 仅本次通过 Portal 准备单个 CARSI 服务，跳过 WAYFless
        #[arg(long)]
        portal: bool,
        /// 提交后立即返回，用 latest.id 或 batch_id 查询、等待或取消
        #[arg(long)]
        background: bool,
        /// 缩短本次调用期限，单位秒。单服务执行最长 600 秒，含人工等待
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=600))]
        timeout: Option<u64>,
    },
    /// 释放页面后按原顺序重试已结算批次中未打开的服务
    Retry {
        batch: Uuid,
        /// 提交新批次后立即返回
        #[arg(long)]
        background: bool,
        /// 缩短此次调用期限，单位秒，包含排队时间
        #[arg(long,value_parser=clap::value_parser!(u64).range(1..=600))]
        timeout: Option<u64>,
    },
    /// 按准备标识或批次标识读取进度或结局，不会启动新宿主
    Progress { attempt: Uuid },
    /// 等待指定准备或批次结算，Ctrl-C 只停止本次等待
    Wait { attempt: Uuid },
    /// 请求取消指定准备或整批未完成需求，仍需用 wait 确认实际结束
    Cancel { attempt: Uuid },
    /// 呈现现有服务页，无保留页时先准备。任务占用期间仅可查看
    Open { id: Uuid },
    /// 查看最近尝试、本次会话成功记录和当前服务页。已准备不表示论文访问权限
    Status { id: Uuid },
    /// 按研究者的选择呈现待介入的原页或弹窗
    Present(Intervention),
    /// 请求复核当前介入页面，结果见同步进度或 status
    Review(Intervention),
    /// 选择机构或清除选择，换校时清除原校专用参数并保留服务
    Institution {
        /// 来自 institutions 的完整 IdP Entity ID
        #[arg(required_unless_present = "clear")]
        idp_entity_id: Option<String>,
        /// 取消选择机构
        #[arg(long, conflicts_with = "idp_entity_id")]
        clear: bool,
        /// show 中的 institution_revision，首次选择可以省略
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// 添加独立访问服务，返回最新配置
    Add(Input),
    /// 替换指定服务的完整入口，保留服务 UUID
    Update {
        id: Uuid,
        /// show 中该服务的 revision
        #[arg(long)]
        revision: Uuid,
        #[command(flatten)]
        input: Input,
    },
    /// 按期刊已知 ISSN 和 eISSN 查询公开 GOKB，比较 CARSI 候选。不会保存或验证订阅
    Discover {
        /// 期刊 ISSN 或 eISSN，无需关注或选择机构
        #[arg(long)]
        issn: String,
        /// 可用已核实的 OpenAlex Source ID 指定同号期刊
        #[arg(long)]
        source_id: Option<String>,
    },
    /// 为来源指定默认服务，无需先关注或选择机构
    Map {
        /// 已有服务的 UUID
        #[arg(required_unless_present = "carsi")]
        service_id: Option<Uuid>,
        /// 按完整 production 复用 CARSI 服务并保存期刊映射，尚未配置时新建服务
        #[arg(
            long,
            requires = "issn",
            conflicts_with = "service_id",
            value_name = "PRODUCTION"
        )]
        carsi: Option<String>,
        /// 期刊 ISSN 或 eISSN
        #[arg(
            long,
            required_unless_present = "conference",
            conflicts_with = "conference"
        )]
        issn: Option<String>,
        /// 可用已核实的 OpenAlex Source ID 指定同号期刊
        #[arg(long, requires = "issn")]
        source_id: Option<String>,
        /// 手动指定会议 OpenAlex Source ID
        #[arg(long,conflicts_with_all=["source_id","carsi"])]
        conference: Option<String>,
        /// 修改已有映射时提供 show 中该映射的 revision
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// 按文献各条出版记录查适用服务。多个服务时请研究者选择，公开访问无需配置
    Resolve {
        /// 文献 UUID 或直接标识
        paper: String,
    },
    /// 解除某一来源的服务映射，保留服务
    Unmap {
        /// show 中该映射的 revision
        revision: Uuid,
    },
    /// 移除指定访问服务，同时解除确认过的来源映射
    Remove {
        id: Uuid,
        /// 确认一并解除的映射版本，对该服务的每个 mapping 重复指定
        #[arg(long, value_name = "MAPPING_REVISION")]
        unlink: Vec<Uuid>,
        /// show 中该服务的 revision
        #[arg(long)]
        revision: Uuid,
    },
    /// 按正式产品名或 production 查找本机 CARSI 产品。url 仅作目录证据
    Products { query: Option<String> },
    /// 按中英文名称或 IdP Entity ID 查找机构，省略条件列出整个本机目录
    Institutions { query: Option<String> },
}

#[derive(clap::Args)]
pub struct Intervention {
    /// 访问服务 UUID
    id: Uuid,
    /// 同步诊断的 request_id 或 status 中待介入请求的 id
    request: InterventionId,
    /// 同一请求的最新 revision
    revision: InterventionRevision,
}

impl Intervention {
    fn respond(self, action: InterventionAction) -> ExitCode {
        print_value(prepare::respond(
            self.id,
            self.request,
            self.revision,
            action,
        ))
    }
}

#[derive(clap::Args)]
pub struct Input {
    /// 公开 HTTP(S) 入口，不得含账号、密钥或一次性信息
    #[arg(
        long,
        value_name = "URL",
        required_unless_present = "carsi",
        conflicts_with_all = ["carsi", "product_tenant_id", "gale_location_id", "institution_resource_url", "institution_revision"]
    )]
    direct: Option<String>,
    /// 目录中的完整 production，每个产品限一个服务。模板缺参时使用 Portal
    #[arg(long, value_name = "PRODUCTION")]
    carsi: Option<String>,
    /// 智通达纸电全链一体化平台的公开 tenant ID
    #[arg(long, requires = "carsi")]
    product_tenant_id: Option<String>,
    /// 龙源电子阅览室的公开 HTTP(S) 机构资源地址
    #[arg(long, requires = "carsi")]
    institution_resource_url: Option<String>,
    /// GALE数据库的公开 location ID
    #[arg(long, requires = "carsi")]
    gale_location_id: Option<String>,
    /// 保存机构专用参数时提供 show 中的 institution_revision
    #[arg(long, requires = "carsi")]
    institution_revision: Option<Uuid>,
}

impl Input {
    fn entry(self) -> Entry {
        if let Some(url) = self.direct {
            Entry::Direct { url }
        } else {
            Entry::Carsi {
                production: self.carsi.unwrap(),
                gale_location_id: self.gale_location_id,
                product_tenant_id: self.product_tenant_id,
                institution_resource_url: self.institution_resource_url,
            }
        }
    }
}

impl Access {
    pub fn execute(self) -> ExitCode {
        match self {
            Self::CredentialStatus => print_value(access::credentials::status()),
            Self::Institution {
                idp_entity_id,
                revision,
                ..
            } => print_value(access::change(Change::Institution {
                idp_entity_id,
                revision: revision.unwrap_or_default(),
            })),
            Self::Retry {
                batch: id,
                background,
                timeout,
            } => batch(
                Ok(Command::Retry {
                    id,
                    deadline: timeout
                        .map(|s| std::time::SystemTime::now() + std::time::Duration::from_secs(s)),
                }),
                !background,
            ),
            Self::Progress { attempt } => batch(Ok(Command::Progress { id: attempt }), false),
            Self::Wait { attempt } => batch(Ok(Command::Progress { id: attempt }), true),
            Self::Cancel { attempt } => batch(Ok(Command::Cancel { id: attempt }), false),
            Self::Status { id } => service(Request::new(id, Action::Status), None),
            Self::Prepare {
                id,
                portal: true,
                background,
                timeout,
            } => service(Request::portal(&id, background), timeout),
            Self::Prepare {
                id,
                background,
                timeout,
                ..
            } if id.len() != 1 => batch(Command::submit(id, timeout), !background),
            Self::Prepare {
                id,
                background,
                timeout,
                ..
            } => service(
                Request::new(
                    id[0],
                    if background {
                        Action::Submit
                    } else {
                        Action::Prepare
                    },
                ),
                timeout,
            ),
            Self::Open { id } => service(Request::new(id, Action::Open), None),
            Self::Present(input) => input.respond(InterventionAction::Present),
            Self::Review(input) => input.respond(InterventionAction::Review),
            Self::Unmap { revision } => print_value(access::change(Change::Unmap { revision })),
            Self::Discover { issn, source_id } => {
                print_value(ai4ld_core::run::discover(&issn, source_id.as_deref()))
            }
            Self::Resolve { paper } => print_value(access::resolve(&paper)),
            Self::Map {
                carsi: Some(production),
                issn,
                source_id,
                revision,
                ..
            } => print_value(access::change(Change::MapCarsi {
                production,
                issn: issn.unwrap(),
                source_id,
                revision,
            })),
            Self::Map {
                service_id,
                carsi: None,
                issn,
                source_id,
                conference,
                revision,
            } => print_value(access::change(Change::Map {
                service_id: service_id.unwrap(),
                revision,
                target: match conference {
                    Some(source_id) => MappingTarget::Conference { source_id },
                    None => MappingTarget::Journal {
                        issn: issn.unwrap(),
                        source_id,
                    },
                },
            })),
            Self::Show => print_value(access::settings()),
            Self::Add(input) => print_value(access::change(Change::Add {
                institution_revision: input.institution_revision,
                entry: input.entry(),
            })),
            Self::Update {
                id,
                revision,
                input,
            } => print_value(access::change(Change::Update {
                id,
                revision,
                institution_revision: input.institution_revision,
                entry: input.entry(),
            })),
            Self::Remove {
                id,
                revision,
                unlink,
            } => print_value(access::change(Change::Remove {
                id,
                revision,
                unlink,
            })),
            Self::Products { query } => {
                print_value(Ok(access::products(&query.unwrap_or_default())))
            }
            Self::Institutions { query } => {
                print_value(Ok(access::institutions(&query.unwrap_or_default())))
            }
        }
    }
}

fn service(request: ai4ld_core::Result<Request>, timeout: Option<u64>) -> ExitCode {
    let status = matches!(&request, Ok(r) if matches!(r.action, Action::Status));
    let result = prepare::execute_with_timeout(request, timeout, |state| progress(None, state));
    if !status && let Ok(state) = &result {
        report_failure(state);
    }
    print_value(result)
}

fn batch(command: ai4ld_core::Result<Command>, wait: bool) -> ExitCode {
    let result = prepare::batch::execute(command, wait, progress);
    if let Ok(report) = &result {
        for item in &report.items {
            report_failure(item);
        }
        if report.batch_id.is_none() {
            return print_value(Ok(&report.items[0]));
        }
    }
    print_value(result)
}

fn progress(batch_id: Option<Uuid>, state: &prepare::Status) {
    if intervention_progress(state) {
        return;
    }
    let mut message = serde_json::json!({"level":"info","code":"preparing","message":"服务准备进度","service_id":state.service_id,"attempt_id":state.latest.as_ref().map(|a|a.id),"attempt":state.latest});
    if let Some(id) = batch_id {
        message["batch_id"] = id.to_string().into();
    }
    eprintln!("{message}");
}

fn report_failure(state: &prepare::Status) {
    if !state.presented
        && let Some(prepare::Attempt {
            result: prepare::Outcome::Failed { error, .. },
            ..
        }) = &state.latest
    {
        eprintln!(
            "{}",
            serde_json::json!({"level":"warning","code":"prepare_failed","message":error,"service_id":state.service_id})
        );
    }
}

fn intervention_progress(state: &prepare::Status) -> bool {
    let Some(attempt) = &state.latest else {
        return false;
    };
    for request in &attempt.interventions {
        let (code, message) = if !request.feedback.is_empty() {
            (
                "intervention_feedback",
                format!("{}，{}", request.feedback, request.reason),
            )
        } else if request.review_requested {
            ("intervention_review", "正在复核当前页面".into())
        } else if request.presented {
            ("intervention_presented", request.reason.clone())
        } else {
            ("intervention_required", request.reason.clone())
        };
        eprintln!(
            "{}",
            serde_json::json!({
                "level":"info", "code":code, "message":message, "service_id":state.service_id,
                "attempt_id":attempt.id, "request_id":request.id, "revision":request.revision
            })
        );
    }
    !attempt.interventions.is_empty()
}

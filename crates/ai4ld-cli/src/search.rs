use crate::{print_result, print_value};
use ai4ld_core::browser::task::{InterventionAction, InterventionId, InterventionRevision};
use ai4ld_core::library::search::Summary;

use ai4ld_core::library::search::{Decision, Page, Query};
use ai4ld_core::provider::{
    openalex::{Citation, Keyword, Scope},
    opencitations,
    pages::TargetKey,
    rxiv::{Interval, Server},
};
use ai4ld_core::{library::Library, resolve_directory};
use clap::Subcommand;
use std::{path::Path, process::ExitCode};
use uuid::Uuid;

#[derive(clap::Args)]
pub struct Intervention {
    search_id: Uuid,
    request_id: InterventionId,
    revision: InterventionRevision,
}

impl Intervention {
    fn respond(self, lib: ai4ld_core::Result<Library>, action: InterventionAction) -> ExitCode {
        print_value(lib.and_then(|lib| {
            ai4ld_core::library::search::respond(
                &lib,
                self.search_id,
                self.request_id,
                self.revision,
                action,
            )
        }))
    }
}

fn progress() -> impl FnMut(&Summary) {
    let mut last = None;
    move |summary| {
        if let Some(pending) = summary.wos.as_ref().and_then(|w| w.intervention.as_ref())
            && last.as_ref() != Some(pending)
        {
            last = Some(pending.clone());
            let code = if !pending.feedback.is_empty() {
                "intervention_feedback"
            } else if pending.review_requested {
                "intervention_review"
            } else if pending.presented {
                "intervention_presented"
            } else {
                "intervention_required"
            };
            eprintln!(
                "{}",
                serde_json::json!({"level":"info","code":code,"search_id":summary.search_id,"message":pending.reason,"feedback":pending.feedback,"request_id":pending.id,"revision":pending.revision})
            );
        }
    }
}
#[derive(Subcommand)]
pub enum Search {
    /// 查看各提供方可用的查询条件、范围和限制
    Guide,
    /// 管理本机跨项目的文献调查
    #[command(subcommand)]
    Session(Session),
    /// 在词表中发现词项或核实详情。用 search terms 读取，另发 search keyword 检索文献
    #[command(group=clap::ArgGroup::new("target").required(true).args(["prefix","id"]))]
    Concept {
        session_id: Uuid,
        /// OpenAlex 支持 keyword 和 topic。MeSH 支持 descriptor，查词后自行编写 PubMed 原生表达式。LCSH 支持 subject，查规范主题词
        #[arg(long, value_parser=["openalex","mesh","lcsh"])]
        provider: String,
        #[arg(long, value_parser=["keyword","topic","descriptor","subject"])]
        vocabulary: String,
        /// 查询自动补全建议
        #[arg(long)]
        prefix: Option<String>,
        /// 词项原生标识或 URI，例如 machine-learning、keywords/machine-learning、T10181、MeSH D001249 或 LCSH sh85008180
        #[arg(long)]
        id: Option<String>,
        /// 仅限前缀查询，按原生顺序取前 N 项。OpenAlex 默认保留全部建议，MeSH 和 LCSH 默认 10，最多分别为 50 和 250
        #[arg(long,conflicts_with="id",value_parser=clap::value_parser!(u32).range(1..))]
        limit: Option<u32>,
        /// 执行服务接管后返回 search_id，默认同步等待
        #[arg(long)]
        background: bool,
    },
    /// 按原生条件检索 OpenAlex Works、arXiv、PubMed、Europe PMC 或 WoS Core Collection
    Keyword(Box<KeywordArgs>),
    /// 按 OpenAlex Keyword 的原生条件统计匹配的 Work，不创建文献候选
    Count(Box<AggregateArgs>),
    /// 统计 OpenAlex Work 的原生分布，默认各层取计数最高的 25 组
    Group {
        #[command(flatten)]
        args: Box<AggregateArgs>,
        /// 一至三个原生字段，逗号分隔，例如 publication_year,type。布尔与主题层级字段只能单独使用
        #[arg(long, required = true, value_delimiter = ',')]
        group_by: Vec<String>,
        /// 每层每个父组最多返回的组数，1 至 100
        #[arg(long)]
        group_limit: Option<u32>,
        /// 按键序遍历可分页的单字段分组，续页需 Key
        #[arg(long,conflicts_with_all=["sort","group_limit"])]
        all_groups: bool,
        /// 分组排序，如 count:desc、key:asc 或 cited_by_count.mean:desc
        #[arg(long)]
        sort: Option<String>,
        /// 每一层均请求包含未知值
        #[arg(long)]
        include_unknown: bool,
    },
    /// 分页查看 Group 的顶层分组及其下级组。拆分后若无可靠全局结果，用 --part 查看分项
    Groups {
        search_id: Uuid,
        /// 指定原生范围的序号，从 1 起，见 search group-pages
        #[arg(long)]
        part: Option<usize>,
        #[command(flatten)]
        page: Pagination,
    },
    /// 分页回读 Group 逐页的原生参数、Work 总量、当页组数及未完成原因
    GroupPages {
        search_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 分页查看 Count 的实际请求参数、分项计数和未完成原因
    Counts {
        search_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 按发布区间检索 bioRxiv 或 medRxiv 的首发与后续修订，含首尾两天
    Interval {
        session_id: Uuid,
        #[arg(long,value_parser=["biorxiv","medrxiv"])]
        provider: String,
        #[arg(long, value_name = "YYYY-MM-DD")]
        from: String,
        #[arg(long, value_name = "YYYY-MM-DD")]
        to: String,
        /// 单个原生类别，空格可以写成下划线。省略时检索全部类别
        #[arg(long)]
        category: Option<String>,
        /// 按原始行截取。retrieved 包括末页超额行，included 为纳入的原始行数
        #[arg(long)]
        limit: Option<u64>,
        /// 后台执行，接管后返回 search_id
        #[arg(long)]
        background: bool,
    },
    /// 精查一个或多个 DOI、OpenAlex Work ID、PubMed PMID、arXiv 预印本、PMLR 文章或 Europe PMC 来源键，不应用关注来源范围
    Exact {
        session_id: Uuid,
        #[arg(long, value_enum)]
        provider: Provider,
        /// 仅 arXiv，接受新旧编号、arXiv: 前缀或摘要页 URL。裸号取最新版，附 vN 指定修订
        #[arg(long,num_args=1..,conflicts_with_all=["doi","work_id","article"])]
        id: Vec<String>,
        /// 仅 Europe PMC，来源键如 MED:31452104、PMC:PMC123、PPR:PPR97325
        #[arg(long,num_args=1..,conflicts_with_all=["doi","work_id","article","id"])]
        key: Vec<String>,
        /// 仅 PMLR，接受文章键或规范 URL，例如 pmlr-v300-hirose26a
        #[arg(long,num_args=1..,conflicts_with_all=["doi","work_id"])]
        article: Vec<String>,
        /// 仅 PubMed，按 PMID 或 PubMed 文章 URL 直接 EFetch，与 DOI 分别去重
        #[arg(long,num_args=1..,conflicts_with_all=["work_id","article","id","key"])]
        pmid: Vec<String>,
        /// Crossref、OpenAlex 或 Europe PMC 的 DOI。Europe PMC 逐项核对所有页，争议 DOI 不分配。PubMed 按 [aid] 核实唯一正式记录。bioRxiv、medRxiv 按自身 DOI 查全部修订
        #[arg(long,required_unless_present_any=["work_id","article","id","pmid","key"],num_args=1..)]
        doi: Vec<String>,
        /// 仅 OpenAlex，接受 W 编号或 OpenAlex Work URL
        #[arg(long,num_args=1..)]
        work_id: Vec<String>,
        /// 执行服务接管后返回检索身份，默认同步等待
        #[arg(long)]
        background: bool,
    },
    /// 查询 OpenAlex、OpenCitations、PubMed 或 Europe PMC 引用关系。OpenCitations 仅记录关系，端点可另行精查
    #[command(group = clap::ArgGroup::new("seed").required(true).args(["doi","work_id","pmid","omid","key"]))]
    Citation {
        #[arg(long, value_parser=["openalex","opencitations","pubmed","europe-pmc"])]
        provider: String,
        /// 仅 Europe PMC，种子来源键如 MED:31452104。查证端点时保留有歧义的候选
        #[arg(long)]
        key: Option<String>,
        /// OpenCitations、PubMed 或 Europe PMC 种子 PMID
        #[arg(long)]
        pmid: Option<String>,
        /// OpenCitations 种子 OMID，格式为 br/数字
        #[arg(long)]
        omid: Option<String>,
        #[command(flatten)]
        options: RelationOptions,
        #[arg(long, value_enum)]
        direction: Direction,
    },
    /// 查询 OpenAlex 相关 Works 或 PubMed 相似文献。仅表示相似性
    #[command(group = clap::ArgGroup::new("seed").required(true).args(["doi","work_id","pmid"]))]
    Related {
        #[arg(long, value_parser=["openalex","pubmed"])]
        provider: String,
        /// 仅 PubMed，按 ELink 推荐顺序剔除自指，再按限量截取并分批核实 PMID
        #[arg(long)]
        pmid: Option<String>,
        #[command(flatten)]
        options: RelationOptions,
    },
    /// 按原始顺序读取关系、原始参考条目和未解析端点
    Relations {
        search_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 查看本次检索进度或最终结局
    Status { search_id: Uuid },
    /// 按研究者选择呈现本次 WoS 检索待介入的原页或弹窗
    Present(Intervention),
    /// 请 WoS 检索任务复核当前介入页
    Review(Intervention),
    /// 等待检索结束，中断等待不取消执行
    Wait { search_id: Uuid },
    /// 请求执行器取消剩余检索，最终结局通过 wait 或 status 查询
    Cancel { search_id: Uuid },
    /// 按发起顺序读取调查中的检索概要
    History {
        session_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 读取检索条件、分组、原生总数和实际限制
    Show { search_id: Uuid },
    /// 读取来源查找保存的出版来源及依据，包含已知竞争身份
    Sources {
        search_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 按原生顺序读取一次词汇检索的词项和可用详情
    Terms {
        search_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 按原生顺序读取检索结果
    Results {
        search_id: Uuid,
        #[arg(long, help = "只看本次首次发现的候选")]
        first: bool,
        #[command(flatten)]
        page: Pagination,
    },
    /// 读取一次出现的书目证据
    Result {
        result_id: Uuid,
        #[arg(long = "abstract", help = "包含摘要")]
        include_abstract: bool,
    },
    /// 按顺序逐项选入共享文献库，成功后返回 UUID，自动补全另行执行
    ///
    /// 用回执中的 completion_id 查询或等待。自动补全在 API 查证后检查当前书目，
    /// 仍缺摘要且有可靠入口时访问文章页。无待查 API 目标时也可能接续。
    ///
    /// PMLR 会议文章与 arXiv 预印本有明确线索时，按需查证官方卷和同一次修订。
    /// conference.status 为 unresolved 时仍可独立收录，日后可能发生 UUID 冲突。
    /// 预印本声明分别给出正式 DOI 和 PMID 时，按配对线索用 EFetch 核实正式记录自身的 DOI。
    /// publication.status 为 unresolved 表示关系未决，保留各自独立成立的身份。
    Select(Batch),
    /// 排除候选，保留共享文献和补全
    Exclude(Batch),
    /// 将候选恢复为待定，保留共享文献和补全
    Pending(Batch),
    /// 查看当前候选、原结果 ID、筛选历史及当前证据
    Candidate {
        candidate_id: Uuid,
        #[arg(long = "abstract", help = "包含摘要")]
        include_abstract: bool,
    },
    /// 按首次发现顺序读取当前候选
    Candidates {
        session_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
}

#[derive(clap::Args)]
pub struct Batch {
    session_id: Uuid,
    /// 接受归并前的 ID，同一候选只处理一次
    #[arg(required=true,num_args=1..)]
    candidate_id: Vec<Uuid>,
}

impl Batch {
    fn execute(self, directory: &Path, decision: Decision) -> ExitCode {
        if let Err(error) = resolve_directory(directory) {
            return crate::print_error(&error);
        }
        match ai4ld_core::run::screen(self.session_id, decision, &self.candidate_id) {
            Ok(report) => print_result(Ok(report)),
            Err(failure) => {
                for warning in &failure.warnings {
                    crate::diagnose("warning", warning);
                }
                let mut diagnostic = crate::diagnostic("error", &failure.error);
                diagnostic["session_id"] = failure.session_id.to_string().into();
                if let Some(id) = failure.failed_id {
                    diagnostic["failed_id"] = id.to_string().into();
                    diagnostic["settled"] = serde_json::json!(failure.settled);
                }
                eprintln!("{diagnostic}");
                crate::failure_status(&failure.error.kind)
            }
        }
    }
}

#[derive(Subcommand)]
pub enum Session {
    /// 创建文献调查并返回调查 UUID
    Create {
        /// 简短的研究背景
        #[arg(long, value_name = "TEXT")]
        context: Option<String>,
    },
    /// 按创建时间从新到旧列出文献调查
    List,
    /// 按 UUID 读取文献调查
    Show { session_id: Uuid },
    /// 整体删除调查，保留共享文献和笔记
    Delete { session_id: Uuid },
}

#[derive(Clone, clap::ValueEnum)]
pub enum Provider {
    Pubmed,
    EuropePmc,
    Biorxiv,
    Medrxiv,
    Arxiv,
    Pmlr,
    Crossref,
    #[value(name = "openalex")]
    OpenAlex,
}

#[derive(Clone, clap::ValueEnum)]
pub enum Direction {
    /// OpenCitations、PubMed 或 Europe PMC 出向参考文献
    References,
    /// OpenCitations、PubMed 或 Europe PMC 入向施引文献
    Citations,
    /// OpenAlex 种子引用的 Works
    ReferencedWorks,
    /// OpenAlex 引用种子的 Works
    Cites,
    /// OpenAlex 参考条目原文及提供方链接，不生成候选
    RawReferences,
}

#[derive(clap::Args)]
pub struct RelationOptions {
    session_id: Uuid,
    /// OpenAlex 或 OpenCitations 种子自身的 DOI
    #[arg(long)]
    doi: Option<String>,
    /// 仅 OpenAlex，种子 Work ID 或 Work URL
    #[arg(long)]
    work_id: Option<String>,
    /// 最多取得的原始关系数，默认不限
    #[arg(long, value_parser=clap::value_parser!(u64).range(1..))]
    limit: Option<u64>,
    /// 执行服务接管后返回检索身份，默认同步等待
    #[arg(long)]
    background: bool,
}

impl RelationOptions {
    fn openalex_seed(&self) -> TargetKey {
        match &self.doi {
            Some(d) => TargetKey::Doi(d.clone()),
            None => TargetKey::WorkId(self.work_id.clone().unwrap()),
        }
    }

    fn citation(
        &self,
        provider: &str,
        direction: Direction,
        pmid: Option<String>,
        omid: Option<String>,
        key: Option<String>,
    ) -> Query {
        use clap::CommandFactory;
        let invalid = || -> ! {
            crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict,
            "PubMed 支持 references、citations 和单个 PMID。Europe PMC 支持 references、citations 和来源键或 PMID。OpenCitations 支持 references、citations 和 DOI、PMID 或 OMID。OpenAlex 支持 referenced-works、cites、raw-references 和 DOI 或 Work ID").exit()
        };
        let limit = self.limit;
        let citation_direction = || match direction {
            Direction::References => opencitations::Direction::References,
            Direction::Citations => opencitations::Direction::Citations,
            _ => invalid(),
        };
        match provider {
            "pubmed" => Query::PubmedCitation {
                pmid: pmid.unwrap_or_else(|| invalid()),
                direction: citation_direction(),
                limit,
            },
            "europe-pmc" => Query::EuropePmcCitation {
                seed: match (key, pmid) {
                    (Some(key), _) => TargetKey::EuropePmc(key),
                    (_, Some(id)) => TargetKey::Pmid(id),
                    _ => invalid(),
                },
                direction: citation_direction(),
                limit,
            },
            "openalex" if pmid.is_none() && omid.is_none() && key.is_none() => {
                Query::OpenAlexCitation {
                    seed: self.openalex_seed(),
                    limit,
                    direction: match direction {
                        Direction::ReferencedWorks => Citation::ReferencedWorks,
                        Direction::Cites => Citation::Cites,
                        Direction::RawReferences => Citation::RawReferences,
                        _ => invalid(),
                    },
                }
            }
            "opencitations" => Query::OpenCitationsCitation {
                seed: match (&self.doi, pmid, omid) {
                    (Some(doi), _, _) => opencitations::Seed::Doi(doi.clone()),
                    (_, Some(id), _) => opencitations::Seed::Pmid(id),
                    (_, _, Some(id)) => opencitations::Seed::Omid(id),
                    _ => invalid(),
                },
                direction: citation_direction(),
                limit,
            },
            _ => invalid(),
        }
    }
}

#[derive(clap::Args)]
pub struct Pagination {
    /// 跳过的记录数
    #[arg(long, default_value_t = 0)]
    offset: u32,
    /// 本次最多显示的记录数，不限制联网取得量
    #[arg(long,default_value_t=50,value_parser=clap::value_parser!(u32).range(1..))]
    limit: u32,
}

impl From<Pagination> for Page {
    fn from(page: Pagination) -> Self {
        Self {
            limit: page.limit,
            offset: page.offset,
        }
    }
}

fn works_scope(scope: &str, issn: Option<Vec<String>>, source_id: Vec<String>) -> Scope {
    match scope {
        "journal" => Scope::Journal {
            issn,
            source_id: (!source_id.is_empty()).then_some(source_id),
        },
        "conference" if issn.is_none() && !source_id.is_empty() => Scope::Conference { source_id },
        "preprint" if source_id.is_empty() && issn.is_none() => Scope::Preprint,
        _ => {
            use clap::CommandFactory;
            crate::Cli::command()
                .error(
                    clap::error::ErrorKind::ArgumentConflict,
                    "期刊可选 --issn 或 --source-id，会议必须指定 --source-id，预印本不接受来源列表",
                )
                .exit()
        }
    }
}

#[derive(clap::Args)]
pub struct AggregateArgs {
    session_id: Uuid,
    #[arg(long,value_parser=["openalex"])]
    provider: String,
    /// 与 Keyword 共用 core 语料和范围。可省略文本只用过滤条件
    #[arg(long,value_parser=["journal","conference","preprint"])]
    scope: String,
    /// 临时替换期刊 ISSN 或 eISSN，显式空列表不发请求。未指定范围列表时用默认号码
    #[arg(long,num_args=0..,conflicts_with="source_id")]
    issn: Option<Vec<String>>,
    /// 仅 OpenAlex。期刊可按 ID 只查指定的已关注期刊，与 --issn 互斥。会议须指定已配置的 ID
    #[arg(long,num_args=1..)]
    source_id: Vec<String>,
    /// OpenAlex 原生文本表达式
    #[arg(long, conflicts_with = "search_exact")]
    search: Option<String>,
    /// 保留词形，支持布尔式和通配符
    #[arg(long)]
    search_exact: Option<String>,
    /// 出版日期下界，含当日
    #[arg(long, value_name = "YYYY-MM-DD")]
    from: Option<String>,
    /// 出版日期上界，含当日
    #[arg(long, value_name = "YYYY-MM-DD")]
    to: Option<String>,
    #[arg(long,num_args=1..)]
    keyword_id: Vec<String>,
    #[arg(long,num_args=1..)]
    topic_id: Vec<String>,
    #[arg(long,num_args=1..)]
    primary_topic_id: Vec<String>,
    /// 执行服务接管后返回检索身份，默认同步等待
    #[arg(long)]
    background: bool,
}

impl AggregateArgs {
    fn keyword(self) -> Box<Keyword> {
        Box::new(Keyword {
            scope: works_scope(&self.scope, self.issn, self.source_id),
            search: self.search,
            search_exact: self.search_exact,
            from: self.from,
            to: self.to,
            keyword_id: self.keyword_id,
            topic_id: self.topic_id,
            primary_topic_id: self.primary_topic_id,
            sort: None,
            limit: None,
        })
    }
}

#[derive(clap::Args)]
pub struct KeywordArgs {
    session_id: Uuid,
    #[arg(long,value_parser=["openalex","arxiv","pubmed","europe-pmc","wos"])]
    provider: String,
    /// OpenAlex 和 Europe PMC 必填。Europe PMC 可选 journal 或 preprint（SRC:PPR）。arXiv 固定 preprint，PubMed 和 WoS 固定 journal
    #[arg(long,value_parser=["journal","conference","preprint"],required_if_eq_any([("provider","openalex"),("provider","europe-pmc")]))]
    scope: Option<String>,
    /// arXiv 类别，例如 cs.LG。可单独查询，不自动套用关注来源
    #[arg(long)]
    category: Option<String>,
    /// arXiv 原生排序字段
    #[arg(long,value_parser=["relevance","lastUpdatedDate","submittedDate"])]
    sort_by: Option<String>,
    /// arXiv 原生排序方向
    #[arg(long,value_parser=["ascending","descending"])]
    sort_order: Option<String>,
    /// 临时替换期刊 ISSN 或 eISSN，显式空列表不发请求。未指定范围列表时用默认号码
    #[arg(long,num_args=0..,conflicts_with="source_id")]
    issn: Option<Vec<String>>,
    /// 仅 OpenAlex。期刊可按 ID 只查指定的已关注期刊，与 --issn 互斥。会议须指定已配置的 ID
    #[arg(long,num_args=1..)]
    source_id: Vec<String>,
    /// WoS 高级检索式（必填，整体分组后与 IS 相交，需 Web of Science CARSI 服务）、Europe PMC 原生表达式（整体加括号）、OpenAlex 文本、arXiv 原生表达式（ti:、au:、ANDNOT）或 PubMed 原生表达式（必填，支持词组、布尔、字段和 MeSH）
    #[arg(
        long,
        conflicts_with = "search_exact",
        required_if_eq_any([("provider", "pubmed"),("provider","wos")])
    )]
    search: Option<String>,
    /// 仅 OpenAlex，保留词形，支持布尔式和通配符
    #[arg(long)]
    search_exact: Option<String>,
    /// WoS 的 DOP 须同时提供起止日，含首尾，精度取决于原生记录。出版日期下界（Europe PMC 用 FIRST_PDATE，PubMed 用 [dp]），arXiv 按 GMT 提交日期，含当日
    #[arg(long, value_name = "YYYY-MM-DD")]
    from: Option<String>,
    /// 出版日期上界，arXiv 按 GMT 提交日期，含当日
    #[arg(long, value_name = "YYYY-MM-DD")]
    to: Option<String>,
    #[arg(long,num_args=1..)]
    keyword_id: Vec<String>,
    #[arg(long,num_args=1..)]
    topic_id: Vec<String>,
    #[arg(long,num_args=1..)]
    primary_topic_id: Vec<String>,
    /// OpenAlex 原生排序，多键以逗号分隔
    #[arg(long)]
    sort: Option<String>,
    /// 跨页、跨组原始行数上限，省略则持续翻页。WoS 默认分批导出全部命中，重复、无效及范围不符的记录均占用限量。arXiv 窗口为 30000 条，PubMed 需超过 9999 个 PMID 时按出版日期分段
    #[arg(long,value_parser=clap::value_parser!(u64).range(1..))]
    limit: Option<u64>,
    /// 执行服务接管后返回检索身份，默认同步等待
    #[arg(long)]
    background: bool,
}

impl KeywordArgs {
    fn execute(
        self,
    ) -> ai4ld_core::Result<ai4ld_core::Report<ai4ld_core::library::search::Summary>> {
        use clap::CommandFactory;
        let has_openalex_options = !self.source_id.is_empty()
            || self.search_exact.is_some()
            || !self.keyword_id.is_empty()
            || !self.topic_id.is_empty()
            || !self.primary_topic_id.is_empty()
            || self.sort.is_some();
        if self.provider == "arxiv" {
            if self
                .scope
                .as_deref()
                .is_some_and(|scope| scope != "preprint")
                || self.issn.is_some()
                || has_openalex_options
            {
                crate::Cli::command()
                    .error(
                        clap::error::ErrorKind::ArgumentConflict,
                        "arXiv 不接受期刊、会议或 OpenAlex 专用条件",
                    )
                    .exit()
            }
            let query = Query::ArxivKeyword(Box::new(ai4ld_core::provider::arxiv::Keyword {
                search: self.search,
                category: self.category,
                from: self.from,
                to: self.to,
                sort_by: self.sort_by,
                sort_order: self.sort_order,
                limit: self.limit,
            }));
            return ai4ld_core::run::search(self.session_id, query, self.background);
        }
        if self.category.is_some() || self.sort_by.is_some() || self.sort_order.is_some() {
            crate::Cli::command()
                .error(
                    clap::error::ErrorKind::ArgumentConflict,
                    "只有 arXiv 接受 --category、--sort-by 或 --sort-order",
                )
                .exit()
        }
        if matches!(self.provider.as_str(), "pubmed" | "europe-pmc" | "wos")
            && (self.scope.as_deref() == Some("conference")
                || (self.provider != "europe-pmc" && self.scope.as_deref() == Some("preprint"))
                || has_openalex_options)
        {
            crate::Cli::command()
                .error(
                    clap::error::ErrorKind::ArgumentConflict,
                    "WoS 和 PubMed 只支持期刊，Europe PMC 支持期刊和预印本。均不支持 OpenAlex 专用条件",
                )
                .exit()
        }
        if self.provider == "wos" {
            let query = Query::WosKeyword(Box::new(ai4ld_core::provider::wos::Keyword {
                search: self.search.unwrap_or_default(),
                issn: self.issn,
                from: self.from,
                to: self.to,
                limit: self.limit,
            }));
            return ai4ld_core::run::search_with_progress(
                self.session_id,
                query,
                self.background,
                progress(),
            );
        }
        if self.provider == "pubmed" {
            let query = Query::PubmedKeyword(Box::new(ai4ld_core::provider::pubmed::Keyword {
                search: self.search.unwrap_or_default(),
                issn: self.issn,
                from: self.from,
                to: self.to,
                limit: self.limit,
            }));
            return ai4ld_core::run::search(self.session_id, query, self.background);
        }
        let scope = works_scope(
            self.scope.as_deref().unwrap_or_default(),
            self.issn,
            self.source_id,
        );
        if self.provider == "europe-pmc" {
            let query =
                Query::EuropePmcKeyword(Box::new(ai4ld_core::provider::europe_pmc::Keyword {
                    scope,
                    search: self.search,
                    from: self.from,
                    to: self.to,
                    limit: self.limit,
                }));
            return ai4ld_core::run::search(self.session_id, query, self.background);
        }
        let query = Query::OpenAlexKeyword(Box::new(Keyword {
            scope,
            search: self.search,
            search_exact: self.search_exact,
            from: self.from,
            to: self.to,
            keyword_id: self.keyword_id,
            topic_id: self.topic_id,
            primary_topic_id: self.primary_topic_id,
            sort: self.sort,
            limit: self.limit,
        }));

        ai4ld_core::run::search(self.session_id, query, self.background)
    }
}

impl Search {
    pub fn execute(self, directory: &Path) -> ExitCode {
        let library = resolve_directory(directory).and_then(|_| Library::local());
        match self {
            Self::Guide => print_value(library.map(|_| {
                let works_scope="journal 默认用提交时 config sources show 的 issn，--issn [ISSN...] 临时全部替换，空范围记 empty_scope 且不联网。也可用 --source-id ID... 只查指定的已关注期刊（含缺号期刊），按主出版位置过滤，与 --issn 互斥。conference 须用 --source-id 指定已配置会议，preprint 不接受来源列表。均用 core 语料，支持纯过滤";
                let mut guide=serde_json::json!([{
                    "provider":"crossref","kind":"exact","required":["doi"],
                    "usage":"search exact <SESSION_ID> --provider crossref --doi <DOI>... [--background]",
                    "scope":"一个或多个 DOI，按规范化标识去重，不限制出版来源",
                    "execution":"默认同步联网，--background 在接管后返回 search_id。按组保留原生顺序，不限制取得量",
                    "limitations":"仅核实返回记录自身的 DOI，逐目标状态及未完成原因见 search show"
                },{
                    "provider":"openalex","kind":"source_lookup","one_of":["source_id","issn","name"],
                    "completion":"已收录出版记录仅有号码时自动按号查证，不新增主动查询。library complete 补查缺口，library refresh <PAPER_ID> --source-issn <ISSN> 定向重查。共享号码或查证不完整时归属待定",
                    "preferences":"config sources follow (--source-id ID | --paper KEY) [--issn ISSN...] 关注已核实的期刊或替换其选用号码，仅缺号时省略 --issn。缺号期刊首次取得可靠且无歧义的号码后自动纳入默认范围，已有选择不扩展。config sources unfollow --source-id ID 取消关注。config sources show 的 issn 是默认范围，shared_issn 提示按号码可能检出其他来源",
                    "library":"library sources 按当前书目分组计数。将 source 值传给 library list --source，未决用 unresolved。library show 的 source_scopes 按出版记录列出关注和选号。--paper 用当前书目核实的期刊",
                    "usage":"source lookup (--source-id ID | --issn ISSN | --name TEXT) [--limit N] [--session SESSION_ID [--background]]",
                    "scope":"查询各类型出版来源。名称、别名和缩写用于发现，按 Source ID 或 ISSN、eISSN 核实。source known 只读本机证据",
                    "execution":"source registry status 查看本机名录。先在已安装名录精确查找，未安装或确无命中时联网。--session 记入调查，search sources 分页读取，不产生文献候选",
                    "limitations":"限量 1 至 100，默认 25。按号码核对本地全部或在线至多 100 条及本机已知竞争身份。名录无效时请先更新或移除。ISSN-L 单列，不按数组顺序判定载体"
                },{
                    "provider":"wos","kind":"keyword","required":["search"],
                    "usage":"search keyword <SESSION_ID> --provider wos --search EXPR [--scope journal] [--issn [ISSN...]] [--from YYYY-MM-DD --to YYYY-MM-DD] [--limit N] [--background]",
                    "scope":"Web of Science Core Collection 原生高级检索式整体分组后与 IS 相交。默认采用提交时的期刊号码，--issn 替换为指定列表，空范围不访问",
                    "execution":"按需使用 Web of Science CARSI 服务，独立于期刊映射。search show 核对 wos.native、wos.total、wos.batches 各批区间、容量、数量和问题。search results 逐条回读，在途新增候选可排除或恢复待定，选入返回 search_in_progress",
                    "intervention":"同步调用和 wait 的 stderr 及 search status 的 wos.intervention 提示介入。按研究者选择执行 search present <SEARCH_ID> <REQUEST_ID> <REVISION>，用最新参数执行 search review 请求复核",
                    "limitations":"DOP 起止日须成对提供，含首尾，同日用单日。原生日期可能只有年或月。命中总量不表示已导出，--limit 按原始记录计。默认按区间控件上限分批导出全部命中，损坏批次仅计闭合记录数。换结果文档或顺序时停止，保留前批"
                },{
                    "provider":"openalex","kind":"keyword",
                    "usage":"search keyword <SESSION_ID> --provider openalex --scope journal|conference|preprint [--issn [ISSN...] | --source-id ID...] [--search TEXT | --search-exact TEXT] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--keyword-id ID...] [--topic-id ID...] [--primary-topic-id ID...] [--sort KEYS] [--limit N] [--background]",
                    "scope":works_scope,
                    "filters":"同一字段内 OR、各字段间 AND，可纯过滤。--search 有词干处理，--search-exact 保留词形并支持 machin* 或 wom?n。两者均支持大写 AND、OR、NOT",
                    "execution":"默认同步，按来源顺序逐组取完。--limit 限制跨组原始行数，重复和过滤行也计数。各组保留原生排序，例 publication_date:desc",
                    "limitations":"文本检索默认按相关度降序，跨页可重复或遗漏。续页需 Key。各组可重叠，无法保证全局前 N。用 search show 查看生效范围、各组总数与未查部分"
                },{
                    "provider":"openalex","kind":"group","required":["scope","group-by"],
                    "usage":"search group <SESSION_ID> --provider openalex --scope journal|conference|preprint --group-by FIELD[,FIELD[,FIELD]] [--group-limit N] [--sort ORDER] [--include-unknown] [--all-groups] [--issn [ISSN...] | --source-id ID...] [--search TEXT | --search-exact TEXT] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--keyword-id ID...] [--topic-id ID...] [--primary-topic-id ID...] [--background]",
                    "scope":works_scope,
                    "execution":"每层默认按 count:desc 取前 25 组，--group-limit 取 1 至 100。也可按 key 或数值字段的 mean、sum、min、max 排序。如 key:asc 或 cited_by_count.mean:desc。--include-unknown 各层均包含未知值",
                    "limitations":"布尔与主题层级字段仅限单独分组。--all-groups 只支持可分页的单字段，与限量和排序互斥，游标按键续页，续页需 Key。aggregate.work_count 是可核实的 Work 总量，不能由各组相加。limited 提示某层可能截断。拆分后分项前 N 不代表全局前 N",
                    "results":"search group-pages <SEARCH_ID> 回读各页参数、分项与问题。search groups <SEARCH_ID> [--part N] 回读已保存分组。拆分后全局分组不能确定时，用 --part 指定从 1 起的分项。--limit 仅调节本地回读页长"
                },{
                    "provider":"openalex","kind":"count","required":["scope"],
                    "usage":"search count <SESSION_ID> --provider openalex --scope journal|conference|preprint [--issn [ISSN...] | --source-id ID...] [--search TEXT | --search-exact TEXT] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--keyword-id ID...] [--topic-id ID...] [--primary-topic-id ID...] [--background]",
                    "scope":works_scope,
                    "filters":"支持纯过滤，日期含首尾。同字段内 OR，字段间 AND。--search 使用词干处理，--search-exact 保留词形并支持通配符",
                    "execution":"统计原生 Work，不创建候选。默认同步，search show 查看当时条件和范围，search counts <SEARCH_ID> 分页查看请求参数、分项和问题",
                    "limitations":"aggregate.work_count 只在完整覆盖且排除重叠时有值。空范围、未完成或可能重复时为 null。零命中为 0。不能据此推算本地复核和去重后的候选数"
                },{
                    "provider":"openalex","kind":"exact","any_of":["work_id","doi"],
                    "usage":"search exact <SESSION_ID> --provider openalex [--work-id <WORK_ID>...] [--doi <DOI>...] [--background]",
                    "scope":"至少一个 Work ID 或 DOI，先查 Work ID 再查 DOI，各自按首次出现顺序去重，不限制出版来源",
                    "execution":"默认同步联网，--background 在接管后返回 search_id。按组保留原生顺序，不限制取得量",
                    "limitations":"出版位置明确确认正式版与预印本时，按预印本 DOI 也能核实所属 Work。普通托管位置仅保留线索。用 search show 查看目标状态"
                },{
                    "provider":"openalex","kind":"citation","one_of":["work_id","doi"],
                    "usage":"search citation <SESSION_ID> --provider openalex (--work-id <WORK_ID> | --doi <DOI>) --direction <referenced-works|cites|raw-references> [--limit <N>] [--background]",
                    "scope":"按 Work ID、顶层 DOI 或明确关联的预印本 DOI 核实种子，不限制出版来源。依次对应出向参考文献、入向施引文献和原始参考条目",
                    "execution":"默认同步，不设限量。--limit 按原始关系计数，重复和未解析端点占用名额",
                    "limitations":"原始条目不生成候选。用 search relations 查看原文、标识和未解析原因。出向列表最多 5000 项，施引续页需要 Key"
                },{
                    "provider":"opencitations","kind":"citation","one_of":["doi","pmid","omid"],
                    "usage":"search citation <SESSION_ID> --provider opencitations (--doi <DOI> | --pmid <PMID> | --omid br/<数字>) --direction <references|citations> [--limit N] [--background]",
                    "scope":"references 查种子引用的对象，citations 查引用种子的对象。不限制出版来源。可从标准输入设置 config provider set opencitations-token",
                    "execution":"默认同步，Index 整表返回。--limit 按原始顺序截取，重复、缺标识和未解析项也计数。匿名与带 Token 请求共享每 IP 每分钟 180 次限速",
                    "limitations":"仅保存引用关系，不生成候选或自动查证。用 search relations 查看两端标识和问题，选定 DOI 可另发 search exact"
                },{
                    "provider":"openalex","kind":"related","one_of":["work_id","doi"],
                    "usage":"search related <SESSION_ID> --provider openalex (--work-id <WORK_ID> | --doi <DOI>) [--limit <N>] [--background]",
                    "scope":"按单个种子读取 OpenAlex related_works，不限制出版来源",
                    "execution":"默认同步，取得全部推荐。--limit 按原始顺序限制关系数，用 search relations 核对端点",
                    "limitations":"最多 10 个相似 Work。相似性不能证明引用或版本关系"
                },{
                    "provider":"arxiv","kind":"keyword","any_of":["search","category","from","to"],
                    "usage":"search keyword <SESSION_ID> --provider arxiv [--search EXPR] [--category CATEGORY] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--sort-by relevance|lastUpdatedDate|submittedDate] [--sort-order ascending|descending] [--limit N] [--background]",
                    "scope":"仅预印本。至少指定表达式、类别或提交日期之一。类别如 cs.LG，可用 config sources set --arxiv 保存，检索时须显式选择",
                    "filters":"支持 ti:、au:、abs: 等字段和 AND、OR、ANDNOT。整段表达式加括号与 cat: 和 submittedDate 取交集。GMT 日期上下界均含当日",
                    "execution":"公开 Atom，无需凭据。默认同步，单连接且请求间隔至少三秒。按原生顺序取回，--limit 按原始条目计数，重复和异常条目也占名额",
                    "limitations":"省略限量时持续翻页，原生窗口为 30000 条。用 search show 查看实际条件、上游总量和分页问题。按编号及修订可另发 search exact"
                },{
                    "provider":"arxiv","kind":"exact","required":["id"],
                    "usage":"search exact <SESSION_ID> --provider arxiv --id <ID>... [--background]",
                    "scope":"新旧编号、arXiv: 前缀或摘要页 URL。裸号取最新版，附 vN 指定修订，分开去重。不限期刊或类别",
                    "execution":"公开 Atom，无需凭据。默认同步。每组至多 10 项，同一编号不同目标分组，单连接且请求间隔至少三秒",
                    "limitations":"修订不符不能确认命中或查无结果。选入后按需补查最新版。原始证据见 search result，当前书目见 library show"
                },{
                    "provider":"pubmed","kind":"citation","required":["pmid","direction"],
                    "usage":"search citation <SESSION_ID> --provider pubmed --pmid <PMID> --direction <references|citations> [--limit N] [--background]",
                    "scope":"一个 PMID，不限期刊。references 查参考文献，citations 查施引文献",
                    "execution":"匿名或从标准输入 config provider set ncbi-key。默认同步，剔除自指后按 ELink 顺序限量，重复和未解析关系都占名额。先保存关系，再分批 EFetch",
                    "limitations":"只涵盖 NCBI 提供的关联。search relations 查看原始位置和缺失 PMID，search show 查看限量和可能截断"
                },{
                    "provider":"pubmed","kind":"related","required":["pmid"],
                    "usage":"search related <SESSION_ID> --provider pubmed --pmid <PMID> [--limit N] [--background]",
                    "scope":"一个 PMID，不限期刊。仅表示相似性，不证明引用或版本关系，不触发自动补全",
                    "execution":"匿名或从标准输入 config provider set ncbi-key。默认同步，剔除自指后按 ELink 推荐顺序限量，重复和未解析关系都占名额。先保存关系，再分批 EFetch",
                    "limitations":"推荐列表可能截断。search relations 查看各次出现，search results 查看已核实文献"
                },{
                    "provider":"pubmed","kind":"keyword","required":["search"],
                    "usage":"search keyword <SESSION_ID> --provider pubmed --search EXPR [--scope journal] [--issn [ISSN...]] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--limit N] [--background]",
                    "scope":"仅期刊。省略 --issn 使用提交时配置的 ISSN 和 eISSN，显式列表全部替换，空范围不联网",
                    "filters":"PubMed 原生词组、布尔、字段与 MeSH 表达式整体加括号，与期刊和出版日期 [dp] 取交集，含首尾两天",
                    "execution":"默认同步。匿名或从标准输入 config provider set ncbi-key。按 ESearch History 分批 EFetch，--limit 跨组按原始 PMID 计，重复、缺失和范围外项也占名额",
                    "limitations":"需超过 9999 个 PMID 时按出版日期从早到晚分段，段内按原生顺序。分段可能重叠，不能累加总量。单日超窗、样本变化和应用警告见 search show"
                },{
                    "provider":"pubmed","kind":"exact","any_of":["pmid","doi"],
                    "usage":"search exact <SESSION_ID> --provider pubmed [--pmid <PMID>...] [--doi <DOI>...] [--background]",
                    "scope":"至少一个 PMID 或 DOI。支持 PubMed 文章 URL。先查 PMID 再查 DOI，各自按首次出现顺序去重，不限制期刊",
                    "execution":"默认同步。PMID 每组最多 100 项。匿名或通过标准输入 config provider set ncbi-key，带 Key 由表单 POST 发送",
                    "limitations":"PMID 用 EFetch。DOI 按 [aid] 查找，经 ESummary 和必要的 EFetch 核实唯一正式记录。多个竞争记录、应用警告和缺失项不记为空。用 search show 查看逐目标结局。选入后按 PreprintOf 或 PreprintIn 版本声明补查另一端的 PMID，可用 library refresh --pubmed-pmid 重查"
                },{
                    "provider":"europe_pmc","kind":"keyword","required":["scope"],
                    "usage":"search keyword <SESSION_ID> --provider europe-pmc --scope journal|preprint [--search EXPR] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--issn [ISSN...]] [--limit N] [--background]",
                    "scope":"journal 省略 --issn 使用提交时的 ISSN 和 eISSN，显式列表全部替换，空范围不联网。preprint 固定 SRC:PPR，不接受 --issn",
                    "filters":"Europe PMC 原生检索式整体与范围及 FIRST_PDATE 取交集，含首尾两日",
                    "execution":"公开 REST，无需凭据，默认同步。core 按来源键核实并记录覆盖。--limit 跨组、跨页按原始行计，含重复、异常和范围外记录",
                    "limitations":"各组独立按 cursorMark 翻页，范围可能重叠，总量不能相加。游标停滞、总量变化及范围外记录见 search show 的 groups[].problems"
                },{
                    "provider":"europe_pmc","kind":"citation","one_of":["key","pmid"],
                    "usage":"search citation <SESSION_ID> --provider europe-pmc (--key <SOURCE:ID> | --pmid <PMID>) --direction <references|citations> [--limit N] [--background]",
                    "scope":"公开 REST，无需凭据，不限制期刊。PMID 对应 MED。references 查参考文献，citations 查施引文献",
                    "execution":"默认同步，--limit 按原始关系计数，含重复和未匹配条目。先保存原文，再按合格来源键或缺键时的 DOI 核对 core",
                    "limitations":"用 search relations 查看原文、问题和 verification_results。仅唯一核实时设置 result_id。争议 DOI 不分配，独立候选可分别筛选，不递归查引用"
                },{
                    "provider":"europe_pmc","kind":"exact","one_of":["key","doi"],
                    "usage":"search exact <SESSION_ID> --provider europe-pmc (--key <SOURCE:ID>... | --doi <DOI>...) [--background]",
                    "scope":"来源键如 MED:31452104、PMC:PMC123、PPR:PPR97325，来源名转大写，记录号区分大小写。也可按 DOI 精查。不限期刊",
                    "execution":"公开 REST，无需凭据。默认同步，按首次出现顺序去重后逐项取 core，DOI 按游标核对全部命中",
                    "limitations":"MED 核对 PMID，PMC 核对 PMCID。PPR 关联编号不作为直接身份。DOI 有争议或取证未完成时保留可确认的原生记录，不分配 DOI 或记空覆盖。用 search show 查看逐项目标和问题。选入后按明确的 Preprint of / in 版本声明补查另一端的 PMID 或正式 PMCID。相似推断仅作线索。library refresh --europe-pmc 刷新 core（如 PMC:PMC456），--pubmed-pmid 查 PMID，--europe-pmc-reverse 按正式 PMID 反查预印本"
                },{
                    "provider":"pmlr","kind":"exact","required":["article"],
                    "usage":"search exact <SESSION_ID> --provider pmlr --article <ARTICLE>... [--background]",
                    "scope":"接受 PMLR 文章键或规范文章 URL，按首次出现顺序去重，不限制出版来源",
                    "execution":"公开 HTML，无需凭据。默认同步逐篇核查，--background 在接管后返回 search_id",
                    "limitations":"无 DOI 也可选入。OpenAlex 会议候选缺直接身份时按需核验文章。存在明确 arXiv 线索或调查、文献库内有匹配的题名、完整有序作者和会议年份声明时，select 可查卷。须由同一次修订与完整官方卷唯一匹配。conference.status 为 unresolved 时可独立收录，日后可能发生 UUID 冲突。地址、书目或 DOI 矛盾及未核实的 404 均不能确认覆盖"

                }]);
                guide.as_array_mut().unwrap().push(serde_json::json!({
                    "provider":"mesh","kind":"concept","vocabulary":"descriptor","one_of":["prefix","id"],
                    "usage":"search concept <SESSION_ID> --provider mesh --vocabulary descriptor (--prefix TEXT [--limit N] | --id ID) [--background]",
                    "scope":"MeSH Descriptor 编号如 D001249 或 http://id.nlm.nih.gov/mesh/D001249。用 search terms 查看首选词、同义词、树号、上下位、限定词和范围说明。另用 search keyword --provider pubmed --search 提交自选的 PubMed 原生表达式",
                    "execution":"匿名访问 U.S. National Library of Medicine (NLM) 的 MeSH RDF，默认同步。历史仅反映查询当时的结果，NLM 未背书本应用",
                    "limitations":"前缀查描述词名称，默认取 10 项，最多 50 项。达到限量可能截断，无上游总数。详情缺口见 incomplete_fields 和 search show 的 concept.problems"
                }));
                guide.as_array_mut().unwrap().push(serde_json::json!({
                    "provider":"lcsh","kind":"concept","vocabulary":"subject","one_of":["prefix","id"],
                    "usage":"search concept <SESSION_ID> --provider lcsh --vocabulary subject (--prefix TEXT [--limit N] | --id ID) [--background]",
                    "scope":"LCSH Subject 规范主题词。前缀可命中变体。按 sh85008180 或 http://id.loc.gov/authorities/subjects/sh85008180 查详情，用 search terms 读取规范标目、变体、上下位及相关主题、定义和范围说明",
                    "execution":"匿名访问美国国会图书馆的 Linked Data Service，默认同步。查词不创建文献候选",
                    "limitations":"前缀按原生顺序取一页，默认 10 项，最多 250 项。search show 中的 concept.total 为上游总数，limited 提示截断。详情缺口见 incomplete_fields 及 concept.problems"
                }));
                for (vocabulary,scope) in [
                    ("keyword","Keyword 标识如 machine-learning、keywords/machine-learning 或 https://openalex.org/keywords/machine-learning。另发 search keyword --keyword-id 过滤 Works"),
                    ("topic","Topic 标识如 T10181 或 https://openalex.org/T10181。另发 search keyword --topic-id 或 --primary-topic-id 过滤 Works"),
                ] {
                    guide.as_array_mut().unwrap().push(serde_json::json!({
                        "provider":"openalex","kind":"concept","vocabulary":vocabulary,"one_of":["prefix","id"],
                        "usage":format!("search concept <SESSION_ID> --provider openalex --vocabulary {vocabulary} (--prefix TEXT [--limit N] | --id ID) [--background]"),
                        "scope":scope,
                        "execution":"默认同步，可匿名或配置 OpenAlex Key。search terms 按原生顺序读取，不创建候选",
                        "limitations":"前缀只取自动补全建议，--limit 可再截取原始行。用 search show 查看上游总数、截断和问题，按标识另查详情"
                    }));
                }
                for provider in ["biorxiv","medrxiv"]{
                    guide.as_array_mut().unwrap().extend([
                        serde_json::json!({
                            "provider":provider,"kind":"interval","required":["from","to"],
                            "usage":format!("search interval <SESSION_ID> --provider {provider} --from YYYY-MM-DD --to YYYY-MM-DD [--category CATEGORY] [--limit N] [--background]"),
                            "scope":format!("发布区间含首尾，默认全部类别。config sources set --{provider} 可保存关注类别，检索时按名称显式选择一个，空格可写成下划线。无文本检索"),
                            "execution":"公开 details，按上游顺序取首发和修订。--limit 截取原始行，重复、无效和范围外行占名额。retrieved 包括末页超额行，included 是实际纳入范围的行数，limited 表示限量截断",
                            "limitations":"与另一平台共用访问节奏和冷却。异常保留已核实页，区间结果不提供 DOI 全修订覆盖"
                        }),
                        serde_json::json!({
                            "provider":provider,"kind":"exact","required":["doi"],
                            "usage":format!("search exact <SESSION_ID> --provider {provider} --doi <DOI>... [--background]"),
                            "scope":"指定平台自身的 10.1101 或 10.64898 DOI，不附 vN。按首次出现顺序去重，逐项查证全部修订",
                            "execution":"公开 details，无需凭据。仅已核实的最新版提供书目，首版提供首次公开证据，published 指向正式 DOI",
                            "limitations":"共享前缀不能确定平台。竞争声明不分配归属。合格 Exact 满足平台查证，失败、取消或未核实的空响应不关闭缺口"
                        })
                    ]);
                }
                guide
            })),
            Self::Interval{session_id,provider,from,to,category,limit,background}=>print_result(library.and_then(|_|{
                let server=if provider=="biorxiv"{Server::Biorxiv}else{Server::Medrxiv};
                ai4ld_core::run::search(session_id,Query::RxivInterval(Interval{server,from,to,category,limit}),background)
            })),
            Self::Group{args,group_by,group_limit,all_groups,sort,include_unknown} => print_result(library.and_then(|_|{
                let grouping=ai4ld_core::provider::openalex::Grouping{group_by,group_limit,all_groups,group_sort:sort,include_unknown};
                let (id,background)=(args.session_id,args.background);
                ai4ld_core::run::search(id,Query::OpenAlexGroup{conditions:args.keyword(),grouping},background)
            })),
            Self::Count(args) => print_result(library.and_then(|_| {
                let (id,background)=(args.session_id,args.background);
                ai4ld_core::run::search(id,Query::OpenAlexCount(args.keyword()),background)
            })),
            Self::Groups {search_id,part,page} => print_value(library.and_then(|lib|lib.search_groups(search_id,part,page.into()))),
            Self::GroupPages {search_id,page} => print_value(library.and_then(|lib|lib.search_group_pages(search_id,page.into()))),
            Self::Counts {search_id,page} => print_value(library.and_then(|lib|lib.search_counts(search_id,page.into()))),
            Self::Concept { session_id,provider,vocabulary,prefix,id,limit,background } => print_result(library.and_then(|_|{
                use ai4ld_core::provider::concept::{Lookup, Target, Vocabulary};
                let vocabulary = match (provider.as_str(), vocabulary.as_str()) {
                    ("openalex","keyword") => Vocabulary::Keyword,
                    ("openalex","topic") => Vocabulary::Topic,
                    ("mesh","descriptor") => Vocabulary::Descriptor,
                    ("lcsh","subject") => Vocabulary::Subject,
                    _ => {
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict,"词表与提供方不符。OpenAlex 支持 keyword 和 topic，MeSH 支持 descriptor，LCSH 支持 subject").exit()
                    },
                };
                let target=match id {
                    Some(id)=>Target::Id(id),
                    None=>Target::Prefix(prefix.unwrap()),
                };
                ai4ld_core::run::search(session_id, Query::Concept(Lookup {vocabulary, target,limit}),background)
            })),
            Self::Keyword(args) => print_result(library.and_then(|_| args.execute())),
            Self::Exact {
                session_id,
                provider, work_id, doi, pmid, article, id, key, background,
            } => {
                let query = match provider {
                    Provider::EuropePmc if !key.is_empty()=>Query::EuropePmcExact{key},
                    Provider::EuropePmc if !doi.is_empty() && work_id.is_empty() && pmid.is_empty()=>Query::EuropePmcDoiExact{doi},
                    Provider::EuropePmc => {
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "Europe PMC 仅支持 --key 或 --doi").exit()
                    }
                    _ if !key.is_empty()=>{
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "--key 仅适用于 Europe PMC").exit()
                    }
                    Provider::Arxiv if !id.is_empty()=>Query::ArxivExact{id},
                    Provider::Arxiv => {
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "arXiv 仅支持 --id").exit()
                    }
                    _ if !id.is_empty()=>{
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "--id 仅适用于 arXiv").exit()
                    }
                    Provider::Pmlr if !article.is_empty()=>Query::PmlrExact{article},
                    Provider::Pmlr => {
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "PMLR 仅支持 --article").exit()
                    }
                    _ if !article.is_empty()=>{
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "--article 仅适用于 PMLR").exit()
                    }
                    Provider::Pubmed if work_id.is_empty()=>Query::PubmedExact{pmid,doi},
                    Provider::Pubmed => {
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "PubMed 仅支持 --pmid、--doi").exit()
                    }
                    _ if !pmid.is_empty()=>{
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "--pmid 仅适用于 PubMed 精查").exit()
                    }
                    Provider::Biorxiv|Provider::Medrxiv if !work_id.is_empty()=>{
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict,"bioRxiv 与 medRxiv 仅支持 --doi").exit()
                    }
                    Provider::Biorxiv=>Query::RxivExact{server:Server::Biorxiv,doi},
                    Provider::Medrxiv=>Query::RxivExact{server:Server::Medrxiv,doi},
                    Provider::Crossref if !work_id.is_empty() => {
                        use clap::CommandFactory;
                        crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict, "Crossref 仅支持 --doi").exit()
                    }
                    Provider::Crossref=>Query::CrossrefExact {doi},
                    Provider::OpenAlex=>Query::OpenAlexExact{work_id,doi},
                };
                print_result(library.and_then(|_| {
                    ai4ld_core::run::search(session_id, query, background)
                }))
            }
            Self::Citation { options, direction,provider,pmid,omid,key } => print_result(library.and_then(|_| {
                let query=options.citation(&provider,direction,pmid,omid,key);
                ai4ld_core::run::search(options.session_id,query,options.background)
            })),
            Self::Related {options,provider,pmid} => print_result(library.and_then(|_| {
                use clap::CommandFactory;
                let limit=options.limit;
                let query=match (provider.as_str(),pmid) {
                    ("pubmed",Some(pmid))=>Query::PubmedRelated{pmid,limit},
                    ("openalex",None)=>Query::OpenAlexRelated{seed:options.openalex_seed(),limit},
                    _=>crate::Cli::command().error(clap::error::ErrorKind::ArgumentConflict,"PubMed 需要单个 PMID，OpenAlex 需要 DOI 或 Work ID").exit(),
                };
                ai4ld_core::run::search(options.session_id, query, options.background)
            })),
            Self::Relations {search_id,page} => print_value(library.and_then(|lib|lib.search_relations(search_id,page.into()))),
            Self::Present(i)=>i.respond(library,InterventionAction::Present),
            Self::Review(i)=>i.respond(library,InterventionAction::Review),
            Self::Status { search_id } => {
                print_value(library.and_then(|lib| lib.search_status(search_id)))
            }
            Self::Cancel { search_id } => {
                print_value(library.and_then(|_| ai4ld_core::run::cancel_search(search_id)))
            }
            Self::Wait { search_id } => {
                print_result(library.and_then(|_| ai4ld_core::run::wait_search_with_progress(search_id,progress())))
            }
            Self::History { session_id, page } => {
                print_value(library.and_then(|lib| lib.search_history(session_id, page.into())))
            }
            Self::Show { search_id } => print_value(library.and_then(|lib| lib.search(search_id))),
            Self::Terms {search_id,page} => print_value(library.and_then(|lib|lib.search_terms(search_id,page.into()))),
            Self::Sources {search_id,page} => print_value(library.and_then(|lib|lib.search_sources(search_id,page.into()))),
            Self::Results {
                search_id,
                first,
                page,
            } => print_value(
                library.and_then(|lib| lib.search_results(search_id, first, page.into())),
            ),
            Self::Result {
                result_id,
                include_abstract,
            } => print_value(library.and_then(|lib| {
                let mut detail = lib.search_result(result_id)?;
                if !include_abstract && let Some(evidence) = &mut detail.evidence {
                    evidence.abstract_text = None;
                }
                Ok(detail)
            })),
            Self::Select(batch)=>batch.execute(directory,Decision::Selected),
            Self::Exclude(batch)=>batch.execute(directory,Decision::Excluded),
            Self::Pending(batch)=>batch.execute(directory,Decision::Pending),
            Self::Candidate {
                candidate_id,
                include_abstract,
            } => print_value(library.and_then(|lib| {
                let candidate = lib.candidate(candidate_id)?;
                let mut evidence=lib.candidate_evidence(candidate_id)?;
                if !include_abstract {evidence.abstract_text=None;}
                Ok(CandidateDetail {
                    requested_id:candidate_id,
                    original_results:lib.original_results(candidate_id)?,
                    decisions:lib.decision_history(candidate_id)?,
                    candidate,
                    evidence,
                })
            })),
            Self::Candidates { session_id, page } => {
                print_value(library.and_then(|lib| lib.candidates(session_id, page.into())))
            }
            Self::Session(Session::Create { context }) => {
                print_value(library.and_then(|lib| lib.create_session(context)))
            }
            Self::Session(Session::List) => {
                print_value(library.and_then(|lib| lib.list_sessions()))
            }
            Self::Session(Session::Delete { session_id }) => print_value(library.and_then(|lib| {
                lib.delete_session(session_id)?;
                Ok(serde_json::json!({"session_id": session_id, "status": "deleted"}))
            })),
            Self::Session(Session::Show { session_id }) => {
                print_value(library.and_then(|lib| lib.session(session_id)))
            }
        }
    }
}

#[derive(serde::Serialize)]
struct CandidateDetail {
    #[serde(flatten)]
    candidate: ai4ld_core::library::search::Candidate,
    requested_id: Uuid,
    original_results: Vec<Uuid>,
    decisions: Vec<ai4ld_core::library::search::DecisionRecord>,
    evidence: ai4ld_core::library::Evidence,
}

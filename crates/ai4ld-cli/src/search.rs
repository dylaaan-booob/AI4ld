use crate::{print_result, print_value};
use ai4ld_core::library::search::{Page, Query};
use ai4ld_core::provider::{openalex::Citation, pages::TargetKey};
use ai4ld_core::{library::Library, resolve_directory};
use clap::Subcommand;
use std::{path::Path, process::ExitCode};
use uuid::Uuid;

#[derive(Subcommand)]
pub enum Search {
    /// 查看各提供方可用的查询条件、范围和限制
    Guide,
    /// 管理本机跨项目的文献调查
    #[command(subcommand)]
    Session(Session),
    /// 精查一个或多个 DOI 或 OpenAlex Work ID，不应用关注来源范围
    Exact {
        session_id: Uuid,
        #[arg(long, value_enum)]
        provider: Provider,
        #[arg(long,required_unless_present="work_id",num_args=1..)]
        doi: Vec<String>,
        /// 仅 OpenAlex，接受 W 编号或 OpenAlex Work URL
        #[arg(long,num_args=1..)]
        work_id: Vec<String>,
        /// 执行服务接管后返回检索身份，默认同步等待
        #[arg(long)]
        background: bool,
    },
    /// 查询 OpenAlex 出向参考文献、入向施引文献或原始参考条目
    Citation {
        #[command(flatten)]
        options: RelationOptions,
        #[arg(long, value_enum)]
        direction: Direction,
    },
    /// 查询 OpenAlex 相关 Works，仅表示相似性
    Related(RelationOptions),
    /// 按原始顺序读取关系、原始参考条目和未解析端点
    Relations {
        search_id: Uuid,
        #[command(flatten)]
        page: Pagination,
    },
    /// 查看本次检索进度或最终结局
    Status { search_id: Uuid },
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
    /// 读取当前候选及最近一次发现的证据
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
    Crossref,
    #[value(name = "openalex")]
    OpenAlex,
}

#[derive(Clone, clap::ValueEnum)]
pub enum Direction {
    /// 种子引用的 Works
    ReferencedWorks,
    /// 引用种子的 Works
    Cites,
    /// 参考条目原文及提供方链接，不生成候选
    RawReferences,
}

#[derive(clap::Args)]
pub struct RelationOptions {
    session_id: Uuid,
    #[arg(long, value_parser=["openalex"])]
    provider: String,
    /// 种子自身的 DOI
    #[arg(long, required_unless_present = "work_id", conflicts_with = "work_id")]
    doi: Option<String>,
    /// 种子 Work ID 或 OpenAlex Work URL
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
    fn seed(&self) -> TargetKey {
        match &self.doi {
            Some(d) => TargetKey::Doi(d.clone()),
            None => TargetKey::WorkId(self.work_id.clone().unwrap()),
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

impl Search {
    pub fn execute(self, directory: &Path) -> ExitCode {
        let library = resolve_directory(directory).and_then(|_| Library::local());
        match self {
            Self::Guide => print_value(library.map(|_| {
                serde_json::json!([{
                    "provider":"crossref","kind":"exact","required":["doi"],
                    "usage":"search exact <SESSION_ID> --provider crossref --doi <DOI>... [--background]",
                    "scope":"一个或多个 DOI，按规范化标识去重，不限制出版来源",
                    "execution":"默认同步联网，--background 在接管后返回 search_id。按组保留原生顺序，不限制取得量",
                    "limitations":"仅核实返回记录自身的 DOI，逐目标状态及未完成原因见 search show"
                },{
                    "provider":"openalex","kind":"exact","any_of":["work_id","doi"],
                    "usage":"search exact <SESSION_ID> --provider openalex [--work-id <WORK_ID>...] [--doi <DOI>...] [--background]",
                    "scope":"至少一个 Work ID 或 DOI，先查 Work ID 再查 DOI，各自按首次出现顺序去重，不限制出版来源",
                    "execution":"默认同步联网，--background 在接管后返回 search_id。按组保留原生顺序，不限制取得量",
                    "limitations":"位置关联保留发现证据，不能证明直接命中。用 search show 查看目标状态"
                },{
                    "provider":"openalex","kind":"citation","one_of":["work_id","doi"],
                    "usage":"search citation <SESSION_ID> --provider openalex (--work-id <WORK_ID> | --doi <DOI>) --direction <referenced-works|cites|raw-references> [--limit <N>] [--background]",
                    "scope":"仅按种子自身的标识核实，不限制出版来源。依次对应出向参考文献、入向施引文献和原始参考条目",
                    "execution":"默认同步，不设限量。--limit 按原始关系计数，重复和未解析端点占用名额",
                    "limitations":"原始条目不生成候选。用 search relations 查看原文、标识和未解析原因。出向列表最多 5000 项，施引续页需要 Key"
                },{
                    "provider":"openalex","kind":"related","one_of":["work_id","doi"],
                    "usage":"search related <SESSION_ID> --provider openalex (--work-id <WORK_ID> | --doi <DOI>) [--limit <N>] [--background]",
                    "scope":"按单个种子读取 OpenAlex related_works，不限制出版来源",
                    "execution":"默认同步，取得全部推荐。--limit 按原始顺序限制关系数，用 search relations 核对端点",
                    "limitations":"最多 10 个相似 Work。相似性不能证明引用或版本关系"
                }])
            })),
            Self::Exact {
                session_id,
                provider, work_id, doi, background,
            } => {
                let query = match provider {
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
            Self::Citation { options, direction } => print_result(library.and_then(|_| {
                ai4ld_core::run::search(options.session_id,Query::OpenAlexCitation {
                    seed: options.seed(),
                    direction: match direction {
                        Direction::ReferencedWorks => Citation::ReferencedWorks,
                        Direction::Cites => Citation::Cites,
                        Direction::RawReferences => Citation::RawReferences,
                    },
                    limit:options.limit,
                }, options.background)
            })),
            Self::Related(options) => print_result(library.and_then(|_| {
                ai4ld_core::run::search(options.session_id, Query::OpenAlexRelated {seed:options.seed(),limit:options.limit}, options.background)
            })),
            Self::Relations {search_id,page} => print_value(library.and_then(|lib|lib.search_relations(search_id,page.into()))),
            Self::Status { search_id } => {
                print_value(library.and_then(|lib| lib.search_status(search_id)))
            }
            Self::Cancel { search_id } => {
                print_value(library.and_then(|_| ai4ld_core::run::cancel_search(search_id)))
            }
            Self::Wait { search_id } => {
                print_value(library.and_then(|_| ai4ld_core::run::wait_search(search_id)))
            }
            Self::History { session_id, page } => {
                print_value(library.and_then(|lib| lib.search_history(session_id, page.into())))
            }
            Self::Show { search_id } => print_value(library.and_then(|lib| lib.search(search_id))),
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
            Self::Candidate {
                candidate_id,
                include_abstract,
            } => print_value(library.and_then(|lib| {
                let candidate = lib.candidate(candidate_id)?;
                let mut result = lib.search_result(candidate.latest_result)?;
                if !include_abstract && let Some(evidence) = &mut result.evidence {
                    evidence.abstract_text = None;
                }
                Ok(CandidateDetail {
                    candidate,
                    evidence: result.evidence,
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
    evidence: Option<ai4ld_core::library::Evidence>,
}

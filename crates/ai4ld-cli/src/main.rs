mod access;
mod material;
mod note;
mod provider;
mod run;
mod search;
mod source;

use ai4ld_core as core;
use clap::{Parser, Subcommand};
use core::browser::task::{InterventionAction, InterventionId, InterventionRevision};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(
    name = "ai4ld",
    version,
    about = "管理科研工作空间、共享文献和本地程序"
)]
struct Cli {
    /// 本次调用的工作目录，默认为进程当前目录
    #[arg(
        short = 'C',
        long,
        global = true,
        value_name = "DIR",
        default_value = "."
    )]
    directory: PathBuf,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 查找机构和 CARSI 产品，管理跨项目共享的访问服务
    #[command(subcommand)]
    Access(access::Access),
    /// 返回当前目录、科研项目、工作树和工作区笔记位置
    Context,
    /// 管理科研项目
    #[command(subcommand)]
    Project(Project),
    /// 管理当前科研项目的工作树
    #[command(subcommand)]
    Worktree(Worktree),
    /// 访问本机跨项目共享的文献库
    #[command(subcommand)]
    Library(Library),
    /// 管理正文、补充材料和后台获取任务
    #[command(subcommand)]
    Material(material::Material),
    /// 查找出版来源与核实原生标识
    #[command(subcommand)]
    Source(source::Source),
    /// 检索文献与管理调查
    #[command(subcommand)]
    Search(search::Search),
    /// 查询和控制独立执行的文献补全
    #[command(subcommand)]
    Completion(Completion),
    /// 独立托管本地程序并查询结果
    #[command(subcommand)]
    Run(run::Run),
    /// 管理用户全局配置
    #[command(subcommand)]
    Config(Config),
}

#[derive(Subcommand)]
enum Completion {
    /// 研究者选择处理后，呈现这次网页补全的原页或验证弹窗
    Present(WebIntervention),
    /// 请网页补全重新核实当前页面，验证未通过时继续等待
    Review(WebIntervention),
    /// 请求取消独立补全，最终结局通过 wait 或 status 查询
    Cancel { completion_id: uuid::Uuid },
    /// 按提交顺序读取指定 UUID 的补全记录
    History {
        paper_id: uuid::Uuid,
        #[command(flatten)]
        page: search::Pagination,
    },
    /// 读取补全交付状态、API 和网页阶段的进度与结局
    Status { completion_id: uuid::Uuid },
    /// 等待整次补全结算，包括自动接续的网页阶段。中断等待不取消执行
    Wait { completion_id: uuid::Uuid },
}

#[derive(clap::Args)]
struct WebIntervention {
    completion_id: uuid::Uuid,
    request_id: InterventionId,
    revision: InterventionRevision,
}

impl WebIntervention {
    fn respond(
        self,
        lib: core::Result<core::library::Library>,
        action: InterventionAction,
    ) -> ExitCode {
        print_value(lib.and_then(|lib| {
            core::library::completion::web::respond(
                &lib,
                self.completion_id,
                self.request_id,
                self.revision,
                action,
            )
        }))
    }
}

#[derive(clap::Args)]
struct RefreshArgs {
    paper_id: uuid::Uuid,
    /// 用 Crossref 精查指定 DOI
    #[arg(long,num_args=1..)]
    doi: Vec<String>,
    /// 用 Crossref 反查指定正式 DOI 的预印本
    #[arg(long,num_args=1..,value_name="DOI")]
    reverse: Vec<String>,
    /// 用 OpenAlex 按 DOI 查 Work
    #[arg(long,num_args=1..,value_name="DOI")]
    openalex_doi: Vec<String>,
    /// 按出版记录的 ISSN 或 eISSN 重新查证 OpenAlex 来源，优先查本机名录
    #[arg(long,num_args=1..,value_name="ISSN")]
    source_issn: Vec<String>,
    /// 用 PubMed 核实正式出版记录自身的 DOI
    #[arg(long,num_args=1..,value_name="DOI")]
    pubmed_doi: Vec<String>,
    /// 用 PubMed EFetch 按 PMID 刷新完整书目，包括版本声明所指的正式版或预印本
    #[arg(long,num_args=1..,value_name="PMID")]
    pubmed_pmid: Vec<String>,
    /// 仅用 PubMed ESummary 更新指定 PMID 的概要
    #[arg(long,num_args=1..,value_name="PMID")]
    pubmed_summary: Vec<String>,
    /// 用 Europe PMC 来源键刷新 core，含版本声明所指的正式 PMCID（如 PMC:PMC456）
    #[arg(long,num_args=1..,value_name="KEY")]
    europe_pmc: Vec<String>,
    /// 用 Europe PMC 按已确认的正式 PMID 反查预印本
    #[arg(long,num_args=1..,value_name="PMID")]
    europe_pmc_reverse: Vec<String>,
    /// 用 PMLR 文章键或规范文章 URL 刷新已确认的正式出版记录
    #[arg(long,num_args=1..,value_name="ARTICLE")]
    pmlr: Vec<String>,
    /// 用 arXiv 裸号刷新最新版，或附 vN 重查已精查的修订
    #[arg(long,num_args=1..,value_name="ID")]
    arxiv: Vec<String>,
    /// 按已核实的 bioRxiv 平台线索和自身 DOI 刷新全部修订
    #[arg(long,num_args=1..,value_name="DOI")]
    biorxiv: Vec<String>,
    /// 按已核实的 medRxiv 平台线索和自身 DOI 刷新全部修订
    #[arg(long,num_args=1..,value_name="DOI")]
    medrxiv: Vec<String>,
    /// 精查已关联的 OpenAlex Work
    #[arg(long,num_args=1..)]
    work_id: Vec<String>,
    /// 同次等待补全结局
    #[arg(long)]
    wait: bool,
}

#[derive(Subcommand)]
enum Library {
    /// 访问当前出版记录的文章页查证摘要、出版时间线和 PDF 线索，已有摘要也可执行。默认接管后返回
    WebComplete {
        paper_id: uuid::Uuid,
        /// 等到临时页关闭与补全结算，中断等待不取消任务
        #[arg(long)]
        wait: bool,
    },
    /// 仅用 API 查证缺少可靠覆盖的目标，含仅凭 ISSN 待核实的出版来源。默认在接管后返回
    Complete {
        paper_id: uuid::Uuid,
        /// 同次等待补全结局
        #[arg(long)]
        wait: bool,
    },
    /// 仅用 API 强制刷新全部或指定目标，包括已有可靠覆盖的目标
    Refresh(Box<RefreshArgs>),
    /// 按当前书目的出版来源统计文献，未决文献单列为 unresolved。将 source 值传给 library list --source 可列出对应文献
    Sources,
    /// 列出文献 UUID、题名和主要身份
    List {
        /// 按 library sources 的 source 值筛选当前书目。可用 OpenAlex Source ID、arxiv、biorxiv、medrxiv 或 unresolved
        #[arg(long)]
        source: Option<String>,
    },
    /// 按 UUID、正式版或预印本的直接标识查看当前书目、各出版记录的来源、关注与默认号码、版本证据及出版时间线
    Show {
        /// 文献 UUID 或直接标识，PMLR 可用完整文章键或出版方文章链接
        key: String,
        /// 包含当前书目与各条预印本记录的摘要及其来源
        #[arg(long = "abstract")]
        include_abstract: bool,
    },
    /// 读取或保存全局共享的文献笔记
    #[command(subcommand)]
    Note(note::Note),
    /// 预览永久删除的目标、材料原件、在途任务、影响和当前版本，供研究者核对
    DeletePreview { paper_id: uuid::Uuid },
    /// 仅在宿主取得研究者明确授权后，从全局文献库永久删除文献、身份、证据、共享笔记和可核实的材料原件
    Delete {
        paper_id: uuid::Uuid,
        /// 研究者授权所依据的 delete-preview 结果中的 revision
        #[arg(long, value_name = "REVISION")]
        authorized_revision: uuid::Uuid,
    },
}

#[derive(serde::Serialize)]
struct PaperDetail {
    #[serde(flatten)]
    paper: core::library::Paper,
    timeline: core::library::Timeline,
    source_scopes: Option<Vec<core::library::RecordScope>>,
}

#[derive(Subcommand)]
enum Project {
    /// 在默认科研目录中新建项目，提交空工作区笔记并返回主工作树上下文
    Create {
        /// 单个目录名，允许中文和空格
        name: String,
    },
    /// 原地注册已有目录或工作树，返回目标目录的上下文
    Register {
        dir: PathBuf,
        /// 首次注册时使用的项目名称，默认为主工作树目录名
        #[arg(long)]
        name: Option<String>,
        /// 新增工作树的默认存放目录，相对路径以本次调用的工作目录为基准
        #[arg(long, value_name = "DIR")]
        worktree_root: Option<PathBuf>,
    },
    /// 列出索引中可核实的科研项目
    List,
    /// 从当前工作树解除整个项目的注册，保留仓库和文件
    Unregister,
}

#[derive(Subcommand)]
enum Worktree {
    /// 创建关联工作树并返回初始化后的上下文
    Create {
        /// 单个目录名，允许中文和空格
        name: String,
        /// 新分支名，默认使用目录名
        #[arg(long, conflicts_with = "detach")]
        branch: Option<String>,
        /// 直接检出起始提交，不建分支
        #[arg(long)]
        detach: bool,
        /// 起始分支或提交，默认使用当前工作树的 HEAD
        #[arg(long, value_name = "START_POINT")]
        from: Option<String>,
    },
    /// 列出可用工作树并标记当前工作树
    List,
}

#[derive(Subcommand)]
enum Sources {
    /// 查看默认号码、各刊选用的号码、已知共享号码、会议和预印本类别
    Show,
    /// 按 --source-id 或 --paper 关注已核实的期刊，或替换该刊选用的号码
    #[command(group(clap::ArgGroup::new("target").required(true).args(["source_id", "paper"])))]
    Follow {
        /// 在本机已知的期刊 OpenAlex Source ID
        #[arg(long)]
        source_id: Option<String>,
        /// 按文献 UUID 或直接标识定位 Paper，关注当前书目已核实的期刊
        #[arg(long)]
        paper: Option<String>,
        /// 选用的一个或多个 ISSN 或 eISSN。仅缺号时可省略，首次核实无歧义的号码后自动纳入，已有选择不扩展
        #[arg(long, num_args = 1..)]
        issn: Vec<String>,
    },
    /// 取消对期刊的关注，保留其他选择仍需的号码
    Unfollow {
        /// 已关注期刊的 OpenAlex Source ID
        #[arg(long)]
        source_id: String,
    },
    /// 替换指定的列表，选项后不提供值表示清空该列表
    Set {
        /// 离线替换期刊默认号码，移除某刊最后一个选用号码会取消对该刊的关注
        #[arg(long,num_args=0..,required_unless_present_any=["conference","arxiv","biorxiv","medrxiv"])]
        issn: Option<Vec<String>>,
        /// 会议的 OpenAlex Source ID
        #[arg(long,num_args=0..)]
        conference: Option<Vec<String>>,
        /// arXiv 关注类别，例如 cs.LG。检索时用 --category 显式选择
        #[arg(long,num_args=0..)]
        arxiv: Option<Vec<String>>,
        /// bioRxiv 关注类别，例如 cell_biology。区间检索时用 --category 显式选择
        #[arg(long,num_args=0..)]
        biorxiv: Option<Vec<String>>,
        /// medRxiv 关注类别，例如 cardiovascular_medicine。区间检索时用 --category 显式选择
        #[arg(long,num_args=0..)]
        medrxiv: Option<Vec<String>>,
    },
}

#[derive(Subcommand)]
enum Config {
    /// 管理文献检索的关注来源
    #[command(subcommand)]
    Sources(Sources),
    /// 管理全局文献数据提供方的访问配置
    #[command(subcommand)]
    Provider(provider::Provider),
    /// 读取当前生效的配置
    Get { key: ConfigKey },
    /// 设置默认科研目录，按需创建目录并返回实际路径
    Set {
        key: ConfigKey,
        /// 相对路径以本次调用的工作目录为基准
        dir: PathBuf,
    },
}

#[derive(Clone, clap::ValueEnum)]
enum ConfigKey {
    /// 新建项目的默认科研目录
    ResearchDir,
}

fn main() -> ExitCode {
    if std::env::args_os().nth(1).as_deref() == Some(core::run::SERVICE_MODE.as_ref()) {
        return match core::run::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let cli = Cli::try_parse().unwrap_or_else(|error| {
        // clap normally echoes rejected arguments, including misplaced credentials.
        if error.use_stderr()
            && std::env::args_os()
                .skip_while(|arg| arg != "config")
                .any(|arg| arg == "provider")
        {
            clap::Error::raw(
                error.kind(),
                "请参阅 ai4ld config provider --help，配置值只能从标准输入读取。\n",
            )
            .exit();
        }
        if error.use_stderr()
            && std::env::args_os()
                .skip_while(|arg| arg != "material")
                .any(|arg| arg == "download")
        {
            clap::Error::raw(
                error.kind(),
                "请参阅 ai4ld material download --help，核对附件网址和目标参数。\n",
            )
            .exit();
        }
        error.exit();
    });
    match cli.command {
        Commands::Library(command) => {
            let directory = match core::resolve_directory(&cli.directory) {
                Ok(path) => path,
                Err(error) => return print_error(&error),
            };
            let library = core::library::Library::local();
            match command {
                Library::WebComplete { paper_id, wait } => print_result(library.and_then(|_| {
                    let report =
                        core::run::complete(paper_id, core::library::completion::Mode::Web, false)?;
                    if wait {
                        wait_completion(report.value.completion_id)
                    } else {
                        Ok(report)
                    }
                })),
                Library::Complete { paper_id, wait } => print_result(library.and_then(|_| {
                    core::run::complete(paper_id, core::library::completion::Mode::Complete, wait)
                })),
                Library::Refresh(args) => print_result(library.and_then(|_| {
                    let RefreshArgs {
                        paper_id,
                        doi,
                        reverse,
                        openalex_doi,
                        source_issn,
                        pubmed_doi,
                        pubmed_pmid,
                        pubmed_summary,
                        europe_pmc,
                        europe_pmc_reverse,
                        pmlr,
                        arxiv,
                        biorxiv,
                        medrxiv,
                        work_id,
                        wait,
                    } = *args;
                    core::run::complete(
                        paper_id,
                        core::library::completion::Mode::Refresh(
                            core::library::completion::Refresh {
                                doi,
                                reverse,
                                openalex_doi,
                                source_issn: source_issn.into(),
                                pubmed_doi: pubmed_doi.into(),
                                pubmed_pmid: pubmed_pmid.into(),
                                pubmed_summary: pubmed_summary.into(),
                                europe: Box::new(core::library::completion::EuropePmcRefresh {
                                    europe_pmc,
                                    europe_pmc_reverse,
                                }),
                                pmlr,
                                arxiv,
                                rxiv: Box::new(core::library::completion::RxivRefresh {
                                    biorxiv,
                                    medrxiv,
                                }),
                                work_id,
                            },
                        ),
                        wait,
                    )
                })),
                Library::Sources => print_value(library.and_then(|lib| lib.source_counts())),
                Library::List { source } => print_value(library.and_then(|lib| match source {
                    Some(key) => lib.list_by_source(&key),
                    None => lib.list(),
                })),
                Library::Show {
                    key,
                    include_abstract,
                } => print_result(library.and_then(|lib| {
                    let mut paper = lib.get(&key)?;
                    if !include_abstract {
                        paper.bibliography.abstract_text = None;
                        for preprint in &mut paper.preprints {
                            preprint.bibliography.abstract_text = None;
                        }
                    }
                    let (source_scopes, warnings) = match lib.source_scopes(&paper) {
                        Ok(scopes) => (Some(scopes), vec![]),
                        Err(error) => (None, vec![error]),
                    };
                    Ok(core::Report {
                        value: PaperDetail {
                            timeline: paper.timeline(),
                            source_scopes,
                            paper,
                        },
                        warnings,
                    })
                })),
                Library::Note(command) => command.execute(library, &directory),
                Library::DeletePreview { paper_id } => {
                    print_value(library.and_then(|lib| lib.delete_preview(paper_id)))
                }
                Library::Delete {
                    paper_id,
                    authorized_revision,
                } => print_result(library.and_then(|lib| {
                    let report = lib.delete(paper_id, authorized_revision)?;
                    Ok(core::Report {
                        value: serde_json::json!({"paper_id":paper_id, "status":"deleted"}),
                        warnings: report.warnings,
                    })
                })),
            }
        }
        Commands::Completion(command) => {
            let lib = core::resolve_directory(&cli.directory)
                .and_then(|_| core::library::Library::local());
            match command {
                Completion::Present(input) => input.respond(lib, InterventionAction::Present),
                Completion::Review(input) => input.respond(lib, InterventionAction::Review),
                Completion::History { paper_id, page } => {
                    print_value(lib.and_then(|lib| lib.completion_history(paper_id, page.into())))
                }
                Completion::Cancel { completion_id } => {
                    print_value(lib.and_then(|_| core::run::cancel_completion(completion_id)))
                }
                Completion::Status { completion_id } => {
                    print_value(lib.and_then(|lib| lib.completion_status(completion_id)))
                }
                Completion::Wait { completion_id } => {
                    print_result(lib.and_then(|_| wait_completion(completion_id)))
                }
            }
        }
        Commands::Material(command) => command.execute(&cli.directory),
        Commands::Access(command) => command.execute(),
        Commands::Source(command) => command.execute(&cli.directory),
        Commands::Search(command) => command.execute(&cli.directory),
        Commands::Run(command) => command.execute(&cli.directory),
        Commands::Project(Project::Register {
            dir,
            name,
            worktree_root,
        }) => print_result(core::register_project(
            &cli.directory,
            &dir,
            name.as_deref(),
            worktree_root.as_deref(),
        )),
        Commands::Project(Project::List) => print_result(
            core::resolve_directory(&cli.directory).and_then(|_| core::list_projects()),
        ),
        Commands::Project(Project::Unregister) => {
            print_result(core::unregister_project(&cli.directory))
        }
        Commands::Config(config) => {
            let directory = match core::resolve_directory(&cli.directory) {
                Ok(path) => path,
                Err(error) => return print_error(&error),
            };
            let result = match config {
                Config::Sources(Sources::Show) => return print_value(core::sources()),
                Config::Sources(Sources::Follow {
                    source_id,
                    paper,
                    issn,
                }) => {
                    return print_value(match paper {
                        Some(key) => core::follow_paper_journal(&key, issn),
                        None => core::follow_journal(&source_id.expect("required by clap"), issn),
                    });
                }
                Config::Sources(Sources::Unfollow { source_id }) => {
                    return print_value(core::unfollow_journal(&source_id));
                }
                Config::Sources(Sources::Set {
                    issn,
                    conference,
                    arxiv,
                    biorxiv,
                    medrxiv,
                }) => {
                    return print_value(core::set_sources(
                        issn, conference, arxiv, biorxiv, medrxiv,
                    ));
                }
                Config::Provider(command) => return print_value(command.execute()),
                Config::Get {
                    key: ConfigKey::ResearchDir,
                } => core::research_dir().map(|dir| dir.path),
                Config::Set {
                    key: ConfigKey::ResearchDir,
                    dir,
                } => core::set_research_dir(&directory, &dir),
            };
            match result {
                Ok(path) => {
                    println!("{}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => print_error(&err),
            }
        }
        Commands::Project(Project::Create { name }) => print_result(
            core::resolve_directory(&cli.directory).and_then(|_| core::create_project(&name)),
        ),
        Commands::Context => print_result(core::context(&cli.directory)),
        Commands::Worktree(Worktree::Create {
            name,
            branch,
            detach,
            from,
        }) => {
            let checkout = if detach {
                core::Checkout::Detached
            } else {
                core::Checkout::NewBranch(branch.as_deref())
            };
            print_result(core::create_worktree(
                &cli.directory,
                &name,
                checkout,
                from.as_deref(),
            ))
        }
        Commands::Worktree(Worktree::List) => print_result(core::list_worktrees(&cli.directory)),
    }
}

fn intervention_progress(
    key: &'static str,
) -> impl FnMut(uuid::Uuid, Option<&core::access::prepare::Pending>) {
    let mut last = None;
    move |id, pending| {
        if last.as_ref() == pending {
            return;
        }
        last = pending.cloned();
        let Some(pending) = pending else {
            return;
        };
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
            serde_json::json!({
                "level":"info","code":code,(key):id,"message":pending.reason,
                "feedback":pending.feedback,"request_id":pending.id,"revision":pending.revision
            })
        );
    }
}

fn wait_completion(
    id: uuid::Uuid,
) -> core::Result<core::Report<core::library::completion::Summary>> {
    let mut notify = intervention_progress("completion_id");
    core::run::wait_completion_with_progress(id, |summary| {
        notify(
            id,
            summary.web.as_ref().and_then(|w| w.intervention.as_ref()),
        )
    })
}

fn print_value<T: serde::Serialize>(result: core::Result<T>) -> ExitCode {
    print_result(result.map(|value| core::Report {
        value,
        warnings: Vec::new(),
    }))
}

fn print_result<T: serde::Serialize>(result: core::Result<core::Report<T>>) -> ExitCode {
    match result {
        Ok(core::Report { value, warnings }) => {
            for warning in warnings {
                diagnose("warning", &warning)
            }
            println!("{}", serde_json::to_string(&value).unwrap());
            ExitCode::SUCCESS
        }
        Err(err) => print_error(&err),
    }
}

fn print_error(error: &core::Error) -> ExitCode {
    diagnose("error", error);
    failure_status(&error.kind)
}

fn failure_status(kind: &core::ErrorKind) -> ExitCode {
    match kind {
        core::ErrorKind::UserInterventionRequired => ExitCode::from(4),
        _ => ExitCode::FAILURE,
    }
}

fn diagnose(level: &str, error: &core::Error) {
    eprintln!("{}", diagnostic(level, error));
}

fn diagnostic(level: &str, error: &core::Error) -> serde_json::Value {
    use core::ErrorKind::*;
    let code = match error.kind {
        ResearchDirRegistration => "research_dir_registration",
        ResearchDirInRepository => "research_dir_in_repository",
        Config => "config_error",
        AccessConflict => "access_conflict",
        InvalidBranchName => "invalid_branch_name",
        BranchAlreadyExists => "branch_already_exists",
        InvalidStartPoint => "invalid_start_point",
        InvalidWorktreeRoot => "invalid_worktree_root",
        WorktreeUnavailable => "worktree_unavailable",
        PathAlreadyExists => "path_already_exists",
        InvalidDirectoryName => "invalid_directory_name",
        InvalidProjectName => "invalid_project_name",
        InvalidDirectory => "invalid_directory",
        UserInterventionRequired => "user_intervention_required",
        IndexReadFailed => "index_read_failed",
        IndexUpdateFailed => "index_update_failed",
        LibraryStore => "library_store_error",
        InvalidRegistry => "invalid_registry",
        RegistryAccess => "registry_access",
        RegistryChanged => "registry_changed",
        UnsupportedRegistryFormat => "unsupported_registry_format",
        SearchInterrupted => "search_interrupted",
        SearchFailed => "search_failed",
        CompletionInterrupted => "completion_interrupted",
        CompletionNotFound => "completion_not_found",
        SearchNotFound => "search_not_found",
        InvalidQuery => "invalid_query",
        SearchSessionNotFound => "search_session_not_found",
        MaterialCancelled => "material_cancelled",
        AcquisitionInterrupted => "acquisition_interrupted",
        AcquisitionNotFound => "acquisition_not_found",
        MaterialDownloadFailed => "material_download_failed",
        InvalidSupplementTarget => "invalid_supplement_target",
        MaterialCopyFailed => "material_copy_failed",
        NoBodySource => "no_body_source",
        InvalidBody => "invalid_body",
        BodyExists => "body_exists",
        StaleOriginal => "stale_original",
        OriginalChanged => "original_changed",
        OriginalInaccessible => "original_inaccessible",
        OriginalMissing => "original_missing",
        OriginalOpenFailed => "original_open_failed",
        OriginalPresent => "original_present",
        MaterialBusy => "material_busy",
        MaterialCleanupFailed => "material_cleanup_failed",
        MaterialPublicationFailed => "material_publication_failed",
        MaterialAssociationFailed => "material_association_failed",
        PaperNotFound => "paper_not_found",
        InvalidNoteBase => "invalid_note_base",
        UnresolvedNoteConflict => "unresolved_note_conflict",
        NoteMergeFailed => "note_merge_failed",
        WorkspaceNoteCommitFailed => "workspace_note_commit_failed",
        WorkspaceNoteIgnored => "workspace_note_ignored",
        WorkspaceNoteConflict => "workspace_note_conflict",
        NotARepository => "not_a_repository",
        NotAWorktree => "not_a_worktree",
        UnsupportedRepositoryLayout => "unsupported_repository_layout",
        NestedRepository => "nested_repository",
        ProjectUnavailable => "project_unavailable",
        ProjectNotRegistered => "project_not_registered",
        RunInterrupted => "run_interrupted",
        RunNotFound => "run_not_found",
        RunStore => "run_store_error",
        RunLogMissing => "run_log_missing",
        RunLogUnreadable => "run_log_unreadable",
        RunSnapshot => "run_snapshot_failed",
        RunFile => "run_file_failed",
        Runtime => "runtime_error",
        ProgramStart => "program_start_failed",
        Git => "git_error",
        Io => "io_error",
    };
    let mut diagnostic = serde_json::json!({"level":level,"code":code,"message":error.message});
    if let Some(path) = &error.path {
        diagnostic["path"] = path.to_string_lossy().into();
    }
    if let Some(cause) = &error.cause {
        diagnostic["cause"] = cause.as_str().into();
    }
    if let Some(id) = &error.run_id {
        diagnostic["run_id"] = id.as_str().into();
    }
    if let Some(id) = &error.completion_id {
        diagnostic["completion_id"] = id.to_string().into();
    }
    if let Some(id) = &error.search_id {
        diagnostic["search_id"] = id.to_string().into();
    }
    diagnostic
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_intervention_requires_exit_four() {
        assert_eq!(
            failure_status(&core::ErrorKind::UserInterventionRequired),
            ExitCode::from(4)
        );
        assert_eq!(failure_status(&core::ErrorKind::Git), ExitCode::FAILURE);
    }
}

#[cfg(test)]
mod reference;

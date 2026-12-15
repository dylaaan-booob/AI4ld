use crate::{print_result, print_value};
use ai4ld_core::{
    browser::task::{InterventionAction, InterventionId, InterventionRevision},
    library::{
        Library,
        material::{Access, Import, Kind, Original, Target as Destination},
    },
    resolve_directory, run,
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};
use uuid::Uuid;

#[derive(clap::Subcommand)]
pub enum Material {
    /// 复制本地普通文件，保留源文件，默认等待执行服务关联原件。无需摘要或浏览器
    Import {
        /// 选入后取得的 Paper UUID
        paper_id: Uuid,
        /// body 仅接受以 %PDF- 开头的正文，已有正文时拒绝覆盖。每次 supplement 新增独立附件
        #[arg(value_enum)]
        kind: Role,
        /// 导入源，相对路径以本次工作目录为准
        file: PathBuf,
        /// 原件的版本说明，省略表示未知
        #[arg(long)]
        version: Option<String>,
        /// 执行服务接管后即返回 acquisition_id
        #[arg(long)]
        background: bool,
    },
    /// 按当前出版记录获取正文，已有可用原件时直接复用。默认返回 acquisition_id，无需摘要
    Body {
        /// 选入后取得的 Paper UUID
        paper_id: Uuid,
        /// 修复已确认缺失的正文
        #[arg(long, num_args = 2, value_names = ["MATERIAL_ID", "ORIGINAL_ID"], conflicts_with = "replace")]
        repair: Option<Vec<Uuid>>,
        /// 明确替换当前正文，可能改变版本。关联成功后才退役旧件
        #[arg(long, num_args = 2, value_names = ["MATERIAL_ID", "ORIGINAL_ID"])]
        replace: Option<Vec<Uuid>>,
        /// 等到任务完成并返回材料详情
        #[arg(long)]
        wait: bool,
    },
    /// 匿名下载公网 HTTP(S) 附件，默认返回 acquisition_id。需要登录时在普通用户页下载后显式导入
    Download {
        /// 选入后取得的 Paper UUID
        paper_id: Uuid,
        /// 明确指定的公开附件网址。禁止登录信息、非公网目标和 HTTPS 降级
        url: String,
        /// 修复已确认缺失的附件
        #[arg(long, num_args = 2, value_names = ["MATERIAL_ID", "ORIGINAL_ID"], conflicts_with = "replace")]
        repair: Option<Vec<Uuid>>,
        /// 明确替换当前附件，关联成功后才退役旧件
        #[arg(long, num_args = 2, value_names = ["MATERIAL_ID", "ORIGINAL_ID"])]
        replace: Option<Vec<Uuid>>,
        /// 等到原件关联完成并返回材料详情
        #[arg(long)]
        wait: bool,
    },
    /// 用本地文件修复已确认缺失的原件，保留材料标识，默认等待关联
    Repair(Change),
    /// 用本地文件明确替换当前原件，默认等待关联，关联成功后才退役旧件
    Replace(Change),
    /// 研究者选择处理后，呈现这次正文获取等待验证的原页或弹窗
    Present(Intervention),
    /// 请求复核当前页面，验证未通过时继续等待
    Review(Intervention),
    /// 查看材料获取进度、正文访问障碍与恢复、待介入请求、传输终态、原件关联及清理结果
    Status { acquisition_id: Uuid },
    /// 等待材料获取结算，待介入时在 stderr 提示，中断等待不取消任务
    Wait {
        acquisition_id: Uuid,
        /// 在 stderr 逐行报告任务 ID、已收字节和已知总量
        #[arg(long)]
        progress: bool,
    },
    /// 请求停止尚未完成的传输。受理后请用 wait 核对实际结果
    Cancel { acquisition_id: Uuid },
    /// 查看笔记是否有内容、各份材料与原件身份、版本、可用性和可读路径
    List { paper_id: Uuid },
    /// 重新核实原件后，请求 macOS 用默认应用打开
    Open(Target),
    /// 重新核实原件后，请求 Finder 在文件夹中选中它
    Locate(Target),
    /// 移除指定材料，保留 Paper、笔记和其他材料。写入期间须等待或取消并等待结算
    Remove(Target),
}

#[derive(clap::Args)]
pub struct Intervention {
    acquisition_id: Uuid,
    /// status 的 intervention.id
    request_id: InterventionId,
    /// status 的 intervention.revision
    revision: InterventionRevision,
}

impl Intervention {
    fn respond(self, action: InterventionAction) -> ExitCode {
        print_value(Library::local().and_then(|lib| {
            lib.respond_material(self.acquisition_id, self.request_id, self.revision, action)
        }))
    }
}

#[derive(clap::Args)]
pub struct Change {
    #[command(flatten)]
    target: Target,
    /// 本地普通文件，正文须以 %PDF- 开头，保留导入源
    file: PathBuf,
    /// 新原件的版本说明，省略表示未知
    #[arg(long)]
    version: Option<String>,
    /// 执行服务接管后即返回 acquisition_id
    #[arg(long)]
    background: bool,
}

#[derive(clap::Args)]
pub struct Target {
    /// 材料所属的 Paper UUID
    paper_id: Uuid,
    /// material list 中的材料标识
    material_id: Uuid,
    /// 同一项的当前原件标识。原件已变化时须重新核对
    original_id: Uuid,
}

impl From<Target> for Original {
    fn from(value: Target) -> Self {
        Self {
            paper_id: value.paper_id,
            material_id: value.material_id,
            original_id: value.original_id,
        }
    }
}

#[derive(Clone, clap::ValueEnum)]
pub enum Role {
    Body,
    Supplement,
}

impl Change {
    fn execute(self, directory: &Path, target: fn(Original) -> Destination) -> ExitCode {
        submit(
            self.background,
            Import {
                target: target(self.target.into()),
                file: directory.join(self.file),
                version: self.version,
            },
        )
    }
}

impl Material {
    pub fn execute(self, directory: &Path) -> ExitCode {
        let dir = match resolve_directory(directory) {
            Ok(dir) => dir,
            Err(error) => return crate::print_error(&error),
        };
        match self {
            Self::Open(target) => print_value(
                Library::local().and_then(|lib| lib.access_original(target.into(), Access::Open)),
            ),
            Self::Locate(target) => print_value(
                Library::local().and_then(|lib| lib.access_original(target.into(), Access::Locate)),
            ),
            Self::Remove(target) => {
                print_result(Library::local().and_then(|lib| lib.remove_material(target.into())))
            }
            Self::List { paper_id } => {
                print_value(Library::local().and_then(|lib| lib.materials(paper_id)))
            }
            Self::Body {
                paper_id,
                repair,
                replace,
                wait,
            } => {
                let target = destination(paper_id, Kind::Body, repair, replace);
                acquire(!wait, |id| run::acquire_body(id, target))
            }
            Self::Download {
                paper_id,
                url,
                repair,
                replace,
                wait,
            } => {
                let target = destination(paper_id, Kind::Supplement, repair, replace);
                acquire(!wait, |id| run::submit_supplement(id, target, url))
            }
            Self::Replace(change) => change.execute(&dir, Destination::Replace),
            Self::Repair(change) => change.execute(&dir, Destination::Repair),
            Self::Present(input) => input.respond(InterventionAction::Present),
            Self::Review(input) => input.respond(InterventionAction::Review),
            Self::Status { acquisition_id } => {
                print_value(Library::local().and_then(|lib| lib.acquisition_status(acquisition_id)))
            }
            Self::Cancel { acquisition_id } => {
                let result =
                    Library::local().and_then(|lib| lib.cancel_acquisition(acquisition_id));
                print_value(result.map(|accepted| {
                    serde_json::json!({"acquisition_id":acquisition_id, "accepted":accepted})
                }))
            }
            Self::Wait {
                acquisition_id,
                progress,
            } => {
                let mut last = None;
                let mut notify = crate::intervention_progress("acquisition_id");
                let task = run::wait_material_with_progress(acquisition_id, |task| {
                    notify(acquisition_id, task.intervention.as_ref());
                    let current = (task.bytes, task.total, task.transfer, task.writer_closed);
                    if progress && last != Some(current) {
                        last = Some(current);
                        eprintln!(
                            "{}",
                            serde_json::json!({"level":"progress","acquisition_id":acquisition_id,
                            "bytes":task.bytes,"total":task.total,"transfer":task.transfer,"writer_closed":task.writer_closed})
                        );
                    }
                });
                match task {
                    Ok(status) => print_value(Ok(status)),
                    Err(error) => acquisition_error(acquisition_id, &error),
                }
            }
            Self::Import {
                paper_id,
                kind,
                file,
                version,
                background,
            } => submit(
                background,
                Import {
                    target: Destination::New {
                        paper_id,
                        kind: match kind {
                            Role::Body => Kind::Body,
                            Role::Supplement => Kind::Supplement,
                        },
                    },
                    file: dir.join(file),
                    version,
                },
            ),
        }
    }
}

fn submit(background: bool, request: Import) -> ExitCode {
    acquire(background, |id| run::submit_material(id, request))
}

fn acquire(background: bool, submit: impl FnOnce(Uuid) -> ai4ld_core::Result<()>) -> ExitCode {
    let id = Uuid::new_v4();
    if let Err(error) = submit(id) {
        return acquisition_error(id, &error);
    }
    if background {
        print_value(Ok(serde_json::json!({"acquisition_id":id})))
    } else {
        match run::wait_material(id).and_then(|task| task.result()) {
            Ok(report) => print_result(Ok(report)),
            Err(error) => acquisition_error(id, &error),
        }
    }
}

fn acquisition_error(id: Uuid, error: &ai4ld_core::Error) -> ExitCode {
    let mut diagnostic = crate::diagnostic("error", error);
    diagnostic["acquisition_id"] = id.to_string().into();
    eprintln!("{diagnostic}");
    crate::failure_status(&error.kind)
}

fn destination(
    paper_id: Uuid,
    kind: Kind,
    repair: Option<Vec<Uuid>>,
    replace: Option<Vec<Uuid>>,
) -> Destination {
    let original = |ids: Vec<Uuid>| Original {
        paper_id,
        material_id: ids[0],
        original_id: ids[1],
    };
    if let Some(ids) = repair {
        Destination::Repair(original(ids))
    } else if let Some(ids) = replace {
        Destination::Replace(original(ids))
    } else {
        Destination::New { paper_id, kind }
    }
}

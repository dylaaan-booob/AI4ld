use crate::{print_result, print_value};
use ai4ld_core::{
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
    },
    /// 用本地文件明确替换当前原件，关联成功后才退役旧件
    Replace(Change),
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
pub struct Change {
    #[command(flatten)]
    target: Target,
    /// 本地普通文件，正文须以 %PDF- 开头，保留导入源
    file: PathBuf,
    /// 新原件的版本说明，省略表示未知
    #[arg(long)]
    version: Option<String>,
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
            Self::Replace(change) => print_result(run::import_material(Import {
                target: Destination::Replace(change.target.into()),
                file: dir.join(change.file),
                version: change.version,
            })),
            Self::Import {
                paper_id,
                kind,
                file,
                version,
            } => print_result(run::import_material(Import {
                target: Destination::New {
                    paper_id,
                    kind: match kind {
                        Role::Body => Kind::Body,
                        Role::Supplement => Kind::Supplement,
                    },
                },
                file: dir.join(file),
                version,
            })),
        }
    }
}

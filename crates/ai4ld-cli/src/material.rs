use crate::{print_result, print_value};
use ai4ld_core::{
    library::{
        Library,
        material::{Import, Kind},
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
    /// 查看笔记是否有内容、各份材料与原件身份、版本、可用性和可读路径
    List { paper_id: Uuid },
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
            Self::List { paper_id } => {
                print_value(Library::local().and_then(|lib| lib.materials(paper_id)))
            }
            Self::Import {
                paper_id,
                kind,
                file,
                version,
            } => print_result(run::import_material(Import {
                paper_id,
                kind: match kind {
                    Role::Body => Kind::Body,
                    Role::Supplement => Kind::Supplement,
                },
                file: dir.join(file),
                version,
            })),
        }
    }
}

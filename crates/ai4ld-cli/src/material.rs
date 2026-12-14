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
        /// 执行服务接管后即返回 acquisition_id
        #[arg(long)]
        background: bool,
    },
    /// 查看材料获取进度、传输终态、原件关联及清理结果
    Status { acquisition_id: Uuid },
    /// 等待材料获取结算，中断等待不取消任务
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
                let task = run::wait_material_with_progress(acquisition_id, |task| {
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
            } => {
                let id = Uuid::new_v4();
                if let Err(error) = run::submit_material(
                    id,
                    Import {
                        paper_id,
                        kind: match kind {
                            Role::Body => Kind::Body,
                            Role::Supplement => Kind::Supplement,
                        },
                        file: dir.join(file),
                        version,
                    },
                ) {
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
        }
    }
}

fn acquisition_error(id: Uuid, error: &ai4ld_core::Error) -> ExitCode {
    let mut diagnostic = crate::diagnostic("error", error);
    diagnostic["acquisition_id"] = id.to_string().into();
    eprintln!("{diagnostic}");
    crate::failure_status(&error.kind)
}

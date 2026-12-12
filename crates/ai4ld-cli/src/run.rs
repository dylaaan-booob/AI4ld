use super::print_result;
use ai4ld_core::{resolve_directory, run};
use clap::Subcommand;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Subcommand)]
pub enum Run {
    /// 在注册工作树中启动程序，确认启动后返回 Run ID
    Start {
        /// 预先保存的 UUID，省略时自动生成。失联后用原 ID 查询或重提，重新执行请换新 ID
        #[arg(long, value_name = "UUID")]
        run_id: Option<run::RunId>,
        /// 程序启动前采集普通文件，可重复指定
        #[arg(long, value_name = "FILE")]
        before: Vec<PathBuf>,
        /// 启动前采集并保存托管副本，可重复指定
        #[arg(long, value_name = "FILE")]
        copy_before: Vec<PathBuf>,
        /// 主进程退出后采集普通文件，声明时可以不存在，可重复指定
        #[arg(long, value_name = "FILE")]
        after: Vec<PathBuf>,
        /// 主进程退出后采集并保存托管副本，可重复指定
        #[arg(long, value_name = "FILE")]
        copy_after: Vec<PathBuf>,
        /// 对 --before 和 --after 只记录大小，托管副本始终计算哈希
        #[arg(long)]
        defer_hash: bool,
        /// PROGRAM [ARG…]，相对路径以执行目录为准。裸名称先查本次 PATH，未命中时补查登录 Shell 环境
        ///
        /// 参数原样传递，标准输入为 EOF。管道和重定向需显式运行 Shell。
        ///
        /// 程序路径、参数和输出会保存，请通过环境、凭据存储或适当文件传递凭据。
        #[arg(last = true, required = true, num_args = 1..)]
        command: Vec<String>,
    },
    /// 按本次工作目录补充文件关联，记录补充时的内容
    Attach {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
        /// 工作树内外的普通文件，原有记录保持不变
        file: PathBuf,
        /// 保存本次关联的托管副本，计算 SHA-256
        #[arg(long, conflicts_with = "defer_hash")]
        copy: bool,
        /// 只记录文件大小，延后计算当前哈希
        #[arg(long)]
        defer_hash: bool,
    },
    /// 按 Run ID 查询启动、运行和退出状态
    Status {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
    },
    /// 按 Run ID 读取运行结果、启动时的工作空间信息和托管副本路径
    Result {
        /// 分别校验原文件和托管副本，比较当前与采集时的 SHA-256
        #[arg(long)]
        verify: bool,
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
    },
}

impl Run {
    pub fn execute(self, directory: &Path) -> ExitCode {
        match self {
            Self::Start {
                mut command,
                run_id,
                before,
                copy_before,
                after,
                copy_after,
                defer_hash,
            } => {
                let program = command.remove(0);
                print_result(run::start(
                    directory,
                    program,
                    command,
                    run_id,
                    run::FilePlan {
                        before,
                        copy_before,
                        after,
                        copy_after,
                        defer_hash,
                    },
                ))
            }
            Self::Attach {
                run_id,
                file,
                copy,
                defer_hash,
            } => print_result(
                resolve_directory(directory)
                    .and_then(|dir| run::attach(&run_id, &dir, &file, defer_hash, copy)),
            ),
            Self::Status { run_id } => {
                print_result(resolve_directory(directory).and_then(|_| run::status(&run_id)))
            }
            Self::Result { run_id, verify } => print_result(
                resolve_directory(directory).and_then(|_| run::result(&run_id, verify)),
            ),
        }
    }
}

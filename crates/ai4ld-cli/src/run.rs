use super::print_result;
use ai4ld_core::{resolve_directory, run};
use clap::Subcommand;
use std::{path::Path, process::ExitCode};

#[derive(Subcommand)]
pub enum Run {
    /// 在注册工作树中启动程序，确认启动后返回 Run ID
    Start {
        /// 预先保存的 UUID，省略时自动生成。失联后用原 ID 查询或重提，重新执行请换新 ID
        #[arg(long, value_name = "UUID")]
        run_id: Option<run::RunId>,
        /// PROGRAM [ARG…]，程序路径和原样参数。参数与输出会保存，标准输入为 EOF
        #[arg(last = true, required = true, num_args = 1..)]
        command: Vec<String>,
    },
    /// 按 Run ID 查询启动、运行和退出状态
    Status {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
    },
    /// 按 Run ID 读取运行结果与启动时的工作空间信息
    Result {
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
            } => {
                let program = command.remove(0);
                print_result(run::start(directory, program, command, run_id))
            }
            Self::Status { run_id } => {
                print_result(resolve_directory(directory).and_then(|_| run::status(&run_id)))
            }
            Self::Result { run_id } => {
                print_result(resolve_directory(directory).and_then(|_| run::result(&run_id)))
            }
        }
    }
}

use super::print_result;
use ai4ld_core::{resolve_directory, run};
use clap::{
    Subcommand,
    builder::{PossibleValuesParser, TypedValueParser},
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Subcommand)]
pub enum Run {
    /// 在注册工作树中启动程序，默认确认启动后返回 Run ID。Ctrl-C 可请求取消尚未完成的准备
    Start {
        /// 等待主进程退出和结果结算，失联时返回能确认的状态
        #[arg(long)]
        wait: bool,
        /// 预先保存的 UUID，省略时自动生成。失联后用原 ID 查询或重提，重新执行请换新 ID
        #[arg(long, value_name = "UUID")]
        run_id: Option<run::RunId>,
        /// 启动前在原仓库按索引跟踪范围留存磁盘版本，失败时不启动程序
        #[arg(long)]
        snapshot: bool,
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
    /// 在原仓库补留可证实与启动前跟踪内容一致的 Git 版本
    Snapshot {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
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
    /// 请求停止受控进程组，默认发送 SIGTERM，不自动升级。用 wait 确认实际结果
    Stop {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
        /// 发送 SIGKILL，程序将没有机会保存检查点
        #[arg(long)]
        force: bool,
    },
    /// 等待退出和结算，无法继续确认时返回已知事实和不确定状态。Ctrl-C 只中断本次等待
    Wait {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
    },
    /// 从任意有效目录列出本机 Run，按记录创建顺序从新到旧排列
    List,
    /// 将指定一路日志的原始字节写入 CLI 标准输出，可直接重定向
    Log {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
        /// 程序的标准输出或标准错误
        #[arg(value_parser = PossibleValuesParser::new(["stdout", "stderr"]).map(|s| match s.as_str() {
            "stdout" => run::LogStream::Stdout,
            _ => run::LogStream::Stderr,
        }))]
        stream: run::LogStream,
    },
    /// 按 Run ID 查询启动、运行和退出状态
    Status {
        /// 提交前保存或提交时返回的运行标识
        run_id: String,
    },
    /// 按 Run ID 读取运行结果、启动时的工作空间信息、日志状态和托管副本路径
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
                wait,
                run_id,
                snapshot,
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
                    snapshot,
                    run::FilePlan {
                        before,
                        copy_before,
                        after,
                        copy_after,
                        defer_hash,
                    },
                    wait,
                ))
            }
            Self::Snapshot { run_id } => {
                print_result(resolve_directory(directory).and_then(|_| run::snapshot(&run_id)))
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
            Self::Stop { run_id, force } => {
                print_result(resolve_directory(directory).and_then(|_| run::stop(&run_id, force)))
            }
            Self::Wait { run_id } => {
                print_result(resolve_directory(directory).and_then(|_| run::wait(&run_id)))
            }
            Self::List => print_result(resolve_directory(directory).and_then(|_| run::list())),
            Self::Log { run_id, stream } => {
                match resolve_directory(directory)
                    .and_then(|_| run::read_log(&run_id, stream, std::io::stdout().lock()))
                {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        super::diagnose("error", &err);
                        super::failure_status(&err.kind)
                    }
                }
            }
            Self::Status { run_id } => {
                print_result(resolve_directory(directory).and_then(|_| run::status(&run_id)))
            }
            Self::Result { run_id, verify } => print_result(
                resolve_directory(directory).and_then(|_| run::result(&run_id, verify)),
            ),
        }
    }
}

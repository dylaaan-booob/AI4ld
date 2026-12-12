use crate::print_value;
use ai4ld_core::{library::Library, resolve_directory};
use clap::Subcommand;
use std::{path::Path, process::ExitCode};
use uuid::Uuid;

#[derive(Subcommand)]
pub enum Search {
    /// 管理本机跨项目的文献调查
    #[command(subcommand)]
    Session(Session),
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

impl Search {
    pub fn execute(self, directory: &Path) -> ExitCode {
        let library = resolve_directory(directory).and_then(|_| Library::local());
        match self {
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

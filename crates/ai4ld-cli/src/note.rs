use crate::{print_error, print_value};
use ai4ld_core::{Error, ErrorKind, Result, library::Library};
use clap::Subcommand;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};
use uuid::Uuid;

#[derive(Subcommand)]
pub enum Note {
    /// 输出文献笔记的 Markdown 原文
    Read {
        paper_id: Uuid,
        /// 改为输出包含文献 UUID 和准确原文的 JSON 编辑基准
        #[arg(long)]
        base: bool,
    },
    /// 按编辑基准保存文献笔记，正文已变化时返回待复核的合并候选
    Save {
        paper_id: Uuid,
        /// read --base 返回的 JSON 对象，或上次待复核结果中的 current 对象
        #[arg(long, value_name = "FILE")]
        base: PathBuf,
        /// 编辑后的完整 UTF-8 Markdown 文件
        #[arg(long, value_name = "FILE")]
        proposed: PathBuf,
    },
}

impl Note {
    pub fn execute(self, library: Result<Library>, directory: &Path) -> ExitCode {
        match self {
            Self::Read { paper_id, base } => {
                let note = library.and_then(|lib| lib.read_note(paper_id));
                if base {
                    return print_value(note);
                }
                let note = match note {
                    Ok(note) => note,
                    Err(error) => return print_error(&error),
                };
                let mut stdout = std::io::stdout().lock();
                match stdout
                    .write_all(note.markdown.as_bytes())
                    .and_then(|_| stdout.flush())
                {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => print_error(&Error::io(Path::new("stdout"), error)),
                }
            }
            Self::Save {
                paper_id,
                base,
                proposed,
            } => print_value(
                library
                    .and_then(|lib| {
                        let base = directory.join(&base);
                        let proposed = directory.join(proposed);
                        let bytes = fs::read(&base).map_err(|e| {
                            Error::new(ErrorKind::InvalidNoteBase, "无法读取编辑基准", &base)
                                .because(e)
                        })?;
                        let snapshot = serde_json::from_slice(&bytes).map_err(|e| {
                            Error::new(ErrorKind::InvalidNoteBase, "无法解析编辑基准", &base)
                                .because(e)
                        })?;
                        let markdown =
                            fs::read_to_string(&proposed).map_err(|e| Error::io(&proposed, e))?;
                        lib.save_note(paper_id, &snapshot, &markdown)
                    })
                    .map_err(|mut err| {
                        if err.kind == ErrorKind::InvalidNoteBase {
                            err.message.push_str(&format!(
                                "。请运行 ai4ld library note read {paper_id} --base 重新读取"
                            ));
                            err.path = Some(directory.join(base));
                        }
                        err
                    }),
            ),
        }
    }
}

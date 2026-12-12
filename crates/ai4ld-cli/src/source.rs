use crate::{print_result, print_value};
use ai4ld_core::{
    library::{
        Library,
        search::Query,
        sources::{SourceLookup, SourceTarget},
    },
    resolve_directory,
};
use clap::{Args, Subcommand};
use std::{path::Path, process::ExitCode};

#[derive(Subcommand)]
pub enum Source {
    /// 按原生标识核实来源，或按名称从 OpenAlex 发现候选来源
    Lookup {
        #[command(flatten)]
        target: Target,
        /// 将查证存入指定调查，之后用 search sources 读取
        #[arg(long)]
        session: Option<uuid::Uuid>,
        /// 名称取前 N 条，按号查证先检查完整返回再限制显示
        #[arg(long,default_value_t=25,value_parser=clap::value_parser!(u32).range(1..=100))]
        limit: u32,
        /// 关联调查时可在执行服务接管后直接返回 search_id
        #[arg(long, requires = "session")]
        background: bool,
    },
    /// 在本机查找已核实来源，名称与别名按规范化后的完整名称匹配
    Known(Target),
}

#[derive(Args)]
#[command(group=clap::ArgGroup::new("target").required(true).args(["source_id","issn","name"]))]
pub struct Target {
    /// OpenAlex Source ID 或其规范 URL
    #[arg(long)]
    source_id: Option<String>,
    /// ISSN 或 eISSN，接受带或不带连字符的号码
    #[arg(long)]
    issn: Option<String>,
    /// 名称、历史刊名、别名或缩写
    #[arg(long)]
    name: Option<String>,
}

impl Target {
    fn target(self) -> SourceTarget {
        if let Some(id) = self.source_id {
            SourceTarget::Id(id)
        } else if let Some(number) = self.issn {
            SourceTarget::Issn(number)
        } else {
            SourceTarget::Name(self.name.unwrap())
        }
    }
}

impl Source {
    pub fn execute(self, directory: &Path) -> ExitCode {
        let library = resolve_directory(directory).and_then(|_| Library::local());
        match self {
            Self::Lookup {
                target,
                session,
                limit,
                background,
            } => {
                let lookup = SourceLookup {
                    target: target.target(),
                    limit: limit as usize,
                };
                match session {
                    Some(id) => print_result(library.and_then(|_| {
                        ai4ld_core::run::search(id, Query::SourceLookup(lookup), background)
                    })),
                    None => {
                        print_result(library.and_then(|_| ai4ld_core::run::lookup_sources(lookup)))
                    }
                }
            }
            Self::Known(t) => print_value(library.and_then(|lib| lib.known_sources(&t.target()))),
        }
    }
}

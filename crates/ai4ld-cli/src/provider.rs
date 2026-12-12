use ai4ld_core::{
    self as core,
    provider::{self, Access, Field},
};
use std::io::{self, IsTerminal, Read};

#[derive(clap::Subcommand)]
pub enum Provider {
    /// 查看全局访问配置。密钥仅显示是否已设置
    Show,
    /// 从非终端标准输入读取一行新值，更新一项访问配置
    Set { field: Setting },
    /// 清除一项访问配置
    Clear { field: Setting },
}

#[derive(Clone, clap::ValueEnum)]
pub enum Setting {
    NcbiKey,
    #[value(name = "openalex-key")]
    OpenAlexKey,
    #[value(name = "opencitations-token")]
    OpenCitationsToken,
    CrossrefKey,
    CrossrefMailto,
}

impl From<Setting> for Field {
    fn from(value: Setting) -> Self {
        match value {
            Setting::NcbiKey => Self::NcbiKey,
            Setting::OpenAlexKey => Self::OpenAlexKey,
            Setting::OpenCitationsToken => Self::OpenCitationsToken,
            Setting::CrossrefKey => Self::CrossrefKey,
            Setting::CrossrefMailto => Self::CrossrefMailto,
        }
    }
}

impl Provider {
    pub fn execute(self) -> core::Result<Access> {
        match self {
            Self::Show => provider::access(),
            Self::Clear { field } => provider::update(field.into(), None),
            Self::Set { field } => {
                let mut input = String::new();
                let mut stdin = io::stdin().lock();
                if stdin.is_terminal() || stdin.read_to_string(&mut input).is_err() {
                    return Err(core::Error {
                        kind: core::ErrorKind::Config,
                        message: "请用管道或重定向从标准输入提供单行值".into(),
                        cause: None,
                        path: None,
                        run_id: None,
                        completion_id: None,
                        search_id: None,
                    });
                }
                if input.ends_with('\n') {
                    input.pop();
                    if input.ends_with('\r') {
                        input.pop();
                    }
                }
                provider::update(field.into(), Some(input))
            }
        }
    }
}

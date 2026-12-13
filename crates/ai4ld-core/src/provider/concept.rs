//! A term belongs to one vocabulary. A lookup never creates publication evidence.
use super::{Coordinator, Wait, invalid, lcsh, mesh, openalex, pages::Problem};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vocabulary {
    Keyword,
    Topic,
    Descriptor,
    Subject,
}

impl Vocabulary {
    pub fn provider(self) -> &'static str {
        match self {
            Self::Keyword | Self::Topic => "openalex",
            Self::Descriptor => "mesh",
            Self::Subject => "lcsh",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Prefix(String),
    Id(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lookup {
    pub vocabulary: Vocabulary,
    pub target: Target,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Term {
    pub id: String,
    pub uri: String,
    pub label: String,
    pub vocabulary: Vocabulary,
    pub description: Option<String>,
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete_fields: Vec<String>,
    #[serde(flatten)]
    pub details: Details,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum Details {
    OpenAlex(Box<openalex::vocabulary::Details>),
    Mesh(Box<mesh::Details>),
    Lcsh(Box<lcsh::Details>),
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Report {
    pub total: Option<u64>,
    pub problems: Vec<Problem>,
}

#[derive(Default)]
pub(crate) struct Results {
    pub report: Report,
    pub retrieved: u64,
    pub limited: bool,
    pub terms: Vec<Term>,
}

impl Lookup {
    pub(crate) fn checked(&self) -> crate::Result<Self> {
        let mut checked = self.clone();
        match &mut checked.target {
            Target::Prefix(prefix) if prefix.trim().is_empty() || self.limit == Some(0) => {
                return Err(invalid("请提供非空前缀，限量必须为正数"));
            }
            Target::Prefix(_) => (),
            Target::Id(_) if self.limit.is_some() => return Err(invalid("按标识查词不接受限量")),
            Target::Id(id) => {
                *id = match self.vocabulary {
                    Vocabulary::Descriptor => mesh::identifier(id),
                    Vocabulary::Subject => lcsh::identifier(id),
                    Vocabulary::Keyword | Vocabulary::Topic => {
                        openalex::vocabulary::identifier(self.vocabulary, id)
                    }
                }
                .ok_or_else(|| invalid("请提供与词表相符的词项标识或 URI"))?;
            }
        }
        match self.vocabulary {
            Vocabulary::Descriptor if self.limit.is_some_and(|n| n > 50) => {
                return Err(invalid("MeSH 前缀查询最多返回 50 个描述词"));
            }
            Vocabulary::Subject if self.limit.is_some_and(|n| n > 250) => {
                return Err(invalid("LCSH 前缀查询最多返回 250 个规范主题词"));
            }
            Vocabulary::Keyword | Vocabulary::Topic
                if openalex::vocabulary::url(&checked).as_str().len() > openalex::MAX_URL =>
            {
                return Err(invalid("词项查询超过 OpenAlex 请求长度上限"));
            }
            _ => (),
        }
        Ok(checked)
    }

    pub(crate) async fn fetch(&self, client: &Coordinator, wait: Wait) -> Results {
        match self.vocabulary {
            Vocabulary::Descriptor => mesh::fetch(self, client, wait).await,
            Vocabulary::Subject => lcsh::fetch(self, client, wait).await,
            Vocabulary::Keyword | Vocabulary::Topic => {
                openalex::vocabulary::fetch(self, client, wait).await
            }
        }
    }
}

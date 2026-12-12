use super::delayed_sample;
use crate::provider::opencitations;

pub fn opencitations_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    use crate::library::search::Query;
    let query = Query::OpenCitationsCitation {
        seed: opencitations::Seed::Doi("10.7717/peerj-cs.421".into()),
        direction: opencitations::Direction::References,
        limit: None,
    };
    delayed_sample(
        app,
        session,
        query,
        opencitations::REFERENCES_SAMPLE,
        before_response,
    )
}

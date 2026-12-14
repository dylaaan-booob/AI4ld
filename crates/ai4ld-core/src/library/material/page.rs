use super::Kind;
use scraper::{ElementRef, Html, Selector};
use std::sync::LazyLock;

fn is_login(text: &str) -> bool {
    static LOGIN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^(?:(?:sign in|log in|login)(?: to (?:access|view|download) this (?:file|article))?|",
            r"authentication required|登录|统一身份认证)[.!?？… ]*$"
        ))
        .unwrap()
    });
    LOGIN.is_match(&text.trim().to_lowercase())
}

// Follow access/landing.js for static HTML. Controls and navigation can
// contain text even when the entire page is a sign-in prompt.
fn has_text(area: ElementRef<'_>, matches: impl Fn(&str) -> bool) -> bool {
    static CONTROLS: LazyLock<Selector> = LazyLock::new(|| {
        Selector::parse(
            "form, aside, nav, dialog, [aria-modal=true], button, label, h1, h2, header, footer, script, style",
        ).unwrap()
    });
    area.descendants().any(|node| {
        node.value()
            .as_text()
            .is_some_and(|text| matches(text.trim()))
            && !node
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|e| CONTROLS.matches(&e))
    })
}

fn has_content(html: &Html, obstacle: impl Fn(&str) -> bool) -> bool {
    let content = Selector::parse("article, main, [role=main]").unwrap();
    let heading = Selector::parse("h1, h2, [role=heading]").unwrap();
    html.select(&content).any(|area| {
        !area
            .select(&heading)
            .any(|e| obstacle(&e.text().collect::<String>()))
            && has_text(area, |text| !text.is_empty() && !is_login(text))
    })
}

// Only an explicit login can prompt Body recovery. Anonymous Supplement
// downloads also reject verification and error pages, without recovery.
pub(super) fn blocked(prefix: &[u8], kind: Kind) -> bool {
    static OBSTACLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^(?:(?:error )?[45][0-9]{2}[ :-]*)?(?:sign in|log in|login|authentication required|",
            r"verify (?:your identity|you are human|that you are human)|are you a robot|just a moment|",
            r"access denied|forbidden|unauthorized|(?:page )?not found|internal server error|service unavailable|",
            r"安全验证|登录|统一身份认证|访问被拒绝|人机验证)[.!?？… ]*(?:[|-] .+)?$"
        )).unwrap()
    });
    let obstacle = |text: &str| is_login(text) || OBSTACLE.is_match(&text.trim().to_lowercase());
    let prefix = prefix
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(prefix)
        .trim_ascii_start();
    if prefix.starts_with(b"{") {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(prefix) else {
            return false;
        };
        let failed = matches!(value["status"].as_u64(), Some(400..=599));
        let error = &value["error"];
        if kind == Kind::Body {
            let message = error.as_str().or_else(|| error["message"].as_str());
            return value["status"] == 401 && message.is_some_and(is_login);
        }
        return error.as_str().is_some_and(|message| {
            failed
                || (value.as_object().is_some_and(|fields| fields.len() == 1) && obstacle(message))
        }) || (failed && error["message"].as_str().is_some_and(obstacle));
    }
    if !prefix.starts_with(b"<") {
        return false;
    }
    let html = Html::parse_document(&String::from_utf8_lossy(prefix));
    let headings = Selector::parse("title, h1").unwrap();
    if kind == Kind::Supplement
        && html
            .select(&headings)
            .any(|e| obstacle(&e.text().collect::<String>()))
    {
        return true;
    }
    let forms =
        Selector::parse("form:not(nav form, aside form, header form, footer form)").unwrap();
    let password = Selector::parse("input[type=password]").unwrap();
    let mut sign_ins = html
        .select(&forms)
        .filter(|form| form.select(&password).next().is_some())
        .peekable();
    if sign_ins.peek().is_none() || has_content(&html, obstacle) {
        return false;
    }
    if html
        .select(&headings)
        .any(|e| is_login(&e.text().collect::<String>()))
        || has_text(html.root_element(), is_login)
    {
        return true;
    }
    if kind == Kind::Body {
        return false;
    }
    let submit = Selector::parse("button, input[type=submit]").unwrap();
    sign_ins.any(|form| {
        form.select(&submit).any(|button| {
            button.attr("value").is_some_and(obstacle)
                || obstacle(&button.text().collect::<String>())
        })
    })
}

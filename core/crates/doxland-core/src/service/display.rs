use doxland_store::Display;

use crate::json::Problems;
use crate::service::create::SyntaxChoice;

pub const TEXT: &str = "text";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyntaxPlan {
    Engine,
    Text,
    Keep,
    Chosen(String),
    Detect,
}

pub fn parse(raw: &str) -> Option<Display> {
    Display::parse(raw).ok()
}

pub fn implied(syntax: &SyntaxChoice) -> Display {
    if syntax.plain_text() {
        Display::Auto
    } else {
        Display::Code
    }
}

pub fn plan(
    display: Display,
    syntax: Option<&SyntaxChoice>,
    encrypted: bool,
    problems: &mut Problems,
) -> SyntaxPlan {
    if encrypted {
        if display != Display::Auto {
            problems.add("display", "encrypted_requires_auto");
        }
        return SyntaxPlan::Text;
    }
    let plain = syntax.is_none_or(SyntaxChoice::plain_text);
    match (display, syntax) {
        (Display::Auto | Display::Text, _) if !plain => {
            problems.add("syntax", "conflicts_display");
            SyntaxPlan::Text
        }
        (Display::Auto, _) => SyntaxPlan::Engine,
        (Display::Text, _) => SyntaxPlan::Text,
        (Display::Code, None) => SyntaxPlan::Keep,
        (Display::Code, Some(SyntaxChoice::Auto)) => SyntaxPlan::Detect,
        (Display::Code, Some(SyntaxChoice::Chosen(id))) => SyntaxPlan::Chosen(id.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(display: Display, syntax: Option<&str>, encrypted: bool) -> (SyntaxPlan, String) {
        let choice = syntax.map(|raw| SyntaxChoice::parse(raw).unwrap());
        let mut problems = Problems::default();
        let plan = plan(display, choice.as_ref(), encrypted, &mut problems);
        let found = if problems.is_empty() {
            String::new()
        } else {
            format!("{problems:?}")
        };
        (plan, found)
    }

    fn refused(display: Display, syntax: Option<&str>, encrypted: bool, field: &str, code: &str) {
        let (_, found) = planned(display, syntax, encrypted);
        assert!(
            found.contains(&format!("\"{field}\": [\"{code}\"]")),
            "{display:?} {syntax:?} {found}"
        );
    }

    #[test]
    fn every_display_and_syntax_combination_follows_the_rules() {
        let ok = |display, syntax, plan| {
            assert_eq!(planned(display, syntax, false), (plan, String::new()));
        };
        ok(Display::Auto, Some("auto"), SyntaxPlan::Engine);
        ok(Display::Auto, Some("text"), SyntaxPlan::Engine);
        ok(Display::Auto, None, SyntaxPlan::Engine);
        ok(Display::Text, Some("auto"), SyntaxPlan::Text);
        ok(Display::Text, Some("text"), SyntaxPlan::Text);
        ok(Display::Text, None, SyntaxPlan::Text);
        ok(Display::Code, Some("auto"), SyntaxPlan::Detect);
        ok(
            Display::Code,
            Some("text"),
            SyntaxPlan::Chosen("text".to_owned()),
        );
        ok(
            Display::Code,
            Some("go"),
            SyntaxPlan::Chosen("go".to_owned()),
        );
        ok(Display::Code, None, SyntaxPlan::Keep);
        refused(
            Display::Auto,
            Some("python"),
            false,
            "syntax",
            "conflicts_display",
        );
        refused(
            Display::Text,
            Some("rust"),
            false,
            "syntax",
            "conflicts_display",
        );
        for syntax in [Some("auto"), None, Some("text")] {
            assert_eq!(
                planned(Display::Auto, syntax, true),
                (SyntaxPlan::Text, String::new())
            );
        }
        for display in [Display::Text, Display::Code] {
            refused(
                display,
                Some("text"),
                true,
                "display",
                "encrypted_requires_auto",
            );
        }
    }

    #[test]
    fn a_missing_display_follows_the_syntax_like_older_clients_expect() {
        let implied_of = |raw: &str| implied(&SyntaxChoice::parse(raw).unwrap());
        assert_eq!(implied_of("auto"), Display::Auto);
        assert_eq!(implied_of("text"), Display::Auto);
        assert_eq!(implied_of("python"), Display::Code);
        assert_eq!(parse("auto"), Some(Display::Auto));
        assert_eq!(parse("plain"), None);
        assert_eq!(parse("Code"), None);
    }
}

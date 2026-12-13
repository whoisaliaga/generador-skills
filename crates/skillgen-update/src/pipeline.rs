//! Update mode, step 3: the whole pass over one skill (claims -> verdicts -> proposed changes)
//! and the file preview built from the changes the user accepted.
use crate::patch::{apply_changes, line_diff, propose_change, Change, DiffLine};
use crate::{extract_claims, verify_all, Claim, Verdict};
use skillgen_core::{splice_body, Skill};
use skillgen_research::Source;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateItem {
    pub claim: Claim,
    pub verdict: Verdict,
    pub change: Option<Change>,
    /// Why no change was proposed for an outdated claim (the model failed or replied badly).
    pub error: Option<String>,
    /// Only items with a change can be accepted; they start accepted.
    pub accepted: bool,
}

/// Extract claims, verify them, and propose a change for every outdated one.
/// A failing proposal is recorded on its item and does not stop the others.
pub fn run_update(
    skill: &Skill,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    sources: &[Box<dyn Source>],
) -> Result<Vec<UpdateItem>, String> {
    let claims = extract_claims(skill, &ask)?;
    Ok(verify_all(&claims, sources)
        .into_iter()
        .map(|(claim, verdict)| {
            let (change, error) = match propose_change(&claim, &verdict, &ask) {
                Ok(change) => (change, None),
                Err(e) => (None, Some(e)),
            };
            let accepted = change.is_some();
            UpdateItem { claim, verdict, change, error, accepted }
        })
        .collect())
}

/// New file text with only the accepted changes applied (original frontmatter kept), and the
/// line diff against the original. The diff base is the original normalized the same way the
/// new text is written, so nothing accepted means no added or removed lines.
pub fn preview(raw: &str, skill: &Skill, items: &[UpdateItem]) -> Result<(String, Vec<DiffLine>), String> {
    let accepted: Vec<Change> =
        items.iter().filter(|i| i.accepted).filter_map(|i| i.change.clone()).collect();
    let updated = apply_changes(skill, &accepted)?;
    let base = splice_body(raw, &skill.body).map_err(|e| e.to_string())?;
    let new_text = splice_body(raw, &updated.body).map_err(|e| e.to_string())?;
    let diff = line_diff(&base, &new_text);
    Ok((new_text, diff))
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_research::{Finding, ResearchError};
    use std::cell::RefCell;

    struct Fake(&'static str, &'static str);
    impl Source for Fake {
        fn name(&self) -> &'static str { self.0 }
        fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
            Ok(Some(Finding { subject: subject.into(), latest: self.1.into(), source_url: format!("https://{}/{subject}", self.0), note: None }))
        }
    }

    const BODY: &str = "Use clap 3 for args.\n\nUse react 17 for UI.\n\nUse requests 2.31 for HTTP.";
    const CLAIMS: &str = r#"[
        {"text":"Use clap 3 for args.","registry":"crates.io","subject":"clap","stated_version":"3"},
        {"text":"Use requests 2.31 for HTTP.","registry":"pypi","subject":"requests","stated_version":"2.31"},
        {"text":"Use react 17 for UI.","registry":"npm","subject":"react","stated_version":"17"},
        {"text":"Use tokio 1","registry":"nowhere","subject":"tokio","stated_version":"1"}
    ]"#;

    fn sources() -> Vec<Box<dyn Source>> {
        vec![Box::new(Fake("crates.io", "4.6.10")), Box::new(Fake("npm", "19.1.0")), Box::new(Fake("pypi", "2.31.0"))]
    }
    fn skill() -> Skill { Skill::new("demo", "Demo skill", BODY).unwrap() }

    /// First call (extraction) gets the claims; later calls are patch proposals.
    fn ask_with(patch: impl Fn(&str) -> Result<String, String>) -> impl Fn(&str, &str) -> Result<String, String> {
        move |system: &str, user: &str| {
            if system.contains("extract") { Ok(CLAIMS.to_string()) } else { patch(user) }
        }
    }
    fn bump(user: &str) -> Result<String, String> {
        if user.contains("clap") { Ok("Use clap 4 for args.".into()) } else { Ok("Use react 19 for UI.".into()) }
    }

    #[test]
    fn items_follow_claim_order_with_verdicts_and_changes() {
        let items = run_update(&skill(), ask_with(bump), &sources()).unwrap();
        let subjects: Vec<_> = items.iter().map(|i| i.claim.subject.as_str()).collect();
        assert_eq!(subjects, ["clap", "requests", "react", "tokio"]);
        assert!(matches!(items[0].verdict, Verdict::Outdated { .. }));
        assert!(matches!(items[1].verdict, Verdict::Current { .. }));
        assert!(matches!(items[2].verdict, Verdict::Outdated { .. }));
        assert!(matches!(items[3].verdict, Verdict::Unverified { .. }));
        assert_eq!(items[0].change.as_ref().unwrap().new, "Use clap 4 for args.");
        assert_eq!(items[0].change.as_ref().unwrap().source_url, "https://crates.io/clap");
        assert_eq!(items[2].change.as_ref().unwrap().new, "Use react 19 for UI.");
        assert!(items[1].change.is_none() && items[3].change.is_none());
    }

    #[test]
    fn accepted_defaults_to_true_only_when_a_change_exists() {
        let items = run_update(&skill(), ask_with(bump), &sources()).unwrap();
        let flags: Vec<_> = items.iter().map(|i| i.accepted).collect();
        assert_eq!(flags, [true, false, true, false]);
        assert!(items.iter().all(|i| i.error.is_none()));
    }

    #[test]
    fn a_failing_proposal_is_recorded_and_does_not_abort() {
        let ask = ask_with(|u| if u.contains("clap") { Err("model down".into()) } else { bump(u) });
        let items = run_update(&skill(), ask, &sources()).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!((items[0].change.clone(), items[0].error.as_deref(), items[0].accepted), (None, Some("model down"), false));
        assert!(items[2].change.is_some() && items[2].accepted && items[2].error.is_none());
    }

    #[test]
    fn extraction_failure_is_an_error_and_only_outdated_claims_reach_the_model() {
        assert_eq!(run_update(&skill(), |_, _| Err("no key".into()), &sources()).unwrap_err(), "no key");
        let calls = RefCell::new(0);
        run_update(&skill(), |s, u| { if !s.contains("extract") { *calls.borrow_mut() += 1; } ask_with(bump)(s, u) }, &sources()).unwrap();
        assert_eq!(*calls.borrow(), 2);
    }

    const RAW: &str = "---\nname: demo\ndescription: \"Demo skill\"\nlicense: MIT\nmetadata:\n  owner: me\n---\n\nUse clap 3 for args.\n\nUse react 17 for UI.\n\nUse requests 2.31 for HTTP.\n";

    #[test]
    fn preview_applies_only_accepted_changes_and_keeps_extra_frontmatter() {
        let skill = Skill::parse(RAW).unwrap();
        let mut items = run_update(&skill, ask_with(bump), &sources()).unwrap();
        items[2].accepted = false; // reject react
        let (text, diff) = preview(RAW, &skill, &items).unwrap();
        assert!(text.contains("Use clap 4 for args.") && text.contains("Use react 17 for UI."), "{text}");
        assert!(text.starts_with("---\nname: demo\ndescription: \"Demo skill\"\nlicense: MIT\nmetadata:\n  owner: me\n---\n"), "{text}");
        let removed: Vec<_> = diff.iter().filter_map(|d| if let DiffLine::Removed(l) = d { Some(l.as_str()) } else { None }).collect();
        let added: Vec<_> = diff.iter().filter_map(|d| if let DiffLine::Added(l) = d { Some(l.as_str()) } else { None }).collect();
        assert_eq!((removed, added), (vec!["Use clap 3 for args."], vec!["Use clap 4 for args."]));
    }

    #[test]
    fn preview_with_nothing_accepted_is_the_normalized_original_without_changes() {
        let skill = Skill::parse(RAW).unwrap();
        let mut items = run_update(&skill, ask_with(bump), &sources()).unwrap();
        for i in &mut items { i.accepted = false; }
        let (text, diff) = preview(RAW, &skill, &items).unwrap();
        assert_eq!(text, RAW);
        assert!(diff.iter().all(|d| matches!(d, DiffLine::Same(_))));
        // A file that is not normalized (CRLF, no blank line) still yields no changes.
        let crlf = "---\r\nname: demo\r\ndescription: d\r\n---\r\nUse clap 3 for args.";
        let s = Skill::parse(crlf).unwrap();
        let (text, diff) = preview(crlf, &s, &[]).unwrap();
        assert_eq!(text, "---\nname: demo\ndescription: d\n---\n\nUse clap 3 for args.\n");
        assert!(diff.iter().all(|d| matches!(d, DiffLine::Same(_))));
    }

    #[test]
    fn preview_reports_a_fragment_that_cannot_be_applied() {
        let skill = Skill::parse(RAW).unwrap();
        let mut items = run_update(&skill, ask_with(bump), &sources()).unwrap();
        items[0].change.as_mut().unwrap().old = "absent".into();
        assert!(preview(RAW, &skill, &items).unwrap_err().contains("not found"));
    }
}

//! Where the app's Help leads, in the language of the screen: how to use it, the samples, where a problem is told.
//! The apps open them in the user's browser; nothing is asked of them by the app itself.

use crate::Lang;
use serde::Serialize;

/// The repository, with its documents and its issues.
pub const REPOSITORY: &str = "https://github.com/Open-Embedded-Probe/wireskein";
/// The samples, a page a sample, which opens in the browser's WireSkein too.
pub const SAMPLES: &str = "https://open-embedded-probe.github.io/wireskein-samples/";

/// An entry of Help: its name's key (`text::tr`) and its address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Link {
    pub key: &'static str,
    pub url: String,
}

/// Help's entries, in their order.
pub fn help(lang: Lang) -> Vec<Link> {
    let ja = lang == Lang::Ja;
    // (the documents are in English and Japanese: a screen in any other language leads to the English ones)
    let doc = |name: &str| format!("{REPOSITORY}/blob/main/docs/{name}{}.md", if ja { ".ja" } else { "" });
    [
        ("help.start", doc("tutorial")),
        ("help.app", doc("app")),
        (
            "help.samples",
            format!("{SAMPLES}{}", if ja { "README.ja.html" } else { "" }),
        ),
        ("help.docs", doc("README")),
        ("help.report", format!("{REPOSITORY}/issues/new/choose")),
    ]
    .map(|(key, url)| Link { key, url })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn every_document_is_there_in_each_language() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for lang in Lang::all() {
            let links = help(lang);
            for l in &links {
                assert_ne!(crate::text::tr(l.key, lang), l.key, "a name for {}", l.key);
                if let Some(file) = l.url.strip_prefix(&format!("{REPOSITORY}/blob/main/")) {
                    assert!(root.join(file).is_file(), "{file}");
                }
            }
            assert!(links.iter().any(|l| l.url.ends_with("/issues/new/choose")));
        }
    }
}

//! The language of everything the user reads, and how it writes numbers.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{PoisonError, RwLock};

pub struct Language {
    /// As Windows and the settings file say it.
    pub code: &'static str,
    /// As its speakers say it.
    pub name: &'static str,
    /// What goes between the thousands, and before the decimals.
    marks: [char; 2],
    words: &'static str,
}

macro_rules! languages {
    ($($code:literal $name:literal $thousands:literal $decimals:literal)*) => {
        &[
            Language { code: "en", name: "English", marks: [',', '.'], words: "" },
            $(Language {
                code: $code,
                name: $name,
                marks: [$thousands, $decimals],
                words: include_str!(concat!("../../../lang/", $code, ".po")),
            },)*
        ]
    };
}

/// English first, and then by name. Each of the others is a file in `lang`.
pub static LANGUAGES: &[Language] = languages! {
    "de" "Deutsch" '.' ','
    "es" "Español" '.' ','
    "fr" "Français" '\u{202f}' ','
    "it" "Italiano" '.' ','
    "pl" "Polski" '\u{a0}' ','
    "pt-BR" "Português (BR)" '.' ','
    "tr" "Türkçe" '.' ','
};

static NOW: AtomicUsize = AtomicUsize::new(0);
static WORDS: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// The place in `LANGUAGES` of a name such as "pt-BR" or "es-MX", if Kept speaks it.
pub fn find(code: &str) -> Option<usize> {
    let at = |c: &str| LANGUAGES.iter().position(|l| l.code.eq_ignore_ascii_case(c));
    let first = code.split(['-', '_']).next().unwrap_or(code);
    // Windows has more than one name for Norwegian, and any Portuguese is better than English.
    let other = match first.to_ascii_lowercase().as_str() {
        "no" | "nn" => "nb",
        "pt" => "pt-BR",
        _ => "",
    };
    at(code).or_else(|| at(first)).or_else(|| at(other))
}

/// What a `.po` file says, by the English text. Only what the translators of Kept need of it.
pub fn read(po: &str) -> HashMap<String, String> {
    let text = |line: &str, start: &str| {
        let quoted = line.strip_prefix(start)?.trim().strip_prefix('"')?.strip_suffix('"')?;
        Some(quoted.replace("\\\"", "\""))
    };
    let mut all = HashMap::new();
    let mut id = None;
    for line in po.lines() {
        if let Some(t) = text(line, "msgid ") {
            id = Some(t);
        } else if let Some(t) = text(line, "msgstr ") {
            all.extend(id.take().filter(|id| !id.is_empty() && !t.is_empty()).map(|id| (id, t)));
        }
    }
    all
}

/// The same words in every language, in the order of `LANGUAGES`.
pub fn in_all(english: &str) -> Vec<String> {
    let say = |l: &Language| read(l.words).remove(english).unwrap_or_else(|| english.into());
    LANGUAGES.iter().map(say).collect()
}

pub fn choose(language: usize) {
    let language = if language < LANGUAGES.len() { language } else { 0 };
    if NOW.swap(language, Relaxed) != language {
        let words = Some(read(LANGUAGES[language].words)).filter(|w| !w.is_empty());
        *WORDS.write().unwrap_or_else(PoisonError::into_inner) = words;
    }
}

pub fn chosen() -> &'static Language {
    &LANGUAGES[NOW.load(Relaxed)]
}

/// Puts each thing where the text has `{}`, or `{1}` for the second when a language needs another order.
fn fill(text: &str, things: &[&dyn Display]) -> String {
    let (mut out, mut rest, mut next) = (String::new(), text, 0);
    while let Some((before, (place, after))) =
        rest.split_once('{').and_then(|(before, after)| Some((before, after.split_once('}')?)))
    {
        out.push_str(before);
        let at = place.parse().unwrap_or(next);
        next += 1;
        if let Some(t) = things.get(at) {
            out.push_str(&t.to_string());
        }
        rest = after;
    }
    out + rest
}

pub fn say(english: &str, things: &[&dyn Display]) -> String {
    let words = WORDS.read().unwrap_or_else(PoisonError::into_inner);
    fill(words.as_ref().and_then(|w| w.get(english)).map_or(english, |t| t), things)
}

/// A message in the user's language. The English one is also its name in the files of `lang`.
#[macro_export]
macro_rules! tr {
    ($en:literal $(, $thing:expr)* $(,)?) => {
        $crate::texts::say($en, &[$(&$thing as &dyn ::std::fmt::Display),*])
    };
}

/// "1,234", "1.234" or "1 234".
pub fn whole(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(chosen().marks[0]);
        }
        out.push(c);
    }
    out
}

/// "4.2" or "4,2".
pub fn tenths(n: f64) -> String {
    format!("{n:.1}").replace('.', &chosen().marks[1].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_names_find_a_language() {
        let code = |c| find(c).map(|n| LANGUAGES[n].code);
        assert_eq!(
            [code("es-MX"), code("ES"), code("en-GB"), code("ja-JP"), code("")],
            [Some("es"), Some("es"), Some("en"), None, None]
        );
    }

    #[test]
    fn every_language_greets_in_its_own_words() {
        let all = in_all("Choose your language");
        assert_eq!(all.len(), LANGUAGES.len());
        assert_eq!(all[0], "Choose your language");
        assert!(all[1..].iter().all(|t| *t != all[0]), "{all:?}");
    }

    #[test]
    fn things_go_where_the_language_wants_them() {
        assert_eq!(fill("{} of {}!", &[&1, &"b"]), "1 of b!");
        assert_eq!(fill("{1}. {0}", &[&"März", &5]), "5. März");
        // What is filled in is never read again.
        assert_eq!(fill("a {}", &[&"{}"]), "a {}");
        assert_eq!(fill("{} {", &[]), " {");
    }

    #[test]
    fn reads_what_translators_write() {
        let po = "msgid \"\"\nmsgstr \"\"\n\"Language: es\\n\"\n\n#. a\nmsgid \"The \\\"{}\\\"\"\nmsgstr \"El «{}»\"\nmsgid \"x\"\nmsgstr \"\"\n";
        assert_eq!(read(po), HashMap::from([("The \"{}\"".into(), "El «{}»".into())]));
    }
}
